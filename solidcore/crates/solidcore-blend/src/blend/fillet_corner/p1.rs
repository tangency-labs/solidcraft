//! Fillet corners, part 1: the file-static helpers of `SmFilletCorner.cpp` (edge
//! tangency at a vertex, the face shared by two edge uses, face tangency across an edge,
//! face-corner concavity, the planar and surface-of-revolution corner patches and the
//! variable-radius corner radius) and the `SmFilletCorner` methods this unit owns, as
//! methods of [`FilletCorner`] (the corner record of
//! [`crate::blend::fillet_corner::p3`]): data access, the predicates and setters, the
//! tangent-solver lookups, the extended-surface registry, the corner edge
//! re-initialisation and squeeze, the concave rail-rail test and the Nx1 degeneracy
//! check, the corner faces in the fillet B-rep, the constant-radius corner fillet and the
//! insertion of the corner edges into the target B-rep.
//!
//! Upstream: `source/SMLib/src/SmFilletCorner.cpp`, `source/SMLib/inc/SmFilletCorner.h`.
//!
//! | Rust                                         | Upstream                                    |
//! |----------------------------------------------|---------------------------------------------|
//! | [`test_g1_continuity`]                       | `sm_TestG1Continuity`                       |
//! | [`face_by_two_edgeuses`]                     | `sm_GetFaceByTwoEdgeuses`                   |
//! | [`check_tangential_edgeuse`]                 | `sm_CheckTangentialEdgeuse`                 |
//! | [`check_face_complimentary_corner_concavity`] | `sm_CheckFaceComplimentaryCornerConcavity` |
//! | [`create_srf_of_revolution`]                 | `sm_CreateSrfOfRevolution`                  |
//! | [`create_planar_surface`]                    | `sm_CreatePlanarSurface`                    |
//! | [`fillet_radius`]                            | `sm_GetFilletRadius`                        |
//! | [`check_seam_out`] (re-export)               | `sm_CheckSeamOut`                           |
//! | [`set_surface_closure`] (re-export)          | `sm_SetSurfaceClosure`                      |
//! | [`FilletCorner::this_approx_tol_3d`]         | `GetThisApproxTol3d` (and the `SmFilletCorner` branch of `SmTol::GetApproxTol3d(const SmObject*)`) |
//! | [`FilletCorner::fillet_edges`], [`FilletCorner::fillet_vertices`] | `GetFilletEdges`, `GetFilletVertices` |
//! | [`FilletCorner::filleted_vertex`], [`FilletCorner::set_back_dist`], [`FilletCorner::status`] | `GetFilletedVertex`, `GetSetBackDist`, `GetStatus` |
//! | [`FilletCorner::ease_dist`] | `GetEaseDist` (the fork's, tangency-labs/smlib `e74bbd3`) |
//! | `face_curve_half_along` (private) | the fork's `sm_FaceCurveHalfAlong` (tangency-labs/smlib `4702889`, WR-659) |
//! | [`FilletCorner::type_code`], [`FilletCorner::type_string`], [`FilletCorner::is_kind_of`] | `GetType`, `GetTypeString`, `IsKindOf` (`SM_COMMON`) |
//! | [`FilletCorner::add_fillet_vertex`]          | `AddFilletVertex`                           |
//! | [`FilletCorner::set_bevel`], [`FilletCorner::set_calc_as_const_rad`], [`FilletCorner::set_chamfer`] | `SetBevel`, `SetCalcAsConstRad`, `SmFilletConvexNxNCorner::SetChamfer` |
//! | [`FilletCorner::is_bevel_corner`], [`FilletCorner::is_blending_corner`], [`FilletCorner::is_degenerate_corner`], [`FilletCorner::is_extended_surface_patch`], [`FilletCorner::is_calc_as_const_rad`] | `IsBevelCorner`, `IsBlendingCorner`, `IsDegenerateCorner`, `IsExtendedSurfacePatch`, `IsCalcAsConstRad` |
//! | [`FilletCorner::is_tangent_corner`]          | `IsTangentCorner` (base, `SmFilletNx2Corner`) |
//! | [`FilletCorner::tangent_fillet_solver`]      | `GetTangentFilletSolver` (base)             |
//! | [`FilletCorner::fillet_solvers`]             | `GetFilletSolvers`                          |
//! | [`FilletCorner::extended_surface`], [`FilletCorner::add_extended_original_surface`] | `GetExtendedSurface`, `AddExtendedOriginalSurface` |
//! | [`FilletCorner::re_initialize_corner_edges`] | `ReInitializeCornerEdges`                   |
//! | [`FilletCorner::squeeze_edge`]               | `SqueezeEdge`                               |
//! | [`FilletCorner::test_rail_rail_interpolation_curve`] | `SmFilletConcaveNxNCorner::TestRailRailInterpolationCurve` |
//! | [`check_nx1_degeneracy`]                     | `SmFilletNx1Corner::CheckNx1Degeneracy` (static) |
//! | [`FilletCorner::calc_corner_vert_geom`]      | `CalcCornerVertGeom`                        |
//! | [`FilletCorner::calc_corner_edge_geom`]      | `CalcCornerEdgeGeom`                        |
//! | [`FilletCorner::check_and_fix_degeneracy`]   | `CheckAndFixDegeneracy`                     |
//! | [`FilletCorner::create_end_patch`]           | `CreateEndPatch`                            |
//! | [`FilletCorner::make_face_brep`], [`FilletCorner::make_face_brep_with`] | `MakeFaceBrep` (the new faces recorded in [`FilletCorner::surface_faces`]) |
//! | [`FilletCorner::make_constant_radius_fillet`], [`FilletCorner::make_constant_radius_fillet_with`] | `MakeConstantRadiusFillet` |
//! | [`FilletCorner::adjust_vertex_law_intervals`], [`LawIntervalSolvers`] | the law-interval half of `SmFilletCorner::CalcCornerVertGeom` |
//! | [`FilletCorner::insert_intersection_topology_with_context`] | `InsertIntersectionTopology` |
//! | `PlainConstantRadiusFs` (private)            | the `SmConstantRadiusFS` virtuals (not the assisted solver's) |
//! | `p3::FilletCorner::adjust_topology` (`_` arm), the executive's tangent step | `SmFilletCorner::AdjustTopology`, `SmFillet4x3Corner::AdjustTopology`, `SmFilletNxNCorner::AdjustTopology`, `SmFilletCorner::AdjustTangentCorner` (all `return SM_SUCCESS`) |
//!
//! Deviations:
//! - **Exact arcs.** `MakeConstantRadiusFillet`'s circular generator takes the exact
//!   circle (`bApproximateArcs` FALSE), as the fork's tangency-labs/smlib@523bc25 does;
//!   upstream takes approximated arcs (WR-708).
//! - **Shared helpers.** `sm_CheckSeamOut` and `sm_SetSurfaceClosure` are textually the
//!   same in `SmFilletCorner.cpp` and `SmFilletGeom.cpp` (each file has its own static
//!   copy): both are the ports in [`crate::blend::fillet_geom::p1`], re-exported here.
//! - **Out-params.** Results are return values: [`test_g1_continuity`] returns the
//!   flag and the optional angle (`pdAngDeg`, only set for non-degenerate tangents);
//!   [`fillet_radius`] returns `(radius, angle span)`. The `iDebugLevel` arguments
//!   (graphics only) are dropped.
//! - **Ignored statuses.** Where upstream ignores a callee's status (`SE`, or no check:
//!   `SmCurve::Evaluate`, `SmEdgeuse::EvaluateBinormal`, `SmVector3d::AngleBetween`,
//!   `Unitize`, `AdjustSTEPUVDomain`), the port continues with the values upstream's
//!   outputs keep: `SmVector3d` members start as `SM_UNDEF_DOUBLE`, `AngleBetween`
//!   reports `0`, `Unitize` stores `(0, 0, 1)`. Only [`SolidError::Unported`] propagates.
//!   `SmVector3d::CCWAngleBetween` (ignored in `sm_GetFilletRadius`) cannot fail there:
//!   its projected vectors pass a `100 * SM_EFF_ZERO_SQ` length test before
//!   `AngleBetween`, whose zero test is the smaller `SM_EFF_ZERO_SQ`.
//! - **Status audit (#483, the fork's choice since #2009).** As the fork does
//!   (tangency-labs/smlib 66b02de), `sm_TestG1Continuity` finds no tangency when an end
//!   tangent cannot be evaluated, and `CheckAndFixDegeneracy` refines a vertex's UV
//!   point only with a computed one. The binormal evaluations and the G1 angle keep
//!   upstream's ignored status (the fork keeps their `SE`).
//! - **Undefined inputs.** Where upstream dereferences null (an edge without a curve or
//!   edge uses, an edge use without a radial, vertex use or edge) or indexes past the
//!   curve array of `sm_CreateSrfOfRevolution`, the port returns
//!   [`SolidError::InvalidInput`]. A curve of `sm_CreateSrfOfRevolution` that is not an
//!   `SmBSplineCurve` (the array's element type) is [`SolidError::InvalidInput`].
//! - **Surfaces.** `SM_FILLETSURF_TYPE` is `SmSurface` (`SM_FILLET_SURFS` is defined):
//!   the new surfaces are [`Surface`] values (an `SmPlane` stays a plane).
//! - **Methods.** `GetContext` and `GetFilletExecutive` have no port: the [`Kernel`] and
//!   the executive's [`FilletExecutiveData`] are passed to the methods that need them
//!   (`m_pExecutive`'s `m_vExtendedSurfacesMap` is
//!   [`FilletExecutiveData::extended_surfaces_map`]). The virtual methods dispatch on
//!   [`FilletCorner::kind`]; the `SmFilletNx2Corner`
//!   overrides of `GetTangentFilletSolver` belong to unit `blend.fillet_corner_p2` and
//!   are [`SolidError::Unported`] there. `SqueezeEdge` removes the deleted edge and
//!   vertex from the corner's lists at once instead of leaving the `NULL` slots that
//!   `CalcCornerEdgeGeom` compresses. `ReInitializeCornerEdges` applies
//!   `SmEdge::SetCurve(NULL, TRUE)`'s notification effects to the pseudo B-rep's
//!   records directly (no spatial cache: the pseudo B-rep has none).
//! - **Corner geometry steps.** `CalcCornerVertGeom` / `CalcCornerEdgeGeom` call
//!   `SmFilletVertex::CalcCornerVertGeom` / `SmFilletEdge::CalcCornerEdgeGeom`
//!   ([`FilletBrep::calc_corner_vert_geom`] /
//!   [`FilletBrep::calc_corner_edge_geom`]) per vertex / edge, with the
//!   [`CornerEnv`]'s kernel, target B-rep and solvers. The vertex and edge calculators
//!   that read the vertex's or edge's corner get this corner and the executive data
//!   ([`CornerLookup::of_corner`]: upstream's corners only reach their own vertices and
//!   edges). The variable-radius law-interval adjustment of `CalcCornerVertGeom` is
//!   ported; resolving a fillet geometry's solver to its variable-radius type
//!   (`OffsetRadiiCanChange`, the `SmVariableRadiusFS` cast) needs the executive's
//!   solver store and is `Unported`
//!   (`blend.fillet_executive_p1`, #260). `CalcCornerEdgeGeom` iterates over a snapshot
//!   of `m_vEdges` so a squeeze in the loop sees the same slots as upstream's `NULL`
//!   entries, compressed at the end. `m_pExecutive->m_bDoGlobalMerge` and
//!   `m_vTopoEdges` (`RemoveFromTopoEdges`, CO-PORTED from `blend.fillet_executive_p1`)
//!   and `m_sErrorInfo` ([`FilletExecutiveData::error`]) are fields of
//!   [`FilletExecutiveData`]. `m_pBrep->DeleteEdge` of a failed corner edge is the
//!   pseudo-B-rep's wire-edge deletion ([`FilletBrep::delete_wire_fillet_edge`]),
//!   handed in by the caller of [`FilletCorner::calc_corner_edge_geom_with`].
//! - **`MakeFaceBrep`** builds into [`CornerEnv::fillet`] (`m_pExecutive->m_pFilletBrep`;
//!   `None` is the `NULL` upstream dereferences) through `SmBrep::MakeFaceWithCurves`
//!   with that B-rep's notification environment; the face gets a clone of the corner
//!   surface (upstream hands it the pointer `m_vSurfaces` keeps). Fewer than three corner
//!   edges with one surface (`m_vEdges[2]`) and an edge without curve or vertex are
//!   [`SolidError::InvalidInput`].
//! - **`MakeConstantRadiusFillet`** builds its temporary `SmConstantRadiusFS` from the two
//!   fillet surfaces ([`ConstantRadiusFs::from_surfaces`], identities
//!   [`SurfaceId::Free`] of their fillet geometries) with the identity one past
//!   [`CornerEnv::solvers`], and recalculates its geometry through
//!   `blend.fillet_geom_p3`'s `ReCalcFilletGeom` with the solver's own virtuals
//!   (`PlainConstantRadiusFs`: [`ConstantRadiusFs`] stands for the assisted solver).
//!   Upstream deletes the solver on return (not the fillet surface it returns); here
//!   the solver is dropped and its geometry stays unreferenced in the pseudo B-rep's
//!   table, as do the two rails whose curves were moved. An unknown surface generator
//!   type (no solver is made, `pNewFS->SetFilletExecutive` on `NULL`) and the
//!   `m_vEdges[9999]` read of a corner without a measurable edge are
//!   [`SolidError::InvalidInput`]; the `FIX_LINEAR_CASE` block is not compiled upstream.
//! - **`InsertIntersectionTopology`** runs on the fillet executive, which the caller
//!   supplies as a [`CornerInsertionContext`] (the live session's insertion context:
//!   its topology intersector, edge attribute, marker attributes and topology-change
//!   bookkeeping). There is no executive-free form: the indexed entry over
//!   [`CornerEnv`] (which carries no topology intersector) is retired, as in
//!   `blend.fillet_geom_p4`.
//!
//! No loops depend on input size beyond the given arrays; there is no recursion.

use crate::math::det;
use std::collections::BTreeMap;

use crate::blend::blend_corner::proved_trim::proved_trim_gap;
use crate::blend::fillet_corner::p2::{
    is_b_spline_kind, no_cross_section_geom, no_curve, no_fillet_geom, no_fillet_surface,
    no_rail_curve, no_surface, patch_miss,
};
use crate::blend::fillet_corner::p3::{
    CornerEnv, CornerFilletBrep, CornerPatchEnv, ExecutiveErrorObject, FilletCorner,
    FilletCornerKind, FilletExecutiveData,
};
use crate::blend::fillet_corner::topology::{
    corner_input, no_original_face, set_up, shape_not_built,
};
use crate::blend::fillet_custom_solver::{InitialValues, JacobianLoad, OffsetSurface, SurfaceId};
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilStatus, FilletBrep, FilletEdgeType, FilletErrorType, FilletGeomId,
    FilletGeomType, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_section::section::{GnSectionFsg, GN_DEFAULT_THUMBWEIGHT};
use crate::blend::fillet_solver::p1::{
    FilletExecutiveRef, FilletSolver, FilletSolverOps, FilletSolverType, FilletSurfaceGenerator,
    FilletSurfaceGeneratorType,
};
use crate::blend::fillet_standard_solver::p1::{
    constant_radius_is_kind_of, ConstantRadiusFs, VariableRadiusFs, CONSTANT_RADIUS_FS_TYPE,
};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{p2 as curve2, Curve, CurveKind};
use crate::curve::line::Line;
use crate::error::blend::{
    BlendFailure, CornerInput, CornerPatchMiss, CornerShape, FilletSetUp, SolverFailure,
};
use crate::error::EntityRef;
use crate::error::{Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::matrix::Matrix;
use crate::geom::object::ObjectRef;
use crate::geom::vector2d::Point2;
use crate::intersect::point_class::PointClassType;
use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::brep::{BrepFaceServices, FaceCaches};
use crate::query::curve_surface_gap::curve_surface_gap_bound_within;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::corner::CornerDefinition;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
use crate::topology::brep_cache::CacheObject;
use crate::topology::edgeuse::{p1 as eu1, p3 as eu3};
use crate::topology::{
    edge, vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, ObjectHandle, VertexId, VertexuseId,
};

use crate::blend::fillet_corner::g1::ignored;
pub use crate::blend::fillet_corner::g1::test_g1_continuity;
pub(crate) use crate::blend::fillet_corner::g1::NULL_DEREF;
pub use crate::blend::fillet_geom::p1::{check_seam_out, set_surface_closure};

const OP_FACE: &str = "blend::fillet_corner::p1::face_by_two_edgeuses";
const OP_TANGENTIAL: &str = "blend::fillet_corner::p1::check_tangential_edgeuse";
const OP_CONCAVITY: &str = "blend::fillet_corner::p1::check_face_complimentary_corner_concavity";
const OP_REVOLUTION: &str = "blend::fillet_corner::p1::create_srf_of_revolution";
const OP_PLANAR: &str = "blend::fillet_corner::p1::create_planar_surface";
const OP_CONE_OVER_CURVE: &str = "blend::fillet_corner::p1::create_cone_over_curve";

/// The angle limit of `sm_CheckFaceComplimentaryCornerConcavity` ("Here we test against
/// 2 degrees").
const CONCAVITY_ANGLE_LIMIT_DEG: f64 = 2.0;

/// `pEU->EvaluateBinormal(t, FALSE, pnt, bin, pOptTangent, pOptNormal)` with the
/// status ignored (`SE`): binormal, tangent and face use normal, `SM_UNDEF_DOUBLE`
/// vectors when it fails.
fn evaluate_binormal(k: &Kernel, b: &mut Brep, eu: EdgeuseId, t: f64) -> Result<[Vec3; 3]> {
    let r = eu3::evaluate_binormal(k, b, eu, t, false, &eu3::BinormalOptions::default());
    let r = ignored(r.map(Some), None)?;
    Ok(match r {
        Some(e) => [e.binormal, e.tangent, e.face_normal],
        None => [Vec3::UNDEF, Vec3::UNDEF, Vec3::UNDEF],
    })
}

/// `pEU->GetRadial()`, dereferenced by every caller.
fn radial(b: &Brep, eu: EdgeuseId, op: &'static str) -> Result<EdgeuseId> {
    eu1::radial(b, eu)?.ok_or_else(|| SolidError::invalid_input(op, NULL_DEREF))
}

/// `pEU->GetEdge()`, dereferenced by every caller.
fn edge_of(b: &Brep, eu: EdgeuseId, op: &'static str) -> Result<EdgeId> {
    eu1::edge(b, eu)?.ok_or_else(|| SolidError::invalid_input(op, NULL_DEREF))
}

/// `sm_GetFaceByTwoEdgeuses`: the first face shared by the sectors of `eu1` and `eu2`
/// (each edge use's face and its radial's face, in that order), skipping the face of
/// `eu3` when given. `None` when either edge use is missing or no face is shared.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without a radial (upstream
/// dereferences null).
pub fn face_by_two_edgeuses(
    b: &Brep,
    eu1: Option<EdgeuseId>,
    eu2: Option<EdgeuseId>,
    eu3: Option<EdgeuseId>,
) -> Result<Option<FaceId>> {
    let (Some(eu1), Some(eu2)) = (eu1, eu2) else {
        return Ok(None);
    };

    // let sFaces1 = two faces attached to pEU1->Sector
    let faces1 = [eu1::face(b, eu1)?, eu1::face(b, radial(b, eu1, OP_FACE)?)?];
    // let sFaces2 = two faces attached to pEU2->Sector
    let faces2 = [eu1::face(b, eu2)?, eu1::face(b, radial(b, eu2, OP_FACE)?)?];
    let skip = match eu3 {
        Some(eu3) => Some(eu1::face(b, eu3)?),
        None => None,
    };

    for face1 in faces1 {
        // when asked skip pEU3->Face
        if skip == Some(face1) {
            continue;
        }
        for face2 in faces2 {
            // return 1st found common face
            if face1 == face2 {
                return Ok(face2);
            }
        }
    }
    Ok(None)
}

/// `sm_CheckTangentialEdgeuse`: whether the face use normals of `eu` and its radial
/// at the middle of the edge's interval are parallel within `ang_tol_deg` degrees
/// (the edge separates two tangential faces).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without an edge or radial (upstream
/// dereferences null); [`SolidError::Unported`] from `EvaluateBinormal`.
pub fn check_tangential_edgeuse(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    ang_tol_deg: f64,
) -> Result<bool> {
    let e = edge_of(b, eu, OP_TANGENTIAL)?;
    let t = edge::interval(b, e)?.evaluate(0.5);

    let [_, _, norm1] = evaluate_binormal(k, b, eu, t)?;
    let rad = radial(b, eu, OP_TANGENTIAL)?;
    let [_, _, norm2] = evaluate_binormal(k, b, rad, t)?;

    // Edge is adjacent to two tangential faces when the normals are parallel
    Ok(norm1.is_parallel_to(norm2, ang_tol_deg))
}

/// The binormal and the corner-outward tangent of `eu` at `corner` (the shared steps
/// of `sm_CheckFaceComplimentaryCornerConcavity` for each edge use).
fn corner_binormal(
    k: &Kernel,
    b: &mut Brep,
    corner: VertexId,
    eu: EdgeuseId,
) -> Result<(Vec3, Vec3)> {
    let vu = eu1::vertexuse(b, eu)?
        .ok_or_else(|| SolidError::invalid_input(OP_CONCAVITY, NULL_DEREF))?;
    let vert = vertexuse::vertex(b, vu)?;
    let orient = eu1::orientation(b, eu)?;

    // get parameter on pEU corresponding to CornerVert
    let at_corner = vert == Some(corner);
    let t = if (at_corner && orient == OrientType::Opposite)
        || (!at_corner && orient == OrientType::Same)
    {
        1.0
    } else {
        0.0
    };

    // get pEU tangent (pointing from corner into edge) and binormal at cornerVertex
    let e = edge_of(b, eu, OP_CONCAVITY)?;
    let ivl = edge::interval(b, e)?;
    let [bin, mut tangent, _] = evaluate_binormal(k, b, eu, ivl.evaluate(t))?;
    if !at_corner {
        // our corner vertex is the end of the edge, so flip the tangent to point away
        tangent = -tangent;
    }
    Ok((bin, tangent))
}

/// `sm_CheckFaceComplimentaryCornerConcavity`: whether the face corner at `corner`
/// bounded by `test_eu1` and `test_eu2` (both pointing out of the corner) is concave
/// (its inside angle runs from 180 degrees plus tolerance to 360). With `ref_eu` (an
/// edge use lying between them, which must separate tangential faces within 2 degrees,
/// else `false`) the face is `ref_eu`'s; without it the face the two edge uses share.
/// Each test edge use is replaced by its radial when the radial lies on that face; the
/// corner is concave when the dot product of each unit binormal with the other edge
/// use's unit tangent is below `-2 * PI / 180` (upstream compares it to the angle limit
/// in radians).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without a radial, vertex use or edge
/// (upstream dereferences null); [`SolidError::Unported`] from `EvaluateBinormal`.
pub fn check_face_complimentary_corner_concavity(
    k: &Kernel,
    b: &mut Brep,
    corner: VertexId,
    test_eu1: EdgeuseId,
    test_eu2: EdgeuseId,
    ref_eu: Option<EdgeuseId>,
) -> Result<bool> {
    // If pOptRefEU is given, it needs to be a tangential edge
    if let Some(ref_eu) = ref_eu {
        if !check_tangential_edgeuse(k, b, ref_eu, CONCAVITY_ANGLE_LIMIT_DEG)? {
            return Ok(false);
        }
    }

    // get face spanning the edgeuse->Edges or any old face connected to the pOptRefEU->edge
    let common_face = match ref_eu {
        Some(ref_eu) => eu1::face(b, ref_eu)?,
        None => face_by_two_edgeuses(b, Some(test_eu1), Some(test_eu2), None)?,
    };

    // let pEU2 and pEU1 be Edgeuses to common face from their respective edges
    let mut eu_a = test_eu1;
    let mut eu_b = test_eu2;
    let radial2 = radial(b, test_eu2, OP_CONCAVITY)?;
    if common_face == eu1::face(b, radial2)? {
        eu_b = radial2;
    }
    let radial1 = radial(b, test_eu1, OP_CONCAVITY)?;
    if common_face == eu1::face(b, radial1)? {
        eu_a = radial1;
    }

    let (bin1, tangent1) = corner_binormal(k, b, corner, eu_a)?;
    let (bin2, tangent2) = corner_binormal(k, b, corner, eu_b)?;

    // Check if binormal of each edgeuse is pointing opposite way of the tangent of the
    // other edgeuse (Unitize statuses ignored)
    let bin1 = bin1.unitize_or_z();
    let bin2 = bin2.unitize_or_z();
    let tangent1 = tangent1.unitize_or_z();
    let tangent2 = tangent2.unitize_or_z();

    let val1 = bin1.dot(tangent2);
    let val2 = bin2.dot(tangent1);

    // SM_DEG2RAD(-dAngleLimitDegrees)
    let limit_rad = (-CONCAVITY_ANGLE_LIMIT_DEG) * (PI / 180.0);
    Ok(val1 < limit_rad && val2 < limit_rad)
}

/// The `SmBSplineCurve` part of `curve` (`SmTArray<SmBSplineCurve*>` elements: the
/// analytic curves derive from it upstream). Upstream hands the curve object itself to
/// `CreateSurfOfRevolution`, whose `GetOrCreateGwNurbPointer` runs a line's own
/// `MakeNurb`: a line's part comes with its NURB ([`Line::base_with_nurb`]), where a
/// two-point line has none yet.
fn bspline_part(curve: &Curve) -> Result<std::borrow::Cow<'_, BSplineCurve>> {
    match curve.kind() {
        CurveKind::BSpline(c) => Ok(std::borrow::Cow::Borrowed(c)),
        CurveKind::Line(c) => c.base_with_nurb(),
        CurveKind::Ellipse(c) => Ok(std::borrow::Cow::Borrowed(c.base())),
        CurveKind::Hyperbola(c) => Ok(std::borrow::Cow::Borrowed(c.base())),
        CurveKind::Parabola(c) => Ok(std::borrow::Cow::Borrowed(c.base())),
        _ => Err(SolidError::invalid_input(
            OP_REVOLUTION,
            "boundary curve is not an SmBSplineCurve",
        )),
    }
}

