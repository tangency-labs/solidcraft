//! Joint plates: the flat layout of a steel plate laid over the members meeting at a frame joint,
//! in the plate's frame with the joint point J at the origin.
//!
//! Not upstream: SolidCraft's joint plate layout (#21885).
//!
//! | Rust                | What it answers                                                       |
//! |---------------------|-----------------------------------------------------------------------|
//! | [`outline`]         | the plate's boundary from the members' directions, widths and reaches |
//! | [`clip_half_plane`] | the part of a boundary of lines and arcs on one side of a line        |
//! | [`holes`]           | the hole centres along each member inside the plate                   |
//! | [`fit_reaches`]     | the shortest reaches that give each member its hole count             |
//! | [`edge_runs`]       | the plate's edge lying on members' faces (the weld runs)              |
//! | [`overhang_runs`]   | members' side edges under the plate, off its edge                     |
//! | [`contact_area`]    | the area of the plate lying on one member's face                      |
//! | [`packer_region`]   | the packer under the plate on one member                              |
//!
//! This is a layout, as [`super::gusset`] is: unlike the rest of `prism`, it decides at the
//! layout tolerances it documents (`EPS` = 1e-9 mm, [`ARC_TOLERANCE`] = 0.5 mm and the 0.5 mm
//! overhang margin), not only at proved bounds.
//!
//! References: I. Kåsa, "A circle fitting procedure and its error analysis", IEEE Trans. Instrum.
//! Meas. 25(1), 1976 (the least-squares circle of arc edges).
//! Deviations: none (no upstream counterpart). No recursion.

use std::f64::consts::{PI, TAU};

use cad_geom::det;
use cad_values::{Loop2, Seg2, Vec2};
use solidcraft_math::prelude::*;

use crate::{Refused, Result};

/// Most boundary segments a plate outline may carry (matching `solidcore::prism::profile`).
pub const MAX_SEGMENTS: usize = 8192;

type Point2 = Vec2;

fn cross2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Fewest members a plate joins.
pub const MIN_MEMBERS: usize = 2;
/// Most members a plate joins.
pub const MAX_MEMBERS: usize = 6;
/// Farthest (mm) a plate corner may be from J.
pub const MAX_REACH: f64 = 1500.0;
/// Farthest (mm) a corner may sit off the circle that arc edges follow.
pub const ARC_TOLERANCE: f64 = 0.5;

/// Closest (radians, 1°) two member ends may point around J.
const MIN_GAP: f64 = PI / 180.0;
/// A gap between neighbouring member ends at least this wide (just under 180°) is open: the plate
/// stops at the members on either side of it.
const OPEN: f64 = PI - 1e-6;
/// Lines whose unit directions' cross product is under this are parallel.
const PARALLEL: f64 = 1e-9;
/// How far from 1 a member direction's length may be.
const UNIT: f64 = 1e-9;
/// Distances (mm) this small are none: a point this close to a clipping line is on it, and a
/// piece of a segment this short is dropped.
const EPS: f64 = 1e-9;
/// Widest interior angle (radians, 170°) a corner cut-back cuts.
const CUT_ANGLE: f64 = 170.0 * PI / 180.0;
/// The most of the outline to the next cut corner either way that one cut takes.
const CUT_SHARE: f64 = 0.45;

fn invalid(reason: &'static str) -> Refused {
    Refused { operation: "joint_plate", reason }
}

/// One member at the joint, in the plate frame with J at the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Member {
    /// Unit direction away from J.
    pub dir: Vec2,
    /// Signed offset of the member's real axis from J along the left normal (-dir.y, dir.x).
    pub side: f64,
    /// Width across the plate.
    pub width: f64,
    /// Flat width of the face under the plate (width less the corner radii); `width` for timber.
    pub flat: f64,
    /// Runs past J on both sides (a chord).
    pub through: bool,
    /// Where a branch's body begins along `dir` (0 at J; negative where it runs past J). Ignored
    /// when `through`.
    pub start: f64,
    /// Reach L: the plate corner's distance from J along `dir`.
    pub reach: f64,
}

/// How the outline runs between corners the plate covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    /// Straight from corner to corner.
    Straight,
    /// One circle through all the corners.
    Arc,
}

/// How the outline is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineSpec {
    /// The edges between covered corners.
    pub edges: Edges,
    /// Set-back s (mm) of the outside edges.
    pub setback: f64,
    /// Corner cut-back c (mm).
    pub cutback: f64,
}

/// Something the outline changed from what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Note {
    /// The corners don't sit on one circle: straight edges instead.
    ArcRefused,
    /// The cut-back was limited by a short edge.
    CutbackLimited,
}

/// A plate's boundary and what changed on the way.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// The boundary, counter-clockwise. With no set-back or cut-back it starts from the corner of
    /// the lowest ray angle in [0, 2π); a set-back or cut-back may start it elsewhere.
    pub boundary: Loop2,
    /// What the outline changed from what was asked.
    pub notes: Vec<Note>,
}

/// One member end around J: its angle in [0, 2π), its unit direction and its member.
struct Ray {
    angle: f64,
    dir: Vec2,
    member: Member,
}

fn left(u: Vec2) -> Vec2 {
    Vec2::new(-u.y, u.x)
}

/// Refuses a member count outside [`MIN_MEMBERS`]`..=`[`MAX_MEMBERS`] and any member with a
/// number that is not finite or out of range.
fn validate(members: &[Member]) -> Result<()> {
    if !(MIN_MEMBERS..=MAX_MEMBERS).contains(&members.len()) {
        return Err(invalid("a plate joins 2 to 6 members"));
    }
    for m in members {
        let numbers = [m.dir.x, m.dir.y, m.side, m.width, m.flat, m.start, m.reach];
        if !numbers.iter().all(|v| v.is_finite()) {
            return Err(invalid("a member number that is not finite"));
        }
        if m.width <= 0.0 {
            return Err(invalid("a member width that is not positive"));
        }
        if m.flat < 0.0 || m.flat > m.width {
            return Err(invalid("a flat width outside 0 to the member width"));
        }
        if (m.dir.length() - 1.0).abs() >= UNIT {
            return Err(invalid("a member direction that is not a unit vector"));
        }
        if m.reach < m.width || m.reach > MAX_REACH {
            return Err(invalid("a reach outside the member width to 1500 mm"));
        }
        if m.side.abs() > MAX_REACH || m.start.abs() > MAX_REACH {
            return Err(invalid("a side or start past 1500 mm from J"));
        }
    }
    Ok(())
}

