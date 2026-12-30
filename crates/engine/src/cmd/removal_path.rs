//! `inspect.removal_path` (#44138): whether parts can be taken out of the design, or put in, along
//! a route of straight moves and turns.
//!
//! The parts are carried along the route as one, on copies of the design: each copy has them where
//! the route has them ([`Leg::pose`]) and everything else where the design has it. No joint is
//! solved for that, so nothing follows the parts that `occurrences` does not name. What the joints
//! say is asked apart ([`Kept`]): one between a part that moves and one that does not stops the
//! route where it does not allow it.
//!
//! Each leg is one sweep of [`super::between`], from its start to its end: a stretch counts as clear
//! only where the gaps at its two ends and the way between them leave no room for a contact, so a
//! body that is met only halfway through a turn is found however the leg is given. What that search
//! does not come to is told as open, and a route with an open stretch is never `free`. A leg that
//! cannot be worked out is told so and the others are still played: only a cancel ends the command.
//!
//! [`Check`] is the route as it is asked for, read and placed. It is played by [`Check::play`]; the
//! waypoints themselves are [`Waypoint`], apart from it, for whatever else gives or takes a route.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cad_geom::rigid_way::Way;
use serde_json::Value;
use solidcraft_doc::joints::{Joint, SOLVED_PLACEMENT_MM, SOLVED_PLACEMENT_RAD, values_reaching_poses_at};
use solidcraft_doc::{Document, IDENTITY, Mat, ModelState, apply_point, apply_vector, mat_inverse, mat_mul};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::watch::cancelled;

use super::super::CommandSpec;
use super::super::clearance::PairCache;
use super::super::component::properties::pose as placement_pose;
use super::super::component::refuse_held;
use super::super::joints::{joint_id, occurrence_id};
use super::between::{NEAREST_NOT_MEASURED, TOO_MANY_UNKNOWN, may_leave_the_course, tried};
use super::{Ignore, Motion, Scene, Sweep, Tried};
use crate::params::{bad, num, string_list};
use crate::schema::clearance::MAX_CLEARANCE;
use crate::schema::motion_analysis::DeclaredPair;
use crate::schema::removal_path::{
    Block, DEFAULT_GAP_TOLERANCE, LegResult, LegUnit, MAX_BASIS, MAX_BUDGET_S, MAX_LISTED, MAX_MOVED, MovedPart, NamedJoint, Nearest, Outcome,
    RemovalPath, RemovalPathParams, Route, Unsettled, Waypoint, WaypointFrame,
};
use crate::schema::sweep_clearance::{MAX_GAP_TOLERANCE, MIN_GAP_TOLERANCE, UncheckedPair};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "removal_path_search.rs"]
mod search;
#[path = "removal_path_timing.rs"]
mod timing;

const CMD: &str = "inspect.removal_path";
const CONTRACT: TypedContract<RemovalPathParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Removal Path", crate::checked!("inspect.removal_path", removal_path))
    .icon("interference")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<RemovalPath>)
    .params(
        "occurrences: [id|name] (the parts that move, held together as one; a grounded one is refused); route: [{move: [x,y,z] mm} or {turn: degrees (signed, right-handed), axis: [x,y,z], pivot?: [x,y,z] mm (default the origin of the frame)}, each with frame?: \"world\" (default) or id|name of an occurrence (its axes where it is when the leg starts)] (1 to 100 legs, one after the other from where the parts are); \
         reverse?: bool (play it from its end back to where the parts are: the way in); against?: [bodies or occurrences] (default: every other body); exclude_pairs?: [[a, b]] (not checked); release?: [joint id|name] (taken apart first; every other joint is kept); clearance?: mm (default 0: only an overlap stops them, a part may slide along another); \
         gap_tolerance?: mm, at least 0.00001 (default 0.01); budget_s?: seconds (default 60, 10 in a browser; at most 3600); basis?: string (of an earlier reply: only says whether it still holds) \
         → result: free (nothing stops them, between the ends of the legs too) | blocked | undecided (not all of it is settled: this is not a free way) | unchanged | outdated (with basis); occurrences: [{id, name}]; reversed; \
         blocked_by: {leg (1 for the first), at (the first position they cannot take), clear_to, travelled, unit: mm | degrees, a?, b? (the bodies), joint?: {id, name}, reason} or null (the first in the order played); unsettled: [{leg, from, to, unit, a?, b?, joint?, reason}]; unsettled_more?; unchecked?: [{a, b, reason}] (pairs the way can bring together that could not be measured, such as with an open surface: never counted as clear); \
         min_clearance: {distance, at_least, a, b, leg, at, unit, from?, to?, exact} or null (over the legs they get through); legs: [{leg, length, unit, result (or not_played), min_clearance?, moved: {position, axis, angle_deg, matrix} (how they have been moved in the world at its end)}]; kept_joints?; released_joints?; intended?; checked; basis; measurements; elapsed_ms. \
         The route is played on a copy: neither the design nor its undo steps change",
    ), search::COMMAND, timing::COMMAND, timing::FIND_COMMAND];

/// How long a check may take without `budget_s` (s). The browser's one thread has less.
const BUDGET_S: f64 = if cfg!(target_arch = "wasm32") { 10.0 } else { 60.0 };
/// Most stretches the reply lists as unsettled.
const MAX_UNSETTLED: usize = 100;
/// How many steps a leg is taken in to follow the joints along it: a turn goes 15 degrees in one
/// at most, near enough for the values of one to lead to those of the next.
const JOINT_STEPS: usize = 24;
/// How closely the place where a joint reaches a limit is looked for, as halvings of a step.
const LIMIT_HALVINGS: usize = 40;
/// How far a joint may be from holding two parts and still hold them (mm, radians): twice what a
/// solve's own rounding leaves.
const HELD: (f64, f64) = (2.0 * SOLVED_PLACEMENT_MM, 2.0 * SOLVED_PLACEMENT_RAD);
/// What the `basis` of a reply starts with. It is raised with a change to what a check finds, so
/// that no reply of an earlier version passes for one of this.
const BASIS_VERSION: &str = "rp2";

/// A part that is carried along.
struct Carried {
    occurrence: u64,
    /// Where the design has it, in its parent.
    own: Mat,
    /// Where its parent is in the world, and the way back from there.
    parent: Mat,
    back: Mat,
}

/// One leg of a route: parts carried as one, from where the legs before it leave them.
pub(super) struct Leg {
    parts: Arc<[Carried]>,
    /// What the legs before it have moved the parts by, in the world.
    before: Mat,
    /// What they are moved by for each unit of the leg: a mm of a slide, a degree of a turn.
    way: Way,
}

