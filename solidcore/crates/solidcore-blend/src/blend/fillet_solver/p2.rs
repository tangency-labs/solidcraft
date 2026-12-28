//! Fillet solver, part 2: analytic fillet geometry (cylinder, cone, torus), the
//! plane, rail/edge-use and rail/rail point solves, the cliff roll-over side
//! geometry, corner lookup and error recording.
//!
//! Upstream: `source/SMLib/src/SmFilletSolver.cpp`, `source/SMLib/inc/SmFilletSolver.h`.
//!
//! | Rust                                                     | Upstream                                     |
//! |----------------------------------------------------------|----------------------------------------------|
//! | [`FilletSolver::fillet_corner`]                          | `SmFilletSolver::GetFilletCorner`            |
//! | [`FilletSolver::calc_cylinder_fillet_geom`], [`FilletSolver::cylinder_fillet_geom_parts`] | `SmFilletSolver::CalcCylinderFilletGeom` |
//! | [`FilletSolver::calc_cone_fillet_geom`], [`FilletSolver::cone_fillet_geom_parts`]         | `SmFilletSolver::CalcConeFilletGeom`     |
//! | [`FilletSolver::calc_torus_fillet_geom`], [`FilletSolver::torus_fillet_geom_parts`]       | `SmFilletSolver::CalcTorusFilletGeom`    |
//! | [`FilletSolver::calc_line_spine_fillet_geom`]            | `SmFilletSolver::CalcLineSpineFilletGeom` (fork) |
//! | [`FilletSolver::calc_circle_spine_fillet_geom`]          | `SmFilletSolver::CalcCircleSpineFilletGeom` (fork) |
//! | [`FilletSolver::calc_ball_triangle_fillet_geom`], [`FilletSolver::ball_triangle_fillet_geom_parts`] | none (solidcore #2403) |
//! | [`FilletSolver::point_on_plane_solve`]                   | `SmFilletSolver::PointOnPlaneSolve`          |
//! | [`FilletSolver::rail_edgeuse_intersect`]                 | `SmFilletSolver::RailEdgeuseIntersect`       |
//! | [`FilletSolver::rail_rail_intersect`]                    | `SmFilletSolver::RailRailIntersect`          |
//! | [`find_rollover_side_edge`]                              | `sm_FindRolloverSideEdge` (static)           |
//! | `rolls_over_tangent_edge` (private)                      | none (#2406)                                 |
//! | [`FilletSolver::create_cliff_roll_over_side_fg`]         | `SmFilletSolver::CreateCliffRollOverSideFG`  |
//! | [`FilletSolver::record_fillet_error`], [`FilletSolver::record_fillet_error_in`], [`SolverErrorObject`] | `SmFilletSolver::RecordFilletError` |
//!
//! Deviations:
//! - **Methods of p1's solver.** Everything here is a method of p1's [`FilletSolver`];
//!   methods that call a virtual take the solver as `&mut dyn FilletSolverOps` (as
//!   p1's `ComputeSurfaceValues`). The p1 function objects are wrapped privately into
//!   [`EvalNFunctions`] for [`LocalSolveNd`].
//! - **Fillet geometries.** The ported `SmFilletGeom`, `SmFilletEdge`, `SmFilletVertex`
//!   and the other pseudo-B-rep records (`blend.fillet_geom_p1`/`_p2`/`_p5`/`_p6`) live
//!   in the [`FilletBrep`] the executive owns (`SmFilletExecutive::GetPseudoBrep`): the
//!   methods that reach it take it as `pseudo`, and the solver's `SmFilletGeom*`s are
//!   [`FilletGeomId`]s of it (as in `blend.fillet_solver_p1`). `CreateCliffRollOverSideFG`
//!   calls [`FilletBrep::make_fillet_edge`] and [`FilletBrep::calc_edge_on_edge`], and
//!   links its new rail's edge uses directly onto the pseudo-B-rep arena record
//!   (`PreInsert`/`PostInsert`, as `blend.fillet_geom_p5` does). `RecordFilletError`
//!   records into the caller's [`ErrorInfo`] via [`FilletSolver::record_fillet_error_in`]
//!   ([`FilletSolver::record_fillet_error`] returns [`SolidError::Unported`] when the
//!   caller holds no `ErrorInfo`). The
//!   analytic `Calc*FilletGeom` methods build the fillet surface, rail curves and centre
//!   line first ([`FilletGeomParts`], `*_fillet_geom_parts`) and then store them into
//!   the fillet geometry (`m_pFilletSurface`, `SmFilletEdge::SetCurve`, `SetInterval`,
//!   `m_pCenterLineCurve`); upstream interleaves the two, which changes only the fillet
//!   geometry's state on a failure. The centre line is stored as the `SmBSplineCurve`
//!   part of the `SmLine` upstream builds.
//! - **Arguments.** Out-params become return values (`rbFoundSolution` /
//!   `rbFoundIntersection` the returned `bool` / `Option`); `SmContext` is the
//!   [`Kernel`]; `SmFilletErrorType` is [`FilletErrorType`] (or its raw value on
//!   [`FilletSolver::record_fillet_error`]); `SmFilletCorner*` is
//!   `blend.fillet_geom_p1`'s opaque [`FilletCornerId`].
//! - **Undefined inputs.** Where upstream dereferences `NULL` (missing edge use, edge,
//!   offset surface, surface generator, executive, UV trim curve), reads an
//!   uninitialised `lSurf2Index`, indexes past an array (`rTsectPnts` empty, a rail
//!   index above 1, `m_adUserDoubles` past `SM_MAX_USER_DOUBLES` in
//!   `PointOnPlaneSolve`, `pCC` past its end in `sm_FindRolloverSideEdge`) or wraps an
//!   unsigned size (`RailRailIntersect` with Jacobian sizes summing below 2), the port
//!   returns [`SolidError::InvalidInput`]. Writes of the solver intervals past the
//!   Jacobian size (upstream: `SM_ASSERT`, then into the fixed `SmExtentNd` storage)
//!   are dropped; the solve then rejects intervals not sized like the guess.
//! - **Callback sizes.** The Jacobian-size additions in the rail/edge-use and rail/rail
//!   intersections are checked and return [`SolidError::InvalidInput`] on overflow.
//! - **Iteration.** `sm_FindRolloverSideEdge`'s `while (TRUE)` advances its interval
//!   index on every pass that does not return, so it runs at most `pCC.len()` times;
//!   there is no recursion.
//! - **Side edge run on (WR-610, #960).** With `fixes.fillet_trace_reaches_rails`,
//!   `RailEdgeuseIntersect` widens a straight side edge's parameter interval on a planar
//!   base surface past both ends (`run_side_edge_on_along_its_line`, the fork's
//!   tangency-labs/smlib@6e77631), past the end away from the filleted edge's vertex
//!   only (WR-643, the fork's tangency-labs/smlib@7224896). A widened
//!   side edge's B-spline UV trim (its local copy) evaluates out of bounds, so it runs on
//!   along its line as a line trim does instead of clamping to its ends
//!   (`continue_bspline_trim_past_its_ends`, WR-654, #1981). With far-end-only (and WR-600,
//!   the fork's tangency-labs/smlib@856b54e), a side edge whose faces meet tangentially at the
//!   filleted edge's vertex (a tangent seam) still runs on past both ends.
//! - **Exact round classes (WR-669, #2085).** For `fixes.fillet_exact_round_classes`, the
//!   SolidCraft fork's (tangency-labs/smlib@7ac037e) class builders: the line spine's is the
//!   cylinder body without its generator and `IsLine` gates; the circle spine's the torus
//!   body without its generator and `IsArc` gates, its frame from the class axis (no `IsArc`
//!   start angle: the span from the start section) and no blend-curve section; the point
//!   spine's is [`FilletSolver::calc_sphere_fillet_geom`] as it is (the fork's ignores the
//!   class). The bodies' own fork-fix flags apply unchanged. Not the fork (#2405): the
//!   line spine's cylinder is built on the class's exact line (its centres the stations'
//!   on it, its rails' ends their feet on the faces' quadrics) and stored on the frame it
//!   was built on (`class_cylinder`), not recognised again from its patch.
//! - **The ball's triangle (solidcore #2403, not in the fork).** A point spine whose one
//!   face's offset collapsed onto a line or circle (a round of the ball's radius) and the
//!   other's not ([`crate::blend::fillet_exact::classify_ball_on_collapsed_offset`]) is
//!   [`FilletSolver::calc_ball_triangle_fillet_geom`]: the blend
//!   corner's Ball patch (`sm_BallTrianglePatch`) on the ball's sphere.
//! - **Two rounds of the ball's radius (solidcore #3650, not in the fork).** Where both
//!   faces' offsets collapsed and one is a torus's centre circle,
//!   [`FilletSolver::calc_sphere_fillet_geom`] takes the torus as the fork takes a
//!   cylinder: the ball's centre where the circle crosses the other's axis or circle at the
//!   class's point, its contact the tube's circle square to the centre circle there. The
//!   try-chain (no class) and two cylinders are read as the fork reads them.
//! - **Planar rail crossings.** Constant offsets of analytic planes give an affine
//!   rail/rail system on their exact continuations. It is solved without patch-domain
//!   bounds: a corner's rails can meet farther past a short edge than half its span.
//!   The later rail classification and trimming still use the faces' boundaries.
//! - **Sharp-rim ends.** At a rim's common endpoint with a side edge, the rail/edge-use
//!   solve uses the rim pipe's normal fan, not the old wall's UV trim. Its returned
//!   parameter remains the side edge's endpoint parameter, checked in 3D.

use crate::blend::edge_support::FanParameter;
use crate::blend::fillet_custom_solver::OffsetSurface;
use crate::blend::fillet_exact::class::curves_cross;
pub use crate::blend::fillet_exact::rational::FilletGeomParts;
use crate::blend::fillet_exact::{circle_spine_station, BlendQuadric, ExactBlend, QuadricKind};
use crate::blend::fillet_executive::p3::ErrorInfo;
use crate::blend::fillet_geom::p1::{
    FilletBrep, FilletCornerId, FilletEdgeType, FilletErrorType, FilletGeom, FilletGeomId,
    FilletGeomType, FilletSolverId, FilletVertex, FilletVertexType, FilletVertexuse,
};
use crate::blend::fillet_geom::p2::{srf_srf_intersection, SrfSrfOptions};
use crate::blend::fillet_geom::p3::SplitCorners;
use crate::blend::fillet_geom::p4::{set_edge_curve, set_vertex_point};
use crate::blend::fillet_solver::p1::{
    check_edge_curve_domains, test_manifold_tangent_rollover, test_side_edge_convexity,
    wrap_closed_directions, FilStatus, FilletSolver, FilletSolverOps, FilletSphereSolveEnfo,
    FilletSurfaceGenerator, FilletSurfaceGeneratorType, RailRailIntersectEnfo,
    RailUvCurveIntersectEnfo, SeamDomain,
};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p3::PointSolveOptions;
use crate::curve::curve::Curve;
use crate::curve::iso_curve::IsoCurve;
use crate::curve::line::Line;
use crate::error::blend::{AnalyticShape, BlendFailure, SolverFailure};
use crate::error::{ignore_status, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::local_solve_nd::{BoundaryHandler, EvalNFunctions, LocalSolveNd};
use crate::geom::matrix::Matrix;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::tol::ANG_TOL_RAD;
use crate::geom::vector2d::Point2;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::point_class::ClassObject;
use crate::intersect::point_class::PointClassType;
use crate::intersect::surface_intersector::p1::{
    IntersectionPointType, SrfIndex, TsectPnt, MAX_USER_DOUBLES,
};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{rad_to_deg, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::cone::Cone;
use crate::surface::plane::Plane;
use crate::surface::surf_of_revolution::SurfOfRevolution;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::get_or_create_uv_trim_curve;
use crate::topology::face::p2 as face_p2;
use crate::topology::{
    edge, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, FaceuseId, ObjectHandle, VertexId,
};
use crate::topology::{vertex, Vertexuse};
use crate::EntityRef;

const OP: &str = "blend::fillet_solver::p2";

/// `dAnalyticTol` of the `Calc*FilletGeom` methods.
const ANALYTIC_TOL: f64 = 1.0e-8;

/// `pFilletGeom->GetRail(i)`, dereferenced (`NULL` is `SM_ERR_NULL_POINTER`).
fn geom_rail(pseudo: &FilletBrep, g: FilletGeomId, i: usize) -> Result<EdgeId> {
    pseudo.geom(g)?.rail(i).ok_or_else(|| {
        SolidError::blend_null_defect(
            OP,
            "the fillet geometry has no rail at this index, though the solver gives each \
                 fillet geometry both rails when it creates it",
        )
    })
}

/// An object referenced by [`FilletSolver::record_fillet_error_in`] in an executive
/// [`ErrorInfo`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SolverErrorObject {
    /// The filleted target edge (`pFilletedEdge`).
    FilletedEdge(EdgeId),
    /// The fillet surface of a solver [`FilletGeom`] (`pThisGeom->GetFilletSurface()`).
    FilletSurface(FilletGeomId),
    /// The centre-line curve of a solver [`FilletGeom`]
    /// (`pThisGeom->GetCenterLineCurve()`).
    CenterLineCurve(FilletGeomId),
    /// A pseudo-B-rep rail edge (`pThisGeom->GetRail(0)`).
    FilletEdge(EdgeId),
}

fn fillet_error_type(code: i64) -> Result<FilletErrorType> {
    Ok(match code {
        0 => FilletErrorType::Ok,
        1 => FilletErrorType::ExecUninitialized,
        2 => FilletErrorType::InvalidInput,
        3 => FilletErrorType::VertexProblem,
        4 => FilletErrorType::EdgeProblem,
        5 => FilletErrorType::BadInt,
        6 => FilletErrorType::BadTrim,
        7 => FilletErrorType::BadMerge,
        _ => return Err(invalid("unknown fillet error type")),
    })
}

/// The curve and surface handles of `CreateCliffRollOverSideFG`'s
/// `GlobalCurveIntersect` (the cross-section curve and the side surface).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliffHandle {
    /// `*pCurve`.
    Curve,
    /// `pSideSurface`.
    Surface,
}

impl SolutionObject for CliffHandle {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Curve => ObjectKind::Curve,
            Self::Surface => ObjectKind::Surface,
        }
    }
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// [`SolidError::blend_solver`] at [`OP`] for `cause`.
#[track_caller]
fn fail(cause: SolverFailure) -> SolidError {
    SolidError::blend_solver(OP, cause)
}

