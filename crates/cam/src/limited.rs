//! Engagement-limited offset pocketing.
//!
//! Still an offset path: the same rings, cut outside in, with the wall on the same side of
//! every one of them. What is chosen for the limit instead of for a fixed stepover is the
//! distance between the rings, what happens at a corner, where each ring is entered, where it
//! is linked to the next, and how fast every move runs. The step is derived from **half** the
//! limit, not the whole of it: the judge reads the peak along each move, and that peak is the
//! static arc at the start of a piece — twice the steady-state arc a continuous pass carries —
//! so half the limit is the half-angle that peak allows (see [`step_for`]). A 90° limit with a
//! 6 mm tool is therefore a 0.879 mm stepover at a straight wall, not the 3 mm its full limit
//! would suggest. The judge is [`crate::engagement`]:
//! the generated path is measured and a path whose cutting moves exceed the limit outside its
//! recorded entry and link moves is refused rather than returned, at the acceptance's own 0.1 mm
//! sampling ([`ACCEPTANCE_STEP`]), never a coarser one. With the corrected judge the measured
//! peak is about two thirds of the limit, and a tight limit holds as long as the layout can be
//! made denser: the L of the corpus reads 40.9° at a 60° limit, 47.2° at 70° and 59.1° at 90°,
//! and its reflex corner is not a floor - the rings round it read 40.9°/39.9°/39.0° at 60° and
//! 59.1°/56.7°/55.0° at 90°, following the step like every other wall. What still refuses is
//! geometry the offsets cannot work in: a channel narrower than the tool, and a pocket needing more
//! passes than `params.max_rings` (400 by default, so the L refuses a 5° limit). The corner
//! treatment's own refusal is not reached by the corpus either: no apex tried, down to a 5° spike,
//! measures over the limit at a sharp corner.
//!
//! This is **not** adaptive clearing and never says so. The path never leaves the offsets and
//! there is no stock state: what an offset path cannot hold is reported, not stepped around.
//!
//! [`crate::verify`] checks the heights, the rapids and the arcs of the path, not gouging: an
//! offset ring keeps the wall allowance by construction, and the acceptance tests check every
//! cutting point against it exactly.
//!
//! # What an offset path cannot hold
//!
//! The first ring of every depth level is cut into material nothing has cleared, and there the
//! leading half of the cutter is buried: a straight wall gives π however small the limit is, and
//! the plunge that starts a level measures a full turn — the worst move in every path. No
//! spacing, corner or feed changes that; only moving off the offsets (loops along the wall, the
//! next phase) does. That ring, every loop of it, is therefore the *entry* of its level and its
//! moves are recorded in [`LimitedReport::entry_moves`], which is exactly the exemption the
//! plan's acceptance allows. Every ring after it is held to the limit, and a link never cuts: it
//! retracts and rapids, in air. A plunge
//! is taken only where its own measurement, beside the loops already cut at that depth, is
//! under the limit; an inner ring entered into material nothing has cleared goes down the ring
//! instead — at the caller's `ramp_angle`, or at a shallow default when none was asked for.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Region2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::engagement::{EngagementParams, EngagementReport, MAX_SAMPLES, MoveKind, engagement, radial_depth};
use crate::offset::Shape;
use crate::ops::{Builder, Cut, MAX_RINGS, corner_spur, link_is_clear, ring_layout, start_near};
use crate::path::{Move, Toolpath};
use crate::piece::{Piece, turn};
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Most times a denser layout is tried before the limit is given up on.
const MAX_ATTEMPTS: usize = 4;
/// Most bisection steps when sizing a corner treatment.
const MAX_BISECT: usize = 14;
/// Shallowest descent used where a plunge would engage over the limit and no ramp was asked for
/// (radians): a full-width plunge into uncleared material is never taken silently.
const RAMP_WHEN_PLUNGING_IS_NOT_ALLOWED: f64 = 2.0 * PI / 180.0;
/// The only room a limit comparison gets, in **radians** (0.57°): the analysis is sampled, so a
/// measurement that lands a hair over the limit is the sampling, not the cut. This is a fixed
/// number and not [`LimitedParams::tolerance`], which is a chord error in millimetres and has no
/// business in an angle.
pub(crate) const ANGLE_SLACK: f64 = 0.01;
/// Largest chord tolerance accepted (mm). A chord error above this is not a tolerance, it is a
/// different shape; it is not a knob on the limit.
const MAX_CHORD_TOLERANCE: f64 = 1.0;
/// The sampling the acceptance measures the emitted path at (mm). This is a promise to the
/// caller, not a tuning knob: the path handed out is judged no more coarsely than this.
pub(crate) const ACCEPTANCE_STEP: f64 = 0.1;
/// Shortest step between rings that still counts as progress (mm).
const MIN_STEP: f64 = 1e-4;
/// A junction turning less than this is smooth, not a corner (radians).
const SMOOTH: f64 = 1e-6;
/// Largest coordinate or height (mm).
const MAX_COORD: f64 = 1.0e6;

/// How the distance between the rings is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    /// The plain pocket's fixed stepover (mm, above 0 and at most the tool diameter).
    Fixed { stepover: f64 },
    /// From the engaged-arc limit and each ring's own curvature.
    Limited,
}

