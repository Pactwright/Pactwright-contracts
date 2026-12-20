//! Integration tests for `pact-sign condition-hash` (#159).

mod support;

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;
use support::assert_exit;

fn run_stdin(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pact-sign");
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().expect("wait pact-sign")
}

fn temp_file(name: &str, contents: &[u8]) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pact-sign-condition-hash-{}-{nanos}-{name}",
        std::process::id()
    ));
    fs::write(&path, contents).unwrap();
    path
}

fn load_vector_cases() -> Vec<Value> {
    let path = format!(
        "{}/../../test-vectors/condition_hash.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let raw = fs::read_to_string(&path).unwrap();
    let doc: Value = serde_json::from_str(&raw).unwrap();
    doc["cases"].as_array().unwrap().clone()
}

/// Recursively reverse the key insertion order of every JSON object while preserving array order
/// and adding irregular whitespace between structural tokens.
fn reverse_object_keys(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<String> = map
                .iter()
                .rev()
                .map(|(k, v)| {
                    format!(
                        "  {} : \t {}",
                        serde_json::to_string(k).unwrap(),
                        reverse_object_keys(v)
                    )
                })
                .collect();
            // Also rotate by 1 if >1 keys so order differs even for 2-key objects
            if entries.len() > 1 {
                entries.rotate_left(1);
            }
            format!("{{\n{}\n}}", entries.join(" , \n "))
        }
        Value::Array(items) => {
            let rendered: Vec<String> = items.iter().map(reverse_object_keys).collect();
            format!("[ {} ]", rendered.join(" , \t "))
        }
        other => serde_json::to_string(other).unwrap(),
    }
}

#[test]
fn matches_all_test_vectors_via_stdin_and_file() {
    for case in load_vector_cases() {
        let name = case["name"].as_str().unwrap();
        let expected = case["output"].as_str().unwrap();
        let condition = &case["input"]["condition"];

        // Compact JSON via --stdin
        let compact = serde_json::to_string(condition).unwrap();
        let out = run_stdin(&["condition-hash", "--stdin"], compact.as_bytes());
        assert_exit(&out, 0, &format!("{name} --stdin compact"));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);

        // Pretty-printed (whitespace + newlines) JSON via --file
        let pretty = serde_json::to_string_pretty(condition).unwrap();
        let path = temp_file("pretty.json", pretty.as_bytes());
        let out = support::run(&["condition-hash", "--file", path.to_str().unwrap()]);
        let _ = fs::remove_file(&path);
        assert_exit(&out, 0, &format!("{name} --file pretty"));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);

        // --file=<path> form
        let path_eq = temp_file("eq.json", compact.as_bytes());
        let arg = format!("--file={}", path_eq.to_str().unwrap());
        let out = support::run(&["condition-hash", &arg]);
        let _ = fs::remove_file(&path_eq);
        assert_exit(&out, 0, &format!("{name} --file="));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);

        // --file - reads stdin
        let out = run_stdin(&["condition-hash", "--file", "-"], compact.as_bytes());
        assert_exit(&out, 0, &format!("{name} --file -"));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
    }
}

#[test]
fn key_reordering_and_whitespace_are_invariant_across_nested_objects() {
    for case in load_vector_cases() {
        let name = case["name"].as_str().unwrap();
        let expected = case["output"].as_str().unwrap();
        let condition = &case["input"]["condition"];

        let spaced = reverse_object_keys(condition);

        let out = run_stdin(&["condition-hash", "--stdin"], spaced.as_bytes());
        assert_exit(&out, 0, &format!("{name} reordered+spaced"));
        assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), expected);
    }
}