/// The member ends around J, one per branch and two per through member, sorted by angle.
fn rays(members: &[Member]) -> Vec<Ray> {
    let ray = |dir: Vec2, member: Member| {
        let angle = det::atan2(dir.y, dir.x).rem_euclid(TAU);
        Ray { angle: if angle < TAU { angle } else { 0.0 }, dir, member }
    };
    let mut rays: Vec<Ray> = members.iter().flat_map(|&m| std::iter::once(ray(m.dir, m)).chain(m.through.then(|| ray(-m.dir, m)))).collect();
    rays.sort_by(|a, b| a.angle.total_cmp(&b.angle));
    rays
}

/// The angle from each ray to the next, round past 2π back to the first; refuses rays closer
/// than 1°.
fn spans(rays: &[Ray]) -> Result<Vec<f64>> {
    let spans: Vec<f64> = rays.iter().zip(rays.iter().cycle().skip(1)).map(|(a, b)| (b.angle - a.angle).rem_euclid(TAU)).collect();
    if spans.iter().any(|&s| s < MIN_GAP) {
        return Err(invalid("two members pointing within 1° of each other"));
    }
    Ok(spans)
}

/// A ray's corner: at its reach along the ray, moved by the member's `side` along the member's
/// own left normal, and out to the member's edge on an open side.
fn corner(r: &Ray, open_before: bool, open_after: bool) -> Point2 {
    let m = &r.member;
    let base = r.dir * m.reach + left(m.dir) * m.side;
    let half = 0.5 * m.width;
    if open_before {
        base - left(r.dir) * half
    } else if open_after {
        base + left(r.dir) * half
    } else {
        base
    }
}

/// Where the line through `p` along `u` meets the line through `q` along `v`; `None` when they
/// are parallel.
fn meet(p: Point2, u: Vec2, q: Point2, v: Vec2) -> Option<Point2> {
    let d = cross2(u, v);
    (d.abs() >= PARALLEL).then(|| p + u * (cross2(q - p, v) / d))
}

