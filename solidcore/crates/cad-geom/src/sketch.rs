//! The maths of a sketch segment ([`Seg2`]) and its plane ([`Plane`]) that a sweep path needs on
//! plain values: a segment's ends, points, end directions, reversal and polyline, and a plane's
//! normal and its map of sketch points and directions into space.
//!
//! One implementation: the applications' maths crate calls these for the same operations, and the
//! code moved here unchanged, operation for operation, so results are bit-identical.

use crate::rigid::Rigid2;
use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Seg2, Vec2, Vec3};

use crate::rational_piece::Along;

/// Below this length a vector has no direction (the applications' shared `EPS`, 1e-9 mm).
pub const DIRECTION_EPS: f64 = 1e-9;

fn len2d(v: Vec2) -> f64 {
    crate::det::hypot(v.x, v.y)
}

fn unit2(v: Vec2) -> Option<Vec2> {
    let l = len2d(v);
    (l > DIRECTION_EPS && l.is_finite()).then(|| v / l)
}

fn from_angle(a: f64) -> Vec2 {
    Vec2::new(crate::det::cos(a), crate::det::sin(a))
}

fn perp(v: Vec2) -> Vec2 {
    Vec2::new(-v.y, v.x)
}

fn lerp2(a: Vec2, b: Vec2, t: f64) -> Vec2 {
    a + (b - a) * t
}

pub(crate) fn cross3(a: Vec3, o: Vec3) -> Vec3 {
    Vec3::new(
        a.y * o.z - a.z * o.y,
        a.z * o.x - a.x * o.z,
        a.x * o.y - a.y * o.x,
    )
}

/// The length of `v`, as the square root of its dot product with itself.
pub(crate) fn len3(v: Vec3) -> f64 {
    crate::vector::dot(v.into(), v.into()).sqrt()
}

/// `v` scaled to length one; `None` for a length at or below [`DIRECTION_EPS`] or not finite.
pub(crate) fn unit3(v: Vec3) -> Option<Vec3> {
    let l = len3(v);
    (l > DIRECTION_EPS && l.is_finite()).then(|| v / l)
}

/// The control points a Bézier segment of degree `n` uses (`p[0..=n]`, `n` held to
/// 1…[`MAX_BEZIER_DEGREE`]).
pub fn bezier_controls(n: u8, p: &[Vec2; MAX_BEZIER_CTRL]) -> &[Vec2] {
    // The clamp keeps the range inside the array, so the whole array is never the answer.
    p.get(..=(n as usize).clamp(1, MAX_BEZIER_DEGREE))
        .unwrap_or(p)
}

/// De Casteljau on plane control points at `t`: the point, and the control points of the parts
/// before and after it.
pub fn casteljau(c: &[Vec2], t: f64) -> (Vec2, Vec<Vec2>, Vec<Vec2>) {
    let mut w = c.to_vec();
    let mut left = Vec::with_capacity(c.len());
    let mut right = Vec::with_capacity(c.len());
    while let Some(first) = w.first().copied() {
        left.push(first);
        if let Some(last) = w.last().copied() {
            right.push(last);
        }
        if w.len() == 1 {
            break;
        }
        w = w
            .windows(2)
            .map(|x| {
                if let [a, b] = x {
                    lerp2(*a, *b, t)
                } else {
                    Vec2::ZERO
                }
            })
            .collect();
    }
    right.reverse();
    (left.last().copied().unwrap_or(Vec2::ZERO), left, right)
}

/// Smallest radius, positive curve weight or absolute sweep accepted when checking a sketch curve.
pub const MIN_POSITIVE: f64 = 1e-12;

/// Check a circular arc's parameters and ends before using it as sketch geometry.
pub fn check_arc(
    center: Vec2,
    radius: f64,
    start: f64,
    sweep: f64,
    max_abs: f64,
) -> Result<(), &'static str> {
    use std::f64::consts::TAU;
    if ![center.x, center.y]
        .into_iter()
        .all(|v| v.is_finite() && v.abs() <= max_abs)
    {
        return Err("non-finite or excessive coordinate");
    }
    if !radius.is_finite() || !(MIN_POSITIVE..=max_abs).contains(&radius) {
        return Err("arc radius");
    }
    if !start.is_finite() || start.abs() > 1e6 {
        return Err("arc start angle");
    }
    if !sweep.is_finite() || !(MIN_POSITIVE..=TAU + 1e-12).contains(&sweep.abs()) {
        return Err("arc sweep");
    }
    let arc = Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    };
    if !seg_start(&arc).is_finite() || !seg_end(&arc).is_finite() {
        return Err("non-finite curve endpoint");
    }
    Ok(())
}

/// The exact box of a circular arc, from its two ends and every quarter turn it covers.
pub fn arc_bounds(center: Vec2, radius: f64, start: f64, sweep: f64) -> crate::Aabb2 {
    use crate::Aabb2;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let arc = Seg2::Arc {
        center,
        radius,
        start,
        sweep,
    };
    let mut bounds: Aabb2 = [seg_start(&arc), seg_end(&arc)].into_iter().collect();
    let quarters = [
        (0.0, Vec2::new(1.0, 0.0)),
        (FRAC_PI_2, Vec2::new(0.0, 1.0)),
        (PI, Vec2::new(-1.0, 0.0)),
        (3.0 * FRAC_PI_2, Vec2::new(0.0, -1.0)),
    ];
    for (at, way) in quarters {
        let along = if sweep >= 0.0 { at - start } else { start - at };
        if along.rem_euclid(TAU) <= sweep.abs() {
            bounds.add(center + way * radius);
        }
    }
    bounds
}

/// The exact box of a segment: a curve counts to its farthest point, not to its control points.
/// `None` for a Bézier curve of its own degree or with weights, a conic without a positive weight, and a segment
/// that is not finite.
pub fn seg_bounds(s: &Seg2) -> Option<crate::Aabb2> {
    // (a box leaves out points that are not finite, so they are looked for first)
    let usable = match *s {
        Seg2::Line { a, b } => a.is_finite() && b.is_finite(),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => center.is_finite() && [radius, start, sweep].iter().all(|v| v.is_finite()),
        Seg2::Conic { a, apex, b, w } => {
            [a, apex, b].iter().all(|p| p.is_finite()) && w.is_finite() && w > 0.0
        }
        Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].iter().all(|p| p.is_finite()),
        Seg2::Bezier { .. } | Seg2::Rational { .. } => false,
    };
    if !usable {
        return None;
    }
    let bounds = crate::profile::Seg2Geom::bounds(s);
    (bounds.min.is_finite() && bounds.max.is_finite()).then_some(bounds)
}

/// The size of the segments together: along the direction at `angle` (radians) and square to it.
/// `None` for no segments and for one without a box ([`seg_bounds`]).
pub fn segs_size(segs: &[Seg2], angle: f64) -> Option<Vec2> {
    let level = Rigid2::along_unit(from_angle(-angle), Vec2::ZERO);
    let mut bounds = crate::Aabb2::default();
    for s in segs {
        let b = seg_bounds(&level.seg(s))?;
        bounds.extend([b.min, b.max]);
    }
    (!bounds.is_empty()).then(|| bounds.max - bounds.min)
}

/// Where the segment starts.
pub fn seg_start(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, .. } | Seg2::Conic { a, .. } => a,
        Seg2::Cubic { p0, .. } => p0,
        Seg2::Bezier { p, .. } | Seg2::Rational { p, .. } => p[0],
        Seg2::Arc {
            center,
            radius,
            start,
            ..
        } => center + from_angle(start) * radius,
    }
}

/// Where the segment ends.
pub fn seg_end(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { b, .. } | Seg2::Conic { b, .. } => b,
        Seg2::Cubic { p3, .. } => p3,
        Seg2::Bezier { n, ref p } | Seg2::Rational { n, ref p, .. } => {
            bezier_controls(n, p).last().copied().unwrap_or(p[0])
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => center + from_angle(start + sweep) * radius,
    }
}

/// The point at parameter `t` (0…1).
pub fn seg_point_at(s: &Seg2, t: f64) -> Vec2 {
    match *s {
        Seg2::Line { a, b } => lerp2(a, b, t),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => center + from_angle(start + sweep * t) * radius,
        Seg2::Cubic { p0, p1, p2, p3 } => {
            let u = 1.0 - t;
            p0 * (u * u * u) + p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t)
        }
        Seg2::Conic { a, apex, b, w } => {
            let u = 1.0 - t;
            let d = u * u + 2.0 * w * u * t + t * t;
            (a * (u * u) + apex * (2.0 * w * u * t) + b * (t * t)) / d.max(1e-300)
        }
        Seg2::Bezier { n, ref p } => casteljau(bezier_controls(n, p), t).0,
        Seg2::Rational { n, ref p, ref w } => crate::rational_piece::point_at(n, p, w, t),
    }
}

/// The unit direction the segment leaves its start in (x for a segment with none).
pub fn seg_start_tangent(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, b } => unit2(b - a).unwrap_or(Vec2::X),
        Seg2::Arc { start, sweep, .. } => perp(from_angle(start)) * sweep.signum(),
        Seg2::Cubic { p0, p1, p2, .. } => {
            unit2(p1 - p0).or_else(|| unit2(p2 - p0)).unwrap_or(Vec2::X)
        }
        Seg2::Conic { a, apex, b, .. } => {
            unit2(apex - a).or_else(|| unit2(b - a)).unwrap_or(Vec2::X)
        }
        Seg2::Bezier { n, ref p } | Seg2::Rational { n, ref p, .. } => {
            let c = bezier_controls(n, p);
            let first = c.first().copied().unwrap_or(p[0]);
            c.iter()
                .skip(1)
                .find_map(|q| unit2(*q - first))
                .unwrap_or(Vec2::X)
        }
    }
}

/// The unit direction the segment arrives at its end in (x for a segment with none).
pub fn seg_end_tangent(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, b } => unit2(b - a).unwrap_or(Vec2::X),
        Seg2::Arc { start, sweep, .. } => perp(from_angle(start + sweep)) * sweep.signum(),
        Seg2::Cubic { p1, p2, p3, .. } => {
            unit2(p3 - p2).or_else(|| unit2(p3 - p1)).unwrap_or(Vec2::X)
        }
        Seg2::Conic { a, apex, b, .. } => {
            unit2(b - apex).or_else(|| unit2(b - a)).unwrap_or(Vec2::X)
        }
        Seg2::Bezier { n, ref p } | Seg2::Rational { n, ref p, .. } => {
            let c = bezier_controls(n, p);
            let last = c.last().copied().unwrap_or(p[0]);
            c.iter()
                .rev()
                .skip(1)
                .find_map(|q| unit2(last - *q))
                .unwrap_or(Vec2::X)
        }
    }
}

/// How far a closed outline turns at each segment's start, and along each segment (radians),
/// positive towards its inside: at a convex corner or along a boss's arc, whichever way round the
/// outline runs. An arc turns by its sweep; any other curve by the angle between its end
/// directions, so one that winds further than half a turn reads short.
#[must_use]
pub fn outline_turns(outline: &[Seg2]) -> Vec<(f64, f64)> {
    let between =
        |a: Vec2, b: Vec2| crate::det::atan2(a.x * b.y - a.y * b.x, a.x * b.x + a.y * b.y);
    let before = outline.iter().cycle().skip(outline.len().saturating_sub(1));
    let turns: Vec<(f64, f64)> = outline
        .iter()
        .zip(before)
        .map(|(s, before)| {
            let along = match *s {
                Seg2::Line { .. } => 0.0,
                Seg2::Arc { sweep, .. } => sweep,
                _ => between(seg_start_tangent(s), seg_end_tangent(s)),
            };
            (
                between(seg_end_tangent(before), seg_start_tangent(s)),
                along,
            )
        })
        .collect();
    // Once round is a whole turn, the way the outline runs.
    let round: f64 = turns.iter().map(|(at, along)| at + along).sum();
    let way = if round < 0.0 { -1.0 } else { 1.0 };
    turns
        .into_iter()
        .map(|(at, along)| (at * way, along * way))
        .collect()
}

/// Where each segment of a closed outline that is no line turns along its way, and how far there
/// (radians, signed as in [`outline_turns`]): a run of places a small part of the curve apart, so
/// that a curve reads as the short lines it could be drawn as.
#[must_use]
pub fn outline_bends(outline: &[Seg2]) -> Vec<Vec<(Vec2, f64)>> {
    const PIECES: usize = 32;
    // Its area is negative where the outline runs clockwise.
    let area: f64 = outline
        .iter()
        .flat_map(|s| {
            let at = |i: usize| seg_point_at(s, i as f64 / PIECES as f64);
            (0..PIECES).map(move |i| (at(i), at(i + 1)))
        })
        .map(|(a, b)| a.x * b.y - a.y * b.x)
        .sum();
    let way = if area < 0.0 { -1.0 } else { 1.0 };
    outline
        .iter()
        .map(|s| {
            if matches!(s, Seg2::Line { .. }) {
                return Vec::new();
            }
            let places: Vec<Vec2> = (0..=PIECES)
                .map(|i| seg_point_at(s, i as f64 / PIECES as f64))
                .collect();
            places
                .windows(3)
                .filter_map(|w| {
                    let [a, b, c] = *w else { return None };
                    let (d, e) = (b - a, c - b);
                    let turn = crate::det::atan2(d.x * e.y - d.y * e.x, d.x * e.x + d.y * e.y);
                    Some((b, turn * way))
                })
                .collect()
        })
        .collect()
}

/// The most that a run of an outline turns inwards (radians) within a length of `within` along it:
/// `path` its places in order and how far it turns at each, signed as in [`outline_turns`]. A sharp
/// corner reads as its whole turn, a curve of radius `r` as `within / r` at most.
#[must_use]
pub fn turns_in_within(path: &[(Vec2, f64)], within: f64) -> f64 {
    let mut most = 0.0_f64;
    for (i, &(from, _)) in path.iter().enumerate() {
        let (mut before, mut length, mut turned) = (from, 0.0, 0.0);
        for &(p, turn) in path.iter().skip(i) {
            length += len2d(p - before);
            if length > within {
                break;
            }
            before = p;
            turned -= turn;
            most = most.max(turned);
        }
    }
    most
}

/// The segment the other way round.
pub fn seg_reversed(s: &Seg2) -> Seg2 {
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => Seg2::Arc {
            center,
            radius,
            start: start + sweep,
            sweep: -sweep,
        },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0: p3,
            p1: p2,
            p2: p1,
            p3: p0,
        },
        Seg2::Conic { a, apex, b, w } => Seg2::Conic {
            a: b,
            apex,
            b: a,
            w,
        },
        Seg2::Bezier { n, ref p } => {
            let mut q = *p;
            let k = (n as usize).clamp(1, MAX_BEZIER_DEGREE);
            if let Some(r) = q.get_mut(..=k) {
                r.reverse();
            }
            Seg2::Bezier { n, p: q }
        }
        Seg2::Rational { n, ref p, ref w } => crate::rational_piece::reversed(n, p, w),
    }
}

/// How many chords (fractional) keep a polyline of the segment within `tol` of it.
pub fn seg_chords(s: &Seg2, tol: f64) -> f64 {
    // A chord over 1/k of t strays at most an eighth of the second derivative's bound over k².
    let bound = |d2: f64| (d2 / (8.0 * tol)).sqrt();
    match *s {
        Seg2::Line { .. } => 1.0,
        Seg2::Arc { radius, sweep, .. } => {
            sweep.abs()
                / if tol < radius {
                    2.0 * crate::det::acos((1.0 - tol / radius).clamp(-1.0, 1.0))
                } else {
                    std::f64::consts::TAU / 8.0
                }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => {
            bound(len2d(p0 - p1 * 2.0 + p2).max(len2d(p1 - p2 * 2.0 + p3)) * 6.0)
        }
        Seg2::Conic { a, apex, b, w } => bound(len2d(a - apex * 2.0 + b) * 2.0 * w.max(1.0)),
        Seg2::Bezier { n, ref p } => {
            // Second derivative ≤ n(n−1) × the largest second difference of the controls.
            let c = bezier_controls(n, p);
            bound(
                c.windows(3)
                    .map(|w| {
                        if let [a, b, c] = w {
                            len2d(*a - *b * 2.0 + *c)
                        } else {
                            0.0
                        }
                    })
                    .fold(0.0, f64::max)
                    * f64::from(n)
                    * (f64::from(n) - 1.0),
            )
        }
        Seg2::Rational { n, ref p, ref w } => crate::rational_piece::chords(n, p, w, tol),
    }
}

/// The tolerance [`seg_polyline`] keeps to: an arc's at least a millionth of its radius, and none
/// below 1e-9.
fn polyline_tol(s: &Seg2, tol: f64) -> f64 {
    let tol = match *s {
        Seg2::Arc { radius, .. } => tol.max(radius.abs() * 1e-6),
        _ => tol,
    };
    tol.max(1e-9)
}

/// How many equal steps of its parameter [`seg_polyline`] takes along a segment, every chord
/// within `tol` of it. A rational piece is not divided evenly as a whole: each of its parts is
/// ([`rational_steps`]).
pub fn seg_polyline_steps(s: &Seg2, tol: f64) -> usize {
    if matches!(*s, Seg2::Line { .. }) {
        return 1;
    }
    (seg_chords(s, polyline_tol(s, tol)).ceil() as usize).clamp(2, 4096)
}

/// The parts [`seg_polyline`] divides a rational piece into, in order: each with how many equal
/// steps of its own parameter it takes, and how it runs along the piece. `None` for any other
/// segment, which takes [`seg_polyline_steps`] equal steps as a whole.
pub(crate) fn rational_steps(s: &Seg2, tol: f64) -> Option<Vec<(Seg2, usize, Along)>> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    let (balanced, r) = crate::rational_piece::balanced_by(n, p, w);
    Some(rational_parts(&balanced, Along::WHOLE.scaled(r), polyline_tol(s, tol)).0)
}

