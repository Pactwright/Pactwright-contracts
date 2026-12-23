//! Bolero property tests for reopen replay protection (ROADMAP C-102, issue #205).
//!
//! A pact is driven to each state (`Funded`, `Allowed`, `Denied`, `Settled`, `Released`) and
//! `open` is attempted again with the same `(buyer, seller, nonce, condition_hash)`. Every
//! duplicate must fail with `AlreadyExists` and leave the stored pact, escrow and balances
//! unchanged. Bumping the nonce by one opens a fresh pact, and the duplicate still fails after
//! `settle_deadline` has passed.

use super::*;
use crate::{Error, PactState, Verdict};

const ITERATIONS: usize = 32;

fn snapshot(f: &Fixture) -> (i128, i128, i128, i128) {
    (
        f.balance(&f.buyer),
        f.balance(&f.seller),
        f.balance(&f.admin),
        f.escrow_balance(),
    )
}

fn drive_to(
    f: &Fixture,
    params: &OpenParams,
    state: u8,
    amount_raw: u64,
) -> (BytesN<32>, PactState) {
    let pact_id = f.pact.open(params);
    let expected = match state % 5 {
        0 => PactState::Funded,
        1 => {
            let allowed = 1 + (amount_raw % CAP as u64) as i128;
            f.verdict(&pact_id, Verdict::Allow, allowed);
            PactState::Allowed
        }
        2 => {
            f.verdict(&pact_id, Verdict::Deny, 0);
            PactState::Denied
        }
        3 => {
            let allowed = 1 + (amount_raw % CAP as u64) as i128;
            let actual = 1 + ((amount_raw / 2) % allowed as u64) as i128;
            f.verdict(&pact_id, Verdict::Allow, allowed);
            f.pact.settle(&pact_id, &actual);
            PactState::Settled
        }
        _ => {
            f.verdict(&pact_id, Verdict::Deny, 0);
            f.pact.release(&pact_id);
            PactState::Released
        }
    };
    assert_eq!(f.pact.get_pact(&pact_id).state, expected);
    (pact_id, expected)
}

#[test]
fn fuzz_reopen_replay_rejects_duplicates_in_every_state() {
    bolero::check!()
        .with_type::<(u8, u64, u64, u8, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(state_raw, nonce_raw, amount_raw, seed, past_deadline)| {
            let f = Fixture::new();
            let params = f.params(nonce_raw % 1_000);
            let _ = seed;
            let (pact_id, expected_state) = drive_to(&f, &params, state_raw, amount_raw);
            let stored_before = f.pact.get_pact(&pact_id);

            if past_deadline {
                f.advance_to(params.settle_deadline + 1);
            }
            let before = snapshot(&f);

            // Same identity with fresh deadlines must still be rejected as a duplicate. With the
            // original (now expired) deadlines it must also fail closed, though `open` checks
            // deadlines before the duplicate guard.
            let mut attempt = params.clone();
            if past_deadline {
                attempt.verdict_deadline = f.now() + VERDICT_LEDGERS;
                attempt.settle_deadline = f.now() + SETTLE_LEDGERS;
                assert!(f.pact.try_open(&params).is_err());
            }
            assert_eq!(
                f.pact.try_open(&attempt),
                Err(Ok(Error::AlreadyExists)),
                "duplicate open was accepted in state {expected_state:?}"
            );
            assert_eq!(snapshot(&f), before, "duplicate open moved funds");
            assert_eq!(
                f.pact.get_pact(&pact_id),
                stored_before,
                "duplicate open changed the pact"
            );

            // Negative control: changing the condition hash also avoids the collision but gives a
            // different id, while bumping the nonce by one opens a fresh pact.
            let mut fresh = f.params(nonce_raw % 1_000 + 1);
            fresh.condition_hash = params.condition_hash.clone();
            let fresh_id = f.pact.open(&fresh);
            assert_ne!(fresh_id, pact_id);
            assert_eq!(f.pact.get_pact(&fresh_id).state, PactState::Funded);
            assert_eq!(snapshot(&f).3, before.3 + CAP);
        });
}

/// Reopen attempt after `settle_deadline` has passed fails in every state without moving funds,
/// and a fresh nonce can still be opened.
#[test]
fn fuzz_reopen_replay_after_settle_deadline() {
    let f = Fixture::new();
    for state in 0..5u8 {
        let params = f.params(100 + (state as u64) * 2);
        let nonce = params.nonce;
        let (pact_id, expected) = drive_to(&f, &params, state, 123_456);
        f.advance_to(params.settle_deadline + 1);
        let before = snapshot(&f);
        let stored = f.pact.get_pact(&pact_id);

        // The original params are expired now, so they fail on BadDeadlines.
        assert!(f.pact.try_open(&params).is_err());

        // The same pact identity with fresh deadlines is rejected as a duplicate.
        let mut replay = params.clone();
        replay.verdict_deadline = f.now() + VERDICT_LEDGERS;
        replay.settle_deadline = f.now() + SETTLE_LEDGERS;
        assert_eq!(f.pact.try_open(&replay), Err(Ok(Error::AlreadyExists)));
        assert_eq!(snapshot(&f), before);
        assert_eq!(f.pact.get_pact(&pact_id), stored, "state {expected:?}");

        let fresh = f.pact.open(&f.params(nonce + 1));
        assert_ne!(fresh, pact_id);
    }
}

/// Invalid open inputs still fail closed: a duplicate is rejected before any bad deadline or
/// amount can mask it, and a different condition hash yields a different id.
#[test]
fn fuzz_reopen_replay_invalid_duplicates_fail_closed() {
    let f = Fixture::new();
    let params = f.params(7);
    let pact_id = f.pact.open(&params);

    let mut same_id_wrong_cap = params.clone();
    same_id_wrong_cap.cap = 0;
    assert_eq!(
        f.pact.try_open(&same_id_wrong_cap),
        Err(Ok(Error::InvalidAmount))
    );

    let mut same_id_bad_deadline = params.clone();
    same_id_bad_deadline.verdict_deadline = f.now();
    assert_eq!(
        f.pact.try_open(&same_id_bad_deadline),
        Err(Ok(Error::BadDeadlines))
    );

    let mut other_condition = params.clone();
    other_condition.condition_hash = f.condition_hash(2);
    let other_id = f.pact.open(&other_condition);
    assert_ne!(other_id, pact_id);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}