impl Leg {
    /// What the parts have been moved by at position `x` of the leg, in the world.
    fn moved(&self, x: f64) -> Result<Mat> {
        let m = self.way.placement(x).ok_or_else(|| bad(CMD, "a waypoint leads nowhere"))?;
        Ok(mat_mul(&m, &self.before))
    }

    /// Puts the parts of `t`, a copy of the design, where the leg has them at `x`. Nothing else is
    /// moved: no joint is solved and no feature is made anew.
    fn pose(&self, t: &mut Session, x: f64) -> Result<()> {
        let moved = self.moved(x)?;
        let to: HashMap<u64, Mat> =
            self.parts.iter().map(|part| (part.occurrence, mat_mul(&part.back, &mat_mul(&moved, &mat_mul(&part.parent, &part.own))))).collect();
        put(t, &to);
        Ok(())
    }
}

/// Legs played at the same time, each by parts of its own, over the same positions.
#[derive(Default)]
pub(super) struct Together {
    legs: Vec<Leg>,
    /// Where a solve of the joints has other parts, in their parents, from each of these positions on,
    /// in the order played.
    solved: Vec<(f64, Arc<HashMap<u64, Mat>>)>,
    /// The bodies that go another way between those positions than any that is known.
    pub(super) unfollowed: HashSet<String>,
}

impl From<Leg> for Together {
    fn from(leg: Leg) -> Self {
        Together { legs: vec![leg], ..Together::default() }
    }
}

impl Together {
    /// The way of each leg.
    pub(super) fn ways(&self) -> Vec<Way> {
        self.legs.iter().map(|leg| leg.way).collect()
    }

    /// Puts the parts of `t`, a copy of the design, where they are at `x`.
    pub(super) fn pose(&self, t: &mut Session, x: f64) -> Result<()> {
        if let Some((_, to)) = self.solved.iter().rev().find(|(from, _)| *from <= x).or(self.solved.first()) {
            put(t, to);
        }
        self.legs.iter().try_for_each(|leg| leg.pose(t, x))
    }
}

/// Puts occurrences of `t`, a copy of the design, where `to` has them in their parents. No joint is
/// solved and no feature is made anew.
fn put(t: &mut Session, to: &HashMap<u64, Mat>) {
    t.pending_moves.retain(|id, _| !to.contains_key(id));
    for o in &mut t.doc_mut().occurrences {
        if let Some(transform) = to.get(&o.id) {
            o.transform = *transform;
        }
    }
}

/// A leg of the route asked for.
struct Planned {
    before: Mat,
    way: Way,
    /// mm of a slide, or the degrees of a turn, below 0 for one that is.
    length: f64,
    unit: LegUnit,
    /// What the parts have been moved by at its end, in the world.
    after: Mat,
}

/// A joint between a part that moves and one that does not.
struct Kept {
    joint: Joint,
    named: NamedJoint,
}

/// The values of the kept joints, one after the other as [`Check::kept`] lists them, with the turns that
/// the legs so far have added: where a part stands does not tell 90 degrees from 450. `None`: not known.
type Reached = Vec<Option<Vec<f64>>>;

/// How far a joint lets a leg go.
enum Allows {
    All,
    /// Up to this position, and why no farther.
    UpTo(f64, String),
    /// It is not known.
    Unknown(String),
}

/// What every check is asked for, whatever moves.
struct Settings {
    threshold: f64,
    tolerance: f64,
    budget: Duration,
    /// The design as it is shown, and as the joints are read.
    doc: Document,
    model: Arc<ModelState>,
    /// The joints that are taken apart first.
    release: HashSet<u64>,
    scene: Scene,
    excluded: Ignore,
}

/// A check as it was asked for, with the parts and the legs where the design has them.
struct Check {
    parts: Arc<[Carried]>,
    moved: Vec<MovedPart>,
    waypoints: Vec<Placed>,
    legs: Vec<Planned>,
    reverse: bool,
    threshold: f64,
    tolerance: f64,
    budget: Duration,
    /// The design as it is shown, and as the joints are read.
    doc: Document,
    model: Arc<ModelState>,
    kept: Vec<Kept>,
    released: Vec<NamedJoint>,
    scene: Scene,
    moving: Vec<String>,
    candidates: Vec<String>,
    excluded: Ignore,
}

