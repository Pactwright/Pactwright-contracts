//! Storage footprint growth fuzzer (ROADMAP C-57, #201).
//!
//! `ARCHITECTURE_ESSENTIALS §4` forbids unbounded data in instance storage. These tests open up
//! to 50 pacts, transition them to terminal states, and verify that:
//! - instance storage only ever holds `DataKey::Config`,
//! - every pact record lives in persistent storage (`DataKey::Pact(pact_id)`),
//! - `open` storage I/O (`memory_read_entries`, `write_entries`, `write_bytes`, `disk_read_bytes`,
//!   `contract_events_size_bytes`) has 0% growth between the 1st and 50th pact, and CPU cost
//!   remains sub-linear (no O(N) instance-storage deserialization), and
//! - invalid inputs fail closed without creating any storage entries.

use soroban_sdk::BytesN;

use super::*;
use crate::{hashing, storage::DataKey, Config, Error, PactState, Silence, Verdict};

const BOLERO_ITERATIONS: usize = 10;

fn reset_budget(env: &Env) {
    env.cost_estimate().budget().reset_default();
}

fn assert_instance_has_only_config(f: &Fixture, pact_id: &BytesN<32>) {
    f.env.as_contract(&f.pact.address, || {
        assert!(
            f.env.storage().instance().has(&DataKey::Config),
            "instance storage must hold Config"
        );
        let cfg: Config = f
            .env
            .storage()
            .instance()
            .get(&DataKey::Config)
            .expect("Config readable from instance storage");
        assert_eq!(cfg.admin, f.admin);
        assert_eq!(cfg.token, f.token.address);
        assert!(
            !f.env
                .storage()
                .instance()
                .has(&DataKey::Pact(pact_id.clone())),
            "pact record must never be stored in instance storage"
        );
        assert!(
            f.env
                .storage()
                .persistent()
                .has(&DataKey::Pact(pact_id.clone())),
            "pact record must be stored in persistent storage"
        );
    });
}

fn assert_pact_absent_everywhere(f: &Fixture, pact_id: &BytesN<32>) {
    f.env.as_contract(&f.pact.address, || {
        assert!(f.env.storage().instance().has(&DataKey::Config));
        assert!(!f
            .env
            .storage()
            .instance()
            .has(&DataKey::Pact(pact_id.clone())));
        assert!(!f
            .env
            .storage()
            .persistent()
            .has(&DataKey::Pact(pact_id.clone())));
    });
}

/// Opens N random pacts (1..=50), transitions each to a terminal state along a random valid
/// lifecycle path, and verifies instance storage only holds `Config` while every pact lives in
/// persistent storage.
#[test]
fn fuzz_storage_bounds_random_pacts_to_terminal_states() {
    bolero::check!()
        .with_type::<(u8, u64, [u8; 50])>()
        .with_iterations(BOLERO_ITERATIONS)
        .for_each(|&(count_raw, base_nonce, paths)| {
            let f = Fixture::new();
            let n = 1 + (count_raw % 50) as usize;
            let mut pact_ids = std::vec::Vec::with_capacity(n);

            for (i, &path_byte) in paths.iter().take(n).enumerate() {
                let nonce = base_nonce.wrapping_add(i as u64);
                let mut params = if path_byte % 4 == 3 {
                    f.metered_params(nonce)
                } else {
                    f.params(nonce)
                };
                // Keep total escrow across 50 pacts well within `FUNDS = 100 * CAP`.
                params.cap = CAP / 2 + i128::from(path_byte % 100);
                if path_byte % 4 == 1 {
                    params.silence = Silence::Pay;
                }

                let pact_id = f.pact.open(&params);
                assert_instance_has_only_config(&f, &pact_id);

                match path_byte % 4 {
                    0 => {
                        let amount = params.cap;
                        f.verdict(&pact_id, Verdict::Allow, amount);
                        f.pact.settle(&pact_id, &amount);
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                    }
                    1 => {
                        // Silence::Pay after verdict_deadline -> settle without verdict.
                        f.advance_to(params.verdict_deadline + 1);
                        f.pact.settle(&pact_id, &params.cap);
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                        // Reset ledger back to START_LEDGER so subsequent opens have valid deadlines.
                        f.advance_to(START_LEDGER);
                    }
                    2 => {
                        f.verdict(&pact_id, Verdict::Deny, 0);
                        f.pact.release(&pact_id);
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
                    }
                    _ => {
                        let units = 10u32 + u32::from(path_byte % 20);
                        let sig = f.sign_usage(&pact_id, units);
                        f.pact.close_meter(&pact_id, &units, &sig);
                        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                    }
                }

                assert_instance_has_only_config(&f, &pact_id);
                pact_ids.push(pact_id);
            }

            // Re-verify all N pacts remain in persistent storage and never in instance storage.
            for pact_id in &pact_ids {
                assert_instance_has_only_config(&f, pact_id);
            }
        });
}

