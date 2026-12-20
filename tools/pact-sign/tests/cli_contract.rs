//! #162: Golden CLI snapshot tests for `pact-sign` help text, `--version`,
//! unknown flag rejection, no-argument usage output, and exact stdout formats.

mod support;

use std::process::{Command, Output};

use support::{assert_exit, cases};

fn cmd(args: &[&str], env: &[(&str, &str)]) -> Output {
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
    cmd(args, &[])
}

const GOLDEN_HELP: &str = "\
pact-sign: off-chain pact ids, signatures and offline checks for Pactwright

usage: pact-sign [--json] <command> [args...]

commands:
  pact-id          Compute a pact id exactly as the contract does
  verdict          Sign a verdict attestation with the verifier key
  usage            Sign a usage voucher with the buyer's meter key
  pubkey           Print the public key of PACT_SIGN_SECRET(_HEX)
  keygen           Generate an Ed25519 key, random or from a seed
  verify-verdict   Check a verdict attestation signature offline
  verify-usage     Check a usage voucher signature offline
  sign-delivery    Sign a delivery receipt over the raw response body
  verify-delivery  Check a delivery receipt signature offline
  verify-vectors   Re-derive every test vector file and print a pass/fail table
  verify-merkle    Check a sorted-pair SHA-256 Merkle inclusion proof
  inspect-cert     Summarize a certificate and check its leaf and Merkle proof
  stroops          Convert between decimal amounts and i128 stroops exactly

global flags:
  --json           report failures as one JSON object on stderr (inspect-cert also prints its result as JSON)
  --help, -h       show this help; `pact-sign <command> --help` shows one command

exit codes: 0 ok, 1 usage or malformed input, 2 cryptographic check failed, 3 input could not be read
";

#[test]
fn help_matches_golden_snapshot() {
    for flag in ["--help", "-h", "help"] {
        let out = run(&[flag]);
        assert_exit(&out, 0, flag);
        assert!(out.stderr.is_empty(), "{flag} wrote to stderr");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            GOLDEN_HELP,
            "help text drifted for {flag}"
        );
    }
}

#[test]
fn subcommand_help_matches_golden_usage_lines() {
    let expected: [(&str, &str); 13] = [
        (
            "pact-id",
            "usage: pact-sign pact-id (<contract> <buyer> <seller> <nonce> <condition_hash> | --stdin)\n",
        ),
        (
            "verdict",
            "usage: pact-sign verdict (<pact_id> <condition_hash> <envelope_hash> <allow|deny> <amount> <issued_ledger> | --stdin)\n",
        ),
        (
            "usage",
            "usage: pact-sign usage (<pact_id> <units> | --stdin)\n",
        ),
        ("pubkey", "usage: pact-sign pubkey\n"),
        (
            "keygen",
            "usage: pact-sign keygen [--seed <32-byte-hex>] [--format json|env]\n",
        ),
        (
            "verify-verdict",
            "usage: pact-sign verify-verdict (<attestation> <signature> <pubkey> | --attestation <json|@file> --signature <hex> --pubkey <hex>)\n",
        ),
        (
            "verify-usage",
            "usage: pact-sign verify-usage (<voucher> <signature> <pubkey> | <pact_id> <units> <signature> <pubkey> | --voucher <json|@file> --signature <hex> --pubkey <hex>)\n",
        ),
        (
            "sign-delivery",
            "usage: pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)\n",
        ),
        (
            "verify-delivery",
            "usage: pact-sign verify-delivery (<pact_id> <body-file|-> <signature> <pubkey> | --pact-id <hex> (--body-file <path> | --stdin) --signature <hex> --pubkey <hex>)\n",
        ),
        (
            "verify-vectors",
            "usage: pact-sign verify-vectors [--dir <path>]\n",
        ),
        (
            "verify-merkle",
            "usage: pact-sign verify-merkle (--leaf <hex> --root <hex> --proof <json|path> | --certificate <path|->) [--verbose]\n",
        ),
        (
            "inspect-cert",
            "usage: pact-sign inspect-cert <file|->\n",
        ),
        (
            "stroops",
            "usage: pact-sign stroops (--to-stroops <decimal> | --from-stroops <i128>)\n",
        ),
    ];
    for (command, usage_line) in expected {
        for flag in ["--help", "-h"] {
            let out = run(&[command, flag]);
            assert_exit(&out, 0, &format!("{command} {flag}"));
            assert!(out.stderr.is_empty(), "{command} {flag} wrote to stderr");
            assert_eq!(
                String::from_utf8(out.stdout).unwrap(),
                usage_line,
                "{command} {flag}"
            );
        }
    }
}