fn removal_path(s: &mut Session, p: &Value) -> Result<Value> {
    let started = web_time::Instant::now();
    // The parts are measured on copies, which leave out what a preview or a drag shows for the moment: all
    // else is read from one too, so that both are of the design.
    let s = &s.scratch();
    let earlier = match p.get("basis") {
        None | Some(Value::Null) => None,
        Some(Value::String(basis)) if basis.len() <= MAX_BASIS => Some(basis.as_str()),
        Some(_) => return Err(bad(CMD, "`basis` must be the `basis` of an earlier reply")),
    };
    let check = Check::read(s, p, "route")?;
    let basis = check.basis(s);
    let mut reply = match earlier {
        Some(earlier) => {
            let same = basis.as_deref() == Some(earlier);
            let checked = if same {
                "Nothing was checked: the design still has everything the earlier reply depends on as it was."
            } else {
                "Nothing was checked: something the earlier reply depends on has changed, so it no longer holds. Check the route again."
            };
            check.reply(if same { Outcome::Unchanged } else { Outcome::Outdated }, checked.to_string())
        }
        None => check.play(s, started)?,
    };
    reply.basis = basis;
    reply.elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// `x` to five places, for a text.
fn short(x: f64) -> f64 {
    (x * 1e5).round() / 1e5
}

/// A way along a leg, in words.
fn in_unit(x: f64, unit: LegUnit) -> String {
    match unit {
        LegUnit::Mm => format!("{} mm", short(x)),
        LegUnit::Degrees => format!("{} degrees", short(x)),
    }
}

/// Why something could not be worked out, without the command's name in front.
fn why(e: EngineError) -> String {
    match e {
        EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    }
}

/// A waypoint, with where the design has its frame, and whether that is carried along.
struct Placed {
    point: Waypoint,
    frame: Mat,
    goes: bool,
}

impl Placed {
    /// The leg to this waypoint, from where the legs before it leave the parts. `wrong` words a
    /// refusal.
    fn leg(&self, before: Mat, wrong: &dyn Fn(&str) -> EngineError) -> Result<Planned> {
        let frame = if self.goes { mat_mul(&before, &self.frame) } else { self.frame };
        let (way, length, unit) = match (&self.point.slide, self.point.turn) {
            (Some(by), _) => {
                let (way, length) = Way::slide(apply_vector(&frame, by.0)).ok_or_else(|| wrong("`move` must not be zero"))?;
                (way, length, LegUnit::Mm)
            }
            (None, Some(turn)) => {
                let axis = apply_vector(&frame, self.point.axis.ok_or_else(|| wrong("`turn` needs an `axis`"))?.0);
                let on_axis = apply_point(&frame, self.point.pivot.map_or(Vec3::ZERO, |pivot| pivot.0));
                let way = Way::turn_by_degrees(on_axis, axis).ok_or_else(|| wrong("`axis` must not be zero"))?;
                (way, turn, LegUnit::Degrees)
            }
            (None, None) => return Err(wrong("give one of `move` and `turn`")),
        };
        let end = way.placement(length).ok_or_else(|| wrong("it leads nowhere"))?;
        Ok(Planned { before, way, length, unit, after: mat_mul(&end, &before) })
    }
}

/// The refusal of waypoint `k`, counted from 0.
fn wrong_waypoint(k: usize) -> impl Fn(&str) -> EngineError {
    move |message| bad(CMD, format!("waypoint {}: {message}", k + 1))
}

/// The legs of `route`, each from where the one before leaves the parts.
fn planned(route: &[Placed]) -> Result<Vec<Planned>> {
    let mut before = IDENTITY;
    let mut legs = Vec::with_capacity(route.len());
    for (k, point) in route.iter().enumerate() {
        let leg = point.leg(before, &wrong_waypoint(k))?;
        before = leg.after;
        legs.push(leg);
    }
    Ok(legs)
}

impl Nearest {
    /// The nearer of the two, for the legs of both.
    fn and(self, other: Nearest) -> Nearest {
        let at_least = self.at_least.min(other.at_least);
        Nearest { at_least, ..if other.distance < self.distance { other } else { self } }
    }

    /// The same with every pair in it: none comes nearer than `at_least`, also none that has no gap measured.
    fn with_all(self, at_least: f64) -> Nearest {
        Nearest { at_least: self.at_least.min(at_least), ..self }
    }
}

/// The occurrences that carry `id`: itself and those it is in.
fn above(doc: &Document, id: u64) -> Vec<u64> {
    doc.occurrence_path(id).unwrap_or_else(|| vec![id])
}

/// The list `p[k]`, empty where it is left out.
fn list<'a>(p: &'a Value, k: &str, most: usize) -> Result<&'a [Value]> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(list)) if list.len() <= most => Ok(list.as_slice()),
        Some(Value::Array(_)) => Err(bad(CMD, format!("`{k}` must list at most {most}"))),
        Some(_) => Err(bad(CMD, format!("`{k}` must be a list"))),
    }
}

/// What `p` has the parts checked against. `None`: every other body.
fn against(p: &Value) -> Result<Option<Vec<String>>> {
    if p.get("against").is_none_or(Value::is_null) { Ok(None) } else { string_list(CMD, p, "against").map(Some) }
}

fn named(j: &Joint) -> NamedJoint {
    NamedJoint { id: j.id, name: j.name.clone() }
}

fn moved_parts(doc: &Document, parts: &[Carried]) -> Vec<MovedPart> {
    let of = |part: &Carried| doc.occurrences.iter().find(|o| o.id == part.occurrence);
    parts.iter().filter_map(of).map(|o| MovedPart { id: o.id, name: o.name.clone() }).collect()
}

/// The sweep whose motion and positions, and with `cmd` the bodies, are set for each leg anew: the
/// pairs measured are kept from one to the next.
fn sweep_of(cmd: &'static str, scene: &Scene, threshold: f64, excluded: Ignore, until: web_time::Instant) -> Sweep {
    Sweep {
        cmd,
        motion: Motion::Leg(Together::default()),
        positions: Vec::new(),
        step: 0.0,
        threshold,
        contact_tolerance: None,
        unfollowed: false,
        cache: Arc::new(Mutex::new(PairCache::keeping_sets())),
        scene: Scene { world: scene.world.clone(), paths: HashMap::new(), meshes: true },
        whole: Vec::new(),
        moving: Vec::new(),
        candidates: Vec::new(),
        ignore: Ignore::default(),
        excluded,
        until: Some(until),
    }
}

impl Settings {
    fn read(s: &Session, p: &Value) -> Result<Settings> {
        let number = |k: &str, min: f64, max: f64| match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(_) => match num(p, k) {
                Some(v) if (min..=max).contains(&v) => Ok(Some(v)),
                _ => Err(bad(CMD, format!("`{k}` must be a number from {min} to {max}"))),
            },
        };
        let threshold = number("clearance", 0.0, MAX_CLEARANCE)?.unwrap_or(0.0);
        let tolerance = number("gap_tolerance", MIN_GAP_TOLERANCE, MAX_GAP_TOLERANCE)?.unwrap_or(DEFAULT_GAP_TOLERANCE);
        let budget = number("budget_s", 0.0, MAX_BUDGET_S)?.unwrap_or(BUDGET_S);
        if budget <= 0.0 {
            return Err(bad(CMD, format!("`budget_s` must be above 0 and at most {MAX_BUDGET_S}")));
        }
        let mut release: HashSet<u64> = HashSet::new();
        for joint in list(p, "release", MAX_LISTED)? {
            release.insert(joint_id(s, Some(joint), CMD)?);
        }
        let scene = Scene::of(s, CMD, true)?;
        let mut excluded = Ignore::default();
        for pair in list(p, "exclude_pairs", MAX_LISTED)? {
            let side = |v: &Value| match v {
                Value::String(name) => scene.resolve(s, name, CMD),
                Value::Number(id) => scene.resolve(s, &id.to_string(), CMD),
                _ => Err(bad(CMD, "`exclude_pairs` must list [a, b] pairs of bodies or occurrences")),
            };
            let Some([a, b]) = pair.as_array().map(Vec::as_slice) else {
                return Err(bad(CMD, "`exclude_pairs` must list [a, b] pairs of bodies or occurrences"));
            };
            excluded.pairs.push((side(a)?, side(b)?));
        }
        Ok(Settings {
            threshold,
            tolerance,
            budget: Duration::from_secs_f64(budget),
            doc: s.placed_document().active_assembly().into_owned(),
            model: s.model.state(),
            release,
            scene,
            excluded,
        })
    }
}

