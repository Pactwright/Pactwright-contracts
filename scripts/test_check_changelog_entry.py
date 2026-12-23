#!/usr/bin/env python3
"""Unit tests for scripts/check-changelog-entry.py."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-changelog-entry.py"
SPEC = importlib.util.spec_from_file_location("check_changelog_entry", MODULE_PATH)
assert SPEC is not None and SPEC.loader is not None
check_changelog_entry = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check_changelog_entry)


class TestCheckChangelogEntry(unittest.TestCase):
    def test_repo_changelog_passes(self) -> None:
        repo_changelog = Path(__file__).resolve().parent.parent / "CHANGELOG.md"
        self.assertEqual(check_changelog_entry.check_changelog_file(repo_changelog), 0)

    def test_prerelease_and_build_metadata_pass(self) -> None:
        sample = """\
# Changelog

## [Unreleased]
- Pending item.

## [1.0.0+build.5] - 2026-12-01
- Stable release.

## [0.1.0-rc.1] - 2026-11-01
- Release candidate.
"""
        self.assertEqual(check_changelog_entry.validate_changelog_text(sample), [])

    def test_missing_unreleased_fails_closed(self) -> None:
        sample = """\
# Changelog

## [0.1.0] - 2026-11-01
- Initial release.
"""
        errors = check_changelog_entry.validate_changelog_text(sample)
        self.assertTrue(any("[Unreleased]" in err for err in errors))

    def test_duplicate_version_fails_closed(self) -> None:
        sample = """\
# Changelog

## [Unreleased]

## [0.1.0-rc.1] - 2026-11-01
- First.

## [0.1.0-rc.1] - 2026-10-28
- Duplicate.
"""
        errors = check_changelog_entry.validate_changelog_text(sample)
        self.assertTrue(any("duplicate version [0.1.0-rc.1]" in err for err in errors))

    def test_duplicate_unreleased_fails_closed(self) -> None:
        sample = """\
# Changelog

## [Unreleased]

## [Unreleased]
"""
        errors = check_changelog_entry.validate_changelog_text(sample)
        self.assertTrue(any("duplicate [Unreleased]" in err for err in errors))

    def test_missing_date_or_bad_semver_fails_closed(self) -> None:
        for heading in (
            "## [1.0.0]",
            "## [1.0] - 2026-11-01",
            "## [v1.0.0] - 2026-11-01",
            "## [Unreleased] - 2026-11-01",
        ):
            sample = f"# Changelog\n\n## [Unreleased]\n\n{heading}\n"
            if heading.startswith("## [Unreleased]"):
                sample = f"# Changelog\n\n{heading}\n"
            errors = check_changelog_entry.validate_changelog_text(sample)
            self.assertTrue(errors, f"expected failure for {heading!r}")

    def test_invalid_calendar_date_fails_closed(self) -> None:
        sample = """\
# Changelog

## [Unreleased]

## [1.0.0] - 2026-02-30
- Impossible date.
"""
        errors = check_changelog_entry.validate_changelog_text(sample)
        self.assertTrue(any("invalid calendar date" in err for err in errors))

    def test_missing_and_empty_file_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            self.assertEqual(
                check_changelog_entry.check_changelog_file(tmp / "MISSING.md"), 1
            )
            empty = tmp / "CHANGELOG.md"
            empty.write_text("   \n", encoding="utf-8")
            self.assertEqual(check_changelog_entry.check_changelog_file(empty), 1)


if __name__ == "__main__":
    unittest.main()
