//! Offline verification of a buyer-signed `UsageVoucher` (#149).
//!
//! The digest is recomputed with the contract's own `pactwright_pact::hashing::usage_message`,
//! so it matches the on-chain `pactwright-usage-v1:` message byte for byte.

use pactwright_pact::{hashing, UsageVoucher};
use soroban_sdk::{BytesN, Env};

use crate::verify_common::{
    load_json_argument, parse_verify_args, required_hex32, required_text, unwrap_payload,
    verify_ed25519, Json, VerifyError,
};

const PAYLOAD_FLAGS: &[&str] = &["--voucher", "--json", "--input", "--payload", "--file"];

pub fn run(args: &[String]) -> Result<(), VerifyError> {
    let (payload, signature_hex, public_key_hex) = parse_input(args)?;
    let env = Env::default();
    let root = load_json_argument(&payload)?;
    let voucher = parse_voucher(&env, &root)?;
    let digest = hashing::usage_message(&env, &voucher).to_array();
    verify_ed25519("usage", &public_key_hex, &signature_hex, &digest)
}

/// Accepts `<json> <signature> <pubkey>` (or named flags), or the flat positional form
/// `<pact_id> <units> <signature> <pubkey>` that mirrors the `usage` signing command.
fn parse_input(args: &[String]) -> Result<(String, String, String), VerifyError> {
    if args.len() == 4 && !args.iter().any(|arg| arg.starts_with("--")) {
        let payload = format!("{{\"pact_id\":\"{}\",\"units\":{}}}", args[0], args[1]);
        return Ok((payload, args[2].clone(), args[3].clone()));
    }
    parse_verify_args(args, PAYLOAD_FLAGS)
}

pub(crate) fn parse_voucher(env: &Env, root: &Json) -> Result<UsageVoucher, VerifyError> {
    let object = unwrap_payload(root, "UsageVoucher")?;
    let pact_id = required_hex32(object, "pact_id")?;
    let units_text = required_text(object, "units")?;
    if units_text.starts_with('-') {
        return Err(VerifyError::malformed(
            "units: negative values are rejected before verification",
        ));
    }
    let units: u32 = units_text
        .parse()
        .map_err(|_| VerifyError::malformed(format!("units: not a u32: {units_text}")))?;
    Ok(UsageVoucher {
        pact_id: BytesN::from_array(env, &pact_id),
        units,
    })
}
