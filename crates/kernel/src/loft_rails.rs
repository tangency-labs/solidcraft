//! Loft section curves (#201): sketch curves and path segments as exact NURBS curves
//! ([`path_seg_nurbs`], [`loft_curve`]), as scx's lofts take them. scx follows guide rails and
//! pairs the sections itself.

use solidcraft_geom::bspline::CurveN;
use solidcraft_geom::prelude::*;
use solidcraft_values::{Plane, Seg2, Vec3};

use crate::{KernelError, Result};

/// An scx line (over [`crate::freeform::INTERVAL`]) or NURBS curve as a homogeneous NURBS curve.
pub(crate) fn nurbs(c: &scx_curve::Curve) -> Result<CurveN<4>> {
    Ok(match c {
        scx_curve::Curve::Line(l) => {
            let (a, d) = (l.origin(), l.direction());
            let b = a + d;
            CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]] }
        }
        scx_curve::Curve::Nurbs(n) => scx_nurbs_n(n),
        _ => return Err(KernelError::Invalid("a loft section curve that is not a line or a spline".into())),
    })
}

/// An scx NURBS curve as a homogeneous NURBS curve (the same degree, knots and curve).
pub(crate) fn scx_nurbs_n(n: &scx_nurbs::NurbsCurve<3>) -> CurveN<4> {
    let ctrl = match n.weights() {
        None => n.points().iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
        Some(w) => n.points().iter().zip(w).map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, *w]).collect(),
    };
    CurveN { degree: n.degree(), knots: n.knots().to_vec(), ctrl }
}

/// A 3D path segment as an exact homogeneous NURBS curve on `[0, 1]`.
pub(crate) fn path_seg_nurbs(s: &crate::PathSeg) -> Result<CurveN<4>> {
    match *s {
        crate::PathSeg::Line { a, b } => {
            if !(a.is_finite() && b.is_finite() && a.dist(b) > 0.0) {
                return Err(KernelError::Invalid("a loft section line has no length or is not finite".into()));
            }
            Ok(CurveN { degree: 1, knots: vec![0.0, 0.0, 1.0, 1.0], ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]] })
        }
        crate::PathSeg::Arc { a, center, axis, angle } => normalized(&arc_nurbs(a, center, axis, angle)?),
        crate::PathSeg::Curve { plane, seg } => nurbs(&crate::freeform::segment(&plane, &seg)?.0),
        crate::PathSeg::Helix { .. } => Err(crate::route::unported(
            crate::scx::gaps::Gap::Helper,
            "a helix as a loft section curve: a helix has no exact NURBS form, and scx has no exact helix curve (its helix maker fits a B-spline)",
        )),
        crate::PathSeg::Bezier(b) => {
            let degree = b.degree();
            let knots = std::iter::repeat_n(0.0, degree + 1).chain(std::iter::repeat_n(1.0, degree + 1)).collect();
            let ctrl: Vec<[f64; 4]> = b.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
            if ctrl.len() != degree + 1 || ctrl.iter().any(|h| !h.iter().all(|v| v.is_finite()) || !(h[3] > 0.0)) {
                return Err(KernelError::Invalid("a loft section Bézier is not valid".into()));
            }
            Ok(CurveN { degree, knots, ctrl })
        }
    }
}

/// The arc from `a` turning `angle` (radians, right-handed about `axis`) about the axis through
/// `center`, as scx's exact circle's NURBS form.
fn arc_nurbs(a: Vec3, center: Vec3, axis: Vec3, angle: f64) -> Result<CurveN<4>> {
    use crate::loft_shape::{xp, xv};
    let bad = |m: &dyn std::fmt::Display| KernelError::Invalid(format!("a loft section arc: {m}"));
    let (axis, angle) = if angle < 0.0 { (axis * -1.0, -angle) } else { (axis, angle) };
    let k = axis.normalized().ok_or_else(|| bad(&"its axis has no direction"))?;
    let foot = center + k * (a - center).dot(k);
    let radius = (a - foot).len();
    if !(radius > 0.0 && radius.is_finite() && angle > 0.0 && angle.is_finite()) {
        return Err(bad(&"no radius or no turn"));
    }
    let frame = scx_num::frame::Frame::new(xp(foot), xv(k), xv(a - foot)).ok_or_else(|| bad(&"no frame"))?;
    let circle = scx_curve::Circle::new(frame, scx_num::units::Length::from_mm(radius), scx_num::frame::Sense::Forward).map_err(|e| bad(&e))?;
    let over = scx_num::extent1d::Extent1d::new(0.0, angle.min(std::f64::consts::TAU)).ok_or_else(|| bad(&"no turn"))?;
    let form = scx_curve::Curve::Circle(circle).nurbs_form(over).map_err(|e| bad(&e))?;
    Ok(scx_nurbs_n(&form.curve))
}

/// `c` on t in [0, 1] (its knots mapped affinely; the curve is unchanged).
fn normalized(c: &CurveN<4>) -> Result<CurveN<4>> {
    let (p, n) = (c.degree, c.ctrl.len());
    let bad = || KernelError::Invalid("a loft section curve".into());
    let (Some(&t0), Some(&t1)) = (c.knots.get(p), c.knots.get(n)) else { return Err(bad()) };
    if n <= p || c.knots.len() != n + p + 1 || !(t1 > t0) || !t0.is_finite() || !t1.is_finite() {
        return Err(bad());
    }
    let knots = c.knots.iter().map(|u| ((u - t0) / (t1 - t0)).clamp(0.0, 1.0)).collect();
    Ok(CurveN { degree: p, knots, ctrl: c.ctrl.clone() })
}

