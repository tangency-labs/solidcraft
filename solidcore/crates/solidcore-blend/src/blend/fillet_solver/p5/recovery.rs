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

pub(in crate::blend::fillet_solver) mod planned;

pub(super) use super::super::p1::rails::SupportIntersection;
use super::{
    edge, eu, ignored, p2, Brep, CurveClassification, EdgeId, EdgeuseId, EntityRef, FilletBrep,
    FilletCornerId, FilletCornerType, FilletGeomId, FilletGeomType, Kernel, PointClassType, Result,
    RolloverOwnership, SolidError, SurfOfRevolution, OP,
};
use crate::blend::fillet_classification::FilletClassObject;
use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
use crate::blend::fillet_geom::p1::{
    CliffHandle, FilStatus, FilletEdgeType, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_geom::p1::{CornerLookup, FilletSolverId};
use crate::blend::fillet_geom::p3::SplitCorners;
use crate::blend::fillet_geom::p5::FilletEdgeContext;
use crate::blend::fillet_solver::p1::{FilletSolverOffsetsData, OffsetSurfaceSlot};
use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, CrossingInput, FilletSetUp, SolverFailure as Solver};
use crate::error::{Failure, SM_ERR_NULL_POINTER};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::intersect::surface_intersector::p1::TsectPnt;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT};
use crate::surface::surface::Surface;
use crate::topology::{FaceId, Vertex, VertexId};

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
    primary_owns_uv: bool,
    mate_curve: Option<Curve>,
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
        let (uv, owner) = eu::uv_trim_curve(self.fillets.brep(), primary)?;
        let uv_curve = caller(uv, Solver::RailWithoutUvCurve { rail })?.copy(self.k)?;
        let mate = caller(
            eu::mate(self.fillets.brep(), primary)?,
            Solver::RailEdgeUseMissing { rail },
        )?;
        // The solver can borrow the other use's trim. Recovery must
        // restore each slot as stored, including either empty slot.
        let mate_curve = eu::uv_trim_curve_pointer(self.fillets.brep(), mate)?.cloned();
        Ok(Rail {
            primary_owns_uv: owner == Some(primary),
            mate_curve,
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
    /// Whether rail `which` of `geom` ends, at its end (`last`) or its start, on a grid
    /// Join whose edges wait for the rollover.
    ///
    /// # Errors
    /// A missing rail or vertex; those of the lookups.
    fn awaits_grid_rollover_at(
        &self,
        geom: FilletGeomId,
        which: usize,
        last: bool,
    ) -> Result<bool> {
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
        Ok(self.fillets.fillet_vertex(vertex)?.awaits_grid_rollover)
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
        self.segments(id, adjusted, ops)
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
        // Set when a grid crossing at the start splits the round: the round's centre line
        // then (`None` where it has none), for the piece after the split, which keeps the
        // round's trace (below). The split's new geometry has no centre line.
        let mut grid_start: Option<Option<Curve>> = None;
        let mut processing_rollover = false;
        let mut corner_eu = None;
        let mut corner_vertex = None;
        let mut support_edges = Vec::new();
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
            let mut geom_type = FilletGeomType::Default;
            let mut hits = [SideHit::default(); 2];
            let mut adjacent = [None; 2];
            // a rail whose last interval meets no side edge: it ends on its face here
            let mut ends_on_face = false;
            // the piece's type and own offsets before this segment sets them up (below),
            // put back with the solver's (`saved`) where the segment is refused
            let mut set_up_before = None;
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
                let hit = ops.find_side(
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
                *get_mut(&mut hits, which)? = hit;
                let Some(side) = hit.edge else {
                    if rail.index == rail.count - 1 {
                        get_mut(&mut hits, which)?.edge = previous_side;
                        ends_on_face = true;
                    }
                    continue;
                };
                if cc.at(rail.index)?.mid.point_class() == PointClassType::Unknown {
                    if set_up_before.is_none() {
                        let geom = self.fillets.geom(current_geom)?;
                        set_up_before = Some((geom.fillet_geom_type(), geom.off_surfs.clone()));
                    }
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
                    if !hit.tangent || hit.trim {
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
            // A rail that ends on its face makes this the last segment, unless the
            // other rail meets a side edge before its own last interval: the walk
            // splits there first and reaches the end in a later segment.
            let interior_hit = rails
                .iter()
                .zip(&hits)
                .any(|(r, h)| h.edge.is_some() && r.index + 1 < r.count);
            last |= ends_on_face && !interior_hit;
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
                // An interior seam and the other rail's terminal station
                // cannot be the same event, even when their parameters agree
                // to the pairing tolerance. Advancing the terminal rail here
                // would end the walk before the split's last section is built.
                let [r0, r1] = &rails;
                let final0 = r0.index == r0.count - 1;
                let final1 = r1.index == r1.count - 1;
                let close = (p0 - p1).abs() < 1.0e-3;
                // Apart, the rail at the lower station advances (below). Where that rail is
                // on its last interval and the other is not, the other crosses a side edge
                // past this rail's end: the split there has its mate past this rail's end,
                // and advancing this rail ends the walk with the piece after the split never
                // built. Refused, with this segment's set-up put back.
                let (lower, end, station, lower_final, other_final) = if p0 < p1 {
                    (0, p0, p1, final0, final1)
                } else {
                    (1, p1, p0, final1, final0)
                };
                if !close && !last && lower_final && !other_final {
                    if let Some((kind, offsets)) = set_up_before {
                        let geom = self.fillets.geom_mut(current_geom)?;
                        geom.set_fillet_geom_type(kind);
                        geom.off_surfs = offsets;
                    }
                    self.solver.solver_mut().set_offsets_data(&saved)?;
                    return Err(SolidError::blend_solver(
                        OP,
                        Solver::RolloverPastOtherRailEnd {
                            side: lower,
                            station,
                            end,
                        },
                    ));
                }
                if close && final0 != final1 {
                    let i = usize::from(final0);
                    guess = *get(&params, i)?;
                    get_mut(&mut rails, i)?.index += 1;
                } else if close {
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
                        ops.rail_x_edge(self, vertex, current_geom, which, rail.edge, side, point)?;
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
                    if ops.tangent(self, side, guess)? {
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
            // The piece after a grid crossing at the start is still on the
            // original two offsets. Keep its exact trace and trim at the
            // split. Re-intersecting from the split loses a tangent far end
            // where the two offsets have the same normal. As for a piece that
            // keeps its round, its surface and centre line stay whole:
            // `TrimRailCurves` trims only the rails.
            // The first segment after the split to get here takes the marker,
            // last or not. One before the last met a side edge: it split the
            // piece again, cliffed it, or split its rails where one leaves its
            // face, for the next segment to cliff or roll over. The piece no
            // longer runs on the round's trace to the far end and is finished
            // as without a grid start: a marker kept to the last would put the
            // round back over a cliffed piece.
            let grid_centre = grid_start.take();
            if grid_centre.is_some()
                && last
                && geom_type == FilletGeomType::Default
                && !self.offset_changed(&saved, 0)?
                && !self.offset_changed(&saved, 1)?
            {
                let kept = self.fillets.geom_mut(current_geom)?;
                kept.set_fillet_surface(Some(original_surface.copy(self.k)?));
                kept.center_line_curve = grid_centre.flatten();
                for rail in &rails {
                    crate::blend::fillet_geom::p1::set_rail_curve(
                        self.fillets.brep_mut(),
                        rail.edge,
                        rail.curve.copy(self.k)?,
                    )?;
                    let prim = caller(
                        eu::primary_edgeuse(self.fillets.brep(), rail.edge)?,
                        Solver::RailEdgeUseMissing { rail: rail.edge },
                    )?;
                    let mate = caller(
                        eu::mate(self.fillets.brep(), prim)?,
                        Solver::RailEdgeUseMissing { rail: rail.edge },
                    )?;
                    self.fillets.set_edgeuse_uv_curve(
                        prim,
                        rail.primary_owns_uv
                            .then(|| rail.uv_curve.copy(self.k))
                            .transpose()?,
                        true,
                        true,
                    )?;
                    self.fillets
                        .set_edgeuse_uv_curve(mate, rail.mate_curve.clone(), true, true)?;
                }
                ops.cross_sections(self, current_geom)?;
                ops.trim_rails(self, current_geom)?;
                break;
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
                        let across = match *get(&adjacent, which)? {
                            Some(x) => self.side_edge_across_rolled_edge(vertex, x)?,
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
                        let grid = self.fillets.fillet_vertex(vertex)?.awaits_grid_rollover;
                        if let Some(mate) = self.fillets.fillet_vertex(vertex)?.mate(0) {
                            let record = self.fillets.fillet_vertex_mut(mate)?;
                            record.set_status(FilStatus::Unprocessed);
                            // Only a rail that changed support has an adjacent
                            // face. Its mate stays on its original face.
                            let changed = *get(&adjacent, 1 - which)?;
                            if !grid || changed.is_some() {
                                record.set_point_class(
                                    PointClassType::Face,
                                    changed.map(EntityRef::Face),
                                );
                            }
                        }
                        ops.corner_vertex(self, vertex, current_geom)?;
                        if grid && self.fillets.fillet_vertex(vertex)?.is_processed() {
                            self.fillets.fillet_vertex_mut(vertex)?.awaits_grid_rollover = false;
                            // the piece before the split, traced again below, still holds
                            // the round's centre line; copied only for a piece after it
                            if first && !last && grid_start.is_none() {
                                grid_start = Some(
                                    self.fillets
                                        .geom(current_geom)?
                                        .center_line_geometry()
                                        .map(|curve| curve.copy(self.k))
                                        .transpose()?,
                                );
                            }
                        }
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
                        // A grid Join at the other rail's end waits for this rollover
                        // too. Stopping here leaves its edges deferred past the
                        // adjusted pass, which then cannot build them.
                        if which == 0 && self.awaits_grid_rollover_at(current_geom, 1, last)? {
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
                let ends = self.end_sections(current_geom)?;
                if ends.iter().all(Option::is_none) {
                    ops.recalc(self, current_geom, analytic, direction)
                } else {
                    ops.recalc_through(self, current_geom, analytic, direction, &ends)
                }?;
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
