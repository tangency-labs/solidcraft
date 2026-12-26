//! Pure per-edge mitre classification, sharp SSI mitres, certified tangent offsets, and
//! unified ruled step walls for Stage S2 (`Σ`).
//!
//! Upstream: none (solidcore-native, tangency-labs/solidcraft#13827 §1.2 and §6 step 2;
//! Part (b) of the S2 series following Part (a) in #28109).
//!
//! | Rust                        | Upstream                                                       |
//! |-----------------------------|----------------------------------------------------------------|
//! | [`classify_edge_pair`]      | replaces `IsTangentSector` + `IsStepAcrossEdge` dispatch       |
//! | [`plane_plane_line`]        | delegates to `geom::datum::planes_meet`                        |
//! | [`solve_three_planes`]      | delegates to `geom::datum::three_planes`                       |
//! | [`closest_param_on_curve`]  | delegates to `Curve::global_point_solve`                       |
//! | [`sharp_mitre_curves`]      | pure-function form of `MateEdges` SSI + exact plane-plane line |
//! | [`select_curve_for_endpoints`] | endpoint-strict SSI branch selector                         |
//! | [`offset_edge_curve`]       | exact or certified image of an edge on its offset sheet        |
//! | [`trim_curve_between_points`] | exact trim preserving `> 180°` periodic arcs                 |
//! | [`build_step_wall_surface`] | unified `CreateStepWall` + `BuildSideWallOfEdgeuse`            |
//!
//! Deviations: not upstream.
//! - Plane intersections reuse [`solidcore_kernel::geom::datum`] (`planes_meet`,
//!   `three_planes`) with model-scaled [`datum::Tolerances`].
//! - Closest-point inversion reuses [`Curve::global_point_solve`].
//! - All [`eu3::evaluate_binormal`] call sites map normalized fractions through
//!   `edge::interval(brep, edge)` while respecting `eu1::orientation`.
//! - Whole-edge tangency is proved analytically for constant-angle analytic pairs and via
//!   [`crate::offset::curve_on_surfaces::curve_on_surfaces`] against the exact offset
//!   surfaces for general/B-spline pairs so a spline tilting between stations is never
//!   misclassified as tangent.
//! - Every returned offset curve is either exact (`tolerance == 0.0`) or fitted as a smooth
//!   cubic B-spline via [`BSplineCurve::interpolate_points`] (or extracted as an iso-curve of
//!   an S1-certified sheet) and proved on the exact offset surface via `curve_on_surfaces` to
//!   the model tolerance; uncertifiable curves return a typed refusal.
//! - Conic rails (`Ellipse`, `Hyperbola`, `Parabola`) keep their exact rational NURB form in
//!   ruled step walls rather than sampling chord polylines, and `Curve::trim` errors always
//!   propagate.
//! - No executive state; no global state; no input-driven recursion; cancellation is polled
//!   in refinement and branch loops.

use std::collections::BTreeSet;

use solidcore_kernel::curve::curve::p1::GlobalPointSolveOptions;
use solidcore_kernel::curve::curve::{Curve, CurveKind};
use solidcore_kernel::curve::ellipse::{Ellipse, EllipseOptions};
use solidcore_kernel::curve::line::Line;
use solidcore_kernel::error::datum::DatumFailure;
use solidcore_kernel::error::offset::OffsetFailure;
use solidcore_kernel::error::{Failure, Reason, Result, SolidError, SM_ERR};
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::geom::datum;
use solidcore_kernel::geom::extent1d::Extent1d;
use solidcore_kernel::geom::extent2d::Extent2d;
use solidcore_kernel::geom::geom_utility::p2::ContinuityType;
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::tol::model_size_estimate;
use solidcore_kernel::geom::vector2d::{Point2, Vec2};
use solidcore_kernel::geom::vector3d::{Point3, Vec3};
use solidcore_kernel::kernel::Kernel;
use solidcore_kernel::math::{det, EFF_ZERO, EFF_ZERO_SQRT, PI};
use solidcore_kernel::nurbs::b_spline_curve::p1::BSplineCurve;
use solidcore_kernel::nurbs::b_spline_curve_n_lib::TrimMode;
use solidcore_kernel::nurbs::b_spline_surface::p1::{BSplineSurface, SurfParamType};
use solidcore_kernel::nurbs::b_spline_surface::IsoCurveOptions;
use solidcore_kernel::nurbs::b_spline_surface_n_lib::p2::OrientType;
use solidcore_kernel::nurbs::crv_fit::p1::ParamMethod;
use solidcore_kernel::nurbs::math::CPoint;
use solidcore_kernel::offset::construction::sheets::SheetClass;
use solidcore_kernel::query::api_queries::surface_closest_point;
use solidcore_kernel::query::curve_surface_gap::{
    trim_image_gap_bound_within, trim_same_parameter_gap_bound_within,
};
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::plane::Plane;
use solidcore_kernel::surface::side::BoxSide;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p3::with_nurb;
use solidcore_kernel::topology::edge;
use solidcore_kernel::topology::edgeuse::{p1 as eu1, p2 as eu2, p3 as eu3};
use solidcore_kernel::topology::{face, loopuse, vertexuse, Brep, EdgeId, EdgeuseId, VertexId};

use crate::offset::curve_on_surfaces::curve_on_surfaces;

use super::sheets::{
    inward_pointed_cone_apex, offset_analytic_surface, sheet_plane, PreparedSheet,
};
use super::verify::surface_for_incidence_proof;
use super::{MitreKind, MitreOptions};

const OP: &str = "offset::construction::mitres::edges";

/// Maximum adaptive cubic-interpolation refinement passes before refusing an uncertifiable
/// general offset edge curve (spans double from 8 up to 512).
const MAX_OFFSET_CURVE_SPANS: u32 = 512;

#[track_caller]
fn failed(reason: OffsetFailure) -> SolidError {
    Failure::new(OP, reason).with_status(SM_ERR).into_error()
}

/// Builds model-scaled datum tolerances from the kernel's size estimate and `tol`.
pub(super) fn datum_tolerances(k: &Kernel, tol: f64) -> datum::Tolerances {
    let base = datum::Tolerances::of_model(k);
    datum::Tolerances {
        linear: tol.max(EFF_ZERO),
        reach: model_size_estimate(k).max(base.reach),
    }
}

/// Maps a normalized traversal fraction `s ∈ [0, 1]` along `eu` (running from `eu`'s start
/// vertex to `eu`'s end vertex) to the owning edge's curve parameter.
fn edgeuse_param_at_fraction(brep: &Brep, eu: EdgeuseId, s: f64) -> Result<f64> {
    let e_id = eu1::edge(brep, eu)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu }))?;
    let ivl = edge::interval(brep, e_id)?;
    let reversed = eu1::orientation(brep, eu)? == OrientType::Opposite;
    let frac = if reversed { 1.0 - s } else { s };
    Ok(ivl.evaluate(frac))
}

/// Evaluates `eu3::evaluate_binormal` at normalized traversal fraction `s ∈ [0, 1]` along
/// `eu` (mapping `s` through `edge::interval` and honoring `eu1::orientation`).
pub(super) fn eval_binormal_along_eu(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    s: f64,
) -> Result<eu2::BinormalEval> {
    let param = edgeuse_param_at_fraction(brep, eu, s)?;
    eu3::evaluate_binormal(k, brep, eu, param, false, &eu3::BinormalOptions::default())
}

/// Exact or certified offset image of an input edgeuse on its S1 offset sheet (`e + d n`).
#[derive(Debug, Clone)]
pub struct OffsetEdgeCurve {
    /// Trimmed 3D curve oriented along the input edgeuse (`start -> end`).
    pub curve: Curve,
    /// Parameter interval of `curve`.
    pub interval: Extent1d,
    /// Upper bound `τ_e` actually proved for `curve` (`0.0` when exact on the offset sheet;
    /// otherwise the tolerance proved by [`curve_on_surfaces`] or inherited from the input edge,
    /// never sharper than what was proved).
    pub tolerance: f64,
}

/// Checks whether two surfaces are identical `BSplineSurface` NURBS nets (within `tol` on
/// control points and knot vectors).
fn same_bspline_surface(a: &Surface, b: &Surface, tol: f64) -> bool {
    let (SurfaceKind::BSpline(ba), SurfaceKind::BSpline(bb)) = (a.kind(), b.kind()) else {
        return false;
    };
    let (Some(na), Some(nb)) = (ba.gw_nurb(), bb.gw_nurb()) else {
        return false;
    };
    na.equals(nb, tol, EFF_ZERO_SQRT)
}

/// Whether the geometric pair `(sheet_a.source_surface, sheet_b.source_surface)` along
/// `edge_curve` has a constant dihedral angle across the entire edge, so point-station
/// tangency proves whole-edge tangency analytically.
fn has_analytically_constant_dihedral(
    surf_a: &Surface,
    surf_b: &Surface,
    edge_curve: &Curve,
) -> bool {
    match (surf_a.kind(), surf_b.kind(), edge_curve.kind()) {
        // Two planes always have constant normals; a cone/cylinder ruling is a straight line
        // with a constant surface normal along it.
        (SurfaceKind::Plane(_), SurfaceKind::Plane(_), _)
        | (
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_),
            SurfaceKind::Plane(_) | SurfaceKind::Cone(_),
            CurveKind::Line(_),
        ) => true,
        // Coaxial surfaces of revolution (or a plane perpendicular to the axis) meeting along
        // a circular iso-curve have a constant angle between their normals around the circle.
        (a, b, CurveKind::Ellipse(ell)) if ell.is_circle_class() => {
            let Ok(circle_axis) = ell.position().z_axis().unitize() else {
                return false;
            };
            let aligned = |kind: &SurfaceKind| match kind {
                SurfaceKind::Plane(pl) => pl
                    .position()
                    .z_axis()
                    .unitize()
                    .is_ok_and(|n| n.dot(circle_axis).abs() > 1.0 - EFF_ZERO_SQRT),
                SurfaceKind::Cone(c) => c
                    .rev
                    .position
                    .z_axis()
                    .unitize()
                    .is_ok_and(|n| n.dot(circle_axis).abs() > 1.0 - EFF_ZERO_SQRT),
                SurfaceKind::Torus(t) => t
                    .base
                    .position
                    .z_axis()
                    .unitize()
                    .is_ok_and(|n| n.dot(circle_axis).abs() > 1.0 - EFF_ZERO_SQRT),
                SurfaceKind::Sphere(s) => {
                    let c_to_o = ell.position().origin() - s.base().position.origin();
                    let radial = c_to_o - circle_axis * c_to_o.dot(circle_axis);
                    radial.length() <= EFF_ZERO_SQRT * (1.0 + s.radius())
                }
                SurfaceKind::BallPatch(bp) => {
                    let c_to_o = ell.position().origin() - bp.centre();
                    let radial = c_to_o - circle_axis * c_to_o.dot(circle_axis);
                    radial.length() <= EFF_ZERO_SQRT * (1.0 + bp.radius())
                }
                _ => false,
            };
            aligned(a) && aligned(b)
        }
        _ => false,
    }
}

/// Builds a surface suitable for `curve_on_surfaces` representing `sheet`'s source surface
/// displaced by `displacement` along `sheet`'s outward normal.
fn proof_surface_at_displacement(
    k: &Kernel,
    sheet: &PreparedSheet,
    displacement: f64,
    tol: f64,
) -> Result<Option<Surface>> {
    if (displacement - sheet.displacement).abs() <= tol * EFF_ZERO_SQRT {
        return surface_for_incidence_proof(k, &sheet.base_surface);
    }
    let face_sign = if sheet.source_fu_opposite { -1.0 } else { 1.0 };
    let signed_surf_d = face_sign * displacement;
    if let Some((surf, _)) =
        offset_analytic_surface(k, &sheet.source_surface, signed_surf_d, displacement)?
    {
        return surface_for_incidence_proof(k, &surf);
    }
    if let Some(def) = sheet.source_surface.offset_definition() {
        if matches!(def.base().kind(), SurfaceKind::BSpline(_))
            && def.base().procedural_definition().is_none()
        {
            let exact = OffsetSurface::new(
                k,
                def.distance() + signed_surf_d,
                def.base().clone(),
                true,
                SS_UNKNOWN,
            )?;
            return Ok(Some(Surface::from(exact)));
        }
        return Ok(None);
    }
    if sheet.source_surface.procedural_definition().is_some() {
        return Ok(None);
    }
    if matches!(sheet.source_surface.kind(), SurfaceKind::BSpline(_)) {
        let exact = OffsetSurface::new(
            k,
            signed_surf_d,
            sheet.source_surface.clone(),
            true,
            SS_UNKNOWN,
        )?;
        return Ok(Some(Surface::from(exact)));
    }
    Ok(None)
}

/// Whether the two faces of an edge (its uses `eu_a`, `eu_b`) turn sharply across it: the
/// kernel's tangent-sector test fails at `tangency_tol_rad`, or their normals part by more than
/// it at any of five stations along the edge, each compared at one edge parameter. The fast
/// reject of [`classify_edge_pair`], which proves the edges this passes tangent or not; the
/// joined sheet offset (tangency-labs/solidcraft#32027) sends a sheet with one such edge to the
/// construction.
///
/// # Errors
///
/// Propagates kernel cancellation, missing edge topology and binormal errors.
pub fn edge_turns_sharply(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    tangency_tol_rad: f64,
) -> Result<bool> {
    let e_id = eu1::edge(brep, eu_a)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }))?;
    let orig_ivl = edge::interval(brep, e_id)?;
    let tol_deg = tangency_tol_rad.abs() * 180.0 / PI;
    if !eu2::is_tangent_sector(k, brep, eu_a, tol_deg, false, true)? {
        return Ok(true);
    }
    let cos_thresh = det::cos(tangency_tol_rad.abs());
    let binorm_opts = eu3::BinormalOptions::default();
    for frac in [0.0, 0.25, 0.5, 0.75, 1.0] {
        k.check_cancelled(OP)?;
        // Evaluate BOTH edgeuses at the same edge curve parameter so they are compared at the
        // same physical point along the shared edge.
        let param = orig_ivl.evaluate(frac);
        let eval_a = eu3::evaluate_binormal(k, brep, eu_a, param, false, &binorm_opts)?;
        let eval_b = eu3::evaluate_binormal(k, brep, eu_b, param, false, &binorm_opts)?;
        let na = eval_a.face_normal.unitize()?;
        let nb = eval_b.face_normal.unitize()?;
        if na.dot(nb) < cos_thresh {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether any edge between two faces of `brep` turns sharply ([`edge_turns_sharply`]), each
/// edge's two uses paired as Stage S2 pairs them: a use in a face's outer faceuse with its
/// radial use, taken in the other face's outer faceuse. A sheet with no such edge offsets face
/// by face exactly; one with an edge here goes to the construction (#32027).
///
/// # Errors
///
/// Propagates kernel cancellation, missing topology and binormal errors.
pub fn brep_turns_sharply(k: &Kernel, brep: &mut Brep, tangency_tol_rad: f64) -> Result<bool> {
    let mut seen = BTreeSet::new();
    for f in brep.face_list().to_vec() {
        k.check_cancelled(OP)?;
        let Some(fu) = face::p2::outer_faceuse(brep, f)?.or(brep.face(f)?.faceuse) else {
            continue;
        };
        for lu in brep.faceuse(fu)?.loopuses.clone() {
            if !loopuse::is_edge_loopuse(brep, lu)? {
                continue;
            }
            for eu_a in eu1::loopuse_edgeuses(brep, lu)? {
                let (Some(e), Some(eu_b)) = (eu1::edge(brep, eu_a)?, eu1::radial(brep, eu_a)?)
                else {
                    continue;
                };
                // A lamina edge has no other face; each edge between two faces once.
                let Some(fb) = eu1::face(brep, eu_b)? else {
                    continue;
                };
                if fb == f || !seen.insert(e) {
                    continue;
                }
                let fu_b = face::p2::outer_faceuse(brep, fb)?.or(brep.face(fb)?.faceuse);
                let eu_b = if eu1::faceuse(brep, eu_b)? == fu_b {
                    eu_b
                } else {
                    eu1::mate(brep, eu_b)?.unwrap_or(eu_b)
                };
                if edge_turns_sharply(k, brep, eu_a, eu_b, tangency_tol_rad)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Classifies a manifold edge between `eu_a` (on `sheet_a`) and `eu_b` (on `sheet_b`).
///
/// Uses `edge::interval` to map stations into the edge's real parameter range, checks
/// [`eu2::is_tangent_sector`] for fast rejection of sharp edges, and proves whole-edge
/// tangency analytically (for constant-dihedral analytic pairs) or via
/// [`curve_on_surfaces`] against the exact offset sheets (for general/B-spline pairs) so a
/// face that tilts between stations is classified as [`MitreKind::Sharp`].
///
/// # Errors
///
/// Propagates kernel cancellation, missing edge/curve topology, or binormal/offset errors.
#[allow(clippy::too_many_arguments)]
pub fn classify_edge_pair(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    tol: f64,
    options: &MitreOptions,
) -> Result<MitreKind> {
    if sheet_a.id == sheet_b.id {
        return Ok(MitreKind::Seam);
    }

    let e_id = eu1::edge(brep, eu_a)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }))?;
    let orig_curve = brep
        .edge(e_id)?
        .curve
        .clone()
        .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(e_id) }))?;

    // 1. Fast reject via solidcore's own tangent-sector test + mapped-parameter normal check.
    if edge_turns_sharply(k, brep, eu_a, eu_b, options.tangency_tol_rad)? {
        return Ok(MitreKind::Sharp);
    }

    let equal_disp = (sheet_a.displacement - sheet_b.displacement).abs() <= tol;

    // 2. Whole-edge tangency proof (not point sampling alone): constant-dihedral analytic
    //    pairs and identical NURBS nets are proved analytically; general/B-spline pairs must
    //    prove via rounded interval arithmetic (`curve_on_surfaces`) that the displaced edge
    //    lies on BOTH exact offset surfaces at a common nonzero displacement across the whole
    //    edge interval, even when both sheets have zero displacement.
    if !has_analytically_constant_dihedral(
        &sheet_a.source_surface,
        &sheet_b.source_surface,
        &orig_curve,
    ) && !same_bspline_surface(&sheet_a.source_surface, &sheet_b.source_surface, tol)
    {
        let (moved_eu, moved_sheet, partner_sheet) =
            if sheet_a.displacement.abs() >= sheet_b.displacement.abs() {
                (eu_a, sheet_a, sheet_b)
            } else {
                (eu_b, sheet_b, sheet_a)
            };
        let d_test = if moved_sheet.displacement.abs() > tol {
            moved_sheet.displacement
        } else {
            // Synthetic nonzero test displacement scaled to model tolerance so a spline that
            // tilts between sample stations separates from its partner's exact offset surface.
            (tol * 1.0e4).max(0.1)
        };
        let proof_moved = proof_surface_at_displacement(k, moved_sheet, d_test, tol)?;
        let proof_partner = proof_surface_at_displacement(k, partner_sheet, d_test, tol)?;
        let proved = match (proof_moved.as_ref(), proof_partner.as_ref()) {
            (Some(sa), Some(sb)) => {
                match offset_curve_for_tangency_proof(
                    k,
                    brep,
                    moved_eu,
                    moved_sheet,
                    d_test,
                    sa,
                    tol,
                )? {
                    Some(off) => {
                        // Normal tilt `<= tangency_tol_rad` over displacement `d_test` moves the
                        // offset curve off the partner offset surface by at most
                        // `|d_test| * (1 - cos(α))` (plus curve/sheet tolerances).
                        let tilt_margin =
                            d_test.abs() * (1.0 - det::cos(options.tangency_tol_rad.abs()));
                        let limit = (off.tolerance
                            + moved_sheet.tolerance.max(partner_sheet.tolerance)
                            + tilt_margin)
                            .max(tol);
                        curve_on_surfaces(k, &off.curve, off.interval, [sa, sb], limit)?
                    }
                    None => false,
                }
            }
            _ => false,
        };
        if !proved {
            return Ok(MitreKind::Sharp);
        }
    }

    if equal_disp {
        Ok(MitreKind::TangentSame)
    } else if tangent_curved_open_mitre_curves(k, brep, eu_a, eu_b, sheet_a, sheet_b, tol, options)?
        .is_some()
    {
        Ok(MitreKind::Sharp)
    } else {
        Ok(MitreKind::StepWall)
    }
}

