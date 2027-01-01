//! Public closest-point, boundary, bounding-box and classification queries.
//!
//! Upstream: `source/SM_API/src/SmApiQueries.cpp`, `source/SM_API/inc/SmApiQueries.h`,
//! `source/SMLib/src/SmSolutionArray.cpp` (solution point extraction).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`curve_closest_point`], [`curve_closest_point_all`] | `SmApiCurveClosestPoint`, `SmApiCurveClosestPointAll` |
//! | [`surface_closest_point`] | `SmApiSurfaceClosestPoint` |
//! | [`get_closest_point`], [`brep_closest_point`], [`brep_closest_point_all`] | `SmApiGetClosestPoint`, `SmApiBrepClosestPoint`, `SmApiBrepClosestPointAll` |
//! | [`brep_relationship`], [`brep_distance`] | `SmApiBrepRelationship`, `SmApiBrepDistance` |
//! | [`brep_relationship_solve`], [`brep_relationship_classify`] | the solve and the classification of `SmApiBrepRelationship` |
//! | [`get_edges`], [`get_faces`], [`find_edge`], [`find_faces`] | `SmApiGetEdges`, `SmApiGetFaces`, `SmApiFindEdge`, `SmApiFindFaces` |
//! | [`face_get_boundary_loops`] | `SmApiFaceGetBoundaryLoops` |
//! | [`brep_is_manifold_solid`], [`brep_bounding_box`] | `SmApiBrepIsManifoldSolid`, `SmApiBrepBoundingBox` |
//! | [`brep_material_census`] | `SmApiBrepMaterialCensus` |
//! | [`face_bounding_box`], [`face_internal_point`], [`face_classify_uv`], [`face_closest_point`], [`face_closest_point_in_shape`] | `SmApiFaceBoundingBox`, `SmApiFaceInternalPoint`, `SmApiFaceClassifyUV`, `SmApiFaceClosestPoint` |
//! | [`edge_bounding_box`], [`edge_closest_point`], [`edge_parameter_range`], [`edge_classify_parameter`], [`edge_tangent`] | `SmApiEdgeBoundingBox`, `SmApiEdgeClosestPoint`, `SmApiEdgeParameterRange`, `SmApiEdgeClassifyParameter`, `SmApiEdgeTangent` |
//! | [`vertex_get_point`] | `SmApiVertexGetPoint` |
//! | [`edge_plane_crossings`] | not upstream: where an edge, over its own interval, meets a plane |
//! | [`edge_crossing_on_face`] | not upstream: where a curve meets an edge, solved on one of the edge's faces |
//! | [`vertex_on_edge`] | not upstream: whether a vertex lies on an edge within the two's tolerances |
//! | [`closest_to_members`], [`closest_to_points`], [`edge_curve_copy`] | not upstream: `ShapeCurveSolve`/`ShapePointSolve` minimum of a curve or points against faces and edges |
//! | [`closest_between_faces`] | not upstream: selected-shape minimum on trimmed faces and their boundaries |
//! | [`point_distance`], [`vertex_distance`], [`edge_face_gap_samples`], [`edgeuse_face_frame`] | not upstream: certified distances (the last on `SmCrvSrfGapFunction`'s samples) |
//! | [`FacePointCandidates`] | not upstream: cached kernel face boxes for narrowing point queries |
//! | [`face_normal_at_point`], [`face_parameters_at_point`], [`face_normal_at_uv`], [`face_normal_at_clamped_uv`], [`face_normal_at_vertex`] | not upstream: trimmed-face membership and the normal in the chosen use's sense |
//! | [`material_points`] | not upstream: points strictly inside a solid's material, one under each of its faces (a hollow body's too) |
//! | [`area_samples`], [`AreaSamples`], [`AreaPart`] | not upstream: points on every trimmed face about a spacing apart, each with the area it stands for, all at once or in parts |
//! | [`box_max_distance_to_point`] | not upstream: [`Extent3d::max_distance_to_point`] of a box given by two corners |
//! | [`farthest_from_plane`], [`farthest_from_box`] | not upstream: the farthest of some points from a plane or a box, the least an extension from them runs to reach it |
//! | [`mirrored_vertex_off_boundary`] | not upstream: rules a mirror plane out without mirroring the body |
//! | [`face_reach_box`] | not upstream: a face's loose box grown by its tolerance, for ruling faces out of a closest-point search |
//! | [`face_tight_reach_box`] | not upstream: [`face_reach_box`] from the face's tight box |
//! | `count_contained_samples`, `edge_piece_points`, `point_in_solid`, `target_curve_crossings` (private) | `sm_CountContainedSamples`, `sm_PointInSolid`, its `BrepCurveSolve` |
//! | `solution_point` (private) | `SmSolution::GetPoint` |
//!
//! Deviations: typed references/ids replace nullable pointers; results replace
//! output parameters (including append-only arrays), so errors expose no partial
//! arrays. Callers supply the Kernel and topology-solver object adapter/cache (an
//! adapter holding the B-reps mutably calls the split relationship and face
//! closest-point steps, so the solve can make face caches on them);
//! handles retain the caller's identity. Missing topology queries return Unported
//! at the call site. Solution point extraction retains upstream's zero parameter
//! advance for a preceding Surface and ignores ordinary evaluation errors (the
//! output stays undefined); Unported errors still propagate. The containment tests of
//! [`brep_relationship`] (`sm_PointInSolid`, `sm_CountContainedSamples`) classify on a
//! private copy of each target ([`BrepClassifier::of_brep`], keyed by the target's
//! recorded naming scheme and proven owner keys); `sm_CountContainedSamples`'
//! `SmApiFaceInternalPoint` of each sample face runs on a copy of the sample B-rep
//! (borrowed next to the target), and its `BrepCurveSolve` of each sample edge runs
//! through the caller's objects on the edge curves of the sample's curve tree (so in
//! that tree's order, which only the counts read), while the public
//! [`face_internal_point`] works on its B-rep in place. No new recursion or allocation from
//! serialized counts.

use std::collections::{BTreeMap, VecDeque};

use crate::curve::curve::p1::GlobalPointSolveOptions;
use crate::curve::curve::p2::BSPLINE_CURVE_TYPE;
use crate::curve::curve::Curve;
use crate::error::query::QueryFailure;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::attribute::ObjectKey;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p1::{
    circle_coplanar_circle_intersect_in_contact, segment_point_distance, CircleCircle,
};
use crate::geom::geom_utility::p2::segment_segment_intersect;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::{BrepStore, FaceKey, ObjectRef, Shape, ShapeMember};
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionArray, SolutionObject, SolutionType,
};
use crate::geom::tol::{brep_zone_tol_3d, context_xsect_tol_3d, SmallTopoType};
use crate::geom::tools::{self, EdgePick};
use crate::heal::gap::GapFunction;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::topology_solver::p1::{CurveRef, TopologyObjects, TopologySolver};
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec2, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::MODEL_TOL;
use crate::query::brep::BrepClassifier;
use crate::query::brep::{self as qbrep, BoundingBoxOptions, LazyBrep};
use crate::query::normal::{certify as certify_normal, Sense, UnitVector};
use crate::surface::surface::p1::zone_tol_3d;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep_cache::CacheObject;
use crate::topology::edgeuse::p3::{evaluate_binormal, evaluate_binormal_in, BinormalOptions};
use crate::topology::{
    edge, edgeuse::p1 as eu, face::p2 as face, Brep, BrepId, EdgeId, EdgeuseId, FaceId, FaceuseId,
    VertexId,
};

const OP: &str = "query::api_queries";

/// A closest spatial point and its upstream (unsquared) solution distance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClosestPoint {
    /// Point on the queried entity.
    pub point: Point3,
    /// Distance supplied by the solver.
    pub distance: f64,
}

/// A closest curve point with its parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveClosestPoint {
    /// Spatial result.
    pub closest: ClosestPoint,
    /// Curve parameter.
    pub parameter: f64,
}

/// One spatial point and all returned UV representations of that point.
#[derive(Debug, Clone, PartialEq)]
pub struct SurfaceClosestPoint {
    /// Spatial result.
    pub closest: ClosestPoint,
    /// UVs in solver order, including seam representations.
    pub uvs: Vec<Point2>,
}

#[derive(Clone, Copy, PartialEq)]
struct CurveHandle(u8, Option<Extent1d>);
impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
    fn natural_interval(&self) -> Option<Extent1d> {
        self.1
    }
}

fn curve_solutions(
    k: &Kernel,
    curve: &Curve,
    point: Point3,
    requested: SolutionRequested,
) -> Result<SolutionArray<CurveHandle>> {
    curve.global_point_solve(
        k,
        &curve.natural_interval(),
        SolverOperation::Minimize,
        point,
        crate::geom::tol::ZONE_TOL_3D,
        requested,
        &GlobalPointSolveOptions {
            handle: Some(CurveHandle(0, Some(curve.natural_interval()))),
            analytic_handle: Some(CurveHandle(1, None)),
            ..GlobalPointSolveOptions::default()
        },
    )
}

fn curve_result<O: Copy>(
    k: &Kernel,
    curve: &Curve,
    solution: &Solution<O>,
) -> Result<CurveClosestPoint> {
    let parameter = solution.start.param(0)?;
    let point = curve.evaluate_point(k, parameter)?;
    Ok(CurveClosestPoint {
        closest: ClosestPoint {
            point,
            distance: solution.start.solution_value,
        },
        parameter,
    })
}

/// Closest point on the curve's natural interval (`SmApiCurveClosestPoint`).
/// Solver and evaluation errors propagate; an empty solution set returns `SM_ERR`.
pub fn curve_closest_point(k: &Kernel, curve: &Curve, point: Point3) -> Result<CurveClosestPoint> {
    let solutions = curve_solutions(k, curve, point, SolutionRequested::Single)?;
    curve_result(
        k,
        curve,
        solutions
            .as_slice()
            .first()
            .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?,
    )
}

/// All closest curve solutions, retaining solver order (`SmApiCurveClosestPointAll`).
/// An empty solution set or an evaluation failure returns an error.
pub fn curve_closest_point_all(
    k: &Kernel,
    curve: &Curve,
    point: Point3,
) -> Result<Vec<CurveClosestPoint>> {
    let solutions = curve_solutions(k, curve, point, SolutionRequested::All)?;
    if solutions.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::NoClosestPoint));
    }
    solutions
        .as_slice()
        .iter()
        .map(|s| curve_result(k, curve, s))
        .collect()
}

/// Closest surface point and UV representations (`SmApiSurfaceClosestPoint`).
/// Strictly smaller distance replaces the selected solution; failed secondary
/// evaluations are ignored. UVs must evaluate within the surface zone tolerance.
pub fn surface_closest_point(
    k: &Kernel,
    surface: &Surface,
    point: Point3,
) -> Result<SurfaceClosestPoint> {
    let drop = surface.drop_point::<NoObject>(
        k,
        point,
        &surface.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions {
            want_solutions: true,
            ..DropPointOptions::default()
        },
    )?;
    let (true, Some(mut best)) = (drop.success, drop.solutions.as_slice().first()) else {
        return Err(SolidError::query(OP, QueryFailure::NoClosestPoint));
    };
    let tolerance = zone_tol_3d(k, surface)?;
    for solution in drop.solutions.as_slice().iter().skip(1) {
        if solution.start.solution_value < best.start.solution_value {
            best = solution;
        }
    }
    let selected = Point2::new(best.start.param(0)?, best.start.param(1)?);
    let point = surface.evaluate_point(k, selected)?;
    let mut uvs = Vec::new();
    for solution in drop.solutions.as_slice() {
        let uv = Point2::new(solution.start.param(0)?, solution.start.param(1)?);
        if let Some(candidate) = ignored(surface.evaluate_point(k, uv))? {
            if candidate.closer_than(tolerance, point) {
                uvs.push(uv);
            }
        }
    }
    if uvs.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::Defect { why: "the best solution's own parameters evaluate to the selected point, so at least they are within the zone tolerance of it" }));
    }
    Ok(SurfaceClosestPoint {
        closest: ClosestPoint {
            point,
            distance: best.start.solution_value,
        },
        uvs,
    })
}

fn solve_options(_k: &Kernel, requested: SolutionRequested) -> TopologySolveOptions<'static> {
    TopologySolveOptions {
        operation: SolverOperation::Minimize,
        requested,
        tolerance_3d: crate::geom::tol::ZONE_TOL_3D,
        best_answer_so_far_sq: 1.0e20 * 1.0e20,
        opt_vectors: &[],
    }
}

/// The point of `object` in `solution`, its parameters starting at `parameter` (the vertex's own
/// point, the curve's or edge's at one parameter, the surface's or face's at two): the step of
/// [`solution_point`] at its object.
fn object_point<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    object: O,
    solution: &Solution<O>,
    parameter: usize,
) -> Result<Point3> {
    let kind = object.kind();
    if kind == ObjectKind::Vertex {
        return objects.vertex_point(object);
    }
    if matches!(kind, ObjectKind::Curve | ObjectKind::Edge) {
        let curve = if kind == ObjectKind::Edge {
            objects
                .edge_curve(object)?
                .ok_or_else(|| SolidError::query(OP, QueryFailure::EdgeWithoutCurve))?
        } else {
            object
        };
        return Ok(ignored(
            objects
                .curve(curve)?
                .evaluate_point(k, solution.start.param(parameter)?),
        )?
        .unwrap_or(Point3::UNDEF));
    }
    if matches!(kind, ObjectKind::Surface | ObjectKind::Face) {
        let surface = if kind == ObjectKind::Face {
            objects.face_surface(object)?
        } else {
            object
        };
        return Ok(ignored(objects.surface(surface)?.evaluate_point(
            k,
            Point2::new(
                solution.start.param(parameter)?,
                solution.start.param(parameter + 1)?,
            ),
        ))?
        .unwrap_or(Point3::UNDEF));
    }
    Err(SolidError::query(OP, QueryFailure::UnsupportedObjectKind))
}

// SmSolution::GetPoint using the same caller-owned geometry adapter as the solver.
fn solution_point<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    solution: &Solution<O>,
    index: usize,
) -> Result<Point3> {
    let mut parameter = 0;
    for (i, object) in solution
        .objects
        .iter()
        .take(solution.num_objects)
        .enumerate()
    {
        let object =
            object.ok_or_else(|| crate::error::Failure::new(OP, QueryFailure::Defect { why: "the topology solver fills each of the first num_objects object slots of a solution it returns (a solution a caller hands brep_relationship_classify reaches here only under ignored)" }).with_status(crate::error::SM_ERR_NULL_POINTER).into_error())?;
        let kind = object.kind();
        if i == index {
            return object_point(k, objects, object, solution, parameter);
        }
        parameter += match kind {
            ObjectKind::Curve | ObjectKind::Edge => 1,
            ObjectKind::Face => 2,
            _ => 0,
        };
    }
    Err(SolidError::query(OP, QueryFailure::Defect { why: "a solution the topology solver returns names one object per B-rep, face set or probe it was solved on, and every caller asks for the index of one of them (a solution a caller hands brep_relationship_classify reaches here only under ignored)" }))
}

/// Closest point on a B-rep (`SmApiGetClosestPoint`); the adapter supplies its cache.
/// Solver errors, point-extraction failures and empty solution sets propagate.
pub fn get_closest_point<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    brep: O,
    point: Point3,
) -> Result<ClosestPoint> {
    brep_closest_point(k, objects, brep, point)
}

/// Single closest B-rep point (`SmApiBrepClosestPoint`).
/// Errors are those of `BrepPointSolve` and solution point extraction.
pub fn brep_closest_point<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    brep: O,
    point: Point3,
) -> Result<ClosestPoint> {
    let solutions = TopologySolver::brep_point_solve(
        k,
        objects,
        Some(brep),
        point,
        solve_options(k, SolutionRequested::Single),
    )?;
    let solution = solutions
        .as_slice()
        .first()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?;
    Ok(ClosestPoint {
        point: solution_point(k, objects, solution, 0)?,
        distance: solution.start.solution_value,
    })
}

/// All closest B-rep points in solver order (`SmApiBrepClosestPointAll`).
/// An empty solution set is `SM_ERR`; extraction failures propagate.
pub fn brep_closest_point_all<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    brep: O,
    point: Point3,
) -> Result<Vec<ClosestPoint>> {
    let solutions = TopologySolver::brep_point_solve(
        k,
        objects,
        Some(brep),
        point,
        solve_options(k, SolutionRequested::All),
    )?;
    if solutions.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::NoClosestPoint));
    }
    solutions
        .as_slice()
        .iter()
        .map(|s| {
            Ok(ClosestPoint {
                point: solution_point(k, objects, s, 0)?,
                distance: s.start.solution_value,
            })
        })
        .collect()
}

/// B-rep arena and its handle in the caller's topology-solver adapter.
#[derive(Clone, Copy)]
pub struct BrepRef<'a, O> {
    /// Exact topology.
    pub brep: &'a Brep,
    /// Adapter handle.
    pub handle: O,
}

/// Relationship code and boundary distance (`SmApiBrepRelationship`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BrepRelationship {
    /// 0 separate, 1 touching, 2 interpenetrating, 3 A contains B, 4 B contains A.
    pub relationship: i32,
    /// Boundary gap, or zero when within the sum of the B-rep tolerances.
    pub distance: f64,
}

/// A B-rep points are classified against (`pTarget`).
struct Target<'b>(BrepClassifier<'static, 'b>);

impl<'b> Target<'b> {
    fn new(brep: &'b Brep) -> Self {
        Self(BrepClassifier::of_brep(brep))
    }

    /// `pTarget->Point3DClassify(point, tolerance, flag, sPC)`: the point class and
    /// whether its object is a region that is not void (`pReg != NULL &&
    /// !pReg->IsVoid()`).
    fn classify(
        &mut self,
        k: &Kernel,
        point: Point3,
        tolerance: f64,
        flag: bool,
    ) -> Result<(PointClassType, bool)> {
        let pc = self.0.point_3d_classify(k, point, tolerance, flag)?;
        let material = match pc.object() {
            Some(EntityRef::Region(r)) => self.0.brep().region(r)?.is_void() == 0,
            _ => false,
        };
        Ok((pc.point_class(), material))
    }
}

/// `sm_PointInSolid`: whether `point` classifies to a material region of `target`
/// (a failing classification is `false`).
fn point_in_solid(
    k: &Kernel,
    target: &mut Target<'_>,
    point: Point3,
    tolerance: f64,
) -> Result<bool> {
    Ok(ignored(target.classify(k, point, tolerance, false))?
        .is_some_and(|(class, material)| class == PointClassType::Region && material))
}

fn brep_vertices(brep: &Brep) -> Result<Vec<VertexId>> {
    crate::topology::brep::p1::vertices(brep, None)
}

/// `SmTopologySolver::BrepCurveSolve(pTarget, curve, interval, SM_SO_INTERSECT,
/// SM_SR_ALL, tolerance, SM_BIG_DOUBLE, NULL)` through the caller's objects: every
/// solution's start parameter, and its end parameter for a range of values, in solution
/// order.
fn target_curve_crossings<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    target: O,
    curve: CurveRef<'_, O>,
    interval: &Extent1d,
    tolerance: f64,
) -> Result<Vec<f64>> {
    let solutions = TopologySolver::brep_curve_solve(
        k,
        objects,
        Some(target),
        curve,
        interval,
        TopologySolveOptions {
            operation: SolverOperation::Intersect,
            requested: SolutionRequested::All,
            tolerance_3d: tolerance,
            best_answer_so_far_sq: crate::math::BIG_DOUBLE,
            opt_vectors: &[],
        },
    )?;
    let mut params = Vec::new();
    for solution in solutions.as_slice() {
        params.push(solution.start.param(0)?);
        if solution.solution_type == SolutionType::RangeOfValues {
            params.push(solution.end.param(0)?);
        }
    }
    Ok(params)
}

/// One point on each piece of each edge of `sample` between its crossings of
/// `target`'s boundary (`sm_CountContainedSamples`' edge loop over `GetEdges`). The edges
/// come from the sample's curve tree (one object per edge curve; edges without a curve
/// are skipped, as upstream), so their order is the tree's: only the inside/outside
/// counts of the points are used.
fn edge_piece_points<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    sample: O,
    target: O,
    tolerance: f64,
) -> Result<Vec<Point3>> {
    let mut curve_objects: Vec<O> = Vec::new();
    {
        let trees = objects.brep_trees(sample)?;
        for item in trees.curves.object_list()? {
            if let Some(o) = trees.curves.list(item)?.object {
                if !curve_objects.contains(&o) {
                    curve_objects.push(o);
                }
            }
        }
    }
    let mut points = Vec::new();
    for handle in curve_objects {
        let Some(edge) = objects.curve_edge(handle)? else {
            continue;
        };
        let interval = objects.edge_interval(edge)?;
        let curve = objects.curve(handle)?;
        let mut params = vec![interval.min()];
        if let Some(crossings) = ignored(target_curve_crossings(
            k,
            objects,
            target,
            CurveRef { curve, handle },
            &interval,
            tolerance,
        ))? {
            params.extend(crossings);
        }
        params.push(interval.max());
        params.sort_by(f64::total_cmp);
        for pair in params.windows(2) {
            let &[a, b] = pair else {
                continue;
            };
            if b - a <= EFF_ZERO * (1.0 + interval.length()) {
                continue;
            }
            if let Some(mid) = ignored(curve.evaluate_point(k, 0.5 * (a + b)))? {
                points.push(mid);
            }
        }
    }
    Ok(points)
}

fn count_contained_samples<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    sample: &Brep,
    handles: [O; 2],
    target: &mut Target<'_>,
    tolerance: f64,
) -> Result<(usize, usize)> {
    let [sample_handle, target_handle] = handles;
    let mut points = Vec::new();
    for vertex in brep_vertices(sample)? {
        points.push(sample.vertex(vertex)?.point);
    }
    for face in brep_faces(sample)? {
        // SmApiFaceInternalPoint on a sample borrowed next to the classified target: on a
        // copy of the sample (module Deviations)
        if let Some(point) = ignored(face::calculate_an_internal_point_snapshot(k, sample, face))? {
            points.push(point);
        }
    }

    // One point on each piece of each edge between its crossings of the target's
    // boundary: each piece is wholly inside or outside the target.
    points.extend(edge_piece_points(
        k,
        objects,
        sample_handle,
        target_handle,
        tolerance,
    )?);

    let (mut inside, mut outside) = (0, 0);
    for point in points {
        if let Some((class, material)) = ignored(target.classify(k, point, tolerance, true))? {
            match class {
                PointClassType::Region => {
                    if material {
                        inside += 1;
                    } else {
                        outside += 1;
                    }
                }
                PointClassType::Unknown => outside += 1,
                _ => {}
            }
        }
    }
    Ok((inside, outside))
}

/// Boundary distance followed by containment/touching classification.
/// Missing point-classification/list dependencies return `Unported` rather than
/// being swallowed by upstream's ignored ordinary classification statuses.
pub fn brep_relationship<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    a: BrepRef<'_, O>,
    b: BrepRef<'_, O>,
) -> Result<BrepRelationship> {
    let solution = brep_relationship_solve(k, objects, a.handle, b.handle)?;
    brep_relationship_classify(k, objects, &solution, [a.handle, b.handle], a.brep, b.brep)
}

/// The boundary distance solve of [`brep_relationship`] (`BrepBrepSolve`, single
/// solution) on the B-reps behind `a` and `b`. A caller whose `objects` hold the
/// B-reps mutably (face caches made on demand) runs it, then
/// [`brep_relationship_classify`] on the B-reps.
///
/// # Errors
///
/// Those of the solver; `SM_ERR` without a solution.
pub fn brep_relationship_solve<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    a: O,
    b: O,
) -> Result<Solution<O>> {
    let solutions = TopologySolver::brep_brep_solve(
        k,
        objects,
        Some(a),
        Some(b),
        solve_options(k, SolutionRequested::Single),
    )?;
    solutions
        .as_slice()
        .first()
        .copied()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))
}

/// The containment and touching classification of [`brep_relationship`] after its
/// solve ([`brep_relationship_solve`]), `brep_a` and `brep_b` being the B-reps the
/// solution's objects name and `handles` their handles in `objects` (the edge-piece
/// samples solve each sample edge against the other B-rep through them).
///
/// # Errors
///
/// Those of the solution points and the point classifications.
pub fn brep_relationship_classify<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    solution: &Solution<O>,
    handles: [O; 2],
    brep_a: &Brep,
    brep_b: &Brep,
) -> Result<BrepRelationship> {
    let [ha, hb] = handles;
    let a = BrepRef {
        brep: brep_a,
        handle: (),
    };
    let b = BrepRef {
        brep: brep_b,
        handle: (),
    };
    let distance = solution.start.solution_value;
    let tolerance = crate::geom::tol::context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
    let (mut target_a, mut target_b) = (Target::new(a.brep), Target::new(b.brep));
    if distance > a.brep.tolerance() + b.brep.tolerance() {
        let pa = ignored(solution_point(k, objects, solution, 0))?;
        let pb = if pa.is_some() {
            ignored(solution_point(k, objects, solution, 1))?
        } else {
            None
        };
        let relationship = if let (Some(pa), Some(pb)) = (pa, pb) {
            let bin_a = point_in_solid(k, &mut target_a, pb, tolerance)?;
            let ain_b = point_in_solid(k, &mut target_b, pa, tolerance)?;
            if bin_a {
                3
            } else if ain_b {
                4
            } else {
                0
            }
        } else {
            let (bin, bout) =
                count_contained_samples(k, objects, b.brep, [hb, ha], &mut target_a, tolerance)?;
            let (ain, aout) =
                count_contained_samples(k, objects, a.brep, [ha, hb], &mut target_b, tolerance)?;
            if bin > 0 && bout == 0 {
                3
            } else if ain > 0 && aout == 0 {
                4
            } else {
                0
            }
        };
        Ok(BrepRelationship {
            relationship,
            distance,
        })
    } else {
        let (bin, _) =
            count_contained_samples(k, objects, b.brep, [hb, ha], &mut target_a, tolerance)?;
        let (ain, _) =
            count_contained_samples(k, objects, a.brep, [ha, hb], &mut target_b, tolerance)?;
        Ok(BrepRelationship {
            relationship: if bin > 0 || ain > 0 { 2 } else { 1 },
            distance: 0.0,
        })
    }
}

/// Boundary distance through the same relationship query (`SmApiBrepDistance`).
/// Containment/classification errors propagate, even though only distance is returned.
pub fn brep_distance<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    a: BrepRef<'_, O>,
    b: BrepRef<'_, O>,
) -> Result<f64> {
    Ok(brep_relationship(k, objects, a, b)?.distance)
}

fn brep_edges(brep: &Brep) -> Result<Vec<EdgeId>> {
    crate::topology::brep::p1::edges(brep, None)
}
fn brep_faces(brep: &Brep) -> Result<Vec<FaceId>> {
    crate::topology::brep::p1::faces(brep, None)
}

/// Exact B-rep edge list (`SmApiGetEdges`). Empty lists return `SM_ERR`.
/// Missing list traversal is `Unported`.
pub fn get_edges(brep: &Brep) -> Result<Vec<EdgeId>> {
    let edges = brep_edges(brep)?;
    if edges.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::BrepWithoutEdges));
    }
    Ok(edges)
}

/// Exact B-rep face list (`SmApiGetFaces`). Empty lists return `SM_ERR`.
/// Missing list traversal is `Unported`.
pub fn get_faces(brep: &Brep) -> Result<Vec<FaceId>> {
    let faces = brep_faces(brep)?;
    if faces.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::BrepWithoutFaces));
    }
    Ok(faces)
}

/// Flattened edges and orientations in upward face-use loop order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryLoops {
    /// Number of edge uses in each loop (including zero for a vertex loop).
    pub edge_counts: Vec<usize>,
    /// Edge of each edge use, retaining repeated edges.
    pub edges: Vec<EdgeId>,
    /// Same or opposite orientation of each edge use.
    pub orientations: Vec<OrientType>,
}

/// Upward boundary loops (`SmApiFaceGetBoundaryLoops`).
/// Missing face use/loops and invalid edge/orientation return `SM_ERR`.
pub fn face_get_boundary_loops(brep: &Brep, id: FaceId) -> Result<BoundaryLoops> {
    let mut result = BoundaryLoops {
        edge_counts: Vec::new(),
        edges: Vec::new(),
        orientations: Vec::new(),
    };
    let loops = if let Some(fu) = face::upward_faceuse(brep, id)? {
        eu::faceuse_loopuses(brep, fu, false, None)?
    } else {
        Vec::new()
    };
    if loops.is_empty() {
        return Err(SolidError::query(OP, QueryFailure::FaceWithoutLoops));
    }
    for lu in loops {
        let edges = eu::loopuse_edgeuses(brep, lu)?;
        result.edge_counts.push(edges.len());
        for edgeuse in edges {
            let edgeuse = brep.edgeuse(edgeuse)?;
            let edge = edgeuse
                .edge
                .ok_or_else(|| SolidError::query(OP, QueryFailure::EdgeuseWithoutEdge))?;
            if !matches!(edgeuse.orientation, OrientType::Same | OrientType::Opposite) {
                return Err(SolidError::query(OP, QueryFailure::EdgeuseOrientationUnset));
            }
            result.edges.push(edge);
            result.orientations.push(edgeuse.orientation);
        }
    }
    Ok(result)
}

/// Finds an edge index and parameter (`SmApiFindEdge`); missing match is `SM_ERR`.
pub fn find_edge(k: &Kernel, brep: &Brep, point: Point3) -> Result<EdgePick> {
    tools::find_edge(k, brep, point)?
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoEdgeAtPoint))
}

/// Finds a face (`SmApiFindFaces`); missing match is `SM_ERR`.
pub fn find_faces(
    k: &Kernel,
    brep: &mut Brep,
    id: BrepId,
    point: Point3,
    keys: &dyn Fn(CacheObject) -> ObjectRef,
    owners: &dyn Fn(ObjectRef) -> Option<ObjectRef>,
) -> Result<FaceId> {
    tools::find_face(k, brep, id, point, keys, owners)?
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoFaceAtPoint))
}

/// Manifold solid predicate (`SmApiBrepIsManifoldSolid`: `SmBrep::IsManifoldSolid`).
pub fn brep_is_manifold_solid(brep: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_manifold_solid(brep)
}

/// (Not upstream) Whether `brep` is closed and manifold: no shell vertex and only manifold
/// edges, [`brep_is_manifold_solid`] without its test that the regions number at least two.
pub fn brep_is_closed_manifold(brep: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_closed_manifold(brep)
}

/// Whether `brep` is a closed body whose solids touch only along edges or at vertices
/// (not upstream: the result test of a boolean of solids that may touch): at least two
/// regions, no shell vertex, and every edge closed, neither a wire nor bounding a face
/// on only one side: its edge uses come four to each face round it (two faces, each used
/// on both sides), so a count that is a positive multiple of four.
///
/// # Errors
///
/// Those of the topology queries.
pub fn brep_is_closed_touching_solids(brep: &Brep) -> Result<bool> {
    crate::topology::brep::p2::is_closed_where(brep, |b, e| {
        if edge::is_wire(b, e)? {
            return Ok(false);
        }
        let n = edge::edgeuses(b, e, None, None)?.len();
        // (a multiple of four: its two lowest bits clear)
        Ok(n >= 4 && n.trailing_zeros() >= 2)
    })
}

/// Counts a B-rep's material regions and enclosed void cavities
/// (`SmApiBrepMaterialCensus`), returned as `(solids, voids)`.
///
/// One walk of `SmBrep::GetRegions`: a region whose `IsVoid()` is nonzero (`TRUE` or
/// `UNSURE`) counts as a void unless it is the infinite region; any other region counts
/// as a solid. A null B-rep (`SM_ERR_INVALID_INPUT`) has no typed equivalent.
///
/// # Errors
///
/// A dangling region on the region list.
pub fn brep_material_census(brep: &Brep) -> Result<(usize, usize)> {
    let mut solids = 0usize;
    let mut voids = 0usize;
    for id in crate::topology::brep::p1::regions(brep, None)? {
        let region = brep.region(id)?;
        if region.is_void() != 0 {
            if !region.is_infinite_region(brep, id) {
                voids += 1;
            }
        } else {
            solids += 1;
        }
    }
    Ok((solids, voids))
}

/// Loose or tight B-rep box (`SmApiBrepBoundingBox`); missing queries are `Unported`.
pub fn brep_bounding_box(k: &Kernel, brep: &Brep, tight: bool) -> Result<Extent3d> {
    if tight {
        crate::query::brep::calculate_tight_bounding_box(k, brep)
    } else {
        qbrep::calculate_bounding_box(k, brep, BoundingBoxOptions::default())
    }
}

/// Not upstream: a box every point of the B-rep lies in, without a solved extremum: the loose
/// box ([`brep_bounding_box`] not tight) widened by the surface box of each face that is linear
/// in one direction ([`crate::query::face::p1::linear_face_surface_box`]). For culling rays, where a
/// box that misses part of a face drops its hits (#30729): the loose box missed such a face where
/// it bulges between interior knots until it took that in itself (#40382).
///
/// # Errors
///
/// Those of [`brep_bounding_box`] and of the faces' surface boxes.
pub fn brep_ray_box(k: &Kernel, brep: &Brep) -> Result<Extent3d> {
    let mut bb = brep_bounding_box(k, brep, false)?;
    for &f in brep.face_list() {
        if let Some(face_box) = crate::query::face::p1::linear_face_surface_box(k, brep, f)? {
            bb = bb.union(&face_box);
        }
    }
    Ok(bb)
}

/// Loose or tight face box (`SmApiFaceBoundingBox`); missing queries are `Unported`.
pub fn face_bounding_box(k: &Kernel, brep: &Brep, face: FaceId, tight: bool) -> Result<Extent3d> {
    if tight {
        brep.face(face)?;
        return crate::query::face::p3::calculate_tight_bounding_box(k, brep, face);
    }
    crate::query::face::p1::calculate_bounding_box(k, brep, face, false)
}

