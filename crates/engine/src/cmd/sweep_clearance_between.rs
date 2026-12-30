//! `gap_tolerance` of `inspect.sweep_clearance` (#39282): each pair's least gap over the whole
//! sweep, not only at the positions `step` names, and every stretch of it where the pair is closer
//! than the clearance.
//!
//! Between two positions the gap changes no faster than the parts move past each other
//! ([`cad_geom::travel_bound`]), so the gaps measured at the two and the travel between them give
//! the least it can be there. Where that leaves more than the tolerance open, the stretch is
//! halved and measured in the middle, until every pair is settled or the budget runs out. The
//! gaps are `inspect.clearance`'s, on the exact faces; boxes only leave out what they show to be
//! farther apart, and a pair with a mesh body is measured on the triangles and says so. Two solids
//! that `inspect.clearance` can only measure on their display triangles count as not measured, and
//! those that share a small volume, which it takes for a contact, as touching only where every
//! piece of it is shown to be no thicker than how exactly they are known
//! ([`cad_geom::shared_part`]).
//!
//! The bound holds only for a motion that is known between the positions too. The parts' places
//! and shapes are therefore checked at every position measured against the one motion the sweep asks
//! for ([`Course`]): a body that is made anew from where others are placed, such as the mirror image
//! of a part that moves, has no known way between two positions. A sweep whose joints could move the
//! parts in another way in between (a closed loop, a motion link) is never certain.
//!
//! A slide is followed, by a direction or a joint that slides, and each leg of a route, slide or
//! turn ([`super::removal_path`]). A joint that turns is measured at the positions tried alone, and
//! its reply is not certain.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cad_geom::rigid_way::Way;
use cad_geom::shared_part::{SharedPart, SharedPiece, shared_part};
use cad_geom::travel_bound::{gap_ceiling, gap_error, gap_floor, gap_range, slide_per_unit, travel_between};
use cad_geom::triangle_crossing::{TriangleCrossing, triangle_crossing};
use cad_geom::triangle_parts::{TrianglePart, triangle_parts};
use serde_json::Value;
use solidcraft_doc::joints::JointKind;
use solidcraft_doc::{Mat, ModelBody, mat_inverse};
use solidcraft_geom::mesh_distance::{MeshClosest, TriangleSet, box_gap};
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{Body, CurvedFaces, DisplayShare, FaceModes, MeshSpec, PlanStats, PlanarFaces, PointClass, WeakBodyIdentity, placed_mesh};

use super::super::clearance::{pair_shape_budget, shape_cache_budget};
use super::super::interference::Declared;
use super::{
    BoxKind, CMD, Gap, MAX_CLEARANCE, MAX_MEASUREMENTS, MAX_PAIRS, Motion, PairState, Seen, Sweep, Tried, clearances, key, point, pose, rows,
    seen_in, sweep_boxes, text,
};
use crate::params::bad;
use crate::schema::motion_analysis::DeclaredPair;
use crate::schema::sweep_clearance::UncheckedPair;
use crate::{Result, Session};

/// How exactly a gap is measured and a part is placed (mm): `inspect.clearance` gives 0 for a gap
/// below it. A bound worked out from a gap is lowered by it.
const SLACK: f64 = 1e-6;
/// Most that two bodies' boxes are grown by together (mm) and still show that the two touch at
/// most. A body made here has a tolerance of 0.00002; one that is known less well may reach
/// farther into the other than a touch.
const MOST_GROWN: f64 = 1e-4;
/// How long the search between the positions may take (s), and before it all the measurements on
/// triangles together at the positions the sweep names. The browser's one thread has less.
const SEARCH_S: f64 = if cfg!(target_arch = "wasm32") { 10.0 } else { 60.0 };
/// The nearest pairs, by their boxes, tried for a first gap that tells how far apart a pair may be
/// and still hold the least one.
const NEAREST_TRIED: usize = 16;
/// The longest travel, in tolerances, between two neighbouring positions where a pair is too close
/// that is given as too close throughout. A shorter free stretch between them may not be listed.
const SHORT_FREE: f64 = 10.0;
/// Halvings of one pair's stretches longer than [`SHORT_FREE`] that lie between two positions
/// where it is too close, to find where it comes free in between, and of those left open at an
/// end. No round of them is begun past it (a round begun is finished), and the pair is
/// not certain while such a stretch is left.
const MAX_WINDOWS: usize = 32;
/// The places where the triangles of a pair cross, the longest crossings first, that are looked at
/// for a point inside both bodies.
const CROSSINGS_TRIED: usize = 8;
/// The pairs of triangles of two bodies that are looked at for where they cross. Two meshes that
/// lie on each other, or hold the same triangle many times, have far more that may.
pub(super) const TRIANGLE_PAIRS_TRIED: usize = 1 << 20;
/// How many pairs of triangles are looked at between two looks at the time and at whether the call
/// was cancelled.
pub(super) const PAIRS_BETWEEN_LOOKS: usize = 1 << 12;
/// The pairs of triangles of two bodies that are looked at for the nearest two, about 20 seconds'
/// worth; past them the pair counts as not measured. Two flat faces of a million triangles each,
/// straight over each other, take 45 million: every triangle is as near as the nearest there. Two
/// spheres side by side take some hundred.
const NEAREST_PAIRS_TRIED: usize = 1 << 26;
/// Where the probe that tells the moving parts from the others is taken, as a share of the sweep:
/// not a simple fraction, so that it falls on no position of an even step.
const PROBE: f64 = 0.381_966_011_250_105;
/// How many pairs are measured at a position given before the time is looked at again.
const PAIRS_AT_ONCE: usize = 32;

/// What a body is held against its course in when no box is known to hold it (mm).
const ANYWHERE: Aabb3 = Aabb3 { min: Vec3::new(-1e3, -1e3, -1e3), max: Vec3::new(1e3, 1e3, 1e3) };

/// What a pair's gap is over the whole sweep.
pub(super) struct Between {
    /// The least gap measured, the first position it is reached at and the nearest points there.
    pub least: Option<(f64, f64, Option<[Vec3; 2]>)>,
    /// The gap is nowhere less than this.
    pub at_least: Option<f64>,
    /// The least gap is no more than this. `None` where that is `least` itself, measured on exact
    /// faces.
    pub at_most: Option<f64>,
    /// The stretches where the pair is closer than the clearance, in sweep order.
    pub too_close: Vec<[f64; 2]>,
    /// Why the least gap, the first position it is reached at or a stretch is not known to the
    /// tolerance. `None`: it is.
    pub uncertain: Option<&'static str>,
    /// Every gap was measured on exact faces.
    pub exact: bool,
    /// A position could not be measured: the pair is in [`Gaps::unchecked`].
    pub missed: bool,
    /// How far the pair gets.
    pub passage: Passage,
}

/// How far a pair gets from the first position on.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Passage {
    /// The stretches before `blocked` where it is not known whether the pair is too close, in
    /// sweep order.
    pub open: Vec<[f64; 2]>,
    /// The first position where the pair is too close for certain, after the one measured before
    /// it. The two are one where the sweep starts too close, or where the one before is open.
    pub blocked: Option<[f64; 2]>,
    /// The first position measured where it is not known whether the pair is too close.
    pub unknown: Option<f64>,
}

/// Every pair's gap over the sweep, in the order of the pairs.
pub(super) struct Gaps {
    pub pairs: Vec<Between>,
    /// The pairs with a position that could not be measured.
    pub unchecked: Vec<UncheckedPair>,
    /// Why no pair of the sweep is certain, when that is so.
    pub uncertain: Option<&'static str>,
    /// Why a pair that is not among these could matter all the same: the sweep is not certain then,
    /// though a pair of it may be.
    pub left_out: Vec<&'static str>,
}

/// Why a pair that the boxes left out could be the nearest: no gap was measured that rules it out.
pub(super) const NEAREST_NOT_MEASURED: &str =
    "None of the nearest pairs could be measured: one left out by its box may be nearer than every gap measured.";
/// Why not every pair that no box may leave out is followed.
pub(super) const TOO_MANY_UNKNOWN: &str =
    "A body that no box is known to hold between the positions measured has too many pairs to follow them all: some were left out.";

/// Why a pair with a position that could not be measured is not certain.
const NOT_MEASURED: &str = "some positions could not be measured";

impl Gaps {
    /// Takes that pair `i`, of the bodies `a` and `b`, could not be measured at `x`, where its
    /// first contact was looked for: like any position not measured, it leaves the pair unsettled.
    pub(super) fn missed(&mut self, i: usize, [a, b]: [&str; 2], x: f64) {
        let told = self.pairs.get_mut(i).is_some_and(|pair| {
            pair.uncertain.get_or_insert(NOT_MEASURED);
            std::mem::replace(&mut pair.missed, true)
        });
        if !told {
            let reason = format!("could not be measured at {x}, where its first contact was looked for");
            self.unchecked.push(UncheckedPair { a: a.to_string(), b: b.to_string(), reason });
        }
    }
}

/// Whether a body stands still or goes with the sweep.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Goes {
    Still,
    /// Along this one of the course's ways.
    Along(usize),
    /// Neither, or its shape is not the same all along: nothing is known of it between two
    /// positions.
    Astray,
}

/// One body of the sweep where it starts.
struct Traveller {
    /// Back from where the body was placed at the start.
    back: Mat,
    /// A box that holds it there. `None`: none is known to.
    bounds: Option<Aabb3>,
    /// What the box was grown by on every side: how exactly the body is known.
    grown: f64,
    /// The box is not the exact one, which has not been asked for yet.
    enclosing: bool,
    /// What was placed there.
    shape: Body,
    goes: Goes,
}

/// A body in one copy of the design: where it is placed, and what is placed there.
struct Placed {
    frame: Mat,
    shape: Body,
}

