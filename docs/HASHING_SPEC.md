# Hashing specification

Byte-level recipes for every hash Pactwright produces, written so a Rust, TypeScript, Python
or Go implementation can reproduce `test-vectors/*.json` without reading the Soroban contract
source. The sources of truth are [`contracts/pact/src/hashing.rs`](../contracts/pact/src/hashing.rs)
and the vector files themselves; `cargo test` fails when the two disagree (ADR-015). The Kit's
`@pactwright/core` `hashing.ts` must produce the same bytes and runs the same vectors.

Each recipe below was checked against every case in its vector file, byte for byte, including
the `preimage` and `xdr` fields the vectors carry so a mismatch can be located without guessing.

## 1. Vector files

The contract owns seven hash vector files:

| Vector file | Digest it pins | Bytes hashed | Rust test that generates it |
|---|---|---|---|
| `nonce.json` | idempotency-key nonce | `u64` (8 bytes, not a hash output) | `vectors::nonce_vectors` |
| `pact_id.json` | `pact_id` | 40 + 40 + 40 + 8 + 32 = 160 bytes | `vectors::pact_id_vectors` |
| `verdict_attestation.json` | verifier-signed verdict message | 22 + XDR (`ScVal`) | `vectors::verdict_attestation_vectors` |
| `usage_voucher.json` | buyer meter-key usage message | 20 + XDR (`ScVal`) | `vectors::usage_voucher_vectors` |
| `delivery_receipt.json` | seller-signed delivery message | 23 + 32 + 32 = 87 bytes | `vectors::delivery_receipt_vectors` |
| `receipt_leaf.json` | Merkle leaf per terminal transition | 21 + 32 + 4 + 16 + 16 + 32 + 4 = 125 bytes | `vectors::receipt_leaf_vectors` |
| `merkle.json` | Merkle node / root / proof | 32 + 32 = 64 bytes per node | `vectors::merkle_vectors` |

Two more files live in `test-vectors/` but are not contract-computed hashes:
`condition_hash.json` (canonical-JSON hash defined by Pactwright-Kit, §10) and
`release_rule.json` (a behaviour table produced by calling `release`, §11). Both are described
here so every file in the directory has a documented layout.

## 2. Conventions

- **Hash:** SHA-256, 32-byte digest. Hex in every vector and in this document is lowercase.
- **Concatenation:** written `‖`; the bytes are joined with no separator and no length prefix
  unless a rule below says otherwise.
- **Endianness:** every integer is big-endian (most significant byte first), in both the raw
  fixed-width form and the XDR form. There are no little-endian fields anywhere.
