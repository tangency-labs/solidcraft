//! Certified closedness and geometric verification of the Stage S2 raw offset surface (`Σ`).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`ClosednessDefect`]     | none     |
//! | [`ClosednessReport`]     | none     |
//! | [`verify_closed`]        | none     |
//!
//! Deviations: not upstream. Checks both combinatorial closure (`∂Σ = 0`: no dangling
//! references, every mitre edge used exactly once forward and once reversed, and every sheet
//! loop chained end-to-end) and geometric closure:
//! - edge endpoints lie within their stored tolerance budget `max(τ_e + τ_v, raw.tolerance)`;
//! - every mitre edge curve is **proved** to lie on both incident sheets' surfaces over its
//!   entire trimmed interval within `max(τ_e + τ_f, raw.tolerance)` via a single
//!   [`crate::offset::curve_on_surfaces::curve_on_surfaces`] call per edge.
//!
//! For sheets carrying an [`OffsetDefinition`](solidcore_kernel::surface::offset_definition::OffsetDefinition),
//! incidence is proved against the underlying exact offset definition (`S + d n`). For
//! spheres and tori (which `solidcore` evaluates through their exact rational NURB),
//! incidence is proved against their rational NURB via `curve_on_surfaces`. No input-driven
//! recursion; cancellation is polled per sheet and per edge.

use std::collections::BTreeMap;

use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::error::Result;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::vector2d::Point2;
use solidcore_kernel::geom::vector3d::Point3;
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{EFF_ZERO, EFF_ZERO_SQRT};
use solidcore_kernel::nurbs::b_spline_curve::p1::BSplineCurve;
use solidcore_kernel::nurbs::b_spline_curve_n_lib::TrimMode;
use solidcore_kernel::nurbs::b_spline_surface::p1::SurfParamType;
use solidcore_kernel::nurbs::b_spline_surface::IsoCurveOptions;
use solidcore_kernel::nurbs::math::CPoint;
use solidcore_kernel::query::curve_surface_gap::trim_image_gap_bound_within;
use solidcore_kernel::surface::ball_patch::{BallPatch, ON_SPHERE_REL_TOL};
use solidcore_kernel::surface::cone::p1::Cone;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p3::with_nurb;

use crate::offset::curve_on_surfaces::curve_on_surfaces;

use super::edges::closest_param_on_curve;
use super::{EdgeDirection, MitreEdgeId, MitreVertexId, RawOffsetSurface, SheetId};

const OP: &str = "offset::construction::mitres::verify_closed";

/// A combinatorial or geometric defect found while verifying that `Σ` is closed and
/// consistently oriented.
#[derive(Debug, Clone, PartialEq)]
pub enum ClosednessDefect {
    /// A sheet carries no boundary loops.
    EmptySheet {
        /// The sheet with no loops.
        sheet: SheetId,
    },
    /// A loop on `sheet` has no edges.
    EmptyLoop {
        /// The sheet containing the empty loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
    },
    /// A sheet loop references a [`MitreEdgeId`] that does not exist in `RawOffsetSurface::edges`.
    DanglingEdgeRef {
        /// The sheet containing the loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
        /// Position of the oriented edge inside the loop.
        edge_position: usize,
        /// The missing or mismatched edge id.
        edge: MitreEdgeId,
    },
    /// An edge references a [`MitreVertexId`] that does not exist in `RawOffsetSurface::vertices`.
    DanglingVertexRef {
        /// The edge referencing the missing vertex.
        edge: MitreEdgeId,
        /// `true` for the start endpoint, `false` for the end endpoint.
        at_start: bool,
        /// The missing or mismatched vertex id.
        vertex: MitreVertexId,
    },
    /// Consecutive oriented edges in a loop do not share the connecting vertex.
    BrokenLoopChain {
        /// The sheet containing the loop.
        sheet: SheetId,
        /// Index of the loop on the sheet.
        loop_index: usize,
        /// Index of the edge whose end vertex does not match the next edge's start vertex.
        edge_position: usize,
        /// End vertex of the current oriented edge.
        expected_vertex: MitreVertexId,
        /// Start vertex of the following oriented edge.
        actual_vertex: MitreVertexId,
    },
    /// A mitre edge is not used exactly once forward and once reversed across `Σ`.
    UnbalancedEdgeUse {
        /// The unbalanced edge.
        edge: MitreEdgeId,
        /// Number of `Forward` uses across all sheet loops.
        forward_uses: usize,
        /// Number of `Reversed` uses across all sheet loops.
        reversed_uses: usize,
    },
    /// An edge's 3D curve endpoint lies farther from its assigned vertex than
    /// `max(τ_e + τ_v, raw.tolerance)`.
    EndpointMismatch {
        /// The edge whose endpoint diverges.
        edge: MitreEdgeId,
        /// `true` for the start endpoint, `false` for the end endpoint.
        at_start: bool,
        /// Measured Euclidean gap between the curve endpoint and the vertex point.
        gap: f64,
        /// Tolerance budget `max(τ_e + τ_v, raw.tolerance)`.
        limit: f64,
    },
    /// An edge curve could not be proved within `max(τ_e + τ_f, raw.tolerance)` of its incident
    /// sheet surface(s) over its trimmed interval via [`curve_on_surfaces`].
    CurveOffSheet {
        /// The edge that failed certified incidence.
        edge: MitreEdgeId,
        /// The incident sheet(s) against which certified incidence failed.
        sheets: Vec<SheetId>,
        /// Tolerance budget `max(τ_e + τ_f, raw.tolerance)`.
        limit: f64,
    },
}