/// The one motion of a sweep: which bodies go with it, and where they are at any position.
struct Course {
    /// The first position, where the bodies' boxes were taken.
    from: f64,
    /// What the bodies that go along are moved by for each unit of the sweep: one way for all of
    /// them, or one for each of the parts that move by themselves.
    ways: Vec<Way>,
    bodies: HashMap<String, Traveller>,
}

/// The bodies of `t` where they are placed, by name.
fn places(t: &Session) -> HashMap<String, Placed> {
    let model = t.model.state();
    // Two that go by one name are not told apart: they are left out, and nothing is known of them.
    let mut shapes: HashMap<&str, Option<&Body>> = HashMap::with_capacity(model.bodies.len());
    for b in &model.bodies {
        shapes.entry(b.definition_name()).and_modify(|shape| *shape = None).or_insert(Some(&b.body));
    }
    let frames = t.doc.body_frames_with_source(&model).into_iter();
    frames
        .filter_map(|(name, source, _, _, frame)| {
            let shape = (*shapes.get(source.as_str())?)?.clone();
            Some((name, Placed { frame, shape }))
        })
        .collect()
}

/// Whether two copies of the design have a body in the same shape. One that a copy made anew is
/// compared by what it is made of.
pub(super) fn same_geometry(a: &Body, b: &Body) -> bool {
    a.same_shape(b) || if a.is_mesh() || b.is_mesh() { same_mesh_body(a, b) } else { a.same_content(b) }
}

/// Whether two bodies are mesh bodies of the same triangles, read where they are. A mesh body has no
/// faces: its triangles are its shape. False where one is a solid.
fn same_mesh_body(a: &Body, b: &Body) -> bool {
    let (Some((of_a, a)), Some((of_b, b))) = (a.triangle_mesh(), b.triangle_mesh()) else { return false };
    let corners = |of: &[Vec3], triangle: &[u32; 3]| triangle.map(|corner| of.get(corner as usize).copied());
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| corners(of_a, x) == corners(of_b, y))
}

/// The triangles of `set`, in its order.
fn triangles(set: &TriangleSet) -> impl Iterator<Item = [Vec3; 3]> + Clone {
    (0u32..).map_while(move |t| set.triangle(t))
}

impl Course {
    /// The course of `sweep`, told from copies posed at its first position, its last and one
    /// between them. The copies are given back too, with where they stand.
    fn of(s: &Session, sweep: &Sweep) -> Result<(Course, Vec<(f64, Session)>)> {
        let (from, to) = (sweep.positions.first().copied().unwrap_or(0.0), sweep.positions.last().copied().unwrap_or(0.0));
        let mut kept = Vec::new();
        for x in [from, from + (to - from) * PROBE, to] {
            stop_if_cancelled()?;
            kept.push((x, pose(s, &sweep.motion, x, &sweep.cache)?));
        }
        let placed: Vec<(f64, HashMap<String, Placed>)> = kept.iter().map(|(x, t)| (*x, places(t))).collect();
        let mut course = Course { from, ways: Vec::new(), bodies: HashMap::new() };
        if let (Some((_, first)), Some((_, placed))) = (kept.first(), placed.first()) {
            let world = first.world_state()?;
            let wanted: HashSet<&str> = sweep.moving.iter().chain(&sweep.candidates).map(String::as_str).collect();
            let bodies: Vec<&ModelBody> = world.bodies.iter().filter(|b| wanted.contains(b.name.as_str())).collect();
            let (meshes, solids): (Vec<&ModelBody>, Vec<&ModelBody>) = bodies.into_iter().partition(|b| b.body.is_mesh());
            let boxes = meshes.iter().map(|b| (b.mesh_bounds(), BoxKind::Exact)).chain(sweep_boxes(&solids));
            for (b, (bounds, kind)) in meshes.iter().chain(&solids).zip(boxes) {
                let Some(at) = placed.get(&b.name) else { continue };
                let Some(back) = mat_inverse(&at.frame) else { continue };
                let grown = known(&b.body);
                let bounds = (kind != BoxKind::Outline && !bounds.is_empty()).then(|| bounds.inflated(grown));
                let (enclosing, shape) = (kind != BoxKind::Exact, at.shape.clone());
                course.bodies.insert(b.name.clone(), Traveller { back, bounds, grown, enclosing, shape, goes: Goes::Still });
            }
        }
        course.ways = match &sweep.motion {
            Motion::Slide { direction, .. } => vec![Way::Slide(*direction)],
            Motion::Joint { .. } => course.slid_by(sweep, &placed).map(Way::Slide).into_iter().collect(),
            Motion::Leg(together) => together.ways(),
        };
        let unfollowed = |name: &str| matches!(&sweep.motion, Motion::Leg(together) if together.unfollowed.contains(name));
        for name in course.bodies.keys().cloned().collect::<Vec<_>>() {
            let goes = if !unfollowed(&name) && placed.iter().all(|(_, at)| course.keeps_shape(&name, at)) {
                let along = (0..course.ways.len()).map(Goes::Along);
                [Goes::Still].into_iter().chain(along).find(|&goes| placed.iter().all(|(x, at)| course.stands(&name, goes, *x, at)))
            } else {
                None
            };
            if let Some(body) = course.bodies.get_mut(&name) {
                body.goes = goes.unwrap_or(Goes::Astray);
            }
        }
        Ok((course, kept))
    }

    /// What a joint that slides moves its part by for each unit of its value, told from the moving
    /// bodies at the probe.
    fn slid_by(&self, sweep: &Sweep, placed: &[(f64, HashMap<String, Placed>)]) -> Option<Vec3> {
        let (x, placed) = placed.get(1)?;
        slide_per_unit(sweep.moving.iter().filter_map(|name| Some([self.bodies.get(name)?.back, placed.get(name)?.frame])), x - self.from)
    }

    /// What a body that `goes` so is moved by for each unit of the sweep. `None`: not known.
    fn way(&self, goes: Goes) -> Option<Way> {
        match goes {
            Goes::Still => Some(Way::STILL),
            Goes::Along(way) => self.ways.get(way).copied(),
            Goes::Astray => None,
        }
    }

    /// Whether body `name` is, at position `x`, where it is when it `goes` so.
    fn stands(&self, name: &str, goes: Goes, x: f64, placed: &HashMap<String, Placed>) -> bool {
        let (Some(body), Some(now), Some(way)) = (self.bodies.get(name), placed.get(name), self.way(goes)) else { return false };
        way.off(&body.bounds.unwrap_or(ANYWHERE), &body.back, &now.frame, x - self.from) <= SLACK
    }

    /// Whether body `name` is `placed` in the shape it has where the sweep starts. A feature that
    /// reads where parts are placed makes its body anew at each position, on a frame that says
    /// nothing of it.
    fn keeps_shape(&self, name: &str, placed: &HashMap<String, Placed>) -> bool {
        self.bodies.get(name).zip(placed.get(name)).is_some_and(|(body, now)| same_geometry(&body.shape, &now.shape))
    }

    /// Marks the bodies that `t`, posed at `x`, has elsewhere than the course does, or in another
    /// shape. True when there are any.
    fn check(&mut self, t: &Session, x: f64) -> bool {
        let placed = places(t);
        let astray: Vec<String> = self
            .bodies
            .iter()
            .filter(|(name, b)| b.goes != Goes::Astray && !(self.stands(name, b.goes, x, &placed) && self.keeps_shape(name, &placed)))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &astray {
            if let Some(body) = self.bodies.get_mut(name) {
                body.goes = Goes::Astray;
            }
        }
        !astray.is_empty()
    }

    /// The farthest any point of one body of the pair moves against the other for each unit of the
    /// sweep. `None`: not known.
    fn rate(&self, a: &str, b: &str) -> Option<f64> {
        let (a, b) = (self.bodies.get(a)?, self.bodies.get(b)?);
        Way::rate_apart(&self.way(a.goes)?, a.bounds.as_ref(), &self.way(b.goes)?, b.bounds.as_ref())
    }

    /// The box that holds body `name` everywhere from position `x` to `y`.
    fn bounds_over(&self, name: &str, x: f64, y: f64) -> Option<Aabb3> {
        let body = self.bodies.get(name)?;
        Some(self.way(body.goes)?.box_over(&body.bounds?, x - self.from, y - self.from))
    }

    /// How far apart the pair is at least from position `x` to `y`, by its boxes alone: 0 where
    /// they show that it touches at most. `None`: they say nothing.
    fn apart(&self, a: &str, b: &str, x: f64, y: f64) -> Option<f64> {
        let (over_a, over_b) = (self.bounds_over(a, x, y)?, self.bounds_over(b, x, y)?);
        let gap = apart(Some(over_a), Some(over_b));
        if gap > 0.0 {
            return Some(gap);
        }
        let grown = gap_error(self.bodies.get(a)?.grown, self.bodies.get(b)?.grown);
        (grown <= MOST_GROWN && !over_a.may_penetrate(&over_b, grown + SLACK)).then_some(0.0)
    }

    /// Takes the exact boxes of the bodies `names` that so far have a larger one.
    fn refine<'a>(&mut self, first: &Session, names: impl IntoIterator<Item = &'a str>) -> Result<()> {
        let names: HashSet<&str> = names.into_iter().filter(|n| self.bodies.get(*n).is_some_and(|b| b.enclosing)).collect();
        if names.is_empty() {
            return Ok(());
        }
        for b in first.world_state()?.bodies.iter().filter(|b| names.contains(b.name.as_str())) {
            stop_if_cancelled()?;
            if let (Some(body), Ok(exact)) = (self.bodies.get_mut(&b.name), b.body.exact_bounds()) {
                body.enclosing = false;
                if !exact.is_empty() {
                    body.bounds = Some(exact.inflated(body.grown));
                }
            }
        }
        Ok(())
    }
}

