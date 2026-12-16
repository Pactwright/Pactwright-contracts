//! The `open` rejection matrix: non-positive caps, self-dealing, an underfunded buyer, a buyer
//! holding the wrong token, and the pact contract named as buyer (ROADMAP C-26, issue #137).
//!
//! Every case asserts the rejection *and* that nothing changed: no pact record written, no escrow
//! moved, no balance moved, no event published. The guards themselves live in `lifecycle::open`,
//! a core-team-only path (AGENTS.md §5); this suite is the regression net that keeps a refactor
//! from widening them.

use soroban_sdk::testutils::Events as _;

use super::*;
use crate::{Error, PactState};

/// The `pact_id` the contract *would* have used for these params, so a rejection can be proven to
/// have written nothing under it.
fn id_for(f: &Fixture, params: &OpenParams) -> BytesN<32> {
    hashing::pact_id(
        &f.env,
        &f.pact.address,
        &params.buyer,
        &params.seller,
        params.nonce,
        &params.condition_hash,
    )
}

/// Asserts `open` answered the typed `expected` error, that the id stayed unused, and that no
/// funds or events moved.
fn assert_rejected(f: &Fixture, params: &OpenParams, expected: Error) {
    let pact_id = id_for(f, params);
    assert_eq!(
        f.pact.try_get_pact(&pact_id),
        Err(Ok(Error::PactNotFound)),
        "test precondition: this pact_id must be unused before the call"
    );
    let buyer_before = f.balance(&params.buyer);
    let seller_before = f.balance(&params.seller);
    let escrow_before = f.escrow_balance();

    assert_eq!(f.pact.try_open(params), Err(Ok(expected)));

    assert_eq!(f.pact.try_get_pact(&pact_id), Err(Ok(Error::PactNotFound)));
    assert_eq!(f.balance(&params.buyer), buyer_before);
    assert_eq!(f.balance(&params.seller), seller_before);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.env.events().all().events().len(), 0);
}

/// Asserts `open` failed inside the token transfer rather than on one of `pact`'s own checks, and
/// that nothing changed.
///
/// The error variant cannot be asserted here. A nested contract failure reaches the caller as the
/// inner token's status code, and the generated client decodes that number through *pact*'s error
/// enum: an underfunded buyer comes back as `Err(Ok(Error::NotReleasable))` (the token's `#10`,
/// not a pact code). Asserting a variant would pin a coincidence of numbering, so these cases
/// assert the money and the record instead.
fn assert_refused_by_the_token(f: &Fixture, params: &OpenParams) {
    let pact_id = id_for(f, params);
    assert_eq!(f.pact.try_get_pact(&pact_id), Err(Ok(Error::PactNotFound)));
    let buyer_before = f.balance(&params.buyer);
    let escrow_before = f.escrow_balance();

    assert!(f.pact.try_open(params).is_err());

    assert_eq!(f.pact.try_get_pact(&pact_id), Err(Ok(Error::PactNotFound)));
    assert_eq!(f.balance(&params.buyer), buyer_before);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.env.events().all().events().len(), 0);
}

#[test]
fn open_rejects_every_non_positive_cap() {
    let f = Fixture::new();
    for cap in [0i128, -1, -CAP, i128::MIN] {
        let mut params = f.params(1);
        params.cap = cap;
        assert_rejected(&f, &params, Error::InvalidAmount);
    }
}

#[test]
fn open_checks_the_cap_before_the_transfer() {
    // A buyer with no balance at all still gets the typed `InvalidAmount` for a negative cap, so
    // the cap guard is not accidentally reachable only through the token call.
    let f = Fixture::new();
    let mut params = f.params(1);
    params.buyer = Address::generate(&f.env);
    params.cap = -1;
    assert_rejected(&f, &params, Error::InvalidAmount);
}

