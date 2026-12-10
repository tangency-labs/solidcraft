//! The maths of a sketch segment ([`Seg2`]) and its plane ([`Plane`]) that a sweep path needs on
//! plain values: a segment's ends, points, end directions, reversal and polyline, and a plane's
//! normal and its map of sketch points and directions into space.
//!
//! One implementation: the applications' maths crate calls these for the same operations, and the
//! code moved here unchanged, operation for operation, so results are bit-identical.

use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Plane, Seg2, Vec2, Vec3};

use crate::vec_geom::Vec2Geom;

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

/// Where the segment starts.
pub fn seg_start(s: &Seg2) -> Vec2 {
    match *s {
        Seg2::Line { a, .. } | Seg2::Conic { a, .. } => a,
        Seg2::Cubic { p0, .. } => p0,
        Seg2::Bezier { p, .. } => p[0],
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
        Seg2::Bezier { n, ref p } => bezier_controls(n, p).last().copied().unwrap_or(p[0]),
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
    }
}

/// The first derivative at parameter `t` (0…1), preserving each segment's evaluation order.
pub fn seg_derivative(s: &Seg2, t: f64) -> Vec2 {
    match *s {
        Seg2::Line { a, b } => b - a,
        Seg2::Arc {
            radius,
            start,
            sweep,
            ..
        } => Vec2::from_angle(start + sweep * t).perp() * (radius * sweep),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            let u = 1.0 - t;
            (p1 - p0) * (3.0 * u * u) + (p2 - p1) * (6.0 * u * t) + (p3 - p2) * (3.0 * t * t)
        }
        Seg2::Conic { a, apex, b, w } => {
            let u = 1.0 - t;
            let (n, d) = (
                a * (u * u) + apex * (2.0 * w * u * t) + b * (t * t),
                u * u + 2.0 * w * u * t + t * t,
            );
            let (dn, dd) = (
                a * (-2.0 * u) + apex * (2.0 * w * (1.0 - 2.0 * t)) + b * (2.0 * t),
                -2.0 * u + 2.0 * w * (1.0 - 2.0 * t) + 2.0 * t,
            );
            (dn * d - n * dd) / (d * d).max(1e-300)
        }
        Seg2::Bezier { n, ref p } => {
            let c = bezier_controls(n, p);
            // bezier_controls keeps at least two controls, so the degree is unchanged.
            let diffs: Vec<Vec2> = c
                .windows(2)
                .filter_map(|pair| {
                    let [a, b] = pair else { return None };
                    Some((*b - *a) * c.len().saturating_sub(1) as f64)
                })
                .collect();
            casteljau(&diffs, t).0
        }
    }
}

/// The unit direction of the derivative at `t`; `None` unless its length is finite and above
/// [`crate::vec_geom::EPS`]. Unlike an end direction, a collapsed derivative has no fallback.
pub fn seg_unit_tangent(s: &Seg2, t: f64) -> Option<Vec2> {
    seg_derivative(s, t).normalized()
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
        Seg2::Bezier { n, ref p } => {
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
        Seg2::Bezier { n, ref p } => {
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
    }
}

/// Points along the segment from its start to its end, every chord within `tol` of it.
pub fn seg_polyline(s: &Seg2, tol: f64) -> Vec<Vec2> {
    if let Seg2::Line { a, b } = *s {
        return vec![a, b];
    }
    let tol = if let Seg2::Arc { radius, .. } = *s {
        tol.max(radius.abs() * 1e-6)
    } else {
        tol
    }
    .max(1e-9);
    let n = (seg_chords(s, tol).ceil() as usize).clamp(2, 4096);
    (0..=n)
        .map(|i| seg_point_at(s, i as f64 / n as f64))
        .collect()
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

/// The plane turned over: the same origin and x axis, y reversed, so a turn that is clockwise
/// on `p` is counter-clockwise on it.
pub fn plane_turned_over(p: &Plane) -> Plane {
    Plane {
        origin: p.origin,
        x: p.x,
        y: p.y * -1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3-4-5 line has direction (3/5, 4/5). At the rightmost point of a circle, a positive
    /// sweep points up and a negative one down. Polynomial straight runs keep their degree's speed.
    #[test]
    fn segment_derivatives_and_tangents_keep_their_closed_form_directions() {
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(3.0, 4.0),
        };
        assert_eq!(seg_derivative(&line, 0.5), Vec2::new(3.0, 4.0));
        assert_eq!(seg_unit_tangent(&line, 0.5), Some(Vec2::new(0.6, 0.8)));
        for sweep in [std::f64::consts::FRAC_PI_2, -std::f64::consts::FRAC_PI_2] {
            let arc = Seg2::Arc {
                center: Vec2::ZERO,
                radius: 2.0,
                start: 0.0,
                sweep,
            };
            assert_eq!(seg_derivative(&arc, 0.0), Vec2::new(0.0, 2.0 * sweep));
            assert_eq!(
                seg_unit_tangent(&arc, 0.0),
                Some(Vec2::new(0.0, sweep.signum()))
            );
        }
        let cubic = Seg2::Cubic {
            p0: Vec2::ZERO,
            p1: Vec2::new(1.0, 2.0),
            p2: Vec2::new(3.0, 2.0),
            p3: Vec2::new(4.0, 0.0),
        };
        assert_eq!(seg_derivative(&cubic, 0.5), Vec2::new(4.5, 0.0));
        let conic = Seg2::Conic {
            a: Vec2::ZERO,
            apex: Vec2::new(1.0, 2.0),
            b: Vec2::new(2.0, 0.0),
            w: 1.0,
        };
        assert_eq!(seg_derivative(&conic, 0.5), Vec2::new(2.0, 0.0));
        let mut points = [Vec2::ZERO; MAX_BEZIER_CTRL];
        for (i, point) in points.iter_mut().take(5).enumerate() {
            *point = Vec2::new(i as f64, 0.0);
        }
        assert_eq!(
            seg_derivative(&Seg2::Bezier { n: 4, p: points }, 0.5),
            Vec2::new(4.0, 0.0)
        );
    }

    /// Normalization admits a length strictly above EPS, with no invented direction at zero,
    /// the boundary, or a non-finite derivative. An arc's derivative includes radius and sweep.
    #[test]
    fn a_segment_unit_tangent_keeps_the_shared_direction_threshold() {
        let direction = |b| seg_unit_tangent(&Seg2::Line { a: Vec2::ZERO, b }, 0.0);
        assert_eq!(direction(Vec2::ZERO), None);
        assert_eq!(direction(Vec2::new(crate::vec_geom::EPS, 0.0)), None);
        assert_eq!(
            direction(Vec2::new(2.0 * crate::vec_geom::EPS, 0.0)),
            Some(Vec2::X)
        );
        assert_eq!(direction(Vec2::new(f64::NAN, 0.0)), None);
        assert_eq!(direction(Vec2::new(f64::INFINITY, 0.0)), None);
        let tiny = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 1e-10,
            start: 0.0,
            sweep: 1.0,
        };
        assert_eq!(seg_unit_tangent(&tiny, 0.0), None);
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
}
