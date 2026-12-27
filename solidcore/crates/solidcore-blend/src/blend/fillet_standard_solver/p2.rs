//! Standard fillet solvers (part 2): the constant-radius solver's initial values, the
//! assisted solver's plane solves (with the file-local guess sphere/plane equations), the
//! constant-distance and variable-radius constructors, the variable-radius equations,
//! initial values and geometry recalculation, the surface/surface solver's constructor
//! and geometry, the cross-section generators' `CreateSurface` and the solvers'
//! run-time type queries.
//!
//! Upstream: `source/SMLib/src/SmFilletStandardSolver.cpp`,
//! `source/SMLib/inc/SmFilletStandardSolver.h`.
//!
//! | Rust                                                     | Upstream                                              |
//! |----------------------------------------------------------|-------------------------------------------------------|
//! | [`constant_radius_load_initial_values`], [`ConstantRadiusAssistedFs::load_initial_values`], [`SurfaceSurfaceFs::load_initial_values`] | `SmConstantRadiusFS::LoadInitialValues` |
//! | [`ConstantRadiusOps`]                                    | the `SetupOffsetExtension` virtual of the `SmConstantRadiusFS` classes |
//! | [`GuessSphereEnfo`], [`GuessSphereEnfo::evaluate`]       | `SmGuessSphereSolveENFO` (as `GuessPointOnPlaneSolve` evaluates it), `SmGuessSphereSolveENFO::Evaluate` |
//! | [`ConstantRadiusAssistedFs::guess_point_on_plane_solve`] | `SmConstantRadiusAssistedFS::GuessPointOnPlaneSolve`  |
//! | [`point_on_plane_solve`]                                 | `SmConstantRadiusAssistedFS::PointOnPlaneSolve`       |
//! | [`constant_radius_assisted_is_kind_of`]                  | `SmConstantRadiusAssistedFS::IsKindOf`                |
//! | [`ConstantDistanceFs::from_edgeuse`]                     | `SmConstantDistanceFS::SmConstantDistanceFS`          |
//! | [`VariableRadiusFs::from_edgeuse`]                       | `SmVariableRadiusFS::SmVariableRadiusFS` (edge use)   |
//! | [`VariableRadiusFs::from_surfaces`]                      | `SmVariableRadiusFS::SmVariableRadiusFS` (surfaces)   |
//! | [`VariableRadiusFs::re_calc_fillet_geom`]                | `SmVariableRadiusFS::ReCalcFilletGeom`                |
//! | [`VariableRadiusFs::load_jacobian`]                      | `SmVariableRadiusFS::LoadJacobian`                    |
//! | [`VariableRadiusFs::load_initial_values`]                | `SmVariableRadiusFS::LoadInitialValues`               |
//! | [`VariableRadiusFs::is_kind_of`]                         | `SmVariableRadiusFS::IsKindOf`                        |
//! | `impl FilletSolverOps for VariableRadiusFs`              | the `SmVariableRadiusFS` virtuals (`GetJacobianSize`, `SetupOffsetValues`, `OffsetRadiiCanChange`, `LoadJacobian`, `LoadInitialValues`, `GetType`, `IsKindOf`, `GetSolverType`) |
//! | `impl FilletSolverOps for ConstantDistanceFs`            | the `SmConstantDistanceFS` virtuals (`CanMakeAnalytic`, `GetJacobianSize`, `GetSolverType`, `LoadJacobian`, `LoadInitialValues`, `SetupOffsetValues`, `GetType`, `IsKindOf`) and `GetDistance` |
//! | [`CircularCrossSectionFsg::create_surface`]              | `SmCircularCrossSectionFSG::CreateSurface`            |
//! | [`SurfaceSurfaceFs::new`]                                | `SmSurfaceSurfaceFS::SmSurfaceSurfaceFS`              |
//! | [`SurfaceSurfaceFs::calc_fillet_geom`], [`SurfaceSurfaceFs::calc_fillet_start`], [`SurfaceSurfaceStart`] | `SmSurfaceSurfaceFS::CalcFilletGeom` (up to `GetPseudoBrep`; the rest is `surface_surface`'s) |
//! | [`SurfaceSurfaceFs::is_kind_of`]                         | `SmSurfaceSurfaceFS::IsKindOf`                        |
//!
//! Deviations:
//! - **Object model** as in `blend.fillet_standard_solver_p1` (the solvers are its
//!   structs). The tangent-rollover guess of `SmConstantRadiusFS::LoadInitialValues`
//!   comes from [`ConstantRadiusOps::tangent_rollover_guess`]: every scope that sets
//!   the solver's geometry for the surfaces (`SmFilletGeom::RailEdgeuseIntersect`, the
//!   corners' `ReCalcFilletGeom` scopes) hands the solver that geometry's rail guesses,
//!   taken when the scope starts (`blend::fillet_solver::surfaces`); context-free
//!   callers have none.
//! - **Virtual dispatch.** `SetupOffsetExtension` is dispatched on the solver's class
//!   through [`ConstantRadiusOps`]: `SmSurfaceSurfaceFS` has its own version
//!   (`blend.fillet_standard_solver_p1`); every other constant-radius solver uses the
//!   base `SmFilletSolver::SetupOffsetExtension` (unit `blend.fillet_solver_p1`).
//!   [`point_on_plane_solve`] takes `*this` as a `blend.fillet_solver_p1`
//!   [`FilletSolverOps`] (`dyn`), so `GetJacobianSize`, `LoadInitialValues` and the
//!   `LoadJacobian` its `SmFilletSphereSolveENFO` calls dispatch on the solver's class:
//!   `SmConstantRadiusAssistedFS` (`blend.fillet_custom_solver`'s
//!   `impl FilletSolverOps for ConstantRadiusAssistedFs`) or the custom solvers derived
//!   from it, which inherit the method. `blend.fillet_intersector`'s
//!   `FilletSolverOps::point_on_plane_solve` of all three classes calls it (without a
//!   B-rep).
//! - **Surfaces.** As in `blend.fillet_custom_solver`, `crSurface1` is the caller's
//!   offset surface (a copy when upstream passes `GetSurface(i)`), except for
//!   `SmVariableRadiusFS::LoadInitialValues`, which re-evaluates it after changing the
//!   solver's offset distances: there `None` stands for `GetSurface(lRailIndex)`.
//!   `PointOnPlaneSolve` passes a copy of `*GetSurface(0)` and hands its base extension
//!   back to the solver's offset afterwards, unless the solver's own offset was extended
//!   meanwhile (the custom solvers' `GuessPointOnPlaneSolve`), which upstream does on the
//!   one object. `GuessPointOnPlaneSolve` runs on the solver itself (`&mut`): its
//!   offsets keep the extensions the `SmGuessSphereSolveENFO` evaluations make.
//! - **Constructors.** `SmConstantDistanceFS` and `SmVariableRadiusFS` from an edge use
//!   signal `SM_ERR` (or nothing) for tangent faces and leave a solver without edge
//!   uses or offset surfaces: the same half-built solver is returned (`Ok`). They take
//!   the B-rep mutably (`SmEdgeuse::EvaluateBinormal` may create a UV trim curve).
//!   Every constructor takes the executive's pseudo B-rep ([`FilletBrep`]) and the
//!   solver's identity ([`FilletSolverId`]): the `SmFilletSolver` constructor's default
//!   fillet geometry is stored there (`FilletSolver::new_in`, `CurveBasedFs::new_in`),
//!   and `FinishConstruction` (`FilletSolver::finish_construction`) installs copies of
//!   the offsets into it where upstream calls it: at the end of the
//!   `SmConstantDistanceFS` and edge-use `SmVariableRadiusFS` constructors (not on their
//!   tangent-face early returns), not in the surface `SmVariableRadiusFS` constructor.
//!   A construction that fails after the base leaves that geometry in `pseudo` (the
//!   arena does not delete; upstream's half-built solver holds it).
//! - **`SmGuessSphereSolveENFO`.** [`GuessSphereEnfo`] holds the plane state and the
//!   solver as the `SmConstantRadiusFS` its `Evaluate` casts `m_crFilletSolver` to
//!   (`blend.fillet_standard_solver_p1`'s `GuessSphereSolve` holds it as a
//!   `dyn FilletSolverOps`, which cannot be cast back for the qualified
//!   `SmConstantRadiusFS::LoadJacobian`).
//! - **`ReCalcFilletGeom`** runs `DoLawIntersection` on its `SmFilletIntersector`
//!   (`FilletIntersector::do_law_intersection`), whose overrides step through this
//!   solver's virtuals (`blend.fillet_solver_p4`'s `IntersectorSolver`: the
//!   intersector's surfaces are copies of the solver's offsets, kept at the same offset
//!   distances and base extensions as upstream's one object). The law argument is a copy
//!   of the solver's law (`SmFilletIntersector::EvaluateLawPoint` does not read it).
//!   `SetExtensionFlags` through the `FilletSolverOps` hook is
//!   [`VariableRadiusFs::set_extension_flags`].
//! - **Surface/surface geometry.** `CalcFilletGeom` steps with the ported
//!   `SmFilletSolver::StepSolve` (without a B-rep: the executive of a surface/surface
//!   fillet has none). Its part from `GetPseudoBrep` on needs the live executive's
//!   pseudo-B-rep and original faces (`surface_surface`); without them
//!   [`SurfaceSurfaceFs::calc_fillet_geom`] returns [`SolidError::Unported`] there.
//! - **Arguments.** Out-params become return values (`rbFoundSolution` /
//!   `rTsectPnt`: `Some` point when found). `SmContext` arguments are dropped or become
//!   the [`Kernel`]. The generators' `CreateSurface` take the solver's tolerance and
//!   type (the only solver values they read).
//! - **Indexing.** `rF`, the Jacobian, `crX`, `rGuessT` and `rIntervals` are indexed
//!   with checks: an index upstream would read or write out of bounds is
//!   [`SolidError::InvalidInput`].
//! - No recursion; the loops are bounded by the caller's arrays and the solver's
//!   iteration limits.
//! - **The other rail's guess** (solidcore's, #2826): `LoadInitialValues` makes the other
//!   edge use's UV trim curve where it has none (`GetOrCreateUVTrimCurve`), so the guess on
//!   the other base is the edge use's own UV point. Upstream reads an existing curve only and
//!   otherwise solves globally on the base, which finds a point on a closed surface's seam
//!   once at each end of the period and refuses the two answers.

use crate::blend::edge_support::FanParameter;
use crate::blend::fillet_custom_solver::{
    face_owner, offset_compute_inward_vector, offset_evaluate_1st, offset_evaluate_2nd,
    offset_evaluate_point, offset_local_point_solve, surface_global_point_solve,
    unique_surface_foot, ConstantRadiusAssistedFs, InitialValues, JacobianLoad, OffsetSurface,
    SurfaceId,
};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletGeomId, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_intersector::FilletIntersector;
use crate::blend::fillet_law::{RoundSection, RunOn};
use crate::blend::fillet_solver::p1::{
    seam_periods, wrap_closed_directions, FilletSolver, FilletSolverOps, FilletSphereSolveEnfo,
    OffsetSurfaceSlot, SeamDomain,
};
use crate::blend::fillet_solver::p3::{law_station, StepSolveOutcome};
use crate::blend::fillet_solver::p4::IntersectorSolver;
use crate::blend::fillet_standard_solver::p1::SolverRails;
use crate::blend::fillet_standard_solver::p1::{
    constant_radius_is_kind_of, BoundaryTrimmingType, CircularCrossSectionFsg, ConstantDistanceFs,
    ConstantRadiusFs, CurveBasedFs, DistanceInitialValues, FilletLaw, FilletLawKind,
    FilletSolverType, JacobianSurfaces, SurfaceSurfaceFs, VariableRadiusFs,
    CONSTANT_RADIUS_ASSISTED_FS_TYPE, CURVE_BASED_FS_TYPE, FIRST_PARTIALS,
};
use crate::blend::law_corners::{ArcApproximation, LawCornerPieces};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::trace::defect;
use crate::error::blend::{BlendFailure, FilletSetUp, SolverFailure, TraceFailure};
use crate::error::{ignored, Failure, Result, SolidError};
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::local_solve_nd::{BoundaryHandler, EvalNFunctions, LocalSolveNd, NdSolution};
use crate::geom::matrix::Matrix;
use crate::geom::vector2d::Point2;
use crate::intersect::adv_surface_intersector::NoSurfaceHandle;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::intersect::surface_intersector::p4::LawIntersectionOptions;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::surface::offset_surface::{closed_turn, SS_UNKNOWN};
use crate::surface::surface::p3::{out_of_bounds_enabled, set_out_of_bounds_enabled};
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as edgeuse;
use crate::topology::edgeuse::p3 as edgeuse_p3;
use crate::topology::face::p2 as face;
use crate::topology::{edge, vertexuse, Brep, EdgeuseId, ObjectHandle, VertexuseId};

const OP: &str = "blend::fillet_standard_solver::p2";
const OP_CR_INIT: &str = "blend::fillet_standard_solver::p2::constant_radius_load_initial_values";
const OP_GUESS: &str = "blend::fillet_standard_solver::p2::GuessSphereSolve::evaluate";
const OP_PLANE: &str =
    "blend::fillet_standard_solver::p2::ConstantRadiusAssistedFs::point_on_plane_solve";
const OP_CD_CTOR: &str = "blend::fillet_standard_solver::p2::ConstantDistanceFs::from_edgeuse";
const OP_VR_CTOR: &str = "blend::fillet_standard_solver::p2::VariableRadiusFs::new";
const OP_VR_JAC: &str = "blend::fillet_standard_solver::p2::VariableRadiusFs::load_jacobian";
const OP_VR_INIT: &str = "blend::fillet_standard_solver::p2::VariableRadiusFs::load_initial_values";
const OP_VR_RECALC: &str =
    "blend::fillet_standard_solver::p2::VariableRadiusFs::re_calc_fillet_geom";
const OP_SS_CALC: &str = "blend::fillet_standard_solver::p2::SurfaceSurfaceFs::calc_fillet_geom";

// ---- shared helpers -----------------------------------------------------------------------

fn at(x: &[f64], i: usize, op: &'static str) -> Result<f64> {
    x.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "array index out of range"))
}

fn put(f: &mut [f64], i: usize, v: f64, op: &'static str) -> Result<()> {
    let slot = f
        .get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(op, "rF index out of range"))?;
    *slot = v;
    Ok(())
}

fn put_j(j: &mut Matrix, row: usize, col: usize, v: f64, op: &'static str) -> Result<()> {
    j.set_at(row, col, v)
        .map_err(|_| SolidError::invalid_input(op, "Jacobian index out of range"))
}

fn plus(a: usize, b: usize, op: &'static str) -> Result<usize> {
    a.checked_add(b)
        .ok_or_else(|| SolidError::invalid_input(op, "index overflow"))
}

fn minus(a: usize, b: usize, op: &'static str) -> Result<usize> {
    a.checked_sub(b)
        .ok_or_else(|| SolidError::invalid_input(op, "index underflow"))
}

fn interval_at<'a>(ivls: &'a mut ExtentNd, i: usize, op: &'static str) -> Result<&'a mut Extent1d> {
    ivls.get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(op, "rIntervals index out of range"))
}

/// The variable radius solver's stations on a closed edge (its curve ends where it starts),
/// their t (`user_doubles[0]`) unwrapped along the loop; `None` where the edge is open or no t
/// moves. Each station's t is its foot on the edge's curve, and the station that closes the
/// loop, at the point where the curve both starts and ends, takes the curve's first parameter
/// rather than its last: sorted by t, the loop's last station came first, the round's
/// stations stopped short of its end, and `Build` seeded its stations from feet a loop apart
/// (a variable round of a cylinder's rim failed, #18542). In the trace's order (the stations'
/// curve parameter) each t is moved by whole loops to within half a loop of the one before,
/// and all of them then by whole loops to put their middle within the curve's interval.
fn closed_loop_ts(
    leader: &BSplineCurve,
    points: &[TsectPnt],
    tol: f64,
) -> Result<Option<Vec<TsectPnt>>> {
    let whole = leader.natural_interval();
    let period = whole.length();
    if !(period > 0.0 && period.is_finite()) || points.len() < 2 {
        return Ok(None);
    }
    let start = leader.evaluate_point(whole.min())?;
    let end = leader.evaluate_point(whole.max())?;
    if start.distance(end) > tol {
        return Ok(None);
    }
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by(|&i, &j| {
        let cp = |i: usize| points.get(i).map_or(f64::NAN, |p| p.curve_parameter);
        cp(i).total_cmp(&cp(j))
    });
    let mut out = points.to_vec();
    let mut prev: Option<f64> = None;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for &i in &order {
        let Some(slot) = out.get_mut(i).and_then(|p| p.user_doubles.first_mut()) else {
            continue;
        };
        if !slot.is_finite() {
            continue;
        }
        if let Some(p) = prev {
            *slot += ((p - *slot) / period).round() * period;
        }
        prev = Some(*slot);
        lo = lo.min(*slot);
        hi = hi.max(*slot);
    }
    // (the stations' middle within the curve's interval: a whole loop's stations then start
    // at its first parameter, one piece's lie on its own part of the loop)
    let shift = if lo.is_finite() && hi.is_finite() {
        let mid = 0.5 * (lo + hi);
        let within = 0.5 * (whole.min() + whole.max());
        ((within - mid) / period).round() * period
    } else {
        0.0
    };
    let mut moved = false;
    for (p, q) in out.iter_mut().zip(points) {
        if let (Some(t), Some(&t0)) = (p.user_doubles.first_mut(), q.user_doubles.first()) {
            if t.is_finite() {
                *t += shift;
                moved |= *t != t0;
            }
        }
    }
    Ok(moved.then_some(out))
}

/// Upstream `if (status != SM_SUCCESS) return SM_ERR;` after loading the equations: any
/// failure becomes `SM_ERR`, as [`SolverFailure::JacobianNotLoaded`] caused by the
/// failure; [`SolidError::Unported`] and [`SolidError::InvalidInput`] (an input upstream
/// reads out of bounds) pass through.
fn as_sm_err(e: SolidError, op: &'static str) -> SolidError {
    match e {
        // a certificate's work budget spent: never flattened into a status
        e if e.is_not_certified() => e,
        SolidError::Unported { .. }
        | SolidError::Cancelled { .. }
        | SolidError::OutOfFuel { .. }
        | SolidError::InvalidInput { .. }
        | SolidError::PortInvariant { .. } => e,
        _ => Failure::new(op, BlendFailure::Solver(SolverFailure::JacobianNotLoaded))
            .caused_by(e)
            .into_error(),
    }
}

/// `Evaluate1stDerivatives(uv, TRUE, TRUE, ..)` of an offset surface:
/// `EvaluateNormal(uv, TRUE, TRUE, ..)` (`SmOffsetSurface::EvaluateNormal`), keeping a
/// base extension it makes.
fn offset_evaluate_normal(k: &Kernel, s: &mut OffsetSurface, uv: Point2) -> Result<Vec3> {
    s.surface
        .evaluate_normal_extending(k, uv, Side::Left, Side::Left)
}

/// `SmTemporaryChangeValue<SmBoolean>(pBSpline ? pBSpline->GetOutOfBoundsEnabled() :
/// bTmp, TRUE)` on an offset's base: turns on out-of-bounds evaluation of an
/// `SmBSplineSurface` base (a B-spline surface, a plane or a surface of revolution) and
/// returns the value to restore; `None` for other kinds (upstream changes a local).
fn enable_base_out_of_bounds(s: &mut OffsetSurface) -> Option<bool> {
    let base = s.surface.base_surface_mut();
    let old = out_of_bounds_enabled(base)?;
    set_out_of_bounds_enabled(base, true);
    Some(old)
}

fn restore_base_out_of_bounds(s: &mut OffsetSurface, old: Option<bool>) {
    if let Some(old) = old {
        set_out_of_bounds_enabled(s.surface.base_surface_mut(), old);
    }
}

/// `SE(SmEdgeuse::EvaluateBinormal(dT, FALSE, rPnt, rBinVec, NULL, &rFaceuseNormal))`:
/// the binormal and face use normal of an edge use. The status is only signalled:
/// after a failure the binormal keeps its `SM_UNDEF_DOUBLE` initial value and the face
/// use normal is zero (`EvaluateBinormal` zeroes it once the edge use passed its loop
/// check) or `SM_UNDEF_DOUBLE`. Only [`SolidError::Unported`] propagates.
fn binormal(k: &Kernel, brep: &mut Brep, eu: EdgeuseId, t: f64) -> Result<(Vec3, Vec3)> {
    let options = edgeuse_p3::BinormalOptions::default();
    if let Some(r) = ignored(edgeuse_p3::evaluate_binormal(
        k, brep, eu, t, false, &options,
    ))? {
        return Ok((r.binormal, r.face_normal));
    }
    let undef = Vec3::UNDEF;
    let normal = if edgeuse::is_loop_edgeuse(brep, eu)? {
        Vec3::new(0.0, 0.0, 0.0)
    } else {
        undef
    };
    Ok((undef, normal))
}

/// `pEdgeuse->GetLoopuse()->GetFaceuse()->GetOrientation() == SM_OT_OPPOSITE`.
fn faceuse_opposite(brep: &Brep, eu: EdgeuseId, op: &'static str) -> Result<bool> {
    let fu = edgeuse::faceuse(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without face use"))?;
    Ok(edgeuse::faceuse_orientation(brep, fu)? == OrientType::Opposite)
}

/// `pEdgeuse->GetLoopuse()->GetFaceuse()->GetFace()->GetSurface()` as the base of an
/// offset surface (the offset shares the face's surface, `m_pSurface(&rSurface)`: an
/// exact copy, owner kept, without the copy constructor's knot fix-up).
fn face_base(brep: &Brep, eu: EdgeuseId, op: &'static str) -> Result<(Surface, SurfaceId)> {
    let f = edgeuse::face(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without face"))?;
    let s = face::surface(brep, f)?
        .ok_or_else(|| SolidError::invalid_input(op, "face without surface"))?;
    Ok((s.clone_for_evaluation()?, SurfaceId::Face(f)))
}

/// The edge-use part of the `SmConstantDistanceFS` and `SmVariableRadiusFS`
/// constructors: the radial, the edge and its interval, the binormals at the middle of
/// the edge and the face use normals (negated for opposite face uses).
struct EdgeuseFrame {
    radial: Option<EdgeuseId>,
    bin_vec: Vec3,
    bin_vec2: Vec3,
    faceuse_normal: Vec3,
    faceuse_normal2: Vec3,
}

fn edgeuse_frame(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    op: &'static str,
) -> Result<EdgeuseFrame> {
    let radial = edgeuse::radial(brep, eu)?;
    let e = edgeuse::edge(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without edge"))?;
    let interval = edge::interval(brep, e)?;
    let eu1 = radial.ok_or_else(|| SolidError::invalid_input(op, "edge use without radial"))?;
    let t = interval.evaluate(0.5);
    let (bin_vec, mut faceuse_normal) = binormal(k, brep, eu, t)?;
    let (bin_vec2, mut faceuse_normal2) = binormal(k, brep, eu1, t)?;
    if faceuse_opposite(brep, eu, op)? {
        faceuse_normal = -faceuse_normal;
    }
    if faceuse_opposite(brep, eu1, op)? {
        faceuse_normal2 = -faceuse_normal2;
    }
    Ok(EdgeuseFrame {
        radial,
        bin_vec,
        bin_vec2,
        faceuse_normal,
        faceuse_normal2,
    })
}

/// `new SmOffsetSurface(d, *pSurface)` with `SetAllowExtension(TRUE)`.
fn extending_offset(k: &Kernel, d: f64, base: (Surface, SurfaceId)) -> Result<OffsetSurface> {
    let (s, id) = base;
    let mut off = OffsetSurface::new(k, d, s, id, SS_UNKNOWN)?;
    off.set_allow_extension(true);
    Ok(off)
}

/// `m_pSurfaces[0..2]` of a solver as the constructors set them: two distinct
/// `SmOffsetSurface` objects (keys 0 and 1).
fn rail_slots(s0: OffsetSurface, s1: OffsetSurface) -> [Option<OffsetSurfaceSlot>; 2] {
    [
        Some(OffsetSurfaceSlot {
            key: 0,
            surface: s0,
        }),
        Some(OffsetSurfaceSlot {
            key: 1,
            surface: s1,
        }),
    ]
}

// ---- SmConstantRadiusFS::LoadInitialValues -------------------------------------------------

/// A constant-radius solver of some class (`SmConstantRadiusFS` and its subclasses):
/// its `SmConstantRadiusFS` data and the class's `SetupOffsetExtension` virtual.
pub trait ConstantRadiusOps {
    /// The `SmConstantRadiusFS` data.
    fn constant_radius(&self) -> &ConstantRadiusFs;

    /// The `SmConstantRadiusFS` data, mutable.
    fn constant_radius_mut(&mut self) -> &mut ConstantRadiusFs;

    /// The selected offset object for this context.
    fn offset_surface(&self, rail: usize) -> Result<&OffsetSurface> {
        self.constant_radius().surface(rail)
    }

    /// The same selected offset object for an in-place write.
    fn offset_surface_mut(&mut self, rail: usize) -> Result<&mut OffsetSurface> {
        self.constant_radius_mut().surface_mut(rail)
    }

    /// Reset the selected offset using the actual radius and orientation.
    fn set_offset_by_radius(&mut self, rail: usize) -> Result<()> {
        self.constant_radius_mut().set_offset_by_radius(rail)
    }

    /// The tangent-rollover guess of rail `rail`'s other surface: in the
    /// tangent-rollover case (`GetFilletGeomForSurfaces()` of type
    /// `SM_FG_TANGENT_ROLLOVER`) the UV position stored in a rail vertex use's
    /// intersection point (`None`: no such point, or no such geometry). The geometry
    /// for the surfaces is the solver's, set by the scope that lent its surfaces
    /// (`FilletSolver::tangent_rollover_guess`); context-free callers have none.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` without the geometry's rail; [`SolidError::InvalidInput`]
    /// for a geometry for the surfaces set outside a lending scope.
    fn tangent_rollover_guess(&self, rail: usize) -> Result<Option<Point2>> {
        self.constant_radius().solver.tangent_rollover_guess(rail)
    }

    /// `SetupOffsetExtension(pSurf, rDomain)` of the solver's class.
    ///
    /// # Errors
    ///
    /// Those of the class's version.
    fn setup_offset_extension(
        &self,
        k: &Kernel,
        surface: &Surface,
        domain: &mut Extent2d,
    ) -> Result<()>;
}

impl ConstantRadiusOps for ConstantRadiusAssistedFs {
    fn constant_radius(&self) -> &ConstantRadiusFs {
        self
    }

    fn constant_radius_mut(&mut self) -> &mut ConstantRadiusFs {
        self
    }

    /// The base `SmFilletSolver::SetupOffsetExtension`.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::setup_offset_extension`].
    fn setup_offset_extension(
        &self,
        k: &Kernel,
        surface: &Surface,
        domain: &mut Extent2d,
    ) -> Result<()> {
        self.solver.setup_offset_extension(k, surface, domain)
    }
}

impl ConstantRadiusOps for SurfaceSurfaceFs {
    fn constant_radius(&self) -> &ConstantRadiusFs {
        &self.base
    }

    fn constant_radius_mut(&mut self) -> &mut ConstantRadiusFs {
        &mut self.base
    }

    /// `SmSurfaceSurfaceFS::SetupOffsetExtension`.
    fn setup_offset_extension(
        &self,
        k: &Kernel,
        surface: &Surface,
        domain: &mut Extent2d,
    ) -> Result<()> {
        SurfaceSurfaceFs::setup_offset_extension(self, k, surface, domain)
    }
}

/// `SmConstantRadiusFS::LoadInitialValues(rbDoSurf2Calcs, lRailIndex, crSrf1Offset,
/// lSurface1Index, rpSrf2Offset, rlSurface2Index, rIntervals, rPeriodicities, rGuessT)`
/// of a solver of class `S`. Without `do_surf2_calcs` nothing is touched (`None`).
/// Otherwise the point of `surface1` at the guess `rGuessT[surface1_index..+2]` is
/// carried to the other rail: through the other edge use's UV trim curve (when it lies
/// on that rail's base surface; made when missing, solidcore's, #2826) or a global point
/// solve on the base when there is none or that UV point is near a parametric
/// degeneracy, then refined by a local point solve on the other
/// offset surface inside its extended base domain. That domain becomes
/// `rIntervals[len(rGuessT)..+2]`, two `false` periodicities and the UV guess are
/// appended. The other base evaluates out of bounds meanwhile (restored on every exit).
///
/// # Errors
///
/// `SM_ERR` when a point solve finds no single solution; those of the evaluations,
/// solves and `SetupOffsetExtension`;
/// [`SolidError::InvalidInput`] for an out-of-range index (upstream reads or writes out
/// of bounds), a rail index above 1, a missing surface, or edge uses without `brep`.
#[allow(clippy::too_many_arguments)]
pub fn constant_radius_load_initial_values<S: ConstantRadiusOps + ?Sized>(
    solver: &mut S,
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
    const OP: &str = OP_CR_INIT;
    // No work - second surface info already calculated.
    if !do_surf2_calcs {
        return Ok(None);
    }

    // get Other OffsetSurface
    if rail_index > 1 {
        return Err(SolidError::invalid_input(OP, "rail index out of range"));
    }
    let other_rail = 1 - rail_index;

    // SmTemporaryChangeValue on the other base's out-of-bounds flag (surface1 is a
    // separate copy: when it has the same base, its copy changes too)
    let base2_id = solver.offset_surface(other_rail)?.base_id;
    let saved2 = enable_base_out_of_bounds(solver.offset_surface_mut(other_rail)?);
    let saved1 = if surface1.base_id == base2_id {
        enable_base_out_of_bounds(surface1)
    } else {
        None
    };
    let r = cr_initial_body(
        solver,
        k,
        brep,
        other_rail,
        surface1,
        surface1_index,
        intervals,
        periodicities,
        guess_t,
    );
    restore_base_out_of_bounds(surface1, saved1);
    restore_base_out_of_bounds(solver.offset_surface_mut(other_rail)?, saved2);
    r
}

/// One direction of the extended `domain` of an offset continued as itself, on its closed
/// turn `closed` (`closed_turn`, wrapping there when `wraps`): the interval the rail-end solve
/// takes and whether it wraps. Where the extension spans the closed turn, the closed turn,
/// wrapped as it says; otherwise the extension cut to the closed turn, not wrapped: the
/// extension names each of its points once, and a turn wider than it reaches round to the far
/// side of the circle.
fn within_closed_turn(domain: Extent1d, closed: Extent1d, wraps: bool) -> (Extent1d, bool) {
    let slack = EFF_ZERO * (1.0 + closed.length().abs());
    if domain.min() <= closed.min() + slack && domain.max() >= closed.max() - slack {
        return (closed, wraps);
    }
    (domain.intersect(&closed).unwrap_or(domain), false)
}

/// The first guess of `pnt`'s foot on an edge support (an offset over the pipe, whose fan runs
/// along the `fan` parameter): the pipe's point nearest `pnt` along the edge, at the middle of the
/// fan. `None` for a surface that is no edge support (`fan` `None`), or where the pipe's drop fails.
pub(crate) fn edge_support_guess(
    k: &Kernel,
    base: &Surface,
    fan: Option<FanParameter>,
    pnt: Point3,
) -> Result<Option<Point2>> {
    let Some(fan) = fan else {
        return Ok(None);
    };
    let crate::surface::surface::SurfaceKind::OffsetSurface(off) = base.kind() else {
        return Ok(None);
    };
    let domain = base.natural_uv_domain_with_nurb(k)?;
    let mid = Point2::new(
        0.5 * (domain.min().x + domain.max().x),
        0.5 * (domain.min().y + domain.max().y),
    );
    let pipe = off.base_surface();
    let dropped = pipe.drop_point::<crate::surface::surface::p4::NoObject>(
        k,
        pnt,
        &domain,
        &crate::surface::surface::p5::DropPointOptions::default(),
    )?;
    if !dropped.success {
        return Ok(None);
    }
    let mut g = dropped.result_uv;
    match fan {
        FanParameter::V => g.y = mid.y,
        FanParameter::U => g.x = mid.x,
    }
    Ok(Some(g))
}

/// [`constant_radius_load_initial_values`] inside the temporary change.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn cr_initial_body<S: ConstantRadiusOps + ?Sized>(
    solver: &S,
    k: &Kernel,
    mut brep: Option<&mut Brep>,
    other_rail: usize,
    surface1: &mut OffsetSurface,
    surface1_index: usize,
    intervals: &mut ExtentNd,
    periodicities: &mut Vec<bool>,
    guess_t: &mut Vec<f64>,
) -> Result<Option<InitialValues>> {
    const OP: &str = OP_CR_INIT;
    let fs = solver.constant_radius();
    let surface2 = solver.offset_surface(other_rail)?;
    let mut other_eu = fs.solver.edgeuses.get(other_rail).copied().flatten();
    let base2 = surface2.base_surface();
    let base2_id = surface2.base_id;

    // Get given 3d guess point
    let uv = Point2::new(
        at(guess_t, surface1_index, OP)?,
        at(guess_t, plus(surface1_index, 1, OP)?, OP)?,
    );
    let pnt = offset_evaluate_point(k, surface1, uv)?;

    let mut srf2_guess_uv = Point3::UNDEF;

    // In the tangent-rollover case, the proper uv guess points are set in the TsectPnts
    // of the FilletVertexuses.  They might be on the other side of a seam.
    let rollover_guess = solver.tangent_rollover_guess(1 - other_rail)?;
    if let Some(uv) = rollover_guess {
        srf2_guess_uv.x = uv.x;
        srf2_guess_uv.y = uv.y;
    }

    if rollover_guess.is_none() {
        let mut found_uv = false;

        // If we have edgeuses - use them.
        // If not - drop the GuessPoint to the other surface.

        // But first: if we are rolling on a different face (e.g., doing a rollover),
        // then this is the wrong Edgeuse, and we don't have an appropriate one to use.
        let need_brep = || SolidError::invalid_input(OP, "edge uses without their B-rep");
        if let Some(eu) = other_eu {
            let b = brep.as_deref().ok_or_else(need_brep)?;
            if let Some(f) = edgeuse::face(b, eu)? {
                let same = b.face(f)?.surface.is_some() && base2_id == SurfaceId::Face(f);
                if !same {
                    other_eu = None;
                }
            }
        }

        // Not upstream (#2826): the edge use's own UV point is the guess, so its UV trim
        // curve is made where it has none (an edge a boolean imprinted can come without one).
        // A global solve on the base is no substitute on a closed surface: a point on its
        // seam is found at both ends of the period, and the side of the seam the edge use
        // lies on is the one its trim curve knows. Where the curve cannot be made the edge
        // use has none, as before.
        if let Some(eu) = other_eu {
            let b = brep.as_deref_mut().ok_or_else(need_brep)?;
            let _made = edgeuse_p3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?;
        }
        let trimmed_eu = match other_eu {
            Some(eu) => {
                let b = brep.as_deref().ok_or_else(need_brep)?;
                edgeuse::uv_trim_curve(b, eu)?.0.map(|_| (b, eu))
            }
            None => None,
        };
        if let Some((b, eu)) = trimmed_eu {
            // Drop pt to the filleted edge, in 3D
            let edge_id = edgeuse::edge(b, eu)?
                .ok_or_else(|| SolidError::invalid_input(OP, "edge use without edge"))?;
            let e = b.edge(edge_id)?;
            let curve = e
                .curve
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "edge without curve"))?;
            let ivl = e.interval;
            let sols = curve.global_point_solve(
                k,
                &ivl,
                SolverOperation::Minimize,
                pnt,
                fs.solver.approx_tol_3d,
                SolutionRequested::Single,
                &GlobalPointSolveOptions::<ObjectHandle>::default(),
            )?;
            let [sol] = sols.as_slice() else {
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::NoSingleCurveFoot { count: sols.len() },
                ));
            };

            // get OtherFilletEdge Parameter
            let mut fillet_edge_t = sol.start.param(0)?;

            // If the curve is closed, and the solution is within tol of an
            // end point, snap the solution to whichever end (start or finish)
            // such that the direction that moves towards the interior of the curve
            // also moves generally towards the interior of the surface.
            if curve.is_closed(k, &ivl, 0.0)? {
                let p3 = curve.evaluate_point(k, fillet_edge_t)?;
                let inward = offset_compute_inward_vector(k, surface1, uv)?;
                let snap_tol = 0.001 * curve.approximate_length(k, &ivl, 9, false)?.0;
                let dropped = curve.drop_point(
                    k,
                    &ivl,
                    p3,
                    Some(inward),
                    snap_tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                if dropped.success {
                    fillet_edge_t = dropped.parameter;
                }
            }

            let (uv_curve, _) = edgeuse::uv_trim_curve(b, eu)?;
            let uv_curve = uv_curve
                .ok_or_else(|| SolidError::invalid_input(OP, "edge use without UV curve"))?;
            srf2_guess_uv = uv_curve.evaluate_point(k, fillet_edge_t)?;
            found_uv = true;
        }

        // If we found a uv, check that it's good enough.
        // Check how it looks on the other base surface.
        // If we are near a singularity then use global point solve.
        if found_uv {
            // Check parametric degeneracies:
            // (1) 1st derivs lining up,
            let uv_pnt = Point2::new(srf2_guess_uv.x, srf2_guess_uv.y);
            let flags = EvaluateFlags {
                u_side: Side::Left,
                v_side: Side::Left,
                only_upper_half: true,
                non_zero_tangents: true,
            };
            let mat = base2.evaluate(k, uv_pnt, 1, 1, flags)?;
            let du = mat
                .get(1)
                .and_then(|r| r.first())
                .copied()
                .ok_or_else(|| defect(OP, FIRST_PARTIALS))?;
            let dv = mat
                .first()
                .and_then(|r| r.get(1))
                .copied()
                .ok_or_else(|| defect(OP, FIRST_PARTIALS))?;
            let mut deg = du.angle_between(dv)?;
            deg *= 180.0 / PI;
            // (not a range test: a NaN angle keeps the guess, as upstream)
            #[allow(clippy::manual_range_contains)]
            if deg < 30.0 || deg > 150.0 {
                found_uv = false;
            }

            // (2) one deriv going to zero.
            if du.max_dimension() > 10000.0 * dv.max_dimension()
                || dv.max_dimension() > 10000.0 * du.max_dimension()
            {
                found_uv = false;
            }
        }

        // If we didn't get a good enough uv on surface2, take an edge support's guess, else
        // try a global solve (the closed pipe's seam gives it two feet).
        if !found_uv {
            let fan = fs
                .solver
                .rolled_edges
                .get(other_rail)
                .copied()
                .flatten()
                .map(|rolled| rolled.fan);
            if let Some(g) = edge_support_guess(k, base2, fan, pnt)? {
                srf2_guess_uv.x = g.x;
                srf2_guess_uv.y = g.y;
            } else {
                let base2_domain = base2.natural_uv_domain_with_nurb(k)?;
                let sols = surface_global_point_solve(
                    k,
                    base2,
                    face_owner(brep.as_deref_mut(), base2_id),
                    &base2_domain,
                    pnt,
                    EFF_ZERO_SQ,
                )?;
                let Some(s) = unique_surface_foot(
                    k,
                    base2,
                    surface2.surface.is_periodic(),
                    &base2_domain,
                    &sols,
                )?
                else {
                    return Err(SolidError::blend_trace(
                        OP,
                        TraceFailure::NoSingleSurfaceFoot { count: sols.len() },
                    ));
                };
                srf2_guess_uv.x = s.x;
                srf2_guess_uv.y = s.y;
            }
        }

        // Before we add the rGuessT values, drop point to other offset surface
        // to get a better guess
        let uv_guess = Point2::new(srf2_guess_uv.x, srf2_guess_uv.y);
        let mut domain = base2.natural_uv_domain_with_nurb(k)?;
        solver.setup_offset_extension(k, base2, &mut domain)?; // expands sDomain

        if let Some((sol_uv, dist)) = offset_local_point_solve(k, surface2, &domain, pnt, uv_guess)?
        {
            // when local solve worked: save solution
            let [r0, r1] = fs.fillet_radii;
            if dist < (r0.abs() + r1.abs()) {
                srf2_guess_uv.x = sol_uv.x;
                srf2_guess_uv.y = sol_uv.y;
            }
        } else {
            // use global solve
            let base2_domain = base2.natural_uv_domain_with_nurb(k)?;
            let sols = surface_global_point_solve(
                k,
                base2,
                face_owner(brep, base2_id),
                &base2_domain,
                pnt,
                EFF_ZERO_SQ,
            )?;
            if let Some(s) = unique_surface_foot(
                k,
                base2,
                surface2.surface.is_periodic(),
                &base2_domain,
                &sols,
            )? {
                srf2_guess_uv.x = s.x;
                srf2_guess_uv.y = s.y;
            }
        }
    } // end if not bFoundSrf2UVGuess

    // Start setting the return values:
    // the next two entries in rIntervals and rPeriodicities.
    let mut domain = base2.natural_uv_domain_with_nurb(k)?;
    solver.setup_offset_extension(k, base2, &mut domain)?; // expands sDomain
    let mut ivls = [
        Extent1d::from_min_max(domain.min().x, domain.max().x),
        Extent1d::from_min_max(domain.min().y, domain.max().y),
    ];
    let mut periodic = [false, false];
    // Not upstream (#13538): an offset continued as itself names each of its points by one
    // parameter pair inside its closed turn (`closed_turn`): round the axis it wraps there
    // (WR-650), along a circle generator it ends there. Solved on the extension's multiple
    // turns, a rail end found the right point by another turn's parameters, which the face's
    // trim reads as off the face. The closed turn only narrows the extension
    // ([`within_closed_turn`]): where the extension is shorter than the turn (a face of less
    // than half a turn, extended by half its length either side) it already names each point
    // once, and the solve keeps upstream's interval, not wrapped. Widened to the whole turn,
    // the rail ends of an R 5 round along a 45 degree chamfer round a block's R 7 corners
    // (quarter-turn cylinders and cones) were solved off the extension and the round was
    // refused ("Corner Edge Computation Failure").
    if let Some(dirs) = closed_turn(k, base2)? {
        for ((ivl, p), dir) in ivls.iter_mut().zip(periodic.iter_mut()).zip(dirs) {
            if let Some((closed, wraps)) = dir {
                (*ivl, *p) = within_closed_turn(*ivl, closed, wraps);
            }
        }
    }
    // Not upstream (#15767): the ball's section solve wraps a closed base across its seam
    if fs.solver.seam_domain == SeamDomain::Wrapped {
        for ((ivl, p), period) in ivls
            .iter_mut()
            .zip(periodic.iter_mut())
            .zip(seam_periods(k, base2)?)
        {
            if let Some(period) = period {
                *ivl = period;
                *p = true;
            }
        }
    }

    let surface2_index = guess_t.len();
    let [ivl_u, ivl_v] = ivls;
    *interval_at(intervals, surface2_index, OP)? = ivl_u;
    *interval_at(intervals, plus(surface2_index, 1, OP)?, OP)? = ivl_v;

    periodicities.extend(periodic);

    // set output
    guess_t.push(srf2_guess_uv.x);
    guess_t.push(srf2_guess_uv.y);

    Ok(Some(InitialValues {
        surface2_rail: other_rail,
        surface2_index,
    }))
}

