//! Bolero property tests for M2 escrow fund conservation (ROADMAP C-94, #189).
//!
//! Fuzzes `(cap, verdict_amount, is_allow, silence_policy)` across valid and invalid inputs and
//! asserts `buyer_delta + seller_delta + contract_delta == 0` after every terminal transition,
//! together with `paid_to_seller + returned_to_buyer == cap`.

use soroban_sdk::{token::StellarAssetClient, BytesN};

use super::*;
use crate::{Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 150;

/// 100M USDC in stroops (7 decimals).
const LARGE_CAP: i128 = 1_000_000_000_000_000;

fn pick_cap(raw: u64) -> i128 {
    match raw % 6 {
        0 => 1,
        1 => LARGE_CAP,
        2 => 1 + (raw % 1_000) as i128,
        3 => 1 + (raw % CAP as u64) as i128,
        4 => 1 + (raw % (CAP as u64 * 4)) as i128,
        _ => 1 + (raw % (CAP as u64 * 50)) as i128,
    }
}

fn pick_amount(raw: u64, cap: i128, allow: bool) -> i128 {
    let cap_u = cap as u64;
    if allow {
        match raw % 6 {
            0 => 0,                            // invalid for Allow
            1 => cap,                          // valid, full
            2 => 1,                            // valid, minimum
            3 => cap + 1,                      // invalid, over cap
            4 => -(1 + (raw % 1_000) as i128), // invalid, negative
            _ => 1 + (raw % cap_u) as i128,    // valid, partial
        }
    } else {
        match raw % 4 {
            0 => 0,                            // valid Deny
            1 => 1,                            // invalid Deny amount
            2 => cap,                          // invalid Deny amount
            _ => -(1 + (raw % 1_000) as i128), // invalid Deny amount
        }
    }
}

fn ensure_buyer_funds(f: &Fixture, cap: i128) {
    let balance = f.balance(&f.buyer);
    if balance < cap {
        StellarAssetClient::new(&f.env, &f.token.address).mint(&f.buyer, &(cap - balance));
    }
}

fn open_with_cap(f: &Fixture, nonce: u64, cap: i128, silence: Silence) -> BytesN<32> {
    ensure_buyer_funds(f, cap);
    let mut params = f.params(nonce);
    params.cap = cap;
    params.silence = silence;
    f.pact.open(&params)
}

/// Balances captured immediately after `open`, before any terminal transition.
struct Baseline {
    buyer: i128,
    seller: i128,
    contract: i128,
    cap: i128,
}

fn baseline(f: &Fixture, cap: i128) -> Baseline {
    Baseline {
        buyer: f.balance(&f.buyer),
        seller: f.balance(&f.seller),
        contract: f.escrow_balance(),
        cap,
    }
}

impl Baseline {
    /// Asserts zero stroops were created or lost by the terminal transition, and that every
    /// token moved exactly matches `paid_to_seller` / `returned_to_buyer`.
    fn assert_terminal(&self, f: &Fixture, pact_id: &BytesN<32>) {
        let pact = f.pact.get_pact(pact_id);
        assert!(pact.state.is_terminal());
        assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, self.cap);

        let buyer = f.balance(&f.buyer);
        let seller = f.balance(&f.seller);
        let contract = f.escrow_balance();
        let buyer_delta = buyer - self.buyer;
        let seller_delta = seller - self.seller;
        let contract_delta = contract - self.contract;
        assert_eq!(
            buyer_delta + seller_delta + contract_delta,
            0,
            "funds leaked: buyer_delta={buyer_delta}, seller_delta={seller_delta}, contract_delta={contract_delta}"
        );
        assert_eq!(seller_delta, pact.paid_to_seller);
        assert_eq!(buyer_delta, pact.returned_to_buyer);
        assert_eq!(contract, self.contract - self.cap);
        assert_eq!(
            buyer + seller + contract,
            self.buyer + self.seller + self.contract
        );
    }
}

