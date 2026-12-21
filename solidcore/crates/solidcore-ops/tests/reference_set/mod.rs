// SPDX-License-Identifier: Apache-2.0
//! The reference set: kernel cases whose right answer is known without the kernel, graded
//! against it, every case at once on every thread (`crates/solidcore/tests/kernel_cases/README.md`,
//! "The reference set").
//!
//! A case is one of:
//! - a case of its own, `crates/solidcore/tests/reference_set/<family>/<case>.json`: calls in the
//!   corpus's form (no operand records: every body is made by a call), the expected values and
//!   their derivation;
//! - a corpus case, listed in `crates/solidcore/tests/reference_set/from_rig.txt`: an entry whose
//!   `expected.source` is `analytic`, graded against its `expected` (never its `rig` values,
//!   which are a kernel's output).
//!
//! Each case's distance from each target is measured: whether it built, the body, face, edge,
//! vertex and shell counts (how far outside the expected count or range), the volume's and the
//! area's relative error, validity (the kernel's full check, and one closed outward solid per
//! body where a solid is expected) and, where the case states the genus, the Euler-Poincaré
//! formula. A case passes when every target is met.
//!
//! `crates/solidcore/tests/reference_set_known_failing/<id>.json` lists the cases that miss a
//! target today, each with its distances. The test fails on a case not listed that misses a
//! target, on a listed case further from any target than its file says, on a listed case that
//! got closer (record the progress: `REFERENCE_SET_RECORD=1` rewrites the files) or passes (its
//! file goes), on a file whose case is gone, and when the whole set takes 60 s or more.
//!
//! Environment: `REFERENCE_SET_CASE` (a substring of the case's id: run only those, no time
//! limit, no list checks), `REFERENCE_SET_JOBS` (threads; all by default), `REFERENCE_SET_REPORT`
//! (a file for the table), `REFERENCE_SET_RECORD` (rewrite the known-failing files from this run).

use super::{records, replay, session, solidcraft_fixes, Slot, Stop, VOLUME_ACCURACY};
use serde_json::{json, Map, Value};
use solidcore_ops::CheckLevel;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// The whole set's time limit, wall clock, from the first case started to the last graded.
const LIMIT: Duration = Duration::from_secs(60);

/// The relative tolerance on a volume or an area where a case states none: the rig's.
const DEFAULT_REL: f64 = 1e-3;

/// How much a recorded continuous distance may grow before it is further: the measure's own
/// noise (an integration at relative accuracy 1e-9, on a result whose construction tolerance
/// is far coarser), not a loosening of the target.
const NOISE: f64 = 1e-3;

/// How much a continuous distance must shrink to count as progress to record: a tenth.
const PROGRESS: f64 = 0.9;

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../solidcore/tests")
}

fn cases_dir() -> PathBuf {
    data().join("reference_set")
}

fn known_failing_dir() -> PathBuf {
    data().join("reference_set_known_failing")
}