/// Whether this solver's offset equations are affine over the whole parameter plane.
/// Analytic planes retain their affine parameterization on their exact extensions.
pub(crate) fn planar_constant_offsets(ops: &dyn FilletSolverOps) -> Result<bool> {
    if !ops.uses_constant_offset_equations() {
        return Ok(false);
    }
    for rail in 0..2 {
        let Some(slot) = ops.solver().surface(rail)? else {
            return Ok(false);
        };
        if !slot.surface.surface.allow_extension()
            || !matches!(
                slot.surface.base_surface().kind(),
                crate::surface::surface::SurfaceKind::Plane(_)
            )
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The reference arguments of [`find_rollover_side_edge`] (`rlCurrIndx` and
/// `rpRolloverCornerEU` are read too; each path writes only some of them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RolloverSideEdge {
    /// `rlCurrIndx`.
    pub curr_index: usize,
    /// `rpSideEdge`.
    pub side_edge: Option<EdgeId>,
    /// `rbIsTangentialSideEdge`.
    pub is_tangential_side_edge: bool,
    /// `rbTrimSideFaces`.
    pub trim_side_faces: bool,
    /// `rbOppositeNormals`.
    pub opposite_normals: bool,
    /// `rpRolloverCornerEU`.
    pub rollover_corner_eu: Option<EdgeuseId>,
    /// `rpRolloverCornerV`.
    pub rollover_corner_v: Option<VertexId>,
    /// Not upstream (#38009), read only: on a sheet, the use of the rail's original face on the
    /// side where the fillet's own convexity is judged, so the side edges are judged there too.
    /// `None` on a solid.
    pub sheet_side: Option<FaceuseId>,
}

impl RolloverSideEdge {
    /// Whether `side_edge` is convex: judged on [`Self::sheet_side`] where there is one, except
    /// where the rail is off its face at an end of the blend (`off_at_end`).
    ///
    /// Not upstream (#41078): there the corner at that end has put the rail's end off its face
    /// (an open end of a sheet runs its rails on to the open edges), and the ball rolls up to the
    /// end and no further, so no part of the blend meets the face beyond `side_edge`. Judged on
    /// the ball's side, a face standing across that run-on read as one the blend crashes into;
    /// nothing trimmed it there, and the trim of the faces the rails enclose walked round the
    /// rail's end and took the face the rail rolls on with every face behind it. Judged as
    /// upstream judges it, on any of its sides, an edge between two faces is a cliff there: the
    /// rail leaves its face, and a concave blend is refused as larger than its faces, naming the
    /// size whose end stays on them.
    fn is_side_edge_convex(
        &self,
        k: &Kernel,
        b: &mut Brep,
        side_edge: EdgeId,
        off_at_end: bool,
    ) -> Result<bool> {
        let tangential = self.is_tangential_side_edge;
        match self.sheet_side.filter(|_| !off_at_end) {
            Some(side) => super::p1::sheet_side_edge_convexity(k, b, side_edge, side, tangential),
            None => test_side_edge_convexity(k, b, side_edge, tangential),
        }
    }
}

// ---- function-object adapters ---------------------------------------------------------

/// The function objects with the caller's kernel, which their `Evaluate` reads.
struct SphereEval<'a, 'k>(FilletSphereSolveEnfo<'a>, &'k Kernel);

impl EvalNFunctions for SphereEval<'_, '_> {
    fn evaluate(&mut self, x: &[f64], f: &mut [f64], j: Option<&mut Matrix>) -> Result<bool> {
        self.0.evaluate(self.1, x, f, j)
    }
}

struct RailUvEval<'a, 'k>(RailUvCurveIntersectEnfo<'a>, &'k Kernel);

impl EvalNFunctions for RailUvEval<'_, '_> {
    fn evaluate(&mut self, x: &[f64], f: &mut [f64], j: Option<&mut Matrix>) -> Result<bool> {
        self.0.evaluate(self.1, x, f, j)
    }
}

struct RailRailEval<'a, 'k>(RailRailIntersectEnfo<'a>, &'k Kernel);

impl EvalNFunctions for RailRailEval<'_, '_> {
    fn evaluate(&mut self, x: &[f64], f: &mut [f64], j: Option<&mut Matrix>) -> Result<bool> {
        self.0.evaluate(self.1, x, f, j)
    }
}

// ---- small helpers --------------------------------------------------------------------

/// `sIntervals[i] = e`; a write past the Jacobian size is dropped (module notes).
fn set_interval(intervals: &mut ExtentNd, i: usize, e: Extent1d) {
    if let Some(slot) = intervals.get_mut(i) {
        *slot = e;
    }
}

fn srf_of_rail(rail: usize) -> Result<SrfIndex> {
    match rail {
        0 => Ok(SrfIndex::First),
        1 => Ok(SrfIndex::Second),
        _ => Err(invalid("rail index out of range")),
    }
}

fn sol_at(x: &[f64], i: usize) -> Result<f64> {
    x.get(i)
        .copied()
        .ok_or_else(|| invalid("solution index out of range"))
}

/// A copy of the solver's offset surface of `rail` (`*GetSurface(rail)`), to hand to
/// `LoadInitialValues` alongside the solver; written back with [`put_surface`].
fn take_surface(s: &FilletSolver, rail: usize) -> Result<OffsetSurface> {
    s.surface(rail)?
        .map(|slot| slot.surface.clone())
        .ok_or_else(|| invalid("no offset surface"))
}

fn put_surface(s: &mut FilletSolver, rail: usize, surface: OffsetSurface) -> Result<()> {
    if let Some(slot) = s.surface_mut(rail)? {
        slot.surface = surface;
    }
    Ok(())
}

/// `GetSurface(rail)->EvaluatePoint(uv)` (keeping an extension it makes).
pub(crate) fn eval_offset(
    k: &Kernel,
    s: &mut FilletSolver,
    rail: usize,
    uv: Point2,
) -> Result<Point3> {
    s.surface_mut(rail)?
        .ok_or_else(|| invalid("no offset surface"))?
        .surface
        .surface
        .evaluate_point_extending(k, uv)
}

fn has_surface(s: &FilletSolver, rail: usize) -> Result<bool> {
    Ok(s.surface(rail)?.is_some())
}

/// `pCurve->Evaluate(t, 1, TRUE, sPV)`: point and first derivative.
fn curve_pv(k: &Kernel, c: &Curve, t: f64) -> Result<(Point3, Vec3)> {
    let pv = c.evaluate(k, t, 1, true, false)?;
    let p = pv
        .first()
        .copied()
        .ok_or_else(|| invalid("short curve evaluation"))?;
    let d = pv
        .get(1)
        .copied()
        .ok_or_else(|| invalid("short curve evaluation"))?;
    Ok((p, d))
}

/// The edge of the solver's first edge use (`GetEdgeuse(0)->GetEdge()`).
fn filleted_edge(s: &FilletSolver, b: &Brep) -> Result<EdgeId> {
    let eu0 = s.edgeuse(0)?.ok_or_else(|| invalid("no edge use"))?;
    eu::edge(b, eu0)?.ok_or_else(|| invalid("edge use without edge"))
}

/// The filleted edge's curve after `sm_CheckEdgeCurveDomains` (the trimmed copy, or the
/// edge's own curve).
fn checked_edge_curve(k: &Kernel, s: &FilletSolver, b: &Brep, e: EdgeId) -> Result<Curve> {
    if let Some(copy) = check_edge_curve_domains(k, b, e, s.extend_before, s.extend_after)? {
        return Ok(copy);
    }
    // NER(pCurve)
    edge::curve(b, e)?
        .cloned()
        .ok_or_else(|| edge_without_curve(OP, e))
}

/// An edge of the caller's body without a curve (`NER(pCurve)`):
/// [`BlendFailure::EdgeWithoutCurve`] at the edge, status `SM_ERR_NULL_POINTER`.
fn edge_without_curve(op: &'static str, edge: EdgeId) -> SolidError {
    SolidError::blend_at(op, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(edge))
}

fn is_circular_fsg(s: &FilletSolver) -> Result<bool> {
    let fsg = s
        .fsg
        .as_ref()
        .ok_or_else(|| invalid("no fillet surface generator"))?;
    Ok(fsg.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular)
}

/// The solver's surface generator type.
fn fsg_type(s: &FilletSolver) -> Result<FilletSurfaceGeneratorType> {
    s.fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
        .ok_or_else(|| invalid("no fillet surface generator"))
}

/// `sm_TurnIntoHalfPlane` (fork addition): turns `point` about the axis (through `origin`,
/// unit direction `axis`) into the half-plane, bounded by the axis, through `target`. A
/// point on the axis, or a target on it (within `tol`), stays.
fn turn_into_half_plane(origin: Point3, axis: Vec3, target: Point3, tol: f64, point: &mut Point3) {
    let p = *point - origin;
    let t = target - origin;
    let along = p.dot(axis);
    let p_rad = p - axis * along;
    let t_rad = t - axis * t.dot(axis);
    let (p_len, t_len) = (p_rad.length(), t_rad.length());
    if p_len < tol || t_len < tol {
        return;
    }
    *point = origin + axis * along + t_rad * (p_len / t_len);
}

/// Not upstream (#31946): the point `radius` from both `first` and `second` in the plane of
/// `centre` and the two, on `centre`'s side of the line through them: the centre of the arc
/// of that radius through the two ends. `centre` as it is where no such point is defined (ends
/// farther apart than the diameter, or in line with it), which the arc's own checks judge.
///
/// # Errors
///
/// Those of `Vec3::unitize`.
fn centre_a_radius_from(
    centre: Point3,
    radius: f64,
    first: Point3,
    second: Point3,
) -> Result<Point3> {
    let chord = second - first;
    let middle = first + chord * 0.5;
    let length_sq = chord.dot(chord);
    let rise_sq = radius * radius - 0.25 * length_sq;
    if length_sq <= 0.0 || rise_sq <= 0.0 {
        return Ok(centre);
    }
    let to_centre = centre - middle;
    let across = to_centre - chord * (to_centre.dot(chord) / length_sq);
    if across.length() <= EFF_ZERO {
        return Ok(centre);
    }
    Ok(middle + across.unitize()? * rise_sq.sqrt())
}

/// Not upstream (#17263): the section of a round whose spine `class` classifies as a circle,
/// in the half-plane through the axis and `centre`: the ball's centre on the class's centre
/// circle there ([`circle_spine_station`]) and its feet on the two faces' quadrics, as
/// `(centre, rail 0 point, rail 1 point)`.
///
/// # Errors
///
/// `SM_ERR` for a centre on the axis, offsets whose meridians do not cross there, and a face
/// with no foot.
fn class_section(class: &ExactBlend, centre: Point3) -> Result<(Point3, Point3, Point3)> {
    let c = circle_spine_station(class, centre)
        .ok_or_else(|| fail(SolverFailure::SpineStationNotFound))?;
    let [face0, face1] = &class.faces;
    let foot = |q: &BlendQuadric, side: usize| {
        q.foot(c)
            .ok_or_else(|| fail(SolverFailure::FootNotFound { side }))
    };
    Ok((c, foot(face0, 0)?, foot(face1, 1)?))
}

/// Not upstream (#17263): whether a section, at `uv` on each rail's offset surface, lies past
/// either face, on its extension: a `uv` outside its offset surface's base domain, the
/// predicate the offset surface evaluates its extension by.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a rail without an offset surface; those of the domain.
fn section_on_extension(k: &Kernel, s: &FilletSolver, uv: [Point2; 2]) -> Result<bool> {
    for (rail, uv) in uv.into_iter().enumerate() {
        let slot = s
            .surface(rail)?
            .ok_or_else(|| invalid("no offset surface"))?;
        let base = slot.surface.surface.base_surface();
        if !base.natural_uv_domain_with_nurb(k)?.contains_point(uv, 0.0) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `rTsectPnts[0]` and `rTsectPnts[GetSize() - 1]`.
fn first_last(tsects: &[TsectPnt]) -> Result<(&TsectPnt, &TsectPnt)> {
    let first = tsects.first().ok_or_else(|| invalid("no tsect points"))?;
    let last = tsects.last().ok_or_else(|| invalid("no tsect points"))?;
    Ok((first, last))
}

/// `SetupOffsetValues(rTsectPnt, &dRadius)`, returning the radius.
fn offset_radius(ops: &mut dyn FilletSolverOps, t: &TsectPnt) -> Result<f64> {
    let mut r = 0.0;
    ops.setup_offset_values(t, Some(&mut r))?;
    Ok(r)
}

/// Stores the parts into the fillet geometry (`pFilletGeom` or `m_vFilletGeoms[0]`):
/// `m_pFilletSurface = surface`, then for each rail `GetRail(i)->SetCurve(curve, TRUE)`
/// (the edge owns the curve: `SetOwner`), `SetInterval` where upstream sets one, and
/// `m_pCenterLineCurve`.
pub(crate) fn store_parts(
    s: &FilletSolver,
    pseudo: &mut FilletBrep,
    fillet_geom: Option<FilletGeomId>,
    parts: FilletGeomParts,
) -> Result<()> {
    let fg = match fillet_geom {
        Some(fg) => fg,
        None => s.first_fillet_geom()?,
    };
    let g = fg;
    let FilletGeomParts {
        surface,
        rails,
        rail_intervals,
        center_line,
    } = parts;
    pseudo.geom_mut(g)?.set_fillet_surface(Some(surface));
    for (i, (curve, ivl)) in rails.into_iter().zip(rail_intervals).enumerate() {
        let rail = geom_rail(pseudo, g, i)?;
        set_edge_curve(pseudo.brep_mut(), rail, Some(curve))?;
        if let Some(ivl) = ivl {
            edge::set_interval(pseudo.brep_mut(), rail, &ivl)?;
        }
    }
    if let Some(center_line) = center_line {
        // The native base pointer retains the actual derived curve object.
        if bspline_part(&center_line).is_none() {
            return Err(fail(SolverFailure::CenterLineNotBSpline { fillet_geom: g }));
        }
        pseudo.geom_mut(g)?.center_line_curve = Some(center_line);
    }
    Ok(())
}

/// The `SmBSplineCurve` part of a curve (`SM_CAST_PTR(SmBSplineCurve, ..)`: the analytic
/// curves derive from it upstream).
fn bspline_part(curve: &Curve) -> Option<&BSplineCurve> {
    use crate::curve::curve::CurveKind;
    match curve.kind() {
        CurveKind::BSpline(c) => Some(c),
        CurveKind::Line(c) => Some(c.base()),
        CurveKind::Ellipse(c) => Some(c.base()),
        CurveKind::Hyperbola(c) => Some(c.base()),
        CurveKind::Parabola(c) => Some(c.base()),
        _ => None,
    }
}

/// `GetOrCreateUVTrimCurve` hands back an `SmBSplineCurve*`: only the kinds deriving
/// from it (B-splines, lines, ellipses, hyperbolas, parabolas) can be a UV trim curve.
/// Fork `RailEdgeuseIntersect` (tangency-labs/smlib@6e77631, WR-610): widens the
/// side edge use's parameter interval (`intervals[0]`) past both ends when the side
/// edge is a line, its UV trim curve is linear and the rail's base surface is planar:
/// by the trace's reach or the extension factor times the edge's length, whichever is
/// larger, in the UV trim curve's parameters. Returns whether it widened the interval.
///
/// Not the fork's (#2769): and at each end at least as far as the trim's line stays in
/// `domain`, the base surface's domain as the solve extends it. The trace's reach is set
/// only where the base domains' default extension falls short of the rails
/// (`extend_trace_to_its_rails`); where it does not (a wide face, such as one an offset
/// widened), the edge's own length bounded the run-on, and of the two rails meeting a
/// side edge's line past its end one was found and the other not.
#[allow(clippy::too_many_arguments)] // the solve's state, read in place
fn run_side_edge_on_along_its_line(
    k: &Kernel,
    b: &mut Brep,
    side_eu: EdgeuseId,
    side_edge: EdgeId,
    uv_trim: &Curve,
    base: &Surface,
    domain: &Extent2d,
    solver: &FilletSolver,
    intervals: &mut ExtentNd,
) -> Result<bool> {
    // The continued foot already has its own bounded parameter interval.
    if solver.foot_trims.contains_key(&side_eu) {
        return Ok(false);
    }
    let Some(side_3d) = edge::curve(b, side_edge)?.cloned() else {
        return Ok(false);
    };
    // The fork's tangency-labs/smlib@779cb9b: so does a straight side edge on a cylinder or
    // cone, a ruling of it (its UV trim a line): the surface continues as itself past its
    // domain (it extends as itself, WR-633), along that line. A closed rim's seam is one: a
    // disc's rim rounded past its 2 mm wall meets the seam's line below the wall.
    let uv_linear = uv_trim.is_linear(k, EFF_ZERO, false)?.linear;
    if !(side_3d.is_linear(k, EFF_ZERO, false)?.linear
        && uv_linear
        && (base.is_planar(k, EFF_ZERO)?.is_planar
            || matches!(base.kind(), crate::surface::surface::SurfaceKind::Cone(_))))
    {
        if uv_linear {
            return run_tangent_seam_on_in_its_surface(
                k, b, side_eu, side_edge, uv_trim, base, solver, intervals,
            );
        }
        return Ok(false);
    }
    let edge_ivl = intervals
        .get(0)
        .ok_or_else(|| invalid("no edge-use parameter interval"))?;
    let side_ivl = edge::interval(b, side_edge)?;
    let from = side_3d.evaluate_point(k, side_ivl.min())?;
    let to = side_3d.evaluate_point(k, side_ivl.max())?;
    let length = from.distance(to);
    let reach = {
        let factor_reach = solver.surface_extension_factor * length;
        // smos_Max
        let base_reach = if solver.trace_reach > solver.trace_reach_along {
            solver.trace_reach
        } else {
            solver.trace_reach_along
        };
        if base_reach > factor_reach {
            base_reach
        } else {
            factor_reach
        }
    };
    if length > EFF_ZERO_SQRT {
        let past = reach * edge_ivl.length() / length;
        let (in_lo, in_hi) = line_in_domain(k, uv_trim, &edge_ivl, domain)?;
        let (past_lo, past_hi) = (past.max(in_lo), past.max(in_hi));
        // WR-643 (the fork's tangency-labs/smlib@7224896): only past the end away from the corner. The side
        // edge leaves the corner's vertex into the sector the blend fills, and a point of
        // its line behind that vertex lies on the far side of the filleted edge, where no
        // rail of the blend can be.
        let filleted = match solver.edgeuse(0)? {
            Some(eu) => eu::edge(b, eu)?,
            None => None,
        };
        let (filleted_start, filleted_end) = match filleted {
            Some(e) => edge::start_end_vertices(b, e)?,
            None => (None, None),
        };
        let on_filleted = |v: Option<VertexId>| {
            v.is_some() && filleted.is_some() && (v == filleted_start || v == filleted_end)
        };
        let (side_start, side_end) = edge::start_end_vertices(b, side_edge)?;
        let corner_at_start = on_filleted(side_start);
        let corner_at_end = on_filleted(side_end);
        // WR-600 (the fork's tangency-labs/smlib@856b54e, the blend corner's End): a
        // tangent seam T (the side edge's faces meet
        // tangentially at that vertex) is the exception: past the vertex T runs on in the
        // rail's face, which continues across it into the end face, and a rail that leaves
        // the filleted edge's end on that side (a concave round on the wall above a flat
        // side running tangent into it) crosses T there.
        let tangent_seam = if corner_at_start || corner_at_end {
            let corner_vertex = if corner_at_start {
                side_start
            } else {
                side_end
            };
            match corner_vertex {
                Some(v) => {
                    crate::blend::fillet_corner::topology::check_tangential_edgeuse_at_vertex(
                        k,
                        b,
                        side_eu,
                        v,
                        rad_to_deg(solver.tangency_tolerance()),
                    )?
                }
                None => false,
            }
        } else {
            false
        };
        let before = if corner_at_start && !corner_at_end && !tangent_seam {
            0.0
        } else {
            past_lo
        };
        let after = if corner_at_end && !corner_at_start && !tangent_seam {
            0.0
        } else {
            past_hi
        };
        set_interval(
            intervals,
            0,
            Extent1d::from_min_max(edge_ivl.min() - before, edge_ivl.max() + after),
        );
        return Ok(true);
    }
    Ok(false)
}

/// Not the fork's (tangency-labs/solidcraft#17715): a side edge whose faces meet
/// tangentially at the corner's vertex (a tangent seam T, as in
/// [`run_side_edge_on_along_its_line`]), and whose UV trim on the rail's surface is a line
/// of that surface's parameters, runs on past that vertex along the same line, as far as
/// the line stays in the surface's own domain. That run-on lies on the surface itself, so
/// it is exact whatever the surface's kind and the edge's curve (the circle of a torus's
/// generating point through the seam). Where the face across T ends at the vertex, short
/// of the rail, the rail meets T there continued: a concave round between a revolved end
/// cap and a ring's round band, whose cap closes to a cusp against a flat side running
/// tangent into the band, touches the band on T's circle a little past the cap's plane.
/// Returns whether it widened the interval.
///
/// # Errors
/// Those of the topology queries, the tangency test, the domain and the trim's evaluation.
#[allow(clippy::too_many_arguments)] // the solve's state, read in place
fn run_tangent_seam_on_in_its_surface(
    k: &Kernel,
    b: &mut Brep,
    side_eu: EdgeuseId,
    side_edge: EdgeId,
    uv_trim: &Curve,
    base: &Surface,
    solver: &FilletSolver,
    intervals: &mut ExtentNd,
) -> Result<bool> {
    let Some(at_start) = tangent_seam_corner(k, b, side_eu, side_edge, solver)? else {
        return Ok(false);
    };
    let edge_ivl = intervals
        .get(0)
        .ok_or_else(|| invalid("no edge-use parameter interval"))?;
    let own = base.natural_uv_domain_with_nurb(k)?;
    let (before, after) = if at_start {
        (
            trim_runs_on_in(k, uv_trim, edge_ivl.min(), -1.0, &own)?,
            0.0,
        )
    } else {
        (0.0, trim_runs_on_in(k, uv_trim, edge_ivl.max(), 1.0, &own)?)
    };
    if !(before > 0.0 || after > 0.0) {
        return Ok(false);
    }
    set_interval(
        intervals,
        0,
        Extent1d::from_min_max(edge_ivl.min() - before, edge_ivl.max() + after),
    );
    Ok(true)
}

/// Not upstream (#32021): the side edge's trim curve `uv_trim` on `base`, moved in the
/// surface's parameters so that it passes through the edge's own point nearest the one it has
/// at `at` (near the edge's parameter `t`). `None` where the point lies on the edge to a
/// thousandth of the edge's tolerance, and where the edge has no such point: past its ends, or
/// farther than its tolerance.
///
/// # Errors
/// Those of the evaluations, the point solve and the move.
fn trim_moved_onto_edge(
    k: &Kernel,
    b: &Brep,
    edge: EdgeId,
    uv_trim: &Curve,
    base: &Surface,
    t: f64,
    at: Point2,
) -> Result<Option<Curve>> {
    let ivl = edge::interval(b, edge)?;
    let Some(curve) = edge::curve(b, edge)? else {
        return Ok(None);
    };
    if t <= ivl.min()
        || t >= ivl.max()
        || !base.natural_uv_domain_with_nurb(k)?.contains_point(at, 0.0)
    {
        return Ok(None);
    }
    let (p, du, dv) = base.evaluate_1st_derivatives(k, at, true, true)?;
    let (found, nearest) = curve.local_point_solve::<()>(
        k,
        &ivl,
        SolverOperation::Minimize,
        p,
        &PointSolveOptions::default(),
        t,
    )?;
    if !found {
        return Ok(None);
    }
    let off = curve.evaluate_point(k, nearest.start.param(0)?)? - p;
    let gap = off.length();
    let tol = edge::tolerance(b, edge)?;
    if gap <= tol / 1000.0 || gap > tol {
        return Ok(None);
    }
    // the step in the surface's parameters that `off` is, in its tangent plane
    let (uu, uv, vv) = (du.dot(du), du.dot(dv), dv.dot(dv));
    let det = uu * vv - uv * uv;
    if det <= EFF_ZERO * uu * vv {
        return Ok(None);
    }
    let (a, c) = (off.dot(du), off.dot(dv));
    let mut step = Axis2Placement::default();
    step.translate(Vec3::new(
        (a * vv - c * uv) / det,
        (c * uu - a * uv) / det,
        0.0,
    ));
    let mut moved = uv_trim.clone();
    moved.transform(k, &step, None)?;
    Ok(Some(moved))
}

/// Which end of the tangent seam meets the filleted edge at the corner.
fn tangent_seam_corner(
    k: &Kernel,
    b: &mut Brep,
    side_eu: EdgeuseId,
    side_edge: EdgeId,
    solver: &FilletSolver,
) -> Result<Option<bool>> {
    let filleted = match solver.edgeuse(0)? {
        Some(eu) => eu::edge(b, eu)?,
        None => None,
    };
    let Some(filleted) = filleted else {
        return Ok(None);
    };
    let (filleted_start, filleted_end) = edge::start_end_vertices(b, filleted)?;
    let (side_start, side_end) = edge::start_end_vertices(b, side_edge)?;
    let on_filleted =
        |v: Option<VertexId>| v.is_some() && (v == filleted_start || v == filleted_end);
    // the end of the side edge at the corner, and only one
    let (corner_vertex, at_start) = match (side_start, side_end) {
        (Some(v), far) if on_filleted(Some(v)) && !on_filleted(far) => (v, true),
        (far, Some(v)) if on_filleted(Some(v)) && !on_filleted(far) => (v, false),
        _ => return Ok(None),
    };
    let tangent = crate::blend::fillet_corner::topology::check_tangential_edgeuse_at_vertex(
        k,
        b,
        side_eu,
        corner_vertex,
        rad_to_deg(solver.tangency_tolerance()),
    )?;
    Ok(tangent.then_some(at_start))
}

/// A curved continuation comes from the adjacent end face before any new surface is made.
/// Only widen the search at the fillet's corner, and keep the original pcurve on its trim.
#[allow(clippy::too_many_arguments)] // the rail solve's state, read in place
fn curved_seam_uv(
    k: &Kernel,
    b: &mut Brep,
    side_eu: EdgeuseId,
    side_edge: EdgeId,
    uv_trim: &Curve,
    rail: &Surface,
    solver: &FilletSolver,
    intervals: &mut ExtentNd,
) -> Result<Option<Curve>> {
    use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
    use crate::surface::surface::{p4::NoObject, SurfaceKind};

    if !matches!(rail.kind(), SurfaceKind::Cone(cone) if cone.is_cylinder())
        || uv_trim.is_linear(k, EFF_ZERO, false)?.linear
    {
        return Ok(None);
    }
    let Some(at_start) = tangent_seam_corner(k, b, side_eu, side_edge, solver)? else {
        return Ok(None);
    };
    let Some(seam) =
        crate::blend::tangent_seam::continuation(k, b, side_eu, rail, solver.tangency_tolerance())?
    else {
        return Ok(None);
    };
    let old = uv_trim.natural_interval();
    let full = seam.natural_interval();
    let (a, z, join) = if at_start {
        (full.min(), old.min(), old.min())
    } else {
        (old.max(), full.max(), old.max())
    };
    if !a.is_finite() || !z.is_finite() || a >= z {
        return Ok(None);
    }
    let range = Extent1d::from_min_max(a, z);
    let dom = rail.natural_uv_domain_with_nurb(k)?;
    let tol = edge::tolerance(b, side_edge)?;
    let drop = rail.drop_curve::<NoObject>(k, &dom, &seam, &range, tol, false, None, true)?;
    let [uv] = drop.uv_curves.as_slice() else {
        return Ok(None);
    };
    // Both charts must use the same periodic branch at the join.
    let prior = uv_trim.evaluate_point(k, join)?;
    let next = uv.evaluate_point(k, join)?;
    let size = dom.size();
    let resolution = solver.conversion_tol();
    if !((prior.x - next.x).abs() <= resolution * size.x
        && (prior.y - next.y).abs() <= resolution * size.y)
    {
        return Ok(None);
    }
    let bound =
        trim_same_parameter_gap_bound_within(k, rail, &seam, uv, [a, z], 0.0, [tol, tol], None)?;
    if !bound.is_some_and(|gap| gap <= tol) {
        return Ok(None);
    }
    set_interval(
        intervals,
        0,
        Extent1d::from_min_max(old.min().min(a), old.max().max(z)),
    );
    Ok(Some(uv.clone()))
}

/// How far in its own parameter the straight UV trim `uv_trim` runs on from `from` (one end
/// of its interval) in the direction `sign` (+1 past the end, -1 before the start) before it
/// reaches the boundary of `domain`, its points evaluated past its interval as the rail solve
/// evaluates them ([`continue_bspline_trim_past_its_ends`]): 0 where it is outside `domain`
/// already, does not move there, or turns back before the boundary.
///
/// The point where the trim's line leaves the box is fixed by the line alone; the parameter
/// that reaches it is the root of the trim's position along the line, found by Newton's
/// method from the first-order estimate, so a straight trim whose parameter runs at an uneven
/// rate stops at the boundary as an even one does (tangency-labs/solidcraft#17715). The chord
/// between the interval's ends would not: on a quadratic with control points 0, 0.25 and 1
/// over [0, 1] it carries the trim to t = 1.5 for a boundary at u = 1.5, where u = 1.875.
///
/// # Errors
/// Those of the trim's evaluation.
fn trim_runs_on_in(
    k: &Kernel,
    uv_trim: &Curve,
    from: f64,
    sign: f64,
    domain: &Extent2d,
) -> Result<f64> {
    let mut trim = uv_trim.clone();
    continue_bspline_trim_past_its_ends(&mut trim);
    let at = |t: f64| -> Result<(Point3, Vec3)> {
        let pv = trim.evaluate(k, t, 1, sign > 0.0, true)?;
        match (pv.first(), pv.get(1)) {
            (Some(&p), Some(&d)) => Ok((p, d)),
            _ => Err(invalid("the trim's evaluation has no derivative")),
        }
    };
    let (a, d) = at(from)?;
    let out = [d.x * sign, d.y * sign];
    let speed = det::hypot(out[0], out[1]);
    if speed.is_nan() || speed <= 0.0 {
        return Ok(0.0);
    }
    let dir = [out[0] / speed, out[1] / speed];
    let (lo, hi) = ([domain.min.x, domain.min.y], [domain.max.x, domain.max.y]);
    // the largest length along the line from `a` that stays in the box
    let mut reach = f64::INFINITY;
    for ((&p, &v), (&l, &h)) in [a.x, a.y].iter().zip(&dir).zip(lo.iter().zip(&hi)) {
        if p.is_nan() || p < l || p > h {
            return Ok(0.0);
        }
        if v > 0.0 {
            reach = reach.min((h - p) / v);
        } else if v < 0.0 {
            reach = reach.min((l - p) / v);
        }
    }
    if !reach.is_finite() || reach <= 0.0 {
        return Ok(0.0);
    }
    // Newton on g(t) = (trim(t) - a) . dir - reach, g'(t) = trim'(t) . dir; the trim must run
    // outward (sign g' > 0) at every step, or it turns back
    let mut t = from + sign * reach / speed;
    let mut last_step = f64::INFINITY;
    for _ in 0..64 {
        let (p, d) = at(t)?;
        let rate = d.x * dir[0] + d.y * dir[1];
        let outward = sign * rate;
        if outward.is_nan() || outward <= 0.0 {
            return Ok(0.0);
        }
        let g = (p.x - a.x) * dir[0] + (p.y - a.y) * dir[1] - reach;
        let step = g / rate;
        if !step.is_finite() || step.abs() >= last_step {
            break;
        }
        last_step = step.abs();
        t -= step;
    }
    let past = sign * (t - from);
    Ok(if past > 0.0 { past } else { 0.0 })
}

/// How far (in its parameters) the linear UV trim `uv_trim` runs on past the start and
/// past the end of `ivl` before it leaves `domain`: 0 at an end already outside, or where
/// the trim does not move.
fn line_in_domain(
    k: &Kernel,
    uv_trim: &Curve,
    ivl: &Extent1d,
    domain: &Extent2d,
) -> Result<(f64, f64)> {
    let a = uv_trim.evaluate_point(k, ivl.min())?;
    let c = uv_trim.evaluate_point(k, ivl.max())?;
    let span = ivl.length();
    if span.is_nan() || span <= 0.0 {
        return Ok((0.0, 0.0));
    }
    // the trim's velocity per parameter
    let vel = [(c.x - a.x) / span, (c.y - a.y) / span];
    let (lo, hi) = ([domain.min.x, domain.min.y], [domain.max.x, domain.max.y]);
    // the largest s >= 0 with `from + s dir` in the box, dir = sign * vel
    let reach = |from: [f64; 2], sign: f64| {
        let mut s = f64::INFINITY;
        for ((&p, &v), (&l, &h)) in from.iter().zip(&vel).zip(lo.iter().zip(&hi)) {
            let d = sign * v;
            if p.is_nan() || p < l || p > h {
                return 0.0;
            }
            if d > 0.0 {
                s = s.min((h - p) / d);
            } else if d < 0.0 {
                s = s.min((l - p) / d);
            }
        }
        if s.is_finite() {
            s
        } else {
            0.0
        }
    };
    Ok((reach([a.x, a.y], -1.0), reach([c.x, c.y], 1.0)))
}

/// Not upstream (WR-654, #1981): turns
/// on out-of-bounds evaluation of a side edge's B-spline UV trim that
/// [`run_side_edge_on_along_its_line`] widened, so the solve finds a point of its line
/// past its ends, as on a line trim (whose evaluation is never clamped). An
/// `SmBSplineCurve` clamps the parameter to its natural interval otherwise
/// (`SmBSplineCurve::Evaluate`), and the exact degree-1 B-spline trims `SwapUV` mirrors
/// onto a face kept the widened interval from reaching past the edge's ends. Other
/// kinds are left as they are (a line trim runs on already). The caller passes its own
/// copy of the trim; the edge use's stored trim is not touched.
fn continue_bspline_trim_past_its_ends(uv_trim: &mut Curve) {
    use crate::curve::curve::CurveKind;
    if let CurveKind::BSpline(c) = uv_trim.kind_mut() {
        c.set_out_of_bounds_enabled(true);
    }
}

fn check_uv_bspline_kind(c: &Curve) -> Result<()> {
    use crate::curve::curve::CurveKind;
    match c.kind() {
        CurveKind::BSpline(_)
        | CurveKind::Line(_)
        | CurveKind::Ellipse(_)
        | CurveKind::Hyperbola(_)
        | CurveKind::Parabola(_) => Ok(()),
        _ => Err(invalid("UV trim curve is not an SmBSplineCurve")),
    }
}

/// The boundary of an edge support at the common end of its rim and a side edge.
/// The contact there is one point, but its preimage on the pipe is the entire normal
/// fan. The old wall's trim is not a curve in these coordinates. Return the fan's
/// UV line and the side edge's parameter at that point; the line's own parameter is
/// only a solver variable and must never escape as a side-edge parameter.
///
/// # Errors
/// Those of the topology queries, the exact iso curve and its point solve.
fn rim_end_trim(
    k: &Kernel,
    b: &Brep,
    solver: &FilletSolver,
    rail: usize,
    side: EdgeId,
    base: &Surface,
) -> Result<Option<(Curve, f64)>> {
    let Some(rolled) = solver.rolled_edges.get(rail).copied().flatten() else {
        return Ok(None);
    };
    if side == rolled.edge {
        return Ok(None);
    }
    let (rim_start, rim_end) = edge::start_end_vertices(b, rolled.edge)?;
    let (start, end) = edge::start_end_vertices(b, side)?;
    let on_rim = |v: Option<VertexId>| v.is_some() && (v == rim_start || v == rim_end);
    let ivl = edge::interval(b, side)?;
    let t = match (on_rim(start), on_rim(end)) {
        (true, false) => ivl.min(),
        (false, true) => ivl.max(),
        _ => return Ok(None),
    };
    let point = edge::curve(b, side)?
        .ok_or_else(|| invalid("edge without curve"))?
        .evaluate_point(k, t)?;
    let domain = base.natural_uv_domain_with_nurb(k)?;
    let (fixed, middle, along) = match rolled.fan {
        FanParameter::U => (
            SurfParamType::U,
            domain.u_interval().mid(),
            domain.v_interval(),
        ),
        FanParameter::V => (
            SurfParamType::V,
            domain.v_interval().mid(),
            domain.u_interval(),
        ),
    };
    // Fix the fan parameter first: the remaining iso curve is the rim, with a
    // regular tangent. A surface drop on the collapsed support has a singular fan.
    let spine = Curve::from(IsoCurve::from_surface(
        k,
        base.clone_for_evaluation()?,
        fixed,
        middle,
        true,
        true,
    )?);
    let tol = solver.approx_tol_3d + edge::tolerance(b, side)?;
    let solutions = spine.global_point_solve(
        k,
        &along,
        SolverOperation::Minimize,
        point,
        tol,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<ObjectHandle>::default(),
    )?;
    let Some(solution) = solutions.get(0) else {
        return Ok(None);
    };
    let at = solution.start.param(0)?;
    if spine.evaluate_point(k, at)?.distance(point) > tol {
        return Ok(None);
    }
    let (a, z) = match rolled.fan {
        FanParameter::U => (
            Point3::new(domain.min().x, at, 0.0),
            Point3::new(domain.max().x, at, 0.0),
        ),
        FanParameter::V => (
            Point3::new(at, domain.min().y, 0.0),
            Point3::new(at, domain.max().y, 0.0),
        ),
    };
    Ok(Some((Line::create_line_segment(2, a, z, None)?.into(), t)))
}

/// `SmLine::CreateLineSegment(ctx, 3, a, b, pLine)` then `EditParameterization(ivl)`.
fn line_segment(a: Point3, b: Point3, ivl: &Extent1d) -> Result<Line> {
    let mut l = Line::create_line_segment(3, a, b, None)?;
    l.edit_parameterization(ivl)?;
    Ok(l)
}

/// The line class's cylinder (not the fork, #2405): the analytic cone `CopyAndAddAnalytics`
/// recognises (`SmCone::IsNurbSurfaceCone`) in `patch`, the
/// `CreateConePatch(placement, radius, radius, 0, angle_deg, height)` patch swapped to u
/// along the axis, on `placement` itself instead of the frame its end circles' `IsArc`
/// fits give back: the patch's bottom circle's origin and X axis, Z along its linear
/// direction, the angles `[0, angle_deg]`, not inside out, its NURB reparameterised to the
/// patch's domain (status ignored, as by `IsNurbSurfaceCone`).
fn class_cylinder(
    k: &Kernel,
    placement: &Axis2Placement,
    radius: f64,
    angle_deg: f64,
    height: f64,
    patch: &BSplineSurface,
) -> Result<Cone> {
    let mut cone = Cone::new_bounded(
        placement.origin(),
        placement.x_axis(),
        placement.y_axis(),
        radius,
        radius,
        0.0,
        angle_deg,
        height,
        true,
        false,
        false,
    );
    ignore_status(cone.reparameterize(k, &patch.natural_uv_domain()))?;
    Ok(cone)
}

impl FilletSolver {
    /// `GetFilletCorner(lIndex)`: the fillet corner at the start (0) or end (1) vertex
    /// of the filleted edge; `None` for another index.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::vertex`]; [`SolidError::InvalidInput`] without an
    /// executive (upstream dereferences `NULL`). `corners` is the executive's
    /// `GetFilletCornerOfVertex` (a vertex without corner, or none, is `NULL`).
    pub fn fillet_corner(
        &self,
        b: &Brep,
        index: usize,
        corners: &dyn SplitCorners,
    ) -> Result<Option<FilletCornerId>> {
        if index > 1 {
            return Ok(None);
        }
        let vtx = self.vertex(b, index)?;
        if self.executive.is_none() {
            return Err(invalid("no fillet executive"));
        }
        Ok(vtx.and_then(|v| corners.corner_of_vertex(v)))
    }

    /// `CalcCylinderFilletGeom(rTsectPnts, pFilletGeom)`: builds the cylinder of a
    /// constant-radius circular fillet along a straight edge
    /// ([`FilletSolver::cylinder_fillet_geom_parts`]) and stores it into `fillet_geom`
    /// (`m_vFilletGeoms[0]` for `None`) of the pseudo B-rep `pseudo`; `b` is the B-rep being
    /// filleted.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::cylinder_fillet_geom_parts`]; then
    /// [`SolidError::InvalidInput`] / `SM_ERR_NULL_POINTER` for a geometry or rail that
    /// is missing from `pseudo` (upstream dereferences `NULL`).
    pub fn calc_cylinder_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts = Self::cylinder_fillet_geom_parts(ops, k, b, tsects)?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// The geometry of [`FilletSolver::calc_cylinder_fillet_geom`]: the cylinder
    /// (`CreateConePatch` with equal radii, UV swapped, `CopyAndAddAnalytics`), the two
    /// rail lines and the centre line, each parameterised on the cylinder's u range.
    /// The ends are extended by the extension factor where the solver extends.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the generator is not circular, the edge curve is not a line, the
    /// radius changes, or the arc angle is degenerate or near `pi`; those of
    /// `SetupOffsetValues` (`SM_ERR` for the base solver), the evaluations and the
    /// constructors; [`SolidError::InvalidInput`] where upstream dereferences `NULL`
    /// or for no tsect points.
    pub fn cylinder_fillet_geom_parts(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        tsects: &[TsectPnt],
    ) -> Result<FilletGeomParts> {
        Self::cylinder_fillet_geom_parts_of(ops, k, b, tsects, None)
    }

    /// `CalcLineSpineFilletGeom(crBlend, rTsectPnts, pFilletGeom)` (not upstream: the
    /// SolidCraft fork's tangency-labs/smlib@7ac037e, opt-in
    /// `Kernel::fixes.fillet_exact_round_classes`, WR-669): the cylinder of a round whose
    /// spine `blend` classifies as a line, built as [`FilletSolver::calc_cylinder_fillet_geom`]
    /// without its generator and `IsLine` gates.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::cylinder_fillet_geom_parts`] past its gates, and of the
    /// store.
    pub fn calc_line_spine_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        blend: &ExactBlend,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts = Self::cylinder_fillet_geom_parts_of(ops, k, b, tsects, Some(blend))?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// Sweep the section of a two-offset blend along its exact line spine between planes.
    /// A chord sweeps a plane and keeps its certified chord definition. A tangent conic
    /// sweeps an exact rational surface by translation.
    ///
    /// The sweep extends along the spine as the trace requires, with u along the spine
    /// and v across the section. Returns false where a support is curved.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for offsets that change between the stations or a foot not found on a
    /// face's quadric; [`SolidError::InvalidInput`] for no tsect points; those of
    /// `SetupOffsetValues`, the evaluations, the constructors and the store.
    pub fn calc_line_spine_two_offset_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        blend: &ExactBlend,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<bool> {
        // the chord's exact class is a line spine between planes; a plane beside a
        // cylinder (also a line spine) keeps its traced chord and its definition
        for rail in 0..2 {
            if !matches!(
                Self::chord_support(ops, rail)?.kind(),
                crate::surface::surface::SurfaceKind::Plane(_)
            ) {
                return Ok(false);
            }
        }
        let (t_first, t_last) = first_last(tsects)?;
        let start_uv0 = t_first.uv_pos(SrfIndex::First);
        let end_uv0 = t_last.uv_pos(SrfIndex::First);

        // the stations' centres: on the first offset at each end, offsets set for it
        let radius0 = offset_radius(ops, t_first)?;
        let center0 = eval_offset(k, ops.solver_mut(), 0, start_uv0)?;
        let radius1 = offset_radius(ops, t_last)?;
        let center1 = eval_offset(k, ops.solver_mut(), 0, end_uv0)?;
        if (radius1 - radius0).abs() > EFF_ZERO {
            return Err(fail(SolverFailure::RadiusNotConstant {
                start: radius0,
                end: radius1,
            }));
        }

        // the centres on the class's exact line, the rails' ends their feet on the faces'
        // quadrics (as the line class's cylinder, #2405)
        let on_line = |c: Point3| blend.point + blend.dir * (c - blend.point).dot(blend.dir);
        let mut center0 = on_line(center0);
        let mut center1 = on_line(center1);
        let [face0, face1] = &blend.faces;
        let foot = |q: &BlendQuadric, side: usize, c: Point3| {
            q.foot(c)
                .ok_or_else(|| fail(SolverFailure::FootNotFound { side }))
        };
        let mut start_pnt0 = foot(face0, 0, center0)?;
        let mut start_pnt1 = foot(face1, 1, center0)?;
        let mut end_pnt0 = foot(face0, 0, center1)?;
        let mut end_pnt1 = foot(face1, 1, center1)?;

        // run on past the stations as the line class's cylinder is
        let s = ops.solver();
        let f = s.surface_extension_factor;
        let span = center1.distance(center0);
        let ext_factor = if s.trace_reach_along > 0.0 && span > EFF_ZERO_SQRT {
            let along_f = s.trace_reach_along / span;
            if along_f > f {
                along_f
            } else {
                f
            }
        } else {
            f
        };
        let ext0 = ext_factor * (end_pnt0 - start_pnt0);
        let ext1 = ext_factor * (end_pnt1 - start_pnt1);
        let center_ext = ext_factor * (center1 - center0);
        if s.extend_before {
            start_pnt0 -= ext0;
            start_pnt1 -= ext1;
            center0 -= center_ext;
        }
        if s.extend_after {
            end_pnt0 += ext0;
            end_pnt1 += ext1;
            center1 += center_ext;
        }

        // u runs along the spine and v from the first rail to the second.
        let surface = if fsg_type(ops.solver())? == FilletSurfaceGeneratorType::Conic {
            let start = Self::tangent_conic(center0, start_pnt0, start_pnt1)?;
            let mut end = start.clone();
            let mut translation = Axis2Placement::default();
            translation.translate(center1 - center0);
            end.transform(&translation, None)?;
            Surface::from(BSplineSurface::create_ruled_surface(
                &start,
                &end,
                SurfParamType::U,
            )?)
        } else {
            let patch = BSplineSurface::create_bilinear_surface(
                start_pnt0, end_pnt0, start_pnt1, end_pnt1,
            )?;
            let mut plane = patch.copy_and_add_analytics(k)?;
            let chord = Self::line_spine_chord(
                ops,
                k,
                [start_pnt0, start_pnt1],
                [center0, center1],
                b.tolerance(),
            )?;
            chord.recertify(k, &plane)?;
            plane.set_exact_round(Some(chord));
            plane
        };
        let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
        let rail0 = surface
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.min.y, 0.0, None, false)?
            .curve;
        let rail_ivl0 = rail0.natural_interval();
        let rail1 = surface
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let rail_ivl1 = rail1.natural_interval();
        let u_range = Extent1d::from_min_max(uv_domain.min.x, uv_domain.max.x);
        let center_line = line_segment(center0, center1, &u_range)?;
        let parts = FilletGeomParts {
            surface,
            rails: [rail0, rail1],
            rail_intervals: [Some(rail_ivl0), Some(rail_ivl1)],
            center_line: Some(Curve::from(center_line)),
        };
        store_parts(ops.solver(), pseudo, fillet_geom, parts)?;
        Ok(true)
    }

    /// A rational quadratic with its middle control point at the tangent intersection.
    /// With equal setbacks the control triangle is isosceles, so the middle weight
    /// sin(wedge / 2) makes the ordinary circular section. Scaling each setback along
    /// its ray is an affine map of that circle and preserves the rational weights.
    ///
    /// `center` is the offsets' meeting point, whose feet are the rails. In an acute wedge
    /// with unequal setbacks it lies past one face (a negative offset, #31223), and the
    /// direction from that face's rail to it points out of the wedge. The tangent lines and
    /// their corner do not depend on that direction's sense, but the weight does, so each
    /// direction is turned to point inside the wedge, towards the other rail: the weight is
    /// then sin(wedge / 2) on every wedge. Inside the wedge nothing is turned, and the
    /// section is the same as before, bit for bit.
    fn tangent_conic(center: Point3, first: Point3, second: Point3) -> Result<BSplineCurve> {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};

        let inward = |n: Vec3, towards: Vec3| if n.dot(towards) < 0.0 { -n } else { n };
        let n0 = inward((center - first).unitize()?, second - first);
        let n1 = inward((center - second).unitize()?, first - second);
        let tangent = n0.cross(n1).cross(n0).unitize()?;
        let divisor = tangent.dot(n1);
        let weight = (0.5 * (1.0 + n0.dot(n1))).sqrt();
        if !(divisor > EFF_ZERO && weight > 0.0 && weight < 1.0) {
            return Err(SolidError::invalid_input(
                OP,
                "a conic section needs a nondegenerate wedge",
            ));
        }
        let corner = first + tangent * ((second - first).dot(n1) / divisor);
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &[first, corner, second],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, weight, 1.0]),
            trim: None,
        })
    }

    /// The face the solver's `rail` runs on: its offset's base surface.
    fn chord_support(ops: &dyn FilletSolverOps, rail: usize) -> Result<&Surface> {
        Ok(ops
            .solver()
            .surface(rail)?
            .ok_or_else(|| {
                SolidError::blend(
                    OP,
                    BlendFailure::InputMissing(crate::error::blend::BlendInput::SupportSurface {
                        rail,
                    }),
                )
            })?
            .surface
            .base_surface())
    }

    /// The definition [`FilletSolver::calc_line_spine_two_offset_geom`]'s plane keeps: the
    /// chord between its two planar supports (`ExactRound::chord`), read at `feet` (the
    /// rails' first ends) and the centre `centres[0]` on the offsets' line, with the
    /// centre's signed offsets along the faces' normals; its sizes are those the solver
    /// was made for where they give those offsets, else the offsets' own at the wedge
    /// between the faces. The leader is the centre line from `centres[0]` to `centres[1]`;
    /// placements are decided within `tol` (the body's).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a support that is not a plane or sizes that fold;
    /// those of the evaluations and the definition.
    fn line_spine_chord(
        ops: &dyn FilletSolverOps,
        k: &Kernel,
        feet: [Point3; 2],
        centres: [Point3; 2],
        tol: f64,
    ) -> Result<crate::surface::procedural_blend::exact::ExactRound> {
        use crate::blend::fillet_exact::ClassInputs;
        use crate::nurbs::knots::Side;
        use crate::surface::procedural_blend::chamfer::ChamferDefinition;
        use crate::surface::procedural_blend::exact::ExactRound;
        use crate::surface::surface::SurfaceKind;
        let [c0, c1] = centres;
        let supports = [Self::chord_support(ops, 0)?, Self::chord_support(ops, 1)?];
        let mut uv = [Point2::new(0.0, 0.0); 2];
        let mut signed = [0.0; 2];
        let mut inward = [Vec3::ZERO; 2];
        let [foot0, foot1] = feet;
        for (i, ((support, foot), other)) in
            supports.iter().zip(feet).zip([foot1, foot0]).enumerate()
        {
            let SurfaceKind::Plane(pl) = support.kind() else {
                return Err(SolidError::invalid_input(
                    OP,
                    "a chord's support is not a plane",
                ));
            };
            let w = pl.project_point_to_uv_domain(foot);
            let normal = support
                .evaluate_normal(k, w, Side::Left, Side::Left)?
                .unitize()?;
            let off = (c0 - foot).dot(normal);
            let (Some(u), Some(o), Some(n)) = (uv.get_mut(i), signed.get_mut(i), inward.get_mut(i))
            else {
                return Err(SolidError::invalid_input(OP, "a chord has two supports"));
            };
            *u = w;
            *o = off;
            // the face's normal turned towards the wedge the chamfer cuts: the side the
            // other face's foot is on, the centre's side too, and defined where the
            // centre lies on the face (an offset of 0)
            *n = if (other - foot).dot(normal) >= 0.0 {
                normal
            } else {
                normal * -1.0
            };
        }
        let [n0, n1] = inward;
        let wedge = PI - det::acos(n0.dot(n1).clamp(-1.0, 1.0));
        let offsets = signed.map(f64::abs);
        let chamfer = match ops.solver().chamfer {
            Some(c) if c.holds(offsets) => c,
            // (the offset of the face an angle is measured from is 0 or negative where the wall
            // leans as far as the angle or further, so its side is the wedge's, not the centre's)
            _ => {
                let mut directed = [0.0; 2];
                for ((d, n), foot) in directed.iter_mut().zip(inward).zip(feet) {
                    *d = (c0 - foot).dot(n);
                }
                ChamferDefinition::of_offsets(directed, wedge)?
            }
        };
        let mut leader = BSplineCurve::create_line_segment(3, c0, c1)?;
        leader.set_out_of_bounds_enabled(true);
        let inputs = ClassInputs {
            uv,
            offsets: signed,
            centre: c0,
            tol,
            ball_on_collapsed: false,
            radii_can_change: false,
        };
        ExactRound::chord(k, supports, chamfer, Some(&leader), inputs)
    }

    /// [`FilletSolver::cylinder_fillet_geom_parts`], or with `class` (the round's exact
    /// class, a line) `CalcLineSpineFilletGeom`'s: the same body without the generator and
    /// `IsLine` gates.
    fn cylinder_fillet_geom_parts_of(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        tsects: &[TsectPnt],
        class: Option<&ExactBlend>,
    ) -> Result<FilletGeomParts> {
        let s = ops.solver();
        let e = filleted_edge(s, b)?;

        // Check for Edge's curve domain being bigger than the Edge domain.
        let curve = checked_edge_curve(k, s, b, e)?;

        // no work - not a circular cross-section on a straight line (the class decides it:
        // no gate)
        if class.is_none() && (!is_circular_fsg(s)? || curve.is_line(k, 3, ANALYTIC_TOL)?.is_none())
        {
            return Err(fail(SolverFailure::AnalyticShapeDoesNotApply {
                shape: AnalyticShape::Cylinder,
            }));
        }

        // get start and end Offset Surface UV points
        let (t_first, t_last) = first_last(tsects)?;
        let start_uv0 = t_first.uv_pos(SrfIndex::First);
        let start_uv1 = t_first.uv_pos(SrfIndex::Second);
        let end_uv0 = t_last.uv_pos(SrfIndex::First);
        let end_uv1 = t_last.uv_pos(SrfIndex::Second);

        // set OffsetSurface offset = radius for begin point and get sCenter0
        let radius0 = offset_radius(ops, t_first)?;
        let mut center0 = eval_offset(k, ops.solver_mut(), 0, start_uv0)?;

        // set OffsetSurface offset = radius for end point and get sCenter1
        let radius1 = offset_radius(ops, t_last)?;
        let mut center1 = eval_offset(k, ops.solver_mut(), 0, end_uv0)?;

        // check state - cylinder case = constant radius fillets
        if (radius1 - radius0).abs() > EFF_ZERO {
            // Non-cylinder case
            return Err(fail(SolverFailure::RadiusNotConstant {
                start: radius0,
                end: radius1,
            }));
        }

        // Evaluate points on base surfaces.  Use a zero-offset offset surface
        // instead of the base surface, in order to handle extended surfaces.
        let s = ops.solver_mut();
        s.set_surfaces_to_zero_offset()?;
        let mut start_pnt0 = eval_offset(k, s, 0, start_uv0)?;
        let mut start_pnt1 = eval_offset(k, s, 1, start_uv1)?;
        let mut end_pnt0 = eval_offset(k, s, 0, end_uv0)?;
        let mut end_pnt1 = eval_offset(k, s, 1, end_uv1)?;
        s.reload_surface_offsets()?;

        // Not the fork (#2405): the class's centres are the stations' on its exact line,
        // the rails' ends their feet on the faces' quadrics
        if let Some(class) = class {
            let on_line = |c: Point3| class.point + class.dir * (c - class.point).dot(class.dir);
            center0 = on_line(center0);
            center1 = on_line(center1);
            let [face0, face1] = &class.faces;
            let foot = |q: &BlendQuadric, side: usize, c: Point3| {
                q.foot(c)
                    .ok_or_else(|| fail(SolverFailure::FootNotFound { side }))
            };
            start_pnt0 = foot(face0, 0, center0)?;
            start_pnt1 = foot(face1, 1, center0)?;
            end_pnt0 = foot(face0, 0, center1)?;
            end_pnt1 = foot(face1, 1, center1)?;
        }

        // get extension vectors along each rail curve and the center curve
        let f = s.surface_extension_factor;
        let span = center1.distance(center0);
        let ext_factor = if s.trace_reach_along > 0.0 && span > EFF_ZERO_SQRT {
            let along_f = s.trace_reach_along / span;
            if along_f > f {
                along_f
            } else {
                f
            }
        } else {
            f
        };
        let ext0 = ext_factor * (end_pnt0 - start_pnt0);
        let ext1 = ext_factor * (end_pnt1 - start_pnt1);
        let center_ext = ext_factor * (center1 - center0);

        // when extending the start of the fillet (solidcraft#32352: extending a
        // constant-radius cylinder along its axis preserves `radius0`; recomputing
        // `center0.distance(start_pnt0)` in world coordinates rounds to the ULP of
        // `center0` far from the origin)
        if s.extend_before {
            start_pnt0 -= ext0;
            start_pnt1 -= ext1;
            center0 -= center_ext;
        }

        // when extending the end of the fillet
        if s.extend_after {
            end_pnt0 += ext0;
            end_pnt1 += ext1;
            center1 += center_ext;
        }

        // get the cylinder parameters
        let mut x_vec = start_pnt0 - center0;
        let mut y_vec = start_pnt1 - center0;
        let axis_of_revolution = center1 - center0;
        let height = axis_of_revolution.length();

        // Get angle of revolution
        let mut angle = axis_of_revolution.ccw_angle_between(x_vec, y_vec)?;

        // check state - avoid degenerate zero arc cylinders
        if angle.abs() < EFF_ZERO_SQRT {
            return Err(fail(SolverFailure::SweepAngleTooSmall { angle })); // Degenerate case here
        }

        // check state - avoid fillet arcs equal or greater than Pi
        if angle.abs() > PI - EFF_ZERO_SQRT {
            // Nearly 180 degree case here
            return Err(fail(SolverFailure::SweepAngleNearHalfTurn { angle }));
        }

        // swap center to start vectors to force rotation angle to be positive
        if angle < 0.0 {
            std::mem::swap(&mut x_vec, &mut y_vec);
            angle = axis_of_revolution.ccw_angle_between(x_vec, y_vec)?;
        }

        // check state - avoid degenerate zero arc cylinders
        if angle < EFF_ZERO {
            return Err(fail(SolverFailure::SweepAngleTooSmall { angle }));
        }

        // convert radians to degrees
        let angle = rad_to_deg(angle);

        // orthogonalize and normalize sXVec and sYVec
        let mut placement = Axis2Placement::default();
        y_vec = axis_of_revolution.cross(x_vec);
        let x_vec = x_vec.unitize()?;
        let y_vec = y_vec.unitize()?;

        // set up a coordinate system for cylinder center line
        placement.set_canonical(center0, x_vec, y_vec)?;

        // Create a temporary cylindrical cone patch
        let mut cone_patch = BSplineSurface::create_cone_patch(
            &placement,
            radius0,
            radius0,
            0.0,
            angle,
            height,
            NurbCircleParam::Quadratic,
        )?;

        // CreateConePatch() makes a STEP-parameterized cone,
        // we go the other way: u along the edge, v around the fillet surface.
        // fork 66b02de passes this on (SER)
        cone_patch.swap_uv()?;

        // Copy pConePatch, when possible as an analytic surface. Not the fork (#2405): the
        // class's cylinder is the analytic cone CopyAndAddAnalytics recognises in the patch,
        // on the frame the patch was built on, not one refitted from its end circles
        let cylinder = if class.is_some() {
            Surface::from(class_cylinder(
                k,
                &placement,
                radius0,
                angle,
                height,
                &cone_patch,
            )?)
        } else {
            cone_patch.copy_and_add_analytics(k)?
        };

        // get cylinder u parameter range
        let uv_domain = cylinder.natural_uv_domain_with_nurb(k)?;
        let rail_crv_ivl = Extent1d::from_min_max(uv_domain.min.x, uv_domain.max.x);

        // Calc Rail0, Rail1 - set their extent = cylinder u parameter range
        let rail0 = line_segment(start_pnt0, end_pnt0, &rail_crv_ivl)?;
        let rail1 = line_segment(start_pnt1, end_pnt1, &rail_crv_ivl)?;

        // Calc and store centerline
        let center_line = line_segment(center0, center1, &rail_crv_ivl)?;

        Ok(FilletGeomParts {
            surface: cylinder,
            rails: [Curve::from(rail0), Curve::from(rail1)],
            rail_intervals: [None, None],
            center_line: Some(Curve::from(center_line)),
        })
    }

    /// `CalcConeFilletGeom(rTsectPnts, pFilletGeom)`: builds the cone of a circular
    /// fillet along a straight edge ([`FilletSolver::cone_fillet_geom_parts`]) and
    /// stores it into `fillet_geom` (`m_vFilletGeoms[0]` for `None`) of the pseudo
    /// B-rep `pseudo`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::cone_fillet_geom_parts`] and of
    /// [`FilletSolver::calc_cylinder_fillet_geom`]'s store.
    pub fn calc_cone_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts = Self::cone_fillet_geom_parts(ops, k, b, tsects)?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// The geometry of [`FilletSolver::calc_cone_fillet_geom`]: the first rail's line
    /// revolved about the centre line (`SmSurfOfRevolution::CreateCanonical`, its sweep
    /// limited to the fillet angle, UV swapped), its generator copy and its v-max iso
    /// curve as rails, and the centre line extended at both ends.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the generator is not circular, the edge curve is not a line, or the
    /// arc angle is degenerate or near `pi`; those of `SetupOffsetValues`, the
    /// evaluations and the constructors; `SM_ERR_NULL_POINTER` for a missing generator;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL`.
    pub fn cone_fillet_geom_parts(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        tsects: &[TsectPnt],
    ) -> Result<FilletGeomParts> {
        let s = ops.solver();
        let e = filleted_edge(s, b)?;

        // Check for Edge's curve domain being bigger than the Edge domain.
        let curve = checked_edge_curve(k, s, b, e)?;

        // no work - not a circular cross-section on a line
        if !is_circular_fsg(s)? || curve.is_line(k, 3, ANALYTIC_TOL)?.is_none() {
            return Err(fail(SolverFailure::AnalyticShapeDoesNotApply {
                shape: AnalyticShape::Cone,
            }));
        }

        // Get some parameters for surf-of-revo creation
        let (t_first, t_last) = first_last(tsects)?;
        let start_uv0 = t_first.uv_pos(SrfIndex::First);
        let start_uv1 = t_first.uv_pos(SrfIndex::Second);
        let end_uv0 = t_last.uv_pos(SrfIndex::First);
        let end_uv1 = t_last.uv_pos(SrfIndex::Second);
        let _radius0 = offset_radius(ops, t_first)?;
        let mut center0 = eval_offset(k, ops.solver_mut(), 0, start_uv0)?;
        let _radius1 = offset_radius(ops, t_last)?;
        let mut center1 = eval_offset(k, ops.solver_mut(), 0, end_uv0)?;

        // Evaluate points on base surfaces.  Use a zero-offset offset surface
        // instead of the base surface, in order to handle extended surfaces.
        let s = ops.solver_mut();
        s.set_surfaces_to_zero_offset()?;
        let mut start_pnt0 = eval_offset(k, s, 0, start_uv0)?;
        let start_pnt1 = eval_offset(k, s, 1, start_uv1)?;
        let mut end_pnt0 = eval_offset(k, s, 0, end_uv0)?;
        let _end_pnt1 = eval_offset(k, s, 1, end_uv1)?;
        s.reload_surface_offsets()?;

        // Get origin & axis of revolution
        let v0 = start_pnt0 - center0;
        let v1 = start_pnt1 - center0;
        let mut axis_of_revolution = (center1 - center0).unitize()?;
        let angle = axis_of_revolution.ccw_angle_between(v0, v1)?;
        if angle.abs() < EFF_ZERO_SQRT {
            return Err(fail(SolverFailure::SweepAngleTooSmall { angle })); // Degenerate case here
        }
        if angle.abs() > PI - EFF_ZERO_SQRT {
            // Nearly 180 degree case here
            return Err(fail(SolverFailure::SweepAngleNearHalfTurn { angle }));
        }
        if angle < 0.0 {
            axis_of_revolution = -axis_of_revolution;
        }
        let angle = axis_of_revolution.ccw_angle_between(v0, v1)?;
        if angle < EFF_ZERO {
            return Err(fail(SolverFailure::SweepAngleTooSmall { angle }));
        }
        let angle = rad_to_deg(angle);

        let v0 = v0.unitize()?;
        let mut placement = Axis2Placement::default();
        let x_vec = v0;
        let y_vec = axis_of_revolution.cross(x_vec);
        let x_vec = x_vec.unitize()?;
        let y_vec = y_vec.unitize()?;
        placement.set_canonical(center0, x_vec, y_vec)?;
        let _ = placement;

        // Calc generator curve (Rail0)
        let f = s.surface_extension_factor;
        let dir = end_pnt0 - start_pnt0;
        let ext = dir * f;
        if s.extend_before {
            start_pnt0 -= ext;
        }
        if s.extend_after {
            end_pnt0 += ext;
        }
        let gen_curve = BSplineCurve::create_line_segment(3, start_pnt0, end_pnt0)?;

        // Now, create surface of revolution
        let mut cone = SurfOfRevolution::create_canonical(
            k,
            Curve::from(gen_curve),
            center0,
            axis_of_revolution,
            false,
        )?;
        let mut step_domain = cone.step_uv_domain();
        let mut uv_max = step_domain.max;
        uv_max.x = angle;
        step_domain = Extent2d::from_points(step_domain.min, uv_max);
        cone.adjust_step_uv_domain(k, &step_domain)?;
        let mut cone = Surface::from(cone);
        // fork 66b02de passes this on (SER)
        cone.swap_uv(k)?;

        let uv_domain = cone.natural_uv_domain_with_nurb(k)?;
        let ivl = Extent1d::from_min_max(uv_domain.min.x, uv_domain.max.x);

        // Calc rail0
        let gen = match cone.kind() {
            crate::surface::surface::SurfaceKind::SurfOfRevolution(r) => r.gen_curve(),
            _ => None,
        }
        .ok_or_else(|| invalid("surface of revolution without generator"))?;
        let mut rail_crv0 = gen.copy(k)?;
        rail_crv0.edit_parameterization(k, &ivl)?;
        let crv_ivl0 = rail_crv0.natural_interval();

        // Calc Rail1
        let rail_crv1 = cone
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let crv_ivl1 = rail_crv1.natural_interval();

        // Calc centerline
        let dir = center1 - center0;
        let ext = dir * f;
        center0 -= ext;
        center1 += ext;
        let mut center_line = BSplineCurve::create_line_segment(3, center0, center1)?;
        center_line.edit_parameterization(&ivl)?;

        Ok(FilletGeomParts {
            surface: cone,
            rails: [rail_crv0, rail_crv1],
            rail_intervals: [Some(crv_ivl0), Some(crv_ivl1)],
            center_line: Some(Curve::from(center_line)),
        })
    }

    /// `CalcTorusFilletGeom(rTsectPnts, pFilletGeom)`: builds the torus of a
    /// constant-radius circular fillet along a circular edge
    /// ([`FilletSolver::torus_fillet_geom_parts`]) and stores it into `fillet_geom`
    /// (`m_vFilletGeoms[0]` for `None`) of the pseudo B-rep `pseudo`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::torus_fillet_geom_parts`] and of
    /// [`FilletSolver::calc_cylinder_fillet_geom`]'s store.
    pub fn calc_torus_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts = Self::torus_fillet_geom_parts(ops, k, b, pseudo, tsects, fillet_geom)?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// The geometry of [`FilletSolver::calc_torus_fillet_geom`]: the cross-section arc
    /// through the rail points revolved about the edge circle's axis
    /// (`SmSurfOfRevolution::CreateCanonical`, the sweep extended where the solver
    /// extends, at most 360 degrees, the seam moved by `pi` for a full-circle torus of an
    /// open edge, rotated back by the extension angle when extending before), and its
    /// v-min and v-max iso curves as rails (no centre line).
    ///
    /// # Errors
    ///
    /// With the opt-in `Kernel::fixes.fillet_chamfer_cone_on_arc` (not upstream, WR-421) a
    /// linear generator is revolved too, into a cone, and that revolution is stored as the
    /// cone `CopyAndAddAnalytics` finds in its NURBS form, the rails made on it (WR-572).
    /// Not upstream: a section centred on the arc's axis has its rail points turned into
    /// the half-planes through the edge's ends and takes the edge's start for the nearest
    /// point (WR-422); a start rail point within the solver's tolerance of the arc's axis
    /// is moved onto the axis (WR-592); the span is the turn from the start section to the
    /// end one, without `IsArc`'s start angle (WR-568), and exactly 360 degrees along a
    /// whole closed edge whose end section is its start one (WR-789).
    ///
    /// `SM_ERR` when the generator cannot be revolved, the edge curve is not an arc, a
    /// radius needed by the section is tiny or changes, or the nearest edge point is not
    /// unique; those of `SetupOffsetValues`, the evaluations and the constructors;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (also a rail
    /// missing from `pseudo` in the rail end checks of an open edge that does not extend
    /// after).
    ///
    /// The rail end checks may set the solver's extend-after flag
    /// (`m_bExtendAfter = TRUE`), which stays set.
    pub fn torus_fillet_geom_parts(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<FilletGeomParts> {
        Self::torus_fillet_geom_parts_of(ops, k, b, pseudo, tsects, fillet_geom, None)
    }

    /// `CalcCircleSpineFilletGeom(crBlend, rTsectPnts, pFilletGeom)` (not upstream: the
    /// SolidCraft fork's tangency-labs/smlib@7ac037e, opt-in
    /// `Kernel::fixes.fillet_exact_round_classes`, WR-669): the section of a round whose
    /// spine `blend` classifies as a circle turned about the faces' common axis (the
    /// class's), built as [`FilletSolver::calc_torus_fillet_geom`] without its generator
    /// and `IsArc` gates. The frame is the class axis with its origin where the axis meets
    /// the plane through the edge's start square to it, its x axis the world x (y when the
    /// axis is within `acos(0.9)` of x) made square to the axis; there is no `IsArc` start
    /// angle, so the span is the turn from the start section, as in
    /// [`FilletSolver::torus_fillet_geom_parts`].
    ///
    /// # Errors
    ///
    /// `SM_ERR_INVALID_INPUT` from `Unitize` of a zero axis or x axis; those of
    /// [`FilletSolver::torus_fillet_geom_parts`] past its gates, and of the store.
    pub fn calc_circle_spine_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        blend: &ExactBlend,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts =
            Self::torus_fillet_geom_parts_of(ops, k, b, pseudo, tsects, fillet_geom, Some(blend))?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// [`FilletSolver::torus_fillet_geom_parts`], or with `class` (the round's exact
    /// class, a circle) `CalcCircleSpineFilletGeom`'s.
    #[allow(clippy::too_many_arguments)]
    fn torus_fillet_geom_parts_of(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
        class: Option<&ExactBlend>,
    ) -> Result<FilletGeomParts> {
        let s = ops.solver();
        let e = filleted_edge(s, b)?;

        // Check for Edge's curve domain being bigger than the Edge domain.
        let curve = checked_edge_curve(k, s, b, e)?;

        // no work - not a circular cross-section on a circular arc (with
        // `fixes.fillet_chamfer_cone_on_arc`, or a linear one: its revolution is a cone)
        // Side effect: get circular arc RefFrame, Radius, StartAng, and EndAng (only the
        // frame is used: the span is the turn from the start section, WR-568).
        let section = fsg_type(s)?;
        let linear_section =
            k.fixes.fillet_chamfer_cone_on_arc && section == FilletSurfaceGeneratorType::Linear;
        let ref_frame = if let Some(class) = class {
            // WR-669: the circular or linear cross-section turned about the faces' common
            // axis (the class's); the frame's origin: the centre of the edge's circle, where
            // the axis meets the edge's plane
            let z = class.dir.unitize()?;
            let (edge_pnt, _) = curve_pv(k, &curve, edge::interval(b, e)?.min())?;
            let centre = class.point + z * (edge_pnt - class.point).dot(z);
            let mut x = if z.x.abs() < 0.9 {
                Vec3::new(1.0, 0.0, 0.0)
            } else {
                Vec3::new(0.0, 1.0, 0.0)
            };
            x = x - z * x.dot(z);
            let x = x.unitize()?;
            let mut frame = Axis2Placement::default();
            frame.set_canonical(centre, x, z.cross(x))?;
            frame
        } else {
            let not_torus = || {
                fail(SolverFailure::AnalyticShapeDoesNotApply {
                    shape: AnalyticShape::Torus,
                })
            };
            if section != FilletSurfaceGeneratorType::Circular && !linear_section {
                return Err(not_torus());
            }
            let Some((ref_frame, _arc_radius, _start_ang, _end_ang)) =
                curve.is_arc(k, 11, ANALYTIC_TOL)?
            else {
                return Err(not_torus());
            };
            ref_frame
        };

        // select new fillet surface storage spot
        let fillet_geom = match fillet_geom {
            Some(fg) => fg,
            None => s.first_fillet_geom()?,
        };
        let fillet_geom_id = fillet_geom;

        // Get rotation point and axis for surf-of-revolution creation
        let mut axis_of_revolution = ref_frame.z_axis();
        let mut origin = ref_frame.origin();

        // Locate the generating curve(arc)
        let (t_first, t_last) = first_last(tsects)?;
        let start_uv0 = t_first.uv_pos(SrfIndex::First);
        let start_uv1 = t_first.uv_pos(SrfIndex::Second);

        // get centerPoint = offsetSurface0(uvPnt0)
        let mut arc_center = eval_offset(k, ops.solver_mut(), 0, start_uv0)?;

        // get cross-section radius size at begin and end fillet points
        let radius = offset_radius(ops, t_first)?;
        let radius1 = offset_radius(ops, t_last)?;
        // A sized chamfer joins its two feet even when its centre lies on one support.
        // The line constructor checks that the feet themselves are separated.
        if radius < EFF_ZERO && !(linear_section && ops.solver().chamfer.is_some()) {
            return Err(fail(SolverFailure::RadiusVanishes { radius }));
        }
        if (radius1 - radius).abs() > EFF_ZERO {
            return Err(fail(SolverFailure::RadiusNotConstant {
                start: radius,
                end: radius1,
            }));
        }

        // Evaluate points on base surfaces.  Use a zero-offset offset surface
        // instead of the base surface, in order to handle extended surfaces.
        let s = ops.solver_mut();
        s.set_surfaces_to_zero_offset()?;
        let mut p0 = eval_offset(k, s, 0, start_uv0)?; // sP0 = rail1 point
        let mut p1 = eval_offset(k, s, 1, start_uv1)?; // sP1 = rail2 point
        s.reload_surface_offsets()?;

        // Not upstream (WR-422): when the section's centre lies on the arc's axis the rail
        // points carry no angle, so turn them into the half-planes through the edge's ends.
        let ivl = edge::interval(b, e)?;
        let unit_axis = ref_frame.z_axis().unitize()?;
        let axis_pnt = ref_frame.origin();
        let center_tol = ops.solver().approx_tol_3d;
        let center_on_axis = {
            let off = arc_center - axis_pnt;
            (off - unit_axis * off.dot(unit_axis)).length() < center_tol
        };
        let start_on_extension =
            class.is_some() && section_on_extension(k, ops.solver(), [start_uv0, start_uv1])?;
        let edge_ends = if center_on_axis {
            let (start, _) = curve_pv(k, &curve, ivl.min())?;
            let (end, _) = curve_pv(k, &curve, ivl.max())?;
            turn_into_half_plane(axis_pnt, unit_axis, start, center_tol, &mut p0);
            turn_into_half_plane(axis_pnt, unit_axis, start, center_tol, &mut p1);
            Some((start, end))
        } else if let Some(class) = class.filter(|_| start_on_extension) {
            // Not upstream (#17263): a start section past a face, on its extension (G1,
            // ruled), which leaves a face of revolution there, stood off the half-plane
            // through the axis (5.5e-6 for a 0.2 round 330 from the axis), and the arc
            // through it, revolved, was no longer the revolution its generator names. As the
            // line class's (#2405), that section is the class's: the station on its exact
            // centre circle in the half-plane through the solver's centre, its rail points
            // that centre's feet on the faces' quadrics.
            (arc_center, p0, p1) = class_section(class, arc_center)?;
            None
        } else {
            None
        };

        // Not upstream (WR-592): a rail point within the tolerance of the axis turns round
        // it in a circle smaller than the tolerance, a point: it is the axis's point, so the
        // surface is exactly singular there.
        let mut moved = false;
        for rail_pnt in [&mut p0, &mut p1] {
            let off = *rail_pnt - axis_pnt;
            let on_axis = axis_pnt + unit_axis * off.dot(unit_axis);
            if on_axis.distance(*rail_pnt) < center_tol {
                moved |= *rail_pnt != on_axis;
                *rail_pnt = on_axis;
            }
        }
        // Not upstream (#31946): a rail point put on the axis from `e` off it is
        // `sqrt(r^2 + e^2)` from the arc's centre and the other end still `r`, which differ by
        // more than an arc's two radii may. The arc keeps its ends and its radius: its centre
        // is the point `r` from both, on the side it was, about `e^2 / 2r` away.
        // Not upstream (solidcraft#40886): so it is where the solver left the centre a few 1e-11 off:
        // both ends within its tolerance of the radius, their distances apart by more than an
        // arc's may be (3 mm off a turned post 8 mm round, 13 mm up: 2.9e-11 over 2.7e-11).
        let (r0, r1) = (p0.distance(arc_center), p1.distance(arc_center));
        let uneven = (r0 - r1).abs()
            > EFF_ZERO * (1.0 + p0.max_dimension() + arc_center.max_dimension())
            && (r0 - radius).abs().max((r1 - radius).abs()) < center_tol;
        if (moved || uneven) && section == FilletSurfaceGeneratorType::Circular && !linear_section {
            arc_center = centre_a_radius_from(arc_center, radius, p0, p1)?;
        }

        // allocate the arc from the points [centerPoint, sP0, sP1] (a linear section: the
        // line from rail to rail)
        let mut arc = if section == FilletSurfaceGeneratorType::Conic {
            Self::tangent_conic(arc_center, p0, p1)?
        } else if linear_section {
            BSplineCurve::create_line_segment(3, p0, p1)?
        } else {
            BSplineCurve::create_arc_from_points(arc_center, p0, p1, NurbCircleParam::Quadratic)?
        };

        // Determine if we need to reverse the axis of revolution
        // Not upstream (#17594, WR-422): as for the end section below, a rail point on the
        // axis carries no direction about it, not only one at the origin: where a face's
        // offset collapses onto the axis (a cylinder of the ball's radius beside a plane
        // square to it) the plane's rail point is the ball's pole, on the axis a radius above
        // the origin, and the turn and the axis's sense were taken from that point. On the
        // axis is within the solver's tolerance (`center_tol`), as WR-592 snaps a rail point
        // above, not within an absolute 1e-8, which rounding far from the origin exceeds
        // Not upstream (#32353): where rail 0's point is so near the axis that its rounding would
        // show, the turn is read at rail 1 in both sections. Rounding `d` in a point `r` off the
        // axis turns its direction by `d / r`, which the section carries out to rail 1, `R` off
        // the axis, as a gap `d R / r` there: past the solver's tolerance where a round runs
        // round one hardly wider than itself (`d` 2e-8, `r` 2e-5, `R` 4000). Rails on opposite
        // sides of the axis turn opposite ways: rail 0's is kept.
        let off_axis = |p: Point3| {
            let v = p - axis_pnt;
            v - unit_axis * v.dot(unit_axis)
        };
        let (off0, off1) = (off_axis(p0), off_axis(p1));
        let carried = EFF_ZERO * (1.0 + p0.max_dimension()) * off1.length();
        let turn_at_1 = carried > center_tol * off0.length() && off0.dot(off1) > 0.0;
        let mut vec = if turn_at_1 { p1 } else { p0 } - origin;
        if axis_of_revolution.cross(vec).length() < center_tol {
            vec = p1 - origin;
        }
        let dir = axis_of_revolution.cross(vec); // Start direction of rail curves

        // get circular to-be-filleted edge->curve point (pos,tang) nearest to arcCenter Point
        // (with the centre on the axis every point is as near: the edge's start, whose
        // half-plane the section was turned into)
        let near_tan = if center_on_axis {
            curve_pv(k, &curve, ivl.min())?.1
        } else {
            let sols = curve.global_point_solve(
                k,
                &ivl,
                SolverOperation::Minimize,
                arc_center,
                ANALYTIC_TOL,
                SolutionRequested::Single,
                &GlobalPointSolveOptions::<crate::topology::ObjectHandle>::default(),
            )?;
            let [near] = sols.as_slice() else {
                return Err(fail(SolverFailure::NoSingleCurveFoot { count: sols.len() }));
            };
            let t_near = near.start.param(0)?;
            curve_pv(k, &curve, t_near)?.1
        };

        // when to-be-filleted edge tangent nearest sweep curve opposes initial sweep direction
        if near_tan.dot(dir) < 0.0 {
            axis_of_revolution = -axis_of_revolution;
        }

        // Recalculate the origin of torus (see upstream notes).
        let tmp_vec = arc_center - origin;
        origin += axis_of_revolution * tmp_vec.dot(axis_of_revolution);

        // Evaluate points at the ends of the rail curves embedded within the base surfaces.
        let end_uv0 = t_last.uv_pos(SrfIndex::First);
        let end_uv1 = t_last.uv_pos(SrfIndex::Second);
        let s = ops.solver_mut();
        s.set_surfaces_to_zero_offset()?;
        let mut end_p0 = eval_offset(k, s, 0, end_uv0)?; // sEndP0 = rail1 point
        let mut end_p1 = eval_offset(k, s, 1, end_uv1)?; // sEndP1 = rail2 point
        s.reload_surface_offsets()?;
        let end_on_extension = class.is_some() && section_on_extension(k, s, [end_uv0, end_uv1])?;
        if let Some((_, end)) = edge_ends {
            turn_into_half_plane(axis_pnt, unit_axis, end, center_tol, &mut end_p0);
            turn_into_half_plane(axis_pnt, unit_axis, end, center_tol, &mut end_p1);
        } else if let Some(class) = class.filter(|_| end_on_extension) {
            // Not upstream (#17263): an end section past a face as the start one, by the class
            let end_centre = eval_offset(k, s, 0, end_uv0)?;
            (_, end_p0, end_p1) = class_section(class, end_centre)?;
        }

        // (#32353: at the start section's rail)
        let mut end_vec = if turn_at_1 { end_p1 } else { end_p0 } - origin;

        // If sEndVec is zero or parallel to sAxisOfRev, use sEndP1.
        // (#17594: on the axis within the solver's tolerance, as the start section's)
        let temp_cross = axis_of_revolution.cross(end_vec);
        if temp_cross.length() < center_tol {
            end_vec = end_p1 - origin;
        }

        // CCWAngleBetween status ignored upstream: dSpanAng stays 0 on a failure
        // fork 66b02de passes this on (SER)
        let mut span_ang = axis_of_revolution.ccw_angle_between(vec, end_vec)?;
        if span_ang < ANG_TOL_RAD {
            span_ang += 2.0 * PI;
        }

        // Not upstream (WR-568, the fork's tangency-labs/smlib@985faae): the span is the
        // turn from the start section to the end one; the start angle `IsArc` gives is
        // measured from the arc's own frame (an `SmCircle`'s analytic domain, which need
        // not start at 0), not from the start section, so it is no part of that turn
        let mut angle_span = rad_to_deg(span_ang);

        // Not upstream (WR-789): a round along a whole closed edge, its end section its start
        // one (both at the edge's seam, their rail points within the solver's tolerance),
        // turns exactly once. The two sections are solved apart, so the turn measured
        // between them falls a hair either side of the wrap: just past 0 the `ANG_TOL_RAD`
        // test above makes it a full turn (clamped to 360 below), but just short of 2 pi it
        // stayed short, a sweep a few 1e-9 degrees short of the closed circle its polar
        // converter takes, which `SmSurfOfRevolution`'s check refuses (Test #7).
        let closed_edge = curve.is_closed(k, &ivl, 0.0)?;
        if closed_edge && p0.distance(end_p0) < center_tol && p1.distance(end_p1) < center_tol {
            angle_span = 360.0;
        }

        // Not upstream: whether a rail end where the round was split partway stands beside the
        // edge itself, by its turn about the axis from the edge's start. Behind the plane through
        // an end of an arc of more than a quarter turn lies some of the arc too, so the tests
        // below took a rail end there for one past that end, and the piece was turned on past its
        // own end. Only the round's first piece starts at the edge's start and only its last ends
        // at the edge's end: there a rail end past a long arc's end may stand beside its other
        // end, and the plane decides
        // (a solver that lists no pieces has this one alone)
        let is_first = s.fillet_geoms.first().is_none_or(|&g| g == fillet_geom_id);
        let is_last = s.fillet_geoms.last().is_none_or(|&g| g == fillet_geom_id);
        let edge_start = curve_pv(k, &curve, ivl.min())?;
        let edge_end = curve_pv(k, &curve, ivl.max())?.0;
        let beside_edge = |p: Point3| {
            let from = off_axis(edge_start.0);
            let across = unit_axis.cross(from);
            let onward = if across.dot(edge_start.1) < 0.0 {
                -across
            } else {
                across
            };
            let turn = |p: Point3| {
                let v = off_axis(p);
                let a = det::atan2(v.dot(onward), v.dot(from));
                if a < 0.0 {
                    a + 2.0 * PI
                } else {
                    a
                }
            };
            off_axis(p).length() > center_tol && turn(p) < turn(edge_end)
        };

        // Determine if we need to extend the span even when 'm_bExtendBefore' is FALSE
        if !closed_edge && !s.extend_after {
            // for both filletSector->edgeuses
            for i in 0..2 {
                let eu_i = s.edgeuse(i)?.ok_or_else(|| invalid("no edge use"))?;
                let vu = eu::vertexuse(b, eu_i)?
                    .ok_or_else(|| invalid("edge use without vertex use"))?;
                let v = vertexuse::vertex(b, vu)?
                    .ok_or_else(|| invalid("vertex use without vertex"))?;
                let orient = eu::orientation(b, eu_i)?;

                if orient == OrientType::Same && !s.extend_before {
                    // for both rail ends
                    for jj in 0..2 {
                        let rail = geom_rail(pseudo, fillet_geom_id, jj)?;
                        let rail_end_v = edge::vertex(pseudo.brep(), rail)?.ok_or_else(|| {
                            SolidError::blend_null_defect(
                                OP,
                                "the rail has no start vertex, though the solver builds \
                                     each rail between two vertices",
                            )
                        })?;
                        // skip redundant ends
                        let rail_end = pseudo.fillet_vertex(rail_end_v)?;
                        if rail_end.fillet_vertex_type() != FilletVertexType::RailXEdgeuse
                            || !rail_end.is_processed()
                        {
                            continue;
                        }

                        // when rail endPoint is before start of edge - set m_bExtendAfter
                        // Not upstream (tangency-labs/solidcraft#33549): before it by more
                        // than the solver's tolerance, as a distance (as #17594 judges a
                        // point on the axis), not by a cosine past an absolute 1e-12: a ball
                        // corner's rail ends lie square to the edge at its end, and rounding
                        // put one 2e-11 before it, which turned the round on 67.5 degrees
                        // past its end and left the corner open
                        let pt = pseudo.vertex_point(rail_end_v)?;
                        let vector = pt - vertex::point(b, v)?;
                        let (_, tangent) = curve_pv(k, &curve, ivl.min())?;
                        let tangent = tangent.unitize()?;
                        if vector.dot(tangent) < -center_tol && (is_first || !beside_edge(pt)) {
                            s.extend_after = true;
                        }
                    }
                }

                // when orientation is opposite
                if orient == OrientType::Opposite {
                    // for both rail endPoints
                    for jj in 0..2 {
                        let rail = geom_rail(pseudo, fillet_geom_id, jj)?;
                        let rail_start_v = edge::vertex(pseudo.brep(), rail)?;
                        let rail_end_v = edge::other_vertex(pseudo.brep(), rail, rail_start_v)?
                            .ok_or_else(|| {
                                SolidError::blend_null_defect(
                                    OP,
                                    "the rail has no end vertex, though the solver builds \
                                     each rail between two vertices",
                                )
                            })?;
                        // skip redundant endPoints
                        let rail_end = pseudo.fillet_vertex(rail_end_v)?;
                        if rail_end.fillet_vertex_type() != FilletVertexType::RailXEdgeuse
                            || !rail_end.is_processed()
                        {
                            continue;
                        }

                        // when rail EndPoint is beyond edge end - set m_bExtendAfter = TRUE
                        // (not upstream, tangency-labs/solidcraft#33549: beyond it by more
                        // than the solver's tolerance, as above)
                        let pt = pseudo.vertex_point(rail_end_v)?;
                        let vector = pt - vertex::point(b, v)?;
                        let (_, tangent) = curve_pv(k, &curve, ivl.max())?;
                        let tangent = tangent.unitize()?;
                        if vector.dot(tangent) > center_tol && (is_last || !beside_edge(pt)) {
                            s.extend_after = true;
                        }
                    }
                }
            }
        }

        // extend angle span when requested - limit extent to 360 degrees
        let mut extend_flag = false;
        // Not upstream (#32020): half of what is left where the blend runs on to the blend that
        // faces it, so each reaches the middle of the gap between them
        let extension_angle = if s.extend_to_facing_end {
            (360.0 - angle_span) / 2.0
        } else {
            (360.0 - angle_span) / 4.0
        };
        // (a round that runs on to the one facing it closes the gap however short it is)
        if angle_span < 350.0 || s.extend_to_facing_end {
            if s.extend_after {
                angle_span += extension_angle;
            }
            if s.extend_before {
                angle_span += extension_angle;
                extend_flag = true;
            }
        }
        if angle_span > 360.0 {
            angle_span = 360.0;
        }

        // Move the seam of a full-circle torus of an open edge out of the way [B466].
        let eu0 = s.edgeuse(0)?.ok_or_else(|| invalid("no edge use"))?;
        let e0 = eu::edge(b, eu0)?.ok_or_else(|| invalid("edge use without edge"))?;
        let e0_curve = edge::curve(b, e0)?.ok_or_else(|| invalid("edge without curve"))?;
        let move_seam = if e0_curve.is_closed(k, &edge::interval(b, e0)?, 0.0)? {
            false
        } else {
            // (not of a round run on to the one facing it: its seam is in the middle of the gap
            // between them, off the edge already, and moved it would part the round)
            s.runs_all_round = angle_span > 360.0 - EFF_ZERO && s.extend_to_facing_end;
            angle_span > 360.0 - EFF_ZERO && !s.extend_to_facing_end
        };

        if move_seam {
            // Revolve pArc around to the other side of the torus.  [B466]
            let mut cs = Axis2Placement::default();
            cs.init();
            cs.translate(-ref_frame.origin());
            cs.rotate_about_axis(PI, ref_frame.z_axis());
            cs.translate(ref_frame.origin());
            // fork 66b02de passes this on (SER)
            arc.transform(&cs, None)?;
        }

        // create surface of revolution
        // Not upstream (#31451): with the tolerance a rail point was put on the axis within
        // above. Such a point is on the axis only to rounding (1e-11 at 5e4 from the origin),
        // and a frame facing it took its direction from that rounding: its axis leaned by up to
        // 4e-6, and the pole of a corner between equal rounds became a circle 2e-5 across.
        let mut torus = SurfOfRevolution::create_canonical_off_axis(
            k,
            Curve::from(arc),
            origin,
            axis_of_revolution,
            false,
            center_tol,
        )?;

        // extend the torus uvDomain as needed
        let mut step_domain = torus.step_uv_domain();
        let mut uv_max = step_domain.max;
        uv_max.x = angle_span;
        step_domain = Extent2d::from_points(step_domain.min, uv_max);
        torus.adjust_step_uv_domain(k, &step_domain)?;

        // Z-Rotate the torus by dAngleExtendBefore
        if extend_flag {
            let mut trans = Axis2Placement::default();
            trans.translate(-origin);
            trans.rotate_about_axis((-extension_angle) * (PI / 180.0), axis_of_revolution);
            trans.translate(origin);
            torus.transform(k, &trans, None)?;
        }
        // Not upstream (WR-572, the fork's b5743ec): a linear section revolved is a cone,
        // and is stored as one (SmCone), as a straight edge's round is stored as its
        // cylinder: the revolution's NURBS form (its
        // `SmBSplineSurface::Copy`) through `CopyAndAddAnalytics`, kept when that gives a
        // cone; anything else stays the revolution
        let torus = if linear_section {
            let cone = torus.base().copy().copy_and_add_analytics(k)?;
            if matches!(cone.kind(), crate::surface::surface::SurfaceKind::Cone(_)) {
                cone
            } else {
                Surface::from(torus)
            }
        } else {
            Surface::from(torus)
        };

        // Calc rails (on the surface stored: the cone, or the revolution): the min and max
        // SM_SP_V isoParameter curves
        let uv_domain = torus.natural_uv_domain_with_nurb(k)?;
        let rail_crv0 = torus
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.min.y, 0.0, None, false)?
            .curve;
        let crv_ivl0 = rail_crv0.natural_interval();
        let rail_crv1 = torus
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let crv_ivl1 = rail_crv1.natural_interval();

        Ok(FilletGeomParts {
            surface: torus,
            rails: [rail_crv0, rail_crv1],
            rail_intervals: [Some(crv_ivl0), Some(crv_ivl1)],
            center_line: None,
        })
    }

    /// `CalcSphereFilletGeom(rTsectPnts, pFilletGeom)` (a fork addition, not in the pinned
    /// upstream; WR-420): builds the
    /// corner ball's patch ([`FilletSolver::sphere_fillet_geom_parts`]) and stores it
    /// into `fillet_geom` (`m_vFilletGeoms[0]` for `None`) of the pseudo B-rep `pseudo`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::sphere_fillet_geom_parts`] and of
    /// [`FilletSolver::calc_cylinder_fillet_geom`]'s store.
    pub fn calc_sphere_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
        class_point: Option<Point3>,
    ) -> Result<()> {
        let parts = Self::sphere_fillet_geom_parts(ops, k, b, tsects, class_point)?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// The geometry of [`FilletSolver::calc_sphere_fillet_geom`]: where the fillet's
    /// centre curve collapses to a point (a circular round of an edge between two
    /// cylinders as wide as the round, whose axes meet at `P`), each cylinder's offset
    /// by the radius is its axis, so every ball touching both is centred at `P` and
    /// touches each cylinder along the circle about `P` square to its axis. Not the fork
    /// (solidcore #3650): with the class's point `class_point`
    /// ([`crate::blend::fillet_exact::classify_ball_on_collapsed_offset`], which reads both
    /// offsets collapsed), a face whose quadric is a torus with the round's radius as its
    /// tube is offset onto its tube's centre circle, and the ball about `P` on it touches it
    /// along its tube's circle through `P`, square to that centre circle there; `P` is then
    /// the crossing of that circle with the other face's axis or centre circle
    /// ([`curves_cross`](crate::blend::fillet_exact::class::curves_cross)) at the class's
    /// point. The other face may then be a cylinder read as its quadric too. The patch is
    /// the arc of the first contact circle from the edge's start to its end, turned about
    /// the line through `P` square to both axes onto the second circle (v from rail 0 to
    /// rail 1), and its v-min and v-max iso curves are the rails.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the generator is not circular, a base surface is not a cylinder (nor,
    /// with `class_point`, such a torus), the radius is tiny, changes or differs from a
    /// cylinder's (a tube's), the axes do not meet or are parallel (the circle does not
    /// cross the other's axis or circle at `class_point`), the edge ends lie on an axis or
    /// the turn between the contact circles is not within (0, pi); those of
    /// `SetupOffsetValues`, the evaluations and the constructors.
    pub fn sphere_fillet_geom_parts(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &Brep,
        tsects: &[TsectPnt],
        class_point: Option<Point3>,
    ) -> Result<FilletGeomParts> {
        use crate::surface::surface::SurfaceKind;

        let s = ops.solver();
        let not_sphere = || {
            fail(SolverFailure::AnalyticShapeDoesNotApply {
                shape: AnalyticShape::Sphere,
            })
        };
        if !is_circular_fsg(s)? || tsects.is_empty() {
            return Err(not_sphere());
        }

        // both base surfaces cylinders: (origin, z axis, radius); (solidcore #3650) with the
        // class's point, faces read as their quadrics as the class read them (a round's face
        // may be a B-spline): a torus (centre, axis, the tube's radius; and its centre
        // circle), and beside one a cylinder
        let tol = s.approx_tol_3d;
        let (t_first, t_last) = first_last(tsects)?;
        let mut cylinders = [(Point3::ZERO, Vec3::ZERO, 0.0); 2];
        let mut circles = [None; 2];
        let mut read = false;
        for (rail, (slot, circle)) in cylinders.iter_mut().zip(circles.iter_mut()).enumerate() {
            let offset = s
                .surface(rail)?
                .ok_or_else(|| invalid("no offset surface"))?;
            let base = offset.surface.base_surface();
            match base.kind() {
                SurfaceKind::Cone(cone) if cone.is_cylinder() => {
                    let frame = cone.canonical().origin;
                    *slot = (frame.origin(), frame.z_axis(), cone.bot_radius());
                }
                _ if class_point.is_some() => {
                    read = true;
                    let q = BlendQuadric::from_surface(
                        k,
                        base,
                        t_first.uv_pos(srf_of_rail(rail)?),
                        tol,
                    )?;
                    match q.kind {
                        QuadricKind::Cylinder => *slot = (q.point, q.dir, q.radius),
                        QuadricKind::Torus => {
                            *slot = (q.point, q.dir, q.tube);
                            *circle = Some(BlendQuadric {
                                kind: QuadricKind::Circle,
                                ..q
                            });
                        }
                        _ => return Err(not_sphere()),
                    }
                }
                _ => return Err(not_sphere()),
            }
        }
        // two cylinders as the fork reads them, or a torus
        if read && circles.iter().all(Option::is_none) {
            return Err(not_sphere());
        }

        // constant radius, as wide as both cylinders (or tubes)
        let radius = offset_radius(ops, t_first)?.abs();
        let radius1 = offset_radius(ops, t_last)?.abs();
        if radius < EFF_ZERO {
            return Err(fail(SolverFailure::RadiusVanishes { radius }));
        }
        if (radius1.abs() - radius).abs() > EFF_ZERO {
            return Err(fail(SolverFailure::RadiusNotConstant {
                start: radius,
                end: radius1,
            }));
        }
        if cylinders.iter().any(|c| (c.2 - radius).abs() > tol) {
            return Err(not_sphere());
        }

        // Not upstream (WR-541, the fork's tangency-labs/smlib@bc6ddf9): the ball's
        // centre is where the axes meet. Not the trace's points: at the edge's end where
        // the contact circles meet both offset cylinders collapse onto their axes, so a
        // point of their intersection fixes neither base parameter round its axis, and
        // its solve stops a step short of the axes' crossing.
        let e = filleted_edge(ops.solver(), b)?;
        let curve = edge::curve(b, e)?.ok_or_else(|| edge_without_curve(OP, e))?;
        let ivl = edge::interval(b, e)?;
        let ends = [
            curve_pv(k, curve, ivl.min())?.0,
            curve_pv(k, curve, ivl.max())?.0,
        ];
        let mut axes = [cylinders[0].1.unitize()?, cylinders[1].1.unitize()?];
        let center = if circles.iter().all(Option::is_none) {
            axes_meet(cylinders[0].0, axes[0], cylinders[1].0, axes[1], tol)
        } else {
            // (solidcore #3650) a torus's centre circle crossing the other's axis or circle
            // at the class's point, and each circle's tangent there the axis its contact
            // circle is square to
            let line = |(point, _, _): (Point3, Vec3, f64), dir: Vec3| BlendQuadric {
                kind: QuadricKind::Line,
                point,
                dir,
                ..BlendQuadric::default()
            };
            let ([c0, c1], [y0, y1], [a0, a1]) = (circles, cylinders, axes);
            let spines = [
                c0.unwrap_or_else(|| line(y0, a0)),
                c1.unwrap_or_else(|| line(y1, a1)),
            ];
            let center = class_point.and_then(|at| {
                curves_cross(&spines[0], &spines[1], at, tol).filter(|c| c.distance(at) <= tol)
            });
            if let Some(c) = center {
                for (axis, circle) in axes.iter_mut().zip(&circles) {
                    if let Some(q) = circle {
                        *axis = q.dir.cross(c - q.point).unitize()?;
                    }
                }
            }
            center
        }
        .ok_or_else(not_sphere)?;
        let mut turn_axis = axes[0].cross(axes[1]);
        turn_axis = turn_axis.unitize()?;

        // where the ball touches each cylinder (or torus) in their cross-sections
        let touch = |side: usize, axis: Vec3, end: Point3| -> Result<Point3> {
            let off = end - center;
            let rad = off - axis * off.dot(axis);
            if rad.length() < tol {
                return Err(fail(SolverFailure::EdgeEndOnAxis { side }));
            }
            Ok(center + rad.unitize()? * radius)
        };
        let contact = [
            [touch(0, axes[0], ends[0])?, touch(0, axes[0], ends[1])?],
            [touch(1, axes[1], ends[0])?, touch(1, axes[1], ends[1])?],
        ];

        // the turn from the first circle to the second, less than half a turn, measured at
        // the edge's end where the contacts lie farther apart (at the other they may meet on
        // the turn's axis, where the edge runs into the corner ball's pole)
        let [[from0, from1], [to0, to1]] = contact;
        let (from, to) = if to1.distance(from1) > to0.distance(from0) {
            (from1 - center, to1 - center)
        } else {
            (from0 - center, to0 - center)
        };
        let mut turn = turn_axis.ccw_angle_between(from, to)?;
        if turn < 0.0 {
            turn_axis = -turn_axis;
            turn = -turn;
        }
        if turn < ANG_TOL_RAD {
            return Err(fail(SolverFailure::SweepAngleTooSmall { angle: turn }));
        }
        if turn > PI - ANG_TOL_RAD {
            return Err(fail(SolverFailure::SweepAngleNearHalfTurn { angle: turn }));
        }

        // the first circle's arc from the edge's start to its end, turned onto the second
        let arc =
            BSplineCurve::create_arc_from_points(center, from0, from1, NurbCircleParam::Quadratic)?;
        let mut sphere =
            SurfOfRevolution::create_canonical(k, Curve::from(arc), center, turn_axis, true)?;
        let mut step_domain = sphere.step_uv_domain();
        let mut uv_max = step_domain.max;
        uv_max.x = rad_to_deg(turn);
        step_domain = Extent2d::from_points(step_domain.min, uv_max);
        sphere.adjust_step_uv_domain(k, &step_domain)?;
        let sphere = Surface::from(sphere);

        // rails: the patch's v = min and v = max isoparameter curves
        let uv_domain = sphere.natural_uv_domain_with_nurb(k)?;
        let rail_crv0 = sphere
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.min.y, 0.0, None, false)?
            .curve;
        let crv_ivl0 = rail_crv0.natural_interval();
        let rail_crv1 = sphere
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let crv_ivl1 = rail_crv1.natural_interval();

        Ok(FilletGeomParts {
            surface: sphere,
            rails: [rail_crv0, rail_crv1],
            rail_intervals: [Some(crv_ivl0), Some(crv_ivl1)],
            center_line: None,
        })
    }

    /// Not in the fork (solidcore #2403): the round of a point
    /// spine one of whose faces is a round of the ball's radius
    /// ([`crate::blend::fillet_exact::classify_ball_on_collapsed_offset`]), built
    /// ([`FilletSolver::ball_triangle_fillet_geom_parts`]) and stored into `fillet_geom`
    /// (`m_vFilletGeoms[0]` for `None`) of the pseudo B-rep `pseudo`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::ball_triangle_fillet_geom_parts`] and of the store.
    pub fn calc_ball_triangle_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        blend: &ExactBlend,
        tsects: &[TsectPnt],
        fillet_geom: Option<FilletGeomId>,
    ) -> Result<()> {
        let parts = Self::ball_triangle_fillet_geom_parts(ops, k, blend, tsects)?;
        store_parts(ops.solver(), pseudo, fillet_geom, parts)
    }

    /// The geometry of [`FilletSolver::calc_ball_triangle_fillet_geom`]. Every ball touching
    /// both faces is the one about `blend.point` (`C`): it touches the face whose offset
    /// collapsed (a cylinder or torus as wide as the ball) along that face's section through
    /// `C`, the great circle of the ball square to the face's spine there, and the other
    /// face at one point `P`, the foot of `C` on it. The round is the ball's triangle with
    /// the pole at `P` and its third side the arc of that great circle between the rail
    /// ends the corners placed (the feet on the collapsed face at the first and last trace
    /// points, put on the circle), one rational patch of degree `(4, 2)` exactly on the
    /// sphere: the blend corner's Ball patch (`sm_BallTrianglePatch`, an `SmBallPatch`
    /// carrying the sphere as its definition). Its two other sides are the ball's great circles through
    /// `P`, the end sections of the rounds it joins. `u` runs along the edge from the first
    /// trace point, `v` from rail 0 to rail 1 (the pole's side a point), and the rails are
    /// its `v` = min and max iso curves, as for the other exact classes.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the generator is not circular, the class is not one face collapsed
    /// and one not, the radius is tiny or changes, a foot on the collapsed face is off the
    /// ball, or the triangle has no patch (its side through the pole, its arc half a turn
    /// or more); those of `SetupOffsetValues`, the evaluations and the patch.
    pub fn ball_triangle_fillet_geom_parts(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        blend: &ExactBlend,
        tsects: &[TsectPnt],
    ) -> Result<FilletGeomParts> {
        use crate::blend::blend_corner::ball::ball_triangle_patch;
        use crate::surface::ball_patch::BallPatch;
        let not_ball = || {
            fail(SolverFailure::AnalyticShapeDoesNotApply {
                shape: AnalyticShape::BallTriangle,
            })
        };
        if !is_circular_fsg(ops.solver())? {
            return Err(not_ball());
        }
        let (t_first, t_last) = first_last(tsects)?;

        // the face whose offset collapsed (its contact a great circle) and the other (the pole)
        let collapsed =
            |q: &BlendQuadric| matches!(q.kind, QuadricKind::Line | QuadricKind::Circle);
        let [o0, o1] = blend.offsets;
        let (ring, pole) = match (collapsed(&o0), collapsed(&o1)) {
            (false, true) => (1, 0),
            (true, false) => (0, 1),
            _ => return Err(not_ball()),
        };
        let ring_spine = if ring == 0 { o0 } else { o1 };
        let pole_offset = if pole == 0 { o0 } else { o1 };
        let [contact0, contact1] = blend.contact;
        let pole_contact = if pole == 0 { contact0 } else { contact1 };

        // constant radius, the class's
        let centre = blend.point;
        let radius = blend.radius;
        let radius0 = offset_radius(ops, t_first)?.abs();
        let radius1 = offset_radius(ops, t_last)?.abs();
        if radius < EFF_ZERO {
            return Err(fail(SolverFailure::RadiusVanishes { radius }));
        }
        if (radius0 - radius).abs() > EFF_ZERO || (radius1 - radius).abs() > EFF_ZERO {
            return Err(fail(SolverFailure::RadiusNotConstant {
                start: radius0,
                end: radius1,
            }));
        }
        let tol = ops.solver().approx_tol_3d;

        // the pole: the ball touches the face at its centre plus the radius times the contact
        // sign times the face's normal there, the offset's normal at the centre
        let to_pole = (pole_offset.normal(centre) * pole_contact).unitize()?;

        // the collapsed face's spine's tangent at the centre: its contact circle is the
        // ball's great circle square to it
        let tangent = if ring_spine.kind == QuadricKind::Line {
            ring_spine.dir
        } else {
            let radial = centre - ring_spine.point;
            let radial = radial - ring_spine.dir * radial.dot(ring_spine.dir);
            ring_spine.dir.cross(radial).unitize()?
        };
        let index = if ring == 0 {
            SrfIndex::First
        } else {
            SrfIndex::Second
        };
        let mut ends = [Vec3::ZERO; 2];
        for (end, t) in ends.iter_mut().zip([t_first, t_last]) {
            let foot = ops
                .solver()
                .surface(ring)?
                .ok_or_else(|| invalid("no offset surface"))?
                .surface
                .base_surface()
                .evaluate_point(k, t.uv_pos(index))?;
            let off = foot - centre;
            let deviation = (off.length() - radius).abs();
            if deviation > tol {
                return Err(fail(SolverFailure::TraceEndOffBall { deviation, tol }));
            }
            *end = (off - tangent * off.dot(tangent)).unitize()?;
        }

        // the ball's triangle: the pole at v = 0, its third side (the arc) at v = 1, u from the
        // first trace point to the last; v turned round when rail 0 is the arc
        let (net, _, _) =
            ball_triangle_patch(centre, radius, &[to_pole, ends[0], ends[1]], 0, false)?;
        // the face's surface carries its sphere as its definition, as the corner's does
        let mut patch = Surface::from(BallPatch::create(&net, centre, radius)?);
        if ring == 0 {
            patch.reverse(k, SurfParamType::V)?;
        }

        // rails: the patch's v = min and v = max isoparameter curves
        let uv_domain = patch.natural_uv_domain_with_nurb(k)?;
        let rail_crv0 = patch
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.min.y, 0.0, None, false)?
            .curve;
        let crv_ivl0 = rail_crv0.natural_interval();
        let rail_crv1 = patch
            .create_iso_parametric_curve(k, SurfParamType::V, uv_domain.max.y, 0.0, None, false)?
            .curve;
        let crv_ivl1 = rail_crv1.natural_interval();

        Ok(FilletGeomParts {
            surface: patch,
            rails: [rail_crv0, rail_crv1],
            rail_intervals: [Some(crv_ivl0), Some(crv_ivl1)],
            center_line: None,
        })
    }

    /// `PointOnPlaneSolve(crPlaneOrig, crPlaneNormal, crUVDomain1, crUVDomain2, rUV1,
    /// rUV2, rbFoundSolution, rTsectPnt)`: the fillet point on the plane through
    /// `plane_orig` normal to `plane_normal`, solved with `ops`'s equations
    /// ([`FilletSphereSolveEnfo`]; a second try lets the plane adjust). Returns
    /// `rbFoundSolution`; when found, `tsect` gets both UV points and the further
    /// solution values as user doubles.
    ///
    /// # Errors
    ///
    /// Those of `GetJacobianSize`, `LoadInitialValues` (`SM_ERR` for the base solver)
    /// and the solves; [`SolidError::InvalidInput`] without a first offset surface or
    /// for more than [`MAX_USER_DOUBLES`] further values (upstream writes past
    /// `m_adUserDoubles`).
    pub fn point_on_plane_solve(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        brep: Option<&mut Brep>,
        plane_orig: Point3,
        plane_normal: Vec3,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        uv1: Point2,
        uv2: Point2,
        tsect: &mut TsectPnt,
    ) -> Result<bool> {
        // Now Set up Solver
        let jacobian_size = ops.jacobian_size()?;
        let mut intervals = ExtentNd::new(jacobian_size);
        set_interval(
            &mut intervals,
            0,
            Extent1d::from_min_max(uv_domain1.min.x, uv_domain1.max.x),
        );
        set_interval(
            &mut intervals,
            1,
            Extent1d::from_min_max(uv_domain1.min.y, uv_domain1.max.y),
        );
        set_interval(
            &mut intervals,
            2,
            Extent1d::from_min_max(uv_domain2.min.x, uv_domain2.max.x),
        );
        set_interval(
            &mut intervals,
            3,
            Extent1d::from_min_max(uv_domain2.min.y, uv_domain2.max.y),
        );

        let mut periodicities = vec![false, false, false, false];
        // Not upstream (#15767): the ball's section solve wraps a closed base across its seam
        if ops.solver().seam_domain == SeamDomain::Wrapped {
            for rail in 0..2 {
                let Some(base) = ops
                    .solver()
                    .surface(rail)?
                    .map(|s| s.surface.base_surface().clone())
                else {
                    continue;
                };
                wrap_closed_directions(k, &base, &mut intervals, &mut periodicities, 2 * rail)?;
            }
        }
        let mut guess_t = vec![uv1.x, uv1.y, uv2.x, uv2.y];

        let do_surf2_calcs = false; // Don't do surface2 calculations
        let surf1_index = 0; // UV values of Surface1
        let surf2_index = 2; // UV values of Surface2
        let rail_index = 0; // rail index for pSurface1

        // given current inputs - place a good guess for upcoming solve in sGuessT
        let mut surface1 = take_surface(ops.solver(), 0)?;
        let loaded = ops.load_initial_values(
            k,
            brep,
            do_surf2_calcs,
            rail_index,
            &mut surface1,
            surf1_index,
            &mut intervals,
            &mut periodicities,
            &mut guess_t,
        );
        put_surface(ops.solver_mut(), 0, surface1)?;
        // lSurf2Index is an in/out argument: a solver may move it
        let surf2_index = loaded?.map_or(surf2_index, |l| l.surface2_index);

        // get plane equation for given PlanePt and PlaneNormal
        let plane_d = -plane_orig.dot(plane_normal);
        let approx_tol = ops.solver().approx_tol_3d;

        // allocate NewtonRaphson evaluator - contains equation definitions being solved
        let mut eval = SphereEval(FilletSphereSolveEnfo::new(plane_normal, plane_d, ops), k);
        let mut ls = LocalSolveNd::new(&mut eval, Some(&intervals), Some(&periodicities));

        // set solve parameters
        ls.set_desired_accuracy(EFF_ZERO_SQ);
        ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);
        ls.set_maximum_iterations(30);

        // Solve equations with NewtonRaphson iteration
        let mut sol = ls.solve_it(&guess_t, approx_tol)?;

        // Try it again and allow the plane to adjust as convergance happens
        if !sol.found {
            ls.evaluator().0.set_plane_adjusts(true);
            sol = ls.solve_it(&guess_t, approx_tol)?;
        }

        // when a solution point was found
        if sol.found {
            let x = &sol.x;
            *tsect.uv_pos_mut(SrfIndex::First) =
                Point2::new(sol_at(x, surf1_index)?, sol_at(x, surf1_index + 1)?);
            *tsect.uv_pos_mut(SrfIndex::Second) =
                Point2::new(sol_at(x, surf2_index)?, sol_at(x, surf2_index + 1)?);
            for i in 4..x.len() {
                // upstream has no SM_MAX_USER_DOUBLES check here (UB-192)
                let slot = tsect
                    .user_doubles
                    .get_mut(i - 4)
                    .ok_or_else(|| invalid("more solution values than user doubles"))?;
                *slot = sol_at(x, i)?;
            }
            ops.solver_mut().stamp_station_weights(k, tsect)?;
        }
        Ok(sol.found)
    }

    /// `RailEdgeuseIntersect(lRailIndex, pSideEU, dGuessEdgeParameter,
    /// rbFoundIntersection, rTsectPnt, rdEdgeuseParameter)`: the fillet point where
    /// rail `rail_index` meets the side edge use's UV trim curve (built when missing),
    /// solved from the guess parameter on that curve with `ops`'s equations
    /// ([`RailUvCurveIntersectEnfo`]). Returns the edge use parameter
    /// (`rdEdgeuseParameter`) when found (`rbFoundIntersection`); `tsect` then gets both
    /// UV points, the parameter (`m_dCurveParameter`), a crossing type when the type was
    /// undefined or unknown, and the further solution values.
    ///
    /// # Errors
    ///
    /// `SM_ERR` without both offset surfaces or for more than [`MAX_USER_DOUBLES`]
    /// further values; those of `GetOrCreateUVTrimCurve`, the evaluations,
    /// `GetJacobianSize`, `LoadInitialValues` and the solve;
    /// [`SolidError::InvalidInput`] for a Jacobian size that overflows when the edge-use
    /// parameter is added, where upstream dereferences `NULL` (no UV trim
    /// curve, no side edge), for a UV trim curve that is not a B-spline, a rail index
    /// above 1, or no second surface index from `LoadInitialValues`.
    pub fn rail_edgeuse_intersect(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        b: &mut Brep,
        rail_index: usize,
        side_eu: EdgeuseId,
        guess_edge_parameter: f64,
        tsect: &mut TsectPnt,
    ) -> Result<Option<f64>> {
        // check state - need both offset surfaces
        if ops.solver_surface(0)?.is_none() || ops.solver_surface(1)?.is_none() {
            return Err(fail(SolverFailure::OffsetSurfaceMissing));
        }
        let rail_srf = srf_of_rail(rail_index)?;
        let other_srf = srf_of_rail(1 - rail_index)?;

        // get original Brep sideEdge->Curve to intersect
        let side_edge = eu::edge(b, side_eu)?;
        let base = ops
            .solver_surface(rail_index)?
            .map(|surface| surface.base_surface().clone())
            .ok_or_else(|| invalid("no offset surface"))?;
        let rim_trim = match side_edge {
            Some(side) => rim_end_trim(k, b, ops.solver(), rail_index, side, &base)?,
            None => None,
        };
        let rim_parameter = rim_trim.as_ref().map(|(_, t)| *t);
        let guess_edge_parameter = if rim_parameter.is_some() {
            0.5
        } else {
            guess_edge_parameter
        };

        // let edgeuse->Surface UV guess = edgeuse->UVTrimCurve(GuessEdgeParameter)
        let foot = ops.solver().foot_trims.get(&side_eu);
        let mut uv_trim = if let Some((trim, _)) = rim_trim {
            trim
        } else if let Some(trim) = foot {
            trim.clone()
        } else {
            get_or_create_uv_trim_curve(k, b, side_eu, false, false, true)?.status?;
            eu::uv_trim_curve(b, side_eu)?
                .0
                .cloned()
                .ok_or_else(|| invalid("no UV trim curve"))?
        };
        check_uv_bspline_kind(&uv_trim)?;
        let p2d = uv_trim.evaluate_point(k, guess_edge_parameter)?;
        let uv_guess = Point2::new(p2d.x, p2d.y);

        // Now Set up Solver
        let jacobian_size = ops
            .jacobian_size()?
            .checked_add(1)
            .ok_or_else(|| invalid("Jacobian size overflows with edge-use parameter"))?;
        let mut intervals = ExtentNd::new(jacobian_size);
        set_interval(&mut intervals, 0, uv_trim.natural_interval());

        let mut domain = base.natural_uv_domain_with_nurb(k)?;
        // virtual SetupOffsetExtension: dispatched on the solver's kind
        ops.setup_offset_extension(k, &base, &mut domain)?;

        // Opt-in, not upstream (`fixes.fillet_trace_reaches_rails`, WR-610; the fork's
        // tangency-labs/smlib@6e77631): a straight side edge on a plane continues
        // exactly along its line, as far as the base surface's domain is extended
        // across the edge (its extension factor, or the trace's reach). A rail that
        // leaves its face across a cliff meets the side edge's line past the edge's
        // end; bounded to the edge's own interval, the solve found that point only
        // from a first guess already on it.
        let mut seam_uv = None;
        if let Some(side_edge) = side_edge.filter(|_| rim_parameter.is_none()) {
            if k.fixes.fillet_trace_reaches_rails
                && run_side_edge_on_along_its_line(
                    k,
                    b,
                    side_eu,
                    side_edge,
                    &uv_trim,
                    &base,
                    &domain,
                    ops.solver(),
                    &mut intervals,
                )?
            {
                // Not upstream (WR-654, #1981): a B-spline trim clamps to its ends, so
                // the widened interval reached no point of its line past them; a line
                // trim on the other wall did, and the two rails' ends at the side vertex
                // fell apart.
                continue_bspline_trim_past_its_ends(&mut uv_trim);
            } else {
                seam_uv = curved_seam_uv(
                    k,
                    b,
                    side_eu,
                    side_edge,
                    &uv_trim,
                    &base,
                    ops.solver(),
                    &mut intervals,
                )?;
            }
        }
        set_interval(
            &mut intervals,
            1,
            Extent1d::from_min_max(domain.min.x, domain.max.x),
        );
        set_interval(
            &mut intervals,
            2,
            Extent1d::from_min_max(domain.min.y, domain.max.y),
        );

        let mut periodicities = vec![false, false, false];
        let mut guess_t = vec![guess_edge_parameter, uv_guess.x, uv_guess.y];

        let do_surf2_calcs = true; // Do surface2 calculations.
        let surf1_index = 1; // UV values of Surface1

        // given current inputs - place a good guess for upcoming solve in sGuessT
        let mut surface1 = ops
            .solver_surface(rail_index)?
            .cloned()
            .ok_or_else(|| invalid("no offset surface"))?;
        let loaded = ops.load_initial_values(
            k,
            Some(b),
            do_surf2_calcs,
            rail_index,
            &mut surface1,
            surf1_index,
            &mut intervals,
            &mut periodicities,
            &mut guess_t,
        );
        if let Some(selected) = ops.solver_surface_mut(rail_index)? {
            *selected = surface1;
        }
        let loaded = loaded?;
        // Not upstream (tangency-labs/solidcraft#41907): the guess on the side edge, dropped onto
        // the other surface, can lie nearer to another edge's ball than to this one's
        if let (Some(start), Some(loaded)) = (ops.solver().other_rail_start, loaded.as_ref()) {
            for (slot, value) in guess_t
                .iter_mut()
                .skip(loaded.surface2_index)
                .zip([start.x, start.y])
            {
                *slot = value;
            }
        }

        let side_tol = edge::tolerance(
            b,
            side_edge.ok_or_else(|| invalid("edge use without edge"))?,
        )?;
        let tol = ops.solver().approx_tol_3d + side_tol;

        // specify the rail/curve intersection evaluate function for the NewtonRaphson Solver
        // and solve it
        let solve = |ops: &mut dyn FilletSolverOps, uv_trim: &Curve, guess: &[f64]| {
            let ivl = uv_trim.natural_interval();
            let mut enfo = RailUvCurveIntersectEnfo::new(uv_trim, ivl, rail_index, ops);
            enfo.seam = seam_uv.as_ref();
            let mut eval = RailUvEval(enfo, k);
            let mut ls = LocalSolveNd::new(&mut eval, Some(&intervals), Some(&periodicities));
            ls.set_desired_accuracy(EFF_ZERO_SQ);
            ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);
            ls.set_maximum_iterations(30);
            ls.solve_it(guess, tol)
        };
        let mut sol = solve(&mut *ops, &uv_trim, &guess_t)?;
        if !sol.found {
            return Ok(None);
        }
        // Not upstream (#32021): the trim curve is the side edge only to the tolerance it was
        // made to, and the crossing found lies that far off the edge, so off the end face,
        // where the blend's section on the end face starts on it. Solved again with the trim
        // curve moved onto the edge there.
        let side_id = side_edge.ok_or_else(|| invalid("edge use without edge"))?;
        if seam_uv.is_none() && rim_parameter.is_none() {
            let at = Point2::new(
                sol_at(&sol.x, surf1_index)?,
                sol_at(&sol.x, surf1_index + 1)?,
            );
            let moved =
                trim_moved_onto_edge(k, b, side_id, &uv_trim, &base, sol_at(&sol.x, 0)?, at)?;
            if let Some(moved) = moved {
                // A miss keeps the first crossing: refusing here would end the caller's other
                // guesses and its doubled-extension retry.
                let again = solve(&mut *ops, &moved, &sol.x)?;
                if again.found {
                    sol = again;
                }
            }
        }
        // A rim-end trim's parameter runs across the fan, not along the side edge.
        // Restore the real edge parameter before the 3D check and every caller sees it.
        let edgeuse_parameter = match rim_parameter {
            Some(t) => t,
            None => sol_at(&sol.x, 0)?,
        };
        // A UV match alone does not prove that a sharp support touches the side edge.
        // Keep the geometric check also for the fan line at their common endpoint.
        if ops
            .solver()
            .rolled_edges
            .get(rail_index)
            .and_then(Option::as_ref)
            .is_some()
        {
            let side_id = side_edge.ok_or_else(|| invalid("edge use without edge"))?;
            let side_pt = edge::curve(b, side_id)?
                .ok_or_else(|| invalid("edge without curve"))?
                .evaluate_point(k, edgeuse_parameter)?;
            let rail_pt = ops
                .solver_surface(rail_index)?
                .ok_or_else(|| invalid("no offset surface"))?
                .base_surface()
                .evaluate_point(
                    k,
                    Point2::new(
                        sol_at(&sol.x, surf1_index)?,
                        sol_at(&sol.x, surf1_index + 1)?,
                    ),
                )?;
            if side_pt.distance(rail_pt) > tol {
                return Ok(None);
            }
        }

        // lSurf2Index is set by LoadInitialValues (uninitialised otherwise)
        let surf2_index = loaded
            .ok_or_else(|| invalid("LoadInitialValues set no second surface index"))?
            .surface2_index;
        let x = &sol.x;

        // set intersection point
        *tsect.uv_pos_mut(rail_srf) =
            Point2::new(sol_at(x, surf1_index)?, sol_at(x, surf1_index + 1)?);
        *tsect.uv_pos_mut(other_srf) =
            Point2::new(sol_at(x, surf2_index)?, sol_at(x, surf2_index + 1)?);
        tsect.curve_parameter = edgeuse_parameter; // Just throw this into here for now.

        // Set this here, otherwise it will be ignored in LoadInitialValues().
        if matches!(
            tsect.point_type,
            IntersectionPointType::Undefined | IntersectionPointType::Unknown
        ) {
            tsect.point_type = IntersectionPointType::Crossing;
        }

        // Load other fillet surface variables being solved for into the fillet point.
        for (cnt, i) in ((surf2_index + 2)..x.len()).enumerate() {
            if cnt == MAX_USER_DOUBLES {
                return Err(fail(SolverFailure::TooManySolverValues {
                    limit: MAX_USER_DOUBLES,
                }));
            }
            if let Some(slot) = tsect.user_doubles.get_mut(cnt) {
                *slot = sol_at(x, i)?;
            }
        }
        ops.solver_mut().stamp_station_weights(k, tsect)?;
        Ok(Some(edgeuse_parameter))
    }

    /// `RailRailIntersect(crUVGuess, lRailIndex, pOtherFillet, lOtherRailIndex,
    /// rbFoundIntersection, rTsectPnt, rOtherTsectPnt)`: where rail `rail_index` of
    /// `ops` meets rail `other_rail_index` of `other` on their common surface, solved
    /// from `uv_guess` with both solvers' equations ([`RailRailIntersectEnfo`]).
    /// Returns `rbFoundIntersection`; when found, both tsect points get their UV points
    /// and further solution values. `hold_end_radii` is the fork's `bHoldEndRadii`
    /// (tangency-labs/smlib@465b62b): the variable radii are held at their end values
    /// (`SmTemporaryRadiusChange`) only when it is set; upstream always holds them, and
    /// callers pass it only at a corner calculated as constant radius (WR-300).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when a solver lacks an offset surface or for more than
    /// [`MAX_USER_DOUBLES`] further values; those of `GetJacobianSize`,
    /// `SetupOffsetExtension`, `LoadInitialValues` and the solve;
    /// [`SolidError::Unported`] for the temporary radius change
    /// (`SmTemporaryRadiusChange`, unit `blend.fillet_executive_p2`);
    /// [`SolidError::InvalidInput`] when Jacobian sizes overflow while being summed,
    /// sum below 2, the rail index is above 1, or `LoadInitialValues` sets no second
    /// surface index.
    pub fn rail_rail_intersect(
        ops: &mut dyn FilletSolverOps,
        other: &mut dyn FilletSolverOps,
        k: &Kernel,
        mut brep: Option<&mut Brep>,
        uv_guess: Point2,
        rail_index: usize,
        other_rail_index: usize,
        tsect: &mut TsectPnt,
        other_tsect: &mut TsectPnt,
        hold_end_radii: bool,
    ) -> Result<bool> {
        // check inputs
        if !has_surface(ops.solver(), 0)?
            || !has_surface(ops.solver(), 1)?
            || !has_surface(other.solver(), 0)?
            || !has_surface(other.solver(), 1)?
        {
            return Err(fail(SolverFailure::OffsetSurfaceMissing));
        }

        let affine = planar_constant_offsets(ops)? && planar_constant_offsets(other)?;

        // Set up Solver Size
        let jacobian_size = ops.jacobian_size()?;
        let other_jacobian_size = other.jacobian_size()?;
        let jacobian_size = jacobian_size
            .checked_add(other_jacobian_size)
            .ok_or_else(|| invalid("Jacobian sizes sum overflows"))?
            .checked_sub(2)
            .ok_or_else(|| invalid("Jacobian sizes sum below 2"))?;

        // compute and save extended domain size for TargetRail->Surface
        let base = ops
            .solver()
            .surface(rail_index)?
            .map(|slot| slot.surface.base_surface().clone())
            .ok_or_else(|| invalid("no offset surface"))?;
        let mut domain = base.natural_uv_domain_with_nurb(k)?;
        // virtual SetupOffsetExtension: dispatched on the solver's kind
        ops.setup_offset_extension(k, &base, &mut domain)?;
        let mut intervals = ExtentNd::new(jacobian_size);
        set_interval(
            &mut intervals,
            0,
            Extent1d::from_min_max(domain.min.x, domain.max.x),
        );
        set_interval(
            &mut intervals,
            1,
            Extent1d::from_min_max(domain.min.y, domain.max.y),
        );

        // mark periodicities for TargetRail->Surface
        let mut periodicities = vec![false, false];

        // Set Solver GuessPoint
        let mut guess_t = vec![uv_guess.x, uv_guess.y];

        // Temporarily replace the variable-radius functions with a constant. [Reg Iter:306]
        // `SmTemporaryRadiusChange::SetUp` does nothing unless the solver is an
        // `SmVariableRadiusFS` (`SM_CAST_PTR`), first for this solver, then the other.
        // WR-300 (the fork's tangency-labs/smlib@465b62b): only where `hold_end_radii`
        // (a corner calculated as constant radius, as the callers decide);
        // `SmTemporaryRadiusChange(NULL, ..)` does nothing.
        let other_side_eu = other.solver().edgeuse(other_rail_index)?;
        let this_side_eu = ops.solver().edgeuse(rail_index)?;
        let temp_this = match (ops.variable_radius_mut(), other_side_eu) {
            (Some(vrfs), Some(side)) if hold_end_radii => {
                let target = brep.as_deref().ok_or_else(|| {
                    invalid("variable-radius RailRailIntersect requires target B-rep")
                })?;
                crate::blend::fillet_executive::p2::DirectTemporaryRadiusChange::new(
                    Some(vrfs),
                    target,
                    rail_index,
                    side,
                )?
            }
            _ => crate::blend::fillet_executive::p2::DirectTemporaryRadiusChange::default(),
        };
        let temp_other = match (other.variable_radius_mut(), this_side_eu) {
            (Some(vrfs), Some(side)) if hold_end_radii => {
                let Some(target) = brep.as_deref() else {
                    temp_this.revert(ops.variable_radius_mut());
                    return Err(invalid(
                        "variable-radius RailRailIntersect requires target B-rep",
                    ));
                };
                match crate::blend::fillet_executive::p2::DirectTemporaryRadiusChange::new(
                    Some(vrfs),
                    target,
                    other_rail_index,
                    side,
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        temp_this.revert(ops.variable_radius_mut());
                        return Err(e);
                    }
                }
            }
            _ => crate::blend::fillet_executive::p2::DirectTemporaryRadiusChange::default(),
        };

        let result = (|| -> Result<bool> {
            // Append a good lRailIndex->OtherSurface UVguessPoint into sGuessT
            let do_surf2_calcs = true;
            let surf1_index = 0;
            let mut surface1 = take_surface(ops.solver(), rail_index)?;
            let loaded = ops.load_initial_values(
                k,
                brep.as_deref_mut(),
                do_surf2_calcs,
                rail_index,
                &mut surface1,
                surf1_index,
                &mut intervals,
                &mut periodicities,
                &mut guess_t,
            );
            put_surface(ops.solver_mut(), rail_index, surface1)?;
            let loaded = loaded?;

            // Append a good lOtherRailIndex->OtherSurface UVguessPoint into sGuessT
            let mut other_surface1 = take_surface(other.solver(), other_rail_index)?;
            let other_loaded = other.load_initial_values(
                k,
                brep.as_deref_mut(),
                do_surf2_calcs,
                other_rail_index,
                &mut other_surface1,
                surf1_index,
                &mut intervals,
                &mut periodicities,
                &mut guess_t,
            );
            put_surface(other.solver_mut(), other_rail_index, other_surface1)?;
            let other_loaded = other_loaded?;

            let tol = ops.solver().approx_tol_3d + other.solver().approx_tol_3d;

            // Set Solver Manager
            let mut eval = RailRailEval(
                RailRailIntersectEnfo::new(rail_index, ops, other_rail_index, other),
                k,
            );
            // A planar corner's contacts can lie on the supports' continuations.
            // Half a patch's span bounds neither its plane nor the rails' crossing.
            // The affine system needs no search bounds; face containment is checked
            // when the resulting rails are classified and trimmed.
            let bounds = (!affine).then_some(&intervals);
            let mut ls = LocalSolveNd::new(&mut eval, bounds, Some(&periodicities));
            ls.set_desired_accuracy(EFF_ZERO_SQ);
            ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);
            ls.set_maximum_iterations(30);

            // Solve it
            let sol = ls.solve_it(&guess_t, tol)?;
            if !sol.found {
                return Ok(false);
            }

            let surf2_index = loaded
                .ok_or_else(|| invalid("LoadInitialValues set no second surface index"))?
                .surface2_index;
            let other_surf2_index = other_loaded
                .ok_or_else(|| invalid("LoadInitialValues set no second surface index"))?
                .surface2_index;
            let x = &sol.x;
            let rail_srf = srf_of_rail(rail_index)?;
            let rail_other_srf = srf_of_rail(1 - rail_index)?;
            *tsect.uv_pos_mut(rail_srf) =
                Point2::new(sol_at(x, surf1_index)?, sol_at(x, surf1_index + 1)?);
            *tsect.uv_pos_mut(rail_other_srf) =
                Point2::new(sol_at(x, surf2_index)?, sol_at(x, surf2_index + 1)?);

            // Load other fillet surface variables being solved for into the fillet point.
            for (cnt, i) in ((surf2_index + 2)..other_surf2_index).enumerate() {
                if cnt == MAX_USER_DOUBLES {
                    return Err(fail(SolverFailure::TooManySolverValues {
                        limit: MAX_USER_DOUBLES,
                    }));
                }
                if let Some(slot) = tsect.user_doubles.get_mut(cnt) {
                    *slot = sol_at(x, i)?;
                }
            }

            let o_srf = srf_of_rail(other_rail_index)?;
            let o_other_srf = srf_of_rail(1 - other_rail_index)?;
            *other_tsect.uv_pos_mut(o_srf) =
                Point2::new(sol_at(x, surf1_index)?, sol_at(x, surf1_index + 1)?);
            *other_tsect.uv_pos_mut(o_other_srf) = Point2::new(
                sol_at(x, other_surf2_index)?,
                sol_at(x, other_surf2_index + 1)?,
            );

            // Load values into rOtherTsectPnt.
            for (cnt, i) in ((other_surf2_index + 2)..x.len()).enumerate() {
                if cnt == MAX_USER_DOUBLES {
                    return Err(fail(SolverFailure::TooManySolverValues {
                        limit: MAX_USER_DOUBLES,
                    }));
                }
                if let Some(slot) = other_tsect.user_doubles.get_mut(cnt) {
                    *slot = sol_at(x, i)?;
                }
            }
            Ok(true)
        })();

        temp_other.revert(other.variable_radius_mut());
        temp_this.revert(ops.variable_radius_mut());
        result
    }

    /// `CreateCliffRollOverSideFG(pRailOnCliff, pSideEdge, pSideFace, bTrimSideFaces,
    /// dExtensionDist, rpSideFG)`: the side fillet geometry of a cliff roll-over. When
    /// trimming, the rail's original face becomes the side face; otherwise the side
    /// face's surface is extended by `extension_dist` (copied as an analytic surface
    /// where possible) and the rail loses its original face. At a fillet corner the
    /// corner vertex moves to where the cross-section edge meets that surface and the
    /// cross section is trimmed to it (and, without trimming and without a split-face
    /// edge, a split-face edge is made from the corner to the side edge). Without
    /// trimming a new cliff-side-patch geometry is made, with the rail and a new rail
    /// on the side edge; it is returned (`rpSideFG`), `None` when trimming.
    ///
    /// `b` is the B-rep being filleted (the side edge and face); `pseudo` is the
    /// executive's pseudo B-rep (`GetPseudoBrep()`) holding `rail_on_cliff`, the fillet
    /// vertices and the fillet geometries; `solver_id` is `this` in the caller's solver
    /// table (`SmFilletGeom::GetFilletSolver`). The new geometry is added to `pseudo`
    /// and to this solver's geometries (as the [`FilletGeomId`] of the same index).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without an executive or where upstream dereferences
    /// `NULL`; `SM_ERR_NULL_POINTER` (`NER`) for a side face without surface (when
    /// extending), no cross-section edge or curve, or a side edge without curve;
    /// `SM_ERR` when the cross section misses the side surface or the corner point does
    /// not drop onto the side edge; those of the extension, copy, intersections,
    /// evaluations, drops, [`FilletBrep::make_fillet_edge`],
    /// [`FilletBrep::new_fillet_edgeuse`] and [`FilletBrep::calc_edge_on_edge`].
    pub fn create_cliff_roll_over_side_fg(
        &mut self,
        k: &Kernel,
        b: &Brep,
        pseudo: &mut FilletBrep,
        solver_id: FilletSolverId,
        rail_on_cliff: EdgeId,
        side_edge: EdgeId,
        side_face: FaceId,
        trim_side_faces: bool,
        extension_dist: f64,
    ) -> Result<Option<FilletGeomId>> {
        const OP_C: &str = "blend::fillet_solver::p2::create_cliff_roll_over_side_fg";

        // locals
        let rail_start_v = edge::vertex(pseudo.brep(), rail_on_cliff)?;
        let rail_end_v = edge::other_vertex(pseudo.brep(), rail_on_cliff, rail_start_v)?;
        // this->GetFilletExecutive()->GetPseudoBrep() is `pseudo`
        if self.executive.is_none() {
            return Err(invalid("no fillet executive"));
        }
        let start_v = rail_start_v.ok_or_else(|| invalid("rail without start vertex"))?;
        let adj_corner_vert = if pseudo.fillet_vertex(start_v)?.fillet_corner().is_some() {
            Some(start_v)
        } else {
            let end_v = rail_end_v.ok_or_else(|| invalid("rail without end vertex"))?;
            pseudo.fillet_vertex(end_v)?.fillet_corner().map(|_| end_v)
        };

        // Pick the side surface to extend: the side face's surface or its copy
        // (SM_FILLETSURF_TYPE is SmSurface: the cast keeps any surface)
        let adj_surface = face_p2::surface(b, side_face)?.cloned();
        let side_surface = if trim_side_faces {
            pseudo
                .fillet_edge_mut(rail_on_cliff)?
                .set_original_face(Some(side_face));
            adj_surface
        } else {
            let adj = adj_surface.ok_or_else(|| {
                Failure::new(OP_C, BlendFailure::FaceHasNoSurface)
                    .with_status(SM_ERR_NULL_POINTER)
                    .at(EntityRef::Face(side_face))
                    .into_error()
            })?;
            let new_surface = adj
                .extended_sides(
                    k,
                    &crate::surface::side::BoxSide::ALL,
                    crate::surface::extend::Continuity::Tangent,
                    extension_dist,
                )?
                .surface;
            // Copy pNewSurface, when possible as an analytic surface
            let copy = new_surface.copy_and_add_analytics(k)?;
            pseudo
                .fillet_edge_mut(rail_on_cliff)?
                .set_original_face(None);
            Some(copy)
        };

        // At a corner: move the corner vertex to the cross section / side surface
        // intersection and trim the cross section to run from there.
        if let Some(corner_v) = adj_corner_vert {
            let corner_edges = vertex::edges(pseudo.brep(), corner_v, None)?;

            // the last CROSS_SECTION and SPLIT_FACE fillet edges of the list
            let mut split_edge: Option<EdgeId> = None;
            let mut cross_section: Option<EdgeId> = None;
            for fe in &corner_edges {
                match pseudo.fillet_edge(*fe)?.fillet_edge_type() {
                    FilletEdgeType::CrossSection => cross_section = Some(*fe),
                    FilletEdgeType::SplitFace => split_edge = Some(*fe),
                    _ => {}
                }
            }
            let cross_section = cross_section.ok_or_else(|| {
                SolidError::blend_null_defect(
                    OP_C,
                    "the corner vertex has no cross-section fillet edge, though the \
                         corner's cross section is built at its vertex before the roll-over",
                )
            })?;

            // CrossSection curve locals
            let mut cs_curve = edge::curve(pseudo.brep(), cross_section)?
                .cloned()
                .ok_or_else(|| {
                    SolidError::blend_null_defect(
                        OP_C,
                        "the corner's cross-section edge has no curve, though it is built \
                         with its curve",
                    )
                })?;
            let mut trim_ivl = cs_curve.natural_interval();

            // Intersect the cross section with the extended side surface
            let side = side_surface
                .as_ref()
                .ok_or_else(|| invalid("no side surface"))?;
            let solutions = side.global_curve_intersect(
                k,
                [CliffHandle::Curve, CliffHandle::Surface],
                &side.natural_uv_domain_with_nurb(k)?,
                &cs_curve,
                &trim_ivl,
                self.approx_tol_3d,
            )?;
            let first = solutions.get(0).ok_or_else(|| {
                SolidError::blend_solver(OP_C, SolverFailure::CrossSectionMissesSideSurface)
            })?;
            let param1 = first.start.param(0)?;
            let corner_pnt = cs_curve.evaluate_point(k, param1)?;

            // Update the corner vertex to the cross section / side face point
            // (SmVertex::SetPoint: the SM_NO_CHANGE_GEOMETRY resets, as geom p1/p4)
            set_vertex_point(pseudo.brep_mut(), corner_v, corner_pnt)?;

            // Drop the cross section's other vertex onto its curve
            let other_v = edge::other_vertex(pseudo.brep(), cross_section, Some(corner_v))?
                .ok_or_else(|| invalid("cross section without other vertex"))?;
            let dropped = cs_curve.drop_point(
                k,
                &trim_ivl,
                vertex::point(pseudo.brep(), other_v)?,
                None,
                self.approx_tol_3d,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success {
                let param2 = dropped.parameter;
                // order the desired cross section interval
                trim_ivl = if param1 > param2 {
                    Extent1d::from_min_max(param2, param1)
                } else {
                    Extent1d::from_min_max(param1, param2)
                };

                // The cross section's curves belong to its edge: their trims read the
                // edge's tolerance as zone tolerance (as `sm_TrimRail`, p1 notes).
                let tk = edge_zone_kernel(k, edge::tolerance(pseudo.brep(), cross_section)?);
                // Set the cross section curve interval (status ignored upstream)
                // fork 66b02de passes this on (SER)
                cs_curve.trim(&tk, &mut trim_ivl, TrimMode::Notify)?;
                if let Some(c) = pseudo.brep_mut().edge_mut(cross_section)?.curve.as_mut() {
                    *c = cs_curve.clone();
                }

                // Set the cross section's UV trim curve intervals
                let prim = eu::primary_edgeuse(pseudo.brep(), cross_section)?
                    .ok_or_else(|| invalid("cross section without edge use"))?;
                let mate = eu::mate(pseudo.brep(), prim)?
                    .ok_or_else(|| invalid("edge use without mate"))?;
                for e_u in [prim, mate] {
                    if let Some(uv) = pseudo.brep_mut().edgeuse_mut(e_u)?.uv_trim_curve.as_mut() {
                        // fork 66b02de passes this on (SER)
                        uv.trim(&tk, &mut trim_ivl, TrimMode::Notify)?;
                    }
                }
            }
            // else: SM_ASSERT_MSG only (the cross section interval stays)

            // Without a split-face edge and not trimming: make one
            if !trim_side_faces && split_edge.is_none() {
                // Create a split fillet edge between the corner point and its
                // projection onto the side curve
                // new (pPseudoBrep) SmFilletVertex(): SmVertex() default point (0, 0, 0),
                // no corner (`SmFilletVertex::SmFilletVertex` is `FilletVertex::new`)
                let end_vert = pseudo.brep_mut().add_vertex(Point3::ZERO)?;
                pseudo.insert_fillet_vertex(end_vert, FilletVertex::new(k, None));
                let new_split = pseudo.make_fillet_edge(Some(end_vert), Some(corner_v), None)?;
                pseudo
                    .fillet_edge_mut(new_split)?
                    .set_fillet_edge_type(FilletEdgeType::SplitFace);

                // drop the corner point to the side curve
                let side_curve = edge::curve(b, side_edge)?
                    .ok_or_else(|| edge_without_curve(OP_C, side_edge))?;
                let sols = side_curve.global_point_solve(
                    k,
                    &edge::interval(b, side_edge)?,
                    SolverOperation::Minimize,
                    corner_pnt,
                    EFF_ZERO_SQRT,
                    SolutionRequested::Single,
                    &GlobalPointSolveOptions::<crate::topology::ObjectHandle>::default(),
                )?;
                let sol = sols.get(0).ok_or_else(|| {
                    SolidError::blend_solver(OP_C, SolverFailure::CornerDoesNotDropOnSideCurve)
                })?;
                let (end_pnt, end_tan) = curve_pv(k, side_curve, sol.start.param(0)?)?;
                set_vertex_point(pseudo.brep_mut(), end_vert, end_pnt)?;
                pseudo
                    .fillet_vertex_mut(end_vert)?
                    .set_status(FilStatus::Processed);

                // the plane through the end point perpendicular to the line
                // [corner, end] in the side curve's tangent plane
                let dir = corner_pnt - end_pnt;
                let plane_normal = end_tan.cross(dir).cross(dir).unitize()?;
                let mut plane = Plane::from_normal(end_pnt, plane_normal);
                plane.make_nurb()?;

                // the side surface / plane intersection curve (its UV curves are
                // deleted unused); the vertices' points are sEndPnt and the corner
                // point they were just set to
                let mut start_dir = dir;
                let plane_surface = Surface::from(plane);
                let curves = srf_srf_intersection(
                    k,
                    Some(end_pnt),
                    Some(corner_pnt),
                    Some(&mut start_dir),
                    None,
                    side,
                    &plane_surface,
                    self.approx_tol_3d,
                    30.0 * PI / 180.0,
                    SrfSrfOptions::default(),
                )?;
                // p3DCurve->SetOwner dereferences the curve
                let curve_3d = curves.curve_3d.ok_or_else(|| {
                    SolidError::blend_solver(OP_C, SolverFailure::SideSurfaceMissesEndPlane)
                })?;
                // SetCurve(p3DCurve, TRUE) (the edge owns the curve: SetOwner(pSplitEdge));
                // the UV curves are deleted unused
                set_edge_curve(pseudo.brep_mut(), new_split, Some(curve_3d))?;
            }
        }

        // Trimming: done after setting the original face and the corner
        if trim_side_faces {
            return Ok(None);
        }

        // Create new fillet geom added to FilletSolver->m_vFilletGeoms array
        // (`SmFilletGeom::SmFilletGeom` is `FilletGeom::new`)
        let side_geom =
            FilletGeom::new(k, Some((solver_id, &*self)), FilletGeomType::CliffSidePatch)?;
        let side_fg = pseudo.add_geom(side_geom);
        self.fillet_geoms.push(side_fg);

        let mut rail_eu = eu::primary_edgeuse(pseudo.brep(), rail_on_cliff)?
            .ok_or_else(|| invalid("rail without edge use"))?;
        if eu_vertex(pseudo.brep(), rail_eu)? != rail_start_v {
            rail_eu = eu::mate(pseudo.brep(), rail_eu)?
                .ok_or_else(|| invalid("edge use without mate"))?;
        }
        pseudo.set_edgeuse_fillet_geom(rail_eu, Some(side_fg))?;

        // Attach the surface
        pseudo.geom_mut(side_fg)?.set_fillet_surface(side_surface);

        // Make some new topology objects (edge, edge uses, vertex uses). The new rail
        // runs between the vertices its vertex uses will go into: the rail ends, or the
        // other ends of their 'support' edges (found here, attached below).
        pseudo.geom_mut(side_fg)?.set_rail(0, Some(rail_on_cliff)); // Use existing rail as rail #1
        let rail_start_v = rail_start_v.ok_or_else(|| invalid("rail without vertex"))?;
        let rail_end_v = rail_end_v.ok_or_else(|| invalid("rail without vertex"))?;
        let start_support = support_edge_at(pseudo, rail_start_v)?;
        let end_support = support_edge_at(pseudo, rail_end_v)?;
        let new_rail_start_v = start_support.map_or(rail_start_v, |(_, other)| other);
        let new_rail_end_v = end_support.map_or(rail_end_v, |(_, other)| other);
        // new (pPseudoBrep) SmFilletEdge(pPseudoBrep)
        let new_rail = pseudo.new_fillet_edge(new_rail_start_v, new_rail_end_v, None)?;
        pseudo.geom_mut(side_fg)?.set_rail(1, Some(new_rail));
        pseudo
            .fillet_edge_mut(new_rail)?
            .set_fillet_edge_type(FilletEdgeType::Rail);

        // new (pPseudoBrep) SmFilletEdgeuse(pPseudoBrep), twice
        let new_eu1 = pseudo.new_fillet_edgeuse()?;
        let new_eu2 = pseudo.new_fillet_edgeuse()?;
        {
            // SmEdge::PreInsert(pNewEU1) / PostInsert(pNewEU2) on the arena record
            // (as blend.fillet_geom_p5's edge_insert)
            let brep = pseudo.brep_mut();
            brep.edge(new_rail)?;
            brep.edgeuse_mut(new_eu1)?.edge = Some(new_rail);
            brep.edge_mut(new_rail)?.edgeuses.insert(0, new_eu1);
            brep.edgeuse_mut(new_eu2)?.edge = Some(new_rail);
            brep.edge_mut(new_rail)?.edgeuses.push(new_eu2);
        }
        // new (pPseudoBrep) SmFilletVertexuse(), twice
        let mut new_vus = [None, None];
        for slot in &mut new_vus {
            let vu = pseudo
                .brep_mut()
                .add_vertexuse_record(Vertexuse::default())?;
            pseudo.insert_fillet_vertexuse(vu, FilletVertexuse::new());
            *slot = Some(vu);
        }
        let [Some(new_vu1), Some(new_vu2)] = new_vus else {
            return Err(invalid("new vertex uses missing"));
        };
        for (vu, e_u) in [(new_vu1, new_eu1), (new_vu2, new_eu2)] {
            pseudo.set_vertexuse_property(vu, e_u)?;
        }
        for (e_u, vu) in [(new_eu1, new_vu1), (new_eu2, new_vu2)] {
            pseudo.set_edgeuse_fillet_vertexuse(e_u, Some(vu))?;
        }

        // Put each new vertex use into its rail end vertex, or into the other end of
        // a 'support' edge at that vertex (attaching the new geometry to it)
        for (support, new_rail_v, new_vu) in [
            (start_support, new_rail_start_v, new_vu1),
            (end_support, new_rail_end_v, new_vu2),
        ] {
            if let Some((fe, _)) = support {
                // Attach the new fillet geometry to the support edge
                let mut feu = eu::primary_edgeuse(pseudo.brep(), fe)?
                    .ok_or_else(|| invalid("support edge without edge use"))?;
                if pseudo.fillet_edgeuse(feu)?.fillet_geom().is_some() {
                    feu = eu::mate(pseudo.brep(), feu)?
                        .ok_or_else(|| invalid("edge use without mate"))?;
                }
                pseudo.geom_mut(side_fg)?.add_side_fillet_edgeuse(feu);
                pseudo.set_edgeuse_fillet_geom(feu, Some(side_fg))?;
            }
            // SmVertex::PostInsert(pNewVU): the vertex use joins the vertex's list
            let brep = pseudo.brep_mut();
            brep.vertexuse_mut(new_vu)?.vertex = Some(new_rail_v);
            brep.vertex_mut(new_rail_v)?.vertexuses.push(new_vu);
        }

        // The new rail runs on the side edge
        let new_rail_edge = pseudo.fillet_edge_mut(new_rail)?;
        new_rail_edge.set_original_edge(Some(side_edge));
        new_rail_edge.set_original_face(Some(side_face));
        pseudo.calc_edge_on_edge(k, new_rail, b)?;
        Ok(Some(side_fg))
    }

    /// `RecordFilletError(eType, rapTSPs, cComment)`: passes the error, with the
    /// filleted edge, the fillet surfaces, centre lines and rails built so far and the
    /// first tsect point's curve position, to the executive (`NoteFilletError`); a
    /// caller holding no executive [`ErrorInfo`] notes into a scratch record.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown `error_type` or where upstream
    /// dereferences `NULL` (no edge use, geometry or rail, or no executive).
    pub fn record_fillet_error(
        &self,
        b: &Brep,
        pseudo: &FilletBrep,
        error_type: i64,
        tsects: &[TsectPnt],
        comment: &str,
    ) -> Result<()> {
        let code = fillet_error_type(error_type)?;
        self.record_fillet_error_in(b, pseudo, code, tsects, Some(comment), None)
    }

    /// `RecordFilletError(eType, rapTSPs, cComment)` into the executive's
    /// [`ErrorInfo`] (`None` when the caller has no executive error record: the note
    /// goes to a scratch record).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (no edge use,
    /// geometry or rail, or no executive).
    pub fn record_fillet_error_in(
        &self,
        b: &Brep,
        pseudo: &FilletBrep,
        error_type: FilletErrorType,
        tsects: &[TsectPnt],
        comment: Option<&str>,
        error_info: Option<&mut ErrorInfo<SolverErrorObject>>,
    ) -> Result<()> {
        let filleted = filleted_edge_opt(self, b)?;

        // Collect all existing fillet surfaces and rail curves (upstream adds rail 0
        // where it tests rail 1, WR-190)
        let mut fil_surfs: Vec<FilletGeomId> = Vec::new();
        let mut fil_curvs: Vec<FilletGeomId> = Vec::new();
        let mut fil_edges: Vec<EdgeId> = Vec::new();
        for g in self.fillet_geoms() {
            let this_geom = pseudo.geom(g)?;
            if this_geom.has_fillet_surface() && !fil_surfs.contains(&g) {
                fil_surfs.push(g);
            }
            if this_geom.center_line_curve().is_some() && !fil_curvs.contains(&g) {
                fil_curvs.push(g);
            }
            for rail_index in 0..2 {
                let rail = geom_rail(pseudo, g, rail_index)?;
                if edge::curve(pseudo.brep(), rail)?.is_some() {
                    // WR-190: rail 1's test adds rail 0
                    let added = geom_rail(pseudo, g, 0)?;
                    if !fil_edges.contains(&added) {
                        fil_edges.push(added);
                    }
                }
            }
        }

        // Just look at one TsectPnt position for now
        let mut tsp_pos = Vec3::UNDEF;
        if let Some(t) = tsects.first() {
            if t.crv_pos().is_initialized() {
                tsp_pos = t.crv_pos();
            }
        }

        // pass the call along to FilletExecutive
        if self.executive.is_none() {
            return Err(invalid("no fillet executive"));
        }
        // m_pExecutive->NoteFilletError: a caller without an executive record (a
        // standalone entry point) notes into a scratch record it does not keep.
        let mut scratch = ErrorInfo::default();
        let error_info = match error_info {
            Some(error_info) => error_info,
            None => &mut scratch,
        };
        let surfaces: Vec<Option<SolverErrorObject>> = fil_surfs
            .into_iter()
            .map(|g| Some(SolverErrorObject::FilletSurface(g)))
            .collect();
        let curves: Vec<Option<SolverErrorObject>> = fil_curvs
            .into_iter()
            .map(|g| Some(SolverErrorObject::CenterLineCurve(g)))
            .collect();
        let edges: Vec<Option<SolverErrorObject>> = fil_edges
            .into_iter()
            .map(|e| Some(SolverErrorObject::FilletEdge(e)))
            .collect();
        error_info.note_intersection_error(
            error_type,
            self.status,
            filleted.map(SolverErrorObject::FilletedEdge),
            &surfaces,
            &curves,
            &edges,
            tsp_pos,
            comment,
        );
        Ok(())
    }
}