impl ConstantRadiusAssistedFs {
    /// `SmConstantRadiusFS::LoadInitialValues` of a constant-radius (or assisted)
    /// solver: [`constant_radius_load_initial_values`] with the base
    /// `SetupOffsetExtension`.
    ///
    /// # Errors
    ///
    /// Those of [`constant_radius_load_initial_values`] (with
    /// [`FilletSolver::setup_offset_extension`]).
    #[allow(clippy::too_many_arguments)]
    pub fn load_initial_values(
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
        constant_radius_load_initial_values(
            self,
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
}

// ---- SmGuessSphereSolveENFO -----------------------------------------------------------------

/// `SmGuessSphereSolveENFO` (file-local) as `GuessPointOnPlaneSolve` evaluates it: the
/// plane state of its `SmFilletSphereSolveENFO` base, set up as
/// `blend.fillet_standard_solver_p1`'s [`GuessSphereSolve::new`](crate::blend::fillet_standard_solver::p1::GuessSphereSolve::new)
/// does (the plane starts as the "sphere centre and radius", not adjusting), and
/// `m_crFilletSolver` as the `SmConstantRadiusFS` its `Evaluate` casts it to. (That
/// `GuessSphereSolve` holds the solver as a `dyn FilletSolverOps`, which cannot be cast
/// back for the qualified `SmConstantRadiusFS::LoadJacobian`.)
pub struct GuessSphereEnfo<'a> {
    /// `m_vPlaneABC`: plane normal.
    pub plane_abc: Vec3,
    /// `m_dPlaneD`: plane offset.
    pub plane_d: f64,
    /// `m_bPlaneAdjusts`.
    pub plane_adjusts: bool,
    kernel: &'a Kernel,
    solver: &'a mut ConstantRadiusFs,
}

impl<'a> GuessSphereEnfo<'a> {
    /// `SmGuessSphereSolveENFO(crSphereCenter, dSphereRadius, crFilletSolver)`.
    pub fn new(
        k: &'a Kernel,
        sphere_center: Point3,
        sphere_radius: f64,
        solver: &'a mut ConstantRadiusFs,
    ) -> Self {
        Self {
            plane_abc: sphere_center,
            plane_d: sphere_radius,
            plane_adjusts: false,
            kernel: k,
            solver,
        }
    }

    /// `SetPlaneAdjusts`.
    pub fn set_plane_adjusts(&mut self, plane_adjusts: bool) {
        self.plane_adjusts = plane_adjusts;
    }

    /// `SmGuessSphereSolveENFO::Evaluate(crX, rF, pOptJacobian, rbFoundAnswer)`: with a
    /// Jacobian, it and the matching `rF` rows are zeroed; `SmConstantRadiusFS::LoadJacobian`
    /// loads rows 1-3 (from parameter 2, rail 0, `crX[0..2]` on rail 0's surface); row 0
    /// is the plane distance `m_vPlaneABC . F + m_dPlaneD` of the first offset surface's
    /// point at `crX[0..2]` (with plane adjusting, the plane first moves to the line of
    /// the two surfaces' normals through the middle of their points). Returns
    /// `rbFoundAnswer`. Base extensions the evaluations make stay on the solver's
    /// offsets, as upstream's `const` evaluators store them.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when `LoadJacobian` fails; those of the evaluations and unitizations;
    /// [`SolidError::InvalidInput`] for arrays too short (upstream reads or writes past
    /// them) or a missing surface.
    pub fn evaluate(
        &mut self,
        x: &[f64],
        f: &mut [f64],
        mut jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        const OP: &str = OP_GUESS;
        let k = self.kernel;
        let solver = &mut *self.solver;
        let mut found = false;

        if let Some(j) = jacobian.as_deref_mut() {
            for ll in 0..j.num_rows() {
                for mm in 0..j.num_columns() {
                    put_j(j, ll, mm, 0.0, OP)?;
                }
                put(f, ll, 0.0, OP)?;
            }
        }

        let mut num_equations = 1;
        let mut num_parameters = 2;
        let surface = Some(solver.surface(0)?.base_id);
        let mut offsets = [0, 0];
        let rail_index = 0;

        let found_answer = solver
            .load_jacobian(
                k,
                &mut num_equations,
                &mut num_parameters,
                rail_index,
                [surface, None],
                &mut offsets,
                x,
                f,
                jacobian.as_deref_mut(),
            )
            .map_err(|e| as_sm_err(e, OP))?;
        let surf2_offset = offsets[1];

        let uv = Point2::new(at(x, 0, OP)?, at(x, 1, OP)?);
        let (sf, sduf, sdvf) = offset_evaluate_1st(k, solver.surface_mut(0)?, uv)?;

        // Let's try using the plane instead of the sphere equation
        // f0 = A*x + B*y + C*z + D
        // || A*du.x + B*du.y + C*du.z    A*dv.x + B*dv.y + C*dv.z
        if self.plane_adjusts {
            let mut norm1 = sduf.cross(sdvf);
            if norm1.length_squared() < EFF_ZERO_SQ {
                norm1 = offset_evaluate_normal(k, solver.surface_mut(0)?, uv)?;
            }
            let norm1 = norm1.unitize()?;

            let uv2 = Point2::new(
                at(x, surf2_offset, OP)?,
                at(x, plus(surf2_offset, 1, OP)?, OP)?,
            );
            let (sg, sdug, sdvg) = offset_evaluate_1st(k, solver.surface_mut(1)?, uv2)?;

            let mut norm2 = sdug.cross(sdvg);
            if norm2.length_squared() < EFF_ZERO_SQ {
                norm2 = offset_evaluate_normal(k, solver.surface_mut(1)?, uv2)?;
            }
            let norm2 = norm2.unitize()?;

            let plane_orig = (sf + sg) / 2.0;
            let mut plane_abc = norm1.cross(norm2);
            if plane_abc.dot(self.plane_abc) < 0.0 {
                plane_abc = -plane_abc;
            }
            self.plane_abc = plane_abc;
            self.plane_d = -self.plane_abc.dot(plane_orig);
        }

        put(f, 0, self.plane_abc.dot(sf) + self.plane_d, OP)?;

        if let Some(j) = jacobian {
            put_j(j, 0, 0, self.plane_abc.dot(sduf), OP)?;
            put_j(j, 0, 1, self.plane_abc.dot(sdvf), OP)?;
        }

        // Jacobian answer looks good now check our answer to see if we return
        // TRUE for rbFoundAnswer
        if found_answer {
            let scaled_tol = solver.solver.conversion_tol * (1.0 + sf.max_dimension());
            if at(f, 0, OP)?.abs() < scaled_tol {
                found = true;
            }
        }

        Ok(found)
    }
}

impl EvalNFunctions for GuessSphereEnfo<'_> {
    fn evaluate(
        &mut self,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        GuessSphereEnfo::evaluate(self, x, f, jacobian)
    }
}

/// `SmLocalSolveNd(sEvalFun, &sIntervals, &sPeriodicities)` set up as both plane
/// solves do: desired accuracy `SM_EFF_ZERO_SQ`, at most 8 total boundary hits, 30
/// iterations.
fn plane_local_solver<'a, E: EvalNFunctions + ?Sized>(
    eval: &'a mut E,
    intervals: &'a ExtentNd,
    periodicities: &'a [bool],
) -> LocalSolveNd<'a, E> {
    let mut ls = LocalSolveNd::new(eval, Some(intervals), Some(periodicities));
    ls.set_desired_accuracy(EFF_ZERO_SQ);
    ls.set_boundary_handler(BoundaryHandler::TotalBoundaryHits, 8);
    ls.set_maximum_iterations(30);
    ls
}

/// The solver intervals of both plane solves: `GetJacobianSize()` intervals, the first
/// four the two UV domains.
fn plane_intervals(size: usize, d1: &Extent2d, d2: &Extent2d) -> Result<ExtentNd> {
    let mut ivls = ExtentNd::new(size);
    let values = [
        Extent1d::from_min_max(d1.min().x, d1.max().x),
        Extent1d::from_min_max(d1.min().y, d1.max().y),
        Extent1d::from_min_max(d2.min().x, d2.max().x),
        Extent1d::from_min_max(d2.min().y, d2.max().y),
    ];
    for (i, v) in values.into_iter().enumerate() {
        *interval_at(&mut ivls, i, OP)? = v;
    }
    Ok(ivls)
}

/// The UV points (and user doubles) of a found plane solution.
fn store_plane_solution(
    t: &mut TsectPnt,
    sol: &[f64],
    surf1_index: usize,
    surf2_index: usize,
    op: &'static str,
) -> Result<()> {
    *t.uv_pos_mut(SrfIndex::First) = Point2::new(
        at(sol, surf1_index, op)?,
        at(sol, plus(surf1_index, 1, op)?, op)?,
    );
    *t.uv_pos_mut(SrfIndex::Second) = Point2::new(
        at(sol, surf2_index, op)?,
        at(sol, plus(surf2_index, 1, op)?, op)?,
    );
    for i in 4..sol.len() {
        let slot = t
            .user_doubles
            .get_mut(i - 4)
            .ok_or_else(|| SolidError::invalid_input(op, "m_adUserDoubles index out of range"))?;
        *slot = at(sol, i, op)?;
    }
    Ok(())
}

/// `SmConstantRadiusAssistedFS::IsKindOf`: `SmConstantRadiusAssistedFS_TYPE` or a type
/// a constant-radius solver is.
#[must_use]
pub const fn constant_radius_assisted_is_kind_of(t: i64) -> bool {
    t == CONSTANT_RADIUS_ASSISTED_FS_TYPE || constant_radius_is_kind_of(t)
}

impl ConstantRadiusAssistedFs {
    /// `SmConstantRadiusAssistedFS::GuessPointOnPlaneSolve(crPlaneOrig, crPlaneNormal,
    /// crUVDomain1, crUVDomain2, rUV1, rUV2, rbFoundSolution, rTsectPnt)`: solves the
    /// constant-radius equations plus the plane `crPlaneNormal . P = crPlaneNormal .
    /// crPlaneOrig` for the first offset surface's point from `(rUV1, rUV2)` inside the
    /// two domains, then again with the plane adjusting to the solution when that
    /// fails. Returns `rbFoundSolution`; when found, the UV points (and user doubles) of
    /// `point` (`rTsectPnt`) are set, the rest of it is kept. `GetJacobianSize` is
    /// `SmConstantRadiusFS`'s, which every solver derived from this class inherits. The
    /// solver's offsets keep the base extensions the evaluations make, as upstream's
    /// `const` evaluators store them on `*this`.
    ///
    /// # Errors
    ///
    /// Those of the local solves ([`SolidError::Unported`] from an evaluation);
    /// [`SolidError::InvalidInput`] for a missing surface.
    #[allow(clippy::too_many_arguments)]
    pub fn guess_point_on_plane_solve(
        &mut self,
        k: &Kernel,
        plane_orig: Point3,
        plane_normal: Vec3,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        uv1: Point2,
        uv2: Point2,
        point: &mut TsectPnt,
    ) -> Result<bool> {
        // Now Set up Solver
        let jacobian_size = ConstantRadiusAssistedFs::jacobian_size(self);
        let intervals = plane_intervals(jacobian_size, uv_domain1, uv_domain2)?;
        let periodicities = vec![false; 4];
        let guess_t = vec![uv1.x, uv1.y, uv2.x, uv2.y];

        let surf1_index = 0; // UV values of Surface1
        let surf2_index = 2; // UV values of Surface2

        let plane_d = -plane_orig.dot(plane_normal);
        let approx_tol_3d = self.solver.approx_tol_3d;
        let mut eval = GuessSphereEnfo::new(k, plane_normal, plane_d, self);
        let mut ls = plane_local_solver(&mut eval, &intervals, &periodicities);

        // Solve it
        let mut sol = ls.solve_it(&guess_t, approx_tol_3d)?;

        // Try it again and allow the plane to adjust as convergance happens
        if !sol.found {
            ls.evaluator().set_plane_adjusts(true);
            sol = ls.solve_it(&guess_t, approx_tol_3d)?;
        }

        if sol.found {
            store_plane_solution(point, &sol.x, surf1_index, surf2_index, OP_GUESS)?;
        }
        Ok(sol.found)
    }
}

/// `SmConstantRadiusAssistedFS::PointOnPlaneSolve(crPlaneOrig, crPlaneNormal,
/// crUVDomain1, crUVDomain2, rUV1, rUV2, rbFoundSolution, rTsectPnt)` on `*this` =
/// `solver`, an `SmConstantRadiusAssistedFS` or a class derived from it that inherits
/// the method (`SmEiffelTowerFS`, `SmSecantConstantRadiusFS`): its virtual
/// `GetJacobianSize`, `LoadInitialValues` and (through the `SmFilletSphereSolveENFO`)
/// `LoadJacobian` dispatch on the solver's class. Loads the initial values from `rUV1`
/// on rail 0 (`rUV2` is not used), solves the solver's equations on the plane through
/// `crPlaneOrig` normal to `crPlaneNormal` (again with the plane adjusting when that
/// fails) and, when found, stores both UV points, the surface points, derivatives and
/// unit normals and the first surface point as the curve point in `point`
/// (`rTsectPnt`; the rest of it is kept). Returns `rbFoundSolution`.
///
/// `crSurface1` of `LoadInitialValues` is `*GetSurface(0)`: it runs on a copy (the
/// solver is borrowed mutably meanwhile) whose base extension is handed back to the
/// solver's rail 0 offset afterwards, as upstream evaluates the solver's own offset.
/// `brep` is the B-rep of the solver's edge uses (`None` without).
///
/// # Errors
///
/// Those of the solver's `LoadInitialValues` and of the plane solves
/// (`SmFilletSphereSolveENFO::Evaluate`, unit `blend.fillet_solver_p1`); `SM_ERR` for a
/// zero normal at the solution; [`SolidError::InvalidInput`] for a missing surface.
#[allow(clippy::too_many_arguments)]
pub fn point_on_plane_solve(
    solver: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: Option<&mut Brep>,
    plane_orig: Point3,
    plane_normal: Vec3,
    uv_domain1: &Extent2d,
    uv_domain2: &Extent2d,
    uv1: Point2,
    _uv2: Point2,
    point: &mut TsectPnt,
) -> Result<bool> {
    const OP: &str = OP_PLANE;
    // Now Set up Solver
    let jacobian_size = solver.jacobian_size()?;
    let mut intervals = plane_intervals(jacobian_size, uv_domain1, uv_domain2)?;
    let mut periodicities = vec![false; 2];
    // Not upstream (#15767): the ball's section solve wraps a closed base across its seam (the
    // second surface's in `LoadInitialValues`)
    if solver.solver().seam_domain == SeamDomain::Wrapped {
        let base = rail_offset(solver.solver(), 0)?.base_surface().clone();
        wrap_closed_directions(k, &base, &mut intervals, &mut periodicities, 0)?;
    }
    let mut guess_t = vec![uv1.x, uv1.y];

    let mut surface1 = rail_offset(solver.solver(), 0)?.clone();
    let domain_before = surface1.surface.natural_uv_domain_with_nurb(k)?;
    let surf1_index = 0; // UV values of Surface1
    let rail_index = 0;

    // Load the initial values
    // given current inputs - place a good guess for upcoming solve in sGuessT
    let init = solver.load_initial_values(
        k,
        brep,
        true,
        rail_index,
        &mut surface1,
        surf1_index,
        &mut intervals,
        &mut periodicities,
        &mut guess_t,
    );
    // (upstream's crSurface1 is the solver's own offset: it keeps the extension the
    // evaluations of crSurface1 made, unless the solver's own offset was extended
    // later in the call, as by the custom solvers' GuessPointOnPlaneSolve)
    let own = &mut rail_offset_mut(solver.solver_mut(), 0)?.surface;
    if own.natural_uv_domain_with_nurb(k)? == domain_before {
        own.take_extension_of(&surface1.surface);
    }
    let init = init?;
    let surf2_index = init.map_or(0, |v| v.surface2_index);

    // get plane equation for given PlanePt and PlaneNormal
    let plane_d = -plane_orig.dot(plane_normal);

    // Solve equations with NewtonRaphson iteration (and again with the plane
    // adjusting)
    let sol = fillet_sphere_solve(
        k,
        solver,
        plane_normal,
        plane_d,
        &intervals,
        &periodicities,
        &guess_t,
    )?;

    // when a solution point was found
    if !sol.found {
        return Ok(false);
    }
    store_plane_solution(point, &sol.x, surf1_index, surf2_index, OP)?;

    // for both surfaces - get and store solution point surface values
    for (rail, srf) in [(0, SrfIndex::First), (1, SrfIndex::Second)] {
        // get and store the surface point values
        let uv = point.uv_pos(srf);
        let s = rail_offset_mut(solver.solver_mut(), rail)?;
        let (p, du, dv) = offset_evaluate_1st(k, s, uv)?;
        *point.srf_pos_mut(srf) = p;
        *point.srf_du_mut(srf) = du;
        *point.srf_dv_mut(srf) = dv;

        // Store a unitized surface normal.
        let mut norm = du.cross(dv);
        if norm.length_squared() < EFF_ZERO_SQ {
            norm = offset_evaluate_normal(k, rail_offset_mut(solver.solver_mut(), rail)?, uv)?;
            if norm.length_squared() < EFF_ZERO_SQ {
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::OffsetNormalVanishes {
                        side: rail,
                        u: uv.x,
                        v: uv.y,
                    },
                ));
            }
        }
        // (the Unitize status is ignored: the normal is not zero here)
        let norm = norm.unitize_or_z();
        // SrfNorm(lSrf) is the [2][2] entry of the evaluation matrix
        // (SmSurfaceIntersector.h:224)
        point.srf_eval_matrix_mut(srf)[2][2] = norm;
    }

    // Now compute the point and vectors for the 3D curve
    // Point is average of surface points
    *point.crv_pos_mut() = point.srf_pos(SrfIndex::First);
    Ok(true)
}

/// `GetSurface(rail)` of the solver base.
fn rail_offset(s: &FilletSolver, rail: usize) -> Result<&OffsetSurface> {
    s.surface(rail)?
        .map(|slot| &slot.surface)
        .ok_or_else(|| SolidError::invalid_input(OP_PLANE, "no offset surface"))
}

/// `GetSurface(rail)` of the solver base, for evaluation.
fn rail_offset_mut(s: &mut FilletSolver, rail: usize) -> Result<&mut OffsetSurface> {
    s.surface_mut(rail)?
        .map(|slot| &mut slot.surface)
        .ok_or_else(|| SolidError::invalid_input(OP_PLANE, "no offset surface"))
}

/// The `SmFilletSphereSolveENFO` as the equation set of an `SmLocalSolveNd`.
struct SphereEquations<'a>(&'a Kernel, FilletSphereSolveEnfo<'a>);

impl EvalNFunctions for SphereEquations<'_> {
    fn evaluate(
        &mut self,
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        self.1.evaluate(self.0, x, f, jacobian)
    }
}

/// `SmFilletSphereSolveENFO sEvalFun(crPlaneNormal, dPlaneD, *this)` solved by the
/// plane local solver at `m_dThisApproxTol3d`, again with `SetPlaneAdjusts(TRUE)` when
/// not found.
///
/// # Errors
///
/// Those of the local solves (`SmFilletSphereSolveENFO::Evaluate`, unit
/// `blend.fillet_solver_p1`).
fn fillet_sphere_solve(
    k: &Kernel,
    solver: &mut dyn FilletSolverOps,
    plane_normal: Vec3,
    plane_d: f64,
    intervals: &ExtentNd,
    periodicities: &[bool],
    guess_t: &[f64],
) -> Result<NdSolution> {
    let approx_tol_3d = solver.solver().approx_tol_3d;
    // (the constructor's "sphere centre and radius" are the plane normal and D)
    let mut eval = SphereEquations(k, FilletSphereSolveEnfo::new(plane_normal, plane_d, solver));
    let mut ls = plane_local_solver(&mut eval, intervals, periodicities);

    // Solve equations with NewtonRaphson iteration
    let mut sol = ls.solve_it(guess_t, approx_tol_3d)?;

    // Try it again and allow the plane to adjust as convergance happens
    if !sol.found {
        ls.evaluator().1.set_plane_adjusts(true);
        sol = ls.solve_it(guess_t, approx_tol_3d)?;
    }
    Ok(sol)
}

// ---- SmConstantDistanceFS constructor -------------------------------------------------------

impl ConstantDistanceFs {
    /// `SmConstantDistanceFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance, dDistance, pEdgeuse)`: the edge use and its radial, offset
    /// orientations from the binormals at the middle of the edge, and offset surfaces of
    /// both faces by `dDistance * sqrt(2) / 2` (extension allowed). For faces tangent at
    /// the middle of the edge upstream signals `SM_ERR` and returns a solver without edge
    /// uses or surfaces (orientations as far as computed): so does this. The
    /// constructor's fillet geometry is stored in `pseudo` for solver `id` and, unless
    /// the faces are tangent, receives copies of the offsets (`FinishConstruction`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an edge use without radial, edge, face use or
    /// face surface (upstream dereferences `NULL`); those of [`OffsetSurface::new`],
    /// [`FilletSolver::new_in`] and [`FilletSolver::finish_construction`];
    /// [`SolidError::Unported`] from `SmEdgeuse::EvaluateBinormal`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_edgeuse(
        k: &Kernel,
        brep: &mut Brep,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
        distance: f64,
        edgeuse: EdgeuseId,
    ) -> Result<Self> {
        const OP: &str = OP_CD_CTOR;
        let mut solver = FilletSolver::new_in(
            k,
            pseudo,
            id,
            approx_tol_3d,
            ang_tol_rad,
            tangency_tolerance,
        )?;
        solver.edgeuses = [Some(edgeuse), edgeuse::radial(brep, edgeuse)?];

        // Create offset surfaces of appropriate radius in appropriate
        // direction.  For now assume that the orientations at the center of the
        // edge work for the rest of the edge.
        if k.fixes.fillet_knife_edge_rounds {
            // (fork b7ec55b) offset each surface to the side of it the other face lies
            // on (sm_SectorSides), a cusp's faces too
            let mut cd = Self { solver, distance };
            let radial = cd.solver.edgeuses[1];
            let Some(sides) =
                super::p1::sector_sides(k, brep, [Some(edgeuse), radial], cd.distance, OP)?
            else {
                // Smooth, or no sector: can't fillet this.
                cd.solver.edgeuses = [None, None];
                // (SE(SM_ERR): only signalled)
                return Ok(cd);
            };
            cd.solver.orientations = sides;
            let eu1 =
                radial.ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial"))?;
            return cd.finish_offsets(k, brep, pseudo, edgeuse, eu1, OP);
        }
        let fr = edgeuse_frame(k, brep, edgeuse, OP)?;
        let mut cd = Self { solver, distance };

        cd.solver.orientations = [1.0, 1.0];
        let dot1 = fr.bin_vec2.dot(fr.faceuse_normal);
        if dot1.abs() < EFF_ZERO_SQRT {
            cd.solver.edgeuses = [None, None];
            // (SE(SM_ERR): only signalled)
            return Ok(cd);
        }
        if dot1 < 0.0 {
            cd.solver.orientations[0] = -1.0;
        }
        let dot2 = fr.bin_vec.dot(fr.faceuse_normal2);
        if dot2.abs() < EFF_ZERO_SQRT {
            cd.solver.edgeuses = [None, None];
            // (SE(SM_ERR): only signalled)
            return Ok(cd);
        }
        if dot2 < 0.0 {
            cd.solver.orientations[1] = -1.0;
        }

        let eu1 = fr
            .radial
            .ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial"))?;
        cd.finish_offsets(k, brep, pseudo, edgeuse, eu1, OP)
    }

    /// The tail of [`ConstantDistanceFs::from_edgeuse`] once the orientations are set:
    /// offset surfaces of both faces by `dDistance * sqrt(2) / 2` (extension allowed),
    /// then `FinishConstruction`.
    fn finish_offsets(
        mut self,
        k: &Kernel,
        brep: &Brep,
        pseudo: &mut FilletBrep,
        edgeuse: EdgeuseId,
        eu1: EdgeuseId,
        op: &'static str,
    ) -> Result<Self> {
        let s0 = face_base(brep, edgeuse, op)?;
        let s1 = face_base(brep, eu1, op)?;
        let approx_radius = self.distance * 2.0_f64.sqrt() / 2.0;
        let [o0, o1] = self.solver.orientations;
        self.solver.surfaces = rail_slots(
            extending_offset(k, approx_radius * o0, s0)?,
            extending_offset(k, approx_radius * o1, s1)?,
        );

        self.solver.finish_construction(k, pseudo)?; // Take care of other things in the base class.
        Ok(self)
    }
}

// ---- SmVariableRadiusFS -----------------------------------------------------------------------

/// `if (m_pOriginal->GetDegree() > 1)`: `SE(m_pOriginal->Length(m_vLawInterval,
/// dThisApproxTol3d * 10, dEdgeArcLength))` (a failure leaves `0.0`) and
/// `rFilletLaw.SetEdgeArcLength(dEdgeArcLength)`.
///
/// Not upstream (T-5031): the law is then taken to run along the curve's arc length
/// ([`FilletLaw::along_arc_length`]), so a law linear from one radius to another is linear
/// along the edge's length on every curve, not only where its parameter runs with its length
/// (a line, which keeps the law as it is). A law of one radius (a linear law with equal ends,
/// a B-spline law whose control radii are one) reads the same everywhere and is kept. Only an
/// edge's law is taken so (`reverse` its orientation); a law over a centre curve (`None`, a
/// corner's) keeps the curve's parameter.
fn set_law_arc_length(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    approx_tol_3d: f64,
    law: &mut FilletLaw,
    reverse: Option<bool>,
) -> Result<()> {
    if curve.degree()? > 1 {
        let accuracy = approx_tol_3d * 10.0;
        let edge_arc_length = ignored(curve.length(k, interval, accuracy))?.unwrap_or(0.0);
        law.edge_arc_length = edge_arc_length;
    }
    let constant = match &law.kind {
        FilletLawKind::Linear {
            start_radius,
            end_radius,
        } => start_radius == end_radius,
        FilletLawKind::BSpline { law_curve, .. } => law_curve
            .control_points()
            .ok()
            .and_then(|cps| {
                cps.first().map(|first| {
                    cps.iter()
                        .all(|c| c.x == first.x && c.w.to_bits() == first.w.to_bits())
                })
            })
            .unwrap_or(false),
        FilletLawKind::Base => true,
    };
    // (a law read off the edge is one of the edge's own parameter already)
    if let (false, Some(reverse)) = (constant || law.measured, reverse) {
        if let Some(along) = law.along_arc_length(k, curve, interval, reverse, LAW_RUN_ON)? {
            *law = along;
        }
    }
    Ok(())
}

/// How far past each end of its edge, as a share of the edge's interval, the law of
/// [`set_law_arc_length`] follows the curve's continuation: as far as the trace's run-on
/// reaches (the solver's extension factor, at most a half).
const LAW_RUN_ON: f64 = 0.5;

/// The number of spans [`VariableRadiusFs::cap_run_on`] measures the edge's turn over.
const TURN_SPANS: usize = 64;

/// The turn (radians) above which [`VariableRadiusFs::cap_run_on`] takes an edge as curved.
const TURN_TOL: f64 = 1.0e-9;

/// How much of the way to a radius of 0 a falling law runs on past a curved edge's end
/// before the trace stops that extension.
const LAW_RUN_ON_SHARE: f64 = 0.9;

impl VariableRadiusFs {
    /// Pure read-only evaluation of `self.law` at `tsect`'s edge parameter (`user_doubles[0]`),
    /// without mutating the solver's offset surfaces. Applies only to edge-based variable
    /// fillets (`from_edgeuse`); corner solvers constructed `from_surfaces` (no edgeuses)
    /// return `Ok(None)` so corner transitions keep their full extension.
    ///
    /// # Errors
    ///
    /// Cancellation or evaluation errors from `self.law`.
    pub fn law_radius_at(&mut self, tsect: &TsectPnt) -> Result<Option<f64>> {
        if self
            .curve_based
            .solver
            .edgeuses
            .first()
            .copied()
            .flatten()
            .is_none()
        {
            return Ok(None);
        }
        let Some(&t) = tsect.user_doubles.first() else {
            return Ok(None);
        };
        let [radius, _, _] = self
            .law
            .evaluate(t, &self.law_interval, self.law_orientation)?;
        Ok(Some(radius))
    }

