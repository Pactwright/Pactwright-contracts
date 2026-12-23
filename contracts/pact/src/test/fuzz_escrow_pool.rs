//! Bolero property tests for the multi-pact escrow pool balance invariant (#191).
//!
//! When multiple buyers and sellers share a single `pact` contract instance,
//! `token.balance(pact_contract)` must always equal the exact sum of `cap` over
//! all non-terminal pacts after every operation (including failed calls), and
//! must return strictly to `0` once every pact reaches a terminal state.

use std::vec::Vec;

use ed25519_dalek::Signer;
use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address, BytesN};

use super::*;
use crate::{Error, MeterTerms, Metering, OpenParams, PactState, Silence, Verdict};

const ITERATIONS: usize = 40;
const EPOCH_LEN: u32 = 1_000;
const VERDICT_OFFSET: u32 = 200;
const SETTLE_OFFSET: u32 = 600;
const BUYER_COUNT: usize = 3;
const SELLER_COUNT: usize = 3;

#[derive(Clone, Copy, Debug)]
enum Outcome {
    AllowSettle,
    DenyRelease,
    AllowExpireRelease,
    SilenceRefundRelease,
    SilencePaySettle,
    MeterClose,
    MeterExpireRelease,
}

impl Outcome {
    fn from_byte(b: u8) -> Self {
        match b % 7 {
            0 => Self::AllowSettle,
            1 => Self::DenyRelease,
            2 => Self::AllowExpireRelease,
            3 => Self::SilenceRefundRelease,
            4 => Self::SilencePaySettle,
            5 => Self::MeterClose,
            _ => Self::MeterExpireRelease,
        }
    }

    fn is_metered(self) -> bool {
        matches!(self, Self::MeterClose | Self::MeterExpireRelease)
    }

    fn silence(self) -> Silence {
        match self {
            Self::SilencePaySettle => Silence::Pay,
            _ => Silence::Refund,
        }
    }
}

struct TrackedPact {
    id: BytesN<32>,
    params: OpenParams,
    cap: i128,
    unit_price: i128,
    outcome: Outcome,
    epoch_start: u32,
    amount_seed: u64,
    actual_seed: u64,
}

struct PoolHarness {
    fixture: Fixture,
    buyers: Vec<Address>,
    sellers: Vec<Address>,
    total_minted: i128,
}

impl PoolHarness {
    fn new() -> Self {
        let fixture = Fixture::new();
        let sac = StellarAssetClient::new(&fixture.env, &fixture.token.address);

        let mut buyers = Vec::with_capacity(BUYER_COUNT);
        buyers.push(fixture.buyer.clone());
        let mut total_minted = FUNDS;
        for _ in 1..BUYER_COUNT {
            let b = Address::generate(&fixture.env);
            sac.mint(&b, &FUNDS);
            total_minted += FUNDS;
            buyers.push(b);
        }

        let mut sellers = Vec::with_capacity(SELLER_COUNT);
        sellers.push(fixture.seller.clone());
        for _ in 1..SELLER_COUNT {
            sellers.push(Address::generate(&fixture.env));
        }

        Self {
            fixture,
            buyers,
            sellers,
            total_minted,
        }
    }

    fn assert_pool_invariant(&self, pacts: &[TrackedPact]) {
        let mut expected_pool = 0i128;
        for p in pacts {
            let on_chain = self.fixture.pact.get_pact(&p.id);
            if !on_chain.state.is_terminal() {
                expected_pool += on_chain.cap;
            }
        }
        let escrow = self.fixture.token.balance(&self.fixture.pact.address);
        assert_eq!(
            escrow, expected_pool,
            "contract token balance must equal exact sum of non-terminal pact caps"
        );

        let buyer_sum: i128 = self.buyers.iter().map(|b| self.fixture.balance(b)).sum();
        let seller_sum: i128 = self.sellers.iter().map(|s| self.fixture.balance(s)).sum();
        assert_eq!(
            buyer_sum + seller_sum + escrow,
            self.total_minted,
            "total token supply across buyers, sellers, and escrow must be conserved"
        );
    }