/// A section curve as scx's loft takes it (the same degree, knots and curve).
pub(crate) fn loft_curve(c: &CurveN<4>) -> Result<scx_nurbs::NurbsCurve<3>> {
    let bad = |e: &dyn std::fmt::Display| KernelError::Invalid(format!("a loft section curve: {e}"));
    let knots = scx_nurbs::KnotVector::new(c.degree, c.knots.clone()).map_err(|e| bad(&e))?;
    let rational = c.ctrl.iter().any(|h| h[3] != 1.0);
    let points = c.ctrl.iter().map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).collect();
    let weights = rational.then(|| c.ctrl.iter().map(|h| h[3]).collect());
    scx_nurbs::NurbsCurve::new(knots, points, weights).map_err(|e| bad(&e))
}

/// Whether each of `rails` meets each of the planar `sections`, in loft order, as a loft along them
/// needs: it crosses each section's plane within the loft's rail tolerance of the section's curves
/// ([`crate::loft_shape::rail_tolerance`]), each at or after the one before, run one way or the
/// other. The refusal of a rail that runs neither way is that of the way that got further.
///
/// # Errors
/// The refusal of a rail that misses a section, by the numbers of both.
pub fn loft_rails_meet(sections: &[(Plane, Vec<Seg2>)], rails: &[Vec<Vec3>]) -> Result<()> {
    let size = crate::loft_shape::sections_size(sections.iter().map(|(p, s)| (p, s.as_slice())));
    let tol = crate::scx::with_cx(|cx| crate::loft_shape::rail_tolerance(cx, size))
        .map_err(|e| crate::loft_shape::make_error("a loft's rails", e))?
        .length()
        .mm();
    for (which, rail) in rails.iter().enumerate() {
        let back: Vec<Vec3> = rail.iter().rev().copied().collect();
        let (Err((far, first)), Err((further, second))) = (passes(rail, sections, tol, which), passes(&back, sections, tol, which)) else {
            continue;
        };
        return Err(if further > far { second } else { first });
    }
    Ok(())
}

/// Whether the polyline `rail` (number `which`) passes the `sections` in their order; else how many
/// it passes and why it misses the next.
fn passes(rail: &[Vec3], sections: &[(Plane, Vec<Seg2>)], tol: f64, which: usize) -> std::result::Result<(), (usize, KernelError)> {
    let mut from = 0.0f64;
    for (k, (plane, segs)) in sections.iter().enumerate() {
        // Where the rail is on the section's plane, at or after the section before: a crossing
        // between two points, or a point within the tolerance.
        let height = |p: Vec3| (p - plane.origin).dot(plane.normal());
        let mut on: Vec<(f64, Vec3)> = Vec::new();
        for (i, w) in rail.windows(2).enumerate() {
            let [a, b] = w else { continue };
            let (h, j) = (height(*a), height(*b));
            let mut at = |u: f64| on.push((i as f64 + u, *a + (*b - *a) * u));
            if h.abs() <= tol {
                at(0.0);
            }
            if h * j < 0.0 {
                at(h / (h - j));
            }
            if j.abs() <= tol {
                at(1.0);
            }
        }
        let mut least = f64::INFINITY;
        let mut met = None;
        for (at, p) in on.into_iter().filter(|(at, _)| *at >= from) {
            let away = crate::loft_shape::off_section(plane, segs, p);
            least = least.min(away);
            if away <= tol {
                met = Some(at);
                break;
            }
        }
        let Some(at) = met else {
            let (rail, section) = (which + 1, k + 1);
            let why = if least.is_finite() {
                format!("guide rail {rail} crosses section {section}'s plane {least:.3} mm from its curves: {}", crate::loft_shape::RAIL_OUTSIDE)
            } else {
                format!("guide rail {rail} does not reach section {section}: a rail has to run from the first section to the last, through every one")
            };
            return Err((k, KernelError::Invalid(why)));
        };
        from = at;
    }
    Ok(())
}

#[cfg(test)]
mod meet_tests {
    use super::*;
    use solidcraft_values::Vec2;

    /// Three 20 x 10 rectangles at heights 0, 10 and 20. A rail up their side x = 10 meets them run
    /// either way, one 1 mm beside it misses the first, one that ends at 15 does not reach the third.
    #[test]
    fn a_rail_meets_every_section_or_says_which_it_misses() {
        let v = |x: f64, z: f64| Vec3::new(x, 0.0, z);
        let corners = [Vec2::new(-10.0, -5.0), Vec2::new(10.0, -5.0), Vec2::new(10.0, 5.0), Vec2::new(-10.0, 5.0)];
        let segs: Vec<Seg2> = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
        let sections: Vec<(Plane, Vec<Seg2>)> = [0.0, 10.0, 20.0]
            .map(|z| (Plane::new(Vec3::new(0.0, 0.0, z), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)).unwrap(), segs.clone()))
            .to_vec();
        loft_rails_meet(&sections, &[vec![v(10.0, 0.0), v(10.0, 20.0)], vec![v(10.0, 20.0), v(12.0, 15.0), v(10.0, 10.0), v(10.0, 0.0)]]).unwrap();
        let beside = loft_rails_meet(&sections, &[vec![v(11.0, 0.0), v(11.0, 20.0)]]).unwrap_err().to_string();
        assert!(beside.contains("guide rail 1") && beside.contains("1.000 mm"), "{beside}");
        let short = loft_rails_meet(&sections, &[vec![v(10.0, 0.0), v(10.0, 15.0)]]).unwrap_err().to_string();
        assert!(short.contains("does not reach section 3"), "{short}");
    }
}