/// `sm_CreateSrfOfRevolution`: the surface of revolution filling the counter-clockwise
/// loop `curves` (end to end), when `curves[major]` is an arc (`IsArc` with 5 samples
/// and tolerance `tol_3d`) whose axis and angle span define the revolution. With four
/// curves the opposite curve must also be an arc on a colinear axis with an angle span
/// within 2 degrees. The curve before the major arc is revolved by 1.1 times the arc's
/// span; the curve after it must lie on the result (`SimpleCoincidenceChecker` within
/// `tol_3d`).
///
/// # Errors
///
/// [`BlendFailure::CornerPatchNotMade`] (`SM_ERR`) when the major or opposite curve is
/// not an arc ([`CornerPatchMiss::RevolutionMajorNotArc`],
/// [`CornerPatchMiss::RevolutionOppositeNotArc`]), the axes or spans differ
/// ([`CornerPatchMiss::RevolutionArcsDiffer`]), or the next curve does not lie on the
/// surface ([`CornerPatchMiss::RevolutionMissesOtherCurve`]);
/// [`SolidError::InvalidInput`] for an empty array, an index outside it (upstream reads
/// past the array) or a curve that is not an `SmBSplineCurve`; those of
/// `CreateSurfOfRevolution` and the coincidence check.
pub fn create_srf_of_revolution(
    k: &Kernel,
    curves: &[Curve],
    major: usize,
    tol_3d: f64,
) -> Result<Surface> {
    let total = curves.len();
    let out_of_range = || SolidError::invalid_input(OP_REVOLUTION, "curve index outside the array");
    let major_arc = curves.get(major).ok_or_else(out_of_range)?;

    // no work - can't make SurfOfRevolution when MajorArc is not an Arc
    let Some((frame, _rad, start_ang, end_ang)) = major_arc.is_arc(k, 5, tol_3d)? else {
        return Err(patch_miss(
            OP_REVOLUTION,
            CornerPatchMiss::RevolutionMajorNotArc,
        ));
    };
    let origin = frame.origin();
    let ref_z_axis = frame.z_axis();
    let mut angle_span = end_ang - start_ang;

    // when given exactly 4 curves - make sure OppositeCurve->AxisOfRevolution ==
    // MajorCurve->AxisOfRevolution and have similar ArcAngle lengths
    if total == 4 {
        let other_arc = curves.get((major + 2) % 4).ok_or_else(out_of_range)?;
        let Some((frame1, _rad1, start_ang1, end_ang1)) = other_arc.is_arc(k, 5, tol_3d)? else {
            return Err(patch_miss(
                OP_REVOLUTION,
                CornerPatchMiss::RevolutionOppositeNotArc,
            ));
        };
        let origin1 = frame1.origin();
        let ref_z_axis1 = frame1.z_axis();
        let angle_span1 = end_ang1 - start_ang1;

        // Quit: if two Arcs don't share Colinear AxesOfRotation and similar ArcAngle lengths
        if !ref_z_axis.is_colinear_with(ref_z_axis1, origin, origin1)
            || (angle_span - angle_span1).abs() > 2.0
        {
            return Err(patch_miss(
                OP_REVOLUTION,
                CornerPatchMiss::RevolutionArcsDiffer,
            ));
        }
    }

    // Increase angle span by 10% to make sure it's big enough
    angle_span *= 1.1;

    // Let SurfOfRevolution GenCurve = Curve CW from MajorArcCurve
    let gen_index = (major + total - 1)
        .checked_rem(total)
        .ok_or_else(out_of_range)?;
    let gen = curves.get(gen_index).ok_or_else(out_of_range)?;
    let gen_curve = bspline_part(gen)?;
    // (an SmLine generator: CreateSurfOfRevolution reads its line vector, and gives a
    // generator parallel to the axis an arc length sweep parameterisation)
    let gen_line_vector = match gen.kind() {
        CurveKind::Line(l) => Some(l.line_vector()),
        _ => None,
    };

    // Sweep GenCurve about MajorArcCurve AxisOfRevolution to make the fillet surface
    let surface = Surface::from(BSplineSurface::create_surf_of_revolution_with_line_vector(
        k,
        &gen_curve,
        gen_line_vector,
        origin,
        ref_z_axis,
        angle_span,
        false,
        None,
    )?);

    // let OtherCurve = Curve opposite to GenCurve
    let other_curve = curves.get((major + 1) % total).ok_or_else(out_of_range)?;

    // Check for OtherCurve/SurfOfRevolution coincidence
    let ivl = other_curve.natural_interval();
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let found = surface.simple_coincidence_checker::<ObjectHandle>(
        k,
        &uv_domain,
        other_curve,
        &ivl,
        tol_3d,
        false,
        [None, None],
    )?;

    // when SurfOfRevolution is not coincident with OtherCurve - don't use it
    if found.is_none() {
        return Err(patch_miss(
            OP_REVOLUTION,
            CornerPatchMiss::RevolutionMissesOtherCurve,
        ));
    }
    Ok(surface)
}

/// `sm_CreatePlanarSurface`: the planar corner patch through `plane_pnts`. Three points
/// give an `SmPlane` through their centroid with normal `(p1 - p0) x (p2 - p0)` and the
/// STEP domain `[-d, d]^2`, `d = |p1 - p0| + |p2 - p0|` (status ignored); four give the
/// bilinear B-spline surface with corners `p0, p1, p2, p3` in order around it.
/// `tol_3d` is unused upstream.
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` (`Unitize`) for three collinear points;
/// [`CornerPatchMiss::PlanarPatchPointCount`] (`SM_ERR`) for any other point count ("Not
/// yet implemented"); those of `CreateBilinearSurface`.
pub fn create_planar_surface(k: &Kernel, plane_pnts: &[Point3], tol_3d: f64) -> Result<Surface> {
    let _ = tol_3d; // SM_REF1

    match plane_pnts {
        // when 3 points are given - we can always build an exactly interpolating plane
        [p0, p1, p2] => {
            // Make regular plane - centered on Point Centroid and oriented by given points
            let origin = (*p0 + *p1 + *p2) / 3.0;
            let x_axis = *p1 - *p0;
            let y_axis = *p2 - *p0;
            let z_axis = x_axis.cross(y_axis);

            // signal error for degenerate point set
            let z_axis = z_axis.unitize()?;

            // create infinite plane
            let mut plane = Surface::from(Plane::from_normal(origin, z_axis));

            // Adjust the newPlane->UVDomain to fit the given points (status ignored)
            let size = x_axis.length() + y_axis.length();
            let ext = Extent2d::from_points(Point2::new(-size, -size), Point2::new(size, size));
            // fork 66b02de passes this on (SER)
            plane.adjust_step_uv_domain(k, &ext)?;
            Ok(plane)
        }
        // Make NonRational Bilinear BSplineSurface interpolating given corners
        [p0, p1, p2, p3] => Ok(Surface::from(BSplineSurface::create_bilinear_surface(
            *p0, *p1, *p3, *p2,
        )?)),
        // other cases not yet implemented
        _ => Err(patch_miss(
            OP_PLANAR,
            CornerPatchMiss::PlanarPatchPointCount {
                points: plane_pnts.len(),
            },
        )),
    }
}

/// Not upstream (SolidCraft #42911): the cone with its apex at `apex` over `directrix`, the
/// surface swept by the lines from `apex` to the points of `directrix`, for the corner of two
/// chamfers of opposite convexity whose edge left sharp is no line. That edge's curve,
/// continued past the corner's vertex to the convex chamfer's rail, is the directrix, and the
/// rails' crossing is the apex: each line from it to the curve's end runs along the chamfer
/// there, and the curve itself stays on the face beside it. Over a line it is the plane through
/// the line and the apex, the face [`create_planar_surface`] makes there.
///
/// The surface is the rational B-spline linear from the apex row to the curve's control points.
/// It faces as the plane through `plane_pnts` does (three points, the corner's in the order
/// that sets its normal, `(p1 - p0) x (p2 - p0)`), compared at the middle of the directrix.
///
/// # Errors
///
/// [`CornerPatchMiss::CurveNotBSpline`] for a directrix that is not a B-spline, a line or a
/// conic; `InvalidInput` for other than three points; those of the ruled surface.
pub fn create_cone_over_curve(
    k: &Kernel,
    apex: Point3,
    directrix: &Curve,
    plane_pnts: &[Point3],
) -> Result<Surface> {
    use crate::nurbs::srf_basic::Direction as NurbDirection;
    use crate::nurbs::srf_common::ruled_srf;

    let [p0, p1, p2] = plane_pnts else {
        return Err(SolidError::invalid_input(
            OP_CONE_OVER_CURVE,
            "a cone corner takes three points",
        ));
    };
    let mut base = match directrix.kind() {
        CurveKind::BSpline(c) => c.copy(),
        CurveKind::Ellipse(c) => c.base().copy(),
        CurveKind::Hyperbola(c) => c.base().copy(),
        CurveKind::Parabola(c) => c.base().copy(),
        CurveKind::Line(c) => c.base_with_nurb()?.into_owned(),
        _ => {
            return Err(patch_miss(
                OP_CONE_OVER_CURVE,
                CornerPatchMiss::CurveNotBSpline {
                    kind: directrix.kind().name(),
                },
            ))
        }
    };
    // (a conic's B-spline may not have built its NURB yet)
    base.make_nurb()?;
    let mut curve = base.nurb_ref()?.clone();
    let mut point = BSplineCurve::create_degenerate_curve(3, apex)?
        .nurb_ref()?
        .clone();

    // S(u, v) = (1 - v) apex + v C(u) faces S_u x S_v = v C'(u) x (C(u) - apex); built linear
    // in u instead, it faces the other way
    let interval = directrix.natural_interval();
    let mid = interval.mid();
    let at = directrix.evaluate(k, mid, 1, false, false)?;
    let (Some(&c), Some(&d)) = (at.first(), at.get(1)) else {
        return Err(SolidError::invalid_input(
            OP_CONE_OVER_CURVE,
            "the directrix gave no tangent",
        ));
    };
    let facing = d.cross(c - apex);
    let wanted = (*p1 - *p0).cross(*p2 - *p0);
    let direction = if facing.dot(wanted) >= 0.0 {
        NurbDirection::V
    } else {
        NurbDirection::U
    };
    let surface = ruled_srf(&mut point, &mut curve, direction)?;
    Ok(Surface::from(BSplineSurface::from_nurb(surface, false)))
}

/// `sm_GetFilletRadius`: the radius and angle span (radians) of the circular arc
/// tangent to the two surfaces at `surf_pnt` / `surf_pnt2` with normals `surf_normal` /
/// `surf_normal2` (flipped when `offset_orientation > 0`): the counter-clockwise angle
/// between the normals about their cross product (folded to `PI - angle` above `PI`)
/// and `radius = |p2 - p1| / 2 / sin(angle / 2)`.
///
/// # Errors
///
/// None in practice (see the module docs on `CCWAngleBetween`).
pub fn fillet_radius(
    surf_pnt: Point3,
    surf_normal: Vec3,
    surf_pnt2: Point3,
    surf_normal2: Vec3,
    offset_orientation: f64,
) -> Result<(f64, f64)> {
    let (mut normal1, mut normal2) = (surf_normal, surf_normal2);
    if offset_orientation > 0.0 {
        normal1 = -normal1;
        normal2 = -normal2;
    }
    // Unitize status ignored
    let axis = normal1.cross(normal2).unitize_or_z();
    let mut ang_rad = axis.ccw_angle_between(normal1, normal2)?;
    if ang_rad > PI {
        ang_rad = PI - ang_rad;
    }
    let leng = surf_pnt.distance(surf_pnt2);
    let radius = leng / 2.0 / det::sin(ang_rad / 2.0);
    Ok((radius, ang_rad))
}

// ---- SmFilletCorner methods: data access, predicates and the small helpers ---------------

const OP_SOLVERS: &str = "blend::fillet_corner::p1::fillet_solvers";
const OP_REINIT: &str = "blend::fillet_corner::p1::re_initialize_corner_edges";
const OP_SQUEEZE: &str = "blend::fillet_corner::p1::squeeze_edge";
const OP_RAIL_RAIL: &str = "blend::fillet_corner::p1::test_rail_rail_interpolation_curve";
const OP_NX1: &str = "blend::fillet_corner::p1::check_nx1_degeneracy";

/// `SmFilletCorner_TYPE` (`TOPO_BASE_TYPE + 36`).
pub const FILLET_CORNER_TYPE: i64 = 16036;
/// `SmFilletCorner::GetTypeString` (`SM_COMMON`).
pub const FILLET_CORNER_TYPE_STRING: &str = "SmFilletCorner_TYPE";

impl FilletCorner {
    /// `GetThisApproxTol3d` (its `SM_ASSERT_TOL` is debug-only). Also the
    /// `SmFilletCorner` branch of `SmTol::GetApproxTol3d(const SmObject*)`.
    #[must_use]
    pub const fn this_approx_tol_3d(&self) -> f64 {
        self.approx_tol_3d
    }

    /// `GetFilletEdges`: appends `m_vEdges` to `edges`.
    pub fn fillet_edges(&self, edges: &mut Vec<EdgeId>) {
        edges.extend_from_slice(&self.edges);
    }

    /// `GetFilletVertices`: appends `m_vVertices` to `verts`.
    pub fn fillet_vertices(&self, verts: &mut Vec<VertexId>) {
        verts.extend_from_slice(&self.vertices);
    }

    /// `GetFilletedVertex` (`m_cpVertex`).
    #[must_use]
    pub const fn filleted_vertex(&self) -> Option<VertexId> {
        self.vertex
    }

    /// Whether one blend ends here, and no other goes on or meets it (one filleted edge use).
    #[must_use]
    pub(crate) fn ends_one_blend(&self) -> bool {
        matches!(self.solver_eus.as_deref(), Some([_]))
    }

    /// `GetSetBackDist`.
    #[must_use]
    pub const fn set_back_dist(&self) -> f64 {
        self.set_back_dist
    }

    /// `GetSetBackDistAlong` (the fork's, 61547af; smlib#104): the setback along `edge`, one
    /// of the corner's filleted edges. A Setback of the blend corner sets each edge back by
    /// its own (`m_vSetBacks`, in `m_pAllEUs`'s order); elsewhere one setback
    /// ([`FilletCorner::set_back_dist`]) holds for all.
    ///
    /// # Errors
    ///
    /// A ring edge use that is not live in `target`.
    pub fn set_back_dist_along(&self, target: &Brep, edge: EdgeId) -> Result<f64> {
        if let (Some(setback), Some(all)) = (
            self.setback.as_ref().filter(|_| {
                self.blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_setback)
            }),
            self.all_eus.as_ref(),
        ) {
            if setback.setbacks.len() == all.len() {
                for (eu, along) in all.iter().zip(&setback.setbacks) {
                    if crate::topology::edgeuse::p1::edge(target, *eu)? == Some(edge) {
                        return Ok(*along);
                    }
                }
            }
        }
        Ok(self.set_back_dist)
    }

    /// `GetEaseDist` (the fork's, tangency-labs/smlib `e74bbd3`, #1376): see
    /// [`FilletCorner::ease_dist`].
    #[must_use]
    pub const fn ease_dist(&self) -> f64 {
        self.ease_dist
    }

    /// `GetStatus`.
    #[must_use]
    pub const fn status(&self) -> FilStatus {
        self.status
    }

    /// `GetType` (`SM_COMMON`): [`FILLET_CORNER_TYPE`] for every derived class.
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        FILLET_CORNER_TYPE
    }

    /// `GetTypeString` (`SM_COMMON`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        FILLET_CORNER_TYPE_STRING
    }

    /// `IsKindOf`: an `SmFilletCorner` or what `SmObject::IsKindOf` accepts.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == FILLET_CORNER_TYPE || crate::geom::object::is_kind_of(t)
    }

    /// `AddFilletVertex`.
    pub fn add_fillet_vertex(&mut self, v: VertexId) {
        self.vertices.push(v);
    }

    /// `SetBevel`.
    pub fn set_bevel(&mut self, is_bevel: bool) {
        self.bevel = is_bevel;
    }

    /// `SetCalcAsConstRad`.
    pub fn set_calc_as_const_rad(&mut self, is_const: bool) {
        self.calc_as_const_rad = is_const;
    }

    /// `SmFilletConvexNxNCorner::SetChamfer` (the member is `SmFilletCorner`'s; the
    /// setter is only declared on the convex `NxN` corner upstream).
    pub fn set_chamfer(&mut self, is_chamfer: bool) {
        self.chamfer = is_chamfer;
    }

    /// `IsBevelCorner`.
    #[must_use]
    pub const fn is_bevel_corner(&self) -> bool {
        self.bevel
    }

    /// `IsBlendingCorner`.
    #[must_use]
    pub const fn is_blending_corner(&self) -> bool {
        self.blending
    }

    /// `IsDegenerateCorner`.
    #[must_use]
    pub const fn is_degenerate_corner(&self) -> bool {
        self.degenerate
    }

    /// `IsExtendedSurfacePatch`.
    #[must_use]
    pub const fn is_extended_surface_patch(&self) -> bool {
        self.extended_surface_patch
    }

    /// `IsCalcAsConstRad`.
    #[must_use]
    pub const fn is_calc_as_const_rad(&self) -> bool {
        self.calc_as_const_rad
    }

    /// `IsTangentCorner` (virtual): `m_bG1Case` for the Nx2 corner (the blend corner's
    /// Join), `FALSE` for every other kind. A closed Turn's `m_bG1Case` stays `FALSE`: its
    /// blend meets itself at an angle (#2349; the closed Nx1 corner it replaces never was
    /// one since the fork's smlib#113 caa67d0).
    #[must_use]
    pub const fn is_tangent_corner(&self) -> bool {
        match self.kind {
            FilletCornerKind::NByTwo => self.g1_case,
            _ => false,
        }
    }

    /// `GetTangentFilletSolver(pFS)` (virtual): the Nx2 override (unit
    /// `blend.fillet_corner_p2`), which tests `sm_TestG1Continuity` on the filleted edges of
    /// `b`, the B-rep being filleted; a closed Join's own solver (the fork's 543d25a); `None`
    /// for the base class (`SM_REF1(pFS)`) and a closed Turn, whose blend meets itself at an
    /// angle (#2349; the closed Nx1 corner it replaces returned `None` since the fork's
    /// smlib#113 caa67d0). The 1x1 and 2x2 corners' overrides went with their classes
    /// (#2400): the blend corner's Join replaced them.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an Nx2 corner without `m_pSolverEUs` (upstream
    /// dereferences it); those of [`FilletCorner::tangent_fillet_solver_nx2`].
    pub fn tangent_fillet_solver(
        &self,
        k: &Kernel,
        b: &Brep,
        exec: &FilletExecutiveData,
        fs: FilletSolverId,
    ) -> Result<Option<FilletSolverId>> {
        self.tangent_fillet_solver_with_lookup(k, b, fs, |eu| exec.fillet_solver_of_edgeuse(eu))
    }

    /// Borrowed-lookup form of [`FilletCorner::tangent_fillet_solver`] for live
    /// executive adapters whose solver identities are generic handles.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an Nx2 corner without `m_pSolverEUs`;
    /// those of [`FilletCorner::tangent_fillet_solver_nx2_with_lookup`].
    pub fn tangent_fillet_solver_with_lookup<S: Copy + Eq>(
        &self,
        k: &Kernel,
        b: &Brep,
        fs: S,
        mut solver_of: impl FnMut(EdgeuseId) -> Option<S>,
    ) -> Result<Option<S>> {
        const OP: &str = "blend::fillet_corner::p1::tangent_fillet_solver";
        match self.kind {
            // the fork's SmBlendCorner::GetTangentFilletSolver: a closed Join's one blend
            // continues itself (543d25a; WR-697)
            FilletCornerKind::NByTwo if self.is_closed_join() => {
                let eus = self
                    .solver_eus
                    .as_deref()
                    .ok_or_else(|| SolidError::invalid_input(OP, NULL_DEREF))?;
                let eu = eus
                    .first()
                    .copied()
                    .ok_or_else(|| SolidError::invalid_input(OP, NULL_DEREF))?;
                Ok((solver_of(eu) == Some(fs)).then_some(fs))
            }
            // a closed Turn's blend meets itself at an angle: it does not continue (#2349)
            FilletCornerKind::NByTwo if self.is_closed_turn() => Ok(None),
            FilletCornerKind::NByTwo => {
                self.tangent_fillet_solver_nx2_with_lookup(k, b, fs, solver_of)
            }
            _ => Ok(None),
        }
    }

    /// `GetFilletSolvers`: one entry per filleted edge use, each the solver of the
    /// FIRST filleted edge use (`(*m_pSolverEUs)[0]` inside the loop, as upstream).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without `m_pSolverEUs` (upstream dereferences it).
    pub fn fillet_solvers(
        &self,
        exec: &FilletExecutiveData,
    ) -> Result<Vec<Option<FilletSolverId>>> {
        self.fillet_solvers_with_lookup(|edgeuse| Ok(exec.fillet_solver_of_edgeuse(edgeuse)))
    }

    /// Resolve the actual corner solvers through a borrowed executive lookup.
    /// The native repeated-first-edgeuse lookup is retained.
    ///
    /// # Errors
    /// Missing corner edge uses or actual solver lookup failures.
    pub fn fillet_solvers_with_lookup(
        &self,
        mut solver_of: impl FnMut(EdgeuseId) -> Result<Option<FilletSolverId>>,
    ) -> Result<Vec<Option<FilletSolverId>>> {
        let eus = self
            .solver_eus
            .as_deref()
            .ok_or_else(|| SolidError::invalid_input(OP_SOLVERS, NULL_DEREF))?;
        let mut solvers = Vec::new();
        for _ in eus {
            let first = eus
                .first()
                .ok_or_else(|| SolidError::invalid_input(OP_SOLVERS, "empty solver edge uses"))?;
            solvers.push(solver_of(*first)?);
        }
        Ok(solvers)
    }

    /// `GetExtendedSurface(pOriginalFace)`: the extended surface registered in the
    /// executive for a face of the original B-rep, `None` when there is none.
    #[must_use]
    pub fn extended_surface<'a>(
        &self,
        exec: &'a FilletExecutiveData,
        original_face: FaceId,
    ) -> Option<&'a Surface> {
        exec.extended_surfaces_map.get(&original_face)
    }

    /// `AddExtendedOriginalSurface(pOriginalFace, pExtSurface)`: registers the pair in
    /// the executive's `m_vExtendedSurfacesMap`. When the face already has one, the
    /// surface with the larger natural domain is kept (the new one is dropped when its
    /// domain is contained in the old one's within `SM_EFF_ZERO`).
    pub fn add_extended_original_surface(
        &self,
        exec: &mut FilletExecutiveData,
        original_face: FaceId,
        ext_surface: Surface,
    ) {
        Self::add_extended_original_surface_with_map(
            &mut exec.extended_surfaces_map,
            original_face,
            ext_surface,
        );
    }

    /// Register an actual extended surface in the executive's owned face map.
    /// The same native domain-containment rule is used by both executive adapters.
    /// Returns whether `ext_surface` was kept (upstream callers compare
    /// `GetExtendedSurface` with the pointer they added).
    pub fn add_extended_original_surface_with_map(
        map: &mut BTreeMap<FaceId, Surface>,
        original_face: FaceId,
        ext_surface: Surface,
    ) -> bool {
        if let Some(old_surface) = map.get(&original_face) {
            // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
            let new_domain = ext_surface.natural_uv_domain_if_built();
            let old_domain = old_surface.natural_uv_domain_if_built();
            if new_domain.is_contained_by(&old_domain, EFF_ZERO) {
                // Old domain was bigger, delete the new ext surface.
                return false;
            }
            // else: the old surface is deleted (replaced below)
        }
        map.insert(original_face, ext_surface);
        true
    }

    /// `ReInitializeCornerEdges`: `SetCurve(NULL, TRUE)` on every corner fillet edge
    /// of the pseudo B-rep: the curve is dropped and, as the geometry-change
    /// notification does, the UV trim curves of its edge uses are deleted and the
    /// cached gaps of its edge uses, their mates and its vertex uses reset. An edge
    /// without a curve is left alone (`SmEdge::SetCurve` returns at once).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] / `SM_ERR_NULL_POINTER` where the notification
    /// dereferences null (an edge use without mate or vertex use, a null vertex use);
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn re_initialize_corner_edges(&self, pseudo: &mut FilletBrep) -> Result<()> {
        let b = pseudo.brep_mut();
        for &e in self.edges.iter().chain(&self.foot_ribs) {
            if b.edge(e)?.curve.is_none() {
                continue;
            }
            // side effect: delete all UVTrimCurves and the cached gaps (SmEdge::Notify,
            // SM_NO_CHANGE_GEOMETRY)
            for eu in edge::edgeuses(b, e, None, None)? {
                eu1::set_uv_trim_curve(b, eu, eu1::UvTrimCurveArg::Null, 0.0, true, None)?;
                let m = eu1::mate(b, eu)?.ok_or_else(|| {
                    SolidError::invalid_input(OP_REINIT, "Notify: edge use without mate")
                })?;
                b.edgeuse_mut(eu)?.max_edge_face_gap.reset();
                b.edgeuse_mut(m)?.max_edge_face_gap.reset();
            }
            for vu in edge::vertexuses(b, e, None)? {
                let vu = vu.ok_or_else(|| {
                    corner_input(
                        OP_REINIT,
                        CornerInput::EdgeEndNotSet,
                        Some(EntityRef::Edge(e)),
                        SM_ERR_NULL_POINTER,
                    )
                })?;
                let r = b.vertexuse_mut(vu)?;
                r.vertex_edge_gap.reset();
                r.vertex_face_gap.reset();
            }
            b.edge_mut(e)?.curve = None;
        }
        Ok(())
    }

    /// `SqueezeEdge(pEdgeToSqueeze)`: collapses a fillet edge of the pseudo B-rep onto
    /// its surviving vertex. The vertex marked `SM_FV_TO_BE_DELETED` is deleted: the
    /// vertex uses of its rail edges move to the survivor, its other edges (corner
    /// edges of this corner) are deleted, then the vertex itself.
    ///
    /// Deviation: upstream leaves `NULL` slots in `m_vEdges` / `m_vVertices` that
    /// `CalcCornerEdgeGeom` compresses afterwards; here the entries are removed at
    /// once (the relative order is the same).
    ///
    /// # Errors
    ///
    /// [`BlendFailure::CornerInputInvalid`] (`SM_ERR`) when neither vertex is to be deleted
    /// ([`CornerInput::SqueezedEdgeKeepsBothVertices`]) or an edge / the vertex is not this
    /// corner's ([`CornerInput::EdgeNotInCorner`], [`CornerInput::VertexNotInCorner`]);
    /// [`SolidError::InvalidInput`] where upstream dereferences null; those of the
    /// deletions.
    pub fn squeeze_edge(&mut self, pseudo: &mut FilletBrep, edge_to_squeeze: EdgeId) -> Result<()> {
        let null = || SolidError::invalid_input(OP_SQUEEZE, NULL_DEREF);
        // Get the vertex that will be deleted
        let mut surviving = edge::vertex(pseudo.brep(), edge_to_squeeze)?.ok_or_else(null)?;
        let mut delete = edge::other_vertex(pseudo.brep(), edge_to_squeeze, Some(surviving))?
            .ok_or_else(null)?;
        if pseudo.fillet_vertex(delete)?.status != FilStatus::ToBeDeleted {
            core::mem::swap(&mut surviving, &mut delete);
        }
        if pseudo.fillet_vertex(delete)?.status != FilStatus::ToBeDeleted {
            return Err(corner_input(
                OP_SQUEEZE,
                CornerInput::SqueezedEdgeKeepsBothVertices,
                Some(EntityRef::Edge(edge_to_squeeze)),
                SM_ERR,
            ));
        }

        let vus = vertex::vertexuses(pseudo.brep(), delete)?;
        for vu in vus {
            let eu = eu1::vertexuse_edgeuse(pseudo.brep(), vu)?.ok_or_else(null)?;
            let fe = eu1::edge(pseudo.brep(), eu)?.ok_or_else(null)?;
            if pseudo.fillet_edge(fe)?.edge_type == FilletEdgeType::Rail {
                // pDeleteFV->Remove(pVU); pSurvivingFV->PostInsert(pVU); the edge record's
                // vertex end this vertex use stands for (the ends are derived from the
                // vertex uses upstream) follows: the primary edge use's vertex is the start
                // end when the primary is oriented SM_OT_SAME, else the end
                let b = pseudo.brep_mut();
                b.vertex_mut(delete)?.vertexuses.retain(|&x| x != vu);
                b.vertexuse_mut(vu)?.vertex = Some(surviving);
                b.vertex_mut(surviving)?.vertexuses.push(vu);
                let prim = eu1::primary_edgeuse(b, fe)?.ok_or_else(null)?;
                let same = eu1::orientation(b, prim)? == OrientType::Same;
                let slot = usize::from((eu == prim) != same);
                if let Some(end) = b.edge_mut(fe)?.vertices.get_mut(slot) {
                    *end = surviving;
                }
            } else {
                let found = self.edges.iter().position(|&x| x == fe).ok_or_else(|| {
                    corner_input(
                        OP_SQUEEZE,
                        CornerInput::EdgeNotInCorner,
                        Some(EntityRef::Edge(fe)),
                        SM_ERR,
                    )
                })?;
                self.edges.remove(found);
                pseudo.delete_fillet_edge(fe)?;
            }
        }
        let found = self
            .vertices
            .iter()
            .position(|&x| x == delete)
            .ok_or_else(|| {
                corner_input(
                    OP_SQUEEZE,
                    CornerInput::VertexNotInCorner,
                    Some(EntityRef::Vertex(delete)),
                    SM_ERR,
                )
            })?;
        self.vertices.remove(found);
        pseudo.delete_fillet_vertex(delete)?;

        // all done
        Ok(())
    }

    /// `SmFilletConcaveNxNCorner::TestRailRailInterpolationCurve(pCurve)`: whether the
    /// corner vertex lies on the concave side of `curve` at its closest point (the
    /// vector from the closest point to the vertex opposes the curvature vector).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without `m_cpVertex` (upstream dereferences it);
    /// [`CornerPatchMiss::RailRailCurveFootNotUnique`] (`SM_ERR`) when the closest-point
    /// solve does not give exactly one solution; those
    /// of the solve, the evaluation and the unitisations (zero curvature or a vertex on
    /// the curve).
    pub fn test_rail_rail_interpolation_curve(
        &self,
        k: &Kernel,
        target: &Brep,
        curve: &Curve,
    ) -> Result<bool> {
        // Check to see if the original corner 'intersects' the curve
        // Drop corner vertex onto pCurve
        let vertex = self
            .vertex
            .ok_or_else(|| SolidError::invalid_input(OP_RAIL_RAIL, NULL_DEREF))?;
        let corner_pnt = target.vertex(vertex)?.point;
        let ivl = curve.natural_interval();
        let solutions = curve.global_point_solve::<ObjectHandle>(
            k,
            &ivl,
            SolverOperation::Minimize,
            corner_pnt,
            self.approx_tol_3d,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::default(),
        )?;
        let [sol] = solutions.as_slice() else {
            return Err(patch_miss(
                OP_RAIL_RAIL,
                CornerPatchMiss::RailRailCurveFootNotUnique {
                    solutions: solutions.len(),
                },
            ));
        };
        let t = sol.start.param(0)?;
        // Find the 2nd deriv. of the curve at dT
        let geom = curve2::evaluate_geometric(k, curve, t, 2, true)?;
        let (Some(pos), Some(curvature)) = (geom.first(), geom.get(2)) else {
            return Err(SolidError::blend(
                OP_RAIL_RAIL,
                BlendFailure::Defect {
                    why: "a curve's geometric evaluation to order 2 gives the point, tangent \
                          and curvature",
                },
            ));
        };
        let v = corner_pnt - *pos;
        let curvature = curvature.unitize()?;
        let v = v.unitize()?;
        Ok(v.dot(curvature) < 0.0)
    }
}

/// `SmFilletNx1Corner::CheckNx1Degeneracy(pCornerVert, pFilEdgeuse)` (static): whether
/// the two side edge uses next to the filleted edge use at the corner vertex (its
/// clockwise neighbour and its radial's counter-clockwise neighbour; the mate of the
/// first when they coincide, the 2x1 case) have parallel face use normals at the
/// corner end of their edges (within `SM_EFF_ZERO_SQRT`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] where upstream dereferences null (a missing neighbour,
/// radial, mate, vertex use or edge); those of the binormal evaluations
/// (`SmEdgeuse::EvaluateBinormal`, `SER`).
pub fn check_nx1_degeneracy(
    k: &Kernel,
    b: &mut Brep,
    corner_vert: VertexId,
    fil_edgeuse: EdgeuseId,
) -> Result<bool> {
    check_nx1_degeneracy_status(k, b, corner_vert, fil_edgeuse)?
}

/// [`check_nx1_degeneracy`] with the two outcomes upstream distinguishes: the outer
/// error is what the harness cannot run (a null dereference, a dangling id, an unported
/// callee), the inner one the status the routine returns through its `SmBoolean` when a
/// side edge use's binormal evaluation fails (`SER(pSideEU->EvaluateBinormal(..))`,
/// which `Create`'s `if (CheckNx1Degeneracy(...))` reads as true).
///
/// # Errors
///
/// As [`check_nx1_degeneracy`]'s guards.
pub fn check_nx1_degeneracy_status(
    k: &Kernel,
    b: &mut Brep,
    corner_vert: VertexId,
    fil_edgeuse: EdgeuseId,
) -> Result<Result<bool, SolidError>> {
    check_nx1_degeneracy_status_tol(k, b, corner_vert, fil_edgeuse, EFF_ZERO_SQRT)
}

/// [`check_nx1_degeneracy_status`] with an explicit angle tolerance `ang_tol_deg` (degrees)
/// for the side face normals' parallelism test: NURBS blend surfaces tangent to an adjacent
/// face can differ in normal by more than `EFF_ZERO_SQRT` (`1e-6` degrees) while still G1
/// within the kernel's angular tolerance.
///
/// # Errors
///
/// As [`check_nx1_degeneracy`]'s guards.
pub(crate) fn check_nx1_degeneracy_status_tol(
    k: &Kernel,
    b: &mut Brep,
    corner_vert: VertexId,
    fil_edgeuse: EdgeuseId,
    ang_tol_deg: f64,
) -> Result<Result<bool, SolidError>> {
    let null = || SolidError::invalid_input(OP_NX1, NULL_DEREF);
    // Get adjacent edgeuses of filleted edgeuse
    let side_eu1 = eu1::cw_edgeuse(b, fil_edgeuse)?.ok_or_else(null)?;
    let radial = eu1::radial(b, fil_edgeuse)?.ok_or_else(null)?;
    let mut side_eu2 = eu1::ccw_edgeuse(b, radial)?.ok_or_else(null)?;
    if side_eu1 == side_eu2 {
        // likely 2x1 case
        side_eu2 = eu1::mate(b, side_eu1)?.ok_or_else(null)?;
    }

    // the parameter of each side edge at the corner end
    let corner_param = |b: &Brep, eu: EdgeuseId| -> Result<f64> {
        let vu = eu1::vertexuse(b, eu)?.ok_or_else(null)?;
        let vert = b.vertexuse(vu)?.vertex;
        let e = eu1::edge(b, eu)?.ok_or_else(null)?;
        let ivl = edge::interval(b, e)?;
        let orientation = eu1::orientation(b, eu)?;
        let mut t = ivl.max();
        if (vert == Some(corner_vert) && orientation == OrientType::Same)
            || (vert != Some(corner_vert) && orientation == OrientType::Opposite)
        {
            t = ivl.min();
        }
        Ok(t)
    };
    let t1 = corner_param(b, side_eu1)?;
    let t2 = corner_param(b, side_eu2)?;
    let options = eu3::BinormalOptions::default();
    // SER(..): the evaluation's status is returned through the SmBoolean; a null
    // dereference, a dangling id or an unported callee inside it is not a status
    let binormal = |b: &mut Brep, eu: EdgeuseId, t: f64| -> Result<Result<Vec3, SolidError>> {
        match eu3::evaluate_binormal(k, b, eu, t, false, &options) {
            Ok(e) => Ok(Ok(e.face_normal)),
            Err(e)
                if matches!(
                    e,
                    SolidError::Unported { .. }
                        | SolidError::Cancelled { .. }
                        | SolidError::OutOfFuel { .. }
                        | SolidError::NotFound { .. }
                ) || e.is_not_certified() =>
            {
                Err(e)
            }
            Err(e)
                if matches!(
                    &e,
                    SolidError::InvalidInput { reason, .. }
                    | SolidError::PortInvariant { reason, .. } if *reason == NULL_DEREF
                ) =>
            {
                Err(e)
            }
            Err(e) => Ok(Err(e)),
        }
    };
    let faceuse_normal1 = match binormal(b, side_eu1, t1)? {
        Ok(n) => n,
        Err(e) => return Ok(Err(e)),
    };
    let faceuse_normal2 = match binormal(b, side_eu2, t2)? {
        Ok(n) => n,
        Err(e) => return Ok(Err(e)),
    };
    // Check if faceuse normals are parallel to each other. With
    // `fillet_knife_edge_rounds` (WR-570, fork b7ec55b) anti-parallel normals are a cusp
    // (the faces folded back on each other, a knife edge): the ball touches them back
    // from the vertex and the fillet ends there as at any other corner
    if k.fixes.fillet_knife_edge_rounds {
        // (`bAntiParallel` starts FALSE; `IsParallelTo` leaves it for a zero vector)
        let (parallel, anti) = faceuse_normal1.parallel_sense(faceuse_normal2, ang_tol_deg);
        return Ok(Ok(parallel && !anti.unwrap_or(false)));
    }
    Ok(Ok(
        faceuse_normal1.is_parallel_to(faceuse_normal2, ang_tol_deg)
    ))
}

// ---- SmFilletCorner methods: the corner geometry steps -----------------------------------

const OP_VERT_GEOM: &str = "blend::fillet_corner::p1::calc_corner_vert_geom";
const OP_EDGE_GEOM: &str = "blend::fillet_corner::p1::calc_corner_edge_geom";
/// Not upstream (#44221): how far apart (mm) two faces' offsets may be over the whole way between
/// two ends of a round for the two to be one end ([`FilletCorner::end_at_touch`]): what the
/// solve of a rail's end leaves between them, far below any modelling tolerance.
const TOUCHING_FACES_GAP: f64 = 1.0e-8;
/// Not upstream (#44221): how far apart, in approximation tolerances, the two ends of a round may
/// be to be asked whether they are one end ([`FilletCorner::end_at_touch`]). Ends farther apart
/// are two, and the offsets are not evaluated for them: a fillet of a 0.69.0 design was refused
/// after such an evaluation (#37198's bar).
const TOUCHING_ENDS_APART: f64 = 10.0;
const OP_DEGENERACY: &str = "blend::fillet_corner::p1::check_and_fix_degeneracy";
const OP_END_PATCH: &str = "blend::fillet_corner::p1::create_end_patch";

/// `CreateEndPatch`'s failure (`FILEXEC_CORNER_ERR(this, "Corner End Face Creation
/// Error")`, then `SM_ERR`): the corner's end face could not be made. One site for every
/// path that makes it (upstream's one face, the seam cap's two):
/// [`CornerPatchMiss::FaceNotMade`] (`SM_ERR`), with the error of the step that could not
/// make it kept as the cause (rule 6).
#[track_caller]
fn end_face_not_made(cause: SolidError) -> SolidError {
    Failure::new(
        OP_END_PATCH,
        BlendFailure::CornerPatchNotMade(CornerPatchMiss::FaceNotMade),
    )
    .caused_by(cause)
    .into_error()
}

/// The analytic surface (plane, cylinder, cone, sphere or torus) the face `face` carries, if
/// any: what [`end_patch_surface`] reads an End's patch on its extension as.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a face not in `target`.
fn analytic_surface_of_face(target: &Brep, face: FaceId) -> Result<Option<Surface>> {
    Ok(target
        .face(face)?
        .surface
        .as_ref()
        .filter(|s| AnalyticSupport::of(s).is_some())
        .cloned())
}

/// The points [`end_patch_surface`] takes along each boundary curve of an End's patch, less one.
const END_PATCH_SAMPLES: usize = 8;

/// Not upstream (tangency-labs/scx#79, SolidCraft ticket 7253): the surface of an End's patch,
/// `copy`, the copy of its face's surface or of that surface extended, the patch bounded by
/// `boundary`, the corner's edges' curves. An analytic face is extended by its own NURBS net
/// continued (`surface::extend::analytic`), a B-spline on the analytic whose added spans are
/// not the analytic's own parametrisation (a cone face that is part of a turn, continued round
/// its axis), so [`Surface::copy_and_add_analytics`] recognises no cone in it, and the patch, a
/// piece of the face's own cone, became a spline face beside it. Where the face's own analytic
/// surface `analytic`, over its own domain, holds every point of the boundary (sampled) within
/// `tol`, the corner's 3D tolerance, the patch lies on the face itself and is built on that
/// analytic, which takes the patch's edges' 3D curves as the copy does. A patch past the face
/// (on its continuation) keeps the copy: widened over it, the analytic would make the patch a
/// piece of the face's own surface beyond the face, which the merge after it does not settle.
/// Anything else is `copy` as it came.
///
/// # Errors
///
/// A cancelled or unported step of the search ([`settle_end_patch`]); any other error of it
/// leaves the copy.
fn end_patch_surface(
    k: &Kernel,
    analytic: Option<Surface>,
    copy: Surface,
    boundary: &[Curve],
    tol: f64,
) -> Result<Surface> {
    let (Some(analytic), SurfaceKind::BSpline(_)) = (analytic, copy.kind()) else {
        return Ok(copy);
    };
    let held = analytic_holding_patch(k, &analytic, &copy, boundary, tol);
    // a cancel the search met stops the blend, whatever the search made of it
    k.check_cancelled(OP_END_PATCH)?;
    settle_end_patch(held, copy)
}

/// The face's analytic `analytic`, a copy of it free of the face, where its own domain holds
/// every sampled point of `boundary` within `tol`, each also within `tol` of `copy`; `None`
/// where a point is not held ([`end_patch_surface`]).
///
/// # Errors
///
/// Those of the copy, the domains, the evaluations and the drops.
fn analytic_holding_patch(
    k: &Kernel,
    analytic: &Surface,
    copy: &Surface,
    boundary: &[Curve],
    tol: f64,
) -> Result<Option<Surface>> {
    let analytic = analytic.copy_and_add_analytics(k)?;
    let domain = copy.natural_uv_domain_with_nurb(k)?;
    let own = analytic.natural_uv_domain_with_nurb(k)?;
    let opts = DropPointOptions::default();
    for curve in boundary {
        let ivl = curve.natural_interval();
        for i in 0..=END_PATCH_SAMPLES {
            let p = curve.evaluate_point(k, ivl.evaluate(i as f64 / END_PATCH_SAMPLES as f64))?;
            let on_copy = copy.drop_point::<NoObject>(k, p, &domain, &opts)?;
            let on_face = analytic.drop_point::<NoObject>(k, p, &own, &opts)?;
            if !(on_copy.success && on_copy.gap <= tol && on_face.success && on_face.gap <= tol) {
                return Ok(None);
            }
        }
    }
    Ok(Some(analytic))
}

/// The End patch's surface from what [`analytic_holding_patch`] found, `held`: the analytic it
/// found, else `copy` (main's spline copy), also where it failed, so the analytic path never
/// turns a patch that builds into a refusal; a cancelled or unported search stops the blend.
///
/// # Errors
///
/// `held`'s error when it is a cancellation or an unported step.
fn settle_end_patch(held: Result<Option<Surface>>, copy: Surface) -> Result<Surface> {
    match held {
        Ok(Some(analytic)) => Ok(analytic),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(None) | Err(_) => Ok(copy),
    }
}

/// A key for each entity of the scratch B-rep [`FilletCorner::end_patch_builds_on`] tries a face
/// on: its kind and index, in the callers' key range (one kind per million keys).
fn scratch_key_of(entity: EntityRef) -> ObjectRef {
    let (kind, index) = match entity {
        EntityRef::Face(f) => (1, f.index()),
        EntityRef::Edge(e) => (2, e.index()),
        EntityRef::Edgeuse(e) => (3, e.index()),
        EntityRef::Vertex(v) => (4, v.index()),
        EntityRef::Vertexuse(v) => (5, v.index()),
        EntityRef::Loop(l) => (6, l.index()),
        EntityRef::Loopuse(l) => (7, l.index()),
        EntityRef::Faceuse(f) => (8, f.index()),
        EntityRef::Shell(s) => (9, s.index()),
        EntityRef::Region(r) => (10, r.index()),
        EntityRef::Brep(_) => (11, 0),
    };
    ObjectRef {
        type_code: 0,
        key: crate::geom::attribute::ObjectKey(kind * 1_000_000 + u64::from(index)),
    }
}

/// Not upstream (tangency-labs/scx#79): the surface an End's patch is built on, of `copy`, the
/// copy of its face's (extended) surface main builds it on, and `on_face`, what
/// [`end_patch_surface`] made of it. Where that is not `copy` itself (the face's own analytic),
/// it is taken only where `builds` says the patch's face builds on it (a trial on a scratch
/// B-rep, [`FilletCorner::end_patch_builds_on`]); a face that does not build there is built on
/// `copy`, as main builds it, so the analytic never turns a patch that builds into a refusal.
///
/// # Errors
///
/// Those of `builds` that stop the blend (cancelled or unported).
fn end_patch_choice(
    copy: Surface,
    on_face: Surface,
    builds: impl FnOnce(&Surface) -> Result<bool>,
) -> Result<Surface> {
    if matches!(on_face.kind(), SurfaceKind::BSpline(_)) {
        return Ok(on_face);
    }
    match builds(&on_face) {
        Ok(true) => Ok(on_face),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Ok(false) | Err(_) => Ok(copy),
    }
}

/// Not upstream (#2488): an End's patch keeps its
/// definition ([`CornerDefinition::end`]): its support face's surface `support` (the face's
/// or its extension) and the patch's boundary, the corner's edges' curves; re-certified at
/// once ([`CornerDefinition::recertify`]: the net on its support).
///
/// # Errors
///
/// [`SolidError::invalid_input`] for an edge without a curve; `Unsupported` for a boundary
/// curve with no NURBS form; those of the definition and its re-certification.
fn keep_end_definition(
    k: &Kernel,
    pseudo: &Brep,
    edges: &[EdgeId],
    support: &Surface,
    net: &mut Surface,
) -> Result<()> {
    keep_end_definition_of(k, &edge_curves(pseudo, edges)?, support, net)
}

/// The curves of `edges`, an End's patch's boundary.
///
/// # Errors
///
/// [`SolidError::invalid_input`] for an edge without a curve.
fn edge_curves(pseudo: &Brep, edges: &[EdgeId]) -> Result<Vec<Curve>> {
    let mut boundary = Vec::new();
    for &e in edges {
        let curve = pseudo
            .edge(e)?
            .curve
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP_END_PATCH, NULL_DEREF))?;
        boundary.push(curve.clone());
    }
    Ok(boundary)
}

