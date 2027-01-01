//! Local topology traversal, face solves and static B-rep/shape queries.
//!
//! Upstream: `source/SMLib/src/SmTopologySolver.cpp`, `source/SMLib/inc/SmTopologySolver.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`LocalSolver::new`] (shared in p1) | `SmTLSVertexEdge` / `SmTLSEdgeEdge` constructors |
//! | [`TopologySolver::local_solve_branch`] | `SmTopologySolver::LocalSolve` |
//! | `TopologySolver::query_segment`, `TopologySolver::segment_may_reach`, `TopologySolver::object_tolerance`, `segment_meets_box` (private) | not upstream (#26758): a straight query's segment cull |
//! | `LocalSolver::solve_vertex_face` | `SmTLSVertexFace::SolveIt` |
//! | `LocalSolver::solve_curve_vertex` | `SmTLSCurveVertex::SolveIt` |
//! | `LocalSolver::solve_edge_vertex` | `SmTLSEdgeVertex::SolveIt` |
//! | `LocalSolver::solve_curve_face` | `SmTLSCurveFace::SolveIt` |
//! | `LocalSolver::solve_edge_face` | `SmTLSEdgeFace::SolveIt` |
//! | `LocalSolver::solve_face_face` | `SmTLSFaceFace::SolveIt` |
//! | [`TopologySolver::brep_point_solve`] | `SmTopologySolver::BrepPointSolve` |
//! | [`TopologySolver::shape_point_solve`] | `SmTopologySolver::ShapePointSolve` |
//! | [`TopologySolver::brep_curve_solve`] | `SmTopologySolver::BrepCurveSolve` |
//! | [`TopologySolver::brep_curve_solve_counted`] | not upstream (#26758): the same, with its count of local solves |
//! | [`TopologySolver::shape_curve_solve`] | `SmTopologySolver::ShapeCurveSolve` |
//! | [`TopologySolver::shape_shape_solve`] | not upstream: selected shapes through the B-rep pair comparisons |
//! | [`TopologySolver::shape_shape_solve_counted`] | not upstream (#40486): the same, told the least distance there can be, with its count of local solves |
//! | [`TopologySolver::solve_two_tree_sets`] | `sm_SolveTwoTrees` |
//! | [`TopologySolver::brep_brep_solve`] | `SmTopologySolver::BrepBrepSolve` |
//!
//! Deviations:
//! - (#26758) A straight line's intersection with a B-rep or a shape also skips each
//!   object whose box its segment passes farther from than any answer's tolerance
//!   (`segment_may_reach`), not only those its one box misses: a long oblique ray's box
//!   spans the body and kept nearly every object for an exact solve. The answers are
//!   the same; only solves that could find none are skipped.
//! - (#26689) `LocalSolve` ends the solve at any error of a local solve. A preparation
//!   the objects have recorded ([`TopologyObjects::defers_preparation`]) does not end it:
//!   the traversal goes on to the other pairs, so the adapter learns every preparation
//!   of one attempt, makes them all and runs the solve again, discarding this attempt.
//! - Topology pointers are adapter handles. [`TopologyTrees`] borrows cache trees;
//!   the default B-rep cache lookup uses the adapter's `BrepCache`. Shape topology keys
//!   resolve to vertices, edge curves and face surfaces before tree traversal.
//! - The local solver is taken from its parent and restored even on error.
//!   The existing global solver and object-list walks supply traversal bounds;
//!   this unit adds no input-driven recursion.
//! - Static output arrays become returned [`SolutionArray`] values. On error the
//!   caller receives the error, not the partial output C++ may have accumulated.
//! - `SmTLSEdgeVertex::SolveIt` selects the vertex operand as a curve (upstream
//!   line 1032). Its invalid cast is a controlled `InvalidInput` here; the operand
//!   is not silently corrected. Native tests probe its class without that cast.
//! - Range endpoint refinement needs `SmSurface::GlobalPointSolve` in part 4.
//!   It must disable point testing on that SAME cache for BOTH endpoint solves.
//! - Signed B-rep/curve and shape/curve queries test only the start parameter and
//!   rewrite only start parameters, preserving upstream's `i < 1` behavior.
//! - A near-zero vertex/edge answer never ends a maximum query: the remaining
//!   edges and faces can contain a larger answer, regardless of retention tolerance.

use super::p1::TopologyObjects;
use super::p1::{self, best_answer_so_far, no_object, CurveRef};
use super::p1::{LocalSolver, LocalSolverKind, TopologySolver};
use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::Branch;
use crate::geom::global_solver::{
    GlobalSolve, OperationCategory, SolutionRequested, SolverOperation,
};
use crate::geom::object::{Shape, ShapeMember};
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::solution_array::{Solution, SolutionArray, SolutionType, SortKey};
use crate::geom::tol::{are_same, zone_tol3d};
use crate::geom::tree::{AuxDataType, Tree, TreeOwner};
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p4::ClassificationInit;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec2};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::face::p2 as qf2;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::Surface;
use crate::surface::trim_srf_cache::POINT_CLASS_UNKNOWN;
use crate::topology::face::p3::{IntersectObject, IntersectObjects, IntersectObjectsMut};

const OP_LOCAL: &str = "intersect::topology_solver::p2::TopologySolver::local_solve_branch";
const OP_VF: &str = "intersect::topology_solver::p2::LocalSolver::solve_vertex_face";
const OP_CV: &str = "intersect::topology_solver::p2::LocalSolver::solve_curve_vertex";

impl<'t, O: SolutionObject + 't> TopologySolver<'t, '_, O> {
    /// Solves the object pairs of the two branch nodes in their native list order
    /// (`LocalSolve`), asking for further subdivision when either has child one.
    ///
    /// # Errors
    /// Invalid branches or object lists, missing local solver, and local-solve errors.
    pub fn local_solve_branch(&mut self, k: &Kernel, branch: &Branch) -> Result<bool> {
        let tree1 = self.base.tree(0)?;
        let tree2 = self.base.tree(1)?;
        let (id1, node1) = self.base.branch_entry(branch, 0)?;
        let (id2, node2) = self.base.branch_entry(branch, 1)?;
        let first_objects = if node1.aux_type == AuxDataType::ObjectList {
            tree1.node_object_list(id1)?
        } else {
            Vec::new()
        };
        // (not upstream, #26758) a straight query is culled by its segment, not only by
        // its box: an oblique ray's one box spans the whole body and keeps every object
        let segment = self.query_segment(k);
        // a B-rep cache's tree holds each vertex, edge curve and face surface grown by
        // its own tolerance (`build_trees`, `sm_AddToSpatialTree`): its objects need no
        // tolerance lookup, which costs an owner search per object
        let boxes_hold_tolerance = tree2.owner() == Some(TreeOwner::BrepCache);
        let surface_boxes_exact = boxes_hold_tolerance && tree2.surface_boxes_exact();
        for list1 in first_objects {
            let object1 = tree1.list(list1)?;
            if !self.may_contain_answer(&object1.bbox, &node2.bbox)? {
                continue;
            }
            let second_objects = if node2.aux_type == AuxDataType::ObjectList {
                tree2.node_object_list(id2)?
            } else {
                Vec::new()
            };
            for list2 in second_objects {
                let object2 = tree2.list(list2)?;
                if !self.may_contain_answer(&object1.bbox, &object2.bbox)? {
                    continue;
                }
                if let Some(segment) = &segment {
                    if !self.segment_may_reach(
                        segment,
                        object2.object,
                        &object2.bbox,
                        boxes_hold_tolerance,
                        surface_boxes_exact,
                    ) {
                        continue;
                    }
                }
                // `solve_trees` puts the local solver in place; a caller running the
                // traversal itself has not
                let mut local = self
                    .local_solver
                    .take()
                    .ok_or_else(|| SolidError::intersect(OP_LOCAL, IntersectFailure::NotSetUp))?;
                self.local_solves = self.local_solves.saturating_add(1);
                let result = local.solve_it(k, self, object1.object, object2.object);
                self.local_solver = Some(local);
                match result {
                    // (not upstream, #26689) the adapter makes the preparation and runs
                    // the solve again, which discards this attempt's answers
                    // (`TopologyObjects::defers_preparation`)
                    Err(e) if !self.objects.defers_preparation(&e) => return Err(e),
                    Ok(()) | Err(_) => {}
                }
            }
        }
        Ok(node1.child1.is_some() || node2.child1.is_some())
    }
}

/// (not upstream, #26758) A straight query of an intersection solve: the segment
/// between the line's ends over the solved interval, and the slack its answers may
/// have beyond `tolerance_3d` and the solved object's own tolerance.
struct QuerySegment {
    ends: [Point3; 2],
    /// The query curve's zone tolerance (its edge's, face's or the default zone the
    /// curve/face solve classifies with), plus the kernel's default zone tolerance (what
    /// a curve/vertex solve's zone may add), plus twice the rounding enclosure of the
    /// computed ends ([`crate::curve::line::Line::segment_over`]).
    slack: f64,
}

