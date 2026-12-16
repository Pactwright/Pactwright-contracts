//! Rule #1 under attack: every fund-moving entrypoint attempted by the contract `admin`, with the
//! admin's own signature present and nobody else's (ROADMAP C-28, issue #145).
//!
//! The fixture starts in `mock_all_auths` mode, so each case tightens it with `mock_auths` to a
//! single entry — the admin authorizing the exact call being attempted. That is the strongest
//! version of the attack: the admin is not merely calling as itself, it has a valid signature for
//! the invocation. `docs/SECURITY_MODEL.md` claims no admin path to pact funds; these tests are the
//! regression net for that claim, and the admin holds a token balance so that any diversion would
//! show up as a delta.

use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    IntoVal, Val, Vec as SVec,
};

use super::*;
use crate::{Error, PactState, Verdict};

/// Stroops-equivalent usage that a metered pact can settle within its cap (`unit_price` is 1_000).
const UNITS: u32 = 2_500;
/// The ledger just past `settle_deadline` for a pact opened at `START_LEDGER`.
const AFTER_SETTLE: u32 = START_LEDGER + SETTLE_LEDGERS + 1;

/// A fixture whose admin holds tokens, so "the admin gained nothing" is a measurable delta rather
/// than the tautology of a zero balance.
fn funded_admin() -> Fixture {
    let f = Fixture::new();
    StellarAssetClient::new(&f.env, &f.token.address).mint(&f.admin, &FUNDS);
    f
}

/// From now on the only signature available is the admin's, for exactly this call.
fn admin_signs_only(f: &Fixture, fn_name: &'static str, args: SVec<Val>) {
    f.env.mock_auths(&[MockAuth {
        address: &f.admin,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name,
            args,
            sub_invokes: &[],
        },
    }]);
}

/// Back to the fixture's permissive mode so the next setup step can run.
fn restore_all_auths(f: &Fixture) {
    f.env.mock_all_auths();
}

/// The three fund-moving entrypoints, attempted as the admin and labelled by pact state.
///
/// `settle` and `close_meter` require the *seller's* signature (ARCHITECTURE §4.2), so the admin is
/// refused before any amount logic runs. `release` needs no signature at all — it is permissionless
/// by design — so it is checked for where the money goes rather than for refusal.
fn attempt_every_fund_path_as_admin(f: &Fixture, pact_id: &BytesN<32>, label: &str) {
    let admin_before = f.balance(&f.admin);
    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let escrow_before = f.escrow_balance();
    let usage_sig = f.sign_usage(pact_id, UNITS);

    admin_signs_only(f, "settle", (pact_id.clone(), CAP).into_val(&f.env));
    let settle = f.pact.try_settle(pact_id, &CAP);
    assert!(
        settle.is_err(),
        "{label}: admin settle was accepted: {settle:?}"
    );
    assert!(
        matches!(settle, Err(Err(_))),
        "{label}: admin settle expected an auth trap, got {settle:?}"
    );
    assert_eq!(f.pact.get_pact(pact_id).paid_to_seller, 0);

    admin_signs_only(
        f,
        "close_meter",
        (pact_id.clone(), UNITS, usage_sig.clone()).into_val(&f.env),
    );
    let closed = f.pact.try_close_meter(pact_id, &UNITS, &usage_sig);
    assert!(
        closed.is_err(),
        "{label}: admin close_meter was accepted: {closed:?}"
    );
    assert!(
        matches!(closed, Err(Err(_))),
        "{label}: admin close_meter expected an auth trap, got {closed:?}"
    );

    admin_signs_only(f, "release", (pact_id.clone(),).into_val(&f.env));
    let released = f.pact.try_release(pact_id);
    if let Ok(Ok(())) = &released {
        let pact = f.pact.get_pact(pact_id);
        assert_eq!(pact.paid_to_seller, 0, "{label}: release paid the seller");
        assert_eq!(
            pact.returned_to_buyer, CAP,
            "{label}: release not a full refund"
        );
    }

    assert_eq!(
        f.balance(&f.admin),
        admin_before,
        "{label}: admin balance moved"
    );
    assert_eq!(f.balance(&f.seller), seller_before, "{label}: seller paid");
    assert!(
        f.balance(&f.buyer) <= buyer_before + CAP,
        "{label}: buyer received more than the cap"
    );
    assert!(
        f.escrow_balance() == escrow_before || f.escrow_balance() == escrow_before - CAP,
        "{label}: escrow moved by an unexpected amount"
    );
    restore_all_auths(f);
}

