//! `pact-sign decode-xdr`: round trips for every supported type and input encoding, the XDR in
//! the committed vectors, and corrupt input.

mod support;

use pactwright_pact::{
    MeterTerms, Metering, OpenParams, Silence, UsageVoucher, Verdict, VerdictAttestation,
};
use serde_json::Value;
use soroban_sdk::{xdr::ToXdr, Address, BytesN, Env};
use support::{assert_exit, cases, run};

const ACCOUNT: &str = "GCFIRY65OQE7DFP5KLNS2PF2LVZMUZYJX4OZIEQ36N2IQANUB5XVYOJR";
const CONTRACT: &str = "CABQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGAYDAMBQGCK3";

fn base64(bytes: &[u8], padded: bool) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, b)| acc | u32::from(*b) << (16 - 8 * i));
        for i in 0..=chunk.len() {
            out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
        if padded {
            out.push_str(&"=".repeat(3 - chunk.len()));
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode(kind: &str, xdr: &str) -> Value {
    let output = run(&["decode-xdr", "--type", kind, "--xdr", xdr]);
    assert_exit(&output, 0, &format!("{kind} {xdr}"));
    serde_json::from_slice(&output.stdout).expect("stdout is JSON")
}

fn refused(args: &[&str], needle: &str) {
    let mut full = vec!["decode-xdr"];
    full.extend_from_slice(args);
    let output = run(&full);
    assert_exit(&output, 1, &format!("{args:?}"));
    assert!(output.stdout.is_empty(), "{args:?} printed to stdout");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(needle),
        "{args:?}: stderr {stderr:?} lacks {needle:?}"
    );
}

/// Every textual form of the same bytes.
fn encodings(bytes: &[u8]) -> Vec<String> {
    vec![
        hex(bytes),
        format!("0x{}", hex(bytes)),
        hex(bytes).to_ascii_uppercase(),
        base64(bytes, true),
        base64(bytes, false),
        base64(bytes, true).replace('+', "-").replace('/', "_"),
        format!(
            "{}\n{}",
            &base64(bytes, true)[..8],
            &base64(bytes, true)[8..]
        ),
    ]
}

fn attestation(env: &Env, verdict: Verdict, amount: i128) -> VerdictAttestation {
    VerdictAttestation {
        pact_id: BytesN::from_array(env, &[0xab; 32]),
        condition_hash: BytesN::from_array(env, &[0x02; 32]),
        envelope_hash: BytesN::from_array(env, &[0xfe; 32]),
        verdict,
        amount,
        issued_ledger: 4_000_000_000,
    }
}

#[test]
fn verdict_attestations_round_trip_in_every_encoding() {
    let env = Env::default();
    for (verdict, name, amount) in [
        (Verdict::Allow, "allow", 7_500_000i128),
        (Verdict::Deny, "deny", 0),
        (Verdict::Allow, "allow", i128::MAX),
    ] {
        let bytes: Vec<u8> = attestation(&env, verdict, amount)
            .to_xdr(&env)
            .iter()
            .collect();
        for text in encodings(&bytes) {
            let out = decode("verdict", &text);
            assert_eq!(out["type"], "VerdictAttestation");
            assert_eq!(out["pact_id"], "ab".repeat(32));
            assert_eq!(out["condition_hash"], "02".repeat(32));
            assert_eq!(out["envelope_hash"], "fe".repeat(32));
            assert_eq!(out["verdict"], name);
            assert_eq!(
                out["amount"],
                amount.to_string(),
                "amount is a decimal string"
            );
            assert_eq!(out["issued_ledger"], 4_000_000_000u32);
        }
    }
}

#[test]
fn usage_vouchers_round_trip() {
    let env = Env::default();
    for units in [0u32, 1, u32::MAX] {
        let voucher = UsageVoucher {
            pact_id: BytesN::from_array(&env, &[0x5a; 32]),
            units,
        };
        let bytes: Vec<u8> = voucher.to_xdr(&env).iter().collect();
        for text in encodings(&bytes) {
            let out = decode("usage", &text);
            assert_eq!(out["type"], "UsageVoucher");
            assert_eq!(out["pact_id"], "5a".repeat(32));
            assert_eq!(out["units"], units);
        }
    }
}

#[test]
fn open_params_round_trip_with_both_meterings_and_silences() {
    let env = Env::default();
    let metered = Metering::Units(MeterTerms {
        unit_price: 125,
        meter_key: BytesN::from_array(&env, &[0x0c; 32]),
    });
    for (meter, silence, silence_name) in [
        (Metering::None, Silence::Refund, "refund"),
        (metered, Silence::Pay, "pay"),
    ] {
        let params = OpenParams {
            buyer: Address::from_str(&env, ACCOUNT),
            seller: Address::from_str(&env, CONTRACT),
            cap: 10_000_000,
            nonce: u64::MAX,
            condition_hash: BytesN::from_array(&env, &[0x11; 32]),
            meter: meter.clone(),
            silence,
            verdict_deadline: 1_000,
            settle_deadline: 2_000,
        };
        let bytes: Vec<u8> = params.to_xdr(&env).iter().collect();
        let out = decode("open-params", &base64(&bytes, true));
        assert_eq!(out["type"], "OpenParams");
        assert_eq!(out["buyer"], ACCOUNT);
        assert_eq!(out["seller"], CONTRACT);
        assert_eq!(out["cap"], "10000000");
        assert_eq!(out["nonce"], u64::MAX.to_string());
        assert_eq!(out["condition_hash"], "11".repeat(32));
        assert_eq!(out["silence"], silence_name);
        assert_eq!(out["verdict_deadline"], 1_000);
        assert_eq!(out["settle_deadline"], 2_000);
        match meter {
            Metering::None => assert_eq!(out["meter"]["kind"], "none"),
            Metering::Units(_) => {
                assert_eq!(out["meter"]["kind"], "units");
                assert_eq!(out["meter"]["unit_price"], "125");
                assert_eq!(out["meter"]["meter_key"], "0c".repeat(32));
            }
        }
    }
}

#[test]
fn the_xdr_in_the_committed_vectors_decodes_to_its_inputs() {
    for case in cases("verdict_attestation") {
        let parsed: Value = serde_json::from_str(case.raw()).unwrap();
        let input = &parsed["input"];
        let out = decode("verdict", parsed["xdr"].as_str().unwrap());
        for key in ["pact_id", "condition_hash", "envelope_hash", "amount"] {
            assert_eq!(out[key], input[key], "{key}");
        }
        assert_eq!(out["issued_ledger"], input["issued_ledger"]);
        assert!(out["verdict"]
            .as_str()
            .unwrap()
            .eq_ignore_ascii_case(input["verdict"].as_str().unwrap()));
    }
    for case in cases("usage_voucher") {
        let parsed: Value = serde_json::from_str(case.raw()).unwrap();
        let out = decode("usage", parsed["xdr"].as_str().unwrap());
        assert_eq!(out["pact_id"], parsed["input"]["pact_id"]);
        assert_eq!(out["units"], parsed["input"]["units"]);
    }
}

#[test]
fn a_file_can_hold_the_xdr() {
    let env = Env::default();
    let bytes: Vec<u8> = attestation(&env, Verdict::Deny, 1)
        .to_xdr(&env)
        .iter()
        .collect();
    let path = std::env::temp_dir().join(format!("pact-sign-decode-{}.txt", std::process::id()));
    std::fs::write(&path, format!("{}\n", base64(&bytes, true))).unwrap();
    let output = run(&[
        "decode-xdr",
        "--type",
        "verdict",
        "--file",
        path.to_str().unwrap(),
    ]);
    std::fs::remove_file(&path).unwrap();
    assert_exit(&output, 0, "--file");
    let out: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(out["verdict"], "deny");
}

#[test]
fn truncated_or_padded_bytes_fail_closed() {
    let env = Env::default();
    let bytes: Vec<u8> = attestation(&env, Verdict::Allow, 5)
        .to_xdr(&env)
        .iter()
        .collect();
    for cut in [1usize, 4, 33, bytes.len() - 1] {
        refused(
            &[
                "--type",
                "verdict",
                "--xdr",
                &hex(&bytes[..bytes.len() - cut]),
            ],
            "not a valid ScVal XDR",
        );
    }
    let mut longer = bytes.clone();
    longer.extend_from_slice(&[0, 0, 0, 0]);
    refused(
        &["--type", "verdict", "--xdr", &hex(&longer)],
        "not a valid ScVal XDR",
    );
}

#[test]
fn corrupt_or_mismatched_values_fail_closed() {
    let env = Env::default();
    let verdict: Vec<u8> = attestation(&env, Verdict::Allow, 5)
        .to_xdr(&env)
        .iter()
        .collect();
    let usage: Vec<u8> = UsageVoucher {
        pact_id: BytesN::from_array(&env, &[1; 32]),
        units: 3,
    }
    .to_xdr(&env)
    .iter()
    .collect();
    refused(
        &["--type", "verdict", "--xdr", &hex(&usage)],
        "does not decode as a VerdictAttestation",
    );
    refused(
        &["--type", "usage", "--xdr", &hex(&verdict)],
        "does not decode as a UsageVoucher",
    );
    refused(
        &["--type", "open-params", "--xdr", &hex(&verdict)],
        "does not decode as a OpenParams",
    );
    // A u32 is valid XDR but not a struct.
    refused(
        &["--type", "usage", "--xdr", "0000000300000007"],
        "does not decode",
    );
    // An unknown ScVal type tag.
    let mut bad_tag = verdict.clone();
    bad_tag[3] = 0xee;
    refused(
        &["--type", "verdict", "--xdr", &hex(&bad_tag)],
        "not a valid ScVal XDR",
    );
}

#[test]
fn malformed_text_and_flags_fail_closed() {
    refused(&["--type", "verdict", "--xdr", "abc"], "odd-length hex");
    refused(&["--type", "verdict", "--xdr", "0xzz"], "not valid hex");
    refused(
        &["--type", "verdict", "--xdr", "AAAA*EQ="],
        "invalid character",
    );
    refused(
        &["--type", "verdict", "--xdr", "AAAAQ"],
        "cannot encode whole bytes",
    );
    refused(
        &["--type", "verdict", "--xdr", "AAAAEQ==="],
        "malformed padding",
    );
    refused(&["--type", "verdict", "--xdr", "  \n "], "empty");
    refused(
        &["--type", "verdict", "--xdr", "00", "--encoding", "base32"],
        "--encoding",
    );
    refused(
        &["--type", "pact", "--xdr", "0000000300000007"],
        "--type: expected",
    );
    refused(&["--xdr", "00"], "missing --type");
    refused(&["--type", "usage"], "missing --xdr or --file");
    refused(
        &["--type", "usage", "--xdr", "00", "--file", "x"],
        "not both",
    );
    let output = run(&[
        "decode-xdr",
        "--type",
        "usage",
        "--file",
        "/nonexistent/xdr.txt",
    ]);
    assert_exit(&output, 3, "unreadable file");
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot read"));
}

#[test]
fn encoding_can_be_forced() {
    let env = Env::default();
    let bytes: Vec<u8> = UsageVoucher {
        pact_id: BytesN::from_array(&env, &[7; 32]),
        units: 9,
    }
    .to_xdr(&env)
    .iter()
    .collect();
    let output = run(&[
        "decode-xdr",
        "--type",
        "usage",
        "--encoding",
        "hex",
        "--xdr",
        &hex(&bytes),
    ]);
    assert_exit(&output, 0, "forced hex");
    let output = run(&[
        "decode-xdr",
        "--type",
        "usage",
        "--encoding",
        "base64",
        "--xdr",
        &base64(&bytes, false),
    ]);
    assert_exit(&output, 0, "forced base64");
    // Hex text read as base64 decodes to other bytes, which are not a voucher.
    refused(
        &[
            "--type",
            "usage",
            "--encoding",
            "base64",
            "--xdr",
            &hex(&bytes),
        ],
        "",
    );
}