/// [`keep_end_definition`] of a patch bounded by `curves` (not upstream, #10876: a part of a
/// cap across the cliff's tangent seam, whose sides are not all the corner's edges).
///
/// # Errors
///
/// As [`keep_end_definition`].
fn keep_end_definition_of(
    k: &Kernel,
    curves: &[Curve],
    support: &Surface,
    net: &mut Surface,
) -> Result<()> {
    let boundary = curves
        .iter()
        .map(|curve| nurbs_curve(curve).cloned())
        .collect::<Result<Vec<_>>>()?;
    let definition = CornerDefinition::end(k, support, boundary)?;
    definition.recertify(k, net)?;
    net.set_corner_definition(definition);
    Ok(())
}

/// The NURBS form of a curve that is one or is based on one (a line, conic or B-spline).
///
/// # Errors
///
/// `Unsupported` for a curve of another kind.
pub(crate) fn nurbs_curve(c: &Curve) -> Result<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(b) => Ok(b),
        CurveKind::Line(l) => Ok(l.base()),
        CurveKind::Ellipse(e) => Ok(e.base()),
        CurveKind::Hyperbola(h) => Ok(h.base()),
        CurveKind::Parabola(p) => Ok(p.base()),
        _ => Err(SolidError::Unsupported {
            operation: OP_END_PATCH,
            reason: "a corner's boundary curve has no NURBS form",
        }),
    }
}
const OP_MAKE_FACE: &str = "blend::fillet_corner::p1::make_face_brep";
const OP_CONST_RAD: &str = "blend::fillet_corner::p1::make_constant_radius_fillet";
const OP_INSERT: &str = "blend::fillet_corner::p1::insert_intersection_topology";

/// The solver store a corner's law-interval adjustment resolves fillet geometries'
/// solvers through.
pub trait LawIntervalSolvers {
    /// `pThisFS->OffsetRadiiCanChange()` then `SM_CAST_PTR(SmVariableRadiusFS, pThisFS)`:
    /// the variable-radius solver behind `id` when its offset radii can change, else
    /// `None` (the native loop's two `continue`s).
    ///
    /// # Errors
    /// An unresolved solver identity or those of `OffsetRadiiCanChange`.
    fn variable_radius_mut(&mut self, id: FilletSolverId) -> Result<Option<&mut VariableRadiusFs>>;
}

impl LawIntervalSolvers for [FilletSolver] {
    fn variable_radius_mut(
        &mut self,
        _id: FilletSolverId,
    ) -> Result<Option<&mut VariableRadiusFs>> {
        // A table of base solvers: SmFilletSolver::OffsetRadiiCanChange() is TRUE and
        // the SM_CAST_PTR(SmVariableRadiusFS, ..) of a base solver is NULL.
        Ok(None)
    }
}

/// The use of a corner's vertex on `face` that its blended edge `edge` runs into or out
/// of. A face with more than one use of the vertex (a periodic face whose seam ends there)
/// has a uv point for each side of its seam, and the blend's rail ends on its own edge's
/// side; the face's first use is the fallback.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
fn vertexuse_of_edge_on_face(
    b: &Brep,
    vus: &[VertexuseId],
    face: FaceId,
    edge: Option<EdgeId>,
) -> Result<Option<VertexuseId>> {
    let mut first = None;
    let mut beside = None;
    for &vu in vus {
        let Some(fu) = vertexuse::faceuse(b, vu)? else {
            continue;
        };
        if eu1::faceuse_face(b, fu)? != Some(face) {
            continue;
        }
        first = first.or(Some(vu));
        let (Some(edge), Some(eu)) = (edge, eu1::vertexuse_edgeuse(b, vu)?) else {
            continue;
        };
        if eu1::edge(b, eu)? == Some(edge) {
            return Ok(Some(vu));
        }
        if beside.is_none() {
            for neighbour in [eu1::cw_edgeuse(b, eu)?, eu1::ccw_edgeuse(b, eu)?]
                .into_iter()
                .flatten()
            {
                if eu1::edge(b, neighbour)? == Some(edge) {
                    beside = Some(vu);
                }
            }
        }
    }
    Ok(beside.or(first))
}

/// `pFrom->Remove(pVU); pTo->PostInsert(pVU)` for a vertex use of the pseudo B-rep; the
/// edge record's vertex ends (derived from the vertex uses upstream) follow.
fn move_vertexuse(
    pseudo: &mut FilletBrep,
    vu: VertexuseId,
    from: VertexId,
    to: VertexId,
) -> Result<()> {
    let b = pseudo.brep_mut();
    b.vertex_mut(from)?.vertexuses.retain(|&x| x != vu);
    b.vertexuse_mut(vu)?.vertex = Some(to);
    b.vertex_mut(to)?.vertexuses.push(vu);
    if let Some(e) =
        eu1::vertexuse_edgeuse(b, vu)?.and_then(|eu| b.edgeuse(eu).ok().and_then(|r| r.edge))
    {
        for end in &mut b.edge_mut(e)?.vertices {
            if *end == from {
                *end = to;
            }
        }
    }
    Ok(())
}

impl FilletCorner {
    /// `CalcCornerVertGeom`: `SmFilletVertex::CalcCornerVertGeom` on every corner fillet
    /// vertex (any failure is `SM_ERR`), then, for a corner calculated as a constant-radius
    /// blend, the variable-radius solvers' law intervals are shortened to the edge
    /// parameters the newly processed vertices found.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`]: those of the vertex calculations, and
    /// the solver store of the law-interval adjustment (`blend.fillet_executive_p1`,
    /// which resolves a fillet geometry's solver to its variable-radius type); `SM_ERR`
    /// for a vertex calculation that fails;
    /// [`SolidError::InvalidInput`] for a vertex without rail-end vertex use, a fillet
    /// geometry without solver or a solver without first edge use (upstream dereferences
    /// them); those of the interval arithmetic.
    pub fn calc_corner_vert_geom(
        &mut self,
        env: &mut CornerEnv<'_>,
        solvers: &mut [FilletSolver],
    ) -> Result<()> {
        let mut context = (env, solvers);
        self.calc_corner_vert_geom_with(
            &mut context,
            |(env, _), fv| Ok(env.pseudo.fillet_vertex(fv)?.is_processed()),
            |(env, _), fv| {
                env.pseudo.calc_corner_vert_geom(
                    env.k,
                    fv,
                    CornerLookup::of_corner(env.corner, self, env.exec),
                    env.target,
                    env.solvers,
                )
            },
            |(env, solvers), corner, processed| {
                corner.adjust_vertex_law_intervals(env.pseudo, env.target, *solvers, processed)
            },
        )
    }

    /// Calculate corner vertices in native order using the caller's live objects.
    ///
    /// The processed flag is sampled immediately before each calculation. Ordinary
    /// calculation errors become `SM_ERR`; genuine missing dependencies propagate.
    /// Law adjustment runs afterward only for a corner calculated as constant radius.
    /// The explicit context lets both phases borrow one authoritative object store.
    ///
    /// # Errors
    /// Processed-state lookup and law-adjustment errors, `SM_ERR` for a failed
    /// calculation, or its genuine [`SolidError::Unported`] dependency.
    pub fn calc_corner_vert_geom_with<C>(
        &self,
        context: &mut C,
        mut is_processed: impl FnMut(&C, VertexId) -> Result<bool>,
        mut calculate: impl FnMut(&mut C, VertexId) -> Result<()>,
        adjust_law_intervals: impl FnOnce(&mut C, &Self, &[bool]) -> Result<()>,
    ) -> Result<()> {
        let mut already_processed = Vec::new();
        for &fv in &self.vertices {
            already_processed.push(is_processed(context, fv)?);
            match calculate(context, fv) {
                Ok(()) => {}
                Err(e)
                    if matches!(
                        e,
                        SolidError::Unported { .. }
                            | SolidError::Cancelled { .. }
                            | SolidError::OutOfFuel { .. }
                    ) || e.is_not_certified() =>
                {
                    return Err(e)
                }
                // the calculator's error is kept as the cause (#13790)
                Err(e) => {
                    return Err(Failure::new(
                        OP_VERT_GEOM,
                        BlendFailure::CornerPatchNotMade(
                            CornerPatchMiss::VertexGeometryNotCalculated,
                        ),
                    )
                    .caused_by(e)
                    .into_error())
                }
            }
        }
        if !self.is_calc_as_const_rad() {
            return Ok(());
        }
        adjust_law_intervals(context, self, &already_processed)
    }

    /// The law-interval half of `SmFilletCorner::CalcCornerVertGeom`, run for a corner
    /// calculated as constant radius: every unprocessed vertex's adjacent
    /// variable-radius solvers narrow their law interval to the vertex's edge
    /// parameter.
    ///
    /// # Errors
    /// [`SolidError::InvalidInput`] for a vertex without rail-end vertex use or a
    /// fillet geometry without solver (upstream dereferences them);
    /// `SM_ERR_NULL_POINTER` for an intersection point without edge parameter
    /// ([`CornerInput::VertexUseWithoutEdgeParameter`]) or a solver without its edge use
    /// ([`SolverFailure::SolverEdgeUseMissing`]); those of the solver store and the
    /// interval arithmetic.
    pub fn adjust_vertex_law_intervals<S: LawIntervalSolvers + ?Sized>(
        &self,
        pseudo: &FilletBrep,
        target: &Brep,
        solvers: &mut S,
        already_processed: &[bool],
    ) -> Result<()> {
        // Get the corner vertex, for determining Start or End.
        let corner_vertex = self.filleted_vertex();

        for (ii, &fv) in self.vertices.iter().enumerate() {
            if already_processed.get(ii).copied().unwrap_or(false) {
                continue; // Would happen with a Mate, for example.
            }

            let fgs = pseudo.vertex_fillet_geoms(fv)?;
            for fg in fgs {
                let fvu = pseudo
                    .vu_at_rail_end(fv, Some(fg), None, None)?
                    .ok_or_else(|| SolidError::invalid_input(OP_VERT_GEOM, NULL_DEREF))?;
                let edge_t = pseudo
                    .fillet_vertexuse(fvu)?
                    .tsect_pnt()
                    .user_doubles
                    .first()
                    .copied()
                    .ok_or_else(|| {
                        corner_input(
                            OP_VERT_GEOM,
                            CornerInput::VertexUseWithoutEdgeParameter,
                            Some(EntityRef::Vertexuse(fvu)),
                            SM_ERR_NULL_POINTER,
                        )
                    })?;

                let solver_id = pseudo
                    .geom(fg)?
                    .solver
                    .ok_or_else(|| SolidError::invalid_input(OP_VERT_GEOM, NULL_DEREF))?;

                // pThisFS->OffsetRadiiCanChange(), SM_CAST_PTR(SmVariableRadiusFS, pThisFS)
                let Some(vrfs) = solvers.variable_radius_mut(solver_id)? else {
                    continue;
                };

                let curr_ivl = vrfs.fillet_law_interval();
                let mut new_ivl = curr_ivl;

                // See which end (the solver's edge uses belong to the filleted B-rep).
                let eu = vrfs
                    .curve_based
                    .solver
                    .edgeuses
                    .first()
                    .copied()
                    .flatten()
                    .ok_or_else(|| {
                        SolidError::blend_at(
                            OP_VERT_GEOM,
                            BlendFailure::Solver(SolverFailure::SolverEdgeUseMissing { index: 0 }),
                            EntityRef::Vertex(fv),
                        )
                    })?;
                let filleted_edge = eu1::edge(target, eu)?
                    .ok_or_else(|| SolidError::invalid_input(OP_VERT_GEOM, NULL_DEREF))?;
                let at_fillet_start = edge::start_vertex(target, filleted_edge)? == corner_vertex;
                let at_fillet_end = edge::end_vertex(target, filleted_edge)? == corner_vertex;

                // A closed fillet edge needs the whole FilletLaw [B679]
                if at_fillet_start && at_fillet_end {
                    break;
                }

                let at_law_start = if vrfs.fillet_law_orientation() {
                    !at_fillet_start
                } else {
                    at_fillet_start
                };

                // See whether this end of this FS should be adjusted: it should not be
                // adjusted if it's interior to the fillet radius law function.
                let edge_map = vrfs.fillet_law().edge_map;
                let law_param = if at_law_start {
                    edge_map.min()
                } else {
                    edge_map.max()
                };
                // The entire EdgeMap is always parameterizated 0 to 1.
                if law_param > EFF_ZERO && law_param < 1.0 - EFF_ZERO {
                    continue;
                }

                // Set sNewIvl to a single point, at the other end, prior to adding new value.
                if at_fillet_start {
                    new_ivl.set_min_max(new_ivl.max(), new_ivl.max())?;
                } else {
                    new_ivl.set_min_max(new_ivl.min(), new_ivl.min())?;
                }

                new_ivl.add_value(edge_t);

                new_ivl = new_ivl.intersect(&curr_ivl)?; // Use the shortest interval.  [B663]

                // Check whether anything changes.
                let curr_law_ivl = vrfs.fillet_law_interval();
                if new_ivl != curr_law_ivl {
                    vrfs.set_fillet_law_interval(new_ivl);
                }
            } // end for each FilletGeom connected to this FilletVertex
        } // end for each FilletVertex

        Ok(())
    }