#[test]
fn admin_cannot_settle_a_funded_pact_with_only_its_own_signature() {
    let f = funded_admin();
    let pact_id = f.open(1);
    attempt_every_fund_path_as_admin(&f, &pact_id, "Funded");
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn admin_cannot_settle_an_allowed_pact_with_only_its_own_signature() {
    let f = funded_admin();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    attempt_every_fund_path_as_admin(&f, &pact_id, "Allowed");
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn admin_cannot_settle_a_denied_pact_with_only_its_own_signature() {
    let f = funded_admin();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Denied);
    attempt_every_fund_path_as_admin(&f, &pact_id, "Denied");
    // Denied is releasable without any signature, so the pact may have ended — but only as a full
    // refund to the buyer, which is what the helper asserts.
    let pact = f.pact.get_pact(&pact_id);
    assert!(matches!(
        pact.state,
        PactState::Denied | PactState::Released
    ));
    assert_eq!(pact.paid_to_seller, 0);
}

#[test]
fn admin_cannot_close_a_metered_pact_with_only_its_own_signature() {
    let f = funded_admin();
    let pact_id = f.pact.open(&f.metered_params(1));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    attempt_every_fund_path_as_admin(&f, &pact_id, "Metered");

    // The metered pact is untouched: `release` refuses it before the settle deadline because a
    // metered close is the seller's to make, and the admin is not the seller.
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn admin_release_of_an_expired_pact_pays_the_buyer_and_nothing_to_the_admin() {
    let f = funded_admin();
    let pact_id = f.open(1);
    f.advance_to(AFTER_SETTLE);
    let admin_before = f.balance(&f.admin);
    let buyer_before = f.balance(&f.buyer);

    admin_signs_only(&f, "release", (pact_id.clone(),).into_val(&f.env));
    f.pact.release(&pact_id);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(f.balance(&f.buyer), buyer_before + CAP, "not 100% to buyer");
    assert_eq!(f.balance(&f.admin), admin_before, "admin took a cut");
    assert_eq!(f.balance(&f.seller), 0);
    assert_eq!(f.escrow_balance(), 0);
    restore_all_auths(&f);
}

#[test]
fn a_second_release_after_the_admin_one_changes_no_balance() {
    let f = funded_admin();
    let pact_id = f.open(1);
    f.advance_to(AFTER_SETTLE);
    f.pact.release(&pact_id);
    let admin_before = f.balance(&f.admin);

    // Terminal state: the retry is refused rather than paying the buyer (or the admin) twice.
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::InvalidState)));
    assert_eq!(f.balance(&f.admin), admin_before);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn a_rotated_verifier_key_does_not_let_the_admin_forge_a_verdict_for_an_open_pact() {
    let f = funded_admin();
    let pact_id = f.open(1);

    // The admin rotates the verifier to a key it controls, then tries to authorize a payout.
    let admin_key = signing_key(13);
    f.pact.set_verifier(&public_key(&f.env, &admin_key));
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let forged = f.sign_with(&admin_key, &attestation);

    admin_signs_only(
        &f,
        "record_verdict",
        (attestation.clone(), forged.clone()).into_val(&f.env),
    );
    let attempt = f.pact.try_record_verdict(&pact_id, &attestation, &forged);
    assert!(
        attempt.is_err(),
        "the admin forged an Allowed verdict for an open pact"
    );
    // `ed25519_verify` traps on a bad signature instead of returning `BadSignature` (errors.rs #12),
    // so the refusal is a host abort, not a typed error.
    assert!(
        matches!(attempt, Err(Err(_))),
        "expected a signature trap, got {attempt:?}"
    );

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(
        pact.state,
        PactState::Funded,
        "rotation affected an open pact"
    );
    assert_eq!(pact.envelope_hash, None);
    assert_eq!(f.balance(&f.admin), FUNDS);
    assert_eq!(f.escrow_balance(), CAP);
    restore_all_auths(&f);
}