#[test]
fn array_element_order_is_preserved_not_sorted() {
    let a = br#"{"items":["first","second"],"nested":{"b":2,"a":1}}"#;
    let b = br#"{"nested":{"a":1,"b":2},"items":["second","first"]}"#;

    let out_a = run_stdin(&["condition-hash", "--stdin"], a);
    let out_b = run_stdin(&["condition-hash", "--stdin"], b);
    assert_exit(&out_a, 0, "array order a");
    assert_exit(&out_b, 0, "array order b");
    assert_ne!(out_a.stdout, out_b.stdout);
}

#[test]
fn unicode_and_escaped_characters_canonicalize_identically() {
    let literal = "{\"note\":\"Café — line1\\nline2 \\\"ok\\\" \\\\\",\"k\":1}";
    let escaped = "{ \"k\" : 1 , \"note\" : \"Caf\\u00e9 \\u2014 line1\\nline2 \\\"ok\\\" \\\\\" }";

    let out_literal = run_stdin(&["condition-hash", "--stdin"], literal.as_bytes());
    let out_escaped = run_stdin(&["condition-hash", "--stdin"], escaped.as_bytes());
    assert_exit(&out_literal, 0, "literal unicode");
    assert_exit(&out_escaped, 0, "escaped unicode");

    let digest_literal = String::from_utf8(out_literal.stdout).unwrap();
    let digest_escaped = String::from_utf8(out_escaped.stdout).unwrap();
    assert_eq!(digest_literal, digest_escaped);
    assert_eq!(digest_literal.trim().len(), 64);
}

#[test]
fn invalid_inputs_and_usage_fail_closed() {
    // Argument errors -> exit 1
    for args in [
        vec!["condition-hash"],
        vec!["condition-hash", "--file"],
        vec!["condition-hash", "--file="],
        vec!["condition-hash", "--stdin", "--stdin"],
        vec!["condition-hash", "--file", "a.json", "--stdin"],
        vec!["condition-hash", "--unknown"],
        vec!["condition-hash", "positional.json"],
    ] {
        let out = support::run(&args);
        assert_exit(&out, 1, &format!("{args:?}"));
        assert!(out.stdout.is_empty());
    }

    // Empty, malformed, non-object, and non-UTF-8 stdin -> exit 1
    let bad_inputs: &[(&str, &[u8])] = &[
        ("empty", b""),
        ("whitespace", b"   \n\t  "),
        ("malformed json", b"{\"kind\":"),
        ("trailing comma", b"{\"kind\":\"purchase\",}"),
        ("top-level array", b"[\"a\", \"b\"]"),
        ("top-level string", b"\"purchase\""),
        ("top-level number", b"42"),
        ("top-level null", b"null"),
        ("top-level bool", b"true"),
        ("invalid utf8", b"{\"k\":\"\xff\xfe\"}"),
    ];
    for (label, payload) in bad_inputs {
        let out = run_stdin(&["condition-hash", "--stdin"], payload);
        assert_exit(&out, 1, label);
        assert!(out.stdout.is_empty(), "{label} wrote stdout");

        let json_out = run_stdin(&["--json", "condition-hash", "--stdin"], payload);
        assert_exit(&json_out, 1, &format!("{label} --json"));
        let err: Value = serde_json::from_slice(&json_out.stderr).unwrap();
        assert_eq!(err["ok"], false);
        assert_eq!(err["code"], "usage");
    }

    // Oversized input (> 1 MiB) -> exit 1
    let oversized = vec![b' '; 1024 * 1024 + 1];
    let out = run_stdin(&["condition-hash", "--stdin"], &oversized);
    assert_exit(&out, 1, "oversized stdin");

    // Missing file -> exit 3 (I/O)
    let missing =
        std::env::temp_dir().join(format!("pact-sign-missing-{}.json", std::process::id()));
    let out = support::run(&[
        "--json",
        "condition-hash",
        "--file",
        missing.to_str().unwrap(),
    ]);
    assert_exit(&out, 3, "missing file");
    assert!(out.stdout.is_empty());
    let err: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(err["ok"], false);
    assert_eq!(err["code"], "io");
}
