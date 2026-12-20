//! Bolero property tests for two-deadline state transitions across arbitrary ledger jumps.
//!
//! The specification oracle in this module is written independently from contract internals,
//! based strictly on `docs/ARCHITECTURE_ESSENTIALS.md` §4.

use soroban_sdk::testutils::Events as _;

use super::*;
use crate::{storage::GRACE_LEDGERS, Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 200;
/// Keeps generated deadlines and ledger jumps inside the TTL of test entries.
const MAX_JUMP: u32 = 20_000;

/// Pure specification oracle for `open` deadline validation (`ARCHITECTURE_ESSENTIALS.md` §4).
fn oracle_open_deadlines(
    now: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
    max_pact_ledgers: u32,
) -> Result<(), Error> {
    if verdict_deadline <= now || settle_deadline <= verdict_deadline {
        return Err(Error::BadDeadlines);
    }
    if settle_deadline - now > max_pact_ledgers {
        return Err(Error::BadDeadlines);
    }
    Ok(())
}

/// Pure specification oracle state for a non-metered pact (`ARCHITECTURE_ESSENTIALS.md` §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct OraclePact {
    state: PactState,
    silence: Silence,
    verdict_deadline: u32,
    settle_deadline: u32,
}

impl OraclePact {
    fn new(silence: Silence, verdict_deadline: u32, settle_deadline: u32) -> Self {
        Self {
            state: PactState::Funded,
            silence,
            verdict_deadline,
            settle_deadline,
        }
    }

    /// Expected `record_verdict` outcome at `ledger`.
    fn record_verdict(&mut self, ledger: u32, verdict: Verdict) -> Result<(), Error> {
        if self.state != PactState::Funded {
            return Err(Error::InvalidState);
        }
        if ledger > self.verdict_deadline {
            return Err(Error::VerdictWindowClosed);
        }
        self.state = match verdict {
            Verdict::Allow => PactState::Allowed,
            Verdict::Deny => PactState::Denied,
        };
        Ok(())
    }

    /// Expected `settle` outcome at `ledger` (for a valid `actual` in `1..=allowed`).
    fn settle(&mut self, ledger: u32) -> Result<(), Error> {
        if ledger > self.settle_deadline {
            return Err(Error::SettleWindowClosed);
        }
        match self.state {
            PactState::Allowed => {
                self.state = PactState::Settled;
                Ok(())
            }
            PactState::Funded => {
                if matches!(self.silence, Silence::Pay) && ledger > self.verdict_deadline {
                    self.state = PactState::Settled;
                    Ok(())
                } else {
                    Err(Error::InvalidState)
                }
            }
            PactState::Denied | PactState::Settled | PactState::Released => {
                Err(Error::InvalidState)
            }
        }
    }

    /// Expected `release` outcome at `ledger`.
    fn release(&mut self, ledger: u32) -> Result<(), Error> {
        match self.state {
            PactState::Settled | PactState::Released => Err(Error::InvalidState),
            PactState::Denied => {
                self.state = PactState::Released;
                Ok(())
            }
            PactState::Funded => {
                let silence_refund_ready =
                    matches!(self.silence, Silence::Refund) && ledger > self.verdict_deadline;
                if silence_refund_ready || ledger > self.settle_deadline {
                    self.state = PactState::Released;
                    Ok(())
                } else {
                    Err(Error::NotReleasable)
                }
            }
            PactState::Allowed => {
                if ledger > self.settle_deadline {
                    self.state = PactState::Released;
                    Ok(())
                } else {
                    Err(Error::NotReleasable)
                }
            }
        }
    }
}

fn to_contract_result(
    res: Result<(), Error>,
) -> Result<Result<(), soroban_sdk::ConversionError>, Result<Error, soroban_sdk::InvokeError>> {
    match res {
        Ok(()) => Ok(Ok(())),
        Err(e) => Err(Ok(e)),
    }
}

