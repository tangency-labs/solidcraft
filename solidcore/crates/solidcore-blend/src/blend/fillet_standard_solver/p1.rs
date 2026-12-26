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
//!   circle's arcs, with the limiting weights at a constant-radius tip
//!   (`collapse_point_sections`). When the rail moved an end pole of a minor
//!   arc, a double knot splits that adjusted quadratic without redrawing it.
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
//!   B-spline curves changed in place as upstream (knot insertion and synchronisation),
//!   except that the circular generator's synchronisation keeps every curve's shape and
//!   knots (`synchronize_section_curves`, where upstream removes and moves knots) and
//!   refuses a knot union closer than `EFF_ZERO_PARAM`, leaving the curves as they were
//!   (upstream's where the ordinary skin is asked for, `with_ordinary_point_skins`).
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
use crate::blend::fillet_standard_solver::p2::refines_point_skins;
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
use crate::geom::vector2d::{Point2, Vec2};
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::Kernel;
use crate::math::det::hypot;
use crate::math::{
    Point3, Vec3, EFF_ZERO, EFF_ZERO_PARAM, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE,
};
use crate::nurbs::b_spline_curve::p1::NurbCircleParam;
use crate::nurbs::b_spline_curve::{BSplineCurve, ControlPointForm};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType, SkinnedSurfaceOptions};
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::nurbs::nurbs_crv::{knot_insertion_check, knots_fixup_would_move};
use crate::nurbs::srf_basic::Direction as NurbDirection;
use crate::nurbs::srf_tool;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::surface::procedural_blend::chamfer::StationSize;
use crate::surface::surface::p1::zone_tol_3d;
use crate::surface::surface::p3::{out_of_bounds_enabled, set_out_of_bounds_enabled};
use crate::surface::surface::p5::{SS_UMAX, SS_UMIN};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as edgeuse;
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
use crate::blend::fillet_law::ONE_DERIVATIVE;
pub use crate::blend::fillet_law::{FilletLaw, FilletLawKind};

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
    let u_side = if uv_dir.x >= 0.0 {
        Side::Left
    } else {
        Side::Right
    };
    let v_side = if uv_dir.y >= 0.0 {
        Side::Left
    } else {
        Side::Right
    };
    Ok(
        ignored(surface.evaluate_normal_section(k, uv, u_side, v_side, binormal))?
            .map(|section| (section.curvature, section.normal)),
    )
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
        // normal separation phi decreases to zero. The reference wedge only
        // seeds the solve, so retain the whole nonnegative finite range.
        let upper = if self.solver.station_size().is_some() {
            f64::MAX
        } else {
            self.distance * 10.0
        };
        *interval_mut(intervals, add(surface2_index, 2, OP)?, OP)? =
            Extent1d::from_min_max(0.0, upper);
        periodicities.push(false);
        let mut approx_radius = self.distance * 2.0_f64.sqrt() / 2.0;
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
        }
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
    /// `m_pExtended`: the extended edge curve, when one was made.
    pub extended: Option<BSplineCurve>,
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
        if let Some(e) = &self.extended {
            return Ok(Some(e.clone()));
        }
        match &self.original {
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
    /// interval length past the end, and keeps the extension.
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
                self.extended = Some(extended);
                use_extended = true;
            }
        }

        // evaluate the curve (`SmCurve::Evaluate`'s default `bNonZeroTangents = TRUE`)
        match (&self.extended, use_extended) {
            (Some(e), true) => e.evaluate(parameter, num_derivs, true, true),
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
}

