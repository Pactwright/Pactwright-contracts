//! `pact-sign verify-vectors --dir <path>` checks every required vector file.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const REQUIRED: [&str; 8] = [
    "nonce.json",
    "pact_id.json",
    "condition_hash.json",
    "verdict_attestation.json",
    "usage_voucher.json",
    "delivery_receipt.json",
    "receipt_leaf.json",
    "merkle.json",
];

fn vectors_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors")
}

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .output()
        .expect("run pact-sign")
}

fn temp_dir(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "pact-sign-vectors-{name}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    for file in REQUIRED {
        fs::copy(vectors_dir().join(file), dir.join(file)).unwrap();
    }
    dir
}

#[test]
fn all_eight_vector_files_pass() {
    let dir = temp_dir("all");
    let out = run(&["verify-vectors", "--dir", dir.to_str().unwrap()]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "stdout:\n{stdout}\nstderr:\n{stderr}");
    for file in REQUIRED {
        assert!(stdout.contains(file), "summary table missing {file}");
    }
    assert_eq!(stdout.matches("PASS").count(), REQUIRED.len());
    assert!(!stdout.contains("FAIL"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn any_missing_vector_file_fails() {
    for missing in REQUIRED {
        let dir = temp_dir(&format!("missing-{}", missing.trim_end_matches(".json")));
        fs::remove_file(dir.join(missing)).unwrap();
        let out = run(&["verify-vectors", "--dir", dir.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(2), "missing {missing} must exit 2");
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(combined.contains(missing), "error must name {missing}");
        assert!(combined.contains("missing"));
        assert!(combined.contains("FAIL"));
        fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn one_bit_hash_mutation_exits_2_and_names_the_case() {
    let dir = temp_dir("mutated");
    let path = dir.join("verdict_attestation.json");
    let text = fs::read_to_string(&path).unwrap();
    let original =
        "\"output\": \"0a8f1d81ba896e68bc99df9de940ad76916ce5d7711ea80743d66c8907dd7f23\"";
    let mutated =
        "\"output\": \"0a8f1d81ba896e68bc99df9de940ad76916ce5d7711ea80743d66c8907dd7f22\"";
    assert!(text.contains(original));
    fs::write(&path, text.replacen(original, mutated, 1)).unwrap();

    let out = run(&["verify-vectors", "--dir", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2));
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(combined.contains("verdict_attestation.json"));
    assert!(combined.contains("Allow"), "failing case must be named");
    assert!(combined.contains("FAIL"));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn malformed_vector_json_fails_closed() {
    let dir = temp_dir("malformed");
    fs::write(dir.join("nonce.json"), "{ not json").unwrap();
    let out = run(&["verify-vectors", "--dir", dir.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(2));
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(combined.contains("nonce.json"));
    assert!(combined.contains("invalid JSON"));
    fs::remove_dir_all(dir).unwrap();
}