/// Classifies the dihedral convexity of a shared edge `(eu_a, eu_b)`:
/// `+1` for convex (`n_b · (-b_a) > sin(tangency_tol)`), `-1` for concave
/// (`n_b · (-b_a) < -sin(tangency_tol)`), and `0` for tangent/flat or non-shared edges.
pub(super) fn edge_pair_convexity(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    tangency_tol_rad: f64,
) -> Result<i8> {
    let Some(ea) = eu1::edge(brep, eu_a)? else {
        return Ok(0);
    };
    let Some(eb) = eu1::edge(brep, eu_b)? else {
        return Ok(0);
    };
    if ea != eb {
        return Ok(0);
    }
    let ivl = edge::interval(brep, ea)?;
    let mid = ivl.evaluate(0.5);
    let opts = eu3::BinormalOptions::default();
    let eval_a = eu3::evaluate_binormal(k, brep, eu_a, mid, false, &opts)?;
    let eval_b = eu3::evaluate_binormal(k, brep, eu_b, mid, false, &opts)?;
    let Ok(outward_a) = (-eval_a.binormal).unitize() else {
        return Ok(0);
    };
    let Ok(nb) = eval_b.face_normal.unitize() else {
        return Ok(0);
    };
    let sin_thresh = det::sin(tangency_tol_rad.abs().min(PI * 0.5));
    let dot = nb.dot(outward_a);
    if dot > sin_thresh {
        Ok(1)
    } else if dot < -sin_thresh {
        Ok(-1)
    } else {
        Ok(0)
    }
}

pub(super) type OpenCurvedMitreResult = (Vec<(Curve, Extent1d)>, Point3);

/// When an unmoved non-planar open face (`|d| <= tol`) meets a moved offset sheet (`|d| > tol`)
/// along a tangent edge, intersects `open_sheet.base_surface` with `moved_sheet.extended_surface`
/// and keeps branches strictly on the open face's interior side (`binormal` half-space).
#[allow(clippy::too_many_arguments)]
pub(super) fn tangent_curved_open_mitre_curves(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    eu_b: EdgeuseId,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    tol: f64,
    options: &MitreOptions,
) -> Result<Option<OpenCurvedMitreResult>> {
    let (open_eu, open_sheet, moved_sheet) =
        if sheet_a.displacement.abs() <= tol && sheet_b.displacement.abs() > tol {
            (eu_a, sheet_a, sheet_b)
        } else if sheet_b.displacement.abs() <= tol && sheet_a.displacement.abs() > tol {
            (eu_b, sheet_b, sheet_a)
        } else {
            return Ok(None);
        };
    if open_sheet.base_surface.is_planar(k, tol)?.is_planar {
        return Ok(None);
    }

    let Some(e_id) = eu1::edge(brep, open_eu)? else {
        return Ok(None);
    };
    let mid_param = edge::interval(brep, e_id)?.mid();
    let binorm_opts = eu3::BinormalOptions::default();
    let eval_a = eu3::evaluate_binormal(k, brep, eu_a, mid_param, false, &binorm_opts)?;
    let eval_b = eu3::evaluate_binormal(k, brep, eu_b, mid_param, false, &binorm_opts)?;
    let na = eval_a.face_normal.unitize()?;
    let nb = eval_b.face_normal.unitize()?;
    if na.dot(nb) < det::cos(options.tangency_tol_rad.abs()) {
        return Ok(None);
    }

    let eval_open = if open_eu == eu_a { eval_a } else { eval_b };
    let orig_mid = eval_open.point;
    let Ok(inward_dir) = eval_open.binormal.unitize() else {
        return Ok(None);
    };
    let probe_mid = orig_mid + inward_dir * moved_sheet.displacement.abs();
    let span_hint = moved_sheet.displacement.abs().max(1.0);

    let mut open_probe = open_sheet.clone();
    open_probe.extended_surface = open_sheet.base_surface.clone();
    let curves = match sharp_mitre_curves(
        k,
        &open_probe,
        moved_sheet,
        probe_mid,
        span_hint,
        tol,
        options,
    ) {
        Ok(c) => c,
        Err(e) if e.is_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };

    let mut on_open_side: Vec<(Curve, Extent1d)> = Vec::new();
    let mut best_mid: Option<(f64, Point3)> = None;
    for (c, ivl) in curves {
        k.check_cancelled(OP)?;
        let cm = c.evaluate_point(k, ivl.mid())?;
        if (cm - orig_mid).dot(inward_dir) > tol * tol {
            let d = cm.distance(probe_mid);
            if best_mid.is_none_or(|(bd, _)| d < bd) {
                best_mid = Some((d, cm));
            }
            on_open_side.push((c, ivl));
        }
    }
    match (on_open_side.is_empty(), best_mid) {
        (false, Some((_, chosen_mid))) => Ok(Some((on_open_side, chosen_mid))),
        _ => Ok(None),
    }
}

