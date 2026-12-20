# Operational scripts

This index covers every `.sh` and `.py` file under `scripts/`. Update it
whenever a script is added, removed, or renamed.

## Safety labels

- **Local read-only**: inspects local files or configuration.
- **Local writes**: creates or changes local files or build outputs.
- **Read-only network**: contacts an RPC endpoint without submitting transactions.
- **State-mutating**: can submit transactions or change chain state.

## Script index

| Script | Purpose | Inputs / environment | Effects |
|---|---|---|---|
| `scripts/bench-testnet.sh` | Runs testnet benchmarks. | Uses Stellar CLI identities in the local keystore; optional `STELLAR_RPC_URL` (defaults to testnet RPC). | **Testnet mutation**; may deploy or submit transactions and writes benchmark output under `dist/bench/`. `--check` is not a dry run. |
| `scripts/bindings.sh` | Builds the contract and generates TypeScript bindings. | Requires build tooling and Stellar CLI bindings support. | **Local writes** under `dist/bindings/`; invokes the contract build. |
| `scripts/build.sh` | Builds the Pactwright contract with locked Cargo dependencies. | Requires Rust/Cargo and the Soroban contract build toolchain. | **Local writes** under `target/`; no chain mutation. |
| `scripts/check_vendor_hashes.sh` | Verifies hashes of vendored dependencies. | No script-specific environment variables. | **Local read-only**. |
| `scripts/check_scripts_readme.sh` | Checks that every `.sh` and `.py` file under `scripts/` is listed in this README. | Bash, `find`, `sort -z`, `grep`, and `mktemp`; takes no arguments. | **Local read-only**; fails if the README is missing or a script path is not indexed. |
| `scripts/deploy.sh` | Deploys Pact and/or receipt-anchor contracts. | Usage: `scripts/deploy.sh [--dry-run] <testnet|pubnet> [pact|receipt-anchor|all]`. Requires `NETWORK`, `SOURCE`, `ANCHORER`, `USDC_SAC_ID`, `VERIFIER_PUBLIC_KEY`, and `MAX_PACT_LEDGERS` in the selected env file. Pubnet additionally requires `PACTWRIGHT_CONFIRM_PUBNET=yes`. | Without `--dry-run`, **state-mutating** deployment on the selected network and writes deployment IDs/hashes to the selected env file. Dry-run validates and prints redacted commands without network calls, transactions, or env-file writes. |
| `scripts/gen_vectors.sh` | Runs vector-generation tests and writes generated test vectors. | Requires Rust/Cargo; sets `PACTWRIGHT_WRITE_VECTORS=1` for the generation run. | **Local writes** to test-vector files; no chain mutation. |
| `scripts/inspect-pact.sh` | Invokes read-only Pact contract inspection methods. | Accepts network, contract, source, and RPC URL options; defaults to testnet. | **Read-only network**; uses `--send=no` and does not submit transactions. |
| `scripts/pr-malware-scan.py` | Scans a Git diff for prohibited or suspicious changes for the PR malware guard. | Requires Python 3 and Git; accepts a diff range. `GITHUB_BASE_REF` and `PR_IS_FORK` are optional CI environment variables. | **Local read-only**; no blockchain access. |
| `scripts/release-assets.sh` | Builds and packages release assets for a tag. | Requires one tag argument; uses build and bindings tooling. | **Local writes**; removes/recreates `dist/release/` and writes packages. |
| `scripts/sync-shared-docs.sh` | Copies shared documentation from the sibling `pactwright.github.io` checkout. | Requires the sibling checkout at the location expected by the script. | **Local writes** to documentation files in this repository; review the diff afterwards. |
| `scripts/test-verify-deployment.sh` | Runs offline deployment-verification tests using a stub Stellar CLI and temporary configuration. | Requires Bash and standard shell utilities; test fixtures control `PATH` and `DEPLOYMENTS_DIR`. | **Local test-only writes** in temporary directories; no RPC calls or chain mutation. |
| `scripts/test_check_scripts_readme.sh` | Tests the README checker, including missing-entry, missing-README, and invalid-argument cases. | Requires Bash and standard shell utilities; takes no arguments. | **Local test-only writes** in a temporary fixture directory; no repository changes or network access. |
| `scripts/verify-deployment.sh` | Checks configured contract IDs and WASM hashes against deployed contracts. | Usage: `scripts/verify-deployment.sh <testnet|pubnet>`. Requires `NETWORK`, `PACT_CONTRACT_ID`, `PACT_WASM_HASH`, `RECEIPT_ANCHOR_ID`, and `RECEIPT_ANCHOR_WASM_HASH`; optional `DEPLOYMENTS_DIR` overrides the config directory. | **Read-only network**; fetches deployed WASM and does not submit transactions or change chain state. |

## Safe checks and read-only commands

These commands do not deploy contracts:

```bash
bash scripts/check_scripts_readme.sh
bash scripts/test_check_scripts_readme.sh
bash scripts/check_vendor_hashes.sh
bash scripts/test-verify-deployment.sh
bash scripts/deploy.sh --dry-run testnet pact
```

The deployment dry-run is a configuration and command preview. It should
not make network calls, submit transactions, or write deployment IDs or hashes.

`inspect-pact.sh` and `verify-deployment.sh` contact the configured network
or RPC endpoint, but do not change chain state. They are not offline checks.

## Commands that are not dry runs

- `bench-testnet.sh` performs live testnet operations. Its `--check` option
  is not a dry run.
- `deploy.sh` without `--dry-run` can submit transactions and update the
  selected deployment env file. Pubnet requires
  `PACTWRIGHT_CONFIRM_PUBNET=yes`.
- `gen_vectors.sh`, `build.sh`, `bindings.sh`, `release-assets.sh`, and
  `sync-shared-docs.sh` write local files or build outputs.

Review each script's source and network configuration before running it.
After local writes, inspect `git status` and the resulting diff.
