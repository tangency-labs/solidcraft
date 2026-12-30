//! Measurements on the anchors of SolidCraft cable and hose routes. The engine places the
//! anchors and checks against parts; this crate computes only on the placed points.

use cad_geom::det::DetMath;

pub mod auto_route;
pub mod build_guide;
pub mod bundle;
pub mod drc;
pub mod harness;
pub mod nailboard;
pub mod netlist;
pub mod shape;
pub mod sheet;
pub mod wire_table;
pub mod wireviz;

use std::f64::consts::PI;

use cad_geom::polyline::{polyline_fraction_at, polyline_point_at};
use cad_geom::vector::{EFF_ZERO_SQ, angle_between};
use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

/// A cable's maximum change of direction at an intermediate anchor, and the size of a bend
/// there if a radius was given.
pub struct Turn {
    pub anchor: usize,
    pub max_deg: f64,
    pub at_sample: usize,
    pub radius_mm: Option<f64>,
    pub arc_mm: Option<f64>,
    pub bulge_mm: Option<f64>,
}

/// The deepest circular arc whose chord is a span and whose length includes all the spare cable.
pub struct SlackLoop {
    pub span: usize,
    pub at_sample: usize,
    pub depth_mm: f64,
}

/// Route measurements across the sampled poses, in millimetres and degrees.
pub struct Measurements {
    pub lengths_mm: Vec<f64>,
    pub min_mm: f64,
    pub max_mm: f64,
    pub swing_mm: f64,
    pub longest_sample: usize,
    pub shortest_sample: usize,
    pub turns: Vec<Turn>,
    pub excess_mm: Option<Vec<f64>>,
    pub slack_loop: Option<SlackLoop>,
}

/// The pose's spans: each one's vector and its length, between the anchors in order.
fn spans_of(pose: &[Vec3]) -> Vec<(Vec3, f64)> {
    pose.windows(2)
        .map(|pair| {
            let leg = pair[1] - pair[0];
            (leg, leg.len())
        })
        .collect()
}

/// Measure sampled poses in order, with the same anchors in each pose. `radii` gives one
/// optional bend radius per anchor. Returns `None` for no poses, fewer than two anchors, or a
/// pose with the wrong anchor count. The caller validates the radii and optional cut length.
pub fn measure(poses: &[Vec<Vec3>], radii: &[Option<f64>], cut_length: Option<f64>) -> Option<Measurements> {
    let anchors = radii.len();
    if poses.is_empty() || anchors < 2 || poses.iter().any(|pose| pose.len() != anchors) {
        return None;
    }
    let mut lengths = Vec::with_capacity(poses.len());
    let mut excess = cut_length.map(|_| Vec::with_capacity(poses.len()));
    let mut deepest: Option<SlackLoop> = None;
    let mut turns = vec![(f64::NEG_INFINITY, 0); anchors - 2];
    for (sample, pose) in poses.iter().enumerate() {
        let spans = spans_of(pose);
        let length: f64 = spans.iter().map(|&(_, length)| length).sum();
        lengths.push(length);
        for ((max_turn, at), pair) in turns.iter_mut().zip(spans.windows(2)) {
            let [(a, l1), (b, l2)] = [pair[0], pair[1]];
            // A turn is the change of travel direction. Treat an unreadable direction at
            // coincident anchors as the worst case, a fold back.
            let turn = if l1 < 1e-9 || l2 < 1e-9 { PI } else { (a.dot(b) / (l1 * l2)).clamp(-1.0, 1.0).det_acos() };
            if turn > *max_turn {
                *max_turn = turn;
                *at = sample;
            }
        }
        if let (Some(cut), Some(excess)) = (cut_length, &mut excess) {
            let spare = cut - length;
            excess.push(spare);
            if spare > 0.0 {
                for (span, &(_, d)) in spans.iter().enumerate() {
                    let depth = loop_depth(d, d + spare);
                    if deepest.as_ref().is_none_or(|best| depth > best.depth_mm) {
                        deepest = Some(SlackLoop { span, at_sample: sample, depth_mm: depth });
                    }
                }
            }
        }
    }
    let min = lengths.iter().copied().fold(f64::INFINITY, f64::min);
    let max = lengths.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let longest_sample = lengths.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?.0;
    let shortest_sample = lengths.iter().enumerate().min_by(|a, b| a.1.total_cmp(b.1))?.0;
    let turns = turns
        .into_iter()
        .zip(radii.iter().copied().skip(1))
        .enumerate()
        .map(|(i, ((turn, at_sample), radius_mm))| Turn {
            anchor: i + 1,
            max_deg: turn.to_degrees(),
            at_sample,
            radius_mm,
            arc_mm: radius_mm.map(|r| r * turn),
            bulge_mm: radius_mm.map(|r| r * (1.0 - (turn / 2.0).det_cos())),
        })
        .collect();
    Some(Measurements {
        lengths_mm: lengths,
        min_mm: min,
        max_mm: max,
        swing_mm: max - min,
        longest_sample,
        shortest_sample,
        turns,
        excess_mm: excess,
        slack_loop: deepest,
    })
}

/// One pose's rounding of the corners the route may round past.
pub struct RoundedSample {
    pub sample: usize,
    pub outcome: RoundedOutcome,
}

/// Whether the arcs of the rounded corners fit at a pose.
#[derive(Debug)]
pub enum RoundedOutcome {
    /// They fit. The centreline length with the corners rounded, in mm.
    Fits(f64),
    /// A span is short of the straight the arcs take from its two ends: the span (the
    /// anchors `span` and `span` + 1) and the shortfall, in mm.
    Short { span: usize, deficit_mm: f64 },
    /// A corner cannot be rounded: the route folds straight back there, or the anchor sits
    /// on its neighbour.
    Unrounded { corner: usize, reason: Unrounded },
    /// A span's straight is within the numbers' settled tolerance of what the arcs need: the
    /// span (the anchors `span` and `span` + 1) and that tolerance, in mm — the lengths'
    /// rounding, plus the setbacks' own error where a turn near a fold-back magnifies it.
    /// The arcs may just fit, or be short by less than it.
    UnresolvedSpan { span: usize, within_mm: f64 },
    /// A corner's turn is too close to a fold-back, or its anchors too close at their size
    /// to tell a short span from none, for the numbers to read.
    UnresolvedCorner { corner: usize, reason: Unresolved },
}

/// Why a corner cannot be rounded at all.
#[derive(Debug)]
pub enum Unrounded {
    /// The route folds straight back at the anchor: no arc rounds a reversal.
    FoldBack,
    /// The anchor sits on its neighbour: there is no span to round.
    Coincident,
}

/// Why a corner's turn cannot be read at a pose.
#[derive(Debug)]
pub enum Unresolved {
    /// The turn is too close to a fold-back to tell a rounding from a reversal.
    Reversal,
    /// The anchors are too close, at the pose's size, to tell a short span from none.
    Coincident,
}

/// Round the corners `corners` marks — each its anchor's place in the route and its bend
/// radius — at every sampled pose, and say whether their tangent arcs fit. An arc of radius
/// `r` turning by θ takes `r · tan(θ/2)` of straight off each span the corner joins, so a
/// span between two rounded corners must hold both. Where the arcs fit at a pose, the pose's
/// outcome carries the centreline length: the straight remaining on each span plus the arcs.
/// A span whose straight is within the numbers' tolerance of what the arcs need — on either
/// side — and a turn too close to a fold-back to read, comes back unresolved rather than
/// fitted. Returns `None` for no poses,
/// fewer than two anchors, a pose of another anchor count, a corner that is not an interior
/// anchor, a repeated corner, or a radius that is not finite and above 0; the caller refuses
/// those with its own words.
pub fn rounded(poses: &[Vec<Vec3>], corners: &[(usize, f64)]) -> Option<Vec<RoundedSample>> {
    let anchors = poses.first()?.len();
    if anchors < 2 || poses.iter().any(|pose| pose.len() != anchors) {
        return None;
    }
    valid_corners(anchors, corners)?;
    Some(poses.iter().enumerate().map(|(sample, pose)| RoundedSample { sample, outcome: rounded_pose(pose, corners, false).0 }).collect())
}

