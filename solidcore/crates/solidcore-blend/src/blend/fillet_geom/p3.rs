//! Fillet geometry, part 3: the corner dispatchers of the fillet vertex and fillet edge
//! (`CalcCornerVertGeom`, `CalcCornerEdgeGeom`), the mate vertex and the
//! fillet/fillet intersection edge, recomputing a fillet geometry's surface through all
//! of its rail ends (`ReCalcFilletGeom`) and splitting a fillet geometry in two
//! topologically (`TopologySplit`).
//!
//! Upstream: `source/SMLib/src/SmFilletGeom.cpp`, `source/SMLib/inc/SmFilletGeom.h`.
//!
//! | Rust                                     | Upstream                              |
//! |------------------------------------------|---------------------------------------|
//! | [`FilletBrep::calc_corner_vert_geom`]    | `SmFilletVertex::CalcCornerVertGeom`  |
//! | [`FilletBrep::calc_mate_geom`], [`FilletBrep::calc_mate_geom_with`] | `SmFilletVertex::CalcMateGeom` |
//! | [`FilletBrep::calc_corner_edge_geom`]    | `SmFilletEdge::CalcCornerEdgeGeom`    |
//! | [`FilletBrep::calc_edge_fillet_int_fillet`] | `SmFilletEdge::CalcFilletIntFillet` |
//! | [`FilletBrep::re_calc_fillet_geom`]      | `SmFilletGeom::ReCalcFilletGeom`      |
//! | [`FilletBrep::re_calc_fillet_geom_through`] | none (#2406: `ReCalcFilletGeom` through an End's sections) |
//! | [`FilletBrep::calc_cross_sections`]      | the tail of `SmFilletGeom::ReCalcFilletGeom` |
//! | [`FilletBrep::topology_split`]           | `SmFilletGeom::TopologySplit`         |
//! | [`new_solver_fillet_geom`]               | `SmFilletGeom(pFilletSolver, eType)` with a base `SmFilletSolver` (CO-PORTED from `blend.fillet_geom_p5`) |
//!
//! Deviations:
//! - **Failures (#15034).** A step that fails here through the kernel's fault (an
//!   object or record the kernel built that is not there, a vertex without a fillet
//!   geometry, a rail without two edge uses, a closest-point solve over a bounded interval
//!   that did not return one point) is a [`BlendFailure::Defect`] whose reason (one of the
//!   named `const`s at the end of the file) says why, built where it happens (its origin is
//!   that file and line) and keeping upstream's status for the goldens:
//!   `SM_ERR_NULL_POINTER` for a `NER`, `SM_ERR` otherwise. A fillet-by-fillet edge neither
//!   of whose vertices is placed carries the vertices' statuses, which decide its class
//!   ([`BlendFailure::FilletXFilletEndsUnplaced`]). The fillet surfaces' intersection and
//!   the end drops onto its curve keep the error of the call that failed as their cause; a
//!   search that can find nothing on valid geometry is a named cause: an intersection with
//!   no curve ([`BlendFailure::FilletsMeetInNoCurve`]), an end vertex the drop finds no
//!   point for ([`BlendFailure::FilletEndOffIntersectionCurve`]), a trace that misses a
//!   rail end ([`BlendFailure::TraceMissesRailEnd`]). Where a failed drop matters to the
//!   caller, the edge's status says so (`EndPntDropFailure`), not the error.
//! - **Object model.** As in `blend.fillet_geom_p1`, `this` is a pseudo-B-rep id of the
//!   [`FilletBrep`] (`self`); the target B-rep the vertex classifications and the
//!   solvers' edge uses refer to is `target`. `GetFilletSolver()` of a geometry is an
//!   opaque [`FilletSolverId`]: the dispatchers resolve it in the caller's `solvers`
//!   table (index `id.0`); `ReCalcFilletGeom` and `TopologySplit` take their geometry's
//!   solver directly (`&mut dyn FilletSolverOps` for the virtual `SetupOffsetValues`);
//!   the solver's geometries (`GetFirstFilletGeom`, `GetLastFilletGeom`) are this
//!   pseudo B-rep's [`FilletGeomId`]s.
//!   `GetFilletExecutive()->GetPseudoBrep()` (unit `blend.fillet_executive_p1`) is
//!   `self`; a solver without an executive is [`SolidError::InvalidInput`] (upstream
//!   dereferences `NULL`). The `SmContext` of the corner or solver is the [`Kernel`].
//! - **Recursion.** `CalcMateGeom` computes its main vertex first through
//!   `CalcCornerVertGeom`, which recurses into `CalcMateGeom` when the main vertex is a
//!   mate too. Upstream does not bound this (a cycle of mates overflows the stack);
//!   here the nesting is bounded by [`MAX_MATE_DEPTH`] (upstream's corners nest it at
//!   most once) and deeper nesting is [`SolidError::InvalidInput`], which propagates
//!   through the ignored status of the inner call.
//! - **Statuses.** `SER`/`NER` failures are errors (`SM_ERR`, `SM_ERR_NULL_POINTER`);
//!   ignored upstream statuses (the main vertex's `CalcCornerVertGeom`,
//!   `SmExtent1d::SetMinMax` of the trim interval) are ignored here too, except that
//!   [`SolidError::Unported`] always propagates. A `NULL` dereference upstream (a
//!   missing primary edge use, mate, vertex, vertex use or solver) is
//!   `SM_ERR_NULL_POINTER`; a classification object of the wrong kind where upstream
//!   casts blindly is [`SolidError::InvalidInput`].
//! - **Offset surfaces.** `ReCalcFilletGeom` evaluates the solver's own first offset
//!   surface after `SetupOffsetValues` (so an offset the solver changes is seen) and
//!   tests the closure, seams and extension of copies of the solver's offsets wrapped
//!   as a [`Surface`] (their evaluations dispatch to the offset, as upstream's virtual
//!   calls do).
//! - **Fillet intersector.** `ReCalcFilletGeom` builds the
//!   [`fillet_intersector::FilletIntersector`] over copies of the solver's offset
//!   surfaces (as the offset tests above). Its `DoPointIntersection` runs
//!   the base driver with the fillet overrides ([`fillet_intersector::FilletIntersector::do_point_intersection`]),
//!   stepping through the solver as `IntersectorSolver` (`blend.fillet_solver_p4`).
//! - **Analytic fillets.** `CalcConeFilletGeom` / `CalcTorusFilletGeom`
//!   (`blend.fillet_solver_p2`) read copies of the sorted vertex uses' points
//!   (`SmTArray<SmTsectPnt*>` upstream; the builders only read them).
//!   With `fixes.fillet_exact_round_classes` (WR-669, the SolidCraft fork's
//!   tangency-labs/smlib@b5f2867 and 7ac037e) they are `ClassifyExactBlend` and
//!   `CalcExactFilletGeom(.., TRUE)` instead (`blend::fillet_exact`), with errors passed on,
//!   and only when there are points.
//! - **Unported callees.** `SmFilletEdge::CalcCrossSection` (`blend.fillet_geom_p5`)
//!   after the intersection reads only the recalculated geometry's own solver; a
//!   neighbour's is a port invariant (`SolidError::PortInvariant`; finding `blend.fillet_geom_p3--calc-cross-section-neighbour-unreachable`). After a failed
//!   intersection in the edge's `CalcFilletIntFillet`,
//!   `SmFilletCorner::RecordFilletError` (`blend.fillet_corner_p2`) records into the
//!   caller's [`ErrorInfo`] (a scratch record when the caller has none; the
//!   dispatchers' vertex and edge calculators of parts 2, 4, 5 and 6 are called); in
//!   `TopologySplit` the executive's `GetFilletCornerOfVertex` and corner table are the
//!   caller's [`SplitCorners`] ([`NoCorners`] for a caller without an executive: a
//!   `NULL` corner is `SM_ERR_NULL_POINTER`, where upstream dereferences it).
//! - **Topology edits.** `TopologySplit`'s `pThisRail->Remove(pEndEU)`
//!   (`SmOwningTopology::Remove`) unlinks the edge use from the rail's list and clears
//!   its edge, as `blend.fillet_geom_p1`'s destructors unlink uses; `PostInsert`
//!   appends it to the new rail's list. The new fillet vertex (`new (pPseudoBrep)
//!   SmFilletVertex()`, CO-PORTED in `blend.fillet_geom_p1`) is a pseudo-B-rep vertex
//!   at the origin with an unknown type and no corner.
//! - **Tests.** The standalone runner cannot call `TopologySplit`: C++ needs a real
//!   `SmFilletExecutive` (it calls `GetFilletCornerOfVertex`). The executive part 3
//!   teardrop checkpoints exercise the split through that real executive; this
//!   file's unit tests also check its early error paths and vertex allocation.

use crate::blend::fillet_corner::p3::{ExecutiveErrorObject, FilletCorner};
use crate::blend::fillet_custom_solver::OffsetSurface;
use crate::blend::fillet_executive::p3::ErrorInfo;
use crate::blend::fillet_intersector;
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps, FilletSurfaceGenerator};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, FilletSetUp};
use crate::error::{ignored, EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::geom_utility::p1::line_closest_point;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::vector2d::Point2;
use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex, TsectPnt};
use crate::intersect::surface_intersector::p4::PointIntersectionOptions;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::edgeuse::p1::{self as eu1, primary_edgeuse};
use crate::topology::{Brep, EdgeId, EdgeuseId, Vertex, VertexId, VertexuseId};

use super::p1::{
    check_seam_on, check_seam_out, evaluate_mate, set_surface_closure, CornerLookup, FilStatus,
    FilletBrep, FilletCornerId, FilletCornerType, FilletEdgeType, FilletErrorType, FilletGeom,
    FilletGeomId, FilletGeomType, FilletSolverId, FilletVertex, FilletVertexType,
};
use super::p2::{srf_srf_intersection, SrfSrfCurves, SrfSrfOptions};
use super::p4::set_edge_curve;
use super::p6::move_tsp;

const OP: &str = "blend::fillet_geom::p3";
const OP_MATE: &str = "blend::fillet_geom::p3::FilletBrep::calc_mate_geom";
const OP_CORNER_EDGE: &str = "blend::fillet_geom::p3::FilletBrep::calc_corner_edge_geom";
const OP_FIF: &str = "blend::fillet_geom::p3::FilletBrep::calc_edge_fillet_int_fillet";
const OP_RECALC: &str = "blend::fillet_geom::p3::FilletBrep::re_calc_fillet_geom";
const OP_SPLIT: &str = "blend::fillet_geom::p3::FilletBrep::topology_split";

/// The deepest nesting of `CalcMateGeom` -> `CalcCornerVertGeom` (a mate whose main
/// vertex is itself a mate). Upstream's corners nest it at most once.
pub const MAX_MATE_DEPTH: usize = 64;

fn invalid(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(operation, reason)
}

const fn srf(i: usize) -> SrfIndex {
    if i == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    }
}

/// The ends of a curve in the parameters that is one straight piece.
fn uv_line_ends(uv: &Curve) -> Option<[Point2; 2]> {
    let CurveKind::BSpline(line) = uv.kind() else {
        return None;
    };
    let (points, _) = line.control_polygon().ok()?;
    let [start, end] = points.as_slice() else {
        return None;
    };
    Some([Point2::new(start.x, start.y), Point2::new(end.x, end.y)])
}

/// Whether a traced intersection doubles back on itself: a leg of its control polygon runs against
/// the leg before it (legs no longer than [`EFF_ZERO_SQRT`] tell no direction). The trace gives each
/// point the direction the two surfaces cross in; a curve that advances turns by a small part of a
/// right angle from one leg to the next. Where the surfaces are one within the trace's tolerance they
/// cross in no direction: each point keeps the direction before it, up to the one the trace was given,
/// and is set down to the side of it (solidcraft#40417).
fn doubles_back(curve: &Curve) -> bool {
    let CurveKind::BSpline(traced) = curve.kind() else {
        return false;
    };
    let Ok((points, _)) = traced.control_polygon() else {
        return false;
    };
    let mut before: Option<Vec3> = None;
    for (&from, &to) in points.iter().zip(points.iter().skip(1)) {
        let leg = to - from;
        if leg.length() <= EFF_ZERO_SQRT {
            continue;
        }
        if before.is_some_and(|before| before.dot(leg) < 0.0) {
            return true;
        }
        before = Some(leg);
    }
    false
}

/// `smos_Min(a, b)`: `a < b ? a : b`.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// The solver `id` of the caller's table.
fn solver_of<'s>(
    solvers: &'s [FilletSolver],
    id: FilletSolverId,
    op: &'static str,
) -> Result<&'s FilletSolver> {
    usize::try_from(id.0)
        .ok()
        .and_then(|i| solvers.get(i))
        .ok_or_else(|| invalid(op, "fillet solver id not in the solver table"))
}

/// An offset surface as a [`Surface`] (a copy; its evaluations dispatch to the
/// offset, as upstream's virtual calls on the `SmOffsetSurface*` do).
fn offset_as_surface(s: &OffsetSurface) -> Surface {
    Surface::from(s.surface.clone())
}

/// `SmFilletGeom(pFilletSolver, eType)` for a base [`FilletSolver`] (CO-PORTED from
/// `blend.fillet_geom_p5`, as [`FilletGeom::new`] for a constant-radius-assisted
/// solver): no rails, curves or surface, unprocessed, with copies of the solver's
/// offset surfaces (a failed copy leaves `None`, as upstream ignores its status).
///
/// # Errors
///
/// [`SolidError::Unported`] from [`FilletSolver::surface`] (a geometry set for the
/// surfaces) or from a copy.
pub fn new_solver_fillet_geom(
    k: &Kernel,
    id: FilletSolverId,
    solver: &FilletSolver,
    geom_type: FilletGeomType,
) -> Result<FilletGeom> {
    let mut geom = FilletGeom::new(k, None, geom_type)?;
    geom.solver = Some(id);
    for (slot, i) in geom.off_surfs.iter_mut().zip(0..2usize) {
        *slot = match solver.surface(i)?.map(|s| &s.surface) {
            // SmOffsetSurface::Copy(); a failed copy leaves NULL
            Some(off) => ignored(off.surface.copy(k))?.map(|surface| OffsetSurface {
                surface,
                base_id: off.base_id,
            }),
            None => None,
        };
    }
    Ok(geom)
}

/// The fillet intersector `ReCalcFilletGeom` traces with (no solution objects; the
/// current fillet geometry is a pseudo-B-rep geometry id).
type FilletIntersector<'s> = fillet_intersector::FilletIntersector<'s, 's, NoObject, FilletGeomId>;

/// `sFI.DoPointIntersection(crContext, sTsectPnts, bExtendBefore, bExtendAfter,
/// pOptMarchDir, NULL, &dTolerance, &dAngTol, ...)`: writes each point's curve
/// parameter (negative when it is not on the traced curve).
///
/// The points are copied into the intersector's point arena, the inherited driver
/// runs with the `SmFilletIntersector` overrides
/// ([`fillet_intersector::FilletIntersector::do_point_intersection`], stepping through
/// `solver` as `IntersectorSolver`; `FlushCurve` stores into `pseudo`), and every
/// point is copied back whatever the result (the error is returned after the copy).
fn do_point_intersection(
    fi: &mut FilletIntersector<'_>,
    solver: &mut dyn FilletSolverOps,
    pseudo: &mut FilletBrep,
    k: &Kernel,
    tsect_pnts: &mut [TsectPnt],
    opts: &PointIntersectionOptions,
) -> Result<()> {
    use crate::blend::fillet_solver::p4::IntersectorSolver;

    let ids: Vec<_> = tsect_pnts
        .iter()
        .map(|p| fi.base.base.alloc_point(p.clone()))
        .collect();
    let trace = [
        fi.base.base.surface(SrfIndex::First),
        fi.base.base.surface(SrfIndex::Second),
    ];
    let r = match IntersectorSolver::new(solver, trace) {
        Ok(mut is) => fi
            .do_point_intersection(&mut is, pseudo, k, &ids, opts)
            .map(|_| ()),
        Err(e) => Err(e),
    };
    for (p, &id) in tsect_pnts.iter_mut().zip(&ids) {
        p.clone_from(fi.base.base.point(id)?);
    }
    r
}

/// Whether `c` is of a kind derived from `SmBSplineCurve` (`SM_CAST_PTR` succeeds):
/// a B-spline, `SmLine`, `SmEllipse`/`SmCircle`, `SmHyperbola` or `SmParabola`.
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

impl FilletBrep {
    /// The intersection point of vertex use `vu` (what `sm_MoveTSP` reads of it).
    fn tsect_of(&self, vu: VertexuseId) -> Result<TsectPnt> {
        Ok(self.fillet_vertexuse(vu)?.tsect_pnt().clone())
    }

    // ---- SmFilletVertex -------------------------------------------------------------

