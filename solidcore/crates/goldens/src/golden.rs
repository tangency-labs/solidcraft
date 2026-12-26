//! Goldens: every case's expected output, committed as `expected/<unit>.jsonl`, and the check
//! of a run against it.
//!
//! A golden records what solidcore produced when it was blessed. It proves a result is
//! unchanged, not that it is correct: correctness is proved by closed forms, geometric checks
//! and invariants. So a golden keeps only what a regression shows in: the case's status and a
//! few measures of each output, each with a stated tolerance. A change to a golden is made with
//! `--bless` and justified in its pull request.
//!
//! File format 2, one JSON object per line, sorted by case name:
//! * line 1: `{"unit": <id>, "format": 2}`;
//! * then one line per case: `{"case", "input_hash", "error", "deferred", "rejected",
//!   "values", "ints", "topology"}`, each field only when it has something to say. The
//!   status is `error` (the operation failed, with its normalised code), `deferred` (the port
//!   reached unported code), `rejected` (the fixture was refused before the operation ran,
//!   with its exact reason, an empty string included) or none of them (the case built).
//!   `input_hash` is a fingerprint of the case's inputs, with the repository root taken off
//!   their file paths so it is the same on every machine.
//! * `values`: a float array of at most [`FULL`] entries is stored in full, each entry
//!   rounded to [`DIGITS`] significant digits. A longer one is stored as its length and
//!   measures, `{"n": n, "m": [sum, abs, moment, log, min, max]}`: `sum` = Σ x, `abs` = Σ |x|,
//!   `moment` = Σ (j + 1) x / n (so a reversal shows), `log` = Σ ln(1 + |x| / s) with `s` the
//!   power of two at or below `1e-9` of the median magnitude (so a small entry among large
//!   ones, such as an edge tolerance among coordinates, still shows), and the smallest and
//!   largest entry. Non-finite floats are written as the strings `"NaN"`, `"inf"`, `"-inf"`.
//! * `ints`: an integer array of at most [`FULL`] entries is stored in full; a longer one as
//!   `{"n", "sum", "moment"}` with `moment` = Σ (j + 1) x (wrapping).
//! * `topology`: the count of each entity list, and `[rows, links]` of each adjacency list.
//!
//! Comparison ([`diff`]): the status, deferrals, rejection reasons, integers, topology counts,
//! the key sets and every array length agree exactly, so built → refused, refused → built, a
//! changed refusal code or a count that moves always fails. Floats agree under [`TOL`]:
//! * an entry stored in full: `a == b`, both NaN, or `|a - b| <= TOL * max(|a|, |b|)` plus
//!   `TOL` times the array's median magnitude (so a near-zero entry computed beside large
//!   ones, such as a centroid coordinate of a symmetric body beside its volume, may move by
//!   rounding; a scalar is plain relative) plus the unit's documented absolute floor for
//!   that key (`abs_floors()`);
//! * `sum`, `abs`, `moment`: within `TOL` of the larger `abs` (plus the floor times `n`);
//!   `min`, `max`: within `TOL` of the largest of the four magnitudes (plus the floor);
//!   `log`: within `TOL * n`, an average relative move of `TOL` per entry.
//!
//! A case in the golden that the run does not produce, or a case the run produces that the
//! golden lacks, fails. A case whose inputs changed (its `input_hash`) fails as not comparable.
//!
//! Known failures: a case whose result is wrong today is listed in `known_failing.json` in the
//! goldens directory, `{"<unit>": {"<case>": "<issue>: <what is wrong>"}}`, instead of being
//! blessed. A listed case still runs (a harness error or panic still fails), has no golden
//! line, and is counted as known failing. The fix removes its entry and blesses the correct
//! result. A listed case that has a golden line, or that the run does not produce, fails.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use solidcore::math::det;

use crate::case::CaseContext;
use crate::compare::{floor_of, AbsFloor};
use crate::json::{num, num_of};
use crate::output::Output;
use crate::runner::{each_rust_output, RunOptions, UnitDiff};
use crate::HarnessError;

/// The longest array stored in full.
pub const FULL: usize = 16;

/// Entries per block of the format-1 goldens' long arrays. Format 2 stores no blocks; the
/// constant stays for the certificate tests that replay format-1 rows.
pub const BLOCK: usize = 256;

/// Version of the file format above.
pub const FORMAT: u64 = 2;

/// Relative tolerance of every float measure.
///
/// Why `1e-6`: a thousand times the old per-entry `1e-9`, wide enough that most rounding-sized
/// moves (another machine, another case order, a reordered sum) pass, and narrow enough that
/// the regressions the goldens have caught (a status or a count that moves, an edge tolerance
/// that doubles) still fail. Never loosen it to make a case pass.
pub const TOL: f64 = 1e-6;

/// Significant digits a stored float keeps: rounding at `5e-9` relative moves no measure by
/// more than a two-hundredth of [`TOL`].
pub const DIGITS: usize = 8;

/// Differences described per case (all are counted).
const MAX_DETAILS: usize = 8;

/// The goldens directory: `crates/goldens/expected`.
pub fn default_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("expected")
}

/// Rows whose values are proved right (a certificate or a closed form), kept for the tests
/// that check a computation against them: `crates/goldens/certified/<unit>.jsonl`, in the
/// golden line format. Never re-blessed: a test failing on one is a wrong result or a wrong
/// proof.
pub fn certified_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("certified")
}

/// The golden file of `unit` in `dir`.
pub fn path_of(dir: &Path, unit: &str) -> PathBuf {
    dir.join(format!("{unit}.jsonl"))
}

/// `x` rounded to [`DIGITS`] significant digits (non-finite values unchanged).
fn rounded(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 {
        return x;
    }
    format!("{x:.prec$e}", prec = DIGITS - 1)
        .parse()
        .unwrap_or(x)
}

/// The stored number of `x`: rounded, or a non-finite string.
fn stored(x: f64) -> Value {
    num(rounded(x))
}