impl<O: SolutionObject> TopologySolver<'_, '_, O> {
    /// (not upstream, #26758) The query of an intersection of a straight line with a
    /// B-rep or a shape ([`TopologySolver::brep_curve_solve`],
    /// [`TopologySolver::shape_curve_solve`], the boolean's edge/B-rep solves) as a
    /// segment. `None` for any other solve, or when a value is not at hand: the boxes
    /// alone cull those.
    fn query_segment(&self, k: &Kernel) -> Option<QuerySegment> {
        #[cfg(test)]
        if tests::SEGMENT_CULL_OFF.with(std::cell::Cell::get) {
            return None;
        }
        if self.base.operation != SolverOperation::Intersect {
            return None;
        }
        let local = self.local_solver.as_ref()?;
        let curve_query = matches!(
            local.kind,
            LocalSolverKind::CurveVertex | LocalSolverKind::CurveEdge | LocalSolverKind::CurveFace
        );
        if local.swap_order || !curve_query {
            return None;
        }
        let curve = local.curve?;
        let crate::curve::curve::CurveKind::Line(line) = curve.curve.kind() else {
            return None;
        };
        // a curve/vertex solve of an edge's curve runs over the edge's interval
        // (`solve_curve_vertex`): the segment spans both
        let (mut from, mut to) = (local.interval.min(), local.interval.max());
        if let Some(edge) = local.curve_edge {
            let edge_interval = self.objects.edge_interval(edge).ok()?;
            from = from.min(edge_interval.min());
            to = to.max(edge_interval.max());
        }
        // the computed ends, each with an enclosure of its rounding: the exact line over
        // the interval is within the larger of them of the computed segment, and the
        // solver's own evaluation of a point between the ends is within it of the exact
        // line, so an answer may stand twice that farther from the computed segment
        let [(start, start_error), (end, end_error)] =
            line.segment_over(&Extent1d::from_min_max(from, to))?;
        let rounding = 2.0 * start_error.max(end_error);
        // the tolerance `solve_curve_face` classifies the answer's face point with
        let query_tol = if let Some(edge) = local.curve_edge {
            self.objects.edge_tolerance(edge).ok()?
        } else if let Some(face) = local.curve_face {
            self.objects.face_tolerance(face).ok()?
        } else {
            p1::curve_zone_tol_3d(k, self.objects, Some(curve.handle)).ok()?
        };
        let default_zone =
            crate::geom::tol::zone_tol_3d(k, crate::geom::tol::SmallTopoType::NormalSize);
        Some(QuerySegment {
            ends: [start, end],
            slack: sum_of_tolerances(&[query_tol, default_zone, rounding])?,
        })
    }

    /// (not upstream, #26758) Whether the local solve of `object` (a vertex, a curve or a
    /// surface of the B-rep's trees, by the local solver's kind) may find an answer on
    /// `segment`: false only when the segment stays farther from the object's tree box
    /// `bbox` than any answer can be. An answer is within `tolerance_3d` plus the
    /// object's tolerance of the object (a curve/face solve's `tol`), and its face point
    /// may stand outside the face by the query's classification tolerance; a curve/vertex
    /// solve's zone adds at most the default zone. The box holds the object (the box
    /// cull relies on that too), so the answer lies within the sum of these of the box.
    /// An object whose tolerance is not at hand is kept.
    ///
    /// When `boxes_hold_tolerance` (a B-rep cache's tree) and the object is a B-rep
    /// vertex, edge curve or face surface, its box already holds the object grown by its
    /// own tolerance, so that term is in the box and is not looked up: the lookup's
    /// owner search per object cost more than the solves the cull saves (#26758).
    /// Every other tree or kind (a shape's trees, a polyhedral face) adds the looked-up
    /// tolerance as before.
    ///
    /// A surface is culled only when its box holds what its solve evaluates: not when it
    /// keeps a procedural definition or a fitted net (a blend's or a sweep's), whose
    /// evaluation may leave the box of its net. In a B-rep cache's tree that is
    /// `surface_boxes_exact`, set once for the whole B-rep when its trees are built.
    fn segment_may_reach(
        &self,
        segment: &QuerySegment,
        object: Option<O>,
        bbox: &Extent3d,
        boxes_hold_tolerance: bool,
        surface_boxes_exact: bool,
    ) -> bool {
        let Some(object) = object else {
            return true;
        };
        let Some(local) = self.local_solver.as_ref() else {
            return true;
        };
        // only a face whose box is known to hold it is skipped ([`face_box_holds_surface`]);
        // any other is kept for its exact solve. A B-rep cache's tree records whether all
        // its faces are such (one flag, set when it is built); another tree's surface is
        // read itself
        if object.kind() == ObjectKind::Surface {
            let exact = if boxes_hold_tolerance {
                surface_boxes_exact
            } else {
                self.objects
                    .surface(object)
                    .is_ok_and(face_box_holds_surface)
            };
            if !exact {
                return true;
            }
        }
        let in_box = boxes_hold_tolerance
            && matches!(
                (local.kind, object.kind()),
                (LocalSolverKind::CurveVertex, ObjectKind::Vertex)
                    | (LocalSolverKind::CurveEdge, ObjectKind::Curve)
                    | (LocalSolverKind::CurveFace, ObjectKind::Surface)
            );
        let object_tol = if in_box {
            Some(0.0)
        } else {
            self.object_tolerance(local.kind, object)
        };
        let Some(object_tol) = object_tol else {
            return true;
        };
        let Some(reach) = sum_of_tolerances(&[self.base.tolerance_3d, object_tol, segment.slack])
        else {
            return true;
        };
        segment_meets_box(segment.ends, bbox, reach)
    }

    /// (not upstream, #26758) The own tolerance of a solved vertex, edge curve or face
    /// surface, by the local solver's kind; `None` when it is not at hand.
    fn object_tolerance(&self, kind: LocalSolverKind, object: O) -> Option<f64> {
        #[cfg(test)]
        tests::TOLERANCE_LOOKUPS.with(|c| c.set(c.get().saturating_add(1)));
        match kind {
            LocalSolverKind::CurveVertex => self.objects.vertex_tolerance(object).ok(),
            LocalSolverKind::CurveEdge => match self.objects.curve_edge(object) {
                Ok(Some(edge)) => self.objects.edge_tolerance(edge).ok(),
                Ok(None) => Some(0.0),
                Err(_) => None,
            },
            LocalSolverKind::CurveFace => match self.objects.surface_face(object) {
                Ok(Some(face)) => self.objects.face_tolerance(face).ok(),
                _ => None,
            },
            _ => None,
        }
    }
}

/// (not upstream, #26758) The sum of the tolerances an answer of the segment cull may
/// have, a negative one counted as zero; `None` when one is NaN or infinite, so the
/// caller keeps the object for its exact solve rather than cull on a value it cannot
/// trust.
fn sum_of_tolerances(tolerances: &[f64]) -> Option<f64> {
    if tolerances.iter().any(|t| !t.is_finite()) {
        return None;
    }
    let sum = tolerances.iter().map(|t| t.max(0.0)).sum::<f64>();
    sum.is_finite().then_some(sum)
}

/// (not upstream, #26758) Whether the segment `segment` may come within `tol` of `bbox`;
/// false only when it provably cannot. The box, grown by `tol` along each axis (a box
/// holding every point within `tol` of it) and by a margin far above this test's
/// rounding, is clipped against the segment one axis at a time (the slab test). A box that holds its object (the cache's boxes hold their vertex, edge or face
/// grown by its tolerance, which the box cull already relies on) is then met by every
/// segment that comes within `tol` of the object. An empty box or a non-finite value
/// answers true, leaving the decision to the box cull.
/// (not upstream, #26758) Whether a face on `surface` lies inside the box the B-rep gives it,
/// so the segment cull may skip the face when the query segment misses that box. A face box
/// is made from the face's edges and vertices when the surface is linear in one direction
/// (`query::face::p1::loose_face_box`): that holds the face only where the lines of that
/// direction are straight across the face, ending on its edges, as on a plane (a planar face
/// lies in the hull of its edges) or a cylinder or cone. A spline linear in a direction of
/// several spans bends at an inner knot that is no edge, and may leave that box (a review case
/// on #26759); a surface of revolution or extrusion may be such a spline; a sphere's or a
/// torus's box is that of the surface itself. A surface that keeps a procedural definition or
/// a fitted net may be evaluated off the net its box holds. So only planes, cones (cylinders),
/// spheres and tori with neither are skipped; every other face is kept.
pub fn face_box_holds_surface(surface: &Surface) -> bool {
    use crate::surface::surface::SurfaceKind;
    matches!(
        surface.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    ) && surface.procedural_definition().is_none()
        && !surface.net_is_fitted()
}

