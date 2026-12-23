#!/usr/bin/env bash
# Build or verify a reproducible audit bundle (issue #216, ROADMAP P8-01).
#
#   scripts/audit-bundle.sh --out <dir> [--allow-dirty]
#   scripts/audit-bundle.sh --verify <tarball>
#
# The bundle is a deterministic tar.gz containing contract sources, Cargo.lock,
# rust-toolchain.toml, vendor/wasm/SHA256SUMS, the audit scope and design docs,
# COMMIT_METADATA.txt (git commit metadata) and SHA256SUMS. target/ and .git/
# are never included. The build fails on a dirty tracked tree unless --allow-dirty.
set -euo pipefail
cd "$(dirname "$0")/.."

WORKDIR=""
cleanup() {
  if [ -n "$WORKDIR" ] && [ -d "$WORKDIR" ]; then
    rm -rf "$WORKDIR"
  fi
}
trap cleanup EXIT

die() { echo "error: $*" >&2; exit 1; }
usage() {
  echo "usage: scripts/audit-bundle.sh --out <dir> [--allow-dirty]" >&2
  echo "       scripts/audit-bundle.sh --verify <tarball>" >&2
  exit 2
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}
sha256_check_dir() {
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$1" && sha256sum -c SHA256SUMS)
  else
    (cd "$1" && shasum -a 256 -c SHA256SUMS)
  fi
}

verify_bundle() {
  local tarball="$1"
  [ -f "$tarball" ] || die "bundle not found: $tarball"
  [ -r "$tarball" ] || die "bundle not readable: $tarball"

  local listing
  listing="$(tar -tzf "$tarball")" || die "not a valid tar.gz: $tarball"
  if printf '%s\n' "$listing" | grep -qE '(^/|(^|/)\.\.(/|$))'; then
    die "unsafe path in bundle: $tarball"
  fi
  if ! printf '%s\n' "$listing" | grep -qx 'audit-bundle/SHA256SUMS'; then
    die "bundle is missing audit-bundle/SHA256SUMS"
  fi
  if ! printf '%s\n' "$listing" | grep -qx 'audit-bundle/COMMIT_METADATA.txt'; then
    die "bundle is missing audit-bundle/COMMIT_METADATA.txt"
  fi

  WORKDIR="$(mktemp -d)"
  local tmp="$WORKDIR"
  tar -xzf "$tarball" -C "$tmp" || die "failed to extract bundle"
  [ -d "$tmp/audit-bundle" ] || die "bundle must contain audit-bundle/"
  sha256_check_dir "$tmp/audit-bundle" >/dev/null || die "SHA256SUMS check failed"
  echo "OK: $tarball verifies"
}

build_bundle() {
  local out="$1" allow_dirty="$2"

  git rev-parse --is-inside-work-tree >/dev/null 2>&1 || die "not a git repository"
  if [ "$allow_dirty" != "1" ]; then
    if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
      die "working tree has uncommitted modifications (use --allow-dirty to override)"
    fi
  fi

  local required=(
    contracts/pact/src
    Cargo.lock
    rust-toolchain.toml
    vendor/wasm/SHA256SUMS
    docs/AUDIT_SCOPE.md
    docs/INVARIANTS.md
    docs/SECURITY_MODEL.md
  )
  local p
  for p in "${required[@]}"; do
    [ -e "$p" ] || die "required bundle input missing: $p"
  done

  WORKDIR="$(mktemp -d)"
  local tmp="$WORKDIR"
  local stage="$tmp/audit-bundle"
  mkdir -p "$stage/contracts/pact" "$stage/vendor/wasm" "$stage/docs"

  # Copy contract sources, excluding tests and build output.
  cp -R contracts/pact/src "$stage/contracts/pact/src"
  find "$stage/contracts/pact/src" -type f ! -name '*.rs' -delete
  find "$stage/contracts/pact/src" -type d -empty -delete
  cp Cargo.lock rust-toolchain.toml "$stage/"
  cp vendor/wasm/SHA256SUMS "$stage/vendor/wasm/"
  cp docs/AUDIT_SCOPE.md docs/INVARIANTS.md docs/SECURITY_MODEL.md "$stage/docs/"

  {
    echo "commit: $(git rev-parse HEAD)"
    echo "tree: $(git rev-parse 'HEAD^{tree}')"
    echo "author_date: $(git log -1 --format=%aI)"
    echo "commit_date: $(git log -1 --format=%cI)"
    echo "subject: $(git log -1 --format=%s)"
  } > "$stage/COMMIT_METADATA.txt"

  # Deterministic list: every file except SHA256SUMS, sorted in C locale.
  (
    cd "$stage"
    LC_ALL=C find . -type f ! -name SHA256SUMS -print \
      | LC_ALL=C sort \
      | sed 's|^\./||' \
      | while IFS= read -r f; do
          printf '%s  %s\n' "$(sha256 "$f")" "$f"
        done
  ) > "$tmp/SHA256SUMS"
  mv "$tmp/SHA256SUMS" "$stage/SHA256SUMS"

  mkdir -p "$out"
  # Reproducible archive: fixed mtime/owner, sorted entries, no gzip timestamp.
  tar --sort=name --mtime='@0' --owner=0 --group=0 --numeric-owner \
    -C "$tmp" -cf - audit-bundle | gzip -n > "$out/audit-bundle.tar.gz"

  echo "bundle: $out/audit-bundle.tar.gz"
  echo "sha256: $(sha256 "$out/audit-bundle.tar.gz")"
}

MODE=""
OUT=""
VERIFY=""
ALLOW_DIRTY="0"
while [ $# -gt 0 ]; do
  case "$1" in
    --out)
      [ $# -ge 2 ] || usage
      MODE="out"; OUT="$2"; shift 2 ;;
    --verify)
      [ $# -ge 2 ] || usage
      MODE="verify"; VERIFY="$2"; shift 2 ;;
    --allow-dirty)
      ALLOW_DIRTY="1"; shift ;;
    -h|--help) usage ;;
    *) echo "error: unknown argument: $1" >&2; usage ;;
  esac
done

[ -n "$MODE" ] || usage
if [ "$MODE" = "out" ]; then
  build_bundle "$OUT" "$ALLOW_DIRTY"
else
  verify_bundle "$VERIFY"
fi
