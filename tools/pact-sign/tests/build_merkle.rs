//! `pact-sign build-merkle`: sorted-pair tree builder, proof round-trip against `verify-merkle`,
//! batch cap and failure modes (issue #167).

use std::{
    fs,
    path::PathBuf,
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

fn temp_file(name: &str, content: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pact-sign-build-merkle-{name}-{}-{nanos}.txt",
        std::process::id()
    ));
    fs::write(&path, content).unwrap();
    path
}

fn leaf(fill: usize) -> String {
    format!("{:02x}", (fill % 256) as u8).repeat(32)
}

fn leaves_lines(count: usize) -> String {
    (1..=count)
        .map(|i| format!("{}\n", leaf(i)))
        .collect::<String>()
}

fn parse_stdout(out: &std::process::Output) -> Value {
    assert!(
        out.status.success(),
        "build-merkle failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("valid JSON output")
}

#[test]
fn build_merkle_round_trips_against_verify_merkle() {
    for count in [1usize, 2, 3, 4, 7, 16] {
        let leaves: Vec<String> = (1..=count).map(leaf).collect();
        let path = temp_file(&format!("roundtrip-{count}"), &leaves.join("\n"));
        let out = run(&["build-merkle", "--leaves", path.to_str().unwrap()]);
        fs::remove_file(&path).unwrap();

        let json = parse_stdout(&out);
        let root = json["root"].as_str().expect("root is a string");
        assert_eq!(json["count"].as_u64(), Some(count as u64));
        let proofs = json["proofs"].as_array().expect("proofs is an array");
        assert_eq!(proofs.len(), count);
        for (i, entry) in proofs.iter().enumerate() {
            assert_eq!(entry["leaf"].as_str(), Some(leaves[i].as_str()));
            let proof = entry["proof"].to_string();
            let verify = run(&[
                "verify-merkle",
                "--leaf",
                &leaves[i],
                "--root",
                root,
                "--proof",
                &proof,
            ]);
            assert!(
                verify.status.success(),
                "count {count} leaf {i} proof did not verify: {}\nproof: {proof}",
                String::from_utf8_lossy(&verify.stderr)
            );
        }
    }
}

#[test]
fn build_merkle_accepts_json_leaf_array_and_max_batch() {
    let leaves: Vec<String> = (1..=1000).map(leaf).collect();
    let json_input = serde_json::to_string(&leaves).unwrap();
    let path = temp_file("json-1000", &json_input);
    let out = run(&["build-merkle", &format!("--leaves={}", path.display())]);
    fs::remove_file(&path).unwrap();

    let json = parse_stdout(&out);
    assert_eq!(json["count"].as_u64(), Some(1000));
    assert_eq!(json["proofs"].as_array().unwrap().len(), 1000);
    // Spot-check one proof round-trip at the cap.
    let root = json["root"].as_str().unwrap();
    let entry = &json["proofs"][999];
    let verify = run(&[
        "verify-merkle",
        "--leaf",
        entry["leaf"].as_str().unwrap(),
        "--root",
        root,
        "--proof",
        &entry["proof"].to_string(),
    ]);
    assert!(
        verify.status.success(),
        "{}",
        String::from_utf8_lossy(&verify.stderr)
    );
}

#[test]
fn duplicate_leaves_are_deterministic_and_verify() {
    let a = leaf(1);
    let b = leaf(2);
    let input = format!("{a}\n{a}\n{b}\n");
    let path = temp_file("duplicates", &input);

    let first = run(&["build-merkle", "--leaves", path.to_str().unwrap()]);
    let second = run(&["build-merkle", "--leaves", path.to_str().unwrap()]);
    fs::remove_file(&path).unwrap();

    let json = parse_stdout(&first);
    assert_eq!(
        first.stdout, second.stdout,
        "duplicate leaves must be deterministic"
    );
    assert_eq!(json["count"].as_u64(), Some(3));
    let root = json["root"].as_str().unwrap();
    let proofs = json["proofs"].as_array().unwrap();
    assert_eq!(proofs[0]["leaf"].as_str(), Some(a.as_str()));
    assert_eq!(proofs[1]["leaf"].as_str(), Some(a.as_str()));
    for entry in proofs {
        let verify = run(&[
            "verify-merkle",
            "--leaf",
            entry["leaf"].as_str().unwrap(),
            "--root",
            root,
            "--proof",
            &entry["proof"].to_string(),
        ]);
        assert!(
            verify.status.success(),
            "{}",
            String::from_utf8_lossy(&verify.stderr)
        );
    }
}

#[test]
fn empty_and_oversized_batches_exit_1() {
    let empty = temp_file("empty", "");
    let empty_json = temp_file("empty-json", "[]");
    let too_many = temp_file("1001", &leaves_lines(1001));

    for path in [
        ("empty file", &empty),
        ("empty JSON array", &empty_json),
        ("1001 leaves", &too_many),
    ] {
        let out = run(&["build-merkle", "--leaves", path.1.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(1), "{}", path.0);
        assert!(!out.stderr.is_empty(), "{}", path.0);
    }
    fs::remove_file(empty).unwrap();
    fs::remove_file(empty_json).unwrap();
    fs::remove_file(too_many).unwrap();
}

#[test]
fn malformed_inputs_and_missing_files_fail_closed() {
    let bad_hex = temp_file("bad-hex", &"zz".repeat(32));
    let short_hex = temp_file("short-hex", &"ab".repeat(31));
    let bad_json = temp_file("bad-json", "[not json");
    let bad_item = temp_file("bad-item", "[\"zz\"]");

    for path in [&bad_hex, &short_hex, &bad_json, &bad_item] {
        let out = run(&["build-merkle", "--leaves", path.to_str().unwrap()]);
        assert_eq!(out.status.code(), Some(1), "path: {path:?}");
        assert!(!out.stderr.is_empty());
    }
    fs::remove_file(bad_hex).unwrap();
    fs::remove_file(short_hex).unwrap();
    fs::remove_file(bad_json).unwrap();
    fs::remove_file(bad_item).unwrap();

    // Missing argument and unknown flag are usage errors (1).
    let out = run(&["build-merkle"]);
    assert_eq!(out.status.code(), Some(1));
    let out = run(&["build-merkle", "--leaves"]);
    assert_eq!(out.status.code(), Some(1));
    let out = run(&["build-merkle", "--nope", "x"]);
    assert_eq!(out.status.code(), Some(1));

    // An explicitly named file that cannot be read is an I/O error (3).
    let missing = std::env::temp_dir().join(format!(
        "pact-sign-build-merkle-missing-{}.txt",
        std::process::id()
    ));
    let out = run(&["build-merkle", "--leaves", missing.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(3));
}
