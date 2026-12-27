//! Segment walk and topology updates of fillet rollover recovery.
//!
//! Upstream: `source/SMLib/src/SmFilletSolver.cpp` (5999–6064, 6342–6504, 7161–7899).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | `Recovery::segments` | multi-interval `SmFilletSolver::ProcessRollOver` |
//! | `Recovery::split_rail` | calls [`super::super::p1::split_rail`] |
//! | `Recovery::support_edge` | calls [`super::super::p1::compute_support_edge`] |
//! | `Recovery::retraced_end`, `Recovery::end_sections`, `RecoveryOps::end_vertex`, `RecoveryOps::recalc_through` | none (#2406: a rollover's piece traced again up to an End at a smooth vertex) |
//! | `Recovery::keeps_round` (private) | none (#2406: the piece before a tangent rollover keeps its round by its definition) |
//! | `Recovery::seed_from_solved_end`, `Recovery::side_edge_across_rolled_edge` (private) | none (#15767: both rail ends of an Nx1 corner past a partway tangent rollover re-solved, seeded from the first, on the face beyond's side edge) |
//!
//! Deviations: missing callees have typed call boundaries in `RecoveryOps`;
//! their callers, mutations, cleanup and continuation are fully represented.
//! The retained solver supplies its actual virtuals; base data is borrowed only at
//! its original read/write positions. Geometry registration uses the shared pseudo-B-rep id in the solver list. Offset
//! identities are monotonically allocated keys, never addresses. The segment
//! walk has a checked input-derived progress budget (4 times the total interval
//! count times (target edge-use count + 1), plus 8); a broken callee cannot
//! leave a corner walk looping forever.
//! No recursion.

mod chain;
pub(in crate::blend::fillet_solver) mod planned;

pub(super) use super::super::p1::rails::SupportIntersection;
use super::edge_ride::edge_ride;
use super::{
    edge, eu, ignored, p2, Brep, CurveClassification, EdgeId, EdgeuseId, EntityRef, FilletBrep,
    FilletCornerId, FilletCornerType, FilletGeomId, FilletGeomType, Kernel, PointClassType, Result,
    RolloverOwnership, SolidError, SurfOfRevolution, OP,
};
use crate::blend::edge_support::{held_by_edge, outward_normal_near};
use crate::blend::fillet_classification::FilletClassObject;
use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
use crate::blend::fillet_geom::p1::{
    CliffHandle, FilStatus, FilletEdgeType, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_geom::p1::{CornerLookup, FilletSolverId};
use crate::blend::fillet_geom::p3::SplitCorners;
use crate::blend::fillet_geom::p5::FilletEdgeContext;
use crate::blend::fillet_solver::p1::{FilletSolverOffsetsData, OffsetSurfaceSlot, RolledEdge};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::Curve;
use crate::error::blend::NoRoomReason;
use crate::error::blend::{BlendFailure, CrossingInput, FilletSetUp, SolverFailure as Solver};
use crate::error::{Failure, SM_ERR_NULL_POINTER};
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::intersect::point_class::PointClassification;
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::math::{Point2, Point3, Vec3, EFF_ZERO_SQRT};
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::{FaceId, FaceuseId, Vertex, VertexId};

pub(super) struct Recovery<'a> {
    pub solver: &'a mut dyn super::super::p1::FilletSolverOps,
    pub k: &'a Kernel,
    pub target: &'a mut Brep,
    pub fillets: &'a mut FilletBrep,
    /// The executive's corners (`m_vFilletCorners`, `GetFilletCornerOfVertex`).
    pub corners: &'a mut dyn SplitCorners,
    pub ownership: &'a mut dyn RolloverOwnership,
}

struct Rail {
    edge: EdgeId,
    class_edge: EdgeId,
    curve: Curve,
    uv_curve: Curve,
    count: usize,
    index: usize,
    split_last_time: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct SideHit {
    pub edge: Option<EdgeId>,
    pub tangent: bool,
    pub trim: bool,
    pub opposite_normals: bool,
}

pub(super) struct SideSearch<'a> {
    pub classification: &'a CurveClassification<FilletClassObject>,
    pub index: &'a mut usize,
    pub rail: EdgeId,
    pub original_curve: &'a Curve,
    pub original_uv_curve: &'a Curve,
    pub original_surface: &'a Surface,
    pub convex: bool,
    pub corner_edgeuse: &'a mut Option<EdgeuseId>,
    pub corner_vertex: &'a mut Option<VertexId>,
    pub tangency_tolerance: f64,
}

// Service boundaries let tests exercise the real caller continuation. Available
// callees delegate to their owning units; only unavailable callees remain stubs.
pub(super) trait RecoveryOps {
    fn full(&mut self, c: &mut Recovery<'_>, geom: FilletGeomId, rail: usize) -> Result<()> {
        c.solver.solver_mut().process_full_roll_over(
            c.k,
            c.target,
            c.fillets,
            geom,
            rail,
            c.ownership,
        )
    }
    fn convex(
        &mut self,
        c: &mut Recovery<'_>,
        edgeuse: EdgeuseId,
        samples: u64,
        step_off: bool,
        tolerance: f64,
    ) -> Result<bool> {
        p2::is_convex_radial_sector(c.k, c.target, edgeuse, samples, step_off, tolerance)
    }
    fn find_side(&mut self, c: &mut Recovery<'_>, search: SideSearch<'_>) -> Result<SideHit> {
        let SideSearch {
            classification,
            index,
            rail,
            original_curve,
            original_uv_curve,
            original_surface,
            convex,
            corner_edgeuse,
            corner_vertex,
            tangency_tolerance,
        } = search;
        // pOrigRailCurve is unused by sm_FindRolloverSideEdge
        let _ = original_curve;
        // the side edge and the three flags are fresh for this pass; the index and the
        // rollover corner are the caller's in/out values
        let mut io = crate::blend::fillet_solver::p2::RolloverSideEdge {
            curr_index: *index,
            rollover_corner_eu: *corner_edgeuse,
            rollover_corner_v: *corner_vertex,
            sheet_side: sheet_side(
                c.target,
                c.solver.solver().edgeuse(0)?,
                c.fillets.fillet_edge(rail)?.original_face(),
            )?,
            ..Default::default()
        };
        let edge_of = |o: FilletClassObject| match o.target_entity().ok() {
            Some(EntityRef::Edge(e)) => Some(e),
            _ => None,
        };
        let tolerance = c
            .solver
            .rollover_tolerance(c.k, c.target)?
            .min(tangency_tolerance);
        let r = crate::blend::fillet_solver::p2::find_rollover_side_edge(
            c.k,
            c.fillets,
            c.target,
            classification,
            rail,
            original_uv_curve,
            original_surface,
            convex,
            tolerance,
            &edge_of,
            &mut io,
        );
        // the reference arguments are written in place, also on a failure
        *index = io.curr_index;
        *corner_edgeuse = io.rollover_corner_eu;
        *corner_vertex = io.rollover_corner_v;
        r?;
        Ok(SideHit {
            edge: io.side_edge,
            tangent: io.is_tangential_side_edge,
            trim: io.trim_side_faces,
            opposite_normals: io.opposite_normals,
        })
    }
    fn split_rail(
        &mut self,
        c: &mut Recovery<'_>,
        geom: FilletGeomId,
        rail: EdgeId,
    ) -> Result<(VertexId, EdgeId)>
    where
        Self: Sized,
    {
        c.split_rail(geom, rail, self)
    }
    fn topology_split(&mut self, c: &mut Recovery<'_>, geom: FilletGeomId) -> Result<FilletGeomId> {
        let solver_id = caller(
            c.fillets.geom(geom)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver { fillet_geom: geom },
        )?;
        c.fillets.topology_split(
            c.k,
            geom,
            FilletGeomType::Default,
            solver_id,
            c.solver.solver_mut(),
            c.target,
            c.corners,
        )
    }
    fn rail_x_edge(
        &mut self,
        c: &mut Recovery<'_>,
        vertex: VertexId,
        geom: FilletGeomId,
        which: usize,
        rail: EdgeId,
        side: EdgeId,
        guess: Option<Point3>,
    ) -> Result<()> {
        super::super::p3::calc_rail_x_edge_with_ops(
            c.solver, c.k, c.target, c.fillets, vertex, geom, which, rail, side, guess,
        )
    }
    fn tangent(&mut self, c: &mut Recovery<'_>, side: EdgeId, point: Point3) -> Result<bool> {
        let tolerance = c.solver.rollover_tolerance(c.k, c.target)?;
        let curve = edge::curve(c.target, side)?.ok_or_else(|| {
            SolidError::blend_crossing_input_missing(OP, CrossingInput::SideEdgeCurve)
        })?;
        let (parameter, _) = super::super::p3::drop_param(
            c.k,
            curve,
            &edge::interval(c.target, side)?,
            point,
            false,
        )?
        .ok_or_else(|| {
            SolidError::blend_crossing_input_missing(OP, CrossingInput::CrossingOnSideEdge)
        })?;
        super::super::p1::test_manifold_tangent_rollover_at(
            c.k, c.target, side, parameter, tolerance,
        )
        .map(|r| r.0)
    }
    fn make_edge(
        &mut self,
        k: &Kernel,
        fb: &mut FilletBrep,
        start: VertexId,
        end: VertexId,
    ) -> Result<EdgeId> {
        use super::super::p1::rails::{Missing, RailOps};
        Missing.make_edge(k, fb, start, end)
    }
    #[allow(clippy::too_many_arguments)]
    fn cliff(
        &mut self,
        c: &mut Recovery<'_>,
        geom: FilletGeomId,
        rail: EdgeId,
        side: EdgeId,
        adjacent_face: Option<FaceId>,
        trim: bool,
        extension: f64,
    ) -> Result<Option<FilletGeomId>> {
        // `this` is the solver of the geometry being processed
        let solver_id = caller(
            c.fillets.geom(geom)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver { fillet_geom: geom },
        )?;
        // upstream passes a NULL pAdjFace through; the side face is dereferenced there
        let side_face = adjacent_face.ok_or_else(|| {
            SolidError::invalid_input(OP, "CreateCliffRollOverSideFG: no adjacent face")
        })?;
        c.solver.solver_mut().create_cliff_roll_over_side_fg(
            c.k, c.target, c.fillets, solver_id, rail, side, side_face, trim, extension,
        )
    }
    fn corner_vertex(
        &mut self,
        c: &mut Recovery<'_>,
        vertex: VertexId,
        geom: FilletGeomId,
    ) -> Result<()> {
        // ProcessRollOver visits this solver's own geometries, so c.solver
        // is the solver identified by geom.fillet_solver().
        let solver_id = caller(
            c.fillets.geom(geom)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver { fillet_geom: geom },
        )?;
        // CalcRailIntEdgeuse reads the vertex's corner in the executive's table
        c.fillets.calc_rail_int_edgeuse_with_solver_ops(
            c.k,
            vertex,
            Some(geom),
            c.corners.lookup(),
            solver_id,
            &mut *c.solver,
            c.target,
        )
    }
    /// Not upstream (#2406): an End at a smooth vertex's
    /// rail end `vertex`, on the rail as traced again, where it crosses the End's plane
    /// (`CalcRailIntEndSurface`).
    fn end_vertex(
        &mut self,
        c: &mut Recovery<'_>,
        vertex: VertexId,
        geom: FilletGeomId,
    ) -> Result<()> {
        let id = caller(
            c.fillets.geom(geom)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver { fillet_geom: geom },
        )?;
        let context = OwnSolver {
            id,
            solver: c.solver.solver(),
            corners: c.corners.lookup(),
        };
        c.fillets
            .calc_rail_int_end_surface(c.k, vertex, c.corners.lookup(), &context, c.target)
    }
    /// Not upstream (#2406): [`RecoveryOps::recalc`]
    /// through the sections of the Ends at smooth vertices the geometry ends on.
    fn recalc_through(
        &mut self,
        c: &mut Recovery<'_>,
        geom: FilletGeomId,
        analytic: bool,
        direction: Option<Vec3>,
        ends: &[Option<TsectPnt>; 2],
    ) -> Result<()> {
        let [before, after] = ends;
        c.fillets.re_calc_fillet_geom_through(
            c.k,
            geom,
            c.solver,
            c.target,
            analytic,
            direction,
            None,
            [before.as_ref(), after.as_ref()],
        )
    }
    fn recalc(
        &mut self,
        c: &mut Recovery<'_>,
        geom: FilletGeomId,
        analytic: bool,
        direction: Option<Vec3>,
    ) -> Result<()> {
        c.fillets
            .re_calc_fillet_geom(c.k, geom, c.solver, c.target, analytic, direction, None)
    }
    /// Not upstream (#2406): the cross-section edges of a geometry that keeps its round
    /// ([`FilletBrep::calc_cross_sections`], as the re-trace computes them).
    fn cross_sections(&mut self, c: &mut Recovery<'_>, geom: FilletGeomId) -> Result<()> {
        c.fillets
            .calc_cross_sections(c.k, geom, c.solver.solver(), c.target)
    }
    fn surface_intersection(
        &mut self,
        k: &Kernel,
        fb: &mut FilletBrep,
        request: SupportIntersection<'_>,
    ) -> Result<Option<Curve>> {
        use super::super::p1::rails::{Missing, RailOps};
        Missing.surface_intersection(k, fb, request)
    }
    fn support(
        &mut self,
        c: &mut Recovery<'_>,
        edge: EdgeId,
        geom: FilletGeomId,
        approx_tol: f64,
        angle_tol: f64,
    ) -> Result<()>
    where
        Self: Sized,
    {
        c.support_edge(edge, geom, approx_tol, angle_tol, self)
    }
    fn trim_rails(&mut self, c: &mut Recovery<'_>, geom: FilletGeomId) -> Result<()> {
        let solver_id = caller(
            c.fillets.geom(geom)?.fillet_solver(),
            Solver::FilletGeomWithoutSolver { fillet_geom: geom },
        )?;
        c.fillets
            .trim_rail_curves_with_solver(c.k, geom, solver_id, c.solver.solver(), c.target)
    }
    fn copy_offset(
        &mut self,
        k: &Kernel,
        offset: &OffsetSurface,
    ) -> (Option<OffsetSurface>, Result<()>) {
        match offset.surface.copy(k) {
            Ok(surface) => (
                Some(OffsetSurface {
                    surface,
                    base_id: offset.base_id,
                }),
                Ok(()),
            ),
            Err(error) => (None, Err(error)),
        }
    }
}
pub(super) struct Missing;
impl RecoveryOps for Missing {}

