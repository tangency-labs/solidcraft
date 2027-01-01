//! The test step of `cargo xtask ci`: nextest, one process per test, when it is installed (else
//! `cargo xtask test`'s libtest runner, one process per binary). Reuse the built binaries so the
//! Wasm and doc-test jobs can use Cargo alongside the native run, without rebuilding native tests.
//!
//! Like a pull request's CI, it leaves out the heavy tests (the `ci` profile's default filter in
//! .config/nextest.toml) and the action matrix sample, which the merge queue runs;
//! `SOLIDCRAFT_TEST_HEAVY=1` runs them too.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::cargo;

/// Select the full-CI runner without changing `xtask test`'s argument forwarding: nextest when it
/// is installed, unless `SOLIDCRAFT_TEST_RUNNER` says otherwise or `SOLIDCRAFT_TEST_JOBS` asks
/// for libtest's bound on the test and side commands in flight.
pub fn run_selected(side: Vec<(String, Command)>) -> Result<(), String> {
    match std::env::var("SOLIDCRAFT_TEST_RUNNER") {
        Err(std::env::VarError::NotPresent) if std::env::var_os("SOLIDCRAFT_TEST_JOBS").is_some() => {
            eprintln!("ci: SOLIDCRAFT_TEST_JOBS is set: running each test binary with libtest within that bound, heavy tests included");
            crate::test::run(&[], &[], side)
        }
        Err(std::env::VarError::NotPresent) if installed() => run(side),
        Err(std::env::VarError::NotPresent) => {
            eprintln!(
                "ci: cargo-nextest is not installed: running each test binary with libtest, heavy tests included \
                 (https://nexte.st/docs/installation/pre-built-binaries/)"
            );
            crate::test::run(&[], &[], side)
        }
        Ok(value) if value == "libtest" => crate::test::run(&[], &[], side),
        Ok(value) if value == "nextest" => run(side),
        _ => Err("SOLIDCRAFT_TEST_RUNNER must be libtest or nextest".into()),
    }
}

/// Why `ci --affected` can't run here, if it can't: it needs nextest, to run single tests, and the two
/// settings that ask for the libtest runner can't be followed by it. They are refused rather than
/// ignored: someone who bounds the run wants to go on using the machine.
pub fn affected_refused() -> Option<String> {
    let set = |name: &str| std::env::var(name).ok();
    refused(installed(), set("SOLIDCRAFT_TEST_RUNNER").as_deref(), set("SOLIDCRAFT_TEST_JOBS").as_deref())
}

fn refused(installed: bool, runner: Option<&str>, jobs: Option<&str>) -> Option<String> {
    if runner.is_some_and(|r| r != "nextest") {
        return Some("--affected runs single tests, which needs nextest: unset SOLIDCRAFT_TEST_RUNNER".into());
    }
    if let Some(jobs) = jobs {
        return Some(format!(
            "--affected runs the tests with nextest, which SOLIDCRAFT_TEST_JOBS does not bound: unset it, and set \
             NEXTEST_TEST_THREADS={jobs} to run that many tests at once"
        ));
    }
    (!installed).then(|| "--affected needs cargo-nextest (https://nexte.st/docs/installation/pre-built-binaries/)".into())
}

/// Whether `cargo nextest` runs here.
pub fn installed() -> bool {
    let mut c = cargo();
    c.args(["nextest", "--version"]).stdout(Stdio::null()).stderr(Stdio::null());
    c.status().is_ok_and(|s| s.success())
}

/// Whether the run includes the heavy tests: `SOLIDCRAFT_TEST_HEAVY` is set (and not `0`).
fn heavy() -> bool {
    std::env::var_os("SOLIDCRAFT_TEST_HEAVY").is_some_and(|v| v != "0")
}

/// The action matrix sample, which pull requests leave to the merge queue
/// (.github/workflows/ci.yml, "Run tests"): left out with the heavy tests.
pub const NOT_MATRIX_SAMPLE: &str = "not (binary(action_matrix) & test(=action_matrix_sample))";

