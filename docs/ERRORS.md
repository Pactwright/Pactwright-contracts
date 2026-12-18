# Pactwright contract errors

The `pact` contract returns these error codes. A client sees a failure as
`Error(Contract, #n)`, where `n` is the `Code` column below. The source of truth is
[`contracts/pact/src/errors.rs`](../contracts/pact/src/errors.rs); every row below was
checked against the entrypoints in that crate with `grep`.

| Code | Name | Meaning | Entrypoints that return it |
|---|---|---|---|
| 1 | `NotInitialized` | The contract configuration is missing from instance storage. | `__constructor` does not return it; `open`, `settle`, `release`, `close_meter`, `set_verifier`, `get_config` return it through `storage::read_config`. |
| 2 | `AlreadyExists` | A pact with this `pact_id` already exists. | `open` |
| 3 | `PactNotFound` | No pact is stored for this `pact_id`. | `get_pact`, `record_verdict`, `settle`, `close_meter`, `release`, `extend_pact_ttl` |
| 4 | `InvalidState` | The pact's state does not allow this call: `settle` needs `Allowed` (or `Funded` with `Silence::Pay` past the verdict deadline); `record_verdict` and `close_meter` need `Funded`; `release` and `extend_pact_ttl` reject a terminal pact (`Settled` or `Released`). | `settle`, `release`, `record_verdict`, `close_meter`, `extend_pact_ttl` |
| 5 | `InvalidAmount` | An amount is out of range or overflows: `cap <= 0`, or a metered `unit_price <= 0` (`open`); `actual <= 0` or `actual > allowed_amount` (`settle`); `ALLOW` amount not in `1..=cap` or `DENY` amount not `0` (`record_verdict`); `units * unit_price` overflow or above `cap` (`close_meter`). | `open`, `settle`, `record_verdict`, `close_meter` |
| 6 | `SelfDealing` | The buyer and seller are the same address. | `open` |
| 7 | `BadDeadlines` | The deadlines are invalid: `verdict_deadline <= now`, `verdict_deadline >= settle_deadline`, `settle_deadline > now + max_pact_ledgers`, or the required TTL exceeds the network maximum. Also returned by the constructor when `max_pact_ledgers == 0`. | `__constructor`, `open` |
| 8 | `VerdictWindowClosed` | `record_verdict` was called after `verdict_deadline`. | `record_verdict` |
| 9 | `SettleWindowClosed` | `settle` or `close_meter` was called after `settle_deadline`. | `settle`, `close_meter` |
| 10 | `NotReleasable` | The release rules are not met: the pact is not `Denied`, the settle deadline has not passed, and the silence/verdict path does not allow a refund. | `release` |
| 11 | `AttestationMismatch` | The attestation binds another pact or condition, or its `issued_ledger` is outside `[opened_ledger, now]`. | `record_verdict` |
| 12 | `BadSignature` | Reserved; never returned, and code 12 is not reused. A bad signature makes the host's `ed25519_verify` trap, so the client sees the host signature-verification error instead. | None returned; `record_verdict` and `close_meter` trap in `ed25519_verify` instead. |
| 13 | `NotMetered` | `close_meter` was called on a pact with `Metering::None`. | `close_meter` |
| 14 | `IsMetered` | `settle` or `record_verdict` was called on a metered pact; use `close_meter` instead. | `settle`, `record_verdict` |
| 15 | `Unauthorized` | Reserved; never returned, and code 15 is not reused. The authorized entrypoints call `require_auth` on the buyer, seller or admin; the host rejects a missing or invalid authorization with its own auth error before the contract can return. | None returned; `open` (buyer), `settle` (seller), `close_meter` (seller), `set_verifier` (admin) fail in `require_auth` instead. |
