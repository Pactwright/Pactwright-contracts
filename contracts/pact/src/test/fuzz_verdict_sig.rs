//! Malformed signature and corrupted payload fuzz harness for `record_verdict`
//! (ROADMAP C-57, issue #196).
//!
//! Fuzzes arbitrary 64-byte signature arrays and single-bit / random field mutations across
//! `pact_id`, `condition_hash`, `amount`, `envelope_hash`, and `signature` on a valid signed
//! attestation. Asserts every mutated attestation is rejected and pact state remains `Funded`,
//! while the unmutated attestation still succeeds.

use soroban_sdk::BytesN;

use super::*;
use crate::{PactState, Verdict};

const ITERATIONS: usize = 200;

fn flip_bit_32(env: &Env, bytes: &BytesN<32>, bit_idx: u16) -> BytesN<32> {
    let mut arr = bytes.to_array();
    let idx = (bit_idx % 256) as usize;
    arr[idx / 8] ^= 1 << (idx % 8);
    BytesN::from_array(env, &arr)
}

fn flip_bit_64(env: &Env, bytes: &BytesN<64>, bit_idx: u16) -> BytesN<64> {
    let mut arr = bytes.to_array();
    let idx = (bit_idx % 512) as usize;
    arr[idx / 8] ^= 1 << (idx % 8);
    BytesN::from_array(env, &arr)
}

/// Fuzzes arbitrary 64-byte signatures and single-bit flips across `pact_id`, `condition_hash`,
/// `amount`, `envelope_hash`, and `signature`.
#[test]
fn fuzz_verdict_sig_rejects_random_and_bit_flipped_payloads() {
    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], u8, u16)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(sig_lo, sig_hi, target_field, bit_raw)| {
            let f = Fixture::new();
            let pact_id = f.open(1);
            let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
            let signature = f.sign(&attestation);

            // 1. Arbitrary 64-byte signature array.
            let mut raw_sig = [0u8; 64];
            raw_sig[..32].copy_from_slice(&sig_lo);
            raw_sig[32..].copy_from_slice(&sig_hi);
            let arbitrary_sig = BytesN::from_array(&f.env, &raw_sig);
            let res_arb = f
                .pact
                .try_record_verdict(&pact_id, &attestation, &arbitrary_sig);
            assert!(
                res_arb.is_err(),
                "arbitrary 64-byte signature must be rejected"
            );
            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

            // 2. Single-bit flip across pact_id, condition_hash, amount, envelope_hash, or signature.
            let mut mutated_att = attestation.clone();
            let mut mutated_sig = signature.clone();
            match target_field % 5 {
                0 => mutated_att.pact_id = flip_bit_32(&f.env, &attestation.pact_id, bit_raw),
                1 => {
                    mutated_att.condition_hash =
                        flip_bit_32(&f.env, &attestation.condition_hash, bit_raw);
                }
                2 => {
                    let bit = (bit_raw % 127) as u32;
                    mutated_att.amount = attestation.amount ^ (1i128 << bit);
                }
                3 => {
                    mutated_att.envelope_hash =
                        flip_bit_32(&f.env, &attestation.envelope_hash, bit_raw);
                }
                _ => {
                    mutated_sig = flip_bit_64(&f.env, &signature, bit_raw);
                }
            }

            let res_mut = f
                .pact
                .try_record_verdict(&pact_id, &mutated_att, &mutated_sig);
            assert!(
                res_mut.is_err(),
                "single-bit mutation on field {} must be rejected",
                target_field % 5
            );
            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

            // 3. The untouched attestation + signature still succeeds.
            f.pact.record_verdict(&pact_id, &attestation, &signature);
            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
        });
}

#[test]
fn bit_0_and_bit_511_flips_on_signature_are_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);

    for bit in [0u16, 511u16] {
        let flipped = flip_bit_64(&f.env, &signature, bit);
        let res = f.pact.try_record_verdict(&pact_id, &attestation, &flipped);
        assert!(res.is_err(), "signature bit {bit} flip must be rejected");
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    }

    // All-zero and all-0xff 64-byte signatures also fail closed.
    for fill in [0x00u8, 0xffu8] {
        let forged = BytesN::from_array(&f.env, &[fill; 64]);
        assert!(f
            .pact
            .try_record_verdict(&pact_id, &attestation, &forged)
            .is_err());
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    }

    // Original signature still records cleanly.
    f.pact.record_verdict(&pact_id, &attestation, &signature);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
}

#[test]
fn single_bit_flips_across_all_attestation_fields_fail_closed() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);

    let mut bad_pact = attestation.clone();
    bad_pact.pact_id = flip_bit_32(&f.env, &attestation.pact_id, 0);
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &bad_pact, &signature)
        .is_err());

    let mut bad_cond = attestation.clone();
    bad_cond.condition_hash = flip_bit_32(&f.env, &attestation.condition_hash, 255);
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &bad_cond, &signature)
        .is_err());

    let mut bad_amount = attestation.clone();
    bad_amount.amount ^= 1;
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &bad_amount, &signature)
        .is_err());

    let mut bad_env = attestation.clone();
    bad_env.envelope_hash = flip_bit_32(&f.env, &attestation.envelope_hash, 128);
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &bad_env, &signature)
        .is_err());

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
}