/// Not upstream (#38009): the use of the rail's face `rail_face` on the side of a sheet where
/// the fillet's convexity is judged, the sector of the solver's edge use `solver_use` and its
/// radial. A rail that has rolled on to a face further off is followed there across radial
/// partners, which keep to one side (a lamina edge, which would turn to the other, is not
/// crossed). `None` where the filleted edge bounds material (its material side is known), and
/// for a face not reached.
///
/// # Errors
/// Those of the topology queries.
fn sheet_side(
    target: &Brep,
    solver_use: Option<EdgeuseId>,
    rail_face: Option<FaceId>,
) -> Result<Option<FaceuseId>> {
    let (Some(first), Some(rail_face)) = (solver_use, rail_face) else {
        return Ok(None);
    };
    let Some(filleted) = eu::edge(target, first)? else {
        return Ok(None);
    };
    if super::edge_bounds_material(target, filleted)? {
        return Ok(None);
    }
    let mut sides = Vec::new();
    for side_use in [Some(first), eu::radial(target, first)?]
        .into_iter()
        .flatten()
    {
        sides.extend(eu::faceuse(target, side_use)?);
    }
    let mut next = 0;
    while let Some(&side) = sides.get(next) {
        if target.faceuse(side)?.face == Some(rail_face) {
            return Ok(Some(side));
        }
        next += 1;
        for neighbour in eu::faceuse_neighbors(target, side, true)? {
            if !sides.contains(&neighbour) {
                sides.push(neighbour);
            }
        }
    }
    Ok(None)
}

/// The rolling-over solver as the edge calculators' context: its own geometries' solver,
/// the executive's corners for their extended surfaces.
struct OwnSolver<'a> {
    id: FilletSolverId,
    solver: &'a crate::blend::fillet_solver::p1::FilletSolver,
    corners: CornerLookup<'a>,
}

impl FilletEdgeContext for OwnSolver<'_> {
    fn solver(&self, id: FilletSolverId) -> Result<&crate::blend::fillet_solver::p1::FilletSolver> {
        if id == self.id {
            Ok(self.solver)
        } else {
            Err(SolidError::invalid_input(
                OP,
                "the rollover reads its own solver only",
            ))
        }
    }
    fn extended_surface(
        &self,
        corner: &crate::blend::fillet_corner::p3::FilletCorner,
        face: FaceId,
    ) -> Result<Option<&Surface>> {
        self.corners.extended_surface(corner, face)
    }
    fn solver_pair_ops_mut(
        &mut self,
        _id1: FilletSolverId,
        _id2: FilletSolverId,
    ) -> Result<(
        &mut dyn super::super::p1::FilletSolverOps,
        &mut dyn super::super::p1::FilletSolverOps,
    )> {
        Err(SolidError::invalid_input(
            OP,
            "the rollover reads its own solver only",
        ))
    }
}

fn get<T>(pair: &[T; 2], which: usize) -> Result<&T> {
    pair.get(which)
        .ok_or_else(|| SolidError::invalid_input(OP, "rail index past 1"))
}
fn get_mut<T>(pair: &mut [T; 2], which: usize) -> Result<&mut T> {
    pair.get_mut(which)
        .ok_or_else(|| SolidError::invalid_input(OP, "rail index past 1"))
}
/// `value`, or a defect (`SM_ERR_NULL_POINTER`) saying `why` the link it reads is never
/// missing: links the roll-over checked on entry or built itself (split pieces and their
/// vertices).
#[track_caller]
fn required<T>(value: Option<T>, why: &'static str) -> Result<T> {
    value.ok_or_else(|| SolidError::blend_null_defect(OP, why))
}

/// `value`, or the caller's set-up `cause`: the roll-over is public and reads the fillet
/// geometry, solver and corners its caller passes, so a missing link there is the
/// caller's input, not a kernel defect.
fn caller<T>(value: Option<T>, cause: Solver) -> Result<T> {
    value.ok_or_else(|| SolidError::blend_solver(OP, cause))
}

/// `value`, or [`Solver::OffsetSurfaceMissing`] at upstream's `SM_ERR_NULL_POINTER`: the
/// caller's solver lacks an offset surface (now, or when the segment saved them).
fn offset_required<T>(value: Option<T>) -> Result<T> {
    value.ok_or_else(|| {
        Failure::new(OP, BlendFailure::Solver(Solver::OffsetSurfaceMissing))
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()
    })
}

/// A rail of the roll-over lost its curve classification.
const CLASSIFIED: &str = "a rail of the roll-over lost its curve classification: the \
                          roll-over starts only on rails that have one, and the walk reads \
                          each classification from the rail it was installed on";
/// A split's vertex slot is empty.
const SPLIT_VERTEX: &str = "a split of the roll-over left no vertex for a rail that hit a side \
                            edge: each split fills the vertex of every rail that hit one";
/// The points inside a riding piece's other rail its balls are checked at, less one.
const RIDE_CHECKS: u32 = 10;
/// A riding piece's other rail has no curve.
const RIDE_RAIL_CURVE: &str = "the other rail of a piece that rides an edge has no curve: the \
                               trace that made the piece gave each rail one";

/// Not upstream (#16948): the refusal of a ride the recovery cannot build or hold (a segment
/// where both rails leave their faces, or a ball out of the edge's fan): the rail leaves the
/// face it rolls on, as a run off its face is refused without the ride.
fn ride_refused() -> SolidError {
    Failure::new(OP, BlendFailure::NoRoom(NoRoomReason::RailLeavesFace)).into_error()
}

