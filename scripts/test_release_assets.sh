#!/usr/bin/env bash
# Release asset packaging test (ROADMAP C-59, issue #185).
#
# Runs scripts/release-assets.sh in a temporary sandbox with stub build/bindings steps, then
# checks the manifest, the pact WASM magic header, the checksum file and every
# test-vectors/*.json inside test-vectors.tgz. Negative cases prove invalid bundles fail closed.
set -euo pipefail
cd "$(dirname "$0")/.."
repo_root="$PWD"

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

passed=0

fail() {
  echo "FAIL: $*" >&2
  exit 1
}

assert_eq() {
  local label="$1" expected="$2" actual="$3"
  if [ "$expected" != "$actual" ]; then
    fail "$label: expected '$expected', got '$actual'"
  fi
}

assert_contains() {
  local label="$1" needle="$2" haystack="$3"
  case "$haystack" in
    *"$needle"*) ;;
    *) fail "$label: missing '$needle' in output: $haystack" ;;
  esac
}

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

check_sha256_file() {
  local file="$1" dir base
  dir="$(dirname "$file")"
  base="$(basename "$file")"
  if command -v shasum >/dev/null 2>&1; then
    (cd "$dir" && shasum -a 256 -c "$base") >/dev/null
  else
    (cd "$dir" && sha256sum -c "$base") >/dev/null
  fi
}