    /// The start of the fork's `SmFilletNx1Corner::CalcCornerEdgeGeom` (not upstream;
    /// WR-303, tangency-labs/solidcore#841; tangency-labs/smlib `967f7ab`), outside a cliff overflow: see
    /// [`FilletCorner::drop_end_rib`]. Returns whether the rib was deleted for the global
    /// merge.
    ///
    /// # Errors
    /// Those of [`FilletCorner::drop_end_rib`].
    pub fn drop_end_rib_for_global_merge(
        &mut self,
        k: &mut Kernel,
        target: &mut Brep,
        pseudo: &mut FilletBrep,
    ) -> Result<bool> {
        let mut no_open_ends = |_, _, _, _| Ok(());
        Ok(
            self.drop_end_rib(k, target, pseudo, false, false, &mut no_open_ends)?
                == EndRibDrop::GlobalMerge,
        )
    }

    /// The start of the fork's `SmFilletNx1Corner::CalcCornerEdgeGeom` (not upstream;
    /// WR-303, tangency-labs/solidcore#841; tangency-labs/smlib `967f7ab`; in a cliff overflow,
    /// WR-631, tangency-labs/smlib `8ba4667` and `3f22e97`). At a corner of at most three
    /// edges the one corner edge is the end rib, from one rail's end on its side edge to
    /// the other's. When one rail missed its side edge (`SM_FV_NO_INT_RAIL_EU`) because
    /// that edge ends within the fillet's width, there is no end rib: it is deleted and
    /// the caller sets the executive's global merge, which cuts the round off where it
    /// meets the body. Not when the side edge also lies on the fillet's other side
    /// surface: it continues the filleted edge between the fillet's own two surfaces, no
    /// end exists there, and the end rib fails as before.
    ///
    /// In a cliff overflow (`cliff_overflow`, the executive's `m_bCliffOverflow`) a rail
    /// end off the fillet surface (farther than ten times the corner's tolerance), or
    /// found on its side edge's line past the edge's end (off the edge by more than the
    /// tolerance), is a miss too, and its fillet vertex's status becomes
    /// `SM_FV_NO_INT_RAIL_EU`; both rails may miss. A miss that does not run on leaves the
    /// end uncut: `note_open_end` (the executive's `NoteOpenEnd`) takes the filleted
    /// edge's edge use, the corner's vertex and the end face, then the end rib is deleted
    /// ([`EndRibDrop::OpenEnd`]), without the global merge. Both rails missing outside
    /// that case is no global merge either.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing edge use, face, surface or curve (upstream
    /// dereferences them; in a cliff overflow, the end rib's fillet surface), each named by
    /// the link it lacks; [`CornerShape::EndFaceIsBlendFace`] (`SM_ERR`) for an open
    /// end whose end face is a face of the filleted edge; those of the
    /// drops, the surface coincidence test and the deletion.
    #[allow(clippy::too_many_lines)] // one fork routine
    pub fn drop_end_rib(
        &mut self,
        k: &mut Kernel,
        target: &mut Brep,
        pseudo: &mut FilletBrep,
        cliff_overflow: bool,
        tangent_ends: bool,
        note_open_end: &mut dyn FnMut(EdgeuseId, VertexId, FaceId, bool) -> Result<()>,
    ) -> Result<EndRibDrop> {
        const OP: &str = "blend::fillet_corner::p1::drop_end_rib";
        let [end_rib] = self.edges[..] else {
            return Ok(EndRibDrop::Kept);
        };
        let tangent_ends = tangent_ends && !cliff_overflow;
        if !matches!(self.kind, FilletCornerKind::NByOne | FilletCornerKind::Open)
            || pseudo.fillet_edge(end_rib)?.edge_type != FilletEdgeType::FilletXSideFace
        {
            return Ok(EndRibDrop::Kept);
        }
        let no_end = || {
            set_up(
                OP,
                FilletSetUp::EdgeVertices,
                Some(EntityRef::Edge(end_rib)),
                SM_ERR_NULL_POINTER,
            )
        };
        let start_fv = edge::vertex(pseudo.brep(), end_rib)?.ok_or_else(no_end)?;
        let end_fv =
            edge::other_vertex(pseudo.brep(), end_rib, Some(start_fv))?.ok_or_else(no_end)?;
        let missed = |miss: VertexId, other: VertexId| -> Result<bool> {
            Ok(
                pseudo.fillet_vertex(miss)?.status() == FilStatus::NoIntRailEu
                    && pseudo.fillet_vertex(other)?.is_processed(),
            )
        };
        let mut miss_fv = if missed(start_fv, end_fv)? {
            Some(start_fv)
        } else if missed(end_fv, start_fv)? {
            Some(end_fv)
        } else {
            None
        };
        // The fork's (8ba4667, 3f22e97): in a cliff overflow a rail can miss its side edge
        // with the intersection clamped to the side edge's far vertex, off the fillet, or
        // found on the side edge's line past its end: that is a miss too; and both rails
        // can miss.
        let mut misses = [false, false];
        if cliff_overflow {
            misses = [
                pseudo.fillet_vertex(start_fv)?.status() == FilStatus::NoIntRailEu,
                pseudo.fillet_vertex(end_fv)?.status() == FilStatus::NoIntRailEu,
            ];
            let rib_eu = eu1::primary_edgeuse(pseudo.brep(), end_rib)?.ok_or_else(|| {
                set_up(
                    OP,
                    FilletSetUp::PrimaryEdgeUse,
                    Some(EntityRef::Edge(end_rib)),
                    SM_ERR_NULL_POINTER,
                )
            })?;
            let rib_geom = pseudo
                .fillet_edgeuse(rib_eu)?
                .fillet_geom()
                .ok_or_else(|| {
                    set_up(
                        OP,
                        FilletSetUp::EdgeUseGeom,
                        Some(EntityRef::Edgeuse(rib_eu)),
                        SM_ERR_NULL_POINTER,
                    )
                })?;
            let fillet_surface = pseudo
                .geom(rib_geom)?
                .fillet_surface(None)?
                .cloned()
                .ok_or_else(|| no_fillet_surface(OP, rib_geom, end_rib))?;
            let domain = fillet_surface.natural_uv_domain_with_nurb(k)?;
            for (miss, fv) in misses.iter_mut().zip([start_fv, end_fv]) {
                if *miss || !pseudo.fillet_vertex(fv)?.is_processed() {
                    continue;
                }
                let point = pseudo.vertex_point(fv)?;
                let dropped = fillet_surface.drop_point::<NoObject>(
                    k,
                    point,
                    &domain,
                    &DropPointOptions::default(),
                )?;
                let mut off = !dropped.success || dropped.gap > 10.0 * self.approx_tol_3d;
                // The rail's end found on the side edge's line continued past the edge's
                // end (SmFilletSolver::RailEdgeuseIntersect continues a straight side
                // edge): the rail misses the side edge itself, however close past the end.
                let record = pseudo.fillet_vertex(fv)?;
                if !off && record.point_class() == PointClassType::Edgeuse {
                    let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
                        return Err(set_up(
                            OP,
                            FilletSetUp::PointClassEdgeUse,
                            Some(EntityRef::Vertex(fv)),
                            SM_ERR_NULL_POINTER,
                        ));
                    };
                    let side_edge = eu1::edge(target, side_eu)?.ok_or_else(|| {
                        SolidError::blend_at(
                            OP,
                            BlendFailure::EdgeUseWithoutEdge,
                            EntityRef::Edgeuse(side_eu),
                        )
                    })?;
                    let curve = edge::curve(target, side_edge)?.ok_or_else(|| {
                        SolidError::blend_at(
                            OP,
                            BlendFailure::EdgeWithoutCurve,
                            EntityRef::Edge(side_edge),
                        )
                    })?;
                    let on_side = curve.drop_point(
                        k,
                        &edge::interval(target, side_edge)?,
                        point,
                        None,
                        BIG_DOUBLE,
                        None,
                        SolverOperation::Minimize,
                    )?;
                    off = !on_side.success || on_side.distance > self.approx_tol_3d;
                }
                if off {
                    *miss = true;
                    // its rail is not trimmed there
                    pseudo
                        .fillet_vertex_mut(fv)?
                        .set_status(FilStatus::NoIntRailEu);
                }
            }
            match misses {
                [true, _] => miss_fv = Some(start_fv),
                [false, true] => miss_fv = Some(end_fv),
                [false, false] => {}
            }
        }
        let both_miss = cliff_overflow && misses == [true, true];
        let Some(miss_fv) = miss_fv else {
            return Ok(EndRibDrop::Kept);
        };
        let fv = pseudo.fillet_vertex(miss_fv)?;
        let Some(EntityRef::Edgeuse(side_eu)) = fv.point_class_object() else {
            return Ok(EndRibDrop::Kept);
        };
        if fv.point_class() != PointClassType::Edgeuse {
            return Ok(EndRibDrop::Kept);
        }

