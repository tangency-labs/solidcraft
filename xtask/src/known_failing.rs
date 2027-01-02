//! `cargo xtask known-failing --junit PATH... [--nextest-exit CODE] [--list FILE]`: grades a nextest run (its junit
//! report) against the tests known to fail today,
//! `tests/KNOWN_FAILING_TESTS` (or `--list FILE`). CI's test jobs run it after nextest, in place of
//! failing on any failed test. It fails on a test that failed
//! and is not listed, and on a listed test that passed (fixed: its line comes off in the same
//! pull request); a listed test that did not run (a pull request tests only the packages it
//! touches) is neither. A report that is empty, cut short or not a junit report fails the gate, and
//! with `--nextest-exit` so does one that disagrees with nextest's exit code (0 passed, 100 tests
//! failed, anything else is nextest's own error), so a run that wrote no results cannot pass as
//! "no regression". A process that fails to start or aborts on any attempt is a regression
//! regardless of the list. The list has the kernel rig's format (`kernel_cases::known_failing`):
//! one test a line, `<test> <why it fails today>`, sorted, with `<test>` nextest's
//! `<binary id>::<test name>` (`solidcraft-kernel::tests::...`, or
//! `solidcraft-cli::action_matrix::action_matrix_sample` for an integration test binary).
//!
//! A flaky test goes on `tests/QUARANTINED_TESTS` (`--quarantine FILE`) instead:
//! `<test> <issue> <date added> [why]`. It still runs and is reported (in the log and the job
//! summary), but an ordinary test failure does not fail the gate. One
//! that passes is reported too, so it can be released. `cargo xtask lists` requires the issue
//! and fails an entry older than 14 days.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

pub const LIST: &str = "tests/KNOWN_FAILING_TESTS";
pub const QUARANTINE: &str = "tests/QUARANTINED_TESTS";
/// A test may stay quarantined this many days (`cargo xtask lists` fails after that).
const QUARANTINE_DAYS: i64 = 14;

pub fn run(root: &Path, rest: &[&str]) -> Result<(), String> {
    let mut reports = Vec::new();
    let mut list = root.join(LIST);
    let mut quarantine = root.join(QUARANTINE);
    let mut exit = None;
    let mut args = rest.iter();
    while let Some(arg) = args.next() {
        match *arg {
            "--junit" => reports.push(PathBuf::from(args.next().ok_or("--junit needs a junit file or a directory of them")?)),
            "--list" => list = PathBuf::from(args.next().ok_or("--list needs a file")?),
            "--quarantine" => quarantine = PathBuf::from(args.next().ok_or("--quarantine needs a file")?),
            "--nextest-exit" => {
                let code = args.next().ok_or("--nextest-exit needs nextest's exit code")?;
                if exit.is_some() {
                    return Err("--nextest-exit is given twice".into());
                }
                exit = Some(Some(code.parse::<i32>().map_err(|_| format!("--nextest-exit needs nextest's exit code, got `{code}`"))?));
            }
            other => return Err(format!("known-failing: unknown argument `{other}`")),
        }
    }
    if reports.is_empty() {
        return Err("known-failing: give the nextest junit report with --junit FILE or DIR".into());
    }
    grade_reports(&reports, &list, &quarantine, exit)
}

/// Grades one nextest report against the lists under `root`, given nextest's exit code (`None`:
/// a signal ended it).
pub(crate) fn grade_report(root: &Path, report: &Path, status: Option<i32>) -> Result<(), String> {
    grade_reports(&[report.to_path_buf()], &root.join(LIST), &root.join(QUARANTINE), Some(status))
}

