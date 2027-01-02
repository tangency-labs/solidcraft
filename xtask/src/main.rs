//! Workspace tooling: `cargo xtask <command>`.
//!
//! Rust workspace tooling. External tools (`cargo`, and Python 3.11+ for the
//! original icon collection) are invoked through `std::process::Command`.
// Build tooling: its maths never reaches a design, so the platform's libm is fine here (the
// workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]

mod affected;
mod app_geometry;
mod app_icons;
mod assets;
mod book;
mod ci;
mod document_icons;
mod drawing_corpus;
mod drawing_standards;
mod external_corpus;
mod fast;
mod features;
mod i18n;
mod icons;
mod kernel_cases;
mod kernel_compare;
mod kernel_corpus;
mod kernel_coupling;
mod kernel_ladder;
mod kernel_modules;
mod kernel_perf;
mod kernel_stub;
mod known_failing;
mod layers;
mod licences;
mod lists;
mod maths_copies;
mod mesh_decisions;
mod naming_corpus;
mod package_includes;
mod parallel;
mod params;
mod pending;
mod plugin_examples;
mod python;
mod raw_files;
mod render_assets;
mod router_gaps;
mod rustfmt;
mod shared;
mod skills;
mod solidcore_paths;
mod step_records;
mod symbols;
mod test;
mod test_nextest;
mod typescript;
mod ui_containers;
mod ui_modules;
mod ui_text_ids;
mod wasm_compiler;
mod web_offline;
mod web_offline_test;
mod web_size;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  ui-containers   enforce the universal container for all UI hosts and the kit's tooltips
  ui-modules      check toolkit-free modules and the shrinking inventory of in-situ surfaces
  layers          enforce the crate dependency layering (plan/architecture.md §3)
                  and the per-crate count of paths into solidcore internals (xtask/solidcore-paths.txt);
                  `layers --paths [crate]` lists those paths; also the kernel-coupling ratchet: no app
                  crate gains a solidcore dependency or reference over the merge base with origin/main,
                  or with REF for `layers --base REF` (on main it only warns; with no git history, over
                  xtask/kernel-coupling.txt);
                  `layers --kernel-coupling-shrink` lowers that file's lines to today's counts,
                  `layers --kernel-coupling-print` prints today's coupling in its format
                  and no app crate names a kernel module inside an open maths crate
                  (solidcore_nurbs::tspline: through solidcraft_kernel::tspline; xtask/src/kernel_modules.rs);
                  and every app that has the window turns on all default features of solidcraft-ui-egui
  shared          check that each shared crate (layers' Shared class) has workspace lints, a licence,
                  a README and no includes from outside its directory, then build and test it in a
                  scratch workspace holding only it and the shared crates it uses
                  (target/xtask-shared): it would build after extraction
  package-includes check compile-time includes stay inside their package
  assets          check that every non-code asset file is attributed in ATTRIBUTION.md
  app-icons       regenerate shared app-icon exports for Linux, FreeBSD and Windows
  document-icons  regenerate the Part, Assembly, Drawing and Drawing Template file icons' exports
                  (Linux, FreeBSD, Windows, macOS) from assets/icons/documents/source
  icons           validate UI icon standards, discovery and review-tool behavior (Python 3.11+)
  plugin-examples [--run]
                  check that the plugin guide's examples (docs/book/plugin-examples) match the guide
                  and build them for wasm32-unknown-unknown; --run also wraps each as a component
                  and runs solidcraft-cli plugin test --require-cases on its package
  plugin-ui       write crates/ui-kit/plugin-ui/ (the plugin UI schema and control list) from the
                  UI kit's #[plugin] functions
  viewport-controls  audit viewport cases against registered commands and list coverage gaps
  features        list SolidCraft's commands by area in docs/features.md (from the registry)
  python          the Python client's generated bindings in python/src/solidcraft/_generated/ [--cli PATH] [--out DIR]
  typescript      the TypeScript client's generated bindings in typescript/src/generated/ [--cli PATH] [--out DIR]
  i18n [--check | --add-missing] [--no-registry | --cli <solidcraft-cli>]
                  report how complete the message catalogs in assets/locales are:
                  which messages a locale has not translated and which command labels the English
                  catalog cannot translate (so they stay English everywhere). --check fails when
                  there is a gap, for CI; --add-missing writes the uncovered command labels into
                  en.json under cmd.<command id> so only the translations are left to do
  oracle [--cli BIN]
                  replay the reference tests (tests/oracle/*/recipe.json), compare with each
                  case's expected.json and write docs/oracle.md (--cli: a solidcraft-cli
                  already built, instead of cargo run --release)
  kernel-cases [--area AREA] [--cli BIN] [--timeout S] [--jobs N] [--out DIR] [--known-failing FILE] [--validation MODE] [--coverage] [--export DIR] [--base-cli BIN [--accepted-base FILE]] [--base-results FILE [--versions-only]] [--kernel NAME [--strict]]
                  the kernel regression rig: run every case in tests/kernel-cases/<area>/<id>/ on
                  solidcore (one process each, killed after --timeout, default 180 s), grade it against
                  the case's own answer and write docs/kernel-cases.md; DIR (default
                  target/kernel-cases) gets results.json and dumps/<area>-<case>/, the inputs of
                  each failing kernel call (--cli: a solidcraft-cli already built);
                  --known-failing FILE: a regression gate instead of the report: fails on a case
                  that fails and FILE does not list, and on a listed case that passes
                  (tests/kernel-cases/<area>/KNOWN_FAILING, CI's Kernel rig workflow)
                  --validation MODE: when the kernel's full check runs on the cases' features:
                  each_step, each_feature (the default) or off (solidcraft-cli kernel-cases
                  --validation=MODE); with --ladder too
                  --ladder [--record REASON | --gate]: the complexity ladder instead
                  (tests/kernel-cases/ladder/ladder.json, tiers in order), graded and compared
                  with its timing golden (one case at a time unless --jobs), into
                  docs/kernel-ladder.md (DIR default target/kernel-ladder); --record re-measures
                  the golden and re-sorts each tier by time; --gate fails on any case whose status
                  or counts differ from the golden, instead of the report
                  --coverage: instead of running cases, fail on a registry command (the CLI's
                  `commands`, planned ones aside) that no recipe.json under tests/kernel-cases/
                  uses and tests/kernel-cases/EXEMPT does not list, and on a stale EXEMPT line
                  --export DIR: instead of the report, the corpus for solidcore's rig: each case's
                  kernel operations, operand records, fix set and expected values in
                  DIR/<area>/<case>.json and DIR/manifest.json, every case not expressible as
                  kernel input listed with its reasons; with --ladder too
                  --base-cli BIN: the speed and quality gate too (#26304): every case also runs on
                  BIN, the base's build (needs --cli), and the run fails on a case this build makes
                  dramatically slower (over 2x and 0.25 s, confirmed by more runs) or worse (2x the
                  kernel calls, an open or 2x denser mesh, 2x the faces); results in DIR/perf.json;
                  --accepted-base FILE: the base's tests/kernel-cases/SLOWDOWNS_ACCEPTED, whose
                  lines are history (only this change's new lines accept a slowdown); with --ladder too
                  --base-results FILE --versions-only: the result-number check alone, against main's
                  recorded results.json (pull requests and merge groups): a feature whose bodies
                  differ from main's with the same inputs and result numbers fails; no time compared
                  --kernel NAME: every case runs with SOLIDCRAFT_KERNEL=NAME (--cli: a build with
                  that kernel, the loopback's or the probe's feature), results in DIR (default
                  target/kernel-cases-NAME) with each case's kernel and fallbacks to solidcore, and
                  no report; --strict: a case that passes with any fallback is `fallback` instead
  naming-corpus --kernel NAME [--loopback-operations] [--strict] [--report FILE]
                  the naming corpus on solidcore and on NAME (loopback, probe), each design
                  compared (identical, names differ, fails to build), the report in FILE (default
                  target/naming-corpus-NAME.txt); --loopback-operations: the loopback's operations
                  registered as the kernel asked first; --strict: fails unless every design is
                  identical
  kernel-compare DIR DIR...
                  kernel-cases runs on several kernels (their DIRs, the reference first) joined into
                  one table: per area and kernel, pass / refused / failed / fell back and the median
                  seconds of the passes, then the cases whose status differs from the reference's;
                  into target/kernel-compare/table.md and table.json
  perf [--base REF | --base-commit REF] [--cli BIN] [--base-cli BIN] [--area AREA]... [--ladder] [--all] [--jobs N]
                  the speed and quality gate before pushing, as the nightly runs it: the rig areas this change
                  reaches (CI's plan, from the files changed since REF's merge-base with HEAD, default
                  upstream/main; --base-commit REF: since REF itself, as a nightly finding names it), and the
                  ladder, on this tree's CLI and the base's (profiling builds, the base's in
                  target/perf-base, kept for an incremental build next time); fails on a case
                  dramatically slower or worse. Run it before you push a kernel speed change: CI
                  compares speed only nightly, on main
  known-failing --junit PATH... [--nextest-exit CODE] [--list FILE] [--quarantine FILE]
                  grade a nextest run's junit report (a file, or every .xml under a directory)
                  against the tests known to fail today on the default kernel,
                  tests/KNOWN_FAILING_TESTS (or FILE): fails
                  on a test that failed and is not listed, and on a listed test that passed
                  (fixed: take its line off); a listed test that did not run is neither. An empty
                  or cut-short report fails, and with --nextest-exit (nextest's exit code) so does
                  a report that disagrees with it. CI's test jobs run it after nextest
  action-matrix [--bless] [--results FILE] [--from DIR]
                  try every ordinary action on every face, edge, vertex and body of the design
                  corpus and compare with tests/action_matrix/baseline.json (--bless rewrites it;
                  --results keeps every outcome with its message; --from takes the outcomes of the
                  nightly shards' artifacts in DIR instead of running, and --bless then also
                  rewrites tests/action_matrix/costs.json). See docs/action-matrix.md
  book [--no-build]
                  generate docs/book's command reference and screenshots, then mdbook build
                  into target/book
  drawing-corpus (--manifest FILE | --count N [--seed S]) [--out DIR] [--json-out FILE] [--md-out FILE] [--standards asme,iso] [--timeout SECS] [--jobs N] [--only NAME] [--limit N] [--cli PATH] [--sufficiency-cmd CMD] [--keep-exports] [--no-fail]
                  run the headless drawing pipeline (ASME B 3rd-angle and ISO A3 1st-angle,
                  front/top/right + iso, auto dimensions, PDF/SVG export) and checkers
                  (drawing-standards, its re-measure pass, drawing-sufficiency hook) over a public
                  synthetic STEP manifest; defaults to tools/synthetic-step/drawing-l0.toml
  drawing-standards (--scene FILE | --design FILE | --step FILE) [--standard asme|asme_inch|iso] [--drawing ID_OR_NAME] [--sheet NAME] [--cli PATH] [--pdf FILE] [--svg FILE] [--dxf FILE] [--export-dir DIR] [--sufficiency] [--remeasure] [--json] [--json-out FILE] [--no-fail]
                  check a drawing's paper scene (drawing.scene) and optional exports against ASME Y14 /
                  ISO 128 / 129 / 5455 / 5457 / AWS A2.4 drafting standards rules; separate from
                  drawing.check. Optional passes check missing and redundant dimensions or re-measure paper values.
  external-corpus [--bless WHY] [--only NAME] [--cli PATH]
                  import the real-world STEP files listed in tests/external-corpus.toml and
                  check body counts, total volumes and areas within tolerances and time and
                  memory budgets (#1397); run nightly by the External corpus workflow, not by
                  ci (it downloads from the internet). --bless re-records the expected values
                  in the manifest with the reason given
  licences [--check]
                  write THIRD-PARTY-LICENSES.txt (the licences of every shipped crate, embedded
                  in the programs); --check only reports when it is out of date: pull requests
                  leave it alone, it is rewritten for each release
  symbols BIN --out FILE
                  write the gzip symbol index the macOS app bundle carries for crash reports
                  (docs/crash-reports.md): the stripped app's text symbols, by offset from its
                  image base; BIN is one architecture's binary, not the universal one
  fold-pending    fold assets/locales/pending/*.json into the catalogs and attribution/pending/*.md
                  into ATTRIBUTION.md, and delete them (run for each release; other pull requests add
                  the pending files instead of editing the shared ones)
  fmt [--check]   rustfmt over the workspace and its path dependencies (what `cargo fmt --all`
                  formats), a few files at a time: `cargo fmt --all` itself cannot start on
                  Windows, where its one command line is too long; --check only reports
  lists [--fix]   check that files many changes add to are sorted one item per line (the
                  message catalogs in assets/locales, tests/KNOWN_FAILING_TESTS); --fix sorts
                  the catalogs
  skills          check that AGENTS.md, skills/ and .agents/skills/ cite files, `cargo xtask` commands and skills
                  that exist, that the router table lists exactly the skills there are, and that
                  AGENTS.md and new skills stay short
  kernel-stub     the acceptance test of docs/design/kernel-layer.md §3: lists every edge from the
                  app's composition roots (solidcraft, solidcraft-cli) into solidcore's side (a
                  solidcore crate but cad-values and, until its schema moves, solidcore-record;
                  solidcore's adapter crates), each with its chain; with none left, cargo check of
                  the roots' `--no-default-features --features kernel-stub` build; and the same
                  edges in the tests (dev-dependencies included) of the crates between the roots
                  and the router, built without their defaults. Fails until that build compiles. Not
                  run in CI
  mesh-decisions  check that model decisions in crates/doc, crates/engine and crates/kernel-solidcore use exact
                  geometry: fails on a function outside display, export, previews and mesh bodies
                  that uses a mesh and xtask/mesh-decisions/ does not list, and on a listed one
                  that no longer does (the list only shrinks)
  app-geometry [--print] [--base REF]
                  check that apps compute no geometry: in every workspace crate outside solidcore/
                  and xtask (from cargo metadata), fails on a function that does vector maths,
                  component arithmetic on x/y/z, transcendentals or roots on coordinates, solves or
                  mesh queries, is new since the base (git merge-base HEAD REF with --base, which ci
                  --base passes on, else git merge-base HEAD origin/main, else HEAD~1) and
                  xtask/app-geometry.txt does not list; on a listed one that uses an operation more
                  often than its line says; and on a crate whose lines grew against the base's list
                  (a line moved to another crate). Reports unlisted sites from main, warns on stale or
                  too-high lines, prints the listed count per crate. --print writes the sites found,
                  in the list's format
  maths-copies [--print]
                  check that no app crate copies solidcore's maths: fails on a non-test function or
                  type in a workspace crate outside solidcore/ and xtask named in
                  xtask/maths-names.txt (each name with the solidcore item it copies) that
                  xtask/maths-copies.txt does not list, on a listed copy that is gone, and on a name
                  whose solidcore home defines no such item. --print writes today's copies
  raw-files [--print]
                  check that engine code reaches the disk through solidcraft_io::vfs: fails on a
                  non-test file of crates/engine/src that calls std::fs directly and
                  xtask/raw-files.txt does not list, and on a listed one that no longer does.
                  --print lists today's calls
  step-records [--base REF]
                  check xtask/step-records.txt, what SolidCraft does with each record type of STEP
                  AP242 on import (used, kept, named, helper, silent): fails on a record type that is
                  missing or listed twice, on one marked `used` that the reader does not name, on one
                  it names with another state, and when more are `silent` than at the base (git
                  merge-base HEAD REF with --base, else git merge-base HEAD origin/main, else HEAD~1)
  ui-text-ids [--add-imports] [--base REF]
                  check that new code reads interface text with tr!(id), not a string key
                  (tr(id), app.tr(id) with a literal): fails on a file with more string-key calls than at
                  the base (as app-geometry picks it); a branch started before #20255 is warned.
                  --add-imports instead puts back, in the files changed since the base, the
                  `use solidcraft_ui_text::tr` (and `format as trf`) lines #20255 removed
  test [CARGO ARGS] [-- TEST ARGS]
                  build the tests with the ci profile, then run every test binary at once
                  (and the doc tests alongside); SOLIDCRAFT_TEST_JOBS=N bounds concurrent test
                  and side commands for test/ci and splits each binary's test threads and action
                  matrix workers across the binaries in flight; explicit RUST_TEST_THREADS and
                  ACTION_MATRIX_JOBS overrides still win
  wasm            cargo check every library crate and the web app for wasm32-unknown-unknown
  web-offline [DIR]
                  write the web build's service worker (sw.js: offline use, updates); run by
                  Trunk after release builds of apps/solidcraft-web, or on a built site in DIR
  web-size [--site DIR] [--budget FILE]
                  the web build's wasm files (default: dist/web): raw, gzip and code-section sizes,
                  code by crate when a name section is left, against xtask/web-size-budget.toml;
                  fails on a wasm over its budget and prints the table to commit. Pages runs it on
                  the release build it publishes
  perf-big [-- TEST ARGS]
                  the big-design benchmark: a generated robot of about 2,500 bodies opened in
                  the headless app, each common interaction timed frame by frame (stalls over
                  50 ms counted), with nothing active, a component active and one isolated;
                  a table on stdout (crates/ui-egui/src/perf_big_tests.rs; SOLIDCRAFT_PERF_BIG_SCALE,
                  _ONLY and _JSON). Not part of ci
  web-api-test [--site DIR] [--smoke]  Test the real browser build (default: dist/web); --smoke checks startup, frames and opening a design
  web-offline-test [--site DIR]
                  check in headless Chrome that the web app works offline and updates to a new
                  build (a stand-in app, or the web build in DIR such as dist/web)
  fast [--base REF] [-p PACKAGE]... [--units ID,...] [--no-tests] [--list] [-- TEST ARGS]
                  a narrower check for while you work: what the change touches, against REF
                  (default origin/main; committed, uncommitted and untracked files). Formats,
                  runs the quick checks of ci, workspace clippy, and the tests of the packages
                  whose files changed (scripts/ci/affected.py --owners; heavy tests skipped).
                  When solidcore/ code changed: clippy of the whole solidcore workspace, the
                  tests of all its crates but goldens and solidcore-ops (those only when
                  changed) and solidcore's wasm check; --units runs the goldens of those kernel
                  units (a kernel change without it prints a hint). -p names the packages to
                  test instead; --list only prints what would run. Every step runs; the failures
                  are listed at the end. CI runs the full gate
  ci [--all | --affected [--list] [--without-times]] [--base REF] [--status-file PATH]
                  the check before a push: runs what the change needs. Always fmt --check,
                  assets, icons, licences --check, lists, skills, layers, shared, ui-containers, ui-modules,
                  mesh-decisions, app-geometry, maths-copies, raw-files, step-records, ui-text-ids, clippy -D warnings, then the tests with
                  the wasm check alongside, then web-offline-test when Chrome is installed; and, when the
                  branch (against the merge-base with REF, default origin/main) changes their
                  paths, i18n --check, kernel-cases --coverage, plugin-examples, the
                  design-format pending check and the kernel result pending check
                  (xtask/src/ci.rs, PATH_GATES). Prints what it runs
                  and skips and why; --all runs everything (stops at the first failing step).
                  --affected runs, instead of every test, those of the changed modules and the ones
                  that take CI under 1.5 s in the packages that depend on them (xtask/src/affected.rs),
                  and no clippy, tests or web-offline-test when no code changed; it needs
                  cargo-nextest, and gh, logged in, to download the times of CI's nightly run.
                  Without any times it stops, unless --without-times says to run every test the
                  change can reach, which can take several times as long.
                  --list prints what --affected would run
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let result = match args.first().map(String::as_str) {
        Some("layers") => match rest.first() {
            Some(&"--paths") => cmd_solidcore_paths(rest.get(1).copied()),
            Some(&"--kernel-coupling-shrink") => cmd_kernel_coupling(true),
            Some(&"--kernel-coupling-print") => cmd_kernel_coupling(false),
            _ => kernel_coupling::parse_base(&rest).and_then(cmd_layers),
        },
        Some("shared") => shared::run(&root()),
        Some("ui-containers") => ui_containers::run(&root()),
        Some("ui-modules") => ui_modules::run(&root(), None),
        Some("package-includes") => package_includes::run(&root()),
        Some("assets") => assets::run(&root()),
        Some("icons") => icons::run(&root()),
        Some("app-icons") => app_icons::run(&root()),
        Some("document-icons") => document_icons::run(&root()),
        Some("viewport-controls") => ui_modules::viewport_controls(&root()),
        Some("features") => features::run(&root()),
        Some("python") => python::run(&root(), &rest),
        Some("typescript") => typescript::run(&root(), &rest),
        Some("i18n") => i18n::run(&root(), &rest),
        Some("kernel-cases") => kernel_cases::run(&rest),
        Some("kernel-compare") => kernel_compare::run(&rest),
        Some("naming-corpus") => naming_corpus::run(&rest),
        Some("perf") => kernel_perf::run_local(&rest),
        Some("known-failing") => known_failing::run(&root(), &rest),
        Some("oracle") => cmd_oracle(rest.iter().position(|a| *a == "--cli").and_then(|i| rest.get(i + 1)).copied()),
        Some("action-matrix") => {
            let arg = |name: &str| rest.iter().position(|a| *a == name).and_then(|i| rest.get(i + 1)).copied();
            cmd_action_matrix(rest.contains(&"--bless"), arg("--results"), arg("--from"))
        }
        Some("book") => book::run(&root(), !rest.contains(&"--no-build")),
        Some("drawing-corpus") => drawing_corpus::run(&root(), &rest),
        Some("drawing-standards") => drawing_standards::run(&root(), &rest),
        Some("external-corpus") => external_corpus::run(&root(), &rest),
        Some("licences") => licences::run(&root(), rest.contains(&"--check")),
        Some("symbols") => symbols::run(&root(), &rest),
        Some("fold-pending") => pending::run(&root()),
        Some("skills") => skills::run(&root()),
        Some("mesh-decisions") => mesh_decisions::run(&root()),
        Some("kernel-stub") => kernel_stub::run(&root()),
        Some("app-geometry") => app_geometry::run(&root(), &rest),
        Some("maths-copies") => maths_copies::run(&root(), &rest),
        Some("raw-files") => raw_files::run(&root(), &rest),
        Some("step-records") => step_records::run(&root(), &rest),
        Some("ui-text-ids") => ui_text_ids::run(&root(), &rest),
        Some("fmt") => match rest[..] {
            [] => rustfmt::run(&root(), false),
            ["--check"] => rustfmt::run(&root(), true),
            // A mistyped --check must not rewrite files.
            _ => Err("usage: cargo xtask fmt [--check]".into()),
        },
        Some("lists") => lists::run(&root(), rest.contains(&"--fix")),
        Some("test") => {
            let (cargo_args, test_args) = rest.iter().position(|a| *a == "--").map_or((&rest[..], &[][..]), |i| (&rest[..i], &rest[i + 1..]));
            test::run(cargo_args, test_args, vec![test::doc_tests(cargo_args, test_args)])
        }
        Some("ci") => ci::run(&root(), &rest),
        Some("fast") => fast::run(&root(), &rest),
        Some("plugin-examples") => plugin_examples::run(&root(), rest.contains(&"--run")),
        Some("plugin-ui") => cmd_plugin_ui(),
        Some("wasm") => cmd_wasm(),
        Some("web-offline") => web_offline::run(&root(), rest.first().copied()),
        Some("web-offline-test") => {
            let site = rest.iter().position(|a| *a == "--site").and_then(|i| rest.get(i + 1)).copied();
            web_offline_test::run(&root(), site, true)
        }
        Some("web-size") => web_size::run(&root(), &rest),
        Some("perf-big") => cmd_perf_big(&rest),
        Some("web-api-test") => {
            let site = rest.iter().position(|a| *a == "--site").and_then(|i| rest.get(i + 1)).copied().unwrap_or("dist/web");
            web_offline_test::run_api(site, rest.contains(&"--smoke"))
        }
        Some("-h" | "--help" | "help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// `cargo xtask perf-big`: the big-design benchmark (`perf_big` in ui-egui), built with the
/// `profiling` profile (release optimisation, incremental) and run alone so frames are timed
/// without other tests beside them.
fn cmd_perf_big(rest: &[&str]) -> Result<(), String> {
    let status = cargo()
        .args([
            "test",
            "--profile",
            "profiling",
            "-p",
            "solidcraft-ui-egui",
            "--lib",
            "perf_big_tests::perf_big",
            "--",
            "--ignored",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ])
        .args(rest.iter().filter(|a| **a != "--"))
        .status()
        .map_err(|e| format!("cargo: {e}"))?;
    if status.success() { Ok(()) } else { Err("perf-big failed".into()) }
}

/// Workspace root (parent of the xtask crate).
///
/// `cargo xtask` (`cargo run`) sets `CARGO_MANIFEST_DIR` for the process, so that names the
/// checkout the command runs in. The compile-time value is only a fallback for running the
/// binary directly: git worktrees that share one `CARGO_TARGET_DIR` share one `xtask` binary,
/// and its baked-in path names whichever worktree built it last.
pub fn root() -> PathBuf {
    root_from(std::env::var_os("CARGO_MANIFEST_DIR"), Path::new(env!("CARGO_MANIFEST_DIR")))
}

/// The workspace root from the runtime `CARGO_MANIFEST_DIR` (when set and not empty), else from
/// the compile-time one.
fn root_from(runtime: Option<OsString>, compiled: &Path) -> PathBuf {
    let here = match runtime.filter(|dir| !dir.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => compiled.to_path_buf(),
    };
    here.parent().map(Path::to_path_buf).unwrap_or(here)
}

/// The plugin UI files come from the kit's `#[plugin]` functions (`plugin_ui::KIT`); its staleness test writes them
/// when `SOLIDCRAFT_WRITE_PLUGIN_UI` is set, so the generator and the check are one piece of code.
fn cmd_plugin_ui() -> Result<(), String> {
    let mut c = cargo();
    c.args(["test", "-p", "solidcraft-ui-kit", "--lib", "plugin_ui::tests::generated_plugin_ui_files_are_current", "--", "--exact"])
        .env("SOLIDCRAFT_WRITE_PLUGIN_UI", "1");
    run(c, "cargo test -p solidcraft-ui-kit (writes crates/ui-kit/plugin-ui)")
}

pub fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    drop_package_env(&mut c, std::env::vars_os().map(|(name, _)| name));
    c
}

/// Keep xtask's own `CARGO_PKG_*` and `CARGO_MANIFEST_*` from the cargo it starts. `cargo xtask` runs with them set, and
/// `ring`'s build script asks to run again when they change: cargo started from xtask and cargo started from a shell,
/// sharing a target directory, each found the other's `ring` stale and rebuilt it and everything above it.
fn drop_package_env(c: &mut Command, names: impl Iterator<Item = OsString>) {
    for name in names {
        if name.to_str().is_some_and(|n| n.starts_with("CARGO_PKG_") || n.starts_with("CARGO_MANIFEST_")) {
            c.env_remove(name);
        }
    }
}

/// `cargo clippy --workspace --all-targets --profile ci -- -D warnings`, as CI runs it, in a target
/// directory of its own (`<target>/clippy`). Sharing the tests' target directory, a clippy run
/// after a test build (or the other way round) sometimes found `ring` changed and rebuilt it and
/// everything above it, `ureq` to the engine and the UI: about 5 minutes of clippy and 25 of test
/// build on a run that changed nothing.
pub fn clippy_workspace() -> (Command, &'static str) {
    (clippy(&["--workspace"]), "cargo clippy --workspace --all-targets --profile ci -- -D warnings")
}

/// Clippy over the `packages` (`--workspace`, or `-p` and a name), as CI runs it.
pub fn clippy(packages: &[&str]) -> Command {
    let mut c = cargo();
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| root().join("target"));
    c.env("CARGO_TARGET_DIR", target.join("clippy"));
    c.arg("clippy").args(packages).args(["--all-targets", "--profile", "ci", "--", "-D", "warnings"]);
    c
}

pub(crate) fn run(mut cmd: Command, what: &str) -> Result<(), String> {
    eprintln!("$ {what}");
    let status = cmd.status().map_err(|e| format!("{what}: failed to spawn: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{what}: exited with {status}")) }
}

pub fn metadata() -> Result<serde_json::Value, String> {
    let out = cargo().args(["metadata", "--format-version", "1", "--no-deps"]).output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

/// The full action matrix (apps/solidcraft-cli/tests/action_matrix.rs), with the ci profile.
fn cmd_action_matrix(bless: bool, results: Option<&str>, from: Option<&str>) -> Result<(), String> {
    let mut c = cargo();
    c.args([
        "test",
        "--profile",
        "ci",
        "-p",
        "solidcraft-cli",
        "--test",
        "action_matrix",
        "action_matrix_all",
        "--",
        "--exact",
        "--ignored",
        "--nocapture",
    ]);
    if bless {
        c.env("ACTION_MATRIX_BLESS", "1");
    }
    if let Some(r) = results {
        let p = std::path::absolute(r).map_err(|e| format!("{r}: {e}"))?;
        c.env("ACTION_MATRIX_RESULTS", p);
    }
    if let Some(d) = from {
        let p = std::path::absolute(d).map_err(|e| format!("{d}: {e}"))?;
        c.env("ACTION_MATRIX_MERGE", p);
    }
    run(c, "cargo test --profile ci -p solidcraft-cli --test action_matrix action_matrix_all")
}

/// `cargo xtask layers [--base REF]`; `base` is the ref the kernel-coupling ratchet judges against.
fn cmd_layers(base: Option<&str>) -> Result<(), String> {
    let meta = metadata()?;
    let crates = layers::from_metadata(&meta, Some(&root()))?;
    println!("Dependency layering (plan/architecture.md §3)\n");
    println!("{:<28} {:<14} workspace deps", "crate", "layer");
    for c in &crates {
        let ws: Vec<String> = c
            .deps
            .iter()
            .filter(|d| d.workspace)
            .map(|d| {
                let k = match d.kind {
                    layers::DepKind::Normal => "",
                    layers::DepKind::Dev => " (dev)",
                    layers::DepKind::Build => " (build)",
                };
                format!("{}{k}", layers::short_name(&d.name))
            })
            .collect();
        println!("{:<28} {:<14} {}", c.name, layers::describe(layers::classify(&c.name)), ws.join(", "));
    }
    let mut violations: Vec<String> = layers::check(&crates).iter().map(ToString::to_string).collect();
    let allow = std::fs::read_to_string(root().join(layers::SEAM_LIST)).map_err(|e| format!("{}: {e}", layers::SEAM_LIST))?;
    violations.extend(layers::seam_check(&crates, &allow, &layers::read_public(&root())?));
    let adapter = std::fs::read_to_string(root().join(layers::ADAPTER_LIST)).map_err(|e| format!("{}: {e}", layers::ADAPTER_LIST))?;
    violations.extend(layers::adapter_check(&crates, &adapter));
    violations.extend(layers::standalone_check(&layers::read_solidcore_manifests(&root())?));
    let cadmpeg = std::fs::read_to_string(root().join(layers::CADMPEG_LIST)).map_err(|e| format!("{}: {e}", layers::CADMPEG_LIST))?;
    let manifests = layers::read_all_manifests(&root())?;
    violations.extend(layers::cadmpeg_check(&manifests, &cadmpeg));
    violations.extend(layers::window_features_check(&manifests));
    // One scan of every path into a solidcore crate serves both ratchets: the non-public ones
    // (solidcore-paths.txt) and all of them in app crates (kernel-coupling.txt).
    let all = solidcore_paths::scan(&root(), &solidcore_paths::solidcore_idents(&layers::read_solidcore_manifests(&root())?), &[])?;
    let public = layers::parse_public(&layers::read_public(&root())?);
    let paths: std::collections::BTreeMap<String, usize> = all
        .iter()
        .map(|(c, sites)| (c.clone(), sites.iter().filter(|s| !solidcore_paths::is_public(&s.path, &public)).count()))
        .filter(|(_, n)| *n > 0)
        .collect();
    let baseline = std::fs::read_to_string(root().join(solidcore_paths::BASELINE)).map_err(|e| format!("{}: {e}", solidcore_paths::BASELINE))?;
    println!("\nPaths into solidcore internals, by crate ({}):", solidcore_paths::BASELINE);
    for (c, n) in &paths {
        println!("  {c:<26} {n}");
    }
    violations.extend(solidcore_paths::check(&paths, &baseline));
    let coupling = kernel_coupling::measure(&crates, &solidcore_paths::counts(&kernel_coupling::without_boundary(&all)));
    violations.extend(kernel_coupling_verdict(&coupling, &all, base)?);
    violations.extend(kernel_coupling::renamed(&meta, &root()));
    // Kernel modules inside the open maths crates (the T-spline module): only through the router.
    violations.extend(kernel_modules::check(&solidcore_paths::scan(&root(), &kernel_modules::idents(), &[])?));
    // Solidcore's body makers that the router re-exports with no facade of its own.
    violations.extend(router_gaps::check(&root())?);
    println!();
    if violations.is_empty() {
        println!("OK: {} crates, no layering or solidcore seam violations.", crates.len());
        Ok(())
    } else {
        println!("{} violation(s):", violations.len());
        for v in &violations {
            println!("  - {v}");
        }
        Err(format!("{} layering violation(s)", violations.len()))
    }
}

/// The kernel-coupling ratchet (xtask/src/kernel_coupling.rs): against the merge base with
/// origin/main, or with `base_ref` (`--base REF`), so main's drift since a branch started never
/// fails it; on main itself it only warns; with no git history, against the allowlist. Returns the
/// failures.
fn kernel_coupling_verdict(
    coupling: &kernel_coupling::Coupling,
    all: &std::collections::BTreeMap<String, Vec<solidcore_paths::Site>>,
    base_ref: Option<&str>,
) -> Result<Vec<String>, String> {
    let root = root();
    println!(
        "\nApp crates' coupling to solidcore: {} direct dependencies, {} references in {} crates",
        coupling.deps.len(),
        coupling.refs.values().sum::<usize>(),
        coupling.refs.len()
    );
    let on_main = std::env::var("GITHUB_REF").is_ok_and(|r| r == "refs/heads/main");
    let Some(base) = kernel_coupling::find_base(&root, on_main, base_ref)? else {
        println!("no git base: judging against {}", kernel_coupling::ALLOWLIST);
        let allowlist = std::fs::read_to_string(root.join(kernel_coupling::ALLOWLIST)).map_err(|e| format!("{}: {e}", kernel_coupling::ALLOWLIST))?;
        let verdict = kernel_coupling::check(coupling, &allowlist);
        if !verdict.shrunk.is_empty() {
            println!("the coupling fell below {} (`cargo xtask layers --kernel-coupling-shrink` lowers it):", kernel_coupling::ALLOWLIST);
            for s in &verdict.shrunk {
                println!("  - {s}");
            }
        }
        return Ok(verdict.errors);
    };
    let idents = solidcore_paths::solidcore_idents(&layers::read_solidcore_manifests(&root)?);
    let (files, manifests) = kernel_coupling::touched(&root, &base.rev, &idents, all)?;
    let verdict = kernel_coupling::judge(coupling, &files, &manifests);
    println!("judging what this tree adds to {} ({})", &base.rev[..base.rev.len().min(10)], base.how);
    for s in &verdict.shrunk {
        println!("  coupling fell: {s}");
    }
    if base.mode == kernel_coupling::Mode::Warn {
        let gha = std::env::var_os("GITHUB_ACTIONS").is_some();
        for e in &verdict.errors {
            if gha {
                // One annotation line: GitHub ends a workflow command at the first newline.
                println!("::warning title=Kernel coupling rose on main::{}", e.replace('\n', "%0A"));
            } else {
                println!("warning (main, not a failure): {e}");
            }
        }
        return Ok(Vec::new());
    }
    Ok(verdict.errors)
}

/// `cargo xtask layers --kernel-coupling-shrink`: lower xtask/kernel-coupling.txt to today's
/// coupling (never adds or raises a line). `--kernel-coupling-print`: print today's coupling in the
/// allowlist's format, without writing.
fn cmd_kernel_coupling(write: bool) -> Result<(), String> {
    let meta = metadata()?;
    let crates = layers::from_metadata(&meta, Some(&root()))?;
    let all = solidcore_paths::scan(&root(), &solidcore_paths::solidcore_idents(&layers::read_solidcore_manifests(&root())?), &[])?;
    let now = kernel_coupling::measure(&crates, &solidcore_paths::counts(&kernel_coupling::without_boundary(&all)));
    if !write {
        print!("{}", kernel_coupling::render(&now));
        return Ok(());
    }
    let path = root().join(kernel_coupling::ALLOWLIST);
    let old = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", kernel_coupling::ALLOWLIST))?;
    let new = kernel_coupling::shrink(&now, &old);
    if new == old {
        println!("{} is already at today's coupling", kernel_coupling::ALLOWLIST);
    } else {
        std::fs::write(&path, new).map_err(|e| format!("{}: {e}", kernel_coupling::ALLOWLIST))?;
        println!("lowered {}", kernel_coupling::ALLOWLIST);
    }
    Ok(())
}

/// `cargo xtask layers --paths [crate path]`: every path into solidcore internals the layers check
/// counts, `file:line path`, for one crate or all.
fn cmd_solidcore_paths(only: Option<&str>) -> Result<(), String> {
    let sites = solidcore_paths::scan(
        &root(),
        &solidcore_paths::solidcore_idents(&layers::read_solidcore_manifests(&root())?),
        &layers::parse_public(&layers::read_public(&root())?),
    )?;
    for (c, list) in &sites {
        if only.is_some_and(|o| o.trim_end_matches('/') != c) {
            continue;
        }
        println!("{c}: {}", list.len());
        for s in list {
            println!("  {}:{} {}", s.file, s.line, s.path);
        }
    }
    Ok(())
}

/// Features with no reference case yet, and the tests that check them against hand-computed
/// geometry.
const NO_ORACLE: [(&str, &str); 5] = [
    ("Boss (draft, root fillet, hole, ribs)", "post, hole and rib volumes (`boss_with_hole_fillet_and_ribs`)"),
    ("Lip / Groove", "band offsets and groove clearance on a shelled box (`lip_and_groove_on_a_shelled_box`, `groove_takes_the_rule_clearance`)"),
    ("Snap Fit", "arm and catch volume, hook direction (`snap_fit_arm_and_catch`)"),
    ("Rest", "rectangle, round, hollow and drafted pads (`rest_pads`)"),
    (
        "Plastic Rules (manage, assign)",
        "library values, Thickness-based values, rule draft as the boss default (`plastic_rules_library_edit_and_assign`)",
    ),
];

/// Replay every reference case in tests/oracle, compare with its expected.json and write
/// docs/oracle.md. Fails when a case fails, unless its expected.json names the issue that
/// tracks it (`known_failure`); a known failure that passes fails too, so the mark is removed.
fn cmd_oracle(cli: Option<&str>) -> Result<(), String> {
    let dir = root().join("tests/oracle");
    let mut cases: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("recipe.json").is_file())
        .collect();
    cases.sort();
    if cases.is_empty() {
        return Err(format!("no cases with recipe.json in {}", dir.display()));
    }
    let mut cmd = match cli {
        Some(bin) => {
            let mut c = Command::new(bin);
            c.current_dir(root());
            c
        }
        None => {
            let mut c = cargo();
            c.args(["run", "-q", "--release", "-p", "solidcraft-cli", "--"]);
            c
        }
    };
    cmd.args(["oracle", "--json"]);
    for c in &cases {
        cmd.arg(c.strip_prefix(root()).unwrap_or(c));
    }
    let out = cmd.output().map_err(|e| format!("solidcraft-cli: {e}"))?;
    let results: serde_json::Value =
        serde_json::from_slice(&out.stdout).map_err(|e| format!("oracle JSON: {e}\n{}", String::from_utf8_lossy(&out.stderr)))?;
    let list = results.as_array().cloned().unwrap_or_default();
    let expected = |case: &str| -> serde_json::Value {
        std::fs::read_to_string(dir.join(case).join("expected.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    };
    let (mut pass, mut missing, mut known, mut failed, mut fixed) = (0, 0, 0, Vec::new(), Vec::new());
    let mut sources: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut rows = String::new();
    for r in &list {
        let case = r["case"].as_str().unwrap_or("");
        let want = expected(case);
        let source = want["source"].as_str().unwrap_or("none yet").to_string();
        let source_kind = source.split_whitespace().next().unwrap_or("").to_string();
        *sources.entry(if want.is_null() { "none yet".into() } else { source_kind }).or_default() += 1;
        let ok = r["pass"].as_bool().unwrap_or(false);
        let issue = want["known_failure"].as_str().map(str::to_string);
        let status = match (ok, want.is_null(), &issue) {
            (_, true, _) => {
                missing += 1;
                "no expected values yet".to_string()
            }
            (true, _, Some(i)) => {
                fixed.push(format!("{case} ({i})"));
                format!("pass (marked known failure {i}: remove the mark)")
            }
            (true, _, None) => {
                pass += 1;
                "pass".to_string()
            }
            (false, _, Some(i)) => {
                known += 1;
                format!("known failure ({i})")
            }
            (false, _, None) => {
                failed.push(case.to_string());
                "**FAIL**".to_string()
            }
        };
        let mut notes: Vec<String> = r["checks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| !c["ok"].as_bool().unwrap_or(false))
            .map(|c| format!("{}: got {} want {}", c["check"].as_str().unwrap_or(""), c["got"], c["want"]))
            .collect();
        if let Some(e) = r["error"].as_str().filter(|_| !want.is_null()) {
            notes.push(e.to_string());
        }
        if let Some(n) = want["note"].as_str() {
            notes.push(n.to_string());
        }
        let how = want["method"].as_str().unwrap_or("");
        let surface = r["checks"]
            .as_array()
            .and_then(|cs| cs.iter().find(|c| c["check"] == "surface_distance_mm"))
            .and_then(|c| Some((c["got"]["max"].as_f64()?, c["got"]["mean"].as_f64()?, c["got"]["worst_at"].as_array()?.clone())))
            .map(|(max, mean, at)| {
                let at: Vec<String> = at.iter().filter_map(|x| x.as_f64()).map(|x| format!("{x:.1}")).collect();
                format!("{max:.3} / {mean:.4} (worst at {})", at.join(", "))
            })
            .unwrap_or_default();
        rows += &format!("| {case} | {source} | {status} | {surface} | {} | {} |\n", how.replace('|', "/"), notes.join("; ").replace('|', "/"));
    }
    let counts: Vec<String> = sources.iter().map(|(k, v)| format!("{v} {k}")).collect();
    let mut md = format!(
        "# Reference tests\n\nGenerated by `cargo xtask oracle`. Each case in [`tests/oracle/`](../tests/oracle/) is a part described by our own `recipe.json`. SolidCraft replays the recipe through its command engine and compares the result with `expected.json`: body count, volume and area (relative tolerance 1e-3 unless the case states another), centre of mass and bounding box (within 1e-3 of the part's size), face count where the geometry fixes it, and, where the case has a `reference.stl`, the sampled symmetric (Hausdorff) distance between the two surfaces and the principal second moments of both triangulations. Cases with a `sweep.json` also change dimensions, rebuild and compare against the analytic reference at the same values. Every rebuilt part is also exported as STEP, validated and read back.\n\nWhere the expected values come from (the **Source** column):\n\n- **analytic**: closed-form geometry worked out by hand (prisms, cylinders, cones, spheres, tori and Pappus' theorems, fillets on straight edges with a constant radius or one varying along the edge, sheet-metal bends as annular sectors). The scripts in [`tools/oracle-analytic/`](../tools/oracle-analytic/) compute them and give the formulas.\n- **freecad &lt;version&gt;**: the same recipe built with FreeCAD's public Python scripting API by [`tools/freecad-oracle/`](../tools/freecad-oracle/), an independent kernel run as an external program. FreeCAD is not a dependency of SolidCraft. Where the two kernels legitimately build a different shape (for example the corner patch where fillets meet), only volume and area are compared, within the tolerance the case states.\n\nNo expected value comes from a commercial CAD product.\n\n**{pass} / {} cases pass**; sources: {}. {known} known failure(s) tracked in issues; {missing} case(s) without expected values yet.\n\n| Case | Source | Result | Surface distance mm (max / mean) | Method | Notes |\n|---|---|---|---|---|---|\n",
        list.len(),
        counts.join(", ")
    );
    md += &rows;
    md += "\n## Not covered by a reference case\n\n| Feature | Tested by |\n|---|---|\n";
    for (feature, test) in NO_ORACLE {
        md += &format!("| {feature} | {test} |\n");
    }
    std::fs::write(root().join("docs/oracle.md"), md).map_err(|e| format!("docs/oracle.md: {e}"))?;
    println!("oracle: {pass}/{} cases pass, {known} known failures, {missing} without expected values → docs/oracle.md", list.len());
    if !failed.is_empty() {
        return Err(format!("{} case(s) failed: {}", failed.len(), failed.join(", ")));
    }
    if !fixed.is_empty() {
        return Err(format!("now passing, remove `known_failure` from expected.json: {}", fixed.join(", ")));
    }
    Ok(())
}

/// Never break wasm: every layered crate (everything below the apps) and the web app must
/// build for the browser.
fn cmd_wasm() -> Result<(), String> {
    let (c, n) = wasm_check()?;
    run(c, &format!("cargo check --target wasm32-unknown-unknown ({n} crates)"))?;
    println!("wasm: {n} crates build for wasm32-unknown-unknown");
    Ok(())
}

/// The wasm check and how many crates it covers. It uses the ci profile so the host build
/// scripts and proc macros built for clippy and the tests are reused.
fn wasm_check() -> Result<(Command, usize), String> {
    let crates = layers::from_metadata(&metadata()?, Some(&root()))?;
    let mut set: Vec<String> = crates
        .iter()
        .filter(|c| matches!(layers::classify(&c.name), Some(layers::Class::Layer(_) | layers::Class::Shared)))
        .map(|c| c.name.clone())
        .collect();
    set.push("solidcraft-web".into());
    set.push("ui-kit-gallery".into());
    let mut c = cargo();
    c.args(["check", "--target", "wasm32-unknown-unknown", "--profile", "ci"]);
    for p in &set {
        c.args(["-p", p]);
    }
    wasm_compiler::set(&mut c)?;
    Ok((c, set.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_includes_resolves_literals_concat_and_test_cfg() {
        let package = Path::new("/package");
        let file = Path::new("/package/src/lib.rs");
        for source in [
            "const X: &str = include_str!(\"../../outside\");",
            "#[path = \"../../outside.rs\"] mod outside;",
            "const X: &str = include_str!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../outside\"));",
        ] {
            let errors = package_includes::scan(package, file, source).unwrap();
            assert_eq!(errors.len(), 1);
            assert!(errors[0].contains("lib.rs:1:"));
        }
        for source in [
            "const X: &str = include_str!(\"../local\");",
            "#[cfg(test)] mod tests { const X: &str = include_str!(\"../../outside\"); }",
            "include!(concat!(env!(\"OUT_DIR\"), \"/generated.rs\"));",
        ] {
            assert!(package_includes::scan(package, file, source).unwrap().is_empty());
        }
    }

    #[test]
    fn cargo_does_not_inherit_xtasks_package_variables() {
        let mut c = Command::new("cargo");
        let names = ["CARGO_PKG_NAME", "CARGO_MANIFEST_DIR", "CARGO_TARGET_DIR", "CARGO", "PATH"];
        drop_package_env(&mut c, names.into_iter().map(OsString::from));
        let removed: Vec<_> = c.get_envs().filter(|(_, value)| value.is_none()).map(|(name, _)| name.to_owned()).collect();
        assert_eq!(removed, ["CARGO_MANIFEST_DIR", "CARGO_PKG_NAME"]);
    }

    #[test]
    fn root_prefers_the_runtime_manifest_dir() {
        let compiled = Path::new("/built/here/xtask");
        let runtime = Some(OsString::from("/run/there/xtask"));
        assert_eq!(root_from(runtime, compiled), PathBuf::from("/run/there"));
    }

    #[test]
    fn root_falls_back_to_the_compiled_manifest_dir() {
        let compiled = Path::new("/built/here/xtask");
        assert_eq!(root_from(None, compiled), PathBuf::from("/built/here"));
        assert_eq!(root_from(Some(OsString::new()), compiled), PathBuf::from("/built/here"));
    }
}