        // The side edge the rail missed, and the fillet's side face it does not bound.
        let fil_eu = self
            .solver_eus
            .as_ref()
            .and_then(|eus| eus.first().copied())
            .ok_or_else(|| {
                corner_input(
                    OP,
                    CornerInput::FilletedEdgeUsesNotGiven { kind: self.kind },
                    None,
                    SM_ERR_NULL_POINTER,
                )
            })?;
        let radial = |eu| -> Result<EdgeuseId> {
            eu1::radial(target, eu)?.ok_or_else(|| {
                set_up(
                    OP,
                    FilletSetUp::RadialEdgeUse,
                    Some(EntityRef::Edgeuse(eu)),
                    SM_ERR_NULL_POINTER,
                )
            })
        };
        let face_of = |eu| -> Result<FaceId> {
            eu1::face(target, eu)?.ok_or_else(|| {
                Failure::new(OP, BlendFailure::Solver(SolverFailure::EdgeUseWithoutFace))
                    .at(EntityRef::Edgeuse(eu))
                    .into_error()
            })
        };
        let side_faces = [face_of(side_eu)?, face_of(radial(side_eu)?)?];
        let fil_faces = [face_of(fil_eu)?, face_of(radial(fil_eu)?)?];
        let mut other_face = face_of(fil_eu)?;
        if side_faces.contains(&other_face) {
            other_face = face_of(radial(fil_eu)?)?;
        }
        let surface = crate::topology::face::p2::surface(target, other_face)?
            .ok_or_else(|| no_surface(OP, other_face))?
            .clone_for_evaluation()?;
        let side_edge = eu1::edge(target, side_eu)?.ok_or_else(|| {
            SolidError::blend_at(
                OP,
                BlendFailure::EdgeUseWithoutEdge,
                EntityRef::Edgeuse(side_eu),
            )
        })?;
        let curve = edge::curve(target, side_edge)?
            .ok_or_else(|| {
                SolidError::blend_at(
                    OP,
                    BlendFailure::EdgeWithoutCurve,
                    EntityRef::Edge(side_edge),
                )
            })?
            .clone_for_evaluation()?;
        let interval = edge::interval(target, side_edge)?;
        // the face's own surface: its trimmed-surface services come from the B-rep
        let mut services = BrepFaceServices::with_caches(target, FaceCaches::new());
        let runs_on = surface
            .simple_coincidence_checker_with_context(
                k,
                &surface.natural_uv_domain_with_nurb(k)?,
                &curve,
                &interval,
                self.approx_tol_3d,
                false,
                [
                    Some(CacheObject::Curve(side_edge)),
                    Some(CacheObject::Surface(other_face)),
                ],
                None,
                &mut services,
            )?
            .is_some();
        if runs_on {
            return Ok(EndRibDrop::Kept);
        }
        // Not upstream (WR-674, tangency-labs/solidcore#2176): the side edge the rail missed continues the filleted
        // edge tangentially across the vertex and reaches past the fillet's width there (the
        // straight side of a plate's outline running on from a rounded corner arc): the rail
        // runs alongside it and never meets it, and no face of the body ends the round. The
        // round ends at its section through the vertex: the end is left open, noted for the
        // subtraction, which cuts the round there by the plane normal to the filleted edge.
        if tangent_ends {
            let vertex = self
                .vertex
                .ok_or_else(|| set_up(OP, FilletSetUp::CornerVertex, None, SM_ERR_NULL_POINTER))?;
            if self.runs_on_past_fillet(k, target, pseudo, fil_eu, side_edge, vertex, miss_fv)? {
                note_open_end(fil_eu, vertex, other_face, true)?;
                pseudo.delete_wire_fillet_edge(k, end_rib)?;
                self.edges.clear();
                return Ok(EndRibDrop::OpenEnd);
            }
        }
        if cliff_overflow {
            // The end face: the side edge's face that is neither of the fillet's side faces.
            let [first, second] = side_faces;
            let end_face = if first == other_face || fil_faces.contains(&first) {
                second
            } else {
                first
            };
            if fil_faces.contains(&end_face) {
                return Err(shape_not_built(OP, CornerShape::EndFaceIsBlendFace));
            }
            let vertex = self
                .vertex
                .ok_or_else(|| set_up(OP, FilletSetUp::CornerVertex, None, SM_ERR_NULL_POINTER))?;
            note_open_end(fil_eu, vertex, end_face, false)?;
            pseudo.delete_wire_fillet_edge(k, end_rib)?;
            self.edges.clear();
            return Ok(EndRibDrop::OpenEnd);
        }
        if both_miss {
            return Ok(EndRibDrop::Kept);
        }
        pseudo.delete_wire_fillet_edge(k, end_rib)?;
        self.edges.clear();
        Ok(EndRibDrop::GlobalMerge)
    }

    /// Whether the side edge `side_edge` the rail of `miss_fv` missed at the corner's
    /// vertex `vertex` continues the filleted edge (of `fil_eu`) tangentially there, within
    /// the corner's tangency tolerance, and reaches past the fillet's width: its other vertex
    /// lies farther from `vertex` than the other rail's end, and it is straight (WR-674). A side edge that ends within the
    /// fillet's width or bends away (WR-303's short arc, past which the round runs onto
    /// another face) is left to the global merge.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing edge ([`BlendFailure::EdgeUseWithoutEdge`]),
    /// other corner vertex ([`CornerInput::NoOtherCornerVertex`]), side edge end
    /// ([`CornerInput::EdgeWithoutVertex`]) or curve ([`BlendFailure::EdgeWithoutCurve`]);
    /// those of the tangent test.
    #[allow(clippy::too_many_arguments)]
    fn runs_on_past_fillet(
        &self,
        k: &Kernel,
        target: &Brep,
        pseudo: &FilletBrep,
        fil_eu: EdgeuseId,
        side_edge: EdgeId,
        vertex: VertexId,
        miss_fv: VertexId,
    ) -> Result<bool> {
        const OP: &str = "blend::fillet_corner::p1::runs_on_past_fillet";
        let fil_edge = eu1::edge(target, fil_eu)?.ok_or_else(|| {
            SolidError::blend_at(
                OP,
                BlendFailure::EdgeUseWithoutEdge,
                EntityRef::Edgeuse(fil_eu),
            )
        })?;
        let tol_deg = rad_to_deg(self.tangency_tol_radians);
        let (g1, _) = test_g1_continuity(
            k,
            target,
            Some(vertex),
            Some(fil_edge),
            Some(side_edge),
            tol_deg,
        )?;
        if !g1 {
            return Ok(false);
        }
        let other_fv = self
            .vertices
            .iter()
            .copied()
            .find(|&v| v != miss_fv)
            .ok_or_else(|| {
                corner_input(
                    OP,
                    CornerInput::NoOtherCornerVertex,
                    None,
                    SM_ERR_NULL_POINTER,
                )
            })?;
        let at = vertex::point(target, vertex)?;
        let width = pseudo.vertex_point(other_fv)?.distance(at);
        let far = edge::other_vertex(target, side_edge, Some(vertex))?.ok_or_else(|| {
            corner_input(
                OP,
                CornerInput::EdgeWithoutVertex,
                Some(EntityRef::Edge(side_edge)),
                SM_ERR_NULL_POINTER,
            )
        })?;
        let far = vertex::point(target, far)?;
        let length = far.distance(at);
        if length <= width {
            return Ok(false);
        }
        // straight: the side edge runs on along the filleted edge's tangent line (a curved
        // continuation bends away from the round, which runs on past it onto the faces
        // beyond: WR-303's)
        let curve = edge::curve(target, side_edge)?.ok_or_else(|| {
            SolidError::blend_at(
                OP,
                BlendFailure::EdgeWithoutCurve,
                EntityRef::Edge(side_edge),
            )
        })?;
        let interval = edge::interval(target, side_edge)?;
        let chord = (far - at) * (1.0 / length);
        for i in 1..8 {
            let p = curve.evaluate_point(k, interval.evaluate(f64::from(i) / 8.0))?;
            let d = p - at;
            if (d - chord * d.dot(chord)).length() > self.approx_tol_3d {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `CalcCornerEdgeGeom`: `SmFilletEdge::CalcCornerEdgeGeom` on every corner fillet edge
    /// (not the rails). A failed edge is deleted when the executive does a global merge and
    /// the edge is a fillet-side-face edge, else `SM_ERR`; an edge to be squeezed is squeezed
    /// ([`FilletCorner::squeeze_edge`]); every other edge takes its curve's natural interval
    /// and becomes processed (a cubic rail-rail interpolation keeps its status). The slots
    /// the deletions leave are compressed at the end.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`]: those of the edge calculations; those of the deletion of
    /// a failed edge (`SmBrep::DeleteEdge` on the pseudo-B-rep);
    /// [`CornerPatchMiss::EdgeGeometryNotCalculated`] (`SM_ERR`, the calculator's error
    /// kept as the cause) for a failed edge the merge cannot absorb;
    /// [`CornerInput::EdgeWithoutCurve`] (`SM_ERR_NULL_POINTER`) for a processed edge
    /// without curve; those of the squeeze.
    pub fn calc_corner_edge_geom(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.place_run_into_end_face(env.target, env.pseudo)?;
        if self.drop_end_rib_for_global_merge(env.k, env.target, env.pseudo)? {
            env.exec.do_global_merge = true;
        }
        self.calc_corner_edge_geom_with(
            env,
            |env, corner, edge| {
                let mut local_error = std::mem::take(&mut env.exec.error);
                let res = env.pseudo.calc_corner_edge_geom_with_error_info(
                    env.k,
                    edge,
                    CornerLookup::of_corner(env.corner, corner, env.exec),
                    env.solvers,
                    env.target,
                    Some(&mut local_error),
                );
                env.exec.error = local_error;
                res
            },
            |env| env.exec.do_global_merge,
            |env| &mut *env.pseudo,
            |env, edge| env.pseudo.delete_wire_fillet_edge(env.k, edge),
        )
    }

    /// Calculate corner edges through live operations, preserving native slot,
    /// squeeze, deletion and status-update order.
    ///
    /// # Errors
    /// Actual calculator failures or the existing squeeze/deletion dependencies.
    pub fn calc_corner_edge_geom_with<C>(
        &mut self,
        context: &mut C,
        mut calculate: impl FnMut(&mut C, &Self, EdgeId) -> Result<()>,
        global_merge: impl Fn(&C) -> bool,
        mut pseudo: impl for<'p> FnMut(&'p mut C) -> &'p mut FilletBrep,
        mut delete_edge: impl FnMut(&mut C, EdgeId) -> Result<()>,
    ) -> Result<()> {
        // for every filletEdge (not a rail) ordered around this corner
        // (not upstream: first the rib's pieces past the end face's corner, whose ends are both
        // placed: a piece that fails fails the corner)
        for foot in self.foot_ribs.clone() {
            if let Err(cause) = calculate(context, self, foot) {
                if cause.is_unported_or_cancelled() {
                    return Err(cause);
                }
                return Err(Failure::new(
                    OP_EDGE_GEOM,
                    BlendFailure::CornerPatchNotMade(CornerPatchMiss::EdgeGeometryNotCalculated),
                )
                .caused_by(cause)
                .into_error());
            }
            let ivl = pseudo(context)
                .brep()
                .edge(foot)?
                .curve
                .as_ref()
                .map(Curve::natural_interval)
                .ok_or_else(|| no_curve(OP_EDGE_GEOM, foot, SM_ERR_NULL_POINTER))?;
            edge::set_interval(pseudo(context).brep_mut(), foot, &ivl)?;
            pseudo(context)
                .fillet_edge_mut(foot)?
                .set_status(FilStatus::Processed);
        }
        let mut slots: Vec<Option<EdgeId>> = self.edges.iter().copied().map(Some).collect();
        for ii in 0..slots.len() {
            // skip deleted edges (possibly from degenerate corners)
            let Some(curr_edge) = slots.get(ii).copied().flatten() else {
                continue;
            };

            // Branch on SmFilletEdge->m_eType to pass call to
            // the appropriate edgeBuilding function
            let calc = calculate(context, self, curr_edge);
            if let Err(e) = &calc {
                if matches!(
                    e,
                    SolidError::Unported { .. }
                        | SolidError::Cancelled { .. }
                        | SolidError::OutOfFuel { .. }
                ) || e.is_not_certified()
                {
                    return calc;
                }
            }
            if let Err(cause) = calc {
                // CalcCornerEdgeGeom() failed

                // Error out if m_bDoGlobalMerge is FALSE or the type of edge is not
                // qualify for global merge afterwards (the calculator's error is kept as
                // the cause, #13790).
                // Not upstream: the end ribs of the mitre that ends on its end face are its
                // construction (each round ends on that face along its rib, from the crease's
                // end): a rib that fails fails the corner, whatever another corner asked of
                // the global merge, which would cut the round by the body instead. So does an
                // edge of a cap that stops at the end face's corner: without it the rib's piece
                // past the corner would be left on its own in the round's boundary.
                if !global_merge(context)
                    || self.end_face_mitre.is_some()
                    || !self.foot_ribs.is_empty()
                    || pseudo(context).fillet_edge(curr_edge)?.edge_type
                        != FilletEdgeType::FilletXSideFace
                {
                    return Err(Failure::new(
                        OP_EDGE_GEOM,
                        BlendFailure::CornerPatchNotMade(
                            CornerPatchMiss::EdgeGeometryNotCalculated,
                        ),
                    )
                    .caused_by(cause)
                    .into_error());
                }
                // pCurrEdge->GetBrep()->DeleteEdge(pCurrEdge): the pseudo-B-rep's
                delete_edge(context, curr_edge)?;
                if let Some(slot) = slots.get_mut(ii) {
                    *slot = None;
                }
            } else {
                // pCurrEdge->CalcCornerEdgeGeom() succeeded
                if pseudo(context).fillet_edge(curr_edge)?.status == FilStatus::ToBeSqueezed {
                    // squeeze and delete it
                    self.edges = slots.iter().copied().flatten().collect();
                    self.squeeze_edge(pseudo(context), curr_edge)?;
                    for slot in &mut slots {
                        if slot.is_some_and(|e| !self.edges.contains(&e)) {
                            *slot = None;
                        }
                    }
                    continue;
                }

                // set currEdge->Interval = currEdge->Curve->NaturalInterval
                let ivl = pseudo(context)
                    .brep()
                    .edge(curr_edge)?
                    .curve
                    .as_ref()
                    .map(Curve::natural_interval)
                    .ok_or_else(|| no_curve(OP_EDGE_GEOM, curr_edge, SM_ERR_NULL_POINTER))?;
                edge::set_interval(pseudo(context).brep_mut(), curr_edge, &ivl)?;

                // increment status to SM_FIL_PROCESSED for all but
                // SM_FE_CUBIC_RAIL_RAIL_INTERPOLATE cases
                let fe = pseudo(context).fillet_edge_mut(curr_edge)?;
                if fe.status != FilStatus::CubicRailRailInterpolate {
                    fe.set_status(FilStatus::Processed);
                }
            } // end pCurrEdge->CalcCornerEdgeGeom() succeeded branch
        } // end iter every filletCorner->Edge (not rails)

        // remove all NULL entries from m_vEdges and m_vVertices
        self.edges = slots.into_iter().flatten().collect();

        // all done
        Ok(())
    }

    /// Whether every corner vertex is processed and within the corner tolerance.
    /// This is the read-only prefix of `CheckAndFixDegeneracy`, before topology edits.
    ///
    /// # Errors
    /// Actual pseudo-vertex record or point lookup failures.
    pub fn vertices_are_degenerate(
        &self,
        pseudo: &FilletBrep,
        corner_point: Point3,
    ) -> Result<bool> {
        // for every corner filletVertex
        for &fv in &self.vertices {
            // low work - corners with unprocessed vertices are not degenerate
            if !pseudo.fillet_vertex(fv)?.is_processed() {
                return Ok(false);
            }

            // get corner filletVertex point
            let pnt = pseudo.vertex_point(fv)?;

            // when filletVertex point is more than tolerance from origVertex point
            if pnt.distance(corner_point) > self.approx_tol_3d {
                // the corner is not degenerat
                return Ok(false);
            }
        } // end iter all corner filletVertices

        Ok(true)
    }

    /// Not upstream (#44221): which of the two rail ends of an End lies on the filleted vertex
    /// (`corner_point`), where the other is the same end of the round although it is past the
    /// corner's tolerance: the faces turn tangent there, and the ball touches both between the
    /// two. The offsets are within [`TOUCHING_FACES_GAP`] of each other at nine places on the
    /// way, and proved within the corner's tolerance over all of it ([`proved_trim_gap`]).
    ///
    /// Faces that a sketch's rounding leaves 1e-5 radians off tangent cross twice beside the
    /// vertex, and the ball that touches both sits at either crossing: one rail's end was the
    /// vertex and the other's 1e-4 mm along the end face, with no round between them to cut.
    ///
    /// # Errors
    /// Those of the topology lookups; a cancelled or unported evaluation's.
    fn end_at_touch<'s>(
        &self,
        k: &Kernel,
        pseudo: &FilletBrep,
        corner_point: Point3,
        solver: &impl Fn(FilletSolverId) -> Result<&'s FilletSolver>,
    ) -> Result<Option<usize>> {
        let (FilletCornerKind::NByOne, &[one, other]) = (self.kind, self.vertices.as_slice())
        else {
            return Ok(None);
        };
        let mut ends = [[Point2::ZERO; 2]; 2];
        let mut slots = None;
        for (fv, end) in [one, other].into_iter().zip(&mut ends) {
            if !pseudo.fillet_vertex(fv)?.is_processed() {
                return Ok(None);
            }
            // the rail's own end: its intersection point has the place on both faces
            let mut rail_ends = Vec::new();
            for vu in vertex::vertexuses(pseudo.brep(), fv)? {
                let Some(eu) = eu1::vertexuse_edgeuse(pseudo.brep(), vu)? else {
                    continue;
                };
                let Some(rail) = eu1::edge(pseudo.brep(), eu)? else {
                    continue;
                };
                let Some(geom) = pseudo.fillet_edgeuse(eu)?.fillet_geom else {
                    continue;
                };
                if self.edges.contains(&rail) {
                    continue;
                }
                if let Some(id) = pseudo.geom(geom)?.solver {
                    rail_ends.push((vu, id));
                }
            }
            let &[(vu, id)] = rail_ends.as_slice() else {
                return Ok(None);
            };
            if slots.is_some_and(|known| known != id) {
                return Ok(None);
            }
            slots = Some(id);
            let point = pseudo.fillet_vertexuse(vu)?.tsect_pnt();
            *end = [
                point.uv_pos(SrfIndex::First),
                point.uv_pos(SrfIndex::Second),
            ];
        }
        let Some(id) = slots else {
            return Ok(None);
        };
        let base = solver(id)?;
        let (Some(first), Some(second)) = (base.surface(0)?, base.surface(1)?) else {
            return Ok(None);
        };
        let between = pseudo
            .vertex_point(one)?
            .distance(pseudo.vertex_point(other)?);
        if between > TOUCHING_ENDS_APART * self.approx_tol_3d {
            return Ok(None);
        }
        let offsets = [&first.surface, &second.surface];
        let [one_uv, other_uv] = ends;
        for i in 0..=8 {
            let t = f64::from(i) / 8.0;
            let mut at = [Point3::ZERO; 2];
            let mut normals = [Vec3::ZERO; 2];
            for (((offset, a), b), (at, normal)) in offsets
                .into_iter()
                .zip(one_uv)
                .zip(other_uv)
                .zip(at.iter_mut().zip(&mut normals))
            {
                let uv = a + (b - a) * t;
                let evaluated = offset.surface.evaluate_point(k, uv).and_then(|p| {
                    Ok((
                        p,
                        offset
                            .surface
                            .evaluate_normal(k, uv, Side::Left, Side::Left)?,
                    ))
                });
                match evaluated {
                    Ok((p, n)) => (*at, *normal) = (p, n),
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                }
            }
            let [p0, p1] = at;
            let [n0, n1] = normals;
            // the gap is what lies across the offsets: along them the two places are only as near
            // as the faces' parametrizations run alike
            let apart = p1 - p0;
            if apart.dot(n0).abs() > TOUCHING_FACES_GAP
                || apart.length() > self.approx_tol_3d
                || n0.cross(n1).length() > crate::geom::tol::ANG_TOL_DEG * (PI / 180.0)
            {
                return Ok(None);
            }
        }
        // between the samples: each offset is proved within half the tolerance of one straight run,
        // so the two are within the tolerance of each other all the way
        let from = first.surface.surface.evaluate_point(k, one_uv[0])?;
        let to = first.surface.surface.evaluate_point(k, other_uv[0])?;
        let run = Curve::from(BSplineCurve::create_line_segment(3, from, to)?);
        for ((offset, a), b) in offsets.into_iter().zip(one_uv).zip(other_uv) {
            let way = BSplineCurve::create_line_segment(
                2,
                Point3::new(a.x, a.y, 0.0),
                Point3::new(b.x, b.y, 0.0),
            )?;
            let proved = proved_trim_gap(
                k,
                &Surface::from(offset.surface.clone()),
                &Curve::from(way),
                &run,
                run.natural_interval(),
                0.5 * self.approx_tol_3d,
            )?;
            if proved.is_none() {
                return Ok(None);
            }
        }
        for (i, fv) in [one, other].into_iter().enumerate() {
            if pseudo.vertex_point(fv)?.distance(corner_point) <= self.approx_tol_3d {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// `CheckAndFixDegeneracy`: a corner whose processed fillet vertices all lie within
    /// the corner's approximation tolerance of the filleted vertex is degenerate: its
    /// corner edges are deleted (and dropped from the executive's topology edges), its
    /// fillet vertices are merged into the first one (their vertex uses move there, with
    /// their intersection points marked singular), which is classified onto the filleted
    /// vertex and gets its UV positions on each rail's face from that vertex's vertex uses.
    /// Returns whether the corner was degenerate (`m_bDegenerate` is set then).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without filleted vertex, without a first fillet vertex,
    /// for a fillet vertex use without edge use or edge, a fillet geometry without solver
    /// (or a solver id past `solvers`) and an original vertex use without face use
    /// (upstream dereferences them); `SM_ERR_NULL_POINTER` for a rail without original
    /// face or a rail edge use without fillet geometry; those of the UV projections, the
    /// rail-index lookup and the deletions.
    pub fn check_and_fix_degeneracy(
        &mut self,
        env: &mut CornerEnv<'_>,
        solvers: &[FilletSolver],
    ) -> Result<bool> {
        let CornerEnv {
            k,
            target,
            pseudo,
            exec,
            ..
        } = env;
        self.check_and_fix_degeneracy_with(
            k,
            target,
            pseudo,
            |e| exec.remove_from_topo_edges(e),
            |id| {
                solvers.get(id.0 as usize).ok_or_else(|| {
                    SolidError::invalid_input(OP_DEGENERACY, "solver id past the list")
                })
            },
        )
    }

    /// [`Self::check_and_fix_degeneracy`] over the caller's executive state: `remove_topo_edge`
    /// is `m_pExecutive->RemoveFromTopoEdges` of a deleted corner edge, `solver` resolves a
    /// fillet geometry's solver (`GetFilletSolver()`).
    ///
    /// # Errors
    /// As [`Self::check_and_fix_degeneracy`], with `solver`'s resolution failures.
    pub fn check_and_fix_degeneracy_with<'s>(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        pseudo: &mut FilletBrep,
        mut remove_topo_edge: impl FnMut(EdgeId),
        solver: impl Fn(FilletSolverId) -> Result<&'s FilletSolver>,
    ) -> Result<bool> {
        let null = || SolidError::invalid_input(OP_DEGENERACY, NULL_DEREF);
        // get original vertex point location
        let corner_vertex = self.vertex.ok_or_else(null)?;
        let corner_pnt = target.vertex(corner_vertex)?.point;

        let mut one_touching_end = false;
        if !self.vertices_are_degenerate(pseudo, corner_pnt)? {
            let Some(at_corner) = self.end_at_touch(k, pseudo, corner_pnt, &solver)? else {
                return Ok(false);
            };
            one_touching_end = true;
            // the end on the vertex is the one kept below
            if at_corner == 1 {
                self.vertices.reverse();
            }
        }

        // arrive here when all corner filletVertices are within tolerance
        // of origVertex point

        // delete all corner edges (not rails)
        let feet = std::mem::take(&mut self.foot_ribs);
        self.foot_ends.clear();
        for e in std::mem::take(&mut self.edges).into_iter().chain(feet) {
            pseudo.remove_edge(e);
            remove_topo_edge(e);
            pseudo.delete_fillet_edge(e)?;
        }

        // Combine all vertices into the 1st corner FilletVertex

        // get the 1st corner FilletVertex
        let fv0 = *self.vertices.first().ok_or_else(null)?;

        // for every corner FilletVertex except the first
        for fv in self.vertices.iter().skip(1).copied().collect::<Vec<_>>() {
            // move every cornerVertex->Vertexuse to 1st FilletVertex
            for vu in vertex::vertexuses(pseudo.brep(), fv)? {
                // move vertexuse to 1st FilletVertex
                move_vertexuse(pseudo, vu, fv, fv0)?;

                // set associated TsectPnt type to SM_IP_SINGULARITY (not where the offsets are
                // a hair off touching: the trace has to run to such an end, not from it)
                if !one_touching_end {
                    pseudo.fillet_vertexuse_mut(vu)?.tsect_pnt_mut().point_type =
                        IntersectionPointType::Singularity;
                }
            }

            // delete the FilletVertex
            pseudo.delete_fillet_vertex(fv)?;
        } // end iter every corner filletVertex but the 1st

        // set m_vVertices to a list of 1 filletVertex
        self.vertices = vec![fv0];

        // set the filletVertex to classify to the orig Vertex
        {
            let rec = pseudo.fillet_vertex_mut(fv0)?;
            rec.set_point_class(
                PointClassType::Vertex,
                Some(EntityRef::Vertex(corner_vertex)),
            );
            rec.set_fillet_vertex_type(FilletVertexType::OnVertex);
        }

        // get vertexuses for both origVertex and the remaining corner filletVertex
        let orig_vus = vertex::vertexuses(target, corner_vertex)?;
        let pinch = self.pinch
            || (self.kind == FilletCornerKind::NByTwo
                && self.all_eus.as_ref().is_some_and(|all| all.len() == 2));
        let fil_vus = vertex::vertexuses(pseudo.brep(), fv0)?;

        // for every corner FilletVertex->Vertexuse - set its TsectPnt->UVPoint position
        for fil_vu in fil_vus {
            // filletVertexuse locals: TsectPnt, rail->face, railIndex
            let fil_eu = eu1::vertexuse_edgeuse(pseudo.brep(), fil_vu)?.ok_or_else(null)?;
            let rail = eu1::edge(pseudo.brep(), fil_eu)?.ok_or_else(null)?;
            let face = pseudo
                .fillet_edge(rail)?
                .orig_face
                .ok_or_else(|| no_original_face(OP_DEGENERACY, rail))?;
            let fg = pseudo
                .fillet_edgeuse(fil_eu)?
                .fillet_geom
                .ok_or_else(|| no_fillet_geom(OP_DEGENERACY, fil_eu, SM_ERR_NULL_POINTER))?;
            let solver_id = pseudo.geom(fg)?.solver.ok_or_else(null)?;
            let fil_solver = solver(solver_id)?;
            // Not upstream (#16948): a round that rides an edge up to the vertex has its position
            // on both sides from its corner (`make_degenerate_corner_topology`): its rail's face
            // is the one beyond the edge, whose parameters are neither side's
            if crate::blend::ride_to_point::fades_out_at(fil_solver, corner_vertex) {
                continue;
            }
            let rail_index = fil_solver.find_index_of_rail_on_face(target, Some(face))?;
            let fil_edge = match fil_solver.edgeuse(0)? {
                Some(eu) => eu1::edge(target, eu)?,
                None => None,
            };

            // when filletVertexuse->Rail->Face == origVertexuse->Face
            if let Some(vu) = vertexuse_of_edge_on_face(target, &orig_vus, face, fil_edge)? {
                // refine the filletVertex->TsectPnt->UVpoint position (upstream does not
                // check the projection's status and writes sUV's SM_UNDEF_DOUBLE members;
                // as the fork 66b02de, only a computed point refines the position)
                let uv = ignored(
                    vertexuse::compute_uv_point(k, target, vu, true).map(Some),
                    None,
                )?;
                let srf = if rail_index == 0 {
                    SrfIndex::First
                } else {
                    SrfIndex::Second
                };
                if let Some(uv) = uv {
                    *pseudo
                        .fillet_vertexuse_mut(fil_vu)?
                        .tsect_pnt_mut()
                        .uv_pos_mut(srf) = uv;
                }
            }

            // Not upstream (#16654): two blends meeting alone at the vertex, their faces
            // tangent there (`FilletCorner::create`'s Turn of two edges), shrink to it:
            // their section there is the vertex on both faces, so the position on the
            // other rail's face is the vertex's too (not left unset).
            if pinch || one_touching_end {
                // Not upstream (#31367): every rail end of a pinch is the merged point, the
                // first corner vertex's own too (the upstream loop above marks only those
                // it moves): which side's vertex is first is the ring's order, and a trace
                // ending at an unmarked one runs past the pinch (`c3_trace_start`).
                if pinch {
                    pseudo
                        .fillet_vertexuse_mut(fil_vu)?
                        .tsect_pnt_mut()
                        .point_type = IntersectionPointType::Singularity;
                }
                let other_srf = if rail_index == 0 {
                    SrfIndex::Second
                } else {
                    SrfIndex::First
                };
                let fil_edge = fil_edge.ok_or_else(null)?;
                let other_face = edge::faces(target, fil_edge, None)?
                    .into_iter()
                    .find(|&f| f != face);
                let other_vu = match other_face {
                    Some(other) => {
                        vertexuse_of_edge_on_face(target, &orig_vus, other, Some(fil_edge))?
                    }
                    None => None,
                };
                if let Some(vu) = other_vu {
                    let uv = ignored(
                        vertexuse::compute_uv_point(k, target, vu, true).map(Some),
                        None,
                    )?;
                    if let Some(uv) = uv {
                        *pseudo
                            .fillet_vertexuse_mut(fil_vu)?
                            .tsect_pnt_mut()
                            .uv_pos_mut(other_srf) = uv;
                    }
                }
            }
        } // end iter every corner FilletVertex->Vertexuse updating UVPoint values

        // inform the public - corner is degenerate
        self.degenerate = true;
        Ok(true)
    }

    /// `CreateEndPatch`: for the first corner fillet edge of type `SM_FE_FILLET_X_SIDE_FACE`,
    /// a copy (with analytics) of its original face's extended surface, or of the face's
    /// surface, is added to `m_vSurfaces` and the corner face is built (`MakeFaceBrep`; a
    /// failure there is noted as a vertex-problem fillet error, `NoteFilletError`).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for such an edge without original face;
    /// [`SolidError::InvalidInput`] for a face without surface or a `MakeFaceBrep` null
    /// dereference; `SM_ERR` after noting a vertex-problem fillet error when `MakeFaceBrep`
    /// fails; those of the copy.
    pub fn create_end_patch(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        // Not upstream (#10876): a cap across the cliff's tangent seam is two faces
        if let Some(cap) = self.seam_cap {
            let mut surfaces = Vec::with_capacity(2);
            for face in [cap.end_face, cap.wall] {
                surfaces.push(match self.extended_surface(env.exec, face) {
                    Some(s) => s.clone(),
                    None => env
                        .target
                        .face(face)?
                        .surface
                        .clone()
                        .ok_or_else(|| SolidError::invalid_input(OP_END_PATCH, NULL_DEREF))?,
                });
            }
            let [end_surface, wall_surface] = surfaces.as_slice() else {
                return Err(SolidError::invalid_input(OP_END_PATCH, NULL_DEREF));
            };
            let (end_surface, wall_surface) = (end_surface.clone(), wall_surface.clone());
            let made = env
                .with_patch_env(|env| self.make_seam_cap_faces(env, &end_surface, &wall_surface));
            return match made {
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(e @ SolidError::InvalidInput { .. }) => Err(e),
                Err(e) => {
                    // as a failed MakeFaceBrep() below: noted as a vertex-problem corner error
                    env.exec.error.note_corner_error(
                        FilletErrorType::VertexProblem,
                        self.corner_type(),
                        FilStatus::Failure,
                        Some(self.kind.name()),
                        self.filleted_vertex()
                            .map(ExecutiveErrorObject::TargetVertex),
                        [None, None],
                        [None, None],
                        Some("Fillet Corner Error: Corner End Face Creation Error"),
                    );
                    Err(end_face_not_made(e))
                }
                Ok(()) => Ok(()),
            };
        }
        // for every filletCorner->FilletEdge
        for curr_edge in self.edges.clone() {
            // skip non SM_FE_FILLET_X_SIDE_FACE FilletEdges
            let fe = env.pseudo.fillet_edge(curr_edge)?;
            if fe.edge_type != FilletEdgeType::FilletXSideFace {
                continue;
            }

            // Get FilletEdge->OriginalFace->ExtendedSurface or Surface when needed
            let face = fe
                .orig_face
                .ok_or_else(|| no_original_face(OP_END_PATCH, curr_edge))?;
            let surface = match self.extended_surface(env.exec, face) {
                Some(s) => s.clone(),
                None => env
                    .target
                    .face(face)?
                    .surface
                    .clone()
                    .ok_or_else(|| SolidError::invalid_input(OP_END_PATCH, NULL_DEREF))?,
            };

            // Add a copy of this surface to the FilletCorner->m_vSurfaces array
            // Copy pSurface, when possible as an analytic surface
            let analytic = analytic_surface_of_face(env.target, face)?;
            let boundary = edge_curves(env.pseudo.brep(), &self.edges)?;
            let copy = surface.copy_and_add_analytics(env.k)?;
            let on_face =
                end_patch_surface(env.k, analytic, copy.clone(), &boundary, self.approx_tol_3d)?;
            let mut new_surface = end_patch_choice(copy, on_face, |s| {
                env.with_patch_env(|env| self.end_patch_builds_on(env, s))
            })?;
            keep_end_definition(
                env.k,
                env.pseudo.brep(),
                &self.edges,
                &surface,
                &mut new_surface,
            )?;
            self.surfaces.push(new_surface);

            // Create Face (and Edges and Verts) in m_pFilletBrep from m_vSurfaces with call m_pFilletBrep->MakeFaceWithCurves()
            match self.make_face_brep(env) {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(
                    e @ SolidError::InvalidInput {
                        reason: NULL_DEREF, ..
                    },
                ) => return Err(e),
                Err(e) => {
                    // when MakeFaceBrep() failed - Note FilletError
                    env.exec.error.note_corner_error(
                        FilletErrorType::VertexProblem,
                        self.corner_type(),
                        FilStatus::Failure,
                        Some(self.kind.name()),
                        self.filleted_vertex()
                            .map(ExecutiveErrorObject::TargetVertex),
                        [None, None], // For now, we don't generally have just two surfaces.
                        [None, None], // For now, we don't generally have just two edgeuses.
                        Some("Fillet Corner Error: Corner End Face Creation Error"),
                    );
                    // FILEXEC_CORNER_ERR(this, "Corner End Face Creation Error"): a message, then SM_ERR
                    return Err(end_face_not_made(e));
                }
            }

            break;
        } // end iter every filletEdge searching for one attached to face to extend

        // all done
        Ok(())
    }

    /// Not upstream (tangency-labs/scx#79): whether this End's patch face builds on `surface`
    /// ([`FilletCorner::make_face_brep_with`]), tried on a scratch B-rep, with a kernel of its
    /// own, so that a face that does not build leaves nothing behind (the face builder keeps
    /// what it made before it failed). The corner's surfaces and faces are as they were after. False without a fillet
    /// B-rep, where no face is built on any surface.
    ///
    /// # Errors
    ///
    /// A cancelled or unported face build (the trial kernel takes this kernel's cancel
    /// token); any other failure is `false`.
    pub(crate) fn end_patch_builds_on(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
        surface: &Surface,
    ) -> Result<bool> {
        if env.fillet.is_none() {
            return Ok(false);
        }
        let key_of: &dyn Fn(EntityRef) -> ObjectRef = &scratch_key_of;
        let Ok(mut brep) = Brep::new_with_infinite_region() else {
            return Ok(false);
        };
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = crate::geom::attribute::AttributeStore::default();
        let mut scratch = CornerFilletBrep {
            brep: &mut brep,
            notify: edge::NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of,
            },
        };
        let mut note = |_: &FilletCorner| {};
        // a kernel of its own: this one's context is lent to the edit the patch is part of
        let mut scratch_k = Kernel {
            tolerances: env.k.tolerances,
            seed: env.k.seed,
            memoize_curve_caches: env.k.memoize_curve_caches,
            certify_geometry: env.k.certify_geometry,
            trying_size: env.k.trying_size,
            fixes: env.k.fixes,
            cancel: env.k.cancel.clone(),
            ..Kernel::default()
        };
        let mut trial = CornerPatchEnv {
            k: &mut scratch_k,
            target: env.target,
            pseudo: &mut *env.pseudo,
            solvers: env.solvers,
            fillet: Some(&mut scratch),
            note_face_error: &mut note,
        };
        let (surfaces, faces) = (self.surfaces.len(), self.surface_faces.len());
        self.surfaces.push(surface.clone());
        let made = self.make_face_brep_with(&mut trial);
        self.surfaces.truncate(surfaces);
        self.surface_faces.truncate(faces);
        // a cancel the trial met, whatever its failure says of it, stops the blend: the face
        // builder may report it as a face not made, never a reason to build on the copy
        env.k.check_cancelled(OP_END_PATCH)?;
        match made {
            Ok(()) => Ok(true),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
        }
    }

    /// [`FilletCorner::create_end_patch`] against any [`CornerPatchEnv`]:
    /// `extended_surface` resolves the executive's extended surface of an original
    /// face, and the environment's face-error note is the caller's
    /// `FILEXEC_CORNER_ERR(this, "Corner End Face Creation Error")`.
    ///
    /// # Errors
    /// As [`FilletCorner::create_end_patch`].
    pub fn create_end_patch_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
        extended_surface: impl Fn(FaceId) -> Option<Surface>,
    ) -> Result<()> {
        // Not upstream (#10876): a cap across the cliff's tangent seam is two faces
        if let Some(cap) = self.seam_cap {
            let mut surfaces = Vec::with_capacity(2);
            for face in [cap.end_face, cap.wall] {
                surfaces.push(match extended_surface(face) {
                    Some(s) => s,
                    None => env
                        .target
                        .face(face)?
                        .surface
                        .clone()
                        .ok_or_else(|| SolidError::invalid_input(OP_END_PATCH, NULL_DEREF))?,
                });
            }
            let [end_surface, wall_surface] = surfaces.as_slice() else {
                return Err(SolidError::invalid_input(OP_END_PATCH, NULL_DEREF));
            };
            return match self.make_seam_cap_faces(env, end_surface, wall_surface) {
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(e @ SolidError::InvalidInput { .. }) => Err(e),
                Err(e) => {
                    (env.note_face_error)(self);
                    Err(end_face_not_made(e))
                }
                Ok(()) => Ok(()),
            };
        }
        // for every filletCorner->FilletEdge
        for curr_edge in self.edges.clone() {
            // skip non SM_FE_FILLET_X_SIDE_FACE FilletEdges
            let fe = env.pseudo.fillet_edge(curr_edge)?;
            if fe.edge_type != FilletEdgeType::FilletXSideFace {
                continue;
            }

            // Get FilletEdge->OriginalFace->ExtendedSurface or Surface when needed
            let face = fe
                .orig_face
                .ok_or_else(|| no_original_face(OP_END_PATCH, curr_edge))?;
            let surface = match extended_surface(face) {
                Some(s) => s,
                None => env
                    .target
                    .face(face)?
                    .surface
                    .clone()
                    .ok_or_else(|| SolidError::invalid_input(OP_END_PATCH, NULL_DEREF))?,
            };

            // Copy pSurface, when possible as an analytic surface
            let analytic = analytic_surface_of_face(env.target, face)?;
            let boundary = edge_curves(env.pseudo.brep(), &self.edges)?;
            let copy = surface.copy_and_add_analytics(env.k)?;
            let on_face =
                end_patch_surface(env.k, analytic, copy.clone(), &boundary, self.approx_tol_3d)?;
            let mut new_surface =
                end_patch_choice(copy, on_face, |s| self.end_patch_builds_on(env, s))?;
            keep_end_definition(
                env.k,
                env.pseudo.brep(),
                &self.edges,
                &surface,
                &mut new_surface,
            )?;
            self.surfaces.push(new_surface);

            // Create Face (and Edges and Verts) in m_pFilletBrep from m_vSurfaces
            match self.make_face_brep_with(env) {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(
                    e @ SolidError::InvalidInput {
                        reason: NULL_DEREF, ..
                    },
                ) => return Err(e),
                Err(e) => {
                    // when MakeFaceBrep() failed - Note FilletError
                    (env.note_face_error)(self);
                    return Err(end_face_not_made(e));
                }
            }

            break;
        } // end iter every filletEdge searching for one attached to face to extend

        Ok(())
    }

    /// `MakeFaceBrep`: builds the corner's face(s) in the fillet B-rep
    /// ([`CornerEnv::fillet`], in its infinite region). One surface: a face on it bounded
    /// by copies of the corner edges' curves (all `SM_OT_SAME`), its orientation from
    /// the surface normal at the third edge's vertex against the cross product of the
    /// second edge's end tangent and the third edge's start tangent. Several surfaces
    /// (an N-sided patch): one face per surface bounded by its four natural iso
    /// boundaries, oriented the same way at the corner of the first two. No surface: no
    /// work.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the orientation point does not project onto the surface; those of
    /// the curve copies, evaluations, projections, iso curves and
    /// `SmBrep::MakeFaceWithCurves`; [`SolidError::InvalidInput`] where upstream
    /// dereferences `NULL` (no fillet B-rep, a corner edge without curve or vertex) or
    /// reads past `m_vEdges` (fewer than three edges with one surface).
    pub fn make_face_brep(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        env.with_patch_env(|env| self.make_face_brep_with(env))
    }

    /// [`FilletCorner::make_face_brep`] against any [`CornerPatchEnv`].
    ///
    /// # Errors
    /// As [`FilletCorner::make_face_brep`].
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn make_face_brep_with(&mut self, env: &mut CornerPatchEnv<'_, '_>) -> Result<()> {
        const OP: &str = OP_MAKE_FACE;
        let null = || SolidError::invalid_input(OP, NULL_DEREF);

        // no work - no surface for which to build a face
        let num_surfaces = self.surfaces.len();
        if num_surfaces == 0 {
            return Ok(());
        }

        // when face is defined by just 1 surface
        if num_surfaces == 1 {
            let surface = self.surfaces.first().ok_or_else(null)?.clone();
            let total_edges = self.edges.len();

            // set number edges in newFace's loop
            let curve_loops = vec![total_edges];

            // set s3Dcurves and sCurveOrients with every FilletCorner->FilletEdge
            let mut curves_3d = Vec::new();
            let mut curve_orients = Vec::new();
            for &curr_edge in &self.edges {
                let curve = env
                    .pseudo
                    .brep()
                    .edge(curr_edge)?
                    .curve
                    .as_ref()
                    .ok_or_else(null)?
                    .copy(env.k)?;
                curves_3d.push(Some(curve));
                curve_orients.push(OrientType::Same);
            }

            // Do a simple test to determine the loop orientation
            let edge_at = |i: usize| {
                self.edges
                    .get(i)
                    .copied()
                    .ok_or_else(|| SolidError::invalid_input(OP, NULL_DEREF))
            };
            let (e1, e2) = (edge_at(1)?, edge_at(2)?);
            // let patchNormal = crossProduct of two edge endTangents at one vertex
            let tangent1 = vertex::edge_end_tangent(env.k, env.pseudo.brep(), e1, false)?;
            let tangent2 = vertex::edge_end_tangent(env.k, env.pseudo.brep(), e2, true)?;
            let patch_normal = tangent1.cross(tangent2).unitize_or_z();

            // get Surface UVPoint for vertex location
            let v = edge::vertex(env.pseudo.brep(), e2)?.ok_or_else(null)?;
            let pnt = env.pseudo.vertex_point(v)?;
            let loop_orient = loop_orientation(env.k, &surface, pnt, patch_normal, OP)?;

            // Make a face bounded by m_vEdges with m_vSurfaces[0] shape in pFilletBrep's
            // infinite region.
            let input = FaceCurvesInput {
                loops: curve_loops,
                curves_3d: Some(curves_3d),
                uv_curves: None,
                orientations: curve_orients,
                loop_points: Vec::new(),
            };
            let face = make_face(env, input, surface, loop_orient, OP)?;
            self.surface_faces.extend(face);

            // all done
            return Ok(());
        }

        // arrive here when building an N-sided patch

        // Not upstream (WR-659; the fork's tangency-labs/smlib 4702889): at a corner whose
        // rounds ease (m_dEaseDist > 0), the patch's sides on the corner's face curves are
        // those curves' own halves (below)
        let face_curve_halves = self.ease_dist > 0.0;

        // for every m_Surfaces->Surface - build 1 face with natural edge boundaries
        for surface in self.surfaces.clone() {
            let uv_domain = surface.natural_uv_domain_with_nurb(env.k)?;

            // Add surface Natural IsoParameter boundaries to s3DCurves array
            let mut curves_3d = Vec::new();
            let mut curve_orients = Vec::new();
            for (param, iso, orient) in [
                (SurfParamType::U, uv_domain.min.x, OrientType::Same),
                (SurfParamType::V, uv_domain.max.y, OrientType::Same),
                (SurfParamType::U, uv_domain.max.x, OrientType::Opposite),
                (SurfParamType::V, uv_domain.min.y, OrientType::Opposite),
            ] {
                let iso_curve = surface
                    .create_iso_parametric_curve(env.k, param, iso, 0.0, None, false)?
                    .curve;
                curves_3d.push(iso_curve);
                curve_orients.push(orient);
            }

            // Not upstream (WR-659; the fork's 4702889): at a corner whose rounds
            // ease into their curvature-continuous sections (m_dEaseDist), a side of this
            // face on one of the corner's face curves is that curve's own half
            // (sm_FaceCurveHalfAlong), not the patch's iso-curve, which N_FillNSidedHole fits
            // to the half only to tolerance, in its surfaces' degree and knots
            if face_curve_halves {
                for side in &mut curves_3d {
                    if let Some(half) =
                        face_curve_half_along(env, &self.edges, side, self.approx_tol_3d)?
                    {
                        *side = half;
                    }
                }
            }

            // Each rectangular surface has 4 sides
            let curve_loops = vec![4];

            // Do a simple test to determine the loop orientation
            // let patchNormal = crossProduct of two edge endTangents at one vertex
            let [crv1, crv2, ..] = curves_3d.as_slice() else {
                return Err(null());
            };
            let pv1 = crv1.evaluate(env.k, crv1.natural_interval().max(), 1, true, true)?;
            let tangent1 = pv1.get(1).copied().ok_or_else(null)?;
            let pv1 = crv2.evaluate(env.k, crv2.natural_interval().min(), 1, true, true)?;
            let tangent2 = pv1.get(1).copied().ok_or_else(null)?;
            let patch_normal = tangent1.cross(tangent2).unitize_or_z();

            // get Surface UVPoint for vertex location
            let pnt = pv1.first().copied().ok_or_else(null)?;
            let loop_orient = loop_orientation(env.k, &surface, pnt, patch_normal, OP)?;

            // make a face bounded by m_vEdges with m_vSurfaces[0] shape in pFilletBrep's
            // infinite region.
            let input = FaceCurvesInput {
                loops: curve_loops,
                curves_3d: Some(curves_3d.into_iter().map(Some).collect()),
                uv_curves: None,
                orientations: curve_orients,
                loop_points: Vec::new(),
            };
            let face = make_face(env, input, surface, loop_orient, OP)?;
            self.surface_faces.extend(face);
        } // end iter every surface buiding a face

        Ok(())
    }
}

