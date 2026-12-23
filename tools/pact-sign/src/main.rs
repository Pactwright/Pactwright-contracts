//! Off-chain helper for scripts (ROADMAP C-21). Uses `pactwright_pact::hashing`, so digests are
//! byte-identical to what the contract verifies.
//!
//! Every subcommand is listed in [`COMMANDS`]; `pact-sign --help` prints that table and
//! `tools/pact-sign/README.md` documents each entry (checked by `tests/readme_sync.rs`).
//! Hashes and keys are lowercase hex. Signing commands read the signer's key from
//! `PACT_SIGN_SECRET_HEX` (32-byte hex) or `PACT_SIGN_SECRET` (Stellar secret seed `S…`), never
//! from arguments, and print the signature as hex. `verdict`, `usage` and `pact-id` also accept
//! `--stdin` with a JSON payload.
//!
//! Exit codes are the same for every subcommand (see `error.rs`): 0 ok, 1 usage or malformed
//! input, 2 a cryptographic check failed, 3 a named input could not be read. The global `--json`
//! flag turns a failure into one `{"ok":false,"code":"...","message":"..."}` line on stderr.

mod batch_verify;
mod build_merkle;
mod condition_hash;
mod decode_xdr;
mod delivery;
mod diff_vectors;
mod envelope_hash;
mod error;
mod flags;
mod inspect_cert;
mod io;
mod keygen;
mod merkle;
mod pact_id;
mod receipt_leaf;
mod stroops;
mod verify_common;
mod verify_usage;
mod verify_vectors;
mod verify_verdict;

use std::{env, process::exit};

use ed25519_dalek::{Signer, SigningKey};
use pactwright_pact::{hashing, UsageVoucher, Verdict, VerdictAttestation};
use serde_json::Value;
use soroban_sdk::{Address, BytesN, Env};

use error::CliError;

