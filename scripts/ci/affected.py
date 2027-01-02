#!/usr/bin/env python3
"""Select the workspace packages a pull request affects.

Usage: affected.py --paths FILE [--metadata FILE] [--github-output FILE] [--owners | --changed]
       affected.py --test-targets [PACKAGE ...] [--metadata FILE]
       affected.py --require-tests LIST [PACKAGE ...] [--metadata FILE]

FILE holds the changed paths relative to the repository root, separated by NUL (git diff -z);
"-" reads standard input. --metadata is the output of `cargo metadata --no-deps
--format-version 1` (run on demand when omitted).

Prints and optionally appends to $GITHUB_OUTPUT:
  full=true|false   test the whole workspace
  packages=a b c    the affected packages (empty when full, or when nothing needs building);
                    with --owners only the packages the paths themselves change, without the
                    packages that depend on them, listed even when full (what `cargo xtask
                    fast` tests)

With --changed it prints what a pull request tests, instead:
  tests=a b c            the workspace packages the paths themselves change
  solidcore_tests=a b c  the crates of solidcore/ the paths change
  unread=PATH            (a line each) a changed file no package was found for: only the batch tests it
  solidcore_extra=FILTER the same for SolidCore's own tests (SOLIDCORE_NAMED_TESTS)
  extra_tests=FILTER     a nextest filter of further tests: those of a kernel change's kind (KERNEL_KINDS) and NAMED_TESTS
The packages that depend on those are compiled on the pull request (Clippy, the test build) and tested
once, in its merge batch, which takes the selection above. So do the files that can change every
package: a lockfile, a workspace manifest, the toolchain or .cargo/ picks no package here, and
scripts/, .config/ and the CI workflow pick xtask, whose tests read them. See changed().

A changed file maps to the package whose directory holds it. The packages that depend on those
(directly or not, dev-dependencies included) are added. Test data under tests/ maps to the
packages that read it, a vendored crates.io patch (vendor/, see VENDOR_USES) to the packages
that use it, and a root file or folder a crate embeds to that crate. A change in a crate of the
vendored kernel (`solidcore/crates/`) maps to the packages that use that crate, directly or
through other solidcore crates (see SOLIDCORE below). Anything that can change every package
(solidcore's workspace manifest, a vendored tree no mapping names), or that no package owns,
selects the full workspace. Documentation,
packaging, the other workflows and the GitHub bots' scripts are ignored: when only those change,
nothing is selected and full is false, which CI reads as "no code changed" (on pull requests and
on pushes to main alike).

--test-targets prints the cargo target flags that build the given packages' tests: `--bins
--tests` always, and `--lib` only when one of them has a library. Cargo refuses `--lib` when no
selected package has one ("no library targets found in package"), as for the app package
`solidcraft`, which is binaries only. No package (the whole workspace) gets all three.

--require-tests fails when a named package (of the workspace, or of solidcore/ when run there) has tests
and LIST, the output of `cargo nextest list --message-format json` with the run's own filter, holds
none of them: a filter that finds nothing must not pass as a green run.
"""
import argparse
import json
import os
import re
import subprocess
import sys
import tomllib