fn det3([[a, b, c], [d, e, f], [g, h, i]]: [[f64; 3]; 3]) -> f64 {
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

/// Kåsa's least-squares circle through `points`: its centre, its radius and the farthest any
/// point sits off it. `None` when the normal equations are singular for their scale (the points
/// on one line).
fn circle_fit(points: &[Vec2]) -> Option<(Vec2, f64, f64)> {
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
    let det = det3([[sxx, sxy, sx], [sxy, syy, sy], [sx, sy, n]]);
    // A NaN on either side refuses too.
    let floor = 1e-12 * det::powi(sxx + syy, 2) * n;
    if det.abs().partial_cmp(&floor) != Some(std::cmp::Ordering::Greater) {
        return None;
    }
    let (bx, by, bz) = (-sxz, -syz, -sz);
    let d = det3([[bx, sxy, sx], [by, syy, sy], [bz, sy, n]]) / det;
    let e = det3([[sxx, bx, sx], [sxy, by, sy], [sx, bz, n]]) / det;
    let f = det3([[sxx, sxy, bx], [sxy, syy, by], [sx, sy, bz]]) / det;
    let r = (0.25 * (d * d + e * e) - f).max(0.0).sqrt();
    let c = mean + Vec2::new(-0.5 * d, -0.5 * e);
    let dev = points.iter().map(|&p| ((p - c).length() - r).abs()).fold(0.0, f64::max);
    Some((c, r, dev))
}

/// The circle arc edges follow: through two corners, centred where the members' lines through
/// them meet; through more, Kåsa's fit. `None` when a corner sits [`ARC_TOLERANCE`] or more off
/// it, or the corners don't go once counter-clockwise round its centre (arcs between them would
/// wind more than a turn).
fn arc_circle(rays: &[Ray], corners: &[Point2]) -> Option<(Point2, f64)> {
    let (c, r, dev) = match (rays, corners) {
        ([r0, r1], [a, b]) => {
            let c = meet(*a, r0.dir, *b, r1.dir)?;
            let (ra, rb) = ((*a - c).length(), (*b - c).length());
            (c, ra, (ra - rb).abs())
        }
        _ => circle_fit(corners)?,
    };
    let turn: f64 = corners.iter().zip(corners.iter().cycle().skip(1)).map(|(&a, &b)| (angle(c, b) - angle(c, a)).rem_euclid(TAU)).sum();
    // A NaN deviation or turn fails this too.
    (dev < ARC_TOLERANCE && turn <= TAU + 1e-9).then_some((c, r))
}

/// The angle of `p` about `c`.
fn angle(c: Point2, p: Point2) -> f64 {
    det::atan2(p.y - c.y, p.x - c.x)
}

/// `p` moved onto the circle about `c` of radius `r`: along the unit `dir`, to the crossing
/// nearest `p`, when given; radially otherwise. `None` when the line along `dir` misses it.
fn onto_circle(c: Point2, r: f64, p: Point2, dir: Option<Vec2>) -> Option<Point2> {
    let w = p - c;
    let Some(u) = dir else {
        let t = angle(c, p);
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

/// The plate's outline round the members at a joint.
///
/// Each member end is a ray from J. The gap from one ray to the next is covered when it's under
/// 180°, open otherwise. A ray's corner sits on the member's axis where the plate covers both
/// sides of it, and on its outside edge where the plate stops at it. A covered gap is one
/// straight edge, or with arc edges an arc of the one circle through the corners: a corner the
/// plate covers on both sides moves radially onto it, one on an outside edge slides along that
/// edge onto it. An open gap follows both members' outside edges to where they meet, or runs
/// straight from corner to corner when the edges are parallel or meet more than [`MAX_REACH`]
/// plus the widest member's width from J. Corners off one circle, or an outside edge that misses
/// it, keep straight edges and note [`Note::ArcRefused`].
///
/// A set-back clips the outline by each open gap's two outside edges, moved inward by it. A
/// cut-back c then cuts each convex corner of interior angle θ up to 170° by a line between the
/// points c / cos(θ/2) along the outline either side of it, limited to 0.45 of the outline to the
/// next cut corner either way, noting [`Note::CutbackLimited`] when it is.
///
/// # Errors
///
/// `InvalidInput` for a member count outside 2 to 6, a number that is not finite or out of
/// range, members pointing within 1° of each other, a negative set-back or cut-back, a set-back
/// of half the narrowest member's width or more, and members that leave no plate.
pub fn outline(members: &[Member], spec: &OutlineSpec) -> Result<Outline> {
    validate(members)?;
    let OutlineSpec { setback, cutback, .. } = *spec;
    // Written so a NaN refuses too.
    if !(setback >= 0.0 && setback.is_finite() && cutback >= 0.0 && cutback.is_finite()) {
        return Err(invalid("a set-back or cut-back that is negative or not finite"));
    }
    let narrowest = members.iter().map(|m| m.width).fold(f64::INFINITY, f64::min);
    if setback >= 0.5 * narrowest {
        return Err(invalid("a set-back of half the narrowest member's width or more"));
    }
    let widest = members.iter().map(|m| m.width).fold(0.0, f64::max);
    let rays = rays(members);
    let open: Vec<bool> = spans(&rays)?.iter().map(|&s| s >= OPEN).collect();
    let open_before = open.iter().cycle().skip(open.len().saturating_sub(1));
    // Each ray's open sides: before it and after it.
    let sides: Vec<(bool, bool)> = open_before.zip(&open).map(|(&b, &a)| (b, a)).collect();
    let mut corners: Vec<Point2> = rays.iter().zip(&sides).map(|(r, &(before, after))| corner(r, before, after)).collect();
    let mut notes = Vec::new();
    let circle = match spec.edges {
        Edges::Straight => None,
        Edges::Arc => {
            let snapped = arc_circle(&rays, &corners).and_then(|(c, radius)| {
                rays.iter()
                    .zip(&corners)
                    .zip(&sides)
                    .map(|((ray, &p), &(b, a))| onto_circle(c, radius, p, (b || a).then_some(ray.dir)))
                    .collect::<Option<Vec<Point2>>>()
                    .map(|moved| ((c, radius), moved))
            });
            if let Some((circle, moved)) = snapped {
                corners = moved;
                Some(circle)
            } else {
                notes.push(Note::ArcRefused);
                None
            }
        }
    };
    let mut segs = Vec::new();
    // Each open gap's outside edges: a point on each and its outward normal.
    let mut outside = Vec::new();
    let next = rays.iter().zip(&corners).cycle().skip(1);
    for (((r, &a), &is_open), (rn, &b)) in rays.iter().zip(&corners).zip(&open).zip(next) {
        match (is_open, circle) {
            (true, _) => {
                outside.push((a, left(r.dir)));
                outside.push((b, -left(rn.dir)));
                // Nearly parallel edges meet far away: no spike, a straight edge as if parallel.
                match meet(a, r.dir, b, rn.dir).filter(|x| x.length() <= MAX_REACH + widest) {
                    Some(x) => {
                        segs.push(Seg2::Line { a, b: x });
                        segs.push(Seg2::Line { a: x, b });
                    }
                    None => segs.push(Seg2::Line { a, b }),
                }
            }
            (false, Some((center, radius))) => {
                let start = angle(center, a);
                segs.push(Seg2::Arc { center, radius, start, sweep: (angle(center, b) - start).rem_euclid(TAU) });
            }
            (false, None) => segs.push(Seg2::Line { a, b }),
        }
    }
    let mut boundary = Loop2 { segs };
    let no_plate = |l: &Loop2| !(l.signed_area() > 0.0);
    if no_plate(&boundary) {
        return Err(invalid("members that leave no plate"));
    }
    if setback > 0.0 {
        for (p, n) in outside {
            boundary = clip_half_plane(&boundary, p - n * setback, n)?;
        }
    }
    if cutback > 0.0 {
        let (cut, limited) = cut_corners(&boundary, cutback);
        boundary = cut;
        if limited {
            notes.push(Note::CutbackLimited);
        }
    }
    if no_plate(&boundary) {
        return Err(invalid("members that leave no plate"));
    }
    Ok(Outline { boundary, notes })
}

/// The length of `seg`, a line or an arc.
fn length(seg: &Seg2) -> f64 {
    match *seg {
        Seg2::Arc { radius, sweep, .. } => (radius * sweep).abs(),
        _ => seg.start().distance(seg.end()),
    }
}

/// The unit tangent of `seg`, a line or an arc, at its parameter `t`; not finite on a point.
fn tangent(seg: &Seg2, t: f64) -> Vec2 {
    let d = match *seg {
        Seg2::Arc { start, sweep, .. } => {
            let a = start + sweep * t;
            Vec2::new(-det::sin(a), det::cos(a)) * sweep
        }
        _ => seg.end() - seg.start(),
    };
    d / d.length()
}

/// The part of `seg`, a line or an arc, between its parameters `t0 < t1`.
fn piece(seg: &Seg2, t0: f64, t1: f64) -> Seg2 {
    match *seg {
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep * t0, sweep: sweep * (t1 - t0) },
        // The ends kept exactly where the piece reaches them.
        Seg2::Line { a, b } => Seg2::Line { a: if t0 > 0.0 { seg.point_at(t0) } else { a }, b: if t1 < 1.0 { seg.point_at(t1) } else { b } },
        other => other,
    }
}

/// The parameters, ascending, where `seg` (a line or an arc) crosses the line through `origin`
/// across the unit `normal`, more than [`EPS`] along it from both its ends.
fn crossings(seg: &Seg2, origin: Point2, normal: Vec2) -> Vec<f64> {
    let side = |p: Point2| (p - origin).dot(normal);
    let mut ts: Vec<f64> = if let Seg2::Arc { center, radius, start, sweep } = *seg {
        // The side of the arc's point at angle a is side(center) + radius cos(a - φ).
        let c = -side(center) / radius;
        let phi = det::atan2(normal.y, normal.x);
        let h = det::acos(c);
        // Written so a NaN finds none.
        if c.abs() < 1.0 {
            [phi - h, phi + h].iter().map(|&a| ((a - start) * sweep.signum()).rem_euclid(TAU) / sweep.abs()).collect()
        } else {
            Vec::new()
        }
    } else {
        let (fa, fb) = (side(seg.start()), side(seg.end()));
        if (fa < -EPS && fb > EPS) || (fa > EPS && fb < -EPS) { vec![fa / (fa - fb)] } else { Vec::new() }
    };
    let len = length(seg);
    ts.retain(|&t| t * len > EPS && (1.0 - t) * len > EPS);
    ts.sort_by(f64::total_cmp);
    ts
}

/// The part of `boundary` (lines and arcs) on the side of the line through `origin` that
/// `normal` points away from: where `(p - origin)·normal <= 0`. Lines and arcs are cut exactly
/// where they cross the line, and each run of kept pieces joins the next along the line. Empty
/// when what is left bounds no area: no more than its rounding bound plus `EPS` (1e-9 mm) times its
/// perimeter.
///
/// A concave boundary whose kept side has two parts comes back as one loop of two lobes joined
/// along the line: its area is right, but the loop is not simple. The lobes are not split here;
/// a caller that extrudes the result must check that the loop is simple (a stage-2 obligation).
///
/// # Errors
///
/// `InvalidInput` for an `origin` or `normal` that is not finite, a zero `normal`, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn clip_half_plane(boundary: &Loop2, origin: Point2, normal: Vec2) -> Result<Loop2> {
    let n = normal.length();
    // Written so a NaN refuses too.
    if !(origin.x.is_finite() && origin.y.is_finite() && n.is_finite() && n > 0.0) {
        return Err(invalid("a clipping line that is not finite or has no normal"));
    }
    check_boundary(boundary)?;
    let unit = normal / n;
    let mut kept = Vec::new();
    for seg in &boundary.segs {
        let ts = crossings(seg, origin, unit);
        let starts = std::iter::once(0.0).chain(ts.iter().copied());
        let ends = ts.iter().copied().chain(std::iter::once(1.0));
        for (t0, t1) in starts.zip(ends) {
            // A piece is on one side, but an arc may touch the line at one point: three samples
            // put at least two off it.
            let side = [0.25, 0.5, 0.75].iter().map(|&f| (seg.point_at(t0 + (t1 - t0) * f) - origin).dot(unit)).fold(f64::NEG_INFINITY, f64::max);
            if side <= EPS {
                kept.push(piece(seg, t0, t1));
            }
        }
    }
    let mut segs = Vec::new();
    for (s, next) in kept.iter().zip(kept.iter().cycle().skip(1)) {
        segs.push(*s);
        if s.end().distance(next.start()) > EPS {
            segs.push(Seg2::Line { a: s.end(), b: next.start() });
        }
    }
    let clipped = Loop2 { segs };
    // Pieces left only along the line, or a sliver within EPS of it, bound no area.
    let area = clipped.signed_area();
    let perimeter: f64 = clipped.segs.iter().map(length).sum();
    if !area.is_finite() || area.abs() <= EPS * perimeter {
        return Ok(Loop2::default());
    }
    Ok(clipped)
}

/// `boundary` (lines and arcs, counter-clockwise) with its corners cut back by `c`, and whether a
/// cut was limited.
///
/// Every join of two segments is a corner; it is cut when it's convex with an interior angle θ
/// of at most 170°. The cut is a line between the points `c / cos(θ/2)` along the outline either
/// side of it, limited to 0.45 of the outline to the corners cut before and after it.
fn cut_corners(boundary: &Loop2, c: f64) -> (Loop2, bool) {
    let segs = &boundary.segs;
    let lens: Vec<f64> = segs.iter().map(length).collect();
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
            let (u, v) = (tangent(s0, 1.0), tangent(s1, 0.0));
            let theta = det::acos((-u).dot(v).clamp(-1.0, 1.0));
            // Written so a NaN tangent cuts nothing.
            (cross2(u, v) > PARALLEL && theta <= CUT_ANGLE).then_some((p, theta))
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
            let lim = CUT_SHARE * back.min(fwd);
            let d = c / det::cos(0.5 * theta);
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
            .map_or_else(|| segs.last().map_or(Vec2::new(f64::NAN, f64::NAN), Seg2::end), |((seg, &p), &l)| seg.point_at((s - p) / l))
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
                    out.push(piece(seg, (from - lo) / l, (to - lo) / l));
                }
            }
        }
    }
    (Loop2 { segs: out }, limited)
}