impl VariableRadiusFs {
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
        let Ok(corners) = self.radius_corner_parameters() else {
            return false;
        };
        let tol = 1.0e-9 * (1.0 + self.law_interval.min().abs() + self.law_interval.max().abs());
        let t = point.user_doubles.first().copied().unwrap_or(f64::NAN);
        corners.iter().any(|&corner| (t - corner).abs() <= tol)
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

/// Synchronize the rails by degree elevation and an exact knot union
/// ([`make_compatible_exact`]). When their domains differ the curves are
/// mapped to `[0, 1]` together. When the rails already share a domain,
/// a centre on a different interval or with interior knots keeps its parameters. It must cover
/// both rails or explicitly support evaluation beyond its ends.
/// Not upstream's `SyncronizeKnotsOfCurves` (`N_CrvsMakeCompatibleAdjKnots` at
/// `SM_EFF_ZERO_SQRT`), which removes a last interior knot within that tolerance of the end
/// and moves knots within it, with no bound on the change (a rail's corner there is cut
/// off). A union with knots the B-spline knot fix-up would merge or spread
/// ([`knots_fixup_would_move`] at `EFF_ZERO_PARAM`) cannot hold every curve's knots, so it
/// is refused ([`TraceFailure::KnotUnionTooClose`], with the two knots): any merge of them
/// moves a knot under its curve, by as much as that changes the curve. The curves are
/// replaced only once all three are made and accepted: the centre line's NURB is read
/// without editing it (an analytic line's is made on a copy), and is installed only then.
///
/// Where the ordinary skin is asked for ([`refines_point_skins`]) this is upstream's: rails of
/// different knot counts through `SyncronizeKnotsOfCurves`, the others as they are.
fn synchronize_section_curves(
    rail1: &mut BSplineCurve,
    rail2: &mut BSplineCurve,
    centre: &mut Curve,
) -> Result<Vec<f64>> {
    let not_kind =
        || SolidError::invalid_input(OP_CIRC, "the centre line is not an SmBSplineCurve kind");
    let axis = bspline_part(centre)?.ok_or_else(not_kind)?;
    let domain = rail1.natural_interval();
    let span = axis.natural_interval();
    let knots = rail1.knots(None)?;
    let same_domain = domain == rail2.natural_interval();
    let covered = !(same_domain
        && (span.min() > domain.min() || span.max() < domain.max())
        // A line extrapolates analytically even when its backing NURB clamps.
        && !matches!(centre.kind(), CurveKind::Line(_))
        && !axis.is_out_of_bounds_enabled());
    let shared = same_domain && knots == rail2.knots(None)? && rail1.degree()? == rail2.degree()?;
    if covered && shared {
        return Ok(knots.0);
    }
    if !refines_point_skins() {
        if knots.0.len() != rail2.knots(None)?.0.len() {
            let axis = nurb_part_mut(centre)?.ok_or_else(not_kind)?;
            let mut curves = [&mut *rail1, &mut *rail2, &mut *axis].map(core::mem::take);
            let made = BSplineCurve::synchronize_knots_of_curves(&mut curves, EFF_ZERO_SQRT);
            [*rail1, *rail2, *axis] = curves;
            made?;
        }
        return Ok(knots.0);
    }
    // Rails already sharing a domain use the centre at their parameters.
    // Reparameterising a longer or shorter centre changes even sections
    // inside the common interval. Keep its original evaluation law.
    // A multi-span centre is evaluated at the rail stations. Inserting
    // its internal breaks into their union can merge distinct stations.
    // A single span contributes no internal knots and can still be
    // refined onto the common knot vector as before.
    // Even rails that need no knot union must be covered by their centre.
    if !covered {
        return Err(SolidError::invalid_input(
            OP_CIRC,
            "the centre does not cover the rail parameters",
        ));
    }
    let keep_centre = same_domain
        && (span != domain
            || axis
                .nurb_ref()?
                .knots()
                .iter()
                .any(|&t| t > span.min() && t < span.max()));
    let mut nurbs = vec![rail1.nurb_ref()?.clone(), rail2.nurb_ref()?.clone()];
    if !keep_centre {
        nurbs.push(axis.nurb_ref()?.clone());
    }
    make_compatible_exact(&mut nurbs)?;
    for n in &nurbs {
        if let Some(knots) = knots_fixup_would_move(n.knots(), EFF_ZERO_PARAM) {
            let cause = TraceFailure::KnotUnionTooClose { knots };
            return Err(SolidError::blend_trace(OP_CIRC, cause));
        }
    }
    let cl = if keep_centre {
        None
    } else {
        Some(nurb_part_mut(centre)?.ok_or_else(not_kind)?)
    };
    for (c, n) in [&mut *rail1, rail2].into_iter().chain(cl).zip(&nurbs) {
        c.set_from_gw_nurb(Some(n))?;
    }
    Ok(rail1.knots(None)?.0)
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
    hypot(hypot(dx, dy), dz)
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
            // A subnormal product can round even an over-limit gap to zero.
            && (dk * safe_tol).is_normal()
            && nk[0].is_finite()
            && nk[1].is_finite()
            && nk[2].is_finite())
        {
            return false;
        }
        // A common weight scale can make both squares infinite or zero.
        // Compare Euclidean distances, as for the endpoint checks below.
        let distance = hypot(hypot(nk[0], nk[1]), nk[2]) / dk;
        if !distance.is_finite() || distance > safe_tol {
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

/// A degree-one spline interpolates its poles at its knots. If the skin
/// moves a knot, take the homogeneous point at the new parameter to keep
/// the rail's speed. For higher degrees only fold away empty end spans.
/// Check the resulting skin against every span of the original rails.
fn rail_for_skin(k: &Kernel, rail: &BSplineCurve, passes: &mut usize) -> Result<BSplineCurve> {
    let curve = rail.nurb_ref()?;
    let mut fitted = rail.clone_exact();
    let mut knots = curve.knots().to_vec();
    while let Some(pair) = knots_fixup_would_move(&knots, EFF_ZERO_PARAM) {
        k.check_cancelled(OP_CIRC)?;
        *passes = passes.checked_sub(1).ok_or_else(|| {
            SolidError::blend_trace(OP_CIRC, TraceFailure::KnotUnionTooClose { knots: pair })
        })?;
        crate::nurbs::nurbs_crv::fixup_knot_vector(&mut knots, EFF_ZERO_PARAM);
    }
    if curve.degree() != 1 {
        // Repair can eat the first pole or move the last knot off the
        // end it represents. Collapse onto the actual ends and keep both
        // endpoint poles. A shape lost inside the tiny span must still
        // pass the full-interval check against the unmodified rail.
        let (lo, hi) = curve.param_bounds();
        let (Some(&end), &[first, .., last]) = (knots.last(), curve.cpts()) else {
            return Err(defect(OP_CIRC, "a rail needs two poles and its knots"));
        };
        if curve.knots().first() == Some(&lo) && curve.knots().last() == Some(&hi) && lo < end {
            let mut merged = curve.clone();
            for (t, fixed) in merged.knots_mut().iter_mut().zip(knots) {
                if fixed == lo {
                    *t = lo;
                } else if fixed == end {
                    *t = hi;
                }
            }
            if crate::nurbs::nurbs_crv::drop_empty_basis(&mut merged) {
                let [head, .., tail] = merged.cpts_mut() else {
                    return Err(defect(OP_CIRC, "a rail retains its two ends"));
                };
                *head = first;
                *tail = last;
                fitted.set_from_gw_nurb(Some(&merged))?;
            }
        }
        return Ok(fitted);
    }
    // A first or last span can merge into its neighbour. Keep exactly
    // two clamped knots and the original pole at either end. Otherwise
    // the skin would cover less than the rail or have an extra end pole.
    let (lo, hi) = curve.param_bounds();
    let (&[first, .., last], Some(&end)) = (curve.cpts(), knots.last()) else {
        return Err(defect(
            OP_CIRC,
            "a linear rail needs two poles and its knots",
        ));
    };
    let basis = curve.knot_vector()?;
    let mut fitted_knots = vec![lo, lo];
    let mut poles = vec![first];
    for ((&pole, &t), &old) in curve
        .cpts()
        .iter()
        .zip(knots.iter().skip(1))
        .zip(curve.knots().iter().skip(1))
    {
        if t <= lo || t >= end {
            continue;
        }
        fitted_knots.push(t);
        if t == old {
            poles.push(pole);
            continue;
        }
        let mut n = [0.; 2];
        let j = basis.basis_eval_into(1, t, Side::Right, &mut n)?;
        let Some(&[left, right]) = curve.cpts().get(j.saturating_sub(1)..=j) else {
            return Err(defect(OP_CIRC, "a linear basis has two control points"));
        };
        poles.push(CPoint::affine2(n[1], right, left));
    }
    fitted_knots.extend([hi, hi]);
    poles.push(last);
    fitted.set_from_gw_nurb(Some(&NurbCurve::new(poles, 1, fitted_knots)?))?;
    Ok(fitted)
}

/// One-sided derivatives of a clamped rational curve. The ordinary
/// evaluator can step over a short first or last span. Its tangent
/// on the next span need not point along the original end leg.
fn clamped_tangents(curve: &NurbCurve) -> Option<[Vec3; 2]> {
    let degree = curve.degree();
    let knots = curve.knots();
    if !crate::nurbs::nurbs_crv::is_clamped(knots, degree) {
        return None;
    }
    let pts = curve.cpts();
    let (&[a, b, ..], &[.., c, d]) = (pts, pts) else {
        return None;
    };
    let (lo, hi) = curve.param_bounds();
    let leg = |tip: CPoint, inner: CPoint, span: f64| {
        let w = cpoint_homogeneous(inner)?[3] / cpoint_homogeneous(tip)?[3];
        let tangent = (inner.to_euclid() - tip.to_euclid()) * (degree as f64 * w / span);
        (span > 0. && tangent.length_and_unit().is_some()).then_some(tangent)
    };
    Some([
        leg(a, b, *knots.get(degree + 1)? - lo)?,
        -leg(d, c, hi - *knots.get(pts.len() - 1)?)?,
    ])
}

/// Whether `rail1` and `rail2` are proved to stay within `approx_tol_3d` of `surface`'s
/// `v_min`/`v_max` iso-parameter curves at every `u` across `rail1`'s interval.
pub(crate) fn rails_match_surface_iso_v(
    surface: &BSplineSurface,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
) -> Result<bool> {
    skin_follows_rails(surface, rail1, rail2, approx_tol_3d, None)
}

fn skin_follows_rails(
    surface: &BSplineSurface,
    rail1: &BSplineCurve,
    rail2: &BSplineCurve,
    approx_tol_3d: f64,
    tangents: Option<[[Vec3; 2]; 2]>,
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
    if let Some(ends) = tangents {
        for (boundary, expected) in [iso1, iso2].into_iter().zip(ends) {
            let Some(actual) = clamped_tangents(boundary) else {
                return Ok(false);
            };
            for (dir, want) in actual.into_iter().zip(expected) {
                if !dir
                    .angle_between(want)
                    .is_ok_and(|angle| angle <= crate::geom::tol::ANG_TOL_RAD)
                {
                    return Ok(false);
                }
            }
        }
    }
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

    /// The arcs of a rational quadratic section, including an edited end (one arc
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
/// takes the arc count of its nearest circle. When the radius vanishes the
/// angle need not vanish. Keep that circle's weights then (a variable round
/// ending in a point was 3.4e-4 off its balls, 8.1e-5 with the circle's).
///
/// When the rails meet on a ball of fixed positive radius the minor arc's
/// angle tends to zero, so its middle weight tends to one. Use the limit:
/// scaling the point by the neighbouring weight and dividing back can move
/// just the middle pole by one ulp, leaving a nonzero transverse derivative
/// where the section must collapse exactly.
///
/// The limit belongs to each point section: `fixed_minor_arc` answers for a
/// point section at its parameter, as one round can vanish at one end and
/// close on tangent faces at the other. So does its donor: the nearest of the
/// sections that are circles on entry, never a point section already given
/// its circle's arcs (and perhaps unit weights).
///
/// Returns whether a point was replaced.
fn collapse_point_sections(
    sections: &mut [BSplineCurve],
    params: &[f64],
    fixed_minor_arc: impl Fn(&BSplineCurve, f64) -> Result<bool>,
) -> Result<bool> {
    let mut collapsed = false;
    let circles = sections
        .iter()
        .map(|c| ArcCounts::arcs_of(c).map(|n| n.is_some()))
        .collect::<Result<Vec<bool>>>()?;
    for i in 0..sections.len() {
        let Some(section) = sections.get(i) else {
            continue;
        };
        let Some(start) = section_point(section)? else {
            continue;
        };
        let at = params.get(i).copied().unwrap_or_default();
        let fixed = fixed_minor_arc(section, at)?;
        let mut nearest: Option<(f64, usize)> = None;
        for (j, (&is_circle, &t)) in circles.iter().zip(params).enumerate() {
            if is_circle && nearest.is_none_or(|(d, _)| (t - at).abs() < d) {
                nearest = Some(((t - at).abs(), j));
            }
        }
        let Some(mut circle) = nearest.and_then(|(_, j)| sections.get(j).cloned()) else {
            continue;
        };
        for j in 0..circle.number_control_points()? {
            let w = if fixed {
                1.0
            } else {
                circle
                    .control_point(ControlPointForm::EuclideanRational, j)?
                    .1
            };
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

/// Give the halves of a split quadratic the same parameterisation as two
/// equal arcs before interpolating sections. Scaling homogeneous Bezier
/// poles by 1, s, s² changes t to s t / (1 - t + s t), preserving the
/// complete edited arc and its chord bound. With s = 1/sqrt(w) toward
/// the join, both end weights become one. The second half runs back
/// from its own end. Circles made as two arcs already have a unit join.
fn unit_join_weight(section: &mut BSplineCurve) -> Result<()> {
    if ArcCounts::arcs_of(section)? != Some(2) || section.number_control_points()? != 5 {
        return Ok(());
    }
    let form = ControlPointForm::EuclideanRational;
    let (join, w) = section.control_point(form, 2)?;
    if w == 1. {
        return Ok(());
    }
    if !w.is_finite() || w <= 0. {
        return Err(defect(
            OP_CIRC,
            "a split circular section has a positive join weight",
        ));
    }
    for i in [1, 3] {
        let (p, a) = section.control_point(form, i)?;
        section.set_control_point(form, i, p, a / w.sqrt())?;
    }
    section.set_control_point(form, 2, join, 1.)?;
    Ok(())
}

/// The point of a point section (upstream's degree 1 point curve), `None` for
/// another section.
fn section_point(section: &BSplineCurve) -> Result<Option<Point3>> {
    if section.degree()? != 1 || section.number_control_points()? != 2 {
        return Ok(None);
    }
    let (start, _) = section.control_point(ControlPointForm::EuclideanRational, 0)?;
    let (end, _) = section.control_point(ControlPointForm::EuclideanRational, 1)?;
    Ok((start == end).then_some(start))
}

/// Whether a point section lies on `centre` at its parameter: there the
/// section's radius vanishes, and its angle need not.
fn point_section_on_centre(
    k: &Kernel,
    sections: &[BSplineCurve],
    params: &[f64],
    centre: &Curve,
    tol: f64,
) -> Result<bool> {
    for (section, &t) in sections.iter().zip(params) {
        let Some(point) = section_point(section)? else {
            continue;
        };
        if point.distance(centre.evaluate_point(k, t)?) < tol {
            return Ok(true);
        }
    }
    Ok(false)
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

/// The section generator omits a station whose radii disagree by
/// more than a tenth of the first radius. A refit must omit it too.
pub(super) fn section_radii_disagree(first: f64, second: f64) -> bool {
    (first - second).abs() > first / 10.0
}

/// Exact sections must reach both rails to `MODEL_TOL` (T-7758). A short
/// arc above that gap still has an end tangent and a chord to check.
/// This applies after snapping coincident rail ends to their midpoint.
pub(super) fn exact_point_section(gap: f64, tolerance: f64) -> bool {
    gap < tolerance && gap <= crate::nurbs::math::MODEL_TOL
}

/// Keep the original arc through the generator's analytic cutoff.
/// Above it, only a gap inside the fit band permits editing the arc.
/// Otherwise the section is a separate interpolating curve.
pub(super) fn retains_arc(gap: f64, tolerance: f64) -> bool {
    gap <= ANALYTIC_TOL || gap < tolerance * 4.0
}

/// A prospective section must survive the same radius and angle checks
/// as the generator. A radial gap alone does not determine an arc.
pub(super) fn usable_section(r: Vec3, s: Vec3) -> Result<bool> {
    Ok(section_sweep(r, s)?.is_some_and(usable_sweep))
}

fn usable_sweep(angle: f64) -> bool {
    (EFF_ZERO_SQRT..=PI - EFF_ZERO_SQRT).contains(&angle)
}

fn section_sweep(r: Vec3, s: Vec3) -> Result<Option<f64>> {
    let (a, b) = (r.length(), s.length());
    if a < EFF_ZERO || b < EFF_ZERO || section_radii_disagree(a, b) {
        return Ok(None);
    }
    Ok(Some(r.unitize()?.angle_between(s.unitize()?)?))
}

/// Use the same frame and oriented sweep for a proposed end section
/// and for the arc that is actually passed to the skin.
fn section_placement(
    cent: Point3,
    v1: Vec3,
    v2: Vec3,
    complement: bool,
) -> Result<(Axis2Placement, f64, Vec3)> {
    const OP: &str = OP_CIRC;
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
    if complement {
        y_vec = -y_vec;
        angle = 2.0 * PI - angle;
    }

    // make coordinate system object
    let x_vec = x_vec.unitize()?;
    let y_vec = y_vec.unitize()?;
    let mut placement = Axis2Placement::default();
    placement.set_canonical(cent, x_vec, y_vec)?;

    Ok((placement, angle, z_vec))
}

/// A change to an end pole or a replacement cubic invalidates the
/// circle's sagitta. Bound the stored poles of each half span in the
/// convex tube around the chord. The common midpoint lies between
/// the two innermost half controls.
fn section_fits_chord(arc: &BSplineCurve, a: Point3, b: Point3, tol: f64) -> Result<bool> {
    use crate::blend::fillet_section::interval::{box3, Ivl};
    let origin = box3::boxed([a.x, a.y, a.z]);
    let chord = box3::subtract(box3::boxed([b.x, b.y, b.z]), origin);
    let len2 = box3::norm_squared(chord);
    if len2.lo <= 0. || !len2.is_finite() {
        return Ok(false);
    }
    let inside = |v| {
        // Any parameter in [0,1] gives a witness. Enclose its distance
        // using the stored homogeneous pole and the actual endpoints.
        let t = (box3::dot(v, chord) / len2).mid().clamp(0., 1.);
        let distance = box3::norm(box3::subtract(v, box3::scale(chord, Ivl::from(t))));
        distance.is_finite() && distance.hi <= tol
    };
    let curve = arc.nurb_ref()?;
    if curve.degree() == 3 && !curve.is_rational() {
        let [a, p, q, b] = curve.cpts() else {
            return Err(defect(
                OP_CIRC,
                "the two-point interpolant is one polynomial cubic",
            ));
        };
        let [a, p, q, b] =
            [a, p, q, b].map(|h| box3::subtract(box3::boxed([h.x, h.y, h.z]), origin));
        let half = |x, y| box3::scale(box3::add(x, y), Ivl::from(0.5));
        let (u, w, v) = (half(a, p), half(p, q), half(q, b));
        return Ok([a, u, half(u, w), half(w, v), v, b].into_iter().all(inside));
    }
    let invalid = || {
        defect(
            OP_CIRC,
            "the circle builder returns positive quadratic spans with unit end weights",
        )
    };
    let poles = curve.cpts();
    if curve.degree() != 2 || poles.len() < 3 || poles.len() % 2 == 0 {
        return Err(invalid());
    }
    for span in poles.windows(3).step_by(2) {
        let [left, middle, right] = span else {
            return Err(invalid());
        };
        if !(middle.w > 0. && middle.w.is_finite()) {
            return Err(invalid());
        }
        let mid = box3::boxed([middle.x, middle.y, middle.z]);
        let weight = Ivl::from(middle.w);
        let rel = box3::subtract(mid, box3::scale(origin, weight));
        for end in [left, right] {
            if end.w.to_bits() != 1_f64.to_bits() {
                return Err(invalid());
            }
            let v = box3::subtract(box3::boxed([end.x, end.y, end.z]), origin);
            let half = box3::add(v, rel).map(|x| x / (Ivl::from(1.) + weight));
            if !inside(v) || !inside(half) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Sample a section the same way for refinement and construction.
/// On a rational rail the point-only evaluator can round differently.
fn section_sample(values: &[Vec3]) -> Result<(Point3, Vec3)> {
    match *values {
        [p, d, ..] => Ok((p, d)),
        _ => Err(defect(OP_CIRC, ONE_DERIVATIVE)),
    }
}

fn rail_sample(rail: &BSplineCurve, t: f64) -> Result<(Point3, Vec3)> {
    section_sample(&rail.evaluate(t, 1, true, false)?)
}

fn center_sample(k: &Kernel, center: &Curve, t: f64) -> Result<(Point3, Vec3)> {
    section_sample(&center.evaluate(k, t, 1, true, false)?)
}

/// Use the same tangent evaluations and rounded interpolation poles
/// for the chord bound as for the section passed to the skin.
fn fit_section_to_rails(
    a: &mut BSplineCurve,
    p1: Point3,
    p2: Point3,
    keep_arc: bool,
) -> Result<()> {
    if keep_arc {
        // move the arc endPoints to lie directly on the rail curves
        a.edit_end_point(p1, true, None)?;
        a.edit_end_point(p2, false, None)?;
    } else {
        let ivl = a.natural_interval();
        let start_tan = tangent_at(a, ivl.min(), OP_CIRC)?;
        let end_tan = tangent_at(a, ivl.max(), OP_CIRC)?;
        let points = [p1, p2];
        let mut vectors = [start_tan, end_tan];

        BSplineCurve::fair_blend_curve_derivatives(&points, &mut vectors, None, false)?;
        *a = BSplineCurve::create_interpolating_curve(
            ParamMethod::Uniform,
            3,
            3,
            &points,
            &vectors,
            None,
            true,
        )?;
    }
    Ok(())
}

fn mirror_plane(a: Point3, b: Point3, normal: Vec3) -> Result<Axis2Placement> {
    let mut plane = Axis2Placement::default();
    plane.set_canonical(a, (b - a).unitize()?, normal.unitize()?)?;
    Ok(plane)
}

fn adjusted_section_fits(
    a: Point3,
    b: Point3,
    center: Point3,
    tol: f64,
    mirror: bool,
) -> Result<bool> {
    let (r, s) = (a - center, b - center);
    let (placement, angle, normal) = section_placement(center, r, s, false)?;
    let mut arc = BSplineCurve::create_circle_segment(
        3,
        &placement,
        r.length(),
        0.,
        angle * 180. / PI,
        NurbCircleParam::Quadratic,
    )?;
    fit_section_to_rails(
        &mut arc,
        a,
        b,
        retains_arc((r.length() - s.length()).abs(), tol),
    )?;
    if mirror {
        arc = arc.create_mirror_curve(&mirror_plane(a, b, normal)?)?;
    }
    section_fits_chord(&arc, a, b, tol)
}

/// At most one station per halving on each rail at either end.
/// Allow a repair and a confirming pass for every such proposal.
/// Pool the passes so a cluster can borrow from simpler proposals.
/// Each pass visits at most the initial rail length plus one knot
/// per halving per end, so the total work stays linear in input size.
const POINT_REPAIR_PASSES: usize = 2 * 2 * 2 * f64::MANTISSA_DIGITS as usize;

/// At the end of a constant-radius round that narrows to a point, the two rails
/// can be quite straight even where the arc between them changes rapidly. The
/// knots from the rails alone then leave the skin's first interior row off the
/// limiting tangent plane. At small radii a chord can meet the positional
/// tolerance and still make a large angle with the tangent at its ends.
///
/// The chord of a circle of radius r and sagitta h has length squared
/// 4h(2r - h). Its angle to the end tangent is half the angle subtended
/// at the centre, so a turn of at most a requires length <= 2r sin(a).
/// Knot insertion preserves both rails. When the midpoint is another
/// point or its sweep is too small but has a real opening, search the wider half. A gap in
/// the radii instead moves the outer bound toward the tip. A complementary
/// arc has a different limit and is checked in `cross_section_at`.
///
/// A station the skin's knot fix-up would move is refused ([`TraceFailure::KnotUnionTooClose`])
/// before either rail is edited, also where it spreads a short pair below
/// into the station.
fn refine_point_span(
    k: &Kernel,
    [rail1, rail2]: [&mut BSplineCurve; 2],
    knots: &mut Vec<f64>,
    at_start: bool,
    repair_passes: &mut usize,
    center_line: &Curve,
    tol: f64,
    mirror: bool,
) -> Result<()> {
    let ivl = rail1.natural_interval();
    let tip = if at_start { ivl.min() } else { ivl.max() };
    let radius = rail_sample(rail1, tip)?
        .0
        .distance(center_sample(k, center_line, tip)?.0);
    if radius <= tol {
        return Ok(());
    }
    let positional = |r: f64| 2.0 * (tol * (2.0 * r - tol)).sqrt();
    let tangent = 2.0 * crate::math::det::sin(crate::geom::tol::ANG_TOL_RAD);
    let position = positional(radius);
    let chord = position.min(radius * tangent);
    // A subminimum sweep can grow toward the wider end only if
    // the smallest constructible arc fits the tip's chord budget.
    let min_arc_fits = 2. * radius * crate::math::det::sin(EFF_ZERO_SQRT / 2.) <= chord;
    // A row of point sections can precede the first chord. Start the
    // search at the last point so a midpoint never crosses a held knot.
    let mut offset = 1;
    let mut inner = tip;
    let mut skipped = None;
    // Bound the entire search, including probes that add no station.
    // Halving close to zero can otherwise traverse the exponent range.
    let mut halvings = 0;
    loop {
        k.check_cancelled(OP_CIRC)?;
        let n = knots.len();
        let near = if at_start {
            offset
        } else {
            sub(n, offset + 1, OP_CIRC)?
        };
        let t = knot(knots, near, OP_CIRC)?;
        let (a, b) = (rail_sample(rail1, t)?.0, rail_sample(rail2, t)?.0);
        let width = a.distance(b);
        if exact_point_section(width, tol) {
            if offset == n - 1 {
                return Ok(());
            }
            inner = t;
            offset += 1;
            continue;
        }
        let mut held_arc = false;
        let mut angular = radius * tangent;
        if width <= position {
            let center = center_sample(k, center_line, t)?.0;
            let (r, s) = (a - center, b - center);
            let local = radius.min(r.length()).min(s.length());
            angular = local * tangent;
            if usable_section(r, s)? {
                let gap = (r.length() - s.length()).abs();
                if retains_arc(gap, tol) {
                    held_arc = width <= positional(local)
                        && (gap <= ANALYTIC_TOL
                            || adjusted_section_fits(a, b, center, tol, mirror)?);
                    if held_arc && width <= angular {
                        return Ok(());
                    }
                } else if width <= angular && adjusted_section_fits(a, b, center, tol, mirror)? {
                    return Ok(());
                }
            }
        }
        let outer = skipped.unwrap_or(t);
        let mid = f64::midpoint(inner, outer);
        let (p, q) = (rail_sample(rail1, mid)?.0, rail_sample(rail2, mid)?.0);
        let center = center_sample(k, center_line, mid)?.0;
        let (r, s) = (p - center, q - center);
        // Unequal radii can converge toward the tip. Continue the
        // bisection without installing an omitted section as a knot.
        let skip = r.length() >= EFF_ZERO
            && s.length() >= EFF_ZERO
            && section_radii_disagree(r.length(), s.length());
        let point = exact_point_section(p.distance(q), tol);
        let sweep = if point || skip {
            None
        } else {
            section_sweep(r, s)?
        };
        let unusable = !point && !skip && !sweep.is_some_and(usable_sweep);
        // A radial gap alone is not an opening. Apply the same point
        // test to the chord after projecting both ends to the tip radius.
        let wider = min_arc_fits
            && sweep.is_some_and(|a| {
                a < EFF_ZERO_SQRT
                    && !exact_point_section(2. * radius * crate::math::det::sin(a / 2.), tol)
            });
        let exhausted = mid == inner || mid == outer || halvings == f64::MANTISSA_DIGITS as usize;
        // A point midpoint does not rule out an angular arc farther
        // out. Only fall back there if every chord meeting the angular
        // bound would itself be classified as a point.
        // Even a positionally acceptable arc cannot span a radial
        // gap with no section plane. Keep it only for an opening.
        if held_arc && (wider || (point && exact_point_section(angular, tol))) {
            return Ok(());
        }
        if exhausted || (unusable && !wider) {
            return Err(SolidError::blend(
                OP_CIRC,
                crate::error::blend::BlendFailure::NotCertified {
                    halvings,
                    stations: n,
                },
            ));
        }
        halvings += 1;
        if point || wider {
            // Search between this probe and the wider station:
            // a steeply opening span can have an arc between them.
            inner = mid;
            continue;
        }
        if skip {
            skipped = Some(mid);
            continue;
        }
        // A station must survive the skin's knot fix-up on both rails,
        // even if the span was already too short before subdivision.
        for rail in [&*rail1, &*rail2] {
            let held = rail.nurb_ref()?.knots();
            let mut repair = || {
                k.check_cancelled(OP_CIRC)?;
                *repair_passes = repair_passes.checked_sub(1).ok_or_else(|| {
                    SolidError::blend(
                        OP_CIRC,
                        crate::error::blend::BlendFailure::NotCertified {
                            halvings,
                            stations: n,
                        },
                    )
                })?;
                Ok(())
            };
            if let Some(knots) = knot_insertion_check(held, EFF_ZERO_PARAM)(mid, &mut repair)? {
                let cause = TraceFailure::KnotUnionTooClose { knots };
                return Err(SolidError::blend_trace(OP_CIRC, cause));
            }
        }
        // Insert into exact copies, kept only if both rails gain the
        // station. A knot one rail refuses, or one the knot fix-up merges
        // into a neighbour, leaves both rails and `knots` as they were.
        let mut next = [rail1.clone_exact(), rail2.clone_exact()];
        for (copy, rail) in next.iter_mut().zip([&*rail1, &*rail2]) {
            let stations = rail.knots(None)?.0.len();
            copy.insert_one_knot(mid, 1)?;
            if copy.knots(None)?.0.len() <= stations {
                return Err(SolidError::blend_trace(
                    OP_CIRC,
                    TraceFailure::RailKnotsNotRefinable { knots: n },
                ));
            }
        }
        [*rail1, *rail2] = next;
        *knots = rail1.knots(None)?.0;
        // Inserting a knot preserves both curves. The last point
        // probe still brackets the next arc with the new station.
        // Restarting at the tip can exhaust the halving budget when
        // the angular limit lies just above the point threshold.
        skipped = None;
    }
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
    let spans = [
        [knot(&knts, 0, op)?, knot(&knts, 1, op)?],
        [
            knot(&knts, sub(n, 2, op)?, op)?,
            knot(&knts, sub(n, 1, op)?, op)?,
        ],
    ];
    // Insertion already repairs the knot vector. A lost midpoint can
    // leave a vector that looks stable but has an extra end knot.
    let mids = spans.map(|[lo, hi]| f64::midpoint(lo, hi));
    let mut next = [rail1.clone_exact(), rail2.clone_exact()];
    for rail in &mut next {
        for mid in mids {
            rail.insert_one_knot(mid, 1)?;
        }
        let held = rail.nurb_ref()?.knots();
        for (i, ([lo, hi], mid)) in spans.into_iter().zip(mids).enumerate() {
            if !(lo < mid && mid < hi && held.contains(&mid)) {
                let knots = if i == 0 { [lo, mid] } else { [mid, hi] };
                return Err(SolidError::blend_trace(
                    op,
                    TraceFailure::KnotUnionTooClose { knots },
                ));
            }
        }
        if let Some(knots) = knots_fixup_would_move(held, EFF_ZERO_PARAM) {
            return Err(SolidError::blend_trace(
                op,
                TraceFailure::KnotUnionTooClose { knots },
            ));
        }
    }
    [*rail1, *rail2] = next;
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
    /// first get knots until they have four). Rails with different knots or degrees
    /// are synchronised. A multi-span centre on their domain keeps its own knots
    /// and is evaluated at the rail parameters. A point curve where the rails meet within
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
    /// `SM_ERR` for a zero radius, a zero or straight arc angle, too few sections, a
    /// knot insertion that adds no knot, or curves whose knot union has knots too close
    /// for a B-spline to keep ([`TraceFailure::KnotUnionTooClose`]). A refusal at
    /// synchronization precedes any edit. A later refusal at a point end leaves the
    /// section knots, meeting ends and earlier stations in place on both rails.
    /// The refused station is absent from both. Also `SM_ERR_INVALID_INPUT` from `Unitize`; those
    /// of the curve and surface constructions; [`SolidError::InvalidInput`] where
    /// upstream indexes past its cross sections (a second pass for a ruled or revolved
    /// surface), and for an `approx_tol_3d` that is not finite (before either rail is
    /// edited); [`SolidError::Cancelled`] for a kernel cancelled on entry (before any
    /// curve is edited); [`crate::error::blend::BlendFailure::NotCertified`] where the
    /// first span at a point end cannot be halved to an arc within the positional
    /// tolerance.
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
        // The synchronisation, the section knots and the meeting ends below
        // edit the caller's curves before the point span polls: a call
        // cancelled on entry returns before any of them.
        k.check_cancelled(OP)?;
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
        let knots = synchronize_section_curves(rail1, rail2, center_line)?;

        // local array for cross section curves and parameters
        let mut cross_sections: Vec<Option<BSplineCurve>> = Vec::new();
        let mut parameters_of_cross_sections: Vec<f64> = Vec::new();

        // Surface creation requires 4 or more cross sections so add
        // some extra knots if needed.
        let mut knots = add_section_knots(rail1, rail2, knots, true, OP)?;

        let mut repair_passes = POINT_REPAIR_PASSES;
        // Where the rails meet at an end of the fillet (a degenerate corner whose cross
        // section is a point, or a trace that ends where the blend closes up), both rails
        // end at that one point (not upstream: tangency-labs/smlib@5fdefb9, WR-594). Each
        // rail is lifted from its own surface, so their ends differ by up to the
        // approximation tolerance. At such an end the midpoint lies within half that
        // tolerance of both. The ends then agree for the exact point section below,
        // even where their original gap exceeded `MODEL_TOL`.
        let mut point_ends = [false; 2];
        for (end, point_end) in point_ends.iter_mut().enumerate() {
            let ivl = rail1.natural_interval();
            let t = if end == 0 { ivl.min() } else { ivl.max() };
            let (end1, end2) = (rail_sample(rail1, t)?.0, rail_sample(rail2, t)?.0);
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
            // The ordinary skin (`with_ordinary_point_skins`) takes none of what a point end
            // is given below.
            *point_end = !ball_radius_varies
                && !self.approximate_arcs
                && !self.complement
                && refines_point_skins();
        }
        let refine_ends = |left: &mut BSplineCurve,
                           right: &mut BSplineCurve,
                           stations: &mut Vec<f64>,
                           passes: &mut usize|
         -> Result<()> {
            for (end, point) in point_ends.into_iter().enumerate() {
                if point {
                    refine_point_span(
                        k,
                        [left, right],
                        stations,
                        end == 0,
                        passes,
                        center_line,
                        approx_tol_3d,
                        self.mirror,
                    )?;
                }
            }
            Ok(())
        };
        refine_ends(rail1, rail2, &mut knots, &mut repair_passes)?;

        // when center, rail1, and rail2 curves are parallel lines - NewSurf = RuledSurface
        // when center, rail1, and rail2 curves are arcs           - NewSurf = SurfaceOfRevolution
        // else                                                    - NewSurf = Skinned Surface
        let (sweep, revolve, arc) =
            circle_swept_or_revolved(k, center_line, rail1, rail2, approx_tol_3d)?;
        // A ruled surface between two points or a revolution of a point
        // is only a curve. Rails can still open between those ends even
        // when they stay within the positional tolerance of that curve.
        let [first_point, last_point] = point_ends;
        let sweep = sweep && !(first_point && last_point);
        let revolve = revolve && !first_point;

        // A span can be short even when both rails have the very same
        // knots. Only the general skin repairs them. The analytic paths
        // have proved position but can also miss a short end tangent.
        let original = (rail1, rail2);
        let close = if (sweep || revolve) && !need_g1_continuity {
            None
        } else {
            knots_fixup_would_move(original.0.nurb_ref()?.knots(), EFF_ZERO_PARAM)
                .or(knots_fixup_would_move(
                    original.1.nurb_ref()?.knots(),
                    EFF_ZERO_PARAM,
                ))
                .filter(|_| refines_point_skins())
        };
        // A grouped last knot can precede the end it represents.
        // Always build the last analytic section at the actual end.
        if sweep || revolve {
            let end = knots
                .last_mut()
                .ok_or_else(|| defect(OP, "a rail has end knots"))?;
            *end = original.0.natural_interval().max();
        }
        let constraints = if let Some(knots) = close.filter(|_| need_g1_continuity) {
            let ends = |rail: &BSplineCurve| {
                clamped_tangents(rail.nurb_ref()?).ok_or_else(|| {
                    SolidError::blend_trace(OP, TraceFailure::KnotUnionTooClose { knots })
                })
            };
            Some([ends(original.0)?, ends(original.1)?])
        } else {
            None
        };
        let finish = |surface: BSplineSurface, left: &BSplineCurve, right: &BSplineCurve| {
            if let Some(knots) = close {
                k.check_cancelled(OP)?;
                let net = surface
                    .gw_nurb()
                    .ok_or_else(|| defect(OP, "a skin has a control net"))?;
                let domain = surface.natural_uv_domain().u_interval();
                let stable = knots_fixup_would_move(net.u_knots(), EFF_ZERO_PARAM).is_none()
                    && knots_fixup_would_move(net.v_knots(), EFF_ZERO_PARAM).is_none();
                if !stable
                    || domain != left.natural_interval()
                    || domain != right.natural_interval()
                    || !skin_follows_rails(&surface, left, right, approx_tol_3d, constraints)?
                {
                    return Err(SolidError::blend_trace(
                        OP,
                        TraceFailure::KnotUnionTooClose { knots },
                    ));
                }
            }
            Ok(surface)
        };
        let mut work;
        let (rail1, rail2) = if close.is_some() && !(sweep || revolve) {
            work = (
                rail_for_skin(k, original.0, &mut repair_passes)?,
                rail_for_skin(k, original.1, &mut repair_passes)?,
            );
            knots = work.0.knots(None)?.0;
            // Knot repair can move the first non-point section. Check
            // the actual working rails against the same chord limits.
            refine_ends(&mut work.0, &mut work.1, &mut knots, &mut repair_passes)?;
            (&mut work.0, &mut work.1)
        } else {
            (&mut *original.0, &mut *original.1)
        };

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
            if let Some(mut c) = c {
                if arcs.differ() && arcs.most == 2 {
                    unit_join_weight(&mut c)?;
                }
                sections.push(c);
                params.push(t);
            }
        }

        // Every surface must span both rails. Interior stations can be omitted
        // for unequal radii, but no section can replace a missing end.
        let ivl = rail1.natural_interval();
        if (params.first() != Some(&ivl.min()) || params.last() != Some(&ivl.max()))
            && refines_point_skins()
        {
            return Err(SolidError::blend_trace(
                OP,
                TraceFailure::TooFewCrossSections {
                    sections: sections.len(),
                },
            ));
        }

        // A point section keeps the adjacent arc structure (WR-711). A round
        // square to its edge has no ball (`ball_radius_varies` is false for it), so
        // a point on the centre line marks a vanishing radius, not a fixed one.
        // Each point section is classified on its own.
        if arcs.on {
            let fixed_ball = !ball_radius_varies && !self.complement;
            let centre: &Curve = center_line;
            let collapsed = collapse_point_sections(&mut sections, &params, |section, t| {
                Ok(fixed_ball
                    && !point_section_on_centre(
                        k,
                        core::slice::from_ref(section),
                        &[t],
                        centre,
                        approx_tol_3d,
                    )?
                    && refines_point_skins())
            })?;
            // Each tip has its own weight limit by now. Keep the join of two
            // equal arcs C1 between the stations too (#3750).
            if collapsed && arcs.most == 2 && fixed_ball && !self.mirror {
                smooth_two_arc_sections(k, &mut sections)?;
            }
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
            return finish(surface, original.0, original.1);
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
            return finish(surface, original.0, original.1);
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
            // for NewSurface start and end boundaries
            for (kkk, slot) in deriv_surfs.iter_mut().enumerate() {
                // We need to provide cross-boundary derivative surface
                // for skinned-surface creation.
                let (gen_curve, t) = if kkk == 1 {
                    (last_section, ivl.max())
                } else {
                    (first_section, ivl.min())
                };

                // A knot repair may change the end leg. Constrain the
                // skin with the original derivatives and check the result.
                let (st, end) = match constraints {
                    Some([[a, b], [c, d]]) => {
                        if kkk == 0 {
                            (a, c)
                        } else {
                            (b, d)
                        }
                    }
                    None => (tangent_at(rail1, t, OP)?, tangent_at(rail2, t, OP)?),
                };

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
        let surface = equalise_closed_seam_rows(k, fillet_surface, approx_tol_3d, OP)?;
        finish(surface, original.0, original.1)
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

            let (mut cent, cent_d) = center_sample(k, center_line, t)?;
            let (p1, d1) = rail_sample(rail1, t)?;
            let (p2, d2) = rail_sample(rail2, t)?;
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
            if exact_point_section(gap, approx_tol_3d)
                || (self.approximate_arcs && gap < approx_tol_3d)
            {
                // As the chord closes the complementary arc approaches a
                // full circle. Only a vanishing radius permits a point.
                // Use the section centre after the varying-ball adjustment.
                // The replacement point is on the rim, so the far side
                // can be a diameter away. Bound both adjusted radii.
                if self.complement
                    && ![p1, p2].into_iter().all(|p| {
                        crate::geom::certified::distance(p, cent)
                            .at_most(approx_tol_3d * 0.5)
                            .is_yes()
                    })
                    && refines_point_skins()
                {
                    return Err(SolidError::blend(
                        OP_CIRC,
                        crate::error::blend::BlendFailure::NotCertified {
                            halvings: 0,
                            stations: knots.len(),
                        },
                    ));
                }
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
            } else if section_radii_disagree(radius1, radius2) {
                // skip adding a cross section for this parameter value
                // But put something into the arrays (on 1st pass), to keep the indexing correct. [B663]
                if kkk == 0 {
                    parameters_of_cross_sections.push(t);
                    cross_sections.push(None);
                }
                continue;
            }

            let (placement, angle, z_vec) = section_placement(cent, v1, v2, self.complement)?;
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
                // Second pass of exact circles (WR-711). Keep the
                // sections compatible with the largest arc count.
                let slot = section_mut(cross_sections, knot_index, OP)?;
                let Some(current) = slot.as_mut() else {
                    continue;
                };
                if ArcCounts::arcs_of(current)?.is_none_or(|n| n >= arcs.most) {
                    continue;
                }
                // The chord proof at a fixed point end holds for the edited
                // quadratic, including a mirror. Split that curve in place.
                // Splitting retains the parameter too. Before skinning,
                // unit_join_weight matches the equal arcs' unit join.
                if !ball_radius_varies
                    && !self.complement
                    && arcs.most == 2
                    && (radius1 - radius2).abs() > ANALYTIC_TOL
                    && Self::has_point_end([rail1, rail2], approx_tol_3d)?
                    && refines_point_skins()
                {
                    current.insert_one_knot(current.natural_interval().evaluate(0.5), 2)?;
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
                if (radius1 - radius2).abs() > ANALYTIC_TOL {
                    a.edit_end_point(p1, true, None)?;
                    a.edit_end_point(p2, false, None)?;
                }
                if self.mirror {
                    let mirror = mirror_plane(p1, p2, z_vec)?;
                    a = a.create_mirror_curve(&mirror)?;
                }
                *slot = Some(a);
                continue;
            }

            // on 1st pass - See if we have a non-circle case
            if kkk == 0 && (radius1 - radius2).abs() > ANALYTIC_TOL {
                let a = arc.as_mut().ok_or_else(|| defect(OP, FIRST_PASS_ARC))?;
                // Tweak arc or create a blend curve using railPoints and current pArc tangents
                // to interpolate the railCurve sample points
                fit_section_to_rails(
                    a,
                    p1,
                    p2,
                    retains_arc((radius1 - radius2).abs(), approx_tol_3d),
                )?;
            }

            // When asked - mirror the cross section
            if self.mirror {
                let mirror = mirror_plane(p1, p2, z_vec)?;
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

    /// The chord at 1/4 is short enough, but the centre at height
    /// (1 - 4t)^2 + h leaves unequal radii there for h = 0.001.
    /// At h = 0.02 the generator makes a cubic at 1/4. Both need
    /// the arc at 1/8. A centred rail pair at h = 0.02 retains
    /// the arc, but it turns too far. At h = 1 the arc at 1/4 fits.
    #[test]
    fn point_span_checks_the_first_retained_section() {
        let k = Kernel::default();
        for (h, y, first) in [
            (0.001, 0., 0.125),
            (0.02, 0., 0.125),
            (0.02, 0.01, 0.125),
            (1., 0., 0.25),
        ] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., 0.02, 0.));
            for t in [0.25, 0.5, 0.75] {
                a.insert_one_knot(t, 1).unwrap();
                b.insert_one_knot(t, 1).unwrap();
            }
            let poles = vec![
                CPoint::new(0., 0., 1. + h, NOW),
                CPoint::new(0.5, 0.5 * y, -3. + h, NOW),
                CPoint::new(1., y, 9. + h, NOW),
            ];
            let centre = BSplineCurve::from_nurb(
                NurbCurve::new(poles, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap(),
                3,
                false,
            );
            let mut center = Curve::from(centre);
            CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-5, false)
            .unwrap();
            assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
            assert_eq!(a.knots(None).unwrap().0[1], first);
            let c = center.evaluate_point(&k, first).unwrap();
            let gap = (a.evaluate_point(first).unwrap().distance(c)
                - b.evaluate_point(first).unwrap().distance(c))
            .abs();
            assert!(gap < 4e-5);
        }
    }

    #[test]
    fn a_cubic_chord_uses_the_stored_half_hulls() {
        // Translate the retained 1/128 section. Its tangent-based
        // reconstruction bounds the first half by 0.0006489403052,
        // but the stored half control is 0.0006489403105 from the chord.
        let a = p(0., 1024., 1024.);
        let b = a + Vec3::new(0., 0.66 / 128., 0.75 / 128.);
        let center = a + Vec3::Z;
        for (tol, fits) in [(0.000_648_940_308, false), (0.000_648_941, true)] {
            assert_eq!(
                adjusted_section_fits(a, b, center, tol, false).unwrap(),
                fits
            );
        }
    }

    #[test]
    fn a_weighted_station_uses_the_section_builders_samples() {
        let t = 1. / 128.;
        let start = p(-1., 1024., 1024.);
        let at = start + Vec3::X;
        let end = at + Vec3::X;
        let mut a = bent(t, [start, at, end]);
        let centre = Curve::from(bent(t, [start, at, end].map(|p| p + Vec3::Z)));
        let w = 1.9;
        let poles = vec![
            CPoint::new(-1., start.y, start.z, 1.),
            CPoint::new(0., w * (at.y + 0.66 * t), w * (at.z + 0.75 * t), w),
            CPoint::new(1., end.y + 0.66, end.z + 0.75, 1.),
        ];
        let mut b = BSplineCurve::from_nurb(
            NurbCurve::new(poles, 1, vec![0., 0., t, 1., 1.]).unwrap(),
            3,
            false,
        );
        let mut knots = a.knots(None).unwrap().0;
        let mut passes = POINT_REPAIR_PASSES;
        let tol = 0.000_648_940_310_504;
        // The rational point differs by one ulp between point-only
        // evaluation and evaluation with the tangent used for skinning.
        let sample = b.evaluate(t, 1, true, false).unwrap()[0];
        let point = b.evaluate_point(t).unwrap();
        assert_ne!(point, sample);
        assert!(!adjusted_section_fits(at, point, at + Vec3::Z, tol, false).unwrap());
        assert!(adjusted_section_fits(at, sample, at + Vec3::Z, tol, false).unwrap());
        refine_point_span(
            &Kernel::default(),
            [&mut a, &mut b],
            &mut knots,
            true,
            &mut passes,
            &centre,
            tol,
            false,
        )
        .unwrap();
        assert_eq!(knots, [0., t, 1.]);
    }

    /// Repair moves the first station from 1.199e-8 to 1.212e-8.
    /// The new chord can exceed the angular limit even though the
    /// displacement of the fitted rail stays within tolerance.
    #[test]
    fn a_moved_first_station_must_still_fit_the_point_end() {
        let first = 1.199e-8;
        let r = 0.03;
        let width = 2. * r * det::sin(crate::geom::tol::ANG_TOL_RAD);
        let z = width * width / (2. * r);
        let y = (width * width - z * z).sqrt();
        let make = |points: [Point3; 4]| {
            let poles = points.map(|p| CPoint::new(p.x, p.y, p.z, NOW)).to_vec();
            let knots = vec![0., 0., first, 0.5, 1., 1.];
            BSplineCurve::from_nurb(NurbCurve::new(poles, 1, knots).unwrap(), 3, false)
        };
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        for (inset, fits) in [(1e-6, true), (1e-13, false)] {
            let at = [0., first, 0.5, 1.];
            let mut a = make(at.map(|x| p(x, 0., 0.)));
            let mut b = make([
                p(0., 0., 0.),
                p(first, y - inset, z),
                p(0.5, r * 0.1, r * (1. - 0.99f64.sqrt())),
                p(1., r * 0.2, r * (1. - 0.96f64.sqrt())),
            ]);
            let mut c = Curve::from(make(at.map(|x| p(x, 0., r))));
            let result = fsg.create_surface_from_curves(
                &Kernel::default(),
                &mut c,
                &mut a,
                &mut b,
                1e-5,
                false,
            );
            if fits {
                result.unwrap();
            } else {
                // The required half station is too close to the tip.
                assert_eq!(
                    result.unwrap_err(),
                    SolidError::blend_trace(
                        OP_CIRC,
                        TraceFailure::KnotUnionTooClose {
                            knots: [0., EFF_ZERO_PARAM * 1.01 / 2.]
                        }
                    )
                );
            }
        }
    }

    /// Both chords fit the tip circle, but the rails require a cubic.
    /// The wider hull leaves the chord tube. The next one fits, so
    /// further stations would perturb a span the skin already resolves.
    #[test]
    fn a_cubic_at_a_point_end_has_its_own_chord_bound() {
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.66, 0.75));
        let mut knots = a.knots(None).unwrap().0;
        refine_test_span(
            &Kernel::default(),
            &mut a,
            &mut b,
            &mut knots,
            true,
            1.,
            1e-3,
        )
        .unwrap();
        assert_eq!(knots[1], 1. / 128.);
        for (t, fits) in [(1. / 64., false), (1. / 128., true)] {
            let (x, y) = (a.evaluate_point(t).unwrap(), b.evaluate_point(t).unwrap());
            let c = x + Vec3::Z;
            assert!(!retains_arc((1. - y.distance(c)).abs(), 1e-3));
            for mirror in [false, true] {
                assert_eq!(adjusted_section_fits(x, y, c, 1e-3, mirror).unwrap(), fits);
            }
        }
    }

    /// The tip would allow a chord of 1e-7. At the held radius
    /// every shorter chord would be a point.
    #[test]
    fn a_point_midpoint_uses_the_radius_of_the_held_arc() {
        // The chord halfway along is half the tolerance. At 1e-5
        // this is a real arc above MODEL_TOL. At 1e-7 the chord
        // remains a point and the wider station must be kept.
        for (tol, z0, z1, expected) in [
            (1e-5, 5.74e-4, 5.72e-4, vec![0., 0.5, 1.]),
            (1e-7, 5.74e-6, 5.72e-6, vec![0., 1.]),
        ] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., tol, 0.));
            let centre = Curve::from(line(p(0., 0., z0), p(1., 0., z1)));
            let mut knots = a.knots(None).unwrap().0;
            let mut budget = POINT_REPAIR_PASSES;
            refine_point_span(
                &Kernel::default(),
                [&mut a, &mut b],
                &mut knots,
                true,
                &mut budget,
                &centre,
                tol,
                false,
            )
            .unwrap();
            assert_eq!(knots, expected);
        }
    }

    /// The ideal circle at the wider station fits. Moving its last pole
    /// onto the rail can put the middle of the arc outside the same tube.
    #[test]
    fn a_point_end_checks_the_adjusted_arc_against_the_chord() {
        use crate::math::det;
        let angle = 0.0088;
        for (r, first) in [(1., 1.), (0.99997, 0.5)] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(
                p(0., 0., 0.),
                p(1., r * det::sin(angle), 1. - r * det::cos(angle)),
            );
            let mut knots = a.knots(None).unwrap().0;
            refine_test_span(
                &Kernel::default(),
                &mut a,
                &mut b,
                &mut knots,
                true,
                1.,
                1e-5,
            )
            .unwrap();
            assert_eq!(knots[1], first);
        }
    }

    #[test]
    fn a_tiny_rail_gap_keeps_the_round_on_its_cylinder() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let (r, tol): (f64, f64) = (10., 1e-5);
        // (t, 4t/(1+4t^2), (1-4t^2)/(1+4t^2)) in homogeneous Bernstein form:
        // the sweep is 2 atan(2t), from a point at t = 0 through 90 degrees at 1/2.
        let poles: [[f64; 4]; 4] = [
            [0., 0., 1., 1.],
            [1. / 3., 4. / 3., 1., 1.],
            [2. / 3., 8. / 3., -1. / 3., 7. / 3.],
            [5., 4., -3., 5.],
        ];
        // A gap on each side of the analytic cutoff. Both are well below
        // the fit tolerance. Only the larger one triggers an edited split.
        for gap in [5e-9_f64, 2e-8] {
            let rho = r + gap;
            let net = poles
                .map(|[x, y, z, w]| CPoint::new(r * x, rho * y, rho * z, w))
                .to_vec();
            let knots = vec![0., 0., 0., 0., 1., 1., 1., 1.];
            let mut b = BSplineCurve::from_nurb(NurbCurve::new(net, 3, knots).unwrap(), 3, true);
            for i in 1..64 {
                b.insert_one_knot(f64::from(i) / 64., 1).unwrap();
            }
            let mut a = line(p(0., 0., r), p(r, 0., r));
            let mut centre = line(p(0., 0., 0.), p(r, 0., 0.));
            let skin = fsg
                .create_surface(
                    &k,
                    tol,
                    FilletSolverType::ConstRadius,
                    &mut centre,
                    &mut a,
                    &mut b,
                )
                .unwrap_or_else(|e| panic!("gap {gap:e}: {e:?}"));
            let d = skin.natural_uv_domain();
            let (lo, hi) = (d.min().y, d.max().y);
            let mut worst: f64 = 0.;
            for i in 0..=256 {
                let u = f64::from(i) / 256.;
                for j in 0..=16 {
                    let v = lo + (hi - lo) * f64::from(j) / 16.;
                    let q = skin.evaluate_point(Point2::new(u, v)).unwrap();
                    worst = worst.max((hypot(q.y, q.z) - r).abs());
                }
            }
            assert!(worst <= tol, "gap {gap:e}: {worst:e} off the cylinder");
        }
    }

    #[test]
    fn a_cubic_rail_with_a_short_end_span_keeps_both_ends() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        // Place the short span at either end. Then put a change 500 times
        // the tolerance in that span alone. No replacement can drop it.
        for (middle, tip) in [([2e-13, 0.5, 0.75], 0), ([0.25, 0.5, 1. - 2e-13], 6)] {
            for lift in [0., 0.005] {
                let rail = |y| {
                    let kv = [vec![0.; 4], middle.to_vec(), vec![1.; 4]].concat();
                    let poles = kv
                        .windows(3)
                        .skip(1)
                        .take(7)
                        .enumerate()
                        .map(|(i, w)| {
                            let x = w.iter().sum::<f64>() / 3.;
                            let z = if i == tip { lift } else { 0.003 * x * (1. - x) };
                            CPoint::new(x, y, z, NOW)
                        })
                        .collect();
                    BSplineCurve::from_nurb(NurbCurve::new(poles, 3, kv).unwrap(), 3, true)
                };
                let (mut a, mut b) = (rail(-0.02), rail(0.02));
                let (left, right) = (a.clone_exact(), b.clone_exact());
                let mut centre = line(p(0., 0., 1.), p(1., 0., 1.));
                let axis = centre.clone_exact();
                let skin = fsg.create_surface(
                    &k,
                    1e-5,
                    FilletSolverType::ConstRadius,
                    &mut centre,
                    &mut a,
                    &mut b,
                );
                if lift == 0. {
                    let skin = skin.unwrap();
                    assert_eq!(
                        skin.natural_uv_domain().u_interval(),
                        left.natural_interval()
                    );
                    assert!(rails_match_surface_iso_v(&skin, &left, &right, 1e-5).unwrap());
                } else {
                    let err = skin.unwrap_err();
                    let knots = if tip == 0 {
                        [0., middle[0]]
                    } else {
                        [middle[2], 1.]
                    };
                    assert_eq!(
                        err.blend_failure(),
                        Some(&crate::error::blend::BlendFailure::Trace(
                            TraceFailure::KnotUnionTooClose { knots }
                        ))
                    );
                    for (after, before) in [(&a, &left), (&b, &right), (&centre, &axis)] {
                        assert_eq!(after.nurb_ref().unwrap(), before.nurb_ref().unwrap());
                    }
                }
            }
        }
    }

    /// Rebuilding the edited arc as two circular pieces would put
    /// its join outside the chord tube. A knot preserves the shape.
    #[test]
    fn compatible_arc_counts_keep_the_adjusted_section() {
        use crate::math::det;
        let r = 0.99998;
        for (angle, mirror) in [(0.004, false), (0.004, true), (PI / 2., false)] {
            let x = p(1., 0., 0.);
            let y = p(1., r * det::sin(angle), 1. - r * det::cos(angle));
            let a = opening(0.5, 0.);
            let b = bent(0.5, [p(0., 0., 0.), y, p(2., 0.8, 1.6)]);
            let centre = Curve::from(bent(0.5, [p(0., 0., 1.), p(1., 0., 1.), p(2., 0., 1.)]));
            let k = Kernel::default();

            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                mirror,
                ..Default::default()
            };
            let (mut sections, mut params) = (Vec::new(), Vec::new());
            let (mut most, mut fewest) = (0, usize::MAX);
            let mut arcs = ArcCounts::new(true);
            let mut first: Option<BSplineCurve> = None;
            for pass in 0..2 {
                fsg.cross_section_at(
                    &k,
                    pass,
                    1,
                    &[0.5, 1.],
                    &centre,
                    &a,
                    &b,
                    1e-5,
                    false,
                    &mut sections,
                    &mut params,
                    &mut most,
                    &mut fewest,
                    &mut arcs,
                )
                .unwrap();
                let arc = sections[0].as_ref().unwrap();
                assert_eq!(ArcCounts::arcs_of(arc).unwrap(), Some(1 + pass));
                if pass == 0 {
                    assert_eq!(
                        adjusted_section_fits(x, y, x + Vec3::Z, 1e-5, mirror).unwrap(),
                        section_fits_chord(arc, x, y, 1e-5).unwrap()
                    );
                }
                let Some(before) = first.as_ref() else {
                    first = Some(arc.clone_exact());
                    continue;
                };
                assert_eq!(
                    arc.nurb_ref().unwrap().knots(),
                    sections[1].as_ref().unwrap().nurb_ref().unwrap().knots()
                );
                for share in [0., 0.25, 0.5, 0.75, 1.] {
                    let t = arc.natural_interval().evaluate(share);
                    let m = arc.evaluate_point(t).unwrap();
                    assert!(m.distance(before.evaluate_point(t).unwrap()) < 1e-12);
                    assert!(
                        tangent_at(arc, t, OP_CIRC)
                            .unwrap()
                            .distance(tangent_at(before, t, OP_CIRC).unwrap())
                            < 1e-12
                    );
                    if angle < PI / 2. {
                        let off = (m - x).cross((y - x).unitize().unwrap()).length();
                        assert!(off < 1e-5, "distance {off}");
                    }
                }
            }
        }
    }

