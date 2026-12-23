#!/usr/bin/env bash
# Offline failure-mode tests for scripts/check_scripts_readme.sh.
# Covers a complete README, a missing script entry, a missing README, an empty
# scripts directory, and a script name that only appears as a substring.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
checker="$repo_root/scripts/check_scripts_readme.sh"
tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

passed=0
assert_eq() {
  local label="$1" expected="$2" actual="$3"
  if [ "$expected" != "$actual" ]; then
    echo "FAIL [$label]: expected '$expected', got '$actual'" >&2
    exit 1
  fi
}

run_checker() {
  local dir="$1" readme="$2"
  SCRIPTS_DIR="$dir" SCRIPTS_README="$readme" bash "$checker" 2>&1
}

# 1. Happy path: every script is listed.
dir="${tmpdir}/complete"
mkdir -p "$dir"
touch "${dir}/build.sh" "${dir}/parse-events.py"
cat > "${dir}/README.md" <<'EOF'
| Script | Purpose |
|---|---|
| `build.sh` | build |
| `parse-events.py` | parse |
EOF
set +e
out="$(run_checker "$dir" "${dir}/README.md")"
rc=$?
set -e
assert_eq "complete: exit code" "0" "$rc"
assert_eq "complete: summary" "1" "$(printf '%s\n' "$out" | grep -c 'all 2 scripts listed')"
passed=$((passed + 1))

# 2. New script without README entry fails closed.
touch "${dir}/new-tool.sh"
set +e
out="$(run_checker "$dir" "${dir}/README.md")"
rc=$?
set -e
assert_eq "missing entry: exit code" "1" "$rc"
assert_eq "missing entry: names script" "1" "$(printf '%s\n' "$out" | grep -c 'scripts/new-tool.sh is not listed')"
passed=$((passed + 1))
rm -f "${dir}/new-tool.sh"

# 3. Missing README file fails closed.
set +e
out="$(run_checker "$dir" "${dir}/missing.md")"
rc=$?
set -e
assert_eq "missing README: exit code" "1" "$rc"
assert_eq "missing README: message" "1" "$(printf '%s\n' "$out" | grep -c 'not found')"
passed=$((passed + 1))

# 4. Empty scripts directory fails closed.
empty="${tmpdir}/empty"
mkdir -p "$empty"
printf 'nothing here\n' > "${empty}/README.md"
set +e
out="$(run_checker "$empty" "${empty}/README.md")"
rc=$?
set -e
assert_eq "empty dir: exit code" "1" "$rc"
assert_eq "empty dir: message" "1" "$(printf '%s\n' "$out" | grep -c 'no .sh or .py scripts found')"
passed=$((passed + 1))

# 5. Substring mention does not count as a listing.
sub="${tmpdir}/substring"
mkdir -p "$sub"
touch "${sub}/build.sh"
cat > "${sub}/README.md" <<'EOF'
| `rebuild.sh` | only a substring |
EOF
set +e
out="$(run_checker "$sub" "${sub}/README.md")"
rc=$?
set -e
assert_eq "substring: exit code" "1" "$rc"
assert_eq "substring: names script" "1" "$(printf '%s\n' "$out" | grep -c 'scripts/build.sh is not listed')"
passed=$((passed + 1))

echo "test-check-scripts-readme.sh: ${passed} passed."
