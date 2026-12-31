//! Fillet geometry of a fillet solver: the ordered intersection points along the
//! filleted edge, the analytic attempt, the offset-surface trace of the fillet centre
//! line (with cusp recovery), the split and self-intersection post-processing, and
//! the point evaluation the fillet intersector steps through.
//!
//! Upstream: `source/SMLib/src/SmFilletSolver.cpp` (1495–2673, 3544–3768),
//! `source/SMLib/inc/SmFilletSolver.h`.
//!
//! | Rust                                        | Upstream                                          |
//! |---------------------------------------------|---------------------------------------------------|
//! | [`FilletSolver::calc_fillet_geom`]          | `SmFilletSolver::CalcFilletGeom`                  |
//! | [`FilletSolver::compute_point_values`]      | `SmFilletSolver::ComputePointValues`              |
//! | `TsRef`, `TsectStore` (private)             | `SmTArray<SmTsectPnt*> sTsectPnts` / `sDeletePnts` (pointers into `SmFilletVertexuse::m_vTsectPnt` or to `new SmTsectPnt`) |
//! | `get_or_create_uv_trim_curve`, `evaluate_binormal` (private) | `SmEdgeuse::GetOrCreateUVTrimCurve` and `SmEdgeuse::EvaluateBinormal` with the defaults `CalcFilletGeom` passes (unit `topology.edgeuse_p3`) |
//!
//! Deviations:
//! - **Unmade fillet geometry (not upstream, tangency-labs/solidcraft#16686).** A trace
//!   whose flush could not make its fillet geometry (its surface not skinned, or its
//!   self-intersection not smoothed) fails with that pass's error: before a cusp recovery
//!   that would read the geometry's stale centre line, or at the end unless a later flush
//!   made the geometry (`UnmadeGeometry`, judged on the intersector's own flush flags, not
//!   on a pass's outcome). Upstream only notes it in the solver's
//!   sticky status and returns success, leaving the geometry without curves (or with an
//!   earlier pass's).
//! - **Object model.** The solver's virtuals are the [`FilletSolverOps`] trait object
//!   passed in (`this`); `SmContext` arguments are the [`Kernel`]. The filleted edge,
//!   its edge uses and their UV trim curves belong to the *target* [`Brep`]; rails,
//!   fillet vertex uses and fillet geometries to the pseudo B-rep [`FilletBrep`];
//!   `m_vFilletGeoms` holds their [`FilletGeomId`]s. Where upstream follows a
//!   geometry's `GetFilletSolver()` pointer to another solver
//!   (`SmFilletEdge::CalcCrossSection`), the caller's solver table resolves it.
//! - **Intersection point list.** `sTsectPnts` mixes pointers into fillet vertex uses
//!   (`SmFilletVertexuse::GetTsectPnt()`, the rail-end points) and points allocated by
//!   this function (G1-knot points, the cusp-recovery point). Here the list holds
//!   `TsRef` handles: a vertex use id, or an index into a local append-only store
//!   (`sDeletePnts`, which lives as long as the call). Every in-place write upstream
//!   makes through those pointers (the `smos_CleanUpNoise` of the rail-end UVs, the
//!   `m_dCurveParameter = -SM_BIG_DOUBLE` sort mark, everything `DoPointIntersection`
//!   writes) goes back to the storage the handle names; `DoPointIntersection` works on
//!   a snapshot that is written back point by point.
//! - **Finite-difference step (not upstream, ND-3).** `ComputePointValues` steps by the
//!   step of the point it evaluates: `1e-3` at a tangent point, `1e-5` otherwise.
//!   Upstream keeps the step in `static double sdStaticStep`, set once per process by
//!   the first finite-difference evaluation, so every later blend steps by whatever the
//!   first one needed.
//! - **Intersector.** `SmFilletIntersector sFI(*pOffsetSrf1, ..)` traces copies of the
//!   solver's offset surfaces seen as [`Surface`]s (the intersector borrows its
//!   surfaces while the solver stays mutable). Upstream they are the solver's own
//!   objects, so the zero offsets of `SetSurfacesToZeroOffset` (the rail span tests
//!   and Hermite maps of `TestSpanAccuracy`, `ComputeNextPoint`, `FlushCurve`), the
//!   restores of `ReloadSurfaceOffsets` and the per-point `SetupOffsetValues`
//!   distances reach the intersector: the copies' distances (a `Cell` in
//!   [`OffsetSurface`](crate::surface::offset_surface::OffsetSurface)) are set to the
//!   solver's on entry to `DoPointIntersection` and after every solver call it makes
//!   that may change them. A base extension the solver stores on its own surfaces is
//!   rebuilt by the copies' evaluations instead.
//! - **Callees.** `CalcCylinderFilletGeom`, `CalcTorusFilletGeom`,
//!   `RecordFilletError` (`blend.fillet_solver_p2`; the point list is passed as a
//!   snapshot, they read it only); `sm_FindFilletTsectPnt`, `StepSolve`
//!   (`blend.fillet_solver_p3`; `StepSolve` gets no target B-rep for
//!   `LoadInitialValues`, as the fillet intersector's solvers pass none);
//!   `SmFilletGeom::TopologySplit` (`blend.fillet_geom_p3`, with the geometry's solver,
//!   this one); `SmFilletEdge::CalcCrossSection` (`blend.fillet_geom_p5`, default
//!   `pCorner = NULL`). `SmEdgeuse::EvaluateBinormal` and `GetOrCreateUVTrimCurve` are
//!   those of `topology.edgeuse_p3` (whose own unported paths, e.g.
//!   `SmSurface::DropCurve`, still return [`SolidError::Unported`]);
//!   `SmFilletGeom::CalcBlendingGeom` is `blend.fillet_geom_p4`'s, given this solver
//!   as the geometry's `GetFilletSolver()`.
//! - **`sFI.DoPointIntersection`** is [`FilletIntersector::do_point_intersection`]
//!   (the base driver with the `SmFilletIntersector` overrides) on a copy of the
//!   points in the intersector's arena, copied back afterwards. The intersector sees
//!   this solver through a private adapter implementing the intersector's
//!   `FilletSolverOps`; its writes into the fillet geometry go to the pseudo B-rep (the
//!   rail curve's `SmEdge::SetCurve` with its notification, the mate's UV curve), but
//!   `FlushCurve` stops before them at the self-intersection handler, the executive's
//!   member (`blend.fillet_executive_p1`, not ported). `m_pEndPoint` keeps pointing at the previous
//!   call's point when a call does not set it (upstream: the caller's live point;
//!   here: the arena copy).
//! - **Iteration.** No recursion. Loops are bounded: two surfaces, two rails of two
//!   edge uses, the G1 knots and points, ten trace passes, twenty cusp skips, three
//!   drop tolerances.
//! - **Exact round classes (WR-669, #2085).** With `fixes.fillet_exact_round_classes`, the
//!   try-chain (`c3_try_analytic`) is replaced by the SolidCraft fork's classification
//!   (tangency-labs/smlib@b5f2867, 7ac037e): `ClassifyExactBlend` and
//!   `CalcExactFilletGeom` (`blend::fillet_exact`), whose failures are errors.

use super::p1::{FilletSolver, FilletSolverOps};
use super::p2::SolverErrorObject;
use crate::blend::fillet_custom_solver::OffsetSurface;
use crate::blend::fillet_executive::p3::ErrorInfo;
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilletBrep, FilletErrorType, FilletGeomId, FilletGeomType, FilletSolverId,
};
use crate::blend::fillet_geom::p3::{NoCorners, SplitCorners};
use crate::blend::fillet_intersector::{FilletIntersector, StepSolve as StepSolveFlags};
use crate::blend::fillet_solver::p1::NoExtensionCorners;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, FilletSetUp, SolverFailure};
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::p7::drop_vectors_at;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p2::BinormalEval;
use crate::topology::edgeuse::p3::{self as edgeuse_p3, BinormalOptions};
use crate::topology::{Brep, EdgeId, EdgeuseId, VertexuseId};

const OP: &str = "blend::fillet_solver::p4";

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

#[track_caller]
fn fail(cause: SolverFailure) -> SolidError {
    SolidError::blend_solver(OP, cause)
}

/// A rail edge of the caller's fillet geometry without its 3D curve:
/// [`BlendFailure::FilletSetUpInvalid`] ([`FilletSetUp::RailCurve`]), status
/// `SM_ERR_NULL_POINTER`.
#[track_caller]
fn rail_without_curve() -> SolidError {
    SolidError::blend(OP, BlendFailure::FilletSetUpInvalid(FilletSetUp::RailCurve))
}

/// An edge use of the caller's body without an edge: [`BlendFailure::EdgeUseWithoutEdge`]
/// at the edge use, status `SM_ERR_NULL_POINTER`.
fn edge_use_without_edge(edgeuse: EdgeuseId) -> SolidError {
    SolidError::blend_at(
        OP,
        BlendFailure::EdgeUseWithoutEdge,
        crate::error::EntityRef::Edgeuse(edgeuse),
    )
}

// =====================================================================================
// SHARED: data model (sTsectPnts), state passed between the chunks, public resolver
// =====================================================================================

/// An entry of `sTsectPnts` (an `SmTsectPnt*`): which storage the point lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TsRef {
    /// `&pVU->GetTsectPnt()`: the point stored in a pseudo-B-rep fillet vertex use.
    Vertexuse(VertexuseId),
    /// A point this call allocated (`new SmTsectPnt`, owned by `sDeletePnts`): an index
    /// into [`TsectStore`].
    Local(usize),
}

/// `sDeletePnts`: the points this call allocates. Append-only, so a [`TsRef::Local`]
/// stays valid for the whole call (as upstream's pointers until `sObjs` deletes them).
#[derive(Debug, Clone, Default)]
struct TsectStore {
    local: Vec<TsectPnt>,
}

impl TsectStore {
    /// `new SmTsectPnt` + `sDeletePnts.Add`: stores `point` and returns its handle.
    fn alloc(&mut self, point: TsectPnt) -> TsRef {
        self.local.push(point);
        TsRef::Local(self.local.len() - 1)
    }

    /// `*pTsectPnt`.
    fn get<'a>(&'a self, fillets: &'a FilletBrep, r: TsRef) -> Result<&'a TsectPnt> {
        match r {
            TsRef::Vertexuse(vu) => Ok(fillets.fillet_vertexuse(vu)?.tsect_pnt()),
            TsRef::Local(i) => self
                .local
                .get(i)
                .ok_or_else(|| invalid("local intersection point out of range")),
        }
    }

    /// `*pTsectPnt`, for an in-place write (it lands in the vertex use for a rail-end
    /// point, as upstream's write through the pointer does).
    fn get_mut<'a>(
        &'a mut self,
        fillets: &'a mut FilletBrep,
        r: TsRef,
    ) -> Result<&'a mut TsectPnt> {
        match r {
            TsRef::Vertexuse(vu) => Ok(fillets.fillet_vertexuse_mut(vu)?.tsect_pnt_mut()),
            TsRef::Local(i) => self
                .local
                .get_mut(i)
                .ok_or_else(|| invalid("local intersection point out of range")),
        }
    }

    /// Copies of the points `refs` names, in order (for a callee that takes the array
    /// of points; write them back with [`TsectStore::write_back`]).
    fn snapshot(&self, fillets: &FilletBrep, refs: &[TsRef]) -> Result<Vec<TsectPnt>> {
        refs.iter()
            .map(|r| self.get(fillets, *r).cloned())
            .collect()
    }

    /// Writes `points` (a [`TsectStore::snapshot`] of `refs`, possibly changed) back
    /// to the storage each handle names, in order (a handle listed twice gets its last
    /// value; upstream's two pointers would alias one point).
    fn write_back(
        &mut self,
        fillets: &mut FilletBrep,
        refs: &[TsRef],
        points: &[TsectPnt],
    ) -> Result<()> {
        if refs.len() != points.len() {
            return Err(invalid("intersection point snapshot length changed"));
        }
        for (r, p) in refs.iter().zip(points) {
            *self.get_mut(fillets, *r)? = p.clone();
        }
        Ok(())
    }
}

/// Actual executive and solver records borrowed by `CalcFilletGeom`.
/// The current solver remains the same object supplied as mutable operations.
pub trait FilletGeometryContext {
    /// Prepare extension flags from the actual endpoint corners.
    ///
    /// # Errors
    /// Actual corner resolution or preparation failures.
    fn set_extension_flags(
        &self,
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &Brep,
    ) -> Result<()>;

    /// Resolve an actual solver ID; borrow `current` only for this lookup's use.
    ///
    /// # Errors
    /// An unresolved solver identity or missing actual record.
    fn solver<'s>(
        &'s self,
        id: FilletSolverId,
        current: &'s FilletSolver,
    ) -> Result<&'s FilletSolver>;

    /// The executive's corner table (`m_vFilletCorners`), which the pseudo-B-rep
    /// edge calculations read.
    fn corners(&self) -> CornerLookup<'_>;

    /// The executive's corners as `TopologySplit` reaches and changes them.
    fn split_corners(&mut self) -> &mut dyn SplitCorners;
}

enum GeometrySolvers<'a> {
    Indexed(&'a [FilletSolver]),
    Live(&'a mut dyn FilletGeometryContext),
}

/// The objects `CalcFilletGeom` reaches besides the solver.
struct Cx<'a> {
    /// The kernel (`m_crContext`).
    k: &'a Kernel,
    /// The target B-rep: the filleted edge, its edge uses and UV trim curves.
    target: &'a mut Brep,
    /// The pseudo B-rep: rails, fillet vertex uses (rail-end points), geometries.
    fillets: &'a mut FilletBrep,
    /// The executive's solver table (`GetFilletSolver()` of the pseudo B-rep's
    /// geometries, read by `SmFilletEdge::CalcCrossSection`).
    solvers: GeometrySolvers<'a>,
    /// The executive's error record `RecordFilletError` notes into
    /// (`m_pExecutive->NoteFilletError`); `None` for a standalone entry point, which
    /// notes into a scratch record.
    error_info: Option<&'a mut ErrorInfo<SolverErrorObject>>,
}

/// The locals of `CalcFilletGeom` that live across the chunks.
#[derive(Debug, Clone)]
struct CalcState {
    // ---- C1: setup (:1499-1553) ------------------------------------------------------
    /// `pEdgeCurve`: the edge's curve (a kind derived from `SmBSplineCurve`, checked
    /// with [`bspline_curve_cast`]); virtual calls go through [`Curve`].
    edge_curve: Curve,
    /// `sIvl = pEdge->GetInterval()`.
    ivl: Extent1d,
    /// `sPVSt`: position and first derivative at `sIvl.GetMin()`.
    pv_start: [Vec3; 2],
    /// `sPVEn`: position and first derivative at `sIvl.GetMax()`.
    pv_end: [Vec3; 2],
    /// `pBaseSrf1`, `pBaseSrf2`: copies of `GetSurface(i)->GetBaseSurface()` taken at
    /// the start (upstream holds the pointers; nothing in the call replaces a base).
    base_surfaces: [Surface; 2],
    /// `pFilletGeom0 = m_vFilletGeoms[0]`.
    geom0: FilletGeomId,
    /// `bSplitOriginalFillet = pFilletGeom0->GetSplitFlag()`.
    split_original_fillet: bool,
    /// `pSplitTsectPnt` (`NULL` until a G1-knot point at the split parameter is made).
    split_tsect_pnt: Option<TsRef>,
    // ---- C1/C2: the point list (:1582-1920) ------------------------------------------
    /// `sDeletePnts` (the points this call allocates).
    store: TsectStore,
    /// `sTsectPnts`.
    tsect_pnts: Vec<TsRef>,
    /// `bDoSorting`.
    do_sorting: bool,
    // ---- C3: trace setup (:2028-2090) ------------------------------------------------
    /// The trace locals C3 sets and C4/C5 use.
    trace: TraceLocals,
}

/// The locals of the trace (:2028-2090), set by C3.
#[derive(Debug, Clone)]
struct TraceLocals {
    /// `sDomain1`, `sDomain2` after `SetupOffsetExtension`.
    domains: [Extent2d; 2],
    /// `dThisApproxTol3d = GetThisApproxTol3d()`.
    approx_tol_3d: f64,
    /// `dAngleTol = GetThisAngTolRad()`.
    angle_tol: f64,
    /// `sDir`: the trace start direction.
    dir: Vec3,
    /// `bReverseTracing`.
    reverse_tracing: bool,
    /// `bExtendBefore` (the local; `m_bExtendBefore` is the solver's).
    extend_before: bool,
    /// `bExtendAfter` (the local).
    extend_after: bool,
}

impl CalcState {
    /// The state after setup (:1499-1553): an empty point list, sorting on, and the
    /// trace locals at neutral values until C3 sets them.
    fn new(
        edge_curve: Curve,
        ivl: Extent1d,
        pv_start: [Vec3; 2],
        pv_end: [Vec3; 2],
        base_surfaces: [Surface; 2],
        geom0: FilletGeomId,
        split_original_fillet: bool,
    ) -> Self {
        // (kernel-free: a lazy analytic answers its NURB-less base's empty domain)
        let domain = base_surfaces[0].natural_uv_domain_if_built();
        Self {
            edge_curve,
            ivl,
            pv_start,
            pv_end,
            base_surfaces,
            geom0,
            split_original_fillet,
            split_tsect_pnt: None,
            store: TsectStore::default(),
            tsect_pnts: Vec::new(),
            do_sorting: true,
            trace: TraceLocals {
                domains: [domain, domain],
                approx_tol_3d: 0.0,
                angle_tol: 0.0,
                dir: pv_start[1],
                reverse_tracing: false,
                extend_before: false,
                extend_after: false,
            },
        }
    }

    /// `*sTsectPnts[i]`.
    fn point<'a>(&'a self, fillets: &'a FilletBrep, i: usize) -> Result<&'a TsectPnt> {
        let r = *self
            .tsect_pnts
            .get(i)
            .ok_or_else(|| invalid("intersection point index out of range"))?;
        self.store.get(fillets, r)
    }
}

/// One pass of the `lWhichSurf` loop after collection (:1593-1752): the UV trim curve
/// of `GetEdgeuse(lWhichSurf)` and `sAllTsectPnts`.
#[derive(Debug, Clone)]
struct SurfPass {
    /// `pUVCurveFilletedEdge` (a copy of the edge use's trim curve).
    uv_curve: Curve,
    /// `sAllTsectPnts`.
    all: Vec<TsRef>,
}

/// The fillet intersector of the trace: over copies of the offset surfaces, solution
/// objects unused, the solver's geometry handles.
type TraceIntersector<'s> = FilletIntersector<'s, 's, NoObject, FilletGeomId>;

// =====================================================================================
// PUBLIC API: orchestration (keep the upstream control flow here; chunk bodies below)
// =====================================================================================

impl FilletSolver {
    /// `CalcFilletGeom()`: the fillet geometry of the solver's sector. Collects the
    /// rail-end points of the first fillet geometry, the points at the filleted edge's
    /// G1 knots (and at the split parameter), orders them along a UV trim curve of
    /// the edge, tries an analytic (cylinder / torus) fillet, and otherwise traces the
    /// offset-surface intersection through the points (recovering from cusps), then
    /// splits the geometry when asked, finishes self-intersection patches and undoes a
    /// reversed trace. `ops` is the solver (its virtuals); `target` holds the filleted
    /// edge; `fillets` the pseudo B-rep; `geoms` resolves `m_vFilletGeoms`.
    ///
    /// # Errors
    ///
    /// Upstream's statuses (`SM_ERR`, `SM_ERR_NULL_POINTER`, the callees');
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL`;
    /// [`SolidError::Unported`] from unported callees.
    pub fn calc_fillet_geom(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        solvers: &[FilletSolver],
    ) -> Result<()> {
        Self::calc_fillet_geom_resolved(
            ops,
            k,
            target,
            fillets,
            GeometrySolvers::Indexed(solvers),
            None,
        )
    }

    /// Calculate geometry using the executive's actual corner and solver context.
    ///
    /// # Errors
    /// As [`Self::calc_fillet_geom`], including actual context resolution failures.
    /// `error_info` is the executive's record its `RecordFilletError` calls note into.
    pub fn calc_fillet_geom_with_context(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl FilletGeometryContext,
        error_info: &mut ErrorInfo<SolverErrorObject>,
    ) -> Result<()> {
        Self::calc_fillet_geom_resolved(
            ops,
            k,
            target,
            fillets,
            GeometrySolvers::Live(context),
            Some(error_info),
        )
    }

    fn calc_fillet_geom_resolved<'a>(
        ops: &mut dyn FilletSolverOps,
        k: &'a Kernel,
        target: &'a mut Brep,
        fillets: &'a mut FilletBrep,
        solvers: GeometrySolvers<'a>,
        error_info: Option<&'a mut ErrorInfo<SolverErrorObject>>,
    ) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::solver::calc_fillet_geom");
        let mut cx = Cx {
            k,
            target,
            fillets,
            solvers,
            error_info,
        };

        // :1495-1553 SetExtensionFlags, edge, curve end points, surfaces, geometry 0
        let mut st = c1_setup(ops, &mut cx)?;

        // :1582-1867 build the ordered sTsectPnts on one of the two edge uses
        let edge_closed = st.edge_curve.is_closed(cx.k, &st.ivl, 0.0)?;
        // Not upstream (#16948): the points are sorted along an edge use's trim curve by their
        // parameters on that side. On the side that rides an edge up to a point those are the
        // edge's pipe's, not the face's: the other side alone sorts them
        let rides = crate::blend::ride_to_point::riding_side(ops.solver());
        let sides = c1_sides_to_sort_on(ops, edge_closed)
            .into_iter()
            .enumerate();
        for (tried, which_surf) in sides.filter(|&(_, side)| rides != Some(side)) {
            st.tsect_pnts.clear();
            // :1587-1752 trim curve, closed test, split parameter, G1 points, rail ends
            let Some(pass) = c1_collect_points(ops, &mut cx, &mut st, which_surf, tried == 0)?
            else {
                // closed UV trim curve on the first edge use: try the other one
                continue;
            };
            if st.do_sorting {
                // :1754-1858 drop to the trim curve and insertion-sort
                c2_sort_points(ops, &mut cx, &mut st, which_surf, &pass)?;
                if st.tsect_pnts.len() > 1 {
                    break;
                }
            } else {
                // :1860-1863 both trim curves closed: sTsectPnts.Append(sAllTsectPnts)
                st.tsect_pnts.extend(pass.all.iter().copied());
            }
        }

        // From smlib#82 (WR-697): at an end its corner does not blend, a trace that stops
        // short of the edge's end runs on to it first
        c2_trace_to_edge_ends(ops, &mut cx, &mut st)?;

        // :1872-1920 no points; drop near-duplicate end points
        c2_clean_ends(ops, &mut cx, &mut st)?;

        // :1955-2011 analytic fillet (WR-669, opt-in: the round's exact class instead)
        let conic = matches!(
            ops.solver().fsg,
            Some(super::p1::FilletSurfaceGenerator::Conic)
        );
        let exact = if conic || cx.k.fixes.fillet_exact_round_classes {
            c3_exact_by_class(ops, &mut cx, &mut st)?
        } else {
            c3_try_analytic(ops, &mut cx, &mut st)?
        };
        if exact {
            return Ok(());
        }

        // :2028-2034 domains (and the intersector's surfaces)
        let surfaces = c3_trace_setup(ops, &mut cx, &mut st)?;
        {
            // :2037-2052 SmFilletIntersector sFI(..), extension distance
            let mut fi = c3_make_intersector(ops, cx.k, &st, &surfaces)?;
            // :2054-2090 trace locals, reversal at a tangent last point
            c3_trace_start(ops, &mut cx, &mut st)?;
            // :2093-2467 while (!bFoundAllPoints)
            c4_trace(ops, &mut cx, &mut st, &mut fi)?;
        }

        // :2470-2671 split, self-intersection patches, undo the reversal
        c5_post_process(ops, &mut cx, &mut st)
    }

    /// `ComputePointValues(aUVValues, crUVDomain1, crUVDomain2, dCurveTraceDirection,
    /// rTsectPnt, pOptPreviousPnt)`: the surface values of `point` at the rail UV
    /// points, the centre-line tangent (cross product of the normals, or finite
    /// differences of solver steps for variable offsets and tangent points), the point
    /// type and the UV tangents. `ops` is the solver (its virtuals); the finite
    /// difference step is the point's own (`1e-3` at a tangent point, `1e-5` otherwise).
    ///
    /// # Errors
    ///
    /// Those of `ComputeSurfaceValues`, `StepSolve` and the evaluations; `SM_ERR` when
    /// neither step succeeds or the stepped normals are parallel; a zero tangent's
    /// `Unitize` status; [`SolidError::Unported`] from unported callees.
    pub fn compute_point_values(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        curve_trace_direction: f64,
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
    ) -> Result<()> {
        c6_compute_point_values(
            ops,
            k,
            None,
            uv_values,
            uv_domain1,
            uv_domain2,
            curve_trace_direction,
            point,
            previous,
        )
    }
}

// =====================================================================================
// SHARED: helpers used by more than one chunk
// =====================================================================================

/// `GetSurface(rail)` (an `SmOffsetSurface*`; upstream dereferences it unchecked).
fn offset_surface(ops: &dyn FilletSolverOps, rail: usize) -> Result<&OffsetSurface> {
    ops.solver()
        .surface(rail)?
        .map(|slot| &slot.surface)
        .ok_or_else(|| invalid("no offset surface"))
}

/// `GetSurface(rail)`, mutable (offset distance changes, stored extensions).
fn offset_surface_mut(ops: &mut dyn FilletSolverOps, rail: usize) -> Result<&mut OffsetSurface> {
    ops.solver_mut()
        .surface_mut(rail)?
        .map(|slot| &mut slot.surface)
        .ok_or_else(|| invalid("no offset surface"))
}

/// `GetSurface(rail)->EvaluatePoint(uv, pnt)` on the solver's own surface (an
/// extended base it builds is stored, as upstream's `const` cast does).
fn offset_evaluate_point(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    rail: usize,
    uv: Point2,
) -> Result<Point3> {
    offset_surface_mut(ops, rail)?
        .surface
        .evaluate_point_extending(k, uv)
}

/// `GetSurface(rail)->EvaluateNormal(uv, TRUE, TRUE, n)` on the solver's own surface.
fn offset_evaluate_normal(
    k: &Kernel,
    ops: &mut dyn FilletSolverOps,
    rail: usize,
    uv: Point2,
) -> Result<Vec3> {
    offset_surface_mut(ops, rail)?
        .surface
        .evaluate_normal_extending(k, uv, Side::Left, Side::Left)
}

/// `SM_CAST_PTR(SmBSplineCurve, pCurve)`: the B-spline part of the kinds derived from
/// `SmBSplineCurve` (`SmLine`, `SmEllipse`/`SmCircle`, `SmParabola`, `SmHyperbola`),
/// `None` (upstream `NULL`) for the others.
const fn bspline_curve_cast(curve: &Curve) -> Option<&BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(b) => Some(b),
        CurveKind::Line(l) => Some(l.base()),
        CurveKind::Ellipse(e) => Some(e.base()),
        CurveKind::Hyperbola(h) => Some(h.base()),
        CurveKind::Parabola(p) => Some(p.base()),
        CurveKind::Hermite(_)
        | CurveKind::Projected(_)
        | CurveKind::Iso(_)
        | CurveKind::Offset(_)
        | CurveKind::Conic(_)
        | CurveKind::CrvInVolume(_)
        | CurveKind::CrvOnSurf(_)
        | CurveKind::TangentField(_)
        | CurveKind::Composite(_) => None,
    }
}

/// `SM_CAST_PTR(SmBSplineSurface, pSurface) != NULL`: the kinds derived from
/// `SmBSplineSurface` (`SmPlane`, `SmSurfOfRevolution`, `SmSurfOfExtrusion`, and
/// through `SmSurfOfRevolution` `SmCone`/`SmCylinder`, `SmSphere`, `SmTorus`).
fn is_bspline_surface(surface: &Surface) -> bool {
    matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::ProceduralBlend(_)
    )
}

/// `m_vFilletGeoms` (a copy: the loops over it may add geometries).
fn fillet_geom_ids(ops: &dyn FilletSolverOps) -> Vec<FilletGeomId> {
    ops.solver().fillet_geoms.clone()
}

/// `m_vFilletGeoms.Add(pNewFilletGeom)`.
fn add_fillet_geom(ops: &mut dyn FilletSolverOps, id: FilletGeomId) {
    ops.solver_mut().fillet_geoms.push(id);
}

/// The guess point of a centre-line point at parameter `t` of the filleted edge
/// (B2 at :1641-1657, F2 at :2395-2425): `GetEdgeuse(0)->EvaluateBinormal(t, FALSE,
/// ..)`, the binormal scaled to `|GetSurface(1)->GetOffsetDistance()|` (then halved
/// when `half`: `sBinVec*dOffset*0.5`), dropped into the parameter space of
/// `base0` (`pBaseSrf1->DropVectors(uv, TRUE, TRUE, ..)`) from the binormal's UV
/// point, evaluated on `GetSurface(0)`. Returns the guess point and the edge-use
/// tangent (`sTangent`).
///
/// Not the fork's: where `base0`'s parameterisation is singular at the binormal's UV point
/// (`Surface::is_singularity`: a sphere's pole), the step has no first-order image in the
/// parameters (at a pole the image of a step off it is 0: the guess stays on the pole, and
/// the section solve seeded there, where the longitude is undetermined, finds no section).
/// There the step is taken to the surface in 3D, as the point of `base0` nearest the
/// binormal's point stepped along it, solved from its UV point (as
/// `FilletBrep::calc_join_section` finds a join's feet, #18826), over `within` (the
/// trace's extended domain of `base0`; its natural domain for `None`). Elsewhere the step
/// is the fork's, as it is where the predicate cannot evaluate.
///
/// # Errors
///
/// [`BlendFailure::Defect`] where the stepped point at a singular point does not drop onto
/// `base0`; those of the binormal, the drops and the evaluation.
fn binormal_guess_point(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    base0: &Surface,
    t: f64,
    half: bool,
    within: Option<&Extent2d>,
) -> Result<(Point3, Vec3)> {
    let eu0 = ops
        .solver()
        .edgeuse(0)?
        .ok_or_else(|| invalid("no edge use 0"))?;
    let b = evaluate_binormal(cx.k, cx.target, eu0, t)?;
    let offset = offset_surface(ops, 1)?.offset_distance().abs();
    let mut bin_vec = b.binormal * offset;
    if half {
        bin_vec *= 0.5;
    }
    // A predicate that cannot evaluate keeps the fork's step: that is the guess this point had
    // before the 3D step existed, so a blend that built still builds (propagating the error
    // would refuse it). The 3D step is taken only where the predicate finds a singularity.
    let singular = match base0.is_singularity(cx.k, b.uv, crate::math::EFF_ZERO, false) {
        Ok(sing) => sing.singular,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => false,
    };
    let uv = if singular {
        let domain = match within {
            Some(domain) => *domain,
            None => base0.natural_uv_domain_with_nurb(cx.k)?,
        };
        let dropped = base0.drop_point::<NoObject>(
            cx.k,
            b.point + bin_vec,
            &domain,
            &DropPointOptions {
                guess_uv: Some(b.uv),
                ..DropPointOptions::default()
            },
        )?;
        if !dropped.success {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the drop of the binormal's step from a singular point onto the \
                          face's surface found no nearest point, though the surface's \
                          natural domain is closed and bounded, so one exists",
                },
            ));
        }
        dropped.result_uv
    } else {
        let uv_dir = drop_vectors_at(cx.k, base0, b.uv, Side::Left, Side::Left, &[bin_vec])?
            .first()
            .copied()
            .ok_or_else(|| invalid("short drop result"))?;
        b.uv + uv_dir
    };
    let pnt = offset_evaluate_point(cx.k, ops, 0, uv)?;
    Ok((pnt, b.tangent))
}

