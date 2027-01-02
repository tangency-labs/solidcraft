//! Standard fillet solvers (part 1): the constant-radius solver's constructors and
//! equations, the constant-distance solver's equations and initial values, the
//! curve-based solver's base-curve evaluation, the variable-radius solver's radius
//! queries, the surface/surface solver's offset extension and the linear, circular and
//! blend-curve cross section fillet surface generators.
//!
//! Upstream: `source/SMLib/src/SmFilletStandardSolver.cpp`,
//! `source/SMLib/inc/SmFilletStandardSolver.h`.
//!
//! | Rust                                                     | Upstream                                              |
//! |----------------------------------------------------------|-------------------------------------------------------|
//! | [`ConstantRadiusFs`] (alias of the co-ported [`ConstantRadiusAssistedFs`]) | `SmConstantRadiusFS` (members; `Drop` is `~SmConstantRadiusFS`) |
//! | [`ConstantRadiusAssistedFs::from_surfaces`]              | `SmConstantRadiusFS::SmConstantRadiusFS` (surfaces)   |
//! | [`constant_radius_from_edgeuse`]                         | `SmConstantRadiusFS::SmConstantRadiusFS` (edge use)   |
//! | [`ConstantRadiusAssistedFs::setup_offset_values`]        | `SmConstantRadiusFS::SetupOffsetValues`               |
//! | [`ConstantRadiusAssistedFs::load_jacobian`]              | `SmConstantRadiusFS::LoadJacobian`                    |
//! | [`ConstantRadiusAssistedFs::jacobian_size`]              | `SmConstantRadiusFS::GetJacobianSize`                 |
//! | [`ConstantRadiusAssistedFs::offset_radii_can_change`]    | `SmConstantRadiusFS::OffsetRadiiCanChange`            |
//! | [`ConstantRadiusAssistedFs::fillet_radius`]              | `SmConstantRadiusFS::GetFilletRadius`                 |
//! | [`ConstantRadiusAssistedFs::oriented_offsets`]           | none (#15906): `m_dFilletRadii[i]*m_dOrientations[i]` |
//! | [`CONSTANT_RADIUS_FS_TYPE`], [`constant_radius_is_kind_of`] | `SmConstantRadiusFS::GetType`, `GetTypeString`, `IsKindOf` |
//! | [`CONSTANT_RADIUS_ASSISTED_FS_TYPE`]                     | `SmConstantRadiusAssistedFS::GetType`, `GetTypeString` (`Drop` is the destructor) |
//! | [`SurfaceSurfaceFs`]                                     | `SmSurfaceSurfaceFS` (members; `Drop` is the destructor) |
//! | [`SurfaceSurfaceFs::set_fillet_trim_type`]               | `SmSurfaceSurfaceFS::SetFilletTrimType`               |
//! | [`SurfaceSurfaceFs::setup_offset_extension`]             | `SmSurfaceSurfaceFS::SetupOffsetExtension`            |
//! | [`SurfaceSurfaceFs::type_code`], [`SurfaceSurfaceFs::type_string`] | `SmSurfaceSurfaceFS::GetType`, `GetTypeString` |
//! | [`ConstantDistanceFs`]                                   | `SmConstantDistanceFS` (members; `Drop` is the destructor) |
//! | [`ConstantDistanceFs::can_make_analytic`], [`ConstantDistanceFs::distance`] | `CanMakeAnalytic`, `GetDistance`  |
//! | [`ConstantDistanceFs::setup_offset_values`]              | `SmConstantDistanceFS::SetupOffsetValues`             |
//! | [`ConstantDistanceFs::load_jacobian`]                    | `SmConstantDistanceFS::LoadJacobian`                  |
//! | [`ConstantDistanceFs::jacobian_size`]                    | `SmConstantDistanceFS::GetJacobianSize`               |
//! | [`ConstantDistanceFs::load_initial_values`]              | `SmConstantDistanceFS::LoadInitialValues`             |
//! | [`InitialSurface`]                                       | the `crSurface1` argument of `LoadInitialValues`      |
//! | [`ConstantDistanceFs::is_kind_of`], [`ConstantDistanceFs::type_code`], [`ConstantDistanceFs::type_string`] | `IsKindOf`, `GetType`, `GetTypeString` |
//! | [`CurveBasedFs`], [`CurveBasedFs::new`], [`CurveBasedFs::new_in`] | `SmCurveBasedFS`, `SmCurveBasedFS::SmCurveBasedFS` (`Drop` is the destructor) |
//! | [`CurveBasedFs::original_curve`], [`CurveBasedFs::set_original_curve`] | `GetOriginalCurve`, `SetOriginalCurve`  |
//! | [`CurveBasedFs::evaluate_base_curve`]                    | `SmCurveBasedFS::EvaluateBaseCurve`                   |
//! | [`CurveBasedFs::is_kind_of`], [`CurveBasedFs::type_code`], [`CurveBasedFs::type_string`] | `IsKindOf`, `GetType`, `GetTypeString` |
//! | [`VariableRadiusFs`]                                     | `SmVariableRadiusFS` (members; `Drop` is the destructor) |
//! | [`VariableRadiusFs::fillet_law`], [`VariableRadiusFs::fillet_law_orientation`], [`VariableRadiusFs::fillet_law_interval`], [`VariableRadiusFs::set_fillet_law_interval`] | `GetFilletLaw`, `GetFilletLawOrientation`, `GetFilletLawInterval`, `SetFilletLawInterval` |
//! | [`FilletLaw::corner_parameters`] | `SmFilletLaw::GetCornerParameters`, `SmBSplineFilletLaw::GetCornerParameters` (the fork's 6eecf04) |
//! | [`VariableRadiusFs::radius_corner_parameters`], [`VariableRadiusFs::is_at_radius_corner`], [`VariableRadiusFs::radius_parameter`] | `SmVariableRadiusFS::GetRadiusCornerParameters`, `IsAtRadiusCorner`, `GetRadiusParameter` (the fork's 6eecf04) |
//! | [`VariableRadiusFs::offset_radii_can_change`]            | `SmVariableRadiusFS::OffsetRadiiCanChange`            |
//! | [`VariableRadiusFs::set_extension_flags`]                | `SmVariableRadiusFS::SetExtensionFlags`               |
//! | [`VariableRadiusFs::setup_offset_values`]                | `SmVariableRadiusFS::SetupOffsetValues`               |
//! | [`VariableRadiusFs::jacobian_size`]                      | `SmVariableRadiusFS::GetJacobianSize`                 |
//! | [`VariableRadiusFs::type_code`], [`VariableRadiusFs::type_string`] | `SmVariableRadiusFS::GetType`, `GetTypeString` |
//! | [`LinearCrossSectionFsg::create_surface`]                | `SmLinearCrossSectionFSG::CreateSurface`              |
//! | [`CircularCrossSectionFsg`], [`CircularCrossSectionFsg::create_surface_from_curves`] | `SmCircularCrossSectionFSG`, `CreateSurfaceFromCurves` |
//! | [`GuessSphereSolve::new`]                                | `SmGuessSphereSolveENFO::SmGuessSphereSolveENFO` (file-local class) |
//! | [`FilletSolver`] (re-exported from `blend.fillet_solver_p1`) | the `SmFilletSolver` base of the solvers (`FilletSolver::is_kind_of` is `SmFilletSolver::IsKindOf`) |
//! | [`FilletSolverType`], [`FilletSurfaceGeneratorType`] (re-exported from `blend.fillet_solver_p1`), [`BoundaryTrimmingType`] (re-exported from `blend.fillet_geom_p1`) | `SmFilletSolverType`, `SmFilletSurfaceGeneratorType`, `SmBoundaryTrimmingType` |
//! | [`FilletLaw`], [`FilletLawKind`] (CO-PORTED)             | `SmFilletLaw`, `SmLinearFilletLaw`, `SmBSplineFilletLaw` (the data these solvers read; `Evaluate` is in `blend::fillet_executive::p1`, the constructors in `blend::fillet_executive::p2`) |
//! | [`JacobianSurfaces`]                                     | the `rpSurface1`, `rpSurface2` arguments of `LoadJacobian` |
//!
//! Deviations:
//! - **The edge curve continued as its end span.** (not upstream, tangency-labs/solidcraft#20705)
//!   [`CurveBasedFs::evaluate_base_curve`] continues the edge curve past its ends C-infinity
//!   (its end span's polynomial, `CreateExtendedCurve`'s precise extension), where upstream
//!   continues it G1. The variable radius solver reads the curve's parameter as the radius
//!   law's argument, and the law is continued past the edge as its end span's polynomial
//!   (#2706): a G1 extension keeps the curve's tangent at the joint but not its speed, so the
//!   radius by distance along the round turned there, a corner of the balls that neither the
//!   law nor the faces have. The skin's hold (`FlushCurve`, #15256) cannot prove a skin of
//!   smooth spans over that corner, and split the spans about it to its station cap (minutes
//!   of work before the refusal). A rational arc's continuation stays on its conic.
//! - **Rails that meet end at one point.** (WR-594, the fork's tangency-labs/smlib
//!   `5fdefb9`; no longer opt-in) `CircularCrossSectionFsg::create_surface_from_curves`
//!   moves both rails' end control points to their midpoint at an end where they lie
//!   within the approximation tolerance of each other, so the point section there lies
//!   on both rails.
//! - **Exact circles of one arc count.** (WR-711, not upstream or in the fork)
//!   `CircularCrossSectionFsg::create_surface_from_curves` with exact arcs takes a second pass when its circles' arc counts differ, building
//!   each circle of fewer arcs again with the most (`ArcCounts`), as the approximated
//!   arcs' second pass does with knots; and each point section takes the nearest
//!   circle's arcs and weights (`collapse_point_sections`).
//! - **Mirrored sections mirrored once.** (WR-21288, not upstream) With mirrored
//!   approximated arcs of equal radii, the second pass keeps a section that already has
//!   the most knots as the first pass mirrored it; upstream mirrors it a second time,
//!   back to the unmirrored arc.
//! - **Knife edges.** With `fixes.fillet_knife_edge_rounds` (WR-570, the fork's
//!   tangency-labs/smlib `b7ec55b`, not in SMLib at the pin) the edge-use constructors
//!   orient their offsets by `sector_sides` (`sm_SectorSides`), which also sides a
//!   cusp's faces; off, they keep upstream's tangency refusal.
//! - **Object model.** `SmConstantRadiusFS` is the co-ported [`ConstantRadiusAssistedFs`]
//!   of `blend.fillet_custom_solver` (the members of `SmFilletSolver`,
//!   `SmConstantRadiusFS` and `SmConstantRadiusAssistedFS` are the same), aliased as
//!   [`ConstantRadiusFs`]. The other solvers hold the [`FilletSolver`] base of unit
//!   `blend.fillet_solver_p1`. `GetSurface` is [`FilletSolver::surface`] (the fillet
//!   geometry for the surfaces, `m_pFGForSurfaces`, is never set by these solvers). A
//!   missing surface, an out-of-range rail index
//!   or a missing original curve (upstream dereferences `NULL` or indexes past its
//!   arrays) is [`SolidError::InvalidInput`]. The solver type and run-time type queries
//!   are plain functions and constants.
//! - **Constructors.** The edge-use constructor returns `Err` where upstream signals
//!   `SM_ERR` and leaves a half-built solver (tangent surfaces). It takes the B-rep
//!   mutably (`SmEdgeuse::EvaluateBinormal` may create a UV trim curve). Its offset
//!   surfaces share the face surfaces (the copies keep their owner); the surface
//!   constructor's take the caller's surfaces. Constructors are fallible: the offset
//!   surface constructor (`SM_SS_UNKNOWN` singularities) evaluates its base. The
//!   constructors take the executive's pseudo B-rep ([`FilletBrep`]) and the solver's
//!   identity ([`FilletSolverId`]): the `SmFilletSolver` constructor's default fillet
//!   geometry ([`FilletSolver::new_in`]) is stored there, and `FinishConstruction`
//!   ([`FilletSolver::finish_construction`]) installs copies of the offsets into it. A
//!   construction that fails after the base leaves that geometry in `pseudo` (the
//!   arena does not delete; upstream's half-built solver holds it).
//! - **Offset surfaces.** The rails are the ported `SmOffsetSurface`
//!   (`surface.offset_surface`) through [`OffsetSurface`]. Evaluations store the base
//!   extension they make, so `crSurface1` of `LoadInitialValues` names the solver's own
//!   rail surface or another one ([`InitialSurface`]): upstream's callers pass
//!   `*GetSurface(lRailIndex)`, whose extension (and grown natural UV domain) then stays
//!   on the solver, and the other rail's surface is `rpSurface2` itself. Its
//!   `rpSurface2->LocalPointSolve` / `GlobalPointSolve` run on a copy of the other
//!   rail's offset (the generic point solvers take the surface shared); an extension
//!   the local solve made is handed back to the solver's offset. The `SmTemporaryChangeValue` on the
//!   other base's `GetOutOfBoundsEnabled()` changes the solver's surface (and
//!   `crSurface1` when it has the same base) in place and restores it on every exit.
//! - **Arguments.** Out-params become return values; `SmContext` arguments are dropped.
//!   `LoadJacobian` takes the base-surface identities of `rpSurface1` / `rpSurface2`
//!   ([`JacobianSurfaces`]) and the in/out offsets `rlSurf1Offset`, `rlSurf2Offset` as
//!   a pair; `rbFoundAnswer` is the result. `LoadInitialValues` takes `rlSurface2Index` (read when
//!   `rbDoSurf2Calcs` is `0`) and returns the rail of `rpSurface2` and the new index. The
//!   surface generators drop the solver (they read only its tolerance and type) and
//!   their unused centre line, surface and UV curve arguments; the rails are plain
//!   B-spline curves changed in place as upstream (knot insertion and synchronisation).
//!   The circular generator's `CreateSurfaceFromCurves` takes the centre line as a
//!   [`Curve`] of an `SmBSplineCurve` kind, so `GetDegree` / `IsLine` / `IsArc` /
//!   `Evaluate` / `GetNaturalInterval` dispatch on its kind as upstream's virtual calls
//!   on `rCenterLine` do (an `SmLine` centre line, `SmOffsetGeometryCreation.cpp:2717-2751`,
//!   answers degree 1 and `SmLine::IsLine` even after `MakeCurvesCompatible` raised its
//!   NURB to degree 3); the knot synchronisation edits its NURB part.
//! - **No blend curve.** `SmBlendCurveCrossSectionFSG` is not ported any more: every
//!   blend-curve request is the G^n section (`blend::fillet_section`), and the old
//!   generator was retired with `fillet_gn_section_generator` (WR-685, #2273).
//! - **Indexing.** `rF`, the Jacobian, `crX`, `rGuessT`, `rIntervals` and the cross
//!   section array of `CreateSurfaceFromCurves` are indexed with checks: an index
//!   upstream would read or write out of bounds is [`SolidError::InvalidInput`]
//!   (`SmCircularCrossSectionFSG::CreateSurfaceFromCurves` reads past its cross sections
//!   when a ruled or revolved surface needs a second, knot-equalising pass).
//! - **Unported callees.** `SmFilletSolver::SetExtensionFlags`
//!   ([`FilletSolver::set_extension_flags`]) takes the B-rep and stops at its corner
//!   lookup (`blend.fillet_executive_p1`).
//! - No recursion.

use crate::blend::fillet_custom_solver::{
    offset_compute_inward_vector, offset_evaluate_1st, offset_evaluate_2nd, offset_evaluate_point,
    offset_local_point_solve, offset_natural_uv_domain, surface_global_point_solve,
    unique_surface_foot, ConstantRadiusAssistedFs, OffsetSurface, SurfaceId,
};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId};
use crate::blend::fillet_solver::p1::{
    ExtensionCorners, FilletSolverOps, FilletSphereSolveEnfo, FilletSurfaceGenerator,
};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p5::is_arc_base;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::trace::defect;
use crate::error::blend::{SolverFailure, TraceFailure};
use crate::error::{ignored, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent1d::{Extent1d, ExtentNd};
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::matrix::Matrix;
use crate::geom::solution_array::SolutionArray;
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
use crate::nurbs::b_spline_curve::{BSplineCurve, ControlPointForm};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType, SkinnedSurfaceOptions};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::Direction as NurbDirection;
use crate::nurbs::srf_tool;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::surface::procedural_blend::chamfer::StationSize;
use crate::surface::surface::p1::zone_tol_3d;
use crate::surface::surface::p3::{out_of_bounds_enabled, set_out_of_bounds_enabled};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::{SS_UMAX, SS_UMIN};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as edgeuse;
use crate::topology::edgeuse::p2 as edgeuse_p2;
use crate::topology::edgeuse::p3 as edgeuse_p3;
use crate::topology::face::p2 as face;
use crate::topology::{edge, Brep, EdgeuseId};

const OP: &str = "blend::fillet_standard_solver::p1";
const OP_CR_CTOR: &str = "blend::fillet_standard_solver::p1::constant_radius_from_edgeuse";
const OP_CR_JAC: &str = "blend::fillet_standard_solver::p1::ConstantRadiusFs::load_jacobian";
const OP_CD_JAC: &str = "blend::fillet_standard_solver::p1::ConstantDistanceFs::load_jacobian";
const OP_CD_INIT: &str =
    "blend::fillet_standard_solver::p1::ConstantDistanceFs::load_initial_values";
const OP_BASE: &str = "blend::fillet_standard_solver::p1::CurveBasedFs::evaluate_base_curve";
const OP_CIRC: &str =
    "blend::fillet_standard_solver::p1::CircularCrossSectionFsg::create_surface_from_curves";
const OP_VR: &str = "blend::fillet_standard_solver::p1::VariableRadiusFs";
/// Why a surface evaluation asked for first partials has them.
pub(super) const FIRST_PARTIALS: &str =
    "a surface evaluation asked for first partials returns them";
/// Why the circular generator's first pass has an arc to tweak or mirror: both of its
/// branches (approximated and exact arcs) build one before.
const FIRST_PASS_ARC: &str = "the first pass builds an arc for every section it keeps";

/// `dAnalyticTol` of the surface generators and `SetExtensionFlags`.
const ANALYTIC_TOL: f64 = 1.0e-8;

/// Sample count of the generators' `IsLine` / `IsArc` tests.
const ANALYTIC_SAMPLES: u64 = 11;

// ---- run-time types ---------------------------------------------------------------------

/// `TOPO_BASE_TYPE`.
const TOPO_BASE_TYPE: i64 = 16000;

/// `SmFilletSolver_TYPE` (`TOPO_BASE_TYPE + 37`, [`FilletSolver::TYPE`]).
pub const FILLET_SOLVER_TYPE: i64 = FilletSolver::TYPE;
/// `SmVariableRadiusFS_TYPE` (`TOPO_BASE_TYPE + 38`).
pub const VARIABLE_RADIUS_FS_TYPE: i64 = TOPO_BASE_TYPE + 38;
/// `SmConstantRadiusFS_TYPE` (`TOPO_BASE_TYPE + 42`).
pub const CONSTANT_RADIUS_FS_TYPE: i64 = TOPO_BASE_TYPE + 42;
/// `SmConstantRadiusAssistedFS_TYPE` (`TOPO_BASE_TYPE + 43`).
pub const CONSTANT_RADIUS_ASSISTED_FS_TYPE: i64 = TOPO_BASE_TYPE + 43;
/// `SmSurfaceSurfaceFS_TYPE` (`TOPO_BASE_TYPE + 44`).
pub const SURFACE_SURFACE_FS_TYPE: i64 = TOPO_BASE_TYPE + 44;
/// `SmConstantDistanceFS_TYPE` (`TOPO_BASE_TYPE + 45`).
pub const CONSTANT_DISTANCE_FS_TYPE: i64 = TOPO_BASE_TYPE + 45;
/// `SmCurveBasedFS_TYPE` (`TOPO_BASE_TYPE + 46`).
pub const CURVE_BASED_FS_TYPE: i64 = TOPO_BASE_TYPE + 46;

/// `SmConstantRadiusFS::GetTypeString`.
pub const CONSTANT_RADIUS_FS_TYPE_STRING: &str = "SmConstantRadiusFS_TYPE";
/// `SmConstantRadiusAssistedFS::GetTypeString`.
pub const CONSTANT_RADIUS_ASSISTED_FS_TYPE_STRING: &str = "SmConstantRadiusAssistedFS_TYPE";

/// `SmConstantRadiusFS::IsKindOf`: `SmConstantRadiusFS_TYPE` or a type a fillet solver
/// is ([`FilletSolver::is_kind_of`]).
#[must_use]
pub const fn constant_radius_is_kind_of(t: i64) -> bool {
    t == CONSTANT_RADIUS_FS_TYPE || FilletSolver::is_kind_of(t)
}

/// The fillet solver base (`SmFilletSolver`), the solver kind (`SmFilletSolverType`)
/// and the surface generator kind (`SmFilletSurfaceGeneratorType`) of unit
/// `blend.fillet_solver_p1`, re-exported here.
pub use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSolverType, FilletSurfaceGeneratorType,
};

/// An `SmBoolean` result whose failure upstream cannot see (`IsPeriodic`): `Unported`
/// propagates, any other failure reads as `TRUE`.
fn boolean_status(r: Result<bool>) -> Result<bool> {
    match r {
        Ok(v) => Ok(v),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(true),
    }
}

/// [`boolean_status`] for `IsSingularity`: a failure reads as singular, direction
/// unknown (`SM_SP_NEITHER`, the `v` branch).
fn singularity_status(
    r: Result<crate::surface::surface::p5::Singularity>,
) -> Result<crate::surface::surface::p5::Singularity> {
    match r {
        Ok(v) => Ok(v),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(crate::surface::surface::p5::Singularity {
            singular: true,
            direction: SurfParamType::Neither,
        }),
    }
}

/// How a fillet surface is trimmed (`SmBoundaryTrimmingType`): the enum co-ported by
/// `blend.fillet_geom_p1` (PR #147), re-exported here.
pub use crate::blend::fillet_geom::p1::BoundaryTrimmingType;
pub use crate::blend::fillet_law::{FilletLaw, FilletLawKind};
use crate::blend::fillet_law::{RunOn, ONE_DERIVATIVE};

// ---- the SmFilletSolver base --------------------------------------------------------------

/// `GetSurface(lRailIndex)` of the [`FilletSolver`] base as these solvers dereference
/// it: the rail's offset surface, which must be set.
pub(crate) trait SolverRails {
    /// `*GetSurface(rail)`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a rail index above 1 or a missing surface
    /// (upstream dereferences `NULL`); those of [`FilletSolver::surface`].
    fn rail(&self, rail: usize) -> Result<&OffsetSurface>;

    /// `*GetSurface(rail)`, mutable.
    ///
    /// # Errors
    ///
    /// As [`SolverRails::rail`].
    fn rail_mut(&mut self, rail: usize) -> Result<&mut OffsetSurface>;

    /// `GetSurface(0)->SetOffsetDistance(r * m_dOrientations[0])`, then rail 1.
    ///
    /// # Errors
    ///
    /// As [`SolverRails::rail`].
    fn set_offsets(&mut self, radius: f64) -> Result<()>;
}

impl SolverRails for FilletSolver {
    fn rail(&self, rail: usize) -> Result<&OffsetSurface> {
        self.surface(rail)?
            .map(|slot| &slot.surface)
            .ok_or_else(|| SolidError::invalid_input(OP, "no offset surface for the rail"))
    }

    fn rail_mut(&mut self, rail: usize) -> Result<&mut OffsetSurface> {
        self.surface_mut(rail)?
            .map(|slot| &mut slot.surface)
            .ok_or_else(|| SolidError::invalid_input(OP, "no offset surface for the rail"))
    }

    fn set_offsets(&mut self, radius: f64) -> Result<()> {
        self.check_station_radius(radius, OP)?;
        // each rail's offset is the radius times the station's weight for it (T-7073)
        let [w0, w1] = self.station_weights;
        for (rail, r) in [(0, radius * w0), (1, radius * w1)] {
            let d = r * self.orientation(rail)?;
            self.rail_mut(rail)?.set_offset_distance(d);
        }
        Ok(())
    }
}

// ---- shared index helpers -----------------------------------------------------------------

fn x_at(x: &[f64], i: usize, op: &'static str) -> Result<f64> {
    x.get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "crX index out of range"))
}

fn set_f(f: &mut [f64], i: usize, v: f64, op: &'static str) -> Result<()> {
    let slot = f
        .get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(op, "rF index out of range"))?;
    *slot = v;
    Ok(())
}

fn set_j(j: &mut Matrix, row: usize, col: usize, v: f64, op: &'static str) -> Result<()> {
    j.set_at(row, col, v)
        .map_err(|_| SolidError::invalid_input(op, "Jacobian index out of range"))
}

fn add(a: usize, b: usize, op: &'static str) -> Result<usize> {
    a.checked_add(b)
        .ok_or_else(|| SolidError::invalid_input(op, "index overflow"))
}

fn sub(a: usize, b: usize, op: &'static str) -> Result<usize> {
    a.checked_sub(b)
        .ok_or_else(|| SolidError::invalid_input(op, "index underflow"))
}

fn uv_at(x: &[f64], i: usize, op: &'static str) -> Result<Point2> {
    Ok(Point2::new(x_at(x, i, op)?, x_at(x, add(i, 1, op)?, op)?))
}

fn interval_mut<'a>(
    ivls: &'a mut ExtentNd,
    i: usize,
    op: &'static str,
) -> Result<&'a mut Extent1d> {
    ivls.get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(op, "rIntervals index out of range"))
}

/// The `rpSurface1` / `rpSurface2` arguments of `LoadJacobian`: the identity of the
/// base surface of each (`None` for `NULL`), used only to map them to the solver's
/// surfaces.
pub type JacobianSurfaces = [Option<SurfaceId>; 2];

// ---- SmConstantRadiusFS -------------------------------------------------------------------

/// The constant-radius fillet solver (`SmConstantRadiusFS`): the co-ported
/// [`ConstantRadiusAssistedFs`] holds its members.
pub type ConstantRadiusFs = ConstantRadiusAssistedFs;

/// `SE(SmEdgeuse::EvaluateBinormal(dT, FALSE, rPnt, rBinVec, NULL, &rFaceuseNormal))`:
/// the binormal and face use normal of an edge use. The status is only signalled
/// (`SE`): after a failure the binormal keeps its `SM_UNDEF_DOUBLE` initial value and
/// the face use normal is zero (`EvaluateBinormal` zeroes it once the edge use passed its
/// loop check) or `SM_UNDEF_DOUBLE` (an edge use not in a loop). Only
/// [`SolidError::Unported`] propagates.
fn evaluate_binormal(k: &Kernel, brep: &mut Brep, eu: EdgeuseId, t: f64) -> Result<(Vec3, Vec3)> {
    let options = edgeuse_p3::BinormalOptions::default();
    if let Some(r) = ignored(edgeuse_p3::evaluate_binormal(
        k, brep, eu, t, false, &options,
    ))? {
        return Ok((r.binormal, r.face_normal));
    }
    let undef = Vec3::new(UNDEF_DOUBLE, UNDEF_DOUBLE, UNDEF_DOUBLE);
    let normal = if edgeuse::is_loop_edgeuse(brep, eu)? {
        Vec3::new(0.0, 0.0, 0.0)
    } else {
        undef
    };
    Ok((undef, normal))
}

