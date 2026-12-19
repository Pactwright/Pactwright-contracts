//! #160: one exit-code table for every subcommand (0 ok, 1 usage/parse, 2 crypto/verify,
//! 3 I/O) and the `--json` error envelope on stderr.

mod support;

use std::process::{Command, Output};

use serde_json::Value;
use support::{assert_exit, cases};

const USAGE: i32 = 1;
const VERIFY: i32 = 2;
const IO: i32 = 3;

fn run_env(args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_pact-sign"));
    command
        .args(args)
        .env_remove("PACT_SIGN_SECRET")
        .env_remove("PACT_SIGN_SECRET_HEX");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().unwrap()
}

fn run(args: &[&str]) -> Output {
    run_env(args, &[])
}

/// The stderr of a `--json` failure: exactly one envelope line with three fields.
fn envelope(output: &Output) -> Value {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 1, "one envelope line expected, got: {stderr}");
    let value: Value = serde_json::from_str(lines[0]).expect("stderr is JSON");
    assert_eq!(value["ok"], false);
    assert_eq!(value.as_object().unwrap().len(), 3, "{value}");
    assert!(value["message"].as_str().is_some_and(|m| !m.is_empty()));
    value
}

/// Arguments and the environment variables to run them with.
type Case<'a> = (Vec<&'a str>, Vec<(&'a str, &'a str)>);

fn hex64(byte: &str) -> String {
    byte.repeat(32)
}

fn missing_path(name: &str) -> String {
    std::env::temp_dir()
        .join(format!(
            "pact-sign-exit-codes-{}-{name}",
            std::process::id()
        ))
        .to_string_lossy()
        .into_owned()
}

