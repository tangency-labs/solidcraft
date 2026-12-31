//! A dropped curve's end on a corner of the surface where its two first derivatives are parallel
//! (not upstream, tangency-labs/solidcraft#38128; `surface_intersector::folded_corner` has the
//! geometry).
//!
//! A length `s` of a curve from such a corner takes `sqrt(s)` in the parameters. The drop fails
//! there in two ways. The point solve ends where the distance is small, and a point `d` beside the
//! corner in the parameters is only about `d^2` from it: its two derivatives are not parallel, but
//! nearly, and the curve's tangent drops to one of the order of `1 / d`. A span as long as the
//! shortest the drop tests then has its inner control point far outside the domain, and the
//! boundary fix-up refuses to move it so far back (`boundary_moves`, "a span's move is not proved").
//! On the corner itself the tangent does not drop at all.
//!
//! So where the kernel's readings ask for it ([`crate::kernel::FoldedCorners::by_span`]) such an
//! end is put on the corner ([`FoldedEnd::find`]) and each span from or to it gets the derivative
//! that is right over that span ([`FoldedEnd::span_deriv`]). That such an end was met is noted either
//! way, for an operation that is refused to be done again so.

use crate::error::{ignored, Result};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::{Point3, Vec3};
use crate::intersect::surface_intersector::folded_corner::{folded_corner, FoldedCorner};
use crate::kernel::Kernel;
use crate::math::{max2, EFF_ZERO};
use crate::surface::surface::{Surface, SurfaceKind};

use super::p1::DropPt;

/// How near a corner of the domain, as a part of its size, a drop point is looked at: a saving
/// only. What puts it on the corner is the distance in space.
const BESIDE: f64 = 1.0e-2;

/// The end of a dropped curve on a folded corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct FoldedEnd {
    corner: FoldedCorner,
    /// The curve's derivative there.
    tangent: Vec3,
}

impl FoldedEnd {
    /// The folded corner of `surface` over `domain` that the drop point `uv` of the curve point
    /// `point` stands for, and the end there of a curve with the derivative `tangent`. The corner
    /// is as good a foot as `uv` where it is within `tol / 100` of the curve point: the drop's own
    /// solve of its start finds no closer one. `None` at any other point, and for a curve that
    /// leaves along the two derivatives. Only for a B-spline surface, which a ruled patch is.
    ///
    /// # Errors
    ///
    /// Cancellation, and an evaluation that is not ported.
    pub fn find(
        k: &Kernel,
        surface: &Surface,
        domain: &Extent2d,
        uv: Point2,
        point: Point3,
        tangent: Vec3,
        tol: f64,
    ) -> Result<Option<(Point2, Self)>> {
        if !matches!(surface.kind(), SurfaceKind::BSpline(_)) {
            return Ok(None);
        }
        let (lo, hi, size) = (domain.min(), domain.max(), domain.size());
        // the nearer side, and whether it is the upper one
        let side = |x: f64, lo: f64, hi: f64, size: f64| {
            let upper = (x - hi).abs() < (x - lo).abs();
            let at = if upper { hi } else { lo };
            ((x - at).abs() <= BESIDE * size).then_some((at, upper))
        };
        let (Some((u, from_left_u)), Some((v, from_left_v))) = (
            side(uv.x, lo.x, hi.x, size.x),
            side(uv.y, lo.y, hi.y, size.y),
        ) else {
            return Ok(None);
        };
        let at = Point2::new(u, v);
        let Some([p, du, dv, duv, duu, dvv]) =
            ignored(surface.evaluate_2nd_derivatives(k, at, from_left_u, from_left_v))?
        else {
            return Ok(None);
        };
        let on_it = p.distance(point) <= max2(tol / 100.0, EFF_ZERO);
        if !on_it {
            return Ok(None);
        }
        let zero = Vec3::ZERO;
        let m = [[p, dv, dvv], [du, duv, zero], [duu, zero, zero]];
        let Some(corner) = folded_corner(&m, at, domain) else {
            return Ok(None);
        };
        let end = Self { corner, tangent };
        Ok(end.uv_deriv_over(tol).map(|_| (at, end)))
    }

    /// The unit normal of the surface that the curve meets in the corner.
    pub const fn normal(&self) -> Vec3 {
        self.corner.normal
    }

    /// The same end of the curve run the other way.
    pub fn reversed(self) -> Self {
        Self {
            tangent: -self.tangent,
            ..self
        }
    }

    /// The UV derivative, by the curve's parameter, of a span of the length `dt` in it that starts
    /// or ends here.
    pub fn uv_deriv(&self, dt: f64) -> Option<Vec2> {
        self.uv_deriv_over(self.tangent.length() * dt)
    }

