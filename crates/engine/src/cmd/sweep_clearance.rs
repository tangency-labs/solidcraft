//! Sweep clearance (`inspect.sweep_clearance`, #24073): an occurrence slid along a direction, or
//! one of its joints driven, in steps; at each step the bodies of the occurrence are checked
//! against the others as `inspect.clearance` checks pairs. Every position is tried on a copy of
//! the design (the design is not changed). Pairs whose boxes, swept over the whole travel, stay
//! apart are not tested at all; each pair that is tested says its least distance and where, the
//! runs of positions where it overlaps (or is closer than `clearance`) and where it first
//! touches, refined by bisection when asked.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::clearance::PairCache;
use crate::params::{bad, direction3, num, string_list};
use crate::schema::clearance::MAX_CLEARANCE;
use crate::schema::sweep_clearance::{MAX_IGNORED, MAX_STEPS, SweepClearance, SweepClearanceParams, SweepPair};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "inspect.sweep_clearance";
const CONTRACT: TypedContract<SweepClearanceParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Sweep Clearance", crate::checked!("inspect.sweep_clearance", sweep_clearance))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<SweepClearance>)
    .params(
        "occurrence: id|name (the occurrence that moves); direction?: [x,y,z] (a pure translation: from, to and step are distances along it in mm, from where the occurrence is) or joint?: id|name (drive that joint instead: from, to and step are values of its first coordinate, as joint.drive takes them, degrees or mm; exactly one of direction and joint); \
         from: number; to: number; step: number above 0 (the positions tried are from, from ± step, … and to; at most 1000); \
         against?: [bodies or occurrences] (default: every other body); clearance?: mm (default 0: a pair is in contact when it overlaps; with a clearance, also when closer than it); \
         contact_tolerance?: above 0 (refine each pair's first contact by bisection between the last clear position and the first in contact until the interval is no longer than this); \
         ignore_after_contact?: [body, occurrence or [a, b] pair] (such pairs are not tried again after their first contact) \
         → pairs: [{a (a body of the occurrence), b, min_clearance (least distance over the positions, 0 when they overlap or touch; null when none could be measured), at (the first position where it is reached), \
         overlap_intervals: [[first, last]…] (runs of consecutive positions in contact, in sweep order), first_contact (the first position in contact, refined with contact_tolerance; null when never), unchecked_steps}] (the nearest first); \
         steps (positions tried); pairs_tested; pairs_culled (left out: their boxes, swept over the whole travel, stay farther apart than the clearance); measurements; refinement_truncated (only when true: the measurements ran out before every first_contact reached contact_tolerance, so some are the middle of a wider interval); elapsed_ms. \
         Each position is tried on a copy: the design is not changed; contact sets do not stop a joint",
    )];

/// Most pairs one call tests.
const MAX_PAIRS: usize = 10_000;
/// Most pair measurements one call makes (pairs times positions).
const MAX_MEASUREMENTS: usize = 200_000;
/// Most bodies one call takes.
const MAX_BODIES: usize = 20_000;
/// Most halvings of one pair's contact interval.
const MAX_REFINEMENTS: usize = 60;
/// Slack added to the boxes the culling compares (mm), so a pair that only touches is tested.
const BOX_SLACK: f64 = 1e-6;
/// Most bodies of the occurrence a joint sweep keeps placed, over every position it keeps: the
/// copies posed for the boxes are measured rather than posed again, while they stay within this
/// (each holds its own design and placed bodies); the positions past them are posed again.
const MAX_KEPT_PLACEMENTS: usize = 64;

/// How the occurrence moves.
enum Motion {
    /// Along a unit direction.
    Slide { occurrence: u64, direction: Vec3 },
    /// By driving a joint.
    Joint { id: u64 },
}

