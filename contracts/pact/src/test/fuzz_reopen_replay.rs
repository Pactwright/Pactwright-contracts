//! Idempotency replay fuzzer verifying `open()` rejects duplicate `pact_id` across all states
//! (ROADMAP C-57, issue #205).
//!
//! Drives random pacts to `Funded`, `Allowed`, `Denied`, `Settled`, and `Released`, then attempts
//! `open` again with the same `(buyer, seller, nonce, condition_hash)`. Asserts every duplicate
//! `open` fails and leaves balances unchanged, while incrementing `nonce` by 1 opens a fresh pact.

use super::*;
use crate::{Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TargetState {
    Funded,
    Allowed,
    Denied,
    Settled,
    Released,
}

impl TargetState {
    fn from_u8(v: u8) -> Self {
        match v % 5 {
            0 => Self::Funded,
            1 => Self::Allowed,
            2 => Self::Denied,
            3 => Self::Settled,
            _ => Self::Released,
        }
    }
}

/// Drives random pacts to each of the 5 `PactState`s, then attempts to reopen with the same
/// `(buyer, seller, nonce, condition_hash)` and verifies `AlreadyExists` + unchanged balances,
/// and verifies `nonce + 1` opens a fresh pact.
#[test]
fn fuzz_reopen_rejects_duplicate_pact_id_across_all_states() {
    bolero::check!()
        .with_type::<(u8, u64, u64, u8, u64, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(state_raw, nonce_raw, cap_raw, cond_seed, settle_raw, metered)| {
                let f = Fixture::new();
                // Keep cap <= FUNDS / 2 so incrementing nonce by 1 can always fund a second pact.
                let max_cap = (FUNDS / 2) as u64;
                let cap = 1 + (cap_raw % max_cap) as i128;
                let nonce = nonce_raw.wrapping_rem(u64::MAX - 1);
                let target = TargetState::from_u8(state_raw);

                let mut params = if metered
                    && (target == TargetState::Funded
                        || target == TargetState::Settled
                        || target == TargetState::Released)
                {
                    f.metered_params(nonce)
                } else {
                    f.params(nonce)
                };
                params.cap = cap;
                params.condition_hash = f.condition_hash(cond_seed);

                let pact_id = f.pact.open(&params);

                match target {
                    TargetState::Funded => {}
                    TargetState::Allowed => {
                        let att = VerdictAttestation {
                            pact_id: pact_id.clone(),
                            condition_hash: params.condition_hash.clone(),
                            envelope_hash: BytesN::from_array(&f.env, &[0xaa; 32]),
                            verdict: Verdict::Allow,
                            amount: cap,
                            issued_ledger: f.now(),
                        };
                        let sig = f.sign(&att);
                        f.pact.record_verdict(&pact_id, &att, &sig);
                    }
                    TargetState::Denied => {
                        let att = VerdictAttestation {
                            pact_id: pact_id.clone(),
                            condition_hash: params.condition_hash.clone(),
                            envelope_hash: BytesN::from_array(&f.env, &[0xbb; 32]),
                            verdict: Verdict::Deny,
                            amount: 0,
                            issued_ledger: f.now(),
                        };
                        let sig = f.sign(&att);
                        f.pact.record_verdict(&pact_id, &att, &sig);
                    }
                    TargetState::Settled => {
                        if let Metering::Units(terms) = &params.meter {
                            let max_units = (cap / terms.unit_price) as u32;
                            let units = if max_units == 0 {
                                0
                            } else {
                                (settle_raw as u32) % (max_units + 1)
                            };
                            let sig = f.sign_usage(&pact_id, units);
                            f.pact.close_meter(&pact_id, &units, &sig);
                        } else {
                            let att = VerdictAttestation {
                                pact_id: pact_id.clone(),
                                condition_hash: params.condition_hash.clone(),
                                envelope_hash: BytesN::from_array(&f.env, &[0xcc; 32]),
                                verdict: Verdict::Allow,
                                amount: cap,
                                issued_ledger: f.now(),
                            };
                            let sig = f.sign(&att);
                            f.pact.record_verdict(&pact_id, &att, &sig);
                            let actual = 1 + (settle_raw % cap as u64) as i128;
                            f.pact.settle(&pact_id, &actual);
                        }
                    }
                    TargetState::Released => {
                        if matches!(params.meter, Metering::Units(_)) {
                            f.advance_to(params.settle_deadline + 1);
                            f.pact.release(&pact_id);
                        } else {
                            let att = VerdictAttestation {
                                pact_id: pact_id.clone(),
                                condition_hash: params.condition_hash.clone(),
                                envelope_hash: BytesN::from_array(&f.env, &[0xdd; 32]),
                                verdict: Verdict::Deny,
                                amount: 0,
                                issued_ledger: f.now(),
                            };
                            let sig = f.sign(&att);
                            f.pact.record_verdict(&pact_id, &att, &sig);
                            f.pact.release(&pact_id);
                        }
                    }
                }

                let buyer_before = f.balance(&f.buyer);
                let seller_before = f.balance(&f.seller);
                let escrow_before = f.escrow_balance();
                let pact_before = f.pact.get_pact(&pact_id);

                // Reopen with fresh valid deadlines and the exact same (buyer, seller, nonce, condition_hash).
                let mut replay = params.clone();
                replay.verdict_deadline = f.now() + VERDICT_LEDGERS;
                replay.settle_deadline = f.now() + SETTLE_LEDGERS;
                replay.silence = Silence::Pay;

                assert_eq!(
                    f.pact.try_open(&replay),
                    Err(Ok(Error::AlreadyExists)),
                    "reopen must fail with AlreadyExists in state {target:?}"
                );
                assert_eq!(f.balance(&f.buyer), buyer_before);
                assert_eq!(f.balance(&f.seller), seller_before);
                assert_eq!(f.escrow_balance(), escrow_before);
                assert_eq!(f.pact.get_pact(&pact_id), pact_before);

                // Incrementing nonce by 1 allows opening a fresh pact.
                let mut fresh = replay;
                fresh.nonce = nonce + 1;
                let fresh_id = f.pact.open(&fresh);
                assert_ne!(fresh_id, pact_id);
                assert_eq!(f.pact.get_pact(&fresh_id).state, PactState::Funded);
                assert_eq!(f.balance(&f.buyer), buyer_before - cap);
                assert_eq!(f.escrow_balance(), escrow_before + cap);
            },
        );
}

#[test]
fn reopen_after_settle_deadline_has_passed_fails_closed() {
    let f = Fixture::new();
    let params = f.params(42);
    let pact_id = f.pact.open(&params);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);

    f.advance_to(params.settle_deadline + 10);
    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let escrow_before = f.escrow_balance();

    // Even with updated valid deadlines, the same (buyer, seller, nonce, condition_hash) is rejected.
    let mut fresh_deadlines = params.clone();
    fresh_deadlines.verdict_deadline = f.now() + VERDICT_LEDGERS;
    fresh_deadlines.settle_deadline = f.now() + SETTLE_LEDGERS;
    assert_eq!(
        f.pact.try_open(&fresh_deadlines),
        Err(Ok(Error::AlreadyExists))
    );

    // Replaying the original expired params also fails closed.
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::BadDeadlines)));

    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(f.escrow_balance(), escrow_before);

    // Changing nonce by 1 opens a fresh pact cleanly.
    fresh_deadlines.nonce += 1;
    let next_id = f.pact.open(&fresh_deadlines);
    assert_ne!(next_id, pact_id);
    assert_eq!(f.pact.get_pact(&next_id).state, PactState::Funded);
}
