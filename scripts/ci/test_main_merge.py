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
import time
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


class OwnLines(unittest.TestCase):
    """A join that git could not make by itself carries for an app change whose own lines are the same."""

    # The conflict of a real join (#45182 at 9bbe7851a0, 2026-12-31): the pull request changes one line, main the lines under it.
    BEFORE = """\
impl Other {
    fn turn(app: &mut App) {
        spin(app);
    }
}

impl View {
    fn turn(app: &mut App) {
        if let Some(queued) = app.viewport.device_motion.take() {
            let before = app.cam;
            let lock = app.preferences.space_mouse_horizon_lock;
            let (free, fov) = (app.preferences.navigation.free_orbit, app.view_fov());
            with_fov(&mut app.cam, fov, |cam| device_camera(cam, queued.motion, height, turn, free, lock, anchor, pivot));
            app.cam = crate::view_angles::keep_locked(app, before, app.cam);
        }
    }

    fn rest(app: &mut App) {
        app.viewport.device_turning = false;
    }
}
"""
    OLD = "(app.preferences.navigation.free_orbit, app.view_fov())"
    NEW = "(device_free_orbit(&app.preferences), app.view_fov())"
    MAIN = ("            with_fov(&mut app.cam, fov, |cam| device_camera(cam, queued.motion, height, turn, free, lock, anchor, pivot));\n",
            "            let held = AXES.into_iter().any(|axis| crate::view_angles::locked_angle(app, axis));\n"
            "            with_fov(&mut app.cam, fov, |cam| device_camera_held(cam, queued.motion, height, turn, free, lock, held, anchor, pivot));\n")
    REST = "        app.viewport.device_turning = false;\n"
    ADDED = "        app.viewport.device_seen = true;\n"

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.r = Repo(self.tmp.name)
        self.cwd = os.getcwd()
        os.chdir(self.tmp.name)

    def tearDown(self):
        os.chdir(self.cwd)
        self.tmp.cleanup()

    def join(self, resolve=lambda text: text, path="view.rs", own=lambda text: text, **extra):
        """(base, change, head): the pull request changes OLD to NEW and adds ADDED, main changes MAIN, and the join by hand is
        `resolve` of both together; `own` cuts the change down, `extra` are files the join writes besides."""
        self.r.commit("base", **{path: self.BEFORE, "b.txt": LINES})
        self.r.git("checkout", "-q", "-b", "pr")
        both = self.BEFORE.replace(self.OLD, self.NEW).replace(self.REST, self.REST + self.ADDED)
        change = self.r.commit("pr change", **{path: own(both)})
        self.r.git("checkout", "-q", "main")
        base = self.r.commit("main moves", **{path: self.BEFORE.replace(*self.MAIN)})
        self.r.git("checkout", "-q", "pr")
        merge = subprocess.run(["git", "merge", "-q", "main"], cwd=self.tmp.name, capture_output=True)
        self.assertNotEqual(merge.returncode, 0, "the join must be one git can't make by itself")
        head = self.r.commit("join", **{path: resolve(both.replace(*self.MAIN)), **extra})
        return base, change, head

    def test_a_real_join_with_the_same_own_lines_is_carried_and_said(self):
        base, change, head = self.join()
        self.assertEqual(main_merge.merge_kind(base, head), (change, True))
        self.assertEqual(main_merge.merge_chain(base, head), [change])

    def test_a_line_moved_to_another_function_is_not_carried(self):
        base, _, head = self.join(lambda t: t.replace(self.ADDED, "").replace("        spin(app);\n", "        spin(app);\n" + self.ADDED))
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_a_line_moved_to_a_function_of_the_same_name_is_not_carried(self):
        # git's heading is `fn turn(app: &mut App) {` in both places, the `impl` around it is not the same.
        self.REST = "        if let Some(queued) = app.viewport.device_motion.take() {\n"
        self.BEFORE = self.BEFORE.replace("        spin(app);\n", "        spin(app);\n" + self.REST + "        }\n")
        moved = self.REST + self.ADDED
        def resolve(text):
            first, second = text.index(moved), text.rindex(moved)
            self.assertNotEqual(first, second)
            return text[:second] + self.REST + text[second + len(moved):]
        def own(text):
            return text[:text.index(moved)] + self.REST + text[text.index(moved) + len(moved):]
        base, change, head = self.join(resolve, own=own)
        self.assertEqual(self.r.git("diff", "--name-only", change, head), "view.rs")
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_a_dropped_line_is_not_carried(self):
        base, _, head = self.join(lambda t: t.replace(self.ADDED, ""))
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_a_line_added_by_hand_is_not_carried(self):
        base, _, head = self.join(lambda t: t.replace("        spin(app);\n", "        spin(app);\n        spin(app);\n"))
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_a_line_added_by_hand_in_another_file_is_not_carried(self):
        base, _, head = self.join(**{"b.txt": LINES + "added in the join\n"})
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_main_s_line_undone_in_the_join_is_not_carried(self):
        base, _, head = self.join(lambda t: t.replace("            let held = AXES.into_iter().any(|axis| crate::view_angles::locked_angle(app, axis));\n", ""))
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_the_change_s_lines_in_another_order_are_not_carried(self):
        two = "        app.viewport.device_seen = true;\n        app.viewport.device_left = false;\n"
        self.ADDED = two
        base, _, head = self.join(lambda t: t.replace(two, "".join(reversed(two.splitlines(True)))))
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    def test_kernel_dependencies_and_ci_keep_the_strict_rule(self):
        for path in ("solidcore/crates/a/src/lib.rs", "Cargo.lock", "solidcore/Cargo.lock", ".github/workflows/ci.yml", "scripts/ci/x.py", "xtask/src/main.rs",
                     ".config/nextest.toml", ".cargo/config.toml", "rust-toolchain.toml", "Cargo.toml", "crates/engine/Cargo.toml", "crates/engine/build.rs",
                     "crates/kernel-solidcore/src/body.rs", "crates/kernel/src/modelling.rs", "crates/kernel-api/src/lib.rs", "crates/smlib/src/lib.rs",
                     "vendor/winit/src/lib.rs"):
            self.assertTrue(main_merge.STRICT.search(path), path)
        for path in ("crates/engine/src/cmd/kernel.rs", "crates/ui-egui/src/navigation.rs", "docs/control-protocol.md", "crates/engine/src/rebuild.rs"):
            self.assertFalse(main_merge.STRICT.search(path), path)
        os.makedirs("crates/kernel-solidcore/src")
        base, _, head = self.join(path="crates/kernel-solidcore/src/view.rs")
        self.assertEqual(main_merge.merge_kind(base, head), (None, False))

    PAD = [f"let p{i} = {i};" for i in range(6)]

    @staticmethod
    def function(*lines):
        return "impl View {\n    fn go(&mut self) {\n" + "".join(f"        {line}\n" for line in lines) + "    }\n}\n"

    def by_hand(self, before, changed, main, joined, path="view.rs"):
        """merge_kind of a join by hand to `joined`, and the change it could carry."""
        self.r.commit("base", **{path: before})
        self.r.git("checkout", "-q", "-b", "pr")
        change = self.r.commit("pr change", **{path: changed})
        self.r.git("checkout", "-q", "main")
        base = self.r.commit("main moves", **{path: main})
        self.r.git("checkout", "-q", "pr")
        subprocess.run(["git", "merge", "-q", "--no-commit", "main"], cwd=self.tmp.name, capture_output=True)
        head = self.r.commit("join", **{path: joined})
        self.assertEqual(self.r.git("rev-parse", f"{head}^2"), base)
        return main_merge.merge_kind(base, head), change

    def clamped(self, *joined):
        before = self.function("let mut x = get();", "use_it(x);", *self.PAD, "last(x);")
        changed = self.function("let mut x = get();", "x = clamp(x);", "use_it(x);", *self.PAD, "last(x);")
        main = self.function("let mut x = get2();", "use_it(x);", *self.PAD, "last(x);")
        return self.by_hand(before, changed, main, self.function(*joined))

    def test_the_change_in_its_place_is_carried(self):
        kind, change = self.clamped("let mut x = get2();", "x = clamp(x);", "use_it(x);", *self.PAD, "last(x);")
        self.assertEqual(kind, (change, True))

    def test_a_line_moved_below_its_use_in_the_same_function_is_not_carried(self):
        kind, _ = self.clamped("let mut x = get2();", "use_it(x);", *self.PAD, "x = clamp(x);", "last(x);")
        self.assertEqual(kind, (None, False))

    def test_a_line_with_another_indent_is_not_carried(self):
        kind, _ = self.clamped("let mut x = get2();", "    x = clamp(x);", "use_it(x);", *self.PAD, "last(x);")
        self.assertEqual(kind, (None, False))

    def test_a_line_moved_to_another_match_arm_is_not_carried(self):
        def arms(first, second):
            return self.function("match k {", "    A => {", *(f"        {x}" for x in first), "    }", "    B => {", *(f"        {x}" for x in second), "    }", "}")
        kind, _ = self.by_hand(arms(["f();"], ["g();"]), arms(["f();", "n += 1;"], ["g();"]), arms(["f2();"], ["g();"]), arms(["f2();"], ["g();", "n += 1;"]))
        self.assertEqual(kind, (None, False))

    def test_removing_the_other_of_two_equal_lines_is_not_carried(self):
        f = self.function
        kind, _ = self.by_hand(f("lock();", "a();", *self.PAD, "lock();", "z();"), f("a();", *self.PAD, "lock();", "z();"),
                               f("lock();", "a2();", *self.PAD, "lock();", "z();"), f("lock();", "a2();", *self.PAD, "z();"))
        self.assertEqual(kind, (None, False))

    def test_a_json_key_moved_to_another_object_is_not_carried(self):
        def objects(first, second):
            return '{\n  "a": {\n' + first + '  },\n  "b": {\n' + second + "  }\n}\n"
        one, three, added = '    "k": 1\n', '    "k": 3\n', '    "n": 2,\n'
        kind, _ = self.by_hand(objects(one, one), objects(added + one, one), objects(three, one), objects(three, added + one), path="view.json")
        self.assertEqual(kind, (None, False))

    def test_a_function_put_between_main_s_attribute_and_its_test_is_not_carried(self):
        above, test, new = "fn a() {\n    one();\n}\n\n", "fn t() {\n    two();\n}\n", "fn n() {\n    three();\n}\n\n"
        kind, _ = self.by_hand(above + "#[test]\n" + test, above + new + "#[test]\n" + test, above + "// main\n#[test]\n" + test,
                               above + "// main\n#[test]\n" + new + test)
        self.assertEqual(kind, (None, False))

    A, Z = "fn a() {\n    one();\n}\n\n", "fn z() {\n    nine();\n}\n"
    FUNCTION, TEST = "fn n() {\n    three();\n}\n\n", "fn t() {\n    two();\n}\n\n"

    def between(self, new, main, joined):
        """Whether it carries by its own lines when the change adds `new` and main adds `main` at the same place, joined by hand to `joined`."""
        kind, change = self.by_hand(self.A + self.Z, self.A + new + self.Z, self.A + main + self.Z, self.A + joined + self.Z)
        self.assertIn(kind, ((change, True), (None, False)), "git must not be able to make this join by itself")
        return kind[1]

    def test_a_function_beside_main_s_new_test_is_carried(self):
        self.assertTrue(self.between(self.FUNCTION, "#[test]\n" + self.TEST, self.FUNCTION + "#[test]\n" + self.TEST))

    def test_a_function_put_under_main_s_new_attribute_in_a_conflict_is_not_carried(self):
        self.assertFalse(self.between(self.FUNCTION, "#[test]\n" + self.TEST, "#[test]\n" + self.FUNCTION + self.TEST))

    def test_nor_under_an_attribute_over_several_lines_or_a_comment(self):
        for end in ("))]\n// Main says why.\n", "))] // Main says why.\n", "))] /* why */\n", '), reason = "a // b")]\n', '), reason = "see # 4")]\n'):
            with self.subTest(end):
                self.tearDown()
                self.setUp()
                attribute = '#[cfg(any(\n    unix,\n    feature = "a"\n' + end
                self.assertFalse(self.between(self.FUNCTION, attribute + self.TEST, attribute + self.FUNCTION + self.TEST))

    def renamed(self, heading, other="Other"):
        """The change edits a line of a method, main the line under it and the name (View) of the `impl` around: does the join carry?"""
        def text(name, own, main):
            return heading.replace("View", name) + f"    fn go(&self) {{\n        a();\n        {own}();\n        {main}();\n        z();\n    }}\n}}\n"
        kind, change = self.by_hand(text("View", "own_old", "call"), text("View", "own_new", "call"), text(other, "own_old", "call2"), text(other, "own_new", "call2"))
        self.assertIn(kind, ((change, True), (None, False)))
        return kind[1]

    def test_a_method_whose_impl_main_renamed_is_not_carried(self):
        for heading in ("impl View {\n", "impl<T> View<T>\nwhere\n    T: Copy,\n{\n", "impl<T> View<T> where T: Copy\n{\n", "impl<\n    T: Copy,\n> View<T>\n{\n",
                        "impl Turn\n    for View\n{ // why\n"):
            with self.subTest(heading):
                self.tearDown()
                self.setUp()
                self.assertFalse(self.renamed(heading))

    def test_a_macro_main_renamed_is_not_carried(self):
        self.assertFalse(self.renamed("macro_rules! View {\n"))

    def test_a_macro_of_the_same_name_is_carried(self):
        self.assertTrue(self.renamed("macro_rules! View {\n", other="View"))

    def test_text_at_the_margin_inside_the_impl_is_not_carried(self):
        for text in ("// old code\n", '    const S: &str = r#"\nSOLID a\n"#;\n'):
            with self.subTest(text):
                self.tearDown()
                self.setUp()
                self.assertFalse(self.renamed("impl View {\n" + text))

    def test_a_heading_over_several_lines_that_is_the_same_is_carried(self):
        heading = "impl<T> View<T>\nwhere\n    T: Copy,\n{\n"
        def text(own, main):
            return heading + f"    fn go(\n        &self,\n    ) {{\n        a();\n        {own}();\n        {main}();\n    }}\n}}\n"
        kind, change = self.by_hand(text("old", "call"), text("new", "call"), text("old", "call2"), text("new", "call2"))
        self.assertEqual(kind, (change, True))

    def test_the_text_of_a_conflict_marker_in_a_file_is_no_conflict(self):
        def text(*lines):
            return 'const A: &str = r#"\n<<<<<<< a\n"#;\n' + self.function(*lines) + 'const B: &str = r#"\n>>>>>>> b\n"#;\n'
        own, use, last = "x = clamp(x);", "use_it(x);", "last(x);"
        # git makes the join by itself, and the line is moved below its use.
        kind, _ = self.by_hand(text(use, *self.PAD, last), text(own, use, *self.PAD, last), text(use, *self.PAD, last) + "// main\n",
                               text(use, *self.PAD, own, last) + "// main\n")
        self.assertEqual(kind, (None, False))
        # git leaves a conflict further down, and the line is moved out of it, up to where only the text of the marker stands above.
        self.tearDown()
        self.setUp()
        kind, _ = self.by_hand(text(use, *self.PAD, "get();", last), text(use, *self.PAD, "get();", own, last), text(use, *self.PAD, "get2();", last),
                               text(own, use, *self.PAD, "get2();", last))
        self.assertEqual(kind, (None, False))

    def test_the_change_s_attribute_put_over_main_s_new_test_is_not_carried(self):
        # `#[cfg(unix)]` was meant for z. Over main's test it would switch that one off elsewhere.
        self.assertFalse(self.between("#[cfg(unix)]\n", "#[test]\n" + self.TEST, "#[cfg(unix)]\n#[test]\n" + self.TEST))

    def test_the_change_s_attribute_kept_on_its_function_is_carried(self):
        self.assertTrue(self.between("#[cfg(unix)]\n", "static M: u8 = 1;\n", "static M: u8 = 1;\n#[cfg(unix)]\n"))

    def test_what_an_attribute_belongs_to(self):
        lines = ["#[ignore]", "", "// why", "#[cfg(any(", '    feature = "a)",', "))]", "@decorator", "*x = 1;"]
        self.assertEqual(main_merge.code_below(lines, 1), "*x = 1;")
        self.assertIsNone(main_merge.code_below(lines, 8))
        self.assertEqual(main_merge.attribute_above(lines, 3), "#[ignore]")
        self.assertEqual(main_merge.attribute_above(lines, 6), "))]")
        self.assertIsNone(main_merge.attribute_above(lines, 8))

    def test_a_join_edited_by_hand_under_a_clean_merge_stops_the_chain(self):
        base, _, middle = self.join(lambda t: t.replace("        spin(app);\n", "        spin(app);\n        spin(app);\n"))
        self.r.git("checkout", "-q", "main")
        newer = self.r.commit("main moves again", **{"b.txt": LINES + "more\n"})
        self.r.git("checkout", "-q", "pr")
        self.r.git("merge", "-q", "--no-edit", "main")
        self.assertEqual(main_merge.merge_chain(newer, self.r.git("rev-parse", "HEAD")), [middle])

    def test_a_file_with_very_many_edits_is_not_compared(self):
        real = main_merge.MAX_BLOCKS
        try:
            main_merge.MAX_BLOCKS = 1
            base, _, head = self.join()
            self.assertEqual(main_merge.merge_kind(base, head), (None, False))
        finally:
            main_merge.MAX_BLOCKS = real

    def test_a_merge_of_another_branch_is_not_carried(self):
        base, change, head = self.join()
        self.assertEqual(main_merge.merge_kind(self.r.git("merge-base", base, change), head), (None, False))


