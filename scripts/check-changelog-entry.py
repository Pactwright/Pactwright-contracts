#!/usr/bin/env python3
"""Validate Keep-a-Changelog headings in CHANGELOG.md and reject duplicate versions."""

from __future__ import annotations

import argparse
import datetime
import re
import sys
from pathlib import Path

UNRELEASED_RE = re.compile(r"^## \[Unreleased\]$")
SEMVER_HEADING_RE = re.compile(
    r"^## \["
    r"(?P<version>"
    r"(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
    r")"
    r"\] - (?P<date>\d{4}-\d{2}-\d{2})$"
)


def validate_changelog_text(content: str) -> list[str]:
    """Validate CHANGELOG.md content and return a list of error strings."""
    errors: list[str] = []
    if not content.strip():
        return ["CHANGELOG.md is empty"]

    unreleased_count = 0
    seen_versions: dict[str, int] = {}
    in_fence = False

    for lineno, raw_line in enumerate(content.splitlines(), start=1):
        line = raw_line.rstrip()
        if line.lstrip().startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue

        if not line.startswith("## "):
            continue

        if UNRELEASED_RE.match(line):
            unreleased_count += 1
            if unreleased_count > 1:
                errors.append(f"line {lineno}: duplicate [Unreleased] heading")
            elif seen_versions:
                errors.append(
                    f"line {lineno}: [Unreleased] heading must appear before versioned releases"
                )
            continue

        match = SEMVER_HEADING_RE.match(line)
        if not match:
            errors.append(
                f"line {lineno}: invalid heading {line!r}; expected '## [Unreleased]' "
                "or '## [X.Y.Z] - YYYY-MM-DD'"
            )
            continue

        version = match.group("version")
        date_str = match.group("date")

        try:
            datetime.date.fromisoformat(date_str)
        except ValueError:
            errors.append(
                f"line {lineno}: invalid calendar date {date_str!r} in heading {line!r}"
            )

        if version in seen_versions:
            errors.append(
                f"line {lineno}: duplicate version [{version}] "
                f"(first seen on line {seen_versions[version]})"
            )
        else:
            seen_versions[version] = lineno

    if unreleased_count == 0:
        errors.append("missing required '## [Unreleased]' heading")

    return errors


def check_changelog_file(changelog_path: Path) -> int:
    """Validate CHANGELOG.md at changelog_path; return 0 on pass, 1 on failure."""
    if not changelog_path.is_file():
        print(f"error: CHANGELOG file not found: {changelog_path}", file=sys.stderr)
        return 1

    content = changelog_path.read_text(encoding="utf-8")
    errors = validate_changelog_text(content)
    if errors:
        for err in errors:
            print(f"error: {changelog_path}: {err}", file=sys.stderr)
        return 1

    print(f"ok: {changelog_path} has valid Keep-a-Changelog headings.")
    return 0


def main(argv: list[str] | None = None) -> int:
    default_changelog = Path(__file__).resolve().parent.parent / "CHANGELOG.md"
    parser = argparse.ArgumentParser(
        description="Verify Keep-a-Changelog headings and reject duplicate versions."
    )
    parser.add_argument(
        "changelog",
        nargs="?",
        default=str(default_changelog),
        help=f"Path to CHANGELOG.md (default: {default_changelog})",
    )
    args = parser.parse_args(argv)
    return check_changelog_file(Path(args.changelog))


if __name__ == "__main__":
    sys.exit(main())