pub(crate) fn segment_meets_box(segment: [Point3; 2], bbox: &Extent3d, tol: f64) -> bool {
    let [start, end] = segment;
    let (lo, hi) = (bbox.min(), bbox.max());
    let values = [
        start.x, start.y, start.z, end.x, end.y, end.z, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, tol,
    ];
    if values.iter().any(|v| !v.is_finite()) || lo.x > hi.x || lo.y > hi.y || lo.z > hi.z {
        return true;
    }
    let scale = values.iter().fold(1.0_f64, |m, v| m.max(v.abs()));
    let margin = tol.max(0.0) + 64.0 * f64::EPSILON * scale;
    let (mut enter, mut leave) = (0.0_f64, 1.0_f64);
    for (from, to, low, high) in [
        (start.x, end.x, lo.x, hi.x),
        (start.y, end.y, lo.y, hi.y),
        (start.z, end.z, lo.z, hi.z),
    ] {
        let (low, high) = (low - margin, high + margin);
        let step = to - from;
        if step == 0.0 {
            if from < low || from > high {
                return false;
            }
            continue;
        }
        let (a, b) = ((low - from) / step, (high - from) / step);
        // finite ends far apart (near the double range) can overflow the step or the
        // parameters: what cannot be told is kept, as for input that is not finite
        if !step.is_finite() || !a.is_finite() || !b.is_finite() {
            return true;
        }
        enter = enter.max(a.min(b));
        leave = leave.min(a.max(b));
        // the parameters' rounding is far below the margin's share of the segment
        if enter > leave + 1e-12 {
            return false;
        }
    }
    true
}

impl<'a, O: SolutionObject> LocalSolver<'a, O> {
    pub(super) fn solve_vertex_face(
        &mut self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, 'a, O>,
        object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let vertex =
            if self.swap_order { object2 } else { object1 }.ok_or_else(|| no_object(OP_VF))?;
        self.point_vertex = Some(vertex);
        self.point = ts.objects.vertex_point(vertex)?;
        self.solve_point_face(k, ts, object1, object2)
    }

    pub(super) fn solve_curve_vertex(
        &mut self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, 'a, O>,
        _object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let mut point_curve = Self::new(LocalSolverKind::PointCurve, !self.swap_order, self.shape);
        if let Some(edge) = self.curve_edge {
            point_curve.curve_owner = Some(edge);
            point_curve.interval = ts.objects.edge_interval(edge)?;
        } else {
            point_curve.interval = self.interval;
        }
        let vertex = object2.ok_or_else(|| no_object(OP_CV))?;
        point_curve.point_vertex = Some(vertex);
        point_curve.point = ts.objects.vertex_point(vertex)?;
        let curve = self.curve.ok_or_else(|| self.no_curve(ts.objects, OP_CV))?;
        point_curve.point_curve(k, ts, curve.curve, Some(curve.handle))
    }

    /// The error for a curve/vertex or curve/face solve with no curve: an edge solve
    /// set the curve from its edge's curve, and the caller's edge has none; otherwise
    /// the caller did not set the curve (`set_curve`) before solving. An error from the
    /// adapter's `edge_curve` is read as the latter: this site's status is upstream's
    /// `SM_ERR_NULL_POINTER` either way, and the adapter's error is not what failed here.
    fn no_curve(&self, objects: &dyn TopologyObjects<O>, operation: &'static str) -> SolidError {
        let edge_without_curve = self
            .curve_edge
            .is_some_and(|edge| matches!(objects.edge_curve(edge), Ok(None)));
        let cause = if edge_without_curve {
            IntersectFailure::EdgeWithoutCurve
        } else {
            IntersectFailure::NotSetUp
        };
        SolidError::intersect(operation, cause)
    }
}

/// The error for a silhouette with no UV curve at its index: `face_silhouettes` returns
/// copies of the trimmed 3D and UV silhouettes the kernel itself built, one UV curve per
/// 3D curve.
fn no_silhouette_uv(operation: &'static str) -> SolidError {
    SolidError::intersect(
        operation,
        IntersectFailure::Defect {
            why: "the face's trimmed silhouettes have fewer UV curves than 3D curves, though \
                  the trimming gives each 3D piece its UV piece",
        },
    )
}

const OP_EV: &str = "intersect::topology_solver::p2::LocalSolver::solve_edge_vertex";
const OP_CF: &str = "intersect::topology_solver::p2::LocalSolver::solve_curve_face";
const OP_EF: &str = "intersect::topology_solver::p2::LocalSolver::solve_edge_face";
const OP_FF: &str = "intersect::topology_solver::p2::LocalSolver::solve_face_face";

/// Moves the curve parameter of a curve/face solution behind the surface's two:
/// `[t, u, v]` becomes `[u, v, t]` (a solution holds `MAX_PARAMS` parameters, more than
/// three, so the pattern always matches).
fn swap_curve_surface_parameters<O>(solution: &mut Solution<O>) {
    let [a, b, c, ..] = &mut solution.start.parameters;
    (*a, *b, *c) = (*b, *c, *a);
    if solution.solution_type == SolutionType::RangeOfValues {
        let [a, b, c, ..] = &mut solution.end.parameters;
        (*a, *b, *c) = (*b, *c, *a);
    }
}

fn name_curve_face<O: Copy + PartialEq>(
    solution: &mut Solution<O>,
    objects: [Option<O>; 2],
    surface: O,
    face: O,
) {
    solution.objects[0] = if objects[0] == Some(surface) {
        Some(face)
    } else {
        objects[0]
    };
    solution.objects[1] = if objects[1] == Some(surface) {
        Some(face)
    } else {
        objects[1]
    };
    solution.num_objects = 2;
    solution.num_variables = 3;
}

/// `SmCurveClassification sCurveClass(m_pCurve, interval, NULL, tol, 10, sCIData)` followed
/// by `pFace->CurveOnClassify(TRUE, sCurveClass)` (the remaining arguments default): the
/// intervals and their interior point classes.
///
/// The face is the B-rep face the adapter names. An adapter over a live B-rep lends it
/// ([`TopologyObjects::with_face_entity_mut`]) and the classification runs on it in place
/// ([`qf2::curve_on_classify_mut`]), keeping the UV trim curves it makes as upstream's
/// does; otherwise it runs on [`TopologyObjects::face_entity`]'s B-rep through
/// [`qf2::curve_on_classify`] (on a private copy). Either way the solver's curve is the
/// classified curve ([`IntersectObject::Curve`] over a one-curve slice), with the face's
/// topology as handles of the B-rep.
fn classified_curve_intervals<O: Copy>(
    kernel: &Kernel,
    objects: &dyn TopologyObjects<O>,
    curve: &Curve,
    interval: &Extent1d,
    face: O,
    tol: f64,
) -> Result<Vec<(Extent1d, i32)>> {
    let init = ClassificationInit {
        curve: Some(IntersectObject::Curve(0)),
        interval: *interval,
        uv_curve: None,
        // the double converts to the SmZoneTol3d parameter
        src_zone_tol_3d: zone_tol3d(kernel, tol),
        opt_data_size: 10,
        is_curve_owned: false,
        is_curve_current: true,
        surface1: None,
        surface2: None,
        uv_curve2: None,
        ti: None,
    };
    let mut classification = CurveClassification::with_curve(kernel, &init)?;
    let lent = objects.with_face_entity_mut(face, &mut |b, f| {
        let mut classify_objects = IntersectObjectsMut::of_curves(b, core::slice::from_ref(curve));
        qf2::curve_on_classify_mut(
            kernel,
            f,
            &mut classify_objects,
            true,
            &mut classification,
            false,
            false,
            true,
        )
        .map(|_| ())
    });
    if let Some(classified) = lent {
        classified?;
    } else {
        let Some((b, f)) = objects.face_entity(face) else {
            // DISPATCH GAP: SmFace::CurveOnClassify is ported (`query::face::p2`), but this
            // adapter cannot resolve the face handle to its `Brep` and `FaceId`
            // (`TopologyObjects::with_face_entity_mut`, `TopologyObjects::face_entity`).
            return Err(SolidError::unported(
                "SmFace::CurveOnClassify",
                "query.face_p2",
            ));
        };
        let classify_objects = IntersectObjects {
            b,
            other: b,
            side: false,
            curves_3d: core::slice::from_ref(curve),
            uv1: &[],
            uv2: &[],
        };
        qf2::curve_on_classify(
            kernel,
            b,
            f,
            &classify_objects,
            true,
            &mut classification,
            false,
            false,
            true,
        )?;
    }
    Ok(classification
        .intervals()
        .iter()
        .map(|i| (i.interval, i.mid.point_class().code()))
        .collect())
}

/// The start ends of `pSurface->GlobalPointSolve(domain, SM_SO_INTERSECT, point, tol,
/// NULL, SM_SR_ALL, ..)` with the surface cache's point test switched off.
fn point_test_off_starts(
    kernel: &Kernel,
    surface: &Surface,
    face_domain: &Extent2d,
    point: Point3,
    tol: f64,
) -> Result<Vec<crate::geom::solution_array::SolutionEnd>> {
    let solutions = surface.global_point_solve_point_test_off::<NoObject>(
        kernel,
        Some(NoObject),
        face_domain,
        SolverOperation::Intersect,
        point,
        tol,
        None,
        SolutionRequested::All,
    )?;
    Ok(solutions.as_slice().iter().map(|s| s.start).collect())
}