/// `exit` is nextest's exit code when the caller has it (`Some(None)`: a signal ended nextest).
fn grade_reports(reports: &[PathBuf], list: &Path, quarantine: &Path, exit: Option<Option<i32>>) -> Result<(), String> {
    let mut files = Vec::new();
    for path in reports {
        xml_files(path, &mut files)?;
    }
    if files.is_empty() {
        return Err(format!(
            "known-failing: no junit (.xml) file in {}",
            reports.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
        ));
    }
    let mut outcomes = BTreeMap::new();
    let mut failed = 0;
    for file in &files {
        let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        validate_report(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        add(&mut outcomes, &text).map_err(|e| format!("{}: {e}", file.display()))?;
        failed += junit_outcomes(&text).map_err(|e| format!("{}: {e}", file.display()))?.iter().filter(|(_, f)| *f).count();
    }
    if let Some(code) = exit {
        agree(code, failed)?;
    }
    let qtext = std::fs::read_to_string(quarantine).map_err(|e| format!("{}: {e}", quarantine.display()))?;
    let quarantined = parse_quarantine(&qtext).map_err(|e| format!("{}: {e}", quarantine.display()))?;
    let report = quarantine_report(&quarantined, &outcomes);
    if !report.is_empty() {
        println!("{}", report.join("\n"));
        if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
            use std::io::Write;
            if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(summary) {
                let _ = writeln!(f, "### Quarantined tests\n\n{}\n", report.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"));
            }
        }
    }
    outcomes.retain(|test, _| !quarantined.iter().any(|q| q.test == *test));
    let text = std::fs::read_to_string(list).map_err(|e| format!("{}: {e}", list.display()))?;
    println!("{}", grade(&text, &outcomes).map_err(|e| format!("{}: {e}", list.display()))?);
    Ok(())
}

/// Whether a junit report is a whole one, as nextest writes it: a single `<testsuites>` document
/// with every element closed and nothing but whitespace, comments and the XML declaration around
/// it. An empty file, a report cut short (nextest killed while writing) or another kind of file
/// (an HTML error page) is not, and grading it would read no tests and call that "no regression".
pub(crate) fn validate_report(xml: &str) -> Result<(), String> {
    let bad = |e: &dyn std::fmt::Display| format!("not a junit report: {e}");
    let mut reader = Reader::from_str(xml);
    let mut open: Vec<String> = Vec::new();
    let mut roots = 0;
    loop {
        let event = reader.read_event().map_err(|e| bad(&e))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => {
                let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
                if open.is_empty() && (name != "testsuites" || roots > 0) {
                    return Err(bad(&format!("the document is <{name}>, not a single <testsuites>")));
                }
                if open.is_empty() {
                    roots += 1;
                }
                if !empty {
                    open.push(name);
                }
            }
            Event::End(_) => {
                open.pop();
            }
            Event::Text(t) if open.is_empty() && !t.iter().all(u8::is_ascii_whitespace) => return Err(bad(&"text outside <testsuites>")),
            Event::CData(_) if open.is_empty() => return Err(bad(&"character data outside <testsuites>")),
            Event::Eof => break,
            _ => {}
        }
    }
    if let Some(name) = open.last() {
        return Err(format!("the junit report is cut short: <{name}> is never closed"));
    }
    if roots == 0 {
        return Err("the junit report is empty: it has no <testsuites>".into());
    }
    Ok(())
}

/// nextest's exit code when some test failed; any other nonzero code is nextest's own error, such
/// as 110 for a report it could not write.
const NEXTEST_TESTS_FAILED: i32 = 100;

/// Whether nextest's exit code and the number of failed tests its report lists agree: 0 with no
/// failure, or 100 with at least one. Any other exit, or a signal (`None`), means the report cannot
/// be trusted, whatever it says.
fn agree(status: Option<i32>, failed: usize) -> Result<(), String> {
    match (status, failed) {
        (Some(0), 0) => Ok(()),
        (Some(0), n) => Err(format!("nextest exited 0 (all tests passed), but its junit report lists {n} failed test(s)")),
        (Some(NEXTEST_TESTS_FAILED), 0) => {
            Err(format!("nextest exited {NEXTEST_TESTS_FAILED} (tests failed), but its junit report lists no failed test"))
        }
        (Some(NEXTEST_TESTS_FAILED), _) => Ok(()),
        (Some(code), _) => Err(format!("nextest exited with {code}, not with a test result: its junit report cannot be trusted")),
        (None, _) => Err("nextest was stopped by a signal: its junit report cannot be trusted".into()),
    }
}

/// The tests of one junit report into `all`. A test in two reports failed if it failed in either.
fn add(all: &mut BTreeMap<String, bool>, xml: &str) -> Result<(), String> {
    for (test, failed) in junit_outcomes(xml)? {
        *all.entry(test).or_insert(false) |= failed;
    }
    Ok(())
}