impl FilletCorner {
    /// Not upstream (#10876): the two faces of an End's cap across the cliff's tangent seam
    /// ([`FilletCorner::seam_cap`]). The corner's edges run head to tail round the cap (the
    /// rib's two pieces through S, then the side edges); the loop is cut along the seam's
    /// line from S to W, where the seam meets the side edge running through it (that edge
    /// split at W's drop; at an End on a ridge W is the vertex the two side edges share, and
    /// neither is split): the part with the rib's piece on the end face lies on
    /// `end_surface`, the other on `wall_surface`. The seam's line is the segment S W
    /// (both on the line through W parallel to the axis, the seam's own line, or on the line
    /// the ridge's two end faces share). Each face is
    /// made and oriented as [`FilletCorner::make_face_brep`] makes a one-surface face, its
    /// loop in the cap's sense; each keeps its definition (`keep_end_definition`) on its own
    /// boundary.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for each named cause: an edge without end vertex
    /// ([`CornerInput::EdgeEndNotSet`]); edges that do not close a loop through S
    /// ([`CornerInput::SeamCapLoopOpen`]); W not dropping onto a side edge within the
    /// tolerance ([`CornerPatchMiss::SeamPointOffSideEdges`]); a part's loop with no normal
    /// ([`CornerPatchMiss::SeamCapPartNormalVanished`]); a face not made
    /// ([`CornerPatchMiss::FaceNotMade`]); those of the curve copies, trims, evaluations and
    /// `MakeFaceWithCurves`.
    pub(crate) fn make_seam_cap_faces(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
        end_surface: &Surface,
        wall_surface: &Surface,
    ) -> Result<()> {
        const OP: &str = OP_END_PATCH;
        let cap = self
            .seam_cap
            .ok_or_else(|| SolidError::invalid_input(OP, "the corner has no seam cap"))?;
        let tol = self.approx_tol_3d;
        // the loop from S, each edge from its start vertex
        let mut loop_edges: Vec<EdgeId> = Vec::new();
        let mut at = cap.split_vertex;
        for _ in 0..self.edges.len() {
            let mut next = None;
            for &e in &self.edges {
                if loop_edges.contains(&e) {
                    continue;
                }
                if edge::start_vertex(env.pseudo.brep(), e)? == Some(at) {
                    next = Some(e);
                    break;
                }
            }
            let Some(e) = next else {
                break;
            };
            loop_edges.push(e);
            // a cap edge has no end vertex
            at = edge::end_vertex(env.pseudo.brep(), e)?.ok_or_else(|| {
                corner_input(
                    OP,
                    CornerInput::EdgeEndNotSet,
                    Some(EntityRef::Edge(e)),
                    SM_ERR,
                )
            })?;
            if at == cap.split_vertex {
                break;
            }
        }
        if at != cap.split_vertex || loop_edges.len() != self.edges.len() {
            // the cap's edges do not close a loop through the seam
            return Err(corner_input(
                OP,
                CornerInput::SeamCapLoopOpen,
                Some(EntityRef::Vertex(cap.split_vertex)),
                SM_ERR,
            ));
        }
        // each edge's curve run from its start vertex to its end vertex (a fillet edge's curve
        // may run either way along its edge)
        let curve_of = |e: EdgeId| -> Result<Curve> {
            let brep = env.pseudo.brep();
            let mut c = brep
                .edge(e)?
                .curve
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, NULL_DEREF))?
                .copy(env.k)?;
            let (Some(v0), Some(v1)) = (edge::start_vertex(brep, e)?, edge::end_vertex(brep, e)?)
            else {
                return Err(SolidError::invalid_input(OP, NULL_DEREF));
            };
            let (p0, p1) = (brep.vertex(v0)?.point, brep.vertex(v1)?.point);
            let ivl = c.natural_interval();
            let (c0, c1) = (
                c.evaluate_point(env.k, ivl.min())?,
                c.evaluate_point(env.k, ivl.max())?,
            );
            if c0.distance(p1) + c1.distance(p0) < c0.distance(p0) + c1.distance(p1) {
                c.reverse_parameterization(env.k, &ivl)?;
            }
            Ok(c)
        };
        // the side edge that ends at W (a ridge's: W is the corner's vertex), or the one W is
        // inside, cut there into its head and tail
        let mut cut = None;
        for (i, &e) in loop_edges.iter().enumerate() {
            if env.pseudo.fillet_edge(e)?.edge_type == FilletEdgeType::FilletXSideFace {
                continue;
            }
            let c = curve_of(e)?;
            if let Some(w) = cap.seam_vertex {
                if edge::end_vertex(env.pseudo.brep(), e)? == Some(w) {
                    cut = Some((i, c, None));
                    break;
                }
                continue;
            }
            let ivl = c.natural_interval();
            // a seam that meets the cap at an edge's end splits it between two edges (below): its
            // drop there can round to inside the edge and cut a piece of no length off it
            let ends = [
                c.evaluate_point(env.k, ivl.min())?,
                c.evaluate_point(env.k, ivl.max())?,
            ];
            if ends.iter().any(|p| p.distance(cap.seam_point) <= tol) {
                continue;
            }
            let d = c.drop_point(
                env.k,
                &ivl,
                cap.seam_point,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            // (W at an end of the edge is not inside it: the drop's parameter can lie past the
            // end by rounding, and the piece cut off there would have no length)
            let mut at_end = false;
            for t in [ivl.min(), ivl.max()] {
                at_end |= c.evaluate_point(env.k, t)?.distance(cap.seam_point) <= tol;
            }
            let inside = d.success
                && d.distance <= tol
                && !at_end
                && d.parameter > ivl.min()
                && d.parameter < ivl.max();
            if inside {
                let mut head = c.copy(env.k)?;
                head.trim(
                    env.k,
                    &mut Extent1d::from_min_max(ivl.min(), d.parameter),
                    TrimMode::Notify,
                )?;
                let mut tail = c;
                tail.trim(
                    env.k,
                    &mut Extent1d::from_min_max(d.parameter, ivl.max()),
                    TrimMode::Notify,
                )?;
                cut = Some((i, head, Some(tail)));
                break;
            }
        }
        // Not upstream (#34108): W is where a side edge ends, the corner's vertex (a notch
        // between two end faces) or the end of the first of two side edges (an end face that runs
        // on into the next, `nx1_end::run_on`): the cap is split there, that edge whole on one side
        if cut.is_none() {
            for (i, &e) in loop_edges.iter().enumerate() {
                if env.pseudo.fillet_edge(e)?.edge_type == FilletEdgeType::FilletXSideFace {
                    continue;
                }
                let Some(end) = edge::end_vertex(env.pseudo.brep(), e)? else {
                    continue;
                };
                if env.pseudo.vertex_point(end)?.distance(cap.seam_point) <= tol {
                    cut = Some((i, curve_of(e)?, None));
                    break;
                }
            }
        }
        // the seam does not meet the cap's side edges
        let (cut_at, head, tail) =
            cut.ok_or_else(|| patch_miss(OP, CornerPatchMiss::SeamPointOffSideEdges))?;
        let s_point = env.pseudo.vertex_point(cap.split_vertex)?;
        let w_point = head.evaluate_point(env.k, head.natural_interval().max())?;
        // first part: S, the edges up to the cut, the head, then W back to S; second: S to W,
        // the tail, the rest
        let mut first: Vec<Curve> = Vec::new();
        let mut rest: Vec<Curve> = Vec::new();
        let mut first_faces = Vec::new();
        for (i, &e) in loop_edges.iter().enumerate() {
            let fe = env.pseudo.fillet_edge(e)?;
            let rib_face = (fe.edge_type == FilletEdgeType::FilletXSideFace)
                .then_some(fe.orig_face)
                .flatten();
            match i.cmp(&cut_at) {
                core::cmp::Ordering::Less => {
                    first.push(curve_of(e)?);
                    first_faces.extend(rib_face);
                }
                core::cmp::Ordering::Equal => {}
                core::cmp::Ordering::Greater => rest.push(curve_of(e)?),
            }
        }
        // the seam's two sides, with their NURBS forms: the End's definition keeps them
        let seam = seam_between(env.k, [end_surface, wall_surface], s_point, w_point, tol)?;
        let mut back = seam.copy(env.k)?;
        let run = back.natural_interval();
        back.reverse_parameterization(env.k, &run)?;
        first.push(head.copy(env.k)?);
        first.push(back);
        let mut second: Vec<Curve> = vec![seam];
        second.extend(tail);
        second.extend(rest);
        let first_on_end = first_faces.contains(&cap.end_face);
        let (end_part, wall_part) = if first_on_end {
            (first, second)
        } else {
            (second, first)
        };
        // both parts are prepared before either face is made, so a part that cannot be
        // oriented leaves no half cap in the fillet brep
        let mut parts = Vec::new();
        for (curves, surface) in [(end_part, end_surface), (wall_part, wall_surface)] {
            let mut net = surface.copy_and_add_analytics(env.k)?;
            keep_end_definition_of(env.k, &curves, surface, &mut net)?;
            // the loop's sense: its Newell normal over points along each side (a side's end
            // tangent can vanish, as a rib's at a rail end, so the corner of two sides does not
            // decide it), against the surface's normal at the first side's start
            let mut ring: Vec<Point3> = Vec::new();
            for c in &curves {
                let ivl = c.natural_interval();
                for step in 0..4_u8 {
                    ring.push(c.evaluate_point(env.k, ivl.evaluate(f64::from(step) / 4.0))?);
                }
            }
            // (about the ring's first point, so the terms scale with the cap, not with its
            // distance from the origin)
            let Some(&p2) = ring.first() else {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::Defect {
                        why: "each part of a seam cap holds a seam side and a piece of the cut \
                              side edge, four points along each",
                    },
                ));
            };
            let mut newell = Vec3::new(0.0, 0.0, 0.0);
            for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                newell += (*a - p2).cross(*b - p2);
            }
            let Ok(patch_normal) = newell.unitize() else {
                return Err(patch_miss(OP, CornerPatchMiss::SeamCapPartNormalVanished));
            };
            let loop_orient = loop_orientation(env.k, &net, p2, patch_normal, OP)?;
            let input = FaceCurvesInput {
                loops: vec![curves.len()],
                orientations: vec![OrientType::Same; curves.len()],
                curves_3d: Some(curves.into_iter().map(Some).collect()),
                uv_curves: None,
                loop_points: Vec::new(),
            };
            parts.push((input, net, loop_orient));
        }
        for (input, net, loop_orient) in parts {
            let face = make_face(env, input, net.clone(), loop_orient, OP)?;
            if face.is_none() {
                return Err(patch_miss(OP, CornerPatchMiss::FaceNotMade));
            }
            self.surface_faces.extend(face);
            self.surfaces.push(net);
        }
        Ok(())
    }
}

/// Whether the whole segment from `a` to `b` is shown to lie within `tol` of `surface`. Three
/// points between its ends turn most others away at once; what shows it is the enclosure of the
/// segment's gap over its whole length ([`curve_surface_gap_bound_within`]). `false` where that
/// gives no bound.
///
/// # Errors
/// Those of the drops and the enclosure.
fn segment_lies_on(k: &Kernel, surface: &Surface, a: Point3, b: Point3, tol: f64) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for share in [0.25, 0.5, 0.75] {
        let at = a + (b - a) * share;
        let drop = surface.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
        if !drop.success || drop.gap > tol {
            return Ok(false);
        }
    }
    let segment = BSplineCurve::create_line_segment(3, a, b)?;
    let run = segment.natural_interval();
    let gap = curve_surface_gap_bound_within(
        k,
        surface,
        &domain,
        &segment,
        [run.min(), run.max()],
        0.01 * tol,
        [tol, tol],
        true,
    )?;
    Ok(gap.is_some_and(|gap| gap <= tol))
}

/// The seam of a cap on the two `surfaces` ([`FilletCorner::make_seam_cap_faces`]), from `s` to
/// `w`, both on both: the segment where all of it is shown to lie on them, else the stretch of the surfaces'
/// intersection between the two points.
///
/// # Errors
/// [`CornerPatchMiss::SeamPointOffSideEdges`] where no intersection curve runs through both
/// points; those of the drops, the intersection and the trim.
fn seam_between(
    k: &Kernel,
    surfaces: [&Surface; 2],
    s: Point3,
    w: Point3,
    tol: f64,
) -> Result<Curve> {
    // (a seam that is straight to a tenth of the tolerance is as good a side)
    let straight = segment_lies_on(k, surfaces[0], s, w, 0.1 * tol)?
        && segment_lies_on(k, surfaces[1], s, w, 0.1 * tol)?;
    if straight {
        let mut line = Line::from_points(s, w, 3);
        line.make_nurb()?;
        return Ok(Curve::from(line));
    }
    let [end, wall] = surfaces;
    let (curves, status) = crate::intersect::api_intersectors::intersect_surfaces_within(
        k,
        end,
        wall,
        Some(0.1 * tol),
    );
    for mut curve in curves {
        let run = curve.natural_interval();
        let mut ends = [0.0; 2];
        let mut through = true;
        for (t, p) in ends.iter_mut().zip([s, w]) {
            let d = curve.drop_point(k, &run, p, None, tol, None, SolverOperation::Minimize)?;
            through &= d.success && d.distance <= tol;
            *t = d.parameter;
        }
        let [t0, t1] = ends;
        if !through || (t1 - t0).abs() <= EFF_ZERO {
            continue;
        }
        curve.trim(
            k,
            &mut Extent1d::from_min_max(t0.min(t1), t0.max(t1)),
            TrimMode::Notify,
        )?;
        if t1 < t0 {
            let run = curve.natural_interval();
            curve.reverse_parameterization(k, &run)?;
        }
        return Ok(curve);
    }
    status?;
    Err(patch_miss(
        OP_END_PATCH,
        CornerPatchMiss::SeamPointOffSideEdges,
    ))
}

/// Not upstream (WR-659; the fork's `sm_FaceCurveHalfAlong`, tangency-labs/smlib
/// 4702889): the half of one of the corner's face curves (a
/// [`FilletEdgeType::RailRailInterpolation`] edge of `edges` whose curve is a B-spline
/// kind) that the side `iso` of an N-sided patch's face runs along, as its own curve, from
/// `iso`'s start to its end; `None` when `iso` is on no such half (its ends not the half's
/// to `tol`). `N_FillNSidedHole` splits each side of the hole at the middle of its
/// parameter and interpolates the halves by its surfaces, in the degree and knots of their
/// cross-derivative fields; the face curve's half is the curve itself on half its interval
/// (a copy without owner, trimmed there and reversed when `iso` runs the other way). At a
/// corner whose rounds ease, the face curve is one quintic span
/// (`SmFilletEdge::CalcRailRailInterpolation`), so each half is one quintic span.
///
/// # Errors
///
/// Those of the evaluations, the curve copy, its trim and reversal, and of the fillet edge
/// lookups.
fn face_curve_half_along(
    env: &CornerPatchEnv<'_, '_>,
    edges: &[EdgeId],
    iso: &Curve,
    tol: f64,
) -> Result<Option<Curve>> {
    let k: &Kernel = &*env.k;
    let iso_ivl = iso.natural_interval();
    let iso_start = iso.evaluate_point(k, iso_ivl.min())?;
    let iso_end = iso.evaluate_point(k, iso_ivl.max())?;
    for &e in edges {
        if env.pseudo.fillet_edge(e)?.edge_type != FilletEdgeType::RailRailInterpolation {
            continue;
        }
        // SM_CAST_PTR(SmBSplineCurve, pFE->GetCurve()): no curve, or not a B-spline kind
        let Some(side) = env
            .pseudo
            .brep()
            .edge(e)?
            .curve
            .as_ref()
            .filter(|c| is_b_spline_kind(c))
        else {
            continue;
        };
        let ivl = side.natural_interval();
        let at = [ivl.min(), ivl.evaluate(0.5), ivl.max()];
        let mut pnt = [Point3::new(0.0, 0.0, 0.0); 3];
        for (p, &t) in pnt.iter_mut().zip(&at) {
            *p = side.evaluate_point(k, t)?;
        }
        // each half h: from at[h] to at[h + 1]
        for (ends, params) in pnt.windows(2).zip(at.windows(2)) {
            let (&[from, to], &[t0, t1]) = (ends, params) else {
                continue;
            };
            let same = from.distance(iso_start) <= tol && to.distance(iso_end) <= tol;
            let opposite = from.distance(iso_end) <= tol && to.distance(iso_start) <= tol;
            if !same && !opposite {
                continue;
            }
            let mut half = side.copy(k)?;
            let mut half_ivl = Extent1d::from_min_max(t0, t1);
            half.trim(k, &mut half_ivl, TrimMode::Notify)?;
            if !same {
                let natural = half.natural_interval();
                half.reverse_parameterization(k, &natural)?;
            }
            return Ok(Some(half));
        }
    }
    Ok(None)
}

impl FilletCorner {
    /// `SmFilletCorner::MakeConstantRadiusFillet`: a three-sided corner of cross
    /// sections whose shortest edge is a circular arc becomes a constant-radius fillet
    /// (the arc's radius) between the fillet surfaces of the two other edges: its rails
    /// run from the vertex opposite the arc (the start of the edge before it) to the
    /// arc's two ends, its centre line from the opposite point's projection onto the
    /// arc's axis to the arc's centre. The rails' curves (the second reversed) and the
    /// UV trim curves of their mates replace those of the two other edges and their
    /// primary edge uses; the new fillet surface is returned.
    ///
    /// # Errors
    ///
    /// [`BlendFailure::CornerPatchNotMade`] (`SM_ERR`, unable to convert) for a corner that
    /// is not three-sided ([`CornerPatchMiss::ConstantRadiusNotThreeSides`]) or has an edge
    /// that is not a cross section ([`CornerPatchMiss::ConstantRadiusSideNotCrossSection`]),
    /// a shortest edge that is not an arc ([`CornerPatchMiss::ConstantRadiusBaseNotArc`]),
    /// surface generators of different types or blend scales
    /// ([`CornerPatchMiss::ConstantRadiusGeneratorsDiffer`],
    /// [`CornerPatchMiss::ConstantRadiusBlendCurvesDiffer`]), a linear generator
    /// ([`CornerPatchMiss::ConstantRadiusLinearGenerator`]), a point that does not project
    /// exactly once onto a fillet surface ([`CornerPatchMiss::ConstantRadiusFootNotUnique`]),
    /// or a failed `ReCalcFilletGeom` ([`CornerPatchMiss::ConstantRadiusReSolveFailed`], its
    /// error kept as the cause); `SM_ERR_NULL_POINTER` for a missing fillet geometry
    /// ([`FilletSetUp::CrossSectionGeom`]), fillet surface
    /// ([`SolverFailure::FilletGeomWithoutSurface`]) or rail curve
    /// ([`FilletSetUp::RailCurve`]); those of the projections, the centre line, the evaluation
    /// and the reversals; [`SolidError::InvalidInput`] where upstream dereferences
    /// `NULL` (a vertex, curve, primary edge use, mate, vertex use, solver, surface
    /// generator, the solver of an unknown generator type, the new fillet surface) or
    /// indexes `m_vEdges[9999]` (no edge length below `SM_BIG_DOUBLE`).
    pub fn make_constant_radius_fillet(&self, env: &mut CornerEnv<'_>) -> Result<Surface> {
        env.with_patch_env(|env| self.make_constant_radius_fillet_with(env))
    }