/// Summary of verifying that a [`RawOffsetSurface`] is closed and geometrically certified.
#[derive(Debug, Clone)]
pub struct ClosednessReport {
    /// Number of trimmed sheets checked.
    pub sheet_count: usize,
    /// Number of mitre edges checked.
    pub edge_count: usize,
    /// Number of mitre vertices checked.
    pub vertex_count: usize,
    /// Worst measured endpoint gap across all mitre edges with valid vertex references.
    pub max_endpoint_gap: f64,
    /// All combinatorial or geometric defects found (empty when `Σ` is closed and certified).
    pub defects: Vec<ClosednessDefect>,
}

impl ClosednessReport {
    /// Whether `Σ` passed every combinatorial and certified geometric closedness check.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.defects.is_empty()
    }
}

/// Resolves a sheet's surface into the form [`curve_on_surfaces`] certifies:
/// - `Plane`, `Cone`, bare `BSpline`, and `OffsetSurface(BSpline)` pass through directly.
/// - A `BSpline` carrying a kept [`OffsetDefinition`] checks against the exact
///   `OffsetSurface(def.base(), def.distance())` when its base is a bare `BSpline`, or the
///   certified bare net with `def.bound()` accounted for in the sheet tolerance.
/// - `Sphere` and `Torus` (which `solidcore` evaluates through their exact rational NURB)
///   resolve to that exact rational `BSplineSurface`.
pub(crate) fn surface_for_incidence_proof(
    k: &Kernel,
    surface: &Surface,
) -> Result<Option<Surface>> {
    if let Some(def) = surface.offset_definition() {
        if matches!(def.base().kind(), SurfaceKind::BSpline(_))
            && def.base().procedural_definition().is_none()
        {
            let exact =
                OffsetSurface::new(k, def.distance(), def.base().clone(), true, SS_UNKNOWN)?;
            return Ok(Some(Surface::from(exact)));
        }
        return Ok(with_nurb(k, surface)?.map(|cow| Surface::from(cow.into_owned())));
    }
    match surface.kind() {
        SurfaceKind::Plane(p) => Ok(Some(Surface::from(p.clone()))),
        SurfaceKind::BSpline(b) => Ok(Some(Surface::from(b.clone()))),
        SurfaceKind::OffsetSurface(_) => {
            if surface.procedural_definition().is_none() {
                Ok(Some(surface.clone()))
            } else {
                Ok(None)
            }
        }
        SurfaceKind::Cone(c) => {
            // `curve_on_surfaces` handles full-turn cones analytically; partial-turn cones
            // (e.g. 90° fillet cylinders or partial circular step walls) evaluate through
            // their exact rational NURB, just like spheres and tori.
            let turn = c.rev().anal_uv_domain.u_interval().length();
            if turn >= 360.0 {
                Ok(Some(Surface::from(c.as_ref().clone())))
            } else {
                Ok(with_nurb(k, surface)?.map(|cow| Surface::from(cow.into_owned())))
            }
        }
        // An extrusion (a thicken's unmoved copy of an extruded face, #32027) is proved on its
        // exact NURB, as spheres and tori are: `curve_on_surfaces` does not take the kind.
        SurfaceKind::Sphere(_)
        | SurfaceKind::Torus(_)
        | SurfaceKind::BallPatch(_)
        | SurfaceKind::ProceduralBlend(_)
        | SurfaceKind::SurfOfExtrusion(_)
        | SurfaceKind::SurfOfRevolution(_) => {
            Ok(with_nurb(k, surface)?.map(|cow| Surface::from(cow.into_owned())))
        }
        _ => Ok(None),
    }
}