/// How exactly a body is known (mm).
fn known(body: &Body) -> f64 {
    body.tolerance().max(0.0) + SLACK
}

/// How far apart what two boxes hold is at least. 0 where the boxes meet or one is not known.
fn apart(a: Option<Aabb3>, b: Option<Aabb3>) -> f64 {
    a.zip(b).map(|(a, b)| box_gap(&a, &b)).filter(|gap| gap.is_finite()).unwrap_or(0.0)
}

fn stop_if_cancelled() -> Result<()> {
    if solidcraft_kernel::watch::cancelled() { Err(bad(CMD, "cancelled")) } else { Ok(()) }
}

/// Whether the parts that `motion` moves could take another way between two positions than the one
/// they are on at both: their joints close a loop, or a motion link ties a joint of theirs to
/// another. The parts are those joined to `motion`'s own through joints, up to what is grounded.
pub(super) fn may_leave_the_course(s: &Session, motion: &Motion) -> bool {
    // The parts of a leg are put where it has them, whatever their joints would make of it.
    if matches!(motion, Motion::Leg(_)) {
        return false;
    }
    let doc = s.doc.active_assembly();
    let joints: Vec<_> = doc.assembly.joints.iter().filter(|j| !j.suppressed).collect();
    // A slide moves its occurrence even when it is grounded.
    let slid = |o: u64| matches!(motion, Motion::Slide { occurrence, .. } if *occurrence == o);
    let fixed: HashSet<u64> = doc.occurrences.iter().filter(|x| x.grounded).map(|x| x.id).collect();
    let grounded = |o: u64| o == 0 || (!slid(o) && fixed.contains(&o));
    // Parts a rigid joint holds together are one.
    let mut held: HashMap<u64, u64> = HashMap::new();
    let ends = |j: &solidcraft_doc::joints::Joint| [j.a.occurrence, j.b.occurrence].map(|o| if grounded(o) { 0 } else { o });
    fn root(held: &mut HashMap<u64, u64>, mut o: u64) -> u64 {
        while let Some(&up) = held.get(&o) {
            // The way up is made shorter for the next one.
            if let Some(&above) = held.get(&up) {
                held.insert(o, above);
            }
            o = up;
        }
        o
    }
    for j in joints.iter().filter(|j| j.kind == JointKind::Rigid) {
        let [a, b] = ends(j).map(|o| root(&mut held, o));
        // The ground, 0, stays a root.
        if a != b {
            held.insert(a.max(b), a.min(b));
        }
    }
    let moving: Vec<_> = joints.iter().filter(|j| j.kind != JointKind::Rigid).map(|j| (j.id, ends(j).map(|o| root(&mut held, o)))).collect();
    let mut parts: HashSet<u64> = match motion {
        Motion::Slide { occurrence, .. } => [root(&mut held, *occurrence)].into(),
        Motion::Joint { id } => moving.iter().filter(|(j, _)| j == id).flat_map(|(_, ends)| *ends).collect(),
        Motion::Leg(_) => HashSet::new(),
    };
    parts.remove(&0);
    let mut joined: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
    for (id, [a, b]) in &moving {
        joined.entry(*a).or_default().push((*id, *b));
        joined.entry(*b).or_default().push((*id, *a));
    }
    let mut own: HashSet<u64> = HashSet::new();
    let mut next: Vec<u64> = parts.iter().copied().collect();
    while let Some(o) = next.pop() {
        for (id, other) in joined.get(&o).into_iter().flatten() {
            own.insert(*id);
            if *other != 0 && parts.insert(*other) {
                next.push(*other);
            }
        }
    }
    let on_ground = moving.iter().any(|(id, ends)| own.contains(id) && ends.contains(&0));
    // A tree of n parts has n - 1 joints, one more when it stands on the ground.
    let looped = own.len() + 1 > parts.len() + usize::from(on_ground);
    let linked = doc.assembly.links.iter().any(|l| match motion {
        Motion::Slide { .. } => own.contains(&l.a) || own.contains(&l.b),
        Motion::Joint { id } => l.a == *id || l.b == *id,
        Motion::Leg(_) => false,
    });
    (looped && !own.is_empty()) || linked
}

/// A pair at one position.
struct Point {
    /// The position.
    at: f64,
    /// The gap is at least and at most this.
    lo: f64,
    hi: f64,
    /// What was measured; `None` where the boxes showed the pair clear and farther apart than its
    /// least gap.
    seen: Option<Seen>,
}

impl Point {
    fn of(x: f64, seen: Seen) -> Self {
        let [lo, hi] = match seen {
            Seen::Overlap => [0.0, 0.0],
            // The faces may stand as far apart as the triangles stand off them, or as their
            // tolerances come to.
            Seen::MeshOverlap { off, .. } | Seen::MaybeOverlap { off } => gap_range(0.0, gap_error(off, SLACK)),
            Seen::Gap(g) => gap_range(g.distance, gap_error(g.off, SLACK)),
            Seen::Unchecked => [f64::NEG_INFINITY, f64::INFINITY],
        };
        Point { at: x, lo, hi, seen: Some(seen) }
    }

    /// Not measured: the boxes show the pair at least `apart` there.
    fn clear(x: f64, apart: f64) -> Self {
        let [lo, _] = gap_range(apart, SLACK);
        Point { at: x, lo, hi: f64::INFINITY, seen: None }
    }

    fn close(&self, threshold: f64) -> Option<bool> {
        self.seen.map_or(Some(false), |seen| seen.in_contact(threshold))
    }

    fn distance(&self) -> Option<f64> {
        match self.seen? {
            Seen::Overlap | Seen::MeshOverlap { .. } | Seen::MaybeOverlap { .. } => Some(0.0),
            Seen::Gap(g) => Some(g.distance),
            Seen::Unchecked => None,
        }
    }

    /// How far the triangles it was measured on stand off the faces.
    fn off(&self) -> f64 {
        match self.seen {
            Some(Seen::Gap(g)) => g.off,
            Some(Seen::MeshOverlap { off, .. }) => off,
            _ => 0.0,
        }
    }

    /// Whether it was measured on triangles.
    fn on_triangles(&self) -> bool {
        matches!(self.seen, Some(Seen::Gap(Gap { exact: false, .. }) | Seen::MeshOverlap { .. }))
    }

    /// Whether the pair may be too close or not: the triangles it was measured on stand off the
    /// faces by that much, or what the two share may be no more than a touch. [`Point::close`] then
    /// says what the triangles do, and that the two overlap.
    fn undecided(&self, threshold: f64) -> bool {
        match self.seen {
            Some(Seen::Gap(g)) => g.off > 0.0 && self.lo < threshold && threshold <= self.hi,
            Some(Seen::MeshOverlap { sure, .. }) => !sure && threshold <= self.hi,
            Some(Seen::MaybeOverlap { .. }) => threshold <= self.hi,
            _ => false,
        }
    }

    /// Whether the pair is too close, where that is certain.
    fn known_close(&self, threshold: f64) -> Option<bool> {
        self.close(threshold).filter(|_| !self.undecided(threshold))
    }
}

/// Why a stretch between two positions is halved, the most pressing first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Halve {
    /// The least gap, or a stretch that is too close, may lie in it.
    Gap,
    /// The least gap is first reached in it.
    First,
    /// The pair is too close at both ends and may come free between them, or it is left open at
    /// both whether it is.
    Window,
}

/// What is known of a stretch between two positions.
enum Stretch {
    Settled,
    Halve(Halve),
    /// Something may lie in it that halving it does not find.
    Open,
    /// Too close at both ends, or left open there, and too long to be given as the same
    /// throughout.
    Long,
}

/// One pair followed over the sweep.
struct Track {
    a: String,
    b: String,
    /// Not followed past its first contact.
    ignored: bool,
    /// Not followed past the first position where it is too close for certain.
    first_only: bool,
    /// The farthest one body moves against the other for each unit of the sweep.
    rate: Option<f64>,
    /// In sweep order.
    points: Vec<Point>,
    windows: usize,
    /// At how many of the positions given it was not looked at, for want of time.
    late: usize,
}

/// What a search looks for.
#[derive(Clone, Copy)]
struct Aim {
    threshold: f64,
    tolerance: f64,
}

impl Track {
    fn least(&self) -> Option<f64> {
        self.points.iter().filter_map(Point::distance).min_by(f64::total_cmp)
    }

    /// Whether the pair is not followed past the position `p`.
    fn ends_at(&self, p: &Point, threshold: f64) -> bool {
        (self.ignored && p.close(threshold) == Some(true)) || (self.first_only && p.known_close(threshold) == Some(true))
    }

    /// Adds a position in its place. A pair not followed past its first contact ends there.
    fn add(&mut self, point: Point, forward: bool, threshold: f64) {
        let before = |p: &Point| if forward { p.at < point.at } else { p.at > point.at };
        let at = self.points.partition_point(before);
        self.points.insert(at, point);
        if let Some(first) = self.points.iter().position(|p| self.ends_at(p, threshold)) {
            self.points.truncate(first + 1);
        }
    }

    /// The least the gap is between the positions `p` and `q`, below 0 where the two may overlap.
    fn floor(&self, course: &Course, p: &Point, q: &Point) -> f64 {
        let Some(travel) = self.travel(p, q) else { return f64::NEG_INFINITY };
        let floor = gap_floor(p.lo, q.lo, travel);
        let boxes = course.apart(&self.a, &self.b, p.at, q.at).map(|apart| gap_range(apart, SLACK));
        boxes.map_or(floor, |[apart, _]| floor.max(apart))
    }

