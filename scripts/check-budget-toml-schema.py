#!/usr/bin/env python3
"""Validate budget.toml against the pact contract's exported entrypoints.

Every budget-tracked public entrypoint in contracts/pact/src/lib.rs must have an
entry under [tier_b] in budget.toml with positive integer limits (disk_read_bytes
may be 0). Every key in
[tier_b] must also match a real exported entrypoint, so a typo cannot silently
disable a budget regression check.

Read-only entrypoints, the constructor, the admin-only verifier rotation and the
TTL bump have no Tier A/B budget test today; they are listed as explicitly exempt
and are reported so the coverage is visible.

Usage:
    python3 scripts/check-budget-toml-schema.py
    python3 scripts/check-budget-toml-schema.py --lib <lib.rs> --budget <budget.toml>
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_LIB = ROOT / "contracts" / "pact" / "src" / "lib.rs"
DEFAULT_BUDGET = ROOT / "budget.toml"

REQUIRED_LIMITS = ("instructions", "disk_read_bytes", "write_bytes")

# record_verdict reads nothing from disk, so 0 is a real limit here: any read is a regression.
ZERO_ALLOWED = ("disk_read_bytes",)

# Exported entrypoints that are deliberately not budgeted (see budget.toml and
# contracts/pact/src/test/budget.rs). Everything else must be in [tier_b].
NON_BUDGETED_ENTRYPOINTS = {
    "__constructor": "runs once at deployment; not a callable entrypoint",
    "set_verifier": "admin-only verifier rotation; no escrow movement",
    "get_pact": "read-only getter; no escrow movement",
    "get_config": "read-only getter; no escrow movement",
    "extend_pact_ttl": "TTL bump only; no escrow movement",
}


def parse_entrypoints(source: str) -> list[str]:
    """Return the public `fn` names exported by the contract's #[contractimpl] block."""
    marker = "#[contractimpl]"
    idx = source.find(marker)
    if idx == -1:
        raise ValueError("lib.rs has no #[contractimpl] block")
    start = source.find("{", idx)
    if start == -1:
        raise ValueError("unterminated #[contractimpl] block")
    depth = 0
    end = -1
    for pos in range(start, len(source)):
        char = source[pos]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                end = pos
                break
    if end == -1:
        raise ValueError("unterminated #[contractimpl] block")
    block = source[start : end + 1]
    return re.findall(r"\bpub\s+fn\s+([A-Za-z_][A-Za-z0-9_]*)", block)


def _is_positive_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def load_budget(path: Path) -> dict:
    with open(path, "rb") as handle:
        return tomllib.load(handle)


def validate(budget: dict, entrypoints: list[str]) -> list[str]:
    """Return a list of schema errors; an empty list means the budget is valid."""
    errors: list[str] = []
    tier_b = budget.get("tier_b")
    if not isinstance(tier_b, dict):
        return ["budget.toml: missing or invalid [tier_b] table"]

    public = set(entrypoints)
    for name in entrypoints:
        if name in NON_BUDGETED_ENTRYPOINTS:
            continue
        if name not in tier_b:
            errors.append(
                f"budget.toml: missing [tier_b] entry for public entrypoint '{name}'"
            )

    for key, limits in tier_b.items():
        if key not in public:
            errors.append(
                f"budget.toml: [tier_b].{key} does not match any public entrypoint in lib.rs"
            )
            continue
        if not isinstance(limits, dict):
            errors.append(
                f"budget.toml: [tier_b].{key} must be a table of positive integer limits"
            )
            continue
        for metric in REQUIRED_LIMITS:
            if metric not in limits:
                errors.append(
                    f"budget.toml: [tier_b].{key} is missing required limit '{metric}'"
                )
        for metric, value in limits.items():
            if metric in ZERO_ALLOWED and value == 0 and type(value) is int:
                continue
            if not _is_positive_int(value):
                errors.append(
                    f"budget.toml: [tier_b].{key}.{metric} must be a positive integer, got {value!r}"
                )

    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Validate budget.toml against the pact contract's public entrypoints."
    )
    parser.add_argument("--lib", default=str(DEFAULT_LIB), help="path to contracts/pact/src/lib.rs")
    parser.add_argument("--budget", default=str(DEFAULT_BUDGET), help="path to budget.toml")
    args = parser.parse_args(argv)

    try:
        entrypoints = parse_entrypoints(Path(args.lib).read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        print(f"error: cannot read entrypoints from {args.lib}: {exc}", file=sys.stderr)
        return 1

    if not entrypoints:
        print(f"error: no public entrypoints found in {args.lib}", file=sys.stderr)
        return 1

    try:
        budget = load_budget(Path(args.budget))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        print(f"error: cannot read {args.budget}: {exc}", file=sys.stderr)
        return 1

    errors = validate(budget, entrypoints)
    if errors:
        for error in errors:
            print(f"error: {error}", file=sys.stderr)
        return 1

    budgeted = [name for name in entrypoints if name not in NON_BUDGETED_ENTRYPOINTS]
    exempt = [name for name in entrypoints if name in NON_BUDGETED_ENTRYPOINTS]
    print(
        f"budget.toml: {len(budgeted)} budgeted entrypoints covered: "
        + ", ".join(budgeted)
    )
    if exempt:
        print("budget.toml: exempt (not budgeted): " + ", ".join(exempt))
    return 0


if __name__ == "__main__":
    sys.exit(main())