// =====================================================================================
// P4-CHUNK(C1) BEGIN: setup and point collection, SmFilletSolver.cpp:1495-1752
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :1495-1553: `SetExtensionFlags()`, the filleted edge, its curve (B-spline kinds
/// only, `NER`), interval and end-point derivatives, the base surfaces, geometry 0 and
/// its split flag.
fn c1_setup(ops: &mut dyn FilletSolverOps, cx: &mut Cx<'_>) -> Result<CalcState> {
    use crate::topology::edge as topo_edge;

    // Set the extension flags for two ends of fillets
    // extend ends when vertices are not blended and not degenerate
    match &cx.solvers {
        GeometrySolvers::Indexed(_) => {
            ops.set_extension_flags(cx.k, cx.target, &NoExtensionCorners)?;
        }
        GeometrySolvers::Live(context) => context.set_extension_flags(ops, cx.k, cx.target)?,
    }

    // local to-be-filleted edge data
    // GetEdgeuse(0) is dereferenced unchecked upstream
    let eu0 = ops
        .solver()
        .edgeuse(0)?
        .ok_or_else(|| invalid("no edge use 0"))?;
    let edge = eu::edge(cx.target, eu0)?.ok_or_else(|| edge_use_without_edge(eu0))?;
    // SM_CAST_PTR(SmBSplineCurve, pEdge->GetCurve()): NULL for a missing curve or a
    // kind not derived from SmBSplineCurve
    let edge_curve = match topo_edge::curve(cx.target, edge)? {
        Some(c) if bspline_curve_cast(c).is_some() => c.clone(),
        Some(c) => {
            return Err(fail(SolverFailure::EdgeCurveNotBSpline {
                edge,
                kind: c.type_string(),
            }))
        }
        None => {
            return Err(SolidError::blend_at(
                OP,
                BlendFailure::EdgeWithoutCurve,
                crate::error::EntityRef::Edge(edge),
            ))
        }
    };
    let ivl = topo_edge::interval(cx.target, edge)?;

    // evaluate curve end points
    let pv_start = c1_pos_and_tangent(&edge_curve.evaluate(cx.k, ivl.min(), 1, true, false)?)?;
    let pv_end = c1_pos_and_tangent(&edge_curve.evaluate(cx.k, ivl.max(), 1, true, false)?)?;

    // get fillet offset and base surfaces (GetSurface(i) is dereferenced unchecked;
    // an SmOffsetSurface always has its base, so the NER cannot fire)
    let base1 = offset_surface(ops, 0)?.base_surface().clone();
    let base2 = offset_surface(ops, 1)?.base_surface().clone();

    // get fillet geometry pointer and locals (m_vFilletGeoms[0] of an empty array
    // reads out of bounds upstream)
    let geom0 = ops
        .solver()
        .fillet_geoms
        .first()
        .copied()
        .ok_or_else(|| invalid("no fillet geometry"))?;
    let split_original_fillet = cx.fillets.geom(geom0)?.split_flag();

    Ok(CalcState::new(
        edge_curve,
        ivl,
        pv_start,
        pv_end,
        [base1, base2],
        geom0,
        split_original_fillet,
    ))
}

/// The `aPointAndDerivatives[2]` of an `Evaluate(t, 1, ..)` call.
fn c1_pos_and_tangent(pv: &[Vec3]) -> Result<[Vec3; 2]> {
    match pv {
        [p, d, ..] => Ok([*p, *d]),
        _ => Err(invalid("short curve evaluation")),
    }
}

/// The two edge uses in the order their trim curves are tried to sort the trace's points on:
/// upstream's, the first and then the second, but the second one first where it is on its own face
/// and the first one's side is not (not upstream). A side off its own face has its feet in other
/// parameters than its trim curve's, so dropped to that curve they have no order:
/// - rolled onto an edge ([`FilletSolver::rolled_edges`]), in those of the edge's pipe (#41649): they
///   came in one order or the other as the part was turned, and at some of a plate's four corners a
///   round that rolled on its rim was refused;
/// - rolled onto another face ([`side_rolled_off`]), in that face's. On a closed edge that keeps
///   upstream's order, for both its ends are one point.
///
/// Where the second one's side is off its face too (a post's foot round on a ledge's rim and on the
/// round of the post's top, #42616), neither is better and upstream's order stays.
fn c1_sides_to_sort_on(ops: &dyn FilletSolverOps, edge_closed: bool) -> [usize; 2] {
    let onto_edge = [0, 1].map(|side| rolled_onto_edge(ops, side));
    let onto_face = [0, 1].map(|side| side_rolled_off(ops, side));
    let second_on_its_face = !onto_edge[1] && !onto_face[1];
    if second_on_its_face && (onto_edge[0] || (onto_face[0] && !edge_closed)) {
        [1, 0]
    } else {
        [0, 1]
    }
}

/// Whether the side `rail` is rolled onto an edge ([`FilletSolver::rolled_edges`]).
fn rolled_onto_edge(ops: &dyn FilletSolverOps, rail: usize) -> bool {
    ops.solver()
        .rolled_edges
        .get(rail)
        .is_some_and(Option::is_some)
}

/// :1587-1752, one pass of the `lWhichSurf` loop up to the sort: the UV trim curve
/// of `GetEdgeuse(which_surf)` (`GetOrCreateUVTrimCurve`, `SER`); `None` when it is
/// closed on the `first` pass (`continue`), `st.do_sorting = false` when closed on the other; the
/// split parameter (temporary `m_vG1Knots` push/pop); a point per G1 knot
/// (`binormal_guess_point(.., half = true)`, `sm_FindFilletTsectPnt`, split capture);
/// the rail-end points (`SM_FV_MATE` / `SM_FV_RAIL_X_EXTENDED_EDGEUSE` skipped,
/// `SM_OT_SAME` in front, `smos_CleanUpNoise` written back into the vertex use).
///
/// As upstream, an error inside the G1-knot loop returns before the temporary split
/// knot is removed from `m_vG1Knots`.
fn c1_collect_points(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
    which_surf: usize,
    first: bool,
) -> Result<Option<SurfPass>> {
    use crate::blend::fillet_geom::p1::{clean_up_noise, FilletVertexType};
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::math::EFF_ZERO;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::{edge as topo_edge, vertexuse as topo_vu};

    // get edgeuse->UVTrimCurve marking a rail curve and bracketing sector to be filleted
    let eu_filleted_edge = ops
        .solver()
        .edgeuse(which_surf)?
        .ok_or_else(|| fail(SolverFailure::SolverEdgeUseMissing { index: which_surf }))?;
    let uv_curve = get_or_create_uv_trim_curve(cx.k, cx.target, eu_filleted_edge)?;

    // special case: don't sort SmTsectPnts on closed UVTrimCurves
    if uv_curve.is_closed(cx.k, &st.ivl, 0.0)? {
        if first {
            // try the other one.
            return Ok(None);
        }
        // both closed
        st.do_sorting = false;
    }

    // array of all TsectPnts (including potential duplicates):
    // from rail ends, and possibly G1 discontinuity points and split point.
    let mut all: Vec<TsRef> = Vec::new();

    // when asked to split the edge - find and save a split parameter
    let mut split_param = st.ivl.evaluate(0.5);
    let mut found_split_knot = false;
    if st.split_original_fillet {
        let total_g1_knots = ops.solver().g1_knots.len();
        if total_g1_knots > 0 {
            // Pick a middle G1 knot and split it right there
            split_param = ops
                .solver()
                .g1_knots
                .get(total_g1_knots / 2)
                .copied()
                .ok_or_else(|| invalid("G1 knot index out of range"))?;
            found_split_knot = true;
        } else {
            ops.solver_mut().g1_knots.push(split_param);
        }
    }

    // Now, compute 'through points' from all internal G1 knots
    // (the size is re-read every iteration, as upstream's GetSize())
    // SolidCraft (the fork's 6eecf04): the corners of
    // the radius law are through points too, after the G1 knots, so the trace has a point
    // where the fillet turns (a failed one fails the trace, as a G1 knot's does).
    let corner_knots = ops.radius_corner_parameters()?;
    let mut k = 0;
    while k < ops.solver().g1_knots.len() + corner_knots.len() {
        // get position and tangent at G1 knot (status checked, values unused)
        let knot = match ops.solver().g1_knots.get(k) {
            Some(&knot) => knot,
            None => corner_knots
                .get(k - ops.solver().g1_knots.len())
                .copied()
                .ok_or_else(|| invalid("G1 knot index out of range"))?,
        };
        // Not upstream: a knot of the edge's curve outside this trace's interval (the curve
        // runs on past the edge's end) is no point of the edge. At the end of an edge where
        // its faces turn tangent, no cross-section exists there to be found (#35160).
        let inside = (st.ivl.max() - st.ivl.min()).abs() * 1e-9;
        if k < ops.solver().g1_knots.len()
            && !(knot > st.ivl.min() + inside && knot < st.ivl.max() - inside)
        {
            k += 1;
            continue;
        }
        st.edge_curve.evaluate(cx.k, knot, 1, true, false)?;

        // guess point: GetSurface(0) point nearest to the end of the binormal (half
        // the second offset) dropped onto pBaseSrf1; tangent in edgeuse direction
        let (pnt, tangent) = binormal_guess_point(ops, cx, &st.base_surfaces[0], knot, true, None)?;

        // Build a SmTsectPnt for each to-be-filleted curve g1 points.
        let mut new_pnt = TsectPnt::new();
        match find_fillet_tsect_pnt(
            ops,
            cx.k,
            cx.target,
            &st.base_surfaces[0],
            &st.base_surfaces[1],
            pnt,
            tangent,
            &mut new_pnt,
        ) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => {
                return Err(Failure::new(
                    OP,
                    BlendFailure::Solver(SolverFailure::CrossSectionPointFailed { t: knot }),
                )
                .caused_by(e)
                .into_error())
            }
        }
        // add new TsectPnt to sAllTsectPnts array (and sDeletePnts)
        let new_ref = st.store.alloc(new_pnt);
        all.push(new_ref);

        // when splitting original fillet - save the appropriate TsectPnt
        if st.split_original_fillet && (knot - split_param).abs() < EFF_ZERO {
            st.split_tsect_pnt = Some(new_ref);
        }
        k += 1;
    }

    // restore G1Knots if a split param was added
    if st.split_original_fillet && !found_split_knot {
        ops.solver_mut().g1_knots.pop();
    }

    // Not upstream: the ends of each edge use's UV trim curve, which the trace and the sort
    // continue along, for the names of the rail ends' feet on a closed base surface (an
    // edge use without one yet names nothing: it is not made here)
    let mut trim_ends = [None; 2];
    for (s, ends) in trim_ends.iter_mut().enumerate() {
        // a side rolled onto an edge has its feet on the edge's pipe, whose parameters the
        // trim curve is not in: it names nothing there (#41649). One that rides an edge up to a
        // point (#16948) is such a side too
        if rolled_onto_edge(ops, s) {
            continue;
        }
        let trim = if s == which_surf {
            Some(uv_curve.clone())
        } else {
            let eu_s = ops
                .solver()
                .edgeuse(s)?
                .ok_or_else(|| fail(SolverFailure::SolverEdgeUseMissing { index: s }))?;
            eu::uv_trim_curve(cx.target, eu_s)?.0.cloned()
        };
        if let Some(trim) = trim {
            let start = trim.evaluate_point(cx.k, st.ivl.min())?;
            let end = trim.evaluate_point(cx.k, st.ivl.max())?;
            *ends = Some([Point2::new(start.x, start.y), Point2::new(end.x, end.y)]);
        }
    }

    // Not upstream: the rail ends' feet named nearer their edge use's trim end (below), and
    // the rail ends on each base surface whose edge use names one
    let mut renamed: Vec<(TsRef, SrfIndex, Point2)> = Vec::new();
    let mut named_ends = [0_usize; 2];

    // Process rail_ends: rail[i]->edgeuse[jj]->FilletVertexuse->TsectPnt
    let geom0 = st.geom0;
    for which_rail in 0..2 {
        let this_rail = cx.fillets.geom(geom0)?.rail(which_rail).ok_or_else(|| {
            fail(SolverFailure::FilletGeomWithoutRail {
                fillet_geom: geom0,
                side: which_rail,
            })
        })?;
        let fil_edgeuses = topo_edge::edgeuses(cx.fillets.brep(), this_rail, None, None)?;
        if fil_edgeuses.len() != 2 {
            return Err(fail(SolverFailure::RailEdgeUseCount {
                fillet_geom: geom0,
                side: which_rail,
                count: fil_edgeuses.len(),
            }));
        }

        // for both Rail->edgeuses
        for &eu_rail in &fil_edgeuses {
            // from edgeuse get FilletVertexuse and FilletVertex (unchecked casts and
            // dereferences upstream)
            let brep = cx.fillets.brep();
            let vu = eu::vertexuse(brep, eu_rail)?
                .ok_or_else(|| invalid("rail edge use without vertex use"))?;
            let v = topo_vu::vertex(brep, vu)?
                .ok_or_else(|| invalid("rail vertex use without vertex"))?;
            let orientation = eu::orientation(brep, eu_rail)?;

            // skip: mates just tag along with their mates, same param value.
            let vertex_type = cx.fillets.fillet_vertex(v)?.fillet_vertex_type();
            if vertex_type == FilletVertexType::Mate
                || vertex_type == FilletVertexType::RailXExtendedEdgeuse
            {
                continue;
            }

            // fetch TsectPnt from SmFilletVertexuse (already computed)
            let r = TsRef::Vertexuse(vu);
            if orientation == OrientType::Same {
                all.insert(0, r);
            } else {
                // SM_OT_OPPOSITE
                all.push(r);
            }

            // for both components convert numbers like 1.1200000000007 to 1.12
            let tsect = st.store.get_mut(cx.fillets, r)?;
            for srf in [SrfIndex::First, SrfIndex::Second] {
                let uv = tsect.uv_pos_mut(srf);
                uv.x = clean_up_noise(uv.x);
                uv.y = clean_up_noise(uv.y);
            }

            // Not upstream: a closed base surface names the rail end's foot once per
            // period, and a corner solves it with the name its own solve lands on (a mitre's
            // crossing just past a sphere's seam is named at the seam's other side, a period
            // away from the edge use). The trace runs along the edge use's parameters, and the
            // sort drops each point onto its trim curve, so the foot's name nearest the trim
            // curve's end at the rail's end (its start for a rail edge use of the same
            // orientation, its end for the opposite one, as the points are put in front or
            // behind above) is noted, and taken below where the feet need it.
            let at = usize::from(orientation != OrientType::Same);
            for ((srf, count), (base, ends)) in [SrfIndex::First, SrfIndex::Second]
                .into_iter()
                .zip(named_ends.iter_mut())
                .zip(st.base_surfaces.iter().zip(trim_ends))
            {
                let Some(near) = ends.and_then(|ends| ends.get(at).copied()) else {
                    continue;
                };
                *count += 1;
                let uv = st.store.get(cx.fillets, r)?.uv_pos(srf);
                let named = rail_end_named_by_trim_end(cx.k, base, uv, near)?;
                if named != uv {
                    renamed.push((r, srf, named));
                }
            }
        }
    }

    // Not upstream: the noted names are taken on a base surface only where some of its rail
    // ends' feet lie across its seam from their edge use and some do not: the ball's contact
    // crosses the seam between the rail's ends, and the trace must reach both on one side.
    // Where every one lies across it (a round rolled over a cylinder's seam all along its
    // edge) the contact runs on the seam's far side throughout, its names there are
    // continuous already, and the trace runs on them; a name a period away would lie outside
    // the surface's natural domain, where its definition evaluates as an extension, not as
    // the closed surface (0.007 off on a cylinder of radius 30 at 0.008 past its seam), and
    // the round's exact surface through such feet is off its class.
    // Not upstream (tangency-labs/solidcraft#21940): nor on a base whose seam the blend's rails
    // never cross (`RailEndNames::InDomain`: a closed edge's Join whose side seam on that base
    // ends inside the band). Its two rail ends lie at one vertex whose trim curve names it a
    // period apart, so one end's foot lies across from its trim curve and the other does not,
    // yet the contact never crosses the seam: the name a period away lay outside the domain,
    // and the trace ran on the surface's extension (0.29972 instead of 0.3 from the ball's
    // centre).
    let clear_of_seam = match ops.solver().rail_end_names {
        crate::blend::fillet_solver::p1::RailEndNames::InDomain { rail } => Some(rail),
        crate::blend::fillet_solver::p1::RailEndNames::TrimCurveSide => None,
    };
    for (rail, (srf, count)) in [SrfIndex::First, SrfIndex::Second]
        .into_iter()
        .zip(named_ends)
        .enumerate()
    {
        if clear_of_seam == Some(rail) {
            continue;
        }
        let on_srf = || renamed.iter().filter(move |(_, s, _)| *s == srf);
        if on_srf().count() == count {
            continue;
        }
        for &(r, _, named) in on_srf() {
            *st.store.get_mut(cx.fillets, r)?.uv_pos_mut(srf) = named;
        }
    }

    Ok(Some(SurfPass { uv_curve, all }))
}

/// Not upstream: the name of the rail end's foot `uv` on the closed base surface `base`
/// nearest `near`, its edge use's trim curve at the rail's end ([`super::p1::period_name_nearest`]),
/// taken only where it lies nearer `near` than `uv` does: a foot already named on the trim
/// curve's side keeps its name. On a closed edge, whose trim curve's ends name one point a
/// period apart, each end's foot can be named at the other end's name (a round on a
/// cylinder's rim: the feet at 0 and 2 pi r named 2 pi r and 0); both are then across, and
/// [`c1_collect_points`] keeps both names. On a surface that does not close, `uv` itself.
///
/// # Errors
///
/// Those of [`super::p1::period_name_nearest`].
fn rail_end_named_by_trim_end(
    k: &Kernel,
    base: &Surface,
    uv: Point2,
    near: Point2,
) -> Result<Point2> {
    let named = super::p1::period_name_nearest(k, base, uv, near)?;
    Ok(if named.distance(near) < uv.distance(near) {
        named
    } else {
        uv
    })
}

#[cfg(test)]
mod tests_c1 {
    use super::*;
    use crate::blend::fillet_custom_solver::SurfaceId;
    use crate::blend::fillet_geom::p1::{
        FilletGeom, FilletVertex, FilletVertexType, FilletVertexuse,
    };
    use crate::blend::fillet_solver::p1::OffsetSurfaceSlot;
    use crate::curve::line::Line;
    use crate::geom::vector2d::Vec2;
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::{Edgeuse, Vertexuse};

    /// A solver whose `SetExtensionFlags` is a no-op (the base one needs the
    /// executive).
    struct C1Ops(FilletSolver);

    impl FilletSolverOps for C1Ops {
        fn solver(&self) -> &FilletSolver {
            &self.0
        }
        fn solver_mut(&mut self) -> &mut FilletSolver {
            &mut self.0
        }
        fn set_extension_flags(
            &mut self,
            _k: &Kernel,
            _b: &Brep,
            _corners: &dyn crate::blend::fillet_solver::p1::ExtensionCorners,
        ) -> Result<()> {
            Ok(())
        }
    }

    fn plane(z: f64) -> Surface {
        Surface::from(crate::surface::plane::Plane::new(
            Point3::new(0.0, 0.0, z),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn line_curve(a: [f64; 3], b: [f64; 3], dim: u64) -> Curve {
        Curve::from(Line::from_points(
            Point3::new(a[0], a[1], a[2]),
            Point3::new(b[0], b[1], b[2]),
            dim,
        ))
    }

    /// Target B-rep: one edge (curve `curve`, interval [0,1]) with two edge uses,
    /// each with an open line as UV trim curve.
    fn target(curve: Option<Curve>) -> (Brep, [EdgeuseId; 2]) {
        let mut b = Brep::new();
        let v0 = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let v1 = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let e = b.add_edge(v0, v1).unwrap();
        b.edge_mut(e).unwrap().curve = curve;
        b.edge_mut(e).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
        let mut eus = Vec::new();
        for o in [OrientType::Same, OrientType::Opposite] {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    orientation: o,
                    uv_trim_curve: Some(line_curve([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2)),
                    ..Edgeuse::default()
                })
                .unwrap();
            eus.push(eu);
        }
        b.edge_mut(e).unwrap().edgeuses.clone_from(&eus);
        (b, [eus[0], eus[1]])
    }

    /// Pseudo B-rep with geometry 0 whose two rails each have two edge uses, the
    /// vertex types and orientations given per rail edge use, and rail-end points with
    /// noisy UVs (`base + 1e-13`).
    fn fillets(
        k: &Kernel,
        spec: [[(FilletVertexType, OrientType, f64); 2]; 2],
    ) -> (FilletBrep, FilletGeomId, Vec<VertexuseId>) {
        let mut f = FilletBrep::new();
        let mut geom = FilletGeom::new(k, None, FilletGeomType::Default).unwrap();
        let mut vus = Vec::new();
        for (rail_index, rail_spec) in spec.iter().enumerate() {
            let va = f.brep_mut().add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
            let vb = f.brep_mut().add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
            let rail = f.new_fillet_edge(va, vb, None).unwrap();
            let mut eus = Vec::new();
            for (j, (vtype, orient, base)) in rail_spec.iter().enumerate() {
                let v = if j == 0 { va } else { vb };
                let vu = f
                    .brep_mut()
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(v),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                let eu = f
                    .brep_mut()
                    .add_edgeuse_record(Edgeuse {
                        edge: Some(rail),
                        orientation: *orient,
                        vertexuse: Some(vu),
                        ..Edgeuse::default()
                    })
                    .unwrap();
                eus.push(eu);
                let mut fv = FilletVertex::new(k, None);
                fv.set_fillet_vertex_type(*vtype);
                f.insert_fillet_vertex(v, fv);
                let mut fvu = FilletVertexuse::new();
                *fvu.tsect_pnt_mut().uv_pos_mut(SrfIndex::First) =
                    Point2::new(base + 1.0e-13, base + 0.25);
                *fvu.tsect_pnt_mut().uv_pos_mut(SrfIndex::Second) =
                    Point2::new(base + 0.5 - 1.0e-13, 0.123_456_789);
                f.insert_fillet_vertexuse(vu, fvu);
                vus.push(vu);
            }
            f.brep_mut().edge_mut(rail).unwrap().edgeuses = eus;
            geom.set_rail(rail_index, Some(rail));
        }
        let g = f.add_geom(geom);
        (f, g, vus)
    }

    fn solver(k: &Kernel, eus: [EdgeuseId; 2]) -> C1Ops {
        let mut s = FilletSolver::new(1.0e-5, 0.01, 0.01);
        s.edgeuses = [Some(eus[0]), Some(eus[1])];
        for (i, z) in [(0usize, 0.0), (1, 1.0)] {
            let surface =
                OffsetSurface::new(k, 0.5, plane(z), SurfaceId::Free(i as u32), 0).unwrap();
            s.set_surface(
                i,
                Some(OffsetSurfaceSlot {
                    key: i as u64,
                    surface,
                }),
            )
            .unwrap();
        }
        s.fillet_geoms.push(FilletGeomId(0));
        C1Ops(s)
    }

    const ROWS: [[(FilletVertexType, OrientType, f64); 2]; 2] = [
        [
            (FilletVertexType::Unknown, OrientType::Same, 1.0),
            (FilletVertexType::Mate, OrientType::Opposite, 2.0),
        ],
        [
            (
                FilletVertexType::RailXExtendedEdgeuse,
                OrientType::Same,
                3.0,
            ),
            (FilletVertexType::Unknown, OrientType::Opposite, 4.0),
        ],
    ];

    #[test]
    fn setup_reads_edge_surfaces_and_geometry() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, g, _) = fillets(&k, ROWS);
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let st = c1_setup(&mut ops, &mut cx).unwrap();
        assert_eq!(st.ivl.min(), 0.0);
        assert_eq!(st.ivl.max(), 1.0);
        assert_eq!(st.pv_start[0], Point3::new(0.0, 0.0, 0.0));
        assert_eq!(st.pv_end[0], Point3::new(2.0, 0.0, 0.0));
        assert_eq!(st.geom0, g);
        assert!(!st.split_original_fillet);
        assert!(st.do_sorting);
        assert!(st.tsect_pnts.is_empty());
    }