/// The loose box of `face` ([`face_bounding_box`]) grown by the face's tolerance, and at least
/// [`crate::geom::tol::ZONE_TOL_3D`], the zone tolerance the closest-point solve works to (not
/// upstream). A point further than `r` from this box is further than `r` from the face by any
/// distance [`closest_to_members`] measures to it, so the box can rule a face out of a nearest
/// search.
///
/// # Errors
///
/// Those of [`face_bounding_box`]; [`SolidError::NotFound`] for a dangling id.
pub fn face_reach_box(k: &Kernel, brep: &Brep, face: FaceId) -> Result<Extent3d> {
    let mut x = face_bounding_box(k, brep, face, false)?;
    x.expand_absolute(face_reach_tolerance(brep, face)?);
    Ok(x)
}

/// The margin used by [`face_reach_box`], shared with other conservative face bounds.
///
/// # Errors
/// [`SolidError::NotFound`] for a dangling face id.
pub fn face_reach_tolerance(brep: &Brep, face: FaceId) -> Result<f64> {
    Ok(crate::topology::face::tolerance(brep, face)?.max(crate::geom::tol::ZONE_TOL_3D))
}

/// A box no point of face `face` is outside (not upstream): its reach box ([`face_reach_box`]),
/// with the surface's own box where the surface is linear in one direction
/// ([`crate::query::face::p1::linear_face_surface_box`]). Not proved for a face on an offset
/// surface, whose own box moves its base's by the corners of the normals' cone alone.
///
/// # Errors
///
/// Those of the two boxes.
pub fn whole_face_box(k: &Kernel, brep: &Brep, face: FaceId) -> Result<Extent3d> {
    let reach = face_reach_box(k, brep, face)?;
    let surface = crate::query::face::p1::linear_face_surface_box(k, brep, face)?;
    Ok(match surface {
        Some(mut surface) => {
            surface.expand_absolute(crate::geom::tol::ZONE_TOL_3D);
            reach.union(&surface)
        }
        None => reach,
    })
}

/// Whether `point` lies in the material (`Some(true)`) or in a void or outside (`Some(false)`),
/// classified within `tolerance`; `None` for a point on a face, an edge or a vertex, or a
/// classification that fails (not upstream).
pub fn classified_material(
    k: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    point: Point3,
    tolerance: f64,
) -> Option<bool> {
    let pc = classifier
        .point_3d_classify(k, point, tolerance, true)
        .ok()?;
    let Some(EntityRef::Region(region)) = pc.object() else {
        return None;
    };
    crate::mass::integrator::properties::region_material(classifier.brep(), region).ok()
}

/// [`classified_material`] of each of `points` within the B-rep's own zone tolerance (not
/// upstream), neighbours one after the other. `clear` holds for each a distance no face is nearer
/// than: where two points are nearer to each other than their clear distances together, the balls
/// of those round them overlap and hold no face, so the points are on the same side, and the
/// second is not classified.
///
/// # Errors
///
/// A cancellation.
pub fn material_at_points(
    k: &Kernel,
    brep: &Brep,
    points: &[Point3],
    clear: &[f64],
) -> Result<Vec<Option<bool>>> {
    let tolerance = brep_zone_tol_3d(k, brep, SmallTopoType::NormalSize);
    let mut classifier = BrepClassifier::of_brep(brep);
    // The last point whose side is known, its clear distance and its side.
    let mut last: Option<(Point3, f64, bool)> = None;
    let mut out = Vec::new();
    for (&at, &clear) in points.iter().zip(clear) {
        k.check_cancelled(OP)?;
        let near = last.filter(|(q, d, _)| at.distance(*q) < d + clear);
        let side = match near {
            Some((_, _, side)) => Some(side),
            None => classified_material(k, &mut classifier, at, tolerance),
        };
        if let Some(side) = side {
            last = Some((at, clear, side));
        }
        out.push(side);
    }
    // (a stop inside the last classification reads as no answer about its point)
    k.check_cancelled(OP)?;
    Ok(out)
}

/// A cylinder band from the built surface, enclosing its boundary witnesses too.
/// Unproved curves or nonanalytic surfaces supply no bound.
///
/// # Errors
/// Those of the topology queries and certified curve residual bound.
pub fn face_cylinder_band(
    brep: &Brep,
    face: FaceId,
    tol: f64,
) -> Result<Option<cad_geom::cylinder::RadiusBand>> {
    use crate::surface::implicit::{curve_off_bound, AnalyticSupport};
    use cad_geom::interval::Interval as I;
    let Some(surface) = crate::topology::face::surface(brep, face)? else {
        return Ok(None);
    };
    let Some(support @ AnalyticSupport::Cylinder { placement, radius }) =
        AnalyticSupport::of(surface)
    else {
        return Ok(None);
    };
    let array = |p: Vec3| [p.x, p.y, p.z];
    let origin = array(placement.origin());
    let axis = array(placement.x_axis().cross(placement.y_axis()));
    let mut boundary = 0.0_f64;
    for e in crate::topology::face::p4::edges(brep, face, None, false, None)? {
        let Some(curve) = edge::curve(brep, e)? else {
            return Ok(None);
        };
        let Some(form) = curve.b_spline_base() else {
            return Ok(None);
        };
        let Some(bound) = curve_off_bound(form, &support.implicit())? else {
            return Ok(None);
        };
        let tolerance = edge::tolerance(brep, e)?;
        if !tolerance.is_finite() || tolerance < 0.0 {
            return Ok(None);
        }
        boundary = boundary.max(bound).max(tolerance);
    }
    for vertex in crate::topology::face::p4::vertices(brep, face, None, false, None)? {
        let p = array(crate::topology::vertex::point(brep, vertex)?);
        let Some(d) = cad_geom::cylinder::box_axis_distances(origin, axis, p, p) else {
            return Ok(None);
        };
        let off = d.sub(I::point(radius));
        let tolerance = crate::topology::vertex::tolerance(brep, vertex)?;
        if !tolerance.is_finite() || tolerance < 0.0 {
            return Ok(None);
        }
        boundary = boundary.max(off.lo.abs()).max(off.hi.abs()).max(tolerance);
    }
    let reach = face_reach_tolerance(brep, face)?;
    if !tol.is_finite() || tol < 0.0 || !reach.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return Ok(None);
    }
    let margin = I::point(tol).add(I::point(reach)).add(I::point(boundary));
    let range = I::point(radius).add(I {
        lo: -margin.hi,
        hi: margin.hi,
    });
    Ok(range.is_finite().then_some(cad_geom::cylinder::RadiusBand {
        origin,
        axis,
        range,
    }))
}

/// [`face_reach_box`] made from the face's tight box: it costs more to make, and it does not
/// reach past a turned circle as far as the control points do (not upstream).
///
/// # Errors
///
/// As [`face_reach_box`].
pub fn face_tight_reach_box(k: &Kernel, brep: &Brep, face: FaceId) -> Result<Extent3d> {
    let mut x = face_bounding_box(k, brep, face, true)?;
    x.expand_absolute(
        crate::topology::face::tolerance(brep, face)?.max(crate::geom::tol::ZONE_TOL_3D),
    );
    Ok(x)
}

/// Interior face point (`SmApiFaceInternalPoint`). The face's line classifications run
/// on `brep` in place, so the lazy edits upstream's `const` query makes (UV trim
/// curves, gap caches, tolerance growth) stay on it. Errors from the face query
/// propagate, including explicit deferrals of its unfinished dependencies.
pub fn face_internal_point(k: &Kernel, brep: &mut Brep, face: FaceId) -> Result<Point3> {
    face::calculate_an_internal_point(k, brep, face)
}

/// How many times [`material_points`] shortens its step under a face before giving that face up.
const MATERIAL_STEP_ROUNDS: usize = 6;

/// Points strictly inside the material of `brep`, at most one under each face, from at most
/// `max` faces spread evenly over its face list (not upstream). From a face's interior point
/// ([`face_internal_point`]) the probe steps along the face's normal there, to either side, and
/// keeps the first point that classifies in a material region. The first step is a hundredth of
/// the body box's diagonal (at least four times the body's zone tolerance, so a small or
/// high-tolerance body still tries a step strictly outside its boundary zone); each round that
/// finds no material tries a quarter as far (a thin wall), clamped at that tolerance floor.
/// Unlike points taken from the body's box (its centre, its quarters), these lie in the material
/// of a hollow body too: a tube, a shell, a ring. A face whose point, normal or classification
/// fails gives none.
///
/// # Errors
///
/// [`QueryFailure::BrepWithoutFaces`]; those of the body's box; unported dependencies,
/// cancellation and preparation requests ([`ignored`]).
pub fn material_points(k: &Kernel, brep: &mut Brep, max: usize) -> Result<Vec<Point3>> {
    let faces = get_faces(brep)?;
    if max == 0 {
        return Ok(Vec::new());
    }
    // Every `stride`-th face, `stride` the least that leaves at most `max` of them: the length
    // over `max`, rounded up (`max` is not zero here).
    let extra = usize::from(faces.len().checked_rem(max).is_some_and(|rest| rest > 0));
    let stride = faces
        .len()
        .checked_div(max)
        .map_or(1, |whole| whole.saturating_add(extra))
        .max(1);
    let tol = brep_zone_tol_3d(k, brep, SmallTopoType::NormalSize);
    let first = 0.01 * brep_bounding_box(k, brep, false)?.size().length();
    let mut probes = Vec::new();
    for (_, &f) in faces
        .iter()
        .enumerate()
        .filter(|(i, _)| i.checked_rem(stride) == Some(0))
    {
        k.check_cancelled(OP)?;
        let Some(p) = ignored(face_internal_point(k, brep, f))? else {
            continue;
        };
        let Some(fu) = face::upward_faceuse(brep, f)? else {
            continue;
        };
        let within = face::tolerance(brep, f)?.max(tol);
        if let Some(Some(n)) = ignored(face_normal_at_point(k, brep, f, p, within, fu))? {
            probes.push((p, n.value));
        }
    }
    let mut classifier = BrepClassifier::of_brep(brep);
    let mut out = Vec::new();
    for (p, n) in probes {
        k.check_cancelled(OP)?;
        if let Some(q) = material_step(k, &mut classifier, tol, (p, n), first)? {
            out.push(q);
        }
    }
    Ok(out)
}

/// Points on the faces of a body, each with the area of its face it stands for ([`area_samples`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AreaSamples {
    /// The spacing the points were placed at: the one asked for, or coarser, so that there are
    /// about as many points as asked for at most.
    pub spacing: f64,
    /// Each point with its face and the area of the face it stands for, face by face in the
    /// body's face order.
    pub points: Vec<(FaceId, Point3, f64)>,
    /// The faces that gave no point: a face without an oriented use or a finite parameter box,
    /// or one a line or a point of which the kernel could not classify or evaluate.
    pub unsampled: Vec<FaceId>,
    /// Where the next part starts; `None` after the last one.
    pub next: Option<AreaPlace>,
}

/// A place among the points of [`area_samples`]: a strip of a face.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AreaPlace {
    /// The face, by its place in the body's face order.
    pub face: usize,
    /// The strip of the face.
    pub strip: u32,
}

/// The part of a body's points [`area_samples`] gives in one call, so that a caller need not hold
/// millions of them at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaPart {
    /// Where it starts: at the first face, or at the last part's [`AreaSamples::next`].
    pub from: AreaPlace,
    /// It ends at the first strip after this many points (at least one).
    pub about: usize,
}

impl AreaPart {
    /// All the points in one part.
    pub const ALL: Self = Self {
        from: AreaPlace { face: 0, strip: 0 },
        about: usize::MAX,
    };
}

/// The most times [`area_samples`] coarsens its spacing to keep within the points asked for.
const AREA_SPACING_ROUNDS: usize = 40;

/// Points on every face of `brep`, about `spacing` apart, each with the area of its face it
/// stands for (not upstream): each face is opened on its upward use
/// ([`TrimmedFace`](crate::topology::face::p4::TrimmedFace)), its parameter box cut into pieces
/// about `spacing` long on the surface either way, by the lengths
/// [`TrimmedFace::parameter_lengths`](crate::topology::face::p4::TrimmedFace::parameter_lengths)
/// estimates from samples (a sampling choice, not a bound), and the middle of each piece inside
/// the trims taken with its area by the midpoint rule
/// ([`TrimmedFace::area_samples`](crate::topology::face::p4::TrimmedFace::area_samples)). Where
/// that cutting would give more than `max` pieces, the spacing grows until it gives at most
/// `max`, or until it is as long as the longest face, where each face is one piece. A line
/// across a face gives one point more than its share for each further span its trims cut it
/// into, and every face that can be sampled gives at least one point. The points of its trims
/// come too, standing for no area (outside the count of `max`), so that the edges where faces
/// meet and the vertices are read. Every point is the surface's own,
/// evaluated at its parameters, not a point of a mesh. A face that cannot be opened, cut or
/// evaluated gives none and is listed in [`AreaSamples::unsampled`].
///
/// The points of `part` of the body, with where the next part starts: the parts of one `spacing`
/// and `max` together give the points [`AreaPart::ALL`] gives, in the same order. (A face that
/// fails in a later part than its first is listed there, its points of the parts before given.)
///
/// # Errors
///
/// [`QueryFailure::BrepWithoutFaces`]; unported dependencies, cancellation, preparation requests
/// and port defects ([`crate::error::native_failure`]). A spacing that is not a length above zero
/// is read as the longest face's length, and a `max` of zero as room for one piece a face: the
/// callers refuse both first (solidcore-ops' `Body::area_samples`).
pub fn area_samples(
    k: &Kernel,
    brep: &mut Brep,
    spacing: f64,
    max: usize,
    part: AreaPart,
) -> Result<AreaSamples> {
    use crate::topology::face::p4::TrimmedFace;
    let faces = get_faces(brep)?;
    // Each face's lengths across u and v, none for a face that cannot be opened or evaluated.
    let mut lengths = Vec::new();
    for &f in &faces {
        k.check_cancelled(OP)?;
        let measured = match face::upward_faceuse(brep, f)? {
            Some(fu) => unsampled_or(
                TrimmedFace::new(k, brep, f, fu)
                    .and_then(TrimmedFace::with_rectangle)
                    .and_then(|face| face.parameter_lengths()),
            )?,
            None => None,
        };
        lengths.push(measured);
    }
    let pieces = |length: f64, h: f64| (length / h).ceil().max(1.0).min(f64::from(u32::MAX));
    let total = |h: f64| -> f64 {
        lengths
            .iter()
            .flatten()
            .map(|[lu, lv]| pieces(*lu, h) * pieces(*lv, h))
            .sum()
    };
    let most = max as f64;
    // At a spacing as long as the longest face, every face is one piece: the spacing never needs
    // to grow past it.
    let longest = lengths
        .iter()
        .flatten()
        .flatten()
        .fold(0.0f64, |a, l| a.max(*l));
    // A face lu by lv long needs at least lu lv / h² pieces: the spacing at which the faces' sum
    // of those reaches `most` is where the search starts, never below the one asked for.
    let least: f64 = lengths.iter().flatten().map(|[lu, lv]| lu * lv).sum();
    // A spacing that is no length above zero asks for nothing finer than one piece a face.
    let spacing = if spacing.is_finite() && spacing > 0.0 {
        spacing
    } else {
        longest
    };
    let mut h = spacing.max((least / most).sqrt()).min(longest.max(spacing));
    for _ in 0..AREA_SPACING_ROUNDS {
        let n = total(h);
        if n <= most || h >= longest {
            break;
        }
        h = (h * (n / most).sqrt() * 1.02).min(longest);
    }
    let (mut points, mut unsampled, mut next) = (Vec::new(), Vec::new(), None);
    let about = part.about.max(1);
    for (at, (&f, measured)) in faces.iter().zip(&lengths).enumerate().skip(part.from.face) {
        k.check_cancelled(OP)?;
        if points.len() >= about {
            next = Some(AreaPlace { face: at, strip: 0 });
            break;
        }
        let first = if at == part.from.face {
            part.from.strip
        } else {
            0
        };
        let room = about - points.len();
        let made = match (measured, face::upward_faceuse(brep, f)?) {
            (Some([lu, lv]), Some(fu)) => {
                let counts = [pieces(*lu, h) as u32, pieces(*lv, h) as u32];
                unsampled_or(
                    TrimmedFace::new(k, brep, f, fu)
                        .and_then(TrimmedFace::with_rectangle)
                        .and_then(|mut face| face.area_samples(counts, first, room)),
                )?
            }
            _ => None,
        };
        match made {
            // (past its first strip the face has given points in the part before)
            Some((made, strip)) if first > 0 || !made.is_empty() => {
                points.extend(made.into_iter().map(|(p, area)| (f, p, area)));
                next = strip.map(|strip| AreaPlace { face: at, strip });
            }
            _ => unsampled.push(f),
        }
        if next.is_some() {
            break;
        }
    }
    Ok(AreaSamples {
        spacing: h,
        points,
        unsampled,
        next,
    })
}

/// A face's answer for [`area_samples`]: `None` (the face is unsampled) where the kernel cannot
/// open, cut or evaluate it, its trims among them ([`SolidError::FaceTrimsUnavailable`]); the
/// errors that are no answer about the face propagate ([`crate::error::native_failure`]):
/// cancellation, an exhausted budget, an unported step, a port defect, a stale id.
fn unsampled_or<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Err(SolidError::FaceTrimsUnavailable { .. }) => Ok(None),
        r => crate::error::native_failure(r),
    }
}

/// The first point of [`material_points`]' probe from `p` along `n` (either way) that lies in a
/// material region of the classifier's body, the step starting at `first` (at least `4 * tol`).
fn material_step(
    k: &Kernel,
    classifier: &mut BrepClassifier<'_, '_>,
    tol: f64,
    (p, n): (Point3, Vec3),
    first: f64,
) -> Result<Option<Point3>> {
    let min_step = 4.0 * tol;
    if !(min_step.is_finite() && min_step > 0.0) {
        return Ok(None);
    }
    let mut step = if first.is_finite() && first > min_step {
        first
    } else {
        min_step
    };
    for _ in 0..MATERIAL_STEP_ROUNDS {
        for q in [p - n * step, p + n * step] {
            let Some(pc) = ignored(classifier.point_3d_classify(k, q, tol, true))? else {
                continue;
            };
            let (PointClassType::Region, Some(EntityRef::Region(region))) =
                (pc.point_class(), pc.object())
            else {
                continue;
            };
            let material = ignored(crate::mass::integrator::properties::region_material(
                classifier.brep(),
                region,
            ))?;
            if material == Some(true) {
                return Ok(Some(q));
            }
        }
        if step <= min_step {
            break;
        }
        step = (step * 0.25).max(min_step);
    }
    Ok(None)
}

/// Trim-aware UV classification (`SmApiFaceClassifyUV`), preserving the face
/// classifier's vertex tests, loop containment and default classification tolerance.
pub fn face_classify_uv(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
    uv: Point2,
) -> Result<PointClassType> {
    let source_tolerance = brep.face(face)?.tolerance;
    let tolerance = crate::geom::tol::zone_tol3d(k, crate::geom::tol::USE_DEFAULT);
    let mut classification = PointClassification::new(tolerance);
    crate::query::face::p2::point_classify(
        k,
        brep,
        face,
        uv,
        &mut classification,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: source_tolerance,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(classification.point_class())
}

/// Trim-aware closest point on one face (`SmApiFaceClosestPoint`), the face's B-rep
/// held in `breps`. Shape construction and solver errors propagate.
pub fn face_closest_point<O: SolutionObject>(
    k: &mut Kernel,
    breps: &dyn BrepStore,
    objects: &dyn TopologyObjects<O>,
    face: FaceKey,
    point: Point3,
) -> Result<ClosestPoint> {
    let shape = Shape::new(k, breps, &[], &[face], &[], &[])?;
    face_closest_point_in_shape(k, &shape, objects, face, point)
}

/// [`face_closest_point`] on the face's shape already made (`SmShape` of the face):
/// the solve may then read the face's B-rep through `objects` mutably (face caches
/// and UV trim curves made on demand).
///
/// # Errors
///
/// Those of the solver and of the solution point.
pub fn face_closest_point_in_shape<O: SolutionObject>(
    k: &Kernel,
    shape: &Shape,
    objects: &dyn TopologyObjects<O>,
    face: FaceKey,
    point: Point3,
) -> Result<ClosestPoint> {
    let solution = face_point_solution(k, shape, objects, face, point, None)?
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?;
    Ok(ClosestPoint {
        point: solution_point(k, objects, &solution, 0)?,
        distance: solution.start.solution_value,
    })
}

/// The solution [`face_closest_point_in_shape`] reads its point and distance from. With `known`,
/// a distance the face is known to come within, the solve passes over what is further than that
/// (by more than its tolerance) from the start: `None` then says the face holds nothing nearer.
fn face_point_solution<O: SolutionObject>(
    k: &Kernel,
    shape: &Shape,
    objects: &dyn TopologyObjects<O>,
    face: FaceKey,
    point: Point3,
    known: Option<f64>,
) -> Result<Option<Solution<O>>> {
    let mut options = solve_options(k, SolutionRequested::Single);
    options.tolerance_3d =
        objects.face_tolerance(objects.shape_member_object(ShapeMember::Face(face))?)?;
    if let Some(d) = known {
        options.best_answer_so_far_sq = d * d;
    }
    let solutions = TopologySolver::shape_point_solve(k, objects, shape, point, options)?;
    Ok(solutions.as_slice().first().copied())
}

/// The parameters of `surface` in `domain` where it comes within `within` of `point`, with the
/// distance, by a few steps along its tangent planes from `start` (not upstream): for a point on
/// the surface near one there, for which [`Surface::local_point_solve`]'s full minimum is not
/// needed. `None` where the steps do not get there.
fn point_on_surface_near(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    start: Point2,
    within: f64,
) -> Result<Option<(f64, Point2)>> {
    /// Steps taken at most: from a neighbour each squares the error, so more do not help.
    const STEPS: usize = 8;
    let mut uv = domain.clamp_point(start);
    for _ in 0..STEPS {
        let (at, du, dv) = surface.evaluate_1st_derivatives(k, uv, true, true)?;
        let off = point - at;
        if off.length() <= within {
            return Ok(Some((off.length(), uv)));
        }
        let (a, b, c) = (du.dot(du), du.dot(dv), dv.dot(dv));
        let det = a * c - b * b;
        // (a singular point, or a derivative that is no number)
        if det.is_nan() || det <= 0.0 {
            return Ok(None);
        }
        let (x, y) = (off.dot(du), off.dot(dv));
        let step = Vec2::new((c * x - b * y) / det, (a * y - b * x) / det);
        uv = domain.clamp_point(uv + step);
    }
    Ok(None)
}

/// The distance from `point` to a point of face `n` and that point's parameters, by a local solve
/// from `start` (not upstream): `Some` only for a point of the face, so the face comes at least
/// that near, though it may come nearer elsewhere. That is a point in its rectangle, for a face
/// trimmed to a rectangle of its parameters, else one inside its trims, away from its edges: on a
/// plane also one nearer to a point known to be inside than any edge is (`at.clear`, kept for the
/// next point). `None` says nothing about the face. Where the last point lay on the face, `point`
/// is looked for on it first, within `slack` ([`point_on_surface_near`]).
fn face_point_near<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    id: BrepId,
    n: &NearFace,
    point: Point3,
    slack: f64,
    at: &mut Follow,
) -> Result<Option<(f64, Point2)>> {
    let Some(start) = at.start else {
        return Ok(None);
    };
    let face = objects.shape_member_object(ShapeMember::Face((id, n.face)))?;
    let surface = objects.surface(objects.face_surface(face)?)?;
    let domain = n
        .rectangle
        .map_or_else(|| objects.face_uv_domain(face), Ok)?;
    let there = if at.on {
        point_on_surface_near(k, surface, &domain, point, start, slack)?
    } else {
        None
    };
    let (distance, uv) = if let Some(there) = there {
        there
    } else {
        let op = SolverOperation::Minimize;
        let solved = surface.local_point_solve::<NoObject>(k, &domain, op, point, start)?;
        if !solved.found {
            return Ok(None);
        }
        let end = &solved.solution.start;
        let uv = Point2::new(end.param(0)?, end.param(1)?);
        (point.distance(surface.evaluate_point(k, uv)?), uv)
    };
    if !(distance.is_finite() && domain.contains_point(uv, 0.0)) {
        return Ok(None);
    }
    if n.rectangle.is_some() {
        return Ok(Some((distance, uv)));
    }
    let foot = match n.edges {
        Some(_) => surface.evaluate_point(k, uv)?,
        None => Point3::UNDEF,
    };
    if at
        .clear
        .is_some_and(|(inside, by)| foot.distance(inside) < by)
    {
        return Ok(Some((distance, uv)));
    }
    let tol = crate::geom::tol::ZONE_TOL_3D;
    let class = objects
        .classify_face_point(k, face, uv, tol, true, false)
        .transpose()?;
    if class != Some(PointClassType::Face.code()) {
        return Ok(None);
    }
    if let Some(edges) = &n.edges {
        let foot_box = Extent3d::from_point(foot);
        let by = edges
            .iter()
            .map(|x| foot_box.min_distance(x))
            .fold(f64::INFINITY, f64::min);
        at.clear = Some((foot, by));
    }
    Ok(Some((distance, uv)))
}

/// The edges of face `n`, whose own shape is `shape`, where they hold its nearest point to `point`
/// (not upstream): the surface has no least distance but the one at its foot, and the face does
/// not reach there. `None` where that is not shown.
fn foot_off_face<'n, O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    face: FaceKey,
    n: &'n NearFace,
    shape: &Shape,
    point: Point3,
) -> Result<Option<&'n Shape>> {
    /// The most places kept.
    const KEPT: usize = 64;
    let Some((band, rim)) = n.band.as_ref().zip(n.rim.as_ref()).filter(|_| n.bounded) else {
        return Ok(None);
    };
    let foot = band.foot(point);
    let mut feet = n.feet.take();
    let told = feet.iter().find(|(at, by, _)| at.distance(foot) < *by);
    let on = if let Some((_, _, on)) = told {
        *on
    } else {
        let within = Some(band.tolerance);
        let on = face_point_solution(k, shape, objects, face, foot, within)?.is_some();
        let to_rim = face_point_solution(k, rim, objects, face, foot, None)?;
        let by = to_rim.map_or(0.0, |s| s.start.solution_value) - 2.0 * band.tolerance;
        if by > 0.0 {
            if feet.len() >= KEPT {
                feet.pop_front();
            }
            feet.push_back((foot, by, on));
        }
        on
    };
    n.feet.set(feet);
    Ok((!on).then_some(rim))
}

/// The nearest point of face `n` on a round surface to `point`, if it is that of the whole surface
/// and no further than `most` (not upstream): with `most` the least the face can be from the point,
/// it is told without a search of the face. A point near an axis or a middle is almost as far from
/// all of the face, so that a solve from a place near by comes to no end there.
fn face_point_round<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    id: BrepId,
    n: &NearFace,
    (point, start): (Point3, Option<Point2>),
    most: f64,
) -> Result<Option<(f64, Point2)>> {
    /// How near to the foot, itself on the surface, its parameters have to be.
    const WITHIN: f64 = 1e-9;
    /// Where on the face's domain to look from.
    const FROM: [[f64; 2]; 4] = [[0.5, 0.5], [0.2, 0.3], [0.8, 0.3], [0.4, 0.8]];
    let Some(foot) = n.band.as_ref().map(|b| b.foot(point)) else {
        return Ok(None);
    };
    let face = objects.shape_member_object(ShapeMember::Face((id, n.face)))?;
    let surface = objects.surface(objects.face_surface(face)?)?;
    let domain = n
        .rectangle
        .map_or_else(|| objects.face_uv_domain(face), Ok)?;
    let (low, size) = (domain.min(), domain.size());
    let from = FROM.map(|[u, v]| Point2::new(low.x + u * size.x, low.y + v * size.y));
    for start in start.into_iter().chain(from) {
        let mut at = Follow {
            start: Some(start),
            on: true,
            ..Follow::default()
        };
        if let Some((_, uv)) = face_point_near(k, objects, id, n, foot, WITHIN, &mut at)? {
            let distance = point.distance(surface.evaluate_point(k, uv)?);
            if distance <= most {
                return Ok(Some((distance, uv)));
            }
        }
    }
    Ok(None)
}

/// A copy of edge `id`'s curve with the edge's own interval of it (not upstream): the curve to
/// measure as a [`Probe::Curve`] against faces and edges of this or another B-rep.
///
/// # Errors
///
/// [`QueryFailure::EdgeWithoutCurve`] for an edge without a curve; a dangling edge; those of the
/// copy.
pub fn edge_curve_copy(k: &Kernel, brep: &Brep, id: EdgeId) -> Result<(Curve, Extent1d)> {
    let edge = brep.edge(id)?;
    let curve = edge.curve.as_ref().ok_or_else(|| {
        crate::error::Failure::new(OP, QueryFailure::EdgeWithoutCurve)
            .with_status(crate::error::SM_ERR)
            .into_error()
    })?;
    Ok((curve.copy(k)?, edge.interval))
}

/// What [`closest_to_members`] measures from: a curve over an interval (an edge's curve over the
/// edge's own interval, taken from any B-rep), or a point.
#[derive(Debug, Clone, Copy)]
pub enum Probe<'c> {
    /// A curve over `interval`; the minimum is sought over that interval only, its ends included.
    Curve {
        /// The curve.
        curve: &'c Curve,
        /// The stretch of it measured.
        interval: Extent1d,
    },
    /// A point.
    Point(Point3),
}

/// The closest points of selected exact geometry ([`closest_to_members`],
/// [`closest_between_faces`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MembersClosest {
    /// The distance the solver reached between the two points.
    pub distance: f64,
    /// The point of the probe, or the first set of trimmed faces.
    pub on_probe: Point3,
    /// The point of the faces (as they are trimmed) and edges (over their intervals).
    pub on_members: Point3,
    /// How much nearer than `distance` a curve probe and edges could still be: 0 where that is
    /// proved to 1e-6, infinite where nothing is known. Always 0 for a point probe and where faces
    /// are measured, whose solves are not proved.
    pub unproved: f64,
}

/// The closest points of `probe` and the faces `faces` (as they are trimmed, their edges and
/// vertices included) and edges `edges` (over their own intervals, their vertices included) of
/// B-rep `brep`, known as `id` (not upstream): the kernel's own minimum-distance solve on the
/// exact geometry (`ShapeCurveSolve` or `ShapePointSolve` of the members' shape), never on a
/// tessellation. A curve's minimum against an edge is the curve/curve global solve over both
/// intervals, so the closest point of an arc lies inside the arc, or at one of its ends when the
/// curves come nearest past it. The probe's point is the probe curve's at the solution's
/// parameter; the members' point is the solution's point on the member it names.
///
/// # Errors
///
/// [`QueryFailure::NoClosestPoint`] when the solve finds no closest points,
/// [`QueryFailure::ClosestPointNotEvaluated`] when a point does not evaluate; those of the
/// shape, the solver and the solution point.
pub fn closest_to_members(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    faces: &[FaceId],
    edges: &[EdgeId],
    probe: Probe<'_>,
) -> Result<MembersClosest> {
    let face_keys: Vec<FaceKey> = faces.iter().map(|f| (id, *f)).collect();
    let edge_keys: Vec<_> = edges.iter().map(|e| (id, *e)).collect();
    let shape = Shape::new(k, &(id, &*brep), &[], &face_keys, &edge_keys, &[])?;
    let query = qbrep::BrepQuery::of_brep(brep);
    let identity = query.effective_identity();
    let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
    let k = &*k;
    let options = solve_options(k, SolutionRequested::Single);
    let (solutions, member) = match probe {
        Probe::Curve { curve, interval } => {
            // The probe curve belongs to no B-rep the objects hold: a handle of its own kind.
            let handle = CacheObject::Other(ObjectRef {
                type_code: BSPLINE_CURVE_TYPE,
                key: ObjectKey(0),
            });
            let solutions = TopologySolver::shape_curve_solve(
                k,
                &objects,
                &shape,
                CurveRef { curve, handle },
                &interval,
                options,
            )?;
            (solutions, 1)
        }
        Probe::Point(point) => (
            TopologySolver::shape_point_solve(k, &objects, &shape, point, options)?,
            0,
        ),
    };
    let mut closest = first_members_closest(k, &objects, &solutions, member, probe)?;
    if faces.is_empty() {
        let bound = solutions.least_unproved().unwrap_or(closest.distance);
        let below = closest.distance - bound.max(0.0);
        if below > crate::curve::curve::closest_pair::PROVED_WITHIN {
            closest.unproved = if bound < 0.0 { f64::INFINITY } else { below };
        }
    }
    Ok(closest)
}

/// [`closest_to_members`] of each of `points` and `faces` (not upstream): the faces' shape and the
/// search objects are made once for all the points, where a call a point makes them again each time.
/// Each point has its own answer: an error of its solve (no closest point, a point that does not
/// evaluate) is that point's and leaves the others measured. A stop is never a point's: it ends
/// the call at the point it comes at, and no later point is solved.
///
/// # Errors
///
/// Those of the shape and the search objects; [`crate::SolidError::Cancelled`] (or the fuel
/// running out) when the kernel's token stops a point's solve.
pub fn closest_to_points(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    faces: &[FaceId],
    points: &[Point3],
) -> Result<Vec<Result<MembersClosest>>> {
    let face_keys: Vec<FaceKey> = faces.iter().map(|f| (id, *f)).collect();
    let shape = Shape::new(k, &(id, &*brep), &[], &face_keys, &[], &[])?;
    solve_each(k, brep, points.iter().map(|&point| (&shape, point)))
}

