#!/usr/bin/env bash
# Verify every fuzz target named in fuzz/README.md exists in the test sources.
# ROADMAP XC-30 (issue #207).
#
#   scripts/check_fuzz_docs.sh [README] [TESTS_DIR]
set -euo pipefail
cd "$(dirname "$0")/.."

readme="${1:-fuzz/README.md}"
tests_dir="${2:-contracts/pact/src/test}"

if [ ! -f "$readme" ]; then
  echo "error: fuzz documentation not found: $readme" >&2
  exit 1
fi
if [ ! -d "$tests_dir" ]; then
  echo "error: test directory not found: $tests_dir" >&2
  exit 1
fi

# Target names look like fuzz_amounts_always_sum_to_cap in the README.
targets="$(grep -oE '\bfuzz_[a-z0-9_]+' "$readme" | sort -u || true)"
if [ -z "$targets" ]; then
  echo "error: no fuzz targets found in $readme" >&2
  exit 1
fi

failed=0
count=0
while IFS= read -r target; do
  count=$((count + 1))
  if ! grep -RqE "^[[:space:]]*fn[[:space:]]+${target}\(" "$tests_dir"; then
    echo "error: documented fuzz target '$target' is missing from $tests_dir" >&2
    failed=1
  fi
done <<EOF
$targets
EOF

if [ "$failed" -ne 0 ]; then
  exit 1
fi
echo "check_fuzz_docs: ${count} documented fuzz target(s) exist in ${tests_dir}."