/// Most holes one run of a hole line takes.
pub const MAX_HOLES_PER_RUN: usize = 60;
/// Step (mm) hole lines are sampled in along a member.
const STEP: f64 = 0.5;
/// Slack (mm) in hole comparisons.
const SLACK: f64 = 1e-9;
/// Smallest hole diameter d0 (mm).
const MIN_HOLE: f64 = 1.0;

/// Where across a member a hole centre may sit, either side of its axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Band {
    /// Within the flat face: `flat / 2 - d0 / 2`.
    Flat,
    /// Within the whole width (plug welds): `width / 2 - d0 / 2`.
    Whole,
    /// Within the whole width less a side distance (timber): `width / 2 - x`.
    WholeLess(f64),
}

/// The hole lines along each member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lines {
    /// One line on the axis.
    One,
    /// Two lines `gauge` apart about the axis, staggered or opposite each other.
    Two {
        /// Distance (mm) between the lines.
        gauge: f64,
        /// Each line's holes half a pitch along from the other's.
        staggered: bool,
    },
}

/// How holes are laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleSpec {
    /// Hole diameter d0.
    pub d0: f64,
    /// Least distance from a hole centre to the plate edge.
    pub edge: f64,
    /// Distance between holes along a line.
    pub pitch: f64,
    /// Least distance from a hole centre to another member.
    pub end_clear: f64,
    /// The hole lines.
    pub lines: Lines,
    /// Where across a member hole centres may sit.
    pub band: Band,
}

/// One hole centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    /// Where it is: `dir · along + n · (side + across)`, `n` the member's left normal.
    pub at: Vec2,
    /// The member it's on.
    pub member: usize,
    /// Its distance from J along the member.
    pub along: f64,
    /// Its offset across the member from the member's real axis.
    pub across: f64,
}

