#!/usr/bin/env bash
# Verify that the TypeScript bindings generated from the current pact WASM match the
# checked-out dist/bindings, or that the freshly generated bindings are valid TypeScript.
# ROADMAP C-58 (issue #220).
#
#   scripts/verify-bindings-fresh.sh [--wasm <path>] [--dist <dir>]
#
# Bindings are generated into a temporary directory, so the repository tree stays clean.
# When dist/bindings exists, it is diffed against the generated output and any drift exits 1.
# When dist/bindings is absent, the generated TypeScript is syntax-checked with tsc when
# available, with a structural fallback otherwise.
set -euo pipefail
cd "$(dirname "$0")/.."

wasm=""
dist_dir="dist/bindings"
while [ $# -gt 0 ]; do
  case "$1" in
    --wasm)
      [ $# -ge 2 ] || { echo "error: --wasm needs a path" >&2; exit 2; }
      wasm="$2"
      shift
      ;;
    --dist)
      [ $# -ge 2 ] || { echo "error: --dist needs a directory" >&2; exit 2; }
      dist_dir="$2"
      shift
      ;;
    -h|--help)
      echo "usage: scripts/verify-bindings-fresh.sh [--wasm <path>] [--dist <dir>]"
      exit 0
      ;;
    *)
      echo "error: unknown argument '$1'" >&2
      echo "usage: scripts/verify-bindings-fresh.sh [--wasm <path>] [--dist <dir>]" >&2
      exit 2
      ;;
  esac
  shift
done

for prereq in scripts/bindings.sh scripts/build.sh; do
  if [ ! -f "$prereq" ]; then
    echo "error: $prereq not found; run this script from the pactwright-contracts repository" >&2
    exit 1
  fi
done

if ! command -v stellar >/dev/null 2>&1; then
  echo "error: stellar CLI not found in PATH; install stellar-cli v28.1.0, then re-run scripts/verify-bindings-fresh.sh" >&2
  exit 1
fi

if [ -z "$wasm" ]; then
  if ! build_output="$(scripts/build.sh)"; then
    echo "error: scripts/build.sh failed; fix the build before verifying bindings" >&2
    exit 1
  fi
  read -r wasm _hash <<< "$build_output"
fi
if [ ! -s "$wasm" ]; then
  echo "error: WASM file '$wasm' not found or empty; run scripts/build.sh or pass --wasm" >&2
  exit 1
fi

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

if ! stellar contract bindings typescript --wasm "$wasm" --output-dir "$tmpdir/bindings" --overwrite; then
  echo "error: 'stellar contract bindings typescript' failed; bindings were not generated" >&2
  exit 1
fi

if [ ! -d "$tmpdir/bindings" ]; then
  echo "error: stellar CLI produced no bindings directory" >&2
  exit 1
fi
ts_files=()
while IFS= read -r -d '' file; do
  ts_files+=("$file")
done < <(find "$tmpdir/bindings" -type f -name '*.ts' -print0)
if [ ${#ts_files[@]} -eq 0 ]; then
  echo "error: stellar CLI produced no TypeScript bindings" >&2
  exit 1
fi

if [ -d "$dist_dir" ]; then
  if ! diff -ru "$dist_dir" "$tmpdir/bindings" > "$tmpdir/bindings.diff"; then
    cat "$tmpdir/bindings.diff" >&2
    echo "error: generated bindings differ from $dist_dir; run scripts/bindings.sh and rebuild the release asset" >&2
    exit 1
  fi
  echo "bindings fresh: $dist_dir matches the bindings generated from $wasm"
  exit 0
fi

if command -v tsc >/dev/null 2>&1; then
  printf "declare module '*';\n" > "$tmpdir/shims.d.ts"
  if ! tsc --noEmit --skipLibCheck --target ES2020 --module ESNext \
    --moduleResolution bundler "${ts_files[@]}" "$tmpdir/shims.d.ts"; then
    echo "error: generated TypeScript bindings do not type-check" >&2
    exit 1
  fi
  echo "bindings fresh: generated TypeScript passed tsc syntax validation ($dist_dir not present)"
  exit 0
fi

for file in "${ts_files[@]}"; do
  if [ ! -s "$file" ] || ! grep -q 'export ' "$file"; then
    echo "error: generated binding '$file' is empty or has no exports" >&2
    exit 1
  fi
done
echo "bindings fresh: ${#ts_files[@]} TypeScript binding file(s) generated; tsc not found, structural check passed"
