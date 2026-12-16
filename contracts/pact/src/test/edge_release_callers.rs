//! `release` is permissionless and one-directional: whoever signs the transaction, and whichever
//! of the three release rules is met, the whole `cap` goes back to the buyer and nothing goes to
//! the caller. Every path here also proves a pact that is not releasable yet fails closed without
//! moving funds (ROADMAP C-33, #140).

use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
use soroban_sdk::{Address, IntoVal};

use super::*;
use crate::{Error, PactState, Silence, Verdict};

struct Snapshot {
    buyer: i128,
    seller: i128,
    admin: i128,
    caller: i128,
    escrow: i128,
}

/// Balances before a release attempt, including the address that will sign for it.
fn snapshot(f: &Fixture, caller: &Address) -> Snapshot {
    Snapshot {
        buyer: f.balance(&f.buyer),
        seller: f.balance(&f.seller),
        admin: f.balance(&f.admin),
        caller: f.balance(caller),
        escrow: f.escrow_balance(),
    }
}

/// Calls `release` with `caller` as the signing account. The entrypoint asks for no signature, so
/// the call succeeds whoever signs it; pinning the signer is what makes "the caller never gets the
/// money" a tested property rather than an assumption.
fn release_as(f: &Fixture, caller: &Address, pact_id: &BytesN<32>) {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "release",
            args: (pact_id.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    f.pact.release(pact_id);
    f.env.mock_all_auths();
}

/// The whole `cap` lands on the buyer, the escrow is empty, and no other account — including the
/// caller — gained a stroop.
fn assert_buyer_only(f: &Fixture, pact_id: &BytesN<32>, before: &Snapshot, caller: &Address) {
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(f.balance(&f.buyer), before.buyer + CAP, "buyer refund");
    assert_eq!(f.balance(&f.seller), before.seller, "seller was paid");
    assert_eq!(f.balance(&f.admin), before.admin, "admin was paid");
    if caller != &f.buyer {
        assert_eq!(f.balance(caller), before.caller, "caller was paid");
    }
    assert_eq!(
        f.escrow_balance(),
        before.escrow - CAP,
        "escrow not drained"
    );
    assert!(
        f.env.auths().is_empty(),
        "release consumed a signature it does not need"
    );
}

#[test]
fn a_denied_pact_is_released_to_the_buyer_by_a_stranger() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    let stranger = Address::generate(&f.env);
    let before = snapshot(&f, &stranger);

    release_as(&f, &stranger, &pact_id);

    assert_buyer_only(&f, &pact_id, &before, &stranger);
    assert_eq!(f.pact.get_pact(&pact_id).allowed_amount, 0);
}

#[test]
fn a_silence_refund_pact_is_released_by_the_seller_past_the_verdict_deadline() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    let before = snapshot(&f, &f.seller);

    release_as(&f, &f.seller, &pact_id);

    assert_buyer_only(&f, &pact_id, &before, &f.seller);
}

#[test]
fn an_allowed_pact_the_seller_never_settled_returns_the_full_cap() {
    // The past-deadline branch pays `cap`, not `allowed_amount`: a partial verdict that never
    // reached the seller must not leave the difference locked in the contract.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    assert_eq!(f.pact.get_pact(&pact_id).allowed_amount, CAP / 2);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    let before = snapshot(&f, &f.admin);

    release_as(&f, &f.admin, &pact_id);

    assert_buyer_only(&f, &pact_id, &before, &f.admin);
    assert_eq!(
        f.balance(&f.seller),
        before.seller,
        "a stale ALLOW paid the seller"
    );
}

#[test]
fn a_funded_pact_is_released_by_the_buyer_past_the_settle_deadline() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    let before = snapshot(&f, &f.buyer);

    release_as(&f, &f.buyer, &pact_id);

    assert_buyer_only(&f, &pact_id, &before, &f.buyer);
}

#[test]
fn an_unsettled_metered_pact_is_released_by_a_stranger_past_the_settle_deadline() {
    // A metered pact takes no verdict, so the settle deadline is the only way its escrow frees.
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    let stranger = Address::generate(&f.env);
    let before = snapshot(&f, &stranger);

    release_as(&f, &stranger, &pact_id);

    assert_buyer_only(&f, &pact_id, &before, &stranger);
    assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, 0);
}