    #[test]
    fn setup_statuses() {
        let k = Kernel::default();
        let (mut fb, _g, _) = fillets(&k, ROWS);

        // no edge curve: at the edge, SM_ERR_NULL_POINTER
        let (mut tb, eus) = target(None);
        let curveless_edge = tb.edgeuse(eus[0]).unwrap().edge.unwrap();
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let e = c1_setup(&mut ops, &mut cx).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::EdgeWithoutCurve),
            "{e:?}"
        );
        assert_eq!(
            e.entity(),
            Some(crate::error::EntityRef::Edge(curveless_edge))
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));

        // an edge use of the caller's body without an edge: at the edge use,
        // SM_ERR_NULL_POINTER
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        tb.edgeuse_mut(eus[0]).unwrap().edge = None;
        let (mut edgeless_fb, _, _) = fillets(&k, ROWS);
        let mut edgeless_ops = solver(&k, eus);
        let mut edgeless_cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut edgeless_fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let e = c1_setup(&mut edgeless_ops, &mut edgeless_cx).unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::EdgeUseWithoutEdge),
            "{e:?}"
        );
        assert_eq!(e.entity(), Some(crate::error::EntityRef::Edgeuse(eus[0])));
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));

        // an edge curve not of a B-spline class (a Hermite curve): SM_ERR_NULL_POINTER
        let (mut tb, eus) = target(Some(Curve::from(
            crate::curve::hermite_curve::HermiteCurve::new(
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Point3::new(2.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                3,
            ),
        )));
        let (mut hermite_fb, _, _) = fillets(&k, ROWS);
        let mut hermite_ops = solver(&k, eus);
        let mut hermite_cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut hermite_fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let e = c1_setup(&mut hermite_ops, &mut hermite_cx).unwrap_err();
        assert!(
            matches!(
                e.blend_failure(),
                Some(BlendFailure::Solver(SolverFailure::EdgeCurveNotBSpline {
                    kind,
                    ..
                })) if *kind == "SmHermiteCurve_TYPE"
            ),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));

        // no edge use 0: an upstream NULL dereference
        ops.0.edgeuses = [None, None];
        let e = c1_setup(&mut ops, &mut cx).unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }));

        // the base SetExtensionFlags fails first (no vertex uses, no executive)
        let mut base = solver(&k, eus).0;
        assert!(c1_setup(&mut base, &mut cx).is_err());
    }

    #[test]
    fn rail_ends_skip_mates_order_by_orientation_and_clean_noise() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, _g, vus) = fillets(&k, ROWS);
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        let pass = c1_collect_points(&mut ops, &mut cx, &mut st, 0, true)
            .unwrap()
            .unwrap();
        // rail 0: VU0 (SAME, front); VU1 mate skipped; rail 1: VU2 extended skipped,
        // VU3 (OPPOSITE, back)
        let order: Vec<TsRef> = vec![TsRef::Vertexuse(vus[0]), TsRef::Vertexuse(vus[3])];
        assert_eq!(pass.all, order);
        assert!(st.store.local.is_empty());
        assert!(st.do_sorting);
        // CleanUpNoise written into the vertex uses that were collected
        let p0 = cx.fillets.fillet_vertexuse(vus[0]).unwrap().tsect_pnt();
        assert_eq!(p0.uv_pos(SrfIndex::First), Point2::new(1.0, 1.25));
        assert_eq!(p0.uv_pos(SrfIndex::Second), Point2::new(1.5, 0.123_456_789));
        let p3 = cx.fillets.fillet_vertexuse(vus[3]).unwrap().tsect_pnt();
        assert_eq!(p3.uv_pos(SrfIndex::First), Point2::new(4.0, 4.25));
        // skipped ones untouched
        let p1 = cx.fillets.fillet_vertexuse(vus[1]).unwrap().tsect_pnt();
        assert_eq!(p1.uv_pos(SrfIndex::First).x, 2.0 + 1.0e-13);
    }

    #[test]
    fn same_orientation_inserts_in_front() {
        let k = Kernel::default();
        let rows = [
            [
                (FilletVertexType::Unknown, OrientType::Opposite, 1.0),
                (FilletVertexType::Unknown, OrientType::Same, 2.0),
            ],
            [
                (FilletVertexType::Unknown, OrientType::Same, 3.0),
                (FilletVertexType::Unknown, OrientType::Unknown, 4.0),
            ],
        ];
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, _g, vus) = fillets(&k, rows);
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        let pass = c1_collect_points(&mut ops, &mut cx, &mut st, 1, false)
            .unwrap()
            .unwrap();
        let v = |i: usize| TsRef::Vertexuse(vus[i]);
        assert_eq!(pass.all, vec![v(2), v(1), v(0), v(3)]);
    }

    #[test]
    fn rail_with_wrong_edgeuse_count_is_sm_err() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, g, _) = fillets(&k, ROWS);
        let rail = fb.geom(g).unwrap().rail(1).unwrap();
        fb.brep_mut().edge_mut(rail).unwrap().edgeuses.pop();
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        let e = c1_collect_points(&mut ops, &mut cx, &mut st, 0, true).unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::RailEdgeUseCount {
                fillet_geom: g,
                side: 1,
                count: 1
            })
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// A caller-built fillet geometry reaches the rail checks through the public
    /// `calc_fillet_geom`: a rail with one edge use, or no rail, is the caller's input
    /// (`ErrorKind::InvalidInput`), not a kernel defect.
    #[test]
    fn caller_rail_faults_through_calc_fillet_geom_are_invalid_input() {
        let k = Kernel::default();

        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, g, _) = fillets(&k, ROWS);
        let rail = fb.geom(g).unwrap().rail(1).unwrap();
        fb.brep_mut().edge_mut(rail).unwrap().edgeuses.pop();
        let mut ops = solver(&k, eus);
        let e = FilletSolver::calc_fillet_geom(&mut ops, &k, &mut tb, &mut fb, &[]).unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::RailEdgeUseCount {
                fillet_geom: g,
                side: 1,
                count: 1
            })
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));

        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, g, _) = fillets(&k, ROWS);
        fb.geom_mut(g).unwrap().set_rail(1, None);
        let mut ops = solver(&k, eus);
        let e = FilletSolver::calc_fillet_geom(&mut ops, &k, &mut tb, &mut fb, &[]).unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::FilletGeomWithoutRail {
                fillet_geom: g,
                side: 1
            })
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    #[test]
    fn g1_knot_point_error_leaves_the_split_knot() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        let (mut fb, g, _) = fillets(&k, ROWS);
        fb.geom_mut(g).unwrap().need_split = true;
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        assert!(st.split_original_fillet);
        // split without G1 knots: sIvl.Evaluate(0.5) is pushed, then the knot loop's
        // EvaluateBinormal fails (the edge use is in no loop: SM_ERR_INVALID_INPUT) and
        // returns before RemoveLast
        let e = c1_collect_points(&mut ops, &mut cx, &mut st, 0, true).unwrap_err();
        assert_eq!(e.operation(), "topology::edgeuse::p3");
        assert_eq!(
            e.upstream_status(),
            Some(crate::error::SM_ERR_INVALID_INPUT)
        );
        assert_eq!(e.entity(), None);
        assert_eq!(ops.0.g1_knots, vec![0.5]);
        assert_eq!(st.split_tsect_pnt, None);
    }

    /// #35160: a G1 knot of the edge's curve at or past an end of the trace's interval (the
    /// curve runs on past the edge's end) is no through point: no cross-section is sought
    /// there, so the collection ends as with no knot. A knot inside is sought (and fails
    /// here, its edge use in no loop).
    #[test]
    fn a_g1_knot_outside_the_trace_interval_is_no_through_point() {
        let k = Kernel::default();
        let run = |knot: Option<f64>| {
            let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
            let (mut fb, _, _) = fillets(&k, ROWS);
            let mut ops = solver(&k, eus);
            let mut cx = Cx {
                k: &k,
                target: &mut tb,
                fillets: &mut fb,
                solvers: GeometrySolvers::Indexed(&[]),
                error_info: None,
            };
            let mut st = c1_setup(&mut ops, &mut cx).unwrap();
            let (low, high) = (st.ivl.min(), st.ivl.max());
            if let Some(knot) = knot {
                ops.0.g1_knots = vec![low + knot * (high - low)];
            }
            c1_collect_points(&mut ops, &mut cx, &mut st, 0, true).err()
        };
        let none = run(None);
        let inside = run(Some(0.5)).unwrap();
        assert_eq!(inside.operation(), "topology::edgeuse::p3");
        assert_ne!(none.as_ref(), Some(&inside));
        for knot in [0.0, 1.0, -0.5, 1.5] {
            assert_eq!(run(Some(knot)), none, "knot at {knot} of the interval");
        }
    }

    /// A closed degree-1 B-spline triangle over [0,1] in the UV plane.
    fn closed_uv_curve() -> Curve {
        use crate::nurbs::math::CPoint;
        let pw = [
            CPoint::new(0.0, 0.0, 0.0, 1.0),
            CPoint::new(1.0, 0.0, 0.0, 1.0),
            CPoint::new(1.0, 1.0, 0.0, 1.0),
            CPoint::new(0.0, 0.0, 0.0, 1.0),
        ];
        let u = [0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0];
        Curve::from(BSplineCurve::from_data(2, 3, 5, 1, &pw, &u).unwrap())
    }

    #[test]
    fn closed_trim_curves() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        for eu in eus {
            tb.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(closed_uv_curve());
        }
        let (mut fb, _g, vus) = fillets(&k, ROWS);
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        // pass 0 closed: continue (nothing collected, nothing cleaned)
        assert!(c1_collect_points(&mut ops, &mut cx, &mut st, 0, true)
            .unwrap()
            .is_none());
        assert!(st.do_sorting);
        let p0 = cx.fillets.fillet_vertexuse(vus[0]).unwrap().tsect_pnt();
        assert_eq!(p0.uv_pos(SrfIndex::First).x, 1.0 + 1.0e-13);
        // pass 1 closed: no sorting, collection goes on
        let pass = c1_collect_points(&mut ops, &mut cx, &mut st, 1, false)
            .unwrap()
            .unwrap();
        assert!(!st.do_sorting);
        assert_eq!(pass.all.len(), 2);
    }

    #[test]
    fn missing_trim_curve_creation_status_is_returned() {
        let k = Kernel::default();
        let (mut tb, eus) = target(Some(line_curve([0.0, 0.0, 0.0], [2.0, 0.0, 0.0], 3)));
        for eu in eus {
            tb.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
        }
        let (mut fb, _g, _) = fillets(&k, ROWS);
        let mut ops = solver(&k, eus);
        let mut cx = Cx {
            k: &k,
            target: &mut tb,
            fillets: &mut fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = c1_setup(&mut ops, &mut cx).unwrap();
        // GetOrCreateUVTrimCurve builds the missing curve; CreateUVTrimCurve's failing
        // status (here NER) is SER'd
        let e = c1_collect_points(&mut ops, &mut cx, &mut st, 0, true).unwrap_err();
        assert_eq!(e.operation(), "topology::edgeuse::p3");
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        assert_eq!(e.entity(), None);
    }
}

// P4-CHUNK(C1) END

// =====================================================================================
// P4-CHUNK(C2) BEGIN: sorting and end cleanup, SmFilletSolver.cpp:1754-1920
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :1754-1858: `dScale`; for each of `pass.all` (the `-SM_BIG_DOUBLE` UV skip kept),
/// `GlobalPointSolve` on `pass.uv_curve` (exactly one solution, else `SM_ERR`), the
/// boundary adjustment along the tangent line, and the deduplicating insertion sort
/// into `st.tsect_pnts` that marks each inserted point's `curve_parameter` with
/// `-SM_BIG_DOUBLE` (written back through its handle).
fn c2_sort_points(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
    which_surf: usize,
    pass: &SurfPass,
) -> Result<()> {
    use crate::curve::curve::p1::GlobalPointSolveOptions;
    use crate::geom::geom_utility::p1::line_closest_point;
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::math::{BIG_DOUBLE, EFF_ZERO};
    crate::profile::profile_scope!(cx.k, "blend::solver::sort_points");

    // UVPos(lWhichSurf) (upstream indexes past the pair for other values)
    let srf = c2_srf_index(which_surf)?;
    let approx_tol_3d = ops.solver().approx_tol_3d;

    // Not upstream: where both sides rolled onto other faces, no trim curve is in the parameters
    // of the feet ([`side_rolled_off`]), and the ball's centre is dropped to the edge itself, as
    // the recalculation's 3D test does. A closed edge keeps the trim curve: both its ends are one
    // point of the edge
    let on_edge = side_rolled_off(ops, which_surf)
        && side_rolled_off(ops, 1 - which_surf.min(1))
        && !st.edge_curve.is_closed(cx.k, &st.ivl, 0.0)?;

    let d_scale = st.ivl.min().abs() + st.ivl.max().abs() + 1.0;
    // sProjParams
    let mut proj_params: Vec<f64> = Vec::new();
    for &r in &pass.all {
        let tsect = st.store.get(cx.fillets, r)?;
        let uv = tsect.uv_pos(srf);

        // skip points set to -SM_BIG_DOUBLE (upstream's comment says the sort marks
        // them so, but the mark goes to m_dCurveParameter: kept as written)
        if uv.x == -BIG_DOUBLE || uv.y == -BIG_DOUBLE {
            continue;
        }

        let (curve, uv_pnt) = if on_edge {
            let first = tsect.uv_pos(SrfIndex::First);
            ops.setup_offset_values(tsect, None)?;
            (&st.edge_curve, c2_offset_point(cx.k, ops, first)?)
        } else {
            // SmPoint3d sUVPnt(sUV): z = 0
            (&pass.uv_curve, Point3::new(uv.x, uv.y, 0.0))
        };

        // drop the UV point to pUVCurveFilletedEdge: dT = the drop parameter
        let solutions = curve.global_point_solve::<NoObject>(
            cx.k,
            &st.ivl,
            SolverOperation::Minimize,
            uv_pnt,
            approx_tol_3d,
            SolutionRequested::Single,
            &GlobalPointSolveOptions::default(),
        )?;
        let [solution] = solutions.as_slice() else {
            return Err(fail(SolverFailure::NoSingleCurveFoot {
                count: solutions.len(),
            }));
        };
        let mut t = solution.start.param(0)?;

        // a drop to the edge's end point may lie beyond it (the edge needs extending):
        // drop to the tangent extension line instead
        if st.ivl.is_value_on_boundary(t, EFF_ZERO).0 {
            let pv = curve.evaluate(cx.k, t, 1, true, false)?;
            let p0 = *pv
                .first()
                .ok_or_else(|| invalid("short curve evaluation"))?;
            let p1 = *pv.get(1).ok_or_else(|| invalid("short curve evaluation"))?;
            let adjustment = line_closest_point(p0, p1, uv_pnt);
            t += adjustment;
        }

        // sort by dT values - don't insert points already present
        if let Some(index) = c2_insert_index(&proj_params, t, d_scale) {
            // sTsectPnts and sProjParams grow together from empty
            if index > st.tsect_pnts.len() {
                return Err(invalid("sorted intersection point index out of range"));
            }
            proj_params.insert(index, t);
            st.store.get_mut(cx.fillets, r)?.curve_parameter = -BIG_DOUBLE;
            st.tsect_pnts.insert(index, r);
        }
    }
    Ok(())
}

/// Not upstream: whether side `which` of the round rolled onto another face than its edge's own
/// ([`FilletSolver::rolled_faces`]). Its feet are then in the other face's parameters, and the
/// trim curve of its edge use in the own face's, so the feet have no order along that curve.
fn side_rolled_off(ops: &dyn FilletSolverOps, which: usize) -> bool {
    ops.solver()
        .rolled_faces
        .get(which)
        .is_some_and(Option::is_some)
}

/// `lWhichSurf` as a `UVPos` index.
fn c2_srf_index(which_surf: usize) -> Result<crate::intersect::surface_intersector::p1::SrfIndex> {
    use crate::intersect::surface_intersector::p1::SrfIndex;
    match which_surf {
        0 => Ok(SrfIndex::First),
        1 => Ok(SrfIndex::Second),
        _ => Err(invalid("surface index past the pair")),
    }
}

/// The `kk` loop of :1830-1843: `None` when `t` is within `SM_EFF_ZERO_SQRT*dScale`
/// of a parameter already present (the scan stops at the first entry that is either
/// that close or greater than `t`), else the insert index.
fn c2_insert_index(proj_params: &[f64], t: f64, d_scale: f64) -> Option<usize> {
    use crate::math::EFF_ZERO_SQRT;
    let mut index_of_insert = proj_params.len();
    for (kk, &p) in proj_params.iter().enumerate() {
        if (t - p).abs() < EFF_ZERO_SQRT * d_scale {
            return None;
        } else if t < p {
            index_of_insert = kk;
            break;
        }
    }
    Some(index_of_insert)
}

/// `pOffsetSrf1->EvaluatePoint(uv, sPnt)`: a failed evaluation is returned, as the fork
/// does (WR-661; upstream ignores it and reads the fresh `SmPoint3d` at `SM_UNDEF_DOUBLE`). A missing `GetSurface(0)` (a `NULL` dereference
/// upstream, ruled out by setup) is `invalid`, not ignored.
fn c2_offset_point(k: &Kernel, ops: &mut dyn FilletSolverOps, uv: Point2) -> Result<Point3> {
    let surface = offset_surface_mut(ops, 0)?;
    // fork 66b02de passes this on (SER)
    surface.surface.evaluate_point_extending(k, uv)
}