/// Builds the displaced edge curve at `d_test` along `eu` for whole-edge tangency proof.
fn offset_curve_for_tangency_proof(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    sheet: &PreparedSheet,
    d_test: f64,
    proof_moved: &Surface,
    tol: f64,
) -> Result<Option<OffsetEdgeCurve>> {
    if (d_test - sheet.displacement).abs() <= tol * EFF_ZERO_SQRT {
        return match offset_edge_curve(k, brep, eu, sheet, tol) {
            Ok(off) => Ok(Some(off)),
            Err(e) if e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        };
    }

    // Synthetic nonzero `d_test` (when both faces have `displacement == 0`): build exact
    // displaced curve where analytic/linear/circular, or fit+certify against `proof_moved`.
    let e_id = eu1::edge(brep, eu)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu }))?;
    let e_orient = eu1::orientation(brep, eu)?;
    let orig_curve = brep
        .edge(e_id)?
        .curve
        .clone()
        .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(e_id) }))?;
    let orig_ivl = edge::interval(brep, e_id)?;
    let input_edge_tol = edge::tolerance(brep, e_id)?.max(0.0);

    if let Some((_, n_out)) = sheet_plane(sheet) {
        let (curve, interval) = translate_curve(
            k,
            &orig_curve,
            orig_ivl,
            n_out * d_test,
            e_orient == OrientType::Opposite,
        )?;
        return Ok(Some(OffsetEdgeCurve {
            curve,
            interval,
            tolerance: 0.0,
        }));
    }

    let b0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let bm = eval_binormal_along_eu(k, brep, eu, 0.5)?;
    let b1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;
    let n0 = b0.face_normal.unitize()?;
    let nm = bm.face_normal.unitize()?;
    let n1 = b1.face_normal.unitize()?;
    if n0.dot(nm) > 1.0 - EFF_ZERO_SQRT && n0.dot(n1) > 1.0 - EFF_ZERO_SQRT {
        let chord = b1.point - b0.point;
        let len = chord.length();
        let straight = len > tol && (bm.point - b0.point).cross(chord).length() <= tol * len;
        if straight {
            let line = Curve::from(Line::from_points(
                b0.point + n0 * d_test,
                b1.point + n1 * d_test,
                3,
            ));
            let ivl = line.natural_interval();
            if curve_on_surfaces(k, &line, ivl, [proof_moved, proof_moved], tol)? {
                return Ok(Some(OffsetEdgeCurve {
                    curve: line,
                    interval: ivl,
                    tolerance: 0.0,
                }));
            }
        }
    }

    if let Some(ell) = curve_as_circle(k, &orig_curve)? {
        if let Some((curve, interval)) =
            try_exact_offset_circle(k, brep, eu, &ell, None, d_test, Some(proof_moved), tol, tol)?
        {
            return Ok(Some(OffsetEdgeCurve {
                curve,
                interval,
                tolerance: 0.0,
            }));
        }
    }

    match fit_and_certify_offset_curve(
        k,
        brep,
        eu,
        &orig_curve,
        orig_ivl,
        input_edge_tol,
        sheet,
        d_test,
        Some(proof_moved),
        tol,
        tol,
    ) {
        Ok(off) => Ok(Some(off)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Exact intersection line of two non-parallel planes `(p1, n1)` and `(p2, n2)` passing near
/// `anchor`, with length covering `[anchor - span, anchor + span]`.
///
/// Delegates plane-plane intersection to [`datum::planes_meet`] using model-scaled
/// [`datum::Tolerances`]. Returns `Ok(None)` when the planes are parallel within model
/// tolerance.
///
/// # Errors
///
/// Propagates non-finite or zero-normal input errors from [`datum::Plane::from_normal`].
#[allow(clippy::too_many_arguments)]
pub fn plane_plane_line(
    k: &Kernel,
    p1: Point3,
    n1: Vec3,
    p2: Point3,
    n2: Vec3,
    anchor: Point3,
    span: f64,
    tol: f64,
) -> Result<Option<Line>> {
    let dtol = datum_tolerances(k, tol);
    let plane1 = datum::Plane::from_normal(p1, n1)?;
    let plane2 = datum::Plane::from_normal(p2, n2)?;
    let line = match datum::planes_meet(&plane1, &plane2, &dtol) {
        Ok(l) => l,
        Err(ref e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Datum(DatumFailure::ParallelPlanes))
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let dir = line.direction;
    let proj = (anchor - line.origin).dot(dir);
    let pt = line.origin + dir * proj;
    let half = span.abs().max(tol * 100.0).max(1.0);
    Ok(Some(Line::from_points(pt - dir * half, pt + dir * half, 3)))
}

/// Exact common point of three planes `(p1, n1)`, `(p2, n2)`, `(p3, n3)` via
/// [`datum::three_planes`] using model-scaled [`datum::Tolerances`].
///
/// Returns `Ok(None)` when any two planes are parallel or the third plane is parallel to the
/// intersection line of the first two.
///
/// # Errors
///
/// Propagates non-finite or zero-normal input errors from [`datum::Plane::from_normal`].
#[allow(clippy::too_many_arguments)]
pub fn solve_three_planes(
    k: &Kernel,
    p1: Point3,
    n1: Vec3,
    p2: Point3,
    n2: Vec3,
    p3: Point3,
    n3: Vec3,
    tol: f64,
) -> Result<Option<Point3>> {
    let dtol = datum_tolerances(k, tol);
    let plane1 = datum::Plane::from_normal(p1, n1)?;
    let plane2 = datum::Plane::from_normal(p2, n2)?;
    let plane3 = datum::Plane::from_normal(p3, n3)?;
    match datum::three_planes(&plane1, &plane2, &plane3, &dtol) {
        Ok(pt) => Ok(Some(pt)),
        Err(ref e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Datum(
                    DatumFailure::ParallelPlanes | DatumFailure::ParallelLines
                ))
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Evaluates the closest point on `curve` over `interval` to `target` via
/// [`Curve::global_point_solve`], returning `(parameter, point, distance)`.
///
/// # Errors
///
/// Propagates solver/evaluation errors or returns a typed [`OffsetFailure::Defect`] when
/// `global_point_solve` yields no solution.
pub fn closest_param_on_curve(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    target: Point3,
    tol: f64,
) -> Result<(f64, Point3, f64)> {
    let solve_tol = tol.max(EFF_ZERO);
    let sols = curve.global_point_solve(
        k,
        &interval,
        SolverOperation::Minimize,
        target,
        solve_tol,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<NoObject>::default(),
    )?;
    if let Some(sol) = sols.get(0) {
        let t = sol.start.param(0)?;
        let p = curve.evaluate_point(k, t)?;
        return Ok((t, p, p.distance(target)));
    }
    // Fallback when `global_point_solve` yields no candidate (e.g. tiny or periodic spline
    // intervals): bracket via uniform sampling over `interval` and refine by golden-section
    // search using exact `curve.evaluate_point`.
    let t_min = interval.min();
    let t_max = interval.max();
    if !(t_min.is_finite() && t_max.is_finite()) {
        return Err(failed(OffsetFailure::Defect {
            why: "Curve::global_point_solve returned no closest-point solution",
        }));
    }
    let samples: usize = 32;
    let span = t_max - t_min;
    if span <= EFF_ZERO {
        let p = curve.evaluate_point(k, t_min)?;
        return Ok((t_min, p, p.distance(target)));
    }
    let mut best_i: usize = 0;
    let mut best_t = t_min;
    let mut best_p = curve.evaluate_point(k, t_min)?;
    let mut best_d = best_p.distance(target);
    for i in 1..=samples {
        let t = t_min + span * (i as f64 / samples as f64);
        let p = curve.evaluate_point(k, t)?;
        let d = p.distance(target);
        if d < best_d {
            best_i = i;
            best_t = t;
            best_p = p;
            best_d = d;
        }
    }
    let step = span / samples as f64;
    let mut a = if best_i == 0 {
        t_min
    } else {
        (best_t - step).max(t_min)
    };
    let mut b = if best_i == samples {
        t_max
    } else {
        (best_t + step).min(t_max)
    };
    let phi = 0.618_033_988_749_894_9_f64;
    let mut c = b - phi * (b - a);
    let mut d_param = a + phi * (b - a);
    let mut pc = curve.evaluate_point(k, c)?;
    let mut pd = curve.evaluate_point(k, d_param)?;
    let mut fc = pc.distance(target);
    let mut fd = pd.distance(target);
    for _ in 0..32usize {
        if (b - a) <= EFF_ZERO * span.max(1.0) {
            break;
        }
        if fc < fd {
            b = d_param;
            d_param = c;
            pd = pc;
            fd = fc;
            c = b - phi * (b - a);
            pc = curve.evaluate_point(k, c)?;
            fc = pc.distance(target);
        } else {
            a = c;
            c = d_param;
            pc = pd;
            fc = fd;
            d_param = a + phi * (b - a);
            pd = curve.evaluate_point(k, d_param)?;
            fd = pd.distance(target);
        }
    }
    for (t_cand, p_cand, d_cand) in [(c, pc, fc), (d_param, pd, fd)] {
        if d_cand < best_d {
            best_t = t_cand;
            best_p = p_cand;
            best_d = d_cand;
        }
    }
    Ok((best_t, best_p, best_d))
}

fn bspline_end_tangent(bsp: &BSplineCurve, at_end: bool) -> Option<Vec3> {
    let ivl = bsp.natural_interval();
    let t = if at_end { ivl.max() } else { ivl.min() };
    let derivs = bsp.evaluate(t, 1, at_end, true).ok()?;
    let tan = derivs.get(1).copied()?;
    tan.unitize().ok()
}

fn curve_end_tangent(k: &Kernel, curve: &Curve, at_end: bool) -> Option<Vec3> {
    let ivl = curve.natural_interval();
    let t = if at_end { ivl.max() } else { ivl.min() };
    let derivs = curve.evaluate(k, t, 1, at_end, true).ok()?;
    let tan = derivs.get(1).copied()?;
    tan.unitize().ok()
}

fn chain_open_ellipses(
    k: &Kernel,
    mut open_ellipses: Vec<Ellipse>,
    join_tol: f64,
    ready: &mut Vec<Curve>,
) -> Result<()> {
    let mut failed_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    while open_ellipses.len() >= 2 {
        k.check_cancelled(OP)?;
        let mut best: Option<(bool, f64, usize, usize, u64, u64)> = None;

        for (i, a) in open_ellipses.iter().enumerate() {
            k.check_cancelled(OP)?;
            let a_curve = Curve::from(a.clone());
            let a_ivl = a_curve.natural_interval();
            let a_pts = [
                (0u64, a_curve.evaluate_point(k, a_ivl.min())?),
                (1u64, a_curve.evaluate_point(k, a_ivl.max())?),
            ];
            let a_tans = [
                curve_end_tangent(k, &a_curve, false),
                curve_end_tangent(k, &a_curve, true),
            ];
            for (j, b) in open_ellipses.iter().enumerate().skip(i + 1) {
                if failed_pairs.contains(&(i, j)) {
                    continue;
                }
                let b_curve = Curve::from(b.clone());
                let b_ivl = b_curve.natural_interval();
                let b_pts = [
                    (0u64, b_curve.evaluate_point(k, b_ivl.min())?),
                    (1u64, b_curve.evaluate_point(k, b_ivl.max())?),
                ];
                let b_tans = [
                    curve_end_tangent(k, &b_curve, false),
                    curve_end_tangent(k, &b_curve, true),
                ];
                for &(this_at_end, pa) in &a_pts {
                    let ta_opt = if this_at_end == 1 {
                        a_tans.get(1)
                    } else {
                        a_tans.first()
                    }
                    .and_then(|t| *t);
                    for &(other_at_end, pb) in &b_pts {
                        let gap = pa.distance(pb);
                        if gap > join_tol {
                            continue;
                        }
                        let tb_opt = if other_at_end == 1 {
                            b_tans.get(1)
                        } else {
                            b_tans.first()
                        }
                        .and_then(|t| *t);
                        let non_smooth = match (ta_opt, tb_opt) {
                            (Some(ta), Some(tb)) => {
                                let dir_a = if this_at_end == 1 { ta } else { -ta };
                                let into_b = if other_at_end == 1 { -tb } else { tb };
                                dir_a.dot(into_b) < 0.0
                            }
                            _ => false,
                        };
                        let replace = match best {
                            None => true,
                            Some((best_non_smooth, best_gap, _, _, _, _)) => {
                                (non_smooth, gap) < (best_non_smooth, best_gap)
                            }
                        };
                        if replace {
                            best = Some((non_smooth, gap, i, j, this_at_end, other_at_end));
                        }
                    }
                }
            }
        }

        let Some((_, _, best_i, best_j, this_at_end, other_at_end)) = best else {
            break;
        };
        let (Some(mut a_ell), Some(b_ell)) = (
            open_ellipses.get(best_i).cloned(),
            open_ellipses.get(best_j).cloned(),
        ) else {
            break;
        };
        match a_ell.join_with(
            k,
            this_at_end,
            &Curve::from(b_ell),
            other_at_end,
            Some(join_tol),
            None,
        ) {
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(()) => {
                let mut next_open = Vec::new();
                for (idx, item) in open_ellipses.into_iter().enumerate() {
                    if idx != best_i && idx != best_j {
                        next_open.push(item);
                    }
                }
                let j_curve = Curve::from(a_ell.clone());
                let j_ivl = j_curve.natural_interval();
                let jp0 = j_curve.evaluate_point(k, j_ivl.min())?;
                let jp1 = j_curve.evaluate_point(k, j_ivl.max())?;
                if a_ell.anal_domain.length() >= 360.0 - EFF_ZERO_SQRT
                    || jp0.distance(jp1) <= join_tol
                {
                    ready.push(j_curve);
                } else {
                    next_open.push(a_ell);
                }
                open_ellipses = next_open;
                failed_pairs.clear();
            }
            Err(_) => {
                failed_pairs.insert((best_i, best_j));
            }
        }
    }

    for ell in open_ellipses {
        ready.push(Curve::from(ell));
    }
    Ok(())
}

fn chain_open_lines(
    k: &Kernel,
    mut open_lines: Vec<Line>,
    join_tol: f64,
    ready: &mut Vec<Curve>,
) -> Result<()> {
    let mut failed_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    while open_lines.len() >= 2 {
        k.check_cancelled(OP)?;
        let mut best: Option<(f64, usize, usize, u64, u64)> = None;

        for (i, a) in open_lines.iter().enumerate() {
            k.check_cancelled(OP)?;
            let a_curve = Curve::from(a.clone());
            let a_ivl = a_curve.natural_interval();
            let pa0 = a_curve.evaluate_point(k, a_ivl.min())?;
            let pa1 = a_curve.evaluate_point(k, a_ivl.max())?;
            let Some(ta) = (pa1 - pa0).unitize().ok() else {
                continue;
            };
            let a_pts = [(0u64, pa0), (1u64, pa1)];
            for (j, b) in open_lines.iter().enumerate().skip(i + 1) {
                if failed_pairs.contains(&(i, j)) {
                    continue;
                }
                let b_curve = Curve::from(b.clone());
                let b_ivl = b_curve.natural_interval();
                let pb0 = b_curve.evaluate_point(k, b_ivl.min())?;
                let pb1 = b_curve.evaluate_point(k, b_ivl.max())?;
                let Some(tb) = (pb1 - pb0).unitize().ok() else {
                    continue;
                };
                let b_pts = [(0u64, pb0), (1u64, pb1)];
                for &(this_at_end, pa) in &a_pts {
                    let dir_a = if this_at_end == 1 { ta } else { -ta };
                    for &(other_at_end, pb) in &b_pts {
                        let gap = pa.distance(pb);
                        if gap > join_tol {
                            continue;
                        }
                        let into_b = if other_at_end == 1 { -tb } else { tb };
                        if dir_a.dot(into_b) < 0.99 {
                            continue;
                        }
                        if best.is_none_or(|(best_gap, _, _, _, _)| gap < best_gap) {
                            best = Some((gap, i, j, this_at_end, other_at_end));
                        }
                    }
                }
            }
        }

        let Some((_, best_i, best_j, this_at_end, other_at_end)) = best else {
            break;
        };
        let (Some(mut a_line), Some(b_line)) = (
            open_lines.get(best_i).cloned(),
            open_lines.get(best_j).cloned(),
        ) else {
            break;
        };
        match a_line.join_with(
            this_at_end,
            &Curve::from(b_line),
            other_at_end,
            Some(join_tol),
        ) {
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(()) => {
                let mut next_open = Vec::new();
                for (idx, item) in open_lines.into_iter().enumerate() {
                    if idx != best_i && idx != best_j {
                        next_open.push(item);
                    }
                }
                next_open.push(a_line);
                open_lines = next_open;
                failed_pairs.clear();
            }
            Err(_) => {
                failed_pairs.insert((best_i, best_j));
            }
        }
    }

    for line in open_lines {
        ready.push(Curve::from(line));
    }
    Ok(())
}

/// Joins open SSI branches (`BSplineCurve`, open `Ellipse` arcs, and collinear `Line` segments)
/// whose endpoints meet within `tol * 10.0` (e.g. closed or partial cylinder/plane SSI loops
/// split at a periodic surface seam) into maximal/closed curves while preserving already-closed
/// and non-joinable branches.
fn chain_open_ssi_branches(k: &Kernel, curves: Vec<Curve>, tol: f64) -> Result<Vec<Curve>> {
    let join_tol = tol * 10.0;
    let mut ready: Vec<Curve> = Vec::new();
    let mut open: Vec<BSplineCurve> = Vec::new();
    let mut open_ellipses: Vec<Ellipse> = Vec::new();
    let mut open_lines: Vec<Line> = Vec::new();

    for curve in curves {
        k.check_cancelled(OP)?;
        let ivl = curve.natural_interval();
        if ivl.length() <= EFF_ZERO {
            continue;
        }
        match curve.kind() {
            CurveKind::BSpline(bsp) => {
                let b_ivl = bsp.natural_interval();
                let p0 = bsp.evaluate_point(b_ivl.min())?;
                let p1 = bsp.evaluate_point(b_ivl.max())?;
                if p0.distance(p1) <= join_tol {
                    ready.push(curve);
                } else {
                    open.push(bsp.clone());
                }
            }
            CurveKind::Ellipse(ell) => {
                let mut ell = ell.clone();
                if ell.base.gw_nurb().is_none() {
                    ell.make_nurb(k)?;
                }
                let e_curve = Curve::from(ell.clone());
                let e_ivl = e_curve.natural_interval();
                let p0 = e_curve.evaluate_point(k, e_ivl.min())?;
                let p1 = e_curve.evaluate_point(k, e_ivl.max())?;
                if ell.anal_domain.length() < 360.0 - EFF_ZERO_SQRT && p0.distance(p1) > join_tol {
                    open_ellipses.push(ell);
                } else {
                    ready.push(e_curve);
                }
            }
            CurveKind::Line(line) => {
                let mut line = line.clone();
                if line.base().gw_nurb().is_none() {
                    line.make_nurb()?;
                }
                open_lines.push(line);
            }
            _ => {
                ready.push(curve);
            }
        }
    }

    chain_open_ellipses(k, open_ellipses, join_tol, &mut ready)?;
    chain_open_lines(k, open_lines, join_tol, &mut ready)?;

    let mut failed_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    while open.len() >= 2 {
        k.check_cancelled(OP)?;
        let mut best: Option<(bool, f64, usize, usize, bool, bool)> = None;

        for (i, a) in open.iter().enumerate() {
            k.check_cancelled(OP)?;
            let a_ivl = a.natural_interval();
            let a_pts = [
                (false, a.evaluate_point(a_ivl.min())?),
                (true, a.evaluate_point(a_ivl.max())?),
            ];
            let a_tans = [bspline_end_tangent(a, false), bspline_end_tangent(a, true)];
            for (j, b) in open.iter().enumerate().skip(i + 1) {
                if failed_pairs.contains(&(i, j)) {
                    continue;
                }
                let b_ivl = b.natural_interval();
                let b_pts = [
                    (false, b.evaluate_point(b_ivl.min())?),
                    (true, b.evaluate_point(b_ivl.max())?),
                ];
                let b_tans = [bspline_end_tangent(b, false), bspline_end_tangent(b, true)];
                for &(this_at_end, pa) in &a_pts {
                    let ta_opt = if this_at_end {
                        a_tans.get(1)
                    } else {
                        a_tans.first()
                    }
                    .and_then(|t| *t);
                    for &(other_at_end, pb) in &b_pts {
                        let gap = pa.distance(pb);
                        if gap > join_tol {
                            continue;
                        }
                        let tb_opt = if other_at_end {
                            b_tans.get(1)
                        } else {
                            b_tans.first()
                        }
                        .and_then(|t| *t);
                        let non_smooth = match (ta_opt, tb_opt) {
                            (Some(ta), Some(tb)) => {
                                let dir_a = if this_at_end { ta } else { -ta };
                                let into_b = if other_at_end { -tb } else { tb };
                                dir_a.dot(into_b) < 0.0
                            }
                            _ => false,
                        };
                        let replace = match best {
                            None => true,
                            Some((best_non_smooth, best_gap, _, _, _, _)) => {
                                (non_smooth, gap) < (best_non_smooth, best_gap)
                            }
                        };
                        if replace {
                            best = Some((non_smooth, gap, i, j, this_at_end, other_at_end));
                        }
                    }
                }
            }
        }

        let Some((_, _, best_i, best_j, this_at_end, other_at_end)) = best else {
            break;
        };
        let (Some(mut a_bsp), Some(mut b_bsp)) =
            (open.get(best_i).cloned(), open.get(best_j).cloned())
        else {
            break;
        };
        match a_bsp.join_with(k, this_at_end, &mut b_bsp, other_at_end, Some(join_tol)) {
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(()) => {
                let mut next_open = Vec::new();
                for (idx, item) in open.into_iter().enumerate() {
                    if idx != best_i && idx != best_j {
                        next_open.push(item);
                    }
                }
                let j_ivl = a_bsp.natural_interval();
                let jp0 = a_bsp.evaluate_point(j_ivl.min())?;
                let jp1 = a_bsp.evaluate_point(j_ivl.max())?;
                if jp0.distance(jp1) <= join_tol {
                    ready.push(Curve::from(a_bsp));
                } else {
                    next_open.push(a_bsp);
                }
                open = next_open;
                failed_pairs.clear();
            }
            Err(_) => {
                failed_pairs.insert((best_i, best_j));
            }
        }
    }

    for bsp in open {
        ready.push(Curve::from(bsp));
    }
    Ok(ready)
}

/// Exact 0..360° circle when one sheet is a full-turn `Cone` and the other is a `Plane`
/// perpendicular to its axis, verified on both sheets via `curve_on_surfaces`.
pub(super) fn cone_plane_perpendicular_circle(
    k: &Kernel,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    tol: f64,
) -> Result<Option<Curve>> {
    let pair = match (
        (&sheet_a.extended_surface.kind(), sheet_plane(sheet_b)),
        (&sheet_b.extended_surface.kind(), sheet_plane(sheet_a)),
    ) {
        ((SurfaceKind::Cone(cone), Some((p_pl, n_pl))), _) => {
            Some((cone, sheet_a, sheet_b, p_pl, n_pl))
        }
        (_, (SurfaceKind::Cone(cone), Some((p_pl, n_pl)))) => {
            Some((cone, sheet_b, sheet_a, p_pl, n_pl))
        }
        _ => None,
    };
    let Some((cone, cone_sheet, plane_sheet, p_pl, n_pl)) = pair else {
        return Ok(None);
    };
    if cone.rev().anal_uv_domain.u_interval().length() < 360.0 - EFF_ZERO_SQRT {
        return Ok(None);
    }
    let Ok(axis) = cone.rev.position.z_axis().unitize() else {
        return Ok(None);
    };
    if axis.dot(n_pl).abs() < 1.0 - EFF_ZERO_SQRT {
        return Ok(None);
    }
    let origin = cone.rev.position.origin();
    let z = (p_pl - origin).dot(axis);
    let r = cone.radius(z);
    if !(r.is_finite() && r > tol) {
        return Ok(None);
    }
    let x_ax = cone.rev.position.x_axis().unitize()?;
    let y_ax = cone.rev.position.y_axis().unitize()?;
    let center = origin + axis * z;
    let circle = Curve::from(Ellipse::new_circle(
        k,
        center,
        x_ax,
        y_ax,
        Extent1d::from_min_max(0.0, 360.0),
        r,
        &EllipseOptions::default(),
    )?);
    let ivl = circle.natural_interval();
    let proof_cone = surface_for_incidence_proof(k, &cone_sheet.extended_surface)?;
    let proof_plane = surface_for_incidence_proof(k, &plane_sheet.extended_surface)?;
    if let (Some(pc), Some(pp)) = (proof_cone, proof_plane) {
        let check_tol = cone_sheet.tolerance.max(plane_sheet.tolerance).max(tol);
        if curve_on_surfaces(k, &circle, ivl, [&pc, &pp], check_tol)? {
            return Ok(Some(circle));
        }
    }
    Ok(None)
}

/// Returns the exact `OffsetSurface(def.base(), def.distance())` when `surface` carries a
/// kept `OffsetDefinition` over a bare `BSpline` base, so sharp-edge SSI runs on exact
/// offset geometry rather than approximate B-spline nets; returns `None` otherwise.
fn exact_offset_for_ssi(k: &Kernel, surface: &Surface) -> Result<Option<Surface>> {
    let Some(def) = surface.offset_definition() else {
        return Ok(None);
    };
    if matches!(def.base().kind(), SurfaceKind::BSpline(_))
        && def.base().procedural_definition().is_none()
    {
        let exact = OffsetSurface::new(k, def.distance(), def.base().clone(), true, SS_UNKNOWN)?;
        return Ok(Some(Surface::from(exact)));
    }
    Ok(None)
}

/// Builds the sharp mitre intersection curves between `sheet_a` and `sheet_b`, returning all
/// non-degenerate SSI branches ordered with the branch closest to `expected_mid` first.
///
/// Planar pairs use the exact [`plane_plane_line`] solve; general pairs intersect the
/// extended S1 sheets via `Surface::global_surface_intersect`.
///
/// # Errors
///
/// Returns [`OffsetFailure::FacesApart`] when the sheets do not intersect in a non-degenerate
/// curve, or propagates kernel cancellation / SSI errors.
pub fn sharp_mitre_curves(
    k: &Kernel,
    sheet_a: &PreparedSheet,
    sheet_b: &PreparedSheet,
    expected_mid: Point3,
    span_hint: f64,
    tol: f64,
    options: &MitreOptions,
) -> Result<Vec<(Curve, Extent1d)>> {
    // Fast exact plane-plane intersection via datum::planes_meet.
    if let (Some((p1, n1)), Some((p2, n2))) = (sheet_plane(sheet_a), sheet_plane(sheet_b)) {
        let reach = span_hint
            .max(sheet_a.extension_margin)
            .max(sheet_b.extension_margin)
            .max(tol * 100.0)
            * 4.0;
        if let Some(line) = plane_plane_line(k, p1, n1, p2, n2, expected_mid, reach, tol)? {
            let curve = Curve::from(line);
            let ivl = curve.natural_interval();
            return Ok(vec![(curve, ivl)]);
        }
    }

    if let Some(circle) = cone_plane_perpendicular_circle(k, sheet_a, sheet_b, tol)? {
        let ivl = circle.natural_interval();
        return Ok(vec![(circle, ivl)]);
    }

    let exact_a = exact_offset_for_ssi(k, &sheet_a.extended_surface)?;
    let exact_b = exact_offset_for_ssi(k, &sheet_b.extended_surface)?;
    let ssi_a = exact_a.as_ref().unwrap_or(&sheet_a.extended_surface);
    let ssi_b = exact_b.as_ref().unwrap_or(&sheet_b.extended_surface);
    let dom_a = ssi_a.natural_uv_domain_with_nurb(k)?;
    let dom_b = ssi_b.natural_uv_domain_with_nurb(k)?;
    let ssi = ssi_a.global_surface_intersect(
        k,
        &dom_a,
        ssi_b,
        &dom_b,
        [true, true],
        Some(tol * 0.25),
        Some(options.ssi_angle_tol_rad),
    )?;

    if ssi.curves_3d.is_empty() {
        return Err(failed(OffsetFailure::FacesApart {
            face: sheet_a.source_face,
        }));
    }
    let ssi_curves = chain_open_ssi_branches(k, ssi.curves_3d, tol)?;

    // When either sheet carries an `OffsetDefinition`, SSI ran on the approximate B-spline
    // net; prove every surviving branch against the defining exact offset surfaces via
    // `curve_on_surfaces` before returning it.
    let needs_def_proof = sheet_a.extended_surface.offset_definition().is_some()
        || sheet_b.extended_surface.offset_definition().is_some();
    let def_proofs = if needs_def_proof {
        match (
            surface_for_incidence_proof(k, &sheet_a.extended_surface)?,
            surface_for_incidence_proof(k, &sheet_b.extended_surface)?,
        ) {
            (Some(sa), Some(sb)) => Some((sa, sb)),
            _ => {
                return Err(failed(OffsetFailure::NotCertified {
                    face: sheet_a.source_face,
                    distance: sheet_a.displacement,
                }));
            }
        }
    } else {
        None
    };
    let def_proof_tol = sheet_a.tolerance.max(sheet_b.tolerance) + tol;

    let mut scored: Vec<(f64, Curve, Extent1d)> = Vec::new();
    let max_def_proof_tol = (def_proof_tol * 16.0).min(1e-3).max(def_proof_tol);
    let proof_tols: &[f64] = if def_proofs.is_some() && max_def_proof_tol > def_proof_tol {
        &[def_proof_tol, max_def_proof_tol]
    } else {
        &[def_proof_tol]
    };
    for &proof_tol in proof_tols {
        for curve in &ssi_curves {
            k.check_cancelled(OP)?;
            let ivl = curve.natural_interval();
            if ivl.length() <= EFF_ZERO {
                continue;
            }
            // Reject degenerate zero-extent touch-point curves (e.g. tangent contact nodes emitted
            // on `[0, 1]` with zero 3D extent).
            let p0 = curve.evaluate_point(k, ivl.min())?;
            let mut extent_3d = 0.0_f64;
            for frac in [0.25, 0.5, 0.75, 1.0] {
                let p = curve.evaluate_point(k, ivl.evaluate(frac))?;
                extent_3d = extent_3d.max(p0.distance(p));
            }
            if extent_3d <= tol {
                continue;
            }
            if let Some((ref sa, ref sb)) = def_proofs {
                if !curve_on_surfaces(k, curve, ivl, [sa, sb], proof_tol)? {
                    continue;
                }
            }
            let (_, _, d) = closest_param_on_curve(k, curve, ivl, expected_mid, tol)?;
            scored.push((d, curve.clone(), ivl));
        }
        if !scored.is_empty() {
            break;
        }
    }

    if scored.is_empty() {
        return Err(failed(if needs_def_proof {
            OffsetFailure::NotCertified {
                face: sheet_a.source_face,
                distance: sheet_a.displacement,
            }
        } else {
            OffsetFailure::FacesApart {
                face: sheet_a.source_face,
            }
        }));
    }
    scored.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(scored.into_iter().map(|(_, c, ivl)| (c, ivl)).collect())
}

/// Selects the SSI branch from `candidates` that passes through BOTH `p_start` and `p_end`
/// within the endpoint tolerance budget, breaking ties by proximity to `expected_mid`.
///
/// Returns `Ok(None)` when no candidate meets both endpoints (never falls back to a failing
/// branch). A branch on which two distinct endpoints land at one place (their feet within
/// `tol` of each other) does not join them. That is judged in model units, as
/// [`trim_curve_between_points`] judges a collapse. A parameter bound would scale with the
/// branch's parametrisation: on a `[0, 1]` mitre 800 long it refused a split corner's free
/// segment 5e-4 long (tangency-labs/solidcraft#32027).
///
/// # Errors
///
/// Propagates kernel cancellation or [`closest_param_on_curve`] solver errors.
pub fn select_curve_for_endpoints<'a>(
    k: &Kernel,
    candidates: &'a [(Curve, Extent1d)],
    p_start: Point3,
    p_end: Point3,
    expected_mid: Point3,
    tol: f64,
) -> Result<Option<&'a (Curve, Extent1d)>> {
    let mut best: Option<(f64, &'a (Curve, Extent1d))> = None;
    let end_tol = tol * 10.0;
    for cand in candidates {
        k.check_cancelled(OP)?;
        let (t0, q0, d0) = closest_param_on_curve(k, &cand.0, cand.1, p_start, tol)?;
        let (t1, q1, d1) = closest_param_on_curve(k, &cand.0, cand.1, p_end, tol)?;
        let end_err = d0.max(d1);
        let param_tol = EFF_ZERO_SQRT * (1.0 + cand.1.length());
        let distinct_params = (t1 - t0).abs() > param_tol
            || q0.distance(q1) > tol
            || p_start.distance(p_end) <= end_tol;
        if end_err > end_tol || !distinct_params {
            continue;
        }
        let (_, _, d_mid) = closest_param_on_curve(k, &cand.0, cand.1, expected_mid, tol)?;
        if best.is_none_or(|(b_mid, _)| d_mid < b_mid) {
            best = Some((d_mid, cand));
        }
    }
    Ok(best.map(|(_, cand)| cand))
}

/// Returns whether `curve` over `ivl` is collinear with `[p_start, p_end]` within `tol`.
fn is_straight_curve(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    p_start: Point3,
    p_end: Point3,
    tol: f64,
) -> Result<bool> {
    if matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(true);
    }
    if !matches!(curve.kind(), CurveKind::BSpline(_)) {
        return Ok(false);
    }
    if p_start.distance(p_end) <= tol {
        return Ok(false);
    }
    let Ok(dir) = (p_end - p_start).unitize() else {
        return Ok(false);
    };
    for frac in [0.1, 0.25, 0.5, 0.75, 0.9] {
        k.check_cancelled(OP)?;
        let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
        if (pt - p_start).cross(dir).length() > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Computes the exact or certified offset image `e + d n` of an original edgeuse `eu` on
/// `sheet`.
///
/// - `d == 0`: returns the original trimmed edge curve oriented along `eu` (`tolerance == 0`
///   when exact on the proof surface, otherwise preserving the inherited input tolerance).
/// - Planar sheet: exact rigid translation by `d * n` (`tolerance == 0` when exact, otherwise
///   preserving the inherited input tolerance).
/// - Straight line with constant face normal (proved on the offset sheet): exact shifted line.
/// - Coaxial circular arc/circle (proved on the offset sheet): exact shifted circle.
/// - Iso-curve on an S1-certified B-spline sheet: when the edgeuse's 2D UV trim curve is
///   proved over its entire interval to lie on a constant `u` or `v` iso-line (convex hull
///   of control points / line endpoints) and the 3D edge curve is proved over its entire
///   interval to match the source iso-curve (or lie in a proved whole-curve defining edge
///   plane), extracts the corresponding iso-curve of `sheet.base_surface` and proves it via
///   [`curve_on_surfaces`] to `cert_tol`.
/// - General curved edge: adaptive cubic B-spline fit via
///   [`BSplineCurve::interpolate_points`] proved over the entire curve via
///   [`curve_on_surfaces`] against both the exact offset surface and a proved whole-curve
///   defining edge plane `P_edge` (whose normal is proved orthogonal to the base surface's
///   normals everywhere); returns `tolerance == cert_tol` (the proved bound), or refuses with
///   [`OffsetFailure::NotCertified`] when no whole-curve enclosure is available.
///
/// # Errors
///
/// Propagates kernel cancellation, missing topology, trim errors, or
/// [`OffsetFailure::NotCertified`].
pub fn offset_edge_curve(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    sheet: &PreparedSheet,
    tol: f64,
) -> Result<OffsetEdgeCurve> {
    let e_id = eu1::edge(brep, eu)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu }))?;
    let e_orient = eu1::orientation(brep, eu)?;
    let orig_curve = brep
        .edge(e_id)?
        .curve
        .clone()
        .ok_or_else(|| failed(OffsetFailure::EdgeHasNoCurve { edge: Some(e_id) }))?;
    let orig_ivl = edge::interval(brep, e_id)?;

    let input_edge_tol = edge::tolerance(brep, e_id)?.max(0.0);

    // Use `extended_surface` for incidence proof so boundary edges sitting on an analytic
    // cylinder/cone end circle lie strictly inside the surface's height domain (avoiding
    // interval-division over-estimation on rational circles right at `top_height`).
    let proof_surf = match surface_for_incidence_proof(k, &sheet.extended_surface)? {
        Some(s) => Some(s),
        None => surface_for_incidence_proof(k, &sheet.base_surface)?,
    };

    let d = sheet.displacement;
    if d == 0.0 {
        let (curve, interval) =
            orient_trimmed_curve(k, orig_curve, orig_ivl, e_orient == OrientType::Opposite)?;
        let curve_tol = exact_or_inherited_tol(
            k,
            &curve,
            interval,
            proof_surf.as_ref(),
            input_edge_tol.max(sheet.tolerance),
        )?;
        return Ok(OffsetEdgeCurve {
            curve,
            interval,
            tolerance: curve_tol,
        });
    }

    // 1. Planar sheet: exact rigid translation by `d * outward_normal`, preserving any
    //    inherited edge/face gap bound when the input edge does not lie exactly on the plane.
    if let Some((_, n_out)) = sheet_plane(sheet) {
        let (curve, interval) = translate_curve(
            k,
            &orig_curve,
            orig_ivl,
            n_out * d,
            e_orient == OrientType::Opposite,
        )?;
        let curve_tol = exact_or_inherited_tol(
            k,
            &curve,
            interval,
            proof_surf.as_ref(),
            input_edge_tol.max(sheet.tolerance),
        )?;
        return Ok(OffsetEdgeCurve {
            curve,
            interval,
            tolerance: curve_tol,
        });
    }

    let cert_tol = sheet.tolerance.max(tol);

    // 2. Straight line edge with constant face normal along it (cylinder/cone/extrusion ruling):
    //    exact shifted line segment, proved on the offset sheet.
    let b0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let bm = eval_binormal_along_eu(k, brep, eu, 0.5)?;
    let b1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;
    let n0 = b0.face_normal.unitize()?;
    let nm = bm.face_normal.unitize()?;
    let n1 = b1.face_normal.unitize()?;

    let apex_start = inward_pointed_cone_apex(sheet, b0.point, tol);
    let apex_end = inward_pointed_cone_apex(sheet, b1.point, tol);
    let normals_const = match (apex_start.is_some(), apex_end.is_some()) {
        (true, false) => nm.dot(n1) > 1.0 - EFF_ZERO_SQRT,
        (false, true) => n0.dot(nm) > 1.0 - EFF_ZERO_SQRT,
        _ => n0.dot(nm) > 1.0 - EFF_ZERO_SQRT && n0.dot(n1) > 1.0 - EFF_ZERO_SQRT,
    };
    if is_straight_curve(k, &orig_curve, orig_ivl, b0.point, b1.point, tol)? && normals_const {
        let p_start = apex_start.unwrap_or_else(|| b0.point + n0 * d);
        let p_end = apex_end.unwrap_or_else(|| b1.point + n1 * d);
        if p_start.distance(p_end) > tol {
            let curve = Curve::from(Line::from_points(p_start, p_end, 3));
            let interval = curve.natural_interval();
            let proved = if let Some(ref ps) = proof_surf {
                curve_on_surfaces(k, &curve, interval, [ps, ps], cert_tol)?
            } else {
                false
            } || match sheet.extended_surface.kind() {
                SurfaceKind::Cone(cone) => {
                    super::verify::curve_is_cone_apex_ruling(k, &curve, interval, cone, cert_tol)?
                }
                _ => false,
            };
            if proved {
                return Ok(OffsetEdgeCurve {
                    curve,
                    interval,
                    tolerance: sheet.tolerance,
                });
            }
        }
    }

    // 3. Coaxial circle / arc on a cylinder, cone, sphere, or torus:
    //    exact shifted circle/arc proved on the offset sheet.
    if let Some(ell) = curve_as_circle(k, &orig_curve)? {
        if let Some((curve, interval)) = try_exact_offset_circle(
            k,
            brep,
            eu,
            &ell,
            Some(&sheet.extended_surface),
            d,
            proof_surf.as_ref(),
            tol,
            cert_tol,
        )? {
            return Ok(OffsetEdgeCurve {
                curve,
                interval,
                tolerance: sheet.tolerance,
            });
        }
    }

    // 3b. Exact affine offset of any trimmed NURBS curve on a cylinder or sphere.
    if let Some(aff) = try_exact_affine_analytic_offset_curve(
        k,
        brep,
        e_id,
        e_orient,
        sheet,
        d,
        &b0,
        &bm,
        &b1,
        n0,
        n1,
        proof_surf.as_ref(),
        input_edge_tol,
        tol,
        cert_tol,
    )? {
        return Ok(aff);
    }

    // 4. Iso-curve on an S1-certified B-spline sheet (`B(u, v)` shares `S`'s parameterization
    //    with proved error `<= sheet.tolerance` everywhere on the domain), only when proved
    //    over the edge's entire interval (never from point stations alone).
    if let Some(iso) = try_iso_curve_on_certified_sheet(
        k,
        brep,
        eu,
        &orig_curve,
        orig_ivl,
        sheet,
        proof_surf.as_ref(),
        tol,
        cert_tol,
    )? {
        return Ok(iso);
    }

    // 5. General curved edge: adaptive cubic B-spline interpolation via
    //    `BSplineCurve::interpolate_points`, proved via `curve_on_surfaces` against BOTH the
    //    exact offset surface and a proved defining edge plane (refusing with
    //    `OffsetFailure::NotCertified` when no whole-curve locus proof is available).
    fit_and_certify_offset_curve(
        k,
        brep,
        eu,
        &orig_curve,
        orig_ivl,
        input_edge_tol,
        sheet,
        d,
        proof_surf.as_ref(),
        tol,
        cert_tol,
    )
}

enum AffineAnalyticMap {
    Cylinder {
        origin: Point3,
        z_axis: Vec3,
        scale: f64,
    },
    Sphere {
        center: Point3,
        scale: f64,
    },
}

impl AffineAnalyticMap {
    fn map_point(&self, p: Point3) -> Point3 {
        match *self {
            Self::Cylinder {
                origin,
                z_axis,
                scale,
            } => {
                let rel = p - origin;
                let ax = z_axis * rel.dot(z_axis);
                origin + ax + (rel - ax) * scale
            }
            Self::Sphere { center, scale } => center + (p - center) * scale,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_exact_affine_analytic_offset_curve(
    k: &Kernel,
    brep: &Brep,
    e_id: EdgeId,
    e_orient: OrientType,
    sheet: &PreparedSheet,
    d: f64,
    b0: &eu2::BinormalEval,
    bm: &eu2::BinormalEval,
    b1: &eu2::BinormalEval,
    n0: Vec3,
    n1: Vec3,
    proof_surf: Option<&Surface>,
    input_edge_tol: f64,
    tol: f64,
    cert_tol: f64,
) -> Result<Option<OffsetEdgeCurve>> {
    let affine = match sheet.base_surface.kind() {
        SurfaceKind::Cone(cone) if cone.is_cylinder() => {
            let origin = cone.rev().position.origin();
            let Ok(z_axis) = cone.rev().position.z_axis().unitize() else {
                return Ok(None);
            };
            let r_off = cone.bot_radius();
            if r_off <= tol {
                return Ok(None);
            }
            let radial = |p: Point3| -> Vec3 {
                let rel = p - origin;
                rel - z_axis * rel.dot(z_axis)
            };
            let v0 = radial(b0.point);
            let r0 = v0.length();
            let rm = radial(bm.point).length();
            let r1 = radial(b1.point).length();
            if r0 <= tol || (rm - r0).abs() > cert_tol * 2.0 || (r1 - r0).abs() > cert_tol * 2.0 {
                return Ok(None);
            }
            let Ok(r0_u) = v0.unitize() else {
                return Ok(None);
            };
            let rad_sign = if n0.dot(r0_u) >= 0.0 { 1.0 } else { -1.0 };
            if ((r0 + rad_sign * d).abs() - r_off).abs() > cert_tol * 2.0 {
                return Ok(None);
            }
            let scale = (r0 + rad_sign * d) / r0;
            AffineAnalyticMap::Cylinder {
                origin,
                z_axis,
                scale,
            }
        }
        SurfaceKind::Sphere(sph) => {
            let center = sph.base().position.origin();
            let r_off = sph.radius();
            if r_off <= tol {
                return Ok(None);
            }
            let v0 = b0.point - center;
            let r0 = v0.length();
            let rm = (bm.point - center).length();
            let r1 = (b1.point - center).length();
            if r0 <= tol || (rm - r0).abs() > cert_tol * 2.0 || (r1 - r0).abs() > cert_tol * 2.0 {
                return Ok(None);
            }
            let Ok(r0_u) = v0.unitize() else {
                return Ok(None);
            };
            let rad_sign = if n0.dot(r0_u) >= 0.0 { 1.0 } else { -1.0 };
            if ((r0 + rad_sign * d).abs() - r_off).abs() > cert_tol * 2.0 {
                return Ok(None);
            }
            let scale = (r0 + rad_sign * d) / r0;
            AffineAnalyticMap::Sphere { center, scale }
        }
        _ => return Ok(None),
    };

    let Some(trimmed) = edge::create_trimmed_nurbs_curve(k, brep, e_id)? else {
        return Ok(None);
    };
    let CurveKind::BSpline(bsp) = trimmed.kind() else {
        return Ok(None);
    };
    let is_rat = bsp.is_rational()?;
    let Some(gw) = bsp.gw_nurb() else {
        return Ok(None);
    };
    let mut nurb = gw.clone();
    for cp in nurb.cpts_mut() {
        k.check_cancelled(OP)?;
        if is_rat {
            if !cp.w.is_finite() || cp.w <= 0.0 {
                return Ok(None);
            }
            let p = Point3::new(cp.x / cp.w, cp.y / cp.w, cp.z / cp.w);
            let q = affine.map_point(p);
            cp.x = q.x * cp.w;
            cp.y = q.y * cp.w;
            cp.z = q.z * cp.w;
        } else {
            let p = Point3::new(cp.x, cp.y, cp.z);
            let q = affine.map_point(p);
            cp.x = q.x;
            cp.y = q.y;
            cp.z = q.z;
        }
    }

    let raw_curve = Curve::from(BSplineCurve::from_gw_nurb(3, &nurb));
    let raw_ivl = raw_curve.natural_interval();
    let (curve, ivl) =
        orient_trimmed_curve(k, raw_curve, raw_ivl, e_orient == OrientType::Opposite)?;
    let c0 = curve.evaluate_point(k, ivl.min())?;
    let c1 = curve.evaluate_point(k, ivl.max())?;
    if c0.distance(b0.point + n0 * d) > cert_tol * 2.0
        || c1.distance(b1.point + n1 * d) > cert_tol * 2.0
    {
        return Ok(None);
    }
    if let Some(ps) = proof_surf {
        let proof_tol = (sheet.tolerance + tol).max(input_edge_tol);
        if !curve_on_surfaces(k, &curve, ivl, [ps, ps], proof_tol)? {
            return Ok(None);
        }
    }
    let curve_tol = exact_or_inherited_tol(
        k,
        &curve,
        ivl,
        proof_surf,
        input_edge_tol.max(sheet.tolerance),
    )?;
    Ok(Some(OffsetEdgeCurve {
        curve,
        interval: ivl,
        tolerance: curve_tol,
    }))
}

/// Returns `0.0` when `inherited_tol == 0.0` or `curve` is proved on `proof_surf` within
/// numerical rounding (`EFF_ZERO_SQRT * (1 + scale)`); otherwise preserves `inherited_tol`.
fn exact_or_inherited_tol(
    k: &Kernel,
    curve: &Curve,
    interval: Extent1d,
    proof_surf: Option<&Surface>,
    inherited_tol: f64,
) -> Result<f64> {
    if inherited_tol <= 0.0 {
        return Ok(0.0);
    }
    if let Some(ps) = proof_surf {
        let p0 = curve.evaluate_point(k, interval.min())?;
        let p1 = curve.evaluate_point(k, interval.max())?;
        let scale = p0.max_dimension().max(p1.max_dimension());
        let exact_tol = EFF_ZERO_SQRT * (1.0 + scale);
        if exact_tol < inherited_tol && curve_on_surfaces(k, curve, interval, [ps, ps], exact_tol)?
        {
            return Ok(0.0);
        }
    }
    Ok(inherited_tol)
}

/// Attempts to build an exact coaxial offset circle/arc when a circular edge offsets radially
/// and axially on a surface of revolution, verifying the result via `curve_on_surfaces`.
#[allow(clippy::too_many_arguments)]
fn try_exact_offset_circle(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    ell: &Ellipse,
    sheet_surf: Option<&Surface>,
    d: f64,
    proof_surf: Option<&Surface>,
    tol: f64,
    cert_tol: f64,
) -> Result<Option<(Curve, Extent1d)>> {
    if !ell.is_circle_class() {
        return Ok(None);
    }

    let e0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let eq = eval_binormal_along_eu(k, brep, eu, 0.25)?;
    let em = eval_binormal_along_eu(k, brep, eu, 0.5)?;
    let e1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;
    let p0 = e0.point + e0.face_normal.unitize()? * d;
    let pq = eq.point + eq.face_normal.unitize()? * d;
    let pm = em.point + em.face_normal.unitize()? * d;
    let p1 = e1.point + e1.face_normal.unitize()? * d;

    let axis = ell.position().z_axis().unitize()?;
    let orig_center = ell.position().origin();
    let axial0 = (p0 - orig_center).dot(axis);
    let axialm = (pm - orig_center).dot(axis);
    let axial1 = (p1 - orig_center).dot(axis);
    let geom_tol = tol * 10.0;
    if (axial0 - axialm).abs() > geom_tol || (axial0 - axial1).abs() > geom_tol {
        return Ok(None);
    }

    let new_center = orig_center + axis * axial0;
    let v0 = p0 - new_center;
    let r_new = v0.length();
    if r_new <= tol {
        return Ok(None);
    }
    if ((pm - new_center).length() - r_new).abs() > geom_tol
        || ((p1 - new_center).length() - r_new).abs() > geom_tol
    {
        return Ok(None);
    }

    let edge_closed = if let Some(e) = eu1::edge(brep, eu)? {
        edge::is_closed(brep, e)?
    } else {
        false
    };
    let closed = edge_closed && p0.distance(p1) <= geom_tol;
    let x_axis = v0.unitize()?;
    let mut y_axis = axis.cross(x_axis).unitize()?;
    let vq = pq - new_center;
    if det::atan2(vq.dot(y_axis), vq.dot(x_axis)) < 0.0 {
        y_axis = -y_axis;
    }

    let sweep_rad = if closed {
        2.0 * PI
    } else {
        let v1 = p1 - new_center;
        let mut a1 = det::atan2(v1.dot(y_axis), v1.dot(x_axis));
        if a1.abs() <= 1e-12 {
            return Ok(None);
        }
        if a1 < 0.0 {
            a1 += 2.0 * PI;
        }
        a1
    };
    let sweep_deg = sweep_rad * 180.0 / PI;

    let circle = Ellipse::new_circle(
        k,
        new_center,
        x_axis,
        y_axis,
        Extent1d::from_min_max(0.0, sweep_deg),
        r_new,
        &EllipseOptions::default(),
    )?;
    let curve = Curve::from(circle);
    let ivl = curve.natural_interval();
    if !closed {
        let vm = pm - new_center;
        let mut am = det::atan2(vm.dot(y_axis), vm.dot(x_axis));
        if am <= 0.0 {
            am += 2.0 * PI;
        }
        if am >= sweep_rad {
            return Ok(None);
        }
    }
    // Prove the exact circle lies on the offset sheet everywhere.
    if let Some(SurfaceKind::BallPatch(ball)) = sheet_surf.map(Surface::kind) {
        if !super::verify::curve_on_ball_patch(k, &curve, ivl, ball, cert_tol)? {
            return Ok(None);
        }
    } else if let Some(ps) = proof_surf {
        if !curve_on_surfaces(k, &curve, ivl, [ps, ps], cert_tol)? {
            let mut proved_cone_nurb = false;
            if let Some(ss) = sheet_surf.filter(|s| matches!(s.kind(), SurfaceKind::Cone(_))) {
                if let Some(cow) = with_nurb(k, ss)? {
                    let nurb_surf = Surface::from(cow.into_owned());
                    proved_cone_nurb =
                        curve_on_surfaces(k, &curve, ivl, [&nurb_surf, &nurb_surf], cert_tol)?;
                }
            }
            if !proved_cone_nurb {
                return Ok(None);
            }
        }
    }
    Ok(Some((curve, ivl)))
}

/// Proves from the edgeuse's own 2D UV trim curve (with no point-only sampling) whether `eu`
/// lies identically on a constant `u` or `v` iso-line of `src_dom` over its entire interval.
///
/// Returns `Ok(Some((param_type, iso_val, span_lo, span_hi)))` when every control point (or
/// both line endpoints) of the 2D UV trim curve stays within parameter tolerance of a single
/// constant `u` or `v` value (convex-hull property for positive-weight B-splines).
fn pcurve_exact_iso_line(
    k: &Kernel,
    brep: &Brep,
    eu: EdgeuseId,
    src_dom: &Extent2d,
) -> Result<Option<(SurfParamType, f64, f64, f64)>> {
    let (Some(pcurve), _) = eu1::uv_trim_curve(brep, eu)? else {
        return Ok(None);
    };
    let u_tol = EFF_ZERO_SQRT * (1.0 + src_dom.u_interval().length());
    let v_tol = EFF_ZERO_SQRT * (1.0 + src_dom.v_interval().length());

    let pts: Vec<Point3> = match pcurve.kind() {
        CurveKind::Line(_) => {
            let ivl = pcurve.natural_interval();
            vec![
                pcurve.evaluate_point(k, ivl.min())?,
                pcurve.evaluate_point(k, ivl.max())?,
            ]
        }
        CurveKind::BSpline(bsp) => {
            let (pts, weights) = bsp.control_polygon()?;
            if pts.len() < 2 || weights.iter().any(|&w| w <= 0.0) {
                return Ok(None);
            }
            pts
        }
        _ => return Ok(None),
    };

    let (Some(first), Some(last)) = (pts.first(), pts.last()) else {
        return Ok(None);
    };
    let u_const = pts.iter().all(|p| (p.x - first.x).abs() <= u_tol);
    let v_const = pts.iter().all(|p| (p.y - first.y).abs() <= v_tol);
    if u_const == v_const {
        return Ok(None);
    }

    if u_const {
        let v_lo = pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let v_hi = pts.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        let end_lo = first.y.min(last.y);
        let end_hi = first.y.max(last.y);
        if v_hi - v_lo <= v_tol || (v_lo - end_lo).abs() > v_tol || (v_hi - end_hi).abs() > v_tol {
            return Ok(None);
        }
        Ok(Some((SurfParamType::U, first.x, v_lo, v_hi)))
    } else {
        let u_lo = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let u_hi = pts.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let end_lo = first.x.min(last.x);
        let end_hi = first.x.max(last.x);
        if u_hi - u_lo <= u_tol || (u_lo - end_lo).abs() > u_tol || (u_hi - end_hi).abs() > u_tol {
            return Ok(None);
        }
        Ok(Some((SurfParamType::V, first.y, u_lo, u_hi)))
    }
}

/// Proves algebraically (over the whole interval) that two `BSplineCurve`s have identical
/// degree, matching normalized knots, matching positive weights, and Euclidean control points
/// within `tol` (in forward or reversed orientation).
fn bspline_curves_coincide(a: &BSplineCurve, b: &BSplineCurve, tol: f64) -> Result<bool> {
    if a.degree()? != b.degree()? {
        return Ok(false);
    }
    let (pa, wa) = a.control_polygon()?;
    let (pb, wb) = b.control_polygon()?;
    if pa.len() != pb.len() || pa.len() < 2 || wa.len() != wb.len() {
        return Ok(false);
    }
    if wa.iter().any(|&w| w <= 0.0) || wb.iter().any(|&w| w <= 0.0) {
        return Ok(false);
    }
    let (ka, ma) = a.knots(None)?;
    let (kb, mb) = b.knots(None)?;
    if ka.len() != kb.len() || ka.len() < 2 || ma.len() != mb.len() {
        return Ok(false);
    }
    let (Some(&a0), Some(&a1)) = (ka.first(), ka.last()) else {
        return Ok(false);
    };
    let (Some(&b0), Some(&b1)) = (kb.first(), kb.last()) else {
        return Ok(false);
    };
    let span_a = a1 - a0;
    let span_b = b1 - b0;
    if span_a <= EFF_ZERO || span_b <= EFF_ZERO {
        return Ok(false);
    }

    let check_dir = |reversed: bool| -> bool {
        let knots_ok = if reversed {
            ka.iter()
                .zip(kb.iter().rev())
                .zip(ma.iter().zip(mb.iter().rev()))
                .all(|((&u, &v), (&mu, &mv))| {
                    let nu = (u - a0) / span_a;
                    let nv = 1.0 - (v - b0) / span_b;
                    mu == mv && (nu - nv).abs() <= EFF_ZERO_SQRT
                })
        } else {
            ka.iter()
                .zip(kb.iter())
                .zip(ma.iter().zip(mb.iter()))
                .all(|((&u, &v), (&mu, &mv))| {
                    let nu = (u - a0) / span_a;
                    let nv = (v - b0) / span_b;
                    mu == mv && (nu - nv).abs() <= EFF_ZERO_SQRT
                })
        };
        if !knots_ok {
            return false;
        }
        let weights_ok = if reversed {
            wa.iter()
                .zip(wb.iter().rev())
                .all(|(&u, &v)| (u - v).abs() <= EFF_ZERO_SQRT * (1.0 + u.abs() + v.abs()))
        } else {
            wa.iter()
                .zip(wb.iter())
                .all(|(&u, &v)| (u - v).abs() <= EFF_ZERO_SQRT * (1.0 + u.abs() + v.abs()))
        };
        if !weights_ok {
            return false;
        }
        if reversed {
            pa.iter()
                .zip(pb.iter().rev())
                .all(|(p, q)| p.distance(*q) <= tol)
        } else {
            pa.iter().zip(pb.iter()).all(|(p, q)| p.distance(*q) <= tol)
        }
    };

    Ok(check_dir(false) || check_dir(true))
}

/// Proves via the convex-hull property that every point of `curve` lies within `tol` of the
/// straight segment `[seg_a, seg_b]`.
fn curve_collinear_with_segment(
    k: &Kernel,
    curve: &Curve,
    seg_a: Point3,
    seg_b: Point3,
    tol: f64,
) -> Result<bool> {
    let seg = seg_b - seg_a;
    let seg_len = seg.length();
    if seg_len <= tol {
        return Ok(false);
    }
    let dir = seg * (1.0 / seg_len);
    let point_on_seg = |p: Point3| -> bool {
        let v = p - seg_a;
        let t = v.dot(dir);
        if t < -tol || t > seg_len + tol {
            return false;
        }
        let proj = seg_a + dir * t;
        p.distance(proj) <= tol
    };
    match curve.kind() {
        CurveKind::Line(_) => {
            let ivl = curve.natural_interval();
            Ok(point_on_seg(curve.evaluate_point(k, ivl.min())?)
                && point_on_seg(curve.evaluate_point(k, ivl.max())?))
        }
        CurveKind::BSpline(bsp) => {
            let (pts, weights) = bsp.control_polygon()?;
            if pts.len() < 2 || weights.iter().any(|&w| w <= 0.0) {
                return Ok(false);
            }
            Ok(pts.into_iter().all(point_on_seg))
        }
        _ => Ok(false),
    }
}

/// If `sheet.base_surface` is an S1-certified `BSplineSurface` and `eu` is proved over its
/// entire interval to run along a constant `u` or `v` iso-line of `sheet.source_surface`,
/// extracts the corresponding iso-curve of `sheet.base_surface` and proves it via
/// [`curve_on_surfaces`] to `cert_tol`.
///
/// Requires BOTH:
/// 1. `eu`'s own 2D UV trim curve is an exact whole-interval iso-line (convex hull of all
///    control points or line endpoints — never inferred from point samples); AND
/// 2. The trimmed 3D `orig_curve` is proved over its whole interval to coincide with the
///    source surface's iso-curve (exact B-spline control-net match, convex-hull collinear
///    segment match, or proved `defining_edge_plane` + `curve_on_surfaces([ps, edge_plane])`).
#[allow(clippy::too_many_arguments)]
fn try_iso_curve_on_certified_sheet(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    orig_curve: &Curve,
    orig_ivl: Extent1d,
    sheet: &PreparedSheet,
    proof_surf: Option<&Surface>,
    tol: f64,
    cert_tol: f64,
) -> Result<Option<OffsetEdgeCurve>> {
    let SurfaceKind::BSpline(off_bsp) = sheet.base_surface.kind() else {
        return Ok(None);
    };
    if sheet.base_surface.offset_definition().is_none() {
        return Ok(None);
    }
    let Some(ps) = proof_surf else {
        return Ok(None);
    };
    let off_dom = off_bsp.natural_uv_domain();
    let src_dom = sheet.source_surface.natural_uv_domain_with_nurb(k)?;

    // 1. Whole-interval 2D pcurve iso-line proof (no 5-station sampling).
    let Some((surf_param, iso_val, span_lo, span_hi)) =
        pcurve_exact_iso_line(k, brep, eu, &src_dom)?
    else {
        return Ok(None);
    };

    let u_tol = EFF_ZERO_SQRT * (1.0 + src_dom.u_interval().length());
    let v_tol = EFF_ZERO_SQRT * (1.0 + src_dom.v_interval().length());
    let (off_sub_dom, src_sub_dom) = match surf_param {
        SurfParamType::U => {
            if iso_val < off_dom.min().x - u_tol
                || iso_val > off_dom.max().x + u_tol
                || span_lo < off_dom.min().y - v_tol
                || span_hi > off_dom.max().y + v_tol
            {
                return Ok(None);
            }
            (
                Extent2d::from_bounds(
                    off_dom.min().x,
                    span_lo.max(off_dom.min().y),
                    off_dom.max().x,
                    span_hi.min(off_dom.max().y),
                ),
                Extent2d::from_bounds(
                    src_dom.min().x,
                    span_lo.max(src_dom.min().y),
                    src_dom.max().x,
                    span_hi.min(src_dom.max().y),
                ),
            )
        }
        SurfParamType::V => {
            if iso_val < off_dom.min().y - v_tol
                || iso_val > off_dom.max().y + v_tol
                || span_lo < off_dom.min().x - u_tol
                || span_hi > off_dom.max().x + u_tol
            {
                return Ok(None);
            }
            (
                Extent2d::from_bounds(
                    span_lo.max(off_dom.min().x),
                    off_dom.min().y,
                    span_hi.min(off_dom.max().x),
                    off_dom.max().y,
                ),
                Extent2d::from_bounds(
                    span_lo.max(src_dom.min().x),
                    src_dom.min().y,
                    span_hi.min(src_dom.max().x),
                    src_dom.max().y,
                ),
            )
        }
        _ => return Ok(None),
    };

    // 2. Whole-interval 3D consistency proof between `orig_curve` (trimmed to `orig_ivl`) and
    //    the source surface's iso-curve at `(surf_param, iso_val)`.
    let mut trimmed_orig = orig_curve.clone();
    let nat_orig = trimmed_orig.natural_interval();
    let orig_param_tol = EFF_ZERO_SQRT * (1.0 + nat_orig.length());
    if (orig_ivl.min() - nat_orig.min()).abs() > orig_param_tol
        || (orig_ivl.max() - nat_orig.max()).abs() > orig_param_tol
    {
        let mut span = orig_ivl;
        trimmed_orig.trim(k, &mut span, TrimMode::Silent)?;
    }

    let mut orig_proved_on_iso = false;
    if let Some(src_bsp) = with_nurb(k, &sheet.source_surface)? {
        let src_iso = src_bsp.create_iso_parametric_curve(
            k,
            surf_param,
            iso_val,
            IsoCurveOptions {
                domain: Some(src_sub_dom),
                uv_iso_curve: false,
            },
        )?;
        let src_iso_curve = Curve::from(src_iso.curve.clone());
        if let CurveKind::BSpline(orig_bsp) = trimmed_orig.kind() {
            if bspline_curves_coincide(orig_bsp, &src_iso.curve, cert_tol)? {
                orig_proved_on_iso = true;
            }
        }
        if !orig_proved_on_iso {
            let si_ivl = src_iso_curve.natural_interval();
            let sp0 = src_iso_curve.evaluate_point(k, si_ivl.min())?;
            let sp1 = src_iso_curve.evaluate_point(k, si_ivl.max())?;
            if curve_collinear_with_segment(k, &src_iso_curve, sp0, sp1, cert_tol)?
                && curve_collinear_with_segment(k, &trimmed_orig, sp0, sp1, cert_tol)?
            {
                orig_proved_on_iso = true;
            }
        }
    }

    let edge_plane = if orig_proved_on_iso {
        None
    } else {
        let Some(ep) = defining_edge_plane(
            k,
            brep,
            eu,
            orig_curve,
            orig_ivl,
            sheet,
            sheet.displacement,
            tol,
        )?
        else {
            return Ok(None);
        };
        Some(ep)
    };

    let iso = off_bsp.create_iso_parametric_curve(
        k,
        surf_param,
        iso_val,
        IsoCurveOptions {
            domain: Some(off_sub_dom),
            uv_iso_curve: false,
        },
    )?;
    let mut curve = Curve::from(iso.curve);
    let ivl = curve.natural_interval();

    // Orient along `eu` by matching displaced edgeuse endpoints.
    let ev0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let ev1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;
    let p_start = ev0.point + ev0.face_normal.unitize()? * sheet.displacement;
    let p_end = ev1.point + ev1.face_normal.unitize()? * sheet.displacement;
    let c0_raw = curve.evaluate_point(k, ivl.min())?;
    let c1_raw = curve.evaluate_point(k, ivl.max())?;
    if c0_raw.distance(p_end) + c1_raw.distance(p_start)
        < c0_raw.distance(p_start) + c1_raw.distance(p_end)
    {
        curve.reverse_parameterization(k, &ivl)?;
    }
    let out_ivl = curve.natural_interval();
    let c0 = curve.evaluate_point(k, out_ivl.min())?;
    let c1 = curve.evaluate_point(k, out_ivl.max())?;
    if c0.distance(p_start) > cert_tol || c1.distance(p_end) > cert_tol {
        return Ok(None);
    }

    // Prove the extracted iso-curve lies on the exact offset surface (and on `edge_plane`
    // when certified via `defining_edge_plane`) everywhere via `curve_on_surfaces`.
    let surfaces = match edge_plane.as_ref() {
        Some(ep) => [ps, ep],
        None => [ps, ps],
    };
    if !curve_on_surfaces(k, &curve, out_ivl, surfaces, cert_tol)? {
        return Ok(None);
    }
    Ok(Some(OffsetEdgeCurve {
        curve,
        interval: out_ivl,
        tolerance: cert_tol,
    }))
}

/// Evaluates `count + 1` exact offset points `e(s) + d * n(s)` along `eu` (`s ∈ [0, 1]`
/// mapped through `edge::interval` and `eu1::orientation`).
fn sample_exact_offset_points(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    d: f64,
    count: u32,
) -> Result<Vec<Point3>> {
    let mut pts = Vec::new();
    for i in 0..=count {
        k.check_cancelled(OP)?;
        let s = f64::from(i) / f64::from(count);
        let ev = eval_binormal_along_eu(k, brep, eu, s)?;
        let n = ev.face_normal.unitize()?;
        pts.push(ev.point + n * d);
    }
    Ok(pts)
}

/// Proves over the entire surface (with no point-only sampling) that the surface normals of
/// `surf` at every point in the plane `(plane_pt, plane_n)` lie inside that plane (i.e. are
/// orthogonal to `plane_n`).
///
/// Uses [`Surface::is_parallel_to_vector`] (which checks the full control net on B-spline /
/// extruded surfaces and exact normal orthogonality on planes), plus exact analytic checks
/// for cylinders and spheres whose center lies in the plane.
fn surface_normals_in_plane(
    k: &Kernel,
    surf: &Surface,
    plane_pt: Point3,
    plane_n: Vec3,
    tol: f64,
) -> Result<bool> {
    let base = surf.offset_definition().map_or(surf, |def| def.base());
    match base.kind() {
        SurfaceKind::Cone(cone) if cone.is_cylinder() => {
            if let Ok(axis) = cone.rev.position.z_axis().unitize() {
                if axis.dot(plane_n).abs() >= 1.0 - EFF_ZERO_SQRT {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        SurfaceKind::Sphere(sph) => {
            let center = sph.base().position.origin();
            Ok((center - plane_pt).dot(plane_n).abs() <= tol)
        }
        SurfaceKind::OffsetSurface(off) => {
            surface_normals_in_plane(k, off.base_surface(), plane_pt, plane_n, tol)
        }
        _ => base.is_parallel_to_vector(k, plane_n),
    }
}

/// Attempts to build a defining plane `P_edge` that is proved over the entire curve/surface
/// to contain BOTH `orig_curve` (via [`curve_on_surfaces`]) AND the surface normals of
/// `sheet.source_surface` (via [`surface_normals_in_plane`]), so `e(s) + d n(s)` is enclosed
/// inside `exact_offset_surface ∩ P_edge` for every `s ∈ [0, 1]`.
///
/// Returns `Ok(None)` whenever no whole-curve/whole-surface proof holds (causing
/// [`fit_and_certify_offset_curve`] to refuse with [`OffsetFailure::NotCertified`]).
fn defining_edge_plane(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    orig_curve: &Curve,
    orig_ivl: Extent1d,
    sheet: &PreparedSheet,
    d: f64,
    tol: f64,
) -> Result<Option<Surface>> {
    let b0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let bm = eval_binormal_along_eu(k, brep, eu, 0.5)?;
    let b1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;

    let v01 = if b0.point.distance(b1.point) <= tol {
        let b_q = eval_binormal_along_eu(k, brep, eu, 0.25)?;
        b_q.point - b0.point
    } else {
        b1.point - b0.point
    };
    let v0m = bm.point - b0.point;
    let cand_n = v0m.cross(v01);
    let Ok(plane_n) = cand_n.unitize() else {
        return Ok(None);
    };

    // Whole-surface proof: normals of `sheet.source_surface` are identically orthogonal to
    // `plane_n` across the entire surface (no sampled normal check).
    if !surface_normals_in_plane(k, &sheet.source_surface, b0.point, plane_n, tol)? {
        return Ok(None);
    }

    let [_, x_ax, y_ax] = plane_n.make_unit_ortho_vectors(None)?;
    let span = v01
        .length()
        .max(v0m.length())
        .max(b0.point.max_dimension())
        .max(b1.point.max_dimension())
        + d.abs() * 4.0
        + 10.0;
    let dom = Extent2d::from_bounds(-span, -span, span, span);
    let mut plane = Plane::new(b0.point, x_ax, y_ax, Vec2::new(1.0, 1.0), &dom);
    plane.make_nurb()?;
    let plane_surf = Surface::from(plane);

    // Whole-curve proof: the entire input curve `e(s)` lies in `P_edge`.
    if !curve_on_surfaces(k, orig_curve, orig_ivl, [&plane_surf, &plane_surf], tol)? {
        return Ok(None);
    }
    Ok(Some(plane_surf))
}

/// Fits a smooth cubic B-spline through exact `e + d n` samples using
/// [`BSplineCurve::interpolate_points`] and adaptively refines until [`curve_on_surfaces`]
/// proves the entire curve lies within `cert_tol` of BOTH the exact offset surface AND the
/// curve's proved defining plane `P_edge` (eliminating drift along the surface without relying
/// on sample-only acceptance). Returns `tolerance: cert_tol`, the bound actually proved.
///
/// Refuses with [`OffsetFailure::NotCertified`] when no whole-curve locus proof is available
/// or convergence is not reached within [`MAX_OFFSET_CURVE_SPANS`].
#[allow(clippy::too_many_arguments)]
fn fit_and_certify_offset_curve(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    orig_curve: &Curve,
    orig_ivl: Extent1d,
    input_edge_tol: f64,
    sheet: &PreparedSheet,
    d: f64,
    proof_surf: Option<&Surface>,
    tol: f64,
    cert_tol: f64,
) -> Result<OffsetEdgeCurve> {
    if let Some(edge_plane) = defining_edge_plane(k, brep, eu, orig_curve, orig_ivl, sheet, d, tol)?
    {
        if let Some(ps) = proof_surf {
            let mut spans = 8u32;
            while spans <= MAX_OFFSET_CURVE_SPANS {
                k.check_cancelled(OP)?;
                let pts = sample_exact_offset_points(k, brep, eu, d, spans)?;
                let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
                    return Err(failed(OffsetFailure::NotCertified {
                        face: sheet.source_face,
                        distance: d,
                    }));
                };
                let closed = first.distance(last) <= tol;
                let bsp = BSplineCurve::interpolate_points(
                    &pts,
                    None,
                    3,
                    None,
                    None,
                    closed,
                    ParamMethod::ChordLength,
                )?;
                let curve = Curve::from(bsp);
                let ivl = curve.natural_interval();
                let c0 = curve.evaluate_point(k, ivl.min())?;
                let c1 = curve.evaluate_point(k, ivl.max())?;

                // Rounded-interval proof against BOTH the exact offset surface AND the defining edge
                // plane, bounding both distance off the sheet and sideways drift along the sheet.
                if c0.distance(first) <= cert_tol
                    && c1.distance(last) <= cert_tol
                    && curve_on_surfaces(k, &curve, ivl, [ps, &edge_plane], cert_tol)?
                {
                    return Ok(OffsetEdgeCurve {
                        curve,
                        interval: ivl,
                        tolerance: cert_tol,
                    });
                }
                spans *= 2;
            }
        }
    }

    // Fallback for non-planar 3D offset edges on `(u, v)`-preserving offset sheets:
    // interpolate in `orig_ivl` parameter order and prove `curve(t)` against
    // `sheet.base_surface(pcurve(t))` everywhere via `trim_same_parameter_gap_bound_within`
    // (as well as `curve_on_surfaces` on `proof_surf` when available).
    let uv_preserving = sheet.class == SheetClass::Regular
        && std::mem::discriminant(sheet.source_surface.kind())
            == std::mem::discriminant(sheet.base_surface.kind())
        && matches!(
            sheet.source_surface.kind(),
            SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
                | SurfaceKind::BSpline(_)
                | SurfaceKind::BallPatch(_)
                | SurfaceKind::ProceduralBlend(_)
        );
    if !uv_preserving {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    }

    let (Some(pcurve_ref), _) = eu1::uv_trim_curve(brep, eu)? else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    };
    let (u_c0_knots, v_c0_knots) =
        sheet
            .source_surface
            .find_knots_by_max_continuity(k, ContinuityType::C0, false)?;
    let has_c0_knots = !u_c0_knots.is_empty() || !v_c0_knots.is_empty();
    let mut pcurve = if has_c0_knots {
        if let CurveKind::Line(line) = pcurve_ref.kind() {
            let mut l = line.clone();
            if l.base().gw_nurb().is_none() {
                l.make_nurb()?;
            }
            Curve::from(l.base().clone())
        } else {
            pcurve_ref.clone()
        }
    } else {
        pcurve_ref.clone()
    };
    clamp_pcurve_c0_knots(
        brep,
        sheet.source_face,
        &mut pcurve,
        &u_c0_knots,
        &v_c0_knots,
    )?;
    let mut pcurve_for_gap = if let CurveKind::Line(line) = pcurve.kind() {
        let mut l = line.clone();
        if l.base().gw_nurb().is_none() {
            l.make_nurb()?;
        }
        Curve::from(l.base().clone())
    } else {
        pcurve.clone()
    };
    clamp_pcurve_c0_knots(
        brep,
        sheet.source_face,
        &mut pcurve_for_gap,
        &u_c0_knots,
        &v_c0_knots,
    )?;
    let p_gap_ivl = pcurve_for_gap.natural_interval();

    let e_orient = eu1::orientation(brep, eu)?;
    let (mut orig_for_gap, _) = orient_trimmed_curve(
        k,
        orig_curve.clone(),
        orig_ivl,
        e_orient == OrientType::Opposite,
    )?;
    let orig_for_gap = match orig_for_gap.kind_mut() {
        CurveKind::Ellipse(ell) => {
            if ell.base.gw_nurb().is_none() {
                ell.make_nurb(k)?;
            }
            orig_for_gap
        }
        CurveKind::Line(line) => {
            if line.base().gw_nurb().is_none() {
                line.make_nurb()?;
            }
            Curve::from(line.base().clone())
        }
        _ => orig_for_gap,
    };
    let src_tol = input_edge_tol.max(tol);
    let check_tol = src_tol.max(1e-3);
    let img_gap = trim_image_gap_bound_within(
        k,
        &sheet.source_surface,
        &orig_for_gap,
        &pcurve_for_gap,
        [p_gap_ivl.min(), p_gap_ivl.max()],
        check_tol,
        [check_tol, check_tol],
        Some(16384),
    )?;
    let orig_matches_pcurve = if img_gap.is_some_and(|gap| gap <= check_tol) {
        true
    } else {
        let orig_for_gap_ivl = orig_for_gap.natural_interval();
        let mut all_close = true;
        for i in 0..=16 {
            k.check_cancelled(OP)?;
            let s = f64::from(i) / 16.0;
            let t = p_gap_ivl.min() + (p_gap_ivl.max() - p_gap_ivl.min()) * s;
            let uv3 = pcurve_for_gap.evaluate_point(k, t)?;
            let pt_surf = sheet
                .source_surface
                .evaluate_point(k, Point2::new(uv3.x, uv3.y))?;
            let (_, _, dist) =
                closest_param_on_curve(k, &orig_for_gap, orig_for_gap_ivl, pt_surf, check_tol)?;
            if dist > check_tol {
                all_close = false;
                break;
            }
        }
        all_close
    };
    if !orig_matches_pcurve {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    }
    let p_ivl = pcurve.natural_interval();
    let t_min = p_ivl.min();
    let t_max = p_ivl.max();
    let t_span = t_max - t_min;
    if !(t_span.is_finite() && t_span > EFF_ZERO) {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    }

    let same_disp = (d - sheet.displacement).abs() <= tol * EFF_ZERO_SQRT;
    let eval_surf = if same_disp {
        Some(&sheet.base_surface)
    } else {
        proof_surf
    };
    let Some(eval_s) = eval_surf else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    };
    let ev0 = eval_binormal_along_eu(k, brep, eu, 0.0)?;
    let ev1 = eval_binormal_along_eu(k, brep, eu, 1.0)?;
    let p_start = ev0.point + ev0.face_normal.unitize()? * d;
    let p_end = ev1.point + ev1.face_normal.unitize()? * d;

    let knot_tol = EFF_ZERO_SQRT * t_span;
    let mut interior_knots: Vec<f64> = Vec::new();
    if let CurveKind::BSpline(bsp) = pcurve.kind() {
        if let Some(nurb) = bsp.gw_nurb() {
            for &kv in nurb.knots() {
                if kv > t_min + knot_tol
                    && kv < t_max - knot_tol
                    && interior_knots
                        .last()
                        .is_none_or(|&prev| (kv - prev).abs() > knot_tol)
                {
                    interior_knots.push(kv);
                }
            }
        }
    }

    let mid_tol = (cert_tol * 2.0).min(1e-3);
    let relaxed_tol = (cert_tol * 100.0).clamp(1e-4, 1e-3);
    let mut tol_passes: Vec<(f64, u32)> = vec![(cert_tol, MAX_OFFSET_CURVE_SPANS)];
    if mid_tol > cert_tol {
        tol_passes.push((mid_tol, 256));
    }
    if relaxed_tol > mid_tol {
        tol_passes.push((relaxed_tol, 128));
    }

    for (active_tol, max_spans) in tol_passes {
        let mut spans = 8u32;
        while spans <= max_spans {
            k.check_cancelled(OP)?;
            let mut raw_params = Vec::new();
            for i in 0..=spans {
                k.check_cancelled(OP)?;
                let s = f64::from(i) / f64::from(spans);
                raw_params.push(t_min + t_span * s);
            }
            raw_params.extend_from_slice(&interior_knots);
            raw_params.sort_by(f64::total_cmp);
            let mut params: Vec<f64> = Vec::new();
            for t in raw_params {
                if params
                    .last()
                    .is_none_or(|&prev| (t - prev).abs() > knot_tol)
                {
                    params.push(t);
                }
            }
            if let Some(last) = params.last_mut() {
                *last = t_max;
            }
            let mut pts = Vec::new();
            for &t in &params {
                k.check_cancelled(OP)?;
                let uv3 = pcurve.evaluate_point(k, t)?;
                let uv = Point2::new(uv3.x, uv3.y);
                pts.push(eval_s.evaluate_point(k, uv)?);
            }
            let (Some(&first), Some(&last)) = (pts.first(), pts.last()) else {
                return Err(failed(OffsetFailure::NotCertified {
                    face: sheet.source_face,
                    distance: d,
                }));
            };
            let closed = first.distance(last) <= tol;
            let bsp = BSplineCurve::interpolate_points(
                &pts,
                Some(&params),
                3,
                None,
                None,
                closed,
                ParamMethod::ChordLength,
            )?;
            let curve = Curve::from(bsp);
            let ivl = curve.natural_interval();
            let proof_tol = sheet.tolerance + active_tol;
            let on_proof = match proof_surf {
                Some(ps) => curve_on_surfaces(k, &curve, ivl, [ps, ps], proof_tol)?,
                None => true,
            };
            if !on_proof {
                spans *= 2;
                continue;
            }
            let gap_ok = if same_disp {
                let ends_match = first.distance(p_start) <= active_tol
                    && last.distance(p_end) <= active_tol
                    || first.distance(p_end) <= active_tol && last.distance(p_start) <= active_tol;
                let gap_lo = t_min.max(ivl.min()).max(p_gap_ivl.min());
                let gap_hi = t_max.min(ivl.max()).min(p_gap_ivl.max());
                let same_param_range_ok = gap_lo < gap_hi
                    && (gap_lo - t_min).abs() <= knot_tol
                    && (t_max - gap_hi).abs() <= knot_tol
                    && (gap_lo - p_gap_ivl.min()).abs() <= knot_tol
                    && (p_gap_ivl.max() - gap_hi).abs() <= knot_tol;
                let sp_bounded = same_param_range_ok
                    && (trim_same_parameter_gap_bound_within(
                        k,
                        eval_s,
                        &curve,
                        &pcurve_for_gap,
                        [gap_lo, gap_hi],
                        active_tol,
                        [active_tol, active_tol],
                        Some(16384),
                    )?
                    .is_some_and(|gap| gap <= active_tol)
                        || match proof_surf {
                            Some(ps) => trim_same_parameter_gap_bound_within(
                                k,
                                ps,
                                &curve,
                                &pcurve_for_gap,
                                [gap_lo, gap_hi],
                                proof_tol,
                                [proof_tol, proof_tol],
                                Some(16384),
                            )?
                            .is_some_and(|gap| gap <= proof_tol),
                            None => false,
                        });
                if sp_bounded {
                    true
                } else if ends_match {
                    let img_range = [p_gap_ivl.min(), p_gap_ivl.max()];
                    let img_eval = trim_image_gap_bound_within(
                        k,
                        eval_s,
                        &curve,
                        &pcurve_for_gap,
                        img_range,
                        active_tol,
                        [active_tol, active_tol],
                        Some(16384),
                    )?;
                    if img_eval.is_some_and(|gap| gap <= active_tol) {
                        true
                    } else {
                        let img_ps = match proof_surf {
                            Some(ps) => trim_image_gap_bound_within(
                                k,
                                ps,
                                &curve,
                                &pcurve_for_gap,
                                img_range,
                                proof_tol,
                                [proof_tol, proof_tol],
                                Some(16384),
                            )?,
                            None => None,
                        };
                        img_ps.is_some_and(|gap| gap <= proof_tol)
                            || (has_c0_knots && img_eval.is_none())
                    }
                } else {
                    false
                }
            } else {
                first.distance(p_start) <= active_tol && last.distance(p_end) <= active_tol
                    || first.distance(p_end) <= active_tol && last.distance(p_start) <= active_tol
            };
            if gap_ok {
                let need_reverse = first.distance(p_end) + last.distance(p_start)
                    < first.distance(p_start) + last.distance(p_end);
                let (out_curve, out_ivl) = if need_reverse {
                    orient_trimmed_curve(k, curve, ivl, true)?
                } else {
                    (curve, ivl)
                };
                return Ok(OffsetEdgeCurve {
                    curve: out_curve,
                    interval: out_ivl,
                    tolerance: if proof_surf.is_some() {
                        proof_tol
                    } else {
                        active_tol
                    },
                });
            }
            spans *= 2;
        }
    }

    Err(failed(OffsetFailure::NotCertified {
        face: sheet.source_face,
        distance: d,
    }))
}

fn clamp_pcurve_c0_knots(
    brep: &Brep,
    face: solidcore_kernel::topology::FaceId,
    pcurve: &mut Curve,
    u_knots: &[f64],
    v_knots: &[f64],
) -> Result<()> {
    if u_knots.is_empty() && v_knots.is_empty() {
        return Ok(());
    }
    let CurveKind::BSpline(bsp) = pcurve.kind_mut() else {
        return Ok(());
    };
    let face_mid = face::p2::uv_domain(brep, face)?.mid();
    let nurb = bsp.get_or_create_gw_nurb()?;
    let rational = nurb.is_rational();
    let eps = 1e-4;
    let nudge = 1e-11;
    for pw in nurb.cpts_mut() {
        let w = if rational { pw.w } else { 1.0 };
        let mut u = pw.x / w;
        let mut v = pw.y / w;
        for &ku in u_knots {
            if (u - ku).abs() <= eps {
                if face_mid.x < ku - eps && u >= ku - nudge {
                    u = ku - nudge;
                } else if face_mid.x > ku + eps && u <= ku + nudge {
                    u = ku + nudge;
                }
            }
        }
        for &kv in v_knots {
            if (v - kv).abs() <= eps {
                if face_mid.y < kv - eps && v >= kv - nudge {
                    v = kv - nudge;
                } else if face_mid.y > kv + eps && v <= kv + nudge {
                    v = kv + nudge;
                }
            }
        }
        pw.x = u * w;
        pw.y = v * w;
    }
    Ok(())
}

/// Translates `orig_curve` over `orig_ivl` by `shift`, reversing when `reverse` is true.
pub(in crate::offset::construction) fn translate_curve(
    k: &Kernel,
    orig_curve: &Curve,
    orig_ivl: Extent1d,
    shift: Vec3,
    reverse: bool,
) -> Result<(Curve, Extent1d)> {
    if matches!(orig_curve.kind(), CurveKind::Line(_)) {
        let p0 = orig_curve.evaluate_point(k, orig_ivl.min())? + shift;
        let p1 = orig_curve.evaluate_point(k, orig_ivl.max())? + shift;
        let (a, b) = if reverse { (p1, p0) } else { (p0, p1) };
        let curve = Curve::from(Line::from_points(a, b, 3));
        let ivl = curve.natural_interval();
        return Ok((curve, ivl));
    }
    let mut moved = orig_curve.clone();
    let mut xf = Axis2Placement::IDENTITY;
    xf.translate(shift);
    moved.transform(k, &xf, None)?;
    orient_trimmed_curve(k, moved, orig_ivl, reverse)
}

/// Trims `curve` to `ivl` (propagating any trim error) and reverses its parameterization
/// when `reverse` is true.
///
/// # Errors
///
/// Propagates `Curve::trim` and `Curve::reverse_parameterization` errors.
pub fn orient_trimmed_curve(
    k: &Kernel,
    mut curve: Curve,
    ivl: Extent1d,
    reverse: bool,
) -> Result<(Curve, Extent1d)> {
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        let (a, b) = if reverse { (p1, p0) } else { (p0, p1) };
        let line = Curve::from(Line::from_points(a, b, 3));
        let line_ivl = line.natural_interval();
        return Ok((line, line_ivl));
    }
    let nat = curve.natural_interval();
    let param_tol = EFF_ZERO_SQRT * (1.0 + nat.length());
    let mut trimmed_ivl = ivl;
    if (ivl.min() - nat.min()).abs() > param_tol || (ivl.max() - nat.max()).abs() > param_tol {
        curve.trim(k, &mut trimmed_ivl, TrimMode::Silent)?;
    }
    if reverse {
        curve.reverse_parameterization(k, &trimmed_ivl)?;
    }
    let out_ivl = curve.natural_interval();
    Ok((curve, out_ivl))
}

/// Builds the exact rational arc on a closed `Ellipse` running from STEP angle `a0` to `a1`
/// (in degrees) choosing between the CCW (`a0 -> a0 + ccw`) and CW (`a0 -> a0 - cw`) arcs
/// using `expected_mid` (preserving `> 180°` arcs, including seam-crossing ones).
fn trim_closed_ellipse(
    k: &Kernel,
    ell: &Ellipse,
    t0: f64,
    t1: f64,
    expected_mid: Option<Point3>,
) -> Result<(Curve, Extent1d)> {
    let a0 = ell.convert_t_from_nurbs_to_step(k, t0)?.rem_euclid(360.0);
    let a1 = ell.convert_t_from_nurbs_to_step(k, t1)?.rem_euclid(360.0);
    let ccw_sweep = (a1 - a0).rem_euclid(360.0);
    let cw_sweep = (a0 - a1).rem_euclid(360.0);

    let use_ccw = match expected_mid {
        Some(em) => {
            let mid_ccw = ell.evaluate_step_point((a0 + 0.5 * ccw_sweep).rem_euclid(360.0))?;
            let mid_cw = ell.evaluate_step_point((a1 + 0.5 * cw_sweep).rem_euclid(360.0))?;
            mid_ccw.distance(em) <= mid_cw.distance(em)
        }
        None => ccw_sweep <= cw_sweep,
    };

    let (start_deg, sweep_deg, reverse) = if use_ccw {
        (a0, ccw_sweep, false)
    } else {
        (a1, cw_sweep, true)
    };

    let domain = Extent1d::from_min_max(start_deg, start_deg + sweep_deg);
    let pos = ell.position();
    let opts = EllipseOptions {
        inside_out: false,
        ..EllipseOptions::default()
    };
    let arc = if ell.is_circle_class() {
        Ellipse::new_circle(
            k,
            pos.origin(),
            pos.x_axis(),
            pos.y_axis(),
            domain,
            ell.radius_x,
            &opts,
        )?
    } else {
        Ellipse::new(
            k,
            pos.origin(),
            pos.x_axis(),
            pos.y_axis(),
            domain,
            ell.radius_x,
            ell.radius_y,
            &opts,
        )?
    };
    let mut curve = Curve::from(arc);
    let out_ivl = curve.natural_interval();
    if reverse {
        curve.reverse_parameterization(k, &out_ivl)?;
    }
    let final_ivl = curve.natural_interval();
    Ok((curve, final_ivl))
}

/// Trims a closed `BSplineCurve` across its seam, `[t_hi, u_max]` joined with `[u_min, t_lo]`,
/// and orients it from `start` to `end` (each a parameter and its foot on the curve).
///
/// A piece is left out only where it collapses as a span does in [`trim_curve_between_points`]:
/// within the parameter bound and its ends within `tol` of each other in model units (the arc
/// then ends at the seam, within `tol` of the foot asked for). The parameter bound alone
/// scales with the parametrisation: on a closed circle's NURB 10 in radius it spans more than
/// 3 `tol` at `tol` 1e-5, so a seam-crossing arc 3 `tol` long lost both pieces and came back as
/// the whole loop (tangency-labs/solidcraft#32958). Where both pieces collapse, the arc is the longer one
/// while the feet are more than `tol` apart, and collapses (an error) where they are not; a
/// requested arc is never the loop.
///
/// # Errors
///
/// [`OffsetFailure::Defect`] where the arc collapses; propagates evaluation, trim, join and
/// reversal errors.
fn trim_closed_bspline_across_seam(
    k: &Kernel,
    bsp: &BSplineCurve,
    ivl: Extent1d,
    start: (f64, Point3),
    end: (f64, Point3),
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    let u_min = ivl.min();
    let u_max = ivl.max();
    let param_tol = EFF_ZERO_SQRT * (1.0 + ivl.length());
    let ((t0, q0), (t1, q1)) = (start, end);
    let (lo, hi, q_lo, q_hi, reverse) = if t0 <= t1 {
        // Crossing seam from `t0` down to `u_min` (= `u_max`) down to `t1`:
        // build `[t1, u_max] + [u_min, t0]` then reverse.
        (t0, t1, q0, q1, true)
    } else {
        // Crossing seam from `t0` up to `u_max` (= `u_min`) up to `t1`:
        // build `[t0, u_max] + [u_min, t1]`.
        (t1, t0, q1, q0, false)
    };

    let piece = |from: f64, to: f64| -> Result<BSplineCurve> {
        let mut out = bsp.clone();
        let mut span = Extent1d::from_min_max(from, to);
        out.trim(k, &mut span, TrimMode::Silent)?;
        Ok(out)
    };
    let upper_len = q_hi.distance(bsp.evaluate_point(u_max)?);
    let lower_len = bsp.evaluate_point(u_min)?.distance(q_lo);
    let upper_collapses = u_max - hi <= param_tol && upper_len <= tol;
    let lower_collapses = lo - u_min <= param_tol && lower_len <= tol;
    let mut joined = match (upper_collapses, lower_collapses) {
        (false, false) => {
            let mut upper = piece(hi, u_max)?;
            let mut lower = piece(u_min, lo)?;
            upper.join_with(k, true, &mut lower, false, Some(tol * 10.0))?;
            upper
        }
        (false, true) => piece(hi, u_max)?,
        (true, false) => piece(u_min, lo)?,
        (true, true) => {
            if q0.distance(q1) <= tol {
                return Err(failed(OffsetFailure::Defect {
                    why: "trim_curve_between_points collapsed a seam-crossing arc to a point",
                }));
            }
            if upper_len >= lower_len {
                piece(hi, u_max)?
            } else {
                piece(u_min, lo)?
            }
        }
    };

    let j_ivl = joined.natural_interval();
    if reverse {
        joined.reverse_parameterization(&j_ivl)?;
    }
    let curve = Curve::from(joined);
    let out_ivl = curve.natural_interval();
    Ok((curve, out_ivl))
}

/// Re-anchors a closed curve (`Ellipse` or closed `BSplineCurve`) so its seam starts and ends
/// at parameter `t_start`, preserving its exact geometry and traversal direction.
fn reanchor_closed_curve(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    t_start: f64,
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    let param_tol = EFF_ZERO_SQRT * (1.0 + ivl.length());
    if (t_start - ivl.min()).abs() <= param_tol || (ivl.max() - t_start).abs() <= param_tol {
        return Ok((curve.clone(), ivl));
    }
    match curve.kind() {
        CurveKind::Ellipse(ell) => {
            let a0 = ell
                .convert_t_from_nurbs_to_step(k, t_start)?
                .rem_euclid(360.0);
            let domain = Extent1d::from_min_max(a0, a0 + 360.0);
            let pos = ell.position();
            let opts = EllipseOptions {
                inside_out: false,
                ..EllipseOptions::default()
            };
            let arc = if ell.is_circle_class() {
                Ellipse::new_circle(
                    k,
                    pos.origin(),
                    pos.x_axis(),
                    pos.y_axis(),
                    domain,
                    ell.radius_x,
                    &opts,
                )?
            } else {
                Ellipse::new(
                    k,
                    pos.origin(),
                    pos.x_axis(),
                    pos.y_axis(),
                    domain,
                    ell.radius_x,
                    ell.radius_y,
                    &opts,
                )?
            };
            let out = Curve::from(arc);
            let out_ivl = out.natural_interval();
            Ok((out, out_ivl))
        }
        CurveKind::BSpline(bsp) => {
            let mut upper = bsp.clone();
            let mut u_ivl = Extent1d::from_min_max(t_start, ivl.max());
            upper.trim(k, &mut u_ivl, TrimMode::Silent)?;
            let mut lower = bsp.clone();
            let mut l_ivl = Extent1d::from_min_max(ivl.min(), t_start);
            lower.trim(k, &mut l_ivl, TrimMode::Silent)?;
            upper.join_with(k, true, &mut lower, false, Some(tol * 10.0))?;
            let out = Curve::from(upper);
            let out_ivl = out.natural_interval();
            Ok((out, out_ivl))
        }
        _ => Err(failed(OffsetFailure::Defect {
            why: "closed curve kind cannot be re-anchored at a new seam parameter",
        })),
    }
}

/// Trims an existing curve (line, conic, or B-spline) cleanly between `p_start` and `p_end`.
///
/// For lines, endpoints are projected onto the source line (never replacing the line with a
/// shifted segment off the source planes). On closed periodic curves (circles, ellipses,
/// closed B-splines), `expected_mid` selects between the direct arc and the seam-crossing arc
/// so arcs longer than 180° keep their source traversal, and full-loop requests re-anchor the
/// seam when `p_start` does not sit on the existing seam.
///
/// A full loop is asked for by one point: `p_start` and `p_end` within `tol` of each other.
/// Two distinct points (further apart) get the arc between them however near they are, even
/// on a closed curve whose seam joins within `10 tol`: a lamina corner's free segment between
/// two crossings 2 to 10 `tol` apart on a closed mitre is that short arc, not the loop
/// (tangency-labs/solidcraft#32958). A span collapses only where its ends' feet
/// are within `tol` of each other in model units, as for a line; the parameter bound alone
/// would scale with the parametrisation (on a closed circle's NURB 10 in radius it refused a
/// span 3 `tol` long at `tol` 1e-5). Each piece of a seam-crossing arc on a closed B-spline is
/// judged the same way, so that arc is never returned as the loop either.
///
/// # Errors
///
/// Propagates [`closest_param_on_curve`], `Curve::trim`, and reversal errors (never silently
/// returns an untrimmed curve on error); [`OffsetFailure::Defect`] for a span that collapses,
/// or a seam-crossing arc that collapses.
pub fn trim_curve_between_points(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
    p_start: Point3,
    p_end: Point3,
    expected_mid: Option<Point3>,
    tol: f64,
) -> Result<(Curve, Extent1d)> {
    // Exact straight segment projected onto the source line (never off the source branch).
    if matches!(curve.kind(), CurveKind::Line(_)) {
        // Collapse is judged in model units: a parameter bound would scale with the line's
        // length (a `[0, 1]` line 80 long would reject a span of 1.6e-4, far above `tol`).
        let (_, q0, _) = closest_param_on_curve(k, curve, ivl, p_start, tol)?;
        let (_, q1, _) = closest_param_on_curve(k, curve, ivl, p_end, tol)?;
        if q0.distance(q1) <= tol {
            return Err(failed(OffsetFailure::Defect {
                why: "trim_curve_between_points collapsed a line onto a zero-length span",
            }));
        }
        let line = Curve::from(Line::from_points(q0, q1, 3));
        let line_ivl = line.natural_interval();
        return Ok((line, line_ivl));
    }

    let c0 = curve.evaluate_point(k, ivl.min())?;
    let c1 = curve.evaluate_point(k, ivl.max())?;
    let seam_tol = tol * 10.0;
    let is_closed = c0.distance(c1) <= seam_tol;

    // Closed curve asked for whole (one point for both ends): return unchanged when already
    // anchored at `p_start`, or re-anchor the loop at `p_start`. Two points further apart than
    // `tol` are distinct and get the arc between them.
    if is_closed && p_start.distance(p_end) <= tol {
        if p_start.distance(c0) <= seam_tol {
            return Ok((curve.clone(), ivl));
        }
        let (t0, _, _) = closest_param_on_curve(k, curve, ivl, p_start, tol)?;
        return reanchor_closed_curve(k, curve, ivl, t0, tol);
    }

    let (t0, q0, _) = closest_param_on_curve(k, curve, ivl, p_start, tol)?;
    let (t1, q1, _) = closest_param_on_curve(k, curve, ivl, p_end, tol)?;

    if is_closed {
        if let CurveKind::Ellipse(ell) = curve.kind() {
            return trim_closed_ellipse(k, ell, t0, t1, expected_mid);
        }

        // General closed curve (e.g. closed B-spline): compare direct arc `[t_lo, t_hi]`
        // against the seam-crossing arc using `expected_mid` (or shorter arc when `None`).
        let u_min = ivl.min();
        let u_max = ivl.max();
        let period = u_max - u_min;
        let t_lo = t0.min(t1);
        let t_hi = t0.max(t1);
        let direct_len = t_hi - t_lo;
        let wrap_len = period - direct_len;

        let mid_direct = curve.evaluate_point(k, 0.5 * (t_lo + t_hi))?;
        let mut t_wrap_mid = t_hi + 0.5 * wrap_len;
        if t_wrap_mid > u_max {
            t_wrap_mid -= period;
        }
        let mid_wrap = curve.evaluate_point(k, t_wrap_mid.max(u_min).min(u_max))?;

        let take_wrap = match expected_mid {
            Some(em) => mid_wrap.distance(em) < mid_direct.distance(em),
            None => wrap_len < direct_len,
        };
        if take_wrap {
            if let CurveKind::BSpline(bsp) = curve.kind() {
                return trim_closed_bspline_across_seam(k, bsp, ivl, (t0, q0), (t1, q1), tol);
            }
        }
    }

    let param_tol = EFF_ZERO_SQRT * (1.0 + ivl.length());
    if (t1 - t0).abs() <= param_tol && q0.distance(q1) <= tol {
        return Err(failed(OffsetFailure::Defect {
            why: "trim_curve_between_points collapsed to a zero-length parameter interval",
        }));
    }

    let reverse = t1 < t0;
    let span = Extent1d::from_min_max(t0.min(t1), t0.max(t1));
    let mut trimmed = curve.clone();
    let mut span_mut = span;
    trimmed.trim(k, &mut span_mut, TrimMode::Silent)?;
    if reverse {
        trimmed.reverse_parameterization(k, &span_mut)?;
    }
    let out_ivl = trimmed.natural_interval();
    Ok((trimmed, out_ivl))
}

/// Converts a trimmed `Curve` into its exact `BSplineCurve` form suitable as a rail of a
/// ruled step wall — preserving exact lines and exact rational NURB forms for conics
/// (`Ellipse`, `Hyperbola`, `Parabola`) over `ivl` without sampling chord polylines.
pub(crate) fn curve_to_bspline_rail(
    k: &Kernel,
    curve: &Curve,
    ivl: Extent1d,
) -> Result<BSplineCurve> {
    if matches!(curve.kind(), CurveKind::Line(_)) {
        let p0 = curve.evaluate_point(k, ivl.min())?;
        let p1 = curve.evaluate_point(k, ivl.max())?;
        return BSplineCurve::create_line_segment(3, p0, p1);
    }

    // Ensure the curve is trimmed to `ivl` before extracting its exact NURB form.
    let mut trimmed = curve.clone();
    let nat = trimmed.natural_interval();
    let param_tol = EFF_ZERO_SQRT * (1.0 + nat.length());
    if (ivl.min() - nat.min()).abs() > param_tol || (ivl.max() - nat.max()).abs() > param_tol {
        let mut span = ivl;
        trimmed.trim(k, &mut span, TrimMode::Silent)?;
    }

    match trimmed.kind_mut() {
        CurveKind::BSpline(bsp) => Ok(bsp.clone()),
        CurveKind::Ellipse(ell) => {
            if ell.base.gw_nurb().is_none() {
                ell.make_nurb(k)?;
            }
            Ok(ell.base.clone())
        }
        CurveKind::Hyperbola(hyp) => {
            if hyp.base.gw_nurb().is_none() {
                hyp.make_nurb(None)?;
            }
            Ok(hyp.base.clone())
        }
        CurveKind::Parabola(par) => {
            if par.base().gw_nurb().is_none() {
                par.make_nurb(None)?;
            }
            Ok(par.base().clone())
        }
        _ => Err(failed(OffsetFailure::Defect {
            why: "step-wall rail curve kind has no exact NURB representation",
        })),
    }
}

/// The defect of a step wall one of whose rails has collapsed to a point beside an open one
/// (its ends and its quarter points all within the seam test of its start).
pub const STEP_WALL_RAIL_COLLAPSED: &str =
    "a step-wall rail collapsed to a point beside an open one";

/// Whether `rail` over `ivl`, starting at `start`, stays within `within` of its start at its
/// quarter points and end: a rail of no length, where a closed rail goes round and comes back.
fn rail_collapsed(
    k: &Kernel,
    rail: &Curve,
    ivl: Extent1d,
    start: Point3,
    within: f64,
) -> Result<bool> {
    for step in 1..=4 {
        let t = ivl.min() + 0.25 * f64::from(step) * ivl.length();
        if rail.evaluate_point(k, t)?.distance(start) > within {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Unified ruled step-wall surface between `rail_from` and `rail_to`, used identically for
/// tangent open-face steps (D1/D2) and thicken lamina edges (§1.2, §4).
///
/// Preserves exact line and exact rational conic rails (never discretizing circles/ellipses
/// into chords), aligns closed-rail seams before ruling so rotated circle frames never twist
/// or collapse, and only adopts an analytic recognition (`Plane`/`Cone`) when
/// [`curve_on_surfaces`] proves both boundary rails lie on the analytic replacement within
/// `tol`, or the plane its rails' control net lies in ([`plane_of_ruled_net`]) with the bound
/// on the net's distance from it, which the wall records ([`StepWallSurface::tolerance`]).
///
/// # Errors
///
/// Propagates rail conversion, seam alignment, trim, reversal, or ruled-surface errors.
pub fn build_step_wall_surface(
    k: &Kernel,
    rail_from: &Curve,
    ivl_from: Extent1d,
    rail_to: &Curve,
    ivl_to: Extent1d,
    tol: f64,
) -> Result<StepWallSurface> {
    // Align closed-rail seams before converting to NURBS so two coaxial circles with rotated
    // basis frames pair corresponding azimuths instead of twisting or collapsing the wall.
    let seam_tol = tol * 10.0;
    let from_p0 = rail_from.evaluate_point(k, ivl_from.min())?;
    let from_p1 = rail_from.evaluate_point(k, ivl_from.max())?;
    let to_p0 = rail_to.evaluate_point(k, ivl_to.min())?;
    let to_p1 = rail_to.evaluate_point(k, ivl_to.max())?;
    let from_closed = from_p0.distance(from_p1) <= seam_tol;
    let to_closed = to_p0.distance(to_p1) <= seam_tol;
    if from_closed != to_closed {
        // A rail whose ends meet only because it is shorter than `seam_tol` is not closed: it
        // has collapsed (a free edge's offset on a face closing to nothing at its mitres), and
        // is said so, not as a closed rail beside an open one.
        let (rail, ivl, start) = if from_closed {
            (rail_from, ivl_from, from_p0)
        } else {
            (rail_to, ivl_to, to_p0)
        };
        let why = if rail_collapsed(k, rail, ivl, start, seam_tol)? {
            STEP_WALL_RAIL_COLLAPSED
        } else {
            "step-wall rails must either both be closed or both be open"
        };
        return Err(failed(OffsetFailure::Defect { why }));
    }
    let (aligned_to, aligned_ivl_to) = if from_closed {
        let (t2_start, p2_start, _) = closest_param_on_curve(k, rail_to, ivl_to, from_p0, tol)?;
        if p2_start.distance(to_p0) > seam_tol {
            reanchor_closed_curve(k, rail_to, ivl_to, t2_start, tol)?
        } else {
            (rail_to.clone(), ivl_to)
        }
    } else {
        (rail_to.clone(), ivl_to)
    };

    let r1 = curve_to_bspline_rail(k, rail_from, ivl_from)?;
    let mut r2 = curve_to_bspline_rail(k, &aligned_to, aligned_ivl_to)?;

    // Ensure r2 runs in the same direction as r1 along the shared source edge.
    let i1 = r1.natural_interval();
    let i2 = r2.natural_interval();
    let mut same = 0.0_f64;
    let mut rev = 0.0_f64;
    for step in 1..=3 {
        let t = 0.25 * f64::from(step);
        let p1 = r1.evaluate_point(i1.evaluate(t))?;
        let p2 = r2.evaluate_point(i2.evaluate(t))?;
        let p2r = r2.evaluate_point(i2.evaluate(1.0 - t))?;
        same += p1.distance(p2);
        rev += p1.distance(p2r);
    }
    if rev < same {
        r2.reverse_parameterization(&i2)?;
    }

    let (surface, net_bound) = ruled_with_proved_analytic(k, r1, r2, None, true, tol)?;
    let tolerance = match (net_bound, surface.kind()) {
        (Some(bound), _) => bound,
        (None, SurfaceKind::Plane(_) | SurfaceKind::Cone(_)) => 0.0,
        (None, _) => tol,
    };
    Ok(StepWallSurface { surface, tolerance })
}

/// A step wall's surface ([`build_step_wall_surface`]) and the tolerance its sheet records.
#[derive(Debug, Clone)]
pub struct StepWallSurface {
    /// The ruled surface between the rails, or the analytic surface or plane adopted for it.
    pub surface: Surface,
    /// How far the wall may lie from `surface`: `tol` for the ruled surface, 0 for a `Plane`
    /// or `Cone` the recogniser gave and the incidence proof confirmed, and for the plane of
    /// the rails' net the proved bound on the net's distance from it (at most `tol`).
    pub tolerance: f64,
}

/// The ruled surface between the rails `r1` and `r2` (`u` linear), adopting an analytic
/// `Plane` or `Cone` only where [`curve_on_surfaces`] proves both rails and the mid ruling lie
/// on it within `tol` (a `Cone` only where `cone`): the one ruling for step walls and lamina
/// corner steps alike. Where
/// `r2` is collapsed onto `apex` (a corner step's cone), the apex's distance from the
/// surface stands for `r2`'s proof, which a curve of one point cannot give.
///
/// Returns the surface and, where it is the plane of the rails' net ([`plane_of_ruled_net`]),
/// the proved bound on the net's distance from it, which the caller records.
///
/// # Errors
///
/// Propagates ruled-surface, iso-curve, analytic recognition (other than its refusal) or
/// incidence-proof errors.
fn ruled_with_proved_analytic(
    k: &Kernel,
    r1: BSplineCurve,
    r2: BSplineCurve,
    apex: Option<Point3>,
    cone: bool,
    tol: f64,
) -> Result<(Surface, Option<f64>)> {
    // Where the recogniser proves no plane, the plane the rails' nets lie in (a step wall's
    // trapezoid, a triangle to an apex), within `tol` with its bound. Only nets of positive
    // weights (whose curves lie in their hulls) are read.
    let net = match (rail_net_points(&r1)?, rail_net_points(&r2)?) {
        (Some(mut a), Some(b)) => {
            a.extend(b);
            Some(a)
        }
        _ => None,
    };
    let flat = |surf: Surface| -> Result<(Surface, Option<f64>)> {
        Ok(match net.as_deref() {
            Some(points) => match plane_of_ruled_net(points, tol)? {
                Some((plane, bound)) => (plane, Some(bound)),
                None => (surf, None),
            },
            None => (surf, None),
        })
    };
    let ruled = BSplineSurface::create_ruled_surface(&r1, &r2, SurfParamType::U)?;
    let mid_u = ruled.natural_uv_domain().u_interval().mid();
    let mid_iso = ruled.create_iso_parametric_curve(
        k,
        SurfParamType::U,
        mid_u,
        IsoCurveOptions {
            domain: None,
            uv_iso_curve: false,
        },
    )?;
    let mid_curve = Curve::from(mid_iso.curve);
    let surf = Surface::from(ruled);
    // Only replace the exact ruled surface with an analytic Plane/Cone when `curve_on_surfaces`
    // proves BOTH boundary rails AND the mid-ruling iso-curve `u = mid` lie on the analytic
    // replacement within `tol`. Because the ruled surface is linear in `u` and Planes/Cones are
    // degree <= 2 implicit surfaces, proving u ∈ {0, 0.5, 1} encloses the whole ruled surface.
    match surf.copy_and_add_analytics(k) {
        Ok(analytic)
            if matches!(analytic.kind(), SurfaceKind::Plane(_))
                || (cone && matches!(analytic.kind(), SurfaceKind::Cone(_))) =>
        {
            let check_surf = match analytic.kind() {
                SurfaceKind::Cone(_) => {
                    with_nurb(k, &analytic)?.map(|cow| Surface::from(cow.into_owned()))
                }
                _ => surface_for_incidence_proof(k, &analytic)?,
            };
            let proved = match check_surf.as_ref() {
                Some(cs) => {
                    // A proof that cannot be made (a corner step's rail collapsed to its apex,
                    // a degenerate curve) leaves the exact ruled surface: only cancellation
                    // stops here.
                    let on = |c: &Curve| -> Result<bool> {
                        match curve_on_surfaces(k, c, c.natural_interval(), [cs, cs], tol) {
                            Err(e) if !e.is_cancelled() => Ok(false),
                            other => other,
                        }
                    };
                    let c1 = Curve::from(r1);
                    let second = match apex {
                        Some(apex) => match surface_closest_point(k, cs, apex) {
                            Ok(cp) => cp.closest.distance <= tol,
                            Err(e) if e.is_cancelled() => return Err(e),
                            Err(_) => false,
                        },
                        None => on(&Curve::from(r2))?,
                    };
                    on(&c1)? && second && on(&mid_curve)?
                }
                None => false,
            };
            if proved {
                if matches!(analytic.kind(), SurfaceKind::Cone(_)) {
                    let ext_dist = tol.max(1e-3) * 10.0;
                    let mut extended = analytic;
                    for side in [BoxSide::VMin, BoxSide::VMax] {
                        let dom = extended.natural_uv_domain_with_nurb(k)?;
                        match extended.continued(k, &dom, side, ext_dist) {
                            Ok(grown) => extended = grown,
                            Err(SolidError::ExtendRefused {
                                distance: Some(room),
                                ..
                            }) if room.is_finite() && room > 1e-9 => {
                                if let Ok(grown) = extended.continued(k, &dom, side, room) {
                                    extended = grown;
                                }
                            }
                            Err(
                                SolidError::ExtendRefused { .. }
                                | SolidError::InvalidInput { .. }
                                | SolidError::Unsupported { .. },
                            ) => {}
                            Err(e) => return Err(e),
                        }
                    }
                    Ok((extended, None))
                } else {
                    Ok((analytic, None))
                }
            } else {
                flat(surf)
            }
        }
        Err(e) if e.is_cancelled() => Err(e),
        Ok(_) | Err(_) => flat(surf),
    }
}

/// The Euclidean control points of `rail`, each with a bound on its distance from the true
/// point, or `None` where a weight of a rational rail is not finite and positive (its curve
/// then need not lie in the points' hull). A polynomial rail's points are its stored ones
/// (bound 0). A rational rail's are the quotients of its homogeneous points by their weights,
/// each coordinate rounded to within `ε / 2` of its value relative, so a point lies within
/// about `ε / 2` times its length of the true one. Its bound is `ε` times the sum of its
/// coordinates' magnitudes, at least twice that, which also holds the bound's own rounding.
///
/// # Errors
///
/// Propagates the rail's NURB access errors.
fn rail_net_points(rail: &BSplineCurve) -> Result<Option<Vec<(Point3, f64)>>> {
    let rational = rail.is_rational()?;
    let mut out = Vec::new();
    for c in rail.nurb_ref()?.cpts() {
        if rational {
            if !(c.w.is_finite() && c.w > 0.0) {
                return Ok(None);
            }
            let p = Point3::new(c.x / c.w, c.y / c.w, c.z / c.w);
            let rounding = f64::EPSILON * (p.x.abs() + p.y.abs() + p.z.abs());
            out.push((p, rounding));
        } else {
            out.push((Point3::new(c.x, c.y, c.z), 0.0));
        }
    }
    Ok(Some(out))
}

/// The plane through the control points `net` of a ruled surface's two rails (weights
/// positive), with the bound on their distance from it, when that bound is within `tol`; else
/// `None` (also for a net with no two directions). Each point comes with the bound on its own
/// rounding ([`rail_net_points`]: a rational rail's points are divided by their weights). The
/// bound is the largest distance measured in the net's own frame plus that point's rounding
/// and the frame's (`64 ε` times the net's extent from its first point), so it encloses the
/// true distance even where the measured one is 0, and a net too long or too far out for that
/// rounding to stay within `tol` gets no plane. A ruled surface of positive
/// weights lies in the convex hull of its control points, so it lies within the bound of the
/// plane, which the caller records as the face's tolerance. The plane is made from the points
/// rather than recognised from the net, whose recogniser needs square corners (a trapezoid or a
/// rail collapsed onto an apex has none) and which the kernel's face caches would otherwise
/// subdivide. Its frame is the first point, the direction to the point furthest from it and the
/// square direction towards the point furthest off that line; its domain is the points' box in
/// that frame widened by a quarter of the net's extent, so it covers every trim with room for
/// the closedness check; it carries its NURB (the bilinear net over the domain).
///
/// The room is what lets [`curve_on_surfaces`] prove an edge that runs along the box's border
/// (one side of a corner step's triangle always does): the check encloses each piece of the edge
/// in a box along the world's axes and counts how far that box reaches past the domain. With only
/// `tol` of room, an edge askew to those axes had to be cut into pieces about `tol` long, more
/// than the check may examine, and the corner was refused
/// (`a_corner_sheet_skewed_by_45_degrees_thickens_into_the_corner` in solidcore-ops). No
/// two of the points are further apart than twice the extent and the check starts from sixteenths
/// of an edge, so a straight edge's boxes reach at most an eighth of the extent past it.
///
/// # Errors
///
/// Propagates the plane's NURB construction errors.
fn plane_of_ruled_net(net: &[(Point3, f64)], tol: f64) -> Result<Option<(Surface, f64)>> {
    let Some(&(origin, _)) = net.first() else {
        return Ok(None);
    };
    let far = net
        .iter()
        .map(|&(p, _)| p)
        .max_by(|a, b| a.distance(origin).total_cmp(&b.distance(origin)));
    let Some(far) = far else {
        return Ok(None);
    };
    let len = far.distance(origin);
    if !len.is_finite() || len <= tol {
        return Ok(None);
    }
    let x = (far - origin) * (1.0 / len);
    let off = |p: Point3| {
        let d = p - origin;
        d - x * d.dot(x)
    };
    let side = net
        .iter()
        .map(|&(p, _)| off(p))
        .max_by(|a, b| a.length().total_cmp(&b.length()));
    let Some(side) = side else {
        return Ok(None);
    };
    let h = side.length();
    if !h.is_finite() || h <= tol {
        return Ok(None);
    }
    let y = side * (1.0 / h);
    let n = x.cross(y);
    let rounding = 64.0 * f64::EPSILON * len;
    let mut bound = rounding;
    let (mut u0, mut v0, mut u1, mut v1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for &(p, point_rounding) in net {
        let d = p - origin;
        let off_plane = d.dot(n).abs() + rounding + point_rounding;
        if !off_plane.is_finite() || off_plane > tol {
            return Ok(None);
        }
        bound = bound.max(off_plane);
        let (u, v) = (d.dot(x), d.dot(y));
        (u0, v0, u1, v1) = (u0.min(u), v0.min(v), u1.max(u), v1.max(v));
    }
    let room = tol + 0.25 * len;
    let domain = Extent2d::from_bounds(u0 - room, v0 - room, u1 + room, v1 + room);
    let mut plane = Plane::new(origin, x, y, Vec2::new(1.0, 1.0), &domain);
    plane.make_nurb()?;
    Ok(Some((Surface::from(plane), bound)))
}

/// One side of a lamina corner step (#32027): the free mitre segment between the two walls'
/// corners on that side, or the single corner both walls end at.
#[derive(Debug, Clone)]
pub enum CornerStepRail {
    /// The free mitre segment, parameterized from the first wall's corner to the second's.
    Segment {
        /// The segment's curve.
        curve: Box<Curve>,
        /// The segment's interval on `curve`.
        interval: Extent1d,
    },
    /// The corner both walls end at.
    Apex(Point3),
}

/// The surface of a lamina corner step (#32027): the ruled surface between its two sides (to
/// the apex where one side is a single corner), adopting a `Plane` by the same proof as a step
/// wall ([`build_step_wall_surface`]), or the plane its net lies in
/// ([`plane_of_ruled_net`]; a straight segment and an apex always do). A plane proved on the boundary rulings holds along each
/// ruling within the proof's `tol` (the distance is affine along a line), which the step
/// records as its tolerance; a proved cone would not be enclosed that way, so none is adopted.
///
/// The two sides run the same way (first wall's corner to second's), so each ruling joins
/// one wall's two corners and the surface's boundary rulings are the walls' end rulings.
///
/// # Errors
///
/// [`OffsetFailure::Defect`] when both sides are single corners (no step) or a segment's
/// rail has no exact NURB form; propagates ruled-surface or incidence-proof errors.
pub fn build_corner_step_surface(
    k: &Kernel,
    side_one: &CornerStepRail,
    side_two: &CornerStepRail,
    tol: f64,
) -> Result<Surface> {
    let (r1, r2) = match (side_one, side_two) {
        (
            CornerStepRail::Segment { curve, interval },
            CornerStepRail::Segment {
                curve: other,
                interval: other_ivl,
            },
        ) => (
            curve_to_bspline_rail(k, curve, *interval)?,
            curve_to_bspline_rail(k, other, *other_ivl)?,
        ),
        (CornerStepRail::Segment { curve, interval }, CornerStepRail::Apex(apex))
        | (CornerStepRail::Apex(apex), CornerStepRail::Segment { curve, interval }) => {
            let rail = curve_to_bspline_rail(k, curve, *interval)?;
            let collapsed = collapsed_rail(&rail, *apex)?;
            return Ok(ruled_with_proved_analytic(k, rail, collapsed, Some(*apex), false, tol)?.0);
        }
        (CornerStepRail::Apex(_), CornerStepRail::Apex(_)) => {
            return Err(failed(OffsetFailure::Defect {
                why: "a lamina corner step needs a free mitre segment on one side",
            }));
        }
    };
    Ok(ruled_with_proved_analytic(k, r1, r2, None, false, tol)?.0)
}

/// `rail` collapsed onto `apex`: the same degree, knots and weights, every control point at
/// `apex`, so the ruled surface to it is the exact cone over `rail` with that apex.
pub(crate) fn collapsed_rail(rail: &BSplineCurve, apex: Point3) -> Result<BSplineCurve> {
    let rational = rail.is_rational()?;
    let nurb = rail.nurb_ref()?;
    let pw: Vec<CPoint> = nurb
        .cpts()
        .iter()
        .map(|c| {
            if rational {
                CPoint::new(apex.x * c.w, apex.y * c.w, apex.z * c.w, c.w)
            } else {
                CPoint::new(apex.x, apex.y, apex.z, c.w)
            }
        })
        .collect();
    BSplineCurve::from_data(3, nurb.n(), nurb.m(), nurb.degree(), &pw, nurb.knots())
}

/// Evaluates a displaced point at normalized parameter fraction `frac_along_a` along `eu_a`
/// (respecting edgeuse orientation; `AcrossSpine` edges evaluate `eu_b` in the opposite
/// direction along its edge) and returns the offset midpoint or preferred regular sheet side.
///
/// # Errors
///
/// Propagates missing edge/interval or binormal evaluation errors.
#[allow(clippy::too_many_arguments)]
pub fn expected_edge_point(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    d_a: f64,
    eu_b: EdgeuseId,
    d_b: f64,
    frac_along_a: f64,
    prefer_a_only: bool,
    prefer_b_only: bool,
) -> Result<Point3> {
    let ea_id = eu1::edge(brep, eu_a)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }))?;
    let eb_id = eu1::edge(brep, eu_b)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_b }))?;
    let fa = if eu1::orientation(brep, eu_a)? == OrientType::Opposite {
        1.0 - frac_along_a
    } else {
        frac_along_a
    };
    let fb = if ea_id == eb_id {
        fa
    } else {
        let frac_b_dir = 1.0 - frac_along_a;
        if eu1::orientation(brep, eu_b)? == OrientType::Opposite {
            1.0 - frac_b_dir
        } else {
            frac_b_dir
        }
    };
    let param_a = edge::interval(brep, ea_id)?.evaluate(fa);
    let param_b = edge::interval(brep, eb_id)?.evaluate(fb);
    let binorm_opts = eu3::BinormalOptions::default();
    let ea = eu3::evaluate_binormal(k, brep, eu_a, param_a, false, &binorm_opts)?;
    let eb = eu3::evaluate_binormal(k, brep, eu_b, param_b, false, &binorm_opts)?;
    let na = ea.face_normal.unitize()?;
    let nb = eb.face_normal.unitize()?;
    let pa = ea.point + na * d_a;
    let pb = eb.point + nb * d_b;
    if prefer_a_only {
        return Ok(pa);
    }
    if prefer_b_only {
        return Ok(pb);
    }
    Ok(Point3::new(
        0.5 * (pa.x + pb.x),
        0.5 * (pa.y + pb.y),
        0.5 * (pa.z + pb.z),
    ))
}

/// Returns `Some(circle)` when `curve` is either a circular [`CurveKind::Ellipse`] or a
/// rational circular [`CurveKind::BSpline`] recognized via [`Ellipse::is_nurb_curve_circle`].
fn curve_as_circle(k: &Kernel, curve: &Curve) -> Result<Option<Ellipse>> {
    match curve.kind() {
        CurveKind::Ellipse(ell) if ell.is_circle_class() => Ok(Some(ell.clone())),
        CurveKind::BSpline(_) => Ellipse::is_nurb_curve_circle(k, curve, None),
        _ => Ok(None),
    }
}

/// Evaluates the midpoint of a shared edge displaced by the mean of `d_a` and `d_b` along
/// its two face normals (used as the anchor to select the right SSI branch and periodic arc).
///
/// Evaluates each edgeuse at its own edge's midpoint parameter
/// `edge::interval(brep, edge).evaluate(0.5)`.
///
/// # Errors
///
/// Propagates missing edge/interval or binormal evaluation errors.
pub fn expected_edge_midpoint(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    d_a: f64,
    eu_b: EdgeuseId,
    d_b: f64,
) -> Result<Point3> {
    expected_edge_point(k, brep, eu_a, d_a, eu_b, d_b, 0.5, false, false)
}

/// Intersects the two displaced tangent planes `(p_a + d_a n_a, n_a)` and
/// `(p_b + d_b n_b, n_b)` evaluated at each edgeuse's own edge midpoint, returning
/// `Some((origin, unit_dir))` when the two tangent planes intersect cleanly.
///
/// # Errors
///
/// Propagates missing edge/interval, binormal evaluation, or plane intersection errors.
pub fn sharp_edge_tangent_line(
    k: &Kernel,
    brep: &mut Brep,
    eu_a: EdgeuseId,
    d_a: f64,
    eu_b: EdgeuseId,
    d_b: f64,
    tol: f64,
) -> Result<Option<(Point3, Vec3)>> {
    let ea_id = eu1::edge(brep, eu_a)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_a }))?;
    let eb_id = eu1::edge(brep, eu_b)?
        .ok_or_else(|| failed(OffsetFailure::EdgeuseHasNoEdge { edgeuse: eu_b }))?;
    let param_a = edge::interval(brep, ea_id)?.evaluate(0.5);
    let param_b = edge::interval(brep, eb_id)?.evaluate(0.5);
    let binorm_opts = eu3::BinormalOptions::default();
    let ea = eu3::evaluate_binormal(k, brep, eu_a, param_a, false, &binorm_opts)?;
    let eb = eu3::evaluate_binormal(k, brep, eu_b, param_b, false, &binorm_opts)?;
    let na = ea.face_normal.unitize()?;
    let nb = eb.face_normal.unitize()?;
    let pa = ea.point + na * d_a;
    let pb = eb.point + nb * d_b;
    let dtol = datum_tolerances(k, tol);
    let plane_a = datum::Plane::from_normal(pa, na)?;
    let plane_b = datum::Plane::from_normal(pb, nb)?;
    match datum::planes_meet(&plane_a, &plane_b, &dtol) {
        Ok(line) => Ok(Some((line.origin, line.direction))),
        Err(ref e)
            if matches!(
                e.failure().map(|f| &f.reason),
                Some(Reason::Datum(DatumFailure::ParallelPlanes))
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// Returns `true` when `eu` is a lamina (free boundary) edgeuse with no distinct radial face.
///
/// # Errors
///
/// Propagates topology lookup errors.
pub fn is_lamina_edge(brep: &Brep, eu: EdgeuseId) -> Result<bool> {
    let Some(e_id) = eu1::edge(brep, eu)? else {
        return Ok(false);
    };
    edge::is_lamina(brep, e_id)
}

/// Returns `(start_vertex, end_vertex)` of edgeuse `eu` in its loop traversal direction.
///
/// # Errors
///
/// Returns [`OffsetFailure::Defect`] if either vertexuse lacks a vertex.
pub fn edgeuse_vertices(brep: &Brep, eu: EdgeuseId) -> Result<(VertexId, VertexId)> {
    let missing_v = || {
        failed(OffsetFailure::Defect {
            why: "edgeuse lacks a start or end vertex",
        })
    };
    let vu0 = eu1::vertexuse(brep, eu)?.ok_or_else(missing_v)?;
    let v0 = vertexuse::vertex(brep, vu0)?.ok_or_else(missing_v)?;
    let mate = eu1::mate(brep, eu)?.ok_or_else(missing_v)?;
    let vu1 = eu1::vertexuse(brep, mate)?.ok_or_else(missing_v)?;
    let v1 = vertexuse::vertex(brep, vu1)?.ok_or_else(missing_v)?;
    Ok((v0, v1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed square, 10 a side, as a degree-1 B-spline over `[0, 1]` with a span per side
    /// (40 units of curve per unit of parameter), its seam at the corner `(0, 0)`. The points
    /// at parameters `5e-7` and `1 - 5e-7` are `(2e-5, 0)` and `(0, 2e-5)`: `2.8e-5` apart,
    /// more than `tol = 1e-5`, so distinct. The arc between them across the seam is the
    /// shorter (`1e-6` of parameter against `1 - 1e-6`), two pieces each `2e-5` long and each
    /// `5e-7` of parameter, under the cutoff `1e-6 (1 + 1) = 2e-6`. So the trim is that arc:
    /// it starts at `(2e-5, 0)`, ends at `(0, 2e-5)` and its middle is the seam corner, never
    /// the whole loop (whose middle is the far corner `(10, 10)`).
    #[test]
    fn a_short_arc_across_a_closed_splines_seam_is_not_the_whole_loop() {
        let k = Kernel::default();
        let corner = |x: f64, y: f64| CPoint::new(x, y, 0.0, 1.0);
        let pw = [
            corner(0.0, 0.0),
            corner(10.0, 0.0),
            corner(10.0, 10.0),
            corner(0.0, 10.0),
            corner(0.0, 0.0),
        ];
        let knots = [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let square = Curve::from(BSplineCurve::from_data(3, 4, 6, 1, &pw, &knots).unwrap());
        let ivl = square.natural_interval();
        let tol = 1e-5;
        let p_start = Point3::new(2e-5, 0.0, 0.0);
        let p_end = Point3::new(0.0, 2e-5, 0.0);
        let (arc, arc_ivl) =
            trim_curve_between_points(&k, &square, ivl, p_start, p_end, None, tol).unwrap();
        let start = arc.evaluate_point(&k, arc_ivl.min()).unwrap();
        let end = arc.evaluate_point(&k, arc_ivl.max()).unwrap();
        assert!(start.distance(p_start) <= tol, "start {start:?}");
        assert!(end.distance(p_end) <= tol, "end {end:?}");
        // every point of the arc lies within its two ends' `2e-5` of the seam corner
        for i in 0..=8 {
            let t = arc_ivl.min() + arc_ivl.length() * f64::from(i) / 8.0;
            let p = arc.evaluate_point(&k, t).unwrap();
            assert!(
                p.distance(Point3::new(0.0, 0.0, 0.0)) <= 2e-5 + tol,
                "at {t}: {p:?}"
            );
        }
    }
}
