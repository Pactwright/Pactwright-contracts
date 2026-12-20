//! Bolero property tests for M2 escrow fund conservation (ROADMAP C-57, #189).
//!
//! Verifies that `paid_to_seller + returned_to_buyer == cap` and
//! `buyer_delta + seller_delta + contract_delta == 0` across arbitrary `i128` caps,
//! verdict amounts, `is_allow`, and `Silence` policies, and that invalid amounts fail closed.

use soroban_sdk::token::StellarAssetClient;
use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 200;
const MAX_CAP: i128 = 1_000_000_000_000_000; // 100M USDC in stroops

fn open_with_cap(
    f: &Fixture,
    nonce: u64,
    cap: i128,
    silence: Silence,
) -> (BytesN<32>, i128, i128, i128) {
    if f.balance(&f.buyer) < cap {
        let shortfall = cap - f.balance(&f.buyer);
        StellarAssetClient::new(&f.env, &f.token.address).mint(&f.buyer, &shortfall);
    }
    let buyer0 = f.balance(&f.buyer);
    let seller0 = f.balance(&f.seller);
    let contract0 = f.escrow_balance();

    let mut params = f.params(nonce);
    params.cap = cap;
    params.silence = silence;
    let pact_id = f.pact.open(&params);
    (pact_id, buyer0, seller0, contract0)
}

fn assert_terminal_conservation(
    f: &Fixture,
    pact_id: &BytesN<32>,
    cap: i128,
    buyer0: i128,
    seller0: i128,
    contract0: i128,
) {
    let buyer_delta = f.balance(&f.buyer) - buyer0;
    let seller_delta = f.balance(&f.seller) - seller0;
    let contract_delta = f.escrow_balance() - contract0;

    assert_eq!(
        buyer_delta + seller_delta + contract_delta,
        0,
        "fund conservation violated: buyer_delta={buyer_delta}, seller_delta={seller_delta}, contract_delta={contract_delta}"
    );
    assert_eq!(contract_delta, 0, "escrow must return to pre-open balance");

    let pact = f.pact.get_pact(pact_id);
    assert!(pact.state.is_terminal());
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
    assert_eq!(seller_delta, pact.paid_to_seller);
    assert_eq!(buyer_delta, -pact.paid_to_seller);
}

fn assert_in_flight_conservation(
    f: &Fixture,
    cap: i128,
    buyer0: i128,
    seller0: i128,
    contract0: i128,
) {
    let buyer_delta = f.balance(&f.buyer) - buyer0;
    let seller_delta = f.balance(&f.seller) - seller0;
    let contract_delta = f.escrow_balance() - contract0;

    assert_eq!(buyer_delta, -cap);
    assert_eq!(seller_delta, 0);
    assert_eq!(contract_delta, cap);
    assert_eq!(buyer_delta + seller_delta + contract_delta, 0);
}

/// Fuzzes `(cap, verdict_amount, is_allow, silence_policy)` across both verdict-driven and
/// silence-driven terminal transitions, asserting `buyer_delta + seller_delta + contract_delta == 0`.
#[test]
fn fuzz_conservation_across_caps_verdicts_and_silence() {
    bolero::check!()
        .with_type::<(u64, u64, u64, bool, bool, bool, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(cap_raw, amount_raw, actual_raw, is_allow, silence_pay, use_silence, do_settle)| {
                let f = Fixture::new();
                let cap = 1 + (i128::from(cap_raw) % MAX_CAP);
                let silence = if silence_pay {
                    Silence::Pay
                } else {
                    Silence::Refund
                };
                let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 1, cap, silence);
                let params = f.pact.get_pact(&pact_id);

                if use_silence {
                    f.advance_to(params.verdict_deadline + 1);
                    if silence_pay {
                        if do_settle {
                            let actual = 1 + (i128::from(actual_raw) % cap);
                            f.pact.settle(&pact_id, &actual);
                        } else {
                            f.advance_to(params.settle_deadline + 1);
                            f.pact.release(&pact_id);
                        }
                    } else {
                        f.pact.release(&pact_id);
                    }
                } else if is_allow {
                    let verdict_amount = 1 + (i128::from(amount_raw) % cap);
                    f.verdict(&pact_id, Verdict::Allow, verdict_amount);
                    if do_settle {
                        let actual = 1 + (i128::from(actual_raw) % verdict_amount);
                        f.pact.settle(&pact_id, &actual);
                    } else {
                        f.advance_to(params.settle_deadline + 1);
                        f.pact.release(&pact_id);
                    }
                } else {
                    f.verdict(&pact_id, Verdict::Deny, 0);
                    f.pact.release(&pact_id);
                }

                assert_terminal_conservation(&f, &pact_id, cap, buyer0, seller0, contract0);
            },
        );
}