fn valid_corners(anchors: usize, corners: &[(usize, f64)]) -> Option<()> {
    let last = anchors.checked_sub(1)?;
    if last == 0 {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    for &(corner, r) in corners {
        if corner == 0 || corner >= last || !seen.insert(corner) || !r.is_finite() || r <= 0.0 {
            return None;
        }
    }
    Some(())
}

/// One corner's tangent arc, where the route may round past it.
struct ArcAt {
    /// The tangent points of the incoming and outgoing spans.
    from: Vec3,
    to: Vec3,
    /// Incoming unit tangent and inward unit normal.
    along: Vec3,
    inward: Vec3,
    radius: f64,
    /// How far it turns, radians.
    sweep: f64,
}

impl ArcAt {
    fn point(&self, k: usize, steps: usize) -> Vec3 {
        if k == steps {
            return self.to;
        }
        let angle = self.sweep * k as f64 / steps as f64;
        // Offset from the tangent point; avoid subtracting a large world-space centre or
        // losing the normal offset in 1 − cos(angle) for a shallow turn.
        let half_sine = (angle * 0.5).det_sin();
        self.from + self.along * (self.radius * angle.det_sin()) + self.inward * (self.radius * 2.0 * half_sine * half_sine)
    }
}

/// One pose's outcome: the setbacks each corner's arc takes off its spans, then whether any
/// span is short of them; and with `build`, each corner's arc by its anchor (none where the
/// route turns by no angle), in the order the route runs.
fn rounded_pose(pose: &[Vec3], corners: &[(usize, f64)], build: bool) -> (RoundedOutcome, Vec<Option<ArcAt>>) {
    let legs = spans_of(pose);
    // A leg this short has no direction the numbers can read at this pose's size: the pose's
    // points are placed to a point of at most this size, whose last bits its length lives in.
    let size = pose.iter().map(|p| p.x.abs().max(p.y.abs()).max(p.z.abs())).fold(0.0, f64::max);
    let unreadable = 1024.0 * f64::EPSILON * size;
    // What each span loses at each end, the radius of the corner taking it (a hard end
    // loses nothing), and how far that setback's own rounding can be off: the tolerance of
    // the span's check grows with all three.
    let mut from_start = vec![(0.0, 0.0, 0.0); legs.len()];
    let mut from_end = vec![(0.0, 0.0, 0.0); legs.len()];
    // Each corner's arc, by its anchor, in the order the route runs: what the centreline is
    // drawn from. A turn of no angle takes nothing and adds no arc, so it draws none.
    let mut built: Vec<Option<ArcAt>> = if build { (0..pose.len()).map(|_| None).collect() } else { Vec::new() };
    let mut arcs = 0.0;
    for &(corner, r) in corners {
        let ((a, la), (b, lb)) = (legs[corner - 1], legs[corner]);
        if la == 0.0 || lb == 0.0 {
            return (RoundedOutcome::Unrounded { corner, reason: Unrounded::Coincident }, Vec::new());
        }
        if la <= unreadable || lb <= unreadable {
            return (RoundedOutcome::UnresolvedCorner { corner, reason: Unresolved::Coincident }, Vec::new());
        }
        // The turn's sine and cosine of the legs' unit directions: the raw legs' cross
        // product squares away to nothing long before its angle does, and the unit
        // directions read stably on both sides of a right angle. A reversal whose sine is
        // only the numbers' noise cannot be told from a fold-back, and is not guessed.
        let (u, v) = (a / la, b / lb);
        let cross = u.cross(v);
        let (sin, cos) = (cross.len(), u.dot(v));
        if sin == 0.0 && cos < 0.0 {
            return (RoundedOutcome::Unrounded { corner, reason: Unrounded::FoldBack }, Vec::new());
        }
        if cos < 0.0 && sin < 64.0 * f64::EPSILON {
            return (RoundedOutcome::UnresolvedCorner { corner, reason: Unresolved::Reversal }, Vec::new());
        }
        // The half-angle tangent r · tan(θ/2), in the form that keeps its precision on each
        // side of a right angle; a turn of no angle takes nothing and adds no arc.
        let setback = if cos >= 0.0 { r * sin / (1.0 + cos) } else { r * (1.0 - cos) / sin };
        // How far the setback's own rounding can be off: 32 epsilons through the placement,
        // the normalisation and the cross product. Below a right angle the form divides by
        // nothing small; above one it divides by the sine, and a turn near a fold-back
        // magnifies the error past any span's tolerance — the span check below then cannot
        // settle the span, and says so instead of fitting it.
        let error = if cos >= 0.0 { 64.0 * f64::EPSILON * r } else { 32.0 * f64::EPSILON * r * (1.0 / sin + (1.0 - cos) / (sin * sin)) };
        let turn = sin.det_atan2(cos);
        arcs += r * turn;
        if sin > 0.0
            && let Some(arc) = built.get_mut(corner)
        {
            *arc = Some(ArcAt {
                from: pose[corner] - u * setback,
                to: pose[corner] + v * setback,
                along: u,
                inward: (cross / sin).cross(u),
                radius: r,
                sweep: turn,
            });
        }
        from_end[corner - 1] = (setback, r, error);
        from_start[corner] = (setback, r, error);
    }
    // What straight each span has left, and whether that is more than the numbers settle.
    let mut length = arcs;
    let mut short = None;
    let mut unresolved = None;
    for span in 0..legs.len() {
        let (_, len) = legs[span];
        let (start, rs, es) = from_start[span];
        let (end, re, ee) = from_end[span];
        let reserve = len - start - end;
        // The tolerance: 1e-12 of the lengths compared (three orders above the rounding
        // error the span and its radii carry) plus the setbacks' own error. A reserve
        // inside it, on either side of zero, is unresolved: the arithmetic cannot settle
        // whether the arcs fit.
        let tolerance = 1e-12 * (len + start + end + rs + re) + es + ee;
        length += reserve.max(0.0);
        if reserve > tolerance {
            continue;
        }
        if reserve < -tolerance {
            let deficit = -reserve;
            if short.is_none_or(|(_, d)| deficit > d) {
                short = Some((span, deficit));
            }
        } else if unresolved.is_none_or(|(_, w)| tolerance > w) {
            unresolved = Some((span, tolerance));
        }
    }
    let outcome = if let Some((span, deficit_mm)) = short {
        RoundedOutcome::Short { span, deficit_mm }
    } else if let Some((span, within_mm)) = unresolved {
        RoundedOutcome::UnresolvedSpan { span, within_mm }
    } else {
        RoundedOutcome::Fits(length)
    };
    (outcome, built)
}

/// Length along the route through `pose` from anchor `0` up to anchor `up_to` (inclusive), in mm,
/// with `corners` rounded where marked. For `up_to == 0` returns `0.0`; for the last anchor
/// returns the whole route's length. Returns `None` for invalid inputs, when the rounded corners do
/// not fit at `pose`, or when `up_to` itself is a rounded corner: the route passes beside that
/// anchor, not through it.
pub fn prefix_length(pose: &[Vec3], corners: &[(usize, f64)], up_to: usize) -> Option<f64> {
    if pose.len() < 2 || up_to >= pose.len() || pose.iter().any(|p| !p.is_finite()) {
        return None;
    }
    if up_to == 0 {
        return Some(0.0);
    }
    if corners.is_empty() {
        return Some(spans_of(&pose[..=up_to]).into_iter().map(|(_, len)| len).sum());
    }
    valid_corners(pose.len(), corners)?;
    if corners.iter().any(|&(corner, _)| corner == up_to) {
        return None;
    }
    let (outcome, built) = rounded_pose(pose, corners, true);
    let RoundedOutcome::Fits(total) = outcome else {
        return None;
    };
    if up_to + 1 == pose.len() {
        return Some(total);
    }
    let mut cursor = pose[0];
    let mut acc = 0.0;
    for i in 1..=up_to {
        if let Some(arc) = &built[i] {
            acc += cad_geom::vector::length((arc.from - cursor).into());
            acc += arc.radius * arc.sweep;
            cursor = arc.to;
        } else {
            acc += cad_geom::vector::length((pose[i] - cursor).into());
            cursor = pose[i];
        }
    }
    Some(acc)
}

/// How far along each cable from a split, in sums of the two radii, the cables may still touch
/// and be one junction: a branch leaving at about 7° or more parts from its trunk within this.
const JUNCTION_LENGTH: f64 = 8.0;

/// The steps a junction is walked in, in sums of the two radii.
const JUNCTION_STEP: f64 = 0.125;

/// The box that holds all of the overlap two round cables along `a` and `b` (centrelines, with
/// radii `ra` and `rb`) have where they part at `split`: along each, the unbroken stretch through
/// the split that lies within both radii of the other cable, widened by the cable's own radius.
/// An overlap that reaches past it is the two meeting again somewhere else.
///
/// `None` where they do not touch at the split, or do not part there: they still touch
/// [`JUNCTION_LENGTH`] along, or up to an end of one more than twice both radii away (a branch
/// laid back inside its trunk).
pub fn junction_box(a: &[Vec3], b: &[Vec3], ra: f64, rb: f64, split: Vec3) -> Option<(Vec3, Vec3)> {
    let apart = ra + rb;
    if !(ra >= 0.0 && rb >= 0.0 && apart > 0.0 && apart.is_finite()) || a.iter().chain(b).any(|p| !p.is_finite()) {
        return None;
    }
    let (min_a, max_a) = parting_stretch(a, b, apart, split)?;
    let (min_b, max_b) = parting_stretch(b, a, apart, split)?;
    let wide = |r: f64| Vec3::new(r, r, r);
    Some(((min_a - wide(ra)).max(min_b - wide(rb)), (max_a + wide(ra)).min(max_b + wide(rb))))
}

/// The bounds of the stretch of `line` through `split` that lies within `apart` of `other`
/// ([`junction_box`]), out to the first step past it.
fn parting_stretch(line: &[Vec3], other: &[Vec3], apart: f64, split: Vec3) -> Option<(Vec3, Vec3)> {
    let total: f64 = spans_of(line).iter().map(|(_, len)| len).sum();
    let start = polyline_fraction_at(line, split)? * total;
    let at = |along: f64| polyline_point_at(line, along / total);
    let touches = |p: Vec3| Some(p.dist(polyline_point_at(other, polyline_fraction_at(other, p)?)?) <= apart);
    let first = at(start)?;
    if !touches(first)? {
        return None;
    }
    let (mut min, mut max) = (first, first);
    let steps = (JUNCTION_LENGTH / JUNCTION_STEP) as usize;
    for (way, room) in [(-1.0, start), (1.0, total - start)] {
        let mut parted = false;
        for k in 1..=steps {
            let step = k as f64 * JUNCTION_STEP * apart;
            let p = at(start + way * step.min(room))?;
            (min, max) = (min.min(p), max.max(p));
            if !touches(p)? {
                parted = true;
                break;
            }
            if step >= room {
                parted = room <= 2.0 * apart;
                break;
            }
        }
        if !parted {
            return None;
        }
    }
    Some((min, max))
}

/// One pose's rounded centreline, as the ordered polyline the view draws: each anchor the
/// route passes through and each rounded corner's arc, every bend tessellated to `steps`
/// segments (`steps` from 1 through 256). Returns `None` for invalid input or when the arcs
/// do not construct or fit at the pose; the view can then draw the anchors' own polyline.
pub fn centreline(pose: &[Vec3], corners: &[(usize, f64)], steps: usize) -> Option<Vec<Vec3>> {
    if !(1..=256).contains(&steps) || pose.iter().any(|p| !p.is_finite()) {
        return None;
    }
    valid_corners(pose.len(), corners)?;
    let (outcome, built) = rounded_pose(pose, corners, true);
    if !matches!(outcome, RoundedOutcome::Fits(_)) {
        return None;
    }
    // Each anchor the route passes through, each rounded corner its arc from where it leaves
    // the incoming span, in the order the route runs.
    let mut line = Vec::new();
    for (&point, arc) in pose.iter().zip(built) {
        if let Some(arc) = arc {
            line.push(arc.from);
            line.extend((1..=steps).map(|k| arc.point(k, steps)));
        } else {
            line.push(point);
        }
    }
    line.iter().all(|p| p.is_finite()).then_some(line)
}

/// Why a route's anchors cannot be laid as exact lines and arcs ([`laid_arcs`]).
#[derive(Debug)]
pub enum LaidError {
    /// The anchors or corners are not usable.
    Invalid,
    /// The corners' arcs do not fit, or cannot be read, at the pose.
    Rounding(RoundedOutcome),
    /// The route turns at anchor `corner`, which it does not round: a sharp corner, which no
    /// swept tube turns.
    Sharp { corner: usize },
}

/// The route through `pose` as exact lines and circular arcs, tangent where they join: straight
/// between anchors, and round at each corner `corners` marks (its anchor's place in the route
/// and its bend radius), as [`centreline`] draws it. Anchors the route passes straight through,
/// or that sit on their neighbour, join one line. A corner it turns without rounding, or arcs
/// that do not fit, are refused ([`LaidError`]).
pub fn laid_arcs(pose: &[Vec3], corners: &[(usize, f64)]) -> Result<Vec<shape::PathSpan>, LaidError> {
    laid_path(pose, corners, false, Sharp::Refused).map(|(path, _)| path)
}

/// What a route does at a corner it turns at without rounding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sharp {
    /// It cannot be laid: no swept tube turns there.
    Refused,
    /// Its line turns there, to be measured and drawn.
    Kept,
}

