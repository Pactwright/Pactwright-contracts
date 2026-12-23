//! #159: `pact-sign condition-hash` matches `test-vectors/condition_hash.json` and is
//! invariant to key order and whitespace, while invalid input fails closed.

mod support;

use std::{
    io::Write,
    process::{Command, Output, Stdio},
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
        .unwrap();
    // The child may exit before reading stdin (for example on a usage error).
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn run_file(path: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["condition-hash", "--file", path])
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn vectors() -> Vec<Value> {
    let text = std::fs::read_to_string(format!(
        "{}/../../test-vectors/condition_hash.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let root: Value = serde_json::from_str(&text).unwrap();
    root["cases"].as_array().unwrap().clone()
}

#[test]
fn condition_hash_matches_every_vector_case() {
    for case in vectors() {
        let name = case["name"].as_str().unwrap();
        let input = case["input"].to_string();
        let expected = case["output"].as_str().unwrap();

        let out = run_stdin(&["condition-hash", "--stdin"], input.as_bytes());
        assert_exit(&out, 0, name);
        assert_eq!(stdout(&out), format!("{expected}\n"), "{name}");
        assert!(out.stderr.is_empty(), "{name}");

        // The bare condition object (no `{"condition": ...}` wrapper) has the same hash.
        let bare = case["input"]["condition"].to_string();
        let out = run_stdin(&["condition-hash", "--stdin"], bare.as_bytes());
        assert_exit(&out, 0, name);
        assert_eq!(stdout(&out), format!("{expected}\n"), "{name} bare");
    }
}

#[test]
fn condition_hash_key_order_and_whitespace_do_not_change_the_digest() {
    for case in vectors() {
        let name = case["name"].as_str().unwrap();
        let expected = format!("{}\n", case["output"].as_str().unwrap());

        // Pretty-printed with reversed key order at every level.
        let condition = &case["input"]["condition"];
        let reordered = reverse_keys(condition).to_string();
        let out = run_stdin(&["condition-hash", "--stdin"], reordered.as_bytes());
        assert_exit(&out, 0, name);
        assert_eq!(stdout(&out), expected, "{name} reordered");

        // Pretty-printed with newlines, indentation and spaces around structural tokens.
        let spaced = format!(
            "\n  {}\n\n",
            serde_json::to_string_pretty(condition).unwrap()
        );
        let out = run_stdin(&["condition-hash", "--stdin"], spaced.as_bytes());
        assert_exit(&out, 0, name);
        assert_eq!(stdout(&out), expected, "{name} spaced");
    }
}

/// A JSON value with object keys inserted in reverse order (arrays keep their order).
fn reverse_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.reverse();
            let mut out = serde_json::Map::new();
            for (key, item) in entries {
                out.insert(key.clone(), reverse_keys(item));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(reverse_keys).collect()),
        other => other.clone(),
    }
}

#[test]
fn condition_hash_file_input_matches_stdin() {
    let dir = std::env::temp_dir().join(format!("pact-sign-condition-hash-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("condition.json");
    let case = &vectors()[0];
    std::fs::write(&path, case["input"].to_string()).unwrap();

    let out = run_file(path.to_str().unwrap());
    assert_exit(&out, 0, "file");
    assert_eq!(
        stdout(&out),
        format!("{}\n", case["output"].as_str().unwrap())
    );

    let out = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["condition-hash", &format!("--file={}", path.display())])
        .output()
        .unwrap();
    assert_exit(&out, 0, "--file=");
    assert_eq!(
        stdout(&out),
        format!("{}\n", case["output"].as_str().unwrap())
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn condition_hash_invalid_inputs_fail_closed() {
    let usage_cases: [(&[&str], &[u8]); 8] = [
        (&["condition-hash"], b""),
        (&["condition-hash", "--stdin"], b""),
        (&["condition-hash", "--stdin"], b"   \n"),
        (&["condition-hash", "--stdin"], b"{"),
        (&["condition-hash", "--stdin"], b"{} trailing"),
        (&["condition-hash", "--stdin"], b"[]"),
        (&["condition-hash", "--stdin"], b"\"text\""),
        (
            &["condition-hash", "--stdin"],
            br#"{"condition": "not an object"}"#,
        ),
    ];
    for (args, input) in usage_cases {
        let out = run_stdin(args, input);
        assert_exit(
            &out,
            1,
            &format!("{args:?} {:?}", String::from_utf8_lossy(input)),
        );
        assert!(out.stdout.is_empty(), "{args:?} wrote to stdout");
        assert!(
            String::from_utf8_lossy(&out.stderr).starts_with("pact-sign: "),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for args in [
        vec!["condition-hash", "--unknown"],
        vec!["condition-hash", "--file"],
        vec!["condition-hash", "--file", "a.json", "--stdin"],
        vec!["condition-hash", "--file="],
    ] {
        let out = run_stdin(&args, b"{}");
        assert_exit(&out, 1, &format!("{args:?}"));
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }

    // A missing file is an I/O error (exit 3), not a usage error.
    let missing = std::env::temp_dir().join(format!(
        "pact-sign-condition-hash-missing-{}.json",
        std::process::id()
    ));
    let out = run_file(missing.to_str().unwrap());
    assert_exit(&out, 3, "missing file");
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("could not read"));
}

#[test]
fn condition_hash_help_prints_usage() {
    let out = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["condition-hash", "--help"])
        .output()
        .unwrap();
    assert_exit(&out, 0, "help");
    assert_eq!(
        stdout(&out),
        "usage: pact-sign condition-hash (--file <path> | --stdin)\n"
    );
}