    /// How far one body goes past the other from `p` to `q` at most. `None`: not known.
    fn travel(&self, p: &Point, q: &Point) -> Option<f64> {
        self.rate.map(|rate| travel_between(rate, p.at, q.at))
    }

    fn stretch(&self, course: &Course, aim: Aim, least: f64, p: &Point, q: &Point) -> Stretch {
        let Some(travel) = self.travel(p, q) else { return Stretch::Open };
        let mid = (p.at + q.at) / 2.0;
        let fine = travel <= aim.tolerance || mid == p.at || mid == q.at;
        let floor = self.floor(course, p, q);
        // Whether the pair may come too close in here, and whether the least gap may be in here by
        // more than the tolerance; it is never below 0.
        let near = floor < aim.threshold - 2.0 * SLACK;
        let lower = floor.max(0.0) < least - aim.tolerance - 2.0 * SLACK;
        let undecided = [p, q].map(|p| p.undecided(aim.threshold));
        let window = if self.windows < MAX_WINDOWS { Stretch::Halve(Halve::Window) } else { Stretch::Long };
        match (p.close(aim.threshold), q.close(aim.threshold)) {
            (None, None) => Stretch::Open,
            (None, _) | (_, None) if !near && !lower => Stretch::Settled,
            (None, _) | (_, None) if fine => Stretch::Open,
            (None, _) | (_, None) => Stretch::Halve(Halve::Gap),
            _ if fine => Stretch::Settled,
            _ if lower => Stretch::Halve(Halve::Gap),
            // Left open at both ends, by a gap that may stay beside the clearance all the way: only
            // so many positions are spent on finding one between them that is not.
            _ if undecided == [true, true] => window,
            (Some(x), Some(y)) if x != y => Stretch::Halve(Halve::Gap),
            (Some(false), _) if near => Stretch::Halve(Halve::Gap),
            (Some(false), _) => Stretch::Settled,
            // Too close at both ends. It is so throughout, or free for a short way at most. Where one
            // end is left open the other is brought near it, to tell how long it stays so.
            _ if gap_ceiling(p.hi, q.hi, travel) < aim.threshold => Stretch::Settled,
            _ if travel <= SHORT_FREE * aim.tolerance && undecided == [false, false] => Stretch::Settled,
            _ => window,
        }
    }

    /// The positions to measure next, and why. Only the most pressing reason is of interest.
    fn halvings(&self, course: &Course, aim: Aim) -> Vec<(Halve, f64)> {
        let Some(least) = self.least() else { return Vec::new() };
        let mut out: Vec<(Halve, f64)> = Vec::new();
        for two in self.points.windows(2) {
            let [p, q] = two else { continue };
            if let Stretch::Halve(why) = self.stretch(course, aim, least, p, q) {
                out.push((why, (p.at + q.at) / 2.0));
            }
        }
        out.extend(self.before_first(aim, least).map(|mid| (Halve::First, mid)));
        out
    }

    /// The middle of the stretch that ends at the first position as near as `least`, while that is
    /// longer than the tolerance: the pair may come as near before that position.
    fn before_first(&self, aim: Aim, least: f64) -> Option<f64> {
        let first = self.first_least(least)?;
        let [p, q] = self.points.get(first.checked_sub(1)?..=first)? else { return None };
        let mid = (p.at + q.at) / 2.0;
        (self.travel(p, q)? > aim.tolerance && mid != p.at && mid != q.at).then_some(mid)
    }

    /// The first position as near as `least`, as nearly as a gap is measured.
    fn first_least(&self, least: f64) -> Option<usize> {
        self.points.iter().position(|p| p.distance().is_some_and(|d| d <= least + SLACK))
    }

    /// Whether it is left open for more than the tolerance, or wherever the pair was measured, if
    /// it is too close. A pass through the clearance leaves it open for a short way.
    fn undecided(&self, aim: Aim) -> bool {
        let open = |p: &Point| p.undecided(aim.threshold);
        self.points.chunk_by(|p, q| open(p) && open(q)).any(|run| {
            let (Some(first), Some(last)) = (run.first(), run.last()) else { return false };
            open(first) && (run.len() == self.points.len() || self.travel(first, last).is_some_and(|travel| travel > aim.tolerance))
        })
    }

    /// How far the pair gets. A stretch between two clear positions is open where the pair could
    /// come too close in it, unless it is no longer than the tolerance.
    fn passage(&self, course: &Course, aim: Aim) -> Passage {
        let mut out = Passage::default();
        let open = |out: &mut Passage, from: f64, to: f64| match out.open.last_mut() {
            Some(last) if last[1] == from => last[1] = to,
            _ => out.open.push([from, to]),
        };
        let passes = |p: &Point, q: &Point| self.floor(course, p, q) >= aim.threshold - 2.0 * SLACK;
        let (mut before, mut last_clear): (Option<&Point>, Option<&Point>) = (None, None);
        for p in &self.points {
            let clear = before.filter(|q| q.known_close(aim.threshold) == Some(false));
            let known = p.known_close(aim.threshold);
            if known == Some(true) {
                out.blocked = Some([clear.unwrap_or(p).at, p.at]);
                if let (Some(q), None) = (before, clear) {
                    open(&mut out, q.at, p.at);
                    // Left open for a short way only, as it comes too close: that is where it does.
                    let short = |c: &&Point| self.travel(c, p).is_some_and(|travel| travel <= SHORT_FREE * aim.tolerance);
                    if let Some(c) = last_clear.filter(short)
                        && out.open.pop_if(|run| run[0] == c.at).is_some()
                    {
                        out.blocked = Some([c.at, p.at]);
                    }
                }
                return out;
            }
            out.unknown = out.unknown.or(known.is_none().then_some(p.at));
            match before {
                // The boxes may show the pair clear where it could not be measured.
                None if known.is_none() && !passes(p, p) => open(&mut out, p.at, p.at),
                None => {}
                Some(q) => {
                    let short = || self.travel(q, p).is_some_and(|travel| travel <= aim.tolerance);
                    if !(passes(q, p) || (clear.is_some() && known.is_some() && short())) {
                        open(&mut out, q.at, p.at);
                    }
                }
            }
            before = Some(p);
            last_clear = before.filter(|_| known == Some(false)).or(last_clear);
        }
        out
    }

    /// At how many positions it was looked at and could not be measured.
    fn missed(&self) -> usize {
        self.points.iter().filter(|p| matches!(p.seen, Some(Seen::Unchecked))).count().saturating_sub(self.late)
    }

    /// What the search came to for this pair.
    fn result(&self, course: &Course, aim: Aim) -> Between {
        let least = self.least();
        let mut floor = self.points.iter().map(|p| p.lo).fold(f64::INFINITY, f64::min);
        // Without a gap measured anywhere nothing is known, even of a sweep of one position.
        let (mut open, mut long) = (least.is_none(), false);
        for two in self.points.windows(2) {
            let [p, q] = two else { continue };
            floor = floor.min(self.floor(course, p, q));
            match self.stretch(course, aim, least.unwrap_or(0.0), p, q) {
                Stretch::Settled => {}
                // The halvings, the measurements or the time ran out before it was looked at.
                Stretch::Long | Stretch::Halve(Halve::Window) => long = true,
                Stretch::Open | Stretch::Halve(_) => open = true,
            }
        }
        let mut too_close: Vec<[f64; 2]> = Vec::new();
        let mut run: Option<[f64; 2]> = None;
        for (i, p) in self.points.iter().enumerate() {
            if p.close(aim.threshold) != Some(true) {
                too_close.extend(run.take());
                continue;
            }
            // Each end is the position beside the last one too close: the true end lies between.
            let beside = |k: Option<usize>| k.and_then(|k| self.points.get(k)).map_or(p.at, |p| p.at);
            let end = if self.ignored { p.at } else { beside(Some(i + 1)) };
            run = Some([run.map_or_else(|| beside(i.checked_sub(1)), |[start, _]| start), end]);
        }
        too_close.extend(run);
        let off = self.points.iter().map(Point::off).fold(0.0, f64::max);
        let exact = !self.points.iter().any(Point::on_triangles);
        let uncertain = if self.rate.is_none() {
            Some("how a body moves between the positions measured is not known")
        } else if self.missed() > 0 {
            Some(NOT_MEASURED)
        } else if open || self.late > 0 {
            Some("the measurements or the time ran out before every stretch was settled")
        } else if self.undecided(aim) && exact {
            Some(
                "for longer than the tolerance the two share a part that may be no thicker than how exactly they are known: they overlap or only touch",
            )
        } else if self.undecided(aim) {
            Some("measured on triangles, which leave open for longer than the tolerance whether the pair is too close")
        } else if long {
            Some("the pair may come free within a stretch given as too close: not every part of it was looked at")
        } else if off > aim.tolerance / 2.0 {
            // The other half is left to the travel between two positions.
            Some("measured on triangles that stand off the faces by more than half the tolerance")
        } else if least.is_some_and(|least| self.before_first(aim, least).is_some()) {
            Some("the measurements or the time ran out before the first position of the least gap was found: they may come as near before `at`")
        } else {
            None
        };
        // Faces may stand farther apart than the triangles they were measured on.
        let most = self.points.iter().filter(|p| p.distance().is_some()).map(|p| p.hi).min_by(f64::total_cmp);
        Between {
            least: least.and_then(|least| {
                let p = self.points.get(self.first_least(least)?)?;
                Some((least, p.at, if let Some(Seen::Gap(g)) = p.seen { g.near } else { None }))
            }),
            at_least: least.map(|least| if floor.is_nan() { 0.0 } else { floor.clamp(0.0, least) }),
            at_most: most.filter(|_| !exact),
            too_close,
            uncertain,
            exact,
            missed: self.missed() > 0,
            passage: self.passage(course, aim),
        }
    }
}

