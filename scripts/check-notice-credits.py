#!/usr/bin/env python3
"""Verify that all seven source projects and their license attributions remain in NOTICE."""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

REQUIRED_PROJECTS: dict[str, tuple[str, ...]] = {
    "Accensa": ("mit", "apache-2.0"),
    "Tollcraft": ("apache-2.0", "mit"),
    "Witness": ("apache-2.0",),
    "Ficha": ("mit",),
    "Vespi": ("apache-2.0",),
    "Pollar": ("no license", "partnership only"),
    "BookerBob": ("mit",),
}


def extract_project_blocks(content: str) -> dict[str, str]:
    """Extract per-project text blocks keyed by lowercase project name."""
    blocks: dict[str, str] = {}
    lines = content.splitlines()
    project_names = {name.lower(): name for name in REQUIRED_PROJECTS}

    current_key: str | None = None
    current_lines: list[str] = []

    for line in lines:
        stripped = line.strip()
        if not stripped:
            if current_key is not None:
                blocks[current_key] = "\n".join(current_lines)
                current_key = None
                current_lines = []
            continue

        # A top-level project heading starts at column 0 with the project name.
        if not line[0].isspace():
            match = re.match(r"^([A-Za-z0-9_-]+)\b", stripped)
            if match and match.group(1).lower() in project_names:
                if current_key is not None:
                    blocks[current_key] = "\n".join(current_lines)
                current_key = match.group(1).lower()
                current_lines = [stripped]
                continue

        if current_key is not None:
            current_lines.append(stripped)

    if current_key is not None:
        blocks[current_key] = "\n".join(current_lines)

    return blocks


def check_notice_text(content: str) -> tuple[list[str], list[str]]:
    """Return (missing_projects, missing_attributions) for NOTICE content."""
    blocks = extract_project_blocks(content)
    missing_projects: list[str] = []
    missing_attributions: list[str] = []

    for project, expected_tokens in REQUIRED_PROJECTS.items():
        key = project.lower()
        block = blocks.get(key)
        if block is None:
            missing_projects.append(project)
            continue

        block_lower = block.lower()
        if not any(token in block_lower for token in expected_tokens):
            missing_attributions.append(project)

    return missing_projects, missing_attributions


def check_notice_file(notice_path: Path) -> int:
    """Validate the NOTICE file at notice_path; return 0 on pass, 1 on failure."""
    if not notice_path.is_file():
        print(f"error: NOTICE file not found: {notice_path}", file=sys.stderr)
        return 1

    content = notice_path.read_text(encoding="utf-8")
    if not content.strip():
        print(f"error: NOTICE file is empty: {notice_path}", file=sys.stderr)
        return 1

    missing_projects, missing_attributions = check_notice_text(content)
    if missing_projects or missing_attributions:
        if missing_projects:
            print(
                f"error: missing required source project(s) in {notice_path}: "
                + ", ".join(missing_projects),
                file=sys.stderr,
            )
        if missing_attributions:
            print(
                f"error: missing license attribution for project(s) in {notice_path}: "
                + ", ".join(missing_attributions),
                file=sys.stderr,
            )
        return 1

    print(
        f"ok: {notice_path} credits all {len(REQUIRED_PROJECTS)} source projects "
        f"({', '.join(REQUIRED_PROJECTS)}) with license attributions."
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    default_notice = Path(__file__).resolve().parent.parent / "NOTICE"
    parser = argparse.ArgumentParser(
        description="Verify all 7 source projects and license attributions exist in NOTICE."
    )
    parser.add_argument(
        "notice",
        nargs="?",
        default=str(default_notice),
        help=f"Path to NOTICE file (default: {default_notice})",
    )
    args = parser.parse_args(argv)
    return check_notice_file(Path(args.notice))


if __name__ == "__main__":
    sys.exit(main())
