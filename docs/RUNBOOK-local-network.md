# Runbook: run a pact on a local network (ROADMAP XC-23)

Empty machine to an opened and settled pact, on a token this guide deploys itself instead of
testnet USDC. Every command below was run while the page was written, against a container
cold-started from nothing, and the outputs are pasted from that one run — addresses are the only
thing that will differ on your machine, because they come from freshly generated keys. Long
lines are truncated with `…` where marked.

Local is worth the setup when you need the deadline behaviour: testnet gives you one faucet, a
shared ledger, and no way to wipe. Locally you mint your own asset, watch `verdict_deadline` pass
in a minute, and delete the chain when you are done.

## 0. Prerequisites

| tool | version this guide was run with | check |
| --- | --- | --- |
| Docker engine | 29.5.2 (client 29.8.1), Colima on arm64 | `docker version` |
| stellar CLI | 28.1.0, with `stellar-xdr 28.0.0` | `stellar version` |
| Rust | 1.98.1, pinned by `rust-toolchain.toml` | `rustc --version` |
| jq | 1.7.1 | `jq --version` |

`stellar container start` pulls `stellar/quickstart:latest`, so a working pull from your registry
mirror is the one network dependency.

## 1. Start the network

```console
$ stellar container start local --name pactwright-local
ℹ️  Starting local network
ℹ️  latest: Pulling from stellar/quickstart
ℹ️  Digest: sha256:fcf2846f875e21226f3913dd0ef8baf8ab9db89047dc2c65b971837f4423e201
ℹ️  Status: Image is up to date for stellar/quickstart:latest
✅ Started container
🔎 Watch logs with `stellar container logs pactwright-local`
ℹ️  Stop the container with `stellar container stop pactwright-local`
```

Port 8000 serves the RPC, friendbot and Horizon. The RPC endpoint used below is
`http://localhost:8000/soroban/rpc`.

## 2. Wait until it is usable

This is the step that bites. `✅ Started container` means the process is up, not that the network
can serve. `soroban-rpc` answers within the first minute; **friendbot refuses for longer**. The
first requests fail at the transport level (curl reports status `000`), then return HTTP 502 with
a JSON body, and only later turn 200. There is no ledger number to wait for: this run was ready
at ledger 19 about 40 seconds after start, and an earlier run needed ledger 81 and about three
minutes.

```console
$ ROOT=$(stellar network root-account address)
$ echo "$ROOT"
GBRPYHIL2CI3FNQ4BXLFMNDLFJUNPU2HY3ZMFSHONUCEOASW7QC7OX2H

$ RPC=http://localhost:8000/soroban/rpc
$ FB=http://localhost:8000/friendbot
$ n=0
$ while :; do
    n=$((n + 1))
    code=$(curl -s -o /dev/null -w '%{http_code}' "$FB?addr=$ROOT")
    seq=$(curl -s -X POST $RPC -H 'content-type: application/json' \
            -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}' | jq -r '.result.sequence')
    echo "poll $n: friendbot HTTP $code, ledger $seq"
    case "$code" in 200|400) break;; esac
    sleep 5
  done
poll 1: friendbot HTTP 000, ledger
poll 2: friendbot HTTP 502, ledger
poll 3: friendbot HTTP 502, ledger none
poll 4: friendbot HTTP 502, ledger 13
poll 5: friendbot HTTP 200, ledger 19
```

Poll the status code, not the body and not the CLI exit status. Two measured reasons:

- The 502 carries a JSON body with a `detail` key, so a check shaped like `jq has("hash")`
  accepts a network that is not ready.
- `stellar keys generate --fund` prints `❌ Unable to fund account …` and **exits 0**. A script
  that tests `$?` funds nothing and fails four commands later with `client error (SendRequest)`.

## 3. Four identities

Four accounts, because the contract checks who is who: one pays for the deploy, one issues the
token, and the pact needs a buyer and a seller that are not the same key.