/// What a corner of a ring is replaced with when it over-engages.
///
/// A treatment is only ever applied where the ring's own measurement over-engages at that
/// corner, and only with a radius whose ring then measures under the limit. A corner the
/// offsets already hold is left exactly as they made it, and a ring where no radius helps is
/// left alone, so the caller refuses the pocket rather than round it into an uncut corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    /// Nothing: the offset's own sharp vertex, the honest choice to compare against. Measured,
    /// a sharp corner does not engage more than the straight wall it sits between: a 60° apex at
    /// a 90° limit reads 45° there, half the limit, like every other move.
    Sharp,
    /// A circular loop of the admissible radius, entered and left tangentially. Where the circle
    /// would cut the wall allowance or leave the pocket, a rounded turn stands in for it. Both are
    /// sized from the measurement and the path each emits is judged at the acceptance sampling.
    /// With the corrected judge no corner of the corpus measures over the limit, so `Loop` and
    /// `Turn` return the plain offsets there: a 60° apex at a 90° limit reads 45° and the
    /// identical path is emitted for all three policies.
    Loop,
    /// An arc of the admissible radius in place of the vertex. Only two straight pieces can be
    /// joined this way: an arc junction keeps the shape the offset gave it.
    Turn,
}

/// What an engagement-limited pocket is cut with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitedParams {
    /// The engaged arc above which a cutting move is over it (radians, above 0 and at most 2π).
    /// The spacing is derived from half of it (see the module docs): 90° with a 6 mm tool is a
    /// 0.879 mm stepover at a straight wall.
    pub max_arc: f64,
    /// How far apart the rings are.
    pub spacing: Spacing,
    /// What a corner that over-engages is replaced with.
    pub corner: Corner,
    /// Steepest descent into a depth pass, along the ring (radians, 0 to π/2). Zero plunges
    /// where the plunge measures under the limit; where it does not, the ring is ramped at a
    /// shallow default instead of being plunged into uncleared material.
    pub ramp_angle: f64,
    /// Material left on the walls (mm, 0 or more).
    pub stock_to_leave: f64,
    /// Chord error allowed on curved boundaries (mm, above 0 and at most 1 mm). It never widens
    /// the engaged-arc limit: a limit comparison gets [`ANGLE_SLACK`] of room in radians, not
    /// this.
    pub tolerance: f64,
    /// Climb milling: the wall on the right of the tool's travel.
    pub climb: bool,
    /// Most feed any move may run at (mm/min, above 0 and at most 1e6).
    pub max_feed: f64,
    /// Most rings the layout may have (1 to [`MAX_RINGS`]).
    pub max_rings: usize,
}

impl LimitedParams {
    fn validate(&self) -> Result<()> {
        if !(self.max_arc > 0.0) || self.max_arc > TAU || !self.max_arc.is_finite() {
            return invalid("the engaged-arc limit must be above 0 and at most 2π");
        }
        if let Spacing::Fixed { stepover } = self.spacing
            && (!(stepover > 0.0) || !stepover.is_finite())
        {
            return invalid("the stepover must be above 0");
        }
        if !(self.ramp_angle >= 0.0) || self.ramp_angle > std::f64::consts::FRAC_PI_2 || !self.ramp_angle.is_finite() {
            return invalid("the ramp angle must be between 0 and 90 degrees");
        }
        if !(self.stock_to_leave >= 0.0) || !self.stock_to_leave.is_finite() || self.stock_to_leave > MAX_COORD {
            return invalid("the stock to leave must be 0 or more");
        }
        if !(self.tolerance > 0.0) || !self.tolerance.is_finite() || self.tolerance > MAX_CHORD_TOLERANCE {
            return invalid(format!("the tolerance must be above 0 and at most {MAX_CHORD_TOLERANCE} mm"));
        }
        if !(self.max_feed > 0.0) || self.max_feed > 1.0e6 || !self.max_feed.is_finite() {
            return invalid("the maximum feed must be above 0 and at most 1e6 mm/min");
        }
        if self.max_rings == 0 || self.max_rings > MAX_RINGS {
            return invalid(format!("the ring budget must be from 1 to {MAX_RINGS}"));
        }
        Ok(())
    }
}

/// A path and its report.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LimitedPath {
    pub path: Toolpath,
    pub report: LimitedReport,
}

/// Which moves the limit may be exceeded at, and what it measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LimitedReport {
    /// Ramps, helixes and plunges anywhere, and every loop of the ring each depth level is
    /// entered on.
    pub entry_moves: Vec<usize>,
    /// Cuts and rapids between rings.
    pub link_moves: Vec<usize>,
    /// The largest engaged arc over the cutting moves the limit applies to (radians), measured at
    /// [`ACCEPTANCE_STEP`] millimetres - the sampling the acceptance uses.
    pub max_arc: f64,
    /// Cutting moves the limit applies to that are over it. Empty at hand-off: a path with a
    /// move over the limit is refused with an error instead of being returned.
    pub over: Vec<usize>,
}

