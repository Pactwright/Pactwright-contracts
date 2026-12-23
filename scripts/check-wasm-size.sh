#!/usr/bin/env bash
# Verify that pact.wasm exists, starts with the WASM magic header and fits
# below a configurable byte ceiling (default 60 KiB). ROADMAP XC-33 (issue #210).
#
#   scripts/check-wasm-size.sh [--wasm PATH] [--max-bytes BYTES]
set -euo pipefail
cd "$(dirname "$0")/.."

wasm="target/wasm32v1-none/release/pactwright_pact.wasm"
max_bytes=$((60 * 1024))

usage() {
  cat >&2 <<'USAGE'
usage: scripts/check-wasm-size.sh [options]

  --wasm <path>        WASM file to check
                       (default: target/wasm32v1-none/release/pactwright_pact.wasm)
  --max-bytes <n>      byte ceiling, > 0 (default: 61440 = 60 KiB)
  -h, --help           this text
USAGE
}

while [ $# -gt 0 ]; do
  case "$1" in
    --wasm)
      [ $# -ge 2 ] || { echo "error: --wasm needs a path" >&2; usage; exit 2; }
      wasm="$2"; shift 2 ;;
    --max-bytes)
      if [ $# -lt 2 ]; then
        echo "error: --max-bytes needs a value" >&2; usage; exit 2
      fi
      max_bytes="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *)
      echo "error: unexpected argument '$1'" >&2; usage; exit 2 ;;
  esac
done

if ! [[ "$max_bytes" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: --max-bytes must be a positive integer, got '$max_bytes'" >&2
  exit 2
fi

if [ ! -f "$wasm" ]; then
  echo "error: WASM file not found: $wasm" >&2
  echo "hint: run scripts/build.sh to build the contract first." >&2
  exit 1
fi

magic="$(od -An -tx1 -N4 "$wasm" | tr -d ' \n')"
if [ "$magic" != "0061736d" ]; then
  echo "error: $wasm does not start with the WASM magic header (got '${magic:-empty}')" >&2
  exit 1
fi

size="$(wc -c < "$wasm" | tr -d '[:space:]')"
if [ "$size" -gt "$max_bytes" ]; then
  headroom=$((max_bytes - size))
  pct="$(awk -v h="$headroom" -v m="$max_bytes" 'BEGIN { printf "%.1f", (h / m) * 100 }')"
  echo "WASM: $wasm"
  echo "Size: ${size} bytes"
  echo "Ceiling: ${max_bytes} bytes"
  echo "Headroom: ${headroom} bytes (${pct}%)"
  echo "FAIL: $wasm exceeds the ${max_bytes}-byte ceiling by $((size - max_bytes)) bytes." >&2
  exit 1
fi

headroom=$((max_bytes - size))
pct="$(awk -v h="$headroom" -v m="$max_bytes" 'BEGIN { printf "%.1f", (h / m) * 100 }')"
echo "WASM: $wasm"
echo "Size: ${size} bytes"
echo "Ceiling: ${max_bytes} bytes"
echo "Headroom: ${headroom} bytes (${pct}%)"
echo "PASS: $wasm is ${size} bytes, under the ${max_bytes}-byte ceiling."