/// Measures pairs at positions, and counts what it took.
struct Search<'a> {
    s: &'a Session,
    sweep: &'a Sweep,
    course: Course,
    kept: Vec<(f64, Session)>,
    meshes: MeshSides,
    measurements: usize,
    /// A body was found elsewhere than the course has it.
    left: bool,
}

impl Search<'_> {
    /// The listed pairs, measured with the occurrence at `x`.
    fn at(&mut self, x: f64, pairs: &[(String, String)]) -> Result<HashMap<(String, String), Seen>> {
        stop_if_cancelled()?;
        let mut posed;
        let t = match self.kept.iter_mut().find(|(at, _)| *at == x) {
            Some((_, t)) => t,
            None => {
                posed = pose(self.s, &self.sweep.motion, x, &self.sweep.cache)?;
                &mut posed
            }
        };
        self.left |= self.course.check(t, x);
        let world = t.world_state()?;
        let is_mesh = |name: &str| world.body(name).is_some_and(|b| b.body.is_mesh());
        let (on_meshes, solid): (Vec<_>, Vec<_>) = pairs.iter().cloned().partition(|(a, b)| is_mesh(a) || is_mesh(b));
        let mut seen = if solid.is_empty() { HashMap::new() } else { measure_solids(t, &solid)? };
        if !on_meshes.is_empty() {
            self.meshes.room = Room::now();
        }
        for (a, b) in on_meshes {
            stop_if_cancelled()?;
            let at = match (world.body(&a), world.body(&b)) {
                (Some(x), Some(y)) if a <= b => self.meshes.measure_in_time(x, y),
                (Some(x), Some(y)) => self.meshes.measure_in_time(y, x),
                _ => Seen::Unchecked,
            };
            seen.insert(key(&a, &b), at);
        }
        self.measurements += pairs.len();
        // A cancel in the middle leaves pairs unmeasured: they are not an answer.
        stop_if_cancelled()?;
        Ok(seen)
    }

    /// Measures the tracks `which` at `x` and adds what was seen to them. A track whose boxes show
    /// it clear there, and farther apart than its least gap, is not measured.
    fn follow(&mut self, tracks: &mut [Track], which: &[usize], x: f64) -> Result<()> {
        let threshold = self.sweep.threshold;
        let forward = self.sweep.forward();
        let mut pairs: Vec<(usize, (String, String))> = Vec::new();
        for &i in which {
            let Some(track) = tracks.get_mut(i) else { continue };
            let apart = self.course.apart(&track.a, &track.b, x, x).unwrap_or(0.0);
            if apart < MAX_CLEARANCE && track.least().is_some_and(|least| apart > threshold.max(least) + 2.0 * SLACK) {
                track.add(Point::clear(x, apart), forward, threshold);
            } else {
                pairs.push((i, (track.a.clone(), track.b.clone())));
            }
        }
        if pairs.is_empty() {
            return Ok(());
        }
        let (which, pairs): (Vec<usize>, Vec<(String, String)>) = pairs.into_iter().unzip();
        let seen = self.at(x, &pairs)?;
        for (i, (a, b)) in which.into_iter().zip(&pairs) {
            if let Some(track) = tracks.get_mut(i) {
                track.add(Point::of(x, seen.get(&key(a, b)).copied().unwrap_or(Seen::Unchecked)), forward, threshold);
            }
        }
        Ok(())
    }

    /// [`Search::follow`] at a position given, for as long as a sweep with an end to its time has any left.
    /// Those not come to are not known there, so nothing passes for clear up to it.
    fn follow_in_time(&mut self, tracks: &mut [Track], which: &[usize], x: f64) -> Result<()> {
        let Some(until) = self.sweep.until else { return self.follow(tracks, which, x) };
        for some in which.chunks(PAIRS_AT_ONCE) {
            if web_time::Instant::now() < until {
                self.follow(tracks, some, x)?;
                continue;
            }
            for &i in some {
                if let Some(track) = tracks.get_mut(i) {
                    track.late += 1;
                    track.add(Point::of(x, Seen::Unchecked), self.sweep.forward(), self.sweep.threshold);
                }
            }
        }
        Ok(())
    }
}

/// The listed pairs of solids at `t`'s positions, as `inspect.clearance` measures them on their
/// exact faces, told from what they share whether they overlap.
pub(super) fn measure_solids(t: &mut Session, pairs: &[(String, String)]) -> Result<HashMap<(String, String), Seen>> {
    let reply = clearances(t, pairs)?;
    #[cfg(test)]
    let reply = super::pose_counts::measured(reply);
    let world = t.world_state()?;
    let mut seen: HashMap<(String, String), Seen> = seen_in(&reply).into_iter().map(|(pair, seen)| (pair, on_faces(seen))).collect();
    let number = |row: &Value, k: &str| row.get(k).and_then(Value::as_f64);
    // It takes a volume below 0.01 mm³ for a contact: `overlap_mm3` of a row in `near`.
    let shared = rows(&reply, "overlaps").map(|o| (o, number(o, "volume_mm3"), number(o, "area_mm2")));
    let small = rows(&reply, "near").filter_map(|n| Some((n, Some(number(n, "overlap_mm3")?), None)));
    for (row, volume, area) in shared.chain(small) {
        let pair = key(&text(row, "a"), &text(row, "b"));
        let bodies = world.body(&pair.0).zip(world.body(&pair.1));
        let at = bodies.zip(volume).map_or(Seen::Unchecked, |((a, b), volume)| {
            let error = gap_error(known(&a.body), known(&b.body));
            match told_by(&a.body, &b.body, volume, area, error) {
                SharedPart::Overlap => Seen::Overlap,
                SharedPart::Open => Seen::MaybeOverlap { off: error },
                SharedPart::Touch => {
                    let near = point(row.get("center").or_else(|| row.get("from"))).map(|p| [p, p]);
                    Seen::Gap(Gap { distance: 0.0, near, off: 0.0, exact: true })
                }
            }
        });
        seen.insert(pair, at);
    }
    // A cancel in the middle leaves pairs open: they are not an answer.
    stop_if_cancelled()?;
    Ok(seen)
}

/// What the part of the volume `volume` that `a` and `b` share says of them, their faces known to
/// `error` together (mm). Its surface, `area`, may show the overlap alone; else its pieces are made
/// and measured, and where they cannot be, it is open.
fn told_by(a: &Body, b: &Body, volume: f64, area: Option<f64>, error: f64) -> SharedPart {
    let whole = area.map(|area| SharedPiece { volume, area, width: f64::INFINITY });
    if shared_part(whole.as_slice(), error) == SharedPart::Overlap {
        return SharedPart::Overlap;
    }
    super::super::clearance::shared_pieces(a, b, volume, error).map_or(SharedPart::Open, |pieces| shared_part(&pieces, error))
}

/// What a pair of solids came to, where only its exact faces count: a distance that
/// `inspect.clearance` could take from the display triangles alone is none.
fn on_faces(seen: Seen) -> Seen {
    match seen {
        Seen::Gap(Gap { exact: false, .. }) => Seen::Unchecked,
        seen => seen,
    }
}