/// The offset orientations of the faces at an edge use and its radial
/// (`m_dOrientations` as the edge-use constructors compute them), with the edge use
/// pair.
fn edgeuse_orientations(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    op: &'static str,
) -> Result<([EdgeuseId; 2], [f64; 2])> {
    let eu1 = edgeuse::radial(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without radial"))?;
    let e = edgeuse::edge(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without edge"))?;
    let t = edge::interval(brep, e)?.evaluate(0.5);
    let (bin_vec, mut faceuse_normal) = evaluate_binormal(k, brep, eu, t)?;
    let (bin_vec2, mut faceuse_normal2) = evaluate_binormal(k, brep, eu1, t)?;

    let faceuse_of = |eu: EdgeuseId| -> Result<_> {
        edgeuse::faceuse(brep, eu)?
            .ok_or_else(|| SolidError::invalid_input(op, "edge use without face use"))
    };
    if edgeuse::faceuse_orientation(brep, faceuse_of(eu)?)? == OrientType::Opposite {
        faceuse_normal = -faceuse_normal;
    }
    if edgeuse::faceuse_orientation(brep, faceuse_of(eu1)?)? == OrientType::Opposite {
        faceuse_normal2 = -faceuse_normal2;
    }

    let mut orientations = [1.0, 1.0];
    let dot1 = bin_vec2.dot(faceuse_normal);
    if dot1.abs() < EFF_ZERO_SQRT {
        // Surfaces are tangent at midpoint: can't fillet this.
        return Err(SolidError::blend_trace(
            op,
            TraceFailure::EdgeFacesTangent { dot: Some(dot1) },
        ));
    }
    if dot1 < 0.0 {
        orientations[0] = -1.0;
    }

    let dot2 = bin_vec.dot(faceuse_normal2);
    if dot2.abs() < EFF_ZERO_SQRT {
        // Tangent surfaces.
        return Err(SolidError::blend_trace(
            op,
            TraceFailure::EdgeFacesTangent { dot: Some(dot2) },
        ));
    }
    if dot2 < 0.0 {
        orientations[1] = -1.0;
    }
    Ok(([eu, eu1], orientations))
}

/// `sm_SectorSides(rpEdgeuses, dLength, rdSides)` (the fork's tangency-labs/smlib
/// `b7ec55b`, `fixes.fillet_knife_edge_rounds`): the side of each face of the sector
/// between `eus[0]` and its radial `eus[1]` on which the other face lies, at the middle
/// of the edge, `+1.0` when face `1 - i` lies on the side face `i`'s surface normal
/// points to, else `-1.0` (the sign of face `i`'s offset). Where the faces are tangent
/// at the edge and their binormals point the same way (a cusp) they part to second
/// order, face `j` at height `s^2/2 kj Nj` along the binormal, and face `1 - i` lies on
/// the side of face `i` given by `k(1-i) N(1-i).ni - ki Ni.ni`. `None` where upstream
/// returns a failure status: a smooth edge (tangent faces whose binormals point apart),
/// osculating faces (the parting below `SM_EFF_ZERO_SQRT` at the blend's size
/// `length`), a missing radial (`NER`) or a failing binormal or normal-section
/// evaluation (`SER`). Where the middle has no sector, [`sector_fades`] says whether the
/// round fades there.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without edge, face use or face surface
/// where upstream dereferences `NULL`; [`SolidError::Unported`] from the evaluations.
pub(super) fn sector_sides(
    k: &Kernel,
    brep: &mut Brep,
    eus: [Option<EdgeuseId>; 2],
    length: f64,
    op: &'static str,
) -> Result<Option<[f64; 2]>> {
    let [Some(eu0), Some(eu1)] = eus else {
        return Ok(None); // NER
    };
    let e = edgeuse::edge(brep, eu0)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without edge"))?;
    let param = edge::interval(brep, e)?.evaluate(0.5);
    Ok(match sides_at(k, brep, [eu0, eu1], param, length, op)? {
        SectorAt::Sides(sides) => Some(sides),
        SectorAt::None | SectorAt::Failed => None,
    })
}

/// Not upstream (#22694, #12047): where [`sector_sides`] finds no sector at the edge's
/// middle, whether the round fades to nothing there: the faces touch at the middle (their
/// normals agree) and meet at an angle at the eighths of the edge ([`FADE_SAMPLES`]), on one
/// side wherever they do. The point of the edge at its middle where it fades; `None` where
/// the edge is smooth or osculates along its length, changes side, or an evaluation fails, as
/// [`sector_sides`] refuses it.
///
/// # Errors
///
/// As [`sector_sides`]; those of evaluating the edge's curve.
pub(super) fn sector_fades(
    k: &Kernel,
    brep: &mut Brep,
    eus: [Option<EdgeuseId>; 2],
    length: f64,
    op: &'static str,
) -> Result<Option<Point3>> {
    let [Some(eu0), Some(eu1)] = eus else {
        return Ok(None);
    };
    let e = edgeuse::edge(brep, eu0)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without edge"))?;
    let interval = edge::interval(brep, e)?;
    let middle = interval.evaluate(0.5);
    if !matches!(
        sides_at(k, brep, [eu0, eu1], middle, length, op)?,
        SectorAt::None
    ) {
        return Ok(None);
    }
    let mut found: Option<[f64; 2]> = None;
    for t in FADE_SAMPLES {
        match sides_at(k, brep, [eu0, eu1], interval.evaluate(t), length, op)? {
            SectorAt::Sides(sides) => match found {
                Some(seen) if seen != sides => return Ok(None),
                _ => found = Some(sides),
            },
            SectorAt::Failed => return Ok(None),
            SectorAt::None => {}
        }
    }
    if found.is_none() {
        return Ok(None);
    }
    let Some(curve) = edge::curve(brep, e)? else {
        return Ok(None);
    };
    Ok(Some(curve.evaluate_point(k, middle)?))
}

/// Where [`sector_fades`] reads the sector away from the edge's middle: the eighths of the
/// edge's interval, its ends left out.
const FADE_SAMPLES: [f64; 6] = [0.125, 0.25, 0.375, 0.625, 0.75, 0.875];

/// The sector of [`sector_sides`] at one point of the edge.
enum SectorAt {
    /// Each face's side.
    Sides([f64; 2]),
    /// No sector: the faces continue each other there, or osculate.
    None,
    /// A missing radial or a failing evaluation (`NER`, `SER`).
    Failed,
}

/// [`sector_sides`] at edge parameter `param` of the edge uses `eus`.
fn sides_at(
    k: &Kernel,
    brep: &mut Brep,
    eus: [EdgeuseId; 2],
    param: f64,
    length: f64,
    op: &'static str,
) -> Result<SectorAt> {
    let [eu0, eu1] = eus;
    let Some((b0, n0, uv0, d0)) = sector_binormal(k, brep, eu0, param, op)? else {
        return Ok(SectorAt::Failed); // SER
    };
    let Some((b1, n1, uv1, d1)) = sector_binormal(k, brep, eu1, param, op)? else {
        return Ok(SectorAt::Failed); // SER
    };

    let first = [b1.dot(n0), b0.dot(n1)];
    if first[0].abs() >= EFF_ZERO_SQRT && first[1].abs() >= EFF_ZERO_SQRT {
        let side = |d: f64| if d < 0.0 { -1.0 } else { 1.0 };
        return Ok(SectorAt::Sides([side(first[0]), side(first[1])]));
    }
    if b0.dot(b1) <= 0.0 {
        return Ok(SectorAt::None); // smooth: the faces continue each other
    }

    // a cusp: each face's normal curvature along its binormal, into the face
    let Some((c0, s0)) = normal_section(k, brep, eu0, uv0, d0, b0, op)? else {
        return Ok(SectorAt::Failed); // SER
    };
    let Some((c1, s1)) = normal_section(k, brep, eu1, uv1, d1, b1, op)? else {
        return Ok(SectorAt::Failed); // SER
    };
    let parts = [
        c1 * s1.dot(n0) - c0 * s0.dot(n0),
        c0 * s0.dot(n1) - c1 * s1.dot(n1),
    ];
    let mut sides = [1.0, 1.0];
    for (side, part) in sides.iter_mut().zip(parts) {
        if part.abs() * length < EFF_ZERO_SQRT {
            return Ok(SectorAt::None); // the faces osculate: no sector to fillet
        }
        *side = if part < 0.0 { -1.0 } else { 1.0 };
    }
    Ok(SectorAt::Sides(sides))
}

/// [`sector_sides`]' `EvaluateBinormal(dParam, FALSE, ..)` of one edge use: the
/// binormal, the surface's normal (the face use normal, reversed for an
/// [`OrientType::Opposite`] face use), the surface parameters and their binormal
/// direction; `None` for a failing evaluation (`SER`).
fn sector_binormal(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    param: f64,
    op: &'static str,
) -> Result<Option<(Vec3, Vec3, Point2, Vec2)>> {
    let options = edgeuse_p3::BinormalOptions {
        want_uv_vector: true,
    };
    let Some(r) = ignored(edgeuse_p3::evaluate_binormal_uv(
        k, brep, eu, param, false, &options,
    ))?
    else {
        return Ok(None);
    };
    let mut normal = r.eval.face_normal;
    let faceuse = edgeuse::faceuse(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without face use"))?;
    if edgeuse::faceuse_orientation(brep, faceuse)? == OrientType::Opposite {
        normal = -normal; // the surface's normal
    }
    let uv_dir = r.uv_vector.unwrap_or(Vec2::new(0.0, 0.0));
    Ok(Some((r.eval.binormal, normal, r.eval.uv, uv_dir)))
}

/// [`sector_sides`]' `EvaluateNormalSection(uv, uvDir.x >= 0, uvDir.y >= 0, binormal,
/// ..)` on the surface of `eu`'s face: the normal curvature and the unit surface normal;
/// `None` for a failing evaluation (`SER`).
fn normal_section(
    k: &Kernel,
    brep: &Brep,
    eu: EdgeuseId,
    uv: Point2,
    uv_dir: Vec2,
    binormal: Vec3,
    op: &'static str,
) -> Result<Option<(f64, Vec3)>> {
    let f = edgeuse::face(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without face"))?;
    let surface = face::surface(brep, f)?
        .ok_or_else(|| SolidError::invalid_input(op, "face without surface"))?;
    Ok(ignored(edgeuse_p2::evaluate_inward_normal_section(
        k, surface, uv, uv_dir, binormal,
    ))?
    .map(|section| (section.curvature, section.normal)))
}

/// The face surface at an edge use as the base of an offset surface.
fn face_surface(brep: &Brep, eu: EdgeuseId, op: &'static str) -> Result<(Surface, SurfaceId)> {
    let f = edgeuse::face(brep, eu)?
        .ok_or_else(|| SolidError::invalid_input(op, "edge use without face"))?;
    let s = face::surface(brep, f)?
        .ok_or_else(|| SolidError::invalid_input(op, "face without surface"))?;
    // (the offset shares the face's surface, `m_pSurface(&rSurface)`: an exact copy,
    // owner kept, without the copy constructor's knot fix-up)
    Ok((s.clone_for_evaluation()?, SurfaceId::Face(f)))
}

/// `SmConstantRadiusFS(crContext, dThisApproxTol3d, dAngleTolerance,
/// dTangencyTolerance, dFilletRadius, pEdgeuse, pdOptSecondRadius)`: the offset
/// surfaces (offset by the radius, extension allowed) of the faces at `edgeuse` and its
/// radial, oriented by the binormals at the middle of the edge. The radius of rail 1
/// is `second_radius` when given. The constructor's fillet geometry is stored in
/// `pseudo` for solver `id` and receives copies of the offsets (`FinishConstruction`).
///
/// # Errors
///
/// `SM_ERR` when the surfaces are tangent at the middle of the edge (upstream signals
/// it and leaves the solver without edge uses or surfaces);
/// [`SolidError::InvalidInput`] for an edge use without radial, edge, face use or face
/// surface; those of [`OffsetSurface::new`]; [`SolidError::Unported`] from
/// `SmEdgeuse::EvaluateBinormal` (whose other failures are only signalled upstream and
/// end here as tangent surfaces); those of [`FilletSolver::new_in`] and
/// [`FilletSolver::finish_construction`].
#[allow(clippy::too_many_arguments)]
pub fn constant_radius_from_edgeuse(
    k: &Kernel,
    brep: &mut Brep,
    pseudo: &mut FilletBrep,
    id: FilletSolverId,
    approx_tol_3d: f64,
    ang_tol_rad: f64,
    tangency_tolerance: f64,
    fillet_radius: f64,
    edgeuse: EdgeuseId,
    second_radius: Option<f64>,
) -> Result<ConstantRadiusFs> {
    const OP: &str = OP_CR_CTOR;
    let solver = FilletSolver::new_in(
        k,
        pseudo,
        id,
        approx_tol_3d,
        ang_tol_rad,
        tangency_tolerance,
    )?;
    let mut radii = [fillet_radius, fillet_radius];
    if let Some(r) = second_radius {
        radii[1] = r;
    }

    // Create offset surfaces of appropriate radius in appropriate direction.
    let ([eu0, eu1], orientations) = if k.fixes.fillet_knife_edge_rounds {
        // (fork b7ec55b) offset each surface to the side of it the other face lies on
        // (sm_SectorSides), a cusp's faces too
        let radial = edgeuse::radial(brep, edgeuse)?;
        let [r0, r1] = radii;
        let length = if r0.abs() > r1.abs() {
            r0.abs()
        } else {
            r1.abs()
        }; // smos_Max
        let Some(sides) = sector_sides(k, brep, [Some(edgeuse), radial], length, OP)? else {
            // Smooth, or no sector: can't fillet this. A round fading to nothing where the
            // faces touch is named (not built yet, #22694).
            let cause = match sector_fades(k, brep, [Some(edgeuse), radial], length, OP)? {
                Some(at) => TraceFailure::RoundFades {
                    at: [at.x, at.y, at.z],
                },
                None => TraceFailure::EdgeFacesTangent { dot: None },
            };
            return Err(SolidError::blend_trace(OP, cause));
        };
        let eu1 = radial.ok_or_else(|| SolidError::invalid_input(OP, "edge use without radial"))?;
        ([edgeuse, eu1], sides)
    } else {
        edgeuse_orientations(k, brep, edgeuse, OP)?
    };
    let (s0, id0) = face_surface(brep, eu0, OP)?;
    let (s1, id1) = face_surface(brep, eu1, OP)?;
    let [r0, r1] = radii;
    let [o0, o1] = orientations;
    let mut off0 = OffsetSurface::new(k, r0 * o0, s0, id0, SS_UNKNOWN)?;
    let mut off1 = OffsetSurface::new(k, r1 * o1, s1, id1, SS_UNKNOWN)?;
    off0.set_allow_extension(true);
    off1.set_allow_extension(true);

    let cr = ConstantRadiusAssistedFs::from_solver_parts(
        solver,
        radii,
        [Some(off0), Some(off1)],
        orientations,
        [Some(eu0), Some(eu1)],
    );
    cr.solver.finish_construction(k, pseudo)?; // Take care of other things in the base class.
    Ok(cr)
}

impl ConstantRadiusAssistedFs {
    /// `SmConstantRadiusFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance, dOffsetRadiusSurface1, dOffsetRadiusSurface2, crSurface1,
    /// crSurface2, bOrientationSurface1, bOrientationSurface2)`: offset surfaces of the
    /// two surfaces (offset by radius times orientation, extension allowed); an
    /// orientation is `1.0`, or `-1.0` for `false`. No edge uses. The offsets take
    /// upstream's default `lSingularities`, `SM_SS_UNKNOWN`. The constructor's fillet
    /// geometry is stored in `pseudo` for solver `id` and receives copies of the
    /// offsets (`FinishConstruction`).
    ///
    /// # Errors
    ///
    /// Those of [`OffsetSurface::new`], [`FilletSolver::new_in`] and
    /// [`FilletSolver::finish_construction`].
    #[allow(clippy::too_many_arguments)]
    pub fn from_surfaces(
        k: &Kernel,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
        offset_radii: [f64; 2],
        surfaces: [(Surface, SurfaceId); 2],
        orientations: [bool; 2],
    ) -> Result<Self> {
        let solver = FilletSolver::new_in(
            k,
            pseudo,
            id,
            approx_tol_3d,
            ang_tol_rad,
            tangency_tolerance,
        )?;
        let o = orientations.map(|b| if b { 1.0 } else { -1.0 });
        let [(s0, id0), (s1, id1)] = surfaces;
        let [r0, r1] = offset_radii;
        let [o0, o1] = o;
        let mut off0 = OffsetSurface::new(k, r0 * o0, s0, id0, SS_UNKNOWN)?;
        let mut off1 = OffsetSurface::new(k, r1 * o1, s1, id1, SS_UNKNOWN)?;
        off0.set_allow_extension(true);
        off1.set_allow_extension(true);
        let cr = Self::from_solver_parts(
            solver,
            offset_radii,
            [Some(off0), Some(off1)],
            o,
            [None, None],
        );
        cr.solver.finish_construction(k, pseudo)?; // Take care of other things in the base class.
        Ok(cr)
    }

    /// `GetFilletRadius(lIndex)`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an index above 1.
    pub fn fillet_radius(&self, index: usize) -> Result<f64> {
        self.fillet_radii
            .get(index)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "radius index out of range"))
    }

    /// `SmConstantRadiusFS::OffsetRadiiCanChange`: never.
    #[must_use]
    pub const fn offset_radii_can_change(&self) -> bool {
        false
    }

    /// `SmConstantRadiusFS::GetJacobianSize`: 4.
    #[must_use]
    pub const fn jacobian_size(&self) -> usize {
        4
    }

    /// `SmConstantRadiusFS::GetSolverType`.
    #[must_use]
    pub const fn constant_radius_solver_type(&self) -> FilletSolverType {
        FilletSolverType::ConstRadius
    }

    /// `SmConstantRadiusFS::SetupOffsetValues`: sets both offset distances to radius
    /// times orientation and returns the rail 0 radius (`*pOffsetDist`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing offset surface.
    pub fn setup_offset_values(&mut self, _tsect_pnt: &TsectPnt) -> Result<f64> {
        // get offset distance
        let offset_dist = self.fillet_radius(0)?;

        // set offset surface offset distance - Orientation is +/- 1
        self.set_offset_by_radius(0)?;
        self.set_offset_by_radius(1)?;
        Ok(offset_dist)
    }

    /// Not upstream (#15906): the offset distances
    /// [`ConstantRadiusAssistedFs::setup_offset_values`] gives the two surfaces, each rail's
    /// fillet radius times its orientation. They are the solver's fixed data, unlike the
    /// offset surfaces' distances, which `SetSurfacesToZeroOffset` and the offset setups
    /// overwrite.
    ///
    /// # Errors
    ///
    /// Those of [`ConstantRadiusAssistedFs::fillet_radius`].
    pub fn oriented_offsets(&self) -> Result<[f64; 2]> {
        let [o0, o1] = self.solver.orientations;
        Ok([self.fillet_radius(0)? * o0, self.fillet_radius(1)? * o1])
    }

    /// `GetSurface(i)->SetOffsetDistance(m_dFilletRadii[i]*m_dOrientations[i])`.
    pub(crate) fn set_offset_by_radius(&mut self, rail: usize) -> Result<()> {
        let o = self
            .solver
            .orientations
            .get(rail)
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "rail index out of range"))?;
        let d = self.fillet_radius(rail)? * o;
        let s = self
            .solver
            .surfaces
            .get_mut(rail)
            .and_then(Option::as_mut)
            .map(|slot| &mut slot.surface)
            .ok_or_else(|| SolidError::invalid_input(OP, "no offset surface for the rail"))?;
        s.set_offset_distance(d);
        Ok(())
    }

    /// `SmConstantRadiusFS::LoadJacobian`: with `crX = [.. u1 v1 u2 v2 ..]` and `F`,
    /// `G` the points of the two offset surfaces, sets `rF[ne..ne+3] = F - G` and the
    /// Jacobian rows `ne..ne+3` (`[dF/du dF/dv -dG/du -dG/dv]` in the UV columns),
    /// advancing `num_equations` by 3 and `num_parameters` by 2 per surface whose UV
    /// point is not already in `crX` (one of `surfaces` with the same base, at its
    /// offset in `surf_offsets`); a `NULL` entry of `surfaces` receives the offset
    /// picked for its rail. The offset distances are reset to radius times orientation
    /// first. Returns `rbFoundAnswer`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero first derivative of either offset surface; those of the
    /// evaluations;
    /// [`SolidError::InvalidInput`] for an out-of-range index (upstream reads or writes
    /// out of bounds) or a missing surface.
    pub fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        rail_index: usize,
        surfaces: JacobianSurfaces,
        surf_offsets: &mut [usize; 2],
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        constant_radius_load_jacobian(
            self,
            k,
            num_equations,
            num_parameters,
            rail_index,
            surfaces,
            surf_offsets,
            x,
            f,
            jacobian,
        )
    }
}

/// Constant-radius Jacobian evaluated against the context's actual offset objects.
#[allow(clippy::too_many_arguments)]
pub(crate) fn constant_radius_load_jacobian<S: super::p2::ConstantRadiusOps + ?Sized>(
    solver: &mut S,
    k: &Kernel,
    num_equations: &mut usize,
    num_parameters: &mut usize,
    rail_index: usize,
    surfaces: JacobianSurfaces,
    surf_offsets: &mut [usize; 2],
    x: &[f64],
    f: &mut [f64],
    jacobian: Option<&mut Matrix>,
) -> Result<bool> {
    const OP: &str = OP_CR_JAC;
    // init output
    let mut found = false;
    let [surface1, surface2] = surfaces;

    // Always need to set the offset surface offset distances prior to solving
    solver.set_offset_by_radius(0)?;
    solver.set_offset_by_radius(1)?;

    let base0 = solver.offset_surface(0)?.base_id;
    let base1 = solver.offset_surface(1)?.base_id;

    // get lSurf1Off index into crX array for lSurf1 parameters
    let mut surf1_off = *num_parameters;
    *num_parameters = add(*num_parameters, 2, OP)?;
    if rail_index == 0 && surface1 == Some(base0) {
        surf1_off = surf_offsets[0];
        *num_parameters = sub(*num_parameters, 2, OP)?;
    } else if rail_index == 1 && surface2 == Some(base0) {
        surf1_off = surf_offsets[1];
        *num_parameters = sub(*num_parameters, 2, OP)?;
    }

    // get offsetSurface1 F Point values for given crX values
    let uv = uv_at(x, surf1_off, OP)?;
    let (p_f, du_f, dv_f) = offset_evaluate_1st(k, solver.offset_surface_mut(0)?, uv)?;

    // get lSurf2Off index into crX array for lSurf2 parameters
    let mut surf2_off = *num_parameters;
    *num_parameters = add(*num_parameters, 2, OP)?;
    if rail_index == 1 && surface1 == Some(base1) {
        surf2_off = surf_offsets[0];
        *num_parameters = sub(*num_parameters, 2, OP)?;
    }
    if rail_index == 0 && surface2 == Some(base1) {
        surf2_off = surf_offsets[1];
        *num_parameters = sub(*num_parameters, 2, OP)?;
    }

    // set rlSurfffset as needed
    if rail_index == 0 && surface1.is_none() {
        surf_offsets[0] = surf1_off;
    }
    if rail_index == 0 && surface2.is_none() {
        surf_offsets[1] = surf2_off;
    }
    if rail_index == 1 && surface1.is_none() {
        surf_offsets[1] = surf1_off;
    }
    if rail_index == 1 && surface2.is_none() {
        surf_offsets[0] = surf2_off;
    }

    // get offsetSurface2 G Point values for given crX values
    let uv2 = uv_at(x, surf2_off, OP)?;
    let (p_g, du_g, dv_g) = offset_evaluate_1st(k, solver.offset_surface_mut(1)?, uv2)?;

    // check surface tangent magnitudes
    // failure: zero length tangents
    if du_f.length_squared() < EFF_ZERO_SQ
        || dv_f.length_squared() < EFF_ZERO_SQ
        || du_g.length_squared() < EFF_ZERO_SQ
        || dv_g.length_squared() < EFF_ZERO_SQ
    {
        return Err(SolidError::blend_trace(
            OP,
            TraceFailure::BaseDerivativeZero,
        ));
    }

    // set sDiff1 = distance between offset points
    let diff1 = p_f - p_g;

    if let Some(j) = jacobian {
        let s1 = add(surf1_off, 1, OP)?;
        let s2 = add(surf2_off, 1, OP)?;
        let mut i = *num_equations;
        for (a, b, c, d) in [
            (du_f.x, dv_f.x, du_g.x, dv_g.x),
            (du_f.y, dv_f.y, du_g.y, dv_g.y),
            (du_f.z, dv_f.z, du_g.z, dv_g.z),
        ] {
            set_j(j, i, surf1_off, a, OP)?;
            set_j(j, i, s1, b, OP)?;
            set_j(j, i, surf2_off, -c, OP)?;
            set_j(j, i, s2, -d, OP)?;
            i = add(i, 1, OP)?; // Move to next equation
        }
    }

    // Compute function values
    for v in [diff1.x, diff1.y, diff1.z] {
        set_f(f, *num_equations, v, OP)?;
        *num_equations = add(*num_equations, 1, OP)?;
    }

    // See if we have converged
    let scaled_tol = solver.constant_radius().solver.conversion_tol * (1.0 + p_f.max_dimension());
    if diff1.x.abs() < scaled_tol && diff1.y.abs() < scaled_tol && diff1.z.abs() < scaled_tol {
        found = true;
    }

    Ok(found)
}

// ---- SmSurfaceSurfaceFS -------------------------------------------------------------------

/// The rolling-ball fillet solver between two surfaces that need not share an edge
/// (`SmSurfaceSurfaceFS`): a constant-radius solver with start guesses on both
/// surfaces and a trimming type.
#[derive(Debug, Clone)]
pub struct SurfaceSurfaceFs {
    /// The `SmConstantRadiusFS` base.
    pub base: ConstantRadiusFs,
    /// `m_vUVGuesses`: where to start rolling the ball on each surface.
    pub uv_guesses: [Point2; 2],
    /// `m_eTrimType`: how to trim the fillet surface.
    pub trim_type: BoundaryTrimmingType,
}

impl SurfaceSurfaceFs {
    /// `SmSurfaceSurfaceFS::GetType`.
    pub const TYPE: i64 = SURFACE_SURFACE_FS_TYPE;

    /// `SetFilletTrimType`.
    pub fn set_fillet_trim_type(&mut self, trim_type: BoundaryTrimmingType) {
        self.trim_type = trim_type;
    }

    /// `SmSurfaceSurfaceFS::GetSolverType`.
    #[must_use]
    pub const fn solver_type(&self) -> FilletSolverType {
        FilletSolverType::SurfSurf
    }

    /// `SmSurfaceSurfaceFS_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmSurfaceSurfaceFS_TYPE"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmSurfaceSurfaceFS_TYPE"
    }

    /// `SmSurfaceSurfaceFS::SetupOffsetExtension`: grows `domain` by the extension
    /// factor times its size at each corner (no growth in a periodic direction), only
    /// in `u` (`v`) at a corner that is singular in `u` (otherwise). Upstream's method
    /// is `void` and `IsPeriodic` / `IsSingularity` return an `SmBoolean`: a failing
    /// test reads as `TRUE` (singular in no known direction: the `v` branch), as in the
    /// base `SmFilletSolver::SetupOffsetExtension`.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] from `IsPeriodic` or `IsSingularity` (other failures
    /// read as `TRUE`).
    pub fn setup_offset_extension(
        &self,
        k: &Kernel,
        surf: &Surface,
        domain: &mut Extent2d,
    ) -> Result<()> {
        // get length of extensions
        let mut size: Vec2 = self.base.solver.surface_extension_factor * domain.size();

        // Do not extend if periodic.
        let periodic_extension_factor = 0.0;

        if boolean_status(surf.is_periodic(k, domain, SurfParamType::U))? {
            size.x *= periodic_extension_factor;
        }
        if boolean_status(surf.is_periodic(k, domain, SurfParamType::V))? {
            size.y *= periodic_extension_factor;
        }

        // process the min domain boundaries
        let sing = singularity_status(surf.is_singularity(k, domain.min(), EFF_ZERO, false))?;
        if !sing.singular {
            // when surface is not singular - extend the min domain boundary
            domain.add_point(domain.min() - size);
        } else if sing.direction == SurfParamType::U {
            // singular in U direction only extend the u direction
            let mut new_min = domain.min();
            new_min.x -= size.x;
            domain.add_point(new_min);
        } else {
            // eSingDir == SM_SP_V
            // singular in V direction only extend the v direction
            let mut new_min = domain.min();
            new_min.y -= size.y;
            domain.add_point(new_min);
        }

        // process the max domain boundaries
        let sing = singularity_status(surf.is_singularity(k, domain.max(), EFF_ZERO, false))?;
        if !sing.singular {
            // when surface is not singular - extend the max domain boundary
            domain.add_point(domain.max() + size);
        } else if sing.direction == SurfParamType::U {
            // singular in U direction only extend the u direction
            let mut new_max = domain.max();
            new_max.x += size.x;
            domain.add_point(new_max);
        } else {
            // eSingDir == SM_SP_V
            // singular in V direction only extend the v direction
            let mut new_max = domain.max();
            new_max.y += size.y;
            domain.add_point(new_max);
        }
        Ok(())
    }
}

// ---- SmConstantDistanceFS -----------------------------------------------------------------

/// The constant-distance fillet/chamfer solver (`SmConstantDistanceFS`): a fixed
/// chord between rails, or a fixed common setback on the two tangent planes.
#[derive(Debug, Clone)]
pub struct ConstantDistanceFs {
    /// The `SmFilletSolver` base.
    pub solver: FilletSolver,
    /// `m_dDistance`: the distance between corresponding rail points.
    pub distance: f64,
}

/// The equal setback's rolling radius and its derivative with respect to the dot
/// of the inward unit normals. Their angle is the supplement of the tangent
/// planes' wedge, so r/d = tan(wedge/2) = |n0+n1| / |n0-n1|.
pub(crate) fn equal_setback_radius(setback: f64, [n0, n1]: [Vec3; 2]) -> Result<(f64, f64)> {
    let sum_sq = (n0 + n1).length_squared();
    let diff_sq = (n0 - n1).length_squared();
    let radius = setback * (sum_sq / diff_sq).sqrt();
    let derivative = 4.0 * radius / (sum_sq * diff_sq);
    if !radius.is_finite() || radius <= 0.0 || !derivative.is_finite() {
        return Err(SolidError::blend_trace(
            OP_CD_JAC,
            TraceFailure::EdgeFacesTangent {
                dot: Some(n0.dot(n1)),
            },
        ));
    }
    Ok((radius, derivative))
}