/// The distance from `p` to `seg`, a line or an arc.
fn seg_distance(seg: &Seg2, p: Point2) -> f64 {
    if let Seg2::Arc { center, radius, start, sweep } = *seg {
        let t = ((angle(center, p) - start) * sweep.signum()).rem_euclid(TAU);
        if t <= sweep.abs() { ((p - center).length() - radius).abs() } else { p.distance(seg.start()).min(p.distance(seg.end())) }
    } else {
        let (a, ab) = (seg.start(), seg.end() - seg.start());
        let l2 = ab.dot(ab);
        let t = if l2 > 0.0 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
        p.distance(a + ab * t)
    }
}

/// The distance from `p` to member `q`'s body: its width about its real axis, from its start out
/// (both ways for a through member).
fn region_dist(p: Point2, q: &Member) -> f64 {
    let along = p.dot(q.dir);
    let across = p.dot(left(q.dir)) - q.side;
    let dt = if q.through { 0.0 } else { (q.start - along).max(0.0) };
    let dp = (across.abs() - 0.5 * q.width).max(0.0);
    det::hypot(dt, dp)
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart centred in `[lo, hi]`.
fn centred((lo, hi): (f64, f64), pitch: f64) -> Vec<f64> {
    // Capped first, so a capped run stays centred too.
    let k = (((hi - lo) / pitch + SLACK).floor() + 1.0).min(MAX_HOLES_PER_RUN as f64);
    let s0 = 0.5 * (lo + hi) - 0.5 * (k - 1.0) * pitch;
    (0..MAX_HOLES_PER_RUN).map(|i| i as f64).take_while(|&i| i < k).map(|i| s0 + i * pitch).collect()
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart from `hi` down to `lo`.
fn down(lo: f64, hi: f64, pitch: f64) -> Vec<f64> {
    (0..MAX_HOLES_PER_RUN).map(|i| hi - i as f64 * pitch).take_while(|&x| x >= lo - SLACK).collect()
}

/// Up to [`MAX_HOLES_PER_RUN`] holes `pitch` apart in `[lo, hi]`, half a pitch along from the
/// lowest of `placed`, ascending.
fn staggered((lo, hi): (f64, f64), placed: &[f64], pitch: f64) -> Vec<f64> {
    let b = placed.iter().copied().fold(f64::INFINITY, f64::min) + 0.5 * pitch;
    // The lowest of b + i·pitch (any whole i) at or past lo.
    let first = b + pitch * ((lo - SLACK - b) / pitch).ceil();
    (0..MAX_HOLES_PER_RUN).map(|i| first + i as f64 * pitch).take_while(|&x| x <= hi + SLACK).collect()
}

/// Refuses a hole spec with a number that is not finite or out of range.
fn validate_holes(spec: &HoleSpec) -> Result<()> {
    let gauge = match spec.lines {
        Lines::One => 1.0,
        Lines::Two { gauge, .. } => gauge,
    };
    let less = match spec.band {
        Band::WholeLess(x) => x,
        _ => 0.0,
    };
    // Written so a NaN refuses too.
    let positive = [spec.d0, spec.pitch, gauge];
    let non_negative = [spec.edge, spec.end_clear, less];
    if !(positive.iter().all(|&v| v > 0.0 && v.is_finite()) && non_negative.iter().all(|&v| v >= 0.0 && v.is_finite())) {
        return Err(invalid("a hole number that is not finite or out of range"));
    }
    // Holes may not overlap, and 1 mm is below any real fastener; this also keeps the hole
    // counts runs are divided into finite.
    if !(spec.d0 >= MIN_HOLE && spec.pitch >= spec.d0) {
        return Err(invalid("a hole under 1 mm or a pitch under the hole diameter"));
    }
    Ok(())
}

/// The hole centres along each member inside `boundary`.
///
/// A centre is valid inside the boundary, at least `edge` from it and at least `end_clear` from
/// every other member's body (a through member ignores branches). Each hole line, `[0]` for one
/// and `[gauge / 2, -gauge / 2]` for two, is skipped past the band; it is sampled every 0.5 mm
/// along the member, over `±(reach + width)` for a through member and `[0, reach + width]` for a
/// branch, and consecutive valid samples join into runs. A branch keeps only its farthest run.
/// A through member's holes are centred in each run, a branch's step down from the run's far end.
/// Opposite lines share their holes where their runs overlap (a branch's from the nearer far
/// end); staggered lines fill the shorter line first and put the other's half a pitch along.
/// At most [`MAX_HOLES_PER_RUN`] per run. Holes are listed member by member, as placed.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, a hole number that is
/// not finite, a `d0` under 1 mm, a `pitch` under `d0`, a `gauge` not positive, a negative
/// `edge`, `end_clear` or side distance, more than [`MAX_SEGMENTS`] boundary segments, a
/// segment other than a line or an arc (not supported yet), and a boundary number that is not
/// finite or out of range.
pub fn holes(members: &[Member], boundary: &Loop2, spec: &HoleSpec) -> Result<Vec<Hole>> {
    validate(members)?;
    validate_holes(spec)?;
    check_boundary(boundary)?;
    let HoleSpec { d0, edge, pitch, end_clear, lines, band } = *spec;
    let (offs, staggered_lines) = match lines {
        Lines::One => (vec![0.0], false),
        Lines::Two { gauge, staggered } => (vec![0.5 * gauge, -0.5 * gauge], staggered),
    };
    let mut out = Vec::new();
    for (mi, m) in members.iter().enumerate() {
        let n = left(m.dir);
        let at = |along: f64, across: f64| m.dir * along + n * (m.side + across);
        let band_lim = match band {
            Band::Flat => 0.5 * (m.flat - d0),
            Band::Whole => 0.5 * (m.width - d0),
            Band::WholeLess(x) => 0.5 * m.width - x,
        };
        let valid = |p: Point2| {
            members.iter().enumerate().filter(|&(qi, q)| qi != mi && (q.through || !m.through)).all(|(_, q)| region_dist(p, q) >= end_clear - SLACK)
                && boundary.segs.iter().all(|s| seg_distance(s, p) >= edge - SLACK)
                && boundary.contains(p)
        };
        let r = m.reach + m.width;
        let lo = if m.through { -r } else { 0.0 };
        // ponytail: runs end on the 0.5 mm grid (the approved prototype's values); solve the run
        // ends exactly if that granularity matters. At most 4·1500/0.5 + 1 samples (validate).
        let samples = ((r - lo) / STEP + SLACK).floor() as usize + 1;
        let runs: Vec<Vec<(f64, f64)>> = offs
            .iter()
            .map(|&o| {
                let mut runs = Vec::new();
                if o.abs() > band_lim + SLACK {
                    return runs;
                }
                let mut cur: Option<(f64, f64)> = None;
                for i in 0..samples {
                    let along = lo + i as f64 * STEP;
                    if valid(at(along, o)) {
                        cur = Some(cur.map_or((along, along), |(a, _)| (a, along)));
                    } else if let Some(run) = cur.take() {
                        runs.push(run);
                    }
                }
                runs.extend(cur);
                if !m.through {
                    // Runs ascend, so the last reaches farthest.
                    runs = runs.pop().into_iter().collect();
                }
                runs
            })
            .collect();
        let fill = |run: (f64, f64)| {
            if m.through { centred(run, pitch) } else { down(run.0, run.1, pitch) }
        };
        let mut place = |o: f64, alongs: &[f64]| {
            out.extend(alongs.iter().map(|&along| Hole { at: at(along, o), member: mi, along, across: o }));
        };
        let line = |k: usize| runs.get(k).map_or(&[][..], Vec::as_slice);
        let off = |k: usize| offs.get(k).copied().unwrap_or(0.0);
        match (offs.len(), staggered_lines) {
            (1, _) => {
                for &run in line(0) {
                    place(off(0), &fill(run));
                }
            }
            (_, false) if m.through => {
                for &(a0, a1) in line(0) {
                    for &(b0, b1) in line(1) {
                        let (lo, hi) = (a0.max(b0), a1.min(b1));
                        if hi >= lo {
                            let alongs = centred((lo, hi), pitch);
                            place(off(0), &alongs);
                            place(off(1), &alongs);
                        }
                    }
                }
            }
            (_, false) => match (line(0).first(), line(1).first()) {
                (Some(&(a0, a1)), Some(&(b0, b1))) => {
                    let start = a1.min(b1);
                    place(off(0), &down(a0, start, pitch));
                    place(off(1), &down(b0, start, pitch));
                }
                _ => {
                    for k in 0..2 {
                        for &(lo, hi) in line(k) {
                            place(off(k), &down(lo, hi, pitch));
                        }
                    }
                }
            },
            (_, true) => {
                let total = |k: usize| line(k).iter().map(|(lo, hi)| hi - lo).sum::<f64>();
                let (sk, lk) = if total(0) <= total(1) { (0, 1) } else { (1, 0) };
                for &run in line(sk) {
                    let alongs = fill(run);
                    place(off(sk), &alongs);
                    if alongs.is_empty() {
                        continue;
                    }
                    for &lr in line(lk) {
                        place(off(lk), &staggered(lr, &alongs, pitch));
                    }
                }
                if line(sk).is_empty() {
                    for &run in line(lk) {
                        place(off(lk), &fill(run));
                    }
                }
            }
        }
    }
    Ok(out)
}

/// Step (mm) a reach climbs by while it looks for its holes.
const FIT_UP: f64 = 20.0;
/// Step (mm) a reach comes back down by, and the multiple each reach starts on.
const FIT_DOWN: f64 = 5.0;
/// Most climbs: the smallest start, 5 mm, reaches [`MAX_REACH`] in 75.
const FIT_UPS: usize = 75;
/// Most steps back: the reach 20 mm down already fell short.
const FIT_DOWNS: usize = 4;

/// Fitted reaches, and the members that can't get their holes within [`MAX_REACH`].
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// Each member's reach, in member order.
    pub reaches: Vec<f64>,
    /// The members short of their holes even at [`MAX_REACH`], ascending.
    pub short: Vec<usize>,
}

/// The shortest reaches (5 mm steps) that give each member at least `counts[i]` holes.
///
/// Two passes over the members in order, since a member's reach moves its neighbours' edges.
/// Each member starts at its width rounded up to 5 mm and climbs 20 mm at a time, capped at
/// [`MAX_REACH`], until the plate laid out by `outline_spec` and `hole_spec` gives it its count;
/// it then steps back 5 mm while the count holds and the reach stays at least its width. A
/// member that never gets its count stays at [`MAX_REACH`] and is listed in `short`. The first
/// pass starts from the members' own reaches; a reach whose plate [`outline`] or [`holes`]
/// refuses gives that member no holes.
///
/// # Errors
///
/// `InvalidInput` for anything [`outline`] or [`holes`] refuses with the members as given,
/// `counts` not one per member, and a count over [`MAX_HOLES_PER_RUN`].
pub fn fit_reaches(members: &[Member], outline_spec: &OutlineSpec, hole_spec: &HoleSpec, counts: &[usize]) -> Result<Fit> {
    holes(members, &outline(members, outline_spec)?.boundary, hole_spec)?;
    if counts.len() != members.len() {
        return Err(invalid("not one hole count per member"));
    }
    if counts.iter().any(|&n| n > MAX_HOLES_PER_RUN) {
        return Err(invalid("a hole count over 60"));
    }
    // ponytail: re-runs the whole layout each step, about 300 runs at worst; solve per joint if
    // it's ever slow.
    let count = |ms: &[Member], i: usize| {
        outline(ms, outline_spec).and_then(|o| holes(ms, &o.boundary, hole_spec)).map_or(0, |hs| hs.iter().filter(|h| h.member == i).count())
    };
    let set = |ms: &mut [Member], i: usize, reach: f64| {
        if let Some(m) = ms.get_mut(i) {
            m.reach = reach;
        }
    };
    let mut ms = members.to_vec();
    let mut short = vec![false; ms.len()];
    for _pass in 0..2 {
        for (i, (&n, s)) in counts.iter().zip(short.iter_mut()).enumerate() {
            let width = ms.get(i).map_or(MAX_REACH, |m| m.width);
            let mut reach = ((width / FIT_DOWN).ceil() * FIT_DOWN).min(MAX_REACH);
            set(&mut ms, i, reach);
            for _ in 0..FIT_UPS {
                if reach >= MAX_REACH || count(&ms, i) >= n {
                    break;
                }
                reach = (reach + FIT_UP).min(MAX_REACH);
                set(&mut ms, i, reach);
            }
            *s = count(&ms, i) < n;
            if *s {
                continue;
            }
            for _ in 0..FIT_DOWNS {
                if reach - FIT_DOWN < width {
                    break;
                }
                set(&mut ms, i, reach - FIT_DOWN);
                if count(&ms, i) < n {
                    set(&mut ms, i, reach);
                    break;
                }
                reach -= FIT_DOWN;
            }
        }
    }
    Ok(Fit { reaches: ms.iter().map(|m| m.reach).collect(), short: short.iter().enumerate().filter(|&(_, &s)| s).map(|(i, _)| i).collect() })
}

/// A run of the plate's edge lying on members' faces.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeRun {
    /// Its pieces, in boundary order, each ending within 1e-9 mm of where the next starts.
    pub segs: Vec<Seg2>,
    /// Its length.
    pub length: f64,
    /// Whether it is the whole boundary.
    pub closed: bool,
}