    /// Minimum positive radius allowed on a curved-support extension at `tsect`: when `tsect`
    /// lies past an end of `law_interval` where the law falls outward, holds that end to a
    /// tenth of its end radius (`(1 - LAW_RUN_ON_SHARE) * r_end`) without shrinking the
    /// opposite end's run-on. Applies only to edge-based variable fillets (`from_edgeuse`).
    ///
    /// # Errors
    ///
    /// Cancellation or unported errors from `self.law`.
    pub fn extension_radius_floor(&mut self, tsect: &TsectPnt) -> Result<Option<f64>> {
        if self
            .curve_based
            .solver
            .edgeuses
            .first()
            .copied()
            .flatten()
            .is_none()
        {
            return Ok(None);
        }
        let Some(&t) = tsect.user_doubles.first() else {
            return Ok(None);
        };
        let ivl = self.law_interval;
        let (t_end, outward) = if t < ivl.min() {
            (ivl.min(), -1.0)
        } else if t > ivl.max() {
            (ivl.max(), 1.0)
        } else {
            return Ok(None);
        };
        let [r_end, slope, _] = match self.law.evaluate(t_end, &ivl, self.law_orientation) {
            Ok(values) => values,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let tol = self.curve_based.solver.approx_tol_3d;
        if slope * outward < 0.0 && r_end > tol {
            Ok(Some(((1.0 - LAW_RUN_ON_SHARE) * r_end).max(tol)))
        } else {
            Ok(None)
        }
    }

    /// Not upstream: caps how far the trace's base surface domains run on past their own
    /// (the solver's extension factor, upstream's 0.5 of each domain's size) where a variable
    /// round would run on past what it can use.
    ///
    /// The run-on past the edge's ends reads the law continued past them
    /// ([`FilletLaw::evaluate`]), and its stations' law parameters are their feet on the edge's
    /// curve continued past its ends. Upstream's half of the face's size is no measure of
    /// either, and on a curved edge it can run the trace onto itself: the rim of a half
    /// cylinder, a half turn, takes a quarter turn of run-on at each end, so the two run-ons
    /// meet behind the cylinder, where a point's foot on the continued edge is either one's, and
    /// a law that grows along the rim reads two radii there (1 and about 3 for a round of 1 to
    /// 2): the trace's sections across that seam are not one round's, and the solve between
    /// them fails (`CrossSectionPointNotFound`, "Fillet Surface Computation Failure"). So for
    /// an edge whose tangent turns through `theta` (less than a full turn) the factor is at
    /// most a quarter of the turn left, `2 pi - theta`, over `theta`: the share of the edge
    /// that turns half of the way to where its two continuations meet (an arc's own
    /// continuation turns on as it does, and a run-on of `(2 pi - theta) / 2` at each end
    /// closes the circle). The turn is the sum of the angles between its tangents at
    /// [`TURN_SPANS`] + 1 points evenly spaced in its parameter, each taken as the atan2 of
    /// its sine and cosine, so a straight edge in any direction turns by a rounding.
    ///
    /// On such a curved edge a law that falls toward an end runs on past it, along the
    /// curve, toward a radius of 0, where the balls shrink to nothing and the trace's
    /// sections fail (the rim's round of 0.5 to 3, run on a quarter turn past its 0.5 end,
    /// reaches 0.025 and fails; held to a tenth of the end's radius it builds, to the
    /// rolling ball's volume). So there the factor is also at most the share of the edge's
    /// parameter that takes the law from its radius `r` at that end to a tenth of it
    /// ([`LAW_RUN_ON_SHARE`] `r / |r'|`, `r'` the law's slope in the edge's parameter). A
    /// straight edge keeps its run-on whatever its law: there the run-on past a falling end
    /// runs to a radius of 0 and below and the round builds whatever its continuation does
    /// out there, which the end faces trim away, as before (a steep law, 2 to 50, builds so).
    ///
    /// A closed edge (its ends one point) keeps the factor: its faces run on round it as
    /// periodic ones.
    ///
    /// Across the edge the trace's reach is the session's (`extend_trace_to_its_rails`,
    /// which takes the larger of it and the factor's), so a round wider than its faces is
    /// still traced to its rails.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] and a cancellation from the edge curve's or the law's
    /// evaluation (a failed evaluation otherwise caps nothing).
    pub fn cap_run_on(&mut self, k: &Kernel) -> Result<()> {
        let ivl = self.law_interval;
        let length = ivl.max() - ivl.min();
        if !(length > 0.0 && length.is_finite()) {
            return Ok(());
        }
        let Some(curve) = self.curve_based.original.as_ref() else {
            return Ok(());
        };
        let tol = self.curve_based.solver.approx_tol_3d;
        // a closed edge (a whole rim) runs on as its periodic faces do: nothing to cap
        let ends = (
            curve.evaluate_point(k, ivl.min()),
            curve.evaluate_point(k, ivl.max()),
        );
        match ends {
            (Ok(a), Ok(b)) if a.distance(b) > tol => {}
            (Err(e), _) | (_, Err(e)) if e.is_unported_or_cancelled() => return Err(e),
            _ => return Ok(()),
        }
        let mut factor = self.curve_based.solver.extension_factor();
        // the edge's turn
        {
            let mut turn = 0.0;
            let mut last: Option<Vec3> = None;
            for i in 0..=TURN_SPANS {
                let t = ivl.evaluate(i as f64 / TURN_SPANS as f64);
                let derivs = match curve.evaluate(k, t, 1, true, true) {
                    Ok(derivs) => derivs,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    // a curve with no evaluation of its own (a composite) is not measured
                    Err(_) => {
                        turn = f64::NAN;
                        break;
                    }
                };
                let Some(tangent) = derivs.get(1).and_then(|d| d.unitize().ok()) else {
                    continue;
                };
                if let Some(prev) = last {
                    // (the angle by its sine and cosine: acos of a dot a rounding under 1
                    // reads a straight edge as turning by 1e-8 a span)
                    turn += det::atan2(prev.cross(tangent).length(), prev.dot(tangent));
                }
                last = Some(tangent);
            }
            let left = 2.0 * PI - turn;
            if turn > 0.0 && left > 0.0 {
                let room = left / (4.0 * turn);
                if room < factor {
                    factor = room;
                }
            }
            // a turning edge's law: from each end where it falls outward, as far as a tenth
            // of the end's radius ([`RunOn::PerEnd`] stops each end in the trace instead)
            if turn > TURN_TOL && self.law.run_on == RunOn::Held {
                for (t, outward) in [(ivl.min(), -1.0), (ivl.max(), 1.0)] {
                    let [r, slope, _] = match self.law.evaluate(t, &ivl, self.law_orientation) {
                        Ok(values) => values,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        // a law with no value there caps nothing
                        Err(_) => continue,
                    };
                    if slope * outward < 0.0 && r.abs() > tol {
                        let room = LAW_RUN_ON_SHARE * r.abs() / slope.abs() / length;
                        if room < factor {
                            factor = room;
                        }
                    }
                }
            }
        }
        self.curve_based.solver.set_extension_factor(factor);
        Ok(())
    }

    /// `SmVariableRadiusFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance, dDistance, pEdgeuse, rFilletLaw, bLawOrientation)`: the edge
    /// use and its radial, the edge curve as original curve and its interval as law
    /// interval (with the law's edge arc length for a curved edge), the offset
    /// orientations from the binormals at the middle of the edge and offset surfaces of
    /// both faces by the law's radius at the middle of the interval (extension
    /// allowed). For faces tangent at the middle of the edge upstream returns a solver
    /// without edge uses or surfaces (signalling `SM_ERR` only for the second test): so
    /// does this. `dDistance` is not used. The constructor's fillet geometry is stored
    /// in `pseudo` for solver `id` and, unless the faces are tangent, receives copies of
    /// the offsets (`FinishConstruction`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an edge use without radial, edge, curve, face
    /// use or face surface (upstream dereferences `NULL`); [`SolidError::Unported`] from
    /// `SmEdgeuse::EvaluateBinormal`; those of the law evaluation, [`OffsetSurface::new`],
    /// [`CurveBasedFs::new_in`] and [`FilletSolver::finish_construction`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_edgeuse(
        k: &Kernel,
        brep: &mut Brep,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
        _distance: f64,
        edgeuse: EdgeuseId,
        mut law: FilletLaw,
        law_orientation: bool,
    ) -> Result<Self> {
        const OP: &str = OP_VR_CTOR;
        let mut curve_based = CurveBasedFs::new_in(
            k,
            pseudo,
            id,
            approx_tol_3d,
            ang_tol_rad,
            tangency_tolerance,
        )?;
        curve_based.solver.edgeuses = [Some(edgeuse), edgeuse::radial(brep, edgeuse)?];
        let e = edgeuse::edge(brep, edgeuse)?
            .ok_or_else(|| SolidError::invalid_input(OP, "edge use without edge"))?;
        let law_interval = edge::interval(brep, e)?;
        let original = brep
            .edge(e)?
            .curve
            .clone()
            .ok_or_else(|| SolidError::invalid_input(OP, "edge without curve"))?;
        set_law_arc_length(
            k,
            &original,
            &law_interval,
            approx_tol_3d,
            &mut law,
            Some(law_orientation),
        )?;
        curve_based.original = Some(original);

        if k.fixes.fillet_knife_edge_rounds {
            // (fork b7ec55b) the law's radius at the middle first, then each surface
            // offset to the side of it the other face lies on (sm_SectorSides), a cusp's
            // faces too
            let mut vr = Self {
                curve_based,
                law,
                law_orientation,
                law_interval,
            };
            // (SE: a failed law evaluation leaves the radius undefined; only Unported
            // propagates)
            let values = ignored(vr.law.evaluate(
                vr.law_interval.evaluate(0.5),
                &vr.law_interval,
                vr.law_orientation,
            ))?
            .ok_or_else(|| SolidError::invalid_input(OP, "undefined fillet law radius"))?;
            let [approx_radius, _, _] = values;
            let radial = vr.curve_based.solver.edgeuses[1];
            let Some(sides) =
                super::p1::sector_sides(k, brep, [Some(edgeuse), radial], approx_radius.abs(), OP)?
            else {
                // Smooth, or no sector: can't fillet this.
                vr.curve_based.solver.edgeuses = [None, None];
                // (SE(SM_ERR): only signalled)
                return Ok(vr);
            };
            vr.curve_based.solver.orientations = sides;
            let eu1 =
                radial.ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial"))?;
            return vr.finish_offsets(k, brep, pseudo, edgeuse, eu1, approx_radius, OP);
        }
        let fr = edgeuse_frame(k, brep, edgeuse, OP)?;
        let mut vr = Self {
            curve_based,
            law,
            law_orientation,
            law_interval,
        };

        vr.curve_based.solver.orientations = [1.0, 1.0];
        let dot1 = fr.bin_vec2.dot(fr.faceuse_normal);
        if dot1.abs() < EFF_ZERO_SQRT {
            vr.curve_based.solver.edgeuses = [None, None];
            return Ok(vr);
        }
        if dot1 < 0.0 {
            vr.curve_based.solver.orientations[0] = -1.0;
        }
        let dot2 = fr.bin_vec.dot(fr.faceuse_normal2);
        if dot2.abs() < EFF_ZERO_SQRT {
            vr.curve_based.solver.edgeuses = [None, None];
            // (SE(SM_ERR): only signalled)
            return Ok(vr);
        }
        if dot2 < 0.0 {
            vr.curve_based.solver.orientations[1] = -1.0;
        }

        // (SE: a failed law evaluation leaves the radius undefined; only Unported
        // propagates)
        let values = ignored(vr.law.evaluate(
            vr.law_interval.evaluate(0.5),
            &vr.law_interval,
            vr.law_orientation,
        ))?
        .ok_or_else(|| SolidError::invalid_input(OP, "undefined fillet law radius"))?;
        let [approx_radius, _, _] = values;
        let eu1 = fr
            .radial
            .ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial"))?;
        vr.finish_offsets(k, brep, pseudo, edgeuse, eu1, approx_radius, OP)
    }

    /// The tail of [`VariableRadiusFs::from_edgeuse`] once the orientations and the
    /// law's radius at the middle are known: offset surfaces of both faces by that radius
    /// (extension allowed), then `FinishConstruction`.
    #[allow(clippy::too_many_arguments)]
    fn finish_offsets(
        mut self,
        k: &Kernel,
        brep: &Brep,
        pseudo: &mut FilletBrep,
        edgeuse: EdgeuseId,
        eu1: EdgeuseId,
        approx_radius: f64,
        op: &'static str,
    ) -> Result<Self> {
        let s0 = face_base(brep, edgeuse, op)?;
        let s1 = face_base(brep, eu1, op)?;
        let [o0, o1] = self.curve_based.solver.orientations;
        self.curve_based.solver.surfaces = rail_slots(
            extending_offset(k, approx_radius * o0, s0)?,
            extending_offset(k, approx_radius * o1, s1)?,
        );

        self.curve_based.solver.finish_construction(k, pseudo)?; // Take care of other things in the base class.
        Ok(self)
    }

    /// `SmVariableRadiusFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance, pSurface, pSurface2, dOffsetOrientation, dOffsetOrientation2,
    /// pCenterCurve, rFilletLaw, bLawOrientation)`: no edge uses, the centre curve as
    /// original curve and its natural interval as law interval (with the law's edge arc
    /// length for a curved centre), the given orientations and offset surfaces of both
    /// surfaces by the law's radius at the middle of the interval (extension allowed).
    /// The constructor's fillet geometry is stored in `pseudo` for solver `id`; this
    /// constructor does not call `FinishConstruction` upstream, so that geometry keeps
    /// no offsets.
    ///
    /// # Errors
    ///
    /// Those of the law evaluation, [`OffsetSurface::new`] and [`CurveBasedFs::new_in`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_surfaces(
        k: &Kernel,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
        surfaces: [(Surface, SurfaceId); 2],
        orientations: [f64; 2],
        center_curve: Curve,
        mut law: FilletLaw,
        law_orientation: bool,
    ) -> Result<Self> {
        const OP: &str = OP_VR_CTOR;
        let mut curve_based = CurveBasedFs::new_in(
            k,
            pseudo,
            id,
            approx_tol_3d,
            ang_tol_rad,
            tangency_tolerance,
        )?;
        curve_based.solver.edgeuses = [None, None];
        let law_interval = center_curve.natural_interval();
        // (a law over a centre curve, a corner's, keeps its parameter)
        set_law_arc_length(
            k,
            &center_curve,
            &law_interval,
            approx_tol_3d,
            &mut law,
            None,
        )?;
        curve_based.original = Some(center_curve);
        curve_based.solver.orientations = orientations;

        // (SE: a failed law evaluation leaves the radius undefined; only Unported
        // propagates)
        let values =
            ignored(law.evaluate(law_interval.evaluate(0.5), &law_interval, law_orientation))?
                .ok_or_else(|| SolidError::invalid_input(OP, "undefined fillet law radius"))?;
        let [approx_radius, _, _] = values;
        let [o0, o1] = orientations;
        let [s0, s1] = surfaces;
        curve_based.solver.surfaces = rail_slots(
            extending_offset(k, approx_radius * o0, s0)?,
            extending_offset(k, approx_radius * o1, s1)?,
        );
        // (no FinishConstruction() here upstream: the fillet geometry keeps no offsets)
        Ok(Self {
            curve_based,
            law,
            law_orientation,
            law_interval,
        })
    }

    /// `SmVariableRadiusFS::IsKindOf`: its own type or a type a curve-based solver is.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == Self::TYPE || t == CURVE_BASED_FS_TYPE || FilletSolver::is_kind_of(t)
    }

    /// `SmVariableRadiusFS::ReCalcFilletGeom(bIsAnalyticFillet, pOptMarchDir,
    /// pOptRefCurve)`: clears the extension flags; collects the intersection points of
    /// the rail ends of the solver's first fillet geometry (in `pseudo`, the pseudo
    /// B-rep the geometry lives in), skipping unprocessed, mate and
    /// rail-x-extended-edge-use vertices, sorted by their projection on the reference
    /// curve (points within `SM_EFF_ZERO_SQRT` of the curve's length of one already
    /// taken are dropped); then traces the law intersection of the two offsets over
    /// their extended domains through those points (`SmFilletIntersector::
    /// DoLawIntersection`), which updates the points in place, and fails when a point
    /// after the first has a negative curve parameter. `bIsAnalyticFillet` and
    /// `pOptMarchDir` are unused upstream.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without reference curve, rail or original curve; `SM_ERR`
    /// for a rail without exactly two edge uses, a projection without exactly one
    /// solution or a point with a negative curve parameter; those of the projection,
    /// `SetupOffsetExtension` and the law intersection (its overrides through this
    /// solver);
    /// [`SolidError::InvalidInput`] for a solver without fillet geometry or surfaces, or
    /// a rail edge use without vertex use or fillet vertex (upstream reads out of
    /// bounds or dereferences `NULL`).
    #[allow(clippy::too_many_lines)]
    pub fn re_calc_fillet_geom(
        &mut self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        _is_analytic_fillet: bool,
        _march_dir: Option<Vec3>,
        ref_curve: Option<&Curve>,
    ) -> Result<()> {
        const OP: &str = OP_VR_RECALC;
        self.curve_based.solver.extend_before = false;
        self.curve_based.solver.extend_after = false;

        // pCurve = pOptRefCurve; NER(pCurve); (m_vFilletGeoms[0] is read before, but
        // first dereferenced in the rail loop)
        let curve = ref_curve.ok_or_else(|| {
            Failure::new(
                OP,
                BlendFailure::FilletSetUpInvalid(FilletSetUp::ReferenceCurve),
            )
            .into_error()
        })?;
        let fillet_geom = *self
            .curve_based
            .solver
            .fillet_geoms
            .first()
            .ok_or_else(|| SolidError::invalid_input(OP, "solver without fillet geometry"))?;
        // (b3DTest is TRUE: the 2D test on the edge uses' UV trim curves is never taken)
        let b3d_test = true;

        let ivl = curve.natural_interval();
        // (the closed solver edge test is disabled upstream: `#if 0`)
        let is_closed_solver_edge = false;

        let tol = self.curve_based.solver.approx_tol_3d;
        let scale = ivl.length();

        // Sort the SmTsectPnt's of each rail-end, the rails should
        // go in the same 'direction' as the solver edge
        // (sTsectPnts holds pointers to the vertex uses' points: their ids here)
        let mut tsect_pnts: Vec<VertexuseId> = Vec::new();
        let mut proj_params: Vec<f64> = Vec::new();
        for i in 0..2 {
            // (m_vOtherRails1 / m_vOtherRails2 are not appended upstream)
            let all_rails = [pseudo.geom(fillet_geom)?.rail(i)];
            for rail in all_rails {
                let rail = rail.ok_or_else(|| {
                    SolidError::blend_solver(
                        OP,
                        SolverFailure::FilletGeomWithoutRail {
                            fillet_geom,
                            side: i,
                        },
                    )
                })?;
                let fil_eus = edge::edgeuses(pseudo.brep(), rail, None, None)?;
                if fil_eus.len() != 2 {
                    return Err(SolidError::blend_solver(
                        OP,
                        SolverFailure::RailEdgeUseCount {
                            fillet_geom,
                            side: i,
                            count: fil_eus.len(),
                        },
                    ));
                }
                for &eu in &fil_eus {
                    let vu = pseudo.brep().edgeuse(eu)?.vertexuse.ok_or_else(|| {
                        SolidError::invalid_input(OP, "rail edge use without vertex use")
                    })?;
                    let v = vertexuse::vertex(pseudo.brep(), vu)?.ok_or_else(|| {
                        SolidError::invalid_input(OP, "vertex use without vertex")
                    })?;
                    let fv = pseudo.fillet_vertex(v)?;
                    if fv.status == FilStatus::Unprocessed
                        || fv.vertex_type == FilletVertexType::Mate
                        || fv.vertex_type == FilletVertexType::RailXExtendedEdgeuse
                    {
                        continue;
                    }
                    let tsect_pnt = pseudo.fillet_vertexuse(vu)?.tsect_pnt();
                    // Do a 3D test (an SM_IP_UNKNOWN point is not set up: commented out
                    // upstream)
                    let pnt = tsect_pnt.crv_pos();

                    // Drop 3D point on surface
                    let solutions = curve.global_point_solve(
                        k,
                        &ivl,
                        SolverOperation::Minimize,
                        pnt,
                        tol,
                        SolutionRequested::Single,
                        &GlobalPointSolveOptions::<ObjectHandle>::default(),
                    )?;
                    let [solution] = solutions.as_slice() else {
                        return Err(SolidError::blend_solver(
                            OP,
                            SolverFailure::NoSingleCurveFoot {
                                count: solutions.len(),
                            },
                        ));
                    };
                    let mut t = solution.start.param(0)?;
                    if b3d_test && ivl.is_value_on_boundary(t, EFF_ZERO).0 && is_closed_solver_edge
                    {
                        // Do this logical test if dT is on boundary of a
                        // closed edge. (Please noted that the rail is already
                        // in the same direction as the solver)
                        if pseudo.brep().edgeuse(eu)?.orientation == OrientType::Opposite {
                            t = ivl.max();
                        }
                    }

                    let mut index_of_insert = proj_params.len();
                    let mut do_insertion = true;
                    for (kk, &p) in proj_params.iter().enumerate() {
                        if (t - p).abs() < EFF_ZERO_SQRT * scale {
                            do_insertion = false;
                            break;
                        } else if t < p {
                            index_of_insert = kk;
                            break;
                        }
                    }
                    if do_insertion {
                        proj_params.insert(index_of_insert, t);
                        tsect_pnts.insert(index_of_insert, vu);
                    }
                }
            }
        }

        let solver = &self.curve_based.solver;
        let surf1 = Surface::from(rail_offset(solver, 0)?.surface.clone());
        let surf2 = Surface::from(rail_offset(solver, 1)?.surface.clone());
        let mut domain1 = rail_offset(solver, 0)?
            .surface
            .natural_uv_domain_with_nurb(k)?;
        let mut domain2 = rail_offset(solver, 1)?
            .surface
            .natural_uv_domain_with_nurb(k)?;
        solver.setup_offset_extension(k, &surf1, &mut domain1)?;
        solver.setup_offset_extension(k, &surf2, &mut domain2)?;
        // Setup FilletIntersector (no current fillet geometry: the default NULL)
        let mut fi: FilletIntersector<'_, '_, NoSurfaceHandle, FilletGeomId> =
            FilletIntersector::new(k, &surf1, &domain1, &surf2, &domain2, None)?;
        let mut ids = Vec::new();
        for &vu in &tsect_pnts {
            let p = pseudo.fillet_vertexuse(vu)?.tsect_pnt().clone();
            ids.push(fi.base.base.alloc_point(p));
        }

        // (bUseNormalAveraging and bUniformSteps are TRUE; the uniform-steps flag and
        // the angle tolerance are unused by DoLawIntersection)
        let orientations = solver.orientations;
        let original = self.curve_based.original.clone().ok_or_else(|| {
            Failure::new(
                OP,
                BlendFailure::FilletSetUpInvalid(FilletSetUp::SolverOriginalCurve),
            )
            .into_error()
        })?;
        let opts = LawIntersectionOptions {
            law_orient: self.law_orientation,
            point_curve: &original,
            point_curve_interval: self.law_interval,
            surface_orientations: orientations,
            use_normal_plane_averaging: true,
            approx_tol_3d: Some(tol),
        };
        // `*m_rLaw` is also the solver's own law (SetupOffsetValues evaluates it while
        // the solver is borrowed as the intersector's); SmFilletIntersector's
        // EvaluateLawPoint does not read its law argument, so a copy stands in for it.
        let mut law = self.law.clone();
        // DoLawIntersection runs on the SmFilletIntersector: its EvaluateLawPoint,
        // ComputePointValuesDelta, TestSpanAccuracy and FlushCurve overrides step
        // through this solver's virtuals (the intersector's surfaces are copies of the
        // solver's offsets, kept at its offset distances)
        let trace = [
            fi.base.base.surface(SrfIndex::First),
            fi.base.base.surface(SrfIndex::Second),
        ];
        let traced = match IntersectorSolver::new(self, trace) {
            Ok(mut fs) => fi.do_law_intersection(&mut fs, pseudo, k, &ids, &opts, &mut law),
            Err(e) => Err(e),
        };
        // the points are SmTsectPnt references upstream: copy them back
        for (&vu, &id) in tsect_pnts.iter().zip(&ids) {
            let p = fi.base.base.point(id)?.clone();
            pseudo.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&p);
        }
        traced?;
        for &vu in tsect_pnts.iter().skip(1) {
            let parameter = pseudo.fillet_vertexuse(vu)?.tsect_pnt().curve_parameter;
            if parameter < 0.0 {
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::IntersectionPointBeforeCurve { parameter },
                ));
            }
        }

        Ok(())
    }

    /// `SmVariableRadiusFS::LoadJacobian`: with `crX = [.. u1 v1 u2 v2 t ..]` (the UV
    /// points located as `SmConstantRadiusFS::LoadJacobian` does, `t` the next
    /// parameter), the law's radius `r(t)` and slope `r'(t)` set both offset distances;
    /// `rF[ne..ne+3] = F - G` of the offset points, `rF[ne+3] = C'(t) . (C(t) - F)` with
    /// `C` the (extended) edge curve, and the Jacobian rows `ne..ne+4`. Advances
    /// `num_equations` by 4 and `num_parameters` by 1 plus 2 per surface whose UV point
    /// is not already in `crX`. Returns `rbFoundAnswer`.
    ///
    /// # Errors
    ///
    /// Those of the law evaluation; `SM_ERR` for a zero first derivative; those of the evaluations and
    /// unitizations; [`SolidError::InvalidInput`] for an out-of-range index or a
    /// missing surface or curve.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        rail_index: usize,
        surfaces: JacobianSurfaces,
        surf_offsets: &[usize; 2],
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        const OP: &str = OP_VR_JAC;
        let mut found = false;
        let [surface1, surface2] = surfaces;
        let base0 = self.curve_based.solver.rail(0)?.base_id;
        let base1 = self.curve_based.solver.rail(1)?.base_id;

        let mut surf1_off = *num_parameters;
        *num_parameters = plus(*num_parameters, 2, OP)?;
        if rail_index == 0 && surface1 == Some(base0) {
            surf1_off = surf_offsets[0];
            *num_parameters = minus(*num_parameters, 2, OP)?;
        }
        if rail_index == 1 && surface2 == Some(base0) {
            surf1_off = surf_offsets[1];
            *num_parameters = minus(*num_parameters, 2, OP)?;
        }

        let mut surf2_off = *num_parameters;
        *num_parameters = plus(*num_parameters, 2, OP)?;
        if rail_index == 1 && surface1 == Some(base1) {
            surf2_off = surf_offsets[0];
            *num_parameters = minus(*num_parameters, 2, OP)?;
        }
        if rail_index == 0 && surface2 == Some(base1) {
            surf2_off = surf_offsets[1];
            *num_parameters = minus(*num_parameters, 2, OP)?;
        }

        let t = at(x, *num_parameters, OP)?;
        *num_parameters = plus(*num_parameters, 1, OP)?;
        let [offset_distance, lp, _] =
            self.law
                .evaluate(t, &self.law_interval, self.law_orientation)?;
        if self.law.section == RoundSection::SquareToEdge {
            return self.load_jacobian_square_to_edge(
                k,
                num_equations,
                *num_parameters,
                [surf1_off, surf2_off],
                [t, offset_distance, lp],
                x,
                f,
                jacobian,
            );
        }

        let [o0, o1] = self.curve_based.solver.orientations;
        let uv = Point2::new(at(x, surf1_off, OP)?, at(x, plus(surf1_off, 1, OP)?, OP)?);
        let s0 = self.surface_mut(0)?;
        s0.set_offset_distance(offset_distance * o0);
        let (sf, sduf, sdvf) = offset_evaluate_1st(k, s0, uv)?;
        let mut sn = sduf.cross(sdvf).unitize()?;
        sn *= o0;

        let uv2 = Point2::new(at(x, surf2_off, OP)?, at(x, plus(surf2_off, 1, OP)?, OP)?);
        let s1 = self.surface_mut(1)?;
        s1.set_offset_distance(offset_distance * o1);
        let (sg, sdug, sdvg) = offset_evaluate_1st(k, s1, uv2)?;
        let mut sn2 = sdug.cross(sdvg).unitize()?;
        sn2 *= o1;

        if sduf.length_squared() < EFF_ZERO_SQ
            || sdvf.length_squared() < EFF_ZERO_SQ
            || sdug.length_squared() < EFF_ZERO_SQ
            || sdvg.length_squared() < EFF_ZERO_SQ
        {
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::BaseDerivativeZero,
            ));
        }

        let diff1 = sf - sg;

        let last_column = minus(*num_parameters, 1, OP)?;
        let pv = self.curve_based.evaluate_base_curve(k, t, 2)?;
        let pv0 = at3(&pv, 0, OP)?;
        let pv1 = at3(&pv, 1, OP)?;
        let pv2 = at3(&pv, 2, OP)?;

        if let Some(j) = jacobian {
            let s1c = plus(surf1_off, 1, OP)?;
            let s2c = plus(surf2_off, 1, OP)?;
            let mut i = *num_equations;
            for (a, b, c, d, n, n2) in [
                (sduf.x, sdvf.x, sdug.x, sdvg.x, sn.x, sn2.x),
                (sduf.y, sdvf.y, sdug.y, sdvg.y, sn.y, sn2.y),
                (sduf.z, sdvf.z, sdug.z, sdvg.z, sn.z, sn2.z),
            ] {
                put_j(j, i, surf1_off, a, OP)?;
                put_j(j, i, s1c, b, OP)?;
                put_j(j, i, surf2_off, -c, OP)?;
                put_j(j, i, s2c, -d, OP)?;
                put_j(j, i, last_column, lp * (n - n2), OP)?;
                i = plus(i, 1, OP)?; // Move to next equation
            }
            put_j(j, i, surf1_off, -pv1.dot(sduf), OP)?;
            put_j(j, i, s1c, -pv1.dot(sdvf), OP)?;
            put_j(j, i, surf2_off, 0.0, OP)?;
            put_j(j, i, s2c, 0.0, OP)?;
            put_j(
                j,
                i,
                last_column,
                pv2.dot(pv0) + pv1.dot(pv1) - pv2.dot(sf) - pv1.dot(sn) * lp,
                OP,
            )?;
        }

        for v in [diff1.x, diff1.y, diff1.z] {
            put(f, *num_equations, v, OP)?;
            *num_equations = plus(*num_equations, 1, OP)?;
        }
        let diff2 = pv0 - sf;
        put(f, *num_equations, pv1.dot(diff2), OP)?;
        *num_equations = plus(*num_equations, 1, OP)?;

        let scaled_tol = self.curve_based.solver.conversion_tol * (1.0 + sf.max_dimension());
        if diff1.x.abs() < scaled_tol
            && diff1.y.abs() < scaled_tol
            && diff1.z.abs() < scaled_tol
            && at(f, minus(*num_equations, 1, OP)?, OP)?.abs() < scaled_tol
        {
            found = true;
        }
        Ok(found)
    }

    /// [`Self::load_jacobian`] for a law building [`RoundSection::SquareToEdge`] (not
    /// upstream): the section at `t` is the circle of radius `r(t)` in the plane square to
    /// the edge curve `C` at `t`, tangent there to both faces' sections. The unknowns are
    /// the rolling ball's (`u1 v1 u2 v2 t`, at the offsets `offs`, `t` last); the equations
    /// are `b1 + r m1 - b2 - r m2 = 0` (3), the circle's centre reached from both rails, and
    /// `C'(t) . (C(t) - b1) = 0` (1), the first rail in the plane; the first three put the
    /// second rail in it too, the `m_i` lying in it. `b_i` are the base faces' points, `m_i`
    /// their normals (oriented as the rolling ball's offsets) taken into the plane and
    /// unitised: the in-plane normal of the face's section there. The Jacobian is closed
    /// form, from the faces' second derivatives (the normal's derivative by Weingarten's
    /// formula); between two planes along a line it is constant and one Newton step solves
    /// the station. `trl` is `[t, r(t), r'(t)]`. Nothing here allocates but the edge
    /// curve's evaluation.
    ///
    /// The station's centre is read off the faces' offsets, as the rolling ball's is, so a
    /// face whose normal at the rail leaves the station's plane (by more than the tolerance
    /// over the radius) is not built yet: [`SolidError::Unsupported`].
    ///
    /// # Errors
    ///
    /// [`TraceFailure::BaseDerivativeZero`] for an edge curve or face with a vanishing
    /// derivative, or a face normal along the edge (its section degenerates); those of the
    /// evaluations; [`SolidError::InvalidInput`] for an out-of-range index.
    #[allow(clippy::too_many_arguments, clippy::many_single_char_names)]
    fn load_jacobian_square_to_edge(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: usize,
        offs: [usize; 2],
        trl: [f64; 3],
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        const OP: &str = OP_VR_JAC;
        let [t, r, lp] = trl;
        let degenerate = || SolidError::blend_trace(OP, TraceFailure::BaseDerivativeZero);
        let orient = self.curve_based.solver.orientations;
        let pv = self.curve_based.evaluate_base_curve(k, t, 2)?;
        let c0 = at3(&pv, 0, OP)?;
        let tt = at3(&pv, 1, OP)?;
        let t2 = at3(&pv, 2, OP)?;
        let tl2 = tt.dot(tt);
        if tl2 < EFF_ZERO_SQ {
            return Err(degenerate());
        }
        // per rail: the base point and its partials, m and its partials by u, v and t
        let zero = Vec3::new(0.0, 0.0, 0.0);
        let mut b = [zero; 2];
        let mut bu = [zero; 2];
        let mut bv = [zero; 2];
        let mut m = [zero; 2];
        let mut mu = [zero; 2];
        let mut mv = [zero; 2];
        let mut mt = [zero; 2];
        for (i, (&off, &o)) in offs.iter().zip(orient.iter()).enumerate() {
            let uv = Point2::new(at(x, off, OP)?, at(x, plus(off, 1, OP)?, OP)?);
            // the face through its offset at distance zero, which reads the face's extension
            // past its domain as the rolling ball's offsets do; then the offset the station's
            // centre is read from
            let s = self.surface_mut(i)?;
            s.set_offset_distance(0.0);
            let base = offset_evaluate_2nd(k, s, uv);
            s.set_offset_distance(r * o);
            let [p, du, dv, duv, duu, dvv] = base?;
            if du.length_squared() < EFF_ZERO_SQ || dv.length_squared() < EFF_ZERO_SQ {
                return Err(degenerate());
            }
            let nn = du.cross(dv);
            let nl = nn.length();
            if nl < EFF_ZERO_SQ {
                return Err(degenerate());
            }
            let n = nn * (o / nl);
            // dn = o (I - n n^T) dN / |N|, N = Su x Sv
            let dn = |dnn: Vec3| {
                let v = dnn * (o / nl);
                v - n * n.dot(v)
            };
            let nu = dn(duu.cross(dv) + du.cross(duv));
            let nv = dn(duv.cross(dv) + du.cross(dvv));
            // q = n - (n . T) T / |T|^2, the normal taken into the plane; m = q / |q|
            let q = n - tt * (n.dot(tt) / tl2);
            let ql = q.length();
            if ql < EFF_ZERO_SQRT {
                return Err(degenerate());
            }
            let mi = q / ql;
            // the tracer reads the station's centre off the faces' offsets, `b + r n`: the
            // section's centre `b + r m` only while the face's normal lies in the station's
            // plane (planes, cylinders and cones along their lines, extrusions' sides, faces
            // of revolution about a rim's axis); elsewhere not built yet
            if (n - mi).length() * r.abs() > self.curve_based.solver.approx_tol_3d {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a round square to its edge where a face's normal leaves the plane \
                             square to the edge",
                });
            }
            let dm = |dq: Vec3| (dq - mi * mi.dot(dq)) / ql;
            let qu = nu - tt * (nu.dot(tt) / tl2);
            let qv = nv - tt * (nv.dot(tt) / tl2);
            let qt = -(tt * n.dot(t2) + t2 * n.dot(tt)) / tl2
                + tt * (n.dot(tt) * 2.0 * tt.dot(t2) / (tl2 * tl2));
            let slot = |a: &mut [Vec3; 2], v: Vec3| -> Result<()> {
                *a.get_mut(i)
                    .ok_or_else(|| SolidError::invalid_input(OP, "rail index"))? = v;
                Ok(())
            };
            slot(&mut b, Vec3::new(p.x, p.y, p.z))?;
            slot(&mut bu, du)?;
            slot(&mut bv, dv)?;
            slot(&mut m, mi)?;
            slot(&mut mu, dm(qu))?;
            slot(&mut mv, dm(qv))?;
            slot(&mut mt, dm(qt))?;
        }
        let [b1, b2] = b;
        let [m1, m2] = m;
        let diff = (b1 + m1 * r) - (b2 + m2 * r);
        let c0b = c0 - b1;
        let plane = tt.dot(c0b);
        if let Some(j) = jacobian {
            let last_column = minus(num_parameters, 1, OP)?;
            let [o1, o2] = offs;
            let o1v = plus(o1, 1, OP)?;
            let o2v = plus(o2, 1, OP)?;
            let [bu1, bu2] = bu;
            let [bv1, bv2] = bv;
            let [mu1, mu2] = mu;
            let [mv1, mv2] = mv;
            let [mt1, mt2] = mt;
            let cu1 = bu1 + mu1 * r;
            let cv1 = bv1 + mv1 * r;
            let cu2 = bu2 + mu2 * r;
            let cv2 = bv2 + mv2 * r;
            let ct = (m1 - m2) * lp + (mt1 - mt2) * r;
            let mut i = *num_equations;
            for (a, bb, c, d, e) in [
                (cu1.x, cv1.x, cu2.x, cv2.x, ct.x),
                (cu1.y, cv1.y, cu2.y, cv2.y, ct.y),
                (cu1.z, cv1.z, cu2.z, cv2.z, ct.z),
            ] {
                put_j(j, i, o1, a, OP)?;
                put_j(j, i, o1v, bb, OP)?;
                put_j(j, i, o2, -c, OP)?;
                put_j(j, i, o2v, -d, OP)?;
                put_j(j, i, last_column, e, OP)?;
                i = plus(i, 1, OP)?;
            }
            put_j(j, i, o1, -tt.dot(bu1), OP)?;
            put_j(j, i, o1v, -tt.dot(bv1), OP)?;
            put_j(j, i, o2, 0.0, OP)?;
            put_j(j, i, o2v, 0.0, OP)?;
            put_j(j, i, last_column, t2.dot(c0b) + tl2, OP)?;
        }
        for v in [diff.x, diff.y, diff.z, plane] {
            put(f, *num_equations, v, OP)?;
            *num_equations = plus(*num_equations, 1, OP)?;
        }
        let centre = b1 + m1 * r;
        let scaled_tol = self.curve_based.solver.conversion_tol * (1.0 + centre.max_dimension());
        Ok(diff.x.abs() < scaled_tol
            && diff.y.abs() < scaled_tol
            && diff.z.abs() < scaled_tol
            && plane.abs() < scaled_tol)
    }

    /// `GetSurface(rail)`, mutable.
    fn surface_mut(&mut self, rail: usize) -> Result<&mut OffsetSurface> {
        self.curve_based.solver.rail_mut(rail)
    }

    /// `SmVariableRadiusFS::LoadInitialValues(rbDoSurf2Calcs, lRailIndex, crSurface1,
    /// lSurface1Index, pSurface2, rlSurface2Index, rIntervals, rPeriodicities, rGuessT)`:
    /// the point of `surface1` (`None`: the solver's `GetSurface(lRailIndex)`) at the
    /// guess `rGuessT[surface1_index..+2]` is dropped on the (extended) edge curve; that
    /// parameter (moved along the tangent line when outside the curve's interval) sets
    /// the offset distances (`SetupOffsetValues`). With `do_surf2_calcs` the
    /// re-evaluated point is carried to the other rail's offset surface (through the
    /// other edge use's UV trim curve or a global point solve) and that rail's
    /// extended base domain, two `false` periodicities and the UV guess are appended.
    /// Then always: `rIntervals[surface2_index + 2]` is the curve interval extended by
    /// `5 m_dSurfaceExtensionFactor` lengths, a `false` periodicity and the parameter
    /// are appended.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the curve drop finds no single solution; those of
    /// `SetupOffsetValues` (the fillet law), the evaluations and solves; [`SolidError::InvalidInput`] for an out-of-range
    /// index, a rail index above 1, a missing surface or curve, or edge uses without
    /// `brep`.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    pub fn load_initial_values(
        &mut self,
        k: &Kernel,
        brep: Option<&Brep>,
        do_surf2_calcs: bool,
        rail_index: usize,
        mut surface1: Option<&mut OffsetSurface>,
        surface1_index: usize,
        surface2_index: usize,
        intervals: &mut ExtentNd,
        periodicities: &mut Vec<bool>,
        guess_t: &mut Vec<f64>,
    ) -> Result<DistanceInitialValues> {
        const OP: &str = OP_VR_INIT;
        if rail_index > 1 {
            return Err(SolidError::invalid_input(OP, "rail index out of range"));
        }
        let uv = Point2::new(
            at(guess_t, surface1_index, OP)?,
            at(guess_t, plus(surface1_index, 1, OP)?, OP)?,
        );
        let mut pnt = match surface1.as_deref_mut() {
            Some(s) => offset_evaluate_point(k, s, uv)?,
            None => offset_evaluate_point(k, self.surface_mut(rail_index)?, uv)?,
        };

        let curve: Curve = match &self.curve_based.extended {
            Some(e) => Curve::from(e.clone()),
            None => self
                .curve_based
                .original
                .clone()
                .ok_or_else(|| SolidError::invalid_input(OP, "no original curve"))?,
        };
        let ivl = curve.natural_interval();
        let mut sols = curve.global_point_solve(
            k,
            &ivl,
            SolverOperation::Minimize,
            pnt,
            self.curve_based.solver.approx_tol_3d,
            SolutionRequested::All,
            &GlobalPointSolveOptions::<ObjectHandle>::default(),
        )?;
        if let [sol0, sol1] = sols.as_slice() {
            // [B391]
            let t0 = sol0.start.param(0)?;
            let t1 = sol1.start.param(0)?;
            let dist0 = self.law_interval.distance_from(t0);
            let dist1 = self.law_interval.distance_from(t1);
            if dist0 < dist1 / 2.0 {
                sols.remove_at(1, 1);
            } else if dist1 < dist0 / 2.0 {
                sols.remove_at(0, 1);
            } else {
                let val0 = sol0.start.solution_value;
                let val1 = sol1.start.solution_value;
                if val0 < val1 * 0.9 {
                    sols.remove_at(1, 1);
                } else if val1 < val0 * 0.9 {
                    sols.remove_at(0, 1);
                } else {
                    // (SE_MSG(SM_ERR, ..): only signalled) This preserves previous
                    // behavior.
                    sols.remove_at(1, 1);
                }
            }
        }
        let [sol] = sols.as_slice() else {
            return Err(SolidError::blend_solver(
                OP,
                SolverFailure::NoSingleCurveFoot { count: sols.len() },
            ));
        };
        // A foot on or past the curve's end moves along the tangent there (upstream's
        // `!ivl.contains_value(fillet_edge_t, -EFF_ZERO)` block, shared with `StepSolve`).
        let drop_t = sol.start.param(0)?;
        let fillet_edge_t = law_station(k, &curve, drop_t, pnt)?;

        let mut tsect = TsectPnt::new();
        if let Some(slot) = tsect.user_doubles.first_mut() {
            *slot = fillet_edge_t; // SetupOffsetValues() looks for this here.
        }
        let radius = self.setup_offset_values(&tsect)?;
        pnt = match surface1 {
            Some(s) => offset_evaluate_point(k, s, uv)?,
            None => offset_evaluate_point(k, self.surface_mut(rail_index)?, uv)?,
        };

        let mut surface2_rail = None;
        let mut surface2_index = surface2_index;
        if do_surf2_calcs {
            let other_rail = 1 - rail_index;
            let solver = &self.curve_based.solver;
            let surface2 = solver.rail(other_rail)?;
            let domain = surface2.base_surface().natural_uv_domain_with_nurb(k)?;
            // fork WR-609: and the trace's reach (0 without `fillet_trace_reaches_rails`)
            let size = solver.domain_extension(k, Some(surface2.base_surface()), &domain)?;
            let extended = Extent2d::from_points(
                Point2::new(domain.min().x - size.x, domain.min().y - size.y),
                Point2::new(domain.max().x + size.x, domain.max().y + size.y),
            );
            surface2_rail = Some(other_rail);
            let mut s2d = Point3::UNDEF;

            let need_brep = || SolidError::invalid_input(OP, "edge uses without their B-rep");
            let mut other_eu = solver.edgeuses.get(other_rail).copied().flatten();
            if let Some(eu) = other_eu {
                let b = brep.ok_or_else(need_brep)?;
                if edgeuse::uv_trim_curve(b, eu)?.0.is_none() {
                    other_eu = None;
                }
            }
            if let Some(eu) = other_eu {
                let b = brep.ok_or_else(need_brep)?;
                if let Some(f) = edgeuse::face(b, eu)? {
                    let same =
                        b.face(f)?.surface.is_some() && surface2.base_id == SurfaceId::Face(f);
                    if !same {
                        other_eu = None;
                    }
                }
            }
            if let Some(eu) = other_eu {
                let b = brep.ok_or_else(need_brep)?;
                let (uv_curve, _) = edgeuse::uv_trim_curve(b, eu)?;
                let uv_curve = uv_curve
                    .ok_or_else(|| SolidError::invalid_input(OP, "edge use without UV curve"))?;
                s2d = uv_curve.evaluate_point(k, drop_t)?;
                let guess = Point2::new(s2d.x, s2d.y);
                if let Some((sol_uv, dist)) =
                    offset_local_point_solve(k, surface2, &extended, pnt, guess)?
                {
                    if dist < 1.1 * radius {
                        s2d.x = sol_uv.x;
                        s2d.y = sol_uv.y;
                    }
                }
            } else {
                let sols = surface_global_point_solve(
                    k,
                    &Surface::from(surface2.surface.clone()),
                    None,
                    &extended,
                    pnt,
                    EFF_ZERO_SQ,
                )?;
                if let [s] = *sols.as_slice() {
                    s2d.x = s.x;
                    s2d.y = s.y;
                }
            }

            let n = guess_t.len();
            *interval_at(intervals, n, OP)? =
                Extent1d::from_min_max(domain.min().x - size.x, domain.max().x + size.x);
            *interval_at(intervals, plus(n, 1, OP)?, OP)? =
                Extent1d::from_min_max(domain.min().y - size.y, domain.max().y + size.y);
            periodicities.push(false);
            periodicities.push(false);
            surface2_index = n;
            guess_t.push(s2d.x);
            guess_t.push(s2d.y);
        }

        let edge_extension =
            5.0 * self.curve_based.solver.surface_extension_factor * (ivl.max() - ivl.min());
        *interval_at(intervals, plus(surface2_index, 2, OP)?, OP)? =
            Extent1d::from_min_max(ivl.min() - edge_extension, ivl.max() + edge_extension);
        periodicities.push(false);
        guess_t.push(fillet_edge_t);

        Ok(DistanceInitialValues {
            surface2_rail,
            surface2_index,
        })
    }
}

