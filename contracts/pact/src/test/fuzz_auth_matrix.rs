//! Seller-only vs permissionless authorization fuzzer across random caller addresses
//! (ROADMAP C-57, issue #206).
//!
//! Randomly picks a caller from `{buyer, seller, admin, stranger}` using explicit
//! `env.mock_auths(...)` for the selected caller only, and invokes `settle`, `close_meter`,
//! `release`, `set_verifier`, and `extend_pact_ttl`. Authorization succeeds iff permitted by
//! `ARCHITECTURE_ESSENTIALS.md` §6.

use soroban_sdk::{
    testutils::{Address as _, MockAuth, MockAuthInvoke},
    Address, IntoVal, Val, Vec as SVec,
};

use super::*;
use crate::PactState;

const ITERATIONS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CallerRole {
    Buyer,
    Seller,
    Admin,
    Stranger,
}

impl CallerRole {
    fn from_u8(v: u8) -> Self {
        match v % 4 {
            0 => Self::Buyer,
            1 => Self::Seller,
            2 => Self::Admin,
            _ => Self::Stranger,
        }
    }

    fn address<'a>(&self, f: &'a Fixture, stranger: &'a Address) -> &'a Address {
        match self {
            Self::Buyer => &f.buyer,
            Self::Seller => &f.seller,
            Self::Admin => &f.admin,
            Self::Stranger => stranger,
        }
    }
}

fn mock_single_caller(f: &Fixture, caller: &Address, fn_name: &'static str, args: SVec<Val>) {
    f.env.mock_auths(&[MockAuth {
        address: caller,
        invoke: &MockAuthInvoke {
            contract: &f.pact.address,
            fn_name,
            args,
            sub_invokes: &[],
        },
    }]);
}

/// Fuzzes `{buyer, seller, admin, stranger}` against `settle`, `close_meter`, `release`,
/// `set_verifier`, and `extend_pact_ttl` using explicit single-caller `mock_auths`.
#[test]
fn fuzz_auth_matrix_random_callers() {
    bolero::check!()
        .with_type::<(u8, u8, u64, u32, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(caller_raw, entry_raw, actual_raw, units_raw, key_seed)| {
                let f = Fixture::new();
                let stranger = Address::generate(&f.env);
                let role = CallerRole::from_u8(caller_raw);
                let caller = role.address(&f, &stranger);

                match entry_raw % 5 {
                    0 => {
                        // settle: seller-only on an Allowed pact.
                        let pact_id = f.open(1);
                        f.verdict(&pact_id, Verdict::Allow, CAP);
                        let actual = 1 + (actual_raw % CAP as u64) as i128;
                        let buyer_before = f.balance(&f.buyer);
                        let seller_before = f.balance(&f.seller);

                        mock_single_caller(
                            &f,
                            caller,
                            "settle",
                            (pact_id.clone(), actual).into_val(&f.env),
                        );
                        let res = f.pact.try_settle(&pact_id, &actual);

                        if role == CallerRole::Seller {
                            assert_eq!(res, Ok(Ok(())), "seller must be authorized to settle");
                            let pact = f.pact.get_pact(&pact_id);
                            assert_eq!(pact.state, PactState::Settled);
                            assert_eq!(pact.paid_to_seller, actual);
                            assert_eq!(f.balance(&f.seller), seller_before + actual);
                            assert_eq!(f.balance(&f.buyer), buyer_before + (CAP - actual));
                            assert_eq!(f.escrow_balance(), 0);
                        } else {
                            assert!(
                                matches!(res, Err(Err(_))),
                                "non-seller {role:?} must fail auth on settle, got {res:?}"
                            );
                            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
                            assert_eq!(f.balance(&f.seller), seller_before);
                            assert_eq!(f.balance(&f.buyer), buyer_before);
                            assert_eq!(f.escrow_balance(), CAP);
                        }
                    }
                    1 => {
                        // close_meter: seller-only on a Funded metered pact.
                        let pact_id = f.pact.open(&f.metered_params(1));
                        let max_units = (CAP / 1_000) as u32;
                        let units = units_raw % (max_units + 1);
                        let sig = f.sign_usage(&pact_id, units);
                        let buyer_before = f.balance(&f.buyer);
                        let seller_before = f.balance(&f.seller);

                        mock_single_caller(
                            &f,
                            caller,
                            "close_meter",
                            (pact_id.clone(), units, sig.clone()).into_val(&f.env),
                        );
                        let res = f.pact.try_close_meter(&pact_id, &units, &sig);

                        if role == CallerRole::Seller {
                            assert_eq!(res, Ok(Ok(())), "seller must be authorized to close_meter");
                            let expected = i128::from(units) * 1_000;
                            let pact = f.pact.get_pact(&pact_id);
                            assert_eq!(pact.state, PactState::Settled);
                            assert_eq!(pact.paid_to_seller, expected);
                            assert_eq!(f.balance(&f.seller), seller_before + expected);
                            assert_eq!(f.balance(&f.buyer), buyer_before + (CAP - expected));
                            assert_eq!(f.escrow_balance(), 0);
                        } else {
                            assert!(
                                matches!(res, Err(Err(_))),
                                "non-seller {role:?} must fail auth on close_meter, got {res:?}"
                            );
                            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
                            assert_eq!(f.balance(&f.seller), seller_before);
                            assert_eq!(f.balance(&f.buyer), buyer_before);
                            assert_eq!(f.escrow_balance(), CAP);
                        }
                    }
                    2 => {
                        // release: permissionless for all callers once past settle_deadline.
                        let params = f.params(1);
                        let pact_id = f.pact.open(&params);
                        f.advance_to(params.settle_deadline + 1);
                        let buyer_before = f.balance(&f.buyer);

                        mock_single_caller(
                            &f,
                            caller,
                            "release",
                            (pact_id.clone(),).into_val(&f.env),
                        );
                        let res = f.pact.try_release(&pact_id);

                        assert_eq!(
                            res,
                            Ok(Ok(())),
                            "{role:?} must succeed on expired release, got {res:?}"
                        );
                        let pact = f.pact.get_pact(&pact_id);
                        assert_eq!(pact.state, PactState::Released);
                        assert_eq!(pact.returned_to_buyer, CAP);
                        assert_eq!(pact.paid_to_seller, 0);
                        assert_eq!(f.balance(&f.buyer), buyer_before + CAP);
                        assert_eq!(f.escrow_balance(), 0);
                    }
                    3 => {
                        // set_verifier: admin-only.
                        let new_key = public_key(&f.env, &signing_key(10 + (key_seed % 200)));
                        let old_key = f.pact.get_config().verifier;

                        mock_single_caller(
                            &f,
                            caller,
                            "set_verifier",
                            (new_key.clone(),).into_val(&f.env),
                        );
                        let res = f.pact.try_set_verifier(&new_key);

                        if role == CallerRole::Admin {
                            assert_eq!(
                                res,
                                Ok(Ok(())),
                                "admin must be authorized for set_verifier"
                            );
                            assert_eq!(f.pact.get_config().verifier, new_key);
                        } else {
                            assert!(
                                matches!(res, Err(Err(_))),
                                "non-admin {role:?} must fail auth on set_verifier, got {res:?}"
                            );
                            assert_eq!(f.pact.get_config().verifier, old_key);
                        }
                    }
                    _ => {
                        // extend_pact_ttl: permissionless on non-terminal pact.
                        let pact_id = f.open(1);

                        mock_single_caller(
                            &f,
                            caller,
                            "extend_pact_ttl",
                            (pact_id.clone(),).into_val(&f.env),
                        );
                        let res = f.pact.try_extend_pact_ttl(&pact_id);
                        assert_eq!(
                            res,
                            Ok(Ok(())),
                            "{role:?} must succeed on extend_pact_ttl, got {res:?}"
                        );
                    }
                }
            },
        );
}

