//! Engagement analysis: how much of the cutter's rim is in material while it cuts.
//!
//! The cutter is a disc of the tool's radius. At a point of its path, the *engaged arc* is the
//! part of that disc's rim that is still in material: inside the operation's area (its profiles,
//! holes as islands) and not swept by the tool's own earlier cutting, where a point is swept when
//! it lies within the tool's radius of an earlier cutting move. Both conditions are exact for
//! lines and arcs, so the arc is measured rather than sampled: the rim is cut where it can
//! change, at its crossings with the area's boundary and with the edge of the swept area —
//! a swept edge that touches the rim tangentially is a crossing too — and every stretch between
//! two crossings is then confirmed at three points and split until those agree, down to a width
//! of 1e-7 rad. The split stops when the samples agree, not when the predicate is proved uniform:
//! a cusp finer than the probes can be missed, which reads low, never high. A stretch is never
//! charged whole on the strength of a single sample.
//!
//! The largest arc *along* a move is found by sampling the move every `step` millimetres: on a
//! straight pass beside a straight wall the arc does not change along the move, and at a corner
//! the largest found is within one step of the true one.
//!
//! This is an analysis, not an adaptive path. It says where an offset toolpath over-engages, so
//! that a toolpath can be reported as engagement-checked. Nothing here changes a toolpath.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use crate::offset::Shape;
use crate::path::{Move, Toolpath, arc_sweep};
use crate::piece::{Piece, wrap};
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Chord error allowed where a spline boundary is followed (mm).
const TOLERANCE: f64 = 0.01;
/// Most samples one analysis may take.
pub const MAX_SAMPLES: usize = 200_000;
/// Most swept pieces kept for one depth level.
const MAX_SWEPT: usize = 200_000;
/// A move ending within this of a level's depth is at that depth (mm).
const LEVEL_TOL: f64 = 1e-6;
/// Crossings closer together than this are one crossing (radians).
const ANGLE_TOL: f64 = 1e-12;
/// How far outside `[-1, 1]` a cosine may round and still be a crossing. Two circles that touch
/// exactly make the cosine 1, and rounding can put it a hair past; dropping it loses the crossing,
/// which at a reflex corner is where a swept arc's outer edge stops being swept by the rim.
const TARGET_EPS: f64 = 1e-9;
/// A stretch of the rim taken as uniformly in or out is subdivided until it is no wider than
/// this (radians). A crossing can fall between two of the crossings that are worked out exactly,
/// and a stretch judged by its middle alone would then be charged whole when only part of it is
/// engaged. Subdividing until the probes agree keeps the integral inside what the predicate says,
/// whatever the crossing set missed.
const STRETCH_TOL: f64 = 1e-7;
/// Halvings allowed for one stretch before its last sample is taken as the answer. `STRETCH_TOL`
/// ends it first for any stretch a real analysis sees; this only bounds a hostile predicate.
const MAX_SPLITS: u32 = 40;
/// Where a stretch is probed, besides its middle, before it is taken as uniform: both quarter
/// points.
const PROBES: [f64; 2] = [0.25, 0.75];
/// A move whose path is shorter than this does not travel in XY (mm).
const STILL: f64 = 1e-9;
/// How far from the tool's radius a point counts as on the edge of the swept area (mm).
const SWEPT_EPS: f64 = 1e-9;

/// What an engagement analysis measures with.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EngagementParams {
    /// The engaged arc above which a move counts as over it (radians, above 0 and at most 2π).
    pub limit: f64,
    /// Distance between samples along a move (mm, above 0).
    pub step: f64,
    /// Most samples this analysis may take (1 to [`MAX_SAMPLES`]).
    pub max_samples: usize,
    /// Spindle speed, for chip thickness (rev/min); `None` reports no chip figures.
    pub rpm: Option<f64>,
}