/// The parameters of the points [`seg_polyline`] gives for the same `tol`, one each, from 0 to 1.
pub fn seg_polyline_params(s: &Seg2, tol: f64) -> Vec<f64> {
    if let Some(parts) = rational_steps(s, tol) {
        let mut out = vec![0.0];
        for (_, k, along) in parts {
            out.extend((1..=k).map(|i| along.at(i as f64 / k as f64)));
        }
        return out;
    }
    let n = seg_polyline_steps(s, tol);
    (0..=n).map(|i| i as f64 / n as f64).collect()
}

/// Points along the segment from its start to its end, every chord within `tol` of it.
pub fn seg_polyline(s: &Seg2, tol: f64) -> Vec<Vec2> {
    if let Seg2::Line { a, b } = *s {
        return vec![a, b];
    }
    if let Some(parts) = rational_steps(s, tol) {
        let mut out = vec![rational_end(s, false)];
        for (piece, k, _) in parts {
            out.extend((1..k).map(|i| seg_point_at(&piece, i as f64 / k as f64)));
            out.push(rational_end(&piece, true));
        }
        return out;
    }
    let n = seg_polyline_steps(s, tol);
    (0..=n)
        .map(|i| seg_point_at(s, i as f64 / n as f64))
        .collect()
}

/// A rational piece (already [`crate::rational_piece::balanced`]) in order along it as parts, each
/// with its chord count and how it runs along what the piece itself runs `along`, every chord
/// within `tol` in at most 4096 chords in all, as for every kind; and whether the parts asked for
/// more than 4096 (the tolerance then not met). A piece whose bound asks for more than 64 even
/// chords is halved and each half balanced ([`crate::rational_piece::halves_along`]), each half's
/// own bound counting its chords: weights far apart crowd a piece's curve into slivers of its
/// parameter, where its bound (which grows with the spread of its weights) asks for many times the
/// chords the curve needs, and balanced halves carry the crowding into their middles, where their
/// bounds fall towards the curve's own (#34064). Halving stops 48 times down or at 1024 parts. Parts
/// that still ask for more than 4096 chords in all share them: one each, the rest in proportion to
/// what each asks beyond one.
pub(crate) fn rational_parts(
    s: &Seg2,
    along: Along,
    tol: f64,
) -> (Vec<(Seg2, usize, Along)>, bool) {
    const CAP: usize = 4096;
    let tol = tol.max(1e-9);
    let mut parts: Vec<(Seg2, usize, Along)> = Vec::new();
    let mut stack = vec![((*s, along), 48u8)];
    while let Some(((piece, along), depth)) = stack.pop() {
        let chords = seg_chords(&piece, tol);
        if chords > 64.0
            && depth > 0
            && parts.len() + stack.len() < 1023
            && let Some((a, b)) = crate::rational_piece::halves_along(&piece, along)
        {
            stack.push((b, depth - 1));
            stack.push((a, depth - 1));
            continue;
        }
        let asked = if chords.is_finite() {
            chords.ceil().clamp(1.0, CAP as f64) as usize
        } else {
            CAP
        };
        parts.push((piece, asked, along));
    }
    if let [(_, asked, _)] = parts.as_mut_slice() {
        *asked = (*asked).max(2);
    }
    let beyond: usize = parts.iter().map(|(_, k, _)| k - 1).sum();
    let capped = parts.len() + beyond > CAP;
    if capped {
        let room = CAP.saturating_sub(parts.len());
        for (_, asked, _) in &mut parts {
            *asked = 1 + ((*asked - 1) as f64 * room as f64 / beyond as f64).floor() as usize;
        }
    }
    (parts, capped)
}

/// A rational piece's first or last control point: its end exactly (an evaluation divides by
/// the end weight, and rounds).
fn rational_end(s: &Seg2, last: bool) -> Vec2 {
    match *s {
        Seg2::Rational { n, ref p, .. } => {
            let i = if last { usize::from(n) } else { 0 };
            p.get(i)
                .copied()
                .unwrap_or_else(|| seg_point_at(s, if last { 1.0 } else { 0.0 }))
        }
        _ => seg_point_at(s, if last { 1.0 } else { 0.0 }),
    }
}

/// A box `(low, high)` round every point [`seg_point_at`] gives on the segment for `t` in 0…1,
/// before round-off: a line's ends, an arc's whole circle, the control points of a cubic, of a
/// Bézier (all its slots), of a conic of weight >= 0 and of a rational piece of weights >= 0 (its
/// own slots; each point is a mix of them with weights >= 0 that sum to 1). `None` when one of
/// those is not finite, or for a conic or a rational piece of another weight.
pub fn seg_hull(s: &Seg2) -> Option<(Vec2, Vec2)> {
    let mut low = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut high = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    let mut add = |p: Vec2| {
        if !p.is_finite() {
            return None;
        }
        low = Vec2::new(low.x.min(p.x), low.y.min(p.y));
        high = Vec2::new(high.x.max(p.x), high.y.max(p.y));
        Some(())
    };
    match *s {
        Seg2::Line { a, b } => [a, b].into_iter().try_for_each(&mut add)?,
        Seg2::Arc { center, radius, .. } => {
            let r = Vec2::new(radius.abs(), radius.abs());
            [center - r, center + r]
                .into_iter()
                .try_for_each(&mut add)?;
        }
        Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].into_iter().try_for_each(&mut add)?,
        Seg2::Conic { a, apex, b, w } if w >= 0.0 && w.is_finite() => {
            [a, apex, b].into_iter().try_for_each(&mut add)?;
        }
        Seg2::Bezier { p, .. } => p.into_iter().try_for_each(&mut add)?,
        // Positive weights: each point is a mix of the controls with weights >= 0 summing to 1.
        // Only the piece's own controls and weights: the slots past its degree are unused.
        Seg2::Rational { n, p, w }
            if w.iter()
                .take(usize::from(n) + 1)
                .all(|k| *k >= 0.0 && k.is_finite()) =>
        {
            p.into_iter()
                .take(usize::from(n) + 1)
                .try_for_each(&mut add)?;
        }
        Seg2::Conic { .. } | Seg2::Rational { .. } => return None,
    }
    Some((low, high))
}

/// The box round the segments' [`seg_hull`]s, grown by `pad` and by 1e-9 of (1 + its largest
/// coordinate) for the round-off of the points: every point [`seg_point_at`] computes on them
/// for `t` in 0…1 lies in it at least `pad` from its sides. `None` for no segment, a segment
/// without a hull, or a box that is not finite.
pub fn segs_reach(segs: &[Seg2], pad: f64) -> Option<(Vec2, Vec2)> {
    let mut low = Vec2::new(f64::INFINITY, f64::INFINITY);
    let mut high = Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for s in segs {
        let (l, h) = seg_hull(s)?;
        low = Vec2::new(low.x.min(l.x), low.y.min(l.y));
        high = Vec2::new(high.x.max(h.x), high.y.max(h.y));
    }
    let extent = [low.x, low.y, high.x, high.y]
        .into_iter()
        .fold(0.0, |m: f64, v| m.max(v.abs()));
    let d = pad + 1e-9 * (1.0 + extent);
    let (low, high) = (low - Vec2::new(d, d), high + Vec2::new(d, d));
    (low.x <= high.x && low.y <= high.y && low.is_finite() && high.is_finite())
        .then_some((low, high))
}

/// Whether a point [`seg_point_at`] computes on `s` can lie within `near` of a point on `other`:
/// `false` only when the boxes round them ([`segs_reach`], the one of `other` grown by `near`)
/// are apart, so no point of `s` comes that close to `other`. `true` when either has no box, as
/// nothing can then be ruled out.
pub fn segs_may_meet(s: &Seg2, other: &Seg2, near: f64) -> bool {
    let (Some((low, high)), Some((other_low, other_high))) = (
        segs_reach(std::slice::from_ref(s), 0.0),
        segs_reach(std::slice::from_ref(other), near),
    ) else {
        return true;
    };
    low.x <= other_high.x && other_low.x <= high.x && low.y <= other_high.y && other_low.y <= high.y
}

/// The plane through `origin` with the given axes, re-orthonormalised; `None` if degenerate.
pub fn plane_new(origin: Vec3, x: Vec3, y: Vec3) -> Option<Plane> {
    let x = unit3(x)?;
    let n = unit3(cross3(x, y))?;
    let y = unit3(cross3(n, x))?;
    origin.is_finite().then_some(Plane { origin, x, y })
}

/// The plane's normal, x × y.
pub fn plane_normal(p: &Plane) -> Vec3 {
    cross3(p.x, p.y)
}

/// The sketch point `q` in space.
pub fn plane_to_world(p: &Plane, q: Vec2) -> Vec3 {
    p.origin + p.x * q.x + p.y * q.y
}

/// The sketch direction `d` in space.
pub fn plane_dir_to_world(p: &Plane, d: Vec2) -> Vec3 {
    p.x * d.x + p.y * d.y
}

/// The sketch point `q` in space as a homogeneous point of weight `w`: `[x·w, y·w, z·w, w]`, the
/// form a rational spline's control points take.
pub fn plane_to_world_weighted(p: &Plane, q: Vec2, w: f64) -> [f64; 4] {
    let r = plane_to_world(p, q);
    [r.x * w, r.y * w, r.z * w, w]
}

/// Which of plane `p`'s three frame planes faces the direction `toward` most squarely, as the
/// plane through `through`: 0 is `p`'s own (its x and y), 1 the plane of its y and normal, 2 that
/// of its normal and x, each kept right-handed (normal x, then y). `p`'s own wins unless another
/// faces `toward` by more than `margin` in the size of the cosine, so a direction at the same
/// angle to all three (an iso view's) keeps it. 3D sketching draws a click that snaps to nothing
/// on this plane, `toward` being the view's direction back to the eye (#19426). `None` when
/// `toward` is not finite or `through` is not.
pub fn plane_frame_facing(
    p: &Plane,
    toward: Vec3,
    through: Vec3,
    margin: f64,
) -> Option<(usize, Plane)> {
    if !toward.is_finite() {
        return None;
    }
    let n = plane_normal(p);
    let square = |axis: Vec3| crate::vector::dot(axis.into(), toward.into()).abs();
    let (own, side_x, side_y) = (square(n), square(p.x), square(p.y));
    let (which, best) = if side_x >= side_y {
        (1, side_x)
    } else {
        (2, side_y)
    };
    let which = if best > own + margin { which } else { 0 };
    let (u, v) = match which {
        1 => (p.y, n),
        2 => (n, p.x),
        _ => (p.x, p.y),
    };
    Some((which, plane_new(through, u, v)?))
}

/// The plane turned over: the same origin and x axis, y reversed, so a turn that is clockwise
/// on `p` is counter-clockwise on it.
pub fn plane_turned_over(p: &Plane) -> Plane {
    Plane {
        origin: p.origin,
        x: p.x,
        y: p.y * -1.0,
    }
}

/// The unit direction of a rectangle's first edge, from its first point to its second: the x
/// axis where the two coincide and the edge has no direction yet.
fn edge_dir(first: Vec2, edge: Vec2) -> Vec2 {
    crate::vec_geom::Vec2Geom::normalized(edge - first).unwrap_or(Vec2::X)
}

/// The side of the edge line a value sits on: `-1.0` where it is below, `1.0` on it or above.
fn sign(x: f64) -> f64 {
    if x < 0.0 { -1.0 } else { 1.0 }
}

/// The third corner of a three-point rectangle whose Width box holds a typed value (#29733):
/// the cursor's foot on the line through the rectangle's first point `first` and its second
/// point `edge`, kept at the cursor's place along the edge and moved `width` across the line on
/// the cursor's side.
pub fn corner_at_width(first: Vec2, edge: Vec2, cursor: Vec2, width: f64) -> Vec2 {
    let u = edge_dir(first, edge);
    let n = perp(u);
    let across = crate::vec_geom::Vec2Geom::dot(n, cursor - first);
    first + u * crate::vec_geom::Vec2Geom::dot(u, cursor - first) + n * (width * sign(across))
}

/// How far `p` reaches across the line through a three-point rectangle's first point `first`
/// and its second point `edge` (#29733): the signed width its box shows while the third point
/// is placed, positive on the side the edge's perpendicular points to.
pub fn width_across(first: Vec2, edge: Vec2, p: Vec2) -> f64 {
    let n = perp(edge_dir(first, edge));
    crate::vec_geom::Vec2Geom::dot(n, p - first)
}

/// The radius at which rounded corners use up the whole of the line between them. `line` runs
/// from its first end to its second, and `rounds` has, for an end where an arc tangent to the line
/// begins, the point where that arc's two lines meet and the arc's radius now; every arc grows to
/// one radius. An arc scales about that meeting point, so its end of the line moves along the line
/// in proportion to the radius, and the length left falls evenly with it. `None` where no radius
/// uses the line up.
pub fn radius_using_up_line(line: [Vec2; 2], rounds: [Option<(Vec2, f64)>; 2]) -> Option<f64> {
    let [from, to] = line;
    let dir = line_direction(from, to)?;
    // At radius r the line is `whole - r * per_mm` long.
    let (mut whole, mut per_mm) = (along(to - from, dir), 0.0);
    for (end, inward, round) in [(from, 1.0, rounds[0]), (to, -1.0, rounds[1])] {
        if let Some((corner, radius)) = round {
            let used = inward * along(end - corner, dir);
            whole += used;
            per_mm += used / radius;
        }
    }
    Some(whole / per_mm).filter(|r| per_mm > 0.0 && r.is_finite() && *r > 0.0)
}

/// The unit direction of the line from `a` to `b`, as a sketch's infinite line through them
/// runs; `None` where they coincide.
pub fn line_direction(a: Vec2, b: Vec2) -> Option<Vec2> {
    crate::vec_geom::Vec2Geom::normalized(b - a)
}

/// How far `v` reaches along the unit direction `d` (`v · d`): what moving a point along `d`
/// changes a value whose gradient on the point is `v` by, per unit moved.
pub fn along(v: Vec2, d: Vec2) -> f64 {
    crate::vec_geom::Vec2Geom::dot(v, d)
}

/// The sine of the angle at which a line along the unit direction `d` through `p` meets the segment
/// `length` long from `origin` along the unit direction `dir`, whichever way either runs. `None`
/// where `p` is farther than `tol` from the segment, or where the sine is `tol` or less.
pub fn sine_onto_segment(
    p: Vec2,
    d: Vec2,
    origin: Vec2,
    dir: Vec2,
    length: f64,
    tol: f64,
) -> Option<f64> {
    use crate::vec_geom::Vec2Geom;
    let sine = Vec2Geom::cross(dir, d).abs();
    let reach = Vec2Geom::dot(p - origin, dir);
    let on =
        Vec2Geom::cross(dir, p - origin).abs() <= tol && reach >= -tol && reach <= length + tol;
    (on && sine > tol).then_some(sine)
}

/// The end of the segment from `a` to `b` that `p` lies clearly past along the segment, or `None`
/// when `p` lies beside it: between the perpendiculars through its ends, and a tenth of its length
/// past them, so it takes a clear pull past an end to leave. A dimension's text placed beside a
/// line measures the line itself; pulled past an end it measures something else (the sketch
/// Dimension tool's horizontal or vertical distance, a drawing cylinder's diameter). `None` too
/// where `a` and `b` coincide or `p` can't be read along the segment.
pub fn end_passed(a: Vec2, b: Vec2, p: Vec2) -> Option<Vec2> {
    let d = b - a;
    let len = crate::vec_geom::Vec2Geom::len(d);
    let along = crate::vec_geom::Vec2Geom::dot(p - a, d) / len;
    let margin = len / 10.0;
    if !along.is_finite() || (-margin..=len + margin).contains(&along) {
        None
    } else if along < 0.0 {
        Some(a)
    } else {
        Some(b)
    }
}

/// `p` slid along the line from `a` to `b` by half the gap between them: a step on the scale of
/// the line's own points, so that what reads a point's slide only to second order changes by a
/// measurable amount. `None` where `a` and `b` coincide.
pub fn slid_along(a: Vec2, b: Vec2, p: Vec2) -> Option<Vec2> {
    let d = line_direction(a, b)?;
    Some(p + d * (0.5 * crate::vec_geom::Vec2Geom::dist(a, b)))
}

