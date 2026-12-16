//! Usage-voucher signer binding and replay rejection (ARCHITECTURE.md §4.4, ADR-010, #135).
//!
//! A voucher is bound to one `pact_id` and one `units` count by the signature over the
//! `pactwright-usage-v1:` digest, and only the pact's snapshotted `meter_key` is accepted.
//! A bad signature traps in `ed25519_verify`, so those cases are asserted as failures rather
//! than as `Error::BadSignature`, which the contract reserves.

use ed25519_dalek::Signer;
use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    IntoVal,
};

use super::*;
use crate::{Error, PactState, UsageVoucher};

fn meter_key_of(f: &Fixture, seed: u8) -> OpenParams {
    let mut params = f.metered_params(u64::from(seed));
    if let Metering::Units(terms) = &mut params.meter {
        terms.meter_key = public_key(&f.env, &signing_key(seed));
    }
    params
}

fn sign_usage_with(f: &Fixture, key: &SigningKey, pact_id: &BytesN<32>, units: u32) -> BytesN<64> {
    let voucher = UsageVoucher {
        pact_id: pact_id.clone(),
        units,
    };
    let digest = hashing::usage_message(&f.env, &voucher);
    BytesN::from_array(&f.env, &key.sign(&digest.to_array()).to_bytes())
}

/// A voucher is only good for the pact it names; pact B holds the same terms but a different id.
#[test]
fn a_voucher_signed_for_another_pact_is_rejected() {
    let f = Fixture::new();
    let a = f.pact.open(&f.metered_params(1));
    let b = f.pact.open(&f.metered_params(2));

    let for_a = f.sign_usage(&a, 5);
    assert!(f.pact.try_close_meter(&b, &5, &for_a).is_err());
    let for_b = f.sign_usage(&b, 5);
    assert!(f.pact.try_close_meter(&a, &5, &for_b).is_err());

    for pact_id in [&a, &b] {
        let pact = f.pact.get_pact(pact_id);
        assert_eq!(pact.state, PactState::Funded);
        assert_eq!(pact.paid_to_seller, 0);
    }
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}

/// Only the `meter_key` snapshotted in the pact is trusted; the same voucher content signed by
/// another key fails, and the same content signed by that pact's meter key succeeds.
#[test]
fn a_voucher_signed_by_another_meter_key_is_rejected() {
    let f = Fixture::new();
    let buyer_key = signing_key(21);
    let pact_id = f.pact.open(&meter_key_of(&f, 21));

    // The fixture's default meter signer (seed 9) is not this pact's meter key.
    assert!(f
        .pact
        .try_close_meter(&pact_id, &5, &f.sign_usage(&pact_id, 5))
        .is_err());
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);

    f.pact
        .close_meter(&pact_id, &5, &sign_usage_with(&f, &buyer_key, &pact_id, 5));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), 5_000);
}

/// The verifier signs verdicts, not usage; its key is not the pact's `meter_key`.
#[test]
fn a_verifier_signed_voucher_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let by_verifier = sign_usage_with(&f, &f.verifier, &pact_id, 10);
    assert!(f.pact.try_close_meter(&pact_id, &10, &by_verifier).is_err());
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}

/// The seller is the caller of `close_meter` but has no signing role: the meter key does all of
/// the authority. A voucher signed with any other key (here standing in for the seller's) fails.
#[test]
fn a_seller_signed_voucher_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    for seed in [3u8, 4, 5] {
        let by_seller = sign_usage_with(&f, &signing_key(seed), &pact_id, 10);
        assert!(f.pact.try_close_meter(&pact_id, &10, &by_seller).is_err());
    }
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);
}

/// One flipped bit in the signature — a corrupted transport, not a different claim.
#[test]
fn a_single_bit_flipped_signature_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let valid = f.sign_usage(&pact_id, 7);
    let bytes = valid.to_array();

    for index in [0usize, 31, 63] {
        let mut flipped = bytes;
        flipped[index] ^= 0x01;
        let signature = BytesN::from_array(&f.env, &flipped);
        assert!(f.pact.try_close_meter(&pact_id, &7, &signature).is_err());
    }
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);

    // The untouched signature still settles, so the rejections were the bits and not the fixture.
    f.pact.close_meter(&pact_id, &7, &valid);
    assert_eq!(f.balance(&f.seller), 7_000);
}

/// The signature commits to `units`: the same voucher presented with one more unit than was
/// signed does not go through. (`UsageVoucher` carries only `pact_id` and `units` — there is no
/// sequence number to tamper with.)
#[test]
fn a_signature_over_different_units_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let for_100 = f.sign_usage(&pact_id, 100);
    for units in [99u32, 101, 102] {
        assert!(f.pact.try_close_meter(&pact_id, &units, &for_100).is_err());
    }
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}

/// `close_meter` is the seller's entrypoint: a buyer who authorizes the exact same call still
/// cannot settle it.
#[test]
fn close_meter_rejects_a_non_seller_caller_with_a_valid_voucher() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = 5u32;
    let signature = f.sign_usage(&pact_id, units);

    f.env.mock_auths(&[MockAuth {
        address: &f.buyer,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "close_meter",
            args: (pact_id.clone(), units, signature.clone()).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    assert!(f
        .pact
        .try_close_meter(&pact_id, &units, &signature)
        .is_err());
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);

    f.env.mock_all_auths();
    f.pact.close_meter(&pact_id, &units, &signature);
    assert_eq!(f.balance(&f.seller), 5_000);
}

#[test]
fn close_meter_rejects_a_caller_that_authorizes_nothing() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.env.set_auths(&[]);
    assert!(f
        .pact
        .try_close_meter(&pact_id, &5, &f.sign_usage(&pact_id, 5))
        .is_err());
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}

/// Past `settle_deadline` the meter is closed too, which is what lets `release` refund the buyer.
#[test]
fn a_valid_voucher_after_the_settle_deadline_is_rejected_and_release_refunds() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &5, &f.sign_usage(&pact_id, 5)),
        Err(Ok(Error::SettleWindowClosed))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

    f.pact.release(&pact_id);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
}