/// The plate's edge on members' faces: the runs, and each member's length of them.
#[derive(Clone, Debug, PartialEq)]
pub struct EdgeRuns {
    /// The runs, in boundary order from the first piece of edge on no member.
    pub runs: Vec<EdgeRun>,
    /// The length of edge on each member, in member order.
    pub per_member: Vec<f64>,
}

/// A run of a member's side edge under the plate's overhang.
#[derive(Clone, Debug, PartialEq)]
pub struct OverhangRun {
    /// The run, along the side edge.
    pub seg: Seg2,
    /// Its length.
    pub length: f64,
    /// The member it is on.
    pub member: usize,
}

/// Closest (mm) to the plate's edge an overhang run comes: nearer, the edge sits on the member's
/// side.
const OVERHANG_CLEAR: f64 = 0.5;

/// Member `q`'s region as half-planes, each a point on its line and its outward unit normal:
/// its two side edges, and a branch's start line. The region is where `(p - point)·normal <= 0`
/// for all of them.
fn region_lines(q: &Member) -> Vec<(Point2, Vec2)> {
    let n = left(q.dir);
    let mut lines = vec![(n * (q.side + 0.5 * q.width), n), (n * (q.side - 0.5 * q.width), -n)];
    if !q.through {
        lines.push((q.dir * q.start, -q.dir));
    }
    lines
}