/// How far apart `a` and `b` are and the unit direction from `a` towards `b` it is measured in.
/// Along the unit direction `dir` when one is given (a horizontal or vertical dimension): the
/// size of their offset along it, in `dir` or its reverse, whichever faces `b` (`dir` where they
/// are level along it). Without `dir`: the distance between them, along the line from `a` to
/// `b` (+x where they coincide).
pub fn apart_along(a: Vec2, b: Vec2, dir: Option<Vec2>) -> (f64, Vec2) {
    match dir {
        Some(d) => {
            let offset = crate::vec_geom::Vec2Geom::dot(b - a, d);
            (offset.abs(), if offset < 0.0 { -d } else { d })
        }
        None => (
            crate::vec_geom::Vec2Geom::dist(a, b),
            line_direction(a, b).unwrap_or(Vec2::X),
        ),
    }
}

/// The first of `points` that lies farthest back along the unit direction `dir`, and the first
/// that lies farthest forward: the two ends of their reach along it. `None` for no points.
pub fn extent_along(points: &[Vec2], dir: Vec2) -> Option<(Vec2, Vec2)> {
    let at = |p: &Vec2| crate::vec_geom::Vec2Geom::dot(*p, dir);
    let mut ends: Option<(Vec2, Vec2)> = None;
    for p in points {
        ends = Some(match ends {
            None => (*p, *p),
            Some((back, front)) => (
                if at(p) < at(&back) { *p } else { back },
                if at(p) > at(&front) { *p } else { front },
            ),
        });
    }
    ends
}

/// Where the line through `origin` along the unit direction `d` meets the circle at `centre` of
/// radius `radius`: its two meetings, the first one back along `d`, or `None` where the line
/// misses the circle. Worked from the centre's distance across the line, so a centre far along
/// the line keeps the small gap between that distance and the radius, which the square of the
/// distance along the line would round away (tangency-labs/solidcore#3598).
pub fn line_meets_circle(origin: Vec2, d: Vec2, centre: Vec2, radius: f64) -> Option<[Vec2; 2]> {
    let to = centre - origin;
    let across = (d.x * to.y - d.y * to.x).abs();
    let foot = origin + d * (d.x * to.x + d.y * to.y);
    let gap = (radius - across) * (radius + across);
    if !(gap >= 0.0 && gap.is_finite()) {
        return None;
    }
    let half = d * gap.sqrt();
    Some([foot - half, foot + half])
}

/// Where the line through `a` and `b` only touches the circle at `centre` of radius `radius`:
/// the foot of the centre on the line, when the centre lies within `tol` of `radius` from it.
/// `None` where the line misses the circle or cuts it more deeply than that, or where `a` and
/// `b` coincide. A hole tangent to the straight edge of its face meets it here
/// (tangency-labs/solidcraft#34281).
pub fn line_touches_circle(a: Vec2, b: Vec2, centre: Vec2, radius: f64, tol: f64) -> Option<Vec2> {
    let d = line_direction(a, b)?;
    let to = centre - a;
    let across = (d.x * to.y - d.y * to.x).abs();
    if !matches!(
        (across - radius).abs().partial_cmp(&tol),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    ) {
        return None;
    }
    Some(a + d * (d.x * to.x + d.y * to.y))
}

/// Where the circle at `a` of radius `ra` and the circle at `b` of radius `rb` only touch: each
/// outside the other with their centres `ra + rb` apart, or one inside the other with their
/// centres `|ra - rb|` apart, within `tol`. The point lies on the line through both centres.
/// `None` for circles that miss or cross each other, and for centres within `tol` of each other
/// (concentric circles touch nowhere at one point: equal ones overlap).
pub fn circles_touch(a: Vec2, ra: f64, b: Vec2, rb: f64, tol: f64) -> Option<Vec2> {
    let delta = b - a;
    let apart = crate::det::hypot(delta.x, delta.y);
    if !(apart > tol && apart.is_finite()) {
        return None;
    }
    let d = delta * (1.0 / apart);
    if (apart - (ra + rb)).abs() <= tol {
        Some(a + d * ra)
    } else if (apart - (ra - rb).abs()).abs() <= tol {
        // One inside the other: they touch on the side the inner one lies towards.
        Some(if ra >= rb { a + d * ra } else { a - d * ra })
    } else {
        None
    }
}

/// `segs`, a closed loop, with each end that the sketch solver left a hair past the line through
/// `origin` along the unit `d` moved onto it (tangency-labs/solidcore#3598): a revolve's profile
/// whose ellipse or arc ends just to the wrong side of its axis. Only a junction beside a curve
/// moves (a corner between two lines is the caller's), and only one past the line: on the other
/// side from the loop's point farthest from it, less than `reach` away. A loop that stops short
/// of the line keeps its gap. The junction goes to the foot of the line, or, beside an arc, to
/// where the arc's circle meets the line ([`line_meets_circle`]), so the arc keeps its circle. A
/// junction stays as drawn between two arcs, where the circle misses the line or meets it
/// `reach` or more away, and, with the junction at its segment's other end, where a rebuilt
/// segment would end more than `on_line` off the line, run the other way or be no longer than
/// `on_line` (a short arc wholly past the line).
pub fn loop_ends_onto_line(
    segs: &[Seg2],
    origin: Vec2,
    d: Vec2,
    reach: f64,
    on_line: f64,
) -> Vec<Seg2> {
    use crate::vec_geom::Vec2Geom;
    let across = |p: Vec2| d.cross(p - origin);
    let side = segs
        .iter()
        .flat_map(|s| [seg_start(s), seg_point_at(s, 0.5)])
        .map(across)
        .fold(0.0_f64, |far, s| if s.abs() > far.abs() { s } else { far });
    let n = segs.len();
    // Where each junction (the end of segment i, the start of the next) would go, worked from the
    // loop as drawn.
    let moves: Vec<Option<Vec2>> = (0..n)
        .map(|i| {
            let (Some(&s), Some(&t)) = (segs.get(i), segs.get((i + 1) % n)) else {
                return None;
            };
            let p = seg_end(&s);
            let past = -across(p) * side.signum();
            if n < 2
                || matches!((s, t), (Seg2::Line { .. }, Seg2::Line { .. }))
                || !(past > 0.0 && past < reach)
            {
                return None;
            }
            let q = match (s, t) {
                (Seg2::Arc { .. }, Seg2::Arc { .. }) => return None,
                (Seg2::Arc { center, radius, .. }, _) | (_, Seg2::Arc { center, radius, .. }) => {
                    let [q0, q1] = line_meets_circle(origin, d, center, radius)?;
                    if q0.dist(p) <= q1.dist(p) { q0 } else { q1 }
                }
                _ => origin + d * d.dot(p - origin),
            };
            (q.dist(p) < reach && seg_start(&t).dist(q) < reach).then_some(q)
        })
        .collect();
    with_junctions_at(segs, moves, on_line, |_, e| across(e).abs())
}

/// `segs`, a closed loop, with each corner that lies within `reach` of one of `lines` (each from
/// one point to another) but not on it moved onto the nearest of them (#37952): the outline of a
/// cut read from a solid turns where it crosses a sheet metal bend's line only to the rounding of
/// the curves it is read from, and the planar booleans would draw the pieces on the line's two
/// sides part of the way to it, each a little differently. A corner goes to the foot of the line,
/// or, beside an arc, to where the arc's circle meets the line ([`line_meets_circle`]), so the arc
/// keeps its circle. A corner within `on_line` of a line stays as it is, and so does one between
/// two arcs, one whose circle meets the line farther than `reach` away or not at all, and, with
/// the corner at its segment's other end, one that would turn a segment back or leave it no longer
/// than `on_line`.
pub fn loop_corners_onto_lines(
    segs: &[Seg2],
    lines: &[[Vec2; 2]],
    reach: f64,
    on_line: f64,
) -> Vec<Seg2> {
    use crate::vec_geom::Vec2Geom;
    let n = segs.len();
    // The line nearest `p` that it lies beside: how far off it is, where it starts and its way.
    let nearest = |p: Vec2| {
        lines
            .iter()
            .filter_map(|&[a, b]| {
                let d = (b - a).normalized()?;
                let along = (p - a).dot(d);
                (-reach..=a.dist(b) + reach)
                    .contains(&along)
                    .then(|| (d.cross(p - a).abs(), a, d))
            })
            .min_by(|x, y| x.0.total_cmp(&y.0))
    };
    let moves: Vec<Option<Vec2>> = (0..n)
        .map(|i| {
            let (&s, &t) = (segs.get(i)?, segs.get((i + 1) % n)?);
            let p = seg_end(&s);
            let (off, a, d) = nearest(p)?;
            if !(off > on_line && off <= reach) {
                return None;
            }
            let q = match (s, t) {
                (Seg2::Arc { .. }, Seg2::Arc { .. }) => return None,
                (Seg2::Arc { center, radius, .. }, _) | (_, Seg2::Arc { center, radius, .. }) => {
                    let [q0, q1] = line_meets_circle(a, d, center, radius)?;
                    if q0.dist(p) <= q1.dist(p) { q0 } else { q1 }
                }
                _ => a + d * d.dot(p - a),
            };
            (q.dist(p) <= reach && seg_start(&t).dist(q) <= 2.0 * reach).then_some(q)
        })
        .collect();
    if moves.iter().all(Option::is_none) {
        return segs.to_vec();
    }
    with_junctions_at(segs, moves, on_line, Vec2Geom::dist)
}

/// Whether all of `s` lies within `reach` of its start: a curve by its controls, which it stays
/// between, an arc by its far end or, past half a turn, its diameter.
fn stays_within(s: &Seg2, reach: f64) -> bool {
    use crate::vec_geom::Vec2Geom;
    let from = seg_start(s);
    let near = |p: Vec2| p.dist(from) <= reach;
    match *s {
        Seg2::Line { b, .. } => near(b),
        Seg2::Arc { radius, sweep, .. } => {
            if sweep.abs() <= std::f64::consts::PI {
                near(seg_end(s))
            } else {
                2.0 * radius <= reach
            }
        }
        Seg2::Cubic { p1, p2, p3, .. } => near(p1) && near(p2) && near(p3),
        // With a weight below zero it runs outside its controls.
        Seg2::Conic { apex, b, w, .. } => w >= 0.0 && near(apex) && near(b),
        Seg2::Bezier { n, p } => p.iter().take(n as usize + 1).all(|c| near(*c)),
        Seg2::Rational { n, p, w } => p
            .iter()
            .zip(&w)
            .take(n as usize + 1)
            .all(|(c, k)| *k >= 0.0 && near(*c)),
    }
}

/// `segs`, a closed loop, without the segments no longer than `reach` (their ends, and a curve's
/// controls, within it of where they start): the one before or after such a segment runs on to its
/// other end instead. Two walls of a cut that all but meet leave such an edge in its outline, and
/// planar booleans that take points `reach` apart for one lost a piece of the sheet beside it
/// (#41748). A segment stays between two arcs, which can't run on and keep their circles, and where
/// the one before would run on more than `reach` in all or be left as short itself. A loop with fewer
/// than two longer ones stays as it is.
pub fn loop_without_short_pieces(segs: &[Seg2], reach: f64) -> Vec<Seg2> {
    use crate::vec_geom::Vec2Geom;
    let short = |s: &Seg2| stays_within(s, reach);
    if !segs.iter().any(short) || segs.iter().filter(|s| !short(s)).nth(1).is_none() {
        return segs.to_vec();
    }
    // From a segment that stays, so that each short one has one before it.
    let mut turned = segs.to_vec();
    turned.rotate_left(segs.iter().position(|s| !short(s)).unwrap_or(0));
    let arc = |s: &Seg2| matches!(s, Seg2::Arc { .. });
    let mut out: Vec<Seg2> = Vec::with_capacity(turned.len());
    let mut on_from: Option<Vec2> = None;
    // Where the last segment laid ends as drawn.
    let mut drawn_to = Vec2::ZERO;
    let n = turned.len();
    for (k, s) in turned.iter().enumerate() {
        let from = on_from.take().unwrap_or_else(|| seg_start(s));
        let next = turned.get((k + 1) % n);
        if short(s) {
            let near = drawn_to.dist(seg_end(s)) <= reach;
            if let Some(before) = out.last_mut().filter(|b| near && !arc(b)) {
                let on = seg_with_end_at(before, seg_end(s), false);
                if !short(&on) {
                    *before = on;
                    continue;
                }
            }
            // The next runs on back from its start: the loop's first is laid already.
            let runs_back =
                |t: &Seg2| !arc(t) && !short(t) && !short(&seg_with_end_at(t, from, true));
            if k + 1 < n {
                if next.is_some_and(runs_back) {
                    on_from = Some(from);
                    continue;
                }
            } else if let Some(first) = out.first_mut().filter(|t| runs_back(t)) {
                *first = seg_with_end_at(first, from, true);
                continue;
            }
        }
        drawn_to = seg_end(s);
        out.push(if from == seg_start(s) {
            *s
        } else {
            seg_with_end_at(s, from, true)
        });
    }
    out
}

/// `segs`, a closed loop, each starting where the one before ends: where two stand more than `met`
/// apart and no more than `reach`, the next one's start moves to the end before it, or, where that
/// one is an arc, which would leave its circle, or would be left no longer than `met`, the one
/// before runs to its start. Two arcs stay, and so does a gap neither can close. Planar booleans
/// that take points `reach` apart for one join two outlines there and leave their curves as they
/// are (#41748).
pub fn loop_with_ends_met(segs: &[Seg2], met: f64, reach: f64) -> Vec<Seg2> {
    use crate::vec_geom::Vec2Geom;
    let mut out = segs.to_vec();
    let n = out.len();
    if n < 2 {
        return out;
    }
    let arc = |s: &Seg2| matches!(s, Seg2::Arc { .. });
    for k in 0..n {
        let next = (k + 1) % n;
        let (Some(before), Some(after)) = (out.get(k).copied(), out.get(next).copied()) else {
            continue;
        };
        let (end, start) = (seg_end(&before), seg_start(&after));
        let gap = end.dist(start);
        if !(gap > met && gap <= reach) {
            continue;
        }
        let on = |s: &Seg2, to: Vec2, back: bool| {
            Some(seg_with_end_at(s, to, back)).filter(|on| !arc(s) && !stays_within(on, met))
        };
        let joined = on(&after, end, true)
            .map(|s| (next, s))
            .or_else(|| on(&before, start, false).map(|s| (k, s)));
        if let Some((at, s)) = joined
            && let Some(slot) = out.get_mut(at)
        {
            *slot = s;
        }
    }
    out
}

/// `segs`, a closed loop, with the junction at each segment's end where `moves` has it, until no
/// segment ends more than `near` from where it should by `off` (given the junction's place and the
/// segment's end), turns back or shrinks to nothing: a segment that would leaves the junctions at
/// both its ends as drawn.
fn with_junctions_at(
    segs: &[Seg2],
    mut moves: Vec<Option<Vec2>>,
    near: f64,
    off: impl Fn(Vec2, Vec2) -> f64,
) -> Vec<Seg2> {
    let n = segs.len();
    loop {
        let out: Vec<Seg2> = segs
            .iter()
            .enumerate()
            .map(|(k, s)| {
                let at_start = moves.get((k + n - 1) % n).copied().flatten();
                let at_end = moves.get(k).copied().flatten();
                let s = at_start.map_or(*s, |q| seg_with_end_at(s, q, true));
                at_end.map_or(s, |q| seg_with_end_at(&s, q, false))
            })
            .collect();
        let mut kept = true;
        for (k, (s, s2)) in segs.iter().zip(&out).enumerate() {
            let (before, after) = (k.checked_sub(1).unwrap_or(n - 1), k);
            let astray = |m: usize, e: Vec2| {
                moves
                    .get(m)
                    .copied()
                    .flatten()
                    .is_some_and(|q| off(q, e) > near)
            };
            if astray(before, seg_start(s2))
                || astray(after, seg_end(s2))
                || turns_back_or_vanishes(s, s2, near)
            {
                for m in [before, after] {
                    if let Some(x) = moves.get_mut(m).filter(|x| x.is_some()) {
                        *x = None;
                        kept = false;
                    }
                }
            }
        }
        if kept {
            return out;
        }
    }
}

/// Which segments of the closed loop `segs` are the side on the line through `at` square to `way`
/// (a unit vector): the lines on it, within `tol`, that `shown` holds a point of, and the lines on
/// it that run on from those. None are, where it shows none.
pub fn side_lines(
    segs: &[Seg2],
    at: Vec2,
    way: Vec2,
    tol: f64,
    shown: impl Fn(Vec2) -> bool,
) -> Vec<bool> {
    use crate::vec_geom::Vec2Geom;
    let n = segs.len();
    let on: Vec<bool> = segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => [a, b].iter().all(|p| (*p - at).dot(way).abs() <= tol),
            _ => false,
        })
        .collect();
    let mut side: Vec<bool> = segs
        .iter()
        .zip(&on)
        .map(|(s, on)| *on && (1..16).any(|k| shown(seg_point_at(s, f64::from(k) / 16.0))))
        .collect();
    // Twice round each way: a side may run across the loop's start.
    for k in (0..2 * n).chain((0..2 * n).rev()).map(|k| k % n) {
        if side.get(k) != Some(&true) {
            continue;
        }
        for beside in [(k + 1) % n, (k + n - 1) % n] {
            if on.get(beside) == Some(&true)
                && let Some(m) = side.get_mut(beside)
            {
                *m = true;
            }
        }
    }
    side
}