/// Opening 50 pacts sequentially must not cause linear growth in storage I/O or CPU cost:
/// `memory_read_entries`, `write_entries`, `write_bytes`, and `contract_events_size_bytes` are
/// identical on the 1st and 50th `open`, `disk_read_bytes` does not grow, and CPU stays
/// sub-linear (note: `soroban-env-host` test recording mode adds ~3.4k CPU/entry for its
/// in-memory `MeteredOrdMap`, so 50th CPU is ~1.45x 1st rather than 50x).
#[test]
fn fuzz_storage_bounds_50th_open_constant_io_and_bounded_cpu() {
    let f = Fixture::new();
    let mut first_cpu = 0u64;
    let mut first_res = None;
    let mut fiftieth_cpu = 0u64;
    let mut fiftieth_res = None;

    for i in 1u64..=50 {
        let mut params = f.params(i);
        // 50 * (CAP / 2) = 25 * CAP <= FUNDS (100 * CAP).
        params.cap = CAP / 2;

        reset_budget(&f.env);
        let pact_id = f.pact.open(&params);
        let cpu = f.env.cost_estimate().budget().cpu_instruction_cost();
        let res = f.env.cost_estimate().resources();

        if i == 1 {
            first_cpu = cpu;
            first_res = Some(res);
        } else if i == 50 {
            fiftieth_cpu = cpu;
            fiftieth_res = Some(res);
        }

        assert_instance_has_only_config(&f, &pact_id);
    }

    let first_res = first_res.unwrap();
    let fiftieth_res = fiftieth_res.unwrap();

    // Storage footprint I/O is 100% constant between 1st and 50th open.
    assert_eq!(
        fiftieth_res.memory_read_entries,
        first_res.memory_read_entries
    );
    assert_eq!(fiftieth_res.write_entries, first_res.write_entries);
    assert_eq!(fiftieth_res.write_bytes, first_res.write_bytes);
    assert_eq!(
        fiftieth_res.contract_events_size_bytes,
        first_res.contract_events_size_bytes
    );
    assert!(
        fiftieth_res.disk_read_bytes <= first_res.disk_read_bytes,
        "disk_read_bytes grew from {} to {}",
        first_res.disk_read_bytes,
        fiftieth_res.disk_read_bytes
    );

    // CPU remains sub-linear (< 2x across 50 pacts, vs O(N) instance-storage growth).
    assert!(first_cpu > 0);
    assert!(
        fiftieth_cpu < first_cpu * 2,
        "50th open CPU ({fiftieth_cpu}) grew >= 2x from 1st open CPU ({first_cpu})"
    );
}

/// Invalid inputs fail closed and never pollute instance or persistent storage.
#[test]
fn fuzz_storage_bounds_invalid_inputs_fail_closed() {
    bolero::check!()
        .with_type::<(u64, i64)>()
        .with_iterations(BOLERO_ITERATIONS)
        .for_each(|&(nonce, bad_cap)| {
            let f = Fixture::new();

            // 1. Non-positive cap fails closed without creating any pact entry.
            let mut params = f.params(nonce);
            params.cap = if bad_cap > 0 {
                -(bad_cap as i128)
            } else {
                bad_cap as i128
            };
            let expected_id = hashing::pact_id(
                &f.env,
                &f.pact.address,
                &params.buyer,
                &params.seller,
                params.nonce,
                &params.condition_hash,
            );
            assert_eq!(f.pact.try_open(&params), Err(Ok(Error::InvalidAmount)));
            assert_pact_absent_everywhere(&f, &expected_id);

            // 2. Inverted deadlines fail closed.
            let mut bad_deadlines = f.params(nonce.wrapping_add(1));
            bad_deadlines.verdict_deadline = bad_deadlines.settle_deadline;
            let expected_id_2 = hashing::pact_id(
                &f.env,
                &f.pact.address,
                &bad_deadlines.buyer,
                &bad_deadlines.seller,
                bad_deadlines.nonce,
                &bad_deadlines.condition_hash,
            );
            assert_eq!(
                f.pact.try_open(&bad_deadlines),
                Err(Ok(Error::BadDeadlines))
            );
            assert_pact_absent_everywhere(&f, &expected_id_2);

            // 3. Operations on a non-existent pact fail closed with PactNotFound.
            assert_eq!(
                f.pact.try_settle(&expected_id, &1),
                Err(Ok(Error::PactNotFound))
            );
            assert_eq!(
                f.pact.try_release(&expected_id),
                Err(Ok(Error::PactNotFound))
            );
            assert_pact_absent_everywhere(&f, &expected_id);
        });
}
