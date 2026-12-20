# scripts

Helper scripts for building, deploying and checking the `pact` contract. Run them from any
directory; each one changes to the repository root first.

## `verify-bindings-fresh.sh`

Checks that the TypeScript bindings consumed by `pactwright-kit/packages/contracts-client`
still match the current contract WASM (ROADMAP C-57).

```bash
scripts/verify-bindings-fresh.sh                       # build the WASM, then check
scripts/verify-bindings-fresh.sh --wasm path/to.wasm   # check against an existing WASM
scripts/verify-bindings-fresh.sh --expected some/dir   # compare against another bindings copy
```

What it does:

1. Checks the prerequisites of `scripts/bindings.sh`: the `stellar` CLI (CI pins v28.1.0),
   `diff`, and `cargo` when it has to build the WASM with `scripts/build.sh`.
2. Generates bindings with `stellar contract bindings typescript` into a temporary directory
   that is removed on exit, so the working tree is left clean.
3. If `dist/bindings/` (or `--expected`) exists, diffs it against the fresh output, ignoring
   `node_modules/` and `dist/` build output inside the package. Any difference fails.
4. If there is nothing to compare against, checks that every generated `.ts` file is
   syntactically valid TypeScript with `tsc` instead. Type errors from the uninstalled
   `@stellar/stellar-sdk` import are ignored; syntax and compiler-option errors fail.

| Exit code | Meaning |
|---|---|
| 0 | Bindings are fresh (or, with no committed copy, syntactically valid) |
| 1 | Bindings are stale or invalid, or generation failed or produced no TypeScript |
| 2 | A prerequisite or input is missing: `stellar`, `cargo`, `tsc`, or the WASM file |
| 64 | Bad arguments |

To refresh stale bindings, run `scripts/bindings.sh`.

The offline tests use a stubbed `stellar` CLI and need no network or WASM build:

```bash
scripts/test-verify-bindings-fresh.sh
```
