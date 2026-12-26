//! The end rib of a fillet at a tangent end, solved from the tangent end outward.
//!
//! Upstream: the SolidCraft fork's `source/SMLib/src/SmFilletGeom.cpp`
//! (tangency-labs/smlib@856b54e; the zero-speed rib in `t` of an odd order past 1,
//! tangency-labs/smlib@cd47efd; WR-600).
//!
//! | Rust                         | Upstream                    |
//! |------------------------------|-----------------------------|
//! | [`section_contact_order`]    | `sm_SectionContactOrder`    |
//! | `tangent_end_rib_point` (private) | `sm_TangentEndRibPoint` |
//! | [`tangent_end_rib`]          | `sm_TangentEndRib`          |
//!
//! Deviations: out-params become return values (`None` for `rbFound == FALSE`); the
//! context argument is dropped. No recursion: the station count doubles from 8 to 1024
//! in a loop (a zero-speed rib's grows by the spans it halves, to at most 1024), each
//! Newton solve takes at most 40 steps. Not upstream: a tangent end whose end surface
//! stands off it within the model's tolerances (its seam held as a touch) takes the rib of
//! that standoff where the rib of the surfaces as they are is not certified ([`Standoff`]):
//! at most one more pass of the same loop. Not upstream: a round's rib at a tangent end the
//! end surface crosses at a small angle has a knee there ([`TransverseStart`]); its spans are
//! halved where they are off the rib, on enclosed faces and on others alike, and the knee's
//! end is returned with the rib ([`TangentEndRib::knee`]). Not upstream: a rib whose fillet
//! surface is joined at a joint (an interior knot of multiplicity its degree) takes a
//! station at that joint, so a span does not straddle the kink where the sections change
//! speed (#41420).
//!
//! Failures (#15034): no check here decides a refusal. A step that fails through the
//! kernel's fault (a contact order of a generator the kernel does not build, a rib end, or
//! a stop of #10876, that the kernel placed on a surface or a rail and that lies off it, a
//! rib that does not reach its other end, a list or an interpolation that does not hold
//! what was just put in it) is a [`BlendFailure::Defect`] whose reason (one of the named
//! `const`s at the end of the file) says why, built where it happens (its origin is that
//! file and line). A drop of a rib point that stops without a foot is a solve that stopped
//! ([`BlendFailure::RibPointNotDropped`], a defect with its numbers); one that finds its
//! foot farther than the tolerance is a [`BlendFailure::Defect`]. A zero-speed rib's
//! station or midpoint whose Newton solve stops is [`BlendFailure::RibStationNotSolved`], a rib on a
//! face not enclosed that no station count fits [`BlendFailure::RibFitCap`], and an end
//! surface singular at the tangent end a construction not built
//! ([`BlendFailure::TangentEndSingular`]). Each keeps upstream's status for the goldens:
//! `SM_ERR_NULL_POINTER` for the missing surface generator (a `NER`), `SM_ERR` otherwise.
//! The caller, `calc_fillet_int_side_face`, returns an order's failure at once and takes a
//! rib's down its failure branch, keeping it as the cause, as upstream.

mod certificate;

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSurfaceGeneratorType};
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, RibPoint};
use crate::error::{Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::krawczyk::{inverse_of_columns3, newton, Linearised};
use crate::geom::tol::within_contact_tol;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::knots::Side;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP_ORDER: &str = "blend::fillet_geom::tangent_end_rib::section_contact_order";
const OP_RIB: &str = "blend::fillet_geom::tangent_end_rib::tangent_end_rib";

/// `smos_Max`.
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `sm_SectionContactOrder`: the order of contact `k` of a fillet's cross-section with
/// the faces it meets: 1 for a chamfer's straight section, 2 for a round's circular
/// one; a G^n section's is [`gn_section_contact_order`]'s. The section stands off its face as
/// `c s^k` at distance `s` from the contact line; where the face runs tangent into an
/// end face whose normal curvature across the seam differs by `dk`, the end rib leaves
/// the tangent end as `a ~ s^(k/2)` along the rail.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without surface generator; `SM_ERR` for an unknown one.
pub fn section_contact_order(solver: &FilletSolver) -> Result<u32> {
    let fsg = solver
        .fillet_surface_generator()
        .ok_or_else(|| broken_link(OP_ORDER, NO_SURFACE_GENERATOR))?;
    match fsg.fillet_surface_generator_type() {
        FilletSurfaceGeneratorType::Linear => Ok(1),
        FilletSurfaceGeneratorType::Circular | FilletSurfaceGeneratorType::Conic => Ok(2),
        // ((SmBlendCurveCrossSectionFSG*)pFSG)->GetContinuity() + 1: that generator is
        // retired (WR-685); a G^n section's order is [`gn_section_contact_order`]'s
        FilletSurfaceGeneratorType::BlendCurve | FilletSurfaceGeneratorType::Unknown => {
            Err(defect(OP_ORDER, GENERATOR_WITHOUT_ORDER))
        }
    }
}

/// The fork's `sm_SectionContactOrder` for a G^n section (`SM_FSG_BLEND_CURVE`, WR-685;
/// tangency-labs/smlib@11ea2d9): the order of
/// contact k of the section with the face it meets at `at`, a point of one of its rails:
/// `n + 1`, or `n + 2` where its jets make the `t^(n+1)` term vanish (two planes), found at
/// that rail's station (`SmGnSectionFSG::ContactOrderAt`). The rail through `at` is the one
/// whose drop of `at` (over its natural interval, within `tol`) is nearest.
///
/// # Errors
///
/// `SM_ERR` when `at` is on no rail within `tol`; those of
/// the drops, the evaluations and [`GnSectionFsg::contact_order_at`].
#[allow(clippy::too_many_arguments)]
pub fn gn_section_contact_order(
    k: &Kernel,
    g: &GnSectionFsg,
    faces: [&Surface; 2],
    center: &BSplineCurve,
    rails: [&Curve; 2],
    uvs: [&Curve; 2],
    tol: f64,
    at: Point3,
) -> Result<u32> {
    // the rail through crAt, and its parameter there
    let mut rail = 2usize;
    let mut s = 0.0;
    let mut best = BIG_DOUBLE;
    for (r, c) in rails.iter().enumerate() {
        let d = c.drop_point(
            k,
            &c.natural_interval(),
            at,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if d.success && d.distance < best {
            best = d.distance;
            rail = r;
            s = d.parameter;
        }
    }
    if rail > 1 || best > tol {
        // "sm_SectionContactOrder(): the point is on no rail"
        return Err(defect(OP_ORDER, TANGENT_END_ON_NO_RAIL));
    }
    let [uv0, uv1] = uvs;
    let [r0, r1] = rails;
    let w0 = uv0.evaluate_point(k, s)?;
    let w1 = uv1.evaluate_point(k, s)?;
    let seed = [w0.x, w0.y, w1.x, w1.y];
    let points = [r0.evaluate_point(k, s)?, r1.evaluate_point(k, s)?];
    let order = g.contact_order_at(k, faces, center, s, seed, points, rail)?;
    u32::try_from(order).map_err(|_| defect(OP_ORDER, ORDER_PAST_U32))
}

/// `D[0][0]`, `D[1][0]` (u) and `D[0][1]` (v) of `surface` at `uv`
/// (`Evaluate(uv, 1, 1, TRUE, TRUE, TRUE, .., FALSE)`).
fn first_derivs(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Vec3, Vec3, Vec3)> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let d = surface.evaluate(k, uv, 1, 1, flags)?;
    let at = |i: usize, j: usize| {
        d.get(i)
            .and_then(|row| row.get(j))
            .copied()
            .ok_or_else(|| defect(OP_RIB, NO_FIRST_DERIVATIVES))
    };
    Ok((at(0, 0)?, at(1, 0)?, at(0, 1)?))
}

/// First and second partial derivatives `(S_u, S_v, S_uu, S_uv, S_vv)` of `surface` at `uv`,
/// or `None` when the evaluation does not return them.
fn second_derivs(k: &Kernel, surface: &Surface, uv: Point2) -> Result<Option<[Vec3; 5]>> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: true,
        non_zero_tangents: false,
    };
    let d = match surface.evaluate(k, uv, 2, 2, flags) {
        Ok(d) => d,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let at = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
    Ok(match (at(1, 0), at(0, 1), at(2, 0), at(1, 1), at(0, 2)) {
        (Some(su), Some(sv), Some(suu), Some(suv), Some(svv)) => Some([su, sv, suu, suv, svv]),
        _ => None,
    })
}

/// Local geometry at `tangent_end` when the rail meets the end surface transversely at a small
/// acute angle (`f_alpha · n_end != 0`) instead of at an exact `0°` tangency.
///
/// With signed normal separation `h(sigma, alpha) = (S(sigma, alpha) - E) · n_end`:
/// `h ≈ c * s^k + h_a * da + 0.5 * h_aa * da^2 = 0` (`s` normalised to `[0, 1]`).
/// When `h_a != 0` and `h_aa != 0` bend the same way against `c`, `da(t)` has a hyperbolic knee
/// at `t0 = |h_a| / sqrt(-2 * h_aa * c)`:
/// - for contact order `1` (chamfer), taking `s(t) = lin * t + (1 - lin) * t^2` with
///   `lin = 2 * |h_a| / (sqrt(h_a^2 - 2 * h_aa * c) + |h_a|)` turns the discriminant into a
///   perfect square `(1 + q t)^2`, removing the knee altogether (and reducing to `t^2` as
///   `h_a -> 0`);
/// - for contact order `2` (round), `s(t) = t` keeps the knee at `t0`, which adaptive span
///   halving resolves locally instead of exhausting uniform doubling, on enclosed faces and
///   on those that are not (a cylinder, a cone) alike, each span measured as the rib's other
///   spans are there; `t0` is kept ([`TangentEndRib::knee`]), for the rib's edge to be cut
///   there where the knee is too sharp for one edge;
/// - because `f_alpha · n_end != 0`, the rib Jacobian is regular at `t = 0`, so span `0` can be
///   certified directly by `span_bound` (falling back to `first_span_bound` if unenclosed).
#[derive(Debug, Clone, Copy)]
struct TransverseStart {
    sigma_lin: f64,
    regular_at_start: bool,
    adaptive: bool,
    /// The knee's `t0` of a round's rib, where it lies inside the rib.
    knee: Option<f64>,
}

impl TransverseStart {
    const NONE: Self = Self {
        sigma_lin: 0.0,
        regular_at_start: false,
        adaptive: false,
        knee: None,
    };
}

/// Detect whether the rib starts at a smooth transverse crossing (`f_alpha · n_end != 0`) and
/// compute the section-parameter linear term and refinement strategy for `order` 1 or 2.
#[allow(clippy::too_many_arguments)]
fn transverse_start(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    section: usize,
    order: u32,
    fil0: Point2,
    end0: Point2,
    d_sigma: f64,
    d_alpha: f64,
) -> Result<TransverseStart> {
    if order != 1 && order != 2 {
        return Ok(TransverseStart::NONE);
    }
    let (Some([fu, fv, fuu, _, fvv]), Some([eu, ev, euu, euv, evv])) = (
        second_derivs(k, fillet, fil0)?,
        second_derivs(k, end, end0)?,
    ) else {
        return Ok(TransverseStart::NONE);
    };
    let (f_sigma, f_alpha, f_ss, f_aa) = if section == 0 {
        (fu, fv, fuu, fvv)
    } else {
        (fv, fu, fvv, fuu)
    };
    let normal = eu.cross(ev);
    let n_len = normal.length();
    if !n_len.is_finite() || n_len <= EFF_ZERO * eu.length() * ev.length() || n_len <= 0.0 {
        return Ok(TransverseStart::NONE);
    }
    let n = normal / n_len;
    let f_a_len = f_alpha.length();
    if !f_a_len.is_finite() || f_a_len <= EFF_ZERO {
        return Ok(TransverseStart::NONE);
    }
    let h_a = f_alpha.dot(n);
    if !h_a.is_finite() || h_a.abs() <= EFF_ZERO_SQRT * f_a_len {
        return Ok(TransverseStart::NONE);
    }
    // Relative second derivative along the rail: (S_aa - E''(u_a, v_a)) · n, where
    // E_u u_a + E_v v_a is the tangential projection of S_alpha onto T_P E.
    let g00 = eu.dot(eu);
    let g01 = eu.dot(ev);
    let g11 = ev.dot(ev);
    let g_det = g00 * g11 - g01 * g01;
    if !g_det.is_finite() || g_det <= EFF_ZERO * g00 * g11 {
        return Ok(TransverseStart::NONE);
    }
    let f_a_tan = f_alpha - n * h_a;
    let ru = eu.dot(f_a_tan);
    let rv = ev.dot(f_a_tan);
    let u_a = (g11 * ru - g01 * rv) / g_det;
    let v_a = (g00 * rv - g01 * ru) / g_det;
    let e_aa = euu * (u_a * u_a) + euv * (2.0 * u_a * v_a) + evv * (v_a * v_a);
    let h_aa = (f_aa - e_aa).dot(n);
    if !h_aa.is_finite() {
        return Ok(TransverseStart::NONE);
    }
    let linear_term = h_a * d_alpha;
    let quad_term = 0.5 * h_aa * d_alpha * d_alpha;
    let curved = quad_term.abs() > EFF_ZERO_SQRT * f_a_len * d_alpha.abs();
    if order == 1 {
        let c1 = f_sigma.dot(n) * d_sigma;
        if !(c1.is_finite() && linear_term * c1 < 0.0 && h_aa * c1 <= 0.0) {
            return Ok(TransverseStart::NONE);
        }
        let a = h_a.abs();
        let prod = -2.0 * h_aa * c1;
        let b = if prod > 0.0 { prod.sqrt() } else { 0.0 };
        let denom = (a * a + b * b).sqrt() + a;
        let sigma_lin = if denom.is_finite() && denom > 0.0 {
            (2.0 * a / denom).clamp(0.0, 1.0)
        } else {
            0.0
        };
        Ok(TransverseStart {
            sigma_lin,
            regular_at_start: true,
            adaptive: curved,
            knee: None,
        })
    } else {
        let c2 = 0.5 * f_ss.dot(n) * d_sigma * d_sigma;
        if !(c2.is_finite() && curved && linear_term * c2 < 0.0 && h_aa * c2 < 0.0) {
            return Ok(TransverseStart::NONE);
        }
        // `c2 t^2 + linear_term a + quad_term a^2 = 0` on the other end's side:
        // `a = A (sqrt(1 + (t / t0)^2) - 1)`, `t0^2 = linear_term^2 / (-4 quad_term c2)`
        let t0 = 0.5 * linear_term.abs() / (-quad_term * c2).sqrt();
        Ok(TransverseStart {
            sigma_lin: 0.0,
            regular_at_start: true,
            adaptive: true,
            knee: (t0 > 0.0 && t0 < 1.0).then_some(t0),
        })
    }
}

/// `sm_TangentEndRibPoint`: the end rib's point at one fillet section, the point of the
/// fillet surface at section parameter `sigma` on the end surface, by Newton on
/// (`alpha`, the end surface's uv) from the guesses. `section` is the fillet surface's
/// section parameter (0 = u, 1 = v), `alpha` the other one. Returns the solution
/// `(alpha, end uv, point)`, or `None` when Newton does not converge in 40 steps or the
/// system is singular.
///
/// Not upstream: with `shift` (a standoff's `lambda(t) n` at this section, [`Standoff`])
/// the point is the fillet surface's point `X` with `X + shift` on the end surface.
#[allow(clippy::too_many_arguments)]
fn tangent_end_rib_point(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    section: usize,
    sigma: f64,
    alpha: f64,
    end_uv: Point2,
    shift: Option<Vec3>,
) -> Result<Option<(f64, Point2, Point3)>> {
    let mut alpha = alpha;
    let mut end_uv = end_uv;
    for iter in 0..40 {
        let fil_uv = if section == 0 {
            Point2::new(sigma, alpha)
        } else {
            Point2::new(alpha, sigma)
        };
        let (f, f_u, f_v) = first_derivs(k, fillet, fil_uv)?;
        let (e, e_u, e_v) = first_derivs(k, end, end_uv)?;
        let r = match shift {
            Some(shift) => f + shift - e,
            None => f - e,
        };
        let a = if section == 0 { f_v } else { f_u }; // d/d alpha
        let eu = -e_u;
        let ev = -e_v;
        let scale = smax(1.0, f.max_dimension());
        if r.length() <= 4.0 * EFF_ZERO * scale && iter > 0 {
            // the rib's point: on both surfaces, or with a standoff the fillet surface's
            return Ok(Some((alpha, end_uv, if shift.is_some() { f } else { e })));
        }
        let det = a.dot(eu.cross(ev));
        if det.abs() <= EFF_ZERO * a.length() * eu.length() * ev.length() {
            return Ok(None);
        }
        let minus_r = -r;
        let d_a = minus_r.dot(eu.cross(ev)) / det;
        let d_eu = a.dot(minus_r.cross(ev)) / det;
        let d_ev = a.dot(eu.cross(minus_r)) / det;
        alpha += d_a;
        end_uv.x += d_eu;
        end_uv.y += d_ev;
    }
    Ok(None)
}

