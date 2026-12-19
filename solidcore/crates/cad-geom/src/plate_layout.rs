//! Planar layout maths for a plate laid over members meeting at a joint, in the plate's plane with
//! the joint point at the origin: its outline round the members' ends (straight or on one circle,
//! set back and with its corners cut), the half-plane clip of a boundary of lines and arcs, the
//! runs of that boundary on the members, the members' side edges under it, hole centre runs along
//! a member, the area on one member and a packer's pieces, and the crossings of members' lines and
//! the lines through a point (a frame's joints), a point on a hole's bore, the sections of the
//! tools that bevel the plate's edge along a run, and a run's points on a plane. SolidCraft's joint
//! plate layout (#21885) calls it and keeps the plate's choices: which members, rule values,
//! refusal text.
//!
//! A member's body is a [`Strip`]: a band of its width about a line, from its start out (both ways
//! for a member running through the joint). Every function takes plain values and returns a
//! value, an empty result or `None` on degenerate input (a direction that is zero or not finite,
//! an empty loop, a zero radius); none panics. Validation of the input is the caller's.
//!
//! The arithmetic is the plate code's it came from, operation for operation and in the same
//! order, so the results are bit-identical. It lays out at the tolerances it documents ([`EPS`],
//! [`PARALLEL`]), not only at proved bounds.
//!
//! References: I. Kåsa, "A circle fitting procedure and its error analysis", IEEE Trans. Instrum.
//! Meas. 25(1), 1976 (the least-squares circle of [`circle_fit`]).

use std::f64::consts::TAU;

use cad_values::{Loop2, Plane, Seg2, Vec2, Vec3};

use crate::det;
use crate::prelude::*;
use crate::vector::{triple_product, unit_ortho_vectors};

/// Distances (mm) this small are none: a point this close to a clipping line is on it, and a
/// piece of a segment this short is dropped.
pub const EPS: f64 = 1e-9;
/// Lines whose unit directions' cross product is under this are parallel.
pub const PARALLEL: f64 = 1e-9;

/// A member's body in the plate's plane: the band of `width` about the line `side` along the left
/// normal of the unit `dir`, starting `start` along `dir` (`None`: running both ways).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// Unit direction away from the joint.
    pub dir: Vec2,
    /// Signed offset of the band's centre line from the origin along the left normal of `dir`.
    pub side: f64,
    /// Width of the band.
    pub width: f64,
    /// Where the band begins along `dir`; `None` when it runs both ways.
    pub start: Option<f64>,
}

/// A member end the outline covers: its strip and how far the plate reaches along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arm {
    /// The member's body.
    pub strip: Strip,
    /// The plate corner's distance from the joint along the strip's direction.
    pub reach: f64,
}

/// How the corners of an outline are cut back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerCut {
    /// Cut-back c: each cut runs between the points `c / cos(θ/2)` along the outline either side of
    /// a corner of interior angle θ.
    pub cutback: f64,
    /// Widest interior angle (radians) a cut cuts.
    pub max_angle: f64,
    /// The most of the outline to the next cut corner either way that one cut takes.
    pub share: f64,
}

/// How a plate outline is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineShape {
    /// Covered gaps follow one circle through the corners, instead of straight edges.
    pub arc: bool,
    /// Set-back of the outside edges, inward.
    pub setback: f64,
    /// The corner cut, applied when its cut-back is positive.
    pub cut: CornerCut,
}

/// The limits an outline is drawn within.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineLimits {
    /// Farthest a corner may be from the joint: an open gap's edges meeting farther than this plus
    /// the widest member's width run straight instead.
    pub max_reach: f64,
    /// Farthest a corner may sit off the circle that arc edges follow.
    pub arc_tolerance: f64,
    /// A gap (radians) between neighbouring member ends at least this wide is open.
    pub open: f64,
    /// Closest (radians) two member ends may point around the joint.
    pub min_gap: f64,
}

/// Why [`plate_outline`] draws no outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineRefused {
    /// Two member ends point within [`OutlineLimits::min_gap`] of each other.
    MembersTooClose,
    /// What the members leave bounds no area.
    NoPlate,
}

/// A plate's outline and what was changed from what was asked.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateOutline {
    /// The boundary, counter-clockwise.
    pub boundary: Loop2,
    /// Arc edges were asked for, but the corners are not on one circle: straight edges instead.
    pub arc_refused: bool,
    /// A corner cut was limited by a short edge.
    pub cutback_limited: bool,
}

/// One member end around the joint: its angle in [0, 2π), its unit direction and its arm.
struct Ray {
    angle: f64,
    dir: Vec2,
    arm: Arm,
}

/// Where the line through `p` along `u` meets the line through `q` along `v`; `None` when they are
/// parallel (or not finite).
#[must_use]
pub fn lines_meet(p: Vec2, u: Vec2, q: Vec2, v: Vec2) -> Option<Vec2> {
    let d = u.cross(v);
    (d.abs() >= PARALLEL).then(|| p + u * ((q - p).cross(v) / d))
}

/// The angle of `p` about `c`.
#[must_use]
pub fn angle_about(c: Vec2, p: Vec2) -> f64 {
    det::atan2(p.y - c.y, p.x - c.x)
}

/// Kåsa's least-squares circle through `points`: its centre, its radius and the farthest any point
/// sits off it. `None` when the normal equations are singular for their scale (the points on one
/// line, fewer than three, or not finite).
#[must_use]
pub fn circle_fit(points: &[Vec2]) -> Option<(Vec2, f64, f64)> {
    // Fitted about the points' centroid, for conditioning.
    let n = points.iter().fold(0.0, |n, _| n + 1.0);
    let mean = points.iter().fold(Vec2::new(0.0, 0.0), |s, &p| s + p) * (1.0 / n);
    let (mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut sxz, mut syz, mut sz) = (0.0, 0.0, 0.0);
    for &q in points {
        let p = q - mean;
        let z = p.x * p.x + p.y * p.y;
        sx += p.x;
        sy += p.y;
        sxx += p.x * p.x;
        syy += p.y * p.y;
        sxy += p.x * p.y;
        sxz += p.x * z;
        syz += p.y * z;
        sz += z;
    }
    // x² + y² + D x + E y + F = 0, solved for D, E, F by Cramer's rule.
    let det = triple_product([sxx, sxy, sx], [sxy, syy, sy], [sx, sy, n]);
    // A NaN on either side refuses too.
    let floor = 1e-12 * det::powi(sxx + syy, 2) * n;
    if det.abs().partial_cmp(&floor) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let (bx, by, bz) = (-sxz, -syz, -sz);
    let d = triple_product([bx, sxy, sx], [by, syy, sy], [bz, sy, n]) / det;
    let e = triple_product([sxx, bx, sx], [sxy, by, sy], [sx, bz, n]) / det;
    let f = triple_product([sxx, sxy, bx], [sxy, syy, by], [sx, sy, bz]) / det;
    let r = (0.25 * (d * d + e * e) - f).max(0.0).sqrt();
    let c = mean + Vec2::new(-0.5 * d, -0.5 * e);
    let dev = points
        .iter()
        .map(|&p| ((p - c).length() - r).abs())
        .fold(0.0, f64::max);
    Some((c, r, dev))
}