/// The distance between two offset rings for an engaged-arc limit, with the wall locally an
/// arc of radius `radius` whose centre is on the material side when `material_side` is true.
///
/// # The formula
///
/// The material edge the cutter meets is the previous ring's swept edge: that ring moved `R`
/// toward the material. With a straight wall the edge is at `b = R − s` from the tool centre
/// and the rim inside it is a lens of half-angle `acos(b/R)`.
///
/// The step is derived from the *static* arc — the whole lens `2 acos(b/R)` at the start of a
/// piece, before the move's own trail has swept any of it — and the judge measures something
/// between that and the steady state `acos(b/R)`: on the L of the corpus the ring at a 90° limit
/// (step 0.879 mm) reads 59.1° where the static lens is 90° and the steady state 45°, and the
/// ring at a 60° limit (step 0.402 mm) reads 40.9° where the static lens is 60°. The measured
/// peak is therefore about two thirds of the limit, and the step is **conservative**. A ring round
/// a 7 mm island engages **more** than a straight wall at the same step: measured like for like on
/// emitted paths, the island's ring at step 0.55 mm reads 39.7° where a plain pocket's straight
/// wall at the same stepover reads 35.25° (`a_ring_round_an_island_reads_more_than_a_straight_wall_at_the_same_step`).
/// That is why [`ring_step`] reduces the step beside an island, and why the islands' entry still
/// ends up below the L's: 39.7° at step 0.55 against the L's 59.1° at step 0.879. (The static lens
/// at step 0.55 would be 70.5°, which no measured move reaches — the judge reads between the
/// static arc and the steady state.) So the step is derived from **half** the limit, `L/2`, the
/// lens half-angle the static arc allows.
///
/// With `L = limit/2`, a straight wall gives `s = R(1 − cos L)`. Curved, the edge is an arc of
/// radius `rho` and the same half-angle solves to `b = R cos L ∓ k` with
/// `k = rho − sqrt(rho² − R² sin²L)`, so
///
/// - `s = R(1 − cos L) + k` beside a wall curving away from the tool, and
/// - `s = R(1 − cos L) − k` beside one wrapping round the tool (an island is this case),
///
/// both going to `R(1 − cos L)` as `rho` grows. `k` is how much further the curved edge is from
/// the tool than a straight one at the same half-angle, so the two walls meeting at that
/// curvature admit more or less spacing by exactly that much. A bay admits no step at all once
/// `k` reaches `R(1 − cos L)`, which is the honest answer: the cutter cannot leave that corner
/// without cutting more than the limit.
///
/// The relation only means anything up to π: above π the straight-wall constraint is inactive —
/// the lens cannot exceed a full turn however far apart the passes are — so the limit is clamped
/// there, and the step the measurement shows to be under the limit is the step to take. This is
/// an estimate: [`limited_pocket`] has the measurement judge it ring by ring.
pub(crate) fn step_for(radius: Option<f64>, material_side: bool, limit: f64, r: f64) -> f64 {
    let half = limit.min(PI) * 0.5;
    let straight = r * (1.0 - half.det_cos());
    let Some(rho) = radius.filter(|rho| *rho > 1e-9 && rho.is_finite()) else { return straight };
    let k = rho - (rho * rho - (r * half.det_sin()).det_powi(2)).max(0.0).sqrt();
    let step = if material_side { straight + k } else { straight - k };
    step.clamp(0.0, 2.0 * r)
}

/// The shortest admissible step of a ring: its straight stretches give `R(1 − cos limit)`, its
/// arcs less or more depending on which side their centre is, and the strictest one wins.
///
/// `distance` is how far this ring is from the wall, so an arc of `radius` on the ring is an arc
/// of `radius ± distance` on the wall — which is the radius [`step_for`] is derived for.
/// `None` when the ring's own curvature admits no step at all, which is what a roll as tight as
/// the tool can roll says: that is the pivot round a concave corner, and it is the entry ring,
/// where the limit does not apply. The layout then falls back to the straight step and lets the
/// measurement decide.
fn ring_step(ring: &[Piece], limit: f64, r: f64, distance: f64) -> Option<f64> {
    let steps = ring.iter().map(|piece| match *piece {
        Piece::Arc { r: radius, sweep, .. } => {
            // A loop keeps the region on its left: an arc turning left has its centre there.
            let material_side = sweep > 0.0;
            let wall = if material_side { radius + distance } else { (radius - distance).max(0.0) };
            step_for(Some(wall), material_side, limit, r)
        }
        Piece::Line { .. } => step_for(None, false, limit, r),
    });
    let step = steps.fold(f64::INFINITY, f64::min);
    (step > MIN_STEP).then_some(step)
}

/// The rings of the pocket, outermost first: one entry per offset distance, each a closed loop
/// or several where the offset splits. `steps[k]` is the step from ring `k` to ring `k + 1`: a
/// step the measurement found too coarse is halved there and kept, so the layout is made denser
/// only where it has to be. Step `k` is computed from ring `k`'s own curvature the first time it
/// is needed.
fn layout(shape: &Shape, wall: f64, params: &LimitedParams, r: f64, steps: &mut Vec<f64>) -> Result<Vec<Vec<Vec<Piece>>>> {
    match params.spacing {
        Spacing::Fixed { stepover } => {
            // The plain pocket's own layout, minus the depth pass: `pocket` cuts it inside out,
            // this cuts the same rings outside in.
            let rings = ring_layout(shape, wall, stepover, r)?;
            if rings.len() > params.max_rings {
                return Err(CamError::TooLarge(format!("the pocket needs more than {} rings", params.max_rings)));
            }
            Ok(rings)
        }
        Spacing::Limited => {
            let mut rings: Vec<Vec<Vec<Piece>>> = Vec::new();
            let mut d = wall;
            loop {
                let ring = shape.offset(d)?;
                if ring.is_empty() {
                    break;
                }
                // The strictest stretch of the ring sets the step to the next one; a ring whose
                // own curvature admits none falls back to the straight-wall step.
                let strictest = ring.iter().filter_map(|lp| ring_step(lp, params.max_arc, r, d)).fold(f64::INFINITY, f64::min);
                let computed = if strictest.is_finite() { strictest } else { step_for(None, false, params.max_arc, r) };
                let k = rings.len();
                let step = match steps.get(k) {
                    // A step the measurement already found too coarse, kept from the last layout.
                    Some(kept) => *kept,
                    None => {
                        // Rings a radius apart or more would leave the corner between two of
                        // them uncut: an offset ring clears a radius either side of itself.
                        let fresh = computed.min(r);
                        steps.push(fresh);
                        fresh
                    }
                };
                rings.push(ring);
                if rings.len() >= params.max_rings {
                    return Err(CamError::TooLarge(format!("the pocket needs more than {} rings; use a larger limit", params.max_rings)));
                }
                if !(step > MIN_STEP) {
                    break;
                }
                d += step;
            }
            if rings.is_empty() {
                return invalid("the tool does not fit the pocket");
            }
            Ok(rings)
        }
    }
}

