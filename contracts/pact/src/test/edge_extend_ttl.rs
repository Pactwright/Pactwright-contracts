//! Edge tests: extend_pact_ttl across states, callers and the TTL expiry boundary (#131).

use soroban_sdk::{
    testutils::{storage::Persistent as _, MockAuth, MockAuthInvoke},
    Address, BytesN, IntoVal,
};

use super::*;
use crate::{storage::DataKey, Error, PactState, Verdict};

fn pact_ttl(f: &Fixture, pact_id: &BytesN<32>) -> u32 {
    f.env.as_contract(&f.pact.address, || {
        f.env
            .storage()
            .persistent()
            .get_ttl(&DataKey::Pact(pact_id.clone()))
    })
}

fn authorize_extend(f: &Fixture, address: &Address, pact_id: &BytesN<32>) {
    f.env.mock_auths(&[MockAuth {
        address,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "extend_pact_ttl",
            args: (pact_id.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
}

#[test]
fn extend_pact_ttl_is_permissionless_across_roles() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let outsider = Address::generate(&f.env);
    let initial_ttl = SETTLE_LEDGERS + crate::storage::GRACE_LEDGERS;
    assert_eq!(pact_ttl(&f, &pact_id), initial_ttl);

    for caller in [&f.buyer, &f.seller, &outsider] {
        authorize_extend(&f, caller, &pact_id);
        assert_eq!(f.pact.try_extend_pact_ttl(&pact_id), Ok(Ok(())));
    }

    // Even with no authorization entries at all it succeeds.
    f.env.mock_auths(&[]);
    assert_eq!(f.pact.try_extend_pact_ttl(&pact_id), Ok(Ok(())));
    f.env.mock_all_auths();

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact_ttl(&f, &pact_id), initial_ttl);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    assert_eq!(f.balance(&f.seller), 0);
}

#[test]
fn extend_pact_ttl_covers_non_terminal_states_and_rejects_terminal() {
    let f = Fixture::new();
    let funded = f.open(1);
    let allowed = f.open(2);
    f.verdict(&allowed, Verdict::Allow, CAP);
    let denied = f.open(3);
    f.verdict(&denied, Verdict::Deny, 0);
    let settled = f.open(4);
    f.verdict(&settled, Verdict::Allow, CAP);
    f.pact.settle(&settled, &CAP);
    let released = f.open(5);
    f.verdict(&released, Verdict::Deny, 0);
    f.pact.release(&released);

    let escrow_before = f.escrow_balance();
    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);

    for (pact_id, state) in [
        (&funded, PactState::Funded),
        (&allowed, PactState::Allowed),
        (&denied, PactState::Denied),
    ] {
        let before = f.pact.get_pact(pact_id);
        assert_eq!(f.pact.try_extend_pact_ttl(pact_id), Ok(Ok(())));
        let after = f.pact.get_pact(pact_id);
        assert_eq!(after, before);
        assert_eq!(after.state, state);
    }

    for pact_id in [&settled, &released] {
        let before = f.pact.get_pact(pact_id);
        assert_eq!(
            f.pact.try_extend_pact_ttl(pact_id),
            Err(Ok(Error::InvalidState))
        );
        assert_eq!(f.pact.get_pact(pact_id), before);
    }

    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
}

#[test]
fn extend_pact_ttl_fails_closed_for_unknown_pact_ids() {
    let f = Fixture::new();
    let zero_id = BytesN::from_array(&f.env, &[0u8; 32]);
    let unknown_id = BytesN::from_array(&f.env, &[9u8; 32]);
    assert_eq!(
        f.pact.try_extend_pact_ttl(&zero_id),
        Err(Ok(Error::PactNotFound))
    );
    assert_eq!(
        f.pact.try_extend_pact_ttl(&unknown_id),
        Err(Ok(Error::PactNotFound))
    );
}

#[test]
fn extend_pact_ttl_near_expiry_keeps_pact_accessible_and_is_idempotent() {
    let f = Fixture::new();
    let grace = crate::storage::GRACE_LEDGERS;
    let pact_id = f.open(1);
    let live_until = START_LEDGER + SETTLE_LEDGERS + grace;
    assert_eq!(pact_ttl(&f, &pact_id), SETTLE_LEDGERS + grace);

    let pact_before = f.pact.get_pact(&pact_id);
    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);
    let escrow_before = f.escrow_balance();

    // Back-to-back calls are idempotent: no state, balance or TTL drift.
    for _ in 0..3 {
        f.pact.extend_pact_ttl(&pact_id);
        assert_eq!(pact_ttl(&f, &pact_id), SETTLE_LEDGERS + grace);
        assert_eq!(f.pact.get_pact(&pact_id), pact_before);
        assert_eq!(f.escrow_balance(), escrow_before);
        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
    }

    // One ledger before expiry the entry is still readable and can be extended.
    f.env
        .ledger()
        .with_mut(|li| li.sequence_number = live_until - 1);
    assert_eq!(pact_ttl(&f, &pact_id), 1);
    assert_eq!(f.pact.get_pact(&pact_id), pact_before);

    f.pact.extend_pact_ttl(&pact_id);
    assert_eq!(pact_ttl(&f, &pact_id), grace);
    assert_eq!(f.pact.get_pact(&pact_id), pact_before);

    // Past the original expiry the entry remains accessible thanks to the extension.
    f.env
        .ledger()
        .with_mut(|li| li.sequence_number = live_until + 10);
    assert_eq!(f.pact.get_pact(&pact_id), pact_before);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
}