#[test]
fn the_caller_matrix_all_lands_on_the_buyer() {
    let f = Fixture::new();
    let stranger = Address::generate(&f.env);
    for (nonce, caller) in [
        (10u64, &f.buyer),
        (11, &f.seller),
        (12, &f.admin),
        (13, &stranger),
    ] {
        let pact_id = f.open(nonce);
        f.verdict(&pact_id, Verdict::Deny, 0);
        let before = snapshot(&f, caller);

        release_as(&f, caller, &pact_id);

        assert_buyer_only(&f, &pact_id, &before, caller);
    }
}

#[test]
fn a_second_release_fails_closed_and_pays_nothing_more() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    let before = snapshot(&f, &f.seller);

    assert_eq!(
        f.pact.try_release(&pact_id),
        Err(Ok(Error::InvalidState)),
        "a Released pact was released again"
    );
    assert_eq!(f.balance(&f.buyer), before.buyer, "the refusal paid again");
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
}

#[test]
fn a_settled_pact_cannot_be_released() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    f.pact.settle(&pact_id, &(CAP / 2));
    let before = snapshot(&f, &f.seller);

    assert_eq!(
        f.pact.try_release(&pact_id),
        Err(Ok(Error::InvalidState)),
        "a Settled pact was released"
    );
    assert_eq!(f.balance(&f.buyer), before.buyer);
    assert_eq!(f.balance(&f.seller), before.seller);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
}

#[test]
fn an_unknown_pact_id_fails_closed() {
    let f = Fixture::new();
    f.open(1);
    let stranger = Address::generate(&f.env);
    let before = snapshot(&f, &stranger);

    assert_eq!(
        f.pact.try_release(&f.condition_hash(0xaa)),
        Err(Ok(Error::PactNotFound)),
        "release accepted a pact that was never opened"
    );
    assert_eq!(f.escrow_balance(), before.escrow, "a refusal moved escrow");
}

#[test]
fn no_release_rule_met_is_not_releasable() {
    // Funded, `Silence::Refund`, exactly on the verdict deadline: the rule is `now >` deadline, so
    // the boundary ledger is still not releasable.
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS);
    let caller = Address::generate(&f.env);
    let before = snapshot(&f, &caller);

    assert_eq!(
        f.pact.try_release(&pact_id),
        Err(Ok(Error::NotReleasable)),
        "release fired on the verdict deadline itself"
    );
    assert_still_locked(&f, &pact_id, &before, &caller);
}

#[test]
fn an_allowed_pact_inside_the_settle_window_is_not_releasable() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS);
    let caller = Address::generate(&f.env);
    let before = snapshot(&f, &caller);

    assert_eq!(
        f.pact.try_release(&pact_id),
        Err(Ok(Error::NotReleasable)),
        "release fired on the settle deadline itself"
    );
    assert_still_locked(&f, &pact_id, &before, &caller);
}

#[test]
fn a_silence_pay_pact_is_never_released_on_silence() {
    // Under `Silence::Pay` the seller keeps the right to settle, so silence alone must not let a
    // stranger take the escrow.
    let f = Fixture::new();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    let caller = Address::generate(&f.env);
    let before = snapshot(&f, &caller);

    assert_eq!(
        f.pact.try_release(&pact_id),
        Err(Ok(Error::NotReleasable)),
        "a Pay pact was refunded on silence"
    );
    assert_still_locked(&f, &pact_id, &before, &caller);
}

/// A refused release moved nothing: escrow intact, no party paid, state unchanged.
fn assert_still_locked(f: &Fixture, pact_id: &BytesN<32>, before: &Snapshot, caller: &Address) {
    assert_eq!(
        f.escrow_balance(),
        before.escrow,
        "a refused release drained escrow"
    );
    assert_eq!(f.balance(&f.buyer), before.buyer);
    assert_eq!(f.balance(&f.seller), before.seller);
    assert_eq!(f.balance(&f.admin), before.admin);
    assert_eq!(f.balance(caller), before.caller);
    assert_ne!(f.pact.get_pact(pact_id).state, PactState::Released);
}
