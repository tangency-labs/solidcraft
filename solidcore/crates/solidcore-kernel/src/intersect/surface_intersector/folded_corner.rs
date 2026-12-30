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
//! derivative of a curve through the corner that is right over a first step of a trace. It is
//! right over that one length: a span of another needs its own ([`span_uv_deriv`]), as does a span
//! of a curve dropped onto the surface (`surface_drop_lib::folded_ends`, SolidCraft #38128).
//!
//! The parameters of such a curve are `d δ + c δ²` and more, `δ²` in proportion to the length: a
//! part that goes as the root of the length and one that goes as the length. A curve that turns
//! back to the side it left, as where a plane cuts a lens off beside the corner, has a large `c`.
//! Over a whole span each part moves by its own share of the span's step, so the finite derivative
//! with both is the step itself over the length ([`FoldedCorner::span_deriv`]); `d` alone leaves
//! `c` out.

use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::Vec3;
use crate::math::{EFF_ZERO, EFF_ZERO_SQRT};

use super::p1::{SrfIndex, TsectPnt};

/// How far from parallel, as the sine of their angle, the two first derivatives may be: the
/// rounding of a patch's own coordinates turns them by about 1e-15.
const PARALLEL: f64 = 1.0e-10;
/// The least part of a curve's direction across `t`: a curve along `t` crosses the corner as
/// one along a regular boundary does.
const ACROSS: f64 = 1.0e-3;

