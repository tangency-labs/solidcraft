//! The speed and quality gate (#26304): the rig's cases run on two builds of `solidcraft-cli`,
//! this change's and its base's (`main`), and the change fails on a case it made **dramatically**
//! slower or worse. Without it, a change that made an operation 10 times slower merged green
//! whenever its answer stayed right (#25995, one of 15 reported in one month).
//!
//! - **Where main's numbers come from.** In CI, from main's own rig run of the same cases (its
//!   `results.json`, which every run on main keeps): no second build per pull request
//!   (`--base-results`). A case over the line on its first run here is run [`CONFIRM_RUNS`] more
//!   times on this build, and fails only when its fastest run is still that much slower than main's
//!   recorded run. Locally, `cargo xtask perf` builds main and runs both, alternating
//!   (`--base-cli`).
//! - **Time, A/B on one machine (`--base-cli`).** Both builds run each case on the same runner. A case is over
//!   [`SLOWDOWN_FACTOR`] times and [`SLOWDOWN_MIN_S`] seconds slower on its first run, then gets
//!   [`CONFIRM_RUNS`] more runs on each build, alternating one at a time. It fails only when the
//!   fastest run of each still differs that much. The fastest run is the one the machine
//!   disturbed least, so a slowdown that survives it is the change's. From
//!   [`WARN_FACTOR`] times slower it is a warning.
//! - **Work, counted.** How many times each profiler span ran (`work` in the results; `calls.solidcore`
//!   is the calls into the kernel), the same in every run. [`WORK_FACTOR`] times as many kernel
//!   calls and [`WORK_MIN`] more fail with a case also [`WARN_FACTOR`] times slower, which they
//!   prove real; alone (a cheaper algorithm may make more calls) they are a warning.
//! - **Output, exact.** The bodies' meshes must not open up (open or over-shared edges where the
//!   base had none), open much further ([`OPEN_FACTOR`], [`OPEN_MIN`] more edges), leave more bodies
//!   unmeshed, or turn [`DENSER_FACTOR`] times denser ([`DENSER_MIN_TRIANGLES`] more triangles). The
//!   faces must not multiply the same way ([`FACES_FACTOR`], [`FACES_MIN`] more).
//! - **Only like with like.** A case compares only when it ran to its end with the same status on
//!   both builds: one that now passes checks it failed does more by design (reported as better),
//!   one that now fails is the rig's own gate's (with a warning when it got slower too).
//!
//! A change that trades speed for something worth more says so in
//! `tests/kernel-cases/SLOWDOWNS_ACCEPTED` (`<case> <limit> <why>`, one a line, the limit like `3x`). A line only counts for
//! the change that adds it: lines the base already has are the record of slowdowns accepted
//! before.
//!
//! The thresholds are wide on purpose. The gate on one build against itself saw the ladder's cases
//! of 0.25 s or more differ by at most 1.07× on a quiet machine, and 1.45× on a busy one (#26304,
//! 170 cases). So a failure is a real regression, never noise. The gate does not catch smaller
//! slowdowns, which add up over many changes. Nothing catches them yet: a nightly comparison with
//! the best version is a planned follow-up of #26304, not part of this gate.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use crate::kernel_cases::Options;
use crate::root;

/// A case fails when it takes more than this many times its base's time…
pub(crate) const SLOWDOWN_FACTOR: f64 = 2.0;
/// …and at least this many seconds more (a fast case's timer noise is not a slowdown).
pub(crate) const SLOWDOWN_MIN_S: f64 = 0.25;
/// From this many times slower (and [`SLOWDOWN_MIN_S`] more), a warning.
const WARN_FACTOR: f64 = 1.3;
/// More runs of each build, alternating, before a slowdown fails a case.
const CONFIRM_RUNS: usize = 3;
/// Calls into the kernel: this many times the base's…
const WORK_FACTOR: f64 = 2.0;
/// …and at least this many more calls.
const WORK_MIN: u64 = 100;
/// Triangles of the bodies' meshes: this many times the base's…
const DENSER_FACTOR: f64 = 2.0;
/// …and at least this many more.
const DENSER_MIN_TRIANGLES: u64 = 1_000;
/// Faces: this many times the base's…
const FACES_FACTOR: f64 = 2.0;
/// …and at least this many more.
const FACES_MIN: u64 = 10;
/// A mesh that was already open on the base fails when its open and over-shared edges grow this
/// many times, and by `OPEN_MIN` or more (a mesh is exact, so this is no noise allowance: it lets a
/// known hole move without failing, and stops one that spreads).
const OPEN_FACTOR: f64 = 2.0;
const OPEN_MIN: u64 = 10;

/// The list of slowdowns a change accepts, with their reasons.
pub(crate) const ACCEPTED: &str = "tests/kernel-cases/SLOWDOWNS_ACCEPTED";

/// How one case compares with its base.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Finding {
    /// The case's path under `tests/kernel-cases/`.
    pub case: String,
    /// What fails the gate (a confirmed slowdown, more work, a worse output).
    pub fails: Vec<String>,
    /// What is worth a look but fails nothing (a smaller slowdown).
    pub warns: Vec<String>,
    /// What got better (twice as fast, or fewer triangles), for the summary.
    pub better: Vec<String>,
    /// A feature whose result changed with the same inputs and the same result numbers
    /// ([`unversioned`]): fails, and no acceptance covers it.
    pub unversioned: Option<String>,
    /// How many times as long the case took as on the base (the fastest runs), when both timed it.
    pub ratio: Option<f64>,
    /// A difference from main's older recorded run that main's build of the base could not check
    /// (see `unchecked`): its comparison never finished, so an acceptance of it is neither needed
    /// nor unneeded.
    pub unchecked: bool,
    /// A result the gate does not know how to grade ([`unrecognised`]): what it is, for the
    /// maintainers. The case is not compared, so the comparison adds no failure.
    pub unrecognised: Option<String>,
}

fn f(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn u(v: &Value, pointer: &str) -> Option<u64> {
    v.pointer(pointer).and_then(Value::as_u64)
}

/// `now` is `factor` times `then` and at least `min` more.
fn grew(now: f64, then: f64, factor: f64, min: f64) -> bool {
    now > then * factor && now - then >= min
}

/// A time, then the one it is compared with, and how many times it is.
fn times(now: f64, then: f64) -> String {
    let ratio = if then > 0.0 { format!("{:.1}×", now / then) } else { "new".into() };
    format!("{now:.2} s vs {then:.2} s ({ratio})")
}

/// The time a case's runs say: the fastest of them. Noise only adds time, so the fastest run is
/// the closest to what the build itself takes.
pub(crate) fn fastest(runs: &[f64]) -> Option<f64> {
    runs.iter().copied().filter(|s| s.is_finite()).reduce(f64::min)
}

/// Every status a case's result can have: the CLI's (`pass`, `fail`, `crash`, `unsupported`), the
/// runner's (`hang`, and `fail` or `crash` when the CLI gives no result) and `--strict`'s
/// (`fallback`). [`compare`] has a rule for each: only `pass` and `fail` on both sides are compared,
/// and any other pair is the rig's own gate's to grade (KNOWN_FAILING, the ladder's golden).
const KNOWN_STATUSES: &[&str] = &["pass", "fail", "crash", "hang", "unsupported", "fallback"];

/// A result on either side that the gate has no rule for: a status not in [`KNOWN_STATUSES`], or a
/// result without one. Main's recorded run without the case (`null`: a case newer than that run) is
/// known, and compares nothing. Such a result is not compared on speed or output, so it adds no
/// failure of its own and passes no slowdown unseen: the report asks a maintainer to give the gate
/// a rule for it. Whether the case passed is still graded as for any case: a case that did not
/// pass and is not on its area's KNOWN_FAILING list fails the rig (`kernel_cases::gate`).
pub(crate) fn unrecognised(pr: &Value, base: &Value) -> Option<String> {
    let strange = |r: &Value| !r.is_null() && !r["status"].as_str().is_some_and(|s| KNOWN_STATUSES.contains(&s));
    let what = |side: &str, r: &Value| {
        let status = r["status"].as_str().map_or_else(|| "no status".to_string(), |s| format!("status `{s}`"));
        let error = r["error"].as_str().map(|e| format!(" ({e})")).unwrap_or_default();
        format!("{side} gave {status}{error}")
    };
    let sides: Vec<String> =
        [("this change's build", pr), ("main's side", base)].into_iter().filter(|(_, r)| strange(r)).map(|(s, r)| what(s, r)).collect();
    (!sides.is_empty()).then(|| {
        format!(
            "a result the speed and quality gate does not know: {}. It knows {}; this one has no rule, so the case was not compared on speed or output, and that comparison adds no failure",
            sides.join(", and "),
            KNOWN_STATUSES.join(", ")
        )
    })
}

/// The case ran to its end (passed or failed its checks), so it has a time and an output.
fn ran(r: &Value) -> bool {
    matches!(r["status"].as_str(), Some("pass" | "fail"))
}

/// The error the CLI gives a case that must be refused and was not: a graded outcome, not a stop.
const NOT_REFUSED: &str = "succeeded where the case expects a refusal";

/// Whether a run reached its grading. The CLI reports `fail` both for a case whose checks failed
/// and for one a command stopped before grading (a command error, a recipe it could not read): only
/// the first is a result to compare. A graded run lists its `checks`; a case that must be refused is
/// graded on its refusal (`refused_with`, or [`NOT_REFUSED`]).
fn graded(r: &Value) -> bool {
    match r["status"].as_str() {
        Some("pass") => true,
        Some("fail") => r.get("checks").is_some() || r.get("refused_with").is_some() || r["error"].as_str() == Some(NOT_REFUSED),
        _ => false,
    }
}

/// The two results did the same work, so their time and output compare: both ran to their end
/// with the same status. A case that now passes the checks it failed (a model that was refused and
/// now builds) does more work by design; one that now fails them is the rig's own gate's to grade.
fn comparable(pr: &Value, base: &Value) -> bool {
    ran(pr) && ran(base) && pr["status"] == base["status"]
}

/// Whether a case's first run (`pr`, `base`) asks for more runs before it can fail.
/// A confirming run's time, when the run did the same work as the first: it ran to its end with the
/// same status, and the same error or refusal. `fail` alone can be a command that stopped early or
/// checks that failed after every command ran; the kernel is deterministic, so the same work stops
/// with the same message, and a run that stopped elsewhere (a crash, a timeout, another error) gives
/// no time, which leaves the slowdown unconfirmed.
pub(crate) fn confirming_time(again: &Value, first: &Value) -> Option<f64> {
    let same = |key: &str| again.get(key) == first.get(key);
    (ran(again) && same("status") && same("error") && same("refused_with")).then(|| f(again, "seconds")).flatten()
}

/// Main's recorded results (a `results.json`) by case, as `area/case` (an area's case, or a ladder
/// section's): the key every rig run writes, whatever the folder it ran in.
pub(crate) fn recorded_by_case(recorded: &Value) -> BTreeMap<String, &Value> {
    recorded.as_array().into_iter().flatten().filter_map(|r| Some((format!("{}/{}", r["area"].as_str()?, r["case"].as_str()?), r))).collect()
}

/// The recorded result of a case named as the gate names it (`ladder/<section>/<case>` or
/// `<area>/<case>`): the last two parts are its `area/case`.
pub(crate) fn recorded_for<'a>(of: &BTreeMap<String, &'a Value>, case: &str) -> Option<&'a Value> {
    let mut parts = case.rsplit('/');
    let (name, area) = (parts.next()?, parts.next()?);
    of.get(&format!("{area}/{name}")).copied()
}

/// [`compare`] against main's recorded run of the case: one time on main's side, which a slowdown
/// must still exceed with the fastest of this build's first and confirming runs (all of them, as
/// with a base build). Main's run is one sample, and noise only adds time, so a slow recorded run
/// can only hide a slowdown near the line, never make one.
pub(crate) fn compare_recorded(case: &str, pr: &Value, base: &Value, pr_runs: &[f64]) -> Finding {
    let base_runs: Vec<f64> = f(base, "seconds").map(|s| vec![s; pr_runs.len().max(1)]).unwrap_or_default();
    let mut finding = compare(case, pr, base, pr_runs, &base_runs);
    let each = format!(", fastest of {} runs each", pr_runs.len());
    let here = format!(", fastest of {} runs here against main's recorded run", pr_runs.len());
    let note = |m: &mut String| *m = m.replace(&each, &here);
    finding.fails.iter_mut().for_each(note);
    finding.warns.iter_mut().for_each(note);
    finding
}

pub(crate) fn needs_confirming(pr: &Value, base: &Value) -> bool {
    if !comparable(pr, base) {
        return false;
    }
    match (f(pr, "seconds"), f(base, "seconds")) {
        (Some(now), Some(then)) => grew(now, then, SLOWDOWN_FACTOR, SLOWDOWN_MIN_S),
        _ => false,
    }
}

/// Whether a finding differs from its base at all: a failure, a warning, an improvement or another
/// result without a new result number. Against an older recorded run, each such case is checked on
/// main's build of the base, the improvements too, as faster than an older run can still be slower
/// than the base.
fn differs(finding: &Finding) -> bool {
    !(finding.fails.is_empty() && finding.warns.is_empty() && finding.better.is_empty() && finding.unversioned.is_none())
}

/// How much slower than main's build on a picking run a case must be to be graded there with the
/// alternating runs. A slowdown fails at [`SLOWDOWN_FACTOR`] times on quiet runs; one run on a
/// shared CI machine can be slower than a quiet one (this build against main's recorded runs: 1.16
/// times at the 90th percentile and 1.49 at the 99th, over 8,074 timed cases in 20 runs on
/// 2026-12-08). Picking at this factor still reaches a case that fails when its picking run was up
/// to 2.0 / 1.3 = 1.54 times slower than a quiet run, and picks few others for the extra runs.
/// A case that could fail on time gets [`PICKING_RUNS`] picking runs, and any of them picks it, so
/// a slowdown is missed only when every one of them was that slow. No number of runs makes that
/// impossible: a slowdown hidden that way is shown on a later pull request's run, or by
/// `cargo xtask perf`.
const PICK_FACTOR: f64 = 1.3;

/// How many runs on main's build pick a case that took at least [`SLOWDOWN_MIN_S`] here (one that
/// took less cannot fail on time, and its output does not depend on noise: one run). See
/// [`PICK_FACTOR`].
const PICKING_RUNS: usize = 2;

/// Whether one run of a case on main's build (`there`) picks it for the alternating runs: it took
/// [`PICK_FACTOR`] times as long here (`seconds`, this build's fastest) with at least
/// [`SLOWDOWN_MIN_S`] here, it makes [`WORK_FACTOR`] times the kernel calls (and [`WORK_MIN`] more),
/// which fail with a slowdown of any size, or its output differs there as the gate fails it (the
/// mesh, the result number). Times alone are never a verdict: only the alternating runs grade the
/// case.
fn picked(name: &str, pr: &Value, there: &Value, seconds: Option<f64>) -> bool {
    let slower = match (seconds, f(there, "seconds")) {
        (Some(here), Some(then)) => comparable(pr, there) && here >= SLOWDOWN_MIN_S && here >= then * PICK_FACTOR,
        _ => false,
    };
    // Counted, so one run shows them exactly, on a case of any length.
    let more_work = match (u(pr, "/work/calls/solidcore"), u(there, "/work/calls/solidcore")) {
        (Some(now), Some(then)) => comparable(pr, there) && grew(now as f64, then as f64, WORK_FACTOR, WORK_MIN as f64),
        _ => false,
    };
    // The output on one run: compared with equal times, so only what does not depend on time.
    let once = compare(name, pr, there, &[1.0], &[1.0]);
    slower || more_work || !once.fails.is_empty() || once.unversioned.is_some()
}

/// The time left for the gate's extra runs on main's build and the confirming runs that go with
/// them: up to `KERNEL_PERF_DEADLINE` (seconds since the Unix epoch), which CI sets so that they end
/// within the job's time limit. `None`: no deadline (a local run).
fn time_left() -> Option<Duration> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    left_until(std::env::var("KERNEL_PERF_DEADLINE").ok().as_deref(), now)
}

/// The time from `now` to `deadline` (both seconds since the Unix epoch, the deadline as CI's
/// variable gives it): zero once past, `None` without a readable deadline.
fn left_until(deadline: Option<&str>, now: u64) -> Option<Duration> {
    let deadline: u64 = deadline?.trim().parse().ok()?;
    Some(Duration::from_secs(deadline.saturating_sub(now)))
}

/// A run with at most `want` (or less, as the deadline leaves: [`time_left`]); `None` when less than
/// [`MIN_RUN`] is left, so the run is not started.
fn bounded(o: &Options, want: Duration) -> Option<Options> {
    within(o, want, time_left())
}

/// [`bounded`] with the time `left` given. The run also carries the deadline itself, so a run of many
/// cases starts none of them, in any wave, that could not end in time.
fn within(o: &Options, want: Duration, left: Option<Duration>) -> Option<Options> {
    let left = o.deadline().map(|d| d.saturating_duration_since(std::time::Instant::now())).or(left);
    let limit = left.map_or(want, |left| want.min(left));
    (limit >= MIN_RUN).then(|| {
        let o = o.with_limit(limit);
        match left {
            Some(left) if o.deadline().is_none() => o.with_deadline(std::time::Instant::now() + left),
            _ => o,
        }
    })
}

/// The shortest time an extra run is started with: one that cannot finish in it is left out (and its
/// case is "not checked") rather than started and stopped.
const MIN_RUN: Duration = crate::kernel_cases::MIN_START;

/// How long an extra run of a case may take: [`RUN_ALLOWANCE`] times its run here, and at least
/// [`MIN_ALLOWANCE`]. Its run here is its whole process (`process_seconds`), which is what the limit
/// stops, not only the commands its `seconds` count: a case that loads for long must not be cut
/// short by a limit made from its commands alone. A run on main's build that takes longer shows main's build slower, not this
/// change, so stopping it hides no slowdown of this change; one here that takes longer is noise or a
/// hang, and is not graded.
fn allowance(pr: &Value) -> Duration {
    let here = f(pr, "seconds").unwrap_or(0.0).max(f(pr, "process_seconds").unwrap_or(0.0)).max(0.0);
    Duration::from_secs_f64((here * RUN_ALLOWANCE).max(MIN_ALLOWANCE.as_secs_f64()))
}

/// See [`allowance`].
const RUN_ALLOWANCE: f64 = 4.0;
/// See [`allowance`].
const MIN_ALLOWANCE: Duration = Duration::from_secs(30);

/// Compare one case's result with its base's. `pr_runs` and `base_runs` are its times, the first
/// run's and the confirming runs' (only the first when it needed no confirming).
/// The result-version check: a feature whose result this build makes otherwise than main, with the
/// same inputs, must carry a raised result number (`RESULT_VERSIONS` in
/// crates/kernel/src/result_versions.rs). A model saved by one build is taken by another up to the
/// first feature whose fingerprint differs or whose tag holds a number the other build does not
/// have; past it everything is evaluated again, so only features before it are checked: the first
/// whose bodies (`digest`) differ fails, with what to raise. Read from the `features` both runs
/// recorded (no evaluation of its own); a run without them (a main from before the check) checks
/// nothing.
pub(crate) fn unversioned(pr: &Value, base: &Value) -> Option<String> {
    let (now, then) = (pr["features"].as_array()?, base["features"].as_array()?);
    let numbers = pr["result_versions"].as_object()?;
    for (k, (p, b)) in now.iter().zip(then).enumerate() {
        if p["fingerprint"] != b["fingerprint"] {
            return None;
        }
        // Main's tag, as its saved model would keep it: a feature without one is evaluated again,
        // and so is one whose number for a family is not this build's.
        let tag = b["results"].as_object()?;
        if tag.iter().any(|(family, n)| numbers.get(family) != Some(n)) {
            return None;
        }
        if p["digest"] == b["digest"] {
            continue;
        }
        let name = p["name"].as_str().unwrap_or("?");
        let families: Vec<String> = tag.iter().map(|(f, n)| format!("{f} {n}")).collect();
        return Some(if families.is_empty() {
            format!(
                "result changed without a new result number: feature {} ({name}) makes other bodies than on main from the same inputs, \
                 and it calls no numbered kernel family, so a design saved by main would keep main's result for it. Change its \
                 fingerprint (fingerprint() in crates/doc/src/eval.rs) for the feature kind whose code changed",
                k + 1
            )
        } else {
            let names: Vec<&str> = tag.keys().map(String::as_str).collect();
            format!(
                "result changed without a new result number: feature {} ({name}) makes other bodies than on main from the same inputs, \
                 and the kernel families it calls keep their numbers ({}), so a design saved by main would keep main's result for it. \
                 Raise the number of the family whose operations now give another result ({}) in RESULT_VERSIONS, \
                 crates/kernel/src/result_versions.rs; if the feature's own code changed and not the kernel's, change its fingerprint \
                 (fingerprint() in crates/doc/src/eval.rs) instead",
                k + 1,
                families.join(", "),
                names.join(" or ")
            )
        });
    }
    None
}

pub(crate) fn compare(case: &str, pr: &Value, base: &Value, pr_runs: &[f64], base_runs: &[f64]) -> Finding {
    let mut out = Finding { case: case.to_string(), unversioned: unversioned(pr, base), ..Finding::default() };
    // A result with no rule is shown to the maintainers and not graded.
    if let Some(m) = unrecognised(pr, base) {
        return Finding { case: case.to_string(), unrecognised: Some(m), ..Finding::default() };
    }
    // A case that does not run to its end on both builds, or whose status changed, has no time or
    // output to compare: its status is the rig's gate's to grade (KNOWN_FAILING, the ladder's
    // golden). One that now passes is worth saying.
    if !comparable(pr, base) {
        if pr["status"] == "pass" && ran(base) {
            out.better.push(format!("now passes its checks (main: {})", base["status"].as_str().unwrap_or("?")));
        } else if pr["status"] == "fail" && base["status"] == "pass" {
            // The rig's own gate fails it; say if it got slower too, so the author sees both
            // (#25994: refused on 0.54.1, and 6× slower to get there).
            if let (Some(now), Some(then)) = (fastest(pr_runs), fastest(base_runs))
                && grew(now, then, WARN_FACTOR, SLOWDOWN_MIN_S)
            {
                out.warns.push(format!("now fails its checks (main: pass), and slower: {}{}", times(now, then), time_went(pr, base)));
            }
        }
        return out;
    }
    if let (Some(now), Some(then)) = (fastest(pr_runs), fastest(base_runs)) {
        out.ratio = (then > 0.0).then(|| now / then);
        // A slowdown fails only when it held over the first run and every confirming run, on both
        // builds: a confirming run that crashed, hung or ended otherwise gives no time, and then the
        // slowdown is not proven, so it is a warning (the outputs are still graded below).
        let confirmed = pr_runs.len() > CONFIRM_RUNS && base_runs.len() > CONFIRM_RUNS;
        if grew(now, then, SLOWDOWN_FACTOR, SLOWDOWN_MIN_S) && confirmed {
            out.fails.push(format!(
                "slower: {}, fastest of {} runs each{}",
                times(now, then),
                pr_runs.len().min(base_runs.len()),
                time_went(pr, base)
            ));
        } else if grew(now, then, SLOWDOWN_FACTOR, SLOWDOWN_MIN_S) {
            out.warns.push(format!(
                "slower: {}{}, not confirmed: {} of {} runs on this build and {} on main completed",
                times(now, then),
                time_went(pr, base),
                pr_runs.len(),
                CONFIRM_RUNS + 1,
                base_runs.len()
            ));
        } else if grew(now, then, WARN_FACTOR, SLOWDOWN_MIN_S) {
            out.warns.push(format!("slower: {}{}", times(now, then), time_went(pr, base)));
        } else if grew(then, now, SLOWDOWN_FACTOR, SLOWDOWN_MIN_S) {
            out.better.push(format!("faster: {}", times(now, then)));
        }
    }
    // Calls into the kernel: counted, so the same on every run. They are not a cost by themselves
    // (a cheaper algorithm may make more, cheaper calls), so they fail only with a case that is
    // also slower by the warning's factor, which they prove is no noise; or with no time to say
    // otherwise. Otherwise they are a warning.
    if let (Some(now), Some(then)) = (u(pr, "/work/calls/solidcore"), u(base, "/work/calls/solidcore"))
        && grew(now as f64, then as f64, WORK_FACTOR, WORK_MIN as f64)
    {
        let message = format!("more kernel calls: {now} vs {then}{}", busiest(pr, base));
        match out.ratio {
            Some(r) if r < WARN_FACTOR => out.warns.push(format!("{message}, but not slower")),
            _ => out.fails.push(message),
        }
    }
    // The output: closed meshes stay closed, every body still meshes, no mesh much denser and no
    // body cut into many more faces.
    let (open_now, open_then) =
        (u(pr, "/mesh/open_edges").zip(u(pr, "/mesh/over_shared_edges")), u(base, "/mesh/open_edges").zip(u(base, "/mesh/over_shared_edges")));
    match (open_now, open_then) {
        (Some((open, over)), Some((0, 0))) if open + over > 0 => {
            out.fails.push(format!("mesh no longer closed: {open} open, {over} over-shared edges (base: none)"));
        }
        (Some((open, over)), Some((was_open, was_over)))
            if grew((open + over) as f64, (was_open + was_over) as f64, OPEN_FACTOR, OPEN_MIN as f64) =>
        {
            out.fails.push(format!("mesh more open: {open} open, {over} over-shared edges (base: {was_open} open, {was_over} over-shared)"));
        }
        _ => {}
    }
    let (unmeshed_now, unmeshed_then) = (u(pr, "/mesh/unmeshed"), u(base, "/mesh/unmeshed"));
    if let (Some(now), Some(then)) = (unmeshed_now, unmeshed_then)
        && now > then
    {
        let was = if then == 0 { String::new() } else { format!(" (base: {then})") };
        out.fails.push(format!("{now} body(ies) no longer mesh{was}"));
    }
    // Triangles compare only when the same bodies meshed on both: a body that meshes now and did
    // not on the base adds its triangles by being fixed.
    if let (Some(now), Some(then)) = (u(pr, "/mesh/triangles"), u(base, "/mesh/triangles"))
        && unmeshed_now == unmeshed_then
    {
        if grew(now as f64, then as f64, DENSER_FACTOR, DENSER_MIN_TRIANGLES as f64) {
            out.fails.push(format!("mesh denser: {now} triangles vs {then}"));
        } else if grew(then as f64, now as f64, DENSER_FACTOR, DENSER_MIN_TRIANGLES as f64) {
            out.better.push(format!("mesh lighter: {now} triangles vs {then}"));
        }
    }
    if let (Some(now), Some(then)) = (u(pr, "/measured/faces"), u(base, "/measured/faces"))
        && grew(now as f64, then as f64, FACES_FACTOR, FACES_MIN as f64)
    {
        out.fails.push(format!("more faces: {now} vs {then}"));
    }
    out
}