impl EngagementParams {
    fn validate(&self) -> Result<()> {
        if !(self.limit > 0.0) || self.limit > TAU || !self.limit.is_finite() {
            return invalid("the engaged-arc limit must be above 0 and at most 2π");
        }
        if !(self.step > 0.0) || !self.step.is_finite() || self.step > 1.0e6 {
            return invalid("the distance between samples must be above 0 and finite");
        }
        if self.max_samples == 0 || self.max_samples > MAX_SAMPLES {
            return invalid(format!("the sample budget must be from 1 to {MAX_SAMPLES}"));
        }
        if self.rpm.is_some_and(|rpm| !(rpm > 0.0) || !(rpm <= 1.0e6)) {
            return invalid("the spindle speed must be above 0");
        }
        Ok(())
    }
}

/// What a cutting move does at the depth it reaches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MoveKind {
    /// Cutting along its path at one depth.
    Cut,
    /// Down in one place, without travelling in XY: the whole rim is in the material there.
    Plunge,
    /// Cutting while it descends, so the depth it is measured at is where it ends.
    Ramp,
}

/// The engagement of one cutting move.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveEngagement {
    /// Its position in the toolpath's moves.
    pub index: usize,
    pub kind: MoveKind,
    /// Samples taken along it.
    pub samples: usize,
    /// The largest engaged arc anywhere on it (radians).
    pub max_arc: f64,
    /// The radial depth of cut that arc stands for: `R(1 − cos arc)` (mm).
    pub max_depth: f64,
    /// The largest chip thickness, `feed / (rpm · flutes) · sin(arc/2)` (mm); `None` without a
    /// spindle speed or feed.
    pub max_chip: Option<f64>,
    /// Where that arc is (work coordinates).
    pub at: Vec3,
    /// Whether the arc is above the limit.
    pub over: bool,
}

/// What [`engagement`] finds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EngagementReport {
    /// Every cutting move, in path order (rapids and dwells are not cutting).
    pub moves: Vec<MoveEngagement>,
    /// How many of them there are.
    pub cut_moves: usize,
    /// Samples taken.
    pub samples: usize,
    /// The largest engaged arc of the whole path (radians).
    pub max_arc: f64,
    /// How many moves are over the limit.
    pub over_limit: usize,
}

/// One piece of the swept area, with the box a query filters it by.
#[derive(Clone, Copy, Debug)]
struct Swept {
    piece: Piece,
    bounds: (Vec2, Vec2),
}

impl Swept {
    fn new(piece: Piece) -> Swept {
        Swept { piece, bounds: piece.bounds() }
    }

    /// Whether `p` is within `r` of it (the tool at any point of the piece removed a disc of
    /// radius `r` around it, so a point that close is gone). An earlier move removed its rim
    /// too; the move being measured is asked strictly, because the rim of the disc at the point
    /// it has reached is what is being measured.
    fn swept(&self, p: Vec2, r: f64, inclusive: bool) -> bool {
        let (lo, hi) = self.bounds;
        if p.x < lo.x - r || p.x > hi.x + r || p.y < lo.y - r || p.y > hi.y + r {
            return false;
        }
        let d = self.piece.dist(p);
        if inclusive { d <= r + SWEPT_EPS } else { d < r - SWEPT_EPS }
    }
}

