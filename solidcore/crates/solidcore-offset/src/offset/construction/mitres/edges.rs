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

use solidcore_kernel::sort::SliceSort as _;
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
use solidcore_kernel::geom::global_solver::{SolutionRequested, SolverOperation};
use solidcore_kernel::geom::tol::model_size_estimate;
use solidcore_kernel::geom::vector2d::Vec2;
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
use solidcore_kernel::query::api_queries::surface_closest_point;
use solidcore_kernel::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
use solidcore_kernel::surface::plane::Plane;
use solidcore_kernel::surface::surface::p2::{Surface, SurfaceKind};
use solidcore_kernel::surface::surface::p4::NoObject;
use solidcore_kernel::topology::brep::p3::with_nurb;
use solidcore_kernel::topology::edge;
use solidcore_kernel::topology::edgeuse::{p1 as eu1, p2 as eu2, p3 as eu3};
use solidcore_kernel::topology::{face, loopuse, vertexuse, Brep, EdgeuseId, VertexId};

use crate::offset::curve_on_surfaces::curve_on_surfaces;

use super::sheets::{offset_analytic_surface, sheet_plane, PreparedSheet};
use super::verify::surface_for_incidence_proof;
use super::{MitreKind, MitreOptions};

const OP: &str = "offset::construction::mitres::edges";

/// Maximum adaptive cubic-interpolation refinement passes before refusing an uncertifiable
/// general offset edge curve (spans double from 8 up to 256).
const MAX_OFFSET_CURVE_SPANS: u32 = 256;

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
fn eval_binormal_along_eu(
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
    if let Some((surf, _)) = offset_analytic_surface(
        k,
        sheet.source_face,
        &sheet.source_surface,
        signed_surf_d,
        displacement,
        tol,
    )? {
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
    //    pairs are proved analytically; general/B-spline pairs must prove via rounded
    //    interval arithmetic (`curve_on_surfaces`) that the displaced edge lies on BOTH exact
    //    offset surfaces at a common nonzero displacement across the whole edge interval,
    //    even when both sheets have zero displacement.
    if !has_analytically_constant_dihedral(
        &sheet_a.source_surface,
        &sheet_b.source_surface,
        &orig_curve,
    ) {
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
    } else {
        Ok(MitreKind::StepWall)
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
            try_exact_offset_circle(k, brep, eu, &ell, d_test, Some(proof_moved), tol, tol)?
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
    let sol = sols.get(0).ok_or_else(|| {
        failed(OffsetFailure::Defect {
            why: "Curve::global_point_solve returned no closest-point solution",
        })
    })?;
    let t = sol.start.param(0)?;
    let p = curve.evaluate_point(k, t)?;
    Ok((t, p, p.distance(target)))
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

    let dom_a = sheet_a.extended_surface.natural_uv_domain_with_nurb(k)?;
    let dom_b = sheet_b.extended_surface.natural_uv_domain_with_nurb(k)?;
    let ssi = sheet_a.extended_surface.global_surface_intersect(
        k,
        &dom_a,
        &sheet_b.extended_surface,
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
    for curve in ssi.curves_3d {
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
            if !curve_on_surfaces(k, &curve, ivl, [sa, sb], def_proof_tol)? {
                continue;
            }
        }
        let (_, _, d) = closest_param_on_curve(k, &curve, ivl, expected_mid, tol)?;
        scored.push((d, curve, ivl));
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
    scored.sort_by_erased(|a, b| a.0.total_cmp(&b.0));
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
        let (_, q0, d0) = closest_param_on_curve(k, &cand.0, cand.1, p_start, tol)?;
        let (_, q1, d1) = closest_param_on_curve(k, &cand.0, cand.1, p_end, tol)?;
        let end_err = d0.max(d1);
        let distinct_feet = q0.distance(q1) > tol || p_start.distance(p_end) <= end_tol;
        if end_err > end_tol || !distinct_feet {
            continue;
        }
        let (_, _, d_mid) = closest_param_on_curve(k, &cand.0, cand.1, expected_mid, tol)?;
        if best.is_none_or(|(b_mid, _)| d_mid < b_mid) {
            best = Some((d_mid, cand));
        }
    }
    Ok(best.map(|(_, cand)| cand))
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

    if matches!(orig_curve.kind(), CurveKind::Line(_))
        && n0.dot(nm) > 1.0 - EFF_ZERO_SQRT
        && n0.dot(n1) > 1.0 - EFF_ZERO_SQRT
    {
        let p_start = b0.point + n0 * d;
        let p_end = b1.point + n1 * d;
        let curve = Curve::from(Line::from_points(p_start, p_end, 3));
        let interval = curve.natural_interval();
        if let Some(ref ps) = proof_surf {
            if curve_on_surfaces(k, &curve, interval, [ps, ps], cert_tol)? {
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
        if let Some((curve, interval)) =
            try_exact_offset_circle(k, brep, eu, &ell, d, proof_surf.as_ref(), tol, cert_tol)?
        {
            return Ok(OffsetEdgeCurve {
                curve,
                interval,
                tolerance: sheet.tolerance,
            });
        }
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
        sheet,
        d,
        proof_surf.as_ref(),
        tol,
        cert_tol,
    )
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
    let check_m = curve.evaluate_point(k, ivl.evaluate(0.5))?;
    if check_m.distance(pm) > geom_tol {
        return Ok(None);
    }
    // Prove the exact circle lies on the offset sheet everywhere via `curve_on_surfaces`.
    if let Some(ps) = proof_surf {
        if !curve_on_surfaces(k, &curve, ivl, [ps, ps], cert_tol)? {
            return Ok(None);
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
    sheet: &PreparedSheet,
    d: f64,
    proof_surf: Option<&Surface>,
    tol: f64,
    cert_tol: f64,
) -> Result<OffsetEdgeCurve> {
    let Some(ps) = proof_surf else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    };
    let Some(edge_plane) = defining_edge_plane(k, brep, eu, orig_curve, orig_ivl, sheet, d, tol)?
    else {
        return Err(failed(OffsetFailure::NotCertified {
            face: sheet.source_face,
            distance: d,
        }));
    };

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

    Err(failed(OffsetFailure::NotCertified {
        face: sheet.source_face,
        distance: d,
    }))
}

/// Translates `orig_curve` over `orig_ivl` by `shift`, reversing when `reverse` is true.
fn translate_curve(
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
                Ok((analytic, None))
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
