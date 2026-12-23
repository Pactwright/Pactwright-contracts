//! Two-deadline property tests against an independent specification oracle (ROADMAP C-95,
//! #190).
//!
//! The oracle functions below are written only from `docs/ARCHITECTURE_ESSENTIALS.md` §4 and
//! never call contract internals. They model `open` deadline validation and the exact
//! allow/reject behaviour of `record_verdict`, `settle` and `release` for arbitrary deadline
//! pairs and ledger jumps, including zero-delta jumps at both deadlines.

use super::*;
use crate::{Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 150;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OracleState {
    Funded,
    Allowed,
    Denied,
    Settled,
    Released,
}

impl OracleState {
    fn is_terminal(self) -> bool {
        matches!(self, OracleState::Settled | OracleState::Released)
    }

    fn pact_state(self) -> PactState {
        match self {
            OracleState::Funded => PactState::Funded,
            OracleState::Allowed => PactState::Allowed,
            OracleState::Denied => PactState::Denied,
            OracleState::Settled => PactState::Settled,
            OracleState::Released => PactState::Released,
        }
    }
}

/// `ARCHITECTURE_ESSENTIALS` §4: `open` requires `now < verdict_deadline < settle_deadline <=
/// now + max_pact_ledgers`.
fn oracle_open(
    now: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
    max_pact_ledgers: u32,
) -> Result<(), Error> {
    let latest = now.saturating_add(max_pact_ledgers);
    if now >= verdict_deadline || verdict_deadline >= settle_deadline || settle_deadline > latest {
        Err(Error::BadDeadlines)
    } else {
        Ok(())
    }
}

fn oracle_record_verdict(
    state: OracleState,
    metered: bool,
    now: u32,
    verdict_deadline: u32,
    verdict: Verdict,
) -> Result<OracleState, Error> {
    if state != OracleState::Funded {
        return Err(Error::InvalidState);
    }
    if metered {
        return Err(Error::IsMetered);
    }
    if now > verdict_deadline {
        return Err(Error::VerdictWindowClosed);
    }
    Ok(match verdict {
        Verdict::Allow => OracleState::Allowed,
        Verdict::Deny => OracleState::Denied,
    })
}

fn oracle_settle(
    state: OracleState,
    metered: bool,
    silence: Silence,
    now: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
) -> Result<OracleState, Error> {
    if metered {
        return Err(Error::IsMetered);
    }
    if now > settle_deadline {
        return Err(Error::SettleWindowClosed);
    }
    match state {
        OracleState::Allowed => Ok(OracleState::Settled),
        OracleState::Funded if silence == Silence::Pay && now > verdict_deadline => {
            Ok(OracleState::Settled)
        }
        _ => Err(Error::InvalidState),
    }
}

fn oracle_release(
    state: OracleState,
    metered: bool,
    silence: Silence,
    now: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
) -> Result<OracleState, Error> {
    if state.is_terminal() {
        return Err(Error::InvalidState);
    }
    if state == OracleState::Denied {
        return Ok(OracleState::Released);
    }
    if matches!(state, OracleState::Funded | OracleState::Allowed) && now > settle_deadline {
        return Ok(OracleState::Released);
    }
    if state == OracleState::Funded
        && !metered
        && silence == Silence::Refund
        && now > verdict_deadline
    {
        return Ok(OracleState::Released);
    }
    Err(Error::NotReleasable)
}

macro_rules! check_step {
    ($expected:expr, $actual:expr, $state:ident) => {{
        match ($expected, $actual) {
            (Ok(next), Ok(Ok(_))) => $state = next,
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "oracle mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }};
}

/// Arbitrary valid and invalid `(verdict_deadline, settle_deadline)` pairs match the oracle, and
/// a rejected `open` moves no tokens and records no pact.
#[test]
fn fuzz_deadlines_open_oracle_parity() {
    bolero::check!()
        .with_type::<(u32, u32, u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(now_raw, verdict_raw, settle_raw)| {
            let f = Fixture::new();
            let opened_now = START_LEDGER + now_raw % 5_000;
            f.advance_to(opened_now);

            let mut params = f.params(1);
            if verdict_raw & 1 == 0 {
                // Fully arbitrary pair, including values in the past and far in the future.
                params.verdict_deadline = verdict_raw;
                params.settle_deadline = settle_raw;
            } else {
                let verdict_deadline = opened_now.saturating_add(1 + verdict_raw % 1_000);
                params.verdict_deadline = verdict_deadline;
                params.settle_deadline = match settle_raw % 3 {
                    0 => verdict_deadline.saturating_add(settle_raw % 2_000),
                    1 => verdict_deadline.saturating_add(MAX_PACT_LEDGERS + 1 + settle_raw % 10),
                    _ => verdict_deadline.saturating_add(1 + settle_raw % 2_000),
                };
            }

            let expected = oracle_open(
                opened_now,
                params.verdict_deadline,
                params.settle_deadline,
                MAX_PACT_LEDGERS,
            );
            let buyer_before = f.balance(&f.buyer);
            let opened = f.pact.try_open(&params);

            match (expected, opened) {
                (Ok(()), Ok(Ok(pact_id))) => {
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Funded);
                    assert_eq!(pact.opened_ledger, opened_now);
                    assert_eq!(pact.verdict_deadline, params.verdict_deadline);
                    assert_eq!(pact.settle_deadline, params.settle_deadline);
                    assert_eq!(f.balance(&f.buyer), buyer_before - CAP);
                    assert_eq!(f.escrow_balance(), CAP);
                }
                (Err(expected_err), Err(Ok(actual_err))) => {
                    assert_eq!(actual_err, expected_err);
                    assert_eq!(f.balance(&f.buyer), buyer_before);
                    assert_eq!(f.escrow_balance(), 0);
                    let pact_id = hashing::pact_id(
                        &f.env,
                        &f.pact.address,
                        &params.buyer,
                        &params.seller,
                        params.nonce,
                        &params.condition_hash,
                    );
                    assert_eq!(f.pact.try_get_pact(&pact_id), Err(Ok(Error::PactNotFound)));
                }
                (expected_outcome, actual_outcome) => panic!(
                    "open oracle mismatch: expected {:?}, got {:?}",
                    expected_outcome, actual_outcome
                ),
            }
        });
}

/// Arbitrary `(current_ledger, verdict_deadline, settle_deadline, action_ledger, flags)` tuples
/// match the oracle for `record_verdict`, `settle` and `release` in sequence.
#[test]
fn fuzz_deadlines_state_transitions_match_oracle() {
    bolero::check!()
        .with_type::<(u32, u32, u32, u32, u32, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(now_raw, verdict_gap, settle_gap, action_raw, extra_raw, flags)| {
                let f = Fixture::new();
                let opened_now = START_LEDGER + now_raw % 5_000;
                f.advance_to(opened_now);

                let metered = flags & 1 != 0;
                let silence = if flags & 2 != 0 {
                    Silence::Pay
                } else {
                    Silence::Refund
                };
                let verdict = if flags & 4 != 0 {
                    Verdict::Allow
                } else {
                    Verdict::Deny
                };
                let verdict_deadline = opened_now + 1 + verdict_gap % 500;
                let settle_deadline = verdict_deadline + 1 + settle_gap % 1_000;

                let mut params = if metered {
                    f.metered_params(1)
                } else {
                    f.params(1)
                };
                params.silence = silence;
                params.verdict_deadline = verdict_deadline;
                params.settle_deadline = settle_deadline;
                let pact_id = f.pact.open(&params);

                let mut state = OracleState::Funded;

                // Include zero-delta jumps at both deadlines and either side of each.
                let action_ledger = match action_raw % 7 {
                    0 => verdict_deadline,
                    1 => settle_deadline,
                    2 => verdict_deadline.saturating_add(1),
                    3 => settle_deadline.saturating_add(1),
                    4 => verdict_deadline.saturating_sub(1),
                    5 => settle_deadline.saturating_sub(1),
                    _ => opened_now + extra_raw % 2_500,
                }
                .max(opened_now)
                .min(settle_deadline.saturating_add(2_000));
                f.advance_to(action_ledger);

                let amount = if verdict == Verdict::Allow { CAP } else { 0 };
                let attestation = f.attestation(&pact_id, verdict, amount);
                let signature = f.sign(&attestation);
                let expected =
                    oracle_record_verdict(state, metered, action_ledger, verdict_deadline, verdict);
                check_step!(
                    expected,
                    f.pact
                        .try_record_verdict(&pact_id, &attestation, &signature),
                    state
                );
                assert_eq!(f.pact.get_pact(&pact_id).state, state.pact_state());

                let expected = oracle_settle(
                    state,
                    metered,
                    silence,
                    action_ledger,
                    verdict_deadline,
                    settle_deadline,
                );
                check_step!(expected, f.pact.try_settle(&pact_id, &CAP), state);
                let pact = f.pact.get_pact(&pact_id);
                assert_eq!(pact.state, state.pact_state());
                if pact.state.is_terminal() {
                    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, CAP);
                }

                let expected = oracle_release(
                    state,
                    metered,
                    silence,
                    action_ledger,
                    verdict_deadline,
                    settle_deadline,
                );
                check_step!(expected, f.pact.try_release(&pact_id), state);
                let pact = f.pact.get_pact(&pact_id);
                assert_eq!(pact.state, state.pact_state());
                if pact.state.is_terminal() {
                    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, CAP);
                } else {
                    assert_eq!(pact.paid_to_seller, 0);
                    assert_eq!(pact.returned_to_buyer, 0);
                }
                assert_eq!(
                    f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
                    FUNDS
                );
            },
        );
}

/// Zero-delta jumps: both deadlines are inclusive for their window and exclusive for release.
#[test]
fn deadlines_zero_delta_boundary_jumps() {
    // Verdict accepted at verdict_deadline, rejected at +1.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);

    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::VerdictWindowClosed))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

    // Funded + Silence::Refund: not releasable at verdict_deadline, releasable at +1.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    f.pact.release(&pact_id);
    assert_eq!(f.balance(&f.buyer), FUNDS);

    // Funded + Silence::Pay: settle rejected at verdict_deadline, accepted at +1.
    let f = Fixture::new();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::InvalidState))
    );
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.balance(&f.seller), CAP);

    // Allowed: settle accepted at settle_deadline, rejected at +1; release both sides.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);

    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::SettleWindowClosed))
    );
    f.pact.release(&pact_id);
    assert_eq!(f.balance(&f.buyer), FUNDS);
}

