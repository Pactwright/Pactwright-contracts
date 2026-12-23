//! #164: `pact-sign verify-envelope-hash` checks the SHA-256 of a canonical verdict-v1 envelope.
//!
//! The digest is over the canonical JSON (keys sorted, no insignificant whitespace), so a
//! 1-byte whitespace change in the raw file does not change the digest; only a key or value
//! change does.

mod support;

use std::{fs, path::PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};
use support::{assert_exit, run};

const ENVELOPE: &str = r#"{
  "verdict": "allow",
  "amount": "7500000",
  "pact_id": "0101010101010101010101010101010101010101010101010101010101010101",
  "issued_ledger": 123456,
  "model": "witness-v1"
}"#;

/// Independent canonical JSON for this flat envelope: keys sorted, compact.
const CANONICAL: &str = r#"{"amount":"7500000","issued_ledger":123456,"model":"witness-v1","pact_id":"0101010101010101010101010101010101010101010101010101010101010101","verdict":"allow"}"#;

fn path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "pact-sign-envelope-{}-{name}.json",
        std::process::id()
    ))
}

fn write(name: &str, text: &str) -> PathBuf {
    let path = path(name);
    fs::write(&path, text).unwrap();
    path
}

fn digest() -> String {
    hex::encode(Sha256::digest(CANONICAL.as_bytes()))
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn matching_digest_is_valid_and_print_only_prints_it() {
    let file = write("valid", ENVELOPE);
    let path_str = file.to_str().unwrap();

    let out = run(&[
        "verify-envelope-hash",
        "--file",
        path_str,
        "--expected",
        &digest(),
    ]);
    assert_exit(&out, 0, "valid expected");
    assert_eq!(stdout(&out), "valid");
    assert!(out.stderr.is_empty());

    // --print-only prints the 64-hex digest and needs no --expected.
    let out = run(&["verify-envelope-hash", "--file", path_str, "--print-only"]);
    assert_exit(&out, 0, "print-only");
    assert_eq!(stdout(&out), digest());
    assert_eq!(stdout(&out).len(), 64);
    assert!(out.stderr.is_empty());

    fs::remove_file(file).unwrap();
}

#[test]
fn expected_hex_is_case_insensitive() {
    let file = write("upper", ENVELOPE);
    let path_str = file.to_str().unwrap();
    let upper = digest().to_uppercase();
    let out = run(&[
        "verify-envelope-hash",
        "--file",
        path_str,
        "--expected",
        &upper,
    ]);
    assert_exit(&out, 0, "uppercase expected");
    assert_eq!(stdout(&out), "valid");
    fs::remove_file(file).unwrap();
}

#[test]
fn one_byte_whitespace_change_keeps_the_canonical_digest() {
    let file = write("whitespace", ENVELOPE);
    let path_str = file.to_str().unwrap();
    let before = run(&["verify-envelope-hash", "--file", path_str, "--print-only"]);
    assert_exit(&before, 0, "before");
    fs::remove_file(&file).unwrap();

    // Add one space byte in the raw file: canonical JSON is unchanged.
    let plus_one_byte = format!("{} ", ENVELOPE);
    let file = write("whitespace", &plus_one_byte);
    let after = run(&["verify-envelope-hash", "--file", path_str, "--print-only"]);
    assert_exit(&after, 0, "after");
    assert_eq!(stdout(&before), stdout(&after));
    assert_eq!(stdout(&after), digest());
    fs::remove_file(file).unwrap();
}

#[test]
fn value_change_mismatch_exits_two_under_json() {
    let file = write("mismatch", ENVELOPE);
    let path_str = file.to_str().unwrap();
    let wrong = "00".repeat(32);
    let out = run(&[
        "--json",
        "verify-envelope-hash",
        "--file",
        path_str,
        "--expected",
        &wrong,
    ]);
    assert_exit(&out, 2, "wrong expected");
    let stderr: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(stderr["code"], "verify");

    // Changing one value changes the digest, so the original expected now mismatches.
    fs::remove_file(&file).unwrap();
    let file = write("mismatch", &ENVELOPE.replace("7500000", "7500001"));
    let out = run(&[
        "verify-envelope-hash",
        "--file",
        path_str,
        "--expected",
        &digest(),
    ]);
    assert_exit(&out, 2, "tampered value");
    fs::remove_file(file).unwrap();
}

#[test]
fn invalid_expected_and_arguments_exit_one() {
    let file = write("bad-args", ENVELOPE);
    let path_str = file.to_str().unwrap();
    for bad in [
        "",
        "ab",
        &"ab".repeat(31),
        &"ab".repeat(33),
        &"zz".repeat(32),
    ] {
        let args = [
            "verify-envelope-hash",
            "--file",
            path_str,
            "--expected",
            bad,
        ];
        assert_exit(&run(&args), 1, bad);
    }
    assert_exit(&run(&["verify-envelope-hash"]), 1, "no args");
    assert_exit(
        &run(&["verify-envelope-hash", "--file", path_str]),
        1,
        "no expected",
    );
    assert_exit(
        &run(&["verify-envelope-hash", "--print-only"]),
        1,
        "no file",
    );
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            path_str,
            "--expected",
            &digest(),
            "--extra",
        ]),
        1,
        "unknown flag",
    );
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            path_str,
            "--expected",
            &digest(),
            "--print-only",
        ]),
        0,
        "print-only with matching expected",
    );
    fs::remove_file(file).unwrap();
}

#[test]
fn malformed_or_missing_files_fail_closed() {
    let file = write("not-json", "{ not json");
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            file.to_str().unwrap(),
            "--print-only",
        ]),
        1,
        "invalid JSON",
    );
    fs::remove_file(file).unwrap();

    let file = write("array", "[1, 2, 3]");
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            file.to_str().unwrap(),
            "--print-only",
        ]),
        1,
        "not an object",
    );
    fs::remove_file(file).unwrap();

    let file = write("empty", "{}");
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            file.to_str().unwrap(),
            "--print-only",
        ]),
        1,
        "empty object",
    );
    fs::remove_file(file).unwrap();

    let missing = path("missing");
    assert_exit(
        &run(&[
            "verify-envelope-hash",
            "--file",
            missing.to_str().unwrap(),
            "--print-only",
        ]),
        3,
        "missing file",
    );
    let out = run(&["--help"]);
    assert_exit(&out, 0, "help");
    let usage = run(&["verify-envelope-hash", "--help"]);
    assert_exit(&usage, 0, "command help");
    assert!(stdout(&usage).starts_with("usage: pact-sign verify-envelope-hash"));
}
