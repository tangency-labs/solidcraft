//! Sweep clearance (`inspect.sweep_clearance`, #24073): an occurrence slid along a direction, or
//! one of its joints driven, in steps; at each step the bodies of the occurrence are checked
//! against the others as `inspect.clearance` checks pairs. Every position is tried on a copy of
//! the design (the design is not changed). Pairs whose boxes, swept over the whole travel, stay
//! apart are not tested at all; each pair that is tested says its least distance and where, the
//! runs of positions where it overlaps (or is closer than `clearance`) and where it first
//! touches, refined by bisection when asked. With `gap_tolerance` the gap is followed between the
//! positions too ([`between`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use cad_geom::det::DetMath;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use solidcraft_doc::{Document, Feature, FeatureKind};
use solidcraft_geom::Aabb3;
use solidcraft_geom::mesh_distance::box_gap;
use solidcraft_kernel::api::record::Vec3;

use super::CommandSpec;
use super::clearance::PairCache;
use crate::params::{bad, direction3, num, string_list};
use crate::schema::clearance::MAX_CLEARANCE;
use crate::schema::motion_analysis::DeclaredPair;
use crate::schema::sweep_clearance::{MAX_GAP_TOLERANCE, MAX_IGNORED, MAX_STEPS, MIN_GAP_TOLERANCE, SweepClearance, SweepClearanceParams, SweepPair};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

#[path = "sweep_clearance_between.rs"]
mod between;
#[path = "removal_path.rs"]
pub(super) mod removal_path;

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
         bodies?: [bodies of the occurrence, or occurrences inside it] (the moving bodies checked; the rest of it moves with them and is not checked; default: all of them); against?: [bodies or occurrences] (default: every other body); clearance?: mm (default 0: a pair is in contact when it overlaps; with a clearance, also when closer than it); \
         contact_tolerance?: above 0 (refine each pair's first contact by bisection between the last clear position and the first in contact until the interval is no longer than this); \
         ignore_after_contact?: [body, occurrence or [a, b] pair] (such pairs are not tried again after their first contact); \
         gap_tolerance?: mm, at least 0.00001 (follow every pair between the positions too, until its least gap over the whole sweep and every stretch closer than `clearance` are known to this: more positions are measured where a closer pass is not ruled out, so `step` may be coarse. The pair that comes nearest is then listed even when it stays farther apart than `clearance`, and mesh bodies are checked too, on their triangles. Without it, and for a joint that turns, only the positions tried are measured; the reply for such a joint is then not certain) \
         → pairs: [{a (a body of the occurrence), b, min_clearance (least distance over the positions, 0 when they overlap or touch; null when none could be measured), at (the first position where it is reached), \
         overlap_intervals: [[first, last]…] (runs of consecutive positions in contact, in sweep order), first_contact (the first position in contact, refined with contact_tolerance; null when never), unchecked_steps, \
         from, to (where the two bodies are nearest at `at`: the point on a and on b, in world coordinates; absent when they overlap there); \
         with gap_tolerance also min_clearance_at_least (nowhere on the sweep are they closer than this), min_clearance_at_most? (only with exact false: the least gap is no more than this; it may be more than min_clearance, which was measured on the triangles), too_close: [[first, last]…] (every stretch of the sweep where they overlap, by however small a volume, or are closer than `clearance`, in sweep order; a shared part shown to be no thicker than how exactly the two bodies are known, in each of its pieces, is a touch, not an overlap. Each end is at most gap_tolerance outside the true one; two with less than ten times gap_tolerance free between them may be given as one; one no longer than gap_tolerance that goes below `clearance` by less than half of it may be missing, min_clearance_at_least is then below `clearance`, or 0; with exact false an end may be off by twice gap_tolerance, and one of three times that length be missing), \
         certain (false: the least gap lies between min_clearance_at_least and min_clearance, or min_clearance_at_most where that is given, and a stretch may be missing, too long or free somewhere within; also false where they may come as near before `at`, the measurements having run out before that was looked at; where a gap measured on triangles stays so near `clearance` for longer than gap_tolerance that it may be below it or not: without `clearance`, a touch; where the two share, for longer than gap_tolerance, a part that may be no thicker than that but is not shown to be, so that they overlap or only touch; and for a pair in unchecked), uncertain? (why), exact? (false: a pair with a mesh body, measured on triangles)}] (the nearest first); \
         with gap_tolerance also certain (every pair is; false as soon as one is not or is unchecked, and for a joint that turns: then the sweep is not shown to be clear) and unchecked: [{a, b, reason}] (pairs that could not be measured at some position, two solids on their exact faces: never counted as clear); \
         not_checked?: [bodies of the moving occurrence that `bodies` left out: they move with it but none of their pairs was tested; omitted when none]; intended?: [{a, b, reason}] (pairs declared intended, for the session or saved in the design with assembly.intended_contact.add: not tested); steps (positions tried); pairs_tested; pairs_culled (left out: their boxes, swept over the whole travel, stay farther apart than the clearance); measurements; refinement_truncated (only when true: the measurements ran out before every first_contact reached contact_tolerance, so some are the middle of a wider interval); elapsed_ms. \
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
/// copies posed for the boxes are measured rather than posed again, and those within this hold
/// their placed bodies too. The copies past them are kept without ([`set_aside`]).
const MAX_KEPT_PLACEMENTS: usize = 64;
/// Most parts of a design ([`design_parts`]) the copies kept without their placed bodies hold, over
/// every position (each copy has its own design): 10 positions of a design of 10,000, some 100 MB
/// at about 1 kB a part. The positions past them are posed again.
const MAX_KEPT_DESIGN_PARTS: usize = 100_000;
/// Most per-step world boxes (`positions * bodies`) kept across a joint sweep (~96 MB at 48 B each).
const MAX_KEPT_BOXES: usize = 2_000_000;

fn kept_box_limit() -> usize {
    #[cfg(test)]
    if let Some(limit) = pose_counts::kept_box_limit() {
        return limit;
    }
    MAX_KEPT_BOXES
}

/// How many positions of a joint sweep of `s` are kept, from the first, as designs without their
/// placed bodies ([`MAX_KEPT_DESIGN_PARTS`]).
fn kept_design_limit(s: &Session) -> usize {
    #[cfg(test)]
    if let Some(limit) = pose_counts::kept_design_limit() {
        return limit;
    }
    MAX_KEPT_DESIGN_PARTS / design_parts(&s.doc).max(1)
}

/// What a copy of `doc` holds of its own: its features, occurrences and joints, and what its
/// sketches keep besides their points and curves, which copies share.
fn design_parts(doc: &Document) -> usize {
    let in_sketch = |f: &Feature| match &f.kind {
        FeatureKind::Sketch { sketch: k, .. } => {
            let drawn = k.constraints.len() + k.patterns.len() + k.groups.len() + k.links.len() + k.equations.len();
            let offsets = k.offsets.len() + k.freeform_offsets.len() + k.freeform_chain_offsets.len();
            drawn + offsets + k.wires.len() + k.wire_constraints.len()
        }
        _ => 0,
    };
    doc.occurrences.len() + doc.assembly.joints.len() + doc.features.iter().map(|f| 1 + in_sketch(f)).sum::<usize>()
}

/// How the occurrence moves.
enum Motion {
    /// Along a unit direction.
    Slide { occurrence: u64, direction: Vec3 },
    /// By driving a joint.
    Joint { id: u64 },
    /// Along one leg of a route, or of several at once: parts carried as one, their joints not asked.
    Leg(removal_path::Together),
}

impl Motion {
    /// Whether the positions are angles (degrees): of a joint whose first coordinate turns.
    fn turns(&self, s: &Session) -> bool {
        matches!(self, Motion::Joint { id } if s.doc.assembly.joints.iter().any(|j| j.id == *id && j.kind.is_angle(0)))
    }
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
        Motion::Leg(leg) => leg.pose(&mut t, x)?,
    }
    Ok(t)
}

/// `t`, a copy of `s` posed by [`pose`], to keep for later without the bodies placed for it. A
/// scratch copy carries all the pose changed (the design, the moves not captured yet, the joints'
/// placed mark, the model's evaluation) and leaves out its undo step and view caches.
fn set_aside(t: &Session, s: &Session) -> Session {
    let kept = t.scratch();
    unplace(&kept, s);
    kept
}