/// A kernel for trimming curves that belong to the pseudo-B-rep edge of tolerance `tol`:
/// `SmBSplineCurve::Trim` reads `SmTol::GetZoneTol3d(this)`, the edge's tolerance for a
/// curve an edge owns (as `sm_TrimRail`, `blend.fillet_solver_p1`), where the owner-less
/// `Curve::trim` reads the kernel's. The caller's random state carries over; its
/// `context` (boxed trait objects, not clonable) is not read on the trim path.
fn edge_zone_kernel(k: &Kernel, tol: f64) -> Kernel {
    let mut tk = Kernel::new(&crate::kernel::KernelOptions {
        tolerances: crate::kernel::Tolerances {
            zone_tol_3d: tol,
            ..k.tolerances
        },
        ..crate::kernel::KernelOptions::default()
    });
    tk.seed = k.seed;
    tk.cancel.clone_from(&k.cancel);
    tk
}

/// The first 'support' edge (`SM_FE_ON_EXTEND_EDGE` or `SM_FE_SPLIT_FACE`) at fillet
/// vertex `v` in `GetEdges` order and its other vertex.
fn support_edge_at(pseudo: &FilletBrep, v: VertexId) -> Result<Option<(EdgeId, VertexId)>> {
    for fe in vertex::edges(pseudo.brep(), v, None)? {
        let t = pseudo.fillet_edge(fe)?.fillet_edge_type();
        if t == FilletEdgeType::OnExtendEdge || t == FilletEdgeType::SplitFace {
            let other = edge::other_vertex(pseudo.brep(), fe, Some(v))?
                .ok_or_else(|| invalid("support edge without other vertex"))?;
            return Ok(Some((fe, other)));
        }
    }
    Ok(None)
}