# Verify a release bundle directory. `source_vectors` is the repo's test-vectors/ directory.
verify_bundle() {
  local out="$1" source_vectors="$2"
  local asset wasm magic expected_hash line vec name extract extracted_count source_count

  for asset in pactwright_pact.wasm pactwright_pact.wasm.sha256 \
    pactwright-pact-bindings.tgz test-vectors.tgz NOTES.md; do
    [ -f "$out/$asset" ] || fail "bundle is missing $asset"
  done

  wasm="$out/pactwright_pact.wasm"
  [ -s "$wasm" ] || fail "pactwright_pact.wasm is empty"
  magic="$(head -c 4 "$wasm" | od -An -tx1 | tr -d ' \n')"
  assert_eq "pact WASM magic header" "0061736d" "$magic"

  check_sha256_file "$out/pactwright_pact.wasm.sha256" \
    || fail "pactwright_pact.wasm.sha256 did not verify"

  # NOTES.md is the release manifest: every published asset must appear with its real hash.
  for asset in pactwright_pact.wasm pactwright-pact-bindings.tgz test-vectors.tgz; do
    expected_hash="$(sha256_file "$out/$asset")"
    line="$(printf '| `%s` | `%s` |' "$asset" "$expected_hash")"
    grep -Fq "$line" "$out/NOTES.md" || fail "NOTES.md manifest is missing $asset or has a wrong hash"
  done

  tar -tzf "$out/pactwright-pact-bindings.tgz" >/dev/null \
    || fail "pactwright-pact-bindings.tgz is not a valid archive"

  extract="$(mktemp -d "$tmpdir/extract.XXXXXX")"
  tar -xzf "$out/test-vectors.tgz" -C "$extract" \
    || fail "test-vectors.tgz is not a valid archive"

  source_count=0
  for vec in "$source_vectors"/*.json; do
    [ -e "$vec" ] || continue
    source_count=$((source_count + 1))
    name="$(basename "$vec")"
    [ -f "$extract/test-vectors/$name" ] || fail "test-vectors.tgz is missing $name"
    cmp -s "$vec" "$extract/test-vectors/$name" || fail "test-vectors.tgz has a changed $name"
  done
  [ "$source_count" -gt 0 ] || fail "no source test-vectors/*.json files found"

  extracted_count="$(find "$extract/test-vectors" -maxdepth 1 -name '*.json' | wc -l | tr -d ' ')"
  assert_eq "test-vector file count" "$source_count" "$extracted_count"
}

# ---------------------------------------------------------------- happy path

sandbox="$tmpdir/repo"
mkdir -p "$sandbox/scripts" "$sandbox/test-vectors"
cp scripts/release-assets.sh "$sandbox/scripts/"
cp test-vectors/*.json test-vectors/README.md "$sandbox/test-vectors/"
cp CHANGELOG.md "$sandbox/"

cat > "$sandbox/scripts/build.sh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
wasm="target/wasm32v1-none/release/pactwright_pact.wasm"
mkdir -p "$(dirname "$wasm")"
printf '\0asm\1\0\0\0pactwright-test-wasm' > "$wasm"
hash="$( (command -v sha256sum >/dev/null 2>&1 && sha256sum "$wasm" || shasum -a 256 "$wasm") | cut -d' ' -f1 )"
echo "$wasm $hash"
STUB

cat > "$sandbox/scripts/bindings.sh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
rm -rf dist/bindings && mkdir -p dist/bindings
printf 'export const pact = {};\n' > dist/bindings/pact.ts
tar -czf dist/pactwright-pact-bindings.tgz -C dist bindings
echo "dist/pactwright-pact-bindings.tgz"
STUB

chmod +x "$sandbox/scripts/build.sh" "$sandbox/scripts/bindings.sh"

release_out="$(bash "$sandbox/scripts/release-assets.sh" v9.9.9-test)"
for asset in pactwright_pact.wasm pactwright_pact.wasm.sha256 \
  pactwright-pact-bindings.tgz test-vectors.tgz NOTES.md; do
  assert_contains "release output lists $asset" "$asset" "$release_out"
done
bundle="$sandbox/dist/release"
verify_bundle "$bundle" "$sandbox/test-vectors"
passed=$((passed + 1))

# ---------------------------------------------------------------- negative cases

# Empty WASM fails the non-empty check.
bad="$tmpdir/bad-empty"
cp -R "$bundle" "$bad"
: > "$bad/pactwright_pact.wasm"
if (verify_bundle "$bad" "$sandbox/test-vectors") >/dev/null 2>&1; then
  fail "empty pact WASM was accepted"
fi
passed=$((passed + 1))

# Missing WASM magic header fails.
bad="$tmpdir/bad-magic"
cp -R "$bundle" "$bad"
printf 'not-a-wasm-binary' > "$bad/pactwright_pact.wasm"
if (verify_bundle "$bad" "$sandbox/test-vectors") >/dev/null 2>&1; then
  fail "WASM without \\0asm header was accepted"
fi
passed=$((passed + 1))

# A changed WASM no longer matches its checksum file.
bad="$tmpdir/bad-checksum"
cp -R "$bundle" "$bad"
printf 'x' >> "$bad/pactwright_pact.wasm"
if (verify_bundle "$bad" "$sandbox/test-vectors") >/dev/null 2>&1; then
  fail "checksum mismatch was accepted"
fi
passed=$((passed + 1))

# A changed vector inside the tarball fails.
bad="$tmpdir/bad-vector"
cp -R "$bundle" "$bad"
extract="$(mktemp -d "$tmpdir/vector.XXXXXX")"
tar -xzf "$bundle/test-vectors.tgz" -C "$extract"
first_vector="$(find "$extract/test-vectors" -maxdepth 1 -name '*.json' | head -n 1)"
[ -n "$first_vector" ] || fail "no JSON vector found in bundle"
printf ' ' >> "$first_vector"
tar -czf "$bad/test-vectors.tgz" -C "$extract" test-vectors
if (verify_bundle "$bad" "$sandbox/test-vectors") >/dev/null 2>&1; then
  fail "changed test vector was accepted"
fi
passed=$((passed + 1))

# A missing vector inside the tarball fails.
bad="$tmpdir/bad-missing-vector"
cp -R "$bundle" "$bad"
extract="$(mktemp -d "$tmpdir/missing.XXXXXX")"
tar -xzf "$bundle/test-vectors.tgz" -C "$extract"
first_vector="$(find "$extract/test-vectors" -maxdepth 1 -name '*.json' | head -n 1)"
rm -f "$first_vector"
tar -czf "$bad/test-vectors.tgz" -C "$extract" test-vectors
if (verify_bundle "$bad" "$sandbox/test-vectors") >/dev/null 2>&1; then
  fail "tarball missing a vector was accepted"
fi
passed=$((passed + 1))

# release-assets.sh rejects a missing tag.
if bash "$sandbox/scripts/release-assets.sh" >/dev/null 2>&1; then
  fail "release-assets.sh accepted a missing tag"
fi
passed=$((passed + 1))

# release-assets.sh fails closed when test-vectors/ is absent.
nodir="$tmpdir/nodir"
mkdir -p "$nodir/scripts"
cp scripts/release-assets.sh "$nodir/scripts/"
cp "$sandbox/scripts/build.sh" "$sandbox/scripts/bindings.sh" "$nodir/scripts/"
cp CHANGELOG.md "$nodir/"
chmod +x "$nodir/scripts/build.sh" "$nodir/scripts/bindings.sh"
if bash "$nodir/scripts/release-assets.sh" v9.9.9-test >/dev/null 2>&1; then
  fail "release-assets.sh accepted a missing test-vectors directory"
fi
passed=$((passed + 1))

echo "test_release_assets.sh: ${passed} passed."
