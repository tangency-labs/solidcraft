//! `cargo xtask ci --affected`: the tests a change is likely to break, instead of the whole
//! workspace's.
//!
//! It runs, of the tests a pull request runs (no heavy tests, `.config/nextest.toml`):
//! - every test of the modules whose files changed. A package whose tests take under
//!   [`SMALL_PACKAGE`] in all runs whole, and so does one where the change cannot be put down to a
//!   module (its root file, its manifest, or only data files changed);
//! - of the changed packages and every package that depends on them, the tests that take under
//!   [`QUICK`].
//!
//! `scripts/ci/affected.py` maps files to packages, as it does for CI. A test's time is read from
//! the reports that earlier nextest runs of `cargo xtask ci` and `fast` left in the `target/` of this
//! checkout and its other worktrees: a test that no report names runs, and its time is known from
//! then on. It is a guess, not a proof: the merge batch runs every dependent's tests.
//!
//! Why these rules: on 341 pull requests whose own CI run failed between 19 November and 28 December
//! 2026, they would have shown a failure in 86 % of them for about a fifth of the suite's test time.
//! The changed packages alone (`cargo xtask fast`) would have in 75 %, for a third of the time.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use quick_xml::Reader;
use quick_xml::events::Event;

/// A dependent's test runs when it takes less than this, in seconds.
const QUICK: f64 = 1.0;

/// A changed package whose tests take less than this together, in seconds, runs whole.
const SMALL_PACKAGE: f64 = 600.0;

/// How many reports are read, newest first, and how many of a test's times count: the fastest of
/// them, so one run on a busy machine does not make a quick test look slow.
const REPORTS: usize = 40;
const TIMES_PER_TEST: usize = 3;

/// What runs of one changed package.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Whole,
    /// The tests whose name contains one of these module paths.
    Modules(BTreeSet<String>),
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
}

/// The recorded time of each test, in seconds, by nextest's binary id and the test's name.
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

    /// From the texts of junit reports, the newest first.
    fn from_reports<'a>(reports: impl IntoIterator<Item = &'a str>) -> Self {
        let mut seen: HashMap<(String, String), (usize, f64)> = HashMap::new();
        for xml in reports {
            // A report cut short by a stopped run still says what its tests took.
            for (binary, test, time) in junit_times(xml) {
                let (n, fastest) = seen.entry((binary, test)).or_insert((0, f64::INFINITY));
                if *n < TIMES_PER_TEST {
                    *n += 1;
                    *fastest = fastest.min(time);
                }
            }
        }
        let mut times = Self::default();
        for ((binary, test), (_, time)) in seen {
            times.0.entry(binary).or_default().insert(test, time);
        }
        times
    }

    /// From the reports in the target directories of this checkout and its other worktrees, for the
    /// test binaries that `meta` (`cargo metadata`) still has.
    pub fn recorded(root: &Path, meta: &serde_json::Value) -> Self {
        let mut targets: BTreeSet<PathBuf> = worktrees(root).into_iter().map(|w| w.join("target")).collect();
        targets.insert(root.join(std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| "target".into())));
        let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
        for runs in targets.iter().filter_map(|t| std::fs::read_dir(t.join("xtask-nextest")).ok()) {
            for report in runs.filter_map(|r| r.ok()).map(|r| r.path().join("junit.xml")) {
                if let Ok(at) = report.metadata().and_then(|m| m.modified()) {
                    files.push((at, report));
                }
            }
        }
        files.sort_by(|a, b| b.cmp(a));
        let texts: Vec<String> = files.iter().take(REPORTS).filter_map(|(_, f)| std::fs::read_to_string(f).ok()).collect();
        let mut times = Self::from_reports(texts.iter().map(String::as_str));
        times.keep(&binary_ids(meta));
        times
    }

    /// Forgets the binaries that are not in `ids`: nextest refuses a filter that names one it does
    /// not know, and an old report can hold a test binary that was renamed or removed since.
    fn keep(&mut self, ids: &BTreeSet<String>) {
        self.0.retain(|binary, _| ids.contains(binary));
    }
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