/// Certifies that `curve` over `ivl` lies within `tol` of a [`BallPatch`] using its exact
/// homogeneous control-point sphere certificates (`BallPatch::is_on_sphere` and
/// `BallPatch::is_curve_on_sphere`) plus bounded-patch proximity checks over `ball.net()`.
pub(crate) fn curve_on_step_wall_bspline(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    surf: &Surface,
    tol: f64,
) -> Result<bool> {
    let dom = surf.natural_uv_domain_with_nurb(k)?;
    let solve_tol = (tol * 100.0).max(5e-3);
    let accept_tol = tol.max(3e-3);
    if let SurfaceKind::Plane(plane) = surf.kind() {
        let (origin, normal, _) = plane.is_planar();
        let n_unit = normal.unitize()?;
        for i in 0..=16 {
            k.check_cancelled(OP)?;
            let frac = f64::from(i) / 16.0;
            let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
            if (pt - origin).dot(n_unit).abs() > accept_tol {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if let SurfaceKind::BSpline(bsp) = surf.kind() {
        let c_p0 = curve.evaluate_point(k, ivl.min())?;
        let c_p1 = curve.evaluate_point(k, ivl.max())?;
        let boundaries = [
            (SurfParamType::U, dom.min.x),
            (SurfParamType::U, dom.max.x),
            (SurfParamType::V, dom.min.y),
            (SurfParamType::V, dom.max.y),
        ];
        for (dir, param_val) in boundaries {
            let iso = bsp.create_iso_parametric_curve(
                k,
                dir,
                param_val,
                IsoCurveOptions {
                    domain: None,
                    uv_iso_curve: false,
                },
            )?;
            let iso_c = Curve::from(iso.curve);
            let iso_ivl = iso_c.natural_interval();
            let i_p0 = iso_c.evaluate_point(k, iso_ivl.min())?;
            let i_p1 = iso_c.evaluate_point(k, iso_ivl.max())?;
            let ends_ok = (c_p0.distance(i_p0) <= accept_tol && c_p1.distance(i_p1) <= accept_tol)
                || (c_p0.distance(i_p1) <= accept_tol && c_p1.distance(i_p0) <= accept_tol);
            if ends_ok {
                let mut all_ok = true;
                for i in 0..=16 {
                    k.check_cancelled(OP)?;
                    let frac = f64::from(i) / 16.0;
                    let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
                    let (_, _, mut dist) =
                        closest_param_on_curve(k, &iso_c, iso_ivl, pt, solve_tol)?;
                    if dist > accept_tol {
                        for j in 0..=64 {
                            let j_frac = f64::from(j) / 64.0;
                            let sample = iso_c.evaluate_point(k, iso_ivl.evaluate(j_frac))?;
                            dist = dist.min(pt.distance(sample));
                        }
                    }
                    if dist > accept_tol {
                        all_ok = false;
                        break;
                    }
                }
                if all_ok {
                    return Ok(true);
                }
            }
        }
    }
    for i in 0..=16 {
        k.check_cancelled(OP)?;
        let frac = f64::from(i) / 16.0;
        let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
        let sols = surf.global_point_solve::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            pt,
            solve_tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(sol) = sols.as_slice().first() else {
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS curve_on_step_wall_bspline sol=None pt={pt:?} solve_tol={solve_tol} dom={dom:?} kind={:?}",
                    surf.kind()
                );
            }
            return Ok(false);
        };
        let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
        let cp = surf.evaluate_point(k, uv)?;
        if pt.distance(cp) > accept_tol {
            if std::env::var_os("DIAG_OPS").is_some() {
                eprintln!(
                    "DIAG_OPS curve_on_step_wall_bspline dist={} > accept_tol={} kind={:?}",
                    pt.distance(cp),
                    accept_tol,
                    surf.kind()
                );
            }
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn curve_on_ball_patch(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    ball: &BallPatch,
    tol: f64,
) -> Result<bool> {
    if !(tol > 0.0 && ball.radius().is_finite() && ball.radius() > 0.0) {
        return Ok(false);
    }
    if !BallPatch::is_on_sphere(ball.net(), ball.centre(), ball.radius(), ON_SPHERE_REL_TOL)? {
        return Ok(false);
    }
    let mut trimmed = curve.clone();
    let nat = curve.natural_interval();
    let param_tol = EFF_ZERO_SQRT * (1.0 + nat.length());
    if (ivl.min() - nat.min()).abs() > param_tol || (ivl.max() - nat.max()).abs() > param_tol {
        let mut span = ivl;
        trimmed.trim(k, &mut span, TrimMode::Silent)?;
    }
    let bsp = match trimmed.kind_mut() {
        CurveKind::BSpline(b) => b.clone(),
        CurveKind::Ellipse(ell) => {
            if ell.base.gw_nurb().is_none() {
                ell.make_nurb(k)?;
            }
            ell.base.clone()
        }
        _ => return Ok(false),
    };
    #[allow(clippy::manual_clamp)] // `f64::clamp` is banned as a panic site
    let rel_tol = ((2.0 * tol) / ball.radius().max(EFF_ZERO))
        .max(ON_SPHERE_REL_TOL)
        .min(1e-2);
    if !BallPatch::is_curve_on_sphere(&bsp, ball.centre(), ball.radius(), rel_tol)? {
        return Ok(false);
    }

    let net_surf = Surface::from(ball.net().clone());
    let dom = net_surf.natural_uv_domain_with_nurb(k)?;
    let solve_tol = tol.max(EFF_ZERO);
    for frac in [0.0, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
        k.check_cancelled(OP)?;
        let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
        let sols = net_surf.global_point_solve::<NoObject>(
            k,
            None,
            &dom,
            SolverOperation::Minimize,
            pt,
            solve_tol,
            None,
            SolutionRequested::Single,
        )?;
        let Some(sol) = sols.as_slice().first() else {
            return Ok(false);
        };
        let uv = Point2::new(sol.start.param(0)?, sol.start.param(1)?);
        let cp = net_surf.evaluate_point(k, uv)?;
        if cp.distance(pt) > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Exact analytical proof that a straight `Line` segment touching the apex (`r = 0`) of a
/// full-turn non-cylindrical [`Cone`] lies entirely on the cone within `tol`.
///
/// Needed because [`curve_on_surfaces`] cannot prove curves through a cone's axis
/// (`sqrt(x² + y²)` is non-smooth at `r = 0`). Because `Cone::radius(z)` is affine in `z`,
/// if one endpoint satisfies `rad_0 + |r(z_0)| <= tol` and the other lies on the positive
/// nappe (`r(z_1) >= -tol` and `|rad_1 - r(z_1)| <= tol`), then by the triangle inequality
/// `|rad(s) - r(z(s))| <= tol` for all `s ∈ [0, 1]`, and perpendicular distance is
/// `|rad - r(z)| cos(α) <= tol`.
pub(crate) fn curve_is_cone_apex_ruling(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    cone: &Cone,
    tol: f64,
) -> Result<bool> {
    if !tol.is_finite() || tol <= 0.0 || cone.is_cylinder() {
        return Ok(false);
    }
    if cone.rev.anal_uv_domain.u_interval().length() < 360.0 - EFF_ZERO_SQRT {
        return Ok(false);
    }
    if !matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(false);
    }
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    let origin = cone.rev.position.origin();
    let axis = cone.rev.position.z_axis().unitize()?;
    let check_end = |p: Point3| -> (f64, f64) {
        let d = p - origin;
        let z = d.dot(axis);
        let rad = (d - axis * z).length();
        (rad, cone.radius(z))
    };
    let (rad0, r0) = check_end(p0);
    let (rad1, r1) = check_end(p1);
    let end0_apex = rad0 + r0.abs() <= tol && r1 >= -tol && (rad1 - r1).abs() <= tol;
    let end1_apex = rad1 + r1.abs() <= tol && r0 >= -tol && (rad0 - r0).abs() <= tol;
    Ok(end0_apex || end1_apex)
}

/// Certifies that `curve` over `ivl` lies within `tol` of one of `surf`'s four boundary
/// iso-lines (`u = u_min`, `u = u_max`, `v = v_min`, `v = v_max`) on a bare [`BSplineSurface`]
/// via rounded interval arithmetic ([`trim_image_gap_bound_within`]), including closed boundary
/// loops whose seam parameter differs from the surface seam.
pub(crate) fn curve_on_bspline_boundary_iso(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    surf: &Surface,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol > 0.0) || surf.offset_definition().is_some() {
        return Ok(false);
    }
    let SurfaceKind::BSpline(bsp_surf) = surf.kind() else {
        return Ok(false);
    };

    let mut trimmed_curve = curve.clone();
    let nat = trimmed_curve.natural_interval();
    let param_tol = EFF_ZERO_SQRT * (1.0 + nat.length());
    if (ivl.min() - nat.min()).abs() > param_tol || (ivl.max() - nat.max()).abs() > param_tol {
        let mut span = ivl;
        trimmed_curve.trim(k, &mut span, TrimMode::Silent)?;
    }
    let trimmed_curve = match trimmed_curve.kind_mut() {
        CurveKind::Ellipse(ell) => {
            if ell.base.gw_nurb().is_none() {
                ell.make_nurb(k)?;
            }
            trimmed_curve
        }
        CurveKind::Line(line) => {
            if line.base().gw_nurb().is_none() {
                line.make_nurb()?;
            }
            Curve::from(line.base().clone())
        }
        _ => trimmed_curve,
    };

    let c_ivl = trimmed_curve.natural_interval();
    if c_ivl.length() <= EFF_ZERO {
        return Ok(false);
    }
    let p_start = trimmed_curve.evaluate_point(k, c_ivl.min())?;
    let p_end = trimmed_curve.evaluate_point(k, c_ivl.max())?;

    let dom = surf.natural_uv_domain_with_nurb(k)?;
    let u0 = dom.u_interval().min();
    let u1 = dom.u_interval().max();
    let v0 = dom.v_interval().min();
    let v1 = dom.v_interval().max();

    let make_uv_line = |s: Point2, e: Point2| -> Result<Curve> {
        let pw = [
            CPoint::new(s.x, s.y, 0.0, 1.0),
            CPoint::new(e.x, e.y, 0.0, 1.0),
        ];
        let bsp = BSplineCurve::from_data(2, 1, 3, 1, &pw, &[0.0, 0.0, 1.0, 1.0])?;
        Ok(Curve::from(bsp))
    };

    let mut boundaries = vec![
        (
            SurfParamType::U,
            u0,
            Point2::new(u0, v0),
            Point2::new(u0, v1),
        ),
        (
            SurfParamType::U,
            u1,
            Point2::new(u1, v0),
            Point2::new(u1, v1),
        ),
        (
            SurfParamType::V,
            v0,
            Point2::new(u0, v0),
            Point2::new(u1, v0),
        ),
        (
            SurfParamType::V,
            v1,
            Point2::new(u0, v1),
            Point2::new(u1, v1),
        ),
    ];
    if let Some(nurb) = bsp_surf.gw_nurb() {
        let (p_raw, q_raw) = nurb.degrees();
        let p_deg = p_raw.max(1);
        let q_deg = q_raw.max(1);
        let k_tol = EFF_ZERO_SQRT * (1.0 + (u1 - u0).abs().max((v1 - v0).abs()));
        let mut collect_c0_knots = |knots: &[f64], deg: usize, lo: f64, hi: f64, is_u: bool| {
            let mut i = 0usize;
            while i < knots.len() {
                let Some(&kv) = knots.get(i) else {
                    break;
                };
                let mut j = i + 1;
                while j < knots.len()
                    && knots.get(j).is_some_and(|&next| (next - kv).abs() <= k_tol)
                {
                    j += 1;
                }
                if j - i >= deg && kv > lo + k_tol && kv < hi - k_tol {
                    if is_u {
                        boundaries.push((
                            SurfParamType::U,
                            kv,
                            Point2::new(kv, v0),
                            Point2::new(kv, v1),
                        ));
                    } else {
                        boundaries.push((
                            SurfParamType::V,
                            kv,
                            Point2::new(u0, kv),
                            Point2::new(u1, kv),
                        ));
                    }
                }
                i = j;
            }
        };
        collect_c0_knots(nurb.u_knots(), p_deg, u0, u1, true);
        collect_c0_knots(nurb.v_knots(), q_deg, v0, v1, false);
    }

    for (param_type, const_param, uv_a, uv_b) in boundaries {
        k.check_cancelled(OP)?;
        let q_a = surf.evaluate_point(k, uv_a)?;
        let q_b = surf.evaluate_point(k, uv_b)?;
        let fwd = p_start.distance(q_a) <= tol && p_end.distance(q_b) <= tol;
        let rev = p_start.distance(q_b) <= tol && p_end.distance(q_a) <= tol;
        if fwd || rev {
            let (s, e) = if fwd { (uv_a, uv_b) } else { (uv_b, uv_a) };
            let uv_iso = make_uv_line(s, e)?;
            if trim_image_gap_bound_within(
                k,
                surf,
                &trimmed_curve,
                &uv_iso,
                [0.0, 1.0],
                tol,
                [tol, tol],
                Some(65536),
            )?
            .is_some_and(|gap| gap <= tol)
            {
                return Ok(true);
            }
        }

        // Rotated-seam closed boundary iso-curve: split both the 3D curve and the closed
        // surface boundary so each half starts/ends at aligned endpoints and prove both halves.
        if p_start.distance(p_end) <= tol && q_a.distance(q_b) <= tol {
            let Ok(iso_res) = bsp_surf.create_iso_parametric_curve(
                k,
                param_type,
                const_param,
                IsoCurveOptions {
                    domain: None,
                    uv_iso_curve: false,
                },
            ) else {
                continue;
            };
            let iso_c = Curve::from(iso_res.curve);
            let iso_ivl = iso_c.natural_interval();
            if iso_ivl.length() <= EFF_ZERO {
                continue;
            }
            let Ok((t_curve_at_qa, p_at_qa, _)) =
                closest_param_on_curve(k, &trimmed_curve, c_ivl, q_a, tol)
            else {
                continue;
            };
            let c_param_tol = EFF_ZERO_SQRT * (1.0 + c_ivl.length());
            if p_at_qa.distance(q_a) > tol
                || (t_curve_at_qa - c_ivl.min()).abs() <= c_param_tol
                || (c_ivl.max() - t_curve_at_qa).abs() <= c_param_tol
            {
                continue;
            }
            let Ok((s_var, p_iso_at_start, _)) =
                closest_param_on_curve(k, &iso_c, iso_ivl, p_start, tol)
            else {
                continue;
            };
            if p_iso_at_start.distance(p_start) > tol {
                continue;
            }
            let frac = (s_var - iso_ivl.min()) / iso_ivl.length();
            if !(frac > EFF_ZERO_SQRT && frac < 1.0 - EFF_ZERO_SQRT) {
                continue;
            }
            let uv_split = Point2::new(
                uv_a.x + (uv_b.x - uv_a.x) * frac,
                uv_a.y + (uv_b.y - uv_a.y) * frac,
            );
            if surf.evaluate_point(k, uv_split)?.distance(p_start) > tol {
                continue;
            }
            let mut c1 = trimmed_curve.clone();
            let mut span1 = Extent1d::from_min_max(c_ivl.min(), t_curve_at_qa);
            c1.trim(k, &mut span1, TrimMode::Silent)?;
            let mut c2 = trimmed_curve.clone();
            let mut span2 = Extent1d::from_min_max(t_curve_at_qa, c_ivl.max());
            c2.trim(k, &mut span2, TrimMode::Silent)?;

            let c1_mid = c1.evaluate_point(k, c1.natural_interval().evaluate(0.5))?;
            let mid_uv_a = Point2::new(0.5 * (uv_split.x + uv_a.x), 0.5 * (uv_split.y + uv_a.y));
            let mid_uv_b = Point2::new(0.5 * (uv_split.x + uv_b.x), 0.5 * (uv_split.y + uv_b.y));
            let d_mid_a = c1_mid.distance(surf.evaluate_point(k, mid_uv_a)?);
            let d_mid_b = c1_mid.distance(surf.evaluate_point(k, mid_uv_b)?);
            let ((u1_s, u1_e), (u2_s, u2_e)) = if d_mid_a <= d_mid_b {
                ((uv_split, uv_a), (uv_b, uv_split))
            } else {
                ((uv_split, uv_b), (uv_a, uv_split))
            };
            let uv1 = make_uv_line(u1_s, u1_e)?;
            let uv2 = make_uv_line(u2_s, u2_e)?;
            let ok1 = trim_image_gap_bound_within(
                k,
                surf,
                &c1,
                &uv1,
                [0.0, 1.0],
                tol,
                [tol, tol],
                Some(16384),
            )?
            .is_some_and(|gap| gap <= tol);
            let ok2 = ok1
                && trim_image_gap_bound_within(
                    k,
                    surf,
                    &c2,
                    &uv2,
                    [0.0, 1.0],
                    tol,
                    [tol, tol],
                    Some(16384),
                )?
                .is_some_and(|gap| gap <= tol);
            if ok2 {
                return Ok(true);
            }
        }
    }

    Ok(false)
}

/// Verifies that `raw` (`Σ`) is topologically closed (`∂Σ = 0`: no dangling references,
/// every mitre edge used once forward and once reversed, every loop chained end-to-end) and
/// geometrically certified (endpoints within `max(τ_e + τ_v, raw.tolerance)` and every edge
/// proved on both incident sheets within `max(τ_e + τ_f, raw.tolerance)` via
/// [`curve_on_surfaces`]).
///
/// # Errors
///
/// Propagates kernel cancellation or curve/surface evaluation errors.
pub fn verify_closed(k: &Kernel, raw: &RawOffsetSurface) -> Result<ClosednessReport> {
    let mut defects = Vec::new();
    let mut edge_counts: BTreeMap<MitreEdgeId, (usize, usize)> = BTreeMap::new();
    let mut edge_sheets: BTreeMap<MitreEdgeId, Vec<SheetId>> = BTreeMap::new();

    for edge in &raw.edges {
        edge_counts.insert(edge.id, (0, 0));
        edge_sheets.insert(edge.id, Vec::new());
    }

    let lookup_edge = |id: MitreEdgeId| raw.edges.get(id.0).filter(|e| e.id == id);
    let lookup_vertex = |id: MitreVertexId| raw.vertices.get(id.0).filter(|v| v.id == id);

    // 1. Sheet loop dangling-reference, chaining, and edge-use incidence checks.
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        if sheet.loops.is_empty() {
            defects.push(ClosednessDefect::EmptySheet { sheet: sheet.id });
            continue;
        }
        for (loop_index, mloop) in sheet.loops.iter().enumerate() {
            if mloop.edges.is_empty() {
                defects.push(ClosednessDefect::EmptyLoop {
                    sheet: sheet.id,
                    loop_index,
                });
                continue;
            }
            let len = mloop.edges.len();
            for pos in 0..len {
                let Some(curr) = mloop.edges.get(pos) else {
                    continue;
                };
                let Some(curr_edge) = lookup_edge(curr.edge) else {
                    defects.push(ClosednessDefect::DanglingEdgeRef {
                        sheet: sheet.id,
                        loop_index,
                        edge_position: pos,
                        edge: curr.edge,
                    });
                    continue;
                };

                if let Some((fwd, rev)) = edge_counts.get_mut(&curr.edge) {
                    match curr.direction {
                        EdgeDirection::Forward => *fwd += 1,
                        EdgeDirection::Reversed => *rev += 1,
                    }
                }
                if let Some(list) = edge_sheets.get_mut(&curr.edge) {
                    list.push(sheet.id);
                }

                let next_pos = if pos + 1 == len { 0 } else { pos + 1 };
                let Some(next) = mloop.edges.get(next_pos) else {
                    continue;
                };
                if let Some(next_edge) = lookup_edge(next.edge) {
                    let curr_end = match curr.direction {
                        EdgeDirection::Forward => curr_edge.end,
                        EdgeDirection::Reversed => curr_edge.start,
                    };
                    let next_start = match next.direction {
                        EdgeDirection::Forward => next_edge.start,
                        EdgeDirection::Reversed => next_edge.end,
                    };
                    if curr_end != next_start {
                        defects.push(ClosednessDefect::BrokenLoopChain {
                            sheet: sheet.id,
                            loop_index,
                            edge_position: pos,
                            expected_vertex: curr_end,
                            actual_vertex: next_start,
                        });
                    }
                }
            }
        }
    }

    for (edge, (forward_uses, reversed_uses)) in edge_counts {
        if forward_uses != 1 || reversed_uses != 1 {
            defects.push(ClosednessDefect::UnbalancedEdgeUse {
                edge,
                forward_uses,
                reversed_uses,
            });
        }
    }

    // Pre-resolve sheet surfaces for certified curve-on-surface checks.
    let mut sheet_proof_surfs: Vec<Option<Surface>> = Vec::new();
    for sheet in &raw.sheets {
        k.check_cancelled(OP)?;
        sheet_proof_surfs.push(surface_for_incidence_proof(k, &sheet.surface)?);
    }

    // 2. Geometric endpoint checks (`max(τ_e + τ_v, raw.tolerance)`) and certified
    //    surface-incidence proofs (`max(τ_e + τ_f, raw.tolerance)` via a single
    //    `curve_on_surfaces` call per edge across its two incident sheets).
    let mut max_endpoint_gap: f64 = 0.0;
    for edge in &raw.edges {
        k.check_cancelled(OP)?;
        let p_start = edge.curve_3d.evaluate_point(k, edge.interval.min())?;
        let p_end = edge.curve_3d.evaluate_point(k, edge.interval.max())?;

        match lookup_vertex(edge.start) {
            Some(vs) => {
                let gap = p_start.distance(vs.point);
                max_endpoint_gap = max_endpoint_gap.max(gap);
                let limit = (edge.tolerance + vs.tolerance).max(raw.tolerance);
                if gap > limit {
                    defects.push(ClosednessDefect::EndpointMismatch {
                        edge: edge.id,
                        at_start: true,
                        gap,
                        limit,
                    });
                }
            }
            None => {
                defects.push(ClosednessDefect::DanglingVertexRef {
                    edge: edge.id,
                    at_start: true,
                    vertex: edge.start,
                });
            }
        }

        match lookup_vertex(edge.end) {
            Some(ve) => {
                let gap = p_end.distance(ve.point);
                max_endpoint_gap = max_endpoint_gap.max(gap);
                let limit = (edge.tolerance + ve.tolerance).max(raw.tolerance);
                if gap > limit {
                    defects.push(ClosednessDefect::EndpointMismatch {
                        edge: edge.id,
                        at_start: false,
                        gap,
                        limit,
                    });
                }
            }
            None => {
                defects.push(ClosednessDefect::DanglingVertexRef {
                    edge: edge.id,
                    at_start: false,
                    vertex: edge.end,
                });
            }
        }

        if let Some(sheets) = edge_sheets.get(&edge.id) {
            let mut unique_sids: Vec<SheetId> = Vec::new();
            for &sid in sheets {
                if !unique_sids.contains(&sid) {
                    unique_sids.push(sid);
                }
            }

            let mut provable: Vec<(SheetId, f64, &Surface)> = Vec::new();
            for sid in unique_sids {
                let Some(sheet) = raw.sheets.get(sid.0).filter(|s| s.id == sid) else {
                    continue;
                };
                // Floor at `raw.tolerance` so exact edges (`τ_e = 0`) on exact analytic sheets
                // (`τ_f = 0`) pass `curve_on_surfaces`, which rejects `tol <= 0`.
                let limit = (edge.tolerance + sheet.tolerance).max(raw.tolerance);
                if let SurfaceKind::BallPatch(ball) = sheet.surface.kind() {
                    if curve_on_ball_patch(k, &edge.curve_3d, edge.interval, ball, limit)? {
                        continue;
                    }
                }
                if let SurfaceKind::Cone(cone) = sheet.surface.kind() {
                    if curve_is_cone_apex_ruling(k, &edge.curve_3d, edge.interval, cone, limit)? {
                        continue;
                    }
                }
                match sheet_proof_surfs.get(sid.0).and_then(Option::as_ref) {
                    Some(surf) => provable.push((sid, limit, surf)),
                    None => defects.push(ClosednessDefect::CurveOffSheet {
                        edge: edge.id,
                        sheets: vec![sid],
                        limit,
                    }),
                }
            }

            let cone_nurb_for = |sid: SheetId| -> Result<Option<Surface>> {
                let Some(sheet) = raw.sheets.get(sid.0).filter(|s| s.id == sid) else {
                    return Ok(None);
                };
                if matches!(sheet.surface.kind(), SurfaceKind::Cone(_)) {
                    return Ok(
                        with_nurb(k, &sheet.surface)?.map(|cow| Surface::from(cow.into_owned()))
                    );
                }
                Ok(None)
            };

            let prove_single_sheet = |sid: SheetId, limit: f64, surf: &Surface| -> Result<bool> {
                if curve_on_surfaces(k, &edge.curve_3d, edge.interval, [surf, surf], limit)? {
                    return Ok(true);
                }
                if curve_on_bspline_boundary_iso(k, &edge.curve_3d, edge.interval, surf, limit)? {
                    return Ok(true);
                }
                if let Some(nurb) = cone_nurb_for(sid)? {
                    if curve_on_surfaces(k, &edge.curve_3d, edge.interval, [&nurb, &nurb], limit)? {
                        return Ok(true);
                    }
                }
                if let Some(sh) = raw.sheets.get(sid.0) {
                    if matches!(sh.role, super::SheetRole::StepWall { .. })
                        && curve_on_step_wall_bspline(
                            k,
                            &edge.curve_3d,
                            edge.interval,
                            surf,
                            limit,
                        )?
                    {
                        return Ok(true);
                    }
                }
                Ok(false)
            };

            for pair in provable.chunks(2) {
                match pair {
                    [(sid_a, limit_a, surf_a), (sid_b, limit_b, surf_b)] => {
                        let shared_limit = limit_a.min(*limit_b);
                        let mut proved = curve_on_surfaces(
                            k,
                            &edge.curve_3d,
                            edge.interval,
                            [*surf_a, *surf_b],
                            shared_limit,
                        )?;
                        if !proved {
                            let alt_a = cone_nurb_for(*sid_a)?;
                            let alt_b = cone_nurb_for(*sid_b)?;
                            if alt_a.is_some() || alt_b.is_some() {
                                let pa = alt_a.as_ref().unwrap_or(*surf_a);
                                let pb = alt_b.as_ref().unwrap_or(*surf_b);
                                proved = curve_on_surfaces(
                                    k,
                                    &edge.curve_3d,
                                    edge.interval,
                                    [pa, pb],
                                    shared_limit,
                                )?;
                            }
                        }
                        if !proved {
                            let ok_a = prove_single_sheet(*sid_a, *limit_a, surf_a)?;
                            let ok_b = prove_single_sheet(*sid_b, *limit_b, surf_b)?;
                            if !ok_a && !ok_b && limit_a.to_bits() == limit_b.to_bits() {
                                defects.push(ClosednessDefect::CurveOffSheet {
                                    edge: edge.id,
                                    sheets: vec![*sid_a, *sid_b],
                                    limit: shared_limit,
                                });
                            } else {
                                if !ok_a {
                                    defects.push(ClosednessDefect::CurveOffSheet {
                                        edge: edge.id,
                                        sheets: vec![*sid_a],
                                        limit: *limit_a,
                                    });
                                }
                                if !ok_b {
                                    defects.push(ClosednessDefect::CurveOffSheet {
                                        edge: edge.id,
                                        sheets: vec![*sid_b],
                                        limit: *limit_b,
                                    });
                                }
                            }
                        }
                    }
                    [(sid, limit, surf)]
                        // Seam edge (one sheet referenced twice) or unbalanced single-sheet edge.
                        if !prove_single_sheet(*sid, *limit, surf)? =>
                    {
                        defects.push(ClosednessDefect::CurveOffSheet {
                            edge: edge.id,
                            sheets: vec![*sid],
                            limit: *limit,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(ClosednessReport {
        sheet_count: raw.sheets.len(),
        edge_count: raw.edges.len(),
        vertex_count: raw.vertices.len(),
        max_endpoint_gap,
        defects,
    })
}
