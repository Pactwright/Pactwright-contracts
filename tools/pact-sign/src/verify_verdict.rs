//! Offline verification of a `VerdictAttestation` and its ed25519 signature (#148).
//!
//! The digest is recomputed with the contract's own `pactwright_pact::hashing::verdict_message`,
//! so it matches the on-chain `pactwright-verdict-v1:` message byte for byte.

use pactwright_pact::{hashing, Verdict, VerdictAttestation};
use soroban_sdk::{BytesN, Env};

use crate::verify_common::{
    load_json_argument, parse_verify_args, required_hex32, required_text, unwrap_payload,
    verify_ed25519, Json, VerifyError,
};

const PAYLOAD_FLAGS: &[&str] = &["--attestation", "--json", "--input", "--file"];

pub fn run(args: &[String]) -> Result<(), VerifyError> {
    let (payload, signature_hex, public_key_hex) = parse_input(args)?;
    let env = Env::default();
    let root = load_json_argument(&payload)?;
    let attestation = parse_attestation(&env, &root)?;
    let digest = hashing::verdict_message(&env, &attestation).to_array();
    verify_ed25519("verdict", &public_key_hex, &signature_hex, &digest)
}

/// Accepts either `<json> <signature> <pubkey>` (or named flags), or the flat positional form
/// `<pact_id> <condition_hash> <envelope_hash> <verdict> <amount> <issued_ledger> <signature>
/// <pubkey>` that mirrors the `verdict` signing command.
fn parse_input(args: &[String]) -> Result<(String, String, String), VerifyError> {
    if args.len() == 8 && !args.iter().any(|arg| arg.starts_with("--")) {
        let payload = format!(
            "{{\"pact_id\":\"{}\",\"condition_hash\":\"{}\",\"envelope_hash\":\"{}\",\"verdict\":\"{}\",\"amount\":\"{}\",\"issued_ledger\":{}}}",
            args[0], args[1], args[2], args[3], args[4], args[5]
        );
        return Ok((payload, args[6].clone(), args[7].clone()));
    }
    parse_verify_args(args, PAYLOAD_FLAGS)
}

pub(crate) fn parse_attestation(env: &Env, root: &Json) -> Result<VerdictAttestation, VerifyError> {
    let object = unwrap_payload(root, "VerdictAttestation")?;
    let pact_id = required_hex32(object, "pact_id")?;
    let condition_hash = required_hex32(object, "condition_hash")?;
    let envelope_hash = required_hex32(object, "envelope_hash")?;
    let verdict_text = required_text(object, "verdict")?;
    let verdict = match verdict_text.to_ascii_lowercase().as_str() {
        "allow" => Verdict::Allow,
        "deny" => Verdict::Deny,
        _ => {
            return Err(VerifyError::malformed(format!(
                "verdict: expected allow or deny, got {verdict_text}"
            )));
        }
    };
    let amount_text = required_text(object, "amount")?;
    let amount: i128 = amount_text
        .parse()
        .map_err(|_| VerifyError::malformed(format!("amount: not an i128: {amount_text}")))?;
    if amount < 0 {
        return Err(VerifyError::malformed(
            "amount: negative amounts are rejected before verification",
        ));
    }
    let issued_text = required_text(object, "issued_ledger")?;
    let issued_ledger: u32 = issued_text
        .parse()
        .map_err(|_| VerifyError::malformed(format!("issued_ledger: not a u32: {issued_text}")))?;
    Ok(VerdictAttestation {
        pact_id: BytesN::from_array(env, &pact_id),
        condition_hash: BytesN::from_array(env, &condition_hash),
        envelope_hash: BytesN::from_array(env, &envelope_hash),
        verdict,
        amount,
        issued_ledger,
    })
}
