#!/usr/bin/env python3
"""Verify that NOTICE credits all seven source projects and their attributions.

ROADMAP C-60 (issue #222), ARCHITECTURE_ESSENTIALS §15.

Checks, case-insensitively, that each of Accensa, Tollcraft, Witness, Ficha, Vespi,
Pollar and BookerBob has a block in NOTICE and that the block states its license or,
for Pollar, that no license file exists (SDK and partnership only). Python 3 stdlib
only. Exits 1 and lists every missing project or attribution.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

# Each project maps to acceptable attribution markers inside its NOTICE block.
PROJECTS: dict[str, tuple[str, ...]] = {
    "Accensa": ("MIT", "Apache-2.0"),
    "Tollcraft": ("Apache-2.0", "MIT"),
    "Witness": ("Apache-2.0",),
    "Ficha": ("MIT",),
    "Vespi": ("Apache-2.0",),
    "BookerBob": ("MIT",),
    "Pollar": ("no license file", "partnership"),
}


def _blocks(text: str) -> list[str]:
    """Split NOTICE into blank-line separated paragraphs."""
    return [block.strip() for block in re.split(r"\n\s*\n", text) if block.strip()]


def _has_name(text: str, name: str) -> bool:
    # Match a project heading line (for example `Accensa (MIT / Apache-2.0)` or `Pollar`),
    # not a project name inside another project's URL.
    pattern = rf"^\s*{re.escape(name)}(?:\s*\(|\s*$)"
    return re.search(pattern, text, re.IGNORECASE | re.MULTILINE) is not None


def check_notice(text: str) -> list[str]:
    """Return a list of human-readable failures; an empty list means NOTICE is complete."""
    failures: list[str] = []
    blocks = _blocks(text)
    for project, markers in PROJECTS.items():
        matching = [block for block in blocks if _has_name(block, project)]
        if not matching:
            failures.append(f"missing project: {project}")
            continue
        block_text = "\n".join(matching).lower()
        if not any(marker.lower() in block_text for marker in markers):
            expected = " or ".join(f"'{marker}'" for marker in markers)
            failures.append(f"missing attribution for {project}: expected {expected}")
    return failures


def check_notice_file(path: Path) -> list[str]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as exc:
        return [f"cannot read NOTICE file '{path}': {exc}"]
    if not text.strip():
        return [f"NOTICE file '{path}' is empty"]
    return check_notice(text)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Check that NOTICE credits all seven Pactwright source projects.",
    )
    parser.add_argument(
        "--notice",
        default=str(Path(__file__).resolve().parent.parent / "NOTICE"),
        help="path to the NOTICE file (default: repository root NOTICE)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    path = Path(args.notice)
    failures = check_notice_file(path)
    if failures:
        for failure in failures:
            print(f"FAIL: {failure}", file=sys.stderr)
        print(f"check-notice-credits: {len(failures)} problem(s) found in {path}", file=sys.stderr)
        return 1
    print(
        "OK: NOTICE credits all 7 projects: " + ", ".join(PROJECTS) + f" ({path})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
