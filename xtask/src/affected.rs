//! `cargo xtask ci --affected`: the tests a change is likely to break, instead of the whole
//! workspace's.
//!
//! It runs, of the tests a pull request runs (no heavy tests, `.config/nextest.toml`):
//! - every test of the modules whose files changed, and of the test programs (`tests/NAME.rs`). A package whose tests take under
//!   [`SMALL_PACKAGE`] in all runs whole, and so does one where the change cannot be put down to a
//!   module (its root file, its manifest, or only data files changed);
//! - of the changed packages and every package that depends on them, the tests that take under
//!   [`QUICK`].
//!
//! `scripts/ci/affected.py` maps files to packages, as it does for CI. A test's time is the one it
//! took in CI's last nightly run on main, which runs them all: the same for everyone, so the same
//! change runs the same tests on a fast machine and on a slow one. `gh` downloads that run's report,
//! and `target/ci-test-times/` keeps it until the next. Without any report it stops and says how to get
//! one; `--without-times` runs every test the change can reach. A test that is not in the report runs.
//! It is a guess, not a proof: the merge batch runs every dependent's tests.
//!
//! Why these rules: on 341 pull requests whose own CI run failed between 19 November and 28 December
//! 2026, they would have shown a failure in 86 % of them for less than a quarter of the suite's test
//! time. The changed packages alone (`cargo xtask fast`) would have in 75 %, for a third of the time.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use quick_xml::Reader;
use quick_xml::events::Event;

/// A dependent's test runs when it takes less than this in CI, in seconds.
const QUICK: f64 = 1.5;

/// A changed package whose tests take less than this in CI together, in seconds, runs whole.
const SMALL_PACKAGE: f64 = 600.0;

/// Where CI runs.
const CI_REPOSITORY: &str = "tangency-labs/solidcraft";

/// What runs of one changed package.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Whole,
    /// The tests whose name contains one of these module paths, and all those of these test programs
    /// (`tests/NAME.rs`): the names of their tests don't hold the file's.
    Some {
        modules: BTreeSet<String>,
        programs: BTreeSet<String>,
    },
}

/// What a change selects.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The packages whose own files changed.
    changed: BTreeMap<String, Part>,
    /// Those and every package that depends on one.
    reached: BTreeSet<String>,
    /// Changed files that no package was found for.
    unread: Vec<String>,
    /// Code in `solidcore/` changed, a workspace of its own that `ci` does not test.
    solidcore: bool,
    /// Some reached package has tests.
    has_tests: bool,
}

/// What each test took in CI, in seconds, by nextest's binary id and the test's name.
#[derive(Debug, Default)]
pub struct Times(BTreeMap<String, BTreeMap<String, f64>>);

/// The package of a nextest binary id (`solidcraft-cli::naming_corpus` is `solidcraft-cli`'s).
fn package_of(binary: &str) -> &str {
    binary.split("::").next().unwrap_or(binary)
}

impl Times {
    fn total(&self, package: &str) -> f64 {
        self.0.iter().filter(|(b, _)| package_of(b) == package).flat_map(|(_, t)| t.values()).sum()
    }

    fn knows(&self, package: &str) -> bool {
        self.0.keys().any(|b| package_of(b) == package)
    }

    /// From CI's last nightly run, for the test binaries that `meta` (`cargo metadata`) has too.
    /// Without `gh` or a connection it says so and takes the report kept from an earlier run. With
    /// none it is an error, which says what to do: the run would take several times as long, and a
    /// line about it would be lost above the output of tens of thousands of tests.
    pub fn from_ci(root: &Path, meta: &serde_json::Value) -> Result<Self, String> {
        let target = root.join(std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| "target".into()));
        let folder = target.join("ci-test-times");
        let report = latest_report(&folder).or_else(|e| {
            let (run, path) = kept_reports(&folder).pop().ok_or_else(|| no_times(&e))?;
            eprintln!("ci: --affected: cannot get CI's latest test times ({e}): using those of its run {run}, kept from before");
            Ok::<_, String>(path)
        })?;
        let xml = std::fs::read_to_string(&report).map_err(|e| no_times(&format!("{}: {e}", report.display())))?;
        let mut times = Self::from_report(&xml);
        times.keep(&binary_ids(meta));
        if times.0.is_empty() { Err(no_times(&format!("{} names no test of this workspace", report.display()))) } else { Ok(times) }
    }

    fn from_report(xml: &str) -> Self {
        let mut times = Self::default();
        for (binary, test, time) in junit_times(xml) {
            times.0.entry(binary).or_default().insert(test, time);
        }
        times
    }

    /// Forgets the binaries that are not in `ids`: nextest refuses a filter that names one it does
    /// not know, and main can have a test binary that this branch does not.
    fn keep(&mut self, ids: &BTreeSet<String>) {
        self.0.retain(|binary, _| ids.contains(binary));
    }
}