/// The outputs of [`ConstantDistanceFs::load_initial_values`] besides the arrays it
/// updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DistanceInitialValues {
    /// `rpSurface2`: the rail whose offset surface is the second surface; `None` when
    /// it is not set (`rbDoSurf2Calcs` is `0`).
    pub surface2_rail: Option<usize>,
    /// `rlSurface2Index` after the call.
    pub surface2_index: usize,
}

/// `crSurface1` of [`ConstantDistanceFs::load_initial_values`]: which offset surface
/// the guess is on. Upstream's callers pass the solver's own rail surface
/// (`*GetSurface(lRailIndex)`), so what the call does to it (a base extension made by
/// its evaluation, which grows its natural UV domain) stays on the solver, and when it
/// is the other rail's surface it is `rpSurface2` itself.
#[derive(Debug)]
pub enum InitialSurface<'a> {
    /// The solver's own offset surface of a rail (`GetSurface(i)`).
    Rail(usize),
    /// Another offset surface.
    Other(&'a mut OffsetSurface),
}

/// The offset surface `surface1` denotes.
fn initial_surface<'b>(
    solver: &'b mut FilletSolver,
    surface1: &'b mut InitialSurface<'_>,
) -> Result<&'b mut OffsetSurface> {
    match surface1 {
        InitialSurface::Rail(i) => solver.rail_mut(*i),
        InitialSurface::Other(s) => Ok(&mut **s),
    }
}

impl ConstantDistanceFs {
    /// `SmConstantDistanceFS::GetType`.
    pub const TYPE: i64 = CONSTANT_DISTANCE_FS_TYPE;

    /// `CanMakeAnalytic`: always (the radius could change, but might not).
    #[must_use]
    pub const fn can_make_analytic(&self) -> bool {
        true
    }

    /// `GetDistance`.
    #[must_use]
    pub const fn distance(&self) -> f64 {
        self.distance
    }

    /// `SmConstantDistanceFS::GetJacobianSize`: 5.
    #[must_use]
    pub const fn jacobian_size(&self) -> usize {
        5
    }

    /// `SmConstantDistanceFS::GetSolverType`.
    #[must_use]
    pub const fn solver_type(&self) -> FilletSolverType {
        FilletSolverType::ConstDist
    }

    /// `SmConstantDistanceFS_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmConstantDistanceFS_TYPE"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmConstantDistanceFS_TYPE"
    }

    /// `SmConstantDistanceFS::IsKindOf`: its own type or a type a fillet solver is.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == Self::TYPE || FilletSolver::is_kind_of(t)
    }

    /// `SmConstantDistanceFS::SetupOffsetValues`: the fillet radius stored in the
    /// intersection point (`m_adUserDoubles[0]`) becomes both offset distances (times
    /// the orientations); returns it (`*pOffsetDist`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing offset surface.
    pub fn setup_offset_values(&mut self, tsect_pnt: &TsectPnt) -> Result<f64> {
        // get fillet radius at this point
        let radius = tsect_pnt
            .user_doubles
            .first()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP, "no user doubles"))?;

        // Not upstream (T-7073): two different station offsets are the radius times the
        // multiples the solve that found the point stamped on it
        if let Some(weights) = self.solver.station_weights_of(tsect_pnt) {
            self.solver.station_weights = weights;
        }
        // save fillet radius and set OffsetSurface Offset distances
        self.solver.set_offsets(radius)?;
        Ok(radius)
    }

    /// `SmConstantDistanceFS::LoadJacobian`: with `crX = [.. u1 v1 u2 v2 R ..]`, `F`,
    /// `G` the base surface points, `nF`, `nG` their oriented unit normals and `L` the
    /// distance, sets `rF[ne..ne+4] = [F - G + R (nF - nG), (F-G).(F-G) - L^2]` and the
    /// Jacobian rows `ne..ne+4` (UV columns and the radius column
    /// `max(uv offsets) + 2`), advancing `num_equations` by 4 and `num_parameters` by 2
    /// per surface whose UV point is not already in `crX` (one of `surfaces` with the
    /// same base, at its offset in `surf_offsets`, which are only read) and by 1 for
    /// the radius. Both offset distances become `R` (times the orientations) unless the
    /// rail points are more than `10 L` apart. Returns `rbFoundAnswer`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero first derivative or normal of either base surface or rail
    /// points more than `10 L` apart; `SM_ERR_INVALID_INPUT` from `Unitize`; those of
    /// the evaluations; [`SolidError::InvalidInput`] for an out-of-range index
    /// (upstream reads or writes out of bounds) or a missing surface.
    pub fn load_jacobian(
        &mut self,
        k: &Kernel,
        num_equations: &mut usize,
        num_parameters: &mut usize,
        rail_index: usize,
        surfaces: JacobianSurfaces,
        surf_offsets: [usize; 2],
        x: &[f64],
        f: &mut [f64],
        jacobian: Option<&mut Matrix>,
    ) -> Result<bool> {
        const OP: &str = OP_CD_JAC;
        // init output
        let mut found = false;
        let [surface1, surface2] = surfaces;
        let base0 = self.solver.rail(0)?.base_id;
        let base1 = self.solver.rail(1)?.base_id;

        // get lSurf1Off index into crX array for lSurf1 parameters
        let mut surf1_off = *num_parameters;
        if rail_index == 0 && surface1 == Some(base0) {
            surf1_off = surf_offsets[0];
        } else if rail_index == 1 && surface2 == Some(base0) {
            surf1_off = surf_offsets[1];
        } else {
            *num_parameters = add(*num_parameters, 2, OP)?;
        }

        // get lSurf2Off index into crX array for lSurf2 parameters
        let mut surf2_off = *num_parameters;
        if rail_index == 1 && surface1 == Some(base1) {
            surf2_off = surf_offsets[0];
        } else if rail_index == 0 && surface2 == Some(base1) {
            surf2_off = surf_offsets[1];
        } else {
            *num_parameters = add(*num_parameters, 2, OP)?;
        }

        // get baseSurface1 F point values for given crX values
        let uv = uv_at(x, surf1_off, OP)?;
        self.solver.rail_mut(0)?.set_offset_distance(0.0);
        let [p_f, du_f, dv_f, duv_f, duu_f, dvv_f] =
            offset_evaluate_2nd(k, self.solver.rail_mut(0)?, uv)?;

        // get baseSurface2 G point values for given crX values
        let uv2 = uv_at(x, surf2_off, OP)?;
        self.solver.rail_mut(1)?.set_offset_distance(0.0);
        let [p_g, du_g, dv_g, duv_g, duu_g, dvv_g] =
            offset_evaluate_2nd(k, self.solver.rail_mut(1)?, uv2)?;

        // get current radius value
        let radius = x_at(x, *num_parameters, OP)?;
        *num_parameters = add(*num_parameters, 1, OP)?;

        // failure: zero length tangents
        if du_f.length_squared() < EFF_ZERO_SQ
            || dv_f.length_squared() < EFF_ZERO_SQ
            || du_g.length_squared() < EFF_ZERO_SQ
            || dv_g.length_squared() < EFF_ZERO_SQ
        {
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::BaseDerivativeZero,
            ));
        }

        // get baseSurface SurfaceNormals at current solution points
        let mut n_f = du_f.cross(dv_f); // Normal on base surface #1
        let mut n_g = du_g.cross(dv_g); // Normal on base surface #2

        // failure: zero length SurfaceNormal
        if n_f.length_squared() < EFF_ZERO_SQ || n_g.length_squared() < EFF_ZERO_SQ {
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::BaseNormalZero { side: None },
            ));
        }

        // get derivatives of SurfaceNormals
        let n_f_du = du_f.derivative_of_cross_product(dv_f, duu_f, duv_f);
        let n_f_dv = du_f.derivative_of_cross_product(dv_f, duv_f, dvv_f);
        let n_g_du = du_g.derivative_of_cross_product(dv_g, duu_g, duv_g);
        let n_g_dv = du_g.derivative_of_cross_product(dv_g, duv_g, dvv_g);

        // normalize SurfaceNormal derivatives
        let o0 = self.solver.orientation(0)?;
        let o1 = self.solver.orientation(1)?;
        let unit_n_f_du = o0 * n_f.unitized_derivative(n_f_du);
        let unit_n_f_dv = o0 * n_f.unitized_derivative(n_f_dv);
        let unit_n_g_du = o1 * n_g.unitized_derivative(n_g_du);
        let unit_n_g_dv = o1 * n_g.unitized_derivative(n_g_dv);

        // orient and normalize SurfaceNormal vectors
        n_f = (n_f * o0).unitize()?;
        n_g = (n_g * o1).unitize()?;

        // set sDiff1 = vector between current rail points (desire sDiff1.Length == m_dDistance
        let diff1 = p_f - p_g;

        // Not upstream (T-7073): two different offsets held at every station. The radius is the
        // one that stays positive, and each rail's offset is `w(p)` times it, `p = nF . nG`; the
        // weights and their derivatives enter the centre's rows (`(1, 0)` otherwise).
        let unequal = self.solver.station_size().filter(|size| !size.one_offset());
        let tangent = |_| {
            SolidError::blend_trace(
                OP_CD_JAC,
                TraceFailure::EdgeFacesTangent {
                    dot: Some(n_f.dot(n_g)),
                },
            )
        };
        let scaled = match unequal {
            Some(size) => Some((size, size.scale(n_f.dot(n_g)).map_err(tangent)?)),
            None => None,
        };
        let ([w0, w1], [dw0, dw1]) = scaled
            .as_ref()
            .map_or(([1.0; 2], [0.0; 2]), |(_, s)| (s.weights, s.d_weights));

        // set sDiff2 = vector between points on the fillet center curve (desire sDiff2.Length == 0.0)
        let diff2 = diff1 + radius * (w0 * n_f - w1 * n_g);

        // what the radius misses its value by, times `per`, is the last equation
        let (value, per, row, diverged) = if let Some((size, scale)) = scaled {
            let target = scale.radius;
            // For a distance and an angle the radius is `c / D(p)`, `c = d cos theta`, and `D`
            // nears 0 where the wedge leaves the angle little room: there `r - c / D` is far from
            // linear in the feet and Newton leaves the section. `D r - c`, the same root, is not:
            // its derivative is `D dr + r D' dp`, `D' = -D (dr/dp) / (c / D)`.
            let (per, dr_dp) = match size {
                StationSize::Setbacks(_) => (1.0, scale.d_radius),
                StationSize::Angle(held) => (
                    held.distance * crate::math::det::cos(held.angle) / target,
                    scale.d_radius * radius / target,
                ),
            };
            let widest = match size {
                StationSize::Setbacks([a, b]) => a.max(b),
                // the chord is no longer than the two offsets' lengths together
                StationSize::Angle(held) => held.distance.max(target * (w0.abs() + w1.abs())),
            };
            (
                radius - target,
                per,
                (
                    -per * dr_dp * n_g.dot(unit_n_f_du),
                    -per * dr_dp * n_g.dot(unit_n_f_dv),
                    -per * dr_dp * n_f.dot(unit_n_g_du),
                    -per * dr_dp * n_f.dot(unit_n_g_dv),
                    per,
                ),
                diff1.length() > 20.0 * widest,
            )
        } else if let Some(setback) = self.solver.station_setback() {
            let (target, dr_dp) = equal_setback_radius(setback, [n_f, n_g])?;
            (
                radius - target,
                1.0,
                (
                    -dr_dp * n_g.dot(unit_n_f_du),
                    -dr_dp * n_g.dot(unit_n_f_dv),
                    -dr_dp * n_f.dot(unit_n_g_du),
                    -dr_dp * n_f.dot(unit_n_g_dv),
                    1.0,
                ),
                diff1.length() > 20.0 * setback,
            )
        } else {
            let value = diff1.dot(diff1) - self.distance * self.distance;
            (
                value,
                1.0,
                (
                    2.0 * diff1.dot(du_f),
                    2.0 * diff1.dot(dv_f),
                    -2.0 * diff1.dot(du_g),
                    -2.0 * diff1.dot(dv_g),
                    0.0,
                ),
                value.abs().sqrt() > 10.0 * self.distance,
            )
        };

        if let Some(j) = jacobian {
            let mut i = *num_equations;
            let last_column = add(surf2_off.max(surf1_off), 2, OP)?;
            let s1 = add(surf1_off, 1, OP)?;
            let s2 = add(surf2_off, 1, OP)?;

            // the centre's columns: with the offsets `w(p) R`, moving a foot also turns the
            // weights through `p` (`dw = 0` for equal offsets, upstream's rows)
            let turn = radius * dw0 * n_f - radius * dw1 * n_g;
            let c_uf = du_f + radius * w0 * unit_n_f_du + turn * n_g.dot(unit_n_f_du);
            let c_vf = dv_f + radius * w0 * unit_n_f_dv + turn * n_g.dot(unit_n_f_dv);
            let c_ug = -du_g - radius * w1 * unit_n_g_du + turn * n_f.dot(unit_n_g_du);
            let c_vg = -dv_g - radius * w1 * unit_n_g_dv + turn * n_f.dot(unit_n_g_dv);
            let c_r = w0 * n_f - w1 * n_g;
            // the first offset point `F + w0 R nF`, beyond its motion at a fixed offset
            self.solver.station_rates = unequal
                .filter(|size| matches!(size, StationSize::Angle(_)))
                .map(|_| {
                    let turned = |dp: f64| radius * dw0 * dp * n_f;
                    [
                        (surf1_off, turned(n_g.dot(unit_n_f_du))),
                        (s1, turned(n_g.dot(unit_n_f_dv))),
                        (surf2_off, turned(n_f.dot(unit_n_g_du))),
                        (s2, turned(n_f.dot(unit_n_g_dv))),
                        (last_column, w0 * n_f),
                    ]
                });
            for (a, b, c, d, e) in [
                (c_uf.x, c_vf.x, c_ug.x, c_vg.x, c_r.x),
                (c_uf.y, c_vf.y, c_ug.y, c_vg.y, c_r.y),
                (c_uf.z, c_vf.z, c_ug.z, c_vg.z, c_r.z),
                row,
            ] {
                set_j(j, i, surf1_off, a, OP)?;
                set_j(j, i, s1, b, OP)?;
                set_j(j, i, surf2_off, c, OP)?;
                set_j(j, i, s2, d, OP)?;
                set_j(j, i, last_column, e, OP)?;
                i = add(i, 1, OP)?; // Move to next equation
            }
        }

        // Compute function values - distance vector between offset points on fillet center curve
        //                           distance between points on rail curves
        for v in [diff2.x, diff2.y, diff2.z, per * value] {
            set_f(f, *num_equations, v, OP)?;
            *num_equations = add(*num_equations, 1, OP)?;
        }

        // failure: railPoints more than 10*m_Distance apart
        if diverged {
            // No convergance just skip out of here
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::RailPointsDiverged {
                    gap: diff1.length(),
                    distance: self.distance,
                },
            ));
        }

        // set offset surface distances = current radius solution
        self.solver.station_weights = [w0, w1];
        self.solver.set_offsets(radius)?;

        // See if we have converged
        let scaled_tol = self.solver.conversion_tol * (1.0 + p_f.max_dimension());
        if diff2.x.abs() < scaled_tol
            && diff2.y.abs() < scaled_tol
            && diff2.z.abs() < scaled_tol
            && value.abs() < scaled_tol
        {
            found = true;
        }

        Ok(found)
    }

    /// `SmConstantDistanceFS::LoadInitialValues`. With `do_surf2_calcs`: the point of
    /// `surface1` at the guess `rGuessT[surface1_index..+2]` is carried to the other
    /// rail's offset surface (through the other edge use's UV trim curve when it has
    /// one on that surface, else by a global point solve); that surface's base domain
    /// extended by the extension factor becomes two new intervals at
    /// `rIntervals[len(rGuessT)..]`, two `false` periodicities and the new UV guess are
    /// appended, and `surface2_index` becomes the old guess count. Then always:
    /// the radius is nonnegative, bounded above by `10 L` for a chord and free to
    /// take any finite value for equal setbacks. A `false` periodicity is appended
    /// and the initial radius (`L sqrt(2) / 2`, or the local station offset from the
    /// base normals at `(uv0, uv1)` when station-wise setbacks are active) sets both
    /// offsets (with orientations).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when a point solve finds no single solution; those of the evaluations
    /// and solves;
    /// [`SolidError::InvalidInput`] for an out-of-range index (upstream reads or writes
    /// out of bounds), a rail index above 1, a missing surface, or edge uses without
    /// `brep`.
    pub fn load_initial_values(
        &mut self,
        k: &Kernel,
        brep: Option<&Brep>,
        do_surf2_calcs: bool,
        rail_index: usize,
        mut surface1: InitialSurface<'_>,
        surface1_index: usize,
        surface2_index: usize,
        intervals: &mut ExtentNd,
        periodicities: &mut Vec<bool>,
        guess_t: &mut Vec<f64>,
    ) -> Result<DistanceInitialValues> {
        const OP: &str = OP_CD_INIT;
        let mut surface2_rail = None;
        let mut surface2_index = surface2_index;
        if do_surf2_calcs {
            // Now find the UV guess on the other Rail's surface
            let uv = uv_at(guess_t, surface1_index, OP)?;
            let pnt =
                offset_evaluate_point(k, initial_surface(&mut self.solver, &mut surface1)?, uv)?;

            if rail_index > 1 {
                return Err(SolidError::invalid_input(OP, "rail index out of range"));
            }
            let other_rail = 1 - rail_index;
            surface2_rail = Some(other_rail);
            let uv2 = self.surface2_guess(k, brep, other_rail, &mut surface1, uv, pnt)?;

            let other_base = self.solver.rail(other_rail)?.base_surface();
            let domain = other_base.natural_uv_domain_with_nurb(k)?;
            // fork WR-609: and the trace's reach (0 without `fillet_trace_reaches_rails`)
            let size: Vec2 = self.solver.domain_extension(k, Some(other_base), &domain)?;

            let n = guess_t.len();
            *interval_mut(intervals, n, OP)? =
                Extent1d::from_min_max(domain.min().x - size.x, domain.max().x + size.x);
            *interval_mut(intervals, add(n, 1, OP)?, OP)? =
                Extent1d::from_min_max(domain.min().y - size.y, domain.max().y + size.y);

            periodicities.push(false);
            periodicities.push(false);

            surface2_index = n;

            guess_t.push(uv2.x);
            guess_t.push(uv2.y);
        }

        // For equal setbacks the radius is d cot(phi / 2), unbounded as the
        // normal separation phi decreases to zero. Where a rail sits on the inner
        // side of an analytic cylinder or sphere of radius R, no regular rolling
        // ball can have offset >= R (at R the offset collapses onto the axis/centre
        // and past R it inverts onto a spurious branch). Keeping the Newton domain
        // and seed strictly inside R prevents the solver from jumping across the
        // inversion singularity onto a folded r > R root (SolidCraft #44030).
        let mut approx_radius = self.distance * 2.0_f64.sqrt() / 2.0;
        let mut max_radius: Option<f64> = None;
        if let Some(size) = self.solver.station_size() {
            let uv0_idx = if rail_index == 0 {
                surface1_index
            } else {
                surface2_index
            };
            let uv1_idx = if rail_index == 0 {
                surface2_index
            } else {
                surface1_index
            };
            if let (Ok(uv0), Ok(uv1)) = (uv_at(guess_t, uv0_idx, OP), uv_at(guess_t, uv1_idx, OP)) {
                let mut inward = [Vec3::ZERO; 2];
                let mut ok = true;
                for (rail, (n_slot, uv)) in inward.iter_mut().zip([uv0, uv1]).enumerate() {
                    let orient = self.solver.orientation(rail)?;
                    let surf = &mut self.solver.rail_mut(rail)?.surface;
                    match surf.evaluate_normal_extending(k, uv, Side::Left, Side::Left) {
                        Ok(n) => *n_slot = orient * n,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    let p = inward[0].dot(inward[1]);
                    if let Ok(scale) = size.scale(p) {
                        approx_radius = scale.radius;
                        self.solver.station_weights = scale.weights;
                    }
                }
            }
            for rail in 0..2 {
                // Only rails whose offset equals `radius` identically (weight 1 for all p:
                // both rails for equal setbacks, and `radius_support()` for unequal/angle)
                // impose a p-independent upper bound `radius < R` on the Newton unknown.
                if !size.one_offset() && rail != size.radius_support() {
                    continue;
                }
                let orient = self.solver.orientation(rail)?;
                let base = self.solver.rail(rail)?.base_surface();
                let Some(support) = crate::surface::implicit::AnalyticSupport::of(base) else {
                    continue;
                };
                let Ok(dom) = base.natural_uv_domain_with_nurb(k) else {
                    continue;
                };
                let mid = dom.evaluate(0.5, 0.5);
                let (Ok(p_mid), Ok(n_mid)) = (
                    base.evaluate_point(k, mid),
                    base.evaluate_normal(k, mid, Side::Left, Side::Left),
                ) else {
                    continue;
                };
                let n_in = orient * n_mid;
                let enclosing = match support {
                    crate::surface::implicit::AnalyticSupport::Cylinder { placement, radius }
                        if radius.is_finite() && radius > 0.0 =>
                    {
                        placement.z_axis().unitize().ok().and_then(|axis| {
                            let d = p_mid - placement.origin();
                            let radial = d - axis * d.dot(axis);
                            (radial.dot(n_in) < 0.0).then_some(radius)
                        })
                    }
                    crate::surface::implicit::AnalyticSupport::Sphere { placement, radius }
                        if radius.is_finite() && radius > 0.0 =>
                    {
                        let d = p_mid - placement.origin();
                        (d.dot(n_in) < 0.0).then_some(radius)
                    }
                    _ => None,
                };
                if let Some(r_cap) = enclosing {
                    max_radius = Some(max_radius.map_or(r_cap, |prev| prev.min(r_cap)));
                }
            }
        }
        // On the inner side of an enclosing cylinder or sphere of radius R, the offset
        // surface radius is R - r: every regular rolling ball lies strictly in [0, R),
        // while r = R collapses onto the axis/centre and r > R inverts onto a spurious
        // branch. Stepping one ULP below positive finite R via `from_bits(R.to_bits() - 1)`
        // (exact IEEE-754 `next_down`, MSRV 1.85) keeps every representable root r < R
        // reachable while preventing Newton clamping from entering the inverted branch
        // r >= R. When the planar edge-wedge seed already overshoots `upper` (at or past
        // the singularity), re-centering it at the midpoint `0.5 * upper` of [0, upper]
        // keeps Newton on the regular branch while leaving seeds already below `upper`
        // untouched.
        let upper = if self.solver.station_size().is_some() {
            match max_radius {
                Some(limit) => f64::from_bits(limit.to_bits().saturating_sub(1)),
                None => f64::MAX,
            }
        } else {
            self.distance * 10.0
        };
        if max_radius.is_some() && approx_radius >= upper {
            approx_radius = 0.5 * upper;
        }
        *interval_mut(intervals, add(surface2_index, 2, OP)?, OP)? =
            Extent1d::from_min_max(0.0, upper);
        periodicities.push(false);
        self.solver.set_offsets(approx_radius)?;

        guess_t.push(approx_radius);

        Ok(DistanceInitialValues {
            surface2_rail,
            surface2_index,
        })
    }

    /// The UV guess on the other rail's surface for the point `pnt` of `surface1` at
    /// `uv` (the `rbDoSurf2Calcs` body of `LoadInitialValues` up to `s2DPnt`). The
    /// other rail's base (and `surface1`'s, when it is the same surface) evaluates out
    /// of bounds meanwhile (`SmTemporaryChangeValue`, restored on every exit).
    fn surface2_guess(
        &mut self,
        k: &Kernel,
        brep: Option<&Brep>,
        other_rail: usize,
        surface1: &mut InitialSurface<'_>,
        uv: Point2,
        pnt: Point3,
    ) -> Result<Point2> {
        let base2_id = self.solver.rail(other_rail)?.base_id;
        // (`rpSurface2` itself: its base is the one changed)
        let aliased = matches!(surface1, InitialSurface::Rail(i) if *i == other_rail);
        let same_base =
            !aliased && initial_surface(&mut self.solver, surface1)?.base_id == base2_id;
        let saved2 = enable_out_of_bounds(self.solver.rail_mut(other_rail)?);
        let saved1 = if same_base {
            enable_out_of_bounds(initial_surface(&mut self.solver, surface1)?)
        } else {
            None
        };
        let r = self.surface2_guess_body(k, brep, other_rail, surface1, uv, pnt);
        if let Some(old) = saved1 {
            set_out_of_bounds_enabled(
                initial_surface(&mut self.solver, surface1)?
                    .surface
                    .base_surface_mut(),
                old,
            );
        }
        if let Some(old) = saved2 {
            set_out_of_bounds_enabled(
                self.solver.rail_mut(other_rail)?.surface.base_surface_mut(),
                old,
            );
        }
        r
    }

    /// [`Self::surface2_guess`] inside the temporary change.
    fn surface2_guess_body(
        &mut self,
        k: &Kernel,
        brep: Option<&Brep>,
        other_rail: usize,
        surface1: &mut InitialSurface<'_>,
        uv: Point2,
        pnt: Point3,
    ) -> Result<Point2> {
        const OP: &str = OP_CD_INIT;
        let base2_id = self.solver.rail(other_rail)?.base_id;
        let approx_tol_3d = self.solver.approx_tol_3d;

        // If we have edgeuses then use them to compute a point on the other surfaces
        // If not then drop the point to the other surface.
        let mut found_uv = false;
        let mut uv2 = Point2::new(0.0, 0.0);
        let mut other_eu = self.solver.edgeuses.get(other_rail).copied().flatten();
        let need_brep = || SolidError::invalid_input(OP, "edge uses without their B-rep");
        if let Some(eu) = other_eu {
            let b = brep.ok_or_else(need_brep)?;
            if edgeuse::uv_trim_curve(b, eu)?.0.is_none() {
                other_eu = None;
            }
        }

        // But: if we are rolling on a different face (e.g., doing a rollover),
        // then this is the wrong Edgeuse, and we don't have an appropriate one to use.
        if let Some(eu) = other_eu {
            let b = brep.ok_or_else(need_brep)?;
            if let Some(f) = edgeuse::face(b, eu)? {
                let same = b.face(f)?.surface.is_some() && base2_id == SurfaceId::Face(f);
                if !same {
                    other_eu = None;
                }
            }
        }

        if let Some(eu) = other_eu {
            let b = brep.ok_or_else(need_brep)?;
            let edge_id = edgeuse::edge(b, eu)?
                .ok_or_else(|| SolidError::invalid_input(OP, "edge use without edge"))?;
            let edge = b.edge(edge_id)?;
            let curve = edge
                .curve
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "edge without curve"))?;
            let ivl = edge.interval;
            let sols = curve.global_point_solve(
                k,
                &ivl,
                SolverOperation::Minimize,
                pnt,
                approx_tol_3d,
                SolutionRequested::Single,
                &GlobalPointSolveOptions::<crate::topology::ObjectHandle>::default(),
            )?;
            let [sol] = sols.as_slice() else {
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::NoSingleCurveFoot { count: sols.len() },
                ));
            };
            let mut t = sol.start.param(0)?;

            // If the curve is closed, and the solution is within tol of an
            // end point, snap the solution to whichever end (start or finish)
            // such that the direction that moves towards the interior of the
            // curve also moves generally towards the interior of the surface.
            if curve.is_closed(k, &ivl, 0.0)? {
                let p3 = curve.evaluate_point(k, t)?;
                let inward = offset_compute_inward_vector(
                    k,
                    initial_surface(&mut self.solver, surface1)?,
                    uv,
                )?;
                let dropped = curve.drop_point(
                    k,
                    &ivl,
                    p3,
                    Some(inward),
                    approx_tol_3d,
                    None,
                    SolverOperation::Minimize,
                )?;
                if dropped.success {
                    t = dropped.parameter;
                }
            }

            // Now determine edgeuses, surfaces and orientations for current
            // iteration of the solver.
            let (uv_curve, _) = edgeuse::uv_trim_curve(b, eu)?;
            let uv_curve = uv_curve
                .ok_or_else(|| SolidError::invalid_input(OP, "edge use without UV curve"))?;
            let p2d = uv_curve.evaluate_point(k, t)?;
            uv2 = Point2::new(p2d.x, p2d.y);
            found_uv = true;
            let surface2 = self.solver.rail(other_rail)?;
            let domain2 = offset_natural_uv_domain(surface2);
            if let Some((sol_uv, dist)) = offset_local_point_solve(k, surface2, &domain2, pnt, uv2)?
            {
                if dist < 2.0 * self.distance {
                    uv2 = sol_uv;
                }
            }
        }

        if found_uv {
            let flags = EvaluateFlags {
                u_side: Side::Left,
                v_side: Side::Left,
                only_upper_half: true,
                non_zero_tangents: true,
            };
            let base2 = self.solver.rail(other_rail)?.base_surface();
            let mat = base2.evaluate(k, uv2, 1, 1, flags)?;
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
            // If we are near a singularity then use global point solve
            if du.max_dimension() > 10000.0 * dv.max_dimension()
                || dv.max_dimension() > 10000.0 * du.max_dimension()
            {
                found_uv = false;
            }
        }

        if !found_uv {
            let surface2 = self.solver.rail(other_rail)?;
            let domain2 = offset_natural_uv_domain(surface2);
            let off_surface2 = Surface::from(surface2.surface.clone());
            let sols =
                surface_global_point_solve(k, &off_surface2, None, &domain2, pnt, EFF_ZERO_SQ)?;
            let Some(sol) = unique_surface_foot(
                k,
                &off_surface2,
                surface2.surface.is_periodic(),
                &domain2,
                pnt,
                &sols,
            )?
            else {
                return Err(SolidError::blend_trace(
                    OP,
                    TraceFailure::NoSingleSurfaceFoot { count: sols.len() },
                ));
            };
            uv2 = sol;
        }
        Ok(uv2)
    }
}