#[test]
fn success_exits_zero_with_nothing_on_stderr_even_with_json() {
    for args in [
        vec!["stroops", "--to-stroops", "1"],
        vec!["--json", "stroops", "--from-stroops", "1"],
        vec!["keygen", "--seed", &hex64("07"), "--json"],
        vec!["--help"],
        vec!["inspect-cert", "--help"],
    ] {
        let out = run(&args);
        assert_exit(&out, 0, &format!("{args:?}"));
        assert!(
            out.stderr.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn usage_and_parse_errors_exit_one() {
    let seed = hex64("07");
    let cases: Vec<Case> = vec![
        (vec![], vec![]),
        (vec!["no-such-command"], vec![]),
        (vec!["verdict"], vec![]),
        (vec!["usage", &seed], vec![]),
        (
            vec!["usage", "zz", "1"],
            vec![("PACT_SIGN_SECRET_HEX", &seed)],
        ),
        (
            vec!["usage", &seed, "lots"],
            vec![("PACT_SIGN_SECRET_HEX", &seed)],
        ),
        (
            vec!["pact-id", "not-an-address", "G", "G", "1", &seed],
            vec![],
        ),
        (vec!["pubkey"], vec![]),
        (vec!["keygen", "--seed", "abc"], vec![]),
        (
            vec![
                "verify-merkle",
                "--leaf",
                "zz",
                "--root",
                &seed,
                "--proof",
                "[]",
            ],
            vec![],
        ),
        (vec!["stroops", "--to-stroops", "0.00000001"], vec![]),
        (vec!["inspect-cert"], vec![]),
    ];
    for (args, env) in cases {
        let out = run_env(&args, &env);
        assert_exit(&out, USAGE, &format!("{args:?}"));
        let mut json_args = vec!["--json"];
        json_args.extend(&args);
        assert_eq!(
            envelope(&run_env(&json_args, &env))["code"],
            "usage",
            "{args:?}"
        );
    }
}

#[test]
fn wrong_signature_and_failed_proofs_exit_two() {
    let case = &cases("usage_voucher")[0];
    let mut signature = case.get("signature");
    let last = if signature.ends_with('0') { "1" } else { "0" };
    signature.replace_range(signature.len() - 1.., last);
    let voucher = case.usage_json();
    let public_key = case.get("signer_public_key");
    let out = run(&["verify-usage", &voucher, &signature, &public_key]);
    assert_exit(&out, VERIFY, "wrong signature");

    let out = run(&["verify-usage", &voucher, &signature, &public_key, "--json"]);
    assert_exit(&out, VERIFY, "wrong signature --json");
    assert_eq!(envelope(&out)["code"], "verify");
    assert!(out.stdout.is_empty());

    let (leaf, root) = (hex64("11"), hex64("22"));
    let out = run(&[
        "--json",
        "verify-merkle",
        "--leaf",
        &leaf,
        "--root",
        &root,
        "--proof",
        "[]",
    ]);
    assert_exit(&out, VERIFY, "merkle mismatch");
    assert_eq!(envelope(&out)["code"], "verify");
}

#[test]
fn missing_input_files_exit_three() {
    let pact_id = hex64("01");
    let seed = hex64("07");
    let missing = missing_path("input.json");
    let at_missing = format!("@{missing}");
    let sig = "00".repeat(64);
    let cases: Vec<Vec<&str>> = vec![
        vec!["inspect-cert", &missing],
        vec!["verify-merkle", "--certificate", &missing],
        vec!["sign-delivery", &pact_id, "--body-file", &missing],
        vec!["verify-delivery", &pact_id, &missing, &sig, &seed],
        vec!["verify-usage", &at_missing, &sig, &seed],
        vec![
            "verify-verdict",
            "--attestation",
            &at_missing,
            "--signature",
            &sig,
            "--pubkey",
            &seed,
        ],
        vec!["verify-vectors", "--dir", &missing],
    ];
    for args in cases {
        let out = run_env(&args, &[("PACT_SIGN_SECRET_HEX", &seed)]);
        assert_exit(&out, IO, &format!("{args:?}"));
        let mut json_args = args.clone();
        json_args.push("--json");
        let out = run_env(&json_args, &[("PACT_SIGN_SECRET_HEX", &seed)]);
        assert_eq!(envelope(&out)["code"], "io", "{args:?}");
    }
}

#[test]
fn json_flag_works_before_or_after_the_command_and_keeps_the_payload_flag() {
    let before = run(&["--json", "no-such-command"]);
    let after = run(&["no-such-command", "--json"]);
    assert_eq!(envelope(&before), envelope(&after));

    // `--json <payload>` is still verify-usage's named payload argument.
    let case = &cases("usage_voucher")[0];
    let voucher = case.usage_json();
    let named = [
        "verify-usage",
        "--json",
        voucher.as_str(),
        "--signature",
        &case.get("signature"),
        "--pubkey",
        &case.get("signer_public_key"),
    ];
    let out = run(&named);
    assert_exit(&out, 0, "named --json payload");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "valid");
    let mut both = vec!["--json"];
    both.extend(named);
    assert_exit(&run(&both), 0, "global --json plus named --json payload");
}

#[test]
fn human_errors_keep_the_pact_sign_prefix() {
    let out = run(&["no-such-command"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.starts_with("pact-sign: unknown command `no-such-command`"),
        "{stderr}"
    );
    assert!(serde_json::from_str::<Value>(stderr.trim()).is_err());
}

#[test]
fn secret_material_never_appears_in_errors() {
    // Well-formed-looking but invalid secrets: the error must name the variable, not the value.
    let bad_hex = format!("{}zz", "ab".repeat(31));
    let bad_seed = format!("S{}", "A".repeat(55));
    let pact_id = hex64("01");
    for (var, value) in [
        ("PACT_SIGN_SECRET_HEX", bad_hex.as_str()),
        ("PACT_SIGN_SECRET", bad_seed.as_str()),
    ] {
        for json in [false, true] {
            let mut args = vec!["usage", pact_id.as_str(), "1"];
            if json {
                args.push("--json");
            }
            let out = run_env(&args, &[(var, value)]);
            assert_exit(&out, USAGE, var);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(stderr.contains(var), "{stderr}");
            assert!(!stderr.contains(value), "secret leaked: {stderr}");
        }
    }
    let seed = format!("{}zz", "cd".repeat(31));
    let out = run(&["--json", "keygen", "--seed", &seed]);
    assert_eq!(envelope(&out)["code"], "usage");
    assert!(!String::from_utf8_lossy(&out.stderr).contains(&seed));
}