#[test]
fn stranger_release_on_expired_pact_succeeds_and_pays_buyer() {
    let f = Fixture::new();
    let stranger = Address::generate(&f.env);
    let params = f.params(1);
    let pact_id = f.pact.open(&params);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.advance_to(params.settle_deadline + 1);

    let buyer_before = f.balance(&f.buyer);
    let stranger_before = f.balance(&stranger);

    mock_single_caller(
        &f,
        &stranger,
        "release",
        (pact_id.clone(),).into_val(&f.env),
    );
    f.pact.release(&pact_id);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(f.balance(&f.buyer), buyer_before + CAP);
    assert_eq!(f.balance(&stranger), stranger_before);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn buyer_settle_on_allowed_pact_fails_closed() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);

    let buyer_before = f.balance(&f.buyer);
    let seller_before = f.balance(&f.seller);

    mock_single_caller(
        &f,
        &f.buyer,
        "settle",
        (pact_id.clone(), CAP).into_val(&f.env),
    );
    let res = f.pact.try_settle(&pact_id, &CAP);
    assert!(
        matches!(res, Err(Err(_))),
        "buyer settle must trap: {res:?}"
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn empty_auths_fail_closed_for_restricted_entrypoints() {
    let f = Fixture::new();
    let allowed_id = f.open(1);
    f.verdict(&allowed_id, Verdict::Allow, CAP);

    let metered_id = f.pact.open(&f.metered_params(2));
    let usage_sig = f.sign_usage(&metered_id, 1);
    let new_key = public_key(&f.env, &signing_key(42));

    f.env.mock_auths(&[]);
    assert!(matches!(f.pact.try_settle(&allowed_id, &CAP), Err(Err(_))));
    assert!(matches!(
        f.pact.try_close_meter(&metered_id, &1, &usage_sig),
        Err(Err(_))
    ));
    assert!(matches!(f.pact.try_set_verifier(&new_key), Err(Err(_))));

    // Permissionless entrypoints still succeed with zero auths.
    assert_eq!(f.pact.try_extend_pact_ttl(&allowed_id), Ok(Ok(())));
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    assert_eq!(f.pact.try_release(&allowed_id), Ok(Ok(())));
}