/// Every pair of `sweep`, followed to `tolerance` over the whole of it.
pub(super) fn tried(s: &Session, sweep: &Sweep, tolerance: f64) -> Result<Tried> {
    let aim = Aim { threshold: sweep.threshold, tolerance };
    let (course, kept) = Course::of(s, sweep)?;
    let mut search = Search { s, sweep, course, kept, meshes: MeshSides::new(aim), measurements: 0, left: false };
    if let Some(until) = sweep.until {
        let left = until.saturating_duration_since(web_time::Instant::now());
        search.meshes.named = search.meshes.named.map(|named| named.min(left));
    }
    let (from, to) = (search.course.from, sweep.positions.last().copied().unwrap_or(search.course.from));

    // The least gap may be of a pair farther apart than the clearance, so the pairs tested are
    // those whose boxes come within the clearance or within a gap that some pair is known to have.
    let mut reach = sweep.threshold;
    let declared = Declared::new(s);
    // The nearest pairs that gave no gap. They are followed, and told, wherever their exact boxes are.
    let mut unmeasured: Vec<(&str, &str)> = Vec::new();
    for (gap, a, b) in nearest(&declared, sweep, &search.course, [from, to])? {
        reach = reach.max(gap);
        let nearest_at = sweep.positions.iter().copied().min_by(|x, y| {
            let at = |x: f64| search.course.apart(a, b, x, x).unwrap_or(0.0);
            at(*x).total_cmp(&at(*y))
        });
        let Some(x) = nearest_at else { break };
        // Out of time: it is followed like the ones that gave no gap, and told where it is not known.
        if sweep.until.is_some_and(|until| web_time::Instant::now() >= until) {
            unmeasured.push((a, b));
            break;
        }
        let seen = search.at(x, &[(a.to_string(), b.to_string())])?;
        // The faces may be farther apart than the triangles measured: another pair may lie between.
        if let Some(near) = seen.values().next().map(|seen| Point::of(x, *seen)).filter(|p| p.distance().is_some()) {
            reach = reach.max(near.hi);
            break;
        }
        unmeasured.push((a, b));
    }
    // The bodies to box exactly are noted without keeping the pairs of the larger boxes: there can be
    // far more of them than the exact boxes leave.
    let mut wide: HashSet<&str> = HashSet::new();
    each_near(sweep, &search.course, [from, to], reach, |a, b, _| {
        wide.extend([a, b]);
        Ok(())
    })?;
    if let Some((_, first)) = search.kept.iter().find(|(x, _)| *x == from) {
        search.course.refine(first, wide)?;
    }
    let owned = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
    let (mut tested, mut intended): (Vec<(String, String)>, Vec<DeclaredPair>) = (unmeasured.iter().map(owned).collect(), Vec::new());
    // One occurrence declared intended against another is a pair of each two of their bodies, so those
    // are limited too, each list by itself. The few that gave no gap do not count.
    let most = most_pairs();
    // Only what the command that asks has is named.
    let (coarser, narrow) = match sweep.motion {
        Motion::Leg(_) => ("", "narrow `against`"),
        Motion::Slide { .. } | Motion::Joint { .. } => ("raise `step` or ", "narrow `against` or `bodies`"),
    };
    let counted = |tested: &[(String, String)]| tested.len() - unmeasured.len();
    each_near(sweep, &search.course, [from, to], reach, |a, b, known| {
        match declared.reason(a, b) {
            _ if !known || unmeasured.contains(&(a, b)) => {}
            Some(_) if intended.len() == most => {
                return Err(bad(sweep.cmd, format!("more than {most} pairs declared intended: {narrow}")));
            }
            Some(reason) => intended.push(DeclaredPair { a: a.to_string(), b: b.to_string(), reason: reason.to_string() }),
            None if counted(&tested) == most => {
                return Err(bad(sweep.cmd, format!("more than {most} pairs to test: {narrow}")));
            }
            None => tested.push(owned(&(a, b))),
        }
        Ok(())
    })?;
    if counted(&tested).saturating_mul(sweep.positions.len()) > MAX_MEASUREMENTS {
        return Err(bad(
            sweep.cmd,
            format!(
                "{} pairs at {} positions is more than {MAX_MEASUREMENTS} measurements: {coarser}{narrow}",
                counted(&tested),
                sweep.positions.len()
            ),
        ));
    }
    // Then the pairs of which the boxes say nothing, as many as there is room for. They are no reason
    // to refuse the sweep, which is not certain with them.
    let room = most.min(MAX_MEASUREMENTS.checked_div(sweep.positions.len()).unwrap_or(0));
    let mut left_out: Vec<&'static str> = Vec::new();
    each_near(sweep, &search.course, [from, to], reach, |a, b, known| {
        match declared.reason(a, b) {
            _ if known || unmeasured.contains(&(a, b)) => {}
            Some(reason) if intended.len() < most => {
                intended.push(DeclaredPair { a: a.to_string(), b: b.to_string(), reason: reason.to_string() });
            }
            None if counted(&tested) < room => tested.push(owned(&(a, b))),
            _ if left_out.is_empty() => left_out.push(TOO_MANY_UNKNOWN),
            _ => {}
        }
        Ok(())
    })?;
    let pairs_culled = (sweep.moving.len() * sweep.candidates.len()).saturating_sub(tested.len() + intended.len());

    let mut tracks: Vec<Track> = tested
        .into_iter()
        .map(|(a, b)| {
            let (ignored, rate) = (sweep.ignore.matches(&a, &b), search.course.rate(&a, &b));
            Track { a, b, ignored, first_only: matches!(sweep.motion, Motion::Leg(_)), rate, points: Vec::new(), windows: 0, late: 0 }
        })
        .collect();
    for &x in &sweep.positions {
        let threshold = sweep.threshold;
        let live: Vec<usize> =
            (0..tracks.len()).filter(|&i| tracks.get(i).is_some_and(|t| t.points.last().is_none_or(|p| !t.ends_at(p, threshold)))).collect();
        search.follow_in_time(&mut tracks, &live, x)?;
    }

    // Halve what is open, the most pressing first, all the pairs with the same middle on one pose.
    let deadline = sweep.until.unwrap_or_else(|| web_time::Instant::now() + Duration::from_secs_f64(SEARCH_S));
    (search.meshes.deadline, search.meshes.named) = (Some(deadline), None);
    'search: loop {
        stop_if_cancelled()?;
        let mut wanted: Vec<(Halve, f64, usize)> = Vec::new();
        for (i, track) in tracks.iter_mut().enumerate() {
            if track.rate.is_some() {
                track.rate = search.course.rate(&track.a, &track.b);
            }
            wanted.extend(track.halvings(&search.course, aim).into_iter().map(|(why, x)| (why, x, i)));
        }
        let Some(pressing) = wanted.iter().map(|(why, ..)| *why).min() else { break };
        wanted.retain(|(why, ..)| *why == pressing);
        wanted.sort_by(|(_, x, i), (_, y, j)| x.total_cmp(y).then(i.cmp(j)));
        for same in wanted.chunk_by(|(_, x, _), (_, y, _)| x == y) {
            if search.measurements + same.len() > most_measurements() || web_time::Instant::now() >= deadline {
                break 'search;
            }
            let Some(&(_, x, _)) = same.first() else { continue };
            let which: Vec<usize> = same.iter().map(|(.., i)| *i).collect();
            if pressing == Halve::Window {
                for &i in &which {
                    if let Some(track) = tracks.get_mut(i) {
                        track.windows += 1;
                    }
                }
            }
            search.follow(&mut tracks, &which, x)?;
        }
    }

    // Those the boxes left out are farther apart than `reach`: not than a gap that no pair has.
    let gaps = tracks.iter().flat_map(|t| &t.points).filter(|p| p.distance().is_some()).map(|p| p.hi);
    if pairs_culled > 0 && !unmeasured.is_empty() && gaps.fold(f64::INFINITY, f64::min) > reach {
        left_out.push(NEAREST_NOT_MEASURED);
    }
    let mut out = Gaps { pairs: Vec::new(), unchecked: Vec::new(), uncertain: None, left_out };
    out.uncertain = if may_leave_the_course(s, &sweep.motion) {
        Some("a closed loop of joints or a motion link may move the parts in another way between the positions measured")
    } else if search.left {
        Some("how a body moves between the positions measured is not known")
    } else {
        None
    };
    let mut states = Vec::new();
    for mut track in tracks {
        track.rate = track.rate.and(search.course.rate(&track.a, &track.b)).filter(|_| out.uncertain.is_none());
        let mut between = track.result(&search.course, aim);
        between.uncertain = out.uncertain.or(between.uncertain);
        if between.missed {
            let (missed, all) = (track.missed(), track.points.len());
            let reason = format!("could not be measured at {missed} of {all} positions");
            out.unchecked.push(UncheckedPair { a: track.a.clone(), b: track.b.clone(), reason });
        }
        out.pairs.push(between);
        states.push(state_of(track, sweep.threshold));
    }
    Ok(Tried { states, intended, pairs_culled, budget: search.measurements, measurements: search.measurements, gaps: Some(out) })
}

/// The pair as the positions measured show it, those between two steps among them: what the runs
/// in contact and the first contact are told from.
fn state_of(track: Track, threshold: f64) -> PairState {
    let mut st = PairState::new(track.a, track.b, track.ignored);
    for p in track.points {
        match p.seen {
            Some(seen) => {
                st.observe(p.at, seen, threshold);
            }
            None => st.observe_clear(p.at),
        }
    }
    st
}

/// Most measurements one call makes, those between the positions among them.
fn most_measurements() -> usize {
    #[cfg(test)]
    if let Some(most) = super::pose_counts::measurement_limit() {
        return most;
    }
    MAX_MEASUREMENTS
}

/// Most pairs of bodies one call follows.
fn most_pairs() -> usize {
    #[cfg(test)]
    if let Some(most) = super::pose_counts::size_limits().1 {
        return most;
    }
    MAX_PAIRS
}

/// Calls `f` with every pair whose boxes come within `reach` of each other between the positions
/// `over`, and whether it has a box of both there, until it fails. One without comes near anything.
fn each_near<'a>(
    sweep: &'a Sweep,
    course: &Course,
    over: [f64; 2],
    reach: f64,
    mut f: impl FnMut(&'a str, &'a str, bool) -> Result<()>,
) -> Result<()> {
    let [from, to] = over;
    let candidates: Vec<(&str, Option<Aabb3>)> = sweep.candidates.iter().map(|b| (b.as_str(), course.bounds_over(b, from, to))).collect();
    for a in &sweep.moving {
        stop_if_cancelled()?;
        let bounds = course.bounds_over(a, from, to);
        let near = |b: &str, other: Option<Aabb3>| apart(bounds, other) <= reach + 2.0 * SLACK && !sweep.excluded.matches(a, b);
        for (b, other) in candidates.iter().filter(|(b, other)| near(b, *other)) {
            f(a, b, bounds.is_some() && other.is_some())?;
        }
    }
    Ok(())
}

/// The pairs whose boxes come nearest over the sweep, the nearest first, with how far apart they
/// are at least. A pair declared intended is not among them: it is not tested. Nor is one without a
/// box of both, which may be anywhere: it is followed whatever these come to, and its gap would tell
/// nothing of how near the others are.
fn nearest<'a>(declared: &Declared<'_>, sweep: &'a Sweep, course: &Course, [from, to]: [f64; 2]) -> Result<Vec<(f64, &'a str, &'a str)>> {
    let candidates: Vec<(&str, Option<Aabb3>)> = sweep.candidates.iter().map(|b| (b.as_str(), course.bounds_over(b, from, to))).collect();
    let mut out: Vec<(f64, &str, &str)> = Vec::new();
    for a in &sweep.moving {
        stop_if_cancelled()?;
        let bounds = course.bounds_over(a, from, to);
        for (b, other) in &candidates {
            if bounds.is_none() || other.is_none() {
                continue;
            }
            let gap = apart(bounds, *other);
            let full = out.len() == NEAREST_TRIED;
            let left_out = || sweep.excluded.matches(a, b) || declared.reason(a, b).is_some();
            if (full && out.last().is_some_and(|(last, ..)| gap >= *last)) || left_out() {
                continue;
            }
            out.truncate(NEAREST_TRIED - 1);
            let at = out.partition_point(|(before, ..)| *before <= gap);
            out.insert(at, (gap, a, b));
        }
    }
    Ok(out)
}