/// A copy of the design with the occurrence at position `x` of its travel.
fn pose(s: &Session, motion: &Motion, x: f64, cache: &Arc<Mutex<PairCache>>) -> Result<Session> {
    #[cfg(test)]
    pose_counts::record();
    let mut t = s.scratch();
    // The sweep's own pair cache: its many positions must not push the design's pairs out of the
    // session's.
    t.clearance_cache = cache.clone();
    match motion {
        Motion::Slide { occurrence, direction } => {
            if x != 0.0 {
                let d = *direction * x;
                let r = t.execute(
                    "occurrence.move",
                    &json!({"occurrence": occurrence, "translate": [d.x, d.y, d.z], "space": "world", "move_grounded": true}),
                )?;
                if r.get("reverted").and_then(Value::as_bool) == Some(true) {
                    return Err(bad(CMD, "joints hold the occurrence in place: sweep one of them with `joint` instead of a `direction`"));
                }
            }
        }
        Motion::Joint { id } => {
            // Contact sets would stop the drive short of the position asked for.
            t.doc_mut().assembly.contact_enabled = false;
            let r = t.execute("joint.drive", &json!({"joint": id, "value": x, "quiet": true}))?;
            let held = r.get("held").and_then(Value::as_array).and_then(|h| h.first());
            if let Some(h) = held {
                let why = h.get("why").and_then(Value::as_str).unwrap_or("held");
                return Err(bad(CMD, format!("the joint cannot be driven to {x}: {why}")));
            }
            if r.get("stopped_by_loop").is_some_and(Value::is_object) {
                return Err(bad(CMD, format!("the joint cannot be driven to {x}: a closed loop stops it")));
            }
        }
    }
    Ok(t)
}

/// What one pair came to at one position.
#[derive(Clone, Copy)]
enum Seen {
    Overlap,
    Gap(f64),
    Unchecked,
}

impl Seen {
    /// Whether the pair is in contact: overlapping, or closer than `threshold`.
    fn in_contact(self, threshold: f64) -> Option<bool> {
        match self {
            Seen::Overlap => Some(true),
            Seen::Gap(d) => Some(d < threshold),
            Seen::Unchecked => None,
        }
    }
}

/// The two names, in order, as the key of an unordered pair.
fn key(a: &str, b: &str) -> (String, String) {
    if a <= b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
}

/// Every listed pair of bodies at `t`'s positions, measured by `inspect.clearance` (exact
/// distances and overlaps; every distance, however far).
fn measure(t: &mut Session, pairs: &[(String, String)]) -> Result<HashMap<(String, String), Seen>> {
    let list: Vec<Value> = pairs.iter().map(|(a, b)| json!([a, b])).collect();
    let reply = super::clearance::clearance(t, &json!({"pairs": list, "clearance": MAX_CLEARANCE}))?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let mut seen: HashMap<(String, String), Seen> = HashMap::new();
    for o in reply.get("overlaps").and_then(Value::as_array).into_iter().flatten() {
        seen.insert(key(&text(o, "a"), &text(o, "b")), Seen::Overlap);
    }
    for n in reply.get("near").and_then(Value::as_array).into_iter().flatten() {
        if let Some(d) = n.get("distance_mm").and_then(Value::as_f64) {
            seen.entry(key(&text(n, "a"), &text(n, "b"))).or_insert(Seen::Gap(d));
        }
    }
    for u in reply.get("unchecked").and_then(Value::as_array).into_iter().flatten() {
        if u.get("b").is_some_and(Value::is_string) {
            seen.entry(key(&text(u, "a"), &text(u, "b"))).or_insert(Seen::Unchecked);
        }
    }
    Ok(seen)
}

/// One pair over the sweep.
struct PairState {
    a: String,
    b: String,
    /// The least distance and the position it was first reached at.
    min: Option<(f64, f64)>,
    intervals: Vec<[f64; 2]>,
    /// The run of positions in contact being followed: its first and last.
    run: Option<(f64, f64)>,
    /// The first position in contact, and the clear position measured just before it.
    first: Option<(f64, Option<f64>)>,
    /// The last position measured clear, when the one before was.
    last_clear: Option<f64>,
    unchecked: usize,
    /// Not reported after its first contact.
    ignored: bool,
    frozen: bool,
}