/// Turns on out-of-bounds evaluation of an offset's base when it is an
/// `SmBSplineSurface` (a B-spline surface, a plane or a surface of revolution): the
/// value to restore, `None` for other kinds (`SmTemporaryChangeValue` then changes a
/// local).
fn enable_out_of_bounds(s: &mut OffsetSurface) -> Option<bool> {
    let base = s.surface.base_surface_mut();
    let old = out_of_bounds_enabled(base)?;
    set_out_of_bounds_enabled(base, true);
    Some(old)
}

// ---- SmCurveBasedFS -----------------------------------------------------------------------

/// The fillet solvers that follow an edge or curve (`SmCurveBasedFS`): the original
/// curve (`m_pOriginal`, here owned) and its extension (`m_pExtended`).
#[derive(Debug, Clone)]
pub struct CurveBasedFs {
    /// The `SmFilletSolver` base.
    pub solver: FilletSolver,
    /// `m_pOriginal`: the curve of the edge being filleted.
    pub original: Option<Curve>,
    /// `m_pExtended`: the extended edge curve (a B-spline curve), when one was made. Held as a
    /// [`Curve`], whose clones share its memo: each trace step drops a point on this curve, and
    /// a curve wrapped anew for the step would be tessellated anew.
    pub extended: Option<Curve>,
    /// Not upstream (#29650): the law's run-on of the round this solver is part of.
    pub run_on: RunOn,
}

/// The `SmBSplineCurve` part of a curve that is one (`IsKindOf(SmBSplineCurve_TYPE)`:
/// a B-spline curve, line, ellipse or circle, parabola or hyperbola), with its NURB
/// (`GetOrCreateGwNurbPointer`: a line makes its NURB on a copy).
fn bspline_part(c: &Curve) -> Result<Option<std::borrow::Cow<'_, BSplineCurve>>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Some(std::borrow::Cow::Borrowed(b)),
        CurveKind::Line(l) => Some(l.base_with_nurb()?),
        CurveKind::Ellipse(e) => Some(std::borrow::Cow::Borrowed(e.base())),
        CurveKind::Parabola(p) => Some(std::borrow::Cow::Borrowed(p.base())),
        CurveKind::Hyperbola(h) => Some(std::borrow::Cow::Borrowed(h.base())),
        _ => None,
    })
}

impl CurveBasedFs {
    /// `SmCurveBasedFS::GetType`.
    pub const TYPE: i64 = CURVE_BASED_FS_TYPE;

    /// `SmCurveBasedFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance)`: no original or extended curve. The base is
    /// [`FilletSolver::new`], without the constructor's fillet geometry
    /// ([`CurveBasedFs::new_in`] adds it).
    #[must_use]
    pub fn new(approx_tol_3d: f64, ang_tol_rad: f64, tangency_tolerance: f64) -> Self {
        Self {
            solver: FilletSolver::new(approx_tol_3d, ang_tol_rad, tangency_tolerance),
            original: None,
            extended: None,
            run_on: RunOn::Held,
        }
    }

    /// `SmCurveBasedFS(crContext, dThisApproxTol3d, dAngleTolerance,
    /// dTangencyTolerance)` with the base's fillet geometry: [`FilletSolver::new_in`]
    /// in `pseudo`, with `id` as the solver's identity.
    ///
    /// # Errors
    ///
    /// Those of [`FilletSolver::new_in`].
    pub fn new_in(
        k: &Kernel,
        pseudo: &mut FilletBrep,
        id: FilletSolverId,
        approx_tol_3d: f64,
        ang_tol_rad: f64,
        tangency_tolerance: f64,
    ) -> Result<Self> {
        Ok(Self {
            solver: FilletSolver::new_in(
                k,
                pseudo,
                id,
                approx_tol_3d,
                ang_tol_rad,
                tangency_tolerance,
            )?,
            original: None,
            extended: None,
            run_on: RunOn::Held,
        })
    }

    /// `GetOriginalCurve`.
    #[must_use]
    pub const fn original_curve(&self) -> Option<&Curve> {
        self.original.as_ref()
    }

    /// `SM_CAST_PTR(SmBSplineCurve, GetBaseCurve())` (the fork's 0d43b4c): the curve
    /// `EvaluateBaseCurve` evaluates, the extended one where there is one, as a B-spline
    /// curve (`None` where it is not one). A line is its B-spline part (its NURB); the
    /// fork's copy of an `SmLine` keeps the line's own `Evaluate`.
    ///
    /// # Errors
    ///
    /// Those of a line's NURB.
    pub fn base_b_spline_curve(&self) -> Result<Option<BSplineCurve>> {
        match self.extended.as_ref().or(self.original.as_ref()) {
            Some(c) => Ok(bspline_part(c)?.map(std::borrow::Cow::into_owned)),
            None => Ok(None),
        }
    }

    /// `SetOriginalCurve`.
    pub fn set_original_curve(&mut self, curve: Option<Curve>) {
        self.original = curve;
    }

    /// `SmCurveBasedFS::GetSolverType`.
    #[must_use]
    pub const fn solver_type(&self) -> FilletSolverType {
        FilletSolverType::CurveBased
    }

    /// `SmCurveBasedFS_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmCurveBasedFS_TYPE"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmCurveBasedFS_TYPE"
    }

    /// `SmCurveBasedFS::IsKindOf`: its own type or a type a fillet solver is.
    #[must_use]
    pub const fn is_kind_of(&self, t: i64) -> bool {
        t == Self::TYPE || FilletSolver::is_kind_of(t)
    }

    /// `SmCurveBasedFS::EvaluateBaseCurve`: the point and derivatives
    /// `0..=num_derivs` of the extended curve (when there is one) or the original
    /// curve at `parameter`. A parameter within `SM_EFF_ZERO * (1 + |min| + |max|)`
    /// outside that curve's interval snaps to its end; one further out extends the
    /// original (a B-spline based curve) as its end span's polynomial (C-infinity, not
    /// upstream's G1: the parameter runs on past the end at the speed it has there, as the
    /// radius law read by it does, #2706) to twice the overshoot, at least a tenth of the
    /// interval length past the end, and keeps the extension. Not upstream (#29650): an extension
    /// that would run past where the two ends of an open edge meet, when `parameter` doesn't,
    /// stops half of the way there ([`curve_room_to_run_on`](super::p2::curve_room_to_run_on)).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when a parameter outside the interval needs a curve that is not
    /// B-spline based extended; those of the extension and the evaluation;
    /// [`SolidError::InvalidInput`] without original curve (upstream dereferences
    /// `NULL`).
    pub fn evaluate_base_curve(
        &mut self,
        k: &Kernel,
        parameter: f64,
        num_derivs: usize,
    ) -> Result<Vec<Vec3>> {
        const OP: &str = OP_BASE;
        let original = self
            .original
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP, "no original curve"))?;

        // pick curve to use
        let mut use_extended = self.extended.is_some();

        // get curve interval
        let ivl = match &self.extended {
            Some(e) => e.natural_interval(),
            None => original.natural_interval(),
        };
        let mut parameter = parameter;

        // when parameter is not within interval
        if !ivl.contains_value(parameter, 0.0) {
            // pick parameter space tolerance
            let scaled_tol = EFF_ZERO * (1.0 + ivl.min().abs() + ivl.max().abs());

            // snap to begin point
            if parameter < ivl.min() && parameter + scaled_tol > ivl.min() {
                parameter = ivl.min();
            }

            // snap to end point
            if parameter > ivl.max() && parameter - scaled_tol < ivl.max() {
                parameter = ivl.max();
            }

            // when parameter is still outside interval
            if !ivl.contains_value(parameter, 0.0) {
                // Works better to extend the original: extending the extension
                // results in progressively smaller extensions.  [B551]
                // when curve is a BSpline
                let Some(bsc) = bspline_part(original)? else {
                    // Unable to extend non BSpline curves
                    return Err(SolidError::blend_trace(
                        OP,
                        TraceFailure::CurveNotExtendable,
                    ));
                };
                // But extend farther than requested, so that we won't have to do this too often.
                // This doubles the extension distance:
                let mut extend_param = if parameter < ivl.min() {
                    parameter - (ivl.min() - parameter)
                } else {
                    parameter + (parameter - ivl.max())
                };
                // But never do a really tiny extension: it might get snapped to the end,
                // and therefore not extended at all.  [Fillet 308]
                let len = ivl.length();
                if extend_param < ivl.min() {
                    if extend_param > ivl.min() - len / 10.0 {
                        extend_param = ivl.min() - len / 10.0;
                    }
                } else if extend_param < ivl.max() + len / 10.0 {
                    extend_param = ivl.max() + len / 10.0;
                }
                // Not upstream (#29650): slack that would run past where the edge's two ends meet
                // stops half of the way there. A rim with a small notch leaves less than a tenth
                // of its length open, and run on over its other end a foot on it is either end's.
                let own = original.natural_interval();
                let (past, slack) = if parameter < ivl.min() {
                    (own.min() - parameter, own.min() - extend_param)
                } else {
                    (parameter - own.max(), extend_param - own.max())
                };
                let tol = self.solver.approx_tol_3d;
                let room = if self.run_on.stops_short() {
                    super::p2::curve_room_to_run_on(k, original, tol)?
                } else {
                    None
                };
                if let Some(room) = room {
                    let most = room * own.length();
                    if past <= 2.0 * most && slack > 2.0 * most {
                        let run = if past > most { past } else { most };
                        extend_param = if parameter < ivl.min() {
                            own.min() - run
                        } else {
                            own.max() + run
                        };
                    }
                }
                // (not upstream's G1, which keeps the tangent but not the speed: the radius law
                // read by this parameter would turn at the joint, a corner of the balls; the
                // module's Deviations)
                let extended =
                    bsc.create_extended_curve(extend_param, ContinuityType::CInfinity, true)?;
                // (upstream evaluates a NULL extension: it is always made here, the
                // parameter lies outside the original's interval)
                let extended = extended.ok_or_else(|| {
                    SolidError::invalid_input(OP, "extension parameter inside the interval")
                })?;
                self.extended = Some(Curve::from(extended));
                use_extended = true;
            }
        }

        // evaluate the curve (`SmCurve::Evaluate`'s default `bNonZeroTangents = TRUE`)
        match (&self.extended, use_extended) {
            (Some(e), true) => e.evaluate(k, parameter, num_derivs, true, true),
            _ => self
                .original
                .as_ref()
                .ok_or_else(|| SolidError::invalid_input(OP, "no original curve"))?
                .evaluate(k, parameter, num_derivs, true, true),
        }
    }
}

// ---- co-ported fillet laws ----------------------------------------------------------------

// ---- SmVariableRadiusFS -------------------------------------------------------------------

/// The variable-radius fillet solver (`SmVariableRadiusFS`): the radius follows a law
/// over the parameter of the filleted edge.
#[derive(Debug, Clone)]
pub struct VariableRadiusFs {
    /// The `SmCurveBasedFS` base.
    pub curve_based: CurveBasedFs,
    /// `m_rLaw`: the radius law (owned, as upstream deletes it with the solver).
    pub law: FilletLaw,
    /// `m_bLawOrientation`: the law runs against the edge.
    pub law_orientation: bool,
    /// `m_vLawInterval`: the edge interval the law maps.
    pub law_interval: Extent1d,
    /// Not upstream (#41158): one rail's offset as a multiple of the law's, itself a law over
    /// the same interval and way round, where a chamfer's two offsets each follow their own
    /// ([`OffsetRatio`]). `None`: the law is both rails' offset.
    pub ratio: Option<OffsetRatio>,
}

/// One rail's offset as a multiple of the radius law's ([`VariableRadiusFs::ratio`]); the other
/// rail's offset is the law's. The law is positive all along; the multiple may be 0 or negative,
/// as a chamfer's offset is where its centre lies on a face or behind it.
#[derive(Debug, Clone)]
pub struct OffsetRatio {
    /// Whether the multiple is rail 1's (else rail 0's).
    pub second: bool,
    /// The multiple along the edge.
    pub law: FilletLaw,
}

/// Whether `run_on`, an open `edge` extended past both ends, passes through the edge's one end past
/// its other one, within `tol` ([`FilletLaw::comes_round`]). A closed edge has no other end.
///
/// # Errors
///
/// Those of the end points, and [`ignored`]'s of the solves: one that fails finds no such place.
fn comes_round(k: &Kernel, edge: &Curve, run_on: &BSplineCurve, tol: f64) -> Result<bool> {
    let (own, all) = (edge.natural_interval(), run_on.natural_interval());
    let start = edge.evaluate_point(k, own.min())?;
    let end = edge.evaluate_point(k, own.max())?;
    if start.distance(end) <= tol {
        return Ok(false);
    }
    let curve = Curve::from(run_on.clone());
    for (other, past) in [
        (start, Extent1d::from_min_max(own.max(), all.max())),
        (end, Extent1d::from_min_max(all.min(), own.min())),
    ] {
        let nearest = ignored(curve.global_point_solve::<NoObject>(
            k,
            &past,
            SolverOperation::Minimize,
            other,
            tol,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::default(),
        ))?;
        if let Some([foot]) = nearest.as_ref().map(SolutionArray::as_slice) {
            let place = curve.evaluate_point(k, foot.start.param(0)?)?;
            if place.distance(other) <= tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl VariableRadiusFs {
    /// Each rail's multiple of the law's radius at the edge parameter `t`, and its slope there:
    /// 1 and 0 but for the rail of [`Self::ratio`].
    ///
    /// # Errors
    ///
    /// Those of the law evaluation ([`FilletLaw::evaluate`]).
    pub fn offset_weights(&mut self, t: f64) -> Result<([f64; 2], [f64; 2])> {
        let Some(ratio) = &mut self.ratio else {
            return Ok(([1.0; 2], [0.0; 2]));
        };
        let [w, slope, _] = ratio
            .law
            .evaluate(t, &self.law_interval, self.law_orientation)?;
        Ok(if ratio.second {
            ([1.0, w], [0.0, slope])
        } else {
            ([w, 1.0], [slope, 0.0])
        })
    }

    /// `SmVariableRadiusFS::GetType`.
    pub const TYPE: i64 = VARIABLE_RADIUS_FS_TYPE;

    /// `GetFilletLaw`.
    #[must_use]
    pub const fn fillet_law(&self) -> &FilletLaw {
        &self.law
    }

    /// `GetFilletLawOrientation`.
    #[must_use]
    pub const fn fillet_law_orientation(&self) -> bool {
        self.law_orientation
    }

    /// `GetFilletLawInterval`.
    #[must_use]
    pub const fn fillet_law_interval(&self) -> Extent1d {
        self.law_interval
    }

    /// `SetFilletLawInterval`.
    pub fn set_fillet_law_interval(&mut self, interval: Extent1d) {
        self.law_interval = interval;
    }

    /// `GetRadiusCornerParameters` (the fork's 6eecf04, not upstream): the edge parameters
    /// where the radius law has a corner, ascending ([`FilletLaw::corner_parameters`] over
    /// the law's interval and orientation): the law corners of WR-685.
    ///
    /// # Errors
    ///
    /// Those of [`FilletLaw::corner_parameters`].
    pub fn radius_corner_parameters(&self) -> Result<Vec<f64>> {
        self.law
            .corner_parameters(&self.law_interval, self.law_orientation)
    }

    /// `IsAtRadiusCorner` (the fork's 6eecf04): whether the point's law parameter
    /// (`m_adUserDoubles[0]`, see `SetupOffsetValues`) is at one of
    /// [`Self::radius_corner_parameters`], within `1e-9` of the law interval's size;
    /// `false` where those fail.
    #[must_use]
    pub fn is_at_radius_corner(&self, point: &TsectPnt) -> bool {
        let tol = 1.0e-9 * (1.0 + self.law_interval.min().abs() + self.law_interval.max().abs());
        let t = point.user_doubles.first().copied().unwrap_or(f64::NAN);
        self.law
            .has_corner_within(&self.law_interval, self.law_orientation, t, tol)
            .unwrap_or(false)
    }

    /// `GetRadiusParameter` (the fork's 6eecf04): the point's edge parameter (its law
    /// parameter, `m_adUserDoubles[0]`) where the law has corners; `None` where it has none
    /// or they fail.
    #[must_use]
    pub fn radius_parameter(&self, point: &TsectPnt) -> Option<f64> {
        match self.radius_corner_parameters() {
            Ok(corners) if !corners.is_empty() => {
                Some(point.user_doubles.first().copied().unwrap_or(f64::NAN))
            }
            _ => None,
        }
    }

    /// `SmVariableRadiusFS::GetJacobianSize`: 5.
    #[must_use]
    pub const fn jacobian_size(&self) -> usize {
        5
    }

    /// `SmVariableRadiusFS::GetSolverType`.
    #[must_use]
    pub const fn solver_type(&self) -> FilletSolverType {
        FilletSolverType::VariableRadius
    }

    /// `SmVariableRadiusFS_TYPE` (`GetType`).
    #[must_use]
    pub const fn type_code(&self) -> i64 {
        Self::TYPE
    }

    /// `"SmVariableRadiusFS_TYPE"` (`GetTypeString`).
    #[must_use]
    pub const fn type_string(&self) -> &'static str {
        "SmVariableRadiusFS_TYPE"
    }

    /// `SmVariableRadiusFS::OffsetRadiiCanChange`: false only for a circular cross
    /// section with a linear law whose end radii agree within `SM_EFF_ZERO`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without surface generator (upstream dereferences
    /// `NULL`); those of `IsLinearLaw`.
    pub fn offset_radii_can_change(&self) -> Result<bool> {
        let mut ret = true;
        let fsg = self
            .curve_based
            .solver
            .fillet_surface_generator()
            .map(FilletSurfaceGenerator::fillet_surface_generator_type)
            .ok_or_else(|| SolidError::invalid_input(OP_VR, "no fillet surface generator"))?;
        if fsg == FilletSurfaceGeneratorType::Circular && self.law.is_linear_law()? {
            if let FilletLawKind::Linear {
                start_radius,
                end_radius,
            } = self.law.kind
            {
                if (start_radius - end_radius).abs() < EFF_ZERO {
                    ret = false;
                }
            }
        }
        Ok(ret)
    }

    /// `SmVariableRadiusFS::SetExtensionFlags`: the base-class flags, then, for a
    /// B-spline based edge curve of degree above 1 that is not a line and has no
    /// extended curve yet, the law's extended edge curve: the curve extended
    /// (`C-infinity`) by its interval length at both ends.
    ///
    /// # Errors
    ///
    /// Those of `SmFilletSolver::SetExtensionFlags` ([`FilletSolver::set_extension_flags`]
    /// on `b`, the B-rep of the edge uses); [`SolidError::InvalidInput`] without original
    /// curve or when the first extension fails (upstream then dereferences `NULL`).
    pub fn set_extension_flags(
        &mut self,
        k: &Kernel,
        b: &Brep,
        corners: &dyn ExtensionCorners,
    ) -> Result<()> {
        self.curve_based.solver.set_extension_flags(b, corners)?;
        self.extend_edge_curve(k)
    }

    /// The `SmVariableRadiusFS` part of `SetExtensionFlags`.
    fn extend_edge_curve(&mut self, k: &Kernel) -> Result<()> {
        // In order to help out computing fillet radius outside the curve boundary
        // when the filleted edge is not linear. Let's extend the edge.
        let original = self
            .curve_based
            .original
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP_VR, "no original curve"))?;
        let Some(bsc) = bspline_part(original)? else {
            return Ok(());
        };
        if self.law.extended_edge_curve().is_none()
            && original.degree()? > 1
            && original.is_line(k, 5, ANALYTIC_TOL)?.is_none()
        {
            // Should come in here only once.
            let ivl = original.natural_interval();
            let precise_extension = true; // Otherwise it adds another length of sIvl.
            let new_t = ivl.min() - ivl.length();
            // (status only signalled upstream; a failure leaves a NULL curve it then
            // dereferences)
            let first = ignored(bsc.create_extended_curve(
                new_t,
                ContinuityType::CInfinity,
                precise_extension,
            ))?
            .flatten()
            .ok_or_else(|| SolidError::invalid_input(OP_VR, "edge curve extension failed"))?;
            let new_t = ivl.max() + ivl.length();
            let second = ignored(first.create_extended_curve(
                new_t,
                ContinuityType::CInfinity,
                precise_extension,
            ))?
            .flatten();
            self.law.comes_round = match &second {
                Some(run_on) => {
                    comes_round(k, original, run_on, self.curve_based.solver.approx_tol_3d)?
                }
                None => false,
            };
            self.law.set_extended_edge_curve(second);
        }
        Ok(())
    }

    /// `SmVariableRadiusFS::SetupOffsetValues`: the law's radius at the parameter
    /// stored in the intersection point (`m_adUserDoubles[0]`) becomes both offset
    /// distances (times the orientations); returns it (`*pdOffsetDist`).
    ///
    /// # Errors
    ///
    /// Those of the law evaluation ([`FilletLaw::evaluate`]);
    /// [`SolidError::InvalidInput`] for a missing offset surface.
    pub fn setup_offset_values(&mut self, tsect_pnt: &TsectPnt) -> Result<f64> {
        // compute the radius value at this intersection point
        let t = tsect_pnt
            .user_doubles
            .first()
            .copied()
            .ok_or_else(|| SolidError::invalid_input(OP_VR, "no user doubles"))?;
        // (status ignored upstream: the values are then undefined)
        let values = self
            .law
            .evaluate(t, &self.law_interval, self.law_orientation)?;
        let [radius, _, _] = values;
        self.curve_based.solver.station_weights = self.offset_weights(t)?.0;

        // save fillet radius and set OffsetSurface offset distances
        self.curve_based.solver.set_offsets(radius)?;
        Ok(radius)
    }
}

// ---- SmGuessSphereSolveENFO ---------------------------------------------------------------

/// The sphere/plane solve of a fillet point at a given distance from a known point
/// (`SmGuessSphereSolveENFO`, file-local): its `SmFilletSphereSolveENFO` base is
/// [`FilletSphereSolveEnfo`] of unit `blend.fillet_solver_p1`, which holds the solver.
/// Its `Evaluate` belongs to unit `blend.fillet_standard_solver_p2`.
pub struct GuessSphereSolve<'a> {
    /// The `SmFilletSphereSolveENFO` base.
    pub base: FilletSphereSolveEnfo<'a>,
}

impl<'a> GuessSphereSolve<'a> {
    /// `SmGuessSphereSolveENFO(crSphereCenter, dSphereRadius, crFilletSolver)`: the
    /// base constructor (the plane starts as the sphere, not adjusting).
    pub fn new(
        sphere_center: Point3,
        sphere_radius: f64,
        solver: &'a mut dyn FilletSolverOps,
    ) -> Self {
        Self {
            base: FilletSphereSolveEnfo::new(sphere_center, sphere_radius, solver),
        }
    }
}

// ---- surface generators -------------------------------------------------------------------

/// The fillet surface generator with a linear cross section (`SmLinearCrossSectionFSG`):
/// a ruled surface between the rails.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinearCrossSectionFsg;

impl LinearCrossSectionFsg {
    /// `GetFilletSurfaceGeneratorType`.
    #[must_use]
    pub const fn generator_type(&self) -> FilletSurfaceGeneratorType {
        FilletSurfaceGeneratorType::Linear
    }

    /// `SmLinearCrossSectionFSG::CreateSurface`: the ruled surface between the two
    /// rails, linear in `v`.
    ///
    /// # Errors
    ///
    /// Those of `CreateRuledSurface`.
    pub fn create_surface(
        &self,
        rail1: &BSplineCurve,
        rail2: &BSplineCurve,
    ) -> Result<BSplineSurface> {
        BSplineSurface::create_ruled_surface(rail1, rail2, SurfParamType::V)
    }
}

/// The fillet surface generator with a circular cross section
/// (`SmCircularCrossSectionFSG`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CircularCrossSectionFsg {
    /// `m_bApproximateArcs`: approximate the arcs (with equal knot vectors) instead of
    /// using exact rational arcs.
    pub approximate_arcs: bool,
    /// `m_dTolPercentRadius`: the allowed deviation of approximated arcs, as a fraction
    /// of the radius.
    pub tol_percent_radius: f64,
    /// `m_bMirror`: mirror each cross section about its rail chord.
    pub mirror: bool,
    /// `m_bComplement`: use the larger part of each circle.
    pub complement: bool,
}

impl Default for CircularCrossSectionFsg {
    /// `SmCircularCrossSectionFSG()`: approximate arcs, 5 percent of the radius, no
    /// mirror, no complement.
    fn default() -> Self {
        Self {
            approximate_arcs: true,
            tol_percent_radius: 0.05,
            mirror: false,
            complement: false,
        }
    }
}

/// Whether `c` is an `SmBSplineCurve` kind (B-spline, line, ellipse, hyperbola or
/// parabola), the kinds an `SmBSplineCurve &` binds.
fn is_b_spline_kind(c: &Curve) -> bool {
    matches!(
        c.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

/// The NURB part of an `SmBSplineCurve` kind, in place, for the static B-spline
/// routines that edit it whatever the kind (a line's NURB is made first when it has
/// none); `None` for the other kinds.
fn nurb_part_mut(c: &mut Curve) -> Result<Option<&mut BSplineCurve>> {
    Ok(match c.kind_mut() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => {
            let made = match l.base_with_nurb()? {
                std::borrow::Cow::Owned(b) => Some(b),
                std::borrow::Cow::Borrowed(_) => None,
            };
            if let Some(b) = made {
                *l.base_mut() = b;
            }
            Some(l.base_mut())
        }
        CurveKind::Ellipse(e) => Some(e.base_mut()),
        CurveKind::Hyperbola(h) => Some(h.base_mut()),
        CurveKind::Parabola(p) => Some(p.base_mut()),
        _ => None,
    })
}

/// The arc a curve is (`IsArc(11, 1e-8, ..)`, the `SmCurve` base: B-spline curves do
/// not override it).
fn bspline_is_arc(k: &Kernel, c: &BSplineCurve) -> Result<Option<(Axis2Placement, f64, f64, f64)>> {
    is_arc_base(
        k,
        c,
        |c, tol| c.is_degenerate(k, tol, None),
        ANALYTIC_SAMPLES,
        ANALYTIC_TOL,
    )
}

/// The knot at `i` of a knot array upstream indexes unchecked.
fn knot(knots: &[f64], i: usize, op: &'static str) -> Result<f64> {
    knots
        .get(i)
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "knot index out of range"))
}

/// The shared start of both `CreateSurfaceFromCurves`: rails with two unique knots
/// get two more at the thirds of the interval, then mid-span knots go into the
/// largest span until there are four (`bail_if_stuck`: an insertion that adds no knot
/// is `SM_ERR`; otherwise upstream loops forever, here
/// [`SolidError::InvalidInput`]). Returns the knots of `rail1`. The insertion and
/// `GetKnots` statuses are returned (WR-661; upstream ignores them, fork 66b02de
/// passes them on).
fn add_section_knots(
    rail1: &mut BSplineCurve,
    rail2: &mut BSplineCurve,
    mut knots: Vec<f64>,
    bail_if_stuck: bool,
    op: &'static str,
) -> Result<Vec<f64>> {
    // insert a mid knot for 2 knot curves
    if knots.len() == 2 {
        let step = (knot(&knots, 1, op)? - knot(&knots, 0, op)?) / 3.0;
        let new1 = knot(&knots, 0, op)? + step;
        let new2 = new1 + step;
        // (statuses ignored upstream)
        // fork 66b02de passes this on (SER)
        rail1.insert_one_knot(new1, 1)?;
        rail2.insert_one_knot(new1, 1)?;
        rail1.insert_one_knot(new2, 1)?;
        rail2.insert_one_knot(new2, 1)?;
        knots = rail1.knots(None)?.0;
    }

    let mut n_knots_old = knots.len();

    // insert a mid interval knot into largest span
    while knots.len() < 4 {
        let mut max_span = 0;
        let mut max_span_value = 0.0;
        for k in 1..knots.len() {
            let span = knot(&knots, k, op)? - knot(&knots, k - 1, op)?;
            if span > max_span_value {
                max_span = k;
                max_span_value = span;
            }
        }

        let mid = (knot(&knots, max_span, op)? + knot(&knots, sub(max_span, 1, op)?, op)?) / 2.0;
        // fork 66b02de passes this on (SER)
        rail1.insert_one_knot(mid, 1)?;
        rail2.insert_one_knot(mid, 1)?;
        knots = rail1.knots(None)?.0;

        let n_knots_new = knots.len();

        // if no knots were added then bail to avoid endless loop
        if n_knots_new == n_knots_old {
            if bail_if_stuck {
                return Err(SolidError::blend_trace(
                    op,
                    TraceFailure::RailKnotsNotRefinable { knots: n_knots_new },
                ));
            }
            return Err(SolidError::invalid_input(
                op,
                "knot insertion adds no knot (upstream loops forever)",
            ));
        }
        n_knots_old = n_knots_new;
    }
    Ok(knots)
}

