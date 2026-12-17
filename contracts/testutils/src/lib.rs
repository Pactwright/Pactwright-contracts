//! Shared fixtures for the Pactwright contract suites: a test environment, ledger and key helpers,
//! and the deterministic scenario builder (ROADMAP C-09, XC-20).
//!
//! Two pieces, and one place to start:
//!
//! - [`env`] — a Soroban [`Env`](soroban_sdk::Env) with every authorization mocked, for a test that
//!   drives the contract directly.
//! - [`builder`] — [`PactFixtureBuilder`](builder::PactFixtureBuilder), which stands up the whole
//!   scene at once: environment, test token, issuer/admin/buyer/seller, seeded verifier and meter
//!   keys, and the `OpenParams`, attestation and signatures that go with them. Its deadlines are
//!   overridable independently, so a rejection test can ask for a pact whose `verdict_deadline` is
//!   past `settle_deadline` without clamping anything to stay legal.
//!
//! A test that only needs a scenario reads it like this:
//!
//! ```
//! use pactwright_testutils::builder::{PactFixtureBuilder, START_LEDGER};
//!
//! let fx = PactFixtureBuilder::new().cap(25_000_000);
//! let params = fx.open_params();
//!
//! assert_eq!(params.cap, 25_000_000);
//! assert_eq!(fx.now(), START_LEDGER);
//! assert!(params.verdict_deadline < params.settle_deadline);
//! ```
//!
//! Amounts are stroops, as everywhere else in the contracts: `25_000_000` is 2.5 tokens at the 7
//! decimals the test token and USDC both use
//! ([`docs/GLOSSARY.md`](https://github.com/Pactwright/Pactwright-contracts/blob/main/docs/GLOSSARY.md)).
//! Deadlines are ledger numbers, not times, because the builder moves the ledger itself rather than
//! waiting on a network.
//!
//! Nothing here deploys the pact contract: a suite that needs the real deployment registers
//! `pactwright_pact::Contract` in its own test, so the fixture stays usable by the unit, edge and
//! budget suites alike without pulling a deploy into each of them.

pub mod builder;

use soroban_sdk::Env;

/// A fresh test environment with every authorization mocked.
///
/// Use it for a test that calls one entrypoint and checks what it did, leaving the parties free to
/// be any address; use [`builder::PactFixtureBuilder`] when the test needs a funded token, named
/// parties and a matching attestation. The mock covers authorization only: transfers, ledger reads
/// and `ed25519_verify` all run for real, so an assertion about a balance or a signature here means
/// the same thing it means on a network.
///
/// ```
/// use soroban_sdk::{
///     testutils::Address as _,
///     token::{Client as TokenClient, StellarAssetClient},
///     Address,
/// };
///
/// let env = pactwright_testutils::env();
/// let issuer = Address::generate(&env);
/// let buyer = Address::generate(&env);
/// let token = env.register_stellar_asset_contract_v2(issuer.clone()).address();
///
/// StellarAssetClient::new(&env, &token).mint(&buyer, &25_000_000);
///
/// // The mint moved real stroops, and no signer was needed for the issuer's authorization.
/// assert_eq!(TokenClient::new(&env, &token).balance(&buyer), 25_000_000);
/// ```
pub fn env() -> Env {
    let env = Env::default();
    env.mock_all_auths();
    env
}