    fn make_params(
        &self,
        parties: (usize, usize),
        nonce: u64,
        cap: i128,
        outcome: Outcome,
        unit_price: i128,
        epoch_start: u32,
    ) -> OpenParams {
        let (buyer_idx, seller_idx) = parties;
        let meter = if outcome.is_metered() {
            Metering::Units(MeterTerms {
                unit_price,
                meter_key: public_key(&self.fixture.env, &signing_key(9)),
            })
        } else {
            Metering::None
        };
        OpenParams {
            buyer: self.buyers[buyer_idx % self.buyers.len()].clone(),
            seller: self.sellers[seller_idx % self.sellers.len()].clone(),
            cap,
            nonce,
            condition_hash: self.fixture.condition_hash(1),
            meter,
            silence: outcome.silence(),
            verdict_deadline: epoch_start + VERDICT_OFFSET,
            settle_deadline: epoch_start + SETTLE_OFFSET,
        }
    }
}

fn shuffled_indices(count: usize, seed_bytes: &[u8; 8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..count).collect();
    for i in (1..count).rev() {
        let j = (seed_bytes[i % seed_bytes.len()] as usize) % (i + 1);
        order.swap(i, j);
    }
    order
}

fn inject_pre_settlement_failures(
    h: &PoolHarness,
    pacts: &[TrackedPact],
    idx: usize,
    other_active_idx: Option<usize>,
) {
    let f = &h.fixture;
    let p = &pacts[idx];
    let balance_before = f.token.balance(&f.pact.address);

    // 1. Duplicate open with identical params must fail closed.
    assert_eq!(f.pact.try_open(&p.params), Err(Ok(Error::AlreadyExists)));
    assert_eq!(f.token.balance(&f.pact.address), balance_before);
    h.assert_pool_invariant(pacts);

    // 2. Premature release while Funded and before deadlines must fail closed.
    assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
    assert_eq!(f.token.balance(&f.pact.address), balance_before);
    h.assert_pool_invariant(pacts);

    // 3. Invalid verdict (corrupted signature) must fail closed.
    let att = f.attestation(&p.id, Verdict::Allow, p.cap);
    let mut bad_sig = f.sign(&att).to_array();
    bad_sig[0] ^= 0x01;
    let bad_sig = BytesN::from_array(&f.env, &bad_sig);
    assert!(f.pact.try_record_verdict(&p.id, &att, &bad_sig).is_err());
    assert_eq!(f.token.balance(&f.pact.address), balance_before);
    h.assert_pool_invariant(pacts);

    // 4. Over-cap verdict (or verdict on metered pact) must fail closed.
    let over_att = f.attestation(&p.id, Verdict::Allow, p.cap + 1);
    let over_sig = f.sign(&over_att);
    let expected_err = if p.outcome.is_metered() {
        Error::IsMetered
    } else {
        Error::InvalidAmount
    };
    assert_eq!(
        f.pact.try_record_verdict(&p.id, &over_att, &over_sig),
        Err(Ok(expected_err))
    );
    assert_eq!(f.token.balance(&f.pact.address), balance_before);
    h.assert_pool_invariant(pacts);

    // 5. Cross-pact attestation replay against another active pact must fail closed.
    if let Some(other_idx) = other_active_idx {
        let other = &pacts[other_idx];
        let other_att = f.attestation(&other.id, Verdict::Allow, other.cap);
        let other_sig = f.sign(&other_att);
        assert!(f
            .pact
            .try_record_verdict(&p.id, &other_att, &other_sig)
            .is_err());
        assert_eq!(f.token.balance(&f.pact.address), balance_before);
        h.assert_pool_invariant(pacts);
    }

    // 6. Premature settle while Funded before verdict_deadline must fail closed.
    let settle_err = if p.outcome.is_metered() {
        Error::IsMetered
    } else {
        Error::InvalidState
    };
    assert_eq!(f.pact.try_settle(&p.id, &p.cap), Err(Ok(settle_err)));
    assert_eq!(f.token.balance(&f.pact.address), balance_before);
    h.assert_pool_invariant(pacts);
}