/// `p` moved onto the circle about `c` of radius `r`: along the unit `dir`, to the crossing nearest
/// `p`, when given; radially otherwise. `None` when the line along `dir` misses it.
#[must_use]
pub fn onto_circle(c: Vec2, r: f64, p: Vec2, dir: Option<Vec2>) -> Option<Vec2> {
    let w = p - c;
    let Some(u) = dir else {
        let t = angle_about(c, p);
        return Some(c + Vec2::new(det::cos(t), det::sin(t)) * r);
    };
    // |w + t u| = r: t² + 2 b t + q = 0.
    let (b, q) = (w.dot(u), w.dot(w) - r * r);
    let disc = b * b - q;
    // Written so a NaN misses too.
    let root = (disc >= 0.0).then(|| disc.sqrt())?;
    // The root nearest 0 is q over the other, which has no cancellation.
    let far = -b - root.copysign(b);
    let t = if far.abs() > 0.0 { q / far } else { 0.0 };
    Some(p + u * t)
}

/// The length of `seg`, a line or an arc; any other segment is taken as its chord. Like
/// [`Seg2Geom::length`](crate::profile::Seg2Geom::length), but a line's length is the plate
/// code's `sqrt`, not `hypot`, so its layouts keep their bits.
#[must_use]
pub fn seg_length(seg: &Seg2) -> f64 {
    if let Seg2::Arc { radius, sweep, .. } = *seg {
        (radius * sweep).abs()
    } else {
        seg.start().distance(seg.end())
    }
}

/// The unit tangent of `seg`, a line or an arc, at its parameter `t`; not finite on a point. Any
/// other segment is taken as its chord. Unlike
/// [`Seg2Geom::start_tangent`](crate::profile::Seg2Geom::start_tangent), it takes any `t` and
/// keeps the plate code's rounding (`d / |d|`), so its layouts keep their bits.
#[must_use]
pub fn seg_tangent(seg: &Seg2, t: f64) -> Vec2 {
    let d = if let Seg2::Arc { start, sweep, .. } = *seg {
        let a = start + sweep * t;
        Vec2::new(-det::sin(a), det::cos(a)) * sweep
    } else {
        seg.end() - seg.start()
    };
    d / d.length()
}

/// The part of `seg`, a line or an arc, between its parameters `t0 < t1`. A line's ends are kept
/// exactly where the piece reaches them; any other segment comes back whole.
#[must_use]
pub(crate) fn seg_piece(seg: &Seg2, t0: f64, t1: f64) -> Seg2 {
    match *seg {
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center,
            radius,
            start: start + sweep * t0,
            sweep: sweep * (t1 - t0),
        },
        Seg2::Line { a, b } => Seg2::Line {
            a: if t0 > 0.0 { seg.point_at(t0) } else { a },
            b: if t1 < 1.0 { seg.point_at(t1) } else { b },
        },
        other => other,
    }
}

/// The parameters, ascending, where `seg` (a line or an arc) crosses the line through `origin`
/// across `normal` (unit: the side is measured along it as given), more than [`EPS`] along it from
/// both its ends. Any other segment is taken as its chord.
#[must_use]
pub(crate) fn line_crossings(seg: &Seg2, origin: Vec2, normal: Vec2) -> Vec<f64> {
    let side = |p: Vec2| (p - origin).dot(normal);
    let mut ts: Vec<f64> = if let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *seg
    {
        // The side of the arc's point at angle a is side(center) + radius cos(a - φ).
        let c = -side(center) / radius;
        let phi = det::atan2(normal.y, normal.x);
        let h = det::acos(c);
        // Written so a NaN finds none.
        if c.abs() < 1.0 {
            [phi - h, phi + h]
                .iter()
                .map(|&a| ((a - start) * sweep.signum()).rem_euclid(TAU) / sweep.abs())
                .collect()
        } else {
            Vec::new()
        }
    } else {
        let (fa, fb) = (side(seg.start()), side(seg.end()));
        if (fa < -EPS && fb > EPS) || (fa > EPS && fb < -EPS) {
            vec![fa / (fa - fb)]
        } else {
            Vec::new()
        }
    };
    let len = seg_length(seg);
    ts.retain(|&t| t * len > EPS && (1.0 - t) * len > EPS);
    ts.sort_by(f64::total_cmp);
    ts
}

/// The parameter ranges of `seg` cut at `ts` (inside (0, 1)), dropping any piece [`EPS`] long or
/// shorter (by [`seg_length`]).
#[must_use]
pub(crate) fn seg_cuts(seg: &Seg2, mut ts: Vec<f64>) -> Vec<(f64, f64)> {
    ts.sort_by(f64::total_cmp);
    let len = seg_length(seg);
    let starts = std::iter::once(0.0).chain(ts.iter().copied());
    let ends = ts.iter().copied().chain(std::iter::once(1.0));
    starts
        .zip(ends)
        .filter(|&(t0, t1)| (t1 - t0) * len > EPS)
        .collect()
}

/// The distance from `p` to `seg`, a line or an arc; any other segment is taken as its chord. Like
/// [`Seg2Geom::distance_to`](crate::profile::Seg2Geom::distance_to), but in closed form with the
/// plate code's rounding, so its layouts keep their bits.
#[must_use]
pub fn seg_distance(seg: &Seg2, p: Vec2) -> f64 {
    if let Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    } = *seg
    {
        let t = ((angle_about(center, p) - start) * sweep.signum()).rem_euclid(TAU);
        if t <= sweep.abs() {
            ((p - center).length() - radius).abs()
        } else {
            p.distance(seg.start()).min(p.distance(seg.end()))
        }
    } else {
        let (a, ab) = (seg.start(), seg.end() - seg.start());
        let l2 = ab.dot(ab);
        let t = if l2 > 0.0 {
            ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        p.distance(a + ab * t)
    }
}

/// The distance from `p` to the strip `s`: its width about its line, from its start out (both
/// ways when it has none).
#[must_use]
pub(crate) fn strip_distance(p: Vec2, s: &Strip) -> f64 {
    let along = p.dot(s.dir);
    let across = p.dot(s.dir.perp()) - s.side;
    let dt = s.start.map_or(0.0, |start| (start - along).max(0.0));
    let dp = (across.abs() - 0.5 * s.width).max(0.0);
    det::hypot(dt, dp)
}

/// The strip `s` as half-planes, each a point on its line and its outward unit normal: its two
/// side edges, and its start line when it has one. The strip is where `(p - point)·normal <= 0`
/// for all of them.
#[must_use]
pub(crate) fn strip_lines(s: &Strip) -> Vec<(Vec2, Vec2)> {
    let n = s.dir.perp();
    let mut lines = vec![
        (n * (s.side + 0.5 * s.width), n),
        (n * (s.side - 0.5 * s.width), -n),
    ];
    if let Some(start) = s.start {
        lines.push((s.dir * start, -s.dir));
    }
    lines
}