/// The centre line's arc (`IsArc`): its frame, radius, start and end angles.
pub(crate) type CenterArc = (Axis2Placement, f64, f64, f64);

/// `sm_CircleSweptOrRevolved` (the fork's cc08236, moved out of
/// `CircleSurfaceFromCurves` unchanged): whether the ball's circles along a centre line
/// and its rails sweep a cylinder (all three parallel lines; the centre line's own kind
/// answers `GetDegree` and `IsLine`) or revolve a torus (coaxial arcs of the same sweep):
/// `(sweep, revolve, the centre line's arc)`.
pub(crate) fn circle_swept_or_revolved(
    k: &Kernel,
    center_line: &Curve,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
) -> Result<(bool, bool, Option<CenterArc>)> {
    let mut sweep = false;
    let mut revolve = false;

    // see if newSurf == RuledSurface (`GetDegree` and `IsLine` of the centre line's
    // own kind)
    let deg1_line = if center_line.degree()? == 1 {
        center_line.is_line(k, ANALYTIC_SAMPLES, ANALYTIC_TOL)?
    } else {
        None
    };
    if let Some((_, line_vector)) = deg1_line {
        sweep = true;
        if line_is_off(line_vector, rail1)? {
            sweep = false;
        }
        if line_is_off(line_vector, rail2)? {
            sweep = false;
        }
    }

    // see if NewSurf == SurfaceOfRevolution
    let arc = center_line.is_arc(k, ANALYTIC_SAMPLES, ANALYTIC_TOL)?;
    if let Some((ref_frame, _, _, end_ang)) = &arc {
        revolve = true;
        match bspline_is_arc(k, rail1)? {
            None => revolve = false,
            Some((ref_frame2, radius2, _, end_ang2)) => {
                if (end_ang2 - end_ang).abs() * radius2 > approx_tol_3d
                    || !ref_frame2.are_coaxial(ref_frame, approx_tol_3d, radius2)
                {
                    revolve = false;
                }
                if revolve {
                    match bspline_is_arc(k, rail2)? {
                        None => revolve = false,
                        Some((ref_frame3, radius3, _, end_ang3)) => {
                            // Also check against 1s Rail curve.
                            if (end_ang3 - end_ang).abs() * radius3 > approx_tol_3d
                                || !ref_frame3.are_coaxial(ref_frame, approx_tol_3d, radius3)
                                || (end_ang3 - end_ang2).abs() * radius3 > approx_tol_3d
                                || !ref_frame3.are_coaxial(&ref_frame2, approx_tol_3d, radius3)
                            {
                                revolve = false;
                            }
                        }
                    }
                }
            }
        }
    }
    if sweep && !rails_match_linear_param(rail1, rail2, approx_tol_3d)? {
        sweep = false;
    }
    if revolve {
        if let Some((ref_frame, _, _, end_ang)) = &arc {
            if !rails_match_revolve_param(k, ref_frame, *end_ang, rail1, rail2, approx_tol_3d)? {
                revolve = false;
            }
        }
    }
    Ok((sweep, revolve, arc))
}

/// Maximum polynomial degree supported by the whole-span Bernstein synchronization bound.
const MAX_BERNSTEIN_SYNC_DEGREE: usize = 16;

/// Maximum binary subdivision depth used to tighten the Bernstein hull on a Bezier span.
const MAX_BERNSTEIN_SYNC_DEPTH: usize = 8;

/// Exact binomial coefficient `C(n, k)` for `n <= MAX_BERNSTEIN_SYNC_DEGREE`.
fn sync_binom(n: usize, k: usize) -> f64 {
    let k = k.min(n.saturating_sub(k));
    let mut c = 1.0;
    for i in 1..=k {
        c = c * (n + 1 - i) as f64 / i as f64;
    }
    c
}

/// Converts a NURBS control point into its homogeneous coordinates `[wx, wy, wz, w]` with
/// positive finite weight.
fn cpoint_homogeneous(cp: CPoint) -> Option<[f64; 4]> {
    let z = if cp.z == NOZ { 0.0 } else { cp.z };
    let w = if cp.w == NOW { 1.0 } else { cp.w };
    if !(cp.x.is_finite() && cp.y.is_finite() && z.is_finite() && w.is_finite() && w > 0.0) {
        return None;
    }
    Some([cp.x, cp.y, z, w])
}

/// Splits a homogeneous Bezier polygon at `s` in `[0, 1]` via de Casteljau's algorithm.
fn de_casteljau_split_homogeneous(pts: &[[f64; 4]], s: f64) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let mut work: Vec<[f64; 4]> = pts.to_vec();
    let n = work.len();
    let mut left = Vec::new();
    let mut right = Vec::new();
    let om = 1.0 - s;
    for level in 0..n {
        if let Some(&first) = work.first() {
            left.push(first);
        }
        if let Some(&last) = work.get(n - 1 - level) {
            right.push(last);
        }
        for i in 0..(n - 1 - level) {
            if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                if let Some(slot) = work.get_mut(i) {
                    *slot = [
                        om * a[0] + s * b[0],
                        om * a[1] + s * b[1],
                        om * a[2] + s * b[2],
                        om * a[3] + s * b[3],
                    ];
                }
            }
        }
    }
    right.reverse();
    (left, right)
}

/// Restricts a homogeneous Bezier polygon from `[0, 1]` to `[s0, s1]`.
fn restrict_bezier_homogeneous(pts: &[[f64; 4]], s0: f64, s1: f64) -> Vec<[f64; 4]> {
    if s0 <= 0.0 && s1 >= 1.0 {
        return pts.to_vec();
    }
    if s0 <= 0.0 {
        return de_casteljau_split_homogeneous(pts, s1).0;
    }
    if s1 >= 1.0 {
        return de_casteljau_split_homogeneous(pts, s0).1;
    }
    let (_, tail) = de_casteljau_split_homogeneous(pts, s0);
    let rel = ((s1 - s0) / (1.0 - s0)).clamp(0.0, 1.0);
    de_casteljau_split_homogeneous(&tail, rel).0
}