/// `p` where the corner it lies on, within `tol`, went: each of `corners` before and after. A point
/// on none stays.
pub fn with_corner(p: Vec2, corners: &[(Vec2, Vec2)], tol: f64) -> Vec2 {
    use crate::vec_geom::Vec2Geom;
    corners
        .iter()
        .find(|(from, _)| from.dist(p) <= tol)
        .map_or(p, |(_, to)| *to)
}

/// Where the line through `at` square to `way` (a unit vector) crosses the line from `origin` along
/// the unit `dir`: how far along that one, and how far the crossing goes along it for each unit the
/// first line moves along `way`. None where they run side by side.
pub fn crossing_along(origin: Vec2, dir: Vec2, at: Vec2, way: Vec2) -> Option<(f64, f64)> {
    use crate::vec_geom::Vec2Geom;
    let across = dir.dot(way);
    (across.abs() > 1e-6).then(|| ((at - origin).dot(way) / across, 1.0 / across))
}

/// `segs`, a closed loop, with its lines `moved` moved by `by`, square to them, and the segments
/// beside them following: a line is made longer or shorter along itself, and an arc that rounds
/// the corner between a moved line and the next line goes along that next line as it is. None where
/// a neighbour can't follow (a curve, a line along the moved one, an arc not tangent to both), or
/// where a segment would turn back or be no longer than `tol`.
pub fn loop_with_lines_moved(
    segs: &[Seg2],
    moved: &[bool],
    by: Vec2,
    tol: f64,
) -> Option<Vec<Seg2>> {
    use crate::vec_geom::Vec2Geom;
    let n = segs.len();
    let far = by.normalized()?;
    if moved.len() != n || n < 3 {
        return None;
    }
    let is_moved = |k: usize| moved.get(k % n).copied().unwrap_or(false);
    // How far a point slides along the line `s` when the moved line it meets moves by `by`.
    let slide = |s: &Seg2| -> Option<Vec2> {
        let Seg2::Line { a, b } = *s else {
            return None;
        };
        let d = (b - a).normalized()?;
        let across = d.dot(far);
        (across.abs() > 1e-6).then(|| d * (by.dot(far) / across))
    };
    let along = |s: Vec2, t: Vec2| s.cross(t).abs() <= 1e-6 * s.len() * t.len();
    // How far the junction at each segment's end goes, and the arcs that go along with both.
    let mut steps = vec![Vec2::ZERO; n];
    let mut carried = vec![None; n];
    for k in 0..n {
        let (before, next) = ((k + n - 1) % n, (k + 1) % n);
        let s = segs.get(k)?;
        if is_moved(k) {
            let Seg2::Line { a, b } = *s else {
                return None;
            };
            if !along(b - a, far.perp()) {
                return None;
            }
            for (beside, junction, onward) in [
                (before, before, (before + n - 1) % n),
                (next, k, (next + 1) % n),
            ] {
                let step = if is_moved(beside) {
                    by
                } else if let Some(arc @ Seg2::Arc { .. }) = segs.get(beside) {
                    let line = segs.get(onward)?;
                    let step = slide(line)?;
                    // Where the arc meets the moved line and the line it goes along.
                    let (at_moved, at_line) = if beside == next {
                        (seg_start_tangent(arc), seg_end_tangent(arc))
                    } else {
                        (seg_end_tangent(arc), seg_start_tangent(arc))
                    };
                    if is_moved(onward) || !along(at_moved, b - a) || !along(at_line, step) {
                        return None;
                    }
                    *carried.get_mut(beside)? = Some(step);
                    *steps.get_mut(if beside == next { next } else { onward })? = step;
                    step
                } else {
                    slide(segs.get(beside)?)?
                };
                *steps.get_mut(junction)? = step;
            }
        }
    }
    let mut out = Vec::with_capacity(n);
    for (k, s) in segs.iter().enumerate() {
        let (start, end) = (*steps.get((k + n - 1) % n)?, *steps.get(k)?);
        let t = match (*s, *carried.get(k)?) {
            (
                Seg2::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                },
                Some(step),
            ) => Seg2::Arc {
                center: center + step,
                radius,
                start,
                sweep,
            },
            (Seg2::Line { a, b }, _) => Seg2::Line {
                a: a + start,
                b: b + end,
            },
            (s, _) if start == Vec2::ZERO && end == Vec2::ZERO => s,
            _ => return None,
        };
        if t != *s && turns_back_or_vanishes(s, &t, tol) {
            return None;
        }
        out.push(t);
    }
    Some(out)
}

/// Whether `s2`, `s` with its ends moved, runs the other way or is no longer than `tol`: an arc
/// whose sweep changed sign or is shorter than `tol`, any other segment whose chord did.
fn turns_back_or_vanishes(s: &Seg2, s2: &Seg2, tol: f64) -> bool {
    use crate::vec_geom::Vec2Geom;
    if let (
        Seg2::Arc { sweep, .. },
        Seg2::Arc {
            radius,
            sweep: sweep2,
            ..
        },
    ) = (*s, *s2)
    {
        return sweep * sweep2 <= 0.0 || (sweep2 * radius).abs() <= tol;
    }
    let (c, c2) = (seg_end(s) - seg_start(s), seg_end(s2) - seg_start(s2));
    c.dot(c2) <= 0.0 || crate::det::hypot(c2.x, c2.y) <= tol
}

/// `s` with its start (`start`) or its end moved to `q`: a line's or a curve's end point, or the
/// angle an arc starts or ends at, turned the least way (the caller puts `q` on the arc's circle).
pub fn seg_with_end_at(s: &Seg2, q: Vec2, start: bool) -> Seg2 {
    use std::f64::consts::{PI, TAU};
    let turn = |x: f64| (x + PI).rem_euclid(TAU) - PI;
    match *s {
        Seg2::Line { a, b } => {
            if start {
                Seg2::Line { a: q, b }
            } else {
                Seg2::Line { a, b: q }
            }
        }
        Seg2::Arc {
            center,
            radius,
            start: s0,
            sweep,
        } => {
            let at = crate::det::atan2(q.y - center.y, q.x - center.x);
            if start {
                let by = turn(at - s0);
                Seg2::Arc {
                    center,
                    radius,
                    start: s0 + by,
                    sweep: sweep - by,
                }
            } else {
                Seg2::Arc {
                    center,
                    radius,
                    start: s0,
                    sweep: sweep + turn(at - (s0 + sweep)),
                }
            }
        }
        Seg2::Cubic { p0, p1, p2, p3 } => {
            if start {
                Seg2::Cubic { p0: q, p1, p2, p3 }
            } else {
                Seg2::Cubic { p0, p1, p2, p3: q }
            }
        }
        Seg2::Conic { a, apex, b, w } => {
            if start {
                Seg2::Conic { a: q, apex, b, w }
            } else {
                Seg2::Conic { a, apex, b: q, w }
            }
        }
        Seg2::Bezier { n, mut p } => {
            let k = if start { 0 } else { usize::from(n) };
            if let Some(x) = p.get_mut(k) {
                *x = q;
            }
            Seg2::Bezier { n, p }
        }
        Seg2::Rational { n, mut p, w } => {
            let k = if start { 0 } else { usize::from(n) };
            if let Some(x) = p.get_mut(k) {
                *x = q;
            }
            Seg2::Rational { n, p, w }
        }
    }
}

/// The sine of how far past the side, square to the other entity, a click on a circle or arc
/// must be to count as on its far half: about 15 degrees. A click on the side itself, rounded
/// either way, stays on the near half.
pub const FAR_HALF_MARGIN: f64 = 0.25;

/// Whether `at`, a click on a circle or arc centred at `centre`, lies clearly on its half that
/// faces away from `toward`, the nearest point of the other entity's reach: more than
/// [`FAR_HALF_MARGIN`] past the side. False when the side cannot be told, where `toward` lies at
/// `centre` within the round-off of their coordinates and a billionth of `scale`, the size of
/// the circle.
fn on_far_half(centre: Vec2, toward: Vec2, at: Vec2, scale: f64) -> bool {
    let to = toward - centre;
    let off = at - centre;
    let reach = len2d(to);
    let roundoff = 8.0 * f64::EPSILON * (len2d(centre) + len2d(toward));
    if !(reach.is_finite() && scale.is_finite()) || reach <= 1e-9 * (1.0 + scale.abs()) + roundoff {
        return false;
    }
    crate::vec_geom::Vec2Geom::dot(to, off) < -FAR_HALF_MARGIN * reach * len2d(off)
}

/// Whether a click at `at` on a circle or arc centred at `centre` with radius `radius` lies on
/// its far half from the line through `a` and `b`: the half facing away from the line. False
/// when the line passes through the centre, or `a` and `b` coincide.
pub fn far_half_from_line(centre: Vec2, radius: f64, a: Vec2, b: Vec2, at: Vec2) -> bool {
    let Some(d) = line_direction(a, b) else {
        return false;
    };
    let foot = a + d * crate::vec_geom::Vec2Geom::dot(centre - a, d);
    on_far_half(centre, foot, at, radius)
}

/// Whether a click at `at` on a circle or arc (centre `centre`, radius `radius`) lies on its
/// far half from another one (centre `other`, radius `other_radius`): the half facing away from
/// the other centre. False when the centres coincide, and when one lies inside the other, where
/// a far edge measures nothing a gap does not.
pub fn far_half_from_circle(
    centre: Vec2,
    radius: f64,
    other: Vec2,
    other_radius: f64,
    at: Vec2,
) -> bool {
    let apart = crate::vec_geom::Vec2Geom::dist(centre, other);
    if apart + radius.min(other_radius) <= radius.max(other_radius) {
        return false;
    }
    on_far_half(centre, other, at, radius.max(other_radius))
}

/// Whether two arc partitions describe the same complete circle, uniquely.
pub fn same_closed_arc_circle(old: &[(Vec2, Vec2, Vec2)], fresh: &[(Vec2, Vec2, Vec2)]) -> bool {
    let Some((center, radius)) = closed_arc_circle(old) else {
        return false;
    };
    let Some((new_center, new_radius)) = closed_arc_circle(fresh) else {
        return false;
    };
    let tol = 1e-8 * (1.0 + radius);
    len2d(center - new_center) <= tol && (radius - new_radius).abs() <= tol
}

/// Certify that counter-clockwise arcs partition one whole circle exactly once.
/// Endpoints must have unique successors; total sweep rules out disjoint cycles.
/// Bounds the quadratic endpoint comparison for hostile sketch input.
pub fn closed_arc_circle(arcs: &[(Vec2, Vec2, Vec2)]) -> Option<(Vec2, f64)> {
    if arcs.len() < 2 || arcs.len() > 512 {
        return None;
    }
    let &(center, start, _) = arcs.first()?;
    let radius = len2d(center - start);
    let tol = 1e-8 * (1.0 + radius);
    if !center.is_finite() || !radius.is_finite() || radius <= tol {
        return None;
    }
    let mut sweep = 0.0;
    for &(c, a, b) in arcs {
        if !c.is_finite()
            || !a.is_finite()
            || !b.is_finite()
            || len2d(c - center) > tol
            || (len2d(a - center) - radius).abs() > tol
            || (len2d(b - center) - radius).abs() > tol
            || len2d(a - b) <= tol
            || arcs
                .iter()
                .filter(|(_, next, _)| len2d(b - *next) <= tol)
                .count()
                != 1
            || arcs
                .iter()
                .filter(|(_, _, prev)| len2d(a - *prev) <= tol)
                .count()
                != 1
        {
            return None;
        }
        sweep += (crate::det::atan2(b.y - center.y, b.x - center.x)
            - crate::det::atan2(a.y - center.y, a.x - center.x))
        .rem_euclid(std::f64::consts::TAU);
    }
    ((sweep - std::f64::consts::TAU).abs() <= 1e-8).then_some((center, radius))
}

/// How the distance from a point to the edge of a circle changes with how far the point lies
/// from the centre, and with the radius: to the far edge, across the centre, it grows with both
/// (`far`); outside, to the near edge, it grows with the first only; and for a point within the
/// near edge (`inside`) it is how far within it lies, which grows with the radius only. The
/// distance is the two weighted by these, +1 or −1 each.
pub fn circle_edge_gap_slopes(inside: bool, far: bool) -> (f64, f64) {
    match (far, inside) {
        (true, _) => (1.0, 1.0),
        (false, true) => (-1.0, 1.0),
        (false, false) => (1.0, -1.0),
    }
}

/// The distance to the edge of a circle of radius `radius` from a point `apart` from its centre,
/// as `inside` and `far` say ([`circle_edge_gap_slopes`]). Along an axis, `apart` is their offset
/// along it. Negative for a point on the other side of the near edge than `inside` says.
pub fn circle_edge_gap(apart: f64, radius: f64, inside: bool, far: bool) -> f64 {
    let (by_apart, by_radius) = circle_edge_gap_slopes(inside, far);
    by_apart * apart + by_radius * radius
}

/// How far from the centre a point lies whose distance to the circle's edge is `gap`: the
/// inverse of [`circle_edge_gap`]. Negative when no place gives that distance.
pub fn apart_for_circle_edge_gap(gap: f64, radius: f64, inside: bool, far: bool) -> f64 {
    let (by_apart, by_radius) = circle_edge_gap_slopes(inside, far);
    by_apart * (gap - by_radius * radius)
}

/// How [`circle_edge_gap`] changes where the point lies level with the centre along the unit
/// direction `dir`, so that the offset between them has no slope of its own: its gradients by
/// the point and by the arc's `start`, opening the point along `dir` from the centre. The
/// gradient by the centre is the reverse of their sum, as moving all three changes nothing. A
/// circle has no `start`: its radius is its own. An arc's radius is the distance from `centre` to
/// `start`, so it changes as the centre moves; of the two ways to open, along `dir` or back, its
/// gradients take the one where that change adds to the offset's instead of undoing it.
pub fn circle_edge_gap_opening(
    centre: Vec2,
    start: Option<Vec2>,
    dir: Vec2,
    inside: bool,
    far: bool,
) -> (Vec2, Vec2) {
    let (by_apart, by_radius) = circle_edge_gap_slopes(inside, far);
    let Some(out) = start.and_then(|start| line_direction(centre, start)) else {
        return (dir * by_apart, Vec2::ZERO);
    };
    let back = by_apart * by_radius * crate::vec_geom::Vec2Geom::dot(out, dir) < 0.0;
    let dir = if back { -dir } else { dir };
    (dir * by_apart, out * by_radius)
}

/// The point of a circle's edge a dimension from `point` runs to, and the unit direction from
/// the centre towards the point ([`apart_along`]): on the point's side of the centre, or with
/// `far` across it. Along a unit axis `dir` it is the circle's extreme point on that side.
pub fn circle_edge_from_point(
    centre: Vec2,
    radius: f64,
    point: Vec2,
    far: bool,
    dir: Option<Vec2>,
) -> (Vec2, Vec2) {
    let (_, toward) = apart_along(centre, point, dir);
    (centre + toward * if far { -radius } else { radius }, toward)
}

/// Whether a click at `at` on a circle or arc (centre `centre`, radius `radius`) picks its far
/// edge for a dimension from `point`. Along a unit axis `dir`, the edge is the extreme point on
/// the side of the centre the click is on (the leftmost or the rightmost, the lowest or the
/// highest), and it is the far one when that side faces away from the point, as
/// [`apart_along`] tells it (a point level with the centre lies towards `dir`). Without `dir`,
/// and where the click is level with the centre along it within round-off, it is the half that
/// faces away from the point. The point may lie inside the circle: its far edge is then across
/// the centre.
pub fn far_edge_from_point(
    centre: Vec2,
    radius: f64,
    point: Vec2,
    at: Vec2,
    dir: Option<Vec2>,
) -> bool {
    if dir.is_some() {
        let (_, toward) = apart_along(centre, point, dir);
        let click = crate::vec_geom::Vec2Geom::dot(at - centre, toward);
        let roundoff = 8.0 * f64::EPSILON * (len2d(centre) + len2d(at));
        if click.abs() > 1e-9 + roundoff {
            return click < 0.0;
        }
    }
    on_far_half(centre, point, at, radius)
}

/// For a dimension along `dir` (a unit axis) between a circle centred at `centre` and another
/// centred at `other`: whether a click at `at` on the first picks its far edge along the axis,
/// the extreme point on the side of its centre away from the other one (the leftmost or the
/// rightmost, the lowest or the highest). `None` when the side cannot be told: the centres, or
/// the click and the centre, line up across the axis within round-off.
pub fn far_side_along(centre: Vec2, other: Vec2, at: Vec2, dir: Vec2) -> Option<bool> {
    let toward = crate::vec_geom::Vec2Geom::dot(other - centre, dir);
    let click = crate::vec_geom::Vec2Geom::dot(at - centre, dir);
    let roundoff = 8.0 * f64::EPSILON * (len2d(centre) + len2d(other) + len2d(at));
    let tiny = 1e-9 + roundoff;
    if !(toward.is_finite() && click.is_finite()) || toward.abs() <= tiny || click.abs() <= tiny {
        return None;
    }
    Some((toward < 0.0) != (click < 0.0))
}

