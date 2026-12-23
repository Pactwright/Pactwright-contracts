//! #162: golden CLI contract tests. Scripts in `scripts/` and external docs rely on these flag
//! names, exit codes and exact output; a breaking change should fail here first.
//!
//! Run with `cargo test --locked -p pact-sign cli_contract`.

use std::{
    io::Write,
    process::{Command, Output, Stdio},
};

const SIGNER_HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

/// The exact `pact-sign --help` output. Treat every character as part of the contract.
const HELP: &str = "\
pact-sign: off-chain pact ids, signatures and offline checks for Pactwright

usage: pact-sign [--json] <command> [args...]

commands:
  pact-id              Compute a pact id exactly as the contract does
  condition-hash       Compute a condition's canonical-JSON SHA-256 digest
  verdict              Sign a verdict attestation with the verifier key
  usage                Sign a usage voucher with the buyer's meter key
  pubkey               Print the public key of PACT_SIGN_SECRET(_HEX)
  keygen               Generate an Ed25519 key, random or from a seed
  verify-verdict       Check a verdict attestation signature offline
  verify-usage         Check a usage voucher signature offline
  sign-delivery        Sign a delivery receipt over the raw response body
  verify-delivery      Check a delivery receipt signature offline
  verify-vectors       Re-derive every test vector file and print a pass/fail table
  verify-merkle        Check a sorted-pair SHA-256 Merkle inclusion proof
  build-merkle         Build a Merkle root and inclusion proofs for 64-hex leaf hashes
  inspect-cert         Summarize a certificate and check its leaf and Merkle proof
  stroops              Convert between decimal amounts and i128 stroops exactly
  verify-envelope-hash Check the SHA-256 of a canonical verdict-v1 envelope
  diff-vectors         Report field-level drift between two test-vector directories
  compute-pact-id      Compute the nonce and pact id from labelled inputs, with the preimage
  compute-receipt-leaf Compute the receipt leaf of a terminal transition
  decode-xdr           Decode a contract struct's ScVal XDR to JSON
  batch-verify         Verify an NDJSON file of verdict or usage signatures

global flags:
  --json           report failures as one JSON object on stderr (inspect-cert, compute-pact-id and compute-receipt-leaf also print their result as JSON)
  --help, -h       show this help; `pact-sign <command> --help` shows one command
  --version, -V    print the version and exit

exit codes: 0 ok, 1 usage or malformed input, 2 cryptographic check failed, 3 input could not be read
";

fn run(args: &[&str], env: &[(&str, &str)]) -> Output {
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

fn run_stdin(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pact-sign"))
        .args(args)
        .env_remove("PACT_SIGN_SECRET")
        .env_remove("PACT_SIGN_SECRET_HEX")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The child may exit before reading stdin (for example on a usage error).
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone()).unwrap()
}

fn assert_ok(output: &Output, context: &str) {
    assert_eq!(
        output.status.code(),
        Some(0),
        "{context}: {}",
        stderr(output)
    );
    assert!(output.stderr.is_empty(), "{context}: {}", stderr(output));
}

#[test]
fn cli_contract_help_is_golden() {
    for args in [&["--help"][..], &["-h"][..], &["help"][..]] {
        let out = run(args, &[]);
        assert_ok(&out, &format!("{args:?}"));
        assert_eq!(stdout(&out), HELP, "{args:?}");
    }
}

#[test]
fn cli_contract_version_is_golden() {
    let expected = format!("pact-sign {}\n", env!("CARGO_PKG_VERSION"));
    for args in [&["--version"][..], &["-V"][..]] {
        let out = run(args, &[]);
        assert_ok(&out, &format!("{args:?}"));
        assert_eq!(stdout(&out), expected, "{args:?}");
    }
}

#[test]
fn cli_contract_each_command_help_prints_its_usage_line() {
    let cases = [
        ("pact-id", "pact-sign pact-id (<contract> <buyer> <seller> <nonce> <condition_hash> | --stdin)"),
        ("condition-hash", "pact-sign condition-hash (--file <path> | --stdin)"),
        ("verdict", "pact-sign verdict (<pact_id> <condition_hash> <envelope_hash> <allow|deny> <amount> <issued_ledger> | --stdin)"),
        ("usage", "pact-sign usage (<pact_id> <units> | --stdin)"),
        ("pubkey", "pact-sign pubkey"),
        ("keygen", "pact-sign keygen [--seed <32-byte-hex>] [--format json|env]"),
        ("verify-verdict", "pact-sign verify-verdict (<attestation> <signature> <pubkey> | --attestation <json|@file> --signature <hex> --pubkey <hex>)"),
        ("verify-usage", "pact-sign verify-usage (<voucher> <signature> <pubkey> | <pact_id> <units> <signature> <pubkey> | --voucher <json|@file> --signature <hex> --pubkey <hex>)"),
        ("sign-delivery", "pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)"),
        ("verify-delivery", "pact-sign verify-delivery (<pact_id> <body-file|-> <signature> <pubkey> | --pact-id <hex> (--body-file <path> | --stdin) --signature <hex> --pubkey <hex>)"),
        ("verify-vectors", "pact-sign verify-vectors [--dir <path>]"),
        ("verify-merkle", "pact-sign verify-merkle (--leaf <hex> --root <hex> --proof <json|path> | --certificate <path|->) [--verbose]"),
        ("inspect-cert", "pact-sign inspect-cert <file|->"),
        ("stroops", "pact-sign stroops (--to-stroops <decimal> | --from-stroops <i128>)"),
    ];
    for (command, usage) in cases {
        let out = run(&[command, "--help"], &[]);
        assert_ok(&out, command);
        assert_eq!(stdout(&out), format!("usage: {usage}\n"), "{command}");
    }
}

