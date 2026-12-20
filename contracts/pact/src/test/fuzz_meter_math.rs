//! Bolero property tests for metered `unit_price * units` arithmetic and cap conservation (#193).

use super::*;
use crate::{Error, Metering, PactState, UsageVoucher};

const ITERATIONS: usize = 200;

fn sign_usage_with_default_meter(f: &Fixture, pact_id: &BytesN<32>, units: u32) -> BytesN<64> {
    let voucher = UsageVoucher {
        pact_id: pact_id.clone(),
        units,
    };
    let digest = hashing::usage_message(&f.env, &voucher);
    BytesN::from_array(&f.env, &signing_key(9).sign(&digest.to_array()).to_bytes())
}

/// Fuzzes `(cap: i128, unit_price: i128, units: u64)`: invalid `open` inputs fail closed,
/// `close_meter` never panics on arithmetic overflow, and any successful close strictly
/// conserves `cap` (`paid_to_seller + returned_to_buyer == cap`).
#[test]
fn fuzz_meter_math_checked_mul_and_cap_conservation() {
    bolero::check!()
        .with_type::<(i128, i128, u64, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(raw_cap, raw_price, raw_units, large_price)| {
            let f = Fixture::new();

            // Non-positive cap or unit_price must fail closed at open.
            if raw_cap <= 0 || raw_price <= 0 {
                let mut bad = f.metered_params(1);
                bad.cap = raw_cap;
                if let Metering::Units(terms) = &mut bad.meter {
                    terms.unit_price = raw_price;
                }
                assert_eq!(f.pact.try_open(&bad), Err(Ok(Error::InvalidAmount)));
            }

            let cap = 1 + (raw_cap.unsigned_abs() % FUNDS as u128) as i128;
            let unit_price = if large_price {
                1 + (raw_price.unsigned_abs() % (i128::MAX as u128)) as i128
            } else {
                1 + (raw_price.unsigned_abs() % cap as u128) as i128
            };
            let units = u32::try_from(raw_units).unwrap_or(u32::MAX);

            let mut params = f.metered_params(2);
            params.cap = cap;
            if let Metering::Units(terms) = &mut params.meter {
                terms.unit_price = unit_price;
            }
            let pact_id = f.pact.open(&params);
            let sig = sign_usage_with_default_meter(&f, &pact_id, units);

            let res = f.pact.try_close_meter(&pact_id, &units, &sig);
            assert!(!matches!(res, Err(Err(_))), "close_meter trapped: {res:?}");

            match i128::from(units).checked_mul(unit_price) {
                Some(actual) if actual <= cap => {
                    assert_eq!(res, Ok(Ok(())));
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Settled);
                    assert_eq!(pact.paid_to_seller, actual);
                    assert_eq!(pact.returned_to_buyer, cap - actual);
                    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
                    assert_eq!(f.escrow_balance(), 0);
                    assert_eq!(f.balance(&f.buyer) + f.balance(&f.seller), FUNDS);
                }
                _ => {
                    assert_eq!(res, Err(Ok(Error::InvalidAmount)));
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Funded);
                    assert_eq!(f.escrow_balance(), cap);
                    assert_eq!(
                        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
                        FUNDS
                    );
                }
            }
        });
}

/// Edge cases (`unit_price = i128::MAX / 2, units = 3`; `unit_price = 1, units = u64::MAX`)
/// and negative failure-mode checks prove overflowing or over-cap inputs fail closed.
#[test]
fn fuzz_meter_math_overflow_edge_cases_and_negative_controls() {
    let f = Fixture::new();

    // Edge case 1: unit_price = i128::MAX / 2, units = 3 overflows i128.
    let mut overflow_params = f.metered_params(1);
    if let Metering::Units(terms) = &mut overflow_params.meter {
        terms.unit_price = i128::MAX / 2;
    }
    let p1 = f.pact.open(&overflow_params);
    let sig1 = sign_usage_with_default_meter(&f, &p1, 3);
    assert_eq!(
        f.pact.try_close_meter(&p1, &3, &sig1),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.pact.get_pact(&p1).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);

    // Edge case 2: unit_price = 1, units = u64::MAX exceeds u32 ABI bound; u32::MAX > CAP fails closed.
    assert!(u32::try_from(u64::MAX).is_err());
    let mut unit_one_params = f.metered_params(2);
    if let Metering::Units(terms) = &mut unit_one_params.meter {
        terms.unit_price = 1;
    }
    let p2 = f.pact.open(&unit_one_params);
    let sig2 = sign_usage_with_default_meter(&f, &p2, u32::MAX);
    assert_eq!(
        f.pact.try_close_meter(&p2, &u32::MAX, &sig2),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}
