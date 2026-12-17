# Events

Defined in `contracts/pact/src/events.rs` with `#[contractevent]`. Every event has the topics
`("pact", <name>)`; fields are the event's data. Indexers (Pactwright-studio S-02) decode these.

| Event (`<name>`) | Emitted by | Fields |
|---|---|---|
| `opened` | `open` | `pact_id: BytesN<32>`, `buyer: Address`, `seller: Address`, `cap: i128`, `condition_hash: BytesN<32>`, `metered: bool`, `silence: Silence`, `verdict_deadline: u32`, `settle_deadline: u32` |
| `verdict` | `record_verdict` | `pact_id`, `verdict: Verdict` (Allow = 1, Deny = 2), `amount: i128`, `envelope_hash: BytesN<32>` |
| `settled` | `settle` | `pact_id`, `to_seller: i128`, `to_buyer: i128` |
| `meter_closed` | `close_meter` | `pact_id`, `units: u32`, `to_seller: i128`, `to_buyer: i128` |
| `released` | `release` | `pact_id`, `reason: ReleaseReason` (Denied = 1, Silence = 2, Deadline = 3), `to_buyer: i128` |
| `verifier_set` | `set_verifier` | `key: BytesN<32>` |

Amounts are stroops of the configured token (USDC SAC, 7 decimals). Exactly one of `settled`,
`meter_closed` or `released` is emitted per pact (invariant 1), and its amounts sum to `cap`
(invariant 2). Topics are a public interface: changing one is a breaking change.

## Decoded testnet examples

These examples were read from the deployed `pact` contract
`CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6` on 2026-12-16. Each is decoded from the
contract event in the named real testnet transaction's metadata: the M2 DENY run (ledgers
5451319–5451321) and the M2 partial-settle run (ledger 5451317). Amounts are decimal stroops of
the USDC SAC (`CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA`; 10,000,000 stroops =
1 USDC). Byte fields are shown as lowercase hex; enum values use the numbers in the table above.
In raw `getEvents` responses both `topic` and `value` are base64 XDR `ScVal`s; the JSON below is
their decoded form (`topics` are `pact` and the event name, `data` is the map).

### `opened`

