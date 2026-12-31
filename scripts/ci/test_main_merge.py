#!/usr/bin/env python3
"""Self-test for main_merge.py. Run: python3 -I scripts/ci/test_main_merge.py (from the repo root).

Builds small throwaway git repositories; needs only git.
"""
import contextlib
import io
import os
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import main_merge  # noqa: E402


class Repo:
    def __init__(self, root):
        self.root = root
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "t@example.com")
        self.git("config", "user.name", "t")
        self.git("config", "commit.gpgsign", "false")
        # No background gc or maintenance: a detached `git gc --auto` writing into .git while
        # tearDown deletes the directory fails the test ("Directory not empty: '.git'").
        self.git("config", "gc.auto", "0")
        self.git("config", "maintenance.auto", "false")

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, capture_output=True, text=True, check=True).stdout.strip()

    def write(self, path, text):
        with open(os.path.join(self.root, path), "w") as f:
            f.write(text)

    def commit(self, msg, **files):
        for path, text in files.items():
            self.write(path, text)
        self.git("add", "-A")
        self.git("commit", "-q", "-m", msg)
        return self.git("rev-parse", "HEAD")


LINES = "".join(f"line {i}\n" for i in range(40))


class SamePullRequest(unittest.TestCase):
    def test_listed_pull_request_must_match(self):
        self.assertTrue(main_merge.same_pull_request({"pull_requests": [{"number": 7}]}, 7, "x/y", "b"))
        self.assertFalse(main_merge.same_pull_request({"pull_requests": [{"number": 8}]}, 7, "x/y", "b"))

    def test_fork_run_matches_by_head_repository_and_branch(self):
        run = {"pull_requests": [], "head_repository": {"full_name": "fork/solidcraft"}, "head_branch": "fix"}
        self.assertTrue(main_merge.same_pull_request(run, 7, "fork/solidcraft", "fix"))
        self.assertFalse(main_merge.same_pull_request(run, 7, "fork/solidcraft", "other"))
        self.assertFalse(main_merge.same_pull_request(run, 7, "someone/solidcraft", "fix"))


