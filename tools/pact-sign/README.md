# pact-sign

Off-chain helper for scripts and tests. It computes pact ids and signs verdicts, usage vouchers
and delivery receipts with the contract's own `pactwright_pact::hashing`, so every digest is
byte-identical to what `contracts/pact` verifies. It also checks signatures, test vectors, Merkle
proofs and certificates offline. Nothing in this tool opens a network connection.

Every command, flag and output on this page was run against the binary built from this
directory. `tests/readme_sync.rs` fails when `pact-sign --help` lists a command this page does
not document, when this page documents a command the binary does not have, or when an example
uses a flag the command does not accept.

## Installation

From the repository root:

```bash
cargo build --locked -p pact-sign            # target/debug/pact-sign
cargo install --locked --path tools/pact-sign # puts pact-sign on PATH
```

`cargo run -q -p pact-sign -- <command> ...` works without installing.

## Conventions

- Hashes, keys and signatures are lowercase hex: 32 bytes is 64 characters, an Ed25519
  signature is 64 bytes (128 characters).
- Signing commands read the signer's key from the environment, never from an argument, so it
  does not end up in shell history or `ps`:
  - `PACT_SIGN_SECRET_HEX`: 32-byte Ed25519 seed as hex, or
  - `PACT_SIGN_SECRET`: Stellar secret seed (`S…`).

  `PACT_SIGN_SECRET_HEX` wins when both are set. Errors name the variable, never its value.
- `pact-id`, `verdict` and `usage` take `--stdin` instead of positional arguments and read one
  JSON object (at most 1 MiB) from standard input. Numbers may be JSON numbers or strings.
- `--help`/`-h` after a command prints that command's usage; `pact-sign --help` lists them all.
- `--version` (or `-V`) prints `pact-sign <version>` and exits 0.

## Global flags

| Flag | Meaning |
|---|---|
| `--json` | Report a failure as one JSON object on stderr instead of a `pact-sign: ...` line. `inspect-cert` also prints its result as JSON. Accepted before or after the command. |
| `--help`, `-h` | Print help and exit 0. |
| `--version`, `-V` | Print `pact-sign <version>` and exit 0. |

`verify-verdict` and `verify-usage` already use `--json <payload>` as a named payload argument,
and keep it: there `--json` followed by a value is the payload, and a trailing `--json` (or one
followed by another `--flag`) is the global flag.

## Exit codes

Every command uses the same table.

| Code | `code` in `--json` | Meaning |
|---|---|---|
| 0 | | Success. |
| 1 | `usage` | Usage or malformed input: unknown command or flag, missing argument, bad hex, number or JSON, missing or invalid signer key, oversized input. |
| 2 | `verify` | A cryptographic check failed: signature mismatch, Merkle proof does not reach the root, leaf or amounts in a certificate do not match, test vector mismatch or missing. |
| 3 | `io` | A named input could not be read: `@file`, `--body-file`, `--certificate`, the certificate or proof file, `verify-vectors --dir`, stdin, or the OS random source. |

```console
$ pact-sign --json no-such
{"ok":false,"code":"usage","message":"unknown command `no-such`; run `pact-sign --help` for the list"}
$ echo $?
1
```

The envelope always has exactly these three keys, in this order, on one line. Nothing is written
to stderr on success.

## Commands

The examples share this setup. The seed is the repository's test seed (`[7; 32]`), not a key
anyone should fund.

```bash
export PACT_SIGN_SECRET_HEX=0707070707070707070707070707070707070707070707070707070707070707
P=0101010101010101010101010101010101010101010101010101010101010101
```

### `pact-id`

```text
pact-sign pact-id (<contract> <buyer> <seller> <nonce> <condition_hash> | --stdin)
```

Computes `sha256(xdr(contract) ‖ xdr(buyer) ‖ xdr(seller) ‖ nonce ‖ condition_hash)` (ADR-027).
`contract` is the `pact` contract (M2) or the USDC SAC (M0); addresses are `G…` or `C…`.
`--stdin` reads `{"contract","buyer","seller","nonce","condition_hash"}`.

