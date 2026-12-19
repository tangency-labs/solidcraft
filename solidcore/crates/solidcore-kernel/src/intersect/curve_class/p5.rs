//! Curve classification, part 5: intersection insertion, geometry extraction and merging.
//!
//! Upstream: `source/SMLib/src/SmCurveClass.cpp`, `source/SMLib/inc/SmCurveClass.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`insert_solutions`], [`insert_solutions_mut`] | `sm_InsertSolutions` (static) |
//! | [`CurveClassification::extract_geometry`], [`CurveClassification::extract_geometry_mut`] | `SmCurveClassification::ExtractGeometry` |
//! | [`CurveClassification::fixup_classification`] | `SmCurveClassification::FixupClassification` |
//! | [`CurveClassification::insert_topology_intersections`] | `SmCurveClassification::InsertTopologyIntersections` |
//! | [`CurveClassification::intersect_vertices`], [`CurveClassification::intersect_vertices_mut`] | `SmCurveClassification::IntersectVertices` |
//! | [`CurveClassification::merge_classifications`] | `SmCurveClassification::MergeClassifications` |
//! | [`CurveClassification::merge_intervals`] | `SmCurveClassification::MergeIntervals` |
//! | [`ClassGeometryMut`] | the non-const objects behind `m_cpCurve`, `SmVertex*`, `SmEdgeuse*` |
//!
//! Deviations: output lists become owned results; the crate-private merge variant
//! retains completed intervals' partial output in its error for ignored-status
//! callers. Handles and geometry use the part-1 model. Optional [`ClassGeometry`]
//! callbacks resolve vertex points, topology tolerances and vertex/face gaps; opaque
//! handles still defer.
//! Fillet vertex contacts also satisfy the body's
//! vertex/face incidence tolerance: the blend curve's approximation allowance must
//! not capture a separate vertex outside that resolution (#1999).
//!
//! **In-place edits.** Upstream edits objects it reaches through const pointers: the
//! edge branch of `sm_InsertSolutions` raises a vertex tolerance to the edge's
//! (`SmVertex::SetTolerance`, when `GetOKToSetTolerance`), and the surf/surf/surf block
//! of `IntersectVertices` (SmCurveClass.cpp:14826-15095) makes the classification
//! curve pass through a vertex (`sm_SetXSectCurveThroughPoint`), marks it not current
//! and deletes the UV trim curves of the vertex's edges and their Boolean mates. The
//! `_mut` entry points do these edits through a [`ClassGeometryMut`]. The read-only
//! entry points run the same code over a plain [`ClassGeometry`] and defer
//! (`SmBrep mutable owning context`, unit `topology.brep_p1`) where an edit is due:
//! before raising the tolerance and before `sm_SetXSectCurveThroughPoint` is called on
//! the classification curve.
//!
//! `IntersectVertices` clears the face surface's owner while it runs (no trimmed
//! surface cache): its projections onto that surface use an owner-free copy. The
//! surf/surf/surf block evaluates both classification surfaces out of bounds (copies,
//! as part 1), on the surface itself without its owner when it is that face surface.
//! Parts 2, 6 and 7 are wired. The edge branch of `insert_solutions` resolves the edge
//! through [`ClassGeometry::topology_entity`] (an adapter without it keeps the
//! `SmEdge::GetCurve` deferral): the edge-end vertex snap, then
//! `sm_RefineCCIToSurfaces` through its no-work gate (its large-gap tail defers, part
//! 2), then the edge classification. The fixup
//! restart loop is bounded by three times the initial interval count plus one: fixes remove an interval or
//! snap an edge classification to a vertex. Undefined
//! native null dereferences and unequal paired classification lengths return errors.
//! Debug drawing/assertions are omitted. Ignored ordinary Trim failures stay ignored;
//! failed Copy returns an error rather than dereferencing a null native result.
//! `insert_topology_intersections` rejects `object_index > 1`, which upstream accepts.
//! With tangency ignored, `sm_InsertSolutions` drops a run shorter than a twentieth of
//! the classified interval as a tangent touch; a run that reaches an end of the
//! classified interval or of the edge at each of its ends is inserted instead: the curve
//! runs along the edge there ([`run_reaches_ends`]; SolidCraft #17345's lobes).
//! `p5_closed` errors on an unresolved curve, where upstream returns FALSE.
//! The differential runner's face zone tolerance of zero is not compared against C++.

use super::p1::{
    missing_defect, out_of_bounds, set_xsect_curve_through_point, EDGE_NO_VERTEX, EVAL_1ST,
};
use super::p2::{refine_cci_to_surfaces_in, refine_cci_to_surfaces_mut, RefineCci};
use super::p6::{
    FilletPeer, Imprint, MergeIntervalBrep, Mutable as MutableImprint, ReadOnly as ReadOnlyImprint,
};
use super::{
    make_consistent_classifications, src_zone_tol_3d_of, CurveClassification, CurveInterval,
};
use crate::curve::contact::NativeSupport;
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::intersect::IntersectFailure;
use crate::error::{ignore_status, ignored, Result, SolidError};
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{
    ObjectKind, Solution, SolutionArray, SolutionObject, SolutionType,
};
use crate::geom::tol::{
    map_to_1d_on_curve, xsect_tol3d, xsect_tol_3d_from_zones, ScaledZero, ANG_TOL_DEG, USE_DEFAULT,
};
use crate::intersect::point_class::{
    object_zone_tol_3d, periodic_trim_witness, ClassGeometry, ClassObject, ClassObjectKind,
    PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{max3, Point2, Point3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::math::NOW;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::Brep;
use crate::EntityRef;

/// Mutable access to what classification handles name, for the edits upstream makes
/// through them (see the module docs): the classification curve, and the B-reps of
/// vertices and edge uses.
pub trait ClassGeometryMut<O>: ClassGeometry<O> {
    /// The curve of a [`ClassObjectKind::Curve`] handle, mutably; `None` for a handle
    /// the adapter cannot resolve (an invalid-input error for the caller).
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve>;
    /// The B-rep and entity behind a topology handle, mutably (as
    /// [`ClassGeometry::topology_entity`]); `None` for a handle the adapter cannot
    /// resolve (an invalid-input error for the caller).
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)>;
    /// `sm_SetDoFilletingGeometry` replaces an edge's curve at its native setter
    /// position. The default preserves the older direct arena assignment;
    /// retained adapters override it to perform `SetCurve` invalidation and notify.
    ///
    /// # Errors
    /// Missing mutable edge context or the retained setter's original error.
    fn set_filleting_edge_curve(&mut self, edge: O, curve: Curve) -> Result<()> {
        match self.topology_entity_mut(edge) {
            Some((b, EntityRef::Edge(e))) => {
                b.edge_mut(e)?.curve = Some(curve);
                Ok(())
            }
            // UNPORTED(topology.edge): SmEdge::SetCurve
            // Proof (unreachable): the library ClassGeometry impls resolve the edge handle
            // (topology_entity/_mut); 0 hits in the green difftest sweep.
            _ => Err(SolidError::unported("SmEdge::SetCurve", "topology.edge")),
        }
    }
    /// [`ClassGeometryMut::topology_entity_mut`] for a query (a classification or a
    /// point solve on a face) that only makes caches and UV trim curves on the B-rep,
    /// as upstream's queries of a face make them without editing it. An adapter that
    /// keeps caches of the B-rep's faces keeps them over such a lend.
    fn topology_entity_for_query(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        self.topology_entity_mut(o)
    }
}

/// The edits of part 5 over either kind of adapter.
trait Access<O: ClassObject> {
    type Geometry: ClassGeometry<O>;
    fn geometry(&self) -> &Self::Geometry;
    /// `pVtx->SetTolerance(tol)` (upstream defaults: only if larger).
    fn set_vertex_tolerance(&mut self, vertex: O, tol: f64) -> Result<()>;
    /// The classification curve `m_cpCurve`, for an in-place edit.
    fn curve_mut(&mut self, curve: O) -> Result<&mut Curve>;
    /// `pEdgeuse->SetUVTrimCurve(NULL, 0.0, TRUE)`.
    fn delete_uv_trim_curve(&mut self, edgeuse: O) -> Result<()>;
    /// `sm_RefineCCIToSurfaces(pCurveClassification, rSol, pEdge, ..)` with a fresh
    /// recursion counter and an undefined `vSSSPoint`: the read-only adapter defers its
    /// large-gap edits, the mutable one makes them.
    fn refine_cci_to_surfaces(
        &mut self,
        k: &Kernel,
        classification: &mut CurveClassification<O>,
        solution: &mut Solution<O>,
        edge: O,
    ) -> Result<RefineCci>;
}

/// A read-only adapter: every edit defers.
struct ReadOnly<'g, G>(&'g G);

impl<O: ClassObject, G: ClassGeometry<O>> Access<O> for ReadOnly<'_, G> {
    type Geometry = G;
    fn geometry(&self) -> &G {
        self.0
    }
    fn set_vertex_tolerance(&mut self, _vertex: O, _tol: f64) -> Result<()> {
        // DISPATCH GAP: SmBrep mutable owning context (read-only adapter without a Brep)
        Err(SolidError::unported(
            "SmBrep mutable owning context (SmVertex::SetTolerance)",
            "topology.brep_p1",
        ))
    }
    fn curve_mut(&mut self, _curve: O) -> Result<&mut Curve> {
        // DISPATCH GAP: SmBrep mutable owning context (read-only adapter without a Brep)
        Err(SolidError::unported(
            "SmBrep mutable owning context (sm_SetXSectCurveThroughPoint)",
            "topology.brep_p1",
        ))
    }
    fn delete_uv_trim_curve(&mut self, _edgeuse: O) -> Result<()> {
        // DISPATCH GAP: SmBrep mutable owning context (read-only adapter without a Brep)
        Err(SolidError::unported(
            "SmBrep mutable owning context (SmEdgeuse::SetUVTrimCurve)",
            "topology.brep_p1",
        ))
    }
    fn refine_cci_to_surfaces(
        &mut self,
        k: &Kernel,
        classification: &mut CurveClassification<O>,
        solution: &mut Solution<O>,
        edge: O,
    ) -> Result<RefineCci> {
        refine_cci_to_surfaces_in(k, self.0, classification, solution, edge, Point3::UNDEF, 0)
    }
}

/// A mutable adapter: the edits are made.
struct Mutable<'g, G>(&'g mut G);

impl<O: ClassObject, G: ClassGeometryMut<O>> Access<O> for Mutable<'_, G> {
    type Geometry = G;
    fn geometry(&self) -> &G {
        self.0
    }
    fn set_vertex_tolerance(&mut self, vertex: O, tol: f64) -> Result<()> {
        match self.0.topology_entity_mut(vertex) {
            Some((b, EntityRef::Vertex(v))) => {
                crate::topology::vertex::set_tolerance(b, v, tol, true, true)
            }
            _ => Err(SolidError::invalid_input(OP, "unresolved mutable vertex")),
        }
    }
    fn curve_mut(&mut self, curve: O) -> Result<&mut Curve> {
        self.0
            .curve_mut(curve)
            .ok_or(SolidError::invalid_input(OP, "unresolved mutable curve"))
    }
    fn delete_uv_trim_curve(&mut self, edgeuse: O) -> Result<()> {
        match self.0.topology_entity_mut(edgeuse) {
            Some((b, EntityRef::Edgeuse(eu))) => {
                crate::topology::edgeuse::p1::delete_uv_trim_curve(b, eu)
            }
            _ => Err(SolidError::invalid_input(OP, "unresolved mutable edge use")),
        }
    }
    fn refine_cci_to_surfaces(
        &mut self,
        k: &Kernel,
        classification: &mut CurveClassification<O>,
        solution: &mut Solution<O>,
        edge: O,
    ) -> Result<RefineCci> {
        refine_cci_to_surfaces_mut(k, self.0, classification, solution, edge, Point3::UNDEF, 0)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct NoObject;
impl SolutionObject for NoObject {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
}

#[derive(Clone, Copy)]
enum PairLink {
    Metadata,
    Linked,
}

const OP: &str = "intersect::curve_class::p5";

/// `sLooseCrvDropSize`: vertex drops onto an intersection curve within
/// `[LOOSE_CRV_DROP_SIZE, XSectTol3d]` are checked for surf/surf/surf refinement.
const LOOSE_CRV_DROP_SIZE: f64 = 1.0e-7;
/// `sLooseSrfDropSize`: a vertex dropping to both intersection surfaces within this
/// distance is interpolated by the intersection curve.
const LOOSE_SRF_DROP_SIZE: f64 = 1.0e-8;

/// One surface projection of the surf/surf/surf block of `IntersectVertices`: with a UV
/// curve, a local solve from its point at `param` (kept in `t_point`, which a failed
/// evaluation leaves as it was); else a global solve with point testing off. Writes
/// upstream's `bFoundAnswer` / `sSol` locals; `false` when the global solve found
/// nothing (upstream `continue`s with them unchanged). Solver statuses are ignored.
#[allow(clippy::too_many_arguments)] // upstream's locals
fn project_vertex_point<O>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    any_uv_curve: Option<O>,
    surface: &Surface,
    vertex_point: Point3,
    param: f64,
    t_point: &mut Point3,
    found: &mut bool,
    solution: &mut Solution<NoObject>,
) -> Result<bool> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    if let Some(uv_curve) = any_uv_curve {
        // let good UVguess = UVTrimCurve(nearest param to vertex value)
        let uv_curve = geometry
            .curve(uv_curve)
            .ok_or(SolidError::invalid_input(OP, "unresolved UV curve"))?;
        if let Some(p) = ignored(uv_curve.evaluate_point(k, param))? {
            *t_point = p;
        }
        match ignored(surface.local_point_solve::<NoObject>(
            k,
            &domain,
            SolverOperation::Minimize,
            vertex_point,
            Point2::new(t_point.x, t_point.y),
        ))? {
            Some(r) => {
                *found = r.found;
                *solution = r.solution;
            }
            // (a failed solve reports no answer)
            None => *found = false,
        }
        return Ok(true);
    }
    // no good UVguess - a global point solve ignoring trim curve boundaries
    let mut solutions = SolutionArray::new();
    ignore_status(surface.global_point_solve_point_test_off_into::<NoObject>(
        k,
        None,
        &domain,
        SolverOperation::Minimize,
        vertex_point,
        0.01,
        None,
        SolutionRequested::Single,
        &mut solutions,
    ))?;
    let Some(first) = solutions.as_slice().first().copied() else {
        return Ok(false);
    };
    *solution = first;
    *found = true;
    Ok(true)
}

/// Geometry of common classified intervals and isolated boundary points.
#[derive(Debug, Default, Clone)]
pub struct ExtractedGeometry {
    /// Copies of the classification curve trimmed to common intervals.
    pub curves_3d: Vec<Curve>,
    /// Trimmed copies of this classification's first UV curve, when requested.
    pub uv_curves1: Vec<Curve>,
    /// Trimmed copies of the other classification's first UV curve, when requested.
    pub uv_curves2: Vec<Curve>,
    /// Isolated classified points, when requested.
    pub points_3d: Vec<Point3>,
}

/// Requested optional outputs of `ExtractGeometry` (upstream defaults: all false).
#[derive(Debug, Default, Clone, Copy)]
pub struct ExtractOptions {
    /// Request the first UV curves.
    pub uv_curves1: bool,
    /// Request the second UV curves.
    pub uv_curves2: bool,
    /// Request isolated points.
    pub points_3d: bool,
}

/// Topology created by a merge. Collection order is native insertion order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedTopology<O> {
    /// Newly created faces.
    pub faces: Vec<O>,
    /// Split edges (including reused edges).
    pub edges: Vec<O>,
    /// Newly created vertices.
    pub vertices: Vec<O>,
}

impl<O> Default for MergedTopology<O> {
    fn default() -> Self {
        Self {
            faces: Vec::new(),
            edges: Vec::new(),
            vertices: Vec::new(),
        }
    }
}

/// A failed `MergeIntervals` pass, including lists from completed intervals.
#[derive(Debug)]
pub(crate) struct PartialMergeError<O> {
    /// The first failed interval's status.
    pub(crate) error: SolidError,
    /// Output appended before that failure (native `SER` skips the failing interval).
    pub(crate) merged: Box<MergedTopology<O>>,
}

/// A point class inside an object of the classification (an edge, a face or a region).
pub(super) fn contained_mid(c: PointClassType) -> bool {
    matches!(
        c,
        PointClassType::Edge | PointClassType::Face | PointClassType::Region
    )
}

fn contained_point(c: PointClassType) -> bool {
    contained_mid(c) || c == PointClassType::Vertex
}

fn copy_uv_bspline(curve: &Curve) -> Result<Curve> {
    // Native constructs SmBSplineCurve from the UV curve's B-spline base, slicing
    // analytic subclasses. A non-B-spline UV curve makes that native cast undefined.
    let base = match curve.kind() {
        CurveKind::BSpline(c) => c.clone(),
        CurveKind::Line(c) => c.base_with_nurb()?.into_owned(),
        CurveKind::Ellipse(c) => c.base().clone(),
        CurveKind::Hyperbola(c) => c.base().clone(),
        CurveKind::Parabola(c) => c.base().clone(),
        _ => {
            return Err(SolidError::invalid_input(
                OP,
                "UV curve has no B-spline base",
            ))
        }
    };
    Ok(Curve::from(base))
}

fn append_unique<O: PartialEq>(dst: &mut Vec<O>, src: impl IntoIterator<Item = O>) {
    for value in src {
        if !dst.contains(&value) {
            dst.push(value);
        }
    }
}

