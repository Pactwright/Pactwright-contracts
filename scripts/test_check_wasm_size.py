"""Failure-mode tests for scripts/check-wasm-size.sh (issue #210)."""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check-wasm-size.sh"


class CheckWasmSizeTests(unittest.TestCase):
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

    def wasm(self, payload: bytes) -> Path:
        path = self.dir / "pact.wasm"
        path.write_bytes(payload)
        return path

    def test_valid_wasm_passes_and_reports_headroom(self):
        path = self.wasm(b"\x00asm" + b"\x01" * 10)
        result = self.run_cli("--wasm", str(path), "--max-bytes", "100")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Size: 14 bytes", result.stdout)
        self.assertIn("Ceiling: 100 bytes", result.stdout)
        self.assertIn("Headroom: 86 bytes (86.0%)", result.stdout)

    def test_missing_wasm_fails_with_build_hint(self):
        result = self.run_cli("--wasm", str(self.dir / "missing.wasm"))
        self.assertEqual(result.returncode, 1)
        self.assertIn("scripts/build.sh", result.stderr)

    def test_bad_magic_header_fails(self):
        path = self.wasm(b"not wasm")
        result = self.run_cli("--wasm", str(path))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("magic", result.stderr)

    def test_oversize_wasm_fails(self):
        path = self.wasm(b"\x00asm" + b"\x00" * 20)
        result = self.run_cli("--wasm", str(path), "--max-bytes", "10")
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAIL", result.stderr)
        self.assertIn("exceeds", result.stderr)

    def test_exact_ceiling_passes(self):
        path = self.wasm(b"\x00asm" + b"\x00" * 6)
        result = self.run_cli("--wasm", str(path), "--max-bytes", "10")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Headroom: 0 bytes (0.0%)", result.stdout)

    def test_invalid_max_bytes_fails_closed(self):
        path = self.wasm(b"\x00asm")
        for bad in ("0", "-1", "abc", "10.5", "010"):
            with self.subTest(bad=bad):
                result = self.run_cli("--wasm", str(path), "--max-bytes", bad)
                self.assertNotEqual(result.returncode, 0)

    def test_unknown_or_missing_option_fails_closed(self):
        result = self.run_cli("--nope")
        self.assertNotEqual(result.returncode, 0)
        result = self.run_cli("--wasm")
        self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