/// `GetEdgeuse(0)->GetEdge()` (a missing edge use is a `NULL` dereference upstream).
fn filleted_edge_opt(s: &FilletSolver, b: &Brep) -> Result<Option<EdgeId>> {
    let eu0 = s.edgeuse(0)?.ok_or_else(|| invalid("no edge use"))?;
    eu::edge(b, eu0)
}

/// `(*pCC)[i]` (an index past the classification is out of bounds upstream).
fn interval_at<O: ClassObject>(
    cc: &CurveClassification<O>,
    i: usize,
) -> Result<&crate::intersect::curve_class::p1::CurveInterval<O>> {
    cc.intervals()
        .get(i)
        .ok_or_else(|| invalid("classification index out of range"))
}

/// `(SmEdge*)rPC.GetObject()` through the caller's handle map.
fn edge_object<O: ClassObject>(
    pc: &crate::intersect::point_class::PointClassification<O>,
    edge_of: &dyn Fn(O) -> Option<EdgeId>,
) -> Result<EdgeId> {
    pc.object()
        .and_then(edge_of)
        .ok_or_else(|| invalid("classification object is not an edge"))
}

/// `pEU->GetVertexuse()->GetVertex()`.
fn eu_vertex(b: &Brep, e: EdgeuseId) -> Result<Option<VertexId>> {
    let vu = eu::vertexuse(b, e)?.ok_or_else(|| invalid("edge use without vertex use"))?;
    vertexuse::vertex(b, vu)
}

