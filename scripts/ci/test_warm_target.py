#!/usr/bin/env python3
"""Tests of warm_target.py with real cargo builds: `python3 -I scripts/ci/test_warm_target.py`.

Each test replays CI runs on one disk: a new checkout at the same path, `prepare`, some builds.
"""
import concurrent.futures
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SCRIPT = os.environ.get("WARM_TARGET_SCRIPT") or os.path.join(os.path.dirname(os.path.abspath(__file__)), "warm_target.py")
FILES = {
    "Cargo.toml": '[workspace]\nmembers = ["base", "user", "other"]\nresolver = "2"\n',
    "base/Cargo.toml": '[package]\nname = "base"\nversion = "0.1.0"\nedition = "2021"\n[features]\nextra = []\n',
    "base/src/lib.rs": "pub fn value() -> i32 { 1 }\n",
    "base/build.rs": 'fn main() { println!("cargo::rerun-if-changed=data"); }\n',
    "base/data/a.txt": "a\n",
    "base/data/b.txt": "b\n",
    "user/Cargo.toml": '[package]\nname = "user"\nversion = "0.1.0"\nedition = "2021"\n[dependencies]\nbase = { path = "../base" }\n[features]\nextra = ["base/extra"]\n',
    "user/src/lib.rs": "#[test]\nfn value_is_one() { assert_eq!(base::value(), 1); }\n",
    "other/Cargo.toml": '[package]\nname = "other"\nversion = "0.1.0"\nedition = "2021"\n',
    "other/src/lib.rs": "pub fn other() {}\n",
    ".gitignore": "/target\nCargo.lock\n",
}
BROKEN = {"base/src/lib.rs": "pub fn value() -> i32 { 2 }\n"}
MAIN = ("test", "--workspace")
# A build main's runs may skip: a target directory of its own and other features.
EXTRA = ("test", "-p", "user", "--features", "extra", "--target-dir", "target/extra")


