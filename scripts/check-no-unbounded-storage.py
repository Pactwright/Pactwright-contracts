#!/usr/bin/env python3
"""Static guard for Soroban instance storage and panic rules (issue #218).

Scans non-test contract sources (contracts/pact/src/**, excluding test/
directories) for:
- writes to instance storage: `.instance().set(key, value)` where the key is
  not the allowlisted singleton key `DataKey::Config`
- `panic!(`, `.unwrap()` and `.expect(` in non-test source; the contract must
  panic only with `panic_with_error!`

Comments, string literals and `#[cfg(test)]` items are ignored.

Usage: python3 scripts/check-no-unbounded-storage.py [PATH]
Exits 0 when clean, 1 when problems are found, 2 on usage errors.
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ALLOWED_INSTANCE_KEYS = {"DataKey::Config"}
DEFAULT_TARGET = Path("contracts/pact/src")

INSTANCE_SET_RE = re.compile(
    r"\.\s*instance\s*\(\s*\)\s*\.\s*set\s*\(", re.MULTILINE
)
CFG_TEST_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
PANIC_RE = re.compile(r"\bpanic\s*!")
UNWRAP_RE = re.compile(r"\.\s*unwrap\s*\(\s*\)")
EXPECT_RE = re.compile(r"\.\s*expect\s*\(")


def _strip_strings_and_comments(text: str) -> str:
    """Replace comments and string/char literals with spaces, keeping newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        ch = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if ch == "/" and nxt == "/":
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif ch == "/" and nxt == "*":
            depth = 1
            out.append("  ")
            i += 2
            while i < n and depth > 0:
                if text.startswith("/*", i):
                    depth += 1
                    out.append("  ")
                    i += 2
                elif text.startswith("*/", i):
                    depth -= 1
                    out.append("  ")
                    i += 2
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
        elif ch == '"':
            out.append(" ")
            i += 1
            while i < n:
                if text[i] == "\\" and i + 1 < n:
                    out.append("  ")
                    i += 2
                elif text[i] == '"':
                    out.append(" ")
                    i += 1
                    break
                else:
                    out.append("\n" if text[i] == "\n" else " ")
                    i += 1
        elif ch == "r" and (nxt == '"' or nxt == "#"):
            # Raw string literal r"..." / r#"..."#.
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                end_marker = '"' + "#" * hashes
                end = text.find(end_marker, j + 1)
                stop = n if end == -1 else end + len(end_marker)
                out.append(
                    "".join("\n" if c == "\n" else " " for c in text[i:stop])
                )
                i = stop
            else:
                out.append(ch)
                i += 1
        elif ch == "'":
            # Char literal only; lifetimes such as 'a stay untouched.
            m = re.match(r"'(?:\\.|[^'\\])'", text[i:])
            if m:
                out.append(" " * len(m.group(0)))
                i += len(m.group(0))
            else:
                out.append(ch)
                i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def _strip_cfg_test_items(code: str) -> str:
    """Blank out items guarded by #[cfg(test)], preserving line numbers."""
    chars = list(code)
    pos = 0
    while True:
        m = CFG_TEST_RE.search(code, pos)
        if not m:
            break
        start = m.start()
        i = m.end()
        # Find the end of the guarded item: ';' or a balanced '{ ... }' block.
        end = len(code)
        while i < len(code):
            if code[i] == ";":
                end = i + 1
                break
            if code[i] == "{":
                depth = 1
                i += 1
                while i < len(code) and depth > 0:
                    if code[i] == "{":
                        depth += 1
                    elif code[i] == "}":
                        depth -= 1
                    i += 1
                end = i
                break
            i += 1
        for j in range(start, end):
            if chars[j] != "\n":
                chars[j] = " "
        pos = end
    return "".join(chars)


def prepare_source(text: str) -> str:
    """Return source with comments, literals and cfg(test) items blanked."""
    return _strip_cfg_test_items(_strip_strings_and_comments(text))


def _line_of(text: str, index: int) -> int:
    return text.count("\n", 0, index) + 1


def _first_arg(code: str, open_paren_index: int) -> str:
    """Return the text of the first argument for a call whose '(' is at index."""
    i = open_paren_index + 1
    depth = 0
    start = i
    while i < len(code):
        ch = code[i]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                return code[start:i]
            depth -= 1
        elif ch == "," and depth == 0:
            return code[start:i]
        i += 1
    return code[start:]


def check_source(text: str, name: str) -> list[str]:
    """Return problems found in one Rust source file."""
    code = prepare_source(text)
    problems: list[str] = []

    for match in INSTANCE_SET_RE.finditer(code):
        arg = re.sub(r"\s+", "", _first_arg(code, match.end() - 1))
        key = arg.lstrip("&")
        if key not in ALLOWED_INSTANCE_KEYS:
            problems.append(
                f"{name}:{_line_of(code, match.start())}: "
                f"instance storage write uses non-allowlisted key '{arg}'"
            )

    for match in PANIC_RE.finditer(code):
        problems.append(
            f"{name}:{_line_of(code, match.start())}: "
            "panic! is forbidden; use panic_with_error!"
        )
    for match in UNWRAP_RE.finditer(code):
        problems.append(
            f"{name}:{_line_of(code, match.start())}: "
            "unwrap() is forbidden in non-test contract source"
        )
    for match in EXPECT_RE.finditer(code):
        problems.append(
            f"{name}:{_line_of(code, match.start())}: "
            "expect( is forbidden in non-test contract source"
        )

    return problems


def collect_rust_files(target: Path) -> list[Path]:
    if target.is_file():
        return [target]
    files = [
        p
        for p in sorted(target.rglob("*.rs"))
        if "test" not in p.relative_to(target).parts
    ]
    return files


def check_path(target: Path) -> tuple[int, list[str]]:
    if not target.exists():
        return 0, [f"{target}: path not found"]
    files = collect_rust_files(target)
    if not files:
        return 0, [f"{target}: no Rust source files found"]
    problems: list[str] = []
    for path in files:
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeDecodeError) as exc:
            problems.append(f"{path}: cannot read: {exc}")
            continue
        try:
            display = str(path.relative_to(Path.cwd()))
        except ValueError:
            display = str(path)
        problems.extend(check_source(text, display))
    return len(files), problems


def main(argv: list[str]) -> int:
    if len(argv) > 2:
        print("usage: check-no-unbounded-storage.py [PATH]", file=sys.stderr)
        return 2
    target = Path(argv[1]) if len(argv) == 2 else DEFAULT_TARGET
    if not target.exists():
        print(f"ERROR: {target}: path not found", file=sys.stderr)
        return 1
    count, problems = check_path(target)
    if problems:
        for problem in problems:
            print(f"ERROR: {problem}", file=sys.stderr)
        return 1
    print(f"OK: {count} contract source file(s) checked in {target}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
