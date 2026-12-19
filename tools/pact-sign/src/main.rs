//! Off-chain helper for scripts (ROADMAP C-21). Uses `pactwright_pact::hashing`, so digests are
//! byte-identical to what the contract verifies.
//!
//! ```text
//! pact-sign pact-id <contract> <buyer> <seller> <nonce> <condition_hash>
//! pact-sign compute-pact-id --contract <C...> --buyer <G|C...> --seller <G|C...> (--idempotency-key <text> | --nonce <u64>) --condition-hash <hex> [--json]
//! pact-sign compute-receipt-leaf --pact-id <hex> --transition paid|settled|released|refunded --to-seller <stroops> --to-buyer <stroops> [--envelope-hash <hex>] --ledger <u32> [--json]
//! pact-sign decode-xdr --type verdict|usage|open-params (--xdr <base64|hex> | --file <path>) [--encoding auto|hex|base64]
//! pact-sign batch-verify --kind verdict|usage --input <file|->
//! pact-sign verdict <pact_id> <condition_hash> <envelope_hash> <allow|deny> <amount> <issued_ledger>
//! pact-sign usage <pact_id> <units>
//! pact-sign pubkey
//! pact-sign keygen [--seed <32-byte-hex>] [--format json|env]
//! pact-sign verify-verdict <attestation-json-or-file> <signature-hex> <public-key-hex>
//! pact-sign verify-usage <voucher-json-or-file> <signature-hex> <public-key-hex>
//! pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)
//! pact-sign verify-delivery <pact_id> <body-file|-> <signature-hex> <public-key-hex>
//! pact-sign verify-vectors --dir <path>
//! pact-sign verify-merkle --leaf <hex> --root <hex> --proof '<json array>' [--verbose]
//! pact-sign verify-merkle --certificate <path> [--verbose]
//! ```
//! Hashes and keys are lowercase hex. Signing commands read the signer's key from
//! `PACT_SIGN_SECRET_HEX` (32-byte hex) or `PACT_SIGN_SECRET` (Stellar secret seed `S…`), never
//! from arguments, and print the signature as hex. `verdict`, `usage` and `pact-id` also accept
//! `--stdin` with a JSON payload.
//! The `verify-verdict`, `verify-usage` and `verify-delivery` commands are offline: they exit 0
//! for a valid signature, 1 for malformed input, and 2 for a cryptographic mismatch.

mod batch_verify;
mod decode_xdr;
mod delivery;
mod flags;
mod io;
mod keygen;
mod merkle;
mod pact_id;
mod receipt_leaf;
mod verify_common;
mod verify_usage;
mod verify_vectors;
mod verify_verdict;

use std::{env, process::exit};

use ed25519_dalek::{Signer, SigningKey};
use pactwright_pact::{hashing, UsageVoucher, Verdict, VerdictAttestation};
use serde_json::Value;
use soroban_sdk::{Address, BytesN, Env};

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

fn bytes32(env: &Env, value: &str) -> BytesN<32> {
    let arr = parse_hex32(value).unwrap_or_else(|e| fail(&format!("{e}: {value}")));
    BytesN::from_array(env, &arr)
}

pub(crate) fn number<T: std::str::FromStr>(value: &str) -> T {
    value
        .parse()
        .unwrap_or_else(|_| fail(&format!("not a number: {value}")))
}

pub(crate) fn signer() -> SigningKey {
    if let Ok(secret_hex) = env::var("PACT_SIGN_SECRET_HEX") {
        let seed = parse_hex32(secret_hex.trim())
            .unwrap_or_else(|_| fail("PACT_SIGN_SECRET_HEX is not a 32-byte hex seed"));
        return SigningKey::from_bytes(&seed);
    }
    let secret = env::var("PACT_SIGN_SECRET")
        .unwrap_or_else(|_| fail("PACT_SIGN_SECRET or PACT_SIGN_SECRET_HEX is not set"));
    let key = stellar_strkey::ed25519::PrivateKey::from_string(secret.trim())
        .unwrap_or_else(|_| fail("PACT_SIGN_SECRET is not a Stellar secret seed"));
    SigningKey::from_bytes(&key.0)
}

fn fail(message: &str) -> ! {
    eprintln!("pact-sign: {message}");
    exit(2)
}

fn stdin_fail(message: &str) -> ! {
    eprintln!("pact-sign: {message}");
    exit(1)
}

fn stdin_json() -> Value {
    io::read_stdin_json().unwrap_or_else(|e| stdin_fail(&e))
}

fn hash_from_payload(env: &Env, value: &Value, key: &str) -> BytesN<32> {
    let text = io::string_field(value, key).unwrap_or_else(|e| stdin_fail(&e));
    let bytes = parse_hex32(&text).unwrap_or_else(|e| stdin_fail(&format!("field `{key}`: {e}")));
    BytesN::from_array(env, &bytes)
}

fn field_number<T: std::str::FromStr>(value: &Value, key: &str) -> T {
    io::parse_field(value, key).unwrap_or_else(|e| stdin_fail(&e))
}

fn report(result: Result<(), verify_common::VerifyError>) {
    match result {
        Ok(()) => println!("valid"),
        Err(error) => {
            eprintln!("pact-sign: {error}");
            exit(error.exit_code())
        }
    }
}

