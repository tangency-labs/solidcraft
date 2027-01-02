#!/usr/bin/env python3
"""Self-test for windows_ci_change.py. Run: python3 -I scripts/ci/test_windows_ci_change.py (from the repo root).

Edits copies of this checkout's own ci.yml in small throwaway git repositories; needs only git.
"""
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
sys.path.insert(0, HERE)
import windows_ci_change as w  # noqa: E402

with open(os.path.join(ROOT, w.CI)) as f:
    CI = f.read()


class WindowsCiChange(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(self.tmp.name)
        self.git("init", "-q", "-b", "main")
        for k, v in (("user.email", "t@example.com"), ("user.name", "t"), ("commit.gpgsign", "false"), ("gc.auto", "0")):
            self.git("config", k, v)
        self.base = self.commit({w.CI: CI})

    def git(self, *args):
        return subprocess.run(["git", *args], capture_output=True, text=True, check=True).stdout.strip()

    def commit(self, files):
        for path, text in files.items():
            os.makedirs(os.path.dirname(path) or ".", exist_ok=True)
            with open(path, "w") as f:
                f.write(text)
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "c")
        return self.git("rev-parse", "HEAD")

    def due(self, files):
        self.git("reset", "-q", "--hard", self.base)
        return w.reason(self.base, self.commit(files))

    def edit(self, old, new, after=""):
        """ci.yml with the first `old` after `after` replaced."""
        at = CI.index(old, CI.index(after))
        return {w.CI: CI[:at] + new + CI[at + len(old) :]}

    def test_a_windows_job(self):
        for job in w.JOBS:
            why = self.due(self.edit("runs-on: ", "runs-on: x-", after=f"\n  {job}:\n"))
            self.assertEqual(why, f"{w.CI}: {job}")
            # A step added at the job's end belongs to it too.
            text = w.block(CI.splitlines(), job, 2)
            self.assertEqual(self.due({w.CI: CI.replace(text, text + "\n      - run: echo more")}), f"{w.CI}: {job}")

    def test_what_every_job_gets(self):
        self.assertIsNotNone(self.due(self.edit("  CARGO_TERM_COLOR: always", "  CARGO_TERM_COLOR: never")))
        self.assertIsNotNone(self.due({w.CI: CI.replace("\njobs:\n", "\ndefaults:\n  run:\n    shell: bash\n\njobs:\n")}))
        self.assertIsNotNone(self.due(self.edit("branches: [main, develop,", "branches: [main,")))

    def test_the_selection(self):
        self.assertIsNotNone(self.due(self.edit("vendor/winit/*|", "", after="windows_paths() {")))
        merge = 'elif [ "$EVENT_NAME" = merge_group ]; then'
        self.assertIsNotNone(self.due(self.edit("native=true", "native=false", after=merge)))
        self.assertIsNotNone(self.due(self.edit("GROUP_HEAD_SHA: ", "GROUP_HEAD_SHA: x", after="\n  changes:\n")))
        self.assertIsNotNone(self.due(self.edit('echo "windows=$windows"\n', 'echo "windows=false"\n')))
        self.assertIsNotNone(self.due(self.edit('test "$WINDOWS_BUILD" = success', "true")))

    def test_other_changes_do_not_run_them(self):
        self.assertIsNone(self.due({}))
        self.assertIsNone(self.due({"docs/a.md": "x\n", "scripts/ci/affected.py": "x\n"}))
        self.assertIsNone(self.due(self.edit("runs-on: ", "runs-on: x-", after="\n  doc-tests:\n")))
        self.assertIsNone(self.due(self.edit("gpu=true", "gpu=false", after="\n  changes:\n")))
        self.assertIsNone(self.due(self.edit("          windows_paths() {", "          # Why.\n          windows_paths() {")))

    def test_only_the_place_changed(self):
        # A new job before them moves every line; a Windows job moved to the end is the same job.
        self.assertIsNone(self.due({w.CI: CI.replace("\njobs:\n", "\njobs:\n  new:\n    runs-on: x\n    steps:\n      - run: x\n\n")}))
        text = w.block(CI.splitlines(), "windows-startup", 2)
        self.assertIsNone(self.due({w.CI: CI.replace(text, "").rstrip("\n") + "\n\n" + text + "\n"}))

    def test_what_the_jobs_use(self):
        for path in (".github/actions/merge-main/merge-main.sh", "tools/windows-startup-smoke.ps1", w.SELF):
            self.assertEqual(self.due({path: "x\n"}), path)
        self.assertIsNone(self.due({".github/actions/merge-main-notes/a.sh": "x\n"}))

    def test_what_cannot_be_compared_runs_them(self):
        def run(base, head):
            script = os.path.join(HERE, "windows_ci_change.py")
            return subprocess.run([sys.executable, "-I", script, "--base", base, "--head", head], capture_output=True, text=True, check=True).stdout

        self.assertEqual(run(self.base, self.base), "false\n")
        self.assertEqual(run("0" * 40, self.base), "true\n")
        gone = [
            CI.replace("\n  windows-build:\n", "\n  windows-app:\n"),
            CI.replace("windows_paths() {", "windows_files() {"),
            CI + "\n  windows-build:\n    runs-on: x\n",
        ]
        for text in gone:
            # From itself: nothing differs, but a part is missing or there twice.
            base = self.commit({w.CI: text})
            self.assertEqual(run(base, self.commit({"docs/a.md": text[-9:] + str(len(text))})), "true\n")

    def test_only_what_the_change_adds_counts(self):
        change = self.commit({"docs/a.md": "x\n"})
        self.git("reset", "-q", "--hard", self.base)
        main = self.commit(self.edit("runs-on: ", "runs-on: x-", after="\n  windows-build:\n"))
        self.assertIsNone(w.reason(main, change))


if __name__ == "__main__":
    unittest.main()