/// The scale `s` of the `log` measure: the power of two at or below `1e-9` of the median
/// magnitude of the finite non-zero entries (the median, so that a few sentinels such as
/// `1e20` for "unbounded" do not hide everything else), so that it moves only when that
/// median crosses a power of two.
fn log_scale(xs: &[f64]) -> f64 {
    let mut mags: Vec<f64> = xs
        .iter()
        .map(|x| x.abs())
        .filter(|m| m.is_finite() && *m > 0.0)
        .collect();
    mags.sort_by(f64::total_cmp);
    let median = mags.get(mags.len() / 2).copied().unwrap_or(0.0);
    let target = 1e-9 * median;
    if !(target.is_finite() && target > f64::MIN_POSITIVE) {
        return f64::MIN_POSITIVE;
    }
    det::exp2(det::log2(target).floor()).max(f64::MIN_POSITIVE)
}

/// A stored float array: in full up to [`FULL`] entries, else its measures.
fn floats(xs: &[f64]) -> Value {
    if xs.len() <= FULL {
        return Value::Array(xs.iter().map(|&x| stored(x)).collect());
    }
    let n = xs.len();
    let (mut sum, mut abs, mut moment) = (0.0f64, 0.0f64, 0.0f64);
    let (mut min, mut max) = (f64::INFINITY, f64::NEG_INFINITY);
    for (j, &x) in xs.iter().enumerate() {
        sum += x;
        abs += x.abs();
        moment += (j as f64 + 1.0) * x;
        min = min.min(x);
        max = max.max(x);
    }
    let s = log_scale(xs);
    let log: f64 = xs.iter().map(|x| det::ln_1p(x.abs() / s)).sum();
    let m = [sum, abs, moment / n as f64, log, min, max];
    json!({"n": n, "m": m.iter().map(|&x| stored(x)).collect::<Vec<_>>()})
}

/// A stored integer array: in full up to [`FULL`] entries, else `{"n", "sum", "moment"}`.
fn ints(xs: &[i64]) -> Value {
    if xs.len() <= FULL {
        return json!(xs);
    }
    let (mut sum, mut moment) = (0i64, 0i64);
    for (j, &x) in xs.iter().enumerate() {
        sum = sum.wrapping_add(x);
        moment = moment.wrapping_add((j as i64 + 1).wrapping_mul(x));
    }
    json!({"n": xs.len(), "sum": sum, "moment": moment})
}

/// One case's golden line.
pub fn encode(case: &str, out: &Output) -> Value {
    let mut line = Map::from_iter([("case".into(), json!(case))]);
    if let Some(e) = &out.error {
        line.insert("error".into(), json!(e));
    }
    if let Some(d) = &out.deferred {
        line.insert(
            "deferred".into(),
            json!({"unit": d.unit, "symbol": d.symbol}),
        );
    }
    if let Some(reason) = &out.rejected {
        line.insert("rejected".into(), Value::String(reason.clone()));
    }
    if !out.values.is_empty() {
        let values: Map<String, Value> = out
            .values
            .iter()
            .map(|(k, v)| (k.clone(), floats(v)))
            .collect();
        line.insert("values".into(), Value::Object(values));
    }
    if !out.ints.is_empty() {
        let int_map: Map<String, Value> =
            out.ints.iter().map(|(k, v)| (k.clone(), ints(v))).collect();
        line.insert("ints".into(), Value::Object(int_map));
    }
    if let Some(t) = &out.topology {
        let entities: Map<String, Value> = t
            .entities
            .iter()
            .map(|(k, v)| (k.clone(), json!(v.len())))
            .collect();
        let adjacency: Map<String, Value> = t
            .adjacency
            .iter()
            .map(|(k, rows)| {
                let links: usize = rows.iter().map(Vec::len).sum();
                (k.clone(), json!([rows.len(), links]))
            })
            .collect();
        line.insert(
            "topology".into(),
            json!({"entities": entities, "adjacency": adjacency}),
        );
    }
    Value::Object(line)
}

/// Whether the float array `now` agrees with `golden` under the rule a stored short array is
/// checked by: same length, and each entry within [`TOL`] of the larger magnitude plus
/// [`TOL`] times the larger median magnitude. For certificate tests that read a golden's
/// stored values beside the values they compute.
pub fn floats_agree(golden: &[f64], now: &[f64]) -> bool {
    let g: Vec<Value> = golden.iter().map(|&x| stored(x)).collect();
    let n: Vec<Value> = now.iter().map(|&x| stored(x)).collect();
    let typical = TOL * median_magnitude(&g).max(median_magnitude(&n));
    golden.len() == now.len()
        && golden
            .iter()
            .zip(now)
            .all(|(&x, &y)| close(x, y, x.abs().max(y.abs()), typical))
}

/// A golden file: its cases by name.
pub type Golden = BTreeMap<String, Value>;

/// Reads `unit`'s golden from `dir`; a missing file is an empty golden.
pub fn read(dir: &Path, unit: &str) -> Result<Golden, HarnessError> {
    let path = path_of(dir, unit);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Golden::new()),
        Err(e) => return Err(HarnessError(format!("{}: {e}", path.display()))),
    };
    let mut lines = text.lines();
    let header: Value = serde_json::from_str(lines.next().unwrap_or("{}"))
        .map_err(|e| HarnessError(format!("{}: header: {e}", path.display())))?;
    if header.get("unit").and_then(Value::as_str) != Some(unit)
        || header.get("format").and_then(Value::as_u64) != Some(FORMAT)
    {
        return Err(HarnessError(format!(
            "{}: header is not {{\"unit\": \"{unit}\", \"format\": {FORMAT}}}",
            path.display()
        )));
    }
    let mut golden = Golden::new();
    for (i, line) in lines.enumerate() {
        let v: Value = serde_json::from_str(line)
            .map_err(|e| HarnessError(format!("{}:{}: {e}", path.display(), i + 2)))?;
        let name = v
            .get("case")
            .and_then(Value::as_str)
            .ok_or_else(|| HarnessError(format!("{}:{}: no case name", path.display(), i + 2)))?
            .to_string();
        if golden.insert(name.clone(), v).is_some() {
            return Err(HarnessError(format!(
                "{}: case `{name}` appears twice",
                path.display()
            )));
        }
    }
    Ok(golden)
}

/// Known failures of one unit: case name to the issue and what is wrong.
pub type KnownFailing = BTreeMap<String, String>;

