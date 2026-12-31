//! Fillet geometry, part 2: the surface/surface intersection curve between two points
//! (`sm_SrfSrfIntersection`), the fillet vertex calculators that intersect two rails,
//! a rail with a side edge, or a fillet with a cross-sectional or set-back plane, the
//! rail/rail interpolation edge of a corner, the split-face bookkeeping of a fillet
//! edge, and the fillet vertex / fillet edge constructors and the fillet geometry
//! destructor.
//!
//! Upstream: `source/SMLib/src/SmFilletGeom.cpp`, `source/SMLib/inc/SmFilletGeom.h`.
//!
//! | Rust                                              | Upstream                                     |
//! |---------------------------------------------------|----------------------------------------------|
//! | [`srf_srf_intersection`], [`SrfSrfCurves`], [`SrfSrfOptions`] | `sm_SrfSrfIntersection`          |
//! | [`FilletVertex::new`](super::p1::FilletVertex::new) (in `p1`) | `SmFilletVertex::SmFilletVertex` |
//! | [`FilletBrep::calc_rail_int_rail`]                | `SmFilletVertex::CalcRailIntRail`            |
//! | [`FilletBrep::calc_rail_int_edgeuse`]             | `SmFilletVertex::CalcRailIntEdgeuse`         |
//! | [`FilletBrep::calc_vert_on_cross_section`]        | `SmFilletVertex::CalcVertOnCrossSection`     |
//! | [`FilletBrep::calc_set_back_vert`]                | `SmFilletVertex::CalcSetBackVert`            |
//! | [`FilletBrep::calc_join_section`]                 | the fork's `SmFilletVertex::CalcJoinSection` (`SmBlendCornerJoin.cpp`, 543d25a; WR-697) |
//! | [`FilletBrep::new_fillet_edge`](super::p1::FilletBrep::new_fillet_edge) (in `p1`) | `SmFilletEdge::SmFilletEdge` |
//! | [`FilletBrep::calc_rail_rail_interpolation`]      | `SmFilletEdge::CalcRailRailInterpolation`    |
//! | [`FilletBrep::update_edge_split_face`]            | `SmFilletEdge::UpdateSplitFace`              |
//! | [`FilletBrep::destroy_geom`]                      | `SmFilletGeom::~SmFilletGeom`                |
//!
//! Deviations:
//! - **A rollover's piece ends at a Join on the shared ball (solidcore-native).**
//!   `CalcRailIntEdgeuse` of a piece of a rollover partway along
//!   (`FilletGeomType::TangentRollover`), at a Join, takes the other blend's ball there where
//!   it is one of the piece's offsets and touches the side edge (`joined_rollover_end`): the
//!   piece's rail end parameters name its replaced offset, and its rollover guesses its first
//!   rail crossing, which can lie far along it.
//! - **A blend's net to the intersection's tolerance (#2510).** `SrfSrfIntersection`
//!   evaluates a blend by its definition as its certified net where the net's bound is
//!   within its approximation tolerance
//!   ([`crate::surface::procedural_blend::NetScope::within`]).
//! - **Rail end on the continued surface (WR-630, #960).** `CalcRailIntEdgeuse` evaluates the
//!   rail's end on its base surface with out-of-bounds evaluation on (the fork's
//!   tangency-labs/smlib@3f22e97).
//! - **A closed curve between two points (not upstream).** `SrfSrfIntersection` trims a
//!   closed candidate curve between the parameters its end points drop to, so the curve could
//!   run from the start the other way round: a point at the curve's closure has two parameters
//!   (the interval's ends) and the drop gives either, and the curve between the points may run
//!   through the closure. With `SrfSrfOptions::closed_by_start_direction` (off by default,
//!   set for the cap edge of a rail ending inside the face it rolled onto, whose start
//!   direction is the edge's own tangent there), the curve that leaves the start along the
//!   start direction is taken (`closure_ends`, `through_closure`); one run through the closure
//!   has no UV curve on a surface whose seam it crosses. A curve that leaves the start
//!   against it, traced or a candidate, is passed over (`leaves_along`), and with none left
//!   the intersection fails (`BlendFailure::SrfSrfHeadingNotFollowed`).
//! - **A rail's end at a side edge starts from the round's corner section (#13538).**
//!   `CalcRailIntEdgeuse`'s first guess on the side edge is where the ball's section through
//!   the filleted edge's end there touches it ([`edge_section`]), not upstream's fraction of
//!   the edge's length by the radius. Faces that hold a second ball at the side edge (two
//!   crossing cylinders, whose offsets continued as themselves are whole circles, hold the
//!   round of each crossing) let a guess away from the corner solve onto the other ball. The
//!   rest of upstream's guesses follow unchanged.
//! - **Two rails' crossing on an edge shorter than twice the radius (#17511, not upstream).**
//!   `CalcRailIntRail`'s guess is the midpoint of the points twice the radius along each edge.
//!   Where that length runs past an edge's far end, the point is not on the edge (a quarter
//!   circle of radius 10 rounded 8: it lay by the arc's far end, and the solve found the rails'
//!   other crossing, a ball past the arc's end). There, and only there, the guess is the rails'
//!   crossing to second order at the vertex (`second_order_rail_guess`, `rails_crossing`): each
//!   rail its edge's osculating circle on the edge's own span, offset as far as the round's
//!   centre stands off the side face (the side's offset surface), the crossing ahead of the
//!   vertex along both nearest the rails' points there, else the midpoint of those points. For
//!   straight and circular edges on a plane between square faces it is the crossing itself.
//!   A rail within its edge's tolerance of its tangent line over the corner is that line
//!   (#25628): a straight edge's curvature of rounding noise made a circle that met the other
//!   rail again about 1e24 mm on, and that crossing was taken.
//!   The same rails say whether two rounds next to each other round a vertex of four edges have
//!   a crossing beside the vertex to mitre on (`rails_cross_beside_vertex`, read by
//!   [`crate::blend::blend_corner::end_face_mitre`]).
//! - **A held chamfer's rail end belongs to its selected edge (#42377).** Only within
//!   `with_rail_ends_on_the_picked_edge`, a further try of a chamfer refused or built
//!   wrong without it. A converged root on the same two supports can belong to their other edge. The supports' tangent
//!   planes at the two feet identify the nearer shared support edge, including edges on
//!   separate faces proved to lie on the same analytic supports. Connected pieces are kept
//!   together; only a strictly nearer disconnected component continues the search.
//!   There is no setback-sized bound on the distance to a capped edge. Rolled supports keep
//!   their existing search.
//! - **Rails rolled over a smooth far edge, the whole length (#15767, solidcore-native).** A
//!   solver's rail rolled before the trace onto the face beyond a smooth far edge of its face
//!   (`FilletSolver::rolled_faces`, [`crate::blend::fillet_tangent_rollover`]) has its section's
//!   parameters on that face's surface: a mate on that side is evaluated on it (`mate_point`; on
//!   the edge's pipe, the rail's support, where it rolled onto a sharp edge), and a join's
//!   shared section takes its feet guess there (the vertex's foot taken to the rolled-over
//!   edge's nearest point, dropped on that surface) and its ends from a blend whose
//!   rails roll on the section's two faces. At a corner where only the second blend rolled, the
//!   side it rolled on being the mate's (`CalcRailIntEdgeuse`), the rolled blend places the vertex
//!   and its mate: the other's section there lies on its own face's continuation, which it leaves
//!   only in its own rollover after the trace. Without a rolled rail all of this is upstream's.
//! - **Object model.** As in `blend.fillet_geom_p1` and `_p4`, fillet vertices, edges
//!   and geometries are ids of the [`FilletBrep`] (`self`). `GetFilletSolver()` is an
//!   opaque [`FilletSolverId`] resolved in the caller's `solvers` table (index `id.0`;
//!   an id not in the table is [`SolidError::InvalidInput`], a geometry without a
//!   solver where upstream dereferences it `SM_ERR_NULL_POINTER`). The rollover
//!   caller can supply its single live solver with its actual id through
//!   `calc_rail_int_edgeuse_with_solver_ops`, which retains derived virtual
//!   operations. An unresolved adjacent id is an error.
//!   The target B-rep
//!   (the classifications, original faces and the solvers' edge uses) is `target`. The
//!   constructors `SmFilletVertex(SmFilletCorner*)` and `SmFilletEdge(SmFilletBrep*,
//!   SmFilletCorner*)` were co-ported with `blend.fillet_geom_p1` as
//!   [`FilletVertex::new`](super::p1::FilletVertex::new) and
//!   [`FilletBrep::new_fillet_edge`](super::p1::FilletBrep::new_fillet_edge) and are
//!   this unit's; `~SmFilletGeom` is [`FilletBrep::destroy_geom`] (the geometry stays in
//!   the append-only table; its centre line, owned vertices and offset surfaces go).
//! - **Vertices.** `sm_SrfSrfIntersection` takes the points of its `SmVertex`
//!   arguments (as `sm_TwoPntsIntersection` does in `blend.fillet_geom_p1`); the start
//!   direction is updated in place (`sm_TwoPntsIntersection` unitises it).
//! - **Curves.** The intersection curves keep their kind ([`Curve`]): upstream returns
//!   `SmBSplineCurve*` pointers to whatever `SmBSplineCurve`-derived object the
//!   intersector made (`SmLine`, `SmEllipse`, ...). A best curve of a kind not derived
//!   from `SmBSplineCurve` (upstream: `SM_CAST_PTR` gives `NULL`, then dereferenced) is
//!   `SM_ERR_NULL_POINTER`; such a UV curve counts as missing, as upstream, and is
//!   rebuilt by `DropCurve`.
//! - **Lazy plane NURBs.** `sm_SrfSrfIntersection` starts with `GetNaturalUVDomain` of
//!   both surfaces, which upstream makes a plane's NURB in place (finding "Lazy NURB through `const_cast`"); the port's query does not, so the routine works on
//!   copies of such planes with their NURB made (the caller's surfaces stay as they
//!   were, where upstream's now hold a NURB).
//! - **Tolerances.** `sm_SrfSrfIntersection`'s tolerance is an `SmApproxTol3d`
//!   parameter: the double converts on entry ([`approx_tol3d`]); `DropCurve`'s too.
//!   Face tolerances passed to `DropCurve` / `LiftCurve` convert the same way.
//!   Arc-length walks on edge curves explicitly carry the live edge's zone
//!   tolerance into their length caches, independently of integration accuracy.
//!   A reversed copy has no owner and retains the ordinary system tolerance.
//! - **Face surfaces.** `CalcRailRailInterpolation` drops onto and lifts from
//!   `pFace->GetSurface()`. The port evaluates a copy that keeps the surface's owner and
//!   face tolerance (`clone_for_evaluation`, not the copy constructor), through
//!   `BrepFaceServices` with the face's handle, so the surface cache is the face's
//!   trimmed one made on `target`, as `smsurf_GetSurfaceCache` finds it through
//!   `GetFace()`. The drop and the re-drop share one services object, so the cache the
//!   first one makes is the one the other uses; the lifts read the surface's own
//!   continuities and make no cache (upstream's `LiftCurve` reads the cache's arrays
//!   through `smsurf_GetSurfaceCache`). Upstream keeps that cache in
//!   the surface's slot (`GetCacheObj`; `SM_USE_GLOBAL_CACHE` is off), even when it is
//!   the plain cache `smsurf_GetSurfaceCache` falls back to after a failed trimmed
//!   build: `CacheMakeOrValidate(SM_OC_TRIMSRF, ..)` returns it as it is, and remakes
//!   only the cache of a face marked modified while B-rep editing is off. Nothing
//!   changes `target` between these calls. The lift of the concave `NxN` cubic
//!   interpolant runs after `sm_CreateCubicRailRailInterpolant`, which may change
//!   `target` (its `ComputeUVPoint` can make UV trim curves, and `RailRailIntersect`
//!   runs on it). Upstream's lift reuses the slot's cache there unless the face was
//!   marked modified; the port's makes none. The difftest does not reach that lift (the
//!   shim's corner is `SM_FCR_UNKNOWN`). The copy keeps the
//!   face tolerance it had when copied: a cache build whose `CreateUVTrimCurves` raises
//!   the face's tolerance (even on failure) leaves later calls reading the old value
//!   through the copy, where `pSurf` reads `GetFace()->GetTolerance()` live
//!   (`calc_blending_rail` has the same limit; no case shows it).
//! - **Statuses.** Upstream ignores the status of `IntersectWithPlane`,
//!   `sm_TwoPntsIntersection`, `GetRailIndexOfSideEU` and `SetMinMax` here; so does the
//!   port, except that [`SolidError::Unported`] always propagates. An intersector that
//!   fails part-way may have appended curves upstream; the Rust intersectors return
//!   nothing on failure. `FindParameterAtArcLength`'s `SM_ERR_NOT_CONVERGING` is an
//!   error where upstream `SER`s it.
//! - **Failures (#15034, TE-B-02 #19810).** No check in this file decides a refusal (the
//!   rail/edge-use miss at a corner that is not a blending corner is the vertex's
//!   `NoIntRailEu` status, which the executive reads, not a failure). Each failure keeps
//!   upstream's status and is built where it happens (its origin is that file and line):
//!   a solve that stopped is a not-converged cause with what it knows
//!   ([`BlendFailure::ArcLengthNotConverged`], [`BlendFailure::RailCrossingNotConverged`],
//!   [`BlendFailure::JoinSectionNotConverged`]); an empty search is a not-found cause
//!   ([`BlendFailure::SrfSrfNoCurveThroughEnds`], [`BlendFailure::RailEndMissesSideEdge`]);
//!   what the kernel does not build is an unsupported cause naming it (a curve or surface
//!   kind, a seam-crossing curve with no UV curve, a side edge chain past its bound, a
//!   set-back point with several feet, a Join whose blends roll off its section); a
//!   heading no curve follows is an empty search ([`BlendFailure::SrfSrfHeadingNotFollowed`],
//!   the heading is the kernel's own); an edge without its curve or a face without its
//!   surface ([`BlendFailure::EdgeWithoutCurve`], [`BlendFailure::FaceHasNoSurface`]) and a
//!   split face recorded without its faces are the caller's input. So is every link of
//!   the fillet structures the routines are given, which a caller can build with the
//!   public API (`FilletBrep::new`, `insert_fillet_vertex`, `set_fillet_corner`,
//!   `add_geom`, a caller's solvers and corners): a vertex without its corner
//!   ([`BlendFailure::FilletVertexWithoutCorner`]) and any other link that is not there or
//!   not as its kind needs ([`BlendFailure::FilletSetUpInvalid`], naming the link;
//!   `SM_ERR_NULL_POINTER` for a `NER`, else `SM_ERR`). The rest are reviewed defects
//!   ([`BlendFailure::Defect`]) whose reasons are the `const`s at the end of the file, each
//!   about state the kernel itself just built or computed: an evaluation without the
//!   derivatives it was asked for, an index or element that the code before it guarantees,
//!   a curve the kernel built of a kind it always builds, and a drop or closest point over a
//!   bounded domain, which has a minimum, finding none.
//! - **Fillet corners.** A vertex's or edge's `SmFilletCorner*` is a [`FilletCornerId`]
//!   that the caller's [`CornerLookup`] resolves to the [`FilletCorner`] (unit
//!   `blend.fillet_corner_p1`) whose filleted vertex, set-back distance, flags, fillet
//!   edges, type and `TestRailRailInterpolationCurve` the calculators read.
//! - **Solver virtuals.** The `solvers` table holds base [`FilletSolver`]s, so
//!   `RailRailIntersect` and the virtual `PointOnPlaneSolve` run with the base
//!   `SmFilletSolver` virtuals (`impl FilletSolverOps for FilletSolver`), as for the
//!   base `SmFilletSolver` the difftest shims build; the virtuals' changes to the
//!   solver (offsets, surface extensions) stay in the table. When both solvers of
//!   `RailRailIntersect` / `sm_CreateCubicRailRailInterpolant` are the same table entry
//!   (one object upstream, which Rust cannot lend twice) the second runs on a copy and
//!   its changes are dropped (finding "`blend.fillet_solver_p2`: back-edges
//!   into the solver from `blend.fillet_geom`").
//! - **Unported callees.** `SmTemporaryRadiusChange` (`blend.fillet_executive_p2`)
//!   for a solver (its set-up is a no-op for a `NULL` solver). Each stub replaces only
//!   its call; the code behind it is ported.
//! - **Record writes.** `SetPoint` on a fillet vertex and `SetCurve` on a fillet edge
//!   apply the `SM_NO_CHANGE_GEOMETRY` resets directly (as `_p1` and `_p4` do: the
//!   pseudo B-rep has no notification environment); `SetOwner` of the new curve is
//!   implied by the edge holding it.
//! - **Arguments.** Out-params become return values; `iDebugLevel` and debug drawing
//!   are dropped. One input-driven recursion: `calc_rail_int_edgeuse_with_solvers`
//!   continues a missed rail end on the next side edge across a seam's vertex (the fork's
//!   63c7962) by calling itself, at most `SIDE_EDGE_CHAIN_STEPS` (64) deep, then `SM_ERR`
//!   (the fork has no bound; a chain of seam vertices is a few edges long).
//! - **Eased corners (the fork's, tangency-labs/smlib `e74bbd3`, #1376).** At a corner
//!   with an ease (`FilletCorner::ease_dist > 0`, never by default)
//!   `calc_rail_rail_interpolation` takes at least two derivatives and the G2/G3 fairing
//!   branch (`g2_rail_rail_curve`, private) that upstream's `TRUE` condition leaves
//!   unreachable, with the fork's changes to it. A rail running backwards negates only
//!   its odd derivatives (upstream negates all); only the first is read without an ease,
//!   so the pinned results are unchanged.

use crate::math::det;
use std::borrow::Cow;

use super::p1::SplitHints;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_custom_solver::ConstantRadiusAssistedFs;
use crate::blend::fillet_solver::edge_section::edge_section;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSolverOps, FilletSolverType, FilletSurfaceGeneratorType, SeamDomain,
};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p3::PointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, FilletSetUp, SolverFailure};
use crate::error::{ignored, EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p1::line_line_closest_point;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::{approx_tol3d, zone_tol3d, ANG_TOL_RAD};
use crate::geom::vector2d::Point2;
use crate::intersect::surface_drop_lib::p3::DropSolveContext;
use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::p2::ControlPointForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::query::brep::BrepFaceServices;
use crate::query::curve_surface_gap::trim_same_parameter_gap_bound_within;
use crate::surface::extend::{Continuity, SideExtension};
use crate::surface::normal_cone::{crossing_line_in_ball, CrossingLine};
use crate::surface::plane::p2::stop_on_warning;
use crate::surface::plane::Plane;
use crate::surface::procedural_blend::NetScope;
use crate::surface::side::BoxSide;
use crate::surface::surface::p1::SurfaceSolveContext;
use crate::surface::surface::p11::extract_iso_curve;
use crate::surface::surface::p2::SurfaceIntersection;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_point_solve::p2::with_out_of_bounds_enabled_in_place;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edgeuse::p1::{self as eu1, primary_edgeuse};
use crate::topology::edgeuse::p3::{
    evaluate_binormal, get_or_create_uv_trim_curve, BinormalOptions,
};
use crate::topology::face::p2 as face2;
use crate::topology::vertex;
use crate::topology::vertexuse as vertexuse_unit;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, ObjectHandle, VertexId, VertexuseId};

use super::p1::{
    adjust_uv_on_seam, create_cubic_rail_rail_interpolant, evaluate_mate,
    interpolate_endpts_and_tangents, two_pnts_intersection, CornerLookup, FilStatus, FilletBrep,
    FilletCornerId, FilletCornerType, FilletEdgeType, FilletGeomId, FilletSolverId,
    FilletVertexType, SurfaceHandle,
};
use super::p4::{set_edge_curve, set_vertex_point};
use super::surface_plane_curve::{ends_on_both, surface_plane_curve};

const OP_SRF_SRF: &str = "blend::fillet_geom::p2::srf_srf_intersection";
const OP_RAIL_RAIL: &str = "blend::fillet_geom::p2::FilletBrep::calc_rail_int_rail";
const OP_RAIL_EU: &str = "blend::fillet_geom::p2::FilletBrep::calc_rail_int_edgeuse";
const OP_CROSS: &str = "blend::fillet_geom::p2::FilletBrep::calc_vert_on_cross_section";
const OP_SETBACK: &str = "blend::fillet_geom::p2::FilletBrep::calc_set_back_vert";
const OP_JOIN: &str = "blend::fillet_geom::p2::FilletBrep::calc_join_section";
const OP_INTERP: &str = "blend::fillet_geom::p2::FilletBrep::calc_rail_rail_interpolation";
const OP_SPLIT: &str = "blend::fillet_geom::p2::FilletBrep::update_edge_split_face";
const OP_DESTROY: &str = "blend::fillet_geom::p2::FilletBrep::destroy_geom";

/// The "nothing found" index of `sm_SrfSrfIntersection`'s curve selection.
const NO_CURVE: usize = 9999;

/// `SrfIndex` of a rail index (`0` or `1`; anything else is out of bounds upstream).
fn srf(i: usize, op: &'static str) -> Result<SrfIndex> {
    match i {
        0 => Ok(SrfIndex::First),
        1 => Ok(SrfIndex::Second),
        _ => Err(SolidError::invalid_input(op, "rail index past 1")),
    }
}

/// `SrfIndex` of `1 - i` for a rail index `i` (`0` or `1`).
fn other_srf(i: usize, op: &'static str) -> Result<SrfIndex> {
    match i {
        0 => Ok(SrfIndex::Second),
        1 => Ok(SrfIndex::First),
        _ => Err(SolidError::invalid_input(op, "rail index past 1")),
    }
}

/// `SM_RAD2DEG`.
fn rad2deg(rad: f64) -> f64 {
    rad * (180.0 / PI)
}

/// A co-ported `ConstantRadiusAssistedFs` view of a base [`FilletSolver`], for the
/// `blend.fillet_geom_p1` helpers that take one (they read only base members).
fn as_assisted(fs: &FilletSolver) -> ConstantRadiusAssistedFs {
    ConstantRadiusAssistedFs {
        solver: fs.clone(),
        fillet_radii: [0.0; 2],
        plain: false,
    }
}

/// `solvers[i]` for an index from [`solver_index`], for writing (the virtuals change the
/// solver: offsets, surface extensions).
fn solver_at_mut<'s>(
    solvers: &'s mut [FilletSolver],
    i: usize,
    op: &'static str,
) -> Result<&'s mut FilletSolver> {
    solvers
        .get_mut(i)
        .ok_or_else(|| SolidError::invalid_input(op, "fillet solver id not in the solver table"))
}

/// Runs `f` on solvers `i` and `j` of the table, the two `SmFilletSolver*` upstream
/// passes (`this` and `pOtherFillet`). When both are the same table entry (one object
/// upstream, which Rust cannot borrow twice) the second runs on a copy of it: its changes
/// are dropped (finding "`blend.fillet_solver_p2`: back-edges into the
/// solver from `blend.fillet_geom`").
fn with_solver_pair<R>(
    solvers: &mut [FilletSolver],
    i: usize,
    j: usize,
    op: &'static str,
    f: impl FnOnce(&mut FilletSolver, &mut FilletSolver) -> Result<R>,
) -> Result<R> {
    if i == j {
        let mut copy = solver_at(solvers, j, op)?.clone();
        return f(solver_at_mut(solvers, i, op)?, &mut copy);
    }
    let missing = || SolidError::invalid_input(op, "fillet solver id not in the solver table");
    let (lo, hi) = if i < j { (i, j) } else { (j, i) };
    let (head, tail) = solvers.split_at_mut(hi);
    let a = head.get_mut(lo).ok_or_else(missing)?;
    let b = tail.first_mut().ok_or_else(missing)?;
    if i < j {
        f(a, b)
    } else {
        f(b, a)
    }
}

/// The index of solver `id` in the caller's table (index `id.0`).
fn solver_index(solvers: &[FilletSolver], id: FilletSolverId, op: &'static str) -> Result<usize> {
    usize::try_from(id.0)
        .ok()
        .filter(|&i| i < solvers.len())
        .ok_or_else(|| SolidError::invalid_input(op, "fillet solver id not in the solver table"))
}

/// `solvers[i]` for an index from [`solver_index`].
fn solver_at<'s>(
    solvers: &'s [FilletSolver],
    i: usize,
    op: &'static str,
) -> Result<&'s FilletSolver> {
    solvers
        .get(i)
        .ok_or_else(|| SolidError::invalid_input(op, "fillet solver id not in the solver table"))
}

// Preserve real solver ids when a caller owns one solver rather than an indexed
// executive table. Missing adjacent solvers are resolver errors, never defaults.
/// The solvers `SmFilletVertex::CalcRailIntRail` reaches through its two geometries:
/// the caller's indexed table, or the live session's retained concrete solvers.
enum RailRailSolvers<'a> {
    Indexed(&'a mut [FilletSolver]),
    Live(Vec<(FilletSolverId, &'a mut dyn FilletSolverOps)>),
}

impl RailRailSolvers<'_> {
    /// The position of solver `id` (table index or live entry).
    fn index(&self, id: FilletSolverId, op: &'static str) -> Result<usize> {
        match self {
            Self::Indexed(solvers) => solver_index(solvers, id, op),
            Self::Live(solvers) => solvers
                .iter()
                .position(|(key, _)| *key == id)
                .ok_or_else(|| SolidError::invalid_input(op, "unresolved fillet solver")),
        }
    }

    fn at(&self, i: usize, op: &'static str) -> Result<&FilletSolver> {
        match self {
            Self::Indexed(solvers) => solver_at(solvers, i, op),
            Self::Live(solvers) => solvers
                .get(i)
                .map(|(_, ops)| ops.solver())
                .ok_or_else(|| SolidError::invalid_input(op, "unresolved fillet solver")),
        }
    }

    /// Whether solver `i`'s offset equations are affine over the whole parameter plane
    /// (`planar_constant_offsets`): the rails' crossing of two such solvers is solved
    /// without search bounds.
    fn planar(&self, i: usize, op: &'static str) -> Result<bool> {
        let unresolved = || SolidError::invalid_input(op, "unresolved fillet solver");
        let ops: &dyn FilletSolverOps = match self {
            Self::Indexed(solvers) => solvers.get(i).ok_or_else(unresolved)?,
            Self::Live(solvers) => &*solvers.get(i).ok_or_else(unresolved)?.1,
        };
        crate::blend::fillet_solver::p2::planar_constant_offsets(ops)
    }

    fn at_mut(&mut self, i: usize, op: &'static str) -> Result<&mut FilletSolver> {
        let unresolved = || SolidError::invalid_input(op, "unresolved fillet solver");
        match self {
            Self::Indexed(solvers) => solvers.get_mut(i).ok_or_else(unresolved),
            Self::Live(solvers) => solvers
                .get_mut(i)
                .map(|(_, ops)| ops.solver_mut())
                .ok_or_else(unresolved),
        }
    }

    /// Whether solver `i` rolls a round of one chord length (a constant-distance solver that
    /// holds no chamfer's setbacks), whose radius is an unknown of its solves.
    fn holds_a_chord(&self, i: usize) -> Result<bool> {
        match self {
            Self::Indexed(_) => Ok(false),
            Self::Live(solvers) => match solvers.get(i) {
                Some((_, ops)) => Ok(ops.solver_type()? == FilletSolverType::ConstDist
                    && ops.solver().station_setbacks().is_none()),
                None => Ok(false),
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rail_rail_intersect(
        &mut self,
        k: &Kernel,
        target: &mut Brep,
        i: usize,
        uv_guess: Point2,
        rail_index1: usize,
        j: usize,
        rail_index2: usize,
        tsect1: &mut TsectPnt,
        tsect2: &mut TsectPnt,
        hold_end_radii: bool,
        op: &'static str,
    ) -> Result<bool> {
        match self {
            Self::Indexed(solvers) => rail_rail_intersect(
                k,
                target,
                solvers,
                i,
                uv_guess,
                rail_index1,
                j,
                rail_index2,
                tsect1,
                tsect2,
                hold_end_radii,
                op,
            ),
            Self::Live(solvers) => {
                let missing = || SolidError::invalid_input(op, "unresolved fillet solver pair");
                if i == j {
                    return Err(missing());
                }
                let (lo, hi) = if i < j { (i, j) } else { (j, i) };
                let (head, tail) = solvers.split_at_mut(hi);
                let a = &mut *head.get_mut(lo).ok_or_else(missing)?.1;
                let b = &mut *tail.first_mut().ok_or_else(missing)?.1;
                let (s1, s2) = if i < j { (a, b) } else { (b, a) };
                FilletSolver::rail_rail_intersect(
                    s1,
                    s2,
                    k,
                    Some(target),
                    uv_guess,
                    rail_index1,
                    rail_index2,
                    tsect1,
                    tsect2,
                    hold_end_radii,
                )
            }
        }
    }
}

/// The solvers `SmFilletEdge::CalcRailRailInterpolation` reaches: the caller's
/// indexed table, or a live session's retained solvers.
enum InterpolationSolvers<'a> {
    Indexed(&'a mut [FilletSolver]),
    Context(&'a mut dyn super::p5::FilletEdgeContext),
}

impl InterpolationSolvers<'_> {
    fn solver(&self, id: FilletSolverId, op: &'static str) -> Result<&FilletSolver> {
        match self {
            Self::Indexed(solvers) => solver_at(solvers, solver_index(solvers, id, op)?, op),
            Self::Context(context) => context.solver(id),
        }
    }

    fn cubic<R>(
        &mut self,
        id1: FilletSolverId,
        id2: FilletSolverId,
        op: &'static str,
        f: impl FnOnce(&mut dyn FilletSolverOps, &mut dyn FilletSolverOps) -> Result<R>,
    ) -> Result<R> {
        match self {
            Self::Indexed(solvers) => {
                let i = solver_index(solvers, id1, op)?;
                let j = solver_index(solvers, id2, op)?;
                with_solver_pair(solvers, i, j, op, |a, b| f(a, b))
            }
            Self::Context(context) => {
                let (a, b) = context.solver_pair_ops_mut(id1, id2)?;
                f(a, b)
            }
        }
    }
}

enum RailSolvers<'a> {
    Indexed(&'a mut [FilletSolver]),
    Live(FilletSolverId, &'a mut dyn FilletSolverOps),
    LiveSet(Vec<(FilletSolverId, &'a mut dyn FilletSolverOps)>),
}

impl RailSolvers<'_> {
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        match self {
            Self::Indexed(solvers) => {
                solver_at(solvers, solver_index(solvers, id, OP_RAIL_EU)?, OP_RAIL_EU)
            }
            Self::Live(key, solver) if *key == id => Ok(solver.solver()),
            Self::LiveSet(solvers) => solvers
                .iter()
                .find(|(key, _)| *key == id)
                .map(|(_, solver)| solver.solver())
                .ok_or_else(|| {
                    SolidError::invalid_input(OP_RAIL_EU, "unresolved adjacent fillet solver")
                }),
            Self::Live(..) => Err(SolidError::invalid_input(
                OP_RAIL_EU,
                "unresolved adjacent fillet solver",
            )),
        }
    }

    fn solver_mut(&mut self, id: FilletSolverId) -> Result<&mut FilletSolver> {
        Ok(self.solver_ops_mut(id)?.solver_mut())
    }

    fn solver_ops_mut(&mut self, id: FilletSolverId) -> Result<&mut (dyn FilletSolverOps + '_)> {
        match self {
            Self::Indexed(solvers) => {
                let index = solver_index(solvers, id, OP_RAIL_EU)?;
                let solver = solvers.get_mut(index).ok_or_else(|| {
                    SolidError::invalid_input(
                        OP_RAIL_EU,
                        "fillet solver id not in the solver table",
                    )
                })?;
                Ok(solver)
            }
            Self::Live(key, solver) if *key == id => Ok(&mut **solver),
            Self::LiveSet(solvers) => solvers
                .iter_mut()
                .find(|(key, _)| *key == id)
                .map(|(_, solver)| -> &mut dyn FilletSolverOps { &mut **solver })
                .ok_or_else(|| {
                    SolidError::invalid_input(OP_RAIL_EU, "unresolved adjacent fillet solver")
                }),
            Self::Live(..) => Err(SolidError::invalid_input(
                OP_RAIL_EU,
                "unresolved adjacent fillet solver",
            )),
        }
    }

    fn variable_radius_mut(
        &mut self,
        id: FilletSolverId,
    ) -> Result<Option<&mut crate::blend::fillet_standard_solver::p1::VariableRadiusFs>> {
        Ok(self.solver_ops_mut(id)?.variable_radius_mut())
    }

    fn geom_solver(fb: &FilletBrep, g: FilletGeomId) -> Result<FilletSolverId> {
        fb.geom(g)?.fillet_solver().ok_or_else(|| {
            SolidError::blend_solver(
                OP_RAIL_EU,
                SolverFailure::FilletGeomWithoutSolver { fillet_geom: g },
            )
        })
    }

    fn offset_surface<'a>(
        &'a self,
        fb: &'a FilletBrep,
        g: FilletGeomId,
        i: usize,
    ) -> Result<Option<&'a crate::surface::offset_surface::OffsetSurface>> {
        let geom = fb.geom(g)?;
        let own = geom
            .off_surfs
            .get(i)
            .ok_or_else(|| SolidError::invalid_input(OP_RAIL_EU, "rail index past 1"))?;
        if let Some(surface) = own {
            return Ok(Some(&surface.surface));
        }
        Ok(self
            .solver(Self::geom_solver(fb, g)?)?
            .surface(i)?
            .map(|slot| &slot.surface.surface))
    }
}

/// `SmFilletSolver::GetEdgeuse(i)`, dereferenced (`NULL` is
/// [`SolverFailure::SolverEdgeUseMissing`] at the caller's line: `SM_ERR_NULL_POINTER`).
#[track_caller]
fn solver_edgeuse(fs: &FilletSolver, i: usize, op: &'static str) -> Result<EdgeuseId> {
    match fs.edgeuse(i)? {
        Some(eu) => Ok(eu),
        None => Err(SolidError::blend_solver(
            op,
            SolverFailure::SolverEdgeUseMissing { index: i },
        )),
    }
}

/// `SmFilletSolver::GetSurface(i)`, dereferenced (`NULL` is a [`missing_set_up`] at the
/// caller's line).
#[track_caller]
fn solver_surface<'s>(
    fs: &'s FilletSolver,
    i: usize,
    op: &'static str,
) -> Result<&'s crate::surface::offset_surface::OffsetSurface> {
    match fs.surface(i)? {
        Some(slot) => Ok(&slot.surface.surface),
        None => Err(missing_set_up(op, FilletSetUp::SolverOffsetSurface)),
    }
}

/// A step of the routine `op` that cannot fail unless the kernel broke its own contract: a
/// reviewed [`BlendFailure::Defect`] whose `why` says why (the reasons are the `const`s at
/// the end of this file), keeping upstream's `SM_ERR`; its origin is the call's file and line
/// (guide section 6, rules 2 and 4).
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// An edge of the caller's body without its curve: [`BlendFailure::EdgeWithoutCurve`] at the
/// edge, keeping upstream's `SM_ERR_NULL_POINTER` (the body is the caller's, and the
/// executive's check covers only the edges of a smooth sequence).
#[track_caller]
fn edge_without_curve(op: &'static str, e: EdgeId) -> SolidError {
    edge_without_curve_status(op, e, SM_ERR_NULL_POINTER)
}

/// [`edge_without_curve`] where the site's upstream status is `status`.
#[track_caller]
fn edge_without_curve_status(op: &'static str, e: EdgeId, status: i32) -> SolidError {
    Failure::new(op, BlendFailure::EdgeWithoutCurve)
        .with_status(status)
        .at(EntityRef::Edge(e))
        .into_error()
}

/// A face of the caller's body without its surface: [`BlendFailure::FaceHasNoSurface`] at the
/// face, keeping upstream's `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn face_without_surface(op: &'static str, f: FaceId) -> SolidError {
    Failure::new(op, BlendFailure::FaceHasNoSurface)
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Face(f))
        .into_error()
}

/// `NER(p)`: an object the kernel built or linked that is not there. A reviewed
/// [`BlendFailure::Defect`] whose `why` names the link, keeping upstream's
/// `SM_ERR_NULL_POINTER`; its origin is the call's file and line (guide section 6, rule 2).
#[track_caller]
fn broken_link(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// `NER(p)` of a link of the fillet structures the routine is given (the fillet body, its
/// corners and solvers, which a caller can build with the public API and leave without it):
/// [`BlendFailure::FilletSetUpInvalid`] naming the link, keeping upstream's
/// `SM_ERR_NULL_POINTER` (guide section 6, rule 12).
#[track_caller]
fn missing_set_up(op: &'static str, part: FilletSetUp) -> SolidError {
    Failure::new(op, BlendFailure::FilletSetUpInvalid(part))
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The edge use `eu` of the target body has no edge (`NER` of `GetEdge()`):
/// [`BlendFailure::EdgeUseWithoutEdge`] at the edge use, status `SM_ERR_NULL_POINTER`.
#[track_caller]
fn edge_use_without_edge(op: &'static str, eu: EdgeuseId) -> SolidError {
    SolidError::blend_at(op, BlendFailure::EdgeUseWithoutEdge, EntityRef::Edgeuse(eu))
}

/// [`missing_set_up`] where upstream returns `SM_ERR`: a set-up the routine is given that
/// is not as its kind needs (a vertex without the geometries its kind joins, an edge
/// outside its corner, ...).
#[track_caller]
fn invalid_set_up(op: &'static str, part: FilletSetUp) -> SolidError {
    Failure::new(op, BlendFailure::FilletSetUpInvalid(part))
        .with_status(SM_ERR)
        .into_error()
}

/// The fillet vertex a vertex calculator runs on has no fillet corner (`NER` of
/// `GetFilletCorner()`): [`BlendFailure::FilletVertexWithoutCorner`], keeping upstream's
/// `SM_ERR_NULL_POINTER`. The calculators are public, and a caller's fillet vertex need not
/// have a corner.
#[track_caller]
fn no_corner(op: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::FilletVertexWithoutCorner)
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Not upstream (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): the face beyond
/// that rail `rail` of geometry `g`'s solver rolls on, where it rolls over a smooth far edge of
/// its face (its section's parameters there are on that face's surface), else `None`.
fn rolled_face_of(
    fb: &FilletBrep,
    solvers: &RailSolvers<'_>,
    g: FilletGeomId,
    rail: usize,
) -> Result<Option<FaceId>> {
    let solver = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
    Ok(solver.rolled_faces.get(rail).copied().flatten())
}

/// The point of a mate vertex at `uv`, the parameters of rail `rail`'s side of geometry `g`'s
/// section: on the surface of `face`, the mate's classification face, or of the face beyond
/// where the rail rolls over a smooth far edge ([`rolled_face_of`]). Where the rail rolled onto
/// a sharp edge, its section's parameters are on its support, the edge's pipe, not on the face
/// beyond (tangency-labs/solidcore#3683: evaluated on that face, a step's turned cylinder put
/// the mate on its wall by its seam): the point is the support's at `uv`, read past its domain
/// as the rail end's own point is.
///
/// # Errors
/// [`missing_set_up`] without the rail's offset surface; those of the evaluations.
#[allow(clippy::too_many_arguments)]
fn mate_point(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    target: &Brep,
    g: FilletGeomId,
    rail: usize,
    face: FaceId,
    uv: Point2,
) -> Result<Point3> {
    let solver = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
    if solver.rolled_edges.get(rail).is_some_and(Option::is_some) {
        let base = solvers
            .offset_surface(fb, g, rail)?
            .ok_or_else(|| missing_set_up(OP_RAIL_EU, FilletSetUp::RailOffsetSurface))?
            .base_surface();
        return with_out_of_bounds_enabled_in_place(base, || base.evaluate_point(k, uv));
    }
    let face = rolled_face_of(fb, solvers, g, rail)?.unwrap_or(face);
    evaluate_mate(k, target, face, uv)
}

/// Whether geometry `g`'s rail on the far side from the side edge use `side_eu` (its mate's
/// side at a Join) rolled over a smooth far edge of its face, the whole length, and its rail on
/// `side_eu`'s face did not (`FilletSolver::rolled_faces`, not upstream). `false` where `g` has
/// no rail on `side_eu`'s face.
fn rolls_only_at_mate(
    fb: &FilletBrep,
    solvers: &RailSolvers<'_>,
    g: FilletGeomId,
    side_eu: EdgeuseId,
    target: &Brep,
) -> Result<bool> {
    let Some(rail) =
        ignored(fb.rail_index_of_side_eu_resolved(g, side_eu, target, &|id| solvers.solver(id)))?
    else {
        return Ok(false);
    };
    let other = other_srf(rail, OP_RAIL_EU)?.index();
    Ok(rolled_face_of(fb, solvers, g, rail)?.is_none()
        && rolled_face_of(fb, solvers, g, other)?.is_some())
}

/// Whether either rail of geometry `g`'s solver rolled over a smooth far edge of its face, the
/// whole length (`FilletSolver::rolled_faces`, not upstream).
fn rolls_anywhere(fb: &FilletBrep, solvers: &RailSolvers<'_>, g: FilletGeomId) -> Result<bool> {
    let solver = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
    Ok(solver.rolled_faces.iter().any(Option::is_some))
}

/// Not upstream: the start of geometry `g`'s solve at vertex `v` taken from the ball of `other`,
/// the other blend at the same Join vertex, where `start` (`g`'s rail end there) is no ball of
/// `g`'s own offsets and `other`'s is one of both blends'. A rollover partway along `g`'s rail
/// replaces one of its offsets (`FilletGeomType::TangentRollover`) and keeps the rail end's
/// parameters, which name a point of the replaced offset, not of its new one; at a Join the
/// two blends share one section, so the other blend's ball centre, dropped on each of `g`'s
/// offsets' surfaces, gives parameters on both. `None` where `start` is a ball of `g`'s offsets
/// already (each offset's point at its parameters the same, within `tol`), where `other` has no
/// such ball at `v`, or where its centre is not on both of `g`'s offsets: nothing is changed.
///
/// # Errors
/// Those of the lookups, evaluations and drops.
#[allow(clippy::too_many_arguments)] // the vertex, the two geometries, their solvers and tolerances
fn seed_from_joined_ball(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    v: VertexId,
    g: FilletGeomId,
    other: FilletGeomId,
    start: &TsectPnt,
    tol: f64,
) -> Result<Option<TsectPnt>> {
    let centre_of = |geom: FilletGeomId, tsect: &TsectPnt| -> Result<Option<Point3>> {
        let mut points = [Point3::default(); 2];
        for (j, slot) in points.iter_mut().enumerate() {
            let Some(offset) = solvers.offset_surface(fb, geom, j)? else {
                return Ok(None);
            };
            *slot = offset.evaluate_point(k, tsect.uv_pos(srf(j, OP_RAIL_EU)?))?;
        }
        let [a, b] = points;
        Ok((a.distance(b) <= tol).then(|| a + (b - a) * 0.5))
    };
    if centre_of(g, start)?.is_some() {
        return Ok(None);
    }
    let Some(vu) = fb.vu_at_rail_end(v, Some(other), None, None)? else {
        return Ok(None);
    };
    let Some(centre) = centre_of(other, fb.fillet_vertexuse(vu)?.tsect_pnt())? else {
        return Ok(None);
    };
    let mut seeded = start.clone();
    for j in 0..2 {
        let Some(offset) = solvers.offset_surface(fb, g, j)? else {
            return Ok(None);
        };
        let base = offset.base_surface();
        let domain = base.natural_uv_domain_with_nurb(k)?;
        let dropped =
            base.drop_point::<NoObject>(k, centre, &domain, &DropPointOptions::default())?;
        if !dropped.success
            || offset
                .evaluate_point(k, dropped.result_uv)?
                .distance(centre)
                > tol
        {
            return Ok(None);
        }
        *seeded.uv_pos_mut(srf(j, OP_RAIL_EU)?) = dropped.result_uv;
    }
    Ok(Some(seeded))
}

/// Not upstream: the side edge's parameter where the ball `seeded` (on geometry `g`'s offsets,
/// [`seed_from_joined_ball`]) touches rail `rail_index`'s face, where that contact lies on the
/// side edge of `side_eu` within `tol`. `None` where it lies off the edge.
///
/// # Errors
/// Those of the lookups, evaluations and the point solve.
#[allow(clippy::too_many_arguments)] // the geometry, its rail, the side edge and the ball
fn joined_ball_on_side_edge(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    target: &Brep,
    g: FilletGeomId,
    rail_index: usize,
    side_eu: EdgeuseId,
    seeded: &TsectPnt,
    tol: f64,
) -> Result<Option<f64>> {
    let Some(offset) = solvers.offset_surface(fb, g, rail_index)? else {
        return Ok(None);
    };
    let contact = offset
        .base_surface()
        .evaluate_point(k, seeded.uv_pos(srf(rail_index, OP_RAIL_EU)?))?;
    let Some(side_edge) = eu1::edge(target, side_eu)? else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, side_edge)? else {
        return Ok(None);
    };
    foot_within(k, curve, &edge::interval(target, side_edge)?, contact, tol)
}

/// Not upstream: the parameter of `p`'s foot on `curve` over `ivl`, where the foot lies within
/// `tol` of `p` ([`joined_ball_on_side_edge`]'s test that the shared ball touches the side
/// edge). `None` where the foot is farther, or the solve finds no single foot.
///
/// # Errors
/// Those of the point solve and the evaluation.
fn foot_within(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    p: Point3,
    tol: f64,
) -> Result<Option<f64>> {
    let sols = curve.global_point_solve(
        k,
        ivl,
        SolverOperation::Minimize,
        p,
        tol,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<ObjectHandle>::default(),
    )?;
    let [sol] = sols.as_slice() else {
        return Ok(None);
    };
    let t = sol.start.param(0)?;
    Ok((curve.evaluate_point(k, t)?.distance(p) <= tol).then_some(t))
}

/// Not upstream: the tolerance [`joined_rollover_end`] accepts a Join's shared ball at, the one
/// the ordinary search accepts its rail end at (`FilletSolver::rail_edgeuse_intersect`): the
/// solver's approximation tolerance and the side edge's.
fn joined_end_tolerance(approx_tol_3d: f64, side_edge_tol: f64) -> f64 {
    approx_tol_3d + side_edge_tol
}

/// Not upstream: the end at vertex `v` of rail `rail_index` of `g`, a piece of a rollover
/// partway along (`FilletGeomType::TangentRollover`: its offset on one side replaced), where
/// `v` is a Join's section end on side edge use `side_eu` and `joined` its two blends. The piece
/// ends on the blends' shared ball, which neither its rail end's parameters (on the replaced
/// offset) nor its rollover guesses (its first rail crossing, the rollover's, which can lie far
/// along it) start the search from. Where the other blend's ball at `v` is one of the piece's
/// offsets and its contact on the piece's rail lies on the side edge
/// ([`seed_from_joined_ball`], [`joined_ball_on_side_edge`]), both within the tolerance the
/// ordinary search accepts its end at (the solver's approximation tolerance and the side
/// edge's), `tsect` becomes that ball and the side edge's parameter there is returned. `None`
/// otherwise: `tsect` is left as it is and the search runs as before.
///
/// # Errors
/// Those of the lookups, evaluations, drops and the point solve.
#[allow(clippy::too_many_arguments)] // the vertex, the Join, the piece, its rail and its end
fn joined_rollover_end(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    target: &Brep,
    v: VertexId,
    joined: (Option<FilletGeomId>, Option<FilletGeomId>),
    g: FilletGeomId,
    rail_index: usize,
    side_eu: EdgeuseId,
    tsect: &mut TsectPnt,
) -> Result<Option<f64>> {
    let (Some(a), Some(b)) = joined else {
        return Ok(None);
    };
    let other = if a == g { b } else { a };
    if other == g || fb.geom(g)?.fillet_geom_type() != super::p1::FilletGeomType::TangentRollover {
        return Ok(None);
    }
    // the tolerance the ordinary search accepts its rail end at
    // (`FilletSolver::rail_edgeuse_intersect`): the solver's and the side edge's
    let fs = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
    let Some(side_edge) = eu1::edge(target, side_eu)? else {
        return Ok(None);
    };
    let tol = joined_end_tolerance(fs.approx_tol_3d, edge::tolerance(target, side_edge)?);
    let Some(seeded) = seed_from_joined_ball(fb, k, solvers, v, g, other, tsect, tol)? else {
        return Ok(None);
    };
    let Some(t) =
        joined_ball_on_side_edge(fb, k, solvers, target, g, rail_index, side_eu, &seeded, tol)?
    else {
        return Ok(None);
    };
    *tsect = seeded;
    tsect.curve_parameter = t;
    if matches!(
        tsect.point_type,
        IntersectionPointType::Undefined | IntersectionPointType::Unknown
    ) {
        tsect.point_type = IntersectionPointType::Crossing;
    }
    Ok(Some(t))
}

/// Not upstream: whether geometry `g`'s rail on the far side from side edge use `side_eu` (its
/// mate's side at a Join) lies on the face of vertex `v`'s mate: its own face there, or the face
/// it rolled onto the whole length. `None` where `v` has no mate classified on a face or `g` has
/// no rail on `side_eu`'s face.
///
/// # Errors
/// Those of the lookups.
fn mate_on_own_face(
    fb: &FilletBrep,
    solvers: &RailSolvers<'_>,
    target: &Brep,
    v: VertexId,
    g: FilletGeomId,
    side_eu: EdgeuseId,
) -> Result<Option<bool>> {
    let Some(mate) = fb.fillet_vertex(v)?.mate(0) else {
        return Ok(None);
    };
    let Some(mate_face) = as_face(fb.fillet_vertex(mate)?.point_class_object(), OP_RAIL_EU)? else {
        return Ok(None);
    };
    let Some(rail) =
        ignored(fb.rail_index_of_side_eu_resolved(g, side_eu, target, &|id| solvers.solver(id)))?
    else {
        return Ok(None);
    };
    let other = other_srf(rail, OP_RAIL_EU)?.index();
    let face = if let Some(rolled) = rolled_face_of(fb, solvers, g, other)? {
        Some(rolled)
    } else {
        let fs = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
        eu1::face(target, solver_edgeuse(fs, other, OP_RAIL_EU)?)?
    };
    Ok(Some(face == Some(mate_face)))
}

/// `FindParameterAtArcLength` under `SER`: `SM_ERR_NOT_CONVERGING` is an error.
fn arc_length_param(
    k: &Kernel,
    curve: &Curve,
    start: f64,
    length: f64,
    owner_zone_tol_3d: Option<f64>,
    op: &'static str,
) -> Result<f64> {
    let r =
        curve.find_parameter_at_arc_length_with_zone_tol(k, start, length, owner_zone_tol_3d)?;
    if r.converged {
        Ok(r.end_param)
    } else {
        // the cause's status is `r.status()` of an unconverged search, `SM_ERR_NOT_CONVERGING`
        Err(SolidError::blend(
            op,
            BlendFailure::ArcLengthNotConverged {
                start,
                length,
                stopped_at: r.end_param,
            },
        ))
    }
}

/// The G2/G3 branch of `SmFilletEdge::CalcRailRailInterpolation` as the fork runs it at an
/// eased corner (tangency-labs/smlib `e74bbd3`, #1376): each end's odd derivatives turned
/// to run the way the curve does (the start tangent towards where the two tangent lines
/// meet, the end tangent from there), whatever the rails' orientation flags say; the
/// points are the vertices themselves (`start_pnt`, `end_pnt`, not the rail points
/// dropped there); the tangents and higher derivatives faired
/// (`FairBlendCurveDerivatives`, preventing inflection), then the uniform interpolant of
/// degree 3, 5 or 7 for 1, 2 or 3 derivatives.
///
/// # Errors
///
/// `SM_ERR` for fewer than two entries in a derivative list; those of
/// `FairBlendCurveDerivatives` and `CreateInterpolatingCurve`.
fn g2_rail_rail_curve(
    start_pnt: Point3,
    end_pnt: Point3,
    pnt_vec1: &mut [Vec3],
    pnt_vec2: &mut [Vec3],
    num_derivatives: usize,
) -> Result<BSplineCurve> {
    const OP: &str = OP_INTERP;
    let tangent1 = pnt_vec1
        .get(1)
        .copied()
        .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?;
    let tangent2 = pnt_vec2
        .get(1)
        .copied()
        .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?;
    // smgu_LineLineClosestPoint == SM_SUCCESS (any failure skips the turn)
    if let Ok((t1, t2)) = line_line_closest_point(start_pnt, tangent1, end_pnt, tangent2) {
        if t1.abs() > EFF_ZERO && t2.abs() > EFF_ZERO {
            for ii in (1..=num_derivatives).step_by(2) {
                if t1 < 0.0 {
                    if let Some(d) = pnt_vec1.get_mut(ii) {
                        *d = -*d;
                    }
                }
                if t2 > 0.0 {
                    if let Some(d) = pnt_vec2.get_mut(ii) {
                        *d = -*d;
                    }
                }
            }
        }
    }
    // Fair the 3d points & tangents (from the vertices themselves)
    let points = [start_pnt, end_pnt];
    let mut tangents = [
        pnt_vec1
            .get(1)
            .copied()
            .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?,
        pnt_vec2
            .get(1)
            .copied()
            .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?,
    ];
    let mut high_derivs = Vec::new();
    for kk in 2..=num_derivatives {
        high_derivs.push(
            pnt_vec1
                .get(kk)
                .copied()
                .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?,
        );
        high_derivs.push(
            pnt_vec2
                .get(kk)
                .copied()
                .ok_or_else(|| defect(OP, SHORT_DERIVATIVES))?,
        );
    }
    let prevent_inflection = true;
    BSplineCurve::fair_blend_curve_derivatives(
        &points,
        &mut tangents,
        Some(&mut high_derivs),
        prevent_inflection,
    )?;
    // Create 3d curve
    let mut degree = 3;
    if num_derivatives == 2 {
        degree = 5;
    } else if num_derivatives == 3 {
        degree = 7;
    }
    BSplineCurve::create_interpolating_curve(
        ParamMethod::Uniform,
        3,
        degree,
        &points,
        &tangents,
        Some(&high_derivs),
        true,
    )
}

/// The point and the tangent `set_back_dist` along edge `e` from the filleted vertex
/// `cp_vertex` (`CalcSetBackVert`'s walk along the edge's curve).
///
/// It walks the edge's own interval from the end `cp_vertex` marks (`GetStartVertex()` marks
/// the start), a negative length from the other end, as the fork does. Upstream chooses the
/// direction with `GetVertex()` (the primary edge use's vertex) and walks the curve's natural
/// interval, so on an edge whose primary edge use runs against its curve the point is
/// measured from the far vertex (WR-445).
pub(crate) fn set_back_frame(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    cp_vertex: Option<VertexId>,
    set_back_dist: f64,
    op: &'static str,
) -> Result<(Point3, Point3)> {
    let (curve, _, end_param) = set_back_params(k, target, e, cp_vertex, set_back_dist, op)?;
    let pv = curve.evaluate(k, end_param, 1, true, true)?;
    let orig = pv
        .first()
        .copied()
        .ok_or_else(|| defect(op, SHORT_EVALUATION))?;
    let normal = pv
        .get(1)
        .copied()
        .ok_or_else(|| defect(op, SHORT_EVALUATION))?;
    Ok((orig, normal))
}

/// Edge `e`'s curve and the parameters on it of [`set_back_frame`]'s walk: where it starts
/// (the end `cp_vertex` marks, as there) and the point `set_back_dist` along it.
pub(crate) fn set_back_params<'b>(
    k: &Kernel,
    target: &'b Brep,
    e: EdgeId,
    cp_vertex: Option<VertexId>,
    set_back_dist: f64,
    op: &'static str,
) -> Result<(&'b Curve, f64, f64)> {
    let curve = edge::curve(target, e)?.ok_or_else(|| edge_without_curve(op, e))?;
    let owner_zone_tol_3d = Some(edge::tolerance(target, e)?);
    let ivl = edge::interval(target, e)?;
    let from_start = edge::start_vertex(target, e)? == cp_vertex;
    let (start, length) = if from_start {
        (ivl.min(), set_back_dist)
    } else {
        (ivl.max(), -set_back_dist)
    };
    let end_param = arc_length_param(k, curve, start, length, owner_zone_tol_3d, op)?;
    Ok((curve, start, end_param))
}

/// `SM_CAST_PTR(SmBSplineCurve, ..)` succeeds: the kinds derived from
/// `SmBSplineCurve` (`SmLine`, `SmEllipse`/`SmCircle`, `SmHyperbola`, `SmParabola`).
const fn is_b_spline_kind(c: &Curve) -> bool {
    matches!(
        c.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Line(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    )
}

/// `pSurface->DropCurve(crContext, crDomain, cr3dCurve, crInterval, dApproxTol,
/// rdMaxDist, rdDeviation, rUVCurves)` with the defaults (`bKeepAllDropCurves =
/// TRUE`, no fail record, `bCreatingUVTrimCurve = TRUE`): the UV curves
/// ([`Surface::drop_curve`]; the `SmPlane` override or the general drop).
pub(super) fn surface_drop_curve(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    approx_tol: f64,
) -> Result<Vec<Curve>> {
    let approx_tol = approx_tol3d(k, approx_tol);
    // no failure record (`pOptDropCurveFail = NULL`)
    Ok(surface
        .drop_curve::<NoObject>(k, domain, curve, interval, approx_tol, true, None, true)?
        .uv_curves)
}

/// [`surface_drop_curve`] onto a face's surface under the caller's face context
/// (`context.handle` names the surface in its cache), so the drop's surface cache is
/// the face's trimmed one, as upstream's `smsurf_GetSurfaceCache` finds it through
/// `GetFace()`.
///
/// # Errors
///
/// As [`surface_drop_curve`], and those of the context.
pub(super) fn surface_drop_curve_with_context(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    approx_tol: f64,
    context: DropSolveContext<'_, CacheObject>,
) -> Result<Vec<Curve>> {
    let approx_tol = approx_tol3d(k, approx_tol);
    // no failure record (`pOptDropCurveFail = NULL`)
    Ok(surface
        .drop_curve_with_context::<CacheObject>(
            k, domain, curve, interval, approx_tol, true, None, true, context,
        )?
        .uv_curves)
}

/// The surface as upstream's `GetNaturalUVDomain` leaves it: a plane without a NURB gets
/// it (`GetOrCreateGwNurbPointer`; a NURB that cannot be made stays missing, as
/// upstream's `NULL`).
fn with_lazy_nurb(s: &Surface) -> Cow<'_, Surface> {
    if let SurfaceKind::Plane(p) = s.kind() {
        if p.base().gw_nurb().is_none() {
            let mut copy = s.clone();
            if let SurfaceKind::Plane(pm) = copy.kind_mut() {
                if pm.make_nurb().is_ok() {
                    return Cow::Owned(copy);
                }
            }
        }
    }
    Cow::Borrowed(s)
}

/// The `SmBSplineCurve` (base) of a curve kind derived from it (`SmLine`,
/// `SmEllipse`/`SmCircle`, `SmHyperbola`, `SmParabola`), `None` for the others.
const fn b_spline_base(c: &Curve) -> Option<&BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => Some(l.base()),
        CurveKind::Ellipse(e) => Some(e.base()),
        CurveKind::Hyperbola(h) => Some(h.base()),
        CurveKind::Parabola(p) => Some(p.base()),
        _ => None,
    }
}

/// [`b_spline_base`], mutably: the receiver of a non-virtual `SmBSplineCurve` method.
fn b_spline_base_mut(c: &mut Curve) -> Option<&mut BSplineCurve> {
    match c.kind_mut() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => Some(l.base_mut()),
        CurveKind::Ellipse(e) => Some(e.base_mut()),
        CurveKind::Hyperbola(h) => Some(h.base_mut()),
        CurveKind::Parabola(p) => Some(p.base_mut()),
        _ => None,
    }
}

/// `pFilSolver1->RailRailIntersect(sUVGuess, lRailIndex1, pFilSolver2, lRailIndex2,
/// rbFound, rTsectPnt1, rTsectPnt2)` on solvers `solver_index1` and `solver_index2` of
/// the table: whether the rails meet; the two intersection points are in/out.
#[allow(clippy::too_many_arguments)]
fn rail_rail_intersect(
    k: &Kernel,
    target: &mut Brep,
    solvers: &mut [FilletSolver],
    solver_index1: usize,
    uv_guess: Point2,
    rail_index1: usize,
    solver_index2: usize,
    rail_index2: usize,
    tsect1: &mut TsectPnt,
    tsect2: &mut TsectPnt,
    hold_end_radii: bool,
    op: &'static str,
) -> Result<bool> {
    with_solver_pair(solvers, solver_index1, solver_index2, op, |s1, s2| {
        FilletSolver::rail_rail_intersect(
            s1,
            s2,
            k,
            Some(target),
            uv_guess,
            rail_index1,
            rail_index2,
            tsect1,
            tsect2,
            hold_end_radii,
        )
    })
}

/// `pFilSolver->PointOnPlaneSolve(crPlaneOrig, crPlaneNormal, crDomain1, crDomain2,
/// crUV1, crUV2, rbFound, rTsectPnt)` (a virtual: the base
/// `SmFilletSolver::PointOnPlaneSolve` of an indexed table's solver, the concrete
/// solver's of a live session): whether a fillet point was found on the plane, and the
/// point (in/out).
#[allow(clippy::too_many_arguments)]
fn point_on_plane_solve(
    k: &Kernel,
    fs: &mut dyn FilletSolverOps,
    target: Option<&mut Brep>,
    plane_orig: Point3,
    plane_normal: Vec3,
    domain1: &Extent2d,
    domain2: &Extent2d,
    uv1: Point2,
    uv2: Point2,
    tsect_pnt: &TsectPnt,
) -> Result<(bool, TsectPnt)> {
    let mut tsect = tsect_pnt.clone();
    let found = FilletSolverOps::point_on_plane_solve(
        fs,
        k,
        target,
        plane_orig,
        plane_normal,
        domain1,
        domain2,
        uv1,
        uv2,
        &mut tsect,
    )?;
    Ok((found, tsect))
}

/// The two feet of the ball `tsect` of solver `fs`, each with the face its rail rolls on.
///
/// # Errors
/// Those of the topology lookups and the evaluations.
fn feet_with_faces(
    k: &Kernel,
    target: &Brep,
    fs: &FilletSolver,
    tsect: &TsectPnt,
) -> Result<[(Option<FaceId>, Point3); 2]> {
    let mut feet = [(None, Point3::default()); 2];
    for (rail, slot) in feet.iter_mut().enumerate() {
        let face = match fs.rolled_faces.get(rail).copied().flatten() {
            Some(face) => Some(face),
            None => eu1::face(target, solver_edgeuse(fs, rail, OP_JOIN)?)?,
        };
        let base = solver_surface(fs, rail, OP_JOIN)?.base_surface();
        *slot = (
            face,
            base.evaluate_point(k, tsect.uv_pos(srf(rail, OP_JOIN)?))?,
        );
    }
    Ok(feet)
}

/// The parameters on `base` of a foot of `feet`, found by the earlier blends of a join, that lies
/// on it within `tol`; none of those on the face `other`, which the blend asked for rolls its
/// other rail on. `None` where no such foot lies on `base`.
///
/// # Errors
/// Those of the drops.
fn foot_shared_with(
    k: &Kernel,
    base: &Surface,
    feet: &[(Option<FaceId>, Point3)],
    other: Option<FaceId>,
    tol: f64,
) -> Result<Option<Point2>> {
    let domain = base.natural_uv_domain_with_nurb(k)?;
    for &(face, foot) in feet {
        if face == other {
            continue;
        }
        let dropped =
            base.drop_point::<NoObject>(k, foot, &domain, &DropPointOptions::default())?;
        if dropped.success && base.evaluate_point(k, dropped.result_uv)?.distance(foot) <= tol {
            return Ok(Some(dropped.result_uv));
        }
    }
    Ok(None)
}

/// The two contact points in the order of the shared section's vertices. The
/// continued plane is evaluated beyond the cliff rim, and a curved support keeps
/// the same extension that its solver used.
fn cliff_section_feet(
    k: &Kernel,
    fs: &FilletSolver,
    tsect: &TsectPnt,
    first: usize,
) -> Result<[Point3; 2]> {
    let foot = |side: SrfIndex| {
        let offset = solver_surface(fs, side.index(), OP_JOIN)?;
        let uv = tsect.uv_pos(side);
        if let SurfaceKind::Plane(plane) = offset.base_surface().kind() {
            return Ok(plane.evaluate_point(uv));
        }
        let support = offset.clone();
        support.set_offset_distance(0.0);
        support.evaluate_point(k, uv)
    };
    Ok([
        foot(srf(first, OP_JOIN)?)?,
        foot(other_srf(first, OP_JOIN)?)?,
    ])
}

fn check_cliff_section(reference: [Point3; 2], current: [Point3; 2], tol: f64) -> Result<()> {
    if !tol.is_finite()
        || reference.into_iter().zip(current).any(|(a, b)| {
            let gap = a.distance(b);
            !gap.is_finite() || gap > tol
        })
    {
        return Err(SolidError::blend(
            OP_JOIN,
            BlendFailure::NoRoom(crate::blend::fillet_executive::NoRoomReason::JoinOffsetsDiffer),
        ));
    }
    Ok(())
}

/// `SmFilletGeom::RailEdgeuseIntersect(lRailIndex, pSideEU, dGuess, rbFound,
/// rTsectPnt, rdEdgeuseParameter)` (part 6) on geometry `g`'s solver in `solvers`: the
/// edge use parameter when the rail meets the side edge use; the intersection point
/// `tsect` is in/out. While it runs the solver holds `g` as its geometry for surfaces,
/// as upstream's `SetFilletGeomForSurfaces(this)`.
#[allow(clippy::too_many_arguments)]
fn rail_edgeuse_intersect(
    fb: &mut FilletBrep,
    k: &Kernel,
    g: FilletGeomId,
    solvers: &mut RailSolvers<'_>,
    target: &mut Brep,
    temp_radius_solver: Option<FilletSolverId>,
    rail_index: usize,
    side_eu: EdgeuseId,
    guess: f64,
    tsect: &mut TsectPnt,
) -> Result<Option<f64>> {
    use crate::blend::fillet_executive::p2::DirectTemporaryRadiusChange;

    let change = match temp_radius_solver {
        Some(si) => {
            let vrfs = solvers.variable_radius_mut(si)?;
            DirectTemporaryRadiusChange::new(vrfs, target, rail_index, side_eu)?
        }
        None => DirectTemporaryRadiusChange::default(),
    };
    let si = RailSolvers::geom_solver(fb, g)?;
    let before = crate::blend::fillet_executive::session::rail_ends_on_the_picked_edge()
        .then(|| tsect.clone());
    let result = {
        let fs = solvers.solver_ops_mut(si)?;
        fb.rail_edgeuse_intersect_with_geometry(k, g, fs, target, rail_index, side_eu, guess, tsect)
    };
    if let Some(si) = temp_radius_solver {
        if let Ok(vrfs) = solvers.variable_radius_mut(si) {
            change.revert(vrfs);
        }
    }
    if let (Some(before), Ok(Some(_))) = (before, &result) {
        if !rail_section_belongs_to_edge(fb, k, g, solvers, target, tsect)? {
            // The equations name both supports, not which of their edges is being chamfered.
            // Keep searching the side edge rather than ending this rail on the other root,
            // from the section the search was at.
            *tsect = before;
            return Ok(None);
        }
    }
    result
}

/// [`rail_edgeuse_intersect`] from `guess`. With `corner`, the corner's section the guess is of,
/// the solve starts on the other face at that section's contact there, where it is known
/// ([`CornerContact::other`]). With `own_end`, the corner's point, an end whose ball is not of this
/// edge ([`lies_between`]) is not found, `tsect` stays as it was, and `elsewhere` is set.
///
/// # Errors
///
/// Those of [`rail_edgeuse_intersect`] and [`rail_surface_point`].
#[allow(clippy::too_many_arguments)]
fn own_rail_end(
    fb: &mut FilletBrep,
    k: &Kernel,
    g: FilletGeomId,
    solvers: &mut RailSolvers<'_>,
    target: &mut Brep,
    temp_radius_solver: Option<FilletSolverId>,
    rail_index: usize,
    side_eu: EdgeuseId,
    guess: f64,
    corner: Option<CornerGuess>,
    own_end: Option<Point3>,
    elsewhere: &mut bool,
    tsect: &mut TsectPnt,
) -> Result<Option<f64>> {
    let before = own_end.is_some().then(|| tsect.clone());
    let si = RailSolvers::geom_solver(fb, g)?;
    solvers.solver_mut(si)?.other_rail_start = corner.and_then(|corner| corner.other);
    let found = rail_edgeuse_intersect(
        fb,
        k,
        g,
        solvers,
        target,
        temp_radius_solver,
        rail_index,
        side_eu,
        guess,
        tsect,
    );
    solvers.solver_mut(si)?.other_rail_start = None;
    let found = found?;
    if let (Some(_), Some(at), Some(before)) = (found, own_end, before) {
        let this = rail_surface_point(fb, k, solvers, g, rail_index, tsect)?;
        let other = rail_surface_point(fb, k, solvers, g, 1 - rail_index, tsect)?;
        if !lies_between(at, this, other) {
            *tsect = before;
            *elsewhere = true;
            return Ok(None);
        }
    }
    Ok(found)
}

/// Whether a held chamfer's section belongs to its selected edge. The supports' tangent planes
/// at the two feet meet, in the section's plane, at the edge the section chamfers
/// ([`tangent_planes_meet`]): on the edge itself where the supports are flat, and off it by
/// their curvature where they are not. At a cap the meeting point can also lie beyond the
/// edge's end, further from the bounded edge than either setback even for the correct root.
/// Compare the shared edges instead of imposing an absolute distance bound.
///
/// The feet, the normals and the edge are evaluated on their exact surfaces and curve. A plane
/// meeting a cylinder twice must not supply the other edge's perfectly converged root. A rail
/// rolled onto another support is not measured from the selected edge and is left alone.
fn rail_section_belongs_to_edge(
    fb: &FilletBrep,
    k: &Kernel,
    g: FilletGeomId,
    solvers: &RailSolvers<'_>,
    target: &Brep,
    tsect: &TsectPnt,
) -> Result<bool> {
    use crate::surface::procedural_blend::chamfer::StationSize;

    let fs = solvers.solver(RailSolvers::geom_solver(fb, g)?)?;
    let Some(StationSize::Setbacks(_)) = fs.station_size() else {
        return Ok(true);
    };
    if fs.rolled_faces.iter().any(Option::is_some) || fs.rolled_edges.iter().any(Option::is_some) {
        return Ok(true);
    }
    let Some(eu) = fs.edgeuse(0)? else {
        return Ok(true);
    };
    let Some(id) = eu1::edge(target, eu)? else {
        return Ok(true);
    };
    let feet = [
        rail_surface_point(fb, k, solvers, g, 0, tsect)?,
        rail_surface_point(fb, k, solvers, g, 1, tsect)?,
    ];
    let normals = [
        rail_surface_normal(fb, k, solvers, g, 0, tsect)?,
        rail_surface_normal(fb, k, solvers, g, 1, tsect)?,
    ];
    let Some(meet) = tangent_planes_meet(feet, normals) else {
        return Ok(true);
    };
    let tol = fs.approx_tol_3d + edge::tolerance(target, id)?;
    section_belongs_to_support_edge(k, target, id, meet, tol)
}

/// A section belongs to the selected component unless another component of the same two supports
/// is strictly nearer, to the existing positional tolerance. Keep connected edges together:
/// an end beyond a seam split must not be mistaken for another root. At a singular vertex,
/// connectivity alone cannot distinguish roots, so it supplies no reason to reject one.
/// Minima over both sets, with no winning index, preserve ties and do not depend on edge order.
fn section_belongs_to_support_edge(
    k: &Kernel,
    target: &Brep,
    selected: EdgeId,
    meet: Point3,
    tol: f64,
) -> Result<bool> {
    let Some(shared) = edges_of_the_same_supports(k, target, selected)? else {
        return Ok(true);
    };
    section_belongs_to_edge_component(k, target, selected, meet, tol, &shared)
}

/// The edges that the two faces of `edge` (or faces on the same surfaces) also meet along and that are
/// not joined on to it: a flat cut on a cone's side meets it along two. A rail of a chamfer of `edge`
/// can then end on another one, which [`with_rail_ends_on_the_picked_edge`] rules out. None for an
/// edge that is not between two faces.
///
/// # Errors
///
/// Those of the topology and curve reads; a cancellation.
///
/// [`with_rail_ends_on_the_picked_edge`]: crate::blend::fillet_executive::session::with_rail_ends_on_the_picked_edge
pub fn edges_apart_on_the_same_faces(
    k: &Kernel,
    target: &Brep,
    edge: EdgeId,
) -> Result<Vec<EdgeId>> {
    let Some(mut shared) = edges_of_the_same_supports(k, target, edge)? else {
        return Ok(Vec::new());
    };
    let joined = joined_edges(target, edge, &shared)?;
    shared.retain(|id| !joined.contains(id));
    Ok(shared)
}

/// The edges along which the supports of `selected`'s two faces meet ([`shared_support_edges`]);
/// `None` for an edge that is not between two faces.
fn edges_of_the_same_supports(
    k: &Kernel,
    target: &Brep,
    selected: EdgeId,
) -> Result<Option<Vec<EdgeId>>> {
    let faces = edge::faces(target, selected, None)?;
    let [first, second] = faces.as_slice() else {
        return Ok(None);
    };
    let first_edges = crate::topology::face::edges(target, *first, None, false, None)?;
    let second_edges = crate::topology::face::edges(target, *second, None, false, None)?;
    let supports = [*first, *second].map(|f| {
        face2::surface(target, f).map(|s| {
            s.and_then(crate::surface::implicit::AnalyticSupport::of)
                .map(|a| a.implicit())
        })
    });
    let [first_support, second_support] = supports;
    shared_support_edges(
        k,
        target,
        [&first_edges, &second_edges],
        [first_support?, second_support?],
    )
    .map(Some)
}

/// `selected` and those of `shared` joined on to it, vertex to vertex.
fn joined_edges(target: &Brep, selected: EdgeId, shared: &[EdgeId]) -> Result<Vec<EdgeId>> {
    let mut component = vec![selected];
    let mut next = 0;
    while let Some(&id) = component.get(next) {
        next += 1;
        let (start, end) = edge::start_end_vertices(target, id)?;
        for v in [start, end].into_iter().flatten() {
            for adjacent in vertex::edges(target, v, None)? {
                if shared.contains(&adjacent) && !component.contains(&adjacent) {
                    component.push(adjacent);
                }
            }
        }
    }
    Ok(component)
}

/// Face identity alone misses a second branch carried by another face of the same support.
/// Keep the topologically shared edges, and add boundary curves whose entire rational form
/// satisfies both analytic equations to evaluation rounding. No sampled membership test or
/// distance threshold can make a cap edge another branch of the supports' intersection.
fn shared_support_edges(
    k: &Kernel,
    target: &Brep,
    [first, second]: [&[EdgeId]; 2],
    supports: [Option<crate::surface::implicit::Implicit>; 2],
) -> Result<Vec<EdgeId>> {
    use crate::surface::implicit::curve_lies_on;

    let mut shared = Vec::new();
    for &id in first.iter().chain(second) {
        if shared.contains(&id) {
            continue;
        }
        if first.contains(&id) && second.contains(&id) {
            shared.push(id);
            continue;
        }
        let [Some(a), Some(b)] = supports else {
            continue;
        };
        let Some(curve) = edge::curve(target, id)? else {
            continue;
        };
        let on_both: Result<bool> = (|| {
            let Some(form) = curve.bspline_part(k)? else {
                return Ok(false);
            };
            Ok(curve_lies_on(&form, &a)? && curve_lies_on(&form, &b)?)
        })();
        match on_both {
            Ok(true) => shared.push(id),
            Err(e) if e.is_cancelled() => return Err(e),
            // Missing or unsupported forms add no ownership evidence. They must not turn
            // an optional comparison into a new refusal of a previously buildable input.
            Ok(false) | Err(_) => {}
        }
    }
    Ok(shared)
}

/// Compare components of the supports' intersection, retaining connected seam pieces.
fn section_belongs_to_edge_component(
    k: &Kernel,
    target: &Brep,
    selected: EdgeId,
    meet: Point3,
    tol: f64,
    shared: &[EdgeId],
) -> Result<bool> {
    if !shared.contains(&selected) {
        return Ok(true);
    }
    let component = joined_edges(target, selected, shared)?;
    if shared.iter().all(|id| component.contains(id)) {
        return Ok(true);
    }
    let mut local: Option<f64> = None;
    let mut remote: Option<f64> = None;
    for &id in shared {
        let local_edge = component.contains(&id);
        let Some(curve) = edge::curve(target, id)? else {
            if local_edge {
                return Ok(true);
            }
            continue;
        };
        let nearest = curve.global_point_solve(
            k,
            &edge::interval(target, id)?,
            SolverOperation::Minimize,
            meet,
            tol,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::<ObjectHandle>::default(),
        )?;
        let [foot] = nearest.as_slice() else {
            // Without a unique station there is no distance comparison to make.
            if local_edge {
                return Ok(true);
            }
            continue;
        };
        let at = curve.evaluate_point(k, foot.start.param(0)?)?;
        let distance = meet.distance(at);
        if !distance.is_finite() {
            if local_edge {
                return Ok(true);
            }
            continue;
        }
        let best = if local_edge { &mut local } else { &mut remote };
        *best = Some(best.map_or(distance, |old| old.min(distance)));
    }
    Ok(match (local, remote) {
        (Some(local), Some(remote)) => local <= remote + tol,
        _ => true,
    })
}

/// The unit normal of a rail's base surface at its contact, read as [`rail_surface_point`]
/// reads the contact.
fn rail_surface_normal(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    g: FilletGeomId,
    rail_index: usize,
    tsect: &TsectPnt,
) -> Result<Vec3> {
    let uv = tsect.uv_pos(srf(rail_index, OP_RAIL_EU)?);
    let base = solvers
        .offset_surface(fb, g, rail_index)?
        .ok_or_else(|| missing_set_up(OP_RAIL_EU, FilletSetUp::RailOffsetSurface))?
        .base_surface();
    with_out_of_bounds_enabled_in_place(base, || {
        base.evaluate_normal(k, uv, Side::Left, Side::Left)
    })
}

/// Where the planes through `feet` square to the unit `normals` meet in the section's plane,
/// the one through the feet along both normals; `None` where the planes are parallel to the
/// angular tolerance. With `d` the normals' dot, the place is `a + q (n1 - d n0)` for
/// `q = (b - a).n1 / (1 - d^2)`: that offset is square to `n0`, and brings the place onto the
/// second plane.
fn tangent_planes_meet([a, b]: [Point3; 2], [n0, n1]: [Vec3; 2]) -> Option<Point3> {
    let d = n0.dot(n1);
    let sin2 = 1.0 - d * d;
    if sin2 <= ANG_TOL_RAD * ANG_TOL_RAD {
        return None;
    }
    let q = (b - a).dot(n1) / sin2;
    Some(a + (n1 - n0 * d) * q)
}

/// Side-edge metadata and initial curve-parameter guesses for `rail_edgeuse_intersect`
/// along `side_eu` starting from its `cp_vertex` end (using `radius`, when present, for
/// the first radius-based guess).
fn side_edge_guesses(
    k: &Kernel,
    target: &Brep,
    side_eu: EdgeuseId,
    cp_vertex: Option<VertexId>,
    radius: Option<f64>,
) -> Result<(EdgeId, Extent1d, bool, [f64; 9])> {
    const OP: &str = OP_RAIL_EU;
    let side_edge =
        eu1::edge(target, side_eu)?.ok_or_else(|| edge_use_without_edge(OP, side_eu))?;
    let ivl = edge::interval(target, side_edge)?;
    let is_closed = edge::is_closed(target, side_edge)?;
    let from_start = if is_closed {
        eu1::orientation(target, side_eu)? == OrientType::Same
    } else {
        edge::start_vertex(target, side_edge)? == cp_vertex
    };
    let mut guess_param = if from_start {
        ivl.evaluate(0.01)
    } else {
        ivl.evaluate(0.99)
    };
    let side_edge_length = edge::curve(target, side_edge)?
        .ok_or_else(|| edge_without_curve(OP, side_edge))?
        .approximate_length(k, &ivl, 5, false)?
        .0;
    if let Some(rad) = radius {
        if side_edge_length > rad / 2.0 {
            let mut frac = rad / side_edge_length;
            if !from_start {
                frac = 1.0 - frac;
            }
            guess_param = ivl.evaluate(frac);
        }
    }
    let fracs: [f64; 8] = if from_start {
        [0.05, 0.1, 0.23, 0.5, 0.77, 0.9, 0.95, 0.99]
    } else {
        [0.95, 0.9, 0.77, 0.5, 0.23, 0.1, 0.05, 0.01]
    };
    let mut guess_edge_parameters = [guess_param; 9];
    for (slot, f) in guess_edge_parameters.iter_mut().skip(1).zip(fracs) {
        *slot = ivl.evaluate(f);
    }
    Ok((side_edge, ivl, is_closed, guess_edge_parameters))
}

/// The side edge parameters the search for a rail's end tries, in order. `defaults` are the
/// radius-based guess and then the fixed fractions of the side edge; `corner_guess` is where the
/// corner's section touches the side edge ([`corner_section_on_side_edge`]), tried first. At the
/// corner's own side edge (`at_corner`) it takes the radius-based guess's place, where it is the
/// section in the vertex's own plane ([`CornerContact::in_plane`]). On a side edge further along a
/// chain every default stays after it, so the radius-based guess, which looked for the end there
/// before the corner's section did, is still tried; so does it after a section the solve found off
/// that plane, which can lie anywhere along the edge (#37468: 11 mm from a chamfer of 0.15, and
/// from no other guess was the end found).
fn rail_end_guesses(
    corner_guess: Option<CornerGuess>,
    at_corner: bool,
    defaults: &[f64],
) -> impl Iterator<Item = f64> + '_ {
    let skip = usize::from(at_corner && corner_guess.is_some_and(|guess| guess.in_plane));
    corner_guess
        .map(|guess| guess.t)
        .into_iter()
        .chain(defaults.iter().skip(skip).copied())
}

/// The rail's point of `tsect`, the section where geometry `g`'s rail `rail_index` ends, on the
/// rail's base surface.
///
/// Not upstream (WR-630; the fork's tangency-labs/smlib@3f22e97): on the base surface
/// continued, as the solve found it (over the surface's extended domain). Clamped to the
/// surface's own domain, a rail meeting a side edge's line just past the edge's end (a cliff
/// overflow) was placed on the edge's end vertex instead.
///
/// # Errors
///
/// Without the rail's offset surface; those of the evaluation.
fn rail_surface_point(
    fb: &FilletBrep,
    k: &Kernel,
    solvers: &RailSolvers<'_>,
    g: FilletGeomId,
    rail_index: usize,
    tsect: &TsectPnt,
) -> Result<Point3> {
    let uv = tsect.uv_pos(srf(rail_index, OP_RAIL_EU)?);
    let base = solvers
        .offset_surface(fb, g, rail_index)?
        .ok_or_else(|| missing_set_up(OP_RAIL_EU, FilletSetUp::RailOffsetSurface))?
        .base_surface();
    with_out_of_bounds_enabled_in_place(base, || base.evaluate_point(k, uv))
}

/// Where a corner's section touches a support ([`corner_section_contact`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CornerContact {
    /// The contact.
    pub(crate) point: Point3,
    /// Whether it lies in the plane through the vertex normal to the edge there, within the
    /// solver's tolerance. The solve lets that plane move where it finds no section in it
    /// (`FilletSolver::point_on_plane_solve`), and the section is then another station's.
    pub(crate) in_plane: bool,
    /// The section's contact with the other support, as parameters on its surface, where the
    /// section is shown to be of this edge ([`own_corner_section`]).
    pub(crate) other: Option<Point2>,
}

/// Where a corner's section touches a side edge ([`corner_section_on_side_edge`]).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CornerGuess {
    /// The side edge's parameter there.
    t: f64,
    /// [`CornerContact::in_plane`].
    in_plane: bool,
    /// [`CornerContact::other`].
    other: Option<Point2>,
}

/// Where the rolling ball in the normal section at the vertex touches one support.
/// The end topology also needs this point to size a continuation along a tangent seam.
pub(crate) fn corner_section_contact(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    target: &mut Brep,
    vertex: Option<VertexId>,
    rail_index: usize,
) -> Result<Option<CornerContact>> {
    let (Some(vertex), Some(edgeuse)) = (vertex, ops.solver().edgeuse(0)?) else {
        return Ok(None);
    };
    let Some(edge_id) = eu1::edge(target, edgeuse)? else {
        return Ok(None);
    };
    let edge_interval = edge::interval(target, edge_id)?;
    let t = if edge::start_vertex(target, edge_id)? == Some(vertex) {
        edge_interval.min()
    } else if edge::end_vertex(target, edge_id)? == Some(vertex) {
        edge_interval.max()
    } else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, edge_id)?.cloned() else {
        return Ok(None);
    };
    let (Some(first), Some(second)) = (ops.solver().surface(0)?, ops.solver().surface(1)?) else {
        return Ok(None);
    };
    let domains = [
        first
            .surface
            .base_surface()
            .natural_uv_domain_with_nurb(k)?,
        second
            .surface
            .base_surface()
            .natural_uv_domain_with_nurb(k)?,
    ];
    let Some(section) = edge_section(ops, k, target, &curve, t, &domains)? else {
        return Ok(None);
    };
    let Some(rail) = ops.solver().surface(rail_index)? else {
        return Ok(None);
    };
    let srf = if rail_index == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    };
    let point = rail
        .surface
        .base_surface()
        .evaluate_point(k, section.uv_pos(srf))?;
    // (the section's own point and tangent: `edge_section`)
    let jet = curve.evaluate(k, t, 1, true, false)?;
    let in_plane = match (jet.first(), jet.get(1)) {
        (Some(&at), Some(&tangent)) => {
            (point - at).dot(tangent.unitize()?).abs() <= ops.solver().approx_tol_3d
        }
        _ => false,
    };
    Ok(Some(CornerContact {
        point,
        in_plane,
        other: None,
    }))
}

/// A ball's section shown to be of the solver's own edge ([`own_section`]).
#[derive(Debug, Clone, Copy)]
struct OwnSection {
    /// Its parameters on the two faces' surfaces.
    uvs: [Point2; 2],
    /// Its contacts with them.
    contacts: [Point3; 2],
}

/// Whether the edge's point `at` lies between the contacts `a` and `b` of a ball's section, along
/// the line through them. A round's ball that rolls along the edge has it so, and a chamfer's of
/// one size: its contacts are as far from the edge on one face as on the other. A chamfer of two
/// sizes need not on an acute edge (between planes at `w`, only while the larger times `cos(w)`
/// is less than the smaller): it is not asked there. Two faces can meet along more than one edge
/// (a flat cut on a cylinder: two), and the plane normal to one can hold the ball of another too,
/// the mirror image of its own: from that one the point lies beyond the contact on the face
/// between the two edges.
fn lies_between(at: Point3, a: Point3, b: Point3) -> bool {
    let across = b - a;
    (at - a).dot(across) > 0.0 && (b - at).dot(across) > 0.0
}

/// The ball's section in the plane normal to `curve` (the solver's edge) at `t`, over `domains`,
/// solved from the parameters `guess`, or from the edge's point for `None` ([`edge_section`]).
/// `None` unless the ball's centre lies in that plane (the solve lets the plane move where it
/// finds no section in it) and the edge's point between the contacts ([`lies_between`]). A closed
/// surface is taken as closed ([`SeamDomain::Wrapped`]): the contact can lie across its seam.
///
/// # Errors
///
/// Those of the section solve and the evaluations.
fn own_section(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    target: &mut Brep,
    curve: &Curve,
    t: f64,
    domains: &[Extent2d; 2],
    guess: Option<[Point2; 2]>,
) -> Result<Option<OwnSection>> {
    let jet = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&at), Some(&tangent)) = (jet.first(), jet.get(1)) else {
        return Ok(None);
    };
    let normal = tangent.unitize()?;
    let seam_domain = ops.solver().seam_domain;
    ops.solver_mut().seam_domain = SeamDomain::Wrapped;
    let section = match guess {
        None => edge_section(ops, k, target, curve, t, domains),
        Some([g0, g1]) => {
            let mut section = TsectPnt::new();
            ops.point_on_plane_solve(
                k,
                Some(target),
                at,
                normal,
                &domains[0],
                &domains[1],
                g0,
                g1,
                &mut section,
            )
            .map(|found| found.then_some(section))
        }
    };
    ops.solver_mut().seam_domain = seam_domain;
    let Some(section) = section? else {
        return Ok(None);
    };
    // the ball's centre and its contacts, read past a face's end as the solve read them
    ops.setup_offset_values(&section, None)?;
    let (Some(first), Some(second)) = (ops.solver().surface(0)?, ops.solver().surface(1)?) else {
        return Ok(None);
    };
    let (first, second) = (&first.surface.surface, &second.surface.surface);
    let uvs = [
        section.uv_pos(SrfIndex::First),
        section.uv_pos(SrfIndex::Second),
    ];
    let centre = first.evaluate_point(k, uvs[0])?;
    let contacts = [
        first.base_point_extending_for_call(k, uvs[0])?,
        second.base_point_extending_for_call(k, uvs[1])?,
    ];
    let in_plane = (centre - at).dot(normal).abs() <= ops.solver().approx_tol_3d;
    let own = in_plane && lies_between(at, contacts[0], contacts[1]);
    Ok(own.then_some(OwnSection { uvs, contacts }))
}

/// How many sections [`own_corner_section`] solves on its way along the edge before it gives up.
const OWN_SECTION_SOLVES: usize = 64;

/// The ball's section at the corner `vertex`, of the ball that rolls along the solver's edge, on
/// both faces continued past their ends as the trace continues them
/// (`FilletSolverOps::setup_offset_extension`): where a face leans against the end face, the
/// plane normal to the edge at its end leaves the part, and the ball touches the other face a
/// little past its end.
///
/// A solve started on the edge can end at another edge's ball ([`lies_between`]). So a section
/// shown to be this edge's is taken where that solve finds one, at the corner itself, at the
/// edge's other end or in its middle, and followed to the corner, each section solved from the
/// one before and shown to be this edge's in turn, in steps halved where one is not. `None` where
/// that does not reach the corner.
///
/// # Errors
///
/// Those of the topology queries, the extension and [`own_section`].
fn own_corner_section(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    target: &mut Brep,
    vertex: Option<VertexId>,
) -> Result<Option<OwnSection>> {
    let (Some(vertex), Some(edgeuse)) = (vertex, ops.solver().edgeuse(0)?) else {
        return Ok(None);
    };
    let Some(edge_id) = eu1::edge(target, edgeuse)? else {
        return Ok(None);
    };
    let interval = edge::interval(target, edge_id)?;
    let (t, other) = if edge::start_vertex(target, edge_id)? == Some(vertex) {
        (interval.min(), interval.max())
    } else if edge::end_vertex(target, edge_id)? == Some(vertex) {
        (interval.max(), interval.min())
    } else {
        return Ok(None);
    };
    let Some(curve) = edge::curve(target, edge_id)?.cloned() else {
        return Ok(None);
    };
    let (Some(first), Some(second)) = (ops.solver().surface(0)?, ops.solver().surface(1)?) else {
        return Ok(None);
    };
    let bases = [
        first.surface.base_surface().clone(),
        second.surface.base_surface().clone(),
    ];
    let mut domains = [
        bases[0].natural_uv_domain_with_nurb(k)?,
        bases[1].natural_uv_domain_with_nurb(k)?,
    ];
    for (base, domain) in bases.iter().zip(&mut domains) {
        ops.setup_offset_extension(k, base, domain)?;
    }
    let mut found = None;
    for start in [t, other, interval.evaluate(0.5)] {
        // (a start whose solve fails is one that finds nothing)
        match own_section(k, ops, target, &curve, start, &domains, None) {
            Ok(Some(own)) => {
                found = Some((start, own));
                break;
            }
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => {}
        }
    }
    let Some((mut at, mut own)) = found else {
        return Ok(None);
    };
    let mut step = t - at;
    for _ in 0..OWN_SECTION_SOLVES {
        if at == t {
            break;
        }
        let next = if (t - at).abs() <= step.abs() {
            t
        } else {
            at + step
        };
        match own_section(k, ops, target, &curve, next, &domains, Some(own.uvs)) {
            Ok(Some(section)) => (at, own) = (next, section),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(None) | Err(_) => step *= 0.5,
        }
    }
    Ok((at == t).then_some(own))
}

/// Whether a ball's section of the solver's edge is told from another edge's by
/// [`lies_between`]: not where a rail rolled over onto another face, nor for a chamfer of two
/// sizes, or of a size and an angle.
///
/// # Errors
///
/// Those of the surface lookups.
fn own_section_is_told(solver: &FilletSolver) -> Result<bool> {
    // two sizes held along the edge, or two offsets where the faces' angle does not change
    let offset = |rail: usize| -> Result<Option<f64>> {
        let slot = solver.surface(rail)?;
        Ok(slot.map(|slot| slot.surface.offset_distance().abs()))
    };
    let two_sizes =
        offset(0)? != offset(1)? || solver.station_size().is_some_and(|size| !size.one_offset());
    Ok(!two_sizes && solver.rolled_faces.iter().all(Option::is_none))
}

/// Rail `rail_index`'s contact at the corner `vertex`: with `own`, [`own_corner_section`]'s;
/// without, or where that finds none, [`corner_section_contact`]'s.
///
/// # Errors
///
/// Those of [`corner_section_contact`]; a cancellation in [`own_corner_section`] (another
/// failure there finds nothing).
fn corner_contact(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    target: &mut Brep,
    vertex: Option<VertexId>,
    rail_index: usize,
    own: bool,
) -> Result<Option<CornerContact>> {
    if own {
        let mut offsets = [None; 2];
        for (rail, offset) in offsets.iter_mut().enumerate() {
            *offset = ops
                .solver()
                .surface(rail)?
                .map(|slot| slot.surface.offset_distance());
        }
        let weights = ops.solver().station_weights;
        let section = match own_corner_section(k, ops, target, vertex) {
            Err(e) if e.is_cancelled() => return Err(e),
            found => found.ok().flatten(),
        };
        if let Some(OwnSection { uvs, contacts }) = section {
            // (`in_plane: false` keeps the search's other guesses, the radius-based one first,
            // after it)
            return Ok(contacts.get(rail_index).map(|&point| CornerContact {
                point,
                in_plane: false,
                other: uvs.get(1 - rail_index).copied(),
            }));
        }
        // a look that finds nothing leaves the solver as it was
        ops.solver_mut().station_weights = weights;
        for (rail, offset) in offsets.into_iter().enumerate() {
            if let (Some(slot), Some(offset)) = (ops.solver_mut().surface_mut(rail)?, offset) {
                slot.surface.set_offset_distance(offset);
            }
        }
    }
    corner_section_contact(k, ops, target, vertex, rail_index)
}

/// Where the round of `ops`'s edge touches `side_edge` at the corner `vertex`: the rail
/// `rail_index`'s contact of the ball's section in the plane through the edge's end at
/// `vertex`, normal to the edge there ([`edge_section`]), dropped onto the side edge within
/// `interval`. That section starts on the edge, so it is the ball of this round, not one the
/// faces hold elsewhere; with `own` that is shown ([`corner_contact`]). `None` where `vertex` ends
/// neither end of the solver's edge, or the section is not found.
///
/// # Errors
///
/// Those of the topology queries, the section, the evaluation and the drop.
fn corner_section_on_side_edge(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    target: &mut Brep,
    vertex: Option<VertexId>,
    rail_index: usize,
    side_edge: EdgeId,
    interval: &Extent1d,
    own: bool,
) -> Result<Option<CornerGuess>> {
    let contact = corner_contact(k, ops, target, vertex, rail_index, own)?;
    let Some(contact) = contact else {
        return Ok(None);
    };
    let Some(side_curve) = edge::curve(target, side_edge)? else {
        return Ok(None);
    };
    let sols = side_curve.global_point_solve(
        k,
        interval,
        SolverOperation::Minimize,
        contact.point,
        ops.solver().approx_tol_3d,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::<ObjectHandle>::default(),
    )?;
    if sols.len() != 1 {
        return Ok(None);
    }
    let t = sols.get(0).map(|sol| sol.start.param(0)).transpose()?;
    Ok(t.map(|t| CornerGuess {
        t,
        in_plane: contact.in_plane,
        other: contact.other,
    }))
}

// ---- sm_SrfSrfIntersection --------------------------------------------------------------

/// The curves of [`srf_srf_intersection`]: the 3D intersection curve (`None` only on a
/// two-point success without a curve) and its UV curves on both surfaces.
#[derive(Debug, Clone, Default)]
pub struct SrfSrfCurves {
    /// `rp3DCurve`.
    pub curve_3d: Option<Curve>,
    /// `rpUVCurve1`: its UV curve on the first surface (`None` also where a curve run through
    /// a closed candidate's closure crosses that surface's seam, not upstream).
    pub uv_curve1: Option<Curve>,
    /// `rpUVCurve2`: its UV curve on the second surface (as `uv_curve1`).
    pub uv_curve2: Option<Curve>,
}

/// The optional arguments of [`srf_srf_intersection`] (upstream defaults: try the
/// two-point intersection, no reference point).
#[derive(Debug, Clone, Copy, Default)]
pub struct SrfSrfOptions {
    /// `bOptSkipTwoPntsIntersection`: skip the cheap `sm_TwoPntsIntersection`.
    pub skip_two_pnts_intersection: bool,
    /// `pOptRefPoint`: with neither end point, the curve nearest to this point wins.
    pub ref_point: Option<Point3>,
    /// Not upstream (solidcore-native, off by default): the start direction is the wanted
    /// curve's own heading at the start (its tangent there, not the chord), and only a curve
    /// that leaves the start along it, within the angle tolerance, is taken. A closed
    /// candidate curve between the two points is taken the way round that does
    /// (`closure_ends`), not as the span between the parameters the points drop to; a
    /// candidate with no way between the points that does is passed over, as is a curve the
    /// surface/plane and two-point tracers give that does not, and with no candidate left the
    /// intersection fails ([`BlendFailure::SrfSrfHeadingNotFollowed`]) rather than build
    /// another curve.
    /// Only for a caller that has that heading: most pass
    /// the chord `end - start`, which heads along a circle's arc only where it is shorter than
    /// a half turn, and upstream's span is then the right curve, also a longer arc.
    pub closed_by_start_direction: bool,
    /// Not upstream (solidcore-native, with `closed_by_start_direction`): the heading tells
    /// only the side the curve leaves its start on (a positive dot product with it), not its
    /// tangent within the angle tolerance. The two ways round a closed curve leave the start in
    /// opposite directions, so the side tells them apart, and a curve approximated to the
    /// intersection's tolerance keeps it where its tangent may stray past that angle. A curve
    /// cut at a closed surface's seam is joined across it as without a heading (#21416), and
    /// kept only where the joined curve leaves on that side. For a caller whose heading is
    /// exact but whose curve may be approximated (an End's cap edge, `calc_end_cap_edges`).
    pub heading_side_only: bool,
}

/// One candidate curve of the selection loop.
struct Candidate {
    curve_3d: Curve,
    uv_curve1: Option<Curve>,
    uv_curve2: Option<Curve>,
    /// Not upstream: where the curve runs through a closed candidate's closure
    /// (`through_closure`), the closure's point; `None` otherwise.
    through: Option<Point3>,
}

/// `sm_SrfSrfIntersection`: the intersection curve of two surfaces through `start`
/// (and `end`, when given). Planes go to the analytic plane intersector; otherwise,
/// with a start point and direction, `sm_TwoPntsIntersection` is tried (its failure is
/// no answer) and accepted when it has no end point to meet or both its ends lie within
/// `100 * approx_tol` of the points; otherwise the general surface/surface intersector
/// runs. Of the candidate curves through the given points (trimmed to them and
/// oriented from `start` to `end` when both are given) the one closest to
/// `ref_point` (only with neither point), else the longest, wins; missing UV curves
/// are made with `DropCurve`.
///
/// # Errors
///
/// `SM_ERR` when no candidate passes; `SM_ERR_NULL_POINTER` for a best curve of a kind
/// not derived from `SmBSplineCurve`; those of the general intersector, the drops,
/// trims, reversals and evaluations; [`SolidError::Unported`] from
/// `sm_TwoPntsIntersection`.
#[allow(clippy::too_many_arguments)] // one upstream routine
pub fn srf_srf_intersection(
    k: &Kernel,
    start: Option<Point3>,
    end: Option<Point3>,
    opt_dir: Option<&mut Vec3>,
    opt_end_dir: Option<Vec3>,
    surf1: &Surface,
    surf2: &Surface,
    approx_tol: f64,
    angle_tol: f64,
    opts: SrfSrfOptions,
) -> Result<SrfSrfCurves> {
    srf_srf_intersection_with_context(
        k,
        start,
        end,
        opt_dir,
        opt_end_dir,
        surf1,
        surf2,
        approx_tol,
        angle_tol,
        opts,
        None,
    )
}

/// Not upstream (solidcore-native): how a candidate curve of `sm_SrfSrfIntersection` that is
/// closed runs between the given start and end points ([`closure_ends`]).
#[derive(Debug, Clone, Copy, PartialEq)]
enum ClosureEnds {
    /// Over the span between these parameters of the start and the end, as upstream trims.
    Span(f64, f64),
    /// From the start's parameter to the end's the other way round, through the curve's
    /// closure ([`through_closure`]).
    Through(f64, f64),
}

/// Not upstream (solidcore-native, `SrfSrfOptions::closed_by_start_direction`): the wanted
/// curve's own heading at its start, `dir`, and the cosine of the intersection's angle
/// tolerance, `cos_tol`.
#[derive(Debug, Clone, Copy)]
struct Heading {
    dir: Vec3,
    cos_tol: f64,
}

impl Heading {
    /// Whether a curve whose tangent at the start is `tangent` leaves the start along the
    /// heading: within the angle tolerance of it, and at a positive dot product whatever the
    /// tolerance. A zero vector, and NaN, do not: every comparison with NaN fails.
    fn along(self, tangent: Vec3) -> bool {
        let d = tangent.dot(self.dir);
        d > 0.0 && d >= self.cos_tol * tangent.length() * self.dir.length()
    }
}

/// Not upstream (solidcore-native, with `SrfSrfOptions::closed_by_start_direction`): how the
/// candidate `curve`, closed over `ivl`, runs between the given start and end `points`
/// (dropped to `params`) when it leaves the start along `heading`, the curve's own tangent
/// there ([`Heading::along`]), not the chord. `sm_SrfSrfIntersection` trims between the two
/// parameters as they came, which can take the curve the other way round, through its far
/// side (a cap edge along a boss's foot circle from inside the boss face to the vertex at the
/// boss's seam: the circle's parameter starts at the seam). Two cases:
/// - a point at the curve's closure has two parameters, the ends of `ivl`, and the drop gives
///   either: of the parameters each point has, the pair whose span leaves the start along
///   the heading is taken ([`ClosureEnds::Span`]);
/// - with neither point at the closure, the curve that leaves the start along the heading may
///   run through the closure: the span's tangent at the start points against it
///   ([`ClosureEnds::Through`]).
///
/// The span as dropped is kept when it leaves along the heading and when the two points
/// coincide (a whole closed curve or a point, which the closure cannot tell apart). `None`
/// when no way between the points leaves along it: the span of a curve that is not closed
/// does not, or no alternative of a closed one does; the candidate is then not the curve the
/// heading belongs to. The two ways round a closed curve leave the start in opposite
/// directions, so where the heading is the curve's own tangent exactly one of them leaves
/// along it, whatever the angle between the points.
///
/// # Errors
/// Those of the closure test and the evaluations; a [`BlendFailure::Defect`] for an
/// evaluation without the tangent.
fn closure_ends(
    k: &Kernel,
    curve: &Curve,
    ivl: &Extent1d,
    points: [Point3; 2],
    params: [f64; 2],
    heading: Heading,
    tol: f64,
) -> Result<Option<ClosureEnds>> {
    let [start, end] = points;
    let dropped = ClosureEnds::Span(params[0], params[1]);
    if start.distance(end) <= tol {
        return Ok(Some(dropped));
    }
    let closed = curve.is_closed(k, ivl, tol)?;
    let closure = curve.evaluate_point(k, ivl.min())?;
    let at_closure = [start, end].map(|p| p.distance(closure) <= tol);
    let choices = |at: bool, param: f64| {
        if at {
            [
                param,
                if param - ivl.min() <= ivl.max() - param {
                    ivl.max()
                } else {
                    ivl.min()
                },
            ]
        } else {
            [param, param]
        }
    };
    // the tangent at `from` towards `to` (`None` for an empty span)
    let towards = |from: f64, to: f64| -> Result<Option<Vec3>> {
        if from == to {
            return Ok(None);
        }
        let pv = curve.evaluate(k, from, 1, to < from, true)?;
        // (an evaluation with one derivative gives it: a defect otherwise)
        let tangent = pv
            .get(1)
            .copied()
            .ok_or_else(|| defect(OP_SRF_SRF, SHORT_EVALUATION))?;
        Ok(Some(if to > from { tangent } else { -tangent }))
    };
    let as_dropped = towards(params[0], params[1])?;
    if as_dropped.is_some_and(|t| heading.along(t)) {
        return Ok(Some(dropped));
    }
    if !closed {
        return Ok(None);
    }
    let [start_at, end_at] = at_closure;
    if start_at || end_at {
        for from in choices(start_at, params[0]) {
            for to in choices(end_at, params[1]) {
                if towards(from, to)?.is_some_and(|t| heading.along(t)) {
                    return Ok(Some(ClosureEnds::Span(from, to)));
                }
            }
        }
        return Ok(None);
    }
    // the way through the closure leaves the start against the span's tangent
    if as_dropped.is_some_and(|t| heading.along(-t)) {
        return Ok(Some(ClosureEnds::Through(params[0], params[1])));
    }
    Ok(None)
}

/// Not upstream (solidcore-native, with `SrfSrfOptions::closed_by_start_direction`): whether
/// `curve` leaves its natural start along `heading` ([`Heading::along`]).
///
/// # Errors
/// Those of the evaluation; a [`BlendFailure::Defect`] for one without the tangent.
fn leaves_along(k: &Kernel, curve: &Curve, heading: Heading) -> Result<bool> {
    let ivl = curve.natural_interval();
    let pv = curve.evaluate(k, ivl.min(), 1, false, true)?;
    // (an evaluation with one derivative gives it: a defect otherwise)
    let tangent = pv
        .get(1)
        .copied()
        .ok_or_else(|| defect(OP_SRF_SRF, SHORT_EVALUATION))?;
    Ok(heading.along(tangent))
}

/// Not upstream (solidcore-native): the curve from parameter `from` to `to` of `curve`, closed
/// over `ivl` (neither at its closure), the way round through the closure: the pieces from the
/// greater of the two to the interval's end and from its start to the lesser, joined as one
/// B-spline curve, and reversed when it runs from the lesser. Its UV curves are made by
/// `DropCurve` as missing ones are; on a surface whose seam it crosses there is none.
///
/// # Errors
/// [`BlendFailure::IntersectionCurveNotBSpline`] for a curve of a kind not derived from
/// `SmBSplineCurve`;
/// those of the trims, the join and the reversal.
fn through_closure(k: &Kernel, curve: &Curve, ivl: &Extent1d, from: f64, to: f64) -> Result<Curve> {
    let (high, low) = if from > to { (from, to) } else { (to, from) };
    let piece = |min: f64, max: f64| -> Result<BSplineCurve> {
        let mut part = curve.clone();
        let mut span = Extent1d::from_min_max(min, max);
        part.trim(k, &mut span, TrimMode::Notify)?;
        // (a trimmed piece keeps the candidate's kind, a B-spline curve's: a defect otherwise)
        b_spline_base(&part).cloned().ok_or_else(|| {
            SolidError::blend(
                OP_SRF_SRF,
                BlendFailure::IntersectionCurveNotBSpline {
                    kind: part.type_string(),
                },
            )
        })
    };
    let mut pieces = [piece(high, ivl.max())?, piece(ivl.min(), low)?];
    let mut joined = Curve::from(BSplineCurve::create_by_joining(&mut pieces, None)?);
    if from < to {
        let span = joined.natural_interval();
        let _ = joined.reverse_parameterization(k, &span)?;
    }
    Ok(joined)
}

/// Not upstream (solidcore-native, with [`through_closure`]): whether `surface` is closed over
/// `domain` in a direction whose seam holds the closure's point `closure` (a curve run through
/// its closure crosses that seam there, so on that surface it has no one UV curve): for each
/// closed direction, the point dropped onto the surface and moved along that direction to the
/// domain's start lies within `tol` of it. `false` for no closure, for a surface closed in
/// neither direction, for a point the surface does not take and where the distance is not a
/// number.
///
/// # Errors
/// Those of the closure tests, the drop (but its not finding the point) and the evaluations.
fn on_closed_seam(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    closure: Option<Point3>,
    tol: f64,
) -> Result<bool> {
    let Some(closure) = closure else {
        return Ok(false);
    };
    let closed_u = surface
        .is_closed(k, domain, SurfParamType::U, None, false)?
        .0;
    let closed_v = surface
        .is_closed(k, domain, SurfParamType::V, None, false)?
        .0;
    if !closed_u && !closed_v {
        return Ok(false);
    }
    let dropped =
        surface.drop_point::<NoObject>(k, closure, domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(false);
    }
    let uv = dropped.result_uv;
    for (closed, seam) in [
        (closed_u, Point2::new(domain.u_interval().min(), uv.y)),
        (closed_v, Point2::new(uv.x, domain.v_interval().min())),
    ] {
        if closed && surface.evaluate_point(k, seam)?.distance(closure) <= tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (solidcore-native, #37198): the piece from the first of `ends` to the second of
/// a side of one surface's domain, where it lies on the other surface: both ends are within
/// `tol` of it, and its UV curves on the two surfaces are proved to follow it within `tol`
/// ([`trim_same_parameter_gap_bound_within`]). `None` where no side is.
///
/// # Errors
/// Those of the drops, the evaluations and the curves.
fn curve_along_a_side(
    k: &Kernel,
    surfaces: [(&Surface, &Extent2d); 2],
    ends: [Point3; 2],
    tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    let [start, end] = ends;
    let length = start.distance(end);
    if length <= tol {
        return Ok(None);
    }
    let span = Extent1d::from_min_max(0.0, length);
    let [first, second] = surfaces;
    for (own_first, (own, own_domain), (other, other_domain)) in
        [(true, first, second), (false, second, first)]
    {
        let mut uvs = [Point2::new(0.0, 0.0); 2];
        for (uv, p) in uvs.iter_mut().zip(ends) {
            let d = own.drop_point::<NoObject>(k, p, own_domain, &DropPointOptions::default())?;
            if !d.success {
                return Ok(None);
            }
            *uv = d.result_uv;
        }
        let (min, max) = (own_domain.min(), own_domain.max());
        for (along_u, side) in [(true, min.y), (true, max.y), (false, min.x), (false, max.x)] {
            let [from, to] = uvs.map(|uv| {
                if along_u {
                    Point2::new(uv.x, side)
                } else {
                    Point2::new(side, uv.y)
                }
            });
            if own.evaluate_point(k, from)?.distance(start) > tol
                || own.evaluate_point(k, to)?.distance(end) > tol
            {
                continue;
            }
            let mut on_own = BSplineCurve::create_line_segment(
                2,
                Point3::new(from.x, from.y, 0.0),
                Point3::new(to.x, to.y, 0.0),
            )?;
            on_own.scale_knot_vector(span.min(), span.max())?;
            let on_own = Curve::from(on_own);
            let Some((curve, _)) = extract_iso_curve(k, own, own_domain, &on_own, &span, tol)?
            else {
                continue;
            };
            let Some(on_other) = surface_drop_curve(k, other, other_domain, &curve, &span, tol)?
                .into_iter()
                .next()
            else {
                continue;
            };
            let follows = |surface: &Surface, uv: &Curve| -> Result<bool> {
                Ok(trim_same_parameter_gap_bound_within(
                    k,
                    surface,
                    &curve,
                    uv,
                    [span.min(), span.max()],
                    0.0,
                    [tol, tol],
                    None,
                )?
                .is_some_and(|gap| gap <= tol))
            };
            if !is_b_spline_kind(&curve)
                || !is_b_spline_kind(&on_other)
                || !follows(own, &on_own)?
                || !follows(other, &on_other)?
            {
                continue;
            }
            let (uv1, uv2) = if own_first {
                (on_own, on_other)
            } else {
                (on_other, on_own)
            };
            return Ok(Some(SrfSrfCurves {
                curve_3d: Some(curve),
                uv_curve1: Some(uv1),
                uv_curve2: Some(uv2),
            }));
        }
    }
    Ok(None)
}

/// Not upstream (solidcore-native, tangency-labs/solidcraft#41032): `surface` continued as
/// itself by `tol` past each side of its domain that the foot of one of `ends` lies on, over
/// the same parameters, with its domain; `None` where no foot does, an end is `tol` or more
/// from the surface, or a side does not continue. A round is not continued: its rails are its
/// sides, and the ends lie on them. The feet are off the sides of the result.
///
/// # Errors
/// Those of the drops and the continuation.
fn past_the_sides_at_ends(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    ends: [Point3; 2],
    tol: f64,
) -> Result<Option<(Surface, Extent2d)>> {
    if matches!(surface.kind(), SurfaceKind::ProceduralBlend(_)) {
        return Ok(None);
    }
    // (a copy no face owns: the drop onto a face's own surface wants the face)
    let surface = &surface.clone();
    let on_side = EFF_ZERO * (1.0 + domain.max_dimension()) * 100.0;
    let mut sides: Vec<BoxSide> = Vec::new();
    for p in ends {
        let d = surface.drop_point::<NoObject>(k, p, domain, &DropPointOptions::default())?;
        if !d.success || d.gap >= tol {
            return Ok(None);
        }
        for side in BoxSide::ALL {
            let across = if side.is_u() {
                d.result_uv.x
            } else {
                d.result_uv.y
            };
            if (across - side.at(domain)).abs() <= on_side && !sides.contains(&side) {
                sides.push(side);
            }
        }
    }
    if sides.is_empty() {
        return Ok(None);
    }
    let grown = surface.extended_sides_keeping_parameters(k, &sides, Continuity::Natural, tol)?;
    let extended = |i: usize| matches!(grown.sides.get(i), Some(SideExtension::Extended(_)));
    let all = BoxSide::ALL
        .iter()
        .enumerate()
        .all(|(i, side)| extended(i) || !sides.contains(side));
    if grown.source > 0.0 || !all {
        return Ok(None);
    }
    let domain = grown.surface.natural_uv_domain_with_nurb(k)?;
    Ok(Some((grown.surface, domain)))
}

/// The parts [`held_to_domain`] cuts a span in: an eighth of a span brings the control points a
/// sixty-fourth of their distance from the curve, or nearer.
const HELD_SPAN_PARTS: u32 = 8;

/// Not upstream (solidcore-native, tangency-labs/solidcraft#41032): the UV curve `uv` held to
/// `domain`: each control point past a side is put on it, so the curve is inside the domain.
/// The control points stand further off the curve than the curve is past the side, so knots are
/// put into the spans they shape first, for them to move the curve by little more than that.
/// `None` for a curve that is not a spline.
///
/// # Errors
/// Those of the knots and the control points.
fn held_to_domain(uv: &Curve, domain: &Extent2d) -> Result<Option<Curve>> {
    let form = ControlPointForm::EuclideanRational;
    let mut held = uv.clone();
    let Some(net) = b_spline_base_mut(&mut held) else {
        return Ok(None);
    };
    let past = |net: &BSplineCurve| -> Result<Vec<(usize, Point2, f64)>> {
        let mut past = Vec::new();
        for i in 0..net.control_points()?.len() {
            let (p, weight) = net.control_point(form, i)?;
            let on = domain.clamp_point(Point2::new(p.x, p.y));
            if on.x != p.x || on.y != p.y {
                past.push((i, on, weight));
            }
        }
        Ok(past)
    };
    let outside = past(net)?;
    if outside.is_empty() {
        return Ok(Some(held));
    }
    // (the span that ends the first `last + 1` knots is shaped by the control points
    // `last - degree` to `last`)
    let degree = net.degree()?;
    let (knots, multiplicities) = net.knots(None)?;
    let mut cuts = Vec::new();
    let mut count = 0;
    for ((from, to), multiplicity) in knots.iter().zip(knots.iter().skip(1)).zip(multiplicities) {
        count += multiplicity;
        let shapes = |i: usize| i < count && i + degree + 1 >= count;
        if outside.iter().any(|&(i, ..)| shapes(i)) {
            let span = Extent1d::from_min_max(*from, *to);
            for part in 1..HELD_SPAN_PARTS {
                cuts.push(span.evaluate(f64::from(part) / f64::from(HELD_SPAN_PARTS)));
            }
        }
    }
    net.insert_knots(&cuts)?;
    let to = if net.is_rational()? {
        form
    } else {
        ControlPointForm::NonRational
    };
    for (i, on, weight) in past(net)? {
        net.set_control_point(to, i, Point3::new(on.x, on.y, 0.0), weight)?;
    }
    Ok(Some(held))
}

/// Not upstream (solidcore-native, tangency-labs/solidcraft#41032): the intersection curve
/// between `ends` where one of them lies beside a side of a surface's domain, within `tol` of
/// it. The curve is cut off where it crosses that side, and where it runs up to the end along
/// the side, as the end of a round does along the face its rail runs on, that is well before the
/// end: a curvature round's section leaves the side with the cube of the distance, so a side
/// 7e-8 beside the end cuts off the last 0.014. The surfaces are continued as themselves by `tol`
/// past such a side ([`past_the_sides_at_ends`]) and intersected again, and the UV curves are
/// held to the surfaces' own domains ([`held_to_domain`]), where they are proved to follow the
/// curve within `tol` ([`trim_same_parameter_gap_bound_within`]). `None` where neither surface
/// continues, or the curve is not between the ends still. The search for the continued surfaces
/// comes back here with no end on a side, so it goes no deeper.
///
/// # Errors
/// Those of the continuations and of [`srf_srf_intersection`].
#[allow(clippy::too_many_arguments)]
fn curve_past_a_side(
    k: &Kernel,
    surfaces: [(&Surface, &Extent2d); 2],
    ends: [Point3; 2],
    start_dir: Option<Vec3>,
    end_dir: Option<Vec3>,
    tol: f64,
    angle_tol: f64,
    opts: SrfSrfOptions,
) -> Result<Option<SrfSrfCurves>> {
    let [start, end] = ends;
    // (a curve between two points: ends that coincide are no such curve)
    if start.distance(end) <= tol {
        return Ok(None);
    }
    let [(first, domain1), (second, domain2)] = surfaces;
    let past = |surface, domain| {
        ignored(past_the_sides_at_ends(k, surface, domain, ends, tol)).map(Option::flatten)
    };
    let (grown1, grown2) = (past(first, domain1)?, past(second, domain2)?);
    if grown1.is_none() && grown2.is_none() {
        return Ok(None);
    }
    // (copies no face owns: there is no face to ask for the faces' own surfaces here)
    let (own1, own2) = (first.clone(), second.clone());
    let mut dir = start_dir;
    let curves = srf_srf_intersection(
        k,
        Some(start),
        Some(end),
        dir.as_mut(),
        end_dir,
        grown1.as_ref().map_or(&own1, |(s, _)| s),
        grown2.as_ref().map_or(&own2, |(s, _)| s),
        tol,
        angle_tol,
        SrfSrfOptions {
            skip_two_pnts_intersection: true,
            ..opts
        },
    )?;
    let Some(curve) = curves.curve_3d else {
        return Ok(None);
    };
    let span = curve.natural_interval();
    let mut on_own = Vec::new();
    for (uv, surface, domain, grown) in [
        (curves.uv_curve1, first, domain1, grown1.is_some()),
        (curves.uv_curve2, second, domain2, grown2.is_some()),
    ] {
        let Some(uv) = uv else {
            return Ok(None);
        };
        if !grown {
            on_own.push(uv);
            continue;
        }
        let Some(held) = held_to_domain(&uv, domain)? else {
            return Ok(None);
        };
        let gap = trim_same_parameter_gap_bound_within(
            k,
            surface,
            &curve,
            &held,
            [span.min(), span.max()],
            0.0,
            [tol, tol],
            None,
        )?;
        if !gap.is_some_and(|gap| gap <= tol) {
            return Ok(None);
        }
        on_own.push(held);
    }
    let mut on_own = on_own.into_iter();
    Ok(Some(SrfSrfCurves {
        curve_3d: Some(curve),
        uv_curve1: on_own.next(),
        uv_curve2: on_own.next(),
    }))
}

/// Not upstream (solidcore-native, #21416): the intersection curve `traced` from the start,
/// which stopped at `stop` on the seam of a surface closed there (a trace runs within its
/// surfaces' domains, and a closed surface's domain ends at its seam), run on across that seam
/// to `end`: the rest is traced from `stop` again, taken on the side of the seam that `end`
/// lies nearer (the seam's other side, a short end curve), and the two pieces are joined. On the surface whose seam the curve crosses its UV image is no one curve on the
/// surface's domain: it has none there, as a curve run through a closed candidate's closure
/// has none (`on_closed_seam`); on the other surface its UV curve is the joined curve dropped
/// onto it. `None` where `stop` is not on such a seam, where the rest is not traced, or where it
/// does not run from `stop` to `end`: the curve is then a candidate as it was.
///
/// A `stop` within `100 * approx_tol` of `end` is where the trace reached `end`, and the answer
/// is `None`, unless the caller found the trace stopped short of `end` at the seam
/// (`short_of_end`, [`stops_short_at_seam`], solidcraft#27122). Then the rest is traced and
/// joined as above, however short it is.
///
/// Not the #21416 case (#26203): a trace that never left the start, because the start lies on
/// the seam and was taken on the side away from `end` (a split face's edge on a cone's seam,
/// the trace leaving the domain at once). It has no direction of its own: the rest is traced
/// from the start along the caller's `start_dir`, on the seam's side `end` lies nearer, and is
/// the whole curve, with its UV curves on both surfaces (it does not cross the seam). A trace
/// short of `end` (`short_of_end`) never left its start only where it starts at `stop`, within
/// `approx_tol`: a trace from a start just before the seam to it (both ends within
/// `100 * approx_tol` of the seam) has a piece of its own, which is joined to the rest.
///
/// # Errors
/// Those of the seam tests, the evaluations, the join and the drop.
#[allow(clippy::too_many_arguments)]
fn on_across_closed_seam(
    k: &Kernel,
    traced: &Curve,
    stop: Point3,
    end: Point3,
    short_of_end: bool,
    start_dir: Vec3,
    end_dir: Option<Vec3>,
    surfaces: [(&Surface, &Extent2d); 2],
    ssi_tol: f64,
    approx_tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    let near = 100.0 * approx_tol;
    if !short_of_end && stop.distance(end) < near {
        return Ok(None);
    }
    let [(surf1, domain1), (surf2, domain2)] = surfaces;
    let Some(crossed) = crossed_seam(k, stop, surfaces, approx_tol)? else {
        return Ok(None);
    };
    let ivl = traced.natural_interval();
    // a trace that stopped where it started has no piece to run on from (solidcraft#27122:
    // short of a near end, only one that starts at the stop itself)
    let started_at = traced.evaluate_point(k, ivl.min())?.distance(stop);
    let from_start = if short_of_end {
        started_at <= approx_tol
    } else {
        started_at < near
    };
    let dir = if from_start {
        start_dir
    } else {
        traced
            .evaluate(k, ivl.max(), 1, true, true)?
            .get(1)
            .copied()
            .ok_or_else(|| defect(OP_SRF_SRF, SHORT_EVALUATION))?
    };
    let Ok(dir) = dir.unitize() else {
        return Ok(None);
    };
    // the two points on each surface; on the surface whose seam the curve crosses, `stop` on
    // the seam's side the rest runs to `end` from (the side nearer `end`)
    let mut uvs = [[Point2::new(0.0, 0.0); 2]; 2];
    for (slot, ((surface, domain), crosses)) in
        uvs.iter_mut().zip(surfaces.into_iter().zip(crossed))
    {
        let mut dropped = [Point2::new(0.0, 0.0); 2];
        for (uv, p) in dropped.iter_mut().zip([stop, end]) {
            let d = surface.drop_point::<NoObject>(k, p, domain, &DropPointOptions::default())?;
            if !d.success || surface.evaluate_point(k, d.result_uv)?.distance(p) > near {
                return Ok(None);
            }
            *uv = d.result_uv;
        }
        if crosses {
            let [at, to] = &mut dropped;
            for (param, along_u) in [(SurfParamType::U, true), (SurfParamType::V, false)] {
                if !surface.is_closed(k, domain, param, None, false)?.0 {
                    continue;
                }
                let (lo, hi) = if along_u {
                    (domain.u_interval().min(), domain.u_interval().max())
                } else {
                    (domain.v_interval().min(), domain.v_interval().max())
                };
                let seam = if along_u {
                    Point2::new(lo, at.y)
                } else {
                    Point2::new(at.x, lo)
                };
                if surface.evaluate_point(k, seam)?.distance(stop) > approx_tol {
                    continue;
                }
                let toward = if along_u { to.x } else { to.y };
                let side = if toward - lo <= hi - toward { lo } else { hi };
                if along_u {
                    at.x = side;
                } else {
                    at.y = side;
                }
            }
        }
        *slot = dropped;
    }
    let [uvs1, uvs2] = &uvs;
    let Some(pi) = ignored(surf1.point_based_surface_intersect(
        k,
        domain1,
        surf2,
        domain2,
        uvs1,
        uvs2,
        [false, false],
        [Some(dir), end_dir],
        Some(ssi_tol),
        Some(PI / 6.0),
    ))?
    else {
        return Ok(None);
    };
    let Some(rest) = pi.curve_3d else {
        return Ok(None);
    };
    let rest_ivl = rest.natural_interval();
    if rest.evaluate_point(k, rest_ivl.min())?.distance(stop) >= near
        || rest.evaluate_point(k, rest_ivl.max())?.distance(end) >= near
    {
        return Ok(None);
    }
    if from_start {
        return Ok(Some(SrfSrfCurves {
            curve_3d: Some(rest),
            uv_curve1: pi.surface1_uv_curve,
            uv_curve2: pi.surface2_uv_curve,
        }));
    }
    joined_across_seam(k, [traced, &rest], crossed, surfaces, approx_tol)
}

/// Not upstream (solidcore-native, #21416): which of the two `surfaces` is closed with its
/// seam through `at` (`on_closed_seam`), where exactly one is: a curve crossing that seam at
/// `at` has no UV curve on it, and its UV curve on the other surface is whole. `None` where
/// neither or both are.
///
/// # Errors
/// Those of the seam tests.
fn crossed_seam(
    k: &Kernel,
    at: Point3,
    surfaces: [(&Surface, &Extent2d); 2],
    tol: f64,
) -> Result<Option<[bool; 2]>> {
    let crossed = seams_through(k, at, surfaces, tol)?;
    let [on1, on2] = crossed;
    Ok((on1 != on2).then_some(crossed))
}

/// Not upstream (solidcore-native): for each of the two `surfaces`, whether it is closed with its
/// seam through `at` ([`on_closed_seam`]).
///
/// # Errors
/// Those of the seam tests.
fn seams_through(
    k: &Kernel,
    at: Point3,
    surfaces: [(&Surface, &Extent2d); 2],
    tol: f64,
) -> Result<[bool; 2]> {
    let [(surf1, domain1), (surf2, domain2)] = surfaces;
    Ok([
        on_closed_seam(k, surf1, domain1, Some(at), tol)?,
        on_closed_seam(k, surf2, domain2, Some(at), tol)?,
    ])
}

/// Not upstream (solidcore-native, solidcraft#27122): whether a trace of the intersection of
/// `surfaces` that stopped at `stop` stopped there only because it reached the seam of one of
/// them ([`crossed_seam`]), its domain's side, while `end` lies off that seam
/// ([`on_closed_seam`], both within `tol`): the curve then has a piece still to run across the
/// seam to `end`, however near `end` the seam passes. A trace stops at a closed surface's seam
/// wherever the curve crosses it; that `end` lies within the trace's end allowance
/// (`100 * tol`) of that point does not make it the curve's end (a round's end on a cone that
/// crosses the cone's seam 0.0033 from the rail's end, solidcraft#27122, was taken whole and
/// its edge stopped short of its vertex).
///
/// `false` where `stop` is on no such seam or on both surfaces' seams, and where `end` is on
/// the seam too. Also `false` where that surface does not take `end` (its drop fails or lands
/// more than `100 * tol` from it), and where `stop` is a point the seam's closed direction
/// shrinks to (a cone's apex, a sphere's pole: every point of that direction is on the seam
/// there, so the trace did not stop at the domain's side). The trace is then the curve, as
/// before.
///
/// # Errors
/// Those of the seam tests, the drops and the evaluations.
fn stops_short_at_seam(
    k: &Kernel,
    stop: Point3,
    end: Point3,
    surfaces: [(&Surface, &Extent2d); 2],
    tol: f64,
) -> Result<bool> {
    let Some(crossed) = crossed_seam(k, stop, surfaces, tol)? else {
        return Ok(false);
    };
    for ((surface, domain), crosses) in surfaces.into_iter().zip(crossed) {
        if !crosses {
            continue;
        }
        let dropped =
            surface.drop_point::<NoObject>(k, end, domain, &DropPointOptions::default())?;
        if !dropped.success
            || surface.evaluate_point(k, dropped.result_uv)?.distance(end) > 100.0 * tol
            || at_closed_pole(k, surface, domain, stop, tol)?
            || on_closed_seam(k, surface, domain, Some(end), tol)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (solidcore-native, solidcraft#27122): whether `p` lies where a closed direction
/// of `surface` over `domain` shrinks to one point (a cone's apex, a sphere's pole): the points
/// of that direction's iso-line through `p` a quarter, half and three quarters round from `p`'s
/// own all lie within `tol` of `p`. One of them farther than `tol` proves the iso-line is not
/// one point there; a closed iso-line that only crosses itself at `p` (a figure eight, which
/// meets `p` again halfway round) is not taken for a pole. `false` for a surface closed in
/// neither direction and for a point the surface does not take.
///
/// The kernel's whole-iso-line classifier (`eval::collapse`) reads the evaluator's surfaces
/// (`eval::SurfaceEval`), not the kernel surfaces a trace runs on (procedural blends, offsets,
/// revolutions): none of those converts to it here. A point wrongly answered a pole only keeps
/// the trace the whole curve, as before solidcraft#27122 ([`stops_short_at_seam`]).
///
/// # Errors
/// Those of the closure tests, the drop (but its not finding the point) and the evaluations.
fn at_closed_pole(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    p: Point3,
    tol: f64,
) -> Result<bool> {
    let closed_u = surface
        .is_closed(k, domain, SurfParamType::U, None, false)?
        .0;
    let closed_v = surface
        .is_closed(k, domain, SurfParamType::V, None, false)?
        .0;
    if !closed_u && !closed_v {
        return Ok(false);
    }
    let dropped = surface.drop_point::<NoObject>(k, p, domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(false);
    }
    let uv = dropped.result_uv;
    let (u, v) = (domain.u_interval(), domain.v_interval());
    // `x` moved `turn` of the period `hi - lo` on, wrapped back into the domain
    let round = |x: f64, lo: f64, hi: f64, turn: f64| {
        let y = x + turn * (hi - lo);
        if y > hi {
            y - (hi - lo)
        } else {
            y
        }
    };
    for (closed, along_u) in [(closed_u, true), (closed_v, false)] {
        if !closed {
            continue;
        }
        let mut collapsed = true;
        for turn in [0.25, 0.5, 0.75] {
            let at = if along_u {
                Point2::new(round(uv.x, u.min(), u.max(), turn), uv.y)
            } else {
                Point2::new(uv.x, round(uv.y, v.min(), v.max(), turn))
            };
            if surface.evaluate_point(k, at)?.distance(p) > tol {
                collapsed = false;
                break;
            }
        }
        if collapsed {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (solidcore-native, #21416): whether `pieces`, the first ending where the second
/// starts (within `100 * approx_tol`), are one branch of the intersection of `surfaces` run on
/// through their meeting point, proved from the surfaces' definitions:
/// - the meeting point is a regular point of the intersection: the surfaces' normal cones over
///   a ball holding both pieces' ends there and the intersection's points they stand for (each
///   within `approx_tol` of its piece, so the ball is no wider: its radius gives the turn below
///   no more room than the pieces' own fit) prove the surfaces cross, never tangent, at every
///   point of both in it ([`crossing_line_in_ball`]), so no branch point, touch point or
///   tangent curve lies there (docs/ssi.md §4.4, §8 item 7) and the intersection is one smooth
///   curve through it, along `n1 x n2`;
/// - the pieces' tangents there agree in direction along it: the intersection's tangent line
///   lies within the angle of sine `spread` of the crossing line `L` everywhere in the ball, so
///   oriented along `L` it is one direction `T` there; a tangent `t` with `|t . L| > spread |t|`
///   (rounding included) lies within a quarter turn less that angle of `L` or `-L`, so within
///   a quarter turn of `T` or `-T`. Both pieces' tangents on the side of `T`, or both on the
///   side of `-T`, run the branch one way through the point: neither turns back over the other
///   nor runs off across it;
/// - and neither kinks there: the branch's tangent line turns by less than twice the angle of
///   sine `spread` over the ball, so the two tangents, rounding included, are no further apart
///   than that and the kernel's angle tolerance ([`ANG_TOL_RAD`]) for the pieces' own fit.
///
/// `false` where either is not proved: a surface of a kind without a closed-form normal cone,
/// normals parallel or nearly so at the point (a branch point, where both branches end, or a
/// touch point), a piece turning back, a tangent too far across the branch, a kink, or a tangent
/// not finite. The pieces are then not joined, and the search
/// is left as it was.
///
/// # Errors
/// Those of the evaluations.
fn continues_across(
    k: &Kernel,
    pieces: [&Curve; 2],
    surfaces: [(&Surface, &Extent2d); 2],
    approx_tol: f64,
) -> Result<bool> {
    let [first, second] = pieces;
    let [(surf1, _), (surf2, _)] = surfaces;
    // each piece's point and tangent at the meeting point: the first's end, the second's start
    let mut ends = [(Point3::ZERO, Vec3::ZERO); 2];
    for (slot, (piece, at_end)) in ends.iter_mut().zip([(first, true), (second, false)]) {
        let ivl = piece.natural_interval();
        let t = if at_end { ivl.max() } else { ivl.min() };
        let d = piece.evaluate(k, t, 1, at_end, true)?;
        let (Some(&p), Some(&tangent)) = (d.first(), d.get(1)) else {
            return Ok(false);
        };
        *slot = (p, tangent);
    }
    let [(p, t1), (q, t2)] = ends;
    // the ball holds both ends and the intersection's points within `approx_tol` of them, and no
    // more: its spread is the turn allowed below, so a wider ball would pass a kink (#21959 review)
    let radius = (p.distance(q) + approx_tol) * (1.0 + gamma(2));
    if !radius.is_finite() {
        return Ok(false);
    }
    let Some(CrossingLine { line, spread }) = crossing_line_in_ball(surf1, surf2, p, radius) else {
        return Ok(false);
    };
    // the side of the branch's direction a tangent lies on, where its component along the line
    // is beyond the spread and the rounding of the dot product with a unit vector
    let heading = |t: Vec3| {
        let along = t.dot(line);
        let len = t.length();
        (along.is_finite() && len.is_finite() && along.abs() > (spread + gamma(8)) * len)
            .then_some(along > 0.0)
    };
    if !matches!((heading(t1), heading(t2)), (Some(a), Some(b)) if a == b) {
        return Ok(false);
    }
    // the angle between the tangents, read high by its rounding
    let between = det::atan2(t1.cross(t2).length(), t1.dot(t2)) * (1.0 + gamma(8)) + gamma(8);
    let turn = 2.0 * det::asin(spread) + ANG_TOL_RAD;
    Ok(between.is_finite() && between <= turn)
}

/// Not upstream (solidcore-native, #21416): the two pieces of an intersection curve on either
/// side of the seam of one of its surfaces (`crossed`, [`crossed_seam`]), the first ending where
/// the second starts, joined as one B-spline curve. On the surface whose seam it crosses its UV
/// image is no one curve on the surface's domain, so it has none there, as a curve run through
/// a closed candidate's closure has none (`on_closed_seam`): the merge cuts the curve at the
/// seam where it meets the face. On the other surface its UV curve is the joined curve dropped
/// onto it. `None` where the pieces are not proved one curve through their meeting point
/// ([`continues_across`]), where a piece is not a B-spline curve (no curve of the
/// intersectors') or the joined curve does not drop onto that other surface: the pieces then
/// stay what they were.
///
/// # Errors
/// Those of the evaluations, the join and the drop.
fn joined_across_seam(
    k: &Kernel,
    pieces: [&Curve; 2],
    crossed: [bool; 2],
    surfaces: [(&Surface, &Extent2d); 2],
    approx_tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    if !continues_across(k, pieces, surfaces, approx_tol)? {
        return Ok(None);
    }
    let [first, second] = pieces;
    let (Some(first), Some(second)) = (b_spline_base(first), b_spline_base(second)) else {
        return Ok(None);
    };
    let mut pieces = [first.clone(), second.clone()];
    // each piece's parameters as long as the piece, so the joined curve runs on through the
    // seam at about the speed it had (pieces of the intersectors' own parameters can differ
    // in speed many times, and the joined curve's UV images would nearly stop there)
    let mut from = 0.0;
    for piece in &mut pieces {
        let curve = Curve::from(piece.clone());
        let length = curve
            .approximate_length(k, &curve.natural_interval(), 5, false)?
            .0;
        if length.is_nan() || length <= 0.0 {
            return Ok(None);
        }
        piece.edit_parameterization(&Extent1d::from_min_max(from, from + length))?;
        from += length;
    }
    let curve_3d = Curve::from(BSplineCurve::create_by_joining(&mut pieces, None)?);
    let joined_ivl = curve_3d.natural_interval();
    let mut uv = [None, None];
    for (slot, ((surface, domain), crosses)) in uv.iter_mut().zip(surfaces.into_iter().zip(crossed))
    {
        if crosses {
            continue;
        }
        let dropped = surface_drop_curve(k, surface, domain, &curve_3d, &joined_ivl, approx_tol)?;
        let Some(c) = dropped.into_iter().next() else {
            return Ok(None);
        };
        *slot = Some(c);
    }
    let [uv_curve1, uv_curve2] = uv;
    Ok(Some(SrfSrfCurves {
        curve_3d: Some(curve_3d),
        uv_curve1,
        uv_curve2,
    }))
}

/// Not upstream (solidcore-native, #21416): of the general intersection's `candidates`, none
/// through both `start` and `end`, two that are one curve cut at the seam of a closed surface
/// (the intersectors trace within their surfaces' domains, which end at a closed surface's
/// seam): one through `start` with an end on that seam where the other, through `end`, has an
/// end too. The piece of each between its point and the seam, joined ([`joined_across_seam`]).
/// `None` where no two candidates are.
///
/// Also two that are one curve cut on no seam (#36541): the closed form of a plane's section of
/// a sphere or an oblique cylinder is a whole circle or ellipse, and trimmed to the plane's
/// domain it is cut where its own angle starts too, a point of the curve like any other. Its
/// halves are joined the same way, with a UV curve on both surfaces. A point on both surfaces'
/// seams is left as it was.
///
/// # Errors
/// Those of the drops, trims, reversals, the seam tests and the join.
fn candidates_across_seam(
    k: &Kernel,
    candidates: &[Candidate],
    start: Point3,
    end: Point3,
    surfaces: [(&Surface, &Extent2d); 2],
    approx_tol: f64,
) -> Result<Option<SrfSrfCurves>> {
    let near = 100.0 * approx_tol;
    // the piece of `c` from the point `from` to `to`, oriented that way; `None` where either
    // point is not on it or they drop to one parameter
    let piece = |c: &Curve, from: Point3, to: Point3| -> Result<Option<Curve>> {
        let ivl = c.natural_interval();
        let mut params = [0.0; 2];
        for (t, p) in params.iter_mut().zip([from, to]) {
            let d = c.drop_point(
                k,
                &ivl,
                p,
                None,
                approx_tol,
                None,
                SolverOperation::Intersect,
            )?;
            if !d.success {
                return Ok(None);
            }
            *t = d.parameter;
        }
        let [a, b] = params;
        if a == b {
            return Ok(None);
        }
        let mut part = c.clone();
        let mut span = Extent1d::from_min_max(a.min(b), a.max(b));
        part.trim(k, &mut span, TrimMode::Notify)?;
        if a > b {
            let _ = part.reverse_parameterization(k, &span)?;
        }
        Ok(Some(part))
    };
    for (i, a) in candidates.iter().enumerate() {
        let a_ivl = a.curve_3d.natural_interval();
        for t in [a_ivl.min(), a_ivl.max()] {
            let seam = a.curve_3d.evaluate_point(k, t)?;
            if seam.distance(start) < near || seam.distance(end) < near {
                continue;
            }
            let crossed = seams_through(k, seam, surfaces, approx_tol)?;
            if crossed == [true, true] {
                continue;
            }
            for (j, b) in candidates.iter().enumerate() {
                if i == j {
                    continue;
                }
                let b_ivl = b.curve_3d.natural_interval();
                let mut meets = false;
                for u in [b_ivl.min(), b_ivl.max()] {
                    meets |= b.curve_3d.evaluate_point(k, u)?.distance(seam) < near;
                }
                if !meets {
                    continue;
                }
                let (Some(first), Some(second)) = (
                    piece(&a.curve_3d, start, seam)?,
                    piece(&b.curve_3d, seam, end)?,
                ) else {
                    continue;
                };
                if let Some(joined) =
                    joined_across_seam(k, [&first, &second], crossed, surfaces, approx_tol)?
                {
                    return Ok(Some(joined));
                }
            }
        }
    }
    Ok(None)
}

/// The face-aware surface cache context of a [`srf_srf_intersection_with_context`]: the
/// caller's context and the two surfaces' handles in it (a face's surface is named
/// by its face, so its trimmed surface cache is made with the face's boundary, as
/// upstream's `smsurf_GetSurfaceCache` of a face-owned surface does).
pub type SrfSrfContext<'a> = (
    &'a mut dyn SurfaceSolveContext<CacheObject>,
    [Option<CacheObject>; 2],
);

/// [`srf_srf_intersection`] whose general surface/surface intersection runs through the
/// caller's face-aware cache `context` (`None`: as [`srf_srf_intersection`]).
///
/// # Errors
///
/// As [`srf_srf_intersection`], and those of the context's cache preparation.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
pub fn srf_srf_intersection_with_context(
    k: &Kernel,
    start: Option<Point3>,
    end: Option<Point3>,
    opt_dir: Option<&mut Vec3>,
    opt_end_dir: Option<Vec3>,
    surf1: &Surface,
    surf2: &Surface,
    approx_tol: f64,
    angle_tol: f64,
    opts: SrfSrfOptions,
    context: Option<SrfSrfContext<'_>>,
) -> Result<SrfSrfCurves> {
    // SmApproxTol3d dApproxTol: the double converts at the call
    let approx_tol = approx_tol3d(k, approx_tol);
    // the intersection is to `approx_tol`: a blend by its definition whose net's bound is
    // within it evaluates as its net (#2510)
    let _scope = NetScope::within(k, approx_tol);
    // the direction the curve leaves its start in, as given (the two-point intersector
    // below unitises it in place)
    let start_dir = opt_dir.as_deref().copied();
    // Not upstream: the wanted curve's own heading at the start, with
    // `closed_by_start_direction`
    let wanted_heading = start_dir
        .filter(|_| opts.closed_by_start_direction)
        .map(|dir| Heading {
            dir,
            cos_tol: if opts.heading_side_only {
                0.0
            } else {
                det::cos(angle_tol)
            },
        });

    // surface and surf/surf intersection locals
    let mut curves_3d: Vec<Curve> = Vec::new();
    let mut surface1_uv_curves: Vec<Option<Curve>> = Vec::new();
    let mut surface2_uv_curves: Vec<Option<Curve>> = Vec::new();

    let domain1 = surf1.natural_uv_domain_with_nurb(k)?;
    let domain2 = surf2.natural_uv_domain_with_nurb(k)?;
    // GetNaturalUVDomain makes a plane's NURB in place (through a const cast) and keeps
    // it; the port's query does not, so the routine continues on such copies
    let surf1 = &*with_lazy_nurb(surf1);
    let surf2 = &*with_lazy_nurb(surf2);

    let ssi_tol = approx_tol;

    // find intersection endPoints from naturalBoundary/Surface intersections
    let use_surface_edges = [true, true];

    // See if we have analytic cases (their status is ignored)
    let push = |r: Option<(bool, SurfaceIntersection)>,
                swap: bool,
                c3: &mut Vec<Curve>,
                u1: &mut Vec<Option<Curve>>,
                u2: &mut Vec<Option<Curve>>| {
        // A surface of extrusion lying in the plane answers its coincident patch's
        // boundary; that is no section curve, so this search goes on to the paths
        // below as it did when the special case asked for more.
        let r = r.filter(|(_, xs)| {
            !xs.curve_types
                .contains(&crate::surface::surface::p2::TsectCurveType::RegionBoundary)
        });
        if let Some((_, xs)) = r {
            c3.extend(xs.curves_3d);
            if swap {
                u2.extend(xs.surface1_uv_curves);
                u1.extend(xs.surface2_uv_curves);
            } else {
                u1.extend(xs.surface1_uv_curves);
                u2.extend(xs.surface2_uv_curves);
            }
        }
    };
    if let SurfaceKind::Plane(plane) = surf1.kind() {
        // get planar intersection
        // (the plane override's warning was its status, so it drops the result too)
        let r = ignored(
            surf2
                .intersect_with_plane(
                    k,
                    &domain2,
                    plane,
                    &domain1,
                    use_surface_edges,
                    Some(ssi_tol),
                    Some(angle_tol),
                )
                .and_then(stop_on_warning),
        )?;
        push(
            r,
            true,
            &mut curves_3d,
            &mut surface1_uv_curves,
            &mut surface2_uv_curves,
        );
    } else if let SurfaceKind::Plane(plane) = surf2.kind() {
        // get planar intersection
        // (the plane override's warning was its status, so it drops the result too)
        let r = ignored(
            surf1
                .intersect_with_plane(
                    k,
                    &domain1,
                    plane,
                    &domain2,
                    use_surface_edges,
                    Some(ssi_tol),
                    Some(angle_tol),
                )
                .and_then(stop_on_warning),
        )?;
        push(
            r,
            false,
            &mut curves_3d,
            &mut surface1_uv_curves,
            &mut surface2_uv_curves,
        );
    }

    // The fork's sm_SurfacePlaneCurve: a surface and a plane between two given points that lie
    // on both, where they cross: the plane goes on as itself past the face it was made for, so
    // its domain does not end the curve. A flat surface meets the plane in a line, which the
    // analytic intersector gives exactly. Points off a surface, and an end where the surface
    // touches the plane, are met by the intersectors below. A round of touch circles needs it
    // (#2704): its end section leaves the end face's plane, so its side curve is this one.
    let mut plane_curve_fallback = false;
    if curves_3d.is_empty() {
        let plane_first = matches!(surf1.kind(), SurfaceKind::Plane(_));
        if let (Some(start_pnt), Some(end_pnt), true) = (
            start,
            end,
            plane_first != matches!(surf2.kind(), SurfaceKind::Plane(_)),
        ) {
            let (surface, plane) = if plane_first {
                (surf2, surf1)
            } else {
                (surf1, surf2)
            };
            // a curve between two points: ends that coincide are no such curve
            if start_pnt.distance(end_pnt) > approx_tol
                && !surface.is_planar(k, approx_tol)?.is_planar
                && ends_on_both(k, [surf1, surf2], [start_pnt, end_pnt], approx_tol)?
            {
                match surface_plane_curve(
                    k,
                    surface,
                    plane,
                    start_pnt,
                    end_pnt,
                    opt_dir.as_deref().copied(),
                    approx_tol,
                    angle_tol,
                ) {
                    Ok(c) => {
                        // Not upstream: with `closed_by_start_direction`, a curve that does not
                        // leave the start along its heading is passed over (the intersectors below
                        // go on)
                        let headed = match wanted_heading {
                            Some(h) => leaves_along(k, &c.curve_3d, h)?,
                            None => true,
                        };
                        if headed {
                            let (uv1, uv2) = if plane_first {
                                (c.uv_plane, c.uv_surface)
                            } else {
                                (c.uv_surface, c.uv_plane)
                            };
                            return Ok(SrfSrfCurves {
                                curve_3d: Some(c.curve_3d),
                                uv_curve1: Some(uv1),
                                uv_curve2: Some(uv2),
                            });
                        }
                    }
                    // Recoverable plane-curve failures fall back to the intersectors below;
                    // `PlaneCurveLeavesDomain` and non-recoverable errors propagate immediately
                    // so `opt_dir` is never perturbed by a failing fallback.
                    Err(err)
                        if matches!(
                            err.blend_failure(),
                            Some(
                                BlendFailure::PlaneCurveTouches { .. }
                                    | BlendFailure::PlaneCurveEndOff { .. }
                                    | BlendFailure::PlaneCurveStepVanished { .. }
                                    | BlendFailure::PlaneCurveFitCap { .. }
                            )
                        ) =>
                    {
                        plane_curve_fallback = true;
                    }
                    Err(err) => return Err(err),
                }
            }
        }
    }

    // Use two-pts intersector (pOptDir is a required argument of it).
    if curves_3d.is_empty() && !opts.skip_two_pnts_intersection {
        if let (Some(start_pnt), Some(dir)) = (start, opt_dir) {
            // A point that drops onto neither surface is no curve here: the call answers
            // `None`, not an error. Upstream also ignores the call's other statuses (an
            // error here just means that it couldn't find a solution), so the intersector's
            // own failures still mean "no curve" and the search goes on below.
            let mut fallback_dir = *dir;
            let start_dir = *dir;
            let r = ignored(two_pnts_intersection(
                k,
                start_pnt,
                end,
                if plane_curve_fallback {
                    &mut fallback_dir
                } else {
                    dir
                },
                opt_end_dir,
                surf1,
                surf2,
                ssi_tol,
            ))?
            .flatten();
            if let Some(pi) = r {
                if plane_curve_fallback {
                    *dir = fallback_dir;
                }
                // Not upstream: with `closed_by_start_direction`, a curve that does not leave
                // the start along its heading is passed over
                let mut traced = pi.curve_3d;
                if let (Some(c), Some(h)) = (traced.as_ref(), wanted_heading) {
                    if !leaves_along(k, c, h)? {
                        traced = None;
                    }
                }
                if let Some(curve_3d) = traced {
                    let uv1 = pi.surface1_uv_curve;
                    let uv2 = pi.surface2_uv_curve;

                    // skip cases where pEndV was not given
                    let Some(end_pnt) = end else {
                        return Ok(SrfSrfCurves {
                            curve_3d: Some(curve_3d),
                            uv_curve1: uv1,
                            uv_curve2: uv2,
                        });
                    };

                    // Check start and end points vs. given points.
                    let trim_ivl = curve_3d.natural_interval();
                    let p1 = curve_3d.evaluate_point(k, trim_ivl.min())?;
                    let p2 = curve_3d.evaluate_point(k, trim_ivl.max())?;
                    let at_start = p1.distance(start_pnt) < 100.0 * approx_tol;
                    let near_end = p2.distance(end_pnt) < 100.0 * approx_tol;
                    // Not upstream (solidcraft#27122): a trace that stopped on the seam of a
                    // closed surface the end does not lie on stopped at its domain's side, short
                    // of the end however near the end it stopped; it runs on across the seam
                    // below. Asked only of a trace that stopped more than `approx_tol` from the
                    // end (one that reached it is the curve). A seam test that fails, or that
                    // the kernel cannot run (unported), leaves the trace the whole curve, as
                    // before; a cancellation or spent work budget is passed on.
                    let short_at_seam = at_start
                        && near_end
                        && p2.distance(end_pnt) > approx_tol
                        && match stops_short_at_seam(
                            k,
                            p2,
                            end_pnt,
                            [(surf1, &domain1), (surf2, &domain2)],
                            approx_tol,
                        ) {
                            Ok(short) => short,
                            Err(e)
                                if e.is_unported_or_cancelled()
                                    && !matches!(e, SolidError::Unported { .. }) =>
                            {
                                return Err(e)
                            }
                            Err(_) => false,
                        };
                    if at_start && near_end && !short_at_seam {
                        return Ok(SrfSrfCurves {
                            curve_3d: Some(curve_3d),
                            uv_curve1: uv1,
                            uv_curve2: uv2,
                        });
                    }

                    // Not upstream (#21416): a trace from the start stops where it reaches the
                    // seam of a closed surface, its domain's side; the curve runs on across the
                    // seam, traced from the seam's other side to the end
                    if at_start {
                        // (a failure of the continuation leaves the trace a candidate)
                        if let Some(across) = ignored(on_across_closed_seam(
                            k,
                            &curve_3d,
                            p2,
                            end_pnt,
                            short_at_seam,
                            start_dir,
                            opt_end_dir,
                            [(surf1, &domain1), (surf2, &domain2)],
                            ssi_tol,
                            approx_tol,
                        ))?
                        .flatten()
                        {
                            return Ok(across);
                        }
                    }

                    // (#27122) a trace stopped at a seam near the end whose run on across it is
                    // not proved one curve (`joined_across_seam`) is the curve, as before
                    if short_at_seam {
                        return Ok(SrfSrfCurves {
                            curve_3d: Some(curve_3d),
                            uv_curve1: uv1,
                            uv_curve2: uv2,
                        });
                    }

                    // Got a result, but apparently not the whole curve
                    curves_3d.push(curve_3d);
                    surface1_uv_curves.push(uv1);
                    surface2_uv_curves.push(uv2);
                }
            }
        }
    }

    // general surf/surf intersector
    if curves_3d.is_empty() {
        let mut context = context;
        let xs = if let Some((context, handles)) = context.as_mut() {
            surf1.global_surface_intersect_with_context(
                k,
                *handles,
                &mut **context,
                &domain1,
                surf2,
                &domain2,
                [true, true],
                Some(ssi_tol),
                Some(angle_tol),
            )?
        } else {
            surf1.global_surface_intersect(
                k,
                &domain1,
                surf2,
                &domain2,
                [true, true],
                Some(ssi_tol),
                Some(angle_tol),
            )?
        };
        // The plane / extrusion dispatch answers an extrusion lying in the plane with
        // its coincident region's boundary, no section curve (as for the special cases
        // above): the general intersection, as that dispatch ran when the special case
        // asked for more (with its tolerance: the plane's dispatch passes it on, the
        // extrusion's converts it).
        let plane_extrusion = match (surf1.kind(), surf2.kind()) {
            (SurfaceKind::Plane(_), SurfaceKind::SurfOfExtrusion(_)) => Some(Some(ssi_tol)),
            (SurfaceKind::SurfOfExtrusion(_), SurfaceKind::Plane(_)) => {
                Some(Some(approx_tol3d(k, ssi_tol)))
            }
            _ => None,
        };
        let region = xs
            .curve_types
            .contains(&crate::surface::surface::p2::TsectCurveType::RegionBoundary);
        let xs = match plane_extrusion {
            Some(tol) if region => crate::surface::surface::p2::base_global_surface_intersect_in(
                k,
                surf1,
                &domain1,
                surf2,
                &domain2,
                [true, true],
                tol,
                Some(angle_tol),
                context.map(|(solver, handles)| {
                    crate::surface::surface::p1::SurfaceIntersectContext { solver, handles }
                }),
            )?,
            _ => xs,
        };
        curves_3d.extend(xs.curves_3d);
        surface1_uv_curves.extend(xs.surface1_uv_curves);
        surface2_uv_curves.extend(xs.surface2_uv_curves);
    }

    // Check every surf/surf intersection solution
    let mut best_dist = NO_CURVE;
    let mut best_len = NO_CURVE;
    let mut min_dist = BIG_DOUBLE;
    let mut max_len = 0.0;
    let mut candidates: Vec<Candidate> = Vec::new();
    // Not upstream: a candidate through the points was passed over for its heading
    let mut headed_away = false;
    let mut uv1_iter = surface1_uv_curves.into_iter();
    let mut uv2_iter = surface2_uv_curves.into_iter();
    for (crv_index, mut new_3d_curve) in curves_3d.into_iter().enumerate() {
        let mut new_uv_curve1 = uv1_iter.next().flatten();
        let mut new_uv_curve2 = uv2_iter.next().flatten();
        let mut trim_ivl = new_3d_curve.natural_interval();
        let mut param1 = 0.0;
        let mut param2 = 0.0;
        let mut reverse_curves = false;
        let mut success = true;

        // drop StartPoint to curve within dApproxTol
        if let Some(start_pnt) = start {
            let d = new_3d_curve.drop_point(
                k,
                &trim_ivl,
                start_pnt,
                None,
                approx_tol,
                None,
                SolverOperation::Intersect,
            )?;
            success = d.success;
            param1 = d.parameter;
        }

        // drop EndPoint to curve within dApproxTol
        if success {
            if let Some(end_pnt) = end {
                let d = new_3d_curve.drop_point(
                    k,
                    &trim_ivl,
                    end_pnt,
                    None,
                    approx_tol,
                    None,
                    SolverOperation::Intersect,
                )?;
                success = d.success;
                param2 = d.parameter;
            }
        }

        // skip curves that are not close to endPoints (deleted with the others)
        if !success {
            candidates.push(Candidate {
                curve_3d: new_3d_curve,
                uv_curve1: new_uv_curve1,
                uv_curve2: new_uv_curve2,
                through: None,
            });
            continue;
        }

        // Not upstream: on a closed curve, the curve between the points that leaves the start
        // in the start direction, when the caller asks for it (`closure_ends`); a candidate
        // with no way between them that does is passed over as one off the points is
        let mut through = None;
        if let (Some(start_pnt), Some(end_pnt), Some(heading)) = (start, end, wanted_heading) {
            match closure_ends(
                k,
                &new_3d_curve,
                &trim_ivl,
                [start_pnt, end_pnt],
                [param1, param2],
                heading,
                approx_tol,
            )? {
                None => {
                    headed_away = true;
                    candidates.push(Candidate {
                        curve_3d: new_3d_curve,
                        uv_curve1: new_uv_curve1,
                        uv_curve2: new_uv_curve2,
                        through: None,
                    });
                    continue;
                }
                Some(ClosureEnds::Span(from, to)) => (param1, param2) = (from, to),
                Some(ClosureEnds::Through(from, to)) => {
                    // its UV curves are made by `DropCurve` below, as missing ones are
                    let closure = new_3d_curve.evaluate_point(k, trim_ivl.min())?;
                    new_3d_curve = through_closure(k, &new_3d_curve, &trim_ivl, from, to)?;
                    new_uv_curve1 = None;
                    new_uv_curve2 = None;
                    trim_ivl = new_3d_curve.natural_interval();
                    through = Some(closure);
                }
            }
        }

        // when given an endPoint - trim intersection curves to endPoints
        if end.is_some() && through.is_none() {
            // see if intersection curve needs to be reversed
            if param1 > param2 {
                reverse_curves = true;
                std::mem::swap(&mut param1, &mut param2);
            }
            // SetMinMax's status is ignored upstream
            if trim_ivl.set_min_max(param1, param2).is_err() {
                // the interval stays as it was
            }
            new_3d_curve.trim(k, &mut trim_ivl, TrimMode::Notify)?;
            if let Some(c) = new_uv_curve1.as_mut() {
                c.trim(k, &mut trim_ivl, TrimMode::Notify)?;
            }
            if let Some(c) = new_uv_curve2.as_mut() {
                c.trim(k, &mut trim_ivl, TrimMode::Notify)?;
            }
        }

        // when reversing curves - reverse curve parameterizations
        if reverse_curves {
            trim_ivl = new_3d_curve.reverse_parameterization(k, &trim_ivl)?;
            if let Some(c) = new_uv_curve1.as_mut() {
                trim_ivl = c.reverse_parameterization(k, &trim_ivl)?;
            }
            if let Some(c) = new_uv_curve2.as_mut() {
                trim_ivl = c.reverse_parameterization(k, &trim_ivl)?;
            }
        }

        // If no pStartV or pEndV, see if we were given a reference point.
        if start.is_none() && end.is_none() {
            if let Some(ref_point) = opts.ref_point {
                let d = new_3d_curve.drop_point(
                    k,
                    &trim_ivl,
                    ref_point,
                    None,
                    approx_tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                // save the best curve seen - best = closest to reference point
                if d.success && d.distance < min_dist {
                    min_dist = d.distance;
                    best_dist = crv_index;
                }
            }
        }

        // save the best curve seen - best = longest that is close to points
        let crv_len = new_3d_curve
            .approximate_length(k, &new_3d_curve.natural_interval(), 5, false)?
            .0;
        if crv_len > max_len {
            max_len = crv_len;
            best_len = crv_index;
        }
        candidates.push(Candidate {
            curve_3d: new_3d_curve,
            uv_curve1: new_uv_curve1,
            uv_curve2: new_uv_curve2,
            through,
        });
    }

    // error: didn't find a curve within tol of endPoints
    if best_dist == NO_CURVE && best_len == NO_CURVE {
        // Not upstream (#21416, #36541): one curve the intersectors cut at a closed surface's
        // seam, or where a closed section's own angle starts
        // (with a heading only by its side, and kept where the joined curve leaves on it)
        let pairs = wanted_heading.is_none() || opts.heading_side_only;
        if let (Some(start_pnt), Some(end_pnt), true) = (start, end, pairs) {
            // (a failure of the pairing leaves the search empty, as it was)
            if let Some(across) = ignored(candidates_across_seam(
                k,
                &candidates,
                start_pnt,
                end_pnt,
                [(surf1, &domain1), (surf2, &domain2)],
                approx_tol,
            ))?
            .flatten()
            {
                let headed = match (wanted_heading, across.curve_3d.as_ref()) {
                    (Some(h), Some(c)) => leaves_along(k, c, h)?,
                    (Some(_), None) => false,
                    (None, _) => true,
                };
                if headed {
                    return Ok(across);
                }
                headed_away = true;
            }
        }
        // Not upstream: a curve through the points that heads away from the wanted heading is
        // not the curve the caller asked for, and no other is built in its place
        if headed_away {
            return Err(SolidError::blend(
                OP_SRF_SRF,
                BlendFailure::SrfSrfHeadingNotFollowed,
            ));
        }
        // Not upstream (#37198): surfaces that touch along a side of one of them, as a round and
        // the face its rail runs on do. A trace from an end where they are tangent has no way to
        // set out, but the side between the ends is the curve
        if let (Some(start_pnt), Some(end_pnt)) = (start, end) {
            // (a failure leaves the search empty, as it was)
            if let Some(along) = ignored(curve_along_a_side(
                k,
                [(surf1, &domain1), (surf2, &domain2)],
                [start_pnt, end_pnt],
                approx_tol,
            ))?
            .flatten()
            {
                let headed = match (wanted_heading, along.curve_3d.as_ref()) {
                    (Some(h), Some(c)) => leaves_along(k, c, h)?,
                    (Some(_), None) => false,
                    (None, _) => true,
                };
                if headed {
                    return Ok(along);
                }
            }
            // Not upstream (tangency-labs/solidcraft#41032): an end a hair past a side the curve
            // runs up to it along. The search above ends where the curve crosses the side
            // (a failure leaves the search empty, as it was)
            if let Some(past) = ignored(curve_past_a_side(
                k,
                [(surf1, &domain1), (surf2, &domain2)],
                [start_pnt, end_pnt],
                start_dir,
                opt_end_dir,
                approx_tol,
                angle_tol,
                opts,
            ))?
            .flatten()
            {
                return Ok(past);
            }
        }
        return Err(SolidError::blend(
            OP_SRF_SRF,
            BlendFailure::SrfSrfNoCurveThroughEnds {
                candidates: candidates.len(),
            },
        ));
    }

    // arrive here after finding a longest curve within tol of given endPoints; the
    // other solution curves are dropped
    let best_index = if best_dist < NO_CURVE {
        best_dist
    } else {
        best_len
    };
    let best = candidates
        .into_iter()
        .nth(best_index)
        .ok_or_else(|| defect(OP_SRF_SRF, CANDIDATE_INDEX))?;

    // set output (SM_CAST_PTR to SmBSplineCurve)
    if !is_b_spline_kind(&best.curve_3d) {
        return Err(Failure::new(
            OP_SRF_SRF,
            BlendFailure::IntersectionCurveNotBSpline {
                kind: best.curve_3d.type_string(),
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error());
    }
    let curve_3d = best.curve_3d;
    let mut uv_curve1 = best.uv_curve1.filter(is_b_spline_kind);
    let mut uv_curve2 = best.uv_curve2.filter(is_b_spline_kind);
    let trim_ivl = curve_3d.natural_interval();
    // Not upstream: a curve through a closed candidate's closure crosses the seam of a closed
    // surface it lies on (the closure of a plane/cylinder circle is the cylinder's seam), where
    // its UV image is no one curve on the surface's domain: on that surface it has none. Only
    // there: on a surface not closed across the closure's point, a missing UV curve is the
    // drop's failure, as for any other curve (`on_closed_seam`)
    let through = best.through;

    // generate surf1 UVTrimCurve if it's missing (some intersectors don't make them)
    if uv_curve1.is_none() {
        let uv_curves = surface_drop_curve(k, surf1, &domain1, &curve_3d, &trim_ivl, approx_tol)?;
        let first = uv_curves.into_iter().next();
        if first.is_none() && !on_closed_seam(k, surf1, &domain1, through, approx_tol)? {
            return Err(SolidError::blend(
                OP_SRF_SRF,
                BlendFailure::IntersectionCurveHasNoUvCurve { on_second: false },
            ));
        }
        uv_curve1 = first;
    }

    // generate surf2 UVTrimCurve if it's missing
    if uv_curve2.is_none() {
        let uv_curves = surface_drop_curve(k, surf2, &domain2, &curve_3d, &trim_ivl, approx_tol)?;
        let first = uv_curves.into_iter().next();
        if first.is_none() && !on_closed_seam(k, surf2, &domain2, through, approx_tol)? {
            return Err(SolidError::blend(
                OP_SRF_SRF,
                BlendFailure::IntersectionCurveHasNoUvCurve { on_second: true },
            ));
        }
        uv_curve2 = first;
    }

    // all done
    Ok(SrfSrfCurves {
        curve_3d: Some(curve_3d),
        uv_curve1,
        uv_curve2,
    })
}

// ---- fillet vertex calculators -------------------------------------------------------------

/// `(SmFace*)GetPointClassObject()`: the classification object as a face (`None` for
/// `NULL`; another kind of object is [`SolidError::InvalidInput`], upstream casts
/// blindly).
fn as_face(obj: Option<EntityRef>, op: &'static str) -> Result<Option<FaceId>> {
    match obj {
        None => Ok(None),
        Some(EntityRef::Face(f)) => Ok(Some(f)),
        Some(_) => Err(SolidError::invalid_input(
            op,
            "classification object is not a face",
        )),
    }
}

/// `(SmEdgeuse*)GetPointClassObject()`, as [`as_face`].
fn as_edgeuse(obj: Option<EntityRef>, op: &'static str) -> Result<Option<EdgeuseId>> {
    match obj {
        None => Ok(None),
        Some(EntityRef::Edgeuse(eu)) => Ok(Some(eu)),
        Some(_) => Err(SolidError::invalid_input(
            op,
            "classification object is not an edge use",
        )),
    }
}

/// One rail of a corner, to second order at the common vertex: where the filleted edge leaves the
/// vertex (`point`), its unit direction leaving it (`leaving`), the unit direction in the common
/// face from the edge to the rail (`binormal`), the edge's curvature in the face along it
/// (`curvature`, positive where the edge turns towards the rail), the rail's distance from the
/// edge (`offset`) and the edge's tolerance (`tolerance`).
#[derive(Debug, Clone, Copy)]
struct RailAtVertex {
    point: Point3,
    leaving: Vec3,
    binormal: Vec3,
    curvature: f64,
    offset: f64,
    tolerance: f64,
}

impl RailAtVertex {
    /// The rail's point beside the vertex: the edge's point there moved to the rail.
    fn at_vertex(self) -> Point3 {
        self.point + self.binormal * self.offset
    }
}

/// A rail's osculating circle at the vertex in a plane frame, as the generalised circle
/// `k |X - q|^2 - 2 (X - q) . b = 0`: its point at the vertex `q`, the unit normal `b` towards
/// its centre side, its curvature `k` (`0` for a line) and the unit direction it leaves the
/// vertex along (`leaving`).
#[derive(Debug, Clone, Copy)]
struct PlaneRail {
    q: Point2,
    b: Point2,
    k: f64,
    leaving: Point2,
}

impl PlaneRail {
    fn value(self, x: Point2) -> f64 {
        let d = x - self.q;
        self.k * d.dot(d) - 2.0 * d.dot(self.b)
    }
}

/// Where the rails of two rounds meeting at a vertex cross, to second order: each rail is its
/// edge's osculating circle (a line where the edge is straight) offset into the face, the
/// round's contact line with the face for a straight or circular edge on a plane exactly. Of
/// their crossings (two for a circle) the one ahead of the vertex along both rails and nearest
/// their points at the vertex is taken. The other is a ball past an edge's end (#17511) or,
/// where the edges run on tangent at the vertex, behind both. Where no crossing lies ahead
/// along both (a concave corner, whose rails cross behind the vertex, or rails that run on
/// into each other, as round a rim split into arcs) the guess is the midpoint of the rails'
/// points at the vertex, which those rails meet at or next to.
///
/// `closing` is the rail whose round's other face closes to a point at the vertex: its edge
/// and the side edge leave the vertex along one tangent. That round has no face past the
/// vertex to run on along, so the rails cross ahead of the vertex along its rail, where the
/// other round runs on past its edge's end over the side edge (a chamfer's top edge running
/// tangent into a cone's rim). Of two such crossings the nearer is taken; where its rail
/// meets no rail ahead, the midpoint as above.
fn rails_crossing(rails: [RailAtVertex; 2], closing: Option<usize>) -> Point3 {
    let [r0, r1] = rails;
    let mid = (r0.at_vertex() + r1.at_vertex()) * 0.5;
    let origin = r0.point;
    let (eu, ev) = (r0.leaving, r0.binormal);
    let to2 = |w: Vec3| Point2::new(w.dot(eu), w.dot(ev));
    let Some(crossings) = rail_crossings(rails) else {
        return mid;
    };
    let m = to2(mid - origin);
    let wanted = |ahead: [bool; 2]| match closing {
        Some(i) => ahead.get(i).copied().unwrap_or(false),
        None => ahead == [true, true],
    };
    let best = crossings
        .into_iter()
        .flatten()
        .filter(|&(_, ahead)| wanted(ahead))
        .map(|(x, _)| x)
        .min_by(|a, b| a.distance(m).total_cmp(&b.distance(m)));
    match best {
        Some(x) => origin + eu * x.x + ev * x.y,
        None => mid,
    }
}

/// Where the rails of two rounds that meet round the outside of a corner cross, to second
/// order: of [`rail_crossings`]' the one behind the vertex along both rails and nearest their
/// points at the vertex; `None` where they cross behind it nowhere (the inside of a corner).
fn rails_crossing_behind(rails: [RailAtVertex; 2]) -> Option<Point3> {
    let [r0, r1] = rails;
    let (eu, ev) = (r0.leaving, r0.binormal);
    let mid = (r0.at_vertex() + r1.at_vertex()) * 0.5 - r0.point;
    let m = Point2::new(mid.dot(eu), mid.dot(ev));
    rail_crossings(rails)?
        .into_iter()
        .flatten()
        .filter(|&(_, ahead)| ahead == [false, false])
        .map(|(x, _)| x)
        .min_by(|a, b| a.distance(m).total_cmp(&b.distance(m)))
        .map(|x| r0.point + eu * x.x + ev * x.y)
}

/// The crossings of two rails' osculating circles ([`rails_crossing`]) that lie ahead of the
/// vertex along both rails ([`rail_crossings`]).
fn crossings_ahead(rails: [RailAtVertex; 2]) -> Option<[Option<Point2>; 2]> {
    rail_crossings(rails).map(|crossings| {
        crossings.map(|x| x.and_then(|(x, ahead)| (ahead == [true, true]).then_some(x)))
    })
}

/// Not upstream (solidcraft#28112): how far from each rail's point at the vertex the two
/// rails' tangent lines there cross ([`rail_crossings`] of the rails as lines), where they
/// cross behind the vertex along both. The common face turns back at the vertex there (a notch
/// between the two rounded edges: the face's corner is reflex), so neither round ends at its
/// edge's end: each runs on past it, over the continuation of its other face, as far as the
/// other round's rail, and the mitre starts at that crossing. Two equal chamfers of distance
/// `d` on the edges of a notch of angle `a` between planes cross `d / tan(a / 2)` behind the
/// vertex. The lines and not the osculating circles: a face that ends at the vertex (an
/// extruded arc) is continued past it along its tangent, so its rail behind the vertex is
/// that line, and the circles of edges that bend apart stop crossing at a size the rails
/// still cross at (curvatures of 0.2 and 0.39 per mm at 0.14 mm in a notch of 32 degrees).
/// `None` where the lines do not cross behind along both, and where they cross within each
/// edge's tolerance of its rail's point at the vertex: rails that run on into each other meet
/// there, with nothing to run on to. `None` too where the edges leave the vertex along one
/// line: directions that part by no more than the edges' tolerances over the corner's reach
/// (twice the larger offset, as [`rail_crossings`] takes a rail for its tangent line). Such
/// lines are parallel, and the crossing rounding gives them (1e15 mm behind a convex and a
/// concave edge that leave along one tangent, whose rails cross ahead of it) is no place.
fn tangent_lines_crossing_behind(rails: [RailAtVertex; 2]) -> Option<[f64; 2]> {
    let [r0, r1] = rails;
    let reach = 2.0 * r0.offset.max(r1.offset);
    let parting = r0.leaving.cross(r1.leaving).length() * reach;
    if parting <= r0.tolerance + r1.tolerance {
        return None;
    }
    let origin = r0.point;
    let (eu, ev) = (r0.leaving, r0.binormal);
    let crossing = rail_crossings(rails.map(|r| RailAtVertex {
        curvature: 0.0,
        ..r
    }))?
    .into_iter()
    .flatten()
    .find(|&(_, ahead)| ahead == [false, false])
    .map(|(x, _)| origin + eu * x.x + ev * x.y)?;
    let behind = [r0, r1].map(|r| crossing.distance(r.at_vertex()));
    let at_vertex = behind
        .iter()
        .zip([r0, r1])
        .all(|(far, r)| *far <= r.tolerance);
    (!at_vertex).then_some(behind)
}

/// A crossing of two rails, and whether it lies ahead of the vertex along each.
type RailCrossing = (Point2, [bool; 2]);

/// The crossings of two rails' osculating circles ([`rails_crossing`]), each with whether it
/// lies ahead of the vertex along each rail, in the plane frame of the first rail (its edge's
/// direction leaving the vertex and its direction towards the rail, from its edge's point at
/// the vertex); `None` where a rail's offset shrinks it to a point.
///
/// Not upstream (#25628): a rail that bends off its tangent line by no more than its edge's
/// tolerance over the corner's reach (twice the larger offset, as far as upstream's guess
/// steps along each edge) is that line. A straight edge on a B-spline curve evaluates to a
/// curvature of rounding noise (1e-13 or -2e-25 per mm), and as a circle of that curvature
/// its rail met the other rail a second time about `2/k` on, some 1e24 mm away. Where that
/// crossing lay ahead along both rails, [`rails_crossing`] took it instead of the midpoint of
/// a concave corner, and the guess was a point that drops onto no face.
fn rail_crossings(rails: [RailAtVertex; 2]) -> Option<[Option<RailCrossing>; 2]> {
    let [r0, r1] = rails;
    let reach = 2.0 * r0.offset.max(r1.offset);
    let origin = r0.point;
    let (eu, ev) = (r0.leaving, r0.binormal);
    let to2 = |w: Vec3| Point2::new(w.dot(eu), w.dot(ev));
    let plane = |r: RailAtVertex| -> Option<PlaneRail> {
        // the rail's curvature: the edge's over the offset's shrink, its direction reversed
        // where the offset passes the edge's centre (none where it shrinks to a point)
        let shrink = 1.0 - r.curvature * r.offset;
        if shrink == 0.0 {
            return None;
        }
        let leaving = to2(r.leaving) * shrink.signum();
        let k = r.curvature / shrink;
        // within its edge's tolerance of its tangent line over the corner's reach: the line
        let k = if 0.5 * k.abs() * reach * reach <= r.tolerance {
            0.0
        } else {
            k
        };
        Some(PlaneRail {
            q: to2(r.at_vertex() - origin),
            b: to2(r.binormal),
            k,
            leaving,
        })
    };
    let (p0, p1) = (plane(r0)?, plane(r1)?);
    Some(plane_rail_crossings(p0, p1).map(|x| {
        x.filter(|x| x.x.is_finite() && x.y.is_finite()).map(|x| {
            (
                x,
                [
                    (x - p0.q).dot(p0.leaving) > 0.0,
                    (x - p1.q).dot(p1.leaving) > 0.0,
                ],
            )
        })
    }))
}

/// The crossings of two generalised circles in the plane ([`PlaneRail`]): at most two, none
/// for coincident, parallel or apart ones.
fn plane_rail_crossings(a: PlaneRail, b: PlaneRail) -> [Option<Point2>; 2] {
    let cross = |u: Point2, v: Point2| u.x * v.y - u.y * v.x;
    // b.k a - a.k b is linear: X . w = h
    let w = (a.q - b.q) * (a.k * b.k) + a.b * b.k - b.b * a.k;
    let h =
        0.5 * (a.k * b.k * (a.q.dot(a.q) - b.q.dot(b.q))) + b.k * a.q.dot(a.b) - a.k * b.q.dot(b.b);
    if a.k == 0.0 && b.k == 0.0 {
        // two lines: X . a.b = a.q . a.b and X . b.b = b.q . b.b
        let det = cross(a.b, b.b);
        if det == 0.0 {
            return [None, None];
        }
        let (ha, hb) = (a.q.dot(a.b), b.q.dot(b.b));
        let x = Point2::new(
            (ha * b.b.y - hb * a.b.y) / det,
            (a.b.x * hb - b.b.x * ha) / det,
        );
        return [Some(x), None];
    }
    let ww = w.dot(w);
    if ww == 0.0 {
        return [None, None];
    }
    // the line X = x0 + t m, met with the rail of the larger curvature (where one rail is a
    // line, the line is that rail and the other is the circle it meets)
    let x0 = w * (h / ww);
    let m = Point2::new(-w.y, w.x) * (1.0 / ww.sqrt());
    let c = if a.k.abs() >= b.k.abs() { a } else { b };
    let d = x0 - c.q;
    let qa = c.k;
    let qb = 2.0 * (c.k * d.dot(m) - m.dot(c.b));
    let qc = c.value(x0);
    if qa == 0.0 {
        if qb == 0.0 {
            return [None, None];
        }
        return [Some(x0 + m * (-qc / qb)), None];
    }
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return [None, None];
    }
    // the root of the larger magnitude first, the other from the product (no cancellation)
    let big = -0.5 * (qb + qb.signum() * disc.sqrt());
    let t0 = big / qa;
    let t1 = if big == 0.0 { 0.0 } else { qc / big };
    [Some(x0 + m * t0), Some(x0 + m * t1)]
}

/// Not upstream (#17511): `CalcRailIntRail`'s guess where an edge is shorter than twice the
/// radius, in the common face's parameters: the rails' crossing to second order at the vertex
/// ([`rails_crossing`]). Each rail is its edge's osculating circle there (a line for a straight
/// edge), on the edge's own span of its curve (`ends`: the edge, its parameter at the vertex
/// and whether it leaves the vertex forwards), offset as far as the round's centre stands off
/// the side face, read from that face's offset surface and taken within the common face.
/// `closing` is the rail whose round's other face closes to a point at the vertex
/// ([`rails_crossing`]).
///
/// # Errors
/// A [`BlendFailure::Defect`] for a missing end, an edge curve without a second derivative
/// or a point that drops onto a face nowhere; [`BlendFailure::EdgeWithoutCurve`] for an edge
/// without its curve and [`BlendFailure::FilletSetUpInvalid`] for no common face; those of
/// the evaluations, drops and unitisations.
fn second_order_rail_guess(
    k: &Kernel,
    target: &Brep,
    face: Option<FaceId>,
    pairs: [(&FilletSolver, usize); 2],
    ends: [Option<(EdgeId, f64, bool)>; 2],
    closing: Option<usize>,
) -> Result<Point2> {
    const OP: &str = OP_RAIL_RAIL;
    let common = face_surface(target, face, OP)?;
    let rails = rails_at_vertex(k, target, common, pairs, ends, OP)?;
    foot_uv(k, common, rails_crossing(rails, closing), OP)
}

/// [`second_order_rail_guess`] round the outside of a corner ([`rails_crossing_behind`]).
///
/// # Errors
/// As [`second_order_rail_guess`].
fn behind_rail_guess(
    k: &Kernel,
    target: &Brep,
    face: Option<FaceId>,
    pairs: [(&FilletSolver, usize); 2],
    ends: [Option<(EdgeId, f64, bool)>; 2],
) -> Result<Option<Point2>> {
    const OP: &str = OP_RAIL_RAIL;
    let common = face_surface(target, face, OP)?;
    let rails = rails_at_vertex(k, target, common, pairs, ends, OP)?;
    rails_crossing_behind(rails)
        .map(|p| foot_uv(k, common, p, OP))
        .transpose()
}

/// Which of a corner's two rounded edges (`leavings`: the unit directions they leave the
/// vertex along) leaves the vertex `cp_vertex` along the tangent of its side edge there (`side`,
/// an edge use of it), within `tol_rad`: the face between them closes to a point at the
/// vertex. `None` where neither does, or the side edge has no curve or no first derivative
/// there (a degenerate edge).
///
/// # Errors
/// Those of the side edge's lookup and evaluation.
fn closing_rail(
    k: &Kernel,
    target: &Brep,
    side: EdgeuseId,
    cp_vertex: Option<VertexId>,
    leavings: [Option<Vec3>; 2],
    tol_rad: f64,
) -> Result<Option<usize>> {
    const OP: &str = OP_RAIL_RAIL;
    let e = eu1::edge(target, side)?.ok_or_else(|| edge_use_without_edge(OP, side))?;
    let ivl = edge::interval(target, e)?;
    let Some(curve) = edge::curve(target, e)? else {
        return Ok(None);
    };
    let (_, param, from_min) = rail_end_at_vertex(target, side, e, &ivl, cp_vertex, OP)?;
    let Some(away) = leaving_direction(k, curve, param, from_min)? else {
        return Ok(None);
    };
    let cos_tol = det::cos(tol_rad);
    Ok(leavings
        .iter()
        .position(|l| l.is_some_and(|l| l.dot(away) >= cos_tol)))
}

/// The unit direction an edge's `curve` leaves its end at `param` along (`from_min`: that end
/// is the low end of its interval); `None` where it has no first derivative there.
///
/// # Errors
/// Those of the curve's evaluation other than a status it reports.
fn leaving_direction(
    k: &Kernel,
    curve: &Curve,
    param: f64,
    from_min: bool,
) -> Result<Option<Vec3>> {
    Ok(ignored(curve.evaluate(k, param, 1, from_min, true))?
        .and_then(|pv| pv.get(1).copied())
        .and_then(|d| d.unitize().ok())
        .map(|d1| if from_min { d1 } else { -d1 }))
}

/// The foot of `p` on `srf`, in its parameters.
fn foot_uv(k: &Kernel, srf: &Surface, p: Point3, op: &'static str) -> Result<Point2> {
    let domain = srf.natural_uv_domain_with_nurb(k)?;
    let dropped = srf.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Err(defect(op, FOOT_NO_DROP));
    }
    Ok(dropped.result_uv)
}

/// The rails of two rounds on their common face (`common`, its surface) to second order at
/// the vertex they meet at ([`RailAtVertex`]): each on its edge's own span of its curve
/// (`ends`: the edge, its parameter at the vertex and whether it leaves the vertex forwards),
/// offset as far as the round's centre stands off the side face, read from that face's offset
/// surface (`pairs`: each round's solver and its rail on the common face) and taken within
/// the common face.
///
/// # Errors
/// As [`second_order_rail_guess`], at the operation `op`.
fn rails_at_vertex(
    k: &Kernel,
    target: &Brep,
    common: &Surface,
    pairs: [(&FilletSolver, usize); 2],
    ends: [Option<(EdgeId, f64, bool)>; 2],
    op: &'static str,
) -> Result<[RailAtVertex; 2]> {
    let uv_at = |srf: &Surface, p: Point3| foot_uv(k, srf, p, op);
    let mut rails = [RailAtVertex {
        point: Point3::new(0.0, 0.0, 0.0),
        leaving: Vec3::new(0.0, 0.0, 0.0),
        binormal: Vec3::new(0.0, 0.0, 0.0),
        curvature: 0.0,
        offset: 0.0,
        tolerance: 0.0,
    }; 2];
    for ((slot, (fs, index)), end) in rails.iter_mut().zip(pairs).zip(ends) {
        let (e, vertex_param, from_min) = end.ok_or_else(|| defect(op, NO_RAIL_END))?;
        let ivl = edge::interval(target, e)?;
        let curve =
            edge::curve(target, e)?.ok_or_else(|| edge_without_curve_status(op, e, SM_ERR))?;
        // the span the edge runs along from the vertex (the flag picks the span that starts
        // at the parameter; an edge's curve can run on past its end, into the next edge's)
        let pv = curve.evaluate(k, vertex_param, 2, from_min, true)?;
        let (Some(&at), Some(&d1), Some(&d2)) = (pv.first(), pv.get(1), pv.get(2)) else {
            return Err(defect(op, SHORT_EVALUATION));
        };
        // the way the edge leaves the vertex: towards its middle
        let unit = d1.unitize()?;
        let mid = curve.evaluate_point(k, ivl.mid())?;
        let leaving = if unit.dot(mid - at) < 0.0 {
            -unit
        } else {
            unit
        };
        // the round's centre lies on the side face's offset surface: its point over the
        // vertex is the vertex moved by the offset, taken within the common face
        let side = solver_surface(fs, usize::from(index == 0), op)?;
        let side_offset = side.evaluate_point(k, uv_at(side.base_surface(), at)?)? - at;
        let common_normal =
            common.evaluate_normal(k, uv_at(common, at)?, Side::Left, Side::Left)?;
        let in_face = side_offset - common_normal * side_offset.dot(common_normal);
        let binormal = in_face.unitize()?;
        // the edge's curvature towards the rail side (either direction of travel)
        let curvature = (d2 - unit * d2.dot(unit)).dot(binormal) / d1.dot(d1);
        *slot = RailAtVertex {
            point: at,
            leaving,
            binormal,
            curvature,
            offset: in_face.length(),
            tolerance: edge::tolerance(target, e)?,
        };
    }
    Ok(rails)
}

/// Whether the rails of two rounds on the face they share (`face`; `pairs`: each round's
/// solver and its rail on that face) cross beside the vertex `vertex` their edges meet at,
/// ahead of it along both rails: on each round's own side of the vertex, where neither round
/// has run off its edge. Judged to second order at the vertex ([`rails_crossing`]'s rails,
/// exact for straight and circular edges on a plane): rails that run side by side (the edges
/// running on into each other), rails that cross only past the vertex along one of them
/// (one round too wide for the other) or behind it along both (the face turning back at the
/// vertex), and a rail its offset shrinks to a point, do not.
///
/// # Errors
/// [`SolverFailure::SolverEdgeUseMissing`] and the set-up causes of a solver without its
/// edge use, edge, vertex use or offset surface; those of [`second_order_rail_guess`].
pub(crate) fn rails_cross_beside_vertex(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    pairs: [(&FilletSolver, usize); 2],
    vertex: VertexId,
) -> Result<bool> {
    const OP: &str = "blend::fillet_geom::p2::rails_cross_beside_vertex";
    let mut ends: [Option<(EdgeId, f64, bool)>; 2] = [None, None];
    for (end, (fs, index)) in ends.iter_mut().zip(pairs) {
        let eu = solver_edgeuse(fs, index, OP)?;
        let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
        let ivl = edge::interval(target, e)?;
        *end = Some(rail_end_at_vertex(target, eu, e, &ivl, Some(vertex), OP)?);
    }
    let common = face_surface(target, Some(face), OP)?;
    let rails = rails_at_vertex(k, target, common, pairs, ends, OP)?;
    Ok(crossings_ahead(rails).is_some_and(|ahead| ahead.iter().any(Option::is_some)))
}

/// Where the blended edge `e` of the solver edge use `eu` meets the corner's vertex
/// (`cp_vertex`): the edge, its parameter there (an end of `ivl`, its interval) and whether
/// it leaves the vertex forwards.
fn rail_end_at_vertex(
    target: &Brep,
    eu: EdgeuseId,
    e: EdgeId,
    ivl: &Extent1d,
    cp_vertex: Option<VertexId>,
    op: &'static str,
) -> Result<(EdgeId, f64, bool)> {
    let vu = eu1::vertexuse(target, eu)?
        .ok_or_else(|| missing_set_up(op, FilletSetUp::EdgeUseVertexUse))?;
    let pv = vertexuse_unit::vertex(target, vu)?;
    let orient = eu1::orientation(target, eu)?;
    let from_min = (pv == cp_vertex && orient == OrientType::Same)
        || (pv != cp_vertex && orient == OrientType::Opposite);
    Ok((e, if from_min { ivl.min() } else { ivl.max() }, from_min))
}

/// The surface of a target face (`pFace->GetSurface()`, dereferenced).
fn face_surface<'b>(
    target: &'b Brep,
    face: Option<FaceId>,
    op: &'static str,
) -> Result<&'b Surface> {
    let f = face.ok_or_else(|| missing_set_up(op, FilletSetUp::PointClassFace))?;
    face2::surface(target, f)?.ok_or_else(|| face_without_surface(op, f))
}

impl FilletBrep {
    /// The solver index of fillet geometry `g` (`GetFilletSolver()`, dereferenced).
    fn geom_solver_id(&self, g: FilletGeomId, op: &'static str) -> Result<FilletSolverId> {
        self.geom(g)?.fillet_solver().ok_or_else(|| {
            SolidError::blend_solver(
                op,
                SolverFailure::FilletGeomWithoutSolver { fillet_geom: g },
            )
        })
    }

    /// `GetVUAtRailEnd(pFG)->GetTsectPnt()`, dereferenced: the vertex use and a copy of
    /// its intersection point.
    fn rail_end_tsect(
        &self,
        v: VertexId,
        g: Option<FilletGeomId>,
        exclude: Option<VertexuseId>,
        op: &'static str,
    ) -> Result<(VertexuseId, TsectPnt)> {
        // pVU->GetTsectPnt() of a NULL vertex use is dereferenced
        let vu = self
            .vu_at_rail_end(v, g, exclude, None)?
            .ok_or_else(|| missing_set_up(op, FilletSetUp::RailEndVertexUse))?;
        Ok((vu, self.fillet_vertexuse(vu)?.tsect_pnt().clone()))
    }

    /// `SetOriginalUV(uv)`, `SetPoint(pnt)`, `SetStatus(SM_FIL_PROCESSED)` of a fillet
    /// vertex.
    fn set_processed(&mut self, v: VertexId, uv: Point2, pnt: Point3) -> Result<()> {
        self.fillet_vertex_mut(v)?.set_original_uv(uv);
        set_vertex_point(self.brep_mut(), v, pnt)?;
        self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        Ok(())
    }

    /// `SmFilletVertex::CalcRailIntRail`: the vertex where the rails of its two fillet
    /// geometries meet in their common face (the vertex's classification face), from a
    /// guess between the points two fillet radii along each filleted edge; its mates get
    /// the matching points on their faces.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, solver, offset surface, edge use, curve or
    /// UV trim curve; `SM_ERR` without exactly two fillet geometries and when the rails
    /// do not meet (the vertex is then `SM_FV_SOLVER_NOT_CONVERGE`); those of the
    /// evaluations; those of [`CornerLookup::corner`] (`corners` resolves the vertex's corner) and those
    /// of `RailRailIntersect` (its `SmTemporaryRadiusChange`,
    /// `blend.fillet_executive_p2`).
    pub fn calc_rail_int_rail(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_int_rail_with_solvers(
            k,
            v,
            corners,
            &mut RailRailSolvers::Indexed(solvers),
            target,
        )
    }

    /// [`Self::calc_rail_int_rail`] with the retained concrete solvers of the vertex's
    /// two fillet geometries, each with its actual identity (live executive sessions,
    /// whose solvers are not one indexed table).
    ///
    /// # Errors
    /// As [`Self::calc_rail_int_rail`]; a geometry whose solver is not one of `solvers`
    /// (or both geometries on one solver) is [`SolidError::InvalidInput`].
    pub fn calc_rail_int_rail_with_solver_ops(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: Vec<(FilletSolverId, &mut dyn FilletSolverOps)>,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_int_rail_with_solvers(
            k,
            v,
            corners,
            &mut RailRailSolvers::Live(solvers),
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn calc_rail_int_rail_with_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut RailRailSolvers<'_>,
        target: &mut Brep,
    ) -> Result<()> {
        const OP: &str = OP_RAIL_RAIL;
        // First, make sure we have a corner and exactly two FilletGeom's.
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| no_corner(OP))?;
        let geoms = self.vertex_fillet_geoms(v)?;
        let [fillet_geom1, fillet_geom2] = *geoms.as_slice() else {
            return Err(invalid_set_up(OP, FilletSetUp::VertexGeoms));
        };

        let cp_vertex = corners.corner(corner)?.filleted_vertex();
        let s1 = solvers.index(self.geom_solver_id(fillet_geom1, OP)?, OP)?;
        let s2 = solvers.index(self.geom_solver_id(fillet_geom2, OP)?, OP)?;
        let fs1 = solvers.at(s1, OP)?;
        let fs2 = solvers.at(s2, OP)?;

        // Get the common face, and the indices of the rail curves.
        let face = as_face(self.fillet_vertex(v)?.point_class_object(), OP)?;
        let rail_index1 = fs1.find_index_of_rail_on_face(target, face)?;
        let rail_index2 = fs2.find_index_of_rail_on_face(target, face)?;

        // Figure a guess uv for the intersection of the rail curves in the face: twice
        // the fillet radius along each filleted edge from the common vertex.
        let mut uv = [Point3::new(0.0, 0.0, 0.0); 2];
        let mut ends: [Option<(EdgeId, f64, bool)>; 2] = [None, None];
        let mut leavings: [Option<Vec3>; 2] = [None, None];
        let mut past_end = false;
        let pairs = [(fs1, rail_index1), (fs2, rail_index2)];
        for (((slot, end), leaving), (fs, index)) in uv
            .iter_mut()
            .zip(ends.iter_mut())
            .zip(leavings.iter_mut())
            .zip(pairs)
        {
            let offset_distance = solver_surface(fs, index, OP)?.offset_distance().abs();
            let eu = solver_edgeuse(fs, index, OP)?;
            let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
            let ivl = edge::interval(target, e)?;
            let curve = edge::curve(target, e)?.ok_or_else(|| edge_without_curve(OP, e))?;
            let owner_zone_tol_3d = Some(edge::tolerance(target, e)?);

            let at_vertex = rail_end_at_vertex(target, eu, e, &ivl, cp_vertex, OP)?;
            let (_, vertex_param, from_min) = at_vertex;
            let offset_param = if from_min {
                arc_length_param(
                    k,
                    curve,
                    ivl.min(),
                    2.0 * offset_distance,
                    owner_zone_tol_3d,
                    OP,
                )?
            } else {
                arc_length_param(
                    k,
                    curve,
                    ivl.max(),
                    -2.0 * offset_distance,
                    owner_zone_tol_3d,
                    OP,
                )?
            };
            // Not upstream (#17511): whether twice the radius runs past the edge's far end
            past_end |= offset_param < ivl.min() || offset_param > ivl.max();
            *end = Some(at_vertex);
            *leaving = leaving_direction(k, curve, vertex_param, from_min)?;
            let fetch = get_or_create_uv_trim_curve(k, target, eu, false, false, true)?;
            fetch.status?;
            let trim_curve = eu1::uv_trim_curve(target, eu)?
                .0
                .filter(|c| is_b_spline_kind(c))
                .ok_or_else(|| missing_set_up(OP, FilletSetUp::UvTrimCurve))?;
            *slot = trim_curve.evaluate_point(k, offset_param)?;
        }

        // Their midpoint is the guess. Not upstream (#17511): where an edge is shorter than
        // twice the radius, that point lies past the edge's end and so does not exist on it
        // (a round of 8 on a quarter circle of radius 10: the midpoint lay by the arc's far
        // end and the solve found the rails' other crossing, a ball past the arc's end);
        // there the guess is where the rails cross to second order at the vertex
        // ([`rails_crossing`]). Likewise where the two edges meet nearly tangentially (within
        // ~5 degrees of straight): the two 2*offset steps nearly cancel, leaving curvature
        // asymmetry to bias the midpoint onto the spurious second branch of a line-circle
        // rail crossing rather than the true corner branch.
        let near_tangent = matches!(leavings, [Some(a), Some(b)] if a.dot(b) <= -0.996);
        let closing = {
            let the_corner = corners.corner(corner)?;
            let side = match (
                the_corner.all_eus.as_deref(),
                the_corner.solver_eus.as_deref(),
            ) {
                (Some(all @ [_, _, _]), Some(blended)) => {
                    all.iter().find(|eu| !blended.contains(eu)).copied()
                }
                _ => None,
            };
            match side {
                Some(side) => closing_rail(
                    k,
                    target,
                    side,
                    cp_vertex,
                    leavings,
                    the_corner.tangency_tol_radians,
                )?,
                None => None,
            }
        };
        let mid_guess = || {
            let [uv0, uv1] = uv;
            let mid_uv = (uv0 + uv1) * 0.5;
            Point2::new(mid_uv.x, mid_uv.y)
        };
        let uv_guess = if past_end {
            second_order_rail_guess(
                k,
                target,
                face,
                [(fs1, rail_index1), (fs2, rail_index2)],
                ends,
                closing,
            )?
        } else if near_tangent {
            ignored(second_order_rail_guess(
                k,
                target,
                face,
                [(fs1, rail_index1), (fs2, rail_index2)],
                ends,
                closing,
            ))?
            .unwrap_or_else(mid_guess)
        } else {
            mid_guess()
        };
        // Not upstream (solidcore#3453): elsewhere the midpoint stays the guess, but where
        // the rails cross twice it can lie past halfway to their other crossing. A round
        // whose side face meets the common face at a shallow kink stands off its edge by
        // far less than its radius, so the midpoint (about a radius off each edge) is no
        // nearer the corner than the other crossing: a round of 3 on a straight edge and on
        // one 12.7 degrees off a circle's tangent found the crossing 4.9 mm on, where the
        // ball touches the circle past the arc's end. The rails' crossing to second order is
        // solved from as well, and taken only where it is another crossing nearer the corner's
        // vertex: the second-order guess can also reach a neighbouring corner's crossing (a notch
        // narrower than its chamfers), which lies farther off, and there the midpoint's crossing
        // stays the corner. Where the midpoint's solve finds none the vertex fails as before.
        let second_guess = if past_end || near_tangent {
            None
        } else {
            ignored(second_order_rail_guess(
                k,
                target,
                face,
                [(fs1, rail_index1), (fs2, rail_index2)],
                ends,
                closing,
            ))?
        };
        // the crossing round the outside of a corner, for two rounds of one chord length
        let behind_guess = if solvers.holds_a_chord(s1)? && solvers.holds_a_chord(s2)? {
            ignored(behind_rail_guess(
                k,
                target,
                face,
                [(fs1, rail_index1), (fs2, rail_index2)],
                ends,
            ))?
            .flatten()
        } else {
            None
        };
        // Not upstream (solidcraft#28112): where the common face turns back at the vertex the rails
        // cross behind it along both, on the continuations of the rounds' other faces
        // ([`tangent_lines_crossing_behind`]). Those are searched, and the rounds traced, only as
        // far past a face's own parameters as the solver's extension reaches: half the face's span
        // by default, a length that says nothing of where the rails cross (a chamfer of 0.2 in a
        // notch of 32.5 degrees crosses 0.69 behind the vertex, and found no crossing on a wall
        // kept as a B-spline whose first edge is 0.75 long). Each round's reach along its edge is
        // raised to twice the crossing's distance, as its reach across the edge is twice its
        // rail's. Not between planes: their crossing is solved without bounds, at every size, and
        // their rounds are not traced.
        let bounded = !(solvers.planar(s1, OP)? && solvers.planar(s2, OP)?);
        let behind = if bounded {
            let common = face_surface(target, face, OP)?;
            ignored(rails_at_vertex(
                k,
                target,
                common,
                [(fs1, rail_index1), (fs2, rail_index2)],
                ends,
                OP,
            ))?
            .and_then(tangent_lines_crossing_behind)
        } else {
            None
        };
        if let Some(behind) = behind {
            for (i, far) in [s1, s2].into_iter().zip(behind) {
                solvers.at_mut(i, OP)?.raise_trace_reach_along(2.0 * far);
            }
        }
        // two crossings within the filleted edges' tolerance are one
        let mut same_tol = 0.0_f64;
        for (e, _, _) in ends.iter().flatten() {
            same_tol = same_tol.max(edge::tolerance(target, *e)?);
        }

        // Get the TsectPnts and call the solver.
        let (vu1, mut tsect1) = self.rail_end_tsect(v, Some(fillet_geom1), None, OP)?;
        let (vu2, mut tsect2) = self.rail_end_tsect(v, Some(fillet_geom2), None, OP)?;
        let (start1, start2) = (tsect1.clone(), tsect2.clone());
        // WR-300 (the fork's tangency-labs/smlib@465b62b): the radii are held at their
        // end values only at a corner calculated as constant radius, as the rail/side-edge
        // search holds them; upstream holds them anywhere, so the rails met at a ball that
        // is not the law's.
        let hold_end_radii = corners.corner(corner)?.is_calc_as_const_rad();
        let found = solvers.rail_rail_intersect(
            k,
            target,
            s1,
            uv_guess,
            rail_index1,
            s2,
            rail_index2,
            &mut tsect1,
            &mut tsect2,
            hold_end_radii,
            OP,
        );
        // Not upstream: a round of one chord length solves for its radius too, and its equations
        // hold as well for the ball on the far side of both surfaces, of the radius reversed.
        // Round the outside of a corner the rails cross behind the vertex, and the midpoint lies
        // ahead of it, on that ball's side: the solve ran against the radius' bound of 0 and
        // found no crossing. There it is solved again from the crossing itself.
        let found = match (behind_guess, &found) {
            (Some(guess), Ok(false)) => {
                (tsect1, tsect2) = (start1.clone(), start2.clone());
                solvers.rail_rail_intersect(
                    k,
                    target,
                    s1,
                    guess,
                    rail_index1,
                    s2,
                    rail_index2,
                    &mut tsect1,
                    &mut tsect2,
                    hold_end_radii,
                    OP,
                )
            }
            _ => found,
        };
        // the second-order guess's crossing, where it is another one nearer the corner's vertex
        let found = match (second_guess, &found) {
            (Some(guess), Ok(true)) => {
                let (mut second1, mut second2) = (start1, start2);
                let second = ignored(solvers.rail_rail_intersect(
                    k,
                    target,
                    s1,
                    guess,
                    rail_index1,
                    s2,
                    rail_index2,
                    &mut second1,
                    &mut second2,
                    hold_end_radii,
                    OP,
                ))?;
                let parted = if second == Some(true) {
                    let common = face_surface(target, face, OP)?;
                    let at = |t: &TsectPnt| -> Result<Point3> {
                        common.evaluate_point(k, t.uv_pos(srf(rail_index1, OP)?))
                    };
                    let (one, two) = (at(&tsect1)?, at(&second1)?);
                    match cp_vertex {
                        Some(cv) => {
                            let corner_pnt = vertex::point(target, cv)?;
                            two.distance(one) > same_tol
                                && two.distance(corner_pnt) < one.distance(corner_pnt)
                        }
                        None => false,
                    }
                } else {
                    false
                };
                if parted {
                    (tsect1, tsect2) = (second1, second2);
                    Ok(true)
                } else {
                    found
                }
            }
            _ => found,
        };
        // the vertex uses' points are written in place, also on a failure
        self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect1);
        self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
        let found = found?;
        if !found {
            self.fillet_vertex_mut(v)?
                .set_status(FilStatus::SolverNotConverge);
            return Err(match face {
                Some(face) => Failure::new(OP, BlendFailure::RailCrossingNotConverged { face })
                    .at(EntityRef::Face(face))
                    .into_error(),
                // no common face: a stop of the solve all the same, keeping `SM_ERR`
                None => invalid_set_up(OP, FilletSetUp::PointClassFace),
            });
        }

        // Save the SolutionPoints
        let uv_pt = tsect1.uv_pos(srf(rail_index1, OP)?);
        let pnt = face_surface(target, face, OP)?.evaluate_point(k, uv_pt)?;
        self.set_processed(v, uv_pt, pnt)?;

        // Calculate Mate if needed
        for j in 0..2 {
            let Some(mate) = self.fillet_vertex(v)?.mate(j) else {
                continue;
            };
            let f = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?;
            let vu = self.vu_at_rail_end(mate, Some(fillet_geom1), None, None)?;
            let uv_pt = if vu.is_some() {
                tsect1.uv_pos(other_srf(rail_index1, OP)?)
            } else {
                tsect2.uv_pos(other_srf(rail_index2, OP)?)
            };
            let pt = face_surface(target, f, OP)?.evaluate_point(k, uv_pt)?;
            self.set_processed(mate, uv_pt, pt)?;
        }
        Ok(())
    }

    /// `SmFilletVertex::CalcRailIntEdgeuse(pOptFG)`: the vertex where the rail of its
    /// first (and second) fillet geometry crosses the side edge use its classification
    /// maps to, sought from a sequence of guesses along the side edge (a second round
    /// with a doubled extension factor), projected onto the side edge's curve; its mates
    /// get the matching points. With `opt_fg`, only that geometry is processed.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, side edge use, curve, mate face or solver;
    /// `SM_ERR` without a fillet geometry and, for a blending corner, when no
    /// intersection is found; those of the evaluations and solves;
    /// those of [`CornerLookup::corner`] (`corners` resolves the vertex's corner);
    /// [`SolidError::Unported`] for the temporary radius change of a solver
    /// (`blend.fillet_executive_p2`) and those of `SmFilletSolver::RailEdgeuseIntersect`.
    pub fn calc_rail_int_edgeuse(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_fg: Option<FilletGeomId>,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_int_edgeuse_with_solvers(
            k,
            v,
            opt_fg,
            corners,
            &mut RailSolvers::Indexed(solvers),
            target,
            None,
            None,
            0,
        )
    }

    /// Calculate a rail/side-edge vertex using the retained concrete solver's
    /// virtual operations and actual identity. Geometry-owned offset surfaces are
    /// used before the solver.
    ///
    /// # Errors
    /// As [`Self::calc_rail_int_edgeuse`]; resolving an adjacent solver with another
    /// id returns [`SolidError::InvalidInput`] rather than fabricating its state.
    pub fn calc_rail_int_edgeuse_with_solver_ops(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_fg: Option<FilletGeomId>,
        corners: CornerLookup<'_>,
        solver_id: FilletSolverId,
        solver: &mut dyn FilletSolverOps,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_int_edgeuse_with_solvers(
            k,
            v,
            opt_fg,
            corners,
            &mut RailSolvers::Live(solver_id, solver),
            target,
            None,
            None,
            0,
        )
    }

    /// Calculate a rail/side-edge vertex using the retained concrete solvers of all
    /// its fillet geometries (an Nx2 corner's side vertex lies on two), each with its
    /// actual identity.
    ///
    /// # Errors
    /// As [`Self::calc_rail_int_edgeuse`]; a geometry whose solver is not one of
    /// `solvers` is [`SolidError::InvalidInput`].
    pub fn calc_rail_int_edgeuse_with_live_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_fg: Option<FilletGeomId>,
        corners: CornerLookup<'_>,
        solvers: Vec<(FilletSolverId, &mut dyn FilletSolverOps)>,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_int_edgeuse_with_solvers(
            k,
            v,
            opt_fg,
            corners,
            &mut RailSolvers::LiveSet(solvers),
            target,
            None,
            None,
            0,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    /// `near` (the fork's `cpNear`, 63c7962): the side edge's end the search starts from,
    /// `None` for the corner's vertex, else where the side edge continues a missed one;
    /// `placed_by`: the blend that places the vertex where two chamfers meet the side edge at two
    /// places, `None` until both are known;
    /// `depth` counts those continuations (at most
    /// [`crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS`], then `SM_ERR`; the fork
    /// has no bound).
    /// Not upstream (#23834): the face the rail at `rail_index` lies on (its original face),
    /// where the corner is a convex round's End on its end face: only there does the rail end
    /// on the end face's tangent continuation past its side edge
    /// ([`side_edgeuse_across_end_face_run_on`]). A convex round takes material off up to the
    /// body's surface, the end face and its continuation; a concave round adds material up to
    /// its end face's plane, which a face beyond does not bound. A chamfer keeps its End as
    /// before, and so does a sheet's edge (no material to call it convex). `None` there, and
    /// where a lookup fails: the run-on is then not taken, the path before #23834.
    ///
    /// # Errors
    /// Only an unported or cancelled step's.
    ///
    /// [`side_edgeuse_across_end_face_run_on`]:
    ///     crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on
    #[allow(clippy::too_many_arguments)]
    fn end_face_run_on_rail_face(
        &self,
        k: &Kernel,
        target: &mut Brep,
        corners: CornerLookup<'_>,
        corner: FilletCornerId,
        solvers: &RailSolvers<'_>,
        g1: FilletGeomId,
        rail_index: usize,
    ) -> Result<Option<FaceId>> {
        let mut find = || -> Result<Option<FaceId>> {
            let the_corner = corners.corner(corner)?;
            if !the_corner
                .blend
                .is_some_and(crate::blend::blend_corner::BlendCorner::is_end_on_end_face)
            {
                return Ok(None);
            }
            let geom = self.geom(g1)?;
            match geom.fillet_solver() {
                Some(id) if solvers.solver(id)?.chamfer.is_none() => {}
                _ => return Ok(None),
            }
            let Some(eu) = the_corner
                .solver_eus
                .as_deref()
                .and_then(|eus| eus.first().copied())
            else {
                return Ok(None);
            };
            let Some(e) = eu1::edge(target, eu)? else {
                return Ok(None);
            };
            if !edge::is_manifold(target, e)?
                || crate::blend::fillet_solver::p5::is_concave_edge(k, target, e)?
            {
                return Ok(None);
            }
            match geom.rail(rail_index) {
                Some(rail) => Ok(self.fillet_edge(rail)?.original_face()),
                None => Ok(None),
            }
        };
        match find() {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
            Ok(face) => Ok(face),
        }
    }

    fn calc_rail_int_edgeuse_with_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_fg: Option<FilletGeomId>,
        corners: CornerLookup<'_>,
        solvers: &mut RailSolvers<'_>,
        target: &mut Brep,
        near: Option<VertexId>,
        placed_by: Option<FilletGeomId>,
        depth: usize,
    ) -> Result<()> {
        const OP: &str = OP_RAIL_EU;
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| no_corner(OP))?;

        // get original Brep vertex (or the side edge's near end)
        let cp_vertex = match near {
            Some(near) => Some(near),
            None => corners.corner(corner)?.filleted_vertex(),
        };

        // get this filletVertex->filletEdgeuse[type == SM_FE_RAIL]->FilletGeom(s)
        let geoms = self.vertex_fillet_geoms(v)?;

        // check state - at least 1 railEdge must be connected to this vertex
        let total_geoms = geoms.len();
        let first = *geoms
            .first()
            .ok_or_else(|| invalid_set_up(OP, FilletSetUp::VertexGeoms))?;
        let mut fillet_geom1 = Some(first);
        let mut fillet_geom2 = if total_geoms == 2 {
            geoms.get(1).copied()
        } else {
            None
        };

        // get original Brep Edgeuse connected to this FilletVertex
        let side_eu1 = as_edgeuse(self.fillet_vertex(v)?.point_class_object(), OP)?;

        // get vertexuse that is connected to a pFilletGeom1->filletRailEdge
        let vu1 = self.vu_at_rail_end(v, Some(first), None, None)?;

        // Set dGuessEdgeParameters to run from one edgeEnd to the other
        let side_eu1 =
            side_eu1.ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassEdgeUse))?;
        let first_rad = solvers
            .offset_surface(self, first, 0)?
            .map(|off_srf| off_srf.offset_distance().abs());
        let (side_edge, ivl, is_closed, guess_edge_parameters) =
            side_edge_guesses(k, target, side_eu1, cp_vertex, first_rad)?;

        // Not upstream (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): at a Join
        // whose mate lies on the face the second blend's rail rolled onto, the whole length
        // (`join::rolled_sides`), while the first blend rolled nowhere, the second blend's
        // section at the corner is the ball there: the first blend's, on its own face's offset,
        // touches that face's continuation past the rolled-over edge, where its rail rolls over
        // only later, in its own rollover. The rolled blend's end then places the vertex and its
        // mate, solved on the side edge's other use (its own face's), and the first blend's end
        // is solved as the second blend's always is. Both corners' sections then end the rails
        // on the vertices they are trimmed to; the first blend's rollover solves the vertex
        // again, from its piece rolled over, at the same ball. The guesses on the side edge stay
        // those set up above from the side edge use the corner chose (`from_start` from its
        // orientation on a closed edge) and the first blend's radius: they are parameters of
        // the edge's curve, shared by both edge uses, and upstream's second blend below already
        // searches its edge use with them.
        let (mut side_eu1, mut vu1) = (side_eu1, vu1);
        if let (None, Some(g1), Some(g2)) = (opt_fg, fillet_geom1, fillet_geom2) {
            if g1 != g2 {
                let side_eu2 = eu1::radial(target, side_eu1)?;
                if let Some(side_eu2) = side_eu2 {
                    if rolls_only_at_mate(self, solvers, g2, side_eu2, target)?
                        && !rolls_anywhere(self, solvers, g1)?
                    {
                        fillet_geom1 = Some(g2);
                        fillet_geom2 = Some(g1);
                        side_eu1 = side_eu2;
                        vu1 = self.vu_at_rail_end(v, Some(g2), None, None)?;
                    }
                }
            }
        }

        // Not upstream: at a Join of blends neither of which rolled over a smooth edge the whole
        // length, whose mate lies on one blend's own face and not on the other's (a side where
        // the other blend's face comes to a point at the vertex, `cusp_sides`), the blend on the
        // mate's face places the vertex and its mate: the other's section at the vertex, on its
        // own face's offset, names no point of the mate's face (`mate_on_own_face`)
        if let (None, Some(g1), Some(g2)) = (opt_fg, fillet_geom1, fillet_geom2) {
            // a blend rolled over the whole length is placed by the rule above
            if g1 != g2
                && !rolls_anywhere(self, solvers, g1)?
                && !rolls_anywhere(self, solvers, g2)?
            {
                if let Some(side_eu2) = eu1::radial(target, side_eu1)? {
                    if mate_on_own_face(self, solvers, target, v, g1, side_eu1)? == Some(false)
                        && mate_on_own_face(self, solvers, target, v, g2, side_eu2)? == Some(true)
                    {
                        fillet_geom1 = Some(g2);
                        fillet_geom2 = Some(g1);
                        side_eu1 = side_eu2;
                        vu1 = self.vu_at_rail_end(v, Some(g2), None, None)?;
                    }
                }
            }
        }

        // Not upstream: the chamfer found below to meet the side edge farther along places the
        // vertex
        if let (None, Some(g1), Some(g2)) = (opt_fg, fillet_geom1, fillet_geom2) {
            if g1 != g2 && placed_by == Some(g2) {
                side_eu1 = eu1::radial(target, side_eu1)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::RadialEdgeUse))?;
                fillet_geom1 = Some(g2);
                fillet_geom2 = Some(g1);
                vu1 = self.vu_at_rail_end(v, Some(g2), None, None)?;
            }
        }

        // the Join's two blends, before one side may be dropped below
        let joined = (fillet_geom1, fillet_geom2);

        // Sometimes, we may just need to do one side
        if let Some(fg) = opt_fg {
            if Some(fg) == fillet_geom1 {
                fillet_geom2 = None;
            } else if Some(fg) == fillet_geom2 {
                fillet_geom1 = None;
            }
        }

        // Not upstream (#36241): when two distinct blends share this `RailXEdgeuse` vertex,
        // a seam's vertex splitting the side edge may lie between where the two rails meet
        // it. Each rail then walks `side_edgeuse_across_seam_vertex` independently from
        // `orig_side_eu1` / its radial partner and records the piece it landed on in its
        // own `FilletVertexuse::side_edgeuse`, so neither rail's seam step hides an earlier
        // piece from the other.
        let two_distinct = matches!((fillet_geom1, fillet_geom2), (Some(g1), Some(g2)) if g1 != g2);
        let orig_side_eu1 = side_eu1;
        let mut g1_found: Option<(EdgeuseId, usize)> = None;

        // Not upstream (#29741): where the first geometry's rail met the side edge, as a
        // parameter of that edge's curve (shared by both its uses)
        let mut first_end: Option<(EdgeId, f64)> = None;

        // For FilletGeom1: find the rail/sideEdge intersection, place it on the
        // sideEdge curve, save it and update any mates
        if let Some(g1) = fillet_geom1 {
            // its status is ignored upstream (lRailIndex stays 0); fork 9b7cd48 passes
            // this on (SER)
            let rail_index = self
                .rail_index_of_side_eu_resolved(g1, side_eu1, target, &|id| solvers.solver(id))?;
            // Not upstream (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): a rail rolled over a smooth far
            // edge of its solver's face, the whole length, lies on the face beyond, which the
            // side edge at the corner does not bound. The rail ends on the next side edge, across
            // the vertex where the rolled-over edge meets this one; it is solved there, on that
            // edge's use on the rail's face (the side edge's UV curve must be on the rail's
            // surface), as a rail continues across a seam's vertex.
            let rolled = {
                let si = RailSolvers::geom_solver(self, g1)?;
                let solver = solvers.solver(si)?;
                solver
                    .rolled_faces
                    .get(rail_index)
                    .copied()
                    .flatten()
                    .map(|face| (face, solver.tangency_tolerance))
            };
            if let Some((rolled, tol_rad)) = rolled {
                let on_rolled = eu1::face(target, side_eu1)? == Some(rolled)
                    || match eu1::radial(target, side_eu1)? {
                        Some(r) => eu1::face(target, r)? == Some(rolled),
                        None => false,
                    };
                let far = if edge::start_vertex(target, side_edge)? == cp_vertex {
                    edge::end_vertex(target, side_edge)?
                } else if edge::end_vertex(target, side_edge)? == cp_vertex {
                    edge::start_vertex(target, side_edge)?
                } else {
                    None
                };
                if let (false, Some(far)) = (on_rolled, far) {
                    let beyond = crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge(
                        k,
                        target,
                        side_eu1,
                        far,
                        Some(rolled),
                        tol_rad,
                    )?;
                    let on_face = match beyond {
                        Some(b) => eu1::radial(target, b)?,
                        None => None,
                    };
                    if let Some(next) = on_face {
                        if depth >= crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS {
                            return Err(SolidError::blend(
                                OP,
                                BlendFailure::SideEdgeChainPastBound {
                                    steps: crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS,
                                },
                            ));
                        }
                        self.fillet_vertex_mut(v)?.set_point_class(
                            crate::intersect::point_class::PointClassType::Edgeuse,
                            Some(EntityRef::Edgeuse(next)),
                        );
                        return self.calc_rail_int_edgeuse_with_solvers(
                            k,
                            v,
                            opt_fg,
                            corners,
                            solvers,
                            target,
                            Some(far),
                            placed_by,
                            depth + 1,
                        );
                    }
                }
            }

            let vu1 = vu1.ok_or_else(|| missing_set_up(OP, FilletSetUp::RailEndVertexUse))?;
            let mut tsect1 = self.fillet_vertexuse(vu1)?.tsect_pnt().clone();
            let si = RailSolvers::geom_solver(self, g1)?;
            let orig_g1_ext = solvers.solver(si)?.extension_factor();
            let section_vertex = corners.corner(corner)?.filleted_vertex();
            // Not upstream (tangency-labs/solidcraft#41907): in the attempt that ends the traces
            // at the edge, the rail of a lone edge's end at this corner ends on its own edge's
            // ball, never on another's: its section is found and followed to the corner
            // ([`own_corner_section`]), the solve starts from both its contacts, and an end not of
            // this edge ([`lies_between`]) is not taken. Where another blend goes on at the
            // corner, the two rails meet elsewhere than in the edge's normal plane. The corner's
            // point
            let own_end = match section_vertex {
                Some(vertex)
                    if crate::blend::fillet_executive::session::traces_end_at_the_edge()
                        && corners.corner(corner)?.ends_one_blend()
                        && own_section_is_told(solvers.solver(si)?)? =>
                {
                    Some(target.vertex(vertex)?.point)
                }
                _ => None,
            };
            let g1_rad = solvers
                .offset_surface(self, g1, 0)?
                .map(|off_srf| off_srf.offset_distance().abs());
            let mut curr_eu1 = side_eu1;
            let mut curr_near1 = cp_vertex;
            let mut curr_edge1 = side_edge;
            let mut curr_ivl1 = ivl;
            let mut curr_closed1 = is_closed;
            let mut curr_guesses1 = guess_edge_parameters;
            let mut step1 = 0usize;
            let mut found = false;
            let mut edgeuse_parameter = 0.0;
            // an end was found, but not of this edge
            let mut elsewhere = false;

            loop {
                if step1 > 0 {
                    let (e, i, c, g) = side_edge_guesses(k, target, curr_eu1, curr_near1, g1_rad)?;
                    curr_edge1 = e;
                    curr_ivl1 = i;
                    curr_closed1 = c;
                    curr_guesses1 = g;
                }
                // Not upstream (#13538): the rail's end continues the round from its section at
                // the corner, so the search starts where that section touches the side edge, not
                // at a fraction of the edge's length. Where the faces meet the rail end's solve
                // twice (two cylinders crossing: the round at each of their crossings), the first
                // guess decides which ball the solve finds. The section is the one at the corner's
                // vertex also where the rail's end is looked for on a side edge past it (a rail
                // rolled over a smooth far edge of its face, or one running on across a seam's
                // vertex), where the side edge's near end `curr_near1` ends no end of the solver's
                // edge. On a side edge chain (the side edge's near end is not the corner's vertex)
                // its guess goes in front of the default ones, which all stay: the radius-based
                // guess, which looked for the end there before, is still tried next. At the corner's
                // own side edge it takes the radius-based guess's place.
                let corner_guess = corner_section_on_side_edge(
                    k,
                    solvers.solver_ops_mut(si)?,
                    target,
                    section_vertex,
                    rail_index,
                    curr_edge1,
                    &curr_ivl1,
                    own_end.is_some(),
                )?;
                let at_corner = section_vertex == curr_near1;
                if step1 == 0 {
                    if let Some(t) = joined_rollover_end(
                        self,
                        k,
                        solvers,
                        target,
                        v,
                        joined,
                        g1,
                        rail_index,
                        curr_eu1,
                        &mut tsect1,
                    )? {
                        found = true;
                        edgeuse_parameter = t;
                    }
                }
                // (the corner's guess, where there is one, comes first)
                let mut first_guess = true;
                for guess in rail_end_guesses(corner_guess, at_corner, &curr_guesses1) {
                    if found {
                        break;
                    }
                    // Temporarily change this to a constant-radius function.
                    let temp_si = if corners.corner(corner)?.is_calc_as_const_rad() {
                        let _ = solvers.solver(si)?;
                        Some(si)
                    } else {
                        None
                    };

                    // rTsectPnt1 is the vertex use's own point: written in place also on a
                    // failure
                    let first = std::mem::take(&mut first_guess);
                    let r = own_rail_end(
                        self,
                        k,
                        g1,
                        solvers,
                        target,
                        temp_si,
                        rail_index,
                        curr_eu1,
                        guess,
                        first.then_some(corner_guess).flatten(),
                        own_end,
                        &mut elsewhere,
                        &mut tsect1,
                    );
                    if r.is_err() {
                        self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect1);
                    }
                    if let Some(p) = r? {
                        found = true;
                        edgeuse_parameter = p;
                        break;
                    }
                }

                // Try once more with a bigger extension. [B465]
                if !found {
                    let fs = solvers.solver_mut(si)?;
                    fs.set_extension_factor(2.0 * orig_g1_ext);

                    // WR-300 (#1023): upstream's retry holds the radius at a corner not
                    // calculated as constant radius too; this holds it only as the first
                    // search did.
                    let retry_si = if corners.corner(corner)?.is_calc_as_const_rad() {
                        Some(si)
                    } else {
                        None
                    };
                    let mut first_guess = true;
                    for guess in rail_end_guesses(corner_guess, at_corner, &curr_guesses1) {
                        let _ = solvers.solver(si)?;
                        let first = std::mem::take(&mut first_guess);
                        let r = own_rail_end(
                            self,
                            k,
                            g1,
                            solvers,
                            target,
                            retry_si,
                            rail_index,
                            curr_eu1,
                            guess,
                            first.then_some(corner_guess).flatten(),
                            own_end,
                            &mut elsewhere,
                            &mut tsect1,
                        );
                        if r.is_err() {
                            self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect1);
                        }
                        if let Some(p) = r? {
                            found = true;
                            edgeuse_parameter = p;
                            break;
                        }
                    }
                }
                self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect1);

                // Not upstream (#10876): in the Roll-over's second pass (its corner at V), a
                // rail's end found on a straight side edge's line continued past its far end (the
                // end away from the corner's vertex) is not on the side edge: it is looked for
                // across the cliff's tangent seam there (below). One found behind the corner's
                // vertex stays as any pass takes it.
                // Not upstream (#23834): nor is one found there where the end face runs on
                // tangentially past that far end into a face H (a rib's side into the fillet at its
                // foot): it is looked for on the edge between the rail's face and H (below). A
                // side edge with no line to continue on holds the solve at that far end, which it
                // takes within its tolerance: a rail that misses the end by more than the corner's
                // runs past it there too.
                if found && !curr_closed1 {
                    let slack = EFF_ZERO * (1.0 + curr_ivl1.length());
                    let far_is_max = edge::start_vertex(target, curr_edge1)? == curr_near1;
                    let (past_far, at_far) = if far_is_max {
                        (
                            edgeuse_parameter > curr_ivl1.max() + slack,
                            edgeuse_parameter >= curr_ivl1.max() - slack,
                        )
                    } else {
                        (
                            edgeuse_parameter < curr_ivl1.min() - slack,
                            edgeuse_parameter <= curr_ivl1.min() + slack,
                        )
                    };
                    let misses_far = !past_far && at_far && {
                        let on_rail =
                            rail_surface_point(self, k, solvers, g1, rail_index, &tsect1)?;
                        let end = edge::curve(target, curr_edge1)?
                            .ok_or_else(|| edge_without_curve(OP, curr_edge1))?
                            .evaluate_point(
                                k,
                                if far_is_max {
                                    curr_ivl1.max()
                                } else {
                                    curr_ivl1.min()
                                },
                            )?;
                        on_rail.distance(end) > corners.corner(corner)?.approx_tol_3d
                    };
                    if past_far || misses_far {
                        let far = if far_is_max {
                            edge::end_vertex(target, curr_edge1)?
                        } else {
                            edge::start_vertex(target, curr_edge1)?
                        };
                        let tol_deg =
                            crate::math::rad_to_deg(corners.corner(corner)?.tangency_tol_radians);
                        let rail_face = self.end_face_run_on_rail_face(
                            k, target, corners, corner, solvers, g1, rail_index,
                        )?;
                        let runs_on = match (far, rail_face) {
                            (Some(far), Some(rail_face)) => {
                                crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on(
                                    k, target, curr_eu1, far, rail_face, tol_deg,
                                )?
                                .is_some()
                            }
                            _ => false,
                        };
                        if (past_far && corners.corner(corner)?.roll_over) || runs_on {
                            found = false;
                        }
                    }
                }

                // SolidCraft change (the fork's 63c7962): a side edge
                // split only by a seam ending on it (a cylinder's seam on its rim) continues
                // across that vertex: the rail that runs past the edge's far end ends on the next
                // edge, between the same two faces. Its end is looked for there, from that vertex
                // on.
                if !found && !curr_closed1 {
                    let far = if edge::start_vertex(target, curr_edge1)? == curr_near1 {
                        edge::end_vertex(target, curr_edge1)?
                    } else if edge::end_vertex(target, curr_edge1)? == curr_near1 {
                        edge::start_vertex(target, curr_edge1)?
                    } else {
                        None
                    };
                    let tol_deg =
                        crate::math::rad_to_deg(corners.corner(corner)?.tangency_tol_radians);
                    let mut next = match far {
                        Some(far) => {
                            crate::blend::blend_corner::end::side_edgeuse_across_seam_or_split_vertex(
                                k, target, curr_eu1, far, tol_deg,
                            )?
                        }
                        None => None,
                    };
                    if let (true, Some(seam_next), Some(far)) = (two_distinct, next, far) {
                        if depth + step1 >= crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS {
                            return Err(SolidError::blend(
                                OP,
                                BlendFailure::SideEdgeChainPastBound {
                                    steps: crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS,
                                },
                            ));
                        }
                        curr_eu1 = seam_next;
                        curr_near1 = Some(far);
                        step1 += 1;
                        continue;
                    }
                    // Not upstream (#10876): the Roll-over's concave chain ends on the cliff,
                    // whose faces run on tangentially across a seam that meets the side edge's
                    // far end; the rail that runs past that end ends on the next edge, between
                    // the face beyond the seam and the same face of the rail (the edge the
                    // rolled-over rail's search takes, `side_edgeuse_across_rolled_edge`), its
                    // use on the face that corresponds to the side edge use's
                    if next.is_none() && corners.corner(corner)?.roll_over {
                        let tol_rad = corners.corner(corner)?.tangency_tol_radians;
                        let beyond = match far {
                            Some(far) => {
                                crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge(
                                    k, target, curr_eu1, far, None, tol_rad,
                                )?
                            }
                            None => None,
                        };
                        if let Some(b) = beyond {
                            next = if eu1::face(target, b)? == eu1::face(target, curr_eu1)? {
                                Some(b)
                            } else {
                                eu1::radial(target, b)?
                            };
                        }
                    }
                    // Not upstream (#23834): where the end face runs on tangentially past the side
                    // edge's far end into a face H (a rib's side into the fillet at its foot), the
                    // rail that runs past that end ends on the edge between the rail's face and H
                    let mut run_on = None;
                    if next.is_none() {
                        let rail_face = self.end_face_run_on_rail_face(
                            k, target, corners, corner, solvers, g1, rail_index,
                        )?;
                        next = match (far, rail_face) {
                            (Some(far), Some(rail_face)) => {
                                crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on(
                                    k, target, curr_eu1, far, rail_face, tol_deg,
                                )?
                            }
                            _ => None,
                        };
                        run_on = next;
                    }
                    if let (Some(next), Some(far)) = (next, far) {
                        if depth + step1 >= crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS {
                            return Err(SolidError::blend(
                                OP,
                                BlendFailure::SideEdgeChainPastBound {
                                    steps: crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS,
                                },
                            ));
                        }
                        let record = self.fillet_vertex_mut(v)?;
                        record.set_point_class(
                            crate::intersect::point_class::PointClassType::Edgeuse,
                            Some(EntityRef::Edgeuse(next)),
                        );
                        record.set_end_face_run_on(run_on);
                        return self.calc_rail_int_edgeuse_with_solvers(
                            k,
                            v,
                            opt_fg,
                            corners,
                            solvers,
                            target,
                            Some(far),
                            placed_by,
                            depth + step1 + 1,
                        );
                    }
                }
                break;
            }

            // when still not found
            if !found {
                // Not upstream (#32020): an End at the side edge's far end too, which this one's
                // blend may meet
                let own = corners.corner(corner)?.filleted_vertex();
                let (start, end) = edge::start_end_vertices(target, curr_edge1)?;
                let facing = [start, end]
                    .into_iter()
                    .flatten()
                    .find(|&far| !curr_closed1 && Some(far) != own && corners.end_at(far));
                if facing.is_some() {
                    solvers.solver_mut(si)?.extend_to_facing_end = true;
                }
                let record = self.fillet_vertex_mut(v)?;
                record.facing_end = facing;
                record.set_status(FilStatus::NoIntRailEu);
                // Sometimes the fillet can still succeed. (solidcraft#41907) Not where its end was
                // found and not taken: going on without one would build another shape.
                if elsewhere || corners.corner(corner)?.is_blending_corner() {
                    return Err(Failure::new(
                        OP,
                        BlendFailure::RailEndMissesSideEdge { edge: curr_edge1 },
                    )
                    .at(EntityRef::Edge(curr_edge1))
                    .into_error());
                }
                return Ok(());
            }

            // force solution to lie on SideEdge->Curve: the rail/base surface point
            let pnt = rail_surface_point(self, k, solvers, g1, rail_index, &tsect1)?;
            // Not upstream (tangency-labs/solidcraft#41907): the end is taken as it is, and one on
            // another edge's ball is noted ([`lies_between`]): for the attempt that takes only the
            // edge's own (`own_end` above), and for the caller, who keeps no such chamfer before
            // that attempt was made
            let traces_watched = crate::blend::fillet_executive::session::traces_watched();
            let ends_watched = crate::blend::fillet_executive::session::ends_watched()
                && solvers.solver(si)?.station_size().is_some();
            if (traces_watched || ends_watched)
                && corners.corner(corner)?.ends_one_blend()
                && own_section_is_told(solvers.solver(si)?)?
            {
                let other = rail_surface_point(self, k, solvers, g1, 1 - rail_index, &tsect1);
                if let (Some(vertex), Ok(other)) = (section_vertex, other) {
                    if !lies_between(target.vertex(vertex)?.point, pnt, other) {
                        crate::blend::fillet_executive::session::note_trace_past_the_edge();
                        if ends_watched {
                            crate::blend::fillet_executive::session::note_ends_elsewhere(true);
                        }
                    }
                }
            }

            // project it onto the side edge's curve
            let side_e =
                eu1::edge(target, curr_eu1)?.ok_or_else(|| edge_use_without_edge(OP, curr_eu1))?;
            let curve =
                edge::curve(target, side_e)?.ok_or_else(|| edge_without_curve(OP, side_e))?;
            let (_found, solution) = curve.local_point_solve::<()>(
                k,
                &curve.natural_interval(),
                SolverOperation::Minimize,
                pnt,
                &PointSolveOptions::default(),
                edgeuse_parameter,
            )?;
            edgeuse_parameter = solution.start.param(0)?;
            first_end = Some((side_e, edgeuse_parameter));

            // set outputs: the point and the classification's curve parameter
            set_vertex_point(self.brep_mut(), v, pnt)?;
            self.fillet_vertex_mut(v)?
                .set_original_t_param(edgeuse_parameter);
            if two_distinct {
                self.fillet_vertexuse_mut(vu1)?
                    .set_side_edgeuse(Some((curr_eu1, depth + step1)));
                g1_found = Some((curr_eu1, step1));
            }

            if fillet_geom1 == fillet_geom2 {
                // Seam cases: the uv on the other side may need adjusting
                let bin = evaluate_binormal(
                    k,
                    target,
                    curr_eu1,
                    edgeuse_parameter,
                    false,
                    &BinormalOptions::default(),
                )?;
                let other_index = other_srf(rail_index, OP)?.index();
                let other_surf = solvers
                    .offset_surface(self, g1, other_index)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::RailOffsetSurface))?
                    .base_surface();
                let mut other_uv = tsect1.uv_pos(srf(other_index, OP)?);
                adjust_uv_on_seam(k, other_surf, bin.binormal, &mut other_uv)?;
                *tsect1.uv_pos_mut(srf(other_index, OP)?) = other_uv;
                self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect1);
            }

            // Calculate FilletVertex->Mates if needed (at most two)
            for j in 0..2 {
                let Some(mate) = self.fillet_vertex(v)?.mate(j) else {
                    continue;
                };
                if self.vu_at_rail_end(mate, Some(g1), None, None)?.is_none() {
                    continue;
                }
                let face = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassFace))?;
                let other_index = other_srf(rail_index, OP)?;
                let uv1 = tsect1.uv_pos(other_index);
                let pnt1 =
                    mate_point(self, k, solvers, target, g1, other_index.index(), face, uv1)?;
                self.set_processed(mate, uv1, pnt1)?;
                break;
            }

            // done with this FilletVertex
            self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        }

        // Process intersection for adjacent solver if presented
        if let Some(g2) = fillet_geom2 {
            let side_eu2 = eu1::radial(target, orig_side_eu1)?;
            // its status is ignored upstream; fork 9b7cd48 passes this on (SER)
            // upstream dereferences a NULL side edge use there
            let side_eu2 =
                side_eu2.ok_or_else(|| missing_set_up(OP, FilletSetUp::RadialEdgeUse))?;
            let other_rail_index =
                self.rail_index_of_side_eu_resolved(g2, side_eu2, target, &|id| {
                    solvers.solver(id)
                })?;

            let (vu2, mut tsect2) = self.rail_end_tsect(v, Some(g2), vu1, OP)?;
            let g2_si = RailSolvers::geom_solver(self, g2)?;
            let orig_g2_ext = solvers.solver(g2_si)?.extension_factor();
            let g2_rad = solvers
                .offset_surface(self, g2, 0)?
                .map(|off_srf| off_srf.offset_distance().abs());
            let mut curr_eu2 = side_eu2;
            let mut curr_near2 = cp_vertex;
            let mut curr_edge2 = side_edge;
            let mut curr_closed2 = is_closed;
            let mut curr_guesses2 = guess_edge_parameters;
            let mut step2 = 0usize;
            let mut found = false;
            let mut edgeuse_parameter2 = 0.0;

            loop {
                if step2 > 0 {
                    let (e, _i, c, g) = side_edge_guesses(k, target, curr_eu2, curr_near2, g2_rad)?;
                    curr_edge2 = e;
                    curr_closed2 = c;
                    curr_guesses2 = g;
                }
                if step2 == 0 {
                    if let Some(t) = joined_rollover_end(
                        self,
                        k,
                        solvers,
                        target,
                        v,
                        joined,
                        g2,
                        other_rail_index,
                        curr_eu2,
                        &mut tsect2,
                    )? {
                        found = true;
                        edgeuse_parameter2 = t;
                    }
                }
                for &guess in &curr_guesses2 {
                    if found {
                        break;
                    }
                    // Temporarily change this to a constant-radius function.
                    let si = RailSolvers::geom_solver(self, g2)?;
                    let _ = solvers.solver(si)?;
                    // WR-300 (#1023): upstream holds the adjacent round's radius here at every
                    // corner; this holds it only at a corner calculated as constant radius, as
                    // the first round's search and retry do. Where the side edge is not square
                    // to the round's edge, the ball meeting it is not the end's, and the end
                    // radius put the rail's end off the round.
                    let temp_si = if corners.corner(corner)?.is_calc_as_const_rad() {
                        Some(si)
                    } else {
                        None
                    };
                    let r = rail_edgeuse_intersect(
                        self,
                        k,
                        g2,
                        solvers,
                        target,
                        temp_si,
                        other_rail_index,
                        curr_eu2,
                        guess,
                        &mut tsect2,
                    );
                    if r.is_err() {
                        self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
                    }
                    if let Some(p) = r? {
                        found = true;
                        edgeuse_parameter2 = p;
                        break;
                    }
                }
                if !found && step2 > 0 {
                    let fs = solvers.solver_mut(g2_si)?;
                    fs.set_extension_factor(2.0 * orig_g2_ext);
                    let retry_si = corners
                        .corner(corner)?
                        .is_calc_as_const_rad()
                        .then_some(g2_si);
                    for &guess in &curr_guesses2 {
                        let _ = solvers.solver(g2_si)?;
                        let r = rail_edgeuse_intersect(
                            self,
                            k,
                            g2,
                            solvers,
                            target,
                            retry_si,
                            other_rail_index,
                            curr_eu2,
                            guess,
                            &mut tsect2,
                        );
                        if r.is_err() {
                            self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
                        }
                        if let Some(p) = r? {
                            found = true;
                            edgeuse_parameter2 = p;
                            break;
                        }
                    }
                }
                if found || !two_distinct || curr_closed2 {
                    break;
                }
                let far = if edge::start_vertex(target, curr_edge2)? == curr_near2 {
                    edge::end_vertex(target, curr_edge2)?
                } else if edge::end_vertex(target, curr_edge2)? == curr_near2 {
                    edge::start_vertex(target, curr_edge2)?
                } else {
                    None
                };
                let tol_deg = crate::math::rad_to_deg(corners.corner(corner)?.tangency_tol_radians);
                let next = match far {
                    Some(far) => {
                        crate::blend::blend_corner::end::side_edgeuse_across_seam_or_split_vertex(
                            k, target, curr_eu2, far, tol_deg,
                        )?
                    }
                    None => None,
                };
                if let (Some(next), Some(far)) = (next, far) {
                    if depth + step2 >= crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS {
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::SideEdgeChainPastBound {
                                steps: crate::blend::blend_corner::end::SIDE_EDGE_CHAIN_STEPS,
                            },
                        ));
                    }
                    curr_eu2 = next;
                    curr_near2 = Some(far);
                    step2 += 1;
                    continue;
                }
                break;
            }
            // Not upstream (#29741): both rails end at this one vertex. Where the second
            // rail's end was found away from the first's on the side edge (farther than the
            // zone tolerance, within which points are one), it is sought again from the
            // first's, and the end found there replaces it if it is the first's. The guesses
            // from the radius alone can lie nearer another crossing of the rail's offset with
            // the side edge (where a face cuts a cylinder at a shallow angle, the ball that
            // touches the cylinder's surface past the edge that cut it away), which the solve
            // then finds. Ends that agree are left as found, to the last bit.
            let side_edge2 = eu1::edge(target, curr_eu2)?;
            if let Some((e, t1)) = first_end.filter(|&(e, _)| found && Some(e) == side_edge2) {
                let zone = k.tolerances.zone_tol_3d;
                let on_edge = |target: &Brep, t: f64| -> Result<Point3> {
                    edge::curve(target, e)?
                        .ok_or_else(|| edge_without_curve(OP, e))?
                        .evaluate_point(k, t)
                };
                let first = on_edge(target, t1)?;
                if on_edge(target, edgeuse_parameter2)?.distance(first) > zone {
                    let si = RailSolvers::geom_solver(self, g2)?;
                    let _ = solvers.solver(si)?;
                    let temp_si = corners.corner(corner)?.is_calc_as_const_rad().then_some(si);
                    let mut again = tsect2.clone();
                    // a failed search leaves the end found first
                    if let Ok(Some(t2)) = rail_edgeuse_intersect(
                        self,
                        k,
                        g2,
                        solvers,
                        target,
                        temp_si,
                        other_rail_index,
                        curr_eu2,
                        t1,
                        &mut again,
                    ) {
                        if on_edge(target, t2)?.distance(first) <= zone {
                            tsect2 = again;
                            edgeuse_parameter2 = t2;
                        }
                    }
                }
            }
            self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);

            // when no intersection was found
            if !found {
                self.fillet_vertex_mut(v)?
                    .set_status(FilStatus::SolverNotConverge);
                return Ok(());
            }

            if two_distinct {
                self.fillet_vertexuse_mut(vu2)?
                    .set_side_edgeuse(Some((curr_eu2, depth + step2)));
                if let Some((eu1_found, s1)) = g1_found {
                    if s1 > 0 && step2 > 0 {
                        self.fillet_vertex_mut(v)?.set_point_class(
                            crate::intersect::point_class::PointClassType::Edgeuse,
                            Some(EntityRef::Edgeuse(eu1_found)),
                        );
                    } else if s1 > 0 && step2 == 0 {
                        // Keep `v`'s classification on the starting piece `E_0` (which `g2`
                        // landed on) and align `v`'s point and `original_t_param` with `E_0`
                        // so `point_class` and `original_t_param` stay consistent even if
                        // `adjust_topology` does not split `v`.
                        let pnt2 =
                            rail_surface_point(self, k, solvers, g2, other_rail_index, &tsect2)?;
                        set_vertex_point(self.brep_mut(), v, pnt2)?;
                        self.fillet_vertex_mut(v)?
                            .set_original_t_param(edgeuse_parameter2);
                    }
                }
            }

            if fillet_geom1 == fillet_geom2 {
                // Seam cases
                let bin = evaluate_binormal(
                    k,
                    target,
                    curr_eu2,
                    edgeuse_parameter2,
                    false,
                    &BinormalOptions::default(),
                )?;
                let other_index = other_srf(other_rail_index, OP)?.index();
                let other_surf = solvers
                    .offset_surface(self, g2, other_index)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::RailOffsetSurface))?
                    .base_surface();
                let mut other_uv = tsect2.uv_pos(srf(other_index, OP)?);
                adjust_uv_on_seam(k, other_surf, bin.binormal, &mut other_uv)?;
                *tsect2.uv_pos_mut(srf(other_index, OP)?) = other_uv;
                self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
            }

            // Calculate Mate if needed (at most two)
            for jj in 0..2 {
                let Some(mate) = self.fillet_vertex(v)?.mate(jj) else {
                    continue;
                };
                if self.fillet_vertex(mate)?.is_processed() {
                    continue;
                }
                if self.vu_at_rail_end(mate, Some(g2), None, None)?.is_none() {
                    continue;
                }
                let face = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassFace))?;
                let other_index = other_srf(other_rail_index, OP)?;
                let uv1 = tsect2.uv_pos(other_index);
                let pnt1 =
                    mate_point(self, k, solvers, target, g2, other_index.index(), face, uv1)?;
                self.set_processed(mate, uv1, pnt1)?;
                break;
            }

            // done with this FilletVertex
            self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);

            // Not upstream: two chamfers held at every station can meet the side edge at two
            // heights, where their faces lean differently (the foot of a loft from a circle).
            // The first one's then placed the vertex, so the corner depended on the order the
            // edges were given in, and one chamfer's trace could be led to an end off its own
            // stations. The one that meets it farther from the corner places it, as the finished
            // corner has it, whichever is first (`one_place_for_two_chamfers`).
            if let (None, None, Some(g1), Some((e, t1))) =
                (opt_fg, placed_by, fillet_geom1, first_end)
            {
                // (the fixed guesses run away from the corner's end of the edge both lie on)
                let [_, by_corner, .., past_corner] = curr_guesses2;
                let farther = if by_corner < past_corner {
                    edgeuse_parameter2 > t1
                } else {
                    edgeuse_parameter2 < t1
                };
                if farther
                    && Some(e) == side_edge2
                    && self.one_place_for_two_chamfers(solvers, v, [g1, g2])?
                {
                    let curve = edge::curve(target, e)?.ok_or_else(|| edge_without_curve(OP, e))?;
                    let first = curve.evaluate_point(k, t1)?;
                    let second = curve.evaluate_point(k, edgeuse_parameter2)?;
                    if second.distance(first) > k.tolerances.zone_tol_3d {
                        return self.calc_rail_int_edgeuse_with_solvers(
                            k,
                            v,
                            opt_fg,
                            corners,
                            solvers,
                            target,
                            near,
                            Some(g2),
                            depth,
                        );
                    }
                }
            }
        }

        Ok(())
    }

    /// Whether the farther of the two ends of `geoms` on the side edge places the vertex `v`: two
    /// chamfers, each held at every station, neither rolled over a smooth edge the whole length,
    /// and no mate, which one of the two places by the face it lies on. Only in
    /// [`crate::blend::fillet_executive::session::with_corner_stations`].
    ///
    /// # Errors
    /// Those of the lookups.
    fn one_place_for_two_chamfers(
        &self,
        solvers: &RailSolvers<'_>,
        v: VertexId,
        geoms: [FilletGeomId; 2],
    ) -> Result<bool> {
        let [g1, g2] = geoms;
        if !crate::blend::fillet_executive::session::corner_stations()
            || g1 == g2
            || self.fillet_vertex(v)?.mate(0).is_some()
        {
            return Ok(false);
        }
        for g in geoms {
            let solver = solvers.solver(RailSolvers::geom_solver(self, g)?)?;
            if solver.station_size().is_none() || rolls_anywhere(self, solvers, g)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// `SmFilletVertex::CalcVertOnCrossSection(pOptEdgeParam)`: the vertex on the
    /// cross-sectional plane of the filleted edge at the corner vertex (or at
    /// `opt_edge_param`), solved by `PointOnPlaneSolve` from the vertex's UV points on
    /// the two faces (stepped off the edge first where a surface's first derivatives are
    /// nearly parallel, and again, up to three tries, when the solve fails); its other
    /// rail end and its mate get the matching points.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, solver, edge use, curve or surface; `SM_ERR`
    /// without a fillet geometry; those of the evaluations; those of [`CornerLookup::corner`]
    /// (`corners` resolves the vertex's corner).
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn calc_vert_on_cross_section(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_edge_param: Option<f64>,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_vert_on_cross_section_with_solvers(
            k,
            v,
            opt_edge_param,
            corners,
            &mut RailSolvers::Indexed(solvers),
            target,
        )
    }

    /// [`Self::calc_vert_on_cross_section`] with the live session's concrete solvers of
    /// the vertex's geometries (`PointOnPlaneSolve` is the concrete solver's virtual).
    ///
    /// # Errors
    /// As [`Self::calc_vert_on_cross_section`]; an unresolved geometry solver.
    pub fn calc_vert_on_cross_section_with_live_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_edge_param: Option<f64>,
        corners: CornerLookup<'_>,
        solvers: Vec<(FilletSolverId, &mut dyn FilletSolverOps)>,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_vert_on_cross_section_with_solvers(
            k,
            v,
            opt_edge_param,
            corners,
            &mut RailSolvers::LiveSet(solvers),
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn calc_vert_on_cross_section_with_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        opt_edge_param: Option<f64>,
        corners: CornerLookup<'_>,
        solvers: &mut RailSolvers<'_>,
        target: &mut Brep,
    ) -> Result<()> {
        const OP: &str = OP_CROSS;
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| no_corner(OP))?;
        let cp_vertex = corners.corner(corner)?.filleted_vertex();

        // Determine where the cross-sectional plane is
        let geoms = self.vertex_fillet_geoms(v)?;
        let total_geoms = geoms.len();
        let fillet_geom1 = *geoms
            .first()
            .ok_or_else(|| invalid_set_up(OP, FilletSetUp::VertexGeoms))?;
        let s1 = self.geom_solver_id(fillet_geom1, OP)?;
        let fs1 = solvers.solver(s1)?;
        let eu = solver_edgeuse(fs1, 0, OP)?;
        let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
        let ivl = edge::interval(target, e)?;
        let owner_zone_tol_3d = Some(edge::tolerance(target, e)?);
        let mut vert_at_edge_start = true;
        let mut param = ivl.min();
        if let Some(p) = opt_edge_param {
            param = p;
        } else if edge::start_vertex(target, e)? != cp_vertex {
            param = ivl.max();
            vert_at_edge_start = false;
        }
        let curve = edge::curve(target, e)?
            .ok_or_else(|| edge_without_curve(OP, e))?
            .clone();
        let pv = curve.evaluate(k, param, 1, true, true)?;
        let plane_orig = pv
            .first()
            .copied()
            .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
        let plane_normal = pv
            .get(1)
            .copied()
            .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
        let (vu1, mut tsect) = self.rail_end_tsect(v, Some(fillet_geom1), None, OP)?;

        // the vertex's UV points on the solver's two faces
        let vertexuses = match cp_vertex {
            Some(cv) => vertex::vertexuses(target, cv)?,
            None => return Err(missing_set_up(OP, FilletSetUp::CornerVertex)),
        };
        let mut uvs = [Point2::new(0.0, 0.0); 2];
        for (i, slot) in uvs.iter_mut().enumerate() {
            let face = eu1::face(target, solver_edgeuse(fs1, i, OP)?)?;
            for &vu in &vertexuses {
                let fu = vertexuse_unit::faceuse(target, vu)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::VertexUseFaceUse))?;
                if target.faceuse(fu)?.face == face {
                    // its status is ignored upstream (the point is then whatever the
                    // call left; here the previous value); fork 9b7cd48 passes this on
                    // (SER)
                    *slot = vertexuse_unit::compute_uv_point(k, target, vu, true)?;
                    break;
                }
            }
        }

        // Determine if we need to step off the edge to avoid convergence problems
        let stepoff_dist = solver_surface(fs1, 0, OP)?.offset_distance().abs();
        let mut curve_stepoff_dist = stepoff_dist;
        let curve_len = curve.approximate_length(k, &ivl, 10, false)?.0;
        let max_stepoff_dist = curve_len * 0.15;
        if curve_stepoff_dist > max_stepoff_dist {
            curve_stepoff_dist = max_stepoff_dist;
        }
        if !vert_at_edge_start {
            curve_stepoff_dist = -curve_stepoff_dist;
        }

        for j in 0..2 {
            let surf = solver_surface(fs1, j, OP)?;
            let uv = uvs.get(j).copied().unwrap_or(Point2::new(0.0, 0.0));
            let flags = EvaluateFlags {
                u_side: Side::Left,
                v_side: Side::Left,
                only_upper_half: true,
                non_zero_tangents: true,
            };
            let m = surf.evaluate(k, uv, 1, 1, flags)?;
            let du = m
                .get(1)
                .and_then(|r| r.first())
                .copied()
                .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
            let dv = m
                .first()
                .and_then(|r| r.get(1))
                .copied()
                .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
            let deg = rad2deg(du.angle_between(dv)?);
            if !(30.0..=150.0).contains(&deg) {
                // May lead to potential failures, step off the boundary: along the
                // edge first, then off the boundary edge
                param = arc_length_param(
                    k,
                    &curve,
                    param,
                    2.0 * curve_stepoff_dist,
                    owner_zone_tol_3d,
                    OP,
                )?;
                uvs = find_stepoff_uv(k, target, fs1, param, stepoff_dist)?;
                break;
            }
        }

        let domain1 = solver_surface(fs1, 0, OP)?.natural_uv_domain_with_nurb(k)?;
        let domain2 = solver_surface(fs1, 1, OP)?.natural_uv_domain_with_nurb(k)?;
        let mut found_solution = false;

        // If the solver doesn't succeed the first time, step off along the edge.
        for _ in 0..3 {
            let [u0, u1] = uvs;
            let (found, t) = point_on_plane_solve(
                k,
                solvers.solver_ops_mut(s1)?,
                None,
                plane_orig,
                plane_normal,
                &domain1,
                &domain2,
                u0,
                u1,
                &tsect,
            )?;
            found_solution = found;
            tsect = t;
            if found_solution {
                break;
            }

            // No solution found there, step off the vertex along the edge and again
            param = arc_length_param(k, &curve, param, curve_stepoff_dist, owner_zone_tol_3d, OP)?;
            uvs = find_stepoff_uv(k, target, solvers.solver(s1)?, param, stepoff_dist)?;
        }
        self.fillet_vertexuse_mut(vu1)?.set_tsect_pnt(&tsect);

        if !found_solution {
            self.fillet_vertex_mut(v)?
                .set_status(FilStatus::SolverNotConverge);
            return Ok(());
        }

        let face1 = as_face(self.fillet_vertex(v)?.point_class_object(), OP)?;
        let mut rail_index = 0;
        if eu1::face(target, eu)? != face1 {
            rail_index = 1;
        }
        let uv1 = tsect.uv_pos(srf(rail_index, OP)?);
        let pnt1 = face_surface(target, face1, OP)?.evaluate_point(k, uv1)?;
        self.set_processed(v, uv1, pnt1)?;

        let mut other_rail_index = 0;
        let vu2 = if total_geoms == 1 {
            other_rail_index = rail_index;
            self.vu_at_rail_end(v, Some(fillet_geom1), Some(vu1), None)?
        } else {
            let fillet_geom2 = *geoms.get(1).ok_or_else(|| defect(OP, SECOND_GEOM))?;
            let vu2 = self.vu_at_rail_end(v, Some(fillet_geom2), Some(vu1), None)?;
            let s2 = self.geom_solver_id(fillet_geom2, OP)?;
            let eu2 = solver_edgeuse(solvers.solver(s2)?, 0, OP)?;
            if eu1::face(target, eu2)? != face1 {
                other_rail_index = 1;
            }
            vu2
        };
        if let Some(vu2) = vu2 {
            let mut tsect2 = self.fillet_vertexuse(vu2)?.tsect_pnt().clone();
            *tsect2.uv_pos_mut(srf(other_rail_index, OP)?) = tsect.uv_pos(srf(rail_index, OP)?);
            *tsect2.uv_pos_mut(other_srf(other_rail_index, OP)?) =
                tsect.uv_pos(other_srf(rail_index, OP)?);
            self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
        }

        // Calculate Mate if needed
        let Some(mate) = self.fillet_vertex(v)?.mate(0) else {
            return Ok(());
        };
        if self
            .vu_at_rail_end(mate, Some(fillet_geom1), None, None)?
            .is_none()
        {
            return Ok(());
        }
        let face2 = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?;
        let uv2 = tsect.uv_pos(other_srf(rail_index, OP)?);
        let pnt2 = face_surface(target, face2, OP)?.evaluate_point(k, uv2)?;
        self.set_processed(mate, uv2, pnt2)?;
        Ok(())
    }

    /// The fork's `SmFilletVertex::CalcJoinSection` (`SmBlendCornerJoin.cpp`, 543d25a;
    /// WR-697): a Join's shared section (`SM_FV_JOIN_SECTION` `v` and its mate), each
    /// blend's section in the plane through the corner's vertex square to the first
    /// blend's edge there. Each blend's section is its ball's: `PointOnPlaneSolve` on the
    /// blend's own faces, started from the ball's feet at the vertex (the vertex stepped
    /// the ball's radius along each face's binormal of the edge). It sets the blend's rail
    /// end here (and a closed blend's other one). The section's ends are the first
    /// blend's feet, on `v`'s face and on its mate's.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, mate, faces, filleted vertex, solver, edge
    /// use, edge, curve, offset or base surface or rail-end vertex use; `SM_ERR` without a
    /// fillet geometry and, after setting `SM_FV_SOLVER_NOT_CONVERGE`, when a blend has
    /// no ball in the plane; a stationwise cliff join whose contact points differ;
    /// those of the evaluations and solves.
    pub fn calc_join_section(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_join_section_with_solvers(
            k,
            v,
            corners,
            &mut RailSolvers::Indexed(solvers),
            target,
        )
    }

    /// [`Self::calc_join_section`] with the live session's concrete solvers of the
    /// vertex's geometries (`PointOnPlaneSolve` is the concrete solver's virtual).
    ///
    /// # Errors
    /// As [`Self::calc_join_section`]; an unresolved geometry solver.
    pub fn calc_join_section_with_live_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: Vec<(FilletSolverId, &mut dyn FilletSolverOps)>,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_join_section_with_solvers(
            k,
            v,
            corners,
            &mut RailSolvers::LiveSet(solvers),
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one fork routine
    fn calc_join_section_with_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut RailSolvers<'_>,
        target: &mut Brep,
    ) -> Result<()> {
        const OP: &str = OP_JOIN;
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| no_corner(OP))?;
        let mate = self
            .fillet_vertex(v)?
            .mate(0)
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::Mate))?;
        let first_face = as_face(self.fillet_vertex(v)?.point_class_object(), OP)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassFace))?;
        let other_face = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassFace))?;
        let owner = corners.corner(corner)?;
        let at_cliff = owner
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_cliff_join);
        let cp_vertex = owner
            .filleted_vertex()
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::CornerVertex))?;
        let seam_face = owner.seam_short_of_rails;

        let geoms = self.vertex_fillet_geoms(v)?;
        if geoms.is_empty() {
            return Err(invalid_set_up(OP, FilletSetUp::VertexGeoms));
        }

        // the plane: through the vertex, square to the first blend's edge
        let mut plane_orig = Point3::default();
        let mut plane_normal = Vec3::default();
        // Not the fork's (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): whether
        // a blend of the join rolled a rail over a smooth far edge of its face
        let mut any_rolled = false;
        let mut stationwise = false;
        for &g in &geoms {
            let fs = solvers.solver(self.geom_solver_id(g, OP)?)?;
            any_rolled |= fs.rolled_faces.iter().any(Option::is_some);
            stationwise |= fs.station_size().is_some();
        }
        let check_cliff = at_cliff && stationwise && !any_rolled && geoms.len() == 2;
        let mut cliff_section = None;
        let mut ends = None;
        // the feet found so far where the join is of an edge split at a tangent seam
        // (`FilletSolver::seam_split`), each with the face its blend rolls on there
        let mut feet_found: Vec<(Option<FaceId>, Point3)> = Vec::new();
        if let Some(&g) = geoms.first() {
            let fs = solvers.solver(self.geom_solver_id(g, OP)?)?;
            let eu = solver_edgeuse(fs, 0, OP)?;
            let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
            let ivl = edge::interval(target, e)?;
            let param = if edge::start_vertex(target, e)? == Some(cp_vertex) {
                ivl.min()
            } else {
                ivl.max()
            };
            let pv = edge::curve(target, e)?
                .ok_or_else(|| edge_without_curve(OP, e))?
                .evaluate(k, param, 1, true, true)?;
            plane_orig = pv
                .first()
                .copied()
                .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
            plane_normal = pv
                .get(1)
                .copied()
                .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
        }
        // The pieces of such an edge meet in one ball: where the first one's blend is rolled over
        // and another's rolls on its own faces, that one's ball is found first, for its feet alone
        let mut leads = None;
        for (gg, &g) in geoms.iter().enumerate() {
            let fs = solvers.solver(self.geom_solver_id(g, OP)?)?;
            let on_its_own = fs.rolled_faces.iter().all(Option::is_none);
            if !fs.seam_split || (gg == 0 && on_its_own) {
                break;
            }
            if on_its_own {
                leads = Some((gg, g));
                break;
            }
        }
        let in_turn = geoms.iter().copied().enumerate();
        let in_turn = leads
            .into_iter()
            .map(|(gg, g)| (gg, g, true))
            .chain(in_turn.map(|(gg, g)| (gg, g, false)));
        for (gg, g, feet_alone) in in_turn {
            let sid = self.geom_solver_id(g, OP)?;
            let fs = solvers.solver(sid)?;
            let eu = solver_edgeuse(fs, 0, OP)?;
            let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
            let ivl = edge::interval(target, e)?;
            let param = if edge::start_vertex(target, e)? == Some(cp_vertex) {
                ivl.min()
            } else {
                ivl.max()
            };
            // the ball's feet at the vertex, on each of the blend's faces
            let mut uvs = [Point2::new(0.0, 0.0); 2];
            // (#21940) the solver's rail on the face whose seam ends inside the band
            let mut seam_rail = None;
            // Not upstream (#16948): the side that rides an edge up to a point takes its
            // parameters from the other side's, below: a foot dropped on its support finds every
            // angle of the pipe equally near
            let rides = crate::blend::ride_to_point::riding_side(solvers.solver(sid)?);
            for (ii, slot) in uvs.iter_mut().enumerate() {
                if rides == Some(ii) {
                    continue;
                }
                let fs = solvers.solver(sid)?;
                let side_eu = solver_edgeuse(fs, ii, OP)?;
                let on_seam_face = seam_face.is_some() && eu1::face(target, side_eu)? == seam_face;
                let offset = solver_surface(fs, ii, OP)?;
                let distance = offset.offset_distance().abs();
                let base = offset.base_surface().clone();
                let b = evaluate_binormal(
                    k,
                    target,
                    side_eu,
                    param,
                    false,
                    &BinormalOptions::default(),
                )?;
                let bin = b.binormal * distance;
                // Not the fork's (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): a
                // rail rolled over a smooth far edge of its face rolls on the face beyond, whose
                // surface the edge use's parameters are not on. Its foot is the vertex stepped
                // into the edge use's face, taken to the nearest point of the rolled-over edge
                // (on the face beyond) and dropped on that face's surface.
                // The join is on the supports continued across the sharp rim.
                // Project onto the infinite plane. A trimmed drop would pin this
                // foot to the old rim and shorten the chord.
                if at_cliff {
                    if let SurfaceKind::Plane(plane) = base.kind() {
                        *slot = plane.project_point_to_uv_domain(b.point + bin);
                        continue;
                    }
                }
                if let Some(onto) = fs.rolled_faces.get(ii).copied().flatten() {
                    // The pieces of an edge split at a tangent seam meet in one ball: where the
                    // earlier one's foot lies on the face beyond too, the solve starts from it. The
                    // nearest point of the rolled-over edge can be that edge's end, half a radius
                    // and more from the foot, and from there the solve can end on another section
                    // altogether.
                    let own_other = match fs.rolled_faces.get(1 - ii).copied().flatten() {
                        Some(face) => Some(face),
                        None => eu1::face(target, solver_edgeuse(fs, 1 - ii, OP)?)?,
                    };
                    if let Some(uv) =
                        foot_shared_with(k, &base, &feet_found, own_other, fs.approx_tol_3d)?
                    {
                        *slot = uv;
                        continue;
                    }
                    let tangency = fs.tangency_tolerance;
                    let foot = b.point + bin;
                    let Some(from) = eu1::face(target, side_eu)? else {
                        return Err(Failure::new(
                            OP,
                            BlendFailure::Solver(SolverFailure::EdgeUseWithoutFace),
                        )
                        .with_status(SM_ERR)
                        .into_error());
                    };
                    let seed = crate::blend::fillet_tangent_rollover::rolled_edge_point(
                        k, target, from, onto, foot, tangency,
                    )?
                    .unwrap_or(foot);
                    let domain = base.natural_uv_domain_with_nurb(k)?;
                    let dropped = base.drop_point::<NoObject>(
                        k,
                        seed,
                        &domain,
                        &DropPointOptions::default(),
                    )?;
                    if !dropped.success {
                        // the rolled rail's foot does not drop onto the face beyond
                        return Err(defect(OP, FOOT_NO_DROP));
                    }
                    *slot = dropped.result_uv;
                    continue;
                }
                // Not the fork's: the foot is the surface's point nearest the vertex stepped
                // along the binormal, solved in 3D from the edge use's parameters, which keep it
                // on the edge use's side of a seam. The fork stepped the parameters by the
                // binormal's first-order image, which is no foot where the parameterisation is
                // singular on or near the step: at a sphere's pole the image is unbounded, and
                // from a vertex a few degrees off a pole the step crosses it onto the wrong
                // meridian. The section solve then starts away from the ball and cannot reach it.
                let domain = base.natural_uv_domain_with_nurb(k)?;
                let dropped = base.drop_point::<NoObject>(
                    k,
                    b.point + bin,
                    &domain,
                    &DropPointOptions {
                        guess_uv: Some(b.uv),
                        ..DropPointOptions::default()
                    },
                )?;
                if !dropped.success {
                    // the foot does not drop onto the surface: a defect, as for a rolled
                    // rail's foot above
                    return Err(defect(OP, FOOT_NO_DROP));
                }
                // a closed surface names the foot once per period: take the name nearest the
                // edge use's parameters, as the section solve continues from them across a seam
                // (`period_name_nearest`, which leaves a direction collapsing there, a sphere's
                // pole, alone).
                let foot = crate::blend::fillet_solver::p1::period_name_nearest(
                    k,
                    &base,
                    dropped.result_uv,
                    b.uv,
                )?;
                // Not the fork's (tangency-labs/solidcraft#21940): at a Join whose side seam ends
                // inside the band (`FilletCorner::seam_short_of_rails`, this foot's face: a
                // sphere turned so that its seam runs from a closed rim's vertex into the face,
                // ending at a pole short of the rails), the rails never cross the seam, and the
                // name nearest the edge use's parameters, on the seam's other side, lies past the
                // domain's end: the foot's name in the domain is taken (the same point of the
                // surface, moved by whole periods only). Where the rails do cross the seam at
                // the vertex, the name on the edge use's side stays, as above.
                if on_seam_face {
                    seam_rail = Some(ii);
                }
                let foot = if on_seam_face
                    && !domain.contains_point(foot, 0.0)
                    && domain.contains_point(dropped.result_uv, 0.0)
                {
                    dropped.result_uv
                } else {
                    foot
                };
                *slot = foot;
            }

            if let Some(rail) = rides {
                let fs = solvers.solver(sid)?;
                let [uv0, uv1] = uvs;
                let held = if rail == 0 { uv1 } else { uv0 };
                let foot = crate::blend::ride_to_point::riding_foot(k, fs, rail, held)?
                    .ok_or_else(|| defect(OP, FOOT_NO_DROP))?;
                if let Some(slot) = uvs.get_mut(rail) {
                    *slot = foot;
                }
            }

            let (vu, tsect) = self.rail_end_tsect(v, Some(g), None, OP)?;
            let fs = solvers.solver(sid)?;
            let mut domain1 = solver_surface(fs, 0, OP)?.natural_uv_domain_with_nurb(k)?;
            let mut domain2 = solver_surface(fs, 1, OP)?.natural_uv_domain_with_nurb(k)?;
            let [uv0, uv1] = uvs;
            if at_cliff {
                domain1.add_point(uv0);
                domain2.add_point(uv1);
            }
            // (#21940) the blend's rails never cross the seam that ends inside the band: its rail
            // ends' feet on that face keep their names in the domain (`c1_collect_points`). Set
            // each time the section is solved, so a corner rebuilt without such a seam (another
            // size, another pass) names them as upstream again.
            solvers.solver_ops_mut(sid)?.solver_mut().rail_end_names = match seam_rail {
                Some(rail) => crate::blend::fillet_solver::p1::RailEndNames::InDomain { rail },
                None => crate::blend::fillet_solver::p1::RailEndNames::TrimCurveSide,
            };
            let (found, tsect) = point_on_plane_solve(
                k,
                solvers.solver_ops_mut(sid)?,
                // The constant-distance solver seeds from the other edge use.
                (at_cliff && stationwise).then_some(&mut *target),
                plane_orig,
                plane_normal,
                &domain1,
                &domain2,
                uv0,
                uv1,
                &tsect,
            )?;
            if feet_alone {
                if found {
                    feet_found.extend(feet_with_faces(k, target, solvers.solver(sid)?, &tsect)?);
                }
                continue;
            }
            if !found {
                if !check_cliff {
                    self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);
                }
                self.fillet_vertex_mut(v)?
                    .set_status(FilStatus::SolverNotConverge);
                // SER_MSG: no ball of the blend lies in the shared section's plane
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::JoinSectionNotConverged { blend: gg },
                ));
            }
            if check_cliff {
                let fs = solvers.solver(sid)?;
                let first = self.rail_index_of_vertexuse(g, Some(vu))?;
                let feet = cliff_section_feet(k, fs, &tsect, first)?;
                let tol = fs.approx_tol_3d.max(target.tolerance());
                let rail_ends = [Some(vu), self.vu_at_rail_end(v, Some(g), Some(vu), None)?];
                if let Some((reference_ends, reference_tsect, reference, reference_tol)) =
                    cliff_section.take()
                {
                    check_cliff_section(reference, feet, reference_tol + tol)?;
                    for (ends, point) in [(reference_ends, &reference_tsect), (rail_ends, &tsect)] {
                        for end in ends.into_iter().flatten() {
                            self.fillet_vertexuse_mut(end)?.set_tsect_pnt(point);
                        }
                    }
                } else {
                    let [p_first, p_other] = feet;
                    ends = Some((
                        tsect.uv_pos(srf(first, OP)?),
                        p_first,
                        tsect.uv_pos(other_srf(first, OP)?),
                        p_other,
                    ));
                    cliff_section = Some((rail_ends, tsect, feet, tol));
                }
                continue;
            }

            self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);
            // a closed blend's other rail end here
            if let Some(other_vu) = self.vu_at_rail_end(v, Some(g), Some(vu), None)? {
                self.fillet_vertexuse_mut(other_vu)?.set_tsect_pnt(&tsect);
            }

            // the section's ends: the first blend's feet. Not the fork's (solidcore-native,
            // [`crate::blend::fillet_tangent_rollover`]): where a blend of the join rolled a rail
            // over a smooth far edge of its face, those of the first blend whose rails roll on
            // the section's two faces, a rolled rail on the face beyond (`join::rolled_sides`
            // puts the section's end there when only the other blend rolls over); a blend
            // still on its own face there has its feet on that face's surface, not the face
            // beyond's. Not the fork's either: where the first blend has no rail on the
            // section's first face (a side where its face comes to a point at the vertex, which
            // `join::cusp_sides` ends on the other blend's face), those of the blend whose rails
            // lie on the section's two faces, so each foot's parameters are on its face's
            // surface
            let fs = solvers.solver(sid)?;
            let mut rolls_on = [None; 2];
            // Not upstream (#16948): a side that rides an edge up to a point ends its section on
            // the face it rolled off, which the edge bounds (`join::rolled_sides`)
            let rides = crate::blend::ride_to_point::riding_side(fs);
            for (rail, slot) in rolls_on.iter_mut().enumerate() {
                *slot = match fs.rolled_faces.get(rail).copied().flatten() {
                    Some(face) if rides != Some(rail) => Some(face),
                    _ => eu1::face(target, solver_edgeuse(fs, rail, OP)?)?,
                };
            }
            if fs.seam_split {
                feet_found.extend(feet_with_faces(k, target, fs, &tsect)?);
            }
            let first = if !any_rolled && gg == 0 && rolls_on.contains(&Some(first_face)) {
                Some(usize::from(eu1::face(target, eu)? != Some(first_face)))
            } else if ends.is_some() {
                None
            } else {
                match rolls_on {
                    [a, b] if a == Some(first_face) && b == Some(other_face) => Some(0),
                    [a, b] if b == Some(first_face) && a == Some(other_face) => Some(1),
                    _ => None,
                }
            };
            if let Some(first) = first {
                let uv_first = tsect.uv_pos(srf(first, OP)?);
                let uv_other = tsect.uv_pos(other_srf(first, OP)?);
                let foot_on_support = |face, uv| -> Result<Point3> {
                    let surface = face_surface(target, Some(face), OP)?;
                    // (#32012) a plane's own extent may end at the face's edge (a box's side, a
                    // face read from a STEP file): a foot past it is on the plane all the same,
                    // not on that edge
                    let past_extent = matches!(surface.kind(), SurfaceKind::Plane(_))
                        && (at_cliff
                            || !surface
                                .natural_uv_domain_with_nurb(k)?
                                .contains_point(uv, 0.0));
                    if past_extent {
                        let mut extended = surface.clone_for_evaluation()?;
                        crate::surface::surface::p3::set_out_of_bounds_enabled(&mut extended, true);
                        return extended.evaluate_point(k, uv);
                    }
                    surface.evaluate_point(k, uv)
                };
                // its parameters are on the edge's pipe: its end is the pipe's point there,
                // dropped on that face
                let end_on = |rail: usize, face, uv| -> Result<(Point2, Point3)> {
                    if rides != Some(rail) {
                        return Ok((uv, foot_on_support(face, uv)?));
                    }
                    let p = solver_surface(fs, rail, OP)?
                        .base_surface()
                        .evaluate_point(k, uv)?;
                    let surface = face_surface(target, Some(face), OP)?;
                    let dropped = surface.drop_point::<NoObject>(
                        k,
                        p,
                        &surface.natural_uv_domain_with_nurb(k)?,
                        &DropPointOptions::default(),
                    )?;
                    if !dropped.success {
                        return Err(defect(OP, FOOT_NO_DROP));
                    }
                    Ok((dropped.result_uv, p))
                };
                let (uv_first, p_first) = end_on(first, first_face, uv_first)?;
                let (uv_other, p_other) = end_on(usize::from(first == 0), other_face, uv_other)?;
                ends = Some((uv_first, p_first, uv_other, p_other));
            }
        }
        if let Some((uv_first, p_first, uv_other, p_other)) = ends {
            self.set_processed(v, uv_first, p_first)?;
            self.set_processed(mate, uv_other, p_other)?;
        } else {
            // no blend of the join rolls on the two faces its shared section ends on (before
            // the cusp's case, only a rolled blend could leave none: the first blend's rail on
            // the first face always placed the ends)
            return Err(SolidError::blend(
                OP,
                BlendFailure::JoinBlendsRollOffSection,
            ));
        }
        Ok(())
    }

    /// `SmFilletVertex::CalcSetBackVert`: the vertex on the plane normal to the
    /// filleted edge at the corner's set-back distance from the corner vertex, solved by
    /// `PointOnPlaneSolve` from the plane origin's closest points on the solver's
    /// surfaces; its mate gets the matching point.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without corner, solver, edge use, curve, surface or face;
    /// `SM_ERR` without exactly one fillet geometry and unless each surface has exactly
    /// one closest point; those of the evaluations and solves; those of [`CornerLookup::corner`]
    /// (`corners` resolves the vertex's corner).
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn calc_set_back_vert(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &Brep,
    ) -> Result<()> {
        self.calc_set_back_vert_with_solvers(
            k,
            v,
            corners,
            &mut RailSolvers::Indexed(solvers),
            target,
        )
    }

    /// [`Self::calc_set_back_vert`] with the live session's concrete solver of the
    /// vertex's geometry (`PointOnPlaneSolve` is the concrete solver's virtual).
    ///
    /// # Errors
    /// As [`Self::calc_set_back_vert`]; an unresolved geometry solver.
    pub fn calc_set_back_vert_with_live_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: Vec<(FilletSolverId, &mut dyn FilletSolverOps)>,
        target: &Brep,
    ) -> Result<()> {
        self.calc_set_back_vert_with_solvers(
            k,
            v,
            corners,
            &mut RailSolvers::LiveSet(solvers),
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn calc_set_back_vert_with_solvers(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        solvers: &mut RailSolvers<'_>,
        target: &Brep,
    ) -> Result<()> {
        const OP: &str = OP_SETBACK;
        let corner = self
            .fillet_vertex(v)?
            .fillet_corner()
            .ok_or_else(|| no_corner(OP))?;
        let cp_vertex = corners.corner(corner)?.filleted_vertex();

        let geoms = self.vertex_fillet_geoms(v)?;
        let [fillet_geom] = *geoms.as_slice() else {
            return Err(invalid_set_up(OP, FilletSetUp::VertexGeoms));
        };
        let si = self.geom_solver_id(fillet_geom, OP)?;
        let fs = solvers.solver(si)?;
        let eu = solver_edgeuse(fs, 0, OP)?;
        let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))?;
        // each edge's own (the fork's 61547af, GetSetBackDistAlong; the corner's one setback
        // elsewhere)
        let set_back_dist = corners.corner(corner)?.set_back_dist_along(target, e)?;
        let (plane_orig, plane_normal) =
            set_back_frame(k, target, e, cp_vertex, set_back_dist, OP)?;

        let surf1 = solver_surface(fs, 0, OP)?;
        let surf2 = solver_surface(fs, 1, OP)?;
        let domain1 = surf1.natural_uv_domain_with_nurb(k)?;
        let domain2 = surf2.natural_uv_domain_with_nurb(k)?;
        let (vu, tsect) = self.rail_end_tsect(v, Some(fillet_geom), None, OP)?;

        let tol = fs.this_approx_tol_3d();
        let closest = |surf: &crate::surface::offset_surface::OffsetSurface,
                       domain: &Extent2d|
         -> Result<Point2> {
            let surf = Surface::from(surf.clone());
            // the solutions name the surface (`this` of `GlobalPointSolve`), as upstream's
            // do: `IdenticalSolutions` merges near-duplicates within `1e-4` of its domain
            // before the `!= 1` count below
            let solutions = surf.global_point_solve(
                k,
                Some(SurfaceHandle(&surf)),
                domain,
                SolverOperation::Minimize,
                plane_orig,
                zone_tol3d(k, tol),
                None,
                SolutionRequested::All,
            )?;
            let s = match solutions.as_slice() {
                [s] => s,
                [] => return Err(defect(OP, NO_CLOSEST_POINT)),
                feet => {
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::SetBackFootNotUnique { feet: feet.len() },
                    ))
                }
            };
            Ok(Point2::new(s.start.param(0)?, s.start.param(1)?))
        };
        let uv1 = closest(surf1, &domain1)?;
        let uv2 = closest(surf2, &domain2)?;

        // find filletPoint on given plane that satisfies geometry requirements
        let (found, tsect) = point_on_plane_solve(
            k,
            solvers.solver_ops_mut(si)?,
            None,
            plane_orig,
            plane_normal,
            &domain1,
            &domain2,
            uv1,
            uv2,
            &tsect,
        )?;
        self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);
        if !found {
            self.fillet_vertex_mut(v)?
                .set_status(FilStatus::SolverNotConverge);
            return Ok(());
        }
        let face1 = as_face(self.fillet_vertex(v)?.point_class_object(), OP)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PointClassFace))?;
        let mut rail_index = 1;
        if eu1::face(target, eu)? == Some(face1) {
            rail_index = 0;
        }
        let uv1 = tsect.uv_pos(srf(rail_index, OP)?);
        let pnt1 = face_surface(target, Some(face1), OP)?.evaluate_point(k, uv1)?;
        self.set_processed(v, uv1, pnt1)?;

        // Calculate Mate if needed
        let Some(mate) = self.fillet_vertex(v)?.mate(0) else {
            return Ok(());
        };
        let Some(vu2) = self.vu_at_rail_end(mate, Some(fillet_geom), None, None)? else {
            return Ok(());
        };
        let mut tsect2 = self.fillet_vertexuse(vu2)?.tsect_pnt().clone();
        for s in [SrfIndex::First, SrfIndex::Second] {
            *tsect2.uv_pos_mut(s) = tsect.uv_pos(s);
        }
        self.fillet_vertexuse_mut(vu2)?.set_tsect_pnt(&tsect2);
        let face2 = as_face(self.fillet_vertex(mate)?.point_class_object(), OP)?;
        let uv2 = tsect.uv_pos(other_srf(rail_index, OP)?);
        let pnt2 = face_surface(target, face2, OP)?.evaluate_point(k, uv2)?;
        self.set_processed(mate, uv2, pnt2)?;
        Ok(())
    }

    // ---- fillet edges ----------------------------------------------------------------

    /// The first `SM_FE_RAIL` edge at fillet vertex `v` (`GetEdges` order).
    pub(crate) fn first_rail_at(&self, v: VertexId) -> Result<Option<EdgeId>> {
        for e in vertex::edges(self.brep(), v, None)? {
            if self.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::Rail {
                return Ok(Some(e));
            }
        }
        Ok(None)
    }

    /// `SmFilletEdge::CalcRailRailInterpolation(crContext, pOptCorner)`: the curve of a
    /// rail/rail interpolation edge between its two fillet vertices, tangent to the
    /// incoming rails: in 3D on a planar original face, when a vertex is not a mate or
    /// when a rail has no UV curve (then lifted, reparametrised by arc length and
    /// dropped again), else in the face's UV space (lifted to 3D). The edge gets the 3D
    /// curve, its mate edge use the UV curve. With a corner, the corner's cross-section
    /// solver picks the continuity, and a concave `NxN` corner may replace the curve by a
    /// cubic rail/rail interpolant. At a corner with an ease (the fork's, `e74bbd3`) the
    /// curve is the faired G2 (or G3) interpolant of the rails' ends instead, meeting the
    /// rails curvature-continuously. The drops and lifts run on the original face's own
    /// surface (`target` holds the face): its trimmed surface cache and the face
    /// tolerance it carries.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without original face, B-spline surface, rail, edge use or
    /// curve; `SM_ERR` when a vertex does not drop onto its rail within 100 times the
    /// tolerance or a drop gives other than one UV curve; those of the evaluations,
    /// constructions, lifts and `SmSurface::DropCurve` (and of the face's surface cache
    /// the drops make); those of [`CornerLookup::corner`] (`corners`
    /// resolves `opt_corner`) and of the corner's `TestRailRailInterpolationCurve`.
    pub fn calc_rail_rail_interpolation(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        opt_corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_rail_interpolation_with_solvers(
            k,
            e,
            opt_corner,
            corners,
            &mut InterpolationSolvers::Indexed(solvers),
            target,
        )
    }

    /// [`Self::calc_rail_rail_interpolation`] with the retained solvers of a live
    /// executive session ([`super::p5::FilletEdgeContext`]).
    ///
    /// # Errors
    /// As [`Self::calc_rail_rail_interpolation`]; those of
    /// [`super::p5::FilletEdgeContext::solver_pair_ops_mut`] where a concave `NxN`
    /// corner's curve crosses the corner (the cubic interpolant's rail/rail solve runs
    /// on the live concrete solvers).
    pub fn calc_rail_rail_interpolation_with_context(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        opt_corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        context: &mut dyn super::p5::FilletEdgeContext,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_rail_rail_interpolation_with_solvers(
            k,
            e,
            opt_corner,
            corners,
            &mut InterpolationSolvers::Context(context),
            target,
        )
    }

    #[allow(clippy::too_many_lines)] // one upstream routine
    fn calc_rail_rail_interpolation_with_solvers(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        opt_corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &mut InterpolationSolvers<'_>,
        target: &mut Brep,
    ) -> Result<()> {
        const OP: &str = OP_INTERP;
        let mut fsg_type = FilletSurfaceGeneratorType::Circular; // Default
        let mut num_derivatives: usize = 1; // 0 - linear; 1, 2, or 3 for G1, G2 or G3

        // when given a corner - use its properties to pick a lNumDerivatives value
        if let Some(corner) = opt_corner {
            let mut fillet_edges = Vec::new();
            corners.corner(corner)?.fillet_edges(&mut fillet_edges);
            let total_edges = fillet_edges.len();
            if total_edges <= 4 {
                let index = fillet_edges
                    .iter()
                    .position(|&x| x == e)
                    .ok_or_else(|| invalid_set_up(OP, FilletSetUp::InterpolationEdgeAtCorner))?;
                let test_edge = *fillet_edges
                    .get((index + 2) % total_edges)
                    .ok_or_else(|| defect(OP, INDEX_IN_LIST))?;
                if self.fillet_edge(test_edge)?.fillet_edge_type() != FilletEdgeType::CrossSection {
                    return Err(invalid_set_up(OP, FilletSetUp::OppositeCrossSection));
                }
                let prim_eu = primary_edgeuse(self.brep(), test_edge)?
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::PrimaryEdgeUse))?;
                let fillet_geom = self
                    .fillet_edgeuse(prim_eu)?
                    .fillet_geom()
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::CrossSectionGeom))?;
                let id = self.geom_solver_id(fillet_geom, OP)?;
                let fsg = solvers
                    .solver(id, OP)?
                    .fillet_surface_generator()
                    .ok_or_else(|| missing_set_up(OP, FilletSetUp::SurfaceGenerator))?;
                fsg_type = fsg.fillet_surface_generator_type();
                num_derivatives = match fsg_type {
                    FilletSurfaceGeneratorType::Linear => 0,
                    FilletSurfaceGeneratorType::BlendCurve => {
                        usize::try_from(fsg.continuity().unwrap_or(1)).unwrap_or(1)
                    }
                    _ => 1,
                };
            }
        }
        // The fork's (tangency-labs/smlib `e74bbd3`, #1376): at a corner whose rounds ease
        // into their curvature-continuous sections before the setback
        // (`SmFilletCorner::m_dEaseDist`), the curve meets each rail curvature-continuously:
        // the G2 interpolation of the rails' ends below, which meets a straight rail with
        // zero curvature. Without an ease (the default) nothing changes.
        let meet_rails_g2 = match opt_corner {
            Some(corner) => corners.corner(corner)?.ease_dist() > 0.0,
            None => false,
        };
        if meet_rails_g2 && num_derivatives < 2 {
            num_derivatives = 2;
        }
        // sPntVec[4]: at most three derivatives are read
        let num_derivatives = num_derivatives.min(3);

        let start_fv = edge::vertex(self.brep(), e)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::EdgeVertices))?;
        let end_fv = edge::other_vertex(self.brep(), e, Some(start_fv))?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::EdgeVertices))?;

        let face = self
            .fillet_edge(e)?
            .original_face()
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::OriginalFace))?;
        // the face's own surface (evaluated as a copy that keeps its owner and the face
        // tolerance: the drops below make its trimmed surface cache on `target`
        // through the face, as `smsurf_GetSurfaceCache` reaches `GetFace()`; the cubic
        // interpolant needs the target B-rep mutably)
        let face_srf = face2::surface(target, face)?
            .ok_or_else(|| face_without_surface(OP, face))?
            .clone_for_evaluation()?;
        let face_srf = &face_srf;
        let handle = Some(CacheObject::Surface(face));
        // SM_CAST_PTR(SmBSplineSurface, ..) and NER: every kind derived from
        // SmBSplineSurface (planes, cones and cylinders, spheres, tori, surfaces of
        // revolution and extrusion), with the NURB its GetDegree reads
        let surf_net = crate::topology::brep::p3::with_nurb(k, face_srf)?.ok_or_else(|| {
            Failure::new(
                OP,
                BlendFailure::MateFaceSurfaceNotBSpline {
                    face,
                    kind: face_srf.type_string(),
                },
            )
            .at(EntityRef::Face(face))
            .into_error()
        })?;
        let uv_domain = face_srf.natural_uv_domain_with_nurb(k)?;
        let tol = face2::tolerance(target, face)?;

        // Determine if we want to work on 2D or 3D
        let mut project_and_lift = false;
        let mut create_crv_on_3d = false;
        let is_plane = match Plane::is_nurb_surface_plane(k, &surf_net, 1.0) {
            Ok(p) => p.is_some(),
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            // an SER status inside is a TRUE return upstream
            Err(_) => true,
        };
        if is_plane
            || self.fillet_vertex(start_fv)?.fillet_vertex_type() != FilletVertexType::Mate
            || self.fillet_vertex(end_fv)?.fillet_vertex_type() != FilletVertexType::Mate
        {
            // planar face, or the special 4x2 concave cases
            create_crv_on_3d = true;
        }

        // Get "incoming" rail-curve parameter at start vertex
        let rail1 = self
            .first_rail_at(start_fv)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::InterpolationEndRail))?;
        let eu1_id = primary_edgeuse(self.brep(), rail1)?
            .and_then(|p| eu1::mate(self.brep(), p).ok().flatten())
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PrimaryEdgeUseMate))?;
        let mut curve1: Option<Curve> = eu1::uv_trim_curve(self.brep(), eu1_id)?.0.cloned();
        if !create_crv_on_3d && curve1.is_none() {
            create_crv_on_3d = true;
            project_and_lift = true;
        }

        let mut start_pnt;
        if create_crv_on_3d {
            curve1 = edge::curve(self.brep(), rail1)?.cloned();
            start_pnt = self.vertex_point(start_fv)?;
        } else {
            let uv = self.fillet_vertex(start_fv)?.original_uv();
            start_pnt = Point3::new(uv.x, uv.y, 0.0);
        }
        let curve1 = curve1.ok_or_else(|| missing_set_up(OP, FilletSetUp::RailCurve))?;

        let mut dropping_tol = tol;
        if !create_crv_on_3d {
            dropping_tol = (uv_domain.size().max_dimension() + 1.0) * EFF_ZERO;
        }

        let drop_onto = |curve: &Curve, pnt: Point3| -> Result<f64> {
            let mut scale = 1.0;
            while scale < 100.1 {
                let d = curve.drop_point(
                    k,
                    &curve.natural_interval(),
                    pnt,
                    None,
                    scale * dropping_tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                if d.success {
                    return Ok(d.parameter);
                }
                scale *= 10.0;
            }
            Err(invalid_set_up(OP, FilletSetUp::RailEndOffRail))
        };
        let param1 = drop_onto(&curve1, start_pnt)?;

        let orient1 = eu1::orientation(self.brep(), eu1_id)?;
        let rail1_vertex = edge::vertex(self.brep(), rail1)?;
        let same_orient1 = !((rail1_vertex != Some(start_fv) && orient1 == OrientType::Same)
            || (rail1_vertex == Some(start_fv) && orient1 == OrientType::Opposite));

        // Get "incoming" rail-curve parameter at end vertex
        let rail2 = self
            .first_rail_at(end_fv)?
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::InterpolationEndRail))?;
        let eu2_id = primary_edgeuse(self.brep(), rail2)?
            .and_then(|p| eu1::mate(self.brep(), p).ok().flatten())
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PrimaryEdgeUseMate))?;
        let mut curve2: Option<Curve> = eu1::uv_trim_curve(self.brep(), eu2_id)?.0.cloned();
        if !create_crv_on_3d && curve2.is_none() {
            create_crv_on_3d = true;
            project_and_lift = true;
        }

        let end_pnt;
        if create_crv_on_3d {
            curve2 = edge::curve(self.brep(), rail2)?.cloned();
            start_pnt = self.vertex_point(start_fv)?;
            end_pnt = self.vertex_point(end_fv)?;
        } else {
            let uv = self.fillet_vertex(end_fv)?.original_uv();
            end_pnt = Point3::new(uv.x, uv.y, 0.0);
        }
        let curve2 = curve2.ok_or_else(|| missing_set_up(OP, FilletSetUp::RailCurve))?;
        let param2 = drop_onto(&curve2, end_pnt)?;

        let orient2 = eu1::orientation(self.brep(), eu2_id)?;
        let rail2_vertex = edge::vertex(self.brep(), rail2)?;
        let same_orient2 = (rail2_vertex != Some(end_fv) && orient2 == OrientType::Same)
            || (rail2_vertex == Some(end_fv) && orient2 == OrientType::Opposite);

        // Calc tangent (and higher derivatives) from the rail at start vertex
        // (the fork's, `e74bbd3`: run backwards, the odd derivatives change sign, the even
        // ones do not; upstream negates every derivative. Only the first derivative is read
        // unless the curve meets the rails G2, so without an ease this is the pinned result.)
        let mut pnt_vec1 = curve1.evaluate(k, param1, num_derivatives, true, true)?;
        if !same_orient1 {
            for d in pnt_vec1.iter_mut().skip(1).take(num_derivatives).step_by(2) {
                *d = -*d;
            }
        }
        // Calc tangent from the other rail
        let mut pnt_vec2 = curve2.evaluate(k, param2, num_derivatives, true, true)?;
        if !same_orient2 {
            for d in pnt_vec2.iter_mut().skip(1).take(num_derivatives).step_by(2) {
                *d = -*d;
            }
        }

        let new_curve = if fsg_type == FilletSurfaceGeneratorType::Linear {
            // Linear cases
            BSplineCurve::create_line_segment(3, start_pnt, end_pnt)?
        } else if !meet_rails_g2 {
            // In G1 cases, we create the 3d curve and then drop it onto the surface
            // (upstream's `TRUE` branch; the fork's `!bMeetRailsG2`: without an ease the
            // G2/G3 fairing branch below is unreachable, as upstream)
            let mut start_vec = pnt_vec1.get(1).copied().unwrap_or(Vec3::UNDEF);
            let mut end_vec = pnt_vec2.get(1).copied().unwrap_or(Vec3::UNDEF);
            interpolate_endpts_and_tangents(start_pnt, end_pnt, &mut start_vec, &mut end_vec, 3)?
        } else {
            // G1, G2 & G3 cases (reached only at an eased corner, the fork's `e74bbd3`)
            g2_rail_rail_curve(
                start_pnt,
                end_pnt,
                &mut pnt_vec1,
                &mut pnt_vec2,
                num_derivatives,
            )?
        };

        // The drop and the re-drop share the face's surface cache (the lift reads the
        // surface's own continuities and makes none): upstream keeps it in the surface's
        // cache slot, the plain cache smsurf_GetSurfaceCache falls back to when the
        // trimmed build fails included, and nothing edits the face between these calls
        let mut services = BrepFaceServices::new(target);

        // p3DCurve, an SmBSplineCurve: a B-spline, or the line / conic iso curve
        // LiftCurve's sm_ExtractIsoCurve makes
        let mut curve_3d: Option<Curve>;
        let mut uv_curve: Option<Curve>;
        if create_crv_on_3d {
            // Compute UV-curve by projecting 3d curve onto the surface
            let c3 = Curve::from(new_curve);
            let uv_curves = surface_drop_curve_with_context(
                k,
                face_srf,
                &uv_domain,
                &c3,
                &c3.natural_interval(),
                tol,
                DropSolveContext {
                    solver: &mut services,
                    handle,
                },
            )?;
            // Will replace the original UV-curve when we have only one result
            if uv_curves.len() != 1 {
                return Err(Failure::new(
                    OP,
                    BlendFailure::InterpolantDropsToCurves {
                        face,
                        curves: uv_curves.len(),
                    },
                )
                .at(EntityRef::Face(face))
                .into_error());
            }
            uv_curve = uv_curves.into_iter().next();
            curve_3d = Some(c3);
        } else {
            let mut uv = new_curve;
            // its status is ignored upstream; fork 9b7cd48 passes this on (SER)
            uv.convert_to_2d()?;
            uv_curve = Some(Curve::from(uv));
            curve_3d = None;
        }

        if !create_crv_on_3d || project_and_lift {
            // Lift the 3d curve
            let uv = uv_curve
                .as_ref()
                .ok_or_else(|| broken_link(OP, NO_UV_CURVE))?;
            let lifted = face_srf.lift_curve(
                k,
                &uv_domain,
                uv,
                &uv.natural_interval(),
                approx_tol3d(k, tol),
                false,
            )?;
            let mut c3 = lifted.curve;

            // Reparametrize the curve with arc-length for non-blend type
            if fsg_type != FilletSurfaceGeneratorType::BlendCurve {
                b_spline_base_mut(&mut c3)
                    .ok_or_else(|| broken_link(OP, LIFT_NOT_BSPLINE))?
                    .reparametrize_with_arc_length()?;
                // Reproject the 3d curve back onto the surface
                let uv_curves = surface_drop_curve_with_context(
                    k,
                    face_srf,
                    &uv_domain,
                    &c3,
                    &c3.natural_interval(),
                    tol,
                    DropSolveContext {
                        solver: &mut services,
                        handle,
                    },
                )?;
                // the UV curve may cross the seam of a closed surface or leave its
                // domain (the 2D interpolant is built in UV), so the re-drop need not
                // give one curve
                if uv_curves.len() != 1 {
                    return Err(Failure::new(
                        OP,
                        BlendFailure::InterpolantDropsToCurves {
                            face,
                            curves: uv_curves.len(),
                        },
                    )
                    .at(EntityRef::Face(face))
                    .into_error());
                }
                uv_curve = uv_curves.into_iter().next();
            }
            curve_3d = Some(c3);
        }
        // the services lend `target`, which the corner test reads and the cubic
        // interpolant below changes
        drop(services);

        if let Some(corner) = opt_corner {
            let the_corner = corners.corner(corner)?;
            if the_corner.corner_type() == FilletCornerType::NByNConcave {
                // p3DCurve is an SmBSplineCurve* (its virtuals dispatch on the curve)
                let c3 = curve_3d
                    .as_ref()
                    .filter(|c| b_spline_base(c).is_some())
                    .ok_or_else(|| broken_link(OP, LIFT_NOT_BSPLINE))?;
                // Test and see if this edge intersects with the original corner
                if the_corner.test_rail_rail_interpolation_curve(k, target, c3)? {
                    // Corner vertex is on the opposite side of the curve
                    let solver_of_single_geom =
                        |fb: &Self, fv: VertexId| -> Result<FilletSolverId> {
                            let geoms = fb.vertex_fillet_geoms(fv)?;
                            let [g] = *geoms.as_slice() else {
                                return Err(invalid_set_up(OP, FilletSetUp::VertexGeoms));
                            };
                            let id = fb.geom_solver_id(g, OP)?;
                            solvers.solver(id, OP)?;
                            Ok(id)
                        };
                    let si1 = solver_of_single_geom(self, start_fv)?;
                    let si2 = solver_of_single_geom(self, end_fv)?;

                    // Re-compute UV-curve
                    let uv = uv_curve
                        .as_ref()
                        .ok_or_else(|| broken_link(OP, NO_UV_CURVE))?;
                    let ivl = uv.natural_interval();
                    let pv = uv.evaluate(k, ivl.min(), 1, true, true)?;
                    let start_uv_pnt = pv
                        .first()
                        .copied()
                        .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
                    let start_uv_vec = pv
                        .get(1)
                        .copied()
                        .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
                    let pv = uv.evaluate(k, ivl.max(), 1, true, true)?;
                    let end_uv_pnt = pv
                        .first()
                        .copied()
                        .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
                    let end_uv_vec = -pv
                        .get(1)
                        .copied()
                        .ok_or_else(|| defect(OP, SHORT_EVALUATION))?;
                    let corner_vertex = corners
                        .corner(corner)?
                        .filleted_vertex()
                        .ok_or_else(|| missing_set_up(OP, FilletSetUp::CornerVertex))?;
                    // WR-300 (the fork's tangency-labs/smlib@465b62b): the rails' meeting
                    // point holds the radii only at a corner calculated as constant radius.
                    let hold_end_radii = the_corner.is_calc_as_const_rad();
                    let new_uv = solvers.cubic(si1, si2, OP, |s1, s2| {
                        create_cubic_rail_rail_interpolant(
                            k,
                            target,
                            s1,
                            s2,
                            face,
                            corner_vertex,
                            start_uv_pnt,
                            start_uv_vec,
                            end_uv_pnt,
                            end_uv_vec,
                            0.3,
                            hold_end_radii,
                        )
                    })?;
                    let new_uv = Curve::from(new_uv);
                    // Lift the UV-curve (on the face's surface again; the lift reads the
                    // surface's own continuities and makes no cache, where upstream's
                    // reuses the cache its surface keeps unless the face was marked
                    // modified)
                    let lifted = face_srf.lift_curve(
                        k,
                        &uv_domain,
                        &new_uv,
                        &new_uv.natural_interval(),
                        approx_tol3d(k, tol),
                        false,
                    )?;
                    curve_3d = Some(lifted.curve);
                    uv_curve = Some(new_uv);
                    self.fillet_edge_mut(e)?
                        .set_status(FilStatus::CubicRailRailInterpolate);
                }
            }
        }

        // set p3DCurve as this FilletEdge's geometry (side effect: the edge uses' UV
        // trim curves go), then the mate edge use's UV curve
        let curve_3d = curve_3d.ok_or_else(|| broken_link(OP, NO_CURVE_3D))?;
        set_edge_curve(self.brep_mut(), e, Some(curve_3d))?;
        let mate_eu = primary_edgeuse(self.brep(), e)?
            .and_then(|p| eu1::mate(self.brep(), p).ok().flatten())
            .ok_or_else(|| missing_set_up(OP, FilletSetUp::PrimaryEdgeUseMate))?;
        self.set_edgeuse_uv_curve(mate_eu, uv_curve, true, true)?;
        Ok(())
    }

    /// `SmFilletEdge::UpdateSplitFace(pOrigFace, pNewFace)`: when the edge's original
    /// face is `orig_face` (which was split, making `new_face`), records the split:
    /// the new face becomes the original face (and the old one a split face) when
    /// `ShouldSwapFaces` says so, else the new face is a split face.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] when `e` is not a fillet edge; `SM_ERR_NULL_POINTER`
    /// for a `NULL` face (upstream's `ShouldSwapFaces` dereferences both); those of
    /// `ShouldSwapFaces` (`target` holds the faces, `corners` resolves the edge's
    /// corner).
    pub fn update_edge_split_face(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        orig_face: Option<FaceId>,
        new_face: Option<FaceId>,
        target: &mut Brep,
        corners: &[FilletCorner],
    ) -> Result<()> {
        self.update_edge_split_face_apart_from(
            k,
            e,
            orig_face,
            new_face,
            target,
            corners,
            SplitHints::default(),
        )
    }

    /// [`Self::update_edge_split_face`] with a proved box holding the split-off face:
    /// a rail apart from it stays on its original face without classifying a point.
    /// A saving only; not upstream (#2811).
    pub(crate) fn update_edge_split_face_apart_from(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        orig_face: Option<FaceId>,
        new_face: Option<FaceId>,
        target: &mut Brep,
        corners: &[FilletCorner],
        split: SplitHints<'_>,
    ) -> Result<()> {
        let rail_face = self.fillet_edge(e)?.original_face();
        if rail_face == orig_face {
            // This FilletEdge was in the Face that got split.
            // a NULL face has no id here (sm_ClassifyFacePoint would dereference it)
            let (Some(orig), Some(new)) = (orig_face, new_face) else {
                return Err(SolidError::blend(OP_SPLIT, BlendFailure::SplitFaceNotGiven));
            };
            let swap =
                self.should_swap_faces_apart_from(k, e, orig, new, target, corners, split)?;
            if swap {
                let fe = self.fillet_edge_mut(e)?;
                fe.set_original_face(Some(new));
                fe.add_split_face(orig); // pOrigFace is now a Split Face.
            } else {
                self.fillet_edge_mut(e)?.add_split_face(new);
            }
        }
        Ok(())
    }

    /// `SmFilletGeom::~SmFilletGeom`: drops the centre line, deletes the vertices the
    /// geometry owns (`~SmFilletVertex`, [`FilletBrep::delete_fillet_vertex`]) and drops
    /// its offset surfaces. The geometry record itself stays in the table (ids are
    /// stable), emptied of those members.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown geometry; those of
    /// [`FilletBrep::delete_fillet_vertex`] (an owned vertex that is not a fillet vertex).
    pub fn destroy_geom(&mut self, g: FilletGeomId) -> Result<()> {
        let vertices = {
            let geom = self.geom_mut(g)?;
            // delete centerLine
            geom.center_line_curve = None;
            std::mem::take(&mut geom.vertices)
        };
        // delete Vertices
        for v in vertices {
            self.delete_fillet_vertex(v).map_err(|e| match e {
                SolidError::NotFound { .. } => {
                    SolidError::invalid_input(OP_DESTROY, "owned vertex is not a fillet vertex")
                }
                other => other,
            })?;
        }
        // delete offset surfaces
        self.geom_mut(g)?.off_surfs = [None, None];
        Ok(())
    }
}

/// `sm_FindStepoffUV(pFilSolver, dParam, dStepoffDist, sUVs)` over a base
/// [`FilletSolver`]: for each of its edge uses, the step-off point dropped onto the
/// edge use's face.
fn find_stepoff_uv(
    k: &Kernel,
    target: &mut Brep,
    fs: &FilletSolver,
    curve_param: f64,
    stepoff_dist: f64,
) -> Result<[Point2; 2]> {
    super::p1::find_stepoff_uv(k, target, &as_assisted(fs), curve_param, stepoff_dist)
}

// The reviewed defects' reasons (TE-B-02, #19810), one per reason, shared by its sites.

/// A derivative list shorter than its evaluation's order.
const SHORT_DERIVATIVES: &str =
    "the rails' derivative lists hold the point and each derivative their evaluations were asked for";
/// An evaluation without what it was asked for.
const SHORT_EVALUATION: &str =
    "an evaluation asked for n derivatives returns the point and n derivatives";
/// The second of the geometries counted above.
const SECOND_GEOM: &str = "a vertex with more than one fillet geometry has a second";
/// A drop over a bounded domain that found no point.
const FOOT_NO_DROP: &str =
    "a drop onto a surface over its natural domain minimises the distance over a bounded domain, which has a minimum";
/// A closest point over a bounded domain that was not found.
const NO_CLOSEST_POINT: &str =
    "the closest points on an offset surface over its natural domain include its minimum, which exists";
/// A rail's edge end not recorded before the guess.
const NO_RAIL_END: &str = "both rails' edge ends are recorded before their crossing is guessed";
/// An index modulo the list's length.
const INDEX_IN_LIST: &str = "an index modulo a list's length is in the list";
/// A lift that is not a B-spline curve.
const LIFT_NOT_BSPLINE: &str = "a lifted curve, and the curve built from it, is a B-spline curve";
/// The interpolant's UV curve not set.
const NO_UV_CURVE: &str = "the interpolant's UV curve is set on both of its paths";
/// The interpolant's 3D curve not set.
const NO_CURVE_3D: &str = "the interpolant's 3D curve is set on both of its paths";
/// A candidate index past the candidates.
const CANDIDATE_INDEX: &str = "the best index is that of a candidate pushed";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::cone::Cone;

    /// The cylinder `x²+y²=25` meets `y=-4` in the two lines `x=±3`.
    /// Separate face trims may name only one line in common. Both remain branches of
    /// the same exact supports; the cap chord joins them but lies inside the cylinder.
    /// At `M=(±2.5,-4,-0.5)` the capped local line is `sqrt(0.5)` away and the other
    /// line is `sqrt(30.5)` away. Turns, mirrors and support exchange preserve that order.
    /// Without geometric candidate discovery only the shared face edge is considered,
    /// so the opposite root is accepted. The local roots are the working neighbours.
    #[test]
    fn held_sections_compare_support_branches_across_separate_face_trims() {
        use crate::surface::implicit::Implicit;

        for turned in [false, true] {
            for mirror in [-1.0, 1.0] {
                let place = |v: Vec3| {
                    let x = mirror * v.x;
                    if turned {
                        Vec3::new(v.z, v.y, -x)
                    } else {
                        Vec3::new(x, v.y, v.z)
                    }
                };
                let mut k = Kernel::default();
                let mut target = crate::primitive::api_primitives::create_box(
                    &mut k,
                    Point3::new(-3.0, -4.0, 0.0),
                    6.0,
                    8.0,
                    7.0,
                )
                .unwrap();
                let at = |p: Point3| {
                    target
                        .edge_list()
                        .iter()
                        .copied()
                        .find(|&id| {
                            let curve = edge::curve(&target, id).unwrap().unwrap();
                            let t = edge::interval(&target, id).unwrap().evaluate(0.5);
                            curve.evaluate_point(&k, t).unwrap().distance(p) < 1e-10
                        })
                        .unwrap()
                };
                let left = at(Point3::new(-3.0, -4.0, 3.5));
                let right = at(Point3::new(3.0, -4.0, 3.5));
                let cap = at(Point3::new(0.0, -4.0, 0.0));
                let [x, y, z] = [Vec3::X, Vec3::Y, Vec3::Z].map(place);
                crate::topology::brep::mirror::transform_matrix(
                    &mut k,
                    &mut target,
                    &[
                        [x.x, x.y, x.z, 0.0],
                        [y.x, y.y, y.z, 0.0],
                        [z.x, z.y, z.z, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                    ],
                    false,
                )
                .unwrap();
                let plane = Some(Implicit::Plane {
                    origin: place(Point3::new(0.0, -4.0, 0.0)),
                    normal: place(Vec3::Y),
                });
                let cylinder = Some(Implicit::Cone {
                    origin: Point3::ZERO,
                    axis: place(Vec3::Z),
                    radius: 5.0,
                    tan_angle: 0.0,
                });
                let first = [left, right, cap];
                let second = [left];
                for swapped in [false, true] {
                    let (lists, supports) = if swapped {
                        ([second.as_slice(), first.as_slice()], [cylinder, plane])
                    } else {
                        ([first.as_slice(), second.as_slice()], [plane, cylinder])
                    };
                    let shared = shared_support_edges(&k, &target, lists, supports).unwrap();
                    assert_eq!(shared.len(), 2, "{shared:?}");
                    assert!(shared.contains(&left) && shared.contains(&right));
                    for (selected, near, far) in [(left, -2.5, 2.5), (right, 2.5, -2.5)] {
                        let owns = |x| {
                            section_belongs_to_edge_component(
                                &k,
                                &target,
                                selected,
                                place(Point3::new(x, -4.0, -0.5)),
                                1e-7,
                                &shared,
                            )
                            .unwrap()
                        };
                        assert!(owns(near));
                        assert!(!owns(far));
                    }
                }
            }
        }
    }

    /// A Join's shared ball is taken as a rollover piece's end only where its contact lies on
    /// the side edge within the ordinary end search's tolerance (the solver's approximation
    /// tolerance and the side edge's, 4e-5 + 1e-5 here): a contact half that far off is taken,
    /// at the foot's parameter; one 1.5 times that far off is not, though the tolerance this
    /// replaced (ten times the larger of the solver's and the body's, 4e-4) took it. The side
    /// edge is the wall's upright seam of the rim tests, x = -18, y = 40, z in [0, 20].
    #[test]
    fn a_shared_ball_off_its_side_edge_past_the_ordinary_tolerance_is_not_an_end() {
        let k = Kernel::default();
        let seam = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(-18.0, 40.0, 0.0),
                Point3::new(-18.0, 40.0, 20.0),
            )
            .unwrap(),
        );
        let ivl = seam.natural_interval();
        let (approx, side, body) = (4e-5, 1e-5, 1e-5);
        let tol = joined_end_tolerance(approx, side);
        assert_eq!(tol, approx + side);
        let z = 10.0 + 60.0_f64.sqrt(); // the rim's ball's contact on the wall
        let foot = Point3::new(-18.0, 40.0, z);
        let off = |d: f64| Point3::new(-18.0, 40.0 - d, z);
        let near = foot_within(&k, &seam, &ivl, off(0.5 * tol), tol)
            .unwrap()
            .expect("a contact within the tolerance is the end");
        assert!(seam.evaluate_point(&k, near).unwrap().distance(foot) < 1e-12);
        assert_eq!(
            foot_within(&k, &seam, &ivl, off(1.5 * tol), tol).unwrap(),
            None
        );
        // the replaced tolerance took it
        let widened = 10.0 * f64::max(approx, body);
        assert!(foot_within(&k, &seam, &ivl, off(1.5 * tol), widened)
            .unwrap()
            .is_some());
    }

    /// Two straight rails in the plane z = 0 beside a vertex at the origin. Rail 0's edge
    /// leaves along -x and its rail is the line y = d0. Rail 1's edge leaves along
    /// (cos t, sin t), turned t from running straight on, and its rail is that line moved d1
    /// to its left, the points s (cos t, sin t) + d1 (-sin t, cos t). They cross where
    /// s sin t + d1 cos t = d0, at x = s cos t - d1 sin t: ahead of rail 1 where s > 0
    /// (d0 > d1 cos t) and ahead of rail 0 where x < 0 (d0 cos t < d1).
    fn straight_rails(turn_deg: f64, d0: f64, d1: f64) -> [RailAtVertex; 2] {
        let (sin, cos) = det::sin_cos(turn_deg.to_radians());
        let origin = Point3::new(0.0, 0.0, 0.0);
        [
            RailAtVertex {
                point: origin,
                leaving: Vec3::new(-1.0, 0.0, 0.0),
                binormal: Vec3::new(0.0, 1.0, 0.0),
                curvature: 0.0,
                offset: d0,
                tolerance: 1e-5,
            },
            RailAtVertex {
                point: origin,
                leaving: Vec3::new(cos, sin, 0.0),
                binormal: Vec3::new(-sin, cos, 0.0),
                curvature: 0.0,
                offset: d1,
                tolerance: 1e-5,
            },
        ]
    }

    /// At a right angle the rails y = 1 and x = -2 cross at (-2, 1), ahead of the vertex
    /// along both: (2, 1) in rail 0's frame (its edge's direction -x, then +y).
    #[test]
    fn rails_at_a_right_angle_cross_ahead_of_the_vertex() {
        let ahead = crossings_ahead(straight_rails(90.0, 1.0, 2.0)).unwrap();
        let [Some(x), None] = ahead else {
            panic!("{ahead:?}")
        };
        // cos 90 degrees rounds to 6e-17, not 0, and the crossing is a 2 x 2 solve on it:
        // a few rounding errors on values of size 2
        assert!(
            (x.x - 2.0).abs() < 1e-12 && (x.y - 1.0).abs() < 1e-12,
            "{x:?}"
        );
    }

    /// Turned 30 degrees with rail 0 twice as far in as rail 1: d0 cos 30 = 1.73 > d1 = 1,
    /// so the crossing is at x = (2 - cos 30) cos 30 / sin 30 - sin 30 = 1.46 > 0, past the
    /// vertex along rail 0 (its round has run off its edge there). Rails of equal offsets
    /// at that turn cross ahead of both (cos 30 < 1).
    #[test]
    fn a_rail_too_far_in_crosses_the_other_only_past_the_vertex() {
        let past = crossings_ahead(straight_rails(30.0, 2.0, 1.0)).unwrap();
        assert_eq!(past, [None, None]);
        let ahead = crossings_ahead(straight_rails(30.0, 1.0, 1.0)).unwrap();
        assert!(ahead[0].is_some(), "{ahead:?}");
    }

    /// solidcraft#28112: a notch of angle a between two straight edges on the face they
    /// share, which is all round the vertex but for the notch. Edge 0 leaves the vertex (the
    /// origin) along (24, 7) / 25 with its rail d0 to its left, edge 1 along (24, -7) / 25
    /// with its rail d1 to its right, so tan(a / 2) = 7 / 24, sin a = 336 / 625 and
    /// cos a = 527 / 625. The rails are the lines -7 x + 24 y = 25 d0 and
    /// -7 x - 24 y = 25 d1, which cross at x = -25 (d0 + d1) / 14, y = 25 (d0 - d1) / 48:
    /// behind the vertex along both. Along rail 0 that is (24 x + 7 y) / 25 =
    /// (625 d1 + 527 d0) / 336 = (d1 + d0 cos a) / sin a from its point at the vertex, and
    /// along rail 1 (d0 + d1 cos a) / sin a. Equal rails cross d / tan(a / 2) = 24 d / 7
    /// behind each.
    #[test]
    fn rails_of_a_notch_cross_behind_the_vertex_as_far_as_the_notch_is_narrow() {
        let bent = |d0: f64, d1: f64, curvature: f64| {
            let rail = |leaving: Vec3, binormal: Vec3, offset: f64| RailAtVertex {
                point: Point3::new(0.0, 0.0, 0.0),
                leaving,
                binormal,
                curvature,
                offset,
                tolerance: 1e-5,
            };
            [
                rail(Vec3::new(0.96, 0.28, 0.0), Vec3::new(-0.28, 0.96, 0.0), d0),
                rail(
                    Vec3::new(0.96, -0.28, 0.0),
                    Vec3::new(-0.28, -0.96, 0.0),
                    d1,
                ),
            ]
        };
        let notch = |d0: f64, d1: f64| bent(d0, d1, 0.0);
        // edges that bend apart behind the vertex, 0.3 per mm: their rails' circles, of
        // radius 1 / 0.3 - 0.2, stand 2 * 0.96 / 0.3 = 6.4 apart at their centres and never
        // meet; the distance is still the lines'
        let [b0, b1] = tangent_lines_crossing_behind(bent(0.2, 0.2, 0.3)).unwrap();
        assert!((b0 - 4.8 / 7.0).abs() < 1e-12 && (b1 - 4.8 / 7.0).abs() < 1e-12);
        for d in [0.2, 1.0] {
            let [b0, b1] = tangent_lines_crossing_behind(notch(d, d)).unwrap();
            let want = 24.0 * d / 7.0;
            assert!(
                (b0 - want).abs() < 1e-12 && (b1 - want).abs() < 1e-12,
                "{d}: {b0} {b1}"
            );
        }
        let (cos, sin) = (527.0 / 625.0, 336.0 / 625.0);
        let [b0, b1] = tangent_lines_crossing_behind(notch(0.3, 0.1)).unwrap();
        assert!((b0 - (0.1 + 0.3 * cos) / sin).abs() < 1e-12, "{b0}");
        assert!((b1 - (0.3 + 0.1 * cos) / sin).abs() < 1e-12, "{b1}");
        // a convex corner's rails cross ahead of the vertex, and rails that run on into each
        // other meet at their points at the vertex or nowhere: no reach is asked for
        assert_eq!(
            tangent_lines_crossing_behind(straight_rails(90.0, 1.0, 2.0)),
            None
        );
        assert_eq!(
            tangent_lines_crossing_behind(straight_rails(0.0, 1.0, 1.0)),
            None
        );
        assert_eq!(
            tangent_lines_crossing_behind(straight_rails(0.0, 2.0, 1.0)),
            None
        );
        // a straight edge and an arc of radius 8 bending away from its rail that leave the
        // vertex along one tangent, to rounding (1.2e-15), rails 2 in on either side of that
        // tangent: the lines y = 2 and y = -2 + 1.2e-15 x are parallel, not crossing 3e15
        // behind
        let tangent = [
            RailAtVertex {
                point: Point3::new(0.0, 0.0, 0.0),
                leaving: Vec3::new(-1.0, 0.0, 0.0),
                binormal: Vec3::new(0.0, 1.0, 0.0),
                curvature: 0.0,
                offset: 2.0,
                tolerance: 1e-5,
            },
            RailAtVertex {
                point: Point3::new(0.0, 0.0, 0.0),
                leaving: Vec3::new(-1.0, -1.2e-15, 0.0),
                binormal: Vec3::new(3.6e-15, -1.0, 0.0),
                curvature: -0.125,
                offset: 2.0,
                tolerance: 1e-5,
            },
        ];
        assert_eq!(tangent_lines_crossing_behind(tangent), None);
    }

    /// Edges that run straight on into each other with rails 2 and 1 in: the lines y = 2
    /// and y = 1 never cross.
    #[test]
    fn rails_of_edges_running_on_with_different_offsets_never_cross() {
        let none = crossings_ahead(straight_rails(0.0, 2.0, 1.0)).unwrap();
        assert_eq!(none, [None, None]);
    }

    #[test]
    fn an_edge_use_without_an_edge_records_the_lookup_that_failed() {
        let eu = EdgeuseId::from_index(3);
        let first = edge_use_without_edge("blend::fillet_geom::p2::a", eu);
        let first_line = line!() - 1;
        let second = edge_use_without_edge("blend::fillet_geom::p2::a", eu);
        let second_line = line!() - 1;
        for (e, line) in [(&first, first_line), (&second, second_line)] {
            let origin = e.failure().unwrap().origin();
            assert_eq!(origin.line(), line);
            assert!(
                std::path::Path::new(origin.file()).ends_with("fillet_geom/p2.rs"),
                "{}",
                origin.file()
            );
            assert_eq!(e.entity(), Some(EntityRef::Edgeuse(eu)));
            assert_eq!(e.sm_status(), Some(SM_ERR_NULL_POINTER));
        }
        // where a failure was built is not part of what failed
        assert_eq!(first, second);
    }

    /// The cylinder of radius 10 about z, height 40, its seam at `seam_deg` degrees about z.
    fn seamed_cylinder(k: &Kernel, seam_deg: f64) -> Surface {
        let t = seam_deg.to_radians();
        let frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(det::cos(t), det::sin(t), 0.0),
            Vec3::new(-det::sin(t), det::cos(t), 0.0),
        );
        let mut cylinder = Cone::create_canonical_cylinder(k, &frame, 10.0).unwrap();
        let mut domain = Extent2d::default();
        domain.set_min_max_coords(0.0, 0.0, 360.0, 40.0).unwrap();
        cylinder.adjust_step_uv_domain(k, &domain).unwrap();
        Surface::from(cylinder)
    }

    #[test]
    fn stationwise_cliff_section_requires_both_physical_feet_to_match() -> Result<()> {
        use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
        use crate::blend::fillet_solver::p1::OffsetSurfaceSlot;
        use crate::blend::fillet_standard_solver::p1::ConstantDistanceFs;
        use crate::geom::vector2d::Vec2;
        use crate::surface::offset_surface::SS_UNKNOWN;
        use crate::surface::procedural_blend::chamfer::{ChamferDefinition, ChamferSize};

        let k = Kernel::default();
        let sharp = Point3::new(10.0, 0.0, 0.0);
        // Both sides have a right wedge between z = 0 and the cylinder of
        // radius 10. Its section in y = 0 has the exact feet (10 - d, 0, 0)
        // and (10, 0, d), so the compatible chord is d sqrt(2).
        let solve = |chord: f64, setback: Option<f64>, reversed: bool| -> Result<[Point3; 2]> {
            let plane = Plane::new(
                sharp + f64::from(u8::from(reversed)) * Vec3::Y,
                Vec3::X,
                Vec3::Y,
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-2.0, -2.0, 2.0, 2.0),
            );
            let plane_uv = plane.project_point_to_uv_domain(sharp - 0.25 * Vec3::X);
            let cylinder = seamed_cylinder(&k, -90.0);
            let domain = cylinder.natural_uv_domain_with_nurb(&k)?;
            let dropped = cylinder.drop_point::<NoObject>(
                &k,
                sharp + 0.25 * Vec3::Z,
                &domain,
                &DropPointOptions::default(),
            )?;
            assert!(dropped.success);
            let mut sides = [
                (Surface::from(plane), plane_uv, 1.0),
                (cylinder, dropped.result_uv, -1.0),
            ];
            if reversed {
                sides.reverse();
            }
            let [a, b] = &sides;
            let (uv0, uv1) = (a.1, b.1);
            let domain0 = a.0.natural_uv_domain_with_nurb(&k)?;
            let domain1 = b.0.natural_uv_domain_with_nurb(&k)?;
            let mut solver = FilletSolver::new(1e-7, 1e-6, 1e-6);
            if let Some(d) = setback {
                solver.chamfer = Some(
                    ChamferDefinition::new(ChamferSize::Distances([d, d]), PI / 2.0)?
                        .at_every_station()?,
                );
            }
            for (rail, (surface, _, sign)) in sides.into_iter().enumerate() {
                let id = rail as u32;
                let offset = OffsetSurface::new(
                    &k,
                    sign * chord * std::f64::consts::FRAC_1_SQRT_2,
                    surface,
                    SurfaceId::Free(id),
                    SS_UNKNOWN,
                )?;
                solver.orientations[rail] = sign;
                solver.set_surface(
                    rail,
                    Some(OffsetSurfaceSlot {
                        key: u64::from(id),
                        surface: offset,
                    }),
                )?;
            }
            let mut fs = ConstantDistanceFs {
                solver,
                distance: chord,
            };
            let (found, point) = point_on_plane_solve(
                &k,
                &mut fs,
                None,
                sharp,
                Vec3::Y,
                &domain0,
                &domain1,
                uv0,
                uv1,
                &TsectPnt::new(),
            )?;
            assert!(found);
            cliff_section_feet(&k, &fs.solver, &point, usize::from(reversed))
        };
        let reference = solve(0.4 * std::f64::consts::SQRT_2, Some(0.25), false)?;
        let exact = [Point3::new(9.75, 0.0, 0.0), Point3::new(10.0, 0.0, 0.25)];
        for (found, expected) in reference.into_iter().zip(exact) {
            assert!(found.distance(expected) < 1e-7, "{found:?}");
        }
        let compatible = solve(0.25 * std::f64::consts::SQRT_2, None, true)?;
        check_cliff_section(reference, compatible, 1e-7)?;

        let too_wide = solve(0.5 * std::f64::consts::SQRT_2, None, true)?;
        let refused = check_cliff_section(reference, too_wide, 1e-7).unwrap_err();
        assert_eq!(refused.kind(), crate::error::ErrorKind::JoinOffsetsDiffer);
        let [a, mut b] = compatible;
        b.x = f64::NAN;
        assert!(check_cliff_section(reference, [a, b], 1e-7).is_err());
        Ok(())
    }

    /// The ends of a curve.
    fn curve_ends(k: &Kernel, c: &Curve) -> (Point3, Point3) {
        let ivl = c.natural_interval();
        (
            c.evaluate_point(k, ivl.min()).unwrap(),
            c.evaluate_point(k, ivl.max()).unwrap(),
        )
    }

    /// Two rails at the vertex at the origin of the xy plane, the first leaving along x, the
    /// second along `leaving` (y, or y tilted off it), each `offset` from its edge to the side
    /// `binormals` gives, with the second edge's curvature `curvature` and both edges'
    /// tolerance 1e-5.
    fn corner_rails(
        binormals: [Vec3; 2],
        leaving: Vec3,
        curvature: f64,
        offset: f64,
    ) -> [RailAtVertex; 2] {
        let rail = |leaving: Vec3, binormal: Vec3, curvature: f64| RailAtVertex {
            point: Point3::new(0.0, 0.0, 0.0),
            leaving,
            binormal,
            curvature,
            offset,
            tolerance: 1e-5,
        };
        [
            rail(Vec3::X, binormals[0], 0.0),
            rail(leaving, binormals[1], curvature),
        ]
    }

    /// #25628: at the reflex corner of a face between two straight edges (a square notch's
    /// back edge and side edge on the top face), with rails 0.05 off each, the rails as lines
    /// cross at (-0.05, -0.05), behind both, so the guess is the midpoint of the rails' points
    /// at the vertex, (-0.025, -0.025). The side edge, a line on a B-spline curve, evaluated to
    /// a curvature of rounding noise, -2.337e-25 per mm, leaving the vertex 3.7e-15 off y. As a
    /// circle its rail met the back edge's rail again 8.6e24 mm on along x, and the tilt put
    /// that crossing 3e10 ahead along the side edge too, so it was taken. A gently curved edge
    /// (radius 10 m, 5e-7 mm off its tangent over the corner's 0.1 mm reach, under the
    /// tolerance) is the line too.
    #[test]
    fn a_rail_straight_within_its_tolerance_is_its_line_at_a_concave_corner() {
        let away = [-Vec3::Y, -Vec3::X];
        let mid = Point3::new(-0.025, -0.025, 0.0);
        let tilted = Vec3::new(3.700_743_415_417_048e-15, 1.0, 0.0);
        for leaving in [Vec3::Y, tilted, Vec3::new(-3.7e-15, 1.0, 0.0)] {
            for curvature in [0.0, -2.337e-25, 2.337e-25, 1.1e-13, -1e-4, 1e-4] {
                let x = rails_crossing(corner_rails(away, leaving, curvature, 0.05), None);
                assert!(x.distance(mid) < 1e-15, "{leaving:?} {curvature}: {x:?}");
            }
        }
    }

    /// A rail that bends more than its tolerance over the corner keeps its circle. The convex
    /// corner of a straight edge along x and an arc of radius 10 leaving the vertex along y,
    /// curving towards +x, both rounded 2 into the face between them: the line's rail is
    /// y = 2, the arc's rail the circle of radius 8 about (10, 0). They cross at
    /// x = 10 - sqrt(8^2 - 2^2) = 10 - sqrt(60) and at 10 + sqrt(60), both ahead along both
    /// rails. The first is nearer the rails' points at the vertex, (0, 2) and (2, 0). As lines
    /// the rails would cross at (2, 2).
    #[test]
    fn a_curved_rail_keeps_its_circle() {
        let x = rails_crossing(corner_rails([Vec3::Y, Vec3::X], Vec3::Y, 0.1, 2.0), None);
        let expected = Point3::new(10.0 - 60.0_f64.sqrt(), 2.0, 0.0);
        assert!(x.distance(expected) < 1e-12, "{x:?}");
    }

    /// A 45 degree chamfer's top edge running tangent into a cone's rim of radius 7.5 whose
    /// wall rises 2 per 1 of radius, both rounded 1 into the top face, the side edge between
    /// the chamfer and the cone leaving the vertex along the chamfer's edge: the chamfer closes
    /// to a point there. With the vertex at the origin, the chamfer's edge leaving along x and
    /// the rim along -x, curving away from the rails about (0, -7.5): the chamfer's rail is
    /// y = tan 22.5 = sqrt 2 - 1, the rim's the circle of radius 7.5 + tan(atan(2) / 2) =
    /// 7.5 + (sqrt 5 - 1) / 2 about (0, -7.5). They cross at x = +-sqrt(R^2 - (7.5 + s)^2),
    /// ahead along one rail and behind along the other, so none is ahead along both and the
    /// guess was the midpoint, (0, (s + t) / 2), as far from one crossing as the other. The
    /// cone's round runs on past the vertex under the chamfer's: their crossing is the one
    /// ahead along the chamfer's rail.
    #[test]
    fn a_rail_whose_face_closes_at_the_vertex_meets_the_other_ahead_of_it() {
        let s = 2.0_f64.sqrt() - 1.0;
        let t = (5.0_f64.sqrt() - 1.0) / 2.0;
        let rail = |leaving: Vec3, curvature: f64, offset: f64| RailAtVertex {
            point: Point3::new(0.0, 0.0, 0.0),
            leaving,
            binormal: Vec3::Y,
            curvature,
            offset,
            tolerance: 1e-5,
        };
        let rails = [rail(Vec3::X, 0.0, s), rail(-Vec3::X, -1.0 / 7.5, t)];
        let (rt, rs) = (7.5 + t, 7.5 + s);
        let along = (rt * rt - rs * rs).sqrt();
        let x = rails_crossing(rails, Some(0));
        assert!(x.distance(Point3::new(along, s, 0.0)) < 1e-12, "{x:?}");
        let x = rails_crossing([rails[1], rails[0]], Some(1));
        assert!(x.distance(Point3::new(along, s, 0.0)) < 1e-12, "{x:?}");
        let x = rails_crossing(rails, None);
        assert!(
            x.distance(Point3::new(0.0, (s + t) / 2.0, 0.0)) < 1e-15,
            "{x:?}"
        );
    }

    /// Review r2 M3 of #18352: an extrusion lying in a plane reaches the general
    /// intersector here (no end points: neither tracer runs), whose plane / extrusion
    /// dispatch answers the coincident region's boundary. The intersection keeps the
    /// general intersection's answer instead, in both orders, as before that
    /// dispatch answered the region.
    #[test]
    fn plane_and_extrusion_in_it_keep_the_general_intersection() {
        use crate::geom::vector2d::Vec2;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::plane::Plane;
        use crate::surface::surf_of_extrusion::SurfOfExtrusion;
        use crate::surface::surface::p1::SurfaceIntersectContext;
        use crate::surface::surface::p2::{base_global_surface_intersect_in, TsectCurveType};
        use crate::surface::surface::p4::NoObject;
        let k = Kernel::default();
        let pw = vec![
            CPoint::new(0.0, 0.0, 0.0, NOW),
            CPoint::new(1.0, 0.0, 0.0, NOW),
            CPoint::new(2.0, 0.0, 1.0, NOW),
        ];
        let nurb = NurbCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 2.0, 2.0]).unwrap();
        let gen = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let ext = Surface::from(SurfOfExtrusion::create_canonical(&k, gen, Vec3::Y).unwrap());
        let dom = Extent2d::from_bounds(-5.0, -5.0, 5.0, 5.0);
        let mut plane = Plane::new(Point3::ZERO, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &dom);
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        let (tol, ang) = (1e-6, 0.1);
        for (s1, s2) in [(&plane, &ext), (&ext, &plane)] {
            let d1 = s1.natural_uv_domain_with_nurb(&k).unwrap();
            let d2 = s2.natural_uv_domain_with_nurb(&k).unwrap();
            // the dispatch the general intersector reaches answers the region
            let dispatched = s1
                .global_surface_intersect(&k, &d1, s2, &d2, [true, true], Some(tol), Some(ang))
                .unwrap();
            assert!(dispatched
                .curve_types
                .contains(&TsectCurveType::RegionBoundary));
            // the general intersection, as the dispatch ran before
            let tol_in = match s1.kind() {
                SurfaceKind::Plane(_) => tol,
                _ => approx_tol3d(&k, tol),
            };
            let general = base_global_surface_intersect_in::<NoObject>(
                &k,
                s1,
                &d1,
                s2,
                &d2,
                [true, true],
                Some(tol_in),
                Some(ang),
                None::<SurfaceIntersectContext<'_, NoObject>>,
            )
            .unwrap();
            assert!(!general
                .curve_types
                .contains(&TsectCurveType::RegionBoundary));
            assert!(!general.curves_3d.is_empty());
            let got = srf_srf_intersection_with_context(
                &k,
                None,
                None,
                None,
                None,
                s1,
                s2,
                tol,
                ang,
                // nearest the origin: the region's directrix x = 0 there, which the
                // general intersection does not hold
                SrfSrfOptions {
                    ref_point: Some(Point3::ZERO),
                    ..SrfSrfOptions::default()
                },
                None,
            );
            let wanted: Vec<_> = general
                .curves_3d
                .iter()
                .map(|c| curve_ends(&k, c))
                .collect();
            match got.ok().and_then(|g| g.curve_3d) {
                Some(c) => {
                    let (a, b) = curve_ends(&k, &c);
                    assert!(
                        wanted
                            .iter()
                            .any(|&(p, q)| (a.distance(p) <= 1e-9 && b.distance(q) <= 1e-9)
                                || (a.distance(q) <= 1e-9 && b.distance(p) <= 1e-9)),
                        "{a:?}-{b:?} not among {wanted:?}"
                    );
                }
                None => panic!("no curve: {wanted:?}"),
            }
        }
    }

    /// The point at `deg` degrees on the cylinder's circle at height 5.
    fn on_circle(deg: f64) -> Point3 {
        let t = deg.to_radians();
        Point3::new(10.0 * det::cos(t), 10.0 * det::sin(t), 5.0)
    }

    /// A curve through a closed candidate's closure may go without a UV curve only on a
    /// surface closed across the closure's point: on the cylinder's seam, not beside it, not on
    /// a plane (closed in neither direction) and not without a closure. The old test took a
    /// missing UV curve on every surface the moment the curve ran through a closure.
    #[test]
    fn a_curve_through_its_closure_needs_a_seam_there_to_go_without_a_uv_curve() {
        let k = Kernel::default();
        let tol = 1e-6;
        let cylinder = seamed_cylinder(&k, 5.0);
        let domain = cylinder.natural_uv_domain_with_nurb(&k).unwrap();
        // on the seam, and within the tolerance of it
        assert!(on_closed_seam(&k, &cylinder, &domain, Some(on_circle(5.0)), tol).unwrap());
        let t = 5.0_f64.to_radians();
        let near = on_circle(5.0) + Vec3::new(det::cos(t), det::sin(t), 0.0) * (0.5 * tol);
        assert!(on_closed_seam(&k, &cylinder, &domain, Some(near), tol).unwrap());
        // beside it (10 degrees off and more, and 1e-3 along the circle) and no closure at all
        for deg in [15.0, -5.0, 180.0, 5.0 + 1e-4_f64.to_degrees()] {
            assert!(
                !on_closed_seam(&k, &cylinder, &domain, Some(on_circle(deg)), tol).unwrap(),
                "{deg} degrees"
            );
        }
        assert!(!on_closed_seam(&k, &cylinder, &domain, None, tol).unwrap());
        // a plane through the seam's point: closed in neither direction
        let frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 5.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let mut plane = Plane::create_canonical(&frame).unwrap();
        let mut pd = Extent2d::default();
        pd.set_min_max_coords(-30.0, -30.0, 30.0, 30.0).unwrap();
        plane.adjust_step_uv_domain(&pd).unwrap();
        let plane = Surface::from(plane);
        let plane_domain = plane.natural_uv_domain_with_nurb(&k).unwrap();
        assert!(!on_closed_seam(&k, &plane, &plane_domain, Some(on_circle(5.0)), tol).unwrap());
    }

    /// solidcraft#27122: a trace of the plane z = 5 with the cylinder that stopped on the
    /// cylinder's seam stopped short of an end off the seam, however near: 0.0013 along the
    /// circle, within the trace's end allowance of 100 times the tolerance. It reached an end on
    /// the seam (0.002 up the seam's line), and a stop off the seam is no stop at it. An end
    /// 0.01 off the cylinder (more than 100 times the tolerance) is no end on it, and a stop at
    /// a sphere's pole, where every meridian meets the seam's, is no stop at the domain's side.
    #[test]
    fn a_trace_stopped_at_a_seam_is_short_of_an_end_off_it_however_near() {
        let k = Kernel::default();
        let tol = 4e-5;
        let cylinder = seamed_cylinder(&k, 5.0);
        let cylinder_domain = cylinder.natural_uv_domain_with_nurb(&k).unwrap();
        let frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 5.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let mut plane = Plane::create_canonical(&frame).unwrap();
        let mut pd = Extent2d::default();
        pd.set_min_max_coords(-30.0, -30.0, 30.0, 30.0).unwrap();
        plane.adjust_step_uv_domain(&pd).unwrap();
        let plane = Surface::from(plane);
        let plane_domain = plane.natural_uv_domain_with_nurb(&k).unwrap();
        let surfaces = [(&plane, &plane_domain), (&cylinder, &cylinder_domain)];
        let stop = on_circle(5.0);
        // 0.0013 along the circle before the seam: within 100 tol of the stop, off the seam
        let off = on_circle(5.0 - (0.0013_f64 / 10.0).to_degrees());
        assert!(off.distance(stop) < 100.0 * tol);
        assert!(stops_short_at_seam(&k, stop, off, surfaces, tol).unwrap());
        // an end on the seam's line
        let on = stop + Vec3::new(0.0, 0.0, 0.002);
        assert!(!stops_short_at_seam(&k, stop, on, surfaces, tol).unwrap());
        // a stop off the seam
        assert!(!stops_short_at_seam(&k, on_circle(20.0), off, surfaces, tol).unwrap());
        // an end 0.01 out from the cylinder, off its seam: the cylinder does not take it
        let t = 5.0_f64.to_radians();
        let outside = off + Vec3::new(det::cos(t), det::sin(t), 0.0) * 0.01;
        assert!(!on_closed_seam(&k, &cylinder, &cylinder_domain, Some(outside), tol).unwrap());
        assert!(!stops_short_at_seam(&k, stop, outside, surfaces, tol).unwrap());
        // the sphere of radius 10 about the origin, its poles on z and its seam's meridian in
        // the half-plane y = 0, x > 0: its north pole is on the seam and is a pole; an end
        // 0.002 from it in x and 0.001 in y is off the seam's meridian by about 0.001
        let sphere_frame = Axis2Placement::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let sphere = Surface::from(
            crate::surface::sphere::Sphere::create_canonical(&k, &sphere_frame, 10.0).unwrap(),
        );
        let sphere_domain = sphere.natural_uv_domain_with_nurb(&k).unwrap();
        let pole = Point3::new(0.0, 0.0, 10.0);
        let by_pole = Point3::new(0.002, 0.001, (100.0_f64 - 0.000_005).sqrt());
        assert!(on_closed_seam(&k, &sphere, &sphere_domain, Some(pole), tol).unwrap());
        assert!(!on_closed_seam(&k, &sphere, &sphere_domain, Some(by_pole), tol).unwrap());
        assert!(at_closed_pole(&k, &sphere, &sphere_domain, pole, tol).unwrap());
        assert!(!at_closed_pole(&k, &sphere, &sphere_domain, by_pole, tol).unwrap());
        assert!(!at_closed_pole(&k, &cylinder, &cylinder_domain, stop, tol).unwrap());
        let at_pole = [(&plane, &plane_domain), (&sphere, &sphere_domain)];
        assert!(!stops_short_at_seam(&k, pole, by_pole, at_pole, tol).unwrap());
    }

    /// solidcraft#27122 review: a closed iso-line that only crosses itself is no pole. The
    /// figure eight of the cubic Bézier loops (0,0) (4,4) (4,-4) (0,0) to the right and
    /// (0,0) (-4,4) (-4,-4) (0,0) to the left, each split at its middle (de Casteljau: the
    /// tips (3,0) and (-3,0)), run from the right tip (u from 0 to 4, one piece per unit; the
    /// tangents at both ends 3 ((3,-1) - (3,0)) = (0,-3): closed), extruded from z = 0 to 1.
    /// Its u iso-line through (0,0,0.5) at u = 1 meets that point again halfway round (u = 3),
    /// where the single halfway sample took it for a pole; a quarter round on, at u = 2 or 4
    /// (0), it is (-3,0,0.5) or (3,0,0.5), 3 from it. The sphere's pole and the cylinder's seam
    /// point above keep their answers.
    #[test]
    fn a_closed_iso_line_crossing_itself_is_no_pole() {
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::{
            BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
        };
        let k = Kernel::default();
        let tol = 4e-5;
        let eight = [
            (3.0, 0.0),
            (3.0, -1.0),
            (2.0, -2.0),
            (0.0, 0.0),
            (-2.0, 2.0),
            (-3.0, 1.0),
            (-3.0, 0.0),
            (-3.0, -1.0),
            (-2.0, -2.0),
            (0.0, 0.0),
            (2.0, 2.0),
            (3.0, 1.0),
            (3.0, 0.0),
        ];
        let mut points = Vec::new();
        for (x, y) in eight {
            for z in [0.0, 1.0] {
                points.push(Point3::new(x, y, z));
            }
        }
        let surface = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 3,
                v_degree: 1,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[4, 3, 3, 3, 4],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 1.0, 2.0, 3.0, 4.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        assert!(
            surface
                .is_closed(&k, &domain, SurfParamType::U, None, false)
                .unwrap()
                .0
        );
        let crossing = Point3::new(0.0, 0.0, 0.5);
        for u in [1.0, 3.0] {
            let at = surface.evaluate_point(&k, Point2::new(u, 0.5)).unwrap();
            assert!(at.distance(crossing) <= 1e-12, "u = {u}: {at:?}");
        }
        for (u, x) in [(0.0, 3.0), (2.0, -3.0), (4.0, 3.0)] {
            let at = surface.evaluate_point(&k, Point2::new(u, 0.5)).unwrap();
            assert!(
                at.distance(Point3::new(x, 0.0, 0.5)) <= 1e-12,
                "u = {u}: {at:?}"
            );
        }
        assert!(!at_closed_pole(&k, &surface, &domain, crossing, tol).unwrap());
    }

    /// The unit cylinder about y with its seam at 45 degrees from x towards z (`seamed`) and the
    /// unit cylinder about x (its seam along -z, away from the points here), as the two-point
    /// tracer takes them: their intersection's branch in the plane x = y is the ellipse
    /// `(cos s, cos s, sin s)`, which crosses `seamed`'s seam at s = 45 degrees, at the speed
    /// `sqrt(1 + sin^2 s)`, `sqrt(1.5)` there. The curve between the branch's points at `from`
    /// and `to` degrees, its start's tangent the given direction.
    fn traced_on_branch(k: &Kernel, from: f64, to: f64, tol: f64) -> SrfSrfCurves {
        let r = 0.5_f64.sqrt();
        let seamed = unit_cylinder(
            k,
            Point3::new(0.0, -5.0, 0.0),
            Vec3::new(r, 0.0, r),
            Vec3::new(r, 0.0, -r),
        );
        let about_x = unit_cylinder(
            k,
            Point3::new(-5.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, -1.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        assert!(on_closed_seam(k, &seamed.0, &seamed.1, Some(on_branch(1.0, 45.0)), tol).unwrap());
        let s = from.to_radians();
        let mut dir = Vec3::new(-det::sin(s), -det::sin(s), det::cos(s));
        srf_srf_intersection_with_context(
            k,
            Some(on_branch(1.0, from)),
            Some(on_branch(1.0, to)),
            Some(&mut dir),
            None,
            &seamed.0,
            &about_x.0,
            tol,
            0.1,
            SrfSrfOptions::default(),
            None,
        )
        .unwrap()
    }

    /// solidcraft#27122 end to end: the two-point trace of `traced_on_branch` stops at the
    /// seam. An end past the seam within the trace's end allowance (100 times the tolerance
    /// 4e-5, 0.004) used to be taken as reached, and the curve ended short of it. Now the curve
    /// runs on across the seam to the end, for every gap from just over the tolerance (5e-5)
    /// up to the allowance (0.0033, the issue's R0.14), with no UV curve on the seamed cylinder
    /// (the merge cuts it there). The same from a start just before the seam (both ends within
    /// the allowance of it: the trace from the start is a piece of its own, not the start). An
    /// end before the seam is the plain trace, with both UV curves.
    #[test]
    fn a_curve_ending_just_past_a_seam_runs_on_across_it_to_its_end() {
        let k = Kernel::default();
        let tol = 4e-5;
        // the branch's angle `gap` along it from the seam
        let along = |gap: f64| 45.0 + (gap / 1.5_f64.sqrt()).to_degrees();
        for gap in [5e-5, 1e-4, 5e-4, 1e-3, 2e-3, 3.3e-3] {
            for from in [0.0, along(-3e-3)] {
                let (start, end) = (on_branch(1.0, from), on_branch(1.0, along(gap)));
                let got = traced_on_branch(&k, from, along(gap), tol);
                let curve = got.curve_3d.expect("a curve");
                let (a, b) = curve_ends(&k, &curve);
                assert!(
                    a.distance(start) <= tol && b.distance(end) <= tol,
                    "gap {gap}, from {from}: {} {}",
                    a.distance(start),
                    b.distance(end)
                );
                assert!(got.uv_curve1.is_none(), "gap {gap}, from {from}");
                assert!(got.uv_curve2.is_some(), "gap {gap}, from {from}");
            }
        }
        // an end 0.002 before the seam: the trace reaches it
        let (start, end) = (on_branch(1.0, 0.0), on_branch(1.0, along(-2e-3)));
        let got = traced_on_branch(&k, 0.0, along(-2e-3), tol);
        let curve = got.curve_3d.expect("a curve");
        let (a, b) = curve_ends(&k, &curve);
        assert!(
            a.distance(start) <= tol && b.distance(end) <= tol,
            "{a:?} {b:?}"
        );
        assert!(got.uv_curve1.is_some() && got.uv_curve2.is_some());
    }

    #[test]
    fn a_side_edge_chain_keeps_every_default_guess_after_the_corner_section() {
        let defaults = [0.4, 0.05, 0.1, 0.23, 0.5, 0.77, 0.9, 0.95, 0.99];
        let corner = |in_plane| {
            Some(CornerGuess {
                t: 0.7,
                in_plane,
                other: None,
            })
        };
        // further along a chain: the corner's guess first, then all nine defaults, the
        // radius-based one included
        let chain: Vec<f64> = rail_end_guesses(corner(true), false, &defaults).collect();
        assert_eq!(chain.len(), 10);
        assert_eq!(chain[0], 0.7);
        assert_eq!(chain[1..], defaults);
        // at the corner's own side edge it takes the radius-based guess's place
        let at_corner: Vec<f64> = rail_end_guesses(corner(true), true, &defaults).collect();
        assert_eq!(at_corner.len(), 9);
        assert_eq!(at_corner[0], 0.7);
        assert_eq!(at_corner[1..], defaults[1..]);
        // a section found off the vertex's own plane can lie anywhere: the radius-based guess stays
        let off_plane: Vec<f64> = rail_end_guesses(corner(false), true, &defaults).collect();
        assert_eq!(off_plane, chain);
        // without a corner guess the defaults are tried as they are, on either edge
        for edge in [false, true] {
            let none: Vec<f64> = rail_end_guesses(None, edge, &defaults).collect();
            assert_eq!(none, defaults);
        }
    }

    #[test]
    fn live_solver_lookup_retains_virtuals_and_actual_identity() {
        struct Derived(FilletSolver);
        impl FilletSolverOps for Derived {
            fn solver(&self) -> &FilletSolver {
                &self.0
            }
            fn solver_mut(&mut self) -> &mut FilletSolver {
                &mut self.0
            }
            fn jacobian_size(&self) -> Result<usize> {
                Ok(7)
            }
        }
        let id = FilletSolverId(37);
        let mut derived = Derived(FilletSolver::new(1e-5, 1e-3, 0.01));
        let mut table = RailSolvers::Live(id, &mut derived);
        assert_eq!(
            table.solver_ops_mut(id).unwrap().jacobian_size().unwrap(),
            7
        );
        table.solver_mut(id).unwrap().set_extension_factor(4.5);
        assert_eq!(table.solver(id).unwrap().extension_factor(), 4.5);
        assert!(matches!(
            table.solver_ops_mut(FilletSolverId(0)),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(derived.0.extension_factor(), 4.5);
    }

    #[test]
    fn geometry_offsets_precede_solver_resolution() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let mut geom =
            super::super::p1::FilletGeom::new(&k, None, super::super::p1::FilletGeomType::Default)
                .unwrap();
        geom.solver = Some(FilletSolverId(91));
        geom.off_surfs[0] = Some(
            crate::blend::fillet_custom_solver::OffsetSurface::new(
                &k,
                2.75,
                bilinear(0.0),
                crate::blend::fillet_custom_solver::SurfaceId::Free(8),
                crate::surface::offset_surface::SS_UNKNOWN,
            )
            .unwrap(),
        );
        let g = fb.add_geom(geom);
        // An empty table: the geometry's own offset surface is read before the
        // solver is resolved, so reaching the solver at all would be an error here.
        let table = RailSolvers::Indexed(&mut []);
        assert_eq!(
            table
                .offset_surface(&fb, g, 0)
                .unwrap()
                .unwrap()
                .offset_distance(),
            2.75
        );
        assert!(matches!(
            table.offset_surface(&fb, g, 1),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    fn bilinear(z: f64) -> Surface {
        // a plane at height z with its NURB
        let mut p = Plane::from_normal(Point3::new(0.0, 0.0, z), Vec3::new(0.0, 0.0, 1.0));
        p.make_nurb().unwrap();
        Surface::from(p)
    }

    #[test]
    fn srf_srf_of_parallel_planes_fails() {
        let k = Kernel::default();
        let a = bilinear(0.0);
        let b = bilinear(1.0);
        let r = srf_srf_intersection(
            &k,
            None,
            None,
            None,
            None,
            &a,
            &b,
            1e-6,
            0.5,
            SrfSrfOptions::default(),
        );
        assert!(r.is_err());
    }

    #[test]
    fn destroy_geom_clears_members() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let geom =
            super::super::p1::FilletGeom::new(&k, None, super::super::p1::FilletGeomType::Default)
                .unwrap();
        let g = fb.add_geom(geom);
        fb.geom_mut(g).unwrap().center_line_curve = Some(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap()
            .into(),
        );
        fb.destroy_geom(g).unwrap();
        assert!(fb.geom(g).unwrap().center_line_curve.is_none());
        assert!(fb.geom(g).unwrap().vertices.is_empty());
    }

    /// The setback is measured from the filleted vertex along the edge (WR-445), also on an
    /// edge whose primary edge use runs against its curve, where upstream measures from the
    /// far vertex whichever end is filleted.
    #[test]
    fn a_setback_is_measured_from_the_filleted_vertex() {
        let mut k = Kernel::default();
        let target =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 60.0, 40.0, 20.0)
                .unwrap();
        let dist = 8.0;
        // (the edge runs against its curve, the distance of the setback point from where it
        // belongs) for each end of each edge of the box
        let errors = |k: &Kernel| {
            let mut out = Vec::new();
            for e in crate::topology::brep::p1::edges(&target, None).unwrap() {
                let (start, end) = edge::start_end_vertices(&target, e).unwrap();
                let against = edge::vertex(&target, e).unwrap() != start;
                for (cp, other) in [(start, end), (end, start)] {
                    let cp_pt = vertex::point(&target, cp.unwrap()).unwrap();
                    let other_pt = vertex::point(&target, other.unwrap()).unwrap();
                    let expected = cp_pt + (other_pt - cp_pt) * (dist / cp_pt.distance(other_pt));
                    let (orig, _) = set_back_frame(k, &target, e, cp, dist, "test").unwrap();
                    out.push((against, orig.distance(expected)));
                }
            }
            out
        };

        let found = errors(&k);
        assert!(
            found.iter().any(|&(against, _)| against),
            "no edge runs against its curve"
        );
        assert!(found.iter().all(|&(_, err)| err < 1e-9), "{found:?}");
    }

    /// The setback walks the edge's own interval, not its curve's natural interval (WR-445):
    /// each box edge's curve is replaced by a line running 10 past both its ends, the edge
    /// keeping the middle part as its interval. Upstream walks from the natural interval's
    /// start, 10 outside the edge, from either end.
    #[test]
    fn a_setback_walks_the_edges_own_interval() {
        let mut k = Kernel::default();
        let mut target =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 60.0, 40.0, 20.0)
                .unwrap();
        let (dist, past) = (8.0, 10.0);
        let edges = crate::topology::brep::p1::edges(&target, None).unwrap();
        for &e in &edges {
            let (start, end) = edge::start_end_vertices(&target, e).unwrap();
            let a = vertex::point(&target, start.unwrap()).unwrap();
            let b = vertex::point(&target, end.unwrap()).unwrap();
            let len = a.distance(b);
            let dir = (b - a) * (1.0 / len);
            let line = Curve::from(crate::curve::line::Line::from_points(
                a - dir * past,
                b + dir * past,
                3,
            ));
            let total = len + 2.0 * past;
            let data = target.edge_mut(e).unwrap();
            data.curve = Some(line);
            data.interval = Extent1d::from_min_max(past / total, (past + len) / total);
        }
        let errors = |k: &Kernel| {
            let mut out = Vec::new();
            for &e in &edges {
                let natural = edge::curve(&target, e).unwrap().unwrap().natural_interval();
                let own = edge::interval(&target, e).unwrap();
                assert!(
                    own.min() > natural.min() && own.max() < natural.max(),
                    "{own:?} in {natural:?}"
                );
                let (start, end) = edge::start_end_vertices(&target, e).unwrap();
                for (cp, other) in [(start, end), (end, start)] {
                    let cp_pt = vertex::point(&target, cp.unwrap()).unwrap();
                    let other_pt = vertex::point(&target, other.unwrap()).unwrap();
                    let expected = cp_pt + (other_pt - cp_pt) * (dist / cp_pt.distance(other_pt));
                    let (orig, _) = set_back_frame(k, &target, e, cp, dist, "test").unwrap();
                    out.push(orig.distance(expected));
                }
            }
            out
        };

        let fixed = errors(&k);
        assert!(fixed.iter().all(|&err| err < 1e-9), "{fixed:?}");
    }

    #[test]
    fn vertex_calculators_need_a_corner() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let v = fb
            .brep_mut()
            .add_vertex(Point3::new(0.0, 0.0, 0.0))
            .unwrap();
        fb.insert_fillet_vertex(v, super::super::p1::FilletVertex::new(&k, None));
        let mut target = Brep::new();
        let mut solvers: Vec<FilletSolver> = Vec::new();
        // #13790, #15034, #19810: the caller's input (this vertex, built with the public
        // API, has no corner), keeping the status of the bare `Upstream` it replaced
        let no_corner = |r: Result<()>, op: &'static str| {
            let e = r.unwrap_err();
            assert_eq!(
                (e.operation(), e.blend_failure()),
                (op, Some(&BlendFailure::FilletVertexWithoutCorner))
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert!(!e.is_defect());
            assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        };
        let none = CornerLookup::default();
        no_corner(
            fb.calc_rail_int_rail(&k, v, none, &mut solvers, &mut target),
            OP_RAIL_RAIL,
        );
        no_corner(
            fb.calc_rail_int_edgeuse(&k, v, None, none, &mut solvers, &mut target),
            OP_RAIL_EU,
        );
        no_corner(
            fb.calc_vert_on_cross_section(&k, v, None, none, &mut solvers, &mut target),
            OP_CROSS,
        );
        no_corner(
            fb.calc_set_back_vert(&k, v, none, &mut solvers, &target),
            OP_SETBACK,
        );
        // with a corner: no rail geometries is SM_ERR; without a corner store (an
        // empty table) the corner id is not in the table
        fb.fillet_vertex_mut(v)
            .unwrap()
            .set_fillet_corner(Some(FilletCornerId(0)));
        let e = fb
            .calc_rail_int_rail(&k, v, none, &mut solvers, &mut target)
            .unwrap_err();
        assert_eq!(
            (e.operation(), e.blend_failure()),
            (
                OP_RAIL_RAIL,
                Some(&BlendFailure::FilletSetUpInvalid(FilletSetUp::VertexGeoms))
            )
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(e.upstream_status(), Some(1001));
        let e = fb
            .calc_rail_int_edgeuse(&k, v, None, none, &mut solvers, &mut target)
            .unwrap_err();
        // the NULL corner (`CornerLookup::corner`, p1): a stage failure (#15034)
        assert_eq!(
            (
                e.operation(),
                e.kind() == crate::error::ErrorKind::StageFailed && e.is_defect()
            ),
            ("blend::fillet_geom::p1::CornerLookup::corner", true),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        // an id outside the table is the NULL corner (`CornerLookup::corner`, p1, a stage
        // failure since #15034); a corner in it gets to the geometry check
        let e = fb
            .calc_set_back_vert(&k, v, CornerLookup::table(&[]), &mut solvers, &target)
            .unwrap_err();
        assert_eq!(
            (
                e.operation(),
                e.kind() == crate::error::ErrorKind::StageFailed && e.is_defect()
            ),
            ("blend::fillet_geom::p1::CornerLookup::corner", true),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        let corners = [FilletCorner::new(
            crate::blend::fillet_corner::p3::FilletCornerKind::FourByThree,
            None,
            None,
            None,
            1e-6,
            1e-3,
        )];
        let table = CornerLookup::table(&corners);
        for (r, expected) in [
            (
                fb.calc_rail_int_edgeuse(&k, v, None, table, &mut solvers, &mut target),
                OP_RAIL_EU,
            ),
            (
                fb.calc_vert_on_cross_section(&k, v, None, table, &mut solvers, &mut target),
                OP_CROSS,
            ),
            (
                fb.calc_set_back_vert(&k, v, table, &mut solvers, &target),
                OP_SETBACK,
            ),
        ] {
            let e = r.unwrap_err();
            assert_eq!(
                (e.operation(), e.blend_failure()),
                (
                    expected,
                    Some(&BlendFailure::FilletSetUpInvalid(FilletSetUp::VertexGeoms))
                )
            );
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
            assert!(!e.is_defect());
            assert_eq!(e.upstream_status(), Some(1001));
        }
    }

    /// The cylinder of radius 1 about the line through `origin` along `seam x across`, 10 long
    /// from `origin`, its seam along `seam` from the axis.
    fn unit_cylinder(k: &Kernel, origin: Point3, seam: Vec3, across: Vec3) -> (Surface, Extent2d) {
        let frame = Axis2Placement::new(origin, seam, across);
        let mut cylinder = Cone::create_canonical_cylinder(k, &frame, 1.0).unwrap();
        let mut domain = Extent2d::default();
        domain.set_min_max_coords(0.0, 0.0, 360.0, 10.0).unwrap();
        cylinder.adjust_step_uv_domain(k, &domain).unwrap();
        let surface = Surface::from(cylinder);
        let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
        (surface, domain)
    }

    /// The ellipse `(cos s, ±cos s, sin s)` over `from..to` degrees: a branch of the
    /// intersection of the unit cylinders about y and about x, in the plane x = ±y.
    fn branch(k: &Kernel, sign: f64, from: f64, to: f64) -> Curve {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let x = Vec3::new(1.0, sign, 0.0) / 2.0_f64.sqrt();
        let domain = Extent1d::from_min_max(from, to);
        let opts = EllipseOptions::default();
        let e = Ellipse::new(
            k,
            Point3::ZERO,
            x,
            Vec3::new(0.0, 0.0, 1.0),
            domain,
            2.0_f64.sqrt(),
            1.0,
            &opts,
        );
        Curve::from(e.unwrap())
    }

    fn candidate(curve_3d: Curve) -> Candidate {
        Candidate {
            curve_3d,
            uv_curve1: None,
            uv_curve2: None,
            through: None,
        }
    }

    /// The two surfaces of a pair, each with its domain, as the intersectors take them.
    fn surfaces<'a>(
        a: &'a (Surface, Extent2d),
        b: &'a (Surface, Extent2d),
    ) -> [(&'a Surface, &'a Extent2d); 2] {
        [(&a.0, &a.1), (&b.0, &b.1)]
    }

    fn on_branch(sign: f64, deg: f64) -> Point3 {
        let s = deg.to_radians();
        Point3::new(det::cos(s), sign * det::cos(s), det::sin(s))
    }

    /// #21416 review: two candidates that meet on a closed surface's seam are joined only where
    /// the meeting point is a regular point of the intersection and the two run on through it.
    /// The unit cylinders about y (`a`) and about x (`b`) meet in the ellipses in the planes
    /// x = y and x = -y, which cross at the branch points (0, 0, ±1), where both normals are z.
    /// - With `a`'s seam through (0, 0, 1), the branch x = y from (1, 1, 0) up to it and the
    ///   branch x = -y on from it to (-1, 1, 0) meet on the seam, two different branches turning
    ///   a right angle there: not joined.
    /// - With `a`'s seam at 45 degrees, through the regular point at 45 degrees of the branch
    ///   x = y (the normals 60 degrees apart), that branch cut there is joined, and runs from
    ///   the start to the end.
    /// - The same seam, the piece from 20 to 45 degrees and the piece from 45 back to 0: one
    ///   branch, but the second turns back over the first: not joined.
    /// - The piece from 0 to 45 degrees and a segment from the seam point: it runs on along the
    ///   branch's tangent, kinks 11 degrees off it (beyond the kernel's angle tolerance) or
    ///   leaves across the branch; only the first continues the piece.
    #[test]
    fn candidates_meeting_on_a_seam_are_joined_only_where_they_run_on() {
        let k = Kernel::default();
        let approx_tol = 5e-6;
        let (z, x, y) = (
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let about_x = unit_cylinder(&k, Point3::new(-5.0, 0.0, 0.0), -z, y);
        let top = unit_cylinder(&k, Point3::new(0.0, -5.0, 0.0), z, x);
        let r = 0.5_f64.sqrt();
        let at_45 = unit_cylinder(
            &k,
            Point3::new(0.0, -5.0, 0.0),
            Vec3::new(r, 0.0, r),
            Vec3::new(r, 0.0, -r),
        );
        // two branches meeting at the branch point (0, 0, 1) on `a`'s seam
        let cands = [
            candidate(branch(&k, 1.0, 0.0, 90.0)),
            candidate(branch(&k, -1.0, 90.0, 180.0)),
        ];
        let (start, end) = (on_branch(1.0, 0.0), on_branch(-1.0, 180.0));
        assert!(on_closed_seam(&k, &top.0, &top.1, Some(z), approx_tol).unwrap());
        let got =
            candidates_across_seam(&k, &cands, start, end, surfaces(&top, &about_x), approx_tol);
        assert!(got.unwrap().is_none());

        // one branch cut at the regular point at 45 degrees, on `a`'s seam
        let seam = on_branch(1.0, 45.0);
        assert!(on_closed_seam(&k, &at_45.0, &at_45.1, Some(seam), approx_tol).unwrap());
        let cands = [
            candidate(branch(&k, 1.0, 0.0, 45.0)),
            candidate(branch(&k, 1.0, 45.0, 80.0)),
        ];
        let (start, end) = (on_branch(1.0, 0.0), on_branch(1.0, 80.0));
        let got = candidates_across_seam(
            &k,
            &cands,
            start,
            end,
            surfaces(&at_45, &about_x),
            approx_tol,
        );
        let joined = got.unwrap().and_then(|c| c.curve_3d).expect("joined");
        let (a, b) = curve_ends(&k, &joined);
        assert!(
            a.distance(start) <= 1e-9 && b.distance(end) <= 1e-9,
            "{a:?} {b:?}"
        );

        // #36541: the same branch cut at the same point with `a`'s seam elsewhere, through
        // (0, 0, 1), and `b`'s through (0, 0, -1): a cut on no seam, joined, with a UV curve on
        // both surfaces
        assert_eq!(
            seams_through(&k, seam, surfaces(&top, &about_x), approx_tol).unwrap(),
            [false, false]
        );
        let got =
            candidates_across_seam(&k, &cands, start, end, surfaces(&top, &about_x), approx_tol)
                .unwrap()
                .expect("joined off the seams");
        assert!(got.uv_curve1.is_some() && got.uv_curve2.is_some());
        let (a, b) = curve_ends(&k, &got.curve_3d.expect("a curve"));
        assert!(
            a.distance(start) <= 1e-9 && b.distance(end) <= 1e-9,
            "{a:?} {b:?}"
        );
        // two branches meeting at the branch point (0, 0, 1) on no seam: still not joined
        assert_eq!(
            seams_through(&k, z, surfaces(&at_45, &about_x), approx_tol).unwrap(),
            [false, false]
        );
        let turned = [
            candidate(branch(&k, 1.0, 0.0, 90.0)),
            candidate(branch(&k, -1.0, 90.0, 180.0)),
        ];
        let got = candidates_across_seam(
            &k,
            &turned,
            on_branch(1.0, 0.0),
            on_branch(-1.0, 180.0),
            surfaces(&at_45, &about_x),
            approx_tol,
        );
        assert!(got.unwrap().is_none());

        // the second piece turns back over the first at the seam
        let cands = [
            candidate(branch(&k, 1.0, 20.0, 45.0)),
            candidate(branch(&k, 1.0, 0.0, 45.0)),
        ];
        let (start, end) = (on_branch(1.0, 20.0), on_branch(1.0, 0.0));
        let got = candidates_across_seam(
            &k,
            &cands,
            start,
            end,
            surfaces(&at_45, &about_x),
            approx_tol,
        );
        assert!(got.unwrap().is_none());

        // a second piece that kinks at the regular point at 45 degrees: a segment leaving it
        // along the branch's tangent `t` runs on; one turned 11 degrees off it toward `n`,
        // still on the branch's side, kinks; one along `n`, across the branch, turns off it
        let first = branch(&k, 1.0, 0.0, 45.0);
        let t = Vec3::new(-1.0, -1.0, 1.0) / 3.0_f64.sqrt();
        let n = Vec3::new(1.0, -1.0, 0.0) / 2.0_f64.sqrt();
        // (at a fit a hundred times looser too: the ball the turn is read over is no wider than
        // the fit, so the kink is still one; #21959 review)
        for tol in [approx_tol, 100.0 * approx_tol] {
            for (dir, runs_on) in [(t, true), (t + n * 0.2, false), (n, false)] {
                let second = Curve::from(crate::curve::line::Line::from_points(
                    seam,
                    seam + dir * 0.1,
                    3,
                ));
                let got = continues_across(&k, [&first, &second], surfaces(&at_45, &about_x), tol);
                assert_eq!(got.unwrap(), runs_on, "{dir:?} at {tol}");
            }
        }
    }
}
