//! Constructor parameter validation and `get_config` / `set_verifier` immutability checks
//! (ROADMAP C-30, issue #143).
//!
//! `admin::init` stores the only configuration record. These tests pin its input guards and prove
//! that rotating the verifier leaves every other field untouched.

use std::panic::{catch_unwind, AssertUnwindSafe};

use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    IntoVal,
};

use super::*;
use crate::{Config, Error};

/// A fresh environment with mocked auth and the deterministic verifier key seed 7.
fn setup() -> (Env, Address, Address, BytesN<32>) {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let token = env
        .register_stellar_asset_contract_v2(Address::generate(&env))
        .address();
    let verifier = public_key(&env, &signing_key(7));
    (env, admin, token, verifier)
}

fn deploy(
    env: &Env,
    admin: &Address,
    token: &Address,
    verifier: &BytesN<32>,
    max_pact_ledgers: u32,
) -> PactContractClient<'static> {
    let id = env.register(
        PactContract,
        (
            admin.clone(),
            token.clone(),
            verifier.clone(),
            max_pact_ledgers,
        ),
    );
    PactContractClient::new(env, &id)
}

fn assert_config(
    config: &Config,
    admin: &Address,
    token: &Address,
    verifier: &BytesN<32>,
    max_pact_ledgers: u32,
) {
    assert_eq!(config.admin, *admin, "admin");
    assert_eq!(config.token, *token, "token");
    assert_eq!(config.verifier, *verifier, "verifier");
    assert_eq!(
        config.max_pact_ledgers, max_pact_ledgers,
        "max_pact_ledgers"
    );
}

#[test]
fn valid_contract_initialization_stores_exact_config() {
    let (env, admin, token, verifier) = setup();
    let pact = deploy(&env, &admin, &token, &verifier, MAX_PACT_LEDGERS);

    let config = pact.get_config();
    assert_config(&config, &admin, &token, &verifier, MAX_PACT_LEDGERS);
    assert_eq!(config.admin, pact.get_config().admin);
    assert_eq!(config.token, pact.get_config().token);
    assert_eq!(config.verifier, pact.get_config().verifier);
}

#[test]
fn constructor_rejects_zero_max_pact_ledgers() {
    let (env, admin, token, verifier) = setup();
    let attempt = catch_unwind(AssertUnwindSafe(|| {
        env.register(
            PactContract,
            (admin.clone(), token.clone(), verifier.clone(), 0u32),
        )
    }));
    assert!(
        attempt.is_err(),
        "constructor accepted max_pact_ledgers == 0: {attempt:?}"
    );

    // Fail closed: the same environment still deploys a valid configuration, which proves the
    // rejection was the zero bound rather than a broken environment.
    let valid = deploy(&env, &admin, &token, &verifier, MAX_PACT_LEDGERS);
    assert_config(
        &valid.get_config(),
        &admin,
        &token,
        &verifier,
        MAX_PACT_LEDGERS,
    );
}

#[test]
fn constructor_accepts_minimum_positive_max_pact_ledgers() {
    let (env, admin, token, verifier) = setup();
    let pact = deploy(&env, &admin, &token, &verifier, 1);

    let config = pact.get_config();
    assert_config(&config, &admin, &token, &verifier, 1);
    assert_eq!(config.max_pact_ledgers, 1);
    assert!(config.max_pact_ledgers > 0);
}

#[test]
fn constructor_accepts_max_pact_ledgers_u32_max() {
    let (env, admin, token, verifier) = setup();
    let pact = deploy(&env, &admin, &token, &verifier, u32::MAX);

    let config = pact.get_config();
    assert_config(&config, &admin, &token, &verifier, u32::MAX);
    assert_eq!(config.max_pact_ledgers, u32::MAX);
}

#[test]
fn set_verifier_updates_only_the_verifier() {
    let (env, admin, token, verifier) = setup();
    let pact = deploy(&env, &admin, &token, &verifier, MAX_PACT_LEDGERS);
    let before = pact.get_config();
    let new_verifier = public_key(&env, &signing_key(13));
    assert_ne!(new_verifier, before.verifier);

    env.mock_auths(&[MockAuth {
        address: &admin,
        invoke: &MockAuthInvoke {
            contract: &pact.address,
            fn_name: "set_verifier",
            args: (new_verifier.clone(),).into_val(&env),
            sub_invokes: &[],
        },
    }]);
    pact.set_verifier(&new_verifier);

    let after = pact.get_config();
    assert_eq!(after.verifier, new_verifier, "verifier did not rotate");
    assert_ne!(after.verifier, before.verifier);
    assert_eq!(after.admin, before.admin, "admin changed");
    assert_eq!(after.admin, admin);
    assert_eq!(after.token, before.token, "token changed");
    assert_eq!(after.token, token);
    assert_eq!(
        after.max_pact_ledgers, before.max_pact_ledgers,
        "max_pact_ledgers changed"
    );
    assert_eq!(after.max_pact_ledgers, MAX_PACT_LEDGERS);
}

#[test]
fn get_pact_on_a_fresh_deployment_reports_pact_not_found() {
    let (env, admin, token, verifier) = setup();
    let pact = deploy(&env, &admin, &token, &verifier, MAX_PACT_LEDGERS);

    let unused = BytesN::from_array(&env, &[0xab; 32]);
    assert_eq!(pact.try_get_pact(&unused), Err(Ok(Error::PactNotFound)));
    assert_eq!(
        pact.try_get_pact(&BytesN::from_array(&env, &[0u8; 32])),
        Err(Ok(Error::PactNotFound))
    );
    // The fresh deployment's config is still readable.
    assert_config(
        &pact.get_config(),
        &admin,
        &token,
        &verifier,
        MAX_PACT_LEDGERS,
    );
}
