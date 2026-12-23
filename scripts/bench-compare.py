#!/usr/bin/env python3
"""Compare full pact lifecycle costs from budget.toml (issue #217).

Reads the [tier_b] entrypoints from budget.toml and sums them into the four
lifecycle paths sellers care about:

    M2 happy path          open + record_verdict + settle
    M2 denied/release path open + record_verdict + release
    M2 silence-pay path    open + settle
    Metered close path     open + close_meter

Each row reports CPU instructions, read bytes, write bytes and fee stroops.
--extend-ttl adds the optional extend_pact_ttl entry to every path.

Usage: python3 scripts/bench-compare.py [--budget budget.toml] [--extend-ttl]
Python 3 standard library only; output is deterministic Markdown.
"""

from __future__ import annotations

import argparse
import re
import sys
import tomllib
from pathlib import Path

REQUIRED_METRICS = ("instructions", "disk_read_bytes", "write_bytes", "fee_stroops")

PATHS = (
    ("M2 happy path", ("open", "record_verdict", "settle")),
    ("M2 denied/release path", ("open", "record_verdict", "release")),
    ("M2 silence-pay path", ("open", "settle")),
    ("Metered close path", ("open", "close_meter")),
)

DEFAULT_BUDGET = Path("budget.toml")


class BudgetError(ValueError):
    """Raised when budget.toml is missing or malformed."""


def _as_int(name: str, key: str, value: object) -> int:
    if isinstance(value, bool) or not isinstance(value, int):
        raise BudgetError(f"tier_b.{name}.{key} must be an integer")
    if value < 0:
        raise BudgetError(f"tier_b.{name}.{key} must be non-negative")
    return value


def load_tier_b(path: Path) -> dict[str, dict[str, int]]:
    """Load and validate the [tier_b] table from budget.toml."""
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise BudgetError(f"cannot read {path}: {exc}") from exc
    try:
        data = tomllib.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise BudgetError(f"invalid TOML in {path}: {exc}") from exc

    tier_b = data.get("tier_b")
    if not isinstance(tier_b, dict) or not tier_b:
        raise BudgetError("[tier_b] table is missing or empty")

    entries: dict[str, dict[str, int]] = {}
    for name, body in tier_b.items():
        if not isinstance(body, dict):
            raise BudgetError(f"tier_b.{name} must be a table")
        metrics: dict[str, int] = {}
        for key in REQUIRED_METRICS:
            if key not in body:
                raise BudgetError(f"tier_b.{name} is missing '{key}'")
            metrics[key] = _as_int(name, key, body[key])
        entries[name] = metrics
    return entries


def compute_paths(
    entries: dict[str, dict[str, int]], *, extend_ttl: bool = False
) -> list[dict[str, object]]:
    """Sum each lifecycle path from the tier_b entries."""
    if extend_ttl and "extend_pact_ttl" not in entries:
        raise BudgetError(
            "--extend-ttl needs a tier_b.extend_pact_ttl entry in budget.toml"
        )
    if extend_ttl and entries["extend_pact_ttl"]["fee_stroops"] < 0:
        raise BudgetError("tier_b.extend_pact_ttl.fee_stroops must be non-negative")

    rows: list[dict[str, object]] = []
    for label, steps in PATHS:
        totals = {metric: 0 for metric in REQUIRED_METRICS}
        all_steps = list(steps)
        if extend_ttl:
            all_steps.append("extend_pact_ttl")
        for step in all_steps:
            if step not in entries:
                raise BudgetError(f"tier_b is missing entrypoint '{step}'")
            for metric in REQUIRED_METRICS:
                totals[metric] += entries[step][metric]
        rows.append({"path": label, "steps": all_steps, **totals})
    return rows


def render_markdown(rows: list[dict[str, object]], *, extend_ttl: bool = False) -> str:
    """Render the comparison as deterministic Markdown."""
    lines = [
        "# Pact lifecycle cost comparison",
        "",
        "Source: `budget.toml` `[tier_b]`. Totals are the sum of the per-entrypoint values."
        + (" Includes `extend_pact_ttl` in every path." if extend_ttl else ""),
        "",
        "| Lifecycle path | Transactions | CPU instructions | Read bytes | Write bytes | Fee (stroops) |",
        "|---|---|---:|---:|---:|---:|",
    ]
    for row in rows:
        steps = " + ".join(f"`{s}`" for s in row["steps"])  # type: ignore[union-attr]
        lines.append(
            f"| {row['path']} | {steps} | {row['instructions']:,} | "
            f"{row['disk_read_bytes']:,} | {row['write_bytes']:,} | "
            f"{row['fee_stroops']:,} |"
        )
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compare full pact lifecycle costs from budget.toml."
    )
    parser.add_argument("--budget", type=Path, default=DEFAULT_BUDGET)
    parser.add_argument(
        "--extend-ttl",
        action="store_true",
        help="include the optional extend_pact_ttl entrypoint in every path",
    )
    args = parser.parse_args(argv)

    try:
        entries = load_tier_b(args.budget)
        rows = compute_paths(entries, extend_ttl=args.extend_ttl)
    except BudgetError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    sys.stdout.write(render_markdown(rows, extend_ttl=args.extend_ttl))
    return 0


if __name__ == "__main__":
    sys.exit(main())