#[test]
fn open_rejects_self_dealing_whichever_party_is_reused() {
    let f = Fixture::new();

    let mut seller_is_buyer = f.params(1);
    seller_is_buyer.seller = seller_is_buyer.buyer.clone();
    assert_rejected(&f, &seller_is_buyer, Error::SelfDealing);

    let mut buyer_is_seller = f.params(2);
    buyer_is_seller.buyer = buyer_is_seller.seller.clone();
    assert_rejected(&f, &buyer_is_seller, Error::SelfDealing);

    let mut both_admin = f.params(3);
    both_admin.buyer = f.admin.clone();
    both_admin.seller = f.admin.clone();
    assert_rejected(&f, &both_admin, Error::SelfDealing);
}

#[test]
fn open_rejects_the_contract_address_as_buyer_while_it_holds_no_escrow() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.buyer = f.pact.address.clone();
    assert_refused_by_the_token(&f, &params);
}

/// #137 assumes `open` guards `buyer == contract_address`. It does not: the case only fails
/// because there is nothing to transfer. Once the contract holds escrow for another pact, the same
/// call is accepted under the fixture's mocked auth, and the cap transfer is a self-send.
///
/// Recorded, not fixed: `lifecycle.rs` is core-team-only (AGENTS.md §5). On a real network the
/// buyer has to authorize the open, and a pact cannot do that for the contract's own address, so
/// this is a gap in defence-in-depth rather than a path anyone can use — which is also why the
/// repo's `mock_all_auths` convention is the only place it shows at all.
#[test]
fn open_has_no_guard_of_its_own_against_the_contract_address_as_buyer() {
    let f = Fixture::new();
    let victim_cap = f.open(1);
    assert_eq!(f.escrow_balance(), CAP);

    let mut params = f.params(2);
    params.buyer = f.pact.address.clone();
    let self_funded = f.pact.open(&params);
    assert_eq!(id_for(&f, &params), self_funded);

    // Nothing new entered escrow, yet a second cap is now open: the contract no longer holds the
    // sum of open caps (invariant 3, ARCHITECTURE §4.5).
    let pact = f.pact.get_pact(&self_funded);
    assert_eq!(pact.buyer, f.pact.address);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP, "not 2 * CAP");

    // And a refund on it returns the money to the contract, not to any buyer.
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    f.pact.release(&self_funded);
    let released = f.pact.get_pact(&self_funded);
    assert_eq!(released.state, PactState::Released);
    assert_eq!(released.returned_to_buyer, CAP);
    assert_eq!(
        f.escrow_balance(),
        CAP,
        "the refund stayed inside the contract"
    );
    assert_eq!(f.pact.get_pact(&victim_cap).state, PactState::Funded);
}