    /// `SmFilletVertex::CalcCornerVertGeom`: computes vertex `v` by its type (nothing
    /// for a processed vertex, an `SM_FV_FILLET_X_EDGEUSE` or an unhandled type).
    /// `target` is the B-rep being filleted (the vertices' classification objects and
    /// the solvers' edge uses); `solvers` resolves the geometries' solvers.
    ///
    /// # Errors
    ///
    /// Those of the type's calculator (`corners` resolves the vertex's corner for the
    /// calculators of `blend.fillet_geom_p2`, `p4` and `p5`).
    pub fn calc_corner_vert_geom(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        target: &mut Brep,
        solvers: &mut [FilletSolver],
    ) -> Result<()> {
        self.corner_vert_geom(k, v, corners, target, solvers, 0)
    }

    fn corner_vert_geom(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        target: &mut Brep,
        solvers: &mut [FilletSolver],
        depth: usize,
    ) -> Result<()> {
        let fv = self.fillet_vertex(v)?;
        if fv.is_processed() {
            return Ok(());
        }

        // switch on FilletVertex->m_eType
        match fv.fillet_vertex_type() {
            FilletVertexType::RailXRail => self.calc_rail_int_rail(k, v, corners, solvers, target),
            FilletVertexType::RailXEdgeuse => {
                self.calc_rail_int_edgeuse(k, v, None, corners, solvers, target)
            }
            FilletVertexType::OnVertex => self.calc_vert_on_vert(v, target),
            FilletVertexType::FilletXFillet => {
                self.calc_fillet_int_fillet(k, v, corners, solvers, target)
            }
            FilletVertexType::RailXExtendedEdgeuse => {
                self.calc_rail_int_extended_edgeuse(k, v, corners, solvers, target)
            }
            FilletVertexType::FilletX2Fillets => {
                self.calc_fillet_int_2_fillets(k, v, corners, solvers, target)
            }
            FilletVertexType::OnCrossSection => {
                self.calc_vert_on_cross_section(k, v, None, corners, solvers, target)
            }
            FilletVertexType::Setback => self.calc_set_back_vert(k, v, corners, solvers, target),
            // the fork's SM_FV_JOIN_SECTION (543d25a; WR-697)
            FilletVertexType::JoinSection => self.calc_join_section(k, v, corners, solvers, target),
            FilletVertexType::Mate => self.mate_geom(k, v, corners, target, solvers, depth),
            // SM_FV_FILLET_X_EDGEUSE and default
            _ => Ok(()),
        }
    }

    /// `SmFilletVertex::CalcMateGeom`: places mate vertex `v` on the rail opposite its
    /// main vertex (`GetMate(0)`, computed first) at the main vertex's solver point,
    /// evaluated on the target face `v` is classified to (`sm_EvaluateMate`), and
    /// marks it processed. When the main vertex cannot be computed, or has no
    /// classification object, or `v` has no rail-end vertex use on the geometry, `v`
    /// stays unprocessed (success).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without a main vertex (the caller's set-up,
    /// [`FilletSetUp::MateMainVertex`]), solver or face; `SM_ERR` when `v` is on no rail of a fillet geometry; [`SolidError::InvalidInput`] for a
    /// classification object of the wrong kind, a main vertex without a rail-end
    /// vertex use (upstream dereferences `NULL`), a solver missing from `solvers` or
    /// mates nested deeper than [`MAX_MATE_DEPTH`]; those of
    /// `FindIndexOfRailXSideEdgeuse` and [`evaluate_mate`]; [`SolidError::Unported`]
    /// from the main vertex's calculation.
    pub fn calc_mate_geom(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        target: &mut Brep,
        solvers: &mut [FilletSolver],
    ) -> Result<()> {
        self.mate_geom(k, v, corners, target, solvers, 0)
    }

    fn mate_geom(
        &mut self,
        k: &Kernel,
        v: VertexId,
        corners: CornerLookup<'_>,
        target: &mut Brep,
        solvers: &mut [FilletSolver],
        depth: usize,
    ) -> Result<()> {
        self.calc_mate_geom_with(
            k,
            v,
            target,
            solvers,
            depth,
            |fb, target, solvers, main| {
                fb.corner_vert_geom(k, main, corners, target, solvers, depth + 1)
            },
            |solvers, target, solver_id, side| {
                solver_of(solvers, solver_id, OP_MATE)?
                    .find_index_of_rail_x_side_edgeuse(target, side)
            },
        )
    }

    /// [`FilletBrep::calc_mate_geom`] at mate nesting `depth` against the caller's
    /// solver store `solvers`: `main` computes the main vertex (`CalcCornerVertGeom`
    /// at `depth + 1`) and `rail_x_side` is the geometry solver's
    /// `FindIndexOfRailXSideEdgeuse`.
    ///
    /// # Errors
    ///
    /// As [`FilletBrep::calc_mate_geom`], with `main`'s and `rail_x_side`'s errors.
    #[allow(clippy::too_many_arguments)]
    pub fn calc_mate_geom_with<S: ?Sized>(
        &mut self,
        k: &Kernel,
        v: VertexId,
        target: &mut Brep,
        solvers: &mut S,
        depth: usize,
        main: impl FnOnce(&mut Self, &mut Brep, &mut S, VertexId) -> Result<()>,
        rail_x_side: impl FnOnce(&mut S, &Brep, FilletSolverId, EdgeuseId) -> Result<usize>,
    ) -> Result<()> {
        if depth >= MAX_MATE_DEPTH {
            return Err(invalid(
                OP_MATE,
                "mate vertices nested deeper than MAX_MATE_DEPTH",
            ));
        }

        // our mate (which is the 'real' fillet vertex) must be done first.
        let main_fv = self.fillet_vertex(v)?.mate(0).ok_or_else(|| {
            Failure::new(
                OP_MATE,
                BlendFailure::FilletSetUpInvalid(FilletSetUp::MateMainVertex),
            )
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
        })?;
        if !self.fillet_vertex(main_fv)?.is_processed() {
            // upstream ignores this status; fork 9b7cd48 passes it on (SER)
            main(self, target, solvers, main_fv)?;
        }
        if !self.fillet_vertex(main_fv)?.is_processed() {
            return Ok(());
        }

        // Calculating Main's geom can cause us to be calculated also.
        if self.fillet_vertex(v)?.is_processed() {
            return Ok(());
        }

        // Just work from the first FilletGeom.
        let geoms = self.vertex_fillet_geoms(v)?;

        // check state - at least 1 railEdge must be connected to this vertex
        let fillet_geom = *geoms.first().ok_or_else(|| defect(OP_MATE, MATE_NO_RAIL))?;

        // We have to figure out which rail of the FilletGeom we're on.
        let other_side_eu = match self.fillet_vertex(main_fv)?.point_class_object() {
            None => return Ok(()),
            Some(EntityRef::Edgeuse(eu)) => eu,
            Some(_) => {
                return Err(invalid(
                    OP_MATE,
                    "main vertex classification object is not an edge use",
                ))
            }
        };

        let solver_id = self
            .geom(fillet_geom)?
            .fillet_solver()
            .ok_or_else(|| broken_link(OP_MATE, GEOM_NO_SOLVER))?;
        let rail_index = rail_x_side(solvers, target, solver_id, other_side_eu)?;
        let rail_index = 1 - rail_index; // We're on the opposite rail.

        let main_vtx_use = self
            .vu_at_rail_end(main_fv, Some(fillet_geom), None, None)?
            .ok_or_else(|| invalid(OP_MATE, "main vertex without a rail-end vertex use"))?;
        let uv = self
            .fillet_vertexuse(main_vtx_use)?
            .tsect_pnt()
            .uv_pos(srf(rail_index));

        if self
            .vu_at_rail_end(v, Some(fillet_geom), None, None)?
            .is_none()
        {
            return Ok(());
        }

        let face = match self.fillet_vertex(v)?.point_class_object() {
            Some(EntityRef::Face(f)) => f,
            None => return Err(broken_link(OP_MATE, VERTEX_NOT_CLASSIFIED)),
            Some(_) => return Err(invalid(OP_MATE, "classification object is not a face")),
        };

        // compute sPnt = pFace->Surface(sUV), use ExtendedSurface as needed
        let pnt = evaluate_mate(k, target, face, uv)?;

        // set mate outputs
        let fv = self.fillet_vertex_mut(v)?;
        fv.set_original_uv(uv);
        self.set_vertex_point(v, pnt)?;
        self.fillet_vertex_mut(v)?.set_status(FilStatus::Processed);
        Ok(())
    }

    // ---- SmFilletEdge ---------------------------------------------------------------

    /// `SmFilletEdge::CalcCornerEdgeGeom`: computes edge `e` (made by a fillet corner)
    /// by its type (nothing for rails, precomputed, blending, cliff, split-face and
    /// unknown edges). `target` is the B-rep being filleted; `corners` resolves the
    /// edge's corner for the calculators that read it (a corner computing its own edges
    /// passes [`CornerLookup::of_corner`]: upstream asserts the edge is the corner's
    /// own, in debug builds only).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for an edge without a fillet corner; those of
    /// [`CornerLookup::corner`] and of the type's calculator.
    pub fn calc_corner_edge_geom(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_corner_edge_geom_with_error_info(k, e, corners, solvers, target, None)
    }

    /// [`Self::calc_corner_edge_geom`] with an optional [`ErrorInfo`] sink for
    /// `SmFilletCorner::RecordFilletError`.
    ///
    /// # Errors
    /// As [`Self::calc_corner_edge_geom`].
    pub fn calc_corner_edge_geom_with_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corners: CornerLookup<'_>,
        solvers: &mut [FilletSolver],
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        // check state - filletEdge must have been generated by a filletCorner
        let fe = self.fillet_edge(e)?;
        let corner = fe
            .fillet_corner()
            .ok_or_else(|| broken_link(OP_CORNER_EDGE, FE_NO_CORNER))?;