/// The folders of this repository's worktrees, this one included; none when git cannot say.
fn worktrees(root: &Path) -> Vec<PathBuf> {
    let out = Command::new("git").args(["worktree", "list", "--porcelain"]).current_dir(root).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines().filter_map(|l| l.strip_prefix("worktree ")).map(PathBuf::from).collect()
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
    /// The whole package.
    Package,
    /// Data or documentation: it says nothing about which tests, so another file has to.
    Unclear,
}

fn reach(path: &str) -> Reach {
    if matches!(path, "Cargo.toml" | "build.rs") {
        return Reach::Package;
    }
    // A UI scenario is a test of its own, named after its file.
    if let Some(name) = path.strip_prefix("tests/scenarios/").and_then(|p| p.strip_suffix(".json")) {
        return Reach::Module(name.to_string());
    }
    let Some(file) = path.strip_suffix(".rs") else { return Reach::Unclear };
    let file = ["src/", "tests/unit/", "tests/"].iter().find_map(|d| file.strip_prefix(d)).unwrap_or(file);
    let names: Vec<&str> = file
        .split('/')
        .filter(|s| !matches!(*s, "mod" | "lib" | "main" | "tests"))
        .map(|s| s.strip_suffix("_tests").or_else(|| s.strip_suffix("_test")).unwrap_or(s))
        .take(2)
        .collect();
    if names.is_empty() { Reach::Package } else { Reach::Module(names.join("::")) }
}

/// What runs of a package, from its changed files (paths in the package) and its recorded times.
fn part(files: &[&str], package: &str, times: &Times) -> Part {
    let mut modules = BTreeSet::new();
    for r in files.iter().map(|f| reach(f)) {
        match r {
            Reach::Package => return Part::Whole,
            Reach::Module(m) => drop(modules.insert(m)),
            Reach::Unclear => {}
        }
    }
    if modules.is_empty() || !times.knows(package) || times.total(package) < SMALL_PACKAGE { Part::Whole } else { Part::Modules(modules) }
}

/// What `affected.py --changed` prints: the packages, the files it found none for, and whether a
/// solidcore crate changed.
fn parse_changed(out: &str) -> Result<(BTreeSet<String>, Vec<String>, bool), String> {
    let solidcore = out.lines().filter_map(|l| l.strip_prefix("solidcore_tests=")).any(|c| !c.trim().is_empty());
    let tests = out.lines().find_map(|l| l.strip_prefix("tests=")).ok_or("affected.py printed no `tests=`")?;
    let unread = out.lines().filter_map(|l| l.strip_prefix("unread=")).map(str::to_string).collect();
    Ok((tests.split_whitespace().map(str::to_string).collect(), unread, solidcore))
}