/// One move along `piece` at `z`, kept below a full turn so the arc is a real move.
fn push_piece(moves: &mut Vec<Move>, piece: &Piece, z: f64, feed: f64) {
    match *piece {
        Piece::Line { b, .. } => moves.push(Move::Feed { to: b.extend(z), feed }),
        Piece::Arc { c, sweep, .. } => {
            let parts = if sweep.abs() > std::f64::consts::PI { 2 } else { 1 };
            for k in 1..=parts {
                let t = k as f64 / parts as f64;
                moves.push(Move::Arc { to: piece.point_at(t).extend(z), center: c, ccw: sweep > 0.0, feed });
            }
        }
    }
}

/// Cuts a loop in the synthetic path the corner treatment is measured on.
fn push_loop(path: &mut Toolpath, lp: &[Piece], z: f64) {
    let Some(first) = lp.first() else { return };
    path.moves.push(Move::Rapid { to: first.start().extend(z + 5.0) });
    path.moves.push(Move::Feed { to: first.start().extend(z), feed: 200.0 });
    for piece in lp {
        push_piece(&mut path.moves, piece, z, 600.0);
    }
}

/// Distance between the samples the gate's analysis takes (mm).
fn sample_step(r: f64) -> f64 {
    (r * 0.1).clamp(0.02, 0.5)
}

/// Distance between the samples the emitted path is judged at before it is handed out (mm):
/// never coarser than the acceptance's [`ACCEPTANCE_STEP`], and three times finer than the gate's
/// for a tool up to 3 mm in radius. A peak can turn tens of degrees between the gate's samples at
/// a pivot, so the gate alone does not bound what the path really engages; a coarser tool gets
/// the acceptance's step rather than a proportionally coarser one.
pub(crate) fn judge_step(r: f64) -> f64 {
    (sample_step(r) / 3.0).min(ACCEPTANCE_STEP)
}

fn analysis(params: &LimitedParams, r: f64) -> EngagementParams {
    EngagementParams { limit: params.max_arc, step: sample_step(r), max_samples: MAX_SAMPLES, rpm: None }
}

/// What a ring measures: its largest arc, and the pieces of it that over-engage.
struct RingMeasure {
    max: f64,
    over: Vec<usize>,
}

/// Whether `b` and `a` are close enough that one can sweep the other's rim: a swept piece only
/// removes rim points within a tool radius of itself, so a piece further than a diameter from
/// the tool's path cannot change what the tool engages.
fn near(a: &(Vec2, Vec2), b: &(Vec2, Vec2), r: f64) -> bool {
    a.0.x <= b.1.x + 2.0 * r && b.0.x <= a.1.x + 2.0 * r && a.0.y <= b.1.y + 2.0 * r && b.0.y <= a.1.y + 2.0 * r
}

/// A box `(lo, hi)` around a loop.
fn box_of(lp: &[Piece]) -> (Vec2, Vec2) {
    lp.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
        let (a, b) = p.bounds();
        (Vec2::new(lo.x.min(a.x), lo.y.min(a.y)), Vec2::new(hi.x.max(b.x), hi.y.max(b.y)))
    })
}

/// The largest engaged arc of `ring` cut at one depth, and which of its pieces over-engage.
///
/// The ring is cut **once**, entered along a short straight lead-in collinear with its first
/// piece: the lead-in is the trail the opening move has on a continuous pass, so the opening
/// move is measured at the engagement it really carries rather than at the full lens a plunge
/// into the ring's start would read. (A second lap of the same ring would measure nothing: the
/// tool's own first lap sweeps every rim point of it.) The loops already cut at this depth are
/// in the path before it — every loop within a diameter of the ring, which is every loop that
/// can sweep its rim. The analysis samples every move every [`sample_step`] millimetres and
/// reports the peak anywhere on it, so a candidate is accepted or rejected on the whole ring,
/// not an end point, and the arc along a step is not assumed monotone.
fn measure_ring(
    context: &[Vec<Vec<Piece>>],
    ring: &[Piece],
    regions: &[Region2],
    tool: &Tool,
    params: &LimitedParams,
    step: f64,
) -> Result<RingMeasure> {
    let z = 0.0;
    let mut path = Toolpath { moves: Vec::new() };
    let ring_box = box_of(ring);
    for group in context {
        for lp in group {
            if !lp.is_empty() && near(&box_of(lp), &ring_box, tool.radius()) {
                push_loop(&mut path, lp, z);
            }
        }
    }
    let Some(first) = ring.first() else { return Ok(RingMeasure { max: 0.0, over: Vec::new() }) };
    let start = first.start();
    let back = start - first.tangent_at(0.0) * tool.radius();
    path.moves.push(Move::Rapid { to: back.extend(z + 5.0) });
    path.moves.push(Move::Feed { to: back.extend(z), feed: 200.0 });
    path.moves.push(Move::Feed { to: start.extend(z), feed: 600.0 });
    let mut starts: Vec<usize> = Vec::with_capacity(ring.len() + 1);
    for piece in ring {
        starts.push(path.moves.len());
        push_piece(&mut path.moves, piece, z, 600.0);
    }
    starts.push(path.moves.len());
    let report = engagement(regions, tool, &path, &EngagementParams { limit: params.max_arc, step, max_samples: MAX_SAMPLES, rpm: None })?;
    let limit = params.max_arc + ANGLE_SLACK;
    let mut out = RingMeasure { max: 0.0, over: Vec::new() };
    for m in &report.moves {
        let Some(k) = starts.windows(2).position(|w| w[0] <= m.index && m.index < w[1]) else { continue };
        out.max = out.max.max(m.max_arc);
        if m.max_arc > limit && !out.over.contains(&k) {
            out.over.push(k);
        }
    }
    Ok(out)
}