/// The point `along` the strip `s`'s direction from the origin and `across` its line.
#[must_use]
pub fn strip_point(s: &Strip, along: f64, across: f64) -> Vec2 {
    s.dir * along + s.dir.perp() * (s.side + across)
}

/// The part of `boundary` (lines and arcs) on the side of the line through `origin` that `normal`
/// (any length) points away from: where `(p - origin)·normal <= 0`. Lines and arcs are cut exactly
/// where they cross the line, and each run of kept pieces joins the next along the line. Empty when
/// what is left bounds no area: no more than [`EPS`] times its perimeter. A zero or NaN `normal`
/// has no side, and keeps the whole boundary.
///
/// A concave boundary whose kept side has two parts comes back as one loop of two lobes joined
/// along the line: its area is right, but the loop is not simple.
#[must_use]
pub fn clip_half_plane(boundary: &Loop2, origin: Vec2, normal: Vec2) -> Loop2 {
    let unit = normal / normal.length();
    let mut kept = Vec::new();
    for seg in &boundary.segs {
        let ts = line_crossings(seg, origin, unit);
        let starts = std::iter::once(0.0).chain(ts.iter().copied());
        let ends = ts.iter().copied().chain(std::iter::once(1.0));
        for (t0, t1) in starts.zip(ends) {
            // A piece is on one side, but an arc may touch the line at one point: three samples
            // put at least two off it.
            let side = [0.25, 0.5, 0.75]
                .iter()
                .map(|&f| (seg.point_at(t0 + (t1 - t0) * f) - origin).dot(unit))
                .fold(f64::NEG_INFINITY, f64::max);
            if side <= EPS {
                kept.push(seg_piece(seg, t0, t1));
            }
        }
    }
    let mut segs = Vec::new();
    for (s, next) in kept.iter().zip(kept.iter().cycle().skip(1)) {
        segs.push(*s);
        if s.end().distance(next.start()) > EPS {
            segs.push(Seg2::Line {
                a: s.end(),
                b: next.start(),
            });
        }
    }
    let clipped = Loop2 { segs };
    // Pieces left only along the line, or a sliver within EPS of it, bound no area.
    let area = clipped.signed_area();
    let perimeter: f64 = clipped.segs.iter().map(seg_length).sum();
    if !area.is_finite() || area.abs() <= EPS * perimeter {
        return Loop2::default();
    }
    clipped
}

/// `boundary` (lines and arcs, counter-clockwise) with its corners cut back, and whether a cut was
/// limited.
///
/// Every join of two segments is a corner; it is cut when it's convex with an interior angle θ of
/// at most `cut.max_angle`. The cut is a line between the points `cut.cutback / cos(θ/2)` along the
/// outline either side of it, limited to `cut.share` of the outline to the corners cut before and
/// after it.
#[must_use]
pub fn cut_corners(boundary: &Loop2, cut: &CornerCut) -> (Loop2, bool) {
    let segs = &boundary.segs;
    let lens: Vec<f64> = segs.iter().map(seg_length).collect();
    let per: f64 = lens.iter().sum();
    // Where each segment starts along the outline.
    let pos: Vec<f64> = lens
        .iter()
        .scan(0.0, |s, &l| {
            let p = *s;
            *s += l;
            Some(p)
        })
        .collect();
    let before = segs.iter().cycle().skip(segs.len().saturating_sub(1));
    let corners: Vec<(f64, f64)> = before
        .zip(segs)
        .zip(&pos)
        .filter_map(|((s0, s1), &p)| {
            let (u, v) = (seg_tangent(s0, 1.0), seg_tangent(s1, 0.0));
            let theta = det::acos((-u).dot(v).clamp(-1.0, 1.0));
            // Written so a NaN tangent cuts nothing.
            (u.cross(v) > PARALLEL && theta <= cut.max_angle).then_some((p, theta))
        })
        .collect();
    if corners.is_empty() {
        return (boundary.clone(), false);
    }
    let gap = |x: f64| if x > 0.0 { x } else { per };
    let mut limited = false;
    let prev = corners.iter().cycle().skip(corners.len().saturating_sub(1));
    let cuts: Vec<(f64, f64)> = corners
        .iter()
        .zip(prev)
        .zip(corners.iter().cycle().skip(1))
        .map(|((&(p, theta), &(pb, _)), &(pa, _))| {
            let back = gap((p - pb).rem_euclid(per));
            let fwd = gap((pa - p).rem_euclid(per));
            let lim = cut.share * back.min(fwd);
            let d = cut.cutback / det::cos(0.5 * theta);
            limited |= d > lim;
            let d = d.min(lim);
            (p - d, p + d)
        })
        .collect();
    let at = |s: f64| {
        let s = s.rem_euclid(per);
        segs.iter()
            .zip(&pos)
            .zip(&lens)
            .find(|&((_, &p), &l)| s < p + l)
            .map_or_else(
                || segs.last().map_or(Vec2::new(f64::NAN, f64::NAN), Seg2::end),
                |((seg, &p), &l)| seg.point_at((s - p) / l),
            )
    };
    let mut out = Vec::new();
    for (&(a, b), &(next, _)) in cuts.iter().zip(cuts.iter().cycle().skip(1)) {
        out.push(Seg2::Line { a: at(a), b: at(b) });
        // The outline from this cut to the next, in two passes for the wrap past its start.
        let s0 = b.rem_euclid(per);
        let s1 = s0 + (next - b).rem_euclid(per);
        for offset in [0.0, per] {
            for ((seg, &p), &l) in segs.iter().zip(&pos).zip(&lens) {
                let lo = p + offset;
                let (from, to) = (s0.max(lo), s1.min(lo + l));
                if to - from > EPS {
                    out.push(seg_piece(seg, (from - lo) / l, (to - lo) / l));
                }
            }
        }
    }
    (Loop2 { segs: out }, limited)
}

/// The member ends around the joint, one per arm with a start and two per arm running through,
/// sorted by angle.
fn rays(arms: &[Arm]) -> Vec<Ray> {
    let ray = |dir: Vec2, arm: Arm| {
        let angle = det::atan2(dir.y, dir.x).rem_euclid(TAU);
        Ray {
            angle: if angle < TAU { angle } else { 0.0 },
            dir,
            arm,
        }
    };
    let mut rays: Vec<Ray> = arms
        .iter()
        .flat_map(|&a| {
            std::iter::once(ray(a.strip.dir, a))
                .chain(a.strip.start.is_none().then(|| ray(-a.strip.dir, a)))
        })
        .collect();
    rays.sort_by(|a, b| a.angle.total_cmp(&b.angle));
    rays
}

