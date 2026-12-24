//! A face's own chart at a point: the normal its
//! loops run round, from its partial derivatives, and a tangent vector's preimage in its
//! parameters. What Replace measures a vertex's turn about and maps a bisector into the face's
//! (u, v) by.
//!
//! Upstream: none (not in SMLib).
//!
//! # The natural normal
//!
//! [`natural_normal`]: `n = (S_u × S_v) / |S_u × S_v|`, the normal a record's loops are stored
//! about (outer loops anticlockwise, holes clockwise, seen from it): the face lies on the left of
//! each of its loops about `n`. `None` where a partial is zero or not finite, or where the two lie
//! within the face check's angle (`ANG_TOL_DEG`) of parallel, `|S_u × S_v| < |S_u| |S_v| sin 0.5°`:
//! a pole of the parameters (a sphere's pole, a cone's apex, a NURBS side drawn to a point), or a
//! place the face check would call flat. There the parameters do not chart the tangent plane, and
//! Replace refuses the face.
//!
//! # The preimage
//!
//! [`tangent_preimage`]: `J⁺ b = (JᵀJ)⁻¹ Jᵀ b` with `J = [S_u S_v]`: the step in (u, v) whose image
//! is `b`'s part in the tangent plane, so `J J⁺ b = b` for `b` in that plane (both of a
//! vertex's edge tangents lie in it, and so does their bisector). Solved by Cramer's rule on the
//! Gram matrix `G = JᵀJ`, whose determinant is `|S_u × S_v|²` (Lagrange's identity): positive
//! wherever [`natural_normal`] answers. On a plane `S = o + A (u, v)`, `J = A` everywhere, so the
//! preimage is `A⁻¹ b` to rounding: what makes Replace's planar fit exact.
//!
//! Deviations: no upstream counterpart.

use crate::geom::tol::ANG_TOL_RAD;
use crate::math::{det, Vec3};

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The unit normal `S_u × S_v` a face's loops run round (module notes); `None` where the face's
/// parameters do not chart its tangent plane: a partial zero or not finite, or the two within the
/// face check's angle of parallel (a pole).
#[must_use]
pub fn natural_normal(su: Vec3, sv: Vec3) -> Option<Vec3> {
    if !finite(su) || !finite(sv) {
        return None;
    }
    let (lu, _) = su.length_and_unit()?;
    let (lv, _) = sv.length_and_unit()?;
    let (ln, n) = su.cross(sv).length_and_unit()?;
    let least = lu * lv * det::sin(ANG_TOL_RAD);
    (finite(n) && ln.is_finite() && ln >= least && ln > 0.0).then_some(n)
}

/// The step `[du, dv]` in a face's parameters whose image under `J = [su sv]` is `b`'s part in the
/// tangent plane (module notes): `J⁺ b`. `None` where [`natural_normal`] has none, or for a `b` or
/// a result that is not finite.
#[must_use]
pub fn tangent_preimage(su: Vec3, sv: Vec3, b: Vec3) -> Option<[f64; 2]> {
    natural_normal(su, sv)?;
    if !finite(b) {
        return None;
    }
    let (guu, guv, gvv) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (bu, bv) = (su.dot(b), sv.dot(b));
    let d = guu * gvv - guv * guv;
    if d.is_nan() || d <= 0.0 {
        return None;
    }
    let x = [(gvv * bu - guv * bv) / d, (guu * bv - guv * bu) / d];
    (x[0].is_finite() && x[1].is_finite()).then_some(x)
}