fn execute_pact_outcome(h: &PoolHarness, pacts: &[TrackedPact], idx: usize) {
    let f = &h.fixture;
    let p = &pacts[idx];

    match p.outcome {
        Outcome::AllowSettle => {
            f.advance_to(p.epoch_start + 50);
            let allowed = 1 + (p.amount_seed % p.cap as u64) as i128;
            f.verdict(&p.id, Verdict::Allow, allowed);
            h.assert_pool_invariant(pacts);

            // Failed calls while Allowed: premature release + over-allowed settle.
            let bal = f.token.balance(&f.pact.address);
            assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
            assert_eq!(
                f.pact.try_settle(&p.id, &(allowed + 1)),
                Err(Ok(Error::InvalidAmount))
            );
            assert_eq!(f.token.balance(&f.pact.address), bal);
            h.assert_pool_invariant(pacts);

            let actual = 1 + (p.actual_seed % allowed as u64) as i128;
            f.pact.settle(&p.id, &actual);
            h.assert_pool_invariant(pacts);
        }
        Outcome::DenyRelease => {
            f.advance_to(p.epoch_start + 50);
            f.verdict(&p.id, Verdict::Deny, 0);
            h.assert_pool_invariant(pacts);

            // Settle on Denied pact must fail closed without changing balance.
            let bal = f.token.balance(&f.pact.address);
            assert_eq!(f.pact.try_settle(&p.id, &1), Err(Ok(Error::InvalidState)));
            assert_eq!(f.token.balance(&f.pact.address), bal);
            h.assert_pool_invariant(pacts);

            f.pact.release(&p.id);
            h.assert_pool_invariant(pacts);
        }
        Outcome::AllowExpireRelease => {
            f.advance_to(p.epoch_start + 50);
            let allowed = 1 + (p.amount_seed % p.cap as u64) as i128;
            f.verdict(&p.id, Verdict::Allow, allowed);
            h.assert_pool_invariant(pacts);

            // Exact settle_deadline is still not releasable.
            f.advance_to(p.epoch_start + SETTLE_OFFSET);
            assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
            h.assert_pool_invariant(pacts);

            // Past settle_deadline: settle fails closed, release succeeds.
            f.advance_to(p.epoch_start + SETTLE_OFFSET + 1);
            assert_eq!(
                f.pact.try_settle(&p.id, &allowed),
                Err(Ok(Error::SettleWindowClosed))
            );
            h.assert_pool_invariant(pacts);

            f.pact.release(&p.id);
            h.assert_pool_invariant(pacts);
        }
        Outcome::SilenceRefundRelease => {
            // Exact verdict_deadline is still not releasable.
            f.advance_to(p.epoch_start + VERDICT_OFFSET);
            assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
            h.assert_pool_invariant(pacts);

            // Past verdict_deadline: release by silence succeeds.
            f.advance_to(p.epoch_start + VERDICT_OFFSET + 1);
            f.pact.release(&p.id);
            h.assert_pool_invariant(pacts);
        }
        Outcome::SilencePaySettle => {
            // Exact verdict_deadline is still too early for silence-pay settle.
            f.advance_to(p.epoch_start + VERDICT_OFFSET);
            assert_eq!(
                f.pact.try_settle(&p.id, &p.cap),
                Err(Ok(Error::InvalidState))
            );
            h.assert_pool_invariant(pacts);

            // Past verdict_deadline: release is refused under Silence::Pay; settle succeeds.
            f.advance_to(p.epoch_start + VERDICT_OFFSET + 1);
            assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
            h.assert_pool_invariant(pacts);

            let actual = 1 + (p.actual_seed % p.cap as u64) as i128;
            f.pact.settle(&p.id, &actual);
            h.assert_pool_invariant(pacts);
        }
        Outcome::MeterClose => {
            f.advance_to(p.epoch_start + 50);
            let max_units = (p.cap / p.unit_price) as u32;
            let units = if max_units == 0 {
                0
            } else {
                (p.amount_seed % (u64::from(max_units) + 1)) as u32
            };

            // Over-cap units and corrupted signature must fail closed.
            let over_units = max_units.saturating_add(1);
            let over_sig = f.sign_usage(&p.id, over_units);
            if i128::from(over_units) * p.unit_price > p.cap {
                assert_eq!(
                    f.pact.try_close_meter(&p.id, &over_units, &over_sig),
                    Err(Ok(Error::InvalidAmount))
                );
                h.assert_pool_invariant(pacts);
            }

            let sig = f.sign_usage(&p.id, units);
            let mut bad_sig = sig.to_array();
            bad_sig[0] ^= 0x80;
            assert!(f
                .pact
                .try_close_meter(&p.id, &units, &BytesN::from_array(&f.env, &bad_sig))
                .is_err());
            h.assert_pool_invariant(pacts);

            f.pact.close_meter(&p.id, &units, &sig);
            h.assert_pool_invariant(pacts);
        }
        Outcome::MeterExpireRelease => {
            f.advance_to(p.epoch_start + SETTLE_OFFSET);
            assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::NotReleasable)));
            h.assert_pool_invariant(pacts);

            f.advance_to(p.epoch_start + SETTLE_OFFSET + 1);
            let sig = f.sign_usage(&p.id, 0);
            assert_eq!(
                f.pact.try_close_meter(&p.id, &0, &sig),
                Err(Ok(Error::SettleWindowClosed))
            );
            h.assert_pool_invariant(pacts);

            f.pact.release(&p.id);
            h.assert_pool_invariant(pacts);
        }
    }

    // Post-terminal replay checks: neither settle nor release may succeed or alter escrow.
    let bal = f.token.balance(&f.pact.address);
    assert!(f.pact.try_settle(&p.id, &1).is_err());
    assert_eq!(f.pact.try_release(&p.id), Err(Ok(Error::InvalidState)));
    assert_eq!(f.token.balance(&f.pact.address), bal);
    h.assert_pool_invariant(pacts);
}

