//! How a surface runs on past an edge of a face on it: the direction it leaves the edge in, and
//! whether, followed on in itself, it meets a plane before it reaches a point on the plane.

use super::surface::Axes;
use super::vec::VecExt;
use super::SurfaceEval;
use crate::math::det;
use crate::math::Vec3;
use std::f64::consts::TAU;

/// The narrowest stretch of the way from the edge to the point, 1 long, that is parted further to
/// tell whether it meets the plane: 2⁻²⁴, over which the way bends by no more than its rounding.
const NARROWEST: f64 = 1.0 / 16_777_216.0;

/// The rounding of the cosine of an angle between the way and the plane's normal.
const ROUNDING: f64 = 1e-14;

/// Halvings of a stretch of that way to the place where it meets the plane.
const HALVINGS: u32 = 48;

/// How little the surface must move, in mm, at the speed of a derivative kept up over the whole
/// range of its parameter, for that derivative to have no direction (a pole's).
const STILL: f64 = 1e-9;

/// A ruled strip's ruling off an edge ([`SurfaceEval::leaving_direction`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ruling {
    /// Its angle from the face's normal, toward the way out of the face, in radians.
    pub from_normal: f64,
    /// Whether the face's normal is the surface's own, `S_u × S_v`, or against it.
    pub forward: bool,
}

/// The unit vector along `d` however short `d` is; `None` where it has no direction.
fn unit(d: Vec3) -> Option<Vec3> {
    (d * (1.0 / d.len())).normalized()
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
        // A derivative's length is the scale of its parameter, so it is measured over that
        // parameter's range (any length will do where the parameter has none, as a plane's), and
        // the two, made unit, by the angle between them.
        let range = self.domain().range;
        let runs = |d: Vec3, range: Option<(f64, f64)>| {
            let range = range.map_or(f64::INFINITY, |(a, b)| b - a);
            (d.len() * range > STILL).then(|| unit(d)).flatten()
        };
        let normal = runs(su, range[0])?
            .cross(runs(sv, range[1])?)
            .normalized()?;
        let out = unit(along)?.cross(normal).normalized()?;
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
    /// way round. It has met the plane before `to` in two cases, and in no other:
    ///
    /// - It goes past the plane by more than `within` anywhere on the way: then the meeting itself
    ///   is given. That is decided for the whole way, not at places read on it: a stretch is only
    ///   passed over once a bound on how far the way bends ([`Self::way_bends`]) holds all of it
    ///   short of `within`.
    /// - It stays nearer the plane than that, but comes to `to` from past it and from more than
    ///   `within` before `to`, however flat it comes in: told by the derivatives at `to` and half
    ///   of `within` before it, as the way turns back half way from the meeting to `to`. Then the
    ///   last place read short of the plane is given, on the way there up to the meeting. A meeting
    ///   nearer `to` than that is `to` itself.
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
        // The way at `s` from 0 to 1: its place, how far past the plane, and how fast that grows.
        let way = |s: f64| -> Option<(Vec3, f64, f64)> {
            let (p, su, sv) = self.derivs(u0 + s * du, v0 + s * dv)?;
            Some((p, (p - to).dot(normal), (su * du + sv * dv).dot(normal)))
        };
        let bends = self
            .way_bends([v0, v1], [du, dv], normal)
            .filter(|b| b.is_finite())?;
        let (_, first, _) = way(0.0)?;
        let (_, end, _) = way(1.0)?;
        // The last place read short of the plane, the way up to it nowhere past the plane by more
        // than `within`.
        let mut last = 0.0;
        // The stretches still to look at, the next one last, each with the heights at its ends.
        let mut left = vec![(0.0, first, 1.0, end)];
        while let Some((a, past_a, b, past_b)) = left.pop() {
            if past_a <= 0.0 {
                last = a;
            }
            let width = b - a;
            let narrow = width <= NARROWEST;
            // Nowhere on it is the way higher than its higher end by more than this.
            let bulge = bends * width * width / 8.0;
            if past_a.max(past_b) + bulge <= within || (narrow && past_b <= within) {
                continue;
            }
            let middle = a + 0.5 * width;
            let (_, past, rate) = way(middle)?;
            // It ends past the plane and rises all along, so it holds the first such place.
            if past_b > within && (narrow || rate > 0.5 * bends * width) {
                let (mut short, mut beyond) = (last, b);
                for _ in 0..HALVINGS {
                    let mid = 0.5 * (short + beyond);
                    if way(mid)?.1 <= 0.0 {
                        short = mid;
                    } else {
                        beyond = mid;
                    }
                }
                return Some(way(short)?.0);
            }
            left.push((middle, past, b, past_b));
            left.push((a, past_a, middle, past));
        }
        let onward = su * du + sv * dv;
        let turned = |onward: Vec3| onward.dot(normal) < -ROUNDING * onward.len();
        let back = 0.5 * within / onward.len();
        if !turned(onward) || !back.is_finite() || back >= 1.0 {
            return None;
        }
        let (_, su, sv) = self.derivs(u1 - back * du, v1 - back * dv)?;
        if !turned(su * du + sv * dv) {
            return None;
        }
        way(last).map(|w| w.0)
    }

    /// How fast the slope of the height along `normal` can change on the way that starts at the
    /// parameter `v[0]`, ends at `v[1]` and is `d` long in the parameters, run from 0 to 1: a
    /// bound on the second derivative of that height, by the surface's form. Along the axis and
    /// square to it apart, so a way that keeps its height is not held to bend. `None` for a
    /// surface that has no such form.
    fn way_bends(&self, v: [f64; 2], d: [f64; 2], normal: Vec3) -> Option<f64> {
        let [du, dv] = d.map(f64::abs);
        // The most a unit vector square to the axis, and one along it, has of the normal.
        let parts = |a: &Axes| {
            (
                det::hypot(a.x.dot(normal), a.y.dot(normal)),
                a.z.dot(normal).abs(),
            )
        };
        // A circle's point turned by u about the axis while it turns by v on the circle.
        let ball = |radius: f64, (across, along): (f64, f64)| {
            radius.abs() * (across * (du + dv) * (du + dv) + along * dv * dv)
        };
        Some(match self {
            SurfaceEval::Cylinder { axes, radius } => parts(axes).0 * radius.abs() * du * du,
            SurfaceEval::Cone {
                axes,
                radius_at_origin,
                slope,
            } => {
                // The radius is greatest at an end of the way.
                let [r0, r1] = v.map(|v| (radius_at_origin + v * slope).abs());
                parts(axes).0 * (r0.max(r1) * du * du + 2.0 * slope.abs() * du * dv)
            }
            SurfaceEval::Sphere { axes, radius } => ball(*radius, parts(axes)),
            SurfaceEval::Torus {
                axes, major, minor, ..
            } => parts(axes).0 * major.abs() * du * du + ball(*minor, parts(axes)),
            SurfaceEval::Eval(..) => return None,
        })
    }
}

#[cfg(test)]
mod tests;