fn at3(v: &[Vec3], i: usize, op: &'static str) -> Result<Vec3> {
    v.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "evaluation shorter than requested"))
}

// ---- SmVariableRadiusFS virtuals ----------------------------------------------------------------

/// The virtuals of `SmVariableRadiusFS` (the class `ReCalcFilletGeom` runs its
/// `SmFilletIntersector` on): its overrides of `GetJacobianSize`, `SetupOffsetValues`,
/// `OffsetRadiiCanChange`, `LoadJacobian`, `LoadInitialValues`, `SetExtensionFlags`,
/// `GetType`, `IsKindOf` and `GetSolverType`; the rest is the `SmFilletSolver` base
/// (`SmCurveBasedFS` overrides none of these but `GetSolverType`, which
/// `SmVariableRadiusFS` overrides again).
impl FilletSolverOps for VariableRadiusFs {
    fn solver(&self) -> &FilletSolver {
        &self.curve_based.solver
    }

    fn solver_mut(&mut self) -> &mut FilletSolver {
        &mut self.curve_based.solver
    }

    /// `SmVariableRadiusFS::GetJacobianSize`: 5.
    fn jacobian_size(&self) -> Result<usize> {
        Ok(VariableRadiusFs::jacobian_size(self))
    }

    /// `SmVariableRadiusFS::SetupOffsetValues`.
    fn setup_offset_values(
        &mut self,
        tsect: &TsectPnt,
        offset_dist: Option<&mut f64>,
    ) -> Result<()> {
        let d = VariableRadiusFs::setup_offset_values(self, tsect)?;
        if let Some(out) = offset_dist {
            *out = d;
        }
        Ok(())
    }

    /// `SmVariableRadiusFS::OffsetRadiiCanChange`.
    fn offset_radii_can_change(&self) -> Result<bool> {
        VariableRadiusFs::offset_radii_can_change(self)
    }

    fn has_variable_radius_law(&self) -> bool {
        self.law.run_on == RunOn::PerEnd
    }

    fn law_radius_at(&mut self, tsect: &TsectPnt) -> Result<Option<f64>> {
        VariableRadiusFs::law_radius_at(self, tsect)
    }

    fn extension_radius_floor(&mut self, tsect: &TsectPnt) -> Result<Option<f64>> {
        VariableRadiusFs::extension_radius_floor(self, tsect)
    }

    /// `SmVariableRadiusFS::LoadJacobian` ([`VariableRadiusFs::load_jacobian`], which
    /// leaves the in/out offsets as they are).
    fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        load: &mut JacobianLoad<'_>,
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        let offsets = [load.surf1_offset, load.surf2_offset];
        VariableRadiusFs::load_jacobian(
            self,
            k,
            num_equations,
            num_parameters,
            load.rail_index,
            [load.surface1, load.surface2],
            &offsets,
            load.x,
            f,
            jacobian,
        )
    }

    /// The law's slope times the first rail's orientation at the law parameter
    /// [`VariableRadiusFs::load_jacobian`] reads, the unknown it adds last: the first
    /// offset's rate along it (that offset is `r(t)` times the orientation).
    fn first_offset_rate(
        &mut self,
        _k: &Kernel,
        x: &[f64],
        num_parameters: usize,
    ) -> Result<Option<(usize, f64)>> {
        let Some(column) = num_parameters.checked_sub(1) else {
            return Ok(None);
        };
        let Some(&t) = x.get(column) else {
            return Ok(None);
        };
        let [_, slope, _] = self
            .law
            .evaluate(t, &self.law_interval, self.law_orientation)?;
        let [o0, _] = self.curve_based.solver.orientations;
        Ok(Some((column, slope * o0)))
    }

    /// `SmVariableRadiusFS::LoadInitialValues` ([`VariableRadiusFs::load_initial_values`]).
    ///
    /// Every upstream caller passes `*GetSurface(lRailIndex)` as `crSurface1`, so the
    /// offset distances `SetupOffsetValues` sets in the call change it: the call runs
    /// on the solver's own rail surface, which is then copied into `surface1` (the
    /// callers' copy of it). `rlSurface2Index` is `2` on entry (the callers that pass
    /// `rbDoSurf2Calcs == 0` set it so; the others leave it to this call).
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
        self.curve_based
            .solver
            .rail_mut(rail_index)?
            .clone_from(surface1);
        let r = VariableRadiusFs::load_initial_values(
            self,
            k,
            brep.as_deref(),
            do_surf2_calcs,
            rail_index,
            None,
            surface1_index,
            2,
            intervals,
            periodicities,
            guess_t,
        );
        surface1.clone_from(self.curve_based.solver.rail(rail_index)?);
        let v = r?;
        Ok(v.surface2_rail.map(|surface2_rail| InitialValues {
            surface2_rail,
            surface2_index: v.surface2_index,
        }))
    }

    /// `SmVariableRadiusFS::SetExtensionFlags` ([`VariableRadiusFs::set_extension_flags`]).
    ///
    /// # Errors
    ///
    /// Those of [`VariableRadiusFs::set_extension_flags`].
    fn set_extension_flags(
        &mut self,
        k: &Kernel,
        b: &Brep,
        corners: &dyn crate::blend::fillet_solver::p1::ExtensionCorners,
    ) -> Result<()> {
        VariableRadiusFs::set_extension_flags(self, k, b, corners)
    }

    /// `SmVariableRadiusFS::GetType`.
    fn type_code(&self) -> Result<i64> {
        Ok(VariableRadiusFs::TYPE)
    }

    /// `SmVariableRadiusFS::IsKindOf`.
    fn is_kind_of(&self, t: i64) -> Result<bool> {
        Ok(VariableRadiusFs::is_kind_of(self, t))
    }

    /// `SmVariableRadiusFS::GetSolverType`.
    fn solver_type(&self) -> Result<FilletSolverType> {
        Ok(VariableRadiusFs::solver_type(self))
    }

    /// `SM_CAST_PTR(SmVariableRadiusFS, this)`.
    fn variable_radius_mut(&mut self) -> Option<&mut VariableRadiusFs> {
        Some(self)
    }

    fn round_section(&self) -> RoundSection {
        self.law.section
    }
}

// ---- SmConstantDistanceFS virtuals --------------------------------------------------------------

/// The virtuals of `SmConstantDistanceFS`: its overrides of `CanMakeAnalytic`,
/// `GetJacobianSize`, `GetSolverType`, `LoadJacobian`, `LoadInitialValues`,
/// `SetupOffsetValues`, `GetType` and `IsKindOf` (unit
/// `blend.fillet_standard_solver_p1`), plus the `GetDistance` cast
/// `SmFindClippedRadiusEFO` makes; the rest is the `SmFilletSolver` base.
impl FilletSolverOps for ConstantDistanceFs {
    fn solver(&self) -> &FilletSolver {
        &self.solver
    }

    fn solver_mut(&mut self) -> &mut FilletSolver {
        &mut self.solver
    }

    /// `SmConstantDistanceFS::GetJacobianSize`: 5.
    fn jacobian_size(&self) -> Result<usize> {
        Ok(ConstantDistanceFs::jacobian_size(self))
    }

    /// `SmConstantDistanceFS::SetupOffsetValues`.
    fn setup_offset_values(
        &mut self,
        tsect: &TsectPnt,
        offset_dist: Option<&mut f64>,
    ) -> Result<()> {
        let d = ConstantDistanceFs::setup_offset_values(self, tsect)?;
        if let Some(out) = offset_dist {
            *out = d;
        }
        Ok(())
    }

    /// `SmConstantDistanceFS::CanMakeAnalytic`: `TRUE`.
    fn can_make_analytic(&self) -> Result<bool> {
        Ok(ConstantDistanceFs::can_make_analytic(self))
    }

    /// `SmConstantDistanceFS::LoadJacobian` ([`ConstantDistanceFs::load_jacobian`], which
    /// only reads the in/out offsets).
    fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        load: &mut JacobianLoad<'_>,
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        ConstantDistanceFs::load_jacobian(
            self,
            k,
            num_equations,
            num_parameters,
            load.rail_index,
            [load.surface1, load.surface2],
            [load.surf1_offset, load.surf2_offset],
            load.x,
            f,
            jacobian,
        )
    }

    /// The first rail's orientation on the radius unknown [`ConstantDistanceFs::load_jacobian`]
    /// adds last: the first offset is `o0 * r`, so its rate with respect to `r` is `o0`.
    fn first_offset_rate(
        &mut self,
        _k: &Kernel,
        _x: &[f64],
        num_parameters: usize,
    ) -> Result<Option<(usize, f64)>> {
        let Some(column) = num_parameters.checked_sub(1) else {
            return Ok(None);
        };
        // a held distance and angle's first offset is a weighted radius: `station_rates` has its
        // whole motion, this column's too
        if self.solver.station_rates.is_some() {
            return Ok(None);
        }
        let [o0, _] = self.solver.orientations;
        Ok(Some((column, o0)))
    }

    /// `SmConstantDistanceFS::LoadInitialValues` ([`ConstantDistanceFs::load_initial_values`]).
    ///
    /// Every upstream caller passes `*GetSurface(lRailIndex)` as `crSurface1`, so the
    /// offset distances the call sets change it: the call runs on the solver's own rail
    /// surface, which is then copied into `surface1` (the callers' copy of it), as for
    /// `SmVariableRadiusFS`. `rlSurface2Index` is `2` on entry (the callers that pass
    /// `rbDoSurf2Calcs == 0` set it so; the others leave it to this call).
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
        self.solver.rail_mut(rail_index)?.clone_from(surface1);
        let r = ConstantDistanceFs::load_initial_values(
            self,
            k,
            brep.as_deref(),
            do_surf2_calcs,
            rail_index,
            crate::blend::fillet_standard_solver::p1::InitialSurface::Rail(rail_index),
            surface1_index,
            2,
            intervals,
            periodicities,
            guess_t,
        );
        surface1.clone_from(self.solver.rail(rail_index)?);
        let v = r?;
        Ok(v.surface2_rail.map(|surface2_rail| InitialValues {
            surface2_rail,
            surface2_index: v.surface2_index,
        }))
    }

    /// `SmConstantDistanceFS::GetType`.
    fn type_code(&self) -> Result<i64> {
        Ok(ConstantDistanceFs::TYPE)
    }

    /// `SmConstantDistanceFS::IsKindOf`.
    fn is_kind_of(&self, t: i64) -> Result<bool> {
        Ok(ConstantDistanceFs::is_kind_of(self, t))
    }

    /// `SmConstantDistanceFS::GetSolverType`.
    fn solver_type(&self) -> Result<FilletSolverType> {
        Ok(ConstantDistanceFs::solver_type(self))
    }

    /// `((SmConstantDistanceFS*)this)->GetDistance()`.
    fn constant_distance(&self) -> Result<f64> {
        Ok(self.distance())
    }
}

// ---- surface generators -------------------------------------------------------------------------

/// A surface's parameter scale can make the product of two valid
/// derivatives smaller than the zero-vector threshold. Compare the
/// directions, retaining the angle check for a singular tangent plane.
/// Every vector here is computed from the skin and its rails, so a zero,
/// parallel or non-finite one is the construction's defect, not the caller's input.
fn normal_turn(along: Vec3, across: Vec3, circle: Vec3) -> Result<f64> {
    const OP: &str = "blend::fillet_standard_solver::p2::normal_turn";
    let direction = |v: Vec3| {
        v.length_and_unit()
            .map(|(_, u)| u)
            .ok_or_else(|| defect(OP, "a skin tangent is zero or not finite"))
    };
    let along = direction(along)?;
    along
        .cross(direction(across)?)
        .angle_between(along.cross(direction(circle)?))
        .map_err(|_| defect(OP, "the skin's tangent plane is singular"))
}

/// A constant-radius round that closes to a point has short cross tangents.
/// Even a skin that stays within the positional tolerance can turn a tangent
/// appreciably between sections. At either rail the circle's tangent is
/// (r0 x r1) x r, where r0 and r1 are the radii from the centre to the rails.
/// Compare the normals made with the *same* longitudinal tangent, so that
/// the reference is the rolling circle even if the builder moved the arc's
/// last control point. Using the edited tangent as the reference would hide
/// the normal error introduced by that edit. Interpolating cubics
/// keep the original tangent directions and use the same reference.
fn rail_normal_turn(
    skin: &BSplineSurface,
    centre: &BSplineCurve,
    rails: [&BSplineCurve; 2],
    t: f64,
    tolerance: f64,
) -> Result<Option<f64>> {
    const OP: &str = "blend::fillet_standard_solver::p2::rail_normal_turn";
    let [a, b] = rails;
    let (p, q) = (a.evaluate_point(t)?, b.evaluate_point(t)?);
    let c = centre.evaluate_point(t)?;
    let (r, s) = (p - c, q - c);
    // The generator drops a relative radius mismatch even when
    // the absolute gap is inside the fit tolerance.
    let (first, second) = (r.length(), s.length());
    if super::p1::exact_point_section(p.distance(q), tolerance)
        || super::p1::section_radii_disagree(first, second)
    {
        return Ok(None);
    }
    let (u, v) = (r.unitize()?, s.unitize()?);
    let cross = u.cross(v);
    if cross.length_squared() < EFF_ZERO_SQ {
        // The fit has no reference plane here. Keep this a solver
        // refusal, as in the circular section builder.
        let angle = u.angle_between(v)?;
        let cause = if angle < EFF_ZERO_SQRT {
            SolverFailure::SweepAngleTooSmall { angle }
        } else {
            SolverFailure::SweepAngleNearHalfTurn { angle }
        };
        return Err(SolidError::blend_solver(OP, cause));
    }
    let plane = cross.unitize()?;
    let domain = skin.natural_uv_domain();
    let mut worst: f64 = 0.;
    for (v, radius) in [(domain.min().y, r), (domain.max().y, s)] {
        let d = skin.evaluate(Point2::new(t, v), 1, 1, EvaluateFlags::default())?;
        let du = d
            .get(1)
            .and_then(|row| row.first())
            .ok_or_else(|| defect(OP, FIRST_PARTIALS))?;
        let dv = d
            .first()
            .and_then(|row| row.get(1))
            .ok_or_else(|| defect(OP, FIRST_PARTIALS))?;
        let turn = normal_turn(*du, *dv, plane.cross(radius))?;
        if !turn.is_finite() {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SkinMeasureNotFinite { s: t },
            ));
        }
        worst = worst.max(turn);
    }
    Ok(Some(worst))
}

/// Poll cancellation and charge one full pass against the shared budget.
type RepairPoll<'a> = dyn FnMut() -> Result<()> + 'a;

/// Reuse each rail's stability check across the spans of one fit. Rebuild
/// it only after inserting stations. The skin also spreads a short end span,
/// so measure the split against its ends after that spread.
fn station_check(
    rail: &BSplineCurve,
) -> Result<impl FnMut([f64; 3], &mut RepairPoll<'_>) -> Result<bool> + '_> {
    use crate::math::EFF_ZERO_PARAM;
    use crate::nurbs::nurbs_crv::{
        fixup_knot_vector, knot_insertion_check, knots_fixup_would_move,
    };
    let knots = rail.nurb_ref()?.knots();
    let mut moved = knot_insertion_check(knots, EFF_ZERO_PARAM);
    Ok(move |[a, mid, b]: [f64; 3], poll: &mut RepairPoll<'_>| {
        let span_kept = knots.first().zip(knots.last()).is_some_and(|(&u0, &u1)| {
            let mut own = [u0, a, b, u1];
            fixup_knot_vector(&mut own, EFF_ZERO_PARAM);
            let [lo, near, far, hi] = own;
            knots_fixup_would_move(&[lo, near, mid, far, hi], EFF_ZERO_PARAM).is_none()
        });
        if !span_kept {
            return Ok(false);
        }
        // An unresolved cluster blocks this proposal only. Other spans
        // may still refine the fit. Propagate cancellation and budget errors.
        match moved(mid, poll) {
            Err(SolidError::NotConverged { .. }) => Ok(false),
            result => result.map(|collision| collision.is_none()),
        }
    })
}

/// One span `[a, b]` of the refit in [`CircularCrossSectionFsg::create_surface`]:
/// its candidate midpoint and the largest normal turn sampled over it.
/// Check the candidate's knots only if another fit is necessary.
fn checked_span_turn(
    skin: &BSplineSurface,
    centre: &BSplineCurve,
    rails: [&BSplineCurve; 2],
    [a, b]: [f64; 2],
    tolerance: f64,
) -> Result<(Option<f64>, f64)> {
    use crate::blend::fillet_intersector::SKIN_SHARES;
    let [rail1, rail2] = rails;
    let mid = f64::midpoint(a, b);
    let left = rail1.evaluate_point(mid)?;
    let right = rail2.evaluate_point(mid)?;
    // Measure the normals even when a station cannot be inserted.
    let mut split = None;
    if !super::p1::exact_point_section(left.distance(right), tolerance) {
        let center = centre.evaluate_point(mid)?;
        let (r, s) = (left - center, right - center);
        if super::p1::usable_section(r, s)? {
            split = Some(mid);
        }
    }
    let mut worst: f64 = 0.;
    for share in SKIN_SHARES {
        if share > 0. && share < 1. {
            let t = a + (b - a) * share;
            if let Some(turn) = rail_normal_turn(skin, centre, rails, t, tolerance)? {
                worst = worst.max(turn);
            }
        }
    }
    Ok((split, worst))
}

std::thread_local! {
    /// What the skins fitted on this thread do at a point end, and whether one was refined.
    static POINT_SKINS: std::cell::Cell<PointSkins> = const {
        std::cell::Cell::new(PointSkins {
            asked: PointSkin::Refined,
            refined: false,
            left_out: false,
        })
    };
}

/// The skin of a constant round whose rails meet at an end (solidcore#3750).
#[derive(Clone, Copy, PartialEq, Eq)]
enum PointSkin {
    /// With the stations and weights its point end needs, refined between all its stations until
    /// its normals fit.
    Refined,
    /// With those of its point end alone ([`with_point_end_skins`]).
    PointEnd,
    /// With neither, as rounds were built before ([`with_ordinary_point_skins`]).
    Ordinary,
}

#[derive(Clone, Copy)]
struct PointSkins {
    /// The skin a round takes on this thread.
    asked: PointSkin,
    /// A skin was built otherwise than the ordinary one since [`noting_refined_point_skins`]
    /// began.
    refined: bool,
    /// An ordinary skin was built where another was to be had since
    /// [`noting_ordinary_point_skins`] began.
    left_out: bool,
}

/// Puts back what [`POINT_SKINS`] held, what was noted in between kept.
struct RestorePointSkins(PointSkins);

impl Drop for RestorePointSkins {
    fn drop(&mut self) {
        let PointSkins {
            asked,
            refined,
            left_out,
        } = self.0;
        POINT_SKINS.with(|c| {
            c.set(PointSkins {
                asked,
                refined: refined || c.get().refined,
                left_out: left_out || c.get().left_out,
            });
        });
    }
}

/// `f`, and whether a round it built on this thread took a skin other than the ordinary one
/// ([`with_ordinary_point_skins`]).
pub fn noting_refined_point_skins<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let before = POINT_SKINS.with(std::cell::Cell::get);
    let _restore = RestorePointSkins(before);
    POINT_SKINS.with(|c| {
        c.set(PointSkins {
            refined: false,
            ..before
        });
    });
    let made = f();
    (made, POINT_SKINS.with(std::cell::Cell::get).refined)
}

/// `f`, each round it builds on this thread with the skin `asked`.
fn with_point_skin<T>(asked: PointSkin, f: impl FnOnce() -> T) -> T {
    let before = POINT_SKINS.with(std::cell::Cell::get);
    let _restore = RestorePointSkins(before);
    POINT_SKINS.with(|c| c.set(PointSkins { asked, ..before }));
    f()
}

/// `f`, each round it builds on this thread with the ordinary skin: through the solver's own
/// sections, the same as before a skin was refined at a point end (solidcore#3750), for a blend
/// that is refused with a refined one. Every step of a skin that the ordinary one does not have
/// asks [`refines_point_skins`] first. The trace of a neighbour's face over the skin follows its
/// stations, so another skin can give a trim that the body's check refuses where this one does
/// not.
pub fn with_ordinary_point_skins<T>(f: impl FnOnce() -> T) -> T {
    with_point_skin(PointSkin::Ordinary, f)
}

/// `f`, each round it builds on this thread with the stations and weights its point end needs,
/// but not refined between the others: for a blend that is refused both with a refined skin and
/// with the ordinary one ([`with_ordinary_point_skins`]).
pub fn with_point_end_skins<T>(f: impl FnOnce() -> T) -> T {
    with_point_skin(PointSkin::PointEnd, f)
}

/// Whether [`with_ordinary_point_skins`] or [`with_point_end_skins`] is running on this thread.
pub fn one_point_skin_asked() -> bool {
    POINT_SKINS.with(std::cell::Cell::get).asked != PointSkin::Refined
}

/// Whether [`with_ordinary_point_skins`] is running on this thread.
pub(crate) fn ordinary_point_skins_asked() -> bool {
    POINT_SKINS.with(std::cell::Cell::get).asked == PointSkin::Ordinary
}

/// Asked where a skin is about to be built otherwise than the ordinary one: whether to do so,
/// which is not inside [`with_ordinary_point_skins`]. Noted either way, so that a blend refused
/// with the one skin is tried with the other ([`noting_refined_point_skins`],
/// [`noting_ordinary_point_skins`]).
pub(super) fn refines_point_skins() -> bool {
    POINT_SKINS.with(|c| {
        let mut skins = c.get();
        let refines = skins.asked != PointSkin::Ordinary;
        if refines {
            skins.refined = true;
        } else {
            skins.left_out = true;
        }
        c.set(skins);
        refines
    })
}

/// [`with_ordinary_point_skins`], and whether a round it built would have had another skin
/// without it.
pub fn noting_ordinary_point_skins<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let before = POINT_SKINS.with(std::cell::Cell::get);
    let _restore = RestorePointSkins(before);
    POINT_SKINS.with(|c| {
        c.set(PointSkins {
            left_out: false,
            ..before
        });
    });
    let made = with_ordinary_point_skins(f);
    (made, POINT_SKINS.with(std::cell::Cell::get).left_out)
}

impl CircularCrossSectionFsg {
    /// `SmCircularCrossSectionFSG::CreateSurface(rFilletSolver, pCenterLine,
    /// pRail1Curve, pRail2Curve, crFilletPoints, pSurf1, pUV1, pSurf2, pUV2,
    /// rpFilletSurface)`: [`CircularCrossSectionFsg::create_surface_from_curves`] at the
    /// solver's tolerance, without `G1` continuity (upstream keeps it off for every
    /// solver type). The fillet points and surfaces are not used. A variable-radius or
    /// constant-distance solver's sections are the balls' touch circles
    /// ([`CircularCrossSectionFsg::create_surface_from_curves_of_balls`]; WR-685).
    ///
    /// On a constant round ending at a point, sample the normal turn at both
    /// rails between sections and refine the fit if it exceeds the angular
    /// tolerance. This samples the fit, it does not prove a global bound. If
    /// the refinement cannot meet the tolerance, the fit through the solver's
    /// own sections stands, with its own curves. Where the ordinary skin is asked for
    /// ([`with_ordinary_point_skins`]) nothing is refined.
    ///
    /// # Errors
    ///
    /// Those of [`CircularCrossSectionFsg::create_surface_from_curves`].
    pub fn create_surface(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &mut BSplineCurve,
        rail1: &mut BSplineCurve,
        rail2: &mut BSplineCurve,
    ) -> Result<BSplineSurface> {
        let varies = solver_type.ball_radius_varies();
        if ordinary_point_skins_asked() {
            return self.create_surface_of_sections(
                k,
                approx_tol_3d,
                varies,
                center_line,
                rail1,
                rail2,
            );
        }
        let rails = [&mut *rail1, &mut *rail2];
        match self.fit_circular_skin(k, approx_tol_3d, solver_type, center_line, rails, None) {
            Err(e) if !e.is_cancelled() => {}
            fitted => return fitted,
        }
        let [mut centre, mut left, mut right] =
            [&*center_line, &*rail1, &*rail2].map(BSplineCurve::clone_exact);
        let skin = self.create_surface_of_sections(
            k,
            approx_tol_3d,
            varies,
            &mut centre,
            &mut left,
            &mut right,
        )?;
        (*center_line, *rail1, *rail2) = (centre, left, right);
        Ok(skin)
    }

    /// The skin [`with_ordinary_point_skins`] gives where the extension that trims a fitted
    /// support asks for a radius bound: the ordinary one, or where that is not within `tolerance`
    /// of the radius about its centre line and its rails meet at an end, the first within it with
    /// every span of the solver's sections in two or in four. Within it neither way: the ordinary
    /// one, with its own curves.
    ///
    /// # Errors
    ///
    /// Those of [`CircularCrossSectionFsg::create_surface_of_sections`] for the ordinary skin, and a
    /// cancellation, or the fuel run out, of the others.
    pub(crate) fn create_radius_split_skin(
        &self,
        k: &Kernel,
        tolerance: f64,
        radius: f64,
        centre: &mut BSplineCurve,
        rails: [&mut BSplineCurve; 2],
    ) -> Result<BSplineSurface> {
        use crate::blend::fillet_intersector::round_within_radius;
        const FIT: &str = "blend::fillet_standard_solver::p2::create_radius_split_skin";
        let [left, right] = rails;
        let trial = |cl: &mut BSplineCurve, a: &mut BSplineCurve, b: &mut BSplineCurve| {
            self.create_surface_of_sections(k, tolerance, false, cl, a, b)
        };
        let span = left.natural_interval();
        let collapsed = !self.approximate_arcs
            && !self.mirror
            && !self.complement
            && [span.min(), span.max()].into_iter().any(|t| {
                left.evaluate_point(t)
                    .ok()
                    .zip(right.evaluate_point(t).ok())
                    .is_some_and(|(a, b)| a.distance(b) < tolerance)
            });
        if !collapsed {
            return trial(centre, left, right);
        }
        // Start each fit from the same curves, before the skin synchronizes
        // knots or moves a shared endpoint.
        let [source, a, b] = [centre.copy(), left.copy(), right.copy()];
        let original = trial(centre, left, right)?;
        let radius_check = |skin: &BSplineSurface, cl: &BSplineCurve| match round_within_radius(
            k, skin, cl, radius, tolerance,
        ) {
            Ok(within) => Ok(Some(within)),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            Err(_) => Ok(None),
        };
        if radius_check(&original, centre)? == Some(true) {
            return Ok(original);
        }
        for parts in [2_u32, 4] {
            k.check_cancelled(FIT)?;
            let refit = || -> Result<_> {
                let mut cl = source.copy();
                let [mut a, mut b] = [a.copy(), b.copy()];
                for rail in [&mut a, &mut b] {
                    let (knots, _) = rail.knots(None)?;
                    for pair in knots.windows(2) {
                        let [first, last] = *pair else {
                            continue;
                        };
                        for i in 1..parts {
                            let t = first + (last - first) * f64::from(i) / f64::from(parts);
                            if t > first && t < last {
                                rail.insert_one_knot(t, 1)?;
                            }
                        }
                    }
                }
                let skin = trial(&mut cl, &mut a, &mut b)?;
                Ok((skin, cl, a, b))
            };
            match refit() {
                Ok((skin, cl, a, b)) => {
                    if radius_check(&skin, &cl)? == Some(true) {
                        *centre = cl;
                        *left = a;
                        *right = b;
                        return Ok(skin);
                    }
                }
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                _ => {}
            }
        }
        k.check_cancelled(FIT)?;
        Ok(original)
    }

    /// The two contact rails close to one point at either end of the round.
    /// Use their own end parameters: the skin may still have to synchronize them.
    pub(crate) fn has_point_end([left, right]: [&BSplineCurve; 2], tolerance: f64) -> Result<bool> {
        let [a, b] = [left, right].map(BSplineCurve::natural_interval);
        for (u, v) in [(a.min(), b.min()), (a.max(), b.max())] {
            if left.evaluate_point(u)?.distance(right.evaluate_point(v)?) < tolerance {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Require the radius bound over the full fitting domain, including
    /// for modes without normal refinement. Publish the three curves only
    /// with a certified skin. A mirrored skin is bounded about the centre
    /// reflected across each chord, a complement about the centre itself.
    pub(crate) fn create_radius_checked_skin(
        &self,
        k: &Kernel,
        tolerance: f64,
        radius: f64,
        centre: &mut BSplineCurve,
        rails: [&mut BSplineCurve; 2],
    ) -> Result<BSplineSurface> {
        self.fit_circular_skin(
            k,
            tolerance,
            FilletSolverType::ConstRadius,
            centre,
            rails,
            Some((radius, crate::blend::fillet_intersector::SKIN_ROUNDS)),
        )
    }

    /// The initial fit and every refit can move knots. Publish the
    /// curves together only when the entire construction succeeds.
    /// `bound` is a radius the skin must meet and the refits allowed for it.
    fn fit_circular_skin(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &mut BSplineCurve,
        [rail1, rail2]: [&mut BSplineCurve; 2],
        bound: Option<(f64, usize)>,
    ) -> Result<BSplineSurface> {
        let (mut center, mut left, mut right) = (
            center_line.clone_exact(),
            rail1.clone_exact(),
            rail2.clone_exact(),
        );
        let skin = self.fit_circular_skin_in_place(
            k,
            approx_tol_3d,
            solver_type,
            &mut center,
            [&mut left, &mut right],
            bound,
        )?;
        (*center_line, *rail1, *rail2) = (center, left, right);
        Ok(skin)
    }

    fn fit_circular_skin_in_place(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &mut BSplineCurve,
        [rail1, rail2]: [&mut BSplineCurve; 2],
        bound: Option<(f64, usize)>,
    ) -> Result<BSplineSurface> {
        use crate::blend::fillet_intersector::mirrored_round_within_radius;
        use crate::blend::fillet_intersector::round_within_radius;
        use crate::blend::fillet_intersector::SKIN_ROUNDS;
        use crate::geom::tol::ANG_TOL_RAD;
        const OP: &str =
            "blend::fillet_standard_solver::p2::CircularCrossSectionFsg::create_surface";
        let radius = bound.map(|(r, _)| r);
        let limit = if one_point_skin_asked() {
            0
        } else {
            bound.map_or(SKIN_ROUNDS, |(_, rounds)| rounds)
        };
        let fit = |centre: &mut BSplineCurve, left: &mut BSplineCurve, right: &mut BSplineCurve| {
            self.create_surface_of_sections(
                k,
                approx_tol_3d,
                solver_type.ball_radius_varies(),
                centre,
                left,
                right,
            )
        };
        let mut skin = fit(center_line, rail1, rail2)?;
        let span = rail1.natural_interval();
        // Refinement is specific to collapsed circular sections. A caller
        // asking for a radius bound still needs it on a single-pass fit.
        if solver_type != FilletSolverType::ConstRadius
            || self.approximate_arcs
            || self.mirror
            || self.complement
            || !Self::has_point_end([rail1, rail2], approx_tol_3d)?
        {
            if let Some(r) = radius {
                // A mirrored section is the circle about the centre reflected
                // across its chord. A complement keeps the centre.
                let certified = if self.mirror {
                    mirrored_round_within_radius(
                        k,
                        &skin,
                        center_line,
                        [&*rail1, &*rail2],
                        r,
                        approx_tol_3d,
                    )?
                } else {
                    round_within_radius(k, &skin, center_line, r, approx_tol_3d)?
                };
                if !certified {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::NotCertified {
                            halvings: 0,
                            stations: rail1.knots(None)?.0.len(),
                        },
                    ));
                }
            }
            return Ok(skin);
        }

        // The interior column is interpolated through all sections. Adding
        // a station can move its worst turn into a neighbouring span. Refine
        // the whole fit together, retaining both rail curves by knot insertion.
        // A clustered rail can require many whole-vector repairs per
        // proposal. Share the skin's station budget across both rails
        // and every round. A fixed rail never spends this budget.
        let mut passes = rail1
            .nurb_ref()?
            .knots()
            .len()
            .saturating_mul(crate::blend::fillet_intersector::SKIN_STATION_FACTOR);
        // A single sequence of fits serves both checks. Do not start a
        // new sequence for every subdivision of the original rails.
        let mut rounds = 0;
        loop {
            let knots = rail1.knots(None)?.0;
            let mut candidates = Vec::new();
            let mut worst: f64 = 0.;
            for pair in knots.windows(2) {
                k.check_cancelled(OP)?;
                let [a, b] = *pair else {
                    return Err(defect(OP, "a span has two knots"));
                };
                let (split, turn) =
                    checked_span_turn(&skin, center_line, [rail1, rail2], [a, b], approx_tol_3d)?;
                if let Some(mid) = split {
                    candidates.push([a, mid, b]);
                }
                worst = worst.max(turn);
            }
            // Detect an unsupported continuation on the very first fit.
            // Refining the rails cannot change the centre's end polynomial.
            let domain = center_line.natural_interval();
            let extended = span.min() < domain.min() || span.max() > domain.max();
            if worst < ANG_TOL_RAD || (rounds == 0 && extended) {
                let certified = match radius {
                    Some(r) => round_within_radius(k, &skin, center_line, r, approx_tol_3d)?,
                    None => true,
                };
                if worst < ANG_TOL_RAD && certified {
                    return Ok(skin);
                }
            }
            // Only a failed fit needs to test proposed knots.
            let mut splits = Vec::new();
            if rounds < limit {
                k.check_cancelled(OP)?;
                let mut left = station_check(rail1)?;
                let mut right = station_check(rail2)?;
                let mut repair = || {
                    k.check_cancelled(OP)?;
                    passes = passes.checked_sub(1).ok_or_else(|| {
                        SolidError::blend(
                            OP,
                            BlendFailure::NotCertified {
                                halvings: rounds,
                                stations: knots.len(),
                            },
                        )
                    })?;
                    Ok(())
                };
                for span @ [_, mid, _] in candidates {
                    if left(span, &mut repair)? && right(span, &mut repair)? {
                        splits.push(mid);
                    }
                }
            }
            if splits.is_empty() {
                // A fit inside the normal limit could only reach this
                // point by failing its own radius check.
                if worst < ANG_TOL_RAD {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::NotCertified {
                            halvings: rounds,
                            stations: knots.len(),
                        },
                    ));
                }
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SkinNormalPastStationCap {
                        asked: ANG_TOL_RAD,
                        reached: worst,
                        stations: knots.len(),
                        rounds,
                    },
                ));
            }
            k.check_cancelled(OP)?;
            rail1.insert_knots(&splits)?;
            rail2.insert_knots(&splits)?;
            skin = fit(center_line, rail1, rail2)?;
            rounds += 1;
        }
    }

    /// [`CircularCrossSectionFsg::create_surface`] with each section the circle along which
    /// a ball whose radius varies touches the balls' envelope (`ball_radius_varies`), or
    /// else the circle about the centre through both rails: a ball's great circle, and for
    /// a round square to its edge ([`RoundSection::SquareToEdge`]) the circle in the
    /// station's plane, where the centre and both rails lie.
    ///
    /// # Errors
    ///
    /// Those of [`CircularCrossSectionFsg::create_surface_from_curves`].
    pub fn create_surface_of_sections(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        ball_radius_varies: bool,
        center_line: &mut BSplineCurve,
        rail1: &mut BSplineCurve,
        rail2: &mut BSplineCurve,
    ) -> Result<BSplineSurface> {
        let need_g1_continuity = false;
        // (SM_FS_CONST_RADIUS: "bNeedG1Continuity = TRUE; // fix it later" is commented
        // out upstream)
        // the centre line is a plain SmBSplineCurve here, so its virtuals are the
        // B-spline ones
        let mut cl = Curve::from(core::mem::take(center_line));
        let r = self.create_surface_from_curves_of_balls(
            k,
            &mut cl,
            rail1,
            rail2,
            approx_tol_3d,
            need_g1_continuity,
            ball_radius_varies,
        );
        let CurveKind::BSpline(b) = cl.into_kind() else {
            return Err(SolidError::invalid_input(
                "blend::fillet_standard_solver::p2::CircularCrossSectionFsg::create_surface",
                "the centre line changed kind",
            ));
        };
        *center_line = b;
        r
    }

    /// Seek the bound of [`Self::create_radius_checked_skin`] at a collapsed
    /// end without requiring it (#3750). If two further halvings of the spans
    /// cannot prove it with the normals within their limit, or the sections are
    /// not refined at all, the ordinary
    /// skin of [`Self::create_surface`] stands with its own curves. The
    /// caller's curves change only on success.
    pub(crate) fn create_radius_preferred_skin(
        &self,
        k: &Kernel,
        tolerance: f64,
        radius: f64,
        centre: &mut BSplineCurve,
        [left, right]: [&mut BSplineCurve; 2],
    ) -> Result<BSplineSurface> {
        const OP: &str = "blend::fillet_standard_solver::p2::create_radius_preferred_skin";
        const ROUNDS: usize = 2;
        let solver = FilletSolverType::ConstRadius;
        let [mut axis, mut a, mut b] = [&*centre, &*left, &*right].map(BSplineCurve::clone_exact);
        let mut skin = self.create_surface(k, tolerance, solver, &mut axis, &mut a, &mut b)?;
        if !(self.approximate_arcs || self.mirror || self.complement) {
            // A refused trial leaves the ordinary curves as they are.
            let bound = Some((radius, ROUNDS));
            match self.fit_circular_skin(k, tolerance, solver, &mut axis, [&mut a, &mut b], bound) {
                Ok(certified) => skin = certified,
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                Err(_) => k.check_cancelled(OP)?,
            }
        }
        (*centre, *left, *right) = (axis, a, b);
        Ok(skin)
    }
}