Transaction `9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce`, ledger 5451319:
[stellar.expert](https://stellar.expert/explorer/testnet/tx/9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce)

```json
{
  "topics": ["pact", "opened"],
  "data": {
    "pact_id": "e2a1254b40e7696b7043a576a66187068b1ed5dcc3ff888ee0213158703022f8",
    "buyer": "GAVALZ3QDIMYPBCGPYPWKV62RKA4MU7GQLQDR37HV4LWOBBLAVMPL4D6",
    "seller": "GBRFGV74ZG5MVU4WZP73XLACNDGE5B43PASCUHJODD744MC6GMYKAX5O",
    "cap": "10000000",
    "condition_hash": "c7d57159b79c30a5886f8d788eb1e52bdad4dd316bd5694c3540db53fc5c1806",
    "metered": false,
    "silence": 1,
    "verdict_deadline": 5451437,
    "settle_deadline": 5452037
  }
}
```

`cap` is `"10000000"` stroops (1 USDC), `silence: 1` is `Silence::Refund`, and the transaction
also carries the 10,000,000-stroop USDC transfer from the buyer to the contract's escrow.

### `verdict`

Transaction `d53cc6336940ff01b7af6caab8f39dc8bd12ab43fda8eee76d52e355809e096a`, ledger 5451320:
[stellar.expert](https://stellar.expert/explorer/testnet/tx/d53cc6336940ff01b7af6caab8f39dc8bd12ab43fda8eee76d52e355809e096a)

```json
{
  "topics": ["pact", "verdict"],
  "data": {
    "pact_id": "e2a1254b40e7696b7043a576a66187068b1ed5dcc3ff888ee0213158703022f8",
    "verdict": 2,
    "amount": "0",
    "envelope_hash": "694c877e19dbd1d0c7d60dff8224571d385e4ff43065cff25a07269695e941cb"
  }
}
```

`verdict: 2` is `Verdict::Deny`; its `amount` is `"0"` (allow amounts are non-zero).

### `settled`

Transaction `18ea30d9838dbbaa774aeffc44c55abc91e79fc69659fcc81b73fda4f2b05496`, ledger 5451317
(the M2 partial-settle run):
[stellar.expert](https://stellar.expert/explorer/testnet/tx/18ea30d9838dbbaa774aeffc44c55abc91e79fc69659fcc81b73fda4f2b05496)

```json
{
  "topics": ["pact", "settled"],
  "data": {
    "pact_id": "fb3182676597e10a7a90c7bcd346322043c3e48d04adc0afed8751d2b755b0d5",
    "to_seller": "7500000",
    "to_buyer": "2500000"
  }
}
```

`to_seller` (7,500,000 stroops = 0.75 USDC) and `to_buyer` (2,500,000 stroops = 0.25 USDC)
sum to the 10,000,000-stroop cap; the transaction carries both USDC transfers out of escrow.

### `released`

Transaction `eae7c7118268818c9ff700a724647c0713295bd74e945f89f9c1aece572c7bcc`, ledger 5451321:
[stellar.expert](https://stellar.expert/explorer/testnet/tx/eae7c7118268818c9ff700a724647c0713295bd74e945f89f9c1aece572c7bcc)

```json
{
  "topics": ["pact", "released"],
  "data": {
    "pact_id": "e2a1254b40e7696b7043a576a66187068b1ed5dcc3ff888ee0213158703022f8",
    "reason": 1,
    "to_buyer": "10000000"
  }
}
```

`reason: 1` is `ReleaseReason::Denied`, and `to_buyer` is the full 10,000,000-stroop cap
returned to the buyer (the transaction also carries that USDC transfer from the contract to the
buyer).

### `meter_closed`

No testnet example yet: the deployed contract's event history has no `meter_closed` event (see
below and `LAUNCH_METRICS.md`).

### `verifier_set`

No testnet example yet: the deployed contract's event history has no `verifier_set` event (see
below and `LAUNCH_METRICS.md`).

## How to read these yourself

### Live events with Soroban RPC `getEvents`

Post to the testnet RPC (`https://soroban-testnet.stellar.org`) with the filter narrowed to the
`pact` contract:

```bash
curl -s https://soroban-testnet.stellar.org \
  -H 'Content-Type: application/json' \
  -d '{
    "jsonrpc": "2.0",
    "id": 1,
    "method": "getEvents",
    "params": {
      "startLedger": 5523057,
      "filters": [
        {
          "type": "contract",
          "contractIds": ["CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6"]
        }
      ]
    }
  }'
```

`startLedger` must be inside the RPC's retention window (currently 120,960 ledgers, about 7 days;
`getLatestLedger` returns the current `sequence` and `getHealth` reports the range). Page the
result with the last event's `pagingToken` as `cursor` to read further, and decode each event's
`topic` and `value` (base64 `ScVal`) with Stellar CLI 28.1.0:

```bash
echo 'AAAADwAAAAh0cmFuc2Zlcg==' | stellar xdr decode --type ScVal --input single-base64 --output json
# {"symbol":"transfer"}
```

### Older transactions (outside RPC retention)

The examples above are from 2026-10-29, older than the RPC's 7-day retention, so their events were
read from each transaction's metadata, fetched from the Stellar Expert explorer API and decoded
with the same Stellar CLI:

```bash
TX=9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce
curl -s "https://api.stellar.expert/explorer/testnet/tx/$TX" \
  | jq -r .meta \
  | stellar xdr decode --type TransactionMeta --input single-base64 --output json \
  | jq '.v4.operations[0].events[] | select(.contract_id != null)'
```

The `pact` events are the entries whose `contract_id` is
`CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6`; the others are the USDC SAC transfer
events from the same invocation. To check which event types exist at all, the contract's full
event history (210 events at the time of writing, via Stellar Expert's contract events API)
contains only `opened` (79), `verdict` (55), `settled` (36) and `released` (40) — hence no
`meter_closed` or `verifier_set` example above.