/// The file in a goldens directory that lists the known failures.
pub const KNOWN_FAILING: &str = "known_failing.json";

/// Reads the known failures listed for `unit` in `dir`; a missing file lists none.
pub fn known_failing(dir: &Path, unit: &str) -> Result<KnownFailing, HarnessError> {
    let path = dir.join(KNOWN_FAILING);
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(KnownFailing::new()),
        Err(e) => return Err(HarnessError(format!("{}: {e}", path.display()))),
    };
    let all: BTreeMap<String, KnownFailing> = serde_json::from_str(&text)
        .map_err(|e| HarnessError(format!("{}: {e}", path.display())))?;
    Ok(all.get(unit).cloned().unwrap_or_default())
}

/// Writes `unit`'s golden to `dir`, one case per line, sorted.
pub fn write(dir: &Path, unit: &str, golden: &Golden) -> Result<PathBuf, HarnessError> {
    let path = path_of(dir, unit);
    let mut body = json!({"unit": unit, "format": FORMAT}).to_string();
    body.push('\n');
    for line in golden.values() {
        body.push_str(&line.to_string());
        body.push('\n');
    }
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, body))
        .map_err(|e| HarnessError(format!("{}: {e}", path.display())))?;
    Ok(path)
}

/// How one case differs from its golden.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Change {
    /// Differences counted (at most [`MAX_DETAILS`] are kept in `details`).
    pub count: usize,
    /// `field: golden -> now`, one per recorded difference.
    pub details: Vec<String>,
}

/// Whether `a` and `b` agree within `tol * scale + pad`; non-finite values agree only when
/// equal (both NaN counts as equal).
fn close(a: f64, b: f64, scale: f64, pad: f64) -> bool {
    if a == b || (a.is_nan() && b.is_nan()) {
        return true;
    }
    if !(a.is_finite() && b.is_finite()) {
        return false;
    }
    (a - b).abs() <= TOL * scale + pad
}

/// The median magnitude of the finite non-zero entries of a stored short array (0 when
/// there are none).
fn median_magnitude(xs: &[Value]) -> f64 {
    let mut mags: Vec<f64> = xs
        .iter()
        .filter_map(num_of)
        .map(f64::abs)
        .filter(|m| m.is_finite() && *m > 0.0)
        .collect();
    mags.sort_by(f64::total_cmp);
    mags.get(mags.len() / 2).copied().unwrap_or(0.0)
}

/// The measures `m` of a stored long float array, in order.
const MEASURES: [&str; 6] = ["sum", "abs", "moment", "log", "min", "max"];

struct Differ<'a> {
    floors: &'a [AbsFloor],
    change: Change,
}

impl Differ<'_> {
    fn note(&mut self, field: &str, golden: &Value, now: &Value) {
        self.change.count += 1;
        if self.change.details.len() < MAX_DETAILS {
            self.change
                .details
                .push(format!("{field}: {golden} -> {now}"));
        }
    }

    fn exact(&mut self, field: &str, golden: &Value, now: &Value) {
        if golden != now {
            self.note(field, golden, now);
        }
    }

    fn float_array(&mut self, field: &str, key: &str, golden: &Value, now: &Value) {
        let floor = floor_of(self.floors, key).unwrap_or(0.0);
        match (golden, now) {
            (Value::Array(g), Value::Array(n)) if g.len() == n.len() => {
                let typical = TOL * median_magnitude(g).max(median_magnitude(n));
                for (i, (a, b)) in g.iter().zip(n).enumerate() {
                    let agree = match (num_of(a), num_of(b)) {
                        (Some(x), Some(y)) => close(x, y, x.abs().max(y.abs()), floor + typical),
                        _ => false,
                    };
                    if !agree {
                        self.note(&format!("{field}[{i}]"), a, b);
                    }
                }
            }
            (Value::Object(g), Value::Object(n)) if g.get("n") == n.get("n") => {
                let count = g.get("n").and_then(num_of).unwrap_or(0.0);
                let parse = |o: &Map<String, Value>| -> Option<Vec<f64>> {
                    let m = o.get("m")?.as_array()?;
                    let xs: Option<Vec<f64>> = m.iter().map(num_of).collect();
                    xs.filter(|xs| xs.len() == MEASURES.len())
                };
                let (Some(gm), Some(nm)) = (parse(g), parse(n)) else {
                    self.note(field, golden, now);
                    return;
                };
                let at = |xs: &[f64], i: usize| xs.get(i).copied().unwrap_or(0.0);
                let sums = at(&gm, 1).abs().max(at(&nm, 1).abs());
                let ends = [at(&gm, 4), at(&gm, 5), at(&nm, 4), at(&nm, 5)]
                    .iter()
                    .fold(0.0f64, |acc, x| acc.max(x.abs()));
                for (i, k) in MEASURES.iter().enumerate() {
                    let (scale, pad) = match *k {
                        "sum" | "abs" | "moment" => (sums, floor * count),
                        "log" => (count, 0.0),
                        _ => (ends, floor),
                    };
                    let (x, y) = (at(&gm, i), at(&nm, i));
                    if !close(x, y, scale, pad) {
                        self.note(&format!("{field}.{k}"), &num(x), &num(y));
                    }
                }
            }
            _ => self.note(field, golden, now),
        }
    }

    fn floats(&mut self, golden: &Value, now: &Value) {
        let empty = Map::new();
        let g = golden.as_object().unwrap_or(&empty);
        let n = now.as_object().unwrap_or(&empty);
        for key in g.keys().chain(n.keys().filter(|k| !g.contains_key(*k))) {
            let field = format!("values.{key}");
            match (g.get(key), n.get(key)) {
                (Some(a), Some(b)) => self.float_array(&field, key, a, b),
                (a, b) => self.note(&field, a.unwrap_or(&Value::Null), b.unwrap_or(&Value::Null)),
            }
        }
    }
}

/// `line[field]`, with an absent field and an explicit `null` both read as `null`.
fn field<'a>(line: &'a Value, name: &str) -> &'a Value {
    line.get(name).unwrap_or(&Value::Null)
}