/// The line from `a` to `b` moved `distance` to its left (negative: to its right), as an offset
/// copies it; `None` where the two points have no direction between them.
pub fn line_copy(a: Vec2, b: Vec2, distance: f64) -> Option<(Vec2, Vec2)> {
    let shift = perp(unit2(b - a)?) * distance;
    Some((a + shift, b + shift))
}

/// Whether a piece cut to run from `start` to `end` on the line from `a` to `b` still runs the
/// way the line does, by more than `tol`: a copy its neighbours have run over comes out with
/// its ends reversed, or meeting.
pub fn runs_along(start: Vec2, end: Vec2, a: Vec2, b: Vec2, tol: f64) -> bool {
    unit2(b - a).is_some_and(|dir| {
        let along = end - start;
        along.x * dir.x + along.y * dir.y > tol
    })
}

/// The radius of an arc's copy at `distance` to the left of the way it is walked (negative: to its
/// right), for an arc of radius `radius` walked anticlockwise when `ccw`; `None` where the
/// distance uses the radius up and there is no arc left to draw.
pub fn arc_copy_radius(radius: f64, ccw: bool, distance: f64) -> Option<f64> {
    let copy = if ccw {
        radius - distance
    } else {
        radius + distance
    };
    (copy > 1e-9).then_some(copy)
}

/// How far along the segment from `a` to `b` the point `at` lies: 0 at `a`, 1 at `b`, below or
/// above them beyond the ends. `None` for a segment without a length.
pub fn along_segment(a: Vec2, b: Vec2, at: Vec2) -> Option<f64> {
    use crate::vec_geom::Vec2Geom;
    let run = b - a;
    let len2 = Vec2Geom::dot(run, run);
    (len2 > 0.0).then(|| Vec2Geom::dot(at - a, run) / len2)
}

/// How far along the arc about `centre` from `start` to `end`, walked anticlockwise when `ccw`, a
/// point `at` of its circle lies: 0 at `start`, 1 at `end`, above 1 for one the arc doesn't
/// reach. `None` for an arc without a sweep.
pub fn along_arc(centre: Vec2, (start, end): (Vec2, Vec2), ccw: bool, at: Vec2) -> Option<f64> {
    use crate::det::DetMath;
    let angle = |p: Vec2| (p - centre).y.det_atan2((p - centre).x);
    let from = angle(start);
    let swept = |p: Vec2| {
        let turn = angle(p) - from;
        (if ccw { turn } else { -turn }).rem_euclid(std::f64::consts::TAU)
    };
    let sweep = swept(end);
    (sweep > 0.0).then(|| swept(at) / sweep)
}

/// The middles of a box's cells, `along` of them its longer way and `across` its shorter.
pub fn points_over(lo: Vec2, hi: Vec2, (along, across): (u32, u32)) -> Vec<Vec2> {
    let d = hi - lo;
    let (nx, ny) = if d.x >= d.y {
        (along, across)
    } else {
        (across, along)
    };
    let at = |i: u32, n: u32| (f64::from(i) + 0.5) / f64::from(n);
    (0..nx)
        .flat_map(|i| (0..ny).map(move |j| Vec2::new(at(i, nx), at(j, ny))))
        .map(|p| Vec2::new(lo.x + p.x * d.x, lo.y + p.y * d.y))
        .collect()
}

/// Where the arc of radius `radius` rounds the corner at `corner` between the lines running to
/// `far_a` and `far_b`: its end on the first line, its end on the second and its centre. With θ
/// the angle between the lines, the ends are `radius` / tan(θ/2) from the corner and the centre
/// `radius` / sin(θ/2). It is given even where a line is too short for it ([`cut_leaves_line`]).
/// `None` when a line has no length, or the two run the same way or straight on.
#[must_use]
pub fn corner_round_places(
    corner: Vec2,
    far_a: Vec2,
    far_b: Vec2,
    radius: f64,
) -> Option<[Vec2; 3]> {
    use crate::vec_geom::Vec2Geom;
    let (u, v) = (
        (far_a - corner).normalized()?,
        (far_b - corner).normalized()?,
    );
    let middle = (u + v).normalized()?;
    let cos = u.dot(v);
    let sin = ((1.0 - cos) / 2.0).max(0.0).sqrt();
    let tan = ((1.0 - cos) / (1.0 + cos)).max(0.0).sqrt();
    (sin > 1e-9 && tan.is_finite()).then(|| {
        [
            corner + u * (radius / tan),
            corner + v * (radius / tan),
            corner + middle * (radius / sin),
        ]
    })
}

