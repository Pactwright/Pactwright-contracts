//! Bolero property tests for the authorization matrix (ROADMAP C-103, issue #206).
//!
//! A caller is chosen from `{buyer, seller, admin, stranger}` and invokes `settle`,
//! `close_meter`, `release`, `set_verifier` or `extend_pact_ttl` with explicit `mock_auths` for
//! that caller only. Authorization succeeds exactly where ARCHITECTURE_ESSENTIALS §6 permits it:
//! seller-only for `settle`/`close_meter`, admin-only for `set_verifier`, and permissionless for
//! `release`/`extend_pact_ttl`. Every refusal fails closed and moves no funds.

use soroban_sdk::testutils::{MockAuth, MockAuthInvoke};
use soroban_sdk::{Address, IntoVal};

use super::*;
use crate::{Error, PactState, Verdict};

const ITERATIONS: usize = 40;

#[derive(Clone, Copy, Debug)]
enum Caller {
    Buyer,
    Seller,
    Admin,
    Stranger,
}

fn caller_address<'a>(caller: Caller, f: &'a Fixture, stranger: &'a Address) -> &'a Address {
    match caller {
        Caller::Buyer => &f.buyer,
        Caller::Seller => &f.seller,
        Caller::Admin => &f.admin,
        Caller::Stranger => stranger,
    }
}

type TryResult =
    Result<Result<(), soroban_sdk::ConversionError>, Result<Error, soroban_sdk::InvokeError>>;

fn settle_as(f: &Fixture, caller: &Address, pact_id: &BytesN<32>, actual: i128) -> TryResult {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "settle",
            args: (pact_id.clone(), actual).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    let out = f.pact.try_settle(pact_id, &actual);
    f.env.mock_all_auths();
    out
}

fn close_meter_as(
    f: &Fixture,
    caller: &Address,
    pact_id: &BytesN<32>,
    units: u32,
    signature: &BytesN<64>,
) -> TryResult {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "close_meter",
            args: (pact_id.clone(), units, signature.clone()).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    let out = f.pact.try_close_meter(pact_id, &units, signature);
    f.env.mock_all_auths();
    out
}

fn release_as(f: &Fixture, caller: &Address, pact_id: &BytesN<32>) -> TryResult {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "release",
            args: (pact_id.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    let out = f.pact.try_release(pact_id);
    f.env.mock_all_auths();
    out
}

fn set_verifier_as(f: &Fixture, caller: &Address, key: &BytesN<32>) -> TryResult {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "set_verifier",
            args: (key.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    let out = f.pact.try_set_verifier(key);
    f.env.mock_all_auths();
    out
}

fn extend_ttl_as(f: &Fixture, caller: &Address, pact_id: &BytesN<32>) -> TryResult {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name: "extend_pact_ttl",
            args: (pact_id.clone(),).into_val(&f.env),
            sub_invokes: &[],
        },
    }]);
    let out = f.pact.try_extend_pact_ttl(pact_id);
    f.env.mock_all_auths();
    out
}

fn balances(f: &Fixture) -> (i128, i128, i128, i128) {
    (
        f.balance(&f.buyer),
        f.balance(&f.seller),
        f.balance(&f.admin),
        f.escrow_balance(),
    )
}