class MergeOfMain(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.r = Repo(self.tmp.name)
        self.r.commit("base", **{"a.txt": LINES, "b.txt": LINES})
        self.r.git("checkout", "-q", "-b", "pr")
        self.change = self.r.commit("pr change", **{"a.txt": LINES.replace("line 5\n", "line five\n")})
        self.cwd = os.getcwd()
        os.chdir(self.tmp.name)

    def tearDown(self):
        os.chdir(self.cwd)
        self.tmp.cleanup()

    def main_commit(self, **files):
        self.r.git("checkout", "-q", "main")
        sha = self.r.commit("main moves", **files)
        self.r.git("checkout", "-q", "pr")
        return sha

    def merge_main(self):
        self.r.git("merge", "-q", "--no-edit", "main")
        return self.r.git("rev-parse", "HEAD")

    def test_clean_merge_of_unrelated_main_change_is_carried(self):
        base = self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n")})
        head = self.merge_main()
        self.assertEqual(main_merge.merge_of_main(base, head), self.change)

    def test_treeless_blob_none_clone_matches_full_clone(self):
        base = self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n")})
        head = self.merge_main()
        want_merge = main_merge.merge_of_main(base, head)
        want_chain = main_merge.merge_chain(base, head)
        want_paths = main_merge.git("diff", "--no-renames", "--name-only", "-z", f"{base}...{head}")
        want_tree = main_merge.git("rev-parse", f"{head}^{{tree}}").strip()
        with tempfile.TemporaryDirectory() as td:
            origin = os.path.join(td, "origin.git")
            clone = os.path.join(td, "clone")
            subprocess.run(["git", "clone", "-q", "--bare", self.tmp.name, origin], check=True)
            subprocess.run(["git", "-C", origin, "config", "uploadpack.allowFilter", "true"], check=True)
            subprocess.run(
                ["git", "clone", "-q", "--filter=blob:none", f"file://{origin}", clone],
                check=True,
            )
            os.chdir(clone)
            try:
                self.assertEqual(main_merge.merge_of_main(base, head), want_merge)
                self.assertEqual(main_merge.merge_chain(base, head), want_chain)
                self.assertEqual(main_merge.git("diff", "--no-renames", "--name-only", "-z", f"{base}...{head}"), want_paths)
                self.assertEqual(main_merge.git("rev-parse", f"{head}^{{tree}}").strip(), want_tree)
            finally:
                os.chdir(self.tmp.name)

    def test_consecutive_merges_of_main_chain_back_to_the_change(self):
        self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n")})
        first = self.merge_main()
        base = self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n").replace("line 35\n", "line 35b\n")})
        head = self.merge_main()
        self.assertEqual(main_merge.merge_chain(base, head), [first, self.change])

    def test_chain_stops_at_an_ordinary_commit(self):
        self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n")})
        self.merge_main()
        later = self.r.commit("more work", **{"a.txt": LINES.replace("line 5\n", "line five\n").replace("line 20\n", "line twenty\n")})
        base = self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n").replace("line 35\n", "line 35b\n")})
        head = self.merge_main()
        self.assertEqual(main_merge.merge_chain(base, head), [later])

    def test_conflict_resolution_is_not_carried(self):
        base = self.main_commit(**{"a.txt": LINES.replace("line 5\n", "line 5 on main\n")})
        subprocess.run(["git", "merge", "-q", "main"], cwd=self.tmp.name, capture_output=True)
        self.r.write("a.txt", LINES.replace("line 5\n", "line five on both\n"))
        self.r.git("add", "-A")
        self.r.git("commit", "-q", "--no-edit")
        head = self.r.git("rev-parse", "HEAD")
        self.assertIsNone(main_merge.merge_of_main(base, head))

    def test_main_change_next_to_the_change_is_carried_when_git_merged_it(self):
        # Main edits a context line of the pull request's hunk: the patch differs, the merge is git's own.
        base = self.main_commit(**{"a.txt": LINES.replace("line 7\n", "line seven\n")})
        head = self.merge_main()
        self.assertEqual(main_merge.merge_of_main(base, head), self.change)

    def test_edit_added_to_such_a_merge_is_not_carried(self):
        base = self.main_commit(**{"a.txt": LINES.replace("line 7\n", "line seven\n")})
        self.r.git("merge", "-q", "--no-commit", "main")
        self.r.write("b.txt", LINES + "added in the merge\n")
        self.r.git("add", "-A")
        self.r.git("commit", "-q", "--no-edit")
        head = self.r.git("rev-parse", "HEAD")
        self.assertIsNone(main_merge.merge_of_main(base, head))

    def test_whitespace_change_in_the_change_is_not_carried(self):
        # A conflict resolution that only respaces the change's own line still changes the change.
        base = self.main_commit(**{"a.txt": LINES.replace("line 5\n", "line 5 on main\n")})
        subprocess.run(["git", "merge", "-q", "main"], cwd=self.tmp.name, capture_output=True)
        self.r.write("a.txt", LINES.replace("line 5\n", "line  five\n"))
        self.r.git("add", "-A")
        self.r.git("commit", "-q", "--no-edit")
        head = self.r.git("rev-parse", "HEAD")
        self.assertIsNone(main_merge.merge_of_main(base, head))

    def test_ordinary_commit_is_not_carried(self):
        head = self.r.commit("more", **{"a.txt": LINES.replace("line 5\n", "line 5b\n")})
        base = self.r.git("rev-parse", "main")
        self.assertIsNone(main_merge.merge_of_main(base, head))

    def test_merge_of_another_branch_is_not_carried(self):
        base = self.r.git("rev-parse", "main")
        self.r.git("checkout", "-q", "-b", "other", "main")
        self.r.commit("other work", **{"c.txt": "x\n"})
        self.r.git("checkout", "-q", "pr")
        self.r.git("merge", "-q", "--no-edit", "other")
        head = self.r.git("rev-parse", "HEAD")
        self.assertIsNone(main_merge.merge_of_main(base, head))

    def test_change_with_empty_diff_is_not_carried(self):
        self.r.git("checkout", "-q", "-b", "empty", "main")
        base = self.main_commit(**{"b.txt": LINES.replace("line 30\n", "line thirty\n")})
        self.r.git("checkout", "-q", "empty")
        self.r.git("merge", "-q", "--no-ff", "--no-edit", "main")
        head = self.r.git("rev-parse", "HEAD")
        self.assertIsNone(main_merge.merge_of_main(base, head))



class Reuse(unittest.TestCase):
    """The same commit, the same tree or this run's previous attempt that passed is carried."""

    def setUp(self):
        self.calls = []
        self.real_get = main_merge.get

    def tearDown(self):
        main_merge.get = self.real_get

    def fake(self, answers):
        def get(url, token):
            self.calls.append(url)
            for key, value in answers.items():
                if key in url:
                    return value
            return {}
        main_merge.get = get

    def test_previous_attempt_that_passed_with_shards(self):
        self.fake({"attempts/1/jobs": {"jobs": [{"name": "Native Linux tests", "conclusion": "success"}]},
                   "attempts/1": {"conclusion": "success", "html_url": "u1"}})
        self.assertEqual(main_merge.previous_attempt("o/r", "9", 2, "t"), "u1")

    def test_previous_attempt_that_failed_or_first_attempt(self):
        self.fake({"attempts/1": {"conclusion": "failure", "html_url": "u1"}})
        self.assertEqual(main_merge.previous_attempt("o/r", "9", 2, "t"), "")
        self.assertEqual(main_merge.previous_attempt("o/r", "9", 1, "t"), "")

    def test_previous_attempt_without_shards_is_not_carried(self):
        self.fake({"attempts/1/jobs": {"jobs": [{"name": "ci", "conclusion": "success"}]},
                   "attempts/1": {"conclusion": "success", "html_url": "u1"}})
        self.assertEqual(main_merge.previous_attempt("o/r", "9", 2, "t"), "")

    def test_same_commit_needs_this_pull_request_and_shards(self):
        run = {"id": 5, "pull_requests": [{"number": 7}], "html_url": "u5"}
        self.fake({"/jobs": {"jobs": [{"name": "Native Linux tests", "conclusion": "success"}]},
                   "runs?head_sha=abc": {"workflow_runs": [run]}})
        self.assertEqual(main_merge.passing_run("o/r", "abc", "t", 7, "o/r", "b"), "u5")
        self.assertEqual(main_merge.passing_run("o/r", "abc", "t", 8, "o/r", "b"), "")

    def test_a_run_with_clippy_alone_is_linted_but_not_carried(self):
        run = {"id": 5, "pull_requests": [{"number": 7}], "html_url": "u5"}
        self.fake({"/jobs": {"jobs": [{"name": "Native Linux Clippy", "conclusion": "success"},
                                      {"name": "Native Linux Clippy (queue and main)", "conclusion": "skipped"},
                                      {"name": "Native Linux tests", "conclusion": "skipped"}]},
                   "runs?head_sha=abc": {"workflow_runs": [run]}})
        self.assertEqual(main_merge.passing_run("o/r", "abc", "t", 7, "o/r", "b", main_merge.LINT_JOB), "u5")
        self.assertEqual(main_merge.passing_run("o/r", "abc", "t", 7, "o/r", "b"), "")

    def carried(self, *flags):
        """What main() prints for head `new`, whose files are those of `old`."""
        real = main_merge.git, main_merge.merge_chain, sys.argv, os.environ.get("GH_TOKEN")
        main_merge.git = lambda *a: "tree\n"
        main_merge.merge_chain = lambda base, head: self.chain
        sys.argv = ["main_merge.py", "--base", "b", "--head", "new", "--repo", "o/r", "--pr", "7", "--head-repo", "o/r", "--head-ref", "x", *flags]
        os.environ["GH_TOKEN"] = "t"
        out = io.StringIO()
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
                main_merge.main()
        finally:
            main_merge.git, main_merge.merge_chain, sys.argv = real[:3]
            os.environ.pop("GH_TOKEN") if real[3] is None else os.environ.update(GH_TOKEN=real[3])
        return out.getvalue().strip()

    def test_full_ci_carries_the_same_commit_and_a_clean_merge_but_not_another_commit_with_the_same_files(self):
        run = {"id": 5, "pull_requests": [{"number": 7}], "html_url": "u5", "head_sha": "old"}
        jobs = {"jobs": [{"name": "Native Linux tests", "conclusion": "success"}]}
        self.chain = []
        # this very commit passed
        self.fake({"/jobs": jobs, "runs?head_sha=new": {"workflow_runs": [run]}})
        self.assertEqual(self.carried("--full-ci"), "carried=u5")
        # it merges main into a commit that passed
        self.chain = ["old"]
        self.fake({"/jobs": jobs, "runs?head_sha=old": {"workflow_runs": [run]}})
        self.assertEqual(self.carried("--full-ci"), "carried=u5")
        # another commit with the same files passed: a push carries it, full-ci does not
        self.chain = []
        self.fake({"/jobs": jobs, "runs?head_sha=old": {"workflow_runs": [run]}, "runs?branch=x": {"workflow_runs": [run]}})
        self.assertEqual(self.carried(), "carried=u5")
        self.assertEqual(self.carried("--full-ci"), "carried=")

    def merged_head(self, clippy, conclusion="success"):
        """A merge of main into `old`, which passed in full; the merge's own run had `clippy` and no tests."""
        old = {"id": 5, "pull_requests": [{"number": 7}], "html_url": "u5"}
        new = {"id": 6, "pull_requests": [{"number": 7}], "html_url": "u6", "conclusion": conclusion}
        own = {"jobs": [{"name": "Native Linux Clippy", "conclusion": clippy},
                        {"name": "Native Linux Clippy (queue and main)", "conclusion": "skipped"}, {"name": "Native Linux tests", "conclusion": "skipped"}]}
        self.chain = ["old"]
        def get(url, token):
            if "runs/6/jobs" in url:
                return own
            if "runs/5/jobs" in url:
                return {"jobs": [{"name": "Native Linux tests", "conclusion": "success"}]}
            if "head_sha=old" in url:
                return {"workflow_runs": [old]}
            if "head_sha=new" in url and (conclusion == "success" or "status=success" not in url):
                return {"workflow_runs": [new]}
            return {}
        main_merge.get = get

    def test_full_ci_on_a_merge_that_carried_at_the_push_carries_again(self):
        self.merged_head(clippy="skipped")
        self.assertEqual(self.carried("--full-ci"), "carried=u5")

    def test_full_ci_runs_a_merge_with_fast_checks_of_its_own(self):
        # checks:refresh was added, or the push could not read the earlier pass (an API error, see below):
        # either way Clippy passed on the merge itself and its tests were skipped.
        self.merged_head(clippy="success")
        self.assertEqual(self.carried("--full-ci"), "again=u5\ncarried=")
        self.assertEqual(self.carried(), "carried=u5")
        # also when another job of that run failed
        self.merged_head(clippy="success", conclusion="failure")
        self.assertEqual(self.carried("--full-ci"), "again=u5\ncarried=")
        # no earlier pass: an ordinary first full run, nothing to count
        self.chain = []
        self.assertEqual(self.carried("--full-ci"), "carried=")

    def test_an_api_error_carries_nothing(self):
        self.chain = ["old"]
        def get(url, token):
            raise OSError("HTTP Error 502")
        main_merge.get = get
        self.assertEqual(self.carried(), "carried=")
        self.assertEqual(self.carried("--full-ci"), "carried=")


if __name__ == "__main__":
    unittest.main()