/// Lets go of the bodies placed for `t`, a posed copy of `s`: when its world is read next, they are
/// placed again for its design, from the placed bodies `s` shares with its copies.
fn unplace(t: &Session, s: &Session) {
    let start = s.world_cache.lock().ok().and_then(|cache| cache.clone());
    if let Ok(mut cache) = t.world_cache.lock() {
        *cache = start;
    }
}

/// What one pair came to at one position.
#[derive(Clone, Copy)]
enum Seen {
    Overlap,
    /// An overlap of triangles, a mesh body's among them, that stand up to `off` (mm) off the
    /// faces. Unless it is `sure`, the bodies may only touch, or be that far apart.
    MeshOverlap {
        off: f64,
        sure: bool,
    },
    /// A shared part that may be no thicker than how exactly the two bodies are known: whether they
    /// overlap or only touch is open. They may be up to `off` (mm) apart. Only with `gap_tolerance`.
    MaybeOverlap {
        off: f64,
    },
    Gap(Gap),
    Unchecked,
}

/// A pair that does not overlap at one position.
#[derive(Clone, Copy)]
struct Gap {
    /// The distance (mm).
    distance: f64,
    /// The nearest point on each body, the one whose name sorts first (as [`key`] orders the
    /// pair) first.
    near: Option<[Vec3; 2]>,
    /// The true distance may be this much more or less: how far the triangles stand off the faces
    /// where it was measured on them. Infinite where that is not known.
    off: f64,
    /// Measured on the exact faces and edges.
    exact: bool,
}

impl Seen {
    /// Whether the pair is in contact: overlapping, or closer than `threshold`.
    fn in_contact(self, threshold: f64) -> Option<bool> {
        match self {
            Seen::Overlap | Seen::MeshOverlap { .. } | Seen::MaybeOverlap { .. } => Some(true),
            Seen::Gap(g) => Some(g.distance < threshold),
            Seen::Unchecked => None,
        }
    }
}

/// The two names, in order, as the key of an unordered pair.
fn key(a: &str, b: &str) -> (String, String) {
    if a <= b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) }
}

/// Calls `visit` for each pair (a moving body, a candidate) whose swept boxes come within
/// `threshold`, in the order of the two lists.
fn each_meeting(swept: &HashMap<String, Aabb3>, moving: &[String], candidates: &[String], threshold: f64, mut visit: impl FnMut(&str, &str)) {
    let candidates: Vec<(&str, &Aabb3)> = candidates.iter().filter_map(|b| Some((b.as_str(), swept.get(b)?))).collect();
    for a in moving {
        let Some(reach) = swept.get(a).map(|ba| ba.inflated(threshold + BOX_SLACK)) else { continue };
        for (b, bb) in &candidates {
            if box_gap(&reach, bb) <= 0.0 {
                visit(a, b);
            }
        }
    }
}

/// Every listed pair of bodies at `t`'s positions, measured by `inspect.clearance` (exact
/// distances and overlaps; every distance, however far).
fn measure(t: &mut Session, pairs: &[(String, String)]) -> Result<HashMap<(String, String), Seen>> {
    Ok(seen_in(&clearances(t, pairs)?))
}

/// What `inspect.clearance` replies for the listed pairs at `t`'s positions, every distance,
/// however far, among it.
fn clearances(t: &mut Session, pairs: &[(String, String)]) -> Result<Value> {
    let list: Vec<Value> = pairs.iter().map(|(a, b)| json!([a, b])).collect();
    super::clearance::clearance(t, &json!({"pairs": list, "clearance": MAX_CLEARANCE}))
}

/// The rows of a list in a reply of `inspect.clearance`.
fn rows<'a>(reply: &'a Value, list: &str) -> impl Iterator<Item = &'a Value> {
    reply.get(list).and_then(Value::as_array).into_iter().flatten()
}

