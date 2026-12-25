#!/usr/bin/env python3
"""Self-test for affected.py. Run: python3 -I scripts/ci/test_affected.py (from the repo root).

Uses a small synthetic workspace, then the real one (`cargo metadata --no-deps`).
"""
import copy
import os
import re
import shutil
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import affected  # noqa: E402

R = "/ws"


def pkg(name, dir_, deps=()):
    return {
        "name": name,
        "manifest_path": f"{R}/{dir_}/Cargo.toml",
        "dependencies": [{"name": d, "path": f"{R}/{p}"} for d, p in deps] + [{"name": "serde"}],
    }


SYNTH = {
    "workspace_root": R,
    "packages": [
        pkg("base", "crates/base"),
        pkg("mid", "crates/mid", [("base", "crates/base")]),
        pkg("top", "apps/top", [("mid", "crates/mid")]),
        pkg("alone", "crates/alone"),
    ],
}


def windows_metadata(root):
    meta = copy.deepcopy(SYNTH)
    meta["workspace_root"] = root
    prefix = root.rstrip("\\/")
    for p in meta["packages"]:
        p["manifest_path"] = prefix + "\\" + p["manifest_path"][len(R) + 1:]
        for d in p["dependencies"]:
            if "path" in d:
                d["path"] = prefix.replace("\\", "/") + "/" + d["path"][len(R) + 1:].replace("/", "\\")
    return meta


class Synthetic(unittest.TestCase):
    def test_leaf_selects_only_itself(self):
        self.assertEqual(affected.select(SYNTH, ["apps/top/src/main.rs"]), (False, ["top"]))

    def test_reverse_dependencies_are_added(self):
        self.assertEqual(affected.select(SYNTH, ["crates/base/src/lib.rs"]), (False, ["base", "mid", "top"]))

    def test_owners_leave_out_the_dependents(self):
        self.assertEqual(affected.owners(SYNTH, ["crates/base/src/lib.rs", "docs/x.md"]), (False, {"base"}))
        self.assertEqual(affected.owners(SYNTH, ["Cargo.lock", "crates/base/src/lib.rs"]), (True, {"base"}))
        self.assertEqual(affected.select(SYNTH, ["Cargo.lock", "crates/base/src/lib.rs"]), (True, []))

    def test_unrelated_package_is_not_selected(self):
        full, pk = affected.select(SYNTH, ["crates/mid/Cargo.toml"])
        self.assertEqual((full, pk), (False, ["mid", "top"]))

    def test_full_triggers(self):
        for p in ["Cargo.lock", "Cargo.toml", ".cargo/config.toml", ".config/nextest.toml", "rust-toolchain.toml",
                  ".github/workflows/ci.yml", "vendor/x/lib.rs", "tests/oracle/a.json", "assets/a.png",
                  "scripts/ci/affected.py", "unknown.txt"]:
            self.assertEqual(affected.select(SYNTH, ["crates/alone/a.rs", p]), (True, []), p)

    def test_docs_only_selects_nothing(self):
        self.assertEqual(affected.select(SYNTH, ["docs/book/a.md", "README.md", "packaging/x.yml"]), (False, []))

    def test_typescript_client_selects_no_rust_package(self):
        self.assertEqual(affected.select(SYNTH, ["typescript/src/compile.ts", "typescript/package.json"]), (False, []))

    def test_no_code_paths_select_nothing(self):
        # What CI reads as "no code changed", on pull requests and pushes to main alike.
        for p in [".github/workflows/docker.yml", ".github/ISSUE_TEMPLATE/bug.yml", "scripts/claim/claim.js",
                  "scripts/triage/triage.test.js", "vendor/README.md", "SECURITY.md"]:
            self.assertEqual(affected.select(SYNTH, [p]), (False, []), p)

    def test_windows_metadata_selects_packages_and_preserves_triggers(self):
        for root in [r"C:\work space\solidcraft", r"\\server\shared work\solidcraft"]:
            for trailing in ["", "\\", "/"]:
                with self.subTest(root=root, trailing=trailing):
                    meta = windows_metadata(root + trailing)
                    self.assertEqual(affected.select(meta, ["apps/top/src/main.rs"]), (False, ["top"]))
                    self.assertEqual(affected.select(meta, ["crates/base/src/lib.rs"]), (False, ["base", "mid", "top"]))
                    self.assertEqual(affected.select(meta, ["docs/book/a.md", "README.md"]), (False, []))
                    for path in ["Cargo.lock", ".github/workflows/ci.yml", ".github/workflows/windows-check.yml", "unknown.txt"]:
                        self.assertEqual(affected.select(meta, [path]), (True, []), path)

    def test_windows_metadata_rejects_a_manifest_in_a_sibling_workspace(self):
        for root in [r"C:\work space\solidcraft", r"\\server\shared work\solidcraft"]:
            with self.subTest(root=root):
                meta = windows_metadata(root + "\\")
                sibling = root.replace("\\", "/") + "-sibling/crates/base/Cargo.toml"
                meta["packages"][0]["manifest_path"] = sibling
                with self.assertRaises(AssertionError):
                    affected.select(meta, ["crates/base/src/lib.rs"])