/// [`closest_to_members`] of each pair of `pairs`, its point against its one face (not upstream):
/// the search objects, which read the whole B-rep, are made once for all the pairs, where a call
/// a pair makes them again each time, so many faces of one body cost its size once and not once a
/// face. Answers and errors are each pair's own, as in [`closest_to_points`].
///
/// # Errors
///
/// As [`closest_to_points`].
pub fn closest_on_faces(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    pairs: &[(FaceId, Point3)],
) -> Result<Vec<Result<MembersClosest>>> {
    let mut shapes = Vec::new();
    for &(face, point) in pairs {
        k.check_cancelled(OP)?;
        let shape = Shape::new(k, &(id, &*brep), &[], &[(id, face)], &[], &[])?;
        shapes.push((shape, point));
    }
    solve_each(k, brep, shapes.iter().map(|(shape, point)| (shape, *point)))
}

/// The closest points of each shape of `brep` and its point, over one set of search objects.
fn solve_each<'s>(
    k: &Kernel,
    brep: &mut Brep,
    probes: impl Iterator<Item = (&'s Shape, Point3)>,
) -> Result<Vec<Result<MembersClosest>>> {
    let query = qbrep::BrepQuery::of_brep(brep);
    let identity = query.effective_identity();
    let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
    let mut found = Vec::new();
    for (shape, point) in probes {
        let options = solve_options(k, SolutionRequested::Single);
        let one = TopologySolver::shape_point_solve(k, &objects, shape, point, options).and_then(
            |solutions| first_members_closest(k, &objects, &solutions, 0, Probe::Point(point)),
        );
        match one {
            // (a stop is the caller's, not this point's: the points after it are not solved)
            Err(e) if e.is_cancelled() => return Err(e),
            one => found.push(one),
        }
    }
    Ok(found)
}

/// The closest points of a probe-against-shape solve's first solution: the probe's point (the
/// probe curve's at the solution's parameter) and the members' point, on the solution's object
/// at slot `member` (after the probe curve's, whose one parameter comes first; a point probe
/// has neither).
fn first_members_closest<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    solutions: &SolutionArray<O>,
    member: usize,
    probe: Probe<'_>,
) -> Result<MembersClosest> {
    let solution = solutions
        .as_slice()
        .first()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?;
    let on_probe = match probe {
        Probe::Curve { curve, .. } => curve.evaluate_point(k, solution.start.param(0)?)?,
        Probe::Point(point) => point,
    };
    // The members' point: the solution's object after the probe, whose parameters follow the
    // probe curve's one (a point probe has none). The probe curve's handle is of no kind the
    // solution's own point extraction counts, so the offset is given here.
    let object = solution
        .objects
        .get(member)
        .copied()
        .flatten()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::Defect { why: "a solution of the probe-against-shape solve names the probe's object (a curve probe's) and then the member's, so the member's slot is filled" }))?;
    let first_parameter = member; // the probe curve's one parameter comes first
    let on_members = object_point(k, objects, object, solution, first_parameter)?;
    let evaluated =
        |p: Point3| !p.is_undef() && p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !(evaluated(on_probe) && evaluated(on_members)) {
        return Err(SolidError::query(
            OP,
            QueryFailure::ClosestPointNotEvaluated,
        ));
    }
    Ok(MembersClosest {
        distance: solution.start.solution_value,
        on_probe,
        on_members,
        unproved: 0.0,
    })
}

/// How finely [`face_point_clear_of_edges`] narrows a stretch between a point too near the
/// face's edges and one clear of them while it looks for the ways into the face: to this share
/// of the margin. The way in it reads there is square to the edge however far past the margin
/// the point lies, so only the answer itself is narrowed further, to a double's precision.
const CLEAR_POINT_SHARE: f64 = 0.125;

/// A point of face `face` of B-rep `brep` (known as `id`) near `near` that keeps clear of the
/// face's edges, so a pick there finds the face alone (not upstream): the nearest such point past
/// a straight or smoothly curved edge or a corner where two edges meet square, a clear point
/// toward the face's inside past other corners. Clear means at least a margin from every edge of
/// the face except its seams (which run between two sides of the face itself): `reach`, capped at
/// half the clearance of the roomiest of the face's interior samples
/// ([`face::interior_line_samples`], the middle of each interior interval of the face's
/// constant-V and constant-U lines), so a face narrower than twice `reach` still has room. All on
/// the exact surface, trims and edges ([`closest_to_members`]), never a tessellation. A sample
/// whose clearance has no answer is left out.
///
/// The face's point nearest `near` when that is clear; else, from it toward the nearest clear
/// sample, each step dropped back onto the face, the stretch is halved until it is no longer than
/// [`CLEAR_POINT_SHARE`] of the margin, which gives a clear point `c`. The way from `c`'s nearest
/// edge point to `c` runs into the face square to that edge; the same search from the face's
/// point nearest `near` toward twice that way in from it, to a double's precision, gives the
/// point the margin in from the edge straight across from the pick (a straight or smoothly
/// curved edge). When that far point is not clear (a corner between edges), the clear point on
/// the way from it to `c` gives the second edge's way in, and the search runs from the pick
/// along both ways in, each by twice the margin the pick still lacks from its edge; when that
/// point is not clear either, the clear point on the way from the pick to `c` is the answer.
/// `None` when no point of the face is clear of its edges.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `reach` that is not finite and positive; those of
/// [`closest_to_members`], the face's topology and its interior samples.
pub fn face_point_clear_of_edges(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    face_id: FaceId,
    near: Point3,
    reach: f64,
) -> Result<Option<Point3>> {
    if !(reach.is_finite() && reach > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a clear point's reach is finite and positive",
        ));
    }
    let mut edges = Vec::new();
    for e in crate::topology::topology_traverser::face_edges(brep, face_id)? {
        if !crate::topology::vertex::is_seam_edge(brep, e)? && !edges.contains(&e) {
            edges.push(e);
        }
    }
    let on_face = |k: &mut Kernel, b: &mut Brep, p: Point3| {
        closest_to_members(k, b, id, &[face_id], &[], Probe::Point(p)).map(|c| c.on_members)
    };
    // The distance from `p` to the face's edges and the edge point nearest it.
    let clearance = |k: &mut Kernel, b: &mut Brep, p: Point3| -> Result<(f64, Point3)> {
        if edges.is_empty() {
            return Ok((f64::INFINITY, p));
        }
        closest_to_members(k, b, id, &[], &edges, Probe::Point(p))
            .map(|c| (c.distance, c.on_members))
    };
    let start = on_face(k, brep, near)?;
    let (at_start, _) = clearance(k, brep, start)?;
    if at_start >= reach {
        return Ok(Some(start));
    }
    let mut samples = Vec::new();
    let mut room = at_start;
    // A sample whose clearance has no answer is left out, so one awkward point of the face does
    // not cost the whole answer; a stop or an unported path still ends the query.
    for s in face::interior_line_samples(k, brep, face_id, 0.5)? {
        let c = match clearance(k, brep, s) {
            Ok((c, _)) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => continue,
        };
        room = room.max(c);
        samples.push((s, c));
    }
    if room.is_nan() || room <= 0.0 {
        return Ok(None);
    }
    let margin = reach.min(0.5 * room);
    if at_start >= margin {
        return Ok(Some(start));
    }
    let Some(sample) = samples
        .iter()
        .filter(|(_, c)| *c >= margin)
        .map(|(s, _)| *s)
        .min_by(|a, b| a.distance(start).total_cmp(&b.distance(start)))
    else {
        return Ok(None);
    };
    // The clear point nearest `outside` (not clear) on the way to `inside` (clear), the stretch
    // halved till it is no longer than `to` (0 for a double's precision). Each halving halves the
    // stretch on a flat face; on a curved one the drop onto the face may lengthen it again, so the
    // halvings stop at a double's precision either way.
    let narrow =
        |k: &mut Kernel, b: &mut Brep, mut outside: Point3, mut inside: Point3, to: f64| {
            for _ in 0..f64::MANTISSA_DIGITS {
                if outside.distance(inside) <= to {
                    break;
                }
                let mid = on_face(k, b, (outside + inside) * 0.5)?;
                if clearance(k, b, mid)?.0 >= margin {
                    inside = mid;
                } else {
                    outside = mid;
                }
            }
            Ok::<_, SolidError>(inside)
        };
    let rough = CLEAR_POINT_SHARE * margin;
    let clear = narrow(k, brep, start, sample, rough)?;
    // From `clear`'s nearest edge point to it is the way into the face, square to that edge; a
    // point twice that far in from `start` is clear past a straight or smoothly curved edge, and
    // the stretch to it crosses the margin straight across from the pick.
    let (_, foot) = clearance(k, brep, clear)?;
    let inward = (clear - foot) * 2.0;
    let across = on_face(k, brep, start + inward)?;
    if clearance(k, brep, across)?.0 >= margin {
        return narrow(k, brep, start, across, 0.0).map(Some);
    }
    // A corner: the point straight across lies too near a second edge. The clear point on the
    // way from it to `clear` gives that edge's way in the same way. Past a square corner the
    // nearest clear point lies, from `start`, along each way in by the margin `start` still
    // lacks from that edge (none when it is that far in already); the stretch to twice that
    // crosses the margin of both edges at once, there.
    let beside = narrow(k, brep, across, clear, rough)?;
    let (_, foot_beside) = clearance(k, brep, beside)?;
    let lacking = |inside: Point3, edge: Point3| {
        (inside - edge)
            .length_and_unit()
            .map(|(_, unit)| unit * (2.0 * (margin - start.distance_along(edge, unit)).max(0.0)))
    };
    let (Some(first), Some(second)) = (lacking(clear, foot), lacking(beside, foot_beside)) else {
        return narrow(k, brep, start, clear, 0.0).map(Some);
    };
    let corner = on_face(k, brep, start + first + second)?;
    if clearance(k, brep, corner)?.0 >= margin {
        return narrow(k, brep, start, corner, 0.0).map(Some);
    }
    narrow(k, brep, start, clear, 0.0).map(Some)
}

/// The minimum distance between two sets of trimmed faces of one B-rep, including their
/// boundary edges and vertices. Both witnesses are evaluated on the exact geometry named by
/// the topology solver's solution; no tessellation supplies a point or limits the search.
///
/// # Errors
/// Those of shape construction and the topology solver; [`QueryFailure::NoClosestPoint`] when
/// there is no solution, [`QueryFailure::ClosestPointNotEvaluated`] when either witness does not
/// evaluate to a finite point.
pub fn closest_between_faces(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    first: &[FaceId],
    second: &[FaceId],
) -> Result<MembersClosest> {
    let first: Vec<FaceKey> = first.iter().map(|f| (id, *f)).collect();
    let second: Vec<FaceKey> = second.iter().map(|f| (id, *f)).collect();
    let first = Shape::new(k, &(id, &*brep), &[], &first, &[], &[])?;
    let second = Shape::new(k, &(id, &*brep), &[], &second, &[], &[])?;
    let query = qbrep::BrepQuery::of_brep(brep);
    let identity = query.effective_identity();
    let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
    let solutions = TopologySolver::shape_shape_solve(
        k,
        &objects,
        &first,
        &second,
        solve_options(k, SolutionRequested::Single),
    )?;
    let solution = solutions
        .as_slice()
        .first()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?;
    let on_probe = solution_point(k, &objects, solution, 0)?;
    let on_members = solution_point(k, &objects, solution, 1)?;
    let distance = solution.start.solution_value;
    let evaluated =
        |p: Point3| !p.is_undef() && p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !(distance.is_finite() && distance >= 0.0 && evaluated(on_probe) && evaluated(on_members)) {
        return Err(SolidError::query(
            OP,
            QueryFailure::ClosestPointNotEvaluated,
        ));
    }
    Ok(MembersClosest {
        distance,
        on_probe,
        on_members,
        unproved: 0.0,
    })
}

/// A forced failure of one step of [`faces_closest_distances_within`], for its own tests: the
/// status paths are not reachable from any geometry the tests can build, so a test asks for the
/// step to fail and checks what the pass answers. Compiled only for tests, so the pass itself
/// carries nothing of it in a release build.
#[cfg(test)]
pub(crate) mod forced {
    use super::{Result, SolidError};
    use std::cell::RefCell;

    thread_local! {
        /// Fail the shape of the face at this index in the pass's `faces`.
        static SHAPE: RefCell<Option<(usize, SolidError)>> = const { RefCell::new(None) };
        /// Fail the solve of this (face index, point index) pair.
        static SOLVE: RefCell<Option<(usize, usize, SolidError)>> = const { RefCell::new(None) };
        /// The solves [`on_solve`] has seen on this thread.
        static SOLVES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The solves counted since the last ask.
    pub(crate) fn take_solves() -> usize {
        SOLVES.with(|c| c.replace(0))
    }

    /// Clears both forced failures when it is dropped, so one test cannot leak into another.
    pub(crate) struct Clear;

    impl Drop for Clear {
        fn drop(&mut self) {
            SHAPE.with(|c| *c.borrow_mut() = None);
            SOLVE.with(|c| *c.borrow_mut() = None);
        }
    }

    /// The shape of face `face` fails with `e` until the guard is dropped.
    pub(crate) fn shape(face: usize, e: SolidError) -> Clear {
        SHAPE.with(|c| *c.borrow_mut() = Some((face, e)));
        Clear
    }

    /// The solve of pair (`face`, `point`) fails with `e` until the guard is dropped.
    pub(crate) fn solve(face: usize, point: usize, e: SolidError) -> Clear {
        SOLVE.with(|c| *c.borrow_mut() = Some((face, point, e)));
        Clear
    }

    /// `r`, or the forced failure of face `face`'s shape.
    pub(crate) fn on_shape<T>(face: usize, r: Result<T>) -> Result<T> {
        match SHAPE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(f, _)| *f == face)
                .map(|(_, e)| e.clone())
        }) {
            Some(e) => Err(e),
            None => r,
        }
    }

    /// `r`, or the forced failure of pair (`face`, `point`)'s solve.
    pub(crate) fn on_solve<T>(face: usize, point: usize, r: Result<T>) -> Result<T> {
        SOLVES.with(|c| c.set(c.get() + 1));
        match SOLVE.with(|c| {
            c.borrow()
                .as_ref()
                .filter(|(f, p, _)| *f == face && *p == point)
                .map(|(_, _, e)| e.clone())
        }) {
            Some(e) => Err(e),
            None => r,
        }
    }
}

/// A pair's answer in [`faces_closest_distances_within`]: `Some` on success, `None` where the
/// kernel answers with a status ([`SolidError::is_status_answer`]), which stands for no answer
/// about that pair and is no failure of the pass. A cancellation, an unported stage, and every
/// error carrying one in its cause chain, fail the call instead of passing for a missing
/// distance. This is the rule `solidcore_ops::Body::face_distances` applies per pair, so the
/// batch answers as it does.
fn status_is_no_answer<T>(r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_status_answer() => Ok(None),
        Err(e) => Err(e),
    }
}

/// The distance from each of `points` to each of `faces` as it is trimmed, face by face in the
/// given order: row `f` holds one entry per point, `None` where the face's shape or the solve
/// answers with a status ([`SolidError::is_status_answer`]: no answer for that pair, which is no
/// failure of the pass), and `None` where no point of face `f` comes within `reach` of that
/// point. A cancellation, an unported stage and every other error fail the whole call.
///
/// Not upstream. A face lies inside its own box ([`face_bounding_box`]), so a point that box does
/// not hold within `reach` is further than `reach` from the face, and the face is not solved on.
/// A caller that keeps only distances within `reach` therefore reads what
/// [`face_closest_point_in_shape`] gives face by face, including the nearest face to each point
/// whenever that distance is within `reach`. The box is the kernel's own, never an approximation
/// of the face.
///
/// The faces' shapes are made while the B-rep can be read, then the solver's objects once for the
/// whole pass, where a caller looping [`face_closest_point`] makes both again for every face.
///
/// # Errors
///
/// [`QueryFailure::InvalidReach`] for a `reach` that is not finite and at least zero; those of the
/// boxes, the shapes, the solver and the solution point.
pub fn faces_closest_distances_within(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    faces: &[FaceId],
    points: &[Point3],
    reach: f64,
) -> Result<Vec<Vec<Option<f64>>>> {
    if !reach.is_finite() || reach < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    // The points each face can reach, and that face's shape, while the B-rep is still readable:
    // the solver's objects below hold it for the rest of the pass.
    let mut work = Vec::new();
    for (fi, face) in faces.iter().enumerate() {
        let box3 = face_bounding_box(&*k, brep, *face, false)?;
        let near: Vec<usize> = points
            .iter()
            .enumerate()
            .filter(|(_, p)| box3.contains_point(**p, reach))
            .map(|(j, _)| j)
            .collect();
        let shape = if near.is_empty() {
            None
        } else {
            let made = Shape::new(k, &(id, &*brep), &[], &[(id, *face)], &[], &[]);
            #[cfg(test)]
            let made = forced::on_shape(fi, made);
            status_is_no_answer(made)?
        };
        work.push((fi, *face, near, shape));
    }
    let query = qbrep::BrepQuery::of_brep(brep);
    let identity = query.effective_identity();
    let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
    let mut out = Vec::new();
    for (fi, face, near, shape) in work {
        // the index only names the pair for a forced failure in this module's tests
        #[cfg(not(test))]
        let _ = fi;
        let mut row = vec![None; points.len()];
        if let Some(shape) = shape {
            for j in near {
                let Some(p) = points.get(j) else { continue };
                let solved = face_closest_point_in_shape(&*k, &shape, &objects, (id, face), *p);
                #[cfg(test)]
                let solved = forced::on_solve(fi, j, solved);
                let c = status_is_no_answer(solved)?;
                if let Some(slot) = row.get_mut(j) {
                    *slot = c.map(|c| c.distance);
                }
            }
        }
        out.push(row);
    }
    Ok(out)
}

/// How many distances one pass of [`nearest_faces`] may hold: one per face per point.
const NEAREST_TABLE: usize = 65_536;

/// For each of `points`, the face of `faces` nearest it, by its index there, and its distance (the
/// first of equals), as [`faces_closest_distances_within`] measures them; `None` for a point no
/// face answers (not upstream).
///
/// Asked at a growing reach: 1, then eight times farther each time, so a face far from every point
/// is never measured. A face skipped lies past the reach by its box, and may measure nearer than
/// its box by the tolerance of the faces and edges: a face nearer than the reach by the loosest of
/// those is the nearest of all. The last reach is `farthest`, and whatever it answers is taken;
/// `None` covers the whole B-rep however far the points are.
///
/// # Errors
///
/// [`QueryFailure::InvalidReach`] for a `farthest` that is not finite and at least zero;
/// [`SolidError::InvalidInput`] for a non-finite point when there is no `farthest`; those of the
/// box, the tolerances and [`faces_closest_distances_within`].
pub fn nearest_faces(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    faces: &[FaceId],
    points: &[Point3],
    farthest: Option<f64>,
) -> Result<Vec<Option<(f64, usize)>>> {
    if farthest.is_some_and(|f| !f.is_finite() || f < 0.0) {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    let mut out = vec![None; points.len()];
    if points.is_empty() {
        return Ok(out);
    }
    let mut margin = 0.0_f64;
    for &f in faces {
        margin = margin.max(face_reach_tolerance(brep, f)?);
    }
    for (_, e) in brep.edges().iter() {
        margin = margin.max(e.tolerance);
    }
    let (limit, whole) = if let Some(f) = farthest {
        (f, None)
    } else {
        let x = brep_bounding_box(k, brep, false)?;
        let (lo, hi) = (x.min(), x.max());
        (box_max_distance_to_point(lo, hi, lo)?, Some((lo, hi)))
    };
    let batch = (NEAREST_TABLE / faces.len().max(1)).max(1);
    for (points, out) in points.chunks(batch).zip(out.chunks_mut(batch)) {
        let mut open: Vec<(usize, Point3)> = points.iter().copied().enumerate().collect();
        let mut reach = 1.0;
        while !open.is_empty() {
            let last = reach >= limit;
            if last {
                reach = limit;
                if let Some((lo, hi)) = whole {
                    let mut far = 0.0_f64;
                    for (_, p) in &open {
                        far = far.max(box_max_distance_to_point(lo, hi, *p)?);
                    }
                    // past the box's far corner, with the box's own size to spare
                    reach += far;
                }
            }
            let at: Vec<Point3> = open.iter().map(|(_, p)| *p).collect();
            let rows = faces_closest_distances_within(k, brep, id, faces, &at, reach)?;
            let mut best: Vec<Option<(f64, usize)>> = vec![None; at.len()];
            for (face, row) in rows.into_iter().enumerate() {
                for (best, d) in best.iter_mut().zip(row) {
                    let Some(d) = d else { continue };
                    if best.is_none_or(|(b, _)| d.total_cmp(&b).is_lt()) {
                        *best = Some((d, face));
                    }
                }
            }
            let mut left = Vec::new();
            for ((i, p), best) in open.into_iter().zip(best) {
                if last || best.is_some_and(|(d, _)| d + margin <= reach) {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = best;
                    }
                } else {
                    left.push((i, p));
                }
            }
            open = left;
            reach *= 8.0;
        }
    }
    Ok(out)
}

/// A face as [`nearest_face_distances`] asks it.
struct NearFace {
    face: FaceId,
    /// `None` where it cannot be made: the face never answers.
    shape: Option<Shape>,
    /// A box that holds whatever a solve on the face answers, as far as its edges and vertices
    /// lie within their recorded tolerance; `None` where there is none: the face is never ruled
    /// out.
    held: Option<Extent3d>,
    /// Whether the loose box the solver looks the face up by holds the whole of it
    /// ([`whole_face_box`]). Where that is not shown, a solve with a known distance
    /// would pass the face over by that box, so it is asked without one.
    bounded: bool,
    /// The rectangle of its parameters the face is trimmed to, where it is one.
    rectangle: Option<Extent2d>,
    /// Whether the side its surface's normal points to and the other one are material.
    sides: [Option<bool>; 2],
    /// Boxes that hold its edges, piece by piece, for a face on a plane that is no rectangle
    /// ([`edge_pieces`]).
    edges: Option<Vec<Extent3d>>,
    /// The round or flat surface it lies in.
    band: Option<Band>,
    /// Its edges, for a face the whole of whose surface is in `band`.
    rim: Option<Shape>,
    /// Places on that surface, how far each is from the edges, and whether the face has it: so it
    /// is for all places nearer to it than the edges are.
    feet: std::cell::Cell<VecDeque<(Point3, f64, bool)>>,
    /// For each of the edges of `rim` but a seam the other faces on it, by their index; `None`
    /// where one of them has no other.
    across: Option<Vec<Vec<usize>>>,
}

impl NearFace {
    /// A distance no point a solve on the face can answer is nearer to `point` than: to its box,
    /// or to its band, whose section holds it where the box's corners stand clear of a round face.
    fn at_least(&self, point: Point3) -> f64 {
        let to_box = self
            .held
            .as_ref()
            .map_or(0.0, |x| Extent3d::from_point(point).min_distance(x));
        to_box.max(self.band.as_ref().map_or(0.0, |b| b.at_least(point)))
    }
}

/// A round or flat surface that holds a face, to within `tolerance`, whose distance from a point is
/// known at once. A point on its axis, or in its middle, is as far from every part of the face, which the
/// solve can only tell by looking at all of them closely.
struct Band {
    round: Round,
    tolerance: f64,
}

enum Round {
    /// The ring a piece of a cylinder or a cone sweeps round its axis: the segment `ends` of
    /// (radius, height) turned about it.
    Ring {
        origin: Point3,
        axis: Vec3,
        ends: [cad_values::Vec2; 2],
    },
    /// A whole sphere, torus, cylinder or plane.
    Whole(crate::surface::implicit::Implicit),
}

impl Band {
    /// The band of a face on `surface`, of `rectangle` of it if it is one; `None` for another
    /// surface, for a piece of a cone that is no rectangle, and for one that reaches over its apex.
    fn of(
        k: &Kernel,
        surface: &Surface,
        rectangle: Option<&Extent2d>,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        use crate::surface::implicit::{AnalyticSupport, Implicit};
        let support = AnalyticSupport::of(surface).map(|s| s.implicit());
        let (origin, axis, radius, tan_angle, rectangle) = match (support, rectangle) {
            (Some(whole @ (Implicit::Sphere { .. } | Implicit::Torus { .. })), _)
            | (
                Some(whole @ (Implicit::Plane { .. } | Implicit::Cone { tan_angle: 0.0, .. })),
                None,
            ) => {
                return Ok(Some(Self {
                    round: Round::Whole(whole),
                    tolerance,
                }));
            }
            (
                Some(Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                }),
                Some(rectangle),
            ) => (origin, axis, radius, tan_angle, rectangle),
            _ => return Ok(None),
        };
        let (lo, hi) = (rectangle.min(), rectangle.max());
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for uv in [lo, hi, Point2::new(lo.x, hi.y), Point2::new(hi.x, lo.y)] {
            let height = (surface.evaluate_point(k, uv)? - origin).dot(axis);
            low = low.min(height);
            high = high.max(height);
        }
        let end = |height: f64| cad_values::Vec2::new(radius + tan_angle * height, height);
        let ends = [end(low), end(high)];
        Ok(ends.iter().all(|e| e.x >= 0.0).then_some(Self {
            round: Round::Ring { origin, axis, ends },
            tolerance,
        }))
    }

    /// The distance from `point` to the surface, less the tolerance; to a ring in the half plane
    /// through `point` and the axis, to the segment.
    fn at_least(&self, point: Point3) -> f64 {
        let far = match &self.round {
            Round::Ring { origin, axis, ends } => {
                let off = point - *origin;
                let height = off.dot(*axis);
                let radius = (off - *axis * height).length();
                let at = cad_values::Vec2::new(radius, height);
                let [a, b] = *ends;
                cad_geom::polyline::point_segment_distance(at, a, b)
            }
            Round::Whole(whole) => whole.distance(point),
        };
        (far - self.tolerance).max(0.0)
    }

    /// The nearest point of the surface to `point`; one of them where there are many.
    fn foot(&self, point: Point3) -> Point3 {
        use crate::surface::implicit::Implicit;
        use cad_geom::vec_geom::Vec2Geom;
        // The part of `point` along an axis, and the way straight off it.
        let about = |origin: Point3, axis: Vec3| {
            let height = (point - origin).dot(axis);
            let off = (point - origin - axis * height).length_and_unit();
            let any = || {
                let across = cad_geom::vector::unit_ortho_vectors(axis.to_array(), None);
                across.map_or(Vec3::ZERO, |[_, u, _]| Vec3::from_array(u))
            };
            let (radius, out) = off.unwrap_or_else(|| (0.0, any()));
            (height, radius, out)
        };
        let off = |from: Point3, by: f64, any: Vec3| {
            from + (point - from).length_and_unit().map_or(any, |(_, u)| u) * by
        };
        match &self.round {
            Round::Ring { origin, axis, ends } => {
                let (height, radius, out) = about(*origin, *axis);
                let ([a, b], at) = (*ends, cad_values::Vec2::new(radius, height));
                let (along, l2) = (b - a, (b - a).len2());
                let t = if l2 > 0.0 {
                    ((at - a).dot(along) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let on = a + along * t;
                *origin + *axis * on.y + out * on.x
            }
            Round::Whole(Implicit::Sphere { centre, radius }) => off(*centre, *radius, Vec3::X),
            Round::Whole(Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            }) => {
                let (_, _, out) = about(*centre, *axis);
                off(*centre + out * *major, *minor, out)
            }
            Round::Whole(Implicit::Cone {
                origin,
                axis,
                radius,
                ..
            }) => {
                let (height, _, out) = about(*origin, *axis);
                *origin + *axis * height + out * *radius
            }
            Round::Whole(Implicit::Plane { origin, normal }) => {
                point - *normal * (point - *origin).dot(*normal)
            }
        }
    }

    /// Whether the distance from any point has no least value on the surface but the one at its
    /// foot: then the nearest point of a part of it without the foot is on that part's border.
    fn one_foot(&self) -> bool {
        use crate::surface::implicit::Implicit;
        match &self.round {
            Round::Ring { .. } | Round::Whole(Implicit::Torus { .. }) => false,
            Round::Whole(_) => true,
        }
    }
}

/// Where the points of [`nearest_face_distances`] have got to.
#[derive(Default)]
struct Follow {
    /// The index of the face nearest the last point.
    last: usize,
    /// The parameters there, where they are known.
    start: Option<Point2>,
    /// Whether that point lay on the face.
    on: bool,
    /// A point inside the face, for one on a plane, and a distance no edge of it is nearer than.
    clear: Option<(Point3, f64)>,
}

/// Boxes that hold the edges of `face`, each cut into pieces, for a face on a plane: a point of
/// the plane nearer to a point inside the face than any of them is inside the face too. `None`
/// for a face on another surface, or with an edge whose curve has no box by its own form (its
/// control points, or a line's or a conic's).
///
/// # Errors
///
/// Those of the topology queries and the curves' boxes.
fn edge_pieces(k: &Kernel, brep: &Brep, face: FaceId) -> Result<Option<Vec<Extent3d>>> {
    use crate::curve::curve::CurveKind;
    /// Pieces an edge is cut into: enough that a circle's boxes leave the inside of it free.
    const PIECES: u32 = 32;
    let on = crate::topology::face::p2::surface(brep, face)?;
    if !on.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))) {
        return Ok(None);
    }
    let request = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut pieces = Vec::new();
    for e in crate::topology::topology_traverser::face_edges(brep, face)? {
        let Some(curve) = edge::curve(brep, e)? else {
            return Ok(None);
        };
        if !matches!(
            curve.kind(),
            CurveKind::Line(_) | CurveKind::BSpline(_) | CurveKind::Ellipse(_)
        ) {
            return Ok(None);
        }
        let (whole, tolerance) = (edge::interval(brep, e)?, edge::tolerance(brep, e)?);
        let at =
            |i: u32| whole.min() + (whole.max() - whole.min()) * (f64::from(i) / f64::from(PIECES));
        for i in 0..PIECES {
            let piece = Extent1d::from_min_max(at(i), at(i + 1));
            let made = curve
                .calculate_bounding_box(k, &piece, request, true)?
                .normal;
            let Some(mut made) = made else {
                return Ok(None);
            };
            made.expand_absolute(tolerance);
            pieces.push(made);
        }
    }
    Ok(Some(pieces))
}

/// A point's nearest face ([`nearest_face_distances`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NearestFace {
    /// The distance to it.
    pub distance: f64,
    /// Whether the point lies in the material, where the face, or the faces beside the edge it is
    /// nearest to, tell: `None` for a point nearest to a vertex, or no further off than the zone
    /// tolerance.
    pub material: Option<bool>,
}

impl NearFace {
    /// Whether `uv` is on the border of the face's rectangle, where it has one.
    fn on_border(&self, uv: Point2) -> bool {
        /// The share of the rectangle's sides that counts as its border.
        const BORDER: f64 = 1e-9;
        let Some(rectangle) = self.rectangle else {
            return false;
        };
        let (lo, hi, by) = (rectangle.min(), rectangle.max(), rectangle.size() * BORDER);
        let inside = |x: f64, lo: f64, hi: f64, by: f64| lo + by < x && x < hi - by;
        !(inside(uv.x, lo.x, hi.x, by.x) && inside(uv.y, lo.y, hi.y, by.y))
    }
}

/// The edge of face `face` its point at `uv` lies on, with the parameter there; `None` for a
/// point inside the face or at a vertex.
fn edge_at(k: &Kernel, brep: &mut Brep, face: FaceId, uv: Point2) -> Result<Option<(EdgeId, f64)>> {
    let tol = crate::geom::tol::ZONE_TOL_3D;
    let mut pc = PointClassification::<EntityRef>::new(tol);
    let options = crate::query::face::p2::PointClassifyOptions {
        src_zone_tol_3d: tol,
        do_boundary_intersections: true,
        ..crate::query::face::p2::PointClassifyOptions::default()
    };
    crate::query::face::p2::point_classify(k, brep, face, uv, &mut pc, options)?;
    Ok(match (pc.point_class(), pc.object()) {
        (PointClassType::Edge, Some(EntityRef::Edge(e))) => Some((e, pc.t_param())),
        _ => None,
    })
}

/// Whether `point`, whose nearest point of the B-rep is that of face `n` at `uv`, lies in the
/// material (not upstream). No face lies between the two, so it is on the side of the face it
/// stands off from. `None` where it does not stand along the face's normal there, as off an
/// edge, or `uv` is on the border of the face's rectangle, where the face across it counts too.
fn material_beside<O: SolutionObject>(
    k: &Kernel,
    objects: &dyn TopologyObjects<O>,
    id: BrepId,
    n: &NearFace,
    uv: Point2,
    point: Point3,
) -> Result<Option<bool>> {
    /// The cosine of the widest angle to the normal (0.08°): off the inside of a face it is 1 to
    /// the solve's rounding, while an edge's nearest points spread over the whole wedge.
    const ALONG: f64 = 1.0 - 1e-6;
    if n.on_border(uv) {
        return Ok(None);
    }
    let face = objects.shape_member_object(ShapeMember::Face((id, n.face)))?;
    let surface = objects.surface(objects.face_surface(face)?)?;
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let off = point - surface.evaluate_point(k, uv)?;
    let along = off.dot(normal) / (off.length() * normal.length());
    let [up, down] = n.sides;
    Ok(match along {
        a if a >= ALONG => up,
        a if a <= -ALONG => down,
        _ => None,
    })
}

/// What a solve over a whole face answers in [`nearest_face_distances`].
enum FaceAnswer {
    /// Its least distance, and where that is.
    At(f64, Foot),
    /// Nothing nearer than the distance known already.
    NotNearer,
    /// No answer: the face's shape or the solve failed.
    Missing,
}

/// Where a face comes nearest to a point.
#[derive(Clone, Copy)]
enum Foot {
    /// At these parameters of the face.
    Face(Point2),
    /// On an edge of it, at this parameter.
    Edge(EdgeId, f64),
    /// At a vertex.
    Vertex,
}

