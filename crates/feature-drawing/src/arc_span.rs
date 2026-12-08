//! Whether a body's arcs of one circle reach both ends of the circle along a way: the test an
//! overall size dimension makes before it takes a circle's diameter as a body's width or height.

use solidcraft_math::det::DetMath;
use std::f64::consts::TAU;

use cad_values::Vec3;
use solidcraft_math::prelude::*;

/// An arc of a circle: about `center` at `radius`, from `start` counter-clockwise about `axis`
/// through `angle` radians (`2π` for a whole circle).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CircleArc {
    /// Its circle's centre.
    pub center: Vec3,
    /// Its circle's axis, the way it turns counter-clockwise about.
    pub axis: Vec3,
    /// Its circle's radius.
    pub radius: f64,
    /// Its start point.
    pub start: Vec3,
    /// The angle it spans, `2π` for a whole circle.
    pub angle: f64,
}

/// Whether the arcs in `arcs` that lie on the circle of `arcs[of]` (centre and radius within
/// `tol`) together reach both points of that circle farthest along `way` and against it: an
/// edge's circle bounds a body that way from end to end only where its arcs reach both. `way`'s
/// part square to the circle's axis is taken, so a `way` along the axis, or one with no length,
/// reaches nothing. An arc of a whole turn (within `1e-9`) spans every point, and its start is
/// on it. `false` for `of` out of range or a coordinate, radius, angle or `tol` not finite.
#[must_use]
pub fn arcs_span_across(arcs: &[CircleArc], of: usize, way: Vec3, tol: f64) -> bool {
    let Some(c) = arcs.get(of) else { return false };
    if !(sound(c) && finite3(way) && tol.is_finite() && tol >= 0.0) {
        return false;
    }
    let Some(axis) = c.axis.unitized() else { return false };
    let Some(w) = (way - axis * way.dot(axis)).unitized() else { return false };
    let same = |a: &CircleArc| sound(a) && a.center.distance(c.center) <= tol && (a.radius - c.radius).abs() <= tol;
    [w, -w].iter().all(|&w| {
        let extreme = c.center + w * c.radius;
        arcs.iter().any(|a| same(a) && arc_spans(a, extreme))
    })
}

/// Whether every number of `a` is finite.
fn sound(a: &CircleArc) -> bool {
    finite3(a.center) && finite3(a.axis) && finite3(a.start) && a.radius.is_finite() && a.angle.is_finite()
}

/// Whether every coordinate of `v` is finite.
fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// Whether `point`, on `a`'s circle, lies on the arc `a` spans. A point at the start, which reads
/// as just short of a whole turn, is on it.
fn arc_spans(a: &CircleArc, point: Vec3) -> bool {
    if a.angle >= TAU - 1e-9 {
        return true;
    }
    let (from, to) = (a.start - a.center, point - a.center);
    if to.distance(from) <= 1e-9 * a.radius.max(1.0) {
        return true;
    }
    let Some(axis) = a.axis.unitized() else { return false };
    let turned = axis.dot(from.cross(to)).det_atan2(from.dot(to)).rem_euclid(TAU);
    turned <= a.angle + 1e-9
}

#[cfg(test)]
#[path = "arc_span_tests.rs"]
mod tests;
