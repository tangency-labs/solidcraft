//! A corner patch's helpers: the foot of a point on a surface, a Bernstein product and a
//! rational span. The tight corner's spec builds its patch with them.

use crate::error::blend::BlendFailure;
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::surface::Surface;

/// The operation an exact mitre curve's failures name.
pub const OP_EXACT: &str = "blend::blend_corner::exact_mitre_curve";

/// A defect of `op` where something the kernel built or just checked is missing (`why`),
/// with the `SM_ERR_NULL_POINTER` status of the `NER` it replaces.
#[track_caller]
pub fn missing_defect(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The foot's normal equations at `uv`: `S` and its first partials there, `r = point - S`,
/// `[a b; b c] = [Su·Su Su·Sv; Su·Sv Sv·Sv]` and `(ru, rv) = (Su·r, Sv·r)`.
struct FootEquations {
    a: f64,
    b: f64,
    c: f64,
    ru: f64,
    rv: f64,
    su: Vec3,
    sv: Vec3,
    residual_3d: f64,
    coord_scale: f64,
}

impl FootEquations {
    fn at(k: &Kernel, surface: &Surface, point: Point3, uv: Point2) -> Result<Self> {
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let d = surface.evaluate(k, uv, 1, 1, flags)?;
        let at = |i: usize, j: usize| {
            d.get(i).and_then(|row| row.get(j)).copied().ok_or_else(|| {
                missing_defect(
                    OP_EXACT,
                    "the surface's evaluation to first order returned fewer derivatives than asked",
                )
            })
        };
        let s_pt = at(0, 0)?;
        let r = point - s_pt;
        let su = at(1, 0)?;
        let sv = at(0, 1)?;
        Ok(Self {
            a: su.dot(su),
            b: su.dot(sv),
            c: sv.dot(sv),
            ru: su.dot(r),
            rv: sv.dot(r),
            su,
            sv,
            residual_3d: r.length(),
            coord_scale: point.max_dimension().max(s_pt.max_dimension()),
        })
    }

    /// The Newton step; `None` where the equations are singular. A determinant past
    /// `EFF_ZERO a c` makes `a c > b^2 >= 0`, so `a` and `c` are positive.
    fn step(&self) -> Option<(f64, f64)> {
        let Self {
            a, b, c, ru, rv, ..
        } = *self;
        let det = a * c - b * b;
        if det <= EFF_ZERO * a * c {
            return None;
        }
        Some(((c * ru - b * rv) / det, (a * rv - b * ru) / det))
    }

    /// The step from `uv`, a point of `domain`, towards the point of the surface over
    /// `domain` nearest `point`. A parameter at a side of `domain` where the distance falls
    /// outward (`ru > 0` at the upper side, `< 0` at the lower: `ru` is minus the
    /// distance's half-squared gradient) is held, and the other takes its own Newton step,
    /// `rv / c` or `ru / a`; both held is the corner, no step. `None` where the equations
    /// are singular.
    fn held_step(&self, uv: Point2, domain: &Extent2d) -> Option<(f64, f64)> {
        let full = self.step()?;
        let (lo, hi) = (domain.min(), domain.max());
        let out = |x: f64, g: f64, lo: f64, hi: f64| (x <= lo && g < 0.0) || (x >= hi && g > 0.0);
        Some(
            match (
                out(uv.x, self.ru, lo.x, hi.x),
                out(uv.y, self.rv, lo.y, hi.y),
            ) {
                (false, false) => full,
                (true, false) => (0.0, self.rv / self.c),
                (false, true) => (self.ru / self.a, 0.0),
                (true, true) => (0.0, 0.0),
            },
        )
    }
}

/// One Newton step of the foot's normal equations at `uv`: the change of `uv` towards the
/// point of `surface` nearest `point`. On a surface affine in its parameters (a plane's) the
/// step from any `uv` lands on the foot, also where the foot is past the surface's box.
/// `None` where the normal equations are singular.
pub fn foot_step(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    uv: Point2,
) -> Result<Option<(f64, f64)>> {
    Ok(FootEquations::at(k, surface, point, uv)?.step())
}

/// `sm_FootOnSurface`: the point of `surface` nearest `point` (on it), from the guess
/// `uv`: Newton on the foot's normal equations, to rounding. `None` where it does not
/// converge in 40 steps (or the normal equations are singular).
///
/// Deviation (#29960): where the surface's evaluation clamps its parameters into a
/// domain ([`Surface::evaluation_domain`]), the iterate is held in that domain, starting
/// with the guess, and the foot is the nearest point of the surface over it
/// ([`FootEquations::held_step`]). Past the domain the evaluation gives the point and
/// partials on its side, so upstream's step there stays the same from one iterate to the
/// next and never comes down to rounding: a point a rounding past a side or corner of the
/// domain, such as a section's end on a round, had no foot. A step the domain cuts short
/// never ends the search while it moves the iterate. Inside the domain the steps, and when
/// they stop, are upstream's.
///
/// An iterate that stays where it is ends the search (#30357, #27669): every later one is the same.
/// It is the foot. Only a side cuts such a step, say `v`'s, with `u`'s below its rounding. A
/// side whose distance falls outward is held and takes no step, so there the distance does
/// not fall outward while the step `dv` goes outward. From `b du + c dv = rv` with `rv` zero or
/// inward, `c |dv| <= |b du|`: the step is the other parameter's rounding. Both cannot be cut:
/// `du ru + dv rv` is the equations' positive form of the step, and neither term would be.
///
/// A search that has not ended in 40 steps gives its iterate nearest `point` where that is
/// within the evaluation's rounding of it (`64 EPSILON` of the coordinates), and none
/// otherwise (#41438). A foot on a side of the domain is stepped off the side and cut back to
/// it in turn, by the coordinates' rounding, which on a part of some 10 m is past the last
/// test above: the two iterates followed each other for ever, both on the point. The nearest
/// point of the surface is no further from `point` than the iterate is, so the two are within
/// twice the rounding of each other.
pub fn foot_on_surface(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
    mut uv: Point2,
) -> Result<Option<Point2>> {
    let domain = surface.evaluation_domain(k)?;
    if let Some(d) = &domain {
        uv = d.clamp_point(uv);
    }
    let mut prev_step_3d: Option<f64> = None;
    // the iterate nearest the point, of those on it to the evaluation's rounding
    let mut on_point: Option<(f64, Point2)> = None;
    for _ in 0..40 {
        let equations = FootEquations::at(k, surface, point, uv)?;
        let step = match &domain {
            Some(d) => equations.held_step(uv, d),
            None => equations.step(),
        };
        let Some((du, dv)) = step else {
            return Ok(None);
        };
        let free = Point2::new(uv.x + du, uv.y + dv);
        let next = domain.as_ref().map_or(free, |d| d.clamp_point(free));
        if next == uv {
            return Ok(Some(uv));
        }
        // On a small surface far from the origin, 3D evaluation rounding (~eps * coord_scale)
        // maps to a parameter step (~eps * coord_scale / min(|Su|, |Sv|)) larger than 4 * EFF_ZERO.
        // Require the 3D residual itself (`|point - S(uv)|`) to lie within that rounding floor:
        // by the triangle inequality, any true nearest point `p*` satisfies
        // `|S(uv) - p*| <= |S(uv) - point| + |point - p*| <= 2 * residual_3d <= 2 * floor_3d`,
        // bounding the distance to the foot directly and preventing early exit on off-surface
        // queries (such as near a cylinder's axis) where Gauss-Newton steps are small far from
        // the foot.
        let step_3d = (equations.su * du + equations.sv * dv).length();
        let floor_3d = 64.0 * f64::EPSILON * equations.coord_scale;
        if equations.residual_3d <= floor_3d
            && on_point.is_none_or(|(nearest, _)| equations.residual_3d < nearest)
        {
            on_point = Some((equations.residual_3d, uv));
        }
        if next == free
            && equations.residual_3d <= floor_3d
            && step_3d <= floor_3d
            && prev_step_3d.is_some_and(|prev| step_3d >= 0.5 * prev)
        {
            return Ok(Some(uv));
        }
        uv = next;
        // a step the domain cut short ends on a side the held step has not been taken from:
        // the next iterate takes it (the cut is no measure of how near the foot is)
        if next == free && du.abs() + dv.abs() <= 4.0 * EFF_ZERO * (1.0 + uv.x.abs() + uv.y.abs()) {
            return Ok(Some(uv));
        }
        prev_step_3d = if next == free { Some(step_3d) } else { None };
    }
    Ok(on_point.map(|(_, uv)| uv))
}

/// `sm_BernsteinProduct21`: the product of two polynomials in Bernstein form on [0, 1], of
/// degrees 2 (`q`) and 1 (`l`): the cubic's Bernstein coefficients.
pub fn bernstein_product_21(q: [f64; 3], l: [f64; 2]) -> [f64; 4] {
    [
        q[0] * l[0],
        (q[0] * l[1] + 2.0 * q[1] * l[0]) / 3.0,
        (2.0 * q[1] * l[1] + q[2] * l[0]) / 3.0,
        q[2] * l[1],
    ]
}

/// A rational B-spline of one span (`SmBSplineCurve::CreateCanonical`, end
/// multiplicities `degree + 1` on `knots`).
pub fn rational_span(
    dim: u64,
    degree: usize,
    points: &[Point3],
    weights: &[f64],
    form: BSplineCurveForm,
    knots: [f64; 2],
) -> Result<BSplineCurve> {
    BSplineCurve::create_canonical(&CanonicalData {
        dim,
        degree,
        control_points: points,
        form,
        knot_multiplicities: &[degree + 1, degree + 1],
        knots: &knots,
        knot_type: KnotType::Unspecified,
        weights: Some(weights),
        trim: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NlSurface;

    /// `S(u, v) = (u + v, v, u^2 / 2)` over the unit square: quadratic in `u`, and its partials
    /// are not orthogonal (`Su . Sv = 1`), so a step that held one parameter and kept the
    /// other's full Newton step would not end at the nearest point.
    fn sheared() -> Surface {
        let rows = [[0.0, 0.0], [0.5, 0.0], [1.0, 0.5]]
            .iter()
            .map(|&[x, z]| {
                vec![
                    CPoint::new(x, 0.0, z, 1.0),
                    CPoint::new(x + 1.0, 1.0, z, 1.0),
                ]
            })
            .collect();
        let net = NlSurface::new(
            rows,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// `S(u, v) = (u - v, v, 0)` over the unit square: affine, so Newton's full step lands on
    /// the unconstrained foot.
    fn skewed() -> Surface {
        skewed_from(0.0)
    }

    /// [`skewed`] moved `x` along x: `S(u, v) = (x + u - v, v, 0)`.
    fn skewed_from(x: f64) -> Surface {
        let rows = vec![
            vec![
                CPoint::new(x, 0.0, 0.0, 1.0),
                CPoint::new(x - 1.0, 1.0, 0.0, 1.0),
            ],
            vec![
                CPoint::new(x + 1.0, 0.0, 0.0, 1.0),
                CPoint::new(x, 1.0, 0.0, 1.0),
            ],
        ];
        let net = NlSurface::new(
            rows,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// A step the domain cuts short does not end the search. From just inside the corner
    /// `(1, 1)`, the full step to the unconstrained foot `(1.1, 1.2)` of `(-0.1, 1.2, 0)` is cut
    /// back to the corner by a rounding. The nearest point over the domain is on the side
    /// `v = 1`, where the distance falls outward (`Sv . r = u - 0.7 > 0`) and
    /// `|S(u, 1) - p|^2 = (u - 0.9)^2 + 0.04` is least at `u = 0.9`.
    #[test]
    fn a_step_cut_short_by_the_domain_does_not_end_the_search() {
        let k = Kernel::default();
        let guess = Point2::new(1.0 - 1e-13, 1.0 - 1e-13);
        let foot = foot_on_surface(&k, &skewed(), Point3::new(-0.1, 1.2, 0.0), guess)
            .unwrap()
            .unwrap();
        assert!((foot.x - 0.9).abs() < 1e-12 && foot.y == 1.0, "{foot:?}");
    }

    /// An iterate the steps no longer move is the foot (#30357). On `S = (u - v - 1/2, v, 0)`,
    /// at `S(1/2, 0) = 0`, the point `(-d, -d, 0)` with `d = 1e-30` leaves `Su . r = -d` and
    /// `Sv . r = 0`: the distance is level in `v`, so `v` is not held, and the step is
    /// `(-2 d, -d)`, below the rounding of `u = 1/2` and cut at `v = 0`. The same step came back
    /// each time, and the point on the surface had no foot.
    #[test]
    fn an_iterate_the_steps_no_longer_move_is_the_foot() {
        let k = Kernel::default();
        let at = Point2::new(0.5, 0.0);
        let point = Point3::new(-1e-30, -1e-30, 0.0);
        let foot = foot_on_surface(&k, &skewed_from(-0.5), point, at).unwrap();
        assert_eq!(foot, Some(at));
    }

    /// `S(u, v) = (u + v - 5, v, 0)` over `[0, 8] x [0, 1]`: affine, its partials not
    /// orthogonal (`Su . Sv = 1`), and `u` large beside the point's coordinates, as a
    /// round's length parameter is beside a corner's point.
    fn slanted() -> Surface {
        let rows = vec![
            vec![
                CPoint::new(-5.0, 0.0, 0.0, 1.0),
                CPoint::new(-4.0, 1.0, 0.0, 1.0),
            ],
            vec![
                CPoint::new(3.0, 0.0, 0.0, 1.0),
                CPoint::new(4.0, 1.0, 0.0, 1.0),
            ],
        ];
        let net = NlSurface::new(
            rows,
            1,
            1,
            vec![0.0, 0.0, 8.0, 8.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(net, false))
    }

    /// A point on a side of the domain, off the surface by a rounding, has its foot there,
    /// although every full step leaves the domain by a rounding. `(1/4 + e, -e, 0)` with
    /// `e = 2^-54` (an ulp of 1/4, `EPSILON / 4`) is `S(21/4, 0) + e (1, -1, 0)`: `Sv . r = 0` and
    /// `Su . r = e`, so the full step is `(2e, -e)`. `2e` is under half an ulp of 21/4, so
    /// `u` stays, and the clamp cuts the `-e` back to the side at every iterate: the step
    /// never changes, and a search that ended only on an uncut step never ended (#27669: two
    /// rounds' rails crossing on their sides at a corner had no foot there).
    #[test]
    fn a_point_on_a_side_has_its_foot_though_each_step_leaves_by_a_rounding() {
        let k = Kernel::default();
        let e = f64::EPSILON / 4.0;
        let point = Point3::new(0.25 + e, -e, 0.0);
        let foot = foot_on_surface(&k, &slanted(), point, Point2::new(5.25, 0.0))
            .unwrap()
            .unwrap();
        assert_eq!(foot, Point2::new(5.25, 0.0));
    }

    /// A point a rounding past the domain's corner (a section's end on a round, #29960) has
    /// the corner for its foot: the evaluation clamps there, so the step past it never
    /// came down to rounding. A point past a side has the nearest point along that side: at
    /// `S(1/2, 1)` the distance to `(3/2, 3/2, 1/8)` falls only outward in `v`, and along the
    /// side `|S(u, 1) - p|^2 = (u - 1/2)^2 + 1/4 + (u^2/2 - 1/8)^2` is least at `u = 1/2`.
    #[test]
    fn a_foot_past_the_domain_is_the_nearest_point_over_it() {
        let k = Kernel::default();
        let surface = sheared();
        let corner = Point3::new(2.0 + 1e-10, 1.0 + 1e-10, 0.5);
        let foot = foot_on_surface(&k, &surface, corner, Point2::new(0.5, 0.5))
            .unwrap()
            .unwrap();
        assert_eq!(foot, Point2::new(1.0, 1.0));
        let past = Point3::new(1.5, 1.5, 0.125);
        let foot = foot_on_surface(&k, &surface, past, Point2::new(0.5, 0.5))
            .unwrap()
            .unwrap();
        assert!((foot.x - 0.5).abs() < 1e-12 && foot.y == 1.0, "{foot:?}");
    }

    /// #33211: on a small rational cylinder far from the origin (`(100000, -200000, 50000)`,
    /// `r = 0.051`), 3D evaluation rounding noise (`~3e-11 mm`) produces an irreducible
    /// parameter step `~4e-10` above `4 * EFF_ZERO`. `foot_on_surface` must still converge
    /// cleanly to the exact foot within the 3D rounding floor rather than oscillating for 40
    /// iterations and returning `None`.
    #[test]
    fn a_small_surface_far_from_the_origin_converges_at_its_3d_rounding_floor() {
        let k = Kernel::default();
        let o = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let r = 0.051;
        let len = 0.5;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = [(r, 0.0, 1.0), (r, r, w), (0.0, r, 1.0)];
        let rows: Vec<Vec<CPoint>> = [0.0, len]
            .into_iter()
            .map(|dx| {
                arc.iter()
                    .map(|&(dy, dz, wt)| {
                        CPoint::new((o.x + dx) * wt, (o.y + dy) * wt, (o.z + dz) * wt, wt)
                    })
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            1,
            2,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        for &(u, v) in &[(0.125, 0.25), (0.5, 0.5), (0.875, 0.75)] {
            let exact = surface.evaluate_point(&k, Point2::new(u, v)).unwrap();
            let guess = Point2::new(u + 1e-3, v - 1e-3);
            let foot = foot_on_surface(&k, &surface, exact, guess)
                .unwrap()
                .unwrap_or_else(|| panic!("no foot at ({u}, {v})"));
            let got = surface.evaluate_point(&k, foot).unwrap();
            assert!(
                (got - exact).length() < 1e-9,
                "at ({u}, {v}): got {foot:?}, 3D err {}",
                (got - exact).length()
            );
        }
    }

    /// #41438: the points of a round's end arc, on the side `u = 0` of its domain, on a round of
    /// 15 m that is 89 m up. The step to the foot leaves the side by the coordinates' rounding,
    /// about 1e-11 mm, and the next is cut back to it, so some of these points had no foot in 40
    /// steps although the search stood on them. Each has one, within twice the rounding the search
    /// allows (64 EPSILON of the height).
    #[test]
    fn points_along_the_side_of_a_large_round_all_have_their_feet() {
        let k = Kernel::default();
        let (r, z, height) = (15_000.0, 89_000.0, 6327.7);
        let w = 0.5;
        let half = 3.0_f64.sqrt() / 2.0;
        // 120 degrees in one span: the middle point is at the tangents' crossing, `r / w` out
        let arc = [
            (r, 0.0, 1.0),
            (r, 2.0 * r * half, w),
            (-r / 2.0, r * half, 1.0),
        ];
        let rows = [z, z - height]
            .iter()
            .map(|&z| {
                arc.iter()
                    .map(|&(x, y, w)| CPoint::new(x * w, y * w, z * w, w))
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            1,
            2,
            vec![0.0, 0.0, height, height],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let round = Surface::from(BSplineSurface::from_nurb(net, false));
        let mut guess = Point2::new(0.0, 0.0);
        let mut without = Vec::new();
        for i in 0..=512 {
            let angle = f64::from(i) / 512.0 * 2.0 * std::f64::consts::FRAC_PI_3;
            let point = Point3::new(r * det::cos(angle), r * det::sin(angle), z);
            let Some(foot) = foot_on_surface(&k, &round, point, guess).unwrap() else {
                without.push(i);
                continue;
            };
            let gap = round.evaluate_point(&k, foot).unwrap().distance(point);
            assert!(gap <= 128.0 * f64::EPSILON * z, "{gap:e} at {i}");
            guess = foot;
        }
        assert!(without.is_empty(), "no foot at {without:?}");
    }

    /// A query near a translated cylinder's axis (`d = 1e-9` from the axis, far off the
    /// surface at `|r| = r = 0.051`) has Gauss-Newton steps smaller than the 3D rounding
    /// floor even far from the true foot. `foot_on_surface` must never return the stalled
    /// off-foot iterate: it must either reach the nearest point or return `None`.
    #[test]
    fn a_query_near_a_cylinders_axis_far_from_the_origin_does_not_stop_early() {
        let k = Kernel::default();
        let o = Point3::new(100_000.0, -200_000.0, 50_000.0);
        let r = 0.051;
        let len = 0.5;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let arc = [(r, 0.0, 1.0), (r, r, w), (0.0, r, 1.0)];
        let rows: Vec<Vec<CPoint>> = [0.0, len]
            .into_iter()
            .map(|dx| {
                arc.iter()
                    .map(|&(dy, dz, wt)| {
                        CPoint::new((o.x + dx) * wt, (o.y + dy) * wt, (o.z + dz) * wt, wt)
                    })
                    .collect()
            })
            .collect();
        let net = NlSurface::new(
            rows,
            1,
            2,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        // Query 1e-9 from the axis toward theta = 0 (v = 0); true nearest point is at (0.5, 0.0).
        let query = Point3::new(o.x + 0.5 * len, o.y + 1e-9, o.z);
        let true_foot = surface.evaluate_point(&k, Point2::new(0.5, 0.0)).unwrap();
        // Start roughly 0.6 rad from the true foot along the circular arc.
        let guess = Point2::new(0.5, 0.4);
        if let Some(foot) = foot_on_surface(&k, &surface, query, guess).unwrap() {
            let got = surface.evaluate_point(&k, foot).unwrap();
            assert!(
                (got - true_foot).length() < 1e-6,
                "returned stalled iterate {foot:?}, {} mm from true foot",
                (got - true_foot).length()
            );
        }
    }
}