/// Random caller × entrypoint: authorization succeeds only for the permitted principal, and every
/// refusal leaves the pact and balances unchanged.
#[test]
fn fuzz_auth_matrix_settle_close_meter_release_set_verifier_extend() {
    bolero::check!()
        .with_type::<(u8, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(action_raw, caller_raw)| {
            let f = Fixture::new();
            let stranger = Address::generate(&f.env);
            let caller = match caller_raw % 4 {
                0 => Caller::Buyer,
                1 => Caller::Seller,
                2 => Caller::Admin,
                _ => Caller::Stranger,
            };
            let address = caller_address(caller, &f, &stranger);
            let before = balances(&f);

            match action_raw % 5 {
                // settle: seller only.
                0 => {
                    let pact_id = f.open(1);
                    f.verdict(&pact_id, Verdict::Allow, CAP);
                    let before = balances(&f);
                    let result = settle_as(&f, address, &pact_id, CAP);
                    if matches!(caller, Caller::Seller) {
                        assert!(result.is_ok(), "seller settle failed: {result:?}");
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                        assert_eq!(f.balance(&f.seller), before.1 + CAP);
                        assert_eq!(f.escrow_balance(), before.3 - CAP);
                    } else {
                        assert!(result.is_err(), "non-seller settle accepted: {caller:?}");
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
                        assert_eq!(balances(&f), before);
                    }
                }
                // close_meter: seller only.
                1 => {
                    let pact_id = f.pact.open(&f.metered_params(1));
                    let units = 1u32;
                    let signature = f.sign_usage(&pact_id, units);
                    let before = balances(&f);
                    let result = close_meter_as(&f, address, &pact_id, units, &signature);
                    if matches!(caller, Caller::Seller) {
                        assert!(result.is_ok(), "seller close_meter failed: {result:?}");
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                        assert_eq!(f.balance(&f.seller), before.1 + 1_000);
                    } else {
                        assert!(
                            result.is_err(),
                            "non-seller close_meter accepted: {caller:?}"
                        );
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                        assert_eq!(balances(&f), before);
                    }
                }
                // release: permissionless, always refunds the buyer.
                2 => {
                    let pact_id = f.open(1);
                    f.verdict(&pact_id, Verdict::Deny, 0);
                    let before = balances(&f);
                    let result = release_as(&f, address, &pact_id);
                    assert!(result.is_ok(), "release failed for {caller:?}: {result:?}");
                    let pact = f.pact.get_pact(&pact_id);
                    assert_eq!(pact.state, PactState::Released);
                    assert_eq!(pact.returned_to_buyer, CAP);
                    assert_eq!(pact.paid_to_seller, 0);
                    assert_eq!(f.balance(&f.buyer), before.0 + CAP);
                    assert_eq!(f.balance(&f.seller), before.1);
                    assert_eq!(f.balance(&f.admin), before.2);
                    assert_eq!(f.escrow_balance(), before.3 - CAP);
                }
                // set_verifier: admin only.
                3 => {
                    let new_key = public_key(&f.env, &signing_key(8));
                    let before_config = f.pact.get_config();
                    let result = set_verifier_as(&f, address, &new_key);
                    if matches!(caller, Caller::Admin) {
                        assert!(result.is_ok(), "admin set_verifier failed: {result:?}");
                        assert_eq!(f.pact.get_config().verifier, new_key);
                    } else {
                        assert!(
                            result.is_err(),
                            "non-admin set_verifier accepted: {caller:?}"
                        );
                        assert_eq!(f.pact.get_config(), before_config);
                    }
                    assert_eq!(balances(&f), before);
                }
                // extend_pact_ttl: permissionless, no funds move.
                _ => {
                    let pact_id = f.open(1);
                    let before = balances(&f);
                    let result = extend_ttl_as(&f, address, &pact_id);
                    assert!(result.is_ok(), "extend_pact_ttl failed: {result:?}");
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                    assert_eq!(balances(&f), before);
                }
            }
        });
}

/// Edge case: a stranger calling `release` on an expired pact succeeds and pays the buyer.
#[test]
fn fuzz_auth_matrix_stranger_release_on_expired_pact_pays_buyer() {
    let f = Fixture::new();
    let stranger = Address::generate(&f.env);
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    let buyer_before = f.balance(&f.buyer);
    let stranger_before = f.balance(&stranger);

    assert!(release_as(&f, &stranger, &pact_id).is_ok());
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(f.balance(&f.buyer), buyer_before + CAP);
    assert_eq!(f.balance(&stranger), stranger_before);
}

/// Edge case: a buyer calling `settle` on an `Allowed` pact fails closed and moves no funds.
#[test]
fn fuzz_auth_matrix_buyer_settle_on_allowed_pact_fails() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    let before = balances(&f);

    let result = settle_as(&f, &f.buyer, &pact_id, CAP);
    assert!(
        matches!(result, Err(Err(_))),
        "buyer settle was accepted: {result:?}"
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(balances(&f), before);
}

/// Negative: admin and stranger cannot settle, close a meter, or rotate the verifier even on
/// otherwise valid pacts, and the escalation attempts fail closed.
#[test]
fn fuzz_auth_matrix_unauthorized_callers_fail_closed() {
    let f = Fixture::new();
    let stranger = Address::generate(&f.env);
    let new_key = public_key(&f.env, &signing_key(9));

    for caller in [&f.admin, &stranger] {
        let settle_pact = f.open(10 + if caller == &f.admin { 0 } else { 1 });
        f.verdict(&settle_pact, Verdict::Allow, CAP);
        let before = balances(&f);
        assert!(settle_as(&f, caller, &settle_pact, CAP).is_err());
        assert_eq!(f.pact.get_pact(&settle_pact).state, PactState::Allowed);
        assert_eq!(balances(&f), before);

        let meter_pact = f
            .pact
            .open(&f.metered_params(20 + if caller == &f.admin { 0 } else { 1 }));
        let signature = f.sign_usage(&meter_pact, 1);
        let before = balances(&f);
        assert!(close_meter_as(&f, caller, &meter_pact, 1, &signature).is_err());
        assert_eq!(f.pact.get_pact(&meter_pact).state, PactState::Funded);
        assert_eq!(balances(&f), before);
    }

    let before_config = f.pact.get_config();
    assert!(set_verifier_as(&f, &f.seller, &new_key).is_err());
    assert!(set_verifier_as(&f, &f.buyer, &new_key).is_err());
    assert!(set_verifier_as(&f, &stranger, &new_key).is_err());
    assert_eq!(f.pact.get_config(), before_config);
}
