//! Integration tests for `pact-sign verify-usage` (#149).

mod support;

use support::{assert_exit, cases, public_key_for_seed, run};

const MALFORMED: i32 = 1;
const MISMATCH: i32 = 2;

fn verify(json: &str, signature: &str, public_key: &str) -> std::process::Output {
    run(&["verify-usage", json, signature, public_key])
}

#[test]
fn valid_vector_vouchers_exit_zero() {
    let all = cases("usage_voucher");
    assert!(!all.is_empty());
    for case in &all {
        let output = verify(
            &case.usage_json(),
            &case.get("signature"),
            &case.get("signer_public_key"),
        );
        assert_exit(&output, 0, &case.get("name"));
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "valid");
    }
}

#[test]
fn zero_units_verifies_and_one_more_unit_invalidates() {
    let all = cases("usage_voucher");
    let zero = all
        .iter()
        .find(|case| case.input("units") == "0")
        .expect("usage vectors include a units = 0 case");
    let output = verify(
        &zero.usage_json(),
        &zero.get("signature"),
        &zero.get("signer_public_key"),
    );
    assert_exit(&output, 0, "units = 0");

    let incremented = zero.usage_json().replace("\"units\":0", "\"units\":1");
    assert_ne!(incremented, zero.usage_json());
    let output = verify(
        &incremented,
        &zero.get("signature"),
        &zero.get("signer_public_key"),
    );
    assert_exit(&output, MISMATCH, "units 0 -> 1");
    assert!(!String::from_utf8_lossy(&output.stderr).is_empty());

    // Same check on a non-zero voucher.
    let twelve = all
        .iter()
        .find(|case| case.input("units") == "12")
        .expect("usage vectors include a units = 12 case");
    let incremented = twelve.usage_json().replace("\"units\":12", "\"units\":13");
    let output = verify(
        &incremented,
        &twelve.get("signature"),
        &twelve.get("signer_public_key"),
    );
    assert_exit(&output, MISMATCH, "units 12 -> 13");
}

#[test]
fn tampered_payload_and_wrong_key_are_rejected() {
    let all = cases("usage_voucher");
    let case = &all[1];
    let json = case.usage_json();
    let signature = case.get("signature");
    let public_key = case.get("signer_public_key");

    let other_pact = json.replace(&case.input("pact_id"), &"7".repeat(64));
    assert_ne!(other_pact, json);
    let output = verify(&other_pact, &signature, &public_key);
    assert_exit(&output, MISMATCH, "tampered pact_id");

    let wrong_key = public_key_for_seed(7);
    assert_ne!(wrong_key, public_key);
    let output = run(&["verify-usage", &json, &signature, &wrong_key]);
    assert_exit(&output, MISMATCH, "wrong public key");

    let mut corrupted = signature.clone().into_bytes();
    let last = corrupted.len() - 1;
    corrupted[last] = if corrupted[last] == b'0' { b'1' } else { b'0' };
    let corrupted = String::from_utf8(corrupted).unwrap();
    let output = run(&["verify-usage", &json, &corrupted, &public_key]);
    assert_exit(&output, MISMATCH, "corrupted signature");
}

#[test]
fn wrapped_case_inputs_and_files_are_accepted() {
    let all = cases("usage_voucher");
    let case = &all[0];
    let output = run(&[
        "verify-usage",
        case.raw(),
        &case.get("signature"),
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, 0, "wrapped input object");

    let path = std::env::temp_dir().join("pact-sign-verify-usage-test.json");
    std::fs::write(&path, case.usage_json()).unwrap();
    let output = run(&[
        "verify-usage",
        path.to_str().unwrap(),
        &case.get("signature"),
        &case.get("signer_public_key"),
    ]);
    assert_exit(&output, 0, "file argument");
    let _ = std::fs::remove_file(path);
}

#[test]
fn malformed_inputs_exit_one_without_panicking() {
    let all = cases("usage_voucher");
    let case = &all[0];
    let signature = case.get("signature");
    let public_key = case.get("signer_public_key");

    let malformed_json = [
        ("not json", "not json at all".to_string()),
        (
            "missing units",
            format!("{{\"pact_id\":\"{}\"}}", case.input("pact_id")),
        ),
        (
            "negative units",
            format!("{{\"pact_id\":\"{}\",\"units\":-1}}", case.input("pact_id")),
        ),
        (
            "units overflow",
            format!(
                "{{\"pact_id\":\"{}\",\"units\":4294967296}}",
                case.input("pact_id")
            ),
        ),
        (
            "units not a number",
            format!(
                "{{\"pact_id\":\"{}\",\"units\":\"many\"}}",
                case.input("pact_id")
            ),
        ),
        (
            "short pact_id",
            "{\"pact_id\":\"0101\",\"units\":0}".to_string(),
        ),
    ];
    for (label, json) in malformed_json {
        let output = run(&["verify-usage", &json, &signature, &public_key]);
        assert_exit(&output, MALFORMED, label);
        assert!(!String::from_utf8_lossy(&output.stderr).is_empty());
    }

    let json = case.usage_json();
    let malformed_signatures = [
        ("odd length", signature[..signature.len() - 1].to_string()),
        ("non-hex", format!("zz{}", &signature[2..])),
        ("empty", String::new()),
        ("short", signature[..126].to_string()),
    ];
    for (label, sig) in malformed_signatures {
        let output = run(&["verify-usage", &json, &sig, &public_key]);
        assert_exit(&output, MALFORMED, label);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("pact-sign:"), "{label}: {stderr}");
    }

    let malformed_keys = [
        ("non-hex key", format!("zz{}", &public_key[2..])),
        ("short key", public_key[..62].to_string()),
        ("odd key", public_key[..63].to_string()),
    ];
    for (label, key) in malformed_keys {
        let output = run(&["verify-usage", &json, &signature, &key]);
        assert_exit(&output, MALFORMED, label);
    }

    let missing = run(&["verify-usage"]);
    assert_exit(&missing, MALFORMED, "missing arguments");
}
