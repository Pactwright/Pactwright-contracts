#!/usr/bin/env python3
"""Check the pact contract's numeric error codes against the ABI and the error reference.

ROADMAP XC-26 (issue #214).

`contracts/pact/src/errors.rs` is the source of truth for the codes a client sees as
`Error(Contract, #n)`. Those numbers are public ABI: `pactwright-kit`, the facilitator and
indexers switch on them, so a variant may be added with the next free number but an existing
number must never repeat, move or leave a gap. `docs/ERRORS.md` is the page integrators read;
it must list every variant with the same code and the same name.

The check is read-only and uses only the Python standard library:

    python3 scripts/check-error-codes.py [--errors PATH] [--docs PATH]

Exit codes: 0 every code is explicit, unique, sequential and documented; 1 a mismatch (or an
`errors.rs` that cannot be parsed); 2 a source file cannot be read.
"""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_ERRORS = ROOT / "contracts" / "pact" / "src" / "errors.rs"
DEFAULT_DOCS = ROOT / "docs" / "ERRORS.md"

ENUM_RE = re.compile(r"pub\s+enum\s+Error\s*\{")
VARIANT_RE = re.compile(r"^([A-Za-z_][A-Za-z0-9_]*)\s*(?:=\s*(.+))?$")
DOC_ROW_RE = re.compile(r"^\|\s*(\d+)\s*\|\s*`([A-Za-z_][A-Za-z0-9_]*)`\s*\|")


class CheckError(Exception):
    """The source cannot be parsed as the file it is supposed to be."""


def _strip_comments(source):
    """Drop `//` line comments and `/* ... */` blocks so prose never looks like a variant."""
    source = re.sub(r"/\*.*?\*/", "", source, flags=re.DOTALL)
    return "\n".join(line.split("//", 1)[0] for line in source.splitlines())


def _enum_body(source):
    stripped = _strip_comments(source)
    match = ENUM_RE.search(stripped)
    if not match:
        raise CheckError("no `pub enum Error { ... }` found")
    start = stripped.find("{", match.start())
    depth = 0
    for index in range(start, len(stripped)):
        char = stripped[index]
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return stripped[start + 1:index]
    raise CheckError("`pub enum Error { ... }` is not closed")


def parse_error_variants(source):
    """Return `[(name, code), ...]` in declaration order.

    Every variant must carry an explicit decimal discriminant (`Name = N`); a bare `Name`
    would silently take the previous code + 1 and could collide with a reserved number.
    """
    variants = []
    for entry in _enum_body(source).split(","):
        entry = re.sub(r"#\[[^\]]*\]", "", entry).strip()
        if not entry:
            continue
        match = VARIANT_RE.match(entry)
        if not match:
            raise CheckError("cannot parse variant entry: %r" % entry)
        name, literal = match.group(1), match.group(2)
        if literal is None:
            raise CheckError("variant %s has no explicit `= N` discriminant" % name)
        digits = literal.strip().replace("_", "")
        if not digits.isdigit():
            raise CheckError("variant %s has a non-decimal discriminant: %r" % (name, literal.strip()))
        variants.append((name, int(digits)))
    if not variants:
        raise CheckError("enum Error has no variants")
    return variants


def check_codes(variants):
    """Problems with the codes themselves: duplicates, gaps, out-of-order declarations."""
    problems = []
    seen = {}
    for name, code in variants:
        seen.setdefault(code, []).append(name)
        if seen[code][0] != name:
            problems.append(
                "duplicate numeric code %d: %s and %s"
                % (code, seen[code][0], name)
            )
    names = {}
    for name, _ in variants:
        names[name] = names.get(name, 0) + 1
        if names[name] == 2:
            problems.append("duplicate variant name %s" % name)
    codes = [code for _, code in variants]
    unique = sorted(set(codes))
    if len(unique) == len(codes):
        # With a duplicate code already reported above, a contiguous 1..n check would only
        # repeat it.
        expected = list(range(1, len(codes) + 1))
        if unique != expected:
            missing = sorted(set(range(1, max(codes) + 1)) - set(codes))
            problems.append("gap in numeric codes, missing: %s" % ", ".join(map(str, missing)))
    order = [code for _, code in variants]
    if order != sorted(order):
        problems.append("variants are not declared in ascending code order")
    return problems


def parse_doc_rows(text):
    """Return `[(code, name), ...]` from the `| Code | Name | ...` table in docs/ERRORS.md."""
    rows = []
    for line in text.splitlines():
        match = DOC_ROW_RE.match(line.strip())
        if match:
            rows.append((int(match.group(1)), match.group(2)))
    if not rows:
        raise CheckError("no `| Code | `Name` | ...` rows found")
    return rows


def check_docs(variants, rows):
    """Every variant documented under its own code and name, and nothing documented twice."""
    problems = []
    by_code = {}
    for code, name in rows:
        if code in by_code:
            problems.append("docs/ERRORS.md lists code %d more than once" % code)
        by_code.setdefault(code, name)
    source = {code: name for name, code in variants}
    for name, code in variants:
        if code not in by_code:
            problems.append("docs/ERRORS.md has no row for code %d (`%s`)" % (code, name))
        elif by_code[code] != name:
            problems.append(
                "docs/ERRORS.md names code %d `%s`, errors.rs says `%s`"
                % (code, by_code[code], name)
            )
    for code, name in sorted(by_code.items()):
        if code not in source:
            problems.append(
                "docs/ERRORS.md documents code %d (`%s`) which is not a variant in errors.rs"
                % (code, name)
            )
    return problems


def read_source(path, label):
    try:
        return Path(path).read_text(encoding="utf-8")
    except OSError as exc:
        print("error: cannot read %s: %s" % (label, exc), file=sys.stderr)
        return None


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Check errors.rs codes are explicit, unique, sequential and documented in docs/ERRORS.md."
    )
    parser.add_argument("--errors", default=str(DEFAULT_ERRORS), help="path to errors.rs")
    parser.add_argument("--docs", default=str(DEFAULT_DOCS), help="path to the error reference")
    args = parser.parse_args(argv)

    errors_text = read_source(args.errors, "errors.rs")
    docs_text = read_source(args.docs, "docs/ERRORS.md")
    if errors_text is None or docs_text is None:
        return 2

    try:
        variants = parse_error_variants(errors_text)
    except CheckError as exc:
        print("FAIL: errors.rs: %s" % exc)
        return 1
    try:
        rows = parse_doc_rows(docs_text)
    except CheckError as exc:
        print("FAIL: docs/ERRORS.md: %s" % exc)
        return 1

    problems = check_codes(variants) + check_docs(variants, rows)
    if problems:
        for problem in problems:
            print("FAIL: %s" % problem)
        return 1
    print(
        "errors.rs: %d variants, codes 1..%d explicit, unique and sequential"
        % (len(variants), len(variants))
    )
    print("docs/ERRORS.md: %d rows match every variant by code and name" % len(rows))
    print("OK: error codes are unique, sequential and documented")
    return 0


if __name__ == "__main__":
    sys.exit(main())
