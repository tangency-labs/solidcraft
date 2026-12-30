#!/usr/bin/env python3
"""Tests of .github/actions/merge-main/merge-main.sh with real git: `python3 -I scripts/ci/test_merge_main.py`."""
import os
import shutil
import subprocess
import tempfile
import time
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", ".github", "actions", "merge-main", "merge-main.sh")
HOUR = 3600
CARGO = '[workspace.package]\nversion = "{}"\n\n[workspace.lints.clippy]\nunwrap_used = "{}"\n\n[workspace.dependencies]\nserde = "{}"\n'


class MergeMain(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dir)
        self.origin = os.path.join(self.dir, "origin")
        self.git("init", "-q", "-b", "main", self.origin, at=self.dir)
        self.git("config", "uploadpack.allowAnySHA1InWant", "true")
        self.git("config", "uploadpack.allowFilter", "true")
        self.commit("Cargo.toml", CARGO.format(1, "deny", 1), 10)
        self.start = self.commit("a", "1\n", 9)
        self.git("checkout", "-q", "-b", "pr")
        self.head = self.commit("pr", "mine\n", 8)
        self.git("checkout", "-q", "main")

    def git(self, *args, at=None, env=None):
        who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]
        r = subprocess.run(["git", *who, *args], cwd=at or self.origin, check=True, capture_output=True, text=True, env={**os.environ, **(env or {})})
        return r.stdout.strip()

    def commit(self, name, text, hours_ago):
        os.makedirs(os.path.dirname(os.path.join(self.origin, name)), exist_ok=True)
        with open(os.path.join(self.origin, name), "w", encoding="utf-8") as f:
            f.write(text)
        self.git("add", "-A")
        at = f"{int(time.time() - hours_ago * HOUR)} +0000"
        self.git("commit", "-qm", name, env={"GIT_AUTHOR_DATE": at, "GIT_COMMITTER_DATE": at})
        return self.git("rev-parse", "HEAD")

    def merge(self, **env):
        """Runs the script in a new shallow clone; returns (exit code, the base it says, the HEAD it leaves behind HEAD~1)."""
        work = tempfile.mkdtemp(dir=self.dir)
        self.git("clone", "-q", "--depth", "1", "file://" + self.origin, work, at=self.dir)
        out = os.path.join(work, ".git", "output")
        r = subprocess.run(["bash", os.path.abspath(SCRIPT)], cwd=work, capture_output=True, text=True,
                           env={**os.environ, "BASE_REF": "main", "HEAD_SHA": self.head, "GITHUB_OUTPUT": out, **env})
        if r.returncode:
            return r.returncode, None, None
        with open(out, encoding="utf-8") as f:
            base = f.read().strip().removeprefix("base=")
        self.assertEqual(self.git("rev-parse", "HEAD^2", at=work), self.head)
        return 0, base, self.git("rev-parse", "HEAD~1", at=work)

    def test_the_tip_without_a_commit_to_try(self):
        tip = self.commit("b", "2\n", 1)
        self.assertEqual(self.merge(), (0, tip, tip))
        self.assertEqual(self.merge(TRY_BASE_SHA=""), (0, tip, tip))

    def test_a_recent_commit_of_main_is_taken(self):
        disk = self.commit("b", "2\n", 7)
        self.commit("c", "3\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, disk, disk))

    def test_the_tip_itself_is_taken_however_old_it_is(self):
        self.assertEqual(self.merge(TRY_BASE_SHA=self.start), (0, self.start, self.start))

    def test_too_old_takes_the_tip(self):
        self.commit("b", "2\n", 7)
        tip = self.commit("c", "3\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=self.start), (0, tip, tip))

    def test_more_than_40_landings_takes_the_tip(self):
        disk = self.commit("b", "0\n", 2)
        for i in range(40):
            tip = self.commit("b", f"{i + 1}\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, disk, disk))
        tip = self.commit("b", "more\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))

    def test_what_is_not_a_commit_of_main_takes_the_tip(self):
        tip = self.commit("b", "2\n", 1)
        for sha in (self.head, "0" * 40, "main", tip[:12]):
            self.assertEqual(self.merge(TRY_BASE_SHA=sha), (0, tip, tip))

    def test_a_conflict_there_takes_the_tip(self):
        disk = self.commit("pr", "other\n", 2)
        self.git("rm", "-q", "pr")
        tip = self.commit("b", "2\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))

    def test_a_change_of_what_the_job_is_made_of_takes_the_tip(self):
        for name in ("scripts/ci/warm_target.py", ".github/workflows/ci.yml", ".cargo/config.toml", "rust-toolchain.toml", "clippy.toml",
                     "solidcore/crates/x/clippy.toml"):
            with self.subTest(name):
                disk = self.commit("b", name, 2)
                tip = self.commit(name, "new\n", 1)
                self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))
                self.commit("c", name, 1)
                self.assertEqual(self.merge(TRY_BASE_SHA=tip), (0, tip, tip))

    def test_a_pull_request_with_a_newer_main_takes_the_tip(self):
        disk = self.commit("b", "2\n", 3)
        newer = self.commit("c", "3\n", 2)
        self.git("checkout", "-q", "pr")
        self.git("merge", "-q", "--no-edit", newer)
        self.head = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", "main")
        tip = self.commit("d", "4\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))
        self.assertEqual(self.merge(TRY_BASE_SHA=newer), (0, newer, newer))

    def test_a_new_package_takes_the_tip(self):
        for name in ("crates/new/Cargo.toml", "solidcore/crates/new/Cargo.toml"):
            with self.subTest(name):
                disk = self.commit("b", name, 2)
                tip = self.commit(name, "[package]\n", 1)
                self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))
                self.commit(name, "[package]\nx = 1\n", 1)
                self.assertEqual(self.merge(TRY_BASE_SHA=tip), (0, tip, tip))

    def test_other_lint_levels_take_the_tip(self):
        disk = self.commit("b", "2\n", 2)
        tip = self.commit("Cargo.toml", CARGO.format(1, "warn", 1), 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, tip, tip))

    def test_a_change_elsewhere_keeps_the_commit(self):
        disk = self.commit("b", "2\n", 2)
        self.commit("Cargo.toml", CARGO.format(2, "deny", 2), 1)
        self.commit("scripts/run.sh", "new\n", 1)
        self.assertEqual(self.merge(TRY_BASE_SHA=disk), (0, disk, disk))

    def test_a_pinned_commit_stays_pinned(self):
        disk = self.commit("b", "2\n", 2)
        self.commit("c", "3\n", 1)
        self.assertEqual(self.merge(BASE_SHA=disk), (0, disk, disk))
        conflict = self.commit("pr", "other\n", 1)
        self.assertEqual(self.merge(BASE_SHA=conflict), (1, None, None))


if __name__ == "__main__":
    unittest.main()