/// The least distance found so far in [`nearest_face_distances`], the index of its face, and
/// where on it that is.
type Nearest = Option<(f64, usize, Foot)>;

/// The distance from each of `points` to the nearest of `faces` as it is trimmed, at most `slack`
/// more than the least distance [`face_closest_point_in_shape`] measures to any of them. `None`
/// for a point whose nearest face is not known: no face answers, or one that gives no answer (its
/// shape or the solve fails) may be nearer than the least distance found. With each distance comes the point's side of the B-rep, where its nearest face tells
/// it and `slack` is at most the zone tolerance. A cancellation fails the whole call.
///
/// Not upstream. For many points, given so that neighbours follow each other (a face's samples):
/// each point starts on the face nearest the point before it, with a local solve from that
/// point's parameters. What it finds inside the face is a distance the face comes within. The
/// solves over whole faces then look for a nearer point only, and only on the faces whose box is
/// nearer than the least distance found so far by more than `slack`, nearest box first. The box
/// holds everything a solve on the face can answer: the whole face ([`whole_face_box`]) grown by
/// the widest tolerance of its edges and vertices, whose curves and points the solve reads too.
/// So does the ring a rectangle of a cylinder or a cone sweeps round its axis, which is nearer to
/// the face than the box's corners.
/// So the faces left out hold nothing nearer by more than `slack`, and a point on a face takes no
/// solve over a whole face at all. [`faces_closest_distances_within`] solves on every face within
/// its reach.
///
/// # Errors
///
/// [`QueryFailure::InvalidReach`] for a `slack` that is not finite and at least zero; those of the
/// solver's objects; a cancellation.
pub fn nearest_face_distances(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    faces: &[FaceId],
    points: &[Point3],
    slack: f64,
) -> Result<Vec<Option<NearestFace>>> {
    if !slack.is_finite() || slack < 0.0 {
        return Err(SolidError::query(OP, QueryFailure::InvalidReach));
    }
    NearFaces::new(k, brep, id, faces)?.distances(k, brep, points, slack)
}

/// Faces made ready for the distances of many points, in as many calls as it takes
/// ([`nearest_face_distances`] is one call): what is read of each face is read once. The B-rep
/// must not change between the calls.
pub struct NearFaces {
    id: BrepId,
    near: Vec<NearFace>,
}

impl NearFaces {
    /// `faces` of `brep`.
    ///
    /// # Errors
    ///
    /// A cancellation; what a face can't be read for leaves it without an answer.
    pub fn new(k: &mut Kernel, brep: &mut Brep, id: BrepId, faces: &[FaceId]) -> Result<Self> {
        use crate::mass::integrator::properties::region_material;
        use crate::query::face::p1::{probe, widest_tolerance};
        use crate::topology::face::p4::trimmed_rectangle;
        // The boxes and shapes while the B-rep is still readable, as above.
        let mut near = Vec::new();
        for &face in faces {
            k.check_cancelled(OP)?;
            let rectangle = probe(trimmed_rectangle(k, brep, face))?.flatten();
            let [up, down] = probe(crate::topology::face::p2::face_side_regions(brep, face))?
                .unwrap_or_default()
                .map(|r| r.and_then(|r| region_material(brep, r).ok()));
            let made = Shape::new(k, &(id, &*brep), &[], &[(id, face)], &[], &[]);
            #[cfg(test)]
            let made = forced::on_shape(near.len(), made);
            let loose = probe(face_reach_box(k, brep, face))?;
            let on = crate::topology::face::p2::surface(brep, face);
            let offset =
                matches!(on, Ok(Some(s)) if matches!(s.kind(), SurfaceKind::OffsetSurface(_)));
            let held = probe(whole_face_box(k, brep, face))?.filter(|x| x.is_defined() && !offset);
            // (to the face's tolerance, which the solve looks past the box by)
            let past = probe(crate::topology::face::tolerance(brep, face))?.unwrap_or_default();
            let bounded = match (&loose, &held) {
                (Some(loose), Some(held)) => held.is_contained_by(loose, past),
                _ => false,
            };
            let widest = probe(widest_tolerance(brep, face))?;
            let held = match (held, widest) {
                (Some(mut held), Some(tol)) => {
                    held.expand_absolute(tol);
                    Some(held)
                }
                _ => None,
            };
            let surface = probe(crate::topology::face::p2::surface(brep, face))?.flatten();
            let band = match (surface, widest) {
                (Some(surface), Some(tol)) => {
                    // (the solve reads a point within the zone tolerance of the face as on it)
                    let tol = tol.max(crate::geom::tol::ZONE_TOL_3D);
                    probe(Band::of(k, surface, rectangle.as_ref(), tol))?.flatten()
                }
                _ => None,
            };
            near.push(NearFace {
                face,
                shape: probe(made)?,
                held,
                bounded,
                rectangle,
                sides: [up, down],
                rim: match &band {
                    Some(band) if band.one_foot() => {
                        let edges: Vec<_> =
                            crate::topology::topology_traverser::face_edges(brep, face)?
                                .into_iter()
                                .map(|e| (id, e))
                                .collect();
                        probe(Shape::new(k, &(id, &*brep), &[], &[], &edges, &[]))?
                    }
                    _ => None,
                },
                feet: std::cell::Cell::default(),
                across: None,
                edges: match rectangle {
                    Some(_) => None,
                    None => probe(edge_pieces(k, brep, face))?.flatten(),
                },
                band,
            });
        }
        let mut on: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
        for (at, &face) in faces.iter().enumerate() {
            for e in crate::topology::topology_traverser::face_edges(brep, face)? {
                on.entry(e).or_default().push(at);
            }
        }
        for (at, n) in near.iter_mut().enumerate() {
            if n.rim.is_none() {
                continue;
            }
            let mut across = Some(Vec::new());
            for e in crate::topology::topology_traverser::face_edges(brep, n.face)? {
                let all = on.get(&e).into_iter().flatten().copied();
                let others: Vec<usize> = all.filter(|&i| i != at).collect();
                if !others.is_empty() {
                    across.get_or_insert_default().push(others);
                } else if probe(edge::is_seam(k, brep, e))? != Some(true) {
                    across = None;
                    break;
                }
            }
            n.across = across;
        }
        Ok(Self { id, near })
    }

    /// [`nearest_face_distances`] of the faces.
    ///
    /// # Errors
    ///
    /// As there.
    pub fn distances(
        &mut self,
        k: &mut Kernel,
        brep: &mut Brep,
        points: &[Point3],
        slack: f64,
    ) -> Result<Vec<Option<NearestFace>>> {
        use crate::query::face::p1::probe;
        if !slack.is_finite() || slack < 0.0 {
            return Err(SolidError::query(OP, QueryFailure::InvalidReach));
        }
        let (id, near) = (self.id, &self.near);
        let query = qbrep::BrepQuery::of_brep(brep);
        let identity = query.effective_identity();
        let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
        // `known`: a distance found already.
        let solve = |at: usize, j: usize, p: Point3, known: Option<f64>| -> Result<FaceAnswer> {
            // the index only names the pair for a forced failure in this module's tests
            #[cfg(not(test))]
            let _ = j;
            let Some((n, shape)) = near.get(at).and_then(|n| Some((n, n.shape.as_ref()?))) else {
                return Ok(FaceAnswer::Missing);
            };
            let known = known.filter(|_| n.bounded);
            // Without the surface's own nearest point the face is nearest on an edge: near an
            // axis or a middle that is told far sooner than from all of the face.
            let off = probe(foot_off_face(k, &objects, (id, n.face), n, shape, p))?;
            let shape = off.flatten().unwrap_or(shape);
            let solved = face_point_solution(k, shape, &objects, (id, n.face), p, known);
            #[cfg(test)]
            let solved = forced::on_solve(at, j, solved);
            let found = match probe(solved)? {
                Some(Some(found)) => found,
                // (a solve without a known distance answers for every face with an edge)
                Some(None) if known.is_some() => return Ok(FaceAnswer::NotNearer),
                _ => return Ok(FaceAnswer::Missing),
            };
            let on = found.objects.first().copied().flatten();
            let foot = match on.map(|o| (o.kind(), objects.shape_member(o))) {
                Some((ObjectKind::Face | ObjectKind::Surface, _)) => {
                    Foot::Face(Point2::new(found.start.param(0)?, found.start.param(1)?))
                }
                Some((ObjectKind::Edge, ShapeMember::Edge((_, e)))) => {
                    Foot::Edge(e, found.start.param(0)?)
                }
                _ => Foot::Vertex,
            };
            Ok(FaceAnswer::At(found.start.solution_value, foot))
        };
        let mut out: Vec<Option<NearestFace>> = Vec::new();
        // The points no face tells the side of, nearest to an edge perhaps: their place in `out`,
        // the face and where on it their nearest point is.
        let mut open: Vec<(usize, FaceId, Foot, Point3)> = Vec::new();
        let mut follow = Follow::default();
        for (j, &p) in points.iter().enumerate() {
            k.check_cancelled(OP)?;
            let mut best: Nearest = None;
            let last = follow.last;
            if let Some(n) = near.get(last) {
                let found = face_point_near(k, &objects, id, n, p, slack, &mut follow);
                if let Some((d, uv)) = probe(found)?.flatten() {
                    best = Some((d, last, Foot::Face(uv)));
                }
            }
            let to_face = |at: usize| near.get(at).map_or(0.0, |n| n.at_least(p));
            let least = |best: Nearest| best.map_or(f64::INFINITY, |(d, _, _)| d);
            // The least a face that gave no answer can be from the point.
            let mut unanswered = f64::INFINITY;
            // (nothing is nearer than 0: a point on the first face looks at no other)
            if least(best) > slack {
                // The faces that have given their answer.
                let mut done: Vec<usize> = Vec::new();
                let mut ask = |at: usize, gap: f64, best: &mut Nearest| -> Result<()> {
                    let known = Some(least(*best)).filter(|d| d.is_finite());
                    if let Some(n) = near.get(at).filter(|n| n.band.is_some()) {
                        let off = match n.shape.as_ref() {
                            Some(x) => probe(foot_off_face(k, &objects, (id, n.face), n, x, p))?,
                            None => None,
                        };
                        if off.flatten().is_some() {
                            // Nearest on an edge, and none of its edges is nearer than the faces
                            // across them: those that answered, or are further off.
                            let told =
                                |i: &usize| done.contains(i) || to_face(*i) >= least(*best) - slack;
                            let across = n.across.as_ref();
                            if across.is_some_and(|a| a.iter().all(|on| on.iter().any(told))) {
                                done.push(at);
                                return Ok(());
                            }
                        } else {
                            let start = follow.start.filter(|_| at == last);
                            let most = gap + slack;
                            let found = face_point_round(k, &objects, id, n, (p, start), most);
                            if let Some((d, uv)) = probe(found)?.flatten() {
                                if d < least(*best) {
                                    *best = Some((d, at, Foot::Face(uv)));
                                }
                                done.push(at);
                                return Ok(());
                            }
                        }
                    }
                    let answer = solve(at, j, p, known)?;
                    if !matches!(answer, FaceAnswer::Missing) {
                        done.push(at);
                    }
                    match answer {
                        FaceAnswer::At(d, foot) if d < least(*best) => *best = Some((d, at, foot)),
                        FaceAnswer::At(..) | FaceAnswer::NotNearer => {}
                        FaceAnswer::Missing => unanswered = unanswered.min(gap),
                    }
                    Ok(())
                };
                let gap = to_face(last);
                if gap < least(best) - slack {
                    ask(last, gap, &mut best)?;
                }
                let mut rest: Vec<(f64, usize)> = (0..near.len())
                    .filter(|at| *at != last)
                    .map(|at| (to_face(at), at))
                    .filter(|(gap, _)| *gap < least(best) - slack)
                    .collect();
                rest.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (gap, at) in rest {
                    if gap >= least(best) - slack {
                        break;
                    }
                    ask(at, gap, &mut best)?;
                }
            }
            let zone = crate::geom::tol::ZONE_TOL_3D;
            let mut material = None;
            // (a point on an edge has no parameters of its own: the face's last ones stay near)
            if let Some((d, at, foot)) = best {
                // (sheets no further apart than twice the zone tolerance are one within it)
                let tells = d > zone && slack <= 2.0 * zone;
                if let (Some(n), true) = (near.get(at), tells) {
                    if let Foot::Face(uv) = foot {
                        material = probe(material_beside(k, &objects, id, n, uv, p))?.flatten();
                    }
                    if material.is_none() {
                        open.push((out.len(), n.face, foot, p));
                    }
                }
                follow = Follow {
                    last: at,
                    start: match foot {
                        Foot::Face(uv) => Some(uv),
                        _ => follow.start.filter(|_| at == last),
                    },
                    on: d <= slack,
                    clear: follow.clear.filter(|_| at == last),
                };
            }
            let known = unanswered >= least(best) - slack;
            out.push(
                best.filter(|_| known)
                    .map(|(distance, _, _)| NearestFace { distance, material }),
            );
        }
        for (at, face, foot, p) in open {
            k.check_cancelled(OP)?;
            let edge = match foot {
                Foot::Edge(e, t) => Some((e, t)),
                Foot::Face(uv) => probe(edge_at(k, brep, face, uv))?.flatten(),
                Foot::Vertex => None,
            };
            let Some((e, t)) = edge else {
                continue;
            };
            let side = probe(crate::query::edge_turn::material_off(k, brep, e, t, p))?.flatten();
            if let Some(Some(nearest)) = out.get_mut(at) {
                nearest.material = side;
            }
        }
        Ok(out)
    }
}

/// How many times the largest tolerance on a body a vertex image must be from every face for
/// [`mirrored_vertex_off_boundary`] to count it as off the body: well past the tolerances a
/// boolean reads two faces as one within.
const MIRROR_REACH_TOLERANCES: f64 = 10.0;

/// The least distance, in mm, [`mirrored_vertex_off_boundary`] counts as off the body: an
/// imported body's edges may lie farther off its faces than any tolerance it records.
const MIRROR_REACH_FLOOR: f64 = 0.05;

/// For [`mirrored_vertex_off_boundary`], a box the whole of `face` lies in, and the face's loose
/// box ([`face_bounding_box`]) for a face linear in one direction, `None` elsewhere. Such a face is
/// boxed by its surface too ([`crate::query::face::p1::linear_face_surface_box`]): its loose box
/// missed it where it bulges between interior knots until #40382. A plane has nothing to bulge.
pub(crate) fn mirror_face_boxes(
    k: &Kernel,
    brep: &Brep,
    face: FaceId,
) -> Result<(Extent3d, Option<Extent3d>)> {
    let loose = face_bounding_box(k, brep, face, false)?;
    let surface = crate::topology::face::surface(brep, face)?;
    if surface.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))) {
        return Ok((loose, None));
    }
    Ok(
        match crate::query::face::p1::linear_face_surface_box(k, brep, face)? {
            Some(surface_box) => (loose.union(&surface_box), Some(loose)),
            None => (loose, None),
        },
    )
}

/// For [`mirrored_vertex_off_boundary`], whether `point` is proved farther than `reach` from
/// every one of `faces`, given each face's boxes ([`mirror_face_boxes`]) and shape, in the same
/// order. Only the faces whose whole box holds the point can be that near. `false` where one of
/// them is, where it has no shape or no answer, and where the point is outside a loose box the
/// face can reach past, as a far answer of the solve proves nothing there.
///
/// # Errors
///
/// Those of the solver.
pub(crate) fn mirror_image_off_faces<O: SolutionObject>(
    k: &Kernel,
    faces: &[FaceKey],
    boxes: &[(Extent3d, Option<Extent3d>)],
    shapes: &[Option<Shape>],
    objects: &dyn TopologyObjects<O>,
    point: Point3,
    reach: f64,
) -> Result<bool> {
    for (f, (whole, loose)) in boxes.iter().enumerate() {
        if !whole.contains_point(point, reach) {
            continue;
        }
        let (Some(&face), Some(Some(shape))) = (faces.get(f), shapes.get(f)) else {
            return Ok(false);
        };
        // The solve skips a face whose loose box is farther than the nearest edge it has found.
        if loose.is_some_and(|b| !b.contains_point(point, 0.5 * reach)) {
            return Ok(false);
        }
        let solved = face_closest_point_in_shape(k, shape, objects, face, point);
        if status_is_no_answer(solved)?.is_none_or(|c| c.distance <= reach) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether `brep` is proved not to be its own mirror image in the plane through `origin` square
/// to `normal`, without mirroring it: the image of one of its vertices is farther from every
/// face than `MIRROR_REACH_TOLERANCES` times the largest tolerance of the body, its faces,
/// edges and vertices, and than `MIRROR_REACH_FLOOR`. A solid that is its own mirror image has the image of every boundary
/// point on its boundary, however either side is split into faces and edges, so only the
/// boundary's distance is asked for, never a matching vertex.
///
/// `true` rules the plane out. `false` proves nothing: the caller still decides. It is `false`
/// for a body that is not closed and manifold (a vertex may then lie inside the material), for
/// a `normal` of no length, and wherever the solve answers with a status.
///
/// Not upstream (tangency-labs/solidcraft#34228).
///
/// # Errors
///
/// Those of the topology queries, the face boxes, the shapes and the solver.
pub fn mirrored_vertex_off_boundary(
    k: &mut Kernel,
    brep: &mut Brep,
    id: BrepId,
    origin: Point3,
    normal: Vec3,
) -> Result<bool> {
    let length = normal.length();
    if length.is_nan() || length <= EFF_ZERO || !brep_is_closed_manifold(brep)? {
        return Ok(false);
    }
    let n = normal / length;
    let faces = brep.face_list().to_vec();
    let mut tolerance = brep.tolerance();
    for &face in &faces {
        tolerance = tolerance.max(face_reach_tolerance(brep, face)?);
    }
    for &edge in brep.edge_list() {
        tolerance = tolerance.max(edge::tolerance(brep, edge)?);
    }
    let mut images = Vec::new();
    for &v in brep.vertex_list() {
        tolerance = tolerance.max(crate::topology::vertex::tolerance(brep, v)?);
        let p = brep.vertex(v)?.point;
        images.push(p - n * (2.0 * (p - origin).dot(n)));
    }
    let reach = (MIRROR_REACH_TOLERANCES * tolerance).max(MIRROR_REACH_FLOOR);
    let mut boxes = Vec::new();
    for &face in &faces {
        boxes.push(mirror_face_boxes(&*k, brep, face)?);
    }
    // an image in no face's whole box is off the body without a solve
    if images.iter().any(|p| {
        !boxes
            .iter()
            .any(|(whole, _)| whole.contains_point(*p, reach))
    }) {
        return Ok(true);
    }
    let mut shapes = Vec::new();
    for &face in &faces {
        let made = Shape::new(k, &(id, &*brep), &[], &[(id, face)], &[], &[]);
        shapes.push(status_is_no_answer(made)?);
    }
    let query = qbrep::BrepQuery::of_brep(brep);
    let identity = query.effective_identity();
    let objects = qbrep::LiveBrepObjects::new(brep, &identity, None)?;
    let keys: Vec<FaceKey> = faces.iter().map(|&face| (id, face)).collect();
    for p in &images {
        if mirror_image_off_faces(&*k, &keys, &boxes, &shapes, &objects, *p, reach)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Axis-aligned edge box (`SmApiEdgeBoundingBox`), preserving the distinction
/// between the direct tight-box call and loose-box calculation.
pub fn edge_bounding_box(k: &Kernel, brep: &Brep, edge: EdgeId, tight: bool) -> Result<Extent3d> {
    if tight {
        return Ok(
            crate::query::edge::calculate_tight_bounding_box(k, brep, edge)?.unwrap_or_default(),
        );
    }
    crate::query::edge::calculate_bounding_box(
        k,
        brep,
        edge,
        BoundingBoxRequest {
            normal: true,
            pseudo: false,
            polar: false,
        },
        false,
    )?
    .normal
    .ok_or_else(|| SolidError::query(OP, QueryFailure::Defect { why: "the edge's bounding box was asked for with its normal box, which the box of every curve kind computes when asked" }))
}

/// Closest point within an edge interval (`SmApiEdgeClosestPoint`).
/// A failed drop returns `SM_ERR` ([`QueryFailure::NoClosestPoint`]); an absent curve and
/// evaluation errors propagate.
pub fn edge_closest_point(
    k: &Kernel,
    brep: &Brep,
    id: EdgeId,
    point: Point3,
) -> Result<CurveClosestPoint> {
    let result = crate::query::edge::closest_point(k, brep, id, point)?
        .ok_or_else(|| SolidError::query(OP, QueryFailure::NoClosestPoint))?;
    let curve = brep
        .edge(id)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::Defect { why: "edge::closest_point reads the edge's curve before it finds the foot, so an edge it found one on has a curve" }))?;
    Ok(CurveClosestPoint {
        closest: ClosestPoint {
            point: curve.evaluate_point(k, result.parameter)?,
            distance: result.distance,
        },
        parameter: result.parameter,
    })
}

/// Whether vertex `v` lies on edge `e`: its point within the vertex's and the edge's
/// tolerances together of the edge's curve, over the edge's interval (the exact distance of
/// [`edge_closest_point`]). A point that does not drop onto the edge is not on it.
///
/// # Errors
///
/// Those of the vertex's and the edge's point and tolerance, and the evaluation errors of
/// [`edge_closest_point`].
pub fn vertex_on_edge(k: &Kernel, brep: &Brep, v: VertexId, e: EdgeId) -> Result<bool> {
    let point = crate::topology::vertex::point(brep, v)?;
    let Some(near) = crate::query::edge::closest_point(k, brep, e, point)? else {
        return Ok(false);
    };
    let reach = crate::topology::vertex::tolerance(brep, v)? + edge::tolerance(brep, e)?;
    Ok(near.distance <= reach)
}

/// One end of a [`PlaneCrossing`]: where it is on the edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossingEnd {
    /// The edge curve's parameter.
    pub parameter: f64,
    /// The edge curve's point there.
    pub point: Point3,
    /// The edge's vertex, when the crossing is at one of its ends.
    pub vertex: Option<VertexId>,
}

/// Where an edge meets a plane ([`edge_plane_crossings`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaneCrossing {
    /// The edge crosses or touches the plane at one point.
    Point(CrossingEnd),
    /// The edge lies in the plane, within its tolerance, from `start` to `end`.
    Along {
        /// The stretch's first end along the edge.
        start: CrossingEnd,
        /// The stretch's last end along the edge.
        end: CrossingEnd,
    },
}

/// Where edge `id`, over its own interval, meets the plane through `point` with normal
/// `normal` (not upstream), in order along the edge. No crossing is an empty list.
///
/// The edge's curve is solved against the plane by the kernel's own curve/plane solve,
/// over the edge's interval and within the edge's tolerance (the tube that holds the exact
/// edge), so a stretch within that tube of the plane is [`PlaneCrossing::Along`]. The
/// points are the curve's at the solve's parameters. A crossing within the edge's
/// tolerance of one of its vertices names that vertex and takes the interval's end as its
/// parameter, so two edges meeting at a vertex on the plane name the same vertex.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a point or normal that isn't finite, a normal of no
/// direction (the plane's axes are undefined for it) or an edge without a curve;
/// [`SolidError::NotFound`] for a dangling edge; the solve's own errors, including
/// [`SolidError::Unported`] for a curve type it doesn't solve.
pub fn edge_plane_crossings(
    k: &Kernel,
    brep: &Brep,
    id: EdgeId,
    point: Point3,
    normal: Vec3,
) -> Result<Vec<PlaneCrossing>> {
    if point.is_undef() || normal.is_undef() {
        return Err(SolidError::invalid_input(
            OP,
            "the plane's point and normal must be finite",
        ));
    }
    // The plane's axes come from this step; it fails for a normal of no direction.
    if normal.make_unit_ortho_vectors(None).is_err() {
        return Err(SolidError::invalid_input(
            OP,
            "the plane's normal has no direction",
        ));
    }
    let edge = brep.edge(id)?;
    // The edge's evaluation copy carries the edge's tolerance: the solve builds its curve tree
    // to half of it (`SmTol::GetApproxTol3d` through the curve's edge), where the record's own
    // curve gives the system's. The tube a touch is found in is `tol`, passed to the solve.
    let curve = edge::evaluation_curve(brep, id)?
        .ok_or(SolidError::invalid_input(OP, "the edge has no curve"))?;
    let curve = &curve;
    // An edge made without a tolerance is solved to the kernel's zero.
    let tol = edge.tolerance.max(EFF_ZERO);
    // The ends come from the edge uses: a closed edge's two ends are one vertex after the
    // glue that closes it (`SmEdge::GetVertices`).
    let (first_vertex, last_vertex) = edge::start_end_vertices(brep, id)?;
    let ends = [
        (edge.interval.min(), first_vertex),
        (edge.interval.max(), last_vertex),
    ];
    let end = |parameter: f64| -> Result<CrossingEnd> {
        let at = curve.evaluate_point(k, parameter)?;
        // The end nearest along the edge whose vertex holds the point: a closed edge's two
        // ends are one vertex, and a stretch from one to the other keeps both.
        let mut snapped: Option<(f64, VertexId)> = None;
        for (end_parameter, vertex) in ends {
            let Some(vertex) = vertex else { continue };
            let nearer = snapped
                .is_none_or(|(p, _)| (end_parameter - parameter).abs() < (p - parameter).abs());
            if nearer && brep.vertex(vertex)?.point.distance(at) <= tol {
                snapped = Some((end_parameter, vertex));
            }
        }
        Ok(match snapped {
            Some((end_parameter, vertex)) => CrossingEnd {
                parameter: end_parameter,
                point: curve.evaluate_point(k, end_parameter)?,
                vertex: Some(vertex),
            },
            None => CrossingEnd {
                parameter,
                point: at,
                vertex: None,
            },
        })
    };
    let plane = crate::surface::plane::p1::Plane::from_normal(point, normal);
    let solutions = crate::curve::curve::p4::plane_global_curve_intersect(
        k,
        &plane,
        curve,
        &edge.interval,
        tol,
    )?;
    let mut crossings = Vec::new();
    for (solution_type, start, finish) in solutions {
        let first = start.parameters.first().copied().unwrap_or(0.0);
        match solution_type {
            SolutionType::SingleValue => crossings.push(PlaneCrossing::Point(end(first)?)),
            SolutionType::RangeOfValues => {
                let last = finish.parameters.first().copied().unwrap_or(first);
                let (start, end) = (end(first.min(last))?, end(first.max(last))?);
                crossings.push(if start.parameter == end.parameter {
                    PlaneCrossing::Point(start)
                } else {
                    PlaneCrossing::Along { start, end }
                });
            }
            // The plane solve reports points and ranges only; anything else is not a crossing.
            _ => {}
        }
    }
    crossings.sort_by(|a, b| first_parameter(a).total_cmp(&first_parameter(b)));
    // A closed edge's two ends are one vertex: a crossing there can come from both.
    crossings.dedup();
    Ok(crossings)
}

/// Where a crossing starts along its edge.
fn first_parameter(crossing: &PlaneCrossing) -> f64 {
    match crossing {
        PlaneCrossing::Point(p) => p.parameter,
        PlaneCrossing::Along { start, .. } => start.parameter,
    }
}

/// Where `curve`, over `interval`, meets the surface of face `face` near the curve's parameter
/// `near`, as a point of edge `edge` (not upstream): the curve's parameter there. The face is one
/// of the edge's faces. Its surface holds the exact edge, where the edge's curve holds it only to
/// the edge's tolerance (a traced intersection's curve is an approximation of it). So a curve
/// that lies on the edge's other face, as a contour lies on a sphere or a silhouette on a cone,
/// meets the exact edge where it meets this surface.
///
/// The solve is the kernel's local curve/surface intersection (`Surface::local_curve_intersect`):
/// Newton on the gap from `near` and the face's point nearest the curve's point there, at most
/// [`LOCAL_CURVE_INTERSECT_STEPS`](crate::surface::surface::p6::LOCAL_CURVE_INTERSECT_STEPS)
/// steps, to `EFF_ZERO / 10`, or a closest-point solve where the curve lies within 5 degrees of
/// the surface's tangent plane. The edge's tolerance only accepts the answer: the curve's point
/// and the surface's must be within it of each other, and the point within it of the edge's curve
/// (the tube that holds the exact edge). It moves no answer.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `near` that isn't finite; [`SolidError::NotFound`] for a
/// dangling edge or face; a query failure for a face without a surface, and for a point the solve
/// finds farther than the edge's tolerance from the edge (another crossing, not this edge's);
/// [`SolidError::NotConverged`] when the solve finds no point within the edge's tolerance of the
/// surface; those of the drop onto the surface and of the solves.
pub fn edge_crossing_on_face(
    k: &Kernel,
    brep: &Brep,
    edge: EdgeId,
    face: FaceId,
    curve: &Curve,
    interval: &Extent1d,
    near: f64,
) -> Result<f64> {
    const OP_CROSSING: &str = "query::api_queries::edge_crossing_on_face";
    if !near.is_finite() {
        return Err(SolidError::invalid_input(
            OP_CROSSING,
            "the curve's parameter must be finite",
        ));
    }
    // An edge made without a tolerance is held to the kernel's zero, as in the plane crossing.
    let tol = brep.edge(edge)?.tolerance.max(EFF_ZERO);
    let surface = face::surface(brep, face)?
        .ok_or_else(|| SolidError::query(OP_CROSSING, QueryFailure::FaceWithoutSurface))?
        .clone_for_evaluation()?;
    let domain = face::uv_domain(brep, face)?;
    // The solve's start on the surface: the point nearest the curve's point at `near`, in the
    // face's own parameters (a seam's point has two; the one its domain moves least).
    let nearest = surface_closest_point(k, &surface, curve.evaluate_point(k, near)?)?;
    let mut start: Option<(f64, Point2)> = None;
    for &uv in &nearest.uvs {
        let inside = domain.clamp_point(uv);
        let moved = uv.distance(inside);
        if start.is_none_or(|(least, _)| moved < least) {
            start = Some((moved, inside));
        }
    }
    let (_, uv) = start.ok_or_else(|| {
        SolidError::query(OP_CROSSING, QueryFailure::Defect { why: "surface_closest_point returns at least the best solution's parameters or fails, so there is a start to choose from" })
    })?;
    let hit = surface
        .local_curve_intersect(k, &domain, curve, interval, tol, uv, near)?
        .ok_or(SolidError::NotConverged {
            operation: OP_CROSSING,
            iterations: crate::surface::surface::p6::LOCAL_CURVE_INTERSECT_STEPS,
        })?;
    // The tube that holds the exact edge: a point outside it is another crossing, not this edge's.
    // Written to accept, so a distance that isn't a number refuses.
    let on_edge = edge_closest_point(k, brep, edge, curve.evaluate_point(k, hit.t)?)?;
    if on_edge.closest.distance <= tol {
        Ok(hit.t)
    } else {
        Err(SolidError::query(
            OP_CROSSING,
            QueryFailure::CrossingOffEdge,
        ))
    }
}

/// Parameter interval (`SmApiEdgeParameterRange`); dangling ids are errors.
pub fn edge_parameter_range(brep: &Brep, id: EdgeId) -> Result<Extent1d> {
    Ok(brep.edge(id)?.interval)
}

/// Classifies a parameter (`SmApiEdgeClassifyParameter`). Vertices are tested
/// first with strict distance comparisons, including parameters outside the edge
/// interval. An ordinary evaluation failure falls through to interval containment.
pub fn edge_classify_parameter(
    k: &Kernel,
    brep: &Brep,
    id: EdgeId,
    parameter: f64,
) -> Result<PointClassType> {
    let e = brep.edge(id)?;
    let curve = e.curve.as_ref().ok_or_else(|| {
        crate::error::Failure::new(OP, QueryFailure::EdgeWithoutCurve)
            .with_status(crate::error::SM_ERR)
            .into_error()
    })?;
    if let Some(point) = ignored(curve.evaluate_point(k, parameter))? {
        for v in [edge::start_vertex(brep, id)?, edge::end_vertex(brep, id)?]
            .into_iter()
            .flatten()
        {
            let tolerance = crate::topology::vertex::tolerance(brep, v)?;
            if point.distance(brep.vertex(v)?.point) < tolerance {
                return Ok(PointClassType::Vertex);
            }
        }
    }
    Ok(if e.interval.contains_value(parameter, 0.0) {
        PointClassType::Edge
    } else {
        PointClassType::Unknown
    })
}

/// Unit tangent (`SmApiEdgeTangent`), evaluating from the left as upstream.
/// A missing curve, evaluation failure or zero derivative returns an error.
pub fn edge_tangent(k: &Kernel, brep: &Brep, id: EdgeId, parameter: f64) -> Result<Vec3> {
    let curve = brep.edge(id)?.curve.as_ref().ok_or_else(|| {
        crate::error::Failure::new(OP, QueryFailure::EdgeWithoutCurve)
            .with_status(crate::error::SM_ERR)
            .into_error()
    })?;
    let values = curve.evaluate(k, parameter, 1, true, true)?;
    values
        .get(1)
        .copied()
        .ok_or_else(|| SolidError::query(OP, QueryFailure::Defect { why: "the curve evaluation, asked for the first derivative, returned fewer, though an evaluation that succeeds returns every order it is asked for" }))?
        .unitize()
}

/// Vertex position (`SmApiVertexGetPoint`); dangling ids are errors.
pub fn vertex_get_point(brep: &Brep, id: VertexId) -> Result<Point3> {
    Ok(brep.vertex(id)?.point)
}

/// A distance with a proved bound on its rounding: the exact distance between the
/// stated points is in `[value - bound, value + bound]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Distance {
    /// The distance as rounded, bit for bit `Vec3::distance` of the same points.
    pub value: f64,
    /// A proved bound on `|value - exact|`, finite and not negative.
    pub bound: f64,
}