#[test]
fn open_fails_atomically_when_the_buyer_is_one_stroop_short() {
    let f = Fixture::new();
    let short = Address::generate(&f.env);
    StellarAssetClient::new(&f.env, &f.token.address).mint(&short, &(CAP - 1));

    let mut params = f.params(1);
    params.buyer = short.clone();
    assert_refused_by_the_token(&f, &params);
    assert_eq!(
        f.balance(&short),
        CAP - 1,
        "the short balance was not part-spent"
    );

    // The boundary is "cannot pay the cap", not "holds too little": exactly `cap` opens.
    let exact = Address::generate(&f.env);
    StellarAssetClient::new(&f.env, &f.token.address).mint(&exact, &CAP);
    params.buyer = exact.clone();
    params.nonce = 2;
    f.pact.open(&params);
    assert_eq!(f.balance(&exact), 0);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn open_only_accepts_the_configured_token() {
    let f = Fixture::new();
    let other = f
        .env
        .register_stellar_asset_contract_v2(Address::generate(&f.env));
    let other_token = TokenClient::new(&f.env, &other.address());
    StellarAssetClient::new(&f.env, &other.address()).mint(&f.buyer, &FUNDS);

    assert_eq!(f.pact.get_config().token, f.token.address);

    // Rich in a token the pact does not know, empty in the one it does.
    let wrong_holder = Address::generate(&f.env);
    StellarAssetClient::new(&f.env, &other.address()).mint(&wrong_holder, &FUNDS);
    let mut params = f.params(1);
    params.buyer = wrong_holder.clone();
    assert_refused_by_the_token(&f, &params);
    assert_eq!(other_token.balance(&wrong_holder), FUNDS);
    assert_eq!(f.balance(&wrong_holder), 0);

    // The same buyer, funded in the configured token instead, opens; the other token never moves.
    let right_holder = Address::generate(&f.env);
    StellarAssetClient::new(&f.env, &f.token.address).mint(&right_holder, &CAP);
    StellarAssetClient::new(&f.env, &other.address()).mint(&right_holder, &FUNDS);
    params.buyer = right_holder.clone();
    params.nonce = 2;
    f.pact.open(&params);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(other_token.balance(&f.pact.address), 0);
    assert_eq!(other_token.balance(&right_holder), FUNDS);
}

#[test]
fn open_allows_a_reused_nonce_under_another_condition_hash() {
    // The nonce is an idempotency key for one condition. Another condition is another pact, so it
    // must not be refused as a duplicate and must not overwrite the first record.
    let f = Fixture::new();
    let first = f.open(1);
    let mut second = f.params(1);
    second.condition_hash = f.condition_hash(2);
    let second_id = f.pact.open(&second);

    assert_ne!(first, second_id);
    assert_eq!(id_for(&f, &second), second_id);
    assert_eq!(f.escrow_balance(), 2 * CAP);
    assert_eq!(f.pact.get_pact(&first).condition_hash, f.condition_hash(1));
    assert_eq!(
        f.pact.get_pact(&second_id).condition_hash,
        f.condition_hash(2)
    );
    assert_eq!(f.pact.get_pact(&first).state, PactState::Funded);
    assert_eq!(f.pact.get_pact(&second_id).state, PactState::Funded);
}

#[test]
fn open_still_rejects_the_same_nonce_and_condition() {
    // Paired with the test above: the allowance is about the condition, not about the nonce.
    let f = Fixture::new();
    let existing = f.open(1);
    let params = f.params(1);
    assert_eq!(id_for(&f, &params), existing);

    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::AlreadyExists)));
    assert_eq!(f.pact.get_pact(&existing).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP, "the duplicate added no second cap");
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.env.events().all().events().len(), 0);
}

#[test]
fn the_admin_is_an_ordinary_party_at_open() {
    // Rule #1 has no exception for the admin: as buyer it pays the cap like anyone else, and
    // holding the admin key changes nothing about the record it is stored under.
    let f = Fixture::new();
    StellarAssetClient::new(&f.env, &f.token.address).mint(&f.admin, &FUNDS);

    let mut as_buyer = f.params(1);
    as_buyer.buyer = f.admin.clone();
    let buyer_pact = f.pact.open(&as_buyer);
    assert_eq!(f.pact.get_pact(&buyer_pact).buyer, f.admin);
    assert_eq!(f.balance(&f.admin), FUNDS - CAP);
    assert_eq!(f.escrow_balance(), CAP);

    let mut as_seller = f.params(2);
    as_seller.seller = f.admin.clone();
    let seller_pact = f.pact.open(&as_seller);
    assert_eq!(f.pact.get_pact(&seller_pact).seller, f.admin);
    assert_eq!(f.escrow_balance(), 2 * CAP);
    assert_eq!(f.pact.get_config().admin, f.admin);
}

#[test]
fn a_rejected_open_is_silent_where_an_accepted_one_publishes() {
    // Positive control for the "no events" half of the helpers: without it they would also pass
    // on an environment that never reports events.
    let f = Fixture::new();
    let accepted = f.pact.open(&f.params(1));
    assert!(!f.env.events().all().events().is_empty());

    let mut bad = f.params(2);
    bad.cap = 0;
    assert_rejected(&f, &bad, Error::InvalidAmount);
    assert!(f.pact.try_get_pact(&accepted).is_ok());
}