/// One case to run.
struct Case {
    /// `<family>/<case>` for a case of the set's own, `rig/<area>/<case>` for a corpus case.
    id: String,
    family: String,
    entry: Value,
    /// The corpus entry's path, for its operand records.
    path: PathBuf,
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for e in read {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

fn rel_id(root: &Path, p: &Path) -> String {
    p.strip_prefix(root)
        .unwrap()
        .with_extension("")
        .to_string_lossy()
        .replace('\\', "/")
}

/// The family a corpus area's cases count in.
fn rig_family(area: &str) -> String {
    match area {
        "shell" => "shells".to_owned(),
        a => a.split('/').next().unwrap_or(a).to_owned(),
    }
}

fn load() -> Vec<Case> {
    let mut out = Vec::new();
    let root = cases_dir();
    let mut files = Vec::new();
    json_files(&root, &mut files);
    files.sort();
    for p in files {
        let id = rel_id(&root, &p);
        let text = std::fs::read_to_string(&p).unwrap();
        let entry: Value =
            serde_json::from_str(&text).unwrap_or_else(|x| panic!("{}: {x}", p.display()));
        check_own_case(&id, &entry);
        out.push(Case {
            family: id.split('/').next().unwrap().to_owned(),
            id,
            entry,
            path: p,
        });
    }
    let corpus = super::corpus();
    let list = std::fs::read_to_string(root.join("from_rig.txt")).unwrap();
    for line in list.lines() {
        let line = line.split('#').next().unwrap().trim();
        if line.is_empty() {
            continue;
        }
        let p = corpus.join(format!("{line}.json"));
        let text = std::fs::read_to_string(&p)
            .unwrap_or_else(|x| panic!("from_rig.txt: {line}: {x}: delete its line"));
        let entry: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            entry["expected"]["source"].as_str(),
            Some("analytic"),
            "from_rig.txt: {line}: only cases whose expected values are worked out by hand"
        );
        let area = line.rsplit_once('/').unwrap().0;
        out.push(Case {
            id: format!("rig/{line}"),
            family: rig_family(area),
            entry,
            path: p,
        });
    }
    out
}

/// A case of the set's own says what it is, how its numbers were derived, and what to grade.
fn check_own_case(id: &str, e: &Value) {
    for k in ["what", "calls", "result", "expected"] {
        assert!(!e[k].is_null(), "reference_set/{id}: no `{k}`");
    }
    let derivation = e["derivation"].as_array().map_or(0, Vec::len);
    assert!(
        derivation > 0,
        "reference_set/{id}: no `derivation`: every expected value is worked out by hand"
    );
    assert!(
        e.get("bodies").is_none() && e.get("records").is_none(),
        "reference_set/{id}: a reference case makes its bodies with its calls"
    );
    let x = &e["expected"];
    let graded = ["volume_mm3", "area_mm2", "faces", "edges", "vertices"]
        .iter()
        .filter(|k| !x[**k].is_null())
        .count();
    assert!(
        graded >= 3,
        "reference_set/{id}: grade at least three of volume, area and the counts"
    );
}

// --- geometric picks -----------------------------------------------------------------------

/// A reference case names the edges an operation takes by a point on each, inside it (`{"through":
/// [p, …]}`: the one edge within 1e-6 mm of it), and the faces by a point inside each (`{"at":
/// [p, …]}`), never by record index (which is the kernel's order, not the case's). This takes them to the corpus's form, `{"kind",
/// "picked": [{"index"}]}`, through the first input's record; `None` for a call with neither.
pub(super) fn resolve_picks(c: &Value, ins: &mut [Slot]) -> Result<Option<Value>, Stop> {
    let Some(params) = c["params"].as_object() else {
        return Ok(None);
    };
    let geometric = |v: &Value| {
        v.get("picked").is_none() && (v.get("through").is_some() || v.get("at").is_some())
    };
    if !params.values().any(geometric) {
        return Ok(None);
    }
    let first = ins
        .first_mut()
        .ok_or_else(|| Stop::Fail("a geometric pick needs an input".to_owned()))?;
    if first.order.is_some() {
        return Err(Stop::Fail(
            "a geometric pick takes a body a call made, not an operand record".to_owned(),
        ));
    }
    let (record, order) = first
        .body
        .to_record()
        .map_err(|x| Stop::Fail(format!("pick: to_record: {x}")))?;
    let mut out = c.clone();
    for (key, v) in params {
        if !geometric(v) {
            continue;
        }
        let picked = if let Some(through) = v.get("through") {
            let mut picked = Vec::new();
            for p in through.as_array().into_iter().flatten() {
                let p = super::f64s::<3>(p).unwrap();
                let mut hits = Vec::new();
                for i in 0..record.edges.len() {
                    match first.body.edge_closest_point(&order, i, p) {
                        Ok(Some(c)) if c.distance <= 1e-6 => hits.push(i),
                        Ok(_) => {}
                        Err(x) => return Err(Stop::Fail(format!("pick {key}: edge {i}: {x}"))),
                    }
                }
                let [one] = hits.as_slice() else {
                    return Err(Stop::Fail(format!(
                        "pick {key}: {} edges pass through {p:?}, not one",
                        hits.len()
                    )));
                };
                picked.push(json!({"index": one}));
            }
            json!({"kind": "edge", "picked": picked})
        } else {
            let mut picked = Vec::new();
            for p in v["at"].as_array().into_iter().flatten() {
                let p = super::f64s::<3>(p).unwrap();
                match first.body.face_at(&order, p, 1e-6) {
                    Ok(Some(i)) => picked.push(json!({"index": i})),
                    Ok(None) => {
                        return Err(Stop::Fail(format!("pick {key}: no one face at {p:?}")));
                    }
                    Err(x) => return Err(Stop::Fail(format!("pick {key}: face_at: {x}"))),
                }
            }
            json!({"kind": "face", "picked": picked})
        };
        out["params"][key] = picked;
    }
    first.order = Some(order);
    Ok(Some(out))
}

// --- measuring and grading -----------------------------------------------------------------

/// What a run gives, as distances from each target: 0 where it is met. `built` is 1 where the
/// case refused or failed before its result; then nothing else is measured.
type Distance = BTreeMap<String, f64>;

struct Run {
    distance: Distance,
    /// What misses, in words.
    note: String,
    took: Duration,
}

/// How far `got` is outside `want`: a count or an inclusive `[min, max]`.
fn count_distance(got: usize, want: &Value) -> Option<f64> {
    let g = got as f64;
    if let Some(n) = want.as_u64() {
        return Some((g - n as f64).abs());
    }
    let [lo, hi] = super::f64s::<2>(want)?;
    Some(if g < lo {
        lo - g
    } else if g > hi {
        g - hi
    } else {
        0.0
    })
}

/// The relative error of a measure against a value or an inclusive range, and whether it is
/// within tolerance: relative `rel`, or absolute `abs` where the case gives one (a range is not
/// widened by either).
fn measure_distance(got: f64, want: &Value, rel: f64, abs: Option<f64>) -> Option<(f64, bool)> {
    if let Some(w) = want.as_f64() {
        let err = (got - w).abs() / w.abs().max(f64::MIN_POSITIVE);
        let ok = abs.map_or(err <= rel, |a| (got - w).abs() <= a);
        return Some((err, ok));
    }
    let [lo, hi] = super::f64s::<2>(want)?;
    let err = if got < lo {
        (lo - got) / lo.abs().max(f64::MIN_POSITIVE)
    } else if got > hi {
        (got - hi) / hi.abs().max(f64::MIN_POSITIVE)
    } else {
        0.0
    };
    Some((err, err == 0.0))
}

fn run_case(c: &Case) -> (Distance, String) {
    let e = &c.entry;
    let mut d = Distance::new();
    let mut notes = Vec::new();
    let result = match replay(e, || records(&c.path, e)) {
        Ok(Some(r)) => r,
        Ok(None) => {
            d.insert("built".into(), 1.0);
            return (d, "refused".to_owned());
        }
        Err(Stop::Fail(x) | Stop::Unsupported(x)) => {
            d.insert("built".into(), 1.0);
            return (d, x);
        }
    };
    d.insert("built".into(), 0.0);
    let x = &e["expected"];
    let solid = x["valid"].as_bool().unwrap_or(true);
    let (mut faces, mut edges, mut vertices, mut loops, mut shells) = (0, 0, 0, 0, 0);
    let (mut volume, mut area) = (Some(0.0), Some(0.0));
    let mut valid = true;
    for (i, s) in result.iter().enumerate() {
        match s.body.to_record() {
            Ok((r, _)) => {
                faces += r.faces.len();
                edges += r.edges.len();
                vertices += r.vertices.len();
                loops += r.faces.iter().map(|f| f.loops.len()).sum::<usize>();
                shells += r
                    .shells
                    .iter()
                    .filter(|s| matches!(s, solidcore_record::brep::Shell::Faces { .. }))
                    .count();
            }
            Err(x) => {
                valid = false;
                notes.push(format!("body {i}: to_record: {x}"));
            }
        }
        volume = match (volume, s.body.volume(VOLUME_ACCURACY)) {
            (Some(v), Ok(x)) => Some(v + x),
            _ => None,
        };
        area = match (area, s.body.area(VOLUME_ACCURACY)) {
            (Some(v), Ok(x)) => Some(v + x),
            _ => None,
        };
        match s.body.check(CheckLevel::All) {
            Ok(r) if r.is_valid() => {}
            Ok(r) => {
                valid = false;
                let first = r.text.lines().next().unwrap_or_default().to_owned();
                notes.push(format!("body {i}: check: {} failed: {first}", r.failures));
            }
            Err(x) => {
                valid = false;
                notes.push(format!("body {i}: check could not run: {x}"));
            }
        }
        if solid {
            if let Err(x) = s.body.check_solid() {
                valid = false;
                notes.push(format!("body {i}: not a closed outward solid: {x}"));
            }
        }
    }
    d.insert("valid".into(), if valid { 0.0 } else { 1.0 });
    let counts = [
        ("body_count", result.len()),
        ("faces", faces),
        ("edges", edges),
        ("vertices", vertices),
        ("shells", shells),
    ];
    for (k, got) in counts {
        if let Some(dist) = count_distance(got, &x[k]) {
            if dist > 0.0 {
                notes.push(format!("{k} {got} (want {})", x[k]));
            }
            d.insert(k.into(), dist);
        }
    }
    if let Some(g) = x["genus"].as_u64() {
        // V - E + F - (L - F) = 2 (S - G), each loop past a face's first a ring
        let lhs = vertices as i64 - edges as i64 + faces as i64 - (loops as i64 - faces as i64);
        let rhs = 2 * (shells as i64 - g as i64);
        d.insert("euler".into(), (lhs - rhs).unsigned_abs() as f64);
        if lhs != rhs {
            notes.push(format!(
                "Euler-Poincare: V - E + F - R = {lhs}, 2 (S - G) = {rhs}"
            ));
        }
    }
    let rel = x["tolerance"]["rel"].as_f64().unwrap_or(DEFAULT_REL);
    for (k, got) in [("volume_mm3", volume), ("area_mm2", area)] {
        if x[k].is_null() {
            continue;
        }
        let key = k.split('_').next().unwrap();
        let Some(g) = got else {
            d.insert(key.into(), f64::INFINITY);
            notes.push(format!("{key} not measured"));
            continue;
        };
        // an absolute tolerance is the volume's, as the rig grades it
        let abs = (k == "volume_mm3")
            .then(|| x["tolerance"]["abs_mm"].as_f64())
            .flatten();
        let (err, ok) = measure_distance(g, &x[k], rel, abs)
            .unwrap_or_else(|| panic!("{}: expected.{k} is neither a number nor a range", c.id));
        // a met target is at distance 0; a missed one at its relative error
        d.insert(key.into(), if ok { 0.0 } else { err });
        if !ok {
            notes.push(format!("{key} {g} (want {}, off {err:.3e})", x[k]));
        }
    }
    (d, notes.join("; "))
}

fn passes(d: &Distance) -> bool {
    d.values().all(|&v| v == 0.0)
}

/// A recorded distance, as its file writes it (`null`: not measured).
fn recorded(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::INFINITY)
}

