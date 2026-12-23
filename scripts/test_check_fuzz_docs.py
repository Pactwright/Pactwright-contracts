"""Failure-mode tests for scripts/check_fuzz_docs.sh (issue #207)."""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check_fuzz_docs.sh"


class CheckFuzzDocsTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def run_cli(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            ["bash", str(SCRIPT), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def write_fixture(self, readme_text: str, source_text: str) -> tuple[Path, Path]:
        readme = self.dir / "README.md"
        readme.write_text(readme_text, encoding="utf-8")
        tests = self.dir / "test"
        tests.mkdir(exist_ok=True)
        (tests / "fuzz.rs").write_text(source_text, encoding="utf-8")
        return readme, tests

    def test_repository_docs_match_sources(self):
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_documented_targets_exist(self):
        readme, tests = self.write_fixture(
            "| `fuzz_alpha` | A |\n",
            "#[test]\nfn fuzz_alpha() {}\n",
        )
        result = self.run_cli(str(readme), str(tests))
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_renamed_or_deleted_target_fails(self):
        readme, tests = self.write_fixture(
            "| `fuzz_alpha` | A |\n",
            "#[test]\nfn fuzz_beta() {}\n",
        )
        result = self.run_cli(str(readme), str(tests))
        self.assertEqual(result.returncode, 1)
        self.assertIn("fuzz_alpha", result.stderr)

    def test_missing_readme_or_tests_dir_fails(self):
        readme, tests = self.write_fixture("`fuzz_alpha`\n", "fn fuzz_alpha() {}\n")
        missing_readme = self.run_cli(str(self.dir / "missing.md"), str(tests))
        self.assertEqual(missing_readme.returncode, 1)
        missing_tests = self.run_cli(str(readme), str(self.dir / "missing"))
        self.assertEqual(missing_tests.returncode, 1)

    def test_no_targets_in_readme_fails_closed(self):
        readme, tests = self.write_fixture("No targets documented.\n", "fn fuzz_alpha() {}\n")
        result = self.run_cli(str(readme), str(tests))
        self.assertEqual(result.returncode, 1)


if __name__ == "__main__":
    unittest.main()