    /// Away from a fixed point end there is no chord bound to retain. The
    /// second pass must give an edited quarter circle the same unit weight at
    /// its join as the neighbouring two-arc circle. Splitting its original
    /// quadratic instead leaves the join at weight (1 + cos(pi/4)) / 2.
    #[test]
    fn an_edited_section_without_a_point_end_has_the_same_join_weight_as_its_neighbour() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let centre = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        let a = line(p(0., 0., 0.), p(1., 0., 0.));
        // Both end tangents are parallel to the centre line. One radius at
        // the start differs slightly, while the other end opens past 90°.
        let r = 1. - 2e-8;
        let poles = vec![
            CPoint::new(0., r, 1., NOW),
            CPoint::new(1. / 3., r, 1., NOW),
            CPoint::new(2. / 3., 0.8, 1.6, NOW),
            CPoint::new(1., 0.8, 1.6, NOW),
        ];
        let knots = [vec![0.; 4], vec![1.; 4]].concat();
        let b = BSplineCurve::from_nurb(NurbCurve::new(poles, 3, knots).unwrap(), 3, false);
        for variable in [true, false] {
            let (mut sections, mut params) = (Vec::new(), Vec::new());
            let (mut most, mut fewest) = (0, usize::MAX);
            let mut arcs = ArcCounts::new(true);
            for pass in 0..2 {
                fsg.cross_section_at(
                    &k,
                    pass,
                    1,
                    &[0., 1.],
                    &centre,
                    &a,
                    &b,
                    1e-5,
                    variable,
                    &mut sections,
                    &mut params,
                    &mut most,
                    &mut fewest,
                    &mut arcs,
                )
                .unwrap();
            }
            assert_eq!(params, [0., 1.]);
            assert_eq!((arcs.fewest, arcs.most), (1, 2));
            for (arc, t) in sections.iter().zip(params) {
                let arc = arc.as_ref().unwrap();
                assert_eq!(ArcCounts::arcs_of(arc).unwrap(), Some(2));
                assert_eq!(arc.nurb_ref().unwrap().cpts()[2].w, 1.);
                assert!(
                    arc.evaluate_point(0.)
                        .unwrap()
                        .distance(a.evaluate_point(t).unwrap())
                        < 1e-12
                );
                assert!(
                    arc.evaluate_point(1.)
                        .unwrap()
                        .distance(b.evaluate_point(t).unwrap())
                        < 1e-12
                );
            }
        }
    }

    /// The held arc meets the position limit alone. The midpoint of
    /// its span has a radial gap and the rails switch sides there.
    #[test]
    fn a_held_arc_cannot_cover_a_radial_crossing() {
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let pw = vec![
            CPoint::new(0., 0., 0., NOW),
            CPoint::new(0.5, -0.0004, 0.00048, NOW),
            CPoint::new(1., 0.0056, 0.00096, NOW),
        ];
        let mut b = BSplineCurve::from_nurb(
            NurbCurve::new(pw, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap(),
            3,
            false,
        );
        for rail in [&mut a, &mut b] {
            rail.insert_one_knot(0.25, 1).unwrap();
        }
        let mut knots = a.knots(None).unwrap().0;
        let e = refine_test_span(
            &Kernel::default(),
            &mut a,
            &mut b,
            &mut knots,
            true,
            0.01,
            1e-4,
        )
        .unwrap_err();
        assert!(matches!(
            e.blend_failure(),
            Some(crate::error::blend::BlendFailure::NotCertified { .. })
        ));
        assert_eq!(knots, [0., 0.25, 1.]);
    }

    /// A valid end span can be too short to hold its midpoint after
    /// the knot repair scaled by the full rail parameter range.
    #[test]
    fn the_end_derivative_needs_a_retained_midpoint() {
        for (first, kept) in [(0.0004, true), (0.00015, false)] {
            let pw = vec![
                CPoint::new(0., 0., 0., NOW),
                CPoint::new(0.5, 1., 0., NOW),
                CPoint::new(1., 0., 0., NOW),
            ];
            let mut a = BSplineCurve::from_nurb(
                NurbCurve::new(pw, 1, vec![0., 0., first, 1e8, 1e8]).unwrap(),
                3,
                false,
            );
            let mut b = a.clone_exact();
            let original = a.nurb_ref().unwrap().clone();
            let result = insert_end_span_knots(&mut a, &mut b, OP_CIRC);
            if kept {
                result.unwrap();
                assert!(a.knots(None).unwrap().0.contains(&(first / 2.)));
            } else {
                let err = result.unwrap_err();
                assert_eq!(
                    err,
                    SolidError::blend_trace(
                        OP_CIRC,
                        TraceFailure::KnotUnionTooClose {
                            knots: [0., first / 2.]
                        }
                    )
                );
                assert_eq!(a.nurb_ref().unwrap(), &original);
                assert_eq!(b.nurb_ref().unwrap(), &original);
            }
        }
    }

    #[test]
    fn point_span_uses_the_synchronized_first_interval() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        for t in [0.25, 0.5, 0.75] {
            a.insert_one_knot(t, 1).unwrap();
            b.insert_one_knot(t, 1).unwrap();
        }
        b.insert_one_knot(0.125, 1).unwrap();
        CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap();
        let knots = a.knots(None).unwrap().0;
        assert_eq!(knots, b.knots(None).unwrap().0);
        assert!(knots[1] < 0.125);
    }

    /// The span fixtures use a centre line a fixed distance above the first rail.
    fn refine_test_span(
        k: &Kernel,
        a: &mut BSplineCurve,
        b: &mut BSplineCurve,
        knots: &mut Vec<f64>,
        start: bool,
        radius: f64,
        tol: f64,
    ) -> Result<()> {
        let mut centre = a.clone_exact();
        for i in 0..centre.number_control_points()? {
            let form = ControlPointForm::EuclideanRational;
            let (pt, w) = centre.control_point(form, i)?;
            centre.set_control_point(form, i, pt + Vec3::Z * radius, w)?;
        }
        let mut passes = POINT_REPAIR_PASSES;
        refine_point_span(
            k,
            [a, b],
            knots,
            start,
            &mut passes,
            &Curve::from(centre),
            tol,
            false,
        )
    }

    #[test]
    fn point_span_measures_the_first_arc_after_collapsed_stations() {
        // With separation 0.004 t^8, the first two knots are points.
        // Width at 5/8 exceeds the chord limit. Bisecting from 1/4
        // gives 7/16, whereas restarting from the tip would give 5/16.
        for start in [true, false] {
            let at = |t: f64| if start { t } else { 1. - t };
            let rail = |height| {
                let last = if start { 8 } else { 0 };
                let poles = (0..=8)
                    .map(|i| {
                        CPoint::new(
                            f64::from(i) / 8.,
                            if i == last { height } else { 0. },
                            0.,
                            NOW,
                        )
                    })
                    .collect();
                let u = [vec![0.; 9], vec![1.; 9]].concat();
                let mut r = BSplineCurve::from_nurb(NurbCurve::new(poles, 8, u).unwrap(), 3, false);
                for t in [0.125, 0.25] {
                    r.insert_one_knot(at(t), 1).unwrap();
                }
                r
            };
            // At the larger scale the 1/4 station already has an arc.
            // Its width 0.4/65536 lies between MODEL_TOL and 1e-5.
            for (height, radius, tol, mut expected) in [
                (0.4, 1., 1e-5, vec![0., 0.125, 0.25, 1.]),
                (0.004, 0.01, 1e-7, vec![0., 0.125, 0.25, 0.4375, 0.625, 1.]),
            ] {
                let (mut a, mut b) = (rail(0.), rail(height));
                let mut knots = a.knots(None).unwrap().0;
                refine_test_span(
                    &Kernel::default(),
                    &mut a,
                    &mut b,
                    &mut knots,
                    start,
                    radius,
                    tol,
                )
                .unwrap();
                if !start {
                    for t in &mut expected {
                        *t = at(*t);
                    }
                    expected.reverse();
                }
                assert_eq!(knots, expected);
                assert_eq!(knots, b.knots(None).unwrap().0);
            }
        }
    }

    #[test]
    fn point_span_searches_past_a_subminimum_sweep() {
        for (start, left, right, expected) in [(true, 0., 60., 0.875), (false, 60., 0., 0.125)] {
            let mut a = line(p(0., -left, 0.), p(1., -right, 0.));
            let mut b = line(p(0., left, 0.), p(1., right, 0.));
            let centre = Curve::from(line(p(0., 0., 1e8), p(1., 0., 1e8)));
            let mut knots = a.knots(None).unwrap().0;
            let mut passes = POINT_REPAIR_PASSES;
            refine_point_span(
                &Kernel::default(),
                [&mut a, &mut b],
                &mut knots,
                start,
                &mut passes,
                &centre,
                1.5e-5,
                false,
            )
            .unwrap();
            assert_eq!(knots, [0., expected, 1.]);
            assert_eq!(a.knots(None).unwrap().0, knots);
            assert_eq!(b.knots(None).unwrap().0, knots);
        }
    }

    /// The next arc is too small at either scale. A chord of 160 exceeds
    /// the positional limit of about 89.44. The scaled control's chord of
    /// 40 fits its limit of about 44.72.
    #[test]
    fn point_span_keeps_the_last_constructible_arc() {
        for (radius, width, fits) in [(1e8, 320., false), (2.5e7, 80., true)] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., width, 0.));
            let mut knots = a.knots(None).unwrap().0;
            let result = refine_test_span(
                &Kernel::default(),
                &mut a,
                &mut b,
                &mut knots,
                true,
                radius,
                1e-5,
            );
            if fits {
                result.unwrap();
            } else {
                let refusal = crate::error::blend::BlendFailure::NotCertified {
                    halvings: 1,
                    stations: 3,
                };
                assert_eq!(result.unwrap_err().blend_failure(), Some(&refusal));
            }
            assert_eq!(knots, [0., 0.5, 1.]);
            assert_eq!(a.knots(None).unwrap().0, knots);
            assert_eq!(b.knots(None).unwrap().0, knots);
        }
    }

    #[test]
    fn an_already_short_span_cannot_hold_a_new_station() {
        let (mut a, mut b) = (opening(1e-8, 0.), opening(1e-8, 0.01));
        let mut knots = a.knots(None).unwrap().0;
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let err = refine_test_span(
            &Kernel::default(),
            &mut a,
            &mut b,
            &mut knots,
            true,
            1.,
            1e-5,
        )
        .unwrap_err();
        let cause = TraceFailure::KnotUnionTooClose { knots: [0., 5e-9] };
        assert_eq!(err, SolidError::blend_trace(OP_CIRC, cause));
        assert!(!err.to_string().contains("centre line"));
        assert_eq!(knots, [0., 1e-8, 1.]);
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
    }

    #[test]
    fn g1_end_constraints_use_the_rail_domain() {
        let k = Kernel::default();
        let skin = |end: f64| {
            let axis = |x: f64| CPoint::new(x, 0., 0., NOW);
            let net = vec![axis(0.), axis(end * 0.5), axis(end)];
            let nurb = NurbCurve::new(net, 2, vec![0., 0., 0., end, end, end]).unwrap();
            let mut centre = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
            let rail = |y: f64, z: f64| {
                let net = vec![
                    CPoint::new(0., y, z, NOW),
                    CPoint::new(0.5, y, z, NOW),
                    CPoint::new(1., 2. * y, 2. * z, NOW),
                ];
                let nurb = NurbCurve::new(net, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap();
                BSplineCurve::from_nurb(nurb, 3, false)
            };
            let (mut a, mut b) = (rail(1., 0.), rail(0., 1.));
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            };
            fsg.create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-5, true)
                .unwrap()
        };
        let (short, long) = (skin(1.), skin(2.));
        for t in [0.25, 0.75, 0.99] {
            let uv = Point2::new(t, 0.5);
            let delta = short
                .evaluate_point(uv)
                .unwrap()
                .distance(long.evaluate_point(uv).unwrap());
            assert!(delta < 1e-10, "surface moved by {delta} at {t}");
        }
    }

    #[test]
    fn ruled_section_rejects_a_missing_end_after_synchronization() {
        let k = Kernel::default();
        // End missing, then start missing. Each leaves two usable sections.
        for (start, end) in [(-2., 1.), (0., 7.)] {
            let mut a = line(p(0., 1., 0.), p(1., 1., 0.));
            let mut b = line(p(0., 0., 1.2), p(1., 0., 1.2));
            for t in [0.5, 0.75] {
                a.insert_one_knot(t, 1).unwrap();
            }
            for t in [0.25, 0.75] {
                b.insert_one_knot(t, 1).unwrap();
            }
            let mut centre = Curve::from(line(p(start, 0., 0.), p(end, 0., 0.)));
            let result = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-4, false);
            assert_eq!(
                result.unwrap_err(),
                SolidError::blend_trace(OP_CIRC, TraceFailure::TooFewCrossSections { sections: 2 })
            );
        }
    }

    #[test]
    fn point_span_brackets_an_angular_arc_after_a_point_midpoint() {
        let k = Kernel::default();
        for start in [true, false] {
            // At 1/8 the width is 0.95 of the fit tolerance. Only
            // the smaller rail must go farther to find an arc.
            for (width, radius, tol, first) in
                [(0.000_76, 0.01, 1e-4, 0.125), (7.6e-7, 1e-5, 1e-7, 0.1875)]
            {
                let (lo, hi) = if start { (0., width) } else { (width, 0.) };
                let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
                let mut b = line(p(0., lo, 0.), p(1., hi, 0.));
                let t = if start { 0.25 } else { 0.75 };
                for rail in [&mut a, &mut b] {
                    rail.insert_one_knot(t, 1).unwrap();
                }
                let mut knots = a.knots(None).unwrap().0;
                refine_test_span(&k, &mut a, &mut b, &mut knots, start, radius, tol).unwrap();
                let arc = if start { first } else { 1. - first };
                assert!(knots.contains(&arc), "stations={knots:?}");
                assert_eq!(a.knots(None).unwrap().0, knots);
                assert_eq!(b.knots(None).unwrap().0, knots);
            }
        }
    }

    #[test]
    fn point_span_keeps_the_point_bound_between_insertions() {
        let k = Kernel::default();
        for (radius, width) in [(0.01, 0.00027), (5e-6, 1.35e-7)] {
            let tangent = 2. * radius * det::sin(crate::geom::tol::ANG_TOL_RAD);
            let tol = 0.999_99 * tangent;
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., width, 0.));
            let mut knots = a.knots(None).unwrap().0;
            refine_test_span(&k, &mut a, &mut b, &mut knots, true, radius, tol).unwrap();
            let chord = width * knots[1];
            if width / 2. > crate::nurbs::math::MODEL_TOL {
                // At the larger scale the midpoint is already an exact
                // arc within the angular bound even though it is below tol.
                assert_eq!(knots[1], 0.5);
                assert!(chord < tol && chord <= tangent);
            } else {
                assert!((tol..=tangent).contains(&chord));
            }
            assert_eq!(a.knots(None).unwrap().0, knots);
            assert_eq!(b.knots(None).unwrap().0, knots);
        }
    }

    #[test]
    fn section_sync_keeps_the_parameter_on_a_longer_centre() {
        let k = Kernel::default();
        let mut a = line(p(0., 1., 0.), p(1., 1., 0.));
        let mut b = line(p(0., 0., 1.), p(1., 0., 1.));
        a.insert_one_knot(0.25, 1).unwrap();
        b.insert_one_knot(0.75, 1).unwrap();
        let net = vec![CPoint::new(0., 0., 0., NOW), CPoint::new(2., 0., 0., NOW)];
        let nurb = NurbCurve::new(net, 1, vec![0., 0., 2., 2.]).unwrap();
        let mut centre = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        fsg.create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-5, false)
            .unwrap();
        assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
        for t in [0., 0.25, 0.75, 1.] {
            assert_eq!(centre.evaluate_point(&k, t).unwrap(), p(t, 0., 0.));
        }
    }

    #[test]
    fn section_sync_keeps_a_short_analytic_line() {
        let k = Kernel::default();
        let rail = |y, z| {
            BSplineCurve::from_nurb(
                NurbCurve::new(
                    vec![CPoint::new(0., y, z, NOW), CPoint::new(2., y, z, NOW)],
                    1,
                    vec![0., 0., 2., 2.],
                )
                .unwrap(),
                3,
                false,
            )
        };
        for extra in [false, true] {
            let (mut a, mut b) = (rail(1., 0.), rail(0., 1.));
            if extra {
                a.insert_one_knot(0.75, 1).unwrap();
            }
            let mut centre = Curve::from(crate::curve::line::Line::from_points(
                p(0., 0., 0.),
                p(1., 0., 0.),
                3,
            ));
            let skin = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-5, false)
            .unwrap();
            let q = skin.evaluate_point(Point2::new(1.5, 0.5)).unwrap();
            assert!((q.distance(p(1.5, 0., 0.)) - 1.).abs() <= 1e-5, "{q:?}");
            assert_eq!(centre.evaluate_point(&k, 2.).unwrap(), p(2., 0., 0.));
        }
    }

    #[test]
    fn section_sync_keeps_the_parameter_on_a_shorter_centre() {
        let k = Kernel::default();
        let mut a = line(p(0., 1., 0.), p(1., 1., 0.));
        let mut b = line(p(0., 0., 1.), p(1., 0., 1.));
        let net = vec![CPoint::new(0., 0., 0., NOW), CPoint::new(0.5, 0., 0., NOW)];
        let nurb = NurbCurve::new(net, 1, vec![0., 0., 0.5, 0.5]).unwrap();
        let mut axis = BSplineCurve::from_nurb(nurb, 3, false);
        let mut limited = Curve::from(axis.clone_exact());
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        for split in [false, true] {
            if split {
                a.insert_one_knot(0.25, 1).unwrap();
                b.insert_one_knot(0.75, 1).unwrap();
            }
            let original = [a.knots(None).unwrap(), b.knots(None).unwrap()];
            let err = fsg
                .create_surface_from_curves(&k, &mut limited, &mut a, &mut b, 1e-5, false)
                .unwrap_err();
            assert_eq!(
                err,
                SolidError::invalid_input(OP_CIRC, "the centre does not cover the rail parameters")
            );
            assert_eq!([a.knots(None).unwrap(), b.knots(None).unwrap()], original);
        }
        axis.set_out_of_bounds_enabled(true);
        let mut centre = Curve::from(axis);
        fsg.create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-5, false)
            .unwrap();
        assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
        for t in [0., 0.25, 0.5, 0.75, 1.] {
            assert_eq!(centre.evaluate_point(&k, t).unwrap(), p(t, 0., 0.));
        }
    }

    /// At radius 5e-6 a chord of 1.5e-7 exceeds the angular limit
    /// 2r sin(0.5°) ≈ 8.73e-8 and meets the positional one. Its midpoint
    /// is a point at tolerance 1e-7 and an arc at 5e-8. Scaled up by
    /// 1000 the midpoint is an exact arc at either tolerance (T-7758).
    #[test]
    fn point_span_keeps_a_positional_chord_before_a_point_midpoint() {
        for (radius, chord, tol, stations) in [
            (5e-6, 1.5e-7, 1e-7, vec![0., 1.]),
            (5e-6, 1.5e-7, 5e-8, vec![0., 0.5, 1.]),
            (0.005, 1.5e-4, 1e-4, vec![0., 0.5, 1.]),
            (0.005, 1.5e-4, 5e-5, vec![0., 0.5, 1.]),
        ] {
            let tangent = 2. * radius * det::sin(crate::geom::tol::ANG_TOL_RAD);
            let position = 2. * (tol * (2. * radius - tol)).sqrt();
            assert!(tangent < chord && chord <= position);
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., chord, 0.));
            let mut knots = a.knots(None).unwrap().0;
            let k = Kernel::default();
            refine_test_span(&k, &mut a, &mut b, &mut knots, true, radius, tol).unwrap();
            assert_eq!(knots, stations);
            assert_eq!(a.knots(None).unwrap().0, knots);
            assert_eq!(b.knots(None).unwrap().0, knots);
        }
    }

    #[test]
    fn point_span_cancellation_precedes_knot_insertion() {
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 1., 0.));
        let mut knots = a.knots(None).unwrap().0;
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        let mut k = Kernel::default();
        k.set_cancel_token(token);
        let err = refine_test_span(&k, &mut a, &mut b, &mut knots, true, 1., 1e-5).unwrap_err();
        assert!(err.is_cancelled());
        assert_eq!(knots, [0., 1.]);
        assert_eq!(a.knots(None).unwrap().0, knots);
        assert_eq!(b.knots(None).unwrap().0, knots);

        // Here the sagitta bound gives 2 sqrt(1e-5 (2 - 1e-5)) ≈ 0.00894,
        // tighter than 2 sin(0.5°). The width is t, so 1/128 is the
        // first dyadic station below both limits.
        refine_test_span(
            &Kernel::default(),
            &mut a,
            &mut b,
            &mut knots,
            true,
            1.,
            1e-5,
        )
        .unwrap();
        assert_eq!(knots[1], 1. / 128.);
    }

    /// Two-knot rails sharing a start would get knots at the thirds and the
    /// point-span stations before the point span polls. A kernel cancelled on
    /// entry leaves the caller's rails and centre as they were, through the
    /// generator, the solver's surface and its radius-checked skin. Control:
    /// uncancelled, the generator builds the skin and refines both rails.
    #[test]
    fn generator_entry_cancellation_leaves_rails_and_centre() {
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let curves = || {
            [
                line(p(0., 0., 0.), p(1., 0., 0.)),
                line(p(0., 0., 0.), p(1., 0.2, 0.)),
                line(p(0., 0., 1.), p(1., 0., 1.)),
            ]
        };
        let before = curves().map(|c| c.nurb_ref().unwrap().clone());
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        let mut k = Kernel::default();
        k.set_cancel_token(token);

        let [mut a, mut b, centre] = curves();
        let mut center = Curve::from(centre);
        let err = fsg
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
            .unwrap_err();
        assert!(err.is_cancelled());
        let centre = nurb_part_mut(&mut center).unwrap().unwrap();
        let after = [&a, &b, &*centre].map(|r| r.nurb_ref().unwrap().clone());
        assert_eq!(after, before);

        let [mut a, mut b, mut centre] = curves();
        let err = fsg
            .create_surface(
                &k,
                1e-4,
                FilletSolverType::ConstRadius,
                &mut centre,
                &mut a,
                &mut b,
            )
            .unwrap_err();
        assert!(err.is_cancelled());
        let after = [&a, &b, &centre].map(|r| r.nurb_ref().unwrap().clone());
        assert_eq!(after, before);

        let [mut a, mut b, mut centre] = curves();
        let err = fsg
            .create_radius_checked_skin(&k, 1e-4, 1., &mut centre, [&mut a, &mut b])
            .unwrap_err();
        assert!(err.is_cancelled());
        let after = [&a, &b, &centre].map(|r| r.nurb_ref().unwrap().clone());
        assert_eq!(after, before);

        let k = Kernel::default();
        let [mut a, mut b, centre] = curves();
        let mut center = Curve::from(centre);
        fsg.create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
            .unwrap();
        let third = 1. / 3.;
        let stations = [0., third / 4., third / 2., third, 2. * third, 1.];
        let knots = a.knots(None).unwrap();
        assert_eq!(knots, b.knots(None).unwrap());
        assert_eq!(knots.0, stations);
    }

    /// A degree-9 rail `(t, w t^9, 0)`: its width from the `x` axis falls
    /// 512-fold per halving toward `t = 0`.
    fn power_rail(w: f64) -> BSplineCurve {
        let mut pw: Vec<CPoint> = (0..9)
            .map(|i| CPoint::new(f64::from(i) / 9., 0., 0., NOW))
            .collect();
        pw.push(CPoint::new(1., w, 0., NOW));
        let u = [[0.; 10], [1.; 10]].concat();
        BSplineCurve::from_nurb(NurbCurve::new(pw, 9, u).expect("rail"), 3, false)
    }

    /// Width 2.5e-5 already meets the positional limit. Width 4e-5 exceeds it,
    /// while at the midpoint it is only 4e-5 / 512. The arc at three quarters
    /// fits both bounds. At the larger scale all three midpoints are arcs.
    #[test]
    fn point_span_brackets_an_arc_beyond_a_point_midpoint() {
        let k = Kernel::default();
        for (w, radius, tol, stations) in [
            (2.5e-5, 0.001, 1e-7, vec![0., 0.75, 1.]),
            (6e-5, 0.001, 1e-7, vec![0., 0.5, 1.]),
            (4e-5, 0.001, 1e-7, vec![0., 0.75, 1.]),
            (0.025, 1., 1e-4, vec![0., 0.5, 1.]),
            (0.06, 1., 1e-4, vec![0., 0.5, 1.]),
            (0.04, 1., 1e-4, vec![0., 0.5, 1.]),
        ] {
            let (mut a, mut b) = (power_rail(0.), power_rail(w));
            let mut knots = a.knots(None).unwrap().0;
            refine_test_span(&k, &mut a, &mut b, &mut knots, true, radius, tol).unwrap();
            assert_eq!(knots, stations);
            assert_eq!(b.knots(None).unwrap().0, knots);
        }
    }

    #[test]
    fn complementary_arc_cannot_close_to_a_point_away_from_its_centre() {
        let k = Kernel::default();
        // A circle of radius 9e-6 fits about its centre, but a point
        // on its rim misses the far side by 18e-6 at tolerance 1e-5.
        for (radius, approximate_arcs, varies) in [
            (9e-6, false, false),
            (1., false, false),
            (1., true, false),
            (1., false, true),
        ] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let mut b = line(p(0., 0., 0.), p(1., 0.005, 0.));
            let mut c = Curve::from(line(p(0., 0., radius), p(1., 0., 1.)));
            let fsg = CircularCrossSectionFsg {
                complement: true,
                approximate_arcs,
                ..Default::default()
            };
            let err = fsg
                .create_surface_from_curves_of_balls(
                    &k, &mut c, &mut a, &mut b, 1e-5, false, varies,
                )
                .unwrap_err();
            assert!(matches!(
                err.blend_failure(),
                Some(crate::error::blend::BlendFailure::NotCertified { .. })
            ));
        }
    }

    /// The rails differ only radially at 1/8. Their separation exceeds
    /// tolerance but there is no section plane at that parameter.
    #[test]
    fn a_radial_gap_cannot_supply_a_point_end_section() {
        let k = Kernel::default();
        for z in [0.002, 0.00008] {
            let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
            let pw = vec![
                CPoint::new(0., 0., 0., NOW),
                CPoint::new(0.5, -0.03125, z, NOW),
                CPoint::new(1., 0.4375, 2. * z, NOW),
            ];
            let mut b = BSplineCurve::from_nurb(
                NurbCurve::new(pw, 2, vec![0., 0., 0., 1., 1., 1.]).unwrap(),
                3,
                false,
            );
            for rail in [&mut a, &mut b] {
                for t in [0.25, 0.5, 0.75] {
                    rail.insert_one_knot(t, 1).unwrap();
                }
            }
            let mut centre = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
            // With the smaller rise, 3/16 alone is a usable arc.
            // Taking it would straddle a non-point section at 1/8
            // where the rails switch sides and there is no arc plane.
            let vectors = |t| {
                let c = centre.evaluate_point(&k, t).unwrap();
                (
                    a.evaluate_point(t).unwrap() - c,
                    b.evaluate_point(t).unwrap() - c,
                )
            };
            let (r, s) = vectors(0.125);
            assert!((r - s).length() > 1e-5 && !usable_section(r, s).unwrap());
            let (r, s) = vectors(0.1875);
            assert!(usable_section(r, s).unwrap());
            assert_eq!(
                retains_arc((r.length() - s.length()).abs(), 1e-5),
                z == 0.00008
            );
            let err = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-5, false)
            .unwrap_err();
            assert_eq!(
                err.blend_failure(),
                Some(&crate::error::blend::BlendFailure::NotCertified {
                    halvings: 0,
                    stations: 5
                })
            );
            for rail in [a, b] {
                assert_eq!(rail.knots(None).unwrap().0, [0., 0.25, 0.5, 0.75, 1.]);
            }
        }
    }

    /// At the smaller scale 1/6 is a point. The arc at 1/4 is usable.
    /// The two outer stations at 2/3 and 1 still have unequal radii,
    /// leaving only three sections and no section at the far end.
    #[test]
    fn point_span_keeps_the_arc_but_refuses_a_missing_final_section() {
        let k = Kernel::default();
        // At the larger scale 800/6⁹ exceeds MODEL_TOL and the
        // 1/6 station is already a usable arc.
        for (width, radius, tol, arc) in [(800., 1., 1e-4, 1. / 6.), (0.8, 0.001, 1e-7, 0.25)] {
            let (mut a, mut b) = (power_rail(0.), power_rail(width));
            let centre = line(p(0., 0., radius), p(1., 0., radius));
            let centre_before = centre.nurb_ref().unwrap().clone();
            let mut center = Curve::from(centre);
            let err = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, tol, false)
            .unwrap_err();
            assert_eq!(
                err,
                SolidError::blend_trace(OP_CIRC, TraceFailure::TooFewCrossSections { sections: 3 })
            );
            let third = 1. / 3.;
            let knots = a.knots(None).unwrap();
            assert_eq!(knots, b.knots(None).unwrap());
            assert_eq!(knots.0, [0., arc, third, 2. * third, 1.]);
            let centre = nurb_part_mut(&mut center).unwrap().unwrap();
            assert_eq!(centre.nurb_ref().unwrap(), &centre_before);
        }
    }

    /// Equal knot counts at different knots: refinement picks 0.125, which
    /// the second degree-1 rail already holds at full multiplicity.
    #[test]
    fn point_span_synchronizes_rails_with_equal_knot_counts() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        for t in [0.25, 0.5, 0.75] {
            a.insert_one_knot(t, 1).unwrap();
        }
        for t in [0.125, 0.5, 0.75] {
            b.insert_one_knot(t, 1).unwrap();
        }
        let counts = [&a, &b].map(|r| r.knots(None).unwrap().0.len());
        assert_eq!(counts[0], counts[1]);
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let skin = fsg
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
            .unwrap();
        let knots = a.knots(None).unwrap();
        assert_eq!(knots, b.knots(None).unwrap());
        // Both rails' stations are kept, and refinement starts at 0.125.
        assert_eq!(knots.0, [0., 0.0625, 0.125, 0.25, 0.5, 0.75, 1.]);
        // The centre line is synchronised too; refinement adds only rail knots.
        let centre = nurb_part_mut(&mut center)
            .unwrap()
            .unwrap()
            .knots(None)
            .unwrap();
        assert_eq!(centre.0, [0., 0.125, 0.25, 0.5, 0.75, 1.]);
        // Knot insertion keeps both rails, and the skin's sides run along them.
        let uv = skin.natural_uv_domain();
        for t in [0.0625, 0.125, 0.25, 0.5] {
            let rails = [&a, &b].map(|r| r.evaluate_point(t).unwrap());
            assert!(rails[0].distance(p(t, 0., 0.)) < 1e-15);
            assert!(rails[1].distance(p(t, 0.2 * t, 0.)) < 1e-15);
            for v in [uv.min().y, uv.max().y] {
                let q = skin.evaluate_point(Point2::new(t, v)).unwrap();
                assert!(rails.iter().any(|r| r.distance(q) < 1e-4), "{q:?}");
            }
        }
    }

    /// The skin of `point_span_synchronizes_rails_with_equal_knot_counts`, its
    /// two sides read as a pair: one pairing of sides to rails, direct or
    /// swapped, holds at every station. A skin along the first rail on both
    /// sides passes a per-side check, each side on some rail, but no pairing.
    #[test]
    fn point_span_skin_sides_pair_with_both_rails() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        for t in [0.25, 0.5, 0.75] {
            a.insert_one_knot(t, 1).unwrap();
        }
        for t in [0.125, 0.5, 0.75] {
            b.insert_one_knot(t, 1).unwrap();
        }
        let skin = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap();
        // The pairings (swapped or not) of the sides v = min, max with the
        // rails that hold at every station.
        let pairings = |skin: &BSplineSurface| {
            let uv = skin.natural_uv_domain();
            let holds = |swap: bool| {
                [0.0625, 0.125, 0.25, 0.5].into_iter().all(|t| {
                    let rails = [&a, &b].map(|r| r.evaluate_point(t).unwrap());
                    let [r0, r1] = if swap { [rails[1], rails[0]] } else { rails };
                    let [s0, s1] = [uv.min().y, uv.max().y]
                        .map(|v| skin.evaluate_point(Point2::new(t, v)).unwrap());
                    s0.distance(r0) < 1e-4 && s1.distance(r1) < 1e-4
                })
            };
            [false, true]
                .into_iter()
                .filter(|&swap| holds(swap))
                .count()
        };
        assert_eq!(pairings(&skin), 1);
        let along_a = BSplineSurface::create_ruled_surface(&a, &a, SurfParamType::V).unwrap();
        assert_eq!(pairings(&along_a), 0);
    }

    /// The same mismatch reaches the section knots first: with three knots
    /// each, the mid knot of the first rail's largest span is 0.25, which the
    /// second degree-1 rail already holds.
    #[test]
    fn section_knots_synchronize_rails_with_equal_knot_counts() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        a.insert_one_knot(0.5, 1).unwrap();
        b.insert_one_knot(0.25, 1).unwrap();
        CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap();
        let knots = a.knots(None).unwrap();
        assert_eq!(knots, b.knots(None).unwrap());
        assert_eq!(knots.0, [0., 0.0625, 0.125, 0.25, 0.5, 1.]);
    }

    #[test]
    fn section_sync_does_not_import_an_unrelated_centre_knot() {
        let k = Kernel::default();
        let mut a = line(p(0., 1., 0.), p(1., 1., 0.));
        let mut b = line(p(0., 0., 1.), p(1., 0., 1.));
        let mut axis = line(p(0., 0., 0.), p(1., 0., 0.));
        for knot in [0.25, 0.5] {
            a.insert_one_knot(knot, 1).unwrap();
        }
        for knot in [0.5, 0.75] {
            b.insert_one_knot(knot, 1).unwrap();
        }
        axis.insert_one_knot(1e-9, 1).unwrap();
        let knots = axis.knots(None).unwrap();
        let mut centre = Curve::from(axis);
        CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut centre, &mut a, &mut b, 1e-4, false)
        .unwrap();
        assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
        assert_eq!(
            bspline_part(&centre).unwrap().unwrap().knots(None).unwrap(),
            knots
        );
    }

    /// Equal knots with different multiplicities are different knot vectors.
    #[test]
    fn point_span_synchronizes_rails_whose_multiplicities_differ() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        for rail in [&mut a, &mut b] {
            rail.degree_elevate(2).unwrap();
            for t in [0.25, 0.5, 0.75] {
                rail.insert_one_knot(t, 1).unwrap();
            }
        }
        b.insert_one_knot(0.5, 1).unwrap();
        let (before_a, before_b) = (a.knots(None).unwrap(), b.knots(None).unwrap());
        assert_eq!(before_a.0, before_b.0);
        assert_ne!(before_a.1, before_b.1);
        CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap();
        let (knots, mults) = a.knots(None).unwrap();
        assert_eq!((knots.clone(), mults.clone()), b.knots(None).unwrap());
        let at = knots.iter().position(|&t| t == 0.5).unwrap();
        assert_eq!(mults[at], 2);
    }

    /// Control: rails already synchronised are not synchronised again, so
    /// the centre line keeps its own knots and refinement is unchanged.
    #[test]
    fn point_span_leaves_aligned_rails_and_centre_unsynchronized() {
        let k = Kernel::default();
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
        for t in [0.25, 0.5, 0.75] {
            a.insert_one_knot(t, 1).unwrap();
            b.insert_one_knot(t, 1).unwrap();
        }
        CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap();
        let knots = a.knots(None).unwrap();
        assert_eq!(knots, b.knots(None).unwrap());
        assert_eq!(knots.0, [0., 0.0625, 0.125, 0.25, 0.5, 0.75, 1.]);
        let centre = nurb_part_mut(&mut center)
            .unwrap()
            .unwrap()
            .knots(None)
            .unwrap();
        assert_eq!(centre, (vec![0., 1.], vec![2, 2]));
    }

    /// A degree-1 rail at height `z` with interior knots 0.5 and `last`, turning a
    /// corner at `last`.
    fn cornered_rail(last: f64, z: f64) -> BSplineCurve {
        let pw = [(0., 0.), (0.5, 0.), (1., 0.), (1., 0.5)]
            .map(|(x, y)| CPoint::new(x, y, z, NOW))
            .to_vec();
        let u = vec![0., 0., 0.5, last, 1., 1.];
        BSplineCurve::from_nurb(NurbCurve::new(pw, 1, u).expect("rail"), 3, false)
    }

    /// Equal-count degree-1 rails whose last interior knots, 0.9999995 and 0.9999996,
    /// lie within `SM_EFF_ZERO_SQRT` of the end, each at a corner. The synchronisation
    /// keeps both knots and both corners in the rails and the centre line, and the
    /// section refused after it (the centre starts on the first rail) leaves them so.
    #[test]
    fn section_sync_keeps_rail_corners_at_close_end_knots() {
        let k = Kernel::default();
        let (mut a, mut b) = (cornered_rail(0.9999995, 0.), cornered_rail(0.9999996, 1.));
        let before = [a.clone(), b.clone()];
        let mut center = Curve::from(line(p(0., 0., 0.), p(1., 0.5, 0.5)));
        let err = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
        .unwrap_err();
        assert_eq!(
            err,
            SolidError::blend_solver(OP_CIRC, SolverFailure::RadiusVanishes { radius: 0.0 })
        );
        let union = [0., 0., 0.5, 0.9999995, 0.9999996, 1., 1.];
        let ts = [0.75, 0.9999995, 0.99999955, 0.9999996, 0.99999999, 1.];
        let at = |c: &BSplineCurve, t| c.evaluate_point(t).unwrap();
        for (rail, was) in [&a, &b].into_iter().zip(&before) {
            assert_eq!(rail.nurb_ref().unwrap().knots().to_vec(), union);
            for t in ts {
                let gap = at(rail, t).distance(at(was, t));
                assert!(gap < 1e-12, "{t}: {gap:e}");
            }
        }
        assert!(at(&a, 0.9999995).distance(p(1., 0., 0.)) < 1e-12);
        assert!(at(&b, 0.9999996).distance(p(1., 0., 1.)) < 1e-12);
        let centre: &BSplineCurve = nurb_part_mut(&mut center).unwrap().unwrap();
        assert_eq!(centre.nurb_ref().unwrap().knots().to_vec(), union);
        for t in ts {
            let gap = at(centre, t).distance(p(t, 0.5 * t, 0.5 * t));
            assert!(gap < 1e-12, "{t}: {gap:e}");
        }
    }

    /// A synchronisation that fails (a centre line above the highest degree, which the
    /// rails cannot be elevated to) is the generator's error, and leaves both rails and
    /// the centre line as they were.
    #[test]
    fn section_sync_failure_leaves_rails_and_centre() {
        let k = Kernel::default();
        let (mut a, mut b) = (cornered_rail(0.75, 0.), cornered_rail(0.8, 1.));
        let pw = (0..19)
            .map(|i| CPoint::new(f64::from(i) / 18., 0.5, 0.5, NOW))
            .collect();
        let u = [[0.; 19], [1.; 19]].concat();
        let centre = BSplineCurve::from_nurb(NurbCurve::new(pw, 18, u).expect("centre"), 3, false);
        let centre_before = centre.nurb_ref().unwrap().clone();
        let mut center = Curve::from(centre);
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let mut copies = [before[0].clone(), before[1].clone(), centre_before.clone()];
        let expected = make_compatible_exact(&mut copies).unwrap_err();
        let err = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
            .unwrap_err();
        assert_eq!(err, expected);
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        let centre = nurb_part_mut(&mut center).unwrap().unwrap();
        assert_eq!(centre.nurb_ref().unwrap(), &centre_before);
    }

    /// One corner inside a reported repeat, or on a span the skin
    /// spreads. The same knot spacing on a straight rail is harmless.
    #[test]
    fn a_skin_must_keep_the_last_rail_span_including_after_g1_refinement() {
        let k = Kernel::default();
        for (gap, g1, valid) in [
            (2e-13, false, false),
            (1.8e-8, true, false),
            (1.8e-8, false, true),
            (1e-6, true, true),
        ] {
            let at = 1. - gap;
            let make = |y: f64| {
                let t = vec![0., 0., 0.25, 0.5, at, 1., 1.];
                let poles = t[1..6]
                    .iter()
                    .map(|&x| CPoint::new(x, y, if x > at { 0.005 } else { 0. }, NOW))
                    .collect();
                BSplineCurve::from_nurb(NurbCurve::new(poles, 1, t).unwrap(), 3, true)
            };
            let (mut a, mut b) = (make(-0.02), make(0.02));
            let (left, right) = (a.clone_exact(), b.clone_exact());
            let mut center = Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)));
            let result = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-5, g1);
            if valid {
                let skin = result.unwrap();
                assert!(rails_match_surface_iso_v(&skin.copy(), &left, &right, 1e-5).unwrap());
            } else {
                let end = if g1 { (at + 1.) / 2. } else { 1. };
                assert_eq!(
                    result.unwrap_err(),
                    SolidError::blend_trace(
                        OP_CIRC,
                        TraceFailure::KnotUnionTooClose { knots: [at, end] }
                    )
                );
                assert_eq!(a.nurb_ref().unwrap(), left.nurb_ref().unwrap());
                assert_eq!(b.nurb_ref().unwrap(), right.nurb_ref().unwrap());
            }
        }
    }

    #[test]
    fn scaling_bezier_weights_keeps_the_distance_verdict() {
        for w in [1., 1e160, 1e-160] {
            let a = [[0., 0., 0., w], [w, 0., 0., w]];
            for (gap, fits) in [(1e-3, false), (1e-6, true)] {
                let b = [[0., gap, 0., 1.], [1., gap, 0., 1.]];
                assert_eq!(bezier_pair_within_tol(&a, &b, 1e-5, 0), fits);
            }
        }
        // A subnormal product can erase the whole gap.
        let w = 1e-161;
        let a = [[0., 0., 0., w], [w, 0., 0., w]];
        let b = [[0., 1e-3 * w, 0., w], [w, 1e-3 * w, 0., w]];
        assert!(!bezier_pair_within_tol(&a, &b, 1e-5, 0));
    }

    /// Short parameter spans are harmless where the copied surface
    /// agrees with both original rails over their entire intervals.
    #[test]
    fn short_straight_and_cubic_rails_still_cover_both_ends() {
        let k = Kernel::default();
        for (degree, knots, g1, bend, weighted) in [
            (1, [0.25, 0.5, 1. - 1.8e-8], true, false, false),
            (1, [0.25, 0.5, 1. - 2e-13], false, false, false),
            (1, [0.25, 0.5, 1. - 2e-13], false, true, false),
            (1, [2e-13, 0.5, 0.75], false, true, false),
            (1, [0.25, 0.25 + 1e-8, 0.75], false, true, true),
            (1, [0.5, 0.5 + 2e-13, 0.75], true, true, true),
            (3, [0.25, 0.25 + 1e-8, 0.75], false, false, false),
        ] {
            let rail = |y| {
                let mut kv = vec![0.; degree + 1];
                kv.extend(knots);
                kv.extend(vec![1.; degree + 1]);
                let poles = kv
                    .windows(degree)
                    .skip(1)
                    .take(kv.len() - degree - 1)
                    .map(|w| {
                        let x = w.iter().sum::<f64>() / f64::from(u32::try_from(degree).unwrap());
                        let z = if degree == 3 { 0.003 * x * x } else { 0. };
                        CPoint::weighted(p(x, y, z), if weighted { 1. + 0.02 * x } else { NOW })
                    })
                    .collect();
                BSplineCurve::from_nurb(NurbCurve::new(poles, degree, kv).unwrap(), 3, true)
            };
            let (mut a, mut b) = (rail(-0.02), rail(0.02));
            let (left, right) = (a.clone_exact(), b.clone_exact());
            let mut center = if bend {
                Curve::from(bent(0.5, [p(0., 0., 1.), p(0.5, 0., 1.005), p(1., 0., 1.)]))
            } else {
                Curve::from(line(p(0., 0., 1.), p(1., 0., 1.)))
            };
            let skin = CircularCrossSectionFsg {
                approximate_arcs: false,
                ..Default::default()
            }
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-5, g1)
            .unwrap()
            .copy();
            assert_eq!(
                skin.natural_uv_domain().u_interval(),
                left.natural_interval()
            );
            assert!(rails_match_surface_iso_v(&skin, &left, &right, 1e-5).unwrap());
        }
    }

    /// Replacing the short leg by the neighbouring chord costs at
    /// most 1e-6 of position here but can turn a tangent by 90°.
    #[test]
    fn a_repaired_g1_skin_keeps_the_original_end_directions() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        for (middle, peak) in [([2e-13, 0.5, 0.75], 1), ([0.25, 0.5, 1. - 2e-13], 3)] {
            for (height, g1) in [(0., true), (1e-6, false), (1e-6, true)] {
                let rail = |y| {
                    let kv = vec![0., 0., middle[0], middle[1], middle[2], 1., 1.];
                    let poles = kv
                        .iter()
                        .skip(1)
                        .take(5)
                        .enumerate()
                        .map(|(i, &t)| CPoint::new(t, y, if i == peak { height } else { 0. }, NOW))
                        .collect();
                    BSplineCurve::from_nurb(NurbCurve::new(poles, 1, kv).unwrap(), 3, true)
                };
                for axis in [
                    line(p(0., 0., 1.), p(1., 0., 1.)),
                    bent(0.5, [p(0., 0., 1.), p(0.5, 0., 1.005), p(1., 0., 1.)]),
                ] {
                    let (mut a, mut b) = (rail(-0.02), rail(0.02));
                    let original = [&a, &b].map(|rail| rail.nurb_ref().unwrap().clone());
                    let result = fsg.create_surface_from_curves(
                        &k,
                        &mut Curve::from(axis),
                        &mut a,
                        &mut b,
                        1e-5,
                        g1,
                    );
                    if g1 && height > 0. {
                        assert!(matches!(
                            result.unwrap_err().blend_failure(),
                            Some(crate::error::blend::BlendFailure::Trace(
                                TraceFailure::KnotUnionTooClose { .. }
                            ))
                        ));
                    } else {
                        assert!(rails_match_surface_iso_v(&result.unwrap(), &a, &b, 1e-5).unwrap());
                    }
                    assert_eq!(
                        [&a, &b].map(|rail| rail.nurb_ref().unwrap().clone()),
                        original
                    );
                }
            }
        }
    }

    #[test]
    fn short_rail_spans_must_fit_the_skin() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let rail = |y: f64, gap: f64, height: f64| {
            let kv = vec![0., 0., 0.5, 0.5 + gap, 0.75, 1., 1.];
            let poles = kv
                .iter()
                .skip(1)
                .take(5)
                .enumerate()
                .map(|(i, &t)| CPoint::new(t, y, if i == 2 { height } else { 0. }, NOW))
                .collect();
            BSplineCurve::from_nurb(NurbCurve::new(poles, 1, kv).unwrap(), 3, true)
        };
        for (one, two) in [(2e-13, 2e-13), (2e-13, 4e-13), (1e-8, 1e-8)] {
            for height in [0.005, 0.] {
                let (mut a, mut b) = (rail(-0.02, one, height), rail(0.02, two, height));
                assert_eq!(a.knots(None).unwrap(), b.knots(None).unwrap());
                let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
                let axis = line(p(0., 0., 1.), p(1., 0., 1.));
                let mut center = Curve::from(axis.clone());
                let result =
                    fsg.create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-5, false);
                if height == 0. {
                    let skin = result.unwrap();
                    assert!(rails_match_surface_iso_v(&skin, &a, &b, 1e-5).unwrap());
                } else {
                    assert_eq!(
                        result.unwrap_err(),
                        SolidError::blend_trace(
                            OP_CIRC,
                            TraceFailure::KnotUnionTooClose {
                                knots: [0.5, 0.5 + one]
                            }
                        )
                    );
                }
                assert_eq!(
                    nurb_part_mut(&mut center)
                        .unwrap()
                        .unwrap()
                        .nurb_ref()
                        .unwrap(),
                    axis.nurb_ref().unwrap()
                );
                assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
            }
        }
    }

    /// Rails cornered at knots 0.75 and 0.75 + 1e-9, closer than `EFF_ZERO_PARAM`: no
    /// knot vector a B-spline keeps holds both, and merging them would move a corner knot
    /// under its rail. The synchronisation is refused with the typed cause naming both
    /// knots and the generator's status `SM_ERR`, and both rails and the centre line stay
    /// as they were. (Control: `section_sync_keeps_rail_corners_at_close_end_knots`,
    /// corners 1e-7 apart, are both kept.)
    #[test]
    fn section_sync_refuses_corner_knots_closer_than_the_parameter_zero() {
        let k = Kernel::default();
        let (mut a, mut b) = (cornered_rail(0.75, 0.), cornered_rail(0.75 + 1e-9, 1.));
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let centre = line(p(0., 0., 0.), p(1., 0.5, 0.5));
        let centre_before = centre.nurb_ref().unwrap().clone();
        let mut center = Curve::from(centre);
        let err = CircularCrossSectionFsg::default()
            .create_surface_from_curves(&k, &mut center, &mut a, &mut b, 1e-4, false)
            .unwrap_err();
        let cause = TraceFailure::KnotUnionTooClose {
            knots: [0.75, 0.75 + 1e-9],
        };
        assert_eq!(err, SolidError::blend_trace(OP_CIRC, cause));
        assert_eq!(
            err.blend_failure(),
            Some(&crate::error::blend::BlendFailure::Trace(cause))
        );
        assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(err.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        let centre = nurb_part_mut(&mut center).unwrap().unwrap();
        assert_eq!(centre.nurb_ref().unwrap(), &centre_before);
    }

    /// The solver's entry to the generator (`create_surface`, through
    /// `create_surface_of_sections`) passes the refused knot union on as its typed cause,
    /// unwrapped, and hands back the solver's rails and centre line as they were.
    #[test]
    fn section_sync_refusal_reaches_the_solver_typed_with_its_curves_kept() {
        let k = Kernel::default();
        let (mut a, mut b) = (cornered_rail(0.75, 0.), cornered_rail(0.75 + 1e-9, 1.));
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let mut centre = line(p(0., 0., 0.), p(1., 0.5, 0.5));
        let centre_before = centre.nurb_ref().unwrap().clone();
        let err = CircularCrossSectionFsg::default()
            .create_surface(
                &k,
                1e-4,
                FilletSolverType::ConstRadius,
                &mut centre,
                &mut a,
                &mut b,
            )
            .unwrap_err();
        let cause = TraceFailure::KnotUnionTooClose {
            knots: [0.75, 0.75 + 1e-9],
        };
        assert_eq!(err, SolidError::blend_trace(OP_CIRC, cause));
        assert_eq!(err.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        assert_eq!(centre.nurb_ref().unwrap(), &centre_before);
    }

    /// The refusals above with an analytic line for the centre (`Line::from_points`
    /// makes no NURB): a knot union too close, and a rail of degree 18 the others cannot
    /// be elevated to, each leave the line without a NURB. Control: corners 0.05 apart are
    /// accepted, and the line then holds the union's NURB, on the line.
    #[test]
    fn section_sync_refusal_leaves_an_analytic_centre_without_a_nurb() {
        let k = Kernel::default();
        let fsg = CircularCrossSectionFsg::default();
        let analytic = || {
            let l = crate::curve::line::Line::from_points(p(0., 0., 0.), p(1., 0.5, 0.5), 3);
            Curve::from(l)
        };
        let line_of = |c: &Curve| match c.kind() {
            CurveKind::Line(l) => l.clone(),
            _ => panic!("the centre stays a line"),
        };
        let nurb = |c: &Curve| line_of(c).base().nurb_ref().ok().cloned();
        let made = |c: &Curve| {
            let line = line_of(c);
            let base = line.base_with_nurb().unwrap();
            base.nurb_ref().unwrap().clone()
        };
        let run = |center: &mut Curve, a: &mut BSplineCurve, b: &mut BSplineCurve| {
            fsg.create_surface_from_curves(&k, center, a, b, 1e-4, false)
                .unwrap_err()
        };

        let (mut a, mut b) = (cornered_rail(0.75, 0.), cornered_rail(0.75 + 1e-9, 1.));
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let mut center = analytic();
        assert_eq!(nurb(&center), None);
        let cause = TraceFailure::KnotUnionTooClose {
            knots: [0.75, 0.75 + 1e-9],
        };
        let err = run(&mut center, &mut a, &mut b);
        assert_eq!(err, SolidError::blend_trace(OP_CIRC, cause));
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        assert_eq!(nurb(&center), None);

        let pw = (0..19)
            .map(|i| CPoint::new(f64::from(i) / 18., 0.5, 1., NOW))
            .collect();
        let u = [[0.; 19], [1.; 19]].concat();
        let mut b = BSplineCurve::from_nurb(NurbCurve::new(pw, 18, u).expect("rail"), 3, false);
        let mut a = cornered_rail(0.75, 0.);
        let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let mut center = analytic();
        let mut copies = [before[0].clone(), before[1].clone(), made(&center)];
        let expected = make_compatible_exact(&mut copies).unwrap_err();
        assert_eq!(run(&mut center, &mut a, &mut b), expected);
        assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        assert_eq!(nurb(&center), None);

        // Control: the union is accepted, and the centre is refused after it on its
        // first section (it starts on the first rail).
        let (mut a, mut b) = (cornered_rail(0.75, 0.), cornered_rail(0.8, 1.));
        let mut center = analytic();
        let [r1, r2] = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
        let mut union = [r1, r2, made(&center)];
        make_compatible_exact(&mut union).unwrap();
        let err = run(&mut center, &mut a, &mut b);
        let vanishes = SolverFailure::RadiusVanishes { radius: 0.0 };
        assert_eq!(err, SolidError::blend_solver(OP_CIRC, vanishes));
        assert_eq!(a.nurb_ref().unwrap(), &union[0]);
        assert_eq!(b.nurb_ref().unwrap(), &union[1]);
        assert_eq!(nurb(&center).as_ref(), Some(&union[2]));
        let line = line_of(&center);
        for t in [0.5, 0.75, 0.8] {
            let at = line.base().evaluate_point(t).unwrap();
            let gap = at.distance(p(t, 0.5 * t, 0.5 * t));
            assert!(gap < 1e-12, "{t}: {gap:e}");
        }
    }

    /// A knot one rail refuses leaves both rails and the station list as
    /// they were, not the first rail refined alone.
    #[test]
    fn point_span_refused_knot_leaves_both_rails() {
        let mut a = line(p(0., 0., 0.), p(1., 0., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0.2, 0.));
        for t in [0.25, 0.5, 0.75] {
            a.insert_one_knot(t, 1).unwrap();
        }
        for t in [0.125, 0.5, 0.75] {
            b.insert_one_knot(t, 1).unwrap();
        }
        let (before_a, before_b) = (a.knots(None).unwrap(), b.knots(None).unwrap());
        let expected = b.clone().insert_one_knot(0.125, 1).unwrap_err();
        let mut knots = before_a.0.clone();
        let k = Kernel::default();
        let err = refine_test_span(&k, &mut a, &mut b, &mut knots, true, 1., 1e-4).unwrap_err();
        assert_eq!(err, expected);
        assert_eq!(knots, before_a.0);
        assert_eq!(a.knots(None).unwrap(), before_a);
        assert_eq!(b.knots(None).unwrap(), before_b);
    }

    /// The first usable section is too close for the skin. With centre
    /// one unit above rail a, the radii at width d are 1 and sqrt(1+d²).
    /// Widths 1 and 0.5 are skipped. Width 0.25 can supply a cubic.
    #[test]
    fn point_span_refuses_a_station_the_knot_fixup_merges() {
        let first = 0.5 / f64::from(1u32 << 31);
        for (width, divisor) in [(0.5, 2.), (1., 4.), (2., 8.)] {
            let (mut a, mut b) = (opening(first, 0.), opening(first, width));
            let mut knots = a.knots(None).unwrap().0;
            let before = [&a, &b].map(|r| r.nurb_ref().unwrap().clone());
            let err = refine_test_span(
                &Kernel::default(),
                &mut a,
                &mut b,
                &mut knots,
                true,
                1.,
                1e-5,
            )
            .unwrap_err();
            let cause = TraceFailure::KnotUnionTooClose {
                knots: [0., first / divisor],
            };
            assert_eq!(err, SolidError::blend_trace(OP_CIRC, cause));
            assert_eq!(knots, [0., first, 1.]);
            assert_eq!([&a, &b].map(|r| r.nurb_ref().unwrap().clone()), before);
        }
    }

    /// The degree-1 curve through `q` at 0, `first` and 1.
    fn bent(first: f64, q: [Point3; 3]) -> BSplineCurve {
        let pw = q
            .iter()
            .map(|pt| CPoint::new(pt.x, pt.y, pt.z, NOW))
            .collect();
        let nurb = NurbCurve::new(pw, 1, vec![0., 0., first, 1., 1.]).expect("curve");
        BSplineCurve::from_nurb(nurb, 3, false)
    }

    /// A rail from the origin that opens to width `w` over `[0, first]`.
    fn opening(first: f64, w: f64) -> BSplineCurve {
        bent(first, [p(0., 0., 0.), p(1., w, 0.), p(2., w, 0.)])
    }

    /// Rails that open to width w over a first span of 2^-25 on [0, 1],
    /// longer than `EFF_ZERO_PARAM` (1.2e-8). Control: w = 0.01 takes one
    /// station, 2^-26, knots the skin's fix-up keeps. At w = 0.02 the next,
    /// 2^-27, would stay on the rails while the skin's fix-up spreads it: it
    /// is refused, and both rails and `knots` keep the control's stations.
    #[test]
    fn point_span_refuses_a_station_the_skin_fixup_moves() {
        let k = Kernel::default();
        let first = 1. / f64::from(1u32 << 25);
        let run = |w: f64| {
            let (mut a, mut b) = (opening(first, 0.), opening(first, w));
            let mut knots = a.knots(None).unwrap().0;
            let res = refine_test_span(&k, &mut a, &mut b, &mut knots, true, 1., 1e-5);
            (res, knots, [a, b])
        };
        // (as the skin's `BSplineSurface::from_gw_nurb` fixes its knots up)
        let skin = |u: &[f64]| {
            let mut v = u.to_vec();
            crate::nurbs::nurbs_crv::fixup_knot_vector(&mut v, EFF_ZERO_PARAM);
            v
        };
        let stations = [0., first / 2., first, 1.];
        let (res, knots, kept) = run(0.01);
        res.unwrap();
        assert_eq!(knots, stations);
        let held = kept[0].nurb_ref().unwrap().knots().to_vec();
        assert_eq!(skin(&held), held);

        let (res, knots, rails) = run(0.02);
        let close = TraceFailure::KnotUnionTooClose {
            knots: [0., first / 4.],
        };
        let err = res.unwrap_err();
        assert_eq!(err, SolidError::blend_trace(OP_CIRC, close));
        assert_eq!(err.sm_status(), Some(crate::error::SM_ERR));
        let asked = [0., 0., first / 4., first / 2., first, 1., 1.];
        assert_ne!(skin(&asked), asked);
        assert_eq!(knots, stations);
        for (rail, control) in rails.iter().zip(&kept) {
            assert_eq!(rail.knots(None).unwrap(), control.knots(None).unwrap());
        }
        let b = opening(first, 0.02);
        for t in [first / 4., first / 2., 0.5] {
            let [now, was] = [&rails[1], &b].map(|r| r.evaluate_point(t).unwrap());
            assert!(now.distance(was) < 1e-12, "{t}");
        }
    }

    /// Degree-1 rails over [0, 1] that meet at the end `at_start` names and
    /// open to width `w` 2^-25 from it, with a pair the skin's fix-up spreads,
    /// 1e-8 long, at the other end.
    fn pinched(at_start: bool, w: f64) -> [BSplineCurve; 2] {
        let open = 1. / f64::from(1u32 << 25);
        let (u, ys) = if at_start {
            ([0., 0., open, 1. - 1e-8, 1., 1.], [0., w, w, w])
        } else {
            ([0., 0., 1e-8, 1. - open, 1., 1.], [w, w, w, 0.])
        };
        [[0.; 4], ys].map(|row| {
            let pw = [0., 1., 2., 3.]
                .into_iter()
                .zip(row)
                .map(|(x, y)| CPoint::new(x, y, 0., NOW))
                .collect();
            let nurb = NurbCurve::new(pw, 1, u.to_vec()).expect("rail");
            BSplineCurve::from_nurb(nurb, 3, false)
        })
    }

    /// Rails holding a pair the skin's fix-up spreads (1e-8 long) at the end
    /// away from where they meet. Control (w = 0.01): the station 2^-26 from
    /// the meeting end is kept, the short pair as it was. At w = 0.02 the
    /// next, 2^-27 from that end, is refused as on rails without the pair, at
    /// either end; both rails and `knots` keep the control's knots.
    #[test]
    fn point_span_refuses_a_moved_station_beside_a_short_pair() {
        let k = Kernel::default();
        let run = |at_start: bool, w: f64| {
            let [mut a, mut b] = pinched(at_start, w);
            let mut knots = a.knots(None).unwrap().0;
            let res = refine_test_span(&k, &mut a, &mut b, &mut knots, at_start, 1., 1e-5);
            (res, knots, [a, b])
        };
        let [q, h, e] = [25, 26, 27].map(|i| 1. / f64::from(1u32 << i));
        for (at_start, stations, short, close) in [
            (true, [0., h, q, 1. - 1e-8, 1.], [1. - 1e-8, 1.], [0., e]),
            (
                false,
                [0., 1e-8, 1. - q, 1. - h, 1.],
                [0., 1e-8],
                [1. - h, 1. - e],
            ),
        ] {
            let (res, knots, kept) = run(at_start, 0.01);
            res.unwrap();
            assert_eq!(knots, stations);
            let held: Vec<Vec<f64>> = kept
                .iter()
                .map(|r| r.nurb_ref().unwrap().knots().to_vec())
                .collect();
            for u in &held {
                assert_eq!(knots_fixup_would_move(u, EFF_ZERO_PARAM), Some(short));
            }

            let (res, knots, rails) = run(at_start, 0.02);
            let close = TraceFailure::KnotUnionTooClose { knots: close };
            assert_eq!(res.unwrap_err(), SolidError::blend_trace(OP_CIRC, close));
            assert_eq!(knots, stations);
            for (rail, u) in rails.iter().zip(&held) {
                assert_eq!(rail.nurb_ref().unwrap().knots(), u.as_slice());
            }
        }
    }

    /// Downstream, through the generator, under a centre 1 above the rails'
    /// meeting end 1: at w = 0.02 the refusal above reaches the caller before
    /// any section, with the rails on the control's knots, short pair and
    /// all, and the centre as it was. Control (w = 0.01): the generator takes
    /// the station 2^-26 from the end, then refuses the other end where
    /// the moved knot cannot represent the rail within tolerance.
    #[test]
    fn point_span_refusal_beside_a_short_pair_reaches_the_generator() {
        let k = Kernel::default();
        let [q, h, e] = [25, 26, 27].map(|i| 1. / f64::from(1u32 << i));
        let held = [0., 0., 1e-8, 1. - q, 1. - h, 1., 1.];
        let close = TraceFailure::KnotUnionTooClose {
            knots: [1. - h, 1. - e],
        };
        let refusal = SolidError::blend_trace(OP_CIRC, close);
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let centre = line(p(0., 0., 1.), p(3., 0., 1.));
        for (w, refused) in [(0.01, false), (0.02, true)] {
            let [mut a, mut b] = pinched(false, w);
            let mut c = Curve::from(centre.clone());
            let res = fsg.create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-5, false);
            assert_eq!(
                res.unwrap_err(),
                if refused {
                    refusal.clone()
                } else {
                    SolidError::blend_trace(
                        OP_CIRC,
                        TraceFailure::KnotUnionTooClose { knots: [0., 1e-8] },
                    )
                }
            );
            for rail in [&a, &b] {
                assert_eq!(rail.nurb_ref().unwrap().knots(), held);
            }
            let after = nurb_part_mut(&mut c).unwrap().unwrap();
            assert_eq!(after.nurb_ref().unwrap(), centre.nurb_ref().unwrap());
        }
    }

    /// Degree-1 rails over [0, 1] that meet at 1 and open to width `w` at
    /// 1 - 2^-25, the upper knot of a pair `short` long.
    fn pushed(short: f64, w: f64) -> [BSplineCurve; 2] {
        let near = 1. - 1. / f64::from(1u32 << 25);
        let u = [0., 0., near - short, near, 1., 1.];
        [[0.; 4], [w, w, w, 0.]].map(|row| {
            let pw = [0., 1., 2., 3.]
                .into_iter()
                .zip(row)
                .map(|(x, y)| CPoint::new(x, y, 0., NOW))
                .collect();
            let nurb = NurbCurve::new(pw, 1, u.to_vec()).expect("rail");
            BSplineCurve::from_nurb(nurb, 3, false)
        })
    }

    /// The first station, 1 - 2^-26 (w = 0.01), 2^-26 from both neighbours,
    /// above a pair the skin's fix-up spreads. 1e-9 long, the spread pushes
    /// 1 - 2^-25 into the station, which the fix-up then moves: refused before
    /// either rail is edited, and through the generator before any section,
    /// the centre as it was. Control: a pair 1e-8 long, also spread, leaves
    /// the station where it is, and it is kept.
    #[test]
    fn point_span_refuses_a_station_a_short_pair_pushes_into() {
        let k = Kernel::default();
        let [q, h] = [25, 26].map(|i| 1. / f64::from(1u32 << i));
        let near = f64::midpoint(1. - q - 1e-9, 1. - q) + EFF_ZERO_PARAM * 1.01 / 2.;
        assert!(1. - h - near < EFF_ZERO_PARAM);
        let close = TraceFailure::KnotUnionTooClose {
            knots: [near, 1. - h],
        };
        let refusal = SolidError::blend_trace(OP_CIRC, close);
        for (short, refused) in [(1e-9, true), (1e-8, false)] {
            let [mut a, mut b] = pushed(short, 0.01);
            let held = a.nurb_ref().unwrap().knots().to_vec();
            assert_eq!(
                knots_fixup_would_move(&held, EFF_ZERO_PARAM),
                Some([1. - q - short, 1. - q])
            );
            let asked = [0., 0., 1. - q - short, 1. - q, 1. - h, 1., 1.];
            let mut skin = asked.to_vec();
            crate::nurbs::nurbs_crv::fixup_knot_vector(&mut skin, EFF_ZERO_PARAM);
            assert_eq!(skin[4].to_bits() != (1. - h).to_bits(), refused, "{short}");
            let mut knots = a.knots(None).unwrap().0;
            let res = refine_test_span(&k, &mut a, &mut b, &mut knots, false, 1., 1e-5);
            let kept: &[f64] = if refused {
                assert_eq!(res.unwrap_err(), refusal);
                &held
            } else {
                res.unwrap();
                &asked
            };
            assert_eq!(a.knots(None).unwrap().0, knots);
            for rail in [&a, &b] {
                assert_eq!(rail.nurb_ref().unwrap().knots(), kept);
            }
        }
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let centre = line(p(0., 0., 1.), p(3., 0., 1.));
        let [mut a, mut b] = pushed(1e-9, 0.01);
        let held = a.nurb_ref().unwrap().knots().to_vec();
        let mut c = Curve::from(centre.clone());
        let res = fsg.create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-5, false);
        assert_eq!(res.unwrap_err(), refusal);
        for rail in [&a, &b] {
            assert_eq!(rail.nurb_ref().unwrap().knots(), held.as_slice());
        }
        let after = nurb_part_mut(&mut c).unwrap().unwrap();
        assert_eq!(after.nurb_ref().unwrap(), centre.nurb_ref().unwrap());
    }

    #[test]
    fn point_span_stops_before_a_repair_over_budget() {
        let k = Kernel::default();
        let [mut a, mut b] = pushed(1e-8, 0.01);
        let mut knots = a.knots(None).unwrap().0;
        let held = knots.clone();
        let centre = Curve::from(line(p(0., 0., 1.), p(3., 0., 1.)));
        // A spread and its confirming pass fit on the first rail.
        // The second rail must not start a fresh allowance.
        let mut passes = 2;
        let err = refine_point_span(
            &k,
            [&mut a, &mut b],
            &mut knots,
            false,
            &mut passes,
            &centre,
            1e-5,
            false,
        )
        .unwrap_err();
        assert!(matches!(
            err.blend_failure(),
            Some(crate::error::blend::BlendFailure::NotCertified { .. })
        ));
        assert_eq!(passes, 0);
        assert_eq!(knots, held);
        for rail in [&a, &b] {
            assert_eq!(rail.knots(None).unwrap().0, held);
        }
        let mut passes = POINT_REPAIR_PASSES;
        refine_point_span(
            &k,
            [&mut a, &mut b],
            &mut knots,
            false,
            &mut passes,
            &centre,
            1e-5,
            false,
        )
        .unwrap();
        assert!(passes < POINT_REPAIR_PASSES - 2);
        assert!(knots.len() > held.len());
    }

    /// The centre meets rail a at the midpoint. Neither arc can use it.
    /// Both widths exceed the position limit, so the generator refuses
    /// before either rail gains that station.
    #[test]
    fn point_span_refusal_is_one_path_for_either_arc() {
        let k = Kernel::default();
        let first = 1. / f64::from(1u32 << 25);
        let centre = bent(first, [p(0., 0., 1.), p(1., 0., -1.), p(2., 0., -1.)]);
        let stations = [0., first, (1. + first) / 2., 1.];
        let refusal = crate::error::blend::BlendFailure::NotCertified {
            halvings: 0,
            stations: 4,
        };
        for complement in [false, true] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                complement,
                ..Default::default()
            };
            for w in [0.01, 0.02] {
                let (mut a, mut b) = (opening(first, 0.), opening(first, w));
                let mut c = Curve::from(centre.clone());
                let err = fsg
                    .create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-5, false)
                    .unwrap_err();
                assert_eq!(
                    err.blend_failure(),
                    Some(&refusal),
                    "complement {complement}, w {w}"
                );
                for rail in [&a, &b] {
                    assert_eq!(rail.knots(None).unwrap().0, stations);
                    let held = rail.nurb_ref().unwrap().knots();
                    assert_eq!(knots_fixup_would_move(held, EFF_ZERO_PARAM), None);
                }
                let after = nurb_part_mut(&mut c).unwrap().unwrap();
                assert_eq!(after.nurb_ref().unwrap(), centre.nurb_ref().unwrap());
            }
        }
    }

    /// The sections `cross_section_at` builds at the station kept above
    /// (2^-26, width 0.005, the centre 1 above rail a): the minor arc, about
    /// 0.005 radians, and its complement, the rest of that circle. Both run
    /// from rail a to rail b; the minor arc's middle lies by the rails, the
    /// complement's across the circle.
    #[test]
    fn point_span_station_builds_the_minor_arc_and_its_complement() {
        let k = Kernel::default();
        let first = 1. / f64::from(1u32 << 25);
        let (mut a, mut b) = (opening(first, 0.), opening(first, 0.01));
        let mut knots = a.knots(None).unwrap().0;
        refine_test_span(&k, &mut a, &mut b, &mut knots, true, 1., 1e-5).unwrap();
        let t = first / 2.;
        assert_eq!(knots[1], t);
        let centre = Curve::from(bent(first, [p(0., 0., 1.), p(1., 0., 1.), p(2., 0., 1.)]));
        let ends = [&a, &b].map(|r| r.evaluate_point(t).unwrap());
        for (complement, middle) in [(false, 0.0025), (true, 2.)] {
            let fsg = CircularCrossSectionFsg {
                approximate_arcs: false,
                complement,
                ..Default::default()
            };
            let (mut sections, mut params) = (Vec::new(), Vec::new());
            let (mut most, mut fewest) = (0, usize::MAX);
            let mut arcs = ArcCounts::new(true);
            // The complement exists at this station but not at the
            // preceding point. Compare the arcs on the open side of it.
            fsg.cross_section_at(
                &k,
                0,
                1,
                &knots[1..],
                &centre,
                &a,
                &b,
                1e-5,
                false,
                &mut sections,
                &mut params,
                &mut most,
                &mut fewest,
                &mut arcs,
            )
            .unwrap();
            assert_eq!(params, [t, first]);
            let [Some(arc), Some(_)] = sections.as_slice() else {
                panic!("two arcs");
            };
            let ivl = arc.natural_interval();
            let at = |s: f64| arc.evaluate_point(s).unwrap();
            assert!(at(ivl.min()).distance(ends[0]) < 1e-12);
            assert!(at(ivl.max()).distance(ends[1]) < 1e-12);
            let off = at(f64::midpoint(ivl.min(), ivl.max())).distance(ends[0]);
            assert!(
                (off - middle).abs() < 1e-4,
                "complement {complement}: {off}"
            );
        }
    }

    /// A round square to its edge whose radius vanishes where its rails
    /// meet: its sections are quarter circles about the edge to the tip,
    /// so the point section keeps the circles' weights, not unit weights.
    #[test]
    fn a_square_point_section_on_its_centre_keeps_the_circle_weights() {
        let k = Kernel::default();
        let mut c = Curve::from(line(p(0., 0., 0.), p(1., 0., 0.)));
        let mut a = line(p(0., 0., 0.), p(1., 1., 0.));
        let mut b = line(p(0., 0., 0.), p(1., 0., 1.));
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let skin = fsg
            .create_surface_from_curves_of_balls(&k, &mut c, &mut a, &mut b, 1e-4, false, false)
            .unwrap();
        let form = ControlPointForm::EuclideanRational;
        let row = |i: usize| -> Vec<f64> {
            (0..skin.number_control_points(SurfParamType::V))
                .map(|j| skin.control_point(form, i, j).unwrap().1)
                .collect()
        };
        let tip = row(0);
        let end = row(skin.number_control_points(SurfParamType::U) - 1);
        assert_eq!(tip.len(), end.len());
        assert!(
            tip.iter().zip(&end).all(|(w, e)| (w - e).abs() < 1e-12),
            "{tip:?} {end:?}"
        );
        assert!(tip.iter().any(|&w| w < 0.99), "{tip:?}");
        // Control: a point section off the centre line ends a fixed radius,
        // which keeps unit weights (`a_point_section_takes_the_limiting_weight_of_its_circle`).
        let off = BSplineCurve::create_point_curve(p(0., 1., 0.)).unwrap();
        let on = point_section_on_centre(&k, &[off], &[0.], &c, 1e-4).unwrap();
        assert!(!on);
    }

    /// A fixed ball has a vanishing arc angle at the tip. A shrinking
    /// ball can keep a finite angle all the way to its last section.
    #[test]
    fn a_point_section_takes_the_limiting_weight_of_its_circle() {
        use crate::nurbs::b_spline_curve::NurbCircleParam;

        let tip = p(0., 20., 5.);
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let circle =
            BSplineCurve::create_circle_segment(3, &frame, 1., 0., 45., NurbCircleParam::Quadratic)
                .unwrap();
        let form = ControlPointForm::EuclideanRational;
        let (_, middle) = circle.control_point(form, 1).unwrap();
        assert!(middle < 1.);
        for (fixed, weight) in [(true, 1.), (false, middle)] {
            let point = BSplineCurve::create_point_curve(tip).unwrap();
            let mut sections = [point, circle.clone()];
            collapse_point_sections(&mut sections, &[0., 1.], |_, _| Ok(fixed)).unwrap();
            let [end, _] = sections;
            assert_eq!(end.number_control_points().unwrap(), 3);
            let (pole, w) = end.control_point(form, 1).unwrap();
            assert_eq!(w, weight);
            if fixed {
                assert_eq!(pole, tip);
            }
        }
    }

    /// A round square to its edge that vanishes on its centre line at
    /// `t = 0` and closes on tangent faces at radius 1 at `t = 1`. The rails
    /// differ by `t (1 - t) (0, -1, 2)`, square to `x`, and the centre is
    /// their midpoint moved `t` along `x`, so both rails are equally far
    /// from it. The tip keeps its nearest circle's weights; the tangent end
    /// takes unit weights, where one decision for both gave it its circle's.
    #[test]
    fn mixed_point_ends_each_take_their_own_weight_limit() {
        let k = Kernel::default();
        let quadratic = |q: [Point3; 3]| {
            let pw = q
                .iter()
                .map(|pt| CPoint::new(pt.x, pt.y, pt.z, NOW))
                .collect();
            let knots = vec![0., 0., 0., 1., 1., 1.];
            BSplineCurve::from_nurb(NurbCurve::new(pw, 2, knots).expect("curve"), 3, false)
        };
        let mut a = line(p(0., 0., 0.), p(1., 1., 0.));
        let mut b = quadratic([p(0., 0., 0.), p(0.5, 0., 1.), p(1., 1., 0.)]);
        let mut c = Curve::from(quadratic([p(0., 0., 0.), p(1., 0.25, 0.5), p(2., 1., 0.)]));
        let fsg = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        };
        let skin = fsg
            .create_surface_from_curves_of_balls(&k, &mut c, &mut a, &mut b, 1e-4, false, false)
            .unwrap();
        // The middle weight of the circle at station `t` split into `arcs` equal arcs.
        let middle = |t: f64, arcs: usize| {
            let centre = c.evaluate_point(&k, t).unwrap();
            let [u, v] = [&a, &b].map(|r| r.evaluate_point(t).unwrap() - centre);
            det::cos(det::acos(u.dot(v) / (u.length() * v.length())) / (2 * arcs) as f64)
        };
        let form = ControlPointForm::EuclideanRational;
        let row = |i: usize| -> Vec<f64> {
            (0..skin.number_control_points(SurfParamType::V))
                .map(|j| skin.control_point(form, i, j).unwrap().1)
                .collect()
        };
        let stations = a.knots(None).unwrap().0;
        let tip = row(0);
        let end = row(skin.number_control_points(SurfParamType::U) - 1);
        let arcs = (tip.len() - 1) / 2;
        // On the centre line: the nearest circle's weights.
        let w = middle(stations[1], arcs);
        assert!(w < 0.99, "{w}");
        for (j, &weight) in tip.iter().enumerate() {
            let expected = if j % 2 == 1 { w } else { 1. };
            assert!((weight - expected).abs() < 1e-12, "{tip:?} {w}");
        }
        // Off the centre line: unit weights, though its circle's are below one.
        let w = middle(stations[stations.len() - 2], arcs);
        assert!(w < 1. - 1e-6, "{w}");
        assert!(end.iter().all(|&e| (e - 1.).abs() < 1e-12), "{end:?}");
    }

    /// An off-centre point at 0 takes unit weights, an on-centre point at 0.125 its
    /// circle's. Its donor is the circle at 0.5, not the nearer point at 0 already
    /// given that circle's arcs with unit weights. Control: the on-centre point alone
    /// with the circle gets the same weights.
    #[test]
    fn a_point_section_takes_its_weights_from_a_circle_not_a_collapsed_point() {
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let circle =
            BSplineCurve::create_circle_segment(3, &frame, 1., 0., 45., NurbCircleParam::Quadratic)
                .unwrap();
        let form = ControlPointForm::EuclideanRational;
        let weights = |c: &BSplineCurve| -> Vec<f64> {
            (0..c.number_control_points().unwrap())
                .map(|j| c.control_point(form, j).unwrap().1)
                .collect()
        };
        assert!(weights(&circle).iter().any(|&w| w < 0.99));
        let point = |x: f64| BSplineCurve::create_point_curve(p(x, 20., 5.)).unwrap();
        let fixed = |_: &BSplineCurve, t: f64| -> Result<bool> { Ok(t < 0.0625) };

        let mut alone = [point(0.125), circle.clone()];
        collapse_point_sections(&mut alone, &[0.125, 0.5], fixed).unwrap();
        assert_eq!(weights(&alone[0]), weights(&circle));

        let mut sections = [point(0.), point(0.125), circle.clone()];
        collapse_point_sections(&mut sections, &[0., 0.125, 0.5], fixed).unwrap();
        let [off, on, kept] = &sections;
        assert!(weights(off).iter().all(|&w| (w - 1.).abs() < 1e-15));
        assert_eq!(weights(on), weights(&alone[0]));
        for j in 0..on.number_control_points().unwrap() {
            let pole = on.control_point(form, j).unwrap().0;
            assert!(pole.distance(p(0.125, 20., 5.)) < 1e-12, "{pole:?}");
        }
        assert_eq!(kept.nurb_ref().unwrap(), circle.nurb_ref().unwrap());
    }

    /// Downstream of the above, in the generator: a round on C1 quadratic rails that
    /// join at 0.875 and run on as one line to `t = 1`, about the centre line
    /// `(0.4 + 0.6 t, 0, 0)`. Its point sections are at 0.875, 0.05 off the centre (unit
    /// weights), and at 1, on it. The skin's end row is the section at 1, with the
    /// weights of the circle at 0.4375, not those of the nearer point at 0.875.
    #[test]
    fn an_on_centre_end_point_skins_with_circle_weights_past_an_off_centre_point() {
        let k = Kernel::default();
        let rail = |start: Point3| {
            let pw = [start, p(0.4375, 0., 0.), p(0.9375, 0., 0.), p(1., 0., 0.)]
                .iter()
                .map(|q| CPoint::new(q.x, q.y, q.z, NOW))
                .collect();
            let knots = vec![0., 0., 0., 0.875, 1., 1., 1.];
            BSplineCurve::from_nurb(NurbCurve::new(pw, 2, knots).expect("rail"), 3, false)
        };
        let (mut a, mut b) = (rail(p(0., 1., 0.)), rail(p(0., 0., 1.)));
        let mut c = Curve::from(line(p(0.4, 0., 0.), p(1., 0., 0.)));
        let skin = CircularCrossSectionFsg {
            approximate_arcs: false,
            ..Default::default()
        }
        .create_surface_from_curves(&k, &mut c, &mut a, &mut b, 1e-4, false)
        .unwrap();
        assert_eq!(a.knots(None).unwrap().0, [0., 0.4375, 0.875, 1.]);
        let form = ControlPointForm::EuclideanRational;
        let last = skin.number_control_points(SurfParamType::U) - 1;
        let end: Vec<f64> = (0..skin.number_control_points(SurfParamType::V))
            .map(|j| skin.control_point(form, last, j).unwrap().1)
            .collect();
        let arcs = (end.len() - 1) / 2;
        let centre = c.evaluate_point(&k, 0.4375).unwrap();
        let [u, v] = [&a, &b].map(|r| r.evaluate_point(0.4375).unwrap() - centre);
        let w = det::cos(det::acos(u.dot(v) / (u.length() * v.length())) / (2 * arcs) as f64);
        assert!(w < 0.99, "{w}");
        for (j, &weight) in end.iter().enumerate() {
            let expected = if j % 2 == 1 { w } else { 1. };
            assert!((weight - expected).abs() < 1e-12, "{end:?} {w}");
        }
    }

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
            let off = (hypot(q.x, q.y) - radius).abs();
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
}
