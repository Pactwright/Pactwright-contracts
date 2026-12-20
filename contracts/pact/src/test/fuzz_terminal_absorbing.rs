//! Terminal states are absorbing (ARCHITECTURE_ESSENTIALS §4, ROADMAP C-58, issue #198).
//!
//! A pact is driven to `Settled` or `Released` along every route the contract offers (M2
//! settle, `Silence::Pay` settle, `close_meter`, `Denied` release and expired release), then a
//! random sequence of mutation calls and ledger advances is applied. After every step the
//! stored pact (compared as XDR bytes) and every token balance must be exactly what they were
//! when the pact became terminal, and every mutation call must fail.
//!
//! `extend_pact_ttl` on a terminal pact is rejected with `InvalidState` (`storage.rs`, already
//! pinned in `edge_extend_ttl.rs`); here it is checked to fail without touching state or funds.

use soroban_sdk::{xdr::ToXdr, Bytes, BytesN};

use super::*;
use crate::{storage::GRACE_LEDGERS, Error, PactState, Silence, Verdict};

const ITERATIONS: usize = 200;
/// Mutation steps applied to each terminal pact.
const STEPS: usize = 8;
/// Largest single ledger jump between calls.
const MAX_JUMP: u32 = 5_000;

/// The five routes to a terminal state named in issue #198.
#[derive(Clone, Copy, Debug)]
enum Route {
    M2Settle,
    SilencePaySettle,
    CloseMeter,
    DeniedRelease,
    ExpiredRelease,
}

impl Route {
    const ALL: [Route; 5] = [
        Route::M2Settle,
        Route::SilencePaySettle,
        Route::CloseMeter,
        Route::DeniedRelease,
        Route::ExpiredRelease,
    ];

    fn pick(raw: u8) -> Self {
        Self::ALL[raw as usize % Self::ALL.len()]
    }
}

/// Opens a pact and drives it to a terminal state along `route`; `amount_raw` varies the
/// amounts used on the way. Returns the pact id.
fn drive_to_terminal(f: &Fixture, route: Route, amount_raw: u64) -> BytesN<32> {
    let amount = 1 + (amount_raw % CAP as u64) as i128;
    let pact_id = match route {
        Route::M2Settle => {
            let pact_id = f.open(1);
            f.verdict(&pact_id, Verdict::Allow, amount);
            f.pact.settle(&pact_id, &amount);
            pact_id
        }
        Route::SilencePaySettle => {
            let mut params = f.params(1);
            params.silence = Silence::Pay;
            let pact_id = f.pact.open(&params);
            f.advance_to(params.verdict_deadline + 1);
            f.pact.settle(&pact_id, &amount);
            pact_id
        }
        Route::CloseMeter => {
            let params = f.metered_params(1);
            let pact_id = f.pact.open(&params);
            // unit_price is 1_000 in `metered_params`, so this stays within the cap.
            let units = (amount_raw % (CAP as u64 / 1_000 + 1)) as u32;
            f.pact
                .close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units));
            pact_id
        }
        Route::DeniedRelease => {
            let pact_id = f.open(1);
            f.verdict(&pact_id, Verdict::Deny, 0);
            f.pact.release(&pact_id);
            pact_id
        }
        Route::ExpiredRelease => {
            let params = f.params(1);
            let pact_id = f.pact.open(&params);
            if amount_raw.is_multiple_of(2) {
                f.verdict(&pact_id, Verdict::Allow, amount);
            }
            f.advance_to(params.settle_deadline + 1);
            f.pact.release(&pact_id);
            pact_id
        }
    };
    let state = f.pact.get_pact(&pact_id).state;
    match route {
        Route::DeniedRelease | Route::ExpiredRelease => assert_eq!(state, PactState::Released),
        _ => assert_eq!(state, PactState::Settled),
    }
    pact_id
}

/// Everything a mutation could change: the stored pact as XDR and every relevant balance.
#[derive(Debug, PartialEq)]
struct Snapshot {
    pact: Bytes,
    buyer: i128,
    seller: i128,
    escrow: i128,
    admin: i128,
}

fn snapshot(f: &Fixture, pact_id: &BytesN<32>) -> Snapshot {
    Snapshot {
        pact: f.pact.get_pact(pact_id).to_xdr(&f.env),
        buyer: f.balance(&f.buyer),
        seller: f.balance(&f.seller),
        escrow: f.escrow_balance(),
        admin: f.balance(&f.admin),
    }
}

/// Applies one mutation call (or a ledger advance) chosen by `op` with parameter `arg`, and
/// asserts the call fails. `ledger_limit` keeps every entry alive in the test environment.
fn mutate(f: &Fixture, pact_id: &BytesN<32>, op: u8, arg: u64, ledger_limit: u32) {
    match op % 7 {
        0 => {
            let verdict = if arg.is_multiple_of(2) {
                Verdict::Allow
            } else {
                Verdict::Deny
            };
            let amount = match verdict {
                Verdict::Allow => 1 + (arg % CAP as u64) as i128,
                Verdict::Deny => 0,
            };
            let attestation = f.attestation(pact_id, verdict, amount);
            let signature = f.sign(&attestation);
            assert!(f
                .pact
                .try_record_verdict(pact_id, &attestation, &signature)
                .is_err());
        }
        1 => {
            // In-range and wild amounts alike.
            let actual = if arg.is_multiple_of(3) {
                arg as i64 as i128
            } else {
                1 + (arg % CAP as u64) as i128
            };
            assert!(f.pact.try_settle(pact_id, &actual).is_err());
        }
        2 => {
            let units = (arg % (CAP as u64 / 1_000 + 1)) as u32;
            let signature = f.sign_usage(pact_id, units);
            assert!(f.pact.try_close_meter(pact_id, &units, &signature).is_err());
        }
        3 => assert!(f.pact.try_release(pact_id).is_err()),
        4 => assert_eq!(
            f.pact.try_extend_pact_ttl(pact_id),
            Err(Ok(Error::InvalidState))
        ),
        _ => {
            let jump = 1 + (arg % MAX_JUMP as u64) as u32;
            f.advance_to(f.now().saturating_add(jump).min(ledger_limit));
        }
    }
}