/// The angle from each ray to the next, round past 2π back to the first; refuses rays closer than
/// `min_gap`.
fn spans(rays: &[Ray], min_gap: f64) -> Result<Vec<f64>, OutlineRefused> {
    let spans: Vec<f64> = rays
        .iter()
        .zip(rays.iter().cycle().skip(1))
        .map(|(a, b)| (b.angle - a.angle).rem_euclid(TAU))
        .collect();
    if spans.iter().any(|&s| s < min_gap) {
        return Err(OutlineRefused::MembersTooClose);
    }
    Ok(spans)
}

/// A ray's corner: at its reach along the ray, moved by the strip's `side` along the strip's own
/// left normal, and out to the strip's edge on an open side.
fn corner(r: &Ray, open_before: bool, open_after: bool) -> Vec2 {
    let s = &r.arm.strip;
    let base = r.dir * r.arm.reach + s.dir.perp() * s.side;
    let half = 0.5 * s.width;
    if open_before {
        base - r.dir.perp() * half
    } else if open_after {
        base + r.dir.perp() * half
    } else {
        base
    }
}

/// The circle arc edges follow: through two corners, centred where the members' lines through them
/// meet; through more, Kåsa's fit. `None` when a corner sits `tolerance` or more off it, or the
/// corners don't go once counter-clockwise round its centre (arcs between them would wind more
/// than a turn).
fn arc_circle(rays: &[Ray], corners: &[Vec2], tolerance: f64) -> Option<(Vec2, f64)> {
    let (c, r, dev) = match (rays, corners) {
        ([r0, r1], [a, b]) => {
            let c = lines_meet(*a, r0.dir, *b, r1.dir)?;
            let (ra, rb) = ((*a - c).length(), (*b - c).length());
            (c, ra, (ra - rb).abs())
        }
        _ => circle_fit(corners)?,
    };
    let turn: f64 = corners
        .iter()
        .zip(corners.iter().cycle().skip(1))
        .map(|(&a, &b)| (angle_about(c, b) - angle_about(c, a)).rem_euclid(TAU))
        .sum();
    // A NaN deviation or turn fails this too.
    (dev < tolerance && turn <= TAU + 1e-9).then_some((c, r))
}

