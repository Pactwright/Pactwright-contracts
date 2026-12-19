//! `pact-sign compute-pact-id`: prints the nonce, condition hash and `pact_id` a buyer and a
//! verifier should agree on, with the XDR inputs that went into the hash.
//!
//! ```text
//! pact-sign compute-pact-id --contract <C...> --buyer <G...|C...> --seller <G...|C...>
//!     (--idempotency-key <text> | --nonce <u64>) --condition-hash <32-byte-hex> [--json]
//! ```
//!
//! Hashing goes through `pactwright_pact::hashing`, so the output is byte-identical to what
//! the contract computes. `--contract` is required because ADR-027 binds `pact_id` to one
//! deployment: the same buyer, seller, nonce and condition give a different id on another
//! contract. Invalid input exits 1 with a message on stderr.

use pactwright_pact::hashing;
use serde_json::json;
use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env};
use stellar_strkey::Strkey;

use crate::{flags::Flags, hex, parse_hex32};

const USAGE: &str = "usage: pact-sign compute-pact-id --contract <C...> --buyer <G...|C...> \
--seller <G...|C...> (--idempotency-key <text> | --nonce <u64>) --condition-hash <hex> [--json]";

pub fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let flags = Flags::parse(
        args,
        &[
            "--contract",
            "--buyer",
            "--seller",
            "--idempotency-key",
            "--nonce",
            "--condition-hash",
        ],
        &["--json"],
    )?;

    let contract = address(&flags, "--contract", false)?;
    let buyer = address(&flags, "--buyer", true)?;
    let seller = address(&flags, "--seller", true)?;
    let condition_hash = parse_hex32(flags.required("--condition-hash")?)
        .map_err(|error| format!("--condition-hash: {error}"))?;

    let env = Env::default();
    let idempotency_key = flags.get("--idempotency-key");
    let nonce = match (idempotency_key, flags.get("--nonce")) {
        (Some(key), None) => {
            hashing::nonce_from_key(&env, &Bytes::from_slice(&env, key.as_bytes()))
        }
        (None, Some(text)) => parse_nonce(text)?,
        (Some(_), Some(_)) => {
            return Err("give either --idempotency-key or --nonce, not both".to_string())
        }
        (None, None) => return Err("missing --idempotency-key or --nonce".to_string()),
    };

    let contract_address = Address::from_str(&env, &contract);
    let buyer_address = Address::from_str(&env, &buyer);
    let seller_address = Address::from_str(&env, &seller);
    let condition = BytesN::from_array(&env, &condition_hash);
    let preimage = hashing::pact_id_preimage(
        &env,
        &contract_address,
        &buyer_address,
        &seller_address,
        nonce,
        &condition,
    );
    let pact_id = hashing::pact_id(
        &env,
        &contract_address,
        &buyer_address,
        &seller_address,
        nonce,
        &condition,
    );

    if flags.has("--json") {
        let output = json!({
            "contract": contract,
            "buyer": buyer,
            "seller": seller,
            "idempotency_key": idempotency_key,
            "nonce": nonce.to_string(),
            "condition_hash": hex(&condition_hash),
            "xdr_inputs": {
                "contract": hex(&bytes(&contract_address.to_xdr(&env))),
                "buyer": hex(&bytes(&buyer_address.to_xdr(&env))),
                "seller": hex(&bytes(&seller_address.to_xdr(&env))),
                "nonce_u64_be": hex(&nonce.to_be_bytes()),
                "condition_hash": hex(&condition_hash),
            },
            "preimage": hex(&bytes(&preimage)),
            "pact_id": hex(&pact_id.to_array()),
        });
        let text = serde_json::to_string_pretty(&output)
            .map_err(|error| format!("could not encode JSON: {error}"))?;
        println!("{text}");
    } else {
        println!("nonce:          {nonce}");
        println!("condition_hash: {}", hex(&condition_hash));
        println!("pact_id:        {}", hex(&pact_id.to_array()));
    }
    Ok(())
}

/// Validates a Stellar address before the SDK sees it, so a bad checksum is a clear error
/// rather than a panic. Buyers and sellers may be accounts (`G...`) or contracts (`C...`);
/// the pact contract itself must be a contract.
fn address(flags: &Flags, flag: &str, allow_account: bool) -> Result<String, String> {
    let text = flags.required(flag)?.trim();
    let expected = if allow_account {
        "a G... account or C... contract address"
    } else {
        "a C... contract address"
    };
    match Strkey::from_string(text) {
        Ok(Strkey::Contract(_)) => Ok(text.to_string()),
        Ok(Strkey::PublicKeyEd25519(_)) if allow_account => Ok(text.to_string()),
        Ok(_) => Err(format!(
            "{flag}: expected {expected}, got another kind of strkey"
        )),
        // The input is never echoed: a pasted secret seed must not end up in logs.
        Err(_) if stellar_strkey::ed25519::PrivateKey::from_string(text).is_ok() => Err(format!(
            "{flag}: this is a secret seed, not an address; never pass a seed on the command line"
        )),
        Err(_) => Err(format!(
            "{flag}: not a valid Stellar address (bad encoding or checksum); expected {expected}"
        )),
    }
}

fn parse_nonce(text: &str) -> Result<u64, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "--nonce: expected an unsigned decimal u64, got {text:?}"
        ));
    }
    text.parse()
        .map_err(|_| format!("--nonce: {text} does not fit in a u64"))
}

fn bytes(value: &Bytes) -> Vec<u8> {
    value.iter().collect()
}