/// What [`CircularCrossSectionFsg::piecewise_surface`] needs to build each piece of a
/// round whose law has corners by its definition (not the fork's, #430): the solver's
/// stations, the faces the ball rolls on, the rails' uv curves on them (rebuilt with the
/// rails where the pieces are definitions) and what the generator reads off the solver.
pub struct PieceDefinitionInputs<'a> {
    /// The solver's stations, each at its rail parameter (`curve_parameter`) and its law
    /// parameter (the first user double).
    pub points: &'a [TsectPnt],
    /// The two faces the ball rolls on.
    pub surfaces: [&'a Surface; 2],
    /// The rails' uv curves on them.
    pub uv: [&'a mut BSplineCurve; 2],
    /// What the generator reads off the solver.
    pub ball: &'a CircleBall,
}

/// The pieces of a round whose law has corners built by their definitions, in order, with
/// the curves each piece's definition rebuilt on its stations: the centre line, the rails
/// and their uv curves.
struct PieceDefinitions {
    surfaces: Vec<Surface>,
    centres: Vec<BSplineCurve>,
    rails: [Vec<BSplineCurve>; 2],
    uvs: [Vec<BSplineCurve>; 2],
}

/// Puts `piece`'s weights on `joined`'s homogeneous scale where `piece`'s u-min side
/// meets `joined`'s u-max side (#14405): one factor on every weight of `piece`, which
/// leaves it the same surface, matching the weights at the joint's two ends, where the
/// rails' pieces meet (the geometric mean of the two ends' ratios where they differ).
/// `BSplineCurve::create_by_joining` scales the rails' pieces so, and `JoinSurface`
/// averages the boundary rows as they are: unmatched, the joined row's weights are
/// neither piece's and move the spans either side of the joint off both, the rails' iso
/// curves with them. Nothing to do unless both surfaces are rational.
///
/// # Errors
///
/// `SM_ERR` for a weight at the joint's ends that is not positive.
fn scale_to_joint(joined: &BSplineSurface, piece: &mut BSplineSurface) -> Result<()> {
    let (Some(a), Some(b)) = (joined.gw_nurb(), piece.gw_nurb()) else {
        return Ok(());
    };
    if !(a.is_rational() && b.is_rational()) {
        return Ok(());
    }
    let ratio = |ja: usize, jb: usize| -> Result<f64> {
        let wa = a.cpt(a.n(), ja)?.w;
        let wb = b.cpt(0, jb)?.w;
        let r = wa / wb;
        if wa > 0.0 && wb > 0.0 && r.is_finite() {
            Ok(r)
        } else {
            Err(SolidError::blend_trace(
                OP_PIECEWISE,
                TraceFailure::JointWeightNotPositive {
                    joined: wa,
                    piece: wb,
                },
            ))
        }
    };
    let (r0, r1) = (ratio(0, 0)?, ratio(a.m(), b.m())?);
    let scale = if r0 == r1 {
        r0
    } else {
        crate::geom::vector3d::sqrt(r0 * r1)
    };
    if scale == 1.0 {
        return Ok(());
    }
    let nurb = piece.get_or_create_gw_nurb()?;
    for i in 0..=nurb.n() {
        for j in 0..=nurb.m() {
            let c = nurb.cpt_mut(i, j)?;
            *c = c.scale(scale);
        }
    }
    Ok(())
}

/// The joined curve of `pieces`, end to end in order (`CreateByJoining`).
fn joined_curve(mut pieces: Vec<BSplineCurve>) -> Result<BSplineCurve> {
    let mut joined = BSplineCurve::create_by_joining(&mut pieces, None)?;
    joined.set_out_of_bounds_enabled(true);
    Ok(joined)
}

impl CircularCrossSectionFsg {
    /// The fork's `SmGnSectionFSG::CircleSurface` where the centre line or a rail turns at
    /// `corners` (the first rail's interior knots where one of the three curves turns,
    /// `sm_FilletCurveCorners`; tangency-labs/smlib@6eecf04 and 5fbffc9): a skinned
    /// surface interpolates its sections smoothly, so across a turn (a corner of a
    /// variable radius) it would overshoot. The round is skinned piece by piece between
    /// the turns, each piece from copies of the three curves trimmed to its interval
    /// ([`Self::create_surface`], `CircleSurfaceFromCurves`), and the pieces joined there
    /// (`JoinSurface` in u, no knot removed: the surface turns). For a ball whose radius
    /// varies (a variable-radius or a constant-distance solver) the pieces are kept too,
    /// exact, with each corner's kind and ball ([`LawCornerPieces::classify`], 7babe17).
    ///
    /// Not the fork's (#430): with `definition`, where each piece is a round by its
    /// definition ([`Self::definition_surface`] on its own curves and stations, the law
    /// trimmed to its span, [`LawBall::span`]), the pieces are those definitions and the
    /// joined surface is their nets', each net first put on the joined surface's
    /// homogeneous scale at its joint (#14405: each net's weights are centred on 1, and
    /// `JoinSurface` averages unmatched boundary rows); the centre line, the rails and their
    /// uv curves are then the pieces' rebuilt ones joined, as a whole round's definition
    /// rebuilds them.
    ///
    /// # Errors
    ///
    /// Those of `Trim`, the pieces' skin or definitions, `JoinSurface`, `CreateByJoining`
    /// and the classification.
    #[allow(clippy::too_many_arguments)]
    pub fn piecewise_surface(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &mut BSplineCurve,
        rail1: &mut BSplineCurve,
        rail2: &mut BSplineCurve,
        corners: &[f64],
        definition: Option<PieceDefinitionInputs<'_>>,
    ) -> Result<(BSplineSurface, Option<LawCornerPieces>)> {
        use crate::nurbs::b_spline_curve_n_lib::TrimMode;
        use crate::nurbs::b_spline_surface::SurfParamType;
        // (a round square to its edge: its sections are the circles in the stations' planes)
        let ball_radius_varies = matches!(
            solver_type,
            FilletSolverType::VariableRadius | FilletSolverType::ConstDist
        ) && !definition.as_ref().is_some_and(|d| d.ball.square_to_edge());
        let ivl = rail1.natural_interval();
        let mut ends = vec![ivl.min()];
        ends.extend_from_slice(corners);
        ends.push(ivl.max());
        let mut definition = definition;
        let defined = match definition.as_mut() {
            Some(d) if ball_radius_varies => self.piece_definitions(
                k,
                approx_tol_3d,
                solver_type,
                [&*center_line, &*rail1, &*rail2],
                &ends,
                d,
            )?,
            _ => None,
        };
        let mut joined: Option<BSplineSurface> = None;
        let mut pieces = Vec::new();
        let mut joined_ends = Vec::new();
        for (i, span) in ends.windows(2).enumerate() {
            let [from, to] = *span else {
                continue;
            };
            // the piece: its definition (on its net), else its skin
            let (mut net, piece) =
                if let Some(surface) = defined.as_ref().and_then(|d| d.surfaces.get(i)) {
                    let crate::surface::surface::SurfaceKind::ProceduralBlend(pb) = surface.kind()
                    else {
                        return Err(defect(OP_PIECEWISE, PIECE_IS_PROCEDURAL_BLEND));
                    };
                    let mut net = pb.net().copy();
                    // each definition's net is on its own homogeneous scale (its section's
                    // weights centred on 1): the joined surface's, at their joint
                    if let Some(j) = joined.as_ref() {
                        scale_to_joint(j, &mut net)?;
                    }
                    (net, surface.clone())
                } else {
                    let mut trimmed = [center_line.copy(), rail1.copy(), rail2.copy()];
                    for curve in &mut trimmed {
                        let mut interval = Extent1d::from_min_max(from, to);
                        curve.trim(k, &mut interval, TrimMode::Notify)?;
                    }
                    let [mut cl, mut r1, mut r2] = trimmed;
                    let skin = self.create_surface_of_sections(
                        k,
                        approx_tol_3d,
                        ball_radius_varies,
                        &mut cl,
                        &mut r1,
                        &mut r2,
                    )?;
                    let piece = Surface::from(skin.copy());
                    (skin, piece)
                };
            if ball_radius_varies {
                pieces.push(piece);
            }
            // join the piece on at its u-min side; no knot removal there, the surface turns
            let next = match joined.as_mut() {
                None => net,
                Some(j) => j.join_surface(&mut net, SurfParamType::U, 0.0)?,
            };
            if ball_radius_varies {
                joined_ends.push(next.natural_uv_domain().max().x);
            }
            joined = Some(next);
        }
        let joined = joined.ok_or_else(|| defect(OP_PIECEWISE, PIECES_JOINED))?;
        let kept = if ball_radius_varies {
            Some(LawCornerPieces::classify(
                k,
                center_line,
                rail1,
                &ends,
                pieces,
                joined_ends,
                approx_tol_3d,
                ArcApproximation {
                    approximate_arcs: self.approximate_arcs,
                    tol_percent_radius: self.tol_percent_radius,
                },
            )?)
        } else {
            None
        };
        // the curves the definitions were built on, joined, as a whole round's definition
        // replaces them
        if let (Some(d), Some(inputs)) = (defined, definition) {
            let PieceDefinitions {
                centres,
                rails: [r1, r2],
                uvs: [u1, u2],
                ..
            } = d;
            let [uv1, uv2] = inputs.uv;
            *center_line = joined_curve(centres)?;
            *rail1 = joined_curve(r1)?;
            *rail2 = joined_curve(r2)?;
            *uv1 = joined_curve(u1)?;
            *uv2 = joined_curve(u2)?;
        }
        Ok((joined, kept))
    }

    /// Each piece of a round whose law has corners by its definition (not the fork's,
    /// #430): between each two of `ends` (the rails' parameters: their start, the law's
    /// corners, their end), [`Self::definition_surface`] on copies of the centre line, the
    /// rails and the uv curves trimmed there and on the solver's stations there (a corner
    /// is a station of both pieces), its law trimmed to their span. `None` where a piece is
    /// not one (its gate is a whole round's), or has fewer than two stations.
    ///
    /// # Errors
    ///
    /// Those of `Trim` and [`Self::definition_surface`].
    fn piece_definitions(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        curves: [&BSplineCurve; 3],
        ends: &[f64],
        inputs: &PieceDefinitionInputs<'_>,
    ) -> Result<Option<PieceDefinitions>> {
        use crate::nurbs::b_spline_curve_n_lib::TrimMode;
        let mut out = PieceDefinitions {
            surfaces: Vec::new(),
            centres: Vec::new(),
            rails: [Vec::new(), Vec::new()],
            uvs: [Vec::new(), Vec::new()],
        };
        let [center_line, rail1, rail2] = curves;
        let [uv1, uv2] = &inputs.uv;
        // (the whole loop's stations unwrapped before they are shared out, so that each
        // piece's lie on its own part of a closed edge)
        let unwrapped = match inputs.ball.law.as_ref() {
            Some(LawBall {
                has_edgeuse: true,
                edge: Some(edge),
                ..
            }) => closed_loop_ts(edge, inputs.points, approx_tol_3d)?,
            _ => None,
        };
        let all_points = unwrapped.as_deref().unwrap_or(inputs.points);
        for span in ends.windows(2) {
            let [from, to] = *span else {
                continue;
            };
            let mut trimmed = [
                center_line.copy(),
                rail1.copy(),
                rail2.copy(),
                uv1.copy(),
                uv2.copy(),
            ];
            for curve in &mut trimmed {
                let mut interval = Extent1d::from_min_max(from, to);
                curve.trim(k, &mut interval, TrimMode::Notify)?;
            }
            let points: Vec<TsectPnt> = all_points
                .iter()
                .filter(|p| from <= p.curve_parameter && p.curve_parameter <= to)
                .cloned()
                .collect();
            // the stations' span of the law's parameter
            let mut t0 = BIG_DOUBLE;
            let mut t1 = -BIG_DOUBLE;
            for p in &points {
                let t = p.user_doubles.first().copied().unwrap_or(f64::NAN);
                t0 = if t0 < t { t0 } else { t }; // smos_Min
                t1 = if t1 > t { t1 } else { t }; // smos_Max
            }
            if points.len() < 2 || t1 <= t0 {
                return Ok(None);
            }
            let mut ball = inputs.ball.clone();
            if let Some(law) = ball.law.as_mut() {
                law.span = Some(Extent1d::from_min_max(t0, t1));
            }
            let [mut cl, mut r1, mut r2, mut u1, mut u2] = trimmed;
            let Some(surface) = self.definition_surface(
                k,
                approx_tol_3d,
                solver_type,
                &mut cl,
                [&mut r1, &mut r2],
                &points,
                inputs.surfaces,
                [&mut u1, &mut u2],
                &ball,
            )?
            else {
                return Ok(None);
            };
            out.surfaces.push(surface);
            out.centres.push(cl);
            let [rails1, rails2] = &mut out.rails;
            rails1.push(r1);
            rails2.push(r2);
            let [uvs1, uvs2] = &mut out.uvs;
            uvs1.push(u1);
            uvs2.push(u2);
        }
        Ok(Some(out))
    }
}

const OP_PIECEWISE: &str = "blend::fillet_standard_solver::p2::piecewise_surface";
/// Why a piece's definition is a procedural blend: [`CircularCrossSectionFsg::piece_definitions`]
/// keeps only what [`CircularCrossSectionFsg::definition_surface`] built, and that is
/// `build_given_ball`'s `ProceduralBlend::create` or nothing.
const PIECE_IS_PROCEDURAL_BLEND: &str = "a piece's definition is the procedural blend \
     `definition_surface` built for it, which builds no other kind";
/// Why [`CircularCrossSectionFsg::piecewise_surface`] joins at least one piece: its ends
/// are the first rail's two ends with the corners between, so there is at least one span,
/// and each span joins its piece or returns.
const PIECES_JOINED: &str = "the spans between the rail's two ends and its corners number \
     at least one, and each joins its piece";
/// Why the law curve's canonical data has a multiplicity for each knot: `GetCanonical`
/// gives the unique knots and their multiplicities as pairs.
const KNOT_MULTIPLICITIES: &str =
    "a B-spline curve's canonical data gives one multiplicity for each unique knot";

/// The most bisection steps a variable round's definition takes to find where its law falls
/// to the tolerance in the span of stations where it stops being positive (64: past the
/// span's rounding, where the bisection stops on its own).
const CROSSING_STEPS: usize = 64;

/// What the fork's circle generator reads off its solver for the round by its definition
/// (`SmGnSectionFSG::CircleSurface`, cc08236): a constant-radius solver's radii
/// (`static_cast<SmConstantRadiusFS *>(&rFilletSolver)->GetFilletRadius(0)`, `(1)`;
/// `None` for another class) and its angle tolerance (`GetThisAngTolRad`, the corners').
#[derive(Clone, Debug)]
pub struct CircleBall {
    /// The constant-radius solver's radii.
    pub radii: Option<[f64; 2]>,
    /// A constant-distance solver's chord (`GetDistance`; the linear generator's, #2486).
    pub chord: Option<f64>,
    /// The chamfer's sizes the solver was made for ([`FilletSolver::chamfer`]; the linear
    /// generator's, #2486).
    ///
    /// [`FilletSolver::chamfer`]: crate::blend::fillet_solver::p1::FilletSolver::chamfer
    pub chamfer: Option<crate::surface::procedural_blend::chamfer::ChamferDefinition>,
    /// Whether that chamfer keeps its edge's own offset beside a curved face
    /// ([`FilletSolver::chamfer_keeps_own_offset`]).
    ///
    /// [`FilletSolver::chamfer_keeps_own_offset`]: crate::blend::fillet_solver::p1::FilletSolver::chamfer_keeps_own_offset
    pub keeps_own_offset: bool,
    /// `GetThisAngTolRad()`.
    pub ang_tol_rad: f64,
    /// A variable-radius solver's round (`static_cast<SmVariableRadiusFS *>`, 0d43b4c;
    /// `None` for another class).
    pub law: Option<LawBall>,
}

impl CircleBall {
    /// Whether the round is a variable-radius law's built square to its edge
    /// ([`RoundSection::SquareToEdge`]): its sections are circles in the stations' planes,
    /// not the balls' touch circles.
    #[must_use]
    pub fn square_to_edge(&self) -> bool {
        self.law
            .as_ref()
            .is_some_and(|l| l.law.section == RoundSection::SquareToEdge)
    }
}

/// What the fork's circle generator reads off a variable-radius solver (0d43b4c,
/// b8e3594): whether it rounds an edge (`GetEdgeuse(0) != NULL`; a corner's variable
/// ball has none), its base curve (`SM_CAST_PTR(SmBSplineCurve, GetBaseCurve())`), and
/// its law, the law's interval and orientation.
#[derive(Clone, Debug)]
pub struct LawBall {
    /// `GetEdgeuse(0) != NULL`.
    pub has_edgeuse: bool,
    /// `SM_CAST_PTR(SmBSplineCurve, GetBaseCurve())`.
    pub edge: Option<BSplineCurve>,
    /// `GetFilletLaw()`.
    pub law: FilletLaw,
    /// `GetFilletLawInterval()`.
    pub interval: Extent1d,
    /// `GetFilletLawOrientation()`.
    pub reverse: bool,
    /// Not the fork's (#430): for one piece of a round whose law has corners
    /// ([`CircularCrossSectionFsg::piecewise_surface`]), the edge's parameters the law is
    /// trimmed to, the piece's, so that a station at a corner takes its own side's slope;
    /// `None` for a whole round.
    pub span: Option<Extent1d>,
}

/// `sm_LawInParameter` (the fork's 0d43b4c): the variable radius solver's law as a curve
/// over the edge's parameter t, the radius its x, exactly the solver's (its law curve
/// mapped by the law's interval, edge map and orientation, all affine in t; a linear law
/// as a line); `None` where the law is of another kind or an interval has no length.
///
/// # Errors
///
/// Those of the law curve's canonical data, the linear law's evaluation and
/// `CreateCanonical`.
pub fn law_in_parameter(lb: &LawBall) -> Result<Option<BSplineCurve>> {
    use crate::blend::fillet_standard_solver::p1::FilletLawKind;
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    let ivl = lb.interval;
    let reverse = lb.reverse;
    let law = &lb.law;
    let has_lengths = ivl.length() > 0.0 && law.edge_map.length() > 0.0;
    if !has_lengths {
        return Ok(None);
    }
    // the law's parameter at t: m0 + (m1 - m0) T, T = (t - t0) / (t1 - t0), or
    // (t1 - t) / (t1 - t0) reversed
    let (t0, t1) = (ivl.min(), ivl.max());
    let (m0, m1) = (law.edge_map.min(), law.edge_map.max());
    let db = (m1 - m0) / (t1 - t0) * (if reverse { -1.0 } else { 1.0 });
    let da = if reverse {
        m0 + (m1 - m0) * t1 / (t1 - t0)
    } else {
        m0 - (m1 - m0) * t0 / (t1 - t0)
    };
    let curve = match &law.kind {
        FilletLawKind::BSpline { law_curve, .. } => {
            let c = law_curve.canonical()?;
            // the knots taken to t (t = (k - a) / b), in their order along t
            let lk = c.knots.len();
            let lc = c.control_points.len();
            let mut t_knots = Vec::new();
            let mut t_mult = Vec::new();
            for i in 0..lk {
                let kk = if db > 0.0 { i } else { lk - 1 - i };
                let (Some(&kn), Some(&m)) = (c.knots.get(kk), c.knot_multiplicities.get(kk)) else {
                    return Err(defect(OP_LAW, KNOT_MULTIPLICITIES));
                };
                t_knots.push((kn - da) / db);
                t_mult.push(m);
            }
            let mut t_cps = Vec::new();
            let mut t_wts = Vec::new();
            let rational = c.weights.len() == lc;
            // the control points in their order along t (index kk = i, or lc - 1 - i)
            let mut ordered: Vec<_> = c.control_points.iter().copied().enumerate().collect();
            let forward = db > 0.0;
            if !forward {
                ordered.reverse();
            }
            for (kk, cp) in ordered {
                t_cps.push(cp);
                if rational {
                    t_wts.push(c.weights.get(kk).copied().unwrap_or(f64::NAN));
                }
            }
            Some(BSplineCurve::create_canonical(&CanonicalData {
                dim: c.dim,
                degree: c.degree,
                control_points: &t_cps,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &t_mult,
                knots: &t_knots,
                knot_type: KnotType::Unspecified,
                weights: if t_wts.len() == lc {
                    Some(&t_wts)
                } else {
                    None
                },
                trim: None,
            })?)
        }
        FilletLawKind::Linear { .. } => {
            let mut l = law.clone();
            let r0 = l.evaluate(t0, &ivl, reverse)?;
            let r1 = l.evaluate(t1, &ivl, reverse)?;
            let cps = [Point3::new(r0[0], 0.0, 0.0), Point3::new(r1[0], 0.0, 0.0)];
            Some(BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 1,
                control_points: &cps,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[2, 2],
                knots: &[t0, t1],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })?)
        }
        FilletLawKind::Base => None,
    };
    Ok(curve.map(|mut c| {
        c.set_out_of_bounds_enabled(true);
        c
    }))
}

const OP_LAW: &str = "blend::fillet_standard_solver::p2::law_in_parameter";

impl CircularCrossSectionFsg {
    /// The fork's `SmGnSectionFSG::CircleSurface` gate (cc08236, 308cc40, c596548;
    /// WR-698): a ball of one radius between faces that are NURBS surfaces is the round by
    /// its definition, the order-1 section's `Build` with the rails and uv curves
    /// replaced ([`GnSectionFsg::build_given_ball`]), unless the rails or the centre line
    /// turn at a knot (`sm_FilletCurveCorners`: the pieces are built as before) or the radius
    /// law has a corner there however slight ([`round_corners`](super::touch_circle::round_corners), not the fork's), a face is
    /// not an offset of a NURBS surface (or is a blend by its definition, unless the ball is
    /// of one radius and the face a round of one radius between NURBS faces: c5b6bb7,
    /// WR-714), the circle is
    /// not exact (approximated, mirrored or the larger arc), the solver is neither a
    /// constant-radius one with one radius above the tolerance nor (0d43b4c, b8e3594) an
    /// edge's variable-radius one whose law is a B-spline or linear one, its base curve a
    /// B-spline curve and its law above the tolerance over the solver's stations (one piece
    /// of a law-cornered round, not the fork's, #430: over its stations on the edge, the
    /// piece then taking the stations on past the edge's ends while the law stays so and
    /// running on into the span where it stops, so as to reach past the end faces' cuts),
    /// the circles sweep a cylinder or revolve a torus (which
    /// stay those exact surfaces), the rails meet at an end (the section fades to a point
    /// there, which the definition takes only between supports of one height profile,
    /// [`SharedProfile`]), or the solver's rails are not the
    /// ball's feet on the two faces everywhere (a rail held on a face's boundary while the ball rolls on its edge).
    /// `None`: the round is built as before.
    ///
    /// # Errors
    ///
    /// Those of the corners, the sweep and revolve tests, the evaluations and `Build`.
    #[allow(clippy::too_many_arguments)]
    pub fn definition_surface(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &mut BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        points: &[TsectPnt],
        surfaces: [&Surface; 2],
        uv: [&mut BSplineCurve; 2],
        ball: &CircleBall,
    ) -> Result<Option<Surface>> {
        use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve};
        use crate::blend::fillet_section::definition_box::definition_enclosable;
        use crate::blend::fillet_section::interval::Ivl;
        use crate::blend::fillet_section::section::{
            rolled_on, ArcSection, GnLawRound, GnSectionFsg,
        };
        use crate::blend::fillet_section::shared_profile::SharedProfile;
        use crate::blend::fillet_standard_solver::touch_circle::round_corners;
        use crate::surface::surface::SurfaceKind;
        // (not upstream: the definition is the rolling ball's; a round square to its edge
        // is the skin of its stations' circles)
        if ball.square_to_edge() {
            return Ok(None);
        }
        let [rail1, rail2] = rails;
        let corners = round_corners(center_line, rail1, rail2, points, ball)?;
        if !corners.is_empty() {
            return Ok(None);
        }
        let arcs = ArcSection {
            approximate_arcs: self.approximate_arcs,
            tol_percent_radius: self.tol_percent_radius,
            mirror: self.mirror,
            complement: self.complement,
        };
        let [s1, s2] = surfaces;
        let (SurfaceKind::OffsetSurface(o1), SurfaceKind::OffsetSurface(o2)) =
            (s1.kind(), s2.kind())
        else {
            return Ok(None);
        };
        if !arcs.is_exact_circle() {
            return Ok(None);
        }
        let rolled = [rolled_on(o1), rolled_on(o2)];
        let bases = [rolled[0].as_ref(), rolled[1].as_ref()];
        // (a face that is itself a blend by its definition takes a ball of one radius, on a
        // round of one radius between NURBS faces: the definition its certificate encloses;
        // c5b6bb7, WR-714)
        let constant_ball = solver_type == FilletSolverType::ConstRadius;
        for b in bases {
            let nurbs = match b.kind() {
                SurfaceKind::BSpline(_)
                | SurfaceKind::Plane(_)
                | SurfaceKind::SurfOfRevolution(_)
                | SurfaceKind::SurfOfExtrusion(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_) => true,
                SurfaceKind::ProceduralBlend(_) => constant_ball && definition_enclosable(b),
                _ => false,
            };
            if !nurbs {
                return Ok(None);
            }
        }
        // the ball's radius: the constant radius solver's, the same for both faces; or the
        // variable radius solver's law over the edge's curve (law_in_parameter, 0d43b4c)
        let mut radius = 0.0;
        let mut law_curves: Option<(BSplineCurve, BSplineCurve, Vec<TsectPnt>, Option<Extent1d>)> =
            None;
        let mut constant_law_radius: Option<f64> = None;
        match (solver_type, ball.radii, ball.law.as_ref()) {
            (FilletSolverType::ConstRadius, Some([r0, r1]), _) => {
                let above_tol = r0 > approx_tol_3d;
                if !above_tol || r1 != r0 {
                    return Ok(None);
                }
                radius = r0;
            }
            // (an edge's round: a variable ball a corner rolls about its own curve stays
            // the corner's, b8e3594)
            (FilletSolverType::VariableRadius, _, Some(lb)) if lb.has_edgeuse => {
                let Some(edge) = &lb.edge else {
                    return Ok(None);
                };
                if points.len() < 2 {
                    return Ok(None);
                }
                let mut leader = edge.copy();
                // (on a closed edge the station that closes the loop is dropped on its start:
                // its t unwrapped to the loop's end)
                let unwrapped = closed_loop_ts(&leader, points, approx_tol_3d)?;
                let points = unwrapped.as_deref().unwrap_or(points);
                // The edge's curve cut to where the stations are: an unbounded line is held as a
                // NURB a million times the part's size, whose control points round at about
                // 1e-9 mm, and every move of the round's frame (its recertificate is taken in its
                // own) carries that rounding into the leader, past the round's bound. Cut, its
                // control points are of the part's size; the round is built on the cut curve.
                let station_ts = points
                    .iter()
                    .filter_map(|p| p.user_doubles.first().copied())
                    .filter(|t| t.is_finite());
                let (lo, hi) = station_ts
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| {
                        (lo.min(t), hi.max(t))
                    });
                let whole = leader.natural_interval();
                if lo < hi {
                    let mut cut = Extent1d::from_min_max(lo.max(whole.min()), hi.min(whole.max()));
                    if cut.length() > 0.0 && cut != whole {
                        leader.trim(
                            k,
                            &mut cut,
                            crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                        )?;
                    }
                }
                leader.set_out_of_bounds_enabled(true);
                let Some(mut law) = law_in_parameter(lb)? else {
                    return Ok(None);
                };
                // (the law's own parameters, the edge's, before any piece's cut)
                let own = law.natural_interval();
                // (one piece of a law-cornered round: the law cut at the piece's corners, so
                // carried on past them with the piece's own end spans, as past the law's own
                // ends, which the stations run beyond)
                if let Some(span) = lb.span {
                    let whole = own;
                    let mut cut = Extent1d::from_min_max(
                        span.min().max(whole.min()),
                        span.max().min(whole.max()),
                    );
                    if cut.length() <= 0.0 {
                        return Ok(None);
                    }
                    if cut != whole {
                        law.trim(
                            k,
                            &mut cut,
                            crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
                        )?;
                        law.set_out_of_bounds_enabled(true);
                    }
                }
                // the solver's stations run past the edge's ends, the law continued there:
                // a ball of the law's radius exists over them only where it stays positive
                // (an enclosure of the law). A whole round, the fork's, asks it over all of
                // them. One piece of a law-cornered round (not the fork's, #430) asks it over
                // each span between two stations: the piece is the stations on the law's own
                // parameters, the edge's, over which it must stay positive, and the stations
                // on from them until it does not, the end faces cutting the rest away. Into
                // the span where it stops, the piece runs on halfway to where the law falls
                // to the tolerance: past its last station, which is at or past its ends there
                // (the corners' rail ends are stations, where a ball touches), so that the end
                // face's cut is inside it, as it is inside the solver's rails, and clear of
                // where the ball fades to a point
                let law_n = NurbsCurve::of(&law)?;
                let t_of = |p: &TsectPnt| p.user_doubles.first().copied().unwrap_or(f64::NAN);
                let mut by_t: Vec<&TsectPnt> = points.iter().collect();
                by_t.sort_by(|a, b| t_of(a).total_cmp(&t_of(b)));
                // the law above the tolerance over t from `t0` to `t1` (t0 <= t1)
                let stays = |t0: f64, t1: f64| {
                    t0 <= t1
                        && curve_derivs_over(&law_n, Ivl::new(t0, t1), 0, None)
                            .ok()
                            .and_then(|r| r.first().map(|r0| r0.x.lo > approx_tol_3d))
                            .unwrap_or(false)
                };
                if lb.span.is_none() {
                    // a whole round, the fork's (0d43b4c): its law above the tolerance over
                    // all the solver's stations
                    let (Some(&a), Some(&b)) = (by_t.first(), by_t.last()) else {
                        return Ok(None);
                    };
                    let (t0, t1) = (t_of(a), t_of(b));
                    let whole = t1 > t0 && stays(t0, t1);
                    if !whole {
                        return Ok(None);
                    }
                    // Record when the law is identically one positive radius so that if
                    // normal-plane certification along the edge curve fails to certify
                    // (e.g. near an evolute of a tightly curved continuation edge), we can
                    // retry with the rolling-ball centre-line parameterization while
                    // keeping the law-parameterized definition everywhere it certifies.
                    let c = law.canonical()?;
                    constant_law_radius = c.control_points.first().map(|p| p.x).filter(|&r0| {
                        r0.is_finite()
                            && r0 > approx_tol_3d
                            && c.control_points.iter().all(|p| p.x == r0)
                            && (c.weights.is_empty()
                                || c.weights.iter().all(|&w| w.is_finite() && w > 0.0))
                    });
                    law_curves = Some((leader, law, points.to_vec(), None));
                } else {
                    let positive = |a: &TsectPnt, b: &TsectPnt| stays(t_of(a), t_of(b));
                    let on_edge = |p: &&TsectPnt| own.contains_value(t_of(p), 0.0);
                    let (Some(first), Some(last)) = (
                        by_t.iter().position(on_edge),
                        by_t.iter().rposition(on_edge),
                    ) else {
                        return Ok(None);
                    };
                    let span_positive = |i: usize| match (by_t.get(i), by_t.get(i + 1)) {
                        (Some(a), Some(b)) => positive(a, b),
                        _ => false,
                    };
                    if (first..last).any(|i| !span_positive(i)) {
                        return Ok(None);
                    }
                    let mut lo = first;
                    while lo > 0 && span_positive(lo - 1) {
                        lo -= 1;
                    }
                    let mut hi = last;
                    while span_positive(hi) {
                        hi += 1;
                    }
                    let (Some(&a), Some(&b)) = (by_t.get(lo), by_t.get(hi)) else {
                        return Ok(None);
                    };
                    // the round's end t into the span from `from` to `beyond`, over which the law
                    // is not positive: halfway from `from` to the law's crossing of the tolerance
                    // there (by bisection); `None` where the law does not fall to it at `beyond`
                    // or does not stay above it up to that end
                    let run_on = |from: &TsectPnt, beyond: Option<&&TsectPnt>| {
                        let t = t_of(from);
                        let Some(beyond) = beyond else {
                            return Some(t);
                        };
                        let (mut inside, mut outside) = (t, t_of(beyond));
                        if stays(outside, outside) {
                            return None;
                        }
                        for _ in 0..CROSSING_STEPS {
                            let mid = 0.5 * (inside + outside);
                            if mid == inside || mid == outside {
                                break;
                            }
                            if stays(mid, mid) {
                                inside = mid;
                            } else {
                                outside = mid;
                            }
                        }
                        let end = 0.5 * (t + inside);
                        stays(t.min(end), t.max(end)).then_some(end)
                    };
                    let before = lo.checked_sub(1).and_then(|i| by_t.get(i));
                    let after = by_t.get(hi + 1);
                    let (Some(start), Some(end)) = (run_on(a, before), run_on(b, after)) else {
                        return Ok(None);
                    };
                    let range = Extent1d::from_min_max(start, end);
                    if range.length() <= 0.0 {
                        return Ok(None);
                    }
                    // (the stations beyond a run-on end seed the round's end station there)
                    let first_kept = match before {
                        Some(_) if range.min() < t_of(a) => lo - 1,
                        _ => lo,
                    };
                    let last_kept = match after {
                        Some(_) if range.max() > t_of(b) => hi + 1,
                        _ => hi,
                    };
                    let kept = by_t
                        .get(first_kept..=last_kept)
                        .map(|run| run.iter().map(|&p| p.clone()).collect())
                        .unwrap_or_default();
                    law_curves = Some((leader, law, kept, Some(range)));
                }
            }
            _ => return Ok(None),
        }
        let cl = Curve::from(center_line.clone());
        let (sweep, revolve, _) =
            super::p1::circle_swept_or_revolved(k, &cl, rail1, rail2, approx_tol_3d)?;
        // a round whose rails meet at an end has no ball there. A piece of a law-cornered
        // round ends at its range instead, inside the rails, over which its law is enclosed
        // above the tolerance (`stays`): its rails may run on to where the ball fades to a
        // point
        let piece = matches!(law_curves, Some((_, _, _, Some(_))));
        let ivl = rail1.natural_interval();
        let ends = if piece {
            Vec::new()
        } else {
            vec![ivl.min(), ivl.max()]
        };
        let mut meet = false;
        for t in ends {
            let end1 = rail1.evaluate_point(t)?;
            let end2 = rail2.evaluate_point(t)?;
            meet |= end1.distance(end2) < approx_tol_3d;
        }
        if sweep || revolve {
            return Ok(None);
        }
        // where the rails meet the supports' normals agree, and the general station is
        // singular: only supports of one height profile, whose stations close on it, take the
        // round to its point (`fillet_section::shared_profile`)
        if meet {
            if !constant_ball {
                return Ok(None);
            }
            let middle = 0.5 * (ivl.min() + ivl.max());
            let mut feet = Vec::new();
            for t in [middle, ivl.min(), ivl.max()] {
                let (w0, w1) = (uv[0].evaluate_point(t)?, uv[1].evaluate_point(t)?);
                feet.push([w0.x, w0.y, w1.x, w1.y]);
            }
            // the ball's side of each support, in the middle of the round
            let centre = center_line.evaluate_point(middle)?;
            let mut sides = [1.0; 2];
            for ((side, base), (rail, w)) in sides
                .iter_mut()
                .zip(bases)
                .zip([(&*rail1, &*uv[0]), (&*rail2, &*uv[1])])
            {
                let at = w.evaluate_point(middle)?;
                let normal =
                    base.evaluate_normal(k, Point2::new(at.x, at.y), Side::Left, Side::Left)?;
                if (centre - rail.evaluate_point(middle)?).dot(normal) < 0.0 {
                    *side = -1.0;
                }
            }
            if SharedProfile::of(k, bases, sides, &feet, approx_tol_3d)?.is_none() {
                return Ok(None);
            }
        }
        // a ball of one radius between a plane and a wall pushed straight out of it: the
        // round on the profile's own parameter, its rows in closed form and its edges one
        // compact spline each (`fillet_section::wall_plane`); anything else as before
        let [uv_a, uv_b] = uv;
        if law_curves.is_none() && solver_type == FilletSolverType::ConstRadius {
            use crate::blend::fillet_section::wall_plane::wall_and_plane_round;
            match wall_and_plane_round(
                k,
                approx_tol_3d,
                center_line,
                [&mut *rail1, &mut *rail2],
                bases,
                [&mut *uv_a, &mut *uv_b],
                radius,
            ) {
                Ok(Some(s)) => return Ok(Some(s)),
                Err(e) if e.is_cancelled() => return Err(e),
                Ok(None) | Err(_) => {}
            }
        }
        let mut gn = GnSectionFsg::circle(arcs);
        let shortly = ball.law.as_ref().filter(|b| b.law.proves_shortly());
        if let Some(b) = shortly {
            gn = gn.proving_shortly(b.law.proof_pieces_left());
        }
        let law_round = law_curves
            .as_ref()
            .map(|(leader, law, kept, range)| GnLawRound {
                leader,
                law,
                points: kept,
                range: *range,
            });
        let first = gn.build_given_ball(
            k,
            center_line,
            [&mut *rail1, &mut *rail2],
            approx_tol_3d,
            bases,
            [&mut *uv_a, &mut *uv_b],
            radius,
            law_round.as_ref(),
        );
        if let Some(b) = shortly {
            b.law.count_proof_pieces(gn.pieces);
        }
        match first {
            Err(ref e) if matches!(e.blend_failure(), Some(BlendFailure::NotCertified { .. })) => {
                if let (Some(r0), Some(b)) = (constant_law_radius, ball.law.as_ref()) {
                    let left = b.law.proof_pieces_left();
                    let mut gn_const = GnSectionFsg::circle(arcs).proving_shortly(left);
                    let second = gn_const.build_given_ball(
                        k,
                        center_line,
                        [rail1, rail2],
                        approx_tol_3d,
                        bases,
                        [uv_a, uv_b],
                        r0,
                        None,
                    );
                    b.law.count_proof_pieces(gn_const.pieces);
                    second
                } else {
                    first
                }
            }
            other => other,
        }
    }
}