# What a pull request that changes the kernel also tests, by kind of operation: the engine's saved designs and
# bodies of that kind, and the kernel adapter's tests of what a boolean leaves behind. Without them the pull
# request ran only the changed crates' own tests, and on 30 and 31 December 2026 six kernel changes, green on
# their own, each turned a merge batch red on one of these tests.
# A change is of a kind when it adds a note for it (crates/kernel/src/result_versions/pending/<kind>-*.txt,
# which a changed result needs) or touches kernel code whose path has one of the words.
# kind: (words in the path, {package: nextest filter})
ENGINE = "solidcraft-engine"
ADAPTER = "solidcraft-kernel-solidcore"
RESULT_NOTES = "crates/kernel/src/result_versions/pending/"
KERNEL_CODE = ("solidcore/crates/", "crates/kernel/", "crates/kernel-api/", "crates/kernel-solidcore/")
_BOOLEAN = {
    ENGINE: "test(/^tests::.*(join|cut|combine|boolean|split|intersect|leaning)/)"
            " | test(/^unit::boolean_regression_tests::/)",
    ADAPTER: "(test(/^modify_history_tests::/) & not test(/^modify_history_tests::smlib::/)) | test(/^boolean_/)",
}
KERNEL_KINDS = {
    "blend": (("blend", "fillet", "chamfer"), {ENGINE: "test(/^tests::.*(blend|fillet|chamfer|round|setback|bevel)/)"}),
    "boolean": (("boolean", "/merge/"), _BOOLEAN),
    "split": (("/split",), _BOOLEAN),
    "offset": (("offset", "shell", "thicken", "inset"), {
        ENGINE: "test(/^tests::.*(offset|shell|thicken|hollow)/) | test(/^cmd::surface::tests::.*thicken/)"
                " | test(/^shell_(opening_)?regressions::/)"}),
    "make": (("sweep", "/loft"), {ENGINE: "test(/^tests::.*(sweep|loft|coil|extrude|extend)/) | test(/^thread_tests::/)"}),
    "surface": (("surface", "sheet", "patch", "stitch", "/trim"), {ENGINE: "test(/^tests::.*(patch|surface|stitch|trim)/)"}),
    "exchange": (("/step_in", "solidcore-step/"), {ENGINE: "test(/^tests::.*(import|step_)/) | test(/^cmd::drawing_gdt::/)"}),
}
# Files that a test of another package reads or depends on, and that test, by name: the pull request runs it
# too. Each one turned a merge batch red after the pull request had passed without it.
# (pattern of the changed path, package, nextest filter)
NAMED_TESTS = (
    # The Home page's pictures are made from the sample scripts.
    (r"crates/engine/src/sample\.rs", "solidcraft-ui-egui",
     "test(=home::tests::shipped_sample_pictures_are_bounded_and_match_the_current_scripts)"),
    # The MCP server's search is tested on the engine's command schemas.
    (r"crates/engine/src/schema(/.*)?\.rs", "solidcraft-mcp", "test(/^find::tests::/)"),
    # The importers of other programs' files are tested in solidcraft-io.
    (r"crates/cadmpeg/src/.*", "solidcraft-io", "test(/^native_cad::/)"),
    # How designs saved by earlier versions find their regions again.
    (r"crates/sketch/src/.*", ENGINE, "test(/saved_by/)"),
    # Trimming and splitting a face, through the kernel's adapter.
    (r"solidcore/crates/solidcore-ops/src/(.*/)?(trim|split)\.rs", ADAPTER, "test(/^surface_trim::tests::/) | test(/^splitface::/)"),
    # Shell, Offset Face and Draft, through the kernel's adapter. Without the one test that takes ten minutes: the batch runs it.
    (r"solidcore/crates/solidcore-offset/src/.*\.rs", ADAPTER,
     "(test(/^modify_history_tests::smlib::/) & not test(=modify_history_tests::smlib::a_cube_whose_corner_patch_parts_from_its_round_is_refused_naming_both))"),
    # Lofts, through the kernel's adapter.
    (r"solidcore/crates/solidcore-(sweep|ops)/src/(.*/)?loft[^/]*(/.*)?\.rs", ADAPTER,
     "test(/^loft_centerline_tests::/) | test(/^loft_rails_tests::/) | test(/^loft_region_tests::/)"),
    # Names of faces and edges, and the undercut check, ask the kernel for distances and hits.
    (r"solidcore/crates/solidcore-kernel/src/query(/.*)?\.rs", "solidcraft-doc", "test(/^naming::tests::/)"),
    (r"solidcore/crates/solidcore-kernel/src/query(/.*)?\.rs", "solidcraft-feature-fabrication", "test(/^undercut::tests::/)"),
)
# The same inside solidcore/, for its own tests.
SOLIDCORE_NAMED_TESTS = (
    # Surfaces through a net of curves.
    (r"solidcore/crates/solidcore-kernel/src/(nurbs|surface)(/.*)?\.rs", "solidcore-ops", "test(/^net_sheet::/)"),
)
# A file of tests only: it changes nothing another package's test could see.
TEST_FILE = re.compile(r"/tests/|tests?\.rs$")
# Changes here can affect every package. The CI workflow and the Windows check it calls are two;
# other workflows are not.
FULL_PREFIXES = (".cargo/", ".config/", "scripts/")
FULL_FILES = ("Cargo.toml", "Cargo.lock", ".github/workflows/ci.yml", ".github/workflows/windows-check.yml")
# Changes here affect no code: documentation, packaging, the other workflows and GitHub settings,
# and the GitHub bots' scripts (tested in the repository checks). Root *.md files too, unless
# embedded (below). The TypeScript client (typescript/) is no Rust package: Select checks'
# `typescript` runs its own tests for it.
IGNORED_PREFIXES = ("docs/", "packaging/", ".github/", "scripts/claim/", "scripts/triage/", "typescript/")
# deny.toml: only the dependency check reads it, a job of its own.
IGNORED_FILES = ("vendor/README.md", "deny.toml")
# Root files that a crate embeds (include_str!), so they are not ignorable documentation.
EMBEDDED = {
    "ATTRIBUTION.md": "solidcraft-ui-egui",
    "LICENSE-MIT": "solidcraft-engine",
    "LICENSE-APACHE": "solidcraft-engine",
    "NOTICE": "solidcraft-engine",
    "THIRD-PARTY-LICENSES.txt": "solidcraft-engine",
}
# Folders that only some packages read: the UI embeds the catalogs and xtask checks them; the MCP
# server's tests read the in-app agent skills; xtask checks the dev skills and their link.
EMBEDDED_PREFIXES = {
    "assets/locales/": ("solidcraft-ui-egui", "xtask"),
    "skills/": ("solidcraft-mcp",),
    ".agents/skills/": ("xtask",),
    ".claude/skills": ("xtask",),
    # The pending attribution notes: xtask checks and folds them (xtask pending, assets).
    "attribution/": ("xtask",),
}
# Test data and the package directories whose tests (or xtask) read it. Any other folder under
# tests/ selects the full workspace.
TEST_DATA = {
    "tests/hole_matrix/": ("crates/engine/",),
    "tests/projection/": ("crates/engine/",),
    "tests/taper/": ("crates/engine/",),
    "tests/oracle/": ("apps/solidcraft-cli/", "xtask/"),
    "tests/action_matrix/": ("apps/solidcraft-cli/", "crates/engine/", "xtask/"),
    "tests/units/": ("crates/engine/",),
    # The kernel cases (and their EXEMPT list): the kernel rig grades them in its own job; these
    # packages' tests read them too.
    "tests/kernel-cases/": ("apps/solidcraft-cli/", "crates/cadmpeg/", "crates/engine/", "crates/io/",
                            "crates/kernel-solidcore/", "xtask/"),
}
# The commands without a kernel case: most new commands add a line. Only xtask reads it.
EXEMPT = "tests/kernel-cases/EXEMPT"
# Vendored crates.io patches (vendor/<tree>/) and the dependency names through which workspace
# packages reach them: egui's tree (vendor/egui/, git subtree) through any of its crates. A vendored
# tree no entry names selects the full workspace.
# The kernel in `solidcore/` is its own Cargo workspace, which this workspace's packages use by
# path. A change in a solidcore crate (solidcore/crates/<dir>/) selects the workspace packages that
# depend on that crate or on any solidcore crate that depends on it (read from solidcore's
# manifests), and the packages whose sources name a file in it (`#[path]`, include_str!). SolidCore
# checks test solidcore itself. Its workspace manifest selects the full workspace; its own
# lockfile, toolchain and lint settings, docs and plan are read by no workspace build or test
# (SolidCore checks use them) except the files SOLIDCORE_READERS names; any other file there
# selects the full workspace.
SOLIDCORE = "solidcore/"
SOLIDCORE_FULL_FILES = ("solidcore/Cargo.toml",)
SOLIDCORE_IGNORED_PREFIXES = ("solidcore/docs/", "solidcore/plan/", "solidcore/.github/")
SOLIDCORE_IGNORED_FILES = ("solidcore/rust-toolchain.toml", "solidcore/clippy.toml", "solidcore/rustfmt.toml",
                           "solidcore/deny.toml", "solidcore/layers.toml", "solidcore/LICENSE", "solidcore/NOTICE")