/// Runs one of the flag-based helper commands: invalid input exits 1 with the message.
fn input_command(result: Result<(), String>) {
    if let Err(message) = result {
        eprintln!("pact-sign: {message}");
        exit(1)
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let a = |i: usize| {
        args.get(i)
            .map(String::as_str)
            .unwrap_or_else(|| fail("missing argument"))
    };
    let command = args.first().map(String::as_str);
    if command == Some("keygen") {
        keygen::run(&args[1..]);
        return;
    }
    if command == Some("verify-vectors") {
        verify_vectors::run(&args[1..]);
        return;
    }
    if command == Some("verify-merkle") {
        merkle::run(&args[1..]);
        return;
    }
    if command == Some("compute-pact-id") {
        input_command(pact_id::run(&args[1..]));
        return;
    }
    if command == Some("compute-receipt-leaf") {
        input_command(receipt_leaf::run(&args[1..]));
        return;
    }
    if command == Some("decode-xdr") {
        input_command(decode_xdr::run(&args[1..]));
        return;
    }
    if command == Some("batch-verify") {
        match batch_verify::run(&args[1..]) {
            Ok(true) => return,
            Ok(false) => exit(2),
            Err(message) => input_command(Err(message)),
        }
        return;
    }
    if command == Some("sign-delivery") {
        if let Err(error) = delivery::run_sign(&args[1..]) {
            eprintln!("pact-sign: {error}");
            exit(error.exit_code())
        }
        return;
    }
    if command == Some("verify-delivery") {
        report(delivery::run_verify(&args[1..]));
        return;
    }

    let env = Env::default();
    match a(0) {
        "pact-id" => {
            if args.get(1).map(String::as_str) == Some("--stdin") {
                let payload = stdin_json();
                let contract =
                    io::string_field(&payload, "contract").unwrap_or_else(|e| stdin_fail(&e));
                let buyer = io::string_field(&payload, "buyer").unwrap_or_else(|e| stdin_fail(&e));
                let seller =
                    io::string_field(&payload, "seller").unwrap_or_else(|e| stdin_fail(&e));
                let nonce: u64 = field_number(&payload, "nonce");
                let condition = hash_from_payload(&env, &payload, "condition_hash");
                let id = hashing::pact_id(
                    &env,
                    &Address::from_str(&env, &contract),
                    &Address::from_str(&env, &buyer),
                    &Address::from_str(&env, &seller),
                    nonce,
                    &condition,
                );
                println!("{}", hex(&id.to_array()));
                return;
            }
            let id = hashing::pact_id(
                &env,
                &Address::from_str(&env, a(1)),
                &Address::from_str(&env, a(2)),
                &Address::from_str(&env, a(3)),
                number(a(4)),
                &bytes32(&env, a(5)),
            );
            println!("{}", hex(&id.to_array()));
        }
        "verdict" => {
            if args.get(1).map(String::as_str) == Some("--stdin") {
                let payload = stdin_json();
                let verdict =
                    io::verdict_field(&payload, "verdict").unwrap_or_else(|e| stdin_fail(&e));
                let attestation = VerdictAttestation {
                    pact_id: hash_from_payload(&env, &payload, "pact_id"),
                    condition_hash: hash_from_payload(&env, &payload, "condition_hash"),
                    envelope_hash: hash_from_payload(&env, &payload, "envelope_hash"),
                    verdict,
                    amount: field_number(&payload, "amount"),
                    issued_ledger: field_number(&payload, "issued_ledger"),
                };
                let digest = hashing::verdict_message(&env, &attestation).to_array();
                println!("{}", hex(&signer().sign(&digest).to_bytes()));
                return;
            }
            let verdict = match a(4) {
                "allow" => Verdict::Allow,
                "deny" => Verdict::Deny,
                other => fail(&format!("verdict must be allow or deny, got {other}")),
            };
            let attestation = VerdictAttestation {
                pact_id: bytes32(&env, a(1)),
                condition_hash: bytes32(&env, a(2)),
                envelope_hash: bytes32(&env, a(3)),
                verdict,
                amount: number(a(5)),
                issued_ledger: number(a(6)),
            };
            let digest = hashing::verdict_message(&env, &attestation).to_array();
            println!("{}", hex(&signer().sign(&digest).to_bytes()));
        }
        "usage" => {
            if args.get(1).map(String::as_str) == Some("--stdin") {
                let payload = stdin_json();
                let voucher = UsageVoucher {
                    pact_id: hash_from_payload(&env, &payload, "pact_id"),
                    units: field_number(&payload, "units"),
                };
                let digest = hashing::usage_message(&env, &voucher).to_array();
                println!("{}", hex(&signer().sign(&digest).to_bytes()));
                return;
            }
            let voucher = UsageVoucher {
                pact_id: bytes32(&env, a(1)),
                units: number(a(2)),
            };
            let digest = hashing::usage_message(&env, &voucher).to_array();
            println!("{}", hex(&signer().sign(&digest).to_bytes()));
        }
        "pubkey" => println!("{}", hex(&signer().verifying_key().to_bytes())),
        "verify-verdict" => report(verify_verdict::run(&args[1..])),
        "verify-usage" => report(verify_usage::run(&args[1..])),
        other => fail(&format!("unknown command {other}")),
    }
}