    /// [`Self::uv_deriv`] of a span whose other end is `chord` from the corner in the parameters
    /// ([`FoldedCorner::span_deriv`]).
    pub fn span_deriv(&self, dt: f64, chord: Vec2) -> Option<Vec2> {
        let speed = self.tangent.length();
        if !(speed.is_finite() && speed > EFF_ZERO) {
            return None;
        }
        let d = self
            .corner
            .span_deriv(self.tangent / speed, speed * dt, chord)?;
        Some(d * speed)
    }

    /// [`Self::uv_deriv`] of a span `length` long in space.
    pub fn uv_deriv_over(&self, length: f64) -> Option<Vec2> {
        let speed = self.tangent.length();
        if !(speed.is_finite() && speed > EFF_ZERO) {
            return None;
        }
        let d = self.corner.uv_deriv(self.tangent / speed, length)?;
        Some(d * speed)
    }
}

impl DropPt {
    /// Gives this span start and its `end` the UV tangents that are right over the span between
    /// them where they are on a folded corner; whether one is.
    pub(super) fn span_from_folds(&mut self, end: &mut Self) -> bool {
        let dt = end.t - self.t;
        let chord = end.uv_pd[0] - self.uv_pd[0];
        for (p, chord) in [(&mut *self, chord), (&mut *end, -chord)] {
            if let Some(d) = p.folded.and_then(|f| f.span_deriv(dt, chord)) {
                p.uv_pd[1] = d;
            }
        }
        self.folded.is_some() || end.folded.is_some()
    }
}