fn untrimmed_range_endpoints<O>(
    kernel: &Kernel,
    surface: &Surface,
    _surface_handle: O,
    face_domain: &Extent2d,
    start: Point3,
    end: Point3,
    tol: f64,
) -> Result<Option<(Vec2, Vec2)>> {
    // Upstream switches the surface cache's point test off around both solves
    // (`SmTemporaryChangeValue` on `m_bPointTestEnabled`), so every point solution is
    // kept without classifying it against the face's trim boundaries.
    let first = point_test_off_starts(kernel, surface, face_domain, start, tol)?;
    let Some(s) = first.first() else {
        return Ok(None); // error - something is wrong here - quit
    };
    let uv_start = Vec2::new(s.param(0)?, s.param(1)?);
    let second = point_test_off_starts(kernel, surface, face_domain, end, tol)?;
    let Some(e) = second.first() else {
        return Ok(None);
    };
    Ok(Some((uv_start, Vec2::new(e.param(0)?, e.param(1)?))))
}

impl<'a, O: SolutionObject> LocalSolver<'a, O> {
    pub(super) fn solve_edge_vertex(
        &mut self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, 'a, O>,
        object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let vertex =
            if self.swap_order { object1 } else { object2 }.ok_or_else(|| no_object(OP_EV))?;
        // Upstream selects this SAME object as pCurve (SmTopologySolver.cpp:1032):
        // for a real vertex that cast is invalid. Validate the selected object class
        // instead of reinterpreting memory or silently correcting the operand.
        let curve_object = vertex;
        if curve_object.kind() != ObjectKind::Curve {
            return Err(SolidError::invalid_input(
                OP_EV,
                "upstream selects a vertex as a curve",
            ));
        }
        let _ = ts.objects.curve(curve_object)?;
        let edge = ts.objects.curve_edge(curve_object)?;
        if self.in_shape(ts.objects, edge) {
            let edge = edge.ok_or(SolidError::invalid_input(
                OP_EV,
                "upstream selects a vertex as a curve",
            ))?;
            self.curve_edge = Some(edge);
            self.interval = ts.objects.edge_interval(edge)?;
            self.curve = match ts.objects.edge_curve(edge)? {
                Some(handle) => Some(CurveRef {
                    curve: ts.objects.curve(handle)?,
                    handle,
                }),
                None => None,
            };
            self.solve_curve_vertex(k, ts, Some(vertex), Some(vertex))?;
        }
        Ok(())
    }

    pub(super) fn solve_edge_face(
        &mut self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, 'a, O>,
        object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let curve =
            if self.swap_order { object2 } else { object1 }.ok_or_else(|| no_object(OP_EF))?;
        let edge = ts.objects.curve_edge(curve)?;
        if self.in_shape(ts.objects, edge) {
            let edge = edge.ok_or(SolidError::invalid_input(OP_EF, "curve without an edge"))?;
            self.curve_edge = Some(edge);
            self.interval = ts.objects.edge_interval(edge)?;
            self.curve = match ts.objects.edge_curve(edge)? {
                Some(handle) => Some(CurveRef {
                    curve: ts.objects.curve(handle)?,
                    handle,
                }),
                None => None,
            };
            self.solve_curve_face(k, ts, object1, object2)?;
        }
        Ok(())
    }

    pub(super) fn solve_curve_face(
        &self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, '_, O>,
        object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let surface_handle =
            if self.swap_order { object1 } else { object2 }.ok_or_else(|| no_object(OP_CF))?;
        let owner = self
            .curve_edge
            .or(self.curve_face)
            .or_else(|| self.curve.map(|c| c.handle));
        let named = if self.swap_order {
            [Some(surface_handle), owner]
        } else {
            [owner, Some(surface_handle)]
        };
        let face = ts.objects.surface_face(surface_handle)?;
        if !self.in_shape(ts.objects, face) {
            return Ok(());
        }
        let face = face.ok_or(SolidError::invalid_input(OP_CF, "surface without a face"))?;
        let curve = self.curve.ok_or_else(|| self.no_curve(ts.objects, OP_CF))?;
        if ts.base.projected_operation {
            let (curves, uv_curves) = p1::face_silhouettes(
                ts.kernel,
                ts.objects,
                face,
                &ts.base.opt_vectors,
                ts.base.tolerance_3d,
            )?;
            for (i, other) in curves.iter().enumerate() {
                let mut local =
                    LocalSolver::new(LocalSolverKind::CurveCurve, self.swap_order, self.shape);
                local.curve = Some(curve);
                local.curve_edge = self.curve_edge;
                local.curve_face = self.curve_face;
                local.interval = self.interval;
                local.surface_curve = self.surface_curve;
                // The face owner replaces this temporary curve in every result;
                // its placeholder handle is never used as a curve lookup.
                local.curve2 = Some(CurveRef {
                    curve: other,
                    handle: face,
                });
                local.curve_edge2 = None;
                local.interval2 = other.natural_interval();
                local.curve_face2 = Some(face);
                local.surface_curve2 =
                    Some(uv_curves.get(i).ok_or_else(|| no_silhouette_uv(OP_CF))?);
                // (the silhouette curve exists only for this solve)
                local.temporary_curves = true;
                local.solve_curve_curve(k, ts)?;
            }
            return Ok(());
        }
        let best = best_answer_so_far(&ts.base);
        let face_surface_handle = ts.objects.face_surface(face)?;
        let surface = ts.objects.surface(face_surface_handle)?;
        let domain = ts.objects.face_uv_domain(face)?;
        let tol = ts.base.tolerance_3d + ts.objects.face_tolerance(face)?;
        // the surface reaches its face's cache through the caller's context
        // (`smsurf_GetSurfaceCache`), when it provides one
        let mut context = ts.objects.surface_solve_context();
        let solutions = if ts.base.operation == SolverOperation::Intersect {
            // surface->GlobalCurveIntersect(domain, curve, interval, tol, solutions)
            // (SER): the solutions name the curve and the surface
            if let Some(context) = context.as_deref_mut() {
                surface.global_curve_intersect_with_context(
                    ts.kernel,
                    [Some(curve.handle), Some(surface_handle)],
                    None,
                    context,
                    &domain,
                    curve.curve,
                    &self.interval,
                    tol,
                )?
            } else {
                surface.global_curve_intersect(
                    ts.kernel,
                    [curve.handle, surface_handle],
                    &domain,
                    curve.curve,
                    &self.interval,
                    tol,
                )?
            }
        } else {
            let mut vectors = ts.base.opt_vectors.clone();
            if ts.base.operation == SolverOperation::Signed3dDirectedMinimize && self.swap_order {
                let vector = vectors
                    .first_mut()
                    .ok_or(SolidError::invalid_input(OP_CF, "missing direction vector"))?;
                *vector = -*vector;
                vectors.truncate(1);
            }
            if let Some(context) = context.as_deref_mut() {
                surface.global_curve_solve_with_context(
                    ts.kernel,
                    &domain,
                    curve.curve,
                    &self.interval,
                    ts.base.operation,
                    tol,
                    best,
                    &vectors,
                    SolutionRequested::All,
                    [Some(curve.handle), Some(face_surface_handle)],
                    context,
                )?
            } else {
                surface.global_curve_solve(
                    ts.kernel,
                    &domain,
                    curve.curve,
                    &self.interval,
                    ts.base.operation,
                    tol,
                    best,
                    &vectors,
                    SolutionRequested::All,
                    [Some(curve.handle), Some(face_surface_handle)],
                )?
            }
        };
        for found in solutions.as_slice() {
            let mut solution = *found;
            if ts.base.operation == SolverOperation::Intersect {
                if solution.solution_type == SolutionType::RangeOfValues
                    && !are_same(solution.start.param(0)?, solution.end.param(0)?)
                {
                    let interval =
                        Extent1d::from_min_max(solution.start.param(0)?, solution.end.param(0)?);
                    let intervals = classified_curve_intervals(
                        ts.kernel,
                        ts.objects,
                        curve.curve,
                        &interval,
                        face,
                        ts.base.tolerance_3d,
                    )?;
                    for (interval, class) in intervals {
                        // Keep only SM_PC_FACE / SM_PC_EDGE intervals.
                        if class != crate::surface::trim_srf_cache::POINT_CLASS_FACE
                            && class != crate::surface::trim_srf_cache::POINT_CLASS_EDGE
                        {
                            continue;
                        }
                        solution.start.parameters[0] = interval.min();
                        solution.end.parameters[0] = interval.max();
                        let start = curve.curve.evaluate_point(k, interval.min())?;
                        let end = curve.curve.evaluate_point(k, interval.max())?;
                        if let Some((uv_start, uv_end)) = untrimmed_range_endpoints(
                            ts.kernel,
                            ts.objects.surface(surface_handle)?,
                            surface_handle,
                            &domain,
                            start,
                            end,
                            2.0 * tol,
                        )? {
                            solution.start.parameters[1] = uv_start.x;
                            solution.start.parameters[2] = uv_start.y;
                            solution.end.parameters[1] = uv_end.x;
                            solution.end.parameters[2] = uv_end.y;
                        } else {
                            continue;
                        }
                        name_curve_face(&mut solution, named, surface_handle, face);
                        if self.swap_order {
                            swap_curve_surface_parameters(&mut solution);
                        }
                        ts.add_sorted_solution(&solution, SortKey::BySolutionValue, false)?;
                    }
                    continue;
                }
                let src_tol = if let Some(edge) = self.curve_edge {
                    ts.objects.edge_tolerance(edge)?
                } else if let Some(face) = self.curve_face {
                    ts.objects.face_tolerance(face)?
                } else {
                    p1::curve_zone_tol_3d(ts.kernel, ts.objects, self.curve.map(|c| c.handle))?
                };
                let uv = Vec2::new(solution.start.param(1)?, solution.start.param(2)?);
                if p1::face_point_classify(ts.kernel, ts.objects, face, uv, src_tol, false, false)?
                    == POINT_CLASS_UNKNOWN
                {
                    continue;
                }
            }
            name_curve_face(&mut solution, named, surface_handle, face);
            if self.swap_order {
                swap_curve_surface_parameters(&mut solution);
            }
            ts.add_sorted_solution(&solution, SortKey::BySolutionValue, true)?;
        }
        Ok(())
    }