/// The route [`laid_arcs`] lays, and how far along it (mm) each anchor of `pose` lies: one the
/// route rounds past at the middle of its arc.
pub fn laid_stations(pose: &[Vec3], corners: &[(usize, f64)], sharp: Sharp) -> Result<(Vec<shape::PathSpan>, Vec<f64>), LaidError> {
    let (path, _) = laid_path(pose, corners, false, sharp)?;
    let (split, places) = laid_path(pose, corners, true, sharp)?;
    let mut starts = vec![0.0];
    let mut at = 0.0;
    for span in &split {
        at += span.length().ok_or(LaidError::Invalid)?;
        starts.push(at);
    }
    let start = |i: usize| starts.get(i).copied().ok_or(LaidError::Invalid);
    let stations = places.into_iter().map(|place| match place {
        AnchorPlace::Joint(i) => start(i),
        AnchorPlace::Arc(i) => Ok(0.5 * (start(i)? + start(i + 1)?)),
    });
    Ok((path, stations.collect::<Result<_, _>>()?))
}

/// Where an anchor lies on a path [`laid_path`] split at its anchors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorPlace {
    /// At the joint that starts this span (the path's span count: its end).
    Joint(usize),
    /// Rounded past along this arc span.
    Arc(usize),
}

/// [`laid_arcs`], with `split` a joint at every anchor the route passes straight through, and
/// where each anchor lies on the path (exact only with `split`; an anchor on its neighbour shares
/// its joint).
fn laid_path(pose: &[Vec3], corners: &[(usize, f64)], split: bool, sharp: Sharp) -> Result<(Vec<shape::PathSpan>, Vec<AnchorPlace>), LaidError> {
    if pose.len() < 2 || pose.iter().any(|p| !p.is_finite()) || (!corners.is_empty() && valid_corners(pose.len(), corners).is_none()) {
        return Err(LaidError::Invalid);
    }
    let (outcome, mut built) = if corners.is_empty() { (RoundedOutcome::Fits(0.0), Vec::new()) } else { rounded_pose(pose, corners, true) };
    if !matches!(outcome, RoundedOutcome::Fits(_)) {
        return Err(LaidError::Rounding(outcome));
    }
    built.resize_with(pose.len(), || None);
    let mut out = Vec::new();
    let mut places = vec![AnchorPlace::Joint(0)];
    let mut from = pose[0];
    let line_to = |out: &mut Vec<shape::PathSpan>, a: Vec3, b: Vec3| {
        if (b - a).len() > 0.0 {
            out.push(shape::PathSpan::Line { a, b });
        }
    };
    for i in 1..pose.len() - 1 {
        if let Some(arc) = built[i].take() {
            line_to(&mut out, from, arc.from);
            // The corner's arc: leaving where it meets the incoming span, along it, to where it meets
            // the outgoing one.
            // A turn too shallow for an arc comes back as a line: the anchor is then a joint, at
            // the line's start.
            let span = cad_geom::arc_fit::arc_leaving(arc.from, arc.along, arc.to);
            places.push(match span {
                shape::PathSpan::Arc { .. } => AnchorPlace::Arc(out.len()),
                _ => AnchorPlace::Joint(out.len()),
            });
            out.push(span);
            from = arc.to;
            continue;
        }
        // Not rounded: the route must pass straight on (or the anchor sit on a neighbour).
        let turn = angle_between((pose[i] - pose[i - 1]).into(), (pose[i + 1] - pose[i]).into(), EFF_ZERO_SQ);
        let turns = turn.is_some_and(|t| t > 1e-9);
        if turns && sharp == Sharp::Refused {
            return Err(LaidError::Sharp { corner: i });
        }
        if split || turns {
            line_to(&mut out, from, pose[i]);
            from = pose[i];
        }
        places.push(AnchorPlace::Joint(out.len()));
    }
    line_to(&mut out, from, pose[pose.len() - 1]);
    places.push(AnchorPlace::Joint(out.len()));
    if out.is_empty() {
        return Err(LaidError::Invalid);
    }
    Ok((out, places))
}

