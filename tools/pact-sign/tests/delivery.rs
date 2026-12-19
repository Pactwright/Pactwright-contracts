//! Integration tests for `pact-sign sign-delivery` and `verify-delivery` (#150).

mod support;

use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

use serde_json::Value;
use support::{assert_exit, public_key_for_seed};

const MALFORMED: i32 = 1;
const MISMATCH: i32 = 2;

fn vector() -> Value {
    let path = format!(
        "{}/../../test-vectors/delivery_receipt.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"));
    serde_json::from_str::<Value>(&text).unwrap()["cases"][0].clone()
}

fn vector_parts(v: &Value) -> (String, Vec<u8>, String, String, String) {
    (
        v["input"]["pact_id"].as_str().unwrap().to_string(),
        v["input"]["body_utf8"]
            .as_str()
            .unwrap()
            .as_bytes()
            .to_vec(),
        v["signature"].as_str().unwrap().to_string(),
        v["signer_seed"].as_str().unwrap().to_string(),
        v["signer_public_key"].as_str().unwrap().to_string(),
    )
}

fn run(args: &[&str], secret_hex: Option<&str>, stdin: Option<&[u8]>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pact-sign"));
    command.args(args);
    if let Some(secret) = secret_hex {
        command.env("PACT_SIGN_SECRET_HEX", secret);
    }
    match stdin {
        None => command.output().unwrap(),
        Some(input) => {
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut child = command.spawn().unwrap();
            child.stdin.take().unwrap().write_all(input).unwrap();
            child.wait_with_output().unwrap()
        }
    }
}

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "pact-sign-delivery-{}-{name}.bin",
        std::process::id()
    ))
}

fn sign(args: &[&str], seed: &str, stdin: Option<&[u8]>) -> Output {
    run(&[&["sign-delivery"], args].concat(), Some(seed), stdin)
}

fn verify(args: &[&str], stdin: Option<&[u8]>) -> Output {
    run(&[&["verify-delivery"], args].concat(), None, stdin)
}

#[test]
fn delivery_signatures_and_verification_match_the_vector() {
    let v = vector();
    let (pact_id, body, signature, seed, public_key) = vector_parts(&v);
    let path = temp_path("vector");
    std::fs::write(&path, &body).unwrap();
    let path_text = path.to_str().unwrap();

    let out = sign(&[&pact_id, "--body-file", path_text], &seed, None);
    assert_exit(&out, 0, "sign --body-file");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), signature);

    let out = sign(&[&pact_id, "--stdin"], &seed, Some(&body));
    assert_exit(&out, 0, "sign --stdin");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), signature);

    let out = verify(&[&pact_id, path_text, &signature, &public_key], None);
    assert_exit(&out, 0, "verify positional file");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "valid");

    let out = verify(
        &[
            "--pact-id",
            &pact_id,
            "--body-file",
            path_text,
            "--signature",
            &signature,
            "--pubkey",
            &public_key,
        ],
        None,
    );
    assert_exit(&out, 0, "verify named flags");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "valid");

    let out = verify(&[&pact_id, "-", &signature, &public_key], Some(&body));
    assert_exit(&out, 0, "verify stdin positional");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "valid");

    let _ = std::fs::remove_file(path);
}

#[test]
fn empty_body_signs_and_verifies() {
    let v = vector();
    let (pact_id, _, _, seed, _) = vector_parts(&v);
    let path = temp_path("empty");
    std::fs::write(&path, b"").unwrap();
    let path_text = path.to_str().unwrap();

    let out = sign(&[&pact_id, "--body-file", path_text], &seed, None);
    assert_exit(&out, 0, "sign empty file");
    let signature = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(signature.len(), 128);
    // Obtain the matching public key from the same deterministic seed.
    let key = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["keygen", "--seed", seed.as_str(), "--format", "json"])
        .output()
        .unwrap();
    assert!(key.status.success());
    let key_json: Value = serde_json::from_slice(&key.stdout).unwrap();
    let public_key = key_json["public_hex"].as_str().unwrap();

    let out = verify(&[&pact_id, path_text, &signature, public_key], None);
    assert_exit(&out, 0, "verify empty file");

    let out = sign(&[&pact_id, "--stdin"], &seed, Some(b""));
    assert_exit(&out, 0, "sign empty stdin");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), signature);
    let out = verify(&[&pact_id, "-", &signature, public_key], Some(b""));
    assert_exit(&out, 0, "verify empty stdin");
    let _ = std::fs::remove_file(path);
}

#[test]
fn binary_body_with_null_and_invalid_utf8_round_trips() {
    let v = vector();
    let (pact_id, _, _, seed, _) = vector_parts(&v);
    let body: Vec<u8> = vec![0x00, 0xff, 0xfe, 0x00, 0x80, 0x01, 0x00, b'\n', 0xc3, 0x28];
    let path = temp_path("binary");
    std::fs::write(&path, &body).unwrap();
    let path_text = path.to_str().unwrap();

    let out = sign(&[&pact_id, "--body-file", path_text], &seed, None);
    assert_exit(&out, 0, "sign binary file");
    let signature = String::from_utf8_lossy(&out.stdout).trim().to_string();
    assert_eq!(signature.len(), 128);

    let key = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["keygen", "--seed", seed.as_str(), "--format", "json"])
        .output()
        .unwrap();
    let key_json: Value = serde_json::from_slice(&key.stdout).unwrap();
    let public_key = key_json["public_hex"].as_str().unwrap();

    let out = verify(&[&pact_id, path_text, &signature, public_key], None);
    assert_exit(&out, 0, "verify binary file");

    let out = sign(&[&pact_id, "--stdin"], &seed, Some(&body));
    assert_exit(&out, 0, "sign binary stdin");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), signature);
    let out = verify(&[&pact_id, "-", &signature, public_key], Some(&body));
    assert_exit(&out, 0, "verify binary stdin");

    // Flipping one byte in the binary body must fail as a mismatch (exit 2).
    let mut tampered = body.clone();
    tampered[0] ^= 0x01;
    let out = verify(&[&pact_id, "-", &signature, public_key], Some(&tampered));
    assert_exit(&out, MISMATCH, "tampered binary stdin");
    let _ = std::fs::remove_file(path);
}

