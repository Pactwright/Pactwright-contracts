# Pactwright — Hashing Specification

Reference for integrators implementing Pactwright hashes in Rust, TypeScript, Python, Go or any
other language. It describes the exact bytes for every file in [`test-vectors/`](../test-vectors/).
The Rust source of truth is [`contracts/pact/src/hashing.rs`](../contracts/pact/src/hashing.rs);
the vector files are generated from it (ADR-015) and drift fails `cargo test`.

## 1. Conventions

- Hash function: **SHA-256**, raw 32 bytes, output as lowercase hex in every vector.
- Byte order: **big-endian** for every integer in every preimage, raw or XDR-encoded.
- Concatenation is written `‖` and means raw byte concatenation with no separators.
- `xdr(x)` means the Soroban `ScVal` XDR encoding of `x`, not the Rust struct's own binary layout.
  The `xdr` field in a vector is exactly the bytes that enter the hash.
- Ed25519 signatures (when present) sign the **32-byte digest**, not the preimage and not the hex
  string. Signatures are 64 bytes. `signer_seed` is the 32-byte private seed; `public_key` and
  `signature` are raw hex.
- `condition_hash` is opaque 32 bytes to the contract. In `condition_hash.json` it is produced by
  canonical JSON (section 10).

### Domain prefixes

Four domain constants are defined in `hashing.rs`. The trailing colon is part of the bytes where
shown.

| Constant | Bytes | Length |
|---|---|---|
| `VERDICT_DOMAIN` | `"pactwright-verdict-v1:"` | 22 |
| `USAGE_DOMAIN` | `"pactwright-usage-v1:"` | 20 |
| `DELIVERY_DOMAIN` | `"pactwright-delivery-v1:"` | 23 |
| `RECEIPT_DOMAIN` | `"pactwright-receipt-v1"` | 21 |

`RECEIPT_DOMAIN` has **no trailing colon**. The next field after the domain is `pact_id`, which is
always exactly 32 bytes, so the domain/payload boundary is unambiguous without a separator. The
constant is kept exactly as it is so every existing receipt leaf and every anchored Merkle root
stays valid; adding a colon would change the hash of every historical receipt. This is recorded in
`docs/AUDIT_REPORT_PRE_PUBNET.md` (domain-separation note). Implementations must use the bytes
above verbatim, colon or no colon.

## 2. ScVal XDR encoding used by the hashes

Only a few `ScVal` variants appear in the vectors. XDR uses 4-byte big-endian tags and lengths.

| Value | Tag (4 bytes) | Payload |
|---|---|---|
| `SCV_BOOL` | `00000000` | 4-byte `00000000` / `00000001` |
| `SCV_U32` | `00000003` | 4-byte unsigned integer |
| `SCV_I128` | `0000000a` | 8-byte signed `hi` (`i64`) then 8-byte unsigned `lo` (`u64`) |
| `SCV_BYTES` | `0000000d` | 4-byte length, then that many bytes |
| `SCV_SYMBOL` | `0000000f` | 4-byte length, then ASCII bytes padded with zero bytes to a multiple of 4 |
| `SCV_MAP` | `00000011` | 4-byte `1` (present), 4-byte entry count, then entries |
| `SCV_ADDRESS` | `00000012` | address type word, then address bytes (below) |

`#[contracttype]` enums are encoded as `SCV_U32` (`00000003` + 4-byte variant number).

### `i128` layout: `{ hi: i64, lo: u64 }`

`SCV_I128` stores 128-bit integers as a signed high 64-bit half and an unsigned low 64-bit half:

```
0000000a | hi (8 bytes, big-endian i64) | lo (8 bytes, big-endian u64)
value = hi * 2^64 + lo
```

| Value | `hi` (hex) | `lo` (hex) |
|---|---|---|
| `0` | `0000000000000000` | `0000000000000000` |
| `7_500_000` | `0000000000000000` | `00000000007270e0` |
| `-1` | `ffffffffffffffff` | `ffffffffffffffff` |
| `i128::MIN` (`-2^127`) | `8000000000000000` | `0000000000000000` |
| `i128::MAX` (`2^127-1`) | `7fffffffffffffff` | `ffffffffffffffff` |

Do not confuse this with `receipt_leaf` (section 8), which writes `i128` as a **raw 16-byte
big-endian two's-complement** integer with no ScVal tag. `verdict_attestation.json` and
`usage_voucher.json` use the `ScVal` form because their structs are XDR-encoded.

### Addresses

`xdr(address)` is `00000012` (SCV_ADDRESS) followed by:

- Contract address (`C...`): type word `00000001`, then 32 raw bytes. Total **40 bytes**.
- Account address (`G...`): type word `00000000`, then key-type word `00000000` (ed25519), then
  the 32-byte public key. Total **44 bytes**.

From `pact_id.json` case 1:

```
contract CACAIBAE... 00000012 00000001 0404040404040404040404040404040404040404040404040404040404040404
buyer    GCFIRY65... 00000012 00000000 00000000 8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c
seller   GCATS5YO... 00000012 00000000 00000000 8139770ea87d175f56a35466c34c7ecccb8d8a91b4ee37a25df60f5b8fc9b394
```