/// The arc a plunge at `at`, down to depth `z`, engages, given the loops already cut at that
/// depth (`context`) in the path before it: beside cleared ground it reads the small arc it
/// really takes instead of a full turn.
///
/// The path ends with the **descent itself** — the Feed from the clearance height to `z` at that
/// point — and nothing else is cut at that point, so what the analysis measures is the plunge.
/// A second plunge at the same point would sweep the very rim the question is about.
pub(crate) fn plunge_arc(context: &[Vec<Vec<Piece>>], at: Vec2, z: f64, regions: &[Region2], tool: &Tool, params: &LimitedParams) -> Result<f64> {
    let r = tool.radius();
    let mut path = Toolpath { moves: Vec::new() };
    for group in context {
        for lp in group {
            if !lp.is_empty() && near(&box_of(lp), &(at, at), r) {
                push_loop(&mut path, lp, z);
            }
        }
    }
    path.moves.push(Move::Rapid { to: at.extend(z + 5.0) });
    path.moves.push(Move::Feed { to: at.extend(z), feed: 200.0 });
    let report = engagement(regions, tool, &path, &analysis(params, r))?;
    Ok(report.moves.last().map_or(0.0, |m| m.max_arc))
}

/// The angle a ring entry descends at: `None` where the plunge measures under the limit, so the
/// tool may go straight down; `Some(angle)` where it does not, at the caller's ramp angle or the
/// shallow default when none was asked for. A plunge into material nothing has cleared is never
/// taken silently.
pub(crate) fn entry_angle(params: &LimitedParams, plunge: f64, limit: f64) -> Option<f64> {
    if plunge <= limit {
        return None;
    }
    Some(if params.ramp_angle > 0.0 { params.ramp_angle } else { RAMP_WHEN_PLUNGING_IS_NOT_ALLOWED })
}

/// The ring with the corners in `treat` replaced by an arc (`Corner::Turn`) or a full circle
/// (`Corner::Loop`) of `radius`, where the adjacent pieces have room for it. `false` when no
/// corner in `treat` could be treated at that radius, so a caller can tell "unchanged" from
/// "changed".
fn rebuild(shape: &Shape, ring: &[Piece], corner: Corner, radius: f64, wall: f64, treat: &[bool]) -> (Vec<Piece>, bool) {
    let n = ring.len();
    let mut cut = vec![0.0f64; n];
    let mut insert: Vec<Vec<Piece>> = vec![Vec::new(); n];
    let mut changed = false;
    if radius > 1e-9 {
        for k in 0..n {
            if !treat.get(k).copied().unwrap_or(false) {
                continue;
            }
            let p = ring[k];
            let Some(q) = ring.get((k + 1) % n) else { continue };
            let (tin, tout) = (p.tangent_at(1.0), q.tangent_at(0.0));
            let bend = turn(tin, tout);
            if bend.abs() <= SMOOTH {
                continue;
            }
            let room = (p.length() * 0.5).min(q.length() * 0.5);
            match corner {
                Corner::Sharp => {}
                Corner::Turn => {
                    // Two straight pieces meet exactly at the fillet's tangent points; next to
                    // an arc the distance along the curve is not the distance along the
                    // tangent, so an arc junction keeps the shape the offset gave it.
                    if !matches!((p, q), (Piece::Line { .. }, Piece::Line { .. })) {
                        continue;
                    }
                    let back = radius * (bend.abs() * 0.5).det_tan();
                    if back < room && back > 1e-9 {
                        let a = p.point_at(1.0 - back / p.length().max(1e-9));
                        let side = if bend > 0.0 { tin.perp() } else { -tin.perp() };
                        let c = a + side * radius;
                        insert[k].push(Piece::Arc { c, r: radius, a0: (a - c).angle(), sweep: bend });
                        cut[k] = back;
                        changed = true;
                    }
                }
                Corner::Loop => {
                    // A full circle tangent to the path at the corner, on the side the
                    // material is on, entered and left in the travel direction.
                    let a = p.end();
                    let side = if bend > 0.0 { tin.perp() } else { -tin.perp() };
                    let c = a + side * radius;
                    let clear = (0..8).all(|i| {
                        let t = i as f64 / 8.0 * TAU;
                        let on = c + Vec2::from_angle((a - c).angle() + t) * radius;
                        shape.clear(on, (wall - 1e-4).max(0.0))
                    });
                    if clear && radius < room {
                        let a0 = (a - c).angle();
                        let half = std::f64::consts::PI;
                        let each = if bend > 0.0 { half } else { -half };
                        insert[k].push(Piece::Arc { c, r: radius, a0, sweep: each });
                        insert[k].push(Piece::Arc { c, r: radius, a0: a0 + each, sweep: each });
                        changed = true;
                    } else if matches!((p, q), (Piece::Line { .. }, Piece::Line { .. })) {
                        // No room for a loop: a rounded turn (the variant docs say so).
                        let back = radius * (bend.abs() * 0.5).det_tan();
                        if back < room && back > 1e-9 {
                            let t = p.point_at(1.0 - back / p.length().max(1e-9));
                            let cc = t + side * radius;
                            insert[k].push(Piece::Arc { c: cc, r: radius, a0: (t - cc).angle(), sweep: bend });
                            cut[k] = back;
                            changed = true;
                        }
                    }
                }
            }
        }
    }
    let mut out = Vec::with_capacity(n * 2);
    for k in 0..n {
        let Some(p) = ring.get(k) else { continue };
        let len = p.length();
        if !(len > 1e-12) {
            continue;
        }
        let t0 = (cut[(k + n - 1) % n] / len).clamp(0.0, 0.5);
        let t1 = 1.0 - (cut[k] / len).clamp(0.0, 0.5);
        if t1 > t0 + 1e-12 {
            out.push(p.sub(t0, t1));
        }
        if let Some(arcs) = insert.get(k) {
            out.extend(arcs.iter().copied());
        }
    }
    (out, changed)
}