/// How a run compares with its case's file: targets further away, and targets closer.
fn compare(now: &Distance, listed: &Map<String, Value>) -> (Vec<String>, Vec<String>) {
    let (mut further, mut closer) = (Vec::new(), Vec::new());
    let built_now = now.get("built") == Some(&0.0);
    let built_then = listed.get("built").map(recorded) == Some(0.0);
    if built_then && !built_now {
        further.push("built: refused now".to_owned());
        return (further, closer);
    }
    if built_now && !built_then {
        closer.push("built: builds now".to_owned());
        return (further, closer);
    }
    for (k, &v) in now {
        let then = listed.get(k).map_or(f64::INFINITY, recorded);
        let counted = !matches!(k.as_str(), "volume" | "area");
        if counted {
            if v > then {
                further.push(format!("{k}: {then} -> {v}"));
            } else if v < then {
                closer.push(format!("{k}: {then} -> {v}"));
            }
        } else if v > then * (1.0 + NOISE) + 1e-12 {
            further.push(format!("{k}: {then:.3e} -> {v:.3e}"));
        } else if v < then * PROGRESS {
            closer.push(format!("{k}: {then:.3e} -> {v:.3e}"));
        }
    }
    (further, closer)
}

fn known_failing() -> BTreeMap<String, Value> {
    let root = known_failing_dir();
    let mut files = Vec::new();
    json_files(&root, &mut files);
    files
        .into_iter()
        .map(|p| {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap())
                .unwrap_or_else(|x| panic!("{}: {x}", p.display()));
            assert!(
                v["why"].as_str().is_some_and(|w| !w.is_empty()) && v["distance"].is_object(),
                "{}: needs `why` and `distance`",
                p.display()
            );
            (rel_id(&root, &p), v)
        })
        .collect()
}