/// Fuzzes invalid verdict and settlement amounts (`amount < 0`, `amount > cap`, `Allow(0)`,
/// `Deny(!= 0)`) and proves they fail closed without moving funds, then completes a valid
/// terminal transition and asserts `buyer_delta + seller_delta + contract_delta == 0`.
#[test]
fn fuzz_conservation_invalid_amounts_fail_closed() {
    bolero::check!()
        .with_type::<(u64, i128, bool, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(cap_raw, raw_amount, is_allow, silence_pay)| {
            let f = Fixture::new();
            let cap = 1 + (i128::from(cap_raw) % MAX_CAP);
            let silence = if silence_pay {
                Silence::Pay
            } else {
                Silence::Refund
            };
            let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 1, cap, silence);

            // Force `bad_amount` into the invalid region for the chosen verdict.
            let bad_amount = if is_allow {
                if raw_amount > 0 && raw_amount <= cap {
                    cap + 1
                } else {
                    raw_amount
                }
            } else if raw_amount == 0 {
                1
            } else {
                raw_amount
            };

            let verdict = if is_allow {
                Verdict::Allow
            } else {
                Verdict::Deny
            };
            let att = f.attestation(&pact_id, verdict, bad_amount);
            let sig = f.sign(&att);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                Err(Ok(Error::InvalidAmount))
            );
            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
            assert_in_flight_conservation(&f, cap, buyer0, seller0, contract0);

            // Now record a valid verdict, test invalid settle amounts if Allowed, and finish.
            if is_allow {
                f.verdict(&pact_id, Verdict::Allow, cap);
                for bad_settle in [0i128, -1, cap.saturating_add(1)] {
                    assert_eq!(
                        f.pact.try_settle(&pact_id, &bad_settle),
                        Err(Ok(Error::InvalidAmount))
                    );
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
                    assert_in_flight_conservation(&f, cap, buyer0, seller0, contract0);
                }
                f.pact.settle(&pact_id, &cap);
            } else {
                f.verdict(&pact_id, Verdict::Deny, 0);
                f.pact.release(&pact_id);
            }

            assert_terminal_conservation(&f, &pact_id, cap, buyer0, seller0, contract0);
        });
}

/// Deterministic edge cases: `cap = 1` with `amount = 0` and `amount = 1`, plus
/// `cap = 1_000_000_000_000_000` (100M USDC in stroops) across partial, full, deny, and silence paths.
#[test]
fn fuzz_conservation_edge_cases_small_and_large_caps() {
    // 1. cap = 1, amount = 0: Allow(0) fails closed; Deny(0) + release conserves funds.
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 1, 1, Silence::Refund);

        let bad_att = f.attestation(&pact_id, Verdict::Allow, 0);
        let bad_sig = f.sign(&bad_att);
        assert_eq!(
            f.pact.try_record_verdict(&pact_id, &bad_att, &bad_sig),
            Err(Ok(Error::InvalidAmount))
        );
        assert_in_flight_conservation(&f, 1, buyer0, seller0, contract0);

        f.verdict(&pact_id, Verdict::Deny, 0);
        f.pact.release(&pact_id);
        assert_terminal_conservation(&f, &pact_id, 1, buyer0, seller0, contract0);
    }

    // 2. cap = 1, amount = 1: Allow(1) + settle(1) conserves funds.
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 2, 1, Silence::Pay);
        f.verdict(&pact_id, Verdict::Allow, 1);
        f.pact.settle(&pact_id, &1);
        assert_terminal_conservation(&f, &pact_id, 1, buyer0, seller0, contract0);
    }

    // 3. cap = 1_000_000_000_000_000 (100M USDC in stroops) across partial, full, deny, silence.
    let large = MAX_CAP;
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 3, large, Silence::Refund);
        f.verdict(&pact_id, Verdict::Allow, large / 2);
        f.pact.settle(&pact_id, &(large / 3));
        assert_terminal_conservation(&f, &pact_id, large, buyer0, seller0, contract0);
    }
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 4, large, Silence::Pay);
        f.verdict(&pact_id, Verdict::Allow, large);
        f.pact.settle(&pact_id, &large);
        assert_terminal_conservation(&f, &pact_id, large, buyer0, seller0, contract0);
    }
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 5, large, Silence::Refund);
        f.verdict(&pact_id, Verdict::Deny, 0);
        f.pact.release(&pact_id);
        assert_terminal_conservation(&f, &pact_id, large, buyer0, seller0, contract0);
    }
    {
        let f = Fixture::new();
        let (pact_id, buyer0, seller0, contract0) = open_with_cap(&f, 6, large, Silence::Pay);
        let pact = f.pact.get_pact(&pact_id);
        f.advance_to(pact.verdict_deadline + 1);
        f.pact.settle(&pact_id, &(large - 1));
        assert_terminal_conservation(&f, &pact_id, large, buyer0, seller0, contract0);
    }
}