impl Check {
    /// The check `p` asks for, with the legs to the waypoints in `p[key]` one after the other.
    fn read(s: &Session, p: &Value, key: &str) -> Result<Check> {
        let reverse = match p.get("reverse") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(on)) => *on,
            Some(_) => return Err(bad(CMD, "`reverse` must be true or false")),
        };
        let Settings { threshold, tolerance, budget, doc, model, release, scene, excluded } = Settings::read(s, p)?;
        let route = p.get(key).cloned().ok_or_else(|| bad(CMD, format!("`{key}` must list the waypoints")))?;
        let Route(route) = serde_json::from_value(route).map_err(|e| bad(CMD, format!("`{key}`: {e}")))?;

        let parts = carried(s, &doc, list(p, "occurrences", MAX_MOVED)?)?;
        let ids: HashSet<u64> = parts.iter().map(|part| part.occurrence).collect();
        let is_carried = |id: u64| above(&doc, id).iter().any(|o| ids.contains(o));
        let mut waypoints = Vec::with_capacity(route.len());
        for point in route {
            let id = match &point.frame {
                None | Some(WaypointFrame::World) => 0,
                Some(WaypointFrame::Occurrence(named)) => occurrence_id(s, Some(named), CMD)?,
            };
            let (frame, goes) = if id == 0 { (IDENTITY, false) } else { (solidcraft_doc::joints::occurrence_world(&doc, id), is_carried(id)) };
            waypoints.push(Placed { point, frame, goes });
        }
        let legs = planned(&waypoints)?;

        let between = |j: &&Joint| !j.suppressed && is_carried(j.a.occurrence) != is_carried(j.b.occurrence);
        let (released, kept): (Vec<&Joint>, Vec<&Joint>) = doc.assembly.joints.iter().filter(between).partition(|j| release.contains(&j.id));
        for j in &kept {
            let linked = |l: &&solidcraft_doc::joints::MotionLink| l.a == j.id || l.b == j.id;
            if doc.assembly.links.iter().any(|l| linked(&l)) {
                return Err(bad(
                    CMD,
                    format!("a motion link ties the joint {} to another one, so other parts would move with it: name it in `release`", j.name),
                ));
            }
        }
        let released = released.into_iter().map(named).collect();
        let kept = kept.into_iter().map(|j| Kept { joint: j.clone(), named: named(j) }).collect();

        let mut moving: Vec<String> = Vec::new();
        for part in parts.iter() {
            moving.extend(scene.under(part.occurrence));
        }
        if moving.is_empty() {
            return Err(bad(CMD, "the parts that move hold no body to check"));
        }
        let candidates = scene.against(s, against(p)?, &moving.iter().map(String::as_str).collect(), CMD)?;
        let moved = moved_parts(&doc, &parts);
        Ok(Check {
            parts,
            moved,
            waypoints,
            legs,
            reverse,
            threshold,
            tolerance,
            budget,
            doc,
            model,
            kept,
            released,
            scene,
            moving,
            candidates,
            excluded,
        })
    }

    /// What a reply to this check depends on. `None` where a body's shape has nothing to tell it by.
    fn basis(&self, s: &Session) -> Option<String> {
        let mut h = DefaultHasher::new();
        for part in self.parts.iter() {
            part.occurrence.hash(&mut h);
            numbers(&mut h, &mat_mul(&part.parent, &part.own));
        }
        hash_legs(&mut h, &self.legs);
        (self.reverse, self.threshold.to_bits(), self.tolerance.to_bits()).hash(&mut h);
        let bodies: HashMap<&str, _> = self.scene.world.bodies.iter().rev().map(|b| (b.name.as_str(), b)).collect();
        for names in [&self.moving, &self.candidates] {
            names.len().hash(&mut h);
            for name in names {
                name.hash(&mut h);
                bodies.get(name.as_str())?.geometry_key()?.hash(&mut h);
            }
        }
        hash_pairs(&mut h, &self.excluded);
        for kept in &self.kept {
            let j = &kept.joint;
            format!("{:?}", (j.id, j.kind, &j.values, &j.limits, &j.exprs, j.flip, j.offset, j.offset_xy, j.angle)).hash(&mut h);
            for side in [&j.a, &j.b] {
                side.occurrence.hash(&mut h);
                numbers(&mut h, &solidcraft_doc::joints::resolve_origin(&self.doc, &self.model, side).ok()?);
                if side.occurrence != 0 {
                    numbers(&mut h, &solidcraft_doc::joints::occurrence_world(&self.doc, side.occurrence));
                }
            }
        }
        for joint in &self.released {
            joint.id.hash(&mut h);
        }
        format!("{:?}", (&s.declared_overlaps, &s.doc.assembly.intended_contacts)).hash(&mut h);
        Some(format!("{BASIS_VERSION}-{:016x}", h.finish()))
    }

    /// A reply without a check in it.
    fn reply(&self, result: Outcome, checked: String) -> RemovalPath {
        RemovalPath {
            result,
            occurrences: self.moved.clone(),
            reversed: self.reverse,
            blocked_by: None,
            unsettled: Vec::new(),
            unsettled_more: None,
            unchecked: Vec::new(),
            min_clearance: None,
            legs: Vec::new(),
            kept_joints: self.kept.iter().map(|kept| kept.named.clone()).collect(),
            released_joints: self.released.clone(),
            intended: Vec::new(),
            checked,
            basis: None,
            measurements: 0,
            elapsed_ms: 0.0,
            param_warnings: Vec::new(),
        }
    }

    /// The sweep each leg is played with. It takes the bodies' names and the pairs left out from the
    /// check.
    fn sweep(&mut self, until: web_time::Instant) -> Sweep {
        let excluded = std::mem::take(&mut self.excluded);
        Sweep {
            moving: std::mem::take(&mut self.moving),
            candidates: std::mem::take(&mut self.candidates),
            ..sweep_of(CMD, &self.scene, self.threshold, excluded, until)
        }
    }

    /// Plays the route, leg by leg, up to where the parts are stopped.
    fn play(mut self, s: &Session, started: web_time::Instant) -> Result<RemovalPath> {
        let until = started + self.budget;
        let mut values = self.values_at_start(until)?;
        let mut reply = self.reply(Outcome::Free, String::new());
        for (k, leg) in self.legs.iter().enumerate() {
            reply.legs.push(LegResult {
                leg: k + 1,
                length: leg.length,
                unit: leg.unit,
                result: Outcome::NotPlayed,
                min_clearance: None,
                moved: placement_pose(&leg.after),
            });
        }
        let mut sweep = self.sweep(until);
        let mut told: HashSet<(String, String)> = HashSet::new();
        let mut at_least = f64::INFINITY;
        let order: Vec<usize> = if self.reverse { (0..self.legs.len()).rev().collect() } else { (0..self.legs.len()).collect() };
        for k in order {
            let Some(leg) = self.legs.get(k) else { continue };
            let played = match play_leg(s, &mut sweep, &self, leg, k + 1, &values, until) {
                Ok(played) => played,
                Err(_) if cancelled() => return Err(bad(CMD, "cancelled")),
                Err(e) => {
                    let unsettled = vec![self.not_worked_out(leg, k + 1, e)];
                    Played { unsettled, values: vec![None; self.kept.len()], ..Played::default() }
                }
            };
            values = played.values;
            reply.measurements += played.measurements;
            reply.intended.extend(played.intended.into_iter().filter(|pair| told.insert((pair.a.clone(), pair.b.clone()))));
            let blocked = played.blocked.is_some();
            let result = match (&played.blocked, played.unsettled.is_empty()) {
                (Some(_), _) => Outcome::Blocked,
                (None, true) => Outcome::Free,
                (None, false) => Outcome::Undecided,
            };
            if let Some(row) = reply.legs.get_mut(k) {
                row.result = result;
                row.min_clearance = played.nearest.as_ref().map(|n| n.distance);
            }
            reply.unsettled.extend(played.unsettled);
            for pair in played.unchecked {
                if !reply.unchecked.iter().any(|p| p.a == pair.a && p.b == pair.b) {
                    reply.unchecked.push(pair);
                }
            }
            reply.min_clearance = match (reply.min_clearance.take(), played.nearest) {
                (Some(least), Some(here)) => Some(least.and(here)),
                (least, here) => least.or(here),
            };
            if blocked {
                reply.blocked_by = played.blocked;
                break;
            }
            at_least = at_least.min(played.at_least);
        }
        reply.min_clearance = reply.min_clearance.map(|least| least.with_all(at_least));
        reply.result = match (&reply.blocked_by, reply.unsettled.is_empty()) {
            (Some(_), _) => Outcome::Blocked,
            (None, true) => Outcome::Free,
            (None, false) => Outcome::Undecided,
        };
        let more = reply.unsettled.len().saturating_sub(MAX_UNSETTLED);
        reply.unsettled.truncate(MAX_UNSETTLED);
        reply.unsettled_more = (more > 0).then_some(more);
        reply.checked = self.checked(&sweep, &reply);
        Ok(reply)
    }

    /// The whole of `leg` as unsettled, because of `e`.
    fn not_worked_out(&self, leg: &Planned, number: usize, e: EngineError) -> Unsettled {
        let [from, to] = self.ends(leg);
        let reason = format!("this leg could not be worked out: {}", why(e));
        Unsettled { leg: number, from, to, unit: leg.unit, a: None, b: None, joint: None, reason }
    }

    /// The first and last position of `leg` as it is played.
    fn ends(&self, leg: &Planned) -> [f64; 2] {
        if self.reverse { [leg.length, 0.0] } else { [0.0, leg.length] }
    }

    /// What the reply rests on, in words.
    fn checked(&self, sweep: &Sweep, reply: &RemovalPath) -> String {
        let mut out = format!(
            "Followed between the ends of each leg too, to {} mm: a pass that goes below the clearance by less than half of that, on a stretch no longer than it, may be missing.",
            self.tolerance
        );
        if reply.result == Outcome::Undecided {
            out.push_str(" Not all of the way is settled, so it is not shown to be free: see `unsettled`.");
        }
        out.push_str(&not_checked(sweep, &reply.intended));
        out
    }

    /// `leg` as the parts are carried along it.
    fn carries(&self, leg: &Planned) -> Leg {
        Leg { parts: self.parts.clone(), before: leg.before, way: leg.way }
    }

    /// The values of the kept joints where the leg that is played first starts: as the design has them,
    /// or as the whole route leaves them where it is played back.
    fn values_at_start(&self, until: web_time::Instant) -> Result<Reached> {
        let mut values: Reached = self.kept.iter().map(|kept| Some(kept.joint.values.clone())).collect();
        if self.reverse {
            for leg in &self.legs {
                values = self.values_after(leg, &values, until)?;
            }
        }
        Ok(values)
    }

    /// The values of the kept joints at the end of `leg`, from `values` where it starts, their limits
    /// aside.
    fn values_after(&self, leg: &Planned, values: &Reached, until: web_time::Instant) -> Result<Reached> {
        let carried = self.carries(leg);
        let after = |(kept, start): (&Kept, &Option<Vec<f64>>)| {
            match allows((&self.doc, &self.model), kept, &carried, start.as_deref(), [0.0, leg.length], leg.unit, until) {
                Ok((_, after)) => Ok(after),
                Err(_) if cancelled() => Err(bad(CMD, "cancelled")),
                // Why is told where the leg is played.
                Err(_) => Ok(None),
            }
        };
        self.kept.iter().zip(values).map(after).collect()
    }
}