/// Not upstream (#17744): the rib point `(alpha, end uv, x)` of [`tangent_end_rib_point`]
/// at `sigma`, its Newton steps continued until they settle (`geom::krawczyk::newton`), or
/// the point as it is where they do not move it or fail. The residual stop leaves alpha off
/// by the residual over the Jacobian's least singular value, which vanishes toward the
/// tangent end: on a G3 round's rib 4e-5 along the rail, which the certificate sees at the
/// stations. Only a rib on enclosed faces takes it; one on a face not enclosed keeps
/// upstream's point.
///
/// # Errors
///
/// A cancellation.
fn settled_point(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    section: usize,
    sigma: f64,
    (a, e, x): (f64, Point2, Point3),
    shift: Option<Vec3>,
) -> Result<(f64, Point2, Point3)> {
    let settle = |y: [f64; 3]| -> Result<Linearised<3>> {
        let [a, u, v] = y;
        let fil_uv = if section == 0 {
            Point2::new(sigma, a)
        } else {
            Point2::new(a, sigma)
        };
        let (Ok((f, f_u, f_v)), Ok((x, e_u, e_v))) = (
            first_derivs(k, fillet, fil_uv),
            first_derivs(k, end, Point2::new(u, v)),
        ) else {
            return Ok(None);
        };
        let f_a = if section == 0 { f_v } else { f_u };
        let r = match shift {
            Some(shift) => f + shift - x,
            None => f - x,
        };
        let col = |c: Vec3| [c.x, c.y, c.z];
        Ok(Some(([r.x, r.y, r.z], [col(f_a), col(-e_u), col(-e_v)])))
    };
    let start = [a, e.x, e.y];
    Ok(match newton(start, &settle, &inverse_of_columns3)? {
        Some([a1, u, v]) if [a1, u, v] != start => {
            let e1 = Point2::new(u, v);
            let x1 = first_derivs(k, end, e1).ok().map(|(x1, _, _)| x1);
            // (with a standoff the rib's point is the fillet surface's, `shift` back)
            x1.map_or((a, e, x), |x1| {
                (a1, e1, shift.map_or(x1, |shift| x1 - shift))
            })
        }
        _ => (a, e, x),
    })
}

/// A split bevel ending across a smooth seam. At a near touch a trace can run
/// out on the continuation of the rail beyond its face. Instead hold the two
/// rail crossings and solve across the round that runs on past the seam.
/// Prove the resulting crease over its whole length against both rounds.
pub(super) fn split_mitre(
    k: &Kernel,
    [a, b]: [&Surface; 2],
    [p, q]: [Point3; 2],
    second: bool,
    tol: f64,
) -> Result<super::p4::SrfSrfCurves> {
    use crate::blend::blend_corner::proved_trim::{held_in_domain, proved_trim_gap};
    use crate::surface::procedural_blend::NetScope;
    use crate::surface::surface::p4::NoObject;

    let refused = |reason| SolidError::Unsupported {
        operation: "blend::fillet_geom::tangent_end_rib::split_mitre",
        reason,
    };
    let _scope = NetScope::exact(k);
    let (f, e) = if second { (b, a) } else { (a, b) };
    let foot = |s: &Surface, x| {
        let d = s.drop_point::<NoObject>(
            k,
            x,
            &s.natural_uv_domain_with_nurb(k)?,
            &DropPointOptions::default(),
        )?;
        if d.success && d.gap <= tol {
            Ok(d.result_uv)
        } else {
            Err(refused("the split mitre's end is off its round"))
        }
    };
    let (u0, u1) = (foot(f, p)?, foot(f, q)?);
    let (v0, v1) = (foot(e, p)?, foot(e, q)?);
    let xyz = |uv: Point2| Point3::new(uv.x, uv.y, 0.0);
    // As in section_mitre_curve, double the intervals up to the mitre's work limit.
    // The fillet runs along u. Fix v across it, solving for u and both
    // parameters of the other round from the chord between the known ends.
    let mut spans = 8;
    while spans <= 256 {
        k.check_cancelled(OP_RIB)?;
        let mut ts = vec![0.0];
        let mut xs = vec![p];
        let mut us = vec![xyz(u0)];
        let mut vs = vec![xyz(v0)];
        for i in 1..spans {
            let t = f64::from(i) / f64::from(spans);
            let u = u0 + (u1 - u0) * t;
            let v = v0 + (v1 - v0) * t;
            let (alpha, uv, x) = tangent_end_rib_point(k, f, e, 1, u.y, u.x, v, None)?
                .ok_or_else(|| refused("the split mitre has no crossing at a section"))?;
            ts.push(t);
            xs.push(x);
            us.push(Point3::new(alpha, u.y, 0.0));
            vs.push(xyz(uv));
        }
        ts.push(1.0);
        xs.push(q);
        us.push(xyz(u1));
        vs.push(xyz(v1));
        let fit = |points: &[Point3], dim| {
            BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::Uniform,
                dim,
                3,
                points,
                &[],
                None,
                false,
                Some(&ts),
            )
        };
        let curve = Curve::from(fit(&xs, 3)?);
        let mut trims = Vec::new();
        for (s, pts) in [(f, us), (e, vs)] {
            let mut trim = fit(&pts, 2)?;
            held_in_domain(&mut trim, &s.natural_uv_domain_with_nurb(k)?)?;
            let trim = Curve::from(trim);
            let proof = proved_trim_gap(k, s, &trim, &curve, curve.natural_interval(), tol)?;
            if proof.is_none() {
                break;
            }
            trims.push(trim);
        }
        if let Ok([u, v]) = <[Curve; 2]>::try_from(trims) {
            let (u, v) = if second { (v, u) } else { (u, v) };
            return Ok(super::p4::SrfSrfCurves {
                curve_3d: Some(curve),
                uv_curve1: Some(u),
                uv_curve2: Some(v),
            });
        }
        spans *= 2;
    }
    Err(refused("the split mitre is not proved on both rounds"))
}

/// The curves of [`tangent_end_rib`].
#[derive(Debug, Clone)]
pub struct TangentEndRib {
    /// `rp3DCurve`.
    pub curve_3d: BSplineCurve,
    /// `rpFilletUV`: its UV curve on the fillet surface.
    pub fillet_uv: BSplineCurve,
    /// `rpEndUV`: its UV curve on the end surface.
    pub end_uv: BSplineCurve,
    /// Not upstream (#17744): the largest distance, certified span by span, of each curve
    /// from the rib of the surfaces as the kernel evaluates them, at the same parameter (the
    /// 3D curve's point, a UV curve's point on its surface), at most the tolerance. A blend
    /// inside a scope that answers by its net is that net; one evaluated by its definition
    /// is the definition. `None` where the rib makes no claim:
    ///
    /// - a face is not enclosed (a STEP, offset, curve-bounded or in-volume face, a cone or
    ///   cylinder, a face in power-basis form, or a definition of contact order 2): the rib
    ///   is built as upstream builds it, on upstream's points and its spans' midpoints;
    /// - the faces are enclosed, but near the tangent end, `[0, t*]`, the rib is not bounded
    ///   within the tolerance (`t*` where the certificate's graded pieces stop): every other
    ///   part of the rib is certified within the tolerance as for `Some`, the first span is
    ///   compared at its midpoint as upstream, and `[0, t*]` carries no claim.
    ///
    /// With a [`Self::standoff`] the rib is the fillet surface's against the end surface
    /// moved by `lambda(t) n` at section `t` ([`Standoff`]), and the end surface's UV
    /// curve is bounded from that rib's foot on the end surface.
    pub bound: Option<f64>,
    /// Not upstream: the standoff `lambda0` of the end surface from the tangent end the rib
    /// was built with ([`Standoff`]), `None` for the rib of the surfaces as they are.
    pub standoff: Option<f64>,
    /// Not upstream: the curves' parameter where the knee of a round's rib ends, at a
    /// tangent end the end surface crosses at a small angle `theta` (a seam taken as
    /// tangent within the angle tolerance): there the rib is the branch of a hyperbola
    /// through the tangent end, `a = A (sqrt(1 + (t / t0)^2) - 1)`, which leaves the tangent
    /// end along the section and turns onto its asymptote within `t0`, on a radius of the
    /// order of `r theta`. This is `t0` from the tangent end, the parameter where the two
    /// terms balance: the rib's edge is cut there where the turn is too sharp for one edge
    /// (`FilletBrep::end_rib_knees`). `None` for every other rib, and where `t0` lies past
    /// the rib.
    pub knee: Option<f64>,
}

/// Not upstream: the standoff of the end surface at a tangent end whose seam the model
/// holds as a touch.
///
/// Where the end face stands off the rail's face by up to what the model allows between
/// their seam and the end face (a side a hair inside or outside a cylinder's tangent plane,
/// joined along one line at the touch, `docs/booleans.md` §6), the tangent end `P`, where
/// the rail crosses the seam, is on the fillet surface and `lambda0` off the end surface
/// along its normal `n` there. The fillet surface `S` then meets the end surface `E` on a
/// curve that misses `P`: it reaches the rail `sqrt(2 |lambda0| / dk)` along it from `P`,
/// `dk` the faces' relative curvature across the seam, or not at all. No curve from `P` is
/// within the tolerance of it near `P`.
///
/// The rib of such an end is the fillet surface's against the end surface moved to the
/// touch, the move taken off toward the far rail: at the curves' parameter `t` the point
/// `X` of the section `sigma(t)` of `S` with `X + lambda(t) n` on `E`,
/// `lambda(t) = lambda0 (1 - s^q)`, `s` the section parameter normalised to `[0, 1]`
/// (`t`, or `t^2` for an odd contact order) and `q` the contact order. It passes through
/// `P`, where it is a true tangent end, and ends on `S ∩ E` at the far rail; `q` at least
/// the contact order keeps the along offset's law `a ~ s^(k/2)` at `P`. Every point of
/// the rib is within `|lambda(t)| <= |lambda0|` of `E`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Standoff {
    /// The end surface's unit normal at the tangent end's foot.
    pub n: Vec3,
    /// The end surface's foot less the tangent end, along `n`.
    pub lambda0: f64,
    /// `lambda(t) = lambda0 (1 - t^power)`: the contact order, twice it where the section
    /// parameter runs as `t^2`.
    pub power: i32,
}

impl Standoff {
    /// `lambda(t)`.
    fn at(&self, t: f64) -> f64 {
        self.lambda0 * (1.0 - det::powi(t, self.power))
    }

    /// `lambda(t) n`.
    fn shift(&self, t: f64) -> Vec3 {
        self.n * self.at(t)
    }
}

/// The standoff of `end` at `tangent_end` ([`Standoff`]) where it is one the rib is built
/// with: not zero (past what two copies of one point differ by in rounding,
/// [`within_contact_tol`]) and within `standoff_tol`, what the model allows between the
/// seam and the end face. `None` otherwise.
fn standoff_at(
    k: &Kernel,
    end: &Surface,
    order: u32,
    tangent_end: Point3,
    standoff_tol: f64,
) -> Result<Option<Standoff>> {
    // (a NaN allows none)
    if standoff_tol.is_nan() || standoff_tol <= 0.0 {
        return Ok(None);
    }
    let dom = end.natural_uv_domain_with_nurb(k)?;
    let foot = end.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        tangent_end,
        &dom,
        &DropPointOptions::default(),
    )?;
    if !foot.success {
        return Ok(None);
    }
    let (at, e_u, e_v) = first_derivs(k, end, foot.result_uv)?;
    let normal = e_u.cross(e_v);
    let length = normal.length();
    if length.is_nan() || length <= 0.0 {
        return Ok(None);
    }
    let n = normal / length;
    let lambda0 = (at - tangent_end).dot(n);
    let size = smax(at.max_dimension(), tangent_end.max_dimension());
    let odd = order % 2 == 1;
    let Some(power) = i32::try_from(order)
        .ok()
        .and_then(|q| q.checked_mul(if odd { 2 } else { 1 }))
    else {
        return Ok(None);
    };
    let held = !within_contact_tol(lambda0.abs(), 0.0, size)
        && within_contact_tol(lambda0.abs(), standoff_tol, size);
    Ok(held.then_some(Standoff { n, lambda0, power }))
}

/// `sm_TangentEndRib`: the end rib of a fillet at a tangent end, the fillet surface's
/// intersection with the end surface from the tangent end `tangent_end` (on one rail,
/// where the fillet surface touches the end surface) to `other_end` (on the other rail).
///
/// The rib is solved section by section from the tangent end outward, each point exact
/// (`sm_TangentEndRibPoint`), and never marched into the tangent end, where the two
/// surfaces touch. With `s` the section parameter from the tangent end's rail and `a`
/// the along parameter, `a ~ s^(k/2)` there (`order` is `k`,
/// [`section_contact_order`]); the rib is taken in `t` with `s ~ t^2` for odd `k` and
/// `s ~ t` for even `k`, in which `a` is analytic. The three curves (3D, on the fillet
/// surface, on the end surface) interpolate the same exact points in `t`, the stations
/// doubled from 8 to 1024 until each span is certified within `approx_tol` (not upstream,
/// #17744: upstream compares the span's midpoint with the exact point there; the certificate
/// bounds every parameter of the span, `certificate`, and the largest bound is
/// [`TangentEndRib::bound`]; where a face is not enclosed, the span's midpoint is compared
/// as upstream; where only the tangent end's piece `[0, t*]` is not bounded, the first span
/// is compared at its midpoint as upstream, the rest certified, and the rib has no bound).
/// For odd `k` past 1 (the fork's tangency-labs/smlib@cd47efd) the
/// curves have zero speed at the tangent end: their first derivative there is zero
/// (the first two control points coincide) and their second the exact
/// `2 (s1 - s0) dX/ds`, `X` the fillet surface along its section, both interpolated as
/// end conditions; only the spans not certified are halved, from 8 uniform ones. With `reverse` the rib runs from `other_end` to `tangent_end`.
///
/// Not upstream (#10876): with `stop`, the rib is the piece from the tangent end to `stop`, a
/// point of the fillet surface and the end surface between the rails (where the rib passes
/// onto the next cliff face across a tangent seam, `FilletCorner::seam_cap`). `other_end`, on
/// the other rail, then only orients the section (it need not lie on the end surface), and
/// the piece is solved and fitted from the tangent end to `stop` as the whole rib is to
/// `other_end`; with `reverse` it runs from `stop` to the tangent end.
///
/// Not upstream: `standoff_tol` is what the model allows between the tangent end's seam
/// and the end face (the gap its edge check takes, 0 where the end surface is no face's). A
/// rib that no station count certifies, at a tangent end the end surface stands off by a
/// standoff within it, is the rib of that standoff ([`Standoff`]); every other rib is the
/// rib of the surfaces as they are, built as without it.
///
/// # Errors
///
/// `SM_ERR` throughout: [`BlendFailure::RibPointNotDropped`] when the drop of an end or
/// of the stop onto either surface stops without a foot; a [`BlendFailure::Defect`] when an
/// end or the stop lies off either surface, the ends are not on the fillet surface's two
/// rails or lie on one section, the stop is not strictly between the rails on the other
/// rail's side, the rib does not reach its other end, or, for a zero-speed rib, the fillet
/// surface's section leaves the end surface's tangent plane there or an interpolation's
/// second control point leaves its end; [`BlendFailure::TangentEndSingular`] when the end
/// surface is singular at a zero-speed rib's tangent end;
/// [`BlendFailure::RibStationNotSolved`] when a zero-speed rib's midpoint, or a station or a
/// span's midpoint at the last span count tried, has no exact point;
/// [`BlendFailure::RibFitCap`] where a face is not enclosed and no station count gives the
/// rib's midpoints within tolerance; [`BlendFailure::NotCertified`] (#17744)
/// where both faces are enclosed and no station count certifies the rib within tolerance;
/// those of the drops, evaluations and fits.
#[allow(clippy::too_many_arguments)] // one upstream routine
pub fn tangent_end_rib(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    order: u32,
    tangent_end: Point3,
    other_end: Point3,
    stop: Option<Point3>,
    reverse: bool,
    approx_tol: f64,
    standoff_tol: f64,
) -> Result<TangentEndRib> {
    tangent_end_rib_at_seam(
        k,
        fillet,
        end,
        order,
        tangent_end,
        other_end,
        stop,
        reverse,
        approx_tol,
        standoff_tol,
        false,
    )
}

/// Not upstream (#14073): the other end of the fillet surface's section through
/// `tangent_end`, a point of one of its rails: the `other_end` that orients a rib run to a
/// stop (the split end of a bevel at a tangent seam, where the smaller round's rail crosses
/// this round). The rails bound the fillet surface across its sections, so the point is the
/// surface at the far side of the section parameter's interval.
///
/// # Errors
///
/// [`BlendFailure::RibPointNotDropped`] when `tangent_end` does not drop onto the fillet
/// surface; a [`BlendFailure::Defect`] when it lies off the surface, or on no rail (on no
/// side of either parameter's interval, or on a side of both); those of the evaluation.
pub(super) fn section_other_rail_end(
    k: &Kernel,
    fillet: &Surface,
    tangent_end: Point3,
    approx_tol: f64,
) -> Result<Point3> {
    let dom = fillet.natural_uv_domain_with_nurb(k)?;
    let d = fillet.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        tangent_end,
        &dom,
        &DropPointOptions::default(),
    )?;
    if !d.success {
        return Err(not_dropped(RibPoint::TangentEnd, false, approx_tol));
    }
    if d.gap > approx_tol {
        return Err(defect(OP_RIB, END_OFF_FILLET));
    }
    let uv = d.result_uv;
    // the far side of `ivl` where `x` is on one of its sides, as the rib's own test reads it
    let far = |x: f64, ivl: crate::geom::extent1d::Extent1d| {
        let tol = EFF_ZERO_SQRT * smax(1.0, ivl.length());
        if (x - ivl.min()).abs() <= tol {
            Some(ivl.max())
        } else if (x - ivl.max()).abs() <= tol {
            Some(ivl.min())
        } else {
            None
        }
    };
    let across = match (far(uv.x, dom.u_interval()), far(uv.y, dom.v_interval())) {
        (Some(u), None) => Point2::new(u, uv.y),
        (None, Some(v)) => Point2::new(uv.x, v),
        _ => return Err(defect(OP_RIB, TANGENT_END_OFF_ONE_RAIL)),
    };
    fillet.evaluate_point(k, across)
}