/// How `now` differs from `golden`; `None` when they agree.
pub fn diff(golden: &Value, now: &Value, floors: &[AbsFloor]) -> Option<Change> {
    // A changed input is not an output regression on the same case. Do not compare
    // the outputs of two different operands as though they were interchangeable.
    if let Some(hash) = golden.get("input_hash").filter(|hash| {
        now.get("input_hash")
            .is_some_and(|current| current != *hash)
    }) {
        return Some(Change {
            count: 1,
            details: vec![format!(
                "inputs changed (output not comparable): {hash} -> {}",
                field(now, "input_hash")
            )],
        });
    }
    let mut d = Differ {
        floors,
        change: Change::default(),
    };
    for name in ["error", "deferred", "rejected", "topology", "ints"] {
        d.exact(name, field(golden, name), field(now, name));
    }
    d.floats(field(golden, "values"), field(now, "values"));
    (d.change.count > 0).then_some(d.change)
}

/// What [`check_unit`] found for one unit.
#[derive(Debug, Clone, Default)]
pub struct GoldenResult {
    /// Unit id.
    pub unit: String,
    /// Cases whose output differs from the golden, by name.
    pub changed: Vec<(String, Change)>,
    /// Cases the run produced that the golden lacks.
    pub added: Vec<String>,
    /// Cases in the golden the run did not produce.
    pub removed: Vec<String>,
    /// Cases whose Rust side failed as a harness error or panicked: never blessed.
    pub broken: Vec<(String, String)>,
    /// Listed known failures the run produced: not compared, never blessed.
    pub known: Vec<String>,
    /// Building the case list failed.
    pub harness_error: Option<String>,
    /// The run's goldens, for `--bless`.
    pub now: Golden,
}

impl GoldenResult {
    /// Cases run.
    pub fn cases(&self) -> usize {
        self.now.len() + self.broken.len() + self.known.len()
    }

    /// Whether the run matches the golden exactly in its case set and to rounding in values.
    pub fn passed(&self) -> bool {
        self.harness_error.is_none()
            && self.changed.is_empty()
            && self.added.is_empty()
            && self.removed.is_empty()
            && self.broken.is_empty()
    }
}