/// Not upstream (#16948): whether the hit at `side` of a rail whose classification `cc` (of
/// `count` intervals) is at `index` belongs to a run off the face that rides an edge, as the
/// rails' judgement takes one (`rails_fit.rs`, [`edge_ride`]): the run is the interval at
/// `index` (off the face), or the one after it (the rail leaves at its end) or before it (the
/// rail comes back at its start). It leaves and comes back across `side`, one of the edges ridden
/// `partway`; or it goes on to an end of the rail from `side`, the rim ridden to that end's vertex
/// (`ends`, #42055), through any points of the face's boundary it touches from outside.
///
/// # Errors
/// Those of the classification's intervals.
fn rides_run(
    cc: &CurveClassification<FilletClassObject>,
    index: usize,
    count: usize,
    side: EdgeId,
    partway: &[EdgeId],
    ends: &[Option<(EdgeId, VertexId)>; 2],
) -> Result<Option<RiddenRun>> {
    let off = |i: usize| -> Result<bool> {
        Ok(i < count && cc.at(i)?.mid.point_class() == PointClassType::Unknown)
    };
    let run = if off(index)? {
        index
    } else if off(index + 1)? {
        index + 1
    } else if index > 0 && off(index - 1)? {
        index - 1
    } else {
        return Ok(None);
    };
    let edge_of = |pc: &PointClassification<FilletClassObject>| -> Result<Option<EdgeId>> {
        if pc.point_class() != PointClassType::Edge {
            return Ok(None);
        }
        Ok(match pc.object() {
            Some(o) => match o.target_entity()? {
                EntityRef::Edge(e) => Some(e),
                _ => None,
            },
            None => None,
        })
    };
    let (mut first, mut last) = (run, run);
    while first > 0 && off(first - 1)? {
        first -= 1;
    }
    while off(last + 1)? {
        last += 1;
    }
    let [at_start, at_end] = *ends;
    let to_the_point = |ridden: Option<(EdgeId, VertexId)>| {
        ridden
            .filter(|&(rim, _)| rim == side)
            .map(|(_, at)| RiddenRun::ToThePoint(at))
    };
    Ok(match (first == 0, last + 1 >= count) {
        (true, false) if edge_of(&cc.at(last)?.end)? == Some(side) => to_the_point(at_start),
        (false, true) if edge_of(&cc.at(first)?.start)? == Some(side) => to_the_point(at_end),
        (false, false) => {
            let interval = cc.at(run)?;
            (partway.contains(&side)
                && edge_of(&interval.start)? == Some(side)
                && edge_of(&interval.end)? == Some(side))
            .then_some(RiddenRun::Partway)
        }
        _ => None,
    })
}

/// How a run off the face rides an edge ([`rides_run`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RiddenRun {
    /// It leaves the face and comes back across the edge (#16948).
    Partway,
    /// It goes on along the face's rim to the vertex the face narrows to (#42055).
    ToThePoint(VertexId),
}

/// The part of the solver's tolerance a ride that runs out at a point is traced to: the balls of
/// traces to the whole of it were up to three times it off the rim (`tangent_rollover`,
/// `a_round_on_a_concave_edge_runs_out_where_the_slope_narrows_to_a_point`).
const RUN_OUT_TRACE: f64 = 0.1;

/// An end of a riding piece's rail has no vertex use in its geometry.
const RIDE_END_USE: &str = "an end of the rail of a piece that rides an edge has no vertex use \
                            in its geometry: the split that made the piece gave each rail end one";

/// The parameters of `section` on side `index`'s surface.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for a section with none there.
fn crossing_uv(section: &TsectPnt, index: usize) -> Result<Point2> {
    let uv = section
        .uv_curve_pv
        .get(index)
        .and_then(|pv| pv.first())
        .ok_or_else(|| SolidError::blend_null_defect(OP, RIDE_END_USE))?;
    Ok(Point2::new(uv.x, uv.y))
}

/// The parameters over `domain` of the ball's `centre` on `support`, an edge's pipe moved in onto
/// the edge ([`edge_ride`]): its foot on the pipe, which the centre lies on. The two share their
/// parameters. `None` where `support` is no moved pipe or the centre has no foot on it.
///
/// # Errors
/// Those of the drop.
fn pipe_foot(
    k: &Kernel,
    support: &Surface,
    domain: &Extent2d,
    centre: Point3,
) -> Result<Option<Point2>> {
    let crate::surface::surface::SurfaceKind::OffsetSurface(moved) = support.kind() else {
        return Ok(None);
    };
    let foot = moved.base_surface().drop_point::<NoObject>(
        k,
        centre,
        domain,
        &DropPointOptions::default(),
    )?;
    Ok(foot.success.then_some(foot.result_uv))
}