impl PairState {
    fn new(a: String, b: String, ignored: bool) -> Self {
        Self { a, b, min: None, intervals: Vec::new(), run: None, first: None, last_clear: None, unchecked: 0, ignored, frozen: false }
    }

    fn close_run(&mut self) {
        if let Some((first, last)) = self.run.take() {
            self.intervals.push([first, last]);
        }
    }

    /// Takes what was seen at position `x`; true when it is the first position in contact.
    fn observe(&mut self, x: f64, seen: Seen, threshold: f64) -> bool {
        let distance = match seen {
            Seen::Overlap => 0.0,
            Seen::Gap(d) => d,
            Seen::Unchecked => {
                self.unchecked += 1;
                self.close_run();
                self.last_clear = None;
                return false;
            }
        };
        if self.min.is_none_or(|(least, _)| distance < least) {
            self.min = Some((distance, x));
        }
        if seen.in_contact(threshold) == Some(true) {
            self.run = Some(match self.run {
                Some((first, _)) => (first, x),
                None => (x, x),
            });
            if self.first.is_none() {
                self.first = Some((x, self.last_clear));
                return true;
            }
        } else {
            self.close_run();
            self.last_clear = Some(x);
        }
        false
    }

    /// Position `x` was ruled out by its per-position boxes: strictly farther apart than both
    /// `threshold` and a finite distance already measured for this pair, so it cannot be in
    /// contact or reach `min`.
    fn observe_clear(&mut self, x: f64) {
        self.close_run();
        self.last_clear = Some(x);
    }
}

/// Bodies, and pairs of bodies, that are not reported after their first contact.
#[derive(Default)]
struct Ignore {
    names: HashSet<String>,
    pairs: Vec<(HashSet<String>, HashSet<String>)>,
}

impl Ignore {
    fn matches(&self, a: &str, b: &str) -> bool {
        self.names.contains(a)
            || self.names.contains(b)
            || self.pairs.iter().any(|(x, y)| (x.contains(a) && y.contains(b)) || (x.contains(b) && y.contains(a)))
    }
}

/// `b` moved by `d`.
fn shifted(b: &Aabb3, d: Vec3) -> Aabb3 {
    if b.is_empty() { *b } else { Aabb3 { min: b.min + d, max: b.max + d } }
}

/// The exact box of a body of the world state, which is placed in the world.
#[cfg(test)]
fn world_box(b: &solidcraft_doc::ModelBody) -> Aabb3 {
    b.body.exact_bounds().unwrap_or_else(|_| b.outline_bounds())
}

/// Per-position world boxes for the relevant bodies, kept from the box pass so the measurement
/// pass can skip pairs whose boxes at a position are already farther apart than `threshold` and
/// the least distance measured for the pair.
enum StepBoxes {
    Slide { boxes: Vec<Aabb3>, direction: Vec3 },
    Joint { rows: Vec<Vec<Aabb3>> },
}

impl StepBoxes {
    fn pair_boxes(&self, step: usize, x: f64, (a, b): (usize, usize)) -> Option<(Aabb3, Aabb3)> {
        match self {
            Self::Slide { boxes, direction } => Some((shifted(boxes.get(a)?, *direction * x), *boxes.get(b)?)),
            Self::Joint { rows } => {
                let r = rows.get(step)?;
                Some((*r.get(a)?, *r.get(b)?))
            }
        }
    }

    /// True when the boxes of `(a, b)` at `step` are finite, non-empty, within `MAX_CLEARANCE`
    /// (so `inspect.clearance` would measure the pair rather than dropping it as out of range),
    /// and strictly farther apart than `max(threshold, least) + BOX_SLACK`.
    fn prunes(&self, step: usize, x: f64, pair: (usize, usize), min: Option<(f64, f64)>, threshold: f64) -> bool {
        let Some((least, _)) = min.filter(|(d, _)| d.is_finite()) else { return false };
        let Some((ba, bb)) = self.pair_boxes(step, x, pair) else { return false };
        if ba.is_empty() || bb.is_empty() {
            return false;
        }
        let gap = box_gap(&ba, &bb);
        if !gap.is_finite() || gap <= threshold.max(least) + BOX_SLACK {
            return false;
        }
        let u = ba.union(&bb);
        let diag = box_gap(&Aabb3 { min: u.min, max: u.min }, &Aabb3 { min: u.max, max: u.max });
        diag.is_finite() && diag < MAX_CLEARANCE - 1.0
    }
}

