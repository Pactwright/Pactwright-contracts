# Contributing to pactwright-contracts

Thanks for helping build Pactwright.

## The one rule you can't skip: update `ROADMAP.md`

**Every contribution updates this repo's `ROADMAP.md`** — code, tests, docs, CI, config,
dependency bumps. In the same PR:

1. Change the status of the tasks you touched: `[ ]` → `[~]` → `[x]` (add `(#PR, YYYY-MM-DD)` when done).
2. No matching task? Add one in the right phase with the next free ID and the full format.
3. Update the progress counts and "Last updated".
4. Append one line to the Update log.

The `roadmap-check` CI job fails any PR that doesn't modify `ROADMAP.md`. Full rules:
[`AGENTS.md`](AGENTS.md) §1.

## Before you start
- Read [`docs/ARCHITECTURE_ESSENTIALS.md`](docs/ARCHITECTURE_ESSENTIALS.md).
- Pick an issue labelled `Stellar Wave`; its body names the roadmap task ID.
- Issues labelled `core-team-only` are not open to outside contributors.

## Setup

```bash
rustup show          # installs the pinned toolchain + wasm32v1-none
cargo test
```


## Branch protection and reviews

`main` is protected: changes land through pull requests with one approving review, and the
`rust`, `cost-lint` and `roadmap` checks must pass. Core-team-only paths (CODEOWNERS) need a
review from `@Pactwright/core`.

## Dependabot pull requests

Dependabot groups its updates: one PR a week for every minor and patch bump in an ecosystem, one
for every GitHub Action, and a separate PR for each major version, which needs its own review.
These PRs fail `roadmap-check` like any other PR. A maintainer triages each one: review the update,
push one Update log line to the Dependabot branch (task XC-05, dependency hygiene), then merge.
Several can also be merged into one maintainer branch with a single Update log line. There is no
exception to the roadmap rule.

## Pull requests
- Conventional commits (`feat:`, `fix:`, `docs:`, `test:`, `chore:`).
- Tests for every behavior change; CI must be green.
- Behavior changes need an ADR in `docs/adr/` first.