/// Why a flat cable cannot be laid along a route's anchors ([`laid_ribbon`]).
#[derive(Debug)]
pub enum RibbonLaidError {
    /// The route itself cannot be laid.
    Laid(LaidError),
    /// Nothing holds the ribbon's face: no anchor has a normal, and the route rounds no corner.
    Unheld,
    /// Anchor `anchor`'s normal runs along the route there.
    AlongPath { anchor: usize },
    /// Anchor `anchor` holds the face another way than a hold at the same place before it.
    Conflicting { anchor: usize },
}

/// A flat cable laid along the route through `pose` as [`laid_arcs`] lays it, split at every
/// anchor: `normals` holds the ribbon's face normal at the anchors that have one, and each
/// rounded corner holds its arc at one roll, flat on the bend where it has no normal
/// ([`cad_geom::ribbon`]).
pub fn laid_ribbon(pose: &[Vec3], corners: &[(usize, f64)], normals: &[Option<Vec3>]) -> Result<LaidRibbon, RibbonLaidError> {
    use cad_geom::ribbon::{Hold, RibbonRefused, lay};
    if normals.len() != pose.len() {
        return Err(RibbonLaidError::Laid(LaidError::Invalid));
    }
    let (path, places) = laid_path(pose, corners, true, Sharp::Refused).map_err(RibbonLaidError::Laid)?;
    let mut holds = Vec::new();
    let mut anchors = Vec::new();
    for (i, (place, normal)) in places.iter().zip(normals).enumerate() {
        let hold = match (*place, *normal) {
            (AnchorPlace::Arc(span), normal) => Hold::Arc { span, normal },
            (AnchorPlace::Joint(span), Some(normal)) => Hold::Joint { span, normal },
            (AnchorPlace::Joint(_), None) => continue,
        };
        holds.push(hold);
        anchors.push(i);
    }
    let lay = lay(&path, &holds).map_err(|e| match e {
        RibbonRefused::Unheld => RibbonLaidError::Unheld,
        RibbonRefused::AlongPath { hold } => RibbonLaidError::AlongPath { anchor: anchors.get(hold).copied().unwrap_or(0) },
        RibbonRefused::Conflicting { hold } => RibbonLaidError::Conflicting { anchor: anchors.get(hold).copied().unwrap_or(0) },
        RibbonRefused::Invalid => RibbonLaidError::Laid(LaidError::Invalid),
    })?;
    let arcs = places
        .iter()
        .enumerate()
        .filter_map(|(i, place)| match *place {
            AnchorPlace::Arc(span) => Some((span, i)),
            AnchorPlace::Joint(_) => None,
        })
        .collect();
    Ok(LaidRibbon { path, lay, holds: anchors, arcs })
}

/// A flat cable laid along a route's anchors ([`laid_ribbon`]).
pub struct LaidRibbon {
    /// The route's path, split at its anchors.
    pub path: Vec<shape::PathSpan>,
    /// The ribbon along it.
    pub lay: cad_geom::ribbon::Lay,
    /// The anchor of each hold, in the order the lay's twists name them.
    pub holds: Vec<usize>,
    /// Each arc's span and the corner's anchor.
    pub arcs: Vec<(usize, usize)>,
}