/// Every subcommand as `(name, usage, summary)`. Dispatch refuses any name not listed here, so
/// a new subcommand cannot be reached until it is added, which also puts it in `--help` and
/// makes `tests/readme_sync.rs` fail until `README.md` documents it.
pub(crate) const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "pact-id",
        "pact-sign pact-id (<contract> <buyer> <seller> <nonce> <condition_hash> | --stdin)",
        "Compute a pact id exactly as the contract does",
    ),
    (
        "condition-hash",
        "pact-sign condition-hash (--file <path> | --stdin)",
        "Compute a condition's canonical-JSON SHA-256 digest",
    ),
    (
        "verdict",
        "pact-sign verdict (<pact_id> <condition_hash> <envelope_hash> <allow|deny> <amount> <issued_ledger> | --stdin)",
        "Sign a verdict attestation with the verifier key",
    ),
    (
        "usage",
        "pact-sign usage (<pact_id> <units> | --stdin)",
        "Sign a usage voucher with the buyer's meter key",
    ),
    (
        "pubkey",
        "pact-sign pubkey",
        "Print the public key of PACT_SIGN_SECRET(_HEX)",
    ),
    (
        "keygen",
        "pact-sign keygen [--seed <32-byte-hex>] [--format json|env]",
        "Generate an Ed25519 key, random or from a seed",
    ),
    (
        "verify-verdict",
        "pact-sign verify-verdict (<attestation> <signature> <pubkey> | --attestation <json|@file> --signature <hex> --pubkey <hex>)",
        "Check a verdict attestation signature offline",
    ),
    (
        "verify-usage",
        "pact-sign verify-usage (<voucher> <signature> <pubkey> | <pact_id> <units> <signature> <pubkey> | --voucher <json|@file> --signature <hex> --pubkey <hex>)",
        "Check a usage voucher signature offline",
    ),
    (
        "sign-delivery",
        "pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)",
        "Sign a delivery receipt over the raw response body",
    ),
    (
        "verify-delivery",
        "pact-sign verify-delivery (<pact_id> <body-file|-> <signature> <pubkey> | --pact-id <hex> (--body-file <path> | --stdin) --signature <hex> --pubkey <hex>)",
        "Check a delivery receipt signature offline",
    ),
    (
        "verify-vectors",
        "pact-sign verify-vectors [--dir <path>]",
        "Re-derive every test vector file and print a pass/fail table",
    ),
    (
        "verify-merkle",
        "pact-sign verify-merkle (--leaf <hex> --root <hex> --proof <json|path> | --certificate <path|->) [--verbose]",
        "Check a sorted-pair SHA-256 Merkle inclusion proof",
    ),
    (
        "build-merkle",
        "pact-sign build-merkle --leaves <file>",
        "Build a Merkle root and inclusion proofs for 64-hex leaf hashes",
    ),
    (
        "inspect-cert",
        "pact-sign inspect-cert <file|->",
        "Summarize a certificate and check its leaf and Merkle proof",
    ),
    (
        "stroops",
        "pact-sign stroops (--to-stroops <decimal> | --from-stroops <i128>)",
        "Convert between decimal amounts and i128 stroops exactly",
    ),
    (
        "verify-envelope-hash",
        "pact-sign verify-envelope-hash --file <envelope.json> [--expected <64-hex>] [--print-only]",
        "Check the SHA-256 of a canonical verdict-v1 envelope",
    ),
    (
        "diff-vectors",
        "pact-sign diff-vectors <dir_a> <dir_b>",
        "Report field-level drift between two test-vector directories",
    ),
    (
        "compute-pact-id",
        "pact-sign compute-pact-id --contract <C...> --buyer <G...|C...> --seller <G...|C...> (--idempotency-key <text> | --nonce <u64>) --condition-hash <hex> [--json]",
        "Compute the nonce and pact id from labelled inputs, with the preimage",
    ),
    (
        "compute-receipt-leaf",
        "pact-sign compute-receipt-leaf (--pact-id <hex> --transition paid|settled|released|refunded --to-seller <stroops> --to-buyer <stroops> [--envelope-hash <hex>] --ledger <u32> | --input <json|@file>) [--json]",
        "Compute the receipt leaf of a terminal transition",
    ),
    (
        "decode-xdr",
        "pact-sign decode-xdr --type verdict|usage|open-params (--xdr <base64|hex> | --file <path>) [--encoding auto|hex|base64]",
        "Decode a contract struct's ScVal XDR to JSON",
    ),
    (
        "batch-verify",
        "pact-sign batch-verify --kind verdict|usage --input <file|->",
        "Verify an NDJSON file of verdict or usage signatures",
    ),
];

fn help_text() -> String {
    let mut text = String::from(
        "pact-sign: off-chain pact ids, signatures and offline checks for Pactwright\n\n\
         usage: pact-sign [--json] <command> [args...]\n\ncommands:\n",
    );
    for (name, _, summary) in COMMANDS {
        text.push_str(&format!("  {name:<20} {summary}\n"));
    }
    text.push_str(
        "\nglobal flags:\n  --json           report failures as one JSON object on stderr \
         (inspect-cert, compute-pact-id and compute-receipt-leaf also print their result as JSON)\n  --help, -h       show this help; \
         `pact-sign <command> --help` shows one command\n  --version, -V    print the \
         version and exit\n\nexit codes: 0 ok, 1 usage or \
         malformed input, 2 cryptographic check failed, 3 input could not be read\n",
    );
    text
}

fn command_usage(name: &str) -> &'static str {
    COMMANDS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, usage, _)| *usage)
        .expect("only called for listed commands")
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    hex::encode(bytes)
}

pub(crate) fn parse_hex32(value: &str) -> Result<[u8; 32], String> {
    let trimmed = value.trim();
    if trimmed.len() != 64 {
        return Err(format!(
            "expected 32-byte hex (64 hex characters), got {} characters",
            trimmed.len()
        ));
    }
    let raw = hex::decode(trimmed).map_err(|_| "not valid hexadecimal".to_string())?;
    raw.try_into().map_err(|_| "expected 32 bytes".to_string())
}