/// [`tangent_end_rib`] at a tangent end on a continued seam. The rail's point is on its
/// own support and proved within the seam's tolerance of the end face, so the seam is a
/// touch. Where that point stands off the end surface ([`standoff_at`]: not zero, within
/// what the model allows), the curve of the surfaces as they are misses it and no rib
/// from it is certified (`docs/generic-blend.md` §3.1), so the end is the rib of the
/// standoff, chosen before any rib is built; its trims are proved on both surfaces as
/// they are, within the tolerances, and its failures are returned as they are. Where it
/// does not, the end is the tangent end of [`tangent_end_rib`].
#[allow(clippy::too_many_arguments)] // the same inputs as tangent_end_rib
pub(super) fn tangent_end_rib_at_seam(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    order: u32,
    tangent_end: Point3,
    other_end: Point3,
    stop: Option<Point3>,
    reverse: bool,
    approx_tol: f64,
    standoff_tol: f64,
    continued_seam: bool,
) -> Result<TangentEndRib> {
    // the touch's standoff, from the contact geometry alone (an event, not a retry)
    let touch = if continued_seam {
        standoff_at(k, end, order, tangent_end, standoff_tol)?
    } else {
        None
    };
    if let Some(standoff) = touch {
        let rib = rib_of(
            k,
            fillet,
            end,
            order,
            tangent_end,
            other_end,
            stop,
            reverse,
            approx_tol,
            Some(standoff),
            &core::cell::Cell::new(false),
            true,
        )?;
        prove_rib_trims(
            k,
            &rib,
            [fillet, end],
            [approx_tol, standoff_tol.max(approx_tol)],
        )?;
        return Ok(rib);
    }
    // "Certify geometry" off: the rib sampled, as upstream builds it (its spans' midpoints
    // against the exact points there, no enclosure, no bound), as the fast blends decide their
    // spans by their sampled error. A rib that does not build that way is built as the proofs
    // build it, below, its standoff included
    if k.uncertified() {
        match rib_of(
            k,
            fillet,
            end,
            order,
            tangent_end,
            other_end,
            stop,
            reverse,
            approx_tol,
            None,
            &core::cell::Cell::new(false),
            false,
        ) {
            Ok(rib) => return Ok(rib),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    // whether the rib of the surfaces as they are found no certified rib on enclosed faces:
    // not certified, or its stations stopped where a certified rib was sought
    let not_certified = core::cell::Cell::new(false);
    let plain = rib_of(
        k,
        fillet,
        end,
        order,
        tangent_end,
        other_end,
        stop,
        reverse,
        approx_tol,
        None,
        &not_certified,
        true,
    );
    if !(plain.is_err() && not_certified.get()) {
        return plain;
    }
    let Some(standoff) = standoff_at(k, end, order, tangent_end, standoff_tol)? else {
        return plain;
    };
    rib_of(
        k,
        fillet,
        end,
        order,
        tangent_end,
        other_end,
        stop,
        reverse,
        approx_tol,
        Some(standoff),
        &core::cell::Cell::new(false),
        true,
    )
}

/// Prove each finished trim in its surface's own chart. The rib's solution
/// certificate does not enclose every surface kind, including cones and cylinders.
pub(super) fn prove_rib_trims(
    k: &Kernel,
    rib: &TangentEndRib,
    [fillet, end]: [&Surface; 2],
    [fillet_tol, end_tol]: [f64; 2],
) -> Result<()> {
    let edge = Curve::from(rib.curve_3d.clone());
    let interval = edge.natural_interval();
    for (face, uv, tol) in [
        (fillet, &rib.fillet_uv, fillet_tol),
        (end, &rib.end_uv, end_tol),
    ] {
        let uv = Curve::from(uv.clone());
        let gap = trim_same_parameter_gap_bound_within(
            k,
            face,
            &edge,
            &uv,
            [interval.min(), interval.max()],
            0.0,
            [tol, tol],
            None,
        )?;
        if !gap.is_some_and(|gap| gap <= tol) {
            return Err(SolidError::blend(
                OP_RIB,
                BlendFailure::NotCertified {
                    halvings: 0,
                    stations: rib.curve_3d.number_control_points()?,
                },
            ));
        }
    }
    Ok(())
}

/// [`tangent_end_rib`]'s rib: of the surfaces as they are, or with `standoff` of the end
/// surface moved by it ([`Standoff`]); certified where `enclose` and both faces are enclosed,
/// else built as upstream builds it. `not_certified` is set where the rib fails on
/// enclosed faces without a certified rib ([`tangent_end_rib_with`]).
#[allow(clippy::too_many_arguments)] // one upstream routine
fn rib_of(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    order: u32,
    tangent_end: Point3,
    other_end: Point3,
    stop: Option<Point3>,
    reverse: bool,
    approx_tol: f64,
    standoff: Option<Standoff>,
    not_certified: &core::cell::Cell<bool>,
    enclose: bool,
) -> Result<TangentEndRib> {
    tangent_end_rib_with(
        k,
        fillet,
        end,
        order,
        [tangent_end, other_end],
        stop,
        reverse,
        approx_tol,
        standoff,
        not_certified,
        enclose,
        &|solve, t, alpha, uv| solve(t, alpha, uv),
    )
}

/// The exact rib point at `t` from a guess `(alpha, end uv)`: `(alpha, end uv, point)`, or
/// `None` where its solve stops.
type RibSolve<'a> = dyn Fn(f64, f64, Point2) -> Result<Option<(f64, Point2, Point3)>> + 'a;

/// Interior knots of `fillet` in `param` of multiplicity its degree or more, strictly
/// between `lo` and `hi`: where the net is joined C0.
fn fillet_c0_joints(
    k: &Kernel,
    fillet: &Surface,
    param: SurfParamType,
    lo: f64,
    hi: f64,
    tol: f64,
) -> Result<Vec<f64>> {
    let degree = fillet.degree_with_nurb(k, param)?;
    if degree == 0 {
        return Ok(Vec::new());
    }
    let (knots, multiplicities) = fillet.knots_with_nurb(k, param, None)?;
    let last = knots.len().saturating_sub(1);
    let (a, b) = if lo <= hi { (lo, hi) } else { (hi, lo) };
    let mut out = Vec::new();
    for (i, (&knot, &m)) in knots.iter().zip(&multiplicities).enumerate() {
        if i == 0 || i == last || m < degree {
            continue;
        }
        if knot > a + tol && knot < b - tol {
            out.push(knot);
        }
    }
    out.sort_by(f64::total_cmp);
    out.dedup_by(|x, y| (*x - *y).abs() <= tol);
    Ok(out)
}

/// The rib's curve parameter `t` where the fillet rail reaches `sigma` ([`sigma_at`]).
fn t_at_sigma(sigma: f64, sigma0: f64, sigma1: f64, odd: bool, sigma_lin: f64) -> Option<f64> {
    let d = sigma1 - sigma0;
    if d.abs() <= EFF_ZERO_SQRT * smax(1.0, sigma0.abs()) {
        return None;
    }
    let u = (sigma - sigma0) / d;
    if !u.is_finite() || u <= 0.0 || u >= 1.0 {
        return None;
    }
    let t = if odd {
        if sigma_lin > 0.0 {
            let a = 1.0 - sigma_lin;
            if a.abs() <= EFF_ZERO_SQRT {
                u
            } else {
                let b = sigma_lin;
                let c = -u;
                let disc = b * b - 4.0 * a * c;
                if disc < 0.0 {
                    return None;
                }
                let rt = disc.sqrt();
                [-b + rt, -b - rt]
                    .into_iter()
                    .map(|x| x / (2.0 * a))
                    .find(|t| t.is_finite() && *t > 0.0 && *t < 1.0)?
            }
        } else {
            u.sqrt()
        }
    } else {
        u
    };
    Some(t)
}

/// Uniform stations `j / spans` plus any fillet joint parameters between the rib ends.
fn station_times_with_fillet_joints(
    spans: usize,
    joint_sigmas: &[f64],
    sigma0: f64,
    sigma1: f64,
    odd: bool,
    sigma_lin: f64,
    tol: f64,
) -> Vec<f64> {
    let mut ts: Vec<f64> = (0..=spans)
        .map(|jj| {
            #[allow(clippy::cast_precision_loss)] // at most 1024
            {
                jj as f64 / spans as f64
            }
        })
        .collect();
    for &sigma in joint_sigmas {
        if let Some(t) = t_at_sigma(sigma, sigma0, sigma1, odd, sigma_lin) {
            ts.push(t);
        }
    }
    ts.sort_by(f64::total_cmp);
    ts.dedup_by(|a, b| (*a - *b).abs() <= tol);
    ts
}

/// The rib station whose along-parameter is `joint`, found by bisection on `t` in
/// `(t_lo, t_hi)` from the stations already solved at those ends.
#[allow(clippy::too_many_arguments)]
fn station_on_along_joint(
    k: &Kernel,
    joint: f64,
    t_lo: f64,
    t_hi: f64,
    a_lo: f64,
    e_lo: Point2,
    e_hi: Point2,
    alpha_tol: f64,
    solve: &dyn Fn(f64, f64, Point2) -> Result<Option<(f64, Point2, Point3)>>,
) -> Result<Option<(f64, f64, Point2, Point3)>> {
    let mut lo = t_lo;
    let mut hi = t_hi;
    let mut a_at_lo = a_lo;
    let mut best: Option<(f64, f64, Point2, Point3)> = None;
    for _ in 0..40 {
        k.check_cancelled(OP_RIB)?;
        let t = 0.5 * (lo + hi);
        let w = if t_hi > t_lo {
            (t - t_lo) / (t_hi - t_lo)
        } else {
            0.5
        };
        let guess_a = a_lo + (joint - a_lo) * w;
        let guess_uv = Point2::new(
            e_lo.x + (e_hi.x - e_lo.x) * w,
            e_lo.y + (e_hi.y - e_lo.y) * w,
        );
        let Some((a, e, x)) = solve(t, guess_a, guess_uv)? else {
            return Ok(None);
        };
        best = Some((t, a, e, x));
        if (a - joint).abs() <= alpha_tol {
            return Ok(best);
        }
        if (a - joint) * (a_at_lo - joint) > 0.0 {
            lo = t;
            a_at_lo = a;
        } else {
            hi = t;
        }
    }
    Ok(best.filter(|&(_, a, _, _)| (a - joint).abs() <= alpha_tol))
}

/// Insert a station wherever the solved rib crosses an along-parameter joint of the
/// fillet surface. `false` when a crossing's exact point is not found.
#[allow(clippy::too_many_arguments)]
fn insert_along_joint_stations(
    k: &Kernel,
    joints: &[f64],
    ts: &mut Vec<f64>,
    alphas: &mut Vec<f64>,
    es: &mut Vec<Point2>,
    xs: &mut Vec<Point3>,
    t_tol: f64,
    alpha_tol: f64,
    solve: &dyn Fn(f64, f64, Point2) -> Result<Option<(f64, Point2, Point3)>>,
) -> Result<bool> {
    if joints.is_empty() || ts.len() < 2 {
        return Ok(true);
    }
    let mut extras = Vec::new();
    for &joint in joints {
        let n = ts.len().saturating_sub(1);
        for i in 0..n {
            let (Some(&t0), Some(&t1), Some(&a0), Some(&a1), Some(&e0), Some(&e1)) = (
                ts.get(i),
                ts.get(i + 1),
                alphas.get(i),
                alphas.get(i + 1),
                es.get(i),
                es.get(i + 1),
            ) else {
                return Err(defect(OP_RIB, SPAN_ENDS_GONE));
            };
            if (a0 - joint).abs() <= alpha_tol || (a1 - joint).abs() <= alpha_tol {
                continue;
            }
            if (a0 - joint) * (a1 - joint) > 0.0 {
                continue;
            }
            let Some(station) =
                station_on_along_joint(k, joint, t0, t1, a0, e0, e1, alpha_tol, solve)?
            else {
                return Ok(false);
            };
            extras.push(station);
        }
    }
    if extras.is_empty() {
        return Ok(true);
    }
    let mut rows: Vec<(f64, f64, Point2, Point3, bool)> = ts
        .iter()
        .copied()
        .zip(alphas.iter().copied())
        .zip(es.iter().copied())
        .zip(xs.iter().copied())
        .map(|(((t, a), e), x)| (t, a, e, x, false))
        .collect();
    rows.extend(extras.into_iter().map(|(t, a, e, x)| (t, a, e, x, true)));
    rows.sort_by(|p, q| p.0.total_cmp(&q.0));
    rows.dedup_by(|later, earlier| {
        if (later.0 - earlier.0).abs() <= t_tol {
            if later.4 && !earlier.4 {
                *earlier = *later;
            }
            true
        } else {
            false
        }
    });
    ts.clear();
    alphas.clear();
    es.clear();
    xs.clear();
    for (t, a, e, x, _) in rows {
        ts.push(t);
        alphas.push(a);
        es.push(e);
        xs.push(x);
    }
    Ok(true)
}

/// How [`tangent_end_rib_with`] takes each exact rib point: given the routine's own solve and
/// the point's `(t, alpha, end uv)`.
type RibSolveWith<'a> =
    dyn Fn(&RibSolve<'_>, f64, f64, Point2) -> Result<Option<(f64, Point2, Point3)>> + 'a;

/// [`rib_of`], each of its exact rib points (the stations', the midpoints' and the
/// certificate's) taken through `solve_with`, its faces enclosed for the certificate only with
/// `enclose` (otherwise as upstream builds the rib, on its spans' midpoints), given the routine's own solve and the point's
/// `(t, alpha, end uv)`, and `not_certified` set where, on enclosed faces, no station count
/// certified a rib: [`BlendFailure::NotCertified`], or a station's or a regular rib's
/// midpoint's solve that stopped at the last span count ([`BlendFailure::RibStationNotSolved`]),
/// so [`tangent_end_rib`] tries the rib at a standoff for each as before those stops were
/// named. [`rib_of`] passes the solve on as it is; a test stops chosen
/// solves to reach the refinement's ends.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
fn tangent_end_rib_with(
    k: &Kernel,
    fillet: &Surface,
    end: &Surface,
    order: u32,
    [tangent_end, other_end]: [Point3; 2],
    stop: Option<Point3>,
    reverse: bool,
    approx_tol: f64,
    standoff: Option<Standoff>,
    not_certified: &core::cell::Cell<bool>,
    enclose: bool,
    solve_with: &RibSolveWith<'_>,
) -> Result<TangentEndRib> {
    // both ends on the fillet surface and on the end surface
    let fil_dom = fillet.natural_uv_domain_with_nurb(k)?;
    let end_dom = end.natural_uv_domain_with_nurb(k)?;
    let opts = DropPointOptions::default();
    let mut fil_uv = [Point2::new(0.0, 0.0); 2];
    let mut end_uv = [Point2::new(0.0, 0.0); 2];
    for (kk, p) in [tangent_end, other_end].into_iter().enumerate() {
        let point = if kk == 0 {
            RibPoint::TangentEnd
        } else {
            RibPoint::OtherEnd
        };
        let d =
            fillet.drop_point::<crate::surface::surface::p4::NoObject>(k, p, &fil_dom, &opts)?;
        if !d.success {
            return Err(not_dropped(point, false, approx_tol));
        }
        if d.gap > approx_tol {
            // an end of the rib is off the fillet surface
            return Err(defect(OP_RIB, END_OFF_FILLET));
        }
        // with a stop, the other rail's end orients the section only: it is off the end
        // surface where the rib passes onto the next face before reaching it
        if kk == 1 && stop.is_some() {
            if let Some(f) = fil_uv.get_mut(kk) {
                *f = d.result_uv;
            }
            continue;
        }
        let e = end.drop_point::<crate::surface::surface::p4::NoObject>(k, p, &end_dom, &opts)?;
        if !e.success {
            return Err(not_dropped(point, true, approx_tol));
        }
        if e.gap > approx_tol {
            // an end of the rib is off the end surface
            return Err(defect(OP_RIB, END_OFF_END_SURFACE));
        }
        if let (Some(f), Some(g)) = (fil_uv.get_mut(kk), end_uv.get_mut(kk)) {
            *f = d.result_uv;
            *g = e.result_uv;
        }
    }
    let [fil0, fil1] = fil_uv;
    let [mut end0, mut end1] = end_uv;

    // the section parameter: the rails bound the fillet surface across it, one end on each
    let u_ivl = fil_dom.u_interval();
    let v_ivl = fil_dom.v_interval();
    let tol_u = EFF_ZERO_SQRT * smax(1.0, u_ivl.length());
    let tol_v = EFF_ZERO_SQRT * smax(1.0, v_ivl.length());
    let across = |a: f64, b: f64, ivl: crate::geom::extent1d::Extent1d, tol: f64| {
        ((a - ivl.min()).abs() <= tol && (b - ivl.max()).abs() <= tol)
            || ((a - ivl.max()).abs() <= tol && (b - ivl.min()).abs() <= tol)
    };
    let section = if across(fil0.x, fil1.x, u_ivl, tol_u) {
        0
    } else if across(fil0.y, fil1.y, v_ivl, tol_v) {
        1
    } else {
        // the rib's ends are not on the fillet surface's two rails
        return Err(defect(OP_RIB, ENDS_NOT_ON_RAILS));
    };
    let (sigma0, mut sigma1, alpha0, mut alpha1) = if section == 0 {
        (fil0.x, fil1.x, fil0.y, fil1.y)
    } else {
        (fil0.y, fil1.y, fil0.x, fil1.x)
    };
    // Not upstream (#10876): the piece to `stop`, between the rails on the other rail's side
    let mut last_point = other_end;
    if let Some(stop) = stop {
        let d =
            fillet.drop_point::<crate::surface::surface::p4::NoObject>(k, stop, &fil_dom, &opts)?;
        if !d.success {
            return Err(not_dropped(RibPoint::Stop, false, approx_tol));
        }
        if d.gap > approx_tol {
            return Err(defect(OP_RIB, STOP_OFF_FILLET)); // the rib's stop is off the fillet surface
        }
        let e =
            end.drop_point::<crate::surface::surface::p4::NoObject>(k, stop, &end_dom, &opts)?;
        if !e.success {
            return Err(not_dropped(RibPoint::Stop, true, approx_tol));
        }
        if e.gap > approx_tol {
            return Err(defect(OP_RIB, STOP_OFF_END_SURFACE)); // the rib's stop is off the end surface
        }
        let (sigma_stop, alpha_stop) = if section == 0 {
            (d.result_uv.x, d.result_uv.y)
        } else {
            (d.result_uv.y, d.result_uv.x)
        };
        let tol_sigma = if section == 0 { tol_u } else { tol_v };
        // strictly inside, towards the other rail (a NaN fails)
        let between = (sigma_stop - sigma0) * (sigma1 - sigma0) > 0.0
            && (sigma_stop - sigma0).abs() > tol_sigma
            && (sigma1 - sigma_stop).abs() > tol_sigma
            && (sigma1 - sigma_stop) * (sigma1 - sigma0) > 0.0;
        if !between {
            return Err(defect(OP_RIB, STOP_NOT_BETWEEN_RAILS)); // the rib's stop is not between the rails
        }
        sigma1 = sigma_stop;
        alpha1 = alpha_stop;
        end1 = e.result_uv;
        last_point = stop;
    }
    align_closed_end_uv(
        k,
        end,
        &end_dom,
        &mut end0,
        &mut end1,
        tangent_end,
        last_point,
        approx_tol,
    )?;
    if (alpha1 - alpha0).abs() <= EFF_ZERO_SQRT * smax(1.0, alpha0.abs()) {
        // the rib's ends lie on one section
        return Err(defect(OP_RIB, ENDS_ON_ONE_SECTION));
    }
    let odd = order % 2 == 1;
    // The curves' parameter is t. For an odd order past 1 the rib leaves the tangent end
    // with zero speed in t (a ~ t^k with s ~ t^2): the curves' end conditions there, the
    // first derivative zero and the second 2 (s1 - s0) times the fillet surface's
    // derivative along its section (on the fillet surface's UV: that section direction;
    // on the end surface's: the uv derivative that maps to it, in its tangent plane)
    // (the fork's tangency-labs/smlib@cd47efd).
    let zero_speed = odd && order > 1;

    // the faces as the certificate encloses them (#17744): the surfaces the kernel
    // evaluates; where one is not enclosed, the rib is built as upstream builds it, its
    // spans' midpoints against the exact points there, with no bound
    let faces = match (
        enclose
            .then(|| certificate::Face::of(k, fillet))
            .transpose()?
            .flatten(),
        enclose
            .then(|| certificate::Face::of(k, end))
            .transpose()?
            .flatten(),
    ) {
        (Some(f), Some(e)) => Some((f, e)),
        _ => None,
    };
    let certified = faces.is_some();

    let transverse = if standoff.is_none() && !zero_speed {
        transverse_start(
            k,
            fillet,
            end,
            section,
            order,
            fil0,
            end0,
            sigma1 - sigma0,
            alpha1 - alpha0,
        )?
    } else {
        TransverseStart::NONE
    };
    let sigma_lin = transverse.sigma_lin;
    let sigma_at = |t: f64| {
        let s = if odd {
            if sigma_lin > 0.0 {
                t * (sigma_lin + (1.0 - sigma_lin) * t)
            } else {
                t * t
            }
        } else {
            t
        };
        sigma0 + (sigma1 - sigma0) * s
    };
    let tol_sigma = if section == 0 { tol_u } else { tol_v };
    let (sigma_param, alpha_param) = if section == 0 {
        (SurfParamType::U, SurfParamType::V)
    } else {
        (SurfParamType::V, SurfParamType::U)
    };
    let rail_joint_sigmas = fillet_c0_joints(k, fillet, sigma_param, sigma0, sigma1, tol_sigma)?;
    let alpha_ivl = if section == 0 { v_ivl } else { u_ivl };
    let tol_alpha = if section == 0 { tol_v } else { tol_u };
    let along_joints = fillet_c0_joints(
        k,
        fillet,
        alpha_param,
        alpha_ivl.min(),
        alpha_ivl.max(),
        tol_alpha,
    )?;
    let adaptive = zero_speed || transverse.adaptive;
    let (d2_x, d2_fil, d2_end) = if zero_speed {
        let (_, f_u, f_v) = first_derivs(k, fillet, fil0)?;
        let (_, e_u, e_v) = first_derivs(k, end, end0)?;
        let two_d_sigma = 2.0 * (sigma1 - sigma0);
        let d2_x = (if section == 0 { f_u } else { f_v }) * two_d_sigma;
        let d2_fil = if section == 0 {
            Vec3::new(two_d_sigma, 0.0, 0.0)
        } else {
            Vec3::new(0.0, two_d_sigma, 0.0)
        };
        // E_u u'' + E_v v'' = X'': the normal equations of the end surface's tangent plane
        let a = e_u.dot(e_u);
        let b = e_u.dot(e_v);
        let c = e_v.dot(e_v);
        let det = a * c - b * b;
        if det <= EFF_ZERO * a * c {
            // the end surface is singular at the tangent end: no zero-speed rib is built
            // at a singular point of its parametrization
            return Err(SolidError::blend(
                OP_RIB,
                BlendFailure::TangentEndSingular {
                    u: end0.x,
                    v: end0.y,
                },
            ));
        }
        let r_u = e_u.dot(d2_x);
        let r_v = e_v.dot(d2_x);
        let d2_end = Vec3::new((c * r_u - b * r_v) / det, (a * r_v - b * r_u) / det, 0.0);
        // X'' lies in the end surface's tangent plane: the fillet surface touches it there
        let off_plane = d2_x - e_u * d2_end.x - e_v * d2_end.y;
        if off_plane.length() > EFF_ZERO_SQRT * smax(1.0, d2_x.length()) {
            // the fillet surface's section leaves the end surface's tangent plane at the
            // tangent end
            return Err(defect(OP_RIB, SECTION_OFF_TANGENT_PLANE));
        }
        (d2_x, d2_fil, d2_end)
    } else {
        (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO)
    };
    // One curve through the points at their stations `ts`: in the zero-speed case with
    // those end conditions.
    let interpolate = |pts: &[Point3], ts: &[f64], d2: Vec3| -> Result<BSplineCurve> {
        if zero_speed {
            let mut c = BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::Uniform,
                3,
                3,
                pts,
                &[Vec3::ZERO],
                Some(&[d2]),
                false,
                Some(ts),
            )?;
            // The zero first derivative is the first two control points' coincidence:
            // the interpolation's solve gives the second to rounding, and it is the
            // first.
            if c.number_control_points()? < 2 {
                return Err(defect(OP_RIB, INTERPOLATION_TOO_FEW_POINTS));
            }
            let (cpt0, _) = c.control_point(ControlPointForm::NonRational, 0)?;
            let (cpt1, _) = c.control_point(ControlPointForm::NonRational, 1)?;
            if cpt1.distance(cpt0) > EFF_ZERO_SQRT * smax(1.0, cpt0.max_dimension()) {
                // the zero-speed end's interpolation leaves its end
                return Err(defect(OP_RIB, ZERO_SPEED_END_MOVED));
            }
            c.set_control_point(ControlPointForm::NonRational, 1, cpt0, 1.0)?;
            return Ok(c);
        }
        BSplineCurve::interpolate_points(pts, Some(ts), 3, None, None, false, ParamMethod::Uniform)
    };

    // the exact rib point at t, from a guess; on the other end's side of the tangent end;
    // settled where both faces are enclosed (#17744, [`settled_point`]), upstream's point
    // where a face is not
    // (`<= 0.0` fails the point; a NaN product keeps it, as upstream's test)
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    let on_other_ends_side = |a: f64| !((a - alpha0) * (alpha1 - alpha0) <= 0.0);
    let exact = |t: f64, alpha: f64, uv: Point2| -> Result<Option<(f64, Point2, Point3)>> {
        let sigma = sigma_at(t);
        let shift = standoff.map(|s| s.shift(t));
        let Some(mut point) =
            tangent_end_rib_point(k, fillet, end, section, sigma, alpha, uv, shift)?
        else {
            return Ok(None);
        };
        // Not upstream (T-6526): near a tangent end the fillet surface and the end surface
        // cross in two branches through it, one each side, and from a guess close to the end
        // the solve can take the branch on the tangent end's far side. That point mirrored
        // through the tangent end (in alpha and the end surface's uv) is the guess for the
        // branch towards the other end.
        if !on_other_ends_side(point.0) {
            let (a, e, _) = point;
            let mirrored = (
                2.0 * alpha0 - a,
                Point2::new(2.0 * end0.x - e.x, 2.0 * end0.y - e.y),
            );
            match tangent_end_rib_point(
                k, fillet, end, section, sigma, mirrored.0, mirrored.1, shift,
            )? {
                Some(again) if on_other_ends_side(again.0) => point = again,
                _ => return Ok(None),
            }
        }
        let found = if certified {
            settled_point(k, fillet, end, section, sigma, point, shift)?
        } else {
            point
        };
        Ok(Some(found).filter(|&(a, _, _)| on_other_ends_side(a)))
    };
    let solve = |t: f64, alpha: f64, uv: Point2| solve_with(&exact, t, alpha, uv);
    let rib_newton = |t: f64, y: [f64; 3]| -> Result<Option<[f64; 3]>> {
        let [a, u, v] = y;
        Ok(solve(t, a, Point2::new(u, v))?.map(|(a, e, _)| [a, e.x, e.y]))
    };

    // The stations, and the exact points there. A regular rib's stations are
    // t = j / spans, the spans doubled until the curves are within the tolerance. A
    // zero-speed rib's are refined where they are not: only the spans not certified
    // (#17744; upstream: whose midpoint is off) are halved, at their exact midpoint, so the stations follow the rib's own
    // smoothness in t, the tangent end costing none.
    let mut ts: Vec<f64> = Vec::new();
    let mut alphas: Vec<f64> = Vec::new();
    let mut es: Vec<Point2> = Vec::new();
    let mut xs: Vec<Point3> = Vec::new();
    let max_spans: usize = 1024;
    let t_station_tol = EFF_ZERO_SQRT;
    let mut spans: usize = 8;
    let mut stations = false;
    let mut halvings = 0;
    // a zero-speed rib's midpoint without an exact point ends the refinement (upstream's
    // break), with upstream's failure, not as not certified
    let mut unsolved = false;
    // the station or midpoint whose exact point was last not found
    let mut unsolved_at = f64::NAN;
    // the last span count tried stopped at a station or a span's midpoint without its exact
    // point: no fit was built, or the one built was not measured against the tolerance
    let mut stations_stopped = false;
    while spans <= max_spans {
        if !stations {
            // stations t = j / spans, solved from the tangent end outward
            ts.clear();
            alphas.clear();
            es.clear();
            xs.clear();
            ts.push(0.0);
            alphas.push(alpha0);
            es.push(end0);
            xs.push(tangent_end);
            let target_ts = station_times_with_fillet_joints(
                spans,
                &rail_joint_sigmas,
                sigma0,
                sigma1,
                odd,
                sigma_lin,
                t_station_tol,
            );
            let n = target_ts.len().saturating_sub(1);
            let mut all = true;
            for (idx, &t) in target_ts.iter().enumerate().skip(1) {
                // guess: the chord to the other end first, then the last two points
                // carried on
                let (mut alpha, mut uv) = if idx == 1 {
                    (
                        alpha0 + (alpha1 - alpha0) * t,
                        Point2::new(
                            end0.x + (end1.x - end0.x) * t,
                            end0.y + (end1.y - end0.y) * t,
                        ),
                    )
                } else {
                    let (Some(&a1), Some(&a2), Some(&e1), Some(&e2)) = (
                        alphas.get(idx - 1),
                        alphas.get(idx - 2),
                        es.get(idx - 1),
                        es.get(idx - 2),
                    ) else {
                        return Err(defect(OP_RIB, GUESS_STATIONS_GONE));
                    };
                    (
                        2.0 * a1 - a2,
                        Point2::new(2.0 * e1.x - e2.x, 2.0 * e1.y - e2.y),
                    )
                };
                if idx == n {
                    alpha = alpha1;
                    uv = end1;
                }
                let Some((a, e, x)) = solve(t, alpha, uv)? else {
                    all = false;
                    unsolved_at = t;
                    break;
                };
                ts.push(t);
                alphas.push(a);
                es.push(e);
                xs.push(x);
            }
            if !all {
                stations_stopped = true;
                spans *= 2;
                continue;
            }
            if !insert_along_joint_stations(
                k,
                &along_joints,
                &mut ts,
                &mut alphas,
                &mut es,
                &mut xs,
                t_station_tol,
                tol_alpha,
                &solve,
            )? {
                stations_stopped = true;
                spans *= 2;
                continue;
            }
            stations_stopped = false;
            let n = ts.len().saturating_sub(1);
            spans = n;
            let last = xs
                .get_mut(n)
                .ok_or_else(|| defect(OP_RIB, LAST_STATION_GONE))?;
            if last.distance(last_point) > approx_tol {
                // the rib does not reach its other end
                return Err(defect(OP_RIB, RIB_MISSES_OTHER_END));
            }
            *last = last_point;
            stations = true;
        }

        // the three curves through the exact points
        let mut fil_pts = Vec::new();
        let mut end_pts = Vec::new();
        for ((&t, &a), e) in ts.iter().zip(&alphas).zip(&es) {
            let sig = sigma_at(t);
            fil_pts.push(if section == 0 {
                Point3::new(sig, a, 0.0)
            } else {
                Point3::new(a, sig, 0.0)
            });
            end_pts.push(Point3::new(e.x, e.y, 0.0));
        }
        let mut c3d = interpolate(&xs, &ts, d2_x)?;
        let mut c_fil = interpolate(&fil_pts, &ts, d2_fil)?;
        let mut c_end = interpolate(&end_pts, &ts, d2_end)?;

        // each span's certified bound (#17744); the spans not bounded within the tolerance,
        // with the exact rib point at their midpoint
        let rib = match &faces {
            Some((fillet, end)) => Some(certificate::Rib {
                kernel: k,
                fillet,
                end,
                section,
                sigma0,
                d_sigma: sigma1 - sigma0,
                sigma_lin,
                odd,
                order,
                curves: [
                    NurbsCurve::of(&c3d)?,
                    NurbsCurve::of(&c_fil)?,
                    NurbsCurve::of(&c_end)?,
                ],
                standoff,
                start: core::cell::Cell::new(0),
            }),
            None => None,
        };
        let mut solved = true;
        let mut off: Vec<(usize, f64, Point2, Point3)> = Vec::new();
        let mut bound = 0.0_f64;
        // the tangent end's span certified down to t* only: [0, t*] carries no claim
        let mut open = false;
        for jj in 0..spans {
            if !(adaptive || off.is_empty()) {
                break;
            }
            let (Some(&t0), Some(&t1), Some(&a0), Some(&a1), Some(&e0), Some(&e1)) = (
                ts.get(jj),
                ts.get(jj + 1),
                alphas.get(jj),
                alphas.get(jj + 1),
                es.get(jj),
                es.get(jj + 1),
            ) else {
                return Err(defect(OP_RIB, SPAN_ENDS_GONE));
            };
            let t = 0.5 * (t0 + t1);
            let alpha = 0.5 * (a0 + a1);
            let uv = Point2::new(0.5 * (e0.x + e1.x), 0.5 * (e0.y + e1.y));
            let mut upstream_check = rib.is_none();
            if let Some(rib) = &rib {
                let ends = ((t0, [a0, e0.x, e0.y]), (t1, [a1, e1.x, e1.y]));
                let within = if jj == 0 {
                    let direct = if transverse.regular_at_start {
                        rib.span_bound(&rib_newton, ends.0, ends.1, approx_tol)?
                    } else {
                        certificate::Bound::Unenclosed
                    };
                    match direct {
                        certificate::Bound::Unenclosed => {
                            // the span at the tangent end, on pieces graded toward it
                            rib.first_span_bound(&rib_newton, ends.0 .1, ends.1, approx_tol)?
                        }
                        other => other,
                    }
                } else {
                    rib.span_bound(&rib_newton, ends.0, ends.1, approx_tol)?
                };
                match within {
                    certificate::Bound::Within(d) if d <= approx_tol => {
                        bound = bound.max(d);
                        continue;
                    }
                    // certified down to t* below t1, [0, t*] not bounded: the span is
                    // compared at its midpoint as upstream compares it, and the rib makes
                    // no claim
                    certificate::Bound::Open => {
                        open = true;
                        upstream_check = true;
                    }
                    _ => {}
                }
            }
            let Some((alpha, uv, exact)) = solve(t, alpha, uv)? else {
                solved = false;
                unsolved_at = t;
                break;
            };
            // a face not enclosed, or the tangent end's span open: upstream's check, the
            // span's midpoint against the exact rib point there
            if upstream_check {
                let off_at = |t: f64, exact: Point3| -> Result<bool> {
                    let on_3d = c3d.evaluate_point(t)?;
                    let on_fil_uv = c_fil.evaluate_point(t)?;
                    let on_end_uv = c_end.evaluate_point(t)?;
                    let on_fil = fillet.evaluate_point(k, Point2::new(on_fil_uv.x, on_fil_uv.y))?;
                    let on_end = end.evaluate_point(k, Point2::new(on_end_uv.x, on_end_uv.y))?;
                    // the rib's foot on the end surface: the rib's point, or with a standoff
                    // that point moved by it
                    let foot = standoff.map_or(exact, |s| exact + s.shift(t));
                    Ok(on_3d.distance(exact) > approx_tol
                        || on_fil.distance(exact) > approx_tol
                        || on_end.distance(foot) > approx_tol)
                };
                if !off_at(t, exact)? {
                    // Not upstream: a rib sampled instead of certified ("Certify geometry"
                    // off, `enclose` false) is compared at its span's quarter points too,
                    // a quarter point whose solve stops counting as off, so a rib that leaves
                    // a surface between a station and the midpoint (#17744) is refined
                    let mut sampled_off = false;
                    if !enclose {
                        let mid = |a: Point2, b: Point2| {
                            Point2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y))
                        };
                        for (q, a_guess, uv_guess) in [
                            (0.25, 0.5 * (a0 + alpha), mid(e0, uv)),
                            (0.75, 0.5 * (alpha + a1), mid(uv, e1)),
                        ] {
                            let tq = t0 + q * (t1 - t0);
                            match solve(tq, a_guess, uv_guess)? {
                                Some((_, _, at)) if !off_at(tq, at)? => {}
                                _ => {
                                    sampled_off = true;
                                    break;
                                }
                            }
                        }
                    }
                    if !sampled_off {
                        continue;
                    }
                }
            }
            off.push((jj, alpha, uv, exact));
        }

        if solved && off.is_empty() {
            c_fil.convert_to_2d()?;
            c_end.convert_to_2d()?;
            let ivl = c3d.natural_interval();
            if reverse {
                c3d.reverse_parameterization(&ivl)?;
                c_fil.reverse_parameterization(&ivl)?;
                c_end.reverse_parameterization(&ivl)?;
            }
            // the knee's end in the curves' parameter: the stations' `t`, from the other
            // end where the rib is reversed
            let knee = transverse.knee.map(|t0| {
                if reverse {
                    ivl.min() + ivl.max() - t0
                } else {
                    t0
                }
            });
            return Ok(TangentEndRib {
                curve_3d: c3d,
                fillet_uv: c_fil,
                end_uv: c_end,
                bound: (rib.is_some() && !open).then_some(bound),
                standoff: standoff.map(|s| s.lambda0),
                knee,
            });
        }

        if !adaptive {
            // a midpoint whose solve stopped leaves this count's fit unmeasured; the next
            // count retries, and past the cap it is reported as the stopped solve
            stations_stopped = !solved;
            // (only a fit the loop attempts counts: none past `max_spans`)
            if spans < max_spans {
                halvings += spans;
            }
            spans *= 2;
            stations = false;
            continue;
        }

        // adaptive refinement (zero-speed ribs and transverse curved crossings): each span off
        // the rib halved at its exact midpoint
        if !solved {
            if zero_speed {
                unsolved = true;
            } else {
                stations_stopped = true;
            }
            break;
        }
        let can_split = off.iter().all(|&(jj, ..)| {
            matches!(
                (ts.get(jj), ts.get(jj + 1)),
                (Some(&t0), Some(&t1)) if t0 < 0.5 * (t0 + t1) && 0.5 * (t0 + t1) < t1
            )
        });
        if !can_split {
            break;
        }
        for &(jj, alpha, uv, exact) in off.iter().rev() {
            let at = jj + 1;
            let (Some(&t0), Some(&t1)) = (ts.get(at - 1), ts.get(at)) else {
                return Err(defect(OP_RIB, SPAN_ENDS_GONE));
            };
            ts.insert(at, 0.5 * (t0 + t1));
            alphas.insert(at, alpha);
            es.insert(at, uv);
            xs.insert(at, exact);
        }
        halvings += off.len();
        spans += off.len();
    }

    // a station's or a midpoint's solve that stopped, at the last span count tried, left no
    // fit measured
    // on enclosed faces, every failure here but a zero-speed rib's stopped midpoint is one
    // with no certified rib
    not_certified.set(faces.is_some() && !unsolved);
    let unsolved = unsolved || stations_stopped;
    // no station count certifies the rib within the tolerance (#17744); upstream's check:
    // no stations give the rib within tolerance
    if faces.is_some() && !unsolved {
        return Err(SolidError::blend(
            OP_RIB,
            BlendFailure::NotCertified {
                halvings,
                stations: ts.len(),
            },
        ));
    }
    // a station (or a zero-speed rib's midpoint) whose solve stopped; else no station count
    // gives the rib within the tolerance
    Err(SolidError::blend(
        OP_RIB,
        if unsolved {
            BlendFailure::RibStationNotSolved { t: unsolved_at }
        } else {
            BlendFailure::RibFitCap {
                stations: ts.len(),
                halvings,
            }
        },
    ))
}