```console
$ stellar keys generate local-deployer --network local --fund
✅ Key saved with alias local-deployer in "~/.config/stellar/identity/local-deployer.toml"
✅ Account local-deployer funded on "Standalone Network ; February 2017"

$ for n in local-deployer local-issuer local-buyer local-seller; do echo "$n $(stellar keys address $n)"; done
local-deployer GDQIF6ATWRJ4VERH43F72WVLHMDL53OZG7CT24YHRMWK7MA5YTFHYVWY
local-issuer GD4JZG57T5BNPN25F7QIKRDEBRE36RPHP44WWISG4WLM7J3BGYKKAIUD
local-buyer GA3L5O4KDCGWM6KRFSHRCAISATALXLC7LVMA2CIRNMYHATCBPA7MXRM3
local-seller GAGVYFK5PBR3V2ONLWNZJT4PGF5RJPZ6WH2EAPYZYEPB2WU4APRV5J7W
```

Repeat the `generate` for `local-issuer`, `local-buyer` and `local-seller`. If one ran before the
network was ready, re-fund it with `stellar keys fund <alias> --network local` instead of
regenerating the key.

## 4. Mint a test token

Not testnet USDC: a `TEST` asset the issuer controls, so minting costs nothing and is instant.

```console
$ stellar contract asset deploy --asset TEST:local-issuer --source local-issuer --network local
ℹ️  Simulating transaction…
ℹ️  Signing transaction: bae3c6e8147011a05070658910afd3ff0ed48dc048ea10b2a5547f956c8e24f3
🌎 Sending transaction…
✅ Transaction submitted successfully!
✅ Deployed!
CCWHQQSUMGKCA4NS5C6VIJO2JJ2FKIMUN66ZLVYUGZRHOZ7226MMCS5K
```

**Use the id this command prints** (`CCWHQQSUMGKCA4NS5C6VIJO2JJ2FKIMUN66ZLVYUGZRHOZ7226MMCS5K`
here). `stellar contract id asset` derives a different address for the same asset — `CC5FAINK545XXY3RBLQZOXLQZ76PWLH2P2EVSJO2DNCYC7QBP2LPB5LW`
in this run — and that one has no ledger entry on this network, so invoking `symbol` on it fails
with `Contract not found` while the printed id answers `"TEST"`. Wire the wrong one into the
constructor and `open` fails when it tries to move tokens. Re-running `contract asset deploy` for
the same asset is not idempotent: it fails with `HostError: Error(Storage, ExistingValue)`.

Both sides need a trustline before they can hold TEST, and the mint comes after:

```console
$ stellar tx new change-trust --source local-buyer --line TEST:$ISS --network local
ℹ️  Signing transaction: 42efbe9141768d12a7258b26717eec0f82d72cf33d9272f59847d71246b2a685

$ stellar contract invoke --id $SAC --source local-issuer --network local -- mint --to $BUY --amount 1000000000
ℹ️  Simulating transaction…
✅ Transaction submitted successfully!
📅 CCWHQQSUMGKCA4NS5C6VIJO2JJ2FKIMUN66ZLVYUGZRHOZ7226MMCS5K - Success - Event: MintWithAmountOnly (mint), to: "GA3L5O4KDCGWM6KRFSHRCAISATALXLC7LVMA2CIRNMYHATCBPA7MXRM3", sep0011_asset: "TEST:GD4JZG57T5BNPN25F7QIKRDEBRE36RPHP44WWISG4WLM7J3BGYKKAIUD", amount: "1000000000"

$ stellar contract invoke --id $SAC --source local-buyer --network local --send=no -- balance --id $BUY
"1000000000"
```

Note the shape of the `change-trust` output: one `Signing transaction:` line, nothing else. It
**did** submit — `curl -s -X POST $RPC -d '{"jsonrpc":"2.0","id":1,"method":"getTransaction",
"params":{"hash":"42efbe91…full hash…"}}' | jq .result.status` answers `"SUCCESS"` if you do not
believe it. TEST has 7 decimals, so `1000000000` is 100.0000000 TEST, and `--send=no` makes a read
a pure simulation: no fee, no sequence number, no signature.