/// From smlib#82 (the fork's cc0e23f, 47b5471; WR-697): a rail
/// ends where its corner's event needs it, so at an end whose corner does not blend (the
/// trace is extended there: `m_bExtendBefore` at the edge's start, `m_bExtendAfter` at
/// its end, set from the corners by `SetExtensionFlags`) the trace runs to the edge's own
/// end first: where the ball's centre of its first or last point drops onto the edge
/// short of that end (a corner whose rails cross before the edge's vertex, the Mixed
/// one), the edge's section there is a through point (made as the G1 knots' are, solved
/// over the trace's extended domains), and the extension runs on past it.
///
/// Not the fork's (#2500): a rail end on an End's plane (an extended-edge-use end) gives
/// the trace no point, as upstream, since it is found on the surface once that is made.
/// A blend both of whose ends are such Ends, with no G1 knot between (a chamfer of a rim
/// running from one smooth vertex to another), so has no point at all: its trace starts
/// from the edge's sections at those ends on the faces themselves (a section solved on the
/// faces' extensions, past a tangent edge the ball has rolled over, is no point of the
/// round), an end without one skipped.
fn c2_trace_to_edge_ends(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<()> {
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::topology::edge as topo_edge;

    let eu0 = ops
        .solver()
        .edgeuse(0)?
        .ok_or_else(|| invalid("no edge use 0"))?;
    let edge = eu::edge(cx.target, eu0)?.ok_or_else(|| edge_use_without_edge(eu0))?;
    if !st.do_sorting
        || topo_edge::start_vertex(cx.target, edge)? == topo_edge::end_vertex(cx.target, edge)?
    {
        return Ok(());
    }
    let extended = [ops.solver().extend_before, ops.solver().extend_after];
    if st.tsect_pnts.is_empty() {
        // no point to run on from: the trace starts from the edge's end sections
        for (end, _) in extended.iter().enumerate().filter(|(_, &e)| e) {
            if let Some(r) = c2_edge_end_section(ops, cx, st, end, false)? {
                st.tsect_pnts.push(r);
            }
        }
        return Ok(());
    }
    let tol = ops.solver().this_approx_tol_3d();
    for (end, _) in extended.iter().enumerate().filter(|(_, &e)| e) {
        // the trace's point nearest that end: its ball's centre dropped to the edge
        let near = if end == 0 {
            st.tsect_pnts.first()
        } else {
            st.tsect_pnts.last()
        }
        .copied()
        .ok_or_else(|| invalid("no trace point"))?;
        let near_pnt = st.store.get(cx.fillets, near)?.clone();
        ops.setup_offset_values(&near_pnt, None)?;
        let centre = offset_evaluate_point(cx.k, ops, 0, near_pnt.uv_pos(SrfIndex::First))?;
        let sols = st.edge_curve.global_point_solve::<NoObject>(
            cx.k,
            &st.ivl,
            SolverOperation::Minimize,
            centre,
            tol,
            SolutionRequested::Single,
            &crate::curve::curve::p1::GlobalPointSolveOptions::default(),
        )?;
        let sol = sols
            .get(0)
            .ok_or_else(|| fail(SolverFailure::NoSingleCurveFoot { count: 0 }))?;
        let end_param = if end == 0 { st.ivl.min() } else { st.ivl.max() };
        let at = st.edge_curve.evaluate_point(cx.k, sol.start.param(0)?)?;
        let end_pnt = st.edge_curve.evaluate_point(cx.k, end_param)?;
        if at.distance(end_pnt) <= tol {
            continue;
        }
        if let Some(r) = c2_edge_end_section(ops, cx, st, end, true)? {
            if end == 0 {
                st.tsect_pnts.insert(0, r);
            } else {
                st.tsect_pnts.push(r);
            }
        }
    }
    Ok(())
}

/// The edge's section at its start (`end` 0) or end (1), as the G1 knots' through points
/// are made: `on_extended`, solved over the trace's extended domains for a trace run on to
/// the edge's end ([`c2_trace_to_edge_ends`]), `None` where it is not found at an End at a
/// smooth vertex past a tangent edge of a face of the edge ([`c2_end_past_tangent_edge`]);
/// else on the faces' own surfaces, a seed of a trace with no point, `None` where it is not
/// found there.
///
/// # Errors
///
/// Those of the guess, the domains and the section's solve elsewhere.
fn c2_edge_end_section(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
    end: usize,
    on_extended: bool,
) -> Result<Option<TsRef>> {
    use crate::math::BIG_DOUBLE;

    let end_param = if end == 0 { st.ivl.min() } else { st.ivl.max() };
    let base0 = st.base_surfaces[0].clone();
    // solved where the trace itself runs (its base surfaces' extended domains), or on the
    // faces' own surfaces
    let mut domain1 = st.base_surfaces[0].natural_uv_domain_if_built();
    let mut domain2 = st.base_surfaces[1].natural_uv_domain_if_built();
    if on_extended {
        ops.solver()
            .setup_offset_extension(cx.k, &st.base_surfaces[0], &mut domain1)?;
        ops.solver()
            .setup_offset_extension(cx.k, &st.base_surfaces[1], &mut domain2)?;
    }
    // at a pole the guess is dropped where the section is solved (#7859: the section square to
    // an edge ending at a pole holds the meridian a quarter turn round, past a narrow face)
    let within = on_extended.then_some(&domain1);
    let (pnt, tangent) = binormal_guess_point(ops, cx, &base0, end_param, true, within)?;
    // The section at the edge's end is in the plane through that end, square to the edge. The
    // guess is a first-order step in the face's parameters: on a twisted patch (a loft's side,
    // its rows fanning out) it lands far along the edge, and a plane through it is another
    // section altogether.
    let on_edge = st.edge_curve.evaluate_point(cx.k, end_param)?;
    let pnt = pnt - tangent * ((pnt - on_edge).dot(tangent) / tangent.length_squared());
    let mut end_tsect = TsectPnt::new();
    // Not upstream (tangency-labs/solidcraft#44976): a ball on two edges at once. The guess
    // above is taken on the first rail's side alone (its face's parameters, read on its edge's
    // pipe), so the section was found or not by which of the two edges came first: legs of
    // 9.999 and 9.86 built, 9.86 and 9.999 had no trace point. Both pipes are seeded as the
    // sections of the edge are (`ball_regular::seed_guesses`): each towards the centre of the
    // ball before it rolled, one rule for both rails.
    //
    // An ordinary error of that seed's guesses or of its solve is no section at this end, as
    // one of the solve below is ([`seed_section_error`]): the trace starts from the other end.
    if !on_extended {
        let found = match two_edge_end_section(
            ops,
            cx,
            st,
            on_edge,
            tangent,
            [&domain1, &domain2],
            &mut end_tsect,
        ) {
            Ok(found) => found,
            Err(e) => return seed_section_error(e),
        };
        match found {
            Some(true) => {
                end_tsect.curve_parameter = -BIG_DOUBLE;
                return Ok(Some(st.store.alloc(end_tsect)));
            }
            Some(false) => return Ok(None),
            // not a ball on two edges: the guess above
            None => {}
        }
    }
    match super::p3::find_fillet_tsect_pnt_in(
        ops,
        cx.k,
        Some(&mut *cx.target),
        &st.base_surfaces[0],
        &st.base_surfaces[1],
        pnt,
        tangent,
        &mut end_tsect,
        on_extended.then_some(&domain1),
        on_extended.then_some(&domain2),
    ) {
        Ok(()) => {}
        // A seed of a trace with no point is a section on the faces themselves: where the
        // edge's end has none there (the ball has left a face before it), the trace starts
        // from the other end's and is extended to it
        Err(e) if !on_extended => return seed_section_error(e),
        // Not the fork's (#2406): at an End at a smooth vertex past a tangent edge of
        // a face of the edge the ball may have left that face before the edge's end,
        // its section there not on these faces: the trace goes on without it, out to
        // its extended domains, and the rails' rollover traces it again on the face
        // beyond (the End's rail ends then found on its plane)
        Err(e)
            if !e.is_unported_or_cancelled()
                && c2_end_past_tangent_edge(ops, cx, st, end == 1)? =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    }
    end_tsect.curve_parameter = -BIG_DOUBLE;
    Ok(Some(st.store.alloc(end_tsect)))
}

/// What an error of the section at an edge's end means for a seed of a trace with no point
/// ([`c2_edge_end_section`] on the faces' own surfaces): `Ok(None)`, no section at this end,
/// for an ordinary error, so that the other end is still tried; the error itself where it is
/// one every fallback passes on ([`SolidError::is_unported_or_cancelled`]: an unported step,
/// a cancellation, a spent budget).
///
/// # Errors
///
/// `error`, where it is unported or cancelled.
fn seed_section_error<T>(error: SolidError) -> Result<Option<T>> {
    if error.is_unported_or_cancelled() {
        Err(error)
    } else {
        Ok(None)
    }
}

/// Not upstream (tangency-labs/solidcraft#44976): [`c2_edge_end_section`]'s section for a
/// ball on two edges at once, in the plane through `on_edge` with normal `tangent`, solved
/// into `end_tsect` on `domains` from both pipes' seeds towards the centre of the ball before
/// it rolled. `None` where the ball is not on two edges (no such centres); else whether the
/// section was found, `Some(false)` also where a pipe has no seed.
///
/// # Errors
///
/// Those of the centres, the seeds and the solve; the caller reads them with
/// [`seed_section_error`].
fn two_edge_end_section(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &CalcState,
    on_edge: Point3,
    tangent: Vec3,
    domains: [&Extent2d; 2],
    end_tsect: &mut TsectPnt,
) -> Result<Option<bool>> {
    let bases = [st.base_surfaces[0].clone(), st.base_surfaces[1].clone()];
    let centres = crate::blend::fillet_executive::session::ball_regular::unrolled_centres(
        cx.k,
        cx.target,
        ops.solver(),
        &bases,
        on_edge,
    )?;
    let Some(centres) = centres else {
        return Ok(None);
    };
    let mut guesses = [None; 2];
    for ((guess, base), rolled) in guesses
        .iter_mut()
        .zip(&bases)
        .zip(ops.solver().rolled_edges)
    {
        *guess = crate::blend::fillet_standard_solver::p2::edge_support_guess_towards(
            cx.k,
            base,
            rolled.map(|rolled| rolled.fan),
            on_edge,
            centres,
        )?;
    }
    let [Some(g0), Some(g1)] = guesses else {
        return Ok(Some(false));
    };
    let [domain1, domain2] = domains;
    let found = ops.point_on_plane_solve(
        cx.k,
        Some(&mut *cx.target),
        on_edge,
        tangent,
        domain1,
        domain2,
        g0,
        g1,
        end_tsect,
    )?;
    Ok(Some(found))
}

/// Not the fork's (#2406): whether the corner at the edge's end (`at_end`, else its start)
/// is an End at a smooth vertex past a tangent edge of a face of the edge
/// ([`crate::blend::blend_corner::end::end_past_tangent_edge`]), found through a rail end
/// of geometry 0 on an extended edge (`SM_FV_RAIL_X_EXTENDED_EDGEUSE`) at that end; false
/// without the executive's corners.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a missing edge use, edge or rail; those of the corner lookup
/// and the tangency test.
fn c2_end_past_tangent_edge(
    ops: &dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &CalcState,
    at_end: bool,
) -> Result<bool> {
    use crate::blend::fillet_geom::p1::FilletVertexType;
    use crate::topology::edge as topo_edge;

    let GeometrySolvers::Live(context) = &cx.solvers else {
        return Ok(false);
    };
    let corners = context.corners();
    let eu0 = ops
        .solver()
        .edgeuse(0)?
        .ok_or_else(|| fail(SolverFailure::SolverEdgeUseMissing { index: 0 }))?;
    let edge = eu::edge(cx.target, eu0)?.ok_or_else(|| edge_use_without_edge(eu0))?;
    let corner_vertex = if at_end {
        topo_edge::end_vertex(cx.target, edge)?
    } else {
        topo_edge::start_vertex(cx.target, edge)?
    };
    for which_rail in 0..2 {
        let rail = cx.fillets.geom(st.geom0)?.rail(which_rail).ok_or_else(|| {
            fail(SolverFailure::FilletGeomWithoutRail {
                fillet_geom: st.geom0,
                side: which_rail,
            })
        })?;
        let brep = cx.fillets.brep();
        let first = topo_edge::vertex(brep, rail)?;
        let second = match first {
            Some(v) => topo_edge::other_vertex(brep, rail, Some(v))?,
            None => None,
        };
        for fv in [first, second].into_iter().flatten() {
            let fillet_vertex = cx.fillets.fillet_vertex(fv)?;
            if fillet_vertex.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse {
                continue;
            }
            let Some(id) = fillet_vertex.fillet_corner() else {
                continue;
            };
            let corner = corners.corner(id)?;
            if corner.filleted_vertex() != corner_vertex {
                continue;
            }
            return crate::blend::blend_corner::end::end_past_tangent_edge(
                cx.k,
                cx.target,
                cx.fillets,
                corner,
                eu0,
                ops.solver().tangency_tolerance,
            );
        }
    }
    Ok(false)
}

/// :1872-1920: `SM_ERR` without points; with more than two, drop the penultimate
/// point when the last two are within `m_dThisApproxTol3d` on `GetSurface(0)` (UV of
/// surface 0, statuses ignored), then the second when the first two are.
fn c2_clean_ends(ops: &mut dyn FilletSolverOps, cx: &mut Cx<'_>, st: &mut CalcState) -> Result<()> {
    use crate::intersect::surface_intersector::p1::SrfIndex;

    // check state
    let mut total_tsects = st.tsect_pnts.len();
    if total_tsects == 0 {
        return Err(fail(SolverFailure::NoTracePoints));
    }
    let approx_tol_3d = ops.solver().approx_tol_3d;

    // the last two points very close to each other: remove the next to last one
    if total_tsects > 2 {
        let uv1 = st
            .point(cx.fillets, total_tsects - 1)?
            .uv_pos(SrfIndex::First);
        let pnt1 = c2_offset_point(cx.k, ops, uv1)?;
        let uv2 = st
            .point(cx.fillets, total_tsects - 2)?
            .uv_pos(SrfIndex::First);
        let pnt2 = c2_offset_point(cx.k, ops, uv2)?;
        let v = pnt1 - pnt2;
        let len = v.length();

        if len < approx_tol_3d {
            // sTsectPnts[n-2] = sTsectPnts[n-1]; sTsectPnts.RemoveLast()
            let last = st
                .tsect_pnts
                .pop()
                .ok_or_else(|| invalid("intersection point index out of range"))?;
            let penultimate = st
                .tsect_pnts
                .last_mut()
                .ok_or_else(|| invalid("intersection point index out of range"))?;
            *penultimate = last;
            total_tsects -= 1;
        }
    }

    // the first two points very close to each other: remove the second one
    if total_tsects > 2 {
        let uv1 = st.point(cx.fillets, 0)?.uv_pos(SrfIndex::First);
        let pnt1 = c2_offset_point(cx.k, ops, uv1)?;
        let uv2 = st.point(cx.fillets, 1)?.uv_pos(SrfIndex::First);
        let pnt2 = c2_offset_point(cx.k, ops, uv2)?;
        let v = pnt1 - pnt2;
        let len = v.length();

        if len < approx_tol_3d {
            // sTsectPnts.RemoveAt(1) (more than two entries here)
            st.tsect_pnts.remove(1);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests_c2 {
    use super::*;
    use crate::blend::fillet_custom_solver::{ConstantRadiusAssistedFs, SurfaceId};
    use crate::geom::vector2d::Vec2;
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::math::BIG_DOUBLE;

    /// The plane z = 0 over `[0,1]^2` (u along x, v along y).
    fn plane() -> Surface {
        Surface::from(crate::surface::plane::Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    fn solver(k: &Kernel, tol: f64) -> ConstantRadiusAssistedFs {
        let off =
            |d: f64, id: u32| OffsetSurface::new(k, d, plane(), SurfaceId::Free(id), 0).unwrap();
        ConstantRadiusAssistedFs::from_parts(
            tol,
            1e-3,
            1e-6,
            [0.25, 0.25],
            [Some(off(0.25, 0)), Some(off(0.25, 1))],
            [1.0, 1.0],
            [None, None],
        )
    }

    /// Setup state over the edge interval `[0,1]` with local points at `uvs` (UV of
    /// both surfaces) in that order.
    fn state(uvs: &[(f64, f64)]) -> (CalcState, Vec<TsRef>) {
        let line = Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let mut st = CalcState::new(
            line,
            Extent1d::from_min_max(0.0, 1.0),
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            [Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            [plane(), plane()],
            FilletGeomId(0),
            false,
        );
        let refs = uvs
            .iter()
            .map(|&(u, v)| {
                let mut p = TsectPnt::new();
                *p.uv_pos_mut(SrfIndex::First) = Point2::new(u, v);
                *p.uv_pos_mut(SrfIndex::Second) = Point2::new(u, v);
                p.curve_parameter = 0.5;
                st.store.alloc(p)
            })
            .collect();
        (st, refs)
    }

    /// The UV trim curve of the edge: u from 0 to 1 at v = 0.5 (z = 0).
    fn uv_line() -> Curve {
        Curve::from(
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.5, 0.0),
                Point3::new(1.0, 0.5, 0.0),
            )
            .unwrap(),
        )
    }

    #[test]
    fn insert_index_dedups_and_orders() {
        let p = [0.1, 0.5, 0.9];
        assert_eq!(c2_insert_index(&[], 0.3, 1.0), Some(0));
        assert_eq!(c2_insert_index(&p, 0.0, 1.0), Some(0));
        assert_eq!(c2_insert_index(&p, 0.3, 1.0), Some(1));
        assert_eq!(c2_insert_index(&p, 0.95, 1.0), Some(3));
        assert_eq!(c2_insert_index(&p, 0.5 + 0.5e-6, 1.0), None);
        // the threshold scales with dScale
        assert_eq!(c2_insert_index(&p, 0.5 + 2.0e-6, 1.0), Some(2));
        assert_eq!(c2_insert_index(&p, 0.5 + 2.0e-6, 3.0), None);
        // the scan stops at the first greater entry: no dedup against later ones
        assert_eq!(c2_insert_index(&[0.2, 0.2], 0.1, 1.0), Some(0));
    }

    #[test]
    fn sort_orders_dedups_marks_and_extends_past_the_end() {
        let k = Kernel::default();
        let mut fs = solver(&k, 1e-6);
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let (mut st, refs) = state(&[
            (0.7, 0.4),
            (-BIG_DOUBLE, 0.5), // skipped
            (0.2, 0.6),
            (0.2 + 1.0e-8, 0.5), // duplicate of the previous drop
            (1.25, 0.5),         // beyond the edge end: tangent-line drop
        ]);
        let pass = SurfPass {
            uv_curve: uv_line(),
            all: refs.clone(),
        };
        c2_sort_points(&mut fs, &mut cx, &mut st, 1, &pass).unwrap();
        assert_eq!(st.tsect_pnts, vec![refs[2], refs[0], refs[4]]);
        for (i, r) in refs.iter().enumerate() {
            let cp = st.store.get(cx.fillets, *r).unwrap().curve_parameter;
            let marked = matches!(i, 0 | 2 | 4);
            assert_eq!(cp, if marked { -BIG_DOUBLE } else { 0.5 }, "point {i}");
        }
        assert!(c2_sort_points(&mut fs, &mut cx, &mut st, 2, &pass).is_err());
    }

    #[test]
    fn clean_ends_drops_close_end_points() {
        let k = Kernel::default();
        let mut fs = solver(&k, 1e-3);
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };

        // no points
        let (mut st, _) = state(&[]);
        let e = c2_clean_ends(&mut fs, &mut cx, &mut st).unwrap_err();
        assert_eq!(e, fail(SolverFailure::NoTracePoints));
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));

        // two points are never pruned, however close
        let (mut st, refs) = state(&[(0.5, 0.5), (0.5, 0.5)]);
        st.tsect_pnts = refs.clone();
        c2_clean_ends(&mut fs, &mut cx, &mut st).unwrap();
        assert_eq!(st.tsect_pnts, refs);

        // close at both ends: the penultimate goes (the last stays), then the second
        let (mut st, refs) = state(&[
            (0.1, 0.5),
            (0.1, 0.5001),
            (0.5, 0.5),
            (0.9, 0.5001),
            (0.9, 0.5),
        ]);
        st.tsect_pnts = refs.clone();
        c2_clean_ends(&mut fs, &mut cx, &mut st).unwrap();
        assert_eq!(st.tsect_pnts, vec![refs[0], refs[2], refs[4]]);

        // three points, last two close: only the end test runs before n drops to 2
        let (mut st, refs) = state(&[(0.1, 0.5), (0.1, 0.5001), (0.1, 0.5002)]);
        st.tsect_pnts = refs.clone();
        c2_clean_ends(&mut fs, &mut cx, &mut st).unwrap();
        assert_eq!(st.tsect_pnts, vec![refs[0], refs[2]]);

        // far apart: unchanged
        let (mut st, refs) = state(&[(0.1, 0.5), (0.5, 0.5), (0.9, 0.5)]);
        st.tsect_pnts = refs.clone();
        c2_clean_ends(&mut fs, &mut cx, &mut st).unwrap();
        assert_eq!(st.tsect_pnts, refs);
    }
}

// P4-CHUNK(C2) END

// =====================================================================================
// P4-CHUNK(C3) BEGIN: analytic attempt and trace setup, SmFilletSolver.cpp:1955-2090
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :1955-2011: under `CanMakeAnalytic()`, the base surfaces as B-splines (one offset
/// level unwrapped, `NER`), `sm_TestAnalyticSurface` on both, then
/// `CalcCylinderFilletGeom` and `CalcTorusFilletGeom`. `true` when one succeeded
/// (`return SM_SUCCESS`); their failures fall through to the trace.
fn c3_try_analytic(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<bool> {
    use super::p1::{test_analytic_surface, AnalyticTestSurface};

    // when building a fillet that can be analytic
    if !ops.can_make_analytic()? {
        return Ok(false);
    }

    // get filletEdge->Surface1, then filletEdge->Surface2 (each NER)
    let base1 = c3_bspline_base(&st.base_surfaces[0], 0)?;
    let base2 = c3_bspline_base(&st.base_surfaces[1], 1)?;

    // when both surfaces are analytic (planes or cones); `&&` short-circuits as
    // upstream's does (the second test only runs when the first passes)
    let both_analytic = test_analytic_surface(cx.k, AnalyticTestSurface::Surface(base1))?
        && test_analytic_surface(cx.k, AnalyticTestSurface::Surface(base2))?;
    if !both_analytic {
        return Ok(false);
    }

    // try making a cylindrical fillet to store in m_vFilletGeoms[0]; quit when this
    // succeeds (a failure falls through, an unported callee does not)
    match calc_cylinder_fillet_geom(ops, cx, &mut st.store, &st.tsect_pnts) {
        Ok(()) => return Ok(true),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => {}
    }

    // try making a torus fillet to store in m_vFilletGeoms[0]; quit when this succeeds
    match calc_torus_fillet_geom(ops, cx, &mut st.store, &st.tsect_pnts) {
        Ok(()) => return Ok(true),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => {}
    }

    // WR-420 (fork addition): where the centre line collapses to a point, the corner
    // ball's patch
    let tsects = st.store.snapshot(cx.fillets, &st.tsect_pnts)?;
    match FilletSolver::calc_sphere_fillet_geom(
        ops, cx.k, cx.target, cx.fillets, &tsects, None, None,
    ) {
        Ok(()) => Ok(true),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// Not upstream (WR-669, the SolidCraft fork's tangency-labs/smlib@b5f2867 and 7ac037e,
/// opt-in `fixes.fillet_exact_round_classes`): in place of the try-chain, the round's exact
/// class from its faces' kinds and placement at the first point
/// (`ClassifyExactBlend(*sTsectPnts[0])`), and its exact surface by that class
/// (`CalcExactFilletGeom(.., NULL, FALSE)`); a round of no exact class is traced. Every
/// failure is an error, not a fall-through to the trace.
fn c3_exact_by_class(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<bool> {
    use crate::blend::fillet_exact::{calc_exact_fillet_geom, classify_exact_blend};
    if st.tsect_pnts.is_empty() {
        return Ok(false);
    }
    let tsects = st.store.snapshot(cx.fillets, &st.tsect_pnts)?;
    let Some(first) = tsects.first() else {
        return Ok(false);
    };
    let blend = classify_exact_blend(ops, cx.k, cx.target, first)?;
    calc_exact_fillet_geom(
        ops, cx.k, cx.target, cx.fillets, &blend, &tsects, None, false,
    )
}

/// :1960-1977: `SM_CAST_PTR(SmBSplineSurface, pBaseSrf)`, else (another level of
/// offset surface) `SM_CAST_PTR(SmBSplineSurface, pOffsetSurf->GetBaseSurface())`;
/// `NER` when the base is not an offset surface or its base not a B-spline.
fn c3_bspline_base(base: &Surface, side: usize) -> Result<&Surface> {
    if is_bspline_surface(base) {
        return Ok(base);
    }
    // If the base surface is not an SmBSplineSurface, maybe it's another level of
    // offset surface; check one more level.
    let SurfaceKind::OffsetSurface(offset) = base.kind() else {
        return Err(fail(SolverFailure::BaseSurfaceNotBSpline {
            side,
            kind: base.type_string(),
        }));
    };
    let inner = offset.base_surface();
    if is_bspline_surface(inner) {
        Ok(inner)
    } else {
        Err(fail(SolverFailure::BaseSurfaceNotBSpline {
            side,
            kind: inner.type_string(),
        }))
    }
}

/// :2028-2034: `st.trace.domains` = the base surfaces' natural domains after
/// `SetupOffsetExtension`; returns the solver's offset surfaces as [`Surface`]s for
/// the intersector.
fn c3_trace_setup(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<[Surface; 2]> {
    crate::profile::profile_scope!(cx.k, "blend::solver::trace_setup");
    // get fillet baseSurface domains
    let mut domain1 = st.base_surfaces[0].natural_uv_domain_if_built();
    let mut domain2 = st.base_surfaces[1].natural_uv_domain_if_built();

    // extend baseSurface domains by m_dSurfaceExtensionFactor * rDomain.GetSize();
    // don't extend in periodic directions nor through singular boundaries
    ops.solver()
        .setup_offset_extension(cx.k, &st.base_surfaces[0], &mut domain1)?;
    ops.solver()
        .setup_offset_extension(cx.k, &st.base_surfaces[1], &mut domain2)?;
    st.trace.domains = [domain1, domain2];

    // *pOffsetSrf1, *pOffsetSrf2 (copies the intersector borrows)
    let surface1 = Surface::from(offset_surface(ops, 0)?.surface.clone());
    let surface2 = Surface::from(offset_surface(ops, 1)?.surface.clone());
    Ok([surface1, surface2])
}

/// Not upstream (#17218): each surface's `[u, v]` period, `None` where not periodic.
fn uv_periods_of(k: &Kernel, surfaces: &[Surface; 2]) -> Result<[[Option<f64>; 2]; 2]> {
    let mut periods = [[None; 2]; 2];
    for (surface, period) in surfaces.iter().zip(periods.iter_mut()) {
        let [pu, pv] = period;
        let nat = surface.natural_uv_domain_if_built();
        if surface.is_periodic(k, &nat, SurfParamType::U)? {
            *pu = Some(nat.size().x);
        }
        if surface.is_periodic(k, &nat, SurfParamType::V)? {
            *pv = Some(nat.size().y);
        }
    }
    Ok(periods)
}

/// :2037-2052: `SmFilletIntersector sFI(*pOffsetSrf1, sDomain1, *pOffsetSrf2,
/// sDomain2, *this)`; with an extension flag set and an arc edge curve
/// (`IsArc(5, m_dThisApproxTol3d, ..)`), `SetExtensionDistance(|5 * offset 0|)`.
fn c3_make_intersector<'s>(
    ops: &mut dyn FilletSolverOps,
    k: &'s Kernel,
    st: &CalcState,
    surfaces: &'s [Surface; 2],
) -> Result<TraceIntersector<'s>> {
    let [surface1, surface2] = surfaces;
    let [domain1, domain2] = &st.trace.domains;
    // the solver (`*this`) is passed to each intersector call instead
    let mut fi = TraceIntersector::new(k, surface1, domain1, surface2, domain2, None)?;
    // Not upstream (#2500): an offset continuing as itself extends a surface
    // of revolution round its axis past the closure of its turn, so the offsets'
    // intersection can be closed (a round run onto a torus's tube meets its offset in a
    // closed oval) without repeating its UV: an extension stops where it comes back onto
    // the curve traced, compared in 3D, or it runs round past the trace's own span and the
    // fillet surface covers that span twice.
    fi.base.base.extension_stops_on_closure = true;
    fi.base.base.uv_periods = uv_periods_of(k, &st.base_surfaces)?;

    // If we need to trace beyond the end and we are tracing along an arc, put a stop
    // tracing criterion to avoid possible infinite looping (`IsArc` only runs when an
    // extension flag is set, as upstream's `&&`).
    let solver = ops.solver();
    let approx_tol = solver.approx_tol_3d;
    let extends = solver.extend_after || solver.extend_before;
    if extends && st.edge_curve.is_arc(k, 5, approx_tol)?.is_some() {
        // set max extension distance
        let offset = offset_surface(ops, 0)?.offset_distance();
        let mut distance = (5.0 * offset).abs();
        // Not upstream (#29650): a variable round tried again, or of several chains, stops its
        // trace half of the way to where the edge's two ends meet, past which its law would be
        // read for the other end.
        let variable = ops.variable_radius_mut();
        if let Some(vr) = variable.filter(|vr| vr.law.run_on.stops_short()) {
            if let Some(curve) = vr.curve_based.original_curve() {
                let room_of = crate::blend::fillet_standard_solver::p2::curve_room_to_run_on;
                if let Some(room) = room_of(k, curve, approx_tol)? {
                    let length = curve.length(k, &curve.natural_interval(), approx_tol)?;
                    if length > 0.0 && length.is_finite() {
                        distance = distance.min(room * length);
                    }
                }
            }
        }
        fi.base.base.set_extension_distance(distance);
    }
    // Not upstream (tangency-labs/solidcraft#41907): in the attempt that ends the traces at the
    // edge, on any edge, the trace stops as soon as it is past its last through point by more than
    // the tolerance within which it takes points for one
    if extends && crate::blend::fillet_executive::session::traces_end_at_the_edge() {
        fi.base.base.set_extension_distance(approx_tol);
    }
    Ok(fi)
}

/// The vertices a tip's rails run to.
fn rail_far_ends(
    fillets: &FilletBrep,
    tip: crate::topology::VertexId,
) -> Result<Vec<crate::topology::VertexId>> {
    let mut ends = Vec::new();
    for e in crate::topology::vertex::edges(fillets.brep(), tip, None)? {
        let (a, b) = crate::topology::vertex::edge_vertex_pair(fillets.brep(), e)?;
        ends.extend([a, b].into_iter().flatten().filter(|v| *v != tip));
    }
    Ok(ends)
}

/// Another blend's on-vertex tip shares a rail end with this one.
///
/// The tangent bore seam (#20026) chamfers two edges that meet at one point on the
/// periodic seam: their rails start at the same pair of vertices, and each tip is
/// on-vertex at its own original vertex. Two loft creases also each end on-vertex, but
/// their rails are their own, and each trace still starts at its own tip. Decided on the
/// rails' vertices, not on distances.
fn another_on_vertex_tip_shares_a_rail_end(
    fillets: &FilletBrep,
    vertex: crate::topology::VertexId,
) -> Result<bool> {
    let ends = rail_far_ends(fillets, vertex)?;
    for (id, other) in fillets.fillet_vertices() {
        if id != vertex
            && other.fillet_vertex_type()
                == crate::blend::fillet_geom::p1::FilletVertexType::OnVertex
            && rail_far_ends(fillets, id)?.iter().any(|v| ends.contains(v))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// :2054-2090: the trace locals (tolerances, `sDir = sPVSt[1]`); a TANGENT last point
/// reverses `st.tsect_pnts`, sets `sDir = -sPVEn[1]` and `bReverseTracing`; the local
/// extension flags from the solver's. Not upstream (WR-603): a TANGENT first point starts
/// the trace toward the next point. Not upstream (#20026): when another blend's
/// on-vertex tip shares a rail end with this one, the trace starts at the regular end.
fn c3_trace_start(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<()> {
    use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex};

    let solver = ops.solver();
    st.trace.approx_tol_3d = solver.this_approx_tol_3d();
    st.trace.angle_tol = solver.this_ang_tol_rad();
    // intersection trace start direction
    st.trace.dir = st.pv_start[1];

    // Check the last TsectPnt to see if it is degenerate (at a surf/surf tangency
    // point). If so, reverse the tracing to avoid its early termination.
    // #20026: two linear chamfers whose on-vertex tips share a rail end (the inner edges of a
    // tangent bore seam) start at the regular end. The offsets admit more than one
    // intersection direction there, and the regular end's edge tangent selects the
    // branch. A loft ruling's tip is the only on-vertex point there, even when other
    // creases are chamfered with it, and the intersection leaves along the chord.
    st.trace.reverse_tracing = false;
    let mut start_from = st.tsect_pnts.last();
    if matches!(solver.fsg, Some(super::p1::FilletSurfaceGenerator::Linear)) {
        if let [first, .., last] = st.tsect_pnts.as_slice() {
            let tangent = |r| -> Result<bool> {
                Ok(st.store.get(cx.fillets, r)?.point_type == IntersectionPointType::TangentPoint)
            };
            let first_tangent = tangent(*first)?;
            if first_tangent != tangent(*last)? {
                let tip = if first_tangent { first } else { last };
                if let TsRef::Vertexuse(vu) = tip {
                    let vertex = cx.fillets.brep().vertexuse(*vu)?.vertex;
                    if let Some(vertex) = vertex {
                        if cx.fillets.fillet_vertex(vertex)?.fillet_vertex_type()
                            == crate::blend::fillet_geom::p1::FilletVertexType::OnVertex
                            && another_on_vertex_tip_shares_a_rail_end(cx.fillets, vertex)?
                        {
                            start_from = Some(first);
                        }
                    }
                }
            }
        }
    }
    if let Some(&end) = start_from {
        // Not upstream (#31207): the merged point of a degenerate corner, which
        // `check_and_fix_degeneracy` marks SM_IP_SINGULARITY, is such a tangency too: the
        // rails meet at the vertex there, so the offsets touch at the ball's centre and a
        // trace toward it runs past it.
        if matches!(
            st.store.get(cx.fillets, end)?.point_type,
            IntersectionPointType::TangentPoint | IntersectionPointType::Singularity
        ) {
            st.tsect_pnts.reverse();
            st.trace.dir = -st.pv_end[1];
            st.trace.reverse_tracing = true;
        }
    }

    // Not upstream (WR-603): a trace whose first through point is a tangent point starts
    // toward the next through point (the chord between their points on the first offset
    // surface): the offsets touch there and the edge's end tangent can be the line along
    // which they touch to second order.
    //
    // Not upstream (T-7758): where the next point is a tangent point too (a round that fades
    // out at both ends of its edge, as along a chamfer that pinches out at each end where
    // its faces meet tangentially), the chord joins the two ends where the offsets touch and
    // can run square to the edge (the ends of a half loop round a pipe); a trace started
    // along it leaves the offsets at once and nothing is traced. There the chord is taken
    // only within 60 degrees of the edge's own tangent at the end; otherwise that tangent.
    if let (Some(&first), Some(&next)) = (st.tsect_pnts.first(), st.tsect_pnts.get(1)) {
        let first = st.store.get(cx.fillets, first)?;
        if first.point_type == IntersectionPointType::TangentPoint {
            let next = st.store.get(cx.fillets, next)?;
            let next_tangent = next.point_type == IntersectionPointType::TangentPoint;
            let uv_from = first.uv_pos(SrfIndex::First);
            let uv_to = next.uv_pos(SrfIndex::First);
            let from = offset_evaluate_point(cx.k, ops, 0, uv_from)?;
            let to = offset_evaluate_point(cx.k, ops, 0, uv_to)?;
            let chord = to - from;
            let along_the_edge = || -> bool {
                let (c, d) = (chord.length(), st.trace.dir.length());
                d > 0.0 && chord.dot(st.trace.dir) >= 0.5 * c * d
            };
            if chord.length() > st.trace.approx_tol_3d && (!next_tangent || along_the_edge()) {
                st.trace.dir = chord;
            }
        }
    }

    let solver = ops.solver();
    st.trace.extend_before = solver.extend_before;
    st.trace.extend_after = solver.extend_after;
    Ok(())
}

#[cfg(test)]
mod tests_c3 {
    use super::*;
    use crate::blend::fillet_custom_solver::{ConstantRadiusAssistedFs, SurfaceId};
    use crate::curve::ellipse::{Ellipse, EllipseOptions};
    use crate::curve::line::Line;
    use crate::intersect::surface_intersector::p1::IntersectionPointType;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::surface::offset_surface;

    fn bilinear(p: [[f64; 3]; 4]) -> Surface {
        let [a, b, c, d] = p.map(Vec3::from);
        Surface::from(BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap())
    }

    /// The plane z = 0 and the plane x = 0 over the unit square.
    fn planes() -> (Surface, Surface) {
        (
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 1.0],
            ]),
        )
    }

    /// The planes of [`planes`] as `SmPlane`s (`sm_TestAnalyticSurface` accepts a
    /// plane without the planarity test).
    fn analytic_planes() -> (Surface, Surface) {
        use crate::geom::vector2d::Vec2;
        use crate::surface::plane::Plane;
        let domain = planes().0.natural_uv_domain_if_built();
        let plane = |x: [f64; 3], y: [f64; 3]| {
            Surface::from(Plane::new(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::from(x),
                Vec3::from(y),
                Vec2::new(1.0, 1.0),
                &domain,
            ))
        };
        (
            plane([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            plane([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        )
    }

    fn offset(k: &Kernel, d: f64, base: &Surface) -> Surface {
        Surface::from(offset_surface::OffsetSurface::new(k, d, base.clone(), false, 0).unwrap())
    }

    fn solver(k: &Kernel, a: &Surface, b: &Surface) -> ConstantRadiusAssistedFs {
        ConstantRadiusAssistedFs::from_parts(
            0.001,
            0.5,
            0.03,
            [0.25, 0.25],
            [
                Some(OffsetSurface::new(k, 0.25, a.clone(), SurfaceId::Free(0), 0).unwrap()),
                Some(OffsetSurface::new(k, -0.25, b.clone(), SurfaceId::Free(1), 0).unwrap()),
            ],
            [1.0, -1.0],
            [None, None],
        )
    }

    fn state(curve: Curve, bases: [Surface; 2]) -> CalcState {
        CalcState::new(
            curve,
            Extent1d::from_min_max(0.0, 1.0),
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)],
            [Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 2.0, 0.0)],
            bases,
            FilletGeomId(0),
            false,
        )
    }

    fn line() -> Curve {
        Curve::from(Line::from_points(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            3,
        ))
    }

    fn arc(k: &Kernel) -> Curve {
        Curve::from(
            Ellipse::new_circle(
                k,
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Extent1d::from_min_max(0.0, 90.0),
                2.0,
                &EllipseOptions::default(),
            )
            .unwrap(),
        )
    }

    fn with_cx<R>(k: &Kernel, f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        f(&mut cx)
    }

    #[test]
    fn analytic_planes_reach_the_cylinder_attempt() {
        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let (pa, pb) = analytic_planes();
        let mut st = state(line(), [pa, pb]);
        // CalcCylinderFilletGeom and CalcTorusFilletGeom (blend.fillet_solver_p2) run
        // and fail on this bare solver (no fillet geometry): no analytic fillet
        let r = with_cx(&k, |cx| c3_try_analytic(&mut fs, cx, &mut st));
        assert!(matches!(r, Ok(false)), "{r:?}");
    }

    #[test]
    fn analytic_needs_can_make_analytic() {
        let k = Kernel::default();
        let (a, b) = planes();
        // the base solver: OffsetRadiiCanChange TRUE, so CanMakeAnalytic FALSE
        let mut fs = solver(&k, &a, &b).solver;
        let mut st = state(line(), [a, b]);
        let r = with_cx(&k, |cx| c3_try_analytic(&mut fs, cx, &mut st));
        assert!(matches!(r, Ok(false)));
    }

    #[test]
    fn bspline_base_unwraps_one_offset_level() {
        let k = Kernel::default();
        let (a, _) = planes();
        assert!(std::ptr::eq(
            c3_bspline_base(&a, 0).unwrap(),
            std::ptr::from_ref(&a)
        ));

        let once = offset(&k, 0.5, &a);
        let inner = c3_bspline_base(&once, 0).unwrap();
        assert!(matches!(inner.kind(), SurfaceKind::BSpline(_)));

        let twice = offset(&k, 0.5, &once);
        let e = c3_bspline_base(&twice, 1).unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::BaseSurfaceNotBSpline {
                side: 1,
                kind: once.type_string(),
            })
        );
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
    }

    #[test]
    fn analytic_through_an_offset_base() {
        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let (pa, pb) = analytic_planes();
        let mut st = state(line(), [offset(&k, 0.5, &pa), pb]);
        let r = with_cx(&k, |cx| c3_try_analytic(&mut fs, cx, &mut st));
        assert!(matches!(r, Ok(false)), "{r:?}");

        let (pa, pb) = analytic_planes();
        let mut st = state(line(), [pa, offset(&k, 0.5, &offset(&k, 0.5, &pb))]);
        let r = with_cx(&k, |cx| c3_try_analytic(&mut fs, cx, &mut st));
        assert_eq!(
            r.unwrap_err().upstream_status(),
            Some(crate::error::SM_ERR_NULL_POINTER)
        );
    }

    #[test]
    fn trace_setup_extends_the_natural_domains() {
        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let mut st = state(line(), [a.clone(), b.clone()]);
        let surfaces = with_cx(&k, |cx| c3_trace_setup(&mut fs, cx, &mut st)).unwrap();

        let mut d1 = a.natural_uv_domain_if_built();
        let mut d2 = b.natural_uv_domain_if_built();
        fs.solver.setup_offset_extension(&k, &a, &mut d1).unwrap();
        fs.solver.setup_offset_extension(&k, &b, &mut d2).unwrap();
        assert_eq!(st.trace.domains[0].min, d1.min);
        assert_eq!(st.trace.domains[0].max, d1.max);
        assert_eq!(st.trace.domains[1].min, d2.min);
        assert_eq!(st.trace.domains[1].max, d2.max);
        // the unit square grown by half its size at both ends
        assert_eq!(d1.min, Point2::new(-0.5, -0.5));
        assert_eq!(d1.max, Point2::new(1.5, 1.5));

        for (s, d) in surfaces.iter().zip([0.25, -0.25]) {
            let SurfaceKind::OffsetSurface(o) = s.kind() else {
                panic!("not an offset surface");
            };
            assert_eq!(o.offset_distance(), d);
        }
    }

    /// Upstream's intersector evaluates the solver's own offset surfaces: the trace
    /// copies follow every offset change the solver makes through the adapter.
    #[test]
    fn trace_copies_follow_the_solver_offsets() {
        use crate::blend::fillet_intersector::FilletSolverOps as _;

        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let mut st = state(line(), [a, b]);
        let dist = |s: &Surface| match s.kind() {
            SurfaceKind::OffsetSurface(o) => o.offset_distance(),
            _ => panic!("not an offset surface"),
        };
        with_cx(&k, |cx| {
            let surfaces = c3_trace_setup(&mut fs, cx, &mut st).unwrap();
            let mut solver = IntersectorSolver {
                ops: &mut fs,
                trace: [&surfaces[0], &surfaces[1]],
                brep: None,
            };
            solver.set_surfaces_to_zero_offset().unwrap();
            assert_eq!(dist(&surfaces[0]), 0.0);
            assert_eq!(dist(&surfaces[1]), 0.0);
            solver.reload_surface_offsets().unwrap();
            assert_eq!(dist(&surfaces[0]), 0.25);
            assert_eq!(dist(&surfaces[1]), -0.25);
        });
    }

    fn extension_distance(k: &Kernel, curve: Curve, before: bool, after: bool) -> f64 {
        let (a, b) = planes();
        let mut fs = solver(k, &a, &b);
        fs.solver.extend_before = before;
        fs.solver.extend_after = after;
        let mut st = state(curve, [a, b]);
        with_cx(k, |cx| {
            let surfaces = c3_trace_setup(&mut fs, cx, &mut st).unwrap();
            let fi = c3_make_intersector(&mut fs, cx.k, &st, &surfaces).unwrap();
            fi.base.base.extension_distance
        })
    }

    #[test]
    fn extension_distance_only_for_an_extended_arc() {
        let k = Kernel::default();
        let default = extension_distance(&k, line(), false, false);
        assert_eq!(extension_distance(&k, line(), true, true), default);
        assert_eq!(extension_distance(&k, arc(&k), false, false), default);
        assert_eq!(extension_distance(&k, arc(&k), true, false), 1.25);
        assert_eq!(extension_distance(&k, arc(&k), false, true), 1.25);
    }

    fn traced(last: IntersectionPointType, before: bool, after: bool) -> (CalcState, Vec<TsRef>) {
        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        fs.solver.extend_before = before;
        fs.solver.extend_after = after;
        let mut st = state(line(), [a, b]);
        let mut p = TsectPnt::new();
        p.point_type = IntersectionPointType::Crossing;
        let r0 = st.store.alloc(p.clone());
        let r1 = st.store.alloc(p.clone());
        p.point_type = last;
        let r2 = st.store.alloc(p);
        st.tsect_pnts = vec![r0, r1, r2];
        with_cx(&k, |cx| c3_trace_start(&mut fs, cx, &mut st)).unwrap();
        (st, vec![r0, r1, r2])
    }

    #[test]
    fn trace_start_keeps_the_order_without_a_tangent_end() {
        let (st, refs) = traced(IntersectionPointType::Crossing, true, false);
        assert_eq!(st.tsect_pnts, refs);
        assert!(!st.trace.reverse_tracing);
        assert_eq!(st.trace.dir, st.pv_start[1]);
        assert_eq!(st.trace.approx_tol_3d, 0.001);
        assert_eq!(st.trace.angle_tol, 0.5);
        assert!(st.trace.extend_before);
        assert!(!st.trace.extend_after);
    }

    #[test]
    fn trace_start_reverses_at_a_tangent_end() {
        let (st, mut refs) = traced(IntersectionPointType::TangentPoint, false, true);
        refs.reverse();
        assert_eq!(st.tsect_pnts, refs);
        assert!(st.trace.reverse_tracing);
        assert_eq!(st.trace.dir, Vec3::new(0.0, -2.0, 0.0));
        // the locals copy the solver's flags (C4 swaps them per pass)
        assert!(!st.trace.extend_before);
        assert!(st.trace.extend_after);
    }

    /// WR-603: two points, the first a tangent point, at uv `(0.2, 0.3)` and
    /// `(0.6, 0.7)` of the first surface; the trace start direction, and the chord
    /// between the points on the first offset surface.
    fn traced_from_tangent_first() -> (Vec3, Vec3) {
        use crate::intersect::surface_intersector::p1::SrfIndex;

        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let mut st = state(line(), [a, b]);
        let (uv0, uv1) = (Point2::new(0.2, 0.3), Point2::new(0.6, 0.7));
        let mut p = TsectPnt::new();
        p.point_type = IntersectionPointType::TangentPoint;
        *p.uv_pos_mut(SrfIndex::First) = uv0;
        let r0 = st.store.alloc(p.clone());
        p.point_type = IntersectionPointType::Crossing;
        *p.uv_pos_mut(SrfIndex::First) = uv1;
        let r1 = st.store.alloc(p);
        st.tsect_pnts = vec![r0, r1];
        with_cx(&k, |cx| c3_trace_start(&mut fs, cx, &mut st)).unwrap();
        assert_eq!(st.tsect_pnts, vec![r0, r1]);
        assert!(!st.trace.reverse_tracing);
        let from = offset_evaluate_point(&k, &mut fs, 0, uv0).unwrap();
        let to = offset_evaluate_point(&k, &mut fs, 0, uv1).unwrap();
        (st.trace.dir, to - from)
    }

    #[test]
    fn trace_from_a_tangent_first_point_starts_toward_the_next() {
        let (dir, chord) = traced_from_tangent_first();
        assert_eq!(dir, chord);
        assert!(chord.length() > 0.1, "{chord:?}");
        // not the filleted edge's start tangent, which upstream starts along
        assert_ne!(dir, state(line(), planes().into()).pv_start[1]);
    }

    #[test]
    fn trace_start_with_no_points() {
        let k = Kernel::default();
        let (a, b) = planes();
        let mut fs = solver(&k, &a, &b);
        let mut st = state(line(), [a, b]);
        with_cx(&k, |cx| c3_trace_start(&mut fs, cx, &mut st)).unwrap();
        assert!(st.tsect_pnts.is_empty());
        assert!(!st.trace.reverse_tracing);
        assert_eq!(st.trace.dir, st.pv_start[1]);
    }
}

// P4-CHUNK(C3) END

// =====================================================================================
// P4-CHUNK(C4) BEGIN: the trace loop, SmFilletSolver.cpp:2093-2467
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :2093-2467, `while (!bFoundAllPoints)`: the ten-pass cap (`SetStatus`,
/// `RecordFilletError`, `SM_ERR`); the reversed extension flags (every pass);
/// `DoPointIntersection` on a snapshot of the points (written back; a failure only
/// sets the status); missed points (`curve_parameter < 0`); the boundary branch; the
/// cusp branch (centre-line end, `GlobalPointSolve`, twenty skips with
/// `binormal_guess_point(.., half = false)`, `sm_FindFilletTsectPnt`,
/// `IsPointOnCurve`, insert in front).
fn c4_trace(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
    fi: &mut TraceIntersector<'_>,
) -> Result<()> {
    use super::p1::FilStatus;
    crate::profile::profile_scope!(cx.k, "blend::solver::trace");

    // ULONG lMaxLoopCount = 10; ULONG lLoopCount = 0; (:2081-2082)
    let max_loop_count: u32 = 10;
    let mut loop_count: u32 = 0;
    // not upstream (#16686): a pass whose flush could not make its geometry
    // (`fi` is this solve's own: no flush has set its flags yet)
    let mut unmade = UnmadeGeometry::default();

    // while (!bFoundAllPoints): the flag starts FALSE, and the only assignment that
    // can leave it TRUE is followed by the `break` at :2278.
    loop {
        cx.k.check_cancelled(OP)?;
        loop_count += 1;
        crate::profile::profile_count!(cx.k, TracePasses, 1);
        if loop_count > max_loop_count {
            // Either too many self-intersections or other
            // suspicious situations might have happened
            ops.solver_mut().set_status(FilStatus::SurfTracingFailure);
            crate::error::ignore_status(record_fillet_error(
                ops,
                cx,
                &st.store,
                &st.tsect_pnts,
                FilletErrorType::BadInt,
                C4_RADIUS_TOO_LARGE,
            ))?;
            // SER_MSG(SM_ERR, "CalcFilletGeom(): Ran into too many self-intersections ..")
            return Err(fail(SolverFailure::TraceLoopLimit {
                limit: max_loop_count,
            }));
        }

        // Determine the tracing direction. Every pass: this overwrites the recovery
        // value of bExtendBefore set below, as upstream does.
        if st.trace.reverse_tracing {
            st.trace.extend_before = ops.solver().extend_after;
            st.trace.extend_after = ops.solver().extend_before;
        }

        // Do the offset-surface intersection (FlushCurve fills the solver's last
        // fillet geometry). Upstream writes through the point pointers in place:
        // run on a snapshot and write it back whatever the outcome.
        let args = PointIntersectionArgs {
            extend_before: st.trace.extend_before,
            extend_after: st.trace.extend_after,
            start_dir: Some(st.trace.dir),
            approx_tol_3d: st.trace.approx_tol_3d,
            ang_tol_rad: st.trace.angle_tol,
        };
        let mut points = st.store.snapshot(cx.fillets, &st.tsect_pnts)?;
        let stat = do_point_intersection(fi, ops, cx, &mut points, args);
        // Not upstream (tangency-labs/solidcraft#41907): for the attempt that ends the traces at the
        // edge. On the first pass only: a later one goes on from a point the pass before did not
        // reach, inside the edge, and always runs back past its start
        let first_past_the_edge = loop_count == 1 && (args.extend_before || args.extend_after);
        if let Err(e) = stat.as_ref() {
            if first_past_the_edge {
                crate::blend::fillet_executive::session::note_trace_past_the_edge();
            }
            if e.is_unported_or_cancelled() {
                return stat;
            }
        }
        st.store.write_back(cx.fillets, &st.tsect_pnts, &points)?;

        if stat.is_err() && ops.solver().status == FilStatus::Unprocessed {
            ops.solver_mut().set_status(FilStatus::SurfTracingFailure);
        }
        let flushed = fi.take_flush_outcome();
        unmade.after_pass(flushed.unmade, flushed.made, stat);
        // Check all points, after the first one, to make sure
        // that they were properly processed by DoPointIntersection().
        let Some(ii) = c4_first_missed_point(&st.store, cx.fillets, &st.tsect_pnts)? else {
            // (tangency-labs/solidcraft#41804: a trace that came through all of them and then could
            // not go on, as where the ball's centre comes onto a cylinder's axis, is led astray too:
            // the pass succeeds, but its curve may be missing or no rail's)
            if first_past_the_edge && fi.base.base.trace_broke_off {
                crate::blend::fillet_executive::session::note_trace_past_the_edge();
            }
            // quit with success when all FoundPoints have been processed
            break;
        };
        // bFoundAllPoints = FALSE: another iteration. On it, trace from that start
        // point in both directions (RanIntoACusp fix).
        st.trace.extend_before = true;
        // remove the current 1st start point - we've tried walking from it
        // (sTsectPnts.RemoveAt(0, ii)).
        st.tsect_pnts.drain(..ii);

        if fi.is_curr_fillet_touch_boundary() {
            // traced the fillet to a surface natural boundary: assume there were no
            // self intersections
            fi.set_self_intersect(false);

            // The newly created fillet touches the boundary edge of a base surface
            // (typically a G1-closed base surface). Trace again to create another
            // fillet.
            if ops.solver().extend_after {
                // Something strange happening, return ERROR
                return Err(fail(SolverFailure::TraceTouchesBoundaryAgain));
            }

            // no need to trace next start point in both directions
            st.trace.extend_before = false;
        } else {
            // The newly created fillet did not trace to surface end - probably a
            // surface cusp: step past where the solver stopped, insert a new TsectPnt
            // and re-trace.
            unmade.before_cusp_recovery()?;
            c4_cusp_recovery(ops, cx, st, fi)?;
        }
    }

    unmade.finish()
}

/// Not upstream (tangency-labs/solidcraft#16686): the trace's account of a flush that
/// could not make its fillet geometry (its surface not skinned, or its self-intersection
/// not smoothed). Such a flush returns before the geometry gets its surface, centre line
/// and rails; upstream only notes the solver's (sticky, never reset) status, and with
/// every point processed returns success, leaving the geometry without curves (or with
/// an earlier pass's) for later steps to dereference or merge.
///
/// Every pass flushes into the same geometry (the solver's last), so a later flush that
/// makes it overwrites it whole, as upstream: the failure is then spent. That is judged
/// on the intersector's own flags, not on the pass's outcome: a pass whose trace fails
/// skips its flush and can still return success, and a pass that flushes and then fails
/// (joining its curves) did make the geometry. The cusp recovery that follows a missed
/// point reads the geometry's centre line for where the pass ran into trouble, and while
/// a failure is pending that centre line is an earlier pass's, or missing: the next pass
/// would start from where an earlier pass stopped. So a pending failure is returned
/// before such a recovery, and at the end. After the boundary branch (no centre line
/// read) a later pass may still make the geometry. Two failures in a row (the boundary
/// branch between them): the latest is returned, as the one whose geometry is left.
#[derive(Debug, Default)]
struct UnmadeGeometry {
    /// The failure of the latest pass whose flush left the geometry unmade, until a
    /// later flush makes it.
    pending: Option<SolidError>,
}

impl UnmadeGeometry {
    /// After a pass: `unmade` and `made` are the intersector's flags (a flush could not
    /// make the geometry; a flush made it), `stat` the pass's outcome. A failed flush
    /// ends its pass, so with both flags the failure came last.
    fn after_pass(&mut self, unmade: bool, made: bool, stat: Result<()>) {
        if unmade {
            if let Err(e) = stat {
                self.pending = Some(e);
                return;
            }
        }
        if made {
            self.pending = None;
        }
    }

    /// Before the cusp recovery, which would read the unmade geometry's stale centre line.
    fn before_cusp_recovery(&mut self) -> Result<()> {
        self.pending.take().map_or(Ok(()), Err)
    }

    /// Once the passes are done.
    fn finish(self) -> Result<()> {
        self.pending.map_or(Ok(()), Err)
    }
}

/// The `RecordFilletError` message at :2103 and :2332.
const C4_RADIUS_TOO_LARGE: &str = "Offset surface intersection failed, probably radius too large";

/// :2242-2275: the index `ii >= 1` of the first point `DoPointIntersection` missed
/// (`m_dCurveParameter < 0.0`), if any. The first point is never checked.
fn c4_first_missed_point(
    store: &TsectStore,
    fillets: &FilletBrep,
    refs: &[TsRef],
) -> Result<Option<usize>> {
    for (ii, r) in refs.iter().enumerate().skip(1) {
        if store.get(fillets, *r)?.curve_parameter < 0.0 {
            return Ok(Some(ii));
        }
    }
    Ok(None)
}

/// :2384, `dNextT = dT + dSkipSize*(1.0+0.1*ii)`.
fn c4_next_t(t: f64, skip_size: f64, ii: u32) -> f64 {
    t + skip_size * (1.0 + 0.1 * f64::from(ii))
}

/// :2306-2466, the self-intersecting (cusp) branch of the trace loop: the end of the
/// last centre line dropped onto the filleted edge, then up to twenty growing skips
/// past it, each a guess point (`binormal_guess_point(.., half = false)`), `sDir`
/// set to the edge-use tangent, and `sm_FindFilletTsectPnt` into one point allocated
/// for the branch; the first success is put in front of `sTsectPnts` unless it lies
/// on a centre line already traced.
fn c4_cusp_recovery(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
    fi: &mut TraceIntersector<'_>,
) -> Result<()> {
    use super::p1::FilStatus;
    use crate::curve::curve::p1::GlobalPointSolveOptions;
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    crate::profile::profile_scope!(cx.k, "blend::solver::cusp_recovery");

    fi.set_self_intersect(true);

    // pCenterLine = GetLastFilletGeom()->GetCenterLineCurve()
    let last = ops.solver().last_fillet_geom()?;
    let end_pnt = match cx.fillets.geom(last)?.center_line_geometry() {
        // get centerline's endPoint - it's located very near a surface cusp
        Some(center_line) => {
            Some(center_line.evaluate_point(cx.k, center_line.natural_interval().max())?)
        }
        None => None,
    };
    let Some(end_pnt) = end_pnt else {
        // remember when none of fillet centerline curve has been stepped
        ops.solver_mut().set_status(FilStatus::SurfTracingFailure);
        crate::error::ignore_status(record_fillet_error(
            ops,
            cx,
            &st.store,
            &st.tsect_pnts,
            FilletErrorType::BadInt,
            C4_RADIUS_TOO_LARGE,
        ))?;
        return Err(fail(SolverFailure::NoCenterLineTraced));
    };

    // find closest filletEdge point to centerline end
    let solutions = st.edge_curve.global_point_solve::<NoObject>(
        cx.k,
        &st.ivl,
        SolverOperation::Minimize,
        end_pnt,
        st.trace.approx_tol_3d,
        SolutionRequested::Single,
        &GlobalPointSolveOptions::default(),
    )?;

    // expect 1 solution (it might be before or after the cusp section)
    let [solution] = solutions.as_slice() else {
        return Err(fail(SolverFailure::NoSingleCurveFoot {
            count: solutions.len(),
        }));
    };

    // dT = param at which last centerline step ran into trouble (probable cusp)
    let t = solution.start.param(0)?;

    // pick initial skip size
    let mut skip_size = 0.1 * st.ivl.length();
    if st.trace.reverse_tracing {
        skip_size *= -1.0;
    }

    // an additional TsectPnt which may or may not be added to sTsectPnts (always
    // kept in sDeletePnts)
    let new_pnt = st.store.alloc(TsectPnt::new());

    // for a sequence of bigger steps - try tracing the curve after the cusp region
    for ii in 0..20_u32 {
        let next_t = c4_next_t(t, skip_size, ii);
        if !st.ivl.contains_value(next_t, 0.0) {
            continue;
        }

        // Cross-sectional guess point from the surface offset (no 0.5 here, unlike
        // the G1-knot points)
        let [base1, base2] = &st.base_surfaces;
        let (pt, tangent) = binormal_guess_point(ops, cx, base1, next_t, false, None)?;

        // Adjust tracing direction
        st.trace.dir = tangent;

        // Solve the point on the cross-section plane
        let found = find_fillet_tsect_pnt(
            ops,
            cx.k,
            cx.target,
            base1,
            base2,
            pt,
            tangent,
            st.store.get_mut(cx.fillets, new_pnt)?,
        );
        match found {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
        }

        // gather all fillet centerlines made so far
        let mut curves: Vec<Curve> = Vec::new();
        for id in fillet_geom_ids(ops) {
            if let Some(center_line) = cx.fillets.geom(id)?.center_line_geometry() {
                curves.push(center_line.clone());
            }
        }

        // When new point is not on an existing centerline
        if !fi.base.base.is_point_on_curve(cx.k, pt, &curves, None)? {
            // use it to start the next segment of the fillet trace
            st.tsect_pnts.insert(0, new_pnt);
        }

        // break from sequence of bigger steps until we are past the cusp
        break;
    }

    Ok(())
}

#[cfg(test)]
mod tests_c4 {
    use super::*;
    use crate::curve::line::Line;
    use crate::nurbs::b_spline_surface::BSplineSurface;

    fn bilinear(p: [[f64; 3]; 4]) -> Surface {
        let [a, b, c, d] = p.map(Vec3::from);
        Surface::from(BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap())
    }

    fn surfaces() -> [Surface; 2] {
        [
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
            ]),
        ]
    }

    fn state(params: &[f64]) -> CalcState {
        let line = Line::from_points(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), 3);
        let pv = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)];
        let mut st = CalcState::new(
            Curve::from(line),
            Extent1d::from_min_max(0.0, 1.0),
            pv,
            pv,
            surfaces(),
            FilletGeomId(0),
            false,
        );
        for &t in params {
            let mut p = TsectPnt::new();
            p.curve_parameter = t;
            let r = st.store.alloc(p);
            st.tsect_pnts.push(r);
        }
        st
    }

    #[test]
    fn missed_point_skips_the_first_and_finds_the_first_negative() {
        let fillets = FilletBrep::new();
        let st = state(&[-1.0, 0.5, -BIG, 2.0, -3.0]);
        assert_eq!(
            c4_first_missed_point(&st.store, &fillets, &st.tsect_pnts).unwrap(),
            Some(2)
        );
        let st = state(&[-1.0, 0.0, 2.0]);
        assert_eq!(
            c4_first_missed_point(&st.store, &fillets, &st.tsect_pnts).unwrap(),
            None
        );
        let st = state(&[]);
        assert_eq!(
            c4_first_missed_point(&st.store, &fillets, &st.tsect_pnts).unwrap(),
            None
        );
        // a dangling handle is reported, not skipped
        assert!(
            c4_first_missed_point(&st.store, &fillets, &[TsRef::Local(0), TsRef::Local(9)])
                .is_err()
        );
    }

    const BIG: f64 = crate::math::BIG_DOUBLE;

    #[test]
    fn next_t_keeps_the_upstream_operation_order() {
        let (t, skip) = (0.3, -0.07);
        for ii in 0..20_u32 {
            let expected = t + skip * (1.0 + 0.1 * f64::from(ii));
            assert_eq!(c4_next_t(t, skip, ii).to_bits(), expected.to_bits());
        }
        assert_eq!(c4_next_t(1.0, 0.5, 0), 1.5);
    }

    #[test]
    fn trace_swaps_reversed_flags_then_defers_in_cusp_recovery() {
        use crate::blend::fillet_geom::p1::FilletGeom;

        let k = Kernel::default();
        let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
        solver.extend_before = true;
        solver.extend_after = false;
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let g = fillets.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        solver.fillet_geoms.push(g);
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = state(&[0.0, -1.0, 1.0]);
        st.trace.reverse_tracing = true;
        st.trace.extend_before = true;
        st.trace.extend_after = false;
        let s = surfaces();
        let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let mut fi: TraceIntersector<'_> =
            FilletIntersector::new(&k, &s[0], &d, &s[1], &d, None).unwrap();

        // DoPointIntersection fails on these unprepared points (a tracing failure, not
        // a return), point 1 stays missed, and the cusp recovery finds no centre line
        // on the last geometry: RecordFilletError's status is ignored, then
        // SM_ERR_NULL_POINTER.
        let e = c4_trace(&mut solver, &mut cx, &mut st, &mut fi).unwrap_err();
        assert_eq!(e, fail(SolverFailure::NoCenterLineTraced));
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        // bExtendBefore = m_bExtendAfter, then TRUE for the missed point;
        // bExtendAfter = m_bExtendBefore
        assert!(st.trace.extend_before);
        assert!(st.trace.extend_after);
        assert_eq!(
            solver.status,
            super::super::p1::FilStatus::SurfTracingFailure
        );
        // RemoveAt(0, 1)
        assert_eq!(st.tsect_pnts.len(), 2);
        assert!(fi.self_intersect());
    }

    /// tangency-labs/solidcraft#16686, two passes through `c4_trace`: the first pass's
    /// flush left its geometry unmade and point 1 is missed, so the next pass would start
    /// from the cusp recovery, which reads that geometry's (stale or missing) centre line.
    /// The trace fails with the first pass's error before the recovery runs.
    #[test]
    fn an_unmade_geometry_is_refused_before_the_cusp_recovery() {
        use crate::blend::fillet_geom::p1::FilletGeom;
        use crate::blend::fillet_intersector::FlushOutcome;

        let k = Kernel::default();
        let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
        solver.extend_before = true;
        solver.extend_after = false;
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let g = fillets.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
        solver.fillet_geoms.push(g);
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut st = state(&[0.0, -1.0, 1.0]);
        st.trace.reverse_tracing = true;
        st.trace.extend_before = true;
        st.trace.extend_after = false;
        let s = surfaces();
        let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        let mut fi: TraceIntersector<'_> =
            FilletIntersector::new(&k, &s[0], &d, &s[1], &d, None).unwrap();
        // as the first pass's flush would leave it
        fi.set_flush_outcome(FlushOutcome {
            unmade: true,
            made: false,
        });
        let e = c4_trace(&mut solver, &mut cx, &mut st, &mut fi).unwrap_err();
        // the pass's own error, not the recovery's missing centre line
        assert_ne!(e, fail(SolverFailure::NoCenterLineTraced));
        assert!(!e.is_unported_or_cancelled(), "{e:?}");
        // the missed point was dropped (RemoveAt(0, 1)), the recovery never ran
        assert_eq!(st.tsect_pnts.len(), 2);
        assert!(!fi.self_intersect());
    }

    /// The pass sequences of `UnmadeGeometry` (the coverage of the multi-pass cases: no
    /// `c4_trace` fixture here makes a pass that returns Ok without flushing, or a flush
    /// that succeeds). tangency-labs/solidcraft#16686: a failed flush is spent only when a later flush
    /// makes the geometry (each pass flushes into the same one), and is refused before a
    /// cusp recovery would read its stale centre line, or at the end.
    #[test]
    fn an_unmade_geometry_fails_unless_a_later_flush_makes_it() {
        let skin = || SolidError::blend_failed(OP, "skin");
        let skin2 = || SolidError::blend_failed(OP, "skin again");
        let traced = || SolidError::blend_failed(OP, "traced");
        // a failed flush, then a final pass whose flush makes the geometry: success
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, true, Ok(()));
        assert!(u.finish().is_ok());
        // a failed flush, then an Ok pass that never flushed (its trace failed): kept
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, false, Ok(()));
        assert_eq!(u.finish().unwrap_err(), skin());
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, false, Ok(()));
        assert_eq!(u.before_cusp_recovery().unwrap_err(), skin());
        // a failed flush, then a pass that flushes and fails later (joining): spent
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, true, Err(traced()));
        assert!(u.finish().is_ok());
        // a failed flush followed by a cusp recovery: refused before it
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        assert_eq!(u.before_cusp_recovery().unwrap_err(), skin());
        // fail, then a made geometry, then a cusp recovery: the recovery may run
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, true, Ok(()));
        assert!(u.before_cusp_recovery().is_ok());
        assert!(u.finish().is_ok());
        // two failed flushes in a row: the latest, whose geometry is left
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(true, false, Err(skin2()));
        assert_eq!(u.finish().unwrap_err(), skin2());
        // a flush made, then another failed in the same pass: the failure came last
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, true, Err(skin()));
        assert_eq!(u.finish().unwrap_err(), skin());
        // the last pass's flush fails after a good pass: refused
        let mut u = UnmadeGeometry::default();
        u.after_pass(false, true, Ok(()));
        u.after_pass(true, false, Err(skin()));
        assert_eq!(u.finish().unwrap_err(), skin());
        // a later tracing failure (no flush) does not spend it
        let mut u = UnmadeGeometry::default();
        u.after_pass(true, false, Err(skin()));
        u.after_pass(false, false, Err(traced()));
        assert_eq!(u.finish().unwrap_err(), skin());
        // tracing failures alone: success, as upstream
        let mut u = UnmadeGeometry::default();
        u.after_pass(false, false, Err(traced()));
        assert!(u.before_cusp_recovery().is_ok());
        assert!(u.finish().is_ok());
    }

    /// tangency-labs/solidcraft#16686, through `c4_trace`: with every point processed, a
    /// failed `DoPointIntersection` that left no unmade geometry is success, as upstream,
    /// and a failure status left by an earlier solve does not fail the trace; the pass's
    /// flush flags do (`tests/issue_16686_fillet_surface_not_skinned.rs` runs a real
    /// skinning failure).
    #[test]
    fn a_trace_fails_only_for_its_own_unmade_geometry() {
        use super::super::p1::FilStatus;
        use crate::blend::fillet_geom::p1::FilletGeom;

        // `flags`: the intersector's flush flags as the pass's flush would leave them
        let run = |status: FilStatus, flags: (bool, bool)| {
            let k = Kernel::default();
            let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
            solver.status = status;
            let mut target = Brep::new();
            let mut fillets = FilletBrep::new();
            let g = fillets.add_geom(FilletGeom::new(&k, None, FilletGeomType::Default).unwrap());
            solver.fillet_geoms.push(g);
            let mut cx = Cx {
                k: &k,
                target: &mut target,
                fillets: &mut fillets,
                solvers: GeometrySolvers::Indexed(&[]),
                error_info: None,
            };
            // no point missed: the loop ends after its first pass
            let mut st = state(&[0.0, 0.5, 1.0]);
            let s = surfaces();
            let d = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
            let mut fi: TraceIntersector<'_> =
                FilletIntersector::new(&k, &s[0], &d, &s[1], &d, None).unwrap();
            fi.set_flush_outcome(crate::blend::fillet_intersector::FlushOutcome {
                unmade: flags.0,
                made: flags.1,
            });
            let result = c4_trace(&mut solver, &mut cx, &mut st, &mut fi);
            (result, solver.status)
        };
        // a tracing failure that left no unmade geometry: success, as upstream
        let (result, status) = run(FilStatus::Unprocessed, (false, false));
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(status, FilStatus::SurfTracingFailure);
        // a stale failure status alone does not fail it
        let (result, status) = run(FilStatus::SurfSkinningFailure, (false, false));
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(status, FilStatus::SurfSkinningFailure);
        // the pass's flush left its geometry unmade: the trace fails with the pass's error
        let (result, _) = run(FilStatus::Unprocessed, (true, false));
        let (traced, _) = run(FilStatus::Unprocessed, (false, false));
        assert!(traced.is_ok());
        let error = result.unwrap_err();
        assert!(!error.is_unported_or_cancelled(), "{error:?}");
        // a flush that made it first, then the failing one: still fails
        assert!(run(FilStatus::Unprocessed, (true, true)).0.is_err());
        // a flush that made it: success
        assert!(run(FilStatus::Unprocessed, (false, true)).0.is_ok());
    }
}