/// Euclidean distance between two homogeneous points `[wx, wy, wz, w]` with `w > 0`.
fn homogeneous_point_dist(a: [f64; 4], b: [f64; 4]) -> f64 {
    let dx = a[0] / a[3] - b[0] / b[3];
    let dy = a[1] / a[3] - b[1] / b[3];
    let dz = a[2] / a[3] - b[2] / b[3];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Proves whether two rational Bezier spans `a(s) = P(s)/w(s)` and `b(s) = Q(s)/v(s)` stay
/// within `tol` everywhere on `s in [0, 1]`.
///
/// The difference `a(s) - b(s) = D(s) / W(s)` has numerator `D(s) = P(s) v(s) - Q(s) w(s)`
/// and positive denominator `W(s) = w(s) v(s)` of degree `p + q`. Because the Bernstein
/// basis functions are non-negative and `W_k > 0`,
/// `||D(s)|| / W(s) <= max_k (||D_k|| / W_k)` holds for every `s in [0, 1]`.
/// When the coarse hull is wider than `tol` while endpoints and midpoint lie within `tol`,
/// the pair is bisected via de Casteljau up to [`MAX_BERNSTEIN_SYNC_DEPTH`]; any span whose
/// bound cannot be proved is declined.
fn bezier_pair_within_tol(a: &[[f64; 4]], b: &[[f64; 4]], tol: f64, depth: usize) -> bool {
    let (Some(p), Some(q)) = (a.len().checked_sub(1), b.len().checked_sub(1)) else {
        return false;
    };
    if p > MAX_BERNSTEIN_SYNC_DEGREE || q > MAX_BERNSTEIN_SYNC_DEGREE {
        return false;
    }
    let deg = p + q;
    let mut num = [[0.0_f64; 3]; 2 * MAX_BERNSTEIN_SYNC_DEGREE + 1];
    let mut den = [0.0_f64; 2 * MAX_BERNSTEIN_SYNC_DEGREE + 1];
    for (i, pa) in a.iter().enumerate() {
        let bi = sync_binom(p, i);
        for (j, qb) in b.iter().enumerate() {
            let c = bi * sync_binom(q, j);
            let k = i + j;
            if let (Some(nk), Some(dk)) = (num.get_mut(k), den.get_mut(k)) {
                nk[0] += c * (pa[0] * qb[3] - qb[0] * pa[3]);
                nk[1] += c * (pa[1] * qb[3] - qb[1] * pa[3]);
                nk[2] += c * (pa[2] * qb[3] - qb[2] * pa[3]);
                *dk += c * (pa[3] * qb[3]);
            }
        }
    }
    let safe_tol = tol * (1.0 - 1.0e-12);
    let mut proved = true;
    for k in 0..=deg {
        let (Some(&nk), Some(&dk)) = (num.get(k), den.get(k)) else {
            return false;
        };
        if !(dk.is_finite()
            && dk > 0.0
            && nk[0].is_finite()
            && nk[1].is_finite()
            && nk[2].is_finite())
        {
            return false;
        }
        let dist_sq = nk[0] * nk[0] + nk[1] * nk[1] + nk[2] * nk[2];
        let bound = safe_tol * dk;
        if dist_sq > bound * bound {
            proved = false;
            break;
        }
    }
    if proved {
        return true;
    }
    if depth >= MAX_BERNSTEIN_SYNC_DEPTH {
        return false;
    }
    let (Some(&a0), Some(&a1), Some(&b0), Some(&b1)) = (a.first(), a.last(), b.first(), b.last())
    else {
        return false;
    };
    if homogeneous_point_dist(a0, b0) > tol || homogeneous_point_dist(a1, b1) > tol {
        return false;
    }
    let (a_lo, a_hi) = de_casteljau_split_homogeneous(a, 0.5);
    let (b_lo, b_hi) = de_casteljau_split_homogeneous(b, 0.5);
    let (Some(&am), Some(&bm)) = (a_lo.last(), b_lo.last()) else {
        return false;
    };
    if homogeneous_point_dist(am, bm) > tol {
        return false;
    }
    bezier_pair_within_tol(&a_lo, &b_lo, tol, depth + 1)
        && bezier_pair_within_tol(&a_hi, &b_hi, tol, depth + 1)
}

/// Proves whether two NURBS curves `a` and `b` share the same parameter domain and stay
/// within `tol` of each other at every parameter `u` across every Bezier span.
fn curves_match_param_within_tol(a: &NurbCurve, b: &NurbCurve, tol: f64) -> Result<bool> {
    if !(tol.is_finite() && tol > 0.0) {
        return Ok(false);
    }
    let (a_u0, a_u1) = a.param_bounds();
    let (b_u0, b_u1) = b.param_bounds();
    let span = a_u1 - a_u0;
    if !(span.is_finite() && span > 0.0 && (b_u1 - b_u0) > 0.0) {
        return Ok(false);
    }
    let end_tol = EFF_ZERO * (1.0 + span);
    if (a_u0 - b_u0).abs() > end_tol || (a_u1 - b_u1).abs() > end_tol {
        return Ok(false);
    }
    let segs_a = a.decompose_bez()?;
    let segs_b = b.decompose_bez()?;
    if segs_a.is_empty() || segs_b.is_empty() {
        return Ok(false);
    }
    let mut ia = 0usize;
    let mut ib = 0usize;
    let mut covered_to = a_u0.max(b_u0);
    while let (Some(sa), Some(sb)) = (segs_a.get(ia), segs_b.get(ib)) {
        let (a0, a1) = sa.param_bounds();
        let (b0, b1) = sb.param_bounds();
        let lo = a0.max(b0);
        let hi = a1.min(b1);
        if hi > lo && a1 > a0 && b1 > b0 {
            let Some(ha) = sa
                .cpts()
                .iter()
                .copied()
                .map(cpoint_homogeneous)
                .collect::<Option<Vec<[f64; 4]>>>()
            else {
                return Ok(false);
            };
            let Some(hb) = sb
                .cpts()
                .iter()
                .copied()
                .map(cpoint_homogeneous)
                .collect::<Option<Vec<[f64; 4]>>>()
            else {
                return Ok(false);
            };
            let sa0 = ((lo - a0) / (a1 - a0)).clamp(0.0, 1.0);
            let sa1 = ((hi - a0) / (a1 - a0)).clamp(0.0, 1.0);
            let sb0 = ((lo - b0) / (b1 - b0)).clamp(0.0, 1.0);
            let sb1 = ((hi - b0) / (b1 - b0)).clamp(0.0, 1.0);
            let sub_a = restrict_bezier_homogeneous(&ha, sa0, sa1);
            let sub_b = restrict_bezier_homogeneous(&hb, sb0, sb1);
            if !bezier_pair_within_tol(&sub_a, &sub_b, tol, 0) {
                return Ok(false);
            }
            covered_to = hi;
        }
        if a1 <= b1 {
            ia += 1;
        }
        if b1 <= a1 {
            ib += 1;
        }
    }
    Ok((covered_to - a_u1.min(b_u1)).abs() <= end_tol)
}

/// Whether `rail1` and `rail2` are proved to stay within `approx_tol_3d` of `surface`'s
/// `v_min`/`v_max` iso-parameter curves at every `u` across `rail1`'s interval.
pub(crate) fn rails_match_surface_iso_v(
    surface: &BSplineSurface,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
) -> Result<bool> {
    let mut owned_surf;
    let sur = if let Some(s) = surface.gw_nurb() {
        s
    } else {
        owned_surf = surface.clone();
        owned_surf.get_or_create_gw_nurb()?
    };
    let uv_domain = surface.natural_uv_domain();
    let (v_min, v_max) = (uv_domain.min().y, uv_domain.max().y);
    let iso_min = srf_tool::p1::extract_iso_crv(sur, v_min, NurbDirection::U)?;
    let iso_max = srf_tool::p1::extract_iso_crv(sur, v_max, NurbDirection::U)?;
    let r1_nurb = rail1.nurb_ref()?;
    let r2_nurb = rail2.nurb_ref()?;
    let ivl = rail1.natural_interval();
    let r1_start = rail1.evaluate_point(ivl.min())?;
    let r1_h = [r1_start.x, r1_start.y, r1_start.z, 1.0];
    let (Some(s_min), Some(s_max)) = (
        iso_min.cpts().first().copied().and_then(cpoint_homogeneous),
        iso_max.cpts().first().copied().and_then(cpoint_homogeneous),
    ) else {
        return Ok(false);
    };
    let (iso1, iso2) = if homogeneous_point_dist(r1_h, s_min) <= homogeneous_point_dist(r1_h, s_max)
    {
        (&iso_min, &iso_max)
    } else {
        (&iso_max, &iso_min)
    };
    Ok(curves_match_param_within_tol(r1_nurb, iso1, approx_tol_3d)?
        && curves_match_param_within_tol(r2_nurb, iso2, approx_tol_3d)?)
}

/// Whether `rail1` and `rail2` are proved to stay within `approx_tol_3d` of their linear
/// chord parameterization across `rail1`'s entire interval, matching a degree-1 ruled surface
/// reparameterized to `rail1`'s interval.
fn rails_match_linear_param(
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
) -> Result<bool> {
    let ivl = rail1.natural_interval();
    if !(ivl.length().is_finite() && ivl.length() > 0.0) {
        return Ok(false);
    }
    let (r1_a, r1_b) = (
        rail1.evaluate_point(ivl.min())?,
        rail1.evaluate_point(ivl.max())?,
    );
    let (r2_a, r2_b) = (
        rail2.evaluate_point(ivl.min())?,
        rail2.evaluate_point(ivl.max())?,
    );
    let knots = vec![ivl.min(), ivl.min(), ivl.max(), ivl.max()];
    let line1 = NurbCurve::new(
        vec![CPoint::from_point(r1_a), CPoint::from_point(r1_b)],
        1,
        knots.clone(),
    )?;
    let line2 = NurbCurve::new(
        vec![CPoint::from_point(r2_a), CPoint::from_point(r2_b)],
        1,
        knots,
    )?;
    Ok(
        curves_match_param_within_tol(rail1.nurb_ref()?, &line1, approx_tol_3d)?
            && curves_match_param_within_tol(rail2.nurb_ref()?, &line2, approx_tol_3d)?,
    )
}

/// Whether `rail1` and `rail2` are proved to stay parameter-synchronized (within
/// `approx_tol_3d`) with the rational surface of revolution built by
/// [`BSplineSurface::create_surf_of_revolution`] and affinely reparameterized to `rail1`'s
/// interval.
///
/// Cubic arc-length-parameterized rails traced on freeform/loft faces can pass `is_arc` while
/// differing from a rational quadratic revolution's `u`-parameterization by orders of magnitude
/// more than `approx_tol_3d`; taking the revolved shortcut in that case breaks rail trimming.
fn rails_match_revolve_param(
    k: &Kernel,
    ref_frame: &Axis2Placement,
    end_ang: f64,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
) -> Result<bool> {
    let ivl = rail1.natural_interval();
    let p1 = rail1.evaluate_point(ivl.min())?;
    let p2 = rail2.evaluate_point(ivl.min())?;
    let second = if p1.distance(p2) > EFF_ZERO {
        p2
    } else {
        p1 + ref_frame.z_axis()
    };
    let gen = BSplineCurve::create_line_segment(3, p1, second)?;
    let mut surface = BSplineSurface::create_surf_of_revolution(
        k,
        &gen,
        ref_frame.origin(),
        ref_frame.z_axis(),
        end_ang,
        false,
        None,
    )?;
    reparameterize_to_rail(&mut surface, rail1)?;
    if p1.distance(p2) > EFF_ZERO {
        rails_match_surface_iso_v(&surface, rail1, rail2, approx_tol_3d)
    } else {
        let uv_domain = surface.natural_uv_domain();
        let v_min = uv_domain.min().y;
        let sur = surface.get_or_create_gw_nurb()?;
        let iso = srf_tool::p1::extract_iso_crv(sur, v_min, NurbDirection::U)?;
        Ok(
            curves_match_param_within_tol(rail1.nurb_ref()?, &iso, approx_tol_3d)?
                && curves_match_param_within_tol(rail2.nurb_ref()?, &iso, approx_tol_3d)?,
        )
    }
}

/// Whether two lines' directions differ by more than `SM_EFF_ZERO_SQRT` (the sweep
/// test of the generators).
fn line_is_off(line_vector: Vec3, rail: &BSplineCurve) -> Result<bool> {
    if let Some((_, line_vector2)) = rail.is_line(ANALYTIC_SAMPLES, ANALYTIC_TOL)? {
        let angle = line_vector2.angle_between(line_vector)?;
        if angle > EFF_ZERO_SQRT {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `(sKnots, lMaxNumUniqueKnots - 2)` knots inserted evenly into a cross section
/// (the knot-equalising pass).
fn equalise_knots(arc: &mut BSplineCurve, max_unique: usize, op: &'static str) -> Result<()> {
    let num_new = max_unique
        .checked_sub(2)
        .ok_or_else(|| SolidError::invalid_input(op, "fewer than 2 unique knots"))?;
    if num_new == 0 {
        return Ok(());
    }
    let ivl = arc.natural_interval();
    let new_knots: Vec<f64> = (0..num_new)
        .map(|mm| ivl.evaluate((mm as f64 + 1.0) / (num_new as f64 + 1.0)))
        .collect();
    arc.insert_knots(&new_knots)
}

/// The most and fewest arcs among a round's exact circular sections (WR-711; not
/// upstream): a circle of fewer arcs is built again as the most.
struct ArcCounts {
    on: bool,
    most: usize,
    fewest: usize,
}

impl ArcCounts {
    const fn new(on: bool) -> Self {
        Self {
            on,
            most: 0,
            fewest: usize::MAX,
        }
    }

    /// The arcs of a section that is a rational quadratic circle (degree 2, one arc
    /// per span), `None` for another section (a point, an interpolating cubic).
    fn arcs_of(section: &BSplineCurve) -> Result<Option<usize>> {
        if section.degree()? != 2 {
            return Ok(None);
        }
        Ok(section.number_of_unique_knots()?.checked_sub(1))
    }

    fn note(&mut self, section: &BSplineCurve) -> Result<()> {
        if self.on {
            if let Some(n) = Self::arcs_of(section)? {
                self.most = self.most.max(n);
                self.fewest = self.fewest.min(n);
            }
        }
        Ok(())
    }

    const fn differ(&self) -> bool {
        self.on && self.most > self.fewest
    }
}

/// WR-711 (not upstream): each point section of
/// a round of exact circles (where its rails meet, upstream's degree 1 point curve)
/// becomes the circle nearest it along the rails collapsed onto its point, the same
/// arcs and weights. The point is the limit of the circles beside it; as a point curve
/// its weights were 1 where theirs are `cos(a/4)`, and the skin's weights swung between
/// them (a variable round that ends in a point was 3.4e-4 off its balls, 8.1e-5 with
/// the circle's).
/// Returns whether a point was replaced.
fn collapse_point_sections(sections: &mut [BSplineCurve], params: &[f64]) -> Result<bool> {
    let mut collapsed = false;
    let is_circle = |c: &BSplineCurve| ArcCounts::arcs_of(c).map(|n| n.is_some());
    for i in 0..sections.len() {
        let Some(section) = sections.get(i) else {
            continue;
        };
        if section.degree()? != 1 || section.number_control_points()? != 2 {
            continue;
        }
        let (start, _) = section.control_point(ControlPointForm::EuclideanRational, 0)?;
        let (end, _) = section.control_point(ControlPointForm::EuclideanRational, 1)?;
        if start != end {
            continue;
        }
        let at = params.get(i).copied().unwrap_or_default();
        let mut nearest: Option<(f64, usize)> = None;
        for (j, (c, &t)) in sections.iter().zip(params).enumerate() {
            if is_circle(c)? && nearest.is_none_or(|(d, _)| (t - at).abs() < d) {
                nearest = Some(((t - at).abs(), j));
            }
        }
        let Some(mut circle) = nearest.and_then(|(_, j)| sections.get(j).cloned()) else {
            continue;
        };
        for j in 0..circle.number_control_points()? {
            let (_, w) = circle.control_point(ControlPointForm::EuclideanRational, j)?;
            circle.set_control_point(ControlPointForm::EuclideanRational, j, start, w)?;
        }
        if let Some(slot) = sections.get_mut(i) {
            *slot = circle;
            collapsed = true;
        }
    }
    Ok(collapsed)
}

/// Two equal quadratic arcs meet with a common tangent, but interpolating
/// their homogeneous control points along the rails can kink that join as
/// the section shrinks to a point. Make the join C1 in homogeneous space.
///
/// For sections with equal arc weights and a unit join weight, scale the
/// first arc's homogeneous points by (1, w, w²), the second's
/// by (w², w, 1). Each geometric progression just reparameterises its arc
/// (scales t/(1-t)), leaving both rails fixed. The three inner weights
/// are now all w². The join bisects its neighbours in all four coordinates,
/// a linear relation preserved by the skin between stations (#3750).
fn smooth_two_arc_sections(k: &Kernel, sections: &mut [BSplineCurve]) -> Result<()> {
    const OP: &str = "blend::fillet_standard_solver::p1::smooth_two_arc_sections";
    let form = ControlPointForm::EuclideanRational;
    for section in sections.iter() {
        k.check_cancelled(OP)?;
        if ArcCounts::arcs_of(section)? != Some(2) || section.number_control_points()? != 5 {
            return Ok(());
        }
        let (_, first_weight) = section.control_point(form, 1)?;
        let (_, join_weight) = section.control_point(form, 2)?;
        let (_, second_weight) = section.control_point(form, 3)?;
        if first_weight != second_weight || join_weight != 1.0 {
            return Ok(());
        }
    }
    for section in sections {
        k.check_cancelled(OP)?;
        let (_, w) = section.control_point(form, 1)?;
        for i in 1..4 {
            let (point, _) = section.control_point(form, i)?;
            section.set_control_point(form, i, point, w * w)?;
        }
    }
    Ok(())
}

/// The cross section at `index` of the array upstream indexes unchecked.
fn section_mut<'a>(
    sections: &'a mut [Option<BSplineCurve>],
    index: usize,
    op: &'static str,
) -> Result<&'a mut Option<BSplineCurve>> {
    sections
        .get_mut(index)
        .ok_or_else(|| SolidError::invalid_input(op, "cross section index out of range"))
}

/// The cross boundary derivative surface at one end of a skin: the ruled surface from
/// the end cross section to its copy scaled, translated and rotated onto the rail
/// tangents `start` / `end` (`CreateByScaleTransRot`), over `[curve interval] x [0, 1]`
/// (the domain status returned, WR-661; upstream ignores it).
fn deriv_surface(gen_curve: &BSplineCurve, start: Vec3, end: Vec3) -> Result<BSplineSurface> {
    let new_curve = gen_curve.create_by_scale_trans_rot(start, end, 0.0)?;
    let mut surf = BSplineSurface::create_ruled_surface(gen_curve, &new_curve, SurfParamType::U)?;
    let crv_ivl = gen_curve.natural_interval();
    let uv_min = Point2::new(crv_ivl.min(), 0.0);
    let uv_max = Point2::new(crv_ivl.max(), 1.0);
    // (status ignored upstream)
    // fork 66b02de passes this on (SER)
    surf.adjust_step_uv_domain(&Extent2d::from_points(uv_min, uv_max))?;
    Ok(surf)
}

/// The first derivative at `t` of a B-spline curve (`Evaluate(t, 1, TRUE, sPV)`,
/// `SmBSplineCurve.h` default `bNonZeroTangents = FALSE`).
fn tangent_at(c: &BSplineCurve, t: f64, op: &'static str) -> Result<Vec3> {
    c.evaluate(t, 1, true, false)?
        .get(1)
        .copied()
        .ok_or_else(|| defect(op, ONE_DERIVATIVE))
}

/// Inserts the mid knots of the first and last spans of `rail1` into both rails (the
/// G1 continuity set-up of the generators; statuses returned, WR-661; upstream
/// ignores them).
fn insert_end_span_knots(
    rail1: &mut BSplineCurve,
    rail2: &mut BSplineCurve,
    op: &'static str,
) -> Result<()> {
    // (statuses ignored upstream)
    // fork 66b02de passes this on (SER)
    let knts = rail1.knots(None)?.0;
    let n = knts.len();
    let start_knot_mid = (knot(&knts, 0, op)? + knot(&knts, 1, op)?) / 2.0;
    rail1.insert_one_knot(start_knot_mid, 1)?;
    rail2.insert_one_knot(start_knot_mid, 1)?;
    let end_knot_mid = (knot(&knts, sub(n, 2, op)?, op)? + knot(&knts, sub(n, 1, op)?, op)?) / 2.0;
    rail1.insert_one_knot(end_knot_mid, 1)?;
    rail2.insert_one_knot(end_knot_mid, 1)?;
    Ok(())
}

/// The ruled or revolved fillet surface reparameterised to the rail's interval by
/// `[0, 1]`.
fn reparameterize_to_rail(surface: &mut BSplineSurface, rail1: &BSplineCurve) -> Result<()> {
    let ivl = rail1.natural_interval();
    let domain = Extent2d::from_points(Point2::new(ivl.min(), 0.0), Point2::new(ivl.max(), 1.0));
    surface.reparameterize(&domain)
}

/// Makes the first interior control point row next to a `u` side that is
/// (approximately) singular exactly equal when its end points are within the zone
/// tolerance (`[B597]` of `SmCircularCrossSectionFSG::CreateSurfaceFromCurves`).
fn equalise_singular_rows(
    k: &Kernel,
    surface: BSplineSurface,
    op: &'static str,
) -> Result<BSplineSurface> {
    let surface = Surface::from(surface);
    let sing = u64::from(surface.get_singularities(k, false, false)?.approx_singular);
    let tol = zone_tol_3d(k, &surface)?;
    let SurfaceKind::BSpline(mut surface) = surface.into_kind() else {
        return Err(defect(
            op,
            "a surface made from a B-spline surface stays one",
        ));
    };
    let (num_u, num_v) = match surface.gw_nurb() {
        Some(s) => {
            let ix = s.indices();
            (add(ix.n, 1, op)?, add(ix.m, 1, op)?)
        }
        None => {
            return Err(defect(
                op,
                "the skinned surface is made from its NURB (from_gw_nurb)",
            ))
        }
    };
    for (side, idx_u) in [(SS_UMIN, Some(1)), (SS_UMAX, num_u.checked_sub(2))] {
        if sing & side == 0 {
            continue;
        }
        // First interior row.
        let idx_u =
            idx_u.ok_or_else(|| SolidError::invalid_input(op, "fewer than 2 control rows"))?;
        let last_v = sub(num_v, 1, op)?;
        let form = ControlPointForm::EuclideanRational;
        let (mut pt1, mut w1) = surface.control_point(form, idx_u, 0)?;
        let (pt2, w2) = surface.control_point(form, idx_u, last_v)?;
        if pt2.closer_than(tol, pt1) {
            pt1 = (pt1 + pt2) / 2.0; // Make sure they're exactly the same.
            w1 = (w1 + w2) / 2.0;
            for ii in 0..num_v {
                // (status ignored upstream)
                // fork 66b02de passes this on (SER)
                surface.set_control_point(form, idx_u, ii, pt1, w1)?;
            }
        }
    }
    Ok(surface)
}

/// Not upstream (WR-20446): makes a skin C1 across its seam when its first and last sections
/// are one section (a round closing smoothly on itself along a closed edge). Upstream skins
/// the ring as an open strip, so the rows next to its two ends come from independent end
/// conditions and the ring kinks across its seam, which an offset opens into a gap of the
/// distance times the kink. The last row is set to the first (a move within the zone
/// tolerance, rail ends included) and each interior column's end legs to one derivative, the
/// span-weighted mean of the two, which moves both rows next to the seam by the same, least
/// amount. In homogeneous form, with equal end weights, so the projection is C1 too. The rail
/// columns' legs are left as they are: the gate holds them C1 within the zone tolerance.
///
/// Left alone where the end rows differ by more than the zone tolerance, where a `u` side is
/// singular (`[B597]` has made its first interior row one point), where a rail closes at a
/// corner or is not C1 across the seam, or where the surface would move by more than
/// `approx_tol_3d` next to the seam (an interior far from C1 is not this defect).
fn equalise_closed_seam_rows(
    k: &Kernel,
    surface: BSplineSurface,
    approx_tol_3d: f64,
    op: &'static str,
) -> Result<BSplineSurface> {
    let num_u = surface.number_control_points(SurfParamType::U);
    let num_v = surface.number_control_points(SurfParamType::V);
    let degree = surface.degree(SurfParamType::U);
    let (knots, mults) = surface.knots(SurfParamType::U, None)?;
    let clamped = mults.first() == Some(&(degree + 1)) && mults.last() == Some(&(degree + 1));
    if num_u < 4 || num_v < 2 || knots.len() < 2 || !clamped {
        return Ok(surface);
    }
    let last = num_u - 1;
    let h0 = knot(&knots, 1, op)? - knot(&knots, 0, op)?;
    let h1 = knot(&knots, knots.len() - 1, op)? - knot(&knots, knots.len() - 2, op)?;
    let whole = Surface::from(surface);
    let tol = zone_tol_3d(k, &whole)?;
    let singular = u64::from(whole.get_singularities(k, false, false)?.approx_singular);
    let SurfaceKind::BSpline(surface) = whole.into_kind() else {
        return Err(defect(
            op,
            "a surface made from a B-spline surface stays one",
        ));
    };
    if singular & (SS_UMIN | SS_UMAX) != 0 {
        return Ok(surface);
    }
    let home = ControlPointForm::HomogeneousRational;
    let euclid = ControlPointForm::EuclideanRational;
    let leg = |s: &BSplineSurface, i: usize, j: usize| -> Result<(Vec3, f64)> {
        let (a, wa) = s.control_point(home, i, j)?;
        let (b, wb) = s.control_point(home, i + 1, j)?;
        Ok((b - a, wb - wa))
    };
    for j in 0..num_v {
        let (p0, w0) = surface.control_point(euclid, 0, j)?;
        let (pn, wn) = surface.control_point(euclid, last, j)?;
        if !p0.closer_than(tol, pn) || (w0 - wn).abs() > EFF_ZERO * w0.abs().max(1.0) {
            return Ok(surface);
        }
    }
    let max_turn = crate::math::det::sin(crate::geom::tol::ANG_TOL_RAD);
    for j in [0, num_v - 1] {
        let (p0, _) = surface.control_point(euclid, 0, j)?;
        let (p1, _) = surface.control_point(euclid, 1, j)?;
        let (pm, _) = surface.control_point(euclid, last - 1, j)?;
        let (pn, _) = surface.control_point(euclid, last, j)?;
        let (ea, eb) = (p1 - p0, pn - pm);
        let turn = ea.cross(eb).length() / (ea.length() * eb.length());
        if turn.is_nan() || turn > max_turn || ea.dot(eb) <= 0.0 {
            return Ok(surface);
        }
        let (a, wa) = leg(&surface, 0, j)?;
        let (b, wb) = leg(&surface, last - 1, j)?;
        let (a, wa, b, wb) = (a / h0, wa / h0, b / h1, wb / h1);
        if (a - b).length() > tol / h0.min(h1)
            || (wa - wb).abs() > EFF_ZERO_SQRT * wa.abs().max(1.0)
        {
            return Ok(surface);
        }
    }
    let start = (0..num_v)
        .map(|j| surface.control_point(home, 0, j))
        .collect::<Result<Vec<_>>>()?;
    let mut edited = surface.clone();
    let mut largest: f64 = 0.0;
    for (j, &(p, w)) in start.iter().enumerate() {
        edited.set_control_point(home, last, j, p, w)?;
    }
    for (j, &(p, w)) in start.iter().enumerate().take(num_v - 1).skip(1) {
        let (a, wa) = leg(&surface, 0, j)?;
        let (b, wb) = leg(&surface, last - 1, j)?;
        let d = (a + b) / (h0 + h1);
        let dw = (wa + wb) / (h0 + h1);
        for (i, q, wq) in [
            (1, p + d * h0, w + dw * h0),
            (last - 1, p - d * h1, w - dw * h1),
        ] {
            let (old, _) = surface.control_point(euclid, i, j)?;
            largest = largest.max((old - q / wq).length());
            edited.set_control_point(home, i, j, q, wq)?;
        }
    }
    // With the weights all but unchanged, the surface moves about no more than its control
    // points; past the fit tolerance, measure it over the spans the moved rows reach.
    if largest > approx_tol_3d
        && seam_edit_moves(k, &surface, &edited, &knots, degree)? > approx_tol_3d
    {
        return Ok(surface);
    }
    Ok(edited)
}

/// How far `edited` lies from `skin` over the first and last `degree` `u` spans (`knots` the
/// distinct `u` knots), sampled eight times in each of those spans and in each `v` span.
fn seam_edit_moves(
    k: &Kernel,
    skin: &BSplineSurface,
    edited: &BSplineSurface,
    knots: &[f64],
    degree: usize,
) -> Result<f64> {
    let (v_knots, _) = skin.knots(SurfParamType::V, None)?;
    if v_knots.len() < 2 {
        return Ok(f64::INFINITY);
    }
    let eighths = |lo: f64, hi: f64| (0..=8).map(move |a| lo + (hi - lo) * f64::from(a) / 8.0);
    let mut vs = Vec::new();
    for pair in v_knots.windows(2) {
        let &[lo, hi] = pair else { continue };
        vs.extend(eighths(lo, hi));
    }
    let (before, after) = (Surface::from(skin.clone()), Surface::from(edited.clone()));
    let spans = knots.len().saturating_sub(1);
    let mut worst: f64 = 0.0;
    for (s, pair) in knots.windows(2).enumerate() {
        if s >= degree && s + degree < spans {
            continue;
        }
        let &[lo, hi] = pair else { continue };
        for u in eighths(lo, hi) {
            for &v in &vs {
                let uv = Point2::new(u, v);
                let gap = before.evaluate_point(k, uv)? - after.evaluate_point(k, uv)?;
                worst = worst.max(gap.length());
            }
        }
    }
    Ok(worst)
}

impl CircularCrossSectionFsg {
    /// `GetFilletSurfaceGeneratorType`.
    #[must_use]
    pub const fn generator_type(&self) -> FilletSurfaceGeneratorType {
        FilletSurfaceGeneratorType::Circular
    }

    /// `GetTolPercentRadius`.
    #[must_use]
    pub const fn tol_percent_radius(&self) -> f64 {
        self.tol_percent_radius
    }

    /// `GetApproximateArcs`.
    #[must_use]
    pub const fn approximate_arcs(&self) -> bool {
        self.approximate_arcs
    }

    /// `SmCircularCrossSectionFSG::CreateSurfaceFromCurves`: a circular arc about the
    /// centre line from `rail1` to `rail2` at every unique knot of `rail1` (the rails
    /// first get knots until they have four; all three curves are synchronised when
    /// the rails' knot counts differ): a point curve where the rails meet within
    /// `approx_tol_3d`, none where the two radii differ by more than a tenth, an arc
    /// patched onto the rails (end points moved, or an interpolating blend curve) where
    /// they differ slightly; approximated arcs get equal knot vectors in a second pass.
    /// The surface is the ruled surface between the end sections when the centre line
    /// is a degree 1 line and no rail is a line in another direction, the surface of
    /// revolution of the first section when all three curves are coaxial arcs with the
    /// same sweep, else a skin through all sections along both rails (with cross
    /// boundary derivative surfaces from the rail tangents for `need_g1_continuity`),
    /// whose first interior control rows at singular `u` sides are made equal.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a zero radius, a zero or straight arc angle, too few sections, or
    /// a knot insertion that adds no knot; `SM_ERR_INVALID_INPUT` from `Unitize`; those
    /// of the curve and surface constructions; [`SolidError::InvalidInput`] where
    /// upstream indexes past its cross sections (a second pass for a ruled or revolved
    /// surface), and for an `approx_tol_3d` that is not finite (before either rail is
    /// edited).
    ///
    /// `center_line` is upstream's `SmBSplineCurve & rCenterLine`: an `SmBSplineCurve`
    /// kind (B-spline, line, ellipse, hyperbola or parabola) whose `GetDegree`, `IsLine`,
    /// `IsArc`, `Evaluate` and `GetNaturalInterval` dispatch on that kind (an `SmLine`
    /// answers degree 1 and its own line whatever its NURB); the static knot
    /// synchronisation edits its NURB part. Another kind is
    /// [`SolidError::InvalidInput`] (upstream cannot bind it).
    pub fn create_surface_from_curves(
        &self,
        k: &Kernel,
        center_line: &mut Curve,
        rail1: &mut BSplineCurve,
        rail2: &mut BSplineCurve,
        approx_tol_3d: f64,
        need_g1_continuity: bool,
    ) -> Result<BSplineSurface> {
        // (the fork's order-1 `CreateSurfaceFromCurves`: the curves of a ball of constant
        // radius, an offset's edge or a corner's ease)
        self.create_surface_from_curves_of_balls(
            k,
            center_line,
            rail1,
            rail2,
            approx_tol_3d,
            need_g1_continuity,
            false,
        )
    }

    /// [`CircularCrossSectionFsg::create_surface_from_curves`] as the fork's
    /// `SmGnSectionFSG::CircleSurfaceFromCurves` (tangency-labs/smlib d2a6125, f2ec002,
    /// e9560e3; WR-685): `ball_radius_varies`, the solver's ball changes its radius along
    /// the centre line (a radius law, or a constant chord between faces whose angle
    /// changes). Each section is the circle
    /// along which the balls' envelope touches the ball, square to the centre line: where
    /// the ball's radius varies, its centre is the ball's centre moved along the centre
    /// line by `-r r'/|c'|` (the envelope's condition `<p - c, c'> = -r r'` on the ball
    /// `|p - c| = r`), `r` and `r'` read off the rails, which lie on the ball; at a
    /// constant radius it is the great circle.
    ///
    /// # Errors
    ///
    /// As [`CircularCrossSectionFsg::create_surface_from_curves`]; those of the rails'
    /// `Evaluate` with the flag.
    #[allow(clippy::fn_params_excessive_bools)]
    pub(crate) fn create_surface_from_curves_of_balls(
        &self,
        k: &Kernel,
        center_line: &mut Curve,
        rail1: &mut BSplineCurve,
        rail2: &mut BSplineCurve,
        approx_tol_3d: f64,
        need_g1_continuity: bool,
        ball_radius_varies: bool,
    ) -> Result<BSplineSurface> {
        const OP: &str = OP_CIRC;
        if !is_b_spline_kind(center_line) {
            return Err(SolidError::invalid_input(
                OP,
                "the centre line is not an SmBSplineCurve kind",
            ));
        }
        // A tolerance that is not finite decides no proximity test below (the rails' ends
        // would be moved together for a NaN one): refused before either rail is edited.
        if !approx_tol_3d.is_finite() {
            return Err(SolidError::invalid_input(
                OP,
                "the approximation tolerance is not finite",
            ));
        }
        let knots = rail1.knots(None)?.0;
        let knots2 = rail2.knots(None)?.0;

        // make sure all 3 curves have compatible knot vectors
        if knots2.len() != knots.len() {
            let cl = nurb_part_mut(center_line)?.ok_or(SolidError::invalid_input(
                OP,
                "the centre line is not an SmBSplineCurve kind",
            ))?;
            let mut rails = [
                core::mem::take(rail1),
                core::mem::take(rail2),
                core::mem::take(cl),
            ];
            let sync = BSplineCurve::synchronize_knots_of_curves(&mut rails, EFF_ZERO_SQRT);
            let [a, b, c] = rails;
            *rail1 = a;
            *rail2 = b;
            *cl = c;
            sync?;
        }

        // local array for cross section curves and parameters
        let mut cross_sections: Vec<Option<BSplineCurve>> = Vec::new();
        let mut parameters_of_cross_sections: Vec<f64> = Vec::new();

        // Surface creation requires 4 or more cross sections so add
        // some extra knots if needed.
        let knots = add_section_knots(rail1, rail2, knots, true, OP)?;

        // Where the rails meet at an end of the fillet (a degenerate corner whose cross
        // section is a point, or a trace that ends where the blend closes up), both rails
        // end at that one point (not upstream: tangency-labs/smlib@5fdefb9, WR-594). Each
        // rail is lifted from its own surface, so their ends differ by up to the
        // approximation tolerance. The cross sections below make a point section wherever
        // the rails are closer than that tolerance, at the first rail's point, and the
        // skinning then refuses the second rail for missing it (by more than `MODEL_TOL`)
        // or keeps a near pole. Ends closer than the tolerance are one point to that
        // tolerance: their midpoint lies within half of it of both.
        for end in 0..2 {
            let ivl = rail1.natural_interval();
            let t = if end == 0 { ivl.min() } else { ivl.max() };
            let end1 = rail1.evaluate_point(t)?;
            let end2 = rail2.evaluate_point(t)?;
            let one_point = end1.distance(end2) < approx_tol_3d;
            if !one_point {
                continue;
            }
            let meet = (end1 + end2) / 2.0;
            for rail in [&mut *rail1, &mut *rail2] {
                let idx = if end == 0 {
                    0
                } else {
                    rail.number_control_points()?
                        .checked_sub(1)
                        .ok_or_else(|| {
                            defect(OP, "a rail just evaluated at its ends has control points")
                        })?
                };
                let (_, w) = rail.control_point(ControlPointForm::EuclideanRational, idx)?;
                rail.set_control_point(ControlPointForm::EuclideanRational, idx, meet, w)?;
            }
        }

        // when center, rail1, and rail2 curves are parallel lines - NewSurf = RuledSurface
        // when center, rail1, and rail2 curves are arcs           - NewSurf = SurfaceOfRevolution
        // else                                                    - NewSurf = Skinned Surface
        let (sweep, revolve, arc) =
            circle_swept_or_revolved(k, center_line, rail1, rail2, approx_tol_3d)?;

        // track max/min number of knots in cross-section curves
        let mut max_num_unique_knots: usize = 0;
        let mut min_num_unique_knots: usize = 1_000_000;
        // the exact circles' most and fewest arcs (WR-711)
        let mut arcs = ArcCounts::new(!self.approximate_arcs);

        // for two passes - 1st pass allocate curves
        //                  2nd pass make all curve knot vectors compatible
        for kkk in 0..2 {
            // for every pRail1Curve->knot
            let mut ii = 1;
            while ii < knots.len() {
                // skip to end cross section curve for sweeps and revolves
                if ii > 1 && (sweep || revolve) {
                    ii = knots.len() - 1;
                }
                self.cross_section_at(
                    k,
                    kkk,
                    ii,
                    &knots,
                    center_line,
                    rail1,
                    rail2,
                    approx_tol_3d,
                    ball_radius_varies,
                    &mut cross_sections,
                    &mut parameters_of_cross_sections,
                    &mut max_num_unique_knots,
                    &mut min_num_unique_knots,
                    &mut arcs,
                )?;
                ii += 1;
            }

            // (exact circles of different arc counts take the most, WR-711)
            let second_pass = if self.approximate_arcs {
                max_num_unique_knots != min_num_unique_knots
            } else {
                arcs.differ()
            };
            if !second_pass {
                // only need 1 pass
                break;
            }
        }

        // In case we put blanks in:
        let mut sections: Vec<BSplineCurve> = Vec::new();
        let mut params: Vec<f64> = Vec::new();
        for (c, t) in cross_sections.into_iter().zip(parameters_of_cross_sections) {
            if let Some(c) = c {
                sections.push(c);
                params.push(t);
            }
        }

        // a point section takes the nearest circle's arcs and weights (WR-711)
        if arcs.on
            && collapse_point_sections(&mut sections, &params)?
            && arcs.most == 2
            && !ball_radius_varies
            && !self.mirror
            && !self.complement
        {
            smooth_two_arc_sections(k, &mut sections)?;
        }

        // when surface can be constructed as a ruled surface (linear center and rail curves)
        if sweep {
            let [start, .., end] = sections.as_slice() else {
                // [B448]
                return Err(SolidError::blend_trace(
                    OP,
                    TraceFailure::TooFewCrossSections {
                        sections: sections.len(),
                    },
                ));
            };
            let mut surface = BSplineSurface::create_ruled_surface(start, end, SurfParamType::U)?;
            reparameterize_to_rail(&mut surface, rail1)?;
            return Ok(surface);
        }
        if revolve {
            // when surface can be constructed as a surfaceOfRevolution
            let (Some(gen_curve), Some((ref_frame, _, _, end_ang))) = (sections.first(), &arc)
            else {
                // [B448] (`revolve` is set only with the centre line's arc)
                return Err(SolidError::blend_trace(
                    OP,
                    TraceFailure::TooFewCrossSections {
                        sections: sections.len(),
                    },
                ));
            };
            let mut surface = BSplineSurface::create_surf_of_revolution(
                k,
                gen_curve,
                ref_frame.origin(),
                ref_frame.z_axis(),
                *end_ang,
                false,
                None,
            )?;
            reparameterize_to_rail(&mut surface, rail1)?;
            return Ok(surface);
        }

        // build a skin surface to interpolate all crossSection curves and option end
        // crossTangent values
        let [first_section, .., last_section] = sections.as_slice() else {
            // [B448]
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::TooFewCrossSections {
                    sections: sections.len(),
                },
            ));
        };
        let mut deriv_surfs: [Option<BSplineSurface>; 2] = [None, None];

        // when asked for G1 continuity
        if need_g1_continuity {
            let ivl = center_line.natural_interval();
            // for NewSurface start and end boundaries
            for (kkk, slot) in deriv_surfs.iter_mut().enumerate() {
                // We need to provide cross-boundary derivative surface
                // for skinned-surface creation.
                let (gen_curve, t) = if kkk == 1 {
                    (last_section, ivl.max())
                } else {
                    (first_section, ivl.min())
                };

                // get railCurve endTangents
                let st = tangent_at(rail1, t, OP)?;
                // gwc:replaced one line to interpolate rail2Curve rather than CenterLine
                let end = tangent_at(rail2, t, OP)?;

                // save the crossTangent surface
                *slot = Some(deriv_surface(gen_curve, st, end)?);
            }

            // add a new knot in the NewSurface start/end intervals
            // to allow the newSurface to interpolate the computed crossTangent values
            insert_end_span_knots(rail1, rail2, OP)?;
        }

        // Build the Skinned Surface to interpolate crossSections and optional end Cross Tangents
        let [d0, d1] = &deriv_surfs;
        let opts = SkinnedSurfaceOptions {
            synchronized: false,
            cross_section_surf_param: SurfParamType::U,
            approx_tol: approx_tol_3d,
            rail1: Some(rail1),
            rail2: Some(rail2),
            rail1_used_as_spine_curve: false,
            intersections_with_rails: Some(&params),
            deriv_surfs: Some([d0.as_ref(), d1.as_ref()]),
            degree: 3,
            section_params: None,
            homogeneous_spacing: false,
        };
        let fillet_surface = BSplineSurface::create_skinned_surface(k, &sections, opts)?;

        // We have a case where the rail curves start off in the same direction,
        // because the surfaces are not only tangent at one end but also both locally
        // flat.  This means that the end control points of the first interior row of
        // control points will be identical.  However, the algorithm above creates
        // internal points on that first internal row that are not the same.  We fix this
        // by making them all the same.  This means that all of the u-derivatives at the
        // singularity will be parallel: that's legal and doesn't cause problems. [B597]
        let fillet_surface = equalise_singular_rows(k, fillet_surface, OP)?;
        equalise_closed_seam_rows(k, fillet_surface, approx_tol_3d, OP)
    }

    /// One cross section of `CreateSurfaceFromCurves` (the body of its loop over
    /// `jj` for the knot span ending at `ii`, pass `kkk`).
    fn cross_section_at(
        &self,
        k: &Kernel,
        kkk: usize,
        ii: usize,
        knots: &[f64],
        center_line: &Curve,
        rail1: &BSplineCurve,
        rail2: &BSplineCurve,
        approx_tol_3d: f64,
        ball_radius_varies: bool,
        cross_sections: &mut Vec<Option<BSplineCurve>>,
        parameters_of_cross_sections: &mut Vec<f64>,
        max_num_unique_knots: &mut usize,
        min_num_unique_knots: &mut usize,
        arcs: &mut ArcCounts,
    ) -> Result<()> {
        const OP: &str = OP_CIRC;
        // for lNumBetween count locations between knot points
        // ok for lNumBetween == 0
        let num_between: usize = 0;
        for jj in 0..=num_between + 1 {
            let k0 = knot(knots, ii - 1, OP)?;
            let k1 = knot(knots, ii, OP)?;
            let t = if jj == 0 {
                k0
            } else if jj == num_between + 1 {
                k1
            } else {
                k0 + jj as f64 * (k1 - k0) / (num_between as f64 + 1.0)
            };

            if jj == 0 && ii != 1 {
                continue; // Only do first point first time through
            }
            // Compute the knot index
            let knot_index = if jj == 0 && ii == 1 { 0 } else { ii };

            // get center, rail1, rail2 points for dT
            let cent_pv = center_line.evaluate(k, t, 1, true, false)?;
            // the fork's `CircleSurfaceFromCurves` (WR-685): the rails' points and tangents,
            // and the section the circle along which the balls' envelope touches the ball,
            // square to the centre line
            let tangent = |pv: &[Vec3]| match *pv {
                [p, d, ..] => Ok((p, d)),
                _ => Err(defect(OP, ONE_DERIVATIVE)),
            };
            let (mut cent, cent_d) = tangent(&cent_pv)?;
            let (p1, d1) = tangent(&rail1.evaluate(t, 1, true, false)?)?;
            let (p2, d2) = tangent(&rail2.evaluate(t, 1, true, false)?)?;
            let mut v1 = p1 - cent;
            let mut v2 = p2 - cent;
            let speed = cent_d.length();
            if ball_radius_varies
                && speed > EFF_ZERO
                && v1.length() > EFF_ZERO
                && v2.length() > EFF_ZERO
            {
                let r1 = v1.length();
                let r2 = v2.length();
                let rate = 0.5 * (v1.dot(d1 - cent_d) / r1 + v2.dot(d2 - cent_d) / r2);
                let along = cent_d / speed;
                cent += along * (-0.5 * (r1 + r2) * rate / speed);
                v1 = p1 - cent;
                v2 = p2 - cent;
            }

            // when railCurve samplePoints are close together - make a degenerate cross section curve.
            // Not upstream (T-7758): exact arcs are skinned with the rails, which must meet each
            // section's ends to `MODEL_TOL`; a point section at the first rail's point misses the
            // second rail by the rails' gap. Where that gap is more than `MODEL_TOL` (a round
            // fading out at a tangent end, its first steps a few hundredths of a micron to a few
            // microns wide) the section is the arc, however short; only approximated arcs, which
            // the skinning does not hold to the rails so, take a point there.
            let gap = p1.distance(p2);
            if gap < approx_tol_3d
                && (gap <= crate::nurbs::math::MODEL_TOL || self.approximate_arcs)
            {
                if kkk == 0 {
                    // Create Degenerate Point curve for each dT value on Rail1
                    let arc = BSplineCurve::create_point_curve(p1)?; /* parameterized from 0 to 1 */

                    // track max/min cross section unique knot count
                    let num_ctrl_pts = arc.number_of_unique_knots()?;
                    *max_num_unique_knots = (*max_num_unique_knots).max(num_ctrl_pts);
                    *min_num_unique_knots = (*min_num_unique_knots).min(num_ctrl_pts);

                    // accumulate cross section curve and parameter value
                    parameters_of_cross_sections.push(t);
                    cross_sections.push(Some(arc));
                } else if self.approximate_arcs {
                    // Insert knots into degenerate Curve until UniqueKnotCount = MaxNumUniqueKnots
                    let arc = section_mut(cross_sections, knot_index, OP)?
                        .as_mut()
                        .ok_or_else(|| SolidError::invalid_input(OP, "NULL cross section"))?;
                    equalise_knots(arc, *max_num_unique_knots, OP)?;
                }
                continue;
            }

            // else the the railCurve points are far appart.
            // build and add a circular arc to the cross section array.
            let radius1 = v1.length();
            let radius2 = v2.length();

            // Check for case of zero radius on interior of surface
            if radius1 < EFF_ZERO || radius2 < EFF_ZERO {
                // Zero radius cross-section curve
                let radius = if radius1 < EFF_ZERO { radius1 } else { radius2 };
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::RadiusVanishes { radius },
                ));
            } else if (radius1 - radius2).abs() > radius1 / 10.0 {
                // skip adding a cross section for this parameter value
                // But put something into the arrays (on 1st pass), to keep the indexing correct. [B663]
                if kkk == 0 {
                    parameters_of_cross_sections.push(t);
                    cross_sections.push(None);
                }
                continue;
            }

            // get the CCW angle from sV1 to sV2
            let v1 = v1.unitize()?;
            let v2 = v2.unitize()?;
            let mut z_vec = v1.cross(v2).unitize()?;
            let angle = z_vec.ccw_angle_between(v1, v2)?;

            // quit for zero and 180 angles
            if angle.abs() < EFF_ZERO_SQRT || angle.abs() > PI - EFF_ZERO_SQRT {
                // Tangent or Degenerate Angle for cross-section curve
                let failure = if angle.abs() < EFF_ZERO_SQRT {
                    SolverFailure::SweepAngleTooSmall { angle }
                } else {
                    SolverFailure::SweepAngleNearHalfTurn { angle }
                };
                return Err(SolidError::blend_solver(OP, failure));
            }

            // negate normal for neg angles and recompute CCW angle
            if angle < 0.0 {
                z_vec = -z_vec;
            }
            let mut angle = z_vec.ccw_angle_between(v1, v2)?;
            if angle < EFF_ZERO {
                // Can't happen ??
                return Err(SolidError::blend_solver(
                    OP,
                    SolverFailure::SweepAngleTooSmall { angle },
                ));
            }

            // make unitNormal coordinate system
            let mut y_vec = z_vec.cross(v1);
            let x_vec = y_vec.cross(z_vec);

            // when asked - make complementary circle
            if self.complement {
                y_vec = -y_vec;
                angle = 2.0 * PI - angle;
            }

            // make coordinate system object
            let x_vec = x_vec.unitize()?;
            let y_vec = y_vec.unitize()?;
            let mut placement = Axis2Placement::default();
            placement.set_canonical(cent, x_vec, y_vec)?;

            let mut arc: Option<BSplineCurve> = None;
            // when approximating arcs
            if self.approximate_arcs {
                if kkk == 0 {
                    // on the 1st pass - make an arc, track the min/max number of Unique knots
                    let a = BSplineCurve::approximate_arc(
                        3,
                        None,
                        &placement,
                        radius1,
                        0.0,
                        angle * 180.0 / PI,
                        self.tol_percent_radius,
                    )?;

                    // track max/min number of unique knots
                    let num_knots = a.number_of_unique_knots()?;
                    *max_num_unique_knots = (*max_num_unique_knots).max(num_knots);
                    *min_num_unique_knots = (*min_num_unique_knots).min(num_knots);
                    arc = Some(a);
                } else if (radius1 - radius2).abs() < approx_tol_3d {
                    // on 2nd pass with equal gapVector radii
                    // get current arc and uniqueKnot count
                    let slot = section_mut(cross_sections, knot_index, OP)?;
                    let Some(current) = slot.as_ref() else {
                        continue;
                    };
                    let num_unique_knots = current.number_of_unique_knots()?;

                    // when needed - replace pArc with a new Arc with appropriate number of knots
                    if num_unique_knots == *max_num_unique_knots {
                        // Not upstream (WR-21288): a section that already has the most
                        // knots is kept as the 1st pass made it, mirrored already. Upstream
                        // mirrors it again below, back to the unmirrored arc; only a
                        // section built again here is mirrored.
                        continue;
                    }
                    let max_ctrl_pts = add(*max_num_unique_knots, 2, OP)? as u64;
                    *slot = Some(BSplineCurve::approximate_arc(
                        3,
                        Some(max_ctrl_pts),
                        &placement,
                        radius1,
                        0.0,
                        angle * 180.0 / PI,
                        self.tol_percent_radius,
                    )?);
                } else {
                    // on 2nd pass with unequal gapVector radii
                    // Do need to fix knot vector of blend
                    let Some(current) = section_mut(cross_sections, knot_index, OP)?.as_mut()
                    else {
                        continue;
                    };
                    equalise_knots(current, *max_num_unique_knots, OP)?;
                    continue;
                }
            } else if kkk == 0 {
                // not approximating arcs: 1st pass build a circular segment
                arc = Some(BSplineCurve::create_circle_segment(
                    3,
                    &placement,
                    radius1,
                    0.0,
                    angle * 180.0 / PI,
                    NurbCircleParam::Quadratic,
                )?);
            } else {
                // 2nd pass of exact circles (WR-711): a circle of fewer arcs than the
                // most is built again as that many equal arcs, tweaked and mirrored as
                // on the 1st pass
                let slot = section_mut(cross_sections, knot_index, OP)?;
                let Some(current) = slot.as_ref() else {
                    continue;
                };
                if ArcCounts::arcs_of(current)?.is_none_or(|n| n >= arcs.most) {
                    continue;
                }
                let mut a = BSplineCurve::create_circle_segment_min_arcs(
                    3,
                    &placement,
                    radius1,
                    0.0,
                    angle * 180.0 / PI,
                    NurbCircleParam::Quadratic,
                    arcs.most,
                )?;
                if (radius1 - radius2).abs() > 1.0e-8 {
                    a.edit_end_point(p1, true, None)?;
                    a.edit_end_point(p2, false, None)?;
                }
                if self.mirror {
                    let mut mirror = Axis2Placement::default();
                    mirror.set_canonical(p1, (p2 - p1).unitize()?, z_vec.unitize()?)?;
                    a = a.create_mirror_curve(&mirror)?;
                }
                *slot = Some(a);
                continue;
            }

            // on 1st pass - See if we have a non-circle case
            if kkk == 0 && (radius1 - radius2).abs() > 1.0e-8 {
                let a = arc.as_mut().ok_or_else(|| defect(OP, FIRST_PASS_ARC))?;
                // Tweak arc or create a blend curve using railPoints and current pArc tangents
                // to interpolate the railCurve sample points
                let ivl = a.natural_interval();
                let start_tan = tangent_at(a, ivl.min(), OP)?;
                let end_tan = tangent_at(a, ivl.max(), OP)?;
                let points = [p1, p2];
                let mut vectors = [start_tan, end_tan];

                // Here either tweak the arc a little by moving the ends or
                // create an interpolating curve.
                if (radius1 - radius2).abs() < approx_tol_3d * 4.0 {
                    // move the arc endPoints to lie directly on the rail curves
                    a.edit_end_point(p1, true, None)?;
                    a.edit_end_point(p2, false, None)?;
                } else {
                    // replace the circular arc with an interpolating curve
                    BSplineCurve::fair_blend_curve_derivatives(&points, &mut vectors, None, false)?;
                    arc = Some(BSplineCurve::create_interpolating_curve(
                        ParamMethod::Uniform,
                        3,
                        3,
                        &points,
                        &vectors,
                        None,
                        true,
                    )?);
                }
            }

            // When asked - mirror the cross section
            if self.mirror {
                let mirror_x_axis = (p2 - p1).unitize()?;
                let z_vec = z_vec.unitize()?;
                let mut mirror = Axis2Placement::default();
                mirror.set_canonical(p1, mirror_x_axis, z_vec)?;
                if kkk == 1 {
                    let slot = section_mut(cross_sections, knot_index, OP)?;
                    let current = slot
                        .as_ref()
                        .ok_or_else(|| SolidError::invalid_input(OP, "NULL cross section"))?;
                    *slot = Some(current.create_mirror_curve(&mirror)?);
                } else {
                    let a = arc.as_ref().ok_or_else(|| defect(OP, FIRST_PASS_ARC))?;
                    arc = Some(a.create_mirror_curve(&mirror)?);
                }
            }

            // accumulate the cross section curves
            if kkk == 0 {
                if let Some(a) = &arc {
                    arcs.note(a)?;
                }
                parameters_of_cross_sections.push(t);
                cross_sections.push(arc);
            }
        }
        Ok(())
    }
}