/// Whether a line from `corner` to `far` that was cut at `end` keeps some length: the cut is on
/// the side of `far`, and what is left, from `end` to `other`, still runs that way.
#[must_use]
pub fn cut_leaves_line(corner: Vec2, far: Vec2, end: Vec2, other: Vec2) -> bool {
    use crate::vec_geom::Vec2Geom;
    let way = far - corner;
    (end - corner).dot(way) >= 0.0 && (other - end).dot(way) > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vec_geom::Vec2Geom;

    /// The review's crowded rational cubic (`profile::tests::crowded`, the curve (30u, 30u³) with
    /// u = r t / (1 − t + r t), r = 0.002) needs more than 4096 even chords at 0.01 by its own
    /// bound. Balanced (weights 1, 0.002·500, 4e-6·500², 8e-9·500³, all 1) it is the polynomial
    /// cubic of its controls, which needs a few dozen: at 0.01 and at 1e-6 each chord holds the
    /// curve within the tolerance (eight points of the curve between each pair of polyline
    /// points, read in u = x / 30 from the closed form), with at most 5000 points at 1e-6, where
    /// halving without balancing took over 33 000.
    #[test]
    fn a_crowded_rational_piece_keeps_its_chords_within_the_tolerance() {
        let s = crate::profile::tests::crowded();
        assert!(seg_chords(&s, 0.01) > 4096.0);
        for tol in [0.01, 1e-6] {
            let pts = seg_polyline(&s, tol);
            assert!(tol > 1e-3 || pts.len() <= 5000, "{}", pts.len());
            let (first, last) = (pts.first().copied().unwrap(), pts.last().copied().unwrap());
            assert!(
                first == Vec2::new(0.0, 0.0) && last.dist(Vec2::new(30.0, 30.0)) < 1e-12,
                "{first:?} {last:?}"
            );
            for pair in pts.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let chord = b - a;
                for k in 1..8 {
                    let u = (a.x + (b.x - a.x) * f64::from(k) / 8.0) / 30.0;
                    let q = Vec2::new(30.0 * u, 30.0 * u * u * u) - a;
                    let off = if chord.len() > 0.0 {
                        chord.cross(q).abs() / chord.len()
                    } else {
                        q.len()
                    };
                    assert!(
                        off <= tol * (1.0 + 1e-6) + 1e-12,
                        "{tol}: {a:?} {b:?} {off}"
                    );
                }
            }
        }
    }

    /// The review's spiked piece (`profile::tests::spiked`) at 1e-9 asks for more chords than
    /// any kind gets: its polyline keeps to 4096 chords in all, as every kind's does, and starts
    /// and ends at the piece's ends.
    #[test]
    fn a_rational_polyline_keeps_to_4096_chords() {
        let s = crate::profile::tests::spiked();
        let pts = seg_polyline(&s, 1e-9);
        assert!(pts.len() <= 4097, "{}", pts.len());
        let (first, last) = (pts.first().copied().unwrap(), pts.last().copied().unwrap());
        assert!(
            first == Vec2::new(0.0, 10.0) && last.dist(Vec2::new(30.0, 30.0)) < 1e-12,
            "{first:?} {last:?}"
        );
    }

    /// A rational cubic's hull is the box of its own four controls: a weight of -1 and a far
    /// control in the unused fifth slot (which the profile check lets through) change nothing.
    #[test]
    fn a_rational_hull_reads_only_its_own_slots() {
        let s = crate::profile::tests::spiked();
        let Seg2::Rational { n, mut p, mut w } = s else {
            panic!("not rational");
        };
        w[4] = -1.0;
        p[4] = Vec2::new(1e6, -1e6);
        let want = (Vec2::new(0.0, 0.0), Vec2::new(30.0, 30.0));
        assert_eq!(seg_hull(&s), Some(want));
        assert_eq!(seg_hull(&Seg2::Rational { n, p, w }), Some(want));
    }

    /// A line 5 from a circle's centre touches a circle of radius 5 at the centre's foot, also
    /// with the radius a rounding error off, and misses or cuts one of radius 4.9 or 5.1.
    #[test]
    fn corner_round_places_touch_both_lines() {
        use crate::vec_geom::Vec2Geom;
        let v = Vec2::new;
        // A right angle: ends one radius from the corner, the centre square to both.
        let [a, b, c] = corner_round_places(v(1.0, 1.0), v(9.0, 1.0), v(1.0, 5.0), 2.0).unwrap();
        for (at, want) in [(a, v(3.0, 1.0)), (b, v(1.0, 3.0)), (c, v(3.0, 3.0))] {
            assert!(len2d(at - want) < 1e-12, "{at:?} vs {want:?}");
        }
        // A sharp and a blunt corner: the centre is one radius from each end, square to its line.
        for far_b in [v(5.0, 2.0), v(-6.0, 1.0)] {
            let far_a = v(7.0, 0.0);
            let [a, b, c] = corner_round_places(Vec2::ZERO, far_a, far_b, 1.5).unwrap();
            for (end, far) in [(a, far_a), (b, far_b)] {
                assert!((len2d(c - end) - 1.5).abs() < 1e-12);
                assert!((c - end).dot(far).abs() < 1e-12);
                assert!(end.dot(far) > 0.0);
            }
        }
    }

    #[test]
    fn no_corner_round_without_a_corner() {
        let v = Vec2::new;
        let round = |a, b| corner_round_places(Vec2::ZERO, a, b, 1.0);
        assert_eq!(round(Vec2::ZERO, v(1.0, 0.0)), None);
        assert_eq!(round(v(2.0, 0.0), v(1.0, 0.0)), None);
        assert_eq!(round(v(2.0, 0.0), v(-1.0, 0.0)), None);
    }

    #[test]
    fn a_cut_leaves_line_only_short_of_the_other_end() {
        let v = Vec2::new;
        let left = |end, other| cut_leaves_line(Vec2::ZERO, v(4.0, 0.0), end, other);
        assert!(left(v(1.0, 0.0), v(4.0, 0.0)));
        assert!(left(v(1.0, 0.0), v(3.0, 0.0)));
        assert!(!left(v(3.0, 0.0), v(3.0, 0.0)));
        assert!(!left(v(3.0, 0.0), v(1.0, 0.0)));
        assert!(!left(v(-1.0, 0.0), v(4.0, 0.0)));
    }

    #[test]
    fn a_line_touches_a_circle_only_at_one_point() {
        let (a, b) = (Vec2::new(20.0, 0.0), Vec2::new(20.0, 30.0));
        let c = Vec2::new(15.0, 15.0);
        assert_eq!(
            line_touches_circle(a, b, c, 5.0, 1e-7),
            Some(Vec2::new(20.0, 15.0))
        );
        assert_eq!(
            line_touches_circle(b, a, c, 5.0 + 1e-9, 1e-7),
            Some(Vec2::new(20.0, 15.0))
        );
        assert_eq!(line_touches_circle(a, b, c, 4.9, 1e-7), None);
        assert_eq!(line_touches_circle(a, b, c, 5.1, 1e-7), None);
        assert_eq!(line_touches_circle(a, a, c, 5.0, 1e-7), None);
        assert_eq!(line_touches_circle(a, b, c, f64::NAN, 1e-7), None);
    }

    /// Circles touch outside each other where their centres are the radii's sum apart, and
    /// inside where they are the difference apart, from either side; crossing, missing and
    /// concentric circles do not touch.
    #[test]
    fn two_circles_touch_only_at_one_point() {
        let o = Vec2::new(0.0, 0.0);
        assert_eq!(
            circles_touch(o, 10.0, Vec2::new(11.0, 0.0), 1.0, 1e-7),
            Some(Vec2::new(10.0, 0.0))
        );
        assert_eq!(
            circles_touch(o, 10.0, Vec2::new(9.0, 0.0), 1.0, 1e-7),
            Some(Vec2::new(10.0, 0.0))
        );
        assert_eq!(
            circles_touch(Vec2::new(9.0, 0.0), 1.0, o, 10.0, 1e-7),
            Some(Vec2::new(10.0, 0.0))
        );
        assert_eq!(
            circles_touch(Vec2::new(0.0, 11.0), 1.0, o, 10.0, 1e-7),
            Some(Vec2::new(0.0, 10.0))
        );
        for x in [9.5, 10.5, 12.0, 0.0] {
            assert_eq!(
                circles_touch(o, 10.0, Vec2::new(x, 0.0), 1.0, 1e-7),
                None,
                "{x}"
            );
        }
        assert_eq!(circles_touch(o, 1.0, o, 1.0, 1e-7), None);
        assert_eq!(
            circles_touch(o, 1.0, Vec2::new(f64::NAN, 0.0), 1.0, 1e-7),
            None
        );
    }

    /// An L of two 1 x 1 legs with a quarter round of radius 0.25 on the corner at the origin:
    /// five square corners, four of them out and the one inside in, and the round's quarter turn,
    /// the same from the inside whichever way round the outline runs.
    #[test]
    fn an_outlines_turns_are_seen_from_its_inside() {
        use core::f64::consts::FRAC_PI_2;
        let v = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let ell = [
            line(v(0.25, 0.0), v(2.0, 0.0)),
            line(v(2.0, 0.0), v(2.0, 1.0)),
            line(v(2.0, 1.0), v(1.0, 1.0)),
            line(v(1.0, 1.0), v(1.0, 2.0)),
            line(v(1.0, 2.0), v(0.0, 2.0)),
            line(v(0.0, 2.0), v(0.0, 0.25)),
            Seg2::Arc {
                center: v(0.25, 0.25),
                radius: 0.25,
                start: 2.0 * FRAC_PI_2,
                sweep: FRAC_PI_2,
            },
        ];
        let back: Vec<Seg2> = ell.iter().rev().map(seg_reversed).collect();
        for (outline, corners) in [
            (&ell[..], [0.0, 1.0, 1.0, -1.0, 1.0, 1.0, 0.0]),
            (&back[..], [0.0, 0.0, 1.0, 1.0, -1.0, 1.0, 1.0]),
        ] {
            let arc = if corners[1] == 0.0 { 0 } else { 6 };
            for (i, (at, along)) in outline_turns(outline).into_iter().enumerate() {
                let round = if i == arc { FRAC_PI_2 } else { 0.0 };
                assert!((at - corners[i] * FRAC_PI_2).abs() < 1e-12, "{i}: {at}");
                assert!((along - round).abs() < 1e-12, "{i}: {along}");
            }
        }
    }

    /// A quarter round of radius 2 cut into a 3 x 3 square's corner turns in by 90 degrees along its
    /// way, all but the half steps at its two ends (one of 32 pieces), at places on its circle, the
    /// same whichever way round the outline runs. Lines have no such places.
    #[test]
    fn an_outlines_curves_turn_a_little_at_a_time() {
        use core::f64::consts::FRAC_PI_2;
        let v = Vec2::new;
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let cut = [
            line(v(0.0, 0.0), v(3.0, 0.0)),
            line(v(3.0, 0.0), v(3.0, 1.0)),
            Seg2::Arc {
                center: v(3.0, 3.0),
                radius: 2.0,
                start: 3.0 * FRAC_PI_2,
                sweep: -FRAC_PI_2,
            },
            line(v(1.0, 3.0), v(0.0, 3.0)),
            line(v(0.0, 3.0), v(0.0, 0.0)),
        ];
        let back: Vec<Seg2> = cut.iter().rev().map(seg_reversed).collect();
        for outline in [&cut[..], &back[..]] {
            for (s, bends) in outline.iter().zip(outline_bends(outline)) {
                if matches!(s, Seg2::Line { .. }) {
                    assert!(bends.is_empty());
                    continue;
                }
                assert_eq!(bends.len(), 31);
                let turned: f64 = bends.iter().map(|b| b.1).sum();
                assert!((turned + FRAC_PI_2 * 31.0 / 32.0).abs() < 1e-12, "{turned}");
                assert!(
                    bends
                        .iter()
                        .all(|(p, _)| (len2d(*p - v(3.0, 3.0)) - 2.0).abs() < 1e-12)
                );
            }
        }
    }

    /// A path of 1 mm steps along x that turns in by 0.1 at each of its places, out by 0.3 at x = 4,
    /// and in by 1.0 at x = 6: three places lie within 2 mm (0.3), and with the sharp turn 1.2.
    #[test]
    fn a_path_turns_in_most_where_it_turns_sharply() {
        let turn = |i: u32| match i {
            4 => 0.3,
            6 => -1.0,
            _ => -0.1,
        };
        let path: Vec<(Vec2, f64)> = (0..10)
            .map(|i| (Vec2::new(f64::from(i), 0.0), turn(i)))
            .collect();
        assert!((turns_in_within(&path[..4], 2.0) - 0.3).abs() < 1e-12);
        assert!((turns_in_within(&path, 2.0) - 1.2).abs() < 1e-12);
        assert!((turns_in_within(&path, 0.5) - 1.0).abs() < 1e-12);
        assert!(turns_in_within(&[], 2.0).abs() < 1e-12);
    }

    /// The XY plane's frame planes as seen from a direction: square on from +Z, +X or -Y gives
    /// the plane that direction is normal to, each through the given point and right-handed. The
    /// iso direction (1, 1, 1)/sqrt 3 is at cos 1/sqrt 3 to all three normals, so the plane's own
    /// wins; 20 degrees above the horizon looking along +Y, ZX is at cos 20 = 0.940 and XY at
    /// sin 20 = 0.342, so ZX wins, but not within a margin of 0.6.
    #[test]
    fn the_frame_plane_facing_a_direction() {
        let xy = plane_new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        )
        .unwrap();
        let at = Vec3::new(1.0, 2.0, 3.0);
        let (w, top) = plane_frame_facing(&xy, Vec3::new(0.0, 0.0, 1.0), at, 0.05).unwrap();
        assert_eq!(
            (w, top.origin, plane_normal(&top)),
            (0, at, Vec3::new(0.0, 0.0, 1.0))
        );
        let (w, right) = plane_frame_facing(&xy, Vec3::new(1.0, 0.0, 0.0), at, 0.05).unwrap();
        assert_eq!(
            (w, right.origin, plane_normal(&right)),
            (1, at, Vec3::new(1.0, 0.0, 0.0))
        );
        let (w, front) = plane_frame_facing(&xy, Vec3::new(0.0, -1.0, 0.0), at, 0.05).unwrap();
        assert_eq!(
            (w, front.origin, plane_normal(&front)),
            (2, at, Vec3::new(0.0, 1.0, 0.0))
        );
        let k = 1.0 / 3.0_f64.sqrt();
        for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
            assert_eq!(
                plane_frame_facing(&xy, Vec3::new(sx * k, sy * k, k), at, 0.05)
                    .unwrap()
                    .0,
                0
            );
        }
        let (s, c) = (0.342_020_143_325_668_7, 0.939_692_620_785_908_4);
        assert_eq!(
            plane_frame_facing(&xy, Vec3::new(0.0, -c, s), at, 0.05)
                .unwrap()
                .0,
            2
        );
        assert_eq!(
            plane_frame_facing(&xy, Vec3::new(0.0, -c, s), at, 0.6)
                .unwrap()
                .0,
            0
        );
        assert_eq!(
            plane_frame_facing(&xy, Vec3::new(f64::NAN, 0.0, 1.0), at, 0.05),
            None
        );
    }

    /// A circle of radius 1 a million along the x axis meets it where its centre is 0.99999 above
    /// it, about 0.00447 either side, and misses it where the centre is 1.00001 above: the gap of
    /// 1e-5 survives the million (#3598). A centre on the line meets it a radius either side.
    #[test]
    fn a_line_meets_a_circle_far_along_it() {
        let (o, x) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0));
        assert_eq!(line_meets_circle(o, x, Vec2::new(1e6, 1.00001), 1.0), None);
        let [a, b] = line_meets_circle(o, x, Vec2::new(1e6, 0.99999), 1.0).unwrap();
        let half = (1.0_f64 - 0.99999 * 0.99999).sqrt();
        assert!((a.x - (1e6 - half)).abs() < 1e-9 && a.y == 0.0, "{a:?}");
        assert!((b.x - (1e6 + half)).abs() < 1e-9 && b.y == 0.0, "{b:?}");
        let [a, b] = line_meets_circle(o, Vec2::new(0.0, 1.0), Vec2::new(0.0, 5.0), 2.0).unwrap();
        assert_eq!((a, b), (Vec2::new(0.0, 3.0), Vec2::new(0.0, 7.0)));
    }

    /// A square whose third side starts 5e-6 past the second's end starts there instead, and
    /// nothing else moves. A gap of 5e-8 (met) and one of 5e-5 (no joint) stay. A line before an
    /// arc runs on to the arc's start; two arcs stay as they are.
    #[test]
    fn a_loops_ends_meet_where_a_hair_parts_them() {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let square = |gap: f64| {
            vec![
                line(v(0.0, 0.0), v(4.0, 0.0)),
                line(v(4.0, 0.0), v(4.0, 4.0)),
                line(v(4.0 - gap, 4.0), v(0.0, 4.0)),
                line(v(0.0, 4.0), v(0.0, 0.0)),
            ]
        };
        let met = |segs: &[Seg2]| loop_with_ends_met(segs, 1e-7, 2e-5);
        assert_eq!(met(&square(5e-6)), square(0.0));
        for gap in [0.0, 5e-8, 5e-5] {
            assert_eq!(met(&square(gap)), square(gap));
        }
        let half = |start: f64, y: f64| Seg2::Arc {
            center: v(0.0, y),
            radius: 2.0,
            start,
            sweep: std::f64::consts::PI,
        };
        let disc = [line(v(-2.0, 0.0), v(2.0 - 5e-6, 0.0)), half(0.0, 0.0)];
        let got = met(&disc);
        assert_eq!(got[1], disc[1]);
        assert_eq!(seg_end(&got[0]), seg_start(&disc[1]));
        let arcs = [half(0.0, 0.0), half(std::f64::consts::PI, 5e-6)];
        assert_eq!(met(&arcs), arcs);
        // A side as long as the gap before it would be left with no length: the side before runs on.
        let mut short = square(5e-6);
        short.insert(2, line(v(4.0 - 5e-6, 4.0), v(4.0, 4.0)));
        short[3] = line(v(4.0, 4.0), v(0.0, 4.0));
        let got = met(&short);
        assert_eq!(got[1], line(v(4.0, 0.0), v(4.0 - 5e-6, 4.0)));
        assert_eq!(got[2..], short[2..]);
    }

    /// A square with an edge 6e-7 long in a side loses it, the side before running on, wherever the
    /// loop starts. One 3e-5 long stays. Of two of 1.5e-5 in a row the side before takes the first
    /// and the one after the second, each running on 1.5e-5; of three, the middle one stays, with
    /// the third in it. Between an arc and a line, the line runs back to the arc's end; between two
    /// arcs, nothing changes.
    #[test]
    fn a_loops_shortest_pieces_go_and_their_neighbours_run_on() {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let polygon = |p: &[Vec2]| -> Vec<Seg2> {
            (0..p.len())
                .map(|i| line(p[i], p[(i + 1) % p.len()]))
                .collect()
        };
        let bare = |segs: &[Seg2]| loop_without_short_pieces(segs, 2e-5);
        let square = |notch: &[f64]| {
            let mut p = vec![v(0.0, 0.0), v(4.0, 0.0), v(4.0, 4.0)];
            p.extend(notch.iter().map(|x| v(4.0 - x, 4.0)));
            p.push(v(0.0, 4.0));
            polygon(&p)
        };
        let want = polygon(&[v(0.0, 0.0), v(4.0, 0.0), v(4.0 - 6e-7, 4.0), v(0.0, 4.0)]);
        for turn in 0..5 {
            let mut from = square(&[6e-7]);
            from.rotate_left(turn);
            let got = bare(&from);
            assert_eq!(got.len(), 4);
            assert!(got.iter().all(|s| want.contains(s)), "{turn}: {got:?}");
        }
        // the same short step as a weighted piece goes too; one that runs 1 mm out and back stays
        for (out, count) in [(0.0, 4), (1.0, 5)] {
            let mut from = square(&[6e-7]);
            let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
            let mut w = [0.0; MAX_BEZIER_CTRL];
            let (a, b) = (v(4.0, 4.0), v(4.0 - 6e-7, 4.0));
            p[..4].copy_from_slice(&[a, v(4.0, 4.0 + out), v(4.0 - 6e-7, 4.0 + out), b]);
            w[..4].copy_from_slice(&[1.0, 2.0, 2.0, 1.0]);
            from[2] = Seg2::Rational { n: 3, p, w };
            let got = bare(&from);
            assert_eq!(got.len(), count, "{out}: {got:?}");
            assert_eq!(got.contains(&from[2]), count == 5, "{out}: {got:?}");
        }
        assert_eq!(bare(&square(&[3e-5])), square(&[3e-5]));
        assert_eq!(bare(&square(&[1.5e-5, 3e-5])).len(), 4);
        assert_eq!(bare(&square(&[1.5e-5, 3e-5, 4.5e-5])).len(), 5);
        // A half disc whose chord starts with a piece 1e-6 long.
        let arc = |start: f64, sweep: f64| Seg2::Arc {
            center: Vec2::ZERO,
            radius: 2.0,
            start,
            sweep,
        };
        let half = arc(0.0, std::f64::consts::PI);
        let (from, to) = (seg_start(&half), seg_end(&half));
        let on = to + v(1e-6, 0.0);
        assert_eq!(
            bare(&[half, line(to, on), line(on, from)]),
            [half, line(to, from)]
        );
        // The same from the chord on, where the piece comes last and the chord is laid already.
        assert_eq!(
            bare(&[line(on, from), half, line(to, on)]),
            [line(to, from), half]
        );
        // A piece beside an arc and a line that would be left as short itself stays.
        let stub = [
            half,
            line(to, to + v(1.5e-5, 0.0)),
            line(to + v(1.5e-5, 0.0), to - v(1e-5, 0.0)),
            line(to - v(1e-5, 0.0), from),
        ];
        assert_eq!(bare(&stub), stub);
        // A loop of a curve whose middle lies far off is no short piece, however near its ends.
        let bow = Seg2::Cubic {
            p0: to,
            p1: to + v(-1e-3, 1e-3),
            p2: to + v(-1e-3, -1e-3),
            p3: on,
        };
        assert_eq!(bare(&[half, bow, line(on, from)]).len(), 3);
        // Four points on this one, a quarter apart, all lie on its start.
        let mut p = [to; MAX_BEZIER_CTRL];
        for (i, c) in [0.0, 1.0, -13.0 / 6.0, 13.0 / 6.0, -1.0, 0.0]
            .iter()
            .enumerate()
        {
            p[i] = to + v(1e-2 * c, 0.0);
        }
        let wave = Seg2::Bezier { n: 5, p };
        for t in [0.25, 0.5, 0.75, 1.0] {
            assert!((seg_point_at(&wave, t).x - to.x).abs() < 1e-9, "{t}");
        }
        assert_eq!(bare(&[half, wave, line(to, from)]).len(), 3);
        // Two arcs of one circle with a piece between them.
        let (a, b) = (arc(0.0, 3.0), arc(3.0 + 5e-7, 3.0));
        let ends = [seg_end(&a), seg_start(&b), seg_end(&b), seg_start(&a)];
        let arcs = [a, line(ends[0], ends[1]), b, line(ends[2], ends[3])];
        assert_eq!(bare(&arcs), arcs);
    }

    /// A cut's corner a hair off a line goes onto it, whatever meets there: the foot of the line
    /// for lines and curves, the circle's meeting with it for an arc (the circle of radius 1 round
    /// (3, 0.6) meets y = 0 at x = 3 ± 0.8).
    /// One farther off than the reach, past the line's ends, or already on it stays, and so does
    /// the end of a side too short to keep its way.
    #[test]
    fn a_loops_corners_a_hair_off_a_line_go_onto_it() {
        use crate::vec_geom::Vec2Geom;
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let axis = [[v(0.0, 0.0), v(10.0, 0.0)]];
        let onto = |segs: &[Seg2]| loop_corners_onto_lines(segs, &axis, 2e-5, 1e-9);
        let corners = |segs: &[Seg2]| segs.iter().map(seg_start).collect::<Vec<_>>();
        let polygon = |p: &[Vec2]| -> Vec<Seg2> {
            (0..p.len())
                .map(|i| line(p[i], p[(i + 1) % p.len()]))
                .collect()
        };
        let up = [v(1.0, 4e-6), v(2.0, -7e-6), v(2.0, 5.0), v(1.0, 5.0)];
        let moved = onto(&polygon(&up));
        assert_eq!(corners(&moved), [v(1.0, 0.0), v(2.0, 0.0), up[2], up[3]]);
        for as_is in [
            [v(1.0, 3e-5), v(2.0, -3e-5), v(2.0, 5.0), v(1.0, 5.0)],
            [v(1.0, 0.0), v(2.0, 5e-10), v(2.0, 5.0), v(1.0, 5.0)],
            [v(11.0, 4e-6), v(12.0, 4e-6), v(12.0, 5.0), v(11.0, 5.0)],
        ] {
            assert_eq!(onto(&polygon(&as_is)), polygon(&as_is));
        }
        // A side from one side of the line to the other, 2e-5 long: moved, it would be nothing.
        let short = polygon(&[v(1.0, 1e-5), v(1.0, -1e-5), v(2.0, -5.0), v(2.0, 5.0)]);
        assert_eq!(onto(&short), short);
        // A curve beside a line, as a cut's outline has where it leaves a bend: only its end moves.
        let (p0, p1, p2, p3) = (v(1.0, 4e-6), v(1.0, -0.1), v(1.1, -0.2), v(1.2, -0.3));
        let curved = [
            Seg2::Cubic { p0, p1, p2, p3 },
            line(p3, v(5.0, 5.0)),
            line(v(5.0, 5.0), p0),
        ];
        let want = Seg2::Cubic {
            p0: v(1.0, 0.0),
            p1,
            p2,
            p3,
        };
        assert_eq!(onto(&curved).first(), Some(&want));
        // An arc keeps its circle.
        let start = crate::det::atan2(-0.6 + 1e-6, 0.8);
        let arc = Seg2::Arc {
            center: v(3.0, 0.6),
            radius: 1.0,
            start,
            sweep: 1.0,
        };
        let (from, to) = (seg_start(&arc), seg_end(&arc));
        let beside = [arc, line(to, v(3.0, 5.0)), line(v(3.0, 5.0), from)];
        let moved = onto(&beside);
        assert!(corners(&moved)[0].dist(v(3.8, 0.0)) < 1e-12, "{moved:?}");
        assert!(
            seg_end(&moved[2]).dist(v(3.8, 0.0)) < 1e-12 && seg_end(&moved[0]).dist(to) < 1e-12,
            "{moved:?}"
        );
    }

    /// A short arc lying wholly a hair past the line (tangency-labs/solidcore#3598): moving
    /// either end onto the line where its circle meets it turns the arc back, and moving both
    /// shrinks it to nothing, so both ends stay as drawn. The same loop with one end past and
    /// the other before the line still has that end moved.
    #[test]
    fn a_short_arc_past_the_line_keeps_its_ends() {
        use crate::vec_geom::Vec2Geom;
        let (o, x) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0));
        let top = Vec2::new(0.0, 1.0);
        let lp = |start: f64, sweep: f64| {
            let arc = Seg2::Arc {
                center: o,
                radius: 1.0,
                start,
                sweep,
            };
            let line = |a, b| Seg2::Line { a, b };
            vec![arc, line(seg_end(&arc), top), line(top, seg_start(&arc))]
        };
        let short = lp(-4e-5, 3e-5);
        assert_eq!(loop_ends_onto_line(&short, o, x, 1e-4, 1e-9), short);
        let crossing = lp(-4e-5, 0.5);
        let moved = loop_ends_onto_line(&crossing, o, x, 1e-4, 1e-9);
        let Some(Seg2::Arc { start, sweep, .. }) = moved.first().copied() else {
            panic!("{moved:?}");
        };
        assert!(
            start.abs() < 1e-12 && (sweep - 0.5).abs() < 1e-4,
            "{moved:?}"
        );
        assert!(
            seg_start(&moved[0]).dist(seg_end(&moved[2])) < 1e-12,
            "{moved:?}"
        );
    }

    /// Along the 10 long segment from (0, 0) to (0, 10), a point is beside it from y = -1 to
    /// y = 11 (a tenth of its length past each end), whatever its x; past that it is past the end
    /// it is nearer. Coinciding ends have no beside and no past.
    #[test]
    fn a_point_beside_a_segment_or_past_one_of_its_ends() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0));
        for y in [-1.0, 0.0, 5.0, 10.0, 11.0] {
            assert_eq!(
                end_passed(a, b, Vec2::new(-30.0, y)),
                None,
                "beside at y = {y}"
            );
        }
        assert_eq!(end_passed(a, b, Vec2::new(3.0, -1.5)), Some(a));
        assert_eq!(end_passed(a, b, Vec2::new(-3.0, 11.5)), Some(b));
        assert_eq!(end_passed(a, a, Vec2::new(0.0, 50.0)), None);
    }

    /// From a line along y = -10, the far half of the circle of radius 5 at the origin is its
    /// upper half; a click on its side, or a hair past it, is on the near half, and a line
    /// through the centre has no far half.
    #[test]
    fn the_far_half_of_a_circle_from_a_line() {
        let (a, b, o) = (
            Vec2::new(-20.0, -10.0),
            Vec2::new(20.0, -10.0),
            Vec2::new(0.0, 0.0),
        );
        assert!(far_half_from_line(o, 5.0, a, b, Vec2::new(0.0, 5.0)));
        assert!(!far_half_from_line(o, 5.0, a, b, Vec2::new(0.0, -5.0)));
        assert!(!far_half_from_line(o, 5.0, a, b, Vec2::new(5.0, 0.0)));
        assert!(!far_half_from_line(o, 5.0, a, b, Vec2::new(5.0, 0.1)));
        assert!(!far_half_from_line(
            o,
            5.0,
            Vec2::new(-1.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(0.0, 5.0)
        ));
        assert!(!far_half_from_line(o, 5.0, a, a, Vec2::new(0.0, 5.0)));
    }

    /// Far from the origin the side is told by the circle's own size: a centre 0.0005 above the
    /// line at x = 1e6 still has a far half, as it does at x = 0.
    #[test]
    fn the_far_half_does_not_depend_on_where_the_sketch_is() {
        for x in [0.0, 1.0e6] {
            let (a, b) = (Vec2::new(x - 10.0, 0.0), Vec2::new(x + 10.0, 0.0));
            assert!(
                far_half_from_line(Vec2::new(x, 0.0005), 1.0, a, b, Vec2::new(x, 1.0005)),
                "{x}"
            );
        }
    }

    /// Circles of radius 5 at the origin and 3 at (20, 0): each one's far half faces away from
    /// the other. Concentric circles, and one inside the other, have none.
    #[test]
    fn the_far_half_of_a_circle_from_another() {
        let (o, p) = (Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0));
        assert!(far_half_from_circle(o, 5.0, p, 3.0, Vec2::new(-5.0, 0.0)));
        assert!(!far_half_from_circle(o, 5.0, p, 3.0, Vec2::new(5.0, 0.0)));
        assert!(far_half_from_circle(p, 3.0, o, 5.0, Vec2::new(23.0, 0.0)));
        assert!(!far_half_from_circle(o, 5.0, p, 3.0, Vec2::new(0.0, -5.0)));
        assert!(!far_half_from_circle(o, 5.0, o, 8.0, Vec2::new(-5.0, 0.0)));
        assert!(!far_half_from_circle(
            o,
            1.0,
            Vec2::new(2.0, 0.0),
            10.0,
            Vec2::new(-1.0, 0.0)
        ));
    }

    /// (1, 2) and (4, 6) are 5 apart, 3 apart along x and 4 along y; measured back from (4, 6)
    /// the direction turns to face (1, 2). Level points measure along +x, coinciding points 0.
    #[test]
    fn how_far_apart_two_points_are_along_an_axis() {
        let (a, b) = (Vec2::new(1.0, 2.0), Vec2::new(4.0, 6.0));
        let (d, u) = apart_along(a, b, None);
        assert!((d - 5.0).abs() < 1e-12 && (u.x - 0.6).abs() < 1e-15 && (u.y - 0.8).abs() < 1e-15);
        assert_eq!(apart_along(a, b, Some(Vec2::X)), (3.0, Vec2::X));
        assert_eq!(apart_along(a, b, Some(Vec2::Y)), (4.0, Vec2::Y));
        assert_eq!(apart_along(b, a, Some(Vec2::X)), (3.0, -Vec2::X));
        assert_eq!(
            apart_along(a, Vec2::new(1.0, 9.0), Some(Vec2::X)),
            (0.0, Vec2::X)
        );
        assert_eq!(apart_along(a, a, None), (0.0, Vec2::X));
    }

    /// A circle at (0, 0), the other at (4, 20): along x the other lies to the right, so a
    /// click right of the centre is the near (rightmost) edge, left of it the far one.
    #[test]
    fn the_side_of_a_click_along_an_axis_picks_the_far_edge() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(4.0, 20.0));
        assert_eq!(
            far_side_along(a, b, Vec2::new(5.0, 0.0), Vec2::X),
            Some(false)
        );
        assert_eq!(
            far_side_along(a, b, Vec2::new(-5.0, 0.0), Vec2::X),
            Some(true)
        );
        // Seen from the other circle, the first lies to the left: its rightmost point is far.
        assert_eq!(
            far_side_along(b, a, Vec2::new(7.0, 20.0), Vec2::X),
            Some(true)
        );
        assert_eq!(
            far_side_along(b, a, Vec2::new(1.0, 20.0), Vec2::X),
            Some(false)
        );
        // Along y the other lies above.
        assert_eq!(
            far_side_along(a, b, Vec2::new(0.0, -5.0), Vec2::Y),
            Some(true)
        );
        // Centres one above the other, or a click straight above the centre: no side along x.
        assert_eq!(
            far_side_along(a, Vec2::new(0.0, 20.0), Vec2::new(5.0, 0.0), Vec2::X),
            None
        );
        assert_eq!(far_side_along(a, b, Vec2::new(0.0, 5.0), Vec2::X), None);
    }

    /// A circle of radius 5 at (3, 20) from the point (0, 0). Along the line to it, the near half
    /// faces down. Along x the point lies to the left: a click left of the centre is the near
    /// edge, right of it the far one, wherever up or down it is. A click straight above the
    /// centre has no side along x: the top faces away from the point.
    #[test]
    fn the_side_of_a_click_picks_a_circles_edge_from_a_point() {
        let (c, p) = (Vec2::new(3.0, 20.0), Vec2::new(0.0, 0.0));
        let far = |x: f64, y: f64, dir| far_edge_from_point(c, 5.0, p, Vec2::new(x, y), dir);
        assert!(!far(3.0, 15.0, None) && far(3.0, 25.0, None));
        assert!(!far(-2.0, 20.0, Some(Vec2::X)) && far(8.0, 20.0, Some(Vec2::X)));
        assert!(!far(-1.0, 23.0, Some(Vec2::X)) && far(7.0, 17.0, Some(Vec2::X)));
        assert!(!far(3.0, 15.0, Some(Vec2::Y)) && far(3.0, 25.0, Some(Vec2::Y)));
        assert!(far(3.0, 25.0, Some(Vec2::X)) && !far(3.0, 15.0, Some(Vec2::X)));
    }

    /// From 12 away, a circle of radius 5 is 7 away at its near edge and 17 at its far one; a
    /// point 2 from the centre is 3 within the near edge and 7 from the far one. Each distance
    /// gives back how far the point is from the centre. Between edge points: from (12, 0) to
    /// (5, 0) and (−5, 0); along y, level with the centre, to the highest and the lowest.
    #[test]
    fn the_distance_from_a_point_to_either_edge_of_a_circle() {
        for (apart, inside, far, gap) in [
            (12.0, false, false, 7.0),
            (12.0, false, true, 17.0),
            (2.0, true, false, 3.0),
            (2.0, false, true, 7.0),
        ] {
            assert_eq!(circle_edge_gap(apart, 5.0, inside, far), gap);
            assert_eq!(apart_for_circle_edge_gap(gap, 5.0, inside, far), apart);
        }
        assert!(apart_for_circle_edge_gap(3.0, 5.0, false, true) < 0.0);
        let (o, p) = (Vec2::new(0.0, 0.0), Vec2::new(12.0, 0.0));
        let edge = |far, dir| circle_edge_from_point(o, 5.0, p, far, dir).0;
        assert_eq!(edge(false, None), Vec2::new(5.0, 0.0));
        assert_eq!(edge(true, None), Vec2::new(-5.0, 0.0));
        assert_eq!(edge(false, Some(Vec2::Y)), Vec2::new(0.0, 5.0));
        assert_eq!(edge(true, Some(Vec2::Y)), Vec2::new(0.0, -5.0));
    }

    /// An arc centred at the origin from (5, 0), the point straight above. Within the near edge
    /// along x the distance is radius − offset: moving the centre right shortens the radius and
    /// opens the offset, 2 less for each 1, so the point opens to the left. The far edge,
    /// radius + offset, opens to the right. A circle's radius does not follow its centre.
    #[test]
    fn an_arcs_distance_opens_the_way_its_radius_helps() {
        let (o, start) = (Vec2::new(0.0, 0.0), Some(Vec2::new(5.0, 0.0)));
        let (x, none) = (Vec2::X, Vec2::new(0.0, 0.0));
        assert_eq!(circle_edge_gap_opening(o, start, x, true, false), (x, x));
        assert_eq!(circle_edge_gap_opening(o, start, x, false, true), (x, x));
        assert_eq!(circle_edge_gap_opening(o, start, x, false, false), (-x, -x));
        assert_eq!(circle_edge_gap_opening(o, None, x, true, false), (-x, none));
        assert_eq!(circle_edge_gap_opening(o, None, x, false, true), (x, none));
    }

    /// From a point inside the circle, (2, 0) in a radius of 5 at the origin, the far edge is
    /// across the centre. From the centre itself no half faces away. Straight below the centre,
    /// the point counts as towards +x along x: the leftmost point is the far edge.
    #[test]
    fn a_circles_far_edge_from_a_point_inside_or_level_with_it() {
        let o = Vec2::new(0.0, 0.0);
        let far = |p: Vec2, at: Vec2, dir| far_edge_from_point(o, 5.0, p, at, dir);
        let (left, right) = (Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0));
        assert!(far(Vec2::new(2.0, 0.0), left, None) && !far(Vec2::new(2.0, 0.0), right, None));
        assert!(!far(o, left, None) && !far(o, right, None));
        let below = Vec2::new(0.0, -20.0);
        assert!(far(below, left, Some(Vec2::X)) && !far(below, right, Some(Vec2::X)));
    }

    /// Along x, of (3, 0), (-2, 5), (7, 1) and (-2, -4) the first farthest back is (-2, 5) and
    /// the farthest forward (7, 1); no points have no reach.
    #[test]
    fn the_reach_of_points_along_a_direction() {
        let points = [
            Vec2::new(3.0, 0.0),
            Vec2::new(-2.0, 5.0),
            Vec2::new(7.0, 1.0),
            Vec2::new(-2.0, -4.0),
        ];
        assert_eq!(
            extent_along(&points, Vec2::X),
            Some((Vec2::new(-2.0, 5.0), Vec2::new(7.0, 1.0)))
        );
        assert_eq!(
            extent_along(&points, Vec2::Y),
            Some((Vec2::new(-2.0, -4.0), Vec2::new(-2.0, 5.0)))
        );
        assert_eq!(extent_along(&[], Vec2::X), None);
    }

    /// A line from (1, 2) to (4, 6) runs along (0.6, 0.8); (5, 5) reaches 7 along it, and a
    /// gradient across it (-0.8, 0.6) none. Two coinciding points give no direction.
    #[test]
    fn a_lines_direction_and_how_far_a_gradient_reaches_along_it() {
        let d = line_direction(Vec2::new(1.0, 2.0), Vec2::new(4.0, 6.0)).unwrap();
        assert!(
            (d.x - 0.6).abs() < 1e-15 && (d.y - 0.8).abs() < 1e-15,
            "{d:?}"
        );
        assert!((along(Vec2::new(5.0, 5.0), d) - 7.0).abs() < 1e-12);
        assert!(along(Vec2::new(-0.8, 0.6), d).abs() < 1e-15);
        assert!(line_direction(Vec2::new(3.0, 3.0), Vec2::new(3.0, 3.0)).is_none());
        // Half of the gap of 5 between (1, 2) and (4, 6), along (0.6, 0.8).
        let to = slid_along(
            Vec2::new(1.0, 2.0),
            Vec2::new(4.0, 6.0),
            Vec2::new(10.0, 0.0),
        )
        .unwrap();
        assert!(
            (to.x - 11.5).abs() < 1e-12 && (to.y - 2.0).abs() < 1e-12,
            "{to:?}"
        );
        assert!(slid_along(Vec2::new(3.0, 3.0), Vec2::new(3.0, 3.0), Vec2::ZERO).is_none());
    }

    /// Every point `seg_point_at` computes, at 0…1 in 1/1000 steps, lies in `segs_reach` grown by
    /// 0, for each kind of segment, a partial arc of a huge start angle and coordinates near 1e12;
    /// a pad keeps that distance from the sides; no box for a point not finite, a conic of
    /// negative weight, no segment or an overflow.
    #[test]
    fn segs_reach_holds_every_point_of_the_segments() {
        let v = Vec2::new;
        let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
        p[..5].copy_from_slice(&[
            v(4.0, 0.0),
            v(5.0, 2.0),
            v(2.0, 4.0),
            v(-1.0, 2.0),
            v(0.0, 0.0),
        ]);
        let o = v(1e12, -3e11);
        let segs = [
            Seg2::Line {
                a: v(0.1, 0.2),
                b: v(4.3, -0.7),
            },
            Seg2::Line {
                a: o,
                b: o + v(0.3, 0.1),
            },
            Seg2::Arc {
                center: v(2.0, 2.0),
                radius: 2.0,
                start: 0.3,
                sweep: 1.0,
            },
            Seg2::Arc {
                center: v(-5.0, 1.0),
                radius: -1.5,
                start: 1e15,
                sweep: -0.4,
            },
            Seg2::Cubic {
                p0: v(4.0, 0.0),
                p1: v(5.0, 3.0),
                p2: v(-1.0, 3.0),
                p3: v(0.0, 0.0),
            },
            Seg2::Conic {
                a: v(4.0, 0.0),
                apex: v(2.0, 3.0),
                b: v(0.0, 0.0),
                w: 0.7,
            },
            Seg2::Conic {
                a: o,
                apex: o + v(1.0, 9.0),
                b: o + v(2.0, 0.0),
                w: 30.0,
            },
            Seg2::Bezier { n: 4, p },
        ];
        for s in &segs {
            let (low, high) = segs_reach(std::slice::from_ref(s), 0.0).unwrap();
            for i in 0..=1000 {
                let q = seg_point_at(s, f64::from(i) / 1000.0);
                assert!(
                    q.x >= low.x && q.y >= low.y && q.x <= high.x && q.y <= high.y,
                    "{s:?} {i}"
                );
            }
        }
        let (low, high) = segs_reach(&segs[..1], 0.5).unwrap();
        assert!(low.x <= 0.1 - 0.5 && high.y >= 0.2 + 0.5);
        let nan = Seg2::Line {
            a: v(f64::NAN, 0.0),
            b: v(1.0, 0.0),
        };
        let negative = Seg2::Conic {
            a: v(4.0, 0.0),
            apex: v(2.0, 3.0),
            b: v(0.0, 0.0),
            w: -0.5,
        };
        let huge = Seg2::Line {
            a: v(f64::MAX, 0.0),
            b: v(1.0, 0.0),
        };
        assert_eq!(segs_reach(&[segs[0], nan], 0.0), None);
        assert_eq!(segs_reach(&[negative], 0.0), None);
        assert_eq!(segs_reach(&[], 0.0), None);
        assert_eq!(segs_reach(&[huge], 0.0), None);
        assert_eq!(segs_reach(&segs[..1], f64::NAN), None);
    }

    /// A zigzag cubic span from (0, -10) to (10, 10) reaches only 0 <= x <= 10: a short line at
    /// x = 1000 inside its height cannot meet it, nor one far above it; a line across it can, so
    /// can one 0.5 past its hull's corner within 1, and a piece without a box rules nothing out.
    #[test]
    fn segs_may_meet_rules_out_only_pieces_whose_boxes_are_apart() {
        let v = Vec2::new;
        let span = Seg2::Cubic {
            p0: v(0.0, -10.0),
            p1: v(3.0, -10.0),
            p2: v(7.0, 10.0),
            p3: v(10.0, 10.0),
        };
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        assert!(!segs_may_meet(
            &span,
            &line(v(1000.0, 3.0), v(1002.0, 3.0)),
            1e-6
        ));
        assert!(!segs_may_meet(
            &span,
            &line(v(5.0, 100.0), v(7.0, 100.0)),
            1e-6
        ));
        assert!(segs_may_meet(
            &span,
            &line(v(5.0, -30.0), v(5.0, 30.0)),
            1e-6
        ));
        assert!(segs_may_meet(
            &span,
            &line(v(10.5, 10.5), v(12.0, 12.0)),
            1.0
        ));
        assert!(!segs_may_meet(
            &span,
            &line(v(10.5, 10.5), v(12.0, 12.0)),
            0.1
        ));
        let circle = Seg2::Arc {
            center: v(20.0, 0.0),
            radius: 9.0,
            start: 0.0,
            sweep: 1.0,
        };
        assert!(segs_may_meet(&span, &circle, 1.5));
        assert!(!segs_may_meet(&span, &circle, 0.5));
        let nan = line(v(f64::NAN, 0.0), v(1.0, 0.0));
        assert!(segs_may_meet(&span, &nan, 1e-6));
        assert!(segs_may_meet(&nan, &span, 1e-6));
        assert!(segs_may_meet(
            &span,
            &line(v(1000.0, 3.0), v(1002.0, 3.0)),
            f64::NAN
        ));
    }

    /// A plane at (1, 2, 3) with x along world y and y along world z: sketch (2, 5) is
    /// (1, 2 + 2, 3 + 5) = (1, 4, 8), and at weight 0.5 its homogeneous form is (0.5, 2, 4, 0.5).
    #[test]
    fn a_weighted_sketch_point_is_the_world_point_scaled_with_its_weight() {
        let p = Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            x: Vec3::Y,
            y: Vec3::Z,
        };
        let q = Vec2::new(2.0, 5.0);
        assert_eq!(plane_to_world(&p, q), Vec3::new(1.0, 4.0, 8.0));
        assert_eq!(plane_to_world_weighted(&p, q, 0.5), [0.5, 2.0, 4.0, 0.5]);
        assert_eq!(plane_to_world_weighted(&p, q, 1.0), [1.0, 4.0, 8.0, 1.0]);
    }

    /// Turning the XY plane over keeps its origin and x axis and reverses y, so its normal
    /// x × y becomes -z and the sketch point (0, 1) lands at world (0, -1, 0).
    #[test]
    fn a_plane_turned_over_reverses_y_and_its_normal() {
        let t = plane_turned_over(&Plane::XY);
        assert_eq!(
            (t.origin, t.x, t.y),
            (Plane::XY.origin, Vec3::X, Vec3::new(0.0, -1.0, 0.0))
        );
        assert_eq!(plane_normal(&t), Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(
            plane_to_world(&t, Vec2::new(0.0, 1.0)),
            Vec3::new(0.0, -1.0, 0.0)
        );
    }

    /// A box 4 by 1 cut into 4 by 1 cells, and one standing the other way.
    #[test]
    fn points_over_a_box_are_its_cells_middles() {
        let v = Vec2::new;
        let lying = points_over(v(1.0, 2.0), v(5.0, 3.0), (4, 1));
        assert_eq!(lying, [v(1.5, 2.5), v(2.5, 2.5), v(3.5, 2.5), v(4.5, 2.5)]);
        let standing = points_over(v(0.0, 0.0), v(1.0, 4.0), (2, 1));
        assert_eq!(standing, [v(0.5, 1.0), v(0.5, 3.0)]);
    }

    /// A typed width of 5 on an edge along the x axis lifts the cursor's foot at x = 4 to
    /// y = 5 above the edge and to y = -5 below it; a coinciding edge falls back to the x
    /// axis, so the cursor at (5, 4) seen from (2, 2) corners at (5, 7). The width reads the
    /// same signed distance across: 4 above an edge along the x axis, -3 right of one running
    /// up from (1, 2) to (1, 6).
    #[test]
    fn a_typed_width_corners_and_reads_across_the_first_edge() {
        let v = Vec2::new;
        assert_eq!(
            corner_at_width(v(0.0, 0.0), v(10.0, 0.0), v(4.0, 3.0), 5.0),
            v(4.0, 5.0)
        );
        assert_eq!(
            corner_at_width(v(0.0, 0.0), v(10.0, 0.0), v(4.0, -3.0), 5.0),
            v(4.0, -5.0)
        );
        assert_eq!(
            corner_at_width(v(2.0, 2.0), v(2.0, 2.0), v(5.0, 4.0), 5.0),
            v(5.0, 7.0)
        );
        assert_eq!(width_across(v(0.0, 0.0), v(10.0, 0.0), v(3.0, 4.0)), 4.0);
        assert_eq!(width_across(v(1.0, 2.0), v(1.0, 6.0), v(4.0, 2.0)), -3.0);
    }

    /// A segment 10 long along +x from (1, 2): a square line and a slanted one that meet it, at its
    /// ends too, then lines that miss it, past either end or beside it, and one along it.
    #[test]
    fn a_line_meets_a_segment_at_its_angle() {
        let on = |p: Vec2, d: Vec2| {
            sine_onto_segment(p, d, Vec2::new(1.0, 2.0), Vec2::new(1.0, 0.0), 10.0, 1e-6)
        };
        let up = Vec2::new(0.0, 1.0);
        for x in [1.0, 5.0, 11.0] {
            assert_eq!(on(Vec2::new(x, 2.0), up), Some(1.0));
            assert_eq!(on(Vec2::new(x, 2.0), Vec2::new(0.8, -0.6)), Some(0.6));
        }
        for p in [
            Vec2::new(0.9, 2.0),
            Vec2::new(11.1, 2.0),
            Vec2::new(5.0, 2.1),
        ] {
            assert_eq!(on(p, up), None);
        }
        assert_eq!(on(Vec2::new(5.0, 2.0), Vec2::new(1.0, 0.0)), None);
    }

    /// A line along +x copies 2 to its left at y = 2 and 2 to its right at y = -2; a copy cut
    /// from x = 1 to 3 runs along it, one cut from 3 to 1 (run over) or to a point does not.
    #[test]
    fn a_line_copy_lies_to_the_left_and_a_run_over_copy_runs_back() {
        let v = Vec2::new;
        assert_eq!(
            line_copy(v(0.0, 0.0), v(4.0, 0.0), 2.0),
            Some((v(0.0, 2.0), v(4.0, 2.0)))
        );
        assert_eq!(
            line_copy(v(0.0, 0.0), v(4.0, 0.0), -2.0),
            Some((v(0.0, -2.0), v(4.0, -2.0)))
        );
        assert_eq!(line_copy(v(1.0, 1.0), v(1.0, 1.0), 2.0), None);
        assert!(runs_along(
            v(1.0, 2.0),
            v(3.0, 2.0),
            v(0.0, 0.0),
            v(4.0, 0.0),
            1e-7
        ));
        assert!(!runs_along(
            v(3.0, 2.0),
            v(1.0, 2.0),
            v(0.0, 0.0),
            v(4.0, 0.0),
            1e-7
        ));
        assert!(!runs_along(
            v(3.0, 2.0),
            v(3.0, 2.0),
            v(0.0, 0.0),
            v(4.0, 0.0),
            1e-7
        ));
    }

    /// A radius of 3 copied by 2 toward its centre is 1, away from it 5, and by 3 or 4 toward it
    /// there is nothing left.
    #[test]
    fn an_arc_copy_has_a_radius_until_the_distance_uses_it_up() {
        assert_eq!(arc_copy_radius(3.0, true, 2.0), Some(1.0));
        assert_eq!(arc_copy_radius(3.0, true, -2.0), Some(5.0));
        assert_eq!(arc_copy_radius(3.0, false, -2.0), Some(1.0));
        assert_eq!(arc_copy_radius(3.0, true, 3.0), None);
        assert_eq!(arc_copy_radius(3.0, false, -4.0), None);
    }

    /// Along the segment from (2, 0) to (6, 0): (3, 0) lies a quarter of the way, (1, 0) before it.
    /// Along the quarter circle from (1, 0) to (0, 1): 45 degrees is half way, and the point at
    /// -45 degrees isn't on it, whichever way it is walked.
    #[test]
    fn a_point_lies_a_share_of_the_way_along_a_segment_or_an_arc() {
        let v = Vec2::new;
        assert_eq!(
            along_segment(v(2.0, 0.0), v(6.0, 0.0), v(3.0, 0.0)),
            Some(0.25)
        );
        assert_eq!(
            along_segment(v(2.0, 0.0), v(6.0, 0.0), v(1.0, 0.0)),
            Some(-0.25)
        );
        assert_eq!(along_segment(v(2.0, 0.0), v(2.0, 0.0), v(1.0, 0.0)), None);
        let (o, x, y) = (v(0.0, 0.0), v(1.0, 0.0), v(0.0, 1.0));
        let half = std::f64::consts::FRAC_1_SQRT_2;
        for (ends, ccw) in [((x, y), true), ((y, x), false)] {
            let on = along_arc(o, ends, ccw, v(half, half)).unwrap();
            assert!((on - 0.5).abs() < 1e-12, "{on}");
            assert!(along_arc(o, ends, ccw, v(half, -half)).unwrap() > 1.0);
        }
        assert_eq!(along_arc(o, (x, x), true, y), None);
    }

    /// The right side of a 10 x 6 rectangle moved out by 2 and in by 3: 12 x 6 and 7 x 6. With its
    /// lower right corner rounded 1, the round goes along, and the area is less (1 - pi/4). The
    /// side split in two moves whole; half of it can't move alone. In by the whole width there is
    /// nothing left.
    #[test]
    fn a_loop_s_side_moves_and_its_neighbours_follow() {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let area = |segs: &[Seg2]| {
            let points: Vec<Vec2> = segs.iter().flat_map(|s| seg_polyline(s, 1e-6)).collect();
            let next = points.iter().cycle().skip(1);
            points
                .iter()
                .zip(next)
                .map(|(p, q)| p.x * q.y - q.x * p.y)
                .sum::<f64>()
                / 2.0
        };
        let square = [
            line(v(0.0, 0.0), v(10.0, 0.0)),
            line(v(10.0, 0.0), v(10.0, 6.0)),
            line(v(10.0, 6.0), v(0.0, 6.0)),
            line(v(0.0, 6.0), v(0.0, 0.0)),
        ];
        let right = [false, true, false, false];
        for (by, want) in [(2.0, 72.0), (-3.0, 42.0)] {
            let out = loop_with_lines_moved(&square, &right, v(by, 0.0), 1e-6).unwrap();
            assert!((area(&out) - want).abs() < 1e-9, "{out:?}");
        }
        assert_eq!(
            loop_with_lines_moved(&square, &right, v(-10.0, 0.0), 1e-6),
            None
        );
        let rounded = [
            line(v(0.0, 0.0), v(9.0, 0.0)),
            Seg2::Arc {
                center: v(9.0, 1.0),
                radius: 1.0,
                start: -std::f64::consts::FRAC_PI_2,
                sweep: std::f64::consts::FRAC_PI_2,
            },
            line(v(10.0, 1.0), v(10.0, 6.0)),
            line(v(10.0, 6.0), v(0.0, 6.0)),
            line(v(0.0, 6.0), v(0.0, 0.0)),
        ];
        let out = loop_with_lines_moved(
            &rounded,
            &[false, false, true, false, false],
            v(2.0, 0.0),
            1e-6,
        )
        .unwrap();
        let want = 72.0 - (1.0 - std::f64::consts::FRAC_PI_4);
        assert!((area(&out) - want).abs() < 1e-4, "{out:?}");
        let split = [
            line(v(0.0, 0.0), v(10.0, 0.0)),
            line(v(10.0, 0.0), v(10.0, 2.0)),
            line(v(10.0, 2.0), v(10.0, 6.0)),
            line(v(10.0, 6.0), v(0.0, 6.0)),
            line(v(0.0, 6.0), v(0.0, 0.0)),
        ];
        let both = [false, true, true, false, false];
        let out = loop_with_lines_moved(&split, &both, v(2.0, 0.0), 1e-6).unwrap();
        assert!((area(&out) - 72.0).abs() < 1e-9, "{out:?}");
        let half = [false, true, false, false, false];
        assert_eq!(
            loop_with_lines_moved(&split, &half, v(2.0, 0.0), 1e-6),
            None
        );
    }

    /// A 10 x 6 rectangle whose right side is in two lines, the lower one off what is shown: both
    /// are the side, and nothing is where only the left is shown. The side's line crosses a line
    /// from (2, 1) along +x 8 along it, one for one, and one from there along
    /// (0.8, 0.6) 10 along it, 1.25 for each unit.
    #[test]
    fn a_side_is_what_is_shown_of_it_and_what_runs_on() {
        let v = Vec2::new;
        let line = |a, b| Seg2::Line { a, b };
        let segs = [
            line(v(10.0, 2.0), v(10.0, 6.0)),
            line(v(10.0, 6.0), v(0.0, 6.0)),
            line(v(0.0, 6.0), v(0.0, 0.0)),
            line(v(0.0, 0.0), v(10.0, 0.0)),
            line(v(10.0, 0.0), v(10.0, 2.0)),
        ];
        let (at, way) = (v(10.0, 3.0), v(1.0, 0.0));
        assert_eq!(
            side_lines(&segs, at, way, 1e-6, |p| p.y > 3.0),
            [true, false, false, false, true]
        );
        assert_eq!(side_lines(&segs, at, way, 1e-6, |p| p.x < 1.0), [false; 5]);
        assert_eq!(
            crossing_along(v(2.0, 1.0), v(1.0, 0.0), at, way),
            Some((8.0, 1.0))
        );
        let (u, per) = crossing_along(v(2.0, 1.0), v(0.8, 0.6), at, way).unwrap();
        assert!((u - 10.0).abs() < 1e-12 && (per - 1.25).abs() < 1e-12);
        assert_eq!(crossing_along(v(2.0, 1.0), v(0.0, 1.0), at, way), None);
        let corners = [(v(10.0, 6.0), v(12.0, 6.0))];
        assert_eq!(
            with_corner(v(10.0, 6.0 + 1e-9), &corners, 1e-6),
            v(12.0, 6.0)
        );
        assert_eq!(with_corner(v(0.0, 6.0), &corners, 1e-6), v(0.0, 6.0));
    }

    /// A 30 mm side and square corners: a round of radius r takes r of it at each end. Both ends
    /// use it up at 15, one at 30, whatever radius they have now. Two half-corners of 30 degrees
    /// (lines at 60) take r / tan 30 each, so 30 mm lasts to 15 tan 30.
    #[test]
    fn rounds_use_up_the_line_between_them() {
        let v = Vec2::new;
        let both = radius_using_up_line(
            [v(3.0, 0.0), v(25.0, 0.0)],
            [Some((v(0.0, 0.0), 3.0)), Some((v(30.0, 0.0), 5.0))],
        );
        assert!(both.is_some_and(|r| (r - 15.0).abs() < 1e-12), "{both:?}");
        let one = radius_using_up_line(
            [v(0.0, 4.0), v(0.0, 30.0)],
            [Some((v(0.0, 0.0), 4.0)), None],
        );
        assert!(one.is_some_and(|r| (r - 30.0).abs() < 1e-12), "{one:?}");
        let tan30 = 1.0 / 3.0_f64.sqrt();
        let at = 2.0 / tan30;
        let sharp = radius_using_up_line(
            [v(at, 0.0), v(30.0 - at, 0.0)],
            [Some((v(0.0, 0.0), 2.0)), Some((v(30.0, 0.0), 2.0))],
        );
        assert!(
            sharp.is_some_and(|r| (r - 15.0 * tan30).abs() < 1e-12),
            "{sharp:?}"
        );
        assert_eq!(
            radius_using_up_line([v(0.0, 0.0), v(30.0, 0.0)], [None, None]),
            None
        );
        assert_eq!(
            radius_using_up_line([v(1.0, 1.0), v(1.0, 1.0)], [Some((v(0.0, 0.0), 1.0)), None]),
            None
        );
    }

    /// Curves count to their farthest point, which is neither an end nor a control point. The
    /// box of every kind of segment holds the points along it and touches some on each side.
    #[test]
    fn a_segment_that_is_not_finite_has_no_box() {
        let v = Vec2::new;
        let (o, p) = (v(0.0, 0.0), v(2.0, 1.0));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let q = v(bad, 0.0);
            let conic = |a, apex, b, w| Seg2::Conic { a, apex, b, w };
            let cubic = |p0, p1, p2, p3| Seg2::Cubic { p0, p1, p2, p3 };
            let arc = |center, radius, start, sweep| Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            };
            for s in [
                Seg2::Line { a: q, b: p },
                Seg2::Line {
                    a: p,
                    b: v(0.0, bad),
                },
                conic(q, o, p, 1.0),
                conic(o, q, p, 1.0),
                conic(o, p, q, 1.0),
                conic(o, v(1.0, 2.0), p, bad),
                cubic(q, o, p, p),
                cubic(o, q, p, p),
                cubic(o, p, q, p),
                cubic(o, p, p, q),
                arc(q, 1.0, 0.0, 1.0),
                arc(o, bad, 0.0, 1.0),
                arc(o, 1.0, bad, 1.0),
                arc(o, 1.0, 0.0, bad),
            ] {
                assert!(seg_bounds(&s).is_none(), "{s:?}");
                assert!(segs_size(&[Seg2::Line { a: o, b: p }, s], 0.3).is_none());
            }
            assert!(segs_size(&[Seg2::Line { a: o, b: p }], bad).is_none());
        }
    }

    #[test]
    fn a_segments_box_is_exact() {
        let v = Vec2::new;
        let conic = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(1.0, 2.0),
            b: v(2.0, 0.0),
            w: 3.0,
        };
        // The top of a conic is at w / (1 + w) of its apex.
        let b = seg_bounds(&conic).unwrap();
        assert!(b.min.dist(v(0.0, 0.0)) < 1e-12 && b.max.dist(v(2.0, 1.5)) < 1e-12);
        let cubic = Seg2::Cubic {
            p0: v(0.0, 0.0),
            p1: v(5.0, 4.0),
            p2: v(-3.0, 1.0),
            p3: v(1.0, -2.0),
        };
        let arc = Seg2::Arc {
            center: v(1.0, 1.0),
            radius: 2.0,
            start: 0.5,
            sweep: 3.0,
        };
        for s in [conic, cubic, arc] {
            let b = seg_bounds(&s).unwrap();
            let sampled: crate::Aabb2 = (0..=100_000)
                .map(|i| seg_point_at(&s, f64::from(i) / 100_000.0))
                .collect();
            assert!(b.min.dist(sampled.min) < 1e-8 && b.max.dist(sampled.max) < 1e-8);
        }
        let flat = Seg2::Conic {
            a: v(0.0, 0.0),
            apex: v(1.0, 2.0),
            b: v(2.0, 0.0),
            w: 0.0,
        };
        assert!(seg_bounds(&flat).is_none());
    }

    #[test]
    fn segments_are_measured_along_an_angle() {
        let v = Vec2::new;
        let line = Seg2::Line {
            a: v(1.0, 1.0),
            b: v(4.0, 5.0),
        };
        let size = segs_size(&[line], crate::det::atan2(4.0, 3.0)).unwrap();
        assert!(size.dist(v(5.0, 0.0)) < 1e-12);
        assert!(segs_size(&[], 0.0).is_none());
    }
}