class Reuse(unittest.TestCase):
    """The same commit, the same tree or this run's previous attempt that passed is carried."""

    def setUp(self):
        self.calls = []
        self.real = main_merge.get, main_merge.recent_main
        main_merge.recent_main = lambda repo, run, jobs, token: run.get("html_url") not in self.old
        self.old = ()

    def tearDown(self):
        main_merge.get, main_merge.recent_main = self.real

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

    def test_a_run_with_an_old_main_is_not_carried(self):
        run = {"id": 5, "pull_requests": [{"number": 7}], "html_url": "u5"}
        jobs = {"jobs": [{"name": "Native Linux tests", "conclusion": "success"}]}
        self.fake({"attempts/1/jobs": jobs, "attempts/1": {"conclusion": "success", "html_url": "u5"},
                   "/jobs": jobs, "runs?head_sha=old": {"workflow_runs": [run]}})
        self.chain = ["old"]
        self.assertEqual(self.carried(), "carried=u5")
        self.old = ("u5",)
        self.assertEqual(main_merge.previous_attempt("o/r", "9", 2, "t"), "")
        self.assertEqual(main_merge.passing_run("o/r", "old", "t", 7, "o/r", "b"), "")
        self.assertEqual(self.carried(), "carried=")
        self.assertEqual(self.carried("--full-ci"), "carried=")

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

    def test_a_join_carried_by_its_own_lines_is_told_apart(self):
        self.merged_head(clippy="skipped")
        real = main_merge.merge_kind
        try:
            main_merge.merge_kind = lambda base, head: ("old", True)
            self.assertEqual(self.carried(), "joined=old\ncarried=u5")
            self.assertEqual(self.carried("--full-ci"), "joined=old\ncarried=u5")
            # checks of its own on the join: the tests are due, as after any other merge
            self.merged_head(clippy="success")
            self.assertEqual(self.carried("--full-ci"), "again=u5\ncarried=")
            # nothing passed before it
            self.fake({})
            self.assertEqual(self.carried(), "carried=")
            main_merge.merge_kind = lambda base, head: ("old", False)
            self.merged_head(clippy="skipped")
            self.assertEqual(self.carried(), "carried=u5")
        finally:
            main_merge.merge_kind = real

    def test_an_api_error_carries_nothing(self):
        self.chain = ["old"]
        def get(url, token):
            raise OSError("HTTP Error 502")
        main_merge.get = get
        self.assertEqual(self.carried(), "carried=")
        self.assertEqual(self.carried("--full-ci"), "carried=")