/// Not upstream (#2406): whether the side edge `io` found
/// is a tangent edge the ball rolls over. The two faces continue each other there (their
/// normals agree, not opposite: no knife edge), so their offsets continue each other
/// across the edge's offset and the spine runs on onto the face beyond: the blend neither
/// crashes into that face nor hangs over a cliff, whatever the edge's convexity (the
/// convexity of a tangent edge does not say which way the side face run on past it leaves
/// the face beyond). Upstream decides a tangent edge by its convexity as a sharp one.
const fn rolls_over_tangent_edge(io: &RolloverSideEdge) -> bool {
    io.is_tangential_side_edge && !io.opposite_normals
}

/// `sm_FindRolloverSideEdge(pCC, rlCurrIndx, pRail, pOrigRailCurve, pOrigRailUVCurve,
/// pOrigFillet, bConvexFillet, rpSideEdge, rbIsTangentialSideEdge, rbTrimSideFaces,
/// rbOppositeNormals, rpRolloverCornerEU, rpRolloverCornerV, dTangencyTolRad,
/// iDebugLevel)`: walks the classified rail intervals from `io.curr_index` to the side
/// edge the rail runs into, telling a crash (trim the side faces) from a cliff (roll
/// over, possibly at a corner). `io` holds the reference arguments: upstream writes
/// only some of them on each path, the rest keep the caller's values. `pseudo` is the
/// pseudo B-rep holding the rail (its original face) and its fillet vertices (their
/// status); `b` is the B-rep being filleted (the side edges, their edge uses and
/// faces; the tangency test may build UV trim curves on it); `edge_of` maps a
/// classification object to its edge (`(SmEdge*)GetObject()`). `pOrigRailCurve` is
/// unused upstream.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` (`NER`) without original face; `SM_ERR` for an end class that
/// is not an edge before the last interval, or a start class that is not an edge on
/// it; those of the evaluations, the angle and the tangency and convexity tests;
/// [`SolidError::NotFound`] for a rail or vertex that is not a fillet edge or vertex of
/// `pseudo`; [`SolidError::InvalidInput`] where upstream dereferences `NULL` or indexes
/// past the classification.
///
/// Not upstream (tangency-labs/solidcraft#30375): a first interval off the face at a start
/// vertex no corner has processed is skipped, left to the corner there to cut, as a last
/// interval off the face at such an end vertex is. Where that leaves only the last interval
/// and the rail lies on its face there, the edge at its start is where the rail comes back
/// onto its face, not one it rolls over: no side edge is found, as for the rail run the other
/// way (upstream reports that edge as a rollover, so the same round builds or fails by the
/// direction of its edge).
///
/// Not upstream (tangency-labs/solidcraft#41861): a rail that leaves its face over one smooth edge
/// and comes back over another is at no corner where the two follow each other in the outline of
/// the face beyond: the ball rolls on over that one face past the vertex between them, which cuts
/// only their curve (or over a closed edge past its own vertex). The rail comes back over the
/// second edge as over the first. Upstream takes the vertex for a corner of the rollover, which
/// gives the crossing no point to be sought from, and can find another one of the same edge, on
/// the far side of a tank.
pub fn find_rollover_side_edge<O: ClassObject>(
    k: &Kernel,
    pseudo: &FilletBrep,
    b: &mut Brep,
    cc: &CurveClassification<O>,
    rail: EdgeId,
    orig_rail_uv_curve: &Curve,
    orig_fillet: &Surface,
    convex_fillet: bool,
    tangency_tol_rad: f64,
    edge_of: &dyn Fn(O) -> Option<EdgeId>,
    io: &mut RolloverSideEdge,
) -> Result<()> {
    const OP_R: &str = "blend::fillet_solver::p2::find_rollover_side_edge";
    let total_intervals = cc.intervals().len();
    let start_v = edge::vertex(pseudo.brep(), rail)?;
    let end_v = edge::other_vertex(pseudo.brep(), rail, start_v)?;
    let orig_face = pseudo.fillet_edge(rail)?.original_face().ok_or_else(|| {
        SolidError::blend_null_defect(
            OP_R,
            "the rail's fillet edge has no original face, though each rail is created on \
                 its face",
        )
    })?;
    // pStartV->IsProcessed(), pEndV->IsProcessed() (a NULL vertex is dereferenced)
    let is_processed = |v: Option<VertexId>| -> Result<bool> {
        let v = v.ok_or_else(|| invalid("rail without vertex"))?;
        Ok(pseudo.fillet_vertex(v)?.is_processed())
    };

    io.trim_side_faces = false;
    // whether this pass skipped the first interval, off the face at an unprocessed start
    let mut skipped_start = false;
    // Every pass that does not return advances `curr_index`, so the walk ends within
    // the classification's length (module notes).
    loop {
        let ivl = interval_at(cc, io.curr_index)?;

        if io.curr_index == 0
            && !is_processed(start_v)?
            && ivl.start.point_class() == PointClassType::Unknown
        {
            io.curr_index += 1; // Skip this interval, move on to next.
            skipped_start = true;
            continue;
        }

        let start_pc = &ivl.start;
        let end_pc = &ivl.end;
        if io.curr_index + 1 < total_intervals {
            if ivl.end.point_class() != PointClassType::Edge {
                // Unknown case
                return Err(SolidError::blend_solver(
                    OP_R,
                    SolverFailure::RolloverIntervalNotAtEdge {
                        index: io.curr_index,
                    },
                ));
            }
            let side_edge = edge_object(&ivl.end, edge_of)?;

            // Check whether the side edge we hit is a tangent edge, and whether it's
            // convex.
            let (tangent, opposite) = super::p1::test_manifold_tangent_rollover_at(
                k,
                b,
                side_edge,
                end_pc.t_param(),
                tangency_tol_rad,
            )?;
            io.is_tangential_side_edge = tangent;
            io.opposite_normals = opposite;
            // the rail comes onto its face here from off it at the blend's start (a start
            // vertex no corner has processed was skipped above)
            let off_at_end =
                io.curr_index == 0 && start_pc.point_class() == PointClassType::Unknown;
            let convex_side_edge = io.is_side_edge_convex(k, b, side_edge, off_at_end)?;

            // Same convexity: the fillet crashes into the adjoining face (trim it);
            // otherwise it hangs over a cliff.
            if convex_fillet == convex_side_edge && !rolls_over_tangent_edge(io) {
                // Trimming process
                io.trim_side_faces = true;
                io.curr_index += 1;
                continue;
            }

            if start_pc.point_class() == PointClassType::Edge
                && end_pc.point_class() == PointClassType::Edge
                && ivl.mid.point_class() == PointClassType::Unknown
            {
                let e1 = edge_object(start_pc, edge_of)?;
                let e2 = edge_object(end_pc, edge_of)?;
                let mut eu_on_orig_face =
                    eu::primary_edgeuse(b, e1)?.ok_or_else(|| invalid("edge without edge use"))?;
                if eu::face(b, eu_on_orig_face)? != Some(orig_face) {
                    eu_on_orig_face = eu::radial(b, eu_on_orig_face)?
                        .ok_or_else(|| invalid("edge use without radial"))?;
                }

                let start_param = start_pc.t_param();
                let end_param = end_pc.t_param();
                let e1_curve = edge::curve(b, e1)?.ok_or_else(|| invalid("edge without curve"))?;
                let (_, tangent_vec) = curve_pv(k, e1_curve, start_param)?;
                // Compute 'binormal' of rail curve
                let rail_param = ivl.interval.min();
                let pnt = orig_rail_uv_curve.evaluate_point(k, rail_param)?;
                let uv = Point2::new(pnt.x, pnt.y);
                let flags = crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags {
                    only_upper_half: true,
                    ..Default::default()
                };
                let pvv = orig_fillet.evaluate(k, uv, 1, 1, flags)?;
                let mut bin_vec = pvv
                    .first()
                    .and_then(|row| row.get(1))
                    .copied()
                    .ok_or_else(|| invalid("short surface evaluation"))?;
                let center_uv = orig_fillet
                    .natural_uv_domain_with_nurb(k)?
                    .evaluate(0.5, 0.5);
                if uv.y > center_uv.y {
                    bin_vec = -bin_vec;
                }

                let angle = bin_vec.angle_between(tangent_vec)?;
                let eu_orient = if angle < PI / 2.0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                };

                if let Some(corner_eu) = io.rollover_corner_eu {
                    let radial_eu = eu::radial(b, corner_eu)?
                        .ok_or_else(|| invalid("edge use without radial"))?;
                    let cw = eu::cw_edgeuse(b, radial_eu)?
                        .ok_or_else(|| invalid("edge use without CW edge use"))?;
                    let cw_edge = eu::edge(b, cw)?;
                    if io.is_tangential_side_edge {
                        let cw_edge = cw_edge.ok_or_else(|| invalid("edge use without edge"))?;
                        // rbOppositeNormals only; the tangency result is dropped
                        let (_, opposite) =
                            test_manifold_tangent_rollover(k, b, cw_edge, tangency_tol_rad)?;
                        io.opposite_normals = opposite;
                    }
                    if cw_edge != Some(e2) {
                        io.rollover_corner_v = eu_vertex(b, cw)?;
                        io.rollover_corner_eu = eu::cw_edgeuse(b, cw)?;
                        io.side_edge = cw_edge;
                        return Ok(());
                    }
                    io.rollover_corner_eu = None;
                    io.rollover_corner_v = None;
                } else {
                    if eu::orientation(b, eu_on_orig_face)? != eu_orient {
                        eu_on_orig_face = eu::mate(b, eu_on_orig_face)?
                            .ok_or_else(|| invalid("edge use without mate"))?;
                    }
                    let eu_r = eu::radial(b, eu_on_orig_face)?
                        .ok_or_else(|| invalid("edge use without radial"))?;
                    let mut rollover_corner = e1 != e2;
                    if e1 == e2
                        && edge::is_closed(b, e1)?
                        && ((start_param < end_param && eu_orient == OrientType::Opposite)
                            || (start_param > end_param && eu_orient == OrientType::Same))
                    {
                        rollover_corner = true;
                    }
                    let corner = eu::cw_edgeuse(b, eu_r)?;
                    if rollover_corner && rolls_over_tangent_edge(io) {
                        // not upstream (#41861): no corner where the ball goes on over one face
                        // (see above)
                        let (tangent, opposite) = super::p1::test_manifold_tangent_rollover_at(
                            k,
                            b,
                            e1,
                            start_param,
                            tangency_tol_rad,
                        )?;
                        let next = match corner {
                            Some(next) => eu::edge(b, next)?,
                            None => None,
                        };
                        rollover_corner = !tangent || opposite || next != Some(e2);
                    }
                    if rollover_corner {
                        let eu_r_edge =
                            eu::edge(b, eu_r)?.ok_or_else(|| invalid("edge use without edge"))?;
                        let (tangent, opposite) =
                            test_manifold_tangent_rollover(k, b, eu_r_edge, tangency_tol_rad)?;
                        io.is_tangential_side_edge = tangent;
                        io.opposite_normals = opposite;
                        io.rollover_corner_v = eu_vertex(b, eu_r)?;
                        io.rollover_corner_eu = corner;
                        io.side_edge = if io.is_tangential_side_edge {
                            let corner_eu = io
                                .rollover_corner_eu
                                .ok_or_else(|| invalid("edge use without CW edge use"))?;
                            eu::edge(b, corner_eu)?
                        } else {
                            Some(eu_r_edge)
                        };
                        return Ok(());
                    }
                }
            }

            // If this is the one before the very last segment, do the following check
            if io.curr_index + 2 == total_intervals {
                let next_ivl = interval_at(cc, io.curr_index + 1)?;
                if next_ivl.end.point_class() == PointClassType::Unknown && !is_processed(end_v)? {
                    io.curr_index += 1;
                    return Ok(());
                }
            }
            io.rollover_corner_eu = None;
            io.side_edge = Some(side_edge);
            return Ok(());
        }

        // Process the very last segment
        if ivl.start.point_class() != PointClassType::Edge {
            // Unknown case
            return Err(SolidError::blend_solver(
                OP_R,
                SolverFailure::RolloverIntervalNotAtEdge {
                    index: io.curr_index,
                },
            ));
        }
        if ivl.end.point_class() == PointClassType::Unknown && !is_processed(end_v)? {
            return Ok(());
        }
        // not upstream (#30375): the rail comes back onto its face here from the skipped
        // first interval, which the corner at the start cuts off (see above)
        if skipped_start && ivl.mid.point_class() != PointClassType::Unknown {
            return Ok(());
        }
        let side_edge = edge_object(&ivl.start, edge_of)?;

        // Check whether the side edge we hit is tangent, or concave/convex.
        let (tangent, opposite) = super::p1::test_manifold_tangent_rollover_at(
            k,
            b,
            side_edge,
            start_pc.t_param(),
            tangency_tol_rad,
        )?;
        io.is_tangential_side_edge = tangent;
        io.opposite_normals = opposite;
        // the rail leaves its face here and is off it at the blend's end (an end vertex no
        // corner has processed returned above)
        let off_at_end = end_pc.point_class() == PointClassType::Unknown;
        let convex_side_edge = io.is_side_edge_convex(k, b, side_edge, off_at_end)?;

        // Cliff or crash (comment above).
        if convex_fillet == convex_side_edge && !rolls_over_tangent_edge(io) {
            // Trimming process
            io.trim_side_faces = true;
            return Ok(());
        }
        io.side_edge = Some(side_edge);
        return Ok(());
    }
}

