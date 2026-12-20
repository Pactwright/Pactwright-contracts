#!/usr/bin/env bash
# Offline positive and failure-mode tests for check_scripts_readme.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT
fixture="$tmpdir/repo/scripts"
mkdir -p "$fixture/nested"
cp scripts/check_scripts_readme.sh "$fixture/check_scripts_readme.sh"
touch "$fixture/nested/documented.py"

cat > "$fixture/README.md" <<'README'
# Script index

- `scripts/check_scripts_readme.sh`
- `scripts/nested/documented.py`
README

passed=0

# 1. A complete index, including a nested script, passes.
bash "$fixture/check_scripts_readme.sh" >/dev/null
passed=$((passed + 1))

# 2. A newly added, unlisted script fails and identifies the missing entry.
touch "$fixture/unlisted.sh"
set +e
output="$(bash "$fixture/check_scripts_readme.sh" 2>&1)"
status=$?
set -e
if [ "$status" -eq 0 ] || ! grep -Fq 'scripts/unlisted.sh' <<<"$output"; then
  echo "FAIL: an unlisted script did not fail with its path" >&2
  echo "$output" >&2
  exit 1
fi
passed=$((passed + 1))

# 3. A missing README fails closed.
rm "$fixture/README.md"
set +e
output="$(bash "$fixture/check_scripts_readme.sh" 2>&1)"
status=$?
set -e
if [ "$status" -eq 0 ] || ! grep -Fq 'README.md is missing or unreadable' <<<"$output"; then
  echo "FAIL: a missing README did not fail closed" >&2
  echo "$output" >&2
  exit 1
fi
passed=$((passed + 1))

# 4. Unsupported arguments are rejected with usage status 2.
set +e
output="$(bash "$fixture/check_scripts_readme.sh" --unexpected 2>&1)"
status=$?
set -e
if [ "$status" -ne 2 ] || ! grep -Fq 'usage:' <<<"$output"; then
  echo "FAIL: invalid arguments were not rejected with status 2" >&2
  echo "$output" >&2
  exit 1
fi
passed=$((passed + 1))

echo "test_check_scripts_readme.sh: $passed test cases passed."
