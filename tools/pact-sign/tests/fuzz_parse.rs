//! Fuzz-style parser tests for `pact-sign` (ROADMAP C-101, issue #204).
//!
//! Feeds random byte slices, truncated JSON, oversized integers, invalid hex, odd-length hex and
//! deeply nested JSON into the binary and asserts that every malformed input exits with a clean
//! usage/verify code (never a Rust panic / exit 101). No new dependencies are used.

use std::io::Write;
use std::process::{Command, Output, Stdio};

const SEED_7: &str = "0707070707070707070707070707070707070707070707070707070707070707";

/// Deterministic xorshift64 generator so the test is reproducible and dependency-free.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

fn run(args: &[&str], envs: &[(&str, &str)], input: Option<&[u8]>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pact-sign"));
    command
        .args(args)
        .env_remove("PACT_SIGN_SECRET")
        .env_remove("PACT_SIGN_SECRET_HEX")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (key, value) in envs {
        command.env(key, value);
    }
    if input.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command.spawn().expect("spawn pact-sign");
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        // A command may exit before reading all input; ignore the broken-pipe error.
        let _ = stdin.write_all(data);
    }
    child.wait_with_output().expect("wait pact-sign")
}

/// Asserts the binary exited cleanly: no signal, no panic, no exit 101, and one of the documented
/// usage/verify codes (0, 1 or 2). With `require_failure`, exit 0 is not accepted.
fn assert_clean(input_desc: &str, output: &Output, require_failure: bool) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let code = output.status.code();
    assert!(
        !stderr.contains("panicked"),
        "{input_desc}: panicked with stderr: {stderr}"
    );
    assert!(
        matches!(code, Some(0..=2)),
        "{input_desc}: unexpected exit {code:?}, stderr: {stderr}"
    );
    if require_failure {
        assert_ne!(code, Some(0), "{input_desc}: invalid input exited 0");
    }
    assert!(
        !stderr.contains("thread 'main'"),
        "{input_desc}: panic-like stderr: {stderr}"
    );
}

fn random_bytes(rng: &mut Rng, max_len: usize) -> Vec<u8> {
    let len = (rng.next() as usize) % (max_len + 1);
    (0..len).map(|_| (rng.next() & 0xff) as u8).collect()
}

fn valid_verdict_payload() -> String {
    format!(
        "{{\"pact_id\":\"{}\",\"condition_hash\":\"{}\",\"envelope_hash\":\"{}\",\
         \"verdict\":\"allow\",\"amount\":\"7500000\",\"issued_ledger\":123456}}",
        "01".repeat(32),
        "02".repeat(32),
        "03".repeat(32)
    )
}

#[test]
fn fuzz_parse_random_bytes_on_stdin_never_panic() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let commands = [
        (vec!["pact-id", "--stdin"], vec![]),
        (
            vec!["verdict", "--stdin"],
            vec![("PACT_SIGN_SECRET_HEX", SEED_7)],
        ),
        (
            vec!["usage", "--stdin"],
            vec![("PACT_SIGN_SECRET_HEX", SEED_7)],
        ),
    ];
    for i in 0..12 {
        let input = random_bytes(&mut rng, 96);
        for (args, envs) in &commands {
            let out = run(args, envs, Some(&input));
            assert_clean(&format!("random stdin #{i} for {args:?}"), &out, true);
        }
    }
}

#[test]
fn fuzz_parse_truncated_json_never_panics() {
    let payload = valid_verdict_payload();
    let bytes = payload.as_bytes();
    let mut rng = Rng(0x1234_5678_9abc_def0);
    let envs = [("PACT_SIGN_SECRET_HEX", SEED_7)];
    for cut in 0..bytes.len() {
        if cut % 5 != 0 && cut != bytes.len() - 1 {
            continue;
        }
        let slice = &bytes[..cut];
        let out = run(&["verdict", "--stdin"], &envs, Some(slice));
        assert_clean(&format!("truncated verdict payload at {cut}"), &out, true);
    }
    // A random cut of the pact-id payload (no signer required) also fails cleanly.
    let pact_id_payload = format!(
        "{{\"contract\":\"CACAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAINCW\",\
         \"buyer\":\"GCFIRY65OQE7DFP5KLNS2PF2LVZMUZYJX4OZIEQ36N2IQANUB5XVYOJR\",\
         \"seller\":\"GCATS5YOVB6ROX2WUNKGNQ2MP3GMXDMKSG2O4N5CLX3A6W4PZGZZI55U\",\
         \"nonce\":0,\"condition_hash\":\"{}\"}}",
        "11".repeat(32)
    );
    for _ in 0..8 {
        let cut = (rng.next() as usize) % pact_id_payload.len();
        let out = run(
            &["pact-id", "--stdin"],
            &[],
            Some(&pact_id_payload.as_bytes()[..cut]),
        );
        assert_clean(&format!("truncated pact-id payload at {cut}"), &out, true);
    }
}

