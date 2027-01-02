#!/usr/bin/env python3
"""Unit tests for scripts/ci/run_repo_checks.py."""

from __future__ import annotations

import os
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import run_repo_checks as rrc


class RunRepoChecksTest(unittest.TestCase):
    def test_xtask_checks_cover_all_required_gates(self) -> None:
        checks = rrc.xtask_checks(Path("/fake/xtask"))
        names = {c.name for c in checks}
        expected = {
            "assets",
            "icons",
            "licences",
            "package-includes",
            "layers",
            "ui-containers",
            "ui-modules",
            "lists",
            "i18n",
            "mesh-decisions",
            "app-geometry",
            "raw-files",
            "maths-copies",
            "ui-text-ids",
            "skills",
        }
        self.assertEqual(names, expected)

    def test_script_checks_cover_all_ci_python_and_shell_tests(self) -> None:
        root = rrc.repo_root()
        checks = rrc.script_checks(root)
        names = {c.name for c in checks}
        for required in (
            "test_affected",
            "test_windows_shaders",
            "test_warm_target",
            "test_merge_main",
            "test_main_merge",
            "test_solidcore_result",
            "test_early_tests",
            "test_release_pr",
            "test_names_macos",
            "test_solidcore_publish",
            "test_run_repo_checks",
            "test-format-pending",
            "test-result-versions-pending",
            "bot-node-tests",
        ):
            self.assertIn(required, names)

    def test_run_parallel_runs_every_check_and_reports_failures(self) -> None:
        checks = [
            rrc.Check("ok_a", [sys.executable, "-c", "print('hello a')"]),
            rrc.Check("bad_b", [sys.executable, "-c", "import sys; print('oops', file=sys.stderr); sys.exit(3)"]),
            rrc.Check("ok_c", [sys.executable, "-c", "print('hello c')"]),
        ]
        results = rrc.run_parallel(checks, cwd=rrc.repo_root(), env=os.environ.copy(), jobs=3)
        self.assertEqual([r.name for r in results], ["ok_a", "bad_b", "ok_c"])
        self.assertEqual([r.returncode for r in results], [0, 3, 0])
        self.assertIn("oops", results[1].stderr)

    def test_default_xtask_binary_respects_cargo_target_dir(self) -> None:
        root = Path("/repo")
        old = os.environ.get("CARGO_TARGET_DIR")
        try:
            os.environ["CARGO_TARGET_DIR"] = "/custom/target"
            self.assertEqual(rrc.default_xtask_binary(root), Path("/custom/target/debug/xtask"))
            os.environ["CARGO_TARGET_DIR"] = "rel/target"
            self.assertEqual(rrc.default_xtask_binary(root), Path("/repo/rel/target/debug/xtask"))
            os.environ.pop("CARGO_TARGET_DIR", None)
            self.assertEqual(rrc.default_xtask_binary(root), Path("/repo/target/debug/xtask"))
        finally:
            if old is None:
                os.environ.pop("CARGO_TARGET_DIR", None)
            else:
                os.environ["CARGO_TARGET_DIR"] = old


if __name__ == "__main__":
    unittest.main()