fn assert_untouched(f: &Fixture, pact_id: &BytesN<32>, base: &Baseline) {
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.balance(&f.buyer), base.buyer);
    assert_eq!(f.balance(&f.seller), base.seller);
    assert_eq!(f.escrow_balance(), base.contract);
}

/// Random caps, verdict amounts, verdicts and silence policies always conserve funds.
#[test]
fn fuzz_conservation_across_caps_verdicts_and_silence() {
    bolero::check!()
        .with_type::<(u64, u64, bool, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(cap_raw, amount_raw, is_allow, pay_silence)| {
            let f = Fixture::new();
            let cap = pick_cap(cap_raw);
            let silence = if pay_silence {
                Silence::Pay
            } else {
                Silence::Refund
            };
            let pact_id = open_with_cap(&f, 1, cap, silence);
            let base = baseline(&f, cap);

            let allow = is_allow;
            let amount = pick_amount(amount_raw, cap, allow);
            let valid_amount = if allow {
                amount > 0 && amount <= cap
            } else {
                amount == 0
            };
            let verdict = if allow { Verdict::Allow } else { Verdict::Deny };
            let attestation = f.attestation(&pact_id, verdict, amount);
            let signature = f.sign(&attestation);
            let result = f
                .pact
                .try_record_verdict(&pact_id, &attestation, &signature);

            if valid_amount {
                assert_eq!(result, Ok(Ok(())));
                if allow {
                    let actual = 1 + (amount_raw % amount as u64) as i128;
                    f.pact.settle(&pact_id, &actual);
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Settled);
                    assert_eq!(pact.paid_to_seller, actual);
                    assert_eq!(pact.returned_to_buyer, cap - actual);
                } else {
                    assert_eq!(
                        f.pact.try_settle(&pact_id, &cap),
                        Err(Ok(Error::InvalidState))
                    );
                    f.pact.release(&pact_id);
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Released);
                    assert_eq!(pact.paid_to_seller, 0);
                    assert_eq!(pact.returned_to_buyer, cap);
                }
            } else {
                assert_eq!(result, Err(Ok(Error::InvalidAmount)));
                assert_untouched(&f, &pact_id, &base);

                // The invalid verdict leaves the pact Funded; end it through the silence policy.
                let pact = f.pact.get_pact(&pact_id);
                f.advance_to(pact.verdict_deadline + 1);
                if silence == Silence::Pay {
                    assert_eq!(
                        f.pact.try_settle(&pact_id, &(cap + 1)),
                        Err(Ok(Error::InvalidAmount))
                    );
                    assert_eq!(f.balance(&f.buyer), base.buyer);
                    assert_eq!(f.balance(&f.seller), base.seller);
                    assert_eq!(f.escrow_balance(), base.contract);
                    f.pact.settle(&pact_id, &cap);
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Settled);
                    assert_eq!(pact.paid_to_seller, cap);
                    assert_eq!(pact.returned_to_buyer, 0);
                } else {
                    f.pact.release(&pact_id);
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Released);
                    assert_eq!(pact.paid_to_seller, 0);
                    assert_eq!(pact.returned_to_buyer, cap);
                }
            }

            base.assert_terminal(&f, &pact_id);
        });
}