/// How much memory (bytes) the triangles that pairs are measured on may take: as much as
/// `inspect.clearance` gives its own.
#[derive(Clone, Copy)]
struct Room {
    /// Those kept for the pairs to come, beside the pair being measured.
    kept: usize,
    /// Those of that pair.
    pair: usize,
}

impl Room {
    /// What there is now.
    fn now() -> Self {
        #[cfg(test)]
        if let Some((kept, pair)) = super::pose_counts::mesh_room() {
            return Room { kept, pair };
        }
        let free = solidcraft_kernel::available_memory_bytes();
        Room { kept: shape_cache_budget(free), pair: pair_shape_budget(free) }
    }
}

/// How long all the measurements on triangles at the positions the sweep names may take.
fn time_for_named() -> Duration {
    #[cfg(test)]
    if let Some(time) = super::pose_counts::mesh_time() {
        return time;
    }
    Duration::from_secs_f64(SEARCH_S)
}

/// The triangles of the bodies measured with a mesh body, kept for as long as a body stays where
/// it is and there is [`Room`]. What is let go is made again when a pair needs it.
struct MeshSides {
    aim: Aim,
    /// When the measurement at hand is to end, once it is known.
    deadline: Option<web_time::Instant>,
    /// The time left for the positions the sweep names. `None` once they are done: the search
    /// between them has its own `deadline`.
    named: Option<Duration>,
    /// By name.
    kept: HashMap<String, Kept>,
    /// The meshes of the parts that placed copies show, by the part and the chord asked for: a
    /// copy that moves shows the same one, moved.
    parts: HashMap<(usize, u64), (DisplayShare, Option<Reported>)>,
    room: Room,
    /// What `kept` and `parts` take together (bytes).
    bytes: usize,
}

/// A solid's triangles and how far they stand off its faces at most.
type Reported = (Mesh, f64);

/// What the triangles of a part take (bytes).
fn weight(made: Option<&Reported>) -> usize {
    made.map_or(0, |(mesh, _)| mesh.heap_bytes())
}

/// A body's triangles, kept.
struct Kept {
    /// The body they are of, which is not kept with them.
    of: WeakBodyIdentity,
    /// `None`: it cannot be measured on triangles, or they are too many for any pair.
    side: Option<Arc<Side>>,
    /// What they take in [`MeshSides::bytes`].
    bytes: usize,
}

/// One body's triangles in the world.
struct Side {
    set: TriangleSet,
    /// How far they stand off its faces at most.
    off: f64,
    parts: OnceLock<Vec<TrianglePart>>,
    /// The most room there was when they could not be worked out in it (bytes).
    too_little: AtomicUsize,
}

impl Side {
    fn new(set: TriangleSet, off: f64) -> Self {
        #[cfg(test)]
        super::pose_counts::record_triangles(set.len());
        Side { set, off, parts: OnceLock::new(), too_little: AtomicUsize::new(0) }
    }

    /// Its connected parts, worked out once. `None` where that takes more than `room` bytes, which
    /// is not tried again with no more of it.
    fn parts(&self, room: usize) -> Option<&[TrianglePart]> {
        if let Some(parts) = self.parts.get() {
            return Some(parts);
        }
        if room <= self.too_little.load(Ordering::Relaxed) {
            return None;
        }
        let Some(parts) = triangle_parts(triangles(&self.set), room) else {
            self.too_little.store(room, Ordering::Relaxed);
            return None;
        };
        Some(self.parts.get_or_init(|| parts))
    }

    /// What it takes (bytes).
    fn bytes(&self) -> usize {
        let parts = self.parts.get().map_or(0, |parts| parts.capacity().saturating_mul(std::mem::size_of::<TrianglePart>()));
        self.set.estimated_bytes().saturating_add(parts)
    }
}

impl MeshSides {
    fn new(aim: Aim) -> Self {
        let named = Some(time_for_named());
        MeshSides { aim, deadline: None, named, kept: HashMap::new(), parts: HashMap::new(), room: Room::now(), bytes: 0 }
    }

    /// [`Self::measure`], while there is time. At the positions the sweep names the pairs share
    /// [`SEARCH_S`]: one of them may take many seconds, and there can be thousands. Past it they are
    /// not measured. The solids measured on their faces in between take none of it.
    fn measure_in_time(&mut self, a: &ModelBody, b: &ModelBody) -> Seen {
        let Some(left) = self.named else { return self.measure(a, b) };
        if left.is_zero() {
            return Seen::Unchecked;
        }
        let began = web_time::Instant::now();
        self.deadline = Some(began + left);
        let seen = self.measure(a, b);
        self.named = Some(left.saturating_sub(began.elapsed()));
        seen
    }

    /// The gap of a pair with a mesh body, as [`Self::seen`] tells it. A pair whose triangles take
    /// more than there is room for, with their connected parts where those are asked for, is not
    /// measured. How many a mesh body has is known, so none are made for a pair it has too many for.
    fn measure(&mut self, a: &ModelBody, b: &ModelBody) -> Seen {
        let pair = [a.name.as_str(), b.name.as_str()];
        let own = |body: &Body| body.triangle_mesh().map_or(0, |(_, triangles)| TriangleSet::bytes_for(triangles.len()));
        if own(&a.body).saturating_add(own(&b.body)) > self.room.pair {
            return Seen::Unchecked;
        }
        let (Some(of_a), Some(of_b)) = (self.side(a, &pair), self.side(b, &pair)) else { return Seen::Unchecked };
        if of_a.bytes().saturating_add(of_b.bytes()) > self.room.pair {
            self.make_room(&[]);
            return Seen::Unchecked;
        }
        let seen = self.seen([a, b], [&of_a, &of_b]);
        // Their connected parts may have been worked out for it.
        pair.iter().for_each(|name| self.weigh(name));
        self.make_room(&pair);
        #[cfg(test)]
        super::pose_counts::record_mesh_bytes(self.bytes, of_a.bytes().saturating_add(of_b.bytes()));
        seen
    }

    /// The gap of two bodies on the triangles of both: a mesh body's own, and a solid's within a
    /// quarter of the tolerance of its faces, though never more than twenty times finer than the ones
    /// it is shown with. A pair that passes through the clearance is undecided while its gap is that
    /// near it, so the pass is short enough where the gap changes by at least half the travel.
    /// Triangles that touch and ones that cross both count as an overlap, which is a sure one where a
    /// point inside both bodies is found.
    fn seen(&self, [a, b]: [&ModelBody; 2], [of_a, of_b]: [&Side; 2]) -> Seen {
        let deadline = self.deadline;
        let ended = move || solidcraft_kernel::watch::cancelled() || deadline.is_some_and(|end| web_time::Instant::now() >= end);
        let Some(d) = closest_triangles(&of_a.set, &of_b.set, Effort::new(NEAREST_PAIRS_TRIED, ended)) else { return Seen::Unchecked };
        let off = gap_error(of_a.off, of_b.off);
        if d.distance <= SLACK {
            // Bodies `off` apart are too close all the same with a larger clearance.
            let sure = self.aim.threshold <= gap_error(off, SLACK) && share_room([a, b], [of_a, of_b], ended);
            return Seen::MeshOverlap { off, sure };
        }
        for (outer, bounds, inner) in [(a, of_a, of_b), (b, of_b, of_a)] {
            // The connected parts are worked out in what the pair leaves of its room.
            let room = self.room.pair.saturating_sub(of_a.bytes().saturating_add(of_b.bytes()));
            match holds(outer, bounds, inner, d.distance > off, room, ended) {
                Some(true) => return Seen::MeshOverlap { off, sure: d.distance > off },
                Some(false) => {}
                None => return Seen::Unchecked,
            }
        }
        Seen::Gap(Gap { distance: d.distance, near: Some([d.a, d.b]), off, exact: false })
    }

    /// The triangles of body `b`, one of the `pair` being measured.
    fn side(&mut self, b: &ModelBody, pair: &[&str]) -> Option<Arc<Side>> {
        if let Some(kept) = self.kept.get(&b.name)
            && kept.of.matches(&b.body)
        {
            return kept.side.clone();
        }
        self.let_go(&b.name);
        let most = self.room.pair;
        let side = if let Some((corners, triangles)) = b.body.triangle_mesh() {
            // A mesh body's own triangles, read where they are: `measure` has seen that they fit.
            TriangleSet::try_from_indexed(corners, triangles, &[], None).ok().map(|set| Side::new(set, 0.0))
        } else {
            let shown = b.display_tol();
            let chord = (self.aim.tolerance / 4.0).clamp(shown / 20.0, shown);
            let made = self.meshed(&b.body, chord).filter(|(mesh, _)| TriangleSet::bytes_for(mesh.triangle_count()) <= most);
            made.map(|(mesh, off)| Side::new(TriangleSet::new(&mesh), off))
        };
        let side = side.map(Arc::new);
        self.kept.insert(b.name.clone(), Kept { of: b.body.weak_identity(), side: side.clone(), bytes: 0 });
        self.weigh(&b.name);
        self.make_room(pair);
        side
    }

    /// Takes into account what the triangles kept of body `name` take now.
    fn weigh(&mut self, name: &str) {
        if let Some(kept) = self.kept.get_mut(name) {
            let bytes = kept.side.as_ref().map_or(0, |side| side.bytes());
            self.bytes = self.bytes.saturating_sub(kept.bytes).saturating_add(bytes);
            kept.bytes = bytes;
        }
    }