    pub(super) fn solve_face_face(
        &self,
        k: &Kernel,
        ts: &mut TopologySolver<'_, '_, O>,
        object1: Option<O>,
        object2: Option<O>,
    ) -> Result<()> {
        let surface1 = object1.ok_or_else(|| no_object(OP_FF))?;
        let surface2 = object2.ok_or_else(|| no_object(OP_FF))?;
        let face1 = ts.objects.surface_face(surface1)?;
        let face2 = ts.objects.surface_face(surface2)?;
        if !self.in_shape(ts.objects, face1) || !self.in_shape(ts.objects, face2) {
            return Ok(());
        }
        let face1 = face1.ok_or(SolidError::invalid_input(
            OP_FF,
            "first surface without a face",
        ))?;
        let face2 = face2.ok_or(SolidError::invalid_input(
            OP_FF,
            "second surface without a face",
        ))?;
        let best = best_answer_so_far(&ts.base);
        if ts.base.projected_operation {
            let (curves, uv_curves) = p1::face_silhouettes(
                ts.kernel,
                ts.objects,
                face1,
                &ts.base.opt_vectors,
                ts.base.tolerance_3d,
            )?;
            for (i, curve) in curves.iter().enumerate() {
                let mut local =
                    LocalSolver::new(LocalSolverKind::CurveFace, self.swap_order, self.shape);
                local.curve = Some(CurveRef {
                    curve,
                    handle: face1,
                });
                local.curve_face = Some(face1);
                local.curve_edge = None;
                local.interval = curve.natural_interval();
                local.surface_curve =
                    Some(uv_curves.get(i).ok_or_else(|| no_silhouette_uv(OP_FF))?);
                local.solve_curve_face(k, ts, Some(surface2), Some(surface2))?;
            }
        } else {
            let a = ts.objects.surface(surface1)?;
            let b = ts.objects.surface(surface2)?;
            // the surfaces reach their faces' caches through the caller's context
            // (`smsurf_GetSurfaceCache`), when it provides one
            let mut context = ts.objects.surface_solve_context();
            let solutions = if let Some(context) = context.as_deref_mut() {
                a.global_surface_solve_with_context(
                    ts.kernel,
                    &ts.objects.face_uv_domain(face1)?,
                    b,
                    &ts.objects.face_uv_domain(face2)?,
                    ts.base.operation,
                    ts.base.tolerance_3d,
                    best,
                    &ts.base.opt_vectors,
                    ts.base.solution_requested,
                    [Some(surface1), Some(surface2)],
                    context,
                )?
            } else {
                a.global_surface_solve(
                    ts.kernel,
                    &ts.objects.face_uv_domain(face1)?,
                    b,
                    &ts.objects.face_uv_domain(face2)?,
                    ts.base.operation,
                    ts.base.tolerance_3d,
                    best,
                    &ts.base.opt_vectors,
                    ts.base.solution_requested,
                    [Some(surface1), Some(surface2)],
                )?
            };
            for found in solutions.as_slice() {
                let mut solution = *found;
                solution.objects[0] = Some(face1);
                solution.objects[1] = Some(face2);
                solution.num_objects = 2;
                solution.num_variables = 4;
                ts.add_sorted_solution(&solution, SortKey::BySolutionValue, true)?;
            }
        }
        Ok(())
    }
}

/// The three B-rep cache trees, with object handles resolved by the adapter.
/// These are the `GetVertexTree`, `GetCurveTree`, and `GetSurfaceTree` views.
#[derive(Debug, Clone, Copy)]
pub struct TopologyTrees<'t, O> {
    /// Vertices.
    pub vertices: &'t Tree<O>,
    /// Edge curves.
    pub curves: &'t Tree<O>,
    /// Face surfaces.
    pub surfaces: &'t Tree<O>,
}

/// Options shared by the static topology-solver entry points.
#[derive(Debug, Clone, Copy)]
pub struct TopologySolveOptions<'v> {
    /// Operation to solve.
    pub operation: SolverOperation,
    /// Which solutions to keep.
    pub requested: SolutionRequested,
    /// Geometric tolerance.
    pub tolerance_3d: f64,
    /// Initial squared best answer (including the signed convention).
    pub best_answer_so_far_sq: f64,
    /// Optional operation vectors, empty for the upstream null pointer.
    pub opt_vectors: &'v [crate::math::Vec3],
}

struct ShapeTreeViews<O> {
    vertices: Tree<O>,
    curves: Tree<O>,
    surfaces: Tree<O>,
}

impl<O: SolutionObject> ShapeTreeViews<O> {
    fn new(objects: &dyn TopologyObjects<O>, shape: &Shape) -> Result<Self> {
        Ok(Self {
            vertices: shape
                .vertex_tree()
                .map_objects(|key| objects.shape_geometry_object(ShapeMember::Vertex(key)))?,
            curves: shape
                .curve_tree()
                .map_objects(|key| objects.shape_geometry_object(ShapeMember::Edge(key)))?,
            surfaces: shape
                .surface_tree()
                .map_objects(|key| objects.shape_geometry_object(ShapeMember::Face(key)))?,
        })
    }
    fn views(&self) -> TopologyTrees<'_, O> {
        TopologyTrees {
            vertices: &self.vertices,
            curves: &self.curves,
            surfaces: &self.surfaces,
        }
    }
}

fn valid_point_operation(op: SolverOperation) -> bool {
    matches!(
        op,
        SolverOperation::Minimize
            | SolverOperation::Maximize
            | SolverOperation::Rayfire
            | SolverOperation::ProjectedMinimize
            | SolverOperation::ProjectedMaximize
            | SolverOperation::SignedDirectedMinimize
            | SolverOperation::Signed3dDirectedMinimize
            | SolverOperation::DirectedMinimize
            | SolverOperation::DirectedMaximize
            | SolverOperation::Intersect
            | SolverOperation::Normalize
    )
}

fn valid_curve_operation(op: SolverOperation, wireframe: bool) -> bool {
    (valid_point_operation(op) && op != SolverOperation::Rayfire)
        || (wireframe && op == SolverOperation::IntersectWireframe)
}

fn point_tree<O: Copy + PartialEq>(point: Point3) -> Tree<O> {
    Tree::from_point(point, 0.0, true)
}

fn curve_tree<O: SolutionObject>(
    k: &Kernel,
    curve: CurveRef<'_, O>,
    interval: &Extent1d,
) -> Result<Tree<O>> {
    const OP: &str = "intersect::topology_solver::p2::curve_tree";
    let mut tree = point_tree(Point3::new(0.0, 0.0, 0.0));
    let bbox = curve
        .curve
        .calculate_bounding_box(
            k,
            interval,
            BoundingBoxRequest {
                normal: true,
                ..BoundingBoxRequest::default()
            },
            true,
        )?
        .normal
        .ok_or_else(|| {
            SolidError::intersect(
                OP,
                IntersectFailure::Defect {
                    why: "the curve's box came back without the normal box, though every \
                          curve kind's box fills the boxes asked for and it was asked for",
                },
            )
        })?;
    // `point_tree` above built a one-node tree whose node holds one object-list item
    let one_node_tree = || {
        SolidError::intersect(
            OP,
            IntersectFailure::Defect {
                why: "the one-node point tree just built has no top node or no object list",
            },
        )
    };
    let root = tree.top_node().ok_or_else(one_node_tree)?;
    tree.node_mut(root)?.bbox = bbox;
    let list = tree.node(root)?.list_head().ok_or_else(one_node_tree)?;
    let item = tree.list_mut(list)?;
    item.bbox = bbox;
    item.object = Some(curve.handle);
    Ok(tree)
}

fn new_topology_solver<'t, 'a, O: SolutionObject + 't>(
    kernel: &'a Kernel,
    objects: &'a dyn TopologyObjects<O>,
    options: TopologySolveOptions<'_>,
) -> TopologySolver<'t, 'a, O> {
    TopologySolver::new(
        kernel,
        objects,
        options.operation,
        options.requested,
        options.tolerance_3d,
        options.best_answer_so_far_sq,
        options.opt_vectors,
    )
}

fn early_point_answer<O: SolutionObject>(
    ts: &TopologySolver<'_, '_, O>,
    options: TopologySolveOptions<'_>,
) -> bool {
    ts.base.category != OperationCategory::Maximize
        && options.requested == SolutionRequested::Single
        && ts
            .base
            .solutions
            .as_slice()
            .first()
            .is_some_and(|s| s.start.solution_value <= options.tolerance_3d)
}