impl Recovery<'_> {
    /// Not upstream (#15767): gives rail end `to` of geometry `geom` the intersection point of
    /// `from`, the other rail's end at the same corner just solved after a roll-over: the
    /// round's ball there, with its UVs on the geometry's current offsets, from which `to`'s
    /// solve starts. Nothing is done where either end has no vertex use on `geom`.
    ///
    /// # Errors
    ///
    /// Those of the vertex use lookups.
    fn seed_from_solved_end(
        &mut self,
        from: VertexId,
        to: VertexId,
        geom: FilletGeomId,
    ) -> Result<()> {
        let (Some(src), Some(dst)) = (
            self.fillets.vu_at_rail_end(from, Some(geom), None, None)?,
            self.fillets.vu_at_rail_end(to, Some(geom), None, None)?,
        ) else {
            return Ok(());
        };
        let tsect = self.fillets.fillet_vertexuse(src)?.tsect_pnt().clone();
        self.fillets
            .fillet_vertexuse_mut(dst)?
            .set_tsect_pnt(&tsect);
        Ok(())
    }

    /// Not upstream (#15767): re-points corner vertex `vertex`, found on side edge use E of
    /// the face its rail rolled off, at the side edge use N on face `x` the rail rolled onto,
    /// where E's far end has three edges: E, the tangent edge T rolled over (between the rail's
    /// old face and `x`) and N (between `x` and E's other face, the end face)
    /// ([`side_edgeuse_across_rolled_edge`]). A vertex on a side edge of `x` already, or with
    /// no such continuation, is left as it is. Whether it was re-pointed.
    ///
    /// [`side_edgeuse_across_rolled_edge`]: crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge
    ///
    /// # Errors
    ///
    /// Those of the topology walks and the tangency test.
    fn side_edge_across_rolled_edge(&mut self, vertex: VertexId, x: FaceId) -> Result<bool> {
        let record = self.fillets.fillet_vertex(vertex)?;
        if record.point_class() != PointClassType::Edgeuse {
            return Ok(false);
        }
        let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
            return Ok(false);
        };
        let Some(side_edge) = eu::edge(self.target, side_eu)? else {
            return Ok(false);
        };
        if edge::faces(self.target, side_edge, None)?.contains(&x) {
            return Ok(false);
        }
        let tol = self.solver.solver().tangency_tolerance;
        let (start, end) = crate::topology::vertex::edge_vertex_pair(self.target, side_edge)?;
        for at in [start, end].into_iter().flatten() {
            let Some(beyond) = crate::blend::blend_corner::end::side_edgeuse_across_rolled_edge(
                self.k,
                self.target,
                side_eu,
                at,
                Some(x),
                tol,
            )?
            else {
                continue;
            };
            // N's edge use on the rail's face X
            let Some(on_x) = eu::radial(self.target, beyond)? else {
                continue;
            };
            self.fillets
                .fillet_vertex_mut(vertex)?
                .set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(on_x)));
            return Ok(true);
        }
        Ok(false)
    }

    fn split_rail(
        &mut self,
        geom: FilletGeomId,
        rail: EdgeId,
        ops: &mut impl RecoveryOps,
    ) -> Result<(VertexId, EdgeId)> {
        super::super::p1::rails::split_rail_with_ops(
            self.k,
            self.fillets,
            self.ownership,
            geom,
            rail,
            &mut RailAdapter(ops),
        )
    }
    fn support_edge(
        &mut self,
        support: EdgeId,
        geom: FilletGeomId,
        approx: f64,
        angle: f64,
        ops: &mut impl RecoveryOps,
    ) -> Result<()> {
        super::super::p1::rails::compute_support_edge_with_ops(
            self.k,
            self.fillets,
            self.ownership,
            support,
            geom,
            approx,
            angle,
            &mut RailAdapter(ops),
        )
    }
    fn rail_copy(&self, geom: FilletGeomId, which: usize) -> Result<Rail> {
        let rail = caller(
            self.fillets.geom(geom)?.rail(which),
            Solver::FilletGeomWithoutRail {
                fillet_geom: geom,
                side: which,
            },
        )?;
        let count = required(self.fillets.fillet_edge(rail)?.curve_class(), CLASSIFIED)?.size();
        // a rail edge with no curve is [`FilletSetUp::RailCurve`]
        let curve = edge::curve(self.fillets.brep(), rail)?
            .ok_or_else(|| {
                SolidError::blend(OP, BlendFailure::FilletSetUpInvalid(FilletSetUp::RailCurve))
            })?
            .copy(self.k)?;
        let primary = caller(
            eu::primary_edgeuse(self.fillets.brep(), rail)?,
            Solver::RailEdgeUseMissing { rail },
        )?;
        let (uv, _) = eu::uv_trim_curve(self.fillets.brep(), primary)?;
        let uv_curve = caller(uv, Solver::RailWithoutUvCurve { rail })?.copy(self.k)?;
        Ok(Rail {
            edge: rail,
            class_edge: rail,
            curve,
            uv_curve,
            count,
            index: 0,
            split_last_time: false,
        })
    }
    fn start(&self, rail: EdgeId) -> Result<VertexId> {
        caller(
            edge::vertex(self.fillets.brep(), rail)?,
            Solver::EdgeWithoutVertex { edge: rail },
        )
    }
    fn end(&self, rail: EdgeId) -> Result<VertexId> {
        let start = self.start(rail)?;
        caller(
            edge::other_vertex(self.fillets.brep(), rail, Some(start))?,
            Solver::EdgeWithoutVertex { edge: rail },
        )
    }
    /// Not upstream (#2406):
    /// whether geometry `geom`, a piece of the rollover that ends where a rail rolls over
    /// a tangent edge (`hits`) and is not the last, keeps its round. Its ball rolls on the
    /// same two faces as before (its offsets unchanged, `geom_type` the default), and its
    /// surface is the round by its definition (a [`SurfaceKind::ProceduralBlend`]), exact
    /// on both sides of the rollover's section: it is kept as the first trace built it,
    /// its rails trimmed at the section, where upstream traces it again
    /// (`ReCalcFilletGeom`) to the solver's approximation tolerance. Only the piece past
    /// the rollover, whose ball rolls on the face beyond, is traced again.
    ///
    /// [`SurfaceKind::ProceduralBlend`]: crate::surface::surface::SurfaceKind::ProceduralBlend
    ///
    /// # Errors
    ///
    /// Those of the geometry and offset lookups.
    fn keeps_round(
        &self,
        geom: FilletGeomId,
        geom_type: FilletGeomType,
        last: bool,
        hits: &[SideHit; 2],
        saved: &FilletSolverOffsetsData,
    ) -> Result<bool> {
        if last || geom_type != FilletGeomType::Default || !hits.iter().any(|h| h.tangent) {
            return Ok(false);
        }
        for which in 0..2 {
            if self.offset_changed(saved, which)? {
                return Ok(false);
            }
        }
        Ok(self
            .fillets
            .geom(geom)?
            .fillet_surface(None)?
            .is_some_and(|s| {
                matches!(
                    s.kind(),
                    crate::surface::surface::SurfaceKind::ProceduralBlend(_)
                )
            }))
    }

    fn offset_changed(&self, saved: &FilletSolverOffsetsData, which: usize) -> Result<bool> {
        Ok(self.solver.solver().surface(which)?.map(|s| s.key)
            != get(&saved.surfaces, which)?.as_ref().map(|s| s.key))
    }
    fn new_offset_key(&self) -> Result<u64> {
        self.solver
            .solver()
            .surfaces
            .iter()
            .flatten()
            .chain(self.solver.solver().detached.iter())
            .map(|s| s.key)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| SolidError::invalid_input(OP, "offset identity exhausted"))
    }

    /// Not upstream (#2406): geometry `geom`, the rollover's
    /// first or last piece, traced again, ends (at its start, or `last`, at its end) on an
    /// End at a smooth vertex: its rails end on the End's plane
    /// (`SM_FV_RAIL_X_EXTENDED_EDGEUSE`, two, not mates). The corner is adjusted, as one
    /// whose rail-edge-use vertex the rollover reaches: both ends are recomputed on the
    /// rails traced again (returned, for after the trace), each on its rail's face now (the
    /// face beyond, in a tangent rollover), and the cap's edge at each end lies on that
    /// face, for the adjusted corner's pass to build the End's edges on the new surface.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing rail, vertex or face; those of the lookups.
    fn retraced_end(
        &mut self,
        geom: FilletGeomId,
        last: bool,
        adjusted: &mut Vec<FilletCornerId>,
    ) -> Result<Vec<VertexId>> {
        let mut ends = Vec::new();
        let mut corner = None;
        for which in 0..2 {
            let rail = caller(
                self.fillets.geom(geom)?.rail(which),
                Solver::FilletGeomWithoutRail {
                    fillet_geom: geom,
                    side: which,
                },
            )?;
            let vertex = if last {
                self.end(rail)?
            } else {
                self.start(rail)?
            };
            let record = self.fillets.fillet_vertex(vertex)?;
            if record.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse {
                continue;
            }
            let Some(at) = record.fillet_corner() else {
                continue;
            };
            if self.corners.lookup().corner(at)?.end_cap.is_none() {
                continue;
            }
            corner = Some(at);
            ends.push((vertex, rail));
        }
        let Some(corner) = corner else {
            return Ok(Vec::new());
        };
        if !adjusted.contains(&corner) {
            adjusted.push(corner);
        }
        let mut out = Vec::new();
        for (vertex, rail) in ends {
            let face = caller(
                self.fillets.fillet_edge(rail)?.original_face(),
                Solver::RailWithoutFace { rail },
            )?;
            let record = self.fillets.fillet_vertex_mut(vertex)?;
            record.set_status(FilStatus::Unprocessed);
            record.set_point_class(PointClassType::Face, Some(EntityRef::Face(face)));
            for e in crate::topology::vertex::edges(self.fillets.brep(), vertex, None)? {
                let cap_edge = self.fillets.fillet_edge_mut(e)?;
                if cap_edge.fillet_edge_type() == FilletEdgeType::Precomputed {
                    cap_edge.set_original_face(Some(face));
                }
            }
            out.push(vertex);
        }
        Ok(out)
    }

    /// Not upstream (#2406): the sections of the Ends at
    /// smooth vertices that geometry `geom`'s rails end on, before its first point and
    /// after its last: each the section in the End's plane (square to the edge at the
    /// vertex, `FilletCorner::end_cap`), solved on the solver's offsets as they are now
    /// (those of the face rolled onto, in a tangent rollover) from the middle of the rails'
    /// present ends dropped on the plane (`sm_FindFilletTsectPnt`). The End's rail ends give the trace no
    /// point (they are found on the rails traced), so the geometry traced again runs
    /// through these, as the first trace runs through the edge's end there.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing rail, vertex or offset surface; `SM_ERR` where
    /// the plane's normal is not a plane's; those of the section's solve.
    fn end_sections(&mut self, geom: FilletGeomId) -> Result<[Option<TsectPnt>; 2]> {
        let mut out = [None, None];
        let rail0 = caller(
            self.fillets.geom(geom)?.rail(0),
            Solver::FilletGeomWithoutRail {
                fillet_geom: geom,
                side: 0,
            },
        )?;
        let along = self.fillets.vertex_point(self.end(rail0)?)?
            - self.fillets.vertex_point(self.start(rail0)?)?;
        for (slot, at_end) in out.iter_mut().zip([false, true]) {
            let mut ends = Vec::new();
            let mut normal = None;
            for which in 0..2 {
                let rail = caller(
                    self.fillets.geom(geom)?.rail(which),
                    Solver::FilletGeomWithoutRail {
                        fillet_geom: geom,
                        side: which,
                    },
                )?;
                let vertex = if at_end {
                    self.end(rail)?
                } else {
                    self.start(rail)?
                };
                let record = self.fillets.fillet_vertex(vertex)?;
                if record.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse {
                    continue;
                }
                let Some(corner) = record.fillet_corner() else {
                    continue;
                };
                let Some(cap) = self.corners.lookup().corner(corner)?.end_cap.as_ref() else {
                    continue;
                };
                let crate::surface::surface::p2::SurfaceKind::Plane(plane) = cap.kind() else {
                    return Err(SolidError::blend_solver(OP, Solver::EndCapNotPlane));
                };
                normal = Some((plane.is_planar().0, plane.evaluate_normal()));
                ends.push(self.fillets.vertex_point(vertex)?);
            }
            let (Some((origin, mut normal)), [a, b]) = (normal, ends.as_slice()) else {
                continue;
            };
            // the End's plane, its normal along the trace
            if normal.dot(along) < 0.0 {
                normal = -normal;
            }
            // the guess: the rails' ends' middle on the plane (a rail end that did not reach
            // the plane on the side face run on holds its rail's traced end, the vertex's
            // `place_rolled_rail_end`)
            let middle = *a + (*b - *a) * 0.5;
            let on_plane = middle - normal * (middle - origin).dot(normal);
            let base = |which: usize| -> Result<Surface> {
                Ok(offset_required(self.solver.solver().surface(which)?)?
                    .surface
                    .base_surface()
                    .clone())
            };
            let (base0, base1) = (base(0)?, base(1)?);
            let mut section = TsectPnt::new();
            crate::blend::fillet_solver::p3::find_fillet_tsect_pnt(
                &mut *self.solver,
                self.k,
                Some(&mut *self.target),
                &base0,
                &base1,
                on_plane,
                normal,
                &mut section,
            )?;
            section.curve_parameter = -crate::math::BIG_DOUBLE;
            *slot = Some(section);
        }
        Ok(out)
    }

    /// Not upstream (#16948): the section at `vertex`, an end of geometry `geom`'s rail `which`
    /// where that rail rides the edge `side` of the face `rolled_off`, on the solver's offsets as
    /// they are now (the edge's pipe on the riding side). The ball there touches `rolled_off` at
    /// the edge: its crossing is the rail's on that face, solved on the face's offsets `saved`
    /// from `guess` (`sm_CalcRailXEdge`, the solver's offsets and the rail's face put back while
    /// it runs), whose parameters are not the pipe's. The section is then solved again in the
    /// plane through the ball's centre square to the spine there, the two offsets' normals'
    /// cross product along the trace (`sm_FindFilletTsectPnt`, started from the ball's two
    /// contacts), and both rails' ends at the vertex take it.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing rail, vertex use or offset surface; those of the
    /// crossing, the normals' evaluation, the spine's direction (the offsets tangent there) and
    /// the section's solve.
    #[allow(clippy::too_many_arguments)]
    fn ride_end(
        &mut self,
        ops: &mut impl RecoveryOps,
        geom: FilletGeomId,
        vertex: VertexId,
        which: usize,
        side: EdgeId,
        rolled_off: FaceId,
        saved: &FilletSolverOffsetsData,
        saved_edges: [Option<RolledEdge>; 2],
        guess: Option<Point3>,
    ) -> Result<()> {
        let rail = caller(
            self.fillets.geom(geom)?.rail(which),
            Solver::FilletGeomWithoutRail {
                fillet_geom: geom,
                side: which,
            },
        )?;
        let riding = self.solver.solver().offsets_data()?;
        let riding_edges = self.solver.solver().rolled_edges;
        let rolled_onto = self.fillets.fillet_edge(rail)?.orig_face;
        self.solver.solver_mut().set_offsets_data(saved)?;
        self.solver.solver_mut().rolled_edges = saved_edges;
        self.fillets
            .fillet_edge_mut(rail)?
            .set_original_face(Some(rolled_off));
        let crossed = ops.rail_x_edge(self, vertex, geom, which, rail, side, guess);
        self.fillets
            .fillet_edge_mut(rail)?
            .set_original_face(rolled_onto);
        self.solver.solver_mut().rolled_edges = riding_edges;
        self.solver.solver_mut().set_offsets_data(&riding)?;
        crossed?;
        let vu = required(
            self.fillets
                .vu_at_rail_end(vertex, Some(geom), None, None)?,
            RIDE_END_USE,
        )?;
        let old = self.fillets.fillet_vertexuse(vu)?.tsect_pnt().clone();
        // the ball's centre and each offset's normal at the crossing, on the face's offsets it
        // was solved on, at its parameters there
        let mut centres = [Point3::UNDEF; 2];
        let mut normals = [Vec3::UNDEF; 2];
        for (index, ((centre, normal), slot)) in centres
            .iter_mut()
            .zip(normals.iter_mut())
            .zip(&saved.surfaces)
            .enumerate()
        {
            let offset: Surface = offset_required(slot.as_ref())?
                .surface
                .surface
                .clone()
                .into();
            let uv = crossing_uv(&old, index)?;
            *centre = offset.evaluate_point(self.k, uv)?;
            *normal = offset.evaluate_normal(self.k, uv, Side::Left, Side::Left)?;
        }
        let [centre, _] = centres;
        let [n0, n1] = normals;
        let along = self.fillets.vertex_point(self.end(rail)?)?
            - self.fillets.vertex_point(self.start(rail)?)?;
        let mut spine = n0.cross(n1).unitize()?;
        if spine.dot(along) < 0.0 {
            spine = -spine;
        }
        // where the ball touches each side: on the face, as the crossing was solved; on the
        // edge, the centre's foot on the pipe about it. The support itself is that pipe moved in
        // onto the edge, where every angle of the fan is the same point: a search for the
        // centre's foot on it finds them all equally near and goes on cutting the fan
        let mut feet = [Point2::UNDEF; 2];
        let mut domains = [None; 2];
        for (index, (foot, domain)) in feet.iter_mut().zip(domains.iter_mut()).enumerate() {
            let slot = offset_required(self.solver.solver().surface(index)?)?;
            let base = slot.surface.base_surface();
            let within = base.natural_uv_domain_with_nurb(self.k)?;
            *foot = if index == which {
                pipe_foot(self.k, base, &within, centre)?.ok_or_else(ride_refused)?
            } else {
                crossing_uv(&old, index)?
            };
            *domain = Some(within);
        }
        let ([uv0, uv1], [Some(domain0), Some(domain1)]) = (feet, domains) else {
            return Err(ride_refused());
        };
        let mut section = TsectPnt::new();
        let found = self.solver.point_on_plane_solve(
            self.k,
            Some(&mut *self.target),
            centre,
            spine,
            &domain0,
            &domain1,
            uv0,
            uv1,
            &mut section,
        )?;
        if !found {
            return Err(ride_refused());
        }
        *section.crv_deriv_mut() = spine;
        section.curve_parameter = old.curve_parameter;
        self.fillets
            .fillet_vertexuse_mut(vu)?
            .set_tsect_pnt(&section);
        if let Some(mate) = self.fillets.fillet_vertex(vertex)?.mate(0) {
            if let Some(mate_vu) = self.fillets.vu_at_rail_end(mate, Some(geom), None, None)? {
                self.fillets
                    .fillet_vertexuse_mut(mate_vu)?
                    .set_tsect_pnt(&section);
            }
        }
        Ok(())
    }

    /// Not upstream (#42055): where geometry `geom`, whose rail `which` rides the rim of a face
    /// that narrows to a point, ends at that point (its last end, `at_end`, or its first), the
    /// round runs out there: its ball touches the other face and the rim at the vertex itself. The
    /// corner holds that ball by its parameters on the two faces ([`FilletVertexType::OnVertex`]).
    /// On the riding side they are now those of the ball's centre on the rim's pipe. Whether the
    /// end is one; any other is left as it is.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing rail, vertex use or offset surface; those of the
    /// evaluation and the drop; a ride refused where the centre has no foot on the pipe.
    fn ride_out(&mut self, geom: FilletGeomId, at_end: bool, which: usize) -> Result<bool> {
        let mut runs_out = false;
        for side in 0..2 {
            let rail = caller(
                self.fillets.geom(geom)?.rail(side),
                Solver::FilletGeomWithoutRail {
                    fillet_geom: geom,
                    side,
                },
            )?;
            let vertex = if at_end {
                self.end(rail)?
            } else {
                self.start(rail)?
            };
            if self.fillets.fillet_vertex(vertex)?.fillet_vertex_type()
                != FilletVertexType::OnVertex
            {
                continue;
            }
            runs_out = true;
            for vu in self.fillets.brep().vertex(vertex)?.vertexuses.clone() {
                let mut section = self.fillets.fillet_vertexuse(vu)?.tsect_pnt().clone();
                let other: Surface = offset_required(self.solver.solver().surface(1 - which)?)?
                    .surface
                    .surface
                    .clone()
                    .into();
                let centre = other.evaluate_point(self.k, crossing_uv(&section, 1 - which)?)?;
                let pipe = offset_required(self.solver.solver().surface(which)?)?
                    .surface
                    .base_surface();
                let within = pipe.natural_uv_domain_with_nurb(self.k)?;
                let foot = pipe_foot(self.k, pipe, &within, centre)?.ok_or_else(ride_refused)?;
                *section.uv_pos_mut(if which == 0 {
                    SrfIndex::First
                } else {
                    SrfIndex::Second
                }) = foot;
                self.fillets
                    .fillet_vertexuse_mut(vu)?
                    .set_tsect_pnt(&section);
            }
        }
        Ok(runs_out)
    }

    /// Not upstream (#16948): whether the balls of geometry `geom`, whose rail `which` rides
    /// `side` from the face `rolled_off` to the face `beyond`, are held by that edge as traced.
    /// Checked at nine points spread evenly inside the other rail ([`RIDE_CHECKS`]), not between
    /// them: the ball's centre `r` from the other rail's face along its outward normal lies `r`
    /// from `side` (within the solver's fit and twice the edge's tolerance, the bound a rail
    /// rolled onto an edge is accepted on), and the ball lies in the closed fan between the two
    /// faces' outward normals at that point of the edge, to within the same bound its centre is
    /// known to ([`held_by_edge`]). The pipe's fan is taken at the edge's middle; this looks at it
    /// where the ball is. At the piece's two ends the ball touches `rolled_off` as well, on the
    /// fan's bound, and a point near an end lies as near it as the edge crosses the rail flatly,
    /// so no angle inside the fan is asked for.
    ///
    /// # Errors
    /// `SM_ERR_NULL_POINTER` for a missing rail, curve or offset surface; those of the drops,
    /// the normals and the closest points; a cancellation.
    fn ride_carried(
        &self,
        geom: FilletGeomId,
        which: usize,
        side: EdgeId,
        rolled_off: FaceId,
        beyond: FaceId,
    ) -> Result<bool> {
        let other = 1 - which;
        let rail = caller(
            self.fillets.geom(geom)?.rail(other),
            Solver::FilletGeomWithoutRail {
                fillet_geom: geom,
                side: other,
            },
        )?;
        let face = caller(
            self.fillets.fillet_edge(rail)?.original_face(),
            Solver::RailWithoutFace { rail },
        )?;
        let curve = required(edge::curve(self.fillets.brep(), rail)?, RIDE_RAIL_CURVE)?;
        let span = edge::interval(self.fillets.brep(), rail)?;
        let radius = offset_required(self.solver.solver().surface(other)?)?
            .surface
            .offset_distance()
            .abs();
        let zone = edge::tolerance(&*self.target, side)?.max(self.target.tolerance());
        let bound = self.solver.solver().approx_tol_3d + 2.0 * zone;
        for i in 1..RIDE_CHECKS {
            self.k.check_cancelled(OP)?;
            let at = span.evaluate(f64::from(i) / f64::from(RIDE_CHECKS));
            let foot = curve.evaluate_point(self.k, at)?;
            let Some(up) = outward_normal_near(self.k, &*self.target, face, foot)? else {
                return Ok(false);
            };
            let centre = foot + up * radius;
            let on =
                crate::query::api_queries::edge_closest_point(self.k, &*self.target, side, centre)?
                    .closest;
            if (on.distance - radius).abs() > bound {
                return Ok(false);
            }
            let (Some(n0), Some(n1)) = (
                outward_normal_near(self.k, &*self.target, rolled_off, on.point)?,
                outward_normal_near(self.k, &*self.target, beyond, on.point)?,
            ) else {
                return Ok(false);
            };
            if !held_by_edge(centre, on.point, n0, n1, bound)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn process(
        &mut self,
        id: FilletGeomId,
        adjusted: &mut Vec<FilletCornerId>,
        ops: &mut impl RecoveryOps,
    ) -> Result<()> {
        if self.fillets.geom(id)?.fillet_geom_type() == FilletGeomType::Blends {
            return Ok(());
        }
        // Preserve rail-0 NER before touching rail 1.
        let r0 = caller(
            self.fillets.geom(id)?.rail(0),
            Solver::FilletGeomWithoutRail {
                fillet_geom: id,
                side: 0,
            },
        )?;
        let cc0 =
            self.fillets.fillet_edge(r0)?.curve_class().ok_or_else(|| {
                SolidError::blend_solver(OP, Solver::RailNotClassified { which: 0 })
            })?;
        let n0 = cc0.size();
        let r1 = caller(
            self.fillets.geom(id)?.rail(1),
            Solver::FilletGeomWithoutRail {
                fillet_geom: id,
                side: 1,
            },
        )?;
        let cc1 =
            self.fillets.fillet_edge(r1)?.curve_class().ok_or_else(|| {
                SolidError::blend_solver(OP, Solver::RailNotClassified { which: 1 })
            })?;
        if n0 == 1 && cc1.size() == 1 {
            let unknown0 = cc0.at(0)?.mid.point_class() == PointClassType::Unknown;
            let unknown1 = cc1.at(0)?.mid.point_class() == PointClassType::Unknown;
            if !unknown0 && !unknown1 {
                return Ok(());
            }
            let corner = self
                .fillets
                .fillet_vertex(self.start(r0)?)?
                .fillet_corner()
                .ok_or_else(|| SolidError::blend_solver(OP, Solver::RolloverCornerMissing))?;
            // `SM_FCR_N_x_1_CLOSED`: one closed blend meeting itself, now the blend corner's
            // closed Join (the fork's `IsClosedJoin()`, 543d25a; WR-697) or closed Turn (#2349)
            let corner_type = self.corners.corner_type(corner)?;
            let meets_itself =
                corner_type == FilletCornerType::NByTwo && self.corners.meets_itself(corner)?;
            if !meets_itself {
                return Err(SolidError::blend_solver(
                    OP,
                    Solver::ClosedBlendDoesNotMeetItself { corner_type },
                ));
            }
            if unknown0 {
                ops.full(self, id, 0)?;
            }
            // The second interval is read after the first call, as upstream's
            // reference can observe mutations performed by full recovery.
            if required(self.fillets.fillet_edge(r1)?.curve_class(), CLASSIFIED)?
                .at(0)?
                .mid
                .point_class()
                == PointClassType::Unknown
            {
                ops.full(self, id, 1)?;
            }
            return Ok(());
        }
        // Not upstream (#16948): a ride refused partway leaves the solver on its own faces again,
        // as each segment does behind it: what reads the solver after the refusal (the search for
        // the radius that fits) works on them, not on the edge's pipe
        let saved = self.solver.solver().offsets_data()?;
        let saved_rolled_edges = self.solver.solver().rolled_edges;
        let rides = self.solver.solver().rides_an_edge();
        let walked = self.segments(id, adjusted, ops);
        if rides && walked.is_err() {
            self.solver.solver_mut().set_offsets_data(&saved)?;
            self.solver.solver_mut().rolled_edges = saved_rolled_edges;
        }
        walked
    }

    fn segments(
        &mut self,
        id: FilletGeomId,
        adjusted: &mut Vec<FilletCornerId>,
        ops: &mut impl RecoveryOps,
    ) -> Result<()> {
        let solver_eu = self.solver.solver().edgeuse(0)?.ok_or_else(|| {
            SolidError::blend_solver(OP, Solver::SolverEdgeUseMissing { index: 0 })
        })?;
        let convex = ops.convex(self, solver_eu, 10, false, 0.0)?;
        let surface = caller(
            self.fillets.geom(id)?.fillet_surface(None)?,
            Solver::FilletGeomWithoutSurface { fillet_geom: id },
        )?;
        let analytic = if surface.is_kind_of(crate::surface::surface::p2::B_SPLINE_SURFACE_TYPE)? {
            SurfOfRevolution::is_nurb_surface_surf_of_revolution(self.k, surface, 1.0)?.is_some()
        } else {
            false
        };
        let mut rails = [self.rail_copy(id, 0)?, self.rail_copy(id, 1)?];
        let original_surface = caller(
            self.fillets.geom(id)?.fillet_surface(None)?,
            Solver::FilletGeomWithoutSurface { fillet_geom: id },
        )?
        .copy(self.k)?;
        let mut processing_rollover = false;
        let mut corner_eu = None;
        let mut corner_vertex = None;
        let mut support_edges = Vec::new();
        // the sharp edges a rail rides (#16948, [`edge_ride`]): its crossings are found as a
        // tangent edge's are
        let mut ridden: Vec<EdgeId> = Vec::new();
        let mut current_geom = id;
        let mut budget = rails.iter().try_fold(8usize, |b, r| {
            self.target
                .edgeuses()
                .len()
                .checked_add(1)
                .and_then(|fan| r.count.checked_mul(fan))
                .and_then(|n| n.checked_mul(4))
                .and_then(|n| b.checked_add(n))
                .ok_or_else(|| SolidError::invalid_input(OP, "rollover interval count overflow"))
        })?;
        while rails.iter().all(|r| r.index < r.count) {
            budget = budget.checked_sub(1).ok_or_else(|| {
                SolidError::invalid_input(OP, "rollover segment walk did not progress")
            })?;
            let first = rails.iter().all(|r| r.index == 0);
            let mut last = rails.iter().all(|r| r.index == r.count - 1);
            let saved = self.solver.solver().offsets_data()?;
            let saved_rolled_edges = self.solver.solver().rolled_edges;
            let mut geom_type = FilletGeomType::Default;
            let mut hits = [SideHit::default(); 2];
            let mut adjacent = [None; 2];
            // the face a rail that rides an edge in this segment rolled off, and the edge and
            // the face beyond it (#16948)
            let mut rode_off: [Option<FaceId>; 2] = [None, None];
            let mut rode_over: Option<(usize, EdgeId, FaceId, FaceId)> = None;
            for (which, rail) in rails.iter_mut().enumerate() {
                // Upstream resets side-edge slots each segment: pPrevSideEdge is
                // therefore NULL, including on a final unclassified segment.
                let previous_side = get(&hits, which)?.edge;
                if rail.count == 1 {
                    continue;
                }
                let cc = required(
                    self.fillets.fillet_edge(rail.class_edge)?.curve_class(),
                    CLASSIFIED,
                )?
                .clone();
                let mut hit = ops.find_side(
                    self,
                    SideSearch {
                        classification: &cc,
                        index: &mut rail.index,
                        rail: rail.edge,
                        original_curve: &rail.curve,
                        original_uv_curve: &rail.uv_curve,
                        original_surface: &original_surface,
                        convex,
                        corner_edgeuse: &mut corner_eu,
                        corner_vertex: &mut corner_vertex,
                        tangency_tolerance: self.solver.solver().tangency_tolerance,
                    },
                )?;
                // Not upstream (#16948): a concave round's rail that leaves its face across a
                // sharp convex edge, which no wall carried on trims, rides it: it rolls over
                // that edge as over a tangent one, onto the edge's pipe ([`edge_ride`]), where
                // the rails' judgement took it (`FilletSolver::ridden_edges`)
                let ridden_run = match hit.edge {
                    Some(side) if !hit.tangent && !hit.trim => {
                        let base = self.solver.solver();
                        rides_run(
                            &cc,
                            rail.index,
                            rail.count,
                            side,
                            get(&base.ridden_edges, which)?,
                            get(&base.ridden_ends, which)?,
                        )?
                        .map(|run| (side, run))
                    }
                    _ => None,
                };
                let ride = match ridden_run {
                    Some((side, run)) => {
                        let original_face = caller(
                            self.fillets.fillet_edge(rail.edge)?.original_face(),
                            Solver::RailWithoutFace { rail: rail.edge },
                        )?;
                        edge_ride(
                            &*self.solver,
                            self.k,
                            self.target,
                            original_face,
                            side,
                            which,
                            match run {
                                RiddenRun::Partway => None,
                                RiddenRun::ToThePoint(at) => Some(at),
                            },
                        )?
                    }
                    None => None,
                };
                if let (Some(side), Some(_)) = (hit.edge, ride.as_ref()) {
                    hit.tangent = true;
                    hit.opposite_normals = false;
                    if !ridden.contains(&side) {
                        ridden.push(side);
                    }
                }
                *get_mut(&mut hits, which)? = hit;
                let Some(side) = hit.edge else {
                    if rail.index == rail.count - 1 {
                        get_mut(&mut hits, which)?.edge = previous_side;
                        last = true;
                    }
                    continue;
                };
                if cc.at(rail.index)?.mid.point_class() == PointClassType::Unknown {
                    let original_face = caller(
                        self.fillets.fillet_edge(rail.edge)?.original_face(),
                        Solver::RailWithoutFace { rail: rail.edge },
                    )?;
                    let face = edge::faces(self.target, side, None)?
                        .into_iter()
                        .find(|f| *f != original_face)
                        .ok_or_else(|| {
                            SolidError::blend_solver(
                                OP,
                                Solver::RolloverHasNoFaceBeyond { edge: side },
                            )
                        })?;
                    *get_mut(&mut adjacent, which)? = Some(face);
                    if let Some(ride) = ride {
                        *get_mut(&mut rode_off, which)? = Some(original_face);
                        rode_over = Some((which, side, original_face, ride.beyond));
                        // the ball on the edge's pipe, of the same offset, its sign (and the
                        // solver's orientation on this side) turned where the pipe's normal
                        // faces the other way, as a roll onto an edge before the trace
                        geom_type = FilletGeomType::TangentRollover;
                        let own = offset_required(self.solver.solver().surface(which)?)?
                            .surface
                            .offset_distance();
                        let mut distance = own;
                        if ride.support.offset * own < 0.0 {
                            distance *= -1.0;
                            *get_mut(&mut self.solver.solver_mut().orientations, which)? *= -1.0;
                        }
                        let mut offset = OffsetSurface::new(
                            self.k,
                            distance,
                            ride.support.surface,
                            SurfaceId::Face(ride.beyond),
                            crate::surface::offset_surface::SS_UNKNOWN,
                        )?;
                        offset.set_allow_extension(true);
                        let key = self.new_offset_key()?;
                        self.solver.solver_mut().set_surface(
                            which,
                            Some(OffsetSurfaceSlot {
                                key,
                                surface: offset.clone(),
                            }),
                        )?;
                        if let Some(slot) = self.solver.solver_mut().rolled_edges.get_mut(which) {
                            *slot = Some(RolledEdge {
                                edge: side,
                                fan: ride.support.fan,
                            });
                        }
                        self.fillets
                            .geom_mut(current_geom)?
                            .set_offset_surface(which, Some(offset))?;
                    } else if !hit.tangent || hit.trim {
                        geom_type = FilletGeomType::CliffRollover;
                    } else {
                        geom_type = FilletGeomType::TangentRollover;
                        let mut distance = offset_required(self.solver.solver().surface(which)?)?
                            .surface
                            .offset_distance();
                        if hit.opposite_normals {
                            distance *= -1.0;
                            *get_mut(&mut self.solver.solver_mut().orientations, which)? *= -1.0;
                        }
                        let base = self.target.face(face)?.surface.as_ref().ok_or_else(|| {
                            Failure::new(OP, BlendFailure::FaceHasNoSurface)
                                .with_status(SM_ERR_NULL_POINTER)
                                .at(EntityRef::Face(face))
                                .into_error()
                        })?;
                        let mut offset = OffsetSurface::new(
                            self.k,
                            distance,
                            base.clone(),
                            SurfaceId::Face(face),
                            crate::surface::offset_surface::SS_UNKNOWN,
                        )?;
                        offset.set_allow_extension(true);
                        let key = self.new_offset_key()?;
                        self.solver.solver_mut().set_surface(
                            which,
                            Some(OffsetSurfaceSlot {
                                key,
                                surface: offset.clone(),
                            }),
                        )?;
                        self.fillets
                            .geom_mut(current_geom)?
                            .set_offset_surface(which, Some(offset))?;
                    }
                    self.fillets
                        .geom_mut(current_geom)?
                        .set_fillet_geom_type(geom_type);
                }
            }
            // Not upstream (#16948): a piece rides an edge on one rail only, the other on its
            // face: a segment where the other rail leaves its face too is not built, and the
            // blend is built again without the ride (the ops blend's retry)
            if rode_over.is_some()
                && (geom_type != FilletGeomType::TangentRollover
                    || adjacent.iter().filter(|a| a.is_some()).count() > 1)
            {
                return Err(ride_refused());
            }
            let mut params = [0.0; 2];
            for (param, rail) in params.iter_mut().zip(&rails) {
                *param = required(
                    self.fillets.fillet_edge(rail.class_edge)?.curve_class(),
                    CLASSIFIED,
                )?
                .at(rail.index)?
                .max();
            }
            let mut guess = 0.0;
            if corner_eu.is_none() {
                let [p0, p1] = params;
                if (p0 - p1).abs() < 1.0e-3 {
                    guess = p0;
                    for r in &mut rails {
                        r.index += 1;
                    }
                } else if p0 < p1 {
                    guess = p0;
                    get_mut(&mut rails, 0)?.index += 1;
                } else {
                    guess = p1;
                    get_mut(&mut rails, 1)?.index += 1;
                }
            }
            if hits.iter().all(|h| h.edge.is_none()) {
                if !last {
                    continue;
                }
                if !processing_rollover {
                    return Ok(());
                }
            }
            processing_rollover = true;
            let mut new_geom = None;
            let mut new_rails = [None; 2];
            let mut new_vertices = [None; 2];
            if last {
                for (which, rail) in rails.iter().enumerate() {
                    if self.offset_changed(&saved, which)? {
                        self.fillets
                            .fillet_edge_mut(rail.edge)?
                            .set_original_face(*get(&adjacent, which)?);
                    }
                }
            } else {
                if matches!(
                    geom_type,
                    FilletGeomType::CliffRollover | FilletGeomType::Default
                ) && hits.iter().all(|h| !h.tangent)
                {
                    for (which, hit) in hits.iter().enumerate() {
                        if hit.edge.is_none() {
                            continue;
                        }
                        let (vertex, rail) =
                            ops.split_rail(self, current_geom, get(&rails, which)?.edge)?;
                        *get_mut(&mut new_vertices, which)? = Some(vertex);
                        *get_mut(&mut new_rails, which)? = Some(rail);
                        let geom = self.fillets.geom_mut(current_geom)?;
                        if which == 0 {
                            geom.other_rails1.push(rail);
                        } else {
                            geom.other_rails2.push(rail);
                        }
                    }
                } else {
                    let geom = ops.topology_split(self, current_geom)?;
                    new_geom = Some(geom);
                    self.solver.solver_mut().fillet_geoms.push(geom);
                    for (slot, rail) in new_vertices.iter_mut().zip(&rails) {
                        *slot = Some(self.end(rail.edge)?);
                    }
                    for which in 0..2 {
                        let vertex = required(*get(&new_vertices, which)?, SPLIT_VERTEX)?;
                        let mate = *get(&new_vertices, 1 - which)?;
                        self.fillets.fillet_vertex_mut(vertex)?.set_mate(0, mate);
                    }
                }
                for (which, rail) in rails.iter().enumerate() {
                    if self.offset_changed(&saved, which)? {
                        self.fillets
                            .fillet_edge_mut(rail.edge)?
                            .set_original_face(*get(&adjacent, which)?);
                        let orig = offset_required(get(&saved.surfaces, which)?.as_ref())?;
                        // Bare Copy: upstream ignores its status but uses its output.
                        let (copy, status) = ops.copy_offset(self.k, &orig.surface);
                        // fork 66b02de passes this on (SER)
                        status?;
                        if let Some(copy) = copy {
                            self.fillets
                                .geom_mut(required(
                                    new_geom,
                                    "the solver's offset changed in a segment that split no \
                                     geometry: only a tangent roll-over replaces an offset, and \
                                     a tangent roll-over that is not the last splits the geometry",
                                )?)?
                                .set_offset_surface(which, Some(copy))?;
                        }
                    }
                    let hit = get(&hits, which)?;
                    let Some(side) = hit.edge else {
                        continue;
                    };
                    let vertex = required(*get(&new_vertices, which)?, SPLIT_VERTEX)?;
                    if hit.tangent || corner_eu.is_none() {
                        self.fillets
                            .fillet_vertex_mut(vertex)?
                            .set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
                        if let Some(mate) = *get(&new_vertices, 1 - which)? {
                            self.fillets
                                .fillet_vertex_mut(mate)?
                                .set_fillet_vertex_type(FilletVertexType::Mate);
                        }
                        let point = if corner_eu.is_none() {
                            Some(rail.curve.evaluate_point(self.k, guess)?)
                        } else {
                            None
                        };
                        self.fillets
                            .fillet_vertex_mut(vertex)?
                            .set_point_class(PointClassType::Edge, Some(EntityRef::Edge(side)));
                        match *get(&rode_off, which)? {
                            // Not upstream (#16948): where the rail comes back onto the face it
                            // rode an edge of, the piece that rode it ends on the pipe
                            Some(face) => {
                                self.ride_end(
                                    ops,
                                    current_geom,
                                    vertex,
                                    which,
                                    side,
                                    face,
                                    &saved,
                                    saved_rolled_edges,
                                    point,
                                )?;
                            }
                            None => {
                                ops.rail_x_edge(
                                    self,
                                    vertex,
                                    current_geom,
                                    which,
                                    rail.edge,
                                    side,
                                    point,
                                )?;
                            }
                        }
                    } else {
                        self.fillets
                            .fillet_vertex_mut(vertex)?
                            .set_fillet_vertex_type(FilletVertexType::CliffRailXEdge);
                        self.fillets.fillet_vertex_mut(vertex)?.set_point_class(
                            PointClassType::Edgeuse,
                            corner_eu.map(EntityRef::Edgeuse),
                        );
                    }
                }
            }
            if !first {
                for (which, rail) in rails.iter().enumerate() {
                    if !rail.split_last_time {
                        continue;
                    }
                    let vertex = self.start(rail.edge)?;
                    let record = self.fillets.fillet_vertex(vertex)?;
                    if record.fillet_vertex_type() != FilletVertexType::RailXEdgeuse {
                        continue;
                    }
                    let Some(EntityRef::Edge(side)) = record.point_class_object() else {
                        return Err(SolidError::blend_null_defect(
                            OP,
                            "a rail-crosses-edge vertex is not on an edge: the walk marks a \
                             vertex as one only with the side edge as its point's object",
                        ));
                    };
                    let guess = self.fillets.vertex_point(vertex)?;
                    // Not upstream (#16948): the start of a piece that rides the edge takes its
                    // section on the pipe; the piece after it, back on the face, its crossing
                    // on the face's offset, as at a tangent edge
                    if let (true, Some(face)) = (ridden.contains(&side), *get(&rode_off, which)?) {
                        self.ride_end(
                            ops,
                            current_geom,
                            vertex,
                            which,
                            side,
                            face,
                            &saved,
                            saved_rolled_edges,
                            Some(guess),
                        )?;
                    } else if ridden.contains(&side) || ops.tangent(self, side, guess)? {
                        ops.rail_x_edge(
                            self,
                            vertex,
                            current_geom,
                            which,
                            rail.edge,
                            side,
                            Some(guess),
                        )?;
                    }
                }
            }
            if geom_type == FilletGeomType::CliffRollover {
                for (which, hit) in hits.iter().enumerate() {
                    let Some(side) = hit.edge else {
                        continue;
                    };
                    if corner_eu.is_some() && !hit.trim {
                        // This is target-B-rep geometry, copied into a new pseudo vertex.
                        let corner_vertex = corner_vertex.ok_or_else(|| {
                            SolidError::blend_solver(OP, Solver::VertexUseWithoutVertex)
                        })?;
                        let point = self.target.vertex(corner_vertex)?.point;
                        // SmFilletVertex() + SetPoint: retain SmVertex's zero
                        // tolerance rather than Brep::add_vertex's zone default.
                        let end = self.fillets.brep_mut().add_vertex_record(Vertex {
                            point,
                            ..Vertex::default()
                        })?;
                        let mut record = FilletVertex::new(self.k, None);
                        record.set_fillet_vertex_type(FilletVertexType::OnVertex);
                        record.set_status(FilStatus::Processed);
                        self.fillets.insert_fillet_vertex(end, record);
                        let support = ops.make_edge(
                            self.k,
                            self.fillets,
                            end,
                            (*get(&new_vertices, which)?).ok_or_else(|| {
                                SolidError::blend_solver(OP, Solver::CliffCornerOnLastPiece)
                            })?,
                        )?;
                        self.fillets
                            .fillet_edge_mut(support)?
                            .set_fillet_edge_type(FilletEdgeType::OnExtendEdge);
                        support_edges.push(support);
                    }
                    let rail = get(&rails, which)?.edge;
                    self.fillets
                        .fillet_edge_mut(rail)?
                        .set_fillet_edge_type(FilletEdgeType::CliffRail);
                    let extension = offset_required(get(&saved.surfaces, which)?.as_ref())?
                        .surface
                        .offset_distance()
                        .abs();
                    ops.cliff(
                        self,
                        current_geom,
                        rail,
                        side,
                        *get(&adjacent, which)?,
                        hit.trim,
                        extension,
                    )?;
                    break;
                }
            }
            // Not upstream (#2406): a piece before a tangent rollover whose ball keeps both
            // its supports keeps its round by its definition, not traced again
            let keeps_round = self.keeps_round(current_geom, geom_type, last, &hits, &saved)?;
            let mut carried_across = [false; 2];
            if (first ^ last) && geom_type == FilletGeomType::TangentRollover {
                self.chain_tangent_rollover_to_end(
                    &mut chain::ChainEndState {
                        current_geom: &mut current_geom,
                        rails: &mut rails,
                        adjacent: &mut adjacent,
                        hits: &hits,
                        carried_across: &mut carried_across,
                        last,
                        analytic,
                    },
                    ops,
                )?;
            }
            // the Ends at smooth vertices the geometry traced again below ends on
            let mut end_vertices = Vec::new();
            if !keeps_round && (hits.iter().any(|h| h.tangent) || last) {
                for (at_end, ends_there) in [(false, first), (true, last)] {
                    if ends_there {
                        end_vertices.extend(self.retraced_end(current_geom, at_end, adjusted)?);
                    }
                }
            }
            if first || last {
                let mut solved_corner: Option<(FilletCornerId, VertexId)> = None;
                // the end solved there was carried across the rolled edge onto the edge
                // between the face rolled onto and the end face (#15767)
                let mut solved_across_rolled_edge = false;
                for which in 0..2 {
                    let rail = caller(
                        self.fillets.geom(current_geom)?.rail(which),
                        Solver::FilletGeomWithoutRail {
                            fillet_geom: current_geom,
                            side: which,
                        },
                    )?;
                    let vertex = if last {
                        self.end(rail)?
                    } else {
                        self.start(rail)?
                    };
                    let record = self.fillets.fillet_vertex(vertex)?;
                    if record.fillet_vertex_type() != FilletVertexType::RailXEdgeuse {
                        continue;
                    }
                    let Some(corner) = record.fillet_corner() else {
                        continue;
                    };
                    // only the other rail's end at the corner just solved (below)
                    if solved_corner.is_some_and(|(c, _)| c != corner) {
                        break;
                    }
                    if !adjusted.contains(&corner) {
                        adjusted.push(corner);
                    }
                    if geom_type == FilletGeomType::TangentRollover {
                        // Not upstream (#15767): this rail rolled onto face X; its end on a
                        // side edge of the face it rolled off lies past that edge's end, on
                        // the edge between X and the end face beyond the rolled-over edge
                        let across = *get(&carried_across, which)?
                            || match *get(&adjacent, which)? {
                                Some(x) => self.side_edge_across_tangent_chain(vertex, x)?,
                                None => false,
                            };
                        // Not upstream (#15767): the other rail's end at that corner is solved
                        // from the rolled end's ball, whose points lie on the geometry's new
                        // offsets; its own point's UVs are on the offset the roll-over replaced
                        if let Some((_, solved)) = solved_corner {
                            self.seed_from_solved_end(solved, vertex, current_geom)?;
                        }
                        self.fillets
                            .fillet_vertex_mut(vertex)?
                            .set_status(FilStatus::Unprocessed);
                        if let Some(mate) = self.fillets.fillet_vertex(vertex)?.mate(0) {
                            let record = self.fillets.fillet_vertex_mut(mate)?;
                            record.set_status(FilStatus::Unprocessed);
                            record.set_point_class(
                                PointClassType::Face,
                                get(&adjacent, 1 - which)?.map(EntityRef::Face),
                            );
                        }
                        ops.corner_vertex(self, vertex, current_geom)?;
                        if self.fillets.fillet_vertex(vertex)?.status()
                            == FilStatus::SolverNotConverge
                        {
                            return Err(SolidError::blend_solver(
                                OP,
                                Solver::CornerVertexNotConverged,
                            ));
                        }
                        // Not upstream (#15767): a corner whose two rail ends are each on
                        // their own side edge (no mates; an open end's Nx2 corner) has both
                        // solved from the round's ball, which the roll-over changed: the
                        // other rail's end is solved again too, not left at the ball before it.
                        // Only an end solved here seeds it: one that found no side edge
                        // (`NoIntRailEu`) keeps its point from before the roll-over
                        if solved_corner.is_none()
                            && self.fillets.fillet_vertex(vertex)?.is_processed()
                            && self.fillets.fillet_vertex(vertex)?.mate(0).is_none()
                        {
                            solved_corner = Some((corner, vertex));
                            solved_across_rolled_edge = across;
                            continue;
                        }
                    }
                    break;
                }
                // Not upstream (#29742): where the end solved there was carried across the
                // rolled edge, the End's rail rolled onto the face beyond just before it, and
                // the other rail's end at that corner, where its rail crosses the end face's
                // surface past the end of its side edge (`SM_FV_RAIL_X_EXTENDED_EDGEUSE`),
                // lies on the rail as the ball before the roll-over traced it. The geometry
                // traced again below runs from the solved end's ball, so its rail crosses that
                // surface elsewhere: the end is found again on it after the trace
                // (`CalcRailIntEndSurface`), as an End's at a smooth vertex is, and the end rib
                // then runs between points of the surface traced again. An end solved on its
                // own side edge leaves the other where it was
                if let (Some((corner, _)), true) = (solved_corner, solved_across_rolled_edge) {
                    if geom_type == FilletGeomType::TangentRollover
                        && !keeps_round
                        && (hits.iter().any(|h| h.tangent) || last)
                    {
                        for which in 0..2 {
                            let rail = caller(
                                self.fillets.geom(current_geom)?.rail(which),
                                Solver::FilletGeomWithoutRail {
                                    fillet_geom: current_geom,
                                    side: which,
                                },
                            )?;
                            let vertex = if last {
                                self.end(rail)?
                            } else {
                                self.start(rail)?
                            };
                            let record = self.fillets.fillet_vertex(vertex)?;
                            if record.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse
                                || record.fillet_corner() != Some(corner)
                                || !record.is_processed()
                                || end_vertices.contains(&vertex)
                            {
                                continue;
                            }
                            self.fillets
                                .fillet_vertex_mut(vertex)?
                                .set_status(FilStatus::Unprocessed);
                            end_vertices.push(vertex);
                        }
                    }
                }
            }
            if keeps_round {
                ops.cross_sections(self, current_geom)?;
                ops.trim_rails(self, current_geom)?;
            } else if hits.iter().any(|h| h.tangent) || last {
                self.fillets
                    .geom_mut(current_geom)?
                    .set_fillet_surface(None);
                let start = self.start(caller(
                    self.fillets.geom(current_geom)?.rail(0),
                    Solver::FilletGeomWithoutRail {
                        fillet_geom: current_geom,
                        side: 0,
                    },
                )?)?;
                let point = self.fillets.vertex_point(start)?;
                let original_curve = &get(&rails, 0)?.curve;
                let solutions = original_curve.global_point_solve(
                    self.k,
                    &original_curve.natural_interval(),
                    SolverOperation::Minimize,
                    point,
                    EFF_ZERO_SQRT,
                    SolutionRequested::Single,
                    &GlobalPointSolveOptions {
                        handle: Some(CliffHandle::Curve(original_curve)),
                        ..GlobalPointSolveOptions::default()
                    },
                )?;
                let mut direction = None;
                if let Some(solution) = solutions.get(0) {
                    let t = solution.start.parameters.first().copied().ok_or_else(|| {
                        SolidError::blend_null_defect(
                            OP,
                            "a point solve's solution has no curve parameter: \
                             `global_point_solve` records the parameter of every solution",
                        )
                    })?;
                    if let Some(values) =
                        ignored(original_curve.evaluate(self.k, t, 1, true, true))?
                    {
                        direction = values.get(1).copied();
                    }
                }
                let mut runs_out = false;
                if let Some((which, ..)) = rode_over {
                    for (at_end, ends_there) in [(false, first), (true, last)] {
                        if !(ends_there && self.ride_out(current_geom, at_end, which)?) {
                            continue;
                        }
                        runs_out = true;
                        if !at_end {
                            // the two offsets touch at the point, and their crossing leaves it on
                            // either side of the edge at equal angles: the trace takes the side
                            // the ball's foot on the other face goes to
                            let foot = caller(
                                self.fillets.geom(current_geom)?.rail(1 - which),
                                Solver::FilletGeomWithoutRail {
                                    fillet_geom: current_geom,
                                    side: 1 - which,
                                },
                            )?;
                            direction = Some(
                                self.fillets.vertex_point(self.end(foot)?)?
                                    - self.fillets.vertex_point(self.start(foot)?)?,
                            );
                        }
                    }
                }
                let ends = self.end_sections(current_geom)?;
                // Not upstream (#42055): the trace keeps each contact line to the tolerance and
                // not the ball between them, whose centre `ride_carried` holds to it. Along a rim
                // to a point the two lines close up on each other and say ever less of the ball,
                // so that piece is traced finer
                let tolerance = self.solver.solver().approx_tol_3d;
                if runs_out {
                    self.solver.solver_mut().approx_tol_3d = tolerance * RUN_OUT_TRACE;
                }
                let traced = if ends.iter().all(Option::is_none) {
                    ops.recalc(self, current_geom, analytic, direction)
                } else {
                    ops.recalc_through(self, current_geom, analytic, direction, &ends)
                };
                self.solver.solver_mut().approx_tol_3d = tolerance;
                traced?;
                for &vertex in &end_vertices {
                    ops.end_vertex(self, vertex, current_geom)?;
                }
                for &support in &support_edges {
                    ops.support(
                        self,
                        support,
                        current_geom,
                        self.solver.solver().approx_tol_3d,
                        self.solver.solver().ang_tol_rad,
                    )?;
                }
                support_edges.clear();
                ops.trim_rails(self, current_geom)?;
                if geom_type == FilletGeomType::TangentRollover {
                    self.solver.solver_mut().set_offsets_data(&saved)?;
                    self.solver.solver_mut().rolled_edges = saved_rolled_edges;
                }
                // Not upstream (#16948): a piece that rides an edge is held by it as traced
                if let Some((which, side, rolled_off, beyond)) = rode_over {
                    if !self.ride_carried(current_geom, which, side, rolled_off, beyond)? {
                        return Err(ride_refused());
                    }
                    let rail = caller(
                        self.fillets.geom(current_geom)?.rail(which),
                        Solver::FilletGeomWithoutRail {
                            fillet_geom: current_geom,
                            side: which,
                        },
                    )?;
                    self.fillets.fillet_edge_mut(rail)?.rides_edge = true;
                }
            }
            if last {
                break;
            }
            for rail in &mut rails {
                rail.split_last_time = false;
            }
            if let Some(geom) = new_geom {
                current_geom = geom;
                for (which, rail) in rails.iter_mut().enumerate() {
                    rail.edge = caller(
                        self.fillets.geom(geom)?.rail(which),
                        Solver::FilletGeomWithoutRail {
                            fillet_geom: geom,
                            side: which,
                        },
                    )?;
                    rail.split_last_time = true;
                }
            } else {
                for (rail, new) in rails.iter_mut().zip(new_rails) {
                    if let Some(new) = new {
                        rail.edge = new;
                        rail.split_last_time = true;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

struct RailAdapter<'a, T>(&'a mut T);
impl<T: RecoveryOps> super::super::p1::rails::RailOps for RailAdapter<'_, T> {
    fn make_edge(
        &mut self,
        k: &Kernel,
        fb: &mut FilletBrep,
        start: VertexId,
        end: VertexId,
    ) -> Result<EdgeId> {
        self.0.make_edge(k, fb, start, end)
    }
    fn surface_intersection(
        &mut self,
        k: &Kernel,
        fb: &mut FilletBrep,
        request: SupportIntersection<'_>,
    ) -> Result<Option<Curve>> {
        self.0.surface_intersection(k, fb, request)
    }
}