/// Whether the endless line through `origin` along `dir` meets the box with corners `min` and
/// `max` (in any order), each side counting `share` of the box's size beyond it
/// ([`Extent3d::meets_line`]). Never for a zero `dir`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a coordinate, or a `share`, that is not finite.
pub fn line_meets_box(
    min: Point3,
    max: Point3,
    origin: Point3,
    dir: Vec3,
    share: f64,
) -> Result<bool> {
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if ![min, max, origin, dir].into_iter().all(finite) || !share.is_finite() {
        return Err(SolidError::invalid_input(OP, "non-finite line or box"));
    }
    Ok(Extent3d::from_points(min, max).meets_line(origin, dir, share))
}

/// The distance between `a` and `b` with a proved bound on its rounding (not
/// upstream). The value is `a.distance(b)` bit for bit; the bound comes from the same
/// sum of squares in rounded interval arithmetic
/// ([`crate::blend::fillet_section::interval`]), so it holds below the normal range
/// too, where a squared difference underflows.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite coordinate, or a distance that
/// overflows.
pub fn point_distance(a: Point3, b: Point3) -> Result<Distance> {
    use crate::blend::fillet_section::interval::{cmax, round_up, Ivl};
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !finite(a) || !finite(b) {
        return Err(SolidError::invalid_input(OP, "non-finite point"));
    }
    let value = a.distance(b);
    let square = |x: f64, y: f64| {
        let d = Ivl::from(x) - Ivl::from(y);
        d * d
    };
    let exact = (square(a.x, b.x) + square(a.y, b.y) + square(a.z, b.z)).sqrt();
    // each difference rounded up: the bound is at least each end's distance from value
    let bound = cmax(round_up(exact.hi - value), round_up(value - exact.lo));
    if !value.is_finite() || !bound.is_finite() {
        return Err(SolidError::invalid_input(OP, "distance overflows"));
    }
    Ok(Distance {
        value,
        bound: cmax(bound, 0.0),
    })
}

/// The vector from point `from` to point `to`.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a non-finite input or a displacement that overflows.
pub fn point_displacement(from: Point2, to: Point2) -> Result<Vec2> {
    if !from.x.is_finite() || !from.y.is_finite() || !to.x.is_finite() || !to.y.is_finite() {
        return Err(SolidError::invalid_input(OP, "non-finite point"));
    }
    let displacement = to - from;
    if !displacement.x.is_finite() || !displacement.y.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "point displacement overflows",
        ));
    }
    Ok(displacement)
}

/// Point and unit tangent sampled along a curve at a requested arc length
/// ([`curve_point_at_arc_length`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurveArcSample {
    /// Kernel parameter of the sampled point.
    pub parameter: f64,
    /// Point on the curve at `parameter`.
    pub point: Point3,
    /// Unit tangent at `parameter`, when the derivative is non-zero and finite.
    pub tangent: Option<Vec3>,
    /// `true` when the requested arc length reached past the end of the interval.
    pub past_end: bool,
}

/// Exact arc length of `curve` over `interval` using [`Curve::length`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite or decreasing interval endpoints, or those of
/// [`Curve::length`].
pub fn curve_arc_length(k: &Kernel, curve: &Curve, interval: &Extent1d) -> Result<f64> {
    let (lo, hi) = (interval.min(), interval.max());
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return Err(SolidError::invalid_input(OP, "invalid curve interval"));
    }
    curve.length(k, interval, 1e-9)
}

/// Sample `curve` over `interval` at `distance` arc length from its start (or from its end when
/// `from_end` is `true`), using [`Curve::find_parameter_at_arc_length`] and [`Curve::evaluate`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs or negative `distance`, or those of
/// [`Curve::find_parameter_at_arc_length`] and [`Curve::evaluate`].
pub fn curve_point_at_arc_length(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    from_end: bool,
    distance: f64,
) -> Result<CurveArcSample> {
    let (lo, hi) = (interval.min(), interval.max());
    if !(lo.is_finite() && hi.is_finite() && lo <= hi && distance.is_finite() && distance >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "invalid arc-length sample input",
        ));
    }
    let start_param = if from_end { hi } else { lo };
    let (param, past_end) = if distance == 0.0 || (hi - lo).abs() <= EFF_ZERO {
        (start_param, distance > 0.0)
    } else {
        let signed = if from_end { -distance } else { distance };
        let res = curve.find_parameter_at_arc_length(k, start_param, signed)?;
        let clamped = res.end_param.max(lo).min(hi);
        let past = res.past_end || res.end_param < lo - EFF_ZERO || res.end_param > hi + EFF_ZERO;
        (clamped, past)
    };
    let derivs = curve.evaluate(k, param, 1, from_end, false)?;
    let pt = derivs
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "curve evaluation returned no point"))?;
    let tangent = derivs.get(1).copied().and_then(|d| {
        let len = d.length();
        (len > EFF_ZERO && len.is_finite()).then_some(d * (1.0 / len))
    });
    Ok(CurveArcSample {
        parameter: param,
        point: pt,
        tangent,
        past_end,
    })
}

/// `curve`'s arc length over `interval` and the point halfway along it: [`curve_arc_length`],
/// then [`curve_point_at_arc_length`] at half that length from the start. `Ok(None)` where the
/// length is not finite and positive or the point is not finite.
///
/// # Errors
/// Those of [`curve_arc_length`] and [`curve_point_at_arc_length`].
pub fn curve_length_and_midpoint(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
) -> Result<Option<(f64, Point3)>> {
    let length = curve_arc_length(k, curve, interval)?;
    if !(length.is_finite() && length > 0.0) {
        return Ok(None);
    }
    let mid = curve_point_at_arc_length(k, curve, interval, false, length * 0.5)?.point;
    Ok((mid.x.is_finite() && mid.y.is_finite() && mid.z.is_finite()).then_some((length, mid)))
}

/// Measure `curve`'s total arc length over `interval` and sample it at each fraction in
/// `fractions` (clamped to `[0, 1]`).
///
/// # Errors
/// [`SolidError::InvalidInput`] for invalid interval endpoints or non-finite fractions, or those
/// of [`curve_arc_length`] and [`curve_point_at_arc_length`].
pub fn curve_samples_at_fractions(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    fractions: &[f64],
) -> Result<(f64, Vec<CurveArcSample>)> {
    if fractions.iter().any(|f| !f.is_finite()) {
        return Err(SolidError::invalid_input(OP, "non-finite sample fraction"));
    }
    let total = curve_arc_length(k, curve, interval)?;
    let mut out = Vec::new();
    for &f in fractions {
        let dist = total * f.clamp(0.0, 1.0);
        out.push(curve_point_at_arc_length(k, curve, interval, false, dist)?);
    }
    Ok((total, out))
}

fn finite_point2(p: Point2) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

fn lift_2d(p: Point2) -> Point3 {
    Point3::new(p.x, p.y, 0.0)
}

fn extent_of_polyline_2d(points: &[Point2]) -> Result<Option<Extent2d>> {
    for &p in points {
        if !finite_point2(p) {
            return Err(SolidError::invalid_input(OP, "non-finite polyline point"));
        }
    }
    if points.is_empty() {
        return Ok(None);
    }
    let mut ext = Extent2d::new();
    for &p in points {
        ext.add_point(p);
    }
    Ok(Some(ext))
}

/// Axis-aligned bounding box `(min, max)` of a 2D polyline via [`Extent2d`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for a non-finite coordinate.
pub fn polyline_2d_bounds(points: &[Point2]) -> Result<Option<(Point2, Point2)>> {
    Ok(extent_of_polyline_2d(points)?.map(|ext| (ext.min(), ext.max())))
}

/// Distance and closest point from `point` to a 2D polyline via [`segment_point_distance`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs.
pub fn polyline_2d_closest_point(
    point: Point2,
    points: &[Point2],
) -> Result<Option<(f64, Point2)>> {
    if !finite_point2(point) {
        return Err(SolidError::invalid_input(OP, "non-finite query point"));
    }
    for &p in points {
        if !finite_point2(p) {
            return Err(SolidError::invalid_input(OP, "non-finite polyline point"));
        }
    }
    let p3 = lift_2d(point);
    let mut best: Option<(f64, Point2)> = None;
    for (&seg_a, &seg_b) in points.iter().zip(points.iter().skip(1)) {
        let (d, t) = segment_point_distance(lift_2d(seg_a), lift_2d(seg_b), p3);
        let proj = seg_a + (seg_b - seg_a) * t;
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, proj));
        }
    }
    Ok(best.or_else(|| points.first().map(|&q| (point.distance(q), q))))
}

/// Intersection point of two 2D line segments via [`segment_segment_intersect`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs or negative tolerance, or those of
/// [`segment_segment_intersect`].
pub fn segment_2d_intersection(
    a1: Point2,
    a2: Point2,
    b1: Point2,
    b2: Point2,
    tol: f64,
) -> Result<Option<Point2>> {
    if !(finite_point2(a1)
        && finite_point2(a2)
        && finite_point2(b1)
        && finite_point2(b2)
        && tol.is_finite()
        && tol >= 0.0)
    {
        return Err(SolidError::invalid_input(
            OP,
            "invalid segment intersection input",
        ));
    }
    let hits = segment_segment_intersect(lift_2d(a1), lift_2d(a2), lift_2d(b1), lift_2d(b2), tol)?;
    Ok(hits.first().map(|p| Point2::new(p.x, p.y)))
}

/// All segment-segment intersections between two 2D polylines via [`Extent2d`] culling and
/// [`segment_segment_intersect`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs or negative tolerance, or those of
/// [`segment_segment_intersect`].
pub fn polyline_2d_crossings(a: &[Point2], b: &[Point2], tol: f64) -> Result<Vec<Point2>> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "invalid polyline crossing tolerance",
        ));
    }
    let Some(ext_a) = extent_of_polyline_2d(a)? else {
        return Ok(Vec::new());
    };
    let Some(ext_b) = extent_of_polyline_2d(b)? else {
        return Ok(Vec::new());
    };
    if a.len() < 2 || b.len() < 2 || ext_a.are_disjoint(&ext_b, tol) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for (&a0, &a1) in a.iter().zip(a.iter().skip(1)) {
        let seg_ext = Extent2d::from_points(a0, a1);
        if seg_ext.are_disjoint(&ext_b, tol) {
            continue;
        }
        for (&b0, &b1) in b.iter().zip(b.iter().skip(1)) {
            let other_ext = Extent2d::from_points(b0, b1);
            if seg_ext.are_disjoint(&other_ext, tol) {
                continue;
            }
            let hits =
                segment_segment_intersect(lift_2d(a0), lift_2d(a1), lift_2d(b0), lift_2d(b1), tol)?;
            if let Some(p) = hits.first() {
                out.push(Point2::new(p.x, p.y));
            }
        }
    }
    Ok(out)
}

/// Analytic 2D tangent contact point between segment `[a, b]` and circle `(center, radius)` via
/// [`segment_point_distance`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs or negative radius/tolerance.
pub fn tangent_contact_line_circle_2d(
    a: Point2,
    b: Point2,
    center: Point2,
    radius: f64,
    tol: f64,
) -> Result<Option<Point2>> {
    if !(finite_point2(a)
        && finite_point2(b)
        && finite_point2(center)
        && radius.is_finite()
        && radius >= 0.0
        && tol.is_finite()
        && tol >= 0.0)
    {
        return Err(SolidError::invalid_input(
            OP,
            "invalid line-circle tangent input",
        ));
    }
    let (d, t) = segment_point_distance(lift_2d(a), lift_2d(b), lift_2d(center));
    Ok(((d - radius).abs() <= tol).then(|| a + (b - a) * t))
}

/// Analytic 2D tangent contact point between two circles `(c1, r1)` and `(c2, r2)` via
/// [`circle_coplanar_circle_intersect_in_contact`].
///
/// # Errors
/// [`SolidError::InvalidInput`] for non-finite inputs or negative radii/tolerance, or those of
/// [`circle_coplanar_circle_intersect_in_contact`].
pub fn tangent_contact_circle_circle_2d(
    c1: Point2,
    r1: f64,
    c2: Point2,
    r2: f64,
    tol: f64,
) -> Result<Option<Point2>> {
    if !(finite_point2(c1)
        && finite_point2(c2)
        && r1.is_finite()
        && r1 >= 0.0
        && r2.is_finite()
        && r2 >= 0.0
        && tol.is_finite()
        && tol >= 0.0)
    {
        return Err(SolidError::invalid_input(
            OP,
            "invalid circle-circle tangent input",
        ));
    }
    match circle_coplanar_circle_intersect_in_contact(
        Vec3::Z,
        lift_2d(c1),
        r1,
        lift_2d(c2),
        r2,
        tol,
        tol,
    )? {
        CircleCircle::Tangent(p) => Ok(Some(Point2::new(p.x, p.y))),
        CircleCircle::None | CircleCircle::Crossing(..) | CircleCircle::Coincident => Ok(None),
    }
}

/// The largest distance from `point` to a point of the box with opposite corners `a`
/// and `b`: to its farthest corner ([`Extent3d::max_distance_to_point`]; not upstream).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite coordinate.
pub fn box_max_distance_to_point(a: Point3, b: Point3, point: Point3) -> Result<f64> {
    cad_geom::vector::box_max_distance_to_point(a.to_array(), b.to_array(), point.to_array())
        .ok_or_else(|| SolidError::invalid_input(OP, "non-finite point"))
}

/// The farthest of the points `from` from the plane through `origin` square to `normal` (any
/// length): how long an extension from them must be, at the least, to reach the plane from
/// each, a path on a surface being never shorter than the straight distance (not upstream).
/// 0 for no points. The normal is made unit first, scaled, so a normal however long or short
/// does not overflow a distance that is itself a double; the reduction is the open maths crate's
/// ([`cad_geom::plane_geom::farthest_from_plane`]).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite coordinate, a normal of no length, or a
/// distance that is not a finite double.
pub fn farthest_from_plane(from: &[Point3], origin: Point3, normal: Vec3) -> Result<f64> {
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    // the direction scaled by its largest coordinate first: any finite non-zero length
    let unit = normal.length_and_unit().map(|(_, unit)| unit);
    let (Some(unit), true) = (unit, from.iter().all(|p| finite(*p)) && finite(origin)) else {
        return Err(SolidError::invalid_input(
            OP,
            "non-finite point or a normal of no length",
        ));
    };
    if from.is_empty() {
        return Ok(0.0);
    }
    match cad_geom::plane_geom::farthest_from_plane(
        cad_values::Vec3::from(origin),
        cad_values::Vec3::from(unit),
        from.iter().map(|&p| cad_values::Vec3::from(p)),
    ) {
        Some((d, _, _)) if d.is_finite() => Ok(d),
        _ => Err(SolidError::invalid_input(
            OP,
            "a distance from the plane too large for a double",
        )),
    }
}

/// The farthest of the points `from` from the box with opposite corners `a` and `b` (0 for a
/// point inside it): how long an extension from them must be, at the least, to reach anything
/// within the box from each ([`farthest_from_plane`]; not upstream). 0 for no points.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite coordinate, or a distance that is not a
/// finite double. Each distance is the length of its gaps scaled by the largest first
/// ([`cad_geom::vector::length_and_unit`]), so it does not overflow where it is itself a
/// double. [`Extent3d::min_distance`] squares unscaled and is left as it is: its many callers'
/// results would move by a rounding.
pub fn farthest_from_box(from: &[Point3], a: Point3, b: Point3) -> Result<f64> {
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if !from.iter().all(|p| finite(*p)) || !finite(a) || !finite(b) {
        return Err(SolidError::invalid_input(OP, "non-finite point"));
    }
    let target = Extent3d::from_points(a, b);
    // how far `v` lies outside `lo..hi` (0 within)
    let gap = |v: f64, lo: f64, hi: f64| (lo - v).max(v - hi).max(0.0);
    let far = from
        .iter()
        .map(|p| {
            let g = [
                gap(p.x, target.min.x, target.max.x),
                gap(p.y, target.min.y, target.max.y),
                gap(p.z, target.min.z, target.max.z),
            ];
            let [gx, gy, gz] = g;
            let m = gx.max(gy).max(gz);
            if !m.is_finite() {
                // a gap past the largest double (refused below)
                return m;
            }
            // the gaps' length, scaled by the largest first (the open maths crate's); none
            // for no gap: inside
            cad_geom::vector::length_and_unit(g).map_or(0.0, |(length, _)| length)
        })
        .fold(0.0, f64::max);
    if far.is_finite() {
        Ok(far)
    } else {
        Err(SolidError::invalid_input(
            OP,
            "a distance from the box too large for a double",
        ))
    }
}

/// The distance from vertex `id`'s point to `point`, as [`point_distance`] (not
/// upstream; the point picks' vertex distance).
///
/// # Errors
///
/// Those of [`point_distance`]; [`SolidError::NotFound`] for a dangling id.
pub fn vertex_distance(brep: &Brep, id: VertexId, point: Point3) -> Result<Distance> {
    point_distance(brep.vertex(id)?.point, point)
}

/// [`edgeuse_face_frame`]'s result.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeuseFaceFrame {
    /// The surface parameters of the edge use's point (its UV trim curve's), where
    /// the normal is taken.
    pub uv: Point2,
    /// The face's unit normal there, turned by the faceuse's sense, with its proved
    /// bound ([`crate::query::normal`]).
    pub normal: UnitVector,
}

/// The unit normal, at the edge parameter `parameter`, of the face edge use `eu`
/// bounds, in the sense of `faceuse` (one of that face's two uses): the surface normal
/// at the edge use's point on the surface ([`evaluate_binormal`]'s (u, v)), unitised,
/// negated where `faceuse` is opposite to the surface, and certified against the exact
/// normal there in `faceuse`'s sense ([`crate::query::normal::certify`] with
/// [`Sense::Reversed`] for a use opposite to the surface: the sense is the use's
/// orientation, proved, never taken from the value). Not upstream (the point picks' and
/// chamfer sides' face normal at an edge). The binormal is not returned: it is not yet
/// certified.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use bounding no face, a `faceuse` of another
/// face, a face without a surface, or a zero normal; [`SolidError::Unsupported`] for a
/// `faceuse` whose orientation is `Unknown` (no sense to prove); those of [`evaluate_binormal`],
/// the surface normal and [`crate::query::normal::certify`].
pub fn edgeuse_face_frame(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    faceuse: FaceuseId,
) -> Result<EdgeuseFaceFrame> {
    edgeuse_face_frame_in(k, &mut brep.into(), eu, parameter, faceuse)
}

fn edgeuse_face_frame_in(
    k: &Kernel,
    brep: &mut LazyBrep<'_>,
    eu: EdgeuseId,
    parameter: f64,
    faceuse: FaceuseId,
) -> Result<EdgeuseFaceFrame> {
    let f = eu::face(brep.get(), eu)?
        .ok_or_else(|| SolidError::invalid_input(OP, "edge use bounds no face"))?;
    let at = evaluate_binormal_in(k, brep, eu, parameter, false, BinormalOptions::default())?;
    let uv = at.eval.uv;
    Ok(EdgeuseFaceFrame {
        uv,
        normal: face_normal_at_uv(k, brep.get(), f, uv, faceuse)?,
    })
}

/// A face's unit normal at its surface parameters, in the chosen face use's sense.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a use of another face, a missing surface or a zero
/// normal; [`SolidError::Unsupported`] for an unknown face-use orientation; those of
/// surface evaluation and [`crate::query::normal::certify`].
pub fn face_normal_at_uv(
    k: &Kernel,
    brep: &Brep,
    f: FaceId,
    uv: Point2,
    faceuse: FaceuseId,
) -> Result<UnitVector> {
    let use_ = brep.faceuse(faceuse)?;
    if use_.face != Some(f) {
        return Err(SolidError::invalid_input(OP, "a faceuse of another face"));
    }
    let (sign, sense) = match use_.orientation {
        OrientType::Same => (1.0, Sense::Surface),
        OrientType::Opposite => (-1.0, Sense::Reversed),
        OrientType::Unknown => {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a faceuse whose orientation is unknown has no proved sense",
            });
        }
    };
    let surface = brep
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without a surface"))?;
    let n = qbrep::evaluate_surface_normal(k, Some(surface), uv)?;
    let len = n.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(SolidError::invalid_input(OP, "zero normal"));
    }
    certify_normal(k, surface, uv, n * (sign / len), sense)
}

/// [`face_normal_at_uv`] after clamping a finite solver parameter `uv` to the face
/// surface's natural UV domain (classification drops may accept a parameter up to UV
/// tolerance past a domain boundary).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an uninitialised or non-finite `uv`, or a missing
/// surface; those of [`face_normal_at_uv`] and the surface's natural UV domain.
pub fn face_normal_at_clamped_uv(
    k: &Kernel,
    brep: &Brep,
    f: FaceId,
    uv: Point2,
    faceuse: FaceuseId,
) -> Result<UnitVector> {
    if !uv.is_initialized() || !uv.x.is_finite() || !uv.y.is_finite() {
        return Err(SolidError::invalid_input(OP, "parameter is not finite"));
    }
    let surface = brep
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without a surface"))?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let uv = domain.clamp_point(uv);
    face_normal_at_uv(k, brep, f, uv, faceuse)
}

/// Cached kernel face boxes for narrowing point queries in the supplied face order.
/// A box hit is only a candidate: callers still test the face's exact trimmed area.
/// The cache is valid while the faces' geometry and topology stay unchanged.
#[derive(Debug, Default)]
pub struct FacePointCandidates {
    bounds: Vec<(usize, FaceId, Extent3d)>,
}

impl FacePointCandidates {
    /// Build each face's kernel box once, or just `selected`'s box when given.
    /// Indices refer to the supplied `faces` order, including when it differs from
    /// the B-rep's native face order. The default cache contains no faces.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a selected index past `faces`; those of
    /// [`face_bounding_box`].
    pub fn new(k: &Kernel, brep: &Brep, faces: &[FaceId], selected: Option<usize>) -> Result<Self> {
        if selected.is_some_and(|i| i >= faces.len()) {
            return Err(SolidError::invalid_input(
                OP,
                "selected face index is out of range",
            ));
        }
        let mut bounds = Vec::new();
        for (index, &face) in faces.iter().enumerate() {
            if selected.is_some_and(|i| i != index) {
                continue;
            }
            bounds.push((index, face, face_bounding_box(k, brep, face, false)?));
        }
        Ok(Self { bounds })
    }

    /// Faces whose boxes contain `point` within `tolerance`, in supplied face order.
    /// `selected` restricts the result to that cached index; an uncached index gives
    /// no candidates. No face boxes or B-rep snapshots are rebuilt per point.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a non-finite point or a tolerance that is
    /// not finite and non-negative.
    pub fn at_point(
        &self,
        point: Point3,
        tolerance: f64,
        selected: Option<usize>,
    ) -> Result<impl Iterator<Item = (usize, FaceId)> + '_> {
        if point.is_undef() || !(tolerance.is_finite() && tolerance >= 0.0) {
            return Err(SolidError::invalid_input(
                OP,
                "point and non-negative tolerance must be finite",
            ));
        }
        Ok(self
            .bounds
            .iter()
            .filter(move |(index, _, bounds)| {
                selected.is_none_or(|i| i == *index) && bounds.contains_point(point, tolerance)
            })
            .map(|(index, face, _)| (*index, *face)))
    }
}

/// The unit normal at `point` on the trimmed face `f`, within `tolerance`,
/// in the sense of `faceuse`; `None` when the point is off that face. The existing
/// point/face classifier supplies the surface parameters, including at edges.
///
/// # Errors
///
/// Those of [`crate::query::face::p1::point_3d_classify_at`] and
/// [`edgeuse_face_frame`] (a singular normal or an unproved face-use sense).
pub fn face_normal_at_point(
    k: &Kernel,
    brep: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
    faceuse: FaceuseId,
) -> Result<Option<UnitVector>> {
    let Some(uv) = face_parameters_at_point(k, brep, f, point, tolerance)? else {
        return Ok(None);
    };
    face_normal_at_uv(k, brep, f, uv, faceuse).map(Some)
}

/// The line face `f`'s normal lies on at `point`, as a unit vector along it in either sense, or
/// `None` when `point` is not on the trimmed face within `tolerance`: for a caller that steps off
/// the face both ways. It is the evaluator's normal without [`face_normal_at_point`]'s proof, so
/// it is there on the surfaces that proof refuses: a blend whose definition is not enclosed, and
/// an offset surface. The latter's evaluator returns its base's normal `n`, and `S + d n` moves
/// by `S_u + d n_u`, square to `n`, so a fold of the offset turns the sense and not the line.
///
/// # Errors
///
/// Those of [`face_parameters_at_point`] and of the surface evaluation;
/// [`SolidError::InvalidInput`] for a zero normal.
pub fn face_normal_line_at_point(
    k: &Kernel,
    brep: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Vec3>> {
    let Some(uv) = face_parameters_at_point(k, brep, f, point, tolerance)? else {
        return Ok(None);
    };
    let n = qbrep::evaluate_surface_normal(k, face::surface(brep, f)?, uv)?;
    let len = n.length();
    if !(len > 0.0 && len.is_finite()) {
        return Err(SolidError::invalid_input(OP, "zero normal"));
    }
    Ok(Some(n * (1.0 / len)))
}

/// Whether unit normals `n` and `m`, two faces' at one point, are apart by more than the
/// angle whose cosine is `max_cos`, either way round: |n · m| < `max_cos`, so the faces pass
/// through each other there rather than touch or lie on one another. Cosines are compared; no
/// angle is taken.
#[must_use]
pub fn normals_cross(n: Vec3, m: Vec3, max_cos: f64) -> bool {
    n.dot(m).abs() < max_cos
}

/// The least side of face `face`'s reach box ([`face_reach_box`]): a measure of the face that a
/// long side does not raise (a tall narrow face's width, not its height).
///
/// # Errors
///
/// Those of [`face_reach_box`].
pub fn face_reach_box_least_side(k: &Kernel, brep: &Brep, face: FaceId) -> Result<f64> {
    let x = face_reach_box(k, brep, face)?;
    Ok(crate::math::min3(x.x_length(), x.y_length(), x.z_length()))
}

/// Surface parameters of `point` on trimmed face `f` within `tolerance`, or `None`
/// off the face. Shares [`face_normal_at_point`]'s membership test so a caller can
/// establish membership before choosing a material-side face use.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a non-finite point or a tolerance that is not
/// finite and positive; those of [`crate::query::face::p1::point_3d_classify_at`]
/// and surface evaluation.
pub fn face_parameters_at_point(
    k: &Kernel,
    brep: &mut Brep,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<Point2>> {
    if point.is_undef() || !(tolerance.is_finite() && tolerance > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "point and positive tolerance must be finite",
        ));
    }
    let mut pc = PointClassification::new(tolerance);
    let Some(uv) = crate::query::face::p1::point_3d_classify_at(
        k,
        brep,
        f,
        point,
        tolerance,
        true,
        &mut pc,
        crate::query::face::p1::Point3dClassifyOptions::default(),
    )?
    else {
        return Ok(None);
    };
    if !matches!(
        pc.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    ) {
        return Ok(None);
    }
    let surface = face::surface(brep, f)?
        .ok_or_else(|| SolidError::invalid_input(OP, "face without a surface"))?;
    if point.distance(surface.evaluate_point(k, uv)?) > tolerance {
        return Ok(None);
    }
    Ok(Some(uv))
}

/// [`edgeuse_face_frame`] of face `f`'s use of edge `e`, at the middle of the edge's
/// interval, in the sense of `faceuse` (not upstream: the parameter an application's
/// face normal at an edge is taken at).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge that does not bound `f` or an edge interval
/// that is not finite; those of [`edgeuse_face_frame`].
pub fn face_normal_at_edge(
    k: &Kernel,
    brep: &mut Brep,
    e: EdgeId,
    f: FaceId,
    faceuse: FaceuseId,
) -> Result<EdgeuseFaceFrame> {
    face_normal_at_edge_in(k, &mut brep.into(), e, f, faceuse)
}

/// [`face_normal_at_edge`] with deferred B-rep edits.
///
/// # Errors
/// Those of [`face_normal_at_edge`], or [`SolidError::PreparationRequired`] if the
/// query needs to build a trim or face cache on a [`LazyBrep::Prepared`] body.
pub fn face_normal_at_edge_in(
    k: &Kernel,
    brep: &mut LazyBrep<'_>,
    e: EdgeId,
    f: FaceId,
    faceuse: FaceuseId,
) -> Result<EdgeuseFaceFrame> {
    let eu = edge::edgeuse_of_face(brep.get(), e, Some(f))?
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge does not bound the face"))?;
    let ivl = brep.get().edge(e)?.interval;
    let t = 0.5 * (ivl.min() + ivl.max());
    if !t.is_finite() {
        return Err(SolidError::invalid_input(OP, "edge interval not finite"));
    }
    edgeuse_face_frame_in(k, brep, eu, t, faceuse)
}

/// The unit normal of face `f` at vertex `v` (one of `f`'s boundary or loop vertices),
/// in the sense of `faceuse`, evaluated at [`crate::topology::vertexuse::compute_uv_point`]'s
/// parameter point clamped to the surface's natural UV domain.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a vertex that does not bound `f`; those of
/// [`crate::topology::vertex::vertexuse_of_face`],
/// [`crate::topology::vertexuse::compute_uv_point`] and [`face_normal_at_clamped_uv`].
pub fn face_normal_at_vertex(
    k: &Kernel,
    brep: &mut Brep,
    v: VertexId,
    f: FaceId,
    faceuse: FaceuseId,
) -> Result<UnitVector> {
    let vu = crate::topology::vertex::vertexuse_of_face(brep, v, Some(f))?
        .ok_or_else(|| SolidError::invalid_input(OP, "the vertex does not bound the face"))?;
    let uv = crate::topology::vertexuse::compute_uv_point(k, brep, vu, true)?;
    face_normal_at_clamped_uv(k, brep, f, uv, faceuse)
}

/// The unit direction into face `f` from the middle of its edge `e`'s interval: in the face's
/// tangent plane there, square to the edge, pointing into the face (not upstream: the side a
/// face lies on from its edge, read from its loop). It is the binormal of the face's use of the
/// edge ([`evaluate_binormal`]: the face use's normal crossed with the edge use's tangent), so the
/// side comes from the loop's orientation and the normal, not from where the face's points lie.
/// The vector is rounded, not certified.
///
/// A seam (an edge a use of `f` runs along twice, such as a cylinder's) has the face on both of
/// its sides, so it has no one direction into the face; it is refused.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge that does not bound `f`, a seam of `f`, or an edge
/// interval that is not finite; those of [`evaluate_binormal`].
pub fn edge_inward(k: &Kernel, brep: &mut Brep, e: EdgeId, f: FaceId) -> Result<Vec3> {
    let eu = edge::edgeuse_of_face(brep, e, Some(f))?
        .ok_or_else(|| SolidError::invalid_input(OP, "the edge does not bound the face"))?;
    let mut uses: Vec<Option<FaceuseId>> = Vec::new();
    for u in edge::edgeuses(brep, e, None, None)? {
        if eu::face(brep, u)? == Some(f) {
            let fu = eu::faceuse(brep, u)?;
            if uses.contains(&fu) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a seam: the face lies on both sides",
                ));
            }
            uses.push(fu);
        }
    }
    let ivl = brep.edge(e)?.interval;
    // halves first: no overflow for a huge finite interval (brett19 on #22066)
    let t = 0.5 * ivl.min() + 0.5 * ivl.max();
    if !t.is_finite() {
        return Err(SolidError::invalid_input(OP, "edge interval not finite"));
    }
    Ok(evaluate_binormal(k, brep, eu, t, true, &BinormalOptions::default())?.binormal)
}

/// Where a planar face lies along `direction` when it is square to it: the signed distance from
/// `origin` to the face's plane along the unit `direction`, measured at `on_face`, a point of the
/// face (its centroid). `normal` is the face's unit normal with its proved `normal_bound`.
/// `None` when the normal is not parallel to `direction`: its cross with the unit direction is
/// longer than `normal_bound` plus the kernel's model tolerance ([`MODEL_TOL`], `NL_MTOL`), the
/// tilt below which the kernel takes two directions for the same.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `direction` of no length or a value that is not finite.
pub fn face_square_level(
    normal: Vec3,
    normal_bound: f64,
    on_face: Point3,
    direction: Vec3,
    origin: Point3,
) -> Result<Option<f64>> {
    let d = direction.unitize()?;
    let tilt = normal.cross(d).length();
    if !tilt.is_finite() || !normal_bound.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "the normal or its bound is not finite",
        ));
    }
    if tilt > normal_bound + MODEL_TOL {
        return Ok(None);
    }
    Ok(Some(Vec3::between(origin, on_face).dot(d)))
}

#[cfg(test)]
mod face_square_level_tests {
    use super::*;

    /// A plane z = 3 seen from an origin at z = 0.5 along +Z (any length of direction): level
    /// 2.5; the same plane along -Z: -2.5; a direction tilted past the model tolerance, or a
    /// side normal: none; a direction of no length: refused.
    #[test]
    fn a_plane_square_to_the_direction_is_found_at_its_signed_level() {
        let n = Vec3::new(0.0, 0.0, 1.0);
        let c = Vec3::new(4.0, 7.0, 3.0);
        let o = Vec3::new(5.0, 5.0, 0.5);
        let level = |dir: Vec3, n: Vec3| face_square_level(n, 1e-16, c, dir, o).unwrap();
        assert_eq!(level(Vec3::new(0.0, 0.0, 2.0), n), Some(2.5));
        assert_eq!(level(Vec3::new(0.0, 0.0, -1.0), n), Some(-2.5));
        assert_eq!(level(Vec3::new(0.0, 0.01, 1.0), n), None);
        assert_eq!(
            level(Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, 0.0)),
            None
        );
        assert!(face_square_level(n, 1e-16, c, Vec3::new(0.0, 0.0, 0.0), o).is_err());
    }
}

