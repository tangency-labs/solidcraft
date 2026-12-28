//! How a surface runs on past an edge of a face on it: the direction it leaves the edge in, and
//! whether, followed on in itself, it meets a plane before it reaches a point on the plane.

use super::vec::VecExt;
use super::SurfaceEval;
use crate::math::det;
use crate::math::Vec3;
use std::f64::consts::TAU;

/// The places read on the way from the edge to the point.
const PATH_SAMPLES: u32 = 64;

/// The rounding of the cosine of an angle between the way and the plane's normal.
const ROUNDING: f64 = 1e-14;

/// Halvings of one step of that way to the place where it meets the plane.
const HALVINGS: u32 = 48;

/// A ruled strip's ruling off an edge ([`SurfaceEval::leaving_direction`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ruling {
    /// Its angle from the face's normal, toward the way out of the face, in radians.
    pub from_normal: f64,
    /// Whether the face's normal is the surface's own, `S_u × S_v`, or against it.
    pub forward: bool,
}

/// The shorter way round to an angle `d` ahead.
fn shorter_way(d: f64) -> f64 {
    d - TAU * (d / TAU).round()
}

impl SurfaceEval {
    /// The unit direction in which a face of the surface is left at `p`, a point of an edge of
    /// its outer loop: in the tangent plane, square to `along`, the edge's tangent the way the
    /// loop runs it, away from the face (a face lies left of its loop about the surface's own
    /// normal). With a `ruling`, that ruling's direction instead, in the plane of the face's
    /// normal and the way out. `None` where the surface has no normal or `along` no direction.
    #[must_use]
    pub fn leaving_direction(&self, p: Vec3, along: Vec3, ruling: Option<Ruling>) -> Option<Vec3> {
        let [u, v] = self.project(p, None, f64::INFINITY)?;
        let (_, su, sv) = self.derivs(u, v)?;
        let normal = su.cross(sv).normalized()?;
        let out = along.normalized()?.cross(normal).normalized()?;
        let Some(ruling) = ruling else {
            return Some(out);
        };
        let face_normal = if ruling.forward {
            normal
        } else {
            normal * -1.0
        };
        let (s, c) = det::sin_cos(ruling.from_normal);
        (face_normal * c + out * s).normalized()
    }

    /// Whether the surface, followed on in itself from `from` toward `to`, points on it, meets the
    /// plane through `to` square to `normal` before it gets to `to`, `from` lying behind that
    /// plane: then a place on the way there up to the meeting, else `None`.
    ///
    /// Only a surface round an axis (a cylinder, a cone, a sphere, a torus) turns back so by its
    /// form; `None` for any other, for a `to` off the surface by more than `within`, and where a
    /// point cannot be evaluated. The way is straight in the surface's parameters, the shorter
    /// way round. It has met the plane before `to` where it comes to `to` from past the plane and
    /// does so from more than `within` before it (told by the derivatives at `to` and half that
    /// before it: the way turns back half way from the meeting to `to`), or where a place read
    /// between lies past the plane by more than `within`: then the meeting itself is given.
    #[must_use]
    pub fn meets_plane_before(
        &self,
        from: Vec3,
        to: Vec3,
        normal: Vec3,
        within: f64,
    ) -> Option<Vec3> {
        // Each of them turns in u; a torus in v too.
        let v_turns = match self {
            SurfaceEval::Cylinder { .. }
            | SurfaceEval::Cone { .. }
            | SurfaceEval::Sphere { .. } => false,
            SurfaceEval::Torus { .. } => true,
            SurfaceEval::Eval(..) => return None,
        };
        let [u0, v0] = self.project(from, None, f64::INFINITY)?;
        let [u1, v1] = self.project(to, None, f64::INFINITY)?;
        let (at, su, sv) = self.derivs(u1, v1)?;
        if at.dist(to) > within {
            return None;
        }
        let du = shorter_way(u1 - u0);
        let dv = if v_turns {
            shorter_way(v1 - v0)
        } else {
            v1 - v0
        };
        let (mut before, mut last) = (from, 0.0);
        for k in 1..PATH_SAMPLES {
            let s = f64::from(k) / f64::from(PATH_SAMPLES);
            let p = self.point([u0 + s * du, v0 + s * dv])?;
            let past = (p - to).dot(normal);
            if past > within {
                // The meeting lies between the last place short of the plane and this one.
                let (mut short, mut beyond) = (last, s);
                for _ in 0..HALVINGS {
                    let mid = 0.5 * (short + beyond);
                    let p = self.point([u0 + mid * du, v0 + mid * dv])?;
                    if (p - to).dot(normal) <= 0.0 {
                        (short, before) = (mid, p);
                    } else {
                        beyond = mid;
                    }
                }
                return Some(before);
            }
            if past <= 0.0 {
                (before, last) = (p, s);
            }
        }
        let onward = su * du + sv * dv;
        let turned = |onward: Vec3| onward.dot(normal) < -ROUNDING * onward.len();
        let back = 0.5 * within / onward.len();
        if !turned(onward) || !back.is_finite() || back >= 1.0 {
            return None;
        }
        let (_, su, sv) = self.derivs(u1 - back * du, v1 - back * dv)?;
        turned(su * du + sv * dv).then_some(before)
    }
}

#[cfg(test)]
mod tests;
