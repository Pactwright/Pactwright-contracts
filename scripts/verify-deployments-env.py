#!/usr/bin/env python3
"""Validate deployments/*.env contract IDs, StrKeys, and WASM hashes against DEPLOYMENTS.md.

Uses Python 3 stdlib only with zero network calls. Fails closed on malformed
StrKeys, malformed 64-hex hashes, placeholder values (TODO, TBD, all-zeros),
or any deployed contract ID / WASM hash missing from DEPLOYMENTS.md.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
from pathlib import Path
import re
import sys
from typing import Sequence

_CONTRACT_STRKEY_RE = re.compile(r"^C[A-Z2-7]{55}$")
_ACCOUNT_STRKEY_RE = re.compile(r"^G[A-Z2-7]{55}$")
_HEX64_RE = re.compile(r"^[0-9a-fA-F]{64}$")

_PLACEHOLDER_EXACT = {
    "todo",
    "tbd",
    "xxx",
    "fixme",
    "placeholder",
    "changeme",
    "replace_me",
    "none",
    "null",
}

_CONTRACT_ID_KEYS = {
    "PACT_CONTRACT_ID",
    "RECEIPT_ANCHOR_ID",
    "USDC_SAC_ID",
}

_HASH_KEYS = {
    "PACT_WASM_HASH",
    "RECEIPT_ANCHOR_WASM_HASH",
}

_ACCOUNT_KEYS = {
    "ADMIN_ADDRESS",
    "ADMIN_ID",
    "ANCHORER_ADDRESS",
    "DEPLOYER_ADDRESS",
    "SPONSOR_ADDRESS",
    "VERIFIER_ADDRESS",
}


@dataclass(frozen=True)
class ValidationErrorItem:
    """A single validation failure in an env file."""

    file: str
    key: str
    message: str


def is_placeholder(value: str) -> bool:
    """Return True if value looks like an unfilled placeholder or all-zeros."""
    stripped = value.strip()
    if not stripped:
        return False
    lowered = stripped.lower()
    if lowered in _PLACEHOLDER_EXACT:
        return True
    if any(tok in lowered for tok in ("todo", "tbd", "placeholder", "changeme")):
        return True
    if stripped.startswith("<") and stripped.endswith(">"):
        return True
    # All-zeros (e.g. 0000...0000) or degenerate StrKey all-A/all-0 payloads.
    if re.fullmatch(r"0+", stripped):
        return True
    if re.fullmatch(r"[CG][A0]{55}", stripped):
        return True
    return False


def is_valid_strkey(value: str, expected_prefix: str | None = None) -> bool:
    """Validate Stellar StrKey format (C... 56 chars or G... 56 chars)."""
    if expected_prefix == "C":
        return bool(_CONTRACT_STRKEY_RE.fullmatch(value))
    if expected_prefix == "G":
        return bool(_ACCOUNT_STRKEY_RE.fullmatch(value))
    return bool(_CONTRACT_STRKEY_RE.fullmatch(value) or _ACCOUNT_STRKEY_RE.fullmatch(value))


def is_valid_hex64(value: str) -> bool:
    """Validate a 64-character hexadecimal hash."""
    return bool(_HEX64_RE.fullmatch(value))


def parse_env_file(path: Path) -> dict[str, str]:
    """Parse KEY=VALUE pairs from a dotenv file, ignoring comments and blank lines."""
    entries: dict[str, str] = {}
    text = path.read_text(encoding="utf-8")
    for lineno, raw_line in enumerate(text.splitlines(), start=1):
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        if "=" not in line:
            raise ValueError(f"{path}:{lineno}: malformed line without '=': {raw_line!r}")
        key, val = line.split("=", 1)
        key = key.strip()
        val = val.strip()
        if not key:
            raise ValueError(f"{path}:{lineno}: empty key in line: {raw_line!r}")
        if (val.startswith('"') and val.endswith('"')) or (
            val.startswith("'") and val.endswith("'")
        ):
            if len(val) >= 2:
                val = val[1:-1]
        entries[key] = val
    return entries


def validate_env_entries(
    env_name: str,
    entries: dict[str, str],
    deployments_md: str,
    *,
    require_populated: bool = False,
) -> list[ValidationErrorItem]:
    """Validate parsed env entries against format rules and DEPLOYMENTS.md."""
    errors: list[ValidationErrorItem] = []
    deployments_lower = deployments_md.lower()

    populated_contract_or_hash = any(
        bool(entries.get(k, "").strip()) for k in (_CONTRACT_ID_KEYS | _HASH_KEYS)
    )
    if require_populated and not populated_contract_or_hash:
        errors.append(
            ValidationErrorItem(
                file=env_name,
                key="*",
                message="no contract IDs or WASM hashes are populated",
            )
        )
        return errors

    for key, value in entries.items():
        if not value:
            continue

        if is_placeholder(value):
            errors.append(
                ValidationErrorItem(
                    file=env_name,
                    key=key,
                    message=f"placeholder value detected: {value!r}",
                )
            )
            continue

        if key in _CONTRACT_ID_KEYS or key.endswith("_CONTRACT_ID") or key.endswith("_SAC_ID"):
            if not is_valid_strkey(value, expected_prefix="C"):
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"invalid contract StrKey (expected C... 56 chars): {value!r}",
                    )
                )
                continue
            if value not in deployments_md:
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"contract ID {value} not found in DEPLOYMENTS.md",
                    )
                )
            continue

        if key in _HASH_KEYS or key.endswith("_WASM_HASH") or key.endswith("_HASH"):
            if not is_valid_hex64(value):
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"invalid 64-hex hash: {value!r}",
                    )
                )
                continue
            if value.lower() not in deployments_lower:
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"WASM hash {value} not found in DEPLOYMENTS.md",
                    )
                )
            continue

        if key in _ACCOUNT_KEYS or key.endswith("_ADDRESS") or key.endswith("_ACCOUNT_ID"):
            if not is_valid_strkey(value, expected_prefix="G"):
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"invalid account StrKey (expected G... 56 chars): {value!r}",
                    )
                )
            continue

        # Catch any other C... StrKey or 64-hex value (e.g. VERIFIER_PUBLIC_KEY).
        if len(value) == 56 and value[0] in ("C", "G") and value.isalnum():
            if not is_valid_strkey(value):
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"invalid StrKey format: {value!r}",
                    )
                )
            elif value.startswith("C") and value not in deployments_md:
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"contract ID {value} not found in DEPLOYMENTS.md",
                    )
                )
        elif key.endswith("_PUBLIC_KEY"):
            if not is_valid_hex64(value):
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"invalid 64-hex public key: {value!r}",
                    )
                )
            elif value.lower() not in deployments_lower:
                errors.append(
                    ValidationErrorItem(
                        file=env_name,
                        key=key,
                        message=f"public key {value} not found in DEPLOYMENTS.md",
                    )
                )

    return errors


def verify_deployments(
    deployments_dir: Path,
    deployments_md_path: Path,
    *,
    require_populated: bool = False,
) -> list[ValidationErrorItem]:
    """Validate all deployments/*.env files against DEPLOYMENTS.md."""
    if not deployments_md_path.is_file():
        return [
            ValidationErrorItem(
                file=str(deployments_md_path),
                key="*",
                message="DEPLOYMENTS.md not found",
            )
        ]
    deployments_md = deployments_md_path.read_text(encoding="utf-8")

    env_files = sorted(deployments_dir.glob("*.env"))
    if not env_files:
        return [
            ValidationErrorItem(
                file=str(deployments_dir),
                key="*",
                message="no *.env files found in deployments directory",
            )
        ]

    all_errors: list[ValidationErrorItem] = []
    for env_path in env_files:
        try:
            entries = parse_env_file(env_path)
        except ValueError as exc:
            all_errors.append(
                ValidationErrorItem(file=env_path.name, key="*", message=str(exc))
            )
            continue
        all_errors.extend(
            validate_env_entries(
                env_path.name,
                entries,
                deployments_md,
                require_populated=require_populated,
            )
        )
    return all_errors


def build_arg_parser() -> argparse.ArgumentParser:
    repo_root = Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(
        description="Validate deployments/*.env contract IDs and WASM hashes against DEPLOYMENTS.md."
    )
    parser.add_argument(
        "--deployments-dir",
        type=Path,
        default=repo_root / "deployments",
        help="Directory containing *.env deployment files (default: deployments/).",
    )
    parser.add_argument(
        "--deployments-md",
        type=Path,
        default=repo_root / "DEPLOYMENTS.md",
        help="Path to DEPLOYMENTS.md (default: DEPLOYMENTS.md).",
    )
    parser.add_argument(
        "--require-populated",
        action="store_true",
        help="Fail if an env file has no populated contract IDs or WASM hashes.",
    )
    return parser


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    errors = verify_deployments(
        args.deployments_dir,
        args.deployments_md,
        require_populated=args.require_populated,
    )
    if errors:
        for err in errors:
            print(f"FAIL [{err.file}] {err.key}: {err.message}", file=sys.stderr)
        return 1

    env_count = len(list(args.deployments_dir.glob("*.env")))
    print(f"OK: validated {env_count} deployment env file(s) against {args.deployments_md.name}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