#[cfg(test)]
#[allow(clippy::panic, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::extent1d::Extent1d;
    use crate::kernel::{ContactReadings, FoldedCorners};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::surface::p4::NoObject;

    const DOMAIN: Extent2d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
    const TOL: f64 = 1e-5;

    /// `S(u, v) = (u - v, u^2, 0)` over the unit square: at (0, 0) `S_u = (1, 0, 0) = -S_v`. The
    /// line x = 0 on it is `u = v = sqrt(y)`. In `u` of degree 2, whose control values for `u` are
    /// 0, 1/2, 1 and for `u^2` 0, 0, 1.
    fn folded() -> Surface {
        let pw: Vec<Vec<CPoint>> = [(0.0, 0.0), (0.5, 0.0), (1.0, 1.0)]
            .iter()
            .map(|&(x, y)| {
                vec![
                    CPoint::new(x, y, 0.0, NOW),
                    CPoint::new(x - 1.0, y, 0.0, NOW),
                ]
            })
            .collect();
        let (u, v) = ([0.0, 0.0, 0.0, 1.0, 1.0, 1.0], [0.0, 0.0, 1.0, 1.0]);
        Surface::from(BSplineSurface::from_data(2, 1, 2, 1, 5, 3, &pw, &u, &v).unwrap())
    }

    /// A point is put on the corner up to a hundredth of the tolerance from it in space, and only
    /// where the parameters are within a hundredth of the domain of it.
    #[test]
    fn a_point_is_put_on_the_corner_only_where_it_stands_for_it() {
        let (k, surface) = (Kernel::default(), folded());
        let mut failed = Vec::new();
        for (beside, off, tangent, found) in [
            (0.0, 0.0, Vec3::Y, true),
            // (the point the solve stops at: 3e-5 beside it is 9e-10 away)
            (3e-5, 9e-10, Vec3::Y, true),
            (3e-5, 0.9e-7, Vec3::Y, true),
            (3e-5, 1.1e-7, Vec3::Y, false),
            (0.0099, 9e-10, Vec3::Y, true),
            (0.0101, 9e-10, Vec3::Y, false),
            // along the two derivatives the curve crosses as at any other corner
            (0.0, 0.0, Vec3::X, false),
            // no direction at all
            (0.0, 0.0, Vec3::ZERO, false),
        ] {
            let (uv, point) = (Point2::new(beside, beside), Point3::new(0.0, off, 0.0));
            let got = FoldedEnd::find(&k, &surface, &DOMAIN, uv, point, tangent, TOL).unwrap();
            let right = match &got {
                Some((at, end)) => {
                    found
                        && *at == Point2::new(0.0, 0.0)
                        && (end.normal() - Vec3::Z).length() < 1e-12
                }
                None => !found,
            };
            if !right {
                failed.push(format!("{beside}, {off}, {tangent:?}: {got:?}"));
            }
        }
        // the other three corners: at (0, 1) the way that holds the point leaves the domain, and
        // at the two with u = 1 the derivatives are not parallel
        for (u, v) in [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (uv, point) = (Point2::new(u, v), Point3::new(u - v, u * u, 0.0));
            let got = FoldedEnd::find(&k, &surface, &DOMAIN, uv, point, Vec3::Y, TOL).unwrap();
            if got.is_some() {
                failed.push(format!("corner ({u}, {v}): {got:?}"));
            }
        }
        assert!(failed.is_empty(), "{}", failed.join("\n"));
    }

    /// A curve that runs along y at the speed 3 is `3 dt` from the corner after `dt`, at
    /// `u = v = sqrt(3 dt)`; one that runs into the corner comes from there.
    #[test]
    fn a_span_from_the_corner_ends_where_the_curve_is() {
        let (k, surface) = (Kernel::default(), folded());
        let corner = Point2::new(0.0, 0.0);
        let along = Vec3::Y * 3.0;
        let (_, end) = FoldedEnd::find(&k, &surface, &DOMAIN, corner, Point3::ZERO, along, TOL)
            .unwrap()
            .unwrap();
        for dt in [1e-8_f64, 1e-4, 0.03] {
            let to = (3.0 * dt).sqrt();
            let from = end.uv_deriv(dt).unwrap() * dt;
            assert!(from.distance(Vec2::new(to, to)) < 1e-12, "{dt}: {from:?}");
            let into = end.reversed().uv_deriv(dt).unwrap() * dt;
            assert!(into.distance(Vec2::new(-to, -to)) < 1e-12, "{dt}: {into:?}");
        }
        assert!(end.uv_deriv(0.0).is_none());
        // to another end the span takes the step to it: over dt = 1/100 from the corner
        let step = Vec2::new(0.17, 0.12);
        let from = end.span_deriv(0.01, step).unwrap() * 0.01;
        assert!(from.distance(step) < 1e-15, "{from:?}");
        let into = end.reversed().span_deriv(0.01, step).unwrap() * 0.01;
        assert!(into.distance(-step) < 1e-15, "{into:?}");
    }

    /// The line x = 0 from the corner up to y = 1/4, and run the other way, dropped with the corner
    /// read by each span: the trim starts or ends exactly on it, stays in the domain and is on the
    /// line throughout, within twice the tolerance (the drop tests each span at three points, not
    /// between them). Either reading counts that the corner was met.
    #[test]
    fn a_line_from_the_corner_drops_onto_the_surface() {
        let surface = folded();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let line = |from: f64, to: f64| {
            let pw = vec![
                CPoint::new(0.0, from, 0.0, NOW),
                CPoint::new(0.0, to, 0.0, NOW),
            ];
            let nurb = NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        for (from, to) in [(0.0, 0.25), (0.25, 0.0)] {
            let folds = FoldedCorners::by_span();
            let mut k = Kernel::default();
            k.set_contact_readings(ContactReadings::default().with_folds(folds.clone()));
            let out = surface
                .drop_curve::<NoObject>(
                    &k,
                    &DOMAIN,
                    &line(from, to),
                    &interval,
                    TOL,
                    true,
                    None,
                    true,
                )
                .unwrap();
            assert_eq!(out.uv_curves.len(), 1, "from {from}");
            assert!(folds.met() > 0, "from {from}");
            for i in 0..=200 {
                let t = f64::from(i) / 200.0;
                let uv = out.uv_curves[0].evaluate_point(&k, t).unwrap();
                let y = from + (to - from) * t;
                assert!(uv.x >= 0.0 && uv.y >= 0.0, "from {from}, at {t}: {uv:?}");
                let gap = Point3::new(uv.x - uv.y, uv.x * uv.x - y, 0.0).length();
                assert!(gap < 2.0 * TOL, "from {from}, at {t}: {uv:?} is {gap} off");
            }
            let corner = if from == 0.0 { 0.0 } else { 1.0 };
            let uv = out.uv_curves[0].evaluate_point(&k, corner).unwrap();
            assert!(uv.x == 0.0 && uv.y == 0.0, "from {from}: {uv:?}");

            // as the first try reads it, the corner is only counted
            let folds = FoldedCorners::default();
            let mut k = Kernel::default();
            k.set_contact_readings(ContactReadings::default().with_folds(folds.clone()));
            let _ = surface.drop_curve::<NoObject>(
                &k,
                &DOMAIN,
                &line(from, to),
                &interval,
                TOL,
                true,
                None,
                true,
            );
            assert!(folds.met() > 0, "from {from}, first try");
        }
    }
}
