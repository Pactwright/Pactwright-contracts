//! #165: `pact-sign diff-vectors <dir_a> <dir_b>` reports field-level drift between two vector
//! directories, exiting 0 when identical and 2 when any file, case or value differs.

mod support;

use std::{fs, path::PathBuf};

use serde_json::Value;
use support::{assert_exit, run};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("pact-sign-diff-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn write(&self, file: &str, text: &str) {
        fs::write(self.path.join(file), text).unwrap();
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn diff(a: &TempDir, b: &TempDir) -> std::process::Output {
    run(&[
        "diff-vectors",
        a.path.to_str().unwrap(),
        b.path.to_str().unwrap(),
    ])
}

fn text(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn vector(name: &str, output: &str) -> String {
    format!(
        "{{
  \"version\": 1,
  \"formula\": \"sha256(x)\",
  \"cases\": [
    {{\"name\": \"{name}\", \"input\": {{\"a\": 1}}, \"output\": \"{output}\"}}
  ]
}}"
    )
}

#[test]
fn identical_directories_exit_zero() {
    let a = TempDir::new("same-a");
    let b = TempDir::new("same-b");
    a.write("nonce.json", &vector("one", "aa"));
    b.write("nonce.json", &vector("one", "aa"));
    let out = diff(&a, &b);
    assert_exit(&out, 0, "identical");
    assert!(text(&out).contains("identical"), "{}", text(&out));
}

#[test]
fn key_order_and_whitespace_are_not_reported_as_drift() {
    let a = TempDir::new("format-a");
    let b = TempDir::new("format-b");
    a.write("nonce.json", &vector("one", "aa"));
    let reordered = "{\"cases\":[{\"output\":\"aa\",\"input\":{\"a\":1},\"name\":\"one\"}],\"formula\":\"sha256(x)\",\"version\":1}";
    b.write("nonce.json", reordered);
    let out = diff(&a, &b);
    assert_exit(&out, 0, "reordered keys");
    assert!(text(&out).contains("identical"), "{}", text(&out));
}

#[test]
fn changed_digest_reports_the_case_and_field() {
    let a = TempDir::new("drift-a");
    let b = TempDir::new("drift-b");
    a.write("merkle.json", &vector("leaf", "aaaa"));
    b.write("merkle.json", &vector("leaf", "bbbb"));
    let out = diff(&a, &b);
    assert_exit(&out, 2, "changed digest");
    let out_text = text(&out);
    assert!(out_text.contains("file merkle.json"), "{out_text}");
    assert!(out_text.contains("~ case `leaf`"), "{out_text}");
    assert!(out_text.contains("output:"), "{out_text}");
    assert!(out_text.contains("- aaaa"), "{out_text}");
    assert!(out_text.contains("+ bbbb"), "{out_text}");
}

#[test]
fn added_and_removed_cases_and_files_are_flagged() {
    let a = TempDir::new("sets-a");
    let b = TempDir::new("sets-b");
    a.write(
        "nonce.json",
        "{\"version\":1,\"cases\":[{\"name\":\"keep\",\"output\":\"aa\"},{\"name\":\"gone\",\"output\":\"01\"}]}",
    );
    b.write(
        "nonce.json",
        "{\"version\":1,\"cases\":[{\"name\":\"keep\",\"output\":\"aa\"},{\"name\":\"new\",\"output\":\"02\"}]}",
    );
    a.write("pact_id.json", &vector("x", "11"));
    b.write("pact_id.json", &vector("x", "11"));
    b.write("extra.json", &vector("only-b", "22"));
    let out = diff(&a, &b);
    assert_exit(&out, 2, "added/removed");
    let out_text = text(&out);
    let label = |dir: &TempDir| dir.path.file_name().unwrap().to_str().unwrap().to_string();
    assert!(
        out_text.contains(&format!("- case `gone` only in {}", label(&a))),
        "{out_text}"
    );
    assert!(
        out_text.contains(&format!("+ case `new` only in {}", label(&b))),
        "{out_text}"
    );
    assert!(out_text.contains("file extra.json"), "{out_text}");
    assert!(out_text.contains("+ file only in"), "{out_text}");
    // pact_id.json is identical and must not be listed.
    assert!(!out_text.contains("file pact_id.json"), "{out_text}");

    // Extra file only in dir_a is flagged too.
    let a2 = TempDir::new("sets-a2");
    let b2 = TempDir::new("sets-b2");
    a2.write("only_a.json", &vector("x", "11"));
    b2.write("common.json", &vector("x", "11"));
    a2.write("common.json", &vector("x", "11"));
    let out = diff(&a2, &b2);
    assert_exit(&out, 2, "only in a");
    assert!(text(&out).contains("- file only in"), "{}", text(&out));
}

#[test]
fn missing_directories_and_bad_input_fail_closed() {
    let a = TempDir::new("bad-a");
    a.write("broken.json", "{ not json");
    let good = TempDir::new("bad-b");
    good.write("broken.json", &vector("x", "11"));
    assert_exit(&diff(&a, &good), 1, "invalid JSON");

    let empty = TempDir::new("empty");
    assert_exit(&diff(&a, &empty), 1, "invalid JSON vs empty");

    let odd = TempDir::new("bad-cases");
    odd.write("v.json", "{\"cases\":{\"x\":1}}");
    assert_exit(&diff(&odd, &odd), 1, "cases is not an array");

    let missing = a.path.join("does-not-exist");
    let out = run(&[
        "diff-vectors",
        a.path.to_str().unwrap(),
        missing.to_str().unwrap(),
    ]);
    assert_exit(&out, 3, "missing directory");

    assert_exit(&run(&["diff-vectors"]), 1, "no args");
    assert_exit(
        &run(&["diff-vectors", a.path.to_str().unwrap()]),
        1,
        "one arg",
    );
    assert_exit(
        &run(&[
            "diff-vectors",
            "--verbose",
            a.path.to_str().unwrap(),
            good.path.to_str().unwrap(),
        ]),
        1,
        "unknown flag",
    );
    let help = run(&["diff-vectors", "--help"]);
    assert_exit(&help, 0, "help");
    assert!(String::from_utf8_lossy(&help.stdout).starts_with("usage: pact-sign diff-vectors"));
}

#[test]
fn json_failure_envelope_has_code_verify() {
    let a = TempDir::new("json-a");
    let b = TempDir::new("json-b");
    a.write("v.json", &vector("x", "aa"));
    b.write("v.json", &vector("x", "bb"));
    let out = run(&[
        "--json",
        "diff-vectors",
        a.path.to_str().unwrap(),
        b.path.to_str().unwrap(),
    ]);
    assert_exit(&out, 2, "json drift");
    let stderr: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(stderr["code"], "verify");
}

#[test]
fn real_test_vectors_are_identical_to_themselves() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../test-vectors");
    let out = run(&["diff-vectors", dir.to_str().unwrap(), dir.to_str().unwrap()]);
    assert_exit(&out, 0, "self diff");
    assert!(text(&out).contains("identical"), "{}", text(&out));
}