/// Computes the next monotonic ledger within `[current, max_ledger]`, biased to hit
/// zero-delta jumps and exact deadline boundaries (`verdict_deadline` and `settle_deadline`).
fn next_ledger(
    current: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
    max_ledger: u32,
    mode: u8,
    delta_raw: u32,
) -> u32 {
    let candidate = match mode % 6 {
        // Zero-delta jump: stay at current ledger.
        0 => current,
        // Exact verdict_deadline (zero-delta if already there).
        1 => verdict_deadline,
        // One ledger past verdict_deadline.
        2 => verdict_deadline.saturating_add(1),
        // Exact settle_deadline (zero-delta if already there).
        3 => settle_deadline,
        // One ledger past settle_deadline.
        4 => settle_deadline.saturating_add(1),
        // Arbitrary forward delta.
        _ => current.saturating_add(delta_raw % (max_ledger - current + 1)),
    };
    candidate.clamp(current, max_ledger)
}

fn assert_conservation(f: &Fixture, pact_id: &BytesN<32>, expected_state: PactState) {
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, expected_state);
    assert_eq!(
        pact.paid_to_seller + pact.returned_to_buyer + f.escrow_balance(),
        CAP
    );
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );
}

/// Arbitrary valid and invalid `(verdict_deadline, settle_deadline)` pairs match the oracle
/// and fail closed on invalid pairs without moving funds or emitting events.
#[test]
fn fuzz_deadlines_open_oracle_parity() {
    bolero::check!()
        .with_type::<(u32, u32, u8, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(v_raw, s_raw, mode, silence_pay)| {
            let f = Fixture::new();
            let now = f.now();
            let mut params = f.params(1);
            params.silence = if silence_pay {
                Silence::Pay
            } else {
                Silence::Refund
            };

            let (verdict_deadline, settle_deadline) = match mode % 4 {
                // Arbitrary raw u32 values (catches 0, u32::MAX, overflow, inverted).
                0 => (v_raw, s_raw),
                // Around `now` (catches expired, equal-to-now, and tight valid pairs).
                1 => (
                    now.saturating_sub(2).saturating_add(v_raw % 10),
                    now.saturating_sub(2).saturating_add(s_raw % 20),
                ),
                // Around `MAX_PACT_LEDGERS` boundary.
                2 => (
                    now.saturating_add(1 + v_raw % 500),
                    now.saturating_add(MAX_PACT_LEDGERS - 2)
                        .saturating_add(s_raw % 6),
                ),
                // Valid pair within MAX_JUMP.
                _ => {
                    let v = now + 1 + (v_raw % (MAX_JUMP / 2));
                    let s = v + 1 + (s_raw % (MAX_JUMP / 2));
                    (v, s)
                }
            };
            params.verdict_deadline = verdict_deadline;
            params.settle_deadline = settle_deadline;

            let expected =
                oracle_open_deadlines(now, verdict_deadline, settle_deadline, MAX_PACT_LEDGERS);
            let actual = f.pact.try_open(&params);

            match expected {
                Ok(()) => {
                    let pact_id = actual.expect("open should succeed").expect("no invoke err");
                    assert_conservation(&f, &pact_id, PactState::Funded);
                }
                Err(err) => {
                    assert_eq!(actual, Err(Ok(err)));
                    assert_eq!(f.balance(&f.buyer), FUNDS);
                    assert_eq!(f.escrow_balance(), 0);
                    assert_eq!(f.env.events().all().events().len(), 0);
                }
            }
        });
}