/// Selects the tests for the changed `paths`, in the workspace of `meta` (`cargo metadata`).
pub fn choose(root: &Path, meta: &serde_json::Value, paths: &[String], times: &Times) -> Result<Choice, String> {
    let dirs = crate::fast::package_dirs(meta)?;
    let (full, mut reached) = crate::fast::parse_owners(&crate::fast::affected_py(root, paths, &[])?)?;
    if full {
        reached = dirs.iter().map(|(_, n)| n.clone()).collect();
    }
    let (packages, unread, solidcore) = parse_changed(&crate::fast::affected_py(root, paths, &["--changed"])?)?;
    let changed = packages
        .into_iter()
        .map(|p| {
            let dir = dirs.iter().find(|(_, n)| *n == p).map_or("", |(d, _)| d.as_str());
            // Test data and embedded files map to a package without being in its folder.
            let files: Vec<&str> = if dir.is_empty() { Vec::new() } else { paths.iter().filter_map(|f| f.strip_prefix(dir)).collect() };
            let part = part(&files, &p, times);
            (p, part)
        })
        .collect::<BTreeMap<_, _>>();
    reached.extend(changed.keys().cloned());
    Ok(Choice { changed, reached, unread, solidcore })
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

    /// The one package to check, build and test; none for the whole workspace. Only `xtask` is worth
    /// building alone. Nothing depends on it, and it has no doc tests and no wasm build. For the
    /// others, `-p` works out their dependencies' features anew, which builds the kernel a second
    /// time (see `fast::workspace_tests`).
    pub fn build_only(&self) -> Option<&str> {
        match self.reached.first() {
            Some(p) if self.reached.len() == 1 && p == "xtask" => Some(p),
            _ => None,
        }
    }

    /// Cargo's flags for the test build: as CI's (`.github/workflows/ci.yml`, "Run tests"), without the
    /// workspace's hundred examples, which clippy checks. xtask has no library to name.
    pub fn build_flags(&self) -> &'static [&'static str] {
        if self.build_only().is_some() { &["-p", "xtask", "--bins", "--tests"] } else { &["--workspace", "--lib", "--bins", "--tests"] }
    }

    /// Whether a changed package's own part covers this test.
    fn by_change(&self, package: &str, test: &str) -> bool {
        match self.changed.get(package) {
            Some(Part::Whole) => true,
            Some(Part::Modules(m)) => m.iter().any(|m| test.contains(m.as_str())),
            None => false,
        }
    }

    /// The nextest filter: `base` (the profile's own, which leaves out the heavy tests) and the choice.
    pub fn filter(&self, base: &str, times: &Times) -> String {
        let mut terms: Vec<String> = Vec::new();
        for (package, part) in &self.changed {
            terms.push(match part {
                Part::Whole => format!("package(={package})"),
                Part::Modules(m) => format!("(package(={package}) & {})", any_of(m.iter().map(|m| format!("test(~{})", escaped(m))))),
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
        if !self.code_changed() {
            return "ci: --affected: no code changed: no clippy, tests or web-offline-test\n".into();
        }
        for (package, part) in &self.changed {
            let what = match part {
                Part::Whole => "all its tests".to_string(),
                Part::Modules(m) => format!("the tests of {}", m.iter().cloned().collect::<Vec<_>>().join(", ")),
            };
            let _ = writeln!(s, "ci: --affected: {package} changed: {what}");
        }
        if self.reached.len() > self.changed.len() || self.changed.values().any(|p| *p != Part::Whole) {
            let _ = writeln!(
                s,
                "ci: --affected: and, of those packages and the ones that depend on them ({} in all), the tests under {QUICK} s",
                self.reached.len()
            );
        }
        for f in &self.unread {
            let _ = writeln!(s, "ci: --affected: no package was found for {f}: only the merge batch tests it");
        }
        if self.solidcore {
            s.push_str("ci: --affected: solidcore/ changed: ci does not test that workspace: run `cargo xtask fast` too\n");
        }
        let (mut run, mut run_time, mut left, mut left_time) = (0usize, 0.0, 0usize, 0.0);
        for (binary, tests) in times.0.iter().filter(|(b, _)| self.reached.contains(package_of(b))) {
            for (test, time) in tests {
                if *time < QUICK || self.by_change(package_of(binary), test) {
                    (run, run_time) = (run + 1, run_time + time);
                } else {
                    (left, left_time) = (left + 1, left_time + time);
                }
            }
        }
        let minutes = |t: f64| (t / 60.0 / cpus.max(1) as f64).ceil();
        if run + left == 0 {
            s.push_str("ci: --affected: no earlier run's test times were found, so this run takes every one of those packages' tests, and later runs know them\n");
        } else {
            let _ = write!(s, "ci: --affected: by earlier runs' times, {run} tests, about {} min on {cpus} CPUs", minutes(run_time));
            if left > 0 {
                let _ = write!(s, "; {left} slower ones (about {} min) are left to the merge batch", minutes(left_time));
            }
            s.push('\n');
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules(m: &[&str]) -> Part {
        Part::Modules(m.iter().map(|s| s.to_string()).collect())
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
            ..Choice::default()
        }
    }

    #[test]
    fn a_file_reaches_its_module() {
        let module = |m: &str| Reach::Module(m.to_string());
        assert_eq!(reach("src/cmd/sheet.rs"), module("cmd::sheet"));
        assert_eq!(reach("src/cmd/sheet/bend_tests.rs"), module("cmd::sheet"));
        assert_eq!(reach("src/cmd/sheet_tests.rs"), module("cmd::sheet"));
        assert_eq!(reach("src/eval/mod.rs"), module("eval"));
        assert_eq!(reach("src/tests/loft_spacing.rs"), module("loft_spacing"));
        assert_eq!(reach("tests/unit/cmd/features/sweep.rs"), module("cmd::features"));
        assert_eq!(reach("tests/shell_regressions.rs"), module("shell_regressions"));
        assert_eq!(reach("tests/scenarios/forms_add_face.json"), module("forms_add_face"));
        for whole in ["src/lib.rs", "src/main.rs", "src/tests.rs", "Cargo.toml", "build.rs"] {
            assert_eq!(reach(whole), Reach::Package, "{whole}");
        }
        assert_eq!(reach("src/tests/fixtures/a.sc"), Reach::Unclear);
    }

    /// A package runs whole when it is small, when nothing says which of its tests, or when a file
    /// that every test depends on changed.
    #[test]
    fn a_package_runs_whole_unless_its_modules_say_which_tests() {
        let t = times(&[("big", "cmd::a::x", 700.0), ("small", "a::x", 5.0)]);
        assert_eq!(part(&["src/cmd/a.rs", "src/tests/fixtures/f.sc"], "big", &t), modules(&["cmd::a"]));
        assert_eq!(part(&["src/cmd/a.rs", "src/lib.rs"], "big", &t), Part::Whole);
        assert_eq!(part(&["src/tests/fixtures/f.sc"], "big", &t), Part::Whole);
        assert_eq!(part(&[], "big", &t), Part::Whole);
        assert_eq!(part(&["src/a.rs"], "small", &t), Part::Whole);
        assert_eq!(part(&["src/a.rs"], "never-timed", &t), Part::Whole);
    }

    #[test]
    fn the_filter_takes_changed_modules_and_quick_dependents() {
        let t = times(&[
            ("engine", "cmd::a::slow", 9.0),
            ("engine", "cmd::b::slow", 9.0),
            ("engine", "cmd::b::quick", 0.2),
            ("engine::integration", "b_slow", 1.0),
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
        assert!(r.contains("3 tests, about 1 min on 1 CPUs; 2 slower ones"), "{r}");
        assert!(r.contains("(3 in all), the tests under 1 s"), "{r}");
        assert!(c.report(&Times::default(), 1).contains("no earlier run's test times"));
        let whole = choice(&[("ui", Part::Whole)], &["ui"]).report(&t, 1);
        assert_eq!(whole, "ci: --affected: ui changed: all its tests\nci: --affected: by earlier runs' times, 1 tests, about 1 min on 1 CPUs\n");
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

    /// The fastest of a test's three newest times counts, and a report cut short is read to the cut.
    #[test]
    fn times_come_from_the_newest_reports() {
        let report = |t: &str| format!("<testsuites><testsuite name=\"p::it\"><testcase name=\"m::a\" time=\"{t}\"/></testsuite></testsuites>");
        let (a, b, c, d) = (report("5.0"), report("0.4"), report("6.0"), report("0.1"));
        let cut = "<testsuites><testsuite name=\"p\"><testcase name=\"m::b\" time=\"2.5\"><failure/></testcase><testcase name=\"m::c";
        let t = Times::from_reports([a.as_str(), cut, b.as_str(), c.as_str(), d.as_str()]);
        assert_eq!(t.0["p::it"]["m::a"], 0.4);
        assert_eq!(t.0["p"], BTreeMap::from([("m::b".to_string(), 2.5)]));
        assert!((t.total("p") - 2.9).abs() < 1e-9);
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
        let choose = |p: &str| choose(&root, &meta, &[p.to_string()], &Times::default()).unwrap();
        assert!(!choose("docs/book/src/dev/testing.md").code_changed());
        assert_eq!(choose(".agents/skills/solidcraft-tests/SKILL.md").build_only(), Some("xtask"));
        let engine = choose("crates/engine/src/cmd/sheet.rs");
        assert!(engine.changed.contains_key("solidcraft-engine") && engine.reached.contains("solidcraft-ui-egui"), "{engine:?}");
        assert!(engine.reached.len() > engine.changed.len());
    }
}