/// The reports in `folder`, each with the CI run it is from, the newest run last.
fn kept_reports(folder: &Path) -> Vec<(u64, PathBuf)> {
    let files = std::fs::read_dir(folder).into_iter().flatten().filter_map(|f| f.ok()).map(|f| f.path());
    let mut kept: Vec<_> =
        files.filter(|f| f.extension().is_some_and(|e| e == "xml")).filter_map(|f| Some((f.file_stem()?.to_str()?.parse().ok()?, f))).collect();
    kept.sort();
    kept
}

/// The junit report of CI's last nightly run on main that has one, in `folder`: downloaded unless it
/// is there already. GitHub gives it only to someone logged in, so `gh` fetches it.
fn latest_report(folder: &Path) -> Result<PathBuf, String> {
    let runs = "run list --workflow ci.yml --event schedule --branch main --status completed --limit 5 --json databaseId --jq .[].databaseId";
    let runs = gh(&runs.split(' ').collect::<Vec<_>>(), Duration::from_secs(20))?;
    let mut result = Err("it has no finished nightly run".to_string());
    for run in runs.split_whitespace() {
        let report = folder.join(format!("{run}.xml"));
        if report.is_file() {
            return Ok(report);
        }
        eprintln!("ci: --affected: downloading the test times of CI's nightly run {run} (about 2 MB)");
        result = download_report(run, folder, &report);
        if result.is_ok() {
            break;
        }
    }
    result
}

/// Downloads the junit report of `run` to `report`, and drops the older ones in `folder`.
fn download_report(run: &str, folder: &Path, report: &Path) -> Result<PathBuf, String> {
    let part = folder.join(format!("part-{}", std::process::id()));
    let fetched = gh(&["run", "download", run, "--name", "junit", "--dir", &part.to_string_lossy()], Duration::from_secs(60)).and_then(|_| {
        let xml = std::fs::read_to_string(part.join("junit.xml")).map_err(|e| format!("run {run}: {e}"))?;
        crate::known_failing::validate_report(&xml).map_err(|e| format!("run {run}: {e}"))?;
        if junit_times(&xml).is_empty() {
            return Err(format!("the report of run {run} names no test"));
        }
        for (_, old) in kept_reports(folder) {
            std::fs::remove_file(old).ok();
        }
        std::fs::rename(part.join("junit.xml"), report).map_err(|e| format!("{}: {e}", report.display()))
    });
    std::fs::remove_dir_all(&part).ok();
    fetched.map(|()| report.to_path_buf())
}