fn sweep_clearance(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    let number = |k: &str| num(p, k).ok_or_else(|| bad(CMD, format!("`{k}` must be a finite number")));
    let (from, to, step) = (number("from")?, number("to")?, number("step")?);
    if step <= 0.0 {
        return Err(bad(CMD, "`step` must be above 0"));
    }
    let optional = |k: &str, above: bool, max: f64| -> Result<Option<f64>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => match num(p, k) {
                Some(v) if (0.0..=max).contains(&v) && (!above || v > 0.0) => Ok(Some(v)),
                _ if above => Err(bad(CMD, format!("`{k}` must be a number above 0 and at most {max}"))),
                _ => Err(bad(CMD, format!("`{k}` must be a number from 0 to {max}"))),
            },
        }
    };
    let threshold = optional("clearance", false, MAX_CLEARANCE)?.unwrap_or(0.0);
    let tolerance = optional("contact_tolerance", true, 1e6)?;

    // The positions: from, from ± step, …, and to.
    let intervals = ((to - from).abs() / step).floor();
    if intervals >= MAX_STEPS as f64 {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let sign = if to >= from { 1.0 } else { -1.0 };
    let mut positions: Vec<f64> = (0..=intervals as usize).map(|k| from + sign * step * k as f64).collect();
    if positions.last().is_some_and(|last| (to - last).abs() > 1e-9) {
        positions.push(to);
    }
    if positions.len() > MAX_STEPS {
        return Err(bad(CMD, format!("at most {MAX_STEPS} positions: raise `step` or bring `from` and `to` closer")));
    }
    let cache: Arc<Mutex<PairCache>> = Arc::default();
    let cancelled = || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());

    let occurrence = super::joints::occurrence_id(s, p.get("occurrence"), CMD)?;
    if occurrence == 0 {
        return Err(bad(CMD, "`occurrence` must be an occurrence: the root does not move"));
    }
    let given = |k: &str| !p.get(k).is_none_or(Value::is_null);
    let motion = match (given("direction"), given("joint")) {
        (true, false) => {
            let direction = p.get("direction").and_then(direction3).ok_or_else(|| bad(CMD, "`direction` must be a direction [x, y, z]"))?;
            let direction = solidcraft_doc::unit_direction(direction).ok_or_else(|| bad(CMD, "`direction` must not be zero"))?;
            Motion::Slide { occurrence, direction }
        }
        (false, true) => Motion::Joint { id: super::joints::joint_id(s, p.get("joint"), CMD)? },
        _ => return Err(bad(CMD, "give exactly one of `direction` (a translation) and `joint` (a joint to drive)")),
    };

    // The bodies, in world placement, and the occurrences they sit in.
    let world = s.world_state()?;
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let solid: Vec<&solidcraft_doc::ModelBody> = world.bodies.iter().filter(|b| !b.body.is_mesh()).collect();
    if solid.len() > MAX_BODIES {
        return Err(bad(CMD, format!("at most {MAX_BODIES} bodies")));
    }
    let under = |id: u64| -> Vec<String> {
        solid.iter().filter(|b| paths.get(&b.name).is_some_and(|path| path.contains(&id))).map(|b| b.name.clone()).collect()
    };
    let resolve = |token: &str| -> Result<HashSet<String>> {
        if solid.iter().any(|b| b.name == token) {
            return Ok(HashSet::from([token.to_string()]));
        }
        let id = super::joints::occurrence_id(s, Some(&Value::String(token.to_string())), CMD)
            .map_err(|_| bad(CMD, format!("no body or occurrence `{token}`")))?;
        let names = if id == 0 { Vec::new() } else { under(id) };
        if names.is_empty() {
            return Err(bad(CMD, format!("`{token}` holds no solid body")));
        }
        Ok(names.into_iter().collect())
    };
    let moving = under(occurrence);
    if moving.is_empty() {
        return Err(bad(CMD, "the occurrence holds no solid body to sweep"));
    }
    let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();
    let candidates: Vec<String> = if given("against") {
        let mut out: Vec<String> = Vec::new();
        for token in string_list(CMD, p, "against")? {
            for name in resolve(&token)? {
                if !moving_set.contains(name.as_str()) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out.sort();
        out
    } else {
        let envelopes = super::envelopes::Envelopes::of(s, &world);
        solid.iter().filter(|b| !moving_set.contains(b.name.as_str()) && envelopes.by_default(&b.name, false)).map(|b| b.name.clone()).collect()
    };

    let mut ignore = Ignore::default();
    match p.get("ignore_after_contact") {
        None | Some(Value::Null) => {}
        Some(v) => {
            let entries: Vec<&Value> = match v {
                Value::Array(list) => list.iter().collect(),
                one => vec![one],
            };
            let message = "`ignore_after_contact` must list bodies, occurrences and [a, b] pairs of them";
            if entries.len() > MAX_IGNORED {
                return Err(bad(CMD, format!("`ignore_after_contact` must list at most {MAX_IGNORED} entries")));
            }
            for entry in entries {
                match entry {
                    Value::String(name) => ignore.names.extend(resolve(name)?),
                    Value::Array(two) => match two.as_slice() {
                        [Value::String(x), Value::String(y)] => ignore.pairs.push((resolve(x)?, resolve(y)?)),
                        _ => return Err(bad(CMD, message)),
                    },
                    _ => return Err(bad(CMD, message)),
                }
            }
        }
    }

    // Each body's box over the whole travel: bodies whose boxes stay apart are never tested.
    // Keep each body's box at each position as well so far pairs are skipped at positions that
    // cannot be in contact or beat the least distance already measured for the pair.
    let relevant: HashSet<&str> = moving.iter().chain(&candidates).map(String::as_str).collect();
    let mut body_index: HashMap<String, usize> = HashMap::with_capacity(moving.len() + candidates.len());
    for name in moving.iter().chain(&candidates) {
        let next = body_index.len();
        body_index.entry(name.clone()).or_insert(next);
    }
    let body_count = body_index.len();
    let mut swept: HashMap<String, Aabb3> = HashMap::new();
    // A joint sweep's copies, posed for the boxes, in the order of `positions`: the first of them
    // are measured below instead of being posed again. They are the same copies: each pose starts
    // from `s.scratch()` (nothing changes `s` meanwhile) and the drive resets every trial to that
    // design, so a position depends on `s` and `x` alone; what the copies share is keyed by
    // content (placed bodies by source body and matrix bits, the sweep's pairs by geometry key,
    // which the boxes do not touch), and the world the measurement reads is the one the box pass
    // placed with the same function.
    let mut kept: Vec<Session> = Vec::new();
    let step_boxes = match &motion {
        Motion::Slide { direction, .. } => {
            let (lowest, highest) = positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
            let mut base_boxes = vec![Aabb3::EMPTY; body_count];
            for b in solid.iter().filter(|b| relevant.contains(b.name.as_str())) {
                let exact = b.body.exact_bounds().ok();
                if let (Some(&id), Some(eb)) = (body_index.get(&b.name), exact) {
                    base_boxes[id] = eb;
                }
                let bx = exact.unwrap_or_else(|| b.outline_bounds());
                let reach = if moving_set.contains(b.name.as_str()) {
                    shifted(&bx, *direction * lowest).union(&shifted(&bx, *direction * highest))
                } else {
                    bx
                };
                swept.insert(b.name.clone(), reach);
            }
            StepBoxes::Slide { boxes: base_boxes, direction: *direction }
        }
        Motion::Joint { .. } => {
            let keep = MAX_KEPT_PLACEMENTS.checked_div(moving.len()).unwrap_or(0);
            let mut rows: Vec<Vec<Aabb3>> = Vec::with_capacity(positions.len());
            for &x in &positions {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                let t = pose(s, &motion, x, &cache)?;
                let at = t.world_state()?;
                let mut row = vec![Aabb3::EMPTY; body_count];
                for b in at.bodies.iter().filter(|b| !b.body.is_mesh() && relevant.contains(b.name.as_str())) {
                    let exact = b.body.exact_bounds().ok();
                    if let (Some(&id), Some(eb)) = (body_index.get(&b.name), exact) {
                        row[id] = eb;
                    }
                    let bx = exact.unwrap_or_else(|| b.outline_bounds());
                    let entry = swept.entry(b.name.clone()).or_insert(Aabb3::EMPTY);
                    *entry = entry.union(&bx);
                }
                rows.push(row);
                if kept.len() < keep {
                    kept.push(t);
                }
            }
            StepBoxes::Joint { rows }
        }
    };
    let mut tested: Vec<(String, String)> = Vec::new();
    for a in &moving {
        for b in &candidates {
            if let (Some(ba), Some(bb)) = (swept.get(a), swept.get(b))
                && box_gap(&ba.inflated(threshold + BOX_SLACK), bb) <= 0.0
            {
                tested.push((a.clone(), b.clone()));
            }
        }
    }
    let pairs_culled = (moving.len() * candidates.len()).saturating_sub(tested.len());
    if tested.len() > MAX_PAIRS {
        return Err(bad(CMD, format!("{} pairs to test, at most {MAX_PAIRS}: narrow `against`", tested.len())));
    }
    if tested.len().saturating_mul(positions.len()) > MAX_MEASUREMENTS {
        return Err(bad(
            CMD,
            format!(
                "{} pairs at {} positions is more than {MAX_MEASUREMENTS} measurements: raise `step` or narrow `against`",
                tested.len(),
                positions.len()
            ),
        ));
    }

    let mut states: Vec<PairState> = tested
        .iter()
        .map(|(a, b)| {
            let ignored = ignore.matches(a, b);
            PairState::new(a.clone(), b.clone(), ignored)
        })
        .collect();
    let pair_ids: Vec<(usize, usize)> =
        tested.iter().map(|(a, b)| (*body_index.get(a).unwrap_or(&usize::MAX), *body_index.get(b).unwrap_or(&usize::MAX))).collect();
    let mut measurements = 0usize;
    let mut budget = 0usize;
    // One copy per position, from the first: the kept copy of position `i` is taken at step `i`.
    let mut kept = kept.into_iter();
    for (step, &x) in positions.iter().enumerate() {
        if cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        let kept_pose = kept.next();
        let mut live_count = 0usize;
        let mut to_measure: Vec<usize> = Vec::new();
        for (p, (st, &pair)) in states.iter().zip(&pair_ids).enumerate() {
            if st.frozen {
                continue;
            }
            live_count += 1;
            if !step_boxes.prunes(step, x, pair, st.min, threshold) {
                to_measure.push(p);
            }
        }
        if live_count == 0 {
            break;
        }
        budget += live_count;
        let seen = if to_measure.is_empty() {
            // A slide has no box-pass pose: still pose it so a held occurrence is refused here.
            if matches!(step_boxes, StepBoxes::Slide { .. }) {
                let _ = pose(s, &motion, x, &cache)?;
            }
            HashMap::new()
        } else {
            let live: Vec<(String, String)> = to_measure.iter().map(|&p| (states[p].a.clone(), states[p].b.clone())).collect();
            let mut t = match kept_pose {
                Some(t) => t,
                None => pose(s, &motion, x, &cache)?,
            };
            let seen = measure(&mut t, &live)?;
            measurements += live.len();
            seen
        };
        let mut measure_iter = to_measure.iter().copied().peekable();
        for (p, st) in states.iter_mut().enumerate() {
            if st.frozen {
                continue;
            }
            if measure_iter.next_if_eq(&p).is_some() {
                let observed = seen.get(&key(&st.a, &st.b)).copied().unwrap_or(Seen::Unchecked);
                if st.observe(x, observed, threshold) && st.ignored {
                    st.close_run();
                    st.frozen = true;
                }
            } else {
                st.observe_clear(x);
            }
        }
    }
    // The copies of positions not measured (every pair stopped early) are let go before refining.
    drop(kept);

    // First contacts: the first position in contact, or with `contact_tolerance` the middle of
    // the interval, halved until it is that small, between it and the clear position before it.
    // Pairs whose intervals are the same are halved together, on one pose; the work stops, the
    // intervals left as they are, when the measurements run out.
    for st in &mut states {
        st.close_run();
    }
    let mut first_contacts: Vec<Option<f64>> = states.iter().map(|st| st.first.map(|(first, _)| first)).collect();
    let mut brackets: Vec<Option<(f64, f64)>> = states
        .iter()
        .map(|st| match (st.first, tolerance) {
            (Some((hi, Some(lo))), Some(_)) => Some((lo, hi)),
            _ => None,
        })
        .collect();
    let mut refinement_truncated = false;
    if let Some(tol) = tolerance {
        for _ in 0..MAX_REFINEMENTS {
            if refinement_truncated {
                break;
            }
            let mut groups: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
            for (i, bracket) in brackets.iter().enumerate() {
                if let Some((lo, hi)) = *bracket
                    && (hi - lo).abs() > tol
                {
                    groups.entry(((lo + hi) / 2.0).to_bits()).or_default().push(i);
                }
            }
            if groups.is_empty() {
                break;
            }
            for (bits, members) in groups {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                if budget >= MAX_MEASUREMENTS {
                    refinement_truncated = true;
                    break;
                }
                let mid = f64::from_bits(bits);
                let listed: Vec<(String, String)> = members.iter().filter_map(|&i| states.get(i)).map(|st| (st.a.clone(), st.b.clone())).collect();
                let mut t = pose(s, &motion, mid, &cache)?;
                let seen = measure(&mut t, &listed)?;
                measurements += listed.len();
                budget += listed.len();
                for (&i, (a, b)) in members.iter().zip(&listed) {
                    let observed = seen.get(&key(a, b)).copied().unwrap_or(Seen::Unchecked);
                    if let Some(bracket) = brackets.get_mut(i) {
                        match (observed.in_contact(threshold), *bracket) {
                            (Some(true), Some((lo, _))) => *bracket = Some((lo, mid)),
                            (Some(false), Some((_, hi))) => *bracket = Some((mid, hi)),
                            // Not measurable here: the interval stays as it is, and is not halved again.
                            _ => {
                                if let (Some((lo, hi)), Some(first)) = (*bracket, first_contacts.get_mut(i)) {
                                    *first = Some((lo + hi) / 2.0);
                                }
                                *bracket = None;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut pairs: Vec<SweepPair> = Vec::new();
    for ((st, first), bracket) in states.into_iter().zip(first_contacts).zip(brackets) {
        let first_contact = match bracket {
            Some((lo, hi)) => Some((lo + hi) / 2.0),
            None => first,
        };
        pairs.push(SweepPair {
            a: st.a,
            b: st.b,
            min_clearance: st.min.map(|(least, _)| least),
            at: st.min.map(|(_, at)| at),
            overlap_intervals: st.intervals,
            first_contact,
            unchecked_steps: st.unchecked,
        });
    }
    pairs.sort_by(|x, y| match (x.min_clearance, y.min_clearance) {
        (Some(m), Some(n)) => m.total_cmp(&n).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => (&x.a, &x.b).cmp(&(&y.a, &y.b)),
    });
    let reply = SweepClearance {
        pairs_tested: pairs.len(),
        pairs,
        steps: positions.len(),
        pairs_culled,
        measurements,
        refinement_truncated,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// Per-thread count of the positions posed, for the tests; no production instrumentation.
#[cfg(test)]
mod pose_counts {
    use std::cell::Cell;

    thread_local! {
        static POSES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record() {
        POSES.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn take() -> usize {
        POSES.with(|c| c.replace(0))
    }
}

#[cfg(test)]
#[path = "sweep_clearance_pose_tests.rs"]
mod pose_tests;