/// Property test: 2..=8 concurrent pacts across multiple buyers and sellers with random caps,
/// outcomes, settlement orders, and injected failed calls. Asserts
/// `token.balance(pact_contract) == sum(active_pact.cap)` after every single operation and
/// strictly `0` once all pacts are terminal.
#[test]
fn fuzz_escrow_pool_concurrent_pacts_balance_invariant() {
    bolero::check!()
        .with_type::<(
            u8,
            [u8; 8],
            [u64; 8],
            [u8; 8],
            [u8; 8],
            [u8; 8],
            [u64; 8],
            [u64; 8],
        )>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(
                count_raw,
                order_seed,
                cap_raws,
                outcome_raws,
                buyer_raws,
                seller_raws,
                amount_raws,
                actual_raws,
            )| {
                let h = PoolHarness::new();
                let count = 2 + (count_raw % 7) as usize; // 2..=8 concurrent pacts
                let order = shuffled_indices(count, &order_seed);

                // Map each pact index to its random settlement slot so disjoint epochs let
                // settlements execute in the shuffled order without accidentally expiring later
                // pacts' deadlines.
                let mut slot_for_pact = std::vec![0usize; count];
                for (slot, &pact_idx) in order.iter().enumerate() {
                    slot_for_pact[pact_idx] = slot;
                }

                let mut pacts = Vec::with_capacity(count);
                h.assert_pool_invariant(&pacts);

                for i in 0..count {
                    let cap = 1 + (cap_raws[i] % (5 * CAP as u64)) as i128;
                    let outcome = Outcome::from_byte(outcome_raws[i]);
                    let unit_price = 1 + (amount_raws[i] % (cap.min(10_000) as u64)) as i128;
                    let epoch_start = START_LEDGER + 10 + (slot_for_pact[i] as u32) * EPOCH_LEN;
                    let params = h.make_params(
                        (buyer_raws[i] as usize, seller_raws[i] as usize),
                        (i as u64) + 1,
                        cap,
                        outcome,
                        unit_price,
                        epoch_start,
                    );
                    let id = h.fixture.pact.open(&params);
                    pacts.push(TrackedPact {
                        id,
                        params,
                        cap,
                        unit_price,
                        outcome,
                        epoch_start,
                        amount_seed: amount_raws[i],
                        actual_seed: actual_raws[i],
                    });
                    h.assert_pool_invariant(&pacts);
                }

                for (pos, &pact_idx) in order.iter().enumerate() {
                    let other_active = order.get(pos + 1).copied();
                    inject_pre_settlement_failures(&h, &pacts, pact_idx, other_active);
                    execute_pact_outcome(&h, &pacts, pact_idx);
                }

                for p in &pacts {
                    let final_pact = h.fixture.pact.get_pact(&p.id);
                    assert!(final_pact.state.is_terminal());
                    assert_eq!(
                        final_pact.paid_to_seller + final_pact.returned_to_buyer,
                        p.cap
                    );
                }
                assert_eq!(
                    h.fixture.token.balance(&h.fixture.pact.address),
                    0,
                    "escrow balance must return strictly to 0 once all pacts are terminal"
                );
                h.assert_pool_invariant(&pacts);
            },
        );
}

