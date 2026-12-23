//! `pact-sign batch-verify`: NDJSON streams of signed attestations and vouchers, built from the
//! committed vectors, with blank, malformed, tampered and oversized lines mixed in.

mod support;

use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

use serde_json::Value;
use support::{assert_exit, cases, run};

static FILES: AtomicUsize = AtomicUsize::new(0);

fn ndjson(content: &[u8]) -> PathBuf {
    let n = FILES.fetch_add(1, Ordering::SeqCst);
    let path =
        std::env::temp_dir().join(format!("pact-sign-batch-{}-{n}.ndjson", std::process::id()));
    std::fs::write(&path, content).unwrap();
    path
}

fn batch(kind: &str, content: &[u8], expected_exit: i32) -> Value {
    let path = ndjson(content);
    let output = run(&[
        "batch-verify",
        "--kind",
        kind,
        "--input",
        path.to_str().unwrap(),
    ]);
    std::fs::remove_file(&path).unwrap();
    assert_exit(&output, expected_exit, kind);
    serde_json::from_slice(&output.stdout).expect("summary is JSON")
}

fn vector_lines(name: &str) -> Vec<String> {
    cases(name)
        .iter()
        .map(|case| case.raw().to_string())
        .collect()
}

/// A verdict record with the payload flat beside the signature.
fn flat_verdict() -> String {
    let case = &cases("verdict_attestation")[0];
    let payload = case.verdict_json();
    format!(
        "{},\"signature\":\"{}\",\"pubkey\":\"{}\"}}",
        payload.trim_end_matches('}'),
        case.get("signature"),
        case.get("signer_public_key")
    )
}

fn nested_verdict(amount: &str) -> String {
    let case = &cases("verdict_attestation")[0];
    let payload = case.verdict_json().replace(
        &format!("\"amount\":\"{}\"", case.input("amount")),
        &format!("\"amount\":\"{amount}\""),
    );
    format!(
        "{{\"attestation\":{payload},\"signature\":\"{}\",\"public_key\":\"{}\"}}",
        case.get("signature"),
        case.get("signer_public_key")
    )
}