        // switch on FilletEdge->m_eType to pass the call along
        match fe.fillet_edge_type() {
            FilletEdgeType::CrossSection => {
                self.calc_cross_section(k, e, Some(corner), corners, solvers, target)
            }
            FilletEdgeType::FilletXFillet => self.calc_edge_fillet_int_fillet_with_error_info(
                k,
                e,
                Some(corner),
                corners,
                solvers,
                target,
                error_info,
            ),
            FilletEdgeType::FilletXSideFace => self.calc_fillet_int_side_face_with_error_info(
                k,
                e,
                Some(corner),
                corners,
                solvers,
                target,
                error_info,
            ),
            FilletEdgeType::RailRailInterpolation => {
                self.calc_rail_rail_interpolation(k, e, Some(corner), corners, solvers, target)
            }
            FilletEdgeType::OnEdge => {
                // the fork's 63c7962: the edge along a side edge continued across seams'
                // vertices
                let c = corners.corner(corner)?;
                let (vertex, tol, roll_over) =
                    (c.filleted_vertex(), c.tangency_tol_radians, c.roll_over);
                let into_body = self.side_edge_runs_into_body(k, e, target, c)?;
                self.calc_edge_on_edge_at_corner(k, e, target, vertex, tol, roll_over, into_body)
            }
            FilletEdgeType::OnExtendEdge => {
                self.calc_edge_on_extended_edge(k, e, Some(corner), corners, target)
            }
            FilletEdgeType::FilletEnd => {
                let c = corners.corner(corner)?;
                self.calc_fillet_end(k, e, target, Some(c), solvers)
            }
            FilletEdgeType::SetbackRail | FilletEdgeType::RailExtension => {
                let c = corners.corner(corner)?;
                self.calc_set_back_rail(k, e, target, Some(c), solvers)
            }
            // SM_FE_RAIL, SM_FE_PRECOMPUTED, SM_FE_BLENDING_RAIL, SM_FE_CLIFF_RAIL,
            // SM_FE_SPLIT_FACE, SM_FE_UNKNOWN
            _ => Ok(()),
        }
    }

    /// Whether an end of corner edge `e` (one on a side edge) lies on that side edge's line carried
    /// on inside the body ([`rail_end_inside_body`]).
    ///
    /// # Errors
    /// Those of the edge's end lookups and of the test.
    fn side_edge_runs_into_body(
        &self,
        k: &Kernel,
        e: EdgeId,
        target: &mut Brep,
        corner: &FilletCorner,
    ) -> Result<bool> {
        let (start, end) = edge::start_end_vertices(self.brep(), e)?;
        for fv in [start, end].into_iter().flatten() {
            if super::p6::rail_end_inside_body(k, target, self, corner, fv)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Dispatch an actual corner edge using retained solver/surface context.
    /// Concrete operations not yet connected to this context remain explicit.
    ///
    /// # Errors
    /// Actual corner/context resolution or selected calculator failures.
    pub fn calc_corner_edge_geom_with_context(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corners: CornerLookup<'_>,
        context: &mut impl super::p5::FilletEdgeContext,
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_corner_edge_geom_with_context_and_error_info(k, e, corners, context, target, None)
    }

    /// [`Self::calc_corner_edge_geom_with_context`] with an optional [`ErrorInfo`] sink
    /// for `SmFilletCorner::RecordFilletError` (the live executive's error record).
    ///
    /// # Errors
    /// As [`Self::calc_corner_edge_geom_with_context`].
    pub fn calc_corner_edge_geom_with_context_and_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corners: CornerLookup<'_>,
        context: &mut impl super::p5::FilletEdgeContext,
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        let edge = self.fillet_edge(e)?;
        let corner = edge
            .fillet_corner()
            .ok_or_else(|| broken_link(OP_CORNER_EDGE, FE_NO_CORNER))?;
        match edge.fillet_edge_type() {
            FilletEdgeType::CrossSection => self.calc_cross_section_with_lookup_live(
                k,
                e,
                Some(corner),
                corners,
                &|id| context.solver(id),
                target,
            ),
            FilletEdgeType::FilletXSideFace => self
                .calc_fillet_int_side_face_with_context_and_error_info(
                    k,
                    e,
                    Some(corner),
                    corners,
                    context,
                    target,
                    error_info,
                ),
            FilletEdgeType::FilletXFillet => self
                .calc_edge_fillet_int_fillet_with_context_and_error_info(
                    k,
                    e,
                    Some(corner),
                    corners,
                    context,
                    target,
                    error_info,
                ),
            FilletEdgeType::OnEdge => {
                // the fork's 63c7962: the edge along a side edge continued across seams'
                // vertices
                let c = corners.corner(corner)?;
                let (vertex, tol, roll_over) =
                    (c.filleted_vertex(), c.tangency_tol_radians, c.roll_over);
                let into_body = self.side_edge_runs_into_body(k, e, target, c)?;
                self.calc_edge_on_edge_at_corner(k, e, target, vertex, tol, roll_over, into_body)
            }
            FilletEdgeType::RailRailInterpolation => self
                .calc_rail_rail_interpolation_with_context(
                    k,
                    e,
                    Some(corner),
                    corners,
                    &mut *context,
                    target,
                ),
            FilletEdgeType::OnExtendEdge => self.calc_edge_on_extended_edge_with_context(
                k,
                e,
                Some(corner),
                corners,
                context,
                target,
            ),
            FilletEdgeType::FilletEnd => {
                let c = corners.corner(corner)?;
                self.calc_fillet_end_with_lookup(k, e, target, Some(c), &|id| context.solver(id))
            }
            FilletEdgeType::SetbackRail | FilletEdgeType::RailExtension => {
                let c = corners.corner(corner)?;
                self.calc_set_back_rail_with_lookup(k, e, target, Some(c), &|id| context.solver(id))
            }
            _ => Ok(()),
        }
    }

    /// Not upstream (solidcraft#37076): the edge between two fillets that meet at a slight
    /// turn, where the intersector found no curve through both its ends. The fillets are
    /// tangent to one smooth face, and so to each other, where the edge starts on it. Where that
    /// face bends there (a flat top running on into a round), two curves of the fillets'
    /// intersection cross at the start, and the trace leaves along the other one; the fillets
    /// part so slowly beside it that a trace from the far end can miss it too. The edge is then
    /// the curve on one fillet joining the two points, where it is proved to lie on the other
    /// within `tol` ([`lifted_trim`]). `None` where it is not proved with either fillet first.
    ///
    /// # Errors
    ///
    /// A cancellation or an unported callee: any other failure to draw or prove the curve is no
    /// curve.
    ///
    /// [`lifted_trim`]: crate::blend::blend_corner::proved_trim::lifted_trim
    fn line_on_both_fillets(
        &self,
        k: &Kernel,
        [start, end]: [VertexId; 2],
        [surface1, surface2]: [&Surface; 2],
        tol: f64,
    ) -> Result<Option<SrfSrfCurves>> {
        for (swapped, on, across) in [(false, surface1, surface2), (true, surface2, surface1)] {
            let (curve_3d, uv, lifted) =
                match self.line_on_one_fillet(k, [start, end], on, across, tol) {
                    Ok(Some(found)) => found,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Ok(None) | Err(_) => continue,
                };
            let (uv_curve1, uv_curve2) = if swapped { (lifted, uv) } else { (uv, lifted) };
            return Ok(Some(SrfSrfCurves {
                curve_3d: Some(curve_3d),
                uv_curve1: Some(uv_curve1),
                uv_curve2: Some(uv_curve2),
            }));
        }
        Ok(None)
    }

    /// [`Self::line_on_both_fillets`] drawn on the fillet surface `on`: the curve, its trim there
    /// and its trim proved on `across`.
    fn line_on_one_fillet(
        &self,
        k: &Kernel,
        [start, end]: [VertexId; 2],
        on: &Surface,
        across: &Surface,
        tol: f64,
    ) -> Result<Option<(Curve, Curve, Curve)>> {
        let drawn = super::p4::create_uv_curve(k, self, start, end, false, on, tol)?;
        let Some(uv) = drawn.uv_curve1 else {
            return Ok(None);
        };
        let surfaces = [on, across];
        if drawn.curve_3d.is_none() {
            // not upstream (solidcraft#40416): a line straight in the parameters turns where
            // the surface changes its scale, and past what an edge's curve may turn there the
            // line that keeps its heading is the edge, where it is proved too
            let steady = match uv_line_ends(&uv) {
                Some(ends) => ignored(super::steady_line::steady_line(k, on, ends))?.flatten(),
                None => None,
            };
            if let Some(steady) = steady {
                let found = self.edge_along(k, [start, end], surfaces, steady, None, tol);
                if let Some(Some(found)) = ignored(found)? {
                    return Ok(Some(found));
                }
            }
        }
        self.edge_along(k, [start, end], surfaces, uv, drawn.curve_3d, tol)
    }

    /// [`Self::line_on_one_fillet`] along the curve `uv` in the parameters of `on`: `curve`, or
    /// `uv` lifted to space, that trim and the one proved on `across`. `None` where the curve
    /// does not run from `start` to `end`.
    fn edge_along(
        &self,
        k: &Kernel,
        [start, end]: [VertexId; 2],
        [on, across]: [&Surface; 2],
        uv: Curve,
        curve: Option<Curve>,
        tol: f64,
    ) -> Result<Option<(Curve, Curve, Curve)>> {
        let curve = if let Some(curve) = curve {
            curve
        } else {
            let domain = on.natural_uv_domain_with_nurb(k)?;
            on.lift_curve(k, &domain, &uv, &uv.natural_interval(), tol / 10.0, false)?
                .curve
        };
        let span = curve.natural_interval();
        for (t, vertex) in [(span.min(), start), (span.max(), end)] {
            let off = curve
                .evaluate_point(k, t)?
                .distance(self.vertex_point(vertex)?);
            if off.is_nan() || off > tol {
                return Ok(None);
            }
        }
        let lifted = crate::blend::blend_corner::proved_trim::lifted_trim(k, across, &curve, tol)?;
        Ok(lifted.map(|lifted| (curve, uv, lifted)))
    }

    /// `SmFilletEdge::CalcFilletIntFillet(crContext, pCorner)`: the edge where two
    /// fillet surfaces meet. Adds the edge's uses to their geometries' side edge uses;
    /// with both end vertices processed, trims the edge's 3D curve and both UV trim
    /// curves to the parameters of the end points dropped onto the 3D curve; when the
    /// curve is not computed yet, the surface/surface intersection of the two fillet
    /// surfaces through the end points makes it and its UV curves instead (`SetCurve`,
    /// `SetUVCurve`). `corner` is the fillet corner that made the edge (upstream asserts
    /// it is the edge's own, in debug builds only).
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` for a use without fillet geometry, a geometry without
    /// fillet surface, a missing primary edge use, mate, vertex or solver, or (without a
    /// 3D curve) an edge without fillet corner (upstream reads its context); `SM_ERR`
    /// when neither end vertex is processed, or (status
    /// `SM_FE_END_PNT_DROP_FAILURE`) when an end point does not drop onto the curve;
    /// [`SolidError::InvalidInput`] for a solver missing from `solvers`; those of
    /// `DropPoint` and `Trim` (a missing UV trim curve is `SM_ERR_NULL_POINTER`) and of
    /// the intersection; [`SolidError::Unported`] for an unprocessed end vertex or from
    /// the intersection.
    pub fn calc_edge_fillet_int_fillet(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
    ) -> Result<()> {
        self.calc_edge_fillet_int_fillet_with_error_info(
            k, e, corner, corners, solvers, target, None,
        )
    }

    /// [`Self::calc_edge_fillet_int_fillet`] with an optional [`ErrorInfo`] sink for
    /// `SmFilletCorner::RecordFilletError`.
    ///
    /// # Errors
    /// As [`Self::calc_edge_fillet_int_fillet`].
    #[allow(clippy::too_many_arguments)]
    pub fn calc_edge_fillet_int_fillet_with_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        solvers: &[FilletSolver],
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        self.calc_edge_fillet_int_fillet_with_context_and_error_info(
            k,
            e,
            corner,
            corners,
            &super::p5::IndexedEdgeContext {
                solvers,
                corners,
                op: OP_FIF,
            },
            target,
            error_info,
        )
    }

    /// [`Self::calc_edge_fillet_int_fillet_with_error_info`] resolving the
    /// geometries' solvers through `context` (a live executive's retained solvers).
    ///
    /// # Errors
    /// As [`Self::calc_edge_fillet_int_fillet`], with `context`'s resolution failures.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
    pub fn calc_edge_fillet_int_fillet_with_context_and_error_info(
        &mut self,
        k: &Kernel,
        e: EdgeId,
        corner: Option<FilletCornerId>,
        corners: CornerLookup<'_>,
        context: &impl super::p5::FilletEdgeContext,
        target: &mut Brep,
        error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    ) -> Result<()> {
        // locals: get filletSurface FilletGeoms
        let prim_eu = primary_edgeuse(self.brep(), e)?
            .ok_or_else(|| broken_link(OP_FIF, FE_NO_PRIMARY_EU))?;
        let mate_eu =
            eu1::mate(self.brep(), prim_eu)?.ok_or_else(|| broken_link(OP_FIF, EU_NO_MATE))?;
        let fillet_geom1 = self.fillet_edgeuse(prim_eu)?.fillet_geom();
        let fillet_geom2 = self.fillet_edgeuse(mate_eu)?.fillet_geom();
        let fillet_geom1 = fillet_geom1.ok_or_else(|| broken_link(OP_FIF, EU_NO_GEOM))?;
        let fillet_geom2 = fillet_geom2.ok_or_else(|| broken_link(OP_FIF, EU_NO_GEOM))?;

        // add this FilletEdge->Edgeuses to FilletGeoms Side Edgeuse lists
        self.geom_mut(fillet_geom1)?
            .add_side_fillet_edgeuse(prim_eu);
        self.geom_mut(fillet_geom2)?
            .add_side_fillet_edgeuse(mate_eu);

        // get FilletEdge->Vertices
        let start_fv =
            edge::vertex(self.brep(), e)?.ok_or_else(|| broken_link(OP_FIF, FE_NO_VERTEX))?;
        let end_fv = edge::other_vertex(self.brep(), e, Some(start_fv))?
            .ok_or_else(|| broken_link(OP_FIF, FE_NO_VERTEX))?;
        let start_processed = self.fillet_vertex(start_fv)?.is_processed();
        let end_processed = self.fillet_vertex(end_fv)?.is_processed();

        // check state - at least one FilletEdge->Vertex is processed
        if !start_processed && !end_processed {
            return Err(SolidError::blend(
                OP_FIF,
                BlendFailure::FilletXFilletEndsUnplaced {
                    start: self.fillet_vertex(start_fv)?.status(),
                    end: self.fillet_vertex(end_fv)?.status(),
                },
            ));
        }

        // when either vertex is not processed pass the call to
        // SmFilletVertex::CalcFilletIntFillet
        if !start_processed {
            return self.calc_fillet_int_fillet_with_context(k, start_fv, corners, context, target);
        }
        if !end_processed {
            return self.calc_fillet_int_fillet_with_context(k, end_fv, corners, context, target);
        }

        // get intersecting filletSurfaces and FilletSolvers
        let g1 = self.geom(fillet_geom1)?;
        let g2 = self.geom(fillet_geom2)?;
        let fil_solver1 = context.solver(
            g1.fillet_solver()
                .ok_or_else(|| broken_link(OP_FIF, GEOM_NO_SOLVER))?,
        )?;
        let fil_solver2 = context.solver(
            g2.fillet_solver()
                .ok_or_else(|| broken_link(OP_FIF, GEOM_NO_SOLVER))?,
        )?;
        let fillet_surface1 = g1
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_FIF, GEOM_NO_SURFACE))?;
        let fillet_surface2 = g2
            .fillet_surface(None)?
            .ok_or_else(|| broken_link(OP_FIF, GEOM_NO_SURFACE))?;

        // pick appoxTol and angTol as tightest filletSolver tolerances
        let approx_tol = smos_min(fil_solver1.approx_tol_3d, fil_solver2.approx_tol_3d);
        let ang_tol = smos_min(fil_solver1.ang_tol_rad, fil_solver2.ang_tol_rad);

        // SM_CAST_PTR(SmBSplineCurve, GetCurve()): NULL for a kind not derived from it
        let has_3d_curve = self
            .brep()
            .edge(e)?
            .curve
            .as_ref()
            .is_some_and(is_b_spline_kind);

        // when 3D curve has not yet been calculated
        if !has_3d_curve {
            // Use 2-pts intersector - which can try the global surf/surf intersector as a
            // last resort
            let start_pnt = self.vertex_point(start_fv)?;
            let end_pnt = self.vertex_point(end_fv)?;
            let mut dir = end_pnt - start_pnt;
            // m_cpCorner->GetContext(): the edge's own corner is dereferenced
            self.fillet_edge(e)?
                .fillet_corner()
                .ok_or_else(|| broken_link(OP_FIF, FE_NO_CORNER))?;
            // &sDir is both the start and the end direction: the two-point intersection
            // unitises it in place before it reads the end direction
            let end_dir = dir.unitize_or_z();
            let xsect = srf_srf_intersection(
                k,
                Some(start_pnt),
                Some(end_pnt),
                Some(&mut dir),
                Some(end_dir),
                fillet_surface1,
                fillet_surface2,
                approx_tol,
                ang_tol,
                SrfSrfOptions {
                    skip_two_pnts_intersection: false,
                    ref_point: None,
                    closed_by_start_direction: false,
                    heading_side_only: false,
                },
            );
            let xsect = match xsect {
                Err(err)
                    if matches!(
                        err.blend_failure(),
                        Some(BlendFailure::SrfSrfNoCurveThroughEnds { .. })
                    ) =>
                {
                    let surfaces = [fillet_surface1, fillet_surface2];
                    self.line_on_both_fillets(k, [start_fv, end_fv], surfaces, approx_tol)?
                        .ok_or(err)
                }
                // not upstream (solidcraft#40417): a trace that doubles back is no edge. The two
                // fillets are one surface along it, and the line drawn on one and proved on the
                // other is; without one the trace stays
                Ok(traced) if traced.curve_3d.as_ref().is_some_and(doubles_back) => {
                    let surfaces = [fillet_surface1, fillet_surface2];
                    let ends = [start_fv, end_fv];
                    let line = match self.line_on_both_fillets(k, ends, surfaces, approx_tol) {
                        // (a step the proof cannot take is no line, as the trace was the edge)
                        Err(SolidError::Unported { .. }) => None,
                        line => line?,
                    };
                    Ok(line.unwrap_or(traced))
                }
                traced => traced,
            };
            let (curve_3d, uv_curve1, uv_curve2) = match xsect {
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Ok(SrfSrfCurves {
                    curve_3d: Some(c),
                    uv_curve1,
                    uv_curve2,
                }) => (c, uv_curve1, uv_curve2),
                other => {
                    // error: sm_SrfSrfIntersection() failed or failed to produce a p3DCurve
                    self.fillet_edge_mut(e)?
                        .set_status(FilStatus::SurfIntFailure);
                    let c = corners
                        .corner(corner.ok_or_else(|| broken_link(OP_FIF, CORNER_NOT_PASSED))?)?;
                    let location = c
                        .filleted_vertex()
                        .and_then(|v| target.vertex(v).ok().map(|rec| rec.point))
                        .or_else(|| Some(start_pnt + (end_pnt - start_pnt) * 0.5));
                    record_fillet_error(
                        c,
                        error_info,
                        fillet_geom1,
                        fillet_geom2,
                        start_fv,
                        end_fv,
                        location,
                    );
                    // the intersection's error is kept as the cause; an intersection that
                    // found no curve is the empty search
                    return Err(match other {
                        Err(cause) => Failure::new(
                            OP_FIF,
                            BlendFailure::Defect {
                                why: FILLETS_INTERSECTION_FAILED,
                            },
                        )
                        .caused_by(cause)
                        .into_error(),
                        Ok(_) => SolidError::blend(
                            OP_FIF,
                            BlendFailure::FilletsMeetInNoCurve {
                                tolerance: approx_tol,
                            },
                        ),
                    });
                }
            };

            // set SmFilletEdge Curve and UVTrimCurves (SetCurve deletes the current UV
            // trim curves; SetOwner has no Rust counterpart)
            set_edge_curve(self.brep_mut(), e, Some(curve_3d))?;
            self.set_edgeuse_uv_curve(prim_eu, uv_curve1, true, true)?;
            self.set_edgeuse_uv_curve(mate_eu, uv_curve2, true, true)?;
            return Ok(());
        }

        // Trim the intersection curve by Start and End FilletPoint
        let start_pnt = self.vertex_point(start_fv)?;
        let end_pnt = self.vertex_point(end_fv)?;
        let curve_3d = self
            .brep()
            .edge(e)?
            .curve
            .as_ref()
            .ok_or_else(|| broken_link(OP_FIF, FE_CURVE_GONE))?;
        let mut trim_ivl = curve_3d.natural_interval();

        // drop StartFV->Point to 3DCurve
        let drop1 = curve_3d.drop_point(
            k,
            &trim_ivl,
            start_pnt,
            None,
            approx_tol * 10.0,
            None,
            SolverOperation::Minimize,
        );
        let param1 = match drop1 {
            Ok(d) if d.success => d.parameter,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            other => {
                // error: DropPoint to Curve from StartFV failed
                self.fillet_edge_mut(e)?
                    .set_status(FilStatus::EndPntDropFailure);
                return Err(end_drop_failed(other, false, approx_tol * 10.0));
            }
        };

        // drop EndFV->Point to 3DCurve
        let drop2 = self
            .brep()
            .edge(e)?
            .curve
            .as_ref()
            .ok_or_else(|| broken_link(OP_FIF, FE_CURVE_GONE))?
            .drop_point(
                k,
                &trim_ivl,
                end_pnt,
                None,
                approx_tol * 10.0,
                None,
                SolverOperation::Minimize,
            );
        let param2 = match drop2 {
            Ok(d) if d.success => d.parameter,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            other => {
                // error: DropPoint to Curve from EndFV failed
                self.fillet_edge_mut(e)?
                    .set_status(FilStatus::EndPntDropFailure);
                return Err(end_drop_failed(other, true, approx_tol * 10.0));
            }
        };

        // trim 3DCurve and UVTrimCurves to dropPoint parameter values
        // (SetMinMax's status is ignored: an inverted pair leaves the interval); fork
        // 9b7cd48 passes this on (SER)
        trim_ivl.set_min_max(param1, param2)?;
        // each Trim reads SmTol::GetZoneTol3d of the curve's holding edge (the 3D curve's
        // owner is this edge, set by every producer with SetOwner; a UV trim curve's is
        // its edge use, whose owner is the edge)
        let edge_tol = super::p5::held_curve_zone_tol_3d(k, self.brep(), Some(e))?;
        let prim_edge = self.brep().edgeuse(prim_eu)?.edge;
        let prim_tol = super::p5::held_curve_zone_tol_3d(k, self.brep(), prim_edge)?;
        let mate_edge = self.brep().edgeuse(mate_eu)?.edge;
        let mate_tol = super::p5::held_curve_zone_tol_3d(k, self.brep(), mate_edge)?;
        let brep = self.brep_mut();
        brep.edge_mut(e)?
            .curve
            .as_mut()
            .ok_or_else(|| broken_link(OP_FIF, FE_CURVE_GONE))?
            .trim_with_zone_tol(k, &mut trim_ivl, TrimMode::Notify, edge_tol)?;
        brep.edgeuse_mut(prim_eu)?
            .uv_trim_curve
            .as_mut()
            .ok_or_else(|| broken_link(OP_FIF, EU_NO_UV_CURVE))?
            .trim_with_zone_tol(k, &mut trim_ivl, TrimMode::Notify, prim_tol)?;
        brep.edgeuse_mut(mate_eu)?
            .uv_trim_curve
            .as_mut()
            .ok_or_else(|| broken_link(OP_FIF, EU_NO_UV_CURVE))?
            .trim_with_zone_tol(k, &mut trim_ivl, TrimMode::Notify, mate_tol)?;
        Ok(())
    }

    // ---- SmFilletGeom ---------------------------------------------------------------

    /// `SmFilletGeom::ReCalcFilletGeom(bIsAnalyticFillet, pOptMarchDir, pOptRefCurve)`:
    /// recreates geometry `g`'s fillet surface through all of its rail ends. The
    /// processed rail-end points (not mates or extended-edge-use ends) are projected
    /// onto the reference curve (`opt_ref_curve` for a corner fillet; else the target
    /// edge of the solver's first edge use: its 3D curve for a tangent roll-over, its
    /// edge uses' UV trim curves otherwise), sorted by that parameter without
    /// duplicates, and the fillet is traced through them (an analytic cone or torus
    /// when `is_analytic_fillet`); then the cross-section edges are recomputed and the
    /// geometry is processed. `solver` is `g`'s solver.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` without a reference curve, edge curve, rail or UV trim
    /// curve; `SM_ERR` for a rail without two edge uses or a point that does not
    /// project to exactly one curve point, or when the traced curve misses a point;
    /// [`SolidError::InvalidInput`] where upstream dereferences `NULL` (no solver, edge
    /// use, offset surface, vertex use); those of `SetupOffsetValues`, the offset
    /// evaluation and the curve solve; those of the analytic fillets' `Unported`
    /// callees (`blend.fillet_solver_p2`).
    pub fn re_calc_fillet_geom(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solver: &mut dyn FilletSolverOps,
        target: &Brep,
        is_analytic_fillet: bool,
        opt_march_dir: Option<Vec3>,
        opt_ref_curve: Option<&Curve>,
    ) -> Result<()> {
        self.re_calc_fillet_geom_through(
            k,
            g,
            solver,
            target,
            is_analytic_fillet,
            opt_march_dir,
            opt_ref_curve,
            [None, None],
        )
    }

    /// [`FilletBrep::re_calc_fillet_geom`] through `ends` as well: sections the
    /// geometry runs through before its first rail-end point (`ends[0]`) and after its
    /// last (`ends[1]`). Not upstream (#2406): a rail end on
    /// an End's plane (an extended-edge-use end) gives the trace no point, as upstream,
    /// so a geometry traced again up to such an End runs through the End's section
    /// there.
    ///
    /// # Errors
    /// As [`FilletBrep::re_calc_fillet_geom`].
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
    pub fn re_calc_fillet_geom_through(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solver: &mut dyn FilletSolverOps,
        target: &Brep,
        is_analytic_fillet: bool,
        opt_march_dir: Option<Vec3>,
        opt_ref_curve: Option<&Curve>,
        ends: [Option<&TsectPnt>; 2],
    ) -> Result<()> {
        let [end_before, end_after] = ends;
        // the rail-end points with the End's sections before and after them
        let with_ends = |pnts: Vec<TsectPnt>| -> Vec<TsectPnt> {
            end_before
                .cloned()
                .into_iter()
                .chain(pnts)
                .chain(end_after.cloned())
                .collect()
        };
        let skip_before = usize::from(end_before.is_some());
        let geom = self.geom(g)?;
        if geom.fillet_solver().is_none() {
            return Err(invalid(OP_RECALC, "fillet geometry without solver"));
        }
        let geom_type = geom.fillet_geom_type();

        let mut b3d_test = true;
        let mut edge_ivl = None;
        let mut curve: &Curve;
        if geom_type == FilletGeomType::CornerFillet {
            curve = opt_ref_curve.ok_or_else(|| broken_link(OP_RECALC, NO_REF_CURVE))?;
        } else {
            if geom_type != FilletGeomType::TangentRollover {
                b3d_test = false;
            }
            let eu0 = solver
                .solver()
                .edgeuse(0)?
                .ok_or_else(|| invalid(OP_RECALC, "solver without first edge use"))?;
            let e = eu1::edge(target, eu0)?
                .ok_or_else(|| invalid(OP_RECALC, "solver edge use without edge"))?;
            let edge = target.edge(e)?;
            edge_ivl = Some(edge.interval);
            curve = edge
                .curve
                .as_ref()
                .ok_or_else(|| broken_link(OP_RECALC, SOLVER_EDGE_NO_CURVE))?;
        }
        let ivl = curve.natural_interval();

        let is_closed_solver_edge =
            geom_type != FilletGeomType::CornerFillet && curve.is_closed(k, &ivl, 0.0)?;

        let off = |s: &dyn FilletSolverOps, i: usize| -> Result<OffsetSurface> {
            s.solver()
                .surface(i)?
                .map(|slot| slot.surface.clone())
                .ok_or_else(|| invalid(OP_RECALC, "solver without offset surface"))
        };
        let surf1 = off(&*solver, 0)?;
        let surf2 = off(&*solver, 1)?;
        let mut domain1 = surf1.surface.natural_uv_domain_with_nurb(k)?;
        let mut domain2 = surf2.surface.natural_uv_domain_with_nurb(k)?;
        let tolerance = solver.solver().approx_tol_3d;
        let ang_tol = solver.solver().ang_tol_rad;
        // Not upstream (#16948): on an unbounded curve (the line of an edge read from a record)
        // the length is the edge's, for a blend that rides an edge partway. Against the curve's
        // own every two rail ends are one, and the piece is traced from the first of them past the
        // others to the end of its surfaces. Other blends keep the curve's own: a round whose edge
        // goes on tangentially into an edge that is not rounded is refused by that
        // (`1207-fillet-bar-top-edge-after-boss-arc-round-partial-chain`), and with the edge's
        // length it would end in a step there
        let rides = solver.solver().ridden_edges.iter().any(|e| !e.is_empty());
        let scale = match edge_ivl {
            Some(on_edge) if rides && !ivl.is_bounded() => on_edge.length(),
            _ => ivl.length(),
        };

        let surf_closure1 = set_surface_closure(k, &offset_as_surface(&surf1), &domain1)?;
        let surf_closure2 = set_surface_closure(k, &offset_as_surface(&surf2), &domain2)?;

        let mut tsect_pnts: Vec<VertexuseId> = Vec::new();
        let mut proj_params: Vec<f64> = Vec::new();
        // each rail-end point's parameter on the solver edge, its edge use's
        // orientation (the rail's start or end) and whether its rail is a main rail (not one
        // split off it), in the order met, on a closed solver edge
        let mut projected: Vec<(f64, OrientType, bool)> = Vec::new();
        for jj in 0..2usize {
            if !b3d_test {
                let eu_on_surf = solver
                    .solver()
                    .edgeuse(jj)?
                    .ok_or_else(|| broken_link(OP_RECALC, SOLVER_NO_EU))?;
                curve = eu1::uv_trim_curve(target, eu_on_surf)?
                    .0
                    .ok_or_else(|| broken_link(OP_RECALC, SOLVER_EU_NO_UV_CURVE))?;
            }

            let geom = self.geom(g)?;
            let mut all_rails = vec![geom.rail(jj)];
            let others = if jj == 0 {
                &geom.other_rails1
            } else {
                &geom.other_rails2
            };
            all_rails.extend(others.iter().copied().map(Some));

            for (rail_index, rail) in all_rails.into_iter().enumerate() {
                let rail = rail.ok_or_else(|| broken_link(OP_RECALC, GEOM_NO_RAIL))?;
                let fil_eus = self.brep().edge(rail)?.edgeuses.clone();
                if fil_eus.len() != 2 {
                    return Err(defect(OP_RECALC, RAIL_NOT_TWO_USES));
                }
                for eu in fil_eus {
                    let vu = self
                        .brep()
                        .edgeuse(eu)?
                        .vertexuse
                        .ok_or_else(|| invalid(OP_RECALC, "edge use without vertex use"))?;
                    let fv = self
                        .brep()
                        .vertexuse(vu)?
                        .vertex
                        .ok_or_else(|| invalid(OP_RECALC, "vertex use without vertex"))?;
                    let fv = self.fillet_vertex(fv)?;
                    if fv.status() == FilStatus::Unprocessed
                        || fv.fillet_vertex_type() == FilletVertexType::Mate
                        || fv.fillet_vertex_type() == FilletVertexType::RailXExtendedEdgeuse
                    {
                        continue;
                    }

                    let tol = EFF_ZERO;
                    let mut tsect = self.fillet_vertexuse(vu)?.tsect_pnt().clone();
                    let mut uv = tsect.uv_pos(SrfIndex::First);
                    if check_seam_out(surf1.base_surface(), &mut uv, tol, surf_closure1) {
                        *tsect.uv_pos_mut(SrfIndex::First) = uv;
                    }
                    let mut uv = tsect.uv_pos(SrfIndex::Second);
                    if check_seam_out(surf2.base_surface(), &mut uv, tol, surf_closure2) {
                        *tsect.uv_pos_mut(SrfIndex::Second) = uv;
                    }
                    self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);

                    let pnt = if b3d_test {
                        // Do a 3D test
                        if tsect.point_type == IntersectionPointType::Unknown
                            || tsect.crv_pos().is_undef()
                        {
                            let uv_pt = tsect.uv_pos(SrfIndex::First);
                            if uv_pt.x == -BIG_DOUBLE || uv_pt.y == -BIG_DOUBLE {
                                continue;
                            }
                            solver.setup_offset_values(&tsect, None)?;
                            let p = solver
                                .solver_mut()
                                .surface_mut(0)?
                                .ok_or_else(|| invalid(OP_RECALC, "solver without offset surface"))?
                                .surface
                                .surface
                                .evaluate_point_extending(k, uv_pt)?;
                            *tsect.crv_pos_mut() = p;
                            self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(&tsect);
                        }
                        tsect.crv_pos()
                    } else {
                        // Do a 2D test
                        let uv = tsect.uv_pos(srf(jj));
                        let p = Point3::new(uv.x, uv.y, 0.0);
                        if p.x == -BIG_DOUBLE || p.y == -BIG_DOUBLE {
                            continue;
                        }
                        p
                    };

                    let solutions = curve.global_point_solve::<NoObject>(
                        k,
                        &ivl,
                        SolverOperation::Minimize,
                        pnt,
                        tol,
                        SolutionRequested::Single,
                        &GlobalPointSolveOptions::default(),
                    )?;
                    if solutions.len() != 1 {
                        return Err(defect(OP_RECALC, RECALC_NO_FOOT));
                    }
                    let mut t = solutions
                        .get(0)
                        .ok_or_else(|| defect(OP_RECALC, RECALC_CHECKED_SOLUTION))?
                        .start
                        .param(0)?;

                    if ivl.is_value_on_boundary(t, EFF_ZERO).0 {
                        let pv = curve.evaluate(k, t, 1, true, true)?;
                        let (p0, p1) = match pv.as_slice() {
                            [p0, p1, ..] => (*p0, *p1),
                            _ => return Err(defect(OP_RECALC, NO_FIRST_DERIVATIVE)),
                        };
                        let adjustment = line_closest_point(p0, p1, pnt);
                        t += adjustment;
                    }

                    if b3d_test
                        && is_closed_solver_edge
                        && ivl.is_value_on_boundary(t, EFF_ZERO).0
                        && eu1::orientation(self.brep(), eu)? == OrientType::Opposite
                    {
                        t = ivl.max();
                    }

                    if let Some(index_of_insert) =
                        sorted_insert_index(&proj_params, t, EFF_ZERO_SQRT * scale)
                    {
                        proj_params.insert(index_of_insert, t);
                        self.fillet_vertexuse_mut(vu)?
                            .tsect_pnt_mut()
                            .curve_parameter = -BIG_DOUBLE;
                        tsect_pnts.insert(index_of_insert, vu);
                    }

                    if is_closed_solver_edge {
                        let orientation = eu1::orientation(self.brep(), eu)?;
                        projected.push((t, orientation, rail_index == 0));
                    }
                } // end loop on both edgeuses of this rail
            } // end loop on all rails on this side
        } // end loop on both main rails, sorting SmTsectPnts

        // Not upstream (#17016): on a closed solver edge the geometry runs forward along the
        // edge from its start (its main rails' starts, the edge uses of the same orientation)
        // to its end, through the rails split off them in order. When a rail's end lies
        // before that start (the main rails' own, or, once they are split, the last split-off
        // rail's, which ends the geometry), the geometry runs across the edge's seam, and
        // each point before the start lies past the seam: one period on. Upstream sorts such
        // points by their parameter as they are (moving only an end exactly on the seam, and
        // only in the 3D test), so the last piece of a round
        // split by rollover, which ends at the seam, was traced from the seam the long way
        // round to its start and its rails trimmed to a negative interval. A 2D test drops
        // the end to the edge's UV trim curve from its section's UV point, so it lands near
        // the seam, not on it. The points are first sorted as upstream does, as they are met,
        // so a geometry that fails part way (a missing rail, an offset that cannot be set up)
        // leaves them as upstream does; only a geometry that wraps then has its points before
        // the start moved after the others.
        if is_closed_solver_edge {
            if let Some(start) = seam_wrap_start(&projected) {
                // the points before the start lie one period on: after the others, in the
                // order they are sorted in (each lies past every point from the start on)
                let (past_seam, from_start): (Vec<_>, Vec<_>) = tsect_pnts
                    .iter()
                    .copied()
                    .zip(proj_params.iter().copied())
                    .partition(|(_, t)| *t < start);
                tsect_pnts = from_start
                    .into_iter()
                    .chain(past_seam)
                    .map(|(vu, _)| vu)
                    .collect();
            }
        }

        let mut fillet_created = false;
        let exact_classes = k.fixes.fillet_exact_round_classes
            || matches!(solver.solver().fsg, Some(FilletSurfaceGenerator::Conic));
        if exact_classes
            && is_analytic_fillet
            && geom_type != FilletGeomType::TangentRollover
            && !tsect_pnts.is_empty()
        {
            // Not upstream (WR-669, the SolidCraft fork's tangency-labs/smlib@b5f2867 and
            // 7ac037e): rebuilt exactly by the round's class (`ClassifyExactBlend`,
            // `CalcExactFilletGeom(.., this, TRUE)`); errors are passed on
            let tsects = with_ends(
                tsect_pnts
                    .iter()
                    .map(|&vu| Ok(self.fillet_vertexuse(vu)?.tsect_pnt().clone()))
                    .collect::<Result<Vec<TsectPnt>>>()?,
            );
            let first = tsects
                .first()
                .ok_or_else(|| invalid(OP_RECALC, "no rail-end point"))?;
            let tried = solidcore_kernel::attempts::begin("blend.recalc_exact");
            let blend = crate::blend::fillet_exact::classify_exact_blend(solver, k, target, first)?;
            fillet_created = crate::blend::fillet_exact::calc_exact_fillet_geom(
                solver,
                k,
                target,
                self,
                &blend,
                &tsects,
                Some(g),
                true,
            )?;
            if fillet_created {
                tried.built();
            } else {
                tried.none("not an exact class: traced");
            }
        } else if !exact_classes
            && is_analytic_fillet
            && geom_type != FilletGeomType::TangentRollover
        {
            // Create analytics (the solver reads copies of the vertex uses' points)
            let tsects = with_ends(
                tsect_pnts
                    .iter()
                    .map(|&vu| Ok(self.fillet_vertexuse(vu)?.tsect_pnt().clone()))
                    .collect::<Result<Vec<TsectPnt>>>()?,
            );
            let cone =
                FilletSolver::calc_cone_fillet_geom(solver, k, target, self, &tsects, Some(g));
            fillet_created = match ignored(cone)? {
                Some(()) => true,
                None => ignored(FilletSolver::calc_torus_fillet_geom(
                    solver,
                    k,
                    target,
                    self,
                    &tsects,
                    Some(g),
                ))?
                .is_some(),
            };
        }

        if !fillet_created {
            let fi_surf1 = offset_as_surface(&off(&*solver, 0)?);
            let fi_surf2 = offset_as_surface(&off(&*solver, 1)?);
            solver.setup_offset_extension(k, &fi_surf1, &mut domain1)?;
            solver.setup_offset_extension(k, &fi_surf2, &mut domain2)?;
            // Setup FilletIntersector
            let mut fi =
                FilletIntersector::new(k, &fi_surf1, &domain1, &fi_surf2, &domain2, Some(g))?;

            let mut extend_before = false;
            let mut extend_after = false;
            let fs = solver.solver();
            if fs.first_fillet_geom()? == g {
                extend_before = fs.extend_before;
            }
            if fs.last_fillet_geom()? == g {
                extend_after = fs.extend_after;
            }

            let march_dir = if let Some(d) = opt_march_dir {
                d
            } else {
                let rail0 = self
                    .geom(g)?
                    .rail(0)
                    .ok_or_else(|| invalid(OP_RECALC, "fillet geometry without rail"))?;
                if self.brep().edge(rail0)?.curve.is_some() {
                    edge::end_tangent(k, self.brep(), rail0, true)?
                } else {
                    let first = *tsect_pnts
                        .first()
                        .ok_or_else(|| invalid(OP_RECALC, "no rail-end point"))?;
                    self.fillet_vertexuse(first)?.tsect_pnt().crv_deriv()
                }
            };

            let mut success = true;
            let mut done_checking_seams = false;
            let mut i_try = 0;

            while !done_checking_seams {
                let mut pnts = with_ends(
                    tsect_pnts
                        .iter()
                        .map(|&vu| self.fillet_vertexuse(vu).map(|r| r.tsect_pnt().clone()))
                        .collect::<Result<Vec<_>>>()?,
                );
                let traced = do_point_intersection(
                    &mut fi,
                    &mut *solver,
                    self,
                    k,
                    &mut pnts,
                    &PointIntersectionOptions {
                        extend_before_start: extend_before,
                        extend_after_end: extend_after,
                        start_direction: Some(march_dir),
                        end_direction: None,
                        approx_tol_3d: Some(tolerance),
                        ang_tol_rad: Some(ang_tol),
                    },
                );
                // the points are the vertex uses' SmTsectPnts upstream (written in
                // place even when the call fails): copy them back before SER(eStat)
                for (&vu, p) in tsect_pnts.iter().zip(pnts.iter().skip(skip_before)) {
                    self.fillet_vertexuse_mut(vu)?.set_tsect_pnt(p);
                }
                traced?;

                success = true;
                for &vu in tsect_pnts.iter().skip(1) {
                    if self.fillet_vertexuse(vu)?.tsect_pnt().curve_parameter < 0.0 {
                        success = false;
                        break;
                    }
                }
                if success {
                    break; // Break out of while not bDoneCheckingSeams
                }

                i_try += 1;
                let last_tsp_idx = tsect_pnts.len().saturating_sub(1);
                // Not upstream (#17016): on a closed solver edge the points are in the order
                // the geometry runs, exactly: by their parameter along the edge, a piece that
                // crosses the edge's seam taking its points past the seam one period on (above).
                // A point on a closed surface's seam then only needs its UV moved to the
                // seam's other side; upstream's sm_MoveTSP would also reorder it by the traced
                // curve's tangent at the first point, whose sense need not be the march's (the
                // tangent the intersector reports runs either way along the curve), and so
                // put a piece's seam end before its start.
                // sm_CheckSeamOn(pSurf, sTsectPnts[i]->UVPos(which), ..) takes the UV by
                // reference: a point on a seam moves to the other side in the vertex
                // use's own SmTsectPnt, which the next DoPointIntersection try traces
                let on_seam =
                    |fb: &mut Self, s: &OffsetSurface, i: usize, which: SrfIndex, closure| {
                        let vu = *tsect_pnts
                            .get(i)
                            .ok_or_else(|| invalid(OP_RECALC, "no rail-end point"))?;
                        let uv = fb
                            .fillet_vertexuse_mut(vu)?
                            .tsect_pnt_mut()
                            .uv_pos_mut(which);
                        Ok::<_, SolidError>(check_seam_on(
                            &offset_as_surface(s),
                            uv,
                            tolerance,
                            closure,
                        ))
                    };
                // case 1 .. 4 fall through to the next when not on a seam
                if i_try == 1 {
                    if on_seam(self, &off(&*solver, 0)?, 0, SrfIndex::First, surf_closure1)? {
                        if !is_closed_solver_edge {
                            // fork 9b7cd48 passes this on (SER)
                            move_tsp(&mut tsect_pnts, 0, last_tsp_idx, |vu| self.tsect_of(*vu))?;
                        }
                        continue;
                    }
                    i_try += 1;
                }
                if i_try == 2 {
                    if on_seam(
                        self,
                        &off(&*solver, 0)?,
                        last_tsp_idx,
                        SrfIndex::First,
                        surf_closure1,
                    )? {
                        if !is_closed_solver_edge {
                            // fork 9b7cd48 passes this on (SER)
                            move_tsp(&mut tsect_pnts, last_tsp_idx, 0, |vu| self.tsect_of(*vu))?;
                        }
                        continue;
                    }
                    i_try += 1;
                }
                if i_try == 3 {
                    if on_seam(self, &off(&*solver, 1)?, 0, SrfIndex::Second, surf_closure2)? {
                        if !is_closed_solver_edge {
                            // fork 9b7cd48 passes this on (SER)
                            move_tsp(&mut tsect_pnts, 0, last_tsp_idx, |vu| self.tsect_of(*vu))?;
                        }
                        continue;
                    }
                    i_try += 1;
                }
                if i_try == 4
                    && on_seam(
                        self,
                        &off(&*solver, 1)?,
                        last_tsp_idx,
                        SrfIndex::Second,
                        surf_closure2,
                    )?
                {
                    if !is_closed_solver_edge {
                        // fork 9b7cd48 passes this on (SER)
                        move_tsp(&mut tsect_pnts, last_tsp_idx, 0, |vu| self.tsect_of(*vu))?;
                    }
                    continue;
                }
                // case 4 without a seam, and default: that's all.
                done_checking_seams = true;
            } // end while not bDoneCheckingSeams

            if !success {
                let mut missed = 0;
                for &vu in tsect_pnts.iter().skip(1) {
                    if self.fillet_vertexuse(vu)?.tsect_pnt().curve_parameter < 0.0 {
                        missed += 1;
                    }
                }
                return Err(SolidError::blend(
                    OP_RECALC,
                    BlendFailure::TraceMissesRailEnd {
                        missed,
                        points: tsect_pnts.len(),
                    },
                ));
            }
        } // end if Not bFilletCreated

        self.calc_cross_sections(k, g, solver.solver(), target)?;
        self.geom_mut(g)?.status = FilStatus::Processed;
        Ok(())
    }

    /// The tail of `SmFilletGeom::ReCalcFilletGeom`: each cross-section edge of geometry
    /// `g` (`CalcCrossSection(crContext)`, no corner) on its surface, `solver` its
    /// geometry's solver. Also run (#2406) for a piece of a rollover that keeps its round
    /// and is not traced again.
    ///
    /// # Errors
    ///
    /// Those of [`FilletBrep::calc_cross_section_with_lookup`]; `SM_ERR_NULL_POINTER` for
    /// a geometry without solver.
    pub fn calc_cross_sections(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        solver: &FilletSolver,
        target: &Brep,
    ) -> Result<()> {
        let mut edges = Vec::new();
        self.geom(g)?.fillet_edges(&mut edges);
        for e in edges {
            if self.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::CrossSection {
                // CalcCrossSection(crContext): no corner. It reads the solvers of the
                // edge's geometries: this geometry's is `solver`.
                let own = self
                    .geom(g)?
                    .fillet_solver()
                    .ok_or_else(|| broken_link(OP_RECALC, GEOM_NO_SOLVER))?;
                let own_solver: &FilletSolver = solver;
                let resolve = |id: FilletSolverId| -> Result<&FilletSolver> {
                    if id == own {
                        return Ok(own_solver);
                    }
                    // A port invariant, not a missing port: no geometry's m_vEdges holds a
                    // cross-section edge whose mate use has another solver's geometry
                    // (CreateEndCurve gives the primary use none; TopologySplit leaves the
                    // mate without one), so upstream's CalcCrossSection never reads a
                    // neighbouring geometry's solver here; see
                    // finding `blend.fillet_geom_p3--calc-cross-section-neighbour-unreachable`
                    Err(SolidError::port_invariant(
                        OP_RECALC,
                        "a cross-section edge never needs another geometry's solver here",
                    ))
                };
                self.calc_cross_section_with_lookup(
                    k,
                    e,
                    None,
                    CornerLookup::default(),
                    &resolve,
                    target,
                )?;
            }
        }
        Ok(())
    }

    /// `SmFilletGeom::TopologySplit(rpNewFilletGeom, eNewGeomType)`: splits geometry
    /// `g` in two. Both rails (their last pieces after a roll-over) get a new vertex
    /// before their end: the end edge use moves to a new rail of a new geometry of
    /// type `new_geom_type`, the two new vertices (rail end and mate) are joined by a
    /// cross-section edge between the geometries and given to the fillet corner at the
    /// split's end, and the side edge uses of that corner move to the new geometry.
    /// `solver` is `g`'s solver (`solver_id` its id); `target` holds its edge. Returns
    /// the new geometry (`rpNewFilletGeom`), added to this pseudo B-rep.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` when a rail has no rail-end vertex use at its end or the
    /// solver's edge has no vertex; [`SolidError::InvalidInput`] where upstream
    /// dereferences `NULL` (no solver executive, rail or vertex); those of the
    /// topology queries, of [`FilletBrep::make_rail_edgeuse_on`] (its corner,
    /// [`SolidError::Unported`] at `blend.fillet_corner_p1`) and
    /// [`FilletBrep::make_fillet_edge`]; [`SolidError::Unported`] for the corner calls
    /// after them.
    pub fn topology_split(
        &mut self,
        k: &Kernel,
        g: FilletGeomId,
        new_geom_type: FilletGeomType,
        solver_id: FilletSolverId,
        solver: &FilletSolver,
        target: &Brep,
        corners: &mut dyn SplitCorners,
    ) -> Result<FilletGeomId> {
        // 1. initialize output value - a new SmFilletGeom (the 2nd child geom)
        // GetFilletExecutive()->GetPseudoBrep() is this pseudo B-rep (checked first, so
        // the error path leaves no orphan geometry; upstream dereferences NULL here)
        if solver.executive.is_none() {
            return Err(invalid(OP_SPLIT, "solver without fillet executive"));
        }
        let new_fillet_geom =
            self.add_geom(new_solver_fillet_geom(k, solver_id, solver, new_geom_type)?);

        let geom_type = self.geom(g)?.fillet_geom_type();
        let mut new_vert = [None; 2];

        // 2. for both rail Edges - split the railEdge topology
        for this_rail_idx in 0..2usize {
            let geom = self.geom(g)?;
            let mut this_rail = geom.rail(this_rail_idx);
            // when a railcurve has been split into pieces due to rollover get the last piece
            if this_rail_idx == 0 && !geom.other_rails1.is_empty() {
                this_rail = geom.other_rails1.last().copied();
            } else if this_rail_idx == 1 && !geom.other_rails2.is_empty() {
                this_rail = geom.other_rails2.last().copied();
            }
            let this_rail =
                this_rail.ok_or_else(|| invalid(OP_SPLIT, "fillet geometry without rail"))?;

            // get pThisRail's vertices
            let start_vert = edge::vertex(self.brep(), this_rail)?;
            let end_vert = edge::other_vertex(self.brep(), this_rail, start_vert)?
                .ok_or_else(|| invalid(OP_SPLIT, "rail without end vertex"))?;

            // the SmFilletVertexuse and FilletEdgeuse attached to the end of this rail
            let mut end_vu = self
                .vu_at_rail_end(end_vert, Some(g), None, Some(this_rail))?
                .ok_or_else(|| broken_link(OP_SPLIT, RAIL_END_NO_VU))?;
            let mut end_eu = eu1::vertexuse_edgeuse(self.brep(), end_vu)?
                .ok_or_else(|| invalid(OP_SPLIT, "vertex use without edge use"))?;
            // Its orientation will normally be OPPOSITE.
            if eu1::orientation(self.brep(), end_eu)? != OrientType::Opposite {
                // Typically, this might happen for closed rails.
                end_vu = self
                    .vu_at_rail_end(end_vert, Some(g), Some(end_vu), None)?
                    .ok_or_else(|| broken_link(OP_SPLIT, RAIL_END_NO_OTHER_VU))?;
                end_eu = eu1::vertexuse_edgeuse(self.brep(), end_vu)?
                    .ok_or_else(|| invalid(OP_SPLIT, "vertex use without edge use"))?;
            }

            // 2b. create a new SmFilletVertex
            // Placement new supplies the context, not B-rep list ownership.
            // SmFilletVertex() calls SmVertex(), whose tolerance starts at zero.
            let v = self
                .brep_mut()
                .add_unlinked_vertex_record(Vertex::default())?;
            self.insert_fillet_vertex(v, FilletVertex::new(k, None));
            if let Some(slot) = new_vert.get_mut(this_rail_idx) {
                *slot = Some(v);
            }

            // 2c. remove the end EU from the rail edge (SmOwningTopology::Remove)
            self.brep_mut()
                .edge_mut(this_rail)?
                .edgeuses
                .retain(|&x| x != end_eu);
            self.brep_mut().edgeuse_mut(end_eu)?.edge = None;

            // hold the old Edgeuse's UVTrimCurve
            let uv_curve = self.brep_mut().edgeuse_mut(end_eu)?.uv_trim_curve.take();

            // connect pNewVert to pThisRail with new topology
            let new_edgeuse = self.make_rail_edgeuse_on(
                g,
                this_rail_idx,
                Some(v),
                OrientType::Opposite,
                Some(this_rail),
                corners.lookup(),
                solver,
                target,
            )?;

            // move the old edgeuse's UVTrimcurve onto the new UVTrimcurve
            self.set_edgeuse_uv_curve(new_edgeuse, uv_curve, true, true)?;

            // Create new edgeuse and new edge in rpNewFilletGeom.
            let new_edgeuse = self.make_rail_edgeuse_on(
                new_fillet_geom,
                this_rail_idx,
                Some(v),
                OrientType::Same,
                None,
                corners.lookup(),
                solver,
                target,
            )?;

            // Grab the newly created other Rail
            let new_rail = eu1::edge(self.brep(), new_edgeuse)?
                .ok_or_else(|| invalid(OP_SPLIT, "new rail edge use without edge"))?;

            // Insert pThisRail's removed edgeuse to new rail (SmOwningTopology::PostInsert)
            self.brep_mut().edge_mut(new_rail)?.edgeuses.push(end_eu);
            self.brep_mut().edgeuse_mut(end_eu)?.edge = Some(new_rail);
            self.set_edgeuse_fillet_geom(end_eu, Some(new_fillet_geom))?;
            self.geom_mut(g)?.ref_eus.retain(|&x| x != end_eu);

            let orig_face = self.fillet_edge(this_rail)?.original_face();
            let fe = self.fillet_edge_mut(new_rail)?;
            fe.set_fillet_edge_type(FilletEdgeType::Rail);
            fe.set_original_face(orig_face);
            self.geom_mut(new_fillet_geom)?
                .set_rail(this_rail_idx, Some(new_rail));
        } // end iter both rail edges

        let [Some(new_vert0), Some(new_vert1)] = new_vert else {
            return Err(invalid(OP, "rail split without new vertex"));
        };

        // 3. connect the rail splitting vertices with a new FilletEdge and as Mates
        self.fillet_vertex_mut(new_vert0)?
            .set_fillet_vertex_type(FilletVertexType::RailEnd);
        self.fillet_vertex_mut(new_vert1)?
            .set_fillet_vertex_type(FilletVertexType::Mate);

        // build a FilletEdge between pNewVert[0] and pNewVert[1]
        // cpCorner defaults to NULL
        let divide_edge = self.make_fillet_edge(Some(new_vert0), Some(new_vert1), None)?;
        self.fillet_edge_mut(divide_edge)?
            .set_fillet_edge_type(FilletEdgeType::CrossSection);
        let prim_eu = primary_edgeuse(self.brep(), divide_edge)?
            .ok_or_else(|| invalid(OP_SPLIT, "edge without primary edge use"))?;
        let mate_eu = eu1::mate(self.brep(), prim_eu)?
            .ok_or_else(|| invalid(OP_SPLIT, "edge use without mate"))?;

        let mut owning_fg = g;
        let mut fg2 = new_fillet_geom;
        if geom_type == FilletGeomType::Blends || geom_type == FilletGeomType::TangentRollover {
            owning_fg = new_fillet_geom;
            fg2 = g;
        }
        self.set_edgeuse_fillet_geom(prim_eu, Some(owning_fg))?;
        // Primary edgeuse will be attached to the previous geom
        self.geom_mut(owning_fg)?.edges.push(divide_edge);
        // Mate edgeuse will always be attached to the new geom
        self.geom_mut(fg2)?.add_side_fillet_edgeuse(mate_eu);

        // Attach new FV's to the FilletCorner at the start or end
        let mut which_end = 1;
        if geom_type == FilletGeomType::Blends || geom_type == FilletGeomType::TangentRollover {
            which_end = 0;
        }
        let end_vtx = solver
            .vertex(target, which_end)?
            .ok_or_else(|| broken_link(OP_SPLIT, SOLVER_EDGE_NO_VERTEX))?;
        let mut fillet_corner = corners.corner_of_vertex(end_vtx);

        // Stick them into that corner (upstream dereferences a NULL corner).
        let corner = fillet_corner.ok_or_else(|| broken_link(OP_SPLIT, VERTEX_NO_CORNER))?;
        corners.corner_mut(corner)?.add_fillet_vertex(new_vert0);
        corners.corner_mut(corner)?.add_fillet_vertex(new_vert1);
        self.fillet_vertex_mut(new_vert0)?
            .set_fillet_corner(fillet_corner);
        self.fillet_vertex_mut(new_vert1)?
            .set_fillet_corner(fillet_corner);

        // the corner at the end vertex of the solver's edge
        if which_end != 1 {
            let end_vtx = solver
                .vertex(target, 1)?
                .ok_or_else(|| broken_link(OP_SPLIT, SOLVER_EDGE_NO_VERTEX))?;
            fillet_corner = corners.corner_of_vertex(end_vtx);
        }
        // pFilletCorner->GetCornerType() (upstream dereferences a NULL corner)
        let corner_type = corners
            .corner_type(fillet_corner.ok_or_else(|| broken_link(OP_SPLIT, VERTEX_NO_CORNER))?)?;
        let meets_itself = corner_type == FilletCornerType::NByTwo
            && corners.meets_itself(
                fillet_corner.ok_or_else(|| broken_link(OP_SPLIT, VERTEX_NO_CORNER))?,
            )?;

        // move the side edgeuses associated to the original geom to the new geom
        let ref_eus = self.geom(g)?.ref_eus.clone();
        for (j, &eu) in ref_eus.iter().enumerate().rev() {
            if self.fillet_edgeuse(eu)?.fillet_geom().is_none() {
                return Err(broken_link(OP_SPLIT, REF_EU_NO_GEOM));
            }
            // no work - no Edge or Edge not connected to filletCorner
            let Some(e) = eu1::edge(self.brep(), eu)? else {
                continue;
            };
            if self.fillet_edge(e)?.fillet_corner() != fillet_corner {
                continue;
            }
            // `SM_FCR_N_x_1_CLOSED`: one closed blend meeting itself, now the blend corner's
            // closed Join (the fork's `IsClosedJoin()`, 543d25a; WR-697) or closed Turn (#2349)
            if meets_itself && Some(eu) == primary_edgeuse(self.brep(), e)? {
                continue;
            }

            // set this Edgeuse's FilletGeom pointer
            self.set_edgeuse_fillet_geom(eu, Some(new_fillet_geom))?;
            // delete the Edgeuse's UVTrimCurve
            self.set_edgeuse_uv_curve(eu, None, true, true)?;
            // delete the Edgeuse->Mate's UVTrimCurve
            let mate = eu1::mate(self.brep(), eu)?
                .ok_or_else(|| invalid(OP_SPLIT, "edge use without mate"))?;
            self.brep_mut().edgeuse_mut(mate)?.uv_trim_curve = None;
            // remove the Edgeuse from the FilletGeom Edgeuse lists
            let geom = self.geom_mut(g)?;
            if j < geom.ref_eus.len() {
                geom.ref_eus.remove(j);
            }
            if let Some(i) = geom.side_eus.iter().position(|&x| x == eu) {
                geom.side_eus.remove(i);
            }
        }
        Ok(new_fillet_geom)
    }
}