/// Negative / failure-mode tests: invalid deadline inputs fail closed and move nothing.
#[test]
fn deadlines_invalid_inputs_fail_closed() {
    let f = Fixture::new();
    let now = f.now();
    let buyer_before = f.balance(&f.buyer);

    let mut bad_verdict = f.params(1);
    bad_verdict.verdict_deadline = now;
    assert_eq!(f.pact.try_open(&bad_verdict), Err(Ok(Error::BadDeadlines)));

    let mut bad_equal = f.params(2);
    bad_equal.verdict_deadline = now + 10;
    bad_equal.settle_deadline = now + 10;
    assert_eq!(f.pact.try_open(&bad_equal), Err(Ok(Error::BadDeadlines)));

    let mut bad_reversed = f.params(3);
    bad_reversed.verdict_deadline = now + 20;
    bad_reversed.settle_deadline = now + 10;
    assert_eq!(f.pact.try_open(&bad_reversed), Err(Ok(Error::BadDeadlines)));

    let mut bad_far = f.params(4);
    bad_far.verdict_deadline = now + 100;
    bad_far.settle_deadline = now + MAX_PACT_LEDGERS + 1;
    assert_eq!(f.pact.try_open(&bad_far), Err(Ok(Error::BadDeadlines)));

    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.escrow_balance(), 0);

    // Late verdict fails closed and leaves the pact Funded. Silence::Pay keeps `release`
    // closed before the settle deadline so the rejection path below is meaningful.
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    let escrow_before = f.escrow_balance();
    let buyer_before = f.balance(&f.buyer);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::VerdictWindowClosed))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.escrow_balance(), escrow_before);

    // Early release fails closed.
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.escrow_balance(), escrow_before);

    // Late settlement fails closed and leaves the pact Allowed.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    let seller_before = f.balance(&f.seller);
    let escrow_before = f.escrow_balance();
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::SettleWindowClosed))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(f.escrow_balance(), escrow_before);
}
