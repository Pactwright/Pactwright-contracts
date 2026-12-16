//! Integration tests for `pact-sign verify-verdict` (#148).

mod support;

use support::{assert_exit, cases, public_key_for_seed, run};

const MALFORMED: i32 = 1;
const MISMATCH: i32 = 2;

fn verify(json: &str, signature: &str, public_key: &str) -> std::process::Output {
    run(&["verify-verdict", json, signature, public_key])
}

#[test]
fn valid_vector_attestations_exit_zero() {
    let all = cases("verdict_attestation");
    assert!(!all.is_empty());
    for case in &all {
        let output = verify(
            &case.verdict_json(),
            &case.get("signature"),
            &case.get("signer_public_key"),
        );
        assert_exit(&output, 0, &case.get("name"));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "valid");
    }
}

#[test]
fn full_vector_case_objects_and_files_are_accepted() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let output = run(&[
        "verify-verdict",
        case.raw(),
        &case.get("signature"),
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, 0, "wrapped input object");

    let path = std::env::temp_dir().join("pact-sign-verify-verdict-test.json");
    std::fs::write(&path, case.verdict_json()).unwrap();
    let output = run(&[
        "verify-verdict",
        path.to_str().unwrap(),
        &case.get("signature"),
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, 0, "file argument");
    let _ = std::fs::remove_file(path);
}

#[test]
fn tampered_attestation_fields_are_rejected() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let signature = case.get("signature");
    let public_key = case.get("signer_public_key");
    let base = case.verdict_json();

    let tampered = [
        (
            "pact_id",
            base.replace(&case.input("pact_id"), &"4".repeat(64)),
        ),
        (
            "condition_hash",
            base.replace(&case.input("condition_hash"), &"5".repeat(64)),
        ),
        (
            "envelope_hash",
            base.replace(&case.input("envelope_hash"), &"6".repeat(64)),
        ),
        (
            "amount",
            base.replace(
                &format!("\"amount\":\"{}\"", case.input("amount")),
                "\"amount\":\"7500001\"",
            ),
        ),
        (
            "issued_ledger",
            base.replace(
                &format!("\"issued_ledger\":{}", case.input("issued_ledger")),
                &format!("\"issued_ledger\":{}", 123_457),
            ),
        ),
        (
            "verdict",
            base.replace("\"verdict\":\"Allow\"", "\"verdict\":\"Deny\""),
        ),
    ];
    for (field, json) in tampered {
        assert_ne!(json, base, "{field}: tamper did not change the JSON");
        let output = verify(&json, &signature, &public_key);
        assert_exit(&output, MISMATCH, field);
        assert!(!String::from_utf8_lossy(&output.stderr).is_empty());
    }
}

#[test]
fn wrong_public_key_and_corrupted_signatures_are_rejected() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let json = case.verdict_json();
    let signature = case.get("signature");

    // Well-formed but different key: the signature itself is intact.
    let wrong_key = public_key_for_seed(9);
    assert_ne!(wrong_key, case.get("signer_public_key"));
    let output = run(&["verify-verdict", &json, &signature, &wrong_key]);
    assert_exit(&output, MISMATCH, "wrong public key");

    // One hex nibble flipped: still 64 bytes, no longer the signed bytes.
    let mut corrupted = signature.clone().into_bytes();
    let last = corrupted.len() - 1;
    corrupted[last] = if corrupted[last] == b'0' { b'1' } else { b'0' };
    let corrupted = String::from_utf8(corrupted).unwrap();
    assert_ne!(corrupted, signature);
    let output = run(&[
        "verify-verdict",
        &json,
        &corrupted,
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, MISMATCH, "corrupted signature");
}

#[test]
fn malformed_hex_signatures_fail_cleanly() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let json = case.verdict_json();
    let public_key = case.get("signer_public_key");
    let valid = case.get("signature");

    let malformed = [
        ("odd length", valid[..valid.len() - 1].to_string()),
        ("non-hex", format!("zz{}", &valid[2..])),
        ("empty", String::new()),
        ("short", valid[..126].to_string()),
        ("long", format!("{valid}00")),
    ];
    for (label, signature) in malformed {
        let output = run(&["verify-verdict", &json, &signature, &public_key]);
        assert_exit(&output, MALFORMED, label);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("pact-sign:"), "{label}: {stderr}");
        assert!(stderr.contains("signature"), "{label}: {stderr}");
    }
}

#[test]
fn negative_amounts_are_rejected_before_verification() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let json = case
        .verdict_json()
        .replace("\"amount\":\"7500000\"", "\"amount\":\"-1\"");

    // The signature is the valid one for the positive amount; the negative amount must still be
    // reported as malformed input (exit 1), not as a signature mismatch (exit 2).
    let output = run(&[
        "verify-verdict",
        &json,
        &case.get("signature"),
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, MALFORMED, "negative amount");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.to_ascii_lowercase().contains("negative"), "{stderr}");
}

#[test]
fn malformed_json_and_keys_are_rejected_without_panicking() {
    let all = cases("verdict_attestation");
    let case = &all[0];
    let signature = case.get("signature");
    let public_key = case.get("signer_public_key");

    let malformed_inputs = [
        ("not json", "this is not json"),
        ("missing field", "{\"pact_id\":\"00\"}"),
        ("short hex", "{\"pact_id\":\"0101\",\"condition_hash\":\"0202\",\"envelope_hash\":\"0303\",\"verdict\":\"Allow\",\"amount\":\"1\",\"issued_ledger\":1}"),
    ];
    for (label, json) in malformed_inputs {
        let output = run(&["verify-verdict", json, &signature, &public_key]);
        assert_exit(&output, MALFORMED, label);
        assert!(!String::from_utf8_lossy(&output.stderr).is_empty());
    }

    let json = case.verdict_json();
    for (label, key) in [
        ("non-hex key", format!("zz{}", &public_key[2..])),
        ("short key", public_key[..62].to_string()),
        ("odd key", public_key[..63].to_string()),
    ] {
        let output = run(&["verify-verdict", &json, &signature, &key]);
        assert_exit(&output, MALFORMED, label);
    }

    let missing = run(&["verify-verdict"]);
    assert_exit(&missing, MALFORMED, "missing arguments");
}
