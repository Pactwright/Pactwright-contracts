//! Adversarial fuzzing of `close_meter` (ROADMAP C-52): a seller who forges or tampers with the
//! buyer's `UsageVoucher` never settles a metered pact. Random 64-byte signatures and
//! single-bit mutations of a validly signed voucher are all rejected, and the pact stays
//! `Funded` with the escrow untouched.
//!
//! `meter.rs` is only exercised here, never changed. The signature check calls the host's
//! `ed25519_verify`, which traps, so a rejected call is `Err(_)`.

use ed25519_dalek::Signer;
use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState};

const ITERATIONS: usize = 200;
const UNIT_PRICE: i128 = 1_000;
/// Largest unit count whose product with `UNIT_PRICE` stays within `CAP`.
const MAX_UNITS: u32 = (CAP / UNIT_PRICE) as u32;

fn flip(bytes: &mut [u8], bit: usize) {
    bytes[bit / 8] ^= 1 << (bit % 8);
}

fn assert_untouched(f: &Fixture, pact_id: &BytesN<32>) {
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
}

/// Control: the untouched voucher still settles, so the rejections are caused by the mutation.
fn assert_valid_voucher_settles(f: &Fixture, pact_id: &BytesN<32>, units: u32) {
    f.pact
        .close_meter(pact_id, &units, &f.sign_usage(pact_id, units));
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, i128::from(units) * UNIT_PRICE);
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, CAP);
    assert_eq!(f.escrow_balance(), 0);
}

/// Random 64-byte signatures never close a meter.
#[test]
fn fuzz_random_signature_is_rejected() {
    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(lo, hi, units_raw)| {
            let f = Fixture::new();
            let units = units_raw % (MAX_UNITS + 1);
            let pact_id = f.pact.open(&f.metered_params(1));

            let mut sig = [0u8; 64];
            sig[..32].copy_from_slice(&lo);
            sig[32..].copy_from_slice(&hi);
            let sig = BytesN::from_array(&f.env, &sig);
            assert!(f.pact.try_close_meter(&pact_id, &units, &sig).is_err());
            assert_untouched(&f, &pact_id);
            assert_valid_voucher_settles(&f, &pact_id, units);
        });
}

/// One mutated field of a validly signed voucher: a flipped bit in the unit count, a flipped
/// bit in the pact id (a different pact's voucher), or a flipped bit in the signature.
#[test]
fn fuzz_single_bit_mutations_are_rejected() {
    bolero::check!()
        .with_type::<(u8, u16, u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(field, bit, units_raw)| {
            let f = Fixture::new();
            let units = units_raw % (MAX_UNITS + 1);
            let pact_id = f.pact.open(&f.metered_params(1));
            let sig = f.sign_usage(&pact_id, units);

            let result = match field % 3 {
                0 => f
                    .pact
                    .try_close_meter(&pact_id, &(units ^ (1u32 << (bit % 32))), &sig),
                1 => {
                    let mut id = pact_id.to_array();
                    flip(&mut id, usize::from(bit) % 256);
                    f.pact
                        .try_close_meter(&BytesN::from_array(&f.env, &id), &units, &sig)
                }
                _ => {
                    let mut s = sig.to_array();
                    flip(&mut s, usize::from(bit) % 512);
                    f.pact
                        .try_close_meter(&pact_id, &units, &BytesN::from_array(&f.env, &s))
                }
            };
            assert!(result.is_err());
            assert_untouched(&f, &pact_id);
            assert_valid_voucher_settles(&f, &pact_id, units);
        });
}

/// The edge named in the issue: a validly signed voucher for `n` units cannot be redeemed for
/// `n + 1`, and the other boundary cases (bits 0 and 511 of the signature, units 0 and the
/// maximum, a wrong key, degenerate signatures) fail closed too.
#[test]
fn edge_cases_fail_closed() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));

    for units in [0u32, 1, 17, MAX_UNITS - 1] {
        let sig = f.sign_usage(&pact_id, units);
        assert!(
            f.pact
                .try_close_meter(&pact_id, &(units + 1), &sig)
                .is_err(),
            "units + 1 on a voucher signed for {units}"
        );
    }
    // The maximum count is signed for, and one more is over the cap: a typed error, even though
    // the signature is for that count.
    let over = MAX_UNITS + 1;
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &over, &f.sign_usage(&pact_id, over)),
        Err(Ok(Error::InvalidAmount))
    );

    let sig = f.sign_usage(&pact_id, 10);
    for bit in [0usize, 1, 255, 256, 510, 511] {
        let mut s = sig.to_array();
        flip(&mut s, bit);
        let s = BytesN::from_array(&f.env, &s);
        assert!(
            f.pact.try_close_meter(&pact_id, &10, &s).is_err(),
            "signature bit {bit}"
        );
    }
    for degenerate in [[0u8; 64], [0xff; 64]] {
        let s = BytesN::from_array(&f.env, &degenerate);
        assert!(f.pact.try_close_meter(&pact_id, &10, &s).is_err());
    }
    // A voucher signed by the verifier key or any key other than the pact's meter key.
    for seed in [1u8, 7, 8, 10] {
        let voucher = crate::UsageVoucher {
            pact_id: pact_id.clone(),
            units: 10,
        };
        let digest = hashing::usage_message(&f.env, &voucher).to_array();
        let foreign = BytesN::from_array(&f.env, &signing_key(seed).sign(&digest).to_bytes());
        assert!(f.pact.try_close_meter(&pact_id, &10, &foreign).is_err());
    }

    assert_untouched(&f, &pact_id);
    assert_valid_voucher_settles(&f, &pact_id, 10);
}

/// A voucher is bound to its pact: pact A's voucher never settles pact B, even when both pacts
/// have the same terms and unit count.
#[test]
fn voucher_does_not_cross_pacts() {
    let f = Fixture::new();
    let a = f.pact.open(&f.metered_params(1));
    let b = f.pact.open(&f.metered_params(2));
    let sig_a = f.sign_usage(&a, 5);
    assert!(f.pact.try_close_meter(&b, &5, &sig_a).is_err());
    assert_eq!(f.pact.get_pact(&b).state, PactState::Funded);
    assert_eq!(f.pact.get_pact(&a).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}