class SolidCore(unittest.TestCase):
    """A synthetic workspace with a solidcore/ workspace beside it, on disk."""

    def setUp(self):
        self.root = tempfile.mkdtemp()
        w = self.write
        w("solidcore/Cargo.toml", "[workspace]\nmembers = []\n")
        w("solidcore/crates/low/Cargo.toml", '[package]\nname = "sc-low"\n')
        w("solidcore/crates/high/Cargo.toml",
          '[package]\nname = "sc-high"\n[dependencies]\nsc-low = { path = "../low" }\n')
        w("solidcore/crates/test-only/Cargo.toml",
          '[package]\nname = "sc-test-only"\n[target.\'cfg(unix)\'.dev-dependencies]\nsc-low = { path = "../low" }\n')
        w("solidcore/crates/own/Cargo.toml", '[package]\nname = "sc-own"\n')
        w("crates/reads/src/lib.rs", '#[path = "../../../solidcore/crates/own/tests/support.rs"]\nmod support;\n')
        w("crates/plain/src/lib.rs", "pub fn f() {}\n")
        r = self.root
        sc = lambda d: f"{r}/solidcore/crates/{d}"
        self.meta = {
            "workspace_root": r,
            "packages": [
                {"name": "uses-high", "manifest_path": f"{r}/crates/uses-high/Cargo.toml",
                 "dependencies": [{"name": "sc-high", "path": sc("high")}]},
                {"name": "uses-test-only", "manifest_path": f"{r}/crates/uses-test-only/Cargo.toml",
                 "dependencies": [{"name": "sc-test-only", "path": sc("test-only")}]},
                {"name": "above", "manifest_path": f"{r}/apps/above/Cargo.toml",
                 "dependencies": [{"name": "uses-high", "path": f"{r}/crates/uses-high"}]},
                {"name": "reads", "manifest_path": f"{r}/crates/reads/Cargo.toml", "dependencies": []},
                {"name": "plain", "manifest_path": f"{r}/crates/plain/Cargo.toml", "dependencies": []},
                {"name": "xtask", "manifest_path": f"{r}/xtask/Cargo.toml", "dependencies": []},
            ],
        }

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def write(self, path, text):
        p = os.path.join(self.root, path)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w") as f:
            f.write(text)

    def test_a_crate_change_selects_its_users_through_solidcore(self):
        # sc-low reaches sc-high (a dependency) and sc-test-only (a target dev-dependency), so their
        # users and the users' dependents; nothing that reaches no solidcore crate it changed.
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/low/src/lib.rs"]),
                         (False, ["above", "uses-high", "uses-test-only"]))
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/high/src/a.rs"]), (False, ["above", "uses-high"]))

    def test_a_source_that_names_a_file_in_a_crate_selects_its_package(self):
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/own/tests/support.rs"]), (False, ["reads"]))

    def test_a_crate_no_package_uses_selects_nothing(self):
        self.write("crates/reads/src/lib.rs", "pub fn f() {}\n")
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/own/src/lib.rs"]), (False, []))

    def test_a_crate_manifest_also_selects_xtask(self):
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/high/Cargo.toml"]), (False, ["above", "uses-high", "xtask"]))

    def test_solidcore_files_no_workspace_package_reads_select_nothing(self):
        for p in ["solidcore/docs/a.md", "solidcore/plan/STATUS.md", "solidcore/README.md", "solidcore/clippy.toml",
                  "solidcore/rust-toolchain.toml", "solidcore/layers.toml", "solidcore/.github/workflows/ci.yml"]:
            self.assertEqual(affected.select(self.meta, [p]), (False, []), p)

    def test_full_triggers_in_solidcore(self):
        # Its workspace manifest; a file outside its crates nothing maps; a crate dir with no manifest;
        # a reader the workspace lacks (crates/io reads solidcore's lockfile).
        for p in ["solidcore/Cargo.toml", "solidcore/fixtures/a.step", "solidcore/scripts/x.sh",
                  "solidcore/crates/new/src/lib.rs", "solidcore/Cargo.lock"]:
            self.assertEqual(affected.select(self.meta, ["solidcore/crates/high/src/a.rs", p]), (True, []), p)

    def test_without_a_solidcore_workspace_every_solidcore_path_is_full(self):
        self.assertEqual(affected.select(SYNTH, ["solidcore/crates/low/src/lib.rs"]), (True, []))


