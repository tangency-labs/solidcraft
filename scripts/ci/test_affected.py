#!/usr/bin/env python3
"""Self-test for affected.py. Run: python3 -I scripts/ci/test_affected.py (from the repo root).

Uses a small synthetic workspace, then the real one (`cargo metadata --no-deps`).
"""
import copy
import os
import re
import shutil
import subprocess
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

    # What a pull request tests (--changed): the packages and solidcore crates it changes, nothing that depends on them.
    def test_a_pull_request_tests_only_what_it_changes(self):
        for paths, want in [
            (["crates/render/src/lib.rs", "docs/a.md"], (["solidcraft-render"], [])),
            (["crates/doc/Cargo.toml", "Cargo.lock"], (["solidcraft-doc"], [])),
            (["solidcore/crates/solidcore-kernel/src/lib.rs"], ([], ["solidcore-kernel"])),
            (["solidcore/crates/solidcore-ops/tests/ops/main.rs", "crates/engine/src/lib.rs"], (["solidcraft-engine"], ["solidcore-ops"])),
            (["solidcore/crates/goldens/src/lib.rs"], ([], [])),
            (["assets/locales/ja.json"], (["solidcraft-ui-egui", "xtask"], [])),
        ]:
            self.assertEqual(affected.changed(self.meta, paths), (*want, []), paths)

    def test_a_pull_request_tests_no_package_for_a_file_that_reaches_all(self):
        for p in ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "rust-toolchain.toml", "solidcore/Cargo.toml",
                  "solidcore/Cargo.lock", "solidcore/README.md", "docs/a.md", "scripts/triage/a.py"]:
            self.assertEqual(affected.changed(self.meta, [p]), ([], [], []), p)
        for p in ["scripts/ci/affected.py", ".config/nextest.toml", ".github/workflows/ci.yml"]:
            self.assertEqual(affected.changed(self.meta, [p]), (["xtask"], [], []), p)

    def test_a_pull_request_tests_the_readers_of_changed_test_data(self):
        for path, ws, sc in [
            ("tests/units/length_fields.txt", ["solidcraft-engine"], []),
            ("tests/kernel-cases/EXEMPT", ["xtask"], []),
            ("tests/ssi-corpus/cases/c1_cone_plane_ellipse.json.gz", ["solidcraft-smlib"], []),
            ("solidcore/fixtures/topology.brep_p4/island_swap.smb", [], ["diagnostics"]),
        ]:
            self.assertEqual(affected.changed(self.meta, [path]), (ws, sc, []), path)
        for path, reader in [
            ("assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf", "solidcraft-ui-egui"),
            ("assets/sheet-metal/standard-library.json", "solidcraft-doc"),
            ("examples/regressions/ball_pieces_join_2.json", "solidcraft-engine"),
            ("vendor/winit/src/lib.rs", "solidcraft-window-gpu"),
            ("vendor/gerber_parser/src/lib.rs", "solidcraft-io"),
            ("vendor/gerber-types/src/lib.rs", "solidcraft-io"),
            ("vendor/occt-capi/src/lib.rs", "solidcraft-kernel-solidcore"),
        ]:
            ws, sc, unread = affected.changed(self.meta, [path])
            self.assertIn(reader, ws, path)
            self.assertEqual((sc, unread), ([], []), path)
            self.assertLess(len(ws), 12, path)

    def test_a_readme_is_not_found_by_its_name_alone(self):
        p = "tests/nobody/README.md"
        self.assertEqual(affected.changed(self.meta, [p]), ([], [], [p]))

    def test_a_file_no_package_reads_is_reported(self):
        for p in ["examples/no-source-names-this.json", "vendor/new/src/lib.rs", "tests/nobody/no-source-names-this.step", "solidcore/fixtures/nobody/x.smb"]:
            self.assertEqual(affected.changed(self.meta, [p]), ([], [], [p]), p)

    def test_a_pull_request_never_tests_more_than_its_batch(self):
        for paths in (["crates/engine/src/lib.rs"], ["solidcore/crates/cad-geom/src/lib.rs", "crates/ui-kit/src/lib.rs"], ["tests/oracle/box/recipe.json"]):
            full, batch = affected.select(self.meta, paths)
            self.assertFalse(full)
            self.assertLessEqual(set(affected.changed(self.meta, paths)[0]), set(batch), paths)

    def test_a_kernel_change_runs_the_engine_tests_of_its_kind(self):
        note = affected.RESULT_NOTES
        blend = affected.KERNEL_KINDS["blend"][1][affected.ENGINE]
        boolean = affected.KERNEL_KINDS["boolean"][1]
        # By the note of a changed result, and by the path alone.
        for paths in ([note + "blend-across-a-slot.txt"], ["solidcore/crates/solidcore-blend/src/blend/run_out.rs"],
                      ["solidcore/crates/solidcore-ops/src/blend/carry_on.rs"], ["crates/kernel-solidcore/src/blend.rs"]):
            self.assertEqual(affected.extra_tests(paths, ["solidcraft-kernel"]), f"(package(=solidcraft-engine) & ({blend}))", paths)
        got = affected.extra_tests([note + "boolean-rib-to-tangent-boss.txt", note + "split-seam.txt"], ["solidcraft-kernel"])
        self.assertEqual(got, f"(package(=solidcraft-engine) & ({boolean[affected.ENGINE]})) | "
                              f"(package(=solidcraft-kernel-solidcore) & ({boolean[affected.ADAPTER]}))")
        # Two packages are joined with `|`, and `&` binds tighter: ci.yml puts the whole into brackets.
        with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../.github/workflows/ci.yml"), encoding="utf-8") as f:
            self.assertIn("(default() & ($EXTRA))", f.read())
        # Two kinds of one package: batch 6646 went red on a patch test that a change of these two files had not run.
        got = affected.extra_tests(["crates/kernel-solidcore/src/surfaces.rs", "crates/kernel-solidcore/src/splitface.rs"], ["solidcraft-kernel-solidcore"])
        self.assertEqual(got, f"(package(=solidcraft-engine) & ({boolean[affected.ENGINE]} | {affected.KERNEL_KINDS['surface'][1][affected.ENGINE]}))")
        # A package the pull request tests anyway is left out.
        got = affected.extra_tests([note + "boolean-a.txt"], ["solidcraft-kernel-solidcore"])
        self.assertEqual(got, f"(package(=solidcraft-engine) & ({boolean[affected.ENGINE]}))")
        self.assertEqual(affected.extra_tests([note + "blend-a.txt"], ["solidcraft-engine"]), "")
        # solidcore/ alone: the workspace's tests don't run at all.
        self.assertEqual(affected.extra_tests(["solidcore/crates/solidcore-blend/src/blend.rs"], []), "")

    def test_other_changes_run_no_further_tests(self):
        for path in ("crates/ui-egui/src/blend_arrow_tests.rs", "crates/ui-egui/src/offset.rs", affected.RESULT_NOTES + "README.md",
                     "solidcore/crates/solidcore-ops/tests/boolean.rs", "crates/kernel-solidcore/src/boolean_history_tests.rs",
                     "solidcore/docs/booleans.md", "solidcore/crates/solidcore-tess/src/mesher/edges.rs"):
            self.assertEqual(affected.extra_tests([path], ["solidcraft-kernel"]), "", path)

    def test_a_file_another_package_s_test_depends_on_runs_that_test(self):
        for path, package, tests_of in (("crates/engine/src/sample.rs", "solidcraft-ui-egui", "shipped_sample_pictures"), ("crates/engine/src/schema/a.rs", "solidcraft-mcp", "find::tests"),
                                        ("crates/cadmpeg/src/a/b.rs", "solidcraft-io", "native_cad"), ("crates/sketch/src/regions.rs", "solidcraft-engine", "saved_by"),
                                        ("solidcore/crates/solidcore-ops/src/trim.rs", "solidcraft-kernel-solidcore", "surface_trim"),
                                        ("solidcore/crates/solidcore-offset/src/offset/offset_faces.rs", "solidcraft-kernel-solidcore", "modify_history_tests::smlib"),
                                        ("solidcore/crates/solidcore-sweep/src/sweep/loft_rails/fold.rs", "solidcraft-kernel-solidcore", "loft_rails_tests"),
                                        ("solidcore/crates/solidcore-ops/src/loft_relimit.rs", "solidcraft-kernel-solidcore", "loft_rails_tests")):
            got = affected.extra_tests([path], ["solidcraft-doc"])
            self.assertRegex(got, rf"(^|\| )\(package\(={package}\) & \(.*{tests_of}", path)
            self.assertNotIn(f"package(={package})", affected.extra_tests([path], ["solidcraft-doc", package]), path)
            self.assertEqual(affected.extra_tests([path], []), "", path)
        for path in ("crates/engine/src/sample_data.rs", "crates/engine/src/schema/insert_step_tests.rs", "crates/sketch/src/tests/a.rs", "crates/sketch/Cargo.toml", "x/crates/sketch/src/a.rs"):
            self.assertEqual(affected.extra_tests([path], ["solidcraft-doc"]), "", path)

    def test_an_offset_change_runs_the_saved_thickened_lofts(self):
        """Batch 6691 went red on one of them: #39217 had run before these were picked."""
        got = affected.extra_tests(["solidcore/crates/solidcore-offset/src/offset/offset_faces.rs"], ["solidcraft-kernel"])
        name = "tests::thickened_loft_steps_saved::an_offset_of_a_split_thickened_lofts_face_saved_by_0_69_0_rebuilds"
        self.assertTrue(any(re.search(p, name) for p in re.findall(r"test\(/(.*?)/\)", got)), got)

    def test_solidcore_s_own_tests_by_name(self):
        path = "solidcore/crates/solidcore-kernel/src/nurbs/fit.rs"
        self.assertEqual(affected.solidcore_extra([path], ["solidcore-kernel"]), "(package(=solidcore-ops) & (test(/^net_sheet::/)))")
        self.assertEqual(affected.solidcore_extra([path], ["solidcore-kernel", "solidcore-ops"]), "")
        self.assertEqual(affected.solidcore_extra(["solidcore/crates/solidcore-kernel/src/math.rs"], ["solidcore-kernel"]), "")

    def test_every_named_test_and_its_file_still_exist(self):
        """A renamed file or test must not leave a line of NAMED_TESTS without effect."""
        repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        root, pkgs = affected.package_dirs(self.meta)
        files = [os.path.relpath(os.path.join(d, f), repo).replace(os.sep, "/") for top in ("crates", "solidcore/crates") for d, subdirs, fs in os.walk(os.path.join(repo, top)) for f in fs if f.endswith(".rs")]
        pkgs = {**pkgs, **{n: f"solidcore/crates/{d}" for d, n in affected.solidcore_crates(root)[0].items()}}
        for pattern, package, tests_of in affected.NAMED_TESTS + affected.SOLIDCORE_NAMED_TESTS:
            self.assertTrue(any(re.fullmatch(pattern, f) for f in files), pattern)
            names = []
            for f in files:
                if f.startswith(pkgs[package] + "src/"):
                    module = re.sub(r"(/mod)?\.rs$", "", f[len(pkgs[package] + "src/"):]).replace("/", "::")
                    with open(os.path.join(repo, f), encoding="utf-8") as fh:
                        text = fh.read()
                    # A `mod tests` in the file itself, or in `<file>_tests.rs`.
                    for m in (module, f"{module}::tests", re.sub("_tests$", "::tests", module)):
                        names += [f"{m}::{n}" for n in re.findall(r"#\[test\][^{]*?\bfn (\w+)", text)]
                    # Another module written out in the file, to its closing brace.
                    for inner, body in re.findall(r"^mod (\w+) \{\n(.*?)^\}", text, re.M | re.S):
                        names += [f"{module}::{inner}::{n}" for n in re.findall(r"#\[test\][^{]*?\bfn (\w+)", body)]
            for how, what in re.findall(r"test\((=|/)(.*?)/?\)", tests_of):
                self.assertTrue(any(n == what if how == "=" else re.search(what, n) for n in names), f"{package} has no test for {what}")

    def test_the_dependency_check_s_own_file_is_read_by_no_test(self):
        self.assertEqual(affected.changed(self.meta, ["deny.toml"]), ([], [], []))
        self.assertEqual(affected.owners(self.meta, ["deny.toml"]), (False, set()))

    def test_a_batch_of_deny_toml_and_docs_runs_the_dependency_check_alone(self):
        """The two parts of ci.yml's Select checks that decide it, run on such a batch."""
        with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../.github/workflows/ci.yml"), encoding="utf-8") as f:
            text = f.read()
        find = re.search(r"^ +deps_wasm_paths\(\) \{\n.*?^ +done < \"\$1\"\n +\}\n", text, re.M | re.S)[0]
        nothing = re.search(r'^ +if \[ "\$full" != true \] && \[ -z "\$packages" \]; then\n +echo "No code changed.*?(?=^ +elif )', text, re.M | re.S)[0]
        for paths, deps in ((["deny.toml", "docs/releasing.md"], "true"), (["docs/releasing.md"], "false")):
            full, packages = affected.select(self.meta, paths)
            self.assertEqual((full, packages), (False, []), paths)
            with tempfile.NamedTemporaryFile() as f:
                f.write(b"".join(p.encode() + b"\0" for p in paths))
                f.flush()
                script = f'native=true deps=false wasm=false full=false packages=\n{find}\ndeps_wasm_paths "$1"\n{nothing}\nfi\necho "native=$native deps=$deps wasm=$wasm"'
                out = subprocess.run(["bash", "-euo", "pipefail", "-c", script, "bash", f.name], capture_output=True, text=True, check=True).stdout
            self.assertEqual(out.splitlines()[-1], f"native=false deps={deps} wasm=false", paths)

    def test_every_word_of_the_kernel_kinds_still_finds_a_test(self):
        """A renamed module or test must not empty a kind without a word."""
        repo = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
        names = {affected.ENGINE: [], affected.ADAPTER: []}
        for package, folder in ((affected.ENGINE, "crates/engine"), (affected.ADAPTER, "crates/kernel-solidcore")):
            for d, _, files in os.walk(os.path.join(repo, folder)):
                for f in files:
                    if f.endswith(".rs"):
                        module = os.path.relpath(os.path.join(d, f), os.path.join(repo, folder))[:-3].replace(os.sep, "::")
                        with open(os.path.join(d, f), encoding="utf-8") as fh:
                            names[package] += [f"{module}::{n}" for n in re.findall(r"#\[test\][^{]*?\bfn (\w+)", fh.read())]
        for kind, (_, filters) in affected.KERNEL_KINDS.items():
            for package, tests_of in filters.items():
                for pattern in re.findall(r"/\^(.*?)/\)", tests_of):
                    head, words = re.fullmatch(r"([\w:?()]*?)(?:\.\*\(?([\w|]+)\)?)?", pattern).groups()
                    for word in (words or "").split("|"):
                        # A file's `mod tests` is `<file>::tests::`, or `<file>_tests.rs`.
                        parts = [x for x in head.split("::") if x and x != "tests"] or ["tests"]
                        found = [n for n in names[package] if all(re.search(x, n) for x in parts) and word in n]
                        self.assertTrue(found, f"{kind}: {package} has no test for {pattern!r}, word {word!r}")

    def test_a_changed_package_whose_tests_are_not_found_is_named(self):
        with tempfile.TemporaryDirectory() as root:
            for name, text in [("a", "#[test]\nfn t() {}"), ("b", "#[tokio::test]\nasync fn t() {}"), ("bare", "pub fn f() {}")]:
                os.makedirs(os.path.join(root, name))
                with open(os.path.join(root, name, "lib.rs"), "w", encoding="utf-8") as f:
                    f.write(text)
            dirs = {n: os.path.join(root, n) for n in ("a", "b", "bare")}

            def listed(ignored=False, **status):
                return {"rust-suites": {n: {"package-name": n, "status": "listed", "testcases": {"t": {"ignored": ignored, "filter-match": {"status": s}}}}
                                        for n, s in status.items()}}
            self.assertEqual(affected.without_tests(dirs, listed(a="matches", b="matches"), ["a", "b", "bare"]), [])
            self.assertEqual(affected.without_tests(dirs, listed(a="matches", b="mismatch"), ["a", "b"]), ["b"])
            self.assertEqual(affected.without_tests(dirs, {"rust-suites": {}}, ["a", "bare", "gone"]), ["a", "gone"])
            # Only ignored tests, or only tests for another system (a listed binary without any): nothing to find.
            self.assertEqual(affected.without_tests(dirs, listed(ignored=True, a="mismatch"), ["a"]), [])
            empty = {"package-name": "a", "status": "listed", "testcases": {}}
            self.assertEqual(affected.without_tests(dirs, {"rust-suites": {"a": empty}}, ["a"]), [])
            # A binary the filter ruled out unread is a lost package.
            self.assertEqual(affected.without_tests(dirs, {"rust-suites": {"a": {**empty, "status": "skipped"}}}, ["a"]), ["a"])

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