#[test]
fn fuzz_parse_oversized_integers_and_deep_nesting() {
    let envs = [("PACT_SIGN_SECRET_HEX", SEED_7)];
    let huge = "9".repeat(200);
    let payloads = [
        format!("{{\"pact_id\":\"{}\",\"units\":{huge}}}", "01".repeat(32)),
        format!("{{\"pact_id\":\"{}\",\"units\":-1}}", "01".repeat(32)),
        format!(
            "{{\"pact_id\":\"{}\",\"condition_hash\":\"{}\",\"envelope_hash\":\"{}\",\
             \"verdict\":\"allow\",\"amount\":{huge},\"issued_ledger\":1}}",
            "01".repeat(32),
            "02".repeat(32),
            "03".repeat(32)
        ),
        format!(
            "{{\"pact_id\":\"{}\",\"condition_hash\":\"{}\",\"envelope_hash\":\"{}\",\
             \"verdict\":\"allow\",\"amount\":\"1e999999\",\"issued_ledger\":1}}",
            "01".repeat(32),
            "02".repeat(32),
            "03".repeat(32)
        ),
        // Deeply nested JSON, both arrays and objects.
        format!("{}{}", "[".repeat(256), "]".repeat(256)),
        format!("{}null{}", "{\"a\":".repeat(256), "}".repeat(256)),
    ];
    for (i, payload) in payloads.iter().enumerate() {
        let out = run(&["usage", "--stdin"], &envs, Some(payload.as_bytes()));
        assert_clean(&format!("oversized/deep payload #{i}"), &out, true);
    }

    // Deeply nested proof JSON for verify-merkle.
    let proof = format!("{}{}", "[".repeat(256), "]".repeat(256));
    let leaf = "11".repeat(32);
    let out = run(
        &[
            "verify-merkle",
            "--leaf",
            &leaf,
            "--root",
            &leaf,
            "--proof",
            &proof,
        ],
        &[],
        None,
    );
    assert_clean("deeply nested merkle proof", &out, true);
}

#[test]
fn fuzz_parse_invalid_and_odd_hex_fail_closed() {
    let odd_63 = "a".repeat(63);
    let odd_129 = "b".repeat(129);
    let non_hex = "zz".repeat(32);
    let mixed_case_129 = "Aa".repeat(64) + "c";
    let huge = huge_digits();
    let cases: Vec<Vec<&str>> = vec![
        vec!["usage", &odd_63, "1"],
        vec!["usage", &odd_129, "1"],
        vec!["usage", &non_hex, "1"],
        vec!["pact-id", "T", "G", "G", "1", &odd_63],
        vec!["pact-id", "T", "G", "G", "1", &odd_129],
        vec!["pact-id", "T", "G", "G", "1", &non_hex],
        vec![
            "verify-merkle",
            "--leaf",
            &odd_63,
            "--root",
            &odd_63,
            "--proof",
            "[]",
        ],
        vec![
            "verify-merkle",
            "--leaf",
            &odd_129,
            "--root",
            &odd_129,
            "--proof",
            "[]",
        ],
        vec![
            "verify-merkle",
            "--leaf",
            &mixed_case_129,
            "--root",
            &odd_63,
            "--proof",
            "[]",
        ],
        vec!["stroops", "--to-stroops", "1.123456789"],
        vec!["stroops", "--to-stroops", "1e7"],
        vec!["stroops", "--from-stroops", &huge],
    ];
    let envs = [("PACT_SIGN_SECRET_HEX", SEED_7)];
    for args in &cases {
        let out = run(args, &envs, None);
        assert_clean(&format!("invalid hex/number args {args:?}"), &out, true);
    }

    // Random byte strings used as hex arguments never panic.
    let mut rng = Rng(0xdead_beef_cafe_1234);
    for i in 0..12 {
        let raw = random_bytes(&mut rng, 80);
        let ascii: String = raw
            .iter()
            .map(|b| {
                let chars = b"0123456789abcdefABCDEFxyzXYZ-+. ";
                chars[*b as usize % chars.len()] as char
            })
            .collect();
        let out = run(
            &[
                "verify-merkle",
                "--leaf",
                &ascii,
                "--root",
                &ascii,
                "--proof",
                "[]",
            ],
            &[],
            None,
        );
        assert_clean(&format!("random hex arg #{i}"), &out, true);
    }
}

fn huge_digits() -> String {
    "9".repeat(200)
}