## 5. Build and deploy the pact contract

```console
$ scripts/build.sh
ℹ️  cargo rustc --locked --manifest-path=contracts/pact/Cargo.toml --crate-type=cdylib --target=wasm32v1-none --release
    Finished `release` profile [optimized] target(s) in 39.43s
ℹ️  Build Summary:
    Wasm File: target/wasm32v1-none/release/pactwright_pact.wasm (18726 bytes optimized (original size was 20977 bytes))
    Wasm Hash: f9d807dd61f5a50ffe8d04bbe97cc1a3297d8f2c61dfe59b15e65550e9e4c9b5
    Exported Functions: 10 found
✅ Build Complete
```

Then deploy it against that token. The `verifier` is any 32-byte key here — nothing signs a
verdict in this walkthrough:

```console
$ VER=$(printf 'pactwright-local-guide' | shasum -a 256 | cut -d' ' -f1)
$ COND=$(printf 'local-guide-condition' | shasum -a 256 | cut -d' ' -f1)

$ stellar contract deploy --wasm target/wasm32v1-none/release/pactwright_pact.wasm \
    --source local-deployer --network local -- \
    --admin $DEP --token $SAC --verifier $VER --max_pact_ledgers 120960
ℹ️  Uploading contract WASM…
✅ Transaction submitted successfully!
ℹ️  Deploying contract using wasm hash f9d807dd61f5a50ffe8d04bbe97cc1a3297d8f2c61dfe59b15e65550e9e4c9b5
✅ Deployed!
CADDWBZYVH2GD5N5MLNY6KYGF5B62EIMSSK2WW2JIEUGOLSKDCUYPQ6A

$ stellar contract invoke --id $PACT --source local-deployer --network local --send=no -- get_config
{"admin":"GDQIF6ATWRJ4VERH43F72WVLHMDL53OZG7CT24YHRMWK7MA5YTFHYVWY","max_pact_ledgers":120960,"token":"CCWHQQSUMGKCA4NS5C6VIJO2JJ2FKIMUN66ZLVYUGZRHOZ7226MMCS5K","verifier":"2857f74c7f45c726895252ae7a520dae6fabc39bd41fd2ab8efb74616b94e79e"}
```

## 6. Open a pact

`open` takes one `OpenParams` struct, and three CLI rules decide whether the JSON is accepted:

- an `i128` **inside** a struct must be a decimal *string* (`"cap":"250000000"`); the same value
  at top level is a bare number (`--actual 100000000`);
- an enum field inside a struct takes its **numeric discriminant** — `silence: 2` is
  `Silence::Pay` (`1` = `Refund`) — while a unit variant is its name, so `meter: "None"`;
- a `BytesN<32>` is bare hex, with no `0x` prefix.

Deadlines are absolute ledger numbers, so read the current ledger first — and then leave a
margin. `open` compares `verdict_deadline` against the ledger **at simulation time**, not the one
you fetched, and a fresh local chain closes ledgers faster than a settled one does: an attempt at
`now + 4` was rejected with `HostError: Error(Contract, #7)` (`BadDeadlines`) even though `NOW`
came from the same RPC seconds earlier, while `now + 20` opened on the same chain. The rest of
that guard is `verdict_deadline < settle_deadline` and
`settle_deadline ≤ now + max_pact_ledgers`.

