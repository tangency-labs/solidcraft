//! Circular rational splines, certified on the control points rather than samples.
//! Recognition shared by STEP and exact modelling paths. No recursion.
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing certificate comparisons

use super::vec::VecExt;
use super::{Curve, CurveEval};
use crate::geom::extent3d::Extent3d;
use crate::math::{det, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::math::gamma;
use std::f64::consts::{PI, TAU};
fn p3(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// Recognise one circular arc over a trimmed spline interval. The returned axis follows
/// the spline, including reversed control nets; the angle includes complete turns.
/// The plane and sphere certificate and tolerances are those used by STEP.
pub fn spline_circle(
    knots: &[f64],
    homogeneous: &[[f64; 4]],
    t0: f64,
    t1: f64,
) -> Option<(Vec3, Vec3, Vec3, f64)> {
    let curve = trimmed(knots, homogeneous, t0, t1)?;
    let eval = CurveEval::new(&curve).ok()?;
    circle_through(&curve, t0, t1, |t| eval.point(t))
}

/// [`spline_circle`] with the spline's points from `at`, the caller's own evaluation of the same
/// spline at a parameter. The circle goes through three of them, so its last digits are those of
/// the caller's points; that the spline lies on it is proved on the control points either way.
pub fn spline_circle_through(
    knots: &[f64],
    homogeneous: &[[f64; 4]],
    t0: f64,
    t1: f64,
    at: impl Fn(f64) -> Option<Vec3>,
) -> Option<(Vec3, Vec3, Vec3, f64)> {
    circle_through(&trimmed(knots, homogeneous, t0, t1)?, t0, t1, at)
}

/// Whether the centre of the circle an edge on this rational spline is read as
/// ([`crate::query::circle_edge::edge_circle`]) may lie within `reach` of one of `picks`: `false`
/// only when it does not, or when the spline is read as no circle. For leaving out a body before
/// its kernel form is made; whether the spline is a circle is not decided.
///
/// [`Ellipse::is_nurb_curve_circle`](crate::curve::ellipse::Ellipse::is_nurb_curve_circle) takes a
/// spline of degree 2 only, whatever part of it the edge is trimmed to, and centres it by its
/// points at 0, 0.45 and 0.9 of its domain. Those are the points taken here. The two evaluations,
/// and a placement between them, differ by rounding: `e`, of the size of the control points and
/// the picks (a rigid move takes no point further out than both picks and the point together, one
/// pick being the other moved). With `h` the height of the three points' triangle over its longest
/// side, `e` moves the centre by a few `e R / h`, which is added to `reach`; where `h` is lost in
/// `e` the centre may be anywhere. A radius over 1e6 times the length between the points is read
/// as no circle, so a straight spline, whose radius is over that however `e` falls, is left out.
///
/// Conservative (`true`) for a weight that is not positive and numbers that are not finite.
#[must_use]
pub fn spline_circle_centre_may_reach(
    knots: &[f64],
    homogeneous: &[[f64; 4]],
    picks: &[Vec3],
    reach: f64,
) -> bool {
    match knots.len().checked_sub(homogeneous.len() + 1) {
        Some(2) => {}
        Some(_) => return false,
        None => return true,
    }
    let mut size = 0.0f64;
    for &[x, y, z, w] in homogeneous {
        let far = Vec3 { x, y, z }.len() / w;
        if !(w > 0.0 && far.is_finite()) {
            return true;
        }
        size = size.max(far);
    }
    let (Some(&lo), Some(&hi)) = (knots.get(2), knots.get(homogeneous.len())) else {
        return true;
    };
    let Ok(eval) = CurveEval::new(&Curve::RationalSpline {
        knots: knots.to_vec(),
        homogeneous: homogeneous.to_vec(),
    }) else {
        return true;
    };
    let at = |s: f64| eval.point(lo + (hi - lo) * s);
    let (Some(a), Some(b), Some(c)) = (at(0.0), at(0.45), at(0.9)) else {
        return true;
    };
    let e = gamma(32) * picks.iter().fold(size, |s, p| s + p.len());
    let (ab, ac, bc) = (b - a, c - a, c - b);
    let longest = ab.len().max(ac.len()).max(bc.len());
    // The points are one: a degenerate curve, read as no circle.
    if longest < EFF_ZERO {
        return false;
    }
    let n = ab.cross(ac);
    let h = n.len() / longest;
    // R = |ab| |bc| |ca| / (2 |n|), and |n| = h longest: the least it is with `h` off by `e`s.
    let least = ab.len() * bc.len() * ac.len() / (2.0 * longest * (h + 8.0 * e));
    if least > 2.0 * (ab.len() + bc.len()) / EFF_ZERO_SQRT {
        return false;
    }
    if !(h > 8.0 * e) {
        return true;
    }
    let centre = a + (n.cross(ab) * ac.dot(ac) + ac.cross(n) * ab.dot(ab)) * (0.5 / n.dot(n));
    let off = 32.0 * e * (a - centre).len() / h;
    let there = Extent3d::from_bounds(centre.x, centre.y, centre.z, centre.x, centre.y, centre.z);
    picks.iter().any(|&p| there.may_reach_point(p, reach + off))
}

/// The spline from `t0` to `t1`, as a curve with finite points and positive weights.
fn trimmed(knots: &[f64], homogeneous: &[[f64; 4]], t0: f64, t1: f64) -> Option<Curve> {
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    let degree = knots.len().checked_sub(homogeneous.len().checked_add(1)?)?;
    if !(t0 >= *knots.get(degree)? && t1 <= *knots.get(homogeneous.len())?) {
        return None;
    }
    let (knots, homogeneous) = super::pcurve::segment(degree, knots, homogeneous, t0, t1).ok()?;
    homogeneous
        .iter()
        .all(|h| h.iter().all(|v| v.is_finite()) && h.last().is_some_and(|w| *w > 0.0))
        .then_some(Curve::RationalSpline { knots, homogeneous })
}

fn circle_through(
    curve: &Curve,
    t0: f64,
    t1: f64,
    at: impl Fn(f64) -> Option<Vec3>,
) -> Option<(Vec3, Vec3, Vec3, f64)> {
    const CIRCLE_SAMPLES: usize = 64;
    let Curve::RationalSpline { homogeneous, .. } = curve else {
        return None;
    };
    let at = |s: f64| at(t0 + (t1 - t0) * s);
    let samples: Vec<Vec3> = (0..=CIRCLE_SAMPLES)
        .map(|k| at(k as f64 / CIRCLE_SAMPLES as f64))
        .collect::<Option<_>>()?;
    let (a, m, c) = (at(0.0)?, at(1.0 / 3.0)?, at(2.0 / 3.0)?);
    let (ab, ac) = (m - a, c - a);
    let n = ab.cross(ac);
    let nn = n.dot(n);
    if !(nn > 0.0) {
        return None;
    }
    // The circumcentre of a, m and c.
    let centre = a + (n.cross(ab) * ac.dot(ac) + ac.cross(n) * ab.dot(ab)) * (0.5 / nn);
    let radius = (a - centre).len();
    let axis = n.normalized()?;
    let x = (a - centre).normalized()?;
    let y = axis.cross(x);
    // On the circle to 1e-9 of the spline's own size, its samples' spread, the same wherever it
    // lies; not of the circle's radius and centre: three points of a spline that is nearly
    // straight lie on a circle kilometres wide, 1e-9 of which is microns, and a sweep's straight
    // seam microns off any circle was taken for one, about 4 µm off its face (#21379). The
    // samples only measure the size; whether the spline is on the circle is proved on all of it.
    let inf = f64::INFINITY;
    let (mut lo, mut hi) = (
        Vec3 {
            x: inf,
            y: inf,
            z: inf,
        },
        Vec3 {
            x: -inf,
            y: -inf,
            z: -inf,
        },
    );
    for p in &samples {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return None;
        }
        lo = Vec3 {
            x: lo.x.min(p.x),
            y: lo.y.min(p.y),
            z: lo.z.min(p.z),
        };
        hi = Vec3 {
            x: hi.x.max(p.x),
            y: hi.y.max(p.y),
            z: hi.z.max(p.z),
        };
    }
    if !on_circle(
        curve,
        homogeneous,
        centre,
        axis,
        radius,
        1e-9 * (hi - lo).len(),
    ) {
        return None;
    }
    let (mut swept, mut last) = (0.0, 0.0);
    for p in samples {
        let d = p - centre;
        let angle = det::atan2(d.dot(y), d.dot(x));
        let step = (angle - last + PI).rem_euclid(TAU) - PI;
        // Samples a fraction of a turn apart: a step back is not this spline's way round.
        if !(step >= -1e-9) {
            return None;
        }
        swept += step;
        last = angle;
    }
    // The arc must bow out of its chord by more than 1e-6 of the spline's size. A spline that
    // straight lies within the proof's reach of a circle of almost any radius through three of
    // its points, so that circle is not the spline's: a straight 3 mm edge was read as an arc
    // of radius 8.8e8 mm, and its NURBS form's middle point, 1e9 mm out, made SMLib refuse the
    // face (#20805). Refused, the spline stays the file's spline, which it is exactly.
    let sagitta = 2.0 * radius * det::powi(det::sin(0.25 * swept.min(PI)), 2);
    if !(sagitta > 1e-6 * (hi - lo).len()) {
        return None;
    }
    Some((a, centre, axis, swept))
}

/// Whether every point of the rational spline `curve` (control points `homogeneous`) lies within
/// `reach` of the circle of `centre`, unit `axis` and `radius`, plus the rounding of deciding it,
/// proved on the control points over the whole parameter range (`definitions-and-certificates.md`
/// §7, "a check at sample points proves nothing"):
/// - in the circle's plane: with positive weights each point of the spline is a convex
///   combination of its control points, so none is further from the plane than the furthest of
///   them; plus the rounding of that distance, `γ_8` of the numbers it works on;
/// - on the circle's sphere: by [`super::sphere::curve_on_sphere`], which proves
///   `|H − C W|² − R² W²` on the Bézier pieces' Bernstein coefficients. A coefficient bound `F`
///   holds the spline within `F / (W² R)` of the sphere, and `W` is at least the least weight
///   `w_lo`, so its tolerance `rel_tol (R w_max)²` is set to hold it within `reach` (plus the
///   rounding of the homogeneous points, `γ_3` of the largest control point, and of the
///   coefficients, which `curve_on_sphere` adds).
///
/// The caller has refused weights that are not positive and points that are not finite.
fn on_circle(
    curve: &Curve,
    homogeneous: &[[f64; 4]],
    centre: Vec3,
    axis: Vec3,
    radius: f64,
    reach: f64,
) -> bool {
    let (mut w_lo, mut w_hi, mut far) = (f64::INFINITY, 0.0f64, 0.0f64);
    for h in homogeneous {
        let [x, y, z, w] = *h;
        let p = Vec3 {
            x: x / w,
            y: y / w,
            z: z / w,
        };
        let off = (p - centre).dot(axis).abs();
        if !(off <= reach + gamma(8) * (p.len() + centre.len())) {
            return false;
        }
        (w_lo, w_hi, far) = (w_lo.min(w), w_hi.max(w), far.max(p.len()));
    }
    let within = reach + gamma(3) * far * (w_hi / w_lo);
    let rel_tol = within / radius * (w_lo / w_hi) * (w_lo / w_hi);
    rel_tol.is_finite()
        && super::sphere::curve_on_sphere(curve, p3(centre), radius, rel_tol).is_ok()
}