fn bytes32(env: &Env, label: &str, value: &str) -> Result<BytesN<32>, CliError> {
    let arr = parse_hex32(value).map_err(|e| CliError::usage(format!("{label}: {e}: {value}")))?;
    Ok(BytesN::from_array(env, &arr))
}

fn number<T: std::str::FromStr>(label: &str, value: &str) -> Result<T, CliError> {
    value
        .parse()
        .map_err(|_| CliError::usage(format!("{label}: not a number: {value}")))
}

/// A `G…` account or `C…` contract address. Checked here because `Address::from_str` panics on
/// anything else, which would exit 101 instead of a usage error.
fn address(env: &Env, label: &str, value: &str) -> Result<Address, CliError> {
    match stellar_strkey::Strkey::from_string(value) {
        Ok(stellar_strkey::Strkey::PublicKeyEd25519(_) | stellar_strkey::Strkey::Contract(_)) => {
            Ok(Address::from_str(env, value))
        }
        _ => Err(CliError::usage(format!(
            "{label}: not a Stellar account (G…) or contract (C…) address: {value}"
        ))),
    }
}

/// The signing key from the environment. Errors name the variable, never its value.
pub(crate) fn signer() -> Result<SigningKey, CliError> {
    if let Ok(secret_hex) = env::var("PACT_SIGN_SECRET_HEX") {
        let seed = parse_hex32(secret_hex.trim())
            .map_err(|_| CliError::usage("PACT_SIGN_SECRET_HEX is not a 32-byte hex seed"))?;
        return Ok(SigningKey::from_bytes(&seed));
    }
    let secret = env::var("PACT_SIGN_SECRET")
        .map_err(|_| CliError::usage("PACT_SIGN_SECRET or PACT_SIGN_SECRET_HEX is not set"))?;
    let key = stellar_strkey::ed25519::PrivateKey::from_string(secret.trim())
        .map_err(|_| CliError::usage("PACT_SIGN_SECRET is not a Stellar secret seed"))?;
    Ok(SigningKey::from_bytes(&key.0))
}

fn hash_from_payload(env: &Env, value: &Value, key: &str) -> Result<BytesN<32>, CliError> {
    let text = io::string_field(value, key)?;
    let bytes = parse_hex32(&text).map_err(|e| format!("field `{key}`: {e}"))?;
    Ok(BytesN::from_array(env, &bytes))
}

fn field_number<T: std::str::FromStr>(value: &Value, key: &str) -> Result<T, CliError> {
    Ok(io::parse_field(value, key)?)
}

/// Positional argument `index` of `command`, or a usage error naming what is missing.
fn arg<'a>(
    args: &'a [String],
    index: usize,
    name: &str,
    command: &str,
) -> Result<&'a str, CliError> {
    args.get(index).map(String::as_str).ok_or_else(|| {
        CliError::usage(format!(
            "missing argument <{name}>\nusage: {}",
            command_usage(command)
        ))
    })
}

fn is_stdin(args: &[String]) -> bool {
    args.get(1).map(String::as_str) == Some("--stdin")
}

fn pact_id(args: &[String]) -> Result<(), CliError> {
    let env = Env::default();
    let id = if is_stdin(args) {
        let payload = io::read_stdin_json()?;
        hashing::pact_id(
            &env,
            &address(&env, "contract", &io::string_field(&payload, "contract")?)?,
            &address(&env, "buyer", &io::string_field(&payload, "buyer")?)?,
            &address(&env, "seller", &io::string_field(&payload, "seller")?)?,
            field_number(&payload, "nonce")?,
            &hash_from_payload(&env, &payload, "condition_hash")?,
        )
    } else {
        let c = "pact-id";
        hashing::pact_id(
            &env,
            &address(&env, "contract", arg(args, 1, "contract", c)?)?,
            &address(&env, "buyer", arg(args, 2, "buyer", c)?)?,
            &address(&env, "seller", arg(args, 3, "seller", c)?)?,
            number("nonce", arg(args, 4, "nonce", c)?)?,
            &bytes32(&env, "condition_hash", arg(args, 5, "condition_hash", c)?)?,
        )
    };
    println!("{}", hex(&id.to_array()));
    Ok(())
}