/// Aligns a rib endpoint sitting on the seam of a closed `end` surface with the
/// seam boundary nearest the other endpoint, keeping the rib's UV path inside
/// `end_dom` without wrapping across the full period.
#[allow(clippy::too_many_arguments)]
fn align_closed_end_uv(
    k: &Kernel,
    end: &Surface,
    end_dom: &Extent2d,
    end0: &mut Point2,
    end1: &mut Point2,
    p0: Point3,
    p1: Point3,
    approx_tol: f64,
) -> Result<()> {
    for (param, is_u) in [(SurfParamType::U, true), (SurfParamType::V, false)] {
        let (closed, _) = end.is_closed(k, end_dom, param, Some(approx_tol), false)?;
        if !closed {
            continue;
        }
        let ivl = if is_u {
            end_dom.u_interval()
        } else {
            end_dom.v_interval()
        };
        let period = ivl.length();
        if !(period.is_finite() && period > 0.0) {
            continue;
        }
        let lo = ivl.min();
        let hi = ivl.max();
        let seam_tol = EFF_ZERO_SQRT * smax(1.0, period);
        let half = 0.5 * period;

        let get = |uv: Point2| if is_u { uv.x } else { uv.y };
        let with_coord = |uv: Point2, coord: f64| {
            if is_u {
                Point2::new(coord, uv.y)
            } else {
                Point2::new(uv.x, coord)
            }
        };

        let c0 = get(*end0);
        let c1 = get(*end1);
        if (c0 - lo).abs() <= seam_tol && c1 - lo > half {
            let twin = with_coord(*end0, hi);
            if end.evaluate_point(k, twin)?.distance(p0) <= approx_tol {
                *end0 = twin;
                continue;
            }
        }
        if (c0 - hi).abs() <= seam_tol && hi - c1 > half {
            let twin = with_coord(*end0, lo);
            if end.evaluate_point(k, twin)?.distance(p0) <= approx_tol {
                *end0 = twin;
                continue;
            }
        }
        if (c1 - lo).abs() <= seam_tol && c0 - lo > half {
            let twin = with_coord(*end1, hi);
            if end.evaluate_point(k, twin)?.distance(p1) <= approx_tol {
                *end1 = twin;
                continue;
            }
        }
        if (c1 - hi).abs() <= seam_tol && hi - c0 > half {
            let twin = with_coord(*end1, lo);
            if end.evaluate_point(k, twin)?.distance(p1) <= approx_tol {
                *end1 = twin;
            }
        }
    }
    Ok(())
}