```console
$ RPC=http://localhost:8000/soroban/rpc
$ NOW=$(curl -s -X POST $RPC -H 'content-type: application/json' \
      -d '{"jsonrpc":"2.0","id":1,"method":"getLatestLedger"}' | jq .result.sequence)
$ echo $NOW
79

$ PARAMS=$(jq -nc --arg b "$BUY" --arg s "$SEL" --arg c "$COND" --argjson now "$NOW" '{
    buyer: $b, seller: $s, cap: "250000000", nonce: 1, condition_hash: $c,
    meter: "None", silence: 2,
    verdict_deadline: ($now + 20), settle_deadline: ($now + 240)
  }')

$ stellar contract invoke --id $PACT --source local-buyer --network local -- open --params "$PARAMS"
✅ Transaction submitted successfully!
📅 CCWHQQSUMGKCA4NS5C6VIJO2JJ2FKIMUN66ZLVYUGZRHOZ7226MMCS5K - Success - Event: [{"symbol":"transfer"},{"address":"GA3L5O4K…"}, …] = {"i128":"250000000"}
📅 CADDWBZYVH2GD5N5MLNY6KYGF5B62EIMSSK2WW2JIEUGOLSKDCUYPQ6A - Success - Event: Opened (pact, opened), pact_id: "e64f4206714462dbe9f03eede3c6768a5c212b5c085ad4a39e9f7717f89ac06d", …, metered: false, silence: 2, verdict_deadline: 99, settle_deadline: 319
"e64f4206714462dbe9f03eede3c6768a5c212b5c085ad4a39e9f7717f89ac06d"
```

The buyer is the source, so the buyer's auth covers the escrow `transfer`: 25.0000000 TEST moved
into the contract at open, and the returned pact id is the last line. `nonce` is the idempotency
slot — the same buyer, seller, nonce and condition hash reopen the same pact instead of minting a
second one.

Read it back with the script rather than parsing `get_pact` by hand:

```console
$ scripts/inspect-pact.sh $ID --network local --contract $PACT
pact        e64f4206…f89ac06d
contract    CADDWBZYVH2GD5N5MLNY6KYGF5B62EIMSSK2WW2JIEUGOLSKDCUYPQ6A (local)
state       Funded (open)
buyer       GA3L5O4KDCGWM6KRFSHRCAISATALXLC7LVMA2CIRNMYHATCBPA7MXRM3
seller      GAGVYFK5PBR3V2ONLWNZJT4PGF5RJPZ6WH2EAPYZYEPB2WU4APRV5J7W
token       TEST, 7 decimals
amounts     cap 25.0000000 · allowed 0.0000000 · paid to seller 0.0000000 · returned to buyer 0.0000000
escrow      25.0000000 of the cap still unpaid · contract holds 25.0000000 (all pacts on this contract, not only this one)
deadlines   verdict 99 · settle 319 (opened ledger 80, max_pact_ledgers 120960)
silence     Pay
metering    None
condition   ba39599981bf8e8619b8917f1a6a1cacd0332100a966f8d36a22f61e9daaa438
verifier    2857f74c7f45c726895252ae7a520dae6fabc39bd41fd2ab8efb74616b94e79e (still the contract's current key)
attestation none recorded
```

## 7. Let the verdict deadline pass, then settle

No verifier key was loaded into `tools/pact-sign`, so no verdict arrives. With `silence: Pay` the
seller may settle up to the cap once `verdict_deadline` is behind us:

```console
$ sleep 60

$ stellar contract invoke --id $PACT --source local-seller --network local -- \
    settle --pact_id $ID --actual 100000000
✅ Transaction submitted successfully!
📅 CCWHQQ… - Success - Event: transfer CADDWBZY… → GAGVYFK5… = {"i128":"100000000"}
📅 CCWHQQ… - Success - Event: transfer CADDWBZY… → GA3L5O4K… = {"i128":"150000000"}
📅 CADDWBZYVH2GD5N5MLNY6KYGF5B62EIMSSK2WW2JIEUGOLSKDCUYPQ6A - Success - Event: Settled (pact, settled), pact_id: "e64f4206…", to_seller: "100000000", to_buyer: "150000000"
```

The seller claimed 10.0000000 of a 25.0000000 cap, so the other 15.0000000 went back to the buyer
in the same transaction, and the escrow is empty:

```console
$ scripts/inspect-pact.sh $ID --network local --contract $PACT
state       Settled (terminal)
amounts     cap 25.0000000 · allowed 25.0000000 · paid to seller 10.0000000 · returned to buyer 15.0000000
escrow      0.0000000 of the cap still unpaid · contract holds 0.0000000 (all pacts on this contract, not only this one)
deadlines   verdict 99 · settle 319 (opened ledger 80, max_pact_ledgers 120960)

$ for a in "$BUY" "$SEL" "$PACT"; do
    echo "$(echo "$a" | cut -c1-6)…$(stellar contract invoke --id $SAC --source $PACT --network local --send=no -- balance --id "$a" | tail -1)"
  done
GA3L5O…"900000000"
GAGVYF…"100000000"
CADDWB…"0"
```

That is the whole money path: 100.0000000 minted to the buyer, 25.0000000 escrowed at open,
10.0000000 paid to the seller, 15.0000000 refunded, and nothing left in the contract.

## 8. Failure modes worth recognising

A second settle on a terminal pact:

```console
$ stellar contract invoke --id $PACT --source local-seller --network local -- settle --pact_id $ID --actual 1
❌ error: transaction simulation failed: HostError: Error(Contract, #4)
```

`Error(Contract, #4)` is `Error::InvalidState`, and `settle` on a pact id that was never opened is
`Error(Contract, #3)` (`PactNotFound`). `scripts/inspect-pact.sh` prints the name instead of the
number — which is the reason it exists — and exits 1 on an unknown id, so it composes in a script:

```console
$ scripts/inspect-pact.sh 0000000000000000000000000000000000000000000000000000000000000000 --network local --contract $PACT
PactNotFound
```

Two more that cost the most time when you meet them cold: `--fund` exiting 0 on failure
([§2](#2-wait-until-it-is-usable)), and a mint before the trustline exists, which the token
contract answers with a bare `Error(Contract, #13)` — a token-side number, not one from the
pact's `Error` enum.

## 9. Tear it down

```console
$ stellar container stop pactwright-local
ℹ️  Stopping pactwright-local container
✅ Container stopped

$ for n in local-deployer local-issuer local-buyer local-seller; do stellar keys rm "$n" --force; done
ℹ️  Removing the key's cli config file
ℹ️  Removing the key's cli config file
ℹ️  Removing the key's cli config file
ℹ️  Removing the key's cli config file

$ stellar container stop pactwright-local   # again, to show what is left
ℹ️  Stopping pactwright-local container
❌ error: container pactwright-local not found
```

`stellar container stop` takes the name positionally and **removes** the container, not just
stops it: the next `container start` is a genuinely empty chain, so the ledger counter restarts
and every id from a previous run is gone. `stellar keys rm` takes one alias at a time and needs
`--force`.

## Gotchas found while writing this

1. `stellar keys generate --fund` exits 0 when funding fails. Gate on friendbot's HTTP status.
2. friendbot refuses for somewhere between 40 seconds and three minutes after `container start`
   (usable at ledger 19 in one run, 81 in another), while the RPC answers much earlier — so an
   RPC-only readiness check passes too soon.
3. The usable token id is the one `contract asset deploy` prints; `contract id asset` gives an
   address with no ledger entry on this network.
4. `tx new change-trust` prints only a signing line, which reads like a dry run. It submitted.
5. `stellar contract asset deploy` is one-shot per asset (`Error(Storage, ExistingValue)` on a
   second call).
6. i128 is a string inside a struct and a number outside it, and enum fields inside a struct take
   the numeric discriminant.
7. `open` compares deadlines against the ledger at simulation time, so a margin of a few ledgers
   races the chain and fails as `BadDeadlines`. Ask for 20.
8. `stellar container stop` also deletes the container.
9. `stellar funds` does not exist in 28.1.0; funding is `stellar keys fund <alias>`.

## See also

- [`docs/GLOSSARY.md`](GLOSSARY.md) — the terms above, defined once.
- [`docs/RUNBOOK-network-upgrade.md`](RUNBOOK-network-upgrade.md) — the same contract against
  testnet and protocol upgrades.
- [`scripts/inspect-pact.sh`](../scripts/inspect-pact.sh) — the read-only inspection used here.
- `deployments/<network>.env` — where a real network's ids are recorded instead of shell
  variables.