fn verdict(args: &[String]) -> Result<(), CliError> {
    let env = Env::default();
    let attestation = if is_stdin(args) {
        let payload = io::read_stdin_json()?;
        VerdictAttestation {
            pact_id: hash_from_payload(&env, &payload, "pact_id")?,
            condition_hash: hash_from_payload(&env, &payload, "condition_hash")?,
            envelope_hash: hash_from_payload(&env, &payload, "envelope_hash")?,
            verdict: io::verdict_field(&payload, "verdict")?,
            amount: field_number(&payload, "amount")?,
            issued_ledger: field_number(&payload, "issued_ledger")?,
        }
    } else {
        let c = "verdict";
        let verdict = match arg(args, 4, "allow|deny", c)? {
            "allow" => Verdict::Allow,
            "deny" => Verdict::Deny,
            other => {
                return Err(CliError::usage(format!(
                    "verdict must be allow or deny, got {other}"
                )))
            }
        };
        VerdictAttestation {
            pact_id: bytes32(&env, "pact_id", arg(args, 1, "pact_id", c)?)?,
            condition_hash: bytes32(&env, "condition_hash", arg(args, 2, "condition_hash", c)?)?,
            envelope_hash: bytes32(&env, "envelope_hash", arg(args, 3, "envelope_hash", c)?)?,
            verdict,
            amount: number("amount", arg(args, 5, "amount", c)?)?,
            issued_ledger: number("issued_ledger", arg(args, 6, "issued_ledger", c)?)?,
        }
    };
    let digest = hashing::verdict_message(&env, &attestation).to_array();
    println!("{}", hex(&signer()?.sign(&digest).to_bytes()));
    Ok(())
}

fn usage(args: &[String]) -> Result<(), CliError> {
    let env = Env::default();
    let voucher = if is_stdin(args) {
        let payload = io::read_stdin_json()?;
        UsageVoucher {
            pact_id: hash_from_payload(&env, &payload, "pact_id")?,
            units: field_number(&payload, "units")?,
        }
    } else {
        UsageVoucher {
            pact_id: bytes32(&env, "pact_id", arg(args, 1, "pact_id", "usage")?)?,
            units: number("units", arg(args, 2, "units", "usage")?)?,
        }
    };
    let digest = hashing::usage_message(&env, &voucher).to_array();
    println!("{}", hex(&signer()?.sign(&digest).to_bytes()));
    Ok(())
}

fn valid(result: Result<(), CliError>) -> Result<(), CliError> {
    result.map(|()| println!("valid"))
}

/// Separates the global `--json` flag from the command's own arguments.
///
/// `--json` before the command is always global. After it, it is global too, except in
/// `verify-verdict` and `verify-usage`, which already take `--json <payload>` as a named payload
/// argument: there a `--json` followed by a value keeps that meaning, and only a trailing
/// `--json` (or one followed by another `--flag`) is the global flag.
fn split_global_json(raw: &[String]) -> (bool, Vec<String>) {
    let mut json = false;
    let mut args: Vec<String> = Vec::with_capacity(raw.len());
    for (i, arg) in raw.iter().enumerate() {
        if arg == "--json" {
            let command = args.first().map(String::as_str);
            let takes_payload = matches!(command, Some("verify-verdict" | "verify-usage"));
            let next_is_value = raw.get(i + 1).is_some_and(|next| !next.starts_with("--"));
            if takes_payload && next_is_value {
                args.push(arg.clone());
            } else {
                json = true;
            }
            continue;
        }
        args.push(arg.clone());
    }
    (json, args)
}