```console
$ pact-sign pact-id CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF 7 0202020202020202020202020202020202020202020202020202020202020202
6996f442b94d149966f9f2fc77b4d1a7b5ede1ccb22668b67256f9322e175522
```

### `condition-hash`

```text
pact-sign condition-hash (--file <path> | --stdin)
```

Computes the Witness `conditionHash()`: the SHA-256 (lowercase hex) of the condition as
canonical JSON — object keys sorted by code point, arrays in order, no whitespace, UTF-8
strings with only quotes, backslashes and control characters escaped. The input is either the
condition object itself or a wrapper `{"condition": {...}}` such as a vector case's `input`.

```console
$ echo '{"kind":"document.translation","criteria":"meaning_preserved","sourceLanguage":"es","targetLanguage":"en"}' | pact-sign condition-hash --stdin
200316035f8c3b5aabf99e3c7dc8c19d634fee2c822a1451179e226ed7d178f6
```

### `verdict`

```text
pact-sign verdict (<pact_id> <condition_hash> <envelope_hash> <allow|deny> <amount> <issued_ledger> | --stdin)
```

Signs a verdict attestation with the verifier key and prints the signature. `--stdin` reads
`{"pact_id","condition_hash","envelope_hash","verdict","amount","issued_ledger"}`.

```console
$ pact-sign verdict $P 0202020202020202020202020202020202020202020202020202020202020202 0303030303030303030303030303030303030303030303030303030303030303 allow 7500000 600
25f3b1f10e27a3d0933495efd812f3254ba8a6363ee2c93aa1d42795eee71f73ad46f263a90cf7ccf2e7fd332eb0e57d767419022f62795210633776c3769d0e
```

### `usage`

```text
pact-sign usage (<pact_id> <units> | --stdin)
```

Signs a cumulative usage voucher with the buyer's meter key. `--stdin` reads
`{"pact_id","units"}`.

```console
$ echo '{"pact_id":"'$P'","units":12}' | pact-sign usage --stdin
be558f901966a3c1e75d257c6b72c83e5c0ffcc957df862cb77fa1f94397e9a0b4691015864ae9544afce8efb1ec64b47ac5d2a80c11ea4851affc712aaf1c00
```

### `pubkey`

```text
pact-sign pubkey
```

Prints the Ed25519 public key (hex) of the signer in the environment.

```console
$ pact-sign pubkey
ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c
```

### `keygen`

```text
pact-sign keygen [--seed <32-byte-hex>] [--format json|env]
```

Generates a key from the OS random source, or derives it from `--seed`. `--format json` (the
default) prints `{"public_hex","secret_hex"}`; `--format env` prints `PACT_SIGN_*` lines ready to
`export`. The secret is printed because generating it is the point of the command; keep the
output out of logs.

```console
$ pact-sign keygen --seed 0707070707070707070707070707070707070707070707070707070707070707
{"public_hex":"ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c","secret_hex":"0707070707070707070707070707070707070707070707070707070707070707"}
```

### `verify-verdict`

```text
pact-sign verify-verdict (<attestation> <signature> <pubkey> | --attestation <json|@file> --signature <hex> --pubkey <hex>)
```

Checks a verdict attestation signature offline and prints `valid` (exit 0) or exits 2. The
attestation is JSON with the same fields as `verdict --stdin`, inline, as a file path, or as
`@path`. `--json <payload>` is accepted as another name for `--attestation`.

### `verify-usage`

```text
pact-sign verify-usage (<voucher> <signature> <pubkey> | <pact_id> <units> <signature> <pubkey> | --voucher <json|@file> --signature <hex> --pubkey <hex>)
```

Checks a usage voucher signature offline. `--json <payload>` is accepted as another name for
`--voucher`.

```console
$ SIG=$(pact-sign usage $P 12); PUB=$(pact-sign pubkey)
$ pact-sign verify-usage $P 12 $SIG $PUB
valid
$ pact-sign verify-usage $P 13 $SIG $PUB
pact-sign: usage signature does not match the attestation and public key
$ echo $?
2
```

### `sign-delivery`

```text
pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)
```

Signs a delivery receipt over the raw bytes of a response body (the bytes are hashed, not
parsed).

