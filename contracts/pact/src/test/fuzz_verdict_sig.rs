//! Adversarial fuzzing of `record_verdict` (ROADMAP C-51): random 64-byte signatures, and
//! single-bit flips across every signed field and the signature itself, are always rejected and
//! leave the pact `Funded` with its escrow untouched.
//!
//! The signature check calls the host's `ed25519_verify`, which traps on a bad signature
//! (see `Error::BadSignature`), so a rejected call is `Err(_)`, not necessarily a contract error.

use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState, Verdict, VerdictAttestation};

const ITERATIONS: usize = 200;

fn flip(bytes: &mut [u8], bit: usize) {
    bytes[bit / 8] ^= 1 << (bit % 8);
}

/// The attestation with exactly one bit of `field` flipped. Fields: 0 `pact_id`,
/// 1 `condition_hash`, 2 `envelope_hash`, 3 `amount`.
fn mutate(f: &Fixture, a: &VerdictAttestation, field: u8, bit: usize) -> VerdictAttestation {
    let mut m = a.clone();
    match field % 4 {
        0 => {
            let mut b = a.pact_id.to_array();
            flip(&mut b, bit % 256);
            m.pact_id = BytesN::from_array(&f.env, &b);
        }
        1 => {
            let mut b = a.condition_hash.to_array();
            flip(&mut b, bit % 256);
            m.condition_hash = BytesN::from_array(&f.env, &b);
        }
        2 => {
            let mut b = a.envelope_hash.to_array();
            flip(&mut b, bit % 256);
            m.envelope_hash = BytesN::from_array(&f.env, &b);
        }
        _ => m.amount ^= 1i128 << (bit % 128),
    }
    assert_ne!(m, *a);
    m
}

fn assert_untouched(f: &Fixture, pact_id: &BytesN<32>) {
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.allowed_amount, 0);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.seller), 0);
}

/// Control: the unmodified attestation and signature are accepted, so the rejections above are
/// caused by the mutation and not by a broken fixture.
fn assert_valid_pair_is_accepted(f: &Fixture, pact_id: &BytesN<32>) {
    let a = f.attestation(pact_id, Verdict::Allow, CAP);
    f.pact.record_verdict(pact_id, &a, &f.sign(&a));
    assert_eq!(f.pact.get_pact(pact_id).state, PactState::Allowed);
}

/// Random signatures never record a verdict.
#[test]
fn fuzz_random_signature_is_rejected() {
    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(lo, hi, deny)| {
            let f = Fixture::new();
            let pact_id = f.open(1);
            let verdict = if deny { Verdict::Deny } else { Verdict::Allow };
            let a = f.attestation(&pact_id, verdict, if deny { 0 } else { CAP });

            let mut sig = [0u8; 64];
            sig[..32].copy_from_slice(&lo);
            sig[32..].copy_from_slice(&hi);
            let sig = BytesN::from_array(&f.env, &sig);
            assert!(f.pact.try_record_verdict(&pact_id, &a, &sig).is_err());
            assert_untouched(&f, &pact_id);
            assert_valid_pair_is_accepted(&f, &pact_id);
        });
}

/// A single flipped bit in `pact_id`, `condition_hash`, `amount` or `envelope_hash` of a validly
/// signed attestation is rejected.
#[test]
fn fuzz_single_bit_field_mutations_are_rejected() {
    bolero::check!()
        .with_type::<(u8, u16)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(field, bit)| {
            let f = Fixture::new();
            let pact_id = f.open(1);
            let a = f.attestation(&pact_id, Verdict::Allow, CAP);
            let sig = f.sign(&a);

            let m = mutate(&f, &a, field, usize::from(bit));
            assert!(f.pact.try_record_verdict(&pact_id, &m, &sig).is_err());
            assert_untouched(&f, &pact_id);
            assert_valid_pair_is_accepted(&f, &pact_id);
        });
}

/// A single flipped bit anywhere in the 512-bit signature is rejected.
#[test]
fn fuzz_single_bit_signature_mutations_are_rejected() {
    bolero::check!()
        .with_type::<u16>()
        .with_iterations(ITERATIONS)
        .for_each(|&bit| {
            let f = Fixture::new();
            let pact_id = f.open(1);
            let a = f.attestation(&pact_id, Verdict::Allow, CAP);

            let mut sig = f.sign(&a).to_array();
            flip(&mut sig, usize::from(bit) % 512);
            let sig = BytesN::from_array(&f.env, &sig);
            assert!(f.pact.try_record_verdict(&pact_id, &a, &sig).is_err());
            assert_untouched(&f, &pact_id);
            assert_valid_pair_is_accepted(&f, &pact_id);
        });
}

/// Exhaustive over the edges the fuzzer would only hit by luck: bits 0 and 511 of the signature,
/// the first and last bit of every field, and every bit of `amount`.
#[test]
fn edge_bits_are_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let a = f.attestation(&pact_id, Verdict::Allow, CAP);
    let sig = f.sign(&a);

    for bit in [0usize, 1, 7, 8, 255, 256, 504, 510, 511] {
        let mut flipped = sig.to_array();
        flip(&mut flipped, bit);
        let flipped = BytesN::from_array(&f.env, &flipped);
        assert!(
            f.pact.try_record_verdict(&pact_id, &a, &flipped).is_err(),
            "signature bit {bit}"
        );
    }
    for field in 0..3u8 {
        for bit in [0usize, 7, 128, 255] {
            let m = mutate(&f, &a, field, bit);
            assert!(
                f.pact.try_record_verdict(&pact_id, &m, &sig).is_err(),
                "field {field} bit {bit}"
            );
        }
    }
    for bit in 0..128usize {
        let m = mutate(&f, &a, 3, bit);
        assert!(
            f.pact.try_record_verdict(&pact_id, &m, &sig).is_err(),
            "amount bit {bit}"
        );
    }
    assert_untouched(&f, &pact_id);
    assert_valid_pair_is_accepted(&f, &pact_id);
}

/// Signing the right attestation with the wrong key, or a signature that is all zeros or all
/// ones, never records a verdict, and a failed attempt does not burn the one attestation.
#[test]
fn degenerate_and_foreign_signatures_fail_closed() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let a = f.attestation(&pact_id, Verdict::Allow, CAP);

    for sig in [[0u8; 64], [0xff; 64]] {
        let sig = BytesN::from_array(&f.env, &sig);
        assert!(f.pact.try_record_verdict(&pact_id, &a, &sig).is_err());
    }
    for seed in [1u8, 2, 8, 9, 255] {
        let foreign = f.sign_with(&signing_key(seed), &a);
        assert!(f.pact.try_record_verdict(&pact_id, &a, &foreign).is_err());
    }
    assert_untouched(&f, &pact_id);
    assert_valid_pair_is_accepted(&f, &pact_id);
    // Once recorded, the same valid pair is rejected with a typed error, not accepted twice.
    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &a, &f.sign(&a)),
        Err(Ok(Error::InvalidState))
    );
}