// P4-CHUNK(C4) END

// =====================================================================================
// P4-CHUNK(C5) BEGIN: post-processing, SmFilletSolver.cpp:2470-2671
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :2470-2671: with one geometry and the split flag, `TopologySplit`, the rail and UV
/// curve copies, the `DropPoint` ladder, trims, the new start vertex and its rail
/// vertex uses, and the fillet surface split at the rail parameter; with several
/// geometries, `CalcCrossSection` of their cross-section edges and
/// `CalcBlendingGeom` of the blends; after a reversed trace, the rails' 3D and UV
/// curves, the centre line and the fillet surface reversed.
fn c5_post_process(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &mut CalcState,
) -> Result<()> {
    crate::profile::profile_scope!(cx.k, "blend::solver::post_process");
    // when just one filletGeom was created (no selfIntersections), see if we are
    // required to split FG
    if ops.solver().fillet_geoms.len() == 1 && st.split_original_fillet {
        c5_split_original_fillet(ops, cx, st)?;
    }

    // when more than one filletGeom was created (self intersections; also right
    // after the split above, as upstream)
    if ops.solver().fillet_geoms.len() > 1 {
        c5_self_intersection_patches(ops, cx)?;
    }

    // when trace was reversed (due to endPoint degeneracies) - restore output trace
    // directions
    if st.trace.reverse_tracing {
        c5_undo_reversal(ops, cx)?;
    }

    // all done
    Ok(())
}

/// :2473-2587: `TopologySplit` of geometry 0, the new geometry's rails (copies of
/// the old rails and their mate UV trim curves, trimmed at the split parameter), its
/// start vertex, and the fillet surface split in two at the rail-0 parameter.
fn c5_split_original_fillet(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    st: &CalcState,
) -> Result<()> {
    use crate::nurbs::b_spline_surface::SurfParamType;

    let geom0 = st.geom0;
    let new_geom = topology_split(&*ops, cx, geom0, FilletGeomType::Default)?;
    add_fillet_geom(ops, new_geom);
    let mut split_at_param = 0.0;

    // Setup rail curves for new FilletGeom
    for mm in 0..2usize {
        split_at_param = c5_split_rail(cx, st, new_geom, mm, split_at_param)?;
    }

    // Split fillet into two
    let (sur_l, sur_r) = {
        let fillet_surface = cx
            .fillets
            .geom(geom0)?
            .fillet_surface(None)?
            .ok_or_else(|| fail(SolverFailure::FilletGeomWithoutSurface { fillet_geom: geom0 }))?;
        fillet_surface.split_at(cx.k, split_at_param, SurfParamType::U)?
    };
    // delete pFilletSurface; m_pFilletSurface = SM_CAST_PTR(SmBSplineSurface, ..)
    cx.fillets
        .geom_mut(geom0)?
        .set_fillet_surface(c5_bspline_surface_cast(sur_l));
    cx.fillets
        .geom_mut(new_geom)?
        .set_fillet_surface(c5_bspline_surface_cast(sur_r));
    Ok(())
}

/// `SM_CAST_PTR(SmBSplineSurface, pSur)` of an owned surface: the surface when its kind
/// derives from `SmBSplineSurface`, else `None` (the half is then lost, as upstream).
fn c5_bspline_surface_cast(surface: Surface) -> Option<Surface> {
    is_bspline_surface(&surface).then_some(surface)
}

/// One pass `mm` of :2481-2571: copies rail `mm` of geometry 0 and its mate UV trim
/// curve onto the new geometry's rail, finds the split parameter on rail 0 (the
/// `DropPoint` ladder; rail 1 reuses rail 0's parameter), trims both rails, and moves
/// the new rail's start vertex to the split point. Returns `dSplitAtParam`.
fn c5_split_rail(
    cx: &mut Cx<'_>,
    st: &CalcState,
    new_geom: FilletGeomId,
    mm: usize,
    split_at_param: f64,
) -> Result<f64> {
    use crate::blend::fillet_geom::p1::{FilStatus, FilletEdgeType};
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::nurbs::b_spline_curve_n_lib::TrimMode;
    use crate::topology::{edge as edge_unit, vertex as vertex_unit, vertexuse as vu_unit};

    let mut split_at_param = split_at_param;
    let brep = cx.fillets.brep();
    let rail = cx
        .fillets
        .geom(st.geom0)?
        .rail(mm)
        .ok_or_else(|| invalid("split: geometry 0 has no rail"))?;
    // a trace can succeed without a flush (c4_trace), leaving geometry 0's rails as the
    // caller built them
    let rail_curve = edge_unit::curve(brep, rail)?.ok_or_else(rail_without_curve)?;
    let mut trim_ivl = rail_curve.natural_interval();
    let mut new_trim_ivl = trim_ivl;
    let prim_eu = eu::primary_edgeuse(brep, rail)?
        .ok_or_else(|| invalid("split: rail without primary edge use"))?;
    let mate_eu =
        eu::mate(brep, prim_eu)?.ok_or_else(|| invalid("split: rail edge use without mate"))?;
    let uv_curve = eu::uv_trim_curve_pointer(brep, mate_eu)?.ok_or_else(|| {
        fail(SolverFailure::RailMateWithoutUvCurve {
            fillet_geom: st.geom0,
            side: mm,
        })
    })?;
    let new_rail = cx
        .fillets
        .geom(new_geom)?
        .rail(mm)
        .ok_or_else(|| invalid("split: new geometry has no rail"))?;
    let new_prim_eu = eu::primary_edgeuse(brep, new_rail)?
        .ok_or_else(|| invalid("split: new rail without primary edge use"))?;
    let new_mate_eu = eu::mate(brep, new_prim_eu)?;

    // Copy the original rail curve and UVTrimCurve
    let new_rail_curve = rail_curve.copy(cx.k)?;
    let new_rail_uv_curve = uv_curve.copy(cx.k)?;

    // Set NewRail->Curve = RailCurveCopy (TRUE = delete preExisting Edge->Curve;
    // side effect: the new rail's edge uses lose their UV trim curves)
    crate::blend::fillet_geom::p1::set_rail_curve(cx.fillets.brep_mut(), new_rail, new_rail_curve)?;
    // pNewRailCurve->SetOwner(pNewRail): owner identities are not modelled here

    // Set NewRail->UVTrimCurve = Rail->UVTrimCurveCopy
    let new_mate_eu =
        new_mate_eu.ok_or_else(|| invalid("split: new rail edge use without mate"))?;
    cx.fillets
        .set_edgeuse_uv_curve(new_mate_eu, Some(new_rail_uv_curve), true, true)?;

    // SM_USE_OLDTOL
    let rail_tol = edge_unit::tolerance(cx.fillets.brep(), rail)?;
    edge_unit::set_tolerance(cx.fillets.brep_mut(), new_rail, rail_tol, true, true)?;

    let split_ref = st
        .split_tsect_pnt
        .ok_or_else(|| invalid("split: pSplitTsectPnt is NULL"))?;
    let split_pnt = st.store.get(cx.fillets, split_ref)?.clone();
    let uv = split_pnt.uv_pos(if mm == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    });
    let pnt = if mm == 0 {
        let pnt = st.base_surfaces[0].evaluate_point(cx.k, uv)?;
        // Find the split-at parameter (i.e. -u) of the fillet
        let rail_curve = edge_unit::curve(cx.fillets.brep(), rail)?.ok_or_else(|| {
            SolidError::blend_null_defect(
                OP,
                "the first read of this rail in this call returned a curve, and nothing since \
                 removed it",
            )
        })?;
        split_at_param = c5_drop_split_param(
            cx.k,
            rail_curve,
            &trim_ivl,
            pnt,
            st.trace.approx_tol_3d,
            split_at_param,
        )?;
        pnt
    } else {
        st.base_surfaces[1].evaluate_point(cx.k, uv)?
    };

    // fork 66b02de passes this on (SER)
    trim_ivl.set_min_max(trim_ivl.min(), split_at_param)?;
    cx.fillets
        .brep_mut()
        .edge_mut(rail)?
        .curve
        .as_mut()
        .ok_or_else(|| {
            SolidError::blend_null_defect(
                OP,
                "the first read of this rail in this call returned a curve, and nothing since \
                 removed it",
            )
        })?
        .trim(cx.k, &mut trim_ivl, TrimMode::Notify)?; // may snap sIvl by tol to existing knots

    // fork 66b02de passes this on (SER)
    new_trim_ivl.set_min_max(split_at_param, new_trim_ivl.max())?;
    cx.fillets
        .brep_mut()
        .edge_mut(new_rail)?
        .curve
        .as_mut()
        .ok_or_else(|| {
            SolidError::blend_null_defect(OP, "the rail the split just built has no curve")
        })?
        .trim(cx.k, &mut new_trim_ivl, TrimMode::Notify)?; // may snap sIvl by tol to existing knots

    let new_vert = vertex_unit::edge_start_vertex(cx.fillets.brep(), new_rail)?
        .ok_or_else(|| invalid("split: new rail without start vertex"))?;
    cx.fillets.set_vertex_point(new_vert, pnt)?;
    cx.fillets
        .fillet_vertex_mut(new_vert)?
        .set_status(FilStatus::Processed);
    let vus = vertex_unit::vertexuses(cx.fillets.brep(), new_vert)?;
    for vu in vus {
        let b = cx.fillets.brep();
        let vu_eu = vu_unit::edgeuse(b, vu)?
            .ok_or_else(|| invalid("split: vertex use without edge use"))?;
        let e = eu::edge(b, vu_eu)?.ok_or_else(|| invalid("split: edge use without edge"))?;
        if cx.fillets.fillet_edge(e)?.fillet_edge_type() != FilletEdgeType::Rail {
            continue;
        }
        cx.fillets
            .fillet_vertexuse_mut(vu)?
            .set_tsect_pnt(&split_pnt);
    }
    Ok(split_at_param)
}

