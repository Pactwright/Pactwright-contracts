//! `settle` authorization and state-guard matrix (ROADMAP C-29, issue #142).
//!
//! The authorization cases tighten the fixture with `env.mock_auths(...)` to a single signer that
//! is *not* the seller, and the state cases authorize the real seller so the rejection can only
//! come from the state or deadline guard. Every rejected call proves that the buyer, seller,
//! admin and escrow balances did not move and that the stored pact did not change.

use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    IntoVal,
};

use super::*;
use crate::{Error, PactState, Silence, Verdict};

/// Balances that no rejected `settle` may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Balances {
    buyer: i128,
    seller: i128,
    admin: i128,
    escrow: i128,
}

fn balances(f: &Fixture) -> Balances {
    Balances {
        buyer: f.balance(&f.buyer),
        seller: f.balance(&f.seller),
        admin: f.balance(&f.admin),
        escrow: f.escrow_balance(),
    }
}

fn fund(f: &Fixture, who: &Address) {
    StellarAssetClient::new(&f.env, &f.token.address).mint(who, &FUNDS);
}

/// Makes `signer` the only available auth, bound to exactly this `settle` invocation.
fn mock_settle_signer(f: &Fixture, signer: &Address, pact_id: &BytesN<32>, actual: i128) {
    f.env.mock_auths(&[MockAuth {
        address: signer,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "settle",
            args: (pact_id.clone(), actual).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
}

/// An Allowed pact, prepared under the fixture's permissive setup mode.
fn allowed_pact(f: &Fixture) -> BytesN<32> {
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    pact_id
}

/// Asserts a non-seller signer is refused by `seller.require_auth()`, with no record or money
/// movement.
fn assert_auth_rejected(
    f: &Fixture,
    signer: &Address,
    pact_id: &BytesN<32>,
    actual: i128,
    label: &str,
) {
    mock_settle_signer(f, signer, pact_id, actual);
    let before = balances(f);
    let before_pact = f.pact.get_pact(pact_id);

    let result = f.pact.try_settle(pact_id, &actual);
    assert!(
        result.is_err(),
        "{label}: settle was accepted without the seller's signature: {result:?}"
    );
    assert!(
        matches!(result, Err(Err(_))),
        "{label}: expected an authorization trap, got {result:?}"
    );

    assert_eq!(balances(f), before, "{label}: balances moved");
    assert_eq!(
        f.pact.get_pact(pact_id),
        before_pact,
        "{label}: the pact record changed"
    );
    f.env.mock_all_auths();
}

/// Authorizes the real seller and asserts the contract answered the typed `expected` error with
/// no record or money movement.
fn assert_seller_settle_rejected(
    f: &Fixture,
    pact_id: &BytesN<32>,
    actual: i128,
    expected: Error,
    label: &str,
) {
    mock_settle_signer(f, &f.seller, pact_id, actual);
    let before = balances(f);
    let before_pact = f.pact.get_pact(pact_id);

    assert_eq!(
        f.pact.try_settle(pact_id, &actual),
        Err(Ok(expected)),
        "{label}"
    );

    assert_eq!(balances(f), before, "{label}: balances moved");
    assert_eq!(
        f.pact.get_pact(pact_id),
        before_pact,
        "{label}: the pact record changed"
    );
    f.env.mock_all_auths();
}

#[test]
fn buyer_cannot_settle_even_on_an_allowed_pact() {
    let f = Fixture::new();
    fund(&f, &f.buyer);
    let pact_id = allowed_pact(&f);
    let before_buyer = f.balance(&f.buyer);

    assert_auth_rejected(&f, &f.buyer, &pact_id, CAP, "buyer settle");

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, 0);
    assert_eq!(f.balance(&f.buyer), before_buyer);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn admin_cannot_settle_even_on_an_allowed_pact() {
    let f = Fixture::new();
    fund(&f, &f.admin);
    let pact_id = allowed_pact(&f);
    let before_admin = f.balance(&f.admin);

    assert_auth_rejected(&f, &f.admin, &pact_id, CAP, "admin settle");

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, 0);
    assert_eq!(f.balance(&f.admin), before_admin);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn third_party_cannot_settle_even_on_an_allowed_pact() {
    let f = Fixture::new();
    let stranger = Address::generate(&f.env);
    fund(&f, &stranger);
    let pact_id = allowed_pact(&f);
    let before_stranger = f.balance(&stranger);

    assert_auth_rejected(&f, &stranger, &pact_id, CAP, "third-party settle");

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.balance(&stranger), before_stranger);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn funded_pact_before_verdict_deadline_is_rejected() {
    let f = Fixture::new();
    let refund_pact = f.open(1);
    assert_eq!(f.pact.get_pact(&refund_pact).state, PactState::Funded);
    assert_seller_settle_rejected(
        &f,
        &refund_pact,
        CAP,
        Error::InvalidState,
        "Funded Refresh before verdict deadline",
    );

    let mut params = f.params(2);
    params.silence = Silence::Pay;
    let pay_pact = f.pact.open(&params);
    assert_eq!(f.pact.get_pact(&pay_pact).state, PactState::Funded);
    assert_eq!(f.now(), START_LEDGER);
    assert_seller_settle_rejected(
        &f,
        &pay_pact,
        CAP,
        Error::InvalidState,
        "Funded Pay before verdict deadline",
    );

    assert_eq!(f.pact.get_pact(&pay_pact).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}

#[test]
fn silence_pay_funded_pact_settles_only_after_the_verdict_deadline() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);

    // The deadline comparison is strict (`now > verdict_deadline`), so the deadline itself still
    // refuses the silence path.
    f.advance_to(START_LEDGER + VERDICT_LEDGERS);
    assert_seller_settle_rejected(
        &f,
        &pact_id,
        CAP,
        Error::InvalidState,
        "Funded Pay at verdict deadline",
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

    // One ledger later the silence rule pays the seller the full cap.
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    mock_settle_signer(&f, &f.seller, &pact_id, CAP);
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.escrow_balance(), 0);
    f.env.mock_all_auths();
}

#[test]
fn denied_pact_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Denied);

    assert_seller_settle_rejected(&f, &pact_id, CAP, Error::InvalidState, "Denied settle");
    // The state guard runs before the amount guard: even a zero amount is an InvalidState.
    assert_seller_settle_rejected(
        &f,
        &pact_id,
        0,
        Error::InvalidState,
        "Denied settle with zero amount",
    );

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Denied);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn settled_pact_is_rejected() {
    let f = Fixture::new();
    let pact_id = allowed_pact(&f);
    f.pact.settle(&pact_id, &(CAP / 2));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), CAP / 2);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP / 2);
    assert_eq!(f.escrow_balance(), 0);

    assert_seller_settle_rejected(&f, &pact_id, CAP / 2, Error::InvalidState, "Settled settle");
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn released_pact_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.escrow_balance(), 0);

    // Within the settle window, so the rejection is the Released state and not the deadline.
    assert_seller_settle_rejected(&f, &pact_id, CAP, Error::InvalidState, "Released settle");
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn metered_funded_pact_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);

    assert_seller_settle_rejected(&f, &pact_id, CAP, Error::IsMetered, "metered Funded settle");
    // The metered check comes before the amount check, so a zero amount is IsMetered too.
    assert_seller_settle_rejected(
        &f,
        &pact_id,
        0,
        Error::IsMetered,
        "metered Funded settle with zero amount",
    );

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn allowed_pact_after_settle_deadline_is_rejected() {
    let f = Fixture::new();
    let pact_id = allowed_pact(&f);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);

    assert_seller_settle_rejected(
        &f,
        &pact_id,
        CAP,
        Error::SettleWindowClosed,
        "Allowed settle after settle deadline",
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn allowed_pact_settles_at_exactly_the_settle_deadline() {
    // Boundary control: `now > settle_deadline` is the rejection, so the deadline itself settles.
    let f = Fixture::new();
    let pact_id = allowed_pact(&f);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS);

    mock_settle_signer(&f, &f.seller, &pact_id, CAP / 4);
    f.pact.settle(&pact_id, &(CAP / 4));

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), CAP / 4);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP / 4);
    assert_eq!(f.escrow_balance(), 0);
    f.env.mock_all_auths();
}

