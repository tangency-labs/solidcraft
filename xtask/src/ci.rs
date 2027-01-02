//! `cargo xtask ci`: the check before a push. It always runs the repository checks, clippy, the
//! tests and the wasm check, and adds the checks CI runs only for some paths when the branch
//! changes those paths: the files that differ from the merge-base with the base (`origin/main`,
//! else `main`), committed, uncommitted or untracked. `--all` runs every check whatever changed.
//!
//! `--affected` runs the tests the change is likely to break instead of the whole workspace's
//! (`affected.rs`), and no clippy, tests or web-offline-test when no code changed. `--list` prints
//! what it would run, and stops. It needs the test times of CI's nightly run, and stops at once when it
//! can't get them, unless `--without-times` says to run every test the change can reach.
//!
//! [`PATH_GATES`] is the one place that says which paths need which check.
//!
//! Each step that runs is numbered as it starts and timed as it ends (`ci: [7/18] clippy -D
//! warnings: ok in 3m12s`), and a failure names its step. `--status-file PATH` also keeps one
//! line of JSON about the current step in that file, for scripts and agents that watch a run.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

const USAGE: &str = "usage: cargo xtask ci [--all | --affected [--list] [--without-times]] [--base REF] [--status-file PATH]";

/// A check that runs only when the branch changes one of `globs`.
pub struct Gate {
    /// The check: `cargo xtask <check>`, or a script path from the repository root.
    pub check: &'static str,
    /// Paths from the repository root; `**` matches any folders, `*` stays within one.
    pub globs: &'static [&'static str],
    /// What those paths are, for the report.
    pub what: &'static str,
}

/// Path-selected checks. This mirrors CI's path filters: keep it in step with them.
/// - `i18n --check`: ci.yml's `repo-checks` job runs the catalog check, and its `tests` job the
///   command-label check when solidcraft-cli, solidcraft-ui-egui or xtask changes.
/// - `kernel-cases --coverage`: kernel-rig.yml's build job, when `COVERAGE` in
///   scripts/ci/kernel_rig_plan.py matches (the command registry or the cases).
/// - `plugin-examples`: ci.yml's `wasm` job, for the plugin guide and its examples.
/// - `scripts/test-format-pending.sh`: ci.yml's `repo-checks` job (and lists.yml).
/// - `scripts/test-result-versions-pending.sh`: ci.yml's `repo-checks` job (and lists.yml).
pub const PATH_GATES: &[Gate] = &[
    Gate {
        check: "i18n --check",
        globs: &["assets/locales/**", "crates/ui-egui/**", "crates/engine/src/cmd/**", "apps/solidcraft-cli/**", "xtask/src/i18n.rs"],
        what: "locale files or UI strings",
    },
    Gate {
        check: "kernel-cases --coverage",
        globs: &["crates/engine/src/cmd/**", "tests/kernel-cases/**", "xtask/src/kernel_cases.rs"],
        what: "command registrations or kernel cases",
    },
    Gate {
        check: "plugin-examples",
        globs: &["docs/book/plugin-examples/**", "docs/book/src/dev/plugins.md", "crates/craft-plugin/wit/**", "xtask/src/plugin_examples.rs"],
        what: "the plugin guide or its examples",
    },
    Gate {
        check: "scripts/test-format-pending.sh",
        globs: &[
            "crates/doc/src/format/**",
            "crates/doc/src/drawing/format/**",
            "crates/doc/build.rs",
            "scripts/fold-format-pending.sh",
            "scripts/format-names-in-tests.py",
            "scripts/test-format-pending.sh",
        ],
        what: "design-format change files",
    },
    Gate {
        check: "scripts/test-result-versions-pending.sh",
        globs: &[
            "crates/kernel/src/result_versions.rs",
            "crates/kernel/src/result_versions/**",
            "crates/kernel/build.rs",
            "scripts/fold-result-versions-pending.sh",
            "scripts/test-result-versions-pending.sh",
        ],
        what: "kernel result change files",
    },
];

/// The checks every run makes, in order, for the report.
const ALWAYS: &str = "fmt --check, assets, icons, licences --check, lists, skills, layers, shared, ui-containers, ui-modules, \
mesh-decisions, app-geometry, maths-copies, raw-files, step-records, ui-text-ids, clippy -D warnings, tests with the wasm check, web-offline-test (when Chrome is installed)";

