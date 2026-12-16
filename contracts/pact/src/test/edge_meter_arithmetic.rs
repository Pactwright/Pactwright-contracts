//! `close_meter` unit, cap and overflow boundaries (ARCHITECTURE.md §4.4, #134).
//!
//! The default meter price in `metered_params` is 1_000 stroops per unit and the cap is
//! 10_000_000, so `units = 10_000` is the exact `units * unit_price == cap` boundary.

use super::*;
use crate::{Error, PactState, UsageVoucher};

fn metered_at(f: &Fixture, nonce: u64, unit_price: i128) -> OpenParams {
    let mut params = f.metered_params(nonce);
    if let Metering::Units(terms) = &mut params.meter {
        terms.unit_price = unit_price;
    }
    params
}

/// The contract computes `actual = units * unit_price` in `i128` and pays the seller that much.
fn close(f: &Fixture, pact_id: &BytesN<32>, units: u32) {
    f.pact
        .close_meter(pact_id, &units, &f.sign_usage(pact_id, units));
}

#[test]
fn zero_units_settles_with_nothing_to_the_seller() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    close(&f, &pact_id, 0);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn one_unit_pays_exactly_one_unit_price() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    close(&f, &pact_id, 1);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.paid_to_seller, 1_000);
    assert_eq!(pact.returned_to_buyer, CAP - 1_000);
    assert_eq!(f.balance(&f.seller), 1_000);
    assert_eq!(f.balance(&f.buyer), FUNDS - 1_000);
    // Closing the meter is terminal: the unused remainder goes back to the buyer in the same call.
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn usage_exactly_at_the_cap_is_accepted() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = (CAP / 1_000) as u32;
    assert_eq!(i128::from(units) * 1_000, CAP);
    close(&f, &pact_id, units);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, CAP);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn one_unit_above_the_cap_is_rejected_and_escrow_is_untouched() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = (CAP / 1_000) as u32 + 1;

    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units)),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.escrow_balance(), CAP);
}

/// The `u32` ceiling of `units` still cannot overflow `i128` at an ordinary price: it is caught
/// by the cap check first, as a typed error rather than an arithmetic panic.
#[test]
fn max_u32_units_is_rejected_as_invalid_amount() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let signed = f.sign_usage(&pact_id, u32::MAX);

    assert_eq!(
        f.pact.try_close_meter(&pact_id, &u32::MAX, &signed),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}

/// `unit_price` is only checked to be positive at open, so a price large enough to overflow the
/// `units * unit_price` product must still fail closed with a typed error.
#[test]
fn a_product_that_overflows_i128_is_rejected_as_invalid_amount() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&metered_at(&f, 1, i128::MAX));
    assert!(matches!(
        f.pact.get_pact(&pact_id).meter,
        Metering::Units(_)
    ));

    for units in [1u32, 2, u32::MAX] {
        let voucher = UsageVoucher {
            pact_id: pact_id.clone(),
            units,
        };
        let digest = hashing::usage_message(&f.env, &voucher);
        let signature =
            BytesN::from_array(&f.env, &signing_key(9).sign(&digest.to_array()).to_bytes());
        assert_eq!(
            f.pact.try_close_meter(&pact_id, &units, &signature),
            Err(Ok(Error::InvalidAmount)),
            "units {units} must not panic on overflow"
        );
    }
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);
}

/// A high but in-range price still has to respect the cap, and an accepted boundary still pays.
#[test]
fn a_large_unit_price_still_clamps_to_the_cap() {
    let f = Fixture::new();
    let price = CAP; // one unit already consumes the whole cap
    let pact_id = f.pact.open(&metered_at(&f, 1, price));

    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &2, &f.sign_usage(&pact_id, 2)),
        Err(Ok(Error::InvalidAmount))
    );
    close(&f, &pact_id, 1);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.escrow_balance(), 0);
}