/// :2520-2551: `pRailCurve->DropPoint(sTrimIvl, sPnt, NULL, dDroppingTol, NULL, ..)`
/// (default `SM_SO_MINIMIZE`) with the dropping tolerance `tol`, then `10*tol`, then
/// `20*tol` (the double loop counter runs 10, 20, 30; the tolerance is updated after
/// each drop, so `30*tol` is never used). Returns the last dropped parameter
/// (`dSplitAtParam`, which every drop writes); `SM_ERR` when no drop succeeds.
fn c5_drop_split_param(
    k: &Kernel,
    rail_curve: &Curve,
    trim_ivl: &Extent1d,
    pnt: Point3,
    approx_tol_3d: f64,
    split_at_param: f64,
) -> Result<f64> {
    use crate::geom::global_solver::SolverOperation;

    let mut split_at_param = split_at_param;
    let mut dropping_tol = approx_tol_3d;
    let mut success = false;
    let mut scale = 10.0;
    while scale < 39.0 {
        let dropped = rail_curve.drop_point(
            k,
            trim_ivl,
            pnt,
            None,
            dropping_tol,
            None,
            SolverOperation::Minimize,
        )?;
        success = dropped.success;
        split_at_param = dropped.parameter;
        dropping_tol = approx_tol_3d * scale;
        if success {
            break;
        }
        scale += 10.0;
    }
    if !success {
        return Err(fail(SolverFailure::SplitPointDoesNotDropOnRail {
            tol: approx_tol_3d,
        }));
    }
    Ok(split_at_param)
}

/// :2590-2627: `CalcCrossSection` of every `SM_FE_CROSS_SECTION` edge of the
/// `SM_FG_DEFAULT` geometries, then `CalcBlendingGeom` of the `SM_FG_BLENDS` ones.
fn c5_self_intersection_patches(ops: &mut dyn FilletSolverOps, cx: &mut Cx<'_>) -> Result<()> {
    use crate::blend::fillet_geom::p1::FilletEdgeType;

    // Self-intersection cases
    for g in fillet_geom_ids(ops) {
        if cx.fillets.geom(g)?.fillet_geom_type() == FilletGeomType::Default {
            // Calculate fillet edges of type SM_FE_CROSS_SECTION
            let mut fg_edges = Vec::new();
            cx.fillets.geom(g)?.fillet_edges(&mut fg_edges);
            for e in fg_edges {
                if cx.fillets.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::CrossSection {
                    calc_cross_section(ops, cx, e)?;
                }
            }
        }
    }

    for g in fillet_geom_ids(ops) {
        if cx.fillets.geom(g)?.fillet_geom_type() == FilletGeomType::Blends {
            // Calculate the surface for blending patch
            calc_blending_geom(&*ops, cx, g)?;
        }
    }
    Ok(())
}

/// :2630-2662: reverses every geometry's rails (3D curve, and the mate UV trim curve
/// over the 3D curve's new interval), centre line and fillet surface (`Reverse(U)`).
fn c5_undo_reversal(ops: &mut dyn FilletSolverOps, cx: &mut Cx<'_>) -> Result<()> {
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::topology::edge as edge_unit;

    // Reverse the fillet surface & rails
    for g in fillet_geom_ids(ops) {
        for kk in 0..2usize {
            let rail = cx
                .fillets
                .geom(g)?
                .rail(kk)
                .ok_or_else(|| invalid("reverse: geometry has no rail"))?;
            let b = cx.fillets.brep();
            let rail_curve = edge_unit::curve(b, rail)?.ok_or_else(rail_without_curve)?;
            if bspline_curve_cast(rail_curve).is_none() {
                return Err(fail(SolverFailure::RailNotBSpline {
                    fillet_geom: g,
                    side: kk,
                    kind: rail_curve.type_string(),
                }));
            }
            let prim_eu = eu::primary_edgeuse(b, rail)?
                .ok_or_else(|| invalid("reverse: rail without primary edge use"))?;
            let mate_eu = eu::mate(b, prim_eu)?
                .ok_or_else(|| invalid("reverse: rail edge use without mate"))?;
            // pMateEU->GetOrCreateUVTrimCurve(pUVCurve) (defaults): status ignored upstream; the
            // curve attached to the edge use or its mate is reversed in place
            // fork 66b02de passes this on (SER)
            edgeuse_p3::get_or_create_uv_trim_curve(
                cx.k,
                cx.fillets.brep_mut(),
                mate_eu,
                false,
                false,
                true,
            )?
            .status?;
            let (uv_curve, uv_owner) = eu::uv_trim_curve(cx.fillets.brep(), mate_eu)?;
            let (Some(_), Some(uv_owner)) = (uv_curve, uv_owner) else {
                return Err(SolidError::blend_null_defect(
                    OP,
                    "a rail edge use's mate has no uv trim curve after one was fetched or made",
                ));
            };
            let k = cx.k;
            let b = cx.fillets.brep_mut();
            let curve_3d = b.edge_mut(rail)?.curve.as_mut().ok_or_else(|| {
                SolidError::blend_null_defect(
                    OP,
                    "the rail's curve is gone after it was checked to be a B-spline: fetching \
                     the mate's uv trim curve changes no 3D curve",
                )
            })?;
            let mut ivl1 = curve_3d.natural_interval();
            ivl1 = curve_3d.reverse_parameterization(k, &ivl1)?;
            let uv_curve = b
                .edgeuse_mut(uv_owner)?
                .uv_trim_curve
                .as_mut()
                .ok_or_else(|| {
                    SolidError::blend_null_defect(
                        OP,
                        "the edge use found holding the rail's uv trim curve has none",
                    )
                })?;
            uv_curve.reverse_parameterization(k, &ivl1)?;
        }

        let k = cx.k;
        let geom = cx.fillets.geom_mut(g)?;
        if geom.center_line_curve.is_none() {
            return Err(fail(SolverFailure::FilletGeomWithoutCenterLine {
                fillet_geom: g,
            }));
        }
        if !geom.has_fillet_surface() {
            return Err(fail(SolverFailure::FilletGeomWithoutSurface {
                fillet_geom: g,
            }));
        }
        if let Some(center_line) = geom.center_line_curve.as_mut() {
            let ivl2 = center_line.natural_interval();
            center_line.reverse_parameterization(k, &ivl2)?;
        }
        if let Some(fillet_surf) = geom.fillet_surface_mut(None)? {
            fillet_surf.reverse(k, SurfParamType::U)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests_c5 {
    use super::*;
    use crate::blend::fillet_geom::p1::{
        FilletEdgeType, FilletEdgeuse, FilletGeom, FilletVertex, FilletVertexuse,
    };
    use crate::error::SM_ERR_NULL_POINTER;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as NurbSurface;
    use crate::topology::{Edgeuse, Vertexuse, VertexuseOwner};

    fn line_bspline(a: Point3, b: Point3) -> BSplineCurve {
        let nurb = NurbCurve::new(
            vec![
                CPoint::new(a.x, a.y, a.z, NOW),
                CPoint::new(b.x, b.y, b.z, NOW),
            ],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        BSplineCurve::from_nurb(nurb, 3, false)
    }

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(line_bspline(a, b))
    }

    /// A cubic-by-linear strip over `[0,1] x [0,1]`, x from 0 to 3, y from 0 to 2.
    fn strip() -> Surface {
        let net = (0..4)
            .map(|i| {
                let x = f64::from(i);
                vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 2.0, 0.0, NOW)]
            })
            .collect();
        let nurb = NurbSurface::new(
            net,
            3,
            1,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// A rail from `(0,y,0)` to `(1,y,0)` with two edge uses (same, opposite) and
    /// their vertex uses; the mate of the primary edge use holds a UV trim curve.
    /// Returns the rail and that mate.
    fn add_rail(k: &Kernel, fb: &mut FilletBrep, y: f64) -> (EdgeId, EdgeuseId) {
        let p0 = Point3::new(0.0, y, 0.0);
        let p1 = Point3::new(1.0, y, 0.0);
        let v0 = fb.brep_mut().add_vertex(p0).unwrap();
        let v1 = fb.brep_mut().add_vertex(p1).unwrap();
        fb.insert_fillet_vertex(v0, FilletVertex::new(k, None));
        fb.insert_fillet_vertex(v1, FilletVertex::new(k, None));
        let e = fb.new_fillet_edge(v0, v1, None).unwrap();
        fb.fillet_edge_mut(e)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::Rail);
        let mut uses = Vec::new();
        for (v, o) in [(v0, OrientType::Same), (v1, OrientType::Opposite)] {
            let b = fb.brep_mut();
            let e_u = b.add_edgeuse_record(Edgeuse::default()).unwrap();
            let vu = b.add_vertexuse_record(Vertexuse::default()).unwrap();
            b.edgeuse_mut(e_u).unwrap().edge = Some(e);
            b.edgeuse_mut(e_u).unwrap().orientation = o;
            b.edgeuse_mut(e_u).unwrap().vertexuse = Some(vu);
            b.vertexuse_mut(vu).unwrap().vertex = Some(v);
            b.vertexuse_mut(vu).unwrap().owner = VertexuseOwner::Edgeuse(Some(e_u));
            b.vertex_mut(v).unwrap().vertexuses.push(vu);
            b.edge_mut(e).unwrap().edgeuses.push(e_u);
            fb.insert_fillet_edgeuse(e_u, FilletEdgeuse::default());
            fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
            uses.push(e_u);
        }
        fb.brep_mut().edge_mut(e).unwrap().curve = Some(line(p0, p1));
        let mate_eu = eu::mate(fb.brep(), uses[0]).unwrap().unwrap();
        assert_eq!(mate_eu, uses[1]);
        fb.brep_mut().edgeuse_mut(mate_eu).unwrap().uv_trim_curve =
            Some(line(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)));
        (e, mate_eu)
    }

    struct Fixture {
        k: Kernel,
        fb: FilletBrep,
        g: FilletGeomId,
        rails: [EdgeId; 2],
        mates: [EdgeuseId; 2],
        solver: FilletSolver,
        target: Brep,
        st: CalcState,
    }

    impl Fixture {
        fn new() -> Self {
            let k = Kernel::default();
            let mut fb = FilletBrep::new();
            let (r0, m0) = add_rail(&k, &mut fb, 0.0);
            let (r1, m1) = add_rail(&k, &mut fb, 1.0);
            let mut geom = FilletGeom::new(&k, None, FilletGeomType::Default).unwrap();
            geom.rails = [Some(r0), Some(r1)];
            geom.center_line_curve =
                Some(line_bspline(Point3::new(0.0, 0.5, 0.5), Point3::new(1.0, 0.5, 0.5)).into());
            geom.set_fillet_surface(Some(strip()));
            let g = fb.add_geom(geom);

            let mut target = Brep::new();
            let tv0 = target.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
            let tv1 = target.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
            target.add_edge(tv0, tv1).unwrap();
            let st = CalcState::new(
                line(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)),
                Extent1d::from_raw(0.0, 1.0),
                [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
                [Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
                [strip(), strip()],
                g,
                false,
            );
            let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
            solver.fillet_geoms = vec![g];
            Self {
                k,
                fb,
                g,
                rails: [r0, r1],
                mates: [m0, m1],
                solver,
                target,
                st,
            }
        }

        fn run(&mut self) -> Result<()> {
            let mut cx = Cx {
                k: &self.k,
                target: &mut self.target,
                fillets: &mut self.fb,
                solvers: GeometrySolvers::Indexed(&[]),
                error_info: None,
            };
            c5_post_process(&mut self.solver, &mut cx, &mut self.st)
        }

        fn rail_start(&self, i: usize) -> Point3 {
            let c = self
                .fb
                .brep()
                .edge(self.rails[i])
                .unwrap()
                .curve
                .as_ref()
                .unwrap();
            c.evaluate_point(&Kernel::default(), c.natural_interval().min())
                .unwrap()
        }

        fn uv_start(&self, i: usize) -> Point3 {
            let c = self
                .fb
                .brep()
                .edgeuse(self.mates[i])
                .unwrap()
                .uv_trim_curve
                .as_ref()
                .unwrap();
            c.evaluate_point(&Kernel::default(), c.natural_interval().min())
                .unwrap()
        }

        fn centre_start(&self) -> Point3 {
            let c = self.fb.geom(self.g).unwrap().center_line_curve().unwrap();
            c.evaluate_point(c.natural_interval().min()).unwrap()
        }

        fn surface_at(&self, uv: Point2) -> Point3 {
            self.fb
                .geom(self.g)
                .unwrap()
                .fillet_surface(None)
                .unwrap()
                .unwrap()
                .evaluate_point(&Kernel::default(), uv)
                .unwrap()
        }

        /// A second geometry of `geom_type` in `m_vFilletGeoms`.
        fn add_geom(&mut self, geom_type: FilletGeomType) -> FilletGeomId {
            let g = self
                .fb
                .add_geom(FilletGeom::new(&self.k, None, geom_type).unwrap());
            self.solver.fillet_geoms.push(g);
            g
        }
    }

    fn assert_close(a: Point3, b: Point3) {
        assert!((a - b).length() < 1.0e-12, "{a:?} != {b:?}");
    }

    #[test]
    fn single_geometry_without_split_or_reversal_changes_nothing() {
        let mut f = Fixture::new();
        f.run().unwrap();
        assert_close(f.rail_start(0), Point3::new(0.0, 0.0, 0.0));
        assert_close(f.rail_start(1), Point3::new(0.0, 1.0, 0.0));
        assert_close(f.uv_start(0), Point3::new(0.0, 0.0, 0.0));
        assert_close(f.centre_start(), Point3::new(0.0, 0.5, 0.5));
        assert_close(
            f.surface_at(Point2::new(0.0, 0.25)),
            Point3::new(0.0, 0.5, 0.0),
        );
        assert_eq!(f.solver.fillet_geoms.len(), 1);
    }

    #[test]
    fn reversed_trace_reverses_rails_uv_curves_centre_line_and_surface() {
        let mut f = Fixture::new();
        f.st.trace.reverse_tracing = true;
        f.run().unwrap();
        for (i, y) in [(0, 0.0), (1, 1.0)] {
            assert_close(f.rail_start(i), Point3::new(1.0, y, 0.0));
            assert_close(f.uv_start(i), Point3::new(1.0, 0.0, 0.0));
        }
        assert_close(f.centre_start(), Point3::new(1.0, 0.5, 0.5));
        assert_close(
            f.surface_at(Point2::new(0.0, 0.25)),
            Point3::new(3.0, 0.5, 0.0),
        );
    }

    #[test]
    fn reversed_trace_reverses_rails_before_the_centre_line_check() {
        let mut f = Fixture::new();
        f.st.trace.reverse_tracing = true;
        f.fb.geom_mut(f.g).unwrap().center_line_curve = None;
        let e = f.run().unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::FilletGeomWithoutCenterLine { fillet_geom: f.g })
        );
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_close(f.rail_start(0), Point3::new(1.0, 0.0, 0.0));
        assert_close(
            f.surface_at(Point2::new(0.0, 0.25)),
            Point3::new(0.0, 0.5, 0.0),
        );
    }

    #[test]
    fn reversed_trace_returns_a_failed_uv_trim_curve_creation() {
        let mut f = Fixture::new();
        f.st.trace.reverse_tracing = true;
        f.fb.brep_mut()
            .edgeuse_mut(f.mates[0])
            .unwrap()
            .uv_trim_curve = None;
        // the creation's status is passed on (fork 66b02de `SER`, WR-661; upstream
        // ignores it and fails later at NER(pUVCurve)): the edge use has no face use
        let e = f.run().unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER), "{e:?}");
        assert!(
            matches!(
                e.failure().map(|f| &f.reason),
                Some(crate::error::Reason::Topology(
                    crate::error::topology::TopologyFailure::EdgeUseNotOnFace
                ))
            ),
            "{e:?}"
        );
    }

    #[test]
    fn reversed_trace_rejects_a_rail_edge_without_a_curve() {
        let mut f = Fixture::new();
        f.st.trace.reverse_tracing = true;
        f.fb.brep_mut().edge_mut(f.rails[1]).unwrap().curve = None;
        let e = f.run().unwrap_err();
        assert_eq!(e, rail_without_curve());
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
    }

    #[test]
    fn split_flag_with_one_geometry_reaches_topology_split() {
        let mut f = Fixture::new();
        f.st.split_original_fillet = true;
        // TopologySplit (blend.fillet_geom_p3) needs the geometry's solver, which the
        // fixture's geometry does not name (a caller's set-up): SM_ERR_NULL_POINTER
        let e = f.run().unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::FilletGeomWithoutSolver { fillet_geom: f.g })
        );
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER), "{e:?}");
    }

    /// A trace can succeed without a flush, so geometry 0's rails reach the split as the
    /// caller built them: a rail without a curve, or a mate without a uv trim curve, is
    /// the caller's set-up (`InvalidInput`), status `SM_ERR_NULL_POINTER`.
    #[test]
    fn split_rail_rejects_a_callers_rail_without_curve_or_uv_curve() {
        let mut f = Fixture::new();
        f.fb.brep_mut().edge_mut(f.rails[1]).unwrap().curve = None;
        let mut cx = Cx {
            k: &f.k,
            target: &mut f.target,
            fillets: &mut f.fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let e = c5_split_rail(&mut cx, &f.st, f.g, 1, 0.0).unwrap_err();
        assert_eq!(e, rail_without_curve());
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));

        let mut f = Fixture::new();
        f.fb.brep_mut()
            .edgeuse_mut(f.mates[0])
            .unwrap()
            .uv_trim_curve = None;
        let mut cx = Cx {
            k: &f.k,
            target: &mut f.target,
            fillets: &mut f.fb,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let e = c5_split_rail(&mut cx, &f.st, f.g, 0, 0.0).unwrap_err();
        assert_eq!(
            e,
            fail(SolverFailure::RailMateWithoutUvCurve {
                fillet_geom: f.g,
                side: 0,
            })
        );
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
    }

    #[test]
    fn split_flag_with_two_geometries_is_skipped() {
        let mut f = Fixture::new();
        f.st.split_original_fillet = true;
        f.add_geom(FilletGeomType::Default);
        f.run().unwrap();
    }

    #[test]
    fn self_intersection_patches_cross_sections_then_blends() {
        // default geometries without cross-section edges: nothing to do
        let mut f = Fixture::new();
        f.add_geom(FilletGeomType::Default);
        f.run().unwrap();

        // a blends geometry: CalcBlendingGeom (the fixture's geometry has no
        // GetFilletSolver(): NER). The geometry is in the caller's fillet B-rep, so the
        // missing solver link is the caller's set-up (#19811): InvalidInput, not a
        // defect, status kept
        let mut f = Fixture::new();
        f.add_geom(FilletGeomType::Blends);
        let e = f.run().unwrap_err();
        assert_eq!(
            (
                e.operation(),
                e.kind() == crate::error::ErrorKind::InvalidInput && !e.is_defect(),
                e.upstream_status()
            ),
            (
                "blend::fillet_geom::p4::FilletBrep::calc_blending_geom",
                true,
                Some(SM_ERR_NULL_POINTER)
            )
        );

        // a cross-section edge of a default geometry comes first: CalcCrossSection
        let mut f = Fixture::new();
        f.add_geom(FilletGeomType::Blends);
        let rail = f.rails[0];
        f.fb.fillet_edge_mut(rail)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::CrossSection);
        f.fb.geom_mut(f.g).unwrap().edges.push(rail);
        // CalcCrossSection (blend.fillet_geom_p5) runs: the edge has no original face,
        // a defect with its reason (#15034) that keeps SM_ERR_NULL_POINTER (#13790)
        let e = f.run().unwrap_err();
        assert_eq!(
            (e.operation(), e.blend_failure()),
            (
                "blend::fillet_geom::p5::FilletBrep::calc_cross_section",
                Some(&BlendFailure::Defect {
                    why: crate::blend::fillet_geom::p5::FE_NO_ORIGINAL_FACE
                })
            )
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));

        // a cross-section edge of a blends geometry is not calculated
        let mut f = Fixture::new();
        let g2 = f.add_geom(FilletGeomType::CliffRollover);
        let rail = f.rails[0];
        f.fb.fillet_edge_mut(rail)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::CrossSection);
        f.fb.geom_mut(g2).unwrap().edges.push(rail);
        f.run().unwrap();
    }

    #[test]
    fn drop_ladder_returns_the_rail_parameter() {
        let k = Kernel::default();
        let rail = line(Point3::new(0.0, 0.0, 0.0), Point3::new(4.0, 0.0, 0.0));
        let ivl = rail.natural_interval();
        let t =
            c5_drop_split_param(&k, &rail, &ivl, Point3::new(1.0, 0.5, 0.0), 1.0e-5, 0.0).unwrap();
        assert!((t - 0.25).abs() < 1.0e-12, "{t}");
    }

    #[test]
    fn bspline_surface_cast_keeps_bspline_kinds() {
        assert!(c5_bspline_surface_cast(strip()).is_some());
    }
}

// P4-CHUNK(C5) END

// =====================================================================================
// P4-CHUNK(C6) BEGIN: ComputePointValues, SmFilletSolver.cpp:3544-3768
// (chunk-local imports go inside the functions: never edit the shared `use` block)
// =====================================================================================

/// :3544-3768, the whole body of `ComputePointValues` (see
/// [`FilletSolver::compute_point_values`]). The step is
/// `if tangent { 1.0e-3 } else { 1.0e-5 }`, chosen for each point.
fn c6_compute_point_values(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    mut brep: Option<&mut Brep>,
    uv_values: [Point2; 2],
    uv_domain1: &Extent2d,
    uv_domain2: &Extent2d,
    curve_trace_direction: f64,
    point: &mut TsectPnt,
    previous: Option<&TsectPnt>,
) -> Result<()> {
    use super::p1::compute_uv_vectors;
    use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex};
    use crate::math::{EFF_ZERO_RAD, EFF_ZERO_SQ};

    // :3557 set the surface positions, tangents, normals and the tangent plane angle
    FilletSolver::compute_surface_values(k, ops, uv_values, point)?;

    // :3568 intersection curve tangent: (SrfNorm(0) * SrfNorm(1)) * dCurveTraceDirection
    *point.crv_deriv_mut() = point
        .srf_norm(SrfIndex::First)
        .cross(point.srf_norm(SrfIndex::Second))
        * curve_trace_direction;

    // :3571 surfaces tangent to within tolerance. Not upstream (#31466): with a previous
    // point, normals parallel to within `EFF_ZERO_RAD` (1e-4 deg) count too. Their cross
    // product there is rounding noise, not the tangent: at a node, such as the start of a
    // trace on a vertex where two faces touch, its direction is any between the crossing
    // branches. The previous point's tangent and the finite differences along it pick the
    // branch.
    let tangent_within_tolerance = point.crv_deriv().length_squared() < 10000.0 * EFF_ZERO_SQ
        || (previous.is_some() && point.tangent_plane_angle_rad < EFF_ZERO_RAD);
    if tangent_within_tolerance {
        point.point_type = IntersectionPointType::TangentPoint;
        match previous {
            // use the previous point's curve tangent
            Some(prev) => *point.crv_deriv_mut() = prev.crv_deriv(),
            None => return Ok(()),
        }
    }

    // :3588 SER(CrvDeriv().Unitize())
    c6_unitize(point.crv_deriv_mut())?;

    // :3596 finite differences for variable radii or at a surface/surface tangency
    if ops.offset_radii_can_change()? || point.point_type == IntersectionPointType::TangentPoint {
        // :3600
        compute_uv_vectors(point)?;

        // :3604 static double sdStaticStep = TANGENT ? 1e-3 : 1e-5: upstream sets it once
        // per process; here it is this point's own (ND-3)
        let mut step = if point.point_type == IntersectionPointType::TangentPoint {
            1.0e-3
        } else {
            1.0e-5
        };

        // :3615 forward step (StepSolve may shorten `dStep`, passed by reference)
        let mut step_forw = TsectPnt::new();
        // bFoundForw, bClipped, bBoundaryHit
        let mut flags = StepSolveFlags::default();
        step_solve(
            ops,
            k,
            brep.as_deref_mut(),
            point,
            &mut step,
            uv_domain1,
            uv_domain2,
            &mut flags,
            &mut step_forw,
        )?;
        let mut found_forw = flags.found_answer;

        // :3619 bigger step in the small-step case, into the same `sStepForw`; upstream
        // passes `dStep` again, not `dBigStep`, and so repeats the failed solve (WR-456)
        if !found_forw && step < 1.0e-4 {
            let big_step = 1.0e-3;
            let mut big = big_step;
            step_solve(
                ops,
                k,
                brep.as_deref_mut(),
                point,
                &mut big,
                uv_domain1,
                uv_domain2,
                &mut flags,
                &mut step_forw,
            )?;
            found_forw = flags.found_answer;
            if found_forw {
                step = big_step;
            }
        }

        // :3629 surface points before the next StepSolve changes the offsets
        let mut forw_pts = if found_forw {
            let p0 = offset_evaluate_point(k, ops, 0, step_forw.uv_pos(SrfIndex::First))?;
            let p1 = offset_evaluate_point(k, ops, 1, step_forw.uv_pos(SrfIndex::Second))?;
            Some((p0, p1))
        } else {
            None
        };

        // At a surface tangency where a NURBS face meets an analytic face within B-rep
        // tolerance, a tiny gap of order `approx_tol_3d` opens a hyperbola gap of width
        // `sqrt(2 R gap)` around the pinch vertex. A 1e-3 step smaller than that gap misses
        // the real branch and can land on a linear surface extension past the boundary; grow
        // the step until the stepped chord stays close to `step` along the seed direction.
        if point.point_type == IntersectionPointType::TangentPoint {
            let seed_dir = point.crv_deriv();
            let on_branch = |pts: Option<(Point3, Point3)>, s: f64| -> bool {
                let Some((p0, p1)) = pts else {
                    return false;
                };
                if !s.is_finite() || s <= 0.0 {
                    return false;
                }
                let d = (p0 + p1) / 2.0 - point.crv_pos();
                let len = d.length();
                len > 0.5 * s && len < 1.5 * s && d.dot(seed_dir) > 0.8 * len
            };
            if !on_branch(forw_pts, step) {
                for try_step in [1.0e-2, 5.0e-2, 1.0e-1] {
                    if try_step <= step {
                        continue;
                    }
                    let mut s_try = try_step;
                    let mut cand = TsectPnt::new();
                    let mut cand_flags = StepSolveFlags::default();
                    // Optional probes must not abort before remaining steps or the backward solve
                    // run; only unported/cancellation errors propagate.
                    match step_solve(
                        ops,
                        k,
                        brep.as_deref_mut(),
                        point,
                        &mut s_try,
                        uv_domain1,
                        uv_domain2,
                        &mut cand_flags,
                        &mut cand,
                    ) {
                        Ok(()) if cand_flags.found_answer => {
                            let eval_pair = (
                                offset_evaluate_point(k, ops, 0, cand.uv_pos(SrfIndex::First)),
                                offset_evaluate_point(k, ops, 1, cand.uv_pos(SrfIndex::Second)),
                            );
                            let (p0, p1) = match eval_pair {
                                (Ok(p0), Ok(p1)) => (p0, p1),
                                (Err(e), _) | (_, Err(e)) if e.is_unported_or_cancelled() => {
                                    return Err(e);
                                }
                                _ => continue,
                            };
                            if on_branch(Some((p0, p1)), s_try) {
                                step = s_try;
                                step_forw = cand;
                                flags = cand_flags;
                                found_forw = true;
                                forw_pts = Some((p0, p1));
                                break;
                            }
                        }
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Ok(()) | Err(_) => {}
                    }
                }
            }
        }

        // :3640 backward step
        step = -step;
        let mut step_back = TsectPnt::new();
        // bFoundBack (a new local), and the same bClipped, bBoundaryHit
        let mut back_flags = StepSolveFlags {
            found_answer: false,
            ..flags
        };
        step_solve(
            ops,
            k,
            brep,
            point,
            &mut step,
            uv_domain1,
            uv_domain2,
            &mut back_flags,
            &mut step_back,
        )?;
        let found_back = back_flags.found_answer;

        let back_pts = if found_back {
            let p0 = offset_evaluate_point(k, ops, 0, step_back.uv_pos(SrfIndex::First))?;
            let p1 = offset_evaluate_point(k, ops, 1, step_back.uv_pos(SrfIndex::Second))?;
            Some((p0, p1))
        } else {
            None
        };

        // :3664 central difference, or one-sided at a domain end. Not upstream (WR-595): a
        // tangent point, where the intersection curve ends or branches, takes the forward
        // step alone when it found one (`bFoundForw && bFoundBack && !bTangentPoint`).
        let tangent_point = point.point_type == IntersectionPointType::TangentPoint;
        // Not upstream (tangency-labs/solidcraft#40741): a neighbour lies in the plane one step
        // along the seed direction. On a whole rim the step back from the first point can end
        // elsewhere on the rim, where the edge's curve is read before its start: that point is
        // no neighbour, and the other side gives the tangent alone. 100 steps away is over
        // 89 degrees off the seed direction.
        let near = |pts: &(Point3, Point3)| {
            ((pts.0 + pts.1) / 2.0 - point.crv_pos()).length() <= 100.0 * step.abs()
        };
        // (a tangent point's steps are checked above)
        let (forw_pts, back_pts) = match (forw_pts.filter(near), back_pts.filter(near)) {
            (None, None) => (forw_pts, back_pts),
            found if !tangent_point => found,
            _ => (forw_pts, back_pts),
        };
        let (step_pt_forw, step_pt_back) = match (forw_pts, back_pts) {
            (Some((f0, f1)), Some((b0, b1))) if !tangent_point => {
                let fw = (f0 + f1) / 2.0;
                let bk = (b0 + b1) / 2.0;
                step *= 2.0; // 2.0 * dStep (multiplication commutes exactly)
                (fw, bk)
            }
            (Some((f0, f1)), _) => ((f0 + f1) / 2.0, point.crv_pos()),
            (None, Some((b0, b1))) => (point.crv_pos(), (b0 + b1) / 2.0),
            (None, None) => return Err(fail(SolverFailure::NeighbourPointsNotFound)),
        };

        // :3685
        step = step.abs();
        let diff = step_pt_forw - step_pt_back;
        *point.crv_deriv_mut() = diff / step;
        c6_unitize(point.crv_deriv_mut())?;

        // :3694 tangent case: orient by the cross product of the stepped-off normals
        if point.point_type == IntersectionPointType::TangentPoint {
            let at = if found_forw { &step_forw } else { &step_back };
            let (uv0, uv1) = (at.uv_pos(SrfIndex::First), at.uv_pos(SrfIndex::Second));
            let norm1 = offset_evaluate_normal(k, ops, 0, uv0)?;
            let norm2 = offset_evaluate_normal(k, ops, 1, uv1)?;
            let mut curve_direction = norm1.cross(norm2);
            if curve_direction.length_squared() < EFF_ZERO_SQ {
                // Not upstream (T-7758): at a degenerate corner where a face pinches out
                // (its boundary collapsed to the corner point), the step off it stays on the
                // collapsed boundary, so the offsets' normals there are the corner's own and
                // parallel: they give no direction. The previous point's tangent, the trace's
                // start direction (the edge's end tangent), does: the curve leaves along it.
                let Some(prev) = previous else {
                    return Err(fail(SolverFailure::OffsetNormalsParallel));
                };
                *point.crv_deriv_mut() = prev.crv_deriv();
                c6_unitize(point.crv_deriv_mut())?;
            } else {
                curve_direction *= curve_trace_direction;
                if curve_direction.dot(point.crv_deriv()) < 0.0 {
                    *point.crv_deriv_mut() = -point.crv_deriv();
                }
            }
        }
    }

    // :3761
    point.point_type = IntersectionPointType::Crossing;

    // :3764 ComputeUVVectors, status ignored
    // fork 66b02de passes this on (SER)
    compute_uv_vectors(point)?;

    Ok(())
}

