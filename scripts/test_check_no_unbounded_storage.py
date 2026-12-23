#!/usr/bin/env python3
"""Unit tests for scripts/check-no-unbounded-storage.py (issue #218)."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check-no-unbounded-storage.py"

spec = importlib.util.spec_from_file_location("check_no_unbounded_storage", SCRIPT)
module = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(module)


class CheckNoUnboundedStorageTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_config_write_is_allowed(self) -> None:
        src = "pub fn f(env: &Env, config: &Config) {\n    env.storage().instance().set(&DataKey::Config, config);\n}\n"
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_multiline_config_write_is_allowed(self) -> None:
        src = (
            "env.storage()\n    .instance()\n    .set(\n        &DataKey::Config,\n        config,\n    );\n"
        )
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_pact_instance_write_is_flagged(self) -> None:
        src = "env.storage().instance().set(&DataKey::Pact(id), pact);\n"
        problems = module.check_source(src, "x.rs")
        self.assertTrue(any("non-allowlisted key" in p for p in problems))

    def test_dynamic_instance_write_is_flagged(self) -> None:
        src = "env.storage().instance().set(&key, value);\n"
        problems = module.check_source(src, "x.rs")
        self.assertTrue(any("non-allowlisted key" in p for p in problems))

    def test_instance_write_inside_cfg_test_block_is_ignored(self) -> None:
        src = (
            "fn real() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn helper(env: &Env) {\n"
            "        env.storage().instance().set(&DataKey::Pact(id), pact);\n"
            "        let _ = Some(1).unwrap();\n"
            "    }\n"
            "}\n"
        )
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_cfg_test_mod_declaration_is_ignored(self) -> None:
        src = "#[cfg(test)]\nmod test;\n\nfn f() {}\n"
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_comments_are_ignored(self) -> None:
        src = (
            "// env.storage().instance().set(&DataKey::Pact(id), pact);\n"
            "/* let x = y.unwrap(); panic!(\"no\"); */\n"
            "fn f() {}\n"
        )
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_string_literals_are_ignored(self) -> None:
        src = 'const MSG: &str = "panic!() and .unwrap() and .instance().set(x)";\n'
        self.assertEqual(module.check_source(src, "x.rs"), [])

    def test_panic_macro_is_flagged_but_panic_with_error_is_not(self) -> None:
        src = (
            "fn a(env: &Env) { soroban_sdk::panic_with_error!(env, Error::BadDeadlines); }\n"
            "fn b() { panic!(\"boom\"); }\n"
        )
        problems = module.check_source(src, "x.rs")
        self.assertEqual(len(problems), 1)
        self.assertIn("panic!", problems[0])

    def test_unwrap_and_expect_are_flagged(self) -> None:
        src = "fn a(v: Option<u32>) { let _ = v.unwrap(); }\nfn b(v: Option<u32>) { v.expect(\"x\"); }\n"
        problems = module.check_source(src, "x.rs")
        self.assertEqual(len(problems), 2)
        self.assertTrue(any("unwrap()" in p for p in problems))
        self.assertTrue(any("expect(" in p for p in problems))

    def test_scan_skips_test_directory(self) -> None:
        src_dir = self.dir / "src"
        (src_dir / "test").mkdir(parents=True)
        (src_dir / "storage.rs").write_text(
            "env.storage().instance().set(&DataKey::Config, config);\n", encoding="utf-8"
        )
        (src_dir / "test" / "bad.rs").write_text(
            "panic!(\"test only\");\n", encoding="utf-8"
        )
        count, problems = module.check_path(src_dir)
        self.assertEqual(count, 1)
        self.assertEqual(problems, [])

    def test_missing_path_fails_closed(self) -> None:
        self.assertEqual(module.main(["check-no-unbounded-storage.py", str(self.dir / "nope")]), 1)

    def test_too_many_args_is_usage_error(self) -> None:
        self.assertEqual(module.main(["a", "b", "c"]), 2)

    def test_real_contract_sources_pass(self) -> None:
        code = module.main(["check-no-unbounded-storage.py", str(ROOT / "contracts" / "pact" / "src")])
        self.assertEqual(code, 0)


if __name__ == "__main__":
    unittest.main()