fn text(row: &Value, k: &str) -> String {
    row.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn point(v: Option<&Value>) -> Option<Vec3> {
    let c = v?.as_array()?;
    Some(Vec3::new(c.first()?.as_f64()?, c.get(1)?.as_f64()?, c.get(2)?.as_f64()?))
}

/// What a reply of `inspect.clearance` says of each pair in it.
fn seen_in(reply: &Value) -> HashMap<(String, String), Seen> {
    let mut seen: HashMap<(String, String), Seen> = HashMap::new();
    for o in rows(reply, "overlaps") {
        seen.insert(key(&text(o, "a"), &text(o, "b")), Seen::Overlap);
    }
    for n in rows(reply, "near") {
        if let Some(distance) = n.get("distance_mm").and_then(Value::as_f64) {
            let (a, b) = (text(n, "a"), text(n, "b"));
            // The row's points are on `a` and on `b` as it names them; kept in the order of the key.
            let near = point(n.get("from")).zip(point(n.get("to"))).map(|(p, q)| if a <= b { [p, q] } else { [q, p] });
            let exact = n.get("exact").and_then(Value::as_bool) != Some(false);
            // The reply does not say how far the display triangles stand off the faces.
            let off = if exact { 0.0 } else { f64::INFINITY };
            seen.entry(key(&a, &b)).or_insert(Seen::Gap(Gap { distance, near, off, exact }));
        }
    }
    for u in rows(reply, "unchecked") {
        if u.get("b").is_some_and(Value::is_string) {
            seen.entry(key(&text(u, "a"), &text(u, "b"))).or_insert(Seen::Unchecked);
        }
    }
    seen
}

/// One pair over the sweep.
struct PairState {
    a: String,
    b: String,
    /// The least distance and the position it was first reached at.
    min: Option<(f64, f64)>,
    /// The nearest points of the pair where `min` was reached, on `a` and on `b` (in the order
    /// of the key); none when they overlapped there or the points are not known.
    near: Option<[Vec3; 2]>,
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
        Self { a, b, min: None, near: None, intervals: Vec::new(), run: None, first: None, last_clear: None, unchecked: 0, ignored, frozen: false }
    }

    fn close_run(&mut self) {
        if let Some((first, last)) = self.run.take() {
            self.intervals.push([first, last]);
        }
    }

    /// Takes what was seen at position `x`; true when it is the first position in contact.
    fn observe(&mut self, x: f64, seen: Seen, threshold: f64) -> bool {
        let (distance, near) = match seen {
            Seen::Overlap | Seen::MeshOverlap { .. } | Seen::MaybeOverlap { .. } => (0.0, None),
            Seen::Gap(g) => (g.distance, g.near),
            Seen::Unchecked => {
                self.unchecked += 1;
                self.close_run();
                self.last_clear = None;
                return false;
            }
        };
        if self.min.is_none_or(|(least, _)| distance < least) {
            self.min = Some((distance, x));
            self.near = near;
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

/// Bodies, and pairs of bodies, that are not reported after their first contact, or not at all.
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
fn world_box(b: &solidcraft_doc::ModelBody) -> Aabb3 {
    b.body.exact_bounds().unwrap_or_else(|_| b.outline_bounds())
}

/// What a box of [`sweep_boxes`] is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoxKind {
    /// The body's exact box.
    Exact,
    /// The source part's exact box turned into place: it holds the body, and may be larger.
    Enclosing,
    /// The box of the body's outline, where the kernel gave none: nothing is skipped because of it.
    Outline,
}

/// The culling boxes of `bodies`, in order: rotated lazily placed bodies transform their
/// template's cached exact box ([`solidcraft_kernel::Body::conservative_bounds`]) instead of
/// converting every moving body to an exact SMLib B-rep at every sweep position (#32748). Each
/// box is paired with what it is ([`BoxKind`]). Cold bounds cells are measured in parallel across
/// distinct templates first, and any transient kernel forms created solely for boxing are released
/// immediately afterwards.
fn sweep_boxes(bodies: &[&solidcraft_doc::ModelBody]) -> Vec<(Aabb3, BoxKind)> {
    if bodies.is_empty() {
        return Vec::new();
    }
    let one = |b: &solidcraft_doc::ModelBody| -> (Aabb3, BoxKind) {
        let before = b.body.kernel_forms_snapshot();
        let res = match b.body.conservative_bounds() {
            Ok((bx, true)) => (bx, BoxKind::Exact),
            Ok((bx, false)) => (bx, BoxKind::Enclosing),
            Err(_) => (b.outline_bounds(), BoxKind::Outline),
        };
        b.body.release_kernel_forms_since(before);
        res
    };
    let mut seen = HashSet::new();
    let mut first = Vec::new();
    let mut rest = Vec::new();
    for (i, b) in bodies.iter().enumerate() {
        match b.body.cold_bounds_key() {
            Some(cell) if seen.insert(cell) => first.push(i),
            _ => rest.push(i),
        }
    }
    if first.len() < 2 {
        return bodies.iter().map(|b| one(b)).collect();
    }
    let mut order = first;
    order.extend(rest);
    let measured = solidcraft_kernel::map_on_threads(&order, 16, |&i| bodies.get(i).map(|b| one(b)));
    let mut out: Vec<Option<(Aabb3, BoxKind)>> = vec![None; bodies.len()];
    for (idx, bx) in order.into_iter().zip(measured) {
        if let Some(slot) = out.get_mut(idx) {
            *slot = bx.flatten();
        }
    }
    out.into_iter().zip(bodies).map(|(bx, b)| bx.unwrap_or_else(|| one(b))).collect()
}

/// True when the boxes of `(a, b)` in `row` are finite, non-empty, within `MAX_CLEARANCE`
/// (so `inspect.clearance` would measure the pair rather than dropping it as out of range),
/// and strictly farther apart than `max(threshold, least) + BOX_SLACK`.
fn box_prunes(row: &[Aabb3], (a, b): (usize, usize), min: Option<(f64, f64)>, threshold: f64) -> bool {
    let Some((least, _)) = min.filter(|(d, _)| d.is_finite()) else { return false };
    let (Some(ba), Some(bb)) = (row.get(a), row.get(b)) else { return false };
    if ba.is_empty() || bb.is_empty() {
        return false;
    }
    let gap = box_gap(ba, bb);
    if !gap.is_finite() || gap <= threshold.max(least) + BOX_SLACK {
        return false;
    }
    let u = ba.union(bb);
    let diag = box_gap(&Aabb3 { min: u.min, max: u.min }, &Aabb3 { min: u.max, max: u.max });
    diag.is_finite() && diag < MAX_CLEARANCE - 1.0
}

/// The boxes of the sweep's bodies in `at`, by their place in `body_index`: what [`box_prunes`]
/// reads at one position. They are taken from [`sweep_boxes`]; a box that only encloses its body is
/// measured exactly where a pair is not skipped with it (`unskipped` gives those pairs for a row),
/// so the pairs left are those the exact boxes leave. A body without a box from the kernel keeps an
/// empty one, which skips nothing.
fn state_row(
    at: &solidcraft_doc::ModelState,
    relevant: &HashSet<&str>,
    body_index: &HashMap<String, usize>,
    body_count: usize,
    unskipped: impl Fn(&[Aabb3]) -> Vec<(usize, usize)>,
) -> Vec<Aabb3> {
    let mut row = vec![Aabb3::EMPTY; body_count];
    let (ids, bodies): (Vec<usize>, Vec<&solidcraft_doc::ModelBody>) = at
        .bodies
        .iter()
        .filter(|b| !b.body.is_mesh() && relevant.contains(b.name.as_str()))
        .filter_map(|b| body_index.get(&b.name).map(|&id| (id, b)))
        .unzip();
    let boxes = sweep_boxes(&bodies);
    let mut loose: HashMap<usize, &solidcraft_doc::ModelBody> = HashMap::new();
    for ((id, b), (bx, kind)) in ids.into_iter().zip(bodies).zip(boxes) {
        if kind != BoxKind::Outline {
            row[id] = bx;
        }
        if kind == BoxKind::Enclosing {
            loose.insert(id, b);
        }
    }
    if !loose.is_empty() {
        for (a, b) in unskipped(&row) {
            for id in [a, b] {
                if let Some(body) = loose.remove(&id)
                    && let Ok(exact) = body.body.exact_bounds()
                {
                    row[id] = exact;
                }
            }
        }
    }
    row
}

/// Most bodies a sweep takes in.
fn most_bodies() -> usize {
    #[cfg(test)]
    if let Some(most) = pose_counts::size_limits().0 {
        return most;
    }
    MAX_BODIES
}

/// The design's solid bodies in world placement, and the occurrences each sits in: what a sweep
/// moves and what it checks against.
struct Scene {
    world: Arc<solidcraft_doc::ModelState>,
    paths: HashMap<String, Vec<u64>>,
    /// Mesh bodies are taken too, not only solid ones.
    meshes: bool,
}

impl Scene {
    /// `meshes`: with the mesh bodies.
    fn of(s: &Session, cmd: &str, meshes: bool) -> Result<Self> {
        let world = s.world_state()?;
        let paths = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
        let scene = Scene { world, paths, meshes };
        let most = most_bodies();
        if scene.solid().count() > most {
            return Err(bad(cmd, format!("at most {most} bodies")));
        }
        Ok(scene)
    }

    fn solid(&self) -> impl Iterator<Item = &solidcraft_doc::ModelBody> {
        self.world.bodies.iter().filter(|b| self.meshes || !b.body.is_mesh())
    }

    /// The solid bodies under occurrence `id`.
    fn under(&self, id: u64) -> Vec<String> {
        self.solid().filter(|b| self.paths.get(&b.name).is_some_and(|path| path.contains(&id))).map(|b| b.name.clone()).collect()
    }

    /// A body's name, or an occurrence's id or name, as the solid bodies it means.
    fn resolve(&self, s: &Session, token: &str, cmd: &str) -> Result<HashSet<String>> {
        if self.solid().any(|b| b.name == token) {
            return Ok(HashSet::from([token.to_string()]));
        }
        let id = super::joints::occurrence_id(s, Some(&Value::String(token.to_string())), cmd)
            .map_err(|_| bad(cmd, format!("no body or occurrence `{token}`")))?;
        let names = if id == 0 { Vec::new() } else { self.under(id) };
        if names.is_empty() {
            return Err(bad(cmd, format!("`{token}` holds no solid body")));
        }
        Ok(names.into_iter().collect())
    }

    /// The bodies the moving ones are checked against: those `against` names (sorted), or by
    /// default every other solid body but component envelopes.
    fn against(&self, s: &Session, against: Option<Vec<String>>, moving: &HashSet<&str>, cmd: &str) -> Result<Vec<String>> {
        let Some(tokens) = against else {
            let envelopes = super::envelopes::Envelopes::of(s, &self.world);
            return Ok(self
                .solid()
                .filter(|b| !moving.contains(b.name.as_str()) && envelopes.by_default(&b.name, false))
                .map(|b| b.name.clone())
                .collect());
        };
        let mut out: Vec<String> = Vec::new();
        for token in tokens {
            for name in self.resolve(s, &token, cmd)? {
                if !moving.contains(name.as_str()) && !out.contains(&name) {
                    out.push(name);
                }
            }
        }
        out.sort();
        Ok(out)
    }
}

/// One sweep as it was asked for: how the occurrence moves, the positions tried, and what is
/// checked against what.
struct Sweep {
    /// The command that asks, for what it refuses.
    cmd: &'static str,
    motion: Motion,
    positions: Vec<f64>,
    step: f64,
    /// A pair closer than this is in contact.
    threshold: f64,
    contact_tolerance: Option<f64>,
    /// `gap_tolerance` was given for a motion that is not followed between its positions.
    unfollowed: bool,
    cache: Arc<Mutex<PairCache>>,
    scene: Scene,
    /// Every body of the occurrence, and those of them that are checked.
    whole: Vec<String>,
    moving: Vec<String>,
    /// The bodies they are checked against.
    candidates: Vec<String>,
    ignore: Ignore,
    /// The pairs that are not checked at all.
    excluded: Ignore,
    /// When the search between the positions is to end. `None`: it has its own time.
    until: Option<web_time::Instant>,
}

impl Sweep {
    /// Whether the positions go up.
    fn forward(&self) -> bool {
        self.positions.first().zip(self.positions.last()).is_none_or(|(from, to)| from <= to)
    }
}

/// What the pairs came to, before the first contacts are refined.
struct Tried {
    states: Vec<PairState>,
    intended: Vec<DeclaredPair>,
    pairs_culled: usize,
    /// The measurements made, and those counted against [`MAX_MEASUREMENTS`].
    measurements: usize,
    budget: usize,
    /// With `gap_tolerance`, each pair's gap over the whole sweep.
    gaps: Option<between::Gaps>,
}

/// Takes the pairs declared intended, for the session or saved in the design (#32248), out of
/// `tested`: they are not tested but listed apart, with why. `Declared` indexes the declarations,
/// so each pair costs a few hash probes however many are saved, and the pair limit still counts
/// the rest.
fn declared_apart(s: &Session, tested: &mut Vec<(String, String)>) -> Vec<DeclaredPair> {
    let declared = super::interference::Declared::new(s);
    let mut intended = Vec::new();
    tested.retain(|(a, b)| match declared.reason(a, b) {
        Some(reason) => {
            intended.push(DeclaredPair { a: a.clone(), b: b.clone(), reason: reason.to_string() });
            false
        }
        None => true,
    });
    intended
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
    let contact_tolerance = optional("contact_tolerance", true, 1e6)?;
    let gap_tolerance = optional("gap_tolerance", true, MAX_GAP_TOLERANCE)?;
    if gap_tolerance.is_some_and(|t| t < MIN_GAP_TOLERANCE) {
        return Err(bad(CMD, format!("`gap_tolerance` must be at least {MIN_GAP_TOLERANCE}: a gap is measured no finer")));
    }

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

    // Only a slide is followed between its positions so far. A joint that turns is measured at them
    // alone, as without `gap_tolerance`, and the reply says so and is not certain.
    let unfollowed = gap_tolerance.is_some() && motion.turns(s);
    let gap_tolerance = gap_tolerance.filter(|_| !unfollowed);

    // Without `gap_tolerance` mesh bodies are left out, as they always were.
    let scene = Scene::of(s, CMD, gap_tolerance.is_some())?;
    let whole = scene.under(occurrence);
    if whole.is_empty() {
        return Err(bad(CMD, "the occurrence holds no solid body to sweep"));
    }
    // The bodies checked: all of the occurrence's, or the ones `bodies` names. The others still
    // move with it, and are not what it is checked against either.
    let moving: Vec<String> = if given("bodies") {
        let mut chosen: HashSet<String> = HashSet::new();
        let tokens = string_list(CMD, p, "bodies")?;
        if tokens.is_empty() {
            return Err(bad(CMD, "`bodies` must name at least one body of the moving occurrence: leave it out to check all of them"));
        }
        for token in tokens {
            let named = scene.resolve(s, &token, CMD)?;
            let inside: Vec<String> = whole.iter().filter(|b| named.contains(*b)).cloned().collect();
            if inside.is_empty() {
                return Err(bad(CMD, format!("`bodies`: `{token}` is not a body of the moving occurrence")));
            }
            chosen.extend(inside);
        }
        whole.iter().filter(|b| chosen.contains(*b)).cloned().collect()
    } else {
        whole.clone()
    };
    let whole_set: HashSet<&str> = whole.iter().map(String::as_str).collect();
    let against = if given("against") { Some(string_list(CMD, p, "against")?) } else { None };
    let candidates = scene.against(s, against, &whole_set, CMD)?;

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
                    Value::String(name) => ignore.names.extend(scene.resolve(s, name, CMD)?),
                    Value::Array(two) => match two.as_slice() {
                        [Value::String(x), Value::String(y)] => ignore.pairs.push((scene.resolve(s, x, CMD)?, scene.resolve(s, y, CMD)?)),
                        _ => return Err(bad(CMD, message)),
                    },
                    _ => return Err(bad(CMD, message)),
                }
            }
        }
    }

    // The sweep's own pair cache, which keeps the bodies' triangle sets too until the sweep ends.
    let cache = Arc::new(Mutex::new(PairCache::keeping_sets()));
    let sweep = Sweep {
        cmd: CMD,
        motion,
        positions,
        step,
        threshold,
        contact_tolerance,
        unfollowed,
        cache,
        scene,
        whole,
        moving,
        candidates,
        ignore,
        excluded: Ignore::default(),
        until: None,
    };
    let tried = match gap_tolerance {
        Some(tolerance) => between::tried(s, &sweep, tolerance)?,
        None => sampled(s, &sweep)?,
    };
    answer(s, &sweep, tried, started)
}

