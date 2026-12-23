#!/usr/bin/env bash
# Inspect the live `pact` contract Config read-only. ROADMAP XC-36 (issue #211).
#
#   scripts/inspect-config.sh --network testnet|pubnet [--check-env] [--dry-run]
#
# Calls `stellar contract invoke ... -- get_config` as a simulation (`--send=no`): nothing
# is submitted, no fee is paid, and no secret key is needed. With --check-env the live
# values are compared against deployments/<network>.env and the script exits non-zero on
# drift. With --dry-run it validates all inputs and prints the stellar command it would
# run, without touching the network.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  cat >&2 <<'USAGE'
usage: scripts/inspect-config.sh --network <testnet|pubnet> [--check-env] [--dry-run]

  --network <name>   testnet or pubnet; selects deployments/<name>.env
  --check-env        compare live admin, token, verifier and max_pact_ledgers with
                     deployments/<name>.env; exit 1 on drift
  --dry-run          validate inputs and print the read-only stellar command; make no
                     network call and need no secret key
  -h, --help         this text

Read-only: get_config is invoked with --send=no, so no transaction is submitted.
USAGE
  exit 2
}

network=""
check_env=0
dry_run=0
while [ $# -gt 0 ]; do
  case "$1" in
    --network)
      [ $# -ge 2 ] || { echo "error: --network needs a value" >&2; exit 2; }
      network="$2"
      shift 2
      ;;
    --check-env) check_env=1; shift ;;
    --dry-run) dry_run=1; shift ;;
    -h|--help) usage ;;
    *) echo "error: unexpected argument '$1'" >&2; usage ;;
  esac
done
[ -n "$network" ] || { echo "error: --network is required (testnet or pubnet)" >&2; usage; }
case "$network" in
  testnet|pubnet) ;;
  *) echo "error: --network must be testnet or pubnet, got '$network'" >&2; exit 2 ;;
esac

deployments_dir="${DEPLOYMENTS_DIR:-deployments}"
envfile="${deployments_dir}/${network}.env"
if [ ! -f "$envfile" ]; then
  echo "error: $envfile not found" >&2
  exit 1
fi

env_value() { # key
  grep -E "^$1=" "$envfile" | tail -1 | cut -d= -f2- || true
}

contract="$(env_value PACT_CONTRACT_ID)"
if [ -z "$contract" ]; then
  echo "error: $envfile has no PACT_CONTRACT_ID ($network is not deployed)" >&2
  exit 1
fi
if [[ ! "$contract" =~ ^C[A-Z2-7]{55}$ ]]; then
  echo "error: PACT_CONTRACT_ID in $envfile is not a valid contract StrKey (C... 56 chars)" >&2
  exit 1
fi

stellar_network="$(env_value NETWORK)"
stellar_network="${stellar_network:-$network}"

if [ "$check_env" -eq 1 ]; then
  for key in USDC_SAC_ID VERIFIER_PUBLIC_KEY MAX_PACT_LEDGERS; do
    if [ -z "$(env_value "$key")" ]; then
      echo "error: $envfile has no $key for --check-env" >&2
      exit 1
    fi
  done
fi

if [ "$dry_run" -eq 1 ]; then
  printf 'stellar contract invoke --id %s --network %s --source %s --send=no -- get_config\n' \
    "$contract" "$stellar_network" "$contract"
  if [ "$check_env" -eq 1 ]; then
    echo "dry run: would compare live config against $envfile"
  fi
  echo "dry run: no network call made, no transaction sent" >&2
  exit 0
fi

if ! command -v stellar >/dev/null 2>&1; then
  echo "error: stellar CLI not found in PATH" >&2
  exit 1
fi
if ! command -v jq >/dev/null 2>&1; then
  echo "error: jq not found in PATH" >&2
  exit 1
fi

tmp_err="$(mktemp)"
trap 'rm -f "$tmp_err"' EXIT

if ! out="$(stellar contract invoke --id "$contract" --network "$stellar_network" \
    --source "$contract" --send=no -- get_config 2>"$tmp_err")"; then
  sed 's/^/stellar: /' "$tmp_err" >&2
  echo "error: could not call get_config on $contract ($network)" >&2
  exit 1
fi

config="$(printf '%s\n' "$out" | tail -1)"
if ! printf '%s' "$config" | jq -e 'type == "object"' >/dev/null 2>&1; then
  echo "error: get_config did not return a JSON object: $config" >&2
  exit 1
fi

admin="$(printf '%s' "$config" | jq -r '.admin // empty')"
token="$(printf '%s' "$config" | jq -r '.token // empty')"
verifier="$(printf '%s' "$config" | jq -r '.verifier // empty')"
max_ledgers="$(printf '%s' "$config" | jq -r '.max_pact_ledgers // empty')"
if [ -z "$admin" ] || [ -z "$token" ] || [ -z "$verifier" ] || [ -z "$max_ledgers" ]; then
  echo "error: get_config returned an incomplete config: $config" >&2
  exit 1
fi

printf '%-17s %s\n' "contract" "$contract ($network)"
printf '%-17s %s\n' "admin" "$admin"
printf '%-17s %s\n' "token" "$token"
printf '%-17s %s\n' "verifier" "$verifier"
printf '%-17s %s\n' "max_pact_ledgers" "$max_ledgers"

if [ "$check_env" -eq 1 ]; then
  drift=0
  compare() { # label actual env-key expected
    local label="$1" actual="$2" key="$3" expected="$4"
    if [ "$actual" = "$expected" ]; then
      echo "OK    $label matches $key"
    else
      echo "DRIFT $label: live '$actual' != $key '$expected'" >&2
      drift=1
    fi
  }

  admin_key=""
  for candidate in ADMIN ADMIN_ADDRESS; do
    if [ -n "$(env_value "$candidate")" ]; then
      admin_key="$candidate"
      break
    fi
  done
  if [ -n "$admin_key" ]; then
    compare "admin" "$admin" "$admin_key" "$(env_value "$admin_key")"
  else
    echo "NOTE  admin: no ADMIN/ADMIN_ADDRESS in $envfile; live value shown above"
  fi
  compare "token" "$token" "USDC_SAC_ID" "$(env_value USDC_SAC_ID)"
  live_verifier="$(printf '%s' "$verifier" | tr '[:upper:]' '[:lower:]')"
  env_verifier="$(env_value VERIFIER_PUBLIC_KEY | tr '[:upper:]' '[:lower:]')"
  compare "verifier" "$live_verifier" "VERIFIER_PUBLIC_KEY" "$env_verifier"
  compare "max_pact_ledgers" "$max_ledgers" "MAX_PACT_LEDGERS" "$(env_value MAX_PACT_LEDGERS)"
  exit "$drift"
fi