/// How far from unit length a unit direction may be.
const UNIT_AXIS_TOL: f64 = 1e-9;

/// Whether `v` is a unit direction: finite, its squared length within [`UNIT_AXIS_TOL`] of 1.
fn is_unit_direction(v: Vec3) -> bool {
    [v.x, v.y, v.z].iter().all(|c| c.is_finite())
        && (v.length_squared() - 1.0).abs() <= UNIT_AXIS_TOL
}

/// The unit direction along `v`, of any length (not upstream: an application's direction, as a
/// sketch plane's normal carries it).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `v` that is not finite or has no length.
pub fn unit_direction(v: Vec3) -> Result<Vec3> {
    let refused =
        || SolidError::invalid_input(OP, "a direction that is not finite or has no length");
    if ![v.x, v.y, v.z].iter().all(|c| c.is_finite()) {
        return Err(refused());
    }
    let unit = v.unitize().map_err(|_| refused())?;
    if is_unit_direction(unit) {
        Ok(unit)
    } else {
        Err(refused())
    }
}

/// The distance within which a point given by an application matches a vertex of a body:
/// ten times the larger of the body's largest tolerance (`largest_tolerance`, its own or an
/// edge's) and 1e-9 of its `size` (not upstream: the matching of a surface extrude's start
/// corners to the vertices of its walls).
pub fn vertex_match_tolerance(largest_tolerance: f64, size: f64) -> f64 {
    largest_tolerance.max(size * 1e-9) * 10.0
}

/// The part of edge use `eu`'s binormal (pointing into its face) that leads away from `foot`, at
/// the fraction `fraction` of its edge's interval: along the unit direction from `foot` to the
/// edge's point there ([`evaluate_binormal`], 3D only). `None` where that point is `foot`, so
/// nothing leads away from it. Not upstream (whether a face runs on away from a point across one
/// of its edges).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `fraction` or `foot` that is not finite, or a binormal that
/// is not; those of [`evaluate_binormal`].
pub fn edgeuse_binormal_away_from(
    k: &Kernel,
    brep: &mut Brep,
    eu: EdgeuseId,
    fraction: f64,
    foot: Point3,
) -> Result<Option<f64>> {
    if !(fraction.is_finite() && [foot.x, foot.y, foot.z].iter().all(|c| c.is_finite())) {
        return Err(SolidError::invalid_input(
            OP,
            "a fraction or point that is not finite",
        ));
    }
    let e = brep
        .edgeuse(eu)?
        .edge
        .ok_or_else(|| SolidError::invalid_input(OP, "edge use without an edge"))?;
    let t = brep.edge(e)?.interval.evaluate(fraction);
    let at = evaluate_binormal(k, brep, eu, t, true, &BinormalOptions::default())?;
    let Ok(away) = unit_direction(at.point - foot) else {
        return Ok(None);
    };
    let part = at.binormal.dot(away);
    if !part.is_finite() {
        return Err(SolidError::invalid_input(OP, "binormal not finite"));
    }
    Ok(Some(part))
}

#[cfg(test)]
mod unit_direction_tests {
    use super::*;

    /// A direction of any length is made unit; one of no length or not finite is refused. The
    /// match tolerance is ten times the larger of the body's tolerance and 1e-9 of its size.
    #[test]
    fn unit_directions_and_the_match_tolerance() {
        for v in [Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 2.0)] {
            let unit = unit_direction(v).unwrap();
            assert!((unit - Vec3::Z).length_squared() < 1e-30, "{unit:?}");
        }
        assert!(unit_direction(Vec3::ZERO).is_err());
        assert!(unit_direction(Vec3::new(f64::NAN, 0.0, 1.0)).is_err());
        assert!(unit_direction(Vec3::new(f64::INFINITY, 0.0, 1.0)).is_err());
        assert!(!is_unit_direction(Vec3::new(0.0, 0.0, 2.0)));
        assert!((vertex_match_tolerance(1e-6, 10.0) - 1e-5).abs() < 1e-18);
        assert!((vertex_match_tolerance(0.0, 1e3) - 1e-5).abs() < 1e-18);
    }
}

/// One sample of [`edge_face_gap_samples`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeFaceGapSample {
    /// The edge curve's parameter.
    pub edge_parameter: f64,
    /// The curve's point there, as evaluated.
    pub edge_point: Point3,
    /// The surface's (u, v) the drop found.
    pub face_uv: Point2,
    /// The surface's point there, as evaluated (rounded: not a proved point of S).
    pub face_point: Point3,
    /// The distance between the two evaluated points, with its proved rounding bound.
    pub distance: Distance,
    /// A proved upper bound on the distance from `edge_point` to the surface S
    /// ([`crate::query::normal`]): the largest distance from `edge_point` to the
    /// enclosure of the exact S(`face_uv`). `None` where S(`face_uv`) is not enclosed: a
    /// kind [`crate::query::normal::surface_point`] refuses, or a point where it does not
    /// prove the net's weight positive (its `Degenerate`); the sample is then a sample
    /// only, and the other samples keep their bounds.
    pub surface_bound: Option<f64>,
}

/// The samples of SMLib's edge/face gap function (`SmCrvSrfGapFunction` with 20
/// samples over the edge interval, as `SmEdgeuse::CalcMaxEdgeFaceGap` builds it) for
/// edge `e`'s curve and face `f`'s surface, over that surface's own domain; the edge
/// and face need not be adjacent (not upstream as a query).
///
/// What is proved, per sample: `distance` is the distance between the two evaluated
/// points within its bound; `surface_bound`, where present, is an upper bound on the
/// distance from `edge_point` to the surface, from the enclosure of the exact
/// S(`face_uv`) (the evaluated `face_point` is rounded, so `distance` alone bounds
/// nothing about S). What is not proved: that the drop found the nearest surface point
/// (the sample may overestimate the gap), that `edge_point` is the curve's exact point,
/// or that the largest sample is the largest gap along the edge (the curve is sampled,
/// not bounded between the samples).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for an
/// edge without a curve, a face without a surface, or an empty interval; those of
/// [`GapFunction::build_sample_set`], [`point_distance`] and
/// [`crate::query::normal::surface_point`] other than its refusal of a kind or of a point
/// (those make a sample's `surface_bound` `None`).
pub fn edge_face_gap_samples(
    k: &Kernel,
    brep: &Brep,
    e: EdgeId,
    f: FaceId,
) -> Result<Vec<EdgeFaceGapSample>> {
    let interval = brep.edge(e)?.interval;
    let curve = brep
        .edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without a curve"))?;
    let surface = brep
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "face without a surface"))?;
    if interval.max().partial_cmp(&interval.min()) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "empty edge interval"));
    }
    // The tolerance only classifies the samples (in or out of tolerance); it changes no
    // distance.
    let tol = context_xsect_tol_3d(k, None, SmallTopoType::NormalSize);
    let mut gaps = GapFunction::crv_srf(tol, curve, &interval, surface, 20);
    gaps.build_sample_set(k, false)?;
    gaps.samples()
        .iter()
        .map(|s| {
            Ok(EdgeFaceGapSample {
                edge_parameter: s.this_param().x,
                edge_point: s.this_pos(),
                face_uv: s.other_param(),
                face_point: s.other_pos(),
                distance: point_distance(s.this_pos(), s.other_pos())?,
                surface_bound: surface_bound(k, surface, s.this_pos(), s.other_param())?,
            })
        })
        .collect()
}

/// A proved bound on how far the trims of edge `e` stand from it (not upstream as a
/// query): for every use of the edge that stores a trim, and every parameter of the edge's
/// interval, the use's face at the trim is within the returned distance of the edge's curve
/// ([`crate::blend::blend_corner::proved_trim::proved_trim_gap`]: enclosed, rounding
/// counted, a round kept as its definition read on its net with the net's bound added).
/// `None` where a trim is not proved within `within`; 0 for an edge none of whose uses
/// stores a trim.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for an edge
/// without a curve, a use with a trim on a face without a surface, or an empty interval;
/// those of the enclosure.
pub fn edge_trim_gap_bound(k: &Kernel, brep: &Brep, e: EdgeId, within: f64) -> Result<Option<f64>> {
    let interval = brep.edge(e)?.interval;
    let curve = brep
        .edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| SolidError::invalid_input(OP, "edge without a curve"))?;
    if interval.max().partial_cmp(&interval.min()) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "empty edge interval"));
    }
    let mut largest = 0.0_f64;
    for &used in &brep.edge(e)?.edgeuses {
        let Some(trim) = brep.edgeuse(used)?.uv_trim_curve.as_ref() else {
            continue;
        };
        let surface = eu::face(brep, used)?
            .map(|f| brep.face(f))
            .transpose()?
            .and_then(|f| f.surface.as_ref())
            .ok_or_else(|| SolidError::invalid_input(OP, "a trim on a face without a surface"))?;
        let Some(gap) = crate::blend::blend_corner::proved_trim::proved_trim_gap(
            k, surface, trim, curve, interval, within,
        )?
        else {
            return Ok(None);
        };
        largest = largest.max(gap);
    }
    Ok(Some(largest))
}

