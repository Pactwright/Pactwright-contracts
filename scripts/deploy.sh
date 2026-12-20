#!/usr/bin/env bash
# STATE-MUTATING: without --dry-run this script submits deployment transactions and
# writes deployment IDs/hashes to deployments/<network>.env. Pubnet requires
# PACTWRIGHT_CONFIRM_PUBNET=yes. Use --dry-run for validation only.
# Deploy Pactwright contracts. ROADMAP C-17 (pact), C-20 (receipt-anchor), C-48 (--dry-run).
#
#   scripts/deploy.sh [--dry-run] <testnet|pubnet> [pact|receipt-anchor|all]
#
# Reads inputs from deployments/<network>.env and writes the contract IDs and WASM hashes
# back into it. Pubnet refuses to run while any input is empty and requires
# PACTWRIGHT_CONFIRM_PUBNET=yes. Secrets never leave the stellar CLI keystore.
#
# --dry-run runs every input check, then prints the stellar commands it would run with
# signing identities replaced by <redacted>. It sends no transaction, makes no network
# call, does not build, does not write deployments/<network>.env, and exits 0 when the
# checks pass.
set -euo pipefail
cd "$(dirname "$0")/.."

dry_run=0
target=""
what="all"
positional=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) dry_run=1 ;;
    -h|--help)
      echo "usage: scripts/deploy.sh [--dry-run] <testnet|pubnet> [pact|receipt-anchor|all]"
      exit 0
      ;;
    *)
      positional=$((positional + 1))
      case "$positional" in
        1) target="$arg" ;;
        2) what="$arg" ;;
        *) echo "error: unexpected argument '$arg'" >&2; exit 1 ;;
      esac
      ;;
  esac
done
[ -n "$target" ] || {
  echo "usage: scripts/deploy.sh [--dry-run] <testnet|pubnet> [pact|receipt-anchor|all]" >&2
  exit 1
}
envfile="deployments/${target}.env"
[ -f "$envfile" ] || { echo "error: $envfile not found" >&2; exit 1; }
# shellcheck disable=SC1090
source "$envfile"

missing=()
for key in NETWORK SOURCE ANCHORER USDC_SAC_ID VERIFIER_PUBLIC_KEY MAX_PACT_LEDGERS; do
  [ -n "${!key:-}" ] || missing+=("$key")
done
if [ ${#missing[@]} -gt 0 ]; then
  echo "error: $envfile has empty inputs: ${missing[*]}" >&2
  exit 1
fi
if [ "$target" = "pubnet" ] && [ "${PACTWRIGHT_CONFIRM_PUBNET:-}" != "yes" ]; then
  echo "error: refusing to deploy to pubnet without PACTWRIGHT_CONFIRM_PUBNET=yes" >&2
  exit 1
fi
[[ "$VERIFIER_PUBLIC_KEY" =~ ^[0-9a-f]{64}$ ]] || { echo "error: VERIFIER_PUBLIC_KEY must be 64 lowercase hex chars" >&2; exit 1; }

set_output() { # key value
  local tmp; tmp="$(mktemp)"
  awk -v k="$1" -v v="$2" 'BEGIN{FS=OFS="="} $1==k{$0=k"="v} {print}' "$envfile" > "$tmp" && mv "$tmp" "$envfile"
}

sha256() { (command -v sha256sum >/dev/null && sha256sum "$1" || shasum -a 256 "$1") | cut -d' ' -f1; }

# Signing identities and derived addresses are never printed in a dry run.
redacted="<redacted>"

deploy_pact() {
  if [ "$dry_run" -eq 1 ]; then
    echo "scripts/build.sh" >&2
    printf '%s\n' "stellar keys address $redacted"
    printf '%s\n' "stellar contract deploy --wasm target/wasm32v1-none/release/pactwright_pact.wasm --source $redacted --network $NETWORK -- --admin $redacted --token $USDC_SAC_ID --verifier $VERIFIER_PUBLIC_KEY --max_pact_ledgers $MAX_PACT_LEDGERS"
    return 0
  fi
  read -r wasm hash < <(scripts/build.sh)
  local admin; admin="$(stellar keys address "$SOURCE")"
  echo "deploying pact ($hash) to $NETWORK as $admin" >&2
  local id
  id="$(stellar contract deploy --wasm "$wasm" --source "$SOURCE" --network "$NETWORK" -- \
    --admin "$admin" --token "$USDC_SAC_ID" --verifier "$VERIFIER_PUBLIC_KEY" \
    --max_pact_ledgers "$MAX_PACT_LEDGERS")"
  set_output PACT_CONTRACT_ID "$id"
  set_output PACT_WASM_HASH "$hash"
  echo "pact: $id" >&2
}

deploy_receipt_anchor() {
  scripts/check_vendor_hashes.sh >&2
  local wasm="vendor/wasm/receipt_anchor.wasm" hash id merchant
  hash="$(sha256 "$wasm")"
  if [ "$dry_run" -eq 1 ]; then
    printf '%s\n' "stellar contract deploy --wasm $wasm --source $redacted --network $NETWORK"
    printf '%s\n' "stellar contract invoke --id <receipt-anchor-id> --source $redacted --network $NETWORK -- initialize --merchant $redacted"
    return 0
  fi
  merchant="$(stellar keys address "$ANCHORER")"
  echo "deploying receipt-anchor ($hash) to $NETWORK, admin $merchant" >&2
  id="$(stellar contract deploy --wasm "$wasm" --source "$SOURCE" --network "$NETWORK")"
  stellar contract invoke --id "$id" --source "$SOURCE" --network "$NETWORK" -- initialize --merchant "$merchant" >&2
  set_output RECEIPT_ANCHOR_ID "$id"
  set_output RECEIPT_ANCHOR_WASM_HASH "$hash"
  echo "receipt-anchor: $id" >&2
}

case "$what" in
  pact) deploy_pact ;;
  receipt-anchor) deploy_receipt_anchor ;;
  all) deploy_pact; deploy_receipt_anchor ;;
  *) echo "error: unknown target '$what'" >&2; exit 1 ;;
esac
if [ "$dry_run" -eq 1 ]; then
  echo "dry run: all input checks passed; no transaction sent, $envfile unchanged" >&2
  exit 0
fi
echo "updated $envfile; record provenance in DEPLOYMENTS.md" >&2