/// Across arbitrary monotonic ledger progressions (including zero-delta jumps and exact deadline
/// ledgers), `record_verdict`, `settle`, and `release` match the pure specification oracle.
#[test]
fn fuzz_deadlines_state_transitions_match_oracle() {
    bolero::check!()
        .with_type::<(u32, u32, bool, [(u8, u8, u32); 5])>()
        .with_iterations(ITERATIONS)
        .for_each(|&(v_delta, s_gap, silence_pay, steps)| {
            let f = Fixture::new();
            let now = f.now();
            let verdict_deadline = now + 1 + (v_delta % (MAX_JUMP / 2));
            let settle_deadline = verdict_deadline + 1 + (s_gap % (MAX_JUMP / 2));
            let silence = if silence_pay {
                Silence::Pay
            } else {
                Silence::Refund
            };

            let mut params = f.params(1);
            params.silence = silence;
            params.verdict_deadline = verdict_deadline;
            params.settle_deadline = settle_deadline;
            let pact_id = f.pact.open(&params);

            let mut oracle = OraclePact::new(silence, verdict_deadline, settle_deadline);
            let mut current_ledger = now;
            let max_ledger = (settle_deadline + GRACE_LEDGERS - 1).min(now + MAX_JUMP);

            for &(action, jump_mode, jump_delta) in &steps {
                current_ledger = next_ledger(
                    current_ledger,
                    verdict_deadline,
                    settle_deadline,
                    max_ledger,
                    jump_mode,
                    jump_delta,
                );
                f.advance_to(current_ledger);

                match action % 4 {
                    0 => {
                        let att = f.attestation(&pact_id, Verdict::Allow, CAP);
                        let sig = f.sign(&att);
                        let res = f.pact.try_record_verdict(&pact_id, &att, &sig);
                        let exp = oracle.record_verdict(current_ledger, Verdict::Allow);
                        assert_eq!(res, to_contract_result(exp), "allow at {current_ledger}");
                    }
                    1 => {
                        let att = f.attestation(&pact_id, Verdict::Deny, 0);
                        let sig = f.sign(&att);
                        let res = f.pact.try_record_verdict(&pact_id, &att, &sig);
                        let exp = oracle.record_verdict(current_ledger, Verdict::Deny);
                        assert_eq!(res, to_contract_result(exp), "deny at {current_ledger}");
                    }
                    2 => {
                        let res = f.pact.try_settle(&pact_id, &CAP);
                        let exp = oracle.settle(current_ledger);
                        assert_eq!(res, to_contract_result(exp), "settle at {current_ledger}");
                    }
                    _ => {
                        let res = f.pact.try_release(&pact_id);
                        let exp = oracle.release(current_ledger);
                        assert_eq!(res, to_contract_result(exp), "release at {current_ledger}");
                    }
                }

                assert_conservation(&f, &pact_id, oracle.state);
            }
        });
}

/// Zero-delta jumps at `action_ledger == verdict_deadline` and `action_ledger == settle_deadline`
/// never allow premature `release` or `settle`, and never reject on-time `record_verdict` or `settle`.
#[test]
fn fuzz_deadlines_zero_delta_boundary_jumps() {
    bolero::check!()
        .with_type::<(u32, u32, bool, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(v_delta, s_gap, silence_pay, allow_verdict)| {
            let f = Fixture::new();
            let now = f.now();
            let verdict_deadline = now + 1 + (v_delta % (MAX_JUMP / 2));
            let settle_deadline = verdict_deadline + 1 + (s_gap % (MAX_JUMP / 2));
            let silence = if silence_pay {
                Silence::Pay
            } else {
                Silence::Refund
            };

            let mut params = f.params(1);
            params.silence = silence;
            params.verdict_deadline = verdict_deadline;
            params.settle_deadline = settle_deadline;
            let pact_id = f.pact.open(&params);
            let mut oracle = OraclePact::new(silence, verdict_deadline, settle_deadline);

            // Jump to exact verdict_deadline, then perform a zero-delta jump (stay at verdict_deadline).
            f.advance_to(verdict_deadline);
            f.advance_to(verdict_deadline);

            // At exact verdict_deadline: release must fail, settle must fail (still Funded).
            assert_eq!(
                f.pact.try_release(&pact_id),
                to_contract_result(oracle.release(verdict_deadline))
            );
            assert_eq!(
                f.pact.try_settle(&pact_id, &CAP),
                to_contract_result(oracle.settle(verdict_deadline))
            );

            // At exact verdict_deadline: record_verdict must succeed.
            let verdict = if allow_verdict {
                Verdict::Allow
            } else {
                Verdict::Deny
            };
            let amount = if allow_verdict { CAP } else { 0 };
            let att = f.attestation(&pact_id, verdict, amount);
            let sig = f.sign(&att);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                to_contract_result(oracle.record_verdict(verdict_deadline, verdict))
            );
            assert_conservation(&f, &pact_id, oracle.state);

            // Jump to exact settle_deadline, then zero-delta jump (stay at settle_deadline).
            f.advance_to(settle_deadline);
            f.advance_to(settle_deadline);

            // At exact settle_deadline: record_verdict still fails (InvalidState),
            // release fails if Allowed (or succeeds if Denied), settle succeeds if Allowed.
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                to_contract_result(oracle.record_verdict(settle_deadline, verdict))
            );
            if allow_verdict {
                assert_eq!(
                    f.pact.try_release(&pact_id),
                    to_contract_result(oracle.release(settle_deadline))
                );
                assert_eq!(
                    f.pact.try_settle(&pact_id, &CAP),
                    to_contract_result(oracle.settle(settle_deadline))
                );
            } else {
                assert_eq!(
                    f.pact.try_settle(&pact_id, &CAP),
                    to_contract_result(oracle.settle(settle_deadline))
                );
                assert_eq!(
                    f.pact.try_release(&pact_id),
                    to_contract_result(oracle.release(settle_deadline))
                );
            }
            assert_conservation(&f, &pact_id, oracle.state);
        });
}

