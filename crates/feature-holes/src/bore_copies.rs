//! Whether round bores of one feature are one hole or several: the copies a
//! pattern or a mirror makes of a hole. A bore is the line along its axis, its radius and, when it
//! is blind, the two ends of its stretch of the axis (the floor and where it starts). Two bores
//! are the same hole when they share an axis and a stretch of it, run into each other when their
//! axes are parallel and nearer than their radii together over a shared stretch, and are two holes
//! otherwise. Directions are compared as unit vectors; lengths in the model's units.

use solidcraft_math::det::DetMath;
use std::f64::consts::PI;

use cad_values::Vec3;
use solidcraft_math::prelude::*;

/// How far apart, relative to `1 + radius`, two axes may be and still be one.
const COAXIAL: f64 = 1.0e-4;
/// How far, relative to `1 + radius`, stretches of an axis must overlap to share one.
const OVERLAP: f64 = 1.0e-6;
/// How far past touching, relative to the radii together, bores still run into each other:
/// bores nearer than this to tangent are no more separate than overlapping ones.
const TANGENT: f64 = 1.0e-6;

/// A round bore: a point on its axis, the axis (unit), its radius and, for a blind one, the floor
/// and the start, two points on the axis. A through bore has no ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bore {
    /// A point on the axis.
    pub origin: Vec3,
    /// The axis direction (unit).
    pub axis: Vec3,
    /// The radius.
    pub radius: f64,
    /// The floor and the start of a blind bore, on the axis.
    pub ends: Option<[Vec3; 2]>,
}

/// How two bores stand to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// Two holes with nothing in common: apart, not parallel, or sharing no stretch of an axis.
    Apart,
    /// One hole: one axis and (for blind bores) a shared stretch of it.
    Same,
    /// Parallel bores on two axes, nearer than their radii together, over a shared stretch: one
    /// cut, not two holes.
    RunTogether,
}

/// How far from parallel, in degrees, two axes may be and still be one line: about the
/// `1 - |cos|` of `1e-7` the bores' axes are compared to ([`parallel_sense`]).
pub const PARALLEL_DEG: f64 = 0.0256;
/// A squared length at or below this is no length: such a vector has no direction.
const ZERO_SQ: f64 = 1.0e-24;

/// The arc sine, held to a quarter turn for a value past one either way.
fn arc_sine(x: f64) -> f64 {
    if x >= 1.0 {
        return PI / 2.0;
    }
    if x <= -1.0 {
        return -PI / 2.0;
    }
    x.det_asin()
}

/// The arc cosine, held to zero and a half turn for a value past one either way.
fn arc_cosine(x: f64) -> f64 {
    if x >= 1.0 {
        return 0.0;
    }
    if x <= -1.0 {
        return PI;
    }
    x.det_acos()
}

/// The angle between `a` and `b` (neither zero), in radians: the arc cosine of the unit vectors'
/// dot product where its square is below 0.81, else the arc sine of their cross product's
/// length, which is the more accurate near zero and a half turn.
fn angle_between(a: Vec3, b: Vec3) -> f64 {
    let (a2, b2) = (a.len2(), b.len2());
    let dot_prep = a.dot(b);
    let dot_sign = if dot_prep < 0.0 { -1.0 } else { 1.0 };
    let dot_squared = (dot_prep * dot_prep) / a2 / b2;
    let dot = dot_sign * dot_squared.sqrt();
    if dot_squared < 0.81 {
        arc_cosine(dot)
    } else {
        let mag = (a.cross(b).len2() / a2 / b2).sqrt();
        if dot < 0.0 { PI - arc_sine(mag) } else { arc_sine(mag) }
    }
}

/// Whether `a` and `b` are parallel, either way round, to `tol_deg` degrees, and whether they
/// point against each other (more than a right angle apart). A vector of no length is parallel
/// to nothing and points no way: `(false, None)`.
fn parallel_sense(a: Vec3, b: Vec3, tol_deg: f64) -> (bool, Option<bool>) {
    if !(a.len2() > ZERO_SQ && b.len2() > ZERO_SQ) {
        return (false, None);
    }
    let mut angle = angle_between(a, b);
    let anti = angle > PI / 2.0;
    if anti {
        angle = PI - angle;
    }
    (angle < tol_deg * (PI / 180.0), Some(anti))
}

/// `Some(1.0)` where the directions `a` and `b` are parallel to [`PARALLEL_DEG`] and point the
/// same way, `Some(-1.0)` where they point against each other, `None` where they are not parallel
/// or either is zero.
#[must_use]
pub fn along(a: Vec3, b: Vec3) -> Option<f64> {
    match parallel_sense(a, b, PARALLEL_DEG) {
        (true, Some(anti)) => Some(if anti { -1.0 } else { 1.0 }),
        _ => None,
    }
}

/// How far `p` is from the line through `origin` along `axis`: from its nearest point of the
/// line (`origin` itself for an axis of no length).
#[must_use]
pub fn across(origin: Vec3, axis: Vec3, p: Vec3) -> f64 {
    let axis2 = axis.len2();
    let t = if axis2 < ZERO_SQ { 0.0 } else { (p - origin).dot(axis) / axis2 };
    (origin + axis * t).distance(p)
}

