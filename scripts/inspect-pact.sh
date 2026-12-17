#!/usr/bin/env bash
# Print one pact's on-chain state, decoded and human-readable (ROADMAP XC-21, issue #96).
#
#   scripts/inspect-pact.sh <pact_id> [--network testnet] [--contract <id>]
#                           [--source <address>] [--rpc-url <url>]
#
# Everything here is a read-only simulation (`stellar contract invoke --send=no`): nothing is
# submitted, no fee is paid, and the pact's TTL is not extended. `--source` defaults to the pact
# contract itself because a simulation only needs a syntactically valid address: no keystore
# entry, no funded account, no existing account (verified against a random address on testnet).
#
# <pact_id> is the 32-byte id `open` returned: 64 hex digits, `0x` prefix optional.
# Contract IDs for the public deployments are in DEPLOYMENTS.md and deployments/<network>.env.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  cat >&2 <<'USAGE'
usage: scripts/inspect-pact.sh <pact_id> [options]

  --network <name>     testnet (default), pubnet, futurenet or local
  --contract <id>      the pact contract to read; defaults to PACT_CONTRACT_ID from
                       deployments/<network>.env
  --source <address>   simulation source; defaults to the pact contract address
  --rpc-url <url>      RPC endpoint; defaults to the network's own
  -h, --help           this text

Read-only: every call is a simulation, so no transaction is submitted and no account needs
funds or a secret key.
USAGE
  exit 2
}

# names from contracts/pact/src/errors.rs; #3 is the case this script exists to report cleanly.
error_name() {
  case "$1" in
    1) echo NotInitialized ;; 2) echo AlreadyExists ;; 3) echo PactNotFound ;;
    4) echo InvalidState ;; 5) echo InvalidAmount ;; 6) echo SelfDealing ;;
    7) echo BadDeadlines ;; 8) echo VerdictWindowClosed ;; 9) echo SettleWindowClosed ;;
    10) echo NotReleasable ;; 11) echo AttestationMismatch ;; 12) echo BadSignature ;;
    13) echo NotMetered ;; 14) echo IsMetered ;; 15) echo Unauthorized ;;
    *) echo "ContractError#$1" ;;
  esac
}

[ $# -ge 1 ] || usage
pact_id="$1"; shift
network=testnet
contract=""
source=""
extra=()
while [ $# -gt 0 ]; do
  case "$1" in
    --network) network="${2:?--network needs a value}"; shift 2 ;;
    --contract) contract="${2:?--contract needs a value}"; shift 2 ;;
    --source) source="${2:?--source needs a value}"; shift 2 ;;
    --rpc-url) extra=(--rpc-url "${2:?--rpc-url needs a value}"); shift 2 ;;
    -h|--help) usage ;;
    *) echo "error: unexpected argument '$1'" >&2; usage ;;
  esac
done

pact_hex="${pact_id#0x}"; pact_hex="${pact_hex#0X}"
[[ "$pact_hex" =~ ^[0-9a-fA-F]{64}$ ]] || {
  echo "error: pact_id must be 32 bytes as 64 hex characters, got ${#pact_hex} characters" >&2
  exit 2
}
pact_hex="$(echo "$pact_hex" | tr 'A-F' 'a-f')"

command -v stellar >/dev/null || { echo "error: stellar CLI not found" >&2; exit 1; }
command -v jq >/dev/null || { echo "error: jq not found" >&2; exit 1; }

if [ -z "$contract" ]; then
  envfile="deployments/${network}.env"
  [ -f "$envfile" ] && contract="$(grep -E '^PACT_CONTRACT_ID=' "$envfile" | tail -1 | cut -d= -f2-)"
  [ -n "$contract" ] || {
    echo "error: no PACT_CONTRACT_ID for '$network' (deployments/${network}.env); pass --contract <id>" >&2
    exit 2
  }
fi

# ---- read-only invoke ----------------------------------------------------
# sim <contract> <fn> [args…]: on success leaves the JSON return value in $JSON and returns 0;
# on failure returns 1 after printing the reason, naming a contract error with its errors.rs
# variant. Never call it inside $(…): the assignment would be lost with the subshell.
JSON=""
sim() {
  local id="$1" fn="$2"; shift 2
  local err out code
  err="$(mktemp)"
  if ! out="$(stellar contract invoke --id "$id" --network "$network" ${extra[@]+"${extra[@]}"} \
      --source "$source" --send=no -- "$fn" "$@" 2>"$err")"; then
    code="$(grep -oE 'Error\(Contract, #[0-9]+' "$err" | tail -1 | tr -dc '0-9' || true)"
    if [ -n "$code" ]; then
      error_name "$code" >&2
    else
      sed 's/^/stellar: /' "$err" >&2
      echo "error: could not call $fn on $id ($network)" >&2
    fi
    rm -f "$err"
    return 1
  fi
  rm -f "$err"
  JSON="$(echo "$out" | tail -1)"
}