/// The values of a joint and how far from holding they leave it (mm, radians): `None` where it holds. `None` for
/// both where it cannot be told where the joint is on one of its parts.
type Found = Option<(Vec<f64>, Option<(f64, f64)>)>;

/// The values of `joint` with `parts` moved in the world by `moved`, looked for from those it has.
fn values_with((doc, model): (&Document, &ModelState), joint: &Joint, parts: &[Carried], moved: &Mat) -> Found {
    let goes = |o: u64| above(doc, o).iter().any(|up| parts.iter().any(|part| part.occurrence == *up));
    let sides = [&joint.a, &joint.b].map(|side| side.occurrence);
    let placed = sides.map(|o| {
        let first = if o == 0 { IDENTITY } else { solidcraft_doc::joints::occurrence_world(doc, o) };
        if goes(o) { mat_mul(moved, &first) } else { first }
    });
    let at = |o: u64| placed[usize::from(sides[0] != o)];
    let (values, off) = values_reaching_poses_at(doc, model, joint, &at)?;
    Some((values, Some(off).filter(|(mm, turn)| !(*mm <= HELD.0 && *turn <= HELD.1))))
}

/// How far the joint `kept` lets the parts go on `leg` from `from` towards `to`, and its values at
/// `to`, both followed from its values `start` at `from`, step by step: an angle goes on from there,
/// and not from where the design has it. `start` is `None` where it is not known.
///
/// What a joint asks of two parts, its limits aside, is that points and directions of one lie
/// at fixed heights over planes and directions of the other. On a slide such a height changes by
/// the same for each mm, and on a turn it is `a + b cos x + c sin x`; one that is met at three
/// places less than a full turn apart is met all along. So a joint that holds at every step of a
/// leg holds between them too, and one that does not holds at single places at most: the parts
/// are stopped where the leg starts.
fn allows(
    (doc, model): (&Document, &ModelState),
    kept: &Kept,
    leg: &Leg,
    start: Option<&[f64]>,
    [from, to]: [f64; 2],
    unit: LegUnit,
    until: web_time::Instant,
) -> Result<(Allows, Option<Vec<f64>>)> {
    let mut joint = kept.joint.clone();
    if let Some(start) = start {
        joint.values = start.to_vec();
    }
    let values_at = |joint: &Joint, x: f64| -> Result<Found> { Ok(values_with((doc, model), joint, &leg.parts, &leg.moved(x)?)) };
    let name = &kept.named.name;
    let late = || web_time::Instant::now() >= until;
    let ran_out = || (Allows::Unknown(format!("the time ran out before the joint {name} was followed along this leg")), None);
    let angles = (0..joint.kind.dofs().len()).filter(|&i| joint.kind.is_angle(i)).count();
    let mut rows: Vec<(f64, Vec<f64>)> = Vec::with_capacity(JOINT_STEPS + 1);
    for step in 0..=JOINT_STEPS {
        if cancelled() {
            return Err(bad(CMD, "cancelled"));
        }
        if late() {
            return Ok(ran_out());
        }
        let x = from + (to - from) * step as f64 / JOINT_STEPS as f64;
        match values_at(&joint, x)? {
            None | Some((_, Some((f64::INFINITY, _)))) => {
                return Ok((Allows::Unknown(format!("where the joint {name} is on one of its parts cannot be told")), None));
            }
            Some((values, None)) => {
                joint.values.clone_from(&values);
                rows.push((x, values));
            }
            // With more than one angle the values may not have been found though there are some.
            Some((_, Some(_))) if angles > 1 => {
                let why = format!("no values of the joint {name} were found that hold the parts all the way: release it to go on");
                return Ok((Allows::Unknown(why), None));
            }
            Some((_, Some(_))) if step == 0 => {
                return Ok((Allows::UpTo(from, format!("the joint {name} does not hold the parts where the leg starts")), None));
            }
            Some((_, Some((mm, turn)))) => {
                let x = in_unit((x - from).abs(), unit);
                let off = format!("after {x} the parts are {} mm and {} degrees off it", short(mm), short(turn.to_degrees()));
                return Ok((Allows::UpTo(from, format!("the joint {name} does not allow this motion ({off})")), None));
            }
        }
    }
    let after = rows.last().map(|(_, values)| values.clone());
    if start.is_none() && kept.joint.limits.iter().enumerate().any(|(i, limit)| limit.is_some() && joint.kind.is_angle(i)) {
        let why = format!("how far the joint {name} has turned before this leg is not known, so neither is whether it stays within its limits");
        return Ok((Allows::Unknown(why), None));
    }
    // A value stays between those at two steps, or leaves them by no more than it changes by in a
    // step, where it is a height or the one angle of a turn as above.
    let mut stop: Option<(f64, String)> = None;
    for (i, limit) in kept.joint.limits.iter().enumerate() {
        let Some((lo, hi)) = limit.map(|(a, b)| (a.min(b), a.max(b))) else { continue };
        let slack = if joint.kind.is_angle(i) { HELD.1 } else { HELD.0 };
        let outside = |values: &[f64]| values.get(i).is_some_and(|v| *v < lo - slack || *v > hi + slack);
        let value = |row: &(f64, Vec<f64>)| row.1.get(i).copied().unwrap_or(0.0);
        let past = format!("the joint {name} is at its limit");
        if let Some(k) = rows.iter().position(|(_, values)| outside(values)) {
            let Some((mut clear, seed)) = k.checked_sub(1).and_then(|k| rows.get(k)).cloned() else {
                return Ok((Allows::UpTo(from, format!("the joint {name} is past its limit where the leg starts")), after));
            };
            let mut beyond = rows.get(k).map_or(clear, |row| row.0);
            joint.values = seed;
            for _ in 0..LIMIT_HALVINGS {
                if late() {
                    return Ok(ran_out());
                }
                let mid = (clear + beyond) / 2.0;
                match values_at(&joint, mid)? {
                    Some((values, None)) if !outside(&values) => clear = mid,
                    _ => beyond = mid,
                }
            }
            if stop.as_ref().is_none_or(|(at, _)| (clear - from).abs() < (at - from).abs()) {
                stop = Some((clear, past));
            }
            continue;
        }
        let step = rows.windows(2).map(|two| two.first().zip(two.last()).map_or(0.0, |(p, q)| (value(p) - value(q)).abs())).fold(0.0, f64::max);
        let (first, last) = (rows.first().map_or(0.0, value), rows.last().map_or(0.0, value));
        let bent = rows.iter().enumerate().any(|(k, row)| {
            let straight = first + (last - first) * k as f64 / JOINT_STEPS as f64;
            (value(row) - straight).abs() > slack
        });
        let near = rows.iter().any(|row| value(row) - lo < step || hi - value(row) < step);
        if bent && (near || angles > 1) {
            return Ok((Allows::Unknown(format!("whether the joint {name} stays within its limits all the way is not known")), after));
        }
    }
    Ok((stop.map_or(Allows::All, |(at, why)| Allows::UpTo(at, why)), after))
}

