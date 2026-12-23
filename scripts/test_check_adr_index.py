#!/usr/bin/env python3
"""Unit tests for scripts/check-adr-index.py (issue #215)."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check-adr-index.py"

spec = importlib.util.spec_from_file_location("check_adr_index", SCRIPT)
module = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(module)


def valid_adr(number: int, status: str = "Accepted") -> str:
    return (
        f"# ADR-{number:03d}: Example decision\n\n"
        f"- **Status:** {status} (2026-12-21)\n"
        "- **Governs:** [ARCHITECTURE.md](../ARCHITECTURE.md)\n\n"
        "## Context\nText.\n"
    )


class CheckAdrIndexTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.repo_docs = Path(self.tmp.name) / "docs"
        self.repo_docs.mkdir()
        (self.repo_docs / "ARCHITECTURE.md").write_text("# Arch\n", encoding="utf-8")
        self.dir = self.repo_docs / "adr"
        self.dir.mkdir()

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write(self, name: str, content: str) -> None:
        (self.dir / name).write_text(content, encoding="utf-8")

    def test_valid_set_passes(self) -> None:
        self.write("ADR-001.md", valid_adr(1))
        self.write("ADR-002.md", valid_adr(2, "Superseded").replace(
            "## Context", "## Context\nSuperseded by [ADR-001](ADR-001.md).\n"
        ))
        self.assertEqual(module.check_adr_dir(self.dir), [])

    def test_missing_status_fails(self) -> None:
        self.write("ADR-001.md", "# ADR-001: No status\n")
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("missing" in p and "Status" in p for p in problems))

    def test_invalid_status_fails(self) -> None:
        self.write("ADR-001.md", valid_adr(1, "Draft"))
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("invalid status" in p for p in problems))

    def test_duplicate_number_fails(self) -> None:
        self.write("ADR-001.md", valid_adr(1))
        self.write("ADR-001-dup.md", valid_adr(1))
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("file name" in p for p in problems))

    def test_duplicate_number_via_two_file_names_fails(self) -> None:
        self.write("ADR-01.md", valid_adr(1))
        self.write("ADR-001.md", valid_adr(1))
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("duplicate ADR number" in p for p in problems))

    def test_heading_number_mismatch_fails(self) -> None:
        self.write("ADR-003.md", valid_adr(4))
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("does not match file number" in p for p in problems))

    def test_broken_relative_link_fails(self) -> None:
        self.write(
            "ADR-001.md",
            valid_adr(1).replace("../ARCHITECTURE.md", "../MISSING.md"),
        )
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("broken relative link" in p for p in problems))

    def test_superseded_without_reference_fails(self) -> None:
        self.write("ADR-001.md", valid_adr(1, "Superseded"))
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("Superseded ADR must reference" in p for p in problems))

    def test_superseded_referencing_itself_only_fails(self) -> None:
        self.write(
            "ADR-001.md",
            valid_adr(1, "Superseded") + "\nThis ADR-001 is old.\n",
        )
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("Superseded ADR must reference" in p for p in problems))

    def test_superseded_referencing_other_adr_passes(self) -> None:
        self.write("ADR-001.md", valid_adr(1, "Superseded") + "\nSuperseded by ADR-002.\n")
        self.write("ADR-002.md", valid_adr(2))
        self.assertEqual(module.check_adr_dir(self.dir), [])

    def test_missing_directory_fails(self) -> None:
        problems = module.check_adr_dir(self.dir / "nope")
        self.assertTrue(any("directory not found" in p for p in problems))

    def test_empty_directory_fails(self) -> None:
        problems = module.check_adr_dir(self.dir)
        self.assertTrue(any("no ADR files" in p for p in problems))

    def test_code_fence_links_are_ignored(self) -> None:
        self.write(
            "ADR-001.md",
            valid_adr(1) + "\n```md\n[x](../MISSING.md)\n```\n",
        )
        self.assertEqual(module.check_adr_dir(self.dir), [])

    def test_cli_exit_codes(self) -> None:
        self.write("ADR-001.md", valid_adr(1))
        self.assertEqual(module.main(["check-adr-index.py", str(self.dir)]), 0)
        self.write("ADR-002.md", valid_adr(2, "Draft"))
        self.assertEqual(module.main(["check-adr-index.py", str(self.dir)]), 1)
        self.assertEqual(module.main(["a", "b", "c"]), 2)

    def test_real_docs_adr_directory_passes(self) -> None:
        self.assertEqual(module.check_adr_dir(ROOT / "docs" / "adr"), [])


if __name__ == "__main__":
    unittest.main()