/// A `--tool-config-file` overlay that writes nextest profile `profile`'s JUnit report to a
/// file of this run's own under the target directory, and that file's path. Each run reads only
/// the report it wrote, never a stale or a concurrent run's.
pub fn junit_overlay(profile: &str) -> Result<(OsString, PathBuf), String> {
    // nextest needs an absolute `--tool-config-file`; a relative CARGO_TARGET_DIR is relative to
    // the workspace root, where xtask runs cargo.
    let target = crate::root().join(std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| "target".into()));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| format!("nextest run timestamp: {e}"))?;
    let dir = target.join("xtask-nextest").join(format!("{}-{}", std::process::id(), now.as_nanos()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    junit_overlay_in(&dir, profile)
}

fn junit_overlay_in(dir: &std::path::Path, profile: &str) -> Result<(OsString, PathBuf), String> {
    overlay_in(dir, profile, None)
}

/// [`junit_overlay_in`], which also gives the profile `filter` as its default filter. The choice of
/// `ci --affected` names thousands of tests, too many for a command line.
fn overlay_in(dir: &std::path::Path, profile: &str, filter: Option<&str>) -> Result<(OsString, PathBuf), String> {
    let report = dir.join("junit.xml");
    let config = dir.join("junit.toml");
    let report_path = report.to_str().ok_or("nextest JUnit path is not UTF-8")?;
    let path = toml::Value::String(report_path.into());
    let filter = filter.map(|f| format!("[profile.{profile}]\ndefault-filter = {}\n", toml::Value::String(f.into()))).unwrap_or_default();
    std::fs::write(&config, format!("{filter}[profile.{profile}.junit]\npath = {path}\n")).map_err(|e| format!("write {}: {e}", config.display()))?;
    let mut overlay = OsString::from("solidcraft:");
    overlay.push(config);
    Ok((overlay, report))
}

pub struct Prepared {
    pub cargo_metadata: PathBuf,
    pub binaries_metadata: PathBuf,
}

impl Prepared {
    pub fn command(&self, heavy: bool) -> Command {
        self.command_with_options(
            std::env::var_os("NEXTEST_TEST_THREADS"),
            std::env::var_os("ACTION_MATRIX_JOBS"),
            std::thread::available_parallelism().map_or(1, |n| n.get()),
            heavy,
        )
    }

    fn command_with_options(&self, threads: Option<OsString>, matrix_jobs: Option<OsString>, cpus: usize, heavy: bool) -> Command {
        let mut c = cargo();
        c.args(["nextest", "run", "--cargo-metadata"])
            .arg(&self.cargo_metadata)
            .arg("--binaries-metadata")
            .arg(&self.binaries_metadata)
            .args(["--profile", "local-ci"]);
        if heavy {
            c.arg("--ignore-default-filter");
        } else {
            c.args(["-E", NOT_MATRIX_SAMPLE]);
        }
        c.args(["--no-fail-fast", "--retries", "0", "--no-tests", "fail", "--test-threads"]);
        // A test per CPU, as CI runs them: a geometry test that also uses Rayon oversubscribes
        // the CPUs for a while, which costs less than leaving most of them idle (a bound of 4
        // ran the tests on a quarter of a 16-thread machine). NEXTEST_TEST_THREADS chooses
        // another concurrency without changing libtest's per-binary setting.
        let threads = threads.unwrap_or_else(|| cpus.max(1).to_string().into());
        // The matrix has its own child-process pool. A nextest slot reservation alone
        // does not bound it: without this it still spawns one worker per host CPU.
        // Leave invalid thread values to nextest's own diagnostic before tests start.
        let slots = match threads.to_str() {
            Some("num-cpus") => cpus,
            Some(value) => value.parse::<isize>().ok().map(|n| if n < 0 { cpus.saturating_sub(n.unsigned_abs()) } else { n as usize }).unwrap_or(1),
            None => 1,
        }
        .clamp(1, cpus.max(1));
        c.arg(threads).env("ACTION_MATRIX_JOBS", matrix_jobs.unwrap_or_else(|| slots.to_string().into()));
        if let Some(stack) = crate::test::stack_env(std::env::var_os("RUST_MIN_STACK").as_deref()) {
            c.env("RUST_MIN_STACK", stack);
        }
        c
    }
}

/// The `ci` profile's default filter in `.config/nextest.toml`: every test but the heavy ones.
fn ci_filter(root: &std::path::Path) -> Result<String, String> {
    let path = root.join(".config/nextest.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let config: toml::Table = text.parse().map_err(|e| format!("{}: {e}", path.display()))?;
    let filter = config.get("profile").and_then(|p| p.get("ci")).and_then(|p| p.get("default-filter")).and_then(|f| f.as_str());
    filter.map(str::to_string).ok_or_else(|| format!("{}: [profile.ci] has no default-filter", path.display()))
}

/// The tests of `cargo xtask ci --affected`, with the `side` jobs alongside, graded as [`run`]'s are.
pub fn run_affected(choice: &crate::affected::Choice, times: &crate::affected::Times, side: Vec<(String, Command)>) -> Result<(), String> {
    if !choice.has_tests() {
        // Asked for no test, nextest fails, as it should when a filter misses the ones there are.
        let failed: Vec<String> =
            side.into_iter().map(|job| run_job(job, check_status)).filter_map(|(label, r, _)| r.err().map(|e| format!("{label}: {e}"))).collect();
        return if failed.is_empty() { Ok(()) } else { Err(format!("failed: {}", failed.join(", "))) };
    }
    let prepared = prepare(choice.build_flags())?;
    let dir = prepared.cargo_metadata.parent().ok_or("nextest metadata has no folder")?;
    let filter = choice.filter(&ci_filter(&crate::root())?, times);
    let (overlay, report) = overlay_in(dir, "local-ci", Some(&filter))?;
    let mut native = prepared.command(false);
    native.arg("--tool-config-file").arg(overlay);
    execute(("nextest, affected tests".into(), native), side, |status| crate::known_failing::grade_report(&crate::root(), &report, status.code()))
}

pub fn run(side: Vec<(String, Command)>) -> Result<(), String> {
    let prepared = prepare(&["--workspace"])?;
    // Keep each JUnit report with its run's metadata so stale or concurrent runs cannot supply it.
    let dir = prepared.cargo_metadata.parent().ok_or("nextest metadata has no folder")?;
    let (overlay, report) = junit_overlay_in(dir, "local-ci")?;
    if heavy() {
        eprintln!("ci: SOLIDCRAFT_TEST_HEAVY: the heavy tests and the action matrix sample run too");
    } else {
        eprintln!(
            "ci: the heavy tests and the action matrix sample are left to the merge queue, as for a pull request; SOLIDCRAFT_TEST_HEAVY=1 runs them"
        );
    }
    let mut native = prepared.command(heavy());
    native.arg("--tool-config-file").arg(overlay);
    execute(("nextest full workspace".into(), native), side, |status| {
        // Nextest reserves exit code 100 for test failures. The report is graded only when it is a
        // whole one that agrees with that exit code; setup failures and signals are errors.
        crate::known_failing::grade_report(&crate::root(), &report, status.code())
    })
}

/// Builds the tests of `packages`, given as cargo's package and target flags.
pub fn prepare(packages: &[&str]) -> Result<Prepared, String> {
    let mut version = cargo();
    version.args(["nextest", "--version"]);
    capture(version, "cargo nextest --version")
        .map_err(|e| format!("{e}; install cargo-nextest first (https://nexte.st/docs/installation/pre-built-binaries/)"))?;
    let mut metadata = cargo();
    metadata.args(["metadata", "--format-version", "1", "--locked"]);
    let cargo_json = capture(metadata, "cargo metadata")?;
    let parsed: serde_json::Value = serde_json::from_slice(&cargo_json).map_err(|e| format!("Cargo metadata: {e}"))?;
    let target = parsed.get("target_directory").and_then(|v| v.as_str()).ok_or("Cargo metadata has no target_directory")?;
    let dir = PathBuf::from(target).join("xtask-nextest");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| format!("nextest run timestamp: {e}"))?;
    let dir = dir.join(format!("{}-{}", std::process::id(), now.as_nanos()));
    std::fs::create_dir(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let cargo_metadata = dir.join("cargo-metadata.json");
    std::fs::write(&cargo_metadata, cargo_json).map_err(|e| format!("write {}: {e}", cargo_metadata.display()))?;
    let mut build = cargo();
    build.args(["nextest", "list"]).args(packages);
    build.args(["--cargo-profile", "ci", "--locked", "--list-type", "binaries-only", "--message-format", "json"]);
    let binaries_json = capture(build, &format!("cargo nextest list {} (build the tests)", packages.join(" ")))?;
    let binaries_metadata = dir.join("binaries-metadata.json");
    // Retain both metadata files under target for diagnostics and reproducible listing.
    std::fs::write(&binaries_metadata, binaries_json).map_err(|e| format!("write {}: {e}", binaries_metadata.display()))?;
    Ok(Prepared { cargo_metadata, binaries_metadata })
}

fn capture(mut c: Command, label: &str) -> Result<Vec<u8>, String> {
    eprintln!("$ {label}");
    let out = c.stdin(Stdio::null()).stderr(Stdio::inherit()).output().map_err(|e| format!("{label}: {e}"))?;
    if out.status.success() { Ok(out.stdout) } else { Err(format!("{label}: {}", out.status)) }
}

/// Keep every gate running after failures, and stream native test names/times as they finish.
fn execute(
    native: (String, Command),
    side: Vec<(String, Command)>,
    grade_native: impl FnOnce(ExitStatus) -> Result<(), String> + Send,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let mut failures = Vec::new();
    std::thread::scope(|scope| {
        let tx_native = tx.clone();
        scope.spawn(move || {
            let _ = tx_native.send(run_job(native, grade_native));
        });
        scope.spawn(move || {
            for job in side {
                let _ = tx.send(run_job(job, check_status));
            }
        });
        for (label, result, seconds) in rx {
            match result {
                Ok(()) => eprintln!("ok    {label:<44} {seconds:6.1}s"),
                Err(e) => {
                    eprintln!("FAIL  {label:<44} {seconds:6.1}s  {e}");
                    failures.push(label);
                }
            }
        }
    });
    if failures.is_empty() { Ok(()) } else { Err(format!("failed: {}", failures.join(", "))) }
}

fn run_job((label, mut c): (String, Command), grade: impl FnOnce(ExitStatus) -> Result<(), String>) -> (String, Result<(), String>, f64) {
    let started = Instant::now();
    let result = c.stdin(Stdio::null()).status().map_err(|e| e.to_string()).and_then(grade);
    (label, result, started.elapsed().as_secs_f64())
}

fn check_status(status: ExitStatus) -> Result<(), String> {
    if status.success() { Ok(()) } else { Err(status.to_string()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A setting that `--affected` can't follow stops it, and says what to set instead.
    #[test]
    fn affected_refuses_the_settings_it_cannot_follow() {
        assert_eq!(refused(true, None, None), None);
        assert_eq!(refused(true, Some("nextest"), None), None);
        assert!(refused(false, None, None).unwrap().contains("needs cargo-nextest"));
        assert!(refused(true, Some("libtest"), None).unwrap().contains("unset SOLIDCRAFT_TEST_RUNNER"));
        let jobs = refused(true, None, Some("2")).unwrap();
        assert!(jobs.contains("SOLIDCRAFT_TEST_JOBS") && jobs.contains("NEXTEST_TEST_THREADS=2"), "{jobs}");
    }

    /// The JUnit overlay names the report for `local-ci`, which `cargo xtask ci` and `cargo xtask
    /// fast` run: nextest prefers the repository's settings to a tool's, so the overlay's path wins
    /// only while `local-ci` sets none of its own (`ci`'s, which it inherits, gives way).
    #[test]
    fn local_ci_leaves_its_junit_path_to_the_overlay() {
        let path = crate::root().join(".config/nextest.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        let config: toml::Value = toml::from_str(&text).unwrap();
        let local_ci = &config["profile"]["local-ci"];
        assert_eq!(local_ci["inherits"].as_str(), Some("ci"));
        assert!(local_ci.get("junit").is_none(), "{}: [profile.local-ci.junit] would hide xtask's report", path.display());
    }

    /// Pull requests (`ci`) leave out the nightly tests too: the `ci-merge` profile's default
    /// filter, which ci.yml runs in the merge queue and on main, is in `ci`'s word for word.
    #[test]
    fn nightly_tests_are_left_out_of_pull_requests_too() {
        let path = crate::root().join(".config/nextest.toml");
        let config: toml::Value = toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let filter = |profile: &str| config["profile"][profile]["default-filter"].as_str().unwrap_or_default().trim().to_owned();
        let (pr, merge) = (filter("ci"), filter("ci-merge"));
        assert_eq!(config["profile"]["ci-merge"]["inherits"].as_str(), Some("ci"));
        assert!(merge.starts_with("not ("), "{}: ci-merge's default-filter leaves out the nightly tests", path.display());
        assert!(pr.ends_with(&format!("& {merge}")), "{}: ci's default-filter must end with `& <ci-merge's default-filter>`", path.display());
    }

    #[cfg(unix)]
    #[test]
    fn local_ci_fixture() {
        if std::env::var_os("SOLIDCRAFT_XTASK_NEXTEST_FIXTURE").is_some() {
            run_selected(Vec::new()).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn local_ci_grades_the_nextest_report() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("solidcraft-xtask-nextest-junit-{}", std::process::id()));
        let target = dir.join("build");
        fs::create_dir_all(dir.join("tests")).unwrap();
        fs::write(dir.join("tests/QUARANTINED_TESTS"), "").unwrap();
        fs::write(dir.join("metadata.json"), serde_json::json!({"target_directory": target}).to_string()).unwrap();
        let fake_cargo = dir.join("cargo");
        fs::write(
            &fake_cargo,
            r#"#!/bin/sh
set -eu
case "$*" in
  "nextest --version") echo "cargo-nextest fixture" ;;
  "metadata "*) cat metadata.json ;;
  "nextest list "*) echo '{}' ;;
  "nextest "*)
    run=
    config=
    for arg do
      case "$arg" in
        run) run=1 ;;
        solidcraft:*) config=${arg#solidcraft:} ;;
      esac
    done
    [ "$run" = 1 ]
    report=build/nextest/local-ci/junit.xml
    if [ -n "$config" ]; then
      report=$(awk -F '"' '
        /^\[profile\.local-ci\.junit\]/ { junit=1; next }
        /^\[/ { junit=0 }
        junit && /^[[:space:]]*path[[:space:]]*=/ { print $2; exit }
      ' "$config")
      [ -n "$report" ]
    fi
    touch nextest-ran
    if [ -f report.xml ]; then
      mkdir -p "$(dirname "$report")"
      mv report.xml "$report"
    fi
    exit "$FIXTURE_NEXTEST_STATUS"
    ;;
  *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        fs::set_permissions(&fake_cargo, fs::Permissions::from_mode(0o700)).unwrap();

        let failure = r#"<testcase name="case"><failure>fixture failure</failure></testcase>"#;
        let pass = r#"<testcase name="case"/>"#;
        let known = "fixture::case Synthetic tracked failure\n";
        let cases = [
            ("known failure", known, Some(failure), "100", true),
            ("missing report after a previous failure", known, None, "100", false),
            ("unlisted failure", "", Some(failure), "100", false),
            ("fixed failure", known, Some(pass), "0", false),
            ("ordinary pass", "", Some(pass), "0", true),
            ("missing report after a previous pass", "", None, "0", false),
            ("nextest error", known, Some(failure), "2", false),
        ];
        let mut results = Vec::new();
        for (label, known, testcase, status, expected) in cases {
            fs::write(dir.join("tests/KNOWN_FAILING_TESTS"), known).unwrap();
            let report = dir.join("report.xml");
            if let Some(testcase) = testcase {
                fs::write(&report, format!(r#"<testsuites><testsuite name="fixture">{testcase}</testsuite></testsuites>"#)).unwrap();
            }
            let out = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "test_nextest::tests::local_ci_fixture", "--nocapture"])
                .env("SOLIDCRAFT_XTASK_NEXTEST_FIXTURE", "1")
                .env("SOLIDCRAFT_TEST_RUNNER", "nextest")
                .env("CARGO_MANIFEST_DIR", dir.join("xtask"))
                .env("CARGO", &fake_cargo)
                .env("FIXTURE_NEXTEST_STATUS", status)
                .output()
                .unwrap();
            assert!(dir.join("nextest-ran").is_file(), "{label}: the fixture did not run nextest: {out:?}");
            fs::remove_file(dir.join("nextest-ran")).unwrap();
            results.push((label, expected, out));
        }
        fs::remove_dir_all(dir).unwrap();
        for (label, expected, out) in results {
            assert_eq!(out.status.success(), expected, "{label}: {}", String::from_utf8_lossy(&out.stderr));
        }
    }

    #[test]
    fn local_ci_does_not_stop_on_failure_or_retry_failures_and_runs_heavy_tests_when_asked() {
        let p = Prepared { cargo_metadata: "cargo.json".into(), binaries_metadata: "binaries.json".into() };
        for heavy in [false, true] {
            let c = p.command_with_options(Some("3".into()), None, 16, heavy);
            let args: Vec<_> = c.get_args().map(|s| s.to_string_lossy().into_owned()).collect();
            assert!(args.windows(2).any(|s| s == ["--profile", "local-ci"]));
            assert_eq!(args.iter().any(|s| s == "--ignore-default-filter"), heavy);
            assert_eq!(args.windows(2).any(|s| s == ["-E", NOT_MATRIX_SAMPLE]), !heavy);
            assert!(args.iter().any(|s| s == "--no-fail-fast"));
            assert!(args.windows(2).any(|s| s == ["--retries", "0"]));
            assert!(args.windows(2).any(|s| s == ["--no-tests", "fail"]));
            assert!(args.windows(2).any(|s| s == ["--test-threads", "3"]));
            assert!(!args.iter().any(|s| s == "--workspace" || s == "--cargo-profile"));
        }
    }

    #[test]
    fn matrix_workers_follow_the_effective_nextest_budget() {
        let p = Prepared { cargo_metadata: "cargo.json".into(), binaries_metadata: "binaries.json".into() };
        for (cpus, threads, expected) in [
            (16, None, "16"),
            (2, None, "2"),
            (1, None, "1"),
            (16, Some("1"), "1"),
            (16, Some("6"), "6"),
            (16, Some("num-cpus"), "16"),
            (16, Some("-2"), "14"),
            (2, Some("-8"), "1"),
            (2, Some("8"), "2"),
        ] {
            let c = p.command_with_options(threads.map(Into::into), None, cpus, false);
            assert_eq!(c.get_envs().find(|(k, _)| *k == "ACTION_MATRIX_JOBS").and_then(|(_, v)| v), Some(std::ffi::OsStr::new(expected)));
        }
        let c = p.command_with_options(Some("3".into()), Some("2".into()), 16, false);
        assert_eq!(c.get_envs().find(|(k, _)| *k == "ACTION_MATRIX_JOBS").and_then(|(_, v)| v), Some(std::ffi::OsStr::new("2")));
    }

    #[test]
    fn subprocess_fixture() {
        let Some(path) = std::env::var_os("SOLIDCRAFT_XTASK_TEST_MARKER") else { return };
        std::fs::write(path, b"ran").unwrap();
        assert_ne!(std::env::var("SOLIDCRAFT_XTASK_TEST_FAIL").ok().as_deref(), Some("1"), "intentional child-process failure");
    }

    fn fixture(path: &std::path::Path, fail: bool) -> Command {
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "test_nextest::tests::subprocess_fixture", "--test-threads=1"])
            .env("SOLIDCRAFT_XTASK_TEST_MARKER", path)
            .env("SOLIDCRAFT_XTASK_TEST_FAIL", if fail { "1" } else { "0" })
            // Keep nested libtest reports out of the parent harness transcript.
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c
    }

    #[test]
    fn subprocess_regressions_leave_one_unambiguous_test_report() {
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "test_nextest::tests::failures_propagate_without_skipping_later_side_gates", "--test-threads=1"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let stdout = String::from_utf8(out.stdout).unwrap();
        assert_eq!(stdout.lines().filter(|line| line.starts_with("test result:")).count(), 1, "{stdout:?}");
        assert!(!stdout.contains("test test_nextest::tests::subprocess_fixture"), "{stdout:?}");
    }

    #[test]
    fn failures_propagate_without_skipping_later_side_gates() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        for (native_fails, side_fails, expected) in [(true, false, Some("native")), (false, true, Some("first")), (false, false, None)] {
            let dir = std::env::temp_dir().join(format!("solidcraft-xtask-nextest-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir_all(&dir).unwrap();
            let native = dir.join("native");
            let first = dir.join("first");
            let last = dir.join("last");
            let result = execute(
                ("native".into(), fixture(&native, native_fails)),
                vec![("first".into(), fixture(&first, side_fails)), ("last".into(), fixture(&last, false))],
                check_status,
            );
            assert_eq!(result, expected.map_or(Ok(()), |label| Err(format!("failed: {label}"))));
            assert!(native.is_file() && first.is_file() && last.is_file());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