/// Sizes the corner treatment of one ring: only the corners a move of the ring actually
/// over-engages at are treated, and only with the smallest radius whose ring measures under the
/// limit, so a corner the offsets already hold is left exactly as they made it. `None` when
/// nothing helps — the ring is then returned untouched for the caller to refuse or retry, never
/// with a treatment the measurement did not accept.
fn corner_treat(
    shape: &Shape,
    context: &[Vec<Vec<Piece>>],
    ring: &[Piece],
    regions: &[Region2],
    tool: &Tool,
    params: &LimitedParams,
    r: f64,
    wall: f64,
) -> Result<Option<Vec<Piece>>> {
    // Nothing to size where there is no sharp corner a treatment could round: a smooth junction
    // is not a corner, and `Turn` can only fillet two straight pieces.
    let sharp = ring.iter().zip(ring.iter().cycle().skip(1)).any(|(p, q)| {
        turn(p.tangent_at(1.0), q.tangent_at(0.0)).abs() > SMOOTH
            && (params.corner == Corner::Loop || matches!((p, q), (Piece::Line { .. }, Piece::Line { .. })))
    });
    if !sharp {
        return Ok(None);
    }
    let limit = params.max_arc + ANGLE_SLACK;
    // The gate's own step. A coarser one under-reads a pivot: on the 75.1° triangle the same ring
    // reads 110.1° at twice this step and 180.0° here, so a radius accepted at 0.6 mm is one the
    // emitted path would exceed.
    let step = sample_step(r);
    let plain = measure_ring(context, ring, regions, tool, params, step)?;
    if plain.max <= limit {
        return Ok(None);
    }
    let n = ring.len();
    let mut treat = vec![false; n];
    for &k in &plain.over {
        // A move that over-engages does so at the corner it leaves or the one it enters.
        if k < n {
            treat[k] = true;
        }
        if k > 0 {
            treat[k - 1] = true;
        }
    }
    if !treat.iter().any(|t| *t) {
        return Ok(None);
    }
    let room = ring.iter().map(|p| p.length() * 0.5).fold(f64::INFINITY, f64::min).min(r);
    if !(room > 1e-6) {
        return Ok(None);
    }
    // Bisect: the smallest radius whose ring measures under the limit. A radius the geometry
    // cannot apply counts as too large, so the search keeps to the radii that can — the largest
    // radius a corner takes is bounded by the pieces either side of it, which is why the search
    // never starts at `room` itself.
    let (mut lo, mut hi) = (0.0, room);
    let mut best: Option<Vec<Piece>> = None;
    for _ in 0..MAX_BISECT {
        let mid = 0.5 * (lo + hi);
        let (candidate, changed) = rebuild(shape, ring, params.corner, mid, wall, &treat);
        if !changed {
            hi = mid;
            continue;
        }
        if measure_ring(context, &candidate, regions, tool, params, step)?.max <= limit {
            hi = mid;
            best = Some(candidate);
        } else {
            lo = mid;
        }
    }
    // `None`: even the largest treatment the geometry allows measures over, so the ring is left
    // as the offsets made it and the caller makes the layout denser or refuses.
    Ok(best)
}

/// What a move is for: the limit applies to `Cut` moves, and `Entry` and `Link` moves are the
/// ones the report records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tag {
    Entry,
    Cut,
    Link,
}

/// A path, what each move is for, and which ring group it belongs to.
struct Built {
    path: Toolpath,
    tags: Vec<Tag>,
    group: Vec<usize>,
}

fn mark(tags: &mut Vec<Tag>, groups: &mut Vec<usize>, from: usize, to: usize, tag: Tag, group: usize) {
    let n = to.saturating_sub(from);
    tags.extend(std::iter::repeat_n(tag, n));
    groups.extend(std::iter::repeat_n(group, n));
}