/// Property test: interleaved opens and settlements across 2..=8 pacts (opening new pacts while
/// earlier ones have already settled or released, then draining all remaining pacts to 0).
#[test]
fn fuzz_escrow_pool_interleaved_opens_and_settlements() {
    bolero::check!()
        .with_type::<(u8, [u64; 8], [u8; 8], [u8; 8], [u8; 8], [u64; 8])>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(count_raw, cap_raws, outcome_raws, buyer_raws, seller_raws, amount_raws)| {
                let h = PoolHarness::new();
                let count = 2 + (count_raw % 7) as usize; // 2..=8
                let first_wave = count / 2;

                let mut pacts = Vec::with_capacity(count);
                let mut next_epoch = START_LEDGER + 10;

                // Wave 1: open first half of pacts.
                for i in 0..first_wave {
                    let cap = 1 + (cap_raws[i] % (5 * CAP as u64)) as i128;
                    let outcome = Outcome::from_byte(outcome_raws[i]);
                    let unit_price = 1 + (amount_raws[i] % (cap.min(10_000) as u64)) as i128;
                    let params = h.make_params(
                        (buyer_raws[i] as usize, seller_raws[i] as usize),
                        (i as u64) + 100,
                        cap,
                        outcome,
                        unit_price,
                        next_epoch,
                    );
                    let id = h.fixture.pact.open(&params);
                    pacts.push(TrackedPact {
                        id,
                        params,
                        cap,
                        unit_price,
                        outcome,
                        epoch_start: next_epoch,
                        amount_seed: amount_raws[i],
                        actual_seed: cap_raws[i],
                    });
                    next_epoch += EPOCH_LEN;
                    h.assert_pool_invariant(&pacts);
                }

                // Settle/release pact 0 while the rest of wave 1 remains open.
                inject_pre_settlement_failures(&h, &pacts, 0, (first_wave > 1).then_some(1));
                execute_pact_outcome(&h, &pacts, 0);

                // Wave 2: open remaining pacts after ledger has already advanced.
                for i in first_wave..count {
                    let cap = 1 + (cap_raws[i] % (5 * CAP as u64)) as i128;
                    let outcome = Outcome::from_byte(outcome_raws[i]);
                    let unit_price = 1 + (amount_raws[i] % (cap.min(10_000) as u64)) as i128;
                    let epoch_start = next_epoch.max(h.fixture.now() + 10);
                    let params = h.make_params(
                        (buyer_raws[i] as usize, seller_raws[i] as usize),
                        (i as u64) + 100,
                        cap,
                        outcome,
                        unit_price,
                        epoch_start,
                    );
                    let id = h.fixture.pact.open(&params);
                    pacts.push(TrackedPact {
                        id,
                        params,
                        cap,
                        unit_price,
                        outcome,
                        epoch_start,
                        amount_seed: amount_raws[i],
                        actual_seed: cap_raws[i],
                    });
                    next_epoch = epoch_start + EPOCH_LEN;
                    h.assert_pool_invariant(&pacts);
                }

                // Finalize all remaining active pacts.
                for i in 1..count {
                    let other_active = (i + 1 < count).then_some(i + 1);
                    inject_pre_settlement_failures(&h, &pacts, i, other_active);
                    execute_pact_outcome(&h, &pacts, i);
                }

                assert_eq!(h.fixture.token.balance(&h.fixture.pact.address), 0);
                h.assert_pool_invariant(&pacts);
            },
        );
}

