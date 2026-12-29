//! The two points of a surface beside a curve lying on it: which side of the curve a face is on is
//! read at them.

use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;

use crate::eval_curve::ExactCurve;
use crate::eval_surface::ExactSurface;

/// The points of `surface` a `step` to each side of `curve` at `t`, square to it: the step is
/// taken in the tangent plane and brought back onto the surface. `None` where the curve or the
/// surface has no direction there.
#[must_use]
pub fn points_beside(
    surface: &ExactSurface,
    curve: &ExactCurve,
    t: f64,
    step: f64,
) -> Option<[Vec3; 2]> {
    let (p, tangent) = curve.derivs(t)?;
    let uv = surface.project(p, None, f64::INFINITY)?;
    let (_, su, sv) = surface.derivs(uv[0], uv[1])?;
    let across = su.cross(sv).cross(tangent).normalized()? * step;
    let back = |q: Vec3| surface.point(surface.project(q, Some(uv), f64::INFINITY)?);
    Some([back(p + across)?, back(p - across)?])
}