#[derive(Debug, Default, PartialEq)]
struct Options {
    all: bool,
    /// Only the tests the change is likely to break.
    affected: bool,
    /// Print what `affected` selects, and stop.
    list: bool,
    /// Let `affected` run every test the change can reach, without asking CI for their times.
    without_times: bool,
    base: Option<String>,
    status_file: Option<PathBuf>,
}

fn parse(args: &[&str]) -> Result<Options, String> {
    let mut o = Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--all" => o.all = true,
            "--affected" => o.affected = true,
            "--list" => o.list = true,
            "--without-times" => o.without_times = true,
            "--base" => o.base = Some(it.next().ok_or(USAGE)?.to_string()),
            "--status-file" => o.status_file = Some(PathBuf::from(it.next().ok_or(USAGE)?)),
            other => return Err(format!("unknown argument `{other}`\n{USAGE}")),
        }
    }
    if o.all && o.affected {
        return Err(format!("--all runs everything and --affected does not: give one\n{USAGE}"));
    }
    if (o.list || o.without_times) && !o.affected {
        return Err(format!("{} goes with --affected\n{USAGE}", if o.list { "--list" } else { "--without-times" }));
    }
    Ok(o)
}

/// Whether `path` matches `glob` (see [`Gate::globs`]).
fn glob_match(glob: &str, path: &str) -> bool {
    if let Some(rest) = glob.strip_prefix("**/") {
        return glob_match(rest, path) || path.split_once('/').is_some_and(|(_, tail)| glob_match(glob, tail));
    }
    if glob == "**" {
        return true;
    }
    match glob.find('*') {
        None => glob == path,
        Some(i) => {
            let (head, tail) = (&glob[..i], &glob[i..]);
            let Some(path) = path.strip_prefix(head) else { return false };
            if tail.starts_with("**") {
                return glob_match(tail, path);
            }
            let tail = &tail[1..];
            // `*`: any run of characters within one folder.
            let seg_end = path.find('/').unwrap_or(path.len());
            (0..=seg_end).any(|n| glob_match(tail, &path[n..]))
        }
    }
}

/// The first changed path a gate's globs match.
fn first_match<'a>(gate: &Gate, paths: &'a [String]) -> Option<&'a str> {
    paths.iter().find(|p| gate.globs.iter().any(|g| glob_match(g, p))).map(String::as_str)
}

/// Which path gates run, each with the reason printed for it.
fn plan(paths: Option<&[String]>, all: bool) -> Vec<(&'static Gate, bool, String)> {
    PATH_GATES
        .iter()
        .map(|g| match (all, paths) {
            (true, _) => (g, true, "--all".to_string()),
            (false, None) => (g, true, "the changed files are unknown".to_string()),
            (false, Some(paths)) => match first_match(g, paths) {
                Some(p) => (g, true, format!("{} changed ({p})", g.what)),
                None => (g, false, format!("no change to {}", g.what)),
            },
        })
        .collect()
}

/// A built solidcraft-cli in the target directory: `profile`'s, when there is one.
fn built_cli(profile: &str) -> Option<PathBuf> {
    let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| crate::root().join("target"));
    let p = target.join(profile).join(format!("solidcraft-cli{}", std::env::consts::EXE_SUFFIX));
    p.is_file().then_some(p)
}

/// The ci-profile CLI the tests just built from this checkout, else a release one (possibly older).
fn cli() -> Option<String> {
    built_cli("ci").or_else(|| built_cli("release")).map(|p| p.to_string_lossy().into_owned())
}

fn i18n(root: &Path) -> Result<(), String> {
    match cli() {
        Some(c) => crate::i18n::run(root, &["--check", "--cli", &c]),
        None => crate::i18n::run(root, &["--check", "--no-registry"]),
    }
}

fn kernel_coverage(_: &Path) -> Result<(), String> {
    match cli() {
        Some(c) => crate::kernel_cases::run(&["--coverage", "--cli", &c]),
        None => crate::kernel_cases::run(&["--coverage"]),
    }
}

fn plugin_examples(root: &Path) -> Result<(), String> {
    crate::plugin_examples::run(root, false)
}

fn format_pending(root: &Path) -> Result<(), String> {
    let mut c = Command::new("bash");
    c.arg("scripts/test-format-pending.sh").current_dir(root);
    crate::run(c, "bash scripts/test-format-pending.sh")
}

