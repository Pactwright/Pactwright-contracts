//! `pact-sign verify-merkle`: sorted-pair SHA-256 proofs, certificates and failure modes.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .output()
        .expect("run pact-sign")
}

fn pairs(args: &[(&str, &str)]) -> Vec<String> {
    args.iter().map(|(k, v)| format!("{k}={v}")).collect()
}

fn merkle_vectors() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors/merkle.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn flip_last_bit(hex: &str) -> String {
    let mut chars: Vec<char> = hex.chars().collect();
    let last = chars.len() - 1;
    let digit = chars[last].to_digit(16).unwrap();
    chars[last] = char::from_digit(digit ^ 1, 16).unwrap();
    chars.into_iter().collect()
}

fn temp_file(name: &str, content: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pact-sign-merkle-{name}-{}-{nanos}.json",
        std::process::id()
    ));
    fs::write(&path, content).unwrap();
    path
}

#[test]
fn test_vector_pair_verifies_in_either_order() {
    let vectors = merkle_vectors();
    let case = &vectors["cases"][0];
    let a = case["input"]["a"].as_str().unwrap();
    let b = case["input"]["b"].as_str().unwrap();
    let root = case["output"].as_str().unwrap();

    let proof_b = format!("[\"{b}\"]");
    let out = run(&[
        "verify-merkle",
        "--leaf",
        a,
        "--root",
        root,
        "--proof",
        &proof_b,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    // Sorted-pair hashing is order-independent: the other leaf with the first as sibling verifies too.
    let proof_a = format!("[\"{a}\"]");
    let out = run(&[
        "verify-merkle",
        "--leaf",
        b,
        "--root",
        root,
        "--proof",
        &proof_a,
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn test_vector_tree_proof_verifies_with_verbose_trace() {
    let vectors = merkle_vectors();
    let case = &vectors["cases"][1];
    let leaves = case["input"]["leaves"].as_array().unwrap();
    let leaf = leaves[0].as_str().unwrap();
    let root = case["output"].as_str().unwrap();
    let proof = case["proof_for_leaf_0"].to_string();

    let out = run(&[
        "verify-merkle",
        "--leaf",
        leaf,
        "--root",
        root,
        "--proof",
        &proof,
        "--verbose",
    ]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("step 1"));
    assert!(stdout.contains("step 2"));
    assert!(stdout.contains("computed root"));
    assert!(stdout.contains(root));
    assert!(stdout.contains("result = valid"));
}

#[test]
fn certificate_json_input_verifies() {
    let vectors = merkle_vectors();
    let case = &vectors["cases"][1];
    let leaves = case["input"]["leaves"].as_array().unwrap();
    let cert = serde_json::json!({
        "pactId": "01".repeat(32),
        "status": "anchored",
        "leaf": leaves[0],
        "root": case["output"],
        "proof": case["proof_for_leaf_0"],
    });
    let path = temp_file("cert", &cert.to_string());
    let out = run(&["verify-merkle", "--certificate", path.to_str().unwrap()]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    fs::remove_file(path).unwrap();
}

#[test]
fn single_leaf_tree_with_empty_proof_verifies_when_leaf_equals_root() {
    let leaf = "11".repeat(32);
    let out = run(&[
        "verify-merkle",
        "--leaf",
        &leaf,
        "--root",
        &leaf,
        "--proof",
        "[]",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let other = "22".repeat(32);
    let out = run(&[
        "verify-merkle",
        "--leaf",
        &leaf,
        "--root",
        &other,
        "--proof",
        "[]",
    ]);
    assert!(!out.status.success());
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn altered_sibling_by_one_bit_fails() {
    let vectors = merkle_vectors();
    let case = &vectors["cases"][1];
    let leaves = case["input"]["leaves"].as_array().unwrap();
    let leaf = leaves[0].as_str().unwrap();
    let root = case["output"].as_str().unwrap();
    let mut proof = case["proof_for_leaf_0"].as_array().unwrap().clone();
    let sibling = proof[0].as_str().unwrap();
    proof[0] = Value::String(flip_last_bit(sibling));
    let proof = Value::Array(proof).to_string();

    let out = run(&[
        "verify-merkle",
        "--leaf",
        leaf,
        "--root",
        root,
        "--proof",
        &proof,
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid"));
}

#[test]
fn incorrect_root_and_invalid_proof_length_fail() {
    let vectors = merkle_vectors();
    let case = &vectors["cases"][1];
    let leaves = case["input"]["leaves"].as_array().unwrap();
    let leaf = leaves[0].as_str().unwrap();
    let root = case["output"].as_str().unwrap();
    let proof = case["proof_for_leaf_0"].to_string();

    let wrong_root = flip_last_bit(root);
    let out = run(&[
        "verify-merkle",
        "--leaf",
        leaf,
        "--root",
        &wrong_root,
        "--proof",
        &proof,
    ]);
    assert_eq!(out.status.code(), Some(2));

    // Too many siblings: the computed root cannot match.
    let mut longer = case["proof_for_leaf_0"].as_array().unwrap().clone();
    longer.push(leaves[1].clone());
    let longer = Value::Array(longer).to_string();
    let out = run(&[
        "verify-merkle",
        "--leaf",
        leaf,
        "--root",
        root,
        "--proof",
        &longer,
    ]);
    assert_eq!(out.status.code(), Some(2));

    // A proof entry that is not 32 bytes is malformed input: exit 1 since #160 (was 2).
    let short = format!("[\"{}\"]", "ab".repeat(31));
    let out = run(&[
        "verify-merkle",
        "--leaf",
        leaf,
        "--root",
        root,
        "--proof",
        &short,
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("proof[0]"));
}

#[test]
fn malformed_hex_inputs_fail_cleanly() {
    let leaf = "11".repeat(32);
    let root = "22".repeat(32);
    let bad_hex = "zz".repeat(32);

    for args in [
        pairs(&[("--leaf", &bad_hex), ("--root", &root), ("--proof", "[]")]),
        pairs(&[("--leaf", &leaf), ("--root", &bad_hex), ("--proof", "[]")]),
        pairs(&[
            ("--leaf", &leaf),
            ("--root", &root),
            ("--proof", &format!("[\"{bad_hex}\"]")),
        ]),
        pairs(&[
            ("--leaf", &leaf),
            ("--root", &root),
            ("--proof", "not-json"),
        ]),
    ] {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut full = vec!["verify-merkle"];
        full.extend(refs);
        let out = run(&full);
        // Malformed input exits 1 since #160; only a proof that fails to verify exits 2.
        assert_eq!(out.status.code(), Some(1), "args: {full:?}");
        assert!(!out.stderr.is_empty());
    }
}