### Structs and enums (`#[contracttype]`)

A `#[contracttype]` struct is a `ScVal::Map`: tag `00000011`, present word `00000001`, entry count
(4 bytes), then `count` map entries. Keys are `SCV_SYMBOL` strings and are sorted **lexicographically
by field name**, not by declaration order. For example `VerdictAttestation` encodes the fields in
the order `amount`, `condition_hash`, `envelope_hash`, `issued_ledger`, `pact_id`, `verdict`.

A `#[contracttype]` enum (including fieldless enums like `Verdict` and `Silence`) is encoded as
`SCV_U32`: `00000003` + 4-byte variant number. `Verdict::Allow = 1`, `Verdict::Deny = 2`;
`Silence::Refund = 1`, `Silence::Pay = 2`.

`SCV_SYMBOL` padding example: `amount` (6 bytes) is written `0000000f 00000006 616d6f756e74
0000`; `condition_hash` (14 bytes) gets 2 pad bytes; `verdict` (7 bytes) gets 1 pad byte.

## 3. `nonce.json`

Formula: `u64_be(sha256(utf8(idempotency_key))[0..8])`.

1. UTF-8 encode `idempotency_key` (no sign, no canonicalisation).
2. SHA-256 the bytes.
3. Take the first 8 bytes of the digest.
4. Interpret them as an unsigned big-endian 64-bit integer.
5. Output is a decimal string in JSON (not hex).

Cases: empty key, `order-1`, `req-7f3a9c`.

## 4. `pact_id.json`

Formula:

```
sha256( xdr(contract) ‖ xdr(buyer) ‖ xdr(seller) ‖ nonce_u64_be ‖ condition_hash )
```

- `contract` is the 40-byte `C...` address of the `pact` contract for M2, or the USDC SAC for M0.
  It binds the id to one deployment and network (ADR-027).
- `xdr(contract)`, `xdr(buyer)`, `xdr(seller)` are the `SCV_ADDRESS` encodings above.
- `nonce` is 8 raw big-endian bytes (not XDR).
- `condition_hash` is 32 raw bytes (not XDR).
- Each vector case includes `preimage` (hex) so the concatenation can be checked before hashing.

Case 1 preimage is 40 + 44 + 44 + 8 + 32 = **168 bytes**. Case 2 has a contract seller (40 bytes)
and is **164 bytes**. Case 3 changes only `contract` and gives a different id.

## 5. `verdict_attestation.json`

Formula:

```
sha256( "pactwright-verdict-v1:" ‖ xdr(VerdictAttestation) )
```

`VerdictAttestation` fields, encoded as an `SCV_MAP` in lexicographic key order:

| Field | ScVal type | Notes |
|---|---|---|
| `amount` | `SCV_I128` | `{ hi: i64, lo: u64 }`; 0 for `Deny` |
| `condition_hash` | `SCV_BYTES` | 32 bytes |
| `envelope_hash` | `SCV_BYTES` | 32 bytes, SHA-256 of the canonical verdict-v1 envelope |
| `issued_ledger` | `SCV_U32` | 4-byte unsigned |
| `pact_id` | `SCV_BYTES` | 32 bytes |
| `verdict` | `SCV_U32` | `Allow = 1`, `Deny = 2` |

The ed25519 signature in the vector signs the 32-byte digest. The `Allow` case's 288-byte `xdr`
breaks down as:

```
  0-  4 ( 4B) 00000011                          SCV_MAP tag
  4- 12 ( 8B) 0000000100000006                  present (1), 6 entries
 12- 48 (36B) 0000000f 00000006 616d6f756e74 0000
              0000000a 0000000000000000 00000000007270e0     amount = 7_500_000
 48-112 (64B) 0000000f 0000000e 636f6e646974696f6e5f68617368 0000
              0000000d 00000020 0202...02                     condition_hash
112-176 (64B) 0000000f 0000000d 656e76656c6f70655f68617368 000000
              0000000d 00000020 0303...03                     envelope_hash
176-208 (32B) 0000000f 0000000d 6973737565645f6c6564676572 000000
              00000003 0001e240                               issued_ledger = 123456
208-264 (56B) 0000000f 00000007 706163745f6964 0000
              0000000d 00000020 0101...01                     pact_id
264-288 (24B) 0000000f 00000007 76657264696374 0000
              00000003 00000001                               verdict = Allow
```

The `Deny` case has the same structure with `amount = 0` and `verdict = 2`.

## 6. `usage_voucher.json`

Formula:

```
sha256( "pactwright-usage-v1:" ‖ xdr(UsageVoucher) )
```

`UsageVoucher` is an `SCV_MAP` with 2 entries in lexicographic order:

- `pact_id`: `SCV_BYTES`, 32 bytes.
- `units`: `SCV_U32`, 4-byte unsigned.

