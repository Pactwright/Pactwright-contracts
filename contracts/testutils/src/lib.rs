//! Shared fixtures: token setup, ledger helpers, keys (ROADMAP C-09).
//!
//! `builder` holds the deterministic scenario builder (ROADMAP XC-20): environment, token, parties,
//! seeded verifier/meter keys, and the `OpenParams` / attestation / signature set that goes with them.

pub mod builder;

use soroban_sdk::Env;

/// A fresh test environment with all auths mocked. Extend in C-09.
pub fn env() -> Env {
    let env = Env::default();
    env.mock_all_auths();
    env
}