/// The `input_hash` of a case: a fingerprint of its inputs, with the repository root taken
/// off every path in them. `$upstream_file` and `$repo_file` inputs expand to absolute
/// paths, so without that the hash would differ on every machine and checkout.
fn input_hash(root: &Path, inputs: &Value) -> String {
    fn strip_root(root: &str, v: &Value) -> Value {
        match v {
            Value::String(s) => match s.strip_prefix(root) {
                Some(rest) if !root.is_empty() => Value::String(format!("$root{rest}")),
                _ => v.clone(),
            },
            Value::Array(a) => Value::Array(a.iter().map(|x| strip_root(root, x)).collect()),
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, x)| (k.clone(), strip_root(root, x)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    let root = root.to_string_lossy();
    let inputs = strip_root(&root, inputs);
    format!(
        "{:016x}",
        crate::rng::fnv1a64(&crate::json::to_canonical_string(&inputs))
    )
}

/// Runs the Rust side of every case of `unit` (in reverse order with `reverse`, so a result
/// that depends on what ran before shows as a change) and compares each output with `golden`,
/// except the cases listed in `known`.
pub fn check_unit(
    unit: &dyn UnitDiff,
    ctx: &CaseContext,
    opts: &RunOptions,
    golden: &Golden,
    known: &KnownFailing,
    reverse: bool,
) -> GoldenResult {
    let mut res = GoldenResult {
        unit: unit.id().to_string(),
        ..GoldenResult::default()
    };
    let floors = unit.abs_floors();
    let walked = each_rust_output(unit, ctx, opts, reverse, |case, rust| {
        let line = match rust {
            Ok(out) => {
                let mut line = encode(&case.name, &out);
                let sound = opts
                    .soundness
                    .then(|| crate::soundness::field(&crate::soundness::take()))
                    .flatten();
                if let Some(fields) = line.as_object_mut() {
                    fields.insert(
                        "input_hash".to_string(),
                        json!(input_hash(&ctx.root, &case.inputs)),
                    );
                    // not compared by `diff`: the nightly results check reads it (a body
                    // that turned unsound fails there)
                    if let Some(s) = sound {
                        fields.insert("soundness".to_string(), s);
                    }
                }
                line
            }
            Err(e) => {
                res.broken.push((case.name.clone(), e));
                return;
            }
        };
        if known.contains_key(&case.name) {
            if golden.contains_key(&case.name) {
                res.harness_error = Some(format!(
                    "case `{}` is listed in {KNOWN_FAILING} and has a golden line",
                    case.name
                ));
            }
            res.known.push(case.name.clone());
            return;
        }
        match golden.get(&case.name) {
            Some(g) => {
                if let Some(c) = diff(g, &line, floors) {
                    res.changed.push((case.name.clone(), c));
                }
            }
            None => res.added.push(case.name.clone()),
        }
        if res.now.insert(case.name.clone(), line).is_some() {
            res.harness_error = Some(format!("case `{}` appears twice", case.name));
        }
    });
    if let Err(e) = walked {
        res.harness_error = Some(e.0);
        return res;
    }
    if opts.filter.is_none() {
        res.removed = golden
            .keys()
            .filter(|k| !res.now.contains_key(*k))
            .cloned()
            .collect();
        if let Some(stale) = known.keys().find(|k| !res.known.contains(*k)) {
            res.harness_error = Some(format!(
                "case `{stale}` is listed in {KNOWN_FAILING} but the unit has no such case"
            ));
        }
    }
    res
}

/// The golden a bless writes: `old` with every case [`check_unit`] reported as changed
/// replaced, every added case added, and, for an unfiltered run, the cases the run no longer
/// produces dropped. A case the check found unchanged (its output agrees with its golden line
/// under [`diff`]) keeps its old output fields byte for byte, so a blessed diff has no
/// rounding noise. A legacy line also acquires its first input fingerprint.
pub fn blessed(old: &Golden, res: &GoldenResult, filtered: bool) -> Golden {
    let mut out = if filtered { old.clone() } else { Golden::new() };
    let changed: std::collections::BTreeSet<&str> =
        res.changed.iter().map(|(name, _)| name.as_str()).collect();
    for (name, line) in &res.now {
        let kept = old
            .get(name)
            .filter(|_| !changed.contains(name.as_str()))
            .unwrap_or(line);
        let mut kept = kept.clone();
        // Preserve the previous output (including its rounding) when only the
        // fingerprint is new. No old fingerprint is silently overwritten.
        if let (Some(hash), Some(fields)) = (line.get("input_hash"), kept.as_object_mut()) {
            fields.insert("input_hash".to_string(), hash.clone());
        }
        out.insert(name.clone(), kept);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Topology;

    fn out(values: &[f64]) -> Output {
        let mut o = Output::new();
        o.values.insert("v".into(), values.to_vec());
        o.ints.insert("n".into(), vec![values.len() as i64]);
        o.topology = Some(Topology::new().count("faces", 2));
        o
    }

    #[test]
    fn input_hash_is_the_same_in_every_checkout() {
        let inputs = |root: &str| json!({"op": "x", "sur": {"sms": format!("{root}/upstream/TestFiles/pt_TestFiles/Surface.sms")}, "n": [1, 2]});
        let a = input_hash(Path::new("/home/a/solidcore"), &inputs("/home/a/solidcore"));
        let b = input_hash(
            Path::new("/runner/work/solidcore"),
            &inputs("/runner/work/solidcore"),
        );
        assert_eq!(a, b);
        let other = json!({"op": "x", "sur": {"sms": "/home/a/solidcore/upstream/TestFiles/pt_TestFiles/Other.sms"}, "n": [1, 2]});
        assert_ne!(a, input_hash(Path::new("/home/a/solidcore"), &other));
    }

    #[test]
    fn short_arrays_are_stored_in_full_and_round_trip() {
        let line = encode("c", &out(&[1.0, f64::NAN, f64::INFINITY]));
        assert_eq!(line["values"]["v"], json!([1.0, "NaN", "inf"]));
        assert!(diff(&line, &line, &[]).is_none());
    }

    #[test]
    fn rounding_passes_and_a_real_change_fails() {
        let g = encode("c", &out(&[1.0, 2.0]));
        let rounded = encode("c", &out(&[1.0 + 1e-13, 2.0]));
        assert!(diff(&g, &rounded, &[]).is_none());
        let tiny = encode("c", &out(&[1.0 + 1e-7, 2.0]));
        assert!(diff(&g, &tiny, &[]).is_none(), "a move below TOL passes");
        let moved = encode("c", &out(&[1.0 + 1e-5, 2.0]));
        let c = diff(&g, &moved, &[]).unwrap();
        assert_eq!(c.count, 1);
        assert!(c.details[0].starts_with("values.v[0]"));
    }

    #[test]
    fn long_arrays_are_measures_that_catch_a_moved_entry_and_a_reversal() {
        let base: Vec<f64> = (0..600).map(|i| f64::from(i) * 0.5 + 1.0).collect();
        let g = encode("c", &out(&base));
        assert_eq!(g["values"]["v"]["n"], json!(600));
        assert_eq!(
            g["values"]["v"]["m"].as_array().map(Vec::len),
            Some(MEASURES.len())
        );
        let mut one = base.clone();
        one[537] *= 1.01;
        let c = diff(&g, &encode("c", &out(&one)), &[]).unwrap();
        assert!(c.details[0].starts_with("values.v."), "{c:?}");
        let mut reversed = base.clone();
        reversed.reverse();
        let c = diff(&g, &encode("c", &out(&reversed)), &[]).unwrap();
        assert!(
            c.details.iter().any(|d| d.starts_with("values.v.moment")),
            "{c:?}"
        );
        let mut rounded = base.clone();
        for x in &mut rounded {
            *x *= 1.0 + 1e-12;
        }
        assert!(diff(&g, &encode("c", &out(&rounded)), &[]).is_none());
        let mut shorter = base;
        shorter.pop();
        assert!(diff(&g, &encode("c", &out(&shorter)), &[]).is_some());
    }

    /// A small entry among large ones, such as an edge tolerance among coordinates, moves
    /// the `log` measure even when the sums cannot see it.
    #[test]
    fn a_small_entry_among_large_ones_shows_in_the_log_measure() {
        let mut base: Vec<f64> = (0..500).map(|i| 10.0 + f64::from(i % 7)).collect();
        base[250] = 1e-4;
        base[0] = 1e-5;
        let g = encode("c", &out(&base));
        let mut grown = base.clone();
        grown[250] = 2e-4;
        let c = diff(&g, &encode("c", &out(&grown)), &[]).unwrap();
        assert!(
            c.details.iter().any(|d| d.starts_with("values.v.log")),
            "{c:?}"
        );
        let mut noise = base;
        noise[250] = 1e-4 * (1.0 + 1e-9);
        assert!(diff(&g, &encode("c", &out(&noise)), &[]).is_none());
    }

    /// In a short array, a near-zero entry beside large ones may move by rounding (a centroid
    /// coordinate of a symmetric body beside its volume), but a small entry that moves by
    /// more than `TOL` of the array's median magnitude fails, even beside a `1e20` sentinel
    /// (an edge tolerance beside "unbounded").
    #[test]
    fn a_short_array_reads_rounding_against_its_median_magnitude() {
        let mass = [1256.07, 2600.0, 2600.0, 5.6e-12, -0.2, 9.9];
        let g = encode("c", &out(&mass));
        let mut noise = mass;
        noise[3] = 5.7e-12;
        assert!(diff(&g, &encode("c", &out(&noise)), &[]).is_none());
        let mut moved = mass;
        moved[4] = -0.21;
        assert!(diff(&g, &encode("c", &out(&moved)), &[]).is_some());

        let pc = [104.0, 3.0, 0.0, 7.69e-4, 7.557e-3, 1e20, 0.0, 0.0, 0.0, 1.0];
        let g = encode("c", &out(&pc));
        let mut grown = pc;
        grown[4] = 7.446e-3;
        let c = diff(&g, &encode("c", &out(&grown)), &[]).unwrap();
        assert!(c.details[0].starts_with("values.v[4]"), "{c:?}");
    }

    /// Topology keeps counts: one more face fails, the same counts in another order pass.
    #[test]
    fn topology_keeps_entity_counts_and_adjacency_sizes() {
        let mut o = out(&[1.0]);
        o.topology = Some(
            Topology::new()
                .count("faces", 2)
                .adjacency("face_loops", vec![vec![0], vec![1, 2]]),
        );
        let g = encode("c", &o);
        assert_eq!(g["topology"]["entities"]["faces"], json!(2));
        assert_eq!(g["topology"]["adjacency"]["face_loops"], json!([2, 3]));
        let mut same = o.clone();
        same.topology = Some(
            Topology::new()
                .count("faces", 2)
                .adjacency("face_loops", vec![vec![2, 1], vec![0]]),
        );
        assert!(diff(&g, &encode("c", &same), &[]).is_none());
        let mut more = o;
        more.topology = Some(
            Topology::new()
                .count("faces", 2)
                .adjacency("face_loops", vec![vec![0], vec![1, 2, 3]]),
        );
        assert!(diff(&g, &encode("c", &more), &[]).is_some());
    }

    /// Built, refused (with its code), deferred and rejected are four statuses; any move
    /// between them fails.
    #[test]
    fn every_status_move_fails() {
        let built = encode("c", &Output::new());
        let refused = encode("c", &Output::err("nlib_4"));
        let other_code = encode("c", &Output::err("nlib_7"));
        let deferred = encode("c", &Output::deferred("u", "s"));
        let rejected = encode("c", &Output::rejected("bad fixture"));
        let all = [&built, &refused, &other_code, &deferred, &rejected];
        for (i, a) in all.iter().enumerate() {
            for (j, b) in all.iter().enumerate() {
                assert_eq!(diff(a, b, &[]).is_some(), i != j, "{a} vs {b}");
            }
        }
        assert_eq!(built.to_string(), r#"{"case":"c"}"#);
    }

    #[test]
    fn integers_topology_and_errors_are_exact() {
        let g = encode("c", &out(&[1.0]));
        let mut o = out(&[1.0]);
        o.error = Some("nlib_7".into());
        assert!(diff(&g, &encode("c", &o), &[]).is_some());
        let mut o = out(&[1.0]);
        o.topology = Some(Topology::new().count("faces", 3));
        assert!(diff(&g, &encode("c", &o), &[]).is_some());
        let mut o = out(&[1.0]);
        o.ints.insert("extra".into(), vec![0]);
        assert!(diff(&g, &encode("c", &o), &[]).is_some());
    }

    #[test]
    fn a_floor_widens_only_its_key() {
        let floors = [AbsFloor {
            key: "v",
            abs: 1e-6,
            why: "test",
        }];
        let g = encode("c", &out(&[0.0]));
        assert!(diff(&g, &encode("c", &out(&[5e-7])), &floors).is_none());
        assert!(diff(&g, &encode("c", &out(&[5e-7])), &[]).is_some());
    }

    #[test]
    fn a_value_past_its_floor_fails() {
        let floors = [AbsFloor {
            key: "v",
            abs: 1e-6,
            why: "test",
        }];
        let g = encode("c", &out(&[0.0]));
        let c = diff(&g, &encode("c", &out(&[2e-6])), &floors).unwrap();
        assert!(c.details[0].starts_with("values.v[0]"));
    }

    #[test]
    fn sixteen_entries_are_full_and_seventeen_measures() {
        let base: Vec<f64> = (1..=17).map(f64::from).collect();
        let full = encode("c", &out(&base[..FULL]));
        assert_eq!(full["values"]["v"].as_array().map(Vec::len), Some(FULL));
        let g = encode("c", &out(&base));
        assert_eq!(g["values"]["v"]["n"], json!(17));
        assert!(g["values"]["v"]["m"][3].is_number());
        let mut moved = base;
        moved[16] += 1.0;
        let c = diff(&g, &encode("c", &out(&moved)), &[]).unwrap();
        assert!(c.details[0].starts_with("values.v."), "{c:?}");
    }

    /// A unit whose cases are `names`, each producing `out(&[1.0])`.
    struct Named(Vec<&'static str>);

    impl UnitDiff for Named {
        fn id(&self) -> &'static str {
            "golden.test"
        }
        fn cases(&self, _ctx: &CaseContext) -> Result<Vec<crate::Case>, HarnessError> {
            Ok(self
                .0
                .iter()
                .map(|n| crate::Case {
                    unit: self.id().into(),
                    name: (*n).into(),
                    source: crate::case::CaseSource::Inline,
                    inputs: json!({}),
                })
                .collect())
        }
        fn run_rust(&self, _case: &crate::Case) -> Result<Output, HarnessError> {
            Ok(out(&[1.0]))
        }
    }

    #[test]
    fn a_changed_input_is_reported_even_when_the_output_is_identical() {
        let ctx = CaseContext {
            root: std::env::temp_dir(),
            seeds: 0,
        };
        let opts = RunOptions::default();
        let unit = Named(vec!["a"]);
        let known = KnownFailing::new();
        let legacy = Golden::from([("a".into(), encode("a", &out(&[1.0])))]);
        let first = check_unit(&unit, &ctx, &opts, &legacy, &known, false);
        assert!(first.passed(), "{first:?}");
        let recorded = blessed(&legacy, &first, false);
        assert!(recorded["a"]["input_hash"].is_string());
        let same = check_unit(&unit, &ctx, &opts, &recorded, &known, true);
        assert!(same.passed(), "{same:?}");
        let mut previous = recorded.clone();
        previous.get_mut("a").unwrap()["input_hash"] =
            json!(format!("{:016x}", crate::rng::fnv1a64(r#"{"other":1}"#)));
        let changed = check_unit(&unit, &ctx, &opts, &previous, &known, false);
        assert!(!changed.passed());
        assert_eq!(changed.changed.len(), 1);
        assert!(changed.changed[0].1.details[0].contains("inputs changed (output not comparable)"));
        assert_eq!(blessed(&previous, &changed, false), recorded);
    }

    #[test]
    fn check_unit_reports_added_and_missing_cases() {
        let ctx = CaseContext {
            root: std::env::temp_dir(),
            seeds: 0,
        };
        let opts = RunOptions::default();
        let mut g = Golden::new();
        for n in ["a", "b"] {
            g.insert(n.into(), encode(n, &out(&[1.0])));
        }
        let none = KnownFailing::new();
        let same = check_unit(&Named(vec!["a", "b"]), &ctx, &opts, &g, &none, true);
        assert!(same.passed(), "{same:?}");
        assert_eq!(same.cases(), 2);
        let res = check_unit(&Named(vec!["a", "c"]), &ctx, &opts, &g, &none, false);
        assert!(!res.passed());
        assert_eq!(res.added, ["c"]);
        assert_eq!(res.removed, ["b"]);
        assert!(res.changed.is_empty() && res.broken.is_empty());
    }

    #[test]
    fn a_known_failure_runs_without_a_golden_line_and_a_stale_entry_fails() {
        let ctx = CaseContext {
            root: std::env::temp_dir(),
            seeds: 0,
        };
        let opts = RunOptions::default();
        let mut g = Golden::new();
        g.insert("a".into(), encode("a", &out(&[1.0])));
        let known = KnownFailing::from([("c".to_string(), "issue: wrong".to_string())]);
        let res = check_unit(&Named(vec!["a", "c"]), &ctx, &opts, &g, &known, false);
        assert!(res.passed(), "{res:?}");
        assert_eq!(res.known, ["c"]);
        assert_eq!(res.cases(), 2);
        assert!(
            !res.now.contains_key("c"),
            "a known failure is never blessed"
        );

        g.insert("c".into(), encode("c", &out(&[1.0])));
        let both = check_unit(&Named(vec!["a", "c"]), &ctx, &opts, &g, &known, false);
        assert!(both.harness_error.is_some(), "listed and blessed at once");

        g.remove("c");
        let stale = check_unit(&Named(vec!["a"]), &ctx, &opts, &g, &known, false);
        assert!(stale.harness_error.is_some(), "listed but no such case");
    }

    /// Rejects success/rejection transitions even when every other output field is empty.
    #[test]
    fn rejection_and_empty_success_differ_in_both_directions() {
        let empty = encode("c", &Output::new());
        let rejected = encode("c", &Output::rejected("invalid fixture"));
        assert!(
            diff(&empty, &rejected, &[]).is_some(),
            "a rejection must not pass as an empty success"
        );
        assert!(
            diff(&rejected, &empty, &[]).is_some(),
            "an empty success must not pass as a rejection"
        );
    }

    /// Compares rejection text exactly and identifies it as the changed field.
    #[test]
    fn a_changed_rejection_reason_fails_and_an_unchanged_one_passes() {
        let g = encode("c", &Output::rejected("invalid fixture"));
        assert!(diff(&g, &encode("c", &Output::rejected("invalid fixture")), &[]).is_none());
        let c = diff(
            &g,
            &encode("c", &Output::rejected("invalid fixture: missing face")),
            &[],
        )
        .expect("a changed rejection reason is a change");
        assert_eq!(c.count, 1);
        assert!(c.details[0].starts_with("rejected: "), "{:?}", c.details);
        assert!(c.details[0].contains("invalid fixture: missing face"));
    }

    /// Distinguishes an empty reason from no rejection, with missing/null as None.
    #[test]
    fn an_empty_rejection_reason_is_recorded_and_differs_from_none() {
        let empty_reason = encode("c", &Output::rejected(""));
        assert_eq!(empty_reason.get("rejected"), Some(&json!("")));
        let success = encode("c", &Output::new());
        assert!(
            success.get("rejected").is_none(),
            "a non-rejected line omits the key: {success}"
        );
        assert!(diff(&success, &empty_reason, &[]).is_some());
        assert!(diff(&empty_reason, &success, &[]).is_some());

        let mut null_line = success.clone();
        if let Value::Object(map) = &mut null_line {
            map.insert("rejected".into(), Value::Null);
        }
        assert!(
            diff(&null_line, &success, &[]).is_none(),
            "a missing and an explicit null rejection both mean None"
        );
        assert!(
            diff(&null_line, &empty_reason, &[]).is_some(),
            "null is not Some(\"\")"
        );
    }

    /// The format-2 bytes of a built case: empty fields are left out.
    #[test]
    fn a_built_line_has_its_format_two_bytes() {
        assert_eq!(
            encode("c", &out(&[1.0])).to_string(),
            r#"{"case":"c","ints":{"n":[1]},"topology":{"adjacency":{},"entities":{"faces":2}},"values":{"v":[1.0]}}"#
        );
    }

    /// Ensures rejection handling does not mask status, topology, integer or value changes.
    #[test]
    fn rejection_comparison_leaves_other_fields_exact() {
        let base = Output {
            rejected: Some("invalid fixture".into()),
            ..out(&[1.0])
        };
        let g = encode("c", &base);
        assert!(diff(&g, &g.clone(), &[]).is_none());
        let mut error = base.clone();
        error.error = Some("nl_error".into());
        assert!(diff(&g, &encode("c", &error), &[]).is_some());
        let mut deferred = base.clone();
        deferred.deferred = Some(crate::output::Deferred {
            unit: "u".into(),
            symbol: "s".into(),
        });
        assert!(diff(&g, &encode("c", &deferred), &[]).is_some());
        let mut topology = base.clone();
        topology.topology = Some(Topology::new().count("faces", 3));
        assert!(diff(&g, &encode("c", &topology), &[]).is_some());
        let mut ints = base.clone();
        ints.ints.insert("extra".into(), vec![0]);
        assert!(diff(&g, &encode("c", &ints), &[]).is_some());
        let mut values = base;
        values.values.insert("v".into(), vec![1.0 + 1e-4]);
        assert!(diff(&g, &encode("c", &values), &[]).is_some());
    }

    /// A unit with named cases and an optional rejection reason for each case.
    struct Outcomes(Vec<(&'static str, Option<&'static str>)>);

    impl UnitDiff for Outcomes {
        /// Names this isolated outcome-comparison test unit.
        fn id(&self) -> &'static str {
            "golden.rejected"
        }
        /// Retains every configured case name without consulting its output.
        fn cases(&self, _ctx: &CaseContext) -> Result<Vec<crate::Case>, HarnessError> {
            Ok(self
                .0
                .iter()
                .map(|(n, _)| crate::Case {
                    unit: self.id().into(),
                    name: (*n).into(),
                    source: crate::case::CaseSource::Inline,
                    inputs: json!({}),
                })
                .collect())
        }
        /// Produces the configured rejection or an otherwise empty successful result.
        fn run_rust(&self, case: &crate::Case) -> Result<Output, HarnessError> {
            let reason = self
                .0
                .iter()
                .find(|(n, _)| *n == case.name.as_str())
                .and_then(|(_, r)| *r);
            Ok(match reason {
                Some(r) => Output::rejected(r),
                None => Output::new(),
            })
        }
    }

    /// Reports a changed rejection through `check_unit` without changing the case inventory.
    #[test]
    fn check_unit_reports_a_rejection_change_even_when_the_output_is_empty() {
        let ctx = CaseContext {
            root: std::env::temp_dir(),
            seeds: 0,
        };
        let opts = RunOptions::default();
        let none = KnownFailing::new();
        let unit = Outcomes(vec![("a", None), ("b", Some("invalid fixture"))]);
        let mut g = Golden::new();
        g.insert("a".into(), encode("a", &Output::new()));
        g.insert("b".into(), encode("b", &Output::rejected("other reason")));

        let res = check_unit(&unit, &ctx, &opts, &g, &none, false);
        assert!(!res.passed(), "{res:?}");
        assert_eq!(res.cases(), 2);
        let changed: Vec<&str> = res.changed.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(changed, ["b"]);
        assert!(res.added.is_empty() && res.removed.is_empty() && res.broken.is_empty());
        assert!(res.now.contains_key("a") && res.now.contains_key("b"));
        assert_eq!(res.changed[0].1.count, 1);
        assert!(
            res.changed[0].1.details[0].starts_with("rejected: "),
            "{:?}",
            res.changed[0].1.details
        );

        g.insert(
            "b".into(),
            encode("b", &Output::rejected("invalid fixture")),
        );
        let same = check_unit(&unit, &ctx, &opts, &g, &none, false);
        assert!(same.passed(), "{same:?}");
        assert_eq!(same.cases(), 2);
        assert!(same.changed.is_empty() && same.added.is_empty() && same.removed.is_empty());
    }

    /// A unit whose case `a` produces `values` and whose cases `b` and `c` produce `[2.0]`.
    struct Values(Vec<f64>);

    impl UnitDiff for Values {
        fn id(&self) -> &'static str {
            "golden.values"
        }
        fn cases(&self, _ctx: &CaseContext) -> Result<Vec<crate::Case>, HarnessError> {
            Ok(["a", "b", "c"]
                .iter()
                .map(|n| crate::Case {
                    unit: self.id().into(),
                    name: (*n).into(),
                    source: crate::case::CaseSource::Inline,
                    inputs: json!({}),
                })
                .collect())
        }
        fn run_rust(&self, case: &crate::Case) -> Result<Output, HarnessError> {
            Ok(match case.name.as_str() {
                "a" => out(&self.0),
                _ => out(&[2.0]),
            })
        }
    }

    /// Blessing keeps the old output of a case the check calls unchanged, and
    /// rewrites only the cases it reports as changed (plus the added ones).
    #[test]
    fn bless_rewrites_only_the_cases_the_check_reports_changed() {
        let ctx = CaseContext {
            root: std::env::temp_dir(),
            seeds: 0,
        };
        let opts = RunOptions::default();
        let none = KnownFailing::new();
        let mut g = Golden::new();
        g.insert("a".into(), encode("a", &out(&[1.0])));
        g.insert("b".into(), encode("b", &out(&[2.0 * (1.0 + 1e-7)])));
        g.insert("gone".into(), encode("gone", &out(&[3.0])));
        let old_b = g["b"].clone();

        let res = check_unit(&Values(vec![1.0 + 1e-4]), &ctx, &opts, &g, &none, false);
        let changed: Vec<&str> = res.changed.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(changed, ["a"]);
        assert_eq!(res.added, ["c"]);
        assert_eq!(res.removed, ["gone"]);

        let new = blessed(&g, &res, false);
        let mut actual_b = new["b"].clone();
        assert!(actual_b
            .as_object_mut()
            .unwrap()
            .remove("input_hash")
            .is_some());
        assert_eq!(actual_b, old_b, "within tolerance: old output kept");
        assert_ne!(
            new["b"], res.now["b"],
            "the run's own value differed in its last bits"
        );
        assert_eq!(new["a"], res.now["a"], "outside tolerance: rewritten");
        assert_eq!(new["c"], res.now["c"], "an added case is added");
        assert!(
            !new.contains_key("gone"),
            "an unfiltered bless drops a removed case"
        );

        let dir = std::env::temp_dir().join(format!("goldens-bless-{}", std::process::id()));
        write(&dir, "unit.x", &g).unwrap();
        let before = std::fs::read_to_string(path_of(&dir, "unit.x")).unwrap();
        write(&dir, "unit.x", &new).unwrap();
        let after = std::fs::read_to_string(path_of(&dir, "unit.x")).unwrap();
        let line_of = |text: &str| -> String {
            text.lines()
                .find(|l| l.starts_with(r#"{"case":"b""#))
                .unwrap_or_default()
                .to_string()
        };
        let mut after_b: Value = serde_json::from_str(&line_of(&after)).unwrap();
        after_b.as_object_mut().unwrap().remove("input_hash");
        assert_eq!(after_b.to_string(), line_of(&before));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_round_trip_sorted() {
        let dir = std::env::temp_dir().join(format!("goldens-test-{}", std::process::id()));
        let mut g = Golden::new();
        g.insert("b".into(), encode("b", &out(&[2.0])));
        g.insert("a".into(), encode("a", &out(&[1.0])));
        let path = write(&dir, "unit.x", &g).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let names: Vec<&str> = text.lines().skip(1).map(|l| &l[9..10]).collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(read(&dir, "unit.x").unwrap(), g);
        assert!(read(&dir, "other.unit").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