/// Not upstream (with `Kernel::memoize_curve_caches`): an axis aligned box holding every
/// point the vertex drop of [`CurveClassification::intersect_vertices_in`] can find on
/// `curve` over `interval`, so that a vertex farther from it than the drop's tolerance
/// has no solution there and can be passed over. `None` (no vertex is passed over)
/// where that cannot be given:
///
/// - The drop finds only points within its tolerance of the vertex: every path of
///   `Curve::global_point_solve_cached` with the target distance 0 (the line and circle
///   drops drop a solution farther than the target distance plus the tolerance, the
///   global solver culls one farther than the best answer, 0, plus the tolerance, and
///   the analytic polish only takes a nearer point).
/// - The points are the curve's own or its analytic replacement's. A line is its segment
///   over `interval`. A conic and a B-spline the replacement cannot be made from
///   (`create_analytic_curve`: only a degree 1 curve of two control points, whose
///   replacement meets it within the scaled zero the margin of the caller covers, or a
///   rational quadratic) are evaluated on their B-spline form, which lies in the convex
///   hull of its control points (positive weights): the box is that of the control points
///   themselves, not [`Curve::calculate_bounding_box`], which gives a Bezier span it takes
///   for a line (sampled, for a rational one or uneven control points) the box of its ends
///   only, and a span whose middle control points lie past its ends reaches farther. A
///   rational quadratic, whose circle is checked at samples only, and every other kind
///   give `None`.
/// - `interval` lies in the natural interval, so nothing is evaluated past its ends.
fn drop_reach_box(k: &Kernel, curve: &Curve, interval: &Extent1d) -> Option<Extent3d> {
    let spline = match curve.kind() {
        CurveKind::BSpline(c) => {
            if c.degree().ok()? == 2 && c.is_rational().ok()? {
                return None;
            }
            Some(c)
        }
        CurveKind::Ellipse(c) => Some(c.base()),
        CurveKind::Hyperbola(c) => Some(c.base()),
        CurveKind::Parabola(c) => Some(c.base()),
        CurveKind::Line(_) => None,
        _ => return None,
    };
    let natural = curve.natural_interval();
    if !(interval.min() >= natural.min() && interval.max() <= natural.max()) {
        return None;
    }
    let b = if let Some(c) = spline {
        let cpts = c.nurb.as_ref()?.cpts();
        if cpts.is_empty() || !cpts.iter().all(|p| p.w == NOW || p.w > 0.0) {
            return None;
        }
        let mut b = Extent3d::new();
        for p in cpts {
            b.add_point(p.to_euclid());
        }
        b
    } else {
        let req = BoundingBoxRequest {
            normal: true,
            pseudo: false,
            polar: false,
        };
        curve
            .calculate_bounding_box(k, interval, req, true)
            .ok()?
            .normal?
    };
    let (lo, hi) = (b.min(), b.max());
    let finite = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z]
        .iter()
        .all(|v| v.is_finite());
    (finite && lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z).then_some(b)
}

/// Native `sBigGapXSectTol3d`: a face gap overrides the default constructor only
/// when both large-gap processing and a face are present.
fn vertex_big_gap_tolerance<O: Copy>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    vertex: O,
    surface: &Surface,
    face: Option<O>,
    has_big_gaps: bool,
    tolerance: f64,
) -> Result<f64> {
    if !has_big_gaps {
        return Ok(tolerance);
    }
    let has_face = face.is_some()
        || surface
            .owner()
            .is_some_and(|owner| owner.type_code == crate::geom::assert_array::labels::FACE_TYPE);
    if !has_face {
        return Ok(xsect_tol3d(k, USE_DEFAULT));
    }
    let gap = geometry
        .vertex_face_gap(vertex, surface, face)
        .ok_or_else(|| {
            SolidError::invalid_input(OP, "unresolved classification vertex/face gap")
        })?;
    Ok(if gap > tolerance { gap } else { tolerance })
}

/// Not upstream: whether `vertex` is a pole of `face`, the face around it on every side
/// ([`crate::topology::vertex::inside_face`]); `false` where the adapter resolves either
/// to no topology or the two lie in different B-reps.
pub(super) fn pole_of_face<O: ClassObject>(
    geometry: &impl ClassGeometry<O>,
    vertex: O,
    face: Option<O>,
) -> Result<bool> {
    let Some(face) = face else {
        return Ok(false);
    };
    match (
        geometry.topology_entity(vertex),
        geometry.topology_entity(face),
    ) {
        (Some((b, EntityRef::Vertex(v))), Some((fb, EntityRef::Face(f))))
            if std::ptr::eq(b, fb) =>
        {
            crate::topology::vertex::inside_face(b, v, f)
        }
        _ => Ok(false),
    }
}

impl<O: ClassObject> CurveClassification<O> {
    fn p5_closed(&self, k: &Kernel, geometry: &impl ClassGeometry<O>) -> Result<bool> {
        let Some(handle) = self.curve() else {
            return Ok(false);
        };
        let curve = geometry
            .curve(handle)
            .ok_or(SolidError::invalid_input(OP, "unresolved curve"))?;
        let zone = src_zone_tol_3d_of(k, Some(self));
        curve.is_closed(
            k,
            &curve.natural_interval(),
            xsect_tol_3d_from_zones(k, zone, zone),
        )
    }

    // Thin wrappers over the part-2/6/7 members.
    fn p5_point_class_by_index(
        classification: &Self,
        index: usize,
    ) -> Result<(&PointClassification<O>, f64)> {
        classification.point_class_by_index(index)
    }

    fn p5_classify_crv_loc_by_index(
        k: &Kernel,
        classification: &Self,
        geometry: &impl ClassGeometry<O>,
        index: usize,
    ) -> Result<(Point3, f64)> {
        classification.classify_crv_loc_by_index(k, geometry, index)
    }

    fn p5_merge_interval(
        classification: &mut Self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        index: usize,
        vertices_only: bool,
    ) -> Result<MergedTopology<O>> {
        let merged = classification.merge_interval(k, geometry, index, vertices_only)?;
        Ok(MergedTopology {
            faces: merged.new_faces,
            edges: merged.new_edges,
            vertices: merged.new_vertices,
        })
    }

    fn p5_merge_interval_in(
        classification: &mut Self,
        a: &mut impl Imprint<O>,
        index: usize,
        vertices_only: bool,
        peer: FilletPeer<'_, O>,
    ) -> Result<MergedTopology<O>> {
        let merged = classification.merge_interval_using_peer(a, index, vertices_only, peer)?;
        Ok(MergedTopology {
            faces: merged.new_faces,
            edges: merged.new_edges,
            vertices: merged.new_vertices,
        })
    }

    /// Extracts common geometry after homogenizing and cleaning both classifications.
    ///
    /// # Errors
    /// Unresolvable handles or unfinished topology merging defer; invalid geometry fails.
    pub fn extract_geometry(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        other: &mut Self,
        options: ExtractOptions,
    ) -> Result<ExtractedGeometry> {
        self.homogenize(k, geometry, other)?;
        self.extract_homogenized(k, geometry, other, options)
    }

    /// [`CurveClassification::extract_geometry`] over topology the homogenization's
    /// point drops may change ([`CurveClassification::homogenize_mut`]): a drop onto a
    /// face makes and keeps the face's trimmed surface cache on its B-rep, as upstream.
    ///
    /// # Errors
    /// Those of [`CurveClassification::extract_geometry`].
    pub fn extract_geometry_mut(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        other: &mut Self,
        options: ExtractOptions,
    ) -> Result<ExtractedGeometry> {
        self.homogenize_mut(k, geometry, other)?;
        self.extract_homogenized(k, &*geometry, other, options)
    }

    /// `ExtractGeometry` after its `Homogenize`.
    fn extract_homogenized(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        other: &mut Self,
        options: ExtractOptions,
    ) -> Result<ExtractedGeometry> {
        let mut out = ExtractedGeometry::default();
        self.cleanup_and_validate(k, geometry, other)?;
        if self.size() != other.size() {
            return Err(counts_differ(self, other));
        }
        let mut found = Vec::new();
        for i in 0..self.size() {
            let this = self.at(i)?;
            let common = contained_mid(this.mid.point_class())
                && contained_mid(other.at(i)?.mid.point_class());
            if common {
                let mut curve = self.curve_geometry(geometry)?.copy(k)?;
                let mut interval = this.interval;
                ignore_status(curve.trim(k, &mut interval, TrimMode::default()))?;
                out.curves_3d.push(curve);
                for (requested, handle, curves) in [
                    (options.uv_curves1, self.uv_curve1(), &mut out.uv_curves1),
                    (options.uv_curves2, other.uv_curve1(), &mut out.uv_curves2),
                ] {
                    if requested {
                        if let Some(handle) = handle {
                            let mut uv =
                                copy_uv_bspline(geometry.curve(handle).ok_or(
                                    SolidError::invalid_input(OP, "unresolved UV curve"),
                                )?)?;
                            ignore_status(uv.trim(k, &mut interval, TrimMode::default()))?;
                            curves.push(uv);
                        }
                    }
                }
            }
            found.push(common);
        }
        let mut found_last = self.p5_closed(k, geometry)? && found.last().copied().unwrap_or(false);
        // one flag for each interval: the loop above pushed one per index
        for (j, &found_current) in found.iter().enumerate() {
            let (this, _) = Self::p5_point_class_by_index(self, j)?;
            let (that, _) = Self::p5_point_class_by_index(other, j)?;
            if contained_point(this.point_class())
                && contained_point(that.point_class())
                && !found_current
                && !found_last
            {
                // Upstream computes a tolerance-weighted point, then overwrites it with
                // GetClassifyCrvLoc(j). Retain the fallible lookups before that overwrite.
                let p1 = Self::p5_classify_crv_loc_by_index(k, self, geometry, j)?.0;
                let p2 = Self::p5_classify_crv_loc_by_index(k, other, geometry, j)?.0;
                if (p2 - p1).length() > EFF_ZERO {
                    object_zone_tol_3d(k, geometry, this.object())?;
                    object_zone_tol_3d(k, geometry, that.object())?;
                }
                let point = Self::p5_classify_crv_loc_by_index(k, self, geometry, j)?.0;
                if options.points_3d {
                    out.points_3d.push(point);
                }
            }
            found_last = found_current;
        }
        Ok(out)
    }

