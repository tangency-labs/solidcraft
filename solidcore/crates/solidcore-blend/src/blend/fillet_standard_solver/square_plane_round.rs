//! A variable round square to its edge between two planes along a straight edge, in closed
//! form (not upstream; [`crate::blend::fillet_law::RoundSection::SquareToEdge`]).
//!
//! The section at the edge's parameter `t` is the circle of the law's radius `r(t)` in the
//! plane square to the edge, tangent to both planes. Between two planes along a line every
//! such circle is the one at any other `t` moved along the edge and scaled by `r(t)` about
//! the edge: `S(t, v) = E(t) + r(t) A(v)`, `E` the edge (affine in `t`) and `A` one rational
//! quadratic arc, about the origin, from the first plane's contact to the second's
//! (`A(0) = K + U1`, `A(1) = K + U2`, middle `K + (U1 + U2) / (1 + U1 . U2)`, weights 1,
//! `cos(phi / 2)`, 1, `K` the centre's offset from the edge at radius 1, `U_i` the unit
//! vectors from the centre to the contacts). With the law a B-spline in `t` of degree `p`
//! on knots `T` with control radii `r_k`, the surface is exactly the B-spline of degree
//! `p` x 2 on `T` x `[0 0 0 1 1 1]` with control points `E(xi_k) + r_k A_j` (`xi_k` the
//! Greville abscissae, at which a B-spline reproduces an affine `E`): no approximation, so
//! no definition or certificate is needed beside it. Its rails, centre line and the rails'
//! uv curves on the planes are the same B-splines in `t` (the planes' uv affine in space).
//! The radius `0` (a round to a point) is a point section, which the form takes as it is.

// NaN-safe tests (`!(a > b)`): a value that is not a number refuses the closed form
#![allow(clippy::neg_cmp_op_on_partial_ord)]
use crate::blend::fillet_standard_solver::p2::{law_in_parameter, CircleBall};
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::Surface as NurbSurface;
use crate::surface::surface::p3::set_out_of_bounds_enabled;
use crate::surface::surface::{Surface, SurfaceKind};