fn failure_lines(summary: &Value) -> Vec<u64> {
    summary["failures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|failure| failure["line"].as_u64().unwrap())
        .collect()
}

fn reason(summary: &Value, line: u64) -> String {
    summary["failures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|failure| failure["line"] == line)
        .and_then(|failure| failure["reason"].as_str())
        .unwrap_or_else(|| panic!("no failure on line {line}: {summary}"))
        .to_string()
}

#[test]
fn every_verdict_vector_verifies_in_one_run() {
    let lines = vector_lines("verdict_attestation");
    let summary = batch("verdict", (lines.join("\n") + "\n").as_bytes(), 0);
    assert_eq!(summary["kind"], "verdict");
    assert_eq!(summary["total"], lines.len());
    assert_eq!(summary["valid"], lines.len());
    assert_eq!(summary["invalid"], 0);
    assert_eq!(summary["failures"], Value::Array(vec![]));
}

#[test]
fn every_usage_vector_verifies_in_one_run() {
    let lines = vector_lines("usage_voucher");
    let summary = batch("usage", lines.join("\n").as_bytes(), 0);
    assert_eq!(summary["total"], lines.len());
    assert_eq!(summary["valid"], lines.len());
}

#[test]
fn a_bad_line_is_recorded_and_checking_carries_on() {
    let good = nested_verdict(&cases("verdict_attestation")[0].input("amount"));
    let content = [
        good.as_str(),                                   // 1 valid
        "",                                              // 2 blank, skipped
        "{\"attestation\": {\"pact_id\": ",              // 3 malformed JSON
        flat_verdict().as_str(),                         // 4 valid, flat form
        nested_verdict("7500001").as_str(),              // 5 tampered amount
        "{\"attestation\": {}, \"public_key\": \"00\"}", // 6 no signature
        "   ",                                           // 7 blank
        "[1, 2, 3]",                                     // 8 not an object
    ]
    .join("\n")
        + "\n\n";
    let summary = batch("verdict", content.as_bytes(), 2);
    assert_eq!(summary["total"], 6);
    assert_eq!(summary["valid"], 2);
    assert_eq!(summary["invalid"], 4);
    assert_eq!(failure_lines(&summary), [3, 5, 6, 8]);
    assert!(reason(&summary, 3).starts_with("malformed: "), "{summary}");
    assert!(
        reason(&summary, 5).starts_with("invalid signature: "),
        "{summary}"
    );
    assert!(reason(&summary, 6).contains("signature"), "{summary}");
    assert!(reason(&summary, 8).contains("JSON object"), "{summary}");
}

#[test]
fn records_of_the_other_kind_are_invalid() {
    let lines = vector_lines("usage_voucher");
    let summary = batch("verdict", lines.join("\n").as_bytes(), 2);
    assert_eq!(summary["valid"], 0);
    assert_eq!(summary["invalid"], lines.len());
}

#[test]
fn a_wrong_key_is_a_signature_failure() {
    let line = nested_verdict(&cases("verdict_attestation")[0].input("amount")).replace(
        &cases("verdict_attestation")[0].get("signer_public_key"),
        &support::public_key_for_seed(3),
    );
    let summary = batch("verdict", line.as_bytes(), 2);
    assert!(
        reason(&summary, 1).starts_with("invalid signature: "),
        "{summary}"
    );
}

#[test]
fn empty_input_and_line_endings_are_handled() {
    let summary = batch("usage", b"", 0);
    assert_eq!(
        (summary["total"].as_u64(), summary["valid"].as_u64()),
        (Some(0), Some(0))
    );
    let summary = batch("usage", b"\n\n  \n", 0);
    assert_eq!(summary["total"], 0);

    let lines = vector_lines("usage_voucher");
    let crlf = lines.join("\r\n") + "\r\n";
    let summary = batch("usage", crlf.as_bytes(), 0);
    assert_eq!(summary["valid"], lines.len());
    // No trailing newline on the last record.
    let summary = batch("usage", lines.join("\n").trim_end().as_bytes(), 0);
    assert_eq!(summary["valid"], lines.len());
}

#[test]
fn an_oversized_or_binary_line_fails_alone() {
    let good = vector_lines("usage_voucher").remove(0);
    let mut content = Vec::new();
    content.extend_from_slice(b"{\"pad\":\"");
    content.extend(std::iter::repeat_n(b'a', 1024 * 1024 + 10));
    content.extend_from_slice(b"\"}\n");
    content.extend_from_slice(&[0xff, 0xfe, b'\n']);
    content.extend_from_slice(good.as_bytes());
    content.push(b'\n');
    let summary = batch("usage", &content, 2);
    assert_eq!(summary["total"], 3);
    assert_eq!(summary["valid"], 1);
    assert_eq!(failure_lines(&summary), [1, 2]);
    assert!(
        reason(&summary, 1).contains("maximum line length"),
        "{summary}"
    );
    assert!(reason(&summary, 2).contains("UTF-8"), "{summary}");
}

#[test]
fn stdin_can_be_the_input() {
    let lines = vector_lines("usage_voucher").join("\n");
    let mut child = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["batch-verify", "--kind", "usage", "--input", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(lines.as_bytes())
        .unwrap();
    let output: Output = child.wait_with_output().unwrap();
    assert_exit(&output, 0, "stdin");
    let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(summary["valid"], cases("usage_voucher").len());
}

#[test]
fn command_errors_print_no_summary() {
    for (args, needle) in [
        (vec!["batch-verify", "--input", "x"], "missing --kind"),
        (
            vec!["batch-verify", "--kind", "receipt", "--input", "x"],
            "--kind: expected",
        ),
        (vec!["batch-verify", "--kind", "usage"], "missing --input"),
        (
            vec![
                "batch-verify",
                "--kind",
                "usage",
                "--input",
                "/nonexistent/batch.ndjson",
            ],
            "cannot open",
        ),
        (
            vec![
                "batch-verify",
                "--kind",
                "usage",
                "--input",
                "a",
                "--strict",
            ],
            "unknown flag",
        ),
    ] {
        let output = run(&args);
        let expected = if needle == "cannot open" { 3 } else { 1 };
        assert_exit(&output, expected, &format!("{args:?}"));
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(needle),
            "{args:?}"
        );
    }
}