/// The plate's outline round the arms at a joint.
///
/// Each arm's end is a ray from the joint, two for an arm running through it. The gap from one ray
/// to the next is covered when it's under `limits.open`, open otherwise. A ray's corner sits on the
/// strip's line where the plate covers both sides of it, and on its outside edge where the plate
/// stops at it. A covered gap is one straight edge, or with arc edges an arc of the one circle
/// through the corners: a corner the plate covers on both sides moves radially onto it, one on an
/// outside edge slides along that edge onto it. An open gap follows both strips' outside edges to
/// where they meet, or runs straight from corner to corner when the edges are parallel or meet more
/// than `limits.max_reach` plus the widest strip's width from the joint. Corners off one circle, or
/// an outside edge that misses it, keep straight edges and set `arc_refused`.
///
/// A set-back clips the outline by each open gap's two outside edges, moved inward by it. A
/// positive cut-back then cuts the corners ([`cut_corners`]), setting `cutback_limited` when a cut
/// was limited.
///
/// # Errors
///
/// [`OutlineRefused::MembersTooClose`] for two rays within `limits.min_gap` of each other, and
/// [`OutlineRefused::NoPlate`] when what is left bounds no area. It expects two rays or more: one
/// alone is within `min_gap` of itself (`MembersTooClose`), and none bound no area (`NoPlate`).
pub fn plate_outline(
    arms: &[Arm],
    shape: &OutlineShape,
    limits: &OutlineLimits,
) -> Result<PlateOutline, OutlineRefused> {
    let widest = arms.iter().map(|a| a.strip.width).fold(0.0, f64::max);
    let rays = rays(arms);
    let open: Vec<bool> = spans(&rays, limits.min_gap)?
        .iter()
        .map(|&s| s >= limits.open)
        .collect();
    let open_before = open.iter().cycle().skip(open.len().saturating_sub(1));
    // Each ray's open sides: before it and after it.
    let sides: Vec<(bool, bool)> = open_before.zip(&open).map(|(&b, &a)| (b, a)).collect();
    let mut corners: Vec<Vec2> = rays
        .iter()
        .zip(&sides)
        .map(|(r, &(before, after))| corner(r, before, after))
        .collect();
    let mut arc_refused = false;
    let circle = if shape.arc {
        let snapped = arc_circle(&rays, &corners, limits.arc_tolerance).and_then(|(c, radius)| {
            rays.iter()
                .zip(&corners)
                .zip(&sides)
                .map(|((ray, &p), &(b, a))| onto_circle(c, radius, p, (b || a).then_some(ray.dir)))
                .collect::<Option<Vec<Vec2>>>()
                .map(|moved| ((c, radius), moved))
        });
        if let Some((circle, moved)) = snapped {
            corners = moved;
            Some(circle)
        } else {
            arc_refused = true;
            None
        }
    } else {
        None
    };
    let mut segs = Vec::new();
    // Each open gap's outside edges: a point on each and its outward normal.
    let mut outside = Vec::new();
    let next = rays.iter().zip(&corners).cycle().skip(1);
    for (((r, &a), &is_open), (rn, &b)) in rays.iter().zip(&corners).zip(&open).zip(next) {
        match (is_open, circle) {
            (true, _) => {
                outside.push((a, r.dir.perp()));
                outside.push((b, -rn.dir.perp()));
                // Nearly parallel edges meet far away: no spike, a straight edge as if parallel.
                match lines_meet(a, r.dir, b, rn.dir)
                    .filter(|x| x.length() <= limits.max_reach + widest)
                {
                    Some(x) => {
                        segs.push(Seg2::Line { a, b: x });
                        segs.push(Seg2::Line { a: x, b });
                    }
                    None => segs.push(Seg2::Line { a, b }),
                }
            }
            (false, Some((center, radius))) => {
                let start = angle_about(center, a);
                segs.push(Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: (angle_about(center, b) - start).rem_euclid(TAU),
                });
            }
            (false, None) => segs.push(Seg2::Line { a, b }),
        }
    }
    let mut boundary = Loop2 { segs };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(area > 0)`: a NaN area is no plate either
    let no_plate = |l: &Loop2| !(l.signed_area() > 0.0);
    if no_plate(&boundary) {
        return Err(OutlineRefused::NoPlate);
    }
    if shape.setback > 0.0 {
        for (p, n) in outside {
            boundary = clip_half_plane(&boundary, p - n * shape.setback, n);
        }
    }
    let mut cutback_limited = false;
    if shape.cut.cutback > 0.0 {
        let (cut, limited) = cut_corners(&boundary, &shape.cut);
        boundary = cut;
        cutback_limited = limited;
    }
    if no_plate(&boundary) {
        return Err(OutlineRefused::NoPlate);
    }
    Ok(PlateOutline {
        boundary,
        arc_refused,
        cutback_limited,
    })
}

/// `boundary` cut where it crosses any strip's side edges or start line, each piece with the first
/// strip whose region holds its midpoint (within [`EPS`]), in boundary order.
#[must_use]
pub fn boundary_runs(strips: &[Strip], boundary: &Loop2) -> Vec<(Seg2, Option<usize>)> {
    let lines: Vec<(Vec2, Vec2)> = strips.iter().flat_map(strip_lines).collect();
    let mut pieces = Vec::new();
    for seg in &boundary.segs {
        let ts = lines
            .iter()
            .flat_map(|&(o, n)| line_crossings(seg, o, n))
            .collect();
        for (t0, t1) in seg_cuts(seg, ts) {
            let p = seg_piece(seg, t0, t1);
            let mid = seg.point_at(0.5 * (t0 + t1));
            let on = strips.iter().position(|q| strip_distance(mid, q) <= EPS);
            pieces.push((p, on));
        }
    }
    pieces
}

/// Each strip's side edges inside `boundary`, outside the other strips, and more than `clear` from
/// the boundary: per strip, its member index, each run and the run's length.
///
/// A strip's two side edges are taken over `±1.5 (reach + width)` along it when it has no start,
/// from its start to `1.5 (reach + width)` otherwise, `reaches` one per strip. Each is cut where it
/// crosses the boundary and the other strips' side edges and start lines, and a piece is kept when
/// its midpoint is inside the boundary, more than `clear` from it, and outside every other strip;
/// consecutive kept pieces join into one run. Runs are listed strip by strip, left side edge first,
/// each ascending along the strip.
#[must_use]
pub fn overhang_pieces(
    strips: &[Strip],
    reaches: &[f64],
    boundary: &Loop2,
    clear: f64,
) -> Vec<(usize, Seg2, f64)> {
    let mut out = Vec::new();
    for (mi, (m, &reach)) in strips.iter().zip(reaches).enumerate() {
        let n = m.dir.perp();
        let t1 = 1.5 * (reach + m.width);
        let t0 = m.start.unwrap_or(-t1);
        if t1 <= t0 {
            continue;
        }
        let others = || strips.iter().enumerate().filter(move |&(qi, _)| qi != mi);
        let lines: Vec<(Vec2, Vec2)> = others().flat_map(|(_, q)| strip_lines(q)).collect();
        for edge in [0.5, -0.5] {
            let off = n * (m.side + edge * m.width);
            let line = Seg2::Line {
                a: m.dir * t0 + off,
                b: m.dir * t1 + off,
            };
            let along = |p: Vec2| (p.dot(m.dir) - t0) / (t1 - t0);
            let mut ts: Vec<f64> = lines
                .iter()
                .flat_map(|&(o, nq)| line_crossings(&line, o, nq))
                .collect();
            for seg in &boundary.segs {
                ts.extend(
                    line_crossings(seg, off, n)
                        .iter()
                        .map(|&t| along(seg.point_at(t))),
                );
                // Corners on the line, which crossings leave out.
                let on_line = |p: &Vec2| (*p - off).dot(n).abs() <= EPS;
                ts.extend(
                    [seg.start(), seg.end()]
                        .iter()
                        .filter(|p| on_line(p))
                        .map(|&p| along(p)),
                );
            }
            ts.retain(|&t| t > 0.0 && t < 1.0);
            let mut runs = Vec::new();
            let mut cur: Option<(f64, f64)> = None;
            for (a, b) in seg_cuts(&line, ts) {
                let mid = line.point_at(0.5 * (a + b));
                let keep = boundary.contains(mid)
                    && boundary.segs.iter().all(|s| seg_distance(s, mid) > clear)
                    && others().all(|(_, q)| strip_distance(mid, q) > EPS);
                if keep {
                    cur = Some(cur.map_or((a, b), |(a0, _)| (a0, b)));
                } else {
                    runs.extend(cur.take());
                }
            }
            runs.extend(cur);
            out.extend(runs.into_iter().map(|(a, b)| {
                let seg = seg_piece(&line, a, b);
                (mi, seg, seg_length(&seg))
            }));
        }
    }
    out
}

/// Whether a hole centre `p` is inside `boundary`, at least `edge` from it and at least `clear`
/// from each of `others`, each with [`EPS`] slack: the test [`hole_runs`] samples with. `boundary`
/// is a simple loop; a self-crossing one is not refused and gives meaningless results.
#[must_use]
pub fn hole_point_valid(
    p: Vec2,
    boundary: &Loop2,
    edge: f64,
    others: &[Strip],
    clear: f64,
) -> bool {
    others.iter().all(|q| strip_distance(p, q) >= clear - EPS)
        && boundary
            .segs
            .iter()
            .all(|seg| seg_distance(seg, p) >= edge - EPS)
        && boundary.contains(p)
}

/// The runs `(lo, hi)` along the strip `s`, of hole centres `across` its line that pass
/// [`hole_point_valid`]. The line is sampled at `lo + i * step` for `i` in `0..samples`, and
/// consecutive valid samples join into runs, ascending. The caller bounds `samples`: each sample
/// tests every boundary segment and strip.
#[must_use]
pub fn hole_runs(
    s: &Strip,
    across: f64,
    lo: f64,
    step: f64,
    samples: usize,
    boundary: &Loop2,
    edge: f64,
    others: &[Strip],
    clear: f64,
) -> Vec<(f64, f64)> {
    let mut runs = Vec::new();
    let mut cur: Option<(f64, f64)> = None;
    for i in 0..samples {
        let along = lo + i as f64 * step;
        if hole_point_valid(strip_point(s, along, across), boundary, edge, others, clear) {
            cur = Some(cur.map_or((along, along), |(a, _)| (a, along)));
        } else if let Some(run) = cur.take() {
            runs.push(run);
        }
    }
    runs.extend(cur);
    runs
}

/// The part of `boundary` (expected counter-clockwise) lying on the strip `s`: clipped by its side
/// edges and its start line.
#[must_use]
pub fn strip_contact(boundary: &Loop2, s: &Strip) -> Loop2 {
    strip_lines(s)
        .iter()
        .fold(boundary.clone(), |l, &(o, n)| clip_half_plane(&l, o, n))
}

/// The part of `boundary` on the strip `own`, less every strip of `nearer`, as disjoint non-empty
/// pieces (convex when the boundary is).
///
/// `boundary` is clipped by `own`'s side edges and start line. Then, for each of `nearer` in order,
/// every piece is replaced by its non-empty clips to the three parts of the plane outside that
/// strip: past its left side edge, past its right side edge, and, when it has a start, its band
/// behind its start line. Pieces are listed in that order, up to 3^`nearer.len()` of them: the
/// caller bounds `nearer`.
#[must_use]
pub fn packer_pieces(boundary: &Loop2, own: &Strip, nearer: &[Strip]) -> Vec<Loop2> {
    let clip = |l: &Loop2, lines: &[(Vec2, Vec2)]| {
        lines
            .iter()
            .fold(l.clone(), |l, &(o, n)| clip_half_plane(&l, o, n))
    };
    let mut pieces = vec![clip(boundary, &strip_lines(own))];
    pieces.retain(|p| !p.segs.is_empty());
    for q in nearer {
        let n = q.dir.perp();
        let half = 0.5 * q.width;
        let mut outside = vec![
            vec![(n * (q.side + half), -n)],
            vec![(n * (q.side - half), n)],
        ];
        if let Some(start) = q.start {
            let behind = (q.dir * start, q.dir);
            outside.push(strip_lines(q).into_iter().take(2).chain([behind]).collect());
        }
        let mut next = Vec::new();
        for p in &pieces {
            for lines in &outside {
                let c = clip(p, lines);
                if !c.segs.is_empty() {
                    next.push(c);
                }
            }
        }
        pieces = next;
    }
    pieces
}

/// How far (absolute) a plane's axes may be from unit length and square to each other, for
/// [`plane_is_orthonormal`].
const ORTHONORMAL: f64 = 1e-12;

/// The point at `q` in `p`, `level` along its normal (`x × y`):
/// [`PlaneGeom::to_world`](crate::plane_geom::PlaneGeom::to_world) then the lift, in one call and
/// with the same sum, term for term.
#[must_use]
pub fn plane_point(p: &Plane, q: Vec2, level: f64) -> Vec3 {
    p.to_world(q) + p.normal() * level
}

/// Whether `p`'s origin and axes are finite and its axes of unit length and square to each other,
/// to within 1e-12.
#[must_use]
pub fn plane_is_orthonormal(p: &Plane) -> bool {
    let (o, x, y) = (p.origin, p.x, p.y);
    [o, x, y]
        .iter()
        .all(|v| v.x.is_finite() && v.y.is_finite() && v.z.is_finite())
        && (x.length() - 1.0).abs() <= ORTHONORMAL
        && (y.length() - 1.0).abs() <= ORTHONORMAL
        && x.dot(y).abs() <= ORTHONORMAL
}

/// Why a line has no place in a plane ([`line_in_plane`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineInPlane {
    /// Its ends are one point, or not finite.
    NoLength,
    /// Its unit direction rises out of the plane by more than the tolerance.
    NotParallel,
}

/// The line from `a` to `b` in the plane `p` (expected orthonormal): its two ends' coordinates in
/// it and its unit direction there, when its unit direction rises out of the plane by at most
/// `flat`.
///
/// # Errors
///
/// [`LineInPlane::NoLength`] for ends that are one point or not finite, and
/// [`LineInPlane::NotParallel`] for a line rising out of the plane by more than `flat`. The plane
/// is not checked: on one that isn't orthonormal the coordinates mean nothing, and one with a
/// zero axis gives numbers that are not finite.
pub fn line_in_plane(
    p: &Plane,
    a: Vec3,
    b: Vec3,
    flat: f64,
) -> Result<(Vec2, Vec2, Vec2), LineInPlane> {
    let d = b - a;
    let l = d.length();
    if !(l.is_finite() && l > 0.0) {
        return Err(LineInPlane::NoLength);
    }
    let u = d * (1.0 / l);
    if u.dot(p.normal()).abs() > flat {
        return Err(LineInPlane::NotParallel);
    }
    // Nearly unit already: u lies in the plane to within `flat`.
    let u2 = Vec2::new(u.dot(p.x), u.dot(p.y));
    Ok((p.to_local(a), p.to_local(b), u2 / u2.length()))
}

/// How the line from `a` to `b`, of unit direction `u`, sits at the origin, to within `tol`: its
/// direction away from the origin and whether it runs through it. Through (`u`, `true`) when the
/// origin lies within `tol` of the line and inside it by more than `tol` from both ends; else a
/// line starting at the origin (`a` within `tol` of it: `u`) or ending there (`b`: `-u`), not
/// through. `None` when it does neither (or a number is not finite).
#[must_use]
pub fn line_at_origin(a: Vec2, b: Vec2, u: Vec2, tol: f64) -> Option<(Vec2, bool)> {
    if ![a.x, a.y, b.x, b.y, u.x, u.y, tol]
        .iter()
        .all(|v| v.is_finite())
    {
        return None;
    }
    let near = |p: Vec2| p.length() <= tol;
    let crosses = a.cross(u).abs() <= tol && a.dot(u) < -tol && b.dot(u) > tol;
    if crosses {
        Some((u, true))
    } else if near(a) {
        Some((u, false))
    } else if near(b) {
        Some((-u, false))
    } else {
        None
    }
}

/// The map from the world into a member's frame at `p`'s origin: x along the in-plane unit `dir`,
/// y its left normal in the plane, z the plane's normal. Column-major: `m[column][row]`, the
/// translation in `m[3]`, so `local[r] = m[0][r] x + m[1][r] y + m[2][r] z + m[3][r]`.
#[must_use]
pub fn member_frame(p: &Plane, dir: Vec2) -> [[f64; 4]; 4] {
    let (o, z) = (p.origin, p.normal());
    let x = p.x * dir.x + p.y * dir.y;
    let y = z.cross(x);
    [
        [x.x, y.x, z.x, 0.0],
        [x.y, y.y, z.y, 0.0],
        [x.z, y.z, z.z, 0.0],
        [-x.dot(o), -y.dot(o), -z.dot(o), 1.0],
    ]
}

/// `p` moved `by` along its normal (`x × y`), its axes kept. Like
/// [`PlaneGeom::offset`](crate::plane_geom::PlaneGeom::offset), but through [`plane_point`]: its
/// origin can differ from `offset`'s in the sign of a zero, and the plate's layouts keep these
/// bits.
#[must_use]
pub fn lifted(p: &Plane, by: f64) -> Plane {
    Plane {
        origin: plane_point(p, Vec2::new(0.0, 0.0), by),
        ..*p
    }
}

/// The mean of the pairwise meets of `lines` (each its two ends and its unit direction), parallel
/// pairs skipped; `None` when no pair meets.
#[must_use]
pub fn meets_mean(lines: &[(Vec2, Vec2, Vec2)]) -> Option<Vec2> {
    let (mut sum, mut count) = (Vec2::new(0.0, 0.0), 0.0);
    for (i, &(p, _, u)) in lines.iter().enumerate() {
        for &(q, _, v) in lines.iter().skip(i + 1) {
            if let Some(x) = lines_meet(p, u, q, v) {
                sum += x;
                count += 1.0;
            }
        }
    }
    (count > 0.0).then(|| sum * (1.0 / count))
}

/// Whether every one of `lines` (each its two ends and its unit direction) passes within `tol` of
/// `q`, as an infinite line; `false` for a `q` that is not finite, unless `lines` is empty (then
/// `true`).
#[must_use]
pub fn lines_pass_near(lines: &[(Vec2, Vec2, Vec2)], q: Vec2, tol: f64) -> bool {
    lines.iter().all(|&(p, _, u)| (q - p).cross(u).abs() <= tol)
}

/// Whether any two of `points` are no more than `d` apart.
// ponytail: every pair, O(n²) in the point count; sort along x first if callers pass thousands.
#[must_use]
pub fn any_pair_within(points: &[Vec2], d: f64) -> bool {
    points
        .iter()
        .enumerate()
        .any(|(i, a)| points.iter().skip(i + 1).any(|b| a.distance(*b) <= d))
}

/// A circle of `radius` about each of `centres`, clockwise: one full arc from angle 0. None for a
/// radius that is not positive and finite.
#[must_use]
pub fn circle_loops(centres: &[Vec2], radius: f64) -> Vec<Loop2> {
    if !(radius > 0.0 && radius.is_finite()) {
        return Vec::new();
    }
    centres
        .iter()
        .map(|&center| Loop2 {
            segs: vec![Seg2::Arc {
                center,
                radius,
                start: 0.0,
                sweep: -TAU,
            }],
        })
        .collect()
}

/// The meets of every pair of `lines` (each its two ends and its unit direction, a later line
/// after an earlier one) that lie on both, or past an end of either by less than `tol`, measured
/// along each line: two branches that start just short of where their lines meet meet there.
/// Parallel pairs (and directions not finite) give none.
#[must_use]
pub fn line_meets_inside(lines: &[(Vec2, Vec2, Vec2)], tol: f64) -> Vec<Vec2> {
    let inside = |x: Vec2, a: Vec2, b: Vec2, u: Vec2| {
        let t = (x - a).dot(u);
        t > -tol && t < (b - a).dot(u) + tol
    };
    let mut out = Vec::new();
    for (k, &(a, b, u)) in lines.iter().enumerate() {
        for &(c, d, v) in lines.iter().skip(k + 1) {
            if let Some(x) = lines_meet(a, u, c, v)
                && inside(x, a, b, u)
                && inside(x, c, d, v)
            {
                out.push(x);
            }
        }
    }
    out
}

/// The indices, ascending, of the segments of `lines` (each its two ends) passing within `tol` of
/// `x`; none for an `x` that is not finite.
#[must_use]
pub fn lines_near(lines: &[(Vec2, Vec2)], x: Vec2, tol: f64) -> Vec<usize> {
    lines
        .iter()
        .enumerate()
        .filter(|&(_, &(a, b))| seg_distance(&Seg2::Line { a, b }, x) <= tol)
        .map(|(k, _)| k)
        .collect()
}

/// The distance from each of `points` to `at`.
#[must_use]
pub fn distances_to(points: &[Vec2], at: Vec2) -> Vec<f64> {
    points.iter().map(|p| p.distance(at)).collect()
}

/// A point on the bore of `radius` drilled along the unit `dir` from `origin`, half way through
/// `depth` (a range along `dir`): `radius` off the axis, across it on [`unit_ortho_vectors`]' second
/// axis. `None` for a direction that is zero or not finite.
#[must_use]
pub fn bore_point(origin: Vec3, dir: Vec3, radius: f64, depth: (f64, f64)) -> Option<Vec3> {
    if !(dir.x.is_finite() && dir.y.is_finite() && dir.z.is_finite()) {
        return None;
    }
    let [_, across, _] = unit_ortho_vectors(dir.into(), None).ok()?;
    Some(origin + dir * (0.5 * (depth.0 + depth.1)) + Vec3::from(across) * radius)
}

/// How the bevel tools along two pieces of a run meet, where one ends and the next starts
/// ([`bevel_join`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BevelJoin {
    /// Each ends square (radially, on an arc) at the corner.
    Square,
    /// They meet on the vertical plane through the corner along `m`: the point `w` in from both
    /// edges is the corner plus `w m`.
    Mitre(Vec2),
}

/// How the tools along `a` and `b` meet where `a` ends and `b` starts, `inward` 1 when the plate
/// lies left of the pieces and -1 when right, for a bevel `width` wide: two lines mitre, unless the
/// corner is reflex and the mitre reaches past the corner further than either piece is long; at
/// any corner touching an arc both end square. `None` when the run turns straight back, 1 plus the
/// cosine of its turn at most `hairpin` (or a tangent is not finite: a piece of no length).
///
/// At a convex corner touching an arc, square ends are exact: inside the plate, a point nearest
/// the line lies behind the line's square end, a point nearest the arc ahead of its radial end,
/// and the bevel's depth goes with that distance alone. Running either tool on past the corner
/// would cut beside the other piece's edge where the kink is small.
#[must_use]
pub fn bevel_join(a: &Seg2, b: &Seg2, inward: f64, width: f64, hairpin: f64) -> Option<BevelJoin> {
    let (ta, tb) = (seg_tangent(a, 1.0), seg_tangent(b, 0.0));
    let dot = ta.dot(tb);
    if dot.is_nan() || 1.0 + dot <= hairpin {
        return None;
    }
    if !matches!((a, b), (Seg2::Line { .. }, Seg2::Line { .. })) {
        return Some(BevelJoin::Square);
    }
    let m = (ta.perp() + tb.perp()) * (inward / (1.0 + dot));
    // At a reflex corner the mitre runs each tool on past the corner by width tan(turn / 2), a
    // spike into the plate that grows without bound as the turn nears a half turn. The shorter
    // piece's length is only a cap on that spike, not where it stops fitting: past it both tools
    // end square instead (a small notch).
    let reach = width * m.dot(ta).abs();
    let reflex = inward * ta.cross(tb) < 0.0;
    Some(if reflex && reach > seg_length(a).min(seg_length(b)) {
        BevelJoin::Square
    } else {
        BevelJoin::Mitre(m)
    })
}

/// `segs` with each piece that carries straight on from the one before joined to it: a line along
/// the same line ([`PARALLEL`]), an arc round the same circle ([`EPS`]) the same way, within a
/// turn.
#[must_use]
pub fn joined_pieces(segs: &[Seg2]) -> Vec<Seg2> {
    let mut out: Vec<Seg2> = Vec::new();
    for &s in segs {
        let merged = match (out.last().copied(), s) {
            (Some(p @ Seg2::Line { a, .. }), Seg2::Line { b, .. })
                if seg_tangent(&p, 1.0).cross(seg_tangent(&s, 0.0)).abs() <= PARALLEL
                    && seg_tangent(&p, 1.0).dot(seg_tangent(&s, 0.0)) > 0.0 =>
            {
                Some(Seg2::Line { a, b })
            }
            (
                Some(Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                }),
                Seg2::Arc {
                    center: c,
                    radius: r,
                    sweep: more,
                    ..
                },
            ) if center.distance(c) <= EPS
                && (radius - r).abs() <= EPS
                && sweep * more > 0.0
                && (sweep + more).abs() <= TAU + EPS =>
            {
                Some(Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep: sweep + more,
                })
            }
            _ => None,
        };
        match (merged, out.last_mut()) {
            (Some(m), Some(last)) => *last = m,
            _ => out.push(s),
        }
    }
    out
}

/// The plane through `o` on `p` whose x is `p`'s direction `x` (unit) and whose y is `p`'s normal.
/// Nothing is checked: a zero or non-unit `x`, or a `p` that isn't orthonormal, gives a plane that
/// isn't orthonormal either ([`plane_is_orthonormal`] tells).
#[must_use]
pub fn upright_plane(p: &Plane, o: Vec2, x: Vec2) -> Plane {
    let (fx, fy, n) = (p.x, p.y, p.normal());
    Plane {
        origin: plane_point(p, o, 0.0),
        x: fx * x.x + fy * x.y,
        y: n,
    }
}

/// A bevel's cross-section, counter-clockwise, in a plane whose x runs across the edge and whose y
/// is the height: the edge at x = `edge` from the land's end at `land_z` to the face at `face_z`,
/// the bevel reaching x = `inner` on that face.
#[must_use]
pub fn wedge_triangle(land_z: f64, face_z: f64, edge: f64, inner: f64) -> Loop2 {
    let p = |x, y| Vec2::new(x, y);
    let (a, b, c) = (p(edge, land_z), p(edge, face_z), p(inner, face_z));
    // Counter-clockwise when the face is above the land and the bevel reaches toward -x, or
    // the face is below it and the bevel reaches toward +x.
    let corners = if (face_z - land_z) * (inner - edge) < 0.0 {
        [a, b, c]
    } else {
        [a, c, b]
    };
    Loop2 {
        segs: corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(&a, &b)| Seg2::Line { a, b })
            .collect(),
    }
}

/// One section of a bevel tool: a plane standing on the plate's plane ([`upright_plane`]) and the
/// [`wedge_triangle`] in it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolSection {
    /// The section's plane: x across the edge, y the plate's normal.
    pub plane: Plane,
    /// The triangle, counter-clockwise.
    pub profile: Loop2,
}

/// The two end sections of the bevel tool along the line from `a` to `b` on `p`, a loft between
/// them, its ends meeting the pieces before and after as `start` and `end` say ([`bevel_join`]), the
/// bevel `width` wide from `land_z` to `face_z` ([`wedge_triangle`]), the plate lying left of the
/// line for `inward` 1 and right for -1. `None` for a line of no length (or not finite).
///
/// A mitre at a convex corner shortens the tool's inner edge. Where that leaves it under half the
/// piece, the tool ends square at the corner instead, which cuts exactly the same there (the two
/// pieces' bevels overlap).
#[must_use]
pub fn line_tool_sections(
    p: &Plane,
    a: Vec2,
    b: Vec2,
    start: BevelJoin,
    end: BevelJoin,
    land_z: f64,
    face_z: f64,
    width: f64,
    inward: f64,
) -> Option<[ToolSection; 2]> {
    let len = a.distance(b);
    if !(len > 0.0 && len.is_finite()) {
        return None;
    }
    let d = (b - a) / len;
    let l = d.perp() * inward;
    let w = width;
    // Each end's section: its edge vertex on the plane, and the step in from the edge per mm of
    // the bevel's width.
    let at = |q: Vec2, j: BevelJoin| match j {
        BevelJoin::Square => (q, l),
        BevelJoin::Mitre(m) => (q, m),
    };
    let (mut s, mut e) = (at(a, start), at(b, end));
    let along = |(o, v): (Vec2, Vec2)| (o - a).dot(d) + w * v.dot(d);
    if along(e) - along(s) < 0.5 * len {
        if s.1.dot(d) > 0.0 {
            s = (a, l);
        }
        if e.1.dot(d) < 0.0 {
            e = (b, l);
        }
    }
    let section = |(o, v): (Vec2, Vec2)| {
        let k = v.length();
        ToolSection {
            plane: upright_plane(p, o, v / k),
            profile: wedge_triangle(land_z, face_z, 0.0, w * k),
        }
    };
    Some([section(s), section(e)])
}

/// The profile section of the bevel tool along the arc about `center` of `radius` from angle
/// `start` sweeping `sweep` on `p`, revolved about `p`'s normal through `center` (in the
/// section's plane, the axis through its origin along its y) by `|sweep|` toward the section's
/// normal, its ends radial; the bevel `width` wide from `land_z` to `face_z`
/// ([`wedge_triangle`]), the plate lying left of the arc for `inward` 1 and right for -1. The
/// section stands at the arc's higher angle, from which a turn toward its normal runs clockwise.
/// `None` when the plate lies toward the centre and the arc is no wider than the bevel. Other
/// numbers are not checked: a radius or angle that is not finite gives a section that isn't
/// either.
#[must_use]
pub fn arc_tool_section(
    p: &Plane,
    center: Vec2,
    radius: f64,
    start: f64,
    sweep: f64,
    land_z: f64,
    face_z: f64,
    width: f64,
    inward: f64,
) -> Option<ToolSection> {
    let w = width;
    // The plate lies toward the centre.
    let toward = inward * sweep > 0.0;
    if toward && radius <= w {
        return None;
    }
    let at = start + sweep.max(0.0);
    let inner = if toward { radius - w } else { radius + w };
    Some(ToolSection {
        plane: upright_plane(p, center, Vec2::new(det::cos(at), det::sin(at))),
        profile: wedge_triangle(land_z, face_z, radius, inner),
    })
}

/// The pieces `segs` (each starting where the one before ends) on `p`, as one string of points:
/// each line's ends, and along each arc enough points that no chord strays more than `tolerance`
/// from it, its ends exact. `None` for more than `max` points (or a count that is not a number).
/// Any other segment gives its ends only, as its chord; an arc of a NaN radius gives NaN points;
/// no `segs` give no points.
#[must_use]
pub fn seg_points(p: &Plane, segs: &[Seg2], tolerance: f64, max: usize) -> Option<Vec<Vec3>> {
    // An arc's steps each turn at most 2 acos(1 - tol / radius): a chord's sagitta is within tol.
    let steps: Vec<f64> = segs
        .iter()
        .map(|s| match *s {
            Seg2::Arc { radius, sweep, .. } => {
                let most = 2.0 * det::acos((1.0 - tolerance / radius).max(-1.0));
                (sweep.abs() / most).ceil().max(1.0)
            }
            _ => 1.0,
        })
        .collect();
    let total = 1.0 + steps.iter().sum::<f64>();
    // A huge radius's step of none gives a NaN or an infinity.
    if total.is_nan() || total > max as f64 {
        return None;
    }
    let at = |q: Vec2| plane_point(p, q, 0.0);
    let mut out: Vec<Vec3> = segs.first().map(|s| at(s.start())).into_iter().collect();
    for (seg, &n) in segs.iter().zip(&steps) {
        out.extend((1..n as usize).map(|k| at(seg.point_at(k as f64 / n))));
        out.push(at(seg.end()));
    }
    Some(out)
}

/// The middle of each of `segs` on `p`.
#[must_use]
pub fn seg_midpoints(p: &Plane, segs: &[Seg2]) -> Vec<Vec3> {
    segs.iter()
        .map(|s| plane_point(p, s.point_at(0.5), 0.0))
        .collect()
}
