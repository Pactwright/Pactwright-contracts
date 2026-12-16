//! `open` deadline validation matrix (ARCHITECTURE.md §4.3, ADR-011, #136).
//!
//! `open` must reject an unusable deadline pair before the escrow transfer, so a rejected call
//! moves no tokens and emits no events. The upper bound is `config.max_pact_ledgers`, which the
//! fixture sets to 100_000; `GRACE_LEDGERS` on top of it stays well under the host's TTL ceiling
//! (measured 6_311_999 in the test env), so the exact boundary is accepted, not refused.

use soroban_sdk::testutils::Events as _;

use super::*;
use crate::{Error, PactState};

/// Asserts the params are refused and that nothing was funded or recorded.
fn assert_refused(f: &Fixture, params: &OpenParams) {
    let buyer = f.balance(&f.buyer);
    assert_eq!(f.pact.try_open(params), Err(Ok(Error::BadDeadlines)));
    assert_eq!(f.balance(&f.buyer), buyer);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(f.env.events().all().events().len(), 0);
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

#[test]
fn open_rejects_a_verdict_deadline_at_or_before_the_current_ledger() {
    let f = Fixture::new();
    let now = f.now();

    let mut at = f.params(1);
    at.verdict_deadline = now;
    assert_refused(&f, &at);

    let mut before = f.params(2);
    before.verdict_deadline = now - 1;
    assert_refused(&f, &before);
    assert_eq!(f.balance(&f.buyer), FUNDS);
}

/// The deadline can also fall behind the clock between building and submitting the params.
#[test]
fn open_rejects_a_verdict_deadline_the_clock_already_passed() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.verdict_deadline = f.now() + 10;
    f.advance_to(f.now() + 20);
    assert_refused(&f, &params);
}

#[test]
fn open_rejects_a_settle_deadline_at_or_before_the_verdict_deadline() {
    let f = Fixture::new();
    let now = f.now();

    let mut before = f.params(1);
    before.verdict_deadline = now + 500;
    before.settle_deadline = now + 499;
    assert_refused(&f, &before);

    let mut equal = f.params(2);
    equal.verdict_deadline = now + 500;
    equal.settle_deadline = now + 500;
    assert_refused(&f, &equal);
}

/// One ledger of gap is the smallest acceptable separation.
#[test]
fn open_accepts_the_smallest_verdict_to_settle_gap() {
    let f = Fixture::new();
    let now = f.now();
    let mut params = f.params(1);
    params.verdict_deadline = now + 1;
    params.settle_deadline = now + 2;
    let pact_id = f.pact.open(&params);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.verdict_deadline, now + 1);
    assert_eq!(pact.settle_deadline, now + 2);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn open_rejects_a_settle_deadline_beyond_max_pact_ledgers() {
    let f = Fixture::new();
    let now = f.now();

    let mut over = f.params(1);
    over.settle_deadline = now + MAX_PACT_LEDGERS + 1;
    assert_refused(&f, &over);

    let mut far = f.params(2);
    far.settle_deadline = now + MAX_PACT_LEDGERS + 1_000;
    assert_refused(&f, &far);
}

/// `u32::MAX` must not wrap the `now + max_pact_ledgers` bound into an acceptance.
#[test]
fn open_rejects_the_largest_possible_settle_deadline() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.verdict_deadline = f.now() + 10;
    params.settle_deadline = u32::MAX;
    assert_refused(&f, &params);
    assert_eq!(f.escrow_balance(), 0);
}

/// The boundary itself is inclusive: `settle_deadline - now == max_pact_ledgers` opens, and the
/// pact's TTL still covers the release window.
#[test]
fn open_accepts_a_settle_deadline_exactly_at_max_pact_ledgers() {
    let f = Fixture::new();
    let now = f.now();
    let mut params = f.params(1);
    params.verdict_deadline = now + VERDICT_LEDGERS;
    params.settle_deadline = now + MAX_PACT_LEDGERS;
    let pact_id = f.pact.open(&params);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.settle_deadline, now + MAX_PACT_LEDGERS);
    assert_eq!(pact.opened_ledger, now);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);

    f.pact.extend_pact_ttl(&pact_id);
}

/// The same rules apply to a metered pact, whose only exit is `close_meter` or `release`.
#[test]
fn metered_pacts_follow_the_same_deadline_rules() {
    let f = Fixture::new();
    let now = f.now();

    let mut expired = f.metered_params(1);
    expired.verdict_deadline = now;
    assert_refused(&f, &expired);

    let mut inverted = f.metered_params(2);
    inverted.verdict_deadline = now + 800;
    inverted.settle_deadline = now + 700;
    assert_refused(&f, &inverted);

    let mut beyond = f.metered_params(3);
    beyond.settle_deadline = u32::MAX;
    assert_refused(&f, &beyond);

    let mut boundary = f.metered_params(4);
    boundary.verdict_deadline = now + VERDICT_LEDGERS;
    boundary.settle_deadline = now + MAX_PACT_LEDGERS;
    let pact_id = f.pact.open(&boundary);
    assert_eq!(
        f.pact.get_pact(&pact_id).settle_deadline,
        now + MAX_PACT_LEDGERS
    );
    assert_eq!(f.escrow_balance(), CAP);
}

/// Rejections leave the fixture fundable: a later valid `open` still works.
#[test]
fn a_rejected_open_does_not_block_a_valid_one() {
    let f = Fixture::new();
    let mut bad = f.params(1);
    bad.settle_deadline = f.now() + MAX_PACT_LEDGERS + 1;
    assert_refused(&f, &bad);

    let pact_id = f.open(1);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}