/// Whether the joint `kept` lets the parts stand where they have been moved by `moved` in the world, however they
/// came there: [`Allows::UpTo`] 0 where it does not. `start` are its values there with the turns of the way, `None`
/// where those are not known.
fn stands((doc, model): (&Document, &ModelState), kept: &Kept, parts: &[Carried], moved: &Mat, start: Option<&[f64]>) -> Allows {
    let (name, mut joint) = (&kept.named.name, kept.joint.clone());
    if let Some(start) = start {
        joint.values = start.to_vec();
    }
    let angles = (0..joint.kind.dofs().len()).filter(|&i| joint.kind.is_angle(i)).count();
    let values = match values_with((doc, model), &joint, parts, moved) {
        None | Some((_, Some((f64::INFINITY, _)))) => {
            return Allows::Unknown(format!("where the joint {name} is on one of its parts cannot be told"));
        }
        // With more than one angle the values may not have been found though there are some.
        Some((_, Some(_))) if angles > 1 => return Allows::Unknown(format!("no values of the joint {name} were found that hold the parts there")),
        Some((_, Some((mm, turn)))) => {
            let (mm, degrees) = (short(mm), short(turn.to_degrees()));
            return Allows::UpTo(0.0, format!("the joint {name} does not hold the parts there: they are {mm} mm and {degrees} degrees off it"));
        }
        Some((values, None)) => values,
    };
    let mut out = Allows::All;
    for (i, limit) in joint.limits.iter().enumerate() {
        let Some((lo, hi)) = limit.map(|(a, b)| (a.min(b), a.max(b))) else { continue };
        let is_angle = joint.kind.is_angle(i);
        if is_angle && start.is_none() {
            out = Allows::Unknown(format!(
                "how far the joint {name} has turned on the way there, and so whether that is within its limits, is not known"
            ));
            continue;
        }
        let slack = if is_angle { HELD.1 } else { HELD.0 };
        if values.get(i).is_some_and(|v| *v < lo - slack || *v > hi + slack) {
            return Allows::UpTo(0.0, format!("the joint {name} would be past its limit"));
        }
    }
    out
}