    /// Repairs classified interval endpoints, restarting after each interval removal.
    ///
    /// # Errors
    /// Evaluation errors, unresolved topology, or a repair loop that makes no progress.
    pub fn fixup_classification(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
    ) -> Result<()> {
        let allowed = self.size().saturating_mul(3).saturating_add(1);
        let mut restarts = allowed;
        'restart: loop {
            for i in 0..self.size() {
                if self.at(i)?.mid.point_class() == PointClassType::Unknown {
                    continue;
                }
                let curve = self.curve_geometry(geometry)?;
                let interval = self.at(i)?.interval;
                let start = curve.evaluate_point(k, interval.min())?;
                let end = curve.evaluate_point(k, interval.max())?;
                if self.fix_end_point_class(k, geometry, i, start)?
                    || self.fix_end_point_class(k, geometry, i + 1, end)?
                {
                    restarts = restarts.checked_sub(1).ok_or_else(|| {
                        SolidError::intersect(
                            OP,
                            IntersectFailure::RepairDidNotSettle { restarts: allowed },
                        )
                    })?;
                    continue 'restart;
                }
            }
            break;
        }
        make_consistent_classifications(k, geometry, self)
    }

    /// Inserts topology solutions in four passes: nonface ranges, vertices, other
    /// points, then face ranges longer than one twentieth of the classified interval.
    ///
    /// # Errors
    /// Invalid object index, null point-solution objects, insertion errors or deferrals.
    pub fn insert_topology_intersections(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        solutions: &[Solution<O>],
        object_index: usize,
    ) -> Result<()> {
        if object_index > 1 {
            return Err(SolidError::invalid_input(OP, "object index must be 0 or 1"));
        }
        let other_index = usize::from(object_index == 0);
        let zone = src_zone_tol_3d_of(k, Some(self));
        for pass in 0..4 {
            for sol in solutions {
                let object = sol.objects.get(other_index).copied().flatten();
                let face = object.is_some_and(|o| o.class_kind() == ClassObjectKind::Face);
                if (pass == 0 || pass == 3)
                    && sol.solution_type == SolutionType::RangeOfValues
                    && ((pass == 0 && !face)
                        || (pass == 3
                            && face
                            && (sol.end.param(object_index)? - sol.start.param(object_index)?)
                                .abs()
                                > self.interval().length() / 20.0))
                {
                    let object =
                        object.ok_or(SolidError::invalid_input(OP, "null solution object"))?;
                    let (start, end) =
                        if sol.start.param(object_index)? <= sol.end.param(object_index)? {
                            (&sol.start, &sol.end)
                        } else {
                            (&sol.end, &sol.start)
                        };
                    let mut ivl = CurveInterval::with_interval(
                        k,
                        &Extent1d::from_min_max(
                            start.param(object_index)?,
                            end.param(object_index)?,
                        ),
                        Some(self),
                    );
                    ivl.start.load_from_intersection(
                        zone,
                        object,
                        start,
                        other_index,
                        start.param(object_index)?,
                    )?;
                    ivl.mid
                        .load_from_intersection(zone, object, start, other_index, BIG_DOUBLE)?;
                    ivl.end.load_from_intersection(
                        zone,
                        object,
                        end,
                        other_index,
                        end.param(object_index)?,
                    )?;
                    self.insert_curve_interval(k, geometry, &ivl)?;
                } else if (pass == 1 || pass == 2) && sol.solution_type == SolutionType::SingleValue
                {
                    let object = object
                        .ok_or(SolidError::invalid_input(OP, "null point-solution object"))?;
                    let vertex = object.class_kind() == ClassObjectKind::Vertex;
                    if (pass == 1 && vertex) || (pass == 2 && !vertex) {
                        let mut pc = PointClassification::new(zone);
                        pc.load_from_intersection(
                            zone,
                            object,
                            &sol.start,
                            other_index,
                            sol.start.param(object_index)?,
                        )?;
                        self.insert_point_class(
                            k,
                            geometry,
                            &pc,
                            sol.start.param(object_index)?,
                            BIG_DOUBLE,
                            false,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Intersects the curve with vertices (defaults: no large gaps, UV space allowed),
    /// over a read-only adapter: where the surf/surf/surf block would edit the
    /// classification curve, this defers ([`CurveClassification::intersect_vertices_mut`]
    /// makes the edits).
    ///
    /// # Errors
    /// Missing vertex points or vertex/face gaps are invalid input. Unported surface
    /// dependencies and the curve edit defer.
    pub fn intersect_vertices(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        vertices: &[O],
        surface: &Surface,
        has_big_gaps: bool,
        uv_space_okay: bool,
    ) -> Result<()> {
        self.intersect_vertices_in(
            k,
            &mut ReadOnly(geometry),
            vertices,
            surface,
            has_big_gaps,
            uv_space_okay,
            true,
        )
    }

    /// `IntersectVertices` with the edits of its surf/surf/surf block: the
    /// classification curve is made to pass through a vertex on both classification
    /// surfaces, and the UV trim curves of the edge uses of that vertex's edges (and of
    /// their Boolean mates) are deleted.
    ///
    /// # Errors
    /// As [`CurveClassification::intersect_vertices`], without the deferral of the
    /// edit; handles the adapter cannot resolve mutably are invalid input.
    pub fn intersect_vertices_mut(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ClassGeometryMut<O>,
        vertices: &[O],
        surface: &Surface,
        has_big_gaps: bool,
        uv_space_okay: bool,
    ) -> Result<()> {
        self.intersect_vertices_in(
            k,
            &mut Mutable(geometry),
            vertices,
            surface,
            has_big_gaps,
            uv_space_okay,
            true,
        )
    }

    /// The body of [`CurveClassification::intersect_vertices`]. With `keep_curve_cache`
    /// off every vertex drop builds its own curve cache (the reference the kept cache
    /// must reproduce).
    fn intersect_vertices_in(
        &mut self,
        k: &Kernel,
        access: &mut impl Access<O>,
        vertices: &[O],
        surface: &Surface,
        has_big_gaps: bool,
        uv_space_okay: bool,
        keep_curve_cache: bool,
    ) -> Result<()> {
        // work in 3d when asked
        let mut wrapped = {
            let original_curve = self.curve_geometry(access.geometry())?;
            if !uv_space_okay && original_curve.dim() == 2 {
                Some(Curve::from(CrvOnSurf::new(
                    k,
                    original_curve.clone_for_evaluation()?,
                    surface.clone_for_evaluation()?,
                    Some(surface.natural_uv_domain_with_nurb(k)?),
                    0,
                )?))
            } else {
                None
            }
        };
        let source_zone = src_zone_tol_3d_of(k, Some(self));
        // temporarily clear surface->Owner pointer to prevent building trimSrfCache for
        // crSurface (after the face is taken from it): an owner-free copy
        let detached = surface.clone();
        // the classification curve's cache, kept across the vertex drops as upstream keeps
        // it on the curve; dropped when the surf/surf/surf block may edit the curve
        let mut curve_cache = None;
        // (not upstream) the box the drops below can reach ([`drop_reach_box`]), taken
        // again after the surf/surf/surf block may edit the curve; `None` until taken
        let mut reach: Option<Option<Extent3d>> = None;
        for &vertex in vertices {
            // Not upstream: the vertex the caller names is dropped within its own source
            // zone (`CurveClassification::vertex_zone`), every other within the curve's.
            // That zone decides the contact alone: an accepted point keeps the curve's
            // zone, which the vertex merge must cover.
            let contact_zone = vertex_contact_zone(self, vertex, source_zone);
            let geometry = access.geometry();
            let vertex_zone = object_zone_tol_3d(k, geometry, Some(vertex))?;
            // Not upstream: a vertex the face surrounds on every side (a pole) bounds no
            // material, so its tolerance adds nothing; the curve meets it only within its
            // own reach (docs/booleans.md, "Seams and poles")
            let summed = xsect_tol_3d_from_zones(k, contact_zone, vertex_zone);
            // whether a contact is held to the curve's region: at a pole, for every curve
            // but the face's own seam curve (checked as upstream does)
            let mut regional = false;
            // (#18705) on a face known to have no seam no vertex is a pole
            let pole = if self.face_known_seam_free() {
                false
            } else {
                k.work_counters.add_seam_test();
                pole_of_face(geometry, vertex, self.face())?
            };
            let point = geometry
                .classification_vertex_point(vertex)
                .ok_or_else(|| {
                    SolidError::invalid_input(OP, "unresolved classification vertex point")
                })?;
            let tolerance = if pole {
                let working = match &wrapped {
                    Some(lifted) => lifted,
                    None => self.curve_geometry(geometry)?,
                };
                let curve_reach = self.source_reach_in(k, geometry, working)?;
                self.set_source_reach(curve_reach);
                let reach = self.source_reach_at_point(k, geometry, working, point)?;
                regional = reach.has_region();
                reach.contact_tolerance(xsect_tol3d(k, contact_zone), summed)
            } else {
                summed
            };
            // The curve may carry a larger approximation allowance than its body.
            // Using that allowance alone captures a nearby corner and splits the
            // blend arc there, even though the retained vertex cannot satisfy the
            // resulting vertex/face incidence. Bound the contact before inserting
            // it; neither the curve nor any topology tolerance is changed.
            let contact_bound = if self.doing_fillets()
                && (wrapped.is_some() || self.curve_geometry(geometry)?.dim() == 3)
            {
                let (body, _) = super::p7::vertex_of(geometry, vertex, OP)?;
                Some(crate::topology::vertex::corner::xsect_tol_3d_of_brep(
                    k, body,
                ))
            } else {
                None
            };
            let tolerance = contact_bound.map_or(tolerance, |bound| tolerance.min(bound));
            let big_tolerance = vertex_big_gap_tolerance(
                k,
                geometry,
                vertex,
                surface,
                self.face(),
                has_big_gaps,
                tolerance,
            )?;
            let ordinary_contact =
                !has_big_gaps && !self.doing_fillets() && !pole && wrapped.is_none();
            // (not upstream, with `Kernel::memoize_curve_caches`) a vertex farther from the
            // curve's reach than the drop's tolerance has no solution: it is passed over
            // after everything above, which may fail, and before anything that may edit
            if k.memoize_curve_caches {
                let curve = match &wrapped {
                    Some(c) => c,
                    None => self.curve_geometry(geometry)?,
                };
                let b = *reach.get_or_insert_with(|| {
                    if wrapped.is_some() {
                        None
                    } else {
                        drop_reach_box(k, curve, &self.interval())
                    }
                });
                if let Some(b) = b {
                    // The box holds the curve exactly, so the drop's tolerance alone would do
                    // in exact arithmetic. On top of it: the analytic replacement meets the
                    // curve within its scaled zero, `EFF_ZERO * (1 + |x|)` (1e-12 at part
                    // scale), and the box's corners (control points out of their homogeneous
                    // form) and the point the solve would compare are each a few ulps of
                    // their coordinates off. Both are below 1e-11 * (1 + |x|); 1e-9 leaves a
                    // hundredfold of that, and too wide a margin only costs a drop, never
                    // passes over a contact.
                    let margin = tolerance
                        + 1e-9 * (1.0 + b.max_dimension().abs() + point.max_dimension().abs());
                    if !b.contains_point(point, margin) {
                        continue;
                    }
                }
            }
            // A periodic marker is excluded only with its whole material rim.
            // Other vertices keep the existing tolerant classification.
            if ordinary_contact {
                if let Some(marker) = periodic_trim_witness(k, geometry, vertex)? {
                    let curve = self.curve_geometry(geometry)?;
                    if NativeSupport::curve(curve, &self.interval()).is_some_and(|source| {
                        marker.excluded_by(
                            k,
                            &source,
                            contact_zone,
                            vertex_zone,
                            self.native_foreign_support(),
                        )
                    }) {
                        continue;
                    }
                }
            }
            k.work_counters.add_vertex_drop();
            let mut solutions = {
                let curve = match &wrapped {
                    Some(c) => c,
                    None => self.curve_geometry(geometry)?,
                };
                curve.global_point_solve_unnamed_cached::<NoObject>(
                    k,
                    &self.interval(),
                    SolverOperation::Minimize,
                    point,
                    tolerance,
                    SolutionRequested::All,
                    Some(0.0),
                    &mut curve_cache,
                )?
            };
            if !keep_curve_cache {
                curve_cache = None;
            }
            if solutions.is_empty() {
                continue;
            }
            // GWC:CHANGED_SSS: when the curve being classified is an intersection curve
            // and there are multiple vertex drop points or one out-of-tolerance one
            if self.surface1().is_some()
                && self.surface2().is_some()
                && (solutions.len() > 1
                    || (solutions.len() == 1
                        && solutions.as_slice().first().is_some_and(|s| {
                            s.start.solution_value > LOOSE_CRV_DROP_SIZE
                                && s.start.solution_value < tolerance
                        })))
            {
                curve_cache = None;
                reach = None;
                self.refine_vertex_solutions(
                    k,
                    access,
                    &mut wrapped,
                    &mut solutions,
                    vertex,
                    point,
                    tolerance,
                    contact_zone,
                    surface,
                )?;
            }
            // end GWC:CHANGED_SSS
            for solution in solutions.as_slice() {
                // Match IsWithinXSectTol3dOfFaces' strict incidence bound, including
                // when the legacy large-gap projection would admit this contact.
                if contact_bound.is_some_and(|bound| solution.start.solution_value >= bound) {
                    continue;
                }
                let geometry = access.geometry();
                let curve = match &wrapped {
                    Some(c) => c,
                    None => self.curve_geometry(geometry)?,
                };
                // not upstream: the curve reaches a pole across itself by its reach, along
                // itself by its own tolerance (docs/booleans.md, "Seams and poles")
                if regional
                    && !super::p1::in_reach_region(
                        k,
                        curve,
                        solution.start.param(0)?,
                        point,
                        xsect_tol3d(k, contact_zone),
                        tolerance,
                    )?
                {
                    continue;
                }
                if solution.start.solution_value > tolerance {
                    if !has_big_gaps || solution.start.solution_value > big_tolerance {
                        continue;
                    }
                    let domain = detached.natural_uv_domain_with_nurb(k)?;
                    let vertex_solutions = detached.global_point_solve::<NoObject>(
                        k,
                        None,
                        &domain,
                        SolverOperation::Minimize,
                        point,
                        vertex_zone,
                        None,
                        SolutionRequested::Single,
                    )?;
                    let Some(projected) = vertex_solutions.as_slice().first() else {
                        continue;
                    };
                    let vertex_on_surface = detached.evaluate_point(
                        k,
                        Point2::new(projected.start.param(0)?, projected.start.param(1)?),
                    )?;
                    let curve_point = curve.evaluate_point(k, solution.start.param(0)?)?;
                    let curve_solutions = detached.global_point_solve::<NoObject>(
                        k,
                        None,
                        &domain,
                        SolverOperation::Minimize,
                        curve_point,
                        contact_zone,
                        None,
                        SolutionRequested::Single,
                    )?;
                    let Some(projected) = curve_solutions.as_slice().first() else {
                        continue;
                    };
                    let curve_on_surface = detached.evaluate_point(
                        k,
                        Point2::new(projected.start.param(0)?, projected.start.param(1)?),
                    )?;
                    if curve_on_surface.distance(vertex_on_surface) > tolerance {
                        continue;
                    }
                }
                let mut pc = PointClassification::new(source_zone);
                pc.set_class_object(PointClassType::Vertex, Some(vertex));
                pc.set_gap_3d(solution.start.solution_value);
                pc.set_src_zone_tol_3d(source_zone);
                pc.set_pre_snap_param(solution.start.param(0)?);
                self.insert_point_class(
                    k,
                    geometry,
                    &pc,
                    solution.start.param(0)?,
                    BIG_DOUBLE,
                    false,
                )?;
            }
        }
        Ok(())
    }

    /// The surf/surf/surf block of `IntersectVertices` (SmCurveClass.cpp:14826-15095):
    /// culls drop points snapping to the same knot (keeping the closer), then, for each
    /// drop point in `[1e-7, tolerance]` whose vertex lies on both classification
    /// surfaces within `1e-8`, makes the curve pass through the surf/surf/surf point
    /// (`sm_SetXSectCurveThroughPoint`) and, when it changed, updates the solution,
    /// marks the curve not current and deletes the UV trim curves of the vertex's edges.
    #[allow(clippy::too_many_arguments)] // upstream's locals
    fn refine_vertex_solutions(
        &mut self,
        k: &Kernel,
        access: &mut impl Access<O>,
        wrapped: &mut Option<Curve>,
        solutions: &mut SolutionArray<NoObject>,
        vertex: O,
        vertex_point: Point3,
        tolerance: f64,
        source_zone: f64,
        face_surface: &Surface,
    ) -> Result<()> {
        // locals (declared once for the whole block, as upstream)
        let mut found1 = false;
        let mut found2 = false;
        let mut t_point = Point3::UNDEF;
        let mut sol1: Solution<NoObject> = Solution::new();
        let mut sol2: Solution<NoObject> = Solution::new();

        // the classification surfaces, out of bounds enabled (SmTemporaryChangeValue on
        // the SmBSplineSurface flag); the face surface runs without its owner here
        let (surface1, surface2) =
            {
                let geometry = access.geometry();
                let resolve =
                    |h: Option<O>| -> Result<Surface> {
                        let s = h.and_then(|h| geometry.surface(h)).ok_or(
                            SolidError::invalid_input(OP, "unresolved classification surface"),
                        )?;
                        // (upstream works on the surfaces themselves: exact copies,
                        // without the copy constructor's knot fix-up)
                        let mut c = s.clone_for_evaluation()?;
                        if core::ptr::eq(s, face_surface) {
                            c.set_owner(None);
                        }
                        Ok(c)
                    };
                (resolve(self.surface1())?, resolve(self.surface2())?)
            };
        let solve1 = out_of_bounds(&surface1)?.into_owned();
        let solve2 = out_of_bounds(&surface2)?.into_owned();

        // ClassificationCurve's Param RangeSize
        let crv_param_range = {
            let curve = match wrapped {
                Some(c) => &*c,
                None => self.curve_geometry(access.geometry())?,
            };
            curve.natural_interval().length()
        };

        // cull multiple solutions of the same near point
        {
            let curve = match wrapped {
                Some(c) => &*c,
                None => self.curve_geometry(access.geometry())?,
            };
            let snap = |s: &Solution<NoObject>| -> Result<f64> {
                let param = s.start.param(0)?;
                // (the status is ignored; the output starts as the input parameter)
                Ok(ignored(curve.snap_to_knots(k, param, crv_param_range))?.unwrap_or(param))
            };
            let mut jj = 0;
            while jj + 1 < solutions.len() {
                let solution_jj = solutions.get_at(jj)?;
                let snap_jj = snap(&solution_jj)?;
                let mut restart = false;
                let mut kk = jj + 1;
                while kk < solutions.len() {
                    let solution_kk = solutions.get_at(kk)?;
                    let snap_kk = snap(&solution_kk)?;
                    // check for solutions near the same knot value
                    if snap_jj == snap_kk {
                        // remove the solution with the largest deviation
                        if solution_jj.start.solution_value > solution_kk.start.solution_value {
                            // remove solution jj and start the outer loop over at jj
                            solutions.remove_at(jj, 1);
                            restart = true;
                            break;
                        }
                        // remove solution kk and continue with the inner loop
                        solutions.remove_at(kk, 1);
                        continue;
                    }
                    kk += 1;
                }
                if !restart {
                    jj += 1;
                }
            }
        }

        // for every curve/vertex projection solution
        for jj in 0..solutions.len() {
            let value = solutions.get_at(jj)?.start.solution_value;
            // skip solutions that already intersect the vertex with tight tolerance or
            // don't pass the curve+vertex tolerance criterion
            if value < LOOSE_CRV_DROP_SIZE || value > tolerance {
                continue;
            }
            // curve param for this near point
            let mut param = solutions.get_at(jj)?.start.param(0)?;

            // project the vertex point onto surface1, then surface2
            if !project_vertex_point(
                k,
                access.geometry(),
                self.any_uv_curve1(),
                &solve1,
                vertex_point,
                param,
                &mut t_point,
                &mut found1,
                &mut sol1,
            )? {
                continue;
            }
            let uv1 = Point2::new(sol1.start.param(0)?, sol1.start.param(1)?);
            if !project_vertex_point(
                k,
                access.geometry(),
                self.any_uv_curve2(),
                &solve2,
                vertex_point,
                param,
                &mut t_point,
                &mut found2,
                &mut sol2,
            )? {
                continue;
            }
            let uv2 = Point2::new(sol2.start.param(0)?, sol2.start.param(1)?);

            // when the vertex is close to both surfaces it is a surf/surf xsect point and
            // the xsect curve should interpolate it
            if !(found1
                && sol1.start.solution_value < LOOSE_SRF_DROP_SIZE
                && found2
                && sol2.start.solution_value < LOOSE_SRF_DROP_SIZE)
            {
                continue;
            }
            let mut deviation = 0.0;
            // GWC:CHANGE_SSSUVTRIMCURVE: stop modifying UVTrimCurves (aUVCurve.ReSet())
            let curve = if let Some(c) = wrapped.as_mut() {
                c
            } else {
                let handle = self
                    .curve()
                    .ok_or(SolidError::invalid_input(OP, "no classification curve"))?;
                access.curve_mut(handle)?
            };
            // make the classification curve interpolate this vertex (its shape changes
            // by less than tolerance); the status is ignored
            let mut found = false;
            if let Some(r) = ignored(set_xsect_curve_through_point(
                k,
                curve,
                source_zone,
                &mut [],
                &[&surface1, &surface2],
                &[uv1, uv2],
                param,
                t_point,
            ))? {
                found = r.modified_curve;
                param = r.param;
                if let Some(d) = r.deviation {
                    deviation = d;
                }
                t_point = r.point_3d;
            }

            // update this solution after the curves are updated
            if found {
                let solution = solutions
                    .get_mut(jj)
                    .ok_or(SolidError::invalid_input(OP, "solution index"))?;
                *solution.start.param_mut(0)? = param;
                solution.start.solution_value = max3(
                    sol1.start.solution_value,
                    sol2.start.solution_value,
                    deviation,
                );

                // GWC:CHANGE_SSSUVTRIMCURVE: remove obsolete curve UVTrimCurves
                self.set_is_curve_current(false);

                // remove obsolete UVTrimCurves from the edges attached to this vertex
                let edgeuses = self.vertex_edge_edgeuses(access.geometry(), vertex)?;
                for edgeuse in edgeuses {
                    access.delete_uv_trim_curve(edgeuse)?;
                }
            }
        }
        Ok(())
    }

    /// The edge uses of `vertex`'s edges (`SmVertex::GetEdges`, `SmEdge::GetEdgeuses`),
    /// each edge followed by those of its Boolean mate when the classification has a
    /// topology intersector (`GetOtherMate`, else `GetBrepMate`).
    fn vertex_edge_edgeuses(&self, geometry: &impl ClassGeometry<O>, vertex: O) -> Result<Vec<O>> {
        let (b, v) = super::p7::vertex_of(geometry, vertex, "SmVertex::GetEdges")?;
        let handle = |b: &Brep, entity: EntityRef| {
            geometry
                .topology_handle_in(b, entity)
                .ok_or(SolidError::invalid_input(
                    OP,
                    "topology entity without handle",
                ))
        };
        let mut out = Vec::new();
        for e in crate::topology::vertex::edges(b, v, None)? {
            for eu in crate::topology::edge::edgeuses(b, e, None, None)? {
                out.push(handle(b, EntityRef::Edgeuse(eu))?);
            }
            // see if the edge has a boolean operation temporary mate
            if let Some(ti) = self.topology_intersector() {
                let edge = handle(b, EntityRef::Edge(e))?;
                let mate = geometry
                    .topology_intersector_mate(ti, edge)
                    .ok_or_else(|| {
                        // UNPORTED(boolean.topology_intersector_p1): SmTopologyIntersector::GetOtherMate
                        // (an adapter that cannot reach the intersector behind its handle)
                        // Proof (unreachable): only if topology_intersector() is Some and the
                        // adapter returns no mate; the library ClassGeometry impls resolve it;
                        // 0 hits in the green difftest sweep.
                        SolidError::unported(
                            "SmTopologyIntersector::GetOtherMate",
                            "boolean.topology_intersector_p1",
                        )
                    })?;
                if let Some(mate) = mate {
                    let (mb, me) = super::p7::edge_of(geometry, mate, "SmEdge::GetEdgeuses")?;
                    for eu in crate::topology::edge::edgeuses(mb, me, None, None)? {
                        out.push(handle(mb, EntityRef::Edgeuse(eu))?);
                    }
                }
            }
        }
        Ok(out)
    }

    /// Merges common classified intervals, then optional singularities, into both B-reps.
    ///
    /// # Errors
    /// Unequal interval counts fail before mutation; missing merging operations defer.
    pub fn merge_classifications(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        other: &mut Self,
        merge_singularities: bool,
    ) -> Result<(MergedTopology<O>, MergedTopology<O>)> {
        self.merge_classifications_in(
            &mut ReadOnlyImprint { k, g: geometry },
            other,
            merge_singularities,
            PairLink::Metadata,
        )
    }

    /// [`CurveClassification::merge_classifications`] editing the B-reps behind the
    /// classifications' topology handles ([`CurveClassification::merge_interval_mut`],
    /// [`CurveClassification::merge_point_class_mut`]).
    ///
    /// # Errors
    /// Those of [`CurveClassification::merge_classifications`] and of the B-rep edits.
    pub fn merge_classifications_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        other: &mut Self,
        merge_singularities: bool,
    ) -> Result<(MergedTopology<O>, MergedTopology<O>)> {
        self.merge_classifications_in(
            &mut MutableImprint { k, g: geometry },
            other,
            merge_singularities,
            PairLink::Metadata,
        )
    }

    /// Merge an actual local pair whose native peer pointers are linked for this
    /// call. No opaque handle is assigned; each peer is borrowed directly. Existing
    /// metadata-based entrypoints retain their original absence semantics.
    ///
    /// # Errors
    /// Those of [`Self::merge_classifications_mut`].
    pub fn merge_classifications_linked_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        other: &mut Self,
        merge_singularities: bool,
    ) -> Result<(MergedTopology<O>, MergedTopology<O>)> {
        self.merge_classifications_in(
            &mut MutableImprint { k, g: geometry },
            other,
            merge_singularities,
            PairLink::Linked,
        )
    }

    fn merge_classifications_in(
        &mut self,
        a: &mut impl Imprint<O>,
        other: &mut Self,
        merge_singularities: bool,
        link: PairLink,
    ) -> Result<(MergedTopology<O>, MergedTopology<O>)> {
        if self.size() != other.size() {
            return Err(counts_differ(self, other));
        }
        let mut out = MergedTopology::default();
        let mut out_other = MergedTopology::default();
        let mut scratch = MergedTopology::default();
        let mut scratch_other = MergedTopology::default();
        let closed = self.p5_closed(a.kernel(), a.geometry())?;
        for i in 0..self.size() {
            if !contained_mid(self.at(i)?.mid.point_class())
                || !contained_mid(other.at(i)?.mid.point_class())
            {
                continue;
            }
            scratch = Self::p5_merge_interval_in(
                self,
                a,
                i,
                false,
                match link {
                    PairLink::Metadata => FilletPeer::Metadata(Some(other)),
                    PairLink::Linked => FilletPeer::Linked(other),
                },
            )?;
            append_unique(&mut out.faces, scratch.faces.iter().copied());
            append_unique(&mut out.edges, scratch.edges.iter().copied());
            append_unique(&mut out.vertices, scratch.vertices.iter().copied());
            scratch_other = Self::p5_merge_interval_in(
                other,
                a,
                i,
                false,
                match link {
                    PairLink::Metadata => FilletPeer::Metadata(Some(self)),
                    PairLink::Linked => FilletPeer::Linked(self),
                },
            )?;
            append_unique(&mut out_other.faces, scratch_other.faces.iter().copied());
            append_unique(&mut out_other.edges, scratch_other.edges.iter().copied());
            append_unique(
                &mut out_other.vertices,
                scratch_other.vertices.iter().copied(),
            );
            if i == 0 && closed {
                let last = self.size() - 1;
                self.at_mut(last)?.end = self.at(0)?.start;
                other.at_mut(last)?.end = other.at(0)?.start;
            }
        }
        if merge_singularities && self.size() > 0 {
            for j in 0..=self.size() {
                if contained_point(Self::p5_point_class_by_index(self, j)?.0.point_class())
                    && contained_point(Self::p5_point_class_by_index(other, j)?.0.point_class())
                {
                    self.merge_point_class_in(
                        a,
                        j,
                        Some(&mut scratch.edges),
                        Some(&mut scratch.vertices),
                    )?;
                    // MergePointClass appends to the reused scratch lists. Native
                    // Append copies the whole lists, retaining repeated prefixes.
                    out.edges.extend_from_slice(&scratch.edges);
                    out.vertices.extend_from_slice(&scratch.vertices);
                    other.merge_point_class_in(
                        a,
                        j,
                        Some(&mut scratch_other.edges),
                        Some(&mut scratch_other.vertices),
                    )?;
                    out_other.edges.extend_from_slice(&scratch_other.edges);
                    out_other
                        .vertices
                        .extend_from_slice(&scratch_other.vertices);
                }
            }
        }
        Ok((out, out_other))
    }

    /// Imprints interval vertices first and edges second; `vertices_only` skips pass two.
    /// The upstream default is false. The debug-only original face argument is omitted.
    ///
    /// # Errors
    /// Unfinished topology merging defers when an interval requires graph mutation.
    pub fn merge_intervals(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        vertices_only: bool,
    ) -> Result<MergedTopology<O>> {
        self.merge_intervals_with_partial(k, geometry, vertices_only)
            .map_err(|e| e.error)
    }

    /// The merge status and completed-interval output, including on failure.
    /// Callers that ignore the native status must still consume its partial lists.
    pub(crate) fn merge_intervals_with_partial(
        &mut self,
        k: &Kernel,
        geometry: &impl ClassGeometry<O>,
        vertices_only: bool,
    ) -> Result<MergedTopology<O>, PartialMergeError<O>> {
        self.merge_intervals_using(vertices_only, |c, j, v| {
            Self::p5_merge_interval(c, k, geometry, j, v)
        })
    }

    /// [`CurveClassification::merge_intervals`] editing the B-reps behind the
    /// classification's topology handles ([`CurveClassification::merge_interval_mut`]).
    ///
    /// # Errors
    /// Those of [`CurveClassification::merge_intervals`] and of the B-rep edits.
    pub fn merge_intervals_mut(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        vertices_only: bool,
    ) -> Result<MergedTopology<O>> {
        self.merge_intervals_mut_with_partial(k, geometry, vertices_only)
            .map_err(|e| e.error)
    }

    /// [`CurveClassification::merge_intervals_mut`] with the completed-interval output
    /// also on failure (upstream fills its output lists as the intervals merge).
    pub(crate) fn merge_intervals_mut_with_partial(
        &mut self,
        k: &mut Kernel,
        geometry: &mut impl MergeIntervalBrep<O>,
        vertices_only: bool,
    ) -> Result<MergedTopology<O>, PartialMergeError<O>> {
        let mut a = MutableImprint { k, g: geometry };
        self.merge_intervals_using(vertices_only, |c, j, v| {
            Self::p5_merge_interval_in(c, &mut a, j, v, FilletPeer::Metadata(None))
        })
    }

    fn merge_intervals_using(
        &mut self,
        vertices_only: bool,
        mut merge: impl FnMut(&mut Self, usize, bool) -> Result<MergedTopology<O>>,
    ) -> Result<MergedTopology<O>, PartialMergeError<O>> {
        let mut out = MergedTopology::default();
        let status = (|| {
            for pass in 0..if vertices_only { 1 } else { 2 } {
                for j in 0..self.size() {
                    let ivl = self.at(j)?;
                    if ivl.start.object().is_none() && ivl.end.object().is_none() {
                        continue;
                    }
                    let merged = merge(self, j, pass == 0)?;
                    out.faces.extend(merged.faces);
                    out.edges.extend(merged.edges);
                    out.vertices.extend(merged.vertices);
                }
            }
            Ok(())
        })();
        match status {
            Ok(()) => Ok(out),
            Err(error) => Err(PartialMergeError {
                error,
                merged: Box::new(out),
            }),
        }
    }
}

/// Converts sub-tolerance ranges to points and inserts curve/edge/plane intersections,
/// over a read-only adapter: where an edge-end vertex tolerance would be raised to the
/// edge's (`SmVertex::SetTolerance`), this defers ([`insert_solutions_mut`] raises it).
/// With tangency ignored, a run under a twentieth of the classified interval is a tangent
/// touch (only its ends on the interval's ends are inserted) unless it reaches an end of
/// the interval or of the edge at each of its ends ([`run_reaches_ends`]).
///
/// `xsect_tolerance` defaults to the sum of source and target zones. Solutions are
/// modified in place when a range collapses; their end records are preserved.
///
/// # Errors
/// Invalid target kinds fail. Opaque edge topology, unavailable insertion callees and
/// the tolerance edit defer. Native short-range tangency filtering without an edge
/// dereferences a null pointer; Rust returns an invalid-input error for that branch.
pub fn insert_solutions<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    classification: &mut CurveClassification<O>,
    solutions: &mut [Solution<O>],
    object: O,
    xsect_tolerance: Option<f64>,
) -> Result<()> {
    insert_solutions_in(
        k,
        &mut ReadOnly(geometry),
        classification,
        solutions,
        object,
        xsect_tolerance,
    )
}

/// [`insert_solutions`] raising an edge-end vertex's tolerance to the edge's when the
/// classification allows it (`GetOKToSetTolerance`), as upstream.
///
/// # Errors
/// As [`insert_solutions`], without the deferral of the edit; a vertex the adapter
/// cannot resolve mutably is invalid input.
pub fn insert_solutions_mut<O: ClassObject>(
    k: &Kernel,
    geometry: &mut impl ClassGeometryMut<O>,
    classification: &mut CurveClassification<O>,
    solutions: &mut [Solution<O>],
    object: O,
    xsect_tolerance: Option<f64>,
) -> Result<()> {
    insert_solutions_in(
        k,
        &mut Mutable(geometry),
        classification,
        solutions,
        object,
        xsect_tolerance,
    )
}

/// The edge curve of an edge target (`pEdge->GetCurve()`), or the target curve.
fn target_curve<O: ClassObject, G: ClassGeometry<O>>(
    geometry: &G,
    edge: Option<O>,
    object: O,
) -> Result<Option<&Curve>> {
    match edge {
        Some(e) => Ok(Some(
            super::p3::edge_curve(geometry, e)?
                .ok_or(SolidError::invalid_input(OP, "edge without a curve"))?,
        )),
        None => Ok(geometry.curve(object)),
    }
}

fn insert_solutions_in<O: ClassObject>(
    k: &Kernel,
    access: &mut impl Access<O>,
    classification: &mut CurveClassification<O>,
    solutions: &mut [Solution<O>],
    object: O,
    xsect_tolerance: Option<f64>,
) -> Result<()> {
    let geometry = access.geometry();
    classification.curve_geometry(geometry)?;
    let source_zone = src_zone_tol_3d_of(k, Some(classification));
    let target_zone = object_zone_tol_3d(k, geometry, Some(object))?;
    let tol = xsect_tolerance.map_or_else(
        || xsect_tol_3d_from_zones(k, source_zone, target_zone),
        |t| xsect_tol3d(k, t),
    );

    // when given an Edge - the target curve is Edge->Curve
    let edge = (object.class_kind() == ClassObjectKind::Edge).then_some(object);
    let has_target = target_curve(geometry, edge, object)?.is_some();
    let plane = edge.is_none()
        && geometry
            .surface(object)
            .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    // an edge without a curve was refused in target_curve, so this is any other object
    if !has_target && !plane {
        return Err(SolidError::intersect(
            OP,
            IntersectFailure::UnsupportedObjectKind,
        ));
    }
    for sol in solutions {
        collapse_short_range(k, access.geometry(), sol, tol)?;
        if sol.solution_type == SolutionType::SingleValue {
            // Not upstream (#26813): a tangent touch that reaches an end of the classified
            // interval is that end's
            if let Some(e) = edge {
                super::p3::snap_tangent_touch_to_end(
                    k,
                    access.geometry(),
                    classification,
                    sol,
                    e,
                    tol,
                )?;
            }
            // Check whether it should have classified to a vertex.
            if let Some(e) = edge {
                if edge_end_vertex_snap(k, access, classification, sol, e, source_zone, tol)? {
                    continue;
                }
            }
            // only try SSS for edge solutions: see if vertex should be placed at a
            // surf/surf/surf intersection (which may edit the curves and the solution)
            let refine = match edge {
                Some(e) => Some(access.refine_cci_to_surfaces(k, classification, sol, e)?),
                None => None,
            };
            let geometry = access.geometry();
            let source = classification.curve_geometry(geometry)?;
            let target = target_curve(geometry, edge, object)?;
            let sss_point_flag = refine.is_some_and(|r| r.sss_point_flag);

            let mut pc = PointClassification::new(source_zone);
            pc.set_class_object(
                if edge.is_some() {
                    PointClassType::Edge
                } else if target.is_some() {
                    PointClassType::Curve
                } else {
                    PointClassType::Surface
                },
                Some(object),
            );
            pc.set_gap_3d(match refine {
                Some(r) if r.sss_point_flag => r.deviation,
                _ => sol.start.solution_value,
            });
            pc.set_src_zone_tol_3d(source_zone);
            pc.set_pre_snap_param(sol.start.param(0)?);
            pc.set_t_param(sol.start.param(1)?, classification.doing_cross_hatch());
            if let (true, Some(r)) = (sss_point_flag, refine) {
                pc.set_sss_point(r.sss_point);
            }
            let mut do_insertion = true;
            if classification.ignore_tangency() {
                if let Some(target) = target {
                    let a = source.evaluate(k, sol.start.param(0)?, 1, true, true)?;
                    let b = target.evaluate(k, sol.start.param(1)?, 1, true, true)?;
                    let (Some(&ta), Some(&tb)) = (a.get(1), b.get(1)) else {
                        return Err(SolidError::intersect(
                            OP,
                            IntersectFailure::Defect { why: EVAL_1ST },
                        ));
                    };
                    let mut angle = tb.angle_between(ta).unwrap_or(1.0);
                    if angle > PI / 2.0 {
                        angle = PI - angle;
                    }
                    if angle < 5.0 * PI * ANG_TOL_DEG / 180.0 {
                        do_insertion = false;
                    }
                    if classification
                        .interval()
                        .is_value_on_boundary(sol.start.param(0)?, EFF_ZERO)
                        .0
                    {
                        do_insertion = true;
                    }
                }
            }
            if do_insertion {
                classification.insert_point_class(
                    k,
                    geometry,
                    &pc,
                    sol.start.param(0)?,
                    BIG_DOUBLE,
                    false,
                )?;
            }
        } else if sol.solution_type == SolutionType::RangeOfValues {
            if sol.start.param(0)? > sol.end.param(0)? {
                continue;
            }
            let geometry = access.geometry();
            let target = target_curve(geometry, edge, object)?;
            let mut ivl = CurveInterval::with_interval(
                k,
                &Extent1d::from_min_max(sol.start.param(0)?, sol.end.param(0)?),
                Some(classification),
            );
            // (with an edge the class object is the edge: upstream's 2D-curve case
            // needs a 2D target curve, which an edge target never sets)
            for pc in [&mut ivl.start, &mut ivl.mid, &mut ivl.end] {
                pc.set_class_object(
                    if edge.is_some() {
                        PointClassType::Edge
                    } else if target.is_some() {
                        PointClassType::Curve
                    } else {
                        PointClassType::Surface
                    },
                    Some(object),
                );
            }
            for (pc, end) in [(&mut ivl.start, &sol.start), (&mut ivl.end, &sol.end)] {
                pc.set_gap_3d(end.solution_value);
                pc.set_pre_snap_param(end.param(0)?);
                pc.set_t_param(end.param(1)?, classification.doing_cross_hatch());
            }
            let size_ratio = ivl.interval.length() / classification.interval().length();
            if classification.ignore_tangency() && size_ratio < 0.05 {
                // cancel the scheduled insertion; check for end point intersections and
                // insert them here (upstream maps the tolerance on pEdgeCurve, which a
                // curve or plane target leaves NULL)
                let (Some(e), Some(e_curve)) = (edge, target) else {
                    return Err(SolidError::invalid_input(
                        OP,
                        "native short-range tangency filtering requires an edge",
                    ));
                };
                // Not upstream: a run that reaches an end of the classified interval or of
                // the edge at each of its ends is the curve running along the edge, not a
                // tangent touch, and is inserted whatever its length
                // ([`run_reaches_ends`]).
                if run_reaches_ends(k, geometry, classification, sol, e, e_curve, tol)? {
                    classification.insert_curve_interval(k, geometry, &ivl)?;
                    continue;
                }
                let cc_ivl = classification.interval();
                let start_tol = map_to_1d_on_curve(k, tol, sol.start.param(0)?, e_curve)?;
                if cc_ivl
                    .is_value_on_boundary(sol.start.param(0)?, start_tol)
                    .0
                {
                    classification.insert_point_class(
                        k,
                        geometry,
                        &ivl.start,
                        sol.start.param(0)?,
                        BIG_DOUBLE,
                        false,
                    )?;
                }
                let end_tol = map_to_1d_on_curve(k, tol, sol.end.param(0)?, e_curve)?;
                if cc_ivl.is_value_on_boundary(sol.end.param(0)?, end_tol).0 {
                    classification.insert_point_class(
                        k,
                        geometry,
                        &ivl.end,
                        sol.end.param(0)?,
                        BIG_DOUBLE,
                        false,
                    )?;
                }
                continue;
            }
            classification.insert_curve_interval(k, geometry, &ivl)?;
        }
    }
    Ok(())
}

/// Not upstream: whether the run `sol` (a range of the classification's curve within `tol`
/// of `edge`, whose curve is `edge_curve`) runs along the edge: its pieces of both curves are
/// longer than `tol` end to end, and each of its ends lies on an end of the classification's
/// interval or of the edge's interval, within `tol` mapped to that curve's parameter there.
///
/// The intersector reports a run where the two curves lie within `tol` of each other, and
/// ends it where they part or where one of the two intervals ends. A tangent touch parts
/// the curves at both ends of its run, inside both intervals: there the distance between
/// them reaches `tol`. A run that ends at each end on an end of one of the intervals has no
/// end where the curves part: over its whole extent the curve runs within `tol` along the
/// edge (an arc of a circle split at a seam vertex and at a rail's vertex, along the edge
/// between those vertices), so it is the edge's coincidence, not a tangency, whatever its
/// length against the classified interval's. A run whose piece of either curve has its ends
/// within `tol` of each other (both ends dropping onto one end of the edge) is a touch at a
/// point, not a run along the edge.
///
/// # Errors
///
/// Those of the edge's interval lookup and of the curves' evaluations.
fn run_reaches_ends<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    classification: &CurveClassification<O>,
    sol: &Solution<O>,
    edge: O,
    edge_curve: &Curve,
    tol: f64,
) -> Result<bool> {
    let source = classification.curve_geometry(geometry)?;
    let source_ivl = classification.interval();
    let edge_ivl = super::p3::edge_interval(geometry, edge)?;
    for (curve, i) in [(source, 0), (edge_curve, 1)] {
        let a = curve.evaluate_point(k, sol.start.param(i)?)?;
        let b = curve.evaluate_point(k, sol.end.param(i)?)?;
        let length = a.distance(b);
        if length.is_nan() || length <= tol {
            return Ok(false);
        }
    }
    for end in [&sol.start, &sol.end] {
        let (t, s) = (end.param(0)?, end.param(1)?);
        let on_source = source_ivl
            .is_value_on_boundary(t, map_to_1d_on_curve(k, tol, t, source)?)
            .0;
        if on_source {
            continue;
        }
        let on_edge = edge_ivl
            .is_value_on_boundary(s, map_to_1d_on_curve(k, tol, s, edge_curve)?)
            .0;
        if !on_edge {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The vertex check of `sm_InsertSolutions` for an edge target: a point solution within
/// the intersection tolerance of an edge end whose vertex is within the classification
/// curve / vertex tolerance is inserted as a vertex classification (unless that would
/// make a sub-tolerance interval with both ends at the vertex). A vertex tolerance below
/// the edge's is raised to it first when the classification allows it. `true` when the
/// solution is done with (inserted or skipped). Not upstream: the vertex the
/// classification names (`CurveClassification::vertex_zone`) takes the hit only when the
/// curve's own point of it is within that vertex's zone too, and a hit at the end of the
/// edge's trimmed interval on that vertex (or past it, whose edge point is that end) which
/// the curve passes farther off, or not measurably near, is skipped; a hit inside the edge
/// is left to the caller's edge contact.
fn edge_end_vertex_snap<O: ClassObject>(
    k: &Kernel,
    access: &mut impl Access<O>,
    classification: &mut CurveClassification<O>,
    sol: &Solution<O>,
    edge: O,
    source_zone: f64,
    xsect_tol: f64,
) -> Result<bool> {
    let geometry = access.geometry();
    let edge_curve = super::p3::edge_curve(geometry, edge)?
        .ok_or(SolidError::invalid_input(OP, "edge without a curve"))?;
    let param = sol.start.param(1)?;
    let edge_dom = super::p3::edge_interval(geometry, edge)?;
    let (eb, e) = super::p7::edge_of(geometry, edge, "SmEdge::GetStartVertex")?;
    let start_vertex = crate::topology::edge::start_vertex(eb, e)?;
    let edge_zone = object_zone_tol_3d(k, geometry, Some(edge))?;
    let param_xsect_tol = map_to_1d_on_curve(k, xsect_tol, edge_dom.min(), edge_curve)?;

    let near_start = (param - edge_dom.min()).abs() < param_xsect_tol
        && (param - edge_dom.min()).abs() < (param - edge_dom.max()).abs();
    let near_end = (param - edge_dom.max()).abs() < param_xsect_tol
        && (param - edge_dom.max()).abs() < (param - edge_dom.min()).abs();
    // Not upstream: whether the hit's edge point is an end of the edge's trimmed interval
    // (or past it), judged against both ends at once, whichever vertex is looked at
    let on_edge_dom = edge_dom.classify_point(param, edge_dom.scaled_zero());
    let at_trim = on_edge_dom != ExtentPointType::Inside;

    // if Param is near EdgeIvlStart (then EdgeIvlEnd) avoiding probs with closed curves
    for (near, at_end) in [(near_start, false), (near_end, true)] {
        if !near {
            continue;
        }
        let geometry = access.geometry();
        let (eb, e) = super::p7::edge_of(geometry, edge, "SmEdge::GetOtherVertex")?;
        let vertex = if at_end {
            crate::topology::edge::other_vertex(eb, e, start_vertex)?
        } else {
            start_vertex
        };
        let vertex = vertex.ok_or_else(|| missing_defect(OP, EDGE_NO_VERTEX))?;
        let vtx = geometry
            .topology_handle_in(eb, EntityRef::Vertex(vertex))
            .ok_or(SolidError::invalid_input(OP, "vertex without handle"))?;
        // Not upstream: the hit becomes the vertex the caller names only within that
        // vertex's own source zone, as its drop does (`intersect_vertices_in`); the hit
        // was found, and off that vertex stays an edge contact, within the curve's. That
        // zone decides the snap alone: the snapped point keeps the curve's zone.
        let held = classification
            .vertex_zone
            .is_some_and(|(named, _)| named == vtx);
        let contact_zone = vertex_contact_zone(classification, vtx, source_zone);
        let mut vtx_zone = object_zone_tol_3d(k, geometry, Some(vtx))?;

        if vtx_zone < edge_zone {
            if classification.ok_to_set_tolerance() {
                access.set_vertex_tolerance(vtx, edge_zone)?;
            }
            vtx_zone = edge_zone;
        }
        let geometry = access.geometry();
        let edge_curve = super::p3::edge_curve(geometry, edge)?
            .ok_or(SolidError::invalid_input(OP, "edge without a curve"))?;
        let source = classification.curve_geometry(geometry)?;

        // (GetXSectTol3d(src, vtx) at the start, (vtx, src) at the end: the same sum)
        let summed = xsect_tol_3d_from_zones(k, contact_zone, vtx_zone);

        // Not upstream: for the vertex the caller names, the hit's edge point is on the edge.
        // A line/line hit within the tolerance of the edge's interval is reported where the
        // lines cross, which may lie past this end (`Line::intersect_with_line`); the edge's
        // point of such a hit is this end. Measured on the line beyond the edge (a straight
        // edge split at the vertex, the curve crossing its other piece), the hit was kept
        // as a contact of this edge off its interval, which the merge cannot split.
        let on_edge = if held {
            param.max(edge_dom.min()).min(edge_dom.max())
        } else {
            param
        };
        // check the EdgeEnd/Vertex distance (EvaluatePoint's status is ignored)
        let edge_end_pt = ignored(edge_curve.evaluate_point(k, on_edge))?.unwrap_or(Point3::UNDEF);
        let vertex_point = super::p3::vertex_point(geometry, vtx)?;
        let dist = edge_end_pt.distance(vertex_point);

        // A pole vertex bounds no material: its tolerance adds nothing, so snap to it
        // only within the curve's own local reach there (matching `intersect_vertices_in`).
        let pole = dist < summed
            && !classification.face_known_seam_free()
            && pole_of_face(geometry, vtx, classification.face())?;
        let lifted_source = if pole && source.dim() == 2 {
            classification
                .face()
                .and_then(|f| geometry.topology_entity(f))
                .and_then(|(fb, ent)| match ent {
                    EntityRef::Face(face_id) => fb.face(face_id).ok()?.surface.as_ref(),
                    _ => None,
                })
                .map(|surf| super::p9::lifted(k, source, surf))
                .transpose()?
        } else {
            None
        };
        let working_source = lifted_source.as_ref().unwrap_or(source);
        let cc_vtx_xsect_tol = if pole {
            let reach =
                classification.source_reach_at_point(k, geometry, working_source, vertex_point)?;
            reach.contact_tolerance(xsect_tol3d(k, contact_zone), summed)
        } else {
            summed
        };
        // Not upstream: the vertex the caller names is met by the curve's own distance to
        // it, as its drop measures it. A hit at the end of an edge the curve passes without
        // crossing has its edge point on the vertex however far the curve passes: the edge
        // end's distance alone took such a hit for the vertex's, past the vertex's zone.
        // A curve point that is not measured (a failed evaluation, or a NaN distance that
        // `max` would drop) proves no contact: it is beyond every budget, never the
        // sentinel point by the origin.
        let snap_dist = if (pole || held) && working_source.dim() == 3 {
            let src_dist = ignored(working_source.evaluate_point(k, sol.start.param(0)?))?
                .map(|src_pt| src_pt.distance(vertex_point))
                .filter(|d| !d.is_nan())
                .unwrap_or(f64::INFINITY);
            dist.max(src_dist)
        } else {
            dist
        };
        // Not upstream: a hit at the end of the edge's trimmed interval on the named vertex,
        // the curve itself not proved within that vertex's zone, is the vertex's contact and
        // no other. Its drop refused it, so it is no contact of the edge either: left as one,
        // it would split the edge on the vertex. A hit inside the edge is the edge's contact,
        // found within the curve's zone, and the caller inserts it.
        if held && at_trim && dist < cc_vtx_xsect_tol && snap_dist >= cc_vtx_xsect_tol {
            return Ok(true);
        }

        // if EdgeEnd/Vertex distance < XSectTol3d(Vtx,ClassCurve) - snap to vertex
        if snap_dist < cc_vtx_xsect_tol {
            if classification.native_material_contacts() {
                if let Some(marker) = periodic_trim_witness(k, geometry, vtx)? {
                    if NativeSupport::curve(source, &classification.interval()).is_some_and(
                        |support| {
                            marker.excluded_by(
                                k,
                                &support,
                                contact_zone,
                                vtx_zone,
                                classification.native_foreign_support(),
                            )
                        },
                    ) {
                        continue;
                    }
                }
            }
            // Don't add this vertex as a PointClassification if it would make a
            // sub-tolerant CurveInterval, where both ends are this vertex [B678]
            let touches = classification.point_classifies_connected_to(geometry, &[vtx])?;
            let vtx_vtx_zone = object_zone_tol_3d(k, geometry, Some(vtx))?;
            let xsect_vtx_vtx = xsect_tol_3d_from_zones(k, vtx_vtx_zone, vtx_vtx_zone);
            let s0 = sol.start.param(0)?;
            for touch in &touches {
                let lo = if touch.param < s0 { touch.param } else { s0 };
                let hi = if touch.param > s0 { touch.param } else { s0 };
                if source
                    .approximate_length(k, &Extent1d::from_min_max(lo, hi), 3, false)?
                    .0
                    < xsect_vtx_vtx
                {
                    return Ok(true);
                }
            }

            // Insert a Vertex classification.
            let mut pc = PointClassification::new(source_zone);
            pc.set_class_object(PointClassType::Vertex, Some(vtx));
            pc.set_gap_3d(sol.start.solution_value);
            pc.set_src_zone_tol_3d(source_zone);
            pc.set_pre_snap_param(s0);
            classification.insert_point_class(k, geometry, &pc, s0, BIG_DOUBLE, false)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream: the source zone of `classification`'s contact with `vertex`, the zone
/// `CurveClassification::vertex_zone` gives when it names `vertex`, else `source_zone`
/// (the curve's). A vertex's drop, an edge hit's snap to it and the fix-up's move of an
/// edge end onto it (`super::p3::change_edge_point_class_to_near_vertex`) decide by this
/// zone.
pub(super) fn vertex_contact_zone<O: ClassObject>(
    classification: &CurveClassification<O>,
    vertex: O,
    source_zone: f64,
) -> f64 {
    match classification.vertex_zone {
        Some((named, zone)) if named == vertex => zone,
        _ => source_zone,
    }
}

fn collapse_short_range<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    sol: &mut Solution<O>,
    tolerance: f64,
) -> Result<()> {
    if sol.solution_type != SolutionType::RangeOfValues {
        return Ok(());
    }
    // GetPoint(0) advances no parameters. A curve uses the first parameter and
    // reports ordinary evaluation failure through status; that leaves the range intact.
    let Some(handle) = sol.objects.first().copied().flatten() else {
        return Ok(());
    };
    let Some(curve) = geometry.curve(handle) else {
        return Ok(());
    };
    let (Some(start), Some(end)) = (
        ignored(curve.evaluate_point(k, sol.start.param(0)?))?,
        ignored(curve.evaluate_point(k, sol.end.param(0)?))?,
    ) else {
        return Ok(());
    };
    if !start.closer_than(tolerance, end) {
        return Ok(());
    }
    let mut interval = Extent1d::from_value(sol.start.param(0)?);
    interval.add_value(sol.end.param(0)?);
    if curve.approximate_length(k, &interval, 6, false)?.0 < tolerance {
        sol.solution_type = SolutionType::SingleValue;
        if sol.end.solution_value < sol.start.solution_value * 0.8 {
            sol.start.solution_value = sol.end.solution_value;
            for j in 0..2 {
                *sol.start.param_mut(j)? = sol.end.param(j)?;
            }
        } else if sol.end.solution_value < sol.start.solution_value * 1.2 {
            sol.start.solution_value = 0.5 * (sol.start.solution_value + sol.end.solution_value);
            for j in 0..2 {
                *sol.start.param_mut(j)? = 0.5 * (sol.start.param(j)? + sol.end.param(j)?);
            }
        }
    }
    Ok(())
}

/// The two classifications combined interval by interval have different numbers of
/// intervals (upstream's `SER(SM_ERR)`).
#[track_caller]
fn counts_differ<O: ClassObject>(
    this: &CurveClassification<O>,
    other: &CurveClassification<O>,
) -> SolidError {
    SolidError::intersect(
        OP,
        IntersectFailure::IntervalCountsDiffer {
            this: this.size(),
            other: other.size(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::{BoundedLineOptions, Line};
    use crate::math::Vec3;
    use crate::surface::volume::Volume;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct H;
    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Curve
        }
    }
    struct Geometry(Curve);
    impl ClassGeometry<H> for Geometry {
        fn curve(&self, _: H) -> Option<&Curve> {
            Some(&self.0)
        }
        fn surface(&self, _: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: H) -> Option<&Volume> {
            None
        }
        fn point(&self, _: H) -> Option<Point3> {
            None
        }
    }
    fn classification(k: &Kernel, count: usize) -> CurveClassification<H> {
        let mut cc = CurveClassification::new(k);
        cc.set_curve(Some(H), false);
        cc.set_src_zone_tol_3d(1e-6);
        cc.set_size(k, count).unwrap();
        for j in 0..count {
            cc.at_mut(j).unwrap().set_interval(&Extent1d::from_min_max(
                j as f64 / count as f64,
                (j + 1) as f64 / count as f64,
            ));
        }
        cc
    }
    fn geometry() -> Geometry {
        Geometry(Curve::from(Line::bounded(
            Vec3::ZERO,
            Vec3::new(1., 0., 0.),
            &Extent1d::from_min_max(0., 1.),
            &BoundedLineOptions::default(),
        )))
    }

    #[derive(Clone, Copy, PartialEq)]
    enum VertexTestObject {
        Curve,
        Vertex,
        Face,
    }

    impl ClassObject for VertexTestObject {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Curve => ClassObjectKind::Curve,
                Self::Vertex => ClassObjectKind::Vertex,
                Self::Face => ClassObjectKind::Face,
            }
        }
    }

    struct VertexGeometry {
        curve: Curve,
        point: Option<Point3>,
        gap_calls: core::cell::Cell<usize>,
        body_vertex: Option<(Brep, crate::topology::VertexId)>,
    }

    impl ClassGeometry<VertexTestObject> for VertexGeometry {
        fn curve(&self, object: VertexTestObject) -> Option<&Curve> {
            (object == VertexTestObject::Curve).then_some(&self.curve)
        }
        fn surface(&self, _: VertexTestObject) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: VertexTestObject) -> Option<&Volume> {
            None
        }
        fn point(&self, _: VertexTestObject) -> Option<Point3> {
            None
        }
        fn classification_vertex_point(&self, _: VertexTestObject) -> Option<Point3> {
            self.point
        }
        fn topology_entity(&self, object: VertexTestObject) -> Option<(&Brep, EntityRef)> {
            let (body, vertex) = self.body_vertex.as_ref()?;
            (object == VertexTestObject::Vertex).then_some((body, EntityRef::Vertex(*vertex)))
        }
        fn topology_zone_tol_3d(&self, _: VertexTestObject) -> Option<f64> {
            Some(0.0)
        }
        fn vertex_face_gap(
            &self,
            _: VertexTestObject,
            _: &Surface,
            _: Option<VertexTestObject>,
        ) -> Option<f64> {
            self.gap_calls.set(self.gap_calls.get() + 1);
            None
        }
    }

    fn vertex_classification(k: &Kernel) -> CurveClassification<VertexTestObject> {
        let mut cc = CurveClassification::new(k);
        cc.set_curve(Some(VertexTestObject::Curve), false);
        cc.set_interval(&Extent1d::from_min_max(0., 1.)).unwrap();
        cc
    }

    #[test]
    fn blend_vertex_contact_does_not_use_the_curve_allowance_as_body_resolution() {
        for filleting in [false, true] {
            for (body_tol, distance) in [
                (1e-5, 0.0),
                (1e-5, 1e-6),
                (1e-5, 2e-5),
                (1e-5, 3e-5),
                (1e-4, 3e-5),
            ] {
                let k = Kernel::default();
                let point = Vec3::new(0.5, distance, 0.0);
                let mut body = Brep::new();
                body.set_tolerance(body_tol);
                let vertex = body.add_vertex(point).unwrap();
                let g = VertexGeometry {
                    curve: geometry().0,
                    point: Some(point),
                    gap_calls: core::cell::Cell::new(0),
                    body_vertex: Some((body, vertex)),
                };
                let surface = Surface::from(crate::surface::plane::Plane::from_normal(
                    Vec3::ZERO,
                    Vec3::new(0.0, 0.0, 1.0),
                ));
                let mut cc = vertex_classification(&k);
                cc.set_size(&k, 1).unwrap();
                cc.at_mut(0)
                    .unwrap()
                    .set_interval(&Extent1d::from_min_max(0.0, 1.0));
                cc.set_src_zone_tol_3d(4e-5);
                cc.set_fillet_data(None, filleting);
                cc.intersect_vertices(&k, &g, &[VertexTestObject::Vertex], &surface, false, true)
                    .unwrap();
                let contact = cc.intervals().iter().any(|i| {
                    i.start.object() == Some(VertexTestObject::Vertex)
                        || i.end.object() == Some(VertexTestObject::Vertex)
                });
                assert_eq!(
                    contact,
                    !(filleting && distance >= 2.0 * body_tol),
                    "filleting={filleting} distance={distance}"
                );
                assert_eq!(cc.src_zone_tol_3d(), 4e-5);
            }
        }
    }

    /// A vertex zone (`set_vertex_zone`) bounds the drop of the vertex it names alone: a
    /// vertex 2e-5 off the curve is met within the curve's source zone 4e-5, with no
    /// vertex zone or one naming another object, and not within its own zone of 1e-5.
    /// The classification keeps its source zone and its vertex zone.
    #[test]
    fn a_vertex_zone_bounds_the_drop_of_the_vertex_it_names_alone() {
        let k = Kernel::default();
        let point = Vec3::new(0.5, 2e-5, 0.0);
        let mut body = Brep::new();
        body.set_tolerance(1e-5);
        let vertex = body.add_vertex(point).unwrap();
        let g = VertexGeometry {
            curve: geometry().0,
            point: Some(point),
            gap_calls: core::cell::Cell::new(0),
            body_vertex: Some((body, vertex)),
        };
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
        ));
        let met = |named: Option<(VertexTestObject, f64)>| {
            let mut cc = vertex_classification(&k);
            cc.set_size(&k, 1).unwrap();
            cc.at_mut(0)
                .unwrap()
                .set_interval(&Extent1d::from_min_max(0.0, 1.0));
            cc.set_src_zone_tol_3d(4e-5);
            cc.set_vertex_zone(named).unwrap();
            cc.intersect_vertices(&k, &g, &[VertexTestObject::Vertex], &surface, false, true)
                .unwrap();
            assert_eq!(cc.src_zone_tol_3d(), 4e-5);
            assert!(cc.vertex_zone() == named);
            cc.intervals().iter().any(|i| {
                i.start.object() == Some(VertexTestObject::Vertex)
                    || i.end.object() == Some(VertexTestObject::Vertex)
            })
        };
        assert!(met(None));
        assert!(met(Some((VertexTestObject::Face, 1e-5))));
        assert!(!met(Some((VertexTestObject::Vertex, 1e-5))));
    }

    /// One edge of a box, its vertices and the classification's line, every topology zone
    /// `zone`.
    struct BoxEdge<'a> {
        b: &'a Brep,
        curve: Curve,
        zone: f64,
    }
    type BoxObject = crate::topology::brep_cache::CacheObject;
    impl ClassGeometry<BoxObject> for BoxEdge<'_> {
        fn curve(&self, o: BoxObject) -> Option<&Curve> {
            matches!(o, BoxObject::Other(_)).then_some(&self.curve)
        }
        fn surface(&self, _: BoxObject) -> Option<&Surface> {
            None
        }
        fn volume(&self, _: BoxObject) -> Option<&Volume> {
            None
        }
        fn point(&self, _: BoxObject) -> Option<Point3> {
            None
        }
        fn classification_vertex_point(&self, o: BoxObject) -> Option<Point3> {
            match o {
                BoxObject::Vertex(v) => Some(self.b.vertex(v).ok()?.point),
                _ => None,
            }
        }
        fn topology_zone_tol_3d(&self, _: BoxObject) -> Option<f64> {
            Some(self.zone)
        }
        fn topology_entity(&self, o: BoxObject) -> Option<(&Brep, EntityRef)> {
            match o {
                BoxObject::Vertex(v) => Some((self.b, EntityRef::Vertex(v))),
                BoxObject::Edge(e) => Some((self.b, EntityRef::Edge(e))),
                _ => None,
            }
        }
        fn topology_handle(&self, entity: EntityRef) -> Option<BoxObject> {
            match entity {
                EntityRef::Vertex(v) => Some(BoxObject::Vertex(v)),
                EntityRef::Edge(e) => Some(BoxObject::Edge(e)),
                _ => None,
            }
        }
    }

    /// A vertex zone bounds an edge hit's snap to the vertex it names as it bounds that
    /// vertex's drop. A box edge, its vertices and the curve have zone T; the straight curve
    /// crosses the edge square at `d` from the edge's start vertex, its nearest point to
    /// that vertex, and the hit is found within the curve's 2 T. Naming the start vertex
    /// with T / 4 (1.25 T), at d = 1.5 T its drop is refused and so is the snap: the face
    /// query's two passes leave an edge contact at the crossing, in the curve's zone. With
    /// no vertex zone or one naming the other vertex the hit snaps to the start vertex
    /// (2 T), and at d = T it snaps to the named vertex. The classification keeps its zones.
    #[test]
    fn a_vertex_zone_bounds_an_edge_hit_snapping_to_the_vertex_it_names() {
        use crate::topology::brep_cache::CacheObject;

        const T: f64 = 1e-5;

        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let start = crate::topology::edge::start_vertex(&b, e).unwrap().unwrap();
        let other = crate::topology::edge::end_vertex(&b, e).unwrap().unwrap();
        let (edge, start_h, other_h) = (
            CacheObject::Edge(e),
            CacheObject::Vertex(start),
            CacheObject::Vertex(other),
        );
        let dom = crate::topology::edge::interval(&b, e).unwrap();
        let edge_curve = crate::topology::edge::curve(&b, e).unwrap().unwrap();
        let p0 = edge_curve.evaluate_point(&k, dom.min()).unwrap();
        let p1 = edge_curve.evaluate_point(&k, dom.max()).unwrap();
        let vertex_point = b.vertex(start).unwrap().point;
        assert!(p0.distance(vertex_point) < 1e-12);
        // a unit vector square to the (axis-aligned) edge
        let along = (p1 - p0) * (1.0 / p0.distance(p1));
        let across = match along.cross(Vec3::new(0.0, 0.0, 1.0)) {
            c if c.length() > 0.5 => c,
            _ => along.cross(Vec3::new(1.0, 0.0, 0.0)),
        };
        let curve = CacheObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        let plane = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
        ));
        // the face query's passes (the vertex drops when `drops`, then the edge hit's
        // insertion); the boundary the hit makes at the crossing, and the hit's edge parameter
        let classify = |named: Option<(CacheObject, f64)>, d: f64, drops: bool| {
            let s = dom.min() + d / p0.distance(p1) * dom.length();
            let crossing = edge_curve.evaluate_point(&k, s).unwrap();
            assert!((crossing.distance(vertex_point) - d).abs() < 1e-12);
            let g = BoxEdge {
                b: &b,
                curve: Curve::from(Line::from_points(
                    crossing - across * 0.5,
                    crossing + across * 0.5,
                    3,
                )),
                zone: T,
            };
            let ivl = Extent1d::from_min_max(0.0, 1.0);
            let mut cc = CurveClassification::with_curve_interval(&k, curve, ivl, T);
            cc.set_vertex_zone(named).unwrap();
            if drops {
                cc.intersect_vertices(&k, &g, &[start_h, other_h], &plane, false, true)
                    .unwrap();
            }
            let mut sol = Solution::new();
            sol.solution_type = SolutionType::SingleValue;
            sol.objects[0] = Some(curve);
            sol.objects[1] = Some(edge);
            *sol.start.param_mut(0).unwrap() = 0.5;
            *sol.start.param_mut(1).unwrap() = s;
            let tol = xsect_tol_3d_from_zones(&k, T, T);
            insert_solutions(&k, &g, &mut cc, &mut [sol], edge, Some(tol)).unwrap();
            assert_eq!(cc.src_zone_tol_3d(), T);
            assert_eq!(cc.vertex_zone(), named);
            assert_eq!(cc.size(), 2);
            let (end, next) = (cc.at(0).unwrap().end, cc.at(1).unwrap().start);
            assert_eq!(end.point_class(), next.point_class());
            assert_eq!(end.object(), next.object());
            (end, s)
        };

        let named = Some((start_h, T / 4.0));
        let (hit, s) = classify(named, 1.5 * T, true);
        assert_eq!(hit.point_class(), PointClassType::Edge);
        assert_eq!(hit.object(), Some(edge));
        assert!((hit.t_param() - s).abs() < 1e-15);
        assert_eq!(hit.src_zone_tol_3d(), T);
        for zone in [None, Some((other_h, T / 4.0))] {
            let (hit, _) = classify(zone, 1.5 * T, false);
            assert_eq!(hit.vertex_object(), Some(start_h), "{zone:?}");
        }
        assert_eq!(classify(named, T, false).0.vertex_object(), Some(start_h));
    }

    /// A vertex zone bounds a hit on the vertex it names by the curve's own distance to that
    /// vertex, as it bounds the vertex's drop. A box edge, its vertices and the curve have
    /// zone T; the straight curve passes the edge's start vertex `d` beyond it, square to
    /// the edge and without crossing it, and the hit is the edge's end there, found within
    /// the curve's 2 T: its edge point is the vertex itself, whatever `d`. Naming the start
    /// vertex with T / 4 (1.25 T), at d = 1.5 T the hit is no contact, of the vertex or of
    /// the edge. With no vertex zone or one naming the other vertex it snaps to the start
    /// vertex (2 T), and at d = T it snaps to the named vertex. The classification keeps its
    /// zones.
    #[test]
    fn a_vertex_zone_bounds_a_hit_on_the_vertex_it_names_by_the_curves_own_distance() {
        use crate::topology::brep_cache::CacheObject;

        const T: f64 = 1e-5;

        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let start = crate::topology::edge::start_vertex(&b, e).unwrap().unwrap();
        let other = crate::topology::edge::end_vertex(&b, e).unwrap().unwrap();
        let (edge, start_h, other_h) = (
            CacheObject::Edge(e),
            CacheObject::Vertex(start),
            CacheObject::Vertex(other),
        );
        let dom = crate::topology::edge::interval(&b, e).unwrap();
        let edge_curve = crate::topology::edge::curve(&b, e).unwrap().unwrap();
        let p0 = edge_curve.evaluate_point(&k, dom.min()).unwrap();
        let p1 = edge_curve.evaluate_point(&k, dom.max()).unwrap();
        let vertex_point = b.vertex(start).unwrap().point;
        assert!(p0.distance(vertex_point) < 1e-12);
        // a unit vector square to the (axis-aligned) edge
        let along = (p1 - p0) * (1.0 / p0.distance(p1));
        let across = match along.cross(Vec3::new(0.0, 0.0, 1.0)) {
            c if c.length() > 0.5 => c,
            _ => along.cross(Vec3::new(1.0, 0.0, 0.0)),
        };
        let curve = CacheObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        // the insertion of the hit at the edge's start for the curve passing `d` beyond the
        // start vertex: the boundary it makes there, none when it is no contact
        let pass = |named: Option<(CacheObject, f64)>, d: f64| {
            let nearest = vertex_point - along * d;
            let g = BoxEdge {
                b: &b,
                curve: Curve::from(Line::from_points(
                    nearest - across * 0.5,
                    nearest + across * 0.5,
                    3,
                )),
                zone: T,
            };
            let passing = g.curve.evaluate_point(&k, 0.5).unwrap();
            assert!(
                (passing.distance(vertex_point) - d).abs() < 1e-12,
                "fixture: the curve passes the vertex {d} from it, at its middle"
            );
            let ivl = Extent1d::from_min_max(0.0, 1.0);
            let mut cc = CurveClassification::with_curve_interval(&k, curve, ivl, T);
            cc.set_vertex_zone(named).unwrap();
            let mut sol = Solution::new();
            sol.solution_type = SolutionType::SingleValue;
            sol.objects[0] = Some(curve);
            sol.objects[1] = Some(edge);
            *sol.start.param_mut(0).unwrap() = 0.5;
            *sol.start.param_mut(1).unwrap() = dom.min();
            sol.start.solution_value = d;
            let tol = xsect_tol_3d_from_zones(&k, T, T);
            insert_solutions(&k, &g, &mut cc, &mut [sol], edge, Some(tol)).unwrap();
            assert_eq!(cc.src_zone_tol_3d(), T);
            assert_eq!(cc.vertex_zone(), named);
            if cc.size() == 1 {
                let whole = cc.at(0).unwrap();
                assert_eq!(whole.start.point_class(), PointClassType::Unknown);
                assert_eq!(whole.end.point_class(), PointClassType::Unknown);
                return None;
            }
            assert_eq!(cc.size(), 2);
            let (end, next) = (cc.at(0).unwrap().end, cc.at(1).unwrap().start);
            assert_eq!(end.point_class(), next.point_class());
            assert_eq!(end.object(), next.object());
            Some(end)
        };

        let named = Some((start_h, T / 4.0));
        // the probe: the named vertex, passed 1.5 T from it, takes no contact through the
        // end of its edge, and the edge none on the vertex
        assert!(pass(named, 1.5 * T).is_none());
        // controls: the curve's zone meets the vertex there, with no vertex zone and with
        // one naming the edge's other vertex; the named zone does at T
        for zone in [None, Some((other_h, T / 4.0))] {
            let hit = pass(zone, 1.5 * T).expect("the curve's zone meets the vertex");
            assert_eq!(hit.vertex_object(), Some(start_h), "{zone:?}");
        }
        let hit = pass(named, T).expect("the named zone meets the vertex");
        assert_eq!(hit.vertex_object(), Some(start_h));
    }

    /// A vertex zone decides whether the vertex it names is met, not the zone the met point
    /// keeps. The curve (zone 4e-5) passes through a vertex at its middle: named at 1e-5,
    /// and not named (the control), the vertex is met there, the curve's point at the
    /// boundary is the vertex's, both sides keep the curve's 4e-5, and merging the boundary
    /// into the vertex (zone 1e-5) grows the vertex to 4e-5. The named zone still refuses a
    /// vertex 2e-5 off the curve. The classification keeps its zones.
    #[test]
    fn a_met_named_vertex_keeps_the_curves_zone_for_its_merge() {
        const CURVE: f64 = 4e-5;
        const NAMED: f64 = 1e-5;

        let mut k = Kernel::default();
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
        ));
        // the drops of the vertex `gap` off the curve's middle: the fixture, the result
        let met = |k: &Kernel, named: Option<(VertexTestObject, f64)>, gap: f64| {
            let point = Vec3::new(0.5, gap, 0.0);
            let mut body = Brep::new();
            body.set_tolerance(NAMED);
            let vertex = body.add_vertex(point).unwrap();
            let g = VertexGeometry {
                curve: geometry().0,
                point: Some(point),
                gap_calls: core::cell::Cell::new(0),
                body_vertex: Some((body, vertex)),
            };
            let mut cc = vertex_classification(k);
            cc.set_size(k, 1).unwrap();
            cc.at_mut(0)
                .unwrap()
                .set_interval(&Extent1d::from_min_max(0.0, 1.0));
            cc.set_src_zone_tol_3d(CURVE);
            cc.set_vertex_zone(named).unwrap();
            cc.intersect_vertices(k, &g, &[VertexTestObject::Vertex], &surface, false, true)
                .unwrap();
            assert_eq!(cc.src_zone_tol_3d(), CURVE);
            assert!(cc.vertex_zone() == named);
            (g, cc)
        };

        let named = Some((VertexTestObject::Vertex, NAMED));
        // the named zone selects: a vertex 2e-5 off is no contact
        assert_eq!(met(&k, named, 2e-5).1.size(), 1);
        for zone in [named, None] {
            let label = if zone.is_some() { "named" } else { "control" };
            let (mut g, cc) = met(&k, zone, 0.0);
            assert_eq!(cc.size(), 2, "{label}");
            let (end, next) = (cc.at(0).unwrap().end, cc.at(1).unwrap().start);
            for pc in [end, next] {
                assert_eq!(pc.point_class(), PointClassType::Vertex, "{label}");
                assert!(pc.object() == Some(VertexTestObject::Vertex), "{label}");
                assert_eq!(pc.src_zone_tol_3d(), CURVE, "{label}");
            }
            let at = g
                .curve
                .evaluate_point(&k, cc.at(0).unwrap().interval().max())
                .unwrap();
            let vertex_point = end.find_obj_point_3d(&k, &g).unwrap();
            assert!(at.distance(vertex_point) < 1e-12, "{label}: {at:?}");

            // downstream: the vertex merge covers the zone the boundary keeps
            let (body, vertex) = g.body_vertex.as_mut().unwrap();
            crate::topology::vertex::set_tolerance(body, *vertex, NAMED, false, true).unwrap();
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attributes = crate::geom::attribute::AttributeStore::default();
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &crate::topology::loopuse::notify_ref,
            };
            let mut merged = end;
            merged
                .merge_into_brep(
                    &mut k,
                    at,
                    crate::intersect::point_class::BrepMerge {
                        brep: &mut *body,
                        target: EntityRef::Vertex(*vertex),
                        handle: &|_| VertexTestObject::Vertex,
                        notifications: &mut env,
                        curve_ref: &|_, kind| crate::geom::object::ObjectRef {
                            type_code: kind,
                            key: crate::geom::attribute::ObjectKey(0),
                        },
                    },
                )
                .unwrap();
            assert_eq!(
                crate::topology::vertex::tolerance(body, *vertex).unwrap(),
                CURVE,
                "{label}"
            );
        }
    }

    /// An edge hit snapped to the vertex a vertex zone names keeps the curve's zone, as one
    /// snapped with no vertex zone does. A box edge, its vertices and the curve have zone
    /// T; the curve crosses the edge square at `d` from its start vertex. Named at T / 4
    /// (1.25 T), and not named (the control), the hit at d = T snaps to the start vertex,
    /// the curve's point at the boundary is T from it, and both sides keep T. Named, the hit
    /// at d = 1.5 T stays an edge contact at the crossing. The classification keeps its
    /// zones.
    #[test]
    fn an_edge_hit_snapped_to_the_named_vertex_keeps_the_curves_zone() {
        use crate::topology::brep_cache::CacheObject;

        const T: f64 = 1e-5;

        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let start = crate::topology::edge::start_vertex(&b, e).unwrap().unwrap();
        let (edge, start_h) = (CacheObject::Edge(e), CacheObject::Vertex(start));
        let dom = crate::topology::edge::interval(&b, e).unwrap();
        let edge_curve = crate::topology::edge::curve(&b, e).unwrap().unwrap();
        let p0 = edge_curve.evaluate_point(&k, dom.min()).unwrap();
        let p1 = edge_curve.evaluate_point(&k, dom.max()).unwrap();
        let along = (p1 - p0) * (1.0 / p0.distance(p1));
        let across = match along.cross(Vec3::new(0.0, 0.0, 1.0)) {
            c if c.length() > 0.5 => c,
            _ => along.cross(Vec3::new(1.0, 0.0, 0.0)),
        };
        let curve = CacheObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        // the boundary the hit `d` from the start vertex makes, its object's point and the
        // curve's point there
        let hit = |named: Option<(CacheObject, f64)>, d: f64| {
            let s = dom.min() + d / p0.distance(p1) * dom.length();
            let crossing = edge_curve.evaluate_point(&k, s).unwrap();
            let g = BoxEdge {
                b: &b,
                curve: Curve::from(Line::from_points(
                    crossing - across * 0.5,
                    crossing + across * 0.5,
                    3,
                )),
                zone: T,
            };
            let ivl = Extent1d::from_min_max(0.0, 1.0);
            let mut cc = CurveClassification::with_curve_interval(&k, curve, ivl, T);
            cc.set_vertex_zone(named).unwrap();
            let mut sol = Solution::new();
            sol.solution_type = SolutionType::SingleValue;
            sol.objects[0] = Some(curve);
            sol.objects[1] = Some(edge);
            *sol.start.param_mut(0).unwrap() = 0.5;
            *sol.start.param_mut(1).unwrap() = s;
            let tol = xsect_tol_3d_from_zones(&k, T, T);
            insert_solutions(&k, &g, &mut cc, &mut [sol], edge, Some(tol)).unwrap();
            assert_eq!(cc.src_zone_tol_3d(), T);
            assert_eq!(cc.vertex_zone(), named);
            assert_eq!(cc.size(), 2);
            let (end, next) = (cc.at(0).unwrap().end, cc.at(1).unwrap().start);
            assert_eq!(end.point_class(), next.point_class());
            assert_eq!(end.object(), next.object());
            assert_eq!(end.src_zone_tol_3d(), next.src_zone_tol_3d());
            let at = g
                .curve
                .evaluate_point(&k, cc.at(0).unwrap().interval().max())
                .unwrap();
            assert!(at.distance(crossing) < 1e-12, "{at:?}");
            (end, end.find_obj_point_3d(&k, &g).unwrap(), at)
        };

        let named = Some((start_h, T / 4.0));
        for zone in [named, None] {
            let (end, object_point, at) = hit(zone, T);
            assert_eq!(end.vertex_object(), Some(start_h), "{zone:?}");
            assert_eq!(end.src_zone_tol_3d(), T, "{zone:?}");
            assert!((at.distance(object_point) - T).abs() < 1e-12, "{zone:?}");
        }
        let (end, object_point, at) = hit(named, 1.5 * T);
        assert_eq!(end.point_class(), PointClassType::Edge);
        assert_eq!(end.object(), Some(edge));
        assert_eq!(end.src_zone_tol_3d(), T);
        assert!(at.distance(object_point) < 1e-12);
    }

    /// The insertion of a hit on box edge `e` near its vertex at `at_end` (else its start),
    /// every topology zone and the curve's T = 1e-5, within the curve's 2 T. The straight
    /// curve, square to the edge and to the hit's gap, passes `a` along the edge from that
    /// vertex and `g` off it; for `a <= 0` the hit is on the vertex, the end of the edge's
    /// trimmed interval, and the curve `-a` beyond it. With `composite` the curve is a
    /// composite of that line, which has no evaluation of its own. `named` is the vertex's
    /// zone. The boundary the hit makes (none when it is no contact), the hit's edge
    /// parameter and the vertex.
    fn skew_hit(
        k: &Kernel,
        b: &Brep,
        e: crate::topology::EdgeId,
        at_end: bool,
        named: Option<f64>,
        (a, g): (f64, f64),
        composite: bool,
    ) -> (Option<PointClassification<BoxObject>>, f64, BoxObject) {
        use crate::curve::composite_curve::p1::CompositeCurve;
        use crate::topology::edge;

        const T: f64 = 1e-5;
        let dom = edge::interval(b, e).unwrap();
        let edge_curve = edge::curve(b, e).unwrap().unwrap();
        let p0 = edge_curve.evaluate_point(k, dom.min()).unwrap();
        let p1 = edge_curve.evaluate_point(k, dom.max()).unwrap();
        let length = p0.distance(p1);
        let along = (p1 - p0) * (1.0 / length);
        let across = match along.cross(Vec3::new(0.0, 0.0, 1.0)) {
            c if c.length() > 0.5 => c,
            _ => along.cross(Vec3::new(1.0, 0.0, 0.0)),
        };
        let vertex = if at_end {
            edge::end_vertex(b, e)
        } else {
            edge::start_vertex(b, e)
        };
        let vertex = vertex.unwrap().unwrap();
        let vertex_point = b.vertex(vertex).unwrap().point;
        let step = a.max(0.0) / length * dom.length();
        let (s, inward) = if at_end {
            (dom.max() - step, along * -1.0)
        } else {
            (dom.min() + step, along)
        };
        let on_edge = edge_curve.evaluate_point(k, s).unwrap();
        assert!(
            (on_edge.distance(vertex_point) - a.max(0.0)).abs() < 1e-12,
            "fixture: the hit's edge point is {a} along the edge from the vertex"
        );
        let passing = vertex_point + inward * a + across * g;
        let skew = along.cross(across);
        let line = Curve::from(Line::from_points(
            passing - skew * 0.5,
            passing + skew * 0.5,
            3,
        ));
        let source = if composite {
            let joined = CompositeCurve::with_curves(3, vec![line], false, None, None);
            Curve::from(joined.unwrap())
        } else {
            line
        };
        let geo = BoxEdge {
            b,
            curve: source,
            zone: T,
        };
        let curve = BoxObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        let (edge, vertex) = (BoxObject::Edge(e), BoxObject::Vertex(vertex));
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        let mut cc = CurveClassification::with_curve_interval(k, curve, ivl, T);
        let named = named.map(|zone| (vertex, zone));
        cc.set_vertex_zone(named).unwrap();
        let mut sol = Solution::new();
        sol.solution_type = SolutionType::SingleValue;
        sol.objects[0] = Some(curve);
        sol.objects[1] = Some(edge);
        *sol.start.param_mut(0).unwrap() = 0.5;
        *sol.start.param_mut(1).unwrap() = s;
        sol.start.solution_value = passing.distance(on_edge);
        let tol = xsect_tol_3d_from_zones(k, T, T);
        insert_solutions(k, &geo, &mut cc, &mut [sol], edge, Some(tol)).unwrap();
        assert_eq!(cc.src_zone_tol_3d(), T);
        assert_eq!(cc.vertex_zone(), named);
        if cc.size() == 1 {
            let whole = cc.at(0).unwrap();
            assert_eq!(whole.start.point_class(), PointClassType::Unknown);
            assert_eq!(whole.end.point_class(), PointClassType::Unknown);
            return (None, s, vertex);
        }
        assert_eq!(cc.size(), 2);
        let (end, next) = (cc.at(0).unwrap().end, cc.at(1).unwrap().start);
        assert_eq!(end.point_class(), next.point_class());
        assert_eq!(end.object(), next.object());
        (Some(end), s, vertex)
    }

    /// A hit inside an edge, in the band where the snap looks at the edge's vertex, is the
    /// edge's contact when the vertex the classification names refuses the snap. Naming
    /// the vertex at either end of a box edge with T / 4 (1.25 T, the curve's 2 T), the
    /// curve passing 1.1 T along the edge from it and 0.8 T off it: the hit's edge point is
    /// within 1.25 T of the vertex, the curve's about 1.36 T off it, and the hit was
    /// dropped. It is the edge's contact at its own parameter, in the curve's zone.
    /// Controls: with no vertex zone it snaps to the vertex (2 T); 0.5 T along (0.94 T) it
    /// snaps to the named vertex; and on the vertex itself, the end of the edge's trimmed
    /// interval, the curve 1.5 T beyond it, it is still no contact.
    #[test]
    fn a_hit_inside_the_edge_by_the_vertex_a_zone_names_is_the_edges_contact() {
        const T: f64 = 1e-5;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let named = Some(T / 4.0);
        for at_end in [false, true] {
            let (hit, s, _) = skew_hit(&k, &b, e, at_end, named, (1.1 * T, 0.8 * T), false);
            let hit = hit.expect("the edge's contact");
            assert_eq!(hit.point_class(), PointClassType::Edge, "at_end {at_end}");
            assert_eq!(hit.object(), Some(BoxObject::Edge(e)), "at_end {at_end}");
            assert!((hit.t_param() - s).abs() < 1e-15, "at_end {at_end}");
            assert_eq!(hit.src_zone_tol_3d(), T);
            let (hit, _, vertex) = skew_hit(&k, &b, e, at_end, None, (1.1 * T, 0.8 * T), false);
            let hit = hit.expect("the curve's zone meets the vertex");
            assert_eq!(hit.vertex_object(), Some(vertex), "at_end {at_end}");
            let (hit, _, vertex) = skew_hit(&k, &b, e, at_end, named, (0.5 * T, 0.8 * T), false);
            let hit = hit.expect("the named zone meets the vertex");
            assert_eq!(hit.vertex_object(), Some(vertex), "at_end {at_end}");
            let (hit, _, _) = skew_hit(&k, &b, e, at_end, named, (-1.5 * T, 0.0), false);
            assert!(hit.is_none(), "at_end {at_end}");
        }
    }

    /// A point of the curve the snap cannot evaluate is no proof that the curve meets the
    /// vertex the classification names. It was taken as the sentinel point by the origin,
    /// so a hit on the box's corner there snapped to that corner however far off the curve
    /// passed. A composite of the line (no evaluation of its own) passing T or 1.5 T beyond
    /// the named corner, at the end of an edge there, is no contact; the line itself snaps
    /// to the corner at T and is no contact at 1.5 T.
    #[test]
    fn an_unevaluated_curve_point_never_snaps_a_hit_to_the_vertex_a_zone_names() {
        use crate::topology::edge::{end_vertex, start_vertex};

        const T: f64 = 1e-5;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let at_origin = |v: Option<crate::topology::VertexId>| {
            b.vertex(v.unwrap()).unwrap().point.distance(Point3::ZERO) < 1e-12
        };
        let (e, at_end) = b
            .edges()
            .ids()
            .find_map(|e| {
                if at_origin(start_vertex(&b, e).unwrap()) {
                    Some((e, false))
                } else if at_origin(end_vertex(&b, e).unwrap()) {
                    Some((e, true))
                } else {
                    None
                }
            })
            .expect("fixture: an edge at the corner on the origin");
        let named = Some(T / 4.0);
        for d in [T, 1.5 * T] {
            let (hit, _, _) = skew_hit(&k, &b, e, at_end, named, (-d, 0.0), true);
            assert!(hit.is_none(), "composite, {d}");
        }
        let (hit, _, vertex) = skew_hit(&k, &b, e, at_end, named, (-T, 0.0), false);
        let hit = hit.expect("the named zone meets the corner");
        assert_eq!(hit.vertex_object(), Some(vertex));
        let (hit, _, _) = skew_hit(&k, &b, e, at_end, named, (-1.5 * T, 0.0), false);
        assert!(hit.is_none());
    }

    /// A vertex zone bounds a hit past the end of an edge at the vertex it names as it bounds
    /// a hit at that end. A box edge, its vertices and the curve have zone T; the straight
    /// curve crosses the edge's line square `d` beyond the vertex at either end, and the
    /// line/line intersector reports the hit where the lines cross, past the edge's
    /// interval. Naming that vertex with T / 4 (1.25 T), at d = 1.5 T the hit is no contact;
    /// it was kept as a contact of the edge off its interval, which the merge cannot split.
    /// With no vertex zone, or one naming the other vertex, it snaps to the vertex (2 T),
    /// and at d = T to the named vertex. No boundary is an edge contact off the edge.
    #[test]
    fn a_vertex_zone_bounds_a_hit_past_the_end_of_an_edge_at_the_vertex_it_names() {
        use crate::topology::edge;

        const T: f64 = 1e-5;
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let dom = edge::interval(&b, e).unwrap();
        let edge_curve = edge::curve(&b, e).unwrap().unwrap();
        let CurveKind::Line(edge_line) = edge_curve.kind() else {
            panic!("fixture: a box edge is a line");
        };
        let ends = [edge::start_vertex(&b, e), edge::end_vertex(&b, e)]
            .map(|v| BoxObject::Vertex(v.unwrap().unwrap()));
        let p0 = edge_curve.evaluate_point(&k, dom.min()).unwrap();
        let p1 = edge_curve.evaluate_point(&k, dom.max()).unwrap();
        let along = (p1 - p0) * (1.0 / p0.distance(p1));
        let across = match along.cross(Vec3::new(0.0, 0.0, 1.0)) {
            c if c.length() > 0.5 => c,
            _ => along.cross(Vec3::new(1.0, 0.0, 0.0)),
        };
        let curve = BoxObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        let (edge_h, ivl) = (BoxObject::Edge(e), Extent1d::from_min_max(0.0, 1.0));
        let tol = xsect_tol_3d_from_zones(&k, T, T);
        // the intersector's hit for the curve crossing the edge's line `d` beyond its end
        // `end` (0 its start), inserted naming `named`: the boundary it makes, none when it
        // is no contact
        let cross = |end: usize, named: Option<BoxObject>, d: f64| {
            let crossing = if end == 0 {
                p0 - along * d
            } else {
                p1 + along * d
            };
            let line = Line::from_points(crossing - across * 0.5, crossing + across * 0.5, 3);
            let mut hits = line
                .intersect_with_line(&ivl, edge_line, &dom, tol, Some(curve), Some(edge_h))
                .unwrap()
                .solutions;
            assert_eq!(hits.len(), 1, "fixture: the curve meets the edge's line");
            let past = !dom.contains_value(hits[0].start.param(1).unwrap(), 0.0);
            assert!(
                past && hits[0].start.solution_value < 1e-12,
                "fixture: the hit is where the lines cross, past the edge's end"
            );
            let g = BoxEdge {
                b: &b,
                curve: Curve::from(line),
                zone: T,
            };
            let mut cc = CurveClassification::with_curve_interval(&k, curve, ivl, T);
            cc.set_vertex_zone(named.map(|v| (v, T / 4.0))).unwrap();
            insert_solutions(&k, &g, &mut cc, &mut hits, edge_h, Some(tol)).unwrap();
            assert_eq!(cc.src_zone_tol_3d(), T);
            if cc.size() == 1 {
                return None;
            }
            assert_eq!(cc.size(), 2);
            let hit = cc.at(0).unwrap().end;
            // downstream: what the merge splits is on the edge
            let on_edge = dom.contains_value(hit.t_param(), 0.0);
            assert!(
                hit.point_class() != PointClassType::Edge || on_edge,
                "{end} {d}"
            );
            Some(hit)
        };

        for end in 0..2 {
            let (vertex, other) = (ends[end], ends[1 - end]);
            // the probe: past the named vertex's zone the hit is no contact
            assert!(cross(end, Some(vertex), 1.5 * T).is_none(), "end {end}");
            // controls: the curve's zone meets the vertex there, with no vertex zone and with
            // one naming the edge's other vertex; the named zone does at T
            for named in [None, Some(other)] {
                let hit = cross(end, named, 1.5 * T).expect("the curve's zone meets the vertex");
                assert_eq!(hit.vertex_object(), Some(vertex), "end {end}");
            }
            let hit = cross(end, Some(vertex), T).expect("the named zone meets the vertex");
            assert_eq!(hit.vertex_object(), Some(vertex), "end {end}");
        }
    }

    #[test]
    fn unresolved_vertex_point_is_invalid_input() {
        let k = Kernel::default();
        let g = VertexGeometry {
            curve: geometry().0,
            point: None,
            gap_calls: core::cell::Cell::new(0),
            body_vertex: None,
        };
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0., 0., 1.),
        ));
        let result = vertex_classification(&k).intersect_vertices(
            &k,
            &g,
            &[VertexTestObject::Vertex],
            &surface,
            false,
            true,
        );
        assert!(matches!(result, Err(SolidError::InvalidInput { .. })));
        assert_eq!(g.gap_calls.get(), 0);
    }

    #[test]
    fn large_gap_adapter_is_only_required_when_a_face_exists() {
        use crate::geom::assert_array::labels::FACE_TYPE;
        use crate::geom::attribute::ObjectKey;
        use crate::geom::object::{ObjectRef, OBJECT_TYPE};

        let k = Kernel::default();
        for face_mode in 0..4 {
            let g = VertexGeometry {
                curve: geometry().0,
                // The vertex is far from the curve, so the ordinary limited solve
                // produces no intersection after the adapter preconditions pass.
                point: Some(Vec3::new(0., 10., 0.)),
                gap_calls: core::cell::Cell::new(0),
                body_vertex: None,
            };
            let mut cc = vertex_classification(&k);
            let mut surface = Surface::from(crate::surface::plane::Plane::from_normal(
                Vec3::ZERO,
                Vec3::new(0., 0., 1.),
            ));
            if face_mode == 1 {
                cc.set_face(Some(VertexTestObject::Face));
            } else if face_mode >= 2 {
                surface.set_owner(Some(ObjectRef {
                    type_code: if face_mode == 2 {
                        FACE_TYPE
                    } else {
                        OBJECT_TYPE
                    },
                    key: ObjectKey(1),
                }));
            }
            let result =
                cc.intersect_vertices(&k, &g, &[VertexTestObject::Vertex], &surface, true, true);
            if face_mode == 1 || face_mode == 2 {
                assert!(matches!(result, Err(SolidError::InvalidInput { .. })));
                assert_eq!(g.gap_calls.get(), 1);
            } else {
                assert!(result.is_ok());
                assert_eq!(g.gap_calls.get(), 0);
            }
        }
    }

    #[test]
    fn no_face_large_gap_keeps_default_cutoff() {
        let mut k = Kernel::default();
        let g = VertexGeometry {
            curve: geometry().0,
            point: None,
            gap_calls: core::cell::Cell::new(0),
            body_vertex: None,
        };
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0., 0., 1.),
        ));
        let ordinary = 1e-5;
        let cutoff = vertex_big_gap_tolerance(
            &k,
            &g,
            VertexTestObject::Vertex,
            &surface,
            None,
            true,
            ordinary,
        )
        .unwrap();
        assert_eq!(cutoff, 2e-5);
        assert!(1.5e-5 > ordinary && 1.5e-5 < cutoff);
        assert!(2.5e-5 > cutoff);
        assert_eq!(
            vertex_big_gap_tolerance(
                &k,
                &g,
                VertexTestObject::Vertex,
                &surface,
                None,
                false,
                ordinary,
            )
            .unwrap(),
            ordinary
        );
        k.tolerances.zone_tol_3d = 4e-5;
        assert_eq!(
            vertex_big_gap_tolerance(
                &k,
                &g,
                VertexTestObject::Vertex,
                &surface,
                None,
                true,
                ordinary,
            )
            .unwrap(),
            8e-5
        );
        assert_eq!(g.gap_calls.get(), 0);
    }

    #[test]
    fn read_only_edits_defer_to_the_mutable_owning_context() {
        let g = geometry();
        let mut access = ReadOnly(&g);
        for e in [
            access.set_vertex_tolerance(H, 1e-3).unwrap_err(),
            access.curve_mut(H).map(|_| ()).unwrap_err(),
            access.delete_uv_trim_curve(H).unwrap_err(),
        ] {
            assert!(
                matches!(
                    e,
                    SolidError::Unported {
                        unit: "topology.brep_p1",
                        ..
                    }
                ),
                "{e:?}"
            );
        }
    }

    #[test]
    fn paired_classification_lengths_fail_before_mutation() {
        let k = Kernel::default();
        let g = geometry();
        for other_count in [1, 3] {
            let mut cc = classification(&k, 2);
            let mut other = classification(&k, other_count);
            let before = cc.intervals().to_vec();
            let other_before = other.intervals().to_vec();
            assert!(matches!(
                cc.merge_classifications(&k, &g, &mut other, true),
                Err(ref e) if e.intersect_failure()
                    == Some(&IntersectFailure::IntervalCountsDiffer {
                        this: 2,
                        other: other_count,
                    })
                    && e.sm_status() == Some(1001)
            ));
            assert_eq!(cc.intervals(), before);
            assert_eq!(other.intervals(), other_before);
        }
        let mut cc = classification(&k, 2);
        let mut other = classification(&k, 2);
        let (a, b) = cc.merge_classifications(&k, &g, &mut other, false).unwrap();
        assert_eq!(a, MergedTopology::default());
        assert_eq!(b, MergedTopology::default());
    }

    #[test]
    fn collapsed_range_keeps_end_and_unrelated_parameters() {
        let k = &Kernel::default();
        let g = geometry();
        for (ratio, expected) in [(0.79, 0.6e-6), (0.8, 0.55e-6), (1.2, 0.5e-6)] {
            let mut sol = Solution::new();
            sol.solution_type = SolutionType::RangeOfValues;
            sol.objects[0] = Some(H);
            sol.num_objects = 1;
            sol.num_variables = 2;
            *sol.start.param_mut(0).unwrap() = 0.5e-6;
            *sol.end.param_mut(0).unwrap() = 0.6e-6;
            *sol.start.param_mut(1).unwrap() = 0.5e-6;
            *sol.end.param_mut(1).unwrap() = 0.6e-6;
            *sol.start.param_mut(2).unwrap() = 42.;
            sol.start.solution_value = 1.;
            sol.end.solution_value = ratio;
            let end = sol.end;
            collapse_short_range(k, &g, &mut sol, 1e-6).unwrap();
            assert_eq!(sol.solution_type, SolutionType::SingleValue);
            assert_eq!(sol.start.param(0).unwrap(), expected);
            assert_eq!(sol.start.param(2).unwrap(), 42.);
            assert_eq!(sol.end, end);
        }
    }
    #[test]
    fn failed_merge_retains_completed_intervals_in_native_visit_order() {
        for vertices_only in [true, false] {
            let k = Kernel::default();
            let mut cc = classification(&k, 3);
            for j in 0..3 {
                cc.at_mut(j)
                    .unwrap()
                    .start
                    .set_class_object(PointClassType::Curve, Some(H));
            }
            let mut visited = Vec::new();
            let failure = cc
                .merge_intervals_using(vertices_only, |_, index, vertex_pass| {
                    visited.push((index, vertex_pass));
                    if index == 1 && (vertices_only || !vertex_pass) {
                        return Err(SolidError::sm_err(OP));
                    }
                    Ok(MergedTopology {
                        faces: vec![H],
                        edges: vec![H, H],
                        vertices: vec![H, H, H],
                    })
                })
                .unwrap_err();
            let completed = if vertices_only { 1 } else { 4 };
            assert!(matches!(
                failure.error,
                SolidError::Upstream { code: 1001, .. }
            ));
            assert_eq!(failure.merged.faces.len(), completed);
            assert_eq!(failure.merged.edges.len(), 2 * completed);
            assert_eq!(failure.merged.vertices.len(), 3 * completed);
            let mut expected = vec![(0, true), (1, true)];
            if !vertices_only {
                expected = vec![(0, true), (1, true), (2, true), (0, false), (1, false)];
            }
            assert_eq!(visited, expected);
        }
    }

    /// Handles of [`a_kept_curve_cache_intersects_vertices_as_fresh_caches`].
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum V {
        Curve,
        Vertex(usize),
        Surface1,
        Surface2,
    }
    impl ClassObject for V {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Curve => ClassObjectKind::Curve,
                Self::Vertex(_) => ClassObjectKind::Vertex,
                Self::Surface1 | Self::Surface2 => ClassObjectKind::Surface,
            }
        }
    }
    struct Vertices {
        curve: Curve,
        points: Vec<Point3>,
        surfaces: [Surface; 2],
    }
    impl ClassGeometry<V> for Vertices {
        fn curve(&self, o: V) -> Option<&Curve> {
            (o == V::Curve).then_some(&self.curve)
        }
        fn surface(&self, o: V) -> Option<&Surface> {
            match o {
                V::Surface1 => self.surfaces.first(),
                V::Surface2 => self.surfaces.get(1),
                _ => None,
            }
        }
        fn volume(&self, _: V) -> Option<&Volume> {
            None
        }
        fn point(&self, _: V) -> Option<Point3> {
            None
        }
        fn classification_vertex_point(&self, o: V) -> Option<Point3> {
            match o {
                V::Vertex(i) => self.points.get(i).copied(),
                _ => None,
            }
        }
        fn topology_zone_tol_3d(&self, _: V) -> Option<f64> {
            Some(1e-4)
        }
        fn vertex_face_gap(&self, _: V, _: &Surface, _: Option<V>) -> Option<f64> {
            None
        }
    }

    /// The classification curve's cache kept across the vertex drops (dropped when a
    /// vertex enters the surf/surf/surf refinement, which may edit the curve) classifies
    /// the vertices as a fresh cache for each drop does.
    #[test]
    fn a_kept_curve_cache_intersects_vertices_as_fresh_caches() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;
        use crate::surface::plane::Plane;

        let k = Kernel::default();
        // a planar cubic B-spline in z = 0 (not analytic, so the drops read the cache)
        let pts = [[0.0, 0.0], [1.0, 2.0], [3.0, -1.0], [4.0, 1.0], [6.0, 0.0]];
        let mut nurb = allocate_nurb_curve(4, 3, 8).unwrap();
        for (d, s) in nurb.cpts_mut().iter_mut().zip(pts) {
            *d = CPoint::new(s[0], s[1], 0.0, NOW);
        }
        nurb.knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]);
        let curve = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
        let on = |t: f64| curve.evaluate_point(&k, t).unwrap();
        // vertex 1 lies 1e-6 off the curve (normal to its plane): one drop point in
        // [LOOSE_CRV_DROP_SIZE, tolerance], so the refinement runs (and the slot is
        // dropped); it is 1e-6 off surface 1 and 5 off surface 2, so the refinement
        // makes no edit. Vertices 0 and 3 miss, vertex 2 lies on the curve.
        let points = vec![
            Vec3::new(-20., 30., 0.),
            on(0.3) + Vec3::new(0., 0., 1e-6),
            on(0.7),
            Vec3::new(40., -30., 0.),
        ];
        let plane = |z: f64| Surface::from(Plane::from_normal(Vec3::new(0., 0., z), Vec3::Z));
        let g = Vertices {
            curve,
            points,
            surfaces: [plane(0.), plane(5.)],
        };
        let face_surface = plane(0.);
        let vertices: Vec<V> = (0..4).map(V::Vertex).collect();

        // vertex 1's drop lies in the refinement band of IntersectVertices: one drop
        // point farther than LOOSE_CRV_DROP_SIZE and within the curve+vertex tolerance
        let ivl = Extent1d::from_min_max(0., 1.);
        let tolerance = xsect_tol_3d_from_zones(&k, 1e-6, 1e-4);
        let band = g
            .curve
            .global_point_solve::<NoObject>(
                &k,
                &ivl,
                SolverOperation::Minimize,
                g.points[1],
                tolerance,
                SolutionRequested::All,
                &crate::curve::curve::p1::GlobalPointSolveOptions {
                    target_distance: Some(0.0),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(band.len(), 1);
        let gap = band.as_slice().first().unwrap().start.solution_value;
        assert!(
            gap > LOOSE_CRV_DROP_SIZE && gap < tolerance,
            "{gap} {tolerance}"
        );

        let classify = |keep: bool| {
            // one unclassified interval over the curve, as the classifiers start
            let mut cc = CurveClassification::with_curve_interval(&k, V::Curve, ivl, 1e-6);
            cc.set_surface1(Some(V::Surface1));
            cc.set_surface2(Some(V::Surface2));
            let r = cc.intersect_vertices_in(
                &k,
                &mut ReadOnly(&g),
                &vertices,
                &face_surface,
                false,
                true,
                keep,
            );
            format!("{r:?} {:?}", cc.intervals())
        };
        let fresh = classify(false);
        assert!(fresh.starts_with("Ok"), "{fresh}");
        // the near and the on-curve vertex are classified (the refinement made no edit)
        assert!(
            fresh.contains("Vertex(1)") && fresh.contains("Vertex(2)"),
            "{fresh}"
        );
        assert_eq!(classify(true), fresh);
    }

    /// The box the vertex drops can reach holds the whole curve where a cubic Bezier's middle
    /// control points lie past its ends on the line through them, rational or not: there
    /// the curve runs past its ends, which the B-spline's own box, taking such a span for a
    /// line, does not reach (#7942).
    #[test]
    fn drop_reach_box_holds_a_cubic_running_past_its_ends() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::CPoint;

        let k = Kernel::default();
        let xs = [0.0, 4.0, -3.0, 1.0];
        for weights in [[1.0; 4], [1.0, 2.0, 0.5, 1.0], [1.0, 0.5, 3.0, 1.0]] {
            for (dy, dz) in [(0.0, 0.0), (1e-9, 0.0), (0.5, 0.25)] {
                let pw = xs
                    .iter()
                    .zip(weights)
                    .enumerate()
                    .map(|(i, (&x, w))| {
                        let (y, z) = if i == 1 || i == 2 {
                            (dy, dz)
                        } else {
                            (0.0, 0.0)
                        };
                        CPoint::new(x * w, y * w, z * w, w)
                    })
                    .collect();
                let nl = NlCurve::new(pw, 3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]).unwrap();
                let spline = BSplineCurve::from_nurb(nl, 3, false);
                let curve = Curve::from(spline.clone());
                let natural = curve.natural_interval();
                let b = drop_reach_box(&k, &curve, &natural).unwrap();
                let (lo, hi) = (b.min(), b.max());
                let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
                for i in 0..=200 {
                    let p = spline.evaluate_point(f64::from(i) / 200.0).unwrap();
                    least = least.min(p.x);
                    most = most.max(p.x);
                    for (v, l, h) in [(p.x, lo.x, hi.x), (p.y, lo.y, hi.y), (p.z, lo.z, hi.z)] {
                        assert!(
                            v >= l - 1e-12 && v <= h + 1e-12,
                            "{p:?} outside {b:?} ({weights:?}, {dy}, {dz})"
                        );
                    }
                }
                // the curve does run past its ends
                assert!(
                    least < -1e-3 || most > 1.0 + 1e-3,
                    "{least} {most} ({weights:?})"
                );
            }
        }
    }

    /// On a trim-boundary classification the classification curve is a 2D UV curve while the
    /// pole vertex lies in 3D world space. `edge_end_vertex_snap` must lift the 2D curve
    /// through the face surface before computing reach and measuring `src_pt.distance(vertex_point)`,
    /// otherwise a valid pole snap is skipped.
    #[test]
    fn edge_end_vertex_snap_lifts_2d_trim_curve_at_sphere_pole() {
        use crate::curve::line::Line;
        use crate::error::EntityRef;
        use crate::geom::solution_array::{Solution, SolutionEnd};
        use crate::intersect::curve_class::p4::ClassificationInit;
        use crate::intersect::point_class::ClassGeometry;
        use crate::primitive::api_primitives::create_sphere;
        use crate::topology::brep_cache::CacheObject;

        struct SphereUvGeom<'a> {
            b: &'a Brep,
            uv: &'a Curve,
        }
        impl ClassGeometry<CacheObject> for SphereUvGeom<'_> {
            fn curve(&self, o: CacheObject) -> Option<&Curve> {
                match o {
                    CacheObject::Other(_) => Some(self.uv),
                    CacheObject::Edge(e) | CacheObject::Curve(e) => {
                        self.b.edge(e).ok()?.curve.as_ref()
                    }
                    _ => None,
                }
            }
            fn surface(&self, o: CacheObject) -> Option<&Surface> {
                match o {
                    CacheObject::Face(f) | CacheObject::Surface(f) => {
                        self.b.face(f).ok()?.surface.as_ref()
                    }
                    _ => None,
                }
            }
            fn volume(&self, _: CacheObject) -> Option<&Volume> {
                None
            }
            fn point(&self, o: CacheObject) -> Option<Point3> {
                match o {
                    CacheObject::Vertex(v) => Some(self.b.vertex(v).ok()?.point),
                    _ => None,
                }
            }
            fn classification_vertex_point(&self, o: CacheObject) -> Option<Point3> {
                self.point(o)
            }
            fn topology_zone_tol_3d(&self, o: CacheObject) -> Option<f64> {
                match o {
                    CacheObject::Vertex(v) => Some(self.b.vertex(v).ok()?.tolerance),
                    CacheObject::Edge(e) => Some(self.b.edge(e).ok()?.tolerance),
                    CacheObject::Face(f) => Some(self.b.face(f).ok()?.tolerance),
                    _ => None,
                }
            }
            fn topology_entity(&self, o: CacheObject) -> Option<(&Brep, EntityRef)> {
                match o {
                    CacheObject::Vertex(v) => Some((self.b, EntityRef::Vertex(v))),
                    CacheObject::Edge(e) => Some((self.b, EntityRef::Edge(e))),
                    CacheObject::Face(f) => Some((self.b, EntityRef::Face(f))),
                    _ => None,
                }
            }
            fn topology_handle(&self, entity: EntityRef) -> Option<CacheObject> {
                match entity {
                    EntityRef::Vertex(v) => Some(CacheObject::Vertex(v)),
                    EntityRef::Edge(e) => Some(CacheObject::Edge(e)),
                    EntityRef::Face(f) => Some(CacheObject::Face(f)),
                    _ => None,
                }
            }
        }

        let mut k = Kernel::default();
        let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
        let face_id = b.faces().ids().next().unwrap();
        let edge_id = b.edges().ids().next().unwrap();
        let start_vtx = crate::topology::edge::start_vertex(&b, edge_id)
            .unwrap()
            .unwrap();
        let face_dom = crate::topology::face::p2::uv_domain(&b, face_id).unwrap();
        let surf = b.face(face_id).unwrap().surface.as_ref().unwrap();
        let vtx_pt = b.vertex(start_vtx).unwrap().point;

        // Pick the UV boundary (v_min or v_max) that evaluates to `start_vtx`'s pole.
        let v_min = face_dom.v_interval().min();
        let v_max = face_dom.v_interval().max();
        let u_min = face_dom.u_interval().min();
        let u_mid = face_dom.u_interval().mid();
        let v_pole = if surf
            .evaluate_point(&k, Point2::new(u_min, v_min))
            .unwrap()
            .distance(vtx_pt)
            < 1e-6
        {
            v_min
        } else {
            v_max
        };
        let v_mid = face_dom.v_interval().mid();
        let uv_curve = Curve::from(Line::from_points(
            Point3::new(u_min, v_pole, 0.0),
            Point3::new(u_mid, v_mid, 0.0),
            2,
        ));
        assert_eq!(uv_curve.dim(), 2);
        // Sanity check: the raw 2D UV coordinate is far from the 3D pole in world space.
        assert!(
            uv_curve.evaluate_point(&k, 0.0).unwrap().distance(vtx_pt) > 1.0,
            "UV point must differ from 3D world-space pole"
        );

        let geom = SphereUvGeom {
            b: &b,
            uv: &uv_curve,
        };
        let curve_handle = CacheObject::Other(crate::geom::object::ObjectRef {
            type_code: Line::TYPE,
            key: crate::geom::attribute::ObjectKey(0),
        });
        let ivl = uv_curve.natural_interval();
        let init = ClassificationInit {
            curve: Some(curve_handle),
            interval: ivl,
            uv_curve: None,
            src_zone_tol_3d: 1e-5,
            opt_data_size: 0,
            is_curve_owned: false,
            is_curve_current: true,
            surface1: None,
            surface2: None,
            uv_curve2: None,
            ti: None,
        };
        let mut cc = CurveClassification::with_curve(&k, &init).unwrap();
        cc.set_face(Some(CacheObject::Face(face_id)));
        let edge_dom = b.edge(edge_id).unwrap().interval;
        let mut sol = Solution::<CacheObject>::default();
        let mut end = SolutionEnd::default();
        end.parameters[0] = ivl.min();
        end.parameters[1] = edge_dom.min();
        sol.start = end;
        sol.objects[0] = Some(curve_handle);
        sol.objects[1] = Some(CacheObject::Edge(edge_id));

        let snapped = edge_end_vertex_snap(
            &k,
            &mut ReadOnly(&geom),
            &mut cc,
            &sol,
            CacheObject::Edge(edge_id),
            1e-5,
            2e-5,
        )
        .unwrap();
        assert!(snapped, "2D trim curve meeting sphere pole must snap");
        let start_pc = cc.at(0).unwrap().start;
        assert_eq!(start_pc.point_class(), PointClassType::Vertex);
        assert_eq!(
            start_pc.vertex_object(),
            Some(CacheObject::Vertex(start_vtx))
        );
    }
}
