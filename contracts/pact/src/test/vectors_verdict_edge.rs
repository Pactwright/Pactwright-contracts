//! `VerdictAttestation` digest edge cases: verdict variants and `i128` amount boundaries.
//!
//! `verdict_message` is `sha256("pactwright-verdict-v1:" || xdr(VerdictAttestation))`. The
//! amount is an `ScVal::I128` with a signed 128-bit value split into `hi`/`lo` 64-bit parts,
//! so values above `i64::MAX` and above `u64::MAX` pin the XDR encoding TypeScript must match.

use super::*;
use std::vec;

use ed25519_dalek::{Signer, Verifier};
use soroban_sdk::{xdr::ToXdr, BytesN, Env};

use crate::test::signing_key;
use crate::{hashing, Verdict, VerdictAttestation};

fn attestation(env: &Env, verdict: Verdict, amount: i128, envelope_fill: u8) -> VerdictAttestation {
    VerdictAttestation {
        pact_id: BytesN::from_array(env, &[0x01; 32]),
        condition_hash: BytesN::from_array(env, &[0x02; 32]),
        envelope_hash: BytesN::from_array(env, &[envelope_fill; 32]),
        verdict,
        amount,
        issued_ledger: 123_456,
    }
}

#[test]
fn verdict_edge_digests_are_deterministic_and_verify() {
    let env = Env::default();
    let key = signing_key(7);
    let cases: [(Verdict, i128); 4] = [
        (Verdict::Allow, 0),
        (Verdict::Allow, 1),
        (Verdict::Allow, i64::MAX as i128 + 1),
        (Verdict::Deny, 0),
    ];
    for (verdict, amount) in cases {
        let att = attestation(&env, verdict, amount, 0x03);
        let digest = hashing::verdict_message(&env, &att);
        assert_eq!(digest, hashing::verdict_message(&env, &att.clone()));
        let signature = key.sign(&digest.to_array());
        assert!(
            key.verifying_key()
                .verify(&digest.to_array(), &signature)
                .is_ok(),
            "{verdict:?} amount {amount}: valid signature must verify"
        );
        // The digest is the domain-prefixed SHA-256 of the XDR preimage.
        let mut preimage = soroban_sdk::Bytes::from_slice(&env, b"pactwright-verdict-v1:");
        preimage.append(&att.clone().to_xdr(&env));
        let expected = env.crypto().sha256(&preimage).to_bytes();
        assert_eq!(digest, expected);
    }
}

#[test]
fn allow_zero_and_deny_zero_have_distinct_digests() {
    let env = Env::default();
    let allow = attestation(&env, Verdict::Allow, 0, 0x03);
    let deny = attestation(&env, Verdict::Deny, 0, 0x03);
    let allow_digest = hashing::verdict_message(&env, &allow);
    let deny_digest = hashing::verdict_message(&env, &deny);
    assert_ne!(allow_digest, deny_digest);
}

#[test]
fn envelope_hash_all_zero_and_all_ff_differ() {
    let env = Env::default();
    let zero = attestation(&env, Verdict::Allow, 0, 0x00);
    let ff = attestation(&env, Verdict::Allow, 0, 0xff);
    assert_ne!(
        hashing::verdict_message(&env, &zero),
        hashing::verdict_message(&env, &ff)
    );
}

#[test]
fn large_i128_amount_encodes_non_zero_hi_and_lo_parts() {
    let env = Env::default();
    let two_to_63 = i64::MAX as i128 + 1;
    let att = attestation(&env, Verdict::Allow, two_to_63, 0x03);
    let xdr = att.clone().to_xdr(&env);
    let bytes = {
        let mut out = vec![0u8; xdr.len() as usize];
        xdr.copy_into_slice(&mut out);
        out
    };
    // ScVal::I128 tag (0x0a), then Int128Parts { hi: i64, lo: u64 } as 16 big-endian bytes.
    let needle = [
        0x00, 0x00, 0x00, 0x0a, // ScVal::I128
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // hi = 0
        0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // lo = 2^63
    ];
    assert!(
        bytes.windows(needle.len()).any(|window| window == needle),
        "i64::MAX + 1 must encode as ScVal::I128 {{ hi: 0, lo: 2^63 }}"
    );

    // A value above u64::MAX needs a non-zero upper 64 bits: hi = 1, lo = 0.
    let above_u64 = i128::from(u64::MAX) + 1;
    let wide = attestation(&env, Verdict::Allow, above_u64, 0x03);
    let wide_xdr = wide.clone().to_xdr(&env);
    let mut wide_bytes = vec![0u8; wide_xdr.len() as usize];
    wide_xdr.copy_into_slice(&mut wide_bytes);
    let wide_needle = [
        0x00, 0x00, 0x00, 0x0a, // ScVal::I128
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, // hi = 1
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // lo = 0
    ];
    assert!(wide_bytes
        .windows(wide_needle.len())
        .any(|window| window == wide_needle));
    assert_ne!(
        hashing::verdict_message(&env, &wide),
        hashing::verdict_message(&env, &att),
        "swapping hi/lo must change the digest"
    );
}

#[test]
fn changed_amount_verdict_or_signature_fails_verification() {
    let env = Env::default();
    let key = signing_key(7);
    let att = attestation(&env, Verdict::Allow, 1, 0x03);
    let digest = hashing::verdict_message(&env, &att);
    let signature = key.sign(&digest.to_array()).to_bytes();

    for altered in [
        attestation(&env, Verdict::Allow, 2, 0x03),
        attestation(&env, Verdict::Deny, 1, 0x03),
        attestation(&env, Verdict::Allow, 1, 0x04),
    ] {
        let altered_digest = hashing::verdict_message(&env, &altered);
        assert_ne!(digest, altered_digest);
        let sig = ed25519_dalek::Signature::from_bytes(&signature);
        assert!(key
            .verifying_key()
            .verify(&altered_digest.to_array(), &sig)
            .is_err());
    }

    // A signature made by another key does not verify for the correct digest.
    let other = signing_key(9);
    let wrong_sig =
        ed25519_dalek::Signature::from_bytes(&other.sign(&digest.to_array()).to_bytes());
    assert!(key
        .verifying_key()
        .verify(&digest.to_array(), &wrong_sig)
        .is_err());
}