/// The executive's corner members `SmFilletGeom::TopologySplit` reaches (through its
/// fillet solver's executive): `GetFilletCornerOfVertex`, the corner table
/// (`m_vFilletCorners`) and the corners it changes (`AddFilletVertex`).
pub trait SplitCorners {
    /// `GetFilletCornerOfVertex(vertex)`: the corner of a target vertex (`None`:
    /// `NULL`).
    fn corner_of_vertex(&self, vertex: VertexId) -> Option<FilletCornerId>;
    /// The corner table as the pseudo-B-rep calculators read it.
    fn lookup(&self) -> CornerLookup<'_>;
    /// Corner `id`, to change.
    ///
    /// # Errors
    /// [`CornerLookup::corner`]'s for an id not in the table.
    fn corner_mut(&mut self, id: FilletCornerId) -> Result<&mut FilletCorner>;
    /// `pCorner->GetCornerType()`.
    ///
    /// # Errors
    /// [`CornerLookup::corner`]'s for an id not in the table.
    fn corner_type(&self, id: FilletCornerId) -> Result<FilletCornerType> {
        Ok(self.lookup().corner(id)?.corner_type())
    }
    /// Whether the corner is one closed blend meeting itself
    /// ([`FilletCorner::meets_itself`]: the fork's `IsClosedJoin()`, 543d25a, WR-697; or a
    /// closed Turn, #2349).
    ///
    /// # Errors
    /// [`CornerLookup::corner`]'s for an id not in the table.
    fn meets_itself(&self, id: FilletCornerId) -> Result<bool> {
        Ok(self.lookup().corner(id)?.meets_itself())
    }
}

