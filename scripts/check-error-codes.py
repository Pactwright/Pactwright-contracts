#!/usr/bin/env python3
"""Check Soroban contract error codes in contracts/pact/src/errors.rs.

ROADMAP XC-39 (issue #214). The numeric codes of `#[contracterror]` are public ABI:
clients see `Error(Contract, #n)`. This script verifies that:

  * the enum is declared with `#[repr(u32)]`,
  * every variant has an explicit numeric discriminant (`= N`),
  * no variant name or numeric code is duplicated,
  * codes are sequential from 1 in declaration order (1..N),
  * every variant and code is documented in docs/ERRORS.md (unless --no-docs).

Read-only on errors.rs; Python 3 standard library only.
"""

from __future__ import annotations

import argparse
import re
import sys
from pathlib import Path

DEFAULT_ERRORS = Path("contracts/pact/src/errors.rs")
DEFAULT_DOCS = Path("docs/ERRORS.md")
U32_MAX = 2**32 - 1


class CheckError(ValueError):
    """Raised when the source cannot be parsed at all."""


def strip_rust_comments(source: str) -> str:
    """Remove // and /* */ comments while keeping string literals intact."""
    out: list[str] = []
    i = 0
    n = len(source)
    while i < n:
        ch = source[i]
        nxt = source[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            i += 2
            while i < n and source[i] != "\n":
                i += 1
        elif ch == "/" and nxt == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if source[i] == "/" and i + 1 < n and source[i + 1] == "*":
                    depth += 1
                    i += 2
                elif source[i] == "*" and i + 1 < n and source[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    if source[i] == "\n":
                        out.append("\n")
                    i += 1
        elif ch == '"':
            out.append(ch)
            i += 1
            while i < n:
                out.append(source[i])
                if source[i] == "\\" and i + 1 < n:
                    i += 1
                    out.append(source[i])
                elif source[i] == '"':
                    i += 1
                    break
                i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def find_matching_brace(text: str, start: int) -> int:
    depth = 0
    for i in range(start, len(text)):
        if text[i] == "{":
            depth += 1
        elif text[i] == "}":
            depth -= 1
            if depth == 0:
                return i
    raise CheckError("unbalanced enum braces")


def extract_enum_body(source: str) -> str:
    """Return the body of `pub enum Error`, without comments or attributes."""
    cleaned = strip_rust_comments(source)
    match = re.search(r"\bpub\s+enum\s+Error\b", cleaned)
    if not match:
        raise CheckError("no `pub enum Error` found")
    brace = cleaned.find("{", match.end())
    if brace == -1:
        raise CheckError("`pub enum Error` has no body")
    end = find_matching_brace(cleaned, brace)
    body = cleaned[brace + 1 : end]
    body = re.sub(r"#\s*\[[^\]]*\]", " ", body)
    return body


def parse_variants(source: str) -> tuple[list[tuple[str, int | None]], list[str]]:
    """Parse enum variants; return variants and syntax errors."""
    body = extract_enum_body(source)
    variants: list[tuple[str, int | None]] = []
    errors: list[str] = []
    for raw in body.split(","):
        text = re.sub(r"\s+", " ", raw).strip()
        if not text:
            continue
        m = re.fullmatch(
            r"([A-Za-z_][A-Za-z0-9_]*)(?:\s*=\s*(-?[0-9]+|0[xX][0-9a-fA-F]+))?", text
        )
        if not m:
            errors.append(f"cannot parse enum variant {text!r}")
            continue
        name = m.group(1)
        raw_code = m.group(2)
        if raw_code is None:
            variants.append((name, None))
        else:
            try:
                code = int(raw_code, 0)
            except ValueError:
                errors.append(f"{name}: invalid discriminant {raw_code!r}")
                continue
            variants.append((name, code))
    if not variants and not errors:
        errors.append("enum Error has no variants")
    return variants, errors


def validate_error_codes(source: str) -> list[str]:
    """Return all errors that break the error-code ABI."""
    errors: list[str] = []
    try:
        body = extract_enum_body(source)
    except CheckError as exc:
        return [str(exc)]
    del body

    if not re.search(
        r"#\s*\[\s*repr\s*\(\s*u32\s*\)\s*\]", strip_rust_comments(source)
    ):
        errors.append("Error enum is not marked #[repr(u32)]")

    try:
        variants, parse_errors = parse_variants(source)
    except CheckError as exc:
        return [str(exc)]
    errors.extend(parse_errors)

    seen_names: set[str] = set()
    seen_codes: dict[int, str] = {}
    codes: list[int] = []
    for name, code in variants:
        if name in seen_names:
            errors.append(f"duplicate variant name {name}")
        seen_names.add(name)
        if code is None:
            errors.append(f"{name}: missing explicit discriminant (= N)")
            continue
        if code < 1 or code > U32_MAX:
            errors.append(f"{name}: code {code} is outside u32 1..={U32_MAX}")
        if code in seen_codes:
            errors.append(
                f"duplicate numeric code {code}: {seen_codes[code]} and {name}"
            )
        else:
            seen_codes[code] = name
        codes.append(code)

    # Sequential means 1, 2, 3, ... in declaration order, with no gaps.
    explicit_codes = [
        code for _, code in variants if code is not None
    ]
    if explicit_codes and explicit_codes != list(range(1, len(explicit_codes) + 1)):
        errors.append(
            "codes are not sequential from 1 in declaration order: "
            f"got {explicit_codes}, expected {list(range(1, len(explicit_codes) + 1))}"
        )
    return errors


def check_docs(variants: list[tuple[str, int | None]], docs_text: str) -> list[str]:
    """Check that docs/ERRORS.md documents every variant and code exactly."""
    documented: list[tuple[int, str]] = []
    for line in docs_text.splitlines():
        m = re.match(r"^\|\s*(\d+)\s*\|\s*`([^`]+)`\s*\|", line.strip())
        if m:
            documented.append((int(m.group(1)), m.group(2)))
    expected = [(code, name) for name, code in variants if code is not None]
    errors: list[str] = []
    if not documented:
        return ["docs/ERRORS.md has no documented error table rows"]
    if documented != expected:
        doc_map = {code: name for code, name in documented}
        exp_map = {code: name for code, name in expected}
        for code, name in expected:
            if code not in doc_map:
                errors.append(f"docs/ERRORS.md is missing code {code} ({name})")
            elif doc_map[code] != name:
                errors.append(
                    f"docs/ERRORS.md code {code} is `{doc_map[code]}`, expected `{name}`"
                )
        for code, name in documented:
            if code not in exp_map:
                errors.append(
                    f"docs/ERRORS.md documents code {code} (`{name}`), not in errors.rs"
                )
        if not errors and documented != expected:
            errors.append("docs/ERRORS.md error table order differs from errors.rs")
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Check Soroban contract error codes in errors.rs."
    )
    parser.add_argument(
        "--errors",
        default=DEFAULT_ERRORS,
        type=Path,
        help="errors.rs path (default: contracts/pact/src/errors.rs)",
    )
    parser.add_argument(
        "--docs",
        default=DEFAULT_DOCS,
        type=Path,
        help="error reference Markdown path (default: docs/ERRORS.md)",
    )
    parser.add_argument(
        "--no-docs",
        action="store_true",
        help="skip the docs/ERRORS.md comparison",
    )
    args = parser.parse_args(argv)

    try:
        source = args.errors.read_text(encoding="utf-8")
    except OSError as exc:
        print(f"error: cannot read {args.errors}: {exc}", file=sys.stderr)
        return 1

    errors = validate_error_codes(source)
    variants: list[tuple[str, int | None]] = []
    if not errors:
        try:
            variants, _ = parse_variants(source)
        except CheckError as exc:
            errors.append(str(exc))

    if not args.no_docs and not errors:
        try:
            docs_text = args.docs.read_text(encoding="utf-8")
        except OSError as exc:
            errors.append(f"cannot read {args.docs}: {exc}")
        else:
            errors.extend(check_docs(variants, docs_text))

    if errors:
        for error in errors:
            print(f"error: {error}", file=sys.stderr)
        print(
            f"check-error-codes.py: FAILED with {len(errors)} error(s)",
            file=sys.stderr,
        )
        return 1

    count = len(variants)
    print(
        f"check-error-codes.py: OK ({count} error codes 1..{count} are sequential, "
        f"unique and documented)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