#[test]
fn no_arguments_exits_nonzero_and_prints_usage() {
    let out = run(&[]);
    assert_exit(&out, 1, "no arguments");
    assert!(out.stdout.is_empty(), "expected empty stdout on no args");
    let stderr = String::from_utf8(out.stderr).unwrap();
    let expected = format!("pact-sign: missing command\n{}", GOLDEN_HELP);
    assert_eq!(stderr, expected);
}

#[test]
fn version_flag_and_unknown_flags_fail_closed() {
    // pact-sign does not implement --version; it must reject it as an unknown command (exit 1).
    let version_out = run(&["--version"]);
    assert_exit(&version_out, 1, "--version");
    assert!(version_out.stdout.is_empty());
    assert_eq!(
        String::from_utf8(version_out.stderr).unwrap(),
        "pact-sign: unknown command `--version`; run `pact-sign --help` for the list\n"
    );

    let version_json = run(&["--json", "--version"]);
    assert_exit(&version_json, 1, "--json --version");
    assert!(version_json.stdout.is_empty());
    assert_eq!(
        String::from_utf8(version_json.stderr).unwrap(),
        "{\"ok\":false,\"code\":\"usage\",\"message\":\"unknown command `--version`; run `pact-sign --help` for the list\"}\n"
    );

    for bogus in ["--unknown-flag", "-z", "not-a-command"] {
        let out = run(&[bogus]);
        assert_exit(&out, 1, bogus);
        assert!(out.stdout.is_empty(), "{bogus} wrote to stdout");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            format!("pact-sign: unknown command `{bogus}`; run `pact-sign --help` for the list\n")
        );
    }

    for subcommand_bad_flag in [
        vec!["keygen", "--unknown"],
        vec!["stroops", "--unknown"],
        vec!["verify-vectors", "--unknown"],
        vec!["verify-merkle", "--unknown"],
    ] {
        let out = run(&subcommand_bad_flag);
        assert_exit(&out, 1, &format!("{subcommand_bad_flag:?}"));
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
}

#[test]
fn signing_known_test_vectors_matches_exact_stdout_format() {
    let verdict_case = &cases("verdict_attestation")[0];
    let verdict_out = cmd(
        &[
            "verdict",
            &verdict_case.input("pact_id"),
            &verdict_case.input("condition_hash"),
            &verdict_case.input("envelope_hash"),
            &verdict_case.input("verdict").to_lowercase(),
            &verdict_case.input("amount"),
            &verdict_case.input("issued_ledger"),
        ],
        &[("PACT_SIGN_SECRET_HEX", &verdict_case.get("signer_seed"))],
    );
    assert_exit(&verdict_out, 0, "verdict vector");
    assert!(verdict_out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(verdict_out.stdout).unwrap(),
        format!("{}\n", verdict_case.get("signature"))
    );

    let usage_case = &cases("usage_voucher")[0];
    let usage_out = cmd(
        &[
            "usage",
            &usage_case.input("pact_id"),
            &usage_case.input("units"),
        ],
        &[("PACT_SIGN_SECRET_HEX", &usage_case.get("signer_seed"))],
    );
    assert_exit(&usage_out, 0, "usage vector");
    assert!(usage_out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(usage_out.stdout).unwrap(),
        format!("{}\n", usage_case.get("signature"))
    );

    let pact_id_case = &cases("pact_id")[0];
    let pact_id_out = run(&[
        "pact-id",
        &pact_id_case.input("contract"),
        &pact_id_case.input("buyer"),
        &pact_id_case.input("seller"),
        &pact_id_case.input("nonce"),
        &pact_id_case.input("condition_hash"),
    ]);
    assert_exit(&pact_id_out, 0, "pact-id vector");
    assert!(pact_id_out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(pact_id_out.stdout).unwrap(),
        format!("{}\n", pact_id_case.get("output"))
    );

    let pubkey_out = cmd(
        &["pubkey"],
        &[("PACT_SIGN_SECRET_HEX", &verdict_case.get("signer_seed"))],
    );
    assert_exit(&pubkey_out, 0, "pubkey");
    assert!(pubkey_out.stderr.is_empty());
    assert_eq!(
        String::from_utf8(pubkey_out.stdout).unwrap(),
        format!("{}\n", verdict_case.get("signer_public_key"))
    );
}

