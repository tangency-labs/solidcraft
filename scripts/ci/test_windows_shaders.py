#!/usr/bin/env python3
"""Self-test for windows_shaders.py. Run: python3 -I scripts/ci/test_windows_shaders.py (from the repo root).

Builds small throwaway git repositories; needs only git.
"""
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import windows_shaders  # noqa: E402

CI = """name: CI
env:
  # a comment
  TERM: always

jobs:
  other:
    steps:
      - run: other
  # About the next job.
  windows-fxc:
    steps:
      # why
      - run: cargo test

      - run: |
          echo done
  last:
    steps:
      - run: last
"""
LOCK = '[[package]]\nname = "naga"\nversion = "1.0.0"\n\n' + "\n" * 9 + '[[package]]\nname = "serde"\nversion = "1.0.0"\n'
MANIFEST = '[dependencies]\nserde = "1"\nwgpu = { git = "https://example.com/wgpu", rev = "aaa" }\n'


class WindowsShaders(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        for k, v in (("user.email", "t@example.com"), ("user.name", "t"), ("commit.gpgsign", "false"), ("gc.auto", "0")):
            self.git("config", k, v)
        self.base = self.commit({windows_shaders.CI: CI, "Cargo.lock": LOCK, "Cargo.toml": MANIFEST, "crates/ui/src/lib.rs": "a\n"})

    def git(self, *args):
        return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout.strip()

    def commit(self, files):
        for path, text in files.items():
            if os.path.dirname(path):
                os.makedirs(os.path.dirname(path), exist_ok=True)
            if text is None:
                os.remove(path)
            else:
                with open(path, "w") as f:
                    f.write(text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "c")
        return self.git("rev-parse", "HEAD")

    def due(self, files):
        self.git("reset", "-q", "--hard", self.base)
        return windows_shaders.reason(self.base, self.commit(files)) is not None

    def test_graphics_paths_run_them(self):
        for path in (
            "crates/gpu/src/lib.rs", "crates/viewport-gpu/src/view.rs", "crates/viewport/src/lib.rs",
            "crates/render/src/lib.rs", "crates/color/src/lib.rs", "crates/doc/src/gpu_plan.rs",
            "crates/ui/src/a.wgsl", "rust-toolchain.toml", ".cargo/config.toml", "scripts/ci/windows_shaders.py",
        ):
            self.assertTrue(self.due({path: "x\n"}), path)

    def test_other_paths_do_not(self):
        for path in ("crates/ui/src/lib.rs", "apps/solidcraft/src/lib.rs", "crates/gpu-notes/a.rs", "crates/doc/src/lib.rs", "docs/a.md"):
            self.assertFalse(self.due({path: "x\n"}), path)

    def test_a_removed_or_moved_shader_runs_them(self):
        self.base = self.commit({"crates/ui/src/a.wgsl": "x\n"})
        self.assertTrue(self.due({"crates/ui/src/a.wgsl": None}))
        self.assertTrue(self.due({"crates/ui/src/a.wgsl": None, "crates/ui/src/a.txt": "x\n"}))

    def test_lockfile(self):
        self.assertTrue(self.due({"Cargo.lock": LOCK.replace('"naga"\nversion = "1.0.0"', '"naga"\nversion = "1.0.1"')}))
        self.assertFalse(self.due({"Cargo.lock": LOCK.replace('"serde"\nversion = "1.0.0"', '"serde"\nversion = "1.0.1"')}))

    def test_manifests(self):
        self.assertTrue(self.due({"Cargo.toml": MANIFEST.replace("aaa", "bbb")}))
        self.assertTrue(self.due({"crates/ui/Cargo.toml": "naga = 1\n"}))
        self.assertFalse(self.due({"Cargo.toml": MANIFEST.replace('serde = "1"', 'serde = "2"')}))
        # The file's own name in the diff's header is not a changed line.
        self.assertFalse(self.due({"crates/wgpu-notes/Cargo.toml": "serde = 1\n"}))

    def test_workflow(self):
        w = windows_shaders.CI
        self.assertTrue(self.due({w: CI.replace("cargo test", "cargo test --all")}))
        self.assertTrue(self.due({w: CI.replace("echo done", "echo finished")}))
        self.assertTrue(self.due({w: CI.replace("always", "never")}))
        self.assertFalse(self.due({w: CI.replace("run: other", "run: another").replace("run: last", "run: final")}))
        self.assertFalse(self.due({w: CI.replace("# why", "# because").replace("# a comment", "# another")}))

    def test_what_cannot_be_read_runs_them(self):
        def run(base, head):
            script = os.path.join(HERE, "windows_shaders.py")
            return subprocess.run([sys.executable, "-I", script, "--base", base, "--head", head], capture_output=True, text=True, check=True).stdout.strip()

        self.assertEqual(run("0" * 40, self.base), "windows_shaders=true")
        no_job = self.commit({windows_shaders.CI: CI.replace("windows-fxc:", "windows:")})
        self.assertEqual(run(self.base, no_job), "windows_shaders=true")
        self.assertEqual(run(self.base, self.base), "windows_shaders=false")

    def test_only_what_the_change_adds_counts(self):
        change = self.commit({"docs/a.md": "x\n"})
        self.git("reset", "-q", "--hard", self.base)
        main = self.commit({"crates/gpu/src/lib.rs": "x\n"})
        self.assertIsNone(windows_shaders.reason(main, change))

    def test_the_job_is_in_this_repository(self):
        with open(os.path.join(os.path.dirname(os.path.dirname(HERE)), windows_shaders.CI)) as f:
            text = f.read()
        self.assertTrue(any("-p solidcraft-gpu" in line for line in windows_shaders.block(text, f"  {windows_shaders.JOB}:")))
        self.assertTrue(windows_shaders.block(text, "env:"))


if __name__ == "__main__":
    unittest.main()