fn rewrite_endpoint_solutions<O: SolutionObject>(
    solutions: &mut SolutionArray<O>,
    curve: O,
    parameter: f64,
) {
    for i in 0..solutions.len() {
        if let Some(solution) = solutions.get_mut(i) {
            if solution.num_objects == 1 && solution.num_variables == 2 {
                solution.num_objects = 2;
                solution.objects[1] = solution.objects[0];
                solution.objects[0] = Some(curve);
                solution.start.parameters[2] = solution.start.parameters[1];
                solution.start.parameters[1] = solution.start.parameters[0];
                solution.start.parameters[0] = parameter;
                solution.num_variables = 3;
            }
        }
    }
}

impl<'t, O: SolutionObject + 't> TopologySolver<'t, '_, O> {
    /// Solves a query point against a B-rep's vertex, edge and face trees
    /// (`BrepPointSolve`), retaining early single-answer exits only for
    /// non-maximizing operations.
    ///
    /// # Errors
    /// Invalid operation or null B-rep, unavailable B-rep cache, or a local solve.
    pub fn brep_point_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        brep: Option<O>,
        point: Point3,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::brep_point_solve";
        if !valid_point_operation(options.operation) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let brep = brep.ok_or_else(|| no_object(OP))?;
        let mut ts = new_topology_solver(kernel, objects, options);
        let trees = objects.brep_trees(brep)?;
        let query = point_tree(point);
        if options.operation != SolverOperation::Normalize {
            let mut vertices = LocalSolver::new(LocalSolverKind::PointVertex, false, None);
            vertices.set_point(point);
            ts.solve_trees(&query, trees.vertices, &mut vertices)?;
            if early_point_answer(&ts, options) {
                return Ok(ts.base.solutions);
            }
            let mut edges = LocalSolver::new(LocalSolverKind::PointEdge, false, None);
            edges.set_point(point);
            ts.solve_trees(&query, trees.curves, &mut edges)?;
            if early_point_answer(&ts, options) {
                return Ok(ts.base.solutions);
            }
        }
        let mut faces = LocalSolver::new(LocalSolverKind::PointFace, false, None);
        faces.set_point(point);
        ts.solve_trees(&query, trees.surfaces, &mut faces)?;
        Ok(ts.base.solutions)
    }

    /// Solves a point against the members of `shape` (`ShapePointSolve`).
    ///
    /// # Errors
    /// Invalid operation, handle mapping failure or a local solve.
    pub fn shape_point_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        shape: &Shape,
        point: Point3,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::shape_point_solve";
        if !valid_point_operation(options.operation) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let mut ts = new_topology_solver(kernel, objects, options);
        let mapped = ShapeTreeViews::new(objects, shape)?;
        let trees = mapped.views();
        let query = point_tree(point);
        if options.operation != SolverOperation::Normalize {
            let mut vertices = LocalSolver::new(LocalSolverKind::PointVertex, false, Some(shape));
            vertices.set_point(point);
            ts.solve_trees(&query, trees.vertices, &mut vertices)?;
            let mut edges = LocalSolver::new(LocalSolverKind::PointEdge, false, Some(shape));
            edges.set_point(point);
            ts.solve_trees(&query, trees.curves, &mut edges)?;
        }
        let mut faces = LocalSolver::new(LocalSolverKind::PointFace, false, Some(shape));
        faces.set_point(point);
        ts.solve_trees(&query, trees.surfaces, &mut faces)?;
        Ok(ts.base.solutions)
    }

    /// Solves a curve against a B-rep (`BrepCurveSolve`). Wireframe intersection
    /// skips faces; signed directed distance additionally tests the start point.
    ///
    /// # Errors
    /// Invalid operation or null B-rep, cache, bounding-box or local-solve errors.
    pub fn brep_curve_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        brep: Option<O>,
        curve: CurveRef<'_, O>,
        interval: &Extent1d,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        Self::brep_curve_solve_counted(kernel, objects, brep, curve, interval, options)
            .map(|(solutions, _)| solutions)
    }

    /// (not upstream, #26758) [`Self::brep_curve_solve`], with how many object pairs its
    /// local solvers solved ([`TopologySolver::local_solves`]).
    ///
    /// # Errors
    /// Those of [`Self::brep_curve_solve`].
    pub fn brep_curve_solve_counted(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        brep: Option<O>,
        curve: CurveRef<'_, O>,
        interval: &Extent1d,
        mut options: TopologySolveOptions<'_>,
    ) -> Result<(SolutionArray<O>, u64)> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::brep_curve_solve";
        if !valid_curve_operation(options.operation, true) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let wires_only = options.operation == SolverOperation::IntersectWireframe;
        if wires_only {
            options.operation = SolverOperation::Intersect;
        }
        let mut ts = new_topology_solver(kernel, objects, options);
        let trees = objects.brep_trees(brep.ok_or_else(|| no_object(OP))?)?;
        let query = curve_tree(kernel, curve, interval)?;
        if options.operation != SolverOperation::Normalize {
            let mut vertices = LocalSolver::new(LocalSolverKind::CurveVertex, false, None);
            vertices.set_curve(Some(curve), *interval);
            ts.solve_trees(&query, trees.vertices, &mut vertices)?;
            let mut edges = LocalSolver::new(LocalSolverKind::CurveEdge, false, None);
            edges.set_curve(Some(curve), *interval);
            ts.solve_trees(&query, trees.curves, &mut edges)?;
        }
        if !wires_only {
            let mut faces = LocalSolver::new(LocalSolverKind::CurveFace, false, None);
            faces.set_curve(Some(curve), *interval);
            ts.solve_trees(&query, trees.surfaces, &mut faces)?;
            if options.operation == SolverOperation::Signed3dDirectedMinimize {
                let parameter = interval.min(); // upstream currently tests only the start
                let point = curve.curve.evaluate_point(kernel, parameter)?;
                let query = point_tree(point);
                let mut faces = LocalSolver::new(LocalSolverKind::PointFace, false, None);
                faces.set_point(point);
                let mut scoped = TopologySolver {
                    base: ts.take_base(),
                    kernel,
                    objects,
                    local_solver: None,
                    local_solves: 0,
                    least_distance: None,
                };
                let result = scoped.solve_trees(&query, trees.surfaces, &mut faces);
                ts.local_solves = ts.local_solves.saturating_add(scoped.local_solves);
                ts.restore_base(scoped.base, trees.surfaces);
                result?;
                rewrite_endpoint_solutions(&mut ts.base.solutions, curve.handle, parameter);
            }
        }
        Ok((ts.base.solutions, ts.local_solves))
    }

    /// Solves a curve against `shape` (`ShapeCurveSolve`).
    ///
    /// # Errors
    /// Invalid operation, handle mapping, curve bounding box or local solve.
    pub fn shape_curve_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        shape: &Shape,
        curve: CurveRef<'_, O>,
        interval: &Extent1d,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::shape_curve_solve";
        if !valid_curve_operation(options.operation, false) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let mut ts = new_topology_solver(kernel, objects, options);
        let mapped = ShapeTreeViews::new(objects, shape)?;
        let trees = mapped.views();
        let query = curve_tree(kernel, curve, interval)?;
        if options.operation != SolverOperation::Normalize {
            let mut vertices = LocalSolver::new(LocalSolverKind::CurveVertex, false, Some(shape));
            vertices.set_curve(Some(curve), *interval);
            ts.solve_trees(&query, trees.vertices, &mut vertices)?;
            let mut edges = LocalSolver::new(LocalSolverKind::CurveEdge, false, Some(shape));
            edges.set_curve(Some(curve), *interval);
            ts.solve_trees(&query, trees.curves, &mut edges)?;
        }
        let mut faces = LocalSolver::new(LocalSolverKind::CurveFace, false, Some(shape));
        faces.set_curve(Some(curve), *interval);
        ts.solve_trees(&query, trees.surfaces, &mut faces)?;
        if options.operation == SolverOperation::Signed3dDirectedMinimize {
            let parameter = interval.min();
            let point = curve.curve.evaluate_point(kernel, parameter)?;
            let query = point_tree(point);
            let mut faces = LocalSolver::new(LocalSolverKind::PointFace, false, Some(shape));
            faces.set_point(point);
            let mut scoped = TopologySolver {
                base: ts.take_base(),
                kernel,
                objects,
                local_solver: None,
                local_solves: 0,
                least_distance: None,
            };
            let result = scoped.solve_trees(&query, trees.surfaces, &mut faces);
            ts.local_solves = ts.local_solves.saturating_add(scoped.local_solves);
            ts.restore_base(scoped.base, trees.surfaces);
            result?;
            rewrite_endpoint_solutions(&mut ts.base.solutions, curve.handle, parameter);
        }
        Ok(ts.base.solutions)
    }

    /// Solves two selected shapes, including their boundary edges and vertices, through the
    /// same ordered comparisons as [`Self::brep_brep_solve`].
    ///
    /// # Errors
    /// Invalid operation, handle mapping, tree traversal or local-solver errors.
    pub fn shape_shape_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        first: &Shape,
        second: &Shape,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        Self::shape_shape_solve_counted(kernel, objects, first, second, options, None)
            .map(|(solutions, _)| solutions)
    }

    /// (not upstream, #40486) [`Self::shape_shape_solve`], a minimum of which stops at an answer
    /// no longer than `least_distance` ([`TopologySolver::least_distance`]), with how many object
    /// pairs its local solvers solved ([`TopologySolver::local_solves`]).
    ///
    /// # Errors
    /// Those of [`Self::shape_shape_solve`].
    pub fn shape_shape_solve_counted(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        first: &Shape,
        second: &Shape,
        options: TopologySolveOptions<'_>,
        least_distance: Option<f64>,
    ) -> Result<(SolutionArray<O>, u64)> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::shape_shape_solve";
        if !valid_curve_operation(options.operation, false) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let first = ShapeTreeViews::new(objects, first)?;
        let second = ShapeTreeViews::new(objects, second)?;
        let mut ts = new_topology_solver(kernel, objects, options);
        ts.least_distance = least_distance;
        if ts.solve_vertices_at_least_distance(first.views(), second.views())? {
            return Ok((ts.base.solutions, ts.local_solves));
        }
        ts.solve_two_tree_sets(first.views(), second.views())?;
        Ok((ts.base.solutions, ts.local_solves))
    }

    /// (not upstream, #40486) Looks for an answer at the least distance there can be
    /// ([`TopologySolver::least_distance`]) among the vertices of each set against the faces of
    /// the other, and says whether it found one. Where two parallel faces overlap, a vertex of one
    /// usually lies over the other, while their vertices and edges may all come nearest one
    /// another somewhat farther apart, every one a tie. Only pairs whose boxes come that near are
    /// solved, so faces beside each other cost nothing here; without an answer the solver is as it
    /// was, but for its count of solves.
    fn solve_vertices_at_least_distance(
        &mut self,
        first: TopologyTrees<'t, O>,
        second: TopologyTrees<'t, O>,
    ) -> Result<bool> {
        let Some(least) = self.least_distance else {
            return Ok(false);
        };
        if self.base.operation != SolverOperation::Minimize {
            return Ok(false);
        }
        let best = self.base.best_answer_so_far_sq;
        self.base.best_answer_so_far_sq = best.min(least * least);
        for (swap, tree1, tree2) in [
            (false, first.vertices, second.surfaces),
            (true, first.surfaces, second.vertices),
        ] {
            let mut local = LocalSolver::new(LocalSolverKind::VertexFace, swap, None);
            self.solve_two_trees(tree1, tree2, &mut local)?;
            if self.is_least() {
                return Ok(true);
            }
        }
        self.base.best_answer_so_far_sq = best;
        self.base.solutions.reset();
        Ok(false)
    }

    /// Performs the ordered vertex/edge/face comparisons of `sm_SolveTwoTrees`.
    /// Normalize skips every comparison except face/face.
    ///
    /// # Errors
    /// Tree traversal or local-solver errors.
    pub fn solve_two_tree_sets(
        &mut self,
        first: TopologyTrees<'t, O>,
        second: TopologyTrees<'t, O>,
    ) -> Result<()> {
        if self.base.operation != SolverOperation::Normalize {
            for (kind, swap, tree1, tree2) in [
                (
                    LocalSolverKind::VertexVertex,
                    false,
                    first.vertices,
                    second.vertices,
                ),
                (
                    LocalSolverKind::VertexEdge,
                    false,
                    first.vertices,
                    second.curves,
                ),
                (
                    LocalSolverKind::VertexEdge,
                    true,
                    first.curves,
                    second.vertices,
                ),
                (
                    LocalSolverKind::EdgeEdge,
                    false,
                    first.curves,
                    second.curves,
                ),
                (
                    LocalSolverKind::VertexFace,
                    false,
                    first.vertices,
                    second.surfaces,
                ),
                (
                    LocalSolverKind::VertexFace,
                    true,
                    first.surfaces,
                    second.vertices,
                ),
                (
                    LocalSolverKind::EdgeFace,
                    false,
                    first.curves,
                    second.surfaces,
                ),
                (
                    LocalSolverKind::EdgeFace,
                    true,
                    first.surfaces,
                    second.curves,
                ),
            ] {
                let mut local = LocalSolver::new(kind, swap, None);
                self.solve_two_trees(tree1, tree2, &mut local)?;
            }
        }
        let mut faces = LocalSolver::new(LocalSolverKind::FaceFace, false, None);
        self.solve_two_trees(first.surfaces, second.surfaces, &mut faces)
    }

    /// Solves two B-reps using their cache trees (`BrepBrepSolve`).
    ///
    /// # Errors
    /// Invalid operation or null B-reps, unavailable caches or local-solve errors.
    pub fn brep_brep_solve(
        kernel: &Kernel,
        objects: &dyn TopologyObjects<O>,
        first: Option<O>,
        second: Option<O>,
        options: TopologySolveOptions<'_>,
    ) -> Result<SolutionArray<O>> {
        const OP: &str = "intersect::topology_solver::p2::TopologySolver::brep_brep_solve";
        if !valid_curve_operation(options.operation, false) {
            return Err(SolidError::invalid_input(OP, "unsupported operation"));
        }
        let mut ts = new_topology_solver(kernel, objects, options);
        let first = objects.brep_trees(first.ok_or_else(|| no_object(OP))?)?;
        let second = objects.brep_trees(second.ok_or_else(|| no_object(OP))?)?;
        ts.solve_two_tree_sets(first, second)?;
        Ok(ts.base.solutions)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::p1::tests::{scene, Obj};
    use super::*;
    use crate::math::BIG_DOUBLE;

    #[test]
    fn a_curve_solve_without_its_curve_names_the_missing_edge_curve_or_setup() {
        let kernel = Kernel::default();
        let objects = scene();
        let check = |e: &SolidError, cause: &IntersectFailure| {
            assert_eq!(
                e.upstream_status(),
                Some(crate::error::SM_ERR_NULL_POINTER),
                "{e}"
            );
            assert_eq!(e.intersect_failure(), Some(cause), "{e}");
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e}");
        };
        // through solve_it: a curve/vertex solve whose curve was never set
        let mut solver = TopologySolver::new(
            &kernel,
            &objects,
            SolverOperation::Minimize,
            SolutionRequested::All,
            1e-6,
            BIG_DOUBLE,
            &[],
        );
        let mut local = LocalSolver::new(LocalSolverKind::CurveVertex, false, None);
        let e = local
            .solve_it(&kernel, &mut solver, None, Some(Obj::Vertex(0)))
            .unwrap_err();
        check(&e, &IntersectFailure::NotSetUp);
        // the curve edge has a curve: still not set up
        local.set_curve_edge(Some(Obj::Edge(0)));
        check(
            &local.no_curve(&objects, OP_CV),
            &IntersectFailure::NotSetUp,
        );
        // the curve edge has no curve (the test adapter has none for a non-edge object)
        local.set_curve_edge(Some(Obj::Vertex(0)));
        check(
            &local.no_curve(&objects, OP_CF),
            &IntersectFailure::EdgeWithoutCurve,
        );
    }

    #[test]
    fn nodes_without_object_lists_solve_as_empty_in_both_orders() {
        let kernel = Kernel::default();
        let objects = scene();
        let empty = Tree::<Obj>::from_point(Point3::ZERO, 0.0, false);
        let mut populated = Tree::<Obj>::from_point(Point3::ZERO, 0.0, true);
        let item = populated.object_list().unwrap()[0];
        populated.list_mut(item).unwrap().object = Some(Obj::Vertex(0));
        for swap in [false, true] {
            let mut solver = TopologySolver::new(
                &kernel,
                &objects,
                SolverOperation::Intersect,
                SolutionRequested::All,
                1e-6,
                BIG_DOUBLE,
                &[],
            );
            let mut local = LocalSolver::new(LocalSolverKind::Base, false, None);
            let (first, second) = if swap {
                (&populated, &empty)
            } else {
                (&empty, &populated)
            };
            solver.solve_trees(first, second, &mut local).unwrap();
            assert!(solver.base.solutions.is_empty());
        }
    }
    #[test]
    fn edge_vertex_rejects_the_upstream_wrong_class_operand() {
        let k = &Kernel::default();
        let kernel = Kernel::default();
        let objects = scene();
        for swap in [false, true] {
            let mut solver = TopologySolver::new(
                &kernel,
                &objects,
                SolverOperation::Intersect,
                SolutionRequested::All,
                1e-6,
                BIG_DOUBLE,
                &[],
            );
            let mut local = LocalSolver::new(LocalSolverKind::EdgeVertex, swap, None);
            let curve = Obj::Curve(0, Extent1d::from_min_max(0.0, 10.0));
            let vertex = Obj::Vertex(0);
            let (first, second) = if swap {
                (vertex, curve)
            } else {
                (curve, vertex)
            };
            assert!(matches!(
                local.solve_it(k, &mut solver, Some(first), Some(second)),
                Err(SolidError::InvalidInput { .. })
            ));
            assert!(solver.base.solutions.is_empty());
        }
    }

    // ---- #26758: a straight query's segment cull -----------------------------------------

    thread_local! {
        /// Test only: switches the segment cull off, so a test compares the solves with
        /// it against the solves without it (the box cull alone, as before #26758).
        pub(crate) static SEGMENT_CULL_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    thread_local! {
        /// Test only: how many object tolerances the segment cull looked up
        /// ([`TopologySolver::object_tolerance`]), so a test can show a B-rep cache's
        /// objects need none.
        pub(crate) static TOLERANCE_LOOKUPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// Runs `f` with the segment cull off ([`SEGMENT_CULL_OFF`]), restoring it after.
    pub(crate) fn without_segment_cull<T>(f: impl FnOnce() -> T) -> T {
        SEGMENT_CULL_OFF.with(|c| c.set(true));
        let out = f();
        SEGMENT_CULL_OFF.with(|c| c.set(false));
        out
    }

    fn pt([x, y, z]: [f64; 3]) -> Point3 {
        Point3::new(x, y, z)
    }

    fn unit_box() -> Extent3d {
        Extent3d::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0))
    }

    /// A review case on #26759: a line through the origin whose base point is far
    /// away. Its computed ends round by more than the cull's reach, so the segment between
    /// them misses the origin's box by more than the reach, although the exact line passes
    /// through the origin: the cull would drop a vertex there that the box cull keeps.
    /// The ends' rounding enclosure from `Line::segment_over`, which `query_segment` adds
    /// twice to the slack, brings the origin back within reach.
    #[test]
    fn a_far_line_s_rounded_ends_are_padded_by_their_enclosure() {
        use crate::curve::line::Line;
        use crate::math::Vec3;
        let line = Line::infinite(
            Point3::new(-6e11, -8e11, 0.0),
            Vec3::new(6e11, 8e11, 0.0),
            3,
            false,
        );
        let h = 1.0 / 67_108_864.0; // 2^-26
        let [(a, a_error), (b, b_error)] = line
            .segment_over(&Extent1d::from_min_max(1.0 - h, 1.0 + h))
            .unwrap();
        let origin = Extent3d::from_point(Point3::ZERO);
        // the solve tolerance and two default zones, about the reach of this query
        let reach = 2.1e-5;
        assert!(
            !segment_meets_box([a, b], &origin, reach),
            "the rounded ends alone reach the origin, so this case shows nothing"
        );
        let rounding = 2.0 * a_error.max(b_error);
        assert!(
            segment_meets_box([a, b], &origin, reach + rounding),
            "{rounding}"
        );
    }

    /// A review case on #26759: a segment whose finite ends lie near the double range on
    /// either side (-1e308 to 1e308) overflows its step to infinity. Such a segment now
    /// keeps every box explicitly. (Before, the overflowing axis gave the parameters
    /// [0, 0], and the margin, which grows with the coordinates to about 1e294, let every
    /// other axis pass, so the box was kept as well: this pins the behaviour, it does not
    /// catch an old loss.)
    #[test]
    fn a_segment_whose_step_overflows_keeps_the_box() {
        let along_x = [Point3::new(-1e308, 0.0, 0.0), Point3::new(1e308, 0.0, 0.0)];
        let at_origin = Extent3d::from_point(Point3::ZERO);
        assert!(segment_meets_box(along_x, &at_origin, 1e-6));
        let beside = Extent3d::from_point(Point3::new(5.0, 0.0, 0.0));
        assert!(segment_meets_box(along_x, &beside, 1e-6));
    }

    /// A tolerance the cull cannot trust (NaN or infinite) gives no reach, so the object
    /// is kept for its exact solve; `f64::max(NaN, 0.0)` is 0.0, which would have culled
    /// with no tolerance at all. Negative tolerances count as zero.
    #[test]
    fn a_tolerance_that_is_nan_or_infinite_gives_no_reach() {
        assert_eq!(sum_of_tolerances(&[1e-6, 2e-6, 0.0]), Some(1e-6 + 2e-6));
        assert_eq!(sum_of_tolerances(&[1e-6, -5.0]), Some(1e-6));
        assert_eq!(sum_of_tolerances(&[1e-6, f64::NAN]), None);
        assert_eq!(sum_of_tolerances(&[f64::NAN, 1e-6]), None);
        assert_eq!(sum_of_tolerances(&[1e-6, f64::INFINITY]), None);
        assert_eq!(sum_of_tolerances(&[f64::MAX, f64::MAX]), None);
    }

    /// A segment through the box, one ending inside it, and one along a face meet it; a
    /// segment wholly to one side does not.
    #[test]
    fn a_segment_meets_the_boxes_it_crosses_and_no_other() {
        let b = unit_box();
        let meets = |a: [f64; 3], e: [f64; 3]| segment_meets_box([pt(a), pt(e)], &b, 0.0);
        assert!(meets([-1.0, 0.5, 0.5], [2.0, 0.5, 0.5]));
        assert!(meets([0.5, 0.5, 0.5], [9.0, 9.0, 9.0]));
        assert!(meets([-1.0, 0.0, 0.0], [2.0, 0.0, 0.0])); // along an edge
        assert!(meets([0.2, 0.3, 0.4], [0.2, 0.3, 0.4])); // a point inside
        assert!(!meets([2.0, -1.0, 0.5], [2.0, 3.0, 0.5]));
        assert!(!meets([-3.0, -3.0, 0.5], [-1.0, -1.0, 0.5]));
    }

    /// The case the cull is for: an oblique segment whose own box holds the box, though
    /// the segment passes beside it. The box cull keeps it; the segment cull does not.
    #[test]
    fn an_oblique_segment_beside_a_box_misses_it_though_its_box_holds_it() {
        let b = unit_box();
        let segment = [Point3::new(-10.0, -8.0, 0.5), Point3::new(10.0, 12.0, 0.5)];
        let segment_box = Extent3d::from_points(segment[0], segment[1]);
        assert!(
            !segment_box.are_disjoint(&b, 0.0),
            "the segment's box holds the box"
        );
        assert!(!segment_meets_box(segment, &b, 0.0));
        // The tolerance grows the box along each axis (a superset of the points within
        // it, so the test errs only towards keeping): the line y = x + 2 meets the box
        // grown by m, [-m, 1 + m]^2, from m = 1/2, though its true distance from the box
        // is 1 / sqrt 2.
        assert!(!segment_meets_box(segment, &b, 0.45));
        assert!(segment_meets_box(segment, &b, 0.55));
    }

    /// The tolerance grows the box on every side: a segment that passes within `tol`
    /// of a face, an edge or a corner meets it; one just beyond does not.
    #[test]
    fn the_tolerance_grows_the_box() {
        let b = unit_box();
        let tol = 1e-3;
        let beside = |d: f64| {
            [
                Point3::new(-1.0, 1.0 + d, 0.5),
                Point3::new(2.0, 1.0 + d, 0.5),
            ]
        };
        assert!(segment_meets_box(beside(0.9 * tol), &b, tol));
        assert!(!segment_meets_box(beside(1.1 * tol), &b, tol));
        // past a corner, diagonally: within tol of (1, 1, 1) along each axis
        let corner = [
            Point3::new(1.0 + 0.9 * tol, 1.0 + 0.9 * tol, -5.0),
            Point3::new(1.0 + 0.9 * tol, 1.0 + 0.9 * tol, 5.0),
        ];
        assert!(segment_meets_box(corner, &b, tol));
        // a segment ending short of the box by less than tol meets it
        let short = [
            Point3::new(-1.0, 0.5, 0.5),
            Point3::new(-0.5 * tol, 0.5, 0.5),
        ];
        assert!(segment_meets_box(short, &b, tol));
        let shorter = [
            Point3::new(-1.0, 0.5, 0.5),
            Point3::new(-2.0 * tol, 0.5, 0.5),
        ];
        assert!(!segment_meets_box(shorter, &b, tol));
    }

    /// Far from the origin the rounding margin keeps a segment through the box's face
    /// meeting it, in every direction along each axis.
    #[test]
    fn a_segment_touching_a_far_box_meets_it_in_both_directions() {
        let far = 1.0e6;
        let b = Extent3d::from_points(
            Point3::new(far, far, far),
            Point3::new(far + 1.0, far + 1.0, far + 1.0),
        );
        for axis in 0..3 {
            let mut a = [far + 0.5; 3];
            let mut e = [far + 0.5; 3];
            if let (Some(a), Some(e)) = (a.get_mut(axis), e.get_mut(axis)) {
                *a = far - 10.0;
                *e = far; // ends on the box's face
            }
            for [from, to] in [[a, e], [e, a]] {
                assert!(segment_meets_box([pt(from), pt(to)], &b, 0.0));
            }
        }
    }

    /// An empty box, a non-finite segment or tolerance answer true: the box cull, run
    /// first, decides those.
    #[test]
    fn undefined_input_leaves_the_decision_to_the_box_cull() {
        let segment = [Point3::new(5.0, 5.0, 5.0), Point3::new(6.0, 6.0, 6.0)];
        assert!(segment_meets_box(segment, &Extent3d::new(), 0.0));
        let nan = [Point3::new(f64::NAN, 5.0, 5.0), Point3::new(6.0, 6.0, 6.0)];
        assert!(segment_meets_box(nan, &unit_box(), 0.0));
        let inf = [
            Point3::new(f64::INFINITY, 5.0, 5.0),
            Point3::new(6.0, 6.0, 6.0),
        ];
        assert!(segment_meets_box(inf, &unit_box(), 0.0));
        assert!(segment_meets_box(segment, &unit_box(), f64::NAN));
    }
}