/// Invalid verdict and settlement amounts fail closed with `InvalidAmount` and move no funds.
#[test]
fn fuzz_conservation_invalid_amounts_fail_closed() {
    bolero::check!()
        .with_type::<(u64, u64, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(cap_raw, amount_raw, mode)| {
            let f = Fixture::new();
            let cap = pick_cap(cap_raw);
            let pact_id = open_with_cap(&f, 1, cap, Silence::Refund);
            let base = baseline(&f, cap);
            let extra = (amount_raw % 1_000) as i128;

            match mode % 5 {
                0 => {
                    let attestation = f.attestation(&pact_id, Verdict::Allow, 0);
                    let signature = f.sign(&attestation);
                    assert_eq!(
                        f.pact
                            .try_record_verdict(&pact_id, &attestation, &signature),
                        Err(Ok(Error::InvalidAmount))
                    );
                }
                1 => {
                    let attestation = f.attestation(&pact_id, Verdict::Allow, cap + 1 + extra);
                    let signature = f.sign(&attestation);
                    assert_eq!(
                        f.pact
                            .try_record_verdict(&pact_id, &attestation, &signature),
                        Err(Ok(Error::InvalidAmount))
                    );
                }
                2 => {
                    let attestation = f.attestation(&pact_id, Verdict::Allow, -(1 + extra));
                    let signature = f.sign(&attestation);
                    assert_eq!(
                        f.pact
                            .try_record_verdict(&pact_id, &attestation, &signature),
                        Err(Ok(Error::InvalidAmount))
                    );
                }
                3 => {
                    let attestation = f.attestation(&pact_id, Verdict::Deny, 1 + extra % cap);
                    let signature = f.sign(&attestation);
                    assert_eq!(
                        f.pact
                            .try_record_verdict(&pact_id, &attestation, &signature),
                        Err(Ok(Error::InvalidAmount))
                    );
                }
                _ => {
                    f.verdict(&pact_id, Verdict::Allow, cap);
                    for bad in [0i128, -(1 + extra), cap + 1 + extra] {
                        assert_eq!(
                            f.pact.try_settle(&pact_id, &bad),
                            Err(Ok(Error::InvalidAmount))
                        );
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
                        assert_eq!(f.balance(&f.buyer), base.buyer);
                        assert_eq!(f.balance(&f.seller), base.seller);
                        assert_eq!(f.escrow_balance(), base.contract);
                    }
                    f.pact.settle(&pact_id, &cap);
                    base.assert_terminal(&f, &pact_id);
                    return;
                }
            }

            assert_untouched(&f, &pact_id, &base);
        });
}

/// Deterministic edges: `cap = 1` with amounts `0` and `1`, and `cap = 1_000_000_000_000_000`.
#[test]
fn fuzz_conservation_edge_cases_small_and_large_caps() {
    for cap in [1i128, LARGE_CAP] {
        // Allow + settle full cap.
        let f = Fixture::new();
        let pact_id = open_with_cap(&f, 1, cap, Silence::Refund);
        let base = baseline(&f, cap);
        f.verdict(&pact_id, Verdict::Allow, cap);
        f.pact.settle(&pact_id, &cap);
        base.assert_terminal(&f, &pact_id);
        assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, cap);
        assert_eq!(f.pact.get_pact(&pact_id).returned_to_buyer, 0);

        // Allow + settle one stroop (partial when cap > 1, full when cap = 1).
        let f = Fixture::new();
        let pact_id = open_with_cap(&f, 1, cap, Silence::Refund);
        let base = baseline(&f, cap);
        f.verdict(&pact_id, Verdict::Allow, 1);
        f.pact.settle(&pact_id, &1);
        base.assert_terminal(&f, &pact_id);
        assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, 1);
        assert_eq!(f.pact.get_pact(&pact_id).returned_to_buyer, cap - 1);

        // Deny (amount 0) + release.
        let f = Fixture::new();
        let pact_id = open_with_cap(&f, 1, cap, Silence::Refund);
        let base = baseline(&f, cap);
        f.verdict(&pact_id, Verdict::Deny, 0);
        f.pact.release(&pact_id);
        base.assert_terminal(&f, &pact_id);
        assert_eq!(f.pact.get_pact(&pact_id).returned_to_buyer, cap);

        // Silence::Pay after the verdict deadline settles the full cap.
        let f = Fixture::new();
        let pact_id = open_with_cap(&f, 1, cap, Silence::Pay);
        let base = baseline(&f, cap);
        let pact = f.pact.get_pact(&pact_id);
        f.advance_to(pact.verdict_deadline + 1);
        f.pact.settle(&pact_id, &cap);
        base.assert_terminal(&f, &pact_id);
        assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, cap);
    }
}