/// The drop of the rib's `point` onto the fillet surface (or, `onto_end`, the end surface)
/// that stopped without a foot within `tolerance` ([`BlendFailure::RibPointNotDropped`]).
#[track_caller]
fn not_dropped(point: RibPoint, onto_end: bool, tolerance: f64) -> SolidError {
    SolidError::blend(
        OP_RIB,
        BlendFailure::RibPointNotDropped {
            point,
            onto_end,
            tolerance,
        },
    )
}

/// A defect ([`BlendFailure::Defect`]) with the status `SM_ERR` of the `SER` it replaces.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// A defect ([`BlendFailure::Defect`]) of an object the kernel built and that is not
/// there, with the status `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn broken_link(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

// Why each step that fails here is the kernel's fault (`BlendFailure::Defect`).

/// Why a solver has no surface generator ([`section_contact_order`]).
const NO_SURFACE_GENERATOR: &str = "the fillet's solver has no surface generator, though the \
     solver traced the fillet surface with it";
/// Why a generator's contact order is not known ([`section_contact_order`]).
const GENERATOR_WITHOUT_ORDER: &str = "the fillet's surface generator is neither linear nor \
     circular, though a G^n section's order is taken by its own routine and the kernel builds \
     no other generator";
/// Why the tangent end is on no rail ([`gn_section_contact_order`]).
const TANGENT_END_ON_NO_RAIL: &str = "the tangent end does not drop onto either rail of the \
     G^n fillet within its tolerance, though the corner placed it at a rail's end";
/// Why the tangent end is not on exactly one rail ([`section_other_rail_end`]).
const TANGENT_END_OFF_ONE_RAIL: &str = "the tangent end lies on neither rail of the fillet \
     surface or at a corner of its domain, though the corner placed it where one rail crosses \
     the side edge";
/// Why a contact order does not fit 32 bits ([`gn_section_contact_order`]).
const ORDER_PAST_U32: &str = "the G^n section's contact order does not fit 32 bits, though it \
     is its order of continuity plus one or two";
/// Why an evaluation has no first derivatives (`first_derivs`).
const NO_FIRST_DERIVATIVES: &str = "the surface's evaluation succeeded but returned no point or \
     first derivative, which it returns for every order asked";
/// Why an end of the rib is off the fillet surface.
const END_OFF_FILLET: &str = "an end of the rib lies farther than the tolerance from the fillet \
     surface, though the corner placed both ends at the ends of the fillet's rails, on that \
     surface";
/// Why an end of the rib is off the end surface.
const END_OFF_END_SURFACE: &str = "an end of the rib lies farther than the tolerance from the \
     end surface, though the corner placed both ends where the fillet's rails meet the end \
     face";
/// Why the rib's ends are not on the rails.
const ENDS_NOT_ON_RAILS: &str = "the rib's ends do not lie on the fillet surface's two rails, \
     its boundaries across a section parameter, though they are the rails' own ends";
/// Why the rib's stop is off the fillet surface.
const STOP_OFF_FILLET: &str = "the rib's stop lies farther than the tolerance from the fillet \
     surface, though the kernel computed it on that surface (the rollover's seam end)";
/// Why the rib's stop is off the end surface.
const STOP_OFF_END_SURFACE: &str = "the rib's stop lies farther than the tolerance from the end \
     surface, though it lies on the end face's seam line by construction";
/// Why the rib's stop is not between the rails.
const STOP_NOT_BETWEEN_RAILS: &str = "the rib's stop is not strictly between the rails on the \
     other rail's side, though the kernel computed it where the rib crosses a tangent seam \
     between the two rails";
/// Why the rib's ends lie on one section.
const ENDS_ON_ONE_SECTION: &str = "the rib's two ends lie on one section of the fillet surface, \
     though at a tangent end the rib leaves along the rail (a ~ s^(k/2)), so its other end \
     lies past that section";
/// Why the section leaves the end surface's tangent plane.
const SECTION_OFF_TANGENT_PLANE: &str = "the fillet surface's section leaves the end surface's \
     tangent plane at the tangent end, though the corner marks an end tangent only where the \
     fillet surface touches the end face";
/// Why an interpolation has fewer than two control points.
const INTERPOLATION_TOO_FEW_POINTS: &str = "the zero-speed interpolation has fewer than two \
     control points, though it interpolates at least nine stations";
/// Why a zero-speed interpolation's second control point leaves its end.
const ZERO_SPEED_END_MOVED: &str = "the zero-speed interpolation's second control point is off \
     its first, though its zero first derivative at the tangent end puts them together";
/// Why the guesses' stations are not there.
const GUESS_STATIONS_GONE: &str = "the last two solved stations are not there, though the \
     loop solves each station after the two before it";
/// Why the last station is not there.
const LAST_STATION_GONE: &str = "the rib's last station is not there, though every station was \
     just solved";
/// Why the rib does not reach its other end.
const RIB_MISSES_OTHER_END: &str = "the rib's exact point at its other end's section lies \
     farther than the tolerance from that end, though the end lies on both surfaces at that \
     section and seeds the solve there";