/// A caller without an executive (a standalone entry point): no vertex has a corner
/// and the corner table is empty.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoCorners;

impl SplitCorners for NoCorners {
    fn corner_of_vertex(&self, _vertex: VertexId) -> Option<FilletCornerId> {
        None
    }
    fn lookup(&self) -> CornerLookup<'_> {
        CornerLookup::default()
    }
    fn corner_mut(&mut self, _id: FilletCornerId) -> Result<&mut FilletCorner> {
        Err(broken_link(OP_SPLIT, NO_CORNER_TABLE))
    }
}

/// Where `t` goes in the ascending `params`, or `None` when it lies within `tol` of one of
/// them (`ReCalcFilletGeom`'s sort of the rail-end points by their parameter on the edge).
fn sorted_insert_index(params: &[f64], t: f64, tol: f64) -> Option<usize> {
    for (kk, &p) in params.iter().enumerate() {
        if (t - p).abs() < tol {
            return None;
        } else if t < p {
            return Some(kk);
        }
    }
    Some(params.len())
}

/// Where a piece of a closed solver edge's geometry starts when it runs across the edge's
/// seam (#17016), else `None`. `ends` holds each rail end's parameter on the edge, its edge
/// use's orientation and whether its rail is a main rail (not one split off it). The start is
/// the least parameter of a main rail's start (an edge use of the same orientation); the
/// geometry wraps when any rail end of the opposite orientation, split-off rails' too, lies
/// before it.
fn seam_wrap_start(ends: &[(f64, OrientType, bool)]) -> Option<f64> {
    let start = ends
        .iter()
        .filter(|(_, orientation, main)| *main && *orientation == OrientType::Same)
        .map(|(t, _, _)| *t)
        .reduce(f64::min)?;
    let wraps = ends
        .iter()
        .any(|(t, orientation, _)| *orientation == OrientType::Opposite && *t < start);
    wraps.then_some(start)
}

