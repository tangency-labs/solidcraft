//! Which way a face turns about an edge as it leaves it: the one answer the kernel gives for
//! faces whose inward directions tie at an edge (faces tangent along it).
//!
//! Not upstream. A face leaves an edge point `P` along its inward ray `r` (square to the
//! edge's tangent `t`, in the face's tangent plane). Faces tangent along the edge share that
//! ray, so the ray alone cannot order them; their order a short way out is decided by the
//! second-order term, how fast each face turns about `t` as it leaves along `r`
//! ([`bend`]). A point a distance `s` into the face along the ray's normal section is
//! `P + s r̂ + (s²/2) κ + O(s³)`, with `κ` the surface's second derivative along the unit
//! ray, so the direction from `P` to it turns about `t̂` by `bend · s / 2 + O(s²)`
//! ([`turned`]).
//!
//! Two callers read it: the exact radial order of import ([`super::pcurve::radial_order`]),
//! which orders faces sharing a ray by their bends, and the B-rep check's radial walk
//! (`topology::brep::validation::assert_valid::edge`), which reads every face round an edge
//! with tied sectors at a step into it (WR-540) and takes that step's direction from here.
//!
//! References: do Carmo, *Differential Geometry of Curves and Surfaces*, §3.2 (the normal
//! section and its curvature); K. Weiler, *The radial edge structure* (1988).

use crate::math::det;
use crate::math::Vec3;

/// How fast a face turns about the edge tangent, counter-clockwise, as it leaves the edge along
/// `ray`: `t̂ · (r̂ × κ)`, with `κ` the surface's second derivative along the unit ray (`du`,
/// `dv` the surface's first partial derivatives and `duu`, `duv`, `dvv` its second at the edge
/// point; `ray` in the face's tangent plane, square to `tangent`, neither of unit length). A
/// face leaving at angle θ is at θ + bend·s/2 a distance s out, so faces sharing a ray are
/// ordered by it. Only the normal part of `κ` counts (the tangent plane's part is along `r̂`),
/// so it does not depend on the surface's parameterisation or the sense of its normal.
///
/// `None` where the first derivatives span no plane or the result is not finite.
#[must_use]
pub fn bend(
    du: Vec3,
    dv: Vec3,
    duu: Vec3,
    duv: Vec3,
    dvv: Vec3,
    ray: Vec3,
    tangent: Vec3,
) -> Option<f64> {
    let (g11, g12, g22) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = g11 * g22 - g12 * g12;
    let (p, q) = (du.dot(ray), dv.dot(ray));
    let (a, b) = ((g22 * p - g12 * q) / det, (g11 * q - g12 * p) / det);
    let curl = duu * (a * a) + duv * (2.0 * a * b) + dvv * (b * b);
    let len2 = ray.dot(ray);
    let scale = len2 * len2.sqrt() * tangent.dot(tangent).sqrt();
    let bend = tangent.dot(ray.cross(curl)) / scale;
    (det != 0.0 && bend.is_finite()).then_some(bend)
}

/// The direction from the edge point to a face's point a distance `step` into it, square to
/// the edge, to second order: the unit `ray` turned about the unit `tangent` by
/// `bend · step / 2` ([`bend`]). `None` where `ray` or `tangent` has no direction or the result
/// is not finite.
#[must_use]
pub fn turned(ray: Vec3, tangent: Vec3, bend: f64, step: f64) -> Option<Vec3> {
    let unit = |v: Vec3| {
        let l = v.dot(v).sqrt();
        (l > 0.0 && l.is_finite()).then(|| v / l)
    };
    let (r, t) = (unit(ray)?, unit(tangent)?);
    let angle = bend * step / 2.0;
    let out = r * det::cos(angle) + t.cross(r) * det::sin(angle);
    (out.x.is_finite() && out.y.is_finite() && out.z.is_finite()).then_some(out)
}