/// The corners a cable's body rounds along `pose` when it is given a corner radius: the route's
/// own rounded corners `own` (each its anchor and radius) as they are, and every other interior
/// anchor the route turns at rounded at `radius`, or smaller where that arc would take more of a
/// span than it may: the whole of a span whose other end is a hard end or a straight anchor,
/// what a corner of the route's own leaves of it, and of a span between two such corners what
/// the other leaves; where both want more than the span holds, the one that wants less than half
/// keeps it and the other takes the rest, or each takes half. Returns every corner to round, in
/// the route's order, and those rounded smaller than `radius`, each with the radius it took. A
/// fold-back, or a span the route's own corners already overfill, keeps `radius`, for
/// [`laid_arcs`] to refuse with its reason. `None` for a radius that is not finite and above 0.
#[allow(clippy::type_complexity)]
pub fn body_corners(pose: &[Vec3], own: &[(usize, f64)], radius: f64) -> Option<(Vec<(usize, f64)>, Vec<(usize, f64)>)> {
    if !radius.is_finite() || radius <= 0.0 || pose.iter().any(|p| !p.is_finite()) {
        return None;
    }
    let interior = 1..pose.len().saturating_sub(1);
    let own_radius = |i: usize| own.iter().find(|&&(c, _)| c == i).map(|&(_, r)| r);
    // What a rounded corner at interior anchor `i` takes off each span per mm of its radius.
    let setback_per_radius = |i: usize| cad_geom::arc_fit::corner_setback(pose[i - 1], pose[i], pose[i + 1]);
    // The corners this rounds, by anchor, with their setback per mm of radius.
    let added: Vec<(usize, f64)> =
        interior.clone().filter(|&i| own_radius(i).is_none()).filter_map(|i| setback_per_radius(i).map(|k| (i, k))).collect();
    let is_added = |i: usize| added.iter().any(|&(c, _)| c == i);
    // The straight of the span from corner `i` to its neighbour `other`, short of the whole by a
    // millionth so the arcs' meeting point is never one the span check cannot settle.
    let room = |i: usize, other: usize| (pose[other] - pose[i]).len() * (1.0 - 1e-6);
    // What corner `i` wants off its spans: its radius's setback, as far as the spans to a hard
    // end, a straight anchor or a corner of the route's own hold it.
    let wanted = |i: usize, k: f64| {
        [i - 1, i + 1].into_iter().filter(|&other| !is_added(other)).fold(radius * k, |want, other| {
            let taken = match own_radius(other) {
                Some(r) if interior.contains(&other) => r * setback_per_radius(other).filter(|k| k.is_finite()).unwrap_or(0.0),
                _ => 0.0,
            };
            want.min(room(i, other) - taken)
        })
    };
    let wants: Vec<f64> = added.iter().map(|&(i, k)| wanted(i, k)).collect();
    let want_of = |i: usize| added.iter().position(|&(c, _)| c == i).map(|at| wants[at]);
    let mut corners = own.to_vec();
    let mut smaller = Vec::new();
    for (&(i, k), &want) in added.iter().zip(&wants) {
        // A span shared with another such corner: what that one leaves of it.
        let setback = [i - 1, i + 1].into_iter().fold(want, |setback, other| match want_of(other) {
            Some(theirs) => {
                let room = room(i, other);
                let share = if want + theirs <= room || want <= room / 2.0 {
                    want
                } else if theirs <= room / 2.0 {
                    room - theirs
                } else {
                    room / 2.0
                };
                setback.min(share)
            }
            None => setback,
        });
        let fit = setback / k;
        let r = if fit > 0.0 && fit < radius { fit } else { radius };
        if r < radius {
            smaller.push((i, r));
        }
        corners.push((i, r));
    }
    corners.sort_by_key(|&(i, _)| i);
    Some((corners, smaller))
}
/// The depth of a circular arc with chord `d` and arc length `length`. With a vanishing chord
/// the arc tends to a circle, and its depth tends to the diameter.
fn loop_depth(d: f64, length: f64) -> f64 {
    if d < 1e-9 || length / d > 1e9 {
        return length / PI;
    }
    // theta / sin(theta) grows from 1 to infinity on (0, pi): bisect it to length / d.
    let want = length / d;
    let (mut lo, mut hi) = (1e-9, PI - 1e-9);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if mid / mid.det_sin() < want {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let theta = 0.5 * (lo + hi);
    (d / (2.0 * theta.det_sin())) * (1.0 - theta.det_cos())
}

/// The radial shortfall of an inscribed cross-section polygon with `sides >= 3`.
pub fn tube_chord_error(radius: f64, sides: usize) -> f64 {
    radius * (1.0 - (PI / sides as f64).det_cos())
}

/// The tube of `radius` around `route`, with `sides` to its cross-section polygon, as triangle
/// buffers in the route's coordinates: a prism along each span, with caps over the anchors.
/// The polygon sits inside the round surface by its chord, `radius * (1 - cos(pi / sides))`,
/// which a caller measuring distances takes off again; a bend's outside is chorded across,
/// short of a round cable's reach at the bend. Winding is not read: distance queries do not
/// see it. A span of no length adds nothing; the caps of its neighbours cover the anchor.
///
/// # Errors
///
/// A message for a `radius` that is not finite and above 0, or `sides` outside 3…256.
pub fn tube(route: &[Vec3], radius: f64, sides: usize) -> Result<(Vec<Vec3>, Vec<[u32; 3]>), String> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err(format!("route tube: radius {radius}"));
    }
    if !(3..=256).contains(&sides) {
        return Err(format!("route tube: {sides} sides"));
    }
    let mut positions = Vec::new();
    let mut triangles = Vec::new();
    for pair in route.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let along = b - a;
        let span = along.len();
        if span < 1e-9 {
            continue;
        }
        let axis = along / span;
        // Any direction across the axis completes its frame.
        let across = if axis.z.abs() < 0.9 { Vec3::Z } else { Vec3::X };
        let side = axis.cross(across);
        let width = side.len();
        if width < 1e-9 {
            continue;
        }
        let u = side / width;
        let v = axis.cross(u);
        let ring = |centre: Vec3, positions: &mut Vec<Vec3>| {
            for k in 0..sides {
                let angle = 2.0 * PI * k as f64 / sides as f64;
                let (c, s) = (radius * angle.det_cos(), radius * angle.det_sin());
                positions.push(centre + u * c + v * s);
            }
        };
        let base = positions.len() as u32;
        ring(a, &mut positions);
        ring(b, &mut positions);
        for k in 0..sides {
            let next = (k + 1) % sides;
            let (ra, rb) = (base + k as u32, base + sides as u32 + k as u32);
            let (na, nb) = (base + next as u32, base + sides as u32 + next as u32);
            triangles.push([ra, rb, nb]);
            triangles.push([ra, nb, na]);
        }
        positions.push(a);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + k as u32, base + ((k + 1) % sides) as u32]);
        }
        positions.push(b);
        let cap = positions.len() as u32 - 1;
        for k in 0..sides {
            triangles.push([cap, base + sides as u32 + ((k + 1) % sides) as u32, base + sides as u32 + k as u32]);
        }
    }
    Ok((positions, triangles))
}

#[cfg(test)]
mod tests {
    use super::{PI, RoundedOutcome, Unresolved, Unrounded, Vec3, centreline, measure, rounded, tube};
    use solidcraft_math::Vec3Geom;