/// The spans whose own time grew the most between the first runs, for a slowdown's message: where
/// its time went (`work.self_ms`), the three that grew by a millisecond or more. A base that
/// recorded no span times (a main from before them) has nothing to compare: then the three spans
/// this build spent most on, never a comparison with a time that was not measured.
fn time_went(pr: &Value, base: &Value) -> String {
    let ms = |r: &Value| -> Option<BTreeMap<String, f64>> {
        r["work"]["self_ms"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect())
    };
    let s = |ms: f64| if ms >= 1000.0 { format!("{:.1} s", ms / 1000.0) } else { format!("{ms:.0} ms") };
    let Some(now) = ms(pr) else { return String::new() };
    let Some(then) = ms(base) else {
        let mut most: Vec<(&String, &f64)> = now.iter().filter(|(_, ms)| **ms >= 1.0).collect();
        most.sort_by(|a, b| b.1.total_cmp(a.1).then(a.0.cmp(b.0)));
        let top: Vec<String> = most.iter().take(3).map(|(k, ms)| format!("{k} {}", s(**ms))).collect();
        return if top.is_empty() { String::new() } else { format!("; most of its time: {} (main recorded no span times)", top.join(", ")) };
    };
    let mut grown: Vec<(f64, &String, f64, f64)> = now
        .iter()
        .map(|(k, n)| {
            let was = then.get(k).copied().unwrap_or(0.0);
            (n - was, k, *n, was)
        })
        .filter(|(d, ..)| *d >= 1.0)
        .collect();
    grown.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    let top: Vec<String> = grown.iter().take(3).map(|(_, k, n, was)| format!("{k} {} vs {}", s(*n), s(*was))).collect();
    if top.is_empty() { String::new() } else { format!("; the time went to {}", top.join(", ")) }
}

/// The kernel spans whose counts grew the most, for a failure's message: where the extra work is.
fn busiest(pr: &Value, base: &Value) -> String {
    let spans = |r: &Value| -> BTreeMap<String, u64> {
        r["work"]["spans"].as_object().map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect()).unwrap_or_default()
    };
    let (now, then) = (spans(pr), spans(base));
    let mut grown: Vec<(u64, &String, u64, u64)> = now
        .iter()
        .filter(|(k, _)| k.starts_with("solidcore "))
        .map(|(k, n)| {
            let was = then.get(k).copied().unwrap_or(0);
            (n.saturating_sub(was), k, *n, was)
        })
        .filter(|(d, ..)| *d > 0)
        .collect();
    grown.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    let top: Vec<String> = grown.iter().take(3).map(|(_, k, n, was)| format!("{} {n} vs {was}", k.trim_start_matches("solidcore "))).collect();
    if top.is_empty() { String::new() } else { format!(" (most: {})", top.join(", ")) }
}

/// The accepted slowdowns, `case → "<limit> <why>"`, from the list's text: one a line, `<case> <limit> <why>`, `#`
/// starts a comment; a line without a reason or a case listed twice is an error.
pub(crate) fn accepted(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (case, why) = line.split_once(char::is_whitespace).map_or((line, ""), |(c, w)| (c, w.trim()));
        let Some((_, reason)) = limit(why) else {
            return Err(format!(
                "{ACCEPTED} line {}: {case} needs a limit and a reason: `<case> <up to how many times as slow, like 3x> <why the slowdown is worth it>`",
                n + 1
            ));
        };
        if reason.is_empty() {
            return Err(format!("{ACCEPTED} line {}: {case} gives no reason (`<case> <limit, like 3x> <why the slowdown is worth it>`)", n + 1));
        }
        if out.insert(case.to_string(), why.to_string()).is_some() {
            return Err(format!("{ACCEPTED} line {}: {case} is listed twice", n + 1));
        }
    }
    Ok(out)
}

/// An acceptance's limit and reason: `3x the exact fit…` gives 3.0 and `the exact fit…`. The limit
/// is how many times as slow as on the base the case may get (`1x` and up): past it, the case fails
/// again, so an acceptance of 3× does not let 40× through.
pub(crate) fn limit(why: &str) -> Option<(f64, &str)> {
    let (first, rest) = why.split_once(char::is_whitespace).unwrap_or((why, ""));
    let factor: f64 = first.strip_suffix(['x', 'X', '×'])?.parse().ok()?;
    (factor.is_finite() && factor >= 1.0).then_some((factor, rest.trim()))
}

/// Whether an acceptance covers a failing case: it is listed, and its slowdown is within the
/// line's limit (a line without a limit, which the list never gives, covers any).
fn covered(f: &Finding, accepted: &BTreeMap<String, String>) -> bool {
    accepted.get(&f.case).is_some_and(|why| match (limit(why), f.ratio) {
        (Some((max, _)), Some(r)) => r <= max,
        _ => true,
    })
}

/// The acceptances that count for this change: a case `base` (the list as the base has it) does
/// not accept, or one whose limit this change raises. A line the base has was a change before this
/// one: the base build already has that slowdown, so it no longer shows here; a reworded reason or a
/// lower limit accepts nothing new. The PR checks count the same lines (`addedSlowdowns`), so a
/// raised limit needs a maintainer's label as a new line does.
pub(crate) fn new_acceptances(now: &str, base: &str) -> Result<BTreeMap<String, String>, String> {
    let (now, base) = (accepted(now)?, accepted(base)?);
    let factor = |why: &str| limit(why).map(|(x, _)| x);
    Ok(now
        .into_iter()
        .filter(|(case, why)| match (base.get(case).and_then(|b| factor(b)), factor(why)) {
            (Some(was), Some(is)) => is > was,
            _ => true,
        })
        .collect())
}

/// The acceptances for the cases this run compared (`ran`), and the cases accepted that do not
/// exist at all (`exists` says whether one does). An acceptance of a case another shard runs is
/// that shard's to grade.
pub(crate) fn this_run(
    accepted: BTreeMap<String, String>,
    ran: &BTreeSet<String>,
    exists: impl Fn(&str) -> bool,
) -> (BTreeMap<String, String>, Vec<String>) {
    let unknown = accepted.keys().filter(|c| !ran.contains(*c) && !exists(c)).cloned().collect();
    (accepted.into_iter().filter(|(c, _)| ran.contains(c)).collect(), unknown)
}

/// The gate's verdict over every case, as text (a Markdown table for the job summary), and
/// whether it passes. A failure on an accepted case is shown with its reason and fails nothing;
/// an acceptance of a case that has no failure fails, so the list holds only what it needs.
#[cfg(test)]
pub(crate) fn verdict(what: &str, findings: &[Finding], accepted: &BTreeMap<String, String>, compared: usize) -> (String, bool) {
    verdict_with(what, findings, accepted, compared, false, true)
}