/// `cargo xtask lists`: the list is sorted, each test once, with a cause each.
pub fn check_list(root: &Path) -> Result<(), String> {
    let file = root.join(LIST);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let known = crate::kernel_cases::known_failing(&text).map_err(|e| format!("{LIST}: {e}"))?;
    let file = root.join(QUARANTINE);
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as i64);
    check_quarantine(&text, &known, today).map_err(|e| format!("{QUARANTINE}: {e}"))
}

/// The quarantine list parses, none of its tests is also known failing, and none is older than 14 days at `today`.
fn check_quarantine(text: &str, known: &[(&str, &str)], today: i64) -> Result<(), String> {
    let mut problems = Vec::new();
    for q in parse_quarantine(text)? {
        if known.iter().any(|(t, _)| *t == q.test) {
            problems.push(format!("{} is on both lists: a flaky test is quarantined, a test that always fails is known failing", q.test));
        }
        if today - q.added > QUARANTINE_DAYS {
            problems.push(format!(
                "{} has been quarantined {} days (limit {QUARANTINE_DAYS}): fix the test ({}) and remove the line, or take it off the list",
                q.test,
                today - q.added,
                q.issue
            ));
        }
    }
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n  ")) }
}

/// One line of the quarantine list.
#[derive(Debug)]
struct Quarantined<'a> {
    test: &'a str,
    issue: &'a str,
    /// Days since 1970-01-01 of the day it was added.
    added: i64,
}

/// The quarantine list: the known-failing format (sorted, each test once) with
/// `<issue> <YYYY-MM-DD> [why]` as the cause. The issue is `#N` or an issue URL.
fn parse_quarantine(text: &str) -> Result<Vec<Quarantined<'_>>, String> {
    let mut out = Vec::new();
    for (test, rest) in crate::kernel_cases::known_failing(text)? {
        let mut words = rest.split_whitespace();
        let issue = words.next().unwrap_or("");
        let number = issue.strip_prefix('#').or_else(|| issue.strip_prefix("https://github.com/tangency-labs/solidcraft/issues/"));
        if !number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
            return Err(format!("{test}: needs its issue first, `#N` or an issue URL, then the date added (`<test> #N YYYY-MM-DD [why]`)"));
        }
        let added = words.next().and_then(parse_date).ok_or_else(|| format!("{test}: needs the date it was added, YYYY-MM-DD, after the issue"))?;
        out.push(Quarantined { test, issue, added });
    }
    Ok(out)
}

/// `YYYY-MM-DD` as days since 1970-01-01 (proleptic Gregorian).
fn parse_date(s: &str) -> Option<i64> {
    let mut p = s.split('-');
    let (y, m, d): (i64, i64, i64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    if p.next().is_some() || s.len() != 10 || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146097 + doe - 719468)
}

/// What each quarantined test did in this run, one line each; a test that did not run is left out.
fn quarantine_report(list: &[Quarantined], outcomes: &BTreeMap<String, bool>) -> Vec<String> {
    list.iter()
        .filter_map(|q| match outcomes.get(q.test)? {
            true => Some(format!("quarantined, failed: {}; see {}", q.test, q.issue)),
            false => Some(format!("quarantined, passed: {}; see {}, release it from tests/QUARANTINED_TESTS if it keeps passing", q.test, q.issue)),
        })
        .collect()
}

/// `path` itself, or every `.xml` file under it (sorted), into `out`.
fn xml_files(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if path.is_file() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    let entries = std::fs::read_dir(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            xml_files(&p, out)?;
        } else if p.extension().is_some_and(|x| x == "xml") {
            out.push(p);
        }
    }
    Ok(())
}

struct TestCase {
    id: String,
    failed: bool,
    skipped: bool,
    exit_70: bool,
    retry_exit_70: Option<bool>,
}

