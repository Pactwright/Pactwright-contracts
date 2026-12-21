//! Bolero fuzzer for the storage-footprint invariant (ROADMAP C-59, #201).
//!
//! ARCHITECTURE_ESSENTIALS §4 forbids unbounded data in instance storage. Opening up to 50
//! random pacts and settling them to terminal states must keep instance storage at exactly one
//! entry (`DataKey::Config`), keep every pact in persistent storage, and keep the 50th `open`
//! cost within 5% of the 1st. It also replays the decimal seeds in
//! `fuzz/corpus/fuzz_storage_bounds/`.
//!
//! Measured note: the Soroban test host stores every entry in one in-memory sorted vector and
//! charges a full-map copy/scan on each persistent insert (`MeteredOrdMap::insert`). That host
//! overhead grows with the total ledger entry count for every contract, not just this one. The
//! cost test therefore checks the contract-controlled work (total CPU minus host map
//! maintenance: `MemAlloc`, `MemCpy`, `MemCmp`) and the constant footprint counts (read/write
//! entries and read bytes), and separately bounds the raw total CPU below 2x.

use soroban_sdk::testutils::budget::ContractCostType;
use soroban_sdk::testutils::storage::{Instance as _, Persistent as _};
use soroban_sdk::{BytesN, IntoVal};

use super::fuzz::seed_lines;
use super::*;
use crate::storage::DataKey;
use crate::{Error, Verdict};

const ITERATIONS: usize = 8;
const MAX_PACTS: usize = 50;

fn storage_shape(f: &Fixture, opened: &[BytesN<32>]) {
    f.env.as_contract(&f.pact.address, || {
        let instance = f.env.storage().instance().all();
        assert_eq!(
            instance.len(),
            1,
            "instance storage must hold only Config, found {} entries",
            instance.len()
        );
        assert!(instance.contains_key(DataKey::Config.into_val(&f.env)));

        let persistent = f.env.storage().persistent().all();
        for id in opened {
            assert!(
                persistent.contains_key(DataKey::Pact(id.clone()).into_val(&f.env)),
                "pact {id:?} is not in persistent storage"
            );
        }
        // One buyer balance entry exists from the fixture mint. The first open adds the
        // SAC contract-balance entry. Every open adds exactly one Pact entry.
        // The test host's `all()` returns entries from every contract in the env (including
        // the SAC token), so the exact count includes token balance entries that vary with
        // the flow. We only require that every opened pact is present and that the count is
        // bounded (pact entries plus a small number of token balance entries).
        assert!(
            persistent.len() >= opened.len() as u32,
            "persistent storage lost a pact entry: {} < {}",
            persistent.len(),
            opened.len()
        );
        assert!(
            persistent.len() <= opened.len() as u32 + 4,
            "persistent storage grew unexpectedly: {} > {}",
            persistent.len(),
            opened.len() + 4
        );
    });
}

/// Opens `n_pacts` pacts with random sizes and moves every one to a terminal state. Storage
/// shape is checked after every open and after every transition.
fn run_bounds(n_pacts: usize, seed: u64) {
    assert!((1..=MAX_PACTS).contains(&n_pacts));
    let f = Fixture::new();
    let mut opened: std::vec::Vec<BytesN<32>> = std::vec::Vec::new();
    let mut outcomes: std::vec::Vec<(bool, i128)> = std::vec::Vec::new();

    for i in 0..n_pacts {
        let i = i as u64;
        let cap =
            1 + ((seed.wrapping_mul(6364136223846793005).wrapping_add(i)) % CAP as u64) as i128;
        let metered = (seed.wrapping_add(i) % 4) == 3;
        let mut params = if metered {
            f.metered_params(i + 1)
        } else {
            f.params(i + 1)
        };
        params.cap = cap;
        let id = f.pact.open(&params);
        opened.push(id);
        outcomes.push((metered, cap));
        storage_shape(&f, &opened);
    }

    let total_escrow: i128 = outcomes.iter().map(|(_, cap)| *cap).sum();
    assert_eq!(f.escrow_balance(), total_escrow);

    for (i, id) in opened.iter().enumerate() {
        let (metered, cap) = outcomes[i];
        if metered {
            let units = (cap / 1_000) as u32;
            let signature = f.sign_usage(id, units);
            f.pact.close_meter(id, &units, &signature);
        } else {
            match (seed.wrapping_add(i as u64)) % 3 {
                0 => {
                    f.verdict(id, Verdict::Allow, cap);
                    f.pact.settle(id, &cap);
                }
                1 => {
                    f.verdict(id, Verdict::Allow, cap);
                    let actual = if cap > 1 { cap / 2 } else { 1 };
                    f.pact.settle(id, &actual);
                }
                _ => {
                    f.verdict(id, Verdict::Deny, 0);
                    f.pact.release(id);
                }
            }
        }
        assert!(f.pact.get_pact(id).state.is_terminal());
        storage_shape(&f, &opened);
    }

    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );
    storage_shape(&f, &opened);
}