/// Negative / failure-mode test: invalid opens, verdicts, settlements, releases, and metered
/// vouchers across a live multi-pact pool all fail closed without mutating the contract token
/// balance or any active pact's state.
#[test]
fn fuzz_escrow_pool_negative_inputs_fail_closed_and_preserve_balance() {
    bolero::check!()
        .with_type::<(u8, [u64; 8], i64, u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(count_raw, cap_raws, wild_amount, wild_units)| {
            let h = PoolHarness::new();
            let f = &h.fixture;
            let count = 2 + (count_raw % 7) as usize;
            let mut pacts = Vec::with_capacity(count);

            for (i, &cap_raw) in cap_raws.iter().enumerate().take(count) {
                let cap = 1 + (cap_raw % (5 * CAP as u64)) as i128;
                let outcome = if i % 2 == 0 {
                    Outcome::AllowSettle
                } else {
                    Outcome::MeterClose
                };
                let epoch_start = START_LEDGER + 10 + (i as u32) * EPOCH_LEN;
                let params =
                    h.make_params((i, i), (i as u64) + 1, cap, outcome, 1_000, epoch_start);
                let id = f.pact.open(&params);
                pacts.push(TrackedPact {
                    id,
                    params,
                    cap,
                    unit_price: 1_000,
                    outcome,
                    epoch_start,
                    amount_seed: cap_raw,
                    actual_seed: cap_raw,
                });
            }

            let expected_pool: i128 = pacts.iter().map(|p| p.cap).sum();
            assert_eq!(f.token.balance(&f.pact.address), expected_pool);
            h.assert_pool_invariant(&pacts);

            // Invalid open: zero cap, negative cap, self-dealing, inverted deadlines.
            let mut bad_open = pacts[0].params.clone();
            bad_open.nonce = 999_001;
            bad_open.cap = 0;
            assert_eq!(f.pact.try_open(&bad_open), Err(Ok(Error::InvalidAmount)));

            bad_open.nonce = 999_002;
            bad_open.cap = -1;
            assert_eq!(f.pact.try_open(&bad_open), Err(Ok(Error::InvalidAmount)));

            bad_open.nonce = 999_003;
            bad_open.cap = CAP;
            bad_open.seller = bad_open.buyer.clone();
            assert_eq!(f.pact.try_open(&bad_open), Err(Ok(Error::SelfDealing)));

            bad_open.nonce = 999_004;
            bad_open.seller = h.sellers[0].clone();
            bad_open.verdict_deadline = START_LEDGER;
            assert_eq!(f.pact.try_open(&bad_open), Err(Ok(Error::BadDeadlines)));

            assert_eq!(f.token.balance(&f.pact.address), expected_pool);
            h.assert_pool_invariant(&pacts);

            // Verdict-gated pact (index 0): invalid verdict amount, foreign verifier, premature
            // settle/release, and close_meter on non-metered pact all fail closed.
            let verdict_pact = &pacts[0];
            let foreign_key = signing_key(42);
            let foreign_att = f.attestation(&verdict_pact.id, Verdict::Allow, verdict_pact.cap);
            let foreign_sig = f.sign_with(&foreign_key, &foreign_att);
            assert!(f
                .pact
                .try_record_verdict(&verdict_pact.id, &foreign_att, &foreign_sig)
                .is_err());

            let bad_amount = if wild_amount <= 0 {
                i128::from(wild_amount)
            } else {
                verdict_pact.cap + 1 + (wild_amount as i128 % 1_000_000)
            };
            let bad_amt_att = f.attestation(&verdict_pact.id, Verdict::Allow, bad_amount);
            let bad_amt_sig = f.sign(&bad_amt_att);
            assert_eq!(
                f.pact
                    .try_record_verdict(&verdict_pact.id, &bad_amt_att, &bad_amt_sig),
                Err(Ok(Error::InvalidAmount))
            );

            let zero_sig = BytesN::from_array(&f.env, &[0u8; 64]);
            assert_eq!(
                f.pact.try_close_meter(&verdict_pact.id, &1, &zero_sig),
                Err(Ok(Error::NotMetered))
            );
            assert_eq!(
                f.pact.try_settle(&verdict_pact.id, &1),
                Err(Ok(Error::InvalidState))
            );
            assert_eq!(
                f.pact.try_release(&verdict_pact.id),
                Err(Ok(Error::NotReleasable))
            );

            // Metered pact (index 1): verdict, settle, foreign meter key, and premature release
            // all fail closed.
            let metered_pact = &pacts[1];
            let m_att = f.attestation(&metered_pact.id, Verdict::Allow, metered_pact.cap);
            let m_sig = f.sign(&m_att);
            assert_eq!(
                f.pact.try_record_verdict(&metered_pact.id, &m_att, &m_sig),
                Err(Ok(Error::IsMetered))
            );
            assert_eq!(
                f.pact.try_settle(&metered_pact.id, &1),
                Err(Ok(Error::IsMetered))
            );
            assert_eq!(
                f.pact.try_release(&metered_pact.id),
                Err(Ok(Error::NotReleasable))
            );

            let foreign_voucher = crate::UsageVoucher {
                pact_id: metered_pact.id.clone(),
                units: wild_units,
            };
            let foreign_digest = hashing::usage_message(&f.env, &foreign_voucher).to_array();
            let foreign_meter_sig =
                BytesN::from_array(&f.env, &foreign_key.sign(&foreign_digest).to_bytes());
            assert!(f
                .pact
                .try_close_meter(&metered_pact.id, &wild_units, &foreign_meter_sig)
                .is_err());

            // Every pact remains Funded and pool balance is strictly unchanged.
            for p in &pacts {
                assert_eq!(f.pact.get_pact(&p.id).state, PactState::Funded);
            }
            assert_eq!(f.token.balance(&f.pact.address), expected_pool);
            h.assert_pool_invariant(&pacts);
        });
}