/// The arc of the cutter's rim that is still in material, at `c` (radians).
pub fn engagement(material: &[Region2], tool: &Tool, path: &Toolpath, params: &EngagementParams) -> Result<EngagementReport> {
    tool.validate()?;
    params.validate()?;
    let shape = Shape::from_regions(material, TOLERANCE)?;
    let flutes = f64::from(tool.flutes.max(1));
    let r = tool.radius();
    let area: Vec<Swept> = shape.loops().iter().flatten().map(|p| Swept::new(*p)).collect();
    // The swept area of each depth, in path order: material at a depth is only cut by moves
    // that reach that depth.
    let mut levels: Vec<(f64, Vec<Swept>)> = Vec::new();
    let mut report = EngagementReport::default();
    let mut budget = params.max_samples;
    let mut angles: Vec<f64> = Vec::new();
    let mut hits: Vec<(f64, f64)> = Vec::new();
    let mut from: Option<Vec3> = None;
    for (index, m) in path.moves.iter().enumerate() {
        let Some(to) = m.target() else { continue };
        let start = from.unwrap_or(to);
        from = Some(to);
        let (feed, piece) = match *m {
            Move::Feed { feed, .. } => (feed, travel(start, to)),
            Move::Arc { center, ccw, feed, .. } => (feed, turn(start, to, center, ccw)),
            _ => continue,
        };
        let length = piece.length();
        let level = match levels.iter().position(|(z, _)| (z - to.z).abs() <= LEVEL_TOL) {
            Some(k) => k,
            None => {
                levels.push((to.z, Vec::new()));
                levels.len() - 1
            }
        };
        let kind = if length <= STILL {
            MoveKind::Plunge
        } else if (to.z - start.z).abs() > LEVEL_TOL {
            MoveKind::Ramp
        } else {
            MoveKind::Cut
        };
        let count = if length <= STILL { 1.0 } else { (length / params.step).ceil().max(1.0) };
        if !(count <= budget as f64) {
            return Err(CamError::TooLarge(format!("the analysis needs more than {} samples; use a larger step", params.max_samples)));
        }
        let count = count as usize;
        budget -= count;
        let mut worst = (0.0f64, 0.0f64, to);
        let mut samples = 0usize;
        for k in 0..count {
            let t = if count == 1 { 0.5 } else { k as f64 / (count.saturating_sub(1)).max(1) as f64 };
            let sub = piece.sub(0.0, t);
            let at = point_of(&piece, t, start.z + (to.z - start.z) * t);
            samples += 1;
            if let Some(level) = levels.get(level) {
                let arc = arc_at(at, r, &shape, &area, &level.1, &Swept::new(sub), &mut angles, &mut hits);
                if arc > worst.0 {
                    worst = (arc, t, at);
                }
            }
        }
        let feed_per_tooth = match params.rpm {
            Some(rpm) if feed > 0.0 => Some(feed / (rpm * flutes)),
            _ => None,
        };
        let depth = radial_depth(worst.0, r);
        report.samples += samples;
        report.cut_moves += 1;
        report.max_arc = report.max_arc.max(worst.0);
        let over = worst.0 > params.limit + 1e-9;
        if over {
            report.over_limit += 1;
        }
        report.moves.push(MoveEngagement {
            index,
            kind,
            samples,
            max_arc: worst.0,
            max_depth: depth,
            max_chip: feed_per_tooth.map(|fz| fz * (worst.0 * 0.5).det_sin()),
            at: worst.2,
            over,
        });
        if let Some(level) = levels.get_mut(level) {
            if level.1.len() >= MAX_SWEPT {
                return Err(CamError::TooLarge(format!("more than {MAX_SWEPT} swept pieces at one depth")));
            }
            level.1.push(Swept::new(piece));
        }
    }
    Ok(report)
}

/// The radial depth of cut a straight wall would take for an engaged arc: `R(1 − cos arc)`, the
/// inverse of `arc = acos(1 − ae/R)` (mm). A cutter buried deeper than half a turn is taking a
/// full diameter, `2R`.
pub fn radial_depth(arc: f64, r: f64) -> f64 {
    if !arc.is_finite() || !r.is_finite() {
        return 0.0;
    }
    if arc >= PI {
        return 2.0 * r;
    }
    (r * (1.0 - arc.det_cos())).clamp(0.0, 2.0 * r)
}

/// Where a move's start and end are in XY, as a piece to follow.
fn travel(from: Vec3, to: Vec3) -> Piece {
    Piece::Line { a: Vec2::new(from.x, from.y), b: Vec2::new(to.x, to.y) }
}

/// An arc move as a piece (down to a point when it turns nothing).
fn turn(from: Vec3, to: Vec3, center: Vec2, ccw: bool) -> Piece {
    let a = Vec2::new(from.x, from.y) - center;
    let sweep = arc_sweep(from, to, center, ccw);
    if !(a.len() > 1e-9) || sweep.abs() <= 1e-12 {
        return Piece::Line { a: Vec2::new(from.x, from.y), b: Vec2::new(to.x, to.y) };
    }
    Piece::Arc { c: center, r: a.len(), a0: a.angle(), sweep }
}

/// A point of `piece` at `t`, at depth `z`.
fn point_of(piece: &Piece, t: f64, z: f64) -> Vec3 {
    let p = piece.point_at(t);
    Vec3::new(p.x, p.y, z)
}

