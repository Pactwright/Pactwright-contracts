# Changelog — pactwright-contracts

All notable changes to this project are documented here. Versioning follows SemVer;
pre-1.0 minor versions may contain breaking changes.

## [Unreleased]
- `soroban-sdk` 28.0.0 → 29.0.1. No contract source change; the build hash becomes `1ed305fd…`. Costs re-measured locally and on testnet, no limit raised (#119). The deployed testnet contract is unchanged.
- `scripts/bench-testnet.sh --check` no longer crashes on the recorded `fee_stroops` values in `budget.toml`.
- `pact-sign`: one exit-code table for every subcommand (0 ok, 1 usage or malformed input, 2 cryptographic check failed, 3 input could not be read) and a global `--json` flag that reports failures as `{"ok":false,"code","message"}` on stderr (#160). **Behaviour change:** malformed `verify-merkle` input now exits 1 (was 2) and an unreadable `sign-delivery --body-file` exits 3 (was 1).
- `pact-sign inspect-cert <file|->`: offline certificate summary and leaf, amount and Merkle-proof check (#161).
- `pact-sign stroops`: exact decimal ⇄ `i128` stroop conversion with integer math only (#163).
- `tools/pact-sign/README.md` documents every subcommand; `tests/readme_sync.rs` keeps it in sync with `--help` (#166).
- **Breaking (hashing):** `pact_id` commits to the contract address, `sha256(xdr(contract) ‖ xdr(buyer) ‖ xdr(seller) ‖ nonce ‖ condition_hash)`: the `pact` contract for M2, the USDC SAC for M0. Fixes audit finding H-02 (ADR-027). `pact-sign pact-id` takes `<contract>` first; `test-vectors/pact_id.json` regenerated.
- `SECURITY.md` no longer names an email address that does not exist; report through the private advisory form.
- Corrected `docs/partners.md`: outreach has not been sent and no letters of support or Pollar agreement exist (F-08, F-09, XC-11).
- `docs/TESTNET_SELLERS.md`: onboarding criteria and an empty registry; no independent seller is onboarded yet (L-04).
- `docs/LAUNCH_METRICS.md` replaced with measured values: 49 testnet pacts, 29/29 real-model accuracy, settle 12,059 stroops; L-05 not met.
- SCF tranche 1-3 drafts in `docs/scf/`, marked as not submitted (L-06, P7-18, P8-10).
- `docs/AUDIT_REPORT_PRE_PUBNET.md` relabelled as an internal pre-audit review; H-02 is open and blocks pubnet (P8-01, P8-02).
- Published hackathon Scale-path goals in `README.md` (P7-16).
- Added shared docs release sync script `scripts/sync-shared-docs.sh` (XC-09).
- Branch protection review requirement enforced (`required_approving_review_count: 1`, `enforce_admins: true`) (F-07, #71).
- PR Malware & Supply-Chain Guard workflow and static scanner detecting Trojan Source, malicious shell scripts, and prohibited binaries.
- 10-contributor issue allocation and anti-malware policy documented in `AGENTS.md` §7 & §8 (XC-07, #46).
- Security policy and release threat model review updated in `SECURITY.md` and `docs/SECURITY_MODEL.md` (XC-02, #42).

## [0.1.0-rc.1] - 2026-10-28
- Tier B testnet benchmark: `scripts/bench-testnet.sh` (+ `--check`), `tools/pact-sign`, limits in `budget.toml`, manual `bench-testnet` workflow replacing `budget-report.yml` (C-21).
- `pactwright_pact::hashing` is public for off-chain tools.
- Testnet `ReceiptAnchor` redeployed with a rotated anchorer key; previous instances retired (DEPLOYMENTS.md).
- OpenSSF Scorecard workflow and badge; CODEOWNERS uses org teams; branch-protection and Dependabot policy documented (F-06, F-07).
- `close_meter`: metered pacts settle from the buyer's signed cumulative usage voucher; `open` accepts metered pacts (P7-01).
- `scripts/build.sh`, `deploy.sh` (pubnet guard, writes IDs back), `bindings.sh`, `release-assets.sh` (C-17, C-18).
- Release workflow publishes the WASM, its hash, TS bindings and test vectors on `v*` tags (C-18).
- First testnet deployment: `pact` and Pactwright's own `ReceiptAnchor` (C-17, C-20); see DEPLOYMENTS.md.
- Network-upgrade and testnet-reset runbook (XC-04).
- Project scaffold (structure, data models, stubs). See `ROADMAP.md`.