class RecentMain(unittest.TestCase):
    """A run counts by the age of the main its head was merged into, as its checkout logged it."""
    HEAD, MAIN = "a" * 40, "b" * 40
    JOBS = [{"name": "Repository checks", "id": 1}, {"name": "Select checks", "id": 2}]

    def ask(self, hours=1, log=None, jobs=JOBS, head=HEAD):
        log = f"2027-01-01T10:00:00.1Z HEAD is now at 1234abc Merge {self.HEAD} into {self.MAIN}\n" if log is None else log
        real, asked = (main_merge.get_text, main_merge.landed_at), []
        main_merge.get_text = lambda url, token: asked.append(url) or "2027-01-01T09:59:59.1Z Fetching\r\n" + log
        main_merge.landed_at = lambda repo, sha, token: time.time() - hours * 3600 if sha == self.MAIN else 1 / 0
        try:
            with contextlib.redirect_stderr(io.StringIO()):
                return main_merge.recent_main("o/r", {"html_url": "u", "head_sha": head}, jobs, "t"), asked
        finally:
            main_merge.get_text, main_merge.landed_at = real

    def test_the_age_is_that_of_the_main_it_was_tested_with(self):
        self.assertEqual(self.ask(71), (True, [main_merge.API + "/repos/o/r/actions/jobs/2/logs"]))
        self.assertFalse(self.ask(73)[0])

    def test_a_log_that_does_not_say_it_does_not_count(self):
        line = f"HEAD is now at 1234abc Merge {self.HEAD} into {self.MAIN}"
        self.assertTrue(self.ask(log=f"2027-01-01T10:00:00.1Z {line}\r\n")[0])
        for log in ("", f"2027-01-01T10:00:00.1Z echo {line}\n", f"2027-01-01T10:00:00.1Z {line} and more\n"):
            self.assertFalse(self.ask(log=log)[0], log)
        self.assertFalse(self.ask(head="c" * 40)[0])
        self.assertFalse(self.ask(jobs=self.JOBS[:1])[0])

    def test_the_landing_time_from_the_clone_or_the_api(self):
        real = main_merge.git, main_merge.get
        try:
            main_merge.git = lambda *a: "1798797600\n"
            self.assertEqual(main_merge.landed_at("o/r", self.MAIN, "t"), 1798797600)
            def missing(*a):
                raise subprocess.CalledProcessError(128, a)
            main_merge.git = missing
            main_merge.get = lambda url, token: {"commit": {"committer": {"date": "2027-01-01T10:00:00Z"}}}
            self.assertEqual(main_merge.landed_at("o/r", self.MAIN, "t"), 1798797600)
        finally:
            main_merge.git, main_merge.get = real


if __name__ == "__main__":
    unittest.main()