/// The engaged arc of the cutter's rim at `at`.
///
/// The rim is cut wherever it can change: at its crossings with the area's boundary, and at its
/// crossings with the edge of the swept area (a rim point is swept when it is within the tool's
/// radius of an earlier cutting move). Each stretch between two crossings is then confirmed
/// uniform by [`engaged_between`], which splits it where it is not.
fn arc_at(
    at: Vec3,
    r: f64,
    shape: &Shape,
    area: &[Swept],
    prefix: &[Swept],
    extra: &Swept,
    angles: &mut Vec<f64>,
    hits: &mut Vec<(f64, f64)>,
) -> f64 {
    let c = Vec2::new(at.x, at.y);
    let rim = Piece::Arc { c, r, a0: 0.0, sweep: TAU };
    angles.clear();
    for piece in area {
        let (lo, hi) = piece.bounds;
        if c.x < lo.x - r || c.x > hi.x + r || c.y < lo.y - r || c.y > hi.y + r {
            continue;
        }
        hits.clear();
        rim.intersections(&piece.piece, hits);
        angles.extend(hits.iter().map(|(t, _)| wrap(t * TAU)));
    }
    for piece in prefix.iter().chain(std::iter::once(extra)) {
        let (lo, hi) = piece.bounds;
        if c.x < lo.x - 2.0 * r || c.x > hi.x + 2.0 * r || c.y < lo.y - 2.0 * r || c.y > hi.y + 2.0 * r {
            continue;
        }
        swept_edges(c, r, &piece.piece, angles);
    }
    angles.sort_by(f64::total_cmp);
    angles.dedup_by(|a, b| (*a - *b).abs() <= ANGLE_TOL);
    if angles.is_empty() {
        let p = c + Vec2::from_angle(0.0) * r;
        return if in_material(p, shape, prefix, extra, r) { TAU } else { 0.0 };
    }
    let n = angles.len();
    let mut arc = 0.0;
    for i in 0..n {
        let a0 = angles.get(i).copied().unwrap_or_default();
        let a1 = angles.get((i + 1) % n).copied().unwrap_or_default() + if i + 1 == n { TAU } else { 0.0 };
        if !(a1 > a0 + ANGLE_TOL) {
            continue;
        }
        arc += engaged_between(c, r, a0, a1, shape, prefix, extra);
    }
    arc.min(TAU)
}

/// The part of the stretch `a0`–`a1` of the rim about `c` that is in material.
///
/// The stretch is probed at its middle and at its two quarter points. When the three agree the
/// whole stretch is counted, or not, by their answer; when they do not, it is split in two and
/// each half is settled the same way. A cusp finer than those probes can be missed, which reads
/// low, never high. That is what keeps a crossing the [`swept_edges`] enumeration missed from
/// being charged as engaged: the answer cannot exceed what [`in_material`] says at any point the
/// predicate was consulted.
fn engaged_between(c: Vec2, r: f64, a0: f64, a1: f64, shape: &Shape, prefix: &[Swept], extra: &Swept) -> f64 {
    fn settle(c: Vec2, r: f64, lo: f64, hi: f64, depth: u32, shape: &Shape, prefix: &[Swept], extra: &Swept) -> f64 {
        let width = hi - lo;
        if !(width > 0.0) {
            return 0.0;
        }
        let probe = |f: f64| in_material(c + Vec2::from_angle(lo + f * width) * r, shape, prefix, extra, r);
        let middle = probe(0.5);
        let settled = depth >= MAX_SPLITS || width <= STRETCH_TOL || PROBES.iter().all(|f| probe(*f) == middle);
        if settled {
            if middle { width } else { 0.0 }
        } else {
            let half = 0.5 * (lo + hi);
            settle(c, r, lo, half, depth + 1, shape, prefix, extra) + settle(c, r, half, hi, depth + 1, shape, prefix, extra)
        }
    }
    settle(c, r, a0, a1, 0, shape, prefix, extra)
}