# solidcore/ files a workspace package reads: crates/io's build script hashes solidcore's lockfile
# (and manifest), xtask's layer check reads the public crate list.
SOLIDCORE_READERS = {
    "solidcore/Cargo.lock": "crates/io/",
    "solidcore/public-crates.txt": "xtask/",
}
EGUI_CRATES = ("ecolor", "eframe", "egui", "egui-wgpu", "egui-winit", "egui_glow", "emath", "epaint",
               "epaint_default_fonts")
VENDOR_USES = {
    "egui": lambda dep: dep in EGUI_CRATES,
}


def load_metadata(path):
    if path:
        with open(path, encoding="utf-8") as f:
            return json.load(f)
    out = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1", "--locked"],
        check=True, capture_output=True, text=True,
    ).stdout
    return json.loads(out)


def read_paths(src):
    data = sys.stdin.buffer.read() if src == "-" else open(src, "rb").read()
    return [p.decode() for p in data.split(b"\0") if p]


def package_dirs(meta):
    """Return (workspace root with a trailing slash, {package name: its directory})."""
    root = meta["workspace_root"].replace("\\", "/").rstrip("/") + "/"
    pkgs = {}
    for p in meta["packages"]:
        manifest = p["manifest_path"].replace("\\", "/")
        assert manifest.startswith(root), manifest
        pkgs[p["name"]] = manifest[len(root):].rsplit("/", 1)[0] + "/"
    return root, pkgs