#[test]
fn tampered_body_pact_key_and_signature_are_rejected_as_mismatches() {
    let v = vector();
    let (pact_id, body, signature, _, public_key) = vector_parts(&v);
    let path = temp_path("tamper");
    std::fs::write(&path, &body).unwrap();
    let path_text = path.to_str().unwrap();

    // Body changed by one byte.
    let mut modified = body.clone();
    modified.push(b'!');
    let tampered_path = temp_path("tamper-body");
    std::fs::write(&tampered_path, &modified).unwrap();
    let out = verify(
        &[
            &pact_id,
            tampered_path.to_str().unwrap(),
            &signature,
            &public_key,
        ],
        None,
    );
    assert_exit(&out, MISMATCH, "tampered body");

    // Different pact_id.
    let other_pact = "4".repeat(64);
    let out = verify(&[&other_pact, path_text, &signature, &public_key], None);
    assert_exit(&out, MISMATCH, "wrong pact_id");

    // Well-formed but different public key.
    let wrong_key = public_key_for_seed(9);
    assert_ne!(wrong_key, public_key);
    let out = verify(&[&pact_id, path_text, &signature, &wrong_key], None);
    assert_exit(&out, MISMATCH, "wrong public key");

    // One hex nibble flipped in the signature.
    let mut corrupted = signature.clone().into_bytes();
    let last = corrupted.len() - 1;
    corrupted[last] = if corrupted[last] == b'0' { b'1' } else { b'0' };
    let corrupted = String::from_utf8(corrupted).unwrap();
    let out = verify(&[&pact_id, path_text, &corrupted, &public_key], None);
    assert_exit(&out, MISMATCH, "corrupted signature");

    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(tampered_path);
}

#[test]
fn malformed_inputs_fail_closed_with_exit_one() {
    let v = vector();
    let (pact_id, body, signature, seed, public_key) = vector_parts(&v);
    let path = temp_path("malformed");
    std::fs::write(&path, &body).unwrap();
    let path_text = path.to_str().unwrap();

    // Missing arguments.
    let out = run(&["sign-delivery"], Some(&seed), None);
    assert_exit(&out, MALFORMED, "sign missing args");
    let out = run(&["verify-delivery"], None, None);
    assert_exit(&out, MALFORMED, "verify missing args");

    // Bad pact_id.
    let bad_ids = [String::new(), "0101".to_string(), "zz".repeat(32)];
    for bad in &bad_ids {
        let out = sign(&[bad, "--body-file", path_text], &seed, None);
        assert_exit(&out, MALFORMED, &format!("sign pact_id {bad:?}"));
        let out = verify(&[bad, path_text, &signature, &public_key], None);
        assert_exit(&out, MALFORMED, &format!("verify pact_id {bad:?}"));
    }

    // Missing or conflicting body sources.
    let out = sign(&[&pact_id], &seed, None);
    assert_exit(&out, MALFORMED, "sign missing body");
    let out = sign(
        &[&pact_id, "--stdin", "--body-file", path_text],
        &seed,
        None,
    );
    assert_exit(&out, MALFORMED, "sign two body sources");
    let out = sign(
        &[&pact_id, "--body-file", "/nonexistent/pact-sign-body-file"],
        &seed,
        None,
    );
    // A named input file that cannot be read is an I/O error since #160 (exit 3).
    assert_exit(&out, 3, "sign missing body file");
    let out = verify(
        &[&pact_id, path_text, &signature, &public_key, "extra"],
        None,
    );
    assert_exit(&out, MALFORMED, "verify extra positional");

    // Malformed signature and key shapes.
    for (label, sig) in [
        (
            "odd signature",
            signature[..signature.len() - 1].to_string(),
        ),
        ("non-hex signature", format!("zz{}", &signature[2..])),
        ("short signature", signature[..126].to_string()),
        ("long signature", format!("{signature}00")),
    ] {
        let out = verify(&[&pact_id, path_text, &sig, &public_key], None);
        assert_exit(&out, MALFORMED, label);
    }
    for (label, key) in [
        ("non-hex key", format!("zz{}", &public_key[2..])),
        ("short key", public_key[..62].to_string()),
        ("odd key", public_key[..63].to_string()),
    ] {
        let out = verify(&[&pact_id, path_text, &signature, &key], None);
        assert_exit(&out, MALFORMED, label);
    }

    // Unknown flag and duplicate flags.
    let out = verify(
        &[&pact_id, path_text, &signature, &public_key, "--bogus"],
        None,
    );
    assert_exit(&out, MALFORMED, "unknown flag");
    let out = verify(
        &[
            "--pact-id",
            &pact_id,
            "--pact-id",
            &pact_id,
            "--body-file",
            path_text,
            "--signature",
            &signature,
            "--pubkey",
            &public_key,
        ],
        None,
    );
    assert_exit(&out, MALFORMED, "duplicate flag");

    // No command panicked.
    for args in [vec!["sign-delivery"], vec!["verify-delivery"]] {
        let out = run(&args, Some(&seed), None);
        assert_exit(&out, MALFORMED, "no panic");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
    let _ = std::fs::remove_file(path);
}