/// A corner of a surface's domain where its first derivatives are parallel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FoldedCorner {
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
pub(crate) fn folded_corner(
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

/// The finite UV tangent at `p` of the span between it and `other`, `step` long, using that span
/// at a folded corner ([`FoldedCorner::span_deriv`]). The predictor stored in the point is used
/// unchanged everywhere else. For the kernel readings that ask for it
/// ([`crate::kernel::FoldedCorners::by_span`]).
pub(super) fn span_uv_deriv(
    p: &TsectPnt,
    other: &TsectPnt,
    s: SrfIndex,
    domain: &Extent2d,
    step: f64,
) -> Vec2 {
    let chord = other.uv_pos(s) - p.uv_pos(s);
    folded_corner(p.srf_eval_matrix(s), p.uv_pos(s), domain)
        .and_then(|corner| corner.span_deriv(p.crv_deriv(), step, chord))
        .unwrap_or_else(|| p.uv_deriv(s))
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

    /// [`Self::uv_deriv`] for a span whose other end is `chord` from the corner in the parameters:
    /// that step over the length, the way the curve runs. A Hermite span with it stays, near the
    /// corner, between the corner and its other end, so in the domain. Where the step is across
    /// the curve's way in the parameters, or none, it is [`Self::uv_deriv`].
    pub fn span_deriv(&self, tangent: Vec3, step: f64, chord: Vec2) -> Option<Vec2> {
        let d = self.uv_deriv(tangent, step)?;
        let way = d.dot(chord);
        if way.abs() > 0.0 {
            Some(chord * (way.signum() / step))
        } else {
            Some(d)
        }
    }
}

#[cfg(test)]
#[allow(clippy::panic, clippy::unwrap_used)]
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

    /// For S = (u - v, u², 0), an intersection along y has u = v = sqrt(s).
    /// Its finite endpoint displacement must use the span's s, not the predictor's 1e-4.
    /// At s = 0.01 the old displacement was 1, ten times the correct 0.1: the first
    /// Bezier handle was beyond the other endpoint. Reversing the trace reverses the handle.
    #[test]
    fn folded_span_handles_use_their_own_length_in_both_directions() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        for sign in [-1.0, 1.0] {
            let mut p = TsectPnt::new();
            *p.uv_pos_mut(SrfIndex::First) = Point2::new(0.0, 0.0);
            let m = p.srf_eval_matrix_mut(SrfIndex::First);
            m[1][0] = Vec3::X;
            m[0][1] = -Vec3::X;
            m[2][0] = Vec3::new(0.0, 2.0, 0.0);
            m[1][1] = Vec3::ZERO;
            m[0][2] = Vec3::ZERO;
            *p.crv_deriv_mut() = Vec3::Y * sign;
            *p.uv_deriv_mut(SrfIndex::First) = corner(0.0, 0.0)
                .unwrap_or_else(|| panic!("direction {sign}: no folded corner"))
                .uv_deriv(p.crv_deriv(), 1e-4)
                .unwrap_or_else(|| panic!("direction {sign}: no corner predictor"));
            for step in [1e-6_f64, 1e-4, 0.01] {
                // (the span's other end is where the curve is after `step`, whichever way it runs)
                let mut other = TsectPnt::new();
                *other.uv_pos_mut(SrfIndex::First) = Point2::new(step.sqrt(), step.sqrt());
                let got = span_uv_deriv(&p, &other, SrfIndex::First, &domain, step) * step;
                let want = Vec2::new(step.sqrt(), step.sqrt()) * sign;
                assert!(
                    got.distance(want) < 1e-15,
                    "direction {sign}, step {step}: {got:?}"
                );
            }
            // A neighbouring regular point must retain its actual derivative, bit for bit.
            p.srf_eval_matrix_mut(SrfIndex::First)[1][0] = Vec3::new(1.0, 0.2, 0.0);
            let mut other = TsectPnt::new();
            *other.uv_pos_mut(SrfIndex::First) = Point2::new(0.1, 0.1);
            assert_eq!(
                span_uv_deriv(&p, &other, SrfIndex::First, &domain, 0.01),
                p.uv_deriv(SrfIndex::First)
            );
        }
    }

    /// On S = (u - v, u², 0) the curve x = k y is `u = sqrt(y)`, `v = sqrt(y) - k y`: it turns back
    /// to v = 0 at y = 1 / k², as a plane's cut turns back to the arc beside an oloid's corner. By
    /// `y` its cubic Hermite span to y = h with the finite derivative at the corner takes the part
    /// in `y` exactly; the root it takes as `sqrt(h) (t + t²/2 - t³/2)` at y = h t, so `u²` is off
    /// by at most 0.1996 h (at t = 0.385), and `u - v = k y` not at all. With the corner's
    /// direction alone `u - v` is off by `k h (t - 2 t² + t³)`, 4/27 of `k h` at the most.
    #[test]
    fn a_span_that_turns_back_beside_the_corner_keeps_to_its_curve() {
        let c = corner(0.0, 0.0).unwrap();
        for (k, h) in [(1.0, 1e-4_f64), (30.0, 1e-4), (300.0, 1e-6)] {
            let end = Vec2::new(h.sqrt(), h.sqrt() - k * h);
            let end_slope = Vec2::new(0.5 * h.sqrt(), 0.5 * h.sqrt() - k * h);
            let tangent = Vec3::new(k, 1.0, 0.0);
            let start = c.span_deriv(tangent.unitize_or_z(), h, end).unwrap() * h;
            for i in 1..20 {
                let t = f64::from(i) / 20.0;
                let (t2, t3) = (t * t, t * t * t);
                let uv = start * (t - 2.0 * t2 + t3)
                    + end * (3.0 * t2 - 2.0 * t3)
                    + end_slope * (t3 - t2);
                assert!((uv.x * uv.x - h * t).abs() < 0.2 * h, "{k}, {h}, {t}");
                assert!((uv.x - uv.y - k * h * t).abs() < 1e-14, "{k}, {h}, {t}");
            }
            // run the other way it is the same span
            let into = c.span_deriv(-tangent.unitize_or_z(), h, end).unwrap() * h;
            assert!(into.distance(-start) < 1e-15, "{k}, {h}: {into:?}");
        }
        // no step to go by: the corner's own direction
        assert_eq!(
            c.span_deriv(Vec3::Y, 1e-4, Vec2::ZERO),
            c.uv_deriv(Vec3::Y, 1e-4)
        );
        assert!(c.span_deriv(Vec3::X, 1e-4, Vec2::new(0.1, 0.1)).is_none());
    }

    #[test]
    fn only_a_corner_with_parallel_derivatives_is_folded() {
        assert!(corner(1e-3, 1e-3).is_none());
        // the corner the held direction leaves the domain at both ways
        assert!(corner(0.0, 1.0).is_none());
    }
}
