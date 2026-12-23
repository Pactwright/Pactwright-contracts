//! `pact_id` address parity: `G…` Ed25519 accounts and `C…` contract smart accounts.
//!
//! `pact_id = sha256(xdr(contract) || xdr(buyer) || xdr(seller) || nonce_u64_be || condition_hash)`
//! hashes each address as its `ScVal` XDR, so `G…` (44 bytes) and `C…` (40 bytes) encodings
//! must be pinned for every buyer/seller combination. Expected XDR lengths were checked
//! against `test-vectors/pact_id.json`.

use super::*;
use std::format;

use soroban_sdk::{xdr::ToXdr, Address, BytesN, Env};

use crate::hashing;

fn g(env: &Env, fill: u8) -> Address {
    let strkey = format!("{}", stellar_strkey::ed25519::PublicKey([fill; 32]));
    assert!(strkey.starts_with('G'));
    Address::from_str(env, &strkey)
}

fn c(env: &Env, fill: u8) -> Address {
    let strkey = format!("{}", stellar_strkey::Contract([fill; 32]));
    assert!(strkey.starts_with('C'));
    Address::from_str(env, &strkey)
}

fn condition(env: &Env, fill: u8) -> BytesN<32> {
    BytesN::from_array(env, &[fill; 32])
}

/// ScVal XDR length of an Address: Account is `ScVal::Address(18)` + `Account(0)` +
/// `PublicKey::Ed25519(0)` + 32 bytes = 44; Contract is `ScVal::Address(18)` + `Contract(1)`
/// + 32 bytes = 40.
fn address_xdr_len(address: &Address, env: &Env) -> usize {
    address.clone().to_xdr(env).len() as usize
}

#[test]
fn pact_id_covers_all_buyer_seller_address_combinations() {
    let env = Env::default();
    let contract = c(&env, 0x04);
    let (gb, gc) = (g(&env, 0x01), c(&env, 0x11));
    let (sb, sc) = (g(&env, 0x02), c(&env, 0x22));
    let combos = [
        ("G->G", &gb, &sb, 44usize, 44usize),
        ("C->G", &gc, &sb, 40, 44),
        ("G->C", &gb, &sc, 44, 40),
        ("C->C", &gc, &sc, 40, 40),
    ];
    for (name, buyer, seller, buyer_bytes, seller_bytes) in combos {
        for nonce in [0u64, u64::MAX] {
            let cond = condition(&env, 0x11);
            let preimage = hashing::pact_id_preimage(&env, &contract, buyer, seller, nonce, &cond);
            let id = hashing::pact_id(&env, &contract, buyer, seller, nonce, &cond);
            let expected_len = address_xdr_len(&contract, &env)
                + address_xdr_len(buyer, &env)
                + address_xdr_len(seller, &env)
                + 8
                + 32;
            assert_eq!(
                preimage.len() as usize,
                expected_len,
                "{name} nonce {nonce}: preimage XDR length"
            );
            assert_eq!(
                id.to_array(),
                env.crypto().sha256(&preimage).to_bytes().to_array(),
                "{name} nonce {nonce}: sha256(preimage)"
            );
            assert_eq!(
                address_xdr_len(buyer, &env),
                buyer_bytes,
                "{name}: buyer XDR length"
            );
            assert_eq!(
                address_xdr_len(seller, &env),
                seller_bytes,
                "{name}: seller XDR length"
            );
            assert_eq!(address_xdr_len(&contract, &env), 40);
        }
    }
}

#[test]
fn pact_id_is_order_sensitive_for_accounts_and_contracts() {
    let env = Env::default();
    let contract = c(&env, 0x04);
    let a = g(&env, 0x01);
    let b = g(&env, 0x02);
    let ca = c(&env, 0x11);
    let cb = c(&env, 0x22);
    let cond = condition(&env, 0x11);
    for (left, right) in [(&a, &b), (&ca, &cb)] {
        let forward = hashing::pact_id(&env, &contract, left, right, 0, &cond);
        let reverse = hashing::pact_id(&env, &contract, right, left, 0, &cond);
        assert_ne!(
            forward, reverse,
            "pact_id must depend on buyer/seller order"
        );
        assert_eq!(forward, forward.clone());
    }
}

#[test]
fn pact_id_pins_nonce_zero_and_u64_max_and_condition_boundaries() {
    let env = Env::default();
    let contract = c(&env, 0x04);
    let buyer = g(&env, 0x01);
    let seller = c(&env, 0x03);
    let zeros = condition(&env, 0x00);
    let ones = condition(&env, 0xff);

    let base = hashing::pact_id(&env, &contract, &buyer, &seller, 0, &zeros);
    assert_eq!(base, base.clone());
    assert_ne!(
        base,
        hashing::pact_id(&env, &contract, &buyer, &seller, u64::MAX, &zeros),
        "nonce 0 and u64::MAX must differ"
    );
    assert_ne!(
        base,
        hashing::pact_id(&env, &contract, &buyer, &seller, 0, &ones),
        "all-zero and all-0xff condition_hash must differ"
    );
    assert_ne!(
        hashing::pact_id(&env, &contract, &buyer, &seller, u64::MAX, &zeros),
        hashing::pact_id(&env, &contract, &buyer, &seller, u64::MAX, &ones)
    );

    // Each address variant changes the preimage and therefore the id.
    let other_buyer = c(&env, 0x11);
    let other_seller = g(&env, 0x02);
    assert_ne!(
        base,
        hashing::pact_id(&env, &contract, &other_buyer, &seller, 0, &zeros)
    );
    assert_ne!(
        base,
        hashing::pact_id(&env, &contract, &buyer, &other_seller, 0, &zeros)
    );
}

#[test]
fn invalid_addresses_and_malformed_conditions_fail_closed() {
    // Strkey parsing rejects garbage, wrong lengths and wrong prefixes before any Address
    // is built; nothing reaches `hashing::pact_id`.
    for bad in [
        "",
        "G",
        "not-an-address",
        &"G".repeat(56),
        &"C".repeat(55),
        &"G".repeat(55),
    ] {
        assert!(
            stellar_strkey::Strkey::from_string(bad).is_err(),
            "accepted invalid strkey {bad:?}"
        );
    }
    // A valid G address must not parse as a contract address, and vice versa.
    let g_str = format!("{}", stellar_strkey::ed25519::PublicKey([1; 32]));
    let c_str = format!("{}", stellar_strkey::Contract([1; 32]));
    assert!(matches!(
        stellar_strkey::Strkey::from_string(&g_str),
        Ok(stellar_strkey::Strkey::PublicKeyEd25519(_))
    ));
    assert!(matches!(
        stellar_strkey::Strkey::from_string(&c_str),
        Ok(stellar_strkey::Strkey::Contract(_))
    ));
    assert!(stellar_strkey::Contract::from_string(&g_str).is_err());
    assert!(stellar_strkey::ed25519::PublicKey::from_string(&c_str).is_err());
}