/// `SmVector3d::Unitize()` in place (`bSignalBadInput = TRUE`): a vector of squared
/// length below `SM_EFF_ZERO_SQ` becomes `(0, 0, 1)` and the status is
/// `SM_ERR_INVALID_INPUT`; otherwise the unit vector (unchanged when already within
/// `SM_EFF_ZERO_SQ` of unit squared length).
fn c6_unitize(v: &mut Vec3) -> Result<()> {
    match v.unitize() {
        Ok(u) => {
            *v = u;
            Ok(())
        }
        Err(e) => {
            *v = Vec3::Z;
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests_c6 {
    use super::*;
    use crate::blend::fillet_custom_solver::{ConstantRadiusAssistedFs, SurfaceId};
    use crate::intersect::surface_intersector::p1::IntersectionPointType;
    use crate::math::det;
    use crate::nurbs::b_spline_surface::BSplineSurface;

    fn bilinear(p: [[f64; 3]; 4]) -> Surface {
        let [a, b, c, d] = p.map(Vec3::from);
        Surface::from(BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap())
    }

    fn xy(z: f64) -> Surface {
        bilinear([[0.0, 0.0, z], [1.0, 0.0, z], [0.0, 1.0, z], [1.0, 1.0, z]])
    }

    /// The XZ plane, `u` along z and `v` along x (normal +y).
    fn xz() -> Surface {
        bilinear([
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
        ])
    }

    fn solver(k: &Kernel, a: &Surface, b: &Surface) -> ConstantRadiusAssistedFs {
        ConstantRadiusAssistedFs::from_parts(
            0.001,
            0.5,
            0.03,
            [0.25, 0.5],
            [
                Some(OffsetSurface::new(k, 0.25, a.clone(), SurfaceId::Free(0), 0).unwrap()),
                Some(OffsetSurface::new(k, 0.5, b.clone(), SurfaceId::Free(1), 0).unwrap()),
            ],
            [1.0, 1.0],
            [None, None],
        )
    }

    /// Constant radius solver with `OffsetRadiiCanChange() == TRUE` (finite differences).
    struct Variable(ConstantRadiusAssistedFs);

    impl FilletSolverOps for Variable {
        fn solver(&self) -> &FilletSolver {
            &self.0.solver
        }
        fn solver_mut(&mut self) -> &mut FilletSolver {
            &mut self.0.solver
        }
        fn setup_offset_values(
            &mut self,
            tsect: &TsectPnt,
            offset_dist: Option<&mut f64>,
        ) -> Result<()> {
            FilletSolverOps::setup_offset_values(&mut self.0, tsect, offset_dist)
        }
    }

    fn dom() -> Extent2d {
        Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0)
    }

    fn run(
        ops: &mut dyn FilletSolverOps,
        k: &Kernel,
        dir: f64,
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
    ) -> Result<()> {
        let uv = [Point2::new(0.5, 0.25), Point2::new(0.25, 0.5)];
        FilletSolver::compute_point_values(ops, k, uv, &dom(), &dom(), dir, point, previous)
    }

    #[test]
    fn crossing_point_constant_radius() {
        let k = Kernel::default();
        let (a, b) = (xy(0.0), xz());
        let mut fs = solver(&k, &a, &b);
        for dir in [1.0, -1.0] {
            let mut p = TsectPnt::new();
            run(&mut fs, &k, dir, &mut p, None).unwrap();
            assert_eq!(p.point_type, IntersectionPointType::Crossing);
            // n0 = +z, n1 = +y: (z x y) * dir = -x * dir
            assert_eq!(p.curve_pv[1], Vec3::new(-dir, 0.0, 0.0));
            assert_eq!(p.curve_pv[0], p.surface_pv[0][0][0]);
            // uv tangent on surface 0 (du = x) is (-dir, 0)
            assert!((p.uv_curve_pv[0][1].x + dir).abs() < 1e-12);
            assert!(p.uv_curve_pv[0][1].y.abs() < 1e-12);
        }
    }

    #[test]
    fn tangent_without_previous_returns_early() {
        let k = Kernel::default();
        let (a, b) = (xy(0.0), xy(1.0));
        let mut fs = solver(&k, &a, &b);
        let mut p = TsectPnt::new();
        run(&mut fs, &k, 1.0, &mut p, None).unwrap();
        assert_eq!(p.point_type, IntersectionPointType::TangentPoint);
        assert_eq!(p.curve_pv[1], Vec3::new(0.0, 0.0, 0.0));
    }

    #[test]
    fn tangent_with_zero_previous_derivative_fails_unitize() {
        let k = Kernel::default();
        let (a, b) = (xy(0.0), xy(1.0));
        let mut fs = solver(&k, &a, &b);
        let prev = TsectPnt::new();
        let mut prev = prev;
        *prev.crv_deriv_mut() = Vec3::new(0.0, 0.0, 0.0);
        let mut p = TsectPnt::new();
        let err = run(&mut fs, &k, 1.0, &mut p, Some(&prev)).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }));
        // upstream's Unitize leaves (0, 0, 1)
        assert_eq!(p.curve_pv[1], Vec3::Z);
        assert_eq!(p.point_type, IntersectionPointType::TangentPoint);
    }

    #[test]
    fn tangent_with_previous_reaches_step_solve() {
        let k = Kernel::default();
        let (a, b) = (xy(0.0), xy(1.0));
        let mut fs = solver(&k, &a, &b);
        let mut prev = TsectPnt::new();
        *prev.crv_deriv_mut() = Vec3::new(0.0, 3.0, 0.0);
        let mut p = TsectPnt::new();
        // StepSolve (blend.fillet_solver_p3) finds no step on these planes: SM_ERR
        let err = run(&mut fs, &k, 1.0, &mut p, Some(&prev)).unwrap_err();
        assert_eq!(err.upstream_status(), Some(1001), "{err:?}");
        assert_eq!(p.curve_pv[1], Vec3::new(0.0, 1.0, 0.0));
    }

    #[test]
    fn variable_radius_crossing_reaches_step_solve() {
        let k = Kernel::default();
        let (a, b) = (xy(0.0), xz());
        let mut fs = Variable(solver(&k, &a, &b));
        let mut p = TsectPnt::new();
        // StepSolve rejects the test solver's Jacobian size
        let err = run(&mut fs, &k, 1.0, &mut p, None).unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }

    /// `Variable` that records the finite-difference solves' first guesses
    /// (`load_initial_values`) and makes the solve after the first guess find nothing.
    struct Probe {
        inner: Variable,
        guesses: Vec<Vec<f64>>,
    }

    impl FilletSolverOps for Probe {
        fn solver(&self) -> &FilletSolver {
            self.inner.solver()
        }
        fn solver_mut(&mut self) -> &mut FilletSolver {
            self.inner.solver_mut()
        }
        fn setup_offset_values(
            &mut self,
            tsect: &TsectPnt,
            offset_dist: Option<&mut f64>,
        ) -> Result<()> {
            self.inner.setup_offset_values(tsect, offset_dist)
        }
        fn jacobian_size(&self) -> Result<usize> {
            Ok(4)
        }
        fn load_jacobian(
            &mut self,
            k: &Kernel,
            num_equations: &mut usize,
            num_parameters: &mut usize,
            load: &mut crate::blend::fillet_custom_solver::JacobianLoad<'_>,
            f: &mut [f64],
            jacobian: Option<&mut crate::geom::matrix::Matrix>,
        ) -> Result<bool> {
            let found = FilletSolverOps::load_jacobian(
                &mut self.inner.0,
                k,
                num_equations,
                num_parameters,
                load,
                f,
                jacobian,
            )?;
            if self.guesses.len() == 1 {
                // no root: the first solve ends without a point
                for v in f.iter_mut() {
                    *v += 1.0;
                }
            }
            Ok(found)
        }
        fn load_initial_values(
            &mut self,
            _k: &Kernel,
            _brep: Option<&mut Brep>,
            _do_surf2_calcs: bool,
            _rail_index: usize,
            _surface1: &mut OffsetSurface,
            _surface1_index: usize,
            _intervals: &mut crate::geom::extent1d::ExtentNd,
            _periodicities: &mut Vec<bool>,
            guess_t: &mut Vec<f64>,
        ) -> Result<Option<crate::blend::fillet_custom_solver::InitialValues>> {
            self.guesses.push(guess_t.clone());
            Ok(None)
        }
    }

    /// WR-456 (#1181, #2338): after a failed small forward step (1e-5) the retry steps by
    /// the bigger step (1e-3), not by the small one again as upstream does.
    #[test]
    fn bigger_step_retry_uses_the_bigger_step() {
        let (a, b) = (xy(0.0), xz());
        let k = Kernel::default();
        let mut ops = Probe {
            inner: Variable(solver(&k, &a, &b)),
            guesses: Vec::new(),
        };
        let mut p = TsectPnt::new();
        let r = run(&mut ops, &k, 1.0, &mut p, None);
        assert!(ops.guesses.len() >= 2, "{r:?} {:?}", ops.guesses);
        // how far each of the first two guesses lies from the point's uv
        let from = |g: &[f64]| det::hypot(g[0] - 0.5, g[1] - 0.25);
        let (first, retry) = (from(&ops.guesses[0]), from(&ops.guesses[1]));
        assert!(first > 0.0 && first < 1.0e-4, "{first}");
        assert!((retry / first - 100.0).abs() < 1.0e-6, "{}", retry / first);
    }

    /// #1173 (ND-3): the first finite-difference guess lies one step from the point, and
    /// the step is the point's own: `1e-3` at a tangent point, `1e-5` at a crossing,
    /// whichever points the same kernel evaluated before. One kernel evaluates a crossing,
    /// a tangent point, then each again, and a second kernel the other order: every
    /// crossing steps alike and every tangent point steps alike, a hundred times further.
    #[test]
    fn the_step_is_the_points_own_whatever_the_kernel_evaluated_before() {
        let (floor, wall, lid) = (xy(0.0), xz(), xy(1.0));
        let mut prev = TsectPnt::new();
        *prev.crv_deriv_mut() = Vec3::new(0.0, 3.0, 0.0);
        // distance of the first guess from the point's uv: a tangent point (the floor
        // against the lid) or a crossing (the floor against the wall)
        let first_guess = |k: &Kernel, tangent: bool| {
            let (other, previous) = if tangent {
                (&lid, Some(&prev))
            } else {
                (&wall, None)
            };
            let mut ops = Probe {
                inner: Variable(solver(k, &floor, other)),
                guesses: Vec::new(),
            };
            let mut p = TsectPnt::new();
            let _ = run(&mut ops, k, 1.0, &mut p, previous);
            assert_eq!(p.point_type == IntersectionPointType::TangentPoint, tangent);
            let g = ops.guesses.first().expect("a finite-difference solve ran");
            det::hypot(g[0] - 0.5, g[1] - 0.25)
        };
        let k = Kernel::default();
        let crossing = first_guess(&k, false);
        let tangent = first_guess(&k, true);
        assert!(crossing > 0.0 && crossing < 1.0e-4, "{crossing}");
        assert!(
            (tangent / crossing - 100.0).abs() < 1.0e-6,
            "{tangent} {crossing}"
        );
        assert_eq!(first_guess(&k, false), crossing);
        assert_eq!(first_guess(&k, true), tangent);
        // the other order, on a kernel of its own
        let k = Kernel::default();
        assert_eq!(first_guess(&k, true), tangent);
        assert_eq!(first_guess(&k, false), crossing);
    }

    #[test]
    fn base_solver_setup_offset_values_fails() {
        // SmFilletSolver::SetupOffsetValues (base) returns SM_ERR through
        // ComputeSurfaceValues' SER
        let k = Kernel::default();
        let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
        let mut p = TsectPnt::new();
        let e = run(&mut solver, &k, 1.0, &mut p, None).unwrap_err();
        assert!(!e.is_unported());
        assert_eq!(
            e,
            SolidError::blend_solver(
                "blend::fillet_solver::p1",
                SolverFailure::BaseSolverMethod(
                    crate::error::blend::BaseSolverMethod::SetupOffsetValues
                )
            )
        );
    }

    #[test]
    fn unitize_matches_upstream_in_place() {
        let mut v = Vec3::new(0.0, 3.0, 4.0);
        c6_unitize(&mut v).unwrap();
        assert_eq!(v, Vec3::new(0.0, 0.6, 0.8));
        let mut z = Vec3::new(1e-13, 0.0, 0.0);
        assert!(matches!(
            c6_unitize(&mut z),
            Err(SolidError::InvalidInput { .. })
        ));
        assert_eq!(z, Vec3::Z);
    }
}

// P4-CHUNK(C6) END

// =====================================================================================
// STUBS: calls into units that are not ported (one helper each; chunks call these)
// =====================================================================================

/// `CalcCylinderFilletGeom(sTsectPnts)` (default `pFG = NULL`).
fn calc_cylinder_fillet_geom(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    store: &mut TsectStore,
    points: &[TsRef],
) -> Result<()> {
    // the points are read only (a snapshot of sTsectPnts)
    let tsects = store.snapshot(cx.fillets, points)?;
    FilletSolver::calc_cylinder_fillet_geom(ops, cx.k, cx.target, cx.fillets, &tsects, None)
}

/// `CalcTorusFilletGeom(sTsectPnts)` (default `pFG = NULL`).
fn calc_torus_fillet_geom(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    store: &mut TsectStore,
    points: &[TsRef],
) -> Result<()> {
    let tsects = store.snapshot(cx.fillets, points)?;
    FilletSolver::calc_torus_fillet_geom(ops, cx.k, cx.target, cx.fillets, &tsects, None)
}

/// `RecordFilletError(eErrorType, sTsectPnts, pMessage)` (upstream ignores its
/// status: call through `ignore_status`, which still propagates `Unported`).
fn record_fillet_error(
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    store: &TsectStore,
    points: &[TsRef],
    error_type: FilletErrorType,
    message: &'static str,
) -> Result<()> {
    let tsects = store.snapshot(cx.fillets, points)?;
    ops.solver().record_fillet_error_in(
        cx.target,
        cx.fillets,
        error_type,
        &tsects,
        Some(message),
        cx.error_info.as_deref_mut(),
    )
}

/// `sm_FindFilletTsectPnt(this, pBaseSrf1, pBaseSrf2, rPnt, rTangent, rTsectPnt)`:
/// the fillet point on the plane through `point` normal to `tangent`, written to
/// `out`.
fn find_fillet_tsect_pnt(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: &mut Brep,
    base1: &Surface,
    base2: &Surface,
    point: Point3,
    tangent: Vec3,
    out: &mut TsectPnt,
) -> Result<()> {
    super::p3::find_fillet_tsect_pnt(ops, k, Some(brep), base1, base2, point, tangent, out)
}

/// `StepSolve(rTsectPnt, rdStep, crUVDomain1, crUVDomain2, rbFoundAnswer,
/// rbClipped, rbBoundaryHit, rNextPoint)`: writes the flags into `flags` (as upstream
/// writes its out-params, so they keep what was set before a failure) and the next
/// point into `next` (its UV positions, `m_adUserDoubles`, or all of it through
/// `PointOnPlaneSolve`), and may shorten `step` (`double & rdStep`, in/out). Changes
/// the offset surfaces' offsets.
fn step_solve(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    brep: Option<&mut Brep>,
    point: &TsectPnt,
    step: &mut f64,
    uv_domain1: &Extent2d,
    uv_domain2: &Extent2d,
    flags: &mut StepSolveFlags,
    next: &mut TsectPnt,
) -> Result<()> {
    // `brep` is the target B-rep holding the solver's edge uses (`GetEdgeuse`, read by
    // `LoadInitialValues`) when the caller has it; the flags are copied back on an
    // error too
    let mut out = super::p3::StepSolveOutcome::default();
    let r = FilletSolver::step_solve(
        ops, k, brep, point, step, uv_domain1, uv_domain2, next, &mut out,
    );
    flags.found_answer = out.found_good_point;
    flags.clipped = out.clipped;
    flags.boundary_hit = out.boundary_hit;
    r
}

/// `pFilletGeom->TopologySplit(rpNewFilletGeom, eType)`: the new geometry.
fn topology_split(
    ops: &dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    geom: FilletGeomId,
    geom_type: FilletGeomType,
) -> Result<FilletGeomId> {
    // the geometry's GetFilletSolver() is this solver
    let solver_id = cx
        .fillets
        .geom(geom)?
        .fillet_solver()
        .ok_or_else(|| fail(SolverFailure::FilletGeomWithoutSolver { fillet_geom: geom }))?;
    // a standalone entry point holds no executive: no corner of any vertex
    let corners: &mut dyn SplitCorners = match &mut cx.solvers {
        GeometrySolvers::Indexed(_) => &mut NoCorners,
        GeometrySolvers::Live(context) => context.split_corners(),
    };
    cx.fillets.topology_split(
        cx.k,
        geom,
        geom_type,
        solver_id,
        ops.solver(),
        cx.target,
        corners,
    )
}

/// `pFilletGeom->CalcBlendingGeom()` ([`FilletBrep::calc_blending_geom_of_solver`],
/// unit `blend.fillet_geom_p4`): the geometry's `GetFilletSolver()` is this solver
/// (every geometry of `m_vFilletGeoms` is made by it or split from one of its own).
fn calc_blending_geom(
    ops: &dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    geom: FilletGeomId,
) -> Result<()> {
    cx.fillets
        .calc_blending_geom_of_solver(cx.k, geom, ops.solver(), cx.target)
}

/// `pFilletEdge->CalcCrossSection(m_crContext)` (a pseudo-B-rep edge).
fn calc_cross_section(ops: &dyn FilletSolverOps, cx: &mut Cx<'_>, edge: EdgeId) -> Result<()> {
    match &cx.solvers {
        GeometrySolvers::Indexed(solvers) => cx.fillets.calc_cross_section(
            cx.k,
            edge,
            None,
            CornerLookup::default(),
            solvers,
            cx.target,
        ),
        GeometrySolvers::Live(context) => cx.fillets.calc_cross_section_with_lookup_live(
            cx.k,
            edge,
            None,
            context.corners(),
            &|id| context.solver(id, ops.solver()),
            cx.target,
        ),
    }
}

// =====================================================================================
// CALLEES of topology.edgeuse_p3 (ported): thin adapters with upstream's defaults
// =====================================================================================

/// `SER(pEU->GetOrCreateUVTrimCurve(rpUVTrimCurve))` with the defaults
/// (`pdOptDistToSurf = pdOptDeviation = NULL`, `bOKToMakeUVTrimCurve = TRUE`,
/// `SmEdgeuse.h:127-136`): [`edgeuse_p3::get_or_create_uv_trim_curve`] (which builds
/// and attaches a missing curve to `brep`), its failing status returned, then a copy
/// of the curve attached to the edge use or its mate (`GetUVTrimCurve`).
fn get_or_create_uv_trim_curve(k: &Kernel, brep: &mut Brep, edgeuse: EdgeuseId) -> Result<Curve> {
    edgeuse_p3::get_or_create_uv_trim_curve(k, brep, edgeuse, false, false, true)?.status?;
    // a successful fetch with bOKToMakeUVTrimCurve = TRUE always leaves a curve
    eu::uv_trim_curve(brep, edgeuse)?.0.cloned().ok_or_else(|| {
        SolidError::blend_null_defect(
            OP,
            "the edge use has no uv trim curve after one was fetched or made",
        )
    })
}

/// `SmEdgeuse::EvaluateBinormal(t, FALSE, rPnt, rBinVec, &sTangent, NULL, &sUVParameter)`
/// ([`edgeuse_p3::evaluate_binormal`]; `bUse3DOnly = FALSE`: get or create the UV trim
/// curve, so the target B-rep may change; no `pOptUVDir`).
fn evaluate_binormal(
    k: &Kernel,
    brep: &mut Brep,
    edgeuse: EdgeuseId,
    t: f64,
) -> Result<BinormalEval> {
    edgeuse_p3::evaluate_binormal(k, brep, edgeuse, t, false, &BinormalOptions::default())
}

/// The inputs of `sFI.DoPointIntersection(m_crContext, sTsectPnts, bExtendBefore,
/// bExtendAfter, &sDir, NULL, &dThisApproxTol3d, &dAngleTol, ..)`.
#[derive(Debug, Clone, Copy)]
struct PointIntersectionArgs {
    /// `bExtendBefore`.
    extend_before: bool,
    /// `bExtendAfter`.
    extend_after: bool,
    /// `&sDir` (the end direction is `NULL`).
    start_dir: Option<Vec3>,
    /// `&dThisApproxTol3d`.
    approx_tol_3d: f64,
    /// `&dAngleTol`.
    ang_tol_rad: f64,
}

/// `sFI.DoPointIntersection(..)` over `points` (a snapshot of `sTsectPnts`, written
/// in place as upstream writes through the pointers; the curve outputs are unused by
/// `CalcFilletGeom`; `FlushCurve` fills the solver's last fillet geometry).
///
/// The points are copied into the intersector's point arena, the inherited driver
/// runs with the `SmFilletIntersector` overrides
/// ([`FilletIntersector::do_point_intersection`], stepping through this solver as
/// [`IntersectorSolver`]), and every point is copied back whatever the result (the
/// error is returned after the copy). `points` is a slice (a `&mut Vec` snapshot
/// coerces to it).
fn do_point_intersection(
    fi: &mut TraceIntersector<'_>,
    ops: &mut dyn FilletSolverOps,
    cx: &mut Cx<'_>,
    points: &mut [TsectPnt],
    args: PointIntersectionArgs,
) -> Result<()> {
    use crate::intersect::surface_intersector::p1::SrfIndex;
    use crate::intersect::surface_intersector::p4::PointIntersectionOptions;

    let trace = [
        fi.base.base.surface(SrfIndex::First),
        fi.base.base.surface(SrfIndex::Second),
    ];
    seat_points_on_extensions(&mut *ops, cx.k, trace, points, args.approx_tol_3d)?;
    let ids: Vec<_> = points
        .iter()
        .map(|p| fi.base.base.alloc_point(p.clone()))
        .collect();
    let opts = PointIntersectionOptions {
        extend_before_start: args.extend_before,
        extend_after_end: args.extend_after,
        start_direction: args.start_dir,
        end_direction: None,
        approx_tol_3d: Some(args.approx_tol_3d),
        ang_tol_rad: Some(args.ang_tol_rad),
    };
    let k = cx.k;
    let trace = [
        fi.base.base.surface(SrfIndex::First),
        fi.base.base.surface(SrfIndex::Second),
    ];
    // offsets the solver set since the last call (`DoPointIntersection` evaluates the
    // surfaces before its first solver call)
    sync_solver_extensions(&*ops, trace)?;
    sync_trace_offsets(&*ops, trace)?;
    let mut solver = IntersectorSolver {
        ops,
        trace,
        brep: Some(&mut *cx.target),
    };
    let r = fi.do_point_intersection(&mut solver, &mut *cx.fillets, k, &ids, &opts);
    for (p, &id) in points.iter_mut().zip(&ids) {
        p.clone_from(fi.base.base.point(id)?);
    }
    r.map(|_| ())
}

/// `SmFilletIntersector sFI(crSurface1, crDomain1, crSurface2, crDomain2, *this)` and
/// `sFI.DoPointIntersection(.., rTsectPnts, bExtendBefore, bExtendAfter, NULL, NULL,
/// &dApproxTol3d, &dAngTol, ..)` for a solver that traces outside
/// [`FilletSolver::calc_fillet_geom_with_context`] (`SmSurfaceSurfaceFS::CalcFilletGeom`).
/// `surfaces` are copies of the solver's offset surfaces; `points` are written back in
/// place as upstream writes through the pointers; `FlushCurve` fills the solver's last
/// fillet geometry in `fillets`.
///
/// # Errors
/// Those of the intersector construction and of the point intersection.
#[allow(clippy::too_many_arguments)]
pub(crate) fn point_intersection_on_surfaces(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    fillets: &mut FilletBrep,
    surfaces: &[Surface; 2],
    domains: [Extent2d; 2],
    points: &mut [TsectPnt],
    extend: [bool; 2],
    approx_tol_3d: f64,
    ang_tol_rad: f64,
) -> Result<()> {
    let [surface1, surface2] = surfaces;
    let [domain1, domain2] = &domains;
    let mut fi = TraceIntersector::new(k, surface1, domain1, surface2, domain2, None)?;
    // Not upstream (#2500): an offset continuing as itself extends a surface
    // of revolution round its axis past the closure of its turn, so the offsets'
    // intersection can be closed (a round run onto a torus's tube meets its offset in a
    // closed oval) without repeating its UV: an extension stops where it comes back onto
    // the curve traced, compared in 3D, or it runs round past the trace's own span and the
    // fillet surface covers that span twice.
    fi.base.base.extension_stops_on_closure = true;
    let mut cx = Cx {
        k,
        target,
        fillets,
        solvers: GeometrySolvers::Indexed(&[]),
        error_info: None,
    };
    let [extend_before, extend_after] = extend;
    let args = PointIntersectionArgs {
        extend_before,
        extend_after,
        start_dir: None,
        approx_tol_3d,
        ang_tol_rad,
    };
    do_point_intersection(&mut fi, ops, &mut cx, points, args)
}

/// The solver `*this` as `SmFilletIntersector` uses it (`m_rFilletSolver`): the
/// fillet intersector's [`FilletSolverOps`](crate::blend::fillet_intersector::FilletSolverOps)
/// over this solver's virtuals. `FlushCurve`'s writes into the fillet geometry go to
/// the pseudo B-rep the intersector's dispatch passes in.
pub(crate) struct IntersectorSolver<'b> {
    /// The solver (`this`).
    ops: &'b mut dyn FilletSolverOps,
    /// The intersector's surfaces (copies of the solver's offset surfaces), kept at
    /// the solver's offset distances by [`sync_trace_offsets`] after every call that
    /// may set them.
    trace: [&'b Surface; 2],
    /// The target B-rep holding the solver's edge uses (upstream's `GetEdgeuse`
    /// pointers reach it directly), passed to `LoadInitialValues` under
    /// `ComputePointValues` and `StepSolve`, and read for the rails' original faces
    /// by `SmoothOutIntersection`; `None` where the caller has none.
    brep: Option<&'b mut Brep>,
}

/// Upstream's intersector evaluates the solver's own `SmOffsetSurface`s, so every
/// `SetOffsetDistance` the solver makes (`SetSurfacesToZeroOffset`,
/// `ReloadSurfaceOffsets`, `SetupOffsetValues` under `ComputePointValues`,
/// `ComputeSurfaceValues`, `StepSolve`) changes the surfaces it traces; here the trace
/// surfaces are copies, which take the solver's distances, and the base extension the
/// solver's evaluations made (`m_pExtendedSurface` of the one object upstream). A trace
/// surface that is not an offset surface (only tests build one) has nothing to follow.
fn sync_trace_offsets(ops: &dyn FilletSolverOps, trace: [&Surface; 2]) -> Result<()> {
    for (rail, surface) in trace.into_iter().enumerate() {
        if let SurfaceKind::OffsetSurface(copy) = surface.kind() {
            let own = &offset_surface(ops, rail)?.surface;
            copy.set_offset_distance(own.offset_distance());
            copy.follow_extension_of(own);
        }
    }
    Ok(())
}

/// The other direction of [`sync_trace_offsets`], before a solver call: the solver's
/// offset surfaces take the base extension the intersector's evaluations of the trace
/// surfaces made since the last call (the intersector's constructor, its span tests and
/// flush evaluate them; upstream they are the solver's own objects).
fn sync_solver_extensions(ops: &dyn FilletSolverOps, trace: [&Surface; 2]) -> Result<()> {
    for (rail, surface) in trace.into_iter().enumerate() {
        if let SurfaceKind::OffsetSurface(copy) = surface.kind() {
            offset_surface(ops, rail)?.surface.follow_extension_of(copy);
        }
    }
    Ok(())
}