    fn let_go(&mut self, name: &str) {
        if let Some(old) = self.kept.remove(name) {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
    }

    /// Where more is kept beside the `pair` than there is room for, lets go of it down to half the
    /// room, so that not every body that comes has all the others looked through: the bodies first, the
    /// largest before the others, then the meshes of parts, which their copies are made from.
    fn make_room(&mut self, pair: &[&str]) {
        let own = pair.iter().filter_map(|name| self.kept.get(*name)).fold(0usize, |sum, kept| sum.saturating_add(kept.bytes));
        if self.bytes.saturating_sub(own) <= self.room.kept {
            return;
        }
        let most = own.saturating_add(self.room.kept / 2);
        let others = self.kept.iter().filter(|(name, kept)| kept.bytes > 0 && !pair.contains(&name.as_str()));
        let mut others: Vec<(usize, String)> = others.map(|(name, kept)| (kept.bytes, name.clone())).collect();
        others.sort_unstable_by(|a, b| b.cmp(a));
        for (_, name) in others {
            if self.bytes <= most {
                return;
            }
            self.let_go(&name);
        }
        let parts = self.parts.iter().map(|(at, (_, made))| (weight(made.as_ref()), *at));
        let mut parts: Vec<(usize, (usize, u64))> = parts.filter(|(bytes, _)| *bytes > 0).collect();
        parts.sort_unstable_by(|a, b| b.cmp(a));
        for (bytes, at) in parts {
            if self.bytes <= most {
                return;
            }
            self.parts.remove(&at);
            self.bytes = self.bytes.saturating_sub(bytes);
        }
    }

    /// A solid's triangles, asked to stand no more than `chord` off its faces: those of its part,
    /// moved, where it is a placed copy of one.
    fn meshed(&mut self, body: &Body, chord: f64) -> Option<Reported> {
        let Some((part, placed)) = body.display_share() else { return reported(body, chord) };
        let (_, made) = match self.parts.entry((part.id(), chord.to_bits())) {
            Entry::Occupied(kept) => kept.into_mut(),
            Entry::Vacant(free) => {
                let made = reported(part.original(), chord);
                self.bytes = self.bytes.saturating_add(weight(made.as_ref()));
                free.insert((part, made))
            }
        };
        let (mesh, off) = made.as_ref()?;
        match placed_mesh(mesh, &placed) {
            Some(mesh) => Some((mesh, *off)),
            None => reported(body, chord),
        }
    }
}

/// The triangles of the solid `body`, asked to stand no more than `chord` off its faces, and how
/// far they do by the report the mesher gives with them. `None` where it cannot be meshed whole or
/// the report does not say.
fn reported(body: &Body, chord: f64) -> Option<Reported> {
    let faces = FaceModes { planar: PlanarFaces::Compact, curved: CurvedFaces::Chord };
    let (mesh, report) = body.export_mesh_with(&MeshSpec::chord(chord), faces).ok()?;
    Some((mesh, stands_off(&report, chord)?))
}

/// How far triangles asked to stand no more than `chord` off the faces do at most, by the
/// mesher's `report` on them. `None` where that is not known: a face is missing or was filled in
/// off its surface, a triangle has a place that could not be measured, or a face or an edge was
/// left past the tolerance. How far its triangles or chords are off is measured in a few places
/// only, and they may be farther off between those.
pub(super) fn stands_off(report: &PlanStats, chord: f64) -> Option<f64> {
    let whole = report.unmeshed.is_empty() && report.lenient.is_empty() && report.unsampled_edges.is_empty();
    let faces = report.over_tolerance.iter().map(|f| (f.sag, f.within && f.unmeasured == 0));
    let edges = report.edges_capped.iter().map(|e| (e.sag, e.within));
    let mut off = chord;
    for (sag, told) in faces.chain(edges) {
        if !told || !sag.is_finite() {
            return None;
        }
        off = off.max(sag);
    }
    whole.then_some(off)
}

/// What one piece of work on triangles may take, counted in pairs of them. A point held against a
/// triangle of a mesh takes about as long as a pair.
pub(super) struct Effort<E> {
    left: usize,
    /// What is left before the next look at whether it has `ended`.
    before_look: usize,
    ended: E,
}

impl<E: FnMut() -> bool> Effort<E> {
    /// `most` pairs at most, and none once `ended` says so.
    pub(super) fn new(most: usize, ended: E) -> Self {
        Effort { left: most, before_look: PAIRS_BETWEEN_LOOKS, ended }
    }

    /// Takes as much as `pairs` do. False: the work ends here.
    fn take(&mut self, pairs: usize) -> bool {
        let Some(left) = self.left.checked_sub(pairs) else { return false };
        if self.before_look == 0 {
            if (self.ended)() {
                return false;
            }
            self.before_look = PAIRS_BETWEEN_LOOKS;
        }
        self.left = left;
        self.before_look = self.before_look.saturating_sub(pairs);
        true
    }
}

/// The nearest points of the triangles of `a` and `b`. `None` too where `effort` ends before they
/// are known for certain.
pub(super) fn closest_triangles(a: &TriangleSet, b: &TriangleSet, mut effort: Effort<impl FnMut() -> bool>) -> Option<MeshClosest> {
    match a.closest_until(b, f64::INFINITY, || !effort.take(1)) {
        ControlFlow::Continue(closest) => closest,
        ControlFlow::Break(()) => None,
    }
}

/// Whether the body `outer`, whose triangles `bounds` are clear of `inner`'s, holds any of them;
/// `far`: by more than the two sets stand off the faces. `None`: it cannot be told, or not in
/// `room` bytes or before `ended` says so.
fn holds(outer: &ModelBody, bounds: &Side, inner: &Side, far: bool, room: usize, ended: impl FnMut() -> bool) -> Option<bool> {
    let out = bounds.set.bounds();
    if !out.meets(&inner.set.bounds()) {
        return Some(false);
    }
    // A point is held against every triangle of a mesh. Against the faces of a solid it takes
    // longer than one: there is a look at the time after each.
    let each = if outer.body.is_mesh() { bounds.set.len() } else { PAIRS_BETWEEN_LOOKS };
    let effort = Effort::new(NEAREST_PAIRS_TRIED, ended);
    holds_part(outer, inner.parts(room)?.iter().filter(|part| part.within(&out)), far, each, effort)
}

/// Whether the body `outer` holds one of `parts`, connected parts that its own triangles are clear
/// of. Each is inside it or outside as a whole, so one corner tells it; another part may lie
/// elsewhere. A corner within the body's tolerance of its faces is on neither side, and the next
/// one is asked. One outside tells only a part that is `far` from the triangles: nearer to them it
/// may lie between a face and its triangles, with the rest of the part inside, so the others are
/// asked too. `None`: it cannot be told, since all the corners asked are that near the faces, an
/// open body has no inside, or `effort` ends first, of which each corner takes `each`.
pub(super) fn holds_part<'a>(
    outer: &ModelBody,
    parts: impl Iterator<Item = &'a TrianglePart>,
    far: bool,
    each: usize,
    mut effort: Effort<impl FnMut() -> bool>,
) -> Option<bool> {
    let mut told = true;
    for part in parts {
        // Worked out once for a body.
        if !outer.is_closed() {
            return None;
        }
        let mut outside = false;
        for corner in part.corners {
            if !effort.take(each) {
                return None;
            }
            match outer.body.classify_point(corner) {
                Ok(PointClass::Inside) => return Some(true),
                Ok(PointClass::Outside) => outside = true,
                Ok(PointClass::OnBoundary) | Err(_) => {}
            }
            if outside && far {
                break;
            }
        }
        told &= outside;
    }
    told.then_some(false)
}

/// A pair measured on the triangles of both, as a sweep followed to `tolerance` measures it whose
/// search is to end at `deadline`.
#[cfg(test)]
pub(super) fn seen_on_triangles(a: &ModelBody, b: &ModelBody, tolerance: f64, deadline: Option<web_time::Instant>) -> Seen {
    let mut meshes = MeshSides::new(Aim { threshold: 0.0, tolerance });
    meshes.deadline = deadline;
    meshes.measure(a, b)
}

/// Whether two bodies whose triangles meet overlap, however far the triangles stand off the faces:
/// a point inside both is found, just behind the faces of both where the triangles cross. False
/// also where none is found, as for bodies that only touch, for one that is open and so has no
/// inside, and where the pairs of triangles looked at before `ended` says so showed none.
fn share_room(bodies: [&ModelBody; 2], [a, b]: [&Side; 2], mut ended: impl FnMut() -> bool) -> bool {
    if ended() || !bodies.iter().all(|b| b.is_closed()) {
        return false;
    }
    let known = bodies.map(|b| known(&b.body));
    longest_crossings(&a.set, &b.set, ended).iter().any(|crossing| {
        let p = crossing.behind_faces([a.off, b.off], known);
        !solidcraft_kernel::watch::cancelled() && bodies.iter().all(|b| matches!(b.body.classify_point(p), Ok(PointClass::Inside)))
    })
}

/// The [`CROSSINGS_TRIED`] longest crossings of the triangles of `a` and `b`, the longest first,
/// among the first [`TRIANGLE_PAIRS_TRIED`] pairs that may meet; fewer pairs where `ended` says so.
pub(super) fn longest_crossings(a: &TriangleSet, b: &TriangleSet, ended: impl FnMut() -> bool) -> Vec<TriangleCrossing> {
    let mut longest: Vec<TriangleCrossing> = Vec::with_capacity(CROSSINGS_TRIED);
    let mut effort = Effort::new(TRIANGLE_PAIRS_TRIED, ended);
    // Broken off or not, the ones found are what there is to look at.
    let _whole = a.may_meet(b, |x, y| {
        if !effort.take(1) {
            return ControlFlow::Break(());
        }
        if let Some(crossing) = triangle_crossing(x, y) {
            let at = longest.partition_point(|c| c.length >= crossing.length);
            if at < CROSSINGS_TRIED {
                longest.truncate(CROSSINGS_TRIED - 1);
                longest.insert(at, crossing);
            }
        }
        ControlFlow::Continue(())
    });
    longest
}