```console
$ printf 'hello' > body.txt
$ pact-sign sign-delivery $P --body-file body.txt
f0397523150f22ece885fde4d528d80644edc6e24c0ef76899da79096ee46f1ffa1c727e32dce732e19f3edaa58ec4a77fd3576964a85ea9de31d4b8046c2a08
```

### `verify-delivery`

```text
pact-sign verify-delivery (<pact_id> <body-file|-> <signature> <pubkey> | --pact-id <hex> (--body-file <path> | --stdin) --signature <hex> --pubkey <hex>)
```

Checks a delivery receipt signature offline; `-` reads the body from stdin.

```console
$ pact-sign verify-delivery $P body.txt $(pact-sign sign-delivery $P --body-file body.txt) $(pact-sign pubkey)
valid
```

### `verify-vectors`

```text
pact-sign verify-vectors [--dir <path>]
```

Re-derives every file in `test-vectors/` (default `./test-vectors`) with the contract's hashing
and prints a pass/fail table on stdout. Any failing or missing file exits 2 after the table is
printed; a missing directory exits 3.

```console
$ pact-sign verify-vectors --dir test-vectors
verify-vectors: test-vectors
file                       cases  result
nonce.json                     3  PASS
pact_id.json                   3  PASS
condition_hash.json            3  PASS
verdict_attestation.json       2  PASS
usage_voucher.json             3  PASS
delivery_receipt.json          1  PASS
receipt_leaf.json              4  PASS
merkle.json                    2  PASS
```

### `verify-merkle`

```text
pact-sign verify-merkle (--leaf <hex> --root <hex> --proof <json|path> | --certificate <path|->) [--verbose]
```

Checks a sorted-pair SHA-256 inclusion proof, the convention `ReceiptAnchor` v0.2.0 verifies.
`--proof` is a JSON array of 32-byte hex siblings, inline or in a file. `--certificate` takes
`leaf`, `root` and `proof` from a certificate JSON. `--verbose` prints each fold step.

```console
$ pact-sign verify-merkle --leaf 0101010101010101010101010101010101010101010101010101010101010101 --root 1d0cafe12ca55e5e8d0903a1847cffae908539b86fee1c52418b2cd453479e7c --proof '["0202020202020202020202020202020202020202020202020202020202020202","505a9c6ac70bdffa46248e2025483f9fe997a0e31ed25559e448b73b7e02b9bd"]'
valid: Merkle proof verified (root 1d0cafe12ca55e5e8d0903a1847cffae908539b86fee1c52418b2cd453479e7c)
```

### `build-merkle`

```text
pact-sign build-merkle --leaves <file>
```

Builds a sorted-pair SHA-256 Merkle tree from a batch of 64-hex leaf hashes and prints
`{ root, count, proofs: [{ leaf, proof }] }` as JSON, in input order. `--leaves` reads one hash
per line, or a JSON array of hex strings. A batch accepts 1 to 1000 leaves (`ARCHITECTURE_ESSENTIALS.md`
§10); an empty batch, more than 1000 leaves, bad hex and malformed JSON exit 1, and an
unreadable file exits 3. Every printed proof verifies with `verify-merkle`. Duplicate leaves
keep their positions, so repeated runs print identical output.

```console
$ printf '0101010101010101010101010101010101010101010101010101010101010101\n0202020202020202020202020202020202020202020202020202020202020202\n0303030303030303030303030303030303030303030303030303030303030303\n0404040404040404040404040404040404040404040404040404040404040404\n' > leaves.txt
$ pact-sign build-merkle --leaves leaves.txt
{
  "root": "1d0cafe12ca55e5e8d0903a1847cffae908539b86fee1c52418b2cd453479e7c",
  "count": 4,
  "proofs": [
    {"leaf": "0101010101010101010101010101010101010101010101010101010101010101", "proof": ["0202020202020202020202020202020202020202020202020202020202020202", "505a9c6ac70bdffa46248e2025483f9fe997a0e31ed25559e448b73b7e02b9bd"]},
    {"leaf": "0202020202020202020202020202020202020202020202020202020202020202", "proof": ["0101010101010101010101010101010101010101010101010101010101010101", "505a9c6ac70bdffa46248e2025483f9fe997a0e31ed25559e448b73b7e02b9bd"]},
    {"leaf": "0303030303030303030303030303030303030303030303030303030303030303", "proof": ["0404040404040404040404040404040404040404040404040404040404040404", "f818afd37a6dc3bc92fb44731011277006db4efa6e9023cd7468c02335d22a4d"]},
    {"leaf": "0404040404040404040404040404040404040404040404040404040404040404", "proof": ["0303030303030303030303030303030303030303030303030303030303030303", "f818afd37a6dc3bc92fb44731011277006db4efa6e9023cd7468c02335d22a4d"]}
  ]
}
```