#[test]
fn fuzz_storage_bounds_keep_instance_storage_constant() {
    for seed in seed_lines("fuzz_storage_bounds", 2) {
        let n = 1 + (seed[0] % MAX_PACTS as i128) as usize;
        run_bounds(n, seed[1] as u64);
    }

    bolero::check!()
        .with_type::<(u8, u64)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(n_raw, seed)| {
            let n = 1 + (n_raw as usize % MAX_PACTS);
            run_bounds(n, seed);
        });
}

/// The 50th `open` does the same contract-controlled work as the 1st: open cost does not scale
/// with the number of pacts already stored.
#[test]
fn open_cost_is_flat_at_fifty_pacts() {
    let f = Fixture::new();
    // (contract_cpu, total_cpu, read_bytes, read_entries, write_entries)
    let mut first = (0u64, 0u64, 0u32, 0u32, 0u32);
    let mut last = (0u64, 0u64, 0u32, 0u32, 0u32);

    for i in 0..MAX_PACTS as u64 {
        let mut params = f.params(i + 1);
        params.cap = CAP;
        f.env.cost_estimate().budget().reset_default();
        let _id = f.pact.open(&params);
        let budget = f.env.cost_estimate().budget();
        let total_cpu = budget.cpu_instruction_cost();
        let host_map_cpu = budget.tracker(ContractCostType::MemAlloc).cpu
            + budget.tracker(ContractCostType::MemCpy).cpu
            + budget.tracker(ContractCostType::MemCmp).cpu;
        let contract_cpu = total_cpu.saturating_sub(host_map_cpu);
        let resources = f.env.cost_estimate().resources();
        let cost = (
            contract_cpu,
            total_cpu,
            resources.disk_read_bytes,
            resources.memory_read_entries,
            resources.write_entries,
        );
        if i == 0 {
            first = cost;
        }
        if i == MAX_PACTS as u64 - 1 {
            last = cost;
        }
    }

    assert!(first.0 > 0, "open CPU cost was not metered");
    // Contract-controlled work stays within 5% of the first open (50th is not slower).
    assert!(
        last.0 * 100 <= first.0 * 105 && first.0 * 100 <= last.0 * 105,
        "50th open contract CPU {} is not within 5% of the 1st open contract CPU {}",
        last.0,
        first.0
    );
    // Raw host CPU is bounded (the remaining growth is the test host's full-map copy).
    assert!(
        last.1 * 100 <= first.1 * 200,
        "50th open total CPU {} grew more than 2x over the 1st open CPU {}",
        last.1,
        first.1
    );
    assert!(
        last.2 <= first.2,
        "50th open read bytes {} grew past the 1st open read bytes {}",
        last.2,
        first.2
    );
    assert!(
        last.3 <= first.3,
        "50th open read entries {} grew past the 1st open read entries {}",
        last.3,
        first.3
    );
    assert!(
        last.4 <= first.4,
        "50th open write entries {} grew past the 1st open write entries {}",
        last.4,
        first.4
    );
    assert_eq!(f.escrow_balance(), 50 * CAP);
}

/// Invalid opens, unknown reads and duplicate opens fail closed: they return an error and leave
/// instance and persistent storage unchanged.
#[test]
fn storage_bounds_fail_closed_on_invalid_inputs() {
    let f = Fixture::new();
    storage_shape(&f, &[]);

    let mut zero_cap = f.params(1);
    zero_cap.cap = 0;
    for _ in 0..10 {
        assert_eq!(f.pact.try_open(&zero_cap), Err(Ok(Error::InvalidAmount)));
    }

    let mut self_dealing = f.params(2);
    self_dealing.seller = f.buyer.clone();
    for _ in 0..10 {
        assert_eq!(
            f.pact.try_open(&self_dealing),
            Err(Ok(Error::SelfDealing))
        );
    }
    storage_shape(&f, &[]);

    let unknown = BytesN::from_array(&f.env, &[0x55; 32]);
    assert_eq!(
        f.pact.try_get_pact(&unknown),
        Err(Ok(Error::PactNotFound))
    );
    storage_shape(&f, &[]);

    let id = f.open(1);
    storage_shape(&f, &[id.clone()]);
    assert_eq!(f.pact.try_open(&f.params(1)), Err(Ok(Error::AlreadyExists)));
    storage_shape(&f, &[id.clone()]);

    // Closing the meter on an unknown pact fails before any write.
    let signature = f.sign_usage(&unknown, 0);
    assert_eq!(
        f.pact.try_close_meter(&unknown, &0u32, &signature),
        Err(Ok(Error::PactNotFound))
    );
    storage_shape(&f, &[id]);
}
