//! Bolero property tests for `hashing::receipt_leaf` uniqueness and big-endian encoding (#199).

use soroban_sdk::{Bytes, BytesN, Env};

use crate::hashing;

const ITERATIONS: usize = 200;

/// Every single-field mutation (including +1 stroop on `to_seller`/`to_buyer` and +1 on `ledger`)
/// across all four transition types (`1..=4`) must change the resulting 32-byte SHA-256 leaf
/// hash, and the output must match the big-endian canonical preimage.
#[test]
fn fuzz_receipt_leaf_single_field_mutation_changes_digest() {
    bolero::check!()
        .with_type::<([u8; 32], u8, i128, i128, [u8; 32], bool, u32, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(pact_raw, trans_raw, to_seller, to_buyer, env_raw, has_env, ledger, tweak)| {
                let env = Env::default();
                let pact_id = BytesN::from_array(&env, &pact_raw);
                let transition = 1 + (trans_raw % 4) as u32; // 1: Paid, 2: Settled, 3: Released, 4: Refunded

                let mut non_zero_env = env_raw;
                if non_zero_env == [0u8; 32] {
                    non_zero_env[0] = 1;
                }
                let envelope_hash = if has_env {
                    Some(BytesN::from_array(&env, &non_zero_env))
                } else {
                    None
                };

                let base = hashing::receipt_leaf(
                    &env,
                    &pact_id,
                    transition,
                    to_seller,
                    to_buyer,
                    envelope_hash.clone(),
                    ledger,
                );

                // Determinism.
                assert_eq!(
                    hashing::receipt_leaf(
                        &env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        envelope_hash.clone(),
                        ledger,
                    ),
                    base
                );

                // Big-endian round-trip verification against the canonical preimage.
                let mut preimage = Bytes::from_slice(&env, hashing::RECEIPT_DOMAIN);
                preimage.extend_from_array(&pact_raw);
                preimage.extend_from_array(&transition.to_be_bytes());
                preimage.extend_from_array(&to_seller.to_be_bytes());
                preimage.extend_from_array(&to_buyer.to_be_bytes());
                preimage.extend_from_array(&if has_env { non_zero_env } else { [0u8; 32] });
                preimage.extend_from_array(&ledger.to_be_bytes());
                assert_eq!(env.crypto().sha256(&preimage).to_bytes(), base);

                // 1. Mutate pact_id by flipping one bit.
                let mut pact_mut = pact_raw;
                pact_mut[(tweak % 32) as usize] ^= 1u8 << (tweak % 8);
                assert_ne!(
                    hashing::receipt_leaf(
                        &env,
                        &BytesN::from_array(&env, &pact_mut),
                        transition,
                        to_seller,
                        to_buyer,
                        envelope_hash.clone(),
                        ledger,
                    ),
                    base
                );

                // 2. Mutate transition across all other valid transition types.
                for other_t in 1u32..=4 {
                    if other_t != transition {
                        assert_ne!(
                            hashing::receipt_leaf(
                                &env,
                                &pact_id,
                                other_t,
                                to_seller,
                                to_buyer,
                                envelope_hash.clone(),
                                ledger,
                            ),
                            base
                        );
                    }
                }

                // 3. Mutate to_seller by +1 stroop.
                assert_ne!(
                    hashing::receipt_leaf(
                        &env,
                        &pact_id,
                        transition,
                        to_seller.wrapping_add(1),
                        to_buyer,
                        envelope_hash.clone(),
                        ledger,
                    ),
                    base
                );

                // 4. Mutate to_buyer by +1 stroop.
                assert_ne!(
                    hashing::receipt_leaf(
                        &env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer.wrapping_add(1),
                        envelope_hash.clone(),
                        ledger,
                    ),
                    base
                );

                // 5. Mutate envelope_hash (flip a bit or toggle Some <-> None).
                let mutated_env = if has_env {
                    let mut flipped = non_zero_env;
                    flipped[(tweak % 32) as usize] ^= 1u8 << (tweak % 8);
                    Some(BytesN::from_array(&env, &flipped))
                } else {
                    Some(BytesN::from_array(&env, &non_zero_env))
                };
                assert_ne!(
                    hashing::receipt_leaf(
                        &env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        mutated_env,
                        ledger,
                    ),
                    base
                );
                if has_env {
                    assert_ne!(
                        hashing::receipt_leaf(
                            &env, &pact_id, transition, to_seller, to_buyer, None, ledger,
                        ),
                        base
                    );
                }

                // 6. Mutate ledger by +1.
                assert_ne!(
                    hashing::receipt_leaf(
                        &env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        envelope_hash,
                        ledger.wrapping_add(1),
                    ),
                    base
                );
            },
        );
}

/// Edge cases (+1 stroop, +1 ledger, all 4 transitions) and negative failure-mode checks:
/// little-endian encoding, swapped amounts, and out-of-range transitions never match a valid leaf.
#[test]
fn fuzz_receipt_leaf_edge_cases_and_negative_controls() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x42; 32]);
    let envelope = Some(BytesN::from_array(&env, &[0xaa; 32]));
    let to_seller = 12_345_678i128;
    let to_buyer = 87_654_322i128;
    let ledger = 1_000u32;

    for transition in 1u32..=4 {
        let leaf = hashing::receipt_leaf(
            &env,
            &pact_id,
            transition,
            to_seller,
            to_buyer,
            envelope.clone(),
            ledger,
        );

        // Edge case: +1 stroop on to_seller and +1 on ledger.
        assert_ne!(
            hashing::receipt_leaf(
                &env,
                &pact_id,
                transition,
                to_seller + 1,
                to_buyer,
                envelope.clone(),
                ledger,
            ),
            leaf
        );
        assert_ne!(
            hashing::receipt_leaf(
                &env,
                &pact_id,
                transition,
                to_seller,
                to_buyer,
                envelope.clone(),
                ledger + 1,
            ),
            leaf
        );

        // Negative control: little-endian encoding of integers must not match big-endian leaf.
        let mut le_preimage = Bytes::from_slice(&env, hashing::RECEIPT_DOMAIN);
        le_preimage.extend_from_array(&[0x42; 32]);
        le_preimage.extend_from_array(&transition.to_le_bytes());
        le_preimage.extend_from_array(&to_seller.to_le_bytes());
        le_preimage.extend_from_array(&to_buyer.to_le_bytes());
        le_preimage.extend_from_array(&[0xaa; 32]);
        le_preimage.extend_from_array(&ledger.to_le_bytes());
        assert_ne!(env.crypto().sha256(&le_preimage).to_bytes(), leaf);

        // Negative control: swapped to_seller / to_buyer must not match.
        assert_ne!(
            hashing::receipt_leaf(
                &env,
                &pact_id,
                transition,
                to_buyer,
                to_seller,
                envelope.clone(),
                ledger,
            ),
            leaf
        );

        // Negative control: invalid transition codes (0, 5, u32::MAX) never collide with valid ones.
        for bad_transition in [0u32, 5, u32::MAX] {
            assert_ne!(
                hashing::receipt_leaf(
                    &env,
                    &pact_id,
                    bad_transition,
                    to_seller,
                    to_buyer,
                    envelope.clone(),
                    ledger,
                ),
                leaf
            );
        }
    }
}
