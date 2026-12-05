# Internal security review: `pact` contract, 2026-12-05

> **This is an internal review by the maintainers, not an independent audit.** It does not close
> `P8-01` (pick an auditor) or `P8-02` (fix an independent audit's findings, publish the report).
> It covers the branch that fixes H-02 (ADR-027) and was done to find anything that must be
> fixed before the pubnet deploy (`P8-03`).

**Scope:** `contracts/pact/src/*.rs` (all ~920 lines: `lib.rs`, `admin.rs`, `lifecycle.rs`,
`verdict.rs`, `meter.rs`, `storage.rs`, `hashing.rs`, `types.rs`, `events.rs`, `errors.rs`) on top
of contracts#126.
**Method:** line-by-line read of every entrypoint against ARCHITECTURE_ESSENTIALS §4, an attacker
model per role (buyer, seller, admin, verifier, third party), and a proof-of-concept test for
every finding rated Medium or above where one could be written.

## Findings

| ID | Title | Severity | Status |
|---|---|---|---|
| **H-03** | A buyer that can't receive the token blocks `settle` / `close_meter`, then `release`s the full cap | **High** | **Resolved** (ADR-028) |
| **M-03** | The admin can front-run `open` with `set_verifier`, so the pact snapshots a key the buyer never saw | **Medium** | **Open**: needs an expected-verifier field in `OpenParams`, which is a facilitator wire change |
| **L-02** | Instance TTL is 30 days, while a pact can run up to `max_pact_ledgers` | Low | Acknowledged |
| **I-02** | The constructor does not check that `token` is a Stellar Asset Contract | Info | Deploy checklist |
| **I-03** | Getting a verdict recorded depends on someone submitting the attestation before `verdict_deadline` | Info | Operational |

### H-03: refund leg blocks the seller's payment (Resolved)

`settle` and `close_meter` pushed `actual` to the seller and `cap − actual` to the buyer in one
transaction. A G-account buyer with a zero balance can remove its USDC trustline, which makes the
refund transfer, and so the whole settlement, fail. After `settle_deadline` it restores the
trustline and calls `release`, which returns the **entire cap**.

The proof of concept (partial ALLOW of 0.5 USDC on a 1 USDC cap, transfers to the buyer disabled,
then re-enabled after the deadline) ended with `settle` failing and the buyer collecting
**10,000,000 stroops, the whole cap**. The same applies to `close_meter`, so a metered buyer gets
the service for free.

**Fix (ADR-028):** the buyer's leg uses `try_transfer`. On failure the amount is held under
`RefundOwed(pact_id)`, the pact still becomes `Settled`, and the new no-auth `claim_refund`
pays the buyer later. The seller is always paid. Regression tests cover `settle`, `close_meter`
and `claim_refund`.

### M-03: verifier key swapped under a pending `open` (Open)

`open` snapshots whatever `config.verifier` is when the transaction executes, and `OpenParams`
does not say which key the buyer expects. An admin (or anyone holding a stolen admin key) who sees
a large `open` in flight can run `set_verifier(attacker_key)` first. The pact then trusts the
attacker's key, which can sign an ALLOW for a colluding seller. That is an indirect admin path to
pact funds, which ARCHITECTURE_ESSENTIALS §4 rules out.

**Recommended fix (needs an ADR):** add `verifier: BytesN<32>` to `OpenParams` and reject `open`
unless it equals `config.verifier`. Buyers already learn the verifier from the 402
(`extra.pactwright.verifier`). The facilitator's `pact` scheme builds and validates `OpenParams`
(accensa/x402-facilitator-stellar, a core-team path), so this is a coordinated wire change
across contracts, Kit and facilitator. Until then, these mitigations apply:
- Keep the admin key in cold storage or behind a multisig, and treat any `verifier_set` event as
  an incident.
- Agents should compare `get_config().verifier` with the verifier the 402 names before signing
  `open`. This narrows the window but does not close it.

### L-02: instance TTL (Acknowledged)

Every write extends the instance (config and code) to 30 days. If the contract sits unused longer
than that, the instance archives while pacts can still be open. Funds are not lost: since
protocol 23, archived entries in a transaction's footprint are restored automatically, and
anyone can restore them explicitly. Monitoring should still extend the instance TTL weekly.

### I-02: token is not validated (Deploy checklist)

The constructor accepts any `token` address. With a non-SAC token, transfers could re-enter the
contract. The pubnet `USDC_SAC_ID` must be Circle's USDC SAC, derived with
`stellar contract id asset --asset USDC:GA5ZSEJYB37JRC5AVCIA5MOP4RHTM335X2KGX3IHOJAPP5RE34K4KZVN --network mainnet`
and checked against Circle's published address before deploying.

### I-03: attestation submission (Operational)

`record_verdict` takes no auth, so anyone can submit a signed attestation. If nobody does
before `verdict_deadline`, the silence rule applies: under `Silence::Refund` the buyer gets the
cap back even after an ALLOW. A seller depends on the verifier making the attestation available,
and on the seller (or a keeper) submitting it in time.

## Checked and found sound

- **Conservation:** every terminal path pays exactly `cap` out, as `paid_to_seller + returned_to_buyer`; with ADR-028, the held amount is part of `returned_to_buyer`.
- **One attestation per pact:** `record_verdict` requires `Funded` and moves out of it.
- **Deadlines:** `now < verdict_deadline < settle_deadline ≤ now + max_pact_ledgers` (H-01 holds), and `release` / `settle` windows don't overlap for a given silence rule.
- **TTL:** the pact entry lives until `settle_deadline + GRACE`, and `extend_pact_ttl` refuses terminal pacts.
- **`pact_id` reuse:** persistent entries are archived, never deleted, so a terminal pact's id can't be opened again.
- **Replay:** with ADR-027, ids, attestations, vouchers and receipts are bound to one deployment of one network.
- **Arithmetic:** `units × unit_price` is `checked_mul`, and every subtraction is bounded by an earlier comparison.
- **Authority:** buyer auth on `open`, seller auth on `settle` / `close_meter`, admin only on `set_verifier`. There is no upgrade path and no admin transfer.
- **Panics:** only `panic_with_error!`, plus the documented `ed25519_verify` trap (I-01).
- **Instance storage:** holds `Config` only.