fn result_versions_pending(root: &Path) -> Result<(), String> {
    let mut c = Command::new("bash");
    c.arg("scripts/test-result-versions-pending.sh").current_dir(root);
    crate::run(c, "bash scripts/test-result-versions-pending.sh")
}

/// A path gate's check, run from the repository root.
type Runner = fn(&Path) -> Result<(), String>;

/// The runner of a path gate's check; `None` when no such check exists.
fn runner(check: &str) -> Option<Runner> {
    match check {
        "i18n --check" => Some(i18n),
        "kernel-cases --coverage" => Some(kernel_coverage),
        "plugin-examples" => Some(plugin_examples),
        "scripts/test-format-pending.sh" => Some(format_pending),
        "scripts/test-result-versions-pending.sh" => Some(result_versions_pending),
        _ => None,
    }
}

/// The steps [`run`] always makes, whatever changed: one for each `p.step(` call there.
const ALWAYS_STEPS: usize = 20;

/// Those of them that only code can change: clippy, the tests and web-offline-test. `--affected`
/// leaves them out when no code changed.
const CODE_STEPS: usize = 3;

/// How many steps a run makes: the ones every run makes (without the code ones when `code` is
/// false) and the path gates that are on.
fn total_steps(plan: &[(&'static Gate, bool, String)], code: bool) -> usize {
    ALWAYS_STEPS - if code { 0 } else { CODE_STEPS } + plan.iter().filter(|(_, on, _)| *on).count()
}

/// A step's time as `42s`, `3m12s` or `1h02m05s`.
fn duration(secs: u64) -> String {
    match (secs / 3600, secs / 60 % 60, secs % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m{s:02}s"),
        (h, m, s) => format!("{h}h{m:02}m{s:02}s"),
    }
}

/// The status file's one line: the step, of how many, its name, `running`, `ok` or `failed`, and
/// the seconds it has taken.
fn status_line(step: usize, total: usize, name: &str, state: &str, secs: u64) -> String {
    let name = name.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{{\"step\":{step},\"total\":{total},\"name\":\"{name}\",\"state\":\"{state}\",\"seconds\":{secs}}}\n")
}

/// Numbers and times the steps of a run, and keeps the status file when there is one.
struct Progress {
    total: usize,
    done: usize,
    status_file: Option<PathBuf>,
}

impl Progress {
    /// Runs one step: its number and name before it, its time after it, its number in its error.
    fn step<T>(&mut self, name: &str, f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        self.done += 1;
        let (n, total) = (self.done, self.total);
        eprintln!("ci: [{n}/{total}] {name}");
        self.status(name, "running", 0);
        let start = Instant::now();
        let result = f();
        let secs = start.elapsed().as_secs();
        match result {
            Ok(v) => {
                eprintln!("ci: [{n}/{total}] {name}: ok in {}", duration(secs));
                self.status(name, "ok", secs);
                Ok(v)
            }
            Err(e) => {
                self.status(name, "failed", secs);
                Err(format!("ci: step {n}/{total} ({name}) failed after {}: {e}", duration(secs)))
            }
        }
    }

    /// Passes on what was found out before the first step. A failure goes to the status file as step 0,
    /// so that a file left by an earlier run does not still say that run's `ok`.
    fn before_steps<T>(&self, name: &str, found: Result<T, String>) -> Result<T, String> {
        found.inspect_err(|_| self.status(name, "failed", 0))
    }

    /// Rewrites the status file. A file that cannot be written never fails the run.
    fn status(&self, name: &str, state: &str, secs: u64) {
        if let Some(path) = &self.status_file {
            std::fs::write(path, status_line(self.done, self.total, name, state, secs)).ok();
        }
    }
}

/// The quick gates first, so they fail fast; the wasm check (and doc tests) run while the test
/// binaries do, which leaves cargo's build lock free. The path gates that read the command
/// registry run after the tests, which build the CLI.
pub fn run(root: &Path, args: &[&str]) -> Result<(), String> {
    let o = parse(args)?;
    let paths = if o.all {
        None
    } else {
        match crate::fast::changed_paths(root, o.base.as_deref()) {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("ci: cannot list the changed files ({e}); running every check");
                None
            }
        }
    };
    let affected = if o.affected {
        let paths = paths.as_deref().ok_or("--affected needs the changed files: name the branch to compare with, --base REF")?;
        let meta = crate::metadata()?;
        let reached = crate::affected::Reached::by(root, &meta, paths)?;
        if let Some(why) = crate::test_nextest::affected_refused().filter(|_| reached.has_tests() && !o.list) {
            return Err(why);
        }
        let ask = reached.needs_times() && !o.without_times;
        let times = if ask { crate::affected::Times::from_ci(root, &meta)? } else { Default::default() };
        let choice = reached.choose(&times);
        eprint!("{}", choice.report(&times, std::thread::available_parallelism().map_or(1, |n| n.get())));
        if o.list {
            return Ok(());
        }
        Some((choice, times))
    } else {
        None
    };
    let code = affected.as_ref().is_none_or(|(choice, _)| choice.code_changed());
    let plan = plan(paths.as_deref(), o.all);
    eprintln!("ci: always: {ALWAYS}");
    for (g, on, why) in &plan {
        eprintln!("ci: {} {}: {why}", if *on { "run " } else { "skip" }, g.check);
    }
    let on = |name: &str| plan.iter().any(|(g, run, _)| *run && g.check == name);
    let mut p = Progress { total: total_steps(&plan, code), done: 0, status_file: o.status_file.clone() };
    let gate = |p: &mut Progress, name: &str| -> Result<(), String> {
        if on(name) { p.step(name, || runner(name).map_or_else(|| Err(format!("no check named `{name}`")), |f| f(root))) } else { Ok(()) }
    };

    // The wasm check comes near the end: say now, not then, that its compiler is missing.
    p.before_steps("the wasm check's compiler", crate::wasm_compiler::find())?;
    p.step("fmt --check", || crate::rustfmt::run(root, true))?;
    p.step("assets", || crate::assets::run(root))?;
    p.step("icons", || crate::icons::run(root))?;
    p.step("licences --check", || crate::licences::run(root, true))?;
    p.step("lists", || crate::lists::run(root, false))?;
    p.step("skills", || crate::skills::run(root))?;
    gate(&mut p, "scripts/test-format-pending.sh")?;
    gate(&mut p, "scripts/test-result-versions-pending.sh")?;
    // The same base again (#22688): the kernel-coupling ratchet judges what this branch adds to it.
    p.step("layers", || crate::cmd_layers(o.base.as_deref()))?;
    p.step("package-includes", || crate::package_includes::run(root))?;
    // Built on their own only when the change can affect them, and their tests only built: the
    // workspace's test run below runs them (CI's shared-crates job runs them on their own).
    p.step("shared", || crate::shared::check(root, paths.as_deref(), crate::shared::Tests::Build))?;
    p.step("ui-containers", || crate::ui_containers::run(root))?;
    p.step("ui-modules", || crate::ui_modules::run(root, o.base.as_deref()))?;
    p.step("mesh-decisions", || crate::mesh_decisions::run(root))?;
    // The same base as the path-picked checks (#22688): a fork clone's `origin/main` may be weeks old.
    let base: Vec<&str> = o.base.as_deref().map(|b| vec!["--base", b]).unwrap_or_default();
    p.step("app-geometry", || crate::app_geometry::run(root, &base))?;
    p.step("maths-copies", || crate::maths_copies::run(root, &[]))?;
    p.step("raw-files", || crate::raw_files::run(root, &[]))?;
    p.step("step-records", || crate::step_records::run(root, &base))?;
    p.step("ui-text-ids", || crate::ui_text_ids::run(root, &base))?;
    if code {
        // No package depends on xtask, and it has no doc tests and no wasm build: a change that reaches
        // only it needs no more than its own clippy and tests.
        let only = affected.as_ref().and_then(|(choice, _)| choice.build_only());
        p.step("clippy -D warnings", || match only {
            Some(package) => {
                crate::run(crate::clippy(&["-p", package]), &format!("cargo clippy -p {package} --all-targets --profile ci -- -D warnings"))
            }
            None => {
                let (c, what) = crate::clippy_workspace();
                crate::run(c, what)
            }
        })?;
        p.step("tests with the wasm check", || {
            if let (Some(_), Some((choice, times))) = (only, &affected) {
                return crate::test_nextest::run_affected(choice, times, Vec::new());
            }
            let (wasm, n) = crate::wasm_check()?;
            let side = vec![(format!("wasm32-unknown-unknown check ({n} crates)"), wasm), crate::test::doc_tests(&[], &[])];
            match &affected {
                Some((choice, times)) => crate::test_nextest::run_affected(choice, times, side),
                None => crate::test_nextest::run_selected(side),
            }
        })?;
    }
    gate(&mut p, "i18n --check")?;
    gate(&mut p, "kernel-cases --coverage")?;
    gate(&mut p, "plugin-examples")?;
    if code {
        p.step("web-offline-test", || crate::web_offline_test::run(root, None, false))?;
    }
    let skipped: Vec<&str> = plan.iter().filter(|(_, run, _)| !run).map(|(g, _, _)| g.check).collect();
    if skipped.is_empty() {
        eprintln!("ci: all gates passed");
    } else {
        eprintln!("ci: all gates passed; skipped as this change does not need them: {} (--all runs them)", skipped.join(", "));
    }
    if affected.is_some() {
        eprintln!("ci: --affected ran the tests this change is likely to break, not all of them: the merge batch runs the rest");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table names only checks that exist: each has a runner, and is an xtask command in the
    /// usage text or a script in the repository. Each glob also starts at a real path.
    #[test]
    fn path_gates_name_only_checks_that_exist() {
        let root = crate::root();
        let commands = crate::skills::xtask_commands(crate::USAGE);
        for g in PATH_GATES {
            assert!(runner(g.check).is_some(), "{}: no runner for it in ci.rs", g.check);
            let first = g.check.split_whitespace().next().unwrap_or_default();
            assert!(commands.iter().any(|c| c == first) || root.join(first).is_file(), "{}: no such xtask command or script", g.check);
            for glob in g.globs {
                let fixed = glob.split('*').next().unwrap_or_default().trim_end_matches('/');
                assert!(root.join(fixed).exists(), "{}: {glob} names no path in the repository", g.check);
            }
        }
        assert!(runner("no-such-check").is_none());
    }

    #[test]
    fn globs_match_folders_and_files() {
        assert!(glob_match("assets/locales/**", "assets/locales/de.json"));
        assert!(glob_match("assets/locales/**", "assets/locales/pending/x.json"));
        assert!(!glob_match("assets/locales/**", "assets/icons/a.svg"));
        assert!(glob_match("tests/kernel-cases/**/recipe.json", "tests/kernel-cases/a/b/recipe.json"));
        assert!(glob_match("tests/kernel-cases/**/recipe.json", "tests/kernel-cases/recipe.json"));
        assert!(glob_match("crates/*/Cargo.toml", "crates/doc/Cargo.toml"));
        assert!(!glob_match("crates/*/Cargo.toml", "crates/doc/x/Cargo.toml"));
        assert!(glob_match("xtask/src/i18n.rs", "xtask/src/i18n.rs"));
        assert!(!glob_match("xtask/src/i18n.rs", "xtask/src/i18n.rs.bak"));
    }

    #[test]
    fn the_plan_runs_a_gate_only_for_its_paths() {
        let gates = |paths: &[&str]| -> Vec<&str> {
            let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
            plan(Some(&paths), false).into_iter().filter(|(_, on, _)| *on).map(|(g, _, _)| g.check).collect()
        };
        assert!(gates(&["docs/building.md"]).is_empty());
        assert_eq!(gates(&["assets/locales/en.json"]), ["i18n --check"]);
        assert_eq!(gates(&["crates/engine/src/cmd/solid.rs"]), ["i18n --check", "kernel-cases --coverage"]);
        assert_eq!(gates(&["tests/kernel-cases/EXEMPT"]), ["kernel-cases --coverage"]);
        assert_eq!(plan(None, false).iter().filter(|(_, on, _)| *on).count(), PATH_GATES.len());
        assert!(plan(Some(&[]), true).iter().all(|(_, on, _)| *on));
    }

    #[test]
    fn parse_reads_all_and_base() {
        assert_eq!(parse(&[]).unwrap(), Options::default());
        assert_eq!(parse(&["--all", "--base", "main"]).unwrap(), Options { all: true, base: Some("main".into()), ..Options::default() });
        assert_eq!(parse(&["--affected", "--list"]).unwrap(), Options { affected: true, list: true, ..Options::default() });
        assert!(parse(&["--all", "--affected"]).is_err());
        assert_eq!(parse(&["--affected", "--without-times"]).unwrap(), Options { affected: true, without_times: true, ..Options::default() });
        assert!(parse(&["--list"]).is_err());
        assert!(parse(&["--without-times"]).unwrap_err().starts_with("--without-times goes with --affected"));
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--base"]).is_err());
    }

    #[test]
    fn parse_reads_the_status_file() {
        assert_eq!(parse(&["--status-file", "ci.json"]).unwrap(), Options { status_file: Some("ci.json".into()), ..Options::default() });
        assert!(parse(&["--status-file"]).is_err());
    }

    /// Only the steps that run are counted: the ones every run makes, and the path gates that are on.
    #[test]
    fn the_numbering_counts_only_the_steps_that_run() {
        assert_eq!(total_steps(&plan(Some(&[]), false), true), ALWAYS_STEPS);
        assert_eq!(total_steps(&plan(Some(&[]), false), false), ALWAYS_STEPS - CODE_STEPS);
        assert_eq!(total_steps(&plan(Some(&["assets/locales/en.json".to_string()]), false), true), ALWAYS_STEPS + 1);
        assert_eq!(total_steps(&plan(None, true), true), ALWAYS_STEPS + PATH_GATES.len());
        // `ALWAYS_STEPS` is the number of steps `run` makes outside the path gates.
        let source = include_str!("ci.rs").split("#[cfg(test)]").next().unwrap_or_default();
        assert_eq!(source.matches("    p.step(\"").count(), ALWAYS_STEPS, "ALWAYS_STEPS must count the p.step calls in run");
    }

    /// A failure before the first step replaces what an earlier run left in the status file.
    #[test]
    fn a_failure_before_the_steps_reaches_the_status_file() {
        let file = std::env::temp_dir().join(format!("solidcraft-ci-status-before-{}.json", std::process::id()));
        let left = status_line(3, 3, "last", "ok", 9);
        std::fs::write(&file, &left).unwrap();
        let p = Progress { total: 3, done: 0, status_file: Some(file.clone()) };
        assert_eq!(p.before_steps("compiler", Ok::<_, String>(7)), Ok(7));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), left, "nothing to say yet");
        assert_eq!(p.before_steps("compiler", Err::<(), _>("missing".to_string())), Err("missing".to_string()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), status_line(0, 3, "compiler", "failed", 0));
        std::fs::remove_file(&file).ok();
    }

    /// A step takes the next number, passes its value on, and a failure names the step.
    #[test]
    fn a_step_is_numbered_and_a_failure_names_it() {
        let file = std::env::temp_dir().join(format!("solidcraft-ci-status-{}.json", std::process::id()));
        let mut p = Progress { total: 3, done: 0, status_file: Some(file.clone()) };
        assert_eq!(p.step("first", || Ok::<_, String>(7)), Ok(7));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), status_line(1, 3, "first", "ok", 0));
        let e = p.step("second", || Err::<(), _>("boom".to_string())).unwrap_err();
        assert_eq!(e, "ci: step 2/3 (second) failed after 0s: boom");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), status_line(2, 3, "second", "failed", 0));
        std::fs::remove_file(&file).ok();
        // A status file that cannot be written does not fail the step.
        let mut p = Progress { total: 1, done: 0, status_file: Some(std::env::temp_dir().join("solidcraft-no-such-folder").join("ci.json")) };
        assert_eq!(p.step("only", || Ok::<_, String>(())), Ok(()));
    }

    #[test]
    fn durations_and_the_status_line_read_plainly() {
        assert_eq!(duration(0), "0s");
        assert_eq!(duration(59), "59s");
        assert_eq!(duration(192), "3m12s");
        assert_eq!(duration(3600), "1h00m00s");
        assert_eq!(duration(3725), "1h02m05s");
        assert_eq!(
            status_line(7, 20, "clippy -D warnings", "running", 0),
            "{\"step\":7,\"total\":20,\"name\":\"clippy -D warnings\",\"state\":\"running\",\"seconds\":0}\n"
        );
        assert_eq!(
            status_line(1, 1, "a \"b\" \\ c", "ok", 61),
            "{\"step\":1,\"total\":1,\"name\":\"a \\\"b\\\" \\\\ c\",\"state\":\"ok\",\"seconds\":61}\n"
        );
    }
}