#[test]
fn subcommand_outputs_match_exact_stdout_snapshots() {
    let seed = "07".repeat(32);
    let keygen_env = run(&["keygen", "--seed", &seed, "--format", "env"]);
    assert_exit(&keygen_env, 0, "keygen env");
    assert!(keygen_env.stderr.is_empty());
    assert_eq!(
        String::from_utf8(keygen_env.stdout).unwrap(),
        format!(
            "PACT_SIGN_SECRET_HEX={seed}\n\
             PACT_SIGN_PUBLIC_HEX=ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c\n\
             PACT_SIGN_SECRET=SADQOBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQOBYHA4DQP54X\n\
             PACT_SIGN_PUBLIC=GDVEU3DD4KOFECV66VIHWEZOYX4ZKR3WV27L464SIIPOU2IUI3JCZA57\n"
        )
    );

    let to_stroops = run(&["stroops", "--to-stroops", "1.5"]);
    assert_exit(&to_stroops, 0, "stroops --to-stroops");
    assert!(to_stroops.stderr.is_empty());
    assert_eq!(String::from_utf8(to_stroops.stdout).unwrap(), "15000000\n");

    let from_stroops = run(&["stroops", "--from-stroops", "15000000"]);
    assert_exit(&from_stroops, 0, "stroops --from-stroops");
    assert!(from_stroops.stderr.is_empty());
    assert_eq!(
        String::from_utf8(from_stroops.stdout).unwrap(),
        "1.5000000\n"
    );
}

#[test]
fn invalid_inputs_fail_closed() {
    let hex32 = "01".repeat(32);
    let seed = "07".repeat(32);
    let env_key = [("PACT_SIGN_SECRET_HEX", seed.as_str())];

    // Missing signing secret fails closed for signing/pubkey commands.
    for args in [
        vec!["pubkey"],
        vec!["usage", &hex32, "1"],
        vec!["verdict", &hex32, &hex32, &hex32, "allow", "1", "10"],
    ] {
        let out = run(&args);
        assert_exit(&out, 1, &format!("missing secret: {args:?}"));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains("PACT_SIGN_SECRET"));
    }

    // Malformed hex, verdict keyword, numbers, and addresses fail closed with exit 1.
    for args in [
        vec!["verdict", &hex32, &hex32, &hex32, "maybe", "1", "10"],
        vec!["verdict", "not-hex", &hex32, &hex32, "allow", "1", "10"],
        vec!["verdict", &hex32, &hex32, &hex32, "allow", "abc", "10"],
        vec!["usage", "zz", "1"],
        vec!["usage", &hex32, "-1"],
        vec!["pact-id", "bad-addr", "bad-addr", "bad-addr", "1", &hex32],
        vec!["keygen", "--seed", "abcd"],
        vec!["stroops", "--to-stroops", "1.12345678"],
    ] {
        let out = cmd(&args, &env_key);
        assert_exit(&out, 1, &format!("invalid input: {args:?}"));
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }

    // Cryptographic mismatch fails closed with exit 2 and empty stdout.
    let usage_case = &cases("usage_voucher")[0];
    let mut bad_sig = usage_case.get("signature");
    let flip = if bad_sig.ends_with('0') { "1" } else { "0" };
    bad_sig.replace_range(bad_sig.len() - 1.., flip);
    let verify_out = run(&[
        "verify-usage",
        &usage_case.usage_json(),
        &bad_sig,
        &usage_case.get("signer_public_key"),
    ]);
    assert_exit(&verify_out, 2, "tampered signature");
    assert!(verify_out.stdout.is_empty());
}