/// [`verdict`], saying how main's side was measured: `recorded` when it is main's own run of the
/// cases (`--base-results`), not a base build run here. When the check does not block
/// (`blocking` false: see [`blocks`]), a failure is labelled "shown", not FAIL, and its help does
/// not say the pull request is blocked.
pub(crate) fn verdict_with(
    what: &str,
    findings: &[Finding],
    accepted: &BTreeMap<String, String>,
    compared: usize,
    recorded: bool,
    blocking: bool,
) -> (String, bool) {
    let mut md = String::new();
    let mut pass = true;
    let fail = if blocking { "**FAIL**" } else { "shown (not blocking)" };
    let failing: BTreeSet<&str> = findings.iter().filter(|f| !f.fails.is_empty()).map(|f| f.case.as_str()).collect();
    let rows: Vec<&Finding> =
        findings.iter().filter(|f| !(f.fails.is_empty() && f.warns.is_empty() && f.better.is_empty() && f.unversioned.is_none())).collect();
    let (mut fails, mut warns, mut better) = (0, 0, 0);
    let mut table = String::from("| Case | Result | Against main |\n|---|---|---|\n");
    for f in &rows {
        let (result, what) = if let Some(m) = &f.unversioned {
            // No acceptance covers it: the fix is one number. Against an older main run it is shown,
            // not failed, as a slowdown is: main may have changed that result itself since. Its other
            // failures count as usual.
            pass = false;
            if !f.fails.is_empty() && !covered(f, accepted) {
                fails += 1;
            }
            (fail, std::iter::once(m.clone()).chain(f.fails.iter().cloned()).collect::<Vec<_>>().join("; "))
        } else if !f.fails.is_empty() {
            match accepted.get(&f.case) {
                Some(why) if covered(f, accepted) => ("accepted", format!("{} (accepted: {why})", f.fails.join("; "))),
                Some(why) => {
                    pass = false;
                    fails += 1;
                    let max = limit(why).map_or(String::new(), |(m, _)| format!("{m}×"));
                    (fail, format!("{}: past its accepted limit of {max} ({ACCEPTED})", f.fails.join("; ")))
                }
                None => {
                    pass = false;
                    fails += 1;
                    (fail, f.fails.join("; "))
                }
            }
        } else if !f.warns.is_empty() {
            warns += 1;
            ("warning", f.warns.join("; "))
        } else {
            better += 1;
            ("better", f.better.join("; "))
        };
        let _ = writeln!(table, "| {} | {result} | {} |", f.case, what.replace('|', "/"));
    }
    let unaccepted: Vec<&Finding> = findings.iter().filter(|f| !f.fails.is_empty() && !covered(f, accepted)).collect();
    // An acceptance is unneeded only for a case whose comparison finished without a failure: one
    // main's build of the base could not check may still need it.
    // Nor one with a result the gate has no rule for: it was not compared at all.
    let unsettled: BTreeSet<&str> = findings.iter().filter(|f| f.unchecked || f.unrecognised.is_some()).map(|f| f.case.as_str()).collect();
    let stale: Vec<&String> = accepted.keys().filter(|c| !failing.contains(c.as_str()) && !unsettled.contains(c.as_str())).collect();
    for c in &stale {
        pass = false;
        let fix = if blocking { "remove its line" } else { "if your change added its line, remove it" };
        let _ = writeln!(table, "| {c} | {fail} | listed in {ACCEPTED} but not slower or worse: {fix} |");
    }
    let unversioned = findings.iter().filter(|f| f.unversioned.is_some()).count();
    let renumber = if unversioned == 0 { String::new() } else { format!(", {unversioned} with another result and no new result number") };
    let _ = writeln!(
        md,
        "### Speed and quality against main: {what}\n\n{compared} cases compared: {fails} dramatically slower or worse{renumber}, {} accepted, {warns} warnings, {better} better.\n",
        failing.len() - fails
    );
    if !rows.is_empty() || !stale.is_empty() {
        md += &table;
    }
    if !unaccepted.is_empty() {
        md += &explain_as(&unaccepted, recorded, blocking);
    }
    if unversioned > 0 {
        let _ = write!(
            md,
            "\n**Why {} {} on its result number.**{} A design keeps each feature's result when it is saved, tagged with the number \
             of every kernel family (make, boolean, blend, offset, split, exchange) the feature called. Another build opens it at once \
             with those results, up to the first feature whose inputs or numbers differ, and evaluates the rest. Each case above makes \
             another result for a feature whose inputs and numbers are the same as on main, so a design saved by main would show \
             main's result for it, not this build's. **What to do:** raise the number the message names by one in `RESULT_VERSIONS` \
             (crates/kernel/src/result_versions.rs) in this pull request. Designs then rebuild that family's features once when they \
             open. If the change is the feature's own code and not the kernel's, change its fingerprint in fingerprint() \
             (crates/doc/src/eval.rs) instead, so only that kind of feature is rebuilt. Before you push, see it on your machine: {}.\n",
            if unversioned == 1 { "this case".to_string() } else { format!("these {unversioned} cases") },
            if blocking { "fails" } else { "is flagged, without blocking," },
            if blocking {
                ""
            } else {
                " The note at the top says why this check does not block your pull request: nothing is required unless your change touches this case."
            },
            findings
                .iter()
                .filter(|f| f.unversioned.is_some())
                .map(|f| format!("`cargo xtask perf {}`", perf_scope(&f.case)))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !stale.is_empty() && blocking {
        let _ = write!(
            md,
            "\n**Why this fails.** {ACCEPTED} accepts a slowdown for a case this change does not make slower or worse. \
             **What to do:** remove that line. The list holds only the slowdowns a change needs, so each line keeps saying why its case got slower.\n"
        );
    } else if !stale.is_empty() {
        // Compared with an older main run, the list holds main's own later lines too: one may
        // look unneeded here only because main's results do not have its slowdown yet.
        let _ = write!(
            md,
            "\n**Why the gate flags this, without blocking.** {ACCEPTED} accepts a slowdown for a case that was not slower or worse in this run. \
             Nothing is required while this check does not block. If your change added that line, remove it: the list holds only the slowdowns a change needs. \
             A line that main added is not yours to remove.\n"
        );
    }
    (md, pass)
}

/// What a failure means, in words for someone who does not know the gate: one line per kind of
/// failure among `failing`, by the start of its message.
const MEANINGS: &[(&str, &str)] = &[
    (
        "slower",
        "**slower**: the case takes more than {SLOWDOWN_FACTOR}× as long as on main (and {SLOWDOWN_MIN_S} s more). The message names the kernel functions that took the extra time.",
    ),
    (
        "more kernel calls",
        "**more kernel calls**: the case makes the kernel do more than {WORK_FACTOR}× the work it does on main. These are counted, not timed, so the number is exact on any machine; the message names the functions called more often.",
    ),
    (
        "mesh no longer closed",
        "**mesh no longer closed**: the result now has holes (edges with one face, or more than two). That is a worse result, not a slower one: it cannot be 3D printed or measured as a solid.",
    ),
    ("body", "**no longer meshes**: a body of the result can no longer be turned into triangles, so it cannot be shown or exported."),
    (
        "mesh more open",
        "**mesh more open**: the result already had holes on main, and this change makes them far bigger ({OPEN_FACTOR}× the open edges).",
    ),
    (
        "mesh denser",
        "**mesh denser**: the result has more than {DENSER_FACTOR}× the triangles it has on main: heavier to show, export and print, with nothing gained.",
    ),
    (
        "more faces",
        "**more faces**: the solid has more than {FACES_FACTOR}× the faces it has on main: usually a face split that should not happen, which makes every later step slower.",
    ),
];

/// The help under a failing verdict: why it fails, what each kind of failure means, and what to do,
/// step by step, with the commands for these cases.
#[cfg(test)]
fn explain(failing: &[&Finding], recorded: bool) -> String {
    explain_as(failing, recorded, true)
}

/// [`explain`], for a check that blocks (`blocking`) or one that only shows what it finds: then it
/// says that nothing is required, and how the same finding would block.
fn explain_as(failing: &[&Finding], recorded: bool, blocking: bool) -> String {
    let n = failing.len();
    let how = if recorded {
        format!(
            "Each case is a small model that CI builds with your branch and compares with what main recorded for the same case \
             on its own run. A slowdown was measured {CONFIRM_RUNS} more times on your branch, and even its fastest run was \
             still more than twice main's time, so it is not a slow or busy runner."
        )
    } else {
        format!(
            "Each case is a small model that CI builds with your branch and with main, on the same machine, \
             and a slowdown was measured {CONFIRM_RUNS} more times on each, so it is not a slow or busy runner."
        )
    };
    let cases = if n == 1 { "1 case".to_string() } else { format!("{n} cases") };
    let why = if blocking {
        format!("**Why this fails.** This change makes {cases} dramatically slower or worse than on main.")
    } else {
        format!(
            "**Why the gate flags this, without blocking.** {cases} ran dramatically slower or worse than in main's results. \
             The note at the top says why this check does not block your pull request."
        )
    };
    let mut md = format!(
        "\n{why} {how} \
         Main should not get dramatically slower or worse unless someone decides it is worth it: such a change \
         reached main before and took weeks to find (#25995).\n\n**What it means:**\n\n"
    );
    for &(start, meaning) in MEANINGS {
        if failing.iter().any(|f| f.fails.iter().any(|m| m.starts_with(start) || (start == "body" && m.contains("no longer mesh")))) {
            let meaning = meaning
                .replace("{SLOWDOWN_FACTOR}", &SLOWDOWN_FACTOR.to_string())
                .replace("{SLOWDOWN_MIN_S}", &SLOWDOWN_MIN_S.to_string())
                .replace("{WORK_FACTOR}", &WORK_FACTOR.to_string())
                .replace("{DENSER_FACTOR}", &DENSER_FACTOR.to_string())
                .replace("{FACES_FACTOR}", &FACES_FACTOR.to_string())
                .replace("{OPEN_FACTOR}", &OPEN_FACTOR.to_string());
            let _ = writeln!(md, "- {meaning}");
        }
    }
    md += "\n**What to do:**\n\n1. See it on your machine, with this branch checked out:\n\n   ```sh\n";
    for f in failing {
        for line in reproduce(&f.case).lines() {
            let _ = writeln!(md, "   {line}");
        }
    }
    if !blocking {
        let _ = write!(
            md,
            "   ```\n\n\
             2. Nothing is required while this check does not block. If the cause is your change, fix it now, and run step 1's \
             `cargo xtask perf` on your machine before you push the fix: once the gate \
             blocks (not in its warning-only rollout) and compares with main's results for your base or an equivalent run, \
             the same finding fails the check.\n\n\
             More: tests/kernel-cases/README.md, \"The speed and quality gate\".\n"
        );
        return md;
    }
    let _ = write!(
        md,
        "   ```\n\n\
         2. Look in the functions the message names and fix the cause. Before you push the fix, run step 1's `cargo xtask perf` \
         on your machine: it builds your branch and its merge-base with upstream/main and compares them, so you see in minutes whether \
         the fix works, without waiting for CI. Then push: the check runs again. Re-running CI without a change gives the same \
         result, as each failure is already confirmed.\n\
         3. If the slowdown is the point of your change (an exact result where an approximate one was, a model that used to be refused), \
         add `<case> <limit> <why>` to `{ACCEPTED}` (the limit is how many times as slow it may get, like `3x`) and say why in the pull request. That line is a request: a maintainer decides, \
         and adds the `slowdown-accepted` label if they agree. Nothing else is needed from you.\n\n\
         **When this check stops blocking your pull request.** Nobody has to unblock it by hand. Either you push code that no longer makes \
         the case dramatically slower or worse, and the check passes on that push (remove any line you added for the case). Or a maintainer \
         accepts the slowdown: with your line in the list and their `slowdown-accepted` label on the PR, the check passes.\n\n\
         More: tests/kernel-cases/README.md, \"The speed and quality gate\".\n"
    );
    md
}

/// The gate over a run: `results` are this build's, in the order of `list`. Runs every case on
/// the base build (`o.base_cli`), confirms each slowdown with more alternating runs, writes
/// `perf.json` and the base's results to the run's folder, and appends the report to the GitHub
/// job summary when there is one.
pub(crate) fn gate(o: &Options, list: &[PathBuf], results: &[Value]) -> Result<String, String> {
    if o.base_cli.is_none() && o.base_results.is_none() {
        return Ok(String::new());
    }
    let cases_dir = root().join("tests/kernel-cases");
    let rel = |c: &Path| c.strip_prefix(&cases_dir).unwrap_or(c).to_string_lossy().replace('\\', "/");
    // Main's side of each case: its own recorded run (CI, no build), or a base build run here.
    // With both (CI, when main's recorded run is of an older main commit), the recorded run picks
    // the cases that differ, and each of those is graded on runs of the base build instead.
    let (base_owned, base_one): (Vec<Value>, Option<Options>) = match (&o.base_results, &o.base_cli) {
        (Some(file), base_cli) => {
            let text = std::fs::read_to_string(file).map_err(|e| format!("--base-results {}: {e}", file.display()))?;
            let recorded: Value = serde_json::from_str(&text).map_err(|e| format!("--base-results {}: {e}", file.display()))?;
            let of = recorded_by_case(&recorded);
            println!("speed and quality: comparing with main's recorded run ({} of {} case(s) recorded)", of.len(), list.len());
            let base_one = base_cli.as_deref().map(|c| o.with_cli(c, o.out.join("base")).with_jobs(1));
            (list.iter().map(|c| recorded_for(&of, &rel(c)).cloned().unwrap_or(Value::Null)).collect(), base_one)
        }
        (None, Some(base_cli)) => {
            let base_opts = o.with_cli(base_cli, o.out.join("base"));
            // Only a case that ran to its end on this build has a time and an output to compare: one
            // that crashed, hung or is not supported is the rig's own gate's, and running it again on
            // the base would only spend its timeout twice.
            let comparable: Vec<PathBuf> = list.iter().zip(results).filter(|(_, r)| ran(r)).map(|(c, _)| c.clone()).collect();
            println!("speed and quality: running {} case(s) on the base build ({base_cli})", comparable.len());
            let base_ran = crate::kernel_cases::run_all(&base_opts, &comparable);
            crate::kernel_cases::save_results(&base_opts, &base_ran)?;
            let mut base_of: BTreeMap<&PathBuf, Value> = comparable.iter().zip(base_ran).collect();
            (list.iter().map(|c| base_of.remove(c).unwrap_or(Value::Null)).collect(), Some(base_opts.with_jobs(1)))
        }
        (None, None) => return Ok(String::new()),
    };
    let recorded = o.base_results.is_some();
    // Main's recorded run with a base build beside it: each difference is checked on the base build.
    let recheck = recorded && base_one.is_some();
    // One case at a time from here: the confirming runs must not share the machine.
    let pr_one = o.with_cli(o.cli.as_deref().unwrap_or_default(), o.out.join("confirm"));
    let mut findings = Vec::new();
    // Whether any case was graded on main's build of the base: the report's note says so.
    let mut checked_any = false;
    // Whether any differing case could not be graded there (main's build did not run it to its end).
    let mut unchecked_any = false;
    let mut runs = Vec::new();
    // Main's side each case was graded against in the end (the base build's row when it was
    // checked there): what the maintainers' section shows.
    let mut bases = Vec::new();
    // This build's row each case was graded on, for the same section.
    let mut pr_rows = Vec::new();
    // This change's acceptances, read before the cases: a case one names is checked on main's build
    // of the base even where it matches the recorded run, as main may have got faster since, and
    // only a completed run there can show the line is not needed.
    let accepted = new_acceptances(&read_accepted(&o.accepted)?, o.accepted_base.as_deref().unwrap_or_default())?;
    // A slowdown or a worse output the older recorded run hides: main got faster on a case, or
    // fixed its output, after that run, and this change takes it back, so the case matches the
    // recorded run and would not be rechecked. Each case that ran to its end here runs once on
    // main's build, the cases in parallel as the area's own run, within the job's time; one that
    // looks slower or worse there ([`picked`]) is checked on main's build as a difference is. One
    // run only picks the case: the alternating runs of [`on_base_build`] grade it. A case a new
    // acceptance names is checked there anyway.
    let mut screened: BTreeMap<&PathBuf, Vec<Value>> = BTreeMap::new();
    // Whether the cases are to be picked on main's build (see `screened`), and how many of them got
    // no picking run there that ran to its end.
    let screen_wanted = recheck && o.base_cli.is_some();
    let mut unscreened = 0usize;
    if let (true, Some(base_cli)) = (recheck, o.base_cli.as_deref()) {
        let pick: Vec<(PathBuf, Duration)> = list
            .iter()
            .zip(results)
            .filter(|(case, pr)| ran(pr) && !accepted.contains_key(&rel(case)))
            .map(|(case, pr)| (case.clone(), allowance(pr)))
            .collect();
        let longest = pick.iter().map(|(_, d)| *d).max().unwrap_or(MIN_ALLOWANCE);
        match bounded(&o.with_cli(base_cli, o.out.join("base-screen")), longest) {
            Some(screen) => {
                println!(
                    "speed and quality: running {} case(s) once on main's build of the base, for a slowdown or a change main's older recorded run would hide",
                    pick.len()
                );
                let cases: Vec<PathBuf> = pick.iter().map(|(c, _)| c.clone()).collect();
                let ran_there = crate::kernel_cases::run_all(&screen, &cases);
                for (case, there) in list.iter().filter(|c| cases.contains(c)).zip(ran_there) {
                    screened.entry(case).or_default().push(there);
                }
                // The cases that could fail on time run again ([`PICKING_RUNS`]): one slow run must
                // not hide a slowdown alone.
                let timed: Vec<PathBuf> = list
                    .iter()
                    .zip(results)
                    .filter(|(case, pr)| cases.contains(case) && f(pr, "seconds").is_some_and(|s| s >= SLOWDOWN_MIN_S))
                    .map(|(case, _)| case.clone())
                    .collect();
                for run in 1..PICKING_RUNS {
                    let Some(again) =
                        bounded(&o.with_cli(base_cli, o.out.join(format!("base-screen-{}", run + 1))), longest).filter(|_| !timed.is_empty())
                    else {
                        break;
                    };
                    let ran_there = crate::kernel_cases::run_all(&again, &timed);
                    for (case, there) in list.iter().filter(|c| timed.contains(c)).zip(ran_there) {
                        screened.entry(case).or_default().push(there);
                    }
                }
            }
            None => println!("speed and quality: no time left in the job to run the cases on main's build of the base"),
        }
    }
    for ((case, pr), b) in list.iter().zip(results).zip(&base_owned) {
        let (mut pr_runs, mut base_runs): (Vec<f64>, Vec<f64>) = (f(pr, "seconds").into_iter().collect(), f(b, "seconds").into_iter().collect());
        // Whether the job's time ran out before this case's confirming runs: an unconfirmed
        // slowdown fails nothing, so the case is shown as not confirmed.
        let mut cut = false;
        // A confirming run whose result the gate has no rule for: shown to the maintainers with
        // that row (and on which side), not dropped as a missing time.
        let mut odd: Option<(String, Value, bool)> = None;
        if needs_confirming(pr, b) && o.cli.is_some() {
            println!("speed and quality: {} looks slower, confirming", rel(case));
            let want = allowance(pr);
            // Against main's exact recorded run (no build of the base to check on) the confirming
            // runs decide a blocking verdict, as before the job's time was shared: they run to
            // their own limit, never cut by the job's time. Only the extra runs of an older
            // comparison are bounded by it.
            let confirm = |o: &Options| if recheck { bounded(o, want) } else { Some(o.without_deadline().with_limit(want)) };
            for _ in 0..CONFIRM_RUNS {
                if let Some(base_one) = base_one.as_ref().filter(|_| !recorded) {
                    match confirm(base_one) {
                        Some(one) => {
                            let again = crate::kernel_cases::run_case_once(&one, case);
                            if let Some(m) = unrecognised(&Value::Null, &again) {
                                odd.get_or_insert((m, again.clone(), true));
                            }
                            base_runs.extend(confirming_time(&again, b));
                        }
                        None => cut = true,
                    }
                }
                match confirm(&pr_one) {
                    Some(one) => {
                        let again = crate::kernel_cases::run_case_once(&one, case);
                        if let Some(m) = unrecognised(&again, &Value::Null) {
                            odd.get_or_insert((m, again.clone(), false));
                        }
                        pr_runs.extend(confirming_time(&again, pr));
                    }
                    None => cut = true,
                }
            }
        }
        let mut finding = if recorded { compare_recorded(&rel(case), pr, b, &pr_runs) } else { compare(&rel(case), pr, b, &pr_runs, &base_runs) };
        let mut b = b.clone();
        // Every difference from the recorded run, better ones too: faster than an older main run
        // can still be slower than the base, where main got faster since.
        // Picked on its one run on main's build, with this build's fastest time after any
        // confirming runs here.
        let fastest = pr_runs.iter().copied().reduce(f64::min);
        let hidden = screened.get(case).is_some_and(|runs| runs.iter().any(|there| picked(&rel(case), pr, there, fastest)));
        // A picking run whose result the gate has no rule for: shown to the maintainers with that
        // row, as one on the check's own runs is.
        let strange = screened.get(case).and_then(|runs| runs.iter().find_map(|there| unrecognised(pr, there).map(|m| (m, there.clone()))));
        if hidden && !differs(&finding) {
            println!("speed and quality: {} matches main's older recorded run but looks slower or worse on main's build of the base", rel(case));
        }
        // This build's row the case was graded on: a fresh run's when it was checked on main's build.
        let mut pr_row = pr.clone();
        // Checked on main's build of the base to the end (graded there).
        let mut checked_there = false;
        if let Some((m, row, mains)) = odd {
            finding = Finding { case: rel(case), unrecognised: Some(m), ..Finding::default() };
            if mains {
                (b, base_runs) = (row, Vec::new());
            } else {
                pr_row = row;
            }
            cut = false;
        } else if let Some((m, there)) = strange {
            (finding, b, base_runs) = (Finding { case: rel(case), unrecognised: Some(m), ..Finding::default() }, there, Vec::new());
            cut = false;
        } else if let Some(base_one) = base_one.as_ref().filter(|_| recheck && (differs(&finding) || hidden || accepted.contains_key(&rel(case)))) {
            match on_base_build(base_one, &pr_one, case, &rel(case), pr, &mut pr_runs) {
                Some((checked, base_first, runs_there, fresh)) => {
                    // Graded there only when it reached the comparison: an unknown result is the
                    // maintainers', and a case not fully checked makes the note partial.
                    if checked.unrecognised.is_none() {
                        checked_any = true;
                    }
                    unchecked_any |= checked.unchecked;
                    (finding, b, base_runs, pr_row) = (checked, base_first, runs_there, fresh);
                    checked_there = true;
                    cut = false;
                }
                None => {
                    unchecked(&mut finding, &rel(case));
                    unchecked_any = true;
                    cut = false;
                }
            }
        }
        if cut {
            work_unconfirmed(&mut finding);
            unconfirmed(&mut finding, &rel(case));
        }
        // No picking run on main's build ran to its end (no time was left, or every run there
        // stopped): a change main made since its recorded run is not ruled out. One row per case
        // would flood the report, so the cases are counted for its note (one shown as not checked
        // already has its row); an acceptance of one is not called unneeded.
        let wanted = screen_wanted && ran(pr) && !accepted.contains_key(&rel(case));
        if wanted
            && !checked_there
            && !finding.unchecked
            && finding.unrecognised.is_none()
            && !screened.get(case).is_some_and(|runs| runs.iter().any(ran))
        {
            finding.unchecked = true;
            unscreened += 1;
        }
        finding.case = rel(case);
        runs.push(json!({"case": rel(case), "pr_seconds": pr_runs, "base_seconds": base_runs, "pr_work": pr_row["work"]["calls"], "base_work": b["work"]["calls"],
            "pr_mesh": pr_row["mesh"], "base_mesh": b["mesh"], "fails": finding.fails, "warns": finding.warns, "better": finding.better, "unversioned": finding.unversioned}));
        bases.push(b);
        pr_rows.push(pr_row);
        findings.push(finding);
    }
    let ran: BTreeSet<String> = list.iter().map(|c| rel(c)).collect();
    let (accepted, unknown) = this_run(accepted, &ran, |c| cases_dir.join(c).join("recipe.json").is_file());
    let what = if o.ladder { "the ladder".to_string() } else { o.area.clone().unwrap_or_else(|| "every area".into()) };
    // A comparison with an older main run only shows what it finds (`older`), as a difference may
    // be main's own; once each difference was checked on main's build of the base, it is this
    // change's, and fails as any other (#28168: #27880 passed in report-only mode with three
    // fillet cases 7 to 18 times slower, and main got them).
    let mode = gate_mode(std::env::var("KERNEL_PERF_GATE").ok(), recheck);
    let blocking = blocks(mode.as_deref());
    // Compared with an older main run and not checked on main's build, in the warning-only rollout:
    // the rollout keeps it from blocking, and the older run is why a difference may be main's own.
    // CI says the comparison is with an older run (`KERNEL_PERF_BASE=older`) whatever the mode.
    let older_unchecked = recorded && !recheck && std::env::var("KERNEL_PERF_BASE").is_ok_and(|b| b == "older");
    let worded = worded_mode(mode.as_deref(), older_unchecked);
    // Rechecked, every failure was measured on main's build of the base, alternating, not against
    // the recorded results; the explanation says so.
    let (mut md, mut pass) = verdict_with(&what, &findings, &accepted, list.len(), recorded && !recheck, blocking);
    // Under the note on the checks, as it is about the cases that had none.
    if unscreened > 0 {
        md = format!("{}\n\n{md}", unscreened_note(unscreened));
    }
    if checked_any {
        let note = if unchecked_any { format!("{RECHECK_NOTE} {RECHECK_PARTIAL}") } else { RECHECK_NOTE.to_string() };
        md = format!("{note}\n\n{md}");
    }
    md += &for_maintainers(&findings, list, &pr_rows, &bases, &rel);
    for c in unknown {
        pass = false;
        let fail = if blocking { "**FAIL**" } else { "Shown, not failed" };
        let _ = writeln!(md, "\n{fail}: {ACCEPTED} accepts `{c}`, which is not a case under tests/kernel-cases/.");
    }
    crate::kernel_cases::save_json(&o.out, "perf.json", &runs)?;
    // On GitHub, each failure is an annotation too: it shows on the pull request's checks, by
    // name, without opening the log.
    if std::env::var_os("GITHUB_ACTIONS").is_some() {
        for line in annotations_as(&findings, &accepted, worded) {
            println!("{line}");
        }
    }
    // The summary gets the report as the mode leaves it, with its note on whether it blocks.
    let verdict = enforce(md, pass, mode.as_deref()).map(|md| {
        if worded != mode.as_deref() && !pass {
            format!(
                "{OLDER_NOTE}

{md}"
            )
        } else {
            md
        }
    });
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write as _;
        if let Ok(mut file) = std::fs::OpenOptions::new().append(true).create(true).open(summary) {
            let (Ok(md) | Err(md)) = &verdict;
            let _ = writeln!(file, "{md}");
        }
    }
    verdict
}

/// The report's section for the maintainers on results the gate has no rule for
/// ([`unrecognised`]): each case, what each side gave, both raw results, the command that runs it,
/// and what to do. Empty when there are none.
fn for_maintainers(findings: &[Finding], list: &[PathBuf], results: &[Value], base: &[Value], rel: &dyn Fn(&Path) -> String) -> String {
    let mut md = String::new();
    for ((f, case), (pr, b)) in findings.iter().zip(list).zip(results.iter().zip(base)) {
        let Some(m) = &f.unrecognised else { continue };
        if md.is_empty() {
            md += "\n**For maintainers: a result the gate does not know.** The gate grades each case by the status its run ends \
                   with. The cases below ended with one it has no rule for, so they were not compared on speed or output, \
                   and that comparison does not fail this pull request. Whether each case passed is graded as for any case: \
                   one that did not pass and is not on its area's `KNOWN_FAILING` list fails the rig, and the rig's own \
                   message says so. **What to do (maintainers):** decide how the gate should treat that status, add it to \
                   `KNOWN_STATUSES` in `xtask/src/kernel_perf.rs` with its rule in `compare()` and a test, \
                   or fix whatever produced it (the CLI's `kernel-cases` in `apps/solidcraft-cli/src/kernel_cases.rs`, or the \
                   runner in `xtask/src/kernel_cases.rs`).\n";
        }
        let raw = |r: &Value| {
            let text = serde_json::to_string(r).unwrap_or_default();
            if text.chars().count() > 1500 { format!("{}…", text.chars().take(1500).collect::<String>()) } else { text }
        };
        let _ = write!(
            md,
            "\n- `{}`: {m}. To run it: `{}`.\n  - this change: `{}`\n  - main: `{}`\n",
            rel(case),
            reproduce(&rel(case)).lines().next().unwrap_or_default(),
            raw(pr),
            raw(b)
        );
    }
    md
}

/// The note that opens a report whose differences from main's older recorded run were each checked
/// on main's build of the base.
const RECHECK_NOTE: &str = "_Main's last recorded run is of an older main commit, and main has changed kernel code since, so CI also \
     built main at the commit this change is merged onto. Every case that differs from the recorded run was run again on that \
     build and on this change's, alternating, and is graded on those runs: what it shows is this change's own. Every other \
     case that ran to its end ran once on main's build too, since main may have got faster or changed its output since its \
     recorded run; one that looked slower or worse there was checked the same way._";

/// Added to [`RECHECK_NOTE`] when main's build could not run some differing case to its end.
/// The report's note on the cases that got no picking run on main's build of the base.
fn unscreened_note(cases: usize) -> String {
    format!(
        "_{cases} case(s) did not run to their end on main's build of the base within the job's time, so for them only main's older recorded run was compared: a slowdown that main's later speed-ups hide is not ruled out there. They fail nothing; `cargo xtask perf --area <area>` compares a case with main on your machine._"
    )
}

const RECHECK_PARTIAL: &str = "_Main's build did not run every such case to its end: those are marked \"not checked\", shown and not graded, as a difference there may be main's own._";

/// A case that differs from main's recorded run of an older commit, run again on main's build of the
/// base (`base_one`) and on this build (`pr_one`), alternating, and compared on those runs, so that
/// what main changed since its recorded run is on both sides. This build's earlier runs are left
/// out and `pr_runs` becomes the new ones: they ran before the base build's, and a machine that
/// was busy then and quiet after would make a difference of its own. Both sides are graded on these
/// runs alone: the result compared is this build's first fresh one, not its earlier run.
///
/// `None` (the case is "not checked") when a side did not reach grading: main's build or this
/// build did not run the case to its end ([`graded`]: a command that stopped it, a crash, a hang),
/// or the job's time ([`time_left`]) did not leave room for a run. A status the gate has no rule
/// for on main's build comes back as such ([`unrecognised`]), for the maintainers' report.
fn on_base_build(
    base_one: &Options,
    pr_one: &Options,
    case: &Path,
    name: &str,
    pr: &Value,
    pr_runs: &mut Vec<f64>,
) -> Option<(Finding, Value, Vec<f64>, Value)> {
    println!("speed and quality: checking {name} on main's build of the base");
    let room = allowance(pr);
    let once = |o: &Options| bounded(o, room).map(|o| crate::kernel_cases::run_case_once(&o, case));
    let first = once(base_one)?;
    if let Some(m) = unrecognised(pr, &first) {
        return Some((Finding { case: name.to_string(), unrecognised: Some(m), ..Finding::default() }, first, Vec::new(), pr.clone()));
    }
    if !graded(&first) {
        return None;
    }
    let fresh = once(pr_one)?;
    // An unknown result on this build's fresh run goes to the maintainers too.
    if let Some(m) = unrecognised(&fresh, &first) {
        return Some((Finding { case: name.to_string(), unrecognised: Some(m), ..Finding::default() }, first, Vec::new(), fresh));
    }
    if !graded(&fresh) {
        return None;
    }
    let mut base_runs: Vec<f64> = f(&first, "seconds").into_iter().collect();
    let mut here: Vec<f64> = f(&fresh, "seconds").into_iter().collect();
    for _ in 0..CONFIRM_RUNS {
        // A run whose result the gate has no rule for goes to the maintainers with its row, not
        // dropped as a missing time.
        let there = once(base_one);
        if let Some((m, row)) = there.as_ref().and_then(|r| unrecognised(&Value::Null, r).map(|m| (m, r.clone()))) {
            return Some((Finding { case: name.to_string(), unrecognised: Some(m), ..Finding::default() }, row, Vec::new(), fresh));
        }
        let again = once(pr_one);
        if let Some((m, row)) = again.as_ref().and_then(|r| unrecognised(r, &Value::Null).map(|m| (m, r.clone()))) {
            return Some((Finding { case: name.to_string(), unrecognised: Some(m), ..Finding::default() }, first, Vec::new(), row));
        }
        base_runs.extend(there.and_then(|r| confirming_time(&r, &first)));
        here.extend(again.and_then(|r| confirming_time(&r, &fresh)));
    }
    *pr_runs = here;
    let mut finding = compare(name, &fresh, &first, pr_runs, &base_runs);
    // Without every run on both sides, a slowdown it shows still counts, but its absence is no
    // proof: an acceptance of the case is then neither needed nor unneeded.
    let complete = base_runs.len() == CONFIRM_RUNS + 1 && pr_runs.len() == CONFIRM_RUNS + 1;
    if !complete {
        work_unconfirmed(&mut finding);
    }
    if !complete && finding.fails.is_empty() {
        finding.unchecked = true;
        finding.warns.push(format!(
            "not every run on main's build of the base or on this build finished ({} and {} of {}), so this case is not fully checked",
            base_runs.len(),
            pr_runs.len(),
            CONFIRM_RUNS + 1
        ));
    }
    let note = |m: &mut String| m.push_str(", checked on main's build of the base");
    finding.fails.iter_mut().for_each(note);
    finding.warns.iter_mut().for_each(note);
    Some((finding, first, base_runs, fresh))
}

/// More kernel calls fail with a case that is also slower ([`compare`]); without the confirming runs
/// on both builds that slowdown is one run's, so the calls are a warning, with their counts, and the
/// case is not fully checked. Its other failures (the output) do not depend on time and still fail.
fn work_unconfirmed(finding: &mut Finding) {
    let (work, rest): (Vec<String>, Vec<String>) = std::mem::take(&mut finding.fails).into_iter().partition(|m| m.starts_with("more kernel calls"));
    finding.fails = rest;
    if !work.is_empty() {
        finding.unchecked = true;
    }
    finding.warns.extend(work.into_iter().map(|m| format!("{m}, not confirmed: its slowdown is one run's, without every confirming run")));
}

/// A case that looked slower on its first run, whose confirming runs the job's time did not leave
/// room for: an unconfirmed slowdown fails nothing, so the row says it was not confirmed, and an
/// acceptance of the case is not called unneeded on it.
fn unconfirmed(finding: &mut Finding, case: &str) {
    finding.unchecked = true;
    let area = case.split('/').next().unwrap_or(case);
    finding.warns.push(format!(
        "looked slower on its first run, not confirmed: the job's time ran out before its confirming runs; nothing is required, and `cargo xtask perf --area {area}` compares it with main on your machine"
    ));
}

/// A difference from main's older recorded run that main's build of the base could not check (the
/// case did not run to its end there): it may be main's own, so it is shown and fails nothing.
fn unchecked(finding: &mut Finding, case: &str) {
    finding.unchecked = true;
    let area = case.split('/').next().unwrap_or(case);
    let why = format!(
        ", not checked: the case did not run to its end on main's build of the base and on this build within the job's time, so this may be main's own; nothing is required, and `cargo xtask perf --area {area}` compares it with main on your machine"
    );
    // Picked with nothing to show (a new acceptance names it, or its one run on main's build
    // looked slower): the row still says it was not checked.
    if finding.warns.is_empty() && finding.fails.is_empty() && finding.better.is_empty() && finding.unversioned.is_none() {
        finding.warns.push(format!("picked for a check on main's build of the base{why}"));
        return;
    }
    // A warning (slower but under the limit, more kernel calls) was not checked either: say so.
    for w in finding.warns.iter_mut() {
        w.push_str(&why);
    }
    // An improvement on the recorded run is not checked either: it is shown as such, not counted.
    let moved: Vec<String> =
        finding.unversioned.take().into_iter().chain(finding.fails.drain(..)).chain(finding.better.drain(..)).map(|m| format!("{m}{why}")).collect();
    finding.warns.extend(moved);
}

/// The mode whose words a report and its annotations take: `mode`, except that in the warning-only
/// rollout (`warn`) a comparison with an older main run that main's build did not check
/// (`older_unchecked`) is worded as `older`, since that is why a difference may be main's own. Both
/// are non-blocking, so the verdict is the same.
pub(crate) fn worded_mode(mode: Option<&str>, older_unchecked: bool) -> Option<&str> {
    if older_unchecked && mode == Some("warn") { Some("older") } else { mode }
}

/// The gate's mode for a run: `KERNEL_PERF_GATE` as CI sets it, except that `older` (compared with an
/// older main run, so shown only) no longer applies once each difference was checked on main's
/// build of the base (`rechecked`): what is left is this change's, and fails as usual. `warn`, the
/// rollout, stays.
pub(crate) fn gate_mode(env: Option<String>, rechecked: bool) -> Option<String> {
    env.filter(|m| !(rechecked && m == "older"))
}

/// Whether the gate's mode (`KERNEL_PERF_GATE`) lets a failing verdict fail the check: not in
/// `warn` (the rollout) or `older` (compared with an older main run), as [`enforce`] decides.
pub(crate) fn blocks(mode: Option<&str>) -> bool {
    !matches!(mode, Some("warn" | "older"))
}

/// The note that opens a report the check does not fail, in `mode`, saying why it does not.
const WARN_NOTE: &str = "_Shown, not failed: the gate is in its warning-only rollout (KERNEL_PERF_GATE=warn). \
     What it finds below would fail the check, and does not yet._";
const OLDER_NOTE: &str = "_Shown, not failed: main's last recorded run is of an older main commit, and main has changed kernel code since \
     (its newer runs were cancelled by later pushes or are still running), so a difference may come from main, not from \
     this change. Nothing to do unless your change touches the cases below. A new CI run, or a re-run of all jobs, \
     compares with main's newer run once it has finished; re-running only the failed jobs reuses this comparison._";

/// The gate's verdict as the mode says: `warn` (the repository variable KERNEL_PERF_GATE, for a
/// rollout that reports before it blocks) passes a failing verdict, saying so; so does `older` (CI
/// compared with an older main run, from before kernel changes on main); anything else fails it.
pub(crate) fn enforce(md: String, pass: bool, mode: Option<&str>) -> Result<String, String> {
    match (pass, mode) {
        (true, _) => Ok(md),
        // The note comes first: it decides how the rest reads.
        (false, Some("warn")) => Ok(format!("{WARN_NOTE}\n\n{md}")),
        (false, Some("older")) => Ok(format!("{OLDER_NOTE}\n\n{md}")),
        (false, _) => Err(md),
    }
}

/// `cargo xtask perf`: the gate before pushing, as CI runs it. Picks the rig areas this change
/// reaches (the same plan as CI, from the files changed since the base, uncommitted ones too),
/// builds this tree's CLI and the base's (in `target/perf-base`, a worktree kept for the next run
/// so its build is incremental), and runs those areas and the ladder on both.
///
/// `--base REF` (default `upstream/main`, else `origin/main`): the base, from its merge-base with
/// HEAD. `--cli BIN` / `--base-cli BIN`: builds already made, instead of building. `--area AREA`
/// (repeatable), `--ladder` or `--all`: these instead of the plan's. `--jobs N`: cases at a time
/// in the areas (the ladder runs one at a time). Output in `target/perf/<area>/`.
pub fn run_local(rest: &[&str]) -> Result<(), String> {
    let arg = |name: &str| rest.iter().position(|a| *a == name).and_then(|i| rest.get(i + 1)).map(|s| s.to_string());
    let base_ref = match arg("--base") {
        Some(r) => r,
        None => ["upstream/main", "origin/main"]
            .into_iter()
            .find(|r| git(&["rev-parse", "--verify", "-q", r]).is_ok())
            .ok_or("no upstream/main or origin/main: give --base REF")?
            .to_string(),
    };
    let merge_base = git(&["merge-base", "HEAD", &base_ref])?;
    let merge_base = merge_base.trim();
    let mut areas: Vec<String> =
        rest.iter().enumerate().filter(|(_, a)| **a == "--area").filter_map(|(i, _)| rest.get(i + 1).map(|a| a.to_string())).collect();
    if rest.contains(&"--ladder") {
        areas.push("ladder".into());
    }
    if areas.is_empty() {
        areas = plan(merge_base, rest.contains(&"--all"))?;
    }
    if areas.is_empty() {
        println!("perf: nothing this change touches since {base_ref} ({}) runs a kernel case: nothing to compare", short(merge_base));
        return Ok(());
    }
    println!("perf: comparing with {base_ref} at {}: {}", short(merge_base), areas.join(", "));
    let cli = match arg("--cli") {
        Some(c) => c,
        None => build(&root(), None)?,
    };
    let perf_base = root().join("target/perf-base");
    let base_cli = match arg("--base-cli") {
        Some(c) => c,
        None => {
            let src = base_tree(&perf_base, merge_base)?;
            build(&src, Some(&perf_base.join("target")))?
        }
    };
    // The base's list of accepted slowdowns: its lines are history, not this change's.
    let accepted_base = perf_base.join("SLOWDOWNS_ACCEPTED.base");
    std::fs::create_dir_all(&perf_base).map_err(|e| format!("{}: {e}", perf_base.display()))?;
    let text = git(&["show", &format!("{merge_base}:{ACCEPTED}")]).unwrap_or_default();
    std::fs::write(&accepted_base, text).map_err(|e| format!("{}: {e}", accepted_base.display()))?;
    let accepted_base = accepted_base.to_string_lossy().to_string();
    let mut failed = Vec::new();
    for area in &areas {
        let out = root().join("target/perf").join(area).to_string_lossy().to_string();
        let mut args: Vec<&str> = vec!["--cli", &cli, "--base-cli", &base_cli, "--accepted-base", &accepted_base, "--out", &out];
        let jobs = arg("--jobs");
        if let Some(j) = &jobs {
            args.extend(["--jobs", j]);
        }
        let run = if area == "ladder" {
            args.insert(0, "--ladder");
            crate::kernel_ladder::run(&args)
        } else {
            args.extend(["--area", area]);
            crate::kernel_cases::run(&args)
        };
        if let Err(e) = run {
            eprintln!("{e}");
            failed.push(area.clone());
        }
    }
    if failed.is_empty() {
        println!("perf: no case dramatically slower or worse than {base_ref} in {}", areas.join(", "));
        Ok(())
    } else {
        Err(format!("perf: dramatically slower or worse than {base_ref} in {} (details above; results in target/perf/)", failed.join(", ")))
    }
}

fn short(sha: &str) -> &str {
    sha.get(..10).unwrap_or(sha)
}

/// `git args` in the repository: its output, or an error with its message.
fn git(args: &[&str]) -> Result<String, String> {
    let out = std::process::Command::new("git").current_dir(root()).args(args).output().map_err(|e| format!("git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim()))
    }
}

/// The rig areas the files changed since `merge_base` reach (committed or not), as CI's plan
/// picks them (`scripts/ci/kernel_rig_plan.py`), or every area with `all`.
fn plan(merge_base: &str, all: bool) -> Result<Vec<String>, String> {
    let script = root().join("scripts/ci/kernel_rig_plan.py");
    let mut args = vec!["-I".to_string(), script.to_string_lossy().to_string()];
    let mut paths = String::new();
    if all {
        args.push("--all".into());
    } else {
        paths = git(&["diff", "--no-renames", "--name-only", "-z", merge_base])?;
        paths += &git(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        args.extend(["--paths".into(), "-".into()]);
    }
    let python = ["python3", "python"]
        .into_iter()
        .find(|p| std::process::Command::new(p).arg("--version").output().is_ok_and(|o| o.status.success()))
        .ok_or("perf: needs Python 3 (python3 or python) for the rig's plan")?;
    let mut child = std::process::Command::new(python)
        .current_dir(root())
        .args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("{python}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write as _;
        stdin.write_all(paths.as_bytes()).map_err(|e| format!("the rig's plan: {e}"))?;
    }
    let out = child.wait_with_output().map_err(|e| format!("the rig's plan: {e}"))?;
    if !out.status.success() {
        return Err(format!("the rig's plan failed ({})", out.status));
    }
    shards(&String::from_utf8_lossy(&out.stdout))
}

/// The areas from the plan's `shards=[...]` line.
fn shards(output: &str) -> Result<Vec<String>, String> {
    let line = output.lines().find_map(|l| l.strip_prefix("shards=")).ok_or("the rig's plan printed no shards= line")?;
    serde_json::from_str(line).map_err(|e| format!("the rig's plan: shards: {e}"))
}

/// The base's source, checked out at `rev` in `perf_base/src`: a worktree of this repository,
/// kept between runs so that only what changed is rebuilt. Made again when it was removed (by
/// `git clean`, say).
fn base_tree(perf_base: &Path, rev: &str) -> Result<PathBuf, String> {
    let src = perf_base.join("src");
    let src_s = src.to_string_lossy().to_string();
    if !src.join(".git").exists() {
        // A worktree whose folder is gone is pruned first, so its path can be used again.
        git(&["worktree", "prune"])?;
        std::fs::create_dir_all(perf_base).map_err(|e| format!("{}: {e}", perf_base.display()))?;
        git(&["worktree", "add", "--detach", &src_s, rev])?;
    } else {
        let out = std::process::Command::new("git")
            .current_dir(&src)
            .args(["checkout", "-q", "--detach", rev])
            .output()
            .map_err(|e| format!("git: {e}"))?;
        if !out.status.success() {
            return Err(format!("{src_s}: git checkout {rev}: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
    }
    Ok(src)
}

/// The CLI a build just made in `release` (a `target/release` folder). Cargo links the binary it
/// built in `deps/` to `solidcraft-cli` beside it, and on Windows that link fails without an error
/// while a process runs the old one (an MCP server, an app): `solidcraft-cli.exe` is then the old
/// build. The newer of the two is the one just built, so the gate never compares a stale CLI.
fn fresh_exe(release: &Path) -> String {
    let suffix = std::env::consts::EXE_SUFFIX;
    let linked = release.join(format!("solidcraft-cli{suffix}"));
    let built = release.join("deps").join(format!("solidcraft_cli{suffix}"));
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let pick = match (modified(&linked), modified(&built)) {
        (Some(l), Some(b)) if b > l => {
            eprintln!("perf: {} is older than the build (a running process holds it?): using {}", linked.display(), built.display());
            built
        }
        (None, Some(_)) => built,
        _ => linked,
    };
    pick.to_string_lossy().to_string()
}

/// `cargo build --release -p solidcraft-cli` in `dir`, into `target` when given, and the CLI it
/// made. The path is the one Cargo reports for the build, so a target directory set elsewhere
/// (`CARGO_TARGET_DIR`, a Cargo config) is followed and an old binary in `target/release` is never
/// compared instead; [`fresh_exe`] then picks the build itself over a link a process holds.
fn build(dir: &Path, target: Option<&Path>) -> Result<String, String> {
    println!("perf: building solidcraft-cli (release) in {}", dir.display());
    let mut c = crate::cargo();
    c.current_dir(dir).args(["build", "--release", "--locked", "-p", "solidcraft-cli", "--message-format=json-render-diagnostics"]);
    if let Some(t) = target {
        c.env("CARGO_TARGET_DIR", t);
    }
    // Cargo's messages are read from stdout; its progress and errors still show on stderr.
    let out = c.stderr(std::process::Stdio::inherit()).output().map_err(|e| format!("cargo: {e}"))?;
    if !out.status.success() {
        return Err(format!("perf: building solidcraft-cli in {} failed ({})", dir.display(), out.status));
    }
    let exe = built_exe(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| format!("perf: cargo built solidcraft-cli in {} but named no executable", dir.display()))?;
    let release = Path::new(&exe).parent().ok_or_else(|| format!("perf: {exe} has no folder"))?;
    Ok(fresh_exe(release))
}

/// The `solidcraft-cli` executable a build made, from Cargo's JSON messages (`compiler-artifact`).
fn built_exe(messages: &str) -> Option<String> {
    messages
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == "solidcraft-cli")
        .filter_map(|m| m["executable"].as_str().map(str::to_string))
        .next_back()
}

/// The commands that show a failing case on the author's machine: the gate on its area (or the
/// ladder), then the case alone with the profiler, on this build and on main's.
pub(crate) fn reproduce(case: &str) -> String {
    let scope = perf_scope(case);
    format!(
        "cargo xtask perf {scope}      # the gate, as CI ran it\n\
         SOLIDCRAFT_PROFILE=1 target/release/solidcraft-cli kernel-cases tests/kernel-cases/{case}      # where its time goes (and target/perf-base/target/release/ for main's)"
    )
}

/// The `cargo xtask perf` scope that runs `case` as CI ran it: its area, or the ladder.
fn perf_scope(case: &str) -> String {
    match case.split('/').next() {
        Some("ladder") | None => "--ladder".to_string(),
        Some(area) => format!("--area {area}"),
    }
}

/// One GitHub error annotation per failing case not accepted: `::error title=…::message`. The
/// message is one line, as the workflow command needs; `%`, CR and LF are escaped as GitHub reads them.
#[cfg(test)]
pub(crate) fn annotations(findings: &[Finding], accepted: &BTreeMap<String, String>) -> Vec<String> {
    annotations_as(findings, accepted, None)
}

/// [`annotations`] in the gate's `mode`: when the check does not block ([`blocks`]), each is a
/// warning titled "(not blocking)" and says first why it does not block, so that nobody reads a
/// finding the check passes as a failure of their change.
pub(crate) fn annotations_as(findings: &[Finding], accepted: &BTreeMap<String, String>, mode: Option<&str>) -> Vec<String> {
    let (level, gate, help) = match mode {
        Some("older") => (
            "warning",
            "Speed and quality gate (not blocking)",
            "Not blocking: CI compared with an older main run, and main has changed kernel code since, so this difference may \
             come from main, not from your change. Nothing to do unless your change touches this case; the job summary says more.",
        ),
        Some("warn") => (
            "warning",
            "Speed and quality gate (not blocking)",
            "Not blocking yet (the gate's warning-only rollout): this change makes the case dramatically slower or worse than on \
             main (confirmed by repeated runs). The job summary says what it means and what to do.",
        ),
        _ => (
            "error",
            "Speed and quality gate",
            "This change makes the case dramatically slower or worse than on main (confirmed by repeated runs). \
             The job summary says what it means and what to do: fix it, or ask a maintainer to accept it.",
        ),
    };
    debug_assert_eq!(level == "error", blocks(mode));
    let escape = |s: &str| s.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A");
    let numbers = findings.iter().filter_map(|f| {
        let m = f.unversioned.as_ref()?;
        let (title, why) = match mode {
            _ if level == "error" => ("Result number", ""),
            Some("older") => (
                "Result number (not blocking)",
                "Not blocking: CI compared with an older main run, and main may have changed that result itself since, so it may not \
                 come from your change. Nothing to do unless your change touches this case; the job summary says more.",
            ),
            _ => ("Result number (not blocking)", "Not blocking yet (the gate's warning-only rollout); the job summary says what to do."),
        };
        let title = escape(&format!("{title}: {}", f.case)).replace(':', "%3A").replace(',', "%2C");
        let local = format!(" Before you push again, check it on your machine: `cargo xtask perf {}`.", perf_scope(&f.case));
        let message = if why.is_empty() { format!("{m}.{local}") } else { format!("{why} Finding: {m}.{local}") };
        Some(format!("::{level} title={title}::{}", escape(&message)))
    });
    findings
        .iter()
        .filter(|f| !f.fails.is_empty() && !covered(f, accepted))
        .map(|f| {
            // A property (the title) also escapes the colon and the comma that end it.
            let title = escape(&format!("{gate}: {}", f.case)).replace(':', "%3A").replace(',', "%2C");
            // A finding that does not block says why first, so nobody reads it as their failure.
            // Each says how to check the case on the developer's own machine before the next push.
            let local = format!(
                " Before you push again, check it on your machine: `cargo xtask perf {}` builds your branch and its merge-base \
                 with upstream/main, then compares them.",
                perf_scope(&f.case)
            );
            let message = if level == "error" {
                format!("{}. {help}{local}", f.fails.join("; "))
            } else {
                format!("{help} Finding: {}.{local}", f.fails.join("; "))
            };
            format!("::{level} title={title}::{}", escape(&message))
        })
        .chain(numbers)
        .chain(findings.iter().filter_map(|f| {
            // Never blocking: a status with no rule is the maintainers' to give one.
            let m = f.unrecognised.as_ref()?;
            let title = escape(&format!("Speed and quality gate: unknown result (for maintainers): {}", f.case)).replace(':', "%3A").replace(',', "%2C");
            Some(format!("::warning title={title}::{}", escape(&format!("Not blocking on speed or output. {m}. Whether the case passed is graded as for any case (its area's KNOWN_FAILING). The job summary has both raw results and what to do."))))
        }))
        .collect()
}

/// The accepted list at `path` (empty when there is none).
fn read_accepted(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn case(seconds: f64, calls: u64, triangles: u64, faces: u64) -> Value {
        json!({"status": "pass", "seconds": seconds, "work": {"calls": {"solidcore": calls}, "spans": {"solidcore smlib_boolean": calls}},
               "mesh": {"triangles": triangles, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}, "measured": {"faces": faces}})
    }

    fn cmp(pr: &Value, base: &Value) -> Finding {
        // As the gate reads them, once confirmed: the first run and every confirming run took the
        // same time. A result without a time has no run to compare.
        let runs = |r: &Value| f(r, "seconds").map(|s| vec![s; CONFIRM_RUNS + 1]).unwrap_or_default();
        compare("a/x", pr, base, &runs(pr), &runs(base))
    }

    /// A stand-in for `solidcraft-cli kernel-cases --json`: prints one result whose time is the
    /// next number of `times` (the last one repeats) and whose other fields are `rest` (a JSON
    /// object), counting its runs in a file beside it.
    #[cfg(unix)]
    fn fake_cli(dir: &Path, name: &str, times: &[f64], rest: &Value) -> String {
        use std::os::unix::fs::PermissionsExt as _;
        let list = times.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(" ");
        let path = dir.join(name);
        let mut result = json!({"status": "pass", "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}});
        for (k, v) in rest.as_object().into_iter().flatten() {
            result[k] = v.clone();
        }
        // The result with its time left as SECONDS, quoted for sh's single quotes.
        result["seconds"] = json!("SECONDS");
        let text = format!("[{result}]").replace("\"SECONDS\"", "'\"$t\"'");
        let script = r#"#!/bin/sh
n=$(cat "$0.runs" 2>/dev/null || echo 0); echo $((n + 1)) > "$0.runs"
set -- LIST; i=0; t=$1; for x in "$@"; do [ $i -le $n ] && t=$x; i=$((i + 1)); done
echo 'RESULT'
"#
        .replace("LIST", &list)
        .replace("RESULT", &text);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().to_string()
    }

    /// A fake CLI whose n-th run prints `rows[n]` (the last one from then on), each a case's whole
    /// result, for a case whose status or output changes between runs. Its runs are counted in
    /// `<path>.runs`, as [`fake_cli`]'s.
    #[cfg(unix)]
    fn fake_cli_seq(dir: &Path, name: &str, rows: &[Value]) -> String {
        use std::os::unix::fs::PermissionsExt as _;
        let path = dir.join(name);
        let mut script = String::from("#!/bin/sh\nn=$(cat \"$0.runs\" 2>/dev/null || echo 0); echo $((n + 1)) > \"$0.runs\"\ncase $n in\n");
        for (i, row) in rows.iter().enumerate() {
            let pattern = if i + 1 == rows.len() { "*".to_string() } else { i.to_string() };
            let _ = writeln!(script, "{pattern}) echo '{}';;", json!([row]).to_string().replace('\'', r"'\''"));
        }
        script.push_str("esac\n");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().to_string()
    }

    /// The whole gate on two builds: a case three times slower on every run fails after its
    /// confirming runs; one whose first run only was slow passes. Each build ran the case once,
    /// then CONFIRM_RUNS more times.
    #[cfg(unix)]
    #[test]
    fn the_gate_confirms_a_slowdown_on_both_builds_before_failing() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-gate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("case")).unwrap();
        let list = vec![dir.join("case")];
        let run = |pr: &[f64], base: &[f64], tag: &str| {
            let (pr, base) = (fake_cli(&dir, &format!("pr-{tag}"), pr, &json!({})), fake_cli(&dir, &format!("base-{tag}"), base, &json!({})));
            let o =
                crate::kernel_cases::options(&["--cli", &pr, "--base-cli", &base, "--accepted-base", "/nonexistent", "--jobs", "1"], "x").unwrap();
            let o = o.with_cli(&pr, dir.join(format!("out-{tag}")));
            let results = crate::kernel_cases::run_all(&o, &list);
            let verdict = gate(&o, &list, &results);
            let runs = |cli: &str| std::fs::read_to_string(format!("{cli}.runs")).unwrap_or_default().trim().to_string();
            (verdict, runs(&pr), runs(&base))
        };
        let (slow, pr_runs, base_runs) = run(&[3.0], &[1.0], "slow");
        let slow = slow.unwrap_err();
        assert!(slow.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs each"), "{slow}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("4", "4"));
        let (noise, ..) = run(&[3.0, 1.1, 1.0, 1.2], &[1.0], "noise");
        assert!(noise.is_ok(), "{noise:?}");
        // Close on the first run: no confirming runs at all.
        let (same, pr_runs, _) = run(&[1.1], &[1.0], "same");
        assert!(same.is_ok() && pr_runs == "1", "{same:?} {pr_runs}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The gate against main's recorded run (CI, no base build): a case slower on every run of this
    /// build fails after its confirming runs, which run this build only; a first run that was slow
    /// by chance passes; a case main never recorded is not compared; and the author reads that
    /// main's side is its own recorded run.
    #[cfg(unix)]
    #[test]
    fn the_gate_against_mains_recorded_run_builds_nothing_and_confirms_on_this_build() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-recorded-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        std::fs::create_dir_all(dir.join("area/new-case")).unwrap();
        let list = vec![dir.join("area/case")];
        let recorded = dir.join("main-results.json");
        std::fs::write(
            &recorded,
            json!([{"area": "area", "case": "case", "status": "pass", "seconds": 1.0,
                    "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}}])
            .to_string(),
        )
        .unwrap();
        let run = |pr: &[f64], tag: &str, list: &[PathBuf]| {
            let pr = fake_cli(&dir, &format!("pr-{tag}"), pr, &json!({}));
            let args = ["--cli", pr.as_str(), "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
            let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join(format!("out-{tag}")));
            let results = crate::kernel_cases::run_all(&o, list);
            let verdict = gate(&o, list, &results);
            (verdict, std::fs::read_to_string(format!("{pr}.runs")).unwrap_or_default().trim().to_string())
        };
        let (slow, runs) = run(&[3.0], "slow", &list);
        let slow = slow.unwrap_err();
        assert!(slow.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs here against main's recorded run"), "{slow}");
        assert!(slow.contains("compares with what main recorded for the same case"), "{slow}");
        assert_eq!(runs, "4", "the first run and 3 confirming runs, on this build only");
        let (noise, runs) = run(&[3.0, 1.1, 1.0, 1.2], "noise", &list);
        assert!(noise.is_ok() && runs == "4", "{noise:?} {runs}");
        // A case main has no record of (new in this change): nothing to compare, nothing fails.
        let (new, runs) = run(&[30.0], "new", &[dir.join("area/new-case")]);
        assert!(new.is_ok() && runs == "1", "{new:?} {runs}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The gate against main's recorded run of an older commit, with main's build of the base beside
    /// it (#28168: #27880 passed in report-only mode with three fillet cases 7 to 18 times slower,
    /// and main got them). A case that differs from the recorded run is run again on both builds,
    /// alternating, and graded on those runs: slower than the base too, it fails, and says it was
    /// checked there; as slow on the base (main's own slowdown since its recorded run), it passes. A
    /// case that matches the recorded run runs once on the base build, as every case that ran to its
    /// end does, and nothing more when it is no slower or worse there.
    #[cfg(unix)]
    #[test]
    fn an_older_recorded_run_has_each_difference_checked_on_the_base_build() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-recheck-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        // main's recorded run of an older commit, at `seconds`
        let recorded_at = |seconds: f64, tag: &str| {
            let recorded = dir.join(format!("main-results-{tag}.json"));
            std::fs::write(
                &recorded,
                json!([{"area": "area", "case": "case", "status": "pass", "seconds": seconds,
                        "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}}])
                .to_string(),
            )
            .unwrap();
            recorded
        };
        let run_on = |recorded_seconds: f64, pr: &[f64], base: &[f64], base_result: &Value, tag: &str| {
            let recorded = recorded_at(recorded_seconds, tag);
            let (pr, base) = (fake_cli(&dir, &format!("pr-{tag}"), pr, &json!({})), fake_cli(&dir, &format!("base-{tag}"), base, base_result));
            let args = [
                "--cli",
                pr.as_str(),
                "--base-cli",
                base.as_str(),
                "--base-results",
                recorded.to_str().unwrap(),
                "--accepted-base",
                "/nonexistent",
                "--jobs",
                "1",
            ];
            let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join(format!("out-{tag}")));
            let results = crate::kernel_cases::run_all(&o, &list);
            let verdict = gate(&o, &list, &results);
            let runs = |cli: &str| std::fs::read_to_string(format!("{cli}.runs")).unwrap_or_default().trim().to_string();
            (verdict, runs(&pr), runs(&base))
        };
        let run_against = |recorded_seconds: f64, pr: &[f64], base: &[f64], tag: &str| run_on(recorded_seconds, pr, base, &json!({}), tag);
        let run = |pr: &[f64], base: &[f64], tag: &str| run_against(1.0, pr, base, tag);
        // This change's slowdown: 3 s here, 1 s on the base build as in the recorded run.
        let (slow, pr_runs, base_runs) = run(&[3.0], &[1.0], "slow");
        let slow = slow.unwrap_err();
        assert!(slow.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs each, checked on main's build of the base"), "{slow}");
        assert!(slow.starts_with(RECHECK_NOTE) && !slow.contains(RECHECK_PARTIAL), "{slow}");
        // Its explanation is of the comparison made: with main's build, not main's recorded results.
        assert!(slow.contains("builds with your branch and with main, on the same machine") && !slow.contains("what main recorded"), "{slow}");
        // 4 runs against the recorded run, then 4 more alternating with the base build's 4, after
        // its two picking runs there (a case that could fail on time has two).
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("8", "6"));
        // Main's own slowdown since its recorded run: as slow on the base build, so not this change's.
        let (mains, pr_runs, base_runs) = run(&[3.0], &[3.0], "mains");
        assert!(mains.is_ok(), "{mains:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("8", "6"));
        // Slow while the base build had not run yet, then as fast as it: the earlier runs are not
        // paired with the base build's, so no difference is made of a machine that got quieter.
        let (quieter, pr_runs, base_runs) = run(&[3.0, 3.0, 3.0, 3.0, 1.0], &[1.0], "quieter");
        assert!(quieter.is_ok(), "{quieter:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("8", "6"));
        // Faster than main's older recorded run (9 s), but slower than the base, where main got
        // faster since (1 s): checked there, it fails.
        let (faster_than_old, pr_runs, base_runs) = run_against(9.0, &[3.0], &[1.0], "better");
        let faster_than_old = faster_than_old.unwrap_err();
        assert!(
            faster_than_old.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs each, checked on main's build of the base"),
            "{faster_than_old}"
        );
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("5", "6"));
        // Faster than the recorded run, where the base build does not run the case to its end: the
        // improvement is shown as not checked, not counted as better, and with no case checked
        // the report does not say that differences were graded on the base build.
        let (unchecked_better, _, _) = run_on(9.0, &[3.0], &[1.0], &json!({"status": "crash", "error": "exit code 101"}), "unchecked-better");
        let unchecked_better = unchecked_better.unwrap();
        assert!(!unchecked_better.contains(RECHECK_NOTE), "{unchecked_better}");
        assert!(
            unchecked_better.contains("0 better") && unchecked_better.contains(", not checked: the case did not run to its end"),
            "{unchecked_better}"
        );
        // As the recorded run, and as fast on the base build: it runs there twice (a case that
        // could fail on time), looks no slower or worse, and is not checked further.
        let (same, pr_runs, base_runs) = run(&[1.0], &[1.0], "same");
        assert!(same.is_ok(), "{same:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("1", "2"));
        // Under SLOWDOWN_MIN_S here, so no slowdown can fail it, even against an instant base: its one
        // run there checks only its output, which is the same, so nothing more runs.
        let (short, pr_runs, base_runs) = run_against(0.2, &[0.2], &[0.01], "short");
        assert!(short.is_ok(), "{short:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("1", "1"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A slowdown the older recorded run hides: main made the case faster after that run (3 s
    /// recorded, 1 s on main's build of the base), and this change takes it back to 3 s. The case
    /// matches the recorded run, so only its one run on main's build finds it; the alternating runs
    /// there then grade it, and it fails. Without that run it passed in report-only mode as "no
    /// difference". A case that looks slower on that one run only (the machine) passes after its
    /// alternating runs.
    #[cfg(unix)]
    #[test]
    fn a_slowdown_an_older_recorded_run_hides_is_found_on_the_base_build() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        let recorded = dir.join("main-results.json");
        std::fs::write(
            &recorded,
            json!([{"area": "area", "case": "case", "status": "pass", "seconds": 3.0,
                    "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}}])
            .to_string(),
        )
        .unwrap();
        let run = |pr: &[f64], base: &[f64], tag: &str| {
            let (pr, base) = (fake_cli(&dir, &format!("pr-{tag}"), pr, &json!({})), fake_cli(&dir, &format!("base-{tag}"), base, &json!({})));
            let args =
                ["--cli", &pr, "--base-cli", &base, "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
            let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join(format!("out-{tag}")));
            let results = crate::kernel_cases::run_all(&o, &list);
            let runs = |cli: &str| std::fs::read_to_string(format!("{cli}.runs")).unwrap_or_default().trim().to_string();
            (gate(&o, &list, &results), runs(&pr), runs(&base))
        };
        let (hidden, pr_runs, base_runs) = run(&[3.0], &[1.0], "hidden");
        let hidden = hidden.unwrap_err();
        assert!(hidden.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs each, checked on main's build of the base"), "{hidden}");
        // One run here, two on the base build to pick it, then 4 alternating on each.
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("5", "6"));
        // Slow on main's build on its picking run only: the alternating runs show it is not slower.
        let (noise, pr_runs, base_runs) = run(&[3.0], &[1.0, 3.0], "noise");
        assert!(noise.is_ok(), "{noise:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("5", "6"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One area case under `dir`, compared with main's recorded `row` (of an older main commit)
    /// and checked on main's build `base`, as a CI shard runs the gate then; `accepted`: the lines of
    /// this change's SLOWDOWNS_ACCEPTED. The verdict, and how many times each build ran the case.
    #[cfg(unix)]
    fn older_run(dir: &Path, row: &Value, pr: &str, base: &str, accepted: &str) -> (Result<String, String>, String, String) {
        let list = vec![dir.join("area/case")];
        std::fs::create_dir_all(&list[0]).unwrap();
        let mut row = row.clone();
        row["area"] = json!("area");
        row["case"] = json!("case");
        let recorded = dir.join("main-results.json");
        std::fs::write(&recorded, json!([row]).to_string()).unwrap();
        let list_file = dir.join("accepted");
        std::fs::write(&list_file, accepted).unwrap();
        let args = ["--cli", pr, "--base-cli", base, "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
        let mut o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(pr, dir.join("out"));
        o.accepted = list_file;
        let results = crate::kernel_cases::run_all(&o, &list);
        let runs = |cli: &str| std::fs::read_to_string(format!("{cli}.runs")).unwrap_or_default().trim().to_string();
        (gate(&o, &list, &results), runs(pr), runs(base))
    }

    /// A fresh temporary folder for one test.
    #[cfg(unix)]
    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kernel-perf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// CodeRabbit's case: this build and main's recorded run take 0.875 s, and main's build of the
    /// base now takes 0.375 s, a real slowdown (2.33 times, 0.5 s more). The one picking run there
    /// was slow (0.5 s: 1.75 times, under the 2 times a slowdown fails at), so a pick at the
    /// failing threshold missed it. Picked at PICK_FACTOR, the alternating runs grade it, and it
    /// fails.
    #[cfg(unix)]
    #[test]
    fn a_slowdown_whose_picking_run_was_slow_is_still_graded() {
        let dir = scratch("noisy-pick");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[0.875], &json!({}));
        let base = fake_cli(&dir, "base", &[0.5, 0.375], &json!({}));
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 0.875, "mesh": mesh}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("slower: 0.88 s vs 0.38 s (2.3×), fastest of 4 runs each, checked on main's build of the base"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CodeRabbit's second case: as above, with the first picking run at 0.7 s (1.25 times, under
    /// PICK_FACTOR). The case could fail on time, so it has a second picking run (0.375 s), which
    /// picks it, and the alternating runs fail it. With one picking run it passed.
    #[cfg(unix)]
    #[test]
    fn a_slowdown_one_picking_run_hides_is_found_by_the_other() {
        let dir = scratch("second-pick");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[0.875], &json!({}));
        let base = fake_cli(&dir, "base", &[0.7, 0.375], &json!({}));
        let (v, pr_runs, base_runs) = older_run(&dir, &json!({"status": "pass", "seconds": 0.875, "mesh": mesh}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("slower: 0.88 s vs 0.38 s (2.3×), fastest of 4 runs each, checked on main's build of the base"), "{v}");
        // Here: the area's run and 4 graded; main's build: 2 picking runs and 4 graded.
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("5", "6"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A run under a deadline starts no case once less than MIN_START is left, in any wave of a
    /// parallel run: each is a `hang` that says so, which the gate does not grade, and the CLI never
    /// ran. Without the deadline the same run starts them.
    #[cfg(unix)]
    #[test]
    fn no_case_starts_past_the_deadline() {
        let dir = scratch("deadline");
        let list: Vec<PathBuf> = ["area/a", "area/b", "area/c"].iter().map(|c| dir.join(c)).collect();
        list.iter().for_each(|c| std::fs::create_dir_all(c).unwrap());
        let cli = fake_cli(&dir, "cli", &[0.1], &json!({}));
        let o = crate::kernel_cases::options(&["--cli", &cli, "--jobs", "2"], "x").unwrap().with_cli(&cli, dir.join("out"));
        let late = crate::kernel_cases::run_all(&o.with_deadline(std::time::Instant::now() + Duration::from_secs(2)), &list);
        assert!(late.iter().all(|r| r["status"] == "hang" && r["error"].as_str().is_some_and(|e| e.contains("not started"))), "{late:?}");
        assert!(!Path::new(&format!("{cli}.runs")).exists(), "no case may start");
        assert!(within(&o, Duration::from_secs(60), Some(Duration::from_secs(3))).is_none());
        let bounded_run = within(&o, Duration::from_secs(60), Some(Duration::from_secs(600))).unwrap();
        assert!(bounded_run.deadline().is_some(), "an extra run carries the deadline to every case");
        let on_time = crate::kernel_cases::run_all(&o, &list);
        assert!(on_time.iter().all(|r| r["status"] == "pass"), "{on_time:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case that looked slower on its first run, with no time left for its confirming runs: it
    /// fails nothing (one run is never a verdict), and its row says it was not confirmed, so the
    /// slowdown is not passed in silence. Against main's exact recorded run, though, the confirming
    /// runs decide a blocking verdict, so the job's time does not cut them: past the deadline, the
    /// slowdown still runs every confirming run and fails, as it did before the time was shared.
    #[cfg(unix)]
    #[test]
    fn against_main_exact_run_a_slowdown_is_confirmed_even_past_the_job_time() {
        let dir = scratch("no-time-to-confirm");
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        let pr = fake_cli(&dir, "pr", &[3.0], &json!({}));
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let recorded = dir.join("main-results.json");
        std::fs::write(&recorded, json!([{"area": "area", "case": "case", "status": "pass", "seconds": 1.0, "mesh": mesh}]).to_string()).unwrap();
        let args = ["--cli", pr.as_str(), "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
        let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join("out"));
        let results = crate::kernel_cases::run_all(&o, &list);
        let v = gate(&o.with_deadline(std::time::Instant::now()), &list, &results);
        let v = v.expect_err("a confirmed slowdown against main's exact run fails");
        assert!(v.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs here against main's recorded run"), "{v}");
        let runs = std::fs::read_to_string(format!("{pr}.runs")).unwrap_or_default();
        assert_eq!(runs.trim(), (CONFIRM_RUNS + 1).to_string(), "every confirming run ran");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case too short for any slowdown to fail it still fails on its output: main's recorded run
    /// and this build leave 4 open edges, and main has since closed the mesh. Its one run on main's
    /// build shows it, and the alternating runs fail it as a mesh no longer closed.
    #[cfg(unix)]
    #[test]
    fn a_short_case_whose_output_main_fixed_since_is_checked() {
        let dir = scratch("short-output");
        let open = json!({"triangles": 12, "open_edges": 4, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[0.1], &json!({"mesh": open}));
        let base = fake_cli(&dir, "base", &[0.1], &json!({}));
        let (v, pr_runs, base_runs) = older_run(&dir, &json!({"status": "pass", "seconds": 0.1, "mesh": open}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("mesh no longer closed: 4 open") && v.contains("checked on main's build of the base"), "{v}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("5", "5"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A first run here that looked slower than main's recorded run (3 s against 1 s), then
    /// confirmed at the recorded time: it no longer differs, and main's build of the base, now at
    /// 0.25 s, still shows a slowdown (4 times). The case is picked after the confirming runs, not
    /// before, so it is graded and fails.
    #[cfg(unix)]
    #[test]
    fn a_case_that_confirms_back_to_the_recorded_run_is_still_picked() {
        let dir = scratch("confirmed-back");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[3.0, 1.0], &json!({}));
        let base = fake_cli(&dir, "base", &[0.25], &json!({}));
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("slower: 1.00 s vs 0.25 s (4.0×), fastest of 4 runs each, checked on main's build of the base"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// On main's build of the base, this build's side is graded on its fresh runs too: its first
    /// run made another result than main's recorded run (a changed feature digest), and every fresh
    /// run stopped (a crash). Nothing fresh reached grading, so the case is not checked, rather than
    /// failed on the earlier run's result.
    #[cfg(unix)]
    #[test]
    fn the_check_on_the_base_build_needs_a_fresh_graded_run_here() {
        let dir = scratch("fresh-here");
        let numbers = json!({"make": 1});
        let with = |digest: &str| json!([{"name": "F1", "fingerprint": "a", "results": {"make": 1}, "digest": digest}]);
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let changed = json!({"status": "pass", "seconds": 1.0, "mesh": mesh, "features": with("new"), "result_versions": numbers});
        let pr = fake_cli_seq(&dir, "pr", &[changed, json!({"status": "crash", "error": "exit code 101"})]);
        let base = fake_cli(&dir, "base", &[1.0], &json!({"features": with("old"), "result_versions": numbers}));
        let row = json!({"status": "pass", "seconds": 1.0, "mesh": mesh, "features": with("old"), "result_versions": numbers});
        let (v, _, _) = older_run(&dir, &row, &pr, &base, "");
        let v = v.expect("nothing fresh here to grade, so nothing fails");
        assert!(v.contains("result changed without a new result number") && v.contains(", not checked: the case did not run to its end"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A status the gate has no rule for, met on main's build during the check there, goes to the
    /// maintainers' section with that build's raw row, not only to a "not checked" warning.
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_on_the_base_build_goes_to_the_maintainers() {
        let dir = scratch("unknown-there");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[3.0], &json!({}));
        let base = fake_cli_seq(&dir, "base", &[json!({"result": "half-done", "seconds": 1.0})]);
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.expect("an unknown result fails nothing");
        assert!(v.contains("**For maintainers: a result the gate does not know.**") && v.contains(r#""result":"half-done""#), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CodeRabbit's case: a 0.125 s case that makes 400 kernel calls here and in main's recorded run,
    /// and 100 on main's build of the base, now at 0.0625 s. Too short for its time to pick it, but
    /// the calls are counted, so its one picking run picks it, and the alternating runs fail it
    /// (four times the calls, twice as slow).
    #[cfg(unix)]
    #[test]
    fn a_case_whose_kernel_calls_grew_is_picked_whatever_its_time() {
        let dir = scratch("work-pick");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let calls = |n: u64| json!({"calls": {"solidcore": n}});
        let pr = fake_cli(&dir, "pr", &[0.125], &json!({"work": calls(400)}));
        let base = fake_cli(&dir, "base", &[0.0625], &json!({"work": calls(100)}));
        let (v, _, base_runs) = older_run(&dir, &json!({"status": "pass", "seconds": 0.125, "mesh": mesh, "work": calls(400)}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("more kernel calls: 400 vs 100") && v.contains("checked on main's build of the base"), "{v}");
        assert_eq!(base_runs, "5", "one picking run (too short for a second) and 4 graded");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case that matches main's recorded run here, whose picking run on main's build gives a
    /// result the gate has no rule for: it is not taken for a match, it goes to the maintainers with
    /// that row.
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_of_a_picking_run_goes_to_the_maintainers() {
        let dir = scratch("unknown-pick");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[1.0], &json!({}));
        let base = fake_cli_seq(&dir, "base", &[json!({"result": "half-done", "seconds": 1.0})]);
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.expect("an unknown result fails nothing");
        assert!(v.contains("**For maintainers: a result the gate does not know.**") && v.contains(r#""result":"half-done""#), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A difference checked on main's build of the base whose fresh run here gives a result the gate
    /// has no rule for: it goes to the maintainers, with this build's side named, instead of a bare
    /// "not checked".
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_on_a_fresh_run_here_goes_to_the_maintainers() {
        let dir = scratch("unknown-fresh");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let slow = json!({"status": "pass", "seconds": 3.0, "mesh": mesh});
        // The area's run and its 3 confirming runs, then the fresh run of the check.
        let pr = fake_cli_seq(&dir, "pr", &[slow.clone(), slow.clone(), slow.clone(), slow, json!({"result": "half-done", "seconds": 3.0})]);
        let base = fake_cli(&dir, "base", &[1.0], &json!({}));
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.expect("an unknown result fails nothing");
        assert!(v.contains("**For maintainers: a result the gate does not know.**") && v.contains("this change's build gave no status"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case checked on main's build of the base is saved with the rows it was graded on: here the
    /// fresh run (8 open edges), not the area's first run (4), so `perf.json` does not mix runs.
    #[cfg(unix)]
    #[test]
    fn a_checked_case_is_saved_with_the_rows_it_was_graded_on() {
        let dir = scratch("fresh-row");
        let closed = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let open =
            |n: u64| json!({"status": "pass", "seconds": 0.1, "mesh": {"triangles": 12, "open_edges": n, "over_shared_edges": 0, "unmeshed": 0}});
        let pr = fake_cli_seq(&dir, "pr", &[open(4), open(8)]);
        let base = fake_cli(&dir, "base", &[0.1], &json!({}));
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 0.1, "mesh": closed}), &pr, &base, "");
        let v = v.unwrap_err();
        assert!(v.contains("mesh no longer closed: 8 open"), "{v}");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("out/perf.json")).unwrap()).unwrap();
        assert_eq!(saved[0]["pr_mesh"]["open_edges"], 8, "{saved}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The cases the gate blamed most on pull requests in production, with their real times: main's
    /// recorded run (before main itself got slower) and the time since, from the gate's own reports
    /// of 2026-12-07 and 2026-12-08 (`fillets/851-chamfer-knife-edge-tip-5` was blamed on 26 runs,
    /// `fillets/2852-…-refused` on 15). Each is checked both ways through the whole gate:
    /// - main's own slowdown (main's build of the base as slow as this build): it passes, and the
    ///   report says it was checked there, so no pull request is blamed for it;
    /// - the same slowdown made by the pull request (main's build as fast as the recorded run): it
    ///   fails, checked on main's build, as the change that caused it (#27880 for 851) should.
    #[cfg(unix)]
    #[test]
    fn the_production_cases_blamed_on_pull_requests_are_graded_on_main_build() {
        // (case, main's recorded run, the time since), in seconds, as the gate reported them.
        let cases = [
            ("fillets/851-chamfer-knife-edge-tip-5", 0.26, 1.34),
            ("fillets/851-fillet-knife-edge-tip-r2", 0.14, 1.17),
            ("fillets/2852-fillet-outer-round-r30-past-inner-round-refused", 0.05, 0.37),
            ("sweeps/4683-cut-mirrored-loft-with-tilted-last-section", 0.88, 4.01),
            ("ladder/07-fillets/012-variable-into-rounded-corner", 0.61, 4.88),
        ];
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        // One thread per case: each runs the gate twice, with its own folders.
        std::thread::scope(|threads| {
            for (n, (case, recorded, now)) in cases.into_iter().enumerate() {
                let mesh = &mesh;
                threads.spawn(move || {
                    let dir = scratch(&format!("production-{n}"));
                    let row = json!({"status": "pass", "seconds": recorded, "mesh": mesh});
                    let pr = fake_cli(&dir, "pr", &[now], &json!({}));
                    let mains = fake_cli(&dir, "mains", &[now], &json!({}));
                    let (v, _, _) = older_run(&dir, &row, &pr, &mains, "");
                    let v = v.unwrap_or_else(|e| panic!("{case}: main's own slowdown must not fail a pull request: {e}"));
                    assert!(v.starts_with(RECHECK_NOTE), "{case}: {v}");
                    let _ = std::fs::remove_dir_all(&dir);
                    let dir = scratch(&format!("production-pr-{n}"));
                    let pr = fake_cli(&dir, "pr", &[now], &json!({}));
                    let quick = fake_cli(&dir, "quick", &[recorded], &json!({}));
                    let (v, _, _) = older_run(&dir, &row, &pr, &quick, "");
                    let v = v.expect_err(case);
                    assert!(
                        v.contains(&format!("slower: {now:.2} s vs {recorded:.2} s")) && v.contains("checked on main's build of the base"),
                        "{case}: {v}"
                    );
                    let _ = std::fs::remove_dir_all(&dir);
                });
            }
        });
    }

    /// Every kind of result the gate has no rule for, on this build's side, main's side or both:
    /// an unknown status, none, one that is not text, an empty row, a row that is not an object. Each
    /// is named for the maintainers and compared on nothing, so it fails nothing, in both kinds of
    /// comparison. Main's recorded run without the case (`null`) is known and names nothing.
    #[test]
    fn every_kind_of_unknown_result_is_named_and_fails_nothing() {
        let known = json!({"status": "pass", "seconds": 1.0, "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}});
        let unknown = [
            json!({"status": "timeout", "seconds": 9.0}),
            json!({"status": "error", "error": "exit code 3"}),
            json!({"status": "PASS", "seconds": 1.0}),
            json!({"status": 1, "seconds": 1.0}),
            json!({"status": null}),
            json!({"result": "half-done", "seconds": 9.0}),
            json!({}),
            json!("pass"),
            json!([known.clone()]),
        ];
        for strange in &unknown {
            for (pr, base, side) in
                [(strange, &known, "this change's build gave"), (&known, strange, "main's side gave"), (strange, strange, "and main's side gave")]
            {
                for runs in [&[9.0][..], &[9.0, 9.0, 9.0, 9.0, 9.0][..]] {
                    let f = compare("a/x", pr, base, runs, &[1.0]);
                    let m = f.unrecognised.as_deref().unwrap_or_else(|| panic!("{pr} against {base} must be named: {f:?}"));
                    assert!(m.contains(side), "{pr} against {base}: {m}");
                    assert!(f.fails.is_empty() && f.warns.is_empty() && f.better.is_empty() && f.unversioned.is_none(), "{pr} against {base}: {f:?}");
                    let r = compare_recorded("a/x", pr, base, runs);
                    assert!(r.unrecognised.is_some() && r.fails.is_empty(), "{pr} against recorded {base}: {r:?}");
                }
            }
        }
        assert!(unrecognised(&known, &Value::Null).is_none(), "a case newer than main's recorded run is known");
    }

    /// CodeRabbit's case: a case whose commands take 3 s and whose whole process takes 35 s (it
    /// loads for long). Its extra runs are allowed 4 times the whole process (140 s), not a limit
    /// made from the commands alone (30 s), which would stop each run before it ends.
    #[test]
    fn an_extra_run_is_allowed_four_times_its_whole_process() {
        assert_eq!(allowance(&json!({"seconds": 3.0, "process_seconds": 35.0})), Duration::from_secs(140));
        assert_eq!(allowance(&json!({"seconds": 20.0, "process_seconds": 20.5})), Duration::from_secs(82));
        assert_eq!(allowance(&json!({"seconds": 3.0})), MIN_ALLOWANCE);
    }

    /// A case slower than main's recorded run whose confirming run here gives a result the gate has
    /// no rule for: it goes to the maintainers with that row, instead of being dropped as a missing
    /// time (which left the slowdown unconfirmed and said nothing).
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_of_a_confirming_run_goes_to_the_maintainers() {
        let dir = scratch("unknown-confirm");
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli_seq(&dir, "pr", &[json!({"status": "pass", "seconds": 3.0, "mesh": mesh}), json!({"status": "timeout", "seconds": 3.0})]);
        let recorded = dir.join("main-results.json");
        std::fs::write(&recorded, json!([{"area": "area", "case": "case", "status": "pass", "seconds": 1.0, "mesh": mesh}]).to_string()).unwrap();
        let args = ["--cli", pr.as_str(), "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
        let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join("out"));
        let results = crate::kernel_cases::run_all(&o, &list);
        let v = gate(&o, &list, &results).expect("an unknown result fails nothing");
        assert!(
            v.contains("**For maintainers: a result the gate does not know.**") && v.contains("this change's build gave status `timeout`"),
            "{v}"
        );
        assert!(v.contains(r#""status":"timeout""#), "the row it gave is shown: {v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The same on a confirming run on main's build of the base, during the check of a difference:
    /// main's side is named, with its row.
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_of_a_confirming_run_on_main_build_goes_to_the_maintainers() {
        let dir = scratch("unknown-confirm-there");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[3.0], &json!({}));
        let quick = json!({"status": "pass", "seconds": 1.0, "mesh": mesh});
        // Two picking runs, the check's first run, then its first confirming run.
        let base = fake_cli_seq(&dir, "base", &[quick.clone(), quick.clone(), quick, json!({"status": "timeout", "seconds": 1.0})]);
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.expect("an unknown result fails nothing");
        assert!(v.contains("**For maintainers: a result the gate does not know.**") && v.contains("main's side gave status `timeout`"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// More kernel calls fail only with a slowdown the confirming runs prove. Here main's build ran
    /// the case once and then stopped on every confirming run, so this build's 1.5× is one run's: the
    /// ten times as many calls are a warning with their counts, the case is not fully checked, and
    /// the summary's note says some cases were not fully checked on main's build.
    #[cfg(unix)]
    #[test]
    fn more_kernel_calls_without_the_confirming_runs_warn_and_mark_the_note_partial() {
        let dir = scratch("work-unconfirmed");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[1.5], &json!({"work": {"calls": {"solidcore": 1000}}}));
        let quick = json!({"status": "pass", "seconds": 1.0, "mesh": mesh, "work": {"calls": {"solidcore": 100}}});
        // Two picking runs, the check's first run, then every confirming run stops.
        let stops = json!({"status": "crash", "error": "exit code 101", "mesh": mesh});
        let base = fake_cli_seq(&dir, "base", &[quick.clone(), quick.clone(), quick.clone(), stops]);
        let (v, _, _) = older_run(&dir, &quick, &pr, &base, "");
        let v = v.expect("calls without a proven slowdown fail nothing");
        assert!(v.contains("more kernel calls: 1000 vs 100") && v.contains("not confirmed: its slowdown is one run's"), "{v}");
        assert!(v.contains(RECHECK_PARTIAL), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case whose fresh run on this build gives a result the gate does not know goes to the
    /// maintainers and is not graded, so the report does not say any difference was graded on
    /// main's build when that case is the only one checked there.
    #[cfg(unix)]
    #[test]
    fn an_unknown_fresh_result_is_not_called_graded_on_main_build() {
        let dir = scratch("unknown-fresh-note");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let slow = json!({"status": "pass", "seconds": 3.0, "mesh": mesh});
        // The first run, then the fresh run beside main's build's, unknown.
        let pr = fake_cli_seq(&dir, "pr", &[slow.clone(), slow.clone(), slow.clone(), slow, json!({"status": "timeout", "seconds": 3.0})]);
        let quick = json!({"status": "pass", "seconds": 1.0, "mesh": mesh});
        let base = fake_cli(&dir, "base", &[1.0], &json!({}));
        let (v, _, _) = older_run(&dir, &quick, &pr, &base, "");
        let v = v.expect("an unknown result fails nothing");
        assert!(v.contains("**For maintainers: a result the gate does not know.**"), "{v}");
        assert!(!v.contains(RECHECK_NOTE), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A case that matches main's older recorded run and got no picking run on main's build that ran
    /// to its end (every run there stopped): it fails nothing and has no row of its own, but the
    /// report's note counts it, so the comparison is not taken for one that ruled out main's later
    /// changes.
    #[cfg(unix)]
    #[test]
    fn a_case_main_build_never_ran_is_counted_as_not_checked() {
        let dir = scratch("unscreened");
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let pr = fake_cli(&dir, "pr", &[1.0], &json!({}));
        let base = fake_cli_seq(&dir, "base", &[json!({"status": "hang", "error": "no result after 30 s"})]);
        let (v, _, _) = older_run(&dir, &json!({"status": "pass", "seconds": 1.0, "mesh": mesh}), &pr, &base, "");
        let v = v.expect("a case not run on main's build fails nothing");
        assert!(v.contains("1 case(s) did not run to their end on main's build of the base within the job's time"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A new acceptance of a case whose check on main's build of the base did not finish every run
    /// (the first run there took 1 s, the others crashed): the slowdown is not proven, and the line
    /// is not proven unneeded either, so it stays, and the row says the case was not fully checked.
    #[cfg(unix)]
    #[test]
    fn an_acceptance_is_not_called_unneeded_on_incomplete_runs() {
        let dir = scratch("incomplete");
        let case = root().join("tests/kernel-cases/ladder/01-primitives/001-box");
        let list = vec![case.clone()];
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let recorded = dir.join("main-results.json");
        let row = json!([{"area": "ladder", "case": "01-primitives/001-box", "status": "pass", "seconds": 3.0, "mesh": mesh, "checks": []}]);
        std::fs::write(&recorded, row.to_string()).unwrap();
        let accepted = dir.join("accepted");
        std::fs::write(
            &accepted,
            "ladder/01-primitives/001-box 4x an exact result where an approximate one was
",
        )
        .unwrap();
        let pr = fake_cli(&dir, "pr", &[3.0], &json!({"checks": []}));
        let ok = json!({"status": "pass", "seconds": 1.0, "mesh": mesh, "checks": []});
        let base = fake_cli_seq(&dir, "base", &[ok, json!({"status": "crash", "error": "exit code 101"})]);
        let args =
            ["--cli", &pr, "--base-cli", &base, "--base-results", recorded.to_str().unwrap(), "--accepted-base", "/nonexistent", "--jobs", "1"];
        let mut o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join("out"));
        o.accepted = accepted;
        let results = crate::kernel_cases::run_all(&o, &list);
        let v = gate(&o, &list, &results).expect("an acceptance is not unneeded on incomplete runs");
        assert!(!v.contains("not slower or worse") && v.contains("not every run on main's build of the base or on this build finished"), "{v}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An acceptance of a case whose result the gate has no rule for is not called unneeded: the
    /// case was not compared at all.
    #[test]
    fn an_acceptance_of_an_unknown_result_is_not_called_unneeded() {
        let f = Finding { case: "a/x".into(), unrecognised: Some("a result the gate does not know".into()), ..Finding::default() };
        let accepted: BTreeMap<String, String> = [("a/x".to_string(), "4x why".to_string())].into();
        let (md, pass) = verdict_with("a", std::slice::from_ref(&f), &accepted, 1, true, true);
        assert!(pass && !md.contains("not slower or worse"), "{md}");
    }

    /// The deadline CI gives the extra runs: past it, none starts; before it, a run gets what is
    /// left when that is less than it wants; without one, what it wants. A run with less than
    /// MIN_RUN is not started.
    #[test]
    fn extra_runs_end_within_the_jobs_time() {
        assert_eq!(left_until(Some("1000"), 1200), Some(Duration::ZERO));
        assert_eq!(left_until(Some(" 1300\n"), 1200), Some(Duration::from_secs(100)));
        assert_eq!((left_until(None, 1200), left_until(Some("soon"), 1200)), (None, None));
        let o = crate::kernel_cases::options(&["--jobs", "1"], "x").unwrap();
        let want = Duration::from_secs(60);
        assert!(within(&o, want, Some(Duration::from_secs(4))).is_none());
        assert!(within(&o, want, Some(Duration::ZERO)).is_none());
        assert!(within(&o, want, Some(Duration::from_secs(20))).is_some() && within(&o, want, None).is_some());
        assert_eq!(allowance(&json!({"seconds": 20.0})), Duration::from_secs(80));
        assert_eq!(allowance(&json!({"seconds": 1.0})), MIN_ALLOWANCE);
    }

    /// In the warning-only rollout, a comparison with an older main run that main's build did not
    /// check is worded as one (a difference may be main's own); one that was checked, or another
    /// mode, keeps its own words.
    #[test]
    fn the_rollout_still_says_when_the_comparison_is_with_an_older_run() {
        assert_eq!(worded_mode(Some("warn"), true), Some("older"));
        assert_eq!(worded_mode(Some("warn"), false), Some("warn"));
        assert_eq!(worded_mode(None, true), None);
        assert_eq!(worded_mode(Some("older"), true), Some("older"));
        let f = Finding { case: "sweeps/x".into(), fails: vec!["slower: 4.03 s vs 0.55 s (7.4×)".into()], ..Finding::default() };
        let a = annotations_as(std::slice::from_ref(&f), &BTreeMap::new(), worded_mode(Some("warn"), true));
        assert!(a[0].starts_with("::warning") && a[0].contains("older main run"), "{}", a[0]);
    }

    /// One run where main's build of the base checks one differing case and cannot run another to
    /// its end: the checked one is graded (and fails), the other is shown as not checked, and the
    /// report's note says that not every differing case was graded there.
    #[cfg(unix)]
    #[test]
    fn a_run_with_a_checked_and_an_unchecked_difference_says_which_was_graded() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = std::env::temp_dir().join(format!("kernel-perf-partial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for c in ["area/graded", "area/ungraded", "area/warned"] {
            std::fs::create_dir_all(dir.join(c)).unwrap();
        }
        let list = vec![dir.join("area/graded"), dir.join("area/ungraded"), dir.join("area/warned")];
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let recorded = dir.join("main-results.json");
        let rows = json!([{"area": "area", "case": "graded", "status": "pass", "seconds": 1.0, "mesh": mesh},
                          {"area": "area", "case": "ungraded", "status": "pass", "seconds": 1.0, "mesh": mesh},
                          {"area": "area", "case": "warned", "status": "pass", "seconds": 1.0, "mesh": mesh}]);
        std::fs::write(&recorded, rows.to_string()).unwrap();
        // this change: 3 s on the two cases that fail, 1.5 s (a warning, under the limit) on `warned`
        let pr_slow = fake_cli(&dir, "pr-slow", &[3.0], &json!({}));
        let pr_warn = fake_cli(&dir, "pr-warn", &[1.5], &json!({}));
        let pr = dir.join("pr");
        std::fs::write(
            &pr,
            format!(
                "#!/bin/sh
case \"$*\" in *warned*) exec '{pr_warn}' \"$@\";; *) exec '{pr_slow}' \"$@\";; esac
"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&pr, std::fs::Permissions::from_mode(0o755)).unwrap();
        let pr = pr.to_string_lossy().to_string();
        let base_runs = fake_cli(&dir, "base-runs", &[1.0], &json!({}));
        let base_stops = fake_cli(&dir, "base-stops", &[1.0], &json!({"status": "crash", "error": "exit code 101"}));
        // main's build: runs the graded case, does not run the other to its end
        let base = dir.join("base");
        std::fs::write(
            &base,
            format!(
                "#!/bin/sh
case \"$*\" in *ungraded*|*warned*) exec '{base_stops}' \"$@\";; *) exec '{base_runs}' \"$@\";; esac
"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o755)).unwrap();
        let base = base.to_string_lossy().to_string();
        let args = [
            "--cli",
            pr.as_str(),
            "--base-cli",
            base.as_str(),
            "--base-results",
            recorded.to_str().unwrap(),
            "--accepted-base",
            "/nonexistent",
            "--jobs",
            "1",
        ];
        let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join("out"));
        let results = crate::kernel_cases::run_all(&o, &list);
        let md = gate(&o, &list, &results).unwrap_err();
        assert!(md.starts_with(&format!("{RECHECK_NOTE} {RECHECK_PARTIAL}")), "{md}");
        assert!(md.contains("slower: 3.00 s vs 1.00 s (3.0×), fastest of 4 runs each, checked on main's build of the base"), "{md}");
        assert!(md.contains(", not checked: the case did not run to its end on main's build of the base"), "{md}");
        assert!(md.contains("1 dramatically slower or worse") && md.contains("2 warnings"), "{md}");
        // the warning-only case main's build could not finish is marked as not checked too
        let warned = md.lines().find(|l| l.contains("area/warned")).unwrap_or_default();
        assert!(warned.contains(", not checked: the case did not run to its end on main's build of the base"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every pair of known statuses, on this build and on main's side (and main's side without the
    /// case), compares without a failure from the statuses alone: only `pass` against `pass` and
    /// `fail` against `fail` are compared, and at equal times and outputs they give nothing. So no
    /// combination of results the runner can produce blocks a pull request by itself.
    #[test]
    fn no_pair_of_known_statuses_fails_by_itself() {
        let row = |status: &str| json!({"status": status, "seconds": 1.0, "mesh": {"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0}, "checks": []});
        let mut bases: Vec<Value> = KNOWN_STATUSES.iter().map(|s| row(s)).collect();
        bases.push(Value::Null);
        for pr in KNOWN_STATUSES {
            for base in &bases {
                for runs in [&[1.0][..], &[1.0, 1.0, 1.0, 1.0, 1.0][..]] {
                    let f = compare("a/x", &row(pr), base, runs, runs);
                    assert!(f.fails.is_empty() && f.unversioned.is_none() && f.unrecognised.is_none(), "{pr} against {base}: {f:?}");
                    let r = compare_recorded("a/x", &row(pr), base, runs);
                    assert!(r.fails.is_empty() && r.unrecognised.is_none(), "{pr} against recorded {base}: {r:?}");
                }
            }
        }
    }

    /// A status the gate has no rule for, on either side, is not compared: the finding names it,
    /// the speed and quality verdict passes in every mode, the annotation is a warning for the
    /// maintainers that says first that it does not block on speed or output, and the job summary
    /// gives them both raw results, the command and what to do.
    #[cfg(unix)]
    #[test]
    fn an_unknown_result_is_shown_to_the_maintainers_and_fails_nothing() {
        let f = compare("a/x", &json!({"status": "timeout", "error": "killed"}), &json!({"status": "pass", "seconds": 1.0}), &[9.0], &[1.0]);
        let m = f.unrecognised.as_deref().expect("named");
        assert!(m.contains("this change's build gave status `timeout` (killed)") && m.contains("not compared"), "{m}");
        assert!(f.fails.is_empty() && f.warns.is_empty() && f.better.is_empty(), "{f:?}");
        let base_only = compare("a/x", &json!({"status": "pass"}), &json!({"result": "?"}), &[1.0], &[1.0]);
        assert!(base_only.unrecognised.as_deref().is_some_and(|m| m.contains("main's side gave no status")), "{base_only:?}");
        for mode in [None, Some("older"), Some("warn")] {
            let a = annotations_as(std::slice::from_ref(&f), &BTreeMap::new(), mode);
            assert_eq!(a.len(), 1, "{a:?}");
            assert!(
                a[0].starts_with(
                    "::warning title=Speed and quality gate%3A unknown result (for maintainers)%3A a/x::Not blocking on speed or output."
                ),
                "{}",
                a[0]
            );
        }
        // Through the whole gate, blocking (main's build of the base, no mode): it passes, and the
        // summary has the section with both raw results.
        let dir = std::env::temp_dir().join(format!("kernel-perf-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        let pr = fake_cli(&dir, "pr", &[1.0], &json!({"status": "timeout", "error": "killed after 600 s"}));
        let base = fake_cli(&dir, "base", &[1.0], &json!({}));
        let o = crate::kernel_cases::options(&["--cli", &pr, "--base-cli", &base, "--accepted-base", "/nonexistent", "--jobs", "1"], "x").unwrap();
        let o = o.with_cli(&pr, dir.join("out"));
        let results = crate::kernel_cases::run_all(&o, &list);
        let md = gate(&o, &list, &results).expect("an unknown result adds no speed or quality failure");
        assert!(md.contains("**For maintainers: a result the gate does not know.**") && md.contains("`KNOWN_STATUSES`"), "{md}");
        assert!(md.contains(r#""status":"timeout""#) && md.contains("killed after 600 s"), "{md}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A line this change adds to the accepted list is checked on main's build of the base before it
    /// is called unneeded. Main's recorded run took 3 s, main got faster since (1 s at the base) and
    /// this change takes 3 s, with a new `4x` line: the case matches the recorded run, but on main's
    /// build it is 3 times slower, so the line is needed and the gate passes. When main's build
    /// stops the case with a command error, the case is not checked and the line is not judged.
    #[cfg(unix)]
    #[test]
    fn a_new_acceptance_is_checked_on_the_base_build_before_it_is_called_unneeded() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-accept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let case = root().join("tests/kernel-cases/ladder/01-primitives/001-box");
        let list = vec![case.clone()];
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let recorded = dir.join("main-results.json");
        let row = json!([{"area": "ladder", "case": "01-primitives/001-box", "status": "pass", "seconds": 3.0, "mesh": mesh, "checks": []}]);
        std::fs::write(&recorded, row.to_string()).unwrap();
        let accepted = dir.join("accepted");
        std::fs::write(&accepted, "ladder/01-primitives/001-box 4x an exact result where an approximate one was\n").unwrap();
        let pr = fake_cli(&dir, "pr", &[3.0], &json!({"checks": []}));
        let run = |base_result: Value, tag: &str| {
            let base = fake_cli(&dir, &format!("base-{tag}"), &[1.0], &base_result);
            let args = [
                "--cli",
                pr.as_str(),
                "--base-cli",
                base.as_str(),
                "--base-results",
                recorded.to_str().unwrap(),
                "--accepted-base",
                "/nonexistent",
                "--jobs",
                "1",
            ];
            let mut o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join(format!("out-{tag}")));
            o.accepted = accepted.clone();
            let results = crate::kernel_cases::run_all(&o, &list);
            gate(&o, &list, &results)
        };
        let needed = run(json!({"checks": []}), "needed");
        assert!(needed.as_ref().is_ok_and(|md| md.contains("1 accepted") && md.contains("checked on main's build of the base")), "{needed:?}");
        let stopped = run(json!({"status": "fail", "error": "box: invalid size"}), "stopped");
        assert!(stopped.as_ref().is_ok_and(|md| !md.contains("does not make slower or worse")), "{stopped:?}");
        // Its row says it was picked and not checked, though the recorded run showed nothing.
        assert!(stopped.as_ref().is_ok_and(|md| md.contains("picked for a check on main's build of the base, not checked")), "{stopped:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Main's result-number check against an older main run: main may have changed that result
    /// itself since, so in a mode that does not block the row is shown, not FAIL, its explanation
    /// says why, and its annotation is a yellow warning saying first that it does not block (as a
    /// slowdown's is, #28168). Blocking, it is a red FAIL as main has it.
    #[test]
    fn a_result_number_against_an_older_main_run_is_shown_not_failed() {
        let f =
            Finding { case: "a/x".into(), unversioned: Some("result changed without a new result number: feature 2".into()), ..Finding::default() };
        let (shown, pass) = verdict_with("a", std::slice::from_ref(&f), &BTreeMap::new(), 1, true, false);
        assert!(!pass && shown.contains("| a/x | shown (not blocking) |") && !shown.contains("**FAIL**"), "{shown}");
        assert!(shown.contains("is flagged, without blocking, on its result number.** The note at the top says why"), "{shown}");
        // `warn` compares with main's own results too: nothing in the report claims an older main run
        assert!(!shown.contains("older main run"), "{shown}");
        assert!(shown.contains("see it on your machine: `cargo xtask perf --area a`"), "{shown}");
        let (failed, pass) = verdict_with("a", std::slice::from_ref(&f), &BTreeMap::new(), 1, true, true);
        assert!(!pass && failed.contains("| a/x | **FAIL** |") && failed.contains("fails on its result number.**"), "{failed}");
        let older = annotations_as(std::slice::from_ref(&f), &BTreeMap::new(), Some("older"));
        assert_eq!(older.len(), 1);
        assert!(
            older[0].starts_with("::warning title=Result number (not blocking)%3A a/x::Not blocking: CI compared with an older main run"),
            "{}",
            older[0]
        );
        assert!(older[0].ends_with("Before you push again, check it on your machine: `cargo xtask perf --area a`."), "{}", older[0]);
        let warn = annotations_as(std::slice::from_ref(&f), &BTreeMap::new(), Some("warn"));
        assert!(
            warn[0].starts_with("::warning title=Result number (not blocking)%3A a/x::Not blocking yet (the gate's warning-only rollout)"),
            "{}",
            warn[0]
        );
        assert!(!warn[0].contains("older main run") && !warn[0].contains("slower"), "{}", warn[0]);
        let blocking = annotations_as(std::slice::from_ref(&f), &BTreeMap::new(), None);
        assert!(blocking[0].starts_with("::error title=Result number%3A a/x::result changed without a new result number"), "{}", blocking[0]);
    }

    /// A result-number difference from main's older recorded run is checked on main's build of the
    /// base, as a slowdown is: where main's build makes the same bodies as this one, the difference
    /// is main's own (no fault here); where it makes main's recorded bodies, it is this change's,
    /// and fails. A case main's build cannot run to its end shows it as not checked.
    #[cfg(unix)]
    #[test]
    fn a_result_number_difference_is_checked_on_the_base_build() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-numbers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("area/case")).unwrap();
        let list = vec![dir.join("area/case")];
        let numbers = json!({"make": 1, "blend": 1});
        let with = |digest: &str| {
            json!([{"name": "F1", "fingerprint": "a", "results": {"make": 1}, "digest": "d1"},
                                         {"name": "F2", "fingerprint": "b", "results": {"blend": 1}, "digest": digest}])
        };
        let mesh = json!({"triangles": 12, "open_edges": 0, "over_shared_edges": 0, "unmeshed": 0});
        let recorded = dir.join("main-results.json");
        let row = json!([{"area": "area", "case": "case", "status": "pass", "seconds": 1.0, "mesh": mesh, "features": with("old"), "result_versions": numbers}]);
        std::fs::write(&recorded, row.to_string()).unwrap();
        let pr = fake_cli(&dir, "pr", &[1.0], &json!({"features": with("new"), "result_versions": numbers}));
        let run = |base_result: Value, tag: &str| {
            let base = fake_cli(&dir, &format!("base-{tag}"), &[1.0], &base_result);
            let args = [
                "--cli",
                pr.as_str(),
                "--base-cli",
                base.as_str(),
                "--base-results",
                recorded.to_str().unwrap(),
                "--accepted-base",
                "/nonexistent",
                "--jobs",
                "1",
            ];
            let o = crate::kernel_cases::options(&args, "x").unwrap().with_cli(&pr, dir.join(format!("out-{tag}")));
            let results = crate::kernel_cases::run_all(&o, &list);
            gate(&o, &list, &results)
        };
        // Main's build makes the new bodies too: main changed that result since its recorded run.
        let mains = run(json!({"features": with("new"), "result_versions": numbers}), "mains");
        assert!(mains.as_ref().is_ok_and(|md| md.starts_with(RECHECK_NOTE) && !md.contains("result changed")), "{mains:?}");
        // Main's build makes the recorded bodies: this change changed them without a number.
        let ours = run(json!({"features": with("old"), "result_versions": numbers}), "ours").unwrap_err();
        assert!(ours.starts_with(RECHECK_NOTE) && ours.contains("result changed without a new result number: feature 2"), "{ours}");
        // Main's build does not run the case to its end: shown as not checked, not failed.
        let stops = run(json!({"status": "crash", "error": "exit code 101"}), "stops").unwrap();
        // A command that stops the case on main's build (status `fail`, no `checks`) is not a graded
        // run: the difference stays not checked instead of being compared with that stop.
        let aborted = run(json!({"status": "fail", "error": "box: invalid size"}), "aborted").unwrap();
        assert!(aborted.contains(", not checked: the case did not run to its end"), "{aborted}");
        assert!(
            stops.contains("result changed without a new result number: feature 2") && stops.contains(", not checked: the case did not run"),
            "{stops}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A difference the base build could not check (the case did not run to its end there) may be
    /// main's own: it is shown as a warning, never failed, and a line the change added to accept
    /// it is not called unneeded, as its comparison never finished.
    #[test]
    fn a_difference_the_base_build_could_not_check_fails_nothing() {
        let mut f = Finding { case: "a/b".into(), fails: vec!["slower: 3.00 s vs 1.00 s (3.0×)".into()], ..Finding::default() };
        unchecked(&mut f, "a/b");
        assert!(f.fails.is_empty() && f.unchecked, "{f:?}");
        assert_eq!(f.warns.len(), 1);
        assert!(f.warns[0].starts_with("slower: 3.00 s vs 1.00 s (3.0×), not checked"), "{f:?}");
        let mut faster = Finding { case: "a/b".into(), better: vec!["faster: 3.00 s vs 9.00 s".into()], ..Finding::default() };
        unchecked(&mut faster, "a/b");
        assert!(faster.better.is_empty() && faster.warns[0].starts_with("faster: 3.00 s vs 9.00 s, not checked"), "{faster:?}");
        // The warning keeps the way to see it on one's own machine, as a failure's explanation does.
        assert!(f.warns[0].ends_with("nothing is required, and `cargo xtask perf --area a` compares it with main on your machine"), "{f:?}");
        let accepted = BTreeMap::from([("a/b".to_string(), "4x the change needs it".to_string())]);
        let (md, pass) = verdict_with("a", &[f], &accepted, 1, true, true);
        assert!(pass && !md.contains("not slower or worse"), "{md}");
    }

    /// `older` shows what it finds only until each difference was checked on main's build of the
    /// base; the rollout's `warn` and an unset mode stay as they are.
    #[test]
    fn checked_on_the_base_build_an_older_comparison_blocks() {
        let older = || Some("older".to_string());
        assert_eq!(gate_mode(older(), false), older());
        assert_eq!(gate_mode(older(), true), None);
        assert!(blocks(gate_mode(older(), true).as_deref()));
        assert_eq!(gate_mode(Some("warn".into()), true).as_deref(), Some("warn"));
        assert_eq!(gate_mode(None, true), None);
    }

    /// The gate end to end on the other verdicts: a worse output fails at once (no confirming runs:
    /// it is exact), a line the change adds to the accepted list lets it through, a line the base
    /// has already does not, and a case that crashed on this build is never run on the base.
    #[cfg(unix)]
    #[test]
    fn the_gate_grades_outputs_acceptances_and_skips_what_did_not_run() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-verdicts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let cases = root().join("tests/kernel-cases");
        // Real case directories, so an acceptance names a case that exists.
        let (a, b) = (cases.join("ladder/01-primitives/001-box"), cases.join("ladder/01-primitives/002-cylinder"));
        std::fs::create_dir_all(&dir).unwrap();
        let run = |tag: &str, pr: &Value, base: &Value, accepted: &str, accepted_base: &str| {
            let pr_cli = fake_cli(&dir, &format!("pr-{tag}"), &[1.0], pr);
            let base_cli = fake_cli(&dir, &format!("base-{tag}"), &[1.0], base);
            let (now, then) = (dir.join(format!("acc-{tag}")), dir.join(format!("acc-base-{tag}")));
            std::fs::write(&now, accepted).unwrap();
            std::fs::write(&then, accepted_base).unwrap();
            let args = ["--cli", pr_cli.as_str(), "--base-cli", base_cli.as_str(), "--accepted-base", then.to_str().unwrap(), "--jobs", "1"];
            let mut o = crate::kernel_cases::options(&args, "x").unwrap();
            o.out = dir.join(format!("out-{tag}"));
            o.accepted = now;
            let list = vec![a.clone(), b.clone()];
            let results = crate::kernel_cases::run_all(&o, &list);
            let verdict = gate(&o, &list, &results);
            let runs = |cli: &str| std::fs::read_to_string(format!("{cli}.runs")).unwrap_or_default().trim().to_string();
            (verdict, runs(&pr_cli), runs(&base_cli))
        };
        let open = json!({"mesh": {"triangles": 12, "open_edges": 4, "over_shared_edges": 0, "unmeshed": 0}});
        let (v, pr_runs, base_runs) = run("open", &open, &json!({}), "", "");
        let v = v.unwrap_err();
        assert!(v.contains("| ladder/01-primitives/001-box | **FAIL** | mesh no longer closed: 4 open"), "{v}");
        assert!(v.contains("| ladder/01-primitives/002-cylinder | **FAIL** |"), "{v}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("2", "2"), "an exact failure needs no confirming");
        let both = "ladder/01-primitives/001-box 1x the mesh is open on purpose\nladder/01-primitives/002-cylinder 1x likewise\n";
        let (v, ..) = run("accepted", &open, &json!({}), both, "");
        let v = v.unwrap();
        assert!(v.contains("2 accepted"), "{v}");
        // The same lines in the base's list are history: they accept nothing new.
        let (v, ..) = run("history", &open, &json!({}), both, both);
        assert!(v.unwrap_err().contains("**FAIL**"));
        // An acceptance the change does not need fails, so the list holds only what it needs.
        let (v, ..) = run("needless", &json!({}), &json!({}), "ladder/01-primitives/001-box 2x no reason left\n", "");
        assert!(v.unwrap_err().contains("not slower or worse: remove its line"));
        // An acceptance of no case at all fails too.
        let (v, ..) = run("typo", &json!({}), &json!({}), "ladder/01-primitives/999-none 2x why\n", "");
        assert!(v.unwrap_err().contains("which is not a case under tests/kernel-cases/"));
        // Crashed on this build: nothing to compare, and the base is not run for it.
        let (v, pr_runs, base_runs) = run("crash", &json!({"status": "crash"}), &json!({}), "", "");
        assert!(v.is_ok(), "{v:?}");
        assert_eq!((pr_runs.as_str(), base_runs.as_str()), ("2", ""));
        // Crashed on the base only: the rig's own gate grades this build; nothing to compare.
        let (v, ..) = run("base-crash", &json!({}), &json!({"status": "crash"}), "", "");
        assert!(v.is_ok(), "{v:?}");
        // What goes to the pull request names cases by their path in the repository and nothing of
        // the machine: no absolute path, no user's folder, no binary's location.
        let (v, ..) = run("leak", &open, &json!({}), "", "");
        let v = v.unwrap_err();
        let home = std::env::var("HOME").unwrap_or_default();
        for private in [dir.to_string_lossy().to_string(), root().to_string_lossy().to_string(), home] {
            assert!(private.is_empty() || !v.contains(&private), "{private} in {v}");
        }
        let perf: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("out-open/perf.json")).unwrap()).unwrap();
        assert_eq!(perf.as_array().map(Vec::len), Some(2));
        assert_eq!(perf[0]["fails"][0], "mesh no longer closed: 4 open, 0 over-shared edges (base: none)");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A small deterministic generator for the property tests (no dependency).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            self.0 >> 33
        }
        fn pick(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
        /// A time from 1 ms to about 100 s, spread over the scales.
        fn seconds(&mut self) -> f64 {
            10f64.powf(self.pick(5000) as f64 / 1000.0 - 3.0)
        }
        /// A result as either build might give it, with fields missing at random (an old base).
        fn result(&mut self) -> Value {
            let status = ["pass", "pass", "pass", "fail", "crash", "hang", "unsupported"][self.pick(7) as usize];
            let mut r = json!({"status": status, "seconds": self.seconds()});
            if self.pick(4) > 0 {
                let calls = self.pick(100_000);
                r["work"] = json!({"calls": {"solidcore": calls}, "spans": {"solidcore a": calls / 2, "solidcore b": calls - calls / 2}});
            }
            if self.pick(4) > 0 {
                let (open, over) = if self.pick(5) == 0 { (self.pick(50), self.pick(50)) } else { (0, 0) };
                r["mesh"] = json!({"triangles": self.pick(2_000_000), "open_edges": open, "over_shared_edges": over, "unmeshed": u64::from(self.pick(20) == 0)});
            }
            if self.pick(4) > 0 {
                r["measured"] = json!({"faces": self.pick(2_000)});
            }
            r
        }
    }

    /// Over thousands of random results: a build compared with itself never fails, warns or
    /// improves; whatever one direction fails on, the other never fails on time and reports it
    /// better; and a case only gets worse, never better, when this build gets slower still.
    #[test]
    fn properties_hold_over_random_results() {
        let mut g = Lcg(26_304);
        for _ in 0..20_000 {
            let (a, b) = (g.result(), g.result());
            let same = cmp(&a, &a);
            assert!(same.fails.is_empty() && same.warns.is_empty() && same.better.is_empty(), "{a} vs itself: {same:?}");
            let ab = cmp(&a, &b);
            let ba = cmp(&b, &a);
            if ab.fails.iter().any(|m| m.starts_with("slower")) {
                assert!(ba.fails.iter().all(|m| !m.starts_with("slower")), "{a} {b}: {ba:?}");
                assert!(ba.better.iter().any(|m| m.starts_with("faster")), "{a} {b}: {ba:?}");
                let mut slower = a.clone();
                slower["seconds"] = json!(a["seconds"].as_f64().unwrap_or(0.0) * 1.5);
                assert!(cmp(&slower, &b).fails.iter().any(|m| m.starts_with("slower")), "{slower} {b}");
            }
            // A verdict over random findings never panics and fails exactly on an unaccepted failure.
            let (_, pass) = verdict("r", &[ab], &BTreeMap::new(), 1);
            assert_eq!(pass, cmp(&a, &b).fails.is_empty());
        }
    }

    /// Each threshold holds exactly at its edges: at the factor is not past it, and the minimum
    /// difference counts from its own value.
    #[test]
    fn every_threshold_holds_at_its_edges() {
        let fails = |pr: Value, base: Value| !cmp(&pr, &base).fails.is_empty();
        // Time: more than 2x, and 0.25 s or more.
        assert!(!fails(case(2.0, 10, 100, 6), case(1.0, 10, 100, 6)));
        assert!(fails(case(2.0001, 10, 100, 6), case(1.0, 10, 100, 6)));
        assert!(fails(case(0.45, 10, 100, 6), case(0.2, 10, 100, 6)));
        assert!(!fails(case(0.449, 10, 100, 6), case(0.2, 10, 100, 6)));
        // Kernel calls: more than 2x, and 100 or more (with the case 1.3x slower, which they confirm).
        assert!(!fails(case(1.3, 200, 100, 6), case(1.0, 100, 100, 6)));
        assert!(fails(case(1.3, 201, 100, 6), case(1.0, 100, 100, 6)));
        assert!(fails(case(1.3, 150, 100, 6), case(1.0, 50, 100, 6)));
        assert!(!fails(case(1.3, 149, 100, 6), case(1.0, 50, 100, 6)));
        // Triangles: more than 2x, and 1,000 or more (a fine thread counts about 3,500 at 0.1 mm).
        assert!(!fails(case(1.0, 10, 10_000, 6), case(1.0, 10, 5_000, 6)));
        assert!(fails(case(1.0, 10, 10_001, 6), case(1.0, 10, 5_000, 6)));
        assert!(fails(case(1.0, 10, 1_999, 6), case(1.0, 10, 900, 6)));
        assert!(!fails(case(1.0, 10, 1_899, 6), case(1.0, 10, 900, 6)));
        // Faces: more than 2x, and 10 or more.
        assert!(fails(case(1.0, 10, 100, 16), case(1.0, 10, 100, 6)));
        assert!(!fails(case(1.0, 10, 100, 15), case(1.0, 10, 100, 6)));
        assert!(!fails(case(1.0, 10, 100, 12), case(1.0, 10, 100, 6)));
        // Warning: from 1.3x, with 0.25 s more.
        assert_eq!(cmp(&case(1.31, 10, 100, 6), &case(1.0, 10, 100, 6)).warns.len(), 1);
        assert!(cmp(&case(1.3, 10, 100, 6), &case(1.0, 10, 100, 6)).warns.is_empty());
        assert!(cmp(&case(0.39, 10, 100, 6), &case(0.15, 10, 100, 6)).warns.is_empty());
    }

    /// Main before this change has no `work` or `mesh` in its results: until it does, only times
    /// and faces are compared, and nothing fails for a field the base lacks.
    #[test]
    fn an_old_base_without_counts_or_meshes_compares_what_it_has() {
        let old = json!({"status": "pass", "seconds": 1.0, "measured": {"faces": 6}});
        let mut open = case(1.0, 100_000, 900_000, 6);
        open["mesh"]["open_edges"] = json!(7);
        assert_eq!(cmp(&open, &old), Finding { case: "a/x".into(), ratio: Some(1.0), ..Finding::default() });
        assert_eq!(cmp(&case(3.0, 10, 100, 6), &old).fails.len(), 1);
        assert_eq!(cmp(&case(1.0, 10, 100, 30), &old).fails, ["more faces: 30 vs 6"]);
        // A result with no time at all compares no time.
        let timeless = json!({"status": "pass"});
        assert!(cmp(&timeless, &old).fails.is_empty() && cmp(&old, &timeless).fails.is_empty());
    }

    /// A case that fails its checks on both builds still ran: its time and output compare.
    #[test]
    fn a_case_failing_its_checks_on_both_is_still_compared() {
        let mut base = case(1.0, 10, 100, 6);
        base["status"] = json!("fail");
        let mut pr = case(5.0, 10, 100, 6);
        pr["status"] = json!("fail");
        assert_eq!(cmp(&pr, &base).fails.len(), 1);
    }

    /// The message names the three spans that grew most, ties by name, and only kernel calls.
    #[test]
    fn the_busiest_spans_are_the_three_that_grew_most() {
        let base = json!({"work": {"spans": {"solidcore a": 10, "solidcore b": 10, "solidcore c": 10, "solidcore d": 10}}});
        let pr = json!({"work": {"spans": {"solidcore a": 50, "solidcore b": 90, "solidcore c": 50, "solidcore d": 11, "solidcore e": 5, "kernel x": 900}}});
        assert_eq!(busiest(&pr, &base), " (most: b 90 vs 10, a 50 vs 10, c 50 vs 10)");
        assert_eq!(busiest(&base, &base), "");
        assert_eq!(busiest(&json!({}), &base), "");
    }

    /// The list reads comments, blank lines, tabs and Windows line ends.
    #[test]
    fn the_accepted_list_reads_any_layout() {
        let list = "# c\r\n\r\n  ladder/a/b\t3x the reason, with words\r\n# another\nareas/x  1.5×  two  spaces\n";
        let got = accepted(list).unwrap();
        assert_eq!(got.get("ladder/a/b").map(String::as_str), Some("3x the reason, with words"));
        assert_eq!(got.get("areas/x").map(String::as_str), Some("1.5×  two  spaces"));
        assert_eq!(got.len(), 2);
        assert!(accepted("").unwrap().is_empty());
        assert!(new_acceptances("a/x 2x why\n", "a/x").is_err(), "a base list with a bad line is an error too");
    }

    /// The verdict's summary counts every kind once.
    #[test]
    fn the_verdict_counts_each_kind() {
        let fail = |c: &str| Finding { case: c.into(), fails: vec!["slower".into()], ..Finding::default() };
        let better = Finding { case: "a/b".into(), better: vec!["faster".into()], ..Finding::default() };
        let warn = Finding { case: "a/w".into(), warns: vec!["slower".into()], ..Finding::default() };
        let ok = BTreeMap::from([("a/ok".to_string(), "why".to_string())]);
        let (md, pass) = verdict("x", &[fail("a/f"), fail("a/ok"), better, warn], &ok, 9);
        assert!(!pass);
        assert!(md.contains("9 cases compared: 1 dramatically slower or worse, 1 accepted, 1 warnings, 1 better."), "{md}");
        assert!(md.contains("| a/b | better | faster |"), "{md}");
    }

    /// The CLI compared is the one Cargo reports building, wherever its target directory is.
    #[test]
    fn the_cli_is_the_one_cargo_reports_building() {
        // Cargo's messages: a library, a stray line, the CLI (where CARGO_TARGET_DIR put it), the end.
        let messages = [
            r#"{"reason":"compiler-artifact","target":{"name":"solidcore"},"executable":null}"#,
            "not json, a stray line",
            r#"{"reason":"compiler-artifact","target":{"name":"solidcraft-cli"},"executable":"/elsewhere/target/release/solidcraft-cli"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        assert_eq!(built_exe(&messages).as_deref(), Some("/elsewhere/target/release/solidcraft-cli"));
        // No CLI artifact (a build that made something else): no path, and `perf` says so.
        assert_eq!(built_exe(r#"{"reason":"build-finished","success":true}"#), None);
    }

    /// The CLI just built is the newer file: the linked one when its link worked, the one in
    /// `deps/` when a running process kept the old link (Windows), whichever exists otherwise.
    #[test]
    fn the_fresh_cli_is_the_newer_of_the_two() {
        let dir = std::env::temp_dir().join(format!("kernel-perf-exe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("deps")).unwrap();
        let suffix = std::env::consts::EXE_SUFFIX;
        let (linked, built) = (dir.join(format!("solidcraft-cli{suffix}")), dir.join("deps").join(format!("solidcraft_cli{suffix}")));
        let at = |p: &Path, secs: u64| {
            std::fs::write(p, b"x").unwrap();
            let t = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(secs);
            std::fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap();
        };
        // Nothing yet: the usual path, for cargo's error to name.
        assert_eq!(fresh_exe(&dir), linked.to_string_lossy());
        at(&built, 1_000);
        assert_eq!(fresh_exe(&dir), built.to_string_lossy());
        at(&linked, 2_000);
        assert_eq!(fresh_exe(&dir), linked.to_string_lossy());
        // The link kept an old build while the new one landed in deps/.
        at(&built, 3_000);
        assert_eq!(fresh_exe(&dir), built.to_string_lossy());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A slowdown says where its time went: the three spans whose own time grew most, by a
    /// millisecond or more, in seconds from one second.
    #[test]
    fn a_slowdown_says_where_its_time_went() {
        let mut base = case(1.0, 10, 100, 6);
        base["work"]["self_ms"] = json!({"solidcore smlib_loft": 800.0, "solidcore check": 100.0, "kernel mesh": 50.0, "doc evaluate": 5.0});
        let mut pr = case(20.5, 10, 100, 6);
        pr["work"]["self_ms"] = json!({"solidcore smlib_loft": 19_000.0, "solidcore check": 600.0, "kernel mesh": 50.5, "doc evaluate": 9.0, "solidcore new_step": 300.0});
        let f = cmp(&pr, &base);
        assert_eq!(
            f.fails,
            [
                "slower: 20.50 s vs 1.00 s (20.5×), fastest of 4 runs each; the time went to solidcore smlib_loft 19.0 s vs 800 ms, solidcore check 600 ms vs 100 ms, solidcore new_step 300 ms vs 0 ms"
            ]
        );
        // A warning says it too.
        pr["seconds"] = json!(1.5);
        assert!(cmp(&pr, &base).warns[0].contains("the time went to solidcore smlib_loft"));
        // A base without span times (a main from before them) is never compared as 0 ms: the
        // message gives where this build spent most instead.
        let old = json!({"status": "pass", "seconds": 1.0});
        pr["seconds"] = json!(20.5);
        assert_eq!(
            cmp(&pr, &old).fails,
            [
                "slower: 20.50 s vs 1.00 s (20.5×), fastest of 4 runs each; most of its time: solidcore smlib_loft 19.0 s, solidcore check 600 ms, solidcore new_step 300 ms (main recorded no span times)"
            ]
        );
        // Nothing recorded on this build either: no line about it at all.
        let bare = json!({"status": "pass", "seconds": 20.5});
        assert_eq!(cmp(&bare, &old).fails, ["slower: 20.50 s vs 1.00 s (20.5×), fastest of 4 runs each"]);
        // A span new on this build counts from 0 ms when the base did record its spans.
        assert!(cmp(&pr, &base).fails[0].contains("solidcore new_step 300 ms vs 0 ms"));
    }

    /// A failing case comes with the commands that show it locally, for its area or the ladder.
    #[test]
    fn a_failure_says_how_to_see_it_locally() {
        assert!(reproduce("ladder/04-spline-profiles/012-x").starts_with("cargo xtask perf --ladder "));
        let area = reproduce("fillets/1894-corner");
        assert!(area.starts_with("cargo xtask perf --area fillets "), "{area}");
        assert!(area.contains("kernel-cases tests/kernel-cases/fillets/1894-corner"), "{area}");
        let slow = Finding { case: "fillets/1894-corner".into(), fails: vec!["slower: 3.00 s vs 1.00 s (3.0×)".into()], ..Finding::default() };
        let (md, _) = verdict("fillets", std::slice::from_ref(&slow), &BTreeMap::new(), 1);
        assert!(md.contains("1. See it on your machine"), "{md}");
        assert!(md.contains("cargo xtask perf --area fillets"), "{md}");
        // An accepted failure needs no looking into.
        let ok = BTreeMap::from([("fillets/1894-corner".to_string(), "why".to_string())]);
        assert!(!verdict("fillets", std::slice::from_ref(&slow), &ok, 1).0.contains("See it on your machine"));
    }

    /// Each failure not accepted is one GitHub annotation line, its text escaped as GitHub needs.
    #[test]
    fn each_failure_is_one_annotation() {
        let slow = Finding { case: "a/x,y".into(), fails: vec!["slower: 3 s".into(), "100% more\ncalls".into()], ..Finding::default() };
        let quiet = Finding { case: "a/z".into(), warns: vec!["slower".into()], ..Finding::default() };
        let lines = annotations(&[slow, quiet], &BTreeMap::new());
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].starts_with("::error title=Speed and quality gate%3A a/x%2Cy::slower: 3 s; 100%25 more%0Acalls. This change makes"),
            "{}",
            lines[0]
        );
        assert!(lines[0].contains("ask a maintainer to accept it"), "{}", lines[0]);
        assert!(!lines[0].contains('\n'));
        let ok = BTreeMap::from([("a/x,y".to_string(), "why".to_string())]);
        let slow = Finding { case: "a/x,y".into(), fails: vec!["slower".into()], ..Finding::default() };
        assert!(annotations(&[slow], &ok).is_empty());
    }

    /// A failing verdict tells someone who does not know the gate why it fails, what their kind of
    /// failure means (and only theirs), and what to do, with the commands for their cases.
    #[test]
    fn a_failure_explains_itself_to_the_author() {
        let slow = Finding { case: "ladder/04-x/012-loft".into(), fails: vec!["slower: 3.00 s vs 1.00 s (3.0×)".into()], ..Finding::default() };
        let (md, pass) = verdict("the ladder", std::slice::from_ref(&slow), &BTreeMap::new(), 9);
        assert!(!pass);
        for part in [
            "**Why this fails.** This change makes 1 case dramatically",
            "not a slow or busy runner",
            "**What it means:**",
            "**slower**: the case takes more than 2× as long",
            "**What to do:**",
            "cargo xtask perf --ladder",
            "a maintainer decides",
            "`slowdown-accepted` label",
            // The author learns the block lifts on its own: a push that fixes it, or a maintainer's acceptance.
            "**When this check stops blocking your pull request.** Nobody has to unblock it by hand.",
            "the check passes on that push",
        ] {
            assert!(md.contains(part), "{part} missing from:\n{md}");
        }
        // Only the kinds this run has, in their own words.
        assert!(!md.contains("**mesh no longer closed**") && !md.contains("**more faces**"), "{md}");
        let open = Finding {
            case: "fillets/a".into(),
            fails: vec!["mesh no longer closed: 4 open, 0 over-shared edges (base: none)".into(), "1 body(ies) no longer mesh".into()],
            ..Finding::default()
        };
        let (md, _) = verdict("fillets", &[slow, open], &BTreeMap::new(), 9);
        assert!(md.contains("2 cases dramatically"), "{md}");
        assert!(md.contains("**mesh no longer closed**: the result now has holes") && md.contains("**no longer meshes**"), "{md}");
        assert!(md.contains("cargo xtask perf --area fillets") && md.contains("cargo xtask perf --ladder"), "{md}");
        // No placeholder is left unfilled in any meaning.
        for (_, m) in MEANINGS {
            let filled = explain(&[&Finding { case: "a/b".into(), fails: vec![m.to_string()], ..Finding::default() }], false);
            assert!(!filled.contains("{SLOW") && !filled.contains("_FACTOR}"), "{filled}");
        }
        // A needless acceptance says what to do too, and nothing about slowdowns.
        let ok = BTreeMap::from([("a/b".to_string(), "why".to_string())]);
        let (md, pass) = verdict("a", &[], &ok, 1);
        assert!(!pass && md.contains("**What to do:** remove that line") && !md.contains("**What it means:**"), "{md}");
        // A pass says nothing more than its count.
        let (md, pass) = verdict("a", &[], &BTreeMap::new(), 3);
        assert!(pass && !md.contains("Why"), "{md}");
    }

    /// A fix is never failed for doing more: a case that was refused or failed its checks on main
    /// and passes now is reported as better, whatever its time and output; one that breaks is the
    /// rig's own gate's. Neither asks for confirming runs.
    #[test]
    fn a_case_whose_status_changed_is_not_compared() {
        let mut refused = case(0.1, 5, 0, 0);
        refused["status"] = json!("fail");
        let builds = case(5.0, 500, 90_000, 50);
        let fixed = cmp(&builds, &refused);
        assert!(fixed.fails.is_empty() && fixed.warns.is_empty(), "{fixed:?}");
        assert_eq!(fixed.better, ["now passes its checks (main: fail)"]);
        assert!(!needs_confirming(&builds, &refused));
        // Broken by the change: the rig fails it; nothing is compared, and no confirming runs.
        let broke = cmp(&refused, &builds);
        assert_eq!(broke, Finding { case: "a/x".into(), ..Finding::default() });
        assert!(!needs_confirming(&refused, &builds));
        // Broken and slower (#25994: refused, and 6.4x slower to get there): a warning says both.
        let mut slow_refusal = case(22.7, 5, 0, 0);
        slow_refusal["status"] = json!("fail");
        let f = cmp(&slow_refusal, &case(3.5, 5, 100, 16));
        assert!(f.fails.is_empty(), "{f:?}");
        assert_eq!(f.warns.len(), 1);
        assert!(f.warns[0].starts_with("now fails its checks (main: pass), and slower: 22.70 s vs 3.50 s (6.5×)"), "{f:?}");
    }

    /// A mesh already open on main fails when its holes spread (2× and 10 more edges), not when
    /// they move; more bodies that no longer mesh fail; triangles of a body meshed only now do not.
    #[test]
    fn an_open_or_unmeshed_base_still_guards_its_mesh() {
        let with = |open: u64, unmeshed: u64, triangles: u64| {
            let mut r = case(1.0, 10, triangles, 6);
            r["mesh"]["open_edges"] = json!(open);
            r["mesh"]["unmeshed"] = json!(unmeshed);
            r
        };
        assert_eq!(cmp(&with(30, 0, 100), &with(4, 0, 100)).fails, ["mesh more open: 30 open, 0 over-shared edges (base: 4 open, 0 over-shared)"]);
        assert!(cmp(&with(13, 0, 100), &with(4, 0, 100)).fails.is_empty(), "below 10 more edges");
        assert!(cmp(&with(8, 0, 100), &with(4, 0, 100)).fails.is_empty(), "not past 2x");
        assert!(cmp(&with(4, 0, 100), &with(30, 0, 100)).fails.is_empty());
        assert_eq!(cmp(&with(0, 3, 100), &with(0, 1, 100)).fails, ["3 body(ies) no longer mesh (base: 1)"]);
        // The body that did not mesh on main meshes now: its triangles are not a denser mesh.
        let fixed = cmp(&with(0, 0, 90_000), &with(0, 1, 100));
        assert!(fixed.fails.is_empty(), "{fixed:?}");
        // The kinds of failure explain themselves.
        let f = Finding { case: "a/b".into(), fails: vec!["mesh more open: 30 open".into()], ..Finding::default() };
        assert!(explain(&[&f], false).contains("**mesh more open**: the result already had holes on main"));
    }

    /// A limit is a number of times, `x` or `×`, one or more; anything else is no limit.
    #[test]
    fn an_acceptance_limit_reads_only_a_factor() {
        assert_eq!(limit("3x the exact fit"), Some((3.0, "the exact fit")));
        assert_eq!(limit("1.5×  two words"), Some((1.5, "two words")));
        assert_eq!(limit("10X"), Some((10.0, "")));
        for bad in ["", "x why", "0.5x why", "-2x why", "infx why", "NaNx why", "3 why", "3xwhy", "three-x why", "the reason 3x"] {
            assert_eq!(limit(bad), None, "{bad}");
        }
    }

    /// An acceptance lets its case be as slow as its limit and no slower: past it, the case fails
    /// again, saying so, and the author is told how to see it.
    #[test]
    fn an_acceptance_covers_only_up_to_its_limit() {
        let slow = |ratio: f64| Finding { case: "a/x".into(), fails: vec!["slower".into()], ratio: Some(ratio), ..Finding::default() };
        let ok = BTreeMap::from([("a/x".to_string(), "4x the exact fit".to_string())]);
        assert!(verdict("a", &[slow(3.9)], &ok, 1).1);
        assert!(verdict("a", &[slow(4.0)], &ok, 1).1, "the limit itself is accepted");
        let (md, pass) = verdict("a", &[slow(40.0)], &ok, 1);
        assert!(!pass);
        assert!(md.contains("past its accepted limit of 4×"), "{md}");
        assert!(md.contains("1. See it on your machine"), "{md}");
        assert_eq!(annotations(&[slow(40.0)], &ok).len(), 1);
        assert!(annotations(&[slow(3.0)], &ok).is_empty());
        // A failure with no time to compare (a worse output) is covered by the line alone.
        let open = Finding { case: "a/x".into(), fails: vec!["mesh no longer closed".into()], ..Finding::default() };
        assert!(verdict("a", &[open], &ok, 1).1);
    }

    /// More kernel calls fail with a slowdown they prove real, and only warn when the case is not
    /// slower: a cheaper algorithm may make more, cheaper calls.
    #[test]
    fn more_calls_fail_only_with_a_slowdown() {
        let calls = |seconds: f64| cmp(&case(seconds, 500, 100, 6), &case(1.0, 100, 100, 6));
        assert_eq!(calls(1.0).fails, Vec::<String>::new());
        assert_eq!(calls(1.0).warns.len(), 1);
        assert!(calls(1.0).warns[0].ends_with(", but not slower"), "{:?}", calls(1.0).warns);
        assert!(calls(0.5).fails.is_empty(), "faster with more calls is no failure");
        // From the warning's factor on, the calls prove the slowdown: a failure.
        assert!(calls(1.3).fails.iter().any(|m| m.starts_with("more kernel calls")));
        // No time on one side: the calls alone decide.
        let mut timeless = case(1.0, 500, 100, 6);
        timeless.as_object_mut().unwrap().remove("seconds");
        assert!(cmp(&timeless, &case(1.0, 100, 100, 6)).fails.iter().any(|m| m.starts_with("more kernel calls")));
    }

    /// The rollout mode passes a failing verdict and says so; any other mode, or none, fails it.
    #[test]
    fn the_warning_only_rollout_reports_without_failing() {
        assert_eq!(enforce("ok".into(), true, Some("warn")), Ok("ok".into()));
        let warned = enforce("bad".into(), false, Some("warn")).unwrap();
        assert!(warned.ends_with("bad") && warned.contains("warning-only rollout"), "{warned}");
        assert_eq!(enforce("bad".into(), false, None), Err("bad".into()));
        let older = enforce("bad".into(), false, Some("older")).unwrap();
        assert!(older.ends_with("bad") && older.contains("Shown, not failed"), "{older}");
        assert_eq!(enforce("bad".into(), false, Some("fail")), Err("bad".into()));
        assert_eq!(enforce("bad".into(), false, Some("WARN ")), Err("bad".into()), "only the exact word");
    }

    /// A finding the check passes (`older`: compared with an older main run; `warn`: the rollout)
    /// is a yellow warning titled "(not blocking)" that says first why it does not block; only a
    /// blocking one is a red error saying the change is at fault (#28168: 9 pull requests were
    /// told in red that they made a case slower, for main's own accepted slowdown).
    #[test]
    fn a_finding_the_check_passes_is_a_warning_that_says_it_does_not_block() {
        let slow = || Finding { case: "fillets/2852".into(), fails: vec!["slower: 0.38 s vs 0.05 s (7.6×)".into()], ..Finding::default() };
        let older = annotations_as(&[slow()], &BTreeMap::new(), Some("older"));
        assert_eq!(older.len(), 1);
        assert!(
            older[0].starts_with(
                "::warning title=Speed and quality gate (not blocking)%3A fillets/2852::Not blocking: CI compared with an older main run"
            ),
            "the reason comes first: {}",
            older[0]
        );
        assert!(older[0].contains("Finding: slower: 0.38 s vs 0.05 s (7.6×). Before you push again"), "{}", older[0]);
        assert!(!older[0].contains("This change makes"), "{}", older[0]);
        let warn = annotations_as(&[slow()], &BTreeMap::new(), Some("warn"));
        assert!(warn[0].starts_with("::warning title=Speed and quality gate (not blocking)%3A"), "{}", warn[0]);
        assert!(warn[0].contains("::Not blocking yet"), "the reason comes first: {}", warn[0]);
        for mode in [None, Some("fail"), Some("WARN ")] {
            let blocked = annotations_as(&[slow()], &BTreeMap::new(), mode);
            assert!(blocked[0].starts_with("::error title=Speed and quality gate%3A fillets/2852::"), "{mode:?}: {}", blocked[0]);
            assert!(blocked[0].contains("This change makes the case dramatically slower"), "{}", blocked[0]);
        }
    }

    /// Every finding, blocking or not, tells the developer how to check it on their own machine
    /// before the next push: the annotation (what the pull request's page shows first) names the
    /// `cargo xtask perf` scope of its case, and the job summary's "What to do" asks for that run
    /// before a fix is pushed. Before, a developer who pushed again learned only from the next CI
    /// run, tens of minutes later, whether the fix worked.
    #[test]
    fn every_finding_says_how_to_check_it_locally_before_the_next_push() {
        let slow =
            |case: &str| Finding {
                case: case.into(), fails: vec!["slower: 4.03 s vs 0.55 s (7.4×)".into()], ratio: Some(7.4), ..Finding::default()
            };
        for mode in [None, Some("older"), Some("warn")] {
            for (case, scope) in [("sweeps/4683-cut", "--area sweeps"), ("ladder/07-fillets/012-variable", "--ladder")] {
                let line = annotations_as(&[slow(case)], &BTreeMap::new(), mode);
                let want = format!("Before you push again, check it on your machine: `cargo xtask perf {scope}`");
                assert!(line[0].contains(&want), "{mode:?} {case}: {}", line[0]);
                // the base it builds is the merge-base, not upstream/main's tip (CodeRabbit on #28191)
                assert!(line[0].contains("its merge-base with upstream/main"), "{mode:?} {case}: {}", line[0]);
                assert!(!line[0].contains("builds upstream/main"), "{mode:?} {case}: {}", line[0]);
            }
        }
        let none = BTreeMap::new();
        for blocking in [true, false] {
            let (md, _) = verdict_with("sweeps", &[slow("sweeps/4683-cut")], &none, 1, true, blocking);
            assert!(md.contains("cargo xtask perf --area sweeps"), "{md}");
            let asked = if blocking {
                md.contains("Before you push the fix, run step 1's `cargo xtask perf` on your machine")
            } else {
                md.contains("`cargo xtask perf` on your machine before you push the fix")
            };
            assert!(asked, "blocking {blocking}: {md}");
            assert!(!md.contains("builds upstream/main"), "blocking {blocking}: {md}");
        }
    }

    /// A report the check passes opens with why it does not block, and nowhere says FAIL, "Why
    /// this fails" or when it "stops blocking"; a blocking one keeps all three. The same report
    /// goes to the job summary (#28168: the note reached only the log).
    #[test]
    fn a_report_the_check_passes_starts_with_why_and_never_says_fail() {
        let slow =
            Finding { case: "fillets/2852".into(), fails: vec!["slower: 0.38 s vs 0.05 s (7.6×)".into()], ratio: Some(7.6), ..Finding::default() };
        let none = BTreeMap::new();
        for mode in ["older", "warn"] {
            assert!(!blocks(Some(mode)));
            let (md, pass) = verdict_with("fillets", std::slice::from_ref(&slow), &none, 1, true, false);
            assert!(!pass);
            let shown = enforce(md, pass, Some(mode)).expect("passes");
            assert!(shown.starts_with("_Shown, not failed: "), "{mode}: {shown}");
            for blocking_word in ["**FAIL**", "Why this fails", "stops blocking"] {
                assert!(!shown.contains(blocking_word), "{mode}: {blocking_word} in {shown}");
            }
            assert!(shown.contains("| fillets/2852 | shown (not blocking) |"), "{shown}");
            assert!(shown.contains("Nothing is required while this check does not block"), "{shown}");
            assert!(shown.contains("kernel-cases tests/kernel-cases/fillets/2852"), "the commands to see it stay: {shown}");
        }
        assert!(blocks(None) && blocks(Some("fail")));
        let (md, pass) = verdict_with("fillets", std::slice::from_ref(&slow), &none, 1, true, true);
        let failed = enforce(md, pass, None).expect_err("fails");
        for blocking_word in ["| fillets/2852 | **FAIL** |", "Why this fails", "stops blocking"] {
            assert!(failed.contains(blocking_word), "{blocking_word} missing: {failed}");
        }
    }

    /// An acceptance of a case that was not slower is required to go only when the check blocks:
    /// compared with an older main run, the list holds main's own later lines too, and those are
    /// not the author's to remove (CodeRabbit on #28191).
    #[test]
    fn an_unneeded_acceptance_is_required_to_go_only_when_the_check_blocks() {
        let fine = Finding { case: "fillets/2852".into(), ..Finding::default() };
        let listed = BTreeMap::from([("fillets/2852".to_string(), "15x why".to_string())]);
        let (shown, pass) = verdict_with("fillets", std::slice::from_ref(&fine), &listed, 1, true, false);
        assert!(!pass);
        assert!(shown.contains("| fillets/2852 | shown (not blocking) | listed in"), "{shown}");
        assert!(shown.contains("if your change added its line, remove it"), "{shown}");
        assert!(shown.contains("A line that main added is not yours to remove"), "{shown}");
        for blocking_word in ["**FAIL**", "Why this fails", "**What to do:** remove that line"] {
            assert!(!shown.contains(blocking_word), "{blocking_word} in {shown}");
        }
        let (blocked, _) = verdict_with("fillets", std::slice::from_ref(&fine), &listed, 1, true, true);
        assert!(blocked.contains("| fillets/2852 | **FAIL** | listed in"), "{blocked}");
        assert!(blocked.contains("**What to do:** remove that line"), "{blocked}");
    }

    #[test]
    fn the_plan_gives_its_shards() {
        assert_eq!(shards("shards=[\"booleans\", \"ladder\"]\nbuild=true\n").unwrap(), ["booleans", "ladder"]);
        assert!(shards("shards=[]\nbuild=false\n").unwrap().is_empty());
        assert!(shards("build=true\n").is_err());
    }

    #[test]
    fn the_same_build_finds_nothing() {
        let b = case(3.0, 500, 20_000, 40);
        assert_eq!(cmp(&b, &b), Finding { case: "a/x".into(), ratio: Some(1.0), ..Finding::default() });
        // Within the noise measured in phase 0 (up to 1.45× between two runs of one build).
        let noisy = case(3.0 * 1.29, 500, 20_000, 40);
        assert!(cmp(&noisy, &b).fails.is_empty() && cmp(&noisy, &b).warns.is_empty());
    }

    #[test]
    fn a_slowdown_fails_only_past_both_thresholds() {
        let base = case(1.0, 10, 100, 6);
        assert_eq!(cmp(&case(2.5, 10, 100, 6), &base).fails.len(), 1);
        // Over twice as slow, but less than SLOWDOWN_MIN_S more: a fast case's noise.
        assert!(cmp(&case(0.2, 10, 100, 6), &case(0.05, 10, 100, 6)).fails.is_empty());
        // At least 0.25 s more, but not twice: a warning from 1.3×, nothing below.
        let warn = cmp(&case(1.5, 10, 100, 6), &base);
        assert!(warn.fails.is_empty() && warn.warns.len() == 1, "{warn:?}");
        assert!(cmp(&case(1.25, 10, 100, 6), &base).warns.is_empty());
        // Exactly twice is not more than twice.
        assert!(cmp(&case(2.0, 10, 100, 6), &base).fails.is_empty());
    }

    /// Main's recorded results are found by `area/case`, for an area's case and a ladder
    /// section's alike, and a recorded run decides as a base build does, with this build's
    /// confirming runs only.
    #[test]
    fn mains_recorded_run_is_found_by_case_and_decides_with_this_builds_runs() {
        let recorded = json!([
            {"area": "01-primitives", "case": "001-box", "status": "pass", "seconds": 1.0},
            {"area": "booleans", "case": "1894-corner", "status": "pass", "seconds": 2.0},
            {"area": "broken"}
        ]);
        let of = recorded_by_case(&recorded);
        assert_eq!(of.len(), 2, "an entry without area and case is skipped");
        assert_eq!(recorded_for(&of, "ladder/01-primitives/001-box").map(|r| r["seconds"].clone()), Some(json!(1.0)));
        assert_eq!(recorded_for(&of, "booleans/1894-corner").map(|r| r["seconds"].clone()), Some(json!(2.0)));
        assert!(recorded_for(&of, "booleans/new-case").is_none());
        assert!(recorded_for(&of, "lonely").is_none());
        let (pr, base) = (case(3.0, 10, 100, 6), case(1.0, 10, 100, 6));
        // Slower on every run of this build: it fails, saying main's side was its recorded run.
        let real = compare_recorded("a/x", &pr, &base, &[3.0, 2.9, 3.1, 3.0]);
        assert_eq!(real.fails, ["slower: 2.90 s vs 1.00 s (2.9×), fastest of 4 runs here against main's recorded run"]);
        // The first run was disturbed: its fastest run is close to main's, so nothing fails.
        assert!(compare_recorded("a/x", &pr, &base, &[3.0, 1.1, 1.2, 1.05]).fails.is_empty());
        // Confirming runs missing: unproven, a warning.
        let partial = compare_recorded("a/x", &pr, &base, &[3.0, 2.9]);
        assert!(partial.fails.is_empty() && partial.warns[0].contains("not confirmed:"), "{partial:?}");
        // Exact signals need no confirming against a recorded run either.
        let mut opened = case(1.0, 10, 100, 6);
        opened["mesh"]["open_edges"] = json!(4);
        assert_eq!(compare_recorded("a/x", &opened, &base, &[1.0]).fails.len(), 1);
        // No time recorded on main: no time compared, the rest still is.
        assert!(compare_recorded("a/x", &pr, &json!({"status": "pass"}), &[3.0, 3.0, 3.0, 3.0]).fails.is_empty());
        // The author is told how main's side was measured.
        let f = Finding { case: "a/b".into(), fails: vec!["slower: 3 s".into()], ..Finding::default() };
        assert!(explain(&[&f], true).contains("compares with what main recorded for the same case on its own run"));
        assert!(explain(&[&f], false).contains("with main, on the same machine"));
    }

    /// `--base-results` gives main's side from its recorded run: it needs `--cli` and the base's
    /// accepted list, as `--base-cli` does. Both together are CI's comparison with an older main run.
    #[test]
    fn the_recorded_base_needs_this_build_and_the_bases_accepted_list() {
        let opts = |a: &[&str]| crate::kernel_cases::options(a, "x");
        assert!(opts(&["--base-results", "r.json", "--accepted-base", "/none"]).unwrap_err().contains("--cli"));
        assert!(opts(&["--cli", "a", "--base-results", "r.json"]).unwrap_err().contains("--accepted-base"));
        // Both: the recorded run picks the cases, the base build checks them (an older main run).
        let both = opts(&["--cli", "a", "--base-cli", "b", "--base-results", "r.json", "--accepted-base", "/none"]).unwrap();
        assert_eq!((both.base_cli.as_deref(), both.base_results.as_deref()), (Some("b"), Some(Path::new("r.json"))));
        let o = opts(&["--cli", "a", "--base-results", "r.json", "--accepted-base", "/none"]).unwrap();
        assert_eq!(o.base_results.as_deref(), Some(Path::new("r.json")));
    }

    #[test]
    fn confirming_runs_decide_with_the_fastest_of_each() {
        let (pr, base) = (case(3.0, 10, 100, 6), case(1.0, 10, 100, 6));
        assert!(needs_confirming(&pr, &base));
        // The first run was disturbed: the fastest runs are close, so nothing fails.
        let noise = compare("a/x", &pr, &base, &[3.0, 1.1, 1.2, 1.05], &[1.0, 1.0, 0.95, 1.1]);
        assert!(noise.fails.is_empty() && noise.warns.is_empty(), "{noise:?}");
        // Slower on every run: it fails, and says how it was measured.
        let real = compare("a/x", &pr, &base, &[3.0, 2.9, 3.1, 3.0], &[1.0, 1.0, 0.95, 1.1]);
        assert_eq!(real.fails, ["slower: 2.90 s vs 0.95 s (3.1×), fastest of 4 runs each"]);
        // A confirming run that crashed or ended otherwise gives no time (the gate drops it): with
        // runs missing on either build the slowdown is not proven, so it warns, saying so.
        for (pr_runs, base_runs) in
            [(&[3.0][..], &[1.0][..]), (&[3.0, 2.9][..], &[1.0, 1.0, 0.95, 1.1][..]), (&[3.0, 2.9, 3.1, 3.0][..], &[1.0, 1.0][..])]
        {
            let partial = compare("a/x", &pr, &base, pr_runs, base_runs);
            assert!(partial.fails.is_empty(), "{partial:?}");
            assert_eq!(partial.warns.len(), 1, "{partial:?}");
            assert!(partial.warns[0].contains("not confirmed:") && partial.warns[0].contains("of 4 runs on this build"), "{partial:?}");
        }
        // A confirming run counts only when it did the first run's work. A case failing its checks
        // on both builds: a rerun with the same failure counts; one that stopped early with a
        // command error (also `fail`, and quicker) does not, nor a crash or another refusal.
        let checks = json!({"status": "fail", "seconds": 3.0, "error": "faces: 46, expected 44"});
        let again = |extra: Value| {
            let mut r = checks.clone();
            r.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            r
        };
        assert_eq!(confirming_time(&again(json!({"seconds": 2.9})), &checks), Some(2.9));
        assert_eq!(confirming_time(&again(json!({"seconds": 0.05, "error": "extrude: profile not closed"})), &checks), None);
        assert_eq!(confirming_time(&again(json!({"seconds": 0.05, "status": "crash"})), &checks), None);
        assert_eq!(confirming_time(&again(json!({"refused_with": "Control Net doubles back"})), &checks), None);
        assert_eq!(confirming_time(&json!({"status": "pass", "seconds": 1.0}), &json!({"status": "pass", "seconds": 1.2})), Some(1.0));
        // Output failures are graded whatever the confirming runs did: they need no repeating.
        let mut opened = case(3.0, 10, 100, 6);
        opened["mesh"]["open_edges"] = json!(4);
        assert_eq!(compare("a/x", &opened, &base, &[3.0], &[1.0]).fails.len(), 1);
        assert!(!needs_confirming(&case(1.2, 10, 100, 6), &base));
        assert_eq!(fastest(&[2.0, f64::NAN, 1.5]), Some(1.5));
        assert_eq!(fastest(&[]), None);
    }

    #[test]
    fn more_kernel_calls_fail_with_where_they_are() {
        // Slower by the warning's factor too: the calls prove it is no noise.
        let base = case(0.01, 100, 100, 6);
        let mut pr = case(0.02, 400, 100, 6);
        pr["work"]["spans"] = json!({"solidcore smlib_boolean": 350, "solidcore check": 50, "kernel boolean": 3});
        let f = cmp(&pr, &base);
        assert_eq!(f.fails, ["more kernel calls: 400 vs 100 (most: smlib_boolean 350 vs 100, check 50 vs 0)"]);
        // Twice as many but fewer than WORK_MIN more: a small case's change, not a blow-up.
        assert!(cmp(&case(0.01, 30, 100, 6), &case(0.01, 10, 100, 6)).fails.is_empty());
        // No counts (a build without the profiler): nothing to compare.
        let mut bare = case(0.02, 400, 100, 6);
        bare["work"] = Value::Null;
        assert!(cmp(&bare, &base).fails.is_empty());
    }

    #[test]
    fn a_worse_output_fails() {
        let base = case(1.0, 10, 40_000, 46);
        // #25995: 46 → 129 faces, 41.6k → 649k triangles, the mesh open.
        let mut pr = case(1.0, 10, 649_000, 129);
        pr["mesh"]["open_edges"] = json!(4);
        pr["mesh"]["over_shared_edges"] = json!(26);
        let f = cmp(&pr, &base);
        assert_eq!(f.fails.len(), 3, "{f:?}");
        assert!(f.fails.iter().any(|m| m.starts_with("mesh no longer closed: 4 open, 26 over-shared")), "{f:?}");
        assert!(f.fails.iter().any(|m| m.starts_with("mesh denser: 649000")), "{f:?}");
        assert!(f.fails.iter().any(|m| m == "more faces: 129 vs 46"), "{f:?}");
        // A mesh that was open on the base too is not this change's.
        let mut open_base = base.clone();
        open_base["mesh"]["open_edges"] = json!(2);
        let mut open_pr = base.clone();
        open_pr["mesh"]["open_edges"] = json!(3);
        assert!(cmp(&open_pr, &open_base).fails.is_empty());
        let mut unmeshed = base.clone();
        unmeshed["mesh"]["unmeshed"] = json!(1);
        assert_eq!(cmp(&unmeshed, &base).fails, ["1 body(ies) no longer mesh"]);
    }

    #[test]
    fn better_results_are_reported_not_failed() {
        let f = cmp(&case(1.0, 10, 24_800, 8), &case(20.5, 10, 649_000, 129));
        assert!(f.fails.is_empty());
        assert_eq!(f.better.len(), 2, "{f:?}");
    }

    #[test]
    fn a_case_that_did_not_run_on_both_is_left_to_the_rig() {
        let base = case(1.0, 10, 100, 6);
        for status in ["crash", "hang", "unsupported"] {
            let mut pr = case(30.0, 9_000, 100_000, 600);
            pr["status"] = json!(status);
            assert_eq!(cmp(&pr, &base), Finding { case: "a/x".into(), ..Finding::default() });
            assert_eq!(cmp(&base, &pr), Finding { case: "a/x".into(), ..Finding::default() });
        }
    }

    #[test]
    fn the_accepted_list_needs_a_reason_each_and_counts_only_new_lines() {
        let list = "# header\nladder/06/018-x 3x the thread is now exact\n";
        assert_eq!(accepted(list).unwrap().get("ladder/06/018-x").map(String::as_str), Some("3x the thread is now exact"));
        assert!(accepted("a/x\n").unwrap_err().contains("needs a limit and a reason"));
        assert!(accepted("a/x the reason but no limit\n").unwrap_err().contains("needs a limit and a reason"));
        assert!(accepted("a/x 3x\n").unwrap_err().contains("gives no reason"));
        assert!(accepted("a/x 2x one\na/x 2x two\n").unwrap_err().contains("listed twice"));
        // A line the base has is history; a new case or a raised limit counts.
        assert!(new_acceptances(list, list).unwrap().is_empty());
        assert_eq!(new_acceptances(list, "").unwrap().len(), 1);
        assert_eq!(new_acceptances("a/x 40x same reason\n", "a/x 3x same reason\n").unwrap().len(), 1);
        // A reworded reason or a lower limit accepts nothing new (the PR checks agree: no label).
        assert!(new_acceptances("a/x 2x newer reason\n", "a/x 2x old reason\n").unwrap().is_empty());
        assert!(new_acceptances("a/x 2x lower\n", "a/x 3x higher\n").unwrap().is_empty());
    }

    #[test]
    fn an_acceptance_counts_in_the_run_of_its_case_and_must_name_a_case() {
        let accepted = BTreeMap::from([
            ("a/x".to_string(), "why".to_string()),
            ("b/y".to_string(), "why".to_string()),
            ("c/typo".to_string(), "why".to_string()),
        ]);
        let ran = BTreeSet::from(["a/x".to_string()]);
        let (here, unknown) = this_run(accepted, &ran, |c| c != "c/typo");
        assert_eq!(here.keys().collect::<Vec<_>>(), ["a/x"]);
        assert_eq!(unknown, ["c/typo"]);
    }

    #[test]
    fn the_base_build_needs_the_bases_accepted_list() {
        assert!(crate::kernel_cases::options(&["--cli", "a", "--base-cli", "b"], "x").unwrap_err().contains("--accepted-base"));
        assert!(crate::kernel_cases::options(&["--base-cli", "b", "--accepted-base", "/none"], "x").unwrap_err().contains("--cli"));
        let o = crate::kernel_cases::options(&["--cli", "a", "--base-cli", "b", "--accepted-base", "/none"], "x").unwrap();
        assert_eq!((o.base_cli.as_deref(), o.accepted_base.as_deref()), (Some("b"), Some("")));
    }

    #[test]
    fn the_verdict_fails_on_a_failure_not_accepted_and_on_a_needless_acceptance() {
        let slow = Finding { case: "a/x".into(), fails: vec!["slower: 3.00 s vs 1.00 s (3.0×)".into()], ..Finding::default() };
        let warn = Finding { case: "a/y".into(), warns: vec!["slower: 1.40 s vs 1.00 s (1.4×)".into()], ..Finding::default() };
        let quiet = Finding { case: "a/z".into(), ..Finding::default() };
        let (md, pass) = verdict("a", &[slow, warn, quiet], &BTreeMap::new(), 3);
        assert!(md.contains("### Speed and quality against main: a\n"), "{md}");
        assert!(!pass);
        assert!(md.contains("3 cases compared: 1 dramatically slower or worse, 0 accepted, 1 warnings, 0 better"), "{md}");
        assert!(md.contains("| a/x | **FAIL** | slower: 3.00 s vs 1.00 s (3.0×) |"), "{md}");
        assert!(md.contains("| a/y | warning |"), "{md}");
        assert!(!md.contains("a/z"), "{md}");
        assert!(md.contains(ACCEPTED), "the failure says how to accept it: {md}");
        let ok = BTreeMap::from([("a/x".to_string(), "exact threads".to_string())]);
        let slow = Finding { case: "a/x".into(), fails: vec!["slower".into()], ..Finding::default() };
        let (md, pass) = verdict("a", std::slice::from_ref(&slow), &ok, 1);
        assert!(pass, "{md}");
        assert!(md.contains("| a/x | accepted | slower (accepted: exact threads) |"), "{md}");
        let (md, pass) = verdict("a", &[Finding { case: "a/x".into(), ..Finding::default() }], &ok, 1);
        assert!(!pass);
        assert!(md.contains("not slower or worse: remove its line"), "{md}");
        let (md, pass) = verdict("a", &[], &BTreeMap::new(), 0);
        assert!(pass && !md.contains("| Case |"), "{md}");
    }

    /// A run's features as the CLI records them: (fingerprint, tag, digest) each, with this
    /// build's numbers.
    fn features(numbers: Value, list: &[(&str, Value, &str)]) -> Value {
        let features: Vec<Value> = list
            .iter()
            .enumerate()
            .map(|(k, (fp, tag, digest))| json!({"name": format!("F{}", k + 1), "fingerprint": fp, "results": tag, "digest": digest}))
            .collect();
        json!({"status": "pass", "features": features, "result_versions": numbers})
    }

    #[test]
    fn a_result_that_changes_needs_a_raised_number() {
        let one = json!({"make": 1, "boolean": 1, "blend": 1});
        let base = features(
            one.clone(),
            &[("a", json!({"make": 1}), "d1"), ("b", json!({"blend": 1, "boolean": 1}), "d2"), ("c", json!({"make": 1}), "d3")],
        );
        // The same bodies: nothing to say.
        assert_eq!(unversioned(&base, &base), None);
        // The fillet makes another result with the same inputs and numbers: it fails, naming its families.
        let changed = features(
            one.clone(),
            &[("a", json!({"make": 1}), "d1"), ("b", json!({"blend": 1, "boolean": 1}), "x2"), ("c", json!({"make": 1}), "x3")],
        );
        let m = unversioned(&changed, &base).expect("fails");
        assert!(
            m.contains("feature 2 (F2)") && m.contains("blend 1, boolean 1") && m.contains("blend or boolean") && m.contains("RESULT_VERSIONS"),
            "{m}"
        );
        assert!(cmp(&changed, &base).unversioned.is_some());
        // Its blend number raised: a saved model is evaluated again from it, so it and all after it pass.
        let raised = features(
            json!({"make": 1, "boolean": 1, "blend": 2}),
            &[("a", json!({"make": 1}), "d1"), ("b", json!({"blend": 2, "boolean": 1}), "x2"), ("c", json!({"make": 1}), "x3")],
        );
        assert_eq!(unversioned(&raised, &base), None);
        // Another fingerprint (the feature's inputs, or its code's salt): evaluated again too.
        let salted = features(
            one.clone(),
            &[("a", json!({"make": 1}), "d1"), ("b2", json!({"blend": 1, "boolean": 1}), "x2"), ("c2", json!({"make": 1}), "x3")],
        );
        assert_eq!(unversioned(&salted, &base), None);
        // A number raised before it covers it, but one raised only for a family it did not call does not.
        let first = features(
            json!({"make": 2, "boolean": 1, "blend": 1}),
            &[("a", json!({"make": 2}), "d1"), ("b", json!({"blend": 1, "boolean": 1}), "x2")],
        );
        assert_eq!(unversioned(&first, &base), None);
        let other = features(
            json!({"make": 1, "boolean": 1, "blend": 1, "split": 2}),
            &[("a", json!({"make": 1}), "d1"), ("b", json!({"blend": 1, "boolean": 1}), "x2")],
        );
        assert!(unversioned(&other, &base).is_some());
        // A feature main kept no tag for is evaluated again from there.
        let untagged = features(one.clone(), &[("a", Value::Null, "d1"), ("b", json!({"blend": 1, "boolean": 1}), "d2")]);
        assert_eq!(unversioned(&changed, &untagged), None);
        // A feature that calls no numbered family is the feature's own code: its fingerprint.
        let plain = features(one.clone(), &[("a", json!({}), "d1")]);
        let moved = features(one, &[("a", json!({}), "x1")]);
        assert!(unversioned(&moved, &plain).is_some_and(|m| m.contains("no numbered kernel family") && m.contains("fingerprint()")));
        // A main from before the check recorded no features: nothing is checked.
        assert_eq!(unversioned(&changed, &case(1.0, 1, 1, 1)), None);
    }

    #[test]
    fn a_result_number_failure_fails_the_verdict_whatever_is_accepted() {
        let f =
            Finding { case: "a/x".into(), unversioned: Some("result changed without a new result number: feature 2".into()), ..Finding::default() };
        let accepted: BTreeMap<String, String> = [("a/x".to_string(), "3x why".to_string())].into();
        let (md, pass) = verdict("a", std::slice::from_ref(&f), &accepted, 1);
        assert!(!pass && md.contains("**FAIL** | result changed without a new result number") && md.contains("RESULT_VERSIONS"), "{md}");
        assert!(md.contains("1 cases compared: 0 dramatically slower or worse, 1 with another result and no new result number"), "{md}");
        assert!(md.contains("**Why this case fails on its result number.**"), "{md}");
        let notes = annotations(std::slice::from_ref(&f), &BTreeMap::new());
        assert_eq!(notes.len(), 1);
        assert!(notes[0].starts_with("::error title=Result number%3A a/x::result changed"), "{}", notes[0]);
        // A slowdown on the same case still counts as one, and is not taken for accepted.
        let both = Finding { fails: vec!["slower".into()], ..f };
        let (md, pass) = verdict("a", std::slice::from_ref(&both), &BTreeMap::new(), 1);
        assert!(!pass && md.contains("1 dramatically slower or worse, 1 with another result and no new result number, 0 accepted"), "{md}");
    }
}
