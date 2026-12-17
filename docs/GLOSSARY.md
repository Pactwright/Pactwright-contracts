# Glossary

Every term Pactwright uses in its docs, contracts, and event names, in one place. Each entry
points at the section that specifies it, so a definition here never becomes the authority: the
linked section is. If the two disagree, the linked section wins and this page is the bug.

Amounts are always `i128` **stroops** of the payment token on-chain, and decimal strings in
TypeScript ([ARCHITECTURE_ESSENTIALS §4](ARCHITECTURE_ESSENTIALS.md#4-non-negotiable-rules)).
USDC and the repo's test token both use 7 decimals, so `10_000_000` is 1 token. A ledger closes
about every 5 seconds, so deadlines are counted in ledgers, not in minutes.

- **ALLOW** — The positive verdict, carrying the amount owed to the seller, which may be less than
  the cap for partial delivery. The on-chain name for the verdict's `Allow` case
  ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs)).

- **`allowed_amount`** — How much `settle` may take: the ALLOW attestation's amount, or the cap when
  a `Silence::Pay` pact settles without a verdict
  ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs)).

- **Anchoring / anchorer** — The studio job that batches new receipt leaves into a Merkle tree and
  writes the root on-chain via `ReceiptAnchor.anchor_batch`, so outcomes stay provable after pact
  storage archives ([§6.6](ARCHITECTURE.md#66-indexer-and-anchorer-studio)).

- **Attestation (`VerdictAttestation`)** — The verifier's signed claim about one pact: `pact_id`,
  `condition_hash`, `envelope_hash`, verdict, amount, and the ledger it was issued at. Exactly one
  per pact, and it is bound to both the pact and the condition
  ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs),
  [invariant 5](ARCHITECTURE.md#45-invariants-one-named-test-each)).

- **Cap** — The maximum the buyer can pay, escrowed in full at `open`. Everything else in the pact
  is measured against it: `paid_to_seller + returned_to_buyer == cap` at a terminal state
  ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs),
  [invariant 2](ARCHITECTURE.md#45-invariants-one-named-test-each)).

- **Certificate** — A receipt plus its Merkle proof against an anchored root: the user-facing proof
  of what a pact decided. Pending until its batch is anchored
  ([§6.6](ARCHITECTURE.md#66-indexer-and-anchorer-studio)).

- **`close_meter`** — The entrypoint that settles a metered pact from a signed usage voucher, paying
  `units × unit_price` and returning the rest
  ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **Condition / `condition_hash`** — What "delivered correctly" means, agreed before payment. Only
  its hash goes on-chain (sha256 of the canonical JSON, computed by Witness), so the terms cannot
  change under either party ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015)).

- **DENY** — The negative verdict. Its amount must be `0`, it moves the pact to `Denied`, and the
  escrow goes back to the whole cap via `release`
  ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **Dispute** — A post-terminal re-verification request (milestone `dispute-<n>`) inside a bounded
  window. A reversed verdict refunds through the seller's `RefundVault`; on-chain verdicts stay
  final ([§5.5](ARCHITECTURE.md#55-disputes-post-terminal-both-modes)).

- **Envelope / `envelope_hash`** — The Witness `verdict-v1` envelope the verifier produces (model,
  effort, raw-output hash), and the sha256 of it that the contract records
  ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015)).

- **`GRACE_LEDGERS` / TTL** — The margin past `settle_deadline` that `open` extends a pact's storage
  to, so an open pact can never archive with funds in it. Terminal pacts may archive
  ([§4.8](ARCHITECTURE.md#48-storage-and-ttl), [ADR-009](adr/ADR-009.md)).

- **`meter_key`** — The per-pact ed25519 public key held by the buyer's SDK, which signs usage
  vouchers for a metered pact ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs)).

- **Metered pact** — An M2 pact carrying `MeterTerms` (`unit_price` per unit). It is settled by
  signed cumulative usage and never takes a verdict, and no verdict is ever accepted for it
  ([§2](ARCHITECTURE.md#2-settlement-modes-adr-001),
  [invariant 8](ARCHITECTURE.md#45-invariants-one-named-test-each)).

- **Milestone** — The label a verdict envelope is filed under: `delivery` for the first decision,
  `dispute-<n>` for each later one. Unique with `pact_id` in the verifier's store
  ([§5.5](ARCHITECTURE.md#55-disputes-post-terminal-both-modes),
  [§7.3](ARCHITECTURE.md#73-postgres--mvp-migration-001_coresql-6-tables)).

- **M0 (exact-refund) / M2 (escrow)** — The two settlement modes: M0 pays the seller outright and
  refunds off-chain through a seller-cooperative vault; M2 locks the cap in the `pact` contract and
  only releases it against an attestation or a voucher
  ([§2](ARCHITECTURE.md#2-settlement-modes-adr-001), [ADR-001](adr/ADR-001.md)). M1 (`upto`) is out
  of scope ([ADR-017](adr/ADR-017.md)).

- **Nonce** — `u64_be(sha256(idempotency_key)[0..8])`. Because the agent derives it from its own
  request, a retry reuses the same pact instead of opening a second one
  ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015)).

- **`open`** — The entrypoint that escrows the cap and writes the pact as `Funded`, snapshotting the
  verifier key as it goes ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **Pact** — One purchase held in escrow between one buyer and one seller, identified by `pact_id`.
  It reaches exactly one terminal state ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs),
  [invariant 1](ARCHITECTURE.md#45-invariants-one-named-test-each)).

- **`pact_id`** — `sha256(xdr(contract) ‖ xdr(buyer) ‖ xdr(seller) ‖ nonce ‖ condition_hash)`. It
  commits to the contract address, so an id and every signature over it belongs to one deployment of
  one network only ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015),
  [ADR-027](adr/ADR-027.md)).

- **`pact` scheme (facilitator)** — The payment scheme in Accensa's x402 facilitator that drives M2
  pacts: it turns a 402 response into an `open` and submits the verifier's attestation
  ([§6.4](ARCHITECTURE.md#64-facilitator-pact-scheme-in-accensax402-facilitator-stellar-adr-004),
  [ADR-004](adr/ADR-004.md)).

- **`PactState`** — `Funded → Allowed | Denied → Settled | Released`. `Settled` and `Released` are
  terminal ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs)).

- **`record_verdict`** — The entrypoint that stores the verifier's attestation and its signature. It
  needs no caller auth because the signature is the authority, and it rejects a second attestation
  for the same pact ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **Receipt leaf** — `sha256("pactwright-receipt-v1" ‖ pact_id ‖ transition ‖ to_seller ‖ to_buyer ‖
  envelope_hash_or_zero ‖ ledger)`, one per terminal transition
  ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015),
  [ADR-013](adr/ADR-013.md)).

- **`RefundVault`** — The seller's off-chain refund source in M0, signed by the seller's own merchant
  auth, which rejects a second refund for the same `payment_ref`
  ([§4.9](ARCHITECTURE.md#49-m0-on-chain-footprint)).

- **`release`** — Pays the entire cap back to the buyer: after a DENY, after a silent verifier under
  `Silence::Refund`, or once `settle_deadline` passes with the seller unpaid. Anyone may call it;
  funds only ever move to the buyer ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **`settle`** — The seller collecting up to `allowed_amount`, with the remainder returned to the
  buyer in the same transaction ([§4.4](ARCHITECTURE.md#44-entrypoints)).

- **`settle_deadline` / `verdict_deadline`** — The last ledger for `settle`/`close_meter`, and the
  last ledger for `record_verdict`. Both are fixed at open; a pact with one deadline is not a Pactwright
  pact ([§5.4](ARCHITECTURE.md#54-deadlines-and-silence-policy-adr-011)).

- **Silence policy (`Silence`)** — What happens when no verdict arrives by `verdict_deadline`:
  `Refund` (the default) lets anyone `release`, `Pay` lets the seller `settle` up to the cap. The
  buyer sees the choice in the 402 response before paying
  ([§5.4](ARCHITECTURE.md#54-deadlines-and-silence-policy-adr-011), [ADR-011](adr/ADR-011.md)).

- **Transition** — The kind of terminal event a receipt leaf records: `1 Paid`, `2 Settled`,
  `3 Released`, `4 Refunded` ([§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015)).

- **Usage voucher** — The buyer's signed cumulative unit count (`UsageVoucher`), which is the whole
  proof for a metered pact. Signed with `meter_key` over
  `sha256("pactwright-usage-v1:" ‖ xdr(voucher))`
  ([§4.2](ARCHITECTURE.md#42-types-contractspactsrctypesrs),
  [§4.3](ARCHITECTURE.md#43-identifiers-and-hashing-source-of-truth-pactwright-contractstest-vectors-adr-015),
  [ADR-010](adr/ADR-010.md)).

- **Verifier** — The service that checks delivery against the condition and signs the attestation.
  Decisions come from deterministic rules over a model read, and a model refusal yields no verdict
  rather than a guess ([§6.5](ARCHITECTURE.md#65-verifier-service)).

- **Verifier key / rotation** — The ed25519 public key a pact expects an attestation from. `open`
  snapshots it, so `set_verifier` only ever affects pacts opened afterwards and never an open one
  ([§4.4](ARCHITECTURE.md#44-entrypoints),
  [invariant 6](ARCHITECTURE.md#45-invariants-one-named-test-each), [ADR-014](adr/ADR-014.md)).

- **`Unauthorized`, `PactNotFound`, …** — The contract's error enum, reported as `Error(Contract, #n)`
  by simulation failures. `scripts/inspect-pact.sh` prints these names instead of the number
  ([§4.7](ARCHITECTURE.md#47-errors)).

## See also

- [OVERVIEW § Key ideas in plain language](OVERVIEW.md#key-ideas-in-plain-language) — the same ideas
  for a reader who has not seen the contract.
- [INVARIANTS](INVARIANTS.md) — the rules above that have a named test each.
- [EVENTS](EVENTS.md) — what each transition publishes.
- [RUNBOOK: running the contracts against a local network](RUNBOOK-local-network.md) — the terms
  above, exercised end to end.