/// Not upstream (WR-541, tangency-labs/smlib@bc6ddf9): where the axes through `o0` along
/// `a0` and through `o1` along `a1` (unit vectors) meet: the middle of their nearest
/// points; `None` for (nearly) parallel axes (`1 - (a0 . a1)^2 < SM_EFF_ZERO_SQRT`: the
/// centres fill a line) or nearest points farther apart than `tol` (the axes miss each
/// other).
fn axes_meet(o0: Point3, a0: Vec3, o1: Point3, a1: Vec3, tol: f64) -> Option<Point3> {
    let w = o0 - o1;
    let bdot = a0.dot(a1);
    let den = 1.0 - bdot * bdot;
    if den < EFF_ZERO_SQRT {
        return None;
    }
    let d = a0.dot(w);
    let e = a1.dot(w);
    let p0 = o0 + a0 * ((bdot * e - d) / den);
    let p1 = o1 + a1 * ((e - bdot * d) / den);
    if p0.distance(p1) > tol {
        return None;
    }
    Some(p0 + (p1 - p0) * 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The error the mock solvers' `LoadInitialValues` returns.
    fn mock_err() -> SolidError {
        fail(SolverFailure::BaseSolverMethod(
            crate::error::blend::BaseSolverMethod::LoadInitialValues,
        ))
    }
    use crate::blend::fillet_custom_solver::SurfaceId;
    use crate::blend::fillet_geom::p1::{FilletEdgeuse, FilletVertexuse};
    use crate::blend::fillet_solver::p1::{FilletExecutiveRef, OffsetSurfaceSlot};
    use crate::intersect::point_class::ClassObjectKind;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::offset_surface::SS_UNKNOWN;
    use crate::topology::Edgeuse;
    use crate::topology::Vertexuse;
    use crate::topology::VertexuseOwner;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct H(u32);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Edge
        }
    }

    struct JacobianSizeOps {
        solver: FilletSolver,
        size: usize,
        extension_calls: std::cell::Cell<usize>,
        loaded_dimension: std::cell::Cell<Option<usize>>,
        loaded_edge_interval: std::cell::Cell<Option<(f64, f64)>>,
    }

    impl FilletSolverOps for JacobianSizeOps {
        fn solver(&self) -> &FilletSolver {
            &self.solver
        }

        fn solver_mut(&mut self) -> &mut FilletSolver {
            &mut self.solver
        }

        fn jacobian_size(&self) -> Result<usize> {
            Ok(self.size)
        }

        fn setup_offset_extension(
            &self,
            _k: &Kernel,
            _surface: &Surface,
            _domain: &mut Extent2d,
        ) -> Result<()> {
            self.extension_calls.set(self.extension_calls.get() + 1);
            Ok(())
        }

        fn load_initial_values(
            &mut self,
            _k: &Kernel,
            _brep: Option<&mut Brep>,
            _do_surf2_calcs: bool,
            _rail_index: usize,
            _surface1: &mut OffsetSurface,
            _surface1_index: usize,
            intervals: &mut ExtentNd,
            _periodicities: &mut Vec<bool>,
            _guess_t: &mut Vec<f64>,
        ) -> Result<Option<crate::blend::fillet_custom_solver::InitialValues>> {
            self.loaded_dimension.set(Some(intervals.dimension()));
            self.loaded_edge_interval
                .set(intervals.get(0).map(|i| (i.min(), i.max())));
            Err(mock_err())
        }
    }

    fn jacobian_size_ops(k: &Kernel, size: usize) -> JacobianSizeOps {
        let net = vec![
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.0, 1.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 1.0, 0.0, NOW),
            ],
        ];
        let base = Surface::from(BSplineSurface::from_nurb(
            crate::nurbs::srf_basic::Surface::new(
                net,
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            false,
        ));
        let mut solver = FilletSolver::new(1e-6, 0.1, 0.01);
        for rail in 0..2 {
            let offset = OffsetSurface::new(
                k,
                0.1,
                base.clone(),
                SurfaceId::Free(rail as u32),
                SS_UNKNOWN,
            )
            .unwrap();
            solver
                .set_surface(
                    rail,
                    Some(OffsetSurfaceSlot {
                        key: rail as u64,
                        surface: offset,
                    }),
                )
                .unwrap();
        }
        JacobianSizeOps {
            solver,
            size,
            extension_calls: std::cell::Cell::new(0),
            loaded_dimension: std::cell::Cell::new(None),
            loaded_edge_interval: std::cell::Cell::new(None),
        }
    }

    /// The parameter interval of a side edge use that `RailEdgeuseIntersect` loads,
    /// with `fillet_trace_reaches_rails`, on a 10 cube: the filleted edge is the top front edge (0,0,10)-(10,0,10). The side
    /// edge is the top left edge, (0,0,10)-(0,10,10), which meets it at the corner (0,0,10),
    /// or, with `at_corner` false, the top back edge, (0,10,10)-(10,10,10), which does not.
    /// Returns the loaded interval, the side edge use's natural interval, and the end of
    /// it (0 start, 1 end) at the corner, if any.
    fn run_on_interval(at_corner: bool) -> ((f64, f64), (f64, f64), Option<usize>) {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::vertex;
        let mut k = Kernel::default();
        k.fixes.fillet_trace_reaches_rails = true;
        let mut ops = jacobian_size_ops(&k, 2);
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let ends = |b: &Brep, e: EdgeId| {
            let (s, t) = edge::start_end_vertices(b, e).unwrap();
            (
                vertex::point(b, s.unwrap()).unwrap(),
                vertex::point(b, t.unwrap()).unwrap(),
            )
        };
        let find = |b: &Brep, p: Point3, q: Point3| {
            b.edge_list()
                .iter()
                .copied()
                .find(|&e| {
                    let (s, t) = ends(b, e);
                    (s == p && t == q) || (s == q && t == p)
                })
                .unwrap()
        };
        let corner = Point3::new(0.0, 0.0, 10.0);
        let filleted = find(&b, corner, Point3::new(10.0, 0.0, 10.0));
        let side = if at_corner {
            find(&b, corner, Point3::new(0.0, 10.0, 10.0))
        } else {
            find(
                &b,
                Point3::new(0.0, 10.0, 10.0),
                Point3::new(10.0, 10.0, 10.0),
            )
        };
        let filleted_eu = edge::edgeuses(&b, filleted, None, None).unwrap()[0];
        let side_eu = edge::edgeuses(&b, side, None, None).unwrap()[0];
        ops.solver.edgeuses = [Some(filleted_eu), None];
        let (s, t) = ends(&b, side);
        let corner_end = if s == corner {
            Some(0)
        } else if t == corner {
            Some(1)
        } else {
            None
        };
        let mut tsect = TsectPnt::default();
        let result =
            FilletSolver::rail_edgeuse_intersect(&mut ops, &k, &mut b, 0, side_eu, 0.5, &mut tsect);
        assert_eq!(
            result,
            Err(mock_err()),
            "the mock's LoadInitialValues fails"
        );
        let natural = eu::uv_trim_curve(&b, side_eu)
            .unwrap()
            .0
            .unwrap()
            .natural_interval();
        (
            ops.loaded_edge_interval.get().expect("intervals loaded"),
            (natural.min(), natural.max()),
            corner_end,
        )
    }

    /// WR-643 (the SolidCraft fork's tangency-labs/smlib@7224896): the side edge runs on
    /// past its far end only, never behind the filleted edge's vertex (where the fork's
    /// knife-edge round took the ball's mirror image); a side edge that does not meet the
    /// filleted edge runs on past both ends (WR-610).
    #[test]
    fn wr643_side_edge_runs_on_past_its_far_end_only() {
        // never behind the corner
        let ((lo, hi), (a, z), corner_end) = run_on_interval(true);
        let corner_end = corner_end.expect("the side edge meets the filleted edge");
        let past = if corner_end == 0 {
            assert_eq!(lo, a);
            hi - z
        } else {
            assert_eq!(hi, z);
            a - lo
        };
        assert!(
            past > 0.0,
            "the side edge runs on: {lo}..{hi} from {a}..{z}"
        );
        // a side edge with no end on the filleted edge still runs on past both
        let ((lo, hi), (a, z), none) = run_on_interval(false);
        assert_eq!(none, None);
        assert_eq!((lo, hi), (a - past, z + past));
    }

    /// WR-654 (#1981): a side edge's degree-1 B-spline UV trim clamps the parameter to
    /// its natural interval, so past its start it gives the start point, where a line
    /// trim runs on; `continue_bspline_trim_past_its_ends` (what `RailEdgeuseIntersect`
    /// applies to its copy of a widened trim) makes it
    /// run on along its line past both ends, and leaves its points inside and a line
    /// trim as they were.
    #[test]
    fn wr654_widened_bspline_trim_runs_on_along_its_line() {
        let k = Kernel::default();
        let (b, side_eu) = edgeuse_with_uv_trim();
        let stored = eu::uv_trim_curve(&b, side_eu).unwrap().0.unwrap().clone();
        assert!(matches!(
            stored.kind(),
            crate::curve::curve::CurveKind::BSpline(_)
        ));
        let at = |c: &Curve, t: f64| c.evaluate_point(&k, t).unwrap();
        // as stored (and without the flag): clamped to the trim's ends
        assert_eq!(at(&stored, -0.5), Point3::new(0.0, 0.0, 0.0));
        assert_eq!(at(&stored, 1.5), Point3::new(1.0, 0.0, 0.0));
        let mut on = stored.clone();
        continue_bspline_trim_past_its_ends(&mut on);
        assert_eq!(at(&on, -0.5), Point3::new(-0.5, 0.0, 0.0));
        assert_eq!(at(&on, 1.5), Point3::new(1.5, 0.0, 0.0));
        for t in [0.0, 0.25, 1.0] {
            assert_eq!(at(&on, t), at(&stored, t));
        }
        // the edge use's own trim is untouched
        assert_eq!(
            at(eu::uv_trim_curve(&b, side_eu).unwrap().0.unwrap(), -0.5),
            Point3::new(0.0, 0.0, 0.0)
        );
        // a line trim runs on already and is left as it is
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let line = Curve::from(
            line_segment(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0), &ivl).unwrap(),
        );
        let mut line_on = line.clone();
        continue_bspline_trim_past_its_ends(&mut line_on);
        for t in [-0.5, 0.5, 1.5] {
            assert_eq!(at(&line_on, t), at(&line, t));
        }
        assert_eq!(at(&line, -0.5), Point3::new(-0.5, 0.0, 0.0));
    }

    /// A wire edge with both oriented uses and their endpoint vertex uses linked.
    /// Endpoint queries read these links, not the builder's cached vertex pair.
    fn edge_with_vertex_uses(b: &mut Brep, start: VertexId, end: VertexId) -> (EdgeId, EdgeuseId) {
        let edge = b.add_edge(start, end).unwrap();
        for (vertex, orientation) in [(start, OrientType::Same), (end, OrientType::Opposite)] {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(edge),
                    owner: crate::topology::EdgeuseOwner::Shell(None),
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vertex),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.vertex_mut(vertex).unwrap().vertexuses.push(vu);
            b.edge_mut(edge).unwrap().edgeuses.push(eu);
        }
        let eu = edge::primary_edgeuse(b, edge).unwrap().unwrap();
        assert_eq!(
            edge::start_end_vertices(b, edge).unwrap(),
            (Some(start), Some(end))
        );
        (edge, eu)
    }

    fn edgeuse_with_uv_trim() -> (Brep, EdgeuseId) {
        let mut b = Brep::new();
        let v0 = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let (edge, edgeuse) = edge_with_vertex_uses(&mut b, v0, v1);
        b.edge_mut(edge).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
        let uv = Curve::from(BSplineCurve::from_nurb(
            crate::nurbs::crv_basic::Curve::new(
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        b.edgeuse_mut(edgeuse).unwrap().uv_trim_curve = Some(uv);
        (b, edgeuse)
    }

    /// A ball of radius 2 on z=0 touching a rim at z=1 has centre height 2
    /// and horizontal setback sqrt(2^2-(2-1)^2)=sqrt(3). Its rim contact is
    /// the shared vertex, whatever the old wall's UV trim. The fan parameter is
    /// not the side-edge parameter (4 at the start, 8 at the end). Before the fix the wall trim is
    /// read on the pipe and the solve misses or fails the 3D contact check.
    #[test]
    fn a_rail_meets_a_rim_end_across_its_fan_and_returns_the_side_parameter() {
        use crate::blend::edge_support::{edge_support, FanReach};
        use crate::blend::fillet_custom_solver::ConstantRadiusAssistedFs;
        use crate::blend::fillet_solver::p1::RolledEdge;
        use crate::curve::ellipse::Ellipse;
        use crate::geom::vector2d::Vec2;

        let k = Kernel::default();
        for (circular, rail, at_start) in [
            (true, 0, false),
            (true, 1, false),
            (false, 0, false),
            (false, 1, false),
            (true, 0, true),
            (true, 1, true),
            (false, 0, true),
            (false, 1, true),
        ] {
            let (rim_curve, point, normal) = if circular {
                let frame = Axis2Placement::new(Point3::new(0.0, 0.0, 1.0), Vec3::X, Vec3::Y);
                (
                    Curve::from(
                        Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None).unwrap(),
                    ),
                    Point3::new(7.0, 0.0, 1.0),
                    Vec3::X,
                )
            } else {
                (
                    Curve::from(
                        Line::create_line_segment(
                            3,
                            Point3::new(0.0, 0.0, 1.0),
                            Point3::new(7.0, 0.0, 1.0),
                            None,
                        )
                        .unwrap(),
                    ),
                    Point3::new(0.0, 0.0, 1.0),
                    Vec3::Y,
                )
            };
            let rim_ivl = rim_curve.natural_interval();
            let support = edge_support(
                &k,
                &rim_curve,
                rim_ivl,
                [normal, Vec3::Z],
                rim_ivl.min(),
                2.0,
                1e-9,
                FanReach::Normals,
            )
            .unwrap()
            .unwrap();
            let (mut b, side_eu) = edgeuse_with_uv_trim();
            let side = eu::edge(&b, side_eu).unwrap().unwrap();
            let (start, end) = edge::start_end_vertices(&b, side).unwrap();
            let (start, end) = (start.unwrap(), end.unwrap());
            let (from, to, common, expected_parameter) = if at_start {
                (point, point - Vec3::Z, start, 4.0)
            } else {
                (point - Vec3::Z, point, end, 8.0)
            };
            b.vertex_mut(start).unwrap().point = from;
            b.vertex_mut(end).unwrap().point = to;
            let side_ivl = Extent1d::from_min_max(4.0, 8.0);
            b.edge_mut(side).unwrap().interval = side_ivl;
            b.edge_mut(side).unwrap().curve =
                Some(line_segment(from, to, &side_ivl).unwrap().into());
            b.edgeuse_mut(side_eu).unwrap().uv_trim_curve = Some(
                line_segment(
                    Point3::new(0.25, 0.0, 0.0),
                    Point3::new(0.25, 1.0, 0.0),
                    &side_ivl,
                )
                .unwrap()
                .into(),
            );
            let far = if circular {
                common
            } else {
                b.add_vertex(Point3::new(7.0, 0.0, 1.0)).unwrap()
            };
            let (rim, _) = edge_with_vertex_uses(&mut b, common, far);
            b.edge_mut(rim).unwrap().curve = Some(rim_curve);
            b.edge_mut(rim).unwrap().interval = rim_ivl;
            let plane = Surface::from(Plane::new(
                Point3::ZERO,
                Vec3::X,
                Vec3::Y,
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0),
            ));
            let rim_surface = OffsetSurface::new(
                &k,
                support.offset,
                support.surface,
                SurfaceId::Free(0),
                SS_UNKNOWN,
            )
            .unwrap();
            let plate_surface =
                OffsetSurface::new(&k, 2.0, plane, SurfaceId::Free(1), SS_UNKNOWN).unwrap();
            let (surfaces, orientations) = if rail == 0 {
                (
                    [Some(rim_surface), Some(plate_surface)],
                    [support.offset.signum(), 1.0],
                )
            } else {
                (
                    [Some(plate_surface), Some(rim_surface)],
                    [1.0, support.offset.signum()],
                )
            };
            let mut ops = ConstantRadiusAssistedFs::from_parts(
                1e-8,
                0.1,
                0.01,
                [2.0, 2.0],
                surfaces,
                orientations,
                [None, None],
            );
            ops.solver.rolled_edges[rail] = Some(RolledEdge {
                edge: rim,
                fan: support.fan,
            });
            let mut section = TsectPnt::default();
            let result = FilletSolver::rail_edgeuse_intersect(
                &mut ops,
                &k,
                &mut b,
                rail,
                side_eu,
                6.0,
                &mut section,
            )
            .unwrap();
            assert_eq!(result, Some(expected_parameter));
            assert_eq!(section.curve_parameter, expected_parameter);
            let uv = section.uv_pos(srf_of_rail(rail).unwrap());
            let surface = ops.surface(rail).unwrap();
            let contact = surface.base_surface().evaluate_point(&k, uv).unwrap();
            let centre = surface.surface.evaluate_point(&k, uv).unwrap();
            assert!(contact.distance(point) < 1e-7, "{contact:?}");
            assert!(centre.distance(point + normal * 3.0_f64.sqrt() + Vec3::Z) < 1e-7);
        }
    }

    #[test]
    fn rail_edgeuse_jacobian_size_overflow_returns_invalid_input_before_outputs_change() {
        let k = Kernel::default();
        let mut ops = jacobian_size_ops(&k, usize::MAX);
        let (mut b, side_eu) = edgeuse_with_uv_trim();
        let mut tsect = TsectPnt {
            curve_parameter: 0.375,
            ..TsectPnt::default()
        };
        let before = tsect.clone();
        let result =
            FilletSolver::rail_edgeuse_intersect(&mut ops, &k, &mut b, 0, side_eu, 0.5, &mut tsect);
        assert_eq!(
            result,
            Err(invalid("Jacobian size overflows with edge-use parameter"))
        );
        assert_eq!(tsect, before);
        assert_eq!(ops.extension_calls.get(), 0);
        assert_eq!(ops.loaded_dimension.get(), None);
    }

    #[test]
    fn rail_edgeuse_normal_jacobian_size_reaches_load_initial_values_with_added_dimension() {
        let k = Kernel::default();
        let mut ops = jacobian_size_ops(&k, 4);
        let (mut b, side_eu) = edgeuse_with_uv_trim();
        let result = FilletSolver::rail_edgeuse_intersect(
            &mut ops,
            &k,
            &mut b,
            0,
            side_eu,
            0.5,
            &mut TsectPnt::default(),
        );
        assert_eq!(result, Err(mock_err()));
        assert_eq!(ops.extension_calls.get(), 1);
        assert_eq!(ops.loaded_dimension.get(), Some(5));
    }

    #[test]
    fn rail_rail_jacobian_sum_overflow_and_below_two_are_invalid_input_before_callbacks() {
        let k = Kernel::default();
        for (left_size, right_size, reason) in [
            (usize::MAX, 1, "Jacobian sizes sum overflows"),
            (usize::MAX, 2, "Jacobian sizes sum overflows"),
            (usize::MAX, 3, "Jacobian sizes sum overflows"),
            (1, usize::MAX, "Jacobian sizes sum overflows"),
            (2, usize::MAX, "Jacobian sizes sum overflows"),
            (3, usize::MAX, "Jacobian sizes sum overflows"),
            (0, 0, "Jacobian sizes sum below 2"),
            (0, 1, "Jacobian sizes sum below 2"),
            (1, 0, "Jacobian sizes sum below 2"),
        ] {
            let mut ops = jacobian_size_ops(&k, left_size);
            let mut other = jacobian_size_ops(&k, right_size);
            let mut tsect = TsectPnt {
                curve_parameter: 0.25,
                ..TsectPnt::default()
            };
            let mut other_tsect = TsectPnt {
                curve_parameter: 0.75,
                ..TsectPnt::default()
            };
            let tsect_before = tsect.clone();
            let other_tsect_before = other_tsect.clone();
            let result = FilletSolver::rail_rail_intersect(
                &mut ops,
                &mut other,
                &k,
                None,
                Point2::new(0.5, 0.5),
                0,
                0,
                &mut tsect,
                &mut other_tsect,
                true,
            );
            assert_eq!(result, Err(invalid(reason)));
            assert_eq!(ops.extension_calls.get(), 0);
            assert_eq!(other.extension_calls.get(), 0);
            assert_eq!(ops.loaded_dimension.get(), None);
            assert_eq!(other.loaded_dimension.get(), None);
            assert_eq!(tsect, tsect_before);
            assert_eq!(other_tsect, other_tsect_before);
        }
    }

    #[test]
    fn rail_rail_normal_jacobian_sizes_reach_load_initial_values_with_combined_dimension() {
        let k = Kernel::default();
        let mut ops = jacobian_size_ops(&k, 4);
        let mut other = jacobian_size_ops(&k, 5);
        let mut tsect = TsectPnt::default();
        let mut other_tsect = TsectPnt::default();
        let result = FilletSolver::rail_rail_intersect(
            &mut ops,
            &mut other,
            &k,
            None,
            Point2::new(0.5, 0.5),
            0,
            0,
            &mut tsect,
            &mut other_tsect,
            true,
        );
        assert_eq!(result, Err(mock_err()));
        assert_eq!(ops.extension_calls.get(), 1);
        assert_eq!(other.extension_calls.get(), 0);
        assert_eq!(ops.loaded_dimension.get(), Some(7));
    }

    /// A pseudo B-rep with one rail edge (two fillet vertices with edge and vertex uses)
    /// and, when given, an original face for the rail.
    fn pseudo_with_rail(
        k: &Kernel,
        start_processed: bool,
        end_processed: bool,
        with_face: bool,
    ) -> (FilletBrep, EdgeId) {
        let mut pseudo = FilletBrep::new();
        let mut v = Vec::new();
        for (i, processed) in [start_processed, end_processed].into_iter().enumerate() {
            let id = pseudo
                .brep_mut()
                .add_vertex(Point3::new(i as f64, 0.0, 0.0))
                .unwrap();
            let mut fv = FilletVertex::new(k, None);
            if processed {
                fv.set_status(FilStatus::Processed);
            }
            pseudo.insert_fillet_vertex(id, fv);
            v.push(id);
        }
        let rail = pseudo.new_fillet_edge(v[0], v[1], None).unwrap();
        pseudo
            .fillet_edge_mut(rail)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::Rail);
        let eu1 = pseudo
            .brep_mut()
            .add_edgeuse_record(Edgeuse::default())
            .unwrap();
        let eu2 = pseudo
            .brep_mut()
            .add_edgeuse_record(Edgeuse::default())
            .unwrap();
        for (eu, vert, orient) in [
            (eu1, v[0], OrientType::Same),
            (eu2, v[1], OrientType::Opposite),
        ] {
            let vu = pseudo
                .brep_mut()
                .add_vertexuse_record(Vertexuse::default())
                .unwrap();
            let r = pseudo.brep_mut().edgeuse_mut(eu).unwrap();
            r.edge = Some(rail);
            r.orientation = orient;
            r.vertexuse = Some(vu);
            let u = pseudo.brep_mut().vertexuse_mut(vu).unwrap();
            u.vertex = Some(vert);
            u.owner = VertexuseOwner::Edgeuse(Some(eu));
            pseudo
                .brep_mut()
                .vertex_mut(vert)
                .unwrap()
                .vertexuses
                .push(vu);
            pseudo.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
            pseudo.insert_fillet_vertexuse(vu, FilletVertexuse::new());
        }
        pseudo.brep_mut().edge_mut(rail).unwrap().edgeuses = vec![eu1, eu2];
        if with_face {
            let shell = pseudo.brep_mut().add_shell().unwrap();
            let face = pseudo.brep_mut().add_face(shell).unwrap();
            pseudo
                .fillet_edge_mut(rail)
                .unwrap()
                .set_original_face(Some(face));
        }
        (pseudo, rail)
    }

    /// A classification of `n` intervals whose ends take the given classes (an edge
    /// handle for `PointClassType::Edge`).
    fn classification(
        k: &Kernel,
        ends: &[(PointClassType, PointClassType)],
    ) -> CurveClassification<H> {
        let mut cc = CurveClassification::<H>::new(k);
        cc.set_size(k, ends.len()).unwrap();
        for (i, (s, e)) in ends.iter().enumerate() {
            let ivl = cc.at_mut(i).unwrap();
            ivl.interval = Extent1d::from_min_max(i as f64, i as f64 + 1.0);
            let obj = |c: &PointClassType| (*c == PointClassType::Edge).then_some(H(i as u32));
            ivl.start.set_class_object(*s, obj(s));
            ivl.end.set_class_object(*e, obj(e));
        }
        cc
    }

    fn run(
        k: &Kernel,
        pseudo: &FilletBrep,
        rail: EdgeId,
        cc: &CurveClassification<H>,
        io: &mut RolloverSideEdge,
    ) -> Result<()> {
        let uv = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let surface = Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ));
        let mut target = Brep::new();
        let edge_of = |h: H| Some(EdgeId::from_index(h.0));
        find_rollover_side_edge(
            k,
            pseudo,
            &mut target,
            cc,
            rail,
            &uv,
            &surface,
            true,
            1.0e-3,
            &edge_of,
            io,
        )
    }

    #[test]
    fn rollover_needs_the_rails_original_face() {
        let k = Kernel::default();
        let (pseudo, rail) = pseudo_with_rail(&k, true, true, false);
        let cc = classification(&k, &[(PointClassType::Edge, PointClassType::Unknown)]);
        let r = run(&k, &pseudo, rail, &cc, &mut RolloverSideEdge::default());
        // GetOriginalFace is NER'd: a null pointer, not an unported stub
        let e = r.unwrap_err();
        assert_eq!(e.upstream_status(), Some(1006));
        assert!(
            matches!(e.blend_failure(), Some(&BlendFailure::Defect { .. })),
            "{e:?}"
        );
    }

    #[test]
    fn rollover_skips_the_unclassified_first_interval_of_an_unprocessed_start() {
        let k = Kernel::default();
        let (pseudo, rail) = pseudo_with_rail(&k, false, true, true);
        // interval 0 starts unclassified (skipped: IsProcessed false); the last one
        // does not start on an edge: SM_ERR, with the index advanced past the skip
        let cc = classification(
            &k,
            &[
                (PointClassType::Unknown, PointClassType::Unknown),
                (PointClassType::Unknown, PointClassType::Unknown),
            ],
        );
        let mut io = RolloverSideEdge::default();
        let r = run(&k, &pseudo, rail, &cc, &mut io);
        assert_eq!(r.unwrap_err().upstream_status(), Some(1001));
        assert_eq!(io.curr_index, 1);
        assert!(!io.trim_side_faces);

        // a processed start is not skipped: the first (last) interval is then judged
        let (pseudo, rail) = pseudo_with_rail(&k, true, true, true);
        let mut io = RolloverSideEdge::default();
        assert!(run(&k, &pseudo, rail, &cc, &mut io).is_err());
        assert_eq!(io.curr_index, 0);
    }

    #[test]
    fn rollover_ending_on_an_unprocessed_end_vertex_returns_without_a_side_edge() {
        let k = Kernel::default();
        let (pseudo, rail) = pseudo_with_rail(&k, true, false, true);
        let cc = classification(&k, &[(PointClassType::Edge, PointClassType::Unknown)]);
        let mut io = RolloverSideEdge::default();
        run(&k, &pseudo, rail, &cc, &mut io).unwrap();
        assert!(io.side_edge.is_none() && !io.trim_side_faces);

        // a processed end vertex goes on to the side edge's tangency test, which needs
        // the side edge in the target B-rep (here: a dangling id)
        let (pseudo, rail) = pseudo_with_rail(&k, true, true, true);
        let r = run(&k, &pseudo, rail, &cc, &mut RolloverSideEdge::default());
        assert!(r.is_err() && !r.unwrap_err().is_unported());
    }

    #[test]
    fn rollover_before_the_last_interval_needs_an_edge_end() {
        let k = Kernel::default();
        let (pseudo, rail) = pseudo_with_rail(&k, true, true, true);
        let cc = classification(
            &k,
            &[
                (PointClassType::Edge, PointClassType::Unknown),
                (PointClassType::Edge, PointClassType::Edge),
            ],
        );
        let r = run(&k, &pseudo, rail, &cc, &mut RolloverSideEdge::default());
        assert_eq!(r.unwrap_err().upstream_status(), Some(1001));
    }

    #[test]
    fn cliff_side_geometry_runs_until_its_unported_callees() {
        let k = Kernel::default();
        let (mut pseudo, rail) = pseudo_with_rail(&k, true, true, true);
        let mut s = FilletSolver::new(1e-6, 0.1, 0.01);
        // without an executive upstream dereferences NULL
        let target = Brep::new();
        let r = s.create_cliff_roll_over_side_fg(
            &k,
            &target,
            &mut pseudo,
            FilletSolverId(0),
            rail,
            EdgeId::from_index(0),
            FaceId::from_index(0),
            true,
            0.0,
        );
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
        // trimming with an executive: the original face becomes the side face, which the
        // target B-rep lacks (a dangling id), before any stub is reached
        s.executive = Some(FilletExecutiveRef);
        let r = s.create_cliff_roll_over_side_fg(
            &k,
            &target,
            &mut pseudo,
            FilletSolverId(0),
            rail,
            EdgeId::from_index(0),
            FaceId::from_index(0),
            true,
            0.0,
        );
        assert!(r.is_err() && !r.unwrap_err().is_unported());
    }

    #[test]
    fn cliff_side_geometry_builds_patch_and_new_rail_on_side_edge() {
        use crate::topology::Face;

        let k = Kernel::default();
        let (mut pseudo, rail) = pseudo_with_rail(&k, true, true, true);
        let fe1 = pseudo
            .brep()
            .edge(rail)
            .unwrap()
            .edgeuses
            .first()
            .copied()
            .unwrap();
        pseudo.insert_fillet_edgeuse(fe1, FilletEdgeuse::default());
        let fe2 = pseudo
            .brep()
            .edge(rail)
            .unwrap()
            .edgeuses
            .get(1)
            .copied()
            .unwrap();
        pseudo.insert_fillet_edgeuse(fe2, FilletEdgeuse::default());

        let mut target = Brep::new();
        let tv0 = target.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let tv1 = target.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let side_edge = target
            .add_edge_record(crate::topology::Edge {
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: Some(Curve::from(
                    BSplineCurve::create_line_segment(
                        3,
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
                ..crate::topology::Edge::new([tv0, tv1])
            })
            .unwrap();
        let shell = target.add_shell().unwrap();
        let c0 = BSplineCurve::create_line_segment(
            3,
            Point3::new(-1.0, -1.0, 0.0),
            Point3::new(2.0, -1.0, 0.0),
        )
        .unwrap();
        let c1 = BSplineCurve::create_line_segment(
            3,
            Point3::new(-1.0, 2.0, 0.0),
            Point3::new(2.0, 2.0, 0.0),
        )
        .unwrap();
        let patch = BSplineSurface::create_ruled_surface(&c0, &c1, SurfParamType::V).unwrap();
        let side_face = target
            .add_face_record(Face {
                surface: Some(Surface::from(patch)),
                ..Face::new(shell)
            })
            .unwrap();

        let mut s = FilletSolver::new(1e-6, 0.1, 0.01);
        s.executive = Some(FilletExecutiveRef);
        let side_fg = s
            .create_cliff_roll_over_side_fg(
                &k,
                &target,
                &mut pseudo,
                FilletSolverId(3),
                rail,
                side_edge,
                side_face,
                false,
                0.5,
            )
            .unwrap()
            .unwrap();
        assert_eq!(s.fillet_geoms(), &[side_fg]);
        let g = pseudo.geom(side_fg).unwrap();
        assert_eq!(g.fillet_geom_type(), FilletGeomType::CliffSidePatch);
        assert_eq!(g.rail(0), Some(rail));
        let new_rail = g.rail(1).unwrap();
        assert!(edge::curve(pseudo.brep(), new_rail).unwrap().is_some());
        assert_eq!(pseudo.brep().edge(new_rail).unwrap().edgeuses.len(), 2);
    }

    #[test]
    fn record_fillet_error_in_populates_error_info_and_honours_wr_190() {
        let k = Kernel::default();
        let mut target = Brep::new();
        let v0 = target.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = target.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let te = target
            .add_edge_record(crate::topology::Edge::new([v0, v1]))
            .unwrap();
        let teu = target
            .add_edgeuse_record(Edgeuse {
                edge: Some(te),
                ..Edgeuse::default()
            })
            .unwrap();

        let mut pseudo = FilletBrep::new();
        let geom = FilletGeom::new(&k, None, FilletGeomType::Default).unwrap();
        let g = pseudo.add_geom(geom);
        let r0 = pseudo.make_rail_edge(&k, g, 0).unwrap();
        let r1 = pseudo.make_rail_edge(&k, g, 1).unwrap();
        let mut plane = Plane::from_normal(Point3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        plane.make_nurb().unwrap();
        pseudo
            .geom_mut(g)
            .unwrap()
            .set_fillet_surface(Some(Surface::from(plane)));
        let cl =
            BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::new(1.0, 0.0, 0.0)).unwrap();
        pseudo.geom_mut(g).unwrap().center_line_curve = Some(Curve::from(cl));
        // Only rail 1 has a curve: WR-190 adds rail 0 to the error edges.
        let r1_crv = Curve::from(
            BSplineCurve::create_line_segment(3, Point3::ZERO, Point3::new(0.0, 1.0, 0.0)).unwrap(),
        );
        set_edge_curve(pseudo.brep_mut(), r1, Some(r1_crv)).unwrap();

        let mut s = FilletSolver::new(1e-6, 0.1, 0.01);
        s.edgeuses = [Some(teu), None];
        s.fillet_geoms = vec![g];
        s.status = FilStatus::SurfTracingFailure;

        let mut t = TsectPnt::default();
        *t.crv_pos_mut() = Point3::new(1.25, -2.5, 0.5);

        // Missing executive is rejected before looking at ErrorInfo.
        let mut info = ErrorInfo::default();
        let err = s
            .record_fillet_error_in(
                &target,
                &pseudo,
                FilletErrorType::BadInt,
                &[t.clone()],
                Some("bad int"),
                Some(&mut info),
            )
            .unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }));

        s.executive = Some(FilletExecutiveRef);
        // Without ErrorInfo, record_fillet_error notes into a scratch record.
        s.record_fillet_error(&target, &pseudo, 5, &[t.clone()], "bad int")
            .unwrap();

        s.record_fillet_error_in(
            &target,
            &pseudo,
            FilletErrorType::BadInt,
            &[t],
            Some("bad int"),
            Some(&mut info),
        )
        .unwrap();
        assert_eq!(info.code, FilletErrorType::BadInt as i32);
        assert_eq!(info.status, FilStatus::SurfTracingFailure as i32);
        assert_eq!(info.edge_type, FilletEdgeType::Unknown as i32);
        assert_eq!(info.edge, Some(SolverErrorObject::FilletedEdge(te)));
        assert_eq!(
            info.surfaces,
            vec![Some(SolverErrorObject::FilletSurface(g))]
        );
        assert_eq!(
            info.curves,
            vec![Some(SolverErrorObject::CenterLineCurve(g))]
        );
        assert_eq!(info.edges, vec![Some(SolverErrorObject::FilletEdge(r0))]);
        assert_eq!(info.location, Some(Point3::new(1.25, -2.5, 0.5)));
        assert_eq!(info.comment, "bad int");
    }

    /// WR-541 (tangency-labs/smlib@bc6ddf9): the corner ball's centre is where the
    /// cylinders' axes meet, also when they are a rounding apart; parallel axes or axes
    /// that miss each other give none.
    #[test]
    fn corner_ball_centre_is_where_the_axes_meet() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        // axes along x through (0, 2, 2) and along y through (2, 0, 2 + 1e-9)
        let c = axes_meet(
            Point3::new(0.0, 2.0, 2.0),
            x,
            Point3::new(2.0, 0.0, 2.0 + 1e-9),
            y,
            1e-6,
        )
        .unwrap();
        assert!(
            c.distance(Point3::new(2.0, 2.0, 2.0 + 0.5e-9)) < 1e-15,
            "{c:?}"
        );
        assert!(axes_meet(
            Point3::new(0.0, 0.0, 0.0),
            x,
            Point3::new(0.0, 1.0, 0.0),
            x,
            1e-6
        )
        .is_none());
        assert!(axes_meet(
            Point3::new(0.0, 2.0, 2.0),
            x,
            Point3::new(2.0, 0.0, 3.0),
            y,
            1e-6
        )
        .is_none());
    }

    /// A straight trim whose parameter runs at an uneven rate (the quadratic with u control
    /// points 0, 0.25 and 1 over [0, 1], u(t) = (t + t^2) / 2) runs on to the domain's
    /// boundary u = 1.5 at t = (sqrt(13) - 1) / 2, the root of t^2 + t - 3, not to the chord's
    /// t = 1.5 (where u = 1.875, past the boundary); from its start on the boundary u = 0 it
    /// does not run on.
    #[test]
    fn a_tangent_seam_s_trim_runs_on_to_the_boundary_at_its_own_rate() {
        use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
        let k = Kernel::default();
        let control = [
            Point3::new(0.0, 0.5, 0.0),
            Point3::new(0.25, 0.5, 0.0),
            Point3::new(1.0, 0.5, 0.0),
        ];
        let trim = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 2,
                degree: 2,
                control_points: &control,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.5, 1.0);
        let past = trim_runs_on_in(&k, &trim, 1.0, 1.0, &domain).unwrap();
        let exact = (13.0_f64.sqrt() - 1.0) / 2.0;
        assert!((1.0 + past - exact).abs() < 1e-12, "{past}");
        let mut run_on = trim.clone();
        continue_bspline_trim_past_its_ends(&mut run_on);
        let at = run_on.evaluate_point(&k, 1.0 + past).unwrap();
        assert!((at.x - 1.5).abs() < 1e-12, "{at:?}");
        assert_eq!(trim_runs_on_in(&k, &trim, 0.0, -1.0, &domain).unwrap(), 0.0);
    }

    /// #41078: a side edge the rail crosses before the blend's end is judged on the side asked,
    /// one past an end of it as upstream judges it, whichever side is asked. A box's edge is a
    /// quarter turn seen from inside (not convex) and three quarters from outside (convex);
    /// upstream judges it on the side of the box's material.
    #[test]
    fn a_side_edge_past_the_blend_s_end_is_judged_as_upstream_on_either_side() {
        let mut k = Kernel::default();
        let mut target =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 20.0, 30.0)
                .unwrap();
        let e = target.edges().ids().next().unwrap();
        let outside_region = target.infinite_region();
        let upstream = test_side_edge_convexity(&k, &mut target, e, false).unwrap();
        assert!(!upstream);
        let mut seen = [0, 0];
        for edge_use in edge::edgeuses(&target, e, None, None).unwrap() {
            let shell = eu::shell(&target, edge_use).unwrap().unwrap();
            let outside = target.shell(shell).unwrap().region == outside_region;
            let io = RolloverSideEdge {
                sheet_side: eu::faceuse(&target, edge_use).unwrap(),
                ..Default::default()
            };
            assert_eq!(
                io.is_side_edge_convex(&k, &mut target, e, false).unwrap(),
                outside
            );
            assert_eq!(
                io.is_side_edge_convex(&k, &mut target, e, true).unwrap(),
                upstream
            );
            seen[usize::from(outside)] += 1;
        }
        assert_eq!(seen, [2, 2]);
    }
}
