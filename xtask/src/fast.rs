//! `cargo xtask fast`: the local check before a commit and a push. It checks what the change
//! touches and leaves the rest to CI, which runs the full gate on every pull request (and the
//! heavy tests in the merge queue).
//!
//! 1. The packages to test are the ones the change itself touches: the files that differ from
//!    the base (`origin/main`, else `main`), committed, uncommitted or untracked, mapped to
//!    packages by `scripts/ci/affected.py --owners` (CI's own mapping, without the packages
//!    that depend on them). `solidcore/` is a workspace of its own: its files map to its crates
//!    here.
//! 2. Format (`cargo xtask fmt`, and solidcore/ when it changed).
//! 3. The quick repository checks of `cargo xtask ci`: assets, lists, skills, layers,
//!    ui-containers, mesh-decisions, raw-files, step-records; shared, building each shared crate
//!    the change can affect on its own; licences when a manifest or the lockfile changed, icons
//!    when an icon file changed.
//! 4. `cargo clippy --workspace --all-targets --profile ci -- -D warnings`, as `cargo xtask ci`
//!    runs it (and reusing its build), so a change that breaks a dependent crate still fails.
//! 5. The selected packages' tests, with nextest's `ci` profile (no heavy tests), from the
//!    workspace's test build (`cargo xtask ci`'s), graded against tests/KNOWN_FAILING_TESTS.
//! 6. When solidcore/ code changed, as solidcore/AGENTS.md §4 asks: clippy over the whole
//!    solidcore workspace; the tests of every solidcore crate except `goldens` and
//!    `solidcore-ops` (the slow ones), which are tested only when the change touches them (a
//!    break often shows in a crate the change did not touch); solidcore's wasm check; and, for
//!    a kernel change, the goldens of the units named with `--units` (a hint when none are).
//!    The kernel rig and the publish dry run are left to CI.
//!
//! Every step runs even when one fails: all failures are listed at the end.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const USAGE: &str = "usage: cargo xtask fast [--base REF] [-p PACKAGE]... [--units ID,...] [--no-tests] [--list] [-- TEST ARGS]";

/// solidcore crates whose tests are slow (the goldens crate's own tests are about three quarters of
/// the suite's time, solidcore-ops' about a tenth): tested only when the change touches them.
const SOLIDCORE_SLOW: [&str; 2] = ["goldens", "solidcore-ops"];

/// solidcore crates that no goldens run reads: a change to only these is not a kernel change.
const SOLIDCORE_TOOLS: [&str; 2] = ["diagnostics", "xtask"];

/// The parsed command line.
#[derive(Debug, Default, PartialEq)]
struct Options {
    base: Option<String>,
    packages: Vec<String>,
    /// The kernel units whose goldens to run (the PR's `Units:` line).
    units: Vec<String>,
    no_tests: bool,
    /// Print what would be checked and tested, and stop.
    list: bool,
    test_args: Vec<String>,
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--base" => o.base = Some(it.next().ok_or(USAGE)?.to_string()),
            "-p" | "--package" => o.packages.push(it.next().ok_or(USAGE)?.to_string()),
            "--units" => {
                let list = it.next().ok_or(USAGE)?;
                for id in list.split(',').map(str::trim) {
                    if id.is_empty() {
                        return Err(format!("--units takes unit ids separated by commas, got `{list}`\n{USAGE}"));
                    }
                    o.units.push(id.to_string());
                }
            }
            "--no-tests" => o.no_tests = true,
            "--list" => o.list = true,
            "--" => {
                o.test_args = it.map(|s| s.to_string()).collect();
                break;
            }
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    Ok(o)
}

/// What the change touches.
#[derive(Debug, Default, PartialEq)]
struct Selection {
    /// The change can affect every workspace package (a manifest, the lockfile, scripts/, ...).
    full: bool,
    /// Workspace packages to test.
    packages: BTreeSet<String>,
    /// solidcore/ crates to check and test.
    solidcore: BTreeSet<String>,
    /// A solidcore/ file outside its crates and docs changed (its manifest, lockfile, fixtures).
    solidcore_other: bool,
}

pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let o = parse(args)?;
    let sc_root = root.join("solidcore");
    let base = base_ref(root, o.base.as_deref())?;
    let paths = changed_paths(root, Some(&base))?;
    let sc_dirs = if sc_root.join("Cargo.toml").is_file() { package_dirs(&metadata_of(solidcore_cargo(&sc_root))?)? } else { Vec::new() };
    let mut sel = if o.packages.is_empty() {
        let (sc_paths, rest): (Vec<String>, Vec<String>) = paths.iter().cloned().partition(|p| p.starts_with("solidcore/"));
        let (full, packages) = if rest.is_empty() { (false, BTreeSet::new()) } else { owners(root, &rest)? };
        let (solidcore, solidcore_other) = solidcore_owners(&sc_dirs, &sc_paths);
        Selection { full, packages, solidcore, solidcore_other }
    } else {
        explicit(&package_dirs(&crate::metadata()?)?, &sc_dirs, &o.packages)?
    };
    if sel.solidcore_other && sel.solidcore.is_empty() {
        // solidcore/AGENTS.md §4 tests solidcore itself for any kernel change.
        sel.solidcore.insert("solidcore".into());
    }
    let sc_names: BTreeSet<String> = sc_dirs.iter().map(|(_, n)| n.clone()).collect();
    let sc_tests = if o.packages.is_empty() { solidcore_suite(&sc_names, &sel.solidcore) } else { sel.solidcore.clone() };
    let kernel = kernel_changed(&sel);
    report(&paths, &sel, &sc_tests, kernel, &o.units);
    if o.list {
        for p in &paths {
            println!("  {p}");
        }
        return Ok(());
    }

    let mut failed: Vec<String> = Vec::new();
    let mut step = |name: &str, result: Result<(), String>| {
        if let Err(e) = result {
            eprintln!("fast: {name} failed: {e}");
            failed.push(name.to_string());
        }
    };
    let changed = |prefix: &str| paths.iter().any(|p| p.starts_with(prefix));

    step("fmt", crate::rustfmt::run(root, false));
    if !sel.solidcore.is_empty() {
        step("solidcore fmt", crate::rustfmt::run(&sc_root, false));
    }
    step("assets", crate::assets::run(root));
    step("lists", crate::lists::run(root, false));
    step("skills", crate::skills::run(root));
    step("layers", crate::cmd_layers(o.base.as_deref()));
    step("ui-containers", crate::ui_containers::run(root));
    step("ui-modules", crate::ui_modules::run(root, o.base.as_deref()));
    step("mesh-decisions", crate::mesh_decisions::run(root));
    step("raw-files", crate::raw_files::run(root, &[]));
    step("step-records", crate::step_records::run(root, &["--base", &base]));
    let manifests = paths.iter().any(|p| p == "Cargo.lock" || p == "Cargo.toml" || (p.ends_with("/Cargo.toml") && !p.starts_with("solidcore/")));
    step("shared", crate::shared::check(root, Some(&paths), crate::shared::Tests::Build));
    if manifests {
        step("licences --check", crate::licences::run(root, true));
    }
    if changed("crates/look/icons/") || changed("tests/tools/") {
        step("icons", crate::icons::run(root));
    }

    let code_changed = sel.full || !sel.packages.is_empty() || !sel.solidcore.is_empty();
    if code_changed {
        let (c, what) = crate::ci::shared_clippy_workspace();
        step("clippy", crate::run(c, what));
    } else {
        println!("fast: no code changed: no clippy or tests");
    }

    let nextest = has_nextest(crate::cargo());
    if o.no_tests {
        println!("fast: --no-tests: tests skipped");
    } else if !sel.packages.is_empty() {
        step("tests", workspace_tests(root, nextest, &sel.packages, &o.test_args));
    }
    if sel.full && !o.no_tests {
        println!("fast: the change can also affect packages whose files did not change: CI tests them all; name some with -p");
    }

    if !sel.solidcore.is_empty() {
        let mut c = solidcore_cargo(&sc_root);
        c.args(["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]);
        step("solidcore clippy", crate::run(c, "(solidcore) cargo clippy --workspace --all-targets -- -D warnings"));
        if !o.no_tests {
            // CI's profile for solidcore's tests: optimised, with debug assertions.
            let nextest = has_nextest(solidcore_cargo(&sc_root));
            step(
                "solidcore tests",
                run_tests(
                    solidcore_cargo(&sc_root),
                    "(solidcore) ",
                    nextest,
                    &["--cargo-profile", "goldens"],
                    &["--profile", "goldens"],
                    &sc_tests,
                    &o.test_args,
                ),
            );
        }
        let mut c = solidcore_cargo(&sc_root);
        c.args(["check", "-p", "solidcore", "--target", "wasm32-unknown-unknown"]);
        step("solidcore wasm", crate::run(c, "(solidcore) cargo check -p solidcore --target wasm32-unknown-unknown"));
    }
    if !o.units.is_empty() && !o.no_tests {
        let mut c = solidcore_cargo(&sc_root);
        c.args(goldens_args(&o.units));
        step("solidcore goldens", crate::run(c, &format!("(solidcore) cargo {}", goldens_args(&o.units).join(" "))));
    } else if kernel && o.units.is_empty() {
        println!("{}", units_hint());
    }

    if failed.is_empty() {
        println!("fast: all checks passed. CI runs the full gate; the merge queue the heavy tests.");
        Ok(())
    } else {
        Err(format!("{} failed: {}. Check whether each fails on main too before blaming the change.", failed.len(), failed.join(", ")))
    }
}

fn report(paths: &[String], sel: &Selection, sc_tests: &BTreeSet<String>, kernel: bool, units: &[String]) {
    let list = |s: &BTreeSet<String>| if s.is_empty() { "none".to_string() } else { s.iter().cloned().collect::<Vec<_>>().join(" ") };
    println!("fast: {} changed file(s)", paths.len());
    if sel.full {
        println!("fast: workspace: the change can affect every package (a manifest, the lockfile, scripts/, ...)");
    }
    println!("fast: workspace packages to test: {}", list(&sel.packages));
    if !sel.solidcore.is_empty() {
        println!("fast: solidcore crates changed: {}", list(&sel.solidcore));
        println!("fast: solidcore: clippy --workspace, wasm check, and the tests of: {}", list(sc_tests));
    }
    if !units.is_empty() {
        println!("fast: solidcore goldens of the units: {}", units.join(" "));
    } else if kernel {
        println!("{}", units_hint());
    }
}

/// The solidcore crates to test: every crate of its workspace except the slow ones
/// ([`SOLIDCORE_SLOW`]), which are tested only when they changed.
fn solidcore_suite(all: &BTreeSet<String>, changed: &BTreeSet<String>) -> BTreeSet<String> {
    if changed.is_empty() {
        return BTreeSet::new();
    }
    all.iter().filter(|c| !SOLIDCORE_SLOW.contains(&c.as_str()) || changed.contains(*c)).cloned().collect()
}

/// Whether the change is a kernel change, one whose goldens solidcore/AGENTS.md §4 asks for: a
/// solidcore crate other than its tools changed, or a code file outside its crates (manifest,
/// lockfile, unit statuses, fixtures).
fn kernel_changed(sel: &Selection) -> bool {
    sel.solidcore_other || sel.solidcore.iter().any(|c| !SOLIDCORE_TOOLS.contains(&c.as_str()))
}

/// `cargo` arguments, in solidcore/, that check the goldens of `units` (one run for all of them).
fn goldens_args(units: &[String]) -> Vec<String> {
    let mut a: Vec<String> = ["run", "--profile", "goldens", "-p", "goldens", "--"].iter().map(|s| s.to_string()).collect();
    for u in units {
        a.push("--unit".into());
        a.push(u.clone());
    }
    a.push("--goldens".into());
    a
}

fn units_hint() -> String {
    "fast: kernel files changed, but no --units, so no goldens run: name the units you touched (your PR's `Units:` line) with\n  \
     cargo xtask fast --units <id,...>\n\
     fast: solidcore/AGENTS.md §4 asks for the goldens of every unit you touched; CI runs them all."
        .to_string()
}

/// The changed files, relative to the repository root: the commits since the merge base with
/// `base`, uncommitted changes and untracked files.
pub(crate) fn changed_paths(root: &Path, base: Option<&str>) -> Result<Vec<String>, String> {
    let base = base_ref(root, base)?;
    let mut out = git(root, &["diff", "-z", "--no-renames", "--name-only", &format!("{base}...HEAD")])?;
    out.extend(git(root, &["diff", "-z", "--no-renames", "--name-only", "HEAD"])?);
    out.extend(git(root, &["ls-files", "-z", "--others", "--exclude-standard"])?);
    Ok(split_nul(&out))
}

/// The ref a change is compared with: `base` (`--base REF`), else `origin/main`, else `main`.
fn base_ref(root: &Path, base: Option<&str>) -> Result<String, String> {
    let found = base.or_else(|| {
        let exists = |b: &&str| git(root, &["rev-parse", "--verify", "-q", &format!("{b}^{{commit}}")]).is_ok();
        ["origin/main", "main"].into_iter().find(exists)
    });
    Ok(found.ok_or("no origin/main or main to compare with: pass --base REF")?.to_owned())
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = Command::new("git").args(args).current_dir(root).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
}

fn split_nul(bytes: &[u8]) -> Vec<String> {
    let set: BTreeSet<String> = bytes.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect();
    set.into_iter().collect()
}

/// The workspace packages the paths change, by CI's own mapping (`scripts/ci/affected.py`).
fn owners(root: &Path, paths: &[String]) -> Result<(bool, BTreeSet<String>), String> {
    let python = crate::icons::python()?;
    let (program, prefix) = python.split_first().ok_or("no Python command")?;
    let mut c = Command::new(program);
    c.args(prefix).args(["-I", "scripts/ci/affected.py", "--paths", "-", "--owners"]).current_dir(root);
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("affected.py: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(paths.join("\0").as_bytes()).map_err(|e| format!("affected.py: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("affected.py: {e}"))?;
    if !out.status.success() {
        return Err(format!("scripts/ci/affected.py failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    parse_owners(&String::from_utf8_lossy(&out.stdout))
}

fn parse_owners(out: &str) -> Result<(bool, BTreeSet<String>), String> {
    let field = |key: &str| out.lines().find_map(|l| l.strip_prefix(key)).ok_or_else(|| format!("affected.py printed no `{key}`"));
    let full = field("full=")? == "true";
    Ok((full, field("packages=")?.split_whitespace().map(str::to_string).collect()))
}

/// solidcore/ files that no build, test or goldens run reads (solidcore/scripts/ci/changes.sh's
/// DOCS_ONLY), relative to solidcore/.
fn solidcore_docs_only(path: &str) -> bool {
    ["docs/", "assets/"].iter().any(|d| path.starts_with(d)) || (!path.contains('/') && path.ends_with(".md"))
}

/// The solidcore crates the `solidcore/...` paths change, and whether another code file
/// (a manifest, the lockfile, fixtures, harness) changed.
fn solidcore_owners(dirs: &[(String, String)], paths: &[String]) -> (BTreeSet<String>, bool) {
    let mut crates = BTreeSet::new();
    let mut other = false;
    for path in paths.iter().filter_map(|p| p.strip_prefix("solidcore/")) {
        if let Some((_, name)) = dirs.iter().filter(|(d, _)| !d.is_empty() && path.starts_with(d.as_str())).max_by_key(|(d, _)| d.len()) {
            crates.insert(name.clone());
        } else if !solidcore_docs_only(path) {
            other = true;
        }
    }
    (crates, other)
}

/// The packages named with -p, each found in the workspace or in solidcore/.
fn explicit(ws: &[(String, String)], sc: &[(String, String)], names: &[String]) -> Result<Selection, String> {
    let mut sel = Selection::default();
    for n in names {
        if ws.iter().any(|(_, w)| w == n) {
            sel.packages.insert(n.clone());
        } else if sc.iter().any(|(_, s)| s == n) {
            sel.solidcore.insert(n.clone());
        } else {
            return Err(format!("no package `{n}` in the workspace or in solidcore/"));
        }
    }
    Ok(sel)
}

/// (directory relative to the workspace root with a trailing `/`, package name) of each package.
fn package_dirs(meta: &serde_json::Value) -> Result<Vec<(String, String)>, String> {
    let root = meta["workspace_root"].as_str().ok_or("cargo metadata: no workspace_root")?.replace('\\', "/");
    let root = format!("{}/", root.trim_end_matches('/'));
    let mut dirs = Vec::new();
    for p in meta["packages"].as_array().into_iter().flatten() {
        let (Some(name), Some(manifest)) = (p["name"].as_str(), p["manifest_path"].as_str()) else { continue };
        let manifest = manifest.replace('\\', "/");
        let Some(rel) = manifest.strip_prefix(&root) else { continue };
        let dir = rel.rsplit_once('/').map_or(String::new(), |(d, _)| format!("{d}/"));
        dirs.push((dir, name.to_string()));
    }
    Ok(dirs)
}

fn metadata_of(mut c: Command) -> Result<serde_json::Value, String> {
    c.args(["metadata", "--format-version", "1", "--no-deps"]);
    let out = c.output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

/// Cargo in solidcore/, with solidcore/rust-toolchain.toml choosing the toolchain: the toolchain
/// rustup chose for `cargo xtask` would otherwise win.
fn solidcore_cargo(dir: &Path) -> Command {
    let mut c = Command::new("cargo");
    c.current_dir(dir);
    for var in ["RUSTUP_TOOLCHAIN", "CARGO", "RUSTC", "CARGO_MANIFEST_DIR"] {
        c.env_remove(var);
    }
    c
}

fn has_nextest(mut c: Command) -> bool {
    c.args(["nextest", "--version"]).stdout(Stdio::null()).stderr(Stdio::null());
    c.status().is_ok_and(|s| s.success())
}

fn add_packages(c: &mut Command, packages: &BTreeSet<String>) {
    for p in packages {
        c.args(["-p", p]);
    }
}

fn flags(packages: &BTreeSet<String>) -> String {
    packages.iter().map(|p| format!("-p {p}")).collect::<Vec<_>>().join(" ")
}

/// nextest's `-E` for the selected workspace packages' tests, as CI runs them for a pull request:
/// the `ci` profile's default filter leaves out the heavy tests, and this the action matrix sample,
/// which pull requests leave to the merge queue too (.github/workflows/ci.yml, "Run tests").
fn workspace_filter(packages: &BTreeSet<String>) -> String {
    let packages: Vec<String> = packages.iter().map(|p| format!("package(={p})")).collect();
    format!("({}) & {}", packages.join(" | "), crate::test_nextest::NOT_MATRIX_SAMPLE)
}

/// The selected workspace packages' tests. With nextest it builds the whole workspace's tests, as
/// `cargo xtask ci` does, and runs only the selected packages' ones. `-p` would work out the
/// dependencies' features for those packages alone, which makes builds of their own beside the
/// workspace's: a change to the engine rebuilt solidcore and everything above it (23 minutes on a
/// 16-thread laptop) for tests that `cargo xtask ci` had just built. The results are graded
/// against tests/KNOWN_FAILING_TESTS as CI grades them, so a test known to fail doesn't fail the
/// step and one that passes now says to remove its line. Without nextest, `cargo test -p`.
fn workspace_tests(root: &Path, nextest: bool, packages: &BTreeSet<String>, extra: &[String]) -> Result<(), String> {
    if !nextest {
        return run_tests(crate::cargo(), "", false, &[], &["--profile", "ci"], packages, extra);
    }
    let filter = workspace_filter(packages);
    // `local-ci` (it inherits `ci`) sets no JUnit path of its own, so the overlay's wins; the
    // repository's `[profile.ci.junit]` would win over an overlay for `ci`.
    let (overlay, report) = crate::test_nextest::junit_overlay("local-ci")?;
    let mut c = crate::cargo();
    if let Some(stack) = crate::test::stack_env(std::env::var_os("RUST_MIN_STACK").as_deref()) {
        c.env("RUST_MIN_STACK", stack);
    }
    let default_threads = crate::test_nextest::default_threads();
    let threads = std::env::var_os("NEXTEST_TEST_THREADS").unwrap_or_else(|| default_threads.to_string().into());
    if std::env::var_os("ACTION_MATRIX_JOBS").is_none() {
        c.env("ACTION_MATRIX_JOBS", default_threads.to_string());
    }
    c.args([
        "nextest",
        "run",
        "--workspace",
        "--cargo-profile",
        "ci",
        "--profile",
        "local-ci",
        "--no-tests=pass",
        "--no-fail-fast",
        "--test-threads",
    ]);
    c.arg(&threads);
    c.args(["-E", &filter]);
    c.arg("--tool-config-file").arg(overlay);
    if !extra.is_empty() {
        c.arg("--").args(extra);
    }
    eprintln!("$ cargo nextest run --workspace --cargo-profile ci --profile local-ci -E '{filter}'");
    let status = c.status().map_err(|e| format!("cargo nextest: failed to spawn: {e}"))?;
    if !report.is_file() {
        // nextest stopped before it ran a test: a build error, which it has reported.
        return Err(format!("cargo nextest run: exited with {status}"));
    }
    crate::known_failing::grade_report(root, &report, status.code())
}

/// The packages' tests (each command line printed after `label`) with nextest (its options `nextest_args`) or, without it, `cargo test`
/// (its options `test_args`; nextest's filter of heavy tests then does not apply).
fn run_tests(
    mut c: Command,
    label: &str,
    nextest: bool,
    nextest_args: &[&str],
    test_args: &[&str],
    packages: &BTreeSet<String>,
    extra: &[String],
) -> Result<(), String> {
    // The 8 MiB test stack `cargo xtask test` gives (ui-egui's tests need it on Windows), unless
    // the caller set one.
    if let Some(stack) = crate::test::stack_env(std::env::var_os("RUST_MIN_STACK").as_deref()) {
        c.env("RUST_MIN_STACK", stack);
    }
    let what = if nextest {
        c.args(["nextest", "run", "--no-tests=pass"]).args(nextest_args);
        format!("{label}cargo nextest run {} {}", nextest_args.join(" "), flags(packages))
    } else {
        eprintln!("fast: cargo-nextest is not installed: cargo test runs the heavy tests too (https://nexte.st)");
        c.arg("test").args(test_args);
        format!("{label}cargo test {} {}", test_args.join(" "), flags(packages))
    };
    add_packages(&mut c, packages);
    if !extra.is_empty() {
        c.arg("--").args(extra);
    }
    crate::run(c, &what)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_packages_base_and_test_arguments() {
        let o = parse(&[
            "--base",
            "upstream/main",
            "-p",
            "a",
            "--package",
            "b",
            "--units",
            "u1, u2",
            "--units",
            "u3",
            "--no-tests",
            "--list",
            "--",
            "name",
            "--exact",
        ])
        .unwrap();
        assert_eq!(o.units, vec!["u1", "u2", "u3"]);
        assert_eq!(o.base.as_deref(), Some("upstream/main"));
        assert_eq!(o.packages, vec!["a", "b"]);
        assert!(o.no_tests && o.list);
        assert_eq!(o.test_args, vec!["name", "--exact"]);
        assert!(parse(&["--full"]).is_err());
        assert!(parse(&["-p"]).is_err());
        assert!(parse(&["--units"]).is_err());
        assert!(parse(&["--units", "a,,b"]).is_err());
    }

    #[test]
    fn reads_what_affected_py_prints() {
        assert_eq!(parse_owners("full=false\npackages=a b\n").unwrap(), (false, set(&["a", "b"])));
        assert_eq!(parse_owners("full=true\npackages=\n").unwrap(), (true, set(&[])));
        assert!(parse_owners("nonsense").is_err());
    }

    #[test]
    fn solidcore_paths_map_to_their_crate_and_docs_to_nothing() {
        let dirs =
            vec![("crates/solidcore/".to_string(), "solidcore".to_string()), ("crates/solidcore-ops/".to_string(), "solidcore-ops".to_string())];
        let paths = |ps: &[&str]| ps.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        let (crates, other) = solidcore_owners(
            &dirs,
            &paths(&["solidcore/crates/solidcore-ops/src/lib.rs", "solidcore/docs/x.md", "solidcore/assets/y.svg", "solidcore/README.md"]),
        );
        assert_eq!(crates, set(&["solidcore-ops"]));
        assert!(!other);
        let (crates, other) = solidcore_owners(&dirs, &paths(&["solidcore/Cargo.lock", "solidcore/fixtures/z/cases.json"]));
        assert!(crates.is_empty());
        assert!(other);
    }

    #[test]
    fn solidcore_tests_every_crate_but_the_slow_ones_unless_they_changed() {
        let all = set(&["goldens", "solidcore", "solidcore-convert", "solidcore-ops", "ssi", "xtask"]);
        // A change to one small crate tests the others too (a break often shows elsewhere).
        assert_eq!(solidcore_suite(&all, &set(&["ssi"])), set(&["solidcore", "solidcore-convert", "ssi", "xtask"]));
        assert_eq!(solidcore_suite(&all, &set(&["solidcore-ops"])), set(&["solidcore", "solidcore-convert", "solidcore-ops", "ssi", "xtask"]));
        assert_eq!(solidcore_suite(&all, &set(&["goldens", "solidcore-ops"])), all);
        assert!(solidcore_suite(&all, &set(&[])).is_empty());
    }

    #[test]
    fn a_kernel_change_wants_goldens_and_a_tool_change_does_not() {
        let sel = |crates: &[&str], other: bool| Selection { solidcore: set(crates), solidcore_other: other, ..Selection::default() };
        assert!(kernel_changed(&sel(&["solidcore"], false)));
        assert!(kernel_changed(&sel(&["xtask", "solidcore-ops"], false)));
        assert!(kernel_changed(&sel(&[], true)));
        assert!(!kernel_changed(&sel(&["xtask", "diagnostics"], false)));
        assert!(!kernel_changed(&sel(&[], false)));
        assert!(units_hint().contains("--units"));
    }

    #[test]
    fn workspace_tests_leave_out_what_pull_request_ci_leaves_out() {
        let ci = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/ci.yml")).unwrap();
        let not_sample = crate::test_nextest::NOT_MATRIX_SAMPLE;
        // The expression pull requests add to `default()` in ci.yml's "Run tests" step.
        assert!(ci.contains(&format!("base='default() & {not_sample}'")), "ci.yml no longer filters `{not_sample}`");
        assert_eq!(
            workspace_filter(&set(&["solidcraft-engine", "solidcraft-io"])),
            format!("(package(=solidcraft-engine) | package(=solidcraft-io)) & {not_sample}")
        );
    }

    #[test]
    fn goldens_run_once_for_every_unit() {
        assert_eq!(
            goldens_args(&["a".into(), "b*".into()]),
            vec!["run", "--profile", "goldens", "-p", "goldens", "--", "--unit", "a", "--unit", "b*", "--goldens"]
        );
    }

    #[test]
    fn named_packages_are_found_in_either_workspace() {
        let ws = vec![("crates/engine/".to_string(), "solidcraft-engine".to_string())];
        let sc = vec![("crates/solidcore/".to_string(), "solidcore".to_string())];
        let sel = explicit(&ws, &sc, &["solidcraft-engine".into(), "solidcore".into()]).unwrap();
        assert_eq!((sel.packages, sel.solidcore), (set(&["solidcraft-engine"]), set(&["solidcore"])));
        assert!(explicit(&ws, &sc, &["nope".into()]).is_err());
    }

    #[test]
    fn package_dirs_are_relative_to_the_workspace_root() {
        let meta = serde_json::json!({
            "workspace_root": "C:\\ws",
            "packages": [{"name": "a", "manifest_path": "C:\\ws\\crates\\a\\Cargo.toml"}, {"name": "root", "manifest_path": "C:\\ws\\Cargo.toml"}]
        });
        assert_eq!(package_dirs(&meta).unwrap(), vec![("crates/a/".to_string(), "a".to_string()), (String::new(), "root".to_string())]);
    }

    /// The checks that read the base get the one the changed files are listed against: in a clone
    /// without `origin/main` that is `main`, not the commit before the last.
    #[test]
    fn the_base_is_the_one_named_else_origin_main_else_main() {
        let dir = std::env::temp_dir().join(format!("sc-fast-base-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config = ["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"];
        let run = |args: &[&str]| git(&dir, &[&config[..], args].concat()).unwrap();
        run(&["init", "-q", "-b", "trunk"]);
        run(&["commit", "-q", "--allow-empty", "-m", "first"]);
        assert!(base_ref(&dir, None).unwrap_err().contains("pass --base REF"));
        assert_eq!(base_ref(&dir, Some("trunk")).unwrap(), "trunk");
        run(&["branch", "main"]);
        assert_eq!(base_ref(&dir, None).unwrap(), "main");
        run(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        assert_eq!(base_ref(&dir, None).unwrap(), "origin/main");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn nul_separated_paths_are_split_and_deduplicated() {
        assert_eq!(split_nul(b"b\0a\0\0b\0"), vec!["a", "b"]);
    }
}