/// The parameter ranges of `seg` cut at `ts` (inside (0, 1)), dropping any piece [`EPS`] long or
/// shorter.
fn cuts(seg: &Seg2, mut ts: Vec<f64>) -> Vec<(f64, f64)> {
    ts.sort_by(f64::total_cmp);
    let len = length(seg);
    let starts = std::iter::once(0.0).chain(ts.iter().copied());
    let ends = ts.iter().copied().chain(std::iter::once(1.0));
    starts.zip(ends).filter(|&(t0, t1)| (t1 - t0) * len > EPS).collect()
}

/// Refuses a boundary of more than [`MAX_SEGMENTS`] segments, of segments other than lines and
/// arcs, or with a number that is not finite or out of range: a line end, an arc's centre, a
/// radius not positive, a start, or a sweep of more than a turn.
fn check_boundary(boundary: &Loop2) -> Result<()> {
    if boundary.segs.len() > MAX_SEGMENTS {
        return Err(invalid("a boundary of too many segments"));
    }
    if !boundary.segs.iter().all(|s| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })) {
        return Err(invalid("not supported yet: a boundary of segments other than lines and arcs"));
    }
    let finite = |p: Point2| p.x.is_finite() && p.y.is_finite();
    // Written so a NaN refuses too.
    let ok = |seg: &Seg2| match *seg {
        Seg2::Line { a, b } => finite(a) && finite(b),
        Seg2::Arc { center, radius, start, sweep } => {
            finite(center) && radius.is_finite() && radius > 0.0 && start.is_finite() && sweep.abs() <= TAU + EPS
        }
        _ => false,
    };
    if !boundary.segs.iter().all(ok) {
        return Err(invalid("a boundary number that is not finite or out of range"));
    }
    Ok(())
}

/// The parts of the plate's edge lying on a member's face; a point on several faces counts for
/// the lowest member.
///
/// Each boundary segment is cut where it crosses any member's side edges or a branch's start
/// line, and a piece is on a member when its midpoint is in that member's region. Consecutive
/// pieces on members join into runs, round past the boundary's start; the runs are listed from
/// the first piece on no member, and a boundary on members all the way round is one closed run.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn edge_runs(members: &[Member], boundary: &Loop2) -> Result<EdgeRuns> {
    validate(members)?;
    check_boundary(boundary)?;
    let lines: Vec<(Point2, Vec2)> = members.iter().flat_map(region_lines).collect();
    let mut per_member = vec![0.0; members.len()];
    // Each piece of the edge, and whether it is on a member.
    let mut pieces: Vec<(Seg2, bool)> = Vec::new();
    for seg in &boundary.segs {
        let ts = lines.iter().flat_map(|&(o, n)| crossings(seg, o, n)).collect();
        for (t0, t1) in cuts(seg, ts) {
            let p = piece(seg, t0, t1);
            let mid = seg.point_at(0.5 * (t0 + t1));
            let on = members.iter().position(|q| region_dist(mid, q) <= EPS);
            if let Some(len) = on.and_then(|i| per_member.get_mut(i)) {
                *len += length(&p);
            }
            pieces.push((p, on.is_some()));
        }
    }
    let run = |segs: Vec<Seg2>, closed: bool| EdgeRun { length: segs.iter().map(length).sum(), segs, closed };
    // Starting at a piece on no member, no run wraps past the end.
    let first_off = pieces.iter().position(|&(_, on)| !on);
    let mut runs = Vec::new();
    let mut cur = Vec::new();
    let rotated = pieces.iter().cycle().skip(first_off.unwrap_or(0));
    for &(p, on) in rotated.take(pieces.len()) {
        if on {
            cur.push(p);
        } else if !cur.is_empty() {
            runs.push(run(std::mem::take(&mut cur), false));
        }
    }
    if !cur.is_empty() {
        runs.push(run(cur, first_off.is_none()));
    }
    Ok(EdgeRuns { runs, per_member })
}