    #[test]
    fn equal_poses_keep_the_extrema_and_slack_tie_order() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 2.0, 0.0)]; 2];
        // A diameter of 2 mm takes a semicircle of length pi, so cut_length = 2 + pi
        // leaves enough cable for a 1 mm deep arc on either span at either pose.
        let got = measure(&poses, &[None, Some(2.0), None], Some(2.0 + PI)).unwrap();
        assert_eq!(got.lengths_mm, [4.0, 4.0]);
        assert_eq!((got.shortest_sample, got.longest_sample), (0, 1));
        let bend = &got.turns[0];
        assert_eq!((bend.anchor, bend.at_sample, bend.max_deg), (1, 0, 90.0));
        assert!((bend.arc_mm.unwrap() - PI).abs() < 1e-12);
        assert!((bend.bulge_mm.unwrap() - (2.0 - 2.0_f64.sqrt())).abs() < 1e-12);
        let slack = got.slack_loop.unwrap();
        assert_eq!((slack.span, slack.at_sample), (0, 0));
        assert!((slack.depth_mm - 1.0).abs() < 1e-12);
    }

    /// One span of four sides: two rings and two cap centres, four side quads and two cap
    /// fans; every ring vertex sits on its end's circle.
    #[test]
    fn one_span_makes_two_rings_and_two_caps() {
        let (positions, triangles) = tube(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 4).unwrap();
        assert_eq!(positions.len(), 2 * 4 + 2);
        assert_eq!(triangles.len(), 4 * 4);
        for v in &positions[..4] {
            assert!((v.len() - 2.0).abs() < 1e-12, "{v:?}");
        }
    }

    /// A span of no length adds nothing: its neighbours' caps cover the anchor.
    #[test]
    fn a_span_of_no_length_adds_nothing() {
        let with = tube(&[Vec3::ZERO, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 8).unwrap();
        let without = tube(&[Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)], 2.0, 8).unwrap();
        assert_eq!(with.0.len(), without.0.len());
        assert_eq!(with.1.len(), without.1.len());
    }

    #[test]
    fn a_bad_radius_or_side_count_is_refused() {
        assert!(tube(&[Vec3::ZERO, Vec3::X], 0.0, 8).is_err());
        assert!(tube(&[Vec3::ZERO, Vec3::X], 2.0, 2).is_err());
    }

    /// A right angle rounded at R5: each span keeps 10 − 5 mm of straight and the arc adds
    /// 5π/2, so the centreline is 10 + 5π/2 long.
    #[test]
    fn a_right_angle_rounds_to_its_arc_and_straights() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)]; 2];
        for sample in &rounded(&poses, &[(1, 5.0)]).unwrap() {
            let RoundedOutcome::Fits(length) = &sample.outcome else {
                panic!("the arc fits on both spans: {:?}", sample.outcome);
            };
            assert!((*length - (10.0 + 5.0 * PI / 2.0)).abs() < 1e-12);
        }
    }

    /// Two right-angle bends share the middle span: at R4 each takes 4 mm of straight off
    /// each span it joins, so the shared span must hold 8 mm. At 7 mm the route is short by
    /// 1 mm; at 8 the arcs would join tangentially with no straight between them, which the
    /// numbers cannot settle, so it reads unresolved rather than fitted; at 9 one straight
    /// mm remains. The two bends lie in different planes.
    #[test]
    fn two_bends_share_the_straight_between_them() {
        enum Expected {
            Short,
            Unresolved,
            Fits(f64),
        }
        for (shared, expected) in [(7.0, Expected::Short), (8.0, Expected::Unresolved), (9.0, Expected::Fits(13.0 + 4.0 * PI))] {
            let poses = vec![vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, shared, 0.0), Vec3::new(10.0, shared, 10.0),]; 2];
            for sample in &rounded(&poses, &[(1, 4.0), (2, 4.0)]).unwrap() {
                match &sample.outcome {
                    RoundedOutcome::Fits(length) => {
                        let Expected::Fits(expected) = expected else {
                            panic!("the shared span of {shared} mm does not fit: {length}");
                        };
                        assert!((*length - expected).abs() < 1e-12);
                    }
                    RoundedOutcome::Short { span, deficit_mm } => {
                        assert!(matches!(expected, Expected::Short), "the shared span of {shared} mm fits");
                        assert_eq!(*span, 1);
                        assert!((*deficit_mm - 1.0).abs() < 1e-12);
                    }
                    RoundedOutcome::UnresolvedSpan { span, within_mm } => {
                        assert!(matches!(expected, Expected::Unresolved), "the shared span of {shared} mm is settled");
                        assert_eq!(*span, 1);
                        assert!(*within_mm > 0.0 && *within_mm < 1e-9);
                    }
                    other => panic!("unexpected outcome: {other:?}"),
                }
            }
        }
    }

    /// A corner without a radius of its own stays on the path: only the R5 corner's arc
    /// replaces its corner, and the hard corner's span keeps its whole length on the end no
    /// arc takes from. The straights are 5 + 5 + 10 with the arc: 20 + 5π/2.
    #[test]
    fn a_hard_corner_is_not_rounded() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(20.0, 10.0, 0.0),]; 2];
        for sample in &rounded(&poses, &[(1, 5.0)]).unwrap() {
            let RoundedOutcome::Fits(length) = &sample.outcome else {
                panic!("the one arc fits on its spans: {:?}", sample.outcome);
            };
            assert!((*length - (20.0 + 5.0 * PI / 2.0)).abs() < 1e-12);
        }
    }

    /// Each pose is judged on its own spans: the pose with the larger turn fits (its shorter
    /// leg is 10 mm), and the pose with the smaller turn does not (its outgoing leg is 1 mm,
    /// shorter than the 5/3 mm the arc takes off it).
    #[test]
    fn each_pose_is_judged_on_its_own_spans() {
        let poses = vec![
            vec![Vec3::new(-10.6, -10.8, 0.0), Vec3::new(-10.6, -0.8, 0.0), Vec3::new(0.0, 10.0, 0.0)],
            vec![Vec3::new(-10.6, -10.8, 0.0), Vec3::new(-10.6, -0.8, 0.0), Vec3::new(-10.0, 0.0, 0.0)],
        ];
        let got = rounded(&poses, &[(1, 5.0)]).unwrap();
        assert!(matches!(got[0].outcome, RoundedOutcome::Fits(_)), "{:?}", got[0].outcome);
        match &got[1].outcome {
            RoundedOutcome::Short { span, deficit_mm } => {
                assert_eq!(*span, 1);
                assert!((*deficit_mm - 2.0 / 3.0).abs() < 1e-9);
            }
            other => panic!("the outgoing leg is short: {other:?}"),
        }
    }

    /// A corner the route folds straight back through cannot be rounded, and nor can one
    /// whose anchor sits on its neighbour.
    #[test]
    fn a_fold_back_or_coincident_corner_cannot_be_rounded() {
        let fold = vec![vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO]];
        assert!(matches!(rounded(&fold, &[(1, 5.0)]).unwrap()[0].outcome, RoundedOutcome::Unrounded { reason: Unrounded::FoldBack, .. }));
        let coincident = vec![vec![Vec3::ZERO, Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)]];
        assert!(matches!(rounded(&coincident, &[(1, 5.0)]).unwrap()[0].outcome, RoundedOutcome::Unrounded { reason: Unrounded::Coincident, .. }));
    }

    /// A turn too close to a fold-back for the numbers to read — the second leg runs back
    /// over the first to within a coordinate's last bit — is reported unresolved, not
    /// fitted: whether a rounding fits it is beyond what the numbers can say.
    #[test]
    fn a_reversal_the_numbers_cannot_read_is_unresolved() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(3.0, 4.0, 0.0), Vec3::new(0.0, 4.440892098500626e-16, 0.0)]];
        assert!(matches!(
            rounded(&poses, &[(1, 1.3722356584366935e-16)]).unwrap()[0].outcome,
            RoundedOutcome::UnresolvedCorner { reason: Unresolved::Reversal, .. }
        ));
    }

    /// A turn so close to a fold-back that its sine is only partly numbers: the setback
    /// divides by that sine, so its own rounding error grows past the span's tolerance, and
    /// the span reads unresolved instead of fitting. The exact setback here is 0.014 mm
    /// longer than the span; the computed one falls 162 mm short of it.
    #[test]
    fn a_near_reversal_magnifying_rounding_reads_unresolved() {
        let n = 1000013.0;
        let poses = vec![vec![Vec3::new(-n, 1.0 - n, 0.0), Vec3::ZERO, Vec3::new(-n - 1.0, -n, 0.0)]];
        let l = (n * n + (n - 1.0) * (n - 1.0)).sqrt();
        let r = l * (1.0 + 1e-8) / ((4.0 * n * n * n * n + 1.0).sqrt() + 2.0 * n * n);
        match &rounded(&poses, &[(1, r)]).unwrap()[0].outcome {
            RoundedOutcome::UnresolvedSpan { span, within_mm } => {
                // Either of the corner's spans: both carry its magnified error, and the
                // reply names the one the numbers settle least.
                assert!(*span == 0 || *span == 1);
                assert!(*within_mm > 100.0);
            }
            other => panic!("the setback's error is past the span's tolerance: {other:?}"),
        }
    }

    /// A span the next float below what two R4 right angles share — short by less than the
    /// numbers settle — is reported unresolved with the tolerance they settle it at, not as
    /// a fit and not as a refusal.
    #[test]
    fn a_span_short_by_less_than_the_numbers_settle_is_unresolved() {
        let shared = 8.0_f64.next_down();
        let poses = vec![vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, shared, 0.0), Vec3::new(10.0, shared, 10.0)]];
        match &rounded(&poses, &[(1, 4.0), (2, 4.0)]).unwrap()[0].outcome {
            RoundedOutcome::UnresolvedSpan { span, within_mm } => {
                assert_eq!(*span, 1);
                assert!(*within_mm > 0.0 && *within_mm < 1e-9);
            }
            other => panic!("the shortfall is below the numbers' resolution: {other:?}"),
        }
    }

    /// A reserve the arithmetic rounds across zero reads unresolved too: the exact setback
    /// of this route is 1.94e−16 mm longer than its first span, and the computed reserve
    /// comes out positive all the same.
    #[test]
    fn a_reserve_rounded_across_zero_reads_unresolved() {
        let poses = vec![vec![Vec3::new(-14.25390529679106, 0.0, 0.0), Vec3::ZERO, Vec3::new(-15.0, 12.0, 0.0)]];
        match &rounded(&poses, &[(1, 5.0)]).unwrap()[0].outcome {
            RoundedOutcome::UnresolvedSpan { span, within_mm } => {
                assert_eq!(*span, 0);
                assert!(*within_mm > 0.0 && *within_mm < 1e-9);
            }
            other => panic!("the reserve is within the numbers' tolerance either way: {other:?}"),
        }
    }

    /// Legs too small for their cross product's square to hold — 1e−90 mm long, at a right
    /// angle — still read as a turn from their unit directions: the bend does not fit the
    /// spans, instead of vanishing into the underflow.
    #[test]
    fn a_turn_below_the_cross_products_square_still_reads() {
        let poses = vec![vec![Vec3::ZERO, Vec3::new(1e-90, 0.0, 0.0), Vec3::new(1e-90, 1e-90, 0.0)]];
        match &rounded(&poses, &[(1, 5.0)]).unwrap()[0].outcome {
            RoundedOutcome::Short { span, deficit_mm } => {
                assert_eq!(*span, 0);
                assert!((*deficit_mm - 5.0).abs() < 1e-6);
            }
            other => panic!("the 5 mm setback does not fit a 1e-90 mm span: {other:?}"),
        }
    }

    /// A leg of 1e−10 mm reads as a span beside points of 1e−10 mm, and a bend of 1e−12 mm
    /// fits on it; beside points of 1e7 mm the same leg lives in the placement's last bits,
    /// and the corner is reported unresolved rather than guessed.
    #[test]
    fn a_short_leg_reads_only_at_its_own_size() {
        let small = vec![vec![Vec3::ZERO, Vec3::new(1e-10, 0.0, 0.0), Vec3::new(1e-10, 1e-10, 0.0)]];
        assert!(matches!(rounded(&small, &[(1, 1e-12)]).unwrap()[0].outcome, RoundedOutcome::Fits(_)));
        let large = vec![vec![Vec3::new(1e7, 0.0, 0.0), Vec3::new(1e7, 1e-10, 0.0), Vec3::new(1e7, 1e-10, 1e-10)]];
        assert!(matches!(
            rounded(&large, &[(1, 1e-12)]).unwrap()[0].outcome,
            RoundedOutcome::UnresolvedCorner { reason: Unresolved::Coincident, .. }
        ));
    }

    /// The centreline of a fitted right angle: the straight to where the arc leaves the
    /// incoming span, the arc itself — its middle point at the arc's halfway, 8.5355,
    /// 1.4645 for an R5 quarter circle about (5, 5) — and the straight on to the end. The
    /// polyline's length is the rounded route's, 10 + 5π/2, within the chords' error.
    #[test]
    fn the_centreline_draws_the_arc_where_the_route_fits() {
        use solidcraft_math::Vec3Geom;
        let pose = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)];
        let line = centreline(&pose, &[(1, 5.0)], 16).unwrap();
        assert_eq!(line.first(), Some(&Vec3::ZERO));
        assert_eq!(line.last(), Some(&Vec3::new(10.0, 10.0, 0.0)));
        assert!((line[1].x - 5.0).abs() < 1e-9 && line[1].y.abs() < 1e-9, "{line:?}");
        let middle = line[1 + 8];
        assert!((middle.x - (5.0 + 5.0 / std::f64::consts::SQRT_2)).abs() < 1e-9, "{line:?}");
        assert!((middle.y - (5.0 - 5.0 / std::f64::consts::SQRT_2)).abs() < 1e-9, "{line:?}");
        // 16 chords of the quarter arc fall about 0.003 mm short of it.
        let length: f64 = line.windows(2).map(|w| w[1].dist(w[0])).sum();
        assert!((length - (10.0 + 5.0 * PI / 2.0)).abs() < 0.01, "{length}");
    }

    /// Where the arcs do not fit, or the pose cannot be read, there is no centreline: the
    /// caller draws the anchors' own polyline.
    #[test]
    fn the_centreline_is_none_where_the_route_does_not_fit() {
        let short = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 7.0, 0.0), Vec3::new(10.0, 7.0, 10.0)];
        assert!(centreline(&short, &[(1, 4.0), (2, 4.0)], 16).is_none());
        let fits = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 9.0, 0.0), Vec3::new(10.0, 9.0, 10.0)];
        assert!(centreline(&fits, &[(1, 4.0), (2, 4.0)], 16).is_some());
        let fold = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::ZERO];
        assert!(centreline(&fold, &[(1, 5.0)], 16).is_none());
        // A turn of no angle passes the anchor straight through.
        let straight = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)];
        let line = centreline(&straight, &[(1, 5.0)], 16).unwrap();
        assert_eq!(line, straight.to_vec());
    }

    /// The rounded route as exact pieces: a line to the arc, the R5 quarter circle about
    /// (5, 5, 0), a line on; anchors passed straight through join one line; a corner turned
    /// unrounded, or arcs that do not fit, are refused and named.
    #[test]
    fn the_route_lays_as_exact_lines_and_arcs() {
        use super::{LaidError, laid_arcs, shape::PathSpan};
        let pose = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0)];
        let pieces = laid_arcs(&pose, &[(1, 5.0)]).unwrap();
        assert_eq!(pieces.len(), 3, "{pieces:?}");
        assert_eq!(pieces[0], PathSpan::Line { a: Vec3::ZERO, b: Vec3::new(5.0, 0.0, 0.0) });
        let PathSpan::Arc { a, center, axis, angle } = pieces[1] else { panic!("{pieces:?}") };
        assert!(a.dist(Vec3::new(5.0, 0.0, 0.0)) < 1e-9 && center.dist(Vec3::new(5.0, 5.0, 0.0)) < 1e-9, "{pieces:?}");
        assert!(axis.dist(Vec3::new(0.0, 0.0, 1.0)) < 1e-9 && (angle - PI / 2.0).abs() < 1e-12, "{pieces:?}");
        let PathSpan::Line { a, b } = pieces[2] else { panic!("{pieces:?}") };
        assert!(a.dist(Vec3::new(10.0, 5.0, 0.0)) < 1e-9 && b == pose[2], "{pieces:?}");
        let straight = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)];
        assert_eq!(laid_arcs(&straight, &[]).unwrap(), vec![PathSpan::Line { a: Vec3::ZERO, b: straight[3] }]);
        assert!(matches!(laid_arcs(&pose, &[]), Err(LaidError::Sharp { corner: 1 })));
        let tight = [Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), Vec3::new(5.0, 5.0, 0.0)];
        assert!(matches!(laid_arcs(&tight, &[(1, 10.0)]), Err(LaidError::Rounding(RoundedOutcome::Short { .. }))));
        assert!(matches!(laid_arcs(&[Vec3::ZERO], &[]), Err(LaidError::Invalid)));
    }

    /// Each anchor's station: one the route rounds past is at the middle of its arc, and the last at
    /// the end. A corner not rounded is refused for a tube and kept for a line to measure.
    #[test]
    fn the_stations_of_a_laid_route_are_its_anchors() {
        use super::{LaidError, Sharp, laid_stations};
        let pose = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0), Vec3::new(100.0, 100.0, 0.0)];
        let (_, at) = laid_stations(&pose, &[(1, 10.0)], Sharp::Refused).unwrap();
        let whole = 180.0 + 5.0 * PI;
        assert_eq!(at.len(), 3);
        assert!(at[0] == 0.0 && (at[1] - 0.5 * whole).abs() < 1e-9 && (at[2] - whole).abs() < 1e-9, "{at:?}");
        assert!(matches!(laid_stations(&pose, &[], Sharp::Refused), Err(LaidError::Sharp { corner: 1 })));
        let (path, at) = laid_stations(&pose, &[], Sharp::Kept).unwrap();
        assert_eq!((path.len(), at), (2, vec![0.0, 100.0, 200.0]));
    }

    /// A body's corner radius rounds every corner the route leaves sharp, at the radius where it
    /// fits and smaller where it does not: a right angle's arc takes its radius off each span
    /// (tan 45° = 1), so two right angles 4 mm apart take 2 mm each of that span, and a corner
    /// beside one the route rounds at R3 takes the 7 mm that leaves of a 10 mm span. Anchors the
    /// route passes straight through are not corners; a fold-back keeps the radius, for the
    /// laying to refuse.
    #[test]
    fn a_body_corner_radius_rounds_the_sharp_corners_to_fit() {
        use super::{LaidError, body_corners, laid_arcs};
        let zigzag = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 4.0, 0.0), Vec3::new(20.0, 4.0, 0.0)];
        let (corners, smaller) = body_corners(&zigzag, &[], 5.0).unwrap();
        assert_eq!(corners.iter().map(|&(i, _)| i).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(smaller, corners);
        assert!(corners.iter().all(|&(_, r)| (r - 2.0).abs() < 1e-5 && r < 2.0), "{corners:?}");
        assert!(laid_arcs(&zigzag, &corners).is_ok());
        // Wide enough everywhere: every corner at the radius, none smaller.
        let (corners, smaller) = body_corners(&zigzag, &[], 1.5).unwrap();
        assert_eq!((corners, smaller.len()), (vec![(1, 1.5), (2, 1.5)], 0));
        // Beside a corner the route rounds itself, which keeps its radius.
        let step = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(20.0, 10.0, 0.0)];
        let (corners, smaller) = body_corners(&step, &[(1, 3.0)], 8.0).unwrap();
        assert_eq!(corners[0], (1, 3.0));
        assert!(corners[1].0 == 2 && (corners[1].1 - 7.0).abs() < 1e-4, "{corners:?}");
        assert_eq!(smaller, vec![corners[1]]);
        assert!(laid_arcs(&step, &corners).is_ok());
        // A corner held to 2 mm by its 2 mm outer span leaves the rest of the 10 mm span to its
        // neighbour, which keeps R7 instead of half the span; at R8 the two would meet with no
        // straight between, so that one takes what the first leaves, just under 8 mm.
        let hook = [Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 10.0, 0.0), Vec3::new(24.0, 10.0, 0.0)];
        let (corners, smaller) = body_corners(&hook, &[], 7.0).unwrap();
        assert!(corners[0].0 == 1 && (corners[0].1 - 2.0).abs() < 1e-4, "{corners:?}");
        assert_eq!(corners[1], (2, 7.0));
        assert_eq!(smaller, vec![corners[0]]);
        assert!(laid_arcs(&hook, &corners).is_ok());
        let (corners, smaller) = body_corners(&hook, &[], 8.0).unwrap();
        assert!(corners[1].0 == 2 && corners[1].1 < 8.0 && corners[1].1 > 8.0 - 1e-4, "{corners:?}");
        assert_eq!(smaller.len(), 2);
        assert!(laid_arcs(&hook, &corners).is_ok());
        // A straight anchor is passed through; a fold-back is refused when laid.
        let straight = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0)];
        assert_eq!(body_corners(&straight, &[], 5.0).unwrap().0, vec![]);
        let fold = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0)];
        let (corners, _) = body_corners(&fold, &[], 5.0).unwrap();
        assert_eq!(corners, vec![(1, 5.0)]);
        assert!(matches!(laid_arcs(&fold, &corners), Err(LaidError::Rounding(RoundedOutcome::Unrounded { reason: Unrounded::FoldBack, .. }))));
        assert!(body_corners(&zigzag, &[], 0.0).is_none() && body_corners(&zigzag, &[], f64::NAN).is_none());
    }

    /// A rounded corner turned too little for an arc is laid as a line, and a flat cable across it
    /// holds its face at that joint instead of refusing an arc hold on a line.
    #[test]
    fn a_ribbon_lays_across_a_corner_too_shallow_for_an_arc() {
        let pose = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 1e-8, 0.0)];
        let z = Some(Vec3::new(0.0, 0.0, 1.0));
        let laid = super::laid_ribbon(&pose, &[(1, 1000.0)], &[z, None, z]).unwrap();
        assert!(laid.arcs.is_empty() && laid.lay.bends.is_empty(), "{:?}", laid.path);
        assert!(!laid.lay.twisted());
    }

    #[test]
    fn the_centreline_refuses_unvalidated_inputs() {
        let pose = [Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0)];
        assert!(centreline(&[], &[], 16).is_none());
        for corner in [0, 2, usize::MAX] {
            assert!(centreline(&pose, &[(corner, 0.5)], 16).is_none());
        }
        assert!(centreline(&pose, &[(1, 0.5), (1, 0.25)], 16).is_none());
        assert!(centreline(&pose, &[(1, f64::NAN)], 16).is_none());
        assert!(centreline(&pose, &[(1, 0.5)], usize::MAX).is_none());
    }

    /// The shapes the caller must have refused: no poses, one anchor, a pose of another
    /// length, a corner that is not an interior anchor, a repeated corner, or a radius that
    /// is not finite and above 0.
    #[test]
    fn shapes_the_caller_refuses_come_back_empty() {
        assert!(rounded(&[], &[(1, 1.0)]).is_none());
        assert!(rounded(&[vec![Vec3::ZERO]], &[]).is_none());
        let uneven = vec![vec![Vec3::ZERO, Vec3::X], vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0)]];
        assert!(rounded(&uneven, &[]).is_none());
        let two = vec![vec![Vec3::ZERO, Vec3::X]; 2];
        assert!(rounded(&two, &[(0, 1.0)]).is_none());
        assert!(rounded(&two, &[(1, 1.0)]).is_none());
        let three = vec![vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0)]; 2];
        assert!(rounded(&three, &[(usize::MAX, 1.0)]).is_none());
        assert!(rounded(&three, &[(1, 1.0), (1, 2.0)]).is_none());
        assert!(rounded(&three, &[(1, 0.0)]).is_none());
        assert!(rounded(&three, &[(1, f64::NAN)]).is_none());
    }

    #[test]
    fn prefix_length_matches_straight_and_rounded_subpaths() {
        let straight = [Vec3::ZERO, Vec3::new(120.0, 0.0, 0.0), Vec3::new(200.0, 0.0, 0.0)];
        assert_eq!(super::prefix_length(&straight, &[], 0), Some(0.0));
        assert_eq!(super::prefix_length(&straight, &[], 1), Some(120.0));
        assert_eq!(super::prefix_length(&straight, &[], 2), Some(200.0));
        assert_eq!(super::prefix_length(&straight, &[], 3), None);

        // L-bend with R5 rounded corner at anchor 1, then a straight leg to anchor 3.
        let bent = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 0.0), Vec3::new(10.0, 30.0, 0.0)];
        let corners = [(1, 5.0)];
        // The route rounds past anchor 1, so no length along it ends there.
        assert_eq!(super::prefix_length(&bent, &corners, 1), None);
        // Up to anchor 2: 5 mm straight + 5*pi/2 arc + 15 mm straight = 20 + 5*pi/2.
        let to_2 = super::prefix_length(&bent, &corners, 2).unwrap();
        assert!((to_2 - (20.0 + 5.0 * PI / 2.0)).abs() < 1e-12, "{to_2}");
        // Up to anchor 3 (full length): 30 + 5*pi/2.
        let full = super::prefix_length(&bent, &corners, 3).unwrap();
        assert!((full - (30.0 + 5.0 * PI / 2.0)).abs() < 1e-12, "{full}");
    }

    /// A junction's box holds the overlap at the split and no more, whatever the angle and the
    /// two sizes; cables that do not part at the split have none.
    #[test]
    fn a_junction_box_holds_the_split_and_ends_where_the_cables_part() {
        use cad_geom::det::DetMath;
        let split = Vec3::new(50.0, 0.0, 0.0);
        let trunk = [Vec3::ZERO, Vec3::new(100.0, 0.0, 0.0)];
        let leaving = |deg: f64| {
            let a = deg.to_radians();
            [split, split + Vec3::new(a.det_cos(), a.det_sin(), 0.0) * 80.0]
        };
        // Square to a 4 mm trunk, a 2 mm branch: 3 mm of touching along each, within a step.
        let (min, max) = super::junction_box(&trunk, &leaving(90.0), 2.0, 1.0, split).unwrap();
        assert!(max.y >= 2.0 && max.y <= 2.0 + 1e-9, "the branch leaves the trunk's side: {max:?}");
        assert!(min.x <= 49.0 && min.x >= 49.0 - 1e-9 && max.x <= 51.0 + 1e-9, "{min:?} {max:?}");
        // At 20 degrees they part 3 / sin(20) = 8.8 mm along, further than either is wide.
        let (_, max) = super::junction_box(&trunk, &leaving(20.0), 2.0, 1.0, split).unwrap();
        assert!(max.x > 50.0 + 8.7 && max.x < 50.0 + 12.0, "{max:?}");
        // Two branches leaving one split are a junction as well.
        assert!(super::junction_box(&leaving(90.0), &leaving(45.0), 1.0, 1.0, split).is_some());
        // Laid along the trunk or back inside it, never touching it there, or of no size: none.
        assert_eq!(super::junction_box(&trunk, &leaving(3.0), 2.0, 1.0, split), None);
        assert_eq!(super::junction_box(&trunk, &[split, Vec3::new(30.0, 0.0, 0.0)], 2.0, 1.0, split), None);
        assert_eq!(super::junction_box(&trunk, &[split, Vec3::new(40.0, 0.0, 0.0)], 2.0, 1.0, split), None);
        let off = [Vec3::new(50.0, 9.0, 0.0), Vec3::new(50.0, 80.0, 0.0)];
        assert_eq!(super::junction_box(&trunk, &off, 2.0, 1.0, split), None);
        assert_eq!(super::junction_box(&trunk, &leaving(90.0), 0.0, 0.0, split), None);
        // A branch that comes back through the trunk: the box stays at the split.
        let back = [split, Vec3::new(50.0, 30.0, 0.0), Vec3::new(80.0, 30.0, 0.0), Vec3::new(80.0, -30.0, 0.0)];
        let (_, max) = super::junction_box(&trunk, &back, 2.0, 1.0, split).unwrap();
        assert!(max.x < 60.0, "{max:?}");
    }
}