/// Negative / failure-mode test: invalid deadline pairs, expired windows, and premature actions
/// all fail closed without altering state or moving funds.
#[test]
fn deadlines_invalid_inputs_fail_closed() {
    let f = Fixture::new();
    let now = f.now();

    // 1. Invalid open deadline pairs fail closed with BadDeadlines.
    let bad_pairs = [
        (now, now + 10),
        (now - 1, now + 10),
        (now + 10, now + 10),
        (now + 10, now + 9),
        (now + 10, now + MAX_PACT_LEDGERS + 1),
        (now + 10, u32::MAX),
    ];
    for (i, &(v, s)) in bad_pairs.iter().enumerate() {
        let mut params = f.params(i as u64 + 1);
        params.verdict_deadline = v;
        params.settle_deadline = s;
        assert_eq!(
            oracle_open_deadlines(now, v, s, MAX_PACT_LEDGERS),
            Err(Error::BadDeadlines)
        );
        assert_eq!(f.pact.try_open(&params), Err(Ok(Error::BadDeadlines)));
        assert_eq!(f.escrow_balance(), 0);
        assert_eq!(f.balance(&f.buyer), FUNDS);
    }

    // 2. Verdict past verdict_deadline fails closed with VerdictWindowClosed.
    let pact_id = f.open(100);
    let mut oracle = OraclePact::new(Silence::Refund, now + VERDICT_LEDGERS, now + SETTLE_LEDGERS);
    f.advance_to(now + VERDICT_LEDGERS + 1);
    let att = f.attestation(&pact_id, Verdict::Allow, CAP);
    let sig = f.sign(&att);
    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &att, &sig),
        to_contract_result(oracle.record_verdict(now + VERDICT_LEDGERS + 1, Verdict::Allow))
    );
    assert_conservation(&f, &pact_id, PactState::Funded);

    // 3. Settle past settle_deadline fails closed with SettleWindowClosed.
    let f_pay = Fixture::new();
    let pay_now = f_pay.now();
    let mut params = f_pay.params(101);
    params.silence = Silence::Pay;
    let pact_pay = f_pay.pact.open(&params);
    let mut oracle_pay = OraclePact::new(
        Silence::Pay,
        pay_now + VERDICT_LEDGERS,
        pay_now + SETTLE_LEDGERS,
    );
    f_pay.advance_to(pay_now + SETTLE_LEDGERS + 1);
    assert_eq!(
        f_pay.pact.try_settle(&pact_pay, &CAP),
        to_contract_result(oracle_pay.settle(pay_now + SETTLE_LEDGERS + 1))
    );
    assert_eq!(f_pay.pact.get_pact(&pact_pay).state, PactState::Funded);
}