/// The closed form of a round square to its edge (see the module) between `surfaces`, two
/// offsets of planes, along the solver's straight edge, over the stations `points` (each at
/// its law parameter, the first user double): the surface, with the centre line, the rails
/// and the rails' uv curves replaced by the closed form's, all in the edge's parameter.
/// `None` where it does not apply: not a variable round square to its edge, a face that is
/// not a plane, an edge that is not one straight span, a rational law, fewer than two solved
/// stations (a centre the law's radius from both rails), or a solved station not within
/// `approx_tol_3d` of the closed form (then the round is not between two planes along a line
/// as taken).
///
/// # Errors
///
/// Those of the law's, the edge's and the planes' evaluations and the curves' and the
/// surface's construction.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plane_round_square_to_edge(
    k: &Kernel,
    approx_tol_3d: f64,
    center_line: &mut BSplineCurve,
    rails: [&mut BSplineCurve; 2],
    uv: [&mut BSplineCurve; 2],
    points: &[TsectPnt],
    surfaces: [&Surface; 2],
    ball: &CircleBall,
) -> Result<Option<Surface>> {
    let Some(lb) = ball.law.as_ref().filter(|_| ball.square_to_edge()) else {
        return Ok(None);
    };
    let Some(edge) = lb.edge.as_ref() else {
        return Ok(None);
    };
    // the two planes the offsets are of, read past their faces' domains (the stations run on
    // past the edge's ends, and the planes are affine there as everywhere)
    let mut planes: [Option<Surface>; 2] = [None, None];
    for (slot, s) in planes.iter_mut().zip(surfaces) {
        let SurfaceKind::OffsetSurface(o) = s.kind() else {
            return Ok(None);
        };
        let base = o.base_surface();
        if !matches!(base.kind(), SurfaceKind::Plane(_)) {
            return Ok(None);
        }
        let mut plane = base.copy(k)?;
        set_out_of_bounds_enabled(&mut plane, true);
        *slot = Some(plane);
    }
    let [Some(plane0), Some(plane1)] = &planes else {
        return Ok(None);
    };
    // the edge, affine in t: one straight span
    let ec = edge.canonical()?;
    let ([e0, e1], [ta, tb]) = match (ec.control_points.as_slice(), ec.knots.as_slice()) {
        ([e0, e1], [ta, tb]) if ec.degree == 1 && ec.weights.is_empty() && tb > ta => {
            ([*e0, *e1], [*ta, *tb])
        }
        _ => return Ok(None),
    };
    let e_at = |t: f64| e0 + (e1 - e0) * ((t - ta) / (tb - ta));
    // the stations' law parameters
    let ts: Vec<f64> = points
        .iter()
        .filter_map(|p| p.user_doubles.first().copied())
        .filter(|t| t.is_finite())
        .collect();
    if ts.len() < 2 {
        return Ok(None);
    }
    let (lo, hi) = ts
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &t| {
            (a.min(t), b.max(t))
        });
    if !(hi > lo) {
        return Ok(None);
    }
    // the law over the stations, continued past its curve as its end spans' polynomials
    // (as the law reads there), cut to them
    let Some(mut law) = law_in_parameter(lb)? else {
        return Ok(None);
    };
    for t in [lo, hi] {
        if let Some(on) = law.create_continued_curve(t)? {
            law = on;
        }
    }
    let mut cut = Extent1d::from_min_max(lo, hi);
    if law.natural_interval() != cut {
        law.trim(k, &mut cut, TrimMode::Notify)?;
    }
    let lc = law.canonical()?;
    if !lc.weights.is_empty() || lc.degree < 1 {
        return Ok(None);
    }
    let p = lc.degree;
    let radii: Vec<f64> = lc.control_points.iter().map(|c| c.x).collect();
    let mut knots_full = Vec::new();
    for (&kn, &m) in lc.knots.iter().zip(&lc.knot_multiplicities) {
        knots_full.extend(std::iter::repeat_n(kn, m));
    }
    if knots_full.len() != radii.len() + p + 1 {
        return Ok(None);
    }
    let greville: Vec<f64> = (0..radii.len())
        .map(|i| {
            knots_full
                .get(i + 1..=i + p)
                .map_or(f64::NAN, |s| s.iter().sum::<f64>() / p as f64)
        })
        .collect();
    // the stations whose centre is the law's radius from both rails (a station the trace
    // ends on without solving it, held where it stopped, is not one of the round's sections)
    let rail_point =
        |p: &TsectPnt, which: SrfIndex, plane: &Surface| plane.evaluate_point(k, p.uv_pos(which));
    let mut solved = Vec::new();
    for pt in points {
        let Some(&t) = pt.user_doubles.first() else {
            continue;
        };
        let r = law.evaluate_point(t)?.x;
        let c = pt.crv_pos();
        let d1 = (rail_point(pt, SrfIndex::First, plane0)? - c).length();
        let d2 = (rail_point(pt, SrfIndex::Second, plane1)? - c).length();
        if (d1 - r.abs()).abs() <= approx_tol_3d && (d2 - r.abs()).abs() <= approx_tol_3d {
            solved.push((pt, t, r));
        }
    }
    if solved.len() < 2 {
        return Ok(None);
    }
    // the section at radius 1 from the solved station of the largest radius
    let mut best: Option<(&TsectPnt, f64, f64)> = None;
    for &(pt, t, r) in &solved {
        if best.is_none_or(|(_, _, b)| r > b) {
            best = Some((pt, t, r));
        }
    }
    let Some((pt, t, r)) = best else {
        return Ok(None);
    };
    if !(r > approx_tol_3d) {
        return Ok(None);
    }
    let c = pt.crv_pos();
    let kc = (c - e_at(t)) / r;
    let u1 = (rail_point(pt, SrfIndex::First, plane0)? - c) / r;
    let u2 = (rail_point(pt, SrfIndex::Second, plane1)? - c) / r;
    let cos_phi = u1.dot(u2);
    if !(1.0 + cos_phi > EFF_ZERO) {
        return Ok(None);
    }
    // every solved station on the closed form, within the tolerance
    for &(pt, t, r) in &solved {
        let c = e_at(t) + kc * r;
        let off = [
            (pt.crv_pos() - c).length(),
            (rail_point(pt, SrfIndex::First, plane0)? - (c + u1 * r)).length(),
            (rail_point(pt, SrfIndex::Second, plane1)? - (c + u2 * r)).length(),
        ];
        if off.iter().any(|d| !(*d <= approx_tol_3d)) {
            return Ok(None);
        }
    }
    let w = ((1.0 + cos_phi) / 2.0).sqrt();
    let arc = [kc + u1, kc + (u1 + u2) / (1.0 + cos_phi), kc + u2];
    let row = |k: usize, a: Vec3| -> Vec3 {
        let r = radii.get(k).copied().unwrap_or(f64::NAN);
        e_at(greville.get(k).copied().unwrap_or(f64::NAN)) + a * r
    };
    // the surface: t across the law's basis, v across the arc
    let net: Vec<Vec<CPoint>> = (0..radii.len())
        .map(|i| {
            arc.iter()
                .zip([1.0, w, 1.0])
                .map(|(&a, wj)| CPoint::weighted(row(i, a), wj))
                .collect()
        })
        .collect();
    let surface = BSplineSurface::from_gw_nurb(&NurbSurface::new(
        net,
        p,
        2,
        knots_full.clone(),
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    )?);
    // the curves in t on the law's knots
    let curve = |cps: &[Point3], dim: u64| {
        BSplineCurve::create_canonical(&CanonicalData {
            dim,
            degree: p,
            control_points: cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &lc.knot_multiplicities,
            knots: &lc.knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
    };
    let centre: Vec<Point3> = (0..radii.len()).map(|i| row(i, kc)).collect();
    let rail_cps = [
        (0..radii.len())
            .map(|i| row(i, kc + u1))
            .collect::<Vec<_>>(),
        (0..radii.len())
            .map(|i| row(i, kc + u2))
            .collect::<Vec<_>>(),
    ];
    // the planes' uv, affine in space: each rail's control points taken to it
    let mut uv_cps: [Vec<Point3>; 2] = [Vec::new(), Vec::new()];
    for ((out, plane), cps) in uv_cps.iter_mut().zip([plane0, plane1]).zip(&rail_cps) {
        let o = plane.evaluate_point(k, Point2::new(0.0, 0.0))?;
        let du = plane.evaluate_point(k, Point2::new(1.0, 0.0))? - o;
        let dv = plane.evaluate_point(k, Point2::new(0.0, 1.0))? - o;
        let (a, b, d) = (du.dot(du), du.dot(dv), dv.dot(dv));
        let det = a * d - b * b;
        if !(det.abs() > EFF_ZERO) {
            return Ok(None);
        }
        for q in cps {
            let x = *q - o;
            let (pu, pv) = (du.dot(x), dv.dot(x));
            out.push(Point3::new(
                (d * pu - b * pv) / det,
                (a * pv - b * pu) / det,
                0.0,
            ));
        }
    }
    let [rail1, rail2] = rails;
    let [uv1, uv2] = uv;
    let [rc1, rc2] = &rail_cps;
    let [uc1, uc2] = &uv_cps;
    *center_line = curve(&centre, 3)?;
    *rail1 = curve(rc1, 3)?;
    *rail2 = curve(rc2, 3)?;
    *uv1 = curve(uc1, 2)?;
    *uv2 = curve(uc2, 2)?;
    Ok(Some(Surface::from(surface)))
}