/// The largest distance from `p` to the enclosure of S(`uv`), rounded up; `None` where
/// S(`uv`) is not enclosed ([`crate::query::normal::surface_point`]'s `Unsupported` and
/// `Degenerate`: that sample has no bound, the query goes on).
fn surface_bound(k: &Kernel, surface: &Surface, p: Point3, uv: Point2) -> Result<Option<f64>> {
    use crate::blend::fillet_section::interval::{cmax, round_up, Ivl};
    let s = match crate::query::normal::surface_point(k, surface, uv) {
        Ok(s) => s,
        Err(SolidError::Unsupported { .. } | SolidError::Degenerate { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let far = |x: f64, c: Ivl| {
        let m = cmax(
            (Ivl::from(x) - Ivl::from(c.lo)).mag(),
            (Ivl::from(x) - Ivl::from(c.hi)).mag(),
        );
        let m = Ivl::from(round_up(m));
        m * m
    };
    let b = round_up((far(p.x, s[0]) + far(p.y, s[1]) + far(p.z, s[2])).sqrt().hi);
    Ok(b.is_finite().then_some(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NlCurve;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as NlSurface;

    /// [`normals_cross`]: at right angles, and 2° apart either way round (2° and 178°), they
    /// cross past 1° (cos 1° = 0.99984769515639); the same or opposite normals, and 0.5° apart,
    /// do not.
    /// [`face_reach_box_least_side`]: each face of the 1 × 2 × 3 block is flat across its plane,
    /// so its least side is the tolerance its reach box is grown by, far under the block's
    /// sides.
    #[test]
    fn normals_cross_past_the_angle_and_a_face_box_s_least_side_is_its_thinnest() {
        let cos = 0.999_847_695_156_391;
        let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        // (sin, 0, cos) of 2°, 178° and 0.5° from +Z.
        let two = Vec3::new(0.034_899_496_702_500_97, 0.0, 0.999_390_827_019_095_8);
        let back = Vec3::new(0.034_899_496_702_500_97, 0.0, -0.999_390_827_019_095_8);
        let half = Vec3::new(0.008_726_535_498_373_935, 0.0, 0.999_961_923_064_171_3);
        assert!(normals_cross(x, z, cos));
        assert!(normals_cross(z, two, cos));
        assert!(normals_cross(z, back, cos));
        assert!(!normals_cross(z, z, cos));
        assert!(!normals_cross(z, Vec3::new(0.0, 0.0, -1.0), cos));
        assert!(!normals_cross(z, half, cos));
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        for f in get_faces(&b).unwrap() {
            let least = face_reach_box_least_side(&k, &b, f).unwrap();
            assert!((0.0..0.01).contains(&least), "face {f:?}: {least}");
        }
    }

    /// Opposite faces of a 1 × 2 × 3 block are 3 apart. Adjacent faces meet on their
    /// shared boundary; reversing the selected sets preserves the distance and ownership.
    #[test]
    fn closest_between_faces_respects_selected_faces_and_their_boundaries() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let at_z = |z: f64| {
            *faces
                .iter()
                .find(|&&f| {
                    let box_ = face_bounding_box(&k, &b, f, true).unwrap();
                    (box_.min().z - z).abs() <= 1e-9 && (box_.max().z - z).abs() <= 1e-9
                })
                .unwrap()
        };
        let (bottom, top) = (at_z(0.0), at_z(3.0));
        let side = *faces.iter().find(|&&f| f != bottom && f != top).unwrap();
        let id = BrepId::from_index(0);
        for (first, second, distance) in [(bottom, top, 3.0), (top, bottom, 3.0), (top, side, 0.0)]
        {
            let c = closest_between_faces(&mut k, &mut b, id, &[first], &[second]).unwrap();
            assert!((c.distance - distance).abs() <= 1e-9, "{c:?}");
            assert!(
                (c.on_probe.distance(c.on_members) - distance).abs() <= 1e-9,
                "{c:?}"
            );
            for (f, p) in [(first, c.on_probe), (second, c.on_members)] {
                let near =
                    closest_to_members(&mut k, &mut b, id, &[f], &[], Probe::Point(p)).unwrap();
                assert!(near.distance <= 1e-9, "{c:?}: {near:?}");
            }
        }
    }

    /// A 1 × 2 × 3 block measured from several points at once: off a face, an edge and a vertex,
    /// and from inside, each in its own place and as the one-point query answers it.
    #[test]
    fn closest_to_points_answers_each_point_as_its_own_query() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        let cases = [
            (Point3::new(0.5, 1.0, 7.0), Point3::new(0.5, 1.0, 3.0), 4.0),
            (Point3::new(4.0, 6.0, 1.5), Point3::new(1.0, 2.0, 1.5), 5.0),
            (Point3::new(-1.0, -2.0, -2.0), Point3::ZERO, 3.0),
            (Point3::new(0.9, 1.0, 1.5), Point3::new(1.0, 1.0, 1.5), 0.1),
        ];
        let points: Vec<Point3> = cases.iter().map(|c| c.0).collect();
        let found = closest_to_points(&mut k, &mut b, id, &faces, &points).unwrap();
        assert_eq!(found.len(), cases.len());
        for ((point, foot, distance), found) in cases.into_iter().zip(found) {
            let found = found.unwrap();
            assert!((found.distance - distance).abs() <= 1e-9, "{found:?}");
            assert!(found.on_members.distance(foot) <= 1e-9, "{found:?}");
            let alone =
                closest_to_members(&mut k, &mut b, id, &faces, &[], Probe::Point(point)).unwrap();
            assert_eq!(found, alone);
        }
    }

    /// Each point is measured against its own face alone, all in one call; a stop is the call's
    /// error, never one pair's.
    #[test]
    fn closest_on_faces_measures_each_point_against_its_own_face() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        // From (4, 6, 7) the six faces of the 1 x 2 x 3 box are nearest at the corner (1, 2, 3)
        // or, on the three faces through the origin, at the corner of that face nearest it.
        let far = Point3::new(4.0, 6.0, 7.0);
        let pairs: Vec<_> = faces.iter().map(|f| (*f, far)).collect();
        let count = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(count.clone());
        let found = closest_on_faces(&mut k, &mut b, id, &pairs).unwrap();
        let polls = count.polls().unwrap();
        assert_eq!(found.len(), 6);
        let mut squared: Vec<f64> = Vec::new();
        for (face, found) in faces.iter().zip(found) {
            let found = found.unwrap();
            let alone =
                closest_to_members(&mut k, &mut b, id, &[*face], &[], Probe::Point(far)).unwrap();
            assert_eq!(found, alone);
            squared.push(found.distance * found.distance);
        }
        // 9 + 16 + 16 at the corner; the far faces add 4^2 - 3^2, 6^2 - 4^2 and 7^2 - 4^2.
        squared.sort_by(f64::total_cmp);
        for (got, want) in squared.iter().zip([41.0, 41.0, 41.0, 48.0, 61.0, 74.0]) {
            assert!((got - want).abs() <= 1e-8, "{squared:?}");
        }
        // A stop is the call's error, never one pair's.
        for n in 1..=polls {
            k.set_cancel_token(CancelToken::after_polls(n));
            match closest_on_faces(&mut k, &mut b, id, &pairs) {
                Err(e) => assert!(e.is_cancelled(), "poll {n}: {e}"),
                Ok(found) => assert!(found.iter().all(Result::is_ok), "poll {n}: {found:?}"),
            }
        }
    }

    /// A stop that comes while a point is solved ends the call with the stop: it is never one
    /// point's error beside measured points, at whichever of the call's polls it comes.
    #[test]
    fn closest_to_points_stopped_at_a_point_is_the_calls_error() {
        use crate::kernel::CancelToken;
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        let points = [
            Point3::new(0.5, 1.0, 7.0),
            Point3::new(4.0, 6.0, 1.5),
            Point3::new(-1.0, -2.0, -2.0),
        ];
        // (a token that only counts: how often the whole call polls)
        let count = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(count.clone());
        let whole = closest_to_points(&mut k, &mut b, id, &faces, &points).unwrap();
        assert!(whole.iter().all(Result::is_ok), "{whole:?}");
        let polls = count.polls().unwrap();
        assert!(polls >= 3, "{polls}");
        let mut stopped = 0;
        for n in 1..=polls {
            k.set_cancel_token(CancelToken::after_polls(n));
            match closest_to_points(&mut k, &mut b, id, &faces, &points) {
                Err(e) => {
                    assert!(e.is_cancelled(), "poll {n}: {e}");
                    stopped += 1;
                }
                // (a poll that only skips optional work stops nothing: every point is measured)
                Ok(found) => assert!(found.iter().all(Result::is_ok), "poll {n}: {found:?}"),
            }
        }
        assert!(stopped >= 3, "{stopped} of {polls}");
    }

    /// The caller's argument and body, named at their sites with the status upstream returns:
    /// a reach that is not a distance, an edge without a curve (`SM_ERR` where upstream checks
    /// it, the null pointer where it is a missing pointer) and a face without a surface.
    #[test]
    fn the_callers_argument_and_body_are_named_with_their_status() {
        use crate::error::{ErrorKind, SM_ERR, SM_ERR_NULL_POINTER};
        let named = |e: SolidError, cause: QueryFailure, status: i32| {
            assert_eq!(e.query_failure(), Some(&cause), "{e}");
            assert_eq!(e.sm_status(), Some(status), "{e}");
            assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e}");
        };
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        for reach in [-1.0, f64::NAN, f64::INFINITY] {
            let e =
                faces_closest_distances_within(&mut k, &mut b, id, &faces, &[], reach).unwrap_err();
            named(e, QueryFailure::InvalidReach, SM_ERR);
        }
        let edge = get_edges(&b).unwrap()[0];
        let face = faces[0];
        let (o, x) = (Point3::ZERO, Point3::new(1.0, 0.0, 0.0));
        let line = Curve::from(crate::primitive::api_curves::create_line_segment(o, x).unwrap());
        let ivl = line.natural_interval();
        b.face_mut(face).unwrap().surface = None;
        let e = edge_crossing_on_face(&k, &b, edge, face, &line, &ivl, 0.5).unwrap_err();
        named(e, QueryFailure::FaceWithoutSurface, SM_ERR_NULL_POINTER);
        b.edge_mut(edge).unwrap().curve = None;
        named(
            edge_tangent(&k, &b, edge, 0.5).unwrap_err(),
            QueryFailure::EdgeWithoutCurve,
            SM_ERR,
        );
        named(
            edge_curve_copy(&k, &b, edge).unwrap_err(),
            QueryFailure::EdgeWithoutCurve,
            SM_ERR,
        );
        named(
            edge_classify_parameter(&k, &b, edge, 0.5).unwrap_err(),
            QueryFailure::EdgeWithoutCurve,
            SM_ERR,
        );
    }

    /// [`nearest_faces`] solves only the faces near a point. Half a millimetre outside the middle of
    /// each face of a 100 mm cube, the other faces are 50 away: 6 solves, not 36, and each face 0.5
    /// away. A point 1000 past the face x = 100 finds it at 1000, and nothing within 50.
    #[test]
    fn the_nearest_faces_are_found_by_solving_only_those_near_a_point() {
        let mut k = Kernel::default();
        let s = 100.0;
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, s, s, s).unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        let points = [
            Point3::new(-0.5, 50.0, 50.0),
            Point3::new(100.5, 50.0, 50.0),
            Point3::new(50.0, -0.5, 50.0),
            Point3::new(50.0, 100.5, 50.0),
            Point3::new(50.0, 50.0, -0.5),
            Point3::new(50.0, 50.0, 100.5),
        ];
        for farthest in [None, Some(1e4)] {
            forced::take_solves();
            let found = nearest_faces(&mut k, &mut b, id, &faces, &points, farthest).unwrap();
            assert_eq!(forced::take_solves(), 6);
            let mut on: Vec<usize> = found
                .iter()
                .map(|f| {
                    let (d, face) = f.unwrap();
                    assert!((d - 0.5).abs() < 1e-9, "{d}");
                    face
                })
                .collect();
            on.sort_unstable();
            assert_eq!(on, [0, 1, 2, 3, 4, 5]);
        }
        let far = [Point3::new(1100.0, 50.0, 50.0)];
        let found = nearest_faces(&mut k, &mut b, id, &faces, &far, None).unwrap();
        assert!(
            found[0].is_some_and(|(d, _)| (d - 1000.0).abs() < 1e-6),
            "{found:?}"
        );
        let near = nearest_faces(&mut k, &mut b, id, &faces, &far, Some(50.0)).unwrap();
        assert_eq!(near, [None]);
        // a wrong limit is refused whether or not there are points to ask for
        for points in [&far[..], &[]] {
            for limit in [-1.0, f64::NAN, f64::INFINITY] {
                let e = nearest_faces(&mut k, &mut b, id, &faces, points, Some(limit)).unwrap_err();
                assert_eq!(e.query_failure(), Some(&QueryFailure::InvalidReach));
            }
        }
        for limit in [None, Some(50.0)] {
            assert_eq!(
                nearest_faces(&mut k, &mut b, id, &faces, &[], limit).unwrap(),
                []
            );
        }
    }

    /// Both call sites of [`faces_closest_distances_within`] read a kernel status as no answer
    /// about that one pair, and keep every other pair's answer. The status paths are not
    /// reachable from geometry these tests can build, so the step is made to fail
    /// ([`forced`]). With `?` at either call site the pass would fail instead, and a revolve
    /// or sweep that used to finish would fail with it.
    #[test]
    fn a_forced_status_loses_only_its_own_pair_and_a_cancellation_fails_the_pass() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let points = [
            Point3::new(0.5, 1.0, 5.0),
            Point3::new(0.5, 1.0, -2.0),
            Point3::new(4.0, 1.0, 1.5),
        ];
        let id = BrepId::from_index(0);
        // every pair answers: the reach is past the box, so nothing is skipped
        let base =
            faces_closest_distances_within(&mut k, &mut b, id, &faces, &points, 1e3).unwrap();
        assert_eq!(base.len(), faces.len());
        assert!(
            base.iter().flatten().all(Option::is_some),
            "the box should answer every pair: {base:?}"
        );

        // a status from the solve costs that pair alone
        for (fi, pi) in [(0, 0), (2, 1), (faces.len() - 1, points.len() - 1)] {
            let _clear = forced::solve(fi, pi, SolidError::sm_err("forced"));
            let got = faces_closest_distances_within(&mut k, &mut b, id, &faces, &points, 1e3)
                .expect("a status is no failure of the pass");
            for (f, row) in got.iter().enumerate() {
                for (j, d) in row.iter().enumerate() {
                    if (f, j) == (fi, pi) {
                        assert_eq!(*d, None, "pair ({f}, {j}) should lose its answer");
                    } else {
                        assert_eq!(*d, base[f][j], "pair ({f}, {j}) should be unchanged");
                    }
                }
            }
        }

        // a status from the shape costs that face's row, and no other
        let fi = 1;
        {
            let _clear = forced::shape(fi, SolidError::null_pointer("forced"));
            let got = faces_closest_distances_within(&mut k, &mut b, id, &faces, &points, 1e3)
                .expect("a status is no failure of the pass");
            assert!(
                got[fi].iter().all(Option::is_none),
                "face {fi}'s row should lose its answers: {:?}",
                got[fi]
            );
            for (f, row) in got.iter().enumerate() {
                if f != fi {
                    assert_eq!(*row, base[f], "face {f}'s row should be unchanged");
                }
            }
        }

        // a cancellation at either call site fails the pass, not read as a missing distance
        for which in ["solve", "shape"] {
            let _clear = if which == "solve" {
                forced::solve(0, 0, SolidError::cancelled("forced"))
            } else {
                forced::shape(0, SolidError::cancelled("forced"))
            };
            let e = faces_closest_distances_within(&mut k, &mut b, id, &faces, &points, 1e3)
                .expect_err("a cancellation must fail the pass");
            assert!(e.is_cancelled(), "{which}: {e:?}");
        }

        // the forced failures are cleared with their guards
        assert_eq!(
            faces_closest_distances_within(&mut k, &mut b, id, &faces, &points, 1e3).unwrap(),
            base
        );
    }

    /// [`nearest_face_distances`] on a 10 × 20 × 30 box: outside it, a point's distance is the
    /// length of what its coordinates pass the box by; inside, the least of its distances to the
    /// six planes. Of a hundred points on one face the first finds that face, with six solves over
    /// a whole face at most, and the others take none. With a slack of 1, a point answers up to 1
    /// more than the least distance, never less than it: one 0.3 from the front, after one on the
    /// top, answers its 0.5 to the top, with one solve at most, and 0.3 with no slack.
    #[test]
    fn nearest_face_distances_of_a_box_take_no_solve_after_a_point_on_the_face() {
        let size = [10.0, 20.0, 30.0];
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::ZERO,
            size[0],
            size[1],
            size[2],
        )
        .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        let exact = |p: Point3| -> f64 {
            let at = [p.x, p.y, p.z];
            let past = |i: usize| (-at[i]).max(at[i] - size[i]);
            let squared = |i: usize| past(i).max(0.0) * past(i).max(0.0);
            let out = (0..3).map(squared).sum::<f64>().sqrt();
            let within = (0..3).map(|i| -past(i)).fold(f64::INFINITY, f64::min);
            if out > 0.0 {
                out
            } else {
                within
            }
        };
        let points = [
            Point3::new(5.0, 10.0, 40.0),
            Point3::new(13.0, 24.0, 15.0),
            Point3::new(-1.0, -2.0, -2.0),
            Point3::new(5.0, 10.0, 28.0),
            Point3::new(1.0, 10.0, 15.0),
            Point3::new(4000.0, 10.0, 15.0),
            Point3::new(10.0, 20.0, 30.0),
        ];
        let got = nearest_face_distances(&mut k, &mut b, id, &faces, &points, 0.0).unwrap();
        for (p, d) in points.iter().zip(&got) {
            let (d, want) = (d.unwrap().distance, exact(*p));
            assert!(
                (d - want).abs() < 1e-9 * want.max(1.0),
                "{p:?}: {d}, not {want}"
            );
        }
        // in the box or not, but for the point off its corner and the one on a corner
        let told: Vec<Option<bool>> = got.iter().map(|d| d.unwrap().material).collect();
        let (out, within) = (Some(false), Some(true));
        assert_eq!(told, [out, out, None, within, within, out, None]);
        let loose = nearest_face_distances(&mut k, &mut b, id, &faces, &points, 1.0).unwrap();
        for (p, d) in points.iter().zip(&loose) {
            let (d, want) = (d.unwrap().distance, exact(*p));
            assert!(
                (want - 1e-9..=want + 1.0 + 1e-9).contains(&d),
                "{p:?}: {d}, not {want}"
            );
        }
        let top: Vec<Point3> = (0..100)
            .map(|i| Point3::new(0.5 + f64::from(i % 10), 1.0 + f64::from(i / 10), 30.0))
            .collect();
        forced::take_solves();
        let on = nearest_face_distances(&mut k, &mut b, id, &faces, &top, 1e-6).unwrap();
        let solves = forced::take_solves();
        assert!(
            on.iter().all(|d| d.is_some_and(|d| d.distance < 1e-9)),
            "{on:?}"
        );
        assert!(
            (1..=6).contains(&solves),
            "{solves} solves of 100 points on one face"
        );
        let by_front = [Point3::new(5.0, 10.0, 30.0), Point3::new(5.0, 0.3, 29.5)];
        for (slack, want) in [(0.0, 0.3), (1.0, 0.5)] {
            nearest_face_distances(&mut k, &mut b, id, &faces, &by_front[..1], slack).unwrap();
            let first = forced::take_solves();
            let got = nearest_face_distances(&mut k, &mut b, id, &faces, &by_front, slack).unwrap();
            let second = forced::take_solves() - first;
            assert!(
                (got[1].unwrap().distance - want).abs() < 1e-9,
                "{slack}: {got:?}"
            );
            assert_eq!(second <= 1, slack == 1.0, "{slack}: {second} solves");
        }
        for slack in [-1.0, f64::NAN, f64::INFINITY] {
            let e = nearest_face_distances(&mut k, &mut b, id, &faces, &points, slack).unwrap_err();
            assert_eq!(
                e.query_failure(),
                Some(&QueryFailure::InvalidReach),
                "{slack}"
            );
        }
    }

    /// [`nearest_face_distances`] where a face of a 10 mm cube gives no answer, by its shape or by
    /// one solve: a point whose nearest face it may be has no distance, one with a nearer face
    /// keeps it, and with no answer from any face none has one. A stop fails the call.
    #[test]
    fn nearest_face_distances_leave_out_a_point_whose_nearest_face_gives_no_answer() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let id = BrepId::from_index(0);
        let over = Point3::new(5.0, 5.0, 13.0);
        let under = Point3::new(5.0, 5.0, -2.0);
        let points = [over, under];
        let mut ask =
            |faces: &[FaceId]| nearest_face_distances(&mut k, &mut b, id, faces, &points, 0.0);
        let near =
            |d: Option<NearestFace>, want: f64| d.is_some_and(|d| (d.distance - want).abs() < 1e-9);
        let all = ask(&faces).unwrap();
        assert!(near(all[0], 3.0) && near(all[1], 2.0), "{all:?}");
        let failed = || SolidError::sm_err("forced");
        // the face nearest `over` is the one that alone leaves it without a distance
        let mut without = [0, 0];
        for at in 0..faces.len() {
            let _clear = forced::shape(at, failed());
            let got = ask(&faces).unwrap();
            for ((none, d), want) in without.iter_mut().zip(&got).zip([3.0, 2.0]) {
                match d {
                    None => *none += 1,
                    d => assert!(near(*d, want), "face {at}: {got:?}"),
                }
            }
        }
        assert_eq!(without, [1, 1]);
        for at in 0..faces.len() {
            let _clear = forced::solve(at, 1, SolidError::invalid_input("forced", "no answer"));
            let got = ask(&faces).unwrap();
            assert!(near(got[0], 3.0), "face {at}: {got:?}");
            assert!(got[1].is_none() || near(got[1], 2.0), "face {at}: {got:?}");
        }
        assert_eq!(ask(&[]).unwrap(), [None, None]);
        let _clear = forced::solve(
            0,
            0,
            SolidError::Cancelled {
                operation: "forced",
            },
        );
        assert!(ask(&faces).unwrap_err().is_cancelled());
    }

    /// A face quadratic in U and linear in V with an interior V knot, flat at z = 0 but for its
    /// middle, which reaches z = 1 while its edges stay at 0 (as in `contact_crossings`), under a
    /// flat face at z = 1.4: the top of the bulge lies on the first and 0.4 from the second, which
    /// is asked first. By its edges' box alone the bulge would be 1 away and passed over, by the
    /// search over the faces and by the solve on that face, once 0.4 is known.
    #[test]
    fn nearest_face_distances_reach_a_face_that_bulges_between_its_edges() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p3::new_brep;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep_cache::arena_identity;
        use crate::topology::topology_traverser::Marks;
        let sheet = |z: f64, middle: f64| {
            let rows: Vec<Vec<CPoint>> = (0..3u32)
                .map(|i| {
                    (0..3u32)
                        .map(|j| {
                            let up = if i == 1 && j == 1 { middle } else { z };
                            CPoint::new(f64::from(i) / 2.0, f64::from(j) / 2.0, up, 1.0)
                        })
                        .collect()
                })
                .collect();
            let (u, v) = (
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.5, 1.0, 1.0],
            );
            let net = NlSurface::new(rows, 2, 1, u, v).unwrap();
            Surface::from(BSplineSurface::from_nurb(net, false))
        };
        let mut k = Kernel::default();
        let mut b = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let mut faces = Vec::new();
        for surface in [sheet(1.4, 1.4), sheet(0.0, 2.0)] {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let keys = |f| arena_identity(CacheObject::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &keys,
            };
            let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            faces.push(
                create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv)
                    .unwrap(),
            );
        }
        let top = Point3::new(0.5, 0.5, 1.0);
        let gap = |x: Extent3d| x.min_distance(&Extent3d::from_point(top));
        assert!(gap(whole_face_box(&k, &b, faces[1]).unwrap()) <= 0.0);
        let id = BrepId::from_index(0);
        let got = nearest_face_distances(&mut k, &mut b, id, &faces, &[top], 0.0).unwrap();
        assert!(got[0].is_some_and(|d| d.distance < 1e-6), "{got:?}");
    }

    /// Each pair of [`faces_closest_distances_within`] answers as
    /// `solidcore_ops::Body::face_distances` does: a bare kernel status is no answer about that
    /// pair (`None`), and a cancellation or an unported stage fails the call rather than passing
    /// for a missing distance. Without that rule a status aborts the whole naming pass, and a
    /// revolve or sweep that used to finish fails instead.
    #[test]
    fn a_status_is_no_answer_for_its_pair_and_a_cancellation_still_fails() {
        // success keeps its value
        assert_eq!(
            status_is_no_answer(Ok::<i32, SolidError>(7)).unwrap(),
            Some(7)
        );
        // a bare status is no answer about the pair
        for e in [
            SolidError::sm_err("op"),
            SolidError::null_pointer("op"),
            SolidError::query(OP, QueryFailure::NoClosestPoint),
        ] {
            assert!(e.is_status_answer(), "{e:?} should be a status answer");
            assert_eq!(status_is_no_answer::<i32>(Err(e)).unwrap(), None);
        }
        // a cancellation, an unported stage and a status caused by one of them all fail the call
        for e in [
            SolidError::cancelled("op"),
            SolidError::unported("SmApiX", "query"),
            match SolidError::query(OP, QueryFailure::NoClosestPoint) {
                SolidError::Failed(f) => {
                    (*f).caused_by(SolidError::cancelled("inner")).into_error()
                }
                e => e,
            },
        ] {
            assert!(
                status_is_no_answer::<i32>(Err(e.clone())).is_err(),
                "{e:?} must fail the call, not answer None"
            );
        }
    }

    /// A B-rep without edges or faces is an `SM_ERR` that says so.
    #[test]
    fn an_empty_brep_lists_are_typed_failures() {
        use crate::error::query::QueryFailure;
        let b = Brep::new();
        for (e, cause) in [
            (get_edges(&b).unwrap_err(), QueryFailure::BrepWithoutEdges),
            (get_faces(&b).unwrap_err(), QueryFailure::BrepWithoutFaces),
        ] {
            assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR), "{e:?}");
            assert_eq!(e.operation(), OP);
            assert_eq!(e.query_failure(), Some(&cause));
        }
    }

    /// The true distance is in `[value - bound, value + bound]` and the value is
    /// `Vec3::distance`'s, bit for bit.
    fn encloses(d: Distance, a: Point3, b: Point3, exact: f64) {
        assert_eq!(d.value.to_bits(), a.distance(b).to_bits());
        assert!(d.bound >= 0.0 && d.bound.is_finite(), "{d:?}");
        assert!((d.value - exact).abs() <= d.bound, "{d:?} vs {exact}");
    }

    #[test]
    fn point_distance_closed_forms_and_their_bounds() {
        // 3-4-12-13: every step exact, the bound only the interval's widening
        let (a, b) = (Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 6.0, 15.0));
        let d = point_distance(a, b).unwrap();
        encloses(d, a, b, 13.0);
        // a few ulps of 13 (the interval's outward widening at each of its 9 steps)
        assert!(d.bound <= 16.0 * f64::EPSILON * 13.0, "{d:?}");
        assert_eq!(point_distance(b, a).unwrap(), d);
        // sqrt 2 is not a double: the bound covers its rounding (about 1e-16)
        let (a, b) = (Point3::ZERO, Point3::new(1.0, 1.0, 0.0));
        let d = point_distance(a, b).unwrap();
        let sqrt2_error = 9.667e-17; // 1.4142135623730950488... - fl(sqrt 2)
        assert!(
            d.bound >= sqrt2_error && d.bound <= 16.0 * f64::EPSILON * d.value,
            "{d:?}"
        );
        // equal points: zero, and a bound at the underflow floor
        let d = point_distance(a, a).unwrap();
        assert_eq!(d.value, 0.0);
        assert!(d.bound <= 1e-149, "{d:?}");
    }

    #[test]
    fn point_distance_is_proved_where_the_squares_underflow() {
        // 3e-170, 4e-170: the squares underflow to zero, so the value is 0 while the
        // exact distance is 5e-170; the bound still covers it
        let (a, b) = (Point3::ZERO, Point3::new(3e-170, 4e-170, 0.0));
        let d = point_distance(a, b).unwrap();
        assert_eq!(d.value, 0.0);
        encloses(d, a, b, 5e-170);
    }

    #[test]
    fn point_distance_refuses_non_finite_and_overflowing_input() {
        let far = Point3::new(1e200, 0.0, 0.0);
        assert!(point_distance(Point3::ZERO, far).is_err());
        let nan = Point3::new(f64::NAN, 0.0, 0.0);
        assert!(point_distance(Point3::ZERO, nan).is_err());
        let inf = Point3::new(0.0, f64::INFINITY, 0.0);
        assert!(point_distance(inf, Point3::ZERO).is_err());
    }

    #[test]
    fn point_displacement_is_from_first_point_to_second_and_refuses_bad_values() {
        assert_eq!(
            point_displacement(Point2::new(2.0, 2.0), Point2::new(5.0, 6.0)).unwrap(),
            Vec2::new(3.0, 4.0)
        );
        assert!(point_displacement(Point2::new(f64::NAN, 0.0), Point2::ZERO).is_err());
        assert!(
            point_displacement(Point2::new(-f64::MAX, 0.0), Point2::new(f64::MAX, 0.0),).is_err()
        );
    }

    #[test]
    fn vertex_distance_is_the_point_distance_to_the_vertex() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let p = Point3::new(4.0, 6.0, 15.0);
        for (v, vertex) in b.vertices().iter() {
            let d = vertex_distance(&b, v, p).unwrap();
            assert_eq!(d, point_distance(vertex.point, p).unwrap());
        }
        let far = Point3::new(1.0, 2.0, 3.0);
        let corner = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point == far)
            .unwrap();
        encloses(vertex_distance(&b, corner, p).unwrap(), far, p, 13.0);
    }

    #[test]
    fn edge_face_gap_samples_of_a_box_edge_on_its_own_and_a_far_face() {
        // A box edge on its own face's plane: every sample's gap is 0. On the opposite
        // face's plane (z = 3 against z = 0): every sample's gap is 3.
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let faces = get_faces(&b).unwrap();
        let plane_z = |f: FaceId, z: f64| {
            let bx = face_bounding_box(&k, &b, f, true).unwrap();
            (bx.min().z - z).abs() < 1e-12 && (bx.max().z - z).abs() < 1e-12
        };
        let top = *faces.iter().find(|&&f| plane_z(f, 3.0)).unwrap();
        let bottom = *faces.iter().find(|&&f| plane_z(f, 0.0)).unwrap();
        let bottom_edge = get_edges(&b)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let x = edge_bounding_box(&k, &b, e, true).unwrap();
                x.max().z.abs() < 1e-12
            })
            .unwrap();
        let own = edge_face_gap_samples(&k, &b, bottom_edge, bottom).unwrap();
        assert!(!own.is_empty());
        for s in &own {
            assert!(s.distance.value <= 1e-12, "{s:?}");
            encloses(
                s.distance,
                s.edge_point,
                s.face_point,
                s.edge_point.distance(s.face_point),
            );
        }
        let far = edge_face_gap_samples(&k, &b, bottom_edge, top).unwrap();
        assert_eq!(far.len(), own.len());
        for s in &far {
            assert!((s.distance.value - 3.0).abs() <= 1e-12, "{s:?}");
            assert!(s.distance.bound <= 1e-14, "{s:?}");
            // the plane z = 3 is 3 from a point at z = 0: the proved bound holds it
            let sb = s.surface_bound.unwrap();
            assert!((3.0..=3.0 + 1e-12).contains(&sb), "{s:?}");
        }
        for s in &own {
            let sb = s.surface_bound.unwrap();
            assert!(sb >= s.edge_point.z.abs() && sb <= 1e-12, "{s:?}");
        }
    }

    #[test]
    fn a_gap_sample_s_surface_bound_covers_the_exact_surface() {
        // a sphere's seam edge against its own face: the exact distance from each sample's
        // edge point to the sphere, | |p - c| - r |, is within the proved bound, which a
        // rounded face point alone does not give (it is off the sphere by its rounding)
        let mut k = Kernel::default();
        let c = Point3::new(0.3, -0.7, 0.1);
        let r = 1.0 / 3.0;
        let b = crate::primitive::api_primitives::create_sphere(&mut k, c, r).unwrap();
        let f = get_faces(&b).unwrap()[0];
        let mut n = 0;
        for e in get_edges(&b).unwrap() {
            for s in edge_face_gap_samples(&k, &b, e, f).unwrap() {
                let sb = s.surface_bound.unwrap();
                let exact = (point_distance(s.edge_point, c).unwrap().value - r).abs();
                assert!(sb + 1e-15 >= exact, "{s:?}");
                assert!(sb <= 1e-12, "{s:?}");
                n += 1;
            }
        }
        assert!(n > 0);
        // an offset surface is not enclosed: its samples are samples only
        let sphere = b.face(f).unwrap().surface.clone().unwrap();
        let off = Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(&k, 0.1, sphere, true, 0).unwrap(),
        );
        assert_eq!(
            surface_bound(&k, &off, Point3::ZERO, Point2::new(10.0, 5.0)).unwrap(),
            None
        );
    }

    #[test]
    fn a_sample_where_the_weight_is_not_proved_positive_has_no_bound() {
        // a bilinear patch whose weight is 0 at its corner (0, 0): S is not enclosed there
        // (surface_point's Degenerate), so that sample has no bound, and the query goes on;
        // inside the patch the weight is positive and the bound is given
        let k = Kernel::default();
        let knots = vec![0., 0., 1., 1.];
        let s = Surface::from(BSplineSurface::from_nurb(
            NlSurface::new(
                vec![
                    vec![CPoint::new(0., 0., 0., 0.), CPoint::new(0., 1., 0., 1.)],
                    vec![CPoint::new(1., 0., 0., 1.), CPoint::new(1., 1., 0., 1.)],
                ],
                1,
                1,
                knots.clone(),
                knots,
            )
            .unwrap(),
            false,
        ));
        assert!(matches!(
            crate::query::normal::surface_point(&k, &s, Point2::new(0.0, 0.0)),
            Err(SolidError::Degenerate { .. })
        ));
        let p = Point3::new(0.5, 0.5, 1.0);
        assert_eq!(
            surface_bound(&k, &s, p, Point2::new(0.0, 0.0)).unwrap(),
            None
        );
        assert!(surface_bound(&k, &s, p, Point2::new(0.5, 0.5))
            .unwrap()
            .is_some());
    }

    #[test]
    fn face_point_candidates_preserve_order_tolerance_and_selection() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let mut faces = get_faces(&b).unwrap();
        faces.reverse();
        let candidates = FacePointCandidates::new(&k, &b, &faces, None).unwrap();
        let p = Point3::new(0.0, 1.0, 1.5);
        let on = candidates
            .at_point(p, 0.0, None)
            .unwrap()
            .collect::<Vec<_>>();
        // Only the x=0 face's box contains the middle of that face. The other five
        // boxes are confined to the planes x=1, y=0, y=2, z=0 and z=3.
        assert_eq!(on.len(), 1);
        let (index, face) = on[0];
        assert_eq!(faces[index], face);
        // Kernel boxes already include their own face/edge tolerance bands. Test
        // the requested extra tolerance from the actual cached box's lower bound.
        let bounds = face_bounding_box(&k, &b, face, false).unwrap();
        let near = Point3::new(bounds.min().x - 0.5e-6, 1.0, 1.5);
        assert_eq!(
            candidates
                .at_point(near, 1e-6, None)
                .unwrap()
                .collect::<Vec<_>>(),
            on
        );
        assert!(candidates
            .at_point(near, 0.0, None)
            .unwrap()
            .next()
            .is_none());
        for p in [Point3::new(-1.0, 1.0, 1.5), Point3::new(0.5, 1.0, 1.5)] {
            assert!(candidates.at_point(p, 0.0, None).unwrap().next().is_none());
        }
        // The middle of the edge x=y=0 lies in two face boxes. Cache filtering
        // retains their supplied order and a selected index chooses either one.
        let edge = Point3::new(0.0, 0.0, 1.5);
        let incident = candidates
            .at_point(edge, 0.0, None)
            .unwrap()
            .collect::<Vec<_>>();
        assert_eq!(incident.len(), 2);
        assert!(incident[0].0 < incident[1].0);
        for (index, face) in incident {
            assert_eq!(
                candidates
                    .at_point(edge, 0.0, Some(index))
                    .unwrap()
                    .collect::<Vec<_>>(),
                [(index, face)]
            );
            let selected = FacePointCandidates::new(&k, &b, &faces, Some(index)).unwrap();
            assert_eq!(
                selected
                    .at_point(edge, 0.0, None)
                    .unwrap()
                    .collect::<Vec<_>>(),
                [(index, face)]
            );
        }
        assert!(FacePointCandidates::new(&k, &b, &faces, Some(faces.len())).is_err());
        assert!(candidates
            .at_point(Point3::new(f64::NAN, 0.0, 0.0), 0.0, None)
            .is_err());
        assert!(candidates.at_point(p, -1.0, None).is_err());
        assert!(candidates.at_point(p, f64::INFINITY, None).is_err());
        assert!(FacePointCandidates::default()
            .at_point(p, 0.0, None)
            .unwrap()
            .next()
            .is_none());
    }

    #[test]
    fn point_normals_use_trim_and_the_chosen_face_sense() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let p = Point3::new(0.0, 1.0, 1.5);
        let mut found = 0;
        for f in get_faces(&b).unwrap() {
            let (a, c) = face::faceuses(&b, f).unwrap();
            let (a, c) = (a.unwrap(), c.unwrap());
            if let Some(n) = face_normal_at_point(&k, &mut b, f, p, 1e-6, a).unwrap() {
                let reversed = face_normal_at_point(&k, &mut b, f, p, 1e-6, c)
                    .unwrap()
                    .unwrap();
                // The x=0 plane's unit normal has only an x component. Turning the
                // chosen face use reverses it, regardless of the surface's parameters.
                assert_eq!(n.value.x.abs(), 1.0);
                assert_eq!((n.value.y, n.value.z), (0.0, 0.0));
                assert_eq!(n.value, -reversed.value);
                assert!(n.bound < 1e-12);
                let off_trim = Point3::new(0.0, 3.0, 1.5);
                assert_eq!(
                    face_normal_at_point(&k, &mut b, f, off_trim, 1e-6, a).unwrap(),
                    None
                );
                assert!(face_normal_at_point(&k, &mut b, f, p, -1.0, a).is_err());
                let nonfinite = Point3::new(f64::NAN, 1.0, 1.5);
                assert!(face_normal_at_point(&k, &mut b, f, nonfinite, 1e-6, a).is_err());
                found += 1;
            }
        }
        assert_eq!(found, 1);
    }

    #[test]
    fn face_normal_at_vertex_and_clamped_uv_match_face_sense() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let faces = get_faces(&b).unwrap();
        let vertices: Vec<VertexId> = b.vertices().ids().collect();
        let (mut on_count, mut off_count) = (0usize, 0usize);
        for &f in &faces {
            let (a, c) = face::faceuses(&b, f).unwrap();
            let (a, c) = (a.unwrap(), c.unwrap());
            for &v in &vertices {
                if crate::topology::vertex::vertexuse_of_face(&b, v, Some(f))
                    .unwrap()
                    .is_some()
                {
                    let n = face_normal_at_vertex(&k, &mut b, v, f, a).unwrap();
                    let rev = face_normal_at_vertex(&k, &mut b, v, f, c).unwrap();
                    assert_eq!(n.value, -rev.value);
                    assert!(n.bound <= 1e-12, "{n:?}");
                    on_count += 1;
                } else {
                    assert!(face_normal_at_vertex(&k, &mut b, v, f, a).is_err());
                    off_count += 1;
                }
            }
        }
        assert_eq!((on_count, off_count), (24, 24));

        let f0 = faces[0];
        let (a, _) = face::faceuses(&b, f0).unwrap();
        let a = a.unwrap();
        let domain = b
            .face(f0)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let n_max = face_normal_at_uv(&k, &b, f0, domain.max(), a).unwrap();
        let overshoot = Point2::new(domain.max().x + 1e-12, domain.max().y + 1e-12);
        let n_clamped = face_normal_at_clamped_uv(&k, &b, f0, overshoot, a).unwrap();
        assert_eq!(n_clamped.value, n_max.value);
        assert!(face_normal_at_clamped_uv(&k, &b, f0, Point2::UNDEF, a).is_err());
        assert!(face_normal_at_clamped_uv(&k, &b, f0, Point2::new(f64::NAN, 0.0), a).is_err());
    }

    #[test]
    fn edgeuse_face_frame_normals_of_a_box_edge() {
        // every edge use of a box: its face's normal there is that face's axis, the two
        // uses of the face give opposite senses, each proved to rounding; a cylinder's
        // side at an edge of its cap: radial
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                .unwrap();
        let uses: Vec<EdgeuseId> = b.edgeuses().ids().collect();
        let mut checked = 0;
        for u in uses {
            let Some(f) = eu::face(&b, u).unwrap() else {
                continue;
            };
            let e = b.edgeuse(u).unwrap().edge.unwrap();
            let ivl = b.edge(e).unwrap().interval;
            let t = 0.5 * (ivl.min() + ivl.max());
            let (x, y) = face::faceuses(&b, f).unwrap();
            let (x, y) = (x.unwrap(), y.unwrap());
            let a = edgeuse_face_frame(&k, &mut b, u, t, x).unwrap();
            let c = edgeuse_face_frame(&k, &mut b, u, t, y).unwrap();
            assert_eq!(a.normal.value, -c.normal.value);
            let n = a.normal.value;
            let axis = [n.x.abs(), n.y.abs(), n.z.abs()];
            assert_eq!(axis.iter().filter(|&&v| v == 1.0).count(), 1, "{n:?}");
            // (the net's enclosure widened at each of its few dozen operations)
            assert!(a.normal.bound <= 1e-13, "{:?}", a.normal);
            checked += 1;
        }
        // 12 edges, each in 2 faces, each face with a loop use on each of its 2 face uses
        assert_eq!(checked, 48);
        // another face's faceuse is refused
        let u = b.edgeuses().ids().next().unwrap();
        let f = eu::face(&b, u).unwrap().unwrap();
        let other = get_faces(&b)
            .unwrap()
            .into_iter()
            .find(|&g| g != f)
            .unwrap();
        let (x, _) = face::faceuses(&b, other).unwrap();
        assert!(edgeuse_face_frame(&k, &mut b, u, 0.5, x.unwrap()).is_err());
        // a faceuse whose orientation is unknown has no proved sense: refused, not taken as
        // reversed
        let (x, _) = face::faceuses(&b, f).unwrap();
        let x = x.unwrap();
        b.faceuse_mut(x).unwrap().orientation = OrientType::Unknown;
        assert!(matches!(
            edgeuse_face_frame(&k, &mut b, u, 0.5, x),
            Err(SolidError::Unsupported { .. })
        ));
    }

    #[test]
    fn closed_touching_solids_of_a_box_a_sheet_and_two_boxes_on_an_edge() {
        use crate::geom::a_object::BooleanOperation;
        use crate::primitive::api_primitives::{create_box, create_plane};
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let a = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        assert!(brep_is_closed_touching_solids(&a).unwrap());
        let sheet = create_plane(&mut k, Point3::ZERO, 1.0, 1.0).unwrap();
        assert!(!brep_is_closed_touching_solids(&sheet).unwrap());
        // two unit boxes meeting along the edge x = y = 1: closed, not a manifold solid
        let b = create_box(&mut k, Point3::new(1.0, 1.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let u = crate::boolean::api_brep::boolean(&mut k, a, b, BooleanOperation::Union)
            .unwrap()
            .result;
        assert!(!brep_is_manifold_solid(&u).unwrap());
        assert!(brep_is_closed_touching_solids(&u).unwrap());
    }

    /// A square tube, 20 x 20 outside and 16 x 16 inside, 40 long: every material point lies in
    /// its 2 mm walls, where its box's centre and quarter points all fall in the hole. A plate
    /// 0.01 thick, thinner than the first step, still gives a point under each face.
    #[test]
    fn material_points_lie_in_a_tubes_walls_and_in_a_thin_plate() {
        use crate::geom::a_object::BooleanOperation;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let outer = create_box(&mut k, Point3::ZERO, 20.0, 20.0, 40.0).unwrap();
        let hole = create_box(&mut k, Point3::new(2.0, 2.0, -1.0), 16.0, 16.0, 42.0).unwrap();
        let mut tube =
            crate::boolean::api_brep::boolean(&mut k, outer, hole, BooleanOperation::Difference)
                .unwrap()
                .result;
        let faces = get_faces(&tube).unwrap().len();
        let points = material_points(&k, &mut tube, 64).unwrap();
        assert_eq!(points.len(), faces, "{points:?}");
        let tol = brep_zone_tol_3d(&k, &tube, SmallTopoType::NormalSize);
        let mut classifier = BrepClassifier::of_brep(&tube);
        for p in &points {
            let in_box = p.x > 0.0 && p.x < 20.0 && p.y > 0.0 && p.y < 20.0;
            let in_wall = p.x < 2.0 || p.x > 18.0 || p.y < 2.0 || p.y > 18.0;
            assert!(in_box && in_wall && p.z > 0.0 && p.z < 40.0, "{p:?}");
            let pc = classifier.point_3d_classify(&k, *p, tol, true).unwrap();
            assert_eq!(pc.point_class(), PointClassType::Region, "{p:?}");
        }
        // no more points than asked for, spread over the faces
        assert_eq!(material_points(&k, &mut tube, 3).unwrap().len(), 3);
        assert!(material_points(&k, &mut tube, 0).unwrap().is_empty());

        let mut plate = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 0.01).unwrap();
        let points = material_points(&k, &mut plate, 64).unwrap();
        assert_eq!(points.len(), 6, "{points:?}");
        assert!(points.iter().all(|p| p.z > 0.0 && p.z < 0.01), "{points:?}");
    }

    /// A small body with a large tolerance (box diagonal under `1e4 * tol`) still tries a step at
    /// `4 * tol` and returns material points; a degenerate sub-tolerance body returns empty cleanly.
    #[test]
    fn material_points_of_small_high_tolerance_body_tries_tolerance_step() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel {
            fixes: crate::kernel::UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut small = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        small.set_tolerance(1e-2);
        let points = material_points(&k, &mut small, 64).unwrap();
        assert_eq!(points.len(), 6, "{points:?}");
        let tol = brep_zone_tol_3d(&k, &small, SmallTopoType::NormalSize);
        let mut classifier = BrepClassifier::of_brep(&small);
        for p in &points {
            assert!(
                p.x > 0.0 && p.x < 1.0 && p.y > 0.0 && p.y < 1.0 && p.z > 0.0 && p.z < 1.0,
                "{p:?}"
            );
            let pc = classifier.point_3d_classify(&k, *p, tol, true).unwrap();
            assert_eq!(pc.point_class(), PointClassType::Region, "{p:?}");
        }

        let mut tiny = create_box(&mut k, Point3::ZERO, 0.005, 0.005, 0.005).unwrap();
        tiny.set_tolerance(1e-2);
        assert!(material_points(&k, &mut tiny, 64).unwrap().is_empty());
    }

    #[test]
    fn material_census_of_a_box_and_an_empty_brep() {
        // the repro of issue 1436: one material region, the infinite region is no void
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(
            &mut k,
            Vec3::new(1.0, -2.0, 3.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        assert_eq!(brep_material_census(&b).unwrap(), (1, 0));
        assert_eq!(brep_material_census(&Brep::new()).unwrap(), (0, 0));
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Object(ObjectKind);
    impl SolutionObject for Object {
        fn kind(&self) -> ObjectKind {
            self.0
        }
    }

    struct Geometry {
        curve: Curve,
        surface: Surface,
    }
    impl Geometry {
        fn new() -> Self {
            let knots = vec![0., 0., 1., 1.];
            Self {
                curve: Curve::from(BSplineCurve::from_nurb(
                    NlCurve::new(
                        vec![CPoint::new(0., 0., 0., 1.), CPoint::new(10., 0., 0., 1.)],
                        1,
                        knots.clone(),
                    )
                    .unwrap(),
                    3,
                    false,
                )),
                surface: Surface::from(BSplineSurface::from_nurb(
                    NlSurface::new(
                        vec![
                            vec![CPoint::new(0., 0., 0., 1.), CPoint::new(0., 1., 0., 1.)],
                            vec![CPoint::new(1., 0., 0., 1.), CPoint::new(1., 1., 0., 1.)],
                        ],
                        1,
                        1,
                        knots.clone(),
                        knots,
                    )
                    .unwrap(),
                    false,
                )),
            }
        }
    }
    impl TopologyObjects<Object> for Geometry {
        fn curve(&self, _: Object) -> Result<&Curve> {
            Ok(&self.curve)
        }
        fn analytic_curve_handle(&self, _: Object) -> Option<Object> {
            None
        }
        fn vertex_point(&self, _: Object) -> Result<Point3> {
            Ok(Point3::ZERO)
        }
        fn vertex_tolerance(&self, _: Object) -> Result<f64> {
            Ok(1e-5)
        }
        fn curve_edge(&self, _: Object) -> Result<Option<Object>> {
            Ok(None)
        }
        fn edge_curve(&self, _: Object) -> Result<Option<Object>> {
            Ok(Some(Object(ObjectKind::Curve)))
        }
        fn edge_interval(&self, _: Object) -> Result<Extent1d> {
            Ok(self.curve.natural_interval())
        }
        fn edge_tolerance(&self, _: Object) -> Result<f64> {
            Ok(1e-5)
        }
        fn surface_face(&self, _: Object) -> Result<Option<Object>> {
            Ok(None)
        }
        fn face_surface(&self, _: Object) -> Result<Object> {
            Ok(Object(ObjectKind::Surface))
        }
        fn surface(&self, _: Object) -> Result<&Surface> {
            Ok(&self.surface)
        }
        fn face_uv_domain(&self, _: Object) -> Result<Extent2d> {
            Ok(self.surface.natural_uv_domain_if_built())
        }
        fn face_tolerance(&self, _: Object) -> Result<f64> {
            Ok(1e-5)
        }
        fn surface_owner(&self, _: Object) -> Result<Option<Object>> {
            Ok(None)
        }
        fn shape_member(&self, _: Object) -> ShapeMember {
            ShapeMember::Other
        }
    }

    #[test]
    fn solution_point_preserves_upstream_parameter_advances() {
        let k = &Kernel::default();
        let objects = Geometry::new();
        for (preceding, expected_x) in [
            (ObjectKind::Surface, 2.5),
            (ObjectKind::Curve, 5.),
            (ObjectKind::Edge, 5.),
            (ObjectKind::Face, 7.5),
        ] {
            let mut solution = Solution::new();
            solution.num_objects = 2;
            solution.objects[0] = Some(Object(preceding));
            solution.objects[1] = Some(Object(ObjectKind::Curve));
            for (i, t) in [0.25, 0.5, 0.75].into_iter().enumerate() {
                *solution.start.param_mut(i).unwrap() = t;
            }
            assert_eq!(
                solution_point(k, &objects, &solution, 1).unwrap(),
                Point3::new(expected_x, 0., 0.),
                "preceding {preceding:?}"
            );
        }
    }

    #[test]
    fn solution_point_ignores_ordinary_evaluation_failures() {
        let k = &Kernel::default();
        let objects = Geometry {
            curve: Curve::from(BSplineCurve::new(3)),
            surface: Surface::from(BSplineSurface::new()),
        };
        assert!(objects.curve.evaluate_point(k, 2.).is_err());
        assert!(objects
            .surface
            .evaluate_point(k, Point2::new(2., 2.))
            .is_err());
        for kind in [
            ObjectKind::Curve,
            ObjectKind::Edge,
            ObjectKind::Surface,
            ObjectKind::Face,
        ] {
            let mut solution = Solution::new();
            solution.num_objects = 1;
            solution.objects[0] = Some(Object(kind));
            *solution.start.param_mut(0).unwrap() = 2.;
            *solution.start.param_mut(1).unwrap() = 2.;
            assert_eq!(
                solution_point(k, &objects, &solution, 0).unwrap(),
                Point3::UNDEF
            );
        }
    }

    #[test]
    fn target_classifier_resolves_notify_named_primitive_box() {
        let mut k = Kernel::default();
        let box_brep =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let mut target = Target::new(&box_brep);
        assert_eq!(
            target
                .classify(&k, Point3::new(0.5, 0.5, 0.5), 1e-5, false)
                .unwrap(),
            (PointClassType::Region, true)
        );
        assert_eq!(
            target
                .classify(&k, Point3::new(2.0, 2.0, 2.0), 1e-5, false)
                .unwrap(),
            (PointClassType::Region, false)
        );
    }

    /// A wire B-rep of one edge over `interval` of `curve`: the edge.
    fn wire(k: &mut Kernel, curve: Curve, interval: Extent1d) -> (Brep, EdgeId) {
        let mut b = Brep::new_with_infinite_region().unwrap();
        let e = crate::topology::brep::p5::create_wire_edge_from_curve(k, &mut b, curve, interval)
            .unwrap();
        (b, e)
    }

    /// A wire edge over the whole of `curve`.
    fn whole(k: &mut Kernel, curve: Curve) -> (Brep, EdgeId) {
        let interval = curve.natural_interval();
        wire(k, curve, interval)
    }

    /// The closest points of the arc of `radius` about `center` over the angles `from..to`
    /// (degrees from +X, counterclockwise; the kernel's exact circle segment, over its whole
    /// interval) and a whole analytic circle of `whole_radius` about (0, 0, `z`), both in XY
    /// planes ([`closest_to_members`]).
    fn arc_to_circle(
        center: Point3,
        radius: f64,
        [from, to]: [f64; 2],
        whole_radius: f64,
        z: f64,
    ) -> MembersClosest {
        let mut k = Kernel::default();
        let circle = crate::primitive::api_curves::create_analytic_circle(
            &k,
            Point3::new(0.0, 0.0, z),
            whole_radius,
        )
        .unwrap();
        let (mut b, e) = whole(&mut k, Curve::from(circle));
        let probe = Curve::from(
            crate::primitive::api_curves::create_arc(center, radius, from, to).unwrap(),
        );
        let interval = probe.natural_interval();
        // the arc runs from its `from` end to its `to` end
        for (t, deg) in [(interval.min(), from), (interval.max(), to)] {
            let end = probe.evaluate_point(&k, t).unwrap();
            let (cos, sin) = (det::cos(deg.to_radians()), det::sin(deg.to_radians()));
            let want = center + Vec3::new(radius * cos, radius * sin, 0.0);
            assert!(end.distance(want) <= 1e-9, "{end:?} {want:?}");
        }
        closest_to_members(
            &mut k,
            &mut b,
            BrepId::from_index(0),
            &[],
            &[e],
            Probe::Curve {
                curve: &probe,
                interval,
            },
        )
        .unwrap()
    }

    /// A half circle of radius 35 about the centre of a circle of radius 20 is 15 from it,
    /// at points on both.
    #[test]
    fn closest_to_members_of_concentric_circles_is_their_radii_apart() {
        let c = arc_to_circle(Point3::new(0.0, 0.0, 5.0), 35.0, [0.0, 180.0], 20.0, 5.0);
        assert!((c.distance - 15.0).abs() <= 1e-9, "{c:?}");
        let radius = |p: Point3| det::hypot(p.x, p.y);
        assert!((radius(c.on_probe) - 35.0).abs() <= 1e-9, "{c:?}");
        assert!((radius(c.on_members) - 20.0).abs() <= 1e-9, "{c:?}");
        assert!(c.on_probe.y >= -1e-9, "{c:?}");
    }

    /// The radius 35 arc moved 2 up, over its lower left quarter, against the radius 20 circle:
    /// a point P of the circle is 35 - |P - C| from the arc's circle, largest |P - C| at
    /// P = (0, -20), whose nearest arc point is the arc's end (0, -33): 13 apart.
    #[test]
    fn closest_to_members_of_shifted_circles_is_at_their_lowest_points() {
        let c = arc_to_circle(Point3::new(0.0, 2.0, 0.0), 35.0, [180.0, 270.0], 20.0, 0.0);
        assert!((c.distance - 13.0).abs() <= 1e-9, "{c:?}");
        assert!(
            c.on_members.distance(Point3::new(0.0, -20.0, 0.0)) <= 1e-9,
            "{c:?}"
        );
        assert!(
            c.on_probe.distance(Point3::new(0.0, -33.0, 0.0)) <= 1e-9,
            "{c:?}"
        );
    }

    /// A radius 10 arc about (40, 0) over 0°..170° against the radius 10 circle about the
    /// origin: the circles come nearest at 180° on the arc's circle, past its end, and a point
    /// at angle t of the arc is sqrt(1700 + 800 cos t) - 10 from the circle, least at the end
    /// E (t = 170°), with the circle's point 10 E / |E|.
    #[test]
    fn closest_to_members_of_an_arc_past_its_end_is_at_the_end() {
        let end = 170f64.to_radians();
        let c = arc_to_circle(Point3::new(40.0, 0.0, 0.0), 10.0, [0.0, 170.0], 10.0, 0.0);
        let e = Point3::new(40.0 + 10.0 * det::cos(end), 10.0 * det::sin(end), 0.0);
        let reach = (1700.0 + 800.0 * det::cos(end)).sqrt();
        assert!((c.distance - (reach - 10.0)).abs() <= 1e-9, "{c:?}");
        assert!(c.on_probe.distance(e) <= 1e-9, "{c:?}");
        let near = Point3::new(e.x * 10.0 / reach, e.y * 10.0 / reach, 0.0);
        assert!(c.on_members.distance(near) <= 1e-9, "{c:?}");
    }

    /// Each crossing's point is on its edge at its parameter, to 1e-9.
    fn on_the_edge(k: &Kernel, b: &Brep, e: EdgeId, crossings: &[PlaneCrossing]) {
        let curve = b.edge(e).unwrap().curve.clone().unwrap();
        for c in crossings {
            let ends = match c {
                PlaneCrossing::Point(p) => vec![*p],
                PlaneCrossing::Along { start, end } => vec![*start, *end],
            };
            for end in ends {
                let at = curve.evaluate_point(k, end.parameter).unwrap();
                assert!(at.distance(end.point) <= 1e-9, "{c:?}");
            }
        }
    }

    /// The crossings are points, at `expected` in this order, to 1e-9.
    fn points_at(crossings: &[PlaneCrossing], expected: &[Point3]) {
        assert_eq!(crossings.len(), expected.len(), "{crossings:?}");
        for (c, want) in crossings.iter().zip(expected) {
            let PlaneCrossing::Point(p) = c else {
                panic!("not a point: {c:?}")
            };
            assert!(p.point.distance(*want) <= 1e-9, "{c:?} against {want:?}");
        }
    }

    /// The crossings are one stretch from `a` to `b`, to 1e-9.
    fn along(crossings: &[PlaneCrossing], a: Point3, b: Point3) {
        let [PlaneCrossing::Along { start, end }] = crossings else {
            panic!("not one stretch: {crossings:?}")
        };
        assert!(
            start.point.distance(a) <= 1e-9 && end.point.distance(b) <= 1e-9,
            "{crossings:?}"
        );
    }

    #[test]
    fn edge_plane_crossings_of_a_straight_edge() {
        // the segment (0,0,0)-(10,0,0) against x = 2.5: one point; against y = 0 (the
        // normal not of unit length): the whole edge; against z = 1: none
        let mut k = Kernel::default();
        let line = |a: Point3, b: Point3| {
            Curve::from(crate::primitive::api_curves::create_line_segment(a, b).unwrap())
        };
        let (b, e) = whole(&mut k, line(Point3::ZERO, Point3::new(10.0, 0.0, 0.0)));
        let across = edge_plane_crossings(&k, &b, e, Point3::new(2.5, 0.0, 0.0), Vec3::X).unwrap();
        points_at(&across, &[Point3::new(2.5, 0.0, 0.0)]);
        on_the_edge(&k, &b, e, &across);
        let PlaneCrossing::Point(p) = across[0] else {
            panic!("not a point")
        };
        assert_eq!(p.vertex, None, "inside the edge");
        let lying =
            edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::new(0.0, 2.0, 0.0)).unwrap();
        along(&lying, Point3::ZERO, Point3::new(10.0, 0.0, 0.0));
        on_the_edge(&k, &b, e, &lying);
        assert!(
            edge_plane_crossings(&k, &b, e, Point3::new(0.0, 0.0, 1.0), Vec3::Z)
                .unwrap()
                .is_empty()
        );
        // the same line over the stretch from 4 to 10 of the segment's 0 to 1: its curve
        // crosses x = 2.5, the edge doesn't
        let (b, e) = wire(
            &mut k,
            line(Point3::ZERO, Point3::new(10.0, 0.0, 0.0)),
            Extent1d::from_min_max(0.4, 1.0),
        );
        assert!(
            edge_plane_crossings(&k, &b, e, Point3::new(2.5, 0.0, 0.0), Vec3::X)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn edge_plane_crossings_of_a_circular_edge() {
        // a circle of radius 5 about the origin in z = 0: x = 3 meets it at (3, -4) and
        // (3, 4); y = 5 touches it at (0, 5) inside the edge; z = 0 holds all of it
        let mut k = Kernel::default();
        let circle =
            crate::primitive::api_curves::create_analytic_circle(&k, Point3::ZERO, 5.0).unwrap();
        let (b, e) = whole(&mut k, Curve::from(circle));
        let mut two = edge_plane_crossings(&k, &b, e, Point3::new(3.0, 0.0, 0.0), Vec3::X).unwrap();
        on_the_edge(&k, &b, e, &two);
        two.sort_by(|a, c| match (a, c) {
            (PlaneCrossing::Point(a), PlaneCrossing::Point(c)) => a.point.y.total_cmp(&c.point.y),
            _ => std::cmp::Ordering::Equal,
        });
        points_at(
            &two,
            &[Point3::new(3.0, -4.0, 0.0), Point3::new(3.0, 4.0, 0.0)],
        );
        let touch = edge_plane_crossings(&k, &b, e, Point3::new(0.0, 5.0, 0.0), Vec3::Y).unwrap();
        points_at(&touch, &[Point3::new(0.0, 5.0, 0.0)]);
        let PlaneCrossing::Point(p) = touch[0] else {
            panic!("not a point")
        };
        assert_eq!(p.vertex, None, "a touch inside the edge has no vertex");
        let lying = edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::Z).unwrap();
        assert_eq!(lying.len(), 1, "{lying:?}");
        assert!(matches!(lying[0], PlaneCrossing::Along { .. }), "{lying:?}");
        on_the_edge(&k, &b, e, &lying);
    }

    #[test]
    fn edge_plane_crossings_of_an_elliptical_edge() {
        // the ellipse x^2/36 + y^2/16 = 1 in z = 0 against x = 3: y = +-4 sqrt(3)/2
        let mut k = Kernel::default();
        let ellipse =
            crate::primitive::api_curves::create_ellipse(&k, Point3::ZERO, 6.0, 4.0).unwrap();
        let (b, e) = whole(&mut k, Curve::from(ellipse));
        let mut two = edge_plane_crossings(&k, &b, e, Point3::new(3.0, 0.0, 0.0), Vec3::X).unwrap();
        on_the_edge(&k, &b, e, &two);
        two.sort_by(|a, c| match (a, c) {
            (PlaneCrossing::Point(a), PlaneCrossing::Point(c)) => a.point.y.total_cmp(&c.point.y),
            _ => std::cmp::Ordering::Equal,
        });
        let y = 2.0 * 3.0_f64.sqrt();
        points_at(&two, &[Point3::new(3.0, -y, 0.0), Point3::new(3.0, y, 0.0)]);
    }

    /// A cubic B-spline of three spans that is one polynomial curve: x = t, y =
    /// 10 (t - 0.2)(t - 0.5)(t - 0.8), z = 0 on [0, 1], each span's control points the
    /// cubic's blossom values at its ends, so it meets y = 0 at x = 0.2, 0.5 and 0.8.
    fn three_span_cubic() -> Curve {
        let c = [-0.8, 6.6, -15.0, 10.0];
        let blossom = |u: [f64; 3]| {
            let sum = u[0] + u[1] + u[2];
            let pairs = u[0] * u[1] + u[0] * u[2] + u[1] * u[2];
            let x = sum / 3.0;
            let y = c[0] + c[1] * sum / 3.0 + c[2] * pairs / 3.0 + c[3] * u[0] * u[1] * u[2];
            CPoint::from_point(Point3::new(x, y, 0.0))
        };
        let (a, b) = (1.0 / 3.0, 2.0 / 3.0);
        let mut pw = Vec::new();
        for (l, r) in [(0.0, a), (a, b), (b, 1.0)] {
            if pw.is_empty() {
                pw.push(blossom([l, l, l]));
            }
            pw.extend([blossom([l, l, r]), blossom([l, r, r]), blossom([r, r, r])]);
        }
        let knots = [0.0, 0.0, 0.0, 0.0, a, a, a, b, b, b, 1.0, 1.0, 1.0, 1.0];
        Curve::from(BSplineCurve::from_data(3, 9, 13, 3, &pw, &knots).unwrap())
    }

    #[test]
    fn edge_plane_crossings_of_a_b_spline_edge_of_three_spans() {
        let mut k = Kernel::default();
        let (b, e) = whole(&mut k, three_span_cubic());
        let three = edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::Y).unwrap();
        on_the_edge(&k, &b, e, &three);
        points_at(&three, &[0.2, 0.5, 0.8].map(|x| Point3::new(x, 0.0, 0.0)));
        // over [0, 0.6] the edge holds the first two; its curve's third is past its end
        let (b, e) = wire(&mut k, three_span_cubic(), Extent1d::from_min_max(0.0, 0.6));
        let two = edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::Y).unwrap();
        points_at(&two, &[0.2, 0.5].map(|x| Point3::new(x, 0.0, 0.0)));
    }

    /// The edge's own tolerance is the tube the solve finds a touch in. The three-span cubic
    /// peaks at x* = 0.5 - 0.3 / sqrt(3), y* = 20 (0.3)^3 / (3 sqrt(3)), with |y''| = 60 (0.3) /
    /// sqrt(3) there, so the plane y = y* + 5e-4 passes within 1e-3 of it only for
    /// |x - x*| <= sqrt(1e-3 / |y''|), under 0.01. An edge of tolerance 1e-3 touches that plane
    /// there; one of 1e-5 (the default zone tolerance) doesn't, nor does the 1e-3 edge a plane
    /// 2e-3 above the peak. The edge runs over [0, 0.6], where the peak is the curve's highest
    /// point: past x = 0.8 the curve rises to 0.8 and crosses every plane above the peak.
    #[test]
    fn edge_plane_crossings_follow_the_edge_s_own_tolerance() {
        let h = 0.3_f64;
        let (x_peak, y_peak) = (
            0.5 - h / 3.0_f64.sqrt(),
            20.0 * det::powi(h, 3) / (3.0 * 3.0_f64.sqrt()),
        );
        let mut k = Kernel::default();
        let crossings = |k: &mut Kernel, tolerance: f64, above: f64| {
            let (mut b, e) = wire(k, three_span_cubic(), Extent1d::from_min_max(0.0, 0.6));
            b.edge_mut(e).unwrap().tolerance = tolerance;
            let plane = Point3::new(0.0, y_peak + above, 0.0);
            let found = edge_plane_crossings(k, &b, e, plane, Vec3::Y).unwrap();
            on_the_edge(k, &b, e, &found);
            found
        };
        let touch = crossings(&mut k, 1e-3, 5e-4);
        assert!(!touch.is_empty(), "within the edge's tolerance of the peak");
        for c in &touch {
            let ends = match c {
                PlaneCrossing::Point(p) => vec![*p],
                PlaneCrossing::Along { start, end } => vec![*start, *end],
            };
            assert!(
                ends.iter().all(|end| (end.point.x - x_peak).abs() <= 0.01),
                "{c:?}"
            );
        }
        assert!(
            crossings(&mut k, 1e-3, 2e-3).is_empty(),
            "beyond its tolerance"
        );
        assert!(crossings(&mut k, 1e-5, 5e-4).is_empty(), "a tighter edge");
    }

    #[test]
    fn edge_plane_crossings_of_a_rational_quarter_circle() {
        // the NURBS quarter circle of radius 5 from (5, 0) to (0, 5) in z = 0 (weights 1,
        // sqrt(2)/2, 1) against x = 3: at (3, 4)
        let mut k = Kernel::default();
        let w = 0.5_f64.sqrt();
        let pw = [
            CPoint::new(5.0, 0.0, 0.0, 1.0),
            CPoint::new(5.0 * w, 5.0 * w, 0.0, w),
            CPoint::new(0.0, 5.0, 0.0, 1.0),
        ];
        let quarter = Curve::from(
            BSplineCurve::from_data(3, 2, 5, 2, &pw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
        );
        let (b, e) = whole(&mut k, quarter);
        let one = edge_plane_crossings(&k, &b, e, Point3::new(3.0, 0.0, 0.0), Vec3::X).unwrap();
        on_the_edge(&k, &b, e, &one);
        points_at(&one, &[Point3::new(3.0, 4.0, 0.0)]);
    }

    #[test]
    fn edge_plane_crossings_refuses_what_has_no_plane_or_edge() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let e = get_edges(&b).unwrap()[0];
        let bad = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
        for x in bad {
            for (point, normal) in [
                (Point3::new(x, 0.0, 0.0), Vec3::Z),
                (Point3::ZERO, Vec3::new(0.0, x, 1.0)),
            ] {
                let refused = edge_plane_crossings(&k, &b, e, point, normal);
                assert!(
                    matches!(refused, Err(SolidError::InvalidInput { .. })),
                    "{point:?} {normal:?}: {refused:?}"
                );
            }
        }
        let zero = edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::ZERO);
        assert!(
            matches!(zero, Err(SolidError::InvalidInput { .. })),
            "{zero:?}"
        );
        let dangling = edge_plane_crossings(&k, &b, EdgeId::from_index(999), Point3::ZERO, Vec3::Z);
        assert!(
            matches!(dangling, Err(SolidError::NotFound { .. })),
            "{dangling:?}"
        );
    }

    #[test]
    fn edge_plane_crossings_of_an_edge_that_misses_the_plane_is_empty() {
        let mut k = Kernel::default();
        let circle =
            crate::primitive::api_curves::create_analytic_circle(&k, Point3::ZERO, 5.0).unwrap();
        let (b, e) = whole(&mut k, Curve::from(circle));
        assert_eq!(
            edge_plane_crossings(&k, &b, e, Point3::new(0.0, 0.0, 1.0), Vec3::Z).unwrap(),
            Vec::new()
        );
        assert_eq!(
            edge_plane_crossings(&k, &b, e, Point3::new(5.5, 0.0, 0.0), Vec3::X).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn edge_plane_crossings_at_a_vertex_name_it() {
        // the plane x + y + z = 0 meets the box [0,1]x[0,2]x[0,3] at its corner (0,0,0)
        // alone: each of the three edges there crosses at that corner, at its interval's
        // end, and names the same vertex; the other nine edges miss it
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let corner = b
            .vertices()
            .ids()
            .find(|&v| b.vertex(v).unwrap().point == Point3::ZERO)
            .unwrap();
        let normal = Vec3::new(1.0, 1.0, 1.0);
        let mut at_corner = 0;
        for e in get_edges(&b).unwrap() {
            let crossings = edge_plane_crossings(&k, &b, e, Point3::ZERO, normal).unwrap();
            on_the_edge(&k, &b, e, &crossings);
            match crossings.as_slice() {
                [] => {}
                [PlaneCrossing::Point(p)] => {
                    assert_eq!(p.vertex, Some(corner), "{p:?}");
                    assert!(p.point.distance(Point3::ZERO) <= 1e-12, "{p:?}");
                    let ivl = b.edge(e).unwrap().interval;
                    assert!(
                        p.parameter == ivl.min() || p.parameter == ivl.max(),
                        "at its interval's end: {p:?} {ivl:?}"
                    );
                    at_corner += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(at_corner, 3);
        // the box's bottom, z = 0: its four bottom edges lie in it, each from vertex to
        // vertex; the four upright edges meet it at their bottom vertex
        let (mut lying, mut ends) = (0, 0);
        for e in get_edges(&b).unwrap() {
            let crossings = edge_plane_crossings(&k, &b, e, Point3::ZERO, Vec3::Z).unwrap();
            match crossings.as_slice() {
                [] => {}
                [PlaneCrossing::Along { start, end }] => {
                    assert!(
                        start.vertex.is_some()
                            && end.vertex.is_some()
                            && start.vertex != end.vertex,
                        "{crossings:?}"
                    );
                    lying += 1;
                }
                [PlaneCrossing::Point(p)] => {
                    assert!(p.vertex.is_some() && p.point.z.abs() <= 1e-12, "{p:?}");
                    ends += 1;
                }
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((lying, ends), (4, 4));
    }

    #[test]
    fn edge_crossing_on_face_solves_on_the_face_and_refuses_what_it_cannot() {
        // the box [0,1]x[0,2]x[0,3]: its upright edge at x = 1, y = 0 and its face x = 1. The line
        // from (0, 0, 1.5) to (2, 0, 1.5), on the face y = 0, guessed at 0.49, meets x = 1 at 0.5
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let at =
            |lo: f64, hi: f64, want: f64| (lo - want).abs() < 1e-12 && (hi - want).abs() < 1e-12;
        let upright = get_edges(&b)
            .unwrap()
            .into_iter()
            .find(|&e| {
                let x = edge_bounding_box(&k, &b, e, true).unwrap();
                at(x.min().x, x.max().x, 1.0) && at(x.min().y, x.max().y, 0.0)
            })
            .unwrap();
        let side = get_faces(&b)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let x = face_bounding_box(&k, &b, f, true).unwrap();
                at(x.min().x, x.max().x, 1.0)
            })
            .unwrap();
        let line = |a: Point3, c: Point3| {
            Curve::from(crate::primitive::api_curves::create_line_segment(a, c).unwrap())
        };
        let front = line(Point3::new(0.0, 0.0, 1.5), Point3::new(2.0, 0.0, 1.5));
        let ivl = front.natural_interval();
        let t = edge_crossing_on_face(&k, &b, upright, side, &front, &ivl, 0.49).unwrap();
        assert!((t - 0.5).abs() <= 1e-12, "{t}");
        // at y = 1 the line meets x = 1 a whole unit off the edge
        let off = line(Point3::new(0.0, 1.0, 1.5), Point3::new(2.0, 1.0, 1.5));
        let refused = edge_crossing_on_face(&k, &b, upright, side, &off, &ivl, 0.49).unwrap_err();
        assert_eq!(
            refused.query_failure(),
            Some(&QueryFailure::CrossingOffEdge),
            "{refused}"
        );
        assert_eq!(refused.sm_status(), Some(crate::error::SM_ERR));
        // in x = 0.5, along z, the line never meets x = 1
        let apart = line(Point3::new(0.5, 0.0, 0.0), Point3::new(0.5, 0.0, 3.0));
        let refused = edge_crossing_on_face(&k, &b, upright, side, &apart, &ivl, 0.5);
        assert!(
            matches!(refused, Err(SolidError::NotConverged { .. })),
            "{refused:?}"
        );
        let refused = edge_crossing_on_face(&k, &b, upright, side, &front, &ivl, f64::NAN);
        assert!(
            matches!(refused, Err(SolidError::InvalidInput { .. })),
            "{refused:?}"
        );
        let dangling = FaceId::from_index(999);
        let refused = edge_crossing_on_face(&k, &b, upright, dangling, &front, &ivl, 0.49);
        assert!(
            matches!(refused, Err(SolidError::NotFound { .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn curve_arc_length_and_point_at_arc_length_work_on_lines_arcs_and_polylines() {
        let k = Kernel::default();
        // Straight line of length 10 along +X
        let line = Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let ivl = line.natural_interval();
        let len = curve_arc_length(&k, &line, &ivl).unwrap();
        assert!((len - 10.0).abs() < 1e-9, "{len}");
        let s = curve_point_at_arc_length(&k, &line, &ivl, false, 3.0).unwrap();
        assert!(!s.past_end);
        assert!(s.point.distance(Point3::new(3.0, 0.0, 0.0)) < 1e-9);
        assert!(s.tangent.unwrap().distance(Vec3::X) < 1e-9);
        let from_end = curve_point_at_arc_length(&k, &line, &ivl, true, 2.5).unwrap();
        assert!(!from_end.past_end);
        assert!(from_end.point.distance(Point3::new(7.5, 0.0, 0.0)) < 1e-9);

        // Quarter circle of radius 4: arc length = 2*pi, halfway is at 45 degrees.
        let arc_record = crate::eval::Curve::Circle {
            frame: crate::eval::Frame {
                origin: [0.0, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 4.0,
        };
        let made_arc = crate::curve::from_parameters::from_parameters(
            &k,
            &arc_record,
            [0.0, core::f64::consts::FRAC_PI_2],
        )
        .unwrap();
        let arc_len = curve_arc_length(&k, &made_arc.curve, &made_arc.interval).unwrap();
        assert!(
            (arc_len - 2.0 * core::f64::consts::PI).abs() < 1e-6,
            "{arc_len}"
        );
        let mid_arc = curve_point_at_arc_length(
            &k,
            &made_arc.curve,
            &made_arc.interval,
            false,
            arc_len * 0.5,
        )
        .unwrap();
        let want = Point3::new(
            4.0 * core::f64::consts::FRAC_1_SQRT_2,
            4.0 * core::f64::consts::FRAC_1_SQRT_2,
            0.0,
        );
        assert!(mid_arc.point.distance(want) < 1e-5, "{:?}", mid_arc.point);

        // Right-angle polyline of total length 3 + 4 = 7.
        let poly_record = crate::eval::Curve::Polyline {
            points: vec![[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
        };
        let made_poly =
            crate::curve::from_parameters::from_parameters(&k, &poly_record, [0.0, 2.0]).unwrap();
        let poly_len = curve_arc_length(&k, &made_poly.curve, &made_poly.interval).unwrap();
        assert!((poly_len - 7.0).abs() < 1e-9, "{poly_len}");
        let p5 = curve_point_at_arc_length(&k, &made_poly.curve, &made_poly.interval, false, 5.0)
            .unwrap();
        assert!(
            p5.point.distance(Point3::new(3.0, 2.0, 0.0)) < 1e-6,
            "{:?}",
            p5.point
        );
        assert!(p5.tangent.unwrap().distance(Vec3::Y) < 1e-6);

        // Invalid inputs are refused cleanly.
        assert!(curve_point_at_arc_length(&k, &line, &ivl, false, -1.0).is_err());
        assert!(curve_point_at_arc_length(&k, &line, &ivl, false, f64::NAN).is_err());
    }

    /// `curve_length_and_midpoint` gives, to the bit, what `curve_arc_length` and then
    /// `curve_point_at_arc_length` at half that length give, each on a kernel of its own, on a
    /// line, an arc, a polyline and a cubic B-spline; `None` for an interval of no length.
    #[test]
    fn curve_length_and_midpoint_is_the_two_queries_in_turn() {
        let frame = crate::eval::Frame {
            origin: [1.0, 2.0, 3.0],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        };
        let cases = [
            (
                crate::eval::Curve::Line {
                    start: [0.0, 0.0, 0.0],
                    end: [40.0, 3.0, 1.0],
                },
                [0.0, 1.0],
            ),
            (
                crate::eval::Curve::Circle { frame, radius: 4.0 },
                [0.3, core::f64::consts::PI],
            ),
            (
                crate::eval::Curve::Polyline {
                    points: vec![[0.0, 0.0, 0.0], [3.0, 0.0, 0.0], [3.0, 4.0, 0.0]],
                },
                [0.0, 2.0],
            ),
            (
                crate::eval::Curve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    points: vec![
                        [0.0, 0.0, 0.0],
                        [10.0, 5.0, 0.0],
                        [20.0, -3.0, 2.0],
                        [30.0, 4.0, 1.0],
                    ],
                },
                [0.0, 1.0],
            ),
        ];
        let bits = |l: f64, p: Point3| (l.to_bits(), [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]);
        for (case, (record, range)) in cases.iter().enumerate() {
            let made = |k: &Kernel| {
                crate::curve::from_parameters::from_parameters(k, record, *range).unwrap()
            };
            let (k1, k2, k3) = (Kernel::default(), Kernel::default(), Kernel::default());
            let (m1, m2, m3) = (made(&k1), made(&k2), made(&k3));
            let length = curve_arc_length(&k1, &m1.curve, &m1.interval).unwrap();
            let mid = curve_point_at_arc_length(&k2, &m2.curve, &m2.interval, false, length * 0.5)
                .unwrap()
                .point;
            let (l, p) = curve_length_and_midpoint(&k3, &m3.curve, &m3.interval)
                .unwrap()
                .unwrap();
            assert_eq!(bits(l, p), bits(length, mid), "case {case}");
        }
        let k = Kernel::default();
        let line = Curve::from(
            crate::primitive::api_curves::create_line_segment(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            )
            .unwrap(),
        );
        let none = Extent1d::from_min_max(0.5, 0.5);
        assert!(curve_length_and_midpoint(&k, &line, &none)
            .unwrap()
            .is_none());
    }

    #[test]
    fn polyline_2d_queries_and_tangent_contacts_match_exact_geometry() {
        let poly = [
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(10.0, 10.0),
        ];
        assert_eq!(
            polyline_2d_bounds(&poly).unwrap(),
            Some((Point2::new(0.0, 0.0), Point2::new(10.0, 10.0)))
        );
        assert_eq!(polyline_2d_bounds(&[]).unwrap(), None);
        assert!(polyline_2d_bounds(&[Point2::new(f64::NAN, 0.0)]).is_err());

        let (d, closest) = polyline_2d_closest_point(Point2::new(4.0, 3.0), &poly)
            .unwrap()
            .unwrap();
        assert!((d - 3.0).abs() < 1e-12 && closest.distance(Point2::new(4.0, 0.0)) < 1e-12);
        assert!(polyline_2d_closest_point(Point2::new(f64::INFINITY, 0.0), &poly).is_err());

        let hit = segment_2d_intersection(
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 10.0),
            Point2::new(0.0, 10.0),
            Point2::new(10.0, 0.0),
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert!(hit.distance(Point2::new(5.0, 5.0)) < 1e-9);
        assert!(segment_2d_intersection(
            Point2::new(0.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(0.0, 5.0),
            Point2::new(10.0, 5.0),
            1e-6,
        )
        .unwrap()
        .is_none());

        let cross = [
            Point2::new(5.0, -2.0),
            Point2::new(5.0, 6.0),
            Point2::new(12.0, 6.0),
        ];
        let hits = polyline_2d_crossings(&poly, &cross, 1e-6).unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!(hits
            .iter()
            .any(|p| p.distance(Point2::new(5.0, 0.0)) < 1e-9));
        assert!(hits
            .iter()
            .any(|p| p.distance(Point2::new(10.0, 6.0)) < 1e-9));

        // Line tangent to circle (0, 5), r = 5 along y = 0.
        let lc = tangent_contact_line_circle_2d(
            Point2::new(-10.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(0.0, 5.0),
            5.0,
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert!(lc.distance(Point2::new(0.0, 0.0)) < 1e-9);
        assert!(tangent_contact_line_circle_2d(
            Point2::new(-10.0, 0.0),
            Point2::new(10.0, 0.0),
            Point2::new(0.0, 6.0),
            5.0,
            1e-6,
        )
        .unwrap()
        .is_none());

        // Externally and internally tangent circles.
        let ext = tangent_contact_circle_circle_2d(
            Point2::new(0.0, 0.0),
            3.0,
            Point2::new(8.0, 0.0),
            5.0,
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert!(ext.distance(Point2::new(3.0, 0.0)) < 1e-9);
        let int = tangent_contact_circle_circle_2d(
            Point2::new(0.0, 0.0),
            10.0,
            Point2::new(6.0, 0.0),
            4.0,
            1e-6,
        )
        .unwrap()
        .unwrap();
        assert!(int.distance(Point2::new(10.0, 0.0)) < 1e-9);
        assert!(tangent_contact_circle_circle_2d(
            Point2::new(0.0, 0.0),
            3.0,
            Point2::new(4.0, 0.0),
            3.0,
            1e-6,
        )
        .unwrap()
        .is_none());
    }

    /// (#28826) No point is nearer a face than the face's reach box: on a plate and a cylinder,
    /// from points inside, on and around them, the box's distance never exceeds the one the
    /// closest-point solve measures, and each box is the face's own, grown past its loose box.
    #[test]
    fn face_reach_box_is_never_further_than_the_face() {
        let mut k = Kernel::default();
        let id = BrepId::from_index(0);
        let plate = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, 0.0),
            10.0,
            10.0,
            1.0,
        )
        .unwrap();
        let rod = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, -1.0),
            2.0,
            3.0,
        )
        .unwrap();
        let probes = [
            Point3::new(0.0, 0.0, 0.5),
            Point3::new(3.0, 1.0, 1.0),
            Point3::new(-7.0, 2.0, 4.0),
            Point3::new(0.5, -9.0, -2.0),
            Point3::new(1.5, 1.5, -1.0),
        ];
        for (mut b, half) in [(plate, 5.0), (rod, 2.0)] {
            for f in get_faces(&b).unwrap() {
                let x = face_reach_box(&k, &b, f).unwrap();
                let loose = face_bounding_box(&k, &b, f, false).unwrap();
                assert!(
                    x.min().x < loose.min().x && x.max().z > loose.max().z,
                    "{x:?} {loose:?}"
                );
                assert!(x.min().x > -half - 0.1 && x.max().y < half + 0.1, "{x:?}");
                for p in probes {
                    let d =
                        closest_to_members(&mut k, &mut b, id, &[f], &[], Probe::Point(p)).unwrap();
                    let gap = x.min_distance(&Extent3d::from_point(p));
                    assert!(gap <= d.distance, "{f:?} {x:?} {p:?}: {d:?}");
                }
            }
        }
    }

    /// Three points off the plane x = 2 (normal given 3 long), the farthest 5 from it; off the box
    /// [0, 1]³, the farthest the corner point (4, 5, 1), 5 from (1, 1, 1); a point inside is 0.
    #[test]
    fn the_farthest_point_from_a_plane_or_a_box() {
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(7.0, 1.0, 1.0),
            Point3::new(3.0, 9.0, -9.0),
        ];
        let d = farthest_from_plane(&pts, Point3::new(2.0, 4.0, 4.0), Vec3::new(3.0, 0.0, 0.0))
            .unwrap();
        assert!((d - 5.0).abs() < 1e-15, "{d}");
        let lo = Point3::new(0.0, 0.0, 0.0);
        let hi = Point3::new(1.0, 1.0, 1.0);
        let off = [
            Point3::new(0.5, 0.5, 0.5),
            Point3::new(4.0, 5.0, 1.0),
            Point3::new(1.0, 2.0, 1.0),
        ];
        let d = farthest_from_box(&off, hi, lo).unwrap();
        assert!((d - 5.0).abs() < 1e-15, "{d}");
        assert_eq!(farthest_from_box(&off[..1], lo, hi).unwrap(), 0.0);
        assert_eq!(
            farthest_from_plane(&[], lo, Vec3::new(0.0, 0.0, 1.0)).unwrap(),
            0.0
        );
        assert!(farthest_from_plane(&pts, lo, Vec3::ZERO).is_err());
        assert!(farthest_from_box(&[Point3::new(f64::NAN, 0.0, 0.0)], lo, hi).is_err());
    }

    /// A distance that is itself a double is given though its square or the dot product with a
    /// long normal is not: 1e200 from the plane x = 0 with a normal 1e150 long, and 1e200 past
    /// the box [0, 1]³ along x (its gaps 1e200 - 1, which rounds to 1e200); a distance past the
    /// largest double is refused.
    #[test]
    fn a_far_distance_does_not_overflow() {
        let far = [Point3::new(1e200, 0.0, 0.0)];
        let lo = Point3::new(0.0, 0.0, 0.0);
        let d = farthest_from_plane(&far, lo, Vec3::new(1e150, 0.0, 0.0)).unwrap();
        // the unit normal within a rounding or two of (1, 0, 0)
        assert!((d / 1e200 - 1.0).abs() < 1e-15, "{d}");
        let hi = Point3::new(1.0, 1.0, 1.0);
        assert_eq!(farthest_from_box(&far, lo, hi).unwrap(), 1e200 - 1.0);
        let corner = [Point3::new(1e200, 1e200, 0.0)];
        let d = farthest_from_box(&corner, lo, hi).unwrap();
        assert!((d / 1e200 - std::f64::consts::SQRT_2).abs() < 1e-15, "{d}");
        // a normal 1e200 or 1e-200 long: its square passes the doubles, its direction does not
        let one = [Point3::new(1.0, 0.0, 0.0)];
        for n in [1e200, 1e-200] {
            let d = farthest_from_plane(&one, lo, Vec3::new(n, 0.0, 0.0)).unwrap();
            assert_eq!(d, 1.0, "normal {n} long");
        }
        // coordinates the largest double apart along x, 1 apart along the normal: 1
        let wide = [Point3::new(f64::MAX, 1.0, 0.0)];
        let d = farthest_from_plane(&wide, Point3::new(-f64::MAX, 0.0, 0.0), Vec3::Y).unwrap();
        assert_eq!(d, 1.0);
        let apart = [Point3::new(f64::MAX, 0.0, 0.0)];
        assert!(farthest_from_plane(&apart, Point3::new(-f64::MAX, 0.0, 0.0), Vec3::X).is_err());
        assert!(farthest_from_box(
            &apart,
            Point3::new(-f64::MAX, 0.0, 0.0),
            Point3::new(-f64::MAX, 1.0, 1.0)
        )
        .is_err());
    }

    /// Points on and just off the axis of a ball R14 with a ball hollow R10 and a Ø3 hole on -z: the
    /// distances of a ball, a cylinder and the circles z = -√(R² - 1.5²) the hole ends in, whose
    /// parts of the balls hold the feet but are cut away. All are as far from much of a face.
    #[test]
    fn distances_near_the_axis_of_a_holed_ball() {
        use crate::primitive::api_primitives::{create_cylinder, create_sphere};
        let mut k = Kernel::default();
        let mut b = create_sphere(&mut k, Point3::ZERO, 14.0).unwrap();
        let hollow = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let hole = create_cylinder(&mut k, Point3::new(0.0, 0.0, -20.0), 1.5, 15.0).unwrap();
        for cut in [hollow, hole] {
            b = crate::boolean::api_brep::boolean_difference(&mut k, b, cut).unwrap();
        }
        let faces = get_faces(&b).unwrap();
        let rim = |r: f64, z: f64| {
            let end = -(r * r - 2.25_f64).sqrt();
            (2.25 + (z - end) * (z - end)).sqrt()
        };
        let e = 2e-5;
        let at = [
            ([0.0, 0.0, 0.0], 10.0),
            ([1e-6, 0.0, 0.0], 10.0 - 1e-6),
            ([3.0, 0.0, 0.0], 7.0),
            ([0.0, e, -5.0], rim(10.0, -5.0)),
            ([e, 0.0, -9.0], rim(10.0, -9.0)),
            ([e, 0.0, -11.0], 1.5 - e),
            ([0.0, -e, -13.0], 1.5 - e),
            ([0.0, 0.0, -15.0], rim(14.0, -15.0)),
        ];
        let points: Vec<Point3> = at.iter().map(|(p, _)| Point3::from_array(*p)).collect();
        let mut near = NearFaces::new(&mut k, &mut b, BrepId::from_index(0), &faces).unwrap();
        for slack in [1e-7, 2e-5] {
            // (twice: the second time from what the first left)
            for _ in 0..2 {
                let found = near.distances(&mut k, &mut b, &points, slack).unwrap();
                for (found, (p, want)) in found.iter().zip(at) {
                    let found = found.unwrap();
                    assert!(
                        (found.distance - want).abs() < 3e-5,
                        "{p:?}: {found:?}, {want}"
                    );
                    assert_ne!(found.material, Some(true), "{p:?}");
                }
            }
        }
    }
}