#[test]
fn the_key_a_pact_was_opened_with_remains_the_only_verdict_authority_for_it() {
    // Positive control for the test above: the failure was the key, not the window or the state.
    let f = funded_admin();
    let pact_id = f.open(1);
    let admin_key = signing_key(13);
    f.pact.set_verifier(&public_key(&f.env, &admin_key));

    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.balance(&f.admin), FUNDS);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn a_pact_opened_after_the_rotation_follows_only_the_new_key() {
    // Rotation is forward-only: the new key rules new pacts and the old key rules old ones, so an
    // admin-chosen verifier cannot reach back into escrow that predates it.
    let f = funded_admin();
    let before = f.open(1);
    let admin_key = signing_key(13);
    f.pact.set_verifier(&public_key(&f.env, &admin_key));
    let after = f.open(2);

    let old_key_attestation = f.attestation(&after, Verdict::Allow, CAP);
    let signed_by_old = f.sign(&old_key_attestation);
    let rejected = f
        .pact
        .try_record_verdict(&after, &old_key_attestation, &signed_by_old);
    assert!(
        matches!(rejected, Err(Err(_))),
        "the retired key still authorized a new pact: {rejected:?}"
    );
    assert_eq!(f.pact.get_pact(&after).state, PactState::Funded);
    assert_eq!(f.balance(&f.admin), FUNDS);

    let attestation = f.attestation(&after, Verdict::Allow, CAP);
    let signed_by_new = f.sign_with(&admin_key, &attestation);
    f.pact.record_verdict(&after, &attestation, &signed_by_new);
    assert_eq!(f.pact.get_pact(&after).state, PactState::Allowed);

    // Neither key can retroactively change the pact opened before the rotation, which is already
    // terminal-bound to the old verifier.
    let for_before = f.attestation(&before, Verdict::Allow, CAP);
    let by_new = f.sign_with(&admin_key, &for_before);
    assert!(matches!(
        f.pact.try_record_verdict(&before, &for_before, &by_new),
        Err(Err(_))
    ));
}

#[test]
fn the_admin_moves_funds_only_by_being_a_party_never_by_being_the_admin() {
    // Rule #1 is about admin-only power. When the admin is also the seller, `settle` pays it — as a
    // seller, under the seller's signature, which is the same path any seller has.
    let f = funded_admin();
    let mut params = f.params(1);
    params.seller = f.admin.clone();
    let own = f.pact.open(&params);
    f.verdict(&own, Verdict::Allow, CAP);

    // A stranger pact stays unreachable in the same breath.
    let stranger = f.open(2);
    admin_signs_only(&f, "settle", (stranger.clone(), CAP).into_val(&f.env));
    assert!(matches!(f.pact.try_settle(&stranger, &CAP), Err(Err(_))));

    admin_signs_only(&f, "settle", (own.clone(), CAP).into_val(&f.env));
    f.pact.settle(&own, &CAP);
    assert_eq!(f.balance(&f.admin), FUNDS + CAP);
    assert_eq!(f.pact.get_pact(&stranger).state, PactState::Funded);
    assert_eq!(
        f.escrow_balance(),
        CAP,
        "only the stranger's cap remains in escrow"
    );
    restore_all_auths(&f);
}

#[test]
fn admin_authorization_alone_does_not_satisfy_the_seller_or_buyer_requirement() {
    // The two remaining auth checks: `open` needs the buyer's signature and `set_verifier` the
    // admin's, so an admin signature cannot be spent on `open` and cannot be skipped on rotation.
    let f = funded_admin();
    let params = f.params(1);
    admin_signs_only(&f, "open", (params.clone(),).into_val(&f.env));
    let opened = f.pact.try_open(&params);
    assert!(
        matches!(opened, Err(Err(_))),
        "admin signature opened a pact without buyer auth: {opened:?}"
    );
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.balance(&f.admin), FUNDS);
    restore_all_auths(&f);

    // And the admin cannot rotate the verifier with a signature pinned to a different function.
    let stranger_key = signing_key(21);
    admin_signs_only(&f, "release", soroban_sdk::Vec::new(&f.env));
    assert!(matches!(
        f.pact.try_set_verifier(&public_key(&f.env, &stranger_key)),
        Err(Err(_))
    ));
    assert_eq!(
        f.pact.get_config().verifier,
        public_key(&f.env, &f.verifier),
        "verifier rotated without admin auth"
    );
}
