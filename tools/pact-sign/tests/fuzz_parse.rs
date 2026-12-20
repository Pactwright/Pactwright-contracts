//! CLI parser fuzzer for `pact-sign` (ROADMAP C-57, #204).
//!
//! Exercises `pact-sign` parsing helpers via the CLI binary across:
//! - random byte slices (including invalid UTF-8 and NUL bytes),
//! - truncated JSON payloads and deeply nested JSON (`[[[[...]]]]`),
//! - oversized integers (`i128::MAX + 1`, `u64::MAX + 1`, 100-digit numbers, scientific notation),
//! - invalid hex strings (including 129-char odd-length hex, non-hex chars, wrong lengths).
//!
//! Asserts zero panics (never exit 101, never `"panicked"` on stderr) and fail-closed exit codes.

use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

const SEED_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";
const HEX64: &str = "0101010101010101010101010101010101010101010101010101010101010101";

/// Deterministic SplitMix64 PRNG so fuzzing needs zero extra dependencies.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            out.extend_from_slice(&self.next_u64().to_le_bytes());
        }
        out.truncate(len);
        out
    }
}

fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .env("PACT_SIGN_SECRET_HEX", SEED_HEX)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run pact-sign")
}

fn run_stdin(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .env("PACT_SIGN_SECRET_HEX", SEED_HEX)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pact-sign");
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    child.wait_with_output().expect("wait pact-sign")
}

fn assert_clean_rejection(output: &Output, context: &str) {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !stderr.contains("panicked"),
        "{context}: command panicked: {stderr}"
    );
    assert_ne!(
        output.status.code(),
        Some(101),
        "{context}: exited with Rust panic code 101: {stderr}"
    );
    assert!(
        !output.status.success(),
        "{context}: malformed input unexpectedly succeeded"
    );
}

#[test]
fn fuzz_parse_random_bytes_on_stdin_never_panics() {
    let mut rng = Rng(0x5061_6374_7772_6967);
    let commands: [&[&str]; 5] = [
        &["verdict", "--stdin"],
        &["usage", "--stdin"],
        &["pact-id", "--stdin"],
        &["inspect-cert", "-"],
        &["verify-merkle", "--certificate", "-"],
    ];

    for i in 0..50 {
        let len = (rng.next_u64() % 512) as usize;
        let payload = rng.bytes(len);
        let cmd = commands[i % commands.len()];
        let out = run_stdin(cmd, &payload);
        assert_clean_rejection(&out, &format!("random bytes iter={i} cmd={cmd:?}"));
    }

    // Empty and whitespace-only payloads.
    for empty in [&b""[..], b"   \n\t  ", b"\x00\xff\xfe"] {
        for cmd in commands {
            let out = run_stdin(cmd, empty);
            assert_clean_rejection(&out, &format!("empty/binary cmd={cmd:?}"));
        }
    }
}

#[test]
fn fuzz_parse_truncated_and_deeply_nested_json_never_panics() {
    let valid_verdict = format!(
        "{{\"pact_id\":\"{HEX64}\",\"condition_hash\":\"{HEX64}\",\"envelope_hash\":\"{HEX64}\",\"verdict\":\"allow\",\"amount\":\"1000\",\"issued_ledger\":10}}"
    );
    // Truncate at every 7-byte step plus len-1.
    let mut cuts: Vec<usize> = (0..valid_verdict.len()).step_by(7).collect();
    cuts.push(valid_verdict.len() - 1);
    for cut in cuts {
        let truncated = &valid_verdict.as_bytes()[..cut];
        let out = run_stdin(&["verdict", "--stdin"], truncated);
        assert_clean_rejection(&out, &format!("truncated verdict at {cut}"));
    }

    // Deeply nested JSON arrays ([[[[...]]]]) beyond serde_json's recursion limit.
    for depth in [128, 256, 1024] {
        let mut nested = String::with_capacity(depth * 2);
        nested.push_str(&"[".repeat(depth));
        nested.push_str(&"]".repeat(depth));
        for cmd in [
            &["verdict", "--stdin"][..],
            &["usage", "--stdin"][..],
            &["inspect-cert", "-"][..],
        ] {
            let out = run_stdin(cmd, nested.as_bytes());
            assert_clean_rejection(&out, &format!("nested arrays depth={depth} cmd={cmd:?}"));
        }
    }
}

#[test]
fn fuzz_parse_oversized_integers_and_invalid_hex_never_panics() {
    // Oversized integers in JSON stdin and CLI args.
    let huge_num = "9".repeat(100);
    let oversized_i128 = "170141183460469231731687303715884105728"; // i128::MAX + 1
    let oversized_u64 = "18446744073709551616"; // u64::MAX + 1
    for bad_int in [
        huge_num.as_str(),
        oversized_i128,
        oversized_u64,
        "-1",
        "1e18",
        "9999999999999999999999999999999999999999",
    ] {
        // `units` is `u32`, so all of these must fail closed.
        let usage_json = format!("{{\"pact_id\":\"{HEX64}\",\"units\":{bad_int}}}");
        let out = run_stdin(&["usage", "--stdin"], usage_json.as_bytes());
        assert_clean_rejection(&out, &format!("oversized units {bad_int}"));

        // `amount` is `i128` and `stroops` is `i128`, so `-1` and `u64::MAX + 1` are valid i128s.
        if bad_int != "-1" && bad_int != oversized_u64 {
            let verdict_json = format!(
                "{{\"pact_id\":\"{HEX64}\",\"condition_hash\":\"{HEX64}\",\"envelope_hash\":\"{HEX64}\",\"verdict\":\"allow\",\"amount\":{bad_int},\"issued_ledger\":10}}"
            );
            let out = run_stdin(&["verdict", "--stdin"], verdict_json.as_bytes());
            assert_clean_rejection(&out, &format!("oversized amount {bad_int}"));

            let out = run_cli(&["stroops", "--from-stroops", bad_int]);
            assert_clean_rejection(&out, &format!("stroops --from-stroops {bad_int}"));
        }

        if bad_int != oversized_u64 {
            let out = run_cli(&["stroops", "--to-stroops", bad_int]);
            assert_clean_rejection(&out, &format!("stroops --to-stroops {bad_int}"));
        }
    }

    // Invalid hex strings, including 129-char odd-length hex strings.
    let odd_129 = "a".repeat(129);
    let odd_63 = "b".repeat(63);
    let over_65 = "c".repeat(65);
    let non_hex = "zz".repeat(32);
    let prefixed = format!("0x{}", "01".repeat(31));
    for bad_hex in [
        odd_129.as_str(),
        odd_63.as_str(),
        over_65.as_str(),
        non_hex.as_str(),
        prefixed.as_str(),
        "",
    ] {
        let out = run_cli(&["keygen", "--seed", bad_hex]);
        assert_clean_rejection(&out, &format!("keygen --seed len={}", bad_hex.len()));

        let out = run_cli(&["verify-usage", bad_hex, "1", &"00".repeat(64), HEX64]);
        assert_clean_rejection(
            &out,
            &format!("verify-usage bad pact_id len={}", bad_hex.len()),
        );

        let out = run_cli(&["verify-usage", HEX64, "1", bad_hex, HEX64]);
        assert_clean_rejection(&out, &format!("verify-usage bad sig len={}", bad_hex.len()));

        let out = run_cli(&["--json", "keygen", "--seed", bad_hex]);
        assert_clean_rejection(
            &out,
            &format!("--json keygen bad_hex len={}", bad_hex.len()),
        );
    }
}