class WarmTarget(unittest.TestCase):
    _tpl_dir = None
    _tpl_repo = None
    _tpl_disk = None
    _tpl_disk_both = None

    @classmethod
    def setUpClass(cls):
        """Build warm `(repo, disk, disk_both)` baselines once so tests reuse them via `cp -a`."""
        cls._tpl_dir = tempfile.mkdtemp()
        cls._tpl_repo = os.path.join(cls._tpl_dir, "repo")
        cls._tpl_disk = os.path.join(cls._tpl_dir, "disk")
        cls._tpl_disk_both = os.path.join(cls._tpl_dir, "disk_both")
        work = os.path.join(cls._tpl_dir, "work")
        os.makedirs(cls._tpl_disk)
        who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]
        subprocess.run(["git", *who, "init", "-q", cls._tpl_repo], cwd=cls._tpl_dir, check=True, capture_output=True)
        for path, text in FILES.items():
            full = os.path.join(cls._tpl_repo, path)
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w", encoding="utf-8") as f:
                f.write(text)
        subprocess.run(["git", *who, "add", "-A"], cwd=cls._tpl_repo, check=True, capture_output=True)
        subprocess.run(["git", *who, "commit", "-qm", "c"], cwd=cls._tpl_repo, check=True, capture_output=True)
        subprocess.run(["git", *who, "clone", "-q", cls._tpl_repo, work], cwd=cls._tpl_dir, check=True, capture_output=True)
        os.rename(cls._tpl_disk, os.path.join(work, "target"))
        out = os.path.join(cls._tpl_dir, "output")
        open(out, "w", encoding="utf-8").close()
        subprocess.run(
            [sys.executable, "-IS", SCRIPT, "prepare", "--target", "target", "--writer"],
            cwd=work, check=True, capture_output=True, env={**os.environ, "GITHUB_OUTPUT": out},
        )
        env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER")}
        env["CARGO_TERM_COLOR"] = "never"
        env["CARGO_INCREMENTAL"] = "1"
        r = subprocess.run(["cargo", *MAIN, "--offline"], cwd=work, capture_output=True, text=True, env=env)
        if r.returncode != 0:
            raise RuntimeError(f"template warm build failed:\n{r.stderr}")
        subprocess.run([sys.executable, "-IS", SCRIPT, "seal", "--target", "target"], cwd=work, check=True, capture_output=True)
        subprocess.run(["cp", "-a", os.path.join(work, "target"), cls._tpl_disk], check=True)
        r2 = subprocess.run(["cargo", *EXTRA, "--offline"], cwd=work, capture_output=True, text=True, env=env)
        if r2.returncode != 0:
            raise RuntimeError(f"template warm EXTRA build failed:\n{r2.stderr}")
        subprocess.run([sys.executable, "-IS", SCRIPT, "seal", "--target", "target"], cwd=work, check=True, capture_output=True)
        os.rename(os.path.join(work, "target"), cls._tpl_disk_both)
        shutil.rmtree(work)

    @classmethod
    def tearDownClass(cls):
        if cls._tpl_dir:
            shutil.rmtree(cls._tpl_dir, ignore_errors=True)
            cls._tpl_dir = cls._tpl_repo = cls._tpl_disk = cls._tpl_disk_both = None

    def setUp(self):
        self.dir = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.dir)
        self.repo, self.work, self.disk = (os.path.join(self.dir, d) for d in ("repo", "work", "disk"))
        os.makedirs(self.disk)
        subprocess.run(["cp", "-a", self._tpl_repo, self.repo], check=True)

    def use_warm_main(self):
        """Seed `self.disk` from the shared warm `MAIN` template."""
        shutil.rmtree(self.disk)
        subprocess.run(["cp", "-a", self._tpl_disk, self.disk], check=True)

    def use_warm_both(self):
        """Seed `self.disk` from the shared warm `MAIN + EXTRA` template."""
        shutil.rmtree(self.disk)
        subprocess.run(["cp", "-a", self._tpl_disk_both, self.disk], check=True)

    def git(self, *args, at=None):
        who = ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"]
        subprocess.run(["git", *who, *args], cwd=at or self.repo, check=True, capture_output=True)

    def commit(self, files):
        """Commits `files`; a file given as None is removed."""
        for path, text in files.items():
            full = os.path.join(self.repo, path)
            if text is None:
                os.unlink(full)
                continue
            os.makedirs(os.path.dirname(full), exist_ok=True)
            with open(full, "w", encoding="utf-8") as f:
                f.write(text)
        self.git("add", "-A")
        self.git("commit", "-qm", "c")

    def run_ci(self, *builds, writer=False, at="HEAD", old=False, limit=None):
        """One CI run of commit `at`; returns [(exit code, the crates it compiled)] and sets self.warm.

        `old`: as with the script from before .warm-times on a disk without its files. It leaves the
        checkout's times, so everything is built, and writes .warm-index."""
        shutil.rmtree(self.work, ignore_errors=True)
        self.git("clone", "-q", self.repo, self.work, at=self.dir)
        self.git("checkout", "-q", at, at=self.work)
        disk = self.disk if writer else os.path.join(self.dir, "clone")
        if not writer:
            subprocess.run(["cp", "-a", self.disk, disk], check=True)
        os.rename(disk, os.path.join(self.work, "target"))
        out = os.path.join(self.dir, "output")
        open(out, "w", encoding="utf-8").close()
        if old:
            open(os.path.join(self.work, "target", ".warm-index"), "w", encoding="utf-8").close()
        else:
            subprocess.run([sys.executable, "-IS", SCRIPT, "prepare", "--target", "target", *(["--writer"] if writer else []),
                            *(["--incremental-limit", limit] if limit else [])],
                           cwd=self.work, check=True, capture_output=True, env={**os.environ, "GITHUB_OUTPUT": out})
        with open(out, encoding="utf-8") as f:
            self.warm = f.read().strip() == "warm=true"
        env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER")}
        env["CARGO_TERM_COLOR"] = "never"  # CI sets `always`, and the colours split "Compiling name"
        env["CARGO_INCREMENTAL"] = "1"  # rust-cache sets 0 for a job
        done = []
        for build in builds:
            r = subprocess.run(["cargo", *build, "--offline"], cwd=self.work, capture_output=True, text=True, env=env)
            done.append((r.returncode, set(re.findall(r"Compiling (\w+) v", r.stderr))))
        target = os.path.join(self.work, "target")
        if writer:
            if all(code == 0 for code, _ in done):
                subprocess.run([sys.executable, "-IS", SCRIPT, "seal", "--target", "target"], cwd=self.work, check=True, capture_output=True)
            os.rename(target, self.disk)
        else:
            shutil.rmtree(target)
        return done

    def test_nothing_changed_builds_nothing(self):
        self.assertEqual(self.run_ci(MAIN, EXTRA, writer=True), [(0, {"base", "other", "user"}), (0, {"base", "user"})])
        self.assertEqual(self.run_ci(MAIN, EXTRA), [(0, set()), (0, set())])
        self.assertTrue(self.warm)
        self.assertEqual(self.run_ci(MAIN, EXTRA, writer=True), [(0, set()), (0, set())])

    def test_a_change_rebuilds_its_crate_and_the_ones_that_use_it(self):
        self.use_warm_main()
        self.commit({"base/src/lib.rs": "pub fn value() -> i32 { 1 + 0 }\n"})
        self.assertEqual(self.run_ci(MAIN), [(0, {"base", "user"})])

    def test_a_build_main_skipped_is_not_taken_as_fresh(self):
        self.use_warm_both()
        self.commit(BROKEN)
        # Main builds the change but skips EXTRA, whose test the change breaks.
        self.assertEqual(self.run_ci(("build", "--workspace"), writer=True)[0][0], 0)
        self.assertEqual(self.run_ci(EXTRA), [(101, {"base", "user"})])

    def test_a_change_taken_back_is_not_taken_for_the_build_between(self):
        self.use_warm_main()
        self.commit(BROKEN)
        self.run_ci(EXTRA, writer=True)
        self.commit({"base/src/lib.rs": FILES["base/src/lib.rs"]})
        self.run_ci(MAIN, writer=True)
        self.assertEqual(self.run_ci(EXTRA)[0][0], 0)

    def test_what_a_failed_main_build_left_out_is_rebuilt(self):
        self.use_warm_main()
        self.commit({**BROKEN, "other/src/lib.rs": "compile_error!();\n"})
        self.assertEqual(self.run_ci(("test", "-p", "other"), writer=True)[0][0], 101)
        self.commit({"other/src/lib.rs": FILES["other/src/lib.rs"]})
        self.assertEqual(self.run_ci(MAIN)[0], (101, {"base", "other", "user"}))

    def test_incremental_state_over_the_limit_is_dropped_and_nothing_is_built_again(self):
        self.use_warm_main()
        state = os.path.join(self.disk, "debug", "incremental")
        self.assertTrue(os.listdir(state))
        self.assertEqual(self.run_ci(MAIN, writer=True, limit="100"), [(0, set())])
        self.assertTrue(os.listdir(state))
        self.assertEqual(self.run_ci(MAIN, limit="0"), [(0, set())])
        self.assertTrue(os.listdir(state))
        self.assertEqual(self.run_ci(MAIN, writer=True, limit="0"), [(0, set())])
        self.assertFalse(os.path.isdir(state) and os.listdir(state))

    def test_only_a_main_run_that_passed_leaves_its_commit(self):
        base = os.path.join(self.disk, ".warm-base")
        self.use_warm_main()
        with open(base, encoding="utf-8") as f:
            first = f.read()
        head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=self.repo, check=True, capture_output=True, text=True).stdout
        self.assertEqual(first, head)
        self.run_ci(MAIN)
        self.assertTrue(os.path.exists(base))
        self.commit(BROKEN)
        self.assertEqual(self.run_ci(MAIN, writer=True)[0][0], 101)
        self.assertFalse(os.path.exists(base))

    def test_a_file_removed_from_a_watched_directory_runs_the_build_script(self):
        self.use_warm_both()
        self.commit({"base/data/b.txt": None})
        self.assertEqual(self.run_ci(MAIN, writer=True), [(0, {"base", "user"})])
        self.assertEqual(self.run_ci(MAIN, EXTRA), [(0, set()), (0, {"base", "user"})])

    def test_a_disk_from_before_the_times_keeps_its_dependencies_only(self):
        self.use_warm_main()
        os.unlink(os.path.join(self.disk, ".warm-times"))
        self.assertEqual(self.run_ci(MAIN), [(0, {"base", "other", "user"})])
        self.assertFalse(self.warm)
        for name in (".warm-index", ".warm-pending"):
            open(os.path.join(self.disk, name), "w", encoding="utf-8").close()
        self.assertEqual(self.run_ci(MAIN), [(0, {"base", "other", "user"})])
        self.assertTrue(self.warm)
        self.assertEqual(self.run_ci(MAIN, writer=True), [(0, {"base", "other", "user"})])
        self.assertEqual(sorted(n for n in os.listdir(self.disk) if n.startswith(".warm")), [".warm-base", ".warm-times"])
        self.assertEqual(self.run_ci(MAIN), [(0, set())])

    def test_a_rerun_of_main_from_before_the_times_is_not_taken_as_fresh(self):
        self.commit(BROKEN)
        self.run_ci(("build", "--workspace"), writer=True)
        # The old run builds the tree before the change, later than the change was recorded.
        self.assertEqual(self.run_ci(MAIN, writer=True, at="HEAD~1", old=True), [(0, {"base", "other", "user"})])
        self.assertTrue(os.path.exists(os.path.join(self.disk, ".warm-times")))
        self.assertEqual(self.run_ci(MAIN), [(101, {"base", "other", "user"})])
        self.assertTrue(self.warm)
        self.assertEqual(self.run_ci(MAIN, writer=True), [(101, {"base", "other", "user"})])
        self.assertEqual([n for n in os.listdir(self.disk) if n.startswith(".warm")], [".warm-times"])

    def test_a_failed_write_leaves_no_times_behind(self):
        self.use_warm_main()
        self.commit(BROKEN)
        # A directory in the way of the new file: it cannot be written.
        blocked = os.path.join(self.disk, ".warm-times.new")
        os.mkdir(blocked)
        self.run_ci(("build", "--workspace"), writer=True)
        self.assertFalse(os.path.exists(os.path.join(self.disk, ".warm-times")))
        os.rmdir(blocked)
        # The content from before that run again, on the disk that holds what it built.
        self.assertEqual(self.run_ci(MAIN, at="HEAD~1"), [(0, {"base", "other", "user"})])

    def test_damaged_times_are_replaced(self):
        self.use_warm_main()
        bad_payloads = (
            "", "{", "[]", "{}",
            '{"files": {"a": ["x"]}, "dirs": {}}',
            '{"files": {"a": ["x", "y"]}, "dirs": {}}',
            '{"files": {}, "dirs": {".": null}}',
            '{"files": {}, "dirs": {".": -1}}',
            '{"files": {}, "dirs": {".": 1e309}}',
        )

        def check_payload(text):
            sub = tempfile.mkdtemp(dir=self.dir)
            work = os.path.join(sub, "work")
            self.git("clone", "-q", self.repo, work, at=sub)
            self.git("checkout", "-q", "HEAD", at=work)
            target = os.path.join(work, "target")
            subprocess.run(["cp", "-a", self.disk, target], check=True)
            with open(os.path.join(target, ".warm-times"), "w", encoding="utf-8") as f:
                f.write(text)
            out = os.path.join(sub, "output")
            open(out, "w", encoding="utf-8").close()
            subprocess.run(
                [sys.executable, "-IS", SCRIPT, "prepare", "--target", "target"],
                cwd=work, check=True, capture_output=True, env={**os.environ, "GITHUB_OUTPUT": out},
            )
            with open(out, encoding="utf-8") as f:
                warm = f.read().strip() == "warm=true"
            env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "RUSTC_WRAPPER")}
            env["CARGO_TERM_COLOR"] = "never"
            env["CARGO_INCREMENTAL"] = "1"
            r = subprocess.run(["cargo", *MAIN, "--offline"], cwd=work, capture_output=True, text=True, env=env)
            built = set(re.findall(r"Compiling (\w+) v", r.stderr))
            shutil.rmtree(sub, ignore_errors=True)
            return text, r.returncode, built, warm

        cap = int(os.environ.get("SOLIDCRAFT_TEST_WORKERS", os.cpu_count() or 2))
        workers = min(len(bad_payloads), max(2, cap))
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            for text, rc, built, warm in pool.map(check_payload, bad_payloads):
                self.assertEqual((rc, built), (0, {"base", "other", "user"}), text)
                self.assertTrue(warm, text)
        with open(os.path.join(self.disk, ".warm-times"), "w", encoding="utf-8") as f:
            f.write("{")
        self.assertEqual(self.run_ci(MAIN, writer=True), [(0, {"base", "other", "user"})])
        self.assertEqual(self.run_ci(MAIN), [(0, set())])


