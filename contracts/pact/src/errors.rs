//! Contract errors. ARCHITECTURE.md §4.7. Panics only via `panic_with_error!`.

use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    AlreadyExists = 2,
    PactNotFound = 3,
    InvalidState = 4,
    InvalidAmount = 5,
    SelfDealing = 6,
    BadDeadlines = 7,
    VerdictWindowClosed = 8,
    SettleWindowClosed = 9,
    NotReleasable = 10,
    AttestationMismatch = 11,
    /// Reserved; never returned, and code 12 is not reused. The signature checks in
    /// `record_verdict` and `close_meter` call the host's `ed25519_verify`, which traps on a
    /// bad signature instead of returning an error. A client sees a failed simulation or
    /// transaction carrying the host's signature-verification error, not `BadSignature`.
    BadSignature = 12,
    NotMetered = 13,
    IsMetered = 14,
    /// Reserved; never returned, and code 15 is not reused. The authorized entrypoints
    /// (`open`, `settle`, `close_meter`, `set_verifier`) call `require_auth` on the buyer,
    /// seller or admin; the host enforces it and rejects a missing or invalid authorization
    /// with its own auth error before the contract can return. A client sees a failed
    /// simulation or transaction carrying that host auth error, not `Unauthorized`.
    Unauthorized = 15,
}