    /// [`FilletCorner::make_constant_radius_fillet`] against any [`CornerPatchEnv`].
    ///
    /// # Errors
    /// As [`FilletCorner::make_constant_radius_fillet`].
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn make_constant_radius_fillet_with(
        &self,
        env: &mut CornerPatchEnv<'_, '_>,
    ) -> Result<Surface> {
        const OP: &str = OP_CONST_RAD;
        // Unable to convert: each exit names its miss
        let miss = |m: CornerPatchMiss| patch_miss(OP, m);
        let deref = || SolidError::invalid_input(OP, NULL_DEREF);

        // check state
        let total_edges = self.edges.len();
        if total_edges != 3 {
            return Err(miss(CornerPatchMiss::ConstantRadiusNotThreeSides)); // Unable to convert
        }

        // Find the shortest Edge.
        let vertex_of = |b: &Brep, e: EdgeId| edge::vertex(b, e)?.ok_or_else(deref);
        let other_of =
            |b: &Brep, e: EdgeId, v: VertexId| edge::other_vertex(b, e, Some(v))?.ok_or_else(deref);
        let mut found_index = 9999usize;
        let mut min_dist = BIG_DOUBLE;
        for (ii, &e) in self.edges.iter().enumerate() {
            if env.pseudo.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::CrossSection {
                // Unable to convert
                return Err(miss(CornerPatchMiss::ConstantRadiusSideNotCrossSection));
            }
            let v = vertex_of(env.pseudo.brep(), e)?;
            let other_v = other_of(env.pseudo.brep(), e, v)?;
            let leng = env
                .pseudo
                .vertex_point(v)?
                .distance(env.pseudo.vertex_point(other_v)?);
            if leng < min_dist {
                min_dist = leng;
                found_index = ii;
            }
        }

        let edge_at = |i: usize| {
            self.edges
                .get(i)
                .copied()
                .ok_or_else(|| SolidError::invalid_input(OP, NULL_DEREF))
        };
        let base_e = edge_at(found_index)?; // Shortest Edge
        let tol = self.approx_tol_3d;
        // SM_CAST_PTR(SmBSplineCurve, pBaseE->GetCurve()), then the virtual IsArc
        let base_arc = env
            .pseudo
            .brep()
            .edge(base_e)?
            .curve
            .clone()
            .filter(is_b_spline_kind)
            .ok_or_else(deref)?;
        // Determine the radius of fillet
        let Some((ref_frame, fillet_rad, _, _)) = base_arc.is_arc(env.k, 5, tol)? else {
            return Err(miss(CornerPatchMiss::ConstantRadiusBaseNotArc)); // Unable to convert
        };

        let edge0 = edge_at((found_index + total_edges - 1) % total_edges)?;
        let edge1 = edge_at((found_index + 1) % total_edges)?;
        let prim_of = |pseudo: &FilletBrep, e: EdgeId| {
            eu1::primary_edgeuse(pseudo.brep(), e)?.ok_or_else(deref)
        };
        let prim_eu0 = prim_of(env.pseudo, edge0)?;
        let fg0 = env
            .pseudo
            .fillet_edgeuse(prim_eu0)?
            .fillet_geom()
            .ok_or_else(|| no_cross_section_geom(OP, prim_eu0, SM_ERR_NULL_POINTER))?;
        let surface0 = env
            .pseudo
            .geom(fg0)?
            .fillet_surface(None)?
            .cloned()
            .ok_or_else(|| no_fillet_surface(OP, fg0, edge0))?;
        let prim_eu1 = prim_of(env.pseudo, edge1)?;
        let fg1 = env
            .pseudo
            .fillet_edgeuse(prim_eu1)?
            .fillet_geom()
            .ok_or_else(|| no_cross_section_geom(OP, prim_eu1, SM_ERR_NULL_POINTER))?;
        let surface1 = env
            .pseudo
            .geom(fg1)?
            .fillet_surface(None)?
            .cloned()
            .ok_or_else(|| no_fillet_surface(OP, fg1, edge1))?;

        // Create a temorary center curve
        let line_end = ref_frame.origin();
        let opposite_v = vertex_of(env.pseudo.brep(), edge0)?;
        let opposite_pnt = env.pseudo.vertex_point(opposite_v)?;
        let z_axis = ref_frame.z_axis();
        let t = line_closest_point(line_end, z_axis, opposite_pnt);
        let line_start = line_end + z_axis * t;
        let center_curve = Curve::from(Line::create_line_segment(3, line_start, line_end, None)?);

        // Drop both ends of base curve onto two fillets
        let drop_uv = |k: &Kernel, surface: &Surface, p: Point3| -> Result<Point2> {
            let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
            let solutions = surface.global_point_solve::<ObjectHandle>(
                k,
                None,
                &uv_domain,
                SolverOperation::Intersect,
                p,
                tol,
                None,
                SolutionRequested::All,
            )?;
            let [sol] = solutions.as_slice() else {
                return Err(miss(CornerPatchMiss::ConstantRadiusFootNotUnique {
                    solutions: solutions.len(),
                }));
            };
            Ok(Point2::new(sol.start.param(0)?, sol.start.param(1)?))
        };
        let v = vertex_of(env.pseudo.brep(), base_e)?;
        let uv = drop_uv(env.k, &surface0, env.pseudo.vertex_point(v)?)?;
        let other_v = other_of(env.pseudo.brep(), base_e, v)?;
        let other_uv = drop_uv(env.k, &surface1, env.pseudo.vertex_point(other_v)?)?;

        let fsg_of =
            |env: &CornerPatchEnv<'_, '_>, g: FilletGeomId| -> Result<FilletSurfaceGenerator> {
                let id = env.pseudo.geom(g)?.fillet_solver().ok_or_else(deref)?;
                usize::try_from(id.0)
                    .ok()
                    .and_then(|i| env.solvers.get(i))
                    .ok_or_else(|| {
                        SolidError::invalid_input(OP, "fillet solver id not in the solver table")
                    })?
                    .fillet_surface_generator()
                    .copied()
                    .ok_or_else(deref)
            };
        let fsg0 = fsg_of(env, fg0)?;
        let fsg1 = fsg_of(env, fg1)?;
        let fsg_type = fsg0.fillet_surface_generator_type();
        let mut max_continuity = 0u32;
        // a blend-curve generator is the fork's SmGnSectionFSG (WR-685): its
        // thumbweight, and its order as the continuity
        let mut thumbweight = GN_DEFAULT_THUMBWEIGHT;
        if fsg_type != fsg1.fillet_surface_generator_type() {
            return Err(miss(CornerPatchMiss::ConstantRadiusGeneratorsDiffer));
        }

        if fsg_type == FilletSurfaceGeneratorType::BlendCurve {
            thumbweight = fsg0.thumbweight().unwrap_or(thumbweight);
            let first_order = fsg0.continuity();
            if (thumbweight - fsg1.thumbweight().unwrap_or(f64::NAN)).abs() > EFF_ZERO
                || fsg1.continuity() != first_order
            {
                // Unable to convert
                return Err(miss(CornerPatchMiss::ConstantRadiusBlendCurvesDiffer));
            }
            let continuity = fsg1.continuity().unwrap_or(0);
            if continuity > max_continuity {
                max_continuity = continuity;
            }
        }

        // Make a constant radius fillet solver
        let fsg = match fsg_type {
            FilletSurfaceGeneratorType::Circular => {
                // the exact circle, not upstream's approximated arcs (WR-708)
                FilletSurfaceGenerator::circular(false, 1.0e-3, false, false)
            }
            FilletSurfaceGeneratorType::BlendCurve => {
                FilletSurfaceGenerator::GnSection(GnSectionFsg::new(
                    if max_continuity > 1 {
                        max_continuity as usize
                    } else {
                        2
                    },
                    thumbweight,
                ))
            }
            FilletSurfaceGeneratorType::Linear => {
                return Err(miss(CornerPatchMiss::ConstantRadiusLinearGenerator))
            }
            // no solver is made: pNewFS->SetFilletExecutive on NULL
            FilletSurfaceGeneratorType::Unknown | FilletSurfaceGeneratorType::Conic => {
                return Err(deref())
            }
        };
        // the temporary solver's identity: past the solver table
        let new_fs_id = FilletSolverId(
            u32::try_from(env.solvers.len())
                .map_err(|_| SolidError::invalid_input(OP, "solver table size"))?,
        );
        let mut new_fs = PlainConstantRadiusFs(ConstantRadiusFs::from_surfaces(
            env.k,
            env.pseudo,
            new_fs_id,
            tol * 0.1,
            10.0 * PI / 180.0,
            2.0 * PI / 180.0,
            [fillet_rad, fillet_rad],
            [
                (surface0.clone(), SurfaceId::Free(fg0.0)),
                (surface1.clone(), SurfaceId::Free(fg1.0)),
            ],
            [true, true],
        )?);
        new_fs.0.solver.set_fillet_surface_generator(Some(fsg));
        new_fs
            .0
            .solver
            .set_fillet_executive(Some(FilletExecutiveRef));
        crate::blend::fillet_solver::curve_blend_sih::inherit_executive_handler(
            &mut new_fs.0.solver,
            env.solvers,
        );
        let new_fg = new_fs.0.solver.first_fillet_geom()?;

        // Create two rails, one is along the pInterpolateEdge, the other one is along
        // the pOppositeFillet but reversed
        let rail0 = env
            .pseudo
            .make_fillet_edge(Some(opposite_v), Some(v), None)?;
        env.pseudo.geom_mut(new_fg)?.set_rail(0, Some(rail0));
        let rail1 = env
            .pseudo
            .make_fillet_edge(Some(opposite_v), Some(other_v), None)?;
        env.pseudo.geom_mut(new_fg)?.set_rail(1, Some(rail1));

        // Prepare for computing the fillet
        let mut eu0 = prim_of(env.pseudo, rail0)?;
        let mut eu1 = prim_of(env.pseudo, rail1)?;

        // Drop sOppositePnt onto both surfaces
        let opposite_uv = drop_uv(env.k, &surface0, opposite_pnt)?;
        let opposite_other_uv = drop_uv(env.k, &surface1, opposite_pnt)?;

        for (end, (uv0, uv1)) in [(opposite_uv, opposite_other_uv), (uv, other_uv)]
            .into_iter()
            .enumerate()
        {
            if end == 1 {
                let mate = |b: &Brep, eu: EdgeuseId| eu1::mate(b, eu)?.ok_or_else(deref);
                eu0 = mate(env.pseudo.brep(), eu0)?;
                eu1 = mate(env.pseudo.brep(), eu1)?;
            }
            for eu in [eu0, eu1] {
                let vu = env.pseudo.brep().edgeuse(eu)?.vertexuse.ok_or_else(deref)?;
                let tp = env.pseudo.fillet_vertexuse_mut(vu)?.tsect_pnt_mut();
                *tp.uv_pos_mut(SrfIndex::First) = uv0;
                *tp.uv_pos_mut(SrfIndex::Second) = uv1;
            }
        }

        env.pseudo
            .geom_mut(new_fg)?
            .set_fillet_geom_type(FilletGeomType::CornerFillet);
        // Compute marching direction for solver
        let mid_pnt = base_arc.evaluate_point(env.k, base_arc.natural_interval().evaluate(0.5))?;
        let march_dir = mid_pnt - opposite_pnt;
        // Unable to convert when the re-solve fails (its error is kept as the cause)
        re_solved(
            env.pseudo.re_calc_fillet_geom(
                env.k,
                new_fg,
                &mut new_fs,
                env.target,
                false,
                Some(march_dir),
                Some(&center_curve),
            ),
            || miss(CornerPatchMiss::ConstantRadiusReSolveFailed),
        )?;

        // EdgeUse current UVTrimCurves
        let rail_curve = |pseudo: &FilletBrep, e: EdgeId| -> Result<Curve> {
            pseudo
                .brep()
                .edge(e)?
                .curve
                .clone()
                .ok_or_else(|| no_rail_curve(OP, e))
        };
        let rail0_curve = rail_curve(env.pseudo, rail0)?;
        let mut rail1_curve = rail_curve(env.pseudo, rail1)?;
        let eu0_uv_trim_curve = env.pseudo.brep().edgeuse(eu0)?.uv_trim_curve.clone();
        let eu1_uv_trim_curve = env.pseudo.brep().edgeuse(eu1)?.uv_trim_curve.clone();

        // Clear EU UVTrimCurve ptrs to prevent deleting them at the wrong time
        for eu in [prim_eu0, prim_eu1, eu0, eu1] {
            env.pseudo.set_edgeuse_uv_curve(eu, None, false, false)?;
        }

        // Reset all geometry of corresponding edges: retrieve 3d & uv curves from rails,
        // delete them and replace them by new ones

        // move pRail0->Curve to pEdge0 (delete current pEdge0->Curve)
        set_edge_curve(env.pseudo.brep_mut(), rail0, None)?;
        let crv_ivl = rail0_curve.natural_interval();
        set_edge_curve(env.pseudo.brep_mut(), edge0, Some(rail0_curve))?;
        edge::set_interval(env.pseudo.brep_mut(), edge0, &crv_ivl)?;

        // move pRail1->Curve to pEdge1 (delete current pEdge1->Curve - reverse Rail1Curve
        // direction)
        set_edge_curve(env.pseudo.brep_mut(), rail1, None)?;
        let crv_ivl = rail1_curve.natural_interval();
        let crv_ivl = rail1_curve.reverse_parameterization(env.k, &crv_ivl)?;
        set_edge_curve(env.pseudo.brep_mut(), edge1, Some(rail1_curve))?;
        edge::set_interval(env.pseudo.brep_mut(), edge1, &crv_ivl)?;

        // move pEU0->UVTrimCurve to pPrimEU0 (delete current pPrimEU0->UVTrimCurve)
        env.pseudo
            .set_edgeuse_uv_curve(prim_eu0, eu0_uv_trim_curve, true, true)?;

        // move pEU1->UVTrimCurve to pPrimEU1 (delete current pPrimEU1->UVTrimCurve -
        // reverse UVTrimCurve direction)
        let mut eu1_uv_trim_curve = eu1_uv_trim_curve;
        if let Some(c) = eu1_uv_trim_curve.as_mut() {
            let uv_crv_ivl = c.natural_interval();
            c.reverse_parameterization(env.k, &uv_crv_ivl)?;
        }
        env.pseudo
            .set_edgeuse_uv_curve(prim_eu1, eu1_uv_trim_curve, true, true)?;

        env.pseudo
            .geom(new_fg)?
            .fillet_surface(None)?
            .cloned()
            .ok_or_else(deref)
    }
}

impl FilletCorner {
    /// `SmFilletCorner::InsertIntersectionTopology`: for a blending corner, registers
    /// the (empty) intersections of each face at the filleted vertex with each corner
    /// surface; then merges every fillet-B-rep edge of each corner edge on an original
    /// face (an edge of the executive's edge attribute with exactly one face) into
    /// that face of the target B-rep through the executive's topology intersector, and
    /// registers the (empty) intersection of the two faces' surfaces.
    ///
    /// `context` is the fillet executive (`GetFilletExecutive()`): its topology
    /// intersector (`RegisterExistingSSI`, `MergeCurveOnSurfaces`), its edge attribute
    /// (`m_pAttributeE`), the 780 marker attribute and `UpdateTopologyChanges`, with
    /// the curve and surface identities it retains.
    ///
    /// # Errors
    ///
    /// The first error of the context's operations, preserving earlier mutations;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (a blending
    /// corner without vertex).
    pub fn insert_intersection_topology_with_context(
        &self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        context: &mut impl CornerInsertionContext,
    ) -> Result<()> {
        context.begin_corner()?;
        if self.blending {
            let vertex = self
                .vertex
                .ok_or_else(|| SolidError::invalid_input(OP_INSERT, NULL_DEREF))?;
            for face in vertex::faces(target, vertex)? {
                for (jj, surface) in self.surfaces.iter().enumerate() {
                    let surface_face = self.surface_faces.get(jj).copied();
                    context.register_blending_intersection(target, face, surface, surface_face)?;
                }
            }
        }
        for &rail in &self.edges {
            let record = pseudo.fillet_edge(rail)?;
            let Some(face) = record.original_face() else {
                continue;
            };
            let mapped = record.fillet_brep_edges();
            for &edge in &mapped {
                // Inserting the rails and side cuts can already have consumed
                // this edge. Check the live attribute before looking up its curve,
                // as the geometry insertion does.
                if !context.has_attribute_edge(edge)? {
                    continue;
                }
                let mut curve = context.capture_managed_curve(edge)?;
                let faces = context.managed_edge_faces(edge)?;
                let [managed_face] = faces.as_slice() else {
                    continue;
                };
                if mapped.len() == 1 {
                    curve = context.capture_pseudo_curve(pseudo, rail)?;
                }
                context.with_corner_face_scope(target, face, |context, target, marker| {
                    context.merge_corner_curve(pseudo, target, face, &curve, edge)?;
                    context.update_corner_topology(pseudo, target, marker, face)?;
                    let surface = context.capture_managed_surface(*managed_face)?;
                    context.register_bound_intersection(target, face, &surface)
                })?;
            }
        }
        Ok(())
    }
}

/// Retained dependencies of the native corner topology-insertion loop.
pub trait CornerInsertionContext {
    /// Actual curve authority captured before topology edits.
    type CurveBinding;
    /// Actual surface authority captured at its native getter position.
    type SurfaceBinding;
    /// Marker owned for one native face scope.
    type FaceMarker;
    /// Resolve the retained executive intersector.
    /// # Errors
    /// Missing actual insertion context.
    fn begin_corner(&mut self) -> Result<()>;
    /// Capture the surviving managed edge's current curve.
    /// # Errors
    /// Missing actual edge or curve authority.
    fn capture_managed_curve(&mut self, edge: EdgeId) -> Result<Option<Self::CurveBinding>>;
    /// Capture the source pseudo curve for a singleton mapped edge list.
    /// # Errors
    /// Missing actual curve authority.
    fn capture_pseudo_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        edge: EdgeId,
    ) -> Result<Option<Self::CurveBinding>>;
    /// Read the actual current edge-attribute users.
    /// # Errors
    /// Missing attribute lifecycle state.
    fn attribute_edges(&self) -> Result<Vec<EdgeId>>;
    /// Whether `edge` is a live user of the edge attribute.
    /// # Errors
    /// Missing attribute lifecycle state.
    fn has_attribute_edge(&self, edge: EdgeId) -> Result<bool> {
        Ok(self.attribute_edges()?.contains(&edge))
    }
    /// Read the managed edge's faces in owning traversal order.
    /// # Errors
    /// Missing actual topology.
    fn managed_edge_faces(&self, edge: EdgeId) -> Result<Vec<FaceId>>;
    /// Hold marker 780 through merge, topology updates and SSI registration.
    /// # Errors
    /// Marker setup or the enclosed operation fails.
    fn with_corner_face_scope<T>(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        body: impl FnOnce(&mut Self, &mut Brep, &Self::FaceMarker) -> Result<T>,
    ) -> Result<T>;
    /// Resolve the edge tolerance and merge at the native call position.
    /// # Errors
    /// The actual merge fails; all partial writes remain visible.
    fn merge_corner_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        face: FaceId,
        curve: &Option<Self::CurveBinding>,
        managed_edge: EdgeId,
    ) -> Result<()>;
    /// Update records while the actual marker is still attached.
    /// # Errors
    /// The actual topology bookkeeping fails.
    fn update_corner_topology(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        marker: &Self::FaceMarker,
        face: FaceId,
    ) -> Result<()>;
    /// Read the managed face's surface after merge and topology updates.
    /// # Errors
    /// Missing actual surface authority.
    fn capture_managed_surface(&mut self, face: FaceId) -> Result<Option<Self::SurfaceBinding>>;
    /// Register the native empty surface intersection.
    /// # Errors
    /// Missing surface authority or the original registration error.
    fn register_bound_intersection(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        surface: &Option<Self::SurfaceBinding>,
    ) -> Result<()>;
    /// Register a blending corner's actual retained patch surface.
    /// # Errors
    /// Missing patch context or the original registration error.
    fn register_blending_intersection(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        surface: &Surface,
        surface_face: Option<FaceId>,
    ) -> Result<()>;
}

/// `SmConstantRadiusFS` itself (not the assisted solver [`ConstantRadiusFs`] stands for):
/// its overrides are the assisted solver's except `GetType`, `IsKindOf`,
/// `GetSolverType` and `PointOnPlaneSolve`, which stay `SmConstantRadiusFS`'s / the
/// base's.
struct PlainConstantRadiusFs(ConstantRadiusFs);

impl FilletSolverOps for PlainConstantRadiusFs {
    fn solver(&self) -> &FilletSolver {
        &self.0.solver
    }

    /// `SmConstantRadiusFS::GetFilletRadius(0)`, `(1)`.
    fn constant_radii(&self) -> Option<[f64; 2]> {
        <ConstantRadiusFs as FilletSolverOps>::constant_radii(&self.0)
    }

    fn solver_mut(&mut self) -> &mut FilletSolver {
        &mut self.0.solver
    }

    /// `SmConstantRadiusFS::GetJacobianSize`.
    fn jacobian_size(&self) -> Result<usize> {
        <ConstantRadiusFs as FilletSolverOps>::jacobian_size(&self.0)
    }

    /// `SmConstantRadiusFS::SetupOffsetValues`.
    fn setup_offset_values(
        &mut self,
        tsect: &TsectPnt,
        offset_dist: Option<&mut f64>,
    ) -> Result<()> {
        <ConstantRadiusFs as FilletSolverOps>::setup_offset_values(&mut self.0, tsect, offset_dist)
    }

    /// `SmConstantRadiusFS::OffsetRadiiCanChange`.
    fn offset_radii_can_change(&self) -> Result<bool> {
        <ConstantRadiusFs as FilletSolverOps>::offset_radii_can_change(&self.0)
    }

    /// `SmConstantRadiusFS::LoadJacobian`.
    fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        load: &mut JacobianLoad<'_>,
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        <ConstantRadiusFs as FilletSolverOps>::load_jacobian(
            &mut self.0,
            k,
            num_equations,
            num_parameters,
            load,
            f,
            jacobian,
        )
    }

    /// `SmConstantRadiusFS::LoadInitialValues`.
    fn load_initial_values(
        &mut self,
        k: &Kernel,
        brep: Option<&mut Brep>,
        do_surf2_calcs: bool,
        rail_index: usize,
        surface1: &mut OffsetSurface,
        surface1_index: usize,
        intervals: &mut ExtentNd,
        periodicities: &mut Vec<bool>,
        guess_t: &mut Vec<f64>,
    ) -> Result<Option<InitialValues>> {
        <ConstantRadiusFs as FilletSolverOps>::load_initial_values(
            &mut self.0,
            k,
            brep,
            do_surf2_calcs,
            rail_index,
            surface1,
            surface1_index,
            intervals,
            periodicities,
            guess_t,
        )
    }

    /// `SmConstantRadiusFS::GetType`.
    fn type_code(&self) -> Result<i64> {
        Ok(CONSTANT_RADIUS_FS_TYPE)
    }

    /// `SmConstantRadiusFS::IsKindOf`.
    fn is_kind_of(&self, t: i64) -> Result<bool> {
        Ok(constant_radius_is_kind_of(t))
    }

    /// `SmConstantRadiusFS::GetSolverType`.
    fn solver_type(&self) -> Result<FilletSolverType> {
        Ok(FilletSolverType::ConstRadius)
    }
}

/// `MakeFaceBrep`'s loop orientation: `SM_OT_OPPOSITE` when the surface normal at the
/// first projection of `pnt` (`GlobalPointSolve`, `SM_SO_MINIMIZE`, `SM_EFF_ZERO`, all
/// solutions) points against `patch_normal`, else `SM_OT_SAME`.
fn loop_orientation(
    k: &Kernel,
    surface: &Surface,
    pnt: Point3,
    patch_normal: Vec3,
    op: &'static str,
) -> Result<OrientType> {
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let solutions = surface.global_point_solve::<ObjectHandle>(
        k,
        None,
        &uv_domain,
        SolverOperation::Minimize,
        pnt,
        EFF_ZERO,
        None,
        SolutionRequested::All,
    )?;
    let first = solutions
        .as_slice()
        .first()
        // != 1?
        .ok_or_else(|| patch_miss(op, CornerPatchMiss::OrientationPointOffSurface))?;
    let uv = Point2::new(first.start.param(0)?, first.start.param(1)?);

    // get Surface Normal at vertex location
    let surf_normal = surface
        .evaluate_normal(k, uv, Side::Left, Side::Left)?
        .unitize_or_z();

    // when SurfaceNormal and PatchNormal are aligned eLoopOrient = SM_OT_SAME
    Ok(if surf_normal.dot(patch_normal) < -EFF_ZERO {
        OrientType::Opposite
    } else {
        OrientType::Same
    })
}

/// `pFilletBrep->MakeFaceWithCurves(NULL, ...)`: a face on `surface` (its natural
/// domain) in the fillet B-rep's infinite region; the new face.
fn make_face(
    env: &mut CornerPatchEnv<'_, '_>,
    input: FaceCurvesInput,
    surface: Surface,
    orientation: OrientType,
    op: &'static str,
) -> Result<Option<FaceId>> {
    let fillet = env
        .fillet
        .as_mut()
        .ok_or_else(|| SolidError::invalid_input(op, NULL_DEREF))?;
    let uv_domain = surface.natural_uv_domain_with_nurb(env.k)?;
    let region = fillet.brep.infinite_region();
    let key_of = fillet.notify.key_of;
    let face_ref = |f: FaceId| key_of(EntityRef::Face(f));
    let made = make_face_with_curves(
        env.k,
        fillet.brep,
        region,
        input,
        surface,
        &uv_domain,
        orientation,
        None,
        &face_ref,
        &mut fillet.notify,
    )?;
    Ok(made.face)
}

/// `error`, a failure this module builds in place of a routine's error, keeping `cause`,
/// that routine's error (guide rule 6, #13790). Its operation, reason and status stay
/// `error`'s.
///
/// **An `error` that is not a [`SolidError::Failed`] is returned as it is and `cause` is
/// dropped**: only the record of a `Failed` holds a cause. No information is lost today:
/// every caller passes a failure built with [`Failure`], which is always a `Failed`
/// ([`re_solved`] at the two corner conversions, their `ReSolveFailed` patch misses;
/// the fillet executive's stage failures and the session's fillet body not built, a step of
/// the executive failing).
/// A new caller must pass a `Failed` too.
pub(in crate::blend) fn keeping_cause(error: SolidError, cause: SolidError) -> SolidError {
    match error {
        SolidError::Failed(failure) => (*failure).caused_by(cause).into_error(),
        other => other,
    }
}

/// The result of a corner conversion's re-solve (`ReCalcFilletGeom`, whose failure means
/// the corner cannot be converted): an unported call, a cancellation or a certificate past
/// its work budget ([`SolidError::is_unported_or_cancelled`]) passes on as it is; any other
/// error becomes `unable()`, the conversion's own failure, keeping the re-solve's error as
/// its cause ([`keeping_cause`]).
///
/// # Errors
/// As above.
pub(super) fn re_solved(result: Result<()>, unable: impl FnOnce() -> SolidError) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(e) => Err(keeping_cause(unable(), e)),
    }
}

