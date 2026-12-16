//! Edge tests: Silence::Pay vs Silence::Refund exact ledger boundary transitions (#132).

use soroban_sdk::testutils::Ledger as _;

use super::*;
use crate::{Error, PactState, Silence};

fn open_with_silence(f: &Fixture, nonce: u64, silence: Silence) -> BytesN<32> {
    let mut params = f.params(nonce);
    params.silence = silence;
    f.pact.open(&params)
}

fn set_ledger(f: &Fixture, ledger: u32) {
    f.env.ledger().with_mut(|li| li.sequence_number = ledger);
}

fn boundary_points() -> [u32; 6] {
    let verdict_deadline = START_LEDGER + VERDICT_LEDGERS;
    let settle_deadline = START_LEDGER + SETTLE_LEDGERS;
    [
        verdict_deadline - 1,
        verdict_deadline,
        verdict_deadline + 1,
        settle_deadline - 1,
        settle_deadline,
        settle_deadline + 1,
    ]
}

#[test]
fn settle_and_release_at_every_silence_boundary_point() {
    let verdict_deadline = START_LEDGER + VERDICT_LEDGERS;
    let settle_deadline = START_LEDGER + SETTLE_LEDGERS;

    for silence in [Silence::Pay, Silence::Refund] {
        for ledger in boundary_points() {
            // settle
            let f = Fixture::new();
            let pact_id = open_with_silence(&f, 1, silence);
            set_ledger(&f, ledger);
            let settle_result = f.pact.try_settle(&pact_id, &CAP);
            if ledger > settle_deadline {
                assert_eq!(
                    settle_result,
                    Err(Ok(Error::SettleWindowClosed)),
                    "settle at {ledger} ({silence:?})"
                );
                assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                assert_eq!(f.escrow_balance(), CAP);
            } else if matches!(silence, Silence::Pay) && ledger > verdict_deadline {
                assert_eq!(
                    settle_result,
                    Ok(Ok(())),
                    "settle at {ledger} ({silence:?})"
                );
                let pact = f.pact.get_pact(&pact_id);
                assert_eq!(pact.state, PactState::Settled);
                assert_eq!(pact.allowed_amount, CAP);
                assert_eq!(pact.paid_to_seller, CAP);
                assert_eq!(pact.returned_to_buyer, 0);
                assert_eq!(f.balance(&f.seller), CAP);
                assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
                assert_eq!(f.escrow_balance(), 0);
            } else {
                assert_eq!(
                    settle_result,
                    Err(Ok(Error::InvalidState)),
                    "settle at {ledger} ({silence:?})"
                );
                assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                assert_eq!(f.escrow_balance(), CAP);
                assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
                assert_eq!(f.balance(&f.seller), 0);
            }

            // release
            let f = Fixture::new();
            let pact_id = open_with_silence(&f, 1, silence);
            set_ledger(&f, ledger);
            let release_result = f.pact.try_release(&pact_id);
            let refunable_by_silence =
                matches!(silence, Silence::Refund) && ledger > verdict_deadline;
            if refunable_by_silence || ledger > settle_deadline {
                assert_eq!(
                    release_result,
                    Ok(Ok(())),
                    "release at {ledger} ({silence:?})"
                );
                let pact = f.pact.get_pact(&pact_id);
                assert_eq!(pact.state, PactState::Released);
                assert_eq!(pact.paid_to_seller, 0);
                assert_eq!(pact.returned_to_buyer, CAP);
                assert_eq!(f.balance(&f.buyer), FUNDS);
                assert_eq!(f.balance(&f.seller), 0);
                assert_eq!(f.escrow_balance(), 0);
            } else {
                assert_eq!(
                    release_result,
                    Err(Ok(Error::NotReleasable)),
                    "release at {ledger} ({silence:?})"
                );
                assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                assert_eq!(f.escrow_balance(), CAP);
                assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
                assert_eq!(f.balance(&f.seller), 0);
            }
        }
    }
}

#[test]
fn silence_pay_settle_before_verdict_deadline_fails_then_succeeds() {
    let f = Fixture::new();
    let pact_id = open_with_silence(&f, 1, Silence::Pay);
    let verdict_deadline = START_LEDGER + VERDICT_LEDGERS;

    for ledger in [verdict_deadline - 1, verdict_deadline] {
        set_ledger(&f, ledger);
        assert_eq!(
            f.pact.try_settle(&pact_id, &CAP),
            Err(Ok(Error::InvalidState))
        );
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.balance(&f.seller), 0);
    }

    set_ledger(&f, verdict_deadline + 1);
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), CAP);
}

#[test]
fn silence_pay_release_fails_until_past_settle_deadline_then_refunds_buyer() {
    let f = Fixture::new();
    let pact_id = open_with_silence(&f, 1, Silence::Pay);
    let verdict_deadline = START_LEDGER + VERDICT_LEDGERS;
    let settle_deadline = START_LEDGER + SETTLE_LEDGERS;

    for ledger in [
        verdict_deadline,
        verdict_deadline + 1,
        settle_deadline - 1,
        settle_deadline,
    ] {
        set_ledger(&f, ledger);
        assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
        assert_eq!(f.escrow_balance(), CAP);
    }

    set_ledger(&f, settle_deadline + 1);
    f.pact.release(&pact_id);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), 0);
}