### `inspect-cert`

```text
pact-sign inspect-cert <file|->
```

Summarizes a certificate in the shape Studio serves and visitors download (camelCase keys;
snake_case and a `{"certificate": {...}}` wrapper are accepted; at most 256 KiB), and checks it
offline:

1. recomputes the receipt leaf from `leafInput` with `hashing::receipt_leaf` and compares it with
   `leaf` (skipped, with a note, when `leafInput` or its `ledger` is absent);
2. checks that `toSeller`/`toBuyer` equal the stroop amounts the leaf commits to;
3. for `status: "anchored"`, folds `proof` from `leaf` and compares the result with `root`.

The summary is printed on stdout even when a check fails, and the command exits 2. The on-chain
half of Studio's check (`verify_receipt` against the anchor contract) needs the network and is
out of scope here. `shardId` is ignored; `ReceiptAnchor` v0.2.0 has no shards.

```console
$ pact-sign inspect-cert cert.json
pact_id:    0101010101010101010101010101010101010101010101010101010101010101
status:     pending
transition: settled
to_seller:  0.7500000 (7500000 stroops)
to_buyer:   0.2500000 (2500000 stroops)
leaf:       e380abb3b02700f4638f1934fd3d750d9e1559cece103358e15ee1a70ea7c6ab (recomputed, matches)
merkle:     not anchored yet
result:     valid
```

where `cert.json` is

```json
{
  "pactId": "0101010101010101010101010101010101010101010101010101010101010101",
  "transition": "settled",
  "toSeller": "0.7500000",
  "toBuyer": "0.2500000",
  "leaf": "e380abb3b02700f4638f1934fd3d750d9e1559cece103358e15ee1a70ea7c6ab",
  "leafInput": {
    "transition": "settled",
    "toSellerStroops": "7500000",
    "toBuyerStroops": "2500000",
    "envelopeHash": "0303030303030303030303030303030303030303030303030303030303030303",
    "ledger": 600
  },
  "status": "pending"
}
```

Changing `toSeller` to `0.8500000` exits 2 with
`{"ok":false,"code":"verify","message":"certificate check failed: toSeller 0.8500000 is 8500000 stroops, but the leaf commits to 7500000"}`
on stderr under `--json`, and `inspect-cert cert.json --json` prints the full result as one JSON
object on stdout (`ok`, `status`, `anchored`, `leaf_recomputed`, `leaf_match`, `merkle_valid`,
`root`, `computed_root`, `problems`, ...).

### `stroops`

```text
pact-sign stroops (--to-stroops <decimal> | --from-stroops <i128>)
```

Converts between decimal token amounts and `i128` stroops (1 token = 10,000,000 stroops) with
integer arithmetic only. Anything that cannot be represented exactly is rejected (exit 1), never
rounded: more than 7 fractional digits, scientific notation, a sign, separators, negative values
and values beyond `i128::MAX` stroops. `--from-stroops` always prints 7 fractional digits.

```console
$ pact-sign stroops --to-stroops 12.5
125000000
$ pact-sign stroops --from-stroops 1
0.0000001
$ pact-sign stroops --to-stroops 0.00000001
pact-sign: decimal amount `0.00000001` has 8 fractional digits; stroops allow at most 7
```

### `verify-envelope-hash`

```text
pact-sign verify-envelope-hash --file <envelope.json> [--expected <64-hex>] [--print-only]
```