/// Why a span's ends are not there.
const SPAN_ENDS_GONE: &str = "a span's end stations are not there, though the spans are taken \
     between consecutive stations of the list";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::blend::BlendFailure;
    use crate::error::SM_ERR_NULL_POINTER;
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };

    /// A solver without a surface generator has no contact order: a defect with its
    /// reason, that keeps the bare `Upstream`'s status (#13790, #15034).
    #[test]
    fn a_solver_without_surface_generator_has_no_contact_order() {
        let solver = FilletSolver::new(1e-5, 1e-3, 0.017);
        let e = section_contact_order(&solver).unwrap_err();
        assert_eq!(e.operation(), OP_ORDER);
        assert_eq!(
            (e.blend_failure(), e.upstream_status()),
            (
                Some(&BlendFailure::Defect {
                    why: NO_SURFACE_GENERATOR
                }),
                Some(SM_ERR_NULL_POINTER)
            )
        );
    }

    /// The fillet surface `S(u, v) = (2v − 1, u, 0)` (its section along u, its rails at
    /// u = 0 and 1) and an end surface `E(u, v) = (u − 1/2 + b(u), u, 2v − 1)` that holds the
    /// rib `x = y − 1/2 + b(y)`: `b` is one cubic B-spline of height `bump` on
    /// `[0.38, 0.42]`, between the station t = 3/8 and its span's midpoint 7/16, zero at
    /// every station and midpoint of 8 spans.
    fn bumped_rib_surfaces(bump: f64) -> (Surface, Surface) {
        bumped_rib_surfaces_at(bump, 0.38)
    }

    /// [`bumped_rib_surfaces`] with the bump on `[from, from + 0.04]`.
    fn bumped_rib_surfaces_at(bump: f64, from: f64) -> (Surface, Surface) {
        let p = Point3::new;
        let fillet = BSplineSurface::create_bilinear_surface(
            p(-1.0, 0.0, 0.0),
            p(-1.0, 1.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 1.0, 0.0),
        )
        .unwrap();
        let knots = [
            0.0,
            0.25,
            from,
            from + 0.01,
            from + 0.02,
            from + 0.03,
            from + 0.04,
            0.5,
            0.75,
            1.0,
        ];
        let mult = [4, 1, 1, 1, 1, 1, 1, 1, 1, 4];
        let full: Vec<f64> = knots
            .iter()
            .zip(mult)
            .flat_map(|(&x, m)| std::iter::repeat_n(x, m))
            .collect();
        let mut pts = Vec::new();
        for i in 0..full.len() - 4 {
            // the Greville abscissa: y = u exactly, and x = y − 1/2 off the bump
            let y = (full[i + 1] + full[i + 2] + full[i + 3]) / 3.0;
            let x = y - 0.5 + if i == 5 { bump } else { 0.0 };
            pts.push(p(x, y, -1.0));
            pts.push(p(x, y, 1.0));
        }
        let end = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &mult,
            v_multiplicities: &[2, 2],
            u_knots: &knots,
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        (Surface::from(fillet), Surface::from(end))
    }

    /// A rib that passes every span's midpoint but leaves the end surface between the
    /// stations (#17744): the bump of 1e-3 on the end surface lies between a station and
    /// the next midpoint of 8 spans. On `main` it is returned 4.7e-4 off the end surface;
    /// the certificate refines it until it follows the bump, its three curves within its
    /// bound and the bound within the tolerance.
    #[test]
    fn a_rib_off_the_end_surface_between_its_stations_is_refined() {
        let k = Kernel::default();
        let tol = 1e-5;
        let (fillet, end) = bumped_rib_surfaces(1e-3);
        let rib = tangent_end_rib(
            &k,
            &fillet,
            &end,
            2,
            Point3::new(-0.5, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            None,
            false,
            tol,
            0.0,
        )
        .unwrap();
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(
            worst <= tol,
            "the rib is {worst:e} off a surface (tolerance {tol:e})"
        );
        let bound = rib.bound.unwrap();
        assert!(bound <= tol, "{bound:e}");
        assert!(worst <= bound + 1e-12, "{worst:e} > {bound:e}");
        let same = same_parameter_off(&k, &rib, &fillet, &end, &|t| on_bumped_rib(&k, &end, t));
        assert!(same <= bound + 1e-12, "{same:e} > {bound:e}");
    }

    /// "Certify geometry" off: the same rib is sampled, not certified (no bound), and its
    /// quarter-point samples refine it past the bump that its midpoints miss: its curves are
    /// within the tolerance of both surfaces at 1001 parameters. Sampled at the midpoints
    /// alone (upstream's check, the certified kernel's on faces it cannot enclose), it is
    /// returned 4.7e-4 off the end surface.
    #[test]
    fn a_fast_rib_off_the_end_surface_between_its_stations_is_refined_by_its_samples() {
        let k = Kernel {
            certify_geometry: false,
            ..Kernel::default()
        };
        let tol = 1e-5;
        let (fillet, end) = bumped_rib_surfaces(1e-3);
        let rib = tangent_end_rib(
            &k,
            &fillet,
            &end,
            2,
            Point3::new(-0.5, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            None,
            false,
            tol,
            0.0,
        )
        .unwrap();
        assert_eq!(rib.bound, None);
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(
            worst <= tol,
            "the rib is {worst:e} off a surface (tolerance {tol:e})"
        );
        let same = same_parameter_off(&k, &rib, &fillet, &end, &|t| on_bumped_rib(&k, &end, t));
        assert!(same <= tol, "{same:e} > {tol:e}");
        // the certified kernel's rib of the same surfaces is the certified one, bounded
        let certified = tangent_end_rib(
            &Kernel::default(),
            &fillet,
            &end,
            2,
            Point3::new(-0.5, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            None,
            false,
            tol,
            0.0,
        )
        .unwrap();
        assert!(certified.bound.is_some_and(|b| b <= tol));
    }

    /// The bumped surfaces' rib point at `t`: the section is `y = t` (the fillet surface's
    /// u), on the end surface at `(t, 1/2)` (its `y` is `u`, its `z` is `2v − 1`).
    fn on_bumped_rib(k: &Kernel, end: &Surface, t: f64) -> Point3 {
        end.evaluate_point(k, Point2::new(t, 0.5)).unwrap()
    }

    /// The farthest each of the rib's curves is from the rib point `exact(t)` at the same
    /// parameter, at 1001 parameters: the 3D curve's point, and each UV curve's point on its
    /// surface. The bound claims this distance.
    fn same_parameter_off(
        k: &Kernel,
        rib: &TangentEndRib,
        fillet: &Surface,
        end: &Surface,
        exact: &dyn Fn(f64) -> Point3,
    ) -> f64 {
        let ivl = rib.curve_3d.natural_interval();
        let on = |c: &BSplineCurve, s: &Surface, t: f64| {
            let p = c.evaluate_point(t).unwrap();
            s.evaluate_point(k, Point2::new(p.x, p.y)).unwrap()
        };
        let mut worst: f64 = 0.0;
        for i in 0..=1000 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 1000.0;
            let x = exact(t);
            for y in [
                rib.curve_3d.evaluate_point(t).unwrap(),
                on(&rib.fillet_uv, fillet, t),
                on(&rib.end_uv, end, t),
            ] {
                worst = worst.max(y.distance(x));
            }
        }
        worst
    }

    /// [`same_parameter_off`] at the parameters `2^-k` of the way from the rib's start,
    /// `k = 1..=48`: toward its tangent end, below where its graded pieces stop.
    fn near_end_off(
        k: &Kernel,
        rib: &TangentEndRib,
        fillet: &Surface,
        end: &Surface,
        exact: &dyn Fn(f64) -> Point3,
    ) -> f64 {
        let ivl = rib.curve_3d.natural_interval();
        let on = |c: &BSplineCurve, s: &Surface, t: f64| {
            let p = c.evaluate_point(t).unwrap();
            s.evaluate_point(k, Point2::new(p.x, p.y)).unwrap()
        };
        let mut worst: f64 = 0.0;
        for i in 1..=48 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * det::powi(0.5_f64, i);
            let x = exact(t);
            for y in [
                rib.curve_3d.evaluate_point(t).unwrap(),
                on(&rib.fillet_uv, fillet, t),
                on(&rib.end_uv, end, t),
            ] {
                worst = worst.max(y.distance(x));
            }
        }
        worst
    }

    /// The farthest the rib's curves are from the surfaces, at 1001 parameters: the 3D
    /// curve from either surface, the fillet UV curve's point from the end surface, the end
    /// UV curve's point from the fillet surface. Each is at most the curve's distance from
    /// the rib point at the same parameter, which lies on both.
    fn farthest_off(k: &Kernel, rib: &TangentEndRib, fillet: &Surface, end: &Surface) -> f64 {
        let opts = DropPointOptions::default();
        let ivl = rib.curve_3d.natural_interval();
        let on = |c: &BSplineCurve, s: &Surface, t: f64| {
            let p = c.evaluate_point(t).unwrap();
            s.evaluate_point(k, Point2::new(p.x, p.y)).unwrap()
        };
        let mut worst: f64 = 0.0;
        for i in 0..=1000 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 1000.0;
            let x = rib.curve_3d.evaluate_point(t).unwrap();
            let points = [
                (x, fillet),
                (x, end),
                (on(&rib.fillet_uv, fillet, t), end),
                (on(&rib.end_uv, end, t), fillet),
            ];
            for (x, s) in points {
                let dom = s.natural_uv_domain_with_nurb(k).unwrap();
                let d = s
                    .drop_point::<crate::surface::surface::p4::NoObject>(k, x, &dom, &opts)
                    .unwrap();
                assert!(d.success);
                worst = worst.max(d.gap);
            }
        }
        worst
    }

    /// A face the certificate does not enclose (#17744): the clean rib's fillet plane as an
    /// offset surface (0.1 off, the plane `z = c`), the rib the line `x = y − 1/2` there.
    /// It is built as `main` builds it, on its spans' midpoints, and claims no bound.
    #[test]
    fn a_rib_on_a_face_not_enclosed_is_built_without_a_bound() {
        let k = Kernel::default();
        let (plane, end) = bumped_rib_surfaces(0.0);
        let fillet = Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(
                &k,
                0.1,
                plane,
                true,
                crate::surface::offset_surface::SS_UNKNOWN,
            )
            .unwrap(),
        );
        let c = fillet.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap().z;
        let (p, q) = (Point3::new(-0.5, 0.0, c), Point3::new(0.5, 1.0, c));
        let tol = 1e-5;
        let rib = tangent_end_rib(&k, &fillet, &end, 2, p, q, None, false, tol, 0.0).unwrap();
        assert_eq!(rib.bound, None);
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(worst <= tol, "{worst:e}");
    }

    /// A rib on a face the certificate does not enclose (the offset of the flat fillet) to
    /// the end surface bumped on `[0.42, 0.46]`, over the midpoint 7/16 of 8 spans, asked
    /// within 1e-9: the cubic through 1024 stations still
    /// misses the bump's third-derivative jumps by more at a span's midpoint, so no station
    /// count fits it. Not within the tolerance, with its stations and halvings, keeping
    /// upstream's `SM_ERR`.
    /// A regular rib on a face not enclosed (the offset of the flat fillet; the rib is a
    /// line, which any count fits) whose first station stops at every span count up to 512,
    /// so each moves on to the next, and whose first midpoint stops at 1024 spans, the cap,
    /// after all its stations solved: the fit built there is never measured. The stopped
    /// midpoint is reported at its t = 1/2048, keeping upstream's `SM_ERR`, not as a fit past
    /// its cap.
    #[test]
    fn a_rib_whose_last_midpoint_solve_stops_names_the_midpoint() {
        let k = Kernel::default();
        let (plane, end) = bumped_rib_surfaces(0.0);
        let fillet = Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(
                &k,
                0.1,
                plane,
                true,
                crate::surface::offset_surface::SS_UNKNOWN,
            )
            .unwrap(),
        );
        let c = fillet.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap().z;
        let (p, q) = (Point3::new(-0.5, 0.0, c), Point3::new(0.5, 1.0, c));
        // the first station of 1024 spans is the first solve let through; after it, only the
        // first midpoint, 1/2048, stops
        let at_cap = std::cell::Cell::new(false);
        let stopping = |solve: &RibSolve<'_>, t: f64, alpha: f64, uv: Point2| {
            if t == 1.0 / 1024.0 {
                at_cap.set(true);
            }
            if !at_cap.get() || t == 1.0 / 2048.0 {
                return Ok(None);
            }
            solve(t, alpha, uv)
        };
        let err = tangent_end_rib_with(
            &k,
            &fillet,
            &end,
            2,
            [p, q],
            None,
            false,
            1e-6,
            None,
            &core::cell::Cell::new(false),
            true,
            &stopping,
        )
        .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::RibStationNotSolved { t: 1.0 / 2048.0 }),
            "{err:?}"
        );
        assert!(!matches!(
            err.blend_failure(),
            Some(BlendFailure::RibFitCap { .. })
        ));
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR));
        // the same rib through the routine's own solve builds
        assert!(tangent_end_rib(&k, &fillet, &end, 2, p, q, None, false, 1e-6, 0.0).is_ok());
    }

    #[test]
    fn a_rib_on_a_face_not_enclosed_that_no_station_count_fits_names_the_cap() {
        let k = Kernel::default();
        let (plane, end) = bumped_rib_surfaces_at(1e-3, 0.42);
        let fillet = Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(
                &k,
                0.1,
                plane,
                true,
                crate::surface::offset_surface::SS_UNKNOWN,
            )
            .unwrap(),
        );
        let c = fillet.evaluate_point(&k, Point2::new(0.5, 0.5)).unwrap().z;
        let (p, q) = (Point3::new(-0.5, 0.0, c), Point3::new(0.5, 1.0, c));
        let err = tangent_end_rib(&k, &fillet, &end, 2, p, q, None, false, 1e-9, 0.0).unwrap_err();
        assert!(
            matches!(err.blend_failure(), Some(BlendFailure::RibFitCap { .. })),
            "{err:?}"
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::NotWithinTolerance);
        assert!(!err.is_defect() && !err.is_refusal());
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// An end surface that is the fillet surface itself: both ends lie on both, but at every
    /// station the rib point's Newton system is singular (the end surface's tangent plane
    /// holds the fillet's along direction), so no span count gets its stations and no fit is
    /// built. The stopped solve is reported at the last station tried (t = 1/1024 of the cap's
    /// span count), not as a fit past its cap or not certified, keeping upstream's `SM_ERR`.
    #[test]
    fn a_rib_whose_stations_never_solve_names_the_stopped_station() {
        let k = Kernel::default();
        let (fillet, _) = bumped_rib_surfaces(0.0);
        let end = fillet.clone();
        let err = tangent_end_rib(
            &k,
            &fillet,
            &end,
            2,
            Point3::new(-0.5, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            None,
            false,
            1e-6,
            0.0,
        )
        .unwrap_err();
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::RibStationNotSolved { t: 1.0 / 1024.0 }),
            "{err:?}"
        );
        assert!(err.is_defect() && !err.is_refusal());
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// A zero-speed rib (contact order 3) whose end surface is singular at the tangent end:
    /// `E(u, v) = (u − 1/2, u, (2v − 1) u)` collapses its row u = 0 to the tangent end, so its
    /// derivatives there span no plane. No zero-speed rib is built at a singular point: a
    /// construction not built, named with the end surface's parameters there, keeping
    /// upstream's `SM_ERR`.
    #[test]
    fn a_zero_speed_rib_at_a_singular_end_surface_is_not_built() {
        let k = Kernel::default();
        let p = Point3::new;
        let (fillet, _) = bumped_rib_surfaces(0.0);
        let end = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(-0.5, 0.0, 0.0),
                p(0.5, 1.0, -1.0),
                p(-0.5, 0.0, 0.0),
                p(0.5, 1.0, 1.0),
            )
            .unwrap(),
        );
        let err = tangent_end_rib(
            &k,
            &fillet,
            &end,
            3,
            p(-0.5, 0.0, 0.0),
            p(0.5, 1.0, 0.0),
            None,
            false,
            1e-6,
            0.0,
        )
        .unwrap_err();
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::TangentEndSingular { u, .. }) if *u == 0.0
            ),
            "{err:?}"
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::Unsupported);
        assert!(!err.is_defect() && !err.is_refusal());
        assert_eq!(err.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// The same surfaces without the bump: the rib is the line `x = y − 1/2` on `z = 0`. It
    /// is certified, the tangent end's span included ([`certificate`]'s graded pieces and
    /// its bound near the end), with a stored bound within the tolerance that holds the
    /// sampled distances (the rib lies on both surfaces, so a curve point's distance from
    /// one is at most its distance from the rib point; 1e-12 for the projection's rounding).
    #[test]
    fn a_rib_on_its_surfaces_is_certified_within_the_tolerance() {
        let k = Kernel::default();
        let tol = 1e-5;
        let (fillet, end) = bumped_rib_surfaces(0.0);
        let rib = tangent_end_rib(
            &k,
            &fillet,
            &end,
            2,
            Point3::new(-0.5, 0.0, 0.0),
            Point3::new(0.5, 1.0, 0.0),
            None,
            false,
            tol,
            0.0,
        )
        .unwrap();
        let bound = rib.bound.unwrap();
        assert!(bound <= tol, "{bound:e}");
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(worst <= bound + 1e-12, "{worst:e} > {bound:e}");
        let same = same_parameter_off(&k, &rib, &fillet, &end, &|t| on_bumped_rib(&k, &end, t));
        assert!(same <= bound + 1e-12, "{same:e} > {bound:e}");
    }

    /// A quarter cylinder of radius `r` round the y axis lifted by `r`, its section along u
    /// (the rail u = 0 the line `x = z = 0`, u = 1 the line `x = z = r`), and an end surface
    /// `z = (x² / 2 + 2 y²) / (2 r)`, biquadratic, that touches it at the origin with a
    /// curvature across the section half the cylinder's: a true tangent end of contact
    /// order 2, the rib `y ≈ x / 2` from it. Returned with the rib's other end.
    fn tangent_end_surfaces(r: f64) -> (Surface, Surface, Point3) {
        let p = Point3::new;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let (y0, y1) = (-r, r);
        let mut pts = Vec::new();
        for q in [p(0.0, 0.0, 0.0), p(r, 0.0, 0.0), p(r, 0.0, r)] {
            pts.push(p(q.x, y0, q.z));
            pts.push(p(q.x, y1, q.z));
        }
        let fillet = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, 1.0, w, w, 1.0, 1.0]),
            uv_domain: None,
        })
        .unwrap();
        // z = c x² + b y² over x in [−r/4, 5r/4], y in [−r, r]: a quadratic's Bernstein
        // coefficients on [x0, x0 + h] are c x0², c x0 (x0 + h), c (x0 + h)²
        let (c, b) = (1.0 / (4.0 * r), 1.0 / r);
        let bern =
            |k: f64, x0: f64, h: f64| [k * x0 * x0, k * x0 * (x0 + h), k * (x0 + h) * (x0 + h)];
        let (x0, hx, hy) = (-0.25 * r, 1.5 * r, 2.0 * r);
        let (zx, zy) = (bern(c, x0, hx), bern(b, y0, hy));
        let mut pts = Vec::new();
        let halves = [0.0, 0.5, 1.0];
        for (fx, zi) in halves.iter().zip(zx) {
            for (fy, zj) in halves.iter().zip(zy) {
                pts.push(p(x0 + hx * fx, y0 + hy * fy, zi + zj));
            }
        }
        let end = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        // the other rail: x = z = r, on the end surface where b y² = r − c r²
        let other = p(r, ((r - c * r * r) / b).sqrt(), r);
        (Surface::from(fillet), Surface::from(end), other)
    }

    /// The third outcome of the tangent end's span (#17744, the maintainer's answer on
    /// #18674): on a true tangent end of a larger round (radius 160), both faces enclosed
    /// (NURBS), the certificate's graded pieces stop at `t*` near the tangent end, where the
    /// bound over `[0, t*]` is not within the tolerance, neither by the ring about the tangent
    /// end nor by the bands about the fillet UV curve. The span is accepted on `main`'s
    /// midpoint check, every other span certified, and the rib makes no claim.
    #[test]
    fn a_rib_whose_tangent_end_is_not_bounded_is_built_without_a_bound() {
        let k = Kernel::default();
        let tol = 1e-5;
        let (fillet, end, other) = tangent_end_surfaces(160.0);
        assert!(certificate::Face::of(&k, &fillet).unwrap().is_some());
        assert!(certificate::Face::of(&k, &end).unwrap().is_some());
        let p = Point3::new(0.0, 0.0, 0.0);
        let rib = tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 0.0).unwrap();
        assert_eq!(rib.bound, None);
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(worst <= tol, "{worst:e}");
    }

    /// A rib on a face not enclosed keeps upstream's points (bherbruck on #18674): only a
    /// rib on enclosed faces settles them ([`settled_point`]). The large round of
    /// [`tangent_end_surfaces`] (radius 40) with its end surface as a zero offset of itself,
    /// which is not enclosed: at each station the 3D curve passes through the point
    /// [`tangent_end_rib_point`] solves from upstream's guess (within 1e-13), as on `main`, where
    /// settling would have moved a station by more than 1e-12.
    #[test]
    fn a_rib_on_a_face_not_enclosed_keeps_upstreams_points() {
        use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
        let k = Kernel::default();
        let tol = 1e-5;
        let (fillet, base, other) = tangent_end_surfaces(40.0);
        let end = Surface::from(OffsetSurface::new(&k, 0.0, base, true, SS_UNKNOWN).unwrap());
        assert!(certificate::Face::of(&k, &end).unwrap().is_none());
        let p = Point3::new(0.0, 0.0, 0.0);
        let rib = tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 0.0).unwrap();
        assert_eq!(rib.bound, None);
        // upstream's stations t = j / n (a cubic through n + 1 points has n + 1 control
        // points), each solved from the chord's guess, then the last two points carried
        // on, the last from the other end's
        let n = rib.curve_3d.number_control_points().unwrap() - 1;
        let opts = DropPointOptions::default();
        let drop = |s: &Surface, x: Point3| {
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            s.drop_point::<crate::surface::surface::p4::NoObject>(&k, x, &dom, &opts)
                .unwrap()
                .result_uv
        };
        let (f0, f1, e0, e1) = (
            drop(&fillet, p),
            drop(&fillet, other),
            drop(&end, p),
            drop(&end, other),
        );
        // the section along u: sigma is u, alpha v
        assert!(
            f0.x.abs() < 1e-9 && (f1.x - 1.0).abs() < 1e-9,
            "{f0:?} {f1:?}"
        );
        let (mut alphas, mut es) = (vec![f0.y], vec![e0]);
        let (mut off_main, mut moved) = (0.0_f64, 0.0_f64);
        for j in 1..=n {
            #[allow(clippy::cast_precision_loss)]
            let t = j as f64 / n as f64;
            let (alpha, uv) = if j == n {
                (f1.y, e1)
            } else if j == 1 {
                (
                    f0.y + (f1.y - f0.y) * t,
                    Point2::new(e0.x + (e1.x - e0.x) * t, e0.y + (e1.y - e0.y) * t),
                )
            } else {
                let (a1, a2, u1, u2) = (alphas[j - 1], alphas[j - 2], es[j - 1], es[j - 2]);
                (
                    2.0 * a1 - a2,
                    Point2::new(2.0 * u1.x - u2.x, 2.0 * u1.y - u2.y),
                )
            };
            let sigma = f0.x + (f1.x - f0.x) * t;
            let point = tangent_end_rib_point(&k, &fillet, &end, 0, sigma, alpha, uv, None)
                .unwrap()
                .unwrap();
            let (a, e, x) = point;
            alphas.push(a);
            es.push(e);
            let settled = settled_point(&k, &fillet, &end, 0, sigma, point, None).unwrap();
            moved = moved.max(settled.2.distance(x));
            if j < n {
                off_main = off_main.max(rib.curve_3d.evaluate_point(t).unwrap().distance(x));
            }
        }
        println!("stations {n}: off main's points {off_main:e}, settling moves {moved:e}");
        assert!(off_main <= 1e-13, "{off_main:e}");
        assert!(moved > 1e-12, "{moved:e}");
    }

    /// The rib point at `t` of [`tangent_end_surfaces`]: the section `sigma = t` gives the
    /// cylinder's `x` and `z`, and the end surface `y = sqrt(r z − x² / 4)`.
    fn on_tangent_rib(k: &Kernel, fillet: &Surface, r: f64, t: f64) -> Point3 {
        let q = fillet.evaluate_point(k, Point2::new(t, 0.5)).unwrap();
        Point3::new(q.x, (r * q.z - q.x * q.x / 4.0).max(0.0).sqrt(), q.z)
    }

    /// A true tangent end of contact order 2 on a small round (radius 1, the surfaces of
    /// [`tangent_end_surfaces`]): the first span is certified to the tangent end, its
    /// `[0, t*]` bounded without the Jacobian, and the bound holds each curve's distance
    /// from the closed-form rib at the same parameter.
    #[test]
    fn a_rib_at_a_true_tangent_end_is_certified_within_the_tolerance() {
        let k = Kernel::default();
        let tol = 1e-5;
        let r = 1.0;
        let (fillet, end, other) = tangent_end_surfaces(r);
        let p = Point3::new(0.0, 0.0, 0.0);
        let rib = tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 0.0).unwrap();
        let bound = rib.bound.unwrap();
        assert!(bound <= tol, "{bound:e}");
        let same = same_parameter_off(&k, &rib, &fillet, &end, &|t| {
            on_tangent_rib(&k, &fillet, r, t)
        });
        assert!(same <= bound + 1e-12, "{same:e} > {bound:e}");
    }

    /// A true tangent end of contact order 2 on a large round (radius 40, the surfaces of
    /// [`tangent_end_surfaces`], both NURBS; #19140): the graded pieces stop at `t*` near
    /// the tangent end, where a ring about the fixed centre `alpha0` costs more than the
    /// tolerance. The rib is still bounded up to its tangent end, and the bound holds each
    /// curve's distance from the closed-form rib at the same parameter, also at parameters
    /// down to `2^-48`, inside the part next to the tangent end.
    #[test]
    fn a_rib_at_a_true_tangent_end_of_a_large_round_is_certified_within_the_tolerance() {
        let k = Kernel::default();
        let tol = 1e-5;
        let r = 40.0;
        let (fillet, end, other) = tangent_end_surfaces(r);
        let p = Point3::new(0.0, 0.0, 0.0);
        let rib = tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 0.0).unwrap();
        let bound = rib.bound.unwrap();
        assert!(bound <= tol, "{bound:e}");
        let exact = |t| on_tangent_rib(&k, &fillet, r, t);
        let same = same_parameter_off(&k, &rib, &fillet, &end, &exact);
        assert!(same <= bound + 1e-12, "{same:e} > {bound:e}");
        let near = near_end_off(&k, &rib, &fillet, &end, &exact);
        assert!(near <= bound + 1e-12, "{near:e} > {bound:e}");
    }

    /// [`tangent_end_surfaces`] with its end surface lifted by `d` along z, its normal at the
    /// tangent end (the origin): `z = x² / (4 r) + y² / r + d`. It stands `d` off the tangent
    /// end, as the end face of a seam held as a touch does. The fillet surface
    /// (`z = r − sqrt(r² − x²)`) meets it on `y² = r z − x² / 4 − r d`: lowered (`d < 0`), a
    /// curve that reaches the rail `sqrt(r |d|)` along it from the tangent end; lifted, one
    /// that stops short of the rail, at `x ≈ 2 sqrt(r d)`. Returned with the rib's other
    /// end, on the rail `x = z = r`.
    fn standoff_surfaces(r: f64, d: f64) -> (Surface, Surface, Point3) {
        let p = Point3::new;
        let (fillet, _, _) = tangent_end_surfaces(r);
        let (y0, c, b) = (-r, 1.0 / (4.0 * r), 1.0 / r);
        let bern =
            |k: f64, x0: f64, h: f64| [k * x0 * x0, k * x0 * (x0 + h), k * (x0 + h) * (x0 + h)];
        let (x0, hx, hy) = (-0.25 * r, 1.5 * r, 2.0 * r);
        let (zx, zy) = (bern(c, x0, hx), bern(b, y0, hy));
        let mut pts = Vec::new();
        let halves = [0.0, 0.5, 1.0];
        for (fx, zi) in halves.iter().zip(zx) {
            for (fy, zj) in halves.iter().zip(zy) {
                pts.push(p(x0 + hx * fx, y0 + hy * fy, zi + zj + d));
            }
        }
        let end = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let other = p(r, ((r - c * r * r - d) / b).sqrt(), r);
        (fillet, Surface::from(end), other)
    }

    /// The point of [`standoff_surfaces`]' rib of the standoff `d` at `t`: on the fillet
    /// surface's section `t`, with the point `d (1 − t²)` above it on the end surface
    /// (contact order 2, the section parameter `t` itself): `y² = r z − x² / 4 − r d t²`.
    fn on_standoff_rib(k: &Kernel, fillet: &Surface, r: f64, d: f64, t: f64) -> Point3 {
        let q = fillet.evaluate_point(k, Point2::new(t, 0.5)).unwrap();
        let y2 = r * q.z - q.x * q.x / 4.0 - r * d * t * t;
        Point3::new(q.x, y2.max(0.0).sqrt(), q.z)
    }

    /// As [`same_parameter_off`] for a rib of a standoff: the 3D curve and the fillet UV
    /// curve's point from the rib point `exact(t)`, the end UV curve's point from that
    /// point's foot on the end surface, `exact(t) + shift(t)`.
    fn standoff_parameter_off(
        k: &Kernel,
        rib: &TangentEndRib,
        fillet: &Surface,
        end: &Surface,
        exact: &dyn Fn(f64) -> Point3,
        shift: &dyn Fn(f64) -> Vec3,
    ) -> f64 {
        let ivl = rib.curve_3d.natural_interval();
        let on = |c: &BSplineCurve, s: &Surface, t: f64| {
            let p = c.evaluate_point(t).unwrap();
            s.evaluate_point(k, Point2::new(p.x, p.y)).unwrap()
        };
        let mut worst: f64 = 0.0;
        for i in 0..=1000 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 1000.0;
            let x = exact(t);
            worst = worst
                .max(rib.curve_3d.evaluate_point(t).unwrap().distance(x))
                .max(on(&rib.fillet_uv, fillet, t).distance(x))
                .max(on(&rib.end_uv, end, t).distance(x + shift(t)));
        }
        worst
    }

    /// A tangent end whose end surface stands off it, as a seam the model holds as a touch
    /// leaves it (a side a hair inside or outside a cylinder's tangent plane), either way and
    /// at two sizes. The surfaces as they are meet on a curve that misses the tangent end, so
    /// no station count certifies a curve from it, and with no standoff allowed, or less
    /// than the surface's, the rib is refused as before. With the standoff allowed it is the
    /// rib of the end surface moved to the tangent end, the move taken off toward the other
    /// rail: it runs from the tangent end to the other end exactly, each curve within the
    /// bound (the tolerance where the rib claims none) of the closed-form rib at the same
    /// parameter, the end surface's from that rib's foot on it; and no curve is farther
    /// from either surface than that plus the standoff.
    #[test]
    fn a_rib_at_a_standoff_within_what_the_model_allows_is_the_rib_of_that_standoff() {
        let k = Kernel::default();
        let (tol, r) = (1e-5, 1.0);
        let p = Point3::new(0.0, 0.0, 0.0);
        for d in [-1e-7, 1e-7, -4e-6, 4e-6] {
            let (fillet, end, other) = standoff_surfaces(r, d);
            for allowed in [0.0, 0.5 * f64::abs(d)] {
                let e = tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, allowed)
                    .unwrap_err();
                // not certified, or the stations stopped: the surfaces meet off the tangent end
                assert!(
                    matches!(
                        e.blend_failure(),
                        Some(
                            BlendFailure::NotCertified { .. }
                                | BlendFailure::RibStationNotSolved { .. }
                        )
                    ),
                    "{d:e} {allowed:e}: {e:?}"
                );
            }
            let rib =
                tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 2e-5).unwrap();
            let lambda0 = rib.standoff.unwrap();
            assert!((lambda0 - d).abs() <= 1e-15, "{d:e}: {lambda0:e}");
            let ivl = rib.curve_3d.natural_interval();
            assert_eq!(rib.curve_3d.evaluate_point(ivl.min()).unwrap(), p, "{d:e}");
            assert_eq!(
                rib.curve_3d.evaluate_point(ivl.max()).unwrap(),
                other,
                "{d:e}"
            );
            let limit = rib.bound.unwrap_or(tol);
            assert!(limit <= tol, "{d:e}: {limit:e}");
            let same = standoff_parameter_off(
                &k,
                &rib,
                &fillet,
                &end,
                &|t| on_standoff_rib(&k, &fillet, r, d, t),
                &|t| Vec3::new(0.0, 0.0, d * (1.0 - t * t)),
            );
            assert!(same <= limit + 1e-12, "{d:e}: {same:e} > {limit:e}");
            let worst = farthest_off(&k, &rib, &fillet, &end);
            assert!(worst <= limit + d.abs() + 1e-12, "{d:e}: {worst:e}");
        }
    }

    /// Why a curve from the tangent end cannot be certified against the surfaces of a
    /// standoff as they are ([`standoff_surfaces`], closed form). Lowered by `d`, the
    /// surfaces meet at the section `t = 1/2048` at `y = sqrt(r z − x² / 4 + r d)`, at least
    /// `sqrt(r d)` along the rail from the tangent end however near the section is to it
    /// (316 times the tolerance of 1e-6 at `d` = 1e-7). Lifted by `d`, no point of the
    /// section `t = 1/4096` is on the end surface: they meet only past `x ≈ 2 sqrt(r d)`.
    #[test]
    fn the_surfaces_of_a_standoff_meet_off_the_tangent_end() {
        let k = Kernel::default();
        let (r, d, t) = (1.0, 1e-7, 1.0 / 2048.0);
        // the guesses: the fillet surface's v and the end surface's uv of (x, y)
        let guess = |x: f64, y: f64| {
            (
                (y + r) / (2.0 * r),
                Point2::new((x + 0.25 * r) / (1.5 * r), (y + r) / (2.0 * r)),
            )
        };
        let (fillet, end, _) = standoff_surfaces(r, -d);
        let q = fillet.evaluate_point(&k, Point2::new(t, 0.5)).unwrap();
        let y = (r * q.z - q.x * q.x / 4.0 + r * d).sqrt();
        assert!(y >= (r * d).sqrt() && (r * d).sqrt() > 316.0 * 1e-6);
        let (alpha, uv) = guess(q.x, 1.1 * y);
        let (_, _, x) = tangent_end_rib_point(&k, &fillet, &end, 0, t, alpha, uv, None)
            .unwrap()
            .unwrap();
        assert!((x.y - y).abs() <= 1e-12, "{:e} {y:e}", x.y);
        assert!((x.x - q.x).abs() <= 1e-12 && (x.z - q.z).abs() <= 1e-12);

        // (a section nearer the rail: x is about sqrt(2) t there)
        let t = 1.0 / 4096.0;
        let (fillet, end, _) = standoff_surfaces(r, d);
        let q = fillet.evaluate_point(&k, Point2::new(t, 0.5)).unwrap();
        assert!(q.x < 2.0 * (r * d).sqrt());
        assert!(r * q.z - q.x * q.x / 4.0 - r * d < 0.0);
        let (alpha, uv) = guess(q.x, (r * d).sqrt());
        assert!(
            tangent_end_rib_point(&k, &fillet, &end, 0, t, alpha, uv, None)
                .unwrap()
                .is_none()
        );
    }

    /// A rib that is certified against the surfaces as they are takes no standoff, however
    /// much the model allows: the true tangent end of radius 1, and one whose end surface
    /// is 1e-13 off it (under the tolerance's reach of the meeting curve), are built as
    /// without the allowance, curve for curve.
    #[test]
    fn a_rib_that_is_certified_takes_no_standoff() {
        let k = Kernel::default();
        let (tol, r) = (1e-5, 1.0);
        let p = Point3::new(0.0, 0.0, 0.0);
        for d in [0.0, -1e-13] {
            let (fillet, end, other) = standoff_surfaces(r, d);
            let plain =
                tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 0.0).unwrap();
            let rib =
                tangent_end_rib(&k, &fillet, &end, 2, p, other, None, false, tol, 2e-5).unwrap();
            assert_eq!(rib.standoff, None, "{d:e}");
            assert_eq!(rib.bound, plain.bound, "{d:e}");
            let ivl = rib.curve_3d.natural_interval();
            for i in 0..=100 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 100.0;
                assert_eq!(
                    rib.curve_3d.evaluate_point(t).unwrap(),
                    plain.curve_3d.evaluate_point(t).unwrap()
                );
                assert_eq!(
                    rib.end_uv.evaluate_point(t).unwrap(),
                    plain.end_uv.evaluate_point(t).unwrap()
                );
            }
        }
    }

    /// An end surface with a kink: `x = y − 1/2 + d(y)`, `d` the tent of height 0.1 at
    /// `y = 0.4`, degree 1, so the rib bends there by a slope step of 0.42 and 0.4 is never
    /// a station (the stations are dyadic). No station count bounds the cubic curves
    /// within 1e-6 across the kink, and the rib is refused as not certified.
    #[test]
    fn a_rib_no_station_count_certifies_is_refused() {
        let k = Kernel::default();
        let p = Point3::new;
        let fillet = BSplineSurface::create_bilinear_surface(
            p(-1.0, 0.0, 0.0),
            p(-1.0, 1.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(1.0, 1.0, 0.0),
        )
        .unwrap();
        let mut pts = Vec::new();
        for (x, y) in [(-0.5, 0.0), (0.0, 0.4), (0.5, 1.0)] {
            pts.push(p(x, y, -1.0));
            pts.push(p(x, y, 1.0));
        }
        let end = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 1,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 1, 2],
            v_multiplicities: &[2, 2],
            u_knots: &[0.0, 0.4, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        let (fillet, end) = (Surface::from(fillet), Surface::from(end));
        let e = tangent_end_rib(
            &k,
            &fillet,
            &end,
            2,
            p(-0.5, 0.0, 0.0),
            p(0.5, 1.0, 0.0),
            None,
            false,
            1e-6,
            0.0,
        )
        .unwrap_err();
        assert_eq!(e.operation(), OP_RIB);
        assert!(
            matches!(e.blend_failure(), Some(BlendFailure::NotCertified { .. })),
            "{e:?}"
        );
    }

    /// The certificate's loops poll the kernel's cancellation: the clean rib cancelled at
    /// its first poll, half way and at its last returns cancelled every time.
    #[test]
    fn a_rib_cancelled_while_it_is_certified_returns_cancelled() {
        use crate::kernel::CancelToken;
        let (fillet, end) = bumped_rib_surfaces(0.0);
        let run = |n: u64| {
            let mut k = Kernel::default();
            let token = CancelToken::after_polls(n);
            k.set_cancel_token(token.clone());
            let r = tangent_end_rib(
                &k,
                &fillet,
                &end,
                2,
                Point3::new(-0.5, 0.0, 0.0),
                Point3::new(0.5, 1.0, 0.0),
                None,
                false,
                1e-5,
                0.0,
            );
            (token.polls().unwrap(), r)
        };
        let (all, r) = run(u64::MAX);
        assert!(r.is_ok());
        assert!(all > 2, "the certificate polls {all} times");
        for n in [1, all / 2, all] {
            let (_, r) = run(n);
            assert!(
                r.is_err_and(|e| e.is_cancelled()),
                "cancelled at poll {n} of {all}"
            );
        }
    }

    /// #3694: the 45-degree chamfer `x + y = 33.5` between the faces `y = 30` and `x = 5`, a
    /// plane whose `v` runs over its whole domain `[0, 1]` from the rail on `y = 30` (`x =
    /// 3.5`) to the rail on `x = 5` (`y = 28.5`), meets a round of radius 10 about the line
    /// `y = 20, z = 10` (a rational quarter cylinder along `x`) tangent to `y = 30` at the
    /// first rail. The rib's far end is on the plane's domain end `v = 1`, past which the
    /// plane (it clamps its parameters) is not enclosed: the sections' enclosure stays
    /// within the rib's sections and the curves' widened boxes within the plane's domain,
    /// so the last span is certified as the others are and the rib is built (it was refused
    /// as not certified, 1016 spans halved), within the tolerance of both surfaces; the
    /// same with the plane's axes swapped, its sections along `u`.
    #[test]
    fn a_planar_chamfer_rib_ending_on_the_planes_domain_end_is_built() {
        use crate::geom::extent2d::Extent2d;
        use crate::geom::vector2d::Vec2;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        let p = Point3::new;
        let (along, across) = (Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, -1.0, 0.0));
        let (length, width) = (45.0, 1.5 * core::f64::consts::SQRT_2);
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let mut pts = Vec::new();
        for (y, z) in [(30.0, 10.0), (30.0, 20.0), (20.0, 20.0)] {
            for x in [2.5, 12.5] {
                pts.push(p(x, y, z));
            }
        }
        let end = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&[1.0, 1.0, w, w, 1.0, 1.0]),
                uv_domain: None,
            })
            .unwrap(),
        );
        let start = p(3.5, 30.0, 10.0);
        let other = p(5.0, 28.5, 10.0 + (100.0_f64 - 8.5 * 8.5).sqrt());
        let tol = 4e-5;
        // the plane with its sections along `v` (the report's) and along `u`
        for (x, y, scale) in [
            (along, across, Vec2::new(length, width)),
            (across, along, Vec2::new(width, length)),
        ] {
            let unit = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            let fillet = Surface::from(Plane::new(p(3.5, 30.0, -5.0), x, y, scale, &unit));
            let rib = tangent_end_rib(&k, &fillet, &end, 1, start, other, None, false, tol, 0.0)
                .unwrap_or_else(|e| panic!("{e:?}"));
            let worst = farthest_off(&k, &rib, &fillet, &end);
            assert!(worst <= tol, "{worst:e}");
        }
    }

    /// A rational 45-degree chamfer surface (`u_degree = 1`, `v_degree = 2`) on a vertical
    /// cylinder of radius `r`, spanning `[-10 deg, 80 deg]` in azimuth (`u = 0` on the cylinder
    /// at `z = -width`, `u = 1` at radius `r + width` on `z = 0`), together with the vertical
    /// end plane `y = r * cos(angle_deg)` that crosses the cylinder transversely at `angle_deg`
    /// (tangent at `0 deg`, extending `r * (1 - cos(angle_deg))` past the plane when positive).
    fn transverse_chamfer_surfaces(
        r: f64,
        width: f64,
        angle_deg: f64,
    ) -> (Surface, Surface, Point3, Point3) {
        use crate::math::det;

        let p = Point3::new;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let a0 = -10.0_f64.to_radians();
        let (s0, c0) = det::sin_cos(a0);
        let mut pts = Vec::new();
        for (rho, z) in [(r, -width), (r + width, 0.0)] {
            let (p0x, p0y) = (rho * s0, rho * c0);
            let (p2x, p2y) = (rho * c0, -rho * s0);
            pts.push(p(p0x, p0y, z));
            pts.push(p(p0x + p2x, p0y + p2y, z));
            pts.push(p(p2x, p2y, z));
        }
        let fillet = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 1,
            v_degree: 2,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[2, 2],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, w, 1.0, 1.0, w, 1.0]),
            uv_domain: None,
        })
        .unwrap();
        let theta = angle_deg.to_radians();
        let y_plane = r * det::cos(theta);
        let (x0, x1) = (-0.5 * r, r + width + 0.5 * r);
        let (z0, z1) = (-width - 0.5 * r, 0.5 * r);
        let end = BSplineSurface::create_bilinear_surface(
            p(x0, y_plane, z0),
            p(x0, y_plane, z1),
            p(x1, y_plane, z0),
            p(x1, y_plane, z1),
        )
        .unwrap();
        let start = p(r * det::sin(theta), y_plane, -width);
        let other = p(
            ((r + width) * (r + width) - y_plane * y_plane).sqrt(),
            y_plane,
            0.0,
        );
        (Surface::from(fillet), Surface::from(end), start, other)
    }

    /// A rational circular round surface (`u_degree = 2`, `v_degree = 2`, torus patch of minor
    /// radius `round_r`) tangent to a vertical cylinder of radius `r` at `u = 0, z = -round_r`
    /// and to `z = 0` at `u = 1`, together with the end plane `y = r * cos(angle_deg)`.
    fn transverse_round_surfaces(
        r: f64,
        round_r: f64,
        angle_deg: f64,
    ) -> (Surface, Surface, Point3, Point3) {
        use crate::math::det;

        let p = Point3::new;
        let w = core::f64::consts::FRAC_1_SQRT_2;
        let a0 = -10.0_f64.to_radians();
        let (s0, c0) = det::sin_cos(a0);
        let mut pts = Vec::new();
        let mut weights = Vec::new();
        for (rho, z, wu) in [(r, -round_r, 1.0), (r, 0.0, w), (r + round_r, 0.0, 1.0)] {
            let (p0x, p0y) = (rho * s0, rho * c0);
            let (p2x, p2y) = (rho * c0, -rho * s0);
            pts.push(p(p0x, p0y, z));
            pts.push(p(p0x + p2x, p0y + p2y, z));
            pts.push(p(p2x, p2y, z));
            weights.extend_from_slice(&[wu, wu * w, wu]);
        }
        let fillet = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &pts,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&weights),
            uv_domain: None,
        })
        .unwrap();
        let theta = angle_deg.to_radians();
        let y_plane = r * det::cos(theta);
        let (x0, x1) = (-0.5 * r, r + round_r + 0.5 * r);
        let (z0, z1) = (-round_r - 0.5 * r, 0.5 * r);
        let end = BSplineSurface::create_bilinear_surface(
            p(x0, y_plane, z0),
            p(x0, y_plane, z1),
            p(x1, y_plane, z0),
            p(x1, y_plane, z1),
        )
        .unwrap();
        let start = p(r * det::sin(theta), y_plane, -round_r);
        let other = p(
            ((r + round_r) * (r + round_r) - y_plane * y_plane).sqrt(),
            y_plane,
            0.0,
        );
        (Surface::from(fillet), Surface::from(end), start, other)
    }

    /// A chamfer (`order = 1`) on a cylinder of radius 0.45 mm meeting an end plane transversely
    /// at a shallow acute angle (including 0.64 deg, where the cylinder extends ~28 nm past the
    /// plane with zero standoff) and at an exact 0 deg tangency: the quadratic section
    /// reparameterisation removes the hyperbolic knee so the rib certifies cleanly with a small
    /// station count instead of exhausting the 1024-span budget.
    #[test]
    fn a_chamfer_rib_at_a_shallow_transverse_crossing_certifies_cleanly() {
        use crate::math::det;

        let k = Kernel::default();
        let r = 0.45;
        let protrusion = r * (1.0 - det::cos(0.64_f64.to_radians()));
        assert!(
            (protrusion - 2.8e-5).abs() < 1e-6,
            "expected ~28 nm protrusion, got {protrusion:e}"
        );
        for (width, tol) in [(0.25, 1e-5), (1.0, 1e-6)] {
            for angle_deg in [0.0, 0.01, 0.05, 0.64, 2.0, 5.0] {
                let (fillet, end, start, other) = transverse_chamfer_surfaces(r, width, angle_deg);
                let rib =
                    tangent_end_rib(&k, &fillet, &end, 1, start, other, None, false, tol, 0.0)
                        .unwrap_or_else(|e| panic!("w={width} angle={angle_deg}: {e:?}"));
                assert_eq!(rib.standoff, None, "w={width} angle={angle_deg}");
                let bound = rib.bound.unwrap();
                assert!(bound <= tol, "w={width} angle={angle_deg}: {bound:e}");
                let cpts = rib.curve_3d.number_control_points().unwrap();
                assert!(cpts <= 64, "w={width} angle={angle_deg}: {cpts} cpts");
                let y_plane = r * det::cos(angle_deg.to_radians());
                let exact = |t: f64| {
                    let u = rib.fillet_uv.evaluate_point(t).unwrap().x;
                    let rho = r + width * u;
                    let x = (rho * rho - y_plane * y_plane).max(0.0).sqrt();
                    Point3::new(x, y_plane, -width * (1.0 - u))
                };
                let same = same_parameter_off(&k, &rib, &fillet, &end, &exact);
                assert!(
                    same <= bound + 1e-12,
                    "w={width} angle={angle_deg}: {same:e} > {bound:e}"
                );
                let near = near_end_off(&k, &rib, &fillet, &end, &exact);
                assert!(
                    near <= bound + 1e-12,
                    "w={width} angle={angle_deg}: near {near:e} > {bound:e}"
                );
                let worst = farthest_off(&k, &rib, &fillet, &end);
                assert!(
                    worst <= bound + 1e-12,
                    "w={width} angle={angle_deg}: worst {worst:e} > {bound:e}"
                );
            }
        }
    }

    /// A circular round (`order = 2`) on a cylinder meeting an end plane transversely at a small
    /// acute angle (with zero standoff) certifies cleanly via adaptive span refinement across
    /// the hyperbolic knee, while preserving exact 0 deg tangent ends.
    #[test]
    fn a_round_rib_at_a_shallow_transverse_crossing_certifies_cleanly() {
        use crate::math::det;

        let k = Kernel::default();
        for (r, round_r, tol) in [(0.45, 0.2, 1e-6), (12.5, 2.0, 1e-5)] {
            for angle_deg in [0.0, 0.05, 0.64, 2.0] {
                let (fillet, end, start, other) = transverse_round_surfaces(r, round_r, angle_deg);
                let rib =
                    tangent_end_rib(&k, &fillet, &end, 2, start, other, None, false, tol, 0.0)
                        .unwrap_or_else(|e| {
                            panic!("r={r} round={round_r} angle={angle_deg}: {e:?}")
                        });
                assert_eq!(rib.standoff, None, "r={r} angle={angle_deg}");
                let bound = rib.bound.unwrap();
                assert!(bound <= tol, "r={r} angle={angle_deg}: {bound:e}");
                let cpts = rib.curve_3d.number_control_points().unwrap();
                assert!(cpts <= 128, "r={r} angle={angle_deg}: {cpts} cpts");
                let y_plane = r * det::cos(angle_deg.to_radians());
                let exact = |t: f64| {
                    let q = fillet.evaluate_point(&k, Point2::new(t, 0.0)).unwrap();
                    let rho = det::hypot(q.x, q.y);
                    let x = (rho * rho - y_plane * y_plane).max(0.0).sqrt();
                    Point3::new(x, y_plane, q.z)
                };
                let same = same_parameter_off(&k, &rib, &fillet, &end, &exact);
                assert!(
                    same <= bound + 1e-12,
                    "r={r} angle={angle_deg}: {same:e} > {bound:e}"
                );
                let near = near_end_off(&k, &rib, &fillet, &end, &exact);
                assert!(
                    near <= bound + 1e-12,
                    "r={r} angle={angle_deg}: near {near:e} > {bound:e}"
                );
            }
        }
    }

    /// The knee of a round's rib at a shallow transverse crossing, in closed form. On
    /// [`transverse_round_surfaces`] the rib lies in the plane `y = r cos(theta)`: at the
    /// section angle `psi` from the cylinder's rail the section stands `rho = r + round_r
    /// (1 - cos psi)` off the axis, and the rib's angle `phi` round the axis there has
    /// `cos phi = r cos(theta) / rho`, so `phi^2 = theta^2 + (round_r / r) psi^2` to the
    /// leading order: `phi - theta = theta (sqrt(1 + (psi / psi0)^2) - 1)`, the hyperbola's
    /// branch through the tangent end with its knee at `psi0 = theta sqrt(r / round_r)`. The
    /// section is a rational quadratic quarter circle (weights 1, 1/sqrt 2, 1), on which
    /// `d psi / du = sqrt 2` at `u = 0`, so the knee is at `t0 = theta sqrt(r / (2
    /// round_r))` in the rib's parameter, to the order of `t0` itself. An exact tangent end
    /// has no knee.
    #[test]
    fn a_round_rib_at_a_shallow_transverse_crossing_gives_its_knee() {
        let k = Kernel::default();
        for (r, round_r, tol) in [(0.45, 0.2, 1e-6), (12.5, 2.0, 1e-5)] {
            for angle_deg in [0.05_f64, 0.64] {
                let (fillet, end, start, other) = transverse_round_surfaces(r, round_r, angle_deg);
                let rib =
                    tangent_end_rib(&k, &fillet, &end, 2, start, other, None, false, tol, 0.0)
                        .unwrap();
                let want = angle_deg.to_radians() * (r / (2.0 * round_r)).sqrt();
                let knee = rib.knee.unwrap();
                assert!(
                    (knee - want).abs() <= 3.0 * want * want,
                    "r={r} angle={angle_deg}: {knee:e} against {want:e}"
                );
                // reversed, the rib runs to the tangent end: the knee from its other end
                let back =
                    tangent_end_rib(&k, &fillet, &end, 2, start, other, None, true, tol, 0.0)
                        .unwrap();
                let ivl = back.curve_3d.natural_interval();
                assert_eq!(back.knee, Some(ivl.min() + ivl.max() - knee));
            }
            let (fillet, end, start, other) = transverse_round_surfaces(r, round_r, 0.0);
            let rib =
                tangent_end_rib(&k, &fillet, &end, 2, start, other, None, false, tol, 0.0).unwrap();
            assert_eq!(rib.knee, None, "r={r}");
        }
    }

    /// A round's rib at a shallow transverse crossing of an end face the certificate does
    /// not enclose: [`transverse_round_surfaces`]' end plane as an offset surface (the plane
    /// 0.1 behind it, offset by 0.1). The knee, `theta sqrt(r / (2 round_r))` = 9.3e-4 of
    /// the rib's parameter at 0.05 degrees, is shorter than a span of 1024 uniform ones, and
    /// the rib there is `theta / (1 / r)` = 3.9e-4 off its asymptote, so no uniform station
    /// count fits it within 1e-6; its spans are halved at the knee, each compared at its
    /// midpoint as a rib on such a face is, and the rib is built within the tolerance of the
    /// rib of the surfaces, with no bound and with its knee.
    #[test]
    fn a_round_rib_at_a_shallow_transverse_crossing_of_a_face_not_enclosed_is_built() {
        use crate::math::det;
        use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};

        let k = Kernel::default();
        let (r, round_r, tol) = (0.45, 0.2, 1e-6);
        // the plane `y = at` over the extent of `transverse_round_surfaces`' end plane
        let plane_at = |at: f64| {
            let (x0, x1) = (-0.5 * r, r + round_r + 0.5 * r);
            let (z0, z1) = (-round_r - 0.5 * r, 0.5 * r);
            Surface::from(
                BSplineSurface::create_bilinear_surface(
                    Point3::new(x0, at, z0),
                    Point3::new(x0, at, z1),
                    Point3::new(x1, at, z0),
                    Point3::new(x1, at, z1),
                )
                .unwrap(),
            )
        };
        let offset_of = |plane: Surface| {
            Surface::from(OffsetSurface::new(&k, 0.1, plane, true, SS_UNKNOWN).unwrap())
        };
        // the side the offset goes to, read from the plane `y = 0`
        let side = offset_of(plane_at(0.0))
            .evaluate_point(&k, Point2::new(0.5, 0.5))
            .unwrap()
            .y;
        assert!((side.abs() - 0.1).abs() < 1e-12, "{side}");
        for angle_deg in [0.05_f64, 0.64, 2.0] {
            let (fillet, _, start, other) = transverse_round_surfaces(r, round_r, angle_deg);
            let y_plane = r * det::cos(angle_deg.to_radians());
            let end = offset_of(plane_at(y_plane - side));
            let rib = tangent_end_rib(&k, &fillet, &end, 2, start, other, None, false, tol, 0.0)
                .unwrap_or_else(|e| panic!("angle={angle_deg}: {e:?}"));
            assert_eq!(rib.bound, None, "angle={angle_deg}");
            assert!(rib.knee.is_some(), "angle={angle_deg}");
            let worst = farthest_off(&k, &rib, &fillet, &end);
            assert!(worst <= tol, "angle={angle_deg}: {worst:e}");
        }
    }

    /// A chamfer plane ending tangentially on a closed cylinder right at its seam
    /// (`tangent_end` on `u = 0` while `other_end` lies near `u = 2*pi`) aligns `end0`
    /// to the `u = 2*pi` seam twin and certifies cleanly on the short arc.
    #[test]
    fn tangent_end_rib_on_closed_cylinder_seam_uses_near_seam_twin() {
        use crate::geom::vector2d::Vec2;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        // Cylinder of radius 10 about (25, 0, z), with seam along -y: (25, -10, z).
        let end = Surface::from(
            Cone::new_cylinder_unbounded(
                &k,
                Point3::new(25.0, 0.0, 0.0),
                -Vec3::Y,
                Vec3::X,
                10.0,
                false,
                false,
            )
            .unwrap(),
        );
        // 45-degree chamfer plane along y = -10, z = 10: P(u, v) = (-25 + 50*v, -10 + u, 10 - u),
        // with section u in [0, 1] and spine v in [0, 1].
        let across = Vec3::new(0.0, 1.0, -1.0).unitize().unwrap();
        let unit = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(-25.0, -10.0, 10.0),
            across,
            Vec3::X,
            Vec2::new(2.0_f64.sqrt(), 50.0),
            &unit,
        );
        let fillet = Surface::from(plane);

        let start = Point3::new(25.0, -10.0, 10.0);
        let other = Point3::new(25.0 - 19.0_f64.sqrt(), -9.0, 9.0);
        let tol = 1e-5;
        let rib = tangent_end_rib(&k, &fillet, &end, 1, start, other, None, false, tol, 0.0)
            .expect("rib at cylinder seam must succeed");
        // Verify the end-surface UV stays on the short arc near u = 2*pi*R (no wrap across period).
        let ivl = rib.end_uv.natural_interval();
        let u0 = rib.end_uv.evaluate_point(ivl.min()).unwrap().x;
        let u1 = rib.end_uv.evaluate_point(ivl.max()).unwrap().x;
        let expected_arc = 10.0 * det::acos(0.9);
        assert!(
            ((u0 - u1).abs() - expected_arc).abs() < 0.2,
            "expected short UV arc ~{expected_arc} near seam, got u0={u0} u1={u1}"
        );
        let exact = |t: f64| {
            let s = rib.fillet_uv.evaluate_point(t).unwrap().x;
            let y = -10.0 + s;
            let x = 25.0 - (100.0 - y * y).max(0.0).sqrt();
            Point3::new(x, y, 10.0 - s)
        };
        let same = same_parameter_off(&k, &rib, &fillet, &end, &exact);
        assert!(same <= tol, "same {same:e} > {tol:e}");
        let worst = farthest_off(&k, &rib, &fillet, &end);
        assert!(worst <= tol, "worst {worst:e} > {tol:e}");
    }
}