impl super::p1::LinearCrossSectionFsg {
    /// A chamfer by its definition (solidcore's, #2486): the
    /// section generator's chord, order 0, between the feet of the point at the solver's
    /// offsets off the two faces ([`GnSectionFsg::build_chord`]), keeping the chamfer's
    /// sizes: those the solver was made for, else its two offsets' setbacks at the wedge
    /// at the rails' start, or a constant-distance solver's chord between planes. The
    /// rails and uv curves become the stations' feet. `None` (built as before): a face
    /// that is not an offset of a NURBS surface (or is a blend by its definition), rails
    /// or a centre line that turn at a knot, rails that meet at an end, a centre line or a
    /// rail of no length (the offsets meet on an axis: a cylinder's rim chamfered by its
    /// radius is a cone to its apex, whose centre line and rail on the top are one point,
    /// and a section has no length to run along), a
    /// fixed chord on a curved face, a solver of another kind, or rails that are
    /// not those feet. An equal-setback solver gets its offsets from the wedge
    /// between the supports at the two feet.
    ///
    /// # Errors
    ///
    /// Those of the corners, the evaluations, the sizes (offsets that fold) and `Build`.
    #[allow(clippy::too_many_arguments)]
    pub fn definition_surface(
        &self,
        k: &Kernel,
        approx_tol_3d: f64,
        solver_type: FilletSolverType,
        center_line: &BSplineCurve,
        rails: [&mut BSplineCurve; 2],
        surfaces: [&Surface; 2],
        uv: [&mut BSplineCurve; 2],
        ball: &CircleBall,
    ) -> Result<Option<Surface>> {
        use crate::blend::fillet_section::section::{rolled_on, GnSectionFsg};
        use crate::blend::fillet_standard_solver::touch_circle::{
            corner_angle, fillet_curve_corners, rails_fold,
        };
        use crate::surface::procedural_blend::chamfer::{
            ChamferDefinition, ChamferSize, StationSize,
        };
        use crate::surface::surface::SurfaceKind;
        let [rail1, rail2] = rails;
        // a centre line or a rail of no length: the stations along it are one, built as
        // before (a cylinder's rim chamfered by its radius is the circle class's cone and
        // keeps its definition there, #17875)
        if center_line.is_degenerate(k, approx_tol_3d, None)?
            || rail1.is_degenerate(k, approx_tol_3d, None)?
            || rail2.is_degenerate(k, approx_tol_3d, None)?
        {
            return Ok(None);
        }
        let corners =
            fillet_curve_corners(center_line, rail1, rail2, corner_angle(ball.ang_tol_rad))?;
        if !corners.is_empty() {
            return Ok(None);
        }
        let [s1, s2] = surfaces;
        let (SurfaceKind::OffsetSurface(o1), SurfaceKind::OffsetSurface(o2)) =
            (s1.kind(), s2.kind())
        else {
            return Ok(None);
        };
        // a round's face, for a chamfer held at every station only: its net, where that lies
        // within the tolerance of the round (the certificate encloses no chord on a round by its
        // definition). There is no other way to build that chamfer (`NetNotCertified`), and one of
        // one offset beside a round is built as before
        let held = ball.chamfer.and_then(ChamferDefinition::station_size);
        // a distance and an angle held at every station have no record: that chamfer's face is
        // its net wherever it lies
        let on_angle = matches!(held, Some(StationSize::Angle(_)));
        let mut on_net = on_angle;
        let held = held.is_some();
        let rolled = [rolled_on(o1), rolled_on(o2)].map(|face| match face.kind() {
            SurfaceKind::ProceduralBlend(round) if held && round.def.bound <= approx_tol_3d => {
                on_net = true;
                std::borrow::Cow::Owned(Surface::from(round.net.clone()))
            }
            _ => face,
        });
        let bases = [rolled[0].as_ref(), rolled[1].as_ref()];
        let mut planes = true;
        for b in bases {
            match b.kind() {
                SurfaceKind::Plane(_) => {}
                SurfaceKind::BSpline(_)
                | SurfaceKind::SurfOfRevolution(_)
                | SurfaceKind::SurfOfExtrusion(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_) => planes = false,
                _ => return Ok(None),
            }
        }
        // the rails' start: the wedge between the faces there, from the centre's offsets
        // to the feet (the faces' normals towards the centre)
        let ivl = rail1.natural_interval();
        for t in [ivl.min(), ivl.max()] {
            if rail1.evaluate_point(t)?.distance(rail2.evaluate_point(t)?) < approx_tol_3d {
                return Ok(None);
            }
        }
        let s0 = center_line.natural_interval().min();
        let m = center_line.evaluate_point(s0)?;
        // each face's unit normal at its foot, turned towards the centre
        let mut inward = [Vec3::ZERO; 2];
        let across = [rail2.evaluate_point(s0)?, rail1.evaluate_point(s0)?];
        for ((((n, face), rail), w), across) in inward
            .iter_mut()
            .zip(bases)
            .zip([&*rail1, &*rail2])
            .zip([&*uv[0], &*uv[1]])
            .zip(across)
        {
            let p = w.evaluate_point(s0)?;
            let normal = face
                .evaluate_normal(k, Point2::new(p.x, p.y), Side::Left, Side::Left)?
                .unitize()?;
            // a held angle's centre may lie on or behind the distance's face (`HeldAngle`); the
            // other foot is always on the face's inward side
            let to = if on_angle { across } else { m };
            let off = to - rail.evaluate_point(s0)?;
            *n = if off.dot(normal) >= 0.0 {
                normal
            } else {
                normal * -1.0
            };
        }
        let [n1, n2] = inward;
        let wedge = PI - det::acos(n1.dot(n2).clamp(-1.0, 1.0));
        let (offsets, chamfer) = match (solver_type, ball.radii, ball.chord) {
            (FilletSolverType::ConstRadius, Some(r), _) => {
                if !(r[0] > approx_tol_3d && r[1] > approx_tol_3d) {
                    return Ok(None);
                }
                let sizes = match ball.chamfer {
                    Some(c) if c.holds(r) => c,
                    Some(_) => {
                        return Err(SolidError::invalid_input(
                            OP_LINEAR_DEF,
                            "the chamfer's sizes are not its solver's offsets",
                        ))
                    }
                    None => ChamferDefinition::of_offsets(r, wedge)?,
                };
                (r, sizes)
            }
            // a chord's offsets are constant only where the wedge is: between planes
            (FilletSolverType::ConstDist, _, Some(l)) if planes => {
                let sizes = ChamferDefinition::new(ChamferSize::Chord(l), wedge)?;
                (sizes.offsets()?, sizes)
            }
            (FilletSolverType::ConstDist, _, None) => {
                let Some(c) = ball.chamfer else {
                    return Ok(None);
                };
                let sizes = match c.station_size() {
                    Some(StationSize::Angle(_)) if planes => c.at_wedge(wedge)?,
                    _ if planes => ChamferDefinition::new(c.size, wedge)?,
                    Some(_) => c,
                    None => c.at_every_station()?,
                };
                (sizes.offsets()?, sizes)
            }
            _ => return Ok(None),
        };
        // between planes the chord is the plane through the feet, exact (#2486)
        if planes {
            return chord_between_planes(
                k,
                approx_tol_3d,
                center_line,
                [rail1, rail2],
                bases,
                uv,
                inward,
                offsets,
                chamfer,
            );
        }
        if ball.keeps_own_offset {
            if let Some(made) = chord_on_flat_faces(
                k,
                approx_tol_3d,
                center_line,
                [rail1, rail2],
                bases,
                [&*uv[0], &*uv[1]],
                inward,
                offsets,
                chamfer,
            )? {
                [*rail1, *rail2] = made.rails;
                for (w, on_face) in uv.into_iter().zip(made.uv) {
                    *w = on_face;
                }
                return Ok(Some(made.surface));
            }
        }
        // too large for a held angle: a foot turns back on the round. The certificate cannot prove
        // that strip, and takes seconds to find so at each size tried
        if on_angle {
            let normal_at = |face: &Surface, w: &BSplineCurve, t: f64| -> Result<Vec3> {
                let p = w.evaluate_point(t)?;
                face.evaluate_normal(k, Point2::new(p.x, p.y), Side::Left, Side::Left)
            };
            let [b1, b2] = bases;
            let [w1, w2] = [&*uv[0], &*uv[1]];
            // a held section lies in the plane of the two faces' normals at its feet
            let across = |t| Ok(normal_at(b1, w1, t)?.cross(normal_at(b2, w2, t)?));
            if rails_fold([&*rail1, &*rail2], approx_tol_3d, across)? {
                return Ok(None);
            }
        }
        let mut gn = GnSectionFsg::chord();
        let built = gn.build_chord(
            k,
            center_line,
            [rail1, rail2],
            approx_tol_3d,
            bases,
            uv,
            offsets,
            chamfer,
        )?;
        // on a round's net the chamfer is its own certified net alone: its definition would end
        // where the round's net does, and a later shell or fillet could not extend it past there
        Ok(built.map(|made| match made.kind() {
            SurfaceKind::ProceduralBlend(chord) if on_net => Surface::from(chord.net.clone()),
            _ => made,
        }))
    }
}

/// A chamfer built on the planes of flat faces ([`chord_on_flat_faces`]).
struct FlatChord {
    surface: Surface,
    rails: [BSplineCurve; 2],
    uv: [BSplineCurve; 2],
}

/// Not upstream (#36730): the chamfer beside a B-spline face that is flat under its rail, on that
/// flat's plane ([`flat_under`]): the plane [`chord_between_planes`] builds, with the rail's uv
/// curve on the face itself. `None` where a face is neither a plane nor flat there, or where the
/// rail does not run on the face as a line in its parameters: the chamfer is then built as between
/// curved faces.
///
/// # Errors
///
/// Those of [`chord_between_planes`] and the evaluations.
#[allow(clippy::too_many_arguments)]
fn chord_on_flat_faces(
    k: &Kernel,
    tol: f64,
    center_line: &BSplineCurve,
    rails: [&BSplineCurve; 2],
    faces: [&Surface; 2],
    uv: [&BSplineCurve; 2],
    inward: [Vec3; 2],
    offsets: [f64; 2],
    chamfer: crate::surface::procedural_blend::chamfer::ChamferDefinition,
) -> Result<Option<FlatChord>> {
    use crate::surface::surface::SurfaceKind;
    // each face's plane, and whether it is a spline's flat
    let plane_of = |face: &Surface, w: &BSplineCurve| -> Result<Option<(Surface, bool)>> {
        Ok(match face.kind() {
            SurfaceKind::Plane(plane) => Some((Surface::from(plane.clone()), false)),
            SurfaceKind::BSpline(_) => flat_under(face, w)?.map(|plane| (plane, true)),
            _ => None,
        })
    };
    let [face1, face2] = faces;
    let [w1, w2] = uv;
    let (Some((plane1, flat1)), Some((plane2, flat2))) =
        (plane_of(face1, w1)?, plane_of(face2, w2)?)
    else {
        return Ok(None);
    };
    let mut rails = rails.map(Clone::clone);
    let mut made_uv = uv.map(Clone::clone);
    let [rail1, rail2] = &mut rails;
    let [made1, made2] = &mut made_uv;
    let Some(surface) = chord_between_planes(
        k,
        tol,
        center_line,
        [rail1, rail2],
        [&plane1, &plane2],
        [made1, made2],
        inward,
        offsets,
        chamfer,
    )?
    else {
        return Ok(None);
    };
    // on a spline the rail keeps the face's own parameters: the line between its ends there
    let ivl = center_line.natural_interval();
    let ends = [ivl.min(), ivl.max()];
    for ((((made, w), rail), face), flat) in made_uv
        .iter_mut()
        .zip(uv)
        .zip(&rails)
        .zip(faces)
        .zip([flat1, flat2])
    {
        if !flat {
            continue;
        }
        let [a, b] = ends;
        let dim = made.dim;
        set_line(
            made,
            dim,
            [w.evaluate_point(a)?, w.evaluate_point(b)?],
            ends,
        )?;
        for i in 0..=FLAT_SAMPLES {
            let t = ivl.evaluate(f64::from(i) / f64::from(FLAT_SAMPLES));
            let p = made.evaluate_point(t)?;
            let on_face = face.evaluate_point(k, Point2::new(p.x, p.y))?;
            let apart = on_face.distance(rail.evaluate_point(t)?);
            if apart.is_nan() || apart > FLAT_RAIL_SHARE * tol {
                return Ok(None);
            }
        }
    }
    Ok(Some(FlatChord {
        surface,
        rails,
        uv: made_uv,
    }))
}

/// The parts of a flat face's rail between the points [`chord_on_flat_faces`] compares with its
/// line: both are straight, and a uneven parametrisation is furthest off near the middle.
const FLAT_SAMPLES: u32 = 8;
/// The share of the tolerance a rail's uv line may lie off its line in space.
const FLAT_RAIL_SHARE: f64 = 0.01;

/// The plane a B-spline `face` lies in all along the uv curve `w`: that of the control points of
/// the knot spans between its ends, where those lie in one plane to the rounding of their
/// coordinates. `None` for a face of another kind, and one that is not flat there.
///
/// # Errors
///
/// Those of the evaluations and the control points' reads.
fn flat_under(face: &Surface, w: &BSplineCurve) -> Result<Option<Surface>> {
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::nurbs::math::NOW;
    use crate::surface::plane::Plane;
    use crate::surface::surface::SurfaceKind;
    let SurfaceKind::BSpline(spline) = face.kind() else {
        return Ok(None);
    };
    let Some(net) = spline.gw_nurb() else {
        return Ok(None);
    };
    let ivl = w.natural_interval();
    let (a, b) = (w.evaluate_point(ivl.min())?, w.evaluate_point(ivl.max())?);
    // the control points of the spans `[a, b]` runs through
    let points_of = |knots: &[f64], degree: usize, a: f64, b: f64| -> Option<(usize, usize)> {
        let (low, high) = (a.min(b), a.max(b));
        let spans = || {
            knots.windows(2).enumerate().filter_map(|(i, s)| match s {
                [s0, s1] if s0 < s1 => Some((i, *s0, *s1)),
                _ => None,
            })
        };
        let first = spans().rfind(|&(_, s0, _)| s0 <= low)?.0;
        let last = spans().find(|&(_, _, s1)| high <= s1)?.0;
        Some((first.min(last).checked_sub(degree)?, first.max(last)))
    };
    let (p, q) = net.degrees();
    let (Some((i0, i1)), Some((j0, j1))) = (
        points_of(net.u_knots(), p, a.x, b.x),
        points_of(net.v_knots(), q, a.y, b.y),
    ) else {
        return Ok(None);
    };
    let mut points = Vec::new();
    for i in i0..=i1 {
        for j in j0..=j1 {
            let c = net.cpt(i, j)?;
            let weight = if c.w == NOW { 1.0 } else { c.w };
            points.push(Point3::new(c.x / weight, c.y / weight, c.z / weight));
        }
    }
    let Some(&origin) = points.first() else {
        return Ok(None);
    };
    let farthest = |off: &dyn Fn(Point3) -> Vec3| {
        points.iter().map(|&c| off(c)).fold(Vec3::ZERO, |far, c| {
            if c.length() > far.length() {
                c
            } else {
                far
            }
        })
    };
    let along = farthest(&|c| c - origin);
    let Ok(x) = along.unitize() else {
        return Ok(None);
    };
    let across = farthest(&|c| (c - origin) - x * (c - origin).dot(x));
    let Ok(y) = across.unitize() else {
        return Ok(None);
    };
    let normal = x.cross(y);
    let size = points.iter().fold(0.0_f64, |s, c| {
        s.max(c.x.abs()).max(c.y.abs()).max(c.z.abs())
    });
    let rounding = 256.0 * f64::EPSILON * size;
    if !points
        .iter()
        .all(|&c| (c - origin).dot(normal).abs() <= rounding)
    {
        return Ok(None);
    }
    let reach = along.length();
    Ok(Some(Surface::from(Plane::new(
        origin,
        x,
        y,
        Vec2::new(1.0, 1.0),
        &Extent2d::from_bounds(-reach, -reach, reach, reach),
    ))))
}

/// `c` as the straight line between `points` over the parameters `ivl`.
///
/// # Errors
///
/// Those of the canonical data.
fn set_line(c: &mut BSplineCurve, dim: u64, points: [Point3; 2], ivl: [f64; 2]) -> Result<()> {
    use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
    c.set_canonical(&CanonicalData {
        dim,
        degree: 1,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &[2, 2],
        knots: &ivl,
        knot_type: KnotType::Unspecified,
        weights: None,
        trim: None,
    })
}

/// A chamfer between planes by its definition (#2486), the chord's exact class: the line
/// its offsets meet in (`X . n_i = P_i . n_i + r_i`, the faces' unit normals `n_i` towards
/// it), the plane square to the centre line's ends cutting it there, the feet `L - r_i n_i`
/// on the faces, and the plane through them, `F_1(u) + v (F_2(u) - F_1(u))` over the
/// centre line's interval and `[0, 1]`, a `Plane` keeping the chord's definition
/// ([`ExactRound::chord`], re-certified at once). The rails and uv curves become the
/// feet's lines. `None` (built as before) where the solver's rails are not those feet.
///
/// [`ExactRound::chord`]: crate::surface::procedural_blend::exact::ExactRound::chord
///
/// # Errors
///
/// Those of the evaluations, the curves' rebuild, the definition and its
/// re-certification.
#[allow(clippy::too_many_arguments)]
fn chord_between_planes(
    k: &Kernel,
    tol: f64,
    center_line: &BSplineCurve,
    rails: [&mut BSplineCurve; 2],
    bases: [&Surface; 2],
    uv: [&mut BSplineCurve; 2],
    inward: [Vec3; 2],
    offsets: [f64; 2],
    chamfer: crate::surface::procedural_blend::chamfer::ChamferDefinition,
) -> Result<Option<Surface>> {
    use crate::blend::fillet_exact::ClassInputs;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::surface::plane::Plane;
    use crate::surface::procedural_blend::exact::ExactRound;
    use crate::surface::surface::SurfaceKind;
    let ivl = center_line.natural_interval();
    let (s0, s1) = (ivl.min(), ivl.max());
    let [n1, n2] = inward;
    let [r1, r2] = offsets;
    // a point of each face (the plane's origin), the faces' planes
    let mut planes: Vec<&Plane> = Vec::new();
    for b in bases {
        let SurfaceKind::Plane(pl) = b.kind() else {
            return Ok(None);
        };
        planes.push(pl);
    }
    let (Some(&p1), Some(&p2)) = (planes.first(), planes.get(1)) else {
        return Ok(None);
    };
    let (q1, q2) = (p1.position().origin(), p2.position().origin());
    // the line: about the centre line's start, c + x n1 + y n2 on both offset planes
    let c = center_line.evaluate_point(s0)?;
    let cos = n1.dot(n2);
    let sin2 = 1.0 - cos * cos;
    let Ok(d) = n1.cross(n2).unitize() else {
        return Ok(None);
    };
    if sin2.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let h1 = n1.dot(q1 - c) + r1;
    let h2 = n2.dot(q2 - c) + r2;
    let p = c + n1 * ((h1 - cos * h2) / sin2) + n2 * ((h2 - cos * h1) / sin2);
    let on_line = |x: Point3| p + d * (x - p).dot(d);
    let (l0, l1) = (on_line(c), on_line(center_line.evaluate_point(s1)?));
    let feet = [[l0 - n1 * r1, l1 - n1 * r1], [l0 - n2 * r2, l1 - n2 * r2]];
    // the solver's rails are these feet, or the chamfer is not this class's
    for (rail, f) in [&*rails[0], &*rails[1]].into_iter().zip(&feet) {
        if rail.evaluate_point(s0)?.distance(f[0]) > tol
            || rail.evaluate_point(s1)?.distance(f[1]) > tol
        {
            return Ok(None);
        }
    }
    let [[a0, a1], [b0, _]] = feet;
    let along = a1 - a0;
    let across = b0 - a0;
    let (Ok(x), Ok(y)) = (along.unitize(), across.unitize()) else {
        return Ok(None);
    };
    let sx = along.length() / (s1 - s0);
    let plane = Plane::new(
        a0 - x * (sx * s0),
        x,
        y,
        Vec2::new(sx, across.length()),
        &Extent2d::from_bounds(s0, 0.0, s1, 1.0),
    );
    // the feet's lines and their uv lines on the faces
    let mut leader = center_line.clone();
    set_line(&mut leader, 3, [l0, l1], [s0, s1])?;
    leader.set_out_of_bounds_enabled(true);
    let mut feet_uv = [Point2::new(0.0, 0.0); 2];
    for (((rail, w), (f, pl)), fuv) in rails
        .into_iter()
        .zip(uv)
        .zip(feet.iter().zip([p1, p2]))
        .zip(feet_uv.iter_mut())
    {
        let w0 = pl.project_point_to_uv_domain(f[0]);
        let w1 = pl.project_point_to_uv_domain(f[1]);
        *fuv = w0;
        set_line(rail, 3, [f[0], f[1]], [s0, s1])?;
        let dim = w.dim;
        set_line(
            w,
            dim,
            [Point3::new(w0.x, w0.y, 0.0), Point3::new(w1.x, w1.y, 0.0)],
            [s0, s1],
        )?;
    }
    // what the class is read with: the faces at the feet, the centre's signed offsets
    // along their own normals
    let mut signed = [0.0; 2];
    for (((o, b), w), (n, r)) in signed
        .iter_mut()
        .zip(bases)
        .zip(feet_uv)
        .zip(inward.into_iter().zip(offsets))
    {
        let normal = b.evaluate_normal(k, w, Side::Left, Side::Left)?.unitize()?;
        // by the inward direction, not by the centre's side: the offset of the face an angle
        // is measured from is 0 or negative where the wall leans as far as the angle
        *o = n.dot(normal).signum() * r;
    }
    let inputs = ClassInputs {
        uv: feet_uv,
        offsets: signed,
        centre: l0,
        tol,
        ball_on_collapsed: false,
        radii_can_change: false,
    };
    let round = ExactRound::chord(k, bases, chamfer, Some(&leader), inputs)?;
    let mut surface = Surface::from(plane);
    round.recertify(k, &surface)?;
    surface.set_exact_round(Some(round));
    Ok(Some(surface))
}

const OP_LINEAR_DEF: &str =
    "blend::fillet_standard_solver::p2::LinearCrossSectionFsg::definition_surface";

// ---- SmSurfaceSurfaceFS ---------------------------------------------------------------------------

