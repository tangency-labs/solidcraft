#!/usr/bin/env python3
"""Self-test for generated-files.sh. Run: python3 -I scripts/ci/test_generated_files.py (from the
repo root).

Runs the script in a throwaway clone of a throwaway "main", with a stand-in for cargo that writes
the generated files. Needs only git and bash.
"""
import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "generated-files.sh")

# `cargo xtask <task>`: logs the task, writes what the real one would, and, while MOVE_MAIN tasks of
# that name are left, lands someone else's commit on main, as merges do during the real run.
CARGO = """#!/usr/bin/env bash
set -euo pipefail
echo "$2" >>"$T/calls"
if [ "$2" = "${FAIL:-}" ]; then exit 1; fi
case "$2" in
  licences) echo "licences of $(cat Cargo.lock)" >THIRD-PARTY-LICENSES.txt ;;
  features) echo "features" >docs/features.md ;;
  fold-pending)
    for f in attribution/pending/*.md; do
      if [ -f "$f" ]; then cat "$f" >>ATTRIBUTION.md; rm "$f"; fi
    done ;;
  *) exit 9 ;;
esac
if [ "$2" = "${MOVE_ON:-}" ] && [ "$(grep -cx "$2" "$T/calls")" -le "${MOVE_MAIN:-0}" ]; then
  cd "$T/other"
  git pull -q origin main
  echo "$RANDOM$RANDOM" >>other.txt
  echo "lock $(grep -cx "$2" "$T/calls")" >Cargo.lock
  git add -A
  git commit -q -m "Someone else's merge"
  git push -q origin HEAD:main
fi
"""


class GeneratedFiles(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.env = {
            "PATH": os.path.join(self.root, "bin") + os.pathsep + os.environ["PATH"],
            "HOME": self.root,
            "T": self.root,
            "GIT_CONFIG_NOSYSTEM": "1",
            "GENERATED_PAUSE": "0",
        }
        with open(os.path.join(self.root, ".gitconfig"), "w") as f:
            f.write("[user]\n\tname = t\n\temail = t@example.com\n[gc]\n\tauto = 0\n[maintenance]\n\tauto = false\n[init]\n\tdefaultBranch = main\n")
        self.write("bin/cargo", CARGO)
        os.chmod(os.path.join(self.root, "bin/cargo"), 0o755)
        self.git(".", "init", "-q", "--bare", "main.git")
        self.git(".", "clone", "-q", "main.git", "other")
        self.write("other/Cargo.lock", "lock 0\n")
        self.write("other/THIRD-PARTY-LICENSES.txt", "old\n")
        self.write("other/docs/features.md", "old\n")
        self.write("other/ATTRIBUTION.md", "rows\n")
        self.write("other/attribution/pending/one.md", "a new row\n")
        self.write("other/assets/locales/en.json", "{}\n")
        self.git("other", "add", "-A")
        self.git("other", "commit", "-q", "-m", "start")
        self.git("other", "push", "-q", "origin", "HEAD:main")
        self.git(".", "clone", "-q", "main.git", "checkout")

    def write(self, path, text):
        path = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(text)

    def git(self, where, *args):
        done = subprocess.run(["git", *args], cwd=os.path.join(self.root, where), env=self.env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def run_script(self, *args, **env):
        return subprocess.run(["bash", SCRIPT, *args], cwd=os.path.join(self.root, "checkout"), env={**self.env, **env}, capture_output=True, text=True)

    def calls(self):
        try:
            with open(os.path.join(self.root, "calls")) as f:
                return f.read().split()
        except FileNotFoundError:
            return []

    def on_main(self, path):
        return self.git("main.git", "show", f"main:{path}")

    def commits(self):
        return self.git("main.git", "log", "--format=%s", "main").splitlines()

    def test_the_lists_land_without_the_slow_page(self):
        done = self.run_script("lists")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(self.calls(), ["licences", "fold-pending"])
        self.assertEqual(self.on_main("THIRD-PARTY-LICENSES.txt"), "licences of lock 0\n")
        self.assertEqual(self.on_main("ATTRIBUTION.md"), "rows\na new row\n")
        self.assertEqual(self.git("main.git", "ls-tree", "-r", "--name-only", "main", "attribution"), "")
        self.assertEqual(self.on_main("docs/features.md"), "old\n")

    def test_the_lists_are_made_again_when_main_moved(self):
        done = self.run_script("lists", MOVE_ON="licences", MOVE_MAIN="1")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(self.calls(), ["licences", "fold-pending"] * 2)
        # Of the lock file that landed in between, not the one the first try read.
        self.assertEqual(self.on_main("THIRD-PARTY-LICENSES.txt"), "licences of lock 1\n")

    def test_the_page_is_built_once_and_lands_on_a_main_that_moved(self):
        done = self.run_script("features", MOVE_ON="features", MOVE_MAIN="1")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertEqual(self.calls(), ["features"])
        self.assertEqual(self.on_main("docs/features.md"), "features\n")
        self.assertEqual(self.on_main("Cargo.lock"), "lock 1\n")
        self.assertEqual(self.commits()[1:], ["Someone else's merge", "start"])
        self.assertEqual(self.on_main("THIRD-PARTY-LICENSES.txt"), "old\n")

    def test_nothing_changed_pushes_nothing(self):
        for part in ("lists", "features"):
            self.assertEqual(self.run_script(part).returncode, 0)
        before = self.commits()
        for part in ("lists", "features"):
            done = self.run_script(part)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn("unchanged", done.stdout)
        self.assertEqual(self.commits(), before)

    def test_a_main_that_moves_every_time_fails(self):
        done = self.run_script("lists", MOVE_ON="licences", MOVE_MAIN="9", GENERATED_TRIES="2")
        self.assertEqual(done.returncode, 1)
        self.assertIn("::error::", done.stdout)
        self.assertEqual(self.calls().count("licences"), 2)

    def test_a_failed_task_fails_and_pushes_nothing(self):
        for part, task in (("lists", "licences"), ("lists", "fold-pending"), ("features", "features")):
            self.assertNotEqual(self.run_script(part, FAIL=task).returncode, 0, task)
        self.assertEqual(self.commits(), ["start"])

    def test_an_unknown_part_is_refused(self):
        for args in ([], ["all"]):
            self.assertEqual(self.run_script(*args).returncode, 2)
        self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
