//! `--stdin` JSON piping and `PACT_SIGN_SECRET_HEX` across the signing commands.

use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Output, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::json;

const SEED_7: &str = "0707070707070707070707070707070707070707070707070707070707070707";
const SEED_9: &str = "0909090909090909090909090909090909090909090909090909090909090909";

fn run_with_stdin(args: &[&str], envs: &[(&str, &str)], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .envs(envs.iter().copied())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn pact-sign");
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().expect("wait pact-sign")
}

fn run_with_file_stdin(args: &[&str], envs: &[(&str, &str)], input: PathBuf) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .envs(envs.iter().copied())
        .stdin(Stdio::from(fs::File::open(input).unwrap()))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run pact-sign")
}

fn verdict_payload() -> String {
    json!({
        "pact_id": "01".repeat(32),
        "condition_hash": "02".repeat(32),
        "envelope_hash": "03".repeat(32),
        "verdict": "allow",
        "amount": "7500000",
        "issued_ledger": 123456,
    })
    .to_string()
}

#[test]
fn verdict_reads_json_from_stdin_and_signs_with_env_secret() {
    let out = run_with_stdin(
        &["verdict", "--stdin"],
        &[("PACT_SIGN_SECRET_HEX", SEED_7)],
        verdict_payload().as_bytes(),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "5fde36a06258ba0d15840be2dce67ad92cf1c155f8eeb4cb59c66205b130909cc9a9c11b03531c25c4b147f489ac5cce02fa301c42a542dab0d60ae9baeab704"
    );
}

#[test]
fn usage_reads_json_from_stdin_and_signs_with_env_secret() {
    let payload = json!({
        "pact_id": "01".repeat(32),
        "units": 12,
    })
    .to_string();
    let out = run_with_stdin(
        &["usage", "--stdin"],
        &[("PACT_SIGN_SECRET_HEX", SEED_9)],
        payload.as_bytes(),
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "496a55cbaf35385c86848311a15849e670d2f579e42882ac4d5a41a6963c6c56f1e8e4afd8fa6a44dba23cc73fc299d211a6b076e199abfa8a2fefcfd640f300"
    );
}

#[test]
fn pact_id_reads_json_from_stdin() {
    let payload = json!({
        "contract": "CACAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAINCW",
        "buyer": "GCFIRY65OQE7DFP5KLNS2PF2LVZMUZYJX4OZIEQ36N2IQANUB5XVYOJR",
        "seller": "GCATS5YOVB6ROX2WUNKGNQ2MP3GMXDMKSG2O4N5CLX3A6W4PZGZZI55U",
        "nonce": 0,
        "condition_hash": "11".repeat(32),
    })
    .to_string();
    let out = run_with_stdin(&["pact-id", "--stdin"], &[], payload.as_bytes());
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "f64c56daa5e43b31ca4c6a759aa2f3b91cd1029bffdf66a8eb8ac57a2c6bd206"
    );
}

#[test]
fn empty_stdin_fails_cleanly_with_exit_1() {
    let out = run_with_stdin(
        &["verdict", "--stdin"],
        &[("PACT_SIGN_SECRET_HEX", SEED_7)],
        b"",
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.to_lowercase().contains("empty"), "{stderr}");
    assert!(out.stdout.is_empty());
}

#[test]
fn malformed_json_reports_line_and_column_and_exits_1() {
    let out = run_with_stdin(
        &["verdict", "--stdin"],
        &[("PACT_SIGN_SECRET_HEX", SEED_7)],
        b"{\"pact_id\": ",
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("line"), "{stderr}");
    assert!(stderr.contains("column"), "{stderr}");
    assert!(out.stdout.is_empty());
}

#[test]
fn oversized_stdin_is_rejected_cleanly() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "pact-sign-oversized-{}-{nanos}.json",
        std::process::id()
    ));
    let mut big = Vec::with_capacity(1024 * 1024 + 16);
    big.extend_from_slice(b"{\"padding\":\"");
    big.resize(1024 * 1024 + 16, b'a');
    fs::write(&path, big).unwrap();

    let out = run_with_file_stdin(
        &["usage", "--stdin"],
        &[("PACT_SIGN_SECRET_HEX", SEED_9)],
        path.clone(),
    );
    fs::remove_file(path).unwrap();
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("1 MiB") || stderr.contains("maximum"),
        "{stderr}"
    );
    assert!(out.stdout.is_empty());
}

#[test]
fn argument_mode_still_works_with_hex_secret_env() {
    let out = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(["usage", &"01".repeat(32), "12"])
        .env("PACT_SIGN_SECRET_HEX", SEED_9)
        .output()
        .expect("run pact-sign");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        "496a55cbaf35385c86848311a15849e670d2f579e42882ac4d5a41a6963c6c56f1e8e4afd8fa6a44dba23cc73fc299d211a6b076e199abfa8a2fefcfd640f300"
    );
}