/// Cuts every ring at every depth, outside in, tagging each move with what it is for and which
/// ring it belongs to.
fn build(shape: &Shape, raw: &[Vec<Vec<Piece>>], regions: &[Region2], tool: &Tool, params: &LimitedParams, cut: &Cut, r: f64) -> Result<Built> {
    let wall = r + params.stock_to_leave;
    let limit = params.max_arc + ANGLE_SLACK;
    let gap = match params.spacing {
        Spacing::Fixed { stepover } => Some(stepover),
        Spacing::Limited => None,
    };
    // The entry ring is the offset exactly as it is: it is the ring the level is entered on, the
    // limit does not apply to it, and rounding it would leave the corner the tool has to reach
    // uncut. Every ring inside it is treated only at the corners a move of it over-engages at.
    let mut rings: Vec<Vec<Vec<Piece>>> = Vec::new();
    for (g, group) in raw.iter().enumerate() {
        let mut treated = Vec::with_capacity(group.len());
        for lp in group {
            if g == 0 {
                treated.push(lp.clone());
            } else {
                match corner_treat(shape, &rings, lp, regions, tool, params, r, wall)? {
                    Some(better) => treated.push(better),
                    None => treated.push(lp.clone()),
                }
            }
        }
        rings.push(treated);
    }
    let mut b = Builder::new(cut);
    let (mut tags, mut groups) = (Vec::new(), Vec::new());
    let mut cleared = cut.heights.top;
    for z in cut.levels()? {
        let mut down: Option<Vec2> = None;
        let mut first_of_level = true;
        for (g, group) in rings.iter().enumerate() {
            for ring in group {
                let lp = if params.climb { ring.clone() } else { crate::offset::reversed(ring) };
                // The first ring starts where its own geometry starts, so that moving or turning
                // the region moves or turns the path with it.
                let anchor = down.unwrap_or_else(|| lp.first().map(|p| p.start()).unwrap_or_default());
                let lp = start_near(&lp, anchor);
                let Some(first) = lp.first() else { continue };
                let start = first.start();
                if first_of_level {
                    // The entry of this level: nothing here is cleared yet, so the tool goes
                    // down to the depth already cut above and ramps the rest of the way.
                    let before = b.len();
                    b.travel_to(start)?;
                    mark(&mut tags, &mut groups, before, b.len(), Tag::Link, g);
                    let before = b.len();
                    b.plunge_to(cleared)?;
                    b.ramp_loop(&lp, z, params.ramp_angle)?;
                    b.cut_loop(&lp, z)?;
                    b.cut_to(start, z)?;
                    mark(&mut tags, &mut groups, before, b.len(), Tag::Entry, g);
                    first_of_level = false;
                } else {
                    let entry = g == 0;
                    // A link never cuts: it retracts and rapids, in air. A feed from one ring to
                    // the next crosses ground the next ring has not reached, and its peak can
                    // turn in a fraction of a millimetre where it passes a corner of a ring, so
                    // no sampling of that one move could bound it.
                    let before = b.len();
                    b.travel_to(start)?;
                    mark(&mut tags, &mut groups, before, b.len(), Tag::Link, g);
                    let before = b.len();
                    // A plunge only where the plunge itself measures under the limit. The entry
                    // ring is the exemption, so its loops may plunge; an inner ring whose start
                    // is in material nothing has cleared goes down the ring instead, at the
                    // caller's angle or the shallow default when none was asked for.
                    let plunge = if g == 0 { 0.0 } else { plunge_arc(&rings[..g], start, z, regions, tool, params)? };
                    match entry_angle(params, plunge, limit) {
                        None => b.plunge_to(z)?,
                        Some(angle) => b.ramp_loop(&lp, z, angle)?,
                    }
                    mark(&mut tags, &mut groups, before, b.len(), Tag::Entry, g);
                    let before = b.len();
                    b.cut_loop(&lp, z)?;
                    b.cut_to(start, z)?;
                    // Rings far apart do not reach into a sharp corner between them: the tool
                    // steps towards the next ring's corner and back, as `pocket` does.
                    if let Some(gap) = gap {
                        let inward = if params.climb { 1.0 } else { -1.0 };
                        for (piece, next) in lp.iter().zip(lp.iter().cycle().skip(1)) {
                            if let Some(to) = corner_spur(piece, next, inward, gap, r).filter(|to| link_is_clear(shape, piece.end(), *to, wall, r)) {
                                b.cut_to(to, z)?;
                                b.cut_to(piece.end(), z)?;
                            }
                        }
                    }
                    mark(&mut tags, &mut groups, before, b.len(), if entry { Tag::Entry } else { Tag::Cut }, g);
                }
                down = Some(start);
            }
        }
        cleared = z;
        let before = b.len();
        b.retract()?;
        mark(&mut tags, &mut groups, before, b.len(), Tag::Link, 0);
    }
    let path = b.finish()?;
    tags.resize(path.moves.len(), Tag::Link);
    groups.resize(path.moves.len(), 0);
    Ok(Built { path, tags, group: groups })
}

/// The feed of a move from chip thinning, where there is a chip to thin.
///
/// `feed = feeds.cut / (2 sqrt(x (1 - x)))` with `x = ae / D` boosts the feed on a light cut.
/// The expression is symmetric in `x`, so on its own it would boost the *heaviest* cut — a full
/// slot — as much as the lightest, where a real machine has to run slower; so the boost applies
/// only below half a diameter, and at and above `D/2` the operation's own feed stands. A cut so
/// light there is no chip to thin (`ae -> 0`) runs at the cap.
pub(crate) fn chip_thinning(base: f64, ae: f64, diameter: f64, max_feed: f64) -> f64 {
    let x = if diameter > 0.0 { ae / diameter } else { 0.5 };
    if !(x < 0.5) {
        return base.min(max_feed);
    }
    let x = x.clamp(1e-9, 0.5 - 1e-9);
    let k = 2.0 * (x * (1.0 - x)).sqrt();
    let feed = if k > 1e-9 { base / k } else { max_feed };
    if feed.is_finite() { feed.clamp(1e-6, max_feed) } else { max_feed }
}

