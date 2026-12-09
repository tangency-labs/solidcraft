#!/usr/bin/env python3
"""Synthetic contracts for the pair and component audit runners."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent


@unittest.skipUnless(os.name == "posix", "uses executable synthetic probe scripts")
class AuditRunners(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.write_probe("pair-check", '''import sys
precision = sys.argv[1].removeprefix("--pair-")
print("\\t".join(("pair", precision, "1", "1", "0", "0", "None")))
''')
        self.write_probe("component-check", '''import sys
if sys.argv[1] == "--certify-shell":
    print("certified")
else:
    precision = "f64" if sys.argv[1].endswith("64") else "f32"
    print("\\t".join((precision, "1", "0", "0", "2")))
''')
        for label in ("shell-01", "other-999", "other-1000", "other-1023"):
            for bits in (32, 64):
                (self.work / f"{label}.world{bits}").write_bytes(f"synthetic {label} {bits}".encode())

    def write_probe(self, name, source):
        path = self.work / name
        path.write_text(f"#!{sys.executable}\n{source}")
        path.chmod(0o700)

    def cli(self, script, binary, *files, optimized=False, env=None):
        return subprocess.run(
            [sys.executable, *(("-O",) if optimized else ()), SCRIPTS / script, binary, *files],
            cwd=self.work, env=env, capture_output=True, text=True, timeout=15)

    def pairs(self, subjects, suffix, *, relative=True):
        (self.work / "private-other-pairs.json").write_text(json.dumps([["shell-01", x] for x in subjects]))
        return self.cli("run_opus_optical_pair_audit.py",
                        "./pair-check" if relative else self.work / "pair-check", ".", f"pair-{suffix}.json")

    def components(self, suffix, *, optimized=False, relative=True):
        return self.cli("run_opus_component_audit.py",
                        "./component-check" if relative else self.work / "component-check",
                        ".", f"pair-{suffix}.json", f"components-{suffix}-{optimized}.json", optimized=optimized)

    def test_explicit_relative_checkers_and_emitted_label_range(self):
        result = self.pairs(["other-999", "other-1000", "other-1023"], "range")
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.components("range")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["outside_both"], 3)

    def test_nonstaged_label_range_is_rejected(self):
        for label in ("other-1024", "other-0003"):
            with self.subTest(label=label):
                result = self.pairs([label], "invalid", relative=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("invalid staged optical pair labels", result.stderr)
                self.assertFalse((self.work / "pair-invalid.json").exists())

    def test_bare_checker_names_still_consult_path(self):
        bin_dir = self.work / "bin"
        bin_dir.mkdir()
        (self.work / "pair-check").rename(bin_dir / "pair-check")
        (self.work / "component-check").rename(bin_dir / "component-check")
        env = dict(os.environ, PATH=str(bin_dir) + os.pathsep + os.environ.get("PATH", ""))
        (self.work / "private-other-pairs.json").write_text(json.dumps([["shell-01", "other-999"]]))
        result = self.cli("run_opus_optical_pair_audit.py", "pair-check", ".", "pair-path.json", env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.cli("run_opus_component_audit.py", "component-check", ".", "pair-path.json",
                          "components-path.json", env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["outside_both"], 1)

    def test_qualified_symlink_parent_is_resolved_as_traversed(self):
        layout = self.work / "real"
        (layout / "nested").mkdir(parents=True)
        for checker in ("pair-check", "component-check"):
            (self.work / checker).rename(layout / checker)
        (self.work / "link").symlink_to(layout / "nested", target_is_directory=True)
        (self.work / "private-other-pairs.json").write_text(json.dumps([["shell-01", "other-999"]]))
        result = self.cli("run_opus_optical_pair_audit.py", "link/../pair-check", ".", "pair-link.json")
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.cli("run_opus_component_audit.py", "link/../component-check", ".", "pair-link.json",
                          "components-link.json")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["outside_both"], 1)

    def test_digest_mismatch_refused_with_and_without_optimization(self):
        result = self.pairs(["other-999"], "digest", relative=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        (self.work / "other-999.world64").write_bytes(b"synthetic different fixture")
        for optimize in (False, True):
            with self.subTest(optimize=optimize):
                result = self.components("digest", optimized=optimize, relative=False)
                self.assertNotEqual(result.returncode, 0, result.stdout)
                self.assertIn("identical non-contact input bytes", result.stderr)
                self.assertFalse((self.work / f"components-digest-{optimize}.json").exists())

    def test_matching_receipt_also_passes_with_optimization(self):
        result = self.pairs(["other-999"], "positive", relative=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        result = self.components("positive", optimized=True, relative=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["outside_both"], 1)


if __name__ == "__main__":
    unittest.main()