/// What a `basis` takes from a placement.
fn numbers(h: &mut DefaultHasher, m: &Mat) {
    m.iter().flatten().for_each(|v| v.to_bits().hash(h));
}

/// What a `basis` takes from the legs of a way.
fn hash_legs(h: &mut DefaultHasher, legs: &[Planned]) {
    for leg in legs {
        numbers(h, &leg.before);
        numbers(h, &leg.after);
        // Two turns the other way round end in the same place.
        leg.length.to_bits().hash(h);
        format!("{:?}", leg.way).hash(h);
    }
}

/// What a `basis` takes from the pairs that are left out.
fn hash_pairs(h: &mut DefaultHasher, excluded: &Ignore) {
    for (a, b) in &excluded.pairs {
        for side in [a, b] {
            let mut names: Vec<&String> = side.iter().collect();
            names.sort();
            names.hash(h);
        }
    }
}

/// The pairs that were left out, in words, each kind after a space.
fn not_checked(sweep: &Sweep, intended: &[DeclaredPair]) -> String {
    let mut out = String::new();
    if !sweep.excluded.pairs.is_empty() {
        out.push_str(" The pairs in `exclude_pairs` were not checked.");
    }
    if !intended.is_empty() {
        out.push_str(" The pairs in `intended` were not checked.");
    }
    out
}

/// The occurrences `named`, to be carried as one. One that something holds is refused.
fn carried(s: &Session, doc: &Document, named: &[Value]) -> Result<Arc<[Carried]>> {
    let mut ids: Vec<u64> = Vec::new();
    for v in named {
        let id = occurrence_id(s, Some(v), CMD)?;
        if id == 0 {
            return Err(bad(CMD, "`occurrences` must name occurrences: the root does not move"));
        }
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(bad(CMD, "`occurrences` must name at least one occurrence"));
    }
    for o in doc.occurrences.iter().filter(|o| ids.contains(&o.id)) {
        refuse_held(s, o, false, CMD)?;
    }
    carry(s, doc, &ids)
}

/// The occurrences `ids`, each with where it is. One inside another of them is carried by that one.
fn carry(s: &Session, doc: &Document, ids: &[u64]) -> Result<Arc<[Carried]>> {
    let mut parts = Vec::new();
    for &id in ids {
        let o = doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(CMD, "no such occurrence"))?;
        if above(doc, id).iter().any(|up| *up != id && ids.contains(up)) {
            continue;
        }
        if s.occurrence_id_scope_count(id)? > 1 {
            return Err(bad(
                CMD,
                format!("{} is inside a component that is placed more than once, and would move in each of them: move one of those instead", o.name),
            ));
        }
        let world = solidcraft_doc::joints::occurrence_world(doc, id);
        // The parent's place from the part's own: the one is where the other is without its transform.
        let parent = mat_inverse(&o.transform).map(|back| mat_mul(&world, &back));
        let placed = parent.and_then(|parent| Some((parent, mat_inverse(&parent)?)));
        let (parent, back) = placed.ok_or_else(|| bad(CMD, format!("where {} is cannot be told", o.name)))?;
        parts.push(Carried { occurrence: id, own: o.transform, parent, back });
    }
    Ok(parts.into())
}

/// What one leg came to.
#[derive(Default)]
struct Played {
    blocked: Option<Block>,
    unsettled: Vec<Unsettled>,
    nearest: Option<Nearest>,
    /// No pair comes nearer than this on it, also none that has no gap measured. 0: not known.
    at_least: f64,
    intended: Vec<DeclaredPair>,
    unchecked: Vec<UncheckedPair>,
    measurements: usize,
    /// The values of the kept joints at its end.
    values: Reached,
}

/// Plays leg `number` of `check`, up to where the parts are stopped on it. The kept joints have `values`
/// where it starts.
fn play_leg(
    s: &Session,
    sweep: &mut Sweep,
    check: &Check,
    planned: &Planned,
    number: usize,
    values: &Reached,
    until: web_time::Instant,
) -> Result<Played> {
    let unit = planned.unit;
    let [from, to] = check.ends(planned);
    let mut out = Played::default();
    let open = |from: f64, to: f64, pair: Option<(&str, &str)>, joint: Option<&NamedJoint>, reason: String| Unsettled {
        leg: number,
        from,
        to,
        unit,
        a: pair.map(|(a, _)| a.to_string()),
        b: pair.map(|(_, b)| b.to_string()),
        joint: joint.cloned(),
        reason,
    };
    let leg = check.carries(planned);
    // How far the joints let the parts go.
    let mut end = to;
    let mut held: Option<(&NamedJoint, String)> = None;
    for (kept, start) in check.kept.iter().zip(values) {
        let (allows, after) = allows((&check.doc, &check.model), kept, &leg, start.as_deref(), [from, to], unit, until)?;
        out.values.push(after);
        match allows {
            Allows::All => {}
            Allows::UpTo(at, why) => {
                if held.is_none() || (at - from).abs() < (end - from).abs() {
                    (end, held) = (at, Some((&kept.named, why)));
                }
            }
            Allows::Unknown(why) => out.unsettled.push(open(from, to, None, Some(&kept.named), why)),
        }
    }
    let stopped = held.map(|(joint, why)| Block {
        leg: number,
        at: end,
        clear_to: end,
        travelled: (end - from).abs(),
        unit,
        a: None,
        b: None,
        joint: Some(joint.clone()),
        exact: None,
        reason: format!("{why}. Name it in `release` to take it apart first."),
    });
    if end == from {
        out.blocked = stopped;
        return Ok(out);
    }
    if web_time::Instant::now() >= until {
        out.unsettled.push(open(from, end, None, None, "the time ran out before this leg was looked at".to_string()));
        out.blocked = stopped;
        return Ok(out);
    }
    sweep.motion = Motion::Leg(leg.into());
    sweep.positions = vec![from, end];
    sweep.step = (end - from).abs();
    let tried = match tried(s, sweep, check.tolerance) {
        Ok(tried) => tried,
        Err(e) if cancelled() => return Err(e),
        Err(e) => {
            out.unsettled.push(Unsettled { to: end, ..check.not_worked_out(planned, number, e) });
            out.blocked = stopped;
            return Ok(out);
        }
    };
    let followed = Followed::of(tried, from, check.threshold)?;
    out.measurements = followed.measurements;
    out.intended = followed.intended;
    out.at_least = followed.at_least;
    let way = |x: f64| (x - from).abs();
    out.blocked = followed.first.map(|First { a, b, exact, clear_to, at }| {
        let closer = runs_into(&a, &b, check.threshold);
        let reason = if at == from { format!("{closer} where the leg starts") } else { format!("{closer} after {}", in_unit(way(clear_to), unit)) };
        Block { leg: number, at, clear_to, travelled: way(clear_to), unit, a: Some(a), b: Some(b), joint: None, exact: Some(exact), reason }
    });
    let stop = out.blocked.as_ref().map(|block| block.at);
    out.blocked = out.blocked.take().or(stopped);
    if followed.too_many {
        out.unsettled.push(open(from, end, None, None, TOO_MANY_UNKNOWN.to_string()));
    }
    for stretch in &followed.open {
        // Only what comes before the parts are stopped matters.
        if stop.is_some_and(|stop| way(stretch.from) >= way(stop)) {
            continue;
        }
        let to = stop.filter(|stop| way(*stop) < way(stretch.to)).unwrap_or(stretch.to);
        out.unsettled.push(open(stretch.from, to, Some((&stretch.a, &stretch.b)), None, stretch.reason.to_string()));
    }
    // A pair that could not be measured where its boxes show it clear all the same is no matter.
    let is_open = |a: &str, b: &str| out.unsettled.iter().any(|u| u.a.as_deref() == Some(a) && u.b.as_deref() == Some(b));
    out.unchecked = followed.unchecked.into_iter().filter(|pair| is_open(&pair.a, &pair.b)).collect();
    out.unsettled.sort_by(|p, q| way(p.from).total_cmp(&way(q.from)).then_with(|| (&p.a, &p.b).cmp(&(&q.a, &q.b))));
    // A leg on which the parts are stopped, by a pair or a joint, is none they get through.
    let at_least = followed.at_least;
    out.nearest = followed.nearest.filter(|_| out.blocked.is_none()).map(|Near { distance, a, b, at, from, to, exact }| Nearest {
        distance,
        at_least,
        a,
        b,
        leg: number,
        at,
        unit,
        from,
        to,
        exact,
    });
    Ok(out)
}