fn distance_json(d: &Distance) -> Value {
    Value::Object(
        d.iter()
            .map(|(k, &v)| {
                (
                    k.clone(),
                    if v.is_finite() { json!(v) } else { Value::Null },
                )
            })
            .collect(),
    )
}

/// Runs every case on `jobs` threads; returns each case's run, in the cases' order, or `None`
/// for one still running when `deadline` passed.
fn run_all(cases: &Arc<Vec<Case>>, jobs: usize, deadline: Option<Instant>) -> Vec<Option<Run>> {
    let next = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel();
    let fixes = session::fixes();
    for _ in 0..jobs {
        let (cases, next, tx, fixes) = (
            Arc::clone(cases),
            Arc::clone(&next),
            tx.clone(),
            fixes.clone(),
        );
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(move || {
                session::set_thread_fixes(fixes).unwrap();
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(c) = cases.get(i) else { break };
                    let started = Instant::now();
                    let (distance, note) =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_case(c)))
                            .unwrap_or_else(|_| {
                                (
                                    Distance::from([("built".to_owned(), 1.0)]),
                                    "panicked".to_owned(),
                                )
                            });
                    let took = started.elapsed();
                    if tx
                        .send((
                            i,
                            Run {
                                distance,
                                note,
                                took,
                            },
                        ))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .unwrap();
    }
    drop(tx);
    let mut out: Vec<Option<Run>> = (0..cases.len()).map(|_| None).collect();
    loop {
        let r = match deadline {
            Some(d) => rx.recv_timeout(d.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        match r {
            Ok((i, run)) => out[i] = Some(run),
            Err(_) => break,
        }
    }
    out
}

#[test]
#[ignore = "the reference set runs as its own CI step: run it with --ignored"]
fn reference_set() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let only = std::env::var("REFERENCE_SET_CASE").ok();
    let mut cases = load();
    let total = cases.len();
    if let Some(o) = &only {
        cases.retain(|c| c.id.contains(o.as_str()));
    }
    let listed = known_failing();
    if only.is_none() {
        let ids: std::collections::BTreeSet<_> = cases.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids.len(), cases.len(), "a case is in the set twice");
        for k in listed.keys() {
            assert!(
                ids.contains(k.as_str()),
                "reference_set_known_failing/{k}.json lists a case the set does not have: delete it"
            );
        }
    }
    let jobs = std::env::var("REFERENCE_SET_JOBS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&n: &usize| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from));
    let cases = Arc::new(cases);
    let started = Instant::now();
    let deadline = only.is_none().then(|| started + LIMIT);
    let runs = run_all(&cases, jobs, deadline);
    let wall = started.elapsed();

    // grade against the list
    let mut table: BTreeMap<String, [usize; 3]> = BTreeMap::new(); // pass, known failing, failing
    let mut problems = Vec::new();
    let mut progress = Vec::new();
    let mut unfinished = Vec::new();
    let mut busy = Duration::ZERO;
    let mut slowest: Vec<(Duration, &str)> = Vec::new();
    for (c, run) in cases.iter().zip(&runs) {
        let row = table.entry(c.family.clone()).or_default();
        let Some(run) = run else {
            unfinished.push(c.id.as_str());
            row[2] += 1;
            continue;
        };
        busy += run.took;
        slowest.push((run.took, c.id.as_str()));
        let listed = listed.get(&c.id);
        match (passes(&run.distance), listed) {
            (true, None) => row[0] += 1,
            (true, Some(_)) => {
                row[0] += 1;
                progress.push(format!(
                    "{}: passes now: delete its known-failing file",
                    c.id
                ));
            }
            (false, None) => {
                row[2] += 1;
                problems.push(format!("{}: misses: {}", c.id, run.note));
            }
            (false, Some(l)) => {
                row[1] += 1;
                let (further, closer) = compare(&run.distance, l["distance"].as_object().unwrap());
                if !further.is_empty() {
                    problems.push(format!(
                        "{}: further from its targets ({}): {}",
                        c.id,
                        further.join(", "),
                        run.note
                    ));
                } else if !closer.is_empty() {
                    progress.push(format!("{}: closer ({})", c.id, closer.join(", ")));
                }
            }
        }
    }
    slowest.sort_by_key(|&(t, _)| std::cmp::Reverse(t));
    let mut report = String::new();
    let _ = writeln!(
        report,
        "Reference set: {} of {total} cases, {jobs} threads, {:.1} s wall ({:.1} s of cases)\n",
        cases.len(),
        wall.as_secs_f64(),
        busy.as_secs_f64()
    );
    let _ = writeln!(
        report,
        "| family | cases | pass | known failing | failing |"
    );
    let _ = writeln!(report, "|---|---|---|---|---|");
    let mut sums = [0; 3];
    for (f, r) in &table {
        let _ = writeln!(
            report,
            "| {f} | {} | {} | {} | {} |",
            r.iter().sum::<usize>(),
            r[0],
            r[1],
            r[2]
        );
        for (s, x) in sums.iter_mut().zip(r) {
            *s += x;
        }
    }
    let _ = writeln!(
        report,
        "| all | {} | {} | {} | {} |\n",
        sums.iter().sum::<usize>(),
        sums[0],
        sums[1],
        sums[2]
    );
    let _ = writeln!(
        report,
        "Slowest (the ten slowest, and every case of 1 s or more):"
    );
    for (t, id) in slowest
        .iter()
        .enumerate()
        .take_while(|(i, (t, _))| *i < 10 || t.as_secs_f64() >= 1.0)
        .map(|(_, x)| x)
    {
        let _ = writeln!(report, "- {id}: {:.2} s", t.as_secs_f64());
    }
    for (title, list) in [("Failing", &problems), ("Progress to record", &progress)] {
        if !list.is_empty() {
            let _ = writeln!(report, "\n{title}:");
            for p in list {
                let _ = writeln!(report, "- {p}");
            }
        }
    }
    let mut off = String::new();
    for (c, run) in cases.iter().zip(&runs) {
        if let Some(run) = run.as_ref().filter(|r| !passes(&r.distance)) {
            let _ = writeln!(
                off,
                "- {} {} {}",
                c.id,
                distance_json(&run.distance),
                run.note
            );
        }
    }
    if !off.is_empty() {
        let _ = write!(
            report,
            "\nDistances of the cases that miss a target:\n{off}"
        );
    }
    if !unfinished.is_empty() {
        let _ = writeln!(
            report,
            "\nStill running at {} s: {}",
            LIMIT.as_secs(),
            unfinished.join(", ")
        );
    }
    println!("{report}");
    if let Ok(p) = std::env::var("REFERENCE_SET_REPORT") {
        std::fs::write(p, &report).unwrap();
    }

    if std::env::var_os("REFERENCE_SET_RECORD").is_some() {
        let root = known_failing_dir();
        for (c, run) in cases.iter().zip(&runs) {
            let Some(run) = run else { continue };
            let file = root.join(format!("{}.json", c.id));
            if passes(&run.distance) {
                if file.exists() {
                    std::fs::remove_file(&file).unwrap();
                }
                continue;
            }
            let why = listed
                .get(&c.id)
                .and_then(|l| l["why"].as_str())
                .map_or_else(|| run.note.clone(), str::to_owned);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let v = json!({"why": why, "distance": distance_json(&run.distance)});
            std::fs::write(&file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
        }
        return;
    }
    assert!(
        unfinished.is_empty(),
        "the reference set took {} s or more: {} cases still running",
        LIMIT.as_secs(),
        unfinished.len()
    );
    assert!(
        only.is_some() || wall < LIMIT,
        "the reference set took {:.1} s, the limit is {} s",
        wall.as_secs_f64(),
        LIMIT.as_secs()
    );
    assert!(
        problems.is_empty() && (only.is_some() || progress.is_empty()),
        "{} failing, {} with progress to record (REFERENCE_SET_RECORD=1 rewrites the known-failing files)",
        problems.len(),
        progress.len()
    );
}