#[test]
fn seller_calling_settle_twice_on_the_same_allowed_pact_is_handled_correctly() {
    let f = Fixture::new();
    let pact_id = allowed_pact(&f);
    let actual = CAP / 3;

    mock_settle_signer(&f, &f.seller, &pact_id, actual);
    let before_first = balances(&f);
    f.pact.settle(&pact_id, &actual);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    let after_first = Balances {
        buyer: before_first.buyer + (CAP - actual),
        seller: before_first.seller + actual,
        admin: before_first.admin,
        escrow: before_first.escrow - CAP,
    };
    assert_eq!(balances(&f), after_first);
    assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, actual);
    assert_eq!(f.pact.get_pact(&pact_id).returned_to_buyer, CAP - actual);

    // The second call is authorized by the seller but the pact is terminal.
    mock_settle_signer(&f, &f.seller, &pact_id, actual);
    let before_second = balances(&f);
    let record_before = f.pact.get_pact(&pact_id);
    assert_eq!(
        f.pact.try_settle(&pact_id, &actual),
        Err(Ok(Error::InvalidState))
    );
    assert_eq!(balances(&f), before_second, "the second settle moved money");
    assert_eq!(
        f.pact.get_pact(&pact_id),
        record_before,
        "the second settle rewrote the pact"
    );
    assert_eq!(f.pact.get_pact(&pact_id).paid_to_seller, actual);
    assert_eq!(f.escrow_balance(), 0);
    f.env.mock_all_auths();
}

#[test]
fn seller_attempting_settle_on_a_metered_pact_is_rejected_and_close_meter_still_works() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = 2_500u32;
    let usage_signature = f.sign_usage(&pact_id, units);

    // The seller must use close_meter, not settle, even with the seller's signature.
    assert_seller_settle_rejected(
        &f,
        &pact_id,
        CAP,
        Error::IsMetered,
        "seller settle on metered pact",
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), CAP);

    // Positive control: the documented path settles the same pact.
    f.pact.close_meter(&pact_id, &units, &usage_signature);
    let paid = i128::from(units) * 1_000;
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.balance(&f.seller), paid);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP + (CAP - paid));
    assert_eq!(f.escrow_balance(), 0);
}
