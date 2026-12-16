//! `pact-sign keygen`: deterministic seeds, CSPRNG generation, env output and failure modes.

use std::process::Command;

use ed25519_dalek::{Signature, VerifyingKey};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
}

fn run(args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = bin();
    cmd.args(args);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.output().expect("run pact-sign")
}

fn seed_hex(seed: u8) -> String {
    format!("{seed:02x}").repeat(32)
}

#[test]
fn deterministic_seed_produces_known_keypair() {
    let seed = seed_hex(7);
    let first = run(&["keygen", "--seed", &seed, "--format", "json"], &[]);
    let second = run(&["keygen", "--seed", &seed, "--format", "json"], &[]);
    assert!(first.status.success());
    assert!(second.status.success());
    assert_eq!(first.stdout, second.stdout);
    assert!(first.stderr.is_empty());

    let value: serde_json::Value = serde_json::from_slice(&first.stdout).expect("json output");
    assert_eq!(value["secret_hex"], seed);
    assert_eq!(
        value["public_hex"],
        "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c"
    );
    assert!(!String::from_utf8_lossy(&first.stderr).contains(&seed));
}

#[test]
fn os_csprng_generates_distinct_valid_keypairs() {
    let first = run(&["keygen"], &[]);
    let second = run(&["keygen"], &[]);
    assert!(first.status.success());
    assert!(second.status.success());
    assert_ne!(first.stdout, second.stdout);

    let first: serde_json::Value = serde_json::from_slice(&first.stdout).expect("json output");
    let secret = first["secret_hex"].as_str().expect("secret_hex");
    let public = first["public_hex"].as_str().expect("public_hex");
    assert_eq!(secret.len(), 64);
    assert_eq!(public.len(), 64);
    assert!(first["secret_hex"].as_str().unwrap() != "");

    let derived = run(&["keygen", "--seed", secret], &[]);
    let derived: serde_json::Value = serde_json::from_slice(&derived.stdout).expect("json output");
    assert_eq!(derived["public_hex"], public);
}

#[test]
fn env_format_exposes_hex_and_stellar_keys() {
    let seed = seed_hex(7);
    let out = run(&["keygen", "--seed", &seed, "--format", "env"], &[]);
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: std::collections::HashMap<_, _> = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    assert_eq!(
        lines.get("PACT_SIGN_SECRET_HEX").copied(),
        Some(seed.as_str())
    );
    assert_eq!(
        lines.get("PACT_SIGN_PUBLIC_HEX").copied(),
        Some("ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c")
    );
    assert!(lines.get("PACT_SIGN_SECRET").unwrap().starts_with('S'));
    assert!(lines.get("PACT_SIGN_PUBLIC").unwrap().starts_with('G'));
}

#[test]
fn keypair_round_trip_signs_and_verifies() {
    let seed = seed_hex(7);
    let keygen = run(&["keygen", "--seed", &seed], &[]);
    assert!(keygen.status.success());
    let value: serde_json::Value = serde_json::from_slice(&keygen.stdout).expect("json output");
    let public_hex = value["public_hex"].as_str().unwrap().to_string();
    let secret_hex = value["secret_hex"].as_str().unwrap().to_string();

    let signed = run(
        &[
            "verdict",
            &"01".repeat(32),
            &"02".repeat(32),
            &"03".repeat(32),
            "allow",
            "7500000",
            "123456",
        ],
        &[("PACT_SIGN_SECRET_HEX", &secret_hex)],
    );
    assert!(
        signed.status.success(),
        "{}",
        String::from_utf8_lossy(&signed.stderr)
    );
    let signature_hex = String::from_utf8(signed.stdout).unwrap().trim().to_string();
    assert_eq!(
        signature_hex,
        "5fde36a06258ba0d15840be2dce67ad92cf1c155f8eeb4cb59c66205b130909cc9a9c11b03531c25c4b147f489ac5cce02fa301c42a542dab0d60ae9baeab704"
    );

    let digest =
        hex::decode("0a8f1d81ba896e68bc99df9de940ad76916ce5d7711ea80743d66c8907dd7f23").unwrap();
    let signature_bytes: [u8; 64] = hex::decode(&signature_hex).unwrap().try_into().unwrap();
    let public_bytes: [u8; 32] = hex::decode(&public_hex).unwrap().try_into().unwrap();
    let verifying = VerifyingKey::from_bytes(&public_bytes).unwrap();
    verifying
        .verify_strict(&digest, &Signature::from_bytes(&signature_bytes))
        .expect("signature verifies with the generated public key");
}

#[test]
fn invalid_seed_length_exits_1() {
    let out = run(&["keygen", "--seed", "abcd"], &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--seed"));
    assert!(out.stdout.is_empty());
}

#[test]
fn malformed_seed_hex_exits_1_without_echoing_seed() {
    let bad = "zz".repeat(32);
    let out = run(&["keygen", "--seed", &bad], &[]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("hex"));
    assert!(!stderr.contains(&bad));
    assert!(out.stdout.is_empty());
}