#[test]
fn cli_contract_signing_a_known_verdict_vector_is_golden() {
    let out = run(
        &[
            "verdict",
            "0101010101010101010101010101010101010101010101010101010101010101",
            "0202020202020202020202020202020202020202020202020202020202020202",
            "0303030303030303030303030303030303030303030303030303030303030303",
            "allow",
            "7500000",
            "123456",
        ],
        &[("PACT_SIGN_SECRET_HEX", SIGNER_HEX)],
    );
    assert_ok(&out, "verdict");
    assert_eq!(
        stdout(&out),
        "5fde36a06258ba0d15840be2dce67ad92cf1c155f8eeb4cb59c66205b130909cc9a9c11b03531c25c4b147f489ac5cce02fa301c42a542dab0d60ae9baeab704\n"
    );
}

#[test]
fn cli_contract_condition_hash_known_vector_is_golden() {
    let out = run_stdin(
        &["condition-hash", "--stdin"],
        br#"{"kind":"document.translation","criteria":"meaning_preserved","sourceLanguage":"es","targetLanguage":"en"}"#,
    );
    assert_ok(&out, "condition-hash");
    assert_eq!(
        stdout(&out),
        "200316035f8c3b5aabf99e3c7dc8c19d634fee2c822a1451179e226ed7d178f6\n"
    );
}

#[test]
fn cli_contract_no_arguments_exits_nonzero_and_prints_usage() {
    let out = run(&[], &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let text = stderr(&out);
    assert!(text.starts_with("pact-sign: missing command\n"), "{text}");
    assert!(
        text.contains("usage: pact-sign [--json] <command> [args...]"),
        "{text}"
    );
    assert!(text.contains("commands:\n"), "{text}");
}

#[test]
fn cli_contract_unknown_commands_and_flags_are_rejected() {
    let cases: &[&[&str]] = &[
        &["--no-such-flag"],
        &["no-such-command"],
        &["verdict", "--unknown-flag"],
        &["condition-hash", "--bogus"],
        &["stroops", "--bogus"],
        &["--json", "no-such-command"],
    ];
    for args in cases {
        let out = run(args, &[]);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} wrote to stdout");
        let text = stderr(&out);
        if args.first() == Some(&"--json") {
            assert!(
                text.starts_with("{\"ok\":false,\"code\":\"usage\",\"message\":"),
                "{args:?}: {text}"
            );
        } else {
            assert!(text.starts_with("pact-sign: "), "{args:?}: {text}");
        }
    }
}

#[test]
fn cli_contract_invalid_inputs_fail_closed() {
    // Wrong hex, a bad verdict word, a missing argument and a missing signer key all exit 1
    // with nothing on stdout.
    type EnvCase = (
        &'static [&'static str],
        &'static [(&'static str, &'static str)],
    );
    let cases: &[EnvCase] = &[
        (
            &["verdict", "zz", "02", "03", "allow", "1", "1"],
            &[("PACT_SIGN_SECRET_HEX", SIGNER_HEX)],
        ),
        (
            &["verdict", "01", "02", "03", "maybe", "1", "1"],
            &[("PACT_SIGN_SECRET_HEX", SIGNER_HEX)],
        ),
        (
            &["verdict", "01", "02", "03", "allow", "1"],
            &[("PACT_SIGN_SECRET_HEX", SIGNER_HEX)],
        ),
        (
            &[
                "verdict",
                "0101010101010101010101010101010101010101010101010101010101010101",
                "0202020202020202020202020202020202020202020202020202020202020202",
                "0303030303030303030303030303030303030303030303030303030303030303",
                "allow",
                "7500000",
                "123456",
            ],
            &[],
        ),
    ];
    for (args, env) in cases {
        let out = run(args, env);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?} wrote to stdout");
        assert!(stderr(&out).starts_with("pact-sign: "), "{args:?}");
    }

    let out = run_stdin(&["condition-hash", "--stdin"], b"{");
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(stderr(&out).starts_with("pact-sign: "));
}