def targets(name, *kinds):
    return {"name": name, "targets": [{"name": name, "kind": [k]} for k in kinds]}


TARGETS = {"packages": [targets("app", "bin", "test"), targets("lib", "lib"), targets("macro", "proc-macro"),
                        targets("cdy", "cdylib", "rlib")]}


class TestTargets(unittest.TestCase):
    def test_bin_only_package_gets_no_lib_flag(self):
        self.assertEqual(affected.test_target_flags(TARGETS, ["app"]), ["--bins", "--tests"])

    def test_any_library_keeps_the_lib_flag(self):
        for pk in (["lib"], ["macro"], ["cdy"], ["app", "lib"]):
            self.assertEqual(affected.test_target_flags(TARGETS, pk), ["--lib", "--bins", "--tests"], pk)

    def test_whole_workspace_gets_every_flag(self):
        self.assertEqual(affected.test_target_flags(TARGETS, []), ["--lib", "--bins", "--tests"])

    def test_unknown_package_fails(self):
        with self.assertRaises(SystemExit):
            affected.test_target_flags(TARGETS, ["nope"])


class RealWorkspace(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.meta = affected.load_metadata(None)

    def test_render_change_selects_render_and_dependents_not_kernel(self):
        full, pk = affected.select(self.meta, ["crates/render/src/lib.rs"])
        self.assertFalse(full)
        self.assertIn("solidcraft-render", pk)
        self.assertGreater(len(pk), 1)
        self.assertNotIn("solidcraft-kernel", pk)

    def test_bin_only_change_tests_without_lib(self):
        # #30801: only a bin-only package changed; `--lib` made cargo refuse it. xtask is the
        # workspace's bin-only package since the desktop app became a library too.
        full, pk = affected.select(self.meta, ["xtask/src/main.rs"])
        self.assertEqual((full, pk), (False, ["xtask"]))
        self.assertEqual(affected.test_target_flags(self.meta, pk), ["--bins", "--tests"])

    def test_app_only_change_tests_the_app_with_its_lib(self):
        full, pk = affected.select(self.meta, ["apps/solidcraft/src/gpu_probe.rs"])
        self.assertEqual((full, pk), (False, ["solidcraft"]))
        self.assertEqual(affected.test_target_flags(self.meta, pk), ["--lib", "--bins", "--tests"])

    def test_library_change_keeps_the_lib_flag(self):
        full, pk = affected.select(self.meta, ["crates/render/src/lib.rs"])
        self.assertIn("solidcraft", pk)
        self.assertEqual(affected.test_target_flags(self.meta, pk), ["--lib", "--bins", "--tests"])

    def test_cargo_lock_selects_full(self):
        self.assertEqual(affected.select(self.meta, ["Cargo.lock"]), (True, []))

    def test_docs_only_selects_nothing(self):
        self.assertEqual(affected.select(self.meta, ["docs/book/src/dev/testing.md", "CONTRIBUTING.md"]), (False, []))

    def test_docs_and_packaging_a_crate_reads_select_its_package(self):
        # #39370: these selected nothing, so a change that broke the crate's test landed green.
        for path, pkg in [("docs/mcp.md", "solidcraft-mcp"), ("docs/3d-mouse.md", "solidcraft"),
                          ("docs/book/src/guide/parameters.md", "solidcraft-engine"),
                          ("docs/formats/dxf-profiles.md", "solidcraft-io"),
                          ("docs/formats/samples/pmi-block.step", "solidcraft-kernel-solidcore"),
                          ("docs/plugin-examples/dusk/plugin.json", "solidcraft-engine"),
                          ("docs/plugin-examples/frost/frost.wgsl", "solidcraft-ui-egui"),
                          ("packaging/linux/AppRun", "solidcraft-engine"),
                          ("packaging/linux/policies/policy.json", "solidcraft-ui-egui")]:
            full, pk = affected.select(self.meta, [path])
            self.assertFalse(full, path)
            self.assertIn(pkg, pk, path)
        # Their neighbours still select nothing.
        for path in ["docs/mcp.md.bak", "docs/plugins.md", "docs/book/src/guide/sketch.md", "packaging/linux/package.sh"]:
            self.assertEqual(affected.select(self.meta, [path]), (False, []), path)

    def test_every_docs_or_packaging_file_a_crate_reads_is_mapped(self):
        # A path built from the crate's folder or the source file ("../../docs/..."), or staged by its
        # package-inputs.txt. xtask is left out: see affected.DOC_READERS.
        named = re.compile(r'"/?(?:\.\./)+((?:docs|packaging)/[^"]+)"')
        root, pkgs = affected.package_dirs(self.meta)
        found, missing = set(), []
        for name, rel in pkgs.items():
            if name == "xtask":
                continue
            for d, subdirs, files in os.walk(os.path.join(root, rel)):
                subdirs[:] = [x for x in subdirs if x != "target"]
                for f in files:
                    if not f.endswith(".rs") and f != "package-inputs.txt":
                        continue
                    with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                        text = fh.read()
                    if f.endswith(".rs"):
                        reads = named.findall(text)
                    else:
                        reads = [p for p in text.splitlines() if p.startswith(("docs/", "packaging/"))]
                    for path in reads:
                        # A folder is named without its last "/".
                        if os.path.isdir(os.path.join(root, path)):
                            path = path.rstrip("/") + "/"
                        found.add(path)
                        if name not in affected.doc_readers(path):
                            missing.append(f"{path}, read by {name} ({f})")
        self.assertIn("docs/mcp.md", found)
        self.assertEqual(missing, [], "add these to DOC_READERS in scripts/ci/affected.py")

    def test_engine_test_data_selects_the_engine_and_its_dependents_not_the_kernel(self):
        full, pk = affected.select(self.meta, ["tests/hole_matrix/known_failures.txt"])
        self.assertFalse(full)
        self.assertIn("solidcraft-engine", pk)
        self.assertNotIn("solidcraft-kernel", pk)
        self.assertNotIn("solidcraft-render", pk)

    def test_oracle_cases_select_the_cli_and_xtask_not_the_kernel(self):
        full, pk = affected.select(self.meta, ["tests/oracle/box/recipe.json"])
        self.assertFalse(full)
        self.assertIn("solidcraft-cli", pk)
        self.assertIn("xtask", pk)
        self.assertNotIn("solidcraft-kernel", pk)

    def test_embedded_root_files_select_their_crate(self):
        for path, pkg in [("ATTRIBUTION.md", "solidcraft-ui-egui"), ("LICENSE-MIT", "solidcraft-engine"),
                          ("NOTICE", "solidcraft-engine"), ("THIRD-PARTY-LICENSES.txt", "solidcraft-engine"),
                          ("skills/solidcraft-modeling/SKILL.md", "solidcraft-mcp"),
                          ("skills/solidcraft-sheetmetal/reference.md", "solidcraft-ui-egui"),
                          ("skills/solidcraft-sheetmetal/reference.md", "solidcraft-mcp"),
                          (".agents/skills/solidcraft-tests/SKILL.md", "xtask"), (".claude/skills", "xtask")]:
            full, pk = affected.select(self.meta, [path])
            self.assertFalse(full, path)
            self.assertIn(pkg, pk, path)
            self.assertNotIn("solidcraft-kernel", pk, path)

    def test_solidcore_ops_selects_its_users_not_the_whole_workspace(self):
        full, pk = affected.select(self.meta, ["solidcore/crates/solidcore-ops/src/lib.rs"])
        self.assertFalse(full)
        self.assertIn("solidcraft-kernel-solidcore", pk)
        self.assertIn("solidcraft-smlib", pk)
        self.assertLess(len(pk), len(self.meta["packages"]))

    def test_solidcore_own_tools_select_nothing(self):
        self.assertEqual(affected.select(self.meta, ["solidcore/crates/xtask/src/main.rs", "solidcore/docs/a.md"]), (False, []))

    def test_solidcore_workspace_manifest_selects_full(self):
        self.assertEqual(affected.select(self.meta, ["solidcore/Cargo.toml"]), (True, []))

    def test_solidcore_lockfile_selects_the_io_crate_that_hashes_it(self):
        full, pk = affected.select(self.meta, ["solidcore/Cargo.lock"])
        self.assertFalse(full)
        self.assertIn("solidcraft-io", pk)
        self.assertNotIn("solidcraft-kernel", pk)

    def test_mapped_test_data_and_attribution_notes(self):
        self.assertEqual(affected.select(self.meta, ["attribution/pending/x.md"]), (False, ["xtask"]))
        full, pk = affected.select(self.meta, ["tests/kernel-cases/EXEMPT"])
        self.assertFalse(full)
        self.assertIn("solidcraft-engine", pk)
        self.assertNotIn("solidcraft-render", pk)
        full, pk = affected.select(self.meta, ["tests/units/length_fields.txt"])
        self.assertFalse(full)
        self.assertIn("solidcraft-engine", pk)

    def test_unmapped_test_data_selects_full(self):
        self.assertEqual(affected.select(self.meta, ["tests/tools/x.json"]), (True, []))

    def test_vendored_egui_selects_the_ui_and_apps_not_the_kernel(self):
        full, pk = affected.select(self.meta, ["vendor/egui/crates/egui-wgpu/src/winit.rs"])
        self.assertFalse(full)
        self.assertIn("solidcraft-ui-egui", pk)
        self.assertIn("solidcraft", pk)
        self.assertNotIn("solidcraft-kernel", pk)
        self.assertNotIn("solidcraft-engine", pk)

    def test_vendor_readme_alone_selects_nothing(self):
        self.assertEqual(affected.select(self.meta, ["vendor/README.md"]), (False, []))

    def test_translation_selects_the_ui_and_xtask_not_the_kernel(self):
        full, pk = affected.select(self.meta, ["assets/locales/ja.json", "assets/locales/it.json"])
        self.assertFalse(full)
        self.assertIn("solidcraft-ui-egui", pk)
        self.assertIn("xtask", pk)
        self.assertNotIn("solidcraft-kernel", pk)
        self.assertNotIn("solidcraft-engine", pk)


if __name__ == "__main__":
    unittest.main()