/// What [`FilletCorner::drop_end_rib`] did with an Nx1 corner's end rib.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndRibDrop {
    /// The end rib stays.
    Kept,
    /// The end rib was deleted; the executive does a global merge (WR-303).
    GlobalMerge,
    /// The end rib was deleted in a cliff overflow and the fillet left uncut there,
    /// noted as an open end (the executive's `NoteOpenEnd`, WR-631).
    OpenEnd,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::{CPoint, NOW};

    /// #43472 review: a cap's seam is straight only where its whole segment lies on both faces.
    /// `z = y - x (x - 1/4) (x - 1/2) (x - 3/4) (x - 1)` holds the ends of the segment from the
    /// origin to (1, 0, 0) and the three points tried between them, and leaves it by up to
    /// 0.0035 between those; the plane `z = y` holds all of it.
    #[test]
    fn a_segment_on_a_surface_only_at_the_points_tried_does_not_lie_on_it() {
        let k = Kernel::default();
        // the control heights of the product, and of 0: x^i of the product's expansion, each
        // over the Bernstein basis of degree 5
        let powers = [0.0, 0.093_75, -0.781_25, 2.1875, -2.5, 1.0];
        let choose =
            |n: usize, r: usize| (0..r).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64);
        let graph = |scale: f64| {
            let net: Vec<Vec<CPoint>> = (0..=5)
                .map(|i| {
                    let h: f64 = (0..=i)
                        .map(|j| choose(i, j) / choose(5, j) * powers[j])
                        .sum();
                    [-1.0, 1.0]
                        .map(|y| CPoint {
                            x: i as f64 / 5.0,
                            y,
                            z: y - scale * h,
                            w: NOW,
                        })
                        .to_vec()
                })
                .collect();
            let knots = |d: usize| [vec![0.0; d + 1], vec![1.0; d + 1]].concat();
            Surface::from(
                BSplineSurface::from_data(5, 1, 5, 1, 11, 3, &net, &knots(5), &knots(1)).unwrap(),
            )
        };
        let (a, b) = (Point3::ZERO, Point3::new(1.0, 0.0, 0.0));
        assert!(segment_lies_on(&k, &graph(0.0), a, b, 1e-6).unwrap());
        let waved = graph(1.0);
        let domain = waved.natural_uv_domain_with_nurb(&k).unwrap();
        for share in [0.25, 0.5, 0.75] {
            let at = Point3::new(share, 0.0, 0.0);
            let drop = waved
                .drop_point::<NoObject>(&k, at, &domain, &DropPointOptions::default())
                .unwrap();
            assert!(drop.success && drop.gap < 1e-9, "{share}: {}", drop.gap);
        }
        assert!(!segment_lies_on(&k, &waved, a, b, 1e-6).unwrap());
    }

    /// tangency-labs/scx#79, krev: an End's patch is built on its face's analytic only where
    /// its face builds there; a face that does not build on it (forced here) is built on the
    /// spline copy main builds it on, never refused for it. A copy that is already the
    /// spline's is not tried; a cancelled trial stops the blend.
    #[test]
    fn an_end_patch_that_does_not_build_on_its_face_s_analytic_takes_the_spline_copy() {
        use crate::math::Vec2;
        let k = Kernel::default();
        let mut plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0),
        );
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        let spline = Surface::from(
            crate::blend::fillet_section::station::as_b_spline(&k, &plane)
                .unwrap()
                .unwrap()
                .into_owned(),
        );
        assert!(matches!(spline.kind(), SurfaceKind::BSpline(_)));
        let is_plane = |s: &Surface| matches!(s.kind(), SurfaceKind::Plane(_));
        let failed = || SolidError::invalid_input("test", "the face does not build");
        // builds on the analytic: the analytic
        let got = end_patch_choice(spline.clone(), plane.clone(), |_| Ok(true)).unwrap();
        assert!(is_plane(&got));
        // forced not to build, or to fail building: the copy
        let got = end_patch_choice(spline.clone(), plane.clone(), |_| Ok(false)).unwrap();
        assert!(!is_plane(&got));
        let got = end_patch_choice(spline.clone(), plane.clone(), |_| Err(failed())).unwrap();
        assert!(!is_plane(&got));
        // the copy itself: no trial
        let got = end_patch_choice(spline.clone(), spline.clone(), |_| {
            panic!("no trial of the copy")
        })
        .unwrap();
        assert!(!is_plane(&got));
        // a cancelled trial stops the blend
        let stopped = end_patch_choice(spline, plane, |_| Err(SolidError::cancelled("test")));
        assert!(stopped.is_err_and(|e| e.is_unported_or_cancelled()));
    }

    /// rev-51: a cancel met in the trial of an End's patch on its face's analytic stops the
    /// blend with `Cancelled`, whatever the trial's face builder reports (here the corner has no
    /// edges, so the face is not made at all): never `false`, which would build the patch on
    /// the spline copy. Uncancelled, the same failed trial is `false`. The corner's surfaces are
    /// as they were after either.
    #[test]
    fn a_cancel_met_in_the_end_patch_trial_is_a_cancel() {
        use crate::blend::fillet_corner::p3::IndexedSolvers;
        use crate::geom::attribute::AttributeStore;
        use crate::topology::topology::NotifyRecords;
        let plane = {
            let mut p = Plane::new(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                crate::math::Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0),
            );
            p.make_nurb().unwrap();
            Surface::from(p)
        };
        let trial = |cancelled: bool| {
            let token = crate::kernel::CancelToken::new();
            if cancelled {
                token.cancel();
            }
            let mut k = Kernel {
                cancel: Some(token),
                ..Kernel::default()
            };
            let target = Brep::new_with_infinite_region().unwrap();
            let mut pseudo = FilletBrep::new();
            let mut fillet = Brep::new_with_infinite_region().unwrap();
            let (mut records, mut attributes) = (NotifyRecords::new(), AttributeStore::default());
            let mut made = CornerFilletBrep {
                brep: &mut fillet,
                notify: edge::NotifyEnv {
                    records: &mut records,
                    attributes: &mut attributes,
                    context: None,
                    key_of: &scratch_key_of,
                },
            };
            let mut note = |_: &FilletCorner| {};
            let solvers: Vec<FilletSolver> = Vec::new();
            let store = IndexedSolvers(&solvers);
            let mut env = CornerPatchEnv {
                k: &mut k,
                target: &target,
                pseudo: &mut pseudo,
                solvers: &store,
                fillet: Some(&mut made),
                note_face_error: &mut note,
            };
            let mut corner =
                FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
            let got = corner.end_patch_builds_on(&mut env, &plane);
            assert!(corner.surfaces.is_empty() && corner.surface_faces.is_empty());
            got
        };
        assert!(
            matches!(trial(true), Err(SolidError::Cancelled { .. })),
            "{:?}",
            trial(true)
        );
        assert!(matches!(trial(false), Ok(false)), "{:?}", trial(false));
    }

    /// rev-51 (CodeRabbit): the search for the face's analytic under an End's patch stops the
    /// blend when it is cancelled, never builds the patch on the copy for it; any other failure
    /// of the search leaves main's spline copy, and a patch the analytic does not hold too.
    #[test]
    fn a_cancelled_search_for_the_end_patch_s_analytic_stops_the_blend() {
        let k = Kernel::default();
        let mut plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            crate::math::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0),
        );
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        let spline = Surface::from(
            crate::blend::fillet_section::station::as_b_spline(&k, &plane)
                .unwrap()
                .unwrap()
                .into_owned(),
        );
        let is_plane = |s: &Surface| matches!(s.kind(), SurfaceKind::Plane(_));
        let stopped = settle_end_patch(Err(SolidError::cancelled("test")), spline.clone());
        assert!(stopped.is_err_and(|e| e.is_unported_or_cancelled()));
        let failed = SolidError::invalid_input("test", "the drop failed");
        assert!(!is_plane(
            &settle_end_patch(Err(failed), spline.clone()).unwrap()
        ));
        assert!(!is_plane(
            &settle_end_patch(Ok(None), spline.clone()).unwrap()
        ));
        assert!(is_plane(
            &settle_end_patch(Ok(Some(plane)), spline).unwrap()
        ));
    }

    #[test]
    fn edge_failure_retains_completed_prefix_and_reads_live_merge_flag() {
        use crate::blend::fillet_geom::p1::FilletCornerId;
        let mut pseudo = FilletBrep::new();
        let start = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
        let end = pseudo
            .brep_mut()
            .add_vertex(Point3::new(1.0, 0.0, 0.0))
            .unwrap();
        let mut edges = Vec::new();
        for _ in 0..3 {
            let edge = pseudo
                .new_fillet_edge(start, end, Some(FilletCornerId(0)))
                .unwrap();
            pseudo
                .fillet_edge_mut(edge)
                .unwrap()
                .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
            let record = pseudo.brep_mut().edge_mut(edge).unwrap();
            record.curve = Some(Curve::from(
                BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::new(1.0, 0.0, 0.0))
                    .unwrap(),
            ));
            record.interval = Extent1d::from_min_max(5.0, 6.0);
            edges.push(edge);
        }
        let mut corner = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        corner.edges.clone_from(&edges);
        let mut context = (pseudo, Vec::new(), true);
        let result = corner.calc_corner_edge_geom_with(
            &mut context,
            |(_, visited, global_merge), _, edge| {
                visited.push(edge);
                if edge == edges[1] {
                    *global_merge = false;
                    return Err(SolidError::sm_err("defined edge failure"));
                }
                Ok(())
            },
            |(_, _, global_merge)| *global_merge,
            |(pseudo, _, _)| pseudo,
            |_, _| Ok(()),
        );
        let e = result.unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::EdgeGeometryNotCalculated
            )),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(context.1, edges[..2]);
        assert_eq!(
            context.0.fillet_edge(edges[0]).unwrap().status(),
            FilStatus::Processed
        );
        assert_ne!(
            context.0.fillet_edge(edges[1]).unwrap().status(),
            FilStatus::Processed
        );
        assert_ne!(
            context.0.fillet_edge(edges[2]).unwrap().status(),
            FilStatus::Processed
        );
        assert_eq!(
            context.0.brep().edge(edges[0]).unwrap().interval,
            Extent1d::from_min_max(0.0, 1.0)
        );
        assert_eq!(
            context.0.brep().edge(edges[1]).unwrap().interval,
            Extent1d::from_min_max(5.0, 6.0)
        );
        assert_eq!(corner.edges, edges);
    }

    #[test]
    fn vertex_geometry_failure_retains_completed_prefix_and_stops_law_adjustment() {
        use crate::blend::fillet_geom::p1::FilletVertex;

        let k = Kernel::default();
        let mut pseudo = FilletBrep::new();
        let first = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
        let second = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
        let third = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
        for vertex in [first, second, third] {
            pseudo.insert_fillet_vertex(vertex, FilletVertex::new(&k, None));
        }
        let mut corner = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        corner.vertices = vec![first, second, third];
        corner.set_calc_as_const_rad(true);
        let mut context = (pseudo, Vec::new(), false);
        let result = corner.calc_corner_vert_geom_with(
            &mut context,
            |(pseudo, _, _), vertex| Ok(pseudo.fillet_vertex(vertex)?.is_processed()),
            |(pseudo, visited, _), vertex| {
                visited.push(vertex);
                if vertex == second {
                    return Err(SolidError::null_pointer("defined calculator failure"));
                }
                pseudo
                    .fillet_vertex_mut(vertex)?
                    .set_status(FilStatus::Processed);
                Ok(())
            },
            |(_, _, adjusted), _, _| {
                *adjusted = true;
                Ok(())
            },
        );
        let e = result.unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::VertexGeometryNotCalculated
            )),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(context.1, [first, second]);
        assert!(context.0.fillet_vertex(first).unwrap().is_processed());
        assert!(!context.0.fillet_vertex(second).unwrap().is_processed());
        assert!(!context.0.fillet_vertex(third).unwrap().is_processed());
        assert!(!context.2);
    }

    /// Calculator errors: a refusal, a stage failure (a defect), a solidcore-side failure
    /// and a bare status (no class).
    fn calculator_errors() -> [SolidError; 4] {
        use crate::error::blend::BlendFailure;
        [
            SolidError::blend(
                "calculator",
                BlendFailure::NoRoom(crate::blend::fillet_executive::NoRoomReason::BallDoesNotFit),
            ),
            SolidError::blend("calculator", BlendFailure::StageFailed),
            SolidError::PreparationRequired {
                operation: "calculator",
            },
            SolidError::sm_err("calculator"),
        ]
    }

    /// `e` is the corner failure `operation` reports as the patch miss `miss`, as before
    /// its cause was kept (the same operation and status), now with `cause` as its cause:
    /// its class is the cause's (#13790).
    fn assert_corner_failure_keeps(
        e: &SolidError,
        operation: &str,
        miss: CornerPatchMiss,
        cause: &SolidError,
    ) {
        use crate::error::blend::BlendFailure;
        assert_eq!(e.operation(), operation, "{e:?}");
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(miss)),
            "{e:?}"
        );
        assert_eq!(e.sm_status(), Some(SM_ERR), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR), "{e:?}");
        assert_eq!(e.kind(), crate::error::kind_of_status(SM_ERR), "{e:?}");
        assert_eq!(e.cause(), Some(cause), "{e:?}");
        let source = std::error::Error::source(e.failure().unwrap()).map(ToString::to_string);
        assert_eq!(source, Some(cause.to_string()));
        assert_eq!(
            e.to_string(),
            format!("{operation}: failed: {miss:?}; caused by {cause}")
        );
        assert_eq!(e.is_refusal(), cause.is_refusal(), "{e:?}");
        assert_eq!(e.is_defect(), cause.is_defect(), "{e:?}");
        assert_eq!(e.sized(), cause.sized(), "{e:?}");
        assert_eq!(e.is_port_failure(), cause.is_port_failure(), "{e:?}");
    }

    /// A corner vertex whose calculation fails is reported as before, keeping the
    /// calculator's error as its cause.
    #[test]
    fn a_failed_corner_vertex_keeps_the_calculators_error() {
        for cause in calculator_errors() {
            assert_corner_failure_keeps(
                &corner_vertex_failure(&cause),
                OP_VERT_GEOM,
                CornerPatchMiss::VertexGeometryNotCalculated,
                &cause,
            );
        }
        // the class the cause gives: a refusal under it reads as the refusal, a stage
        // failure as a defect, a solidcore-side failure as no status answer; a bare status
        // leaves it unclassed, as it was without its cause
        let [refusal, stage, port, bare] =
            calculator_errors().map(|cause| corner_vertex_failure(&cause));
        assert!(refusal.is_refusal() && !refusal.is_defect() && refusal.sized());
        assert!(refusal.is_status_answer());
        assert!(stage.is_defect() && !stage.is_refusal() && stage.is_status_answer());
        assert!(port.is_port_failure() && !port.is_status_answer());
        assert!(!port.is_defect() && !port.is_refusal());
        assert!(!bare.is_defect() && !bare.is_refusal() && bare.is_status_answer());
    }

    /// The corner vertex failure of a calculator that fails with `cause`.
    fn corner_vertex_failure(cause: &SolidError) -> SolidError {
        use crate::blend::fillet_geom::p1::FilletVertex;

        let k = Kernel::default();
        let mut pseudo = FilletBrep::new();
        let vertex = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
        pseudo.insert_fillet_vertex(vertex, FilletVertex::new(&k, None));
        let mut corner = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        corner.vertices = vec![vertex];
        corner
            .calc_corner_vert_geom_with(
                &mut pseudo,
                |pseudo, vertex| Ok(pseudo.fillet_vertex(vertex)?.is_processed()),
                |_, _| Err(cause.clone()),
                |_, _, _| Ok(()),
            )
            .unwrap_err()
    }

    /// A corner edge whose calculation fails, outside a global merge, is reported as
    /// before, keeping the calculator's error as its cause.
    #[test]
    fn a_failed_corner_edge_keeps_the_calculators_error() {
        use crate::blend::fillet_geom::p1::FilletCornerId;

        for cause in calculator_errors() {
            let mut pseudo = FilletBrep::new();
            let start = pseudo.brep_mut().add_vertex(Point3::ZERO).unwrap();
            let end = pseudo
                .brep_mut()
                .add_vertex(Point3::new(1.0, 0.0, 0.0))
                .unwrap();
            let edge = pseudo
                .new_fillet_edge(start, end, Some(FilletCornerId(0)))
                .unwrap();
            let mut corner =
                FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
            corner.edges = vec![edge];
            let e = corner
                .calc_corner_edge_geom_with(
                    &mut pseudo,
                    |_, _, _| Err(cause.clone()),
                    |_| false,
                    |pseudo| pseudo,
                    |_, _| Ok(()),
                )
                .unwrap_err();
            assert_corner_failure_keeps(
                &e,
                OP_EDGE_GEOM,
                CornerPatchMiss::EdgeGeometryNotCalculated,
                &cause,
            );
        }
    }

    /// A cap that stops at the end face's corner: whichever fails, the rib's piece past the
    /// corner (calculated first) or an edge of the cap, the corner fails and keeps the
    /// calculator's error. A global merge drops neither edge: the other would be left alone.
    #[test]
    fn a_failed_edge_of_a_short_cap_fails_its_corner_under_a_global_merge() {
        use crate::blend::fillet_geom::p1::FilletCornerId;

        for cause in calculator_errors() {
            for foot_fails in [true, false] {
                let mut pseudo = FilletBrep::new();
                let mut edges = Vec::new();
                for x in [0.0, 1.0] {
                    let (from, to) = (Point3::new(x, 0.0, 0.0), Point3::new(x + 1.0, 0.0, 0.0));
                    let start = pseudo.brep_mut().add_vertex(from).unwrap();
                    let end = pseudo.brep_mut().add_vertex(to).unwrap();
                    let edge = pseudo
                        .new_fillet_edge(start, end, Some(FilletCornerId(0)))
                        .unwrap();
                    pseudo
                        .fillet_edge_mut(edge)
                        .unwrap()
                        .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
                    let line = BSplineCurve::create_line_segment(3, from, to).unwrap();
                    pseudo.brep_mut().edge_mut(edge).unwrap().curve = Some(Curve::from(line));
                    edges.push(edge);
                }
                let (rib, foot) = (edges[0], edges[1]);
                let failing = if foot_fails { foot } else { rib };
                let mut corner =
                    FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
                corner.edges = vec![rib];
                corner.foot_ribs = vec![foot];
                let e = corner
                    .calc_corner_edge_geom_with(
                        &mut pseudo,
                        |_, _, edge| {
                            if edge == failing {
                                return Err(cause.clone());
                            }
                            Ok(())
                        },
                        |_| true,
                        |pseudo| pseudo,
                        |_, _| panic!("no edge of the cap may be deleted"),
                    )
                    .unwrap_err();
                assert_corner_failure_keeps(
                    &e,
                    OP_EDGE_GEOM,
                    CornerPatchMiss::EdgeGeometryNotCalculated,
                    &cause,
                );
                assert_eq!((corner.edges, corner.foot_ribs), (vec![rib], vec![foot]));
            }
        }
    }

    /// Work that was stopped at the rib's piece past the corner passes on as it is: it says
    /// nothing about the corner, so no fallback may read it as a corner that can't be made.
    #[test]
    fn stopped_work_at_a_short_cap_passes_on_unchanged() {
        for stopped in [
            SolidError::Cancelled {
                operation: "calculator",
            },
            SolidError::FaceTrimsUnavailable {
                operation: "calculator",
                entity: EntityRef::Face(FaceId::from_index(0)),
            },
        ] {
            let mut pseudo = FilletBrep::new();
            let start = pseudo
                .brep_mut()
                .add_vertex(Point3::new(0.0, 0.0, 0.0))
                .unwrap();
            let end = pseudo
                .brep_mut()
                .add_vertex(Point3::new(1.0, 0.0, 0.0))
                .unwrap();
            let foot = pseudo.new_fillet_edge(start, end, None).unwrap();
            let mut corner =
                FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
            corner.foot_ribs = vec![foot];
            let e = corner
                .calc_corner_edge_geom_with(
                    &mut pseudo,
                    |_, _, _| Err(stopped.clone()),
                    |_| true,
                    |pseudo| pseudo,
                    |_, _| panic!("no edge of the cap may be deleted"),
                )
                .unwrap_err();
            assert_eq!(e.operation(), "calculator", "{e:?}");
            assert!(e.is_unported_or_cancelled(), "{e:?}");
            assert_eq!(e.blend_failure(), None, "{e:?}");
        }
    }

    /// An end face that `make_face_brep` does not make is reported as before (`SM_ERR`),
    /// keeping the face builder's error as its cause (rule 6).
    #[test]
    fn an_end_face_not_made_keeps_the_face_builders_error() {
        for cause in calculator_errors() {
            assert_corner_failure_keeps(
                &end_face_not_made(cause.clone()),
                OP_END_PATCH,
                CornerPatchMiss::FaceNotMade,
                &cause,
            );
        }
    }

    /// A calculator error whose own cause chain holds a cancellation: the corner failure
    /// keeps it, so the failure is no longer a status answer (it was one without its
    /// cause), while its status and class stay as the outer error reports them.
    #[test]
    fn a_failed_corner_vertex_over_a_cancellation_is_no_status_answer() {
        let cancelled = SolidError::Cancelled {
            operation: "re-solve",
        };
        let cause = Failure::new(
            "calculator",
            BlendFailure::Failed("the calculation stopped"),
        )
        .caused_by(cancelled.clone())
        .into_error();
        // the site passes on only a cancellation itself, not one beneath another error
        assert!(!cause.is_unported_or_cancelled());
        let e = corner_vertex_failure(&cause);
        assert_corner_failure_keeps(
            &e,
            OP_VERT_GEOM,
            CornerPatchMiss::VertexGeometryNotCalculated,
            &cause,
        );
        assert_eq!(e.root_cause(), &cancelled);
        assert_eq!(e.sm_status(), Some(SM_ERR));
        assert!(!e.is_status_answer(), "{e:?}");
        assert!(!e.is_port_failure() && !e.is_defect() && !e.is_refusal());
    }

    /// A constant-radius conversion whose re-solve fails is reported as before (the
    /// failure `unable` builds, here the conversion's named miss), keeping the
    /// re-solve's error as its cause; an unported call, a cancellation or a certificate
    /// past its budget passes on as it is, and a re-solve that succeeds goes on.
    #[test]
    fn a_failed_constant_radius_re_solve_keeps_its_error() {
        let miss = CornerPatchMiss::ConstantRadiusReSolveFailed;
        let sm_err = || patch_miss(OP_CONST_RAD, miss);
        for cause in calculator_errors() {
            let e = re_solved(Err(cause.clone()), sm_err).unwrap_err();
            assert_corner_failure_keeps(&e, OP_CONST_RAD, miss, &cause);
        }
        assert_eq!(re_solved(Ok(()), sm_err), Ok(()));
        for passed in [
            SolidError::unported("ReCalcFilletGeom", "blend.fillet_geom_p3"),
            SolidError::Cancelled {
                operation: "re-solve",
            },
        ] {
            assert_eq!(re_solved(Err(passed.clone()), sm_err), Err(passed));
        }
        // an error without a record has no cause to keep (no caller passes one)
        let bare = SolidError::sm_err(OP_CONST_RAD);
        assert_eq!(
            keeping_cause(bare.clone(), SolidError::sm_err("re-solve")),
            bare
        );
    }

    /// `SqueezeEdge` moves one rail vertex use at a time: a closed rail at the vertex to
    /// delete keeps its other end there when the loop stops with `SM_ERR` at a non-rail
    /// edge that is not the corner's (reviewer's scenario: rail use, missing edge, rail
    /// use).
    #[test]
    fn squeeze_moves_one_end_of_a_closed_rail_per_vertex_use() {
        use crate::blend::fillet_geom::p1::{FilletEdge, FilletVertex};
        use crate::topology::{Edgeuse, EdgeuseOwner, Vertexuse, VertexuseOwner};

        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let b = fb.brep_mut();
        let d = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let kv = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let rail = b.add_edge(d, d).unwrap();
        let squeezed = b.add_edge(d, kv).unwrap();
        let add_eu = |b: &mut Brep, e: EdgeId, orientation: OrientType, at: VertexId| {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    owner: EdgeuseOwner::Unknown,
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(at),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            b.vertex_mut(at).unwrap().vertexuses.push(vu);
            vu
        };
        // the deleted vertex's uses in order: the rail's first use, the squeezed (non-rail,
        // not the corner's) edge's use, the rail's second use
        let r0_vu = add_eu(b, rail, OrientType::Same, d);
        let _s0_vu = add_eu(b, squeezed, OrientType::Same, d);
        let r1_vu = add_eu(b, rail, OrientType::Opposite, d);
        let _s1_vu = add_eu(b, squeezed, OrientType::Opposite, kv);
        let mut fv = FilletVertex::new(&k, None);
        fv.set_status(FilStatus::ToBeDeleted);
        fb.insert_fillet_vertex(d, fv);
        fb.insert_fillet_vertex(kv, FilletVertex::new(&k, None));
        let mut fe = FilletEdge::with_corner(None);
        fe.set_fillet_edge_type(FilletEdgeType::Rail);
        fb.insert_fillet_edge(rail, fe);
        fb.insert_fillet_edge(squeezed, FilletEdge::with_corner(None));
        fb.add_edge(rail);
        fb.add_edge(squeezed);

        let mut c = FilletCorner::new(FilletCornerKind::NByTwo, None, None, None, 1e-3, 0.1);
        c.vertices = vec![d, kv];
        // the corner's edge list lacks the squeezed edge: SM_ERR at its vertex use
        let r = c.squeeze_edge(&mut fb, squeezed);
        let e = r.unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerInputInvalid {
                input: CornerInput::EdgeNotInCorner,
                entity: Some(EntityRef::Edge(squeezed)),
            }),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        let b = fb.brep();
        assert_eq!(b.edge(rail).unwrap().vertices, [kv, d]);
        assert_eq!(b.vertexuse(r0_vu).unwrap().vertex, Some(kv));
        assert_eq!(b.vertexuse(r1_vu).unwrap().vertex, Some(d));
        assert_eq!(b.vertex(d).unwrap().vertexuses.len(), 2);
        assert_eq!(b.vertex(kv).unwrap().vertexuses.len(), 2);
    }
    /// `CheckAndFixDegeneracy` refines a vertex's UV point only with a computed one, as
    /// the fork does (tangency-labs/smlib 66b02de) and the default kernel now does: a
    /// degenerate corner whose rail's original face has no surface (the projection fails
    /// with `SM_ERR_NULL_POINTER`) still merges, keeps the UV position it had, is marked
    /// degenerate and returns `TRUE`. Upstream wrote `SM_UNDEF_DOUBLE` there.
    #[test]
    fn degeneracy_fix_ignores_a_failed_uv_projection() {
        use crate::blend::fillet_geom::p1::{
            FilletEdge, FilletEdgeuse, FilletGeom, FilletGeomType, FilletVertex, FilletVertexuse,
        };
        use crate::topology::{
            Edgeuse, EdgeuseOwner, Face, Faceuse, Loopuse, Vertexuse, VertexuseOwner,
        };

        let mut k = Kernel::default();
        let corner_pnt = Point3::new(1.0, 2.0, 3.0);

        // the filleted B-rep: the corner vertex, used by a loop edge use of a face without
        // surface
        let mut target = Brep::default();
        let shell = target.add_shell().unwrap();
        let face = target.add_face_record(Face::new(shell)).unwrap();
        let fu = target
            .add_faceuse_record(Faceuse {
                shell: Some(shell),
                face: Some(face),
                ..Faceuse::default()
            })
            .unwrap();
        target.face_mut(face).unwrap().faceuse = Some(fu);
        let lu = target
            .add_loopuse_record(Loopuse {
                faceuse: Some(fu),
                ..Loopuse::default()
            })
            .unwrap();
        let cv = target.add_vertex(corner_pnt).unwrap();
        let teu = target
            .add_edgeuse_record(Edgeuse {
                owner: EdgeuseOwner::Loopuse(Some(lu)),
                ..Edgeuse::default()
            })
            .unwrap();
        let tvu = target
            .add_vertexuse_record(Vertexuse {
                vertex: Some(cv),
                owner: VertexuseOwner::Edgeuse(Some(teu)),
                ..Vertexuse::default()
            })
            .unwrap();
        target.edgeuse_mut(teu).unwrap().vertexuse = Some(tvu);
        target.vertex_mut(cv).unwrap().vertexuses.push(tvu);

        // the pseudo B-rep: one processed corner vertex at the corner point, the end of a
        // rail on that face whose edge use's geometry has the solver
        let mut fb = FilletBrep::new();
        let g = {
            let mut g = FilletGeom::new(&k, None, FilletGeomType::Default).unwrap();
            g.solver = Some(FilletSolverId(0));
            fb.add_geom(g)
        };
        let b = fb.brep_mut();
        let fv0 = b.add_vertex(corner_pnt).unwrap();
        let far = b.add_vertex(Point3::new(5.0, 0.0, 0.0)).unwrap();
        let rail = b.add_edge(fv0, far).unwrap();
        let eu = b
            .add_edgeuse_record(Edgeuse {
                edge: Some(rail),
                ..Edgeuse::default()
            })
            .unwrap();
        let vu = b
            .add_vertexuse_record(Vertexuse {
                vertex: Some(fv0),
                owner: VertexuseOwner::Edgeuse(Some(eu)),
                ..Vertexuse::default()
            })
            .unwrap();
        b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
        b.edge_mut(rail).unwrap().edgeuses.push(eu);
        b.vertex_mut(fv0).unwrap().vertexuses.push(vu);
        let mut fv = FilletVertex::new(&k, None);
        fv.set_status(FilStatus::Processed);
        fb.insert_fillet_vertex(fv0, fv);
        fb.insert_fillet_vertex(far, FilletVertex::new(&k, None));
        let mut fe = FilletEdge::with_corner(None);
        fe.set_fillet_edge_type(FilletEdgeType::Rail);
        fe.orig_face = Some(face);
        fb.insert_fillet_edge(rail, fe);
        fb.insert_fillet_edgeuse(
            eu,
            FilletEdgeuse {
                fillet_geom: Some(g),
            },
        );
        fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
        let original_uv = Point2::new(4.0, 5.0);
        *fb.fillet_vertexuse_mut(vu)
            .unwrap()
            .tsect_pnt_mut()
            .uv_pos_mut(SrfIndex::First) = original_uv;

        let solvers = [FilletSolver::new(1e-3, 1e-3, 0.01)];
        let mut exec = FilletExecutiveData::default();
        let mut c = FilletCorner::new(FilletCornerKind::NByTwo, Some(cv), None, None, 1e-3, 0.1);
        c.vertices = vec![fv0];
        let r = {
            let mut env = CornerEnv {
                k: &mut k,
                target: &mut target,
                pseudo: &mut fb,
                exec: &mut exec,
                corner: None,
                solvers: &mut [],
                fillet: None,
            };
            c.check_and_fix_degeneracy(&mut env, &solvers)
        };
        // fork 66b02de: only a computed UV point refines the position, and the
        // corner is still degenerate
        assert!(vertexuse::compute_uv_point(&k, &mut target, tvu, true).is_err());
        assert!(r.unwrap());
        assert!(c.degenerate);
        assert_eq!(c.vertices, vec![fv0]);
        let tp = fb.fillet_vertexuse(vu).unwrap().tsect_pnt();
        assert_eq!(tp.uv_pos(SrfIndex::First), original_uv);
        assert_eq!(
            fb.fillet_vertex(fv0).unwrap().fillet_vertex_type(),
            FilletVertexType::OnVertex
        );
    }
    use crate::error::SM_ERR;

    #[test]
    fn planar_surface_point_counts() {
        let k = Kernel::default();
        let p = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ];
        assert!(create_planar_surface(&k, &p[..3], 0.0).is_ok());
        assert!(create_planar_surface(&k, &p, 0.0).is_ok());
        let e = create_planar_surface(&k, &p[..2], 0.0).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerPatchNotMade(
                CornerPatchMiss::PlanarPatchPointCount { points: 2 }
            )),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        let line = [p[0], p[1], Point3::new(2.0, 0.0, 0.0)];
        assert!(create_planar_surface(&k, &line, 0.0).is_err());
    }

    #[test]
    fn audit_483_corner_tangency_is_none_without_a_tangent() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let v = edge::start_vertex(&b, e).unwrap().unwrap();
        let curve = Curve::from(BSplineCurve::default());
        b.edge_mut(e).unwrap().curve = Some(curve.clone());
        let _evaluation_fails = curve
            .evaluate(&k, b.edge(e).unwrap().interval.min(), 1, true, true)
            .unwrap_err();
        // fork 66b02de: a tangent that cannot be evaluated is no tangency (upstream
        // tested the unset SM_UNDEF_DOUBLE tangents, about 1e-61, shorter than
        // SM_EFF_ZERO, and found none either)
        assert_eq!(
            test_g1_continuity(&k, &b, Some(v), Some(e), Some(e), 2.0).unwrap(),
            (false, None)
        );
        assert_eq!(
            test_g1_continuity(&k, &b, None, Some(e), Some(e), 2.0).unwrap(),
            (false, None)
        );
        // Degenerate but successfully evaluated tangents are a valid false result.
        b.edge_mut(e).unwrap().curve =
            Some(BSplineCurve::create_point_curve(Vec3::ZERO).unwrap().into());
        assert_eq!(
            test_g1_continuity(&k, &b, Some(v), Some(e), Some(e), 2.0).unwrap(),
            (false, None)
        );
    }

    #[test]
    fn fillet_radius_quarter_turn() {
        // normals at right angles, points sqrt(2) apart: radius 1, span PI/2
        let (r, a) = fillet_radius(
            Point3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            -1.0,
        )
        .unwrap();
        assert!((a - PI / 2.0).abs() < 1e-12);
        assert!((r - 1.0).abs() < 1e-12);
    }

    #[test]
    fn missing_inputs() {
        let b = Brep::default();
        let k = Kernel::default();
        assert_eq!(
            test_g1_continuity(&k, &b, None, None, None, 1.0).unwrap(),
            (false, None)
        );
        assert_eq!(face_by_two_edgeuses(&b, None, None, None).unwrap(), None);
        let k = Kernel::default();
        assert!(create_srf_of_revolution(&k, &[], 0, 0.0).is_err());
    }

    /// A corner loop of a quarter circle, `(1, 0, 0)` to `(0, 1, 0)` about Z, and two
    /// lazy lines (`Line::from_points`, no NURB yet, as upstream's two-point `SmLine`):
    /// `(0, 1, 0)`–`(0, 0, 1)` after the arc and the generator `(0, 0, 1)`–`(1, 0, 0)`
    /// before it. The generator revolved about the arc's axis is the cone
    /// `sqrt(x² + y²) + z = 1`, and the line after the arc lies on it.
    #[test]
    fn a_lazy_line_generator_fills_a_corner_by_revolution() {
        for fixes in [
            crate::kernel::UpstreamFixes::default(),
            crate::kernel::UpstreamFixes::all(),
        ] {
            let k = Kernel {
                fixes,
                ..Kernel::default()
            };
            let h = 0.5_f64.sqrt();
            let arc = crate::curve::ellipse::Ellipse::circle_from_3_points(
                &k,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(h, h, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                3,
                false,
            )
            .unwrap();
            let after =
                Line::from_points(Point3::new(0.0, 1.0, 0.0), Point3::new(0.0, 0.0, 1.0), 3);
            let gen = Line::from_points(Point3::new(0.0, 0.0, 1.0), Point3::new(1.0, 0.0, 0.0), 3);
            assert!(gen.base().gw_nurb().is_none());
            let curves = [Curve::from(arc), Curve::from(after), Curve::from(gen)];
            let s = create_srf_of_revolution(&k, &curves, 0, 1e-6).unwrap();
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            for (fu, fv) in [(0.25, 0.5), (0.5, 0.25), (0.75, 0.75)] {
                let uv = Point2::new(
                    dom.min().x + fu * (dom.max().x - dom.min().x),
                    dom.min().y + fv * (dom.max().y - dom.min().y),
                );
                let p = s.evaluate_point(&k, uv).unwrap();
                let on = det::hypot(p.x, p.y) + p.z - 1.0;
                assert!(on.abs() <= 1e-9, "{p:?} is {on:e} off the cone");
            }
        }
    }
}