fn run(args: &[String], json: bool) -> Result<(), CliError> {
    let Some(command) = args.first().map(String::as_str) else {
        return Err(CliError::usage(format!(
            "missing command\n{}",
            help_text().trim_end()
        )));
    };
    if matches!(command, "--help" | "-h" | "help") {
        print!("{}", help_text());
        return Ok(());
    }
    if matches!(command, "--version" | "-V") {
        println!("pact-sign {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if !COMMANDS.iter().any(|(name, _, _)| *name == command) {
        return Err(CliError::usage(format!(
            "unknown command `{command}`; run `pact-sign --help` for the list"
        )));
    }
    let rest = &args[1..];
    if matches!(rest.first().map(String::as_str), Some("--help" | "-h")) {
        println!("usage: {}", command_usage(command));
        return Ok(());
    }
    match command {
        "pact-id" => pact_id(args),
        "condition-hash" => condition_hash::run(rest),
        "verdict" => verdict(args),
        "usage" => usage(args),
        "pubkey" => {
            println!("{}", hex(&signer()?.verifying_key().to_bytes()));
            Ok(())
        }
        "keygen" => keygen::run(rest),
        "verify-verdict" => valid(verify_verdict::run(rest)),
        "verify-usage" => valid(verify_usage::run(rest)),
        "sign-delivery" => delivery::run_sign(rest),
        "verify-delivery" => valid(delivery::run_verify(rest)),
        "verify-vectors" => verify_vectors::run(rest),
        "verify-merkle" => merkle::run(rest),
        "build-merkle" => build_merkle::run(rest),
        "inspect-cert" => inspect_cert::run(rest, json),
        "stroops" => stroops::run(rest),
        "verify-envelope-hash" => envelope_hash::run(rest),
        "diff-vectors" => diff_vectors::run(rest),
        "compute-pact-id" => pact_id::run(rest, json),
        "compute-receipt-leaf" => receipt_leaf::run(rest, json),
        "decode-xdr" => decode_xdr::run(rest),
        "batch-verify" => batch_verify::run(rest),
        _ => unreachable!("every name in COMMANDS has an arm above"),
    }
}

fn main() {
    let raw: Vec<String> = env::args().skip(1).collect();
    let (json, args) = split_global_json(&raw);
    if let Err(error) = run(&args, json) {
        error.report(json);
        exit(error.exit_code());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn global_json_flag_is_split_from_command_arguments() {
        let cases: [(&[&str], bool, &[&str]); 6] = [
            (
                &["--json", "stroops", "--to-stroops", "1"],
                true,
                &["stroops", "--to-stroops", "1"],
            ),
            (
                &["stroops", "--to-stroops", "1", "--json"],
                true,
                &["stroops", "--to-stroops", "1"],
            ),
            (
                &[
                    "verify-usage",
                    "--json",
                    "{}",
                    "--signature",
                    "s",
                    "--pubkey",
                    "p",
                ],
                false,
                &[
                    "verify-usage",
                    "--json",
                    "{}",
                    "--signature",
                    "s",
                    "--pubkey",
                    "p",
                ],
            ),
            (
                &["--json", "verify-usage", "--json", "{}"],
                true,
                &["verify-usage", "--json", "{}"],
            ),
            (
                &["verify-usage", "v", "s", "p", "--json"],
                true,
                &["verify-usage", "v", "s", "p"],
            ),
            (
                &["verify-verdict", "--json", "--signature", "s"],
                true,
                &["verify-verdict", "--signature", "s"],
            ),
        ];
        for (raw, json, args) in cases {
            assert_eq!(
                split_global_json(&strings(raw)),
                (json, strings(args)),
                "{raw:?}"
            );
        }
    }

    #[test]
    fn every_command_is_listed_once_in_help() {
        let help = help_text();
        for (name, usage, _) in COMMANDS {
            assert!(usage.starts_with(&format!("pact-sign {name}")), "{usage}");
            assert_eq!(help.matches(&format!("\n  {name} ")).count(), 1, "{name}");
        }
    }
}