/// The range `[low, high]` of `bore`'s stretch along its own axis from its origin, `None` for a
/// through bore (the whole axis).
fn stretch(bore: &Bore, along: &Bore) -> Option<[f64; 2]> {
    let [floor, start] = bore.ends?;
    let (p, q) = ((floor - along.origin).dot(along.axis), (start - along.origin).dot(along.axis));
    Some([p.min(q), p.max(q)])
}

/// Whether the stretches of `a` and `b` along `a`'s axis share more than a point (a through bore
/// has them all).
fn share_a_stretch(a: &Bore, b: &Bore) -> bool {
    match (stretch(a, a), stretch(b, a)) {
        (Some([a0, a1]), Some([b0, b1])) => a1.min(b1) - a0.max(b0) > OVERLAP * (1.0 + a.radius),
        _ => true,
    }
}

/// How the bores `a` and `b` stand to each other.
#[must_use]
pub fn relate(a: &Bore, b: &Bore) -> Relation {
    if !parallel_sense(a.axis, b.axis, PARALLEL_DEG).0 {
        return Relation::Apart;
    }
    let apart = across(a.origin, a.axis, b.origin);
    if apart <= COAXIAL * (1.0 + a.radius) {
        // One axis. A through bore and a blind one are two holes (the blind one is drilled in the
        // other's bore), as are blind ones with no stretch in common (from opposite faces).
        return match (a.ends, b.ends) {
            (None, None) => Relation::Same,
            (Some(_), Some(_)) if share_a_stretch(a, b) => Relation::Same,
            _ => Relation::Apart,
        };
    }
    if apart < (a.radius + b.radius) * (1.0 + TANGENT) && share_a_stretch(a, b) {
        return Relation::RunTogether;
    }
    Relation::Apart
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 1.0 };

    fn bore(x: f64, radius: f64, ends: Option<[f64; 2]>) -> Bore {
        let at = |z: f64| Vec3 { x, y: 0.0, z };
        Bore { origin: at(0.0), axis: Z, radius, ends: ends.map(|[f, s]| [at(f), at(s)]) }
    }

    /// Through bores on one axis are one hole; on parallel axes nearer than the radii together they
    /// run into each other; just past touching they are two.
    #[test]
    fn through_bores_are_one_hole_run_together_or_two() {
        assert_eq!(relate(&bore(0.0, 3.0, None), &bore(0.0, 3.0, None)), Relation::Same);
        assert_eq!(relate(&bore(0.0, 3.0, None), &bore(5.0, 3.0, None)), Relation::RunTogether);
        // Touching, and within a millionth of it either way: run together. Past it: apart.
        for x in [5.99999, 6.0, 6.0000001] {
            assert_eq!(relate(&bore(0.0, 3.0, None), &bore(x, 3.0, None)), Relation::RunTogether, "{x}");
        }
        assert_eq!(relate(&bore(0.0, 3.0, None), &bore(6.00002, 3.0, None)), Relation::Apart);
    }

    /// Blind bores on parallel axes 3 apart (radii 3): over a shared stretch they run together, with
    /// 6 of material between them along the axis they are two holes, and on one axis the same.
    #[test]
    fn blind_bores_count_only_where_they_share_a_stretch_of_the_axis() {
        let top = bore(0.0, 3.0, Some([3.0, 8.0]));
        assert_eq!(relate(&top, &bore(3.0, 3.0, Some([-8.0, -3.0]))), Relation::Apart);
        assert_eq!(relate(&top, &bore(3.0, 3.0, Some([5.0, 10.0]))), Relation::RunTogether);
        assert_eq!(relate(&top, &bore(0.0, 3.0, Some([-8.0, -3.0]))), Relation::Apart);
        assert_eq!(relate(&top, &bore(0.0, 3.0, Some([5.0, 10.0]))), Relation::Same);
        // Meeting at a single level is no shared stretch.
        assert_eq!(relate(&top, &bore(0.0, 3.0, Some([-5.0, 3.0]))), Relation::Apart);
        // A through bore and a blind one on one axis are two holes; on parallel axes, one cut.
        assert_eq!(relate(&top, &bore(0.0, 3.0, None)), Relation::Apart);
        assert_eq!(relate(&top, &bore(4.0, 3.0, None)), Relation::RunTogether);
    }

    /// Axes at an angle are no pair of parallel bores, whatever the distance between them.
    #[test]
    fn bores_at_an_angle_are_apart() {
        let slanted =
            Bore { origin: Vec3 { x: 1.0, y: 0.0, z: 0.0 }, axis: Vec3 { x: 0.3, y: 0.0, z: -1.0 }.unitized().unwrap(), radius: 3.0, ends: None };
        assert_eq!(relate(&bore(0.0, 3.0, None), &slanted), Relation::Apart);
        assert!(parallel_sense(Z, -Z, PARALLEL_DEG).0);
        assert!(!parallel_sense(Z, slanted.axis, PARALLEL_DEG).0);
        assert_eq!(across(slanted.origin, Z, Z * 5.0), 1.0);
    }
}