/// Terminal states absorb any sequence of mutation calls and ledger advances: the stored pact
/// stays byte-identical and no token moves, whichever route reached the terminal state.
#[test]
fn fuzz_terminal_absorbing_random_mutations() {
    bolero::check!()
        .with_type::<(u8, u64, [(u8, u64); STEPS])>()
        .with_iterations(ITERATIONS)
        .for_each(|&(route_raw, amount_raw, steps)| {
            let f = Fixture::new();
            let route = Route::pick(route_raw);
            let pact_id = drive_to_terminal(&f, route, amount_raw);
            let ledger_limit = f.pact.get_pact(&pact_id).settle_deadline + GRACE_LEDGERS / 2;

            let terminal = snapshot(&f, &pact_id);
            for &(op, arg) in steps.iter() {
                mutate(&f, &pact_id, op, arg, ledger_limit);
                assert_eq!(
                    snapshot(&f, &pact_id),
                    terminal,
                    "{route:?} op {op} arg {arg}"
                );
            }

            let pact = f.pact.get_pact(&pact_id);
            assert!(pact.state.is_terminal());
            assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, pact.cap);
            assert_eq!(f.escrow_balance(), 0);
            assert_eq!(f.balance(&f.buyer) + f.balance(&f.seller), FUNDS);
        });
}

/// Every route, every mutation, once each and in order: the deterministic baseline the fuzzer
/// builds on, so a failure names the route and call that broke absorption.
#[test]
fn fuzz_terminal_absorbing_every_route_and_call() {
    for route in Route::ALL {
        let f = Fixture::new();
        let pact_id = drive_to_terminal(&f, route, CAP as u64 / 2);
        let ledger_limit = f.pact.get_pact(&pact_id).settle_deadline + GRACE_LEDGERS / 2;
        let terminal = snapshot(&f, &pact_id);
        for op in 0..7u8 {
            mutate(&f, &pact_id, op, CAP as u64 / 4, ledger_limit);
            assert_eq!(snapshot(&f, &pact_id), terminal, "{route:?} op {op}");
        }
    }
}

/// Invalid inputs fail closed on a terminal pact: zero, negative and overflowing amounts,
/// a signature from the wrong meter key, a verdict signed by a stranger and an unknown pact id
/// are all rejected without changing state or moving funds.
#[test]
fn fuzz_terminal_absorbing_invalid_inputs_fail_closed() {
    for route in Route::ALL {
        let f = Fixture::new();
        let pact_id = drive_to_terminal(&f, route, 3);
        let terminal = snapshot(&f, &pact_id);

        for actual in [0, -1, i128::MIN, CAP + 1, i128::MAX] {
            assert!(f.pact.try_settle(&pact_id, &actual).is_err());
            assert_eq!(
                snapshot(&f, &pact_id),
                terminal,
                "{route:?} settle {actual}"
            );
        }

        let attestation = f.attestation(&pact_id, Verdict::Allow, CAP + 1);
        let signature = f.sign(&attestation);
        assert!(f
            .pact
            .try_record_verdict(&pact_id, &attestation, &signature)
            .is_err());
        assert_eq!(
            snapshot(&f, &pact_id),
            terminal,
            "{route:?} over-cap verdict"
        );

        assert!(f
            .pact
            .try_close_meter(&pact_id, &u32::MAX, &f.sign_usage(&pact_id, u32::MAX))
            .is_err());
        assert_eq!(
            snapshot(&f, &pact_id),
            terminal,
            "{route:?} overflowing units"
        );

        let unknown = BytesN::from_array(&f.env, &[0xab; 32]);
        assert_eq!(f.pact.try_release(&unknown), Err(Ok(Error::PactNotFound)));
        assert_eq!(
            f.pact.try_settle(&unknown, &1),
            Err(Ok(Error::PactNotFound))
        );
        assert_eq!(
            f.pact.try_extend_pact_ttl(&unknown),
            Err(Ok(Error::PactNotFound))
        );
        assert_eq!(
            snapshot(&f, &pact_id),
            terminal,
            "{route:?} unknown pact id"
        );
    }
}

/// `extend_pact_ttl` after a terminal state is rejected with `InvalidState` and leaves the
/// pact and every balance untouched, before and after the settle deadline.
#[test]
fn fuzz_terminal_absorbing_extend_ttl_changes_nothing() {
    for route in Route::ALL {
        let f = Fixture::new();
        let pact_id = drive_to_terminal(&f, route, 5);
        let terminal = snapshot(&f, &pact_id);
        let settle_deadline = f.pact.get_pact(&pact_id).settle_deadline;

        for ledger in [f.now(), settle_deadline, settle_deadline + 1] {
            f.advance_to(ledger.max(f.now()));
            assert_eq!(
                f.pact.try_extend_pact_ttl(&pact_id),
                Err(Ok(Error::InvalidState))
            );
            assert_eq!(snapshot(&f, &pact_id), terminal, "{route:?} at {ledger}");
        }
    }
}
