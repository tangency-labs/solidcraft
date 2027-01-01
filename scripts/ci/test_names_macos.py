#!/usr/bin/env python3
"""Self-test for names_macos.sh. Run: python3 -I scripts/ci/test_names_macos.py (from the repo root).

Builds a small throwaway git repository; needs only git and bash.
"""
import os
import subprocess
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "names_macos.sh")
APP = "crates/app/src/lib.rs"
MAC = "crates/app/src/titlebar_macos.rs"
LOCK = """version = 4

[[package]]
name = "objc2"
version = "0.6.0"

[[package]]
name = "serde"
version = "1.0.0"
"""
FILES = {
    APP: "pub fn a() {}\n",
    MAC: "pub fn bar() {}\n",
    "crates/app/Cargo.toml": '[package]\nname = "app"\n',
    "crates/app/tests/window.rs": "fn t() {}\n",
    "vendor/winit/src/platform_impl/macos/view.rs": "pub fn v() {}\n",
    "docs/build.md": "Build\n",
    "Cargo.lock": LOCK,
}


class NamesMacos(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = tmp.name
        self.git("init", "-q", "-b", "main")
        for k, v in (("user.email", "t@example.com"), ("user.name", "t"), ("commit.gpgsign", "false"), ("gc.auto", "0")):
            self.git("config", k, v)
        for path, text in FILES.items():
            self.write(path, text)
        self.base = self.commit()

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.root, capture_output=True, text=True, check=True).stdout.strip()

    def write(self, path, text):
        p = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "x")
        return self.git("rev-parse", "HEAD")

    def exit_code(self, base, head):
        run = subprocess.run(["bash", SCRIPT, base, head], cwd=self.root, capture_output=True, text=True)
        self.assertIn(run.returncode, (0, 1), run.stderr)
        return run.returncode

    def check(self, changes, on_a_mac):
        self.git("reset", "-q", "--hard", self.base)
        for path, text in changes.items():
            self.write(path, text)
        self.assertEqual(self.exit_code(self.base, self.commit()), 0 if on_a_mac else 1, changes.keys())

    def test_changes_the_mac_compiles(self):
        for changes in (
            {MAC: "// note\npub fn bar() {}\n"},
            {"vendor/winit/src/platform_impl/macos/view.rs": "pub fn w() {}\n"},
            {"crates/app/src/macos/mod.rs": "pub fn new() {}\n"},
            {APP: '#[cfg(target_os = "macos")]\npub fn a() {}\n'},
            {APP: '#[cfg(target_os="macos")]\npub fn a() {}\n'},
            {APP: '#[cfg(target_vendor="apple")]\npub fn a() {}\n'},
            {"crates/hit-tests/src/lib.rs": '#[cfg(target_os = "macos")]\npub fn a() {}\n'},
            {APP: "use objc2_app_kit::NSWindow;\npub fn a() {}\n"},
            {"crates/app/Cargo.toml": FILES["crates/app/Cargo.toml"] + '[dependencies]\ncore-foundation = "0.10"\n'},
            {"Cargo.lock": LOCK.replace("0.6.0", "0.6.1")},
        ):
            with self.subTest(files=list(changes)):
                self.check(changes, True)

    def test_a_deleted_or_renamed_macos_file_counts(self):
        self.git("mv", MAC, "crates/app/src/titlebar.rs")
        self.assertEqual(self.exit_code(self.base, self.commit()), 0)

    def test_other_changes_need_no_mac(self):
        for changes in (
            {APP: "pub fn b() {}\n"},
            {"docs/build.md": 'On a Mac, `target_os = "macos"`\n'},
            {"crates/app/tests/window.rs": '#[cfg(target_os = "macos")]\nfn t() {}\n'},
            {"crates/app/src/window_tests.rs": '#[cfg(target_os = "macos")]\nfn t() {}\n'},
            {"crates/app/src/tests.rs": '#[cfg(target_os = "macos")]\nfn t() {}\n'},
            {"Cargo.lock": LOCK.replace("1.0.0", "1.0.1")},
        ):
            with self.subTest(files=list(changes)):
                self.check(changes, False)

    def test_a_large_diff_is_read_to_the_end(self):
        filler = "".join(f"pub fn f{i}() {{}}\n" for i in range(20000))
        self.check({APP: "use objc2::rc::Retained;\n" + filler}, True)
        self.check({APP: filler}, False)

    def test_a_base_that_cannot_be_read_is_checked(self):
        self.assertEqual(self.exit_code("0" * 40, self.base), 0)


if __name__ == "__main__":
    unittest.main()