- **Two integer encodings:** `nonce`, `pact_id` and `receipt_leaf` use raw big-endian bytes
  (`u32` = 4 bytes, `u64` = 8 bytes, `i128` = 16 bytes two's complement). The signed XDR
  messages (`verdict_attestation`, `usage_voucher`) encode integers as the Soroban XDR `ScVal`
  type instead — see §3.4. Do not mix them up: an `i128` of 7,500,000 is
  `000000000000000000000000007270e0` raw, but `0000000a000000000000000000000000007270e0` as
  a `ScVal` (the 4-byte type tag is added).
- **Domain separation:** four ASCII prefixes, no NUL terminator:

  | Prefix | Bytes | Used by |
  |---|---|---|
  | `pactwright-verdict-v1:` | 22 | `verdict_attestation.json` |
  | `pactwright-usage-v1:` | 20 | `usage_voucher.json` |
  | `pactwright-delivery-v1:` | 23 | `delivery_receipt.json` |
  | `pactwright-receipt-v1` | 21 | `receipt_leaf.json` — **no trailing colon**, see §8 |

  The three prefixes that end in `:` have it as part of the domain string; `receipt_leaf` does
  not (§8.3). `pact_id` and `merkle` have no domain prefix.

## 3. XDR and `ScVal` encoding

Soroban values travel as XDR `ScVal` (RFC 4506: every value is 4-byte aligned). Only the
following `ScVal` type tags appear in the vectors; the tag is a 4-byte big-endian `u32` at the
start of the value.

| Type | Tag (hex) | Layout after the tag | Used for |
|---|---|---|---|
| `SCV_BOOL` | `00000000` | `u32` 0 or 1 | booleans in `opened` payloads (not in a signed digest) |
| `SCV_U32` | `00000003` | 4-byte BE value | `units`, `issued_ledger`, enum discriminants |
| `SCV_I128` | `0000000a` | 8-byte `hi` + 8-byte `lo` (§3.4) | `amount` |
| `SCV_BYTES` | `0000000d` | `u32` length + bytes + zero pad to a 4-byte boundary | `pact_id`, `condition_hash`, `envelope_hash` |
| `SCV_STRING` | `0000000e` | `u32` length + UTF-8 + zero pad | strings (not in a signed digest) |
| `SCV_SYMBOL` | `0000000f` | `u32` length + ASCII + zero pad | map keys |
| `SCV_VEC` | `00000010` | `u32` present flag, `u32` count, count values | not used by the signed structs |
| `SCV_MAP` | `00000011` | `u32` present flag, `u32` count, count (key, value) pairs | every `#[contracttype]` struct |
| `SCV_ADDRESS` | `00000012` | `u32` address type + payload (§3.5) | addresses in `pact_id`'s preimage |

### 3.1 Bytes (`SCV_BYTES`)

`0000000d` + `u32` length (32 → `00000020`) + the 32 bytes. A 32-byte value needs no padding.
Example, `pact_id` of `01` × 32:
`0000000d00000020` + `0101010101010101010101010101010101010101010101010101010101010101`.

### 3.2 Symbols (`SCV_SYMBOL`)

`0000000f` + `u32` byte length + ASCII bytes + zero bytes until the total is a multiple of 4.
`amount` (6 bytes) is `0000000f` `00000006` `616d6f756e74` `0000`; `verdict` (7 bytes) is
`0000000f` `00000007` `76657264696374` `00`.

### 3.3 `u32` (`SCV_U32`)

`00000003` + 4-byte big-endian value. `issued_ledger = 123456` is `00000003` `0001e240`;
`Verdict::Allow` is `00000003` `00000001`.

### 3.4 `i128` (`SCV_I128`) — `{ hi: i64, lo: u64 }`

This is the layout integrators get wrong most often. Soroban does **not** encode an `i128` as
one 16-byte two's-complement word. The `SCV_I128` arm is an XDR `Int128Parts`:

```
0000000a            type tag SCV_I128 (10)
<hi: i64, 8 bytes>  signed, big-endian, two's complement
<lo: u64, 8 bytes>  unsigned, big-endian
```

and the value is `hi * 2^64 + lo`. Read it as:

- take the 16 bytes after the tag as an unsigned 128-bit big-endian integer `u`;
- if `hi` (the first 8 bytes) has its top bit set, the value is `u - 2^128`; otherwise it is `u`.

Examples from the vectors and the contract:

| Value | `hi` | `lo` | Bytes after `0000000a` |
|---|---|---|---|
| `0` | `0` | `0` | `0000000000000000 0000000000000000` |
| `7500000` | `0` | `7500000` | `0000000000000000 00000000007270e0` |
| `-1` | `-1` | `2^64 - 1` | `ffffffffffffffff ffffffffffffffff` |
| `i128::MIN` | `-2^63` | `0` | `8000000000000000 0000000000000000` |

To encode: `hi = (value >> 64)` as a signed `i64` (arithmetic shift), `lo = value as u64`
(the low 64 bits). In Python: `hi = value >> 64; lo = value & (2**64 - 1)`, then
`hi.to_bytes(8, "big", signed=True) + lo.to_bytes(8, "big")`. In TypeScript with `BigInt`:
`BigInt.asIntN(64, value >> 64n)` and `BigInt.asUintN(64, value)`.

This applies to the `ScVal` messages only. `receipt_leaf` (§8) writes `i128` as a single
16-byte two's-complement big-endian word with no type tag (`i128::to_be_bytes()`).

### 3.5 Addresses (`SCV_ADDRESS`)

`00000012` + the address as an XDR `ScAddress` union, discriminated by a 4-byte `u32`:

- `SC_ADDRESS_TYPE_ACCOUNT` = `00000000`: an `AccountId`, which is itself a union — the
  `PublicKeyType` word `00000000` (`PUBLIC_KEY_TYPE_ED25519`) followed by the 32-byte ed25519
  public key. Total 4 + 4 + 4 + 32 = 44 bytes:

  ```
  00000012 00000000 00000000 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c
  ```

  That is the buyer `GCFIRY65OQE7DFP5KLNS2PF2LVZMUZYJX4OZIEQ36N2IQANUB5XVYOJR` in
  `pact_id.json` case 1.

- `SC_ADDRESS_TYPE_CONTRACT` = `00000001`: the 32-byte contract id hash directly, with no key
  type word. Total 4 + 4 + 32 = 40 bytes:

  ```
  00000012 00000001 0404040404040404040404040404040404040404040404040404040404040404
  ```

  That is the contract `CACAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAIBAEAQCAINCW` in
  `pact_id.json` case 1.

The two forms differ in length (44 vs 40 bytes). The extra `00000000` for accounts is the
`AccountId` key type, not padding.

Converting strkey (`G...` / `C...`) to the 32-byte payload: base32-decode with the RFC 4648
alphabet `ABCDEFGHIJKLMNOPQRSTUVWXYZ234567` (no padding); byte 0 is the version
(`G` = `0x30` = `6 << 3`, `C` = `0x10` = `2 << 3`), bytes 1..33 are the payload, and bytes
33..35 are a CRC-16/XMODEM (polynomial `0x1021`, initial value `0`) of bytes 0..33 stored
little-endian. Encode by reversing that and rendering the checksum back as `G...`/`C...`.

### 3.6 Structs are `SCV_MAP`s sorted by field name

A `#[contracttype]` struct is an `SCVal` map. The layout is:

```
00000011          SCV_MAP (17)
00000001          optional-present flag (XDR optional pointer: 1 = the map follows)
<count: u32>      number of fields
key, value        repeated `count` times; key is a ScSymbol, value is the field's ScVal
```

Entries are ordered by **key bytes ascending** (lexicographic by field name), not by the order
the fields are declared in Rust. `VerdictAttestation` is declared `pact_id, condition_hash,
envelope_hash, verdict, amount, issued_ledger` but encodes as `amount, condition_hash,
envelope_hash, issued_ledger, pact_id, verdict`.

The same optional-present word precedes the element count of `SCV_VEC` (`00000010`); none of
the signed structs contains a vector.

Enums with a numeric representation (`Verdict`, `Silence`, `PactState`, `ReleaseReason`) encode
as `SCV_U32` of their discriminant: `Verdict::Allow = 1`, `Verdict::Deny = 2`.

## 4. `nonce.json` — idempotency-key nonce

```
nonce = u64_be(sha256(utf8(idempotency_key))[0..8])
```

1. UTF-8 encode the idempotency key (may be empty).
2. SHA-256 it.
3. Take the first 8 bytes of the digest and read them as a big-endian `u64`.

The output in the vector is that integer as a **decimal string**, not hex. Only the first 8
bytes are used; the remaining 24 are ignored. This is the `nonce` field of `OpenParams` and
the value hashed into `pact_id`. It is not a security primitive — its job is to make retries of
the same logical purchase reuse one `pact_id`.

## 5. `pact_id.json` — pact identifier

```
pact_id = sha256( xdr(contract) ‖ xdr(buyer) ‖ xdr(seller) ‖ nonce_u64_be ‖ condition_hash )
```

| Field | Encoding | Bytes |
|---|---|---|
| `contract` | `ScVal` address (§3.5): 44 bytes for `G...`, 40 for `C...` | 40 or 44 |
| `buyer` | `ScVal` address | 40 or 44 |
| `seller` | `ScVal` address | 40 or 44 |
| `nonce` | raw `u64` big-endian — **not** a `ScVal` | 8 |
| `condition_hash` | raw 32 bytes — **not** a `ScVal` (`BytesN<32>` directly) | 32 |

Notes:

- `contract` binds the id to one deployment on one network (ADR-027, audit finding H-02). A
  Soroban contract address is derived from the network passphrase, so the same terms under
  another contract or another network give a different `pact_id`. For an M2 escrow pact
  `contract` is the `pact` contract; for M0 (paid directly through the token) it is the USDC
  SAC contract address. Case 3 of the vector repeats case 1's buyer, seller, nonce and
  `condition_hash` under a different contract and pins the different id.
- `nonce` is the raw 8-byte big-endian integer. Encoding it as a `ScVal` (which would add a
  `00000005` tag) is the most common mistake; the `preimage` field of the vector lets you
  diff your bytes.
- `condition_hash` is 32 raw bytes, already a hash (the contract treats it as opaque; §10).
- The vector's `preimage` is the 160-byte concatenation before hashing; hash it and compare
  with `output`.

## 6. `verdict_attestation.json` — verifier-signed verdict

```
digest = sha256( "pactwright-verdict-v1:" ‖ xdr(VerdictAttestation) )
signature = Ed25519(signer_seed, digest)
```

The 22-byte domain prefix is followed by the `ScVal` map of `VerdictAttestation` (§3.6), six
entries in key order:

| Key | `ScVal` type | Vector input | Notes |
|---|---|---|---|
| `amount` | `SCV_I128` (§3.4) | `"7500000"` (decimal string) | `0` on `Deny` |
| `condition_hash` | `SCV_BYTES` (32) | 64 hex chars | |
| `envelope_hash` | `SCV_BYTES` (32) | 64 hex chars | sha256 of the canonical verdict-v1 envelope |
| `issued_ledger` | `SCV_U32` | `123456` (number) | |
| `pact_id` | `SCV_BYTES` (32) | 64 hex chars | |
| `verdict` | `SCV_U32` | `"Allow"` / `"Deny"` | `Allow = 1`, `Deny = 2` |

The 288-byte `xdr` of the `Allow` case, annotated:

```
000000110000000100000006                                                          SCV_MAP (17), present, 6 entries
0000000f00000006616d6f756e740000                                                  symbol "amount"
0000000a000000000000000000000000007270e0                                          SCV_I128 (10), hi=0, lo=7500000
0000000f0000000e636f6e646974696f6e5f686173680000                                  symbol "condition_hash"
0000000d000000200202020202020202020202020202020202020202020202020202020202020202  SCV_BYTES (13), len 32, 32 bytes
0000000f0000000d656e76656c6f70655f68617368000000                                  symbol "envelope_hash"
0000000d000000200303030303030303030303030303030303030303030303030303030303030303  SCV_BYTES (13), len 32, 32 bytes
0000000f0000000d6973737565645f6c6564676572000000                                  symbol "issued_ledger"
000000030001e240                                                                  SCV_U32 (3), 123456
0000000f00000007706163745f696400                                                  symbol "pact_id"
0000000d000000200101010101010101010101010101010101010101010101010101010101010101  SCV_BYTES (13), len 32, 32 bytes
0000000f000000077665726469637400                                                  symbol "verdict"
0000000300000001                                                                  SCV_U32 (3), 1 = Allow
```

Signing: the 32-byte digest is the Ed25519 **message** (standard PureEdDSA over 32 bytes; the
scheme's own SHA-512 hashing happens inside Ed25519 as usual). The vector carries `signer_seed`
(32 bytes, here `07` × 32), the derived `signer_public_key` and the 64-byte `signature`, so a
signing and a verification path can both be checked. On-chain the contract verifies with the
verifier key snapshotted at `open`, not with the seed; the seed is only the vector fixture.

## 7. `usage_voucher.json` — buyer meter-key usage

```
digest = sha256( "pactwright-usage-v1:" ‖ xdr(UsageVoucher) )
signature = Ed25519(meter_key seed, digest)
```

`UsageVoucher` is a two-entry `ScVal` map, keys in order `pact_id`, `units`:

| Key | `ScVal` type | Vector input |
|---|---|---|
| `pact_id` | `SCV_BYTES` (32) | 64 hex chars |
| `units` | `SCV_U32` | `0`, `12`, `4294967295` |

`units` is a cumulative `u32`; the three cases pin the zero, small and maximum values. The
`xdr` field is the encoded map, 92 bytes in every case (12-byte map header, a 16-byte key
and 40-byte value for `pact_id`, a 16-byte key and 8-byte value for `units`), the signer seed
is `09` × 32,
and `signature` is over the digest as in §6. The signer is the buyer's per-pact `meter_key`.

## 8. `receipt_leaf.json` — Merkle leaf

```
leaf = sha256( "pactwright-receipt-v1" ‖ pact_id ‖ transition_u32 ‖ to_seller_i128
               ‖ to_buyer_i128 ‖ envelope_hash_or_zero ‖ ledger_u32 )
```

All integers are **raw big-endian**, not `ScVal`; the domain has no colon.

| Field | Encoding | Bytes |
|---|---|---|
| domain | ASCII `pactwright-receipt-v1` (21 bytes, no trailing `:`) | 21 |
| `pact_id` | raw 32 bytes | 32 |
| `transition` | `u32` big-endian: `1` paid, `2` settled, `3` released, `4` refunded | 4 |
| `to_seller` | `i128` big-endian two's complement, 16 bytes (`i128::to_be_bytes()`) | 16 |
| `to_buyer` | `i128` big-endian two's complement, 16 bytes | 16 |
| `envelope_hash` | 32 raw bytes, or 32 zero bytes when the vector input is `null` | 32 |
| `ledger` | `u32` big-endian | 4 |

Total preimage: 21 + 32 + 4 + 16 + 16 + 32 + 4 = **125 bytes**. One leaf is anchored per
terminal transition (ADR-013); a paid M0 pact anchors transition 1, a settled escrow pact
transition 2, `release` transition 3, a refund transition 4.

### 8.1 The `i128` here is not the `ScVal` `i128`

`to_seller` and `to_buyer` are 16-byte two's-complement big-endian words with no type tag and
no `{ hi, lo }` split — the same bytes Rust's `i128::to_be_bytes()` produces.

- `0` → `00000000000000000000000000000000`
- `7500000` → `000000000000000000000000007270e0`
- `-1` → `ffffffffffffffffffffffffffffffff`
- `i128::MIN` → `80000000000000000000000000000000`

In Python: `(value & (2**128 - 1)).to_bytes(16, "big")`. In TypeScript: `BigInt.asUintN(128,
value)` then 16 big-endian bytes.

### 8.2 `null` envelope hash

Every case carries `envelope_hash` as 64 hex characters or `null`. `null` means the 32 zero
bytes are written in that position — the field is always present and always 32 bytes wide
(the `paid (M0)` and `refunded` cases use the zeros; `settled, partial` and `released` carry a
hash). It is never omitted, so the preimage length never changes.

### 8.3 Why `pactwright-receipt-v1` has no trailing colon

The other three domains end with `:` (`pactwright-verdict-v1:`, `pactwright-usage-v1:`,
`pactwright-delivery-v1:`), and `RECEIPT_DOMAIN` in `hashing.rs` does not. That is deliberate
to keep, not a typo to fix:

- The constant is `b"pactwright-receipt-v1"` and the bytes after it are the fixed-width 32-byte
  `pact_id`, so the domain boundary is unambiguous without a separator: no second preimage can
  shift the domain into the pact id. The colon in the other three is part of their constant
  strings, not a separator the format requires.
- The pre-audit report (`docs/AUDIT_REPORT_PRE_PUBNET.md`, `RECEIPT_DOMAIN` note) records the
  inconsistency and that it was kept intact to preserve test-vector compatibility with existing
  tooling and any leaf already anchored.
- Adding a colon would change every leaf, break `receipt_leaf.json`, and invalidate any
  anchored Merkle root. New domains should follow the colon convention; this one is frozen.

## 9. `merkle.json` — Merkle tree

```
node(a, b) = sha256( min(a, b) ‖ max(a, b) )
```

- `a` and `b` are 32-byte digests; `min`/`max` compare them **bytewise** (unsigned lexical
  order of the 32 bytes — identical to comparing lowercase hex strings).
- The pairing is order-independent: `node(a, b) == node(b, a)`, pinned by the
  `pair (order-independent)` case (inputs `b`, `a`; output is the same node).
- `4-leaf tree`: `n12 = node(l0, l1)`, `n34 = node(l2, l3)`, `root = node(n12, n34)`;
  `proof_for_leaf_0 = [l1, n34]`.
- Proof verification for leaf `i`: start with `current = leaf`; for each element `p` in the
  proof: `current = node(current, p)`; the proof is valid when the final `current` equals the
  root. Because `node` sorts its inputs, the proof does not need left/right direction bits.
- **Odd-count trees** are not pinned by this file. The `notes` field of `merkle.json` defers the
  odd-leaf rule to ROADMAP K-04 (Accensa's off-chain SDK); the on-chain ReceiptAnchor WASM is
  the authority for what a certificate can contain and is exercised by
  `contracts/pact/src/test/integration_receipt_anchor.rs`. Do not generalise a rule from the
  even-count cases alone.

The leaf that enters the tree is the `receipt_leaf` digest of §8.

## 10. `condition_hash.json` — canonical-JSON condition hash (Kit)

`condition_hash` is not computed by the contract; the contract stores the 32 bytes opaquely.
It comes from Pactwright-Kit (Witness `conditionHash()`), which hashes the **canonical JSON**
of the `condition` object:

```
condition_hash = sha256( utf8( canonical_json(condition) ) )
```

Canonical JSON, as pinned by the three cases (purchase, task, document translation):

- object keys sorted ascending at every nesting level (the sample reorders `kind`, `payer`,
  `receiver`, … into `asset`, `category`, `evidence`, `items`, `kind`, `maxAmount`, `payer`, …);
- no insignificant whitespace: `,` and `:` separators only, no spaces, no trailing newline;
- arrays keep their input order (order is significant inside an array);
- strings are UTF-8 as-is: non-ASCII characters stay literal (`electrodomésticos`,
  `Crédito`), not `\u` escapes;
- amounts and dates are already strings in the condition (`"maxAmount": "290"`,
  `"notBefore": "2026-10-25T00:00:00Z"`), so no number-formatting rule is exercised by these
  cases — a producer must keep them strings rather than introduce JSON numbers;
- each case carries its `canonical` string next to the object, so an implementation can compare
  the canonical form before hashing. Check `sha256(canonical)` first when a case fails.

## 11. `release_rule.json` — release behaviour table (not a hash)

This file pins what `release(pact_id)` answers, not a digest. It was generated by calling the
contract in a test environment, so it is what the contract actually does, and a copy of the
rule elsewhere (Studio's `lib/release.ts`) can be checked against it. Each case gives `state`,
`metered`, `silence`, `verdict_deadline`, `settle_deadline` and `ledger`; the `output` is one
of:

| Output | Meaning |
|---|---|
| `released` | `release` succeeded and paid the cap to the buyer |
| `not_releasable` | refused with `Error::NotReleasable` (`Error(Contract, #10)`) |
| `invalid_state` | refused with `Error::InvalidState` (`Error(Contract, #4)`) because the pact is terminal |

The rule the 55 cases cover: `release` succeeds when the state is `Denied`; or the state is
`Funded`/`Allowed` and `ledger > settle_deadline`; or the state is `Funded`, the pact is not
metered, `silence = Refund` and `ledger > verdict_deadline`. Every boundary is strict `>`: at
`ledger == verdict_deadline` and `ledger == settle_deadline` the refusal stands, and one ledger
later the release succeeds.

## 12. Implementation checklist

- [ ] SHA-256 only; hex output lowercase; compare digests as bytes.
- [ ] Big-endian everywhere; no little-endian fields.
- [ ] `nonce`: first 8 bytes of the digest, `u64` big-endian, printed in decimal.
- [ ] `pact_id`: nonce is raw 8 bytes, `condition_hash` is raw 32 bytes; addresses are `ScVal`
      addresses (44 bytes for `G...`, 40 for `C...`).
- [ ] `ScVal` `i128` is `0000000a` + `i64 hi` + `u64 lo`; raw `i128` (receipt leaf) is 16-byte
      two's complement. Do not use one where the other belongs.
- [ ] `#[contracttype]` structs are `SCV_MAP` with the `00000001` present word and fields in
      lexicographic key order.
- [ ] Ed25519 signs the 32-byte digest as the message.
- [ ] `receipt_leaf`: domain has no trailing colon; `envelope_hash: null` becomes 32 zero bytes.
- [ ] Merkle nodes sort their two children bytewise and fold proofs without direction bits.

## 13. Running the vectors

Rust (regenerates and compares `test-vectors/*.json` from the contract code; requires the
workspace toolchain):

```bash
cargo test --locked -p pactwright-pact vectors
cargo test --locked -p pactwright-pact vectors_spec_sync
```

`vectors_spec_sync` fails if a `.json` file exists in `test-vectors/` whose name this document
does not mention, so a new vector cannot land without a byte layout here.
`PACTWRIGHT_WRITE_VECTORS=1 cargo test vectors` (or `scripts/gen_vectors.sh`) rewrites the files
when the contract changes; never edit them by hand.