/// Every test a junit report ran, as `<suite>::<test case>` with whether it failed (a `failure`
/// or `error` in its case). A skipped case did not run and is left out; a case that passed on a
/// retry passed. Reject failed launches and aborts on every attempt before allowlisting.
fn junit_outcomes(xml: &str) -> Result<Vec<(String, bool)>, String> {
    let mut reader = Reader::from_str(xml);
    let mut suite: Option<String> = None;
    let mut case: Option<TestCase> = None;
    let mut out = Vec::new();
    loop {
        let event = reader.read_event().map_err(|e| format!("not a junit report: {e}"))?;
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(e) | Event::Empty(e) => match e.name().as_ref() {
                b"testsuite" if !empty => suite = Some(attribute(&e, "name")?),
                b"testcase" => {
                    let name = attribute(&e, "name")?;
                    let suite = suite.as_deref().ok_or_else(|| format!("test case {name} outside a testsuite"))?;
                    let id = format!("{suite}::{name}");
                    if empty {
                        out.push((id, false));
                    } else {
                        case = Some(TestCase { id, failed: false, skipped: false, exit_70: false, retry_exit_70: None });
                    }
                }
                b"failure" | b"error" => {
                    if let Some(case) = case.as_mut() {
                        case.failed = true;
                        case.exit_70 = check_process_failure(&e, &case.id)?;
                    }
                }
                b"rerunFailure" | b"rerunError" | b"flakyFailure" | b"flakyError" => {
                    if let Some(case) = case.as_mut() {
                        let exit_70 = check_process_failure(&e, &case.id)?;
                        case.retry_exit_70 = (!empty).then_some(exit_70);
                    }
                }
                b"system-err" if !empty => {
                    if let Some(case) = &case
                        && case.retry_exit_70.unwrap_or(case.exit_70)
                    {
                        // Nextest's Unix double-spawn helper reports an exec failure as a
                        // normal nonzero exit. Check its diagnostic to distinguish that
                        // result from a test that exits with the same code.
                        let stderr = reader.read_text(e.name()).map_err(|e| format!("not a junit report: {e}"))?;
                        if stderr.trim_ascii_start().starts_with(b"error: [double-spawn] failed to exec ") {
                            return Err(format!("REGRESSION, nextest could not launch the test process: {}", case.id));
                        }
                    }
                }
                b"skipped" => {
                    if let Some(case) = case.as_mut() {
                        case.skipped = true;
                    }
                }
                _ => {}
            },
            Event::End(e) => match e.name().as_ref() {
                b"testcase" => {
                    if let Some(case) = case.take()
                        && !case.skipped
                    {
                        out.push((case.id, case.failed));
                    }
                }
                b"rerunFailure" | b"rerunError" | b"flakyFailure" | b"flakyError" => {
                    if let Some(case) = case.as_mut() {
                        case.retry_exit_70 = None;
                    }
                }
                b"testsuite" => suite = None,
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(out)
}

/// A launch failure or process abort is independent of the expected result of the named test.
/// Return whether the exit status needs the double-spawn diagnostic check.
fn check_process_failure(e: &BytesStart, test: &str) -> Result<bool, String> {
    let kind = e.try_get_attribute("type").map_err(|err| format!("{test}: invalid junit failure type: {err}"))?;
    match kind.as_ref().map(|a| a.value.as_ref()) {
        Some(b"execution failure") => Err(format!("REGRESSION, nextest could not launch the test process: {test}")),
        Some(b"test abort" | b"test abort (leaked handles)") => Err(format!("REGRESSION, test process aborted: {test}")),
        Some(b"test failure with exit code 70" | b"test failure with exit code 70 (leaked handles)") => Ok(true),
        _ => Ok(false),
    }
}

pub(crate) fn attribute(e: &BytesStart, name: &str) -> Result<String, String> {
    let tag = String::from_utf8_lossy(e.name().as_ref()).into_owned();
    let a = e.try_get_attribute(name).map_err(|err| format!("<{tag}>: {err}"))?.ok_or_else(|| format!("<{tag}> has no {name}"))?;
    a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.into_owned()).map_err(|err| format!("<{tag} {name}>: {err}"))
}

/// The gate: every test that ran passes except those `list` names. A failed test the list does
/// not name is a regression; a listed test that passed is fixed and must leave the list, so the
/// list only shrinks. A listed test that did not run is neither.
fn grade(list: &str, outcomes: &BTreeMap<String, bool>) -> Result<String, String> {
    let listed = crate::kernel_cases::known_failing(list)?;
    let is_listed = |test: &str| listed.iter().any(|(t, _)| *t == test);
    let mut problems = Vec::new();
    let mut known = 0;
    for (test, failed) in outcomes {
        match (is_listed(test), *failed) {
            (false, true) => problems.push(format!("REGRESSION, failed and not on the known-failing list: {test}")),
            (true, false) => problems.push(format!("FIXED, remove it from the known-failing list: {test}")),
            (true, true) => known += 1,
            (false, false) => {}
        }
    }
    let not_run = listed.iter().filter(|(t, _)| !outcomes.contains_key(*t)).count();
    let summary = format!(
        "known-failing: {} ran, {} pass, {known} known failing, {not_run} listed did not run here",
        outcomes.len(),
        outcomes.values().filter(|f| !**f).count()
    );
    if problems.is_empty() { Ok(format!("{summary}; no regression")) } else { Err(format!("{summary}\n  {}", problems.join("\n  "))) }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{add, agree, check_quarantine, grade, junit_outcomes, parse_date, parse_quarantine, quarantine_report, validate_report};

    /// A nextest report in miniature: a library and an integration test binary, a pass, a
    /// failure, an error, a skipped case and a pass on a retry.
    const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites name="nextest-run" tests="6" failures="1" errors="1">
    <testsuite name="solidcraft-kernel" tests="4" failures="1" errors="1">
        <testcase name="tests::passes" classname="solidcraft-kernel" time="0.1"/>
        <testcase name="tests::fails" classname="solidcraft-kernel" time="0.2">
            <failure message="thread &apos;tests::fails&apos; panicked" type="test failure with exit code 101">panicked: 1 vs 2</failure>
            <system-out>running 1 test</system-out>
        </testcase>
        <testcase name="tests::times_out" classname="solidcraft-kernel" time="60.0">
            <error message="timed out" type="test timeout"/>
        </testcase>
        <testcase name="tests::skipped" classname="solidcraft-kernel"><skipped/></testcase>
    </testsuite>
    <testsuite name="solidcraft-cli::action_matrix" tests="2">
        <testcase name="action_matrix_sample" classname="solidcraft-cli::action_matrix" time="300.0">
            <flakyFailure message="first try failed" type="test failure"/>
        </testcase>
        <testcase name="a_&lt;b&gt;_case" classname="solidcraft-cli::action_matrix" time="0.1"/>
    </testsuite>
</testsuites>
"#;

    fn outcomes(xml: &str) -> BTreeMap<String, bool> {
        junit_outcomes(xml).unwrap().into_iter().collect()
    }

    #[test]
    fn a_junit_report_gives_each_test_that_ran_with_whether_it_failed() {
        let got: Vec<(String, bool)> = junit_outcomes(REPORT).unwrap();
        let want = [
            ("solidcraft-kernel::tests::passes", false),
            ("solidcraft-kernel::tests::fails", true),
            ("solidcraft-kernel::tests::times_out", true),
            ("solidcraft-cli::action_matrix::action_matrix_sample", false),
            ("solidcraft-cli::action_matrix::a_<b>_case", false),
        ];
        assert_eq!(got, want.map(|(t, f)| (t.to_string(), f)));
        assert!(junit_outcomes("<testsuites><testcase name=\"x\"/></testsuites>").unwrap_err().contains("outside a testsuite"));
        assert!(junit_outcomes("<testsuites><testsuite name=\"a\"><testcase/></testsuite></testsuites>").unwrap_err().contains("has no name"));
        assert!(junit_outcomes("<testsuites><testsuite name=\"a\"></testcase></testsuites>").unwrap_err().contains("not a junit report"));
    }

    #[test]
    fn the_gate_passes_listed_failures_and_fails_on_a_new_failure_or_a_fixed_test() {
        let list = "# today\n\
            solidcraft-kernel::tests::fails SMLib status 1001\n\
            solidcraft-kernel::tests::not_run_here volume 1e-4 off (#2422)\n\
            solidcraft-kernel::tests::times_out SMLib hangs on the corner\n";
        let ok = grade(list, &outcomes(REPORT)).unwrap();
        assert_eq!(ok, "known-failing: 5 ran, 3 pass, 2 known failing, 1 listed did not run here; no regression");

        let fixed = REPORT.replace("<error message=\"timed out\" type=\"test timeout\"/>", "");
        let err = grade(list, &outcomes(&fixed)).unwrap_err();
        assert!(err.contains("FIXED, remove it from the known-failing list: solidcraft-kernel::tests::times_out"), "{err}");
        assert!(err.starts_with("known-failing: 5 ran, 4 pass, 1 known failing"), "{err}");

        let shorter = list.replace("solidcraft-kernel::tests::fails SMLib status 1001\n", "");
        let err = grade(&shorter, &outcomes(REPORT)).unwrap_err();
        assert!(err.contains("REGRESSION, failed and not on the known-failing list: solidcraft-kernel::tests::fails"), "{err}");
        assert!(!err.contains("FIXED"), "{err}");
    }

    // Nextest attributes a start failure to the selected test even when its
    // binary never ran that test. A normal failure can be listed in the same run.
    fn grade_startup_report(outcome: &str, errors: u32, failures: u32) -> Result<String, String> {
        let list = "probe::known_failure synthetic assertion failure\nprobe::startup::selected synthetic known failure\n";
        let report = format!(
            r#"<testsuites name="nextest-run" tests="2" failures="{total_failures}" errors="{errors}">
                <testsuite name="probe" tests="1" failures="1" errors="0">
                    <testcase name="known_failure"><failure type="test failure with exit code 101"/></testcase>
                </testsuite>
                <testsuite name="probe::startup" tests="1" failures="{failures}" errors="{errors}">
                    <testcase name="selected">{outcome}</testcase>
                </testsuite>
            </testsuites>"#,
            total_failures = failures + 1,
        );
        let mut all = BTreeMap::new();
        add(&mut all, &report)?;
        grade(list, &all)
    }

    #[test]
    fn the_gate_rejects_a_listed_binary_execution_failure() {
        let error = grade_startup_report(
            r#"<error message="error spawning child process" type="execution failure"/>
                <system-out>(process failed to start)</system-out>
                <system-err>(process failed to start)</system-err>"#,
            1,
            0,
        )
        .expect_err("failure to start a test binary must fail the gate");
        assert!(error.contains("probe::startup"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_listed_binary_abort() {
        let error = grade_startup_report(r#"<failure message="process aborted with signal 6 (SIGABRT)" type="test abort"/>"#, 0, 1)
            .expect_err("a test binary abort must fail the gate");
        assert!(error.contains("probe::startup"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_listed_binary_abort_with_leaked_handles() {
        let error = grade_startup_report(r#"<failure type="test abort (leaked handles)"/>"#, 0, 1)
            .expect_err("a test binary abort with leaked handles must fail the gate");
        assert!(error.contains("test process aborted: probe::startup::selected"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_listed_double_spawn_failure() {
        let error = grade_startup_report(
            r#"<failure type="test failure with exit code 70"/>
                <system-err>error: [double-spawn] failed to exec `&quot;startup&quot; &quot;--exact&quot; &quot;selected&quot; &quot;--nocapture&quot;`, current_dir: `/probe`

Caused by:
  No such file or directory (os error 2)
</system-err>"#,
            0,
            1,
        )
        .expect_err("double-spawn failing to start a test binary must fail the gate");
        assert!(error.contains("probe::startup"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_listed_double_spawn_failure_with_leaked_handles() {
        let error = grade_startup_report(
            r#"<failure type="test failure with exit code 70 (leaked handles)"/>
                <system-err>error: [double-spawn] failed to exec `&quot;startup&quot;`, current_dir: `/probe`</system-err>"#,
            0,
            1,
        )
        .expect_err("double-spawn failing to start a test binary must fail the gate even with leaked handles");
        assert!(error.contains("could not launch the test process: probe::startup::selected"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_binary_abort_before_a_passing_retry() {
        let error =
            grade_startup_report(r#"<flakyFailure type="test abort"/>"#, 0, 0).expect_err("a binary abort before a passing retry must fail the gate");
        assert!(error.contains("test process aborted: probe::startup::selected"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_binary_execution_failure_before_a_passing_retry() {
        let error = grade_startup_report(r#"<flakyError type="execution failure"/>"#, 0, 0)
            .expect_err("failure to start a test binary before a passing retry must fail the gate");
        assert!(error.contains("could not launch the test process: probe::startup::selected"), "{error}");
    }

    #[test]
    fn the_gate_rejects_double_spawn_failure_before_a_passing_retry() {
        let error = grade_startup_report(
            r#"<flakyFailure type="test failure with exit code 70">
                <system-err>error: [double-spawn] failed to exec `&quot;startup&quot;`, current_dir: `/probe`</system-err>
            </flakyFailure>"#,
            0,
            0,
        )
        .expect_err("double-spawn failing to start a test binary before a passing retry must fail the gate");
        assert!(error.contains("could not launch the test process: probe::startup::selected"), "{error}");
    }

    #[test]
    fn the_gate_rejects_a_listed_test_that_fails_to_start_on_retry() {
        let initial_failure = r#"<failure type="test failure with exit code 101"/>"#;
        for retry in [
            r#"<rerunError message="error spawning child process" type="execution failure"/>"#,
            r#"<rerunFailure type="test failure with exit code 70">
                <system-err>error: [double-spawn] failed to exec `&quot;startup&quot;`, current_dir: `/probe`

Caused by:
  No such file or directory (os error 2)
</system-err>
            </rerunFailure>"#,
        ] {
            let outcome = format!("{initial_failure}{retry}");
            let error = grade_startup_report(&outcome, 0, 1).expect_err("failure to start a test binary on retry must fail the gate");
            assert!(error.contains("probe::startup"), "{error}");
        }
    }

    #[test]
    fn the_gate_accepts_a_listed_test_that_exits_with_code_70() {
        assert!(
            grade_startup_report(
                r#"<failure type="test failure with exit code 70"/>
                    <system-out>running 1 test
</system-out>"#,
                0,
                1,
            )
            .is_ok()
        );
    }

    #[test]
    fn the_gate_accepts_a_listed_test_that_exits_with_code_70_and_leaks_handles() {
        assert!(
            grade_startup_report(
                r#"<failure type="test failure with exit code 70 (leaked handles)"/>
                    <system-err>the test itself reported a failure</system-err>"#,
                0,
                1,
            )
            .is_ok()
        );
    }

    #[test]
    fn a_test_failing_in_any_report_failed() {
        let passed = REPORT.replace(
            "<failure message=\"thread &apos;tests::fails&apos; panicked\" type=\"test failure with exit code 101\">panicked: 1 vs 2</failure>",
            "",
        );
        for reports in [[REPORT, passed.as_str()], [passed.as_str(), REPORT]] {
            let mut all = BTreeMap::new();
            for r in reports {
                add(&mut all, r).unwrap();
            }
            assert_eq!(all.get("solidcraft-kernel::tests::fails"), Some(&true));
            assert_eq!(all.get("solidcraft-kernel::tests::passes"), Some(&false));
        }
        assert_eq!(outcomes(&passed).get("solidcraft-kernel::tests::fails"), Some(&false));
    }

    #[test]
    fn the_list_is_sorted_with_a_cause_each() {
        let none = BTreeMap::new();
        assert!(grade("b x\na y\n", &none).unwrap_err().contains("out of order"));
        assert!(grade("a x\na y\n", &none).unwrap_err().contains("a repeat of"));
        assert!(grade("a\n", &none).unwrap_err().contains("gives no cause"));
    }

    #[test]
    fn a_quarantined_test_is_reported_and_needs_an_issue_a_date_and_to_be_under_14_days_old() {
        assert_eq!(parse_date("1970-01-02"), Some(1));
        assert_eq!(parse_date("2026-11-11"), Some(20_768));
        assert_eq!(parse_date("2026-13-01"), None);
        let list = "# flaky\n\
            solidcraft-kernel::tests::fails #12 2026-11-01 times out under load\n\
            solidcraft-kernel::tests::passes https://github.com/tangency-labs/solidcraft/issues/13 2026-11-10\n";
        let q = parse_quarantine(list).unwrap();
        let report = quarantine_report(&q, &outcomes(REPORT));
        assert_eq!(report.len(), 2, "{report:?}");
        assert!(report[0].starts_with("quarantined, failed: solidcraft-kernel::tests::fails; see #12"), "{report:?}");
        assert!(report[1].starts_with("quarantined, passed: solidcraft-kernel::tests::passes"), "{report:?}");
        let day = |s| parse_date(s).unwrap();
        check_quarantine(list, &[], day("2026-11-15")).unwrap();
        let old = check_quarantine(list, &[], day("2026-11-16")).unwrap_err();
        assert!(old.contains("fails has been quarantined 15 days") && !old.contains("passes"), "{old}");
        assert!(parse_quarantine("a why 2026-11-01\n").unwrap_err().contains("needs its issue"));
        assert!(parse_quarantine("a #5\n").unwrap_err().contains("needs the date"));
        assert!(parse_quarantine("a #5 2026-11-01x\n").unwrap_err().contains("needs the date"));
        let both = check_quarantine(list, &[("solidcraft-kernel::tests::fails", "x")], day("2026-11-11")).unwrap_err();
        assert!(both.contains("on both lists"), "{both}");
    }

    /// A report that holds no results must not pass as "no regression": an empty file, one cut
    /// short while nextest wrote it, and one that is another kind of document are all refused.
    #[test]
    fn an_empty_cut_short_or_foreign_report_is_refused() {
        validate_report(REPORT).unwrap();
        validate_report("<testsuites/>").unwrap();
        validate_report("<?xml version=\"1.0\"?>\n<!-- run -->\n<testsuites>\n</testsuites>\n").unwrap();
        for (text, why) in [
            ("", "empty"),
            ("  \n", "empty"),
            ("<testsuites><testsuite name=\"a\"><testcase name=\"t\"/>", "cut short"),
            ("<html><body>502</body></html>", "not a single <testsuites>"),
            ("<testsuites/><testsuites/>", "not a single <testsuites>"),
            ("<testsuites/>trailing", "text outside"),
        ] {
            let err = validate_report(text).unwrap_err();
            assert!(err.contains(why), "{text:?}: {err}");
        }
    }

    /// nextest's exit code and its report must tell the same story: 0 with no failure, or 100 with a
    /// failed test. Exit 110 (no report written), any other code and a signal are nextest's own errors.
    #[test]
    fn nextest_exit_code_and_report_must_agree() {
        let failed = outcomes(REPORT).values().filter(|f| **f).count();
        assert!(failed > 0);
        agree(Some(100), failed).unwrap();
        agree(Some(0), 0).unwrap();
        assert!(agree(Some(100), 0).unwrap_err().contains("lists no failed test"));
        assert!(agree(Some(0), failed).unwrap_err().contains("lists"));
        assert!(agree(Some(110), failed).unwrap_err().contains("exited with 110"));
        assert!(agree(Some(2), 0).unwrap_err().contains("cannot be trusted"));
        assert!(agree(None, 0).unwrap_err().contains("signal"));
    }

    /// The whole path from files: an empty report after exit 100 fails, a real one passes.
    #[test]
    fn grading_a_report_file_checks_its_shape_and_nextests_exit() {
        let dir = std::env::temp_dir().join(format!("solidcraft-known-failing-shape-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (list, quarantine, junit) = (dir.join("list"), dir.join("quarantine"), dir.join("junit.xml"));
        std::fs::write(&list, "solidcraft-kernel::tests::fails because\nsolidcraft-cli::naming::errors because\n").unwrap();
        std::fs::write(&quarantine, "").unwrap();
        let run = |xml: &str, exit: Option<i32>| {
            std::fs::write(&junit, xml).unwrap();
            super::grade_reports(std::slice::from_ref(&junit), &list, &quarantine, exit.map(Some))
        };
        assert!(run("", Some(100)).unwrap_err().contains("empty"));
        assert!(run("", None).unwrap_err().contains("empty"), "the shape is checked without an exit code too");
        assert!(run("<testsuites><testsuite name=\"a\">", Some(100)).unwrap_err().contains("cut short"));
        let ok = REPORT.replace("tests::passes", "tests::other");
        assert!(run(&ok, Some(0)).unwrap_err().contains("lists"));
        assert!(run(&ok, Some(110)).unwrap_err().contains("110"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