/// The pairs of `sweep` measured at its positions, and only there.
fn sampled(s: &Session, sweep: &Sweep) -> Result<Tried> {
    let Sweep { motion, positions, threshold, cache, scene, whole, moving, candidates, ignore, .. } = sweep;
    let threshold = *threshold;
    let cancelled = solidcraft_kernel::watch::cancelled;
    let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();

    // For a slide, verify joints do not hold the occurrence in place before computing boxes or
    // measuring position 0 (#32749). Keep the posed copy so that position is not posed again.
    let mut slide_kept: Option<(usize, Session)> = None;
    if matches!(motion, Motion::Slide { .. })
        && let Some((idx, &x)) = positions.iter().enumerate().find(|(_, x)| **x != 0.0)
    {
        if cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        slide_kept = Some((idx, pose(s, motion, x, cache)?));
    }

    // Each body's box over the whole travel: bodies whose boxes stay apart are never tested.
    // The first pass uses conservative boxes; if any surviving pair involves an inexact rotated
    // box, a second pass recomputes exact bounds for only those surviving bodies (keeping their
    // kernel forms for measurement) so `tested` matches exact-box culling without paying to convert
    // bodies already culled by the broad pass.
    // Each body's box at each position is kept as well, exact for every body of a tested pair: a
    // pair is skipped at the positions where it cannot be in contact nor beat the least distance
    // already measured for it.
    let relevant: HashSet<&str> = moving.iter().chain(candidates).map(String::as_str).collect();
    let mut body_index: HashMap<String, usize> = HashMap::with_capacity(moving.len() + candidates.len());
    for name in moving.iter().chain(candidates) {
        let next = body_index.len();
        body_index.entry(name.clone()).or_insert(next);
    }
    let body_count = body_index.len();
    let mut swept: HashMap<String, Aabb3> = HashMap::new();
    let mut inexact: HashSet<String> = HashSet::new();
    // A joint sweep's copies, posed for the boxes, in the order of `positions`: the first of them
    // are measured below instead of being posed again. They are the same copies: each pose starts
    // from `s.scratch()` (nothing changes `s` meanwhile) and the drive resets every trial to that
    // design, so a position depends on `s` and `x` alone; what the copies share is keyed by
    // content (placed bodies by source body and matrix bits, the sweep's pairs by geometry key,
    // which the boxes do not touch), and the world the measurement reads is the one the box pass
    // placed, or for the copies past `keep_placed` one placed again from the same design and model
    // with the same function.
    let mut kept: Vec<Session> = Vec::new();
    let keep_placed = MAX_KEPT_PLACEMENTS.checked_div(whole.len()).unwrap_or(0);
    let slide_range = positions.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &x| (lo.min(x), hi.max(x)));
    let slide_reach = |name: &str, bx: &Aabb3, direction: Vec3| {
        if moving_set.contains(name) { shifted(bx, direction * slide_range.0).union(&shifted(bx, direction * slide_range.1)) } else { *bx }
    };
    let box_limit = kept_box_limit();
    let is_slide = matches!(motion, Motion::Slide { .. });
    let mut joint_rows: Vec<Vec<Aabb3>> = match motion {
        Motion::Slide { direction, .. } => {
            let bodies: Vec<&solidcraft_doc::ModelBody> = scene.solid().filter(|b| relevant.contains(b.name.as_str())).collect();
            let boxes = sweep_boxes(&bodies);
            if cancelled() {
                return Err(bad(CMD, "cancelled"));
            }
            for (b, (bx, kind)) in bodies.into_iter().zip(boxes) {
                if kind == BoxKind::Enclosing {
                    inexact.insert(b.name.clone());
                }
                swept.insert(b.name.clone(), slide_reach(&b.name, &bx, *direction));
            }
            Vec::new()
        }
        Motion::Joint { .. } | Motion::Leg(_) => {
            let keep_designs = kept_design_limit(s);
            let mut rows: Vec<Vec<Aabb3>> = Vec::with_capacity(positions.len().min(box_limit.checked_div(body_count).unwrap_or(0)));
            for (idx, &x) in positions.iter().enumerate() {
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                let t = pose(s, motion, x, cache)?;
                let at = t.world_state()?;
                let bodies: Vec<&solidcraft_doc::ModelBody> =
                    at.bodies.iter().filter(|b| !b.body.is_mesh() && relevant.contains(b.name.as_str())).collect();
                let boxes = sweep_boxes(&bodies);
                if cancelled() {
                    return Err(bad(CMD, "cancelled"));
                }
                let keep_row = (rows.len() + 1).saturating_mul(body_count) <= box_limit;
                let mut row = if keep_row { vec![Aabb3::EMPTY; body_count] } else { Vec::new() };
                for (b, (bx, kind)) in bodies.into_iter().zip(boxes) {
                    if kind == BoxKind::Enclosing {
                        inexact.insert(b.name.clone());
                    }
                    if keep_row
                        && kind != BoxKind::Outline
                        && let Some(&id) = body_index.get(&b.name)
                    {
                        row[id] = bx;
                    }
                    let entry = swept.entry(b.name.clone()).or_insert(Aabb3::EMPTY);
                    *entry = entry.union(&bx);
                }
                if keep_row {
                    rows.push(row);
                }
                // Kept from the first position on without a gap: copy `i` is position `i`. A drive
                // that built bodies again (a feature reading where a part is placed) left a model
                // of its own, as heavy as placed bodies: that position is posed again.
                if idx < keep_placed {
                    kept.push(t);
                } else if kept.len() == idx && idx < keep_designs && Arc::ptr_eq(&t.model.state(), &s.model.state()) {
                    kept.push(set_aside(&t, s));
                }
            }
            rows
        }
    };
    #[cfg(test)]
    pose_counts::record_kept_rows(joint_rows.len());
    // The bodies to box exactly are noted without keeping the pairs of these larger boxes: there
    // can be far more of them than the exact boxes leave.
    let mut refine: HashSet<String> = HashSet::new();
    if !inexact.is_empty() {
        each_meeting(&swept, moving, candidates, threshold, |a, b| {
            for name in [a, b] {
                if inexact.contains(name) && !refine.contains(name) {
                    refine.insert(name.to_string());
                }
            }
        });
    }
    if !refine.is_empty() {
        for name in &refine {
            swept.remove(name);
        }
        match motion {
            Motion::Slide { direction, .. } => {
                for b in scene.solid().filter(|b| refine.contains(&b.name)) {
                    if cancelled() {
                        return Err(bad(CMD, "cancelled"));
                    }
                    let bx = world_box(b);
                    swept.insert(b.name.clone(), slide_reach(&b.name, &bx, *direction));
                }
            }
            Motion::Joint { .. } | Motion::Leg(_) => {
                let mut accumulate = |idx: usize, at: &solidcraft_doc::ModelState| -> Result<()> {
                    for b in at.bodies.iter().filter(|b| !b.body.is_mesh() && refine.contains(&b.name)) {
                        if cancelled() {
                            return Err(bad(CMD, "cancelled"));
                        }
                        let exact = b.body.exact_bounds().ok();
                        if let (Some(row), Some(&id), Some(bx)) = (joint_rows.get_mut(idx), body_index.get(&b.name), exact) {
                            row[id] = bx;
                        }
                        let bx = exact.unwrap_or_else(|| b.outline_bounds());
                        let entry = swept.entry(b.name.clone()).or_insert(Aabb3::EMPTY);
                        *entry = entry.union(&bx);
                    }
                    Ok(())
                };
                for (idx, &x) in positions.iter().enumerate() {
                    if cancelled() {
                        return Err(bad(CMD, "cancelled"));
                    }
                    if let Some(t) = kept.get(idx) {
                        let at = t.world_state()?;
                        accumulate(idx, &at)?;
                        if idx >= keep_placed {
                            unplace(t, s);
                        }
                    } else {
                        let t = pose(s, motion, x, cache)?;
                        let at = t.world_state()?;
                        accumulate(idx, &at)?;
                    }
                }
            }
        }
    }
    let mut tested: Vec<(String, String)> = Vec::new();
    each_meeting(&swept, moving, candidates, threshold, |a, b| tested.push((a.to_string(), b.to_string())));
    let pairs_culled = (moving.len() * candidates.len()).saturating_sub(tested.len());
    let intended = declared_apart(s, &mut tested);
    if tested.len() > MAX_PAIRS {
        return Err(bad(CMD, format!("{} pairs to test, at most {MAX_PAIRS}: narrow `against` or `bodies`", tested.len())));
    }
    if tested.len().saturating_mul(positions.len()) > MAX_MEASUREMENTS {
        return Err(bad(
            CMD,
            format!(
                "{} pairs at {} positions is more than {MAX_MEASUREMENTS} measurements: raise `step` or narrow `against` or `bodies`",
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
        let live_count = states.iter().filter(|st| !st.frozen).count();
        if live_count == 0 {
            break;
        }
        budget += live_count;
        // For `Slide`, pose the position first and read its world boxes from the posed state so
        // parts carried along by joints, pattern copies, or mirrors are never pruned using stale
        // start-pose boxes; measure any unpruned pairs on that same pose.
        let mut slide_pose: Option<Session> = None;
        let slide_row: Vec<Aabb3> = if is_slide {
            // The trial copy posed above for the held-occurrence check is this position's own
            // (#32749): it is not posed a second time.
            let t = match slide_kept.take_if(|(i, _)| *i == step) {
                Some((_, t)) => t,
                None => pose(s, motion, x, cache)?,
            };
            let row = if states.iter().any(|st| !st.frozen && st.min.is_some_and(|(d, _)| d.is_finite())) {
                let at = t.world_state()?;
                state_row(&at, &relevant, &body_index, body_count, |row| {
                    let live = states.iter().zip(&pair_ids).filter(|(st, _)| !st.frozen);
                    live.filter(|&(st, &pair)| !box_prunes(row, pair, st.min, threshold)).map(|(_, &pair)| pair).collect()
                })
            } else {
                Vec::new()
            };
            slide_pose = Some(t);
            row
        } else {
            Vec::new()
        };
        let row_ref: Option<&[Aabb3]> =
            if is_slide { (!slide_row.is_empty()).then_some(slide_row.as_slice()) } else { joint_rows.get(step).map(Vec::as_slice) };
        let mut to_measure: Vec<usize> = Vec::new();
        for (p, (st, &pair)) in states.iter().zip(&pair_ids).enumerate() {
            if st.frozen {
                continue;
            }
            if !row_ref.is_some_and(|row| box_prunes(row, pair, st.min, threshold)) {
                to_measure.push(p);
            }
        }
        let seen = if to_measure.is_empty() {
            HashMap::new()
        } else {
            let live: Vec<(String, String)> = to_measure.iter().map(|&p| (states[p].a.clone(), states[p].b.clone())).collect();
            let mut t = match slide_pose.or(kept_pose) {
                Some(t) => t,
                None => pose(s, motion, x, cache)?,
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
    drop(slide_kept);
    Ok(Tried { states, intended, pairs_culled, measurements, budget, gaps: None })
}

/// The reply of `sweep` from what its pairs came to: refines the first contacts when asked, and
/// lists the pairs, the nearest first.
fn answer(s: &Session, sweep: &Sweep, tried: Tried, started: web_time::Instant) -> Result<Value> {
    let Sweep { motion, positions, step, threshold, contact_tolerance: tolerance, cache, whole, moving, .. } = sweep;
    let (threshold, tolerance) = (*threshold, *tolerance);
    let cancelled = solidcraft_kernel::watch::cancelled;
    let Tried { mut states, intended, pairs_culled, mut measurements, mut budget, mut gaps } = tried;

    // First contacts: the first position in contact, or with `contact_tolerance` the middle of
    // the interval, halved until it is that small, between it and the clear position before it.
    // Pairs whose intervals are the same are halved together, on one pose; the work stops, the
    // intervals left as they are, when the measurements run out.
    for st in &mut states {
        st.close_run();
    }
    let mut first_contacts: Vec<Option<f64>> = states.iter().map(|st| st.first.map(|(first, _)| first)).collect();
    // A pair measured on triangles keeps what `gap_tolerance` found: only exact faces are halved.
    let on_triangles = |i: usize| gaps.as_ref().and_then(|g| g.pairs.get(i)).is_some_and(|b| !b.exact);
    let mut brackets: Vec<Option<(f64, f64)>> = states
        .iter()
        .enumerate()
        .map(|(i, st)| match (st.first, tolerance) {
            (Some((hi, Some(lo))), Some(_)) if !on_triangles(i) => Some((lo, hi)),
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
                let mut t = pose(s, motion, mid, cache)?;
                // With `gap_tolerance`, told apart as the search between the positions did.
                let seen = if gaps.is_some() { between::measure_solids(&mut t, &listed)? } else { measure(&mut t, &listed)? };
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
                                if let (Some(gaps), Some(st)) = (gaps.as_mut(), states.get_mut(i)) {
                                    gaps.missed(i, [a, b], mid);
                                    st.unchecked += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let (mut betweens, unchecked, whole_uncertain, left_out) = match gaps {
        Some(gaps) => (gaps.pairs.into_iter().map(Some).collect(), Some(gaps.unchecked), gaps.uncertain, gaps.left_out),
        None => (Vec::new(), None, None, Vec::new()),
    };
    betweens.resize_with(states.len(), || None);
    let certain = unchecked.as_ref().map(|unchecked| {
        unchecked.is_empty() && whole_uncertain.is_none() && left_out.is_empty() && betweens.iter().flatten().all(|b| b.uncertain.is_none())
    });
    let mut pairs: Vec<SweepPair> = Vec::new();
    for (((mut st, first), bracket), between) in states.into_iter().zip(first_contacts).zip(brackets).zip(betweens) {
        if let Some(between) = &between {
            (st.min, st.near) = between.least.map_or((None, None), |(least, at, near)| (Some((least, at)), near));
        }
        let first_contact = match bracket {
            Some((lo, hi)) => Some((lo + hi) / 2.0),
            None => first,
        };
        // The points are in the order of the pair's key; the reply gives them as `a` and `b`.
        let [near_a, near_b] = match st.near {
            Some([p, q]) if st.a <= st.b => [Some([p.x, p.y, p.z]), Some([q.x, q.y, q.z])],
            Some([p, q]) => [Some([q.x, q.y, q.z]), Some([p.x, p.y, p.z])],
            None => [None, None],
        };
        pairs.push(SweepPair {
            a: st.a,
            b: st.b,
            min_clearance: st.min.map(|(least, _)| least),
            at: st.min.map(|(_, at)| at),
            from: near_a,
            to: near_b,
            overlap_intervals: st.intervals,
            first_contact,
            unchecked_steps: st.unchecked,
            min_clearance_at_least: between.as_ref().and_then(|b| b.at_least),
            min_clearance_at_most: between.as_ref().and_then(|b| b.at_most),
            exact: between.as_ref().and_then(|b| (!b.exact).then_some(false)),
            certain: between.as_ref().map(|b| b.uncertain.is_none()),
            uncertain: between.as_ref().and_then(|b| b.uncertain).map(str::to_string),
            too_close: between.map(|b| b.too_close),
        });
    }
    pairs.sort_by(|x, y| match (x.min_clearance, y.min_clearance) {
        (Some(m), Some(n)) => m.total_cmp(&n).then_with(|| (&x.a, &x.b).cmp(&(&y.a, &y.b))),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => (&x.a, &x.b).cmp(&(&y.a, &y.b)),
    });
    let moving_set: HashSet<&str> = moving.iter().map(String::as_str).collect();
    let not_checked: Vec<String> = whole.iter().filter(|b| !moving_set.contains(b.as_str())).cloned().collect();
    let unit = if motion.turns(s) { "degrees" } else { "mm" };
    let certain = certain.or(sweep.unfollowed.then_some(false));
    let left_out: String = left_out.iter().flat_map(|why| [" ", *why]).collect();
    let unfollowed = if sweep.unfollowed { " `gap_tolerance` follows a slide only: this joint turns." } else { "" };
    let reply = SweepClearance {
        pairs_tested: pairs.len(),
        pairs,
        intended,
        not_checked,
        steps: positions.len(),
        pairs_culled,
        measurements,
        refinement_truncated,
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
        sampling: match certain.filter(|_| !sweep.unfollowed) {
            None => format!(
                "Measured only at the {} positions tried, at most {step} {unit} apart: a closer pass between two positions is not ruled out.{unfollowed}",
                positions.len()
            ),
            Some(true) => format!(
                "Measured at the {} positions tried and between them wherever a closer pass was not ruled out: each `min_clearance` and each end of `too_close` is known to `gap_tolerance`.",
                positions.len()
            ),
            Some(false) => format!(
                "Measured at the {} positions tried and between them, but not every pair is settled: where `certain` is false the least gap lies between `min_clearance_at_least` and `min_clearance` (`min_clearance_at_most` where `exact` is false), and a pair in `unchecked` is not known to be clear.{left_out}",
                positions.len()
            ),
        },
        certain,
        unchecked,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// Where a slide stops (`occurrence.move` with `until_contact`, #32341).
pub(super) struct Seat {
    /// How far the occurrence can move along the direction, at most the travel asked for.
    pub travel: f64,
    /// The pair it meets there: a body of the occurrence, then the other. `None`: it met nothing
    /// within the travel.
    pub stopped_by: Option<(String, String)>,
    /// Pairs touching or within the clearance where it starts: they stop it only where the move
    /// would bring them closer.
    pub touching_at_start: Vec<(String, String)>,
    /// Pairs overlapping where it starts: they do not stop it.
    pub overlapping_at_start: Vec<(String, String)>,
    /// Pairs that could not be measured (a mesh or open body): they do not stop it.
    pub unchecked: Vec<(String, String)>,
}

/// When a followed pair counts as met over a stretch of the slide.
enum Meets {
    /// The stretch's swept volume shares volume with the other body.
    Overlap,
    /// The swept volume comes closer to the other body than this (mm).
    Within(f64),
}

/// A pair [`seat`] follows: indexes into the moving bodies and the others, and when it is met.
struct Followed {
    moving: usize,
    other: usize,
    meets: Meets,
}

/// The least volume (mm³) that counts as two bodies sharing volume, for bodies of the sizes of
/// `a` and `b`: below it a face the slide runs along is contact, not overlap.
fn shared_volume_floor(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> f64 {
    1e-9 * a.size().max(b.size()).max(1.0).det_powi(3)
}

/// Whether `a` and `b` share volume, as `inspect.interference` measures it. `Err`: it could not
/// be told, with why.
fn shares_volume(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> std::result::Result<bool, String> {
    parts_share_volume(std::slice::from_ref(a), b)
}

/// [`shares_volume`] of the solid the `parts` make up together. What each shares is added before
/// it is held against the floor: a contact where several parts meet is split between them.
fn parts_share_volume(parts: &[solidcraft_kernel::Body], b: &solidcraft_kernel::Body) -> std::result::Result<bool, String> {
    let floor = parts.iter().map(|a| shared_volume_floor(a, b)).fold(0.0, f64::max);
    let mut shared = 0.0;
    for a in parts {
        shared += shared_volume(a, b, floor)?;
        if shared > floor {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The volume (mm³) `a` and `b` share; one the kernel could not check counts only above `floor`.
fn shared_volume(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, floor: f64) -> std::result::Result<f64, String> {
    match super::interference::measure_overlap(
        a,
        b,
        solidcraft_kernel::measure_mass,
        |m| super::interference::impossible_overlap(m, a, b),
        |v| v > floor,
        true,
        || false,
    ) {
        super::interference::OverlapOutcome::Empty => Ok(0.0),
        super::interference::OverlapOutcome::Measured(m) => Ok(m.volume),
        super::interference::OverlapOutcome::Unchecked { reason, .. } => Err(reason),
    }
}

/// The least distance between the faces, edges and vertices of `a` and `b` (mm), the kernel's own
/// exact minimum, as Measure takes it between two whole bodies. It is the distance between the
/// bodies unless one holds the other, which [`shares_volume`] tells. `Err`: it could not be
/// measured, with why.
fn gap(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> std::result::Result<f64, String> {
    let (faces, to): (Vec<usize>, Vec<usize>) = ((0..a.face_count()).collect(), (0..b.face_count()).collect());
    match solidcraft_kernel::faces_closest(a, &faces, b, &to) {
        Ok(Some(d)) => Ok(d.distance),
        Ok(None) => Err("a mesh body has no exact faces to measure".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// How far the occurrence placed at `path` can slide along the unit world `direction`, up to
/// `travel` mm, before one of its bodies comes within `clearance` of a body of `against` (bodies or
/// occurrences; default every other solid body). Nothing is moved: the design is not changed.
///
/// The test is exact and continuous. Over the first `t` mm of the slide a moving body passes
/// through its swept volume ([`solidcraft_kernel::swept_volume`]); the slide meets another body
/// within those `t` mm exactly when that volume shares volume with it, or comes closer than the
/// clearance. That grows with `t`, so the first contact is found by halving `t` until the last
/// clear length and the first one in contact are `tolerance` apart; the stop is the clear one.
/// Where the kernel does not join that volume directly ([`solidcraft_kernel::swept_volume_direct`];
/// a ring on its edge moved a little), its parts are tested one by one ([`solidcraft_kernel::swept_parts`]): together they are the same.
/// No part is passed through, however thin, and no contact is missed between samples.
///
/// Where it starts, a pair that overlaps is left out (a plug partly in its socket is pushed on);
/// a pair that touches, or is already within the clearance, stops it only where the slide would
/// bring the two closer than they are: into each other, for a touching pair. Mesh and open bodies
/// are listed as not measured and never stop it.
#[allow(clippy::too_many_arguments)]
pub(super) fn seat(
    s: &Session,
    path: &[u64],
    direction: Vec3,
    travel: f64,
    against: Option<Vec<String>>,
    clearance: f64,
    tolerance: f64,
    cmd: &str,
) -> Result<Seat> {
    let scene = Scene::of(s, cmd, false)?;
    let at_path = |name: &str| scene.paths.get(name).is_some_and(|p| p.starts_with(path));
    let moving: Vec<&solidcraft_doc::ModelBody> = scene.solid().filter(|b| at_path(&b.name)).collect();
    if moving.is_empty() {
        return Err(bad(cmd, "the occurrence holds no solid body to stop at contact"));
    }
    let moving_set: HashSet<&str> = moving.iter().map(|b| b.name.as_str()).collect();
    let listed = against.clone();
    let candidates = scene.against(s, against, &moving_set, cmd)?;
    let others: Vec<&solidcraft_doc::ModelBody> = candidates.iter().filter_map(|n| scene.world.body(n)).collect();
    // What the moving bodies' boxes reach over the whole slide: only bodies that box meets can be met.
    let reach = |b: &solidcraft_doc::ModelBody| {
        let bx = world_box(b);
        bx.union(&shifted(&bx, direction * travel)).inflated(clearance + BOX_SLACK)
    };
    let reaches: Vec<Aabb3> = moving.iter().map(|b| reach(b)).collect();
    let meets_box = |bx: &Aabb3| reaches.iter().any(|r| box_gap(r, bx) <= 0.0);
    let mut seat = Seat { travel, stopped_by: None, touching_at_start: Vec::new(), overlapping_at_start: Vec::new(), unchecked: Vec::new() };
    // Meshes have no exact faces to sweep or measure: each one in the way is listed, never a stop.
    let mesh_listed = |b: &solidcraft_doc::ModelBody| match &listed {
        None => true,
        Some(tokens) => tokens.iter().any(|t| {
            *t == b.name
                || super::joints::occurrence_id(s, Some(&Value::String(t.clone())), cmd)
                    .is_ok_and(|id| id != 0 && scene.paths.get(&b.name).is_some_and(|p| p.contains(&id)))
        }),
    };
    for b in scene.world.bodies.iter().filter(|b| b.body.is_mesh()) {
        if at_path(&b.name) {
            // A moving mesh: listed against each body its slide could reach.
            let r = reach(b);
            for o in others.iter().filter(|o| box_gap(&r, &world_box(o)) <= 0.0) {
                seat.unchecked.push((b.name.clone(), o.name.clone()));
            }
        } else if mesh_listed(b) && meets_box(&world_box(b)) {
            for (m, r) in moving.iter().zip(&reaches) {
                if box_gap(r, &world_box(b)) <= 0.0 {
                    seat.unchecked.push((m.name.clone(), b.name.clone()));
                }
            }
        }
    }
    let mut followed: Vec<Followed> = Vec::new();
    for (i, r) in reaches.iter().enumerate() {
        for (j, b) in others.iter().enumerate() {
            if box_gap(r, &world_box(b)) > 0.0 {
                continue;
            }
            if followed.len() >= MAX_PAIRS {
                return Err(bad(cmd, format!("more than {MAX_PAIRS} pairs to check: narrow `until_contact.against`")));
            }
            followed.push(Followed { moving: i, other: j, meets: Meets::Overlap });
        }
    }
    let name = |f: &Followed| {
        (moving.get(f.moving).map(|b| b.name.clone()).unwrap_or_default(), others.get(f.other).map(|b| b.name.clone()).unwrap_or_default())
    };
    let cancelled = || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());
    // Where it starts: every pair is sorted before anything returns.
    let mut kept: Vec<Followed> = Vec::new();
    for mut f in followed {
        if cancelled() {
            return Err(bad(cmd, "cancelled"));
        }
        let (Some(a), Some(b)) = (moving.get(f.moving), others.get(f.other)) else { continue };
        match shares_volume(&a.body, &b.body) {
            Err(_) => seat.unchecked.push(name(&f)),
            Ok(true) => seat.overlapping_at_start.push(name(&f)),
            Ok(false) => match gap(&a.body, &b.body) {
                Err(_) => seat.unchecked.push(name(&f)),
                Ok(d) if d <= tolerance => {
                    seat.touching_at_start.push(name(&f));
                    kept.push(f);
                }
                Ok(d) if d - clearance <= tolerance => {
                    // Within the clearance already: met only where the slide brings it closer.
                    seat.touching_at_start.push(name(&f));
                    f.meets = Meets::Within(d - tolerance);
                    kept.push(f);
                }
                Ok(_) => {
                    if clearance > 0.0 {
                        f.meets = Meets::Within(clearance);
                    }
                    kept.push(f);
                }
            },
        }
    }
    if kept.is_empty() {
        return Ok(seat);
    }
    // The first followed pair met over the first `t` mm, if any.
    let mut sweeps = 0usize;
    // The moving bodies whose sweep did not join: over the next lengths their parts are asked for
    // at once, not after another union that fails.
    let mut apart = vec![false; moving.len()];
    let mut met = |t: f64| -> Result<Option<usize>> {
        if cancelled() {
            return Err(bad(cmd, "cancelled"));
        }
        sweeps += 1;
        if sweeps > MAX_REFINEMENTS + 1 {
            return Err(bad(cmd, "the stop was not found within the halvings allowed: raise `until_contact.tolerance`"));
        }
        let motion = solidcraft_kernel::api::sweep::SolidMotion::Slide { by: direction * t };
        let mut swept: Vec<Option<Vec<solidcraft_kernel::Body>>> = vec![None; moving.len()];
        for (k, f) in kept.iter().enumerate() {
            let (Some(a), Some(b)) = (moving.get(f.moving), others.get(f.other)) else { continue };
            let (Some(slot), Some(apart)) = (swept.get_mut(f.moving), apart.get_mut(f.moving)) else { continue };
            if slot.is_none() {
                let refused = |e| bad(cmd, format!("{} could not be swept along the move to find where it stops: {e}", a.name));
                let joined = if *apart { None } else { Some(solidcraft_kernel::swept_volume_direct(&a.body, &motion)) };
                let parts = match joined {
                    Some(Ok(volume)) => vec![volume],
                    Some(Err(_)) if cancelled() => return Err(bad(cmd, "cancelled")),
                    Some(Err(e)) => {
                        let parts = solidcraft_kernel::swept_parts(&a.body, &motion).map_err(|_| refused(e))?;
                        *apart = true;
                        parts
                    }
                    None => solidcraft_kernel::swept_parts(&a.body, &motion).map_err(refused)?,
                };
                *slot = Some(parts);
            }
            let Some(parts) = slot.as_deref() else { continue };
            let hit = match f.meets {
                Meets::Overlap => parts_share_volume(parts, &b.body),
                // Within the clearance, or sharing volume: one holding the other is no gap.
                Meets::Within(limit) => parts
                    .iter()
                    .try_fold(false, |near, part| Ok(near || gap(part, &b.body)? < limit))
                    .and_then(|near| if near { Ok(true) } else { parts_share_volume(parts, &b.body) }),
            }
            .map_err(|why| bad(cmd, format!("whether {} meets {} on the way could not be measured: {why}", a.name, b.name)))?;
            if hit {
                return Ok(Some(k));
            }
        }
        Ok(None)
    };
    let Some(mut hit) = met(travel)? else {
        return Ok(seat);
    };
    let (mut lo, mut hi) = (0.0, travel);
    while hi - lo > tolerance {
        let mid = (lo + hi) / 2.0;
        match met(mid)? {
            Some(k) => {
                hi = mid;
                hit = k;
            }
            None => lo = mid,
        }
    }
    seat.travel = lo;
    seat.stopped_by = kept.get(hit).map(name);
    Ok(seat)
}

/// Per-thread count of the positions posed, for the tests; no production instrumentation.
#[cfg(test)]
mod pose_counts {
    use std::cell::Cell;

    thread_local! {
        static POSES: Cell<usize> = const { Cell::new(0) };
        static BOX_LIMIT: Cell<usize> = const { Cell::new(0) };
        static KEPT_ROWS: Cell<usize> = const { Cell::new(0) };
        static MEASUREMENT_LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
        static DESIGN_LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
        static DISPLAY_PAST: Cell<Option<f64>> = const { Cell::new(None) };
        static REPLIES_LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        static SIZE_LIMITS: Cell<(Option<usize>, Option<usize>)> = const { Cell::new((None, None)) };
        static MESH_LIMITS: Cell<MeshLimits> = const { Cell::new((None, None)) };
        static MESH_BYTES: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
        static TRIANGLES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record() {
        POSES.with(|c| c.set(c.get() + 1));
    }

    pub(super) fn take() -> usize {
        POSES.with(|c| c.replace(0))
    }

    pub(super) fn kept_box_limit() -> Option<usize> {
        BOX_LIMIT.with(|c| {
            let v = c.get();
            (v > 0).then_some(v)
        })
    }

    pub(super) fn measurement_limit() -> Option<usize> {
        MEASUREMENT_LIMIT.with(Cell::get)
    }

    /// Most bodies, and most pairs of them followed between the positions of a sweep.
    pub(super) fn size_limits() -> (Option<usize>, Option<usize>) {
        SIZE_LIMITS.with(Cell::get)
    }

    /// Lowers [`size_limits`], until it is dropped.
    pub(super) struct SizeLimitGuard((Option<usize>, Option<usize>));

    impl SizeLimitGuard {
        pub(super) fn set(bodies: Option<usize>, pairs: Option<usize>) -> Self {
            Self(SIZE_LIMITS.with(|c| c.replace((bodies, pairs))))
        }
    }

    impl Drop for SizeLimitGuard {
        fn drop(&mut self) {
            SIZE_LIMITS.with(|c| c.set(self.0));
        }
    }

    /// The bytes that triangles may take, those kept and those of one pair, and the time that
    /// measuring on them may at the positions a sweep names.
    type MeshLimits = (Option<(usize, usize)>, Option<std::time::Duration>);

    pub(super) fn mesh_room() -> Option<(usize, usize)> {
        MESH_LIMITS.with(Cell::get).0
    }

    pub(super) fn mesh_time() -> Option<std::time::Duration> {
        MESH_LIMITS.with(Cell::get).1
    }

    /// Sets the [`MeshLimits`], until it is dropped.
    pub(super) struct MeshLimitGuard(MeshLimits);

    impl MeshLimitGuard {
        pub(super) fn set(room: Option<(usize, usize)>, time: Option<std::time::Duration>) -> Self {
            Self(MESH_LIMITS.with(|c| c.replace((room, time))))
        }
    }

    impl Drop for MeshLimitGuard {
        fn drop(&mut self) {
            MESH_LIMITS.with(|c| c.set(self.0));
        }
    }

    /// What the triangles kept after a pair was measured take, and those of the pair (bytes).
    pub(super) fn record_mesh_bytes(kept: usize, pair: usize) {
        MESH_BYTES.with(|c| c.set((c.get().0.max(kept), c.get().1.max(pair))));
    }

    /// The most of each since it was last asked.
    pub(super) fn take_mesh_bytes() -> (usize, usize) {
        MESH_BYTES.with(|c| c.replace((0, 0)))
    }

    /// Triangles of a body that were taken in, to measure pairs on.
    pub(super) fn record_triangles(count: usize) {
        TRIANGLES.with(|c| c.set(c.get() + count));
    }

    /// How many since it was last asked.
    pub(super) fn take_triangles() -> usize {
        TRIANGLES.with(|c| c.replace(0))
    }

    /// Lowers the measurements a call may make between the positions of its sweep.
    pub(super) struct MeasurementLimitGuard(Option<usize>);

    impl MeasurementLimitGuard {
        pub(super) fn set(limit: usize) -> Self {
            Self(MEASUREMENT_LIMIT.with(|c| c.replace(Some(limit))))
        }
    }

    impl Drop for MeasurementLimitGuard {
        fn drop(&mut self) {
            MEASUREMENT_LIMIT.with(|c| c.set(self.0));
        }
    }

    /// A reply of `inspect.clearance` with every gap past the [`DisplayGapGuard`]'s as it is where
    /// the search on the exact faces came to nothing: taken from the display triangles. Once the
    /// [`NoReplyGuard`]'s have run out, one that says nothing of any pair.
    pub(super) fn measured(mut reply: super::Value) -> super::Value {
        let left = REPLIES_LEFT.with(|c| c.replace(c.get().map(|left| left.saturating_sub(1))));
        if left == Some(0) {
            return super::Value::Null;
        }
        let past = DISPLAY_PAST.with(Cell::get);
        for n in reply.get_mut("near").and_then(super::Value::as_array_mut).into_iter().flatten() {
            let gap = n.get("distance_mm").and_then(super::Value::as_f64);
            if let (Some(row), Some(true)) = (n.as_object_mut(), gap.zip(past).map(|(gap, past)| gap > past)) {
                row.insert("exact".into(), false.into());
            }
        }
        reply
    }

    /// Leaves the gaps of solids wider than this (mm) to their display triangles, in a sweep
    /// followed between its positions, until it is dropped.
    pub(super) struct DisplayGapGuard(Option<f64>);

    impl DisplayGapGuard {
        pub(super) fn past(gap: f64) -> Self {
            Self(DISPLAY_PAST.with(|c| c.replace(Some(gap))))
        }
    }

    impl Drop for DisplayGapGuard {
        fn drop(&mut self) {
            DISPLAY_PAST.with(|c| c.set(self.0));
        }
    }

    /// Leaves the solids unmeasured after so many replies, in a sweep followed between its
    /// positions, until it is dropped.
    pub(super) struct NoReplyGuard(Option<usize>);

    impl NoReplyGuard {
        pub(super) fn after(replies: usize) -> Self {
            Self(REPLIES_LEFT.with(|c| c.replace(Some(replies))))
        }
    }

    impl Drop for NoReplyGuard {
        fn drop(&mut self) {
            REPLIES_LEFT.with(|c| c.set(self.0));
        }
    }

    pub(super) fn record_kept_rows(n: usize) {
        KEPT_ROWS.with(|c| c.set(n));
    }

    pub(super) fn take_kept_rows() -> usize {
        KEPT_ROWS.with(|c| c.replace(0))
    }

    /// Whether this thread's sweep is past its box pass (since [`take_kept_rows`]).
    pub(super) fn boxed() -> bool {
        KEPT_ROWS.with(|c| c.get() > 0)
    }

    pub(super) fn kept_design_limit() -> Option<usize> {
        DESIGN_LIMIT.with(Cell::get)
    }

    /// Sets how many positions are kept without their placed bodies, until it is dropped.
    pub(super) struct DesignLimitGuard(Option<usize>);

    impl DesignLimitGuard {
        pub(super) fn set(limit: usize) -> Self {
            Self(DESIGN_LIMIT.with(|c| c.replace(Some(limit))))
        }
    }

    impl Drop for DesignLimitGuard {
        fn drop(&mut self) {
            DESIGN_LIMIT.with(|c| c.set(self.0));
        }
    }

    pub(super) struct BoxLimitGuard(usize);

    impl BoxLimitGuard {
        pub(super) fn set(limit: usize) -> Self {
            let prev = BOX_LIMIT.with(|c| c.replace(limit));
            Self(prev)
        }
    }

    impl Drop for BoxLimitGuard {
        fn drop(&mut self) {
            BOX_LIMIT.with(|c| c.set(self.0));
        }
    }
}

#[cfg(test)]
#[path = "sweep_clearance_pose_tests.rs"]
mod pose_tests;