_IN_PARALLEL_SUITE = False


def _run_parallel_suite() -> int:
    global _IN_PARALLEL_SUITE
    loader = unittest.defaultTestLoader
    names = list(loader.getTestCaseNames(WarmTarget))
    heavy = {
        "test_damaged_times_are_replaced": 0,
        "test_a_disk_from_before_the_times_keeps_its_dependencies_only": 1,
        "test_a_rerun_of_main_from_before_the_times_is_not_taken_as_fresh": 2,
        "test_nothing_changed_builds_nothing": 3,
    }
    names.sort(key=lambda n: (heavy.get(n, 99), n))
    cap = int(os.environ.get("SOLIDCRAFT_TEST_WORKERS", os.cpu_count() or 2))
    workers = min(len(names), max(1, cap))

    def run_one(name):
        res = unittest.TestResult()
        WarmTarget(name).run(res)
        return name, res

    failures = []
    errors = []
    WarmTarget.setUpClass()
    _IN_PARALLEL_SUITE = True
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            for name, res in pool.map(run_one, names):
                failures.extend(res.failures)
                errors.extend(res.errors)
                sys.stderr.write("." if res.wasSuccessful() else ("E" if res.errors else "F"))
                sys.stderr.flush()
    finally:
        _IN_PARALLEL_SUITE = False
        WarmTarget.tearDownClass()
    sys.stderr.write(f"\nRan {len(names)} tests\n")
    for test, tb in failures + errors:
        sys.stderr.write(f"\nFAIL/ERROR: {test}\n{tb}\n")
    if failures or errors:
        return 1
    sys.stderr.write("OK\n")
    return 0


if __name__ == "__main__":
    if len(sys.argv) == 1:
        raise SystemExit(_run_parallel_suite())
    unittest.main()