/// What is wrong with `a` and `b` where they are too close.
fn runs_into(a: &str, b: &str, threshold: f64) -> String {
    if threshold > 0.0 { format!("{a} comes closer than {threshold} mm to {b}") } else { format!("{a} runs into {b}") }
}

/// The pair that is too close first, and where.
struct First {
    a: String,
    b: String,
    exact: bool,
    /// The position measured before it, or `at` where the two are too close from the start.
    clear_to: f64,
    at: f64,
}

/// A stretch in which it is not known whether a pair is too close.
struct Open {
    from: f64,
    to: f64,
    a: String,
    b: String,
    reason: &'static str,
    /// The pair is known to be clear at every position measured: it is only not known between them.
    between: bool,
}

/// The pair that comes nearest, and where.
struct Near {
    distance: f64,
    a: String,
    b: String,
    at: f64,
    from: Option<[f64; 3]>,
    to: Option<[f64; 3]>,
    exact: bool,
}

/// What a sweep of [`super::between`] says of the way of the parts, from its first position on.
struct Followed {
    first: Option<First>,
    open: Vec<Open>,
    /// There were too many pairs that no box is known for to follow them all.
    too_many: bool,
    unchecked: Vec<UncheckedPair>,
    nearest: Option<Near>,
    /// No pair comes nearer than this. 0 with one that no gap could be measured of or that was left out, for it may
    /// be anywhere. Infinite without a pair.
    at_least: f64,
    intended: Vec<DeclaredPair>,
    measurements: usize,
}

impl Followed {
    fn of(tried: Tried, from: f64, threshold: f64) -> Result<Followed> {
        let Some(gaps) = tried.gaps else { return Err(bad(CMD, "the leg was not followed")) };
        let way = |x: f64| (x - from).abs();
        let pairs = || tried.states.iter().zip(&gaps.pairs);
        let first = pairs()
            .filter_map(|(pair, gap)| Some((pair, gap.exact, gap.passage.blocked?)))
            .min_by(|(p, _, [_, x]), (q, _, [_, y])| way(*x).total_cmp(&way(*y)).then_with(|| (&p.a, &p.b).cmp(&(&q.a, &q.b))));
        let first = first.map(|(pair, exact, [clear_to, at])| First { a: pair.a.clone(), b: pair.b.clone(), exact, clear_to, at });
        let mut open = Vec::new();
        for (pair, gap) in pairs() {
            let reason = gap.uncertain.unwrap_or("what was measured does not tell whether the pair is too close");
            let between = gap.passage.unknown.is_none();
            open.extend(gap.passage.open.iter().map(|&[from, to]| Open { from, to, a: pair.a.clone(), b: pair.b.clone(), reason, between }));
        }
        let least = pairs()
            .filter_map(|(pair, gap)| Some((pair, gap, gap.least?)))
            .min_by(|(p, _, (d, ..)), (q, _, (e, ..))| d.total_cmp(e).then_with(|| (&p.a, &p.b).cmp(&(&q.a, &q.b))));
        let too_many = gaps.left_out.contains(&TOO_MANY_UNKNOWN);
        // A pair left out by its boxes is farther apart than the clearance, and more is known of it only
        // where the nearest pairs were measured. Of one left out for want of a box nothing is.
        let left_out = match gaps.left_out.contains(&NEAREST_NOT_MEASURED) {
            _ if too_many => 0.0,
            true => threshold,
            false => f64::INFINITY,
        };
        let at_least = gaps.pairs.iter().map(|gap| gap.at_least.unwrap_or(0.0)).fold(left_out, f64::min);
        let nearest = least.map(|(pair, gap, (distance, at, near))| {
            // The points are kept in the order of the two names.
            let near = near.map(|[p, q]| if pair.a <= pair.b { [p, q] } else { [q, p] }).map(|two| two.map(|p| [p.x, p.y, p.z]));
            let (a, b) = (pair.a.clone(), pair.b.clone());
            Near { distance, a, b, at, from: near.map(|[p, _]| p), to: near.map(|[_, q]| q), exact: gap.exact }
        });
        Ok(Followed {
            first,
            open,
            too_many,
            unchecked: gaps.unchecked,
            nearest,
            at_least,
            intended: tried.intended,
            measurements: tried.measurements,
        })
    }
}
