#!/usr/bin/env python3
"""Export the pact contract ABI as a deterministic Markdown table.

ROADMAP XC-38 (issue #213). Scans `#[contractimpl]` blocks in
`contracts/pact/src/lib.rs` and prints one row per `pub fn` entrypoint:
entrypoint name, arguments, and return type.

Use `--check <file>` to fail when the committed table drifts from the source.
Python 3 standard library only; lib.rs is only read, never written.
"""

from __future__ import annotations

import argparse
import difflib
import re
import sys
from pathlib import Path

DEFAULT_INPUT = Path("contracts/pact/src/lib.rs")


class ParseError(ValueError):
    """Raised when lib.rs cannot be parsed as a contract ABI."""


def strip_rust_comments(source: str) -> str:
    """Remove // and /* */ comments while keeping string/char literals intact."""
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
        elif ch == "'":
            # A char literal is 'x' or '\x'; a lifetime like 'a is not a literal.
            end = i + 1
            if end < n and source[end] == "\\":
                end += 2
            else:
                end += 1
            if end < n and source[end] == "'":
                out.append(source[i : end + 1])
                i = end + 1
            else:
                out.append(ch)
                i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def find_matching(text: str, start: int, opening: str, closing: str) -> int:
    """Return the index of the closing delimiter matching text[start]."""
    if start >= len(text) or text[start] != opening:
        raise ParseError(f"expected {opening!r} at offset {start}")
    depth = 0
    for i in range(start, len(text)):
        if text[i] == opening:
            depth += 1
        elif text[i] == closing:
            depth -= 1
            if depth == 0:
                return i
    raise ParseError(f"unbalanced {opening!r}{closing!r} starting at offset {start}")


def split_top_level(text: str, separator: str = ",") -> list[str]:
    """Split on a separator outside <>, (), [] and {} nesting."""
    parts: list[str] = []
    current: list[str] = []
    angle = paren = bracket = brace = 0
    for ch in text:
        if ch == "<":
            angle += 1
        elif ch == ">":
            angle = max(0, angle - 1)
        elif ch == "(":
            paren += 1
        elif ch == ")":
            paren = max(0, paren - 1)
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket = max(0, bracket - 1)
        elif ch == "{":
            brace += 1
        elif ch == "}":
            brace = max(0, brace - 1)
        if ch == separator and angle == 0 and paren == 0 and bracket == 0 and brace == 0:
            parts.append("".join(current))
            current = []
        else:
            current.append(ch)
    parts.append("".join(current))
    return parts


def normalize_type(text: str) -> str:
    """Collapse whitespace so signatures format deterministically."""
    return re.sub(r"\s+", " ", text).strip()


def parse_impl_blocks(source: str) -> list[str]:
    """Return the body text of every #[contractimpl] impl block."""
    blocks: list[str] = []
    attr_re = re.compile(r"#\s*\[\s*contractimpl\b[^\]]*\]")
    for match in attr_re.finditer(source):
        impl_match = re.search(r"\bimpl\b", source[match.end() :])
        if not impl_match:
            raise ParseError("found #[contractimpl] without an impl block")
        impl_start = match.end() + impl_match.start()
        brace = source.find("{", impl_start)
        if brace == -1:
            raise ParseError("found #[contractimpl] impl without a body")
        end = find_matching(source, brace, "{", "}")
        blocks.append(source[brace + 1 : end])
    return blocks


def parse_signature(block: str, fn_match: re.Match[str]) -> dict[str, str]:
    """Parse one `pub fn name(args) -> ret` signature."""
    name = fn_match.group(1)
    open_paren = block.find("(", fn_match.end() - 1)
    if open_paren == -1:
        raise ParseError(f"function {name}: missing argument list")
    close_paren = find_matching(block, open_paren, "(", ")")
    args_text = block[open_paren + 1 : close_paren]

    tail_start = close_paren + 1
    brace = block.find("{", tail_start)
    if brace == -1:
        raise ParseError(f"function {name}: missing body")
    tail = block[tail_start:brace]
    # Drop a trailing where clause before looking for the return type.
    where_match = re.search(r"\bwhere\b", tail)
    if where_match:
        tail = tail[: where_match.start()]

    arguments: list[str] = []
    for raw_arg in split_top_level(args_text):
        arg = normalize_type(raw_arg)
        if not arg:
            continue
        if ":" not in arg:
            raise ParseError(f"function {name}: argument {arg!r} has no ':' type")
        arguments.append(arg)

    return_type = "()"
    if "->" in tail:
        ret = normalize_type(tail.split("->", 1)[1])
        if not ret:
            raise ParseError(f"function {name}: '->' with no return type")
        return_type = ret

    return {"name": name, "arguments": arguments, "return_type": return_type}


def extract_entrypoints(source: str) -> list[dict[str, object]]:
    """Return entrypoints from every #[contractimpl] block in source order."""
    cleaned = strip_rust_comments(source)
    blocks = parse_impl_blocks(cleaned)
    if not blocks:
        raise ParseError("no #[contractimpl] block found")

    entrypoints: list[dict[str, object]] = []
    fn_re = re.compile(r"\bpub\s+fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(")
    for block in blocks:
        for fn_match in fn_re.finditer(block):
            open_paren = block.find("(", fn_match.end() - 1)
            close_paren = find_matching(block, open_paren, "(", ")")
            # Rebuild the match window so parse_signature sees the whole block.
            entrypoints.append(parse_signature(block, fn_match))
    if not entrypoints:
        raise ParseError("no public entrypoints found in #[contractimpl]")
    return entrypoints


def render_markdown(entrypoints: list[dict[str, object]]) -> str:
    """Render the deterministic Markdown table."""
    lines = [
        "| Entrypoint | Arguments | Return type |",
        "|---|---|---|",
    ]
    for ep in entrypoints:
        args = ", ".join(f"`{arg}`" for arg in ep["arguments"]) or "-"
        lines.append(f"| `{ep['name']}` | {args} | `{ep['return_type']}` |")
    return "\n".join(lines) + "\n"


def generate(input_path: Path) -> str:
    try:
        source = input_path.read_text(encoding="utf-8")
    except OSError as exc:
        raise ParseError(f"cannot read {input_path}: {exc}") from exc
    return render_markdown(extract_entrypoints(source))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Export the pact contract ABI as a Markdown table."
    )
    parser.add_argument(
        "--input",
        default=DEFAULT_INPUT,
        type=Path,
        help="Rust source with #[contractimpl] (default: contracts/pact/src/lib.rs)",
    )
    parser.add_argument(
        "--check",
        type=Path,
        metavar="FILE",
        help="compare the generated table with FILE; exit 1 on drift",
    )
    args = parser.parse_args(argv)

    try:
        rendered = generate(args.input)
    except ParseError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    if args.check is not None:
        try:
            expected = args.check.read_text(encoding="utf-8")
        except OSError as exc:
            print(f"error: cannot read {args.check}: {exc}", file=sys.stderr)
            return 1
        if rendered == expected:
            print(f"export-abi-summary.py: OK ({args.check} matches {args.input})")
            return 0
        diff = difflib.unified_diff(
            expected.splitlines(keepends=True),
            rendered.splitlines(keepends=True),
            fromfile=str(args.check),
            tofile=f"generated from {args.input}",
        )
        sys.stderr.writelines(diff)
        print(
            f"error: {args.check} is out of date; regenerate with "
            f"scripts/export-abi-summary.py --input {args.input}",
            file=sys.stderr,
        )
        return 1

    sys.stdout.write(rendered)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