/// Each member's side edges inside the plate, outside the other members, and not on the
/// plate's edge.
///
/// A member's two side edges are taken over `±1.5 (reach + width)` along it for a through
/// member, from its start to `1.5 (reach + width)` for a branch. Each is cut where it crosses
/// the boundary and the other members' side edges and start lines, and a piece is kept when its
/// midpoint is inside the boundary, more than 0.5 mm from it, and outside every other member's
/// region; consecutive kept pieces join into one run. Runs are listed member by member, left side
/// edge first, each ascending along the member.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, more than
/// [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported yet),
/// and a boundary number that is not finite or out of range.
pub fn overhang_runs(members: &[Member], boundary: &Loop2) -> Result<Vec<OverhangRun>> {
    validate(members)?;
    check_boundary(boundary)?;
    let mut out = Vec::new();
    for (mi, m) in members.iter().enumerate() {
        let n = left(m.dir);
        let t1 = 1.5 * (m.reach + m.width);
        let t0 = if m.through { -t1 } else { m.start };
        if t1 <= t0 {
            continue;
        }
        let others = || members.iter().enumerate().filter(move |&(qi, _)| qi != mi);
        let lines: Vec<(Point2, Vec2)> = others().flat_map(|(_, q)| region_lines(q)).collect();
        for edge in [0.5, -0.5] {
            let off = n * (m.side + edge * m.width);
            let line = Seg2::Line { a: m.dir * t0 + off, b: m.dir * t1 + off };
            let along = |p: Point2| (p.dot(m.dir) - t0) / (t1 - t0);
            let mut ts: Vec<f64> = lines.iter().flat_map(|&(o, nq)| crossings(&line, o, nq)).collect();
            for seg in &boundary.segs {
                ts.extend(crossings(seg, off, n).iter().map(|&t| along(seg.point_at(t))));
                // Corners on the line, which crossings leave out.
                let on_line = |p: &Point2| (*p - off).dot(n).abs() <= EPS;
                ts.extend([seg.start(), seg.end()].iter().filter(|p| on_line(p)).map(|&p| along(p)));
            }
            ts.retain(|&t| t > 0.0 && t < 1.0);
            let mut runs = Vec::new();
            let mut cur: Option<(f64, f64)> = None;
            for (a, b) in cuts(&line, ts) {
                let mid = line.point_at(0.5 * (a + b));
                let keep = boundary.contains(mid)
                    && boundary.segs.iter().all(|s| seg_distance(s, mid) > OVERHANG_CLEAR)
                    && others().all(|(_, q)| region_dist(mid, q) > EPS);
                if keep {
                    cur = Some(cur.map_or((a, b), |(a0, _)| (a0, b)));
                } else {
                    runs.extend(cur.take());
                }
            }
            runs.extend(cur);
            out.extend(runs.into_iter().map(|(a, b)| {
                let seg = piece(&line, a, b);
                OverhangRun { length: length(&seg), seg, member: mi }
            }));
        }
    }
    Ok(out)
}

/// The area of the plate lying on member `i`'s face, without its sign: `boundary` (expected
/// counter-clockwise) clipped by the member's side edges, and a branch's start line, with
/// [`clip_half_plane`].
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, an `i` past the last
/// member, more than [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc
/// (not supported yet), and a boundary number that is not finite or out of range.
pub fn contact_area(members: &[Member], i: usize, boundary: &Loop2) -> Result<f64> {
    validate(members)?;
    check_boundary(boundary)?;
    let m = members.get(i).ok_or_else(|| invalid("a member index past the last member"))?;
    let on = region_lines(m).iter().try_fold(boundary.clone(), |l, &(o, n)| clip_half_plane(&l, o, n))?;
    Ok(on.signed_area().abs())
}

/// Thinnest gap (mm) under the plate that takes a packer.
pub const MIN_PACKER: f64 = 0.5;

/// The packer under the plate on member `i`: its band inside the plate, less the footprint of
/// every member whose face is nearer the plate (`gaps[q] < gaps[i]`), as disjoint pieces (convex
/// when the plate outline is). Empty when its gap is under [`MIN_PACKER`] or nothing is left;
/// stage 2 may join touching pieces into one body. Members with equal gaps don't clip each other,
/// so their packers overlap where their regions do; stage 2 decides between them.
///
/// `boundary` is clipped by member `i`'s side edges and a branch's start line. Then, for each
/// nearer member in member order, every piece is replaced by its non-empty clips to the three
/// parts of the plane outside that member: past its left side edge, past its right side edge, and,
/// for a branch, its band behind its start line. Pieces are listed in that order, so there are at
/// most 3^5 = 243 of them.
///
/// # Errors
///
/// `InvalidInput` for a member count or member number [`outline`] refuses, an `i` past the last
/// member, a gap count other than the member count, a gap that is negative or not finite, more
/// than [`MAX_SEGMENTS`] boundary segments, a segment other than a line or an arc (not supported
/// yet), and a boundary number that is not finite or out of range.
pub fn packer_region(members: &[Member], i: usize, gaps: &[f64], boundary: &Loop2) -> Result<Vec<Loop2>> {
    validate(members)?;
    check_boundary(boundary)?;
    if gaps.len() != members.len() {
        return Err(invalid("a gap count other than the member count"));
    }
    if !gaps.iter().all(|g| g.is_finite() && *g >= 0.0) {
        return Err(invalid("a gap that is negative or not finite"));
    }
    let (m, &gap) = members.get(i).zip(gaps.get(i)).ok_or_else(|| invalid("a member index past the last member"))?;
    if gap < MIN_PACKER {
        return Ok(Vec::new());
    }
    let clip = |l: &Loop2, lines: &[(Point2, Vec2)]| lines.iter().try_fold(l.clone(), |l, &(o, n)| clip_half_plane(&l, o, n));
    let mut pieces = vec![clip(boundary, &region_lines(m))?];
    pieces.retain(|p| !p.segs.is_empty());
    for (q, _) in members.iter().zip(gaps).filter(|&(_, &g)| g < gap) {
        let n = left(q.dir);
        let half = 0.5 * q.width;
        let mut outside = vec![vec![(n * (q.side + half), -n)], vec![(n * (q.side - half), n)]];
        if !q.through {
            let behind = (q.dir * q.start, q.dir);
            outside.push(region_lines(q).into_iter().take(2).chain([behind]).collect());
        }
        let mut next = Vec::new();
        for p in &pieces {
            for lines in &outside {
                let c = clip(p, lines)?;
                if !c.segs.is_empty() {
                    next.push(c);
                }
            }
        }
        pieces = next;
    }
    Ok(pieces)
}

#[cfg(test)]
#[path = "joint_plate_tests.rs"]
mod tests;
