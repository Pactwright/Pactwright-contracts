#!/usr/bin/env python3
"""Validate deployments/*.env against DEPLOYMENTS.md. ROADMAP XC-37 (issue #212).

Checks that:
  * every non-empty contract ID is a valid Stellar StrKey (C... 56 chars),
  * account IDs (G...) are valid StrKeys (G... 56 chars),
  * every non-empty 64-hex hash is lowercase hex of length 64,
  * placeholder values (TODO, TBD, all-zeros) fail closed,
  * every contract ID and 64-hex hash in the env files is present in DEPLOYMENTS.md.

Lifecycle fields such as NETWORK, SOURCE and ANCHORER are identity names, not addresses,
and are left alone. Empty values are treated as "not deployed yet" (pubnet) and skipped.
Python 3 standard library only; no network access.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

CONTRACT_ID_RE = re.compile(r"^C[A-Z2-7]{55}$")
ACCOUNT_ID_RE = re.compile(r"^G[A-Z2-7]{55}$")
HASH_RE = re.compile(r"^[0-9a-f]{64}$")
PLACEHOLDER_RE = re.compile(r"(?i)(TODO|TBD|TBA|FIXME|PLACEHOLDER|CHANGEME)")
ALL_ZEROS_RE = re.compile(r"^0+$")

CONTRACT_KEYS = {
    "PACT_CONTRACT_ID",
    "RECEIPT_ANCHOR_ID",
    "USDC_SAC_ID",
}
HASH_KEYS = {
    "PACT_WASM_HASH",
    "RECEIPT_ANCHOR_WASM_HASH",
    "VERIFIER_PUBLIC_KEY",
}
ACCOUNT_KEYS = {"ADMIN", "ADMIN_ADDRESS", "ANCHORER_ADDRESS"}


def parse_env_file(path: Path) -> dict[str, str]:
    """Parse KEY=VALUE lines. Reject malformed lines and duplicate keys."""
    values: dict[str, str] = {}
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"{path}:{lineno}: expected KEY=VALUE, got {raw!r}")
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip()
        if not key or not re.fullmatch(r"[A-Z0-9_]+", key):
            raise ValueError(f"{path}:{lineno}: invalid key {key!r}")
        if key in values:
            raise ValueError(f"{path}:{lineno}: duplicate key {key}")
        values[key] = value
    if not values:
        raise ValueError(f"{path}: file has no KEY=VALUE entries")
    return values


def validate_value(key: str, value: str) -> list[str]:
    """Validate one env value. Empty values are skipped; invalid ones fail closed."""
    errors: list[str] = []
    if value == "":
        return errors

    if PLACEHOLDER_RE.search(value):
        errors.append(f"{key}: placeholder value {value!r} is not a real deployment value")
        return errors
    if ALL_ZEROS_RE.fullmatch(value):
        errors.append(f"{key}: all-zero placeholder {value!r} is not a real deployment value")
        return errors

    if key.endswith("_CONTRACT_ID") or key in CONTRACT_KEYS:
        if not CONTRACT_ID_RE.fullmatch(value):
            errors.append(
                f"{key}: {value!r} is not a contract StrKey (C + 55 base32 chars)"
            )
    elif key.endswith("_WASM_HASH") or key in HASH_KEYS or key.endswith("_HASH"):
        if not HASH_RE.fullmatch(value):
            errors.append(
                f"{key}: {value!r} is not a 64-character lowercase hex hash"
            )
    elif key in ACCOUNT_KEYS or key.endswith("_ADDRESS"):
        if not ACCOUNT_ID_RE.fullmatch(value):
            errors.append(
                f"{key}: {value!r} is not an account StrKey (G + 55 base32 chars)"
            )
    elif key.endswith("_ID"):
        if value.startswith("G"):
            if not ACCOUNT_ID_RE.fullmatch(value):
                errors.append(
                    f"{key}: {value!r} is not an account StrKey (G + 55 base32 chars)"
                )
        elif not CONTRACT_ID_RE.fullmatch(value):
            errors.append(
                f"{key}: {value!r} is not a contract StrKey (C + 55 base32 chars)"
            )
    elif value[:1] in ("C", "G") and len(value) > 20:
        # Catch misplaced addresses under unexpected keys.
        pattern = CONTRACT_ID_RE if value.startswith("C") else ACCOUNT_ID_RE
        if not pattern.fullmatch(value):
            errors.append(f"{key}: {value!r} is not a valid Stellar StrKey")
    return errors


def validate_env_file(path: Path) -> list[str]:
    """Parse and validate one env file, returning error strings."""
    try:
        values = parse_env_file(path)
    except (OSError, ValueError) as exc:
        return [str(exc)]
    errors: list[str] = []
    for key, value in values.items():
        for error in validate_value(key, value):
            errors.append(f"{path}: {error}")
    return errors


def referenced_values(path: Path) -> tuple[list[tuple[str, str]], list[tuple[str, str]]]:
    """Return (contract ids, 64-hex hashes) that the env file declares."""
    values = parse_env_file(path)
    contracts: list[tuple[str, str]] = []
    hashes: list[tuple[str, str]] = []
    for key, value in values.items():
        if not value or PLACEHOLDER_RE.search(value) or ALL_ZEROS_RE.fullmatch(value):
            continue
        if key.endswith("_CONTRACT_ID") or key in CONTRACT_KEYS or (
            key.endswith("_ID") and value.startswith("C")
        ):
            if CONTRACT_ID_RE.fullmatch(value):
                contracts.append((key, value))
        if (
            key.endswith("_HASH")
            or key in HASH_KEYS
            or (key.endswith("_PUBLIC_KEY") and HASH_RE.fullmatch(value))
        ):
            if HASH_RE.fullmatch(value):
                hashes.append((key, value))
    return contracts, hashes


def validate_repo(deployments_dir: Path, deployments_md: Path) -> list[str]:
    """Validate every deployments/*.env file against DEPLOYMENTS.md."""
    errors: list[str] = []
    if not deployments_dir.is_dir():
        return [f"deployments directory not found: {deployments_dir}"]
    if not deployments_md.is_file():
        return [f"DEPLOYMENTS.md not found: {deployments_md}"]
    env_files = sorted(deployments_dir.glob("*.env"))
    if not env_files:
        return [f"no .env files found in {deployments_dir}"]

    try:
        md_text = deployments_md.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"cannot read {deployments_md}: {exc}"]

    for env_file in env_files:
        errors.extend(validate_env_file(env_file))
        try:
            contracts, hashes = referenced_values(env_file)
        except (OSError, ValueError):
            continue  # parse error already reported by validate_env_file
        for key, value in contracts:
            if value not in md_text:
                errors.append(
                    f"{env_file}: {key} {value} does not appear in {deployments_md}"
                )
        for key, value in hashes:
            if value not in md_text:
                errors.append(
                    f"{env_file}: {key} {value} does not appear in {deployments_md}"
                )
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate deployments/*.env against DEPLOYMENTS.md."
    )
    parser.add_argument(
        "--deployments-dir",
        default="deployments",
        type=Path,
        help="directory holding *.env files (default: deployments)",
    )
    parser.add_argument(
        "--deployments-md",
        default="DEPLOYMENTS.md",
        type=Path,
        help="deployment reference Markdown file (default: DEPLOYMENTS.md)",
    )
    args = parser.parse_args(argv)

    errors = validate_repo(args.deployments_dir, args.deployments_md)
    if errors:
        for error in errors:
            print(f"error: {error}", file=sys.stderr)
        print(
            f"verify-deployments-env.py: FAILED with {len(errors)} error(s)",
            file=sys.stderr,
        )
        return 1

    count = len(list(args.deployments_dir.glob("*.env")))
    print(
        f"verify-deployments-env.py: OK ({count} env file(s) match {args.deployments_md})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