: "${source:=$contract}"
sim "$contract" get_config || exit 1
config="$JSON"
token="$(echo "$config" | jq -r .token)"

# The token decides the scale. USDC uses 7 decimals, and so does the test SAC this repo deploys,
# but read it rather than assume it; a token that does not answer falls back to 7.
decimals=7
sim "$token" decimals 2>/dev/null && decimals="$(echo "$JSON" | tr -dc '0-9')"
[[ "$decimals" =~ ^[0-9]+$ ]] || decimals=7
symbol=""
sim "$token" symbol 2>/dev/null && symbol="$(echo "$JSON" | tr -d '"')"
[ -n "$symbol" ] || symbol="$(echo "$token" | cut -c1-6)…$(echo "$token" | tail -c 7)"

# escrow balance: the pact holds the cap until settle/release pays it out. The CLI returns an
# i128 as a quoted decimal string, so strip the quotes before it reaches a numeric format.
held=""
sim "$token" balance --id "$contract" 2>/dev/null && held="$(echo "$JSON" | tr -d '"')"

sim "$contract" get_pact --pact_id "$pact_hex" || exit 1
pact="$JSON"

# stroops → decimal string, padded so a reader can compare columns
amt() { # <stroops>
  local v="$1" sign="" padded
  [[ "$v" =~ ^-?[0-9]+$ ]] || { printf '%s' "${v:-unknown}"; return; }
  if [ "${v#-}" != "$v" ]; then sign="-"; v="${v#-}"; fi
  padded="$(printf '%0*d' "$((decimals + 1))" "$v")"
  if [ "$decimals" -gt 0 ]; then
    printf '%s%s.%s' "$sign" "${padded:0:${#padded}-decimals}" "${padded: -decimals}"
  else
    printf '%s%s' "$sign" "$padded"
  fi
}

# The CLI returns contract enums as their discriminant, so name them here (types.rs).
state_name() {
  case "$1" in
    1) echo "Funded" ;; 2) echo "Allowed" ;; 3) echo "Denied" ;;
    4) echo "Settled" ;; 5) echo "Released" ;; *) echo "$1" ;;
  esac
}
silence_name() { case "$1" in 1) echo "Refund" ;; 2) echo "Pay" ;; *) echo "$1" ;; esac; }

cap="$(echo "$pact" | jq -r .cap)"
paid="$(echo "$pact" | jq -r .paid_to_seller)"
returned="$(echo "$pact" | jq -r .returned_to_buyer)"
allowed="$(echo "$pact" | jq -r .allowed_amount)"
raw_state="$(echo "$pact" | jq -r .state)"
raw_silence="$(echo "$pact" | jq -r .silence)"
verifier="$(echo "$pact" | jq -r .verifier)"
cfg_verifier="$(echo "$config" | jq -r .verifier)"
escrow=$((cap - paid - returned))
# `Metering` prints as the string "None" or as an object; the CLI quotes the former.
meter_line="$(echo "$pact" | jq -r 'if (.meter | type) == "string" then .meter else (.meter | tojson) end')"
if [ -n "$held" ]; then held_line="$(amt "$held") (all pacts on this contract, not only this one)"; else held_line="unknown (the token did not answer)"; fi
if [ "$raw_state" = "Settled" ] || [ "$raw_state" = "Released" ] || \
   [ "$raw_state" = "4" ] || [ "$raw_state" = "5" ]; then terminal="terminal"; else terminal="open"; fi

cat <<EOF
pact        ${pact_hex:0:8}…${pact_hex: -8}
contract    $contract ($network)
state       $(state_name "$raw_state") ($terminal)
buyer       $(echo "$pact" | jq -r .buyer)
seller      $(echo "$pact" | jq -r .seller)
token       $symbol, ${decimals} decimals
amounts     cap $(amt "$cap") · allowed $(amt "$allowed") · paid to seller $(amt "$paid") · returned to buyer $(amt "$returned")
escrow      $(amt "$escrow") of the cap still unpaid · contract holds $held_line
deadlines   verdict $(echo "$pact" | jq -r .verdict_deadline) · settle $(echo "$pact" | jq -r .settle_deadline) (opened ledger $(echo "$pact" | jq -r .opened_ledger), max_pact_ledgers $(echo "$config" | jq -r .max_pact_ledgers))
silence     $(silence_name "$raw_silence")
metering    $meter_line
condition   $(echo "$pact" | jq -r .condition_hash)
verifier    $verifier $(
  if [ "$verifier" = "$cfg_verifier" ]; then echo "(still the contract's current key)"
  else echo "(snapshot at open; the contract's current key is $cfg_verifier)"
  fi)
attestation $(echo "$pact" | jq -r '.envelope_hash // "none recorded"')
EOF