/// Not upstream: puts the feet of `points` back on their rails' surfaces where a surface
/// was continued further since a point was solved. The continuation is made from the base
/// each time it has to reach further, and its parameters past the base's side shift as it
/// grows: a corner's point solved on a shorter continuation then names a place beside its
/// foot (0.02 mm on a loft's leaning wall), and the round or chamfer traced through it
/// bulges there. Which corner was solved first decided it, so the result depended on the
/// order the edges were named in.
///
/// The solver's surfaces take the trace surfaces' continuations first and hand theirs back
/// after. A point keeps its values where both centres agree within `tol`, and every point does
/// outside [`crate::blend::fillet_executive::session::with_corner_stations`].
///
/// # Errors
///
/// A surface missing from the solver, and a cancellation.
pub(crate) fn seat_points_on_extensions(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    trace: [&Surface; 2],
    points: &mut [TsectPnt],
    tol: f64,
) -> Result<()> {
    if !crate::blend::fillet_executive::session::corner_stations() {
        return Ok(());
    }
    sync_solver_extensions(&*ops, trace)?;
    let distances = [
        offset_surface(&*ops, 0)?.offset_distance(),
        offset_surface(&*ops, 1)?.offset_distance(),
    ];
    let weights = ops.solver().station_weights;
    let mut seated = Ok(());
    for point in points {
        match seated_foot(&mut *ops, k, point, tol) {
            Ok(Some((side, uv))) => *point.uv_pos_mut(side) = uv,
            Err(e) if e.is_unported_or_cancelled() => {
                seated = Err(e);
                break;
            }
            // (a point that can't be evaluated is left for the trace to report)
            Ok(None) | Err(_) => {}
        }
    }
    ops.solver_mut().station_weights = weights;
    for (rail, d) in distances.into_iter().enumerate() {
        offset_surface_mut(&mut *ops, rail)?.set_offset_distance(d);
    }
    sync_trace_offsets(&*ops, trace)?;
    seated
}

/// Where the foot of `point` past its rail's base surface belongs
/// ([`seat_points_on_extensions`]): the place whose offset point is the other rail's, which
/// lies on its base and gives the centre. `None` where neither or both feet are past
/// their bases, where the two centres already agree within `tol`, and where no such place is
/// found from the foot.
fn seated_foot(
    ops: &mut dyn FilletSolverOps,
    k: &Kernel,
    point: &TsectPnt,
    tol: f64,
) -> Result<Option<(crate::intersect::surface_intersector::p1::SrfIndex, Point2)>> {
    use crate::intersect::surface_intersector::p1::SrfIndex;

    let mut uvs = [
        point.uv_pos(SrfIndex::First),
        point.uv_pos(SrfIndex::Second),
    ];
    let mut past = [false; 2];
    for (rail, (past, uv)) in past.iter_mut().zip(uvs).enumerate() {
        let domain = offset_surface(&*ops, rail)?
            .base_surface()
            .natural_uv_domain_with_nurb(k)?;
        *past = !domain.contains_point(uv, 0.0);
        // (a point not solved yet has no foot)
        if (uv - domain.clamp_point(uv)).length() > (domain.max - domain.min).length() {
            return Ok(None);
        }
    }
    let (side, moves_second) = match past {
        [true, false] => (SrfIndex::First, false),
        [false, true] => (SrfIndex::Second, true),
        _ => return Ok(None),
    };
    // the centre by the foot that stays, and the offset point and its derivatives at the other
    let at = |ops: &mut dyn FilletSolverOps, uvs: [Point2; 2]| -> Result<(Vec3, Vec3, Vec3)> {
        let mut here = point.clone();
        FilletSolver::compute_surface_values(k, ops, uvs, &mut here)?;
        let [first, second] = &here.surface_pv;
        let (moving, fixed) = if moves_second {
            (second, first)
        } else {
            (first, second)
        };
        Ok((fixed[0][0] - moving[0][0], moving[1][0], moving[0][1]))
    };
    let (mut gap, mut du, mut dv) = at(&mut *ops, uvs)?;
    if gap.length() <= tol {
        return Ok(None);
    }
    for _ in 0..12 {
        // the step in the surface's tangent plane that closes the gap best
        let (a, b, c) = (du.dot(du), du.dot(dv), dv.dot(dv));
        let det = a * c - b * b;
        if det <= crate::math::EFF_ZERO * a * c {
            return Ok(None);
        }
        let (gu, gv) = (gap.dot(du), gap.dot(dv));
        let step = Point2::new((c * gu - b * gv) / det, (a * gv - b * gu) / det);
        let [first, second] = uvs;
        let stepped = if moves_second {
            [first, second + step]
        } else {
            [first + step, second]
        };
        let next = at(&mut *ops, stepped)?;
        if next.0.length() >= gap.length() {
            break;
        }
        uvs = stepped;
        (gap, du, dv) = next;
        if gap.length() <= 1.0e-6 * tol {
            break;
        }
    }
    let [first, second] = uvs;
    Ok((gap.length() <= 1.0e-3 * tol).then_some((side, if moves_second { second } else { first })))
}

impl<'b> IntersectorSolver<'b> {
    /// The solver `ops` as an `SmFilletIntersector` over the trace surfaces `trace`
    /// (copies of the solver's offset surfaces) uses it; the trace surfaces take the
    /// solver's current offset distances first. Used by the other solvers that run a
    /// fillet intersector on themselves (`SmVariableRadiusFS::ReCalcFilletGeom`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a solver without its offset surfaces.
    pub(crate) fn new(ops: &'b mut dyn FilletSolverOps, trace: [&'b Surface; 2]) -> Result<Self> {
        sync_solver_extensions(&*ops, trace)?;
        sync_trace_offsets(&*ops, trace)?;
        Ok(Self {
            ops,
            trace,
            brep: None,
        })
    }

    /// [`sync_solver_extensions`] before a solver call.
    fn pre(&self) -> Result<()> {
        sync_solver_extensions(&*self.ops, self.trace)
    }

    /// [`sync_trace_offsets`] after a solver call, whatever its result (a failing call
    /// may have set distances before failing, and the intersector ignores some
    /// failures).
    fn synced<T>(&self, r: Result<T>) -> Result<T> {
        sync_trace_offsets(&*self.ops, self.trace)?;
        r
    }
}

/// The rail edge `rail` of geometry `geom` of the pseudo B-rep.
fn geom_rail(pseudo: &FilletBrep, geom: FilletGeomId, rail: usize) -> Result<EdgeId> {
    pseudo
        .geom(geom)?
        .rail(rail)
        .ok_or_else(|| invalid("fillet geometry without the rail"))
}

impl crate::blend::fillet_intersector::FilletSolverOps for IntersectorSolver<'_> {
    type FilletGeom = FilletGeomId;

    /// [`FilletSolver::compute_point_values`].
    fn compute_point_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        curve_trace_direction: f64,
        point: &mut TsectPnt,
        previous: Option<&TsectPnt>,
    ) -> Result<()> {
        self.pre()?;
        let r = c6_compute_point_values(
            &mut *self.ops,
            k,
            self.brep.as_deref_mut(),
            uv_values,
            uv_domain1,
            uv_domain2,
            curve_trace_direction,
            point,
            previous,
        );
        self.synced(r)
    }

    /// [`FilletSolver::compute_surface_values`].
    fn compute_surface_values(
        &mut self,
        k: &Kernel,
        uv_values: [Point2; 2],
        point: &mut TsectPnt,
    ) -> Result<()> {
        self.pre()?;
        let r = FilletSolver::compute_surface_values(k, &mut *self.ops, uv_values, point);
        self.synced(r)
    }

    /// `ComputeUVVectors` (`super::p1::compute_uv_vectors`).
    fn compute_uv_vectors(&mut self, _k: &Kernel, point: &mut TsectPnt) -> Result<()> {
        super::p1::compute_uv_vectors(point)
    }

    /// `StepSolve` (the stub of this file), writing into `flags`, `next` and
    /// `step_size` as upstream writes its flags, `rNextTSP` and the caller's
    /// `dStepSize`.
    fn step_solve(
        &mut self,
        k: &Kernel,
        point: &TsectPnt,
        step_size: &mut f64,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        flags: &mut StepSolveFlags,
        next: &mut TsectPnt,
    ) -> Result<()> {
        self.pre()?;
        let r = step_solve(
            &mut *self.ops,
            k,
            self.brep.as_deref_mut(),
            point,
            step_size,
            uv_domain1,
            uv_domain2,
            flags,
            next,
        );
        self.synced(r)
    }

    fn set_surfaces_to_zero_offset(&mut self) -> Result<()> {
        self.pre()?;
        let r = self.ops.solver_mut().set_surfaces_to_zero_offset();
        self.synced(r)
    }

    fn reload_surface_offsets(&mut self) -> Result<()> {
        self.pre()?;
        let r = self.ops.solver_mut().reload_surface_offsets();
        self.synced(r)
    }

    /// The solver's virtual `OffsetRadiiCanChange`.
    fn offset_radii_can_change(&self) -> Result<bool> {
        self.ops.offset_radii_can_change()
    }

    fn has_variable_radius_law(&self) -> bool {
        self.ops.has_variable_radius_law()
    }

    fn offset_radius_at(&mut self, point: &TsectPnt) -> Result<Option<f64>> {
        if !self.ops.has_variable_radius_law() || !self.ops.offset_radii_can_change()? {
            return Ok(None);
        }
        self.ops.law_radius_at(point)
    }

    fn extension_radius_floor(&mut self, point: &TsectPnt) -> Result<Option<f64>> {
        self.ops.extension_radius_floor(point)
    }

    /// The solver's virtual `GetRadiusCornerParameters` (the fork's 6eecf04).
    fn radius_corner_parameters(&mut self) -> Result<Vec<f64>> {
        self.ops.radius_corner_parameters()
    }

    fn cuts_ends_back(&mut self) -> bool {
        self.ops
            .variable_radius_mut()
            // (a chamfer between two others ends where their strips meet it, not past there)
            .is_some_and(|v| v.fillet_law().measured && v.ratio.is_none())
    }

    /// The solver's virtual `IsAtRadiusCorner` (the fork's 6eecf04).
    fn is_at_radius_corner(&mut self, point: &TsectPnt) -> bool {
        self.ops.is_at_radius_corner(point)
    }

    /// The solver's virtual `GetRadiusParameter` (the fork's 6eecf04).
    fn radius_parameter(&mut self, point: &TsectPnt) -> Option<f64> {
        self.ops.radius_parameter(point)
    }

    fn rail_base_surface(&self, rail: usize) -> Option<&Surface> {
        offset_surface(&*self.ops, rail)
            .ok()
            .map(OffsetSurface::base_surface)
    }

    /// `GetSurface(rail)->Evaluate1stDerivatives(uv, TRUE, TRUE, ..)` on the solver's
    /// own offset surface (a base extension the evaluation makes is kept, as
    /// upstream's `const` evaluators store it), as `ComputeSurfaceValues` evaluates it.
    fn rail_surface_evaluate_1st_derivatives(
        &mut self,
        k: &Kernel,
        rail: usize,
        uv: Point2,
    ) -> Result<(Point3, Vec3, Vec3)> {
        self.pre()?;
        let r = crate::blend::fillet_custom_solver::offset_evaluate_1st(
            k,
            offset_surface_mut(&mut *self.ops, rail)?,
            uv,
        );
        self.synced(r)
    }

    /// `SetStatus` (the intersector's co-ported `SmFilStatus` mapped onto the
    /// solver's, value for value).
    /// The solver's `PointOnPlaneSolve` (virtual).
    fn point_on_plane_solve(
        &mut self,
        k: &Kernel,
        plane_origin: Point3,
        plane_normal: Vec3,
        uv_domain1: &Extent2d,
        uv_domain2: &Extent2d,
        uv1: Point2,
        uv2: Point2,
        point: &mut TsectPnt,
    ) -> Result<bool> {
        self.pre()?;
        let r = self.ops.point_on_plane_solve(
            k,
            self.brep.as_deref_mut(),
            plane_origin,
            plane_normal,
            uv_domain1,
            uv_domain2,
            uv1,
            uv2,
            point,
        );
        self.synced(r)
    }

    fn set_status(&mut self, status: crate::blend::fillet_intersector::FilStatus) -> Result<()> {
        self.ops.solver_mut().set_status(status);
        Ok(())
    }

    fn last_fillet_geom(&self) -> Result<FilletGeomId> {
        self.ops.solver().last_fillet_geom()
    }

    fn self_intersection_handler(
        &self,
    ) -> Result<Option<crate::blend::fillet_intersector::HandlingAlgorithmType>> {
        // the handler is the executive's member: the base reports the missing
        // executive (a NULL dereference upstream)
        self.ops.solver().self_intersection_handler()
    }

    fn smooth_out_intersection(
        &mut self,
        k: &Kernel,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        curves_3d: &mut Vec<BSplineCurve>,
        uv_curves1: &mut Vec<BSplineCurve>,
        uv_curves2: &mut Vec<BSplineCurve>,
    ) -> Result<()> {
        // the executive's handler (FlushCurve calls this for a smoothing one, which
        // only SmMakeCurveBlendSIH is)
        let handler = self
            .ops
            .solver()
            .executive_curve_blend_sih
            .ok_or_else(|| invalid("no smoothing self-intersection handler"))?;
        handler.smooth_out_intersection(self, k, pseudo, *geom, curves_3d, uv_curves1, uv_curves2)
    }

    fn has_surface_generator(&self) -> Result<bool> {
        Ok(self.ops.solver().fillet_surface_generator().is_some())
    }

    fn create_fillet_surface(
        &mut self,
        k: &Kernel,
        center_line: &mut BSplineCurve,
        curve1: &mut BSplineCurve,
        curve2: &mut BSplineCurve,
        points: &[TsectPnt],
        uv1: &mut BSplineCurve,
        uv2: &mut BSplineCurve,
    ) -> Result<(
        Option<Surface>,
        Option<crate::blend::law_corners::LawCornerPieces>,
    )> {
        // the virtual m_pFSG->CreateSurface(*this, pCenterLine, pCurve1, pCurve2,
        // sPnts, pSur[0], pUV1, pSur[1], pUV2, ..) with pSur[i] = GetSurface(i)
        let solver_type = self.ops.solver_type()?;
        self.pre()?;
        let sur0 = Surface::from(offset_surface(&*self.ops, 0)?.surface.clone());
        let sur1 = Surface::from(offset_surface(&*self.ops, 1)?.surface.clone());
        let radii = self.ops.constant_radii();
        // (a variable round between NURBS faces is its definition too, the fork's 0d43b4c;
        // read only where the circle generator may take it)
        let law =
            if solver_type == crate::blend::fillet_solver::p1::FilletSolverType::VariableRadius {
                let has_edgeuse = matches!(self.ops.solver().edgeuse(0), Ok(Some(_)));
                match self.ops.variable_radius_mut() {
                    Some(v) => Some(crate::blend::fillet_standard_solver::p2::LawBall {
                        has_edgeuse,
                        edge: v.curve_based.base_b_spline_curve()?,
                        law: v.fillet_law().clone(),
                        interval: v.fillet_law_interval(),
                        reverse: v.fillet_law_orientation(),
                        span: None,
                    }),
                    None => None,
                }
            } else {
                None
            };
        // a chamfer's chord and sizes, for the linear generator's definition (#2486)
        let chord = if solver_type == crate::blend::fillet_solver::p1::FilletSolverType::ConstDist
            && self.ops.solver().station_size().is_none()
        {
            self.ops.constant_distance().ok()
        } else {
            None
        };
        let chamfer = self.ops.solver().chamfer;
        let keeps_own_offset = self.ops.solver().chamfer_keeps_own_offset;
        let solver = self.ops.solver_mut();
        let approx_tol_3d = solver.approx_tol_3d;
        let this_ang_tol_rad = solver.this_ang_tol_rad();
        let generator = solver.fillet_surface_generator_mut().ok_or_else(|| {
            SolidError::blend_null_defect(
                OP,
                "the solver set up for the surface has no surface generator",
            )
        })?;
        // The fork's `SmGnSectionFSG::CircleSurface` folded-balls check (`sm_BallsFold`,
        // WR-685, d01d7b0's 2714d37) is gone since tangency-labs/smlib#79's 410dfe1: a round
        // whose balls fold is refused before the corners by `BallIsRegular` (`blend::fillet_executive::session::ball_regular`).
        // (a constant round between NURBS faces is its definition, the fork's cc08236)
        let ball = crate::blend::fillet_standard_solver::p2::CircleBall {
            radii,
            chord,
            chamfer,
            keeps_own_offset,
            ang_tol_rad: this_ang_tol_rad,
            law,
        };
        let (surface, kept) = generator.create_surface_replacing_uv(
            k,
            approx_tol_3d,
            solver_type,
            Some(center_line),
            curve1,
            curve2,
            points,
            [&sur0, &sur1],
            [uv1, uv2],
            Some(&ball),
        )?;
        // (the fork's `rFilletSolver.AddLawCornerPieces`, 7babe17, is `FlushCurve`'s, once
        // its stations are final: `keep_law_corner_pieces`)
        Ok((Some(surface), kept))
    }

    fn keep_law_corner_pieces(
        &mut self,
        pieces: crate::blend::law_corners::LawCornerPieces,
    ) -> Result<()> {
        // the fork's `rFilletSolver.AddLawCornerPieces` (7babe17)
        self.ops.solver_mut().law_corner_pieces.push(pieces);
        Ok(())
    }

    fn skins_varying_balls(&self) -> Result<bool> {
        let exact_circles = matches!(
            self.ops.solver().fillet_surface_generator(),
            Some(crate::blend::fillet_solver::p1::FilletSurfaceGenerator::Circular(g))
                if !g.approximate_arcs && !g.mirror
        );
        // (a round square to its edge is the circles in the stations' planes: no ball's
        // touch circle to hold the skin to)
        Ok(exact_circles
            && self.ops.solver_type()?.ball_radius_varies()
            && self.ops.round_section() == crate::blend::fillet_law::RoundSection::RollingBall)
    }

    fn set_fillet_surface(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        surface: Option<Surface>,
    ) -> Result<()> {
        pseudo.geom_mut(*geom)?.set_fillet_surface(surface);
        Ok(())
    }

    fn set_center_line_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        center_line: BSplineCurve,
    ) -> Result<()> {
        pseudo.geom_mut(*geom)?.center_line_curve = Some(Curve::from(center_line));
        Ok(())
    }

    fn set_rail_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        rail: usize,
        curve: BSplineCurve,
    ) -> Result<()> {
        use crate::topology::edge as edge_unit;

        let rail_edge = geom_rail(pseudo, *geom, rail)?;
        let interval = curve.natural_interval();
        // SetCurve(curve, TRUE): the old curve is deleted and the change notification
        // clears the edge uses' UV trim curves and cached gaps
        crate::blend::fillet_geom::p1::set_rail_curve(
            pseudo.brep_mut(),
            rail_edge,
            Curve::from(curve),
        )?;
        edge_unit::set_interval(pseudo.brep_mut(), rail_edge, &interval)
    }

    fn set_rail_mate_uv_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        geom: &FilletGeomId,
        rail: usize,
        uv_curve: BSplineCurve,
    ) -> Result<()> {
        let rail_edge = geom_rail(pseudo, *geom, rail)?;
        let primary = eu::primary_edgeuse(pseudo.brep(), rail_edge)?
            .ok_or_else(|| invalid("rail without an edge use"))?;
        let mate = eu::mate(pseudo.brep(), primary)?
            .ok_or_else(|| invalid("rail edge use without a mate"))?;
        pseudo.set_edgeuse_uv_curve(mate, Some(Curve::from(uv_curve)), true, true)
    }
}

/// The solver members `SmMakeCurveBlendSIH::SmoothOutIntersection` reaches.
impl crate::blend::fillet_solver::curve_blend_sih::SmoothingSolver for IntersectorSolver<'_> {
    fn original_face_has_surface(&self, face: crate::topology::FaceId) -> Result<bool> {
        let target = self
            .brep
            .as_deref()
            .ok_or_else(|| invalid("no target B-rep for the rail faces"))?;
        Ok(target.face(face)?.surface.is_some())
    }

    fn setup_offset_radius(&mut self, tsect: &TsectPnt) -> Result<f64> {
        self.pre()?;
        let mut radius = 0.0;
        let r = self.ops.setup_offset_values(tsect, Some(&mut radius));
        self.synced(r).map(|()| radius)
    }

    fn base_natural_uv_domain(&self, rail: usize) -> Result<Extent2d> {
        Ok(offset_surface(&*self.ops, rail)?
            .base_surface()
            .natural_uv_domain_if_built())
    }

    fn rail_surface(&self, rail: usize) -> Result<Surface> {
        Ok(Surface::from(
            offset_surface(&*self.ops, rail)?.surface.clone(),
        ))
    }

    fn this_approx_tol_3d(&self) -> f64 {
        self.ops.solver().approx_tol_3d
    }
}

#[cfg(test)]
mod c7_tests {
    use super::*;
    use crate::intersect::surface_intersector::p1::IntersectionPointType;
    use crate::nurbs::b_spline_surface::BSplineSurface;

    fn bilinear(p: [[f64; 3]; 4]) -> Surface {
        let [a, b, c, d] = p.map(Vec3::from);
        Surface::from(BSplineSurface::create_bilinear_surface(a, b, c, d).unwrap())
    }

    #[test]
    fn point_intersection_runs_the_fillet_driver_and_copies_back() {
        let k = Kernel::default();
        let surfaces = [
            bilinear([
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
            ]),
            bilinear([
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.0, 1.0],
            ]),
        ];
        let d = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let mut fi: TraceIntersector<'_> =
            FilletIntersector::new(&k, &surfaces[0], &d, &surfaces[1], &d, None).unwrap();
        let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
        let mut target = Brep::new();
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let mut points = vec![TsectPnt::new(), TsectPnt::new()];
        points[0].curve_parameter = 5.0;
        points[0].point_type = IntersectionPointType::Crossing;
        let args = PointIntersectionArgs {
            extend_before: false,
            extend_after: false,
            start_dir: Some(Vec3::new(1.0, 0.0, 0.0)),
            approx_tol_3d: 1.0e-3,
            ang_tol_rad: 0.1,
        };
        let e =
            do_point_intersection(&mut fi, &mut solver, &mut cx, &mut points, args).unwrap_err();
        // the base solver cannot evaluate the first point (no surfaces / chunk C6),
        // which the fillet ComputePointValues reports; no dispatch gap any more
        assert!(!matches!(
            e,
            SolidError::Unported {
                unit: "intersect.surface_intersector_p4",
                ..
            }
        ));
        // DoPointIntersection's writes to the first point came back
        assert_eq!(points[0].curve_parameter, -1.0);
        assert_eq!(points[0].point_type, IntersectionPointType::Unknown);
        assert_eq!(points[1].curve_parameter, 0.0);
        assert_eq!(fi.base.base.this_approx_tol_3d, 1.0e-3);
        assert_eq!(fi.base.base.this_ang_tol_rad, 0.1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::edge_support::FanParameter;
    use crate::blend::fillet_custom_solver::SurfaceId;
    use crate::blend::fillet_solver::p1::{OffsetSurfaceSlot, RolledEdge};
    use crate::primitive::api_primitives::create_box;
    use crate::topology::FaceId;

    /// A solver whose `PointOnPlaneSolve` is scripted: the first call fails, with a
    /// cancellation where `cancelled` and with an ordinary solver failure otherwise, and every
    /// later call finds a section. `calls` counts them.
    struct EndSeedOps {
        solver: FilletSolver,
        cancelled: bool,
        calls: usize,
    }

    impl FilletSolverOps for EndSeedOps {
        fn solver(&self) -> &FilletSolver {
            &self.solver
        }
        fn solver_mut(&mut self) -> &mut FilletSolver {
            &mut self.solver
        }
        fn point_on_plane_solve(
            &mut self,
            _k: &Kernel,
            _brep: Option<&mut Brep>,
            _plane_origin: Point3,
            _plane_normal: Vec3,
            _uv_domain1: &Extent2d,
            _uv_domain2: &Extent2d,
            _uv1: Point2,
            _uv2: Point2,
            _point: &mut TsectPnt,
        ) -> Result<bool> {
            self.calls += 1;
            if self.calls > 1 {
                return Ok(true);
            }
            if self.cancelled {
                Err(SolidError::cancelled("end section"))
            } else {
                Err(fail(SolverFailure::NoSingleCurveFoot { count: 0 }))
            }
        }
    }

    /// The support of a rail that left `face` for an edge, as far as the end's seed reads it:
    /// an offset surface (here over the face's own surface, not over an edge's pipe).
    fn end_seed_support(k: &Kernel, target: &Brep, face: FaceId) -> Surface {
        let own = target.face(face).unwrap().surface.clone().unwrap();
        Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(k, 0.5, own, false, 0).unwrap(),
        )
    }

    /// A box, a solver on its first edge marked as resting on two edges (both rails rolled,
    /// both supports offset surfaces, both ends extended) and the setup state of that edge
    /// with no trace point.
    fn two_edge_end(k: &mut Kernel, cancelled: bool) -> (Brep, EndSeedOps, CalcState) {
        let target = create_box(k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0, 30.0).unwrap();
        let edge = *target.edge_list().first().unwrap();
        // one use of the edge on each of its two faces
        let mut sides: Vec<(EdgeuseId, FaceId)> = Vec::new();
        for &edgeuse in &target.edge(edge).unwrap().edgeuses {
            if let Some(face) = eu::face(&target, edgeuse).unwrap() {
                if sides.iter().all(|&(_, other)| other != face) {
                    sides.push((edgeuse, face));
                }
            }
        }
        let [(use0, face0), (use1, face1)] = <[(EdgeuseId, FaceId); 2]>::try_from(sides).unwrap();
        let support0 = end_seed_support(k, &target, face0);
        let support1 = end_seed_support(k, &target, face1);
        let mut solver = FilletSolver::new(1.0e-5, 0.01, 0.01);
        solver.edgeuses = [Some(use0), Some(use1)];
        solver
            .set_surface(
                0,
                Some(OffsetSurfaceSlot {
                    key: 0,
                    surface: OffsetSurface::new(k, 0.5, support0.clone(), SurfaceId::Free(0), 0)
                        .unwrap(),
                }),
            )
            .unwrap();
        solver
            .set_surface(
                1,
                Some(OffsetSurfaceSlot {
                    key: 1,
                    surface: OffsetSurface::new(k, 0.5, support1.clone(), SurfaceId::Free(1), 0)
                        .unwrap(),
                }),
            )
            .unwrap();
        let rolled = RolledEdge {
            edge,
            fan: FanParameter::U,
        };
        solver.rolled_edges = [Some(rolled), Some(rolled)];
        solver.extend_before = true;
        solver.extend_after = true;
        let curve = target.edge(edge).unwrap().curve.clone().unwrap();
        let ivl = target.edge(edge).unwrap().interval;
        let st = CalcState::new(
            curve,
            ivl,
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            [Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
            [support0, support1],
            FilletGeomId(0),
            false,
        );
        let ops = EndSeedOps {
            solver,
            cancelled,
            calls: 0,
        };
        (target, ops, st)
    }

    /// #44976: the two-edge seed's solve failing with an ordinary error at the edge's start is
    /// no section there, and the trace still takes the section of the edge's end.
    #[test]
    fn an_ordinary_error_of_the_two_edge_end_seed_leaves_the_other_end_its_section() {
        let mut k = Kernel::default();
        let (mut target, mut ops, mut st) = two_edge_end(&mut k, false);
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        c2_trace_to_edge_ends(&mut ops, &mut cx, &mut st).unwrap();
        // both ends reached the two-edge solve: the start's failed, the end's is the point
        assert_eq!(ops.calls, 2);
        assert_eq!(st.tsect_pnts.len(), 1);
        // the same at the edge's end, asked for alone
        ops.calls = 0;
        let none = c2_edge_end_section(&mut ops, &mut cx, &mut st, 1, false).unwrap();
        assert_eq!(none, None);
        assert_eq!(ops.calls, 1);
        assert_eq!(st.tsect_pnts.len(), 1);
    }

    /// #44976: a cancellation in the two-edge seed's solve leaves as it is, the other end not
    /// tried.
    #[test]
    fn a_cancelled_two_edge_end_seed_is_passed_on() {
        let mut k = Kernel::default();
        let (mut target, mut ops, mut st) = two_edge_end(&mut k, true);
        let mut fillets = FilletBrep::new();
        let mut cx = Cx {
            k: &k,
            target: &mut target,
            fillets: &mut fillets,
            solvers: GeometrySolvers::Indexed(&[]),
            error_info: None,
        };
        let err = c2_trace_to_edge_ends(&mut ops, &mut cx, &mut st).unwrap_err();
        assert!(matches!(err, SolidError::Cancelled { .. }), "{err:?}");
        assert_eq!(ops.calls, 1);
        assert!(st.tsect_pnts.is_empty());
    }

    #[test]
    fn seed_section_error_keeps_going_on_ordinary_errors_only() {
        // an ordinary error at a seed's end: no section there, the other end is tried
        let none: Result<Option<TsRef>> = seed_section_error(invalid("no section"));
        assert_eq!(none.unwrap(), None);
        let none: Result<Option<TsRef>> =
            seed_section_error(fail(SolverFailure::NoSingleCurveFoot { count: 0 }));
        assert_eq!(none.unwrap(), None);
        // a cancellation leaves as it is
        let err = seed_section_error::<TsRef>(SolidError::cancelled("end section")).unwrap_err();
        assert!(matches!(err, SolidError::Cancelled { .. }), "{err:?}");
        assert!(err.is_unported_or_cancelled());
    }

    #[test]
    fn store_handles_write_back_to_their_storage() {
        let mut fillets = FilletBrep::new();
        let mut store = TsectStore::default();
        let a = store.alloc(TsectPnt::new());
        let b = store.alloc(TsectPnt::new());
        assert_eq!((a, b), (TsRef::Local(0), TsRef::Local(1)));
        let mut snap = store.snapshot(&fillets, &[b, a]).unwrap();
        snap[0].curve_parameter = 2.0;
        snap[1].curve_parameter = 1.0;
        store.write_back(&mut fillets, &[b, a], &snap).unwrap();
        assert_eq!(store.get(&fillets, a).unwrap().curve_parameter, 1.0);
        assert_eq!(store.get(&fillets, b).unwrap().curve_parameter, 2.0);
        assert!(store.get(&fillets, TsRef::Local(2)).is_err());
        assert!(store.write_back(&mut fillets, &[a], &snap).is_err());
    }
}