/// A surface and its UV curve along a rail (`pSurf1`, `pUV1` of a generator's
/// `CreateSurface`).
#[derive(Debug, Clone, Copy)]
pub struct RailSurface<'a> {
    /// The surface the rail lies on.
    pub surface: Option<&'a Surface>,
    /// The rail's UV curve on it (its `x`, `y` are the UV point).
    pub uv_curve: Option<&'a BSplineCurve>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// Fork 66b02de (the rail end-span knots: `SER( pRail2->InsertOneKnot(..) )`): the
    /// second rail runs over another parameter range, so the first rail's span middle
    /// is not inside it. Upstream drops the failed insertion and the rails go on out of
    /// step; the error is returned (WR-661).
    #[test]
    fn end_span_knots_return_a_failed_insertion() {
        let rails = || {
            let r1 = BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap();
            let mut r2 = BSplineCurve::create_line_segment(3, Vec3::Y, Vec3::X + Vec3::Y).unwrap();
            r2.edit_parameterization(&Extent1d::from_min_max(10.0, 11.0))
                .unwrap();
            (r1, r2)
        };
        let (mut r1, mut r2) = rails();
        let expected = r2.clone().insert_one_knot(0.5, 1).unwrap_err();
        assert_eq!(
            insert_end_span_knots(&mut r1, &mut r2, "test").unwrap_err(),
            expected
        );
    }

    /// An edge extended past both ends by its own length comes round to its other end when it is a
    /// ring with a notch cut out of it. That of a C or a short arc stops before it gets there, and
    /// a wave's runs away from it. A whole ring has no other end.
    #[test]
    fn only_a_notched_ring_comes_round_to_its_other_end() {
        use crate::primitive::api_curves::create_arc;

        let k = Kernel::default();
        let extended = |edge: BSplineCurve| {
            let ivl = edge.natural_interval();
            let mut run_on = edge.clone();
            for t in [ivl.min() - ivl.length(), ivl.max() + ivl.length()] {
                run_on = run_on
                    .create_extended_curve(t, ContinuityType::CInfinity, true)
                    .unwrap()
                    .unwrap();
            }
            (Curve::from(edge), run_on)
        };
        let arc = |from, to| create_arc(Point3::new(2.0, -3.0, 5.0), 11.0, from, to).unwrap();
        let wave = BSplineCurve::create_canonical(&crate::nurbs::b_spline_curve::CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &[
                Vec3::ZERO,
                Vec3::new(4.0, 3.0, 0.0),
                Vec3::new(9.0, -3.0, 1.0),
                Vec3::new(13.0, 0.0, 2.0),
            ],
            form: crate::nurbs::b_spline_curve::BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: crate::nurbs::b_spline_curve::KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        for (name, edge, round) in [
            ("a narrow notch", arc(12.0, 341.0), true),
            ("a wide notch", arc(-20.0, 260.0), true),
            ("a C", arc(-20.0, 210.0), false),
            ("a short arc", arc(10.0, 55.0), false),
            ("a whole ring", arc(0.0, 360.0), false),
            ("a wave", wave, false),
        ] {
            let (edge, run_on) = extended(edge);
            assert_eq!(
                comes_round(&k, &edge, &run_on, 1e-3).unwrap(),
                round,
                "{name}"
            );
        }
    }

    #[test]
    fn a_cancelled_runout_stops_before_reading_any_sections() {
        use crate::kernel::CancelToken;

        let token = CancelToken::new();
        token.cancel();
        let mut k = Kernel::default();
        k.set_cancel_token(token);
        let section = BSplineCurve::create_line_segment(3, Vec3::ZERO, Vec3::X).unwrap();
        assert!(matches!(
            smooth_two_arc_sections(&k, &mut [section]),
            Err(SolidError::Cancelled { .. })
        ));
    }

    #[test]
    fn two_arc_runout_smoothing_keeps_nonmatching_weights_unchanged() {
        use crate::nurbs::b_spline_curve::{BSplineCurveForm, CanonicalData, KnotType};

        let k = Kernel::default();
        let section = |weights: &[f64; 5]| {
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &[
                    Vec3::X,
                    Vec3::X + Vec3::Y,
                    Vec3::Y,
                    Vec3::Y - Vec3::X,
                    -Vec3::X,
                ],
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 2, 3],
                knots: &[0.0, 0.5, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(weights),
                trim: None,
            })
            .unwrap()
        };
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let equal_arcs = [1.0, w, 1.0, w, 1.0];
        for other in [[1.0, w, 1.0, 0.5, 1.0], [1.0, w, 0.9, w, 1.0]] {
            let mut sections = [section(&equal_arcs), section(&other)];
            smooth_two_arc_sections(&k, &mut sections).unwrap();
            assert_eq!(sections[0].canonical().unwrap().weights, equal_arcs);
            assert_eq!(sections[1].canonical().unwrap().weights, other);
        }
    }

    /// A closed skin over a ring whose rails close C1 (the section's end legs are equal), its
    /// interior column at `v = 1/2` with its first interior point moved off by `off`: six rows,
    /// cubic in `u` on equal end spans, three columns.
    fn closed_ring(off: f64) -> BSplineSurface {
        use crate::nurbs::srf_basic::Surface as NurbSurface;
        let ring = [
            (0.0, 0.0),
            (1.0, 0.0),
            (2.0, 5.0),
            (-2.0, 5.0),
            (-1.0, 0.0),
            (0.0, 0.0),
        ];
        let net = ring
            .iter()
            .enumerate()
            .map(|(i, &(x, y))| {
                (0..3)
                    .map(|j| {
                        let lift = if i == 1 && j == 1 { off } else { 0.0 };
                        CPoint::new(x, y + lift, f64::from(j), NOW)
                    })
                    .collect()
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        BSplineSurface::from_gw_nurb(&NurbSurface::new(net, 3, 2, u, v).expect("net"))
    }

    fn net_of(s: &BSplineSurface) -> Vec<(Point3, f64)> {
        let form = ControlPointForm::HomogeneousRational;
        (0..6)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| s.control_point(form, i, j).expect("point"))
            .collect()
    }

    /// WR-20446: a closed skin whose interior is far from C1 across its seam (the edit would
    /// move it far past the fit tolerance) is left exactly as it was; one off by 1e-7 is made
    /// C1 there, its rails untouched; one off by 3e-5 moves a control point 1.5e-5, past the
    /// 1e-5 tolerance, but the surface by less, so it is made C1 too.
    #[test]
    fn closed_seam_rows_are_equalised_only_within_the_fit_tolerance() {
        let k = Kernel::default();
        let far = closed_ring(1.0);
        let kept = equalise_closed_seam_rows(&k, far.clone(), 1e-5, "test").expect("kept");
        assert_eq!(net_of(&kept), net_of(&far));

        let near = closed_ring(1e-7);
        let made = equalise_closed_seam_rows(&k, near.clone(), 1e-5, "test").expect("made");
        let form = ControlPointForm::EuclideanRational;
        let pt = |s: &BSplineSurface, i, j| s.control_point(form, i, j).expect("point").0;
        let start = pt(&made, 1, 1) - pt(&made, 0, 1);
        let end = pt(&made, 5, 1) - pt(&made, 4, 1);
        assert!((start - end).length() <= 1e-15, "{start:?} {end:?}");
        for j in [0, 2] {
            for i in 0..6 {
                assert_eq!(pt(&made, i, j), pt(&near, i, j));
            }
        }

        let past = closed_ring(3e-5);
        let made = equalise_closed_seam_rows(&k, past.clone(), 1e-5, "test").expect("made");
        let moved = (pt(&made, 1, 1) - pt(&past, 1, 1)).length();
        let (knots, _) = past.knots(SurfParamType::U, None).expect("knots");
        let surface = seam_edit_moves(&k, &past, &made, &knots, 3).expect("moves");
        eprintln!("closed ring 3e-5: control move {moved:e}, surface move {surface:e}");
        assert!(moved > 1e-5 && surface < 1e-5, "{moved:e} {surface:e}");
        let start = pt(&made, 1, 1) - pt(&made, 0, 1);
        let end = pt(&made, 5, 1) - pt(&made, 4, 1);
        assert!((start - end).length() <= 1e-15, "{start:?} {end:?}");
    }

    use crate::blend::fillet_solver::p1::OffsetSurfaceSlot;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};

    fn line(a: Point3, b: Point3) -> BSplineCurve {
        let pw = vec![
            CPoint::new(a.x, a.y, a.z, NOW),
            CPoint::new(b.x, b.y, b.z, NOW),
        ];
        BSplineCurve::from_nurb(
            NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).expect("curve"),
            3,
            false,
        )
    }

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    fn plane_surface(z: f64) -> Surface {
        Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(0.0, 0.0, z),
                p(1.0, 0.0, z),
                p(0.0, 1.0, z),
                p(1.0, 1.0, z),
            )
            .expect("bilinear"),
        )
    }

    fn cr() -> ConstantRadiusFs {
        cr_in(&mut FilletBrep::new(), FilletSolverId(0))
    }

    fn cr_in(pseudo: &mut FilletBrep, id: FilletSolverId) -> ConstantRadiusFs {
        ConstantRadiusFs::from_surfaces(
            &Kernel::default(),
            pseudo,
            id,
            1e-6,
            0.5,
            0.03,
            [1.0, 2.0],
            [
                (plane_surface(0.0), SurfaceId::Free(0)),
                (plane_surface(1.0), SurfaceId::Free(1)),
            ],
            [true, false],
        )
        .expect("constant radius solver")
    }

    #[test]
    fn constant_radius_from_surfaces_finishes_construction() {
        let mut pseudo = FilletBrep::new();
        let fs = cr_in(&mut pseudo, FilletSolverId(3));
        // the SmFilletSolver constructor's geometry, with copies of both offsets
        assert_eq!(fs.solver.fillet_geoms.len(), 1);
        let fg = pseudo.geom(fs.solver.fillet_geoms[0]).expect("geometry");
        assert_eq!(fg.fillet_solver(), Some(FilletSolverId(3)));
        for (rail, d) in [(0, 1.0), (1, -2.0)] {
            let off = fg
                .offset_surface(rail, None)
                .expect("own offset")
                .expect("offset copy");
            assert_eq!(off.offset_distance(), d);
            assert!(off.surface.allow_extension());
        }
    }

    #[test]
    fn constant_radius_from_surfaces_offsets_by_oriented_radius() {
        let mut fs = cr();
        assert_eq!(fs.solver.orientations, [1.0, -1.0]);
        assert_eq!(fs.surface(0).expect("s0").offset_distance(), 1.0);
        assert_eq!(fs.surface(1).expect("s1").offset_distance(), -2.0);
        assert!(fs.surface(1).expect("s1").surface.allow_extension());
        assert_eq!(fs.jacobian_size(), 4);
        assert!(!fs.offset_radii_can_change());
        fs.solver.surfaces[0]
            .as_mut()
            .expect("s0")
            .surface
            .set_offset_distance(7.0);
        let r = fs.setup_offset_values(&TsectPnt::new()).expect("setup");
        assert_eq!(r, 1.0);
        assert_eq!(fs.surface(0).expect("s0").offset_distance(), 1.0);
        // the radii times the orientations, whatever the surfaces' distances hold
        fs.solver.set_surfaces_to_zero_offset().expect("zero");
        assert_eq!(fs.oriented_offsets().expect("offsets"), [1.0, -2.0]);
        assert!(constant_radius_is_kind_of(CONSTANT_RADIUS_FS_TYPE));
        assert!(constant_radius_is_kind_of(FILLET_SOLVER_TYPE));
        assert!(!constant_radius_is_kind_of(CONSTANT_DISTANCE_FS_TYPE));
    }

    #[test]
    fn constant_radius_jacobian_of_parallel_planes() {
        let k = &Kernel::default();
        let mut fs = cr();
        let (mut ne, mut np) = (0, 0);
        let mut offs = [0, 0];
        let mut f = vec![0.0; 3];
        let r = fs.load_jacobian(
            k,
            &mut ne,
            &mut np,
            0,
            [None, None],
            &mut offs,
            &[0.5; 4],
            &mut f,
            None,
        );
        // z = 0 offset by 1, z = 1 offset by -2: F - G = (0, 0, 2)
        assert!(!r.expect("jacobian"));
        assert_eq!((ne, np), (3, 4));
        assert_eq!(offs, [0, 2]);
        assert_eq!(f, vec![0.0, 0.0, 2.0]);
    }

    fn cd() -> ConstantDistanceFs {
        let k = Kernel::default();
        let mut solver = FilletSolver::new(1e-6, 0.5, 0.03);
        solver.surfaces = [
            Some(OffsetSurfaceSlot {
                key: 0,
                surface: OffsetSurface::new(
                    &k,
                    0.0,
                    plane_surface(0.0),
                    SurfaceId::Free(0),
                    SS_UNKNOWN,
                )
                .expect("offset"),
            }),
            Some(OffsetSurfaceSlot {
                key: 1,
                surface: OffsetSurface::new(
                    &k,
                    0.0,
                    plane_surface(1.0),
                    SurfaceId::Free(1),
                    SS_UNKNOWN,
                )
                .expect("offset"),
            }),
        ];
        solver.orientations = [1.0, -1.0];
        ConstantDistanceFs {
            solver,
            distance: 2.0,
        }
    }

    #[test]
    fn constant_distance_setup_and_initial_values() {
        let mut fs = cd();
        let mut t = TsectPnt::new();
        t.user_doubles[0] = 0.75;
        assert_eq!(fs.setup_offset_values(&t).expect("setup"), 0.75);
        assert_eq!(fs.solver.rail(1).expect("s1").offset_distance(), -0.75);

        let k = Kernel::default();
        let mut s1 = fs.solver.rail(0).expect("s0").clone();
        let mut ivls = ExtentNd::new(4);
        let mut per = vec![true];
        let mut guess = vec![0.1, 0.2];
        let v = fs
            .load_initial_values(
                &k,
                None,
                false,
                0,
                InitialSurface::Other(&mut s1),
                0,
                1,
                &mut ivls,
                &mut per,
                &mut guess,
            )
            .expect("init");
        assert_eq!(v.surface2_rail, None);
        assert_eq!(v.surface2_index, 1);
        let ivl = ivls.get(3).expect("ivl");
        assert_eq!((ivl.min(), ivl.max()), (0.0, 20.0));
        assert_eq!(per, vec![true, false]);
        let r = 2.0 * 2.0_f64.sqrt() / 2.0;
        assert_eq!(guess, vec![0.1, 0.2, r]);
        assert_eq!(fs.solver.rail(0).expect("s0").offset_distance(), r);

        // out of range interval index: upstream writes past rIntervals
        let r = fs.load_initial_values(
            &k,
            None,
            false,
            0,
            InitialSurface::Other(&mut s1),
            0,
            3,
            &mut ivls,
            &mut per,
            &mut guess,
        );
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));

        // the guess on the other plane (a global point solve on its offset) is below
        // the first guess
        let mut ivls = ExtentNd::new(8);
        let mut per = vec![];
        let mut guess = vec![0.1, 0.2];
        let v = fs
            .load_initial_values(
                &k,
                None,
                true,
                0,
                InitialSurface::Rail(0),
                0,
                0,
                &mut ivls,
                &mut per,
                &mut guess,
            )
            .expect("surface 2 guess");
        assert_eq!(v.surface2_rail, Some(1));
        assert_eq!(v.surface2_index, 2);
        assert_eq!(guess.len(), 5);
        assert!((guess[2] - 0.1).abs() < 1e-9 && (guess[3] - 0.2).abs() < 1e-9);
        assert_eq!(per, vec![false, false, false]);
        // the temporary out-of-bounds change is undone
        let base2 = fs.solver.rail(1).expect("s1").base_surface();
        assert_eq!(out_of_bounds_enabled(base2), Some(false));
        assert!(
            fs.is_kind_of(CONSTANT_DISTANCE_FS_TYPE)
                && fs.is_kind_of(crate::geom::object::OBJECT_TYPE)
        );
        assert!(fs.can_make_analytic());
        assert_eq!(fs.jacobian_size(), 5);
    }

    #[test]
    fn a_shallow_station_can_solve_above_the_chord_radius_limit() {
        use crate::blend::fillet_solver::p3::StepSolveOutcome;
        use crate::intersect::surface_intersector::p1::SrfIndex;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let setback = 0.2;
        let angle = 2.0_f64.to_radians();
        // At mid-arc one normal has rotated 45 degrees from the station normal.
        let reference = PI - det::acos(det::cos(angle) * std::f64::consts::FRAC_1_SQRT_2);
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([setback; 2]), reference)
            .unwrap()
            .at_every_station()
            .unwrap();
        let distance = chamfer.offsets().unwrap()[0] * std::f64::consts::SQRT_2;
        let expected = setback / det::tan(0.5 * angle);
        assert!(expected > 10.0 * distance);

        let domain = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let mut solver = FilletSolver::new(1e-7, 0.35, 0.175);
        solver.chamfer = Some(chamfer);
        solver.orientations = [1.0; 2];
        for (i, x) in [Vec3::X, Vec3::new(det::cos(angle), 0.0, -det::sin(angle))]
            .into_iter()
            .enumerate()
        {
            let plane = Plane::new(Vec3::ZERO, x, Vec3::Y, Vec2::new(1.0, 1.0), &domain);
            solver.surfaces[i] = Some(OffsetSurfaceSlot {
                key: i as u64,
                surface: OffsetSurface::new(
                    &k,
                    0.0,
                    Surface::from(plane),
                    SurfaceId::Free(i as u32),
                    SS_UNKNOWN,
                )
                .unwrap(),
            });
        }

        let mut fs = ConstantDistanceFs { solver, distance };
        // The two rails are parallel to Y. Their centre is d along X and r above
        // the first face. Step past v = 1 to make the trace intersect that UV edge.
        let uv = Point2::new(0.0, 0.0);
        let mut point = TsectPnt::new();
        assert!(FilletSolver::point_on_plane_solve(
            &mut fs,
            &k,
            None,
            Vec3::ZERO,
            Vec3::Y,
            &domain,
            &domain,
            uv,
            uv,
            &mut point
        )
        .unwrap());
        assert!((point.user_doubles[0] - expected).abs() < 1e-9);

        for rail in [SrfIndex::First, SrfIndex::Second] {
            *point.uv_deriv_mut(rail) = Vec2::new(0.0, 1.0);
        }
        *point.crv_deriv_mut() = Vec3::Y;
        *point.crv_pos_mut() = Vec3::new(setback, 0.0, expected);
        let mut next = TsectPnt::new();
        let mut step = 1.5;
        let mut outcome = StepSolveOutcome::default();
        FilletSolver::step_solve(
            &mut fs,
            &k,
            None,
            &point,
            &mut step,
            &domain,
            &domain,
            &mut next,
            &mut outcome,
        )
        .unwrap();
        assert!(outcome.clipped && outcome.found_good_point);
        assert!((step - 1.0).abs() < 1e-9);
        assert!((next.uv_pos(SrfIndex::First).y - 1.0).abs() < 1e-9);
        assert!((next.user_doubles[0] - expected).abs() < 1e-9);

        let mut clipped = crate::blend::fillet_solver::p1::FindClippedRadiusEfo::new(
            &mut fs.solver,
            0,
            &[domain; 2],
            SurfParamType::U,
            0.0,
            [uv; 2],
            distance,
        )
        .unwrap();
        for radius in [f64::INFINITY, f64::NAN, -1.0] {
            assert!(matches!(
                clipped.evaluate(&k, radius),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        let parallel = equal_setback_radius(setback, [Vec3::Z; 2]).unwrap_err();
        assert!(matches!(
            parallel.blend_failure(),
            Some(crate::error::blend::BlendFailure::Trace(
                TraceFailure::EdgeFacesTangent { .. }
            ))
        ));
    }

    /// Every derivative the section's Newton step uses, against central differences of the same
    /// equations, where a distance and an angle are held on a curved wall. The section plane's
    /// row left out how the first offset turns with the wedge, so the step converged linearly.
    #[test]
    fn a_held_angle_s_section_has_the_derivatives_of_its_equations() {
        use crate::blend::fillet_solver::p1::FilletSphereSolveEnfo;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let domain = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let twisted = Surface::from(
            BSplineSurface::create_bilinear_surface(
                p(0.0, 0.0, 0.0),
                p(0.3, 1.0, 0.0),
                p(-0.6, 0.1, 1.0),
                p(0.1, 1.2, 1.0),
            )
            .unwrap(),
        );
        let flat = Surface::from(Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        for (second, angle) in [(false, 0.3), (true, 0.3), (false, 0.8), (true, 0.8)] {
            for wall_first in [true, false] {
                let size = ChamferSize::DistanceAngle {
                    distance: 0.1,
                    angle,
                };
                let chamfer = ChamferDefinition::new(size, 2.0)
                    .unwrap()
                    .angle_at_every_station(second)
                    .unwrap();
                let mut solver = FilletSolver::new(1e-7, 0.35, 0.175);
                solver.chamfer = Some(chamfer);
                solver.orientations = if wall_first { [-1.0, 1.0] } else { [1.0, -1.0] };
                let faces = if wall_first {
                    [&twisted, &flat]
                } else {
                    [&flat, &twisted]
                };
                for (i, face) in faces.into_iter().enumerate() {
                    solver.surfaces[i] = Some(OffsetSurfaceSlot {
                        key: i as u64,
                        surface: OffsetSurface::new(
                            &k,
                            0.0,
                            face.copy(&k).unwrap(),
                            SurfaceId::Free(i as u32),
                            SS_UNKNOWN,
                        )
                        .unwrap(),
                    });
                }
                let mut fs = ConstantDistanceFs {
                    solver,
                    distance: 0.2,
                };
                let mut plane = FilletSphereSolveEnfo::new(Vec3::new(0.3, 1.0, 0.4), 0.2, &mut fs);
                let at = [0.4, 0.3, 0.45, 0.35, 0.12];
                let mut f = [0.0; 5];
                let mut j = Matrix::new(5, 5);
                plane.evaluate(&k, &at, &mut f, Some(&mut j)).unwrap();
                let h = 1e-6;
                for column in 0..5 {
                    let mut side = |step: f64| {
                        let mut x = at;
                        x[column] += step;
                        let mut f = [0.0; 5];
                        plane.evaluate(&k, &x, &mut f, None).unwrap();
                        f
                    };
                    let (after, before) = (side(h), side(-h));
                    for row in 0..5 {
                        let slope = (after[row] - before[row]) / (2.0 * h);
                        let ours = j.at(row, column).unwrap();
                        // central differences: h^2 of the third derivative, and rounding / h
                        assert!(
                            (ours - slope).abs() < 1e-8 * (1.0 + slope.abs()),
                            "row {row} column {column}: {ours} for {slope} \
                             (angle {angle}, second {second}, wall first {wall_first})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn base_curve_snaps_extends_and_keeps_the_extension() {
        let k = &Kernel::default();
        let mut fs = CurveBasedFs::new(1e-6, 0.5, 0.03);
        assert!(matches!(
            fs.evaluate_base_curve(k, 0.5, 1),
            Err(SolidError::InvalidInput { .. })
        ));
        fs.set_original_curve(Some(Curve::from(line(p(0.0, 0.0, 0.0), p(2.0, 0.0, 0.0)))));
        let v = fs.evaluate_base_curve(k, 1.0 + 1e-12, 0).expect("snap");
        assert_eq!(v.first().copied(), Some(p(2.0, 0.0, 0.0)));
        assert!(fs.extended.is_none());
        let v = fs.evaluate_base_curve(k, 1.5, 1).expect("extend");
        assert!((v[0].x - 3.0).abs() < 1e-12);
        let ext = fs.extended.as_ref().expect("extended").natural_interval();
        assert!(ext.max() >= 2.0 - 1e-12);
        // a non B-spline curve cannot be extended
        let mut h = CurveBasedFs::new(1e-6, 0.5, 0.03);
        h.set_original_curve(Some(Curve::from(
            crate::curve::hermite_curve::HermiteCurve::new(
                p(0.0, 0.0, 0.0),
                p(1.0, 0.0, 0.0),
                p(1.0, 1.0, 0.0),
                p(0.0, 1.0, 0.0),
                3,
            ),
        )));
        assert_eq!(
            h.evaluate_base_curve(k, 2.0, 0).unwrap_err(),
            SolidError::blend_trace(OP_BASE, TraceFailure::CurveNotExtendable)
        );
        assert_eq!(fs.type_string(), "SmCurveBasedFS_TYPE");
    }

    /// tangency-labs/solidcraft#29650: an edge that nearly closes (an arc of 345 degrees, the rim
    /// left by a notch) is extended past either end no farther than a quarter of its open 15
    /// degrees over its 345, or as far as asked where that is more; a tenth of its length, 34.5
    /// degrees, runs over its other end. An arc of 90 degrees leaves room for the tenth.
    #[test]
    fn base_curve_runs_on_short_of_the_edges_own_other_end() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::NurbCircleParam;
        let k = &Kernel::default();
        let frame = Axis2Placement::new(p(0.0, 0.0, 0.0), Vec3::X, Vec3::Y);
        for (sweep, share) in [(345.0, 15.0 / (4.0 * 345.0)), (90.0, 0.1)] {
            let arc = BSplineCurve::create_circle_segment(
                3,
                &frame,
                20.0,
                0.0,
                sweep,
                NurbCircleParam::Quadratic,
            )
            .expect("arc");
            let ivl = arc.natural_interval();
            let len = ivl.length();
            for past in [1e-4, 0.015] {
                for end in [true, false] {
                    let mut fs = CurveBasedFs::new(1e-6, 0.5, 0.03);
                    fs.run_on = RunOn::NearerEnd;
                    fs.set_original_curve(Some(Curve::from(arc.clone())));
                    let t = if end {
                        ivl.max() + past * len
                    } else {
                        ivl.min() - past * len
                    };
                    fs.evaluate_base_curve(k, t, 0).expect("extend");
                    let made = fs.extended.as_ref().expect("extended").natural_interval();
                    let ran = if end {
                        made.max() - ivl.max()
                    } else {
                        ivl.min() - made.min()
                    } / len;
                    let want = if past > share { past } else { share };
                    assert!(
                        (ran - want).abs() < 1e-9,
                        "{sweep} degrees, {past} past: ran on {ran}, not {want}"
                    );
                }
            }
        }
    }

    /// tangency-labs/solidcraft#20705: past an arc's end the edge curve runs on as its end
    /// span's polynomial, so it stays on the arc's circle and its parameter keeps the speed it
    /// has at the end. A variable round reads its radius law by that parameter: with upstream's
    /// G1 extension (tangent kept, speed not) the radius by distance turned at the edge's end,
    /// and the skin's hold split the spans about the turn to its station cap.
    #[test]
    fn base_curve_runs_on_past_an_arc_on_its_circle_at_its_end_speed() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::NurbCircleParam;
        let k = &Kernel::default();
        let radius = 960.0;
        let frame = Axis2Placement::new(p(0.0, 0.0, 720.0), Vec3::X, Vec3::Y);
        let arc = BSplineCurve::create_circle_segment(
            3,
            &frame,
            radius,
            -90.0,
            0.0,
            NurbCircleParam::Quadratic,
        )
        .expect("arc");
        let ivl = arc.natural_interval();
        let at_end = arc.evaluate(ivl.max(), 1, true, true).expect("end");
        let at_start = arc.evaluate(ivl.min(), 1, true, true).expect("start");
        let mut fs = CurveBasedFs::new(1e-6, 0.5, 0.03);
        fs.set_original_curve(Some(Curve::from(arc)));
        let len = ivl.length();
        for (t, end) in [(ivl.max(), &at_end), (ivl.min(), &at_start)] {
            let out = if t == ivl.max() { 1.0 } else { -1.0 };
            // well past the end: on the circle (z = 720, at the radius from its axis)
            let far = fs
                .evaluate_base_curve(k, t + out * 0.05 * len, 0)
                .expect("extend");
            let q = far[0];
            assert!(
                (q.z - 720.0).abs() < 1e-9 * radius,
                "{q:?} leaves the arc's plane"
            );
            let off = (det::hypot(q.x, q.y) - radius).abs();
            assert!(off < 1e-9 * radius, "{q:?} is {off} off the arc's circle");
            // just past the end: the end's first derivative, its speed included
            let near = fs
                .evaluate_base_curve(k, t + out * 1e-7 * len, 1)
                .expect("near");
            let (d, d_end) = (near[1], end[1]);
            let jump = (d - d_end).length() / d_end.length();
            assert!(
                jump < 1e-5,
                "the parameter's derivative jumps by {jump} past the end: {d:?} after {d_end:?}"
            );
            fs.extended = None;
        }
    }

    #[test]
    fn surface_surface_extension_of_a_plane() {
        let k = Kernel::default();
        let fs = SurfaceSurfaceFs {
            base: cr(),
            uv_guesses: [Point2::new(0.5, 0.5); 2],
            trim_type: BoundaryTrimmingType::Minimal,
        };
        let mut d = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 2.0));
        fs.setup_offset_extension(&k, &plane_surface(0.0), &mut d)
            .expect("extension");
        assert_eq!(
            (d.min().x, d.min().y, d.max().x, d.max().y),
            (-0.5, -1.0, 1.5, 3.0)
        );
        let mut fs = fs;
        fs.set_fillet_trim_type(BoundaryTrimmingType::Bevel);
        assert_eq!(fs.trim_type, BoundaryTrimmingType::Bevel);
    }

    #[test]
    fn failed_radius_law_keeps_both_offset_distances() {
        let mut curve_based = CurveBasedFs::new(1e-6, 0.5, 0.03);
        curve_based.solver = cr().solver;
        let mut fs = VariableRadiusFs {
            curve_based,
            law: FilletLaw::new(FilletLawKind::Base),
            law_orientation: false,
            law_interval: Extent1d::from_min_max(0.0, 1.0),
            ratio: None,
        };
        let distances = |fs: &VariableRadiusFs| {
            fs.curve_based
                .solver
                .surfaces
                .each_ref()
                .map(|s| s.as_ref().unwrap().surface.offset_distance())
        };
        let before = distances(&fs);
        let mut point = TsectPnt::new();
        point.user_doubles[0] = 0.5;
        let expected = fs.law.evaluate(0.5, &fs.law_interval, false).unwrap_err();
        assert_eq!(fs.setup_offset_values(&point).unwrap_err(), expected);
        assert_eq!(distances(&fs), before);
    }

    #[test]
    fn variable_radius_queries() {
        let k = &Kernel::default();
        let mut cb = CurveBasedFs::new(1e-6, 0.5, 0.03);
        cb.solver
            .set_fillet_surface_generator(Some(FilletSurfaceGenerator::Circular(
                CircularCrossSectionFsg::default(),
            )));
        let mut fs = VariableRadiusFs {
            curve_based: cb,
            law: FilletLaw::new(FilletLawKind::Linear {
                start_radius: 1.0,
                end_radius: 1.0 + 1e-13,
            }),
            law_orientation: false,
            law_interval: Extent1d::from_min_max(0.0, 1.0),
            ratio: None,
        };
        assert!(!fs.offset_radii_can_change().expect("can change"));
        fs.law.kind = FilletLawKind::Linear {
            start_radius: 1.0,
            end_radius: 2.0,
        };
        assert!(fs.offset_radii_can_change().expect("can change"));
        fs.curve_based.solver.set_fillet_surface_generator(None);
        assert!(fs.offset_radii_can_change().is_err());
        // the base SetExtensionFlags dereferences the missing edge uses
        assert!(matches!(
            fs.set_extension_flags(
                k,
                &Brep::new(),
                &crate::blend::fillet_solver::p1::NoExtensionCorners
            ),
            Err(SolidError::InvalidInput { .. })
        ));
        // the law evaluates (1.25); the solver has no offset surfaces to set
        let mut t = TsectPnt::new();
        t.user_doubles[0] = 0.25;
        assert!(matches!(
            fs.setup_offset_values(&t),
            Err(SolidError::InvalidInput { .. })
        ));
        fs.set_fillet_law_interval(Extent1d::from_min_max(2.0, 3.0));
        assert_eq!(fs.fillet_law_interval().max(), 3.0);
        assert_eq!(fs.jacobian_size(), 5);
    }

    #[test]
    fn linear_and_circular_sections_of_a_box_edge() {
        let k = Kernel::default();
        let r1 = line(p(0.0, 0.0, 1.0), p(5.0, 0.0, 1.0));
        let r2 = line(p(0.0, 1.0, 0.0), p(5.0, 1.0, 0.0));
        let ruled = LinearCrossSectionFsg
            .create_surface(&r1, &r2)
            .expect("ruled");
        assert!(ruled.gw_nurb().is_some());

        let mut c = Curve::from(line(p(0.0, 1.0, 1.0), p(5.0, 1.0, 1.0)));
        let (mut a, mut b) = (r1.copy(), r2.copy());
        let s = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-6, false)
            .expect("circular");
        // knots were added to reach four cross sections
        assert_eq!(a.knots(None).expect("knots").0.len(), 4);
        let corner = s.evaluate_point(Point2::new(0.0, 0.0)).expect("point");
        assert!(corner.distance(p(0.0, 0.0, 1.0)) < 1e-6);

        // a zero radius section
        let mut c = Curve::from(line(p(0.0, 0.0, 1.0), p(5.0, 0.0, 1.0)));
        let (mut a, mut b) = (r1.copy(), r2.copy());
        assert_eq!(
            CircularCrossSectionFsg::default()
                .create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-6, false)
                .unwrap_err(),
            SolidError::blend_solver(OP_CIRC, SolverFailure::RadiusVanishes { radius: 0.0 })
        );
    }

    #[test]
    fn guess_sphere_solve_starts_from_the_sphere() {
        let mut fs = cr();
        let g = GuessSphereSolve::new(p(1.0, 2.0, 3.0), 0.5, &mut fs);
        assert_eq!(g.base.plane_abc, p(1.0, 2.0, 3.0));
        assert_eq!(g.base.plane_d, 0.5);
        assert!(!g.base.plane_adjusts);
    }

    #[test]
    fn circular_centre_line_dispatches_on_its_line_kind() {
        let k = Kernel::default();
        let r1 = line(p(0.0, 0.0, 1.0), p(5.0, 0.0, 1.0));
        let r2 = line(p(0.0, 1.0, 0.0), p(5.0, 1.0, 0.0));
        // an SmLine centre line whose NURB was elevated to degree 3 (as
        // MakeCurvesCompatible does in SmOffsetGeometryCreation::EdgeuseOffset):
        // SmLine::GetDegree still answers 1, so the ruled (sweep) branch runs
        let mut lc = Curve::from(crate::curve::line::Line::from_points(
            p(0.0, 1.0, 1.0),
            p(5.0, 1.0, 1.0),
            3,
        ));
        nurb_part_mut(&mut lc)
            .expect("nurb")
            .expect("line kind")
            .degree_elevate(3)
            .expect("elevate");
        assert_eq!(lc.degree().expect("degree"), 1);
        let (mut a, mut b) = (r1.copy(), r2.copy());
        let swept = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut lc, &mut a, &mut b, 1e-6, false)
            .expect("swept");
        // the same NURB as a plain B-spline (degree 3) takes the skinned branch
        let mut bc = Curve::from(nurb_part_mut(&mut lc).expect("nurb").expect("kind").clone());
        assert_eq!(bc.degree().expect("degree"), 3);
        let (mut a, mut b) = (r1.copy(), r2.copy());
        let skinned = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut bc, &mut a, &mut b, 1e-6, false)
            .expect("skinned");
        let rows = |s: &BSplineSurface| {
            (
                s.number_control_points(SurfParamType::U),
                s.number_control_points(SurfParamType::V),
            )
        };
        // the ruled surface spans the two end sections; the skin all four
        assert_eq!(rows(&swept), (2, 7));
        assert_eq!(rows(&skinned), (4, 7));

        // a centre line that is no SmBSplineCurve kind cannot bind rCenterLine
        let mut hc = Curve::from(crate::curve::hermite_curve::HermiteCurve::default());
        let (mut a, mut b) = (r1.copy(), r2.copy());
        assert!(matches!(
            CircularCrossSectionFsg::default()
                .create_surface_from_curves(&k, &mut hc, &mut a, &mut b, 1e-6, false),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn circle_swept_or_revolved_rejects_out_of_sync_arc_parameterization() {
        use crate::nurbs::b_spline_curve::NurbCircleParam;

        let k = Kernel::default();
        let sweep_deg = 80.75_f64;
        let tol = 4e-5;

        // Coaxial rational quadratic arcs match `create_surf_of_revolution` parameterization.
        let quad_arc = |z: f64, radius: f64| {
            let frame = Axis2Placement::new(p(0.0, 0.0, z), Vec3::X, Vec3::Y);
            BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.0,
                sweep_deg,
                NurbCircleParam::Quadratic,
            )
            .expect("quadratic arc")
        };
        let q_center = Curve::from(quad_arc(0.0, 24.08));
        let q_r1 = quad_arc(0.0, 24.88);
        let q_r2 = quad_arc(-0.8, 24.08);
        let (_, revolve_quad, _) =
            circle_swept_or_revolved(&k, &q_center, &q_r1, &q_r2, tol).expect("quad check");
        assert!(
            revolve_quad,
            "coaxial rational quadratic arcs must keep the revolved shortcut"
        );

        // Joining two equal rational quadratic halves of the same 80.75-deg circle gives an
        // exact circle (`is_arc` succeeds) whose two-span parameterization differs from the
        // single-span rational revolution by ~0.16 >> tol at t = 0.34567; the revolved shortcut
        // must be declined so the skinned surface stays parameter-synchronized with its rails.
        let two_span_arc = |z: f64, radius: f64| {
            let frame = Axis2Placement::new(p(0.0, 0.0, z), Vec3::X, Vec3::Y);
            let a = BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.0,
                0.5 * sweep_deg,
                NurbCircleParam::Quadratic,
            )
            .expect("first half arc");
            let b = BSplineCurve::create_circle_segment(
                3,
                &frame,
                radius,
                0.5 * sweep_deg,
                sweep_deg,
                NurbCircleParam::Quadratic,
            )
            .expect("second half arc");
            BSplineCurve::create_by_joining(&mut [a, b], None).expect("joined arc")
        };
        let mut c_center = Curve::from(two_span_arc(0.0, 24.08));
        let mut c_r1 = two_span_arc(0.0, 24.88);
        let mut c_r2 = two_span_arc(-0.8, 24.08);
        let (_, revolve_two_span, arc_two_span) =
            circle_swept_or_revolved(&k, &c_center, &c_r1, &c_r2, tol).expect("two-span check");
        assert!(
            arc_two_span.is_some(),
            "two-span arc must still be recognized as an arc geometrically"
        );
        assert!(
            !revolve_two_span,
            "two-span arc must reject the single-span rational revolved shortcut"
        );
        let surf = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut c_center, &mut c_r1, &mut c_r2, tol, false)
            .expect("skinned fallback must succeed");
        assert!(
            rails_match_surface_iso_v(&surf, &c_r1, &c_r2, tol).expect("iso check"),
            "skinned fallback must stay parameter-synchronized with both rails"
        );
    }

    #[test]
    fn whole_span_bernstein_sync_rejects_between_sample_excursion_and_accepts_within_bound() {
        let tol = 4.0e-5;
        // Exact cubic Bezier representation of `f(t) = t + A * t * (1 - t) * (t - 0.5)` on [0, 1].
        // Expanding `t*(1-t)*(t-0.5)` in degree-3 Bernstein basis gives coefficients
        // `[0, -1/6, 1/6, 0]`, and `t` gives `[0, 1/3, 2/3, 1]`.
        // Peak deviation `|f(t) - t| = |A| / (12 * sqrt(3))` occurs at `t = 0.5 +/- 1/(2*sqrt(3))`
        // (`t ~ 0.211325`), between knots at thirds, midpoints, and 0.34567.
        let make_straight_cubic = |amp: f64, y: f64| {
            let cpts = vec![
                CPoint::from_point(p(0.0, y, 0.0)),
                CPoint::from_point(p(1.0 / 3.0 - amp / 6.0, y, 0.0)),
                CPoint::from_point(p(2.0 / 3.0 + amp / 6.0, y, 0.0)),
                CPoint::from_point(p(1.0, y, 0.0)),
            ];
            let mut curve = BSplineCurve::from_nurb(
                NurbCurve::new(cpts, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0])
                    .expect("cubic nurb"),
                3,
                false,
            );
            curve
                .insert_knots(&[1.0 / 3.0, 2.0 / 3.0])
                .expect("knot insertion at thirds");
            curve
        };

        // Peak error = (4e-5 / 0.047) / (12 * sqrt(3)) ~ 4.0947e-5 > 4e-5.
        let over_amp = tol / 0.047;
        let over1 = make_straight_cubic(over_amp, 0.0);
        let over2 = make_straight_cubic(over_amp, 1.0);
        assert!(
            !rails_match_linear_param(&over1, &over2, tol).expect("over-tol check"),
            "whole-span Bernstein bound must reject a cubic that exceeds tol between samples"
        );

        // Peak error = (4e-5 * 0.8) / (12 * sqrt(3)) * (12 * sqrt(3)) = 3.2e-5 < 4e-5 everywhere.
        let under_amp = tol * 0.8 * 12.0 * 3.0_f64.sqrt();
        let under1 = make_straight_cubic(under_amp, 0.0);
        let under2 = make_straight_cubic(under_amp, 1.0);
        assert!(
            rails_match_linear_param(&under1, &under2, tol).expect("under-tol check"),
            "whole-span Bernstein bound must accept a cubic proved within tol everywhere"
        );
    }

    /// For a station-wise chamfer (`station_setbacks`), [`ConstantDistanceFs::load_initial_values`]
    /// seeds the radius unknown from the local base normals at `(uv0, uv1)` instead of the
    /// middle-wedge constant, and [`FilletSolverOps::first_offset_rate`] supplies the radius
    /// column of the plane equation so [`FilletSphereSolveEnfo::evaluate`] has an exact Jacobian
    /// (tangency-labs/solidcraft#32149).
    #[test]
    fn constant_distance_station_setbacks_seed_from_local_normals_and_report_offset_rate() {
        use crate::blend::fillet_solver::p1::FilletSolverOps;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let setback = 4.5;
        let tilt = 29.0_f64.to_radians();
        // Reference wedge is 90 degrees (mid-arc), while the local planes meet at 119 degrees
        // (inward normals dot = -sin(29 deg)).
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([setback; 2]), PI / 2.0)
            .unwrap()
            .at_every_station()
            .unwrap();
        let distance = chamfer.offsets().unwrap()[0] * std::f64::consts::SQRT_2;

        let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let mut solver = FilletSolver::new(1e-7, 0.35, 0.175);
        solver.chamfer = Some(chamfer);
        solver.orientations = [-1.0, 1.0];
        // Rail 0 inward normal -Y (normal +Y via Z x X, orient -1);
        // rail 1 inward normal (0, -sin 29, cos 29) -> dot p = +sin 29 (119 deg convex wedge).
        let p0 = Plane::new(Vec3::ZERO, Vec3::Z, Vec3::X, Vec2::new(1.0, 1.0), &domain);
        let p1 = Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(0.0, det::cos(tilt), det::sin(tilt)),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        for (i, plane) in [p0, p1].into_iter().enumerate() {
            solver.surfaces[i] = Some(OffsetSurfaceSlot {
                key: i as u64,
                surface: OffsetSurface::new(
                    &k,
                    0.0,
                    Surface::from(plane),
                    SurfaceId::Free(i as u32),
                    SS_UNKNOWN,
                )
                .unwrap(),
            });
        }
        let mut fs = ConstantDistanceFs { solver, distance };

        // `first_offset_rate` reports the last unknown column with rail 0's orientation.
        assert_eq!(
            fs.first_offset_rate(&k, &[0.0; 5], 5).unwrap(),
            Some((4, -1.0))
        );

        // `load_initial_values` seeds r = d * tan((90 + 29) / 2), not d * sqrt(2) / 2.
        let mut intervals = ExtentNd::new(5);
        let mut periodicities = vec![false; 4];
        let mut guess_t = vec![0.0, 0.0, 0.0, 0.0];
        fs.load_initial_values(
            &k,
            None,
            false,
            0,
            InitialSurface::Rail(0),
            0,
            2,
            &mut intervals,
            &mut periodicities,
            &mut guess_t,
        )
        .unwrap();
        let expected_r = setback * det::tan(0.5 * (PI / 2.0 + tilt));
        assert!(
            (guess_t[4] - expected_r).abs() < 1e-12,
            "seeded radius {} != expected {}",
            guess_t[4],
            expected_r
        );
    }

    /// On the inner side of an enclosing analytic cylinder of radius R, a station-wise chamfer
    /// whose local edge-wedge radius exceeds R must keep the Newton radius interval and seed
    /// strictly below R so the solver cannot jump across the r = R singularity onto an inverted
    /// branch (#44030). On the outer side of the same cylinder, the interval stays unbounded.
    #[test]
    fn constant_distance_station_setbacks_cap_radius_inside_enclosing_cylinder() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let radius = 20.0;
        let setback = 3.9;
        let lean = 6.5_f64.to_radians();
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([setback; 2]), PI / 2.0)
            .unwrap()
            .at_every_station()
            .unwrap();
        let distance = chamfer.offsets().unwrap()[0] * std::f64::consts::SQRT_2;

        // Cylinder of radius 20 about +Z with outward normal (+X at u=0).
        let cyl = Cone::create_canonical_cylinder(
            &k,
            &Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y),
            radius,
        )
        .unwrap();
        // Plane nearly tangent to the cylinder near (-2.923, -19.785, 42) so edge wedge ~169.4 deg
        // and d * tan(w/2) ~ 42 > 20. Its raw normal X x (0, -sin(lean), cos(lean)) points along
        // (0, -cos(lean), -sin(lean)), so plane_orient = -1 points into the shaft (+Y).
        let plane = Plane::new(
            Vec3::new(0.0, -15.0, 0.0),
            Vec3::X,
            Vec3::new(0.0, -det::sin(lean), det::cos(lean)),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-30.0, -10.0, 30.0, 60.0),
        );

        let run_init = |cyl_orient: f64, plane_orient: f64, angle_deg: f64, z: f64, x: f64| {
            let mut solver = FilletSolver::new(1e-7, 0.35, 0.175);
            solver.chamfer = Some(chamfer);
            solver.orientations = [cyl_orient, plane_orient];
            for (i, surf) in [Surface::from(cyl.clone()), Surface::from(plane.clone())]
                .into_iter()
                .enumerate()
            {
                solver.surfaces[i] = Some(OffsetSurfaceSlot {
                    key: i as u64,
                    surface: OffsetSurface::new(
                        &k,
                        0.0,
                        surf,
                        SurfaceId::Free(i as u32),
                        SS_UNKNOWN,
                    )
                    .unwrap(),
                });
            }
            let mut fs = ConstantDistanceFs { solver, distance };
            let mut intervals = ExtentNd::new(5);
            let mut periodicities = vec![false; 4];
            let dom = fs
                .solver
                .rail(0)
                .unwrap()
                .base_surface()
                .natural_uv_domain_with_nurb(&k)
                .unwrap();
            let u_cyl = dom.min().x + (dom.max().x - dom.min().x) * (angle_deg / 360.0);
            let mut guess_t = vec![u_cyl, z, x, z];
            fs.load_initial_values(
                &k,
                None,
                false,
                0,
                InitialSurface::Rail(0),
                0,
                2,
                &mut intervals,
                &mut periodicities,
                &mut guess_t,
            )
            .unwrap();
            (intervals.get(4).unwrap().max(), guess_t[4])
        };

        let expected_upper = f64::from_bits(radius.to_bits() - 1);
        // Inner side at narrow end (~261.6 deg, wedge ~169.4 deg): raw seed ~42 >= R = 20, so
        // upper is one ULP below R and seed is re-centered at the interval midpoint 0.5 * upper.
        let (upper_in, seed_in) = run_init(-1.0, -1.0, 261.6, 42.0, -2.923);
        assert_eq!(upper_in, expected_upper);
        assert!(
            (seed_in - 0.5 * upper_in).abs() < 1e-12,
            "overshooting seed {seed_in} must be re-centered at 0.5 * {upper_in}"
        );

        // Inner side at 225 deg (exact third-quadrant midpoint of the rational NURBS cylinder,
        // where raw seed ~9.48 < R): upper is still one ULP below R, and the in-range seed keeps
        // its exact local edge-wedge value.
        let (upper_wide, seed_wide) = run_init(-1.0, -1.0, 225.0, 0.0, -14.142_135_62);
        assert_eq!(upper_wide, expected_upper);
        let expected_wide = chamfer
            .station_size()
            .unwrap()
            .scale(std::f64::consts::FRAC_1_SQRT_2 * det::cos(lean))
            .unwrap()
            .radius;
        assert!(
            (seed_wide - expected_wide).abs() < 1e-12,
            "in-range seed {seed_wide} must keep local edge-wedge value {expected_wide}"
        );

        // Outer side of cylinder (orient +1 points away from axis): uncapped.
        let (upper_out, _) = run_init(1.0, 1.0, 261.6, 42.0, -2.923);
        assert_eq!(upper_out, f64::MAX);
    }

    /// A valid station whose exact rolling-ball radius lies strictly inside `(R * (1 - 1e-6), R)`
    /// on the inner side of an enclosing cylinder of radius `R` remains reachable and solves to
    /// its exact radius under the `R.next_down()` upper bound (#44030).
    #[test]
    fn constant_distance_station_setbacks_solve_just_below_enclosing_cylinder_radius() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let radius = 20.0;
        let r_exact = 19.999_99; // R - r = 1e-5 => 1 - r/R = 5e-7 < 1e-6
        let gap = radius - r_exact;
        // Centre C = (-gap * sqrt(3)/2, -gap/2, 0) inside cylinder x^2 + y^2 = R^2,
        // touching plane y = y0 = -gap/2 - r_exact from the +Y side (phi = 60 deg).
        let y0 = -0.5 * gap - r_exact;
        let setback = r_exact / 3.0_f64.sqrt();
        let chamfer = ChamferDefinition::new(ChamferSize::Distances([setback; 2]), PI / 2.0)
            .unwrap()
            .at_every_station()
            .unwrap();
        let distance = chamfer.offsets().unwrap()[0] * std::f64::consts::SQRT_2;

        let cyl = Cone::create_canonical_cylinder(
            &k,
            &Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y),
            radius,
        )
        .unwrap();
        // Plane y = y0 with normal (-X x +Z) = +Y (pointing into the cylinder, orient +1).
        let plane = Plane::new(
            Vec3::new(0.0, y0, 0.0),
            -Vec3::X,
            Vec3::Z,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-30.0, -10.0, 30.0, 10.0),
        );

        let mut solver = FilletSolver::new(1e-7, 0.35, 0.175);
        solver.chamfer = Some(chamfer);
        solver.orientations = [-1.0, 1.0];
        for (i, surf) in [Surface::from(cyl), Surface::from(plane)]
            .into_iter()
            .enumerate()
        {
            solver.surfaces[i] = Some(OffsetSurfaceSlot {
                key: i as u64,
                surface: OffsetSurface::new(&k, 0.0, surf, SurfaceId::Free(i as u32), SS_UNKNOWN)
                    .unwrap(),
            });
        }
        let dom0 = solver
            .rail(0)
            .unwrap()
            .base_surface()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let dom1 = solver
            .rail(1)
            .unwrap()
            .base_surface()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let mut fs = ConstantDistanceFs { solver, distance };

        // Start near the exact contacts: cylinder at 210 deg (P_cyl = (-10*sqrt(3), -10, 0)),
        // plane near u = 0, v = 0.
        let u_cyl = dom0.min().x + (dom0.max().x - dom0.min().x) * (210.0 / 360.0);
        let uv0 = Point2::new(u_cyl, 0.0);
        let uv1 = Point2::new(0.0, 0.0);
        let mut tsect = TsectPnt::new();
        let found = FilletSolver::point_on_plane_solve(
            &mut fs,
            &k,
            None,
            Point3::ZERO,
            Vec3::Z,
            &dom0,
            &dom1,
            uv0,
            uv1,
            &mut tsect,
        )
        .unwrap();
        assert!(
            found,
            "station at r = {r_exact} just below R = {radius} must solve"
        );
        let got_r = tsect.user_doubles[0];
        assert!(
            (got_r - r_exact).abs() < 1e-6,
            "solved radius {got_r} != exact {r_exact}"
        );
    }
}