/// `pCorner->RecordFilletError(SM_FILERR_BAD_INT, pFilletSurface1, pFilletSurface2,
/// pStartFV, pEndFV, ..)` (unit `blend.fillet_corner_p2`) into the executive's
/// [`ErrorInfo`].
fn record_fillet_error(
    corner: &FilletCorner,
    error_info: Option<&mut ErrorInfo<ExecutiveErrorObject>>,
    fillet_geom1: FilletGeomId,
    fillet_geom2: FilletGeomId,
    start_fv: VertexId,
    end_fv: VertexId,
    location: Option<Point3>,
) {
    // m_pExecutive->NoteFilletError: a caller without an executive record (a
    // standalone entry point) notes into a scratch record it does not keep.
    let mut scratch = ErrorInfo::default();
    let error_info = match error_info {
        Some(error_info) => error_info,
        None => &mut scratch,
    };
    let finite = location.filter(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
    let comment = match finite {
        Some(p) => format!(
            "SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two fillet surfaces at ({:.3}, {:.3}, {:.3})",
            p.x, p.y, p.z
        ),
        None => "SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two fillet surfaces".to_owned(),
    };
    corner.record_fillet_error_in(
        error_info,
        FilletErrorType::BadInt,
        corner
            .filleted_vertex()
            .map(ExecutiveErrorObject::TargetVertex),
        [
            Some(ExecutiveErrorObject::FilletGeomSurface(fillet_geom1)),
            Some(ExecutiveErrorObject::FilletGeomSurface(fillet_geom2)),
        ],
        [
            Some(ExecutiveErrorObject::FilletVertex(start_fv)),
            Some(ExecutiveErrorObject::FilletVertex(end_fv)),
        ],
        Some(&comment),
    );
    if finite.is_some() {
        error_info.location = finite;
    }
}

/// Whether `e` is the mate-nesting bound of [`FilletBrep::calc_mate_geom`].
#[cfg(test)]
fn is_depth_error(e: &SolidError) -> bool {
    matches!(
        e,
        SolidError::InvalidInput { operation, reason }
            if *operation == OP_MATE && reason.contains("MAX_MATE_DEPTH")
    )
}

/// A defect ([`BlendFailure::Defect`]) with the status `SM_ERR` of the `SER` it replaces.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// A defect ([`BlendFailure::Defect`]) of an object the kernel built and that is not
/// there, with the status `SM_ERR_NULL_POINTER` of the `NER` it replaces.
#[track_caller]
fn broken_link(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The drop of a fillet-by-fillet edge's end vertex (`at_end`: its end, else its start)
/// onto the edge's curve within `tolerance` that did not succeed: the drop's error kept as
/// the cause (`SM_ERR`), or for a drop that found no point,
/// [`BlendFailure::FilletEndOffIntersectionCurve`].
#[track_caller]
fn end_drop_failed<T>(drop: Result<T>, at_end: bool, tolerance: f64) -> SolidError {
    match drop {
        Err(cause) => Failure::new(
            OP_FIF,
            BlendFailure::Defect {
                why: END_DROP_FAILED,
            },
        )
        .caused_by(cause)
        .into_error(),
        Ok(_) => SolidError::blend(
            OP_FIF,
            BlendFailure::FilletEndOffIntersectionCurve { at_end, tolerance },
        ),
    }
}

/// Why no rail ends at a mate vertex.
const MATE_NO_RAIL: &str = "no rail of a fillet geometry ends at the mate vertex, though the \
     kernel makes a mate vertex at a rail's end";
/// Why a fillet geometry has no solver.
const GEOM_NO_SOLVER: &str = "the fillet geometry has no solver, though every geometry is \
     made by its solver and keeps it";
/// Why a fillet vertex has no classification object.
const VERTEX_NOT_CLASSIFIED: &str = "the fillet vertex has no classification object, though \
     the kernel takes the vertex's type from what it classified the vertex to";
/// Why a fillet edge has no corner.
const FE_NO_CORNER: &str = "the fillet edge has no corner, though the corner-edge calculations \
     run only on edges a corner made, which keep that corner";
/// Why a fillet edge has no primary edge use.
const FE_NO_PRIMARY_EU: &str = "a fillet edge has no primary edge use, though the kernel makes \
     every fillet edge with its edge uses";
/// Why an edge use has no mate.
const EU_NO_MATE: &str = "an edge use of a fillet edge has no mate, though the kernel makes the \
     edge uses of a fillet edge in mated pairs";
/// Why an edge use of a fillet-by-fillet edge has no geometry.
const EU_NO_GEOM: &str = "an edge use of the fillet-by-fillet edge has no fillet geometry, \
     though a corner makes such an edge between two geometries and sets one on each use";
/// Why a fillet edge has no vertex.
const FE_NO_VERTEX: &str = "a fillet edge has no vertex at an end, though the kernel builds \
     every fillet edge between two fillet vertices";
/// Why a fillet geometry has no fillet surface.
const GEOM_NO_SURFACE: &str = "the fillet geometry has no fillet surface, though the solver \
     gives every geometry its surface before a corner's edges are calculated";
/// Why no corner was passed with a fillet-by-fillet edge.
const CORNER_NOT_PASSED: &str = "no corner was passed for the fillet-by-fillet edge, though the \
     corner-edge dispatch passes the edge's own corner";
/// Why the intersection of two fillet surfaces failed.
const FILLETS_INTERSECTION_FAILED: &str = "the intersection of the two fillet surfaces of the \
     fillet-by-fillet edge failed; the intersection's error is the cause and decides the class";
/// Why the drop of an end vertex onto the fillet-by-fillet curve failed.
const END_DROP_FAILED: &str = "the drop of an end vertex of the fillet-by-fillet edge onto its \
     curve failed; the drop's error is the cause and decides the class";
/// Why a fillet edge's curve is gone after it was checked.
const FE_CURVE_GONE: &str = "the fillet edge's curve is not there, though it was just found to \
     be a B-spline curve";
/// Why an edge use has no UV trim curve.
const EU_NO_UV_CURVE: &str = "an edge use of the fillet-by-fillet edge has no UV trim curve, \
     though the intersection that made the edge's 3D curve made its curve on each fillet \
     surface with it";
/// Why a corner fillet's geometry has no reference curve.
const NO_REF_CURVE: &str = "a corner fillet's geometry is recalculated with no reference curve, \
     though the corner passes the curve its fillet follows";
/// Why the solver's edge has no curve.
const SOLVER_EDGE_NO_CURVE: &str = "the edge the solver blends has no curve, though the solver \
     made its offset surfaces along that curve";
/// Why a solver lacks an edge use.
const SOLVER_NO_EU: &str = "the solver lacks one of its two edge uses, though every solver is \
     made on the two edge uses of the edge it blends";
/// Why a solver's edge use has no UV trim curve.
const SOLVER_EU_NO_UV_CURVE: &str = "neither use of the edge the solver blends has a UV trim \
     curve, though that edge trims the faces the rail ends' UV points lie on";
/// Why a geometry has no rail.
const GEOM_NO_RAIL: &str = "the fillet geometry has no rail at that index, though the solver \
     makes every geometry with its two rails";
/// Why a rail does not have two edge uses.
const RAIL_NOT_TWO_USES: &str = "a rail of the fillet geometry does not have exactly two edge \
     uses, though the kernel makes every rail with a mated pair";
/// Why a rail end has no single foot on the solver's curve.
const RECALC_NO_FOOT: &str = "the closest-point solve of a rail end on the solver's curve did \
     not return exactly one point, though one closest point over the curve's bounded interval \
     always exists";
/// Why the one solution checked is not there.
const RECALC_CHECKED_SOLUTION: &str = "the solve's one solution is not there, though its count \
     was just checked to be one";
/// Why a curve evaluation has no derivative.
const NO_FIRST_DERIVATIVE: &str = "the curve's evaluation succeeded but returned no first \
     derivative, though the evaluator returns every order asked for";
/// Why no use of a rail is at its end vertex.
const RAIL_END_NO_VU: &str = "no use of the rail is at the rail's end vertex, though the vertex \
     was taken from that rail";
/// Why a closed rail has no other use at its end vertex.
const RAIL_END_NO_OTHER_VU: &str = "the rail's end vertex has no other use at a rail's end, \
     though a rail whose use there is not reversed is closed, and meets the vertex twice";
/// Why the solver's edge has no vertex at an end.
const SOLVER_EDGE_NO_VERTEX: &str = "the edge the solver blends has no vertex at that end, though \
     every edge of the body has its two end vertices";
/// Why a vertex has no corner.
const VERTEX_NO_CORNER: &str = "the end vertex of the solver's edge has no corner, though a \
     geometry is split only at a corner, which the executive records at that vertex";
/// Why a referenced side edge use has no geometry.
const REF_EU_NO_GEOM: &str = "a side edge use the geometry refers to has no fillet geometry, \
     though a geometry refers only to edge uses its geometry was set on";
/// Why a caller without a corner table changes a corner.
const NO_CORNER_TABLE: &str = "a caller without corners asked to change a corner, though a \
     split changes a corner only after finding it at a vertex, which no such caller has";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_solver::p1::FilletExecutiveRef;
    use crate::error::blend::BlendFailure;
    use crate::error::{SM_ERR, SM_ERR_NULL_POINTER};
    use crate::topology::{Edgeuse, EdgeuseId, Vertexuse, VertexuseOwner};

    use super::super::p1::{FilletEdgeuse, FilletVertexuse};

    fn code(e: &SolidError) -> Option<i32> {
        // a typed blend failure reads as the status of the bare `Upstream` (#13790)
        e.upstream_status()
    }

    fn failure(e: &SolidError) -> (Option<&BlendFailure>, Option<i32>) {
        (e.blend_failure(), e.upstream_status())
    }

    /// A cubic of Hermite pieces through `points`, each point with the direction `along`.
    fn traced(points: &[Point3], along: Vec3) -> Curve {
        use crate::nurbs::math::{CPoint, NOW};
        let at = |p: Point3| CPoint::new(p.x, p.y, p.z, NOW);
        let mut net = Vec::new();
        let mut knots = vec![0.0; 4];
        let mut t = 0.0;
        for (&from, &to) in points.iter().zip(points.iter().skip(1)) {
            let third = along * (from.distance(to) / 3.0);
            net.extend([at(from), at(from + third), at(to - third)]);
            t += 1.0;
            knots.extend([t; 3]);
        }
        net.extend(points.last().map(|&p| at(p)));
        knots.push(t);
        let nurb = crate::nurbs::crv_basic::Curve::new(net, 3, knots).unwrap();
        Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
            nurb, 3, false,
        ))
    }

    /// #40417: a trace whose points move aside while each keeps the direction of the one before, as
    /// the trace at 2.6 mm does (112 degrees between its legs), doubles back. One that turns by
    /// less than a right angle does not, nor one with a leg too short to tell a direction.
    #[test]
    fn a_trace_that_steps_aside_doubles_back() {
        let down = Vec3::new(0.0, 0.0, -1.0);
        let steps = |aside: f64, on: f64| -> Vec<Point3> {
            (0..5)
                .map(|i| Point3::new(aside, 0.0, -on) * f64::from(i))
                .collect()
        };
        assert!(doubles_back(&traced(&steps(1.0, 0.2), down)));
        assert!(!doubles_back(&traced(&steps(0.0, 1.0), down)));
        assert!(!doubles_back(&traced(&steps(0.5, 1.0), down)));
        assert!(!doubles_back(&traced(
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(0.0, 0.0, -1.0),
                Point3::new(1e-7, 0.0, -1.0),
                Point3::new(0.0, 0.0, -2.0),
            ],
            down
        )));
    }

    fn unit_of(e: &SolidError) -> Option<&'static str> {
        match e {
            SolidError::Unported { unit, .. } => Some(*unit),
            _ => None,
        }
    }

    fn vertex(fb: &mut FilletBrep, k: &Kernel, p: Point3) -> VertexId {
        let v = fb.brep_mut().add_vertex(p).unwrap();
        fb.insert_fillet_vertex(v, FilletVertex::new(k, None));
        v
    }

    /// A pseudo-B-rep edge from `vs` to `ve` with two edge uses (`SAME` at `vs`,
    /// `OPPOSITE` at `ve`) and their vertex uses, as the runner's `link_uses`.
    fn edge_with_uses(
        fb: &mut FilletBrep,
        vs: VertexId,
        ve: VertexId,
        edge_type: FilletEdgeType,
    ) -> (EdgeId, [EdgeuseId; 2]) {
        let e = fb.new_fillet_edge(vs, ve, None).unwrap();
        fb.fillet_edge_mut(e)
            .unwrap()
            .set_fillet_edge_type(edge_type);
        let mut eus = Vec::new();
        for (v, o) in [(vs, OrientType::Same), (ve, OrientType::Opposite)] {
            let b = fb.brep_mut();
            let eu = b.add_edgeuse_record(Edgeuse::default()).unwrap();
            let vu = b.add_vertexuse_record(Vertexuse::default()).unwrap();
            let r = b.edgeuse_mut(eu).unwrap();
            r.edge = Some(e);
            r.orientation = o;
            r.vertexuse = Some(vu);
            let u = b.vertexuse_mut(vu).unwrap();
            u.vertex = Some(v);
            u.owner = VertexuseOwner::Edgeuse(Some(eu));
            b.vertex_mut(v).unwrap().vertexuses.push(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            fb.insert_fillet_edgeuse(eu, FilletEdgeuse::default());
            fb.insert_fillet_vertexuse(vu, FilletVertexuse::new());
            eus.push(eu);
        }
        (e, [eus[0], eus[1]])
    }

    /// A blend geometry with two rails whose edge uses all belong to it; returns the
    /// geometry and each rail's end edge use.
    fn two_rail_geom(fb: &mut FilletBrep, k: &Kernel) -> (FilletGeomId, [EdgeuseId; 2]) {
        let g = fb.add_geom(FilletGeom::new(k, None, FilletGeomType::Blends).unwrap());
        let mut ends = [EdgeuseId::from_index(0); 2];
        for (i, y) in [0.0, 1.0].into_iter().enumerate() {
            let vs = vertex(fb, k, Point3::new(0.0, y, 0.0));
            let ve = vertex(fb, k, Point3::new(2.0, y, 0.0));
            let (rail, eus) = edge_with_uses(fb, vs, ve, FilletEdgeType::Rail);
            for eu in eus {
                fb.set_edgeuse_fillet_geom(eu, Some(g)).unwrap();
            }
            fb.geom_mut(g).unwrap().set_rail(i, Some(rail));
            ends[i] = eus[1];
        }
        (g, ends)
    }

    fn solver(executive: bool) -> FilletSolver {
        let mut s = FilletSolver::new(1e-6, 1e-3, 1e-6);
        s.executive = executive.then_some(FilletExecutiveRef);
        s
    }

    #[test]
    fn solver_fillet_geom_starts_unprocessed_with_the_solver() {
        let k = Kernel::default();
        let g = new_solver_fillet_geom(
            &k,
            FilletSolverId(4),
            &solver(false),
            FilletGeomType::Blends,
        )
        .unwrap();
        assert_eq!(g.fillet_solver(), Some(FilletSolverId(4)));
        assert_eq!(g.fillet_geom_type(), FilletGeomType::Blends);
        assert_eq!(g.status, FilStatus::Unprocessed);
        assert!(g.rail(0).is_none() && g.rail(1).is_none());
        assert!(g.off_surfs.iter().all(Option::is_none));
    }

    #[test]
    fn topology_split_needs_an_executive() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let (g, _) = two_rail_geom(&mut fb, &k);
        let e = fb
            .topology_split(
                &k,
                g,
                FilletGeomType::Blends,
                FilletSolverId(0),
                &solver(false),
                &Brep::new(),
                &mut NoCorners,
            )
            .unwrap_err();
        assert!(matches!(e, SolidError::InvalidInput { .. }), "{e:?}");
        // no orphan geometry is left behind
        assert_eq!(fb.geoms().len(), 1);
    }

    #[test]
    fn topology_split_stops_at_the_new_rail_edgeuse() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let (g, ends) = two_rail_geom(&mut fb, &k);
        let split_vertex_index = fb.brep().vertices().len();
        let rail0 = fb.geom(g).unwrap().rail(0).unwrap();
        let e = fb
            .topology_split(
                &k,
                g,
                FilletGeomType::Blends,
                FilletSolverId(0),
                &solver(true),
                &Brep::new(),
                &mut NoCorners,
            )
            .unwrap_err();
        // MakeRailEdgeuse (blend.fillet_geom_p5) needs the pseudo B-rep's region and
        // shell for its new edge use, which this bare FilletBrep lacks
        // (with topology.brep_p3 ported, this is a null pointer, not a deferral)
        // a defect with its reason (#15034) that keeps the bare `Upstream`'s status (#13790)
        assert_eq!(
            (e.operation(), e.blend_failure(), code(&e)),
            (
                "blend::fillet_geom::p5::FilletBrep::make_rail_edgeuse",
                Some(&BlendFailure::Defect {
                    why: crate::blend::fillet_geom::p5::SOLVER_NO_EU
                }),
                Some(SM_ERR_NULL_POINTER)
            ),
            "{e:?}"
        );
        // the end edge use was taken off the first rail before the stub
        assert!(!fb.brep().edge(rail0).unwrap().edgeuses.contains(&ends[0]));
        assert_eq!(fb.brep().edgeuse(ends[0]).unwrap().edge, None);
        // The first allocation is the split vertex; rail-use construction can
        // subsequently allocate a shell placeholder before failing.
        // SmFilletVertex() inherits SmVertex's zero tolerance, not ZoneTol3d.
        let (split_id, split_vertex) = fb.brep().vertices().iter().nth(split_vertex_index).unwrap();
        assert_eq!(split_vertex.point, Point3::ZERO);
        assert_eq!(split_vertex.tolerance, 0.0);
        assert!(!fb.brep().vertex_list().contains(&split_id));
    }

    #[test]
    fn topology_split_without_rail_end_use_is_a_null_pointer() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let (g, ends) = two_rail_geom(&mut fb, &k);
        // the first rail's end use belongs to another geometry
        let other = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        fb.set_edgeuse_fillet_geom(ends[0], Some(other)).unwrap();
        let e = fb
            .topology_split(
                &k,
                g,
                FilletGeomType::Blends,
                FilletSolverId(0),
                &solver(true),
                &Brep::new(),
                &mut NoCorners,
            )
            .unwrap_err();
        assert_eq!(
            failure(&e),
            (
                Some(&BlendFailure::Defect {
                    why: RAIL_END_NO_VU
                }),
                Some(SM_ERR_NULL_POINTER)
            ),
            "{e:?}"
        );
    }

    #[test]
    fn mate_cycle_is_bounded() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let b = vertex(&mut fb, &k, Point3::new(1.0, 0.0, 0.0));
        for (v, m) in [(a, b), (b, a)] {
            let fv = fb.fillet_vertex_mut(v).unwrap();
            fv.set_fillet_vertex_type(FilletVertexType::Mate);
            fv.set_mate(0, Some(m));
        }
        let e = fb
            .calc_mate_geom(&k, a, CornerLookup::default(), &mut Brep::new(), &mut [])
            .unwrap_err();
        assert!(is_depth_error(&e), "{e:?}");
        let e = fb
            .calc_corner_vert_geom(&k, b, CornerLookup::default(), &mut Brep::new(), &mut [])
            .unwrap_err();
        assert!(is_depth_error(&e), "{e:?}");
        assert!(!fb.fillet_vertex(a).unwrap().is_processed());
    }

    /// Fork 9b7cd48 (`CalcMateGeom`: `SER( pMainFV->CalcCornerVertGeom() )`): the main
    /// vertex's geometry fails. Upstream drops the status and the mate stays
    /// unprocessed (success); the error is returned, as the fork does (WR-661).
    #[test]
    fn mate_returns_a_failed_main_vertex() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let b = vertex(&mut fb, &k, Point3::new(1.0, 0.0, 0.0));
        let fv = fb.fillet_vertex_mut(a).unwrap();
        fv.set_fillet_vertex_type(FilletVertexType::Mate);
        fv.set_mate(0, Some(b));
        let r = fb.calc_mate_geom_with(
            &k,
            a,
            &mut Brep::new(),
            &mut (),
            0,
            |_, _, (), _| Err(SolidError::sm_err("main vertex")),
            |(), _, _, _| Ok(0),
        );
        assert_eq!(r.unwrap_err(), SolidError::sm_err("main vertex"));
        assert!(!fb.fillet_vertex(a).unwrap().is_processed());
    }

    #[test]
    fn mate_without_main_vertex_is_the_callers_set_up() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let e = fb
            .calc_mate_geom(&k, a, CornerLookup::default(), &mut Brep::new(), &mut [])
            .unwrap_err();
        assert_eq!(
            failure(&e),
            (
                Some(&BlendFailure::FilletSetUpInvalid(
                    FilletSetUp::MateMainVertex
                )),
                Some(SM_ERR_NULL_POINTER)
            ),
            "{e:?}"
        );
    }

    #[test]
    fn corner_vertex_dispatch() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let v = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let mut target = Brep::new();
        // the calculators of parts 2 and 4 run (here they stop at the missing corner or
        // geometry), those of part 5 are stubs, the rest do nothing
        let ported = ["blend.fillet_geom_p2", "blend.fillet_geom_p4"];
        for t in [
            FilletVertexType::RailXRail,
            FilletVertexType::RailXEdgeuse,
            FilletVertexType::OnCrossSection,
            FilletVertexType::Setback,
            FilletVertexType::RailXExtendedEdgeuse,
            FilletVertexType::FilletX2Fillets,
        ] {
            fb.fillet_vertex_mut(v).unwrap().set_fillet_vertex_type(t);
            let r = fb.calc_corner_vert_geom(&k, v, CornerLookup::default(), &mut target, &mut []);
            let unit = r.as_ref().err().and_then(unit_of);
            assert!(unit.is_none_or(|u| !ported.contains(&u)), "{t:?}: {r:?}");
            assert!(r.is_err(), "{t:?}: {r:?}");
        }
        for (t, unit) in [
            (FilletVertexType::FilletXEdgeuse, None),
            (FilletVertexType::RailEnd, None),
            (FilletVertexType::Unknown, None),
        ] {
            fb.fillet_vertex_mut(v).unwrap().set_fillet_vertex_type(t);
            let r = fb.calc_corner_vert_geom(&k, v, CornerLookup::default(), &mut target, &mut []);
            assert_eq!(r.as_ref().err().and_then(unit_of), unit, "{t:?}: {r:?}");
        }
        // a processed vertex is not recomputed
        fb.fillet_vertex_mut(v)
            .unwrap()
            .set_fillet_vertex_type(FilletVertexType::RailXRail);
        fb.fillet_vertex_mut(v)
            .unwrap()
            .set_status(FilStatus::Processed);
        assert!(fb
            .calc_corner_vert_geom(&k, v, CornerLookup::default(), &mut target, &mut [])
            .is_ok());
    }

    #[test]
    fn corner_edge_dispatch() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let b = vertex(&mut fb, &k, Point3::new(1.0, 0.0, 0.0));
        let (e, _) = edge_with_uses(&mut fb, a, b, FilletEdgeType::CrossSection);

        // not made by a fillet corner
        let mut target = Brep::new();
        let err = fb
            .calc_corner_edge_geom(&k, e, CornerLookup::table(&[]), &mut [], &mut target)
            .unwrap_err();
        assert_eq!(
            failure(&err),
            (
                Some(&BlendFailure::Defect { why: FE_NO_CORNER }),
                Some(SM_ERR_NULL_POINTER)
            ),
            "{err:?}"
        );

        fb.fillet_edge_mut(e)
            .unwrap()
            .set_fillet_corner(Some(FilletCornerId(0)));
        // the part 5 calculators run
        for t in [
            FilletEdgeType::CrossSection,
            FilletEdgeType::FilletXSideFace,
            FilletEdgeType::OnExtendEdge,
        ] {
            fb.fillet_edge_mut(e).unwrap().set_fillet_edge_type(t);
            let r = fb.calc_corner_edge_geom(&k, e, CornerLookup::table(&[]), &mut [], &mut target);
            assert_ne!(
                r.as_ref().err().and_then(unit_of),
                Some("blend.fillet_geom_p5"),
                "{t:?}: {r:?}"
            );
        }
        for (t, unit) in [
            (FilletEdgeType::Rail, None),
            (FilletEdgeType::Unknown, None),
        ] {
            fb.fillet_edge_mut(e).unwrap().set_fillet_edge_type(t);
            let r = fb.calc_corner_edge_geom(&k, e, CornerLookup::table(&[]), &mut [], &mut target);
            assert_eq!(r.as_ref().err().and_then(unit_of), unit, "{t:?}: {r:?}");
        }
        // CalcRailRailInterpolation (part 2) runs
        fb.fillet_edge_mut(e)
            .unwrap()
            .set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
        let r = fb.calc_corner_edge_geom(&k, e, CornerLookup::table(&[]), &mut [], &mut target);
        assert_ne!(
            r.as_ref().err().and_then(unit_of),
            Some("blend.fillet_geom_p2"),
            "{r:?}"
        );

        // the part 6 calculators run: without an original edge, or a corner in the
        // table (both SM_ERR_NULL_POINTER)
        for (t, want) in [
            (FilletEdgeType::OnEdge, Some(SM_ERR_NULL_POINTER)),
            (FilletEdgeType::FilletEnd, Some(SM_ERR_NULL_POINTER)),
            (FilletEdgeType::SetbackRail, Some(SM_ERR_NULL_POINTER)),
            (FilletEdgeType::RailExtension, Some(SM_ERR_NULL_POINTER)),
        ] {
            fb.fillet_edge_mut(e).unwrap().set_fillet_edge_type(t);
            let err = fb
                .calc_corner_edge_geom(&k, e, CornerLookup::table(&[]), &mut [], &mut target)
                .unwrap_err();
            assert!(!err.is_unported(), "{t:?}: {err:?}");
            assert_eq!(code(&err), want, "{t:?}: {err:?}");
        }
    }

    #[test]
    fn fillet_int_fillet_needs_a_processed_end() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let b = vertex(&mut fb, &k, Point3::new(1.0, 0.0, 0.0));
        let (e, [eu0, eu1]) = edge_with_uses(&mut fb, a, b, FilletEdgeType::FilletXFillet);

        // uses without fillet geometry
        let err = fb
            .calc_edge_fillet_int_fillet(
                &k,
                e,
                None,
                CornerLookup::default(),
                &[],
                &mut Brep::new(),
            )
            .unwrap_err();
        assert_eq!(
            failure(&err),
            (
                Some(&BlendFailure::Defect { why: EU_NO_GEOM }),
                Some(SM_ERR_NULL_POINTER)
            ),
            "{err:?}"
        );

        let g1 = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        let g2 = fb.add_geom(FilletGeom::new(&k, None, FilletGeomType::Blends).unwrap());
        fb.set_edgeuse_fillet_geom(eu0, Some(g1)).unwrap();
        fb.set_edgeuse_fillet_geom(eu1, Some(g2)).unwrap();

        // neither end processed
        let err = fb
            .calc_edge_fillet_int_fillet(
                &k,
                e,
                None,
                CornerLookup::default(),
                &[],
                &mut Brep::new(),
            )
            .unwrap_err();
        assert_eq!(code(&err), Some(SM_ERR), "{err:?}");
        assert_eq!(
            err.blend_failure(),
            Some(&BlendFailure::FilletXFilletEndsUnplaced {
                start: FilStatus::Unprocessed,
                end: FilStatus::Unprocessed,
            }),
            "{err:?}"
        );
        assert!(err.is_defect(), "{err:?}");
        // the uses were still added to their geometries' side edge uses
        assert!(fb.geom(g1).unwrap().side_eus.contains(&eu0));
        assert!(fb.geom(g2).unwrap().side_eus.contains(&eu1));

        // one end processed: the vertex calculator (part 5) takes over
        fb.fillet_vertex_mut(a)
            .unwrap()
            .set_status(FilStatus::Processed);
        let r = fb.calc_edge_fillet_int_fillet(
            &k,
            e,
            None,
            CornerLookup::default(),
            &[],
            &mut Brep::new(),
        );
        assert_ne!(
            r.as_ref().err().and_then(unit_of),
            Some("blend.fillet_geom_p5"),
            "{r:?}"
        );

        // both processed, but the geometries have no solver
        fb.fillet_vertex_mut(b)
            .unwrap()
            .set_status(FilStatus::Processed);
        let err = fb
            .calc_edge_fillet_int_fillet(
                &k,
                e,
                None,
                CornerLookup::default(),
                &[],
                &mut Brep::new(),
            )
            .unwrap_err();
        assert_eq!(code(&err), Some(SM_ERR_NULL_POINTER), "{err:?}");
    }

    #[test]
    fn recalc_needs_a_solver() {
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let (g, _) = two_rail_geom(&mut fb, &k);
        let mut s = solver(true);
        let err = fb
            .re_calc_fillet_geom(&k, g, &mut s, &Brep::new(), false, None, None)
            .unwrap_err();
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }

    #[test]
    fn record_fillet_error_records_bad_int_with_or_without_error_info() {
        use crate::blend::fillet_corner::p3::FilletCornerKind;

        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let a = vertex(&mut fb, &k, Point3::new(0.0, 0.0, 0.0));
        let b = vertex(&mut fb, &k, Point3::new(1.0, 0.0, 0.0));
        let corner = FilletCorner::new(FilletCornerKind::FourByThree, None, None, None, 1e-6, 0.01);

        // without the executive's record the note goes to a scratch record
        record_fillet_error(&corner, None, FilletGeomId(0), FilletGeomId(1), a, b, None);

        let mut error_info = ErrorInfo::default();
        record_fillet_error(
            &corner,
            Some(&mut error_info),
            FilletGeomId(0),
            FilletGeomId(1),
            a,
            b,
            None,
        );
        assert_eq!(error_info.code, FilletErrorType::BadInt as i32);
        assert_eq!(
            error_info.surfaces,
            vec![
                Some(ExecutiveErrorObject::FilletGeomSurface(FilletGeomId(0))),
                Some(ExecutiveErrorObject::FilletGeomSurface(FilletGeomId(1))),
            ]
        );
        assert_eq!(
            error_info.fillet_vertices,
            [
                Some(ExecutiveErrorObject::FilletVertex(a)),
                Some(ExecutiveErrorObject::FilletVertex(b)),
            ]
        );
        assert_eq!(error_info.entity_name, "SmFillet4x3Corner");
        assert!(error_info.location.is_none());
        assert!(error_info.comment.contains(
            "SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two fillet surfaces"
        ));

        let site = Point3::new(978.0, 45.0, 66.5);
        let mut located = ErrorInfo::default();
        record_fillet_error(
            &corner,
            Some(&mut located),
            FilletGeomId(0),
            FilletGeomId(1),
            a,
            b,
            Some(site),
        );
        assert_eq!(located.location, Some(site));
        assert!(
            located.comment.contains(
                "SmFilletEdge::CalcFilletIntFillet(): failure to calculate intersection of two fillet surfaces at (978.000, 45.000, 66.500)"
            ),
            "{}",
            located.comment
        );
    }

    /// A non-rational curve of dimension `dim` (`NOW` weights; `NOZ` z for 2D).
    fn nl_curve(dim: u64, cpts: &[[f64; 3]], p: usize, u: &[f64]) -> Curve {
        use crate::nurbs::math::{CPoint, NOW};
        let pw = cpts
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        let nurb = crate::nurbs::crv_basic::Curve::new(pw, p, u.to_vec()).unwrap();
        Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
            nurb, dim, false,
        ))
    }

    fn nl_surface(net: &[&[[f64; 3]]], p: usize, q: usize, u: &[f64], v: &[f64]) -> Surface {
        use crate::nurbs::math::{CPoint, NOW};
        let net = net
            .iter()
            .map(|r| {
                r.iter()
                    .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
                    .collect()
            })
            .collect();
        let nl = crate::nurbs::srf_basic::Surface::new(net, p, q, u.to_vec(), v.to_vec()).unwrap();
        Surface::from(crate::nurbs::b_spline_surface::BSplineSurface::from_nurb(
            nl, false,
        ))
    }

    /// Regression for #1260: `SmFilletEdge::CalcFilletIntFillet` trims the edge's 3D
    /// curve with `SmTol::GetZoneTol3d` of its holding edge (tolerance 0 here), not the
    /// system zone tolerance (1e-5). `blend.fillet_geom_p3` case gen0252 (seed
    /// 9207379614715588057): the trimmed curve's last span is about 5e-6 long, which a
    /// 1e-5 trim removes as degenerate; the C++ reference keeps it.
    #[test]
    fn fillet_int_fillet_trims_with_the_holding_edges_zone_tolerance() {
        use crate::nurbs::math::NOZ;
        // the C++ reference's trimmed 3D curve: degree 1, three control points
        const CPP_KNOTS: [f64; 5] = [
            -1.104_513_452_122_645_8,
            -1.104_513_452_122_645_8,
            1.201_280_111_256_772_8,
            1.222_877_848_654_892_6,
            1.222_877_848_654_892_6,
        ];
        const CPP_LAST_CPT: [f64; 3] = [
            0.000_338_501_802_028_413_25,
            0.000_078_518_153_924_537_57,
            -0.000_248_006_678_376_056_8,
        ];
        let k = Kernel::default();
        let mut fb = FilletBrep::new();
        let mut processed = |p: Point3| {
            let v = vertex(&mut fb, &k, p);
            let fv = fb.fillet_vertex_mut(v).unwrap();
            fv.set_fillet_vertex_type(FilletVertexType::FilletXFillet);
            fv.set_status(FilStatus::Processed);
            v
        };
        let vs = processed(Point3::new(
            0.000_105_817_878_476_310_83,
            -0.000_066_443_487_047_124_61,
            0.000_112_863_628_475_403_11,
        ));
        let ve = processed(Point3::new(
            0.000_338_501_802_028_413_25,
            0.000_078_518_153_924_537_57,
            -0.000_248_006_678_376_056_8,
        ));
        let (e, [eu0, eu1]) = edge_with_uses(&mut fb, vs, ve, FilletEdgeType::FilletXFillet);
        let (a, b) = (-2.177_188_262_530_754_6, 3.695_862_267_709_534_5);
        {
            let edge = fb.brep_mut().edge_mut(e).unwrap();
            edge.curve = Some(nl_curve(
                3,
                &[
                    [
                        0.0,
                        -0.000_133_769_082_604_263_4,
                        0.000_280_931_205_387_305_47,
                    ],
                    [
                        0.000_333_333_333_333_333_3,
                        0.000_078_339_309_224_387_8,
                        -0.000_248_352_554_485_777_14,
                    ],
                    [
                        0.000_666_666_666_666_666_6,
                        0.000_089_873_654_030_745_55,
                        -0.000_226_045_746_923_379_07,
                    ],
                    [
                        0.001,
                        -0.000_255_656_071_096_027,
                        -0.000_239_737_035_766_988_37,
                    ],
                ],
                1,
                &[a, a, 1.201_280_111_256_772_8, 2.594_196_703_017_6, b, b],
            ));
            edge.interval = crate::geom::extent1d::Extent1d::from_min_max(a, b);
        }
        fb.brep_mut().edgeuse_mut(eu0).unwrap().uv_trim_curve = Some(nl_curve(
            2,
            &[
                [0.277_635_386_028_107_06, 0.881_132_710_821_883_4, NOZ],
                [0.893_729_069_862_596_6, 0.388_682_638_272_226_16, NOZ],
                [2.234_800_311_318_374, 0.193_686_268_600_660_4, NOZ],
                [2.702_601_334_513_802_5, -0.644_854_980_880_039_2, NOZ],
            ],
            2,
            &[0.0, 0.0, 0.0, 0.145_627_121_098_850_12, 1.0, 1.0, 1.0],
        ));
        fb.brep_mut().edgeuse_mut(eu1).unwrap().uv_trim_curve = Some(nl_curve(
            2,
            &[
                [0.0, 0.293_485_605_878_511_3, NOZ],
                [0.25, 0.162_720_483_899_117_97, NOZ],
                [0.5, -0.056_321_910_574_329_476, NOZ],
                [0.75, -0.255_386_910_539_379_5, NOZ],
                [1.0, -0.261_044_370_175_247_56, NOZ],
            ],
            2,
            &[
                a,
                a,
                a,
                2.650_093_897_450_678_2,
                3.015_371_142_299_211_5,
                b,
                b,
                b,
            ],
        ));

        let solvers = [
            FilletSolver::new(1.000_000_000_000_000_1e-7, 0.003_870_572_434_734_073, 0.01),
            FilletSolver::new(1.000_000_000_000_000_1e-7, 0.096_393_681_031_218_52, 0.01),
        ];
        let s1 = nl_surface(
            &[
                &[
                    [0.0, 0.0, -0.000_173_903_058_274_925_46],
                    [0.0, 0.0005, -0.000_172_803_636_844_708_77],
                    [0.0, 0.001, 0.000_038_076_718_940_271_59],
                ],
                &[
                    [
                        0.000_333_333_333_333_333_3,
                        0.0,
                        -0.000_085_774_398_936_551_81,
                    ],
                    [
                        0.000_333_333_333_333_333_3,
                        0.0005,
                        0.000_133_617_778_651_449_14,
                    ],
                    [
                        0.000_333_333_333_333_333_3,
                        0.001,
                        -0.000_076_690_057_952_548_91,
                    ],
                ],
                &[
                    [
                        0.000_666_666_666_666_666_6,
                        0.0,
                        0.000_026_802_323_645_016_252,
                    ],
                    [
                        0.000_666_666_666_666_666_6,
                        0.0005,
                        0.000_107_681_378_539_725_81,
                    ],
                    [
                        0.000_666_666_666_666_666_6,
                        0.001,
                        -0.000_179_497_678_246_563_82,
                    ],
                ],
                &[
                    [0.001, 0.0, -0.000_128_131_732_519_285_1],
                    [0.001, 0.0005, 0.000_096_610_858_228_524_5],
                    [0.001, 0.001, 0.000_057_059_943_579_616_247],
                ],
            ],
            2,
            1,
            &[0.0, 0.0, 0.0, 0.499_833_800_950_345_1, 1.0, 1.0, 1.0],
            &[0.0, 0.0, 0.164_652_975_445_663_43, 1.0, 1.0],
        );
        let s2 = nl_surface(
            &[
                &[
                    [0.0, 0.0, 0.000_411_449_121_375_960_54],
                    [0.0, 0.000_333_333_333_333_333_3, 0.000_349_270_388_934_398],
                    [
                        0.0,
                        0.000_666_666_666_666_666_6,
                        0.000_584_502_492_069_972_4,
                    ],
                    [0.0, 0.001, 0.000_645_357_628_003_180_3],
                ],
                &[
                    [0.0005, 0.0, 0.000_374_530_506_766_174_14],
                    [
                        0.0005,
                        0.000_333_333_333_333_333_3,
                        0.000_451_442_735_062_868_35,
                    ],
                    [
                        0.0005,
                        0.000_666_666_666_666_666_6,
                        0.000_649_504_122_310_550_2,
                    ],
                    [0.0005, 0.001, 0.000_674_899_707_060_231_2],
                ],
                &[
                    [0.001, 0.0, 0.000_608_871_472_768_614_4],
                    [
                        0.001,
                        0.000_333_333_333_333_333_3,
                        0.000_361_322_113_274_977_2,
                    ],
                    [
                        0.001,
                        0.000_666_666_666_666_666_6,
                        0.000_693_412_711_301_771,
                    ],
                    [0.001, 0.001, 0.000_463_392_478_135_597_3],
                ],
            ],
            2,
            2,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            &[0.0, 0.0, 0.0, 0.242_484_947_411_334_47, 1.0, 1.0, 1.0],
        );
        for (i, (eu, srf)) in [(eu0, s1), (eu1, s2)].into_iter().enumerate() {
            let id = FilletSolverId(i as u32);
            let mut g =
                new_solver_fillet_geom(&k, id, &solvers[i], FilletGeomType::Blends).unwrap();
            g.set_fillet_surface(Some(srf));
            let g = fb.add_geom(g);
            fb.set_edgeuse_fillet_geom(eu, Some(g)).unwrap();
        }

        fb.calc_edge_fillet_int_fillet(
            &k,
            e,
            None,
            CornerLookup::default(),
            &solvers,
            &mut Brep::new(),
        )
        .unwrap();

        let curve = fb.brep().edge(e).unwrap().curve.as_ref().unwrap();
        let nurb = match curve.kind() {
            CurveKind::BSpline(bs) => bs.gw_nurb().unwrap(),
            other => panic!("not a B-spline: {other:?}"),
        };
        assert_eq!(nurb.knots(), &CPP_KNOTS[..]);
        assert_eq!(nurb.cpts().len(), 3);
        let last = nurb.cpts().last().unwrap();
        assert_eq!([last.x, last.y, last.z], CPP_LAST_CPT);
    }

    #[test]
    fn a_split_off_rail_end_alone_wraps_at_the_seam() {
        use OrientType::{Opposite, Same};
        // the main rails start at 1.0 and end after it; the split-off rail's end lies
        // before that start, so it alone puts the piece across the seam
        let wrapped = [
            (1.0, Same, true),
            (2.0, Opposite, true),
            (0.25, Opposite, false),
        ];
        assert_eq!(seam_wrap_start(&wrapped), Some(1.0));
        // every end in order: no wrap
        let in_order = [
            (1.0, Same, true),
            (2.0, Opposite, true),
            (3.0, Opposite, false),
        ];
        assert_eq!(seam_wrap_start(&in_order), None);
    }

    #[test]
    fn a_failed_end_drop_keeps_its_error_or_names_the_miss() {
        use crate::blend::fillet_executive::NoRoomReason;
        use crate::error::ErrorKind;
        // a drop that errs: a defect over the drop's error, whose class decides
        let refusal = SolidError::blend(
            "blend::drop",
            BlendFailure::NoRoom(NoRoomReason::BandsOverlap),
        );
        let defect = SolidError::blend("blend::drop", BlendFailure::StageFailed);
        for cause in [refusal, defect] {
            let e = end_drop_failed::<()>(Err(cause.clone()), true, 1e-4);
            assert_eq!(e.operation(), OP_FIF, "{e:?}");
            assert_eq!(
                failure(&e),
                (
                    Some(&BlendFailure::Defect {
                        why: END_DROP_FAILED
                    }),
                    Some(SM_ERR)
                ),
                "{e:?}"
            );
            assert_eq!(e.cause(), Some(&cause), "{e:?}");
            assert_eq!(
                (e.is_defect(), e.is_refusal()),
                (cause.is_defect(), cause.is_refusal()),
                "{e:?}"
            );
        }
        // a drop that found no point: the named miss, with nothing below it
        for at_end in [false, true] {
            let e = end_drop_failed(Ok(()), at_end, 1e-4);
            assert_eq!(e.operation(), OP_FIF, "{e:?}");
            assert_eq!(
                failure(&e),
                (
                    Some(&BlendFailure::FilletEndOffIntersectionCurve {
                        at_end,
                        tolerance: 1e-4
                    }),
                    Some(SM_ERR)
                ),
                "{e:?}"
            );
            assert_eq!(e.kind(), ErrorKind::NotFound, "{e:?}");
            assert_eq!(e.cause(), None, "{e:?}");
            assert!(!e.is_defect() && !e.is_refusal(), "{e:?}");
        }
    }
}
