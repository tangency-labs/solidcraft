//! A corner of a surface where its two first derivatives are parallel (not upstream).
//!
//! A ruled patch between two curves has such a corner where the ruling is tangent to one of
//! them, as at the ends of an oloid's patches (SolidCraft #37321). With `S_u = a t` and
//! `S_v = b t` the parameters `d = (b, -a)` move the point along `t` by nothing to first order:
//! along them `S = S(corner) + δ² w / 2`, `w` the second derivative along `d`. A curve on the
//! surface that leaves the corner across `t` therefore leaves it along `d` in the parameters, at
//! a speed without bound: a length `s` of it takes `δ = sqrt(2 s / |w|)`. Its plane there is the
//! one of `t` and `w`, the limit of the tangent planes along that curve. The tangent planes met
//! from elsewhere can have another limit, so the normal a step to a side gives does not serve.
//!
//! [`folded_corner`] finds `d` and the normal, and [`FoldedCorner::uv_deriv`] the parameters'
//! derivative of a curve through the corner that is right over a first step of a trace.

use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::Vec3;
use crate::math::{EFF_ZERO, EFF_ZERO_SQRT};

/// How far from parallel, as the sine of their angle, the two first derivatives may be: the
/// rounding of a patch's own coordinates turns them by about 1e-15.
const PARALLEL: f64 = 1.0e-10;
/// The least part of a curve's direction across `t`: a curve along `t` crosses the corner as
/// one along a regular boundary does.
const ACROSS: f64 = 1.0e-3;

/// A corner of a surface's domain where its first derivatives are parallel.
#[derive(Debug, Clone, Copy)]
pub(super) struct FoldedCorner {
    /// The unit normal of the surface's tangent planes met along [`Self::along`].
    pub normal: Vec3,
    /// The unit direction into the domain along which the point does not move to first order.
    along: Vec2,
    /// The second derivative along [`Self::along`], less its part along the first derivatives.
    bend: Vec3,
}

/// The folded corner of a surface at `uv`, its derivatives there `m` (`m[i][j]` the `i`th in
/// `u` and the `j`th in `v`), in the domain `domain`. `None` where the first derivatives are
/// not parallel or one of them vanishes (a pole), where the direction that holds the point
/// leaves the domain both ways or neither, and where the surface is flat along it.
pub(super) fn folded_corner(
    m: &[[Vec3; 3]; 3],
    uv: Point2,
    domain: &Extent2d,
) -> Option<FoldedCorner> {
    let [[_, sv, svv], [su, suv, _], [suu, _, _]] = *m;
    let a = su.length();
    if !(a > EFF_ZERO_SQRT && sv.length() > EFF_ZERO_SQRT) {
        return None;
    }
    let t = su / a;
    let parallel = t.cross(sv).length() <= PARALLEL * sv.length();
    if !parallel {
        return None;
    }
    let b = sv.dot(t);
    let along = Vec2::new(b, -a);
    let along = along / along.length();
    // the way into the domain
    let size = domain.size();
    let enters = |d: Vec2| {
        let inside = |x: f64, dx: f64, lo: f64, hi: f64, size: f64| {
            let near = EFF_ZERO_SQRT * size;
            !((x - lo <= near && dx < 0.0) || (hi - x <= near && dx > 0.0))
        };
        inside(uv.x, d.x, domain.min().x, domain.max().x, size.x)
            && inside(uv.y, d.y, domain.min().y, domain.max().y, size.y)
    };
    let along = match (enters(along), enters(-along)) {
        (true, false) => along,
        (false, true) => -along,
        _ => return None,
    };
    let w = suu * (along.x * along.x) + suv * (2.0 * along.x * along.y) + svv * (along.y * along.y);
    let bend = w - t * w.dot(t);
    // the first derivative of S_u x S_v along `along`
    let normal =
        (suu.cross(sv) + su.cross(suv)) * along.x + (suv.cross(sv) + su.cross(svv)) * along.y;
    let length = normal.length();
    if !(bend.length() > EFF_ZERO_SQRT && length > EFF_ZERO) {
        return None;
    }
    Some(FoldedCorner {
        normal: normal / length,
        along,
        bend,
    })
}

impl FoldedCorner {
    /// The derivative of the parameters, by length, of a curve through the corner with the unit
    /// tangent `tangent`: the one that takes it from the corner to where it is `step` away (or
    /// to the corner from there, for a curve that runs into it). `None` for a curve that leaves
    /// along the first derivatives.
    pub fn uv_deriv(&self, tangent: Vec3, step: f64) -> Option<Vec2> {
        let bend = self.bend.length();
        let across = tangent.dot(self.bend) / bend;
        if !(across.abs() > ACROSS && step > 0.0) {
            return None;
        }
        let moved = (2.0 * step * across.abs() / bend).sqrt();
        Some(self.along * (moved.copysign(across) / step))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// `S(u, v) = (u - v, u^2, 0)` at its corner (0, 0), where `S_u = -S_v`: with `u = v` a
    /// curve leaves along y, and is `s` away at `u = v = sqrt(s)`.
    fn corner(u: f64, v: f64) -> Option<FoldedCorner> {
        let mut m = [[Vec3::ZERO; 3]; 3];
        m[1][0] = Vec3::new(1.0, 2.0 * u, 0.0);
        m[0][1] = Vec3::new(-1.0, 0.0, 0.0);
        m[2][0] = Vec3::new(0.0, 2.0, 0.0);
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        folded_corner(&m, Point2::new(u, v), &domain)
    }

    #[test]
    fn a_curve_across_a_folded_corner_reaches_its_first_step() {
        let c = corner(0.0, 0.0).unwrap();
        assert!((c.normal - Vec3::Z).length() < 1e-15);
        let s = 1e-4;
        let into = c.uv_deriv(Vec3::Y, s).unwrap() * s;
        assert!((into - Vec2::new(0.01, 0.01)).length() < 1e-15, "{into:?}");
        // a curve that runs into the corner comes from inside
        let out = c.uv_deriv(-Vec3::Y, s).unwrap() * s;
        assert!((out + Vec2::new(0.01, 0.01)).length() < 1e-15, "{out:?}");
        // along the first derivatives: a regular crossing
        assert!(c.uv_deriv(Vec3::X, s).is_none());
    }

    #[test]
    fn only_a_corner_with_parallel_derivatives_is_folded() {
        assert!(corner(1e-3, 1e-3).is_none());
        // the corner the held direction leaves the domain at both ways
        assert!(corner(0.0, 1.0).is_none());
    }
}