def solidcore_crates(root):
    """({crate dir under solidcore/crates/ with a trailing `/`: crate name}, {crate name: the solidcore
    crates that depend on it}) read from solidcore's manifests, or None when root has no solidcore/."""
    base = os.path.join(root, "solidcore", "crates")
    if not os.path.isfile(os.path.join(root, "solidcore", "Cargo.toml")) or not os.path.isdir(base):
        return None
    dirs, deps = {}, {}
    for d in sorted(os.listdir(base)):
        manifest = os.path.join(base, d, "Cargo.toml")
        if not os.path.isfile(manifest):
            continue
        with open(manifest, "rb") as f:
            toml = tomllib.load(f)
        name = toml.get("package", {}).get("name")
        if not name:
            continue
        tables = [toml.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        for t in toml.get("target", {}).values():
            tables += [t.get(k, {}) for k in ("dependencies", "dev-dependencies", "build-dependencies")]
        used = set()
        for table in tables:
            for key, spec in table.items():
                if isinstance(spec, dict) and "path" in spec:
                    used.add(os.path.basename(os.path.normpath(spec["path"])))
        dirs[f"{d}/"] = name
        deps[d] = used
    by_dir = {d.rstrip("/"): n for d, n in dirs.items()}
    dependents = {n: set() for n in dirs.values()}
    for d, used in deps.items():
        for u in used:
            if u in by_dir:
                dependents[by_dir[u]].add(by_dir[d])
    return dirs, dependents


def naming(base, dirs, paths):
    """{path: the packages of {name: its directory under base} whose Rust sources (not their comment lines) name the file, or else end
    a string with a folder it is in (at least two deep: a test that reads the whole folder)}. A README.md
    counts as named only together with its folder: nearly every package names one."""
    wanted = {}
    for path in paths:
        parts = path.split("/")
        name = [] if parts[-1] == "README.md" else [parts[-1]]
        wanted[path] = ["/".join(parts[-2:]), *name] + ["/".join(parts[:n]) + '"' for n in range(len(parts) - 1, 1, -1)]
    readers = {w: set() for ws in wanted.values() for w in ws}
    if not readers:
        return {}
    # Not the end of a longer file name.
    exact = {w: re.compile(r"(?<![\w.-])" + re.escape(w)) for w in readers}
    comment = re.compile(r"^\s*//.*$", re.M)
    for name, rel in dirs.items():
        for d, subdirs, files in os.walk(os.path.join(base, rel)):
            subdirs[:] = [x for x in subdirs if x != "target"]
            for f in files:
                if f.endswith(".rs"):
                    with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                        text = fh.read()
                    found = [w for w in readers if name not in readers[w] and w in text]
                    if found:
                        text = comment.sub("", text)
                        for w in found:
                            if exact[w].search(text):
                                readers[w].add(name)
    return {path: next((readers[w] for w in ws if readers[w]), set()) for path, ws in wanted.items()}


def vendored_users(meta, root, tree):
    """The packages that depend on a crate of vendor/<tree>/; when none does, on a vendored crate that uses it."""
    crates = {}  # name: (its tree, the names it depends on)
    for d, _, files in os.walk(os.path.join(root, "vendor")):
        if "Cargo.toml" in files:
            with open(os.path.join(d, "Cargo.toml"), "rb") as f:
                toml = tomllib.load(f)
            name = toml.get("package", {}).get("name")
            if name:
                crates[name] = (os.path.relpath(d, os.path.join(root, "vendor")).split(os.sep)[0], set(toml.get("dependencies", {})))
    names = {n for n, (t, _) in crates.items() if t == tree}
    while names:
        users = {p["name"] for p in meta["packages"] if any(d["name"] in names for d in p["dependencies"])}
        if users:
            return users
        names, before = names | {n for n, (_, uses) in crates.items() if uses & names}, names
        if names == before:
            break
    return set()


def changed(meta, paths):
    """(workspace packages, solidcore crates, files without a reader): what a pull request tests, the
    packages whose own files the paths change. Nothing here selects a package because it depends on
    another one; the merge batch does.

    - a file of a package or of a solidcore crate: that one (the goldens crate never: it runs nightly);
    - test data, vendored code and embedded files: the packages owners() maps them to; for vendored code
      it does not map, the packages that use it, and for any other file no package owns (tests/, assets/,
      examples/, solidcore/fixtures/), the packages whose sources name it (naming());
    - scripts/, .config/ and the CI workflows: xtask, whose tests read them (their own self-tests run in
      the repository checks);
    - the kernel cases' EXEMPT list: xtask, which reads it, not the packages that read the cases;
    - lockfiles, workspace manifests, the toolchain and .cargo/: none. Everything is compiled.

    A file no package is found for is returned, so that the run can say it left it to the batch."""
    root, pkgs = package_dirs(meta)
    dirs, _ = solidcore_crates(root) or ({}, {})
    ws, sc, data, sc_data, unread = set(), set(), [], [], []
    for path in paths:
        if path.startswith("solidcore/crates/"):
            hit = {n for d, n in dirs.items() if path[len("solidcore/crates/"):].startswith(d)}
            sc |= hit
            if not hit:
                unread.append(path)
        elif path.startswith("solidcore/fixtures/"):
            sc_data.append(path[len(SOLIDCORE):])
        elif path.startswith(SOLIDCORE) or path in ("Cargo.toml", "Cargo.lock") or path.startswith((".cargo/", "rust-toolchain")):
            continue
        elif path == EXEMPT or path in FULL_FILES or (path.startswith(FULL_PREFIXES) and not path.startswith(IGNORED_PREFIXES)):
            if "xtask" in pkgs:
                ws.add("xtask")
        else:
            full, hit = owners(meta, [path])
            if full and path.startswith("vendor/"):
                hit = vendored_users(meta, root, path.split("/")[1])
                if not hit:
                    unread.append(path)
            elif full:
                data.append(path)
            ws |= hit
    for path, hit in naming(root, pkgs, data).items():
        ws |= hit
        if not hit:
            unread.append(path)
    for path, hit in naming(os.path.join(root, "solidcore", "crates"), {n: d for d, n in dirs.items()}, sc_data).items():
        sc |= hit
        if not hit:
            unread.append(SOLIDCORE + path)
    return sorted(ws), sorted(sc - {"goldens"}), sorted(unread)


def kernel_kinds(paths):
    """The kinds of KERNEL_KINDS the paths change: by the note of a changed result, or by a word in the path of
    kernel code (not of its tests)."""
    kinds = set()
    for path in paths:
        if path.startswith(RESULT_NOTES):
            kinds.add(path[len(RESULT_NOTES):].split("-")[0])
        elif path.startswith(KERNEL_CODE) and path.endswith(".rs") and not TEST_FILE.search(path):
            kinds |= {kind for kind, (words, _) in KERNEL_KINDS.items() if any(w in path for w in words)}
    return kinds & set(KERNEL_KINDS)


def extra_tests(paths, tests):
    """The nextest filter of what a kernel change (KERNEL_KINDS) and a file of NAMED_TESTS also run, or "". A package of `tests` runs
    all its tests anyway. Without `tests` (a change in solidcore/ alone) nothing: no test job of the workspace
    runs then, and it would build the whole workspace for these. The merge batch runs them."""
    if not tests:
        return ""
    wanted = {}
    for kind in sorted(kernel_kinds(paths)):
        for package, tests_of in KERNEL_KINDS[kind][1].items():
            if package not in tests and tests_of not in wanted.setdefault(package, []):
                wanted[package].append(tests_of)
    named_tests(NAMED_TESTS, paths, tests, wanted)
    return as_filter(wanted)


def named_tests(table, paths, tests, wanted):
    """Adds to `wanted` ({package: [filter]}) what the files of `table` also run."""
    for pattern, package, tests_of in table:
        if package not in tests and any(re.fullmatch(pattern, p) and not TEST_FILE.search(p) for p in paths) and tests_of not in wanted.setdefault(package, []):
            wanted[package].append(tests_of)


def solidcore_extra(paths, crates):
    """extra_tests() for SolidCore's own tests: SOLIDCORE_NAMED_TESTS, without the crates tested anyway."""
    wanted = {}
    named_tests(SOLIDCORE_NAMED_TESTS, paths, crates, wanted)
    return as_filter(wanted)


def as_filter(wanted):
    return " | ".join(f"(package(={p}) & ({' | '.join(fs)}))" for p, fs in sorted(wanted.items()) if fs)


def without_tests(dirs, listed, names):
    """The packages of `names` that have tests, of which the nextest list `listed` matches none.

    A package has none to find when nextest listed all its test binaries and they hold no test that
    could run here (all ignored, or for another system), or when it has no test binary and no test in its
    sources (dirs: {name: directory}). A binary the filter ruled out unread, or an unknown name, counts."""
    test = re.compile(r"#\[(\w+::)*test\b|\bproptest!")

    def in_sources(name):
        for d, _, files in os.walk(dirs[name]):
            for f in files:
                if f.endswith(".rs"):
                    with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                        if test.search(fh.read()):
                            return True
        return False

    def lost(name):
        suites = [s for s in listed["rust-suites"].values() if s["package-name"] == name]
        cases = [t for s in suites for t in s["testcases"].values()]
        if any(t["filter-match"]["status"] == "matches" for t in cases):
            return False
        if suites:
            return any(s["status"] != "listed" for s in suites) or any(not t["ignored"] for t in cases)
        return name not in dirs or in_sources(name)

    return sorted(n for n in set(names) if lost(n))


def solidcore_users(meta, root, pkgs, reached):
    """The workspace packages that depend (by path) on a reached solidcore crate, or whose sources
    name a file in one."""
    sc_root = f"{root}solidcore/crates/"
    reached_dirs = set(reached)
    users = set()
    for p in meta["packages"]:
        for d in p["dependencies"]:
            path = (d.get("path") or "").replace("\\", "/").rstrip("/") + "/"
            if path.startswith(sc_root) and path[len(sc_root):] in reached_dirs:
                users.add(p["name"])
    named = re.compile(r"solidcore/crates/([A-Za-z0-9_.-]+)/")
    for name, rel in pkgs.items():
        if name in users:
            continue
        for d, subdirs, files in os.walk(os.path.join(root, rel)):
            subdirs[:] = [x for x in subdirs if x != "target"]
            for f in files:
                if not f.endswith(".rs"):
                    continue
                try:
                    with open(os.path.join(d, f), encoding="utf-8", errors="replace") as fh:
                        text = fh.read()
                except OSError:
                    continue
                if any(f"{m}/" in reached_dirs for m in named.findall(text)):
                    users.add(name)
                    break
            if name in users:
                break
    return users


def solidcore_owners(meta, paths):
    """(full, the workspace packages the solidcore/ paths reach directly)."""
    root, pkgs = package_dirs(meta)
    by_dir = {d: n for n, d in pkgs.items()}
    graph = None
    hit, crates, full = set(), set(), False
    for path in paths:
        if path in SOLIDCORE_IGNORED_FILES or path.startswith(SOLIDCORE_IGNORED_PREFIXES):
            continue
        if path in SOLIDCORE_READERS:
            if SOLIDCORE_READERS[path] in by_dir:
                hit.add(by_dir[SOLIDCORE_READERS[path]])
            else:
                full = True
            continue
        if path in SOLIDCORE_FULL_FILES:
            return True, set()
        if path.startswith("solidcore/crates/"):
            graph = graph or solidcore_crates(root)
            if graph is None:
                return True, set()
            dirs, _ = graph
            rest = path[len("solidcore/crates/"):]
            crate = next((n for d, n in dirs.items() if rest.startswith(d)), None)
            if crate is None:
                return True, set()
            crates.add(crate)
            # A crate's manifest also feeds xtask's layer and seam checks.
            if rest.endswith("/Cargo.toml") and "xtask/" in by_dir:
                hit.add(by_dir["xtask/"])
            continue
        if "/" not in path[len(SOLIDCORE):] and path.endswith(".md"):
            continue
        return True, set()
    if crates:
        dirs, dependents = graph
        todo, seen = list(crates), set(crates)
        while todo:
            for dep in dependents[todo.pop()]:
                if dep not in seen:
                    seen.add(dep)
                    todo.append(dep)
        reached = [d for d, n in dirs.items() if n in seen]
        hit |= solidcore_users(meta, root, pkgs, reached)
    return full, hit


def owners(meta, paths):
    """Return (full, set of the package names the paths themselves change), without the
    packages that depend on those. The set holds the owners of the other paths when full too:
    `cargo xtask fast` tests those. select() adds the dependents."""
    _, pkgs = package_dirs(meta)
    by_dir = {d: n for n, d in pkgs.items()}

    def users_of(vendored):
        """The workspace packages that depend on a vendored crate (by dependency name)."""
        uses = VENDOR_USES.get(vendored)
        if uses is None:
            return set()
        return {p["name"] for p in meta["packages"] if any(uses(d["name"]) for d in p["dependencies"])}

    full, hit = False, set()
    sc_paths = [p for p in paths if p.startswith(SOLIDCORE)]
    if sc_paths:
        full, hit = solidcore_owners(meta, sc_paths)
        paths = [p for p in paths if not p.startswith(SOLIDCORE)]
    for path in paths:
        if path in FULL_FILES or path.startswith("rust-toolchain"):
            full = True
            continue
        if path in IGNORED_FILES or path.startswith(IGNORED_PREFIXES):
            continue
        if path.startswith(FULL_PREFIXES):
            full = True
            continue
        dirs = [d for d in by_dir if path.startswith(d)]
        if path.startswith("vendor/"):
            users = users_of(path.split("/")[1])
            if not users:
                full = True
            hit.update(users)
        elif path.startswith("tests/"):
            data = next((v for k, v in TEST_DATA.items() if path.startswith(k)), None)
            readers = [by_dir[d] for d in data or () if d in by_dir]
            if not readers:
                full = True
            hit.update(readers)
        elif dirs:
            hit.add(by_dir[max(dirs, key=len)])
        elif path in EMBEDDED:
            hit.add(EMBEDDED[path])
        elif any(path.startswith(p) for p in EMBEDDED_PREFIXES):
            hit.update(next(v for p, v in EMBEDDED_PREFIXES.items() if path.startswith(p)))
        elif "/" not in path and path.endswith(".md"):
            continue
        else:
            full = True  # not owned by any package

    return full, hit


def select(meta, paths):
    """Return (full, sorted package names): the owners and every package that depends on one."""
    full, hit = owners(meta, paths)
    if full:
        return True, []
    root, pkgs = package_dirs(meta)
    by_dir = {d: n for n, d in pkgs.items()}
    # Reverse dependencies inside the workspace, matched by the dependency's path.
    dependents = {n: set() for n in pkgs}
    for p in meta["packages"]:
        for d in p["dependencies"]:
            path = d.get("path")
            if not path:
                continue
            rel = path.replace("\\", "/").rstrip("/") + "/"
            target = by_dir.get(rel[len(root):]) if rel.startswith(root) else None
            if target:
                dependents[target].add(p["name"])
    todo, seen = list(hit), set(hit)
    while todo:
        for dep in dependents[todo.pop()]:
            if dep not in seen:
                seen.add(dep)
                todo.append(dep)
    return False, sorted(seen)


# Target kinds that `cargo --lib` builds (cargo metadata names each library crate type).
LIB_KINDS = {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"}


def test_target_flags(meta, packages):
    """Return the cargo target flags for the tests of `packages` (empty: the whole workspace)."""
    if not packages:
        return ["--lib", "--bins", "--tests"]
    by_name = {p["name"]: p for p in meta["packages"]}
    missing = [n for n in packages if n not in by_name]
    if missing:
        raise SystemExit(f"affected.py: not a workspace package: {' '.join(missing)}")
    has_lib = any(LIB_KINDS & set(t["kind"]) for n in packages for t in by_name[n]["targets"])
    return (["--lib"] if has_lib else []) + ["--bins", "--tests"]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--paths")
    ap.add_argument("--metadata")
    ap.add_argument("--github-output")
    ap.add_argument("--owners", action="store_true", help="only the packages the paths change, not their dependents")
    ap.add_argument("--changed", action="store_true", help="what a pull request tests: the packages and solidcore crates the paths change")
    ap.add_argument("--test-targets", nargs="*", metavar="PACKAGE",
                    help="print the cargo target flags for these packages' tests")
    ap.add_argument("--require-tests", nargs="+", metavar=("LIST", "PACKAGE"),
                    help="fail when a package has tests and the nextest list LIST matches none of them")
    a = ap.parse_args()
    if a.test_targets is not None:
        print(" ".join(test_target_flags(load_metadata(a.metadata), a.test_targets)))
        return
    if a.require_tests:
        root, pkgs = package_dirs(load_metadata(a.metadata))
        dirs = {n: os.path.join(root, d) for n, d in pkgs.items()}
        # solidcore/ has an `xtask` too: the workspace's one is meant only when no solidcore crate has the name.
        if os.path.basename(os.getcwd()) == "solidcore":
            dirs = {n: os.path.join(root, "solidcore", "crates", d) for d, n in (solidcore_crates(root) or ({}, {}))[0].items()}
        with open(a.require_tests[0], encoding="utf-8") as f:
            none = without_tests(dirs, json.load(f), a.require_tests[1:])
        if none:
            raise SystemExit(f"affected.py: changed, with tests, but the filter finds none of them: {' '.join(none)}")
        return
    if not a.paths:
        ap.error("--paths is required")
    meta, paths = load_metadata(a.metadata), read_paths(a.paths)
    if a.changed:
        tests, solidcore_tests, unread = changed(meta, paths)
        lines = [f"tests={' '.join(tests)}", f"solidcore_tests={' '.join(solidcore_tests)}",
                 f"extra_tests={extra_tests(paths, tests)}", f"solidcore_extra={solidcore_extra(paths, solidcore_tests)}"]
        # A path is a contributor's text: one line each, and only plain characters.
        lines += [f"unread={re.sub(r'[^A-Za-z0-9_./+ -]', '?', p)}" for p in unread]
    else:
        if a.owners:
            full, hit = owners(meta, paths)
            packages = sorted(hit)
        else:
            full, packages = select(meta, paths)
        lines = [f"full={'true' if full else 'false'}", f"packages={' '.join(packages)}"]
    print("\n".join(lines))
    if a.github_output:
        with open(a.github_output, "a", encoding="utf-8") as f:
            f.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main()