/// The engaged arc at the end of the last of `moves`, with every move before it already cut.
///
/// This is the analysis at one named point instead of the largest along a move, for tests that
/// pin an identity at a sample. The caller passes one depth level's moves, in path order.
#[cfg(test)]
pub(crate) fn arc_at_end(material: &[Region2], tool: &Tool, moves: &[Move]) -> Result<f64> {
    tool.validate()?;
    let shape = Shape::from_regions(material, TOLERANCE)?;
    let r = tool.radius();
    let area: Vec<Swept> = shape.loops().iter().flatten().map(|p| Swept::new(*p)).collect();
    let mut prefix: Vec<Swept> = Vec::new();
    let mut angles = Vec::new();
    let mut hits = Vec::new();
    let mut from: Option<Vec3> = None;
    let mut value = 0.0;
    for m in moves {
        let Some(to) = m.target() else { continue };
        let start = from.unwrap_or(to);
        from = Some(to);
        let piece = match *m {
            Move::Feed { .. } => travel(start, to),
            Move::Arc { center, ccw, .. } => turn(start, to, center, ccw),
            _ => continue,
        };
        value = arc_at(to, r, &shape, &area, &prefix, &Swept::new(piece), &mut angles, &mut hits);
        prefix.push(Swept::new(piece));
    }
    Ok(value)
}

/// Whether the rim point `p` is still in material: inside the area, and not swept yet.
fn in_material(p: Vec2, shape: &Shape, prefix: &[Swept], extra: &Swept, r: f64) -> bool {
    if extra.swept(p, r, false) || prefix.iter().any(|s| s.swept(p, r, true)) {
        return false;
    }
    shape.inside(p, r)
}

/// The angles where the rim meets the edge of the area one cutting move swept: the offset of a
/// line at `±r`, of an arc at `pr ± r`, and the circles of radius `r` about its ends.
fn swept_edges(c: Vec2, r: f64, piece: &Piece, out: &mut Vec<f64>) {
    match *piece {
        Piece::Line { a, b } => {
            let d = b - a;
            if !(d.len() > 1e-12) {
                circle_angles(c, r, a, r, out);
                return;
            }
            for side in [-1.0, 1.0] {
                line_angles(c, r, a, d, side * r, out);
            }
            circle_angles(c, r, a, r, out);
            circle_angles(c, r, b, r, out);
        }
        Piece::Arc { c: pc, r: pr, a0, sweep } => {
            circle_angles(c, r, pc, pr + r, out);
            if pr > r + 1e-12 {
                circle_angles(c, r, pc, pr - r, out);
            }
            let start = pc + Vec2::from_angle(a0) * pr;
            let end = pc + Vec2::from_angle(a0 + sweep) * pr;
            circle_angles(c, r, start, r, out);
            circle_angles(c, r, end, r, out);
        }
    }
}

/// The angles of the rim about `c` of radius `r` that lie on the line through `a` of direction
/// `d`, moved `off` along its normal.
fn line_angles(c: Vec2, r: f64, a: Vec2, d: Vec2, off: f64, out: &mut Vec<f64>) {
    let len = d.len();
    if !(len > 1e-12) || !(r > 0.0) {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / len;
    let k = (c - a).dot(n);
    // cos(θ − φ) = (off − k) / r, with φ the normal's direction.
    let target = (off - k) / r;
    if !(-1.0 - TARGET_EPS..=1.0 + TARGET_EPS).contains(&target) {
        return;
    }
    let phi = n.angle();
    let spread = target.clamp(-1.0, 1.0).det_acos();
    out.push(wrap(phi + spread));
    out.push(wrap(phi - spread));
}

/// The angles of the rim about `c` of radius `r` that lie on the circle about `centre` of
/// radius `rr`. A circle that touches the rim (internally or externally) is a crossing, not a
/// miss: the two roots coincide and the predicate changes there.
fn circle_angles(c: Vec2, r: f64, centre: Vec2, rr: f64, out: &mut Vec<f64>) {
    let apart = c - centre;
    let distance = apart.len();
    if !(r > 0.0) || !(rr > 0.0) || !(distance > 1e-12) {
        return;
    }
    let target = (rr * rr - r * r - distance * distance) / (2.0 * r * distance);
    if !(-1.0 - TARGET_EPS..=1.0 + TARGET_EPS).contains(&target) {
        return;
    }
    let phi = apart.angle();
    let spread = target.clamp(-1.0, 1.0).det_acos();
    out.push(wrap(phi + spread));
    out.push(wrap(phi - spread));
}