impl SurfaceSurfaceFs {
    /// `SmSurfaceSurfaceFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance, dOffsetRadiusSurface1, dOffsetRadiusSurface2, crSurface1,
    /// crSurface2, bOrientationSurface1, bOrientationSurface2, crUVGuessSurface1,
    /// crUVGuessSurface2)`: the constant-radius solver over the two surfaces, the UV
    /// guesses and `SM_BT_MINIMAL` trimming. The constructor's fillet geometry is
    /// stored in `pseudo` for solver `id` and receives copies of the offsets
    /// (`FinishConstruction`, in the `SmConstantRadiusFS` constructor).
    ///
    /// # Errors
    ///
    /// Those of [`ConstantRadiusAssistedFs::from_surfaces`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        k: &Kernel,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
        offset_radii: [f64; 2],
        surfaces: [(Surface, SurfaceId); 2],
        orientations: [bool; 2],
        uv_guesses: [Point2; 2],
    ) -> Result<Self> {
        let base = ConstantRadiusAssistedFs::from_surfaces(
            k,
            pseudo,
            id,
            approx_tol_3d,
            ang_tol_rad,
            tangency_tolerance,
            offset_radii,
            surfaces,
            orientations,
        )?;
        Ok(Self {
            base,
            uv_guesses,
            trim_type: BoundaryTrimmingType::Minimal,
        })
    }

    /// `SmSurfaceSurfaceFS::IsKindOf`: its own type or a type a constant-radius solver
    /// is.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == Self::TYPE || constant_radius_is_kind_of(t)
    }

    /// `SmConstantRadiusFS::LoadInitialValues` of a surface/surface solver (its
    /// `SetupOffsetExtension`): [`constant_radius_load_initial_values`].
    ///
    /// # Errors
    ///
    /// Those of [`constant_radius_load_initial_values`].
    #[allow(clippy::too_many_arguments)]
    pub fn load_initial_values(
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
        constant_radius_load_initial_values(
            self,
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

    /// `SmSurfaceSurfaceFS::CalcFilletGeom`: the start point of the ball from the UV
    /// guesses (curve point the middle of the two offset points, curve tangent the
    /// cross product of their normals), then a step along the offset intersection.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for parallel normals at the guesses; those of the evaluations and of
    /// `StepSolve`; `SM_ERR_NULL_POINTER` once the geometry is to be built: this entry
    /// point is a solver outside an executive, whose `m_pExecutive->GetPseudoBrep()`
    /// upstream dereferences `NULL` (a solver in a live fillet session runs
    /// [`SurfaceSurfaceFs::calc_fillet_geom_with_context`]).
    pub fn calc_fillet_geom(&mut self, k: &Kernel) -> Result<()> {
        if self.calc_fillet_start(k)?.is_none() {
            return Ok(());
        }
        Err(Failure::new(
            OP_SS_CALC,
            BlendFailure::FilletSetUpInvalid(FilletSetUp::SolverExecutive),
        )
        .into_error())
    }

    /// `SmSurfaceSurfaceFS::CalcFilletGeom` up to `m_pExecutive->GetPseudoBrep()`: the
    /// start point from the UV guesses, the step along the offset intersection
    /// (`StepSolve`, retried after three alternating point solves), the extended
    /// domains. `None` where upstream returns `SM_SUCCESS` before that (no good step,
    /// or no fillet geometry).
    ///
    /// # Errors
    ///
    /// As [`SurfaceSurfaceFs::calc_fillet_geom`] before the pseudo-B-rep.
    pub fn calc_fillet_start(&mut self, k: &Kernel) -> Result<Option<SurfaceSurfaceStart>> {
        const OP: &str = OP_SS_CALC;
        let domain1 = self
            .base
            .surface(0)?
            .surface
            .natural_uv_domain_with_nurb(k)?;
        let domain2 = self
            .base
            .surface(1)?
            .surface
            .natural_uv_domain_with_nurb(k)?;

        // Need to solve for start point using guess point
        let [g0, g1] = self.uv_guesses;
        let mut curr = TsectPnt::new();
        *curr.uv_pos_mut(SrfIndex::First) = g0;
        *curr.uv_deriv_mut(SrfIndex::First) = Point2::new(0.0, 0.0);
        *curr.uv_pos_mut(SrfIndex::Second) = g1;
        *curr.uv_deriv_mut(SrfIndex::Second) = Point2::new(0.0, 0.0);
        let p1 = offset_evaluate_point(k, self.base.surface_mut(0)?, g0)?;
        let p2 = offset_evaluate_point(k, self.base.surface_mut(1)?, g1)?;
        *curr.crv_pos_mut() = (p1 + p2) / 2.0;
        let n1 = offset_evaluate_normal(k, self.base.surface_mut(0)?, g0)?;
        let n2 = offset_evaluate_normal(k, self.base.surface_mut(1)?, g1)?;
        *curr.crv_deriv_mut() = n1.cross(n2);
        if curr.crv_deriv().length_squared() < EFF_ZERO_SQ {
            return Err(SolidError::blend_solver(
                OP,
                SolverFailure::OffsetNormalsParallel,
            ));
        }

        let mut step = 0.0001;
        let mut stepped = TsectPnt::new();
        let mut outcome = StepSolveOutcome::default();
        FilletSolver::step_solve(
            self,
            k,
            None,
            &curr,
            &mut step,
            &domain1,
            &domain2,
            &mut stepped,
            &mut outcome,
        )?;
        if !outcome.found_good_point {
            for _ii in 0..3 {
                let p4 = offset_evaluate_point(
                    k,
                    self.base.surface_mut(1)?,
                    curr.uv_pos(SrfIndex::Second),
                )?;
                if let Some((uv, _)) = offset_local_point_solve(
                    k,
                    self.base.surface(0)?,
                    &domain1,
                    p4,
                    curr.uv_pos(SrfIndex::First),
                )? {
                    *curr.uv_pos_mut(SrfIndex::First) = uv;
                }
                let p3 = offset_evaluate_point(
                    k,
                    self.base.surface_mut(0)?,
                    curr.uv_pos(SrfIndex::First),
                )?;
                if let Some((uv, _)) = offset_local_point_solve(
                    k,
                    self.base.surface(1)?,
                    &domain2,
                    p3,
                    curr.uv_pos(SrfIndex::Second),
                )? {
                    *curr.uv_pos_mut(SrfIndex::Second) = uv;
                }
            }
            FilletSolver::step_solve(
                self,
                k,
                None,
                &curr,
                &mut step,
                &domain1,
                &domain2,
                &mut stepped,
                &mut outcome,
            )?;
            if !outcome.found_good_point {
                return Ok(None);
            }
        }

        let tsect_pnts = vec![stepped];
        let mut domain1 = domain1;
        let mut domain2 = domain2;
        let base1 = Surface::from(self.base.surface(0)?.surface.clone());
        let base2 = Surface::from(self.base.surface(1)?.surface.clone());
        ConstantRadiusOps::setup_offset_extension(self, k, &base1, &mut domain1)?;
        ConstantRadiusOps::setup_offset_extension(self, k, &base2, &mut domain2)?;

        if self.base.solver.fillet_geoms.is_empty() {
            return Ok(None);
        }
        Ok(Some(SurfaceSurfaceStart {
            tsect_pnts,
            domains: [domain1, domain2],
        }))
    }
}

/// The state `SmSurfaceSurfaceFS::CalcFilletGeom` reaches at
/// `pBrep = m_pExecutive->GetPseudoBrep()`: the stepped start point and the extended
/// domains of the two offset surfaces.
#[derive(Debug, Clone)]
pub struct SurfaceSurfaceStart {
    /// `sTsectPnts` (the one point `StepSolve` found).
    pub tsect_pnts: Vec<TsectPnt>,
    /// `sDomain1`, `sDomain2` after `SetupOffsetExtension`.
    pub domains: [Extent2d; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    // At a quarter of the original scale, the first chord of 40 is
    // within the 1e-5 sag limit. The sweep is still 1.6e-6 and its
    // midpoint still cannot supply a section. The original, out-of-budget
    // chord is covered by point_span_keeps_the_last_constructible_arc.
    const REFIT_RADIUS: f64 = 2.5e7;

    fn refit_curves(
        end: f64,
        knots: impl IntoIterator<Item = f64>,
        half_width: f64,
    ) -> (BSplineCurve, BSplineCurve, BSplineCurve) {
        use crate::nurbs::b_spline_curve::ControlPointForm;
        let length = 2500.;
        let mut a = line_over(p(0., 0., 0.), p(length, -80., 0.), end);
        let mut b = line_over(p(0., 0., 0.), p(length, 80., 0.), end);
        let mut c = line_over(p(0., 0., REFIT_RADIUS), p(length, 0., REFIT_RADIUS), end);
        for t in knots {
            for curve in [&mut a, &mut b, &mut c] {
                curve.insert_one_knot(t, 1).unwrap();
            }
        }
        let z = REFIT_RADIUS - (REFIT_RADIUS * REFIT_RADIUS - half_width * half_width).sqrt();
        let last = a.number_control_points().unwrap() - 1;
        for (curve, y) in [(&mut a, -half_width), (&mut b, half_width)] {
            curve
                .set_control_point(
                    ControlPointForm::EuclideanRational,
                    last,
                    p(length, y, z),
                    1.,
                )
                .unwrap();
        }
        (c, a, b)
    }

    /// One straight rail and one rational cubic on the same unit cylinder.
    /// The sweep grows from zero to 2 atan(2). The normals pass before
    /// the interior of the skin fits the cylinder.
    #[test]
    fn a_wide_opening_meets_the_radius_between_the_rails() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        for end in [1., 0.5] {
            let mut c = BSplineCurve::from_nurb(
                NurbCurve::new(
                    vec![CPoint::new(0., 0., 0., 1.), CPoint::new(end, 0., 0., 1.)],
                    1,
                    vec![0., 0., end, end],
                )
                .unwrap(),
                3,
                true,
            );
            c.set_out_of_bounds_enabled(end < 1.);
            let mut a = line(p(0., 0., 1.), p(1., 0., 1.));
            // (t, 4t / (1 + 4t²), (1 - 4t²) / (1 + 4t²)), in Bernstein form.
            let controls = vec![
                CPoint::new(0., 0., 1., 1.),
                CPoint::new(1. / 3., 4. / 3., 1., 1.),
                CPoint::new(2. / 3., 8. / 3., -1. / 3., 7. / 3.),
                CPoint::new(5., 4., -3., 5.),
            ];
            let mut b = BSplineCurve::from_nurb(
                NurbCurve::new(controls, 3, vec![0., 0., 0., 0., 1., 1., 1., 1.]).unwrap(),
                3,
                true,
            );
            let tolerance = 1e-5;
            let skin = fsg
                .create_radius_checked_skin(&k, tolerance, 1., &mut c, [&mut a, &mut b])
                .unwrap();
            assert!(crate::blend::fillet_intersector::round_within_radius(
                &k, &skin, &c, 1., tolerance
            )
            .unwrap());
        }
    }

    /// The checked entry preserves both the normal refusal and the caller's
    /// curves. The following test checks the stations inside the refit.
    #[test]
    fn subdivision_keeps_the_normal_refusal_when_no_trial_fits() {
        let k = Kernel::default();
        let (mut c, mut a, mut b) = refit_curves(1., [0.25, 0.5, 0.75], 2.5e6);
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let before = [&c, &a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let err = fsg
            .create_radius_checked_skin(&k, 1e-5, REFIT_RADIUS, &mut c, [&mut a, &mut b])
            .unwrap_err();
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::SkinNormalPastStationCap { .. })
            ),
            "{err:?}"
        );
        assert_eq!([&c, &a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
        assert_eq!(a.knots(None).unwrap().0[1], 0.25);
    }

    #[test]
    fn a_refit_preserves_the_last_constructible_section() {
        // At t = 1/4 the sweep is 1.6e-6. Refining the last
        // span must not split that first span below the angular limit.
        for (half_width, fits) in [(80., true), (2.5e6, false)] {
            let k = Kernel::default();
            let (mut c, mut a, mut b) = refit_curves(1., [0.25, 0.5, 0.75], half_width);
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            };
            let mut ordinary = [&c, &a, &b].map(BSplineCurve::copy);
            let skin = fsg
                .create_surface(
                    &k,
                    1e-5,
                    FilletSolverType::ConstRadius,
                    &mut c,
                    &mut a,
                    &mut b,
                )
                .unwrap();
            if !fits {
                // The normals still miss after all permitted refinements:
                // the fit through the solver's own sections stands.
                let [oc, oa, ob] = &mut ordinary;
                let plain = fsg
                    .create_surface_of_sections(&k, 1e-5, false, oc, oa, ob)
                    .unwrap();
                assert_eq!(skin.gw_nurb().unwrap(), plain.gw_nurb().unwrap());
                assert_eq!(a.nurb_ref().unwrap(), oa.nurb_ref().unwrap());
                assert_eq!(b.nurb_ref().unwrap(), ob.nurb_ref().unwrap());
            }
            let knots = a.knots(None).unwrap().0;
            assert_eq!(knots[1], 0.25);
            assert_eq!(knots, b.knots(None).unwrap().0);
        }
    }

    /// A refined skin is noted, also through an inner note. Instead of it
    /// [`with_point_end_skins`] gives the first fit of the refinement, and
    /// [`with_ordinary_point_skins`] the one from before point ends had weights of their own: its
    /// point section has the weights of the circle beside it. Both only as long as they run.
    #[test]
    fn a_refined_skin_is_noted_and_can_be_left_out() {
        type Net = crate::nurbs::srf_basic::Surface;
        type Fit = (Net, crate::nurbs::crv_basic::Curve);
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let curves = || refit_curves(1., [0.5], 3e4);
        let fit = || {
            let (mut c, mut a, mut b) = curves();
            let solver = FilletSolverType::ConstRadius;
            let skin = fsg
                .create_surface(&k, 1e-5, solver, &mut c, &mut a, &mut b)
                .unwrap();
            (
                skin.gw_nurb().unwrap().clone(),
                a.nurb_ref().unwrap().clone(),
            )
        };
        let (mut c, mut a, mut b) = curves();
        let plain = fsg
            .create_surface_of_sections(&k, 1e-5, false, &mut c, &mut a, &mut b)
            .unwrap();
        let plain = (
            plain.gw_nurb().unwrap().clone(),
            a.nurb_ref().unwrap().clone(),
        );

        let (((first, inner), ordinary), outer) = noting_refined_point_skins(|| {
            (
                noting_refined_point_skins(fit),
                with_ordinary_point_skins(fit),
            )
        });
        assert!(inner && outer);
        assert_ne!(first, plain);
        assert_eq!(with_point_end_skins(fit), plain);
        let weight = |(skin, _): &Fit, row: usize| skin.cpt(row, 1).unwrap().w;
        assert_eq!(weight(&plain, 0), 1.);
        assert!(weight(&plain, 1) < 1.);
        assert_eq!(weight(&ordinary, 0), weight(&plain, 1));
        assert_eq!(ordinary.1, plain.1);
        assert!(!noting_refined_point_skins(|| with_ordinary_point_skins(fit)).1);
        let ((kept, inner), outer) =
            noting_ordinary_point_skins(|| noting_ordinary_point_skins(fit));
        assert!(kept == ordinary && inner && outer);
        assert!(!noting_ordinary_point_skins(|| ()).1);
        assert!(fit() == first, "the ordinary skin is asked for only inside");
    }

    fn span_turn(
        skin: &BSplineSurface,
        centre: &BSplineCurve,
        rails: [&BSplineCurve; 2],
        span: [f64; 2],
        tolerance: f64,
    ) -> Result<(Option<f64>, f64)> {
        let mut left = station_check(rails[0])?;
        let mut right = station_check(rails[1])?;
        let (split, turn) = checked_span_turn(skin, centre, rails, span, tolerance)?;
        let [a, b] = span;
        if let Some(m) = split {
            if !left([a, m, b], &mut || Ok(()))? || !right([a, m, b], &mut || Ok(()))? {
                return Ok((None, turn));
            }
        }
        Ok((split, turn))
    }

    #[test]
    fn a_corrected_section_still_measures_its_normal() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let centre = line(p(0., 2e-5, 0.5), p(1., 2e-5, 0.5));
        let a = line(p(0., 0., 0.), p(1., -0.75, 0.));
        let b = line(p(0., 0., 0.), p(1., 0.75, 0.));
        let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
        let (_, turn) = span_turn(&skin, &centre, [&a, &b], [0.5, 1.], 1e-5).unwrap();
        assert!(turn > crate::geom::tol::ANG_TOL_RAD, "turn {turn}");
    }

    #[test]
    fn tight_fit_measures_both_an_unadjusted_arc_and_an_interpolant() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let a = line(p(0., 0., 0.), p(1., -0.75, 0.));
        let b = line(p(0., 0., 0.), p(1., 0.75, 0.));
        let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
        // Both gaps exceed four times the fit tolerance. Only the
        // second exceeds the builder's threshold for editing an arc.
        for offset in [3.6e-9, 1e-8] {
            let centre = line(p(0., offset, 0.5), p(1., offset, 0.5));
            let turn = rail_normal_turn(&skin, &centre, [&a, &b], 1., 1e-9).unwrap();
            assert!(turn.is_some());
        }
    }

    /// The builder keeps the section as an interpolant when the gap
    /// exceeds the arc edit band but stays inside its relative limit.
    /// The finished skin must still supply a normal there.
    #[test]
    fn a_retained_interpolant_has_a_rail_normal() {
        let tol = 1e-3;
        let mut centre = line(p(0., 0., 1.), p(1., 0., 1.));
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.66 / 32., 0.75 / 32.));
        let skin = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface(
            &Kernel::default(),
            tol,
            FilletSolverType::ConstRadius,
            &mut centre,
            &mut a,
            &mut b,
        )
        .unwrap();
        let t = 5. / 24.;
        let c = centre.evaluate_point(t).unwrap();
        let r = c.distance(a.evaluate_point(t).unwrap());
        let s = c.distance(b.evaluate_point(t).unwrap());
        assert!(!super::super::p1::section_radii_disagree(r, s));
        assert!(!super::super::p1::retains_arc((r - s).abs(), tol));
        let turn = rail_normal_turn(&skin, &centre, [&a, &b], t, tol)
            .unwrap()
            .unwrap();
        assert!(
            turn > 0. && turn < crate::geom::tol::ANG_TOL_RAD,
            "turn {turn}"
        );
    }

    #[test]
    fn a_moved_arc_end_is_measured_against_the_round() {
        let k = Kernel::default();
        let tolerance = 0.00001;
        // A moved end pole changes the tangent. The cubic keeps the
        // circle's direction at both rails even with a larger gap.
        for (radius, gap, tilted) in [
            (0.000_25, 0., false),
            (0.000_25, 0.000_012, true),
            (0.001, 0.000_05, false),
        ] {
            let end = radius + gap;
            let mut a = line(p(0., radius, 0.), p(1., radius, 0.));
            // A narrow circular section with sine 7/25 and cosine 24/25.
            let mut b = line(p(0., end * 0.96, end * 0.28), p(1., end * 0.96, end * 0.28));
            let centre = line(p(0., 0., 0.), p(1., 0., 0.));
            let skin = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(
                &k,
                &mut Curve::from(centre.clone_exact()),
                &mut a,
                &mut b,
                tolerance,
                false,
            )
            .unwrap();
            let turn = rail_normal_turn(&skin, &centre, [&a, &b], 0.5, tolerance)
                .unwrap()
                .unwrap();
            let uv = Point2::new(0.5, skin.natural_uv_domain().max().y);
            let d = skin.evaluate(uv, 1, 1, EvaluateFlags::default()).unwrap();
            let dv = d.first().unwrap().get(1).unwrap().unitize().unwrap();
            let circle = p(0., -0.28, 0.96);
            let actual = dv.angle_between(circle).unwrap();
            assert_eq!(actual > crate::geom::tol::ANG_TOL_RAD, tilted);
            assert!((actual - turn).abs() < 1e-8);
        }
    }

    /// A rail on the cylinder y² + z² = r², with half-angle tangent
    /// u = 4 h t (1-t). The other rail is at y = r, z = 0.
    /// They meet at both ends. The largest chord is shorter than
    /// the fit tolerance, but its angle exceeds the normal tolerance.
    #[test]
    fn short_exact_arcs_on_a_cylinder_follow_their_normals() {
        let k = Kernel::default();
        let r = 5e-5;
        let h = 0.08;
        let tolerance = 1e-5;
        // Homogeneous coordinates (t(1+u²), r(1-u²), 2ru, 1+u²)
        // in the degree-five Bernstein basis.
        let d = 1.6 * h * h;
        let z = r * h;
        let poles = vec![
            CPoint::new(0., r, 0., 1.),
            CPoint::new(0.2, r, 1.6 * z, 1.),
            CPoint::new(0.4, r * (1. - d), 2.4 * z, 1. + d),
            CPoint::new(0.6 + d, r * (1. - d), 2.4 * z, 1. + d),
            CPoint::new(0.8, r, 1.6 * z, 1.),
            CPoint::new(1., r, 0., 1.),
        ];
        let mut b = BSplineCurve::from_nurb(
            NurbCurve::new(poles, 5, [[0.; 6], [1.; 6]].concat()).unwrap(),
            3,
            true,
        );
        for i in 1..5 {
            b.insert_one_knot(f64::from(i) / 5., 1).unwrap();
        }
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        // An independent centre knot keeps the axis at degree one.
        // The fit must still use the arcs between the two point ends.
        for independent in [true, false] {
            let mut centre = line(Vec3::ZERO, Vec3::X);
            if independent {
                centre.insert_one_knot(0.5, 1).unwrap();
            }
            let mut a = line(p(0., r, 0.), p(1., r, 0.));
            let mut b = b.clone_exact();
            let skin = fsg
                .create_radius_checked_skin(&k, tolerance, r, &mut centre, [&mut a, &mut b])
                .unwrap();
            // At both ends the first chord must fit 2r sin(0.5°).
            let knots = a.knots(None).unwrap().0;
            for t in [knots[1], knots[knots.len() - 2]] {
                let u = 4. * h * t * (1. - t);
                assert!(det::atan(u) <= crate::geom::tol::ANG_TOL_RAD, "{t}");
            }
            let uv = Point2::new(0.5, skin.natural_uv_domain().max().y);
            let d = skin.evaluate(uv, 1, 1, EvaluateFlags::default()).unwrap();
            let dv = d.first().unwrap().get(1).unwrap().unitize().unwrap();
            let actual = dv.angle_between(p(0., -2. * h, 1. - h * h)).unwrap();
            assert!(actual < crate::geom::tol::ANG_TOL_RAD, "turn {actual} rad");
        }
    }

    /// Two rails meet at both ends to the fit tolerance. At t = 1/2
    /// the second has risen 6e-6 from the first and both run along X.
    /// In that plane the circle tangent at (y,z) is parallel to (-z,y).
    /// Moving the last pole of a short arc by 3e-7 turns it about 5.7°.
    #[test]
    fn a_short_exact_section_still_has_a_normal() {
        let k = Kernel::default();
        let radius = 0.1;
        let rise = 6e-6;
        let tolerance = 1e-5;
        let rail = |y, offset, z, tip| {
            let controls = vec![
                CPoint::new(0., y, tip, 1.),
                CPoint::new(0.5, y + 2. * offset, 2. * z - tip, 1.),
                CPoint::new(1., y, tip, 1.),
            ];
            BSplineCurve::from_nurb(
                NurbCurve::new(controls, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap(),
                3,
                true,
            )
        };
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        for (offset, tip) in [(0., 0.), (0., 1e-6), (3e-7, 0.)] {
            let mut centre = rail(0., 0., 0., 0.);
            let mut a = rail(radius, 0., 0., -tip);
            let mut b = rail(radius, offset, rise, tip);
            assert!(CircularCrossSectionFsg::has_point_end([&a, &b], tolerance).unwrap());
            let skin = fsg
                .create_surface_of_sections(
                    &k,
                    tolerance,
                    false,
                    &mut centre.clone_exact(),
                    &mut a.clone_exact(),
                    &mut b.clone_exact(),
                )
                .unwrap();
            let uv = Point2::new(0.5, skin.natural_uv_domain().max().y);
            let d = skin.evaluate(uv, 1, 1, EvaluateFlags::default()).unwrap();
            let dv = d.first().unwrap().get(1).unwrap().unitize().unwrap();
            let actual = dv.angle_between(p(0., -rise, radius + offset)).unwrap();
            let checked = fsg.create_radius_checked_skin(
                &k,
                tolerance,
                radius,
                &mut centre,
                [&mut a, &mut b],
            );
            if offset == 0. {
                assert!(actual < crate::geom::tol::ANG_TOL_RAD);
                checked.unwrap();
                // WR-594 snaps even the ends originally 2e-6 apart.
                for t in [0., 1.] {
                    for rail in [&a, &b] {
                        assert_eq!(rail.evaluate_point(t).unwrap(), p(t, radius, 0.));
                    }
                }
            } else {
                assert!(actual > crate::geom::tol::ANG_TOL_RAD);
                let err = checked.unwrap_err();
                assert!(
                    matches!(
                        err.blend_failure(),
                        Some(BlendFailure::SkinNormalPastStationCap { asked, reached, .. })
                            if reached > asked
                    ),
                    "{err:?}"
                );
            }
        }
    }

    #[test]
    fn normal_scan_omits_unequal_small_radii() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let rail = |y| line(p(0., y, 0.), p(1., y, 0.));
        let (centre, a, b) = (rail(0.), rail(2e-5), rail(-1.5e-5));
        let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
        // The chord exceeds the point tolerance, but the radius difference
        // is smaller than that tolerance and larger than a tenth of either radius.
        assert_eq!(
            rail_normal_turn(&skin, &centre, [&a, &b], 0.5, 1e-5).unwrap(),
            None
        );
    }

    #[test]
    fn opposed_radii_have_no_reference_plane_for_the_normal_scan() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let centre = line(p(0., 0., 0.), p(1., 0., 0.));
        let a = line(p(0., 1., 0.), p(1., 1., 0.));
        for radius in [1., 1.05] {
            let b = line(p(0., -radius, 0.), p(1., -radius, 0.));
            let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
            let err = rail_normal_turn(&skin, &centre, [&a, &b], 0.875, 1e-5).unwrap_err();
            assert_eq!(
                err,
                SolidError::blend_solver(
                    "blend::fillet_standard_solver::p2::rail_normal_turn",
                    SolverFailure::SweepAngleNearHalfTurn { angle: PI }
                )
            );
        }
    }

    #[test]
    fn normal_turn_is_independent_of_tangent_speeds() {
        let diagonal = Vec3::Y + Vec3::Z;
        for speed in [1., 1e-8, 1e-16] {
            let turn = normal_turn(Vec3::X * speed, Vec3::Y * speed, diagonal).unwrap();
            assert!((turn - PI / 4.).abs() < 1e-12);
        }
        assert!(normal_turn(Vec3::X, Vec3::X, diagonal).is_err());
        assert!(normal_turn(Vec3::ZERO, Vec3::Y, diagonal).is_err());
    }

    /// A computed skin tangent that is zero, parallel or not finite is the
    /// construction's defect: a named cause with its status, which loading
    /// the equations flattens to `SM_ERR` like any other cause.
    #[test]
    fn a_degenerate_skin_tangent_is_a_named_defect() {
        let diagonal = Vec3::Y + Vec3::Z;
        let nan = Vec3::X * f64::NAN;
        for (along, across) in [
            (Vec3::ZERO, Vec3::Y),
            (Vec3::X, Vec3::X),
            (nan, Vec3::Y),
            (Vec3::X, nan),
        ] {
            let e = normal_turn(along, across, diagonal).unwrap_err();
            assert!(
                matches!(e.blend_failure(), Some(BlendFailure::Defect { .. })),
                "{e:?}"
            );
            assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
            let flat = as_sm_err(e.clone(), "op");
            assert_eq!(flat.upstream_status(), Some(crate::error::SM_ERR));
            assert_eq!(flat.cause(), Some(&e));
        }
        // Control: an argument the caller got wrong is still `InvalidInput`.
        let k = Kernel::default();
        let mut c = line(p(0., 0., 1.), p(1., 0., 1.));
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let solver = FilletSolverType::ConstRadius;
        let e = fsg
            .create_surface(&k, f64::NAN, solver, &mut c, &mut a, &mut b)
            .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e:?}");
        assert_eq!(as_sm_err(e.clone(), "op"), e);
    }

    /// The rails meet at t = 0 and lie level, `2 half` t apart, below a
    /// centre 0.5 above them, so the flat skin between them turns away
    /// from the circles. At scale 1e-7 the midpoint of a span with
    /// `half` 0.75 is a point, but its shares from 3/4 on are wider.
    #[test]
    fn a_point_midpoint_still_checks_the_wider_shares() {
        use crate::geom::certified::next_up;
        use crate::geom::tol::ANG_TOL_RAD;
        use crate::nurbs::b_spline_surface::SurfParamType;
        let turn = |half: f64, tolerance: f64, scale: f64| {
            let centre = line(p(0., 0., 0.5 * scale), p(1., 0., 0.5 * scale));
            let half = half * scale;
            let a = line(p(0., 0., 0.), p(1., -half, 0.));
            let b = line(p(0., 0., 0.), p(1., half, 0.));
            let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
            span_turn(&skin, &centre, [&a, &b], [0., 1.], tolerance * scale).unwrap()
        };
        let (split, worst) = turn(0.75, 1., 1e-7);
        assert_eq!(split, None);
        assert!(worst > ANG_TOL_RAD, "{worst}");
        // Control: shares of point width stay individually exempt.
        assert_eq!(turn(0.4, 1., 1e-7), (None, 0.));
        // Control: a span wide at its midpoint is still split there.
        assert_eq!(turn(0.75, 0.5, 1e-7).0, Some(0.5));
        // T-7758 keeps exact arcs even below the approximation tolerance.
        let (split, worst) = turn(0.4, 1., 1.);
        assert_eq!(split, Some(0.5));
        assert!(worst > ANG_TOL_RAD);
        // The fit bound is strict while the skin accepts MODEL_TOL itself.
        let gap = crate::nurbs::math::MODEL_TOL;
        assert_eq!(turn(1., 2., gap).0, None);
        assert_eq!(turn(1., 2., next_up(gap)).0, Some(0.5));
        assert_eq!(turn(1., 1., gap).0, Some(0.5));
    }

    /// The rails of `a_point_midpoint_still_checks_the_wider_shares`, wide
    /// at 1/2. A span 2e-8 long there has a constructible midpoint, but its
    /// halves of 1e-8 are closer than `EFF_ZERO_PARAM`, which the skin's
    /// knot fix-up would spread under the surface: no station, while its
    /// miss is still reported. Control: halves of 2e-8 are a station.
    #[test]
    fn a_refit_proposes_no_station_the_skin_knots_cannot_hold() {
        use crate::geom::tol::ANG_TOL_RAD;
        use crate::nurbs::b_spline_surface::SurfParamType;
        let centre = line(p(0., 0., 0.5), p(1., 0., 0.5));
        let a = line(p(0., 0., 0.), p(1., -0.75, 0.));
        let b = line(p(0., 0., 0.), p(1., 0.75, 0.));
        let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
        let turn = |span: [f64; 2]| span_turn(&skin, &centre, [&a, &b], span, 0.5).unwrap();
        let (split, worst) = turn([0.5, 0.5 + 2e-8]);
        assert_eq!(split, None);
        assert!(worst > ANG_TOL_RAD, "{worst}");
        let [lo, hi] = [0.5, 0.5 + 4e-8];
        assert_eq!(turn([lo, hi]).0, Some(f64::midpoint(lo, hi)));
    }

    /// Downstream: the rails of `a_refit_preserves_the_last_constructible_section`
    /// (half width 2.5e6) with a span 2e-8 long at 3/8, whose midpoint subtends
    /// 2.4e-6. Every round refines the other spans and leaves that one whole,
    /// so the working rails hold no knots the skin's fix-up would move.
    #[test]
    fn a_refit_keeps_rail_knots_the_skin_can_hold() {
        use crate::math::EFF_ZERO_PARAM;
        use crate::nurbs::nurbs_crv::knots_fixup_would_move;
        let (near, far) = (0.375, 0.375 + 2e-8);
        let k = Kernel::default();
        let (mut c, mut a, mut b) = refit_curves(1., [0.25, near, far, 0.5, 0.75], 2.5e6);
        let before = a.knots(None).unwrap().0.len();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let e = fsg
            .fit_circular_skin_in_place(
                &k,
                1e-5,
                FilletSolverType::ConstRadius,
                &mut c,
                [&mut a, &mut b],
                None,
            )
            .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
        let knots = a.knots(None).unwrap().0;
        assert_eq!(knots, b.knots(None).unwrap().0);
        assert_eq!(knots_fixup_would_move(&knots, EFF_ZERO_PARAM), None);
        let at = knots.iter().position(|&t| t == near).unwrap();
        assert_eq!(knots[at + 1], far);
        assert!(knots.len() > before, "{knots:?}");
    }

    /// The rails of `a_refit_proposes_no_station_the_skin_knots_cannot_hold`
    /// over `[0, end]`. Inserting a station rebuilds each rail, whose knot
    /// fix-up merges knots closer than `EFF_ZERO` (1 + end): 1e-4 for an end
    /// of 1e8. A span 1.5e-4 long at 5e7 has halves of 7.5e-5, above the
    /// zero of its own ends (5e-5) but below the rails': no station, while
    /// its miss is still reported. Controls: halves of 2e-4, and the same
    /// span on rails ending at 6e7 (zero 6e-5), are stations the rails keep.
    #[test]
    fn a_refit_proposes_no_station_the_rail_knot_range_would_merge() {
        use crate::geom::tol::ANG_TOL_RAD;
        use crate::nurbs::b_spline_surface::SurfParamType;
        let turn = |end: f64, span: [f64; 2]| {
            let centre = line_over(p(0., 0., 0.5), p(1., 0., 0.5), end);
            let a = line_over(p(0., 0., 0.), p(1., -0.75, 0.), end);
            let b = line_over(p(0., 0., 0.), p(1., 0.75, 0.), end);
            let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
            span_turn(&skin, &centre, [&a, &b], span, 0.5).unwrap()
        };
        // Whether a rail holding the span keeps its midpoint as a knot.
        let kept = |end: f64, span: [f64; 2]| {
            let mut rail = line_over(p(0., 0., 0.), p(1., -0.75, 0.), end);
            let mid = f64::midpoint(span[0], span[1]);
            for t in [span[0], span[1], mid] {
                rail.insert_one_knot(t, 1).unwrap();
            }
            rail.knots(None).unwrap().0.contains(&mid)
        };
        let narrow = [5e7, 5e7 + 1.5e-4];
        let (split, worst) = turn(1e8, narrow);
        assert_eq!(split, None);
        assert!(worst > ANG_TOL_RAD, "{worst}");
        assert!(!kept(1e8, narrow));
        let wide = [5e7, 5e7 + 4e-4];
        assert_eq!(turn(1e8, wide).0, Some(f64::midpoint(wide[0], wide[1])));
        assert!(kept(1e8, wide));
        let midpoint = f64::midpoint(narrow[0], narrow[1]);
        assert_eq!(turn(6e7, narrow).0, Some(midpoint));
        assert!(kept(6e7, narrow));
    }

    /// Downstream: `a_refit_keeps_rail_knots_the_skin_can_hold` over
    /// `[0, 1e8]`, its span at 3/8 now 1.5e-4 long: halves above the zero of
    /// their own ends (3.75e-5) but below the rails' (1e-4). Every round
    /// refines the other spans and leaves that one whole, so the working
    /// rails keep both its knots once each, as they were given.
    #[test]
    fn a_refit_keeps_rail_knots_over_the_rails_knot_range() {
        let end = 1e8;
        let (near, far) = (0.375 * end, 0.375 * end + 1.5e-4);
        let k = Kernel::default();
        let (mut c, mut a, mut b) =
            refit_curves(end, [0.25 * end, near, far, 0.5 * end, 0.75 * end], 2.5e6);
        let before = a.knots(None).unwrap().0;
        assert_eq!(before[2..4], [near, far]);
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let e = fsg
            .fit_circular_skin_in_place(
                &k,
                1e-5,
                FilletSolverType::ConstRadius,
                &mut c,
                [&mut a, &mut b],
                None,
            )
            .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
        let (knots, mults) = a.knots(None).unwrap();
        assert_eq!(b.knots(None).unwrap(), (knots.clone(), mults.clone()));
        let at = knots.iter().position(|&t| t == near).unwrap();
        assert_eq!((knots[at + 1], mults[at], mults[at + 1]), (far, 1, 1));
        assert!(knots.len() > before.len(), "{knots:?}");
    }

    /// The rails of `a_refit_proposes_no_station_the_skin_knots_cannot_hold`
    /// with end spans `[0, s]` and `[e, 1]` 1e-8 long. The rails keep them
    /// (their fix-up merges only below the scaled zero, 2e-12); the skin's
    /// spreads each to 1.01 `EFF_ZERO_PARAM`, moving `s` up and `e` down.
    /// Those ends only set the zero: `[s, e]` is split, `[e, 1]` is not.
    /// Beside `[e, 1]`, halves of 1.5e-8 are a station; halves of 1.3e-8
    /// clear `e` but not where the skin moves it, which leaves the skin's
    /// knots short of a fixed point of its fix-up: no station.
    #[test]
    fn a_refit_splits_the_span_beside_a_short_end_span() {
        use crate::math::EFF_ZERO_PARAM;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::nurbs::nurbs_crv::{fixup_knot_vector, knots_fixup_would_move};
        let centre = line(p(0., 0., 0.5), p(1., 0., 0.5));
        let mut a = line(p(0., 0., 0.), p(1., -0.75, 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.75, 0.));
        let skin = BSplineSurface::create_ruled_surface(&a, &b, SurfParamType::V).unwrap();
        let (s, e) = (1e-8, 1. - 1e-8);
        for rail in [&mut a, &mut b] {
            rail.insert_one_knot(s, 1).unwrap();
            rail.insert_one_knot(e, 1).unwrap();
            assert_eq!(rail.knots(None).unwrap().0, [0., s, e, 1.]);
        }
        let split = |span: [f64; 2]| span_turn(&skin, &centre, [&a, &b], span, 0.5).unwrap().0;
        assert_eq!(split([e, 1.]), None);
        for (lo, kept) in [(s, true), (e - 3e-8, true), (e - 2.6e-8, false)] {
            let mid = f64::midpoint(lo, e);
            assert_eq!(split([lo, e]), kept.then_some(mid), "{lo}");
            // The rail keeps the station; the skin only as a fixed point.
            let mut rail = a.clone_exact();
            rail.insert_one_knot(mid, 1).unwrap();
            let mut knots = rail.nurb_ref().unwrap().knots().to_vec();
            assert!([s, mid, e].iter().all(|t| knots.contains(t)), "{knots:?}");
            fixup_knot_vector(&mut knots, EFF_ZERO_PARAM);
            let fixed = knots_fixup_would_move(&knots, EFF_ZERO_PARAM).is_none();
            assert_eq!(fixed, kept, "{lo}: {knots:?}");
        }
    }

    /// Downstream: the rails of `a_refit_preserves_the_last_constructible_section`
    /// (half width 2.5e6) with a last span `[e, 1]` 1e-8 long, inserted into
    /// the curves as they are. Both rails hold it alike, so the fit takes
    /// them as they are. Every round leaves that span whole and splits the
    /// one before it, so the working rails gain the middle of `[3/4, e]`
    /// and keep `e` once.
    #[test]
    fn a_refit_splits_beside_the_rails_short_end_span() {
        let e = 1. - 1e-8;
        let k = Kernel::default();
        let (mut c, mut a, mut b) = refit_curves(1., [0.25, 0.5, 0.75], 2.5e6);
        for curve in [&mut a, &mut b, &mut c] {
            curve.insert_one_knot(e, 1).unwrap();
        }
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let err = fsg
            .fit_circular_skin_in_place(
                &k,
                1e-5,
                FilletSolverType::ConstRadius,
                &mut c,
                [&mut a, &mut b],
                None,
            )
            .unwrap_err();
        assert_eq!(err.kind(), crate::error::ErrorKind::NotWithinTolerance);
        let (knots, mults) = a.knots(None).unwrap();
        assert_eq!(b.knots(None).unwrap(), (knots.clone(), mults.clone()));
        assert!(knots.contains(&f64::midpoint(0.75, e)), "{knots:?}");
        let n = knots.len();
        assert_eq!((&knots[n - 2..], mults[n - 2]), (&[e, 1.][..], 1));
    }

    /// Downstream: the rails of `a_refit_splits_beside_the_rails_short_end_span`
    /// with a pair `short` long below a last span `[1 - 2^-25, 1]` instead. At
    /// 1e-9 the skin's fix-up spreads the pair, pushing 1 - 2^-25 into the
    /// span's middle, so every round leaves that span whole and the working
    /// rails end on the knots they were given. Control: at 1e-8 they gain its
    /// middle. Both rails stay in step.
    #[test]
    fn a_refit_leaves_whole_a_span_a_short_pair_below_pushes_into() {
        let near = 1. - 1. / f64::from(1u32 << 25);
        let mid = f64::midpoint(near, 1.);
        for (short, kept) in [(1e-9, false), (1e-8, true)] {
            let k = Kernel::default();
            let (mut c, mut a, mut b) = refit_curves(1., [0.25, 0.5, 0.75], 2.5e6);
            for curve in [&mut a, &mut b, &mut c] {
                curve.insert_one_knot(near - short, 1).unwrap();
                curve.insert_one_knot(near, 1).unwrap();
            }
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            };
            let err = fsg
                .fit_circular_skin_in_place(
                    &k,
                    1e-5,
                    FilletSolverType::ConstRadius,
                    &mut c,
                    [&mut a, &mut b],
                    None,
                )
                .unwrap_err();
            assert_eq!(err.kind(), crate::error::ErrorKind::NotWithinTolerance);
            let knots = a.knots(None).unwrap();
            assert_eq!(b.knots(None).unwrap(), knots);
            let tail = if kept {
                vec![near - short, near, mid, 1.]
            } else {
                vec![near - short, near, 1.]
            };
            let n = knots.0.len();
            assert_eq!(&knots.0[n - tail.len()..], tail.as_slice(), "{short}");
        }
    }

    /// A short pair above the span can move the midpoint on the first
    /// copy of the skin. With two such pairs it can take a second copy.
    /// The wider spans leave the station in place.
    #[test]
    fn a_refit_holds_its_station_when_the_skin_is_copied() {
        use crate::nurbs::b_spline_surface::SurfParamType;
        let (lo, hi) = (0.5, 0.500_000_03);
        let mid = f64::midpoint(lo, hi);
        for (extra, kept) in [
            (&[0.500_000_031][..], false),
            (&[0.500_000_05], true),
            (&[0.500_000_038, 0.500_000_041], false),
            (&[0.500_000_038, 0.500_000_07], true),
        ] {
            let k = Kernel::default();
            let (mut c, mut a, mut b) = refit_curves(
                1.,
                [0.25, lo, hi]
                    .into_iter()
                    .chain(extra.iter().copied())
                    .chain([0.75]),
                2.5e4,
            );
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            };
            let skin = fsg
                .create_surface(
                    &k,
                    1e-5,
                    FilletSolverType::ConstRadius,
                    &mut c,
                    &mut a,
                    &mut b,
                )
                .unwrap();
            let has_mid =
                |s: &BSplineSurface| s.knots(SurfParamType::U, None).unwrap().0.contains(&mid);
            let copy = skin.copy();
            assert_eq!(has_mid(&copy), kept);
            assert_eq!(has_mid(&copy.copy()), kept);
            assert_eq!(has_mid(&skin), kept);
            for rail in [&a, &b] {
                assert_eq!(rail.knots(None).unwrap().0.contains(&mid), kept);
            }
        }
    }

    /// The rails of `a_point_midpoint_still_checks_the_wider_shares`, the
    /// first rising to `top` below a level centre 0.5 up: at a `top` of 1 it
    /// meets the centre at 1/2. That wide midpoint has no radius on its side,
    /// so it is no station. The original second rail has unequal radii
    /// at all wider samples. A level rail gives a chord of 0.55 at the
    /// midpoint and radii of 0.375 and 0.4 at 7/8, within the relative limit.
    /// The generator skips unequal radii at 0.8. At 2.25 both radii are 0.625.
    #[test]
    fn a_midpoint_on_the_centre_proposes_no_station() {
        use crate::geom::tol::ANG_TOL_RAD;
        use crate::nurbs::b_spline_surface::SurfParamType;
        let centre = line(p(0., 0., 0.5), p(1., 0., 0.5));
        let b = line(p(0., 0., 0.), p(1., 0.75, 0.));
        let rail = |top: f64| line(p(0., 0., 0.), p(1., 0., top));
        let turn = |a: &BSplineCurve, b: &BSplineCurve| {
            let skin = BSplineSurface::create_ruled_surface(a, b, SurfParamType::V).unwrap();
            span_turn(&skin, &centre, [a, b], [0., 1.], 0.5).unwrap()
        };
        let a = rail(1.);
        let gap = a.evaluate_point(0.5).unwrap() - centre.evaluate_point(0.5).unwrap();
        assert!(gap.length_squared() < EFF_ZERO_SQ, "{gap:?}");
        assert_eq!(turn(&a, &b), (None, 0.));
        let level = line(p(0., 0.75, 0.5), p(1., 0.35, 0.5));
        let (split, worst) = turn(&a, &level);
        assert_eq!(split, None);
        assert!(worst > ANG_TOL_RAD, "{worst}");
        assert_eq!(turn(&rail(0.8), &b).0, None);
        assert_eq!(turn(&rail(2.25), &b).0, Some(0.5));
    }

    /// A round closing to a point at 0 whose first rail crosses its centre
    /// line at 7/8, between sections of a quarter turn either way. The first
    /// fit makes sections only at knots, so it takes the rails as they are.
    /// The refit measures every span past that midpoint, to a skin or a named
    /// miss, and never splits it: the caller's rails keep their stations in
    /// step, and their points, the crossing included.
    #[test]
    fn a_refit_measures_past_a_rail_on_the_centre() {
        let k = Kernel::default();
        let tolerance = 1e-3;
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let centre = polyline([0., 0.25, 0.5, 0.75, 1.].map(|x| p(x, 0., 0.)));
        let left = polyline([
            p(0., 0., -1.),
            p(0.25, -0.005, -1.),
            p(0.5, -0.6, -0.8),
            p(0.75, -1., 0.),
            p(1., 1., 0.),
        ]);
        let right = polyline([
            p(0., 0., -1.),
            p(0.25, 0.005, -1.),
            p(0.5, 0.6, -0.8),
            p(0.75, 0., -1.),
            p(1., 0., -1.),
        ]);
        let on_centre = |rail: &BSplineCurve, c: &BSplineCurve| {
            let gap = rail.evaluate_point(0.875).unwrap() - c.evaluate_point(0.875).unwrap();
            gap.length_squared() < EFF_ZERO_SQ
        };
        let [mut c, mut a, mut b] = [centre.copy(), left.copy(), right.copy()];
        fsg.create_surface_of_sections(&k, tolerance, false, &mut c, &mut a, &mut b)
            .unwrap();
        assert!(on_centre(&a, &c));
        let [mut c, mut a, mut b] = [centre.copy(), left.copy(), right.copy()];
        let solver = FilletSolverType::ConstRadius;
        // The refit itself: `create_surface` keeps the first fit on a miss.
        let refit =
            fsg.fit_circular_skin_in_place(&k, tolerance, solver, &mut c, [&mut a, &mut b], None);
        if let Err(e) = refit {
            assert!(
                matches!(
                    e.blend_failure(),
                    Some(BlendFailure::SkinNormalPastStationCap { .. })
                ),
                "{e:?}"
            );
        }
        let (knots, mults) = a.knots(None).unwrap();
        assert_eq!(b.knots(None).unwrap(), (knots.clone(), mults.clone()));
        let at = knots.iter().position(|&t| t == 0.75).unwrap();
        assert_eq!(knots[at + 1], 1.);
        assert!(on_centre(&a, &c));
        for t in (0..=32).map(|i| f64::from(i) / 32.) {
            for (rail, given) in [(&a, &left), (&b, &right)] {
                let moved = rail
                    .evaluate_point(t)
                    .unwrap()
                    .distance(given.evaluate_point(t).unwrap());
                assert!(moved < 1e-12, "{t} {moved}");
            }
        }
    }

    /// Downstream of the refit's station insertion: the rails of
    /// `a_refit_preserves_the_last_constructible_section` at half width 2.5e6
    /// refine through every round. Each station goes into both rails once,
    /// and the insertions leave both rails' points where they were given.
    #[test]
    fn a_refit_inserts_each_station_into_both_rails_in_place() {
        let k = Kernel::default();
        let (mut c, mut a, mut b) = refit_curves(1., [0.25, 0.5, 0.75], 2.5e6);
        let given = [a.clone_exact(), b.clone_exact()];
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let e = fsg
            .fit_circular_skin_in_place(
                &k,
                1e-5,
                FilletSolverType::ConstRadius,
                &mut c,
                [&mut a, &mut b],
                None,
            )
            .unwrap_err();
        assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
        let (knots, mults) = a.knots(None).unwrap();
        assert_eq!(b.knots(None).unwrap(), (knots.clone(), mults.clone()));
        assert!(knots.len() > 5, "{knots:?}");
        assert!(
            mults[1..mults.len() - 1].iter().all(|&m| m == 1),
            "{mults:?}"
        );
        for t in (0..=64).map(|i| f64::from(i) / 64.) {
            for (rail, given) in [&a, &b].into_iter().zip(&given) {
                let moved = rail
                    .evaluate_point(t)
                    .unwrap()
                    .distance(given.evaluate_point(t).unwrap());
                assert!(moved < 1e-6, "{t} {moved}");
            }
        }
    }

    /// Stop during the scan, before trial insertion and when the trial
    /// starts fitting. Both callers keep their original curves after a
    /// cancellation, and the checked one after a failed refit.
    #[test]
    fn a_refit_stopped_after_its_scan_inserts_no_station() {
        use crate::kernel::CancelToken;
        const OP: &str =
            "blend::fillet_standard_solver::p2::CircularCrossSectionFsg::create_surface";
        let curves = || refit_curves(1., [0.25, 0.5, 0.75], 2.5e6);
        let kernel = |token: CancelToken| {
            let mut k = Kernel::default();
            k.set_cancel_token(token);
            k
        };
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        // The first fit alone, counting its polls.
        let counter = CancelToken::after_polls(u64::MAX);
        let k = kernel(counter.clone());
        let (mut c, mut a, mut b) = curves();
        fsg.create_surface_of_sections(&k, 1e-5, false, &mut c, &mut a, &mut b)
            .unwrap();

        let fitted = a.knots(None).unwrap();
        assert_eq!(fitted, b.knots(None).unwrap());
        let spans = u64::try_from(fitted.0.len() - 1).unwrap();
        let scanned = counter.polls().unwrap() + spans;
        for through_caller in [false, true] {
            let run = |token: CancelToken| {
                let k = kernel(token);
                let (mut c, mut a, mut b) = curves();
                let original = [&c, &a, &b].map(|r| r.nurb_ref().unwrap().clone());
                let result = if through_caller {
                    fsg.create_radius_checked_skin(&k, 1e-5, REFIT_RADIUS, &mut c, [&mut a, &mut b])
                } else {
                    let solver = FilletSolverType::ConstRadius;
                    fsg.create_surface(&k, 1e-5, solver, &mut c, &mut a, &mut b)
                };
                result.inspect_err(|_| {
                    assert_eq!(
                        [&c, &a, &b].map(|r| r.nurb_ref().unwrap().clone()),
                        original
                    );
                })
            };
            for polls in [scanned, scanned + 1, scanned + 2] {
                let e = run(CancelToken::after_polls(polls)).unwrap_err();
                assert!(
                    matches!(e, SolidError::Cancelled { operation: OP }),
                    "{through_caller} {polls}: {e:?}"
                );
            }
            // The first poll inside the next fit occurs after inserting the trial stations.
            let e = run(CancelToken::after_polls(scanned + 3)).unwrap_err();
            assert!(matches!(e, SolidError::Cancelled { operation: "blend::fillet_standard_solver::p1::CircularCrossSectionFsg::create_surface_from_curves" }), "{e:?}");
            match run(CancelToken::new()) {
                Ok(_) => assert!(!through_caller),
                Err(e) => {
                    assert!(through_caller);
                    assert_eq!(e.kind(), crate::error::ErrorKind::NotWithinTolerance);
                }
            }
        }
    }

    /// A G^n section certificate that spent its work budget is not flattened to `SM_ERR`.
    #[test]
    fn a_certificate_past_its_budget_is_not_flattened_to_sm_err() {
        let e = SolidError::blend(
            "t",
            BlendFailure::NotCertified {
                halvings: 1,
                stations: 2,
            },
        );
        assert_eq!(as_sm_err(e.clone(), "op"), e);
    }

    /// Another failure of loading the equations becomes `SM_ERR` as
    /// [`SolverFailure::JacobianNotLoaded`], carrying the failure as its cause, which
    /// decides the defect-or-refusal reading.
    #[test]
    fn a_failed_jacobian_load_keeps_its_cause() {
        let inner = SolidError::blend_null_defect("blend::inner", "why");
        let e = as_sm_err(inner.clone(), "op");
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::Solver(SolverFailure::JacobianNotLoaded))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.cause(), Some(&inner));
        assert!(e.is_defect());
    }

    /// The causes this file's sites name keep their sites' statuses, take their classes
    /// from the cause, and read as no phrase.
    #[test]
    fn p2_causes_keep_their_status_and_class() {
        use crate::error::{ErrorKind, SM_ERR, SM_ERR_NULL_POINTER};
        let fillet_geom = FilletGeomId(0);
        let cases = [
            (
                BlendFailure::FilletSetUpInvalid(FilletSetUp::ReferenceCurve),
                ErrorKind::InvalidInput,
                SM_ERR_NULL_POINTER,
            ),
            (
                BlendFailure::FilletSetUpInvalid(FilletSetUp::SolverOriginalCurve),
                ErrorKind::InvalidInput,
                SM_ERR_NULL_POINTER,
            ),
            (
                BlendFailure::FilletSetUpInvalid(FilletSetUp::SolverExecutive),
                ErrorKind::InvalidInput,
                SM_ERR_NULL_POINTER,
            ),
            (
                BlendFailure::Solver(SolverFailure::FilletGeomWithoutRail {
                    fillet_geom,
                    side: 1,
                }),
                ErrorKind::InvalidInput,
                SM_ERR_NULL_POINTER,
            ),
            (
                BlendFailure::Solver(SolverFailure::RailEdgeUseCount {
                    fillet_geom,
                    side: 0,
                    count: 1,
                }),
                ErrorKind::InvalidInput,
                SM_ERR,
            ),
            (
                BlendFailure::Solver(SolverFailure::IntersectionPointBeforeCurve {
                    parameter: -0.5,
                }),
                ErrorKind::OutsideDomain,
                SM_ERR,
            ),
            (
                BlendFailure::Solver(SolverFailure::NoSingleCurveFoot { count: 0 }),
                ErrorKind::NotFound,
                SM_ERR,
            ),
            (
                BlendFailure::Solver(SolverFailure::OffsetNormalVanishes {
                    side: 1,
                    u: 0.5,
                    v: 0.25,
                }),
                ErrorKind::Degenerate,
                SM_ERR,
            ),
            (
                BlendFailure::Solver(SolverFailure::OffsetNormalsParallel),
                ErrorKind::Degenerate,
                SM_ERR,
            ),
            (
                BlendFailure::Trace(TraceFailure::BaseDerivativeZero),
                ErrorKind::Degenerate,
                SM_ERR,
            ),
            (
                BlendFailure::Trace(TraceFailure::NoSingleSurfaceFoot { count: 2 }),
                ErrorKind::NotFound,
                SM_ERR,
            ),
            (
                BlendFailure::Trace(TraceFailure::JointWeightNotPositive {
                    joined: 1.0,
                    piece: 0.0,
                }),
                ErrorKind::Unsupported,
                SM_ERR,
            ),
        ];
        for (cause, class, status) in cases {
            let e = Failure::new("blend::op", cause).into_error();
            assert_eq!(e.kind(), class, "{cause:?}");
            assert_eq!(e.upstream_status(), Some(status), "{cause:?}");
            assert!(!cause.is_phrase(), "{cause:?}");
            assert!(!e.is_defect(), "{cause:?}");
        }
        for why in [
            FIRST_PARTIALS,
            PIECE_IS_PROCEDURAL_BLEND,
            PIECES_JOINED,
            KNOT_MULTIPLICITIES,
        ] {
            let e = defect("blend::op", why);
            assert!(e.is_defect());
            assert_eq!(e.upstream_status(), Some(SM_ERR));
        }
    }

    /// A rational biquadratic Bezier patch with weight `w` on every control point.
    fn rational_patch(w: f64) -> BSplineSurface {
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let net = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| CPoint::weighted(Vec3::new(f64::from(i), f64::from(j), 0.0), w))
                    .collect()
            })
            .collect();
        let k = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        BSplineSurface::from_gw_nurb(&NurbSurface::new(net, 2, 2, k.clone(), k).unwrap())
    }

    #[test]
    fn a_joint_weight_that_is_not_positive_is_named() {
        let mut piece = rational_patch(2.0);
        // equal weights: the piece is already on the joined surface's scale
        scale_to_joint(&rational_patch(2.0), &mut piece).unwrap();
        let mut joined = rational_patch(2.0);
        let nurb = joined.get_or_create_gw_nurb().unwrap();
        let n = nurb.n();
        nurb.cpt_mut(n, 0).unwrap().w = 0.0;
        let e = scale_to_joint(&joined, &mut piece).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::Trace(TraceFailure::JointWeightNotPositive {
                joined: 0.0,
                piece: 2.0,
            }))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported);
    }

    #[test]
    fn a_reversed_rational_law_reverses_its_points_and_weights() {
        use crate::blend::fillet_standard_solver::p1::{FilletLaw, FilletLawKind};
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};
        let cps = [p(1.0, 0.0, 0.0), p(2.0, 0.0, 0.0), p(4.0, 0.0, 0.0)];
        let law_curve = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &cps,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 3],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, 3.0, 5.0]),
            trim: None,
        })
        .unwrap();
        let law = FilletLaw::new(FilletLawKind::BSpline {
            law_curve,
            extended_law: None,
        });
        let ball = |reverse| LawBall {
            has_edgeuse: true,
            edge: None,
            law: law.clone(),
            interval: Extent1d::from_raw(0.0, 1.0),
            reverse,
            span: None,
        };
        let forward = law_in_parameter(&ball(false)).unwrap().unwrap();
        let forward = forward.canonical().unwrap();
        assert_eq!(forward.control_points, cps.to_vec());
        assert_eq!(forward.weights, vec![1.0, 3.0, 5.0]);
        let reversed = law_in_parameter(&ball(true)).unwrap().unwrap();
        let reversed = reversed.canonical().unwrap();
        assert_eq!(reversed.control_points, vec![cps[2], cps[1], cps[0]]);
        assert_eq!(reversed.weights, vec![5.0, 3.0, 1.0]);
    }
    use crate::blend::fillet_standard_solver::p1::{
        FilletLawKind, CONSTANT_RADIUS_FS_TYPE, SURFACE_SURFACE_FS_TYPE, VARIABLE_RADIUS_FS_TYPE,
    };
    use crate::curve::line::Line;
    use crate::geom::vector2d::Vec2;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// The plane through the origin spanned by `x` (1, 0, 0) and `y` over `[0, 1]^2`.
    fn plane(y: Vec3) -> Surface {
        Surface::from(Plane::new(
            p(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn line(a: Point3, b: Point3) -> BSplineCurve {
        line_over(a, b, 1.0)
    }

    /// The segment from `a` to `b` over the parameters `[0, end]`.
    fn line_over(a: Point3, b: Point3, end: f64) -> BSplineCurve {
        let pw = vec![
            CPoint::new(a.x, a.y, a.z, NOW),
            CPoint::new(b.x, b.y, b.z, NOW),
        ];
        BSplineCurve::from_nurb(
            NurbCurve::new(pw, 1, vec![0.0, 0.0, end, end]).expect("curve"),
            3,
            false,
        )
    }

    /// The degree 1 curve through `points` at the parameters 0, 1/4, 1/2, 3/4, 1.
    fn polyline(points: [Point3; 5]) -> BSplineCurve {
        let pw = points
            .iter()
            .map(|q| CPoint::new(q.x, q.y, q.z, NOW))
            .collect();
        BSplineCurve::from_nurb(
            NurbCurve::new(pw, 1, vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0]).expect("curve"),
            3,
            false,
        )
    }

    #[test]
    fn a_checked_skin_cannot_skip_the_radius_bound() {
        let k = Kernel::default();
        for (approximate_arcs, mirror, complement) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (false, false, false),
        ] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs,
                mirror,
                complement,
                ..Default::default()
            };
            let mut c = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut a = line(p(0., 1., 0.), p(1., 1., 0.));
            // A narrow sector keeps the approximate arc, or its reflection
            // across the chord, inside the same radial band.
            let t = if mirror {
                0.0005
            } else if approximate_arcs {
                0.05
            } else {
                1.
            };
            let (y, z) = ((1. - t * t) / (1. + t * t), 2. * t / (1. + t * t));
            let mut b = line(p(0., y, z), p(1., y, z));
            a.insert_one_knot(0.25, 1).unwrap();
            let snapshot =
                |curves: [&BSplineCurve; 3]| curves.map(|c| c.nurb_ref().unwrap().clone());
            let before = snapshot([&c, &a, &b]);
            let result = fsg.create_radius_checked_skin(&k, 1e-5, 2., &mut c, [&mut a, &mut b]);
            assert!(result.is_err_and(|e| e.is_not_certified()));
            assert_eq!(snapshot([&c, &a, &b]), before);
            fsg.create_radius_checked_skin(&k, 1e-5, 1., &mut c, [&mut a, &mut b])
                .unwrap();
            fsg.create_surface(
                &k,
                1e-5,
                FilletSolverType::ConstRadius,
                &mut c,
                &mut a,
                &mut b,
            )
            .unwrap();
        }
    }

    /// WR-21288's wide round between z = 0 and x = 5 (radius 2), mirrored with and
    /// without its complement, through the checked entry with exact circles: each
    /// section is the circle about x = 5, z = 0, the centre x = 3, z = 2 reflected
    /// across the chord. The skin is certified about those centres, which the
    /// unmirrored centre cannot certify.
    #[test]
    fn a_checked_mirrored_skin_is_certified_about_the_reflected_centres() {
        let k = Kernel::default();
        let tolerance = 0.01;
        for complement in [true, false] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                mirror: true,
                complement,
                ..Default::default()
            };
            let mut c = line(p(3., -5., 2.), p(3., 15., 2.));
            let mut a = line(p(3., -5., 0.), p(3., 15., 0.));
            let mut b = line(p(5., -5., 2.), p(5., 15., 2.));
            a.insert_one_knot(0.25, 1).unwrap();
            let snapshot =
                |curves: [&BSplineCurve; 3]| curves.map(|c| c.nurb_ref().unwrap().clone());
            let before = snapshot([&c, &a, &b]);
            let result =
                fsg.create_radius_checked_skin(&k, tolerance, 2.5, &mut c, [&mut a, &mut b]);
            assert!(result.is_err_and(|e| e.is_not_certified()));
            assert_eq!(snapshot([&c, &a, &b]), before);
            let skin = fsg
                .create_radius_checked_skin(&k, tolerance, 2., &mut c, [&mut a, &mut b])
                .unwrap();
            assert!(!crate::blend::fillet_intersector::round_within_radius(
                &k, &skin, &c, 2., tolerance
            )
            .unwrap());
            let d = skin.natural_uv_domain();
            let (mut reflected, mut unmirrored): (f64, f64) = (0., 0.);
            for i in 0..=8 {
                for j in 0..=16 {
                    let uv = Point2::new(
                        d.min().x + (d.max().x - d.min().x) * f64::from(i) / 8.,
                        d.min().y + (d.max().y - d.min().y) * f64::from(j) / 16.,
                    );
                    let q = *skin
                        .evaluate(uv, 0, 0, EvaluateFlags::default())
                        .unwrap()
                        .first()
                        .unwrap()
                        .first()
                        .unwrap();
                    reflected = reflected.max((q.distance(p(5., q.y, 0.)) - 2.).abs());
                    unmirrored = unmirrored.max((q.distance(p(3., q.y, 2.)) - 2.).abs());
                }
            }
            assert!(
                reflected <= tolerance,
                "{reflected:e} off the radius about x = 5, z = 0"
            );
            assert!(unmirrored > tolerance, "{unmirrored:e}: not a wide section");
        }
    }

    /// #36730: a bar's top drawn as one spline, flat up to y = 0.7925 and bent up from there. Under
    /// a line on the flat it is the plane z = 8; under one on the bend, or across the joint, it is
    /// none. Its control points moved by more than their rounding are no plane either.
    #[test]
    fn a_spline_face_is_a_plane_only_under_a_line_on_its_flat_part() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Nurb;
        use crate::surface::surface::SurfaceKind;
        let top = |lift: f64| {
            let rows = [
                (-8.0, 8.0),
                (-3.686, 8.0 + lift),
                (0.7925, 8.0),
                (5.271, 8.0),
                (8.0, 11.0),
            ];
            let net = rows
                .iter()
                .map(|&(y, z)| [-20.0, 20.0].map(|x| CPoint::new(x, y, z, NOW)).to_vec())
                .collect();
            let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
            let net = Nurb::new(net, 2, 1, u, vec![0.0, 0.0, 40.0, 40.0]).unwrap();
            Surface::from(BSplineSurface::from_nurb(net, false))
        };
        let line = |u0: f64, u1: f64| {
            let (a, b) = (Point3::new(u0, 0.0, 0.0), Point3::new(u1, 18.0, 0.0));
            BSplineCurve::create_line_segment(2, a, b).unwrap()
        };
        let flat = flat_under(&top(0.0), &line(0.05, 0.05)).unwrap().unwrap();
        let SurfaceKind::Plane(plane) = flat.kind() else {
            panic!("a plane");
        };
        assert_eq!(plane.position().origin().z, 8.0);
        assert!(plane.position().z_axis().cross(Vec3::Z).length() < 1e-15);
        assert!(flat_under(&top(0.0), &line(0.05, 1.0)).unwrap().is_some());
        for (u0, u1) in [(1.5, 1.5), (0.05, 1.5)] {
            assert!(flat_under(&top(0.0), &line(u0, u1)).unwrap().is_none());
        }
        assert!(flat_under(&top(1e-9), &line(0.05, 0.05)).unwrap().is_none());
    }

    #[test]
    fn a_mixed_support_round_keeps_the_ordinary_skin_when_refinement_cannot_certify_it() {
        use crate::blend::fillet_solver::p1::FilletSurfaceGenerator;
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::surface::offset_surface::OffsetSurface as SurfaceOffset;
        use crate::surface::surface::SurfaceKind;

        let k = Kernel::default();
        let radius = 1.0;
        let tolerance = 1e-8;
        let ball = CircleBall {
            radii: Some([radius; 2]),
            chord: None,
            chamfer: None,
            keeps_own_offset: false,
            ang_tol_rad: 1e-3,
            law: None,
        };
        let support = Surface::from(Plane::new(
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        let support = Surface::from(SurfaceOffset::new(&k, -radius, support, true, 0).unwrap());
        // The rail's xy projection is a unit quarter circle. Adding (-y, x)
        // to that rail gives the second boundary of a ruled tangent support.
        // The centre and both rails use the same rational z parameter.
        let curve = |xy: [(f64, f64); 3]| {
            let points = xy
                .into_iter()
                .zip([0.0, 0.5, 1.0])
                .zip([1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0])
                .map(|(((x, y), z), w)| CPoint::weighted(p(x, y, z), w))
                .collect();
            BSplineCurve::from_nurb(
                NurbCurve::new(points, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
                3,
                false,
            )
        };
        for approximate_arcs in [true, false] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs,
                ..Default::default()
            };
            let xy = if approximate_arcs {
                [(0.0, 1.0); 3]
            } else {
                [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            };
            let mut centre = curve([(0.0, 0.0); 3]);
            let mut left = curve([(1.0, 0.0); 3]);
            let mut right = curve(xy);
            let outer = curve(xy.map(|(x, y)| (x - y, y + x)));
            let spline =
                BSplineSurface::create_ruled_surface(&right, &outer, SurfParamType::V).unwrap();
            let spline =
                Surface::from(SurfaceOffset::new(&k, radius, spline.into(), true, 0).unwrap());
            let mut uv_left = line(Vec3::ZERO, Vec3::Y);
            let mut uv_right = line(Vec3::ZERO, Vec3::X);
            let mut ordinary_centre = centre.copy();
            let mut ordinary_left = left.copy();
            let mut ordinary_right = right.copy();
            let ordinary = fsg
                .create_surface(
                    &k,
                    tolerance,
                    FilletSolverType::ConstRadius,
                    &mut ordinary_centre,
                    &mut ordinary_left,
                    &mut ordinary_right,
                )
                .unwrap();
            let (surface, pieces) = FilletSurfaceGenerator::Circular(fsg)
                .create_surface_replacing_uv(
                    &k,
                    tolerance,
                    FilletSolverType::ConstRadius,
                    Some(&mut centre),
                    &mut left,
                    &mut right,
                    &[],
                    [&support, &spline],
                    [&mut uv_left, &mut uv_right],
                    Some(&ball),
                )
                .unwrap();
            assert!(pieces.is_none());
            let SurfaceKind::BSpline(skin) = surface.kind() else {
                panic!("expected the ordinary circular skin");
            };
            assert_eq!(skin.gw_nurb().unwrap(), ordinary.gw_nurb().unwrap());
            assert_eq!(
                centre.gw_nurb().unwrap(),
                ordinary_centre.gw_nurb().unwrap()
            );
            assert_eq!(left.gw_nurb().unwrap(), ordinary_left.gw_nurb().unwrap());
            assert_eq!(right.gw_nurb().unwrap(), ordinary_right.gw_nurb().unwrap());
        }
    }

    #[test]
    fn a_collapsed_round_keeps_the_original_fit_when_no_radius_bound_passes() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let tolerance = 4e-5;
        let radius = 2.0;
        let mut centre = line(p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0));
        let mut left = line(p(1.0, 0.0, 0.0), p(1.0, 0.0, 1.0));
        let mut right = line(p(1.0, 0.0, 0.0), p(0.0, 1.0, 1.0));
        let mut original_centre = centre.copy();
        let original = fsg
            .create_surface(
                &k,
                tolerance,
                FilletSolverType::ConstRadius,
                &mut original_centre,
                &mut left.copy(),
                &mut right.copy(),
            )
            .unwrap();
        assert!(!crate::blend::fillet_intersector::round_within_radius(
            &k,
            &original,
            &original_centre,
            radius,
            tolerance
        )
        .unwrap());

        let result = fsg
            .create_radius_preferred_skin(
                &k,
                tolerance,
                radius,
                &mut centre,
                [&mut left, &mut right],
            )
            .unwrap();
        assert_eq!(result.gw_nurb().unwrap(), original.gw_nurb().unwrap());
    }

    #[test]
    fn a_mirror_with_unequal_rails_uses_the_chord_line() {
        let k = Kernel::default();
        for complement in [true, false] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                mirror: true,
                complement,
                ..Default::default()
            };
            let mut c = line(p(0., -5., 0.), p(0., 15., 0.));
            let mut a = line(p(0., -5., -2.005), p(0., 15., -2.005));
            let mut b = line(p(1.995, -5., 0.), p(1.995, 15., 0.));
            fsg.create_radius_checked_skin(&k, 0.01, 2., &mut c, [&mut a, &mut b])
                .unwrap();
        }
    }

    #[test]
    fn a_collapsed_round_refuses_an_uncertified_radius() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let tolerance = 4e-5;
        let radius = 2.0;
        let mut centre = line(p(0.0, 0.0, 0.0), p(0.0, 0.0, 1.0));
        let mut left = line(p(1.0, 0.0, 0.0), p(1.0, -0.1, 1.0));
        let mut right = line(p(1.0, 0.0, 0.0), p(1.0, 0.1, 1.0));
        let mut original_centre = centre.copy();
        let original = fsg
            .create_surface(
                &k,
                tolerance,
                FilletSolverType::ConstRadius,
                &mut original_centre,
                &mut left.copy(),
                &mut right.copy(),
            )
            .unwrap();
        assert!(!crate::blend::fillet_intersector::round_within_radius(
            &k,
            &original,
            &original_centre,
            radius,
            tolerance
        )
        .unwrap());

        let snapshot = |curves: [&BSplineCurve; 3]| curves.map(|c| c.nurb_ref().unwrap().clone());
        let before = snapshot([&centre, &left, &right]);
        let result = fsg.create_radius_checked_skin(
            &k,
            tolerance,
            radius,
            &mut centre,
            [&mut left, &mut right],
        );
        assert!(result.is_err_and(|e| e.is_not_certified()));
        assert_eq!(snapshot([&centre, &left, &right]), before);
    }

    /// The first chord of these unequal rails used to be a cubic,
    /// leaving the normal scan blind near the tip. With the circular
    /// station the normal limit fails before the radius can be certified.
    #[test]
    fn a_cubic_at_a_collapsed_end_cannot_hide_a_bad_normal() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let mut centre = line(p(0., 0., 0.), p(0., 0., 1.));
        let mut left = line(p(1., 0., 0.), p(1., 0., 1.));
        let mut right = line(p(1., 0., 0.), p(0., 1., 1.));
        let before = [&centre, &left, &right].map(|c| c.nurb_ref().unwrap().clone());
        let err = fsg
            .create_radius_checked_skin(&k, 4e-5, 2., &mut centre, [&mut left, &mut right])
            .unwrap_err();
        assert!(
            matches!(err.blend_failure(),Some(BlendFailure::SkinNormalPastStationCap{asked,reached,..}) if reached>asked)
        );
        assert_eq!(
            [&centre, &left, &right].map(|c| c.nurb_ref().unwrap().clone()),
            before
        );
    }

    /// A rolling-ball corner: z = 0 (normal +z, offset up) and y = 0 (normal -y,
    /// offset towards +y) with radius `r`; the offsets meet on `y = z = r`.
    fn corner(k: &Kernel, r: f64) -> ConstantRadiusAssistedFs {
        let mut s0 = OffsetSurface::new(
            k,
            r,
            plane(Vec3::new(0.0, 1.0, 0.0)),
            SurfaceId::Free(0),
            SS_UNKNOWN,
        )
        .expect("offset");
        let mut s1 = OffsetSurface::new(
            k,
            -r,
            plane(Vec3::new(0.0, 0.0, 1.0)),
            SurfaceId::Free(1),
            SS_UNKNOWN,
        )
        .expect("offset");
        s0.set_allow_extension(true);
        s1.set_allow_extension(true);
        ConstantRadiusAssistedFs::from_parts(
            1e-6,
            30.0 * PI / 180.0,
            2.0 * PI / 180.0,
            [r, r],
            [Some(s0), Some(s1)],
            [1.0, -1.0],
            [None, None],
        )
    }

    #[test]
    fn guess_plane_solve_finds_the_ball_on_a_corner() {
        let k = Kernel::default();
        let mut fs = corner(&k, 0.25);
        let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let mut t = TsectPnt::new();
        let found = fs
            .guess_point_on_plane_solve(
                &k,
                p(0.4, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                &d,
                &d,
                Point2::new(0.45, 0.3),
                Point2::new(0.35, 0.2),
                &mut t,
            )
            .expect("solve");
        assert!(found);
        let (a, b) = (t.uv_pos(SrfIndex::First), t.uv_pos(SrfIndex::Second));
        assert!(
            (a.x - 0.4).abs() < 1e-6 && (a.y - 0.25).abs() < 1e-6,
            "{a:?}"
        );
        assert!(
            (b.x - 0.4).abs() < 1e-6 && (b.y - 0.25).abs() < 1e-6,
            "{b:?}"
        );
        // LoadJacobian set the offsets to radius times orientation (as they were)
        assert_eq!(fs.surface(1).expect("s1").offset_distance(), -0.25);
    }

    #[test]
    fn point_on_plane_solve_finds_the_ball_on_a_corner() {
        use crate::blend::fillet_intersector::FilletSolverOps as IntersectorOps;
        let k = Kernel::default();
        let mut fs = corner(&k, 0.25);
        let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let mut t = TsectPnt::new();
        let found = point_on_plane_solve(
            &mut fs,
            &k,
            None,
            p(0.4, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            &d,
            &d,
            Point2::new(0.45, 0.3),
            Point2::new(0.35, 0.2),
            &mut t,
        )
        .expect("solve");
        assert!(found);
        // the first offset surface's point lies on the plane x = 0.4, on the ball's
        // centre line y = z = 0.25
        let c = t.srf_pos(SrfIndex::First);
        assert!(
            (c.x - 0.4).abs() < 1e-6 && (c.y - 0.25).abs() < 1e-6 && (c.z - 0.25).abs() < 1e-6,
            "{c:?}"
        );
        // the intersector's virtual dispatches to the same override
        let mut fs2 = corner(&k, 0.25);
        let mut t2 = TsectPnt::new();
        let found2 = IntersectorOps::point_on_plane_solve(
            &mut fs2,
            &k,
            p(0.4, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            &d,
            &d,
            Point2::new(0.45, 0.3),
            Point2::new(0.35, 0.2),
            &mut t2,
        )
        .expect("solve");
        assert!(found2);
        assert_eq!(t2.srf_pos(SrfIndex::First), c);
        // and so does the solver's own virtual (StepSolve, sm_FindFilletTsectPnt), not
        // the base SmFilletSolver::PointOnPlaneSolve
        let mut fs3 = corner(&k, 0.25);
        let mut t3 = TsectPnt::new();
        let ops: &mut dyn FilletSolverOps = &mut fs3;
        let found3 = ops
            .point_on_plane_solve(
                &k,
                None,
                p(0.4, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                &d,
                &d,
                Point2::new(0.45, 0.3),
                Point2::new(0.35, 0.2),
                &mut t3,
            )
            .expect("solve");
        assert!(found3);
        assert_eq!(t3.srf_pos(SrfIndex::First), c);
    }

    #[test]
    fn surface_surface_initial_values_use_its_extension() {
        let k = Kernel::default();
        let mut fs = SurfaceSurfaceFs::new(
            &k,
            &mut FilletBrep::new(),
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            [0.25, 0.25],
            [
                (plane(Vec3::new(0.0, 1.0, 0.0)), SurfaceId::Free(0)),
                (plane(Vec3::new(0.0, 0.0, 1.0)), SurfaceId::Free(1)),
            ],
            [true, false],
            [Point2::new(0.5, 0.25), Point2::new(0.5, 0.25)],
        )
        .expect("solver");
        assert_eq!(fs.trim_type, BoundaryTrimmingType::Minimal);
        assert!(fs.is_kind_of(SURFACE_SURFACE_FS_TYPE) && fs.is_kind_of(CONSTANT_RADIUS_FS_TYPE));
        let mut s1 = fs.base.surface(0).expect("s0").clone();
        let mut ivls = ExtentNd::new(4);
        let mut per = vec![false, false];
        let mut guess = vec![0.5, 0.25];
        let v = fs
            .load_initial_values(
                &k, None, true, 0, &mut s1, 0, &mut ivls, &mut per, &mut guess,
            )
            .expect("initial values")
            .expect("computed");
        assert_eq!((v.surface2_rail, v.surface2_index), (1, 2));
        assert_eq!(guess.len(), 4);
        assert!((guess[2] - 0.5).abs() < 1e-9 && (guess[3] - 0.25).abs() < 1e-9);
        // the domain extended by half its size on both sides
        let iv = ivls.get(2).expect("u interval");
        assert_eq!((iv.min(), iv.max()), (-0.5, 1.5));
        assert_eq!(per.len(), 4);

        // a plain constant-radius solver runs the base SetupOffsetExtension (wired)
        let mut cr = fs.base.clone();
        let (mut ivls2, mut per2, mut guess2) =
            (ExtentNd::new(4), vec![false, false], vec![0.5, 0.25]);
        let r = cr
            .load_initial_values(
                &k,
                None,
                true,
                0,
                &mut s1,
                0,
                &mut ivls2,
                &mut per2,
                &mut guess2,
            )
            .expect("base initial values");
        assert!(r.is_some());
        // nothing to do without the second surface
        assert!(cr
            .load_initial_values(&k, None, false, 0, &mut s1, 0, &mut ivls, &mut per, &mut guess)
            .expect("no-op")
            .is_none());
    }

    #[test]
    fn calc_fillet_geom_rejects_parallel_planes_then_steps() {
        let k = Kernel::default();
        let parallel = |z: f64| {
            Surface::from(Plane::new(
                p(0.0, 0.0, z),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            ))
        };
        let g = [Point2::new(0.5, 0.5), Point2::new(0.5, 0.5)];
        let mut fs = SurfaceSurfaceFs::new(
            &k,
            &mut FilletBrep::new(),
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            [0.1, 0.1],
            [
                (parallel(0.0), SurfaceId::Free(0)),
                (parallel(1.0), SurfaceId::Free(1)),
            ],
            [true, false],
            g,
        )
        .expect("solver");
        let e = fs.calc_fillet_geom(&k).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::Solver(SolverFailure::OffsetNormalsParallel))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
        let mut fs = SurfaceSurfaceFs::new(
            &k,
            &mut FilletBrep::new(),
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            [0.1, 0.1],
            [
                (plane(Vec3::new(0.0, 1.0, 0.0)), SurfaceId::Free(0)),
                (plane(Vec3::new(0.0, 0.0, 1.0)), SurfaceId::Free(1)),
            ],
            [true, false],
            g,
        )
        .expect("solver");
        let e = fs.calc_fillet_geom(&k).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::FilletSetUpInvalid(
                FilletSetUp::SolverExecutive
            ))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    #[test]
    fn type_queries_and_generators() {
        assert!(constant_radius_assisted_is_kind_of(
            CONSTANT_RADIUS_ASSISTED_FS_TYPE
        ));
        assert!(constant_radius_assisted_is_kind_of(CONSTANT_RADIUS_FS_TYPE));
        assert!(!constant_radius_assisted_is_kind_of(
            VARIABLE_RADIUS_FS_TYPE
        ));

        let k = Kernel::default();
        let law = FilletLaw::new(FilletLawKind::Linear {
            start_radius: 0.1,
            end_radius: 0.2,
        });
        let centre = Curve::from(Line::from_points(p(0.0, 0.0, 0.0), p(1.0, 0.0, 0.0), 3));
        let vr = VariableRadiusFs::from_surfaces(
            &k,
            &mut FilletBrep::new(),
            FilletSolverId(0),
            1e-6,
            0.5,
            0.03,
            [
                (plane(Vec3::new(0.0, 1.0, 0.0)), SurfaceId::Free(0)),
                (plane(Vec3::new(0.0, 0.0, 1.0)), SurfaceId::Free(1)),
            ],
            [1.0, -1.0],
            centre.clone(),
            law.clone(),
            false,
        );
        // the fillet law evaluates
        assert!(vr.is_ok());
        let mut vr = VariableRadiusFs {
            curve_based: CurveBasedFs::new(1e-6, 0.5, 0.03),
            law,
            law_orientation: false,
            law_interval: Extent1d::from_min_max(0.0, 1.0),
        };
        assert!(vr.is_kind_of(VARIABLE_RADIUS_FS_TYPE) && vr.is_kind_of(CURVE_BASED_FS_TYPE));
        assert!(!vr.is_kind_of(CONSTANT_RADIUS_FS_TYPE));
        let mut pseudo = FilletBrep::new();
        let e = vr
            .re_calc_fillet_geom(&k, &mut pseudo, false, None, None)
            .unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::FilletSetUpInvalid(
                FilletSetUp::ReferenceCurve
            ))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        // (no fillet geometry: upstream reads m_vFilletGeoms[0] out of bounds)
        assert!(matches!(
            vr.re_calc_fillet_geom(&k, &mut pseudo, false, None, Some(&centre)),
            Err(SolidError::InvalidInput { .. })
        ));

        // the generators' CreateSurface: G1 only for the blend curves of a
        // constant-radius solver
        let r1 = line(p(0.0, 0.0, 1.0), p(5.0, 0.0, 1.0));
        let r2 = line(p(0.0, 1.0, 0.0), p(5.0, 1.0, 0.0));
        let mut c = line(p(0.0, 1.0, 1.0), p(5.0, 1.0, 1.0));
        let (mut a, mut b) = (r1.copy(), r2.copy());
        let s = CircularCrossSectionFsg::default()
            .create_surface(
                &k,
                1e-6,
                FilletSolverType::ConstRadius,
                &mut c,
                &mut a,
                &mut b,
            )
            .expect("circular");
        let corner = s.evaluate_point(Point2::new(0.0, 0.0)).expect("point");
        assert!(corner.distance(p(0.0, 0.0, 1.0)) < 1e-6);
    }

    /// A quarter of the unit cylinder about the x axis over `x0..x1`: a cubic in u whose
    /// rows' weights are `rows` (a rational parameterisation of x) by the quarter circle in
    /// v, every weight times `scale` (the same surface for every `scale`).
    fn quarter_cylinder(x0: f64, x1: f64, rows: [f64; 4], scale: f64) -> BSplineSurface {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::p1::CanonicalSurfaceData;
        use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
        let h = core::f64::consts::FRAC_1_SQRT_2;
        let arc = [(1.0, 0.0, 1.0), (1.0, 1.0, h), (0.0, 1.0, 1.0)];
        let mut cps = Vec::new();
        let mut wts = Vec::new();
        for (i, f) in rows.into_iter().enumerate() {
            let x = x0 + (x1 - x0) * i as f64 / 3.0;
            for (y, z, w) in arc {
                cps.push(p(x, y, z));
                wts.push(scale * f * w);
            }
        }
        BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 3,
            v_degree: 2,
            control_points: &cps,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[4, 4],
            v_multiplicities: &[3, 3],
            u_knots: &[x0, x1],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&wts),
            uv_domain: None,
        })
        .expect("surface")
    }

    #[test]
    fn a_definition_net_joins_on_the_joined_surface_s_weight_scale() {
        // #14405: each definition's net centres its weights on 1, so neighbouring pieces
        // meet on different homogeneous scales. Joined as they are, the joint row's
        // weights are averaged to neither piece's: the spans either side leave both pieces
        // at the same parameters (here by over 1e-2), the rails' iso curves with them, and
        // the rails (joined by `create_by_joining`, which matches the weights) no longer
        // lie on the surface where the trim looks for them. Put on the joined surface's
        // scale first, the join is the two pieces.
        use crate::nurbs::b_spline_surface::SurfParamType;
        let a = quarter_cylinder(0.0, 1.0, [1.0, 1.3, 0.8, 1.0], 1.0);
        let b = quarter_cylinder(1.0, 2.0, [1.0, 0.9, 1.2, 1.0], 1.7);
        let off = |joined: &BSplineSurface| {
            let mut d = 0.0_f64;
            for i in 0..=40 {
                let u = 2.0 * f64::from(i) / 40.0;
                let piece = if u <= 1.0 { &a } else { &b };
                for v in [0.0, 0.25, 0.5, 1.0] {
                    let uv = Point2::new(u, v);
                    let want = piece.evaluate_point(uv).expect("piece");
                    d = d.max(joined.evaluate_point(uv).expect("joined").distance(want));
                }
            }
            d
        };
        let mut plain = b.copy();
        let averaged = a
            .copy()
            .join_surface(&mut plain, SurfParamType::U, 0.0)
            .expect("join");
        assert!(off(&averaged) > 1e-2, "{:e}", off(&averaged));
        let mut scaled = b.copy();
        scale_to_joint(&a, &mut scaled).expect("scale");
        let joined = a
            .copy()
            .join_surface(&mut scaled, SurfParamType::U, 0.0)
            .expect("join");
        assert!(off(&joined) < 1e-14, "{:e}", off(&joined));
        // the pieces' own scales match: nothing to do
        let mut same = quarter_cylinder(1.0, 2.0, [1.0, 0.9, 1.2, 1.0], 1.0);
        let before = same.copy();
        scale_to_joint(&a, &mut same).expect("scale");
        assert_eq!(same.control_points().ok(), before.control_points().ok());
    }

    /// An edge support's closed pipe has two feet at its seam (the edge's vertex azimuth); the
    /// first guess is the edge point at the fan's middle, also off the seam.
    #[test]
    fn an_edge_support_s_foot_guess_is_on_the_edge_at_the_fan_s_middle() {
        use crate::blend::edge_support::{edge_support, FanReach};
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;

        let k = Kernel::default();
        let frame = Axis2Placement::new(p(0.0, 0.0, 10.0), Vec3::X, Vec3::Y);
        let curve: Curve = Ellipse::create_canonical_circle(&k, &frame, 7.0, None, None)
            .unwrap()
            .into();
        let ivl = Extent1d::from_min_max(0.0, 360.0);
        let e = edge_support(
            &k,
            &curve,
            ivl,
            [Vec3::Z, Vec3::X],
            0.0,
            10.0,
            1e-9,
            FanReach::Normals,
        )
        .unwrap()
        .unwrap();
        let base = &e.surface;
        let domain = base.natural_uv_domain_with_nurb(&k).unwrap();
        let mid_v = 0.5 * (domain.min().y + domain.max().y);

        let seam = p(5.5, 0.0, 10.0);
        let feet = surface_global_point_solve(&k, base, None, &domain, seam, EFF_ZERO_SQ).unwrap();
        assert_eq!(feet.len(), 2);
        for foot in &feet {
            let on_edge = base.evaluate_point(&k, *foot).unwrap();
            assert!((on_edge - p(7.0, 0.0, 10.0)).length() < 1e-12);
        }
        assert!(((feet[0].x - feet[1].x).abs() - 1.0).abs() < 1e-12);
        let seam_guess = edge_support_guess(&k, base, Some(FanParameter::V), seam)
            .unwrap()
            .unwrap();
        let on_seam = base.evaluate_point(&k, seam_guess).unwrap();
        assert!((on_seam - p(7.0, 0.0, 10.0)).length() < 1e-12);
        assert_eq!(seam_guess.y, mid_v);

        let pnt = p(-5.5, 0.0, 10.0);
        let g = edge_support_guess(&k, base, Some(FanParameter::V), pnt)
            .unwrap()
            .unwrap();
        let on_edge = base.evaluate_point(&k, g).unwrap();
        assert!((on_edge - p(-7.0, 0.0, 10.0)).length() < 1e-12);
        assert_eq!(g.y, mid_v);
        let pipe: Surface = crate::surface::offset_surface::OffsetSurface::new(
            &k,
            e.offset,
            base.clone_for_evaluation().unwrap(),
            false,
            SS_UNKNOWN,
        )
        .unwrap()
        .into();
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let off_pt = pipe.evaluate_point(&k, g).unwrap();
        assert!((off_pt - p(-7.0 - 10.0 * c, 0.0, 10.0 + 10.0 * c)).length() < 1e-12);
    }

    /// A plane has no edge support guess: the guess is only for a rail rolled onto an edge.
    #[test]
    fn a_face_has_no_edge_support_guess() {
        let k = Kernel::default();
        let g = edge_support_guess(&k, &plane(Vec3::Y), None, p(0.5, 0.5, 2.0)).unwrap();
        assert!(g.is_none());
    }
}