Cases use units `0`, `12`, and `u32::MAX` (`4294967295`). The `xdr` field is 92 bytes for every case
(the struct is fixed size). The buyer's `meter_key` signs the 32-byte digest.

## 7. `delivery_receipt.json`

Formula:

```
sha256( "pactwright-delivery-v1:" ‖ pact_id ‖ sha256(body) )
```

- `pact_id` is 32 raw bytes.
- `body` is the exact HTTP response body bytes; `body_sha256` is `sha256(body)` as 32 raw bytes.
- Preimage length is 23 + 32 + 32 = **87 bytes**.
- The vector's `body_utf8` is `{"translated":"ola mundo"}` (24 bytes), whose SHA-256 is
  `cc4fa00fc26978ebd5053f023a926665d39f7482ca72e7ea4f44ec797ad633ca`.
- HTTP header form: `X-Pactwright-Delivery: sha256=<hex body hash>; sig=<base64 ed25519 signature>`
  where the signature covers the 32-byte digest. The seller's `deliveryKey` signs it.

## 8. `receipt_leaf.json`

Formula:

```
sha256( "pactwright-receipt-v1" ‖ pact_id ‖ transition_u32 ‖ to_seller_i128
        ‖ to_buyer_i128 ‖ (envelope_hash or 32 zero bytes) ‖ ledger_u32 )
```

- Domain: 21 bytes, **no trailing colon** (section 1).
- `pact_id`: 32 raw bytes.
- `transition_u32`: 4-byte unsigned. `1 = Paid` (M0 exact), `2 = Settled`, `3 = Released`,
  `4 = Refunded`.
- `to_seller_i128`, `to_buyer_i128`: raw **16-byte big-endian two's complement**, not ScVal.
  Negative amounts encode as all-ones high bytes (`-1` = 32 `ff` bytes).
- `envelope_hash`: 32 raw bytes, or 32 zero bytes when the JSON input is `null`. It is never omitted.
- `ledger_u32`: 4-byte unsigned.
- Total preimage: 21 + 32 + 4 + 16 + 16 + 32 + 4 = **125 bytes**.
- One leaf per terminal transition; the Merkle tree is in section 9.

## 9. `merkle.json`

Leaf nodes are the 32-byte `receipt_leaf` digests. Internal node:

```
node(a, b) = sha256( min(a, b) ‖ max(a, b) )
```

`min`/`max` compare the 32-byte digests **bytewise** (unsigned lexicographic). Pairing is
order-independent: swapping `a` and `b` gives the same node. A proof is the list of sibling hashes
from the leaf upward; because pairing is sorted, no left/right direction bits are needed.

- Case 1 (`pair (order-independent)`): a = `02...02`, b = `01...01`; the node is the hash of
  `01...01 ‖ 02...02`.
- Case 2 (`4-leaf tree`): leaves `01...01` through `04...04`. Level 1 hashes `leaf0 ‖ leaf1` and
  `leaf2 ‖ leaf3`; root hashes the sorted pair of those two nodes. `proof_for_leaf_0` is
  `[leaf1, node34]`.
- Odd-count trees are **not** generalised here. The rule is deferred to ROADMAP K-04; the vendored
  `ReceiptAnchor` contract and Accensa's off-chain SDK are the authority for odd trees.

## 10. `condition_hash.json`

Produced by Pactwright-Kit (Witness `conditionHash()`), not by the contract crate. The contract
receives the resulting 32 bytes and treats them as opaque.

Formula: `sha256( canonical_json(condition) )`, where the canonical string is UTF-8 and:

- Object keys are sorted lexicographically at every nesting level.
- No whitespace is added: separators are `,` and `:`.
- Arrays keep their input order.
- Strings are emitted as valid UTF-8 without extra escaping (non-ASCII characters stay raw).
- Amount and numeric values that are strings in the input stay strings (`"maxAmount": "290"`).
- Each case includes the exact `canonical` string, so it can be hashed directly to verify `output`.

Three cases: a purchase condition, a task condition, and a `document.translation` condition.

## 11. `release_rule.json`

This file is **not a hash**. It records what the contract's `release` answers for each combination of
state, metering, silence policy and ledger, produced by calling the contract in a test
environment. It lets a copy of the rule (for example Studio's `lib/release.ts`) be checked against
real contract behaviour.

Outputs are strings:

- `released` — the call succeeded and returned the escrow to the buyer.
- `not_releasable` — error `10` (`Error::NotReleasable`).
- `invalid_state` — error `4` (`Error::InvalidState`, a terminal pact).

The rule (strict `>` on both deadlines):

1. Terminal state (`Settled` or `Released`) → `invalid_state`.
2. `Denied` → `released`.
3. `Funded` or `Allowed`, and `ledger > settle_deadline` → `released`.
4. `Funded`, not metered, `Silence::Refund`, and `ledger > verdict_deadline` → `released`.
5. Otherwise → `not_releasable`.

Cases include ledgers `verdict_deadline - 1`, `verdict_deadline`, `verdict_deadline + 1`,
`settle_deadline`, and `settle_deadline + 1` so the exact boundary is pinned.