Checks that a downloaded Witness `verdict-v1` envelope hashes to the 32-byte `envelope_hash`
recorded on-chain. The digest is SHA-256 of the **canonical** envelope JSON: object keys sorted,
no insignificant whitespace, compact separators. A 1-byte whitespace change (or a key reorder) in
the raw file therefore does not change the digest; a changed key name or value does. `--file -`
reads the envelope from stdin. `--expected` is compared case-insensitively and must be exactly 64
hex characters. `--print-only` prints the computed digest (and still checks `--expected` when
both are given). On a match it prints `valid` (exit 0); a mismatch exits 2. Exit 1 for malformed
JSON, an envelope that is not a non-empty JSON object, or a bad `--expected`; exit 3 when the
file cannot be read.

This follows the spec (`envelope_hash` is the SHA-256 of the canonical envelope). The hosted verifier
still records the envelope's `proofHash` instead (Kit ADR-018, V-13), so envelopes it issued before
that change report a mismatch here.

where `envelope.json` is

```json
{
  "version": "verdict-v1",
  "verdict": "allow",
  "pact_id": "0101010101010101010101010101010101010101010101010101010101010101",
  "condition_hash": "0202020202020202020202020202020202020202020202020202020202020202",
  "envelope_hash": "0303030303030303030303030303030303030303030303030303030303030303",
  "amount": "7500000",
  "issued_ledger": 123456,
  "model": "witness-v1",
  "uri": "https://example.com/envelope.json"
}
```

```console
$ pact-sign verify-envelope-hash --file envelope.json --print-only
5fad587dc6ae7071d2f9f378601f4bab5b146568c54a6cd4d44ade095cbb90fd
$ pact-sign verify-envelope-hash --file envelope.json --expected 5FAD587DC6AE7071D2F9F378601F4BAB5B146568C54A6CD4D44ADE095CBB90FD
valid
```

### `diff-vectors`

```text
pact-sign diff-vectors <dir_a> <dir_b>
```

Compares every top-level `*.json` file in two vector directories, matching files by name and
cases by `name` (or `id` when `name` is absent). JSON objects are compared order-independently, so
a key reorder or whitespace change is not reported as drift. Output lists each differing file,
removed cases (`- case`), added cases (`+ case`) and changed fields (`~ case` with the old and
new value); a file present in only one directory is flagged explicitly as `- file only in` or
`+ file only in`. Exits 0 when identical, 2 when anything differs, 1 for malformed input and 3
when a directory cannot be read. Non-JSON files (such as `README.md`) are ignored.

```console
$ pact-sign diff-vectors test-vectors test-vectors
diff-vectors: test-vectors -> test-vectors
identical (9 JSON files)
```

### `compute-pact-id`

```text
pact-sign compute-pact-id --contract <C...> --buyer <G...|C...> --seller <G...|C...> \
  (--idempotency-key <text> | --nonce <u64>) --condition-hash <hex> [--json]
```

Prints the nonce, condition hash and pact id from labelled inputs. With `--json` it also prints the XDR
of each input and the full hash preimage, to find which side of a mismatch differs. Use `pact-id` in
scripts that only need the id.

### `compute-receipt-leaf`

```text
pact-sign compute-receipt-leaf --pact-id <hex> --transition paid|settled|released|refunded \
  --to-seller <stroops> --to-buyer <stroops> [--envelope-hash <hex>] --ledger <u32> [--json]
pact-sign compute-receipt-leaf --input <json|@file> [--json]
```

Recomputes the receipt leaf of a terminal transition. Leave out `--envelope-hash` when the pact has none;
the leaf then uses 32 zero bytes. `--input` takes a `test-vectors/receipt_leaf.json` case.

### `decode-xdr`

```text
pact-sign decode-xdr --type verdict|usage|open-params (--xdr <base64|hex> | --file <path>) \
  [--encoding auto|hex|base64]
```

Decodes the ScVal XDR of a `VerdictAttestation`, `UsageVoucher` or `OpenParams` to JSON. Truncated input,
trailing bytes and the wrong type are errors.

### `batch-verify`

```text
pact-sign batch-verify --kind verdict|usage --input <file|->
```

Verifies one signed record per line, each like
`{"attestation": {...}, "signature": "<hex>", "public_key": "<hex>"}` (`voucher` for usage), and prints a
JSON summary with the line number and reason of every failure. Exits 0 when all verify and 2 when any does
not.