/// What `gh`, asked about CI's repository, prints. It never prompts, and is stopped after `limit`.
fn gh(args: &[&str], limit: Duration) -> Result<String, String> {
    let mut c = Command::new("gh");
    c.args(args).args(["--repo", CI_REPOSITORY]).env("GH_PROMPT_DISABLED", "1").env("GH_NO_UPDATE_NOTIFIER", "1");
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => "the GitHub CLI, gh, is not installed (https://cli.github.com)".to_string(),
        _ => format!("gh: {e}"),
    })?;
    let start = Instant::now();
    // Its output is a few lines, which the pipes hold until it has ended.
    while child.try_wait().map_err(|e| format!("gh: {e}"))?.is_none() {
        if start.elapsed() > limit {
            child.kill().ok();
            child.wait().ok();
            return Err(format!("gh gave no answer in {} s", limit.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| format!("gh: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let why = String::from_utf8_lossy(&out.stderr);
    Err(format!("gh: {}", why.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it failed without saying why")))
}

/// Why `--affected` stops when it has no test times, what that saves, and the two ways on. Whoever
/// runs it may be a coding agent, which has to pass this on: a login needs a person.
fn no_times(why: &str) -> String {
    format!(
        "--affected has no test times from CI ({why}). Without them it would run every test the change can reach, \
         which can take several times as long as the quick ones.\n\
         To get the times: log in to GitHub with `gh auth login` (a person has to answer its questions) and run this again. \
         gh is the GitHub CLI, https://cli.github.com.\n\
         To run all those tests instead: add --without-times"
    )
}

/// Whether a source file in `dir` declares a test.
fn has_test(dir: &Path) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok()).any(|entry| {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            return entry.file_name() != "target" && has_test(&path);
        }
        let source = if path.extension().is_some_and(|e| e == "rs") { std::fs::read_to_string(&path).unwrap_or_default() } else { String::new() };
        source.contains("#[test]") || source.contains("proptest!")
    })
}

/// nextest's ids of the workspace's test binaries: `package` for a library, `package::name` for an
/// integration test and `package::kind/name` for the others.
fn binary_ids(meta: &serde_json::Value) -> BTreeSet<String> {
    let mut ids = BTreeSet::new();
    let list = |v: &serde_json::Value, key: &str| v.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for package in list(meta, "packages") {
        let Some(name) = package.get("name").and_then(|n| n.as_str()) else { continue };
        for target in list(&package, "targets") {
            let Some(target_name) = target.get("name").and_then(|n| n.as_str()) else { continue };
            for kind in list(&target, "kind").iter().filter_map(|k| k.as_str()) {
                ids.insert(match kind {
                    "test" => format!("{name}::{target_name}"),
                    "bin" | "example" | "bench" => format!("{name}::{kind}/{target_name}"),
                    _ => name.to_string(),
                });
            }
        }
    }
    ids
}

/// Each test a junit report ran: its binary id, its name and its seconds. Reads up to the first error.
fn junit_times(xml: &str) -> Vec<(String, String, f64)> {
    let mut reader = Reader::from_str(xml);
    let (mut suite, mut out) = (None, Vec::new());
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                let get = |name| crate::known_failing::attribute(&e, name).ok();
                match e.name().as_ref() {
                    b"testsuite" => suite = get("name"),
                    b"testcase" => {
                        if let (Some(binary), Some(test), Some(time)) = (&suite, get("name"), get("time").and_then(|t| t.parse::<f64>().ok())) {
                            out.push((binary.clone(), test, time));
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            Ok(_) => {}
        }
    }
}

/// Which tests a changed file of a package belongs to, from its path in the package.
#[derive(Debug, PartialEq, Eq)]
enum Reach {
    /// The tests whose name contains this module path: `src/cmd/sheet/bend.rs` is `cmd::sheet`.
    Module(String),
    /// The tests of this test program: `tests/NAME.rs` is `NAME`.
    Program(String),
    /// The whole package.
    Package,
    /// Data or documentation: it says nothing about which tests, so another file has to.
    Unclear,
}

/// `programs` are the package's test programs.
fn reach(path: &str, programs: &BTreeSet<String>) -> Reach {
    // What the test programs share says nothing about which of them use it.
    if matches!(path, "Cargo.toml" | "build.rs") || ["tests/support/", "tests/common/"].iter().any(|d| path.starts_with(d)) {
        return Reach::Package;
    }
    if let Some(program) = path.strip_prefix("tests/").and_then(|p| p.strip_suffix(".rs")).filter(|p| programs.contains(*p)) {
        // `integration` holds most test files as modules, and its own file only lists them.
        return if program == "integration" { Reach::Unclear } else { Reach::Program(program.to_string()) };
    }
    // A UI scenario is a test of its own, named after its file.
    if let Some(name) = path.strip_prefix("tests/scenarios/").and_then(|p| p.strip_suffix(".json")) {
        return Reach::Module(name.to_string());
    }
    let Some(file) = path.strip_suffix(".rs") else { return Reach::Unclear };
    // Nor does what the unit tests share (`src/test_helpers.rs`): no test that uses it is named after it.
    if ["test_helpers", "test_support", "test_util"].iter().any(|shared| file.ends_with(shared)) {
        return Reach::Package;
    }
    let file = ["src/", "tests/unit/", "tests/"].iter().find_map(|d| file.strip_prefix(d)).unwrap_or(file);
    let names: Vec<&str> = file
        .split('/')
        .filter(|s| !matches!(*s, "mod" | "lib" | "main" | "tests"))
        .map(|s| s.strip_suffix("_tests").or_else(|| s.strip_suffix("_test")).unwrap_or(s))
        .take(2)
        .collect();
    if names.is_empty() { Reach::Package } else { Reach::Module(names.join("::")) }
}

/// What runs of a package, from its changed files (paths in the package) and its tests' times.
fn part(files: &[&str], package: &str, all_programs: &BTreeSet<String>, times: &Times) -> Part {
    let (mut modules, mut programs) = (BTreeSet::new(), BTreeSet::new());
    for r in files.iter().map(|f| reach(f, all_programs)) {
        match r {
            Reach::Package => return Part::Whole,
            Reach::Module(m) => drop(modules.insert(m)),
            Reach::Program(p) => drop(programs.insert(p)),
            Reach::Unclear => {}
        }
    }
    let unclear = modules.is_empty() && programs.is_empty();
    if unclear || !times.knows(package) || times.total(package) < SMALL_PACKAGE { Part::Whole } else { Part::Some { modules, programs } }
}

/// What `affected.py --changed` prints: the packages, the files it found none for, and whether a
/// solidcore crate changed.
fn parse_changed(out: &str) -> Result<(BTreeSet<String>, Vec<String>, bool), String> {
    let solidcore = out.lines().filter_map(|l| l.strip_prefix("solidcore_tests=")).any(|c| !c.trim().is_empty());
    let tests = out.lines().find_map(|l| l.strip_prefix("tests=")).ok_or("affected.py printed no `tests=`")?;
    let unread = out.lines().filter_map(|l| l.strip_prefix("unread=")).map(str::to_string).collect();
    Ok((tests.split_whitespace().map(str::to_string).collect(), unread, solidcore))
}

/// What a change can reach, before its tests are chosen.
#[derive(Debug)]
pub struct Reached {
    /// The packages whose own files changed, with those files (paths in the package).
    changed: BTreeMap<String, Vec<String>>,
    /// Those and every package that depends on one.
    packages: BTreeSet<String>,
    unread: Vec<String>,
    solidcore: bool,
    has_tests: bool,
    /// The test programs of each changed package.
    programs: BTreeMap<String, BTreeSet<String>>,
}

/// `xtask`, when it is all that `packages` holds.
fn only_xtask(packages: &BTreeSet<String>) -> Option<&str> {
    packages.first().filter(|p| packages.len() == 1 && *p == "xtask").map(String::as_str)
}

impl Reached {
    /// What the changed `paths` reach in the workspace of `meta` (`cargo metadata`).
    pub fn by(root: &Path, meta: &serde_json::Value, paths: &[String]) -> Result<Self, String> {
        let dirs = crate::fast::package_dirs(meta)?;
        let (full, mut packages) = crate::fast::parse_owners(&crate::fast::affected_py(root, paths, &[])?)?;
        if full {
            packages = dirs.iter().map(|(_, n)| n.clone()).collect();
        }
        let (own, unread, solidcore) = parse_changed(&crate::fast::affected_py(root, paths, &["--changed"])?)?;
        packages.extend(own.iter().cloned());
        let changed = own
            .into_iter()
            .map(|p| {
                let dir = dirs.iter().find(|(_, n)| *n == p).map_or("", |(d, _)| d.as_str());
                // Test data and embedded files map to a package without being in its folder.
                let files = if dir.is_empty() { Vec::new() } else { paths.iter().filter_map(|f| f.strip_prefix(dir)).map(str::to_string).collect() };
                (p, files)
            })
            .collect();
        let has_tests = dirs.iter().any(|(dir, name)| packages.contains(name) && has_test(&root.join(dir)));
        let programs = binary_ids(meta).iter().filter_map(|id| id.split_once("::")).filter(|(_, name)| !name.contains('/')).fold(
            BTreeMap::<String, BTreeSet<String>>::new(),
            |mut all, (package, name)| {
                all.entry(package.to_string()).or_default().insert(name.to_string());
                all
            },
        );
        Ok(Self { changed, packages, unread, solidcore, has_tests, programs })
    }

    /// Whether any package it reaches has a test to run.
    pub fn has_tests(&self) -> bool {
        self.has_tests
    }

    /// Whether test times decide what runs: not for a change to no code or to packages without tests,
    /// nor to xtask alone, which runs whole.
    pub fn needs_times(&self) -> bool {
        self.has_tests && !self.packages.is_empty() && only_xtask(&self.packages).is_none()
    }

    /// The tests to run, by their `times`.
    pub fn choose(self, times: &Times) -> Choice {
        let part = |(p, files): (String, Vec<String>)| {
            let programs = self.programs.get(&p).cloned().unwrap_or_default();
            let part = part(&files.iter().map(String::as_str).collect::<Vec<_>>(), &p, &programs, times);
            (p, part)
        };
        Choice {
            changed: self.changed.into_iter().map(part).collect(),
            reached: self.packages,
            unread: self.unread,
            solidcore: self.solidcore,
            has_tests: self.has_tests,
        }
    }
}

/// `text` as a nextest matcher argument: its special characters escaped.
fn escaped(text: &str) -> String {
    text.chars().fold(String::new(), |mut s, c| {
        if matches!(c, '\\' | ')' | ',' | '/') {
            s.push('\\');
        }
        s.push(c);
        s
    })
}

fn any_of(terms: impl IntoIterator<Item = String>) -> String {
    format!("({})", terms.into_iter().collect::<Vec<_>>().join(" | "))
}

impl Choice {
    /// Whether the change can affect anything that is built or tested.
    pub fn code_changed(&self) -> bool {
        !self.reached.is_empty()
    }

    /// Whether any package it reaches has a test to run.
    pub fn has_tests(&self) -> bool {
        self.has_tests
    }

    /// The one package to check, build and test; none for the whole workspace. Only `xtask` is worth
    /// building alone. Nothing depends on it, and it has no doc tests and no wasm build. For the
    /// others, `-p` works out their dependencies' features anew, which builds the kernel a second
    /// time (see `fast::workspace_tests`).
    pub fn build_only(&self) -> Option<&str> {
        only_xtask(&self.reached)
    }

    /// Cargo's flags for the test build: as CI's (`.github/workflows/ci.yml`, "Run tests"), without the
    /// workspace's hundred examples, which clippy checks. xtask has no library to name.
    pub fn build_flags(&self) -> &'static [&'static str] {
        if self.build_only().is_some() { &["-p", "xtask", "--bins", "--tests"] } else { &["--workspace", "--lib", "--bins", "--tests"] }
    }

    /// Whether a changed package's own part covers this test.
    fn by_change(&self, binary: &str, test: &str) -> bool {
        match self.changed.get(package_of(binary)) {
            Some(Part::Whole) => true,
            Some(Part::Some { modules, programs }) => {
                modules.iter().any(|m| test.contains(m.as_str())) || binary.split_once("::").is_some_and(|(_, name)| programs.contains(name))
            }
            None => false,
        }
    }

    /// The nextest filter: `base` (the profile's own, which leaves out the heavy tests) and the choice.
    pub fn filter(&self, base: &str, times: &Times) -> String {
        let mut terms: Vec<String> = Vec::new();
        for (package, part) in &self.changed {
            terms.push(match part {
                Part::Whole => format!("package(={package})"),
                Part::Some { modules, programs } => {
                    let modules = modules.iter().map(|m| format!("test(~{})", escaped(m)));
                    let programs = programs.iter().map(|p| format!("binary_id(={package}::{p})"));
                    format!("(package(={package}) & {})", any_of(modules.chain(programs)))
                }
            });
        }
        for package in self.reached.iter().filter(|p| self.changed.get(*p) != Some(&Part::Whole)) {
            let slow: Vec<String> = times
                .0
                .iter()
                .filter(|(binary, _)| package_of(binary) == package)
                .filter_map(|(binary, tests)| {
                    let slow: Vec<String> = tests.iter().filter(|(_, t)| **t >= QUICK).map(|(n, _)| format!("test(={})", escaped(n))).collect();
                    (!slow.is_empty()).then(|| format!("(binary_id(={binary}) & {})", any_of(slow)))
                })
                .collect();
            terms.push(if slow.is_empty() { format!("package(={package})") } else { format!("(package(={package}) & not {})", any_of(slow)) });
        }
        format!("({base}) & {}", any_of(terms))
    }

    /// What runs and what does not, for the reader.
    pub fn report(&self, times: &Times, cpus: usize) -> String {
        let mut s = String::new();
        if self.solidcore {
            s.push_str("ci: --affected: solidcore/ changed: ci does not test that workspace: run `cargo xtask fast` too\n");
        }
        if !self.code_changed() {
            let what = if self.solidcore { "no other code" } else { "no code" };
            let _ = writeln!(s, "ci: --affected: {what} changed: no clippy, tests or web-offline-test");
            return s;
        }
        if !self.has_tests {
            let _ = writeln!(
                s,
                "ci: --affected: only packages without tests are affected: {}",
                self.reached.iter().cloned().collect::<Vec<_>>().join(", ")
            );
            return s;
        }
        for (package, part) in &self.changed {
            let what = match part {
                Part::Whole => "all its tests".to_string(),
                Part::Some { modules, programs } => {
                    let programs = programs.iter().map(|p| format!("tests/{p}.rs"));
                    format!("the tests of {}", modules.iter().cloned().chain(programs).collect::<Vec<_>>().join(", "))
                }
            };
            let _ = writeln!(s, "ci: --affected: {package} changed: {what}");
        }
        if times.0.is_empty() {
            if self.reached.len() > self.changed.len() {
                let _ = writeln!(
                    s,
                    "ci: --affected: and, without CI's test times, all the tests of the packages that depend on them ({} in all)",
                    self.reached.len()
                );
            }
        } else if self.reached.len() > self.changed.len() || self.changed.values().any(|p| *p != Part::Whole) {
            let _ = writeln!(
                s,
                "ci: --affected: and, of those packages and the ones that depend on them ({} in all), the tests that take CI under {QUICK} s",
                self.reached.len()
            );
        }
        for f in &self.unread {
            let _ = writeln!(s, "ci: --affected: no package was found for {f}: only the merge batch tests it");
        }
        // About: CI's report holds the heavy tests too, which the profile's own filter leaves out, and
        // lacks the newest ones and the ones for other systems, which run.
        let (mut run, mut run_time, mut left, mut left_time) = (0usize, 0.0, 0usize, 0.0);
        for (binary, tests) in times.0.iter().filter(|(b, _)| self.reached.contains(package_of(b))) {
            for (test, time) in tests {
                if *time < QUICK || self.by_change(binary, test) {
                    (run, run_time) = (run + 1, run_time + time);
                } else {
                    (left, left_time) = (left + 1, left_time + time);
                }
            }
        }
        let minutes = |t: f64| (t / 60.0 / cpus.max(1) as f64).ceil();
        if run + left > 0 {
            let _ = write!(s, "ci: --affected: about {run} tests and {} min at CI's speed on {cpus} CPUs", minutes(run_time));
            if left > 0 {
                let _ = write!(s, "; {left} slower ones (about {} min) are left to the merge batch and the nightly run", minutes(left_time));
            }
            s.push('\n');
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    fn modules(m: &[&str]) -> Part {
        Part::Some { modules: set(m), programs: set(&[]) }
    }

    fn times(rows: &[(&str, &str, f64)]) -> Times {
        let mut t = Times::default();
        for (binary, test, time) in rows {
            t.0.entry(binary.to_string()).or_default().insert(test.to_string(), *time);
        }
        t
    }

    fn choice(changed: &[(&str, Part)], reached: &[&str]) -> Choice {
        Choice {
            changed: changed.iter().map(|(p, m)| (p.to_string(), m.clone())).collect(),
            reached: reached.iter().map(|s| s.to_string()).collect(),
            has_tests: true,
            ..Choice::default()
        }
    }

    #[test]
    fn a_file_reaches_its_module() {
        let module = |m: &str| Reach::Module(m.to_string());
        let programs = set(&["integration", "step_export"]);
        assert_eq!(reach("src/cmd/sheet.rs", &programs), module("cmd::sheet"));
        assert_eq!(reach("src/cmd/sheet/bend_tests.rs", &programs), module("cmd::sheet"));
        assert_eq!(reach("src/cmd/sheet_tests.rs", &programs), module("cmd::sheet"));
        assert_eq!(reach("src/eval/mod.rs", &programs), module("eval"));
        assert_eq!(reach("src/tests/loft_spacing.rs", &programs), module("loft_spacing"));
        assert_eq!(reach("tests/unit/cmd/features/sweep.rs", &programs), module("cmd::features"));
        assert_eq!(reach("tests/shell_regressions.rs", &programs), module("shell_regressions"));
        assert_eq!(reach("tests/scenarios/forms_add_face.json", &programs), module("forms_add_face"));
        // A test program's tests don't carry its name, and `integration` only lists the files it holds.
        assert_eq!(reach("tests/step_export.rs", &programs), Reach::Program("step_export".into()));
        assert_eq!(reach("tests/integration.rs", &programs), Reach::Unclear);
        assert_eq!(reach("src/test_support_tests.rs", &programs), module("test_support"));
        for whole in [
            "src/test_helpers.rs",
            "src/schema/test_helpers.rs",
            "src/cmd/urdf_test_helpers.rs",
            "src/format_test_util.rs",
            "src/picker_test_support.rs",
        ] {
            assert_eq!(reach(whole, &programs), Reach::Package, "{whole}");
        }
        for whole in ["tests/support/session.rs", "tests/common/mod.rs", "src/lib.rs", "src/main.rs", "src/tests.rs", "Cargo.toml", "build.rs"] {
            assert_eq!(reach(whole, &programs), Reach::Package, "{whole}");
        }
        assert_eq!(reach("src/tests/fixtures/a.sc", &programs), Reach::Unclear);
    }

    /// A package runs whole when it is small, when nothing says which of its tests, or when a file
    /// that every test depends on changed.
    #[test]
    fn a_package_runs_whole_unless_its_modules_say_which_tests() {
        let t = times(&[("big", "cmd::a::x", 700.0), ("small", "a::x", 5.0)]);
        let programs = set(&["step_export"]);
        let both = Part::Some { modules: set(&["cmd::a"]), programs: set(&["step_export"]) };
        assert_eq!(part(&["src/cmd/a.rs", "tests/step_export.rs"], "big", &programs, &t), both);
        assert_eq!(part(&["src/cmd/a.rs", "src/tests/fixtures/f.sc"], "big", &programs, &t), modules(&["cmd::a"]));
        assert_eq!(part(&["src/cmd/a.rs", "src/lib.rs"], "big", &programs, &t), Part::Whole);
        assert_eq!(part(&["src/tests/fixtures/f.sc"], "big", &programs, &t), Part::Whole);
        assert_eq!(part(&[], "big", &programs, &t), Part::Whole);
        assert_eq!(part(&["src/a.rs"], "small", &programs, &t), Part::Whole);
        assert_eq!(part(&["src/a.rs"], "never-timed", &programs, &t), Part::Whole);
    }

    #[test]
    fn the_filter_takes_changed_modules_and_quick_dependents() {
        let t = times(&[
            ("engine", "cmd::a::slow", 9.0),
            ("engine", "cmd::b::slow", 9.0),
            ("engine", "cmd::b::quick", 0.2),
            ("engine::integration", "b_slow", QUICK),
            ("ui", "x::quick", 0.1),
        ]);
        let c = choice(&[("engine", modules(&["cmd::a"])), ("io", Part::Whole)], &["engine", "io", "ui"]);
        assert_eq!(
            c.filter("not test(=heavy)", &t),
            "(not test(=heavy)) & ((package(=engine) & (test(~cmd::a))) | package(=io) \
             | (package(=engine) & not ((binary_id(=engine) & (test(=cmd::a::slow) | test(=cmd::b::slow))) \
             | (binary_id(=engine::integration) & (test(=b_slow))))) | package(=ui))"
        );
        let r = c.report(&t, 1);
        assert!(r.contains("engine changed: the tests of cmd::a\n"), "{r}");
        assert!(r.contains("io changed: all its tests\n"), "{r}");
        assert!(r.contains("about 3 tests and 1 min at CI's speed on 1 CPUs; 2 slower ones"), "{r}");
        assert!(r.contains("(3 in all), the tests that take CI under 1.5 s"), "{r}");
        let r = c.report(&Times::default(), 1);
        assert!(r.contains("without CI's test times, all the tests of the packages that depend on them (3 in all)"), "{r}");
        assert!(!r.contains("under") && !r.contains(" min "), "{r}");
        let whole = choice(&[("ui", Part::Whole)], &["ui"]).report(&t, 1);
        assert_eq!(whole, "ci: --affected: ui changed: all its tests\nci: --affected: about 1 tests and 1 min at CI's speed on 1 CPUs\n");
    }

    /// A changed test file runs its own slow tests: the program is named, as no test's name holds it.
    #[test]
    fn a_changed_test_program_runs_whole() {
        let t = times(&[("engine::step_export", "a_sphere_cut_exports", 9.0), ("engine::other", "slow", 9.0), ("engine", "slow", 9.0)]);
        let c = choice(&[("engine", Part::Some { modules: set(&["cmd::a"]), programs: set(&["step_export"]) })], &["engine"]);
        let f = c.filter("all()", &t);
        assert!(f.starts_with("(all()) & ((package(=engine) & (test(~cmd::a) | binary_id(=engine::step_export))) | "), "{f}");
        assert!(c.by_change("engine::step_export", "a_sphere_cut_exports"));
        assert!(!c.by_change("engine::other", "slow") && !c.by_change("engine", "slow"));
        let r = c.report(&t, 1);
        assert!(r.contains("engine changed: the tests of cmd::a, tests/step_export.rs\n"), "{r}");
        assert!(r.contains("about 1 tests") && r.contains("; 2 slower ones"), "{r}");
    }

    /// A change in solidcore/ alone still says that ci does not test it.
    #[test]
    fn solidcore_is_named_even_when_nothing_else_changed() {
        let r = Choice { solidcore: true, ..Choice::default() }.report(&Times::default(), 1);
        assert!(r.contains("run `cargo xtask fast` too\n") && r.contains("no other code changed"), "{r}");
        assert_eq!(Choice::default().report(&Times::default(), 1), "ci: --affected: no code changed: no clippy, tests or web-offline-test\n");
    }

    #[test]
    fn a_name_cannot_end_its_matcher() {
        assert_eq!(escaped(r"a(b),c/d\e"), r"a(b\)\,c\/d\\e");
    }

    #[test]
    fn a_change_to_no_code_runs_nothing_and_xtask_builds_alone() {
        let none = choice(&[], &[]);
        assert!(!none.code_changed());
        assert!(none.report(&Times::default(), 1).contains("no code changed"));
        let xtask = choice(&[("xtask", Part::Whole)], &["xtask"]);
        assert_eq!((xtask.build_only(), xtask.build_flags()[1]), (Some("xtask"), "xtask"));
        assert_eq!(choice(&[("ui", Part::Whole)], &["ui"]).build_only(), None);
        assert_eq!(choice(&[("xtask", Part::Whole)], &["ui", "xtask"]).build_only(), None);
    }

    /// A report cut short is read to the cut.
    #[test]
    fn times_are_read_from_a_junit_report() {
        let xml = "<testsuites><testsuite name=\"p::it\"><testcase name=\"m::a\" time=\"0.4\"/></testsuite>\
                   <testsuite name=\"p\"><testcase name=\"m::b\" time=\"2.5\"><failure/></testcase><testcase name=\"m::c";
        let t = Times::from_report(xml);
        assert_eq!(t.0["p::it"]["m::a"], 0.4);
        assert_eq!(t.0["p"], BTreeMap::from([("m::b".to_string(), 2.5)]));
        assert!((t.total("p") - 2.9).abs() < 1e-9 && t.knows("p") && !t.knows("q"));
        assert!(Times::from_report("").0.is_empty());
    }

    /// The newest run is the one with the highest id, not the last by name; a part of a download is none.
    #[test]
    fn the_newest_kept_report_is_found() {
        let folder = std::env::temp_dir().join(format!("solidcraft-ci-test-times-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("part-1")).unwrap();
        for name in ["99.xml", "1000.xml", "notes.xml", "2000.txt"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let runs: Vec<u64> = kept_reports(&folder).into_iter().map(|(run, _)| run).collect();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(runs, [99, 1000]);
        assert!(kept_reports(&folder).is_empty());
    }

    /// Only a change that more than xtask can feel asks CI for its times.
    #[test]
    fn times_are_asked_for_only_when_they_decide_something() {
        let reached = |p: &[&str], has_tests: bool| Reached {
            changed: BTreeMap::new(),
            packages: set(p),
            unread: Vec::new(),
            solidcore: false,
            has_tests,
            programs: BTreeMap::new(),
        };
        assert!(!reached(&[], true).needs_times() && !reached(&["xtask"], true).needs_times());
        assert!(reached(&["solidcraft-ui-egui"], true).needs_times() && reached(&["solidcraft-ui-egui", "xtask"], true).needs_times());
        assert!(!reached(&["solidcraft-quicklook"], false).needs_times());
    }

    /// What [`Choice::build_only`] relies on: checking xtask alone leaves nothing out.
    #[test]
    fn nothing_depends_on_xtask_and_it_has_no_library() {
        let meta = crate::metadata().unwrap();
        for p in meta["packages"].as_array().unwrap() {
            assert!(p["dependencies"].as_array().unwrap().iter().all(|d| d["name"] != "xtask"), "{} depends on xtask", p["name"]);
            if p["name"] == "xtask" {
                assert!(p["targets"].as_array().unwrap().iter().all(|t| t["kind"] == serde_json::json!(["bin"])), "{}", p["targets"]);
            }
        }
    }

    /// nextest refuses a filter that names a binary it does not know.
    #[test]
    fn a_binary_that_is_gone_is_forgotten() {
        let ids = binary_ids(&crate::metadata().unwrap());
        for id in ["xtask::bin/xtask", "solidcraft-engine", "solidcraft-engine::integration", "solidcraft-ui-egui::scenarios"] {
            assert!(ids.contains(id), "{id}");
        }
        let mut t = times(&[("solidcraft-engine", "a", 2.0), ("solidcraft-engine::gone", "b", 2.0), ("solidcraft-gone", "c", 2.0)]);
        t.keep(&ids);
        assert_eq!(t.0.keys().collect::<Vec<_>>(), ["solidcraft-engine"]);
    }

    /// The error says why, what it costs, and both ways on.
    #[test]
    fn a_run_without_times_says_what_to_do() {
        let e = no_times("gh: not logged in");
        for part in ["(gh: not logged in)", "several times as long", "`gh auth login`", "a person", "--without-times"] {
            assert!(e.contains(part), "{part}: {e}");
        }
        assert_eq!(e.lines().count(), 3);
    }

    #[test]
    fn reads_what_affected_py_prints_for_changed() {
        let out = "tests=a b\nsolidcore_tests=c\nunread=x/y.txt\nextra_tests=\n";
        let (packages, unread, solidcore) = parse_changed(out).unwrap();
        assert!(solidcore && !parse_changed("tests=a\nsolidcore_tests=\n").unwrap().2);
        assert_eq!(packages.into_iter().collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(unread, ["x/y.txt"]);
        assert!(parse_changed("full=true\n").is_err());
    }

    /// The real mapping: a book page reaches nothing, a dev skill only xtask, the engine its dependents.
    #[test]
    fn real_paths_reach_what_ci_says_they_do() {
        let (root, meta) = (crate::root(), crate::metadata().unwrap());
        let choose = |p: &str| Reached::by(&root, &meta, &[p.to_string()]).unwrap().choose(&Times::default());
        assert!(!choose("docs/book/src/dev/testing.md").code_changed());
        assert_eq!(choose(".agents/skills/solidcraft-tests/SKILL.md").build_only(), Some("xtask"));
        let quicklook = choose("apps/solidcraft-quicklook/src/lib.rs");
        assert!(quicklook.code_changed() && !quicklook.has_tests(), "{quicklook:?}");
        assert_eq!(quicklook.report(&Times::default(), 1), "ci: --affected: only packages without tests are affected: solidcraft-quicklook\n");
        let engine = choose("crates/engine/src/cmd/sheet.rs");
        assert!(engine.has_tests());
        assert!(engine.changed.contains_key("solidcraft-engine") && engine.reached.contains("solidcraft-ui-egui"), "{engine:?}");
        assert!(engine.reached.len() > engine.changed.len());
    }
}
