#!/usr/bin/env python3
"""Validate docs/adr/ADR-*.md files against the ADR hygiene rules (issue #215).

Checks:
- file name matches ADR-<digits>.md and the heading number matches the file number
- ADR numbers are unique
- every ADR has a Status header with one of Accepted, Superseded, Proposed, Deprecated
- every relative link resolves to a file in the repository
- a Superseded ADR references the superseding ADR number

Usage: python3 scripts/check-adr-index.py [ADR_DIR]
Exits 0 when clean, 1 when problems are found, 2 on usage errors.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ALLOWED_STATUSES = {"Accepted", "Superseded", "Proposed", "Deprecated"}
FILE_RE = re.compile(r"^ADR-(\d+)\.md$")
HEADING_RE = re.compile(r"^#\s+ADR-(\d+)\b")
STATUS_RE = re.compile(r"^\s*-\s+\*\*Status:\*\*\s*([A-Za-z]+)")
ADR_REF_RE = re.compile(r"\bADR-(\d+)\b")
LINK_RE = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
FENCED_RE = re.compile(r"```.*?```|~~~.*?~~~", re.DOTALL)


def strip_code_fences(text: str) -> str:
    """Remove fenced code blocks so example links do not count."""
    return FENCED_RE.sub("", text)


def check_adr_dir(adr_dir: Path) -> list[str]:
    """Return a sorted list of problems found in *adr_dir*."""
    problems: list[str] = []
    if not adr_dir.is_dir():
        return [f"{adr_dir}: directory not found"]

    files = sorted(p for p in adr_dir.iterdir() if p.is_file() and p.name.startswith("ADR-"))
    if not files:
        return [f"{adr_dir}: no ADR files found"]

    seen_numbers: dict[int, str] = {}

    for path in files:
        name = path.name
        match = FILE_RE.match(name)
        if not match:
            problems.append(f"{name}: file name must match ADR-<number>.md")
            continue

        file_number = int(match.group(1))
        if file_number in seen_numbers:
            problems.append(
                f"{name}: duplicate ADR number {file_number:03d} "
                f"(also in {seen_numbers[file_number]})"
            )
        else:
            seen_numbers[file_number] = name

        text = path.read_text(encoding="utf-8")
        lines = text.splitlines()

        heading = next((line for line in lines if line.strip()), "")
        heading_match = HEADING_RE.match(heading.strip())
        if not heading_match:
            problems.append(f"{name}: missing '# ADR-<number>' heading")
        elif int(heading_match.group(1)) != file_number:
            problems.append(
                f"{name}: heading number ADR-{heading_match.group(1)} "
                f"does not match file number {file_number:03d}"
            )

        status = None
        status_count = 0
        for line in lines:
            status_match = STATUS_RE.match(line)
            if status_match:
                status_count += 1
                status = status_match.group(1)
        if status_count == 0:
            problems.append(f"{name}: missing '- **Status:**' header")
        elif status_count > 1:
            problems.append(f"{name}: multiple Status headers")
        elif status not in ALLOWED_STATUSES:
            problems.append(
                f"{name}: invalid status '{status}' "
                f"(expected one of {', '.join(sorted(ALLOWED_STATUSES))})"
            )

        body = strip_code_fences(text)
        for link in LINK_RE.findall(body):
            target = link.strip()
            if target.startswith("<") and target.endswith(">"):
                target = target[1:-1]
            target = target.split("#", 1)[0]
            if not target or re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", target):
                continue
            resolved = (path.parent / target).resolve()
            if not resolved.exists():
                problems.append(f"{name}: broken relative link '{link}'")

        if status == "Superseded":
            refs = {int(n) for n in ADR_REF_RE.findall(body)}
            refs.discard(file_number)
            if not refs:
                problems.append(
                    f"{name}: Superseded ADR must reference the superseding ADR number"
                )

    return sorted(problems)


def main(argv: list[str]) -> int:
    if len(argv) > 2:
        print("usage: check-adr-index.py [ADR_DIR]", file=sys.stderr)
        return 2
    if len(argv) == 2:
        adr_dir = Path(argv[1])
    else:
        adr_dir = Path("docs/adr")

    problems = check_adr_dir(adr_dir)
    if problems:
        for problem in problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        return 1

    count = sum(
        1
        for p in sorted(adr_dir.iterdir())
        if p.is_file() and FILE_RE.match(p.name)
    )
    print(f"OK: {count} ADR file(s) checked in {adr_dir}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