/// Rewrites every move's feed from the measured arc of that move.
fn with_feeds(path: &Toolpath, report: &EngagementReport, params: &LimitedParams, cut: &Cut, r: f64) -> Toolpath {
    let mut out = path.clone();
    for m in &report.moves {
        let feed = match m.kind {
            MoveKind::Cut => chip_thinning(cut.feeds.cut, radial_depth(m.max_arc, r), 2.0 * r, params.max_feed),
            MoveKind::Plunge | MoveKind::Ramp => cut.feeds.plunge.min(params.max_feed),
        };
        if let Some(Move::Feed { feed: f, .. } | Move::Arc { feed: f, .. }) = out.moves.get_mut(m.index) {
            *f = feed;
        }
    }
    out
}

/// Clears `regions` (holes are islands) with offset rings outside in, spaced, cornered,
/// entered, linked and fed so the measured engaged arc stays under `params.max_arc`.
///
/// The layout is tried, measured, and made denser **ring by ring** up to [`MAX_ATTEMPTS`] times:
/// when the measurement and the closed forms disagree, the measurement wins and only the ring
/// that disagreed is made denser. The path that comes out is judged at the acceptance's own
/// sampling ([`ACCEPTANCE_STEP`], never coarser) and a pocket whose limit cannot be held that way
/// is refused, never returned over the limit. What is refused is geometry the offsets cannot work
/// in - a channel narrower than the tool, more passes than `max_rings` - not a tight limit: the
/// measured peak follows the step, so a denser layout holds a tighter limit.
pub fn limited_pocket(regions: &[Region2], tool: &Tool, params: &LimitedParams, cut: &Cut) -> Result<LimitedPath> {
    tool.validate()?;
    cut.validate()?;
    params.validate()?;
    let r = tool.radius();
    if let Spacing::Fixed { stepover } = params.spacing
        && (!(stepover > 0.0) || !stepover.is_finite() || stepover > tool.diameter)
    {
        return invalid("the stepover must be above 0 and at most the tool diameter");
    }
    let shape = Shape::from_regions(regions, params.tolerance)?;
    let wall = r + params.stock_to_leave;
    let limit = params.max_arc + ANGLE_SLACK;
    let mut steps: Vec<f64> = Vec::new();
    let mut last = 0.0f64;
    for _ in 0..MAX_ATTEMPTS {
        let raw = layout(&shape, wall, params, r, &mut steps)?;
        let built = build(&shape, &raw, regions, tool, params, cut, r)?;
        let report = engagement(regions, tool, &built.path, &analysis(params, r))?;
        // Every move between rings is a link, rapid or measured cut; every ramp, helix, plunge
        // and the ring it enters is an entry.
        let mut entry_moves = Vec::new();
        let mut link_moves = Vec::new();
        for (i, tag) in built.tags.iter().enumerate() {
            match tag {
                Tag::Entry => entry_moves.push(i),
                Tag::Link => link_moves.push(i),
                Tag::Cut => {}
            }
        }
        let mut over = Vec::new();
        let mut max_arc = 0.0f64;
        for m in &report.moves {
            if built.tags.get(m.index) == Some(&Tag::Cut) {
                max_arc = max_arc.max(m.max_arc);
                if m.max_arc > limit {
                    over.push(m.index);
                }
            }
        }
        if over.is_empty() {
            // The gate samples every 0.1 R, and a pivot can turn tens of degrees between two of
            // its samples. Judge the path at the finer step the acceptance uses before handing it
            // out, and report that measurement rather than the coarser one.
            let fine = EngagementParams { limit: params.max_arc, step: judge_step(r), max_samples: MAX_SAMPLES, rpm: None };
            let fine_report = engagement(regions, tool, &built.path, &fine)?;
            let (mut fine_max, mut fine_over) = (0.0f64, Vec::new());
            for m in &fine_report.moves {
                if built.tags.get(m.index) == Some(&Tag::Cut) {
                    fine_max = fine_max.max(m.max_arc);
                    if m.max_arc > limit {
                        fine_over.push(m.index);
                    }
                }
            }
            if fine_over.is_empty() {
                let path = with_feeds(&built.path, &fine_report, params, cut, r);
                // `verify` checks the heights, the rapids and the arc geometry; it does not check
                // gouging. A ring is an offset of the wall by the allowance, so it cannot gouge by
                // construction, and the acceptance tests check every cutting point against the
                // wall allowance exactly rather than through this call.
                crate::check::verify(&path, &cut.heights)?;
                return Ok(LimitedPath { path, report: LimitedReport { entry_moves, link_moves, max_arc: fine_max, over: fine_over } });
            }
            over = fine_over;
            max_arc = fine_max;
        }
        last = max_arc;
        // Only the rings whose own cuts are over are made denser: halve the step that leads into
        // each and keep it for the next layout.
        let mut denser = false;
        for &i in &over {
            let g = built.group.get(i).copied().unwrap_or(0);
            if g > 0
                && let Some(step) = steps.get_mut(g - 1)
            {
                *step = (*step * 0.5).max(MIN_STEP);
                denser = true;
            }
        }
        if !denser {
            break;
        }
    }
    Err(CamError::Invalid(format!(
        "the engaged arc cannot be held under {:.0} degrees on this pocket: the last layout measured {:.0} degrees",
        params.max_arc.to_degrees(),
        last.to_degrees()
    )))
}
