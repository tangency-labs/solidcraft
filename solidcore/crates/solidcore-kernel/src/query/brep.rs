//! B-rep bounding boxes and point classification, the polygon decimation attributes,
//! and the checked surface evaluation entry points of `SM_API`.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`,
//! `source/SM_API/src/SmApiSurfaces.cpp`, `source/SMLib/inc/SmPolyDecimate.h`,
//! `source/SMLib/src/SmPolyDecimate.cpp`.
//!
//! | Rust                                         | Upstream                                       |
//! |----------------------------------------------|------------------------------------------------|
//! | [`calculate_bounding_box`], [`BoundingBoxOptions`] | `SmBrep::CalculateBoundingBox`           |
//! | [`calculate_tight_bounding_box`]             | `SmBrep::CalculateTightBoundingBox`            |
//! | [`lock_bounding_box`]                        | `SmBrep::LockBoundingBox`                      |
//! | [`unlock_bounding_box`]                      | `SmBrep::UnLockBoundingBox`                    |
//! | [`BrepQuery::point_3d_classify`]             | `SmBrep::Point3DClassify`                      |
//! | [`BrepQuery::first_face_hit`], [`Ray`], [`FaceRayHit`] | (none: the first face a ray meets, on `SmBrep::RayFire`'s solve) |
//! | [`face_hits`], [`FaceHit`]                   | (none: every face a ray meets, on `SmApiIntersectCurveFace` per face) |
//! | [`BrepQuery`], [`BrepIdentity`]              | the B-rep's `SM_OC_BREP` cache (`CacheMakeOrValidate`) and pointer identities |
//! | [`LazyBrep`]                                 | the `this` of the `const` box methods, which may edit the B-rep |
//! | [`BrepClassifier`]                           | `Point3DClassify` on a B-rep held `const` (its lazily made UV trim curves on a copy) |
//! | [`evaluate_surface_point`]                   | `SmApiEvaluateSurfacePoint`                    |
//! | [`evaluate_surface_normal`]                  | `SmApiEvaluateSurfaceNormal`                   |
//! | [`evaluate_surface_derivatives`]             | `SmApiEvaluateSurfaceDerivatives`              |
//! | [`PolyVertexClass`]                          | `SmPolyVertexClass` (`SmPoly.h`)               |
//! | [`decimate_vertex_attribute`], [`DecimateVertexData`] | `SmDecimateVertexAttr::SmDecimateVertexAttr` (`~` is `Drop`) |
//! | [`DecimateVertexData::make_copy`]            | `SmDecimateVertexAttr::MakeCopy`               |
//! | [`quadric_vertex_attribute`], [`QuadricVertexData`] | `SmQuadricVertexAttr::SmQuadricVertexAttr` (`~` is `Drop`) |
//! | [`Attribute::make_copy`] (data cloned)       | `SmQuadricVertexAttr::MakeCopy`                |
//! | [`quadric_edge_attribute`], [`QuadricEdgeData`] | `SmQuadricEdgeAttr::SmQuadricEdgeAttr` (`~` is `Drop`) |
//! | [`QuadricEdgeData::make_copy`]               | `SmQuadricEdgeAttr::MakeCopy`                  |
//!
//! Deviations:
//! - **Tolerances.** Upstream is built with `SM_USE_OLDTOL`, so the zone tolerance
//!   expansions use `GetTolerance()` of the vertex, edge and face (not
//!   `SmTol::GetZoneTol3d`).
//! - **Locked box.** `m_pLockedBoundingBox` is [`Brep::locked_bounding_box`], an
//!   `Option` instead of a heap pointer.
//! - **`const` boxes that edit.** A tight box classifies points on faces, which may
//!   attach missing UV trim curves and raise edge tolerances (upstream does this to
//!   the B-rep from its `const` methods). [`calculate_bounding_box`] and
//!   [`calculate_tight_bounding_box`] take a [`LazyBrep`]: pass `&mut Brep` for the
//!   upstream behaviour; with `&Brep` the edits are made on a private copy and lost.
//! - **Planar faces.** [`calculate_tight_bounding_box`] does not solve the tight box of a
//!   planar face with an edge curve: that box is the face's vertices and edge boxes, which
//!   the vertex and edge passes have taken, or passed over where an edge's loose box lay
//!   inside. Upstream solves it, and with it each of the face's edges again. A failure
//!   only that second solve of an edge would meet is not met.
//! - **Cone, cylinder and sphere faces.** Nor does it solve the tight box of a cone,
//!   cylinder or sphere face whose edges all have curves: such a face's box is its
//!   vertices, its edges' boxes and its analytic candidate points that classify inside it
//!   (#22664, #24861), and only those points are tested against the box so far
//!   (`query::face::p3::cone_face_into_brep_box`,
//!   `query::face::p3::sphere_face_into_brep_box`). For cones the face's levels along the
//!   axis are read from its edges' loose boxes, which give the same level for a rim square
//!   to the axis. Upstream solves the face's surface, and with it each of the face's edges
//!   again.
//! - **Passed-on statuses.** Upstream [`calculate_tight_bounding_box`] ignores the
//!   statuses of the edge and face boxes and keeps what a failed call leaves. As the
//!   fork does (60a8a51), the four statuses are passed on instead.
//! - **Point classification.** [`BrepQuery::point_3d_classify`] returns the
//!   classification instead of filling the caller's (every upstream caller constructs a
//!   fresh one just before and drops it on failure), with [`EntityRef`] objects. Its
//!   boundary solve and ray fires need the B-rep's cache and object identities, which
//!   upstream reaches through the B-rep (`CacheMakeOrValidate`): a [`BrepQuery`] holds
//!   the identities and builds the cache lazily, on the first solve that needs it (so
//!   single-region classification without boundary intersections skips it, as upstream).
//!   A caller keeps one query while
//!   the B-rep is not edited and makes a fresh one after an edit (upstream revalidates).
//!   The query also keeps the face surface caches its boundary solves and ray fires
//!   make, for its next solve, as upstream keeps each on its surface: each face's
//!   cache is built once per query, not once per solve. They serve a solve only in the
//!   kernel and editing state they were made in.
//!   [`BrepQuery::of_brep`] and [`BrepClassifier::of_brep`] resolve a lone B-rep's
//!   identities from its [`Brep::naming`] scheme and proven owner keys
//!   ([`BrepIdentity::default`] assumes [`arena_identity`]). Face boundary solves prepare
//!   face caches, and ray fires may add missing UV trim curves, which upstream's `const`
//!   method does to the B-rep itself. [`BrepClassifier`] serves callers that hold the
//!   B-rep shared and makes a private copy on the first face boundary solve or ray fire
//!   ([`Brep::clone_standing_for_self`]: its geometry keeps its owners, which the copy
//!   constructor resets, so the copy's caches still hold its curves and surfaces).
//!   A ray fire that fails with an ordinary error moves on to the next direction,
//!   as a failing status does upstream; [`SolidError::Unported`] propagates.
//! - **Out-params.** The evaluated point, normal or point and derivatives are the
//!   return value; on failure there is none (upstream evaluates into locals and leaves
//!   the caller's outputs untouched).
//! - **Pointers.** The `NULL` surface the entry points test for is `None`.
//! - **Statuses.** `SM_ERR_INVALID_INPUT` is [`SolidError::InvalidInput`]; errors of
//!   the surface evaluations pass through unchanged.
//! - **Decimation attributes.** They are [`Attribute`]s whose [`AttributeValue`] is
//!   the class's data, as for the other attribute classes; `MakeCopy` is
//!   [`Attribute::make_copy`] (same id and behaviour, no users, upstream's `new
//!   (crContext)` has no counterpart). The destructors only overwrite fields of an
//!   object being freed (`~SmDecimateVertexAttr`); `Drop` frees it. `SmQuadricEdgeAttr`'s
//!   constructor leaves `m_lSortIndex` uninitialised: it is `None` until set
//!   ([`QuadricEdgeData::sort_index`]). `SmPolyVertexClass` (`SmPoly.h`) is defined
//!   here, the only place that uses it so far.

mod ray;

pub use ray::solve_mutable_brep_point;
pub(crate) use ray::solve_mutable_brep_point_kept;
pub use ray::PreparationRequest;
pub use ray::RayPreparation;
pub(crate) use ray::RaySurfaceContext;
pub use ray::{
    BrepFaceServices, CurveFaceObject, CurveFaceServices, FaceCaches, KeptFaceCaches,
    LiveBrepObjects, SideObject, SidedFaceServices,
};

use core::cell::{Cell, OnceCell};

use crate::curve::curve::Curve;
use crate::error::intersect::IntersectFailure;
use crate::error::query::QueryFailure;
use crate::error::{ignored, native_failure, EntityRef, Result, SolidError};
use crate::geom::attribute::{Attribute, AttributeValue, Behavior};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::{Extent3d, LineHit};
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::ObjectRef;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::intersect::api_intersectors::{intersect_curve_face_on, CurveHits, CURVE_TOLERANCE};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::topology_solver::p1::TopologySolver;
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::{Counted, Kernel};
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::api_curves::create_line_segment;
use crate::query::api_queries::surface_closest_point;
use crate::query::edge as qe;
use crate::query::face::{p1 as qf1, p3 as qf3};
use crate::query::faces_continue::void_side_orientation;
use crate::surface::procedural_blend::exact::circle_round_crossings;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::{p1 as bp1, p2 as bp2};
use crate::topology::brep_cache::{
    arena_identity, make_brep_cache, BrepCache, BrepObjects, CacheObject, CacheSource,
};
use crate::topology::{edge, face, vertex, Brep, BrepEdit, BrepId, FaceId, NamingScheme, RegionId};

const OP_TIGHT_BOX: &str = "query::brep::calculate_tight_bounding_box";
const OP_CLASSIFY: &str = "query::brep::BrepQuery::point_3d_classify";
const OP_RAY: &str = "query::brep::Ray::new";
const OP_FIRST_HIT: &str = "query::brep::BrepQuery::first_face_hit";
const OP_FACE_HITS: &str = "query::brep::face_hits";
const OP_EVAL_POINT: &str = "query::brep::evaluate_surface_point";
const OP_EVAL_NORMAL: &str = "query::brep::evaluate_surface_normal";
const OP_EVAL_DERIVS: &str = "query::brep::evaluate_surface_derivatives";

/// The axis aligned box only (`CalculateBoundingBox(&box, NULL, NULL, ..)`).
const NORMAL_BOX: BoundingBoxRequest = BoundingBoxRequest {
    normal: true,
    pseudo: false,
    polar: false,
};

// ---- bounding boxes -----------------------------------------------------------------

/// With [`BoundingBoxOptions::approx`], a B-rep of more vertices than this (and more
/// edges than [`APPROX_EDGES`]) is boxed by its vertices only.
pub const APPROX_VERTICES: usize = 500;
/// See [`APPROX_VERTICES`].
pub const APPROX_EDGES: usize = 100;

/// The arguments of [`calculate_bounding_box`]; [`Default`] gives upstream's default
/// arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundingBoxOptions {
    /// `bApprox` (default `FALSE`): leave out the faces and, on a B-rep with more than
    /// [`APPROX_VERTICES`] vertices and more than [`APPROX_EDGES`] edges, the edges too.
    pub approx: bool,
    /// `bTight` (default `FALSE`): the tight box of every edge and face (expensive).
    pub tight: bool,
    /// `bExpandByZoneTol3d` (default `TRUE`): expand each vertex, edge and face box by
    /// that entity's tolerance.
    pub expand_by_zone_tol_3d: bool,
}

impl Default for BoundingBoxOptions {
    fn default() -> Self {
        Self {
            approx: false,
            tight: false,
            expand_by_zone_tol_3d: true,
        }
    }
}

/// `SmBrep::CalculateBoundingBox`: the locked box when there is one; else the union of
/// the B-rep's vertex points, the boxes of its edges with a curve and, unless
/// `approx`, the boxes of its faces (each expanded by the entity's tolerance with
/// `expand_by_zone_tol_3d`), in list order. With `approx` on a B-rep of more than
/// [`APPROX_VERTICES`] vertices and [`APPROX_EDGES`] edges only the vertices are used.
///
/// # Errors
///
/// Those of the B-rep lists, [`qe::calculate_bounding_box`] and
/// [`qf1::calculate_bounding_box`].
pub fn calculate_bounding_box<'a>(
    k: &Kernel,
    b: impl Into<LazyBrep<'a>>,
    opts: BoundingBoxOptions,
) -> Result<Extent3d> {
    let mut lb = b.into();
    let b = lb.get();
    // when LockedBoundingBox exists - return that value
    if let Some(locked) = b.locked_bounding_box() {
        return Ok(locked);
    }

    let mut brep_bbox = Extent3d::new();

    // add every Brep->Vertex->point to Bounding box
    let vertices = bp1::vertices(b, None)?;

    // for every vertex - union location into BBox
    for &v in &vertices {
        let mut v_bbox = Extent3d::from_point(vertex::point(b, v)?);

        if opts.expand_by_zone_tol_3d {
            v_bbox.expand_absolute(vertex::tolerance(b, v)?); // SM_USE_OLDTOL
        }

        // union vertex bounding box into brep bounding box
        brep_bbox = brep_bbox.union(&v_bbox);
    } // end iter every vertex

    // Union in every Brep->Edge bounding box
    let edges = bp1::edges(b, None)?;

    // when asked - if this is a large brep, settle for a fast approximation
    if opts.approx && vertices.len() > APPROX_VERTICES && edges.len() > APPROX_EDGES {
        return Ok(brep_bbox);
    }

    // (not upstream) each edge's loose box, kept for the face pass: a face whose surface is
    // linear in U or V is boxed from its edges' curve boxes over their intervals, the same
    // call the edge pass makes, so each is computed once per B-rep instead of once more for
    // every face of the edge. Only an edge whose curve gave a box is kept; any other is
    // computed again by the face as before (and fails there as before).
    let keep_edge_boxes = !opts.tight && !opts.approx;
    let mut edge_boxes: std::collections::HashMap<crate::topology::EdgeId, Extent3d> =
        std::collections::HashMap::new();

    // for every edge - union together edge BBoxes
    for &e in &edges {
        if b.edge(e)?.curve.is_some() {
            let normal = qe::calculate_bounding_box(k, b, e, NORMAL_BOX, opts.tight)?.normal;
            if keep_edge_boxes {
                if let Some(kept) = normal {
                    edge_boxes.insert(e, kept);
                }
            }
            let mut e_bbox = normal.unwrap_or_default();

            if opts.expand_by_zone_tol_3d {
                e_bbox.expand_absolute(edge::tolerance(b, e)?); // SM_USE_OLDTOL
            }

            // union edge bounding box into brep bounding box
            brep_bbox = brep_bbox.union(&e_bbox);
        }
    }

    // when asked - union in every Brep->Face bounding box
    if !opts.approx {
        // for every face
        for f in bp1::faces(b, None)? {
            let mut f_bbox = if keep_edge_boxes {
                qf1::calculate_bounding_box_with_edges(k, lb.get(), f, &edge_boxes)?
            } else {
                qf1::calculate_bounding_box_in(k, &mut lb, f, opts.tight)?
            };

            if opts.expand_by_zone_tol_3d {
                f_bbox.expand_absolute(face::p2::tolerance(lb.get(), f)?); // SM_USE_OLDTOL
            }

            // union face bounding box into brep bounding box
            brep_bbox = brep_bbox.union(&f_bbox);
        }
    }

    Ok(brep_bbox)
}

/// The fewest edges or faces [`calculate_tight_bounding_box`] works out ahead, beside each
/// other: below it a worker's start costs about what their boxes do.
const AHEAD_FROM: usize = 8;

/// Item `i` of what was worked out ahead (`None` where nothing was, or nothing for it).
fn take_ahead<T>(ahead: &mut Option<Vec<Option<T>>>, i: usize) -> Option<T> {
    ahead.as_mut()?.get_mut(i)?.take()
}

/// `work` for each of `items` that `may_need` picks, worked out beside each other
/// ([`crate::beside::work_beside`]), laid out by item (`None` for the others): `None`, before
/// any item is picked, where the helper [`declines`](crate::beside::declines); for fewer
/// than [`AHEAD_FROM`] such items; or where nothing is worked out beside each other.
fn ahead_for<I: Copy + Sync, T: Send>(
    k: &Kernel,
    items: &[I],
    may_need: impl Fn(I) -> bool,
    work: impl Fn(&Kernel, I) -> Option<T> + Sync,
) -> Option<Vec<Option<T>>> {
    if crate::beside::declines(k) {
        return None;
    }
    let picked: Vec<usize> = (0..items.len())
        .filter(|&i| items.get(i).is_some_and(|&item| may_need(item)))
        .collect();
    if picked.len() < AHEAD_FROM {
        return None;
    }
    let made = crate::beside::work_beside(k, picked.len(), |wk, j| {
        work(wk, *items.get(*picked.get(j)?)?)
    })?;
    let mut laid: Vec<Option<T>> = (0..items.len()).map(|_| None).collect();
    for (&i, (answer, _)) in picked.iter().zip(made) {
        if let Some(slot) = laid.get_mut(i) {
            *slot = answer;
        }
    }
    Some(laid)
}

/// [`calculate_tight_bounding_box`]'s edge pass worked out ahead, beside each other
/// ([`ahead_for`]): for each of `edges` with a curve other than a line, whose loose box is
/// not inside `vertex_box` (the box of the B-rep's vertices) or the boxes worked out ahead
/// so far ([`GrownBox`]), its tight box with the work it counted. The pass then takes an
/// edge's tight box from here where it would work it out itself (its loose box not inside
/// the box so far): the same query on the same B-rep, which it only reads, so the same box. An edge whose box fails, or is
/// not worked out here, is left to the pass, which works it out (and fails there) as before.
#[allow(clippy::type_complexity)] // each edge's box, as `qe::calculate_tight_bounding_box`'s
fn edges_ahead(
    k: &Kernel,
    b: &Brep,
    edges: &[crate::topology::EdgeId],
    vertex_box: &Extent3d,
) -> Option<Vec<Option<(Option<Extent3d>, Counted)>>> {
    let curved = |e: crate::topology::EdgeId| {
        b.edge(e)
            .ok()
            .and_then(|edge| edge.curve.as_ref())
            .is_some_and(|c| !matches!(c.kind(), crate::curve::curve::p2::CurveKind::Line(_)))
    };
    let grown = GrownBox::new(*vertex_box);
    ahead_for(k, edges, curved, |wk, e| {
        let loose = qe::calculate_bounding_box(wk, b, e, NORMAL_BOX, false)
            .ok()?
            .normal
            .unwrap_or_default();
        if grown.holds(&loose) {
            return None;
        }
        // (the loose box is the pass's own work: only the tight box's is counted here)
        wk.work_counters.reset();
        let tight = qe::calculate_tight_bounding_box(wk, b, e).ok()?;
        if let Some(tight) = &tight {
            grown.add(tight);
        }
        Some((tight, taken_counts(wk)))
    })
}

/// The box the workers of [`edges_ahead`] and [`faces_ahead`] have seen grow: the pass's box
/// as it starts, with every box they have worked out since. An item whose loose box lies in
/// it is passed over: the pass will most likely find it inside its own box by then, and if
/// not, it works the item out itself. So it decides only how much is worked out ahead, never
/// an answer, and the order the workers take items in changes no result.
struct GrownBox(std::sync::Mutex<Extent3d>);

impl GrownBox {
    fn new(start: Extent3d) -> Self {
        Self(std::sync::Mutex::new(start))
    }

    fn holds(&self, b: &Extent3d) -> bool {
        let grown = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        b.is_contained_by(&grown, 0.0)
    }

    fn add(&self, b: &Extent3d) {
        let mut grown = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *grown = grown.union(b);
    }
}

/// The counts `k` holds, taken from it (its counters left empty).
fn taken_counts(k: &Kernel) -> Counted {
    k.work_counters.take_counted()
}

/// What [`faces_ahead`] reads besides the B-rep: the face pass's inputs as it starts.
struct FaceAheadInputs<'a> {
    /// Each edge's loose box, as the edge pass keeps it.
    edge_boxes: &'a std::collections::HashMap<crate::topology::EdgeId, Extent3d>,
    /// The box of the vertices and edges.
    brep_bbox: &'a Extent3d,
    /// Whether every vertex and edge box lies within the coordinate bound.
    coords_checked: bool,
    /// The face memo's salt, where the pass looks faces up in it.
    memo_salt: Option<crate::geom::content::ContentId>,
}

/// One face's work done ahead by [`faces_ahead`], each answer with the work it counted.
#[derive(Default)]
struct FaceAhead {
    /// [`qf3::adds_nothing_to_brep_box`]'s answer.
    adds_nothing: Option<(bool, Counted)>,
    /// [`qf3::calculate_tight_bounding_box_into`]'s box, where the face adds something.
    tight: Option<(Extent3d, Counted)>,
}

/// [`calculate_tight_bounding_box`]'s face pass, its costly part worked out ahead, beside
/// each other ([`ahead_for`]): for each face the pass may solve, whether it adds nothing to
/// the box ([`qf3::adds_nothing_to_brep_box`]) and else its tight box
/// ([`qf3::calculate_tight_bounding_box_into`]), on `b` as it stands, read only
/// ([`LazyBrep::Prepared`]: a face whose box would make a UV trim or another edit is not
/// worked out). The pass decides face by face, in its order, as before (the faces skipped,
/// the memo, the cone and sphere faces, what is added to the box), and takes a face's
/// answers from here where it would work them out itself, while nothing has written to the
/// B-rep since ([`Brep::write_stamps`]): the same queries on the same B-rep, so the same
/// answers, a prepared B-rep's classifications being its own
/// ([`crate::query::face::p2::point_classify_prepared`]).
///
/// Faces the pass passes over without solving are not worked out: one in the memo, one whose
/// loose box is inside the box of the vertices and edges, or of the faces worked out ahead
/// so far ([`GrownBox`]), and cone and sphere faces, which the pass bounds by their own
/// points; nor analytic planes, which it bounds at little cost. A face whose work fails, or is not worked out here, is left to the
/// pass, which works it out (and fails there) as before.
fn faces_ahead(
    k: &Kernel,
    b: &Brep,
    faces: &[FaceId],
    inputs: &FaceAheadInputs<'_>,
) -> Option<Vec<Option<FaceAhead>>> {
    use crate::query::face::bounds_memo;
    let curved = |f: FaceId| {
        b.face(f)
            .ok()
            .and_then(|face| face.surface.as_ref())
            .is_some_and(|s| {
                !matches!(
                    s.kind(),
                    SurfaceKind::Plane(_) | SurfaceKind::Cone(_) | SurfaceKind::Sphere(_)
                )
            })
    };
    let grown = GrownBox::new(*inputs.brep_bbox);
    ahead_for(k, faces, curved, |wk, f| {
        let digest = inputs
            .memo_salt
            .and_then(|s| bounds_memo::face_digest(b, f, s));
        match digest.and_then(|d| bounds_memo::peek(wk, d)) {
            Some(bounds_memo::FaceBox::Exact(_)) => return None,
            Some(bounds_memo::FaceBox::Contained(upper))
                if upper.is_contained_by(inputs.brep_bbox, 0.0) =>
            {
                return None
            }
            _ => {}
        }
        let mut face_bbox =
            qf1::calculate_bounding_box_with_edges(wk, b, f, inputs.edge_boxes).ok()?;
        if grown.holds(&face_bbox) {
            return None;
        }
        // (the work above is the pass's own: only the answers' work is counted)
        wk.work_counters.reset();
        let adds_nothing = qf3::adds_nothing_to_brep_box(wk, b, f, inputs.coords_checked).ok()?;
        let mut ahead = FaceAhead {
            adds_nothing: Some((adds_nothing, taken_counts(wk))),
            tight: None,
        };
        if !adds_nothing
            && qf3::calculate_tight_bounding_box_into(
                wk,
                &mut LazyBrep::Prepared(b),
                f,
                &mut face_bbox,
            )
            .is_ok()
        {
            grown.add(&face_bbox);
            ahead.tight = Some((face_bbox, taken_counts(wk)));
        }
        Some(ahead)
    })
}

/// `SmBrep::CalculateTightBoundingBox`: the union of the vertex points, then of the
/// tight box of every edge and face whose loose box is not already inside the box so
/// far (the locked box is not used, nothing is expanded). A planar face with an edge
/// curve is not solved: the vertex and edge passes have taken its box; nor is a cone or
/// cylinder face whose edges all have curves, beyond its cone's candidate points (see the
/// module's deviations). The statuses of the edge and face boxes are ignored (also there).
///
/// # Errors
///
/// Those of the B-rep lists and vertex points; [`SolidError::Unported`] from the edge
/// and face boxes.
pub fn calculate_tight_bounding_box<'a>(
    k: &Kernel,
    b: impl Into<LazyBrep<'a>>,
) -> Result<Extent3d> {
    use crate::query::face::bounds_memo;

    let mut lb = b.into();
    let b = lb.get();
    let mut brep_bbox = Extent3d::new();
    let mut all_verts_in_bound = true;

    for v in bp1::vertices(b, None)? {
        let pt = vertex::point(b, v)?;
        if crate::limits::exceeds_coordinate_bound(pt.x)
            || crate::limits::exceeds_coordinate_bound(pt.y)
            || crate::limits::exceeds_coordinate_bound(pt.z)
        {
            all_verts_in_bound = false;
        }
        let v_bbox = Extent3d::from_point(pt);
        brep_bbox = brep_bbox.union(&v_bbox);
    }

    // Union all of the Tight Edge bounding boxes. Keep each edge's loose box so the face pass
    // does not recompute every curve's bounding box for each adjacent face. (not upstream)
    // cooperative cancellation once per edge and face (solidcore#3247).
    let mut edge_boxes: std::collections::HashMap<crate::topology::EdgeId, Extent3d> =
        std::collections::HashMap::new();
    let mut all_edges_in_bound = true;
    let edges = bp1::edges(b, None)?;
    // (not upstream: the edges' tight boxes worked out beside each other, `edges_ahead`)
    let mut ahead = edges_ahead(k, b, &edges, &brep_bbox);
    for (i, &e) in edges.iter().enumerate() {
        k.check_cancelled(OP_TIGHT_BOX)?;
        // (CalculateBoundingBox initialises the box first)
        let mut edge_bbox = qe::calculate_bounding_box(k, b, e, NORMAL_BOX, false)?
            .normal
            .unwrap_or_default();
        if qf3::box_exceeds_coordinate_bound(&edge_bbox) {
            all_edges_in_bound = false;
        }
        edge_boxes.insert(e, edge_bbox);
        if edge_bbox.is_contained_by(&brep_bbox, 0.0) {
            continue;
        }
        // (an edge without curve leaves the loose box)
        let tight = match take_ahead(&mut ahead, i) {
            Some((tight, counted)) => {
                k.work_counters.add_counted(&counted);
                tight
            }
            None => qe::calculate_tight_bounding_box(k, b, e)?,
        };
        if let Some(tight) = tight {
            edge_bbox = tight;
        }
        brep_bbox = brep_bbox.union(&edge_bbox);
    }

    let coords_checked = all_verts_in_bound && all_edges_in_bound;
    let prepared_only = matches!(lb, LazyBrep::Prepared(_));
    let memo_salt = bounds_memo::salt(k, b);
    let record_face_box = |lb: &LazyBrep<'_>, f: FaceId, entry: bounds_memo::FaceBox| {
        if let Some(after) = memo_salt.and_then(|s| bounds_memo::face_digest(lb.get(), f, s)) {
            bounds_memo::insert(k, after, entry);
        }
    };

    // Not upstream: the faces' boxes worked out ahead, beside each other (`faces_ahead`),
    // on the B-rep as it stands now; taken below only while nothing has written to it since.
    let faces = bp1::faces(b, None)?;
    let mut ahead = faces_ahead(
        k,
        b,
        &faces,
        &FaceAheadInputs {
            edge_boxes: &edge_boxes,
            brep_bbox: &brep_bbox,
            coords_checked,
            memo_salt: memo_salt.filter(|_| !prepared_only),
        },
    );
    let stamps = ahead.as_ref().map(|_| b.write_stamps());

    // Union all of the Tight Face bounding boxes (upstream keeps `rFaceBBox` from face
    // to face, which matters only after a failure; the fork passes failures on).
    for (i, f) in faces.into_iter().enumerate() {
        k.check_cancelled(OP_TIGHT_BOX)?;
        // Not upstream (#25037): an analytic planar face with a curved/lined edge adds nothing
        // beyond the vertices and edges already in `brep_bbox` (checked in O(1) without
        // recomputing every edge's loose box).
        if qf3::analytic_plane_adds_nothing(k, lb.get(), f, coords_checked)? {
            continue;
        }
        // Not upstream (#25037): reuse an unchanged face's memoized tight box (or certified
        // contained upper bound) from an earlier body. `LazyBrep::Prepared` skips the lookup so
        // warm entries can never hide `PreparationRequired` (missing UV trims or trim-cache trees).
        if !prepared_only {
            if let Some(d) = memo_salt.and_then(|s| bounds_memo::face_digest(lb.get(), f, s)) {
                if let Some(cached) = bounds_memo::lookup(k, d) {
                    match cached {
                        bounds_memo::FaceBox::Exact(exact) => {
                            brep_bbox = brep_bbox.union(&exact);
                            continue;
                        }
                        bounds_memo::FaceBox::Contained(upper) => {
                            if upper.is_contained_by(&brep_bbox, 0.0) {
                                continue;
                            }
                        }
                    }
                }
            }
        }
        let mut face_bbox = qf1::calculate_bounding_box_with_edges(k, lb.get(), f, &edge_boxes)?;
        if face_bbox.is_contained_by(&brep_bbox, 0.0) {
            continue;
        }
        // Not upstream: a cone, cylinder or sphere face adds to the box only its analytic
        // candidate points that classify inside it; its edges' boxes are in the box already,
        // and solving the face would solve each of its edges again (#23166, #24861). Checked
        // before `adds_nothing_to_brep_box` so cones and spheres do not run a NURBS planarity
        // PseudoBox check on every hole wall (#25037).
        match qf3::cone_face_into_brep_box(
            k,
            &mut lb,
            f,
            coords_checked,
            &edge_boxes,
            &mut brep_bbox,
        )? {
            qf3::AnalyticFaceBox::Contained(upper) => {
                record_face_box(&lb, f, bounds_memo::FaceBox::Contained(upper));
                continue;
            }
            qf3::AnalyticFaceBox::Handled => continue,
            qf3::AnalyticFaceBox::NotHandled => {}
        }
        match qf3::sphere_face_into_brep_box(
            k,
            &mut lb,
            f,
            coords_checked,
            &edge_boxes,
            &mut brep_bbox,
        )? {
            qf3::AnalyticFaceBox::Contained(upper) => {
                record_face_box(&lb, f, bounds_memo::FaceBox::Contained(upper));
                continue;
            }
            qf3::AnalyticFaceBox::Handled => continue,
            qf3::AnalyticFaceBox::NotHandled => {}
        }
        // (what was worked out ahead for this face, while the B-rep is as it was then)
        let face_ahead = take_ahead(&mut ahead, i)
            .filter(|_| stamps.as_ref() == Some(&lb.get().write_stamps()))
            .unwrap_or_default();
        // Not upstream: a planar face (e.g. a flat B-spline) adds nothing beyond its vertices
        // and edges, which the box has already.
        let adds_nothing = match face_ahead.adds_nothing {
            Some((adds_nothing, counted)) => {
                k.work_counters.add_counted(&counted);
                adds_nothing
            }
            None => qf3::adds_nothing_to_brep_box(k, lb.get(), f, coords_checked)?,
        };
        if adds_nothing {
            continue;
        }
        match face_ahead.tight {
            Some((tight, counted)) => {
                k.work_counters.add_counted(&counted);
                face_bbox = tight;
            }
            None => qf3::calculate_tight_bounding_box_into(k, &mut lb, f, &mut face_bbox)?,
        }
        record_face_box(&lb, f, bounds_memo::FaceBox::Exact(face_bbox));
        brep_bbox = brep_bbox.union(&face_bbox);
    }

    Ok(brep_bbox)
}

/// `SmBrep::LockBoundingBox(bTight)` (upstream default `FALSE`): unlocks the box, then
/// computes it ([`calculate_tight_bounding_box`] with `tight`, else
/// [`calculate_bounding_box`] with the default arguments) and locks it. On failure the
/// box stays unlocked.
///
/// # Errors
///
/// Those of the box computation.
pub fn lock_bounding_box(k: &Kernel, b: &mut Brep, tight: bool) -> Result<()> {
    if b.locked_bounding_box().is_some() {
        unlock_bounding_box(b);
    }

    let bbox = if tight {
        calculate_tight_bounding_box(k, &mut *b)?
    } else {
        calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
    };

    // Okay, now lock it.
    b.set_locked_bounding_box(Some(bbox));
    Ok(())
}

/// `SmBrep::UnLockBoundingBox`: forgets the locked box, if any.
pub fn unlock_bounding_box(b: &mut Brep) {
    b.set_locked_bounding_box(None);
}

// ---- point classification -----------------------------------------------------------

/// The identities a B-rep's cache is keyed by (upstream: the B-rep's own pointers):
/// the B-rep in the caller's shape store, the key of each of its cache objects, and
/// the owners of intermediate geometry (as for `Curve::edge`).
#[derive(Clone, Copy)]
pub struct BrepIdentity<'a> {
    /// The B-rep in the caller's shape store.
    pub brep_id: BrepId,
    /// The identity of each cache object.
    pub keys: &'a dyn Fn(CacheObject) -> ObjectRef,
    /// The owner of an intermediate generated curve or edge use.
    pub owner_of: &'a dyn Fn(ObjectRef) -> Option<ObjectRef>,
}

impl core::fmt::Debug for BrepIdentity<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BrepIdentity")
            .field("brep_id", &self.brep_id)
            .finish_non_exhaustive()
    }
}

/// No intermediate geometry owners.
fn no_owner(_: ObjectRef) -> Option<ObjectRef> {
    None
}

impl BrepIdentity<'static> {
    /// The identities of a B-rep whose geometry is owned by its records'
    /// [`arena_identity`] (such as imported B-reps), without intermediate owners. For a
    /// B-rep whose naming scheme may be [`NamingScheme::Notify`], use [`Self::of_brep`].
    #[must_use]
    pub fn arena(brep_id: BrepId) -> Self {
        Self {
            brep_id,
            keys: &arena_identity,
            owner_of: &no_owner,
        }
    }
}

impl BrepIdentity<'static> {
    /// The base identities of `b` at `brep_id` by its recorded naming scheme alone
    /// ([`Brep::naming`]): the Euler operators' notification identities for a
    /// [`NamingScheme::Notify`] B-rep (one built through `new_brep` and the face
    /// builders), else [`BrepIdentity::arena`]. It ignores the proven owner keys `b`
    /// records (`Brep::geometry_owner_keys`), so it misses the geometry of a copy whose
    /// owners are the caller's keys ([`crate::topology::brep::p3::api_brep_copy`] under
    /// a caller `key_of`): prefer [`Self::of_brep_with_id`].
    #[must_use]
    pub fn of_naming_with_id(brep_id: BrepId, b: &Brep) -> Self {
        match b.naming() {
            NamingScheme::Notify => Self {
                brep_id,
                keys: &notify_identity,
                owner_of: &no_owner,
            },
            _ => Self::arena(brep_id),
        }
    }

    /// The identities `b`'s geometry owners use, at `brep_id`: its naming scheme
    /// ([`Self::of_naming_with_id`]) overridden by the proven producer owner keys it
    /// records (`Brep::geometry_owner_keys`), as [`ProvenBrepIdentity::new`]. The
    /// overrides are owned, so the result is a [`ProvenBrepIdentity`]; pass
    /// [`ProvenBrepIdentity::identity`] where a [`BrepIdentity`] is taken. A query
    /// under the wrong identities resolves no geometry owner and finds nothing
    /// (finding "two owner-naming schemes"; #1440).
    #[must_use]
    pub fn of_brep_with_id(brep_id: BrepId, b: &Brep) -> ProvenBrepIdentity<'static> {
        ProvenBrepIdentity::new(Self::of_naming_with_id(brep_id, b), b)
    }

    /// [`Self::of_brep_with_id`] at [`BrepId`] `0`.
    #[must_use]
    pub fn of_brep(b: &Brep) -> ProvenBrepIdentity<'static> {
        Self::of_brep_with_id(BrepId::from_index(0), b)
    }
}

type ProvenKeyFn<'a> = Box<dyn Fn(CacheObject) -> ObjectRef + 'a>;

/// A [`BrepIdentity`] with the proven producer owner keys of its B-rep
/// (`Brep::geometry_owner_keys`) overriding the base keys where they differ: what
/// [`BrepIdentity::of_brep`] and [`BrepQuery::of_brep`] resolve a B-rep's records by.
/// It owns its overrides and does not borrow the B-rep.
pub struct ProvenBrepIdentity<'a> {
    base: BrepIdentity<'a>,
    proven_keys: Option<ProvenKeyFn<'a>>,
}

impl core::fmt::Debug for ProvenBrepIdentity<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ProvenBrepIdentity")
            .field("base", &self.base)
            .field("overridden", &self.proven_keys.is_some())
            .finish()
    }
}

impl<'a> ProvenBrepIdentity<'a> {
    /// `base` without overrides.
    #[must_use]
    pub const fn plain(base: BrepIdentity<'a>) -> Self {
        Self {
            base,
            proven_keys: None,
        }
    }

    /// `base`, overriding edge/face keys where `b` records a proven producer
    /// geometry-owner key (`Brep::geometry_owner_keys`) that differs from `base.keys`
    /// for geometry actually owned by it. Unowned (`None`) and foreign-owned geometry
    /// not recorded in `b.geometry_owner_keys()` is still excluded.
    #[must_use]
    pub fn new(base: BrepIdentity<'a>, b: &Brep) -> Self {
        use core::ops::Bound;
        let base_keys = base.keys;
        let mut overrides = std::collections::BTreeMap::new();
        // Only `Face` and `Edge` entries can differ from `base_keys` (other `EntityRef`
        // variants, notably the ~4x more numerous `Edgeuse` trim owners, always match).
        // Scan only the two contiguous `EntityRef` variant ranges in `geometry_owner_keys`.
        let owners = b.geometry_owner_keys();
        let faces = owners.range((
            Bound::Included(EntityRef::Face(FaceId::from_index(0))),
            Bound::Excluded(EntityRef::Loop(crate::topology::LoopId::from_index(0))),
        ));
        let edges = owners.range((
            Bound::Included(EntityRef::Edge(crate::topology::EdgeId::from_index(0))),
            Bound::Excluded(EntityRef::Vertex(crate::topology::VertexId::from_index(0))),
        ));
        for (&entity, &proven) in faces.chain(edges) {
            let matches_base = match entity {
                EntityRef::Edge(e) => b
                    .edges()
                    .get(e)
                    .and_then(|edge| edge.curve.as_ref())
                    .and_then(Curve::owner)
                    .is_some_and(|actual| actual == base_keys(CacheObject::Edge(e))),
                EntityRef::Face(f) => b
                    .faces()
                    .get(f)
                    .and_then(|face| face.surface.as_ref())
                    .and_then(Surface::owner)
                    .is_some_and(|actual| actual == base_keys(CacheObject::Face(f))),
                _ => true,
            };
            if !matches_base {
                overrides.insert(entity, proven);
            }
        }
        let proven_keys: Option<ProvenKeyFn<'a>> = (!overrides.is_empty()).then(|| {
            Box::new(move |object| {
                let entity = match object {
                    CacheObject::Edge(e) | CacheObject::Curve(e) => Some(EntityRef::Edge(e)),
                    CacheObject::Face(f) | CacheObject::Surface(f) => Some(EntityRef::Face(f)),
                    _ => None,
                };
                entity
                    .and_then(|e| overrides.get(&e).copied())
                    .unwrap_or_else(|| base_keys(object))
            }) as ProvenKeyFn<'a>
        });
        Self { base, proven_keys }
    }

    /// The base identities, without the overrides.
    #[must_use]
    pub const fn base(&self) -> BrepIdentity<'a> {
        self.base
    }

    /// The effective identities: the base with the proven overrides applied.
    #[must_use]
    pub fn identity(&self) -> BrepIdentity<'_> {
        BrepIdentity {
            brep_id: self.base.brep_id,
            keys: match &self.proven_keys {
                Some(keys) => keys.as_ref(),
                None => self.base.keys,
            },
            owner_of: self.base.owner_of,
        }
    }
}

/// The cache-object identities of a [`NamingScheme::Notify`] B-rep
/// ([`crate::topology::loopuse::notify_ref`] for its edges, faces and vertices).
fn notify_identity(object: CacheObject) -> ObjectRef {
    crate::topology::brep::p2::caller_cache_key(&crate::topology::loopuse::notify_ref, object)
}

impl Default for BrepIdentity<'_> {
    /// [`BrepIdentity::arena`] of the first B-rep of the caller's store (a caller
    /// querying one B-rep at a time).
    fn default() -> Self {
        BrepIdentity::arena(BrepId::from_index(0))
    }
}

/// The ray directions of [`BrepQuery::point_3d_classify`], in firing order: each axis
/// forward, then backward when the forward ray fails.
const CLASSIFY_RAYS: [(Vec3, Vec3); 3] = [
    (Vec3::new(1.0, 0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0)),
    (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, -1.0, 0.0)),
    (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, -1.0)),
];

/// Oblique lines after the axes: a symmetric solid can put every axial hit on an edge
/// or vertex. [`BrepQuery::point_3d_classify`] fires along their unit directions.
/// Together with the axes these bound classification to fourteen ray fires.
const CLASSIFY_OBLIQUE_RAYS: [Vec3; 4] = [
    Vec3::new(1.0, 2.0, 3.0),
    Vec3::new(2.0, 3.0, 1.0),
    Vec3::new(3.0, 1.0, 2.0),
    Vec3::new(1.0, -3.0, 2.0),
];

/// The cylinders among `b`'s faces' surfaces, each as its axis's origin, its direction and its
/// radius, read once for a query ([`BrepQuery::point_3d_classify`] keeps them).
///
/// # Errors
///
/// Those of reading `b`'s faces.
fn body_cylinders(b: &Brep) -> Result<Vec<(Point3, Vec3, f64)>> {
    let mut cylinders = Vec::new();
    for f in bp1::faces(b, None)? {
        let Some(SurfaceKind::Cone(cone)) = b.face(f)?.surface.as_ref().map(Surface::kind) else {
            continue;
        };
        if !cone.is_cylinder() {
            continue;
        }
        let position = *cone.rev().position();
        let radius = cone.radius(0.0);
        if radius.is_finite() && radius > 0.0 {
            cylinders.push((position.origin(), position.z_axis(), radius));
        }
    }
    Ok(cylinders)
}

/// Face crossings of one classification ray. With a zero zone tolerance,
/// rounding alone can put one bank of a tear just behind the other. Observe
/// both before the nearest-hit solve discards the farther one. The usual
/// one-face crossing allocates nothing.
#[derive(Default)]
struct RayFaces {
    first: Cell<Option<(FaceId, f64)>>,
    rest: Cell<Vec<(FaceId, f64)>>,
}

impl RayFaces {
    fn record(&self, face: FaceId, distance: f64) {
        if self.first.get().is_none() {
            self.first.set(Some((face, distance)));
        } else {
            let mut rest = self.rest.take();
            rest.push((face, distance));
            self.rest.set(rest);
        }
    }

    /// Only a tie on the chosen face of the same solid makes its side
    /// uncertain. Edge and vertex hits are classified by their sectors.
    fn same_region_contact(
        self,
        b: &Brep,
        start: Point3,
        hit: FaceId,
        distance: f64,
    ) -> Result<bool> {
        let rest = self.rest.into_inner();
        if rest.is_empty() {
            return Ok(false);
        }
        // Numerical zero of the ray fire, independent of the query tolerance.
        let zero = EFF_ZERO * (1.0 + start.max_dimension());
        for (other, t) in self.first.into_inner().into_iter().chain(rest) {
            if other == hit || (t - distance).abs() > zero {
                continue;
            }
            let sides = face::p2::face_side_regions(b, hit)?;
            for r in face::p2::face_side_regions(b, other)?.into_iter().flatten() {
                if sides.contains(&Some(r)) && b.region(r)?.is_void() == 0 {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

/// [`CLASSIFY_RAYS`] in the order [`BrepQuery::point_3d_classify`] fires them from `point`
/// (not upstream): upstream's order, but an axis whose line through `point` runs tangent to
/// one of `cylinders` ([`body_cylinders`]), or along its wall, within ten times `tol` goes after the others.
/// Models are drawn on the axes, so such a line is common (a hole's rim vertex at y = 20 and a
/// boss of radius 30 about y = 50, read along x); the ray along it is solved, and right, but
/// its graze costs 16 to 43 ms where a clean crossing costs under 0.2 ms. A point whose first
/// axis grazes nothing fires exactly upstream's rays; where every axis grazes, the order is
/// upstream's.
/// The four oblique lines follow the axes in either case.
fn classify_rays(cylinders: &[(Point3, Vec3, f64)], point: Point3, tol: f64) -> Vec<(Vec3, Vec3)> {
    let band = 10.0 * tol;
    let grazes = |d: Vec3| {
        cylinders.iter().any(|&(origin, axis, radius)| {
            let w = point - origin;
            let n = d.cross(axis);
            let length = n.length();
            let distance = if length > 1e-9 {
                // the distance between the ray's line and the axis
                (w.dot(n) / length).abs()
            } else {
                // along the axis: the line's distance from it
                (w - axis * w.dot(axis)).length()
            };
            (distance - radius).abs() <= band
        })
    };
    let (clean, grazing): (Vec<_>, Vec<_>) = CLASSIFY_RAYS
        .into_iter()
        .partition(|&(forward, _)| !grazes(forward));
    clean
        .into_iter()
        .chain(grazing)
        .chain(CLASSIFY_OBLIQUE_RAYS.into_iter().map(|d| (d, -d)))
        .collect()
}

/// How far a ray's hit settles the region of its start.
#[derive(Debug, Clone, Copy, PartialEq)]
enum RayGrade {
    /// The hit settles it.
    Settled,
    /// The ray meets nothing and passes no edge: its start is outside, unless an edge or vertex
    /// hit before it says otherwise ([`region_from_rays`]).
    Missed,
    /// A hit on an edge or a vertex, with no edge passed before it.
    Boundary,
    /// Any other hit.
    Uncertain,
}

/// The region the first ray that settles it finds. A hit on an edge or a vertex does not
/// ([`BrepQuery::ray_hit_is_certain`]), so the next ray is fired; for a point that no ray
/// settles the first such hit that passed no other edge answers, and without one the first
/// uncertain hit, so that no body that could be classified is refused.
///
/// A ray that meets nothing settles it too, except where that first edge or vertex hit found
/// another region: one of the two is then wrong, and it can be the miss (solidcraft#42727: from
/// inside a hollowed cone, just under the seam of its rim's round). The next ray that settles it
/// answers then, or a second miss.
fn region_from_rays(
    rays: impl IntoIterator<Item = (Vec3, Vec3)>,
    mut fire: impl FnMut(Vec3) -> Result<Option<(Option<RegionId>, RayGrade)>>,
) -> Result<RegionId> {
    let (mut boundary, mut uncertain) = (None, None);
    let mut missed = false;
    for (forward, backward) in rays {
        for direction in [forward, backward] {
            match fire(direction)? {
                Some((Some(region), RayGrade::Settled)) => return Ok(region),
                Some((Some(region), RayGrade::Missed)) => {
                    if missed || boundary.is_none_or(|b| b == region) {
                        return Ok(region);
                    }
                    missed = true;
                }
                Some((found, RayGrade::Boundary)) => boundary = boundary.or(found),
                Some((found, _)) => uncertain = uncertain.or(found),
                None => {}
            }
        }
    }
    boundary
        .or(uncertain)
        .ok_or_else(|| SolidError::query(OP_CLASSIFY, QueryFailure::RegionNotFound))
}

/// The most pieces of one edge [`passes_edge`] looks at: a ray that runs along an edge meets the
/// boxes of all its pieces.
const EDGE_PASS_MAX_PIECES: usize = 256;

/// The edges of `b` with the box of each one's curve ([`Curve::certified_bounding_box`]), read
/// once for a query ([`BrepQuery::point_3d_classify`] keeps them). An edge without a curve, or
/// whose curve has no such box, is left out.
///
/// # Errors
///
/// Those of reading `b`'s edges; the kernel's unported and cancelled statuses.
fn edge_boxes(k: &Kernel, b: &Brep) -> Result<Vec<(crate::topology::EdgeId, Extent3d)>> {
    let mut boxes = Vec::new();
    for e in bp1::edges(b, None)? {
        let record = b.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            continue;
        };
        let bbox = ignored(curve.certified_bounding_box(k, &record.interval))?.flatten();
        boxes.extend(bbox.map(|bbox| (e, bbox)));
    }
    Ok(boxes)
}

/// Whether the ray from `point` along the unit `direction` passes an edge of `boxes`
/// ([`edge_boxes`]) before `reach`, where it meets the body, on the edge `met` or on none
/// ([`passes_edge`]).
///
/// # Errors
///
/// Those of [`passes_edge`].
fn passes_an_edge(
    k: &Kernel,
    b: &Brep,
    boxes: &[(crate::topology::EdgeId, Extent3d)],
    point: Point3,
    direction: Vec3,
    reach: f64,
    met: Option<crate::topology::EdgeId>,
) -> Result<bool> {
    for (e, bbox) in boxes {
        if passes_edge(k, b, *e, *bbox, point, direction, reach, met == Some(*e))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the ray from `point` along the unit `direction` passes edge `e` of `b`, its curve in
/// `bbox`, within the edge's tolerance and short of `reach`, the distance at which the ray meets
/// the body (not upstream). The faces of an edge meet only within its tolerance, so a ray that
/// close to it can slip between them and meet neither, and what it meets farther on says nothing
/// of where `point` lies (solidcraft#29727). A ray that meets the body in that very place, or
/// starts there, has not passed it. Where the ray ends on the edge itself (`met`) and comes to it
/// at a shallow angle, it is within the edge's tolerance for a long way before it: that stretch,
/// back from the end without a break, is the place it meets the body, not one it passed
/// (solidcraft#43048). The edge is halved down to pieces a few tolerances long whose
/// boxes, grown by the tolerance, the ray meets.
///
/// # Errors
///
/// Those of reading the edge; the kernel's unported and cancelled statuses.
fn passes_edge(
    k: &Kernel,
    b: &Brep,
    e: crate::topology::EdgeId,
    bbox: Extent3d,
    point: Point3,
    direction: Vec3,
    reach: f64,
    met: bool,
) -> Result<bool> {
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(false);
    };
    let tolerance = record.tolerance;
    let mut pending = vec![(record.interval, bbox)];
    let mut looked = 0;
    // where the ray is within the tolerance of the edge it ends on
    let mut near = Vec::new();
    while let Some((interval, bbox)) = pending.pop() {
        let mut zone = bbox;
        zone.expand_absolute(tolerance);
        let (enter, exit) = match ignored(zone.intersect_line(point, direction))? {
            Some(LineHit::Through { enter, exit }) => (enter, exit),
            Some(LineHit::Touch { t }) => (t, t),
            Some(LineHit::Miss) | None => continue,
        };
        // (behind the start, or past where the ray meets the body)
        if exit < 0.0 || enter > reach {
            continue;
        }
        if bbox.size().length() <= 4.0 * tolerance {
            if met {
                near.push((enter, exit));
            } else if enter > 0.0 && enter + zone.size().length() < reach {
                return Ok(true);
            }
            continue;
        }
        looked += 1;
        if looked > EDGE_PASS_MAX_PIECES {
            return Ok(true);
        }
        let middle = interval.evaluate(0.5);
        for half in [
            Extent1d::from_min_max(interval.min(), middle),
            Extent1d::from_min_max(middle, interval.max()),
        ] {
            if let Some(bbox) = ignored(curve.certified_bounding_box(k, &half))?.flatten() {
                pending.push((half, bbox));
            }
        }
    }
    // back from the end, as long as the stretches join
    near.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut start = reach;
    for &(enter, exit) in &near {
        if exit + 4.0 * tolerance < start {
            break;
        }
        start = start.min(enter);
    }
    Ok(near
        .iter()
        .any(|&(enter, exit)| enter > 0.0 && exit + 4.0 * tolerance < start))
}

/// A ray (not upstream): a finite origin and a unit direction, so a distance along it is its
/// parameter. Made only by [`Ray::new`], which refuses what is no ray.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ray {
    origin: Point3,
    direction: Vec3,
}

impl Ray {
    /// The ray from `origin` along `direction`, made unit at any finite length
    /// ([`Vec3::length_and_unit`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a coordinate that is not finite, or a direction of no
    /// length: one whose length is below `SM_EFF_ZERO` ([`EFF_ZERO`]).
    pub fn new(origin: Point3, direction: Vec3) -> Result<Self> {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        if !(finite(origin) && finite(direction)) {
            return Err(SolidError::invalid_input(
                OP_RAY,
                "a coordinate that is not finite",
            ));
        }
        let no_length = || SolidError::invalid_input(OP_RAY, "a direction of no length");
        let (length, direction) = direction.length_and_unit().ok_or_else(no_length)?;
        if length < EFF_ZERO {
            return Err(no_length());
        }
        Ok(Self { origin, direction })
    }

    /// Where the ray starts.
    #[must_use]
    pub const fn origin(&self) -> Point3 {
        self.origin
    }

    /// Its unit direction.
    #[must_use]
    pub const fn direction(&self) -> Vec3 {
        self.direction
    }
}

/// The first face a ray meets ([`BrepQuery::first_face_hit`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceRayHit {
    /// The face.
    pub face: FaceId,
    /// The (u, v) of the face's surface at the hit.
    pub uv: Point2,
    /// The surface's point there.
    pub point: Point3,
    /// The ray's parameter at the hit: its distance from the origin along the ray.
    pub distance: f64,
}

/// A point where a ray meets a face ([`face_hits`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FaceHit {
    /// The face.
    pub face: FaceId,
    /// The point on the ray where it meets the face.
    pub point: Point3,
    /// Its distance from the ray's origin along the ray.
    pub distance: f64,
    /// Whether the ray goes into the material there (`true`) or out of it: told only inside the
    /// face, away from its boundary, where the face has material on one side and the ray crosses
    /// it at 3 degrees or more. `None` where it is not told.
    pub enters: Option<bool>,
}

/// (Not upstream) Every point where `ray` meets a face of `b`, nearest first. The ray, as a
/// segment from its origin past the far side of `b`'s box ([`calculate_bounding_box`], the
/// default options), is solved against each face both by [`intersect_curve_face`] (its fixed
/// `0.001`, which finds a shallow crossing) and by its solve within the B-rep's zone tolerance
/// ([`brep_zone_tol_3d`], the tolerance of [`BrepQuery::first_face_hit`]; it finds a grazing
/// one), and a point found is a hit only where it lies on `b`'s boundary within that
/// tolerance: a ray passing the body farther off meets nothing, one
/// within it touches it, and one crossing a face at a grazing angle meets it at each crossing.
/// A point is a hit of every face meeting there: the face it lies in, both faces of an edge,
/// every face round a vertex. Points of one face within twice the tolerance of each other (a
/// crossing solved at both parameters of a seam or pole, or found again from a neighbouring
/// face) are one hit. So a face the ray crosses twice (a cylinder's side) gives two hits, a
/// crossing on its seam or a sphere's pole one, and a ray through an edge or a vertex, or
/// grazing an edge from outside, one hit of each face there, at one point and distance. Hits
/// at one distance are in the faces' order (`GetFaces`); [`BrepQuery::first_face_hit`] names
/// one of them, its solve's first. A hit at the ray's origin is at distance 0. Where the ray
/// lies along a face within the tolerance over a stretch, that face has no hit along the
/// stretch, its ends included, except at an end where the ray goes into or out of it: one
/// inside the face, one on its own seam or pole where no other stretch of it goes on, or one
/// on an edge whose other face the ray lies along there too (a rim grazed); not one at the
/// segment's ends. So a ray grazing a curved face within the tolerance meets it twice. Empty
/// when the ray meets no face, including a ray that starts past the box. A face whose own box
/// the ray passes clear of, by ten times the solves' larger tolerance at least, is not
/// solved: it has no hit. The solves may make missing UV trim curves on `b`.
///
/// [`intersect_curve_face`]: crate::intersect::api_intersectors::intersect_curve_face
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a corner of `b`'s box at no finite distance from the
/// ray's origin (a box with a NaN or infinite corner, or an origin so far off that the
/// distance overflows): no segment reaches past such a box. Those of the box, the segment and
/// the solves (a face without a surface among them), except a face's
/// [`IntersectFailure::NoIntersection`], which is no hit; those of the stretches'
/// evaluations, the cache, the boundary solve of each point, the faces of its vertex or edge
/// and the seam and pole checks; [`QueryFailure::Defect`] for a solved point at no finite
/// distance along the ray.
pub fn face_hits(k: &Kernel, b: &mut Brep, ray: Ray) -> Result<Vec<FaceHit>> {
    face_hits_kept(k, b, ray, &mut KeptRays::default())
}

/// What [`face_hits_kept`] keeps from one ray to the next on one B-rep: the B-rep's queries
/// ([`BrepQuery::of_brep`]), whose cache (the spatial trees of its vertices, edges and faces)
/// [`face_hits`] would otherwise build afresh for every ray to place its hits. The cache is a
/// function of the B-rep's topology and 3D geometry; the only change the rays make to the
/// B-rep, missing UV trim curves made by the solves, touches neither, and the kept trimmed
/// face caches inside the queries are checked against what they were built from before each
/// read ([`FaceCaches`]). The queries are dropped and made again when the B-rep's faces are not
/// the ones they were made for, or the B-rep is another value (a copy, a body put in its
/// place), so a caller that keeps this across a change of B-rep gets fresh queries, not stale
/// ones.
#[derive(Default)]
pub struct KeptRays {
    /// The B-rep value `query` was made for ([`Brep::value_identity`]): two bodies with the
    /// same face ids are still two bodies.
    body: Option<crate::topology::stamped::Origin>,
    /// The faces (`GetFaces` order) of the B-rep `query` was made for.
    faces: Vec<FaceId>,
    /// The B-rep's queries, made by the first ray that needed them.
    query: Option<BrepQuery<'static>>,
    /// The corners of the B-rep's box and its zone tolerance, as the first ray found them.
    frame: Option<([Point3; 8], f64)>,
    /// Each face's box for [`ray_clear_of_face`] ([`face_ray_box`]), made by the first ray that
    /// asked.
    boxes: std::collections::HashMap<FaceId, Option<Extent3d>>,
}

impl core::fmt::Debug for KeptRays {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("KeptRays")
            .field("body", &self.body.is_some())
            .field("faces", &self.faces.len())
            .field("query", &self.query.is_some())
            .field("frame", &self.frame.is_some())
            .field("boxes", &self.boxes.len())
            .finish()
    }
}

/// [`face_hits`], keeping the B-rep's queries in `kept` for the next ray ([`KeptRays`]): a
/// caller casting many rays at one B-rep (a scan) builds its cache once, not once a ray. The
/// hits are [`face_hits`]'.
///
/// # Errors
///
/// [`face_hits`]'.
pub fn face_hits_kept(
    k: &Kernel,
    b: &mut Brep,
    ray: Ray,
    kept: &mut KeptRays,
) -> Result<Vec<FaceHit>> {
    face_hits_lent(k, &mut BrepEdit::new(b), ray, kept)
}

/// [`face_hits_kept`] of a lent B-rep: the UV trim curves the solves make are written through
/// [`BrepEdit::edit`], so under [`Brep::with_rollback_on_write`] a ray that makes none copies
/// nothing.
///
/// # Errors
///
/// [`face_hits`]'.
pub fn face_hits_lent(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    ray: Ray,
    kept: &mut KeptRays,
) -> Result<Vec<FaceHit>> {
    hits_with_ends(k, b, ray, kept, false)
}

/// [`face_hits_lent`], and also each place where a stretch of the ray along a face ends at an
/// edge or a vertex, as a hit of that face: the free edge of a sheet, or the edge at a round the
/// ray only touches, which no other face is crossed at.
///
/// # Errors
///
/// [`face_hits`]'.
pub(crate) fn face_hits_and_ends(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    ray: Ray,
) -> Result<Vec<FaceHit>> {
    hits_with_ends(k, b, ray, &mut KeptRays::default(), true)
}

/// The parts of `segment` that lie on face `f`, cut where the face ends, as ranges of its
/// parameter in order; parts that meet are one ([`curve_face_contacts`]).
///
/// # Errors
///
/// [`curve_face_contacts`]'.
///
/// [`curve_face_contacts`]: crate::intersect::api_intersectors::curve_face_contacts
fn stretches_on_face(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    segment: &Curve,
    f: FaceId,
    tolerance: f64,
) -> Result<Vec<[f64; 2]>> {
    let contacts = crate::intersect::api_intersectors::curve_face_contacts(
        k,
        segment,
        b.edit()?,
        f,
        tolerance,
    )?;
    let mut on: Vec<[f64; 2]> = Vec::new();
    for [s, t] in contacts.into_iter().map(|c| c.t).filter(|[s, t]| t > s) {
        match on.last_mut() {
            Some([_, end]) if s <= *end => *end = end.max(t),
            _ => on.push([s, t]),
        }
    }
    Ok(on)
}

/// [`face_hits_lent`]; with `every_end`, [`face_hits_and_ends`].
fn hits_with_ends(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    ray: Ray,
    kept: &mut KeptRays,
    every_end: bool,
) -> Result<Vec<FaceHit>> {
    let faces = bp1::faces(b, None)?;
    let body = b.value_identity();
    if kept.body.as_ref() != Some(&body) || kept.faces != faces {
        kept.body = Some(body);
        kept.faces.clone_from(&faces);
        kept.query = None;
        kept.frame = None;
        kept.boxes.clear();
    }
    let (corners, tolerance) = if let Some(frame) = kept.frame {
        frame
    } else {
        // (the loose box writes nothing)
        let corners = calculate_bounding_box(k, &**b, BoundingBoxOptions::default())?.corners();
        let frame = (corners, brep_zone_tol_3d(k, b, SmallTopoType::NormalSize));
        kept.frame = Some(frame);
        frame
    };
    let distances = corners.map(|c| c.distance(ray.origin));
    // (checked one by one: `f64::max` below passes a NaN over)
    if distances.iter().any(|d| !d.is_finite()) {
        return Err(SolidError::invalid_input(
            OP_FACE_HITS,
            "a corner of the box at no finite distance from the ray's origin",
        ));
    }
    let reach = distances.iter().copied().fold(0.0_f64, f64::max);
    if reach <= EFF_ZERO {
        return Ok(Vec::new());
    }
    // (finite: a finite distance is a square root, far below half the floating range)
    let far = 2.0 * reach;
    let segment: Curve = create_line_segment(ray.origin, ray.origin + ray.direction * far)?.into();
    let along_ray = |p: Point3| (p - ray.origin).dot(ray.direction);
    // each point found, with the face it was found on, whether in closed form (a plane's), and
    // the face's class of it where that is told already
    let mut points: Vec<(FaceId, Point3, bool, FaceClass)> = Vec::new();
    // each stretch the ray lies along a face: the face and its range along the ray
    let mut stretches: Vec<(FaceId, f64, f64)> = Vec::new();
    let mut ends: Vec<(FaceId, Point3)> = Vec::new();
    // the faces the solve at the zone tolerance was asked of
    let mut solved_on: Vec<FaceId> = Vec::new();
    // how far from a face a point either solve gives can lie: the larger of their tolerances
    let solve_reach = tolerance.max(CURVE_TOLERANCE);
    let far_end = ray.origin + ray.direction * far;
    for &f in &faces {
        let face_box = if let Some(face_box) = kept.boxes.get(&f) {
            *face_box
        } else {
            let face_box = face_ray_box(k, b, f)?;
            kept.boxes.insert(f, face_box);
            face_box
        };
        if ray_clear_of_box(face_box, ray, solve_reach) {
            continue;
        }
        match plane_crossing(b, f, ray, far, solve_reach)? {
            PlaneCrossing::Solve => {}
            PlaneCrossing::Clear => continue,
            PlaneCrossing::At(at) => {
                points.extend(at.into_iter().map(|p| (f, p, true, None)));
                continue;
            }
            PlaneCrossing::OnSphere(at) => {
                points.extend(at.into_iter().map(|p| (f, p, false, None)));
                continue;
            }
            PlaneCrossing::OnWhole(at) => {
                let query = kept.query.get_or_insert_with(|| BrepQuery::of_brep(b));
                let mut on = Vec::new();
                let mut told = true;
                for p in at {
                    match round_place(k, b, query, f, p, (tolerance, solve_reach))? {
                        RoundPlace::On(class) => on.push((f, p, true, class)),
                        RoundPlace::Off => {}
                        RoundPlace::NearItsEnd => {
                            told = false;
                            break;
                        }
                    }
                }
                if told {
                    points.extend(on);
                    continue;
                }
            }
        }
        // each solve passed over where the segment is clear of a cylinder by its tolerance
        let within = !segment_clear_of_cylinder(b, f, ray.origin, far_end, tolerance)?;
        let plain = !segment_clear_of_cylinder(b, f, ray.origin, far_end, CURVE_TOLERANCE)?;
        // the face's trimmed cache, the costly part of a solve on a blend, is made by the first
        // solve of the face and kept for its others, this ray's and the next's
        let query = kept.query.get_or_insert_with(|| BrepQuery::of_brep(b));
        let mut solve = |tolerance: f64| {
            solved(
                query
                    .face_caches()
                    .with_services(k, b.reborrow(), |services| {
                        intersect_curve_face_on(k, &segment, services, f, tolerance)
                    }),
            )
        };
        let found = if within { solve(tolerance)? } else { None };
        if within {
            solved_on.push(f);
        }
        if let Some(found) = found {
            for curve in &found.curves {
                let interval = curve.natural_interval();
                let p = curve.evaluate_point(k, interval.min())?;
                let q = curve.evaluate_point(k, interval.max())?;
                let (s, t) = (along_ray(p), along_ray(q));
                stretches.push((f, s.min(t), s.max(t)));
                for (end, at) in [(p, s), (q, t)] {
                    if at > tolerance && at < far - tolerance {
                        ends.push((f, end));
                    }
                }
            }
            points.extend(found.points.into_iter().map(|p| (f, p, false, None)));
        }
        // the 0.001 solve finds the shallow crossings the zone-tolerance one misses; its
        // points off the body fail the boundary check below
        if plain {
            if let Some(found) = solve(CURVE_TOLERANCE)? {
                points.extend(found.points.into_iter().map(|p| (f, p, false, None)));
            }
        }
    }
    // the solve runs a stretch on to the end of the face's surface, past the face's own edges, and
    // leaves it out where its middle is off the face
    if every_end {
        stretches.clear();
        ends.clear();
        for f in solved_on {
            for [s, t] in stretches_on_face(k, b, &segment, f, tolerance)? {
                let (p, q) = (segment.evaluate_point(k, s)?, segment.evaluate_point(k, t)?);
                let (s, t) = (along_ray(p), along_ray(q));
                stretches.push((f, s.min(t), s.max(t)));
                for (end, at) in [(p, s), (q, t)] {
                    if at > tolerance && at < far - tolerance {
                        ends.push((f, end));
                    }
                }
            }
        }
    }
    if points.is_empty() && ends.is_empty() {
        return Ok(Vec::new());
    }
    // each hit with its face's place in `faces`, for ties
    let mut hits: Vec<(Option<usize>, FaceHit)> = Vec::new();
    let query: &BrepQuery<'static> = kept.query.get_or_insert_with(|| BrepQuery::of_brep(b));
    let on_stretch = |face: FaceId, at: f64| {
        stretches
            .iter()
            .any(|&(g, s, t)| g == face && at >= s - tolerance && at <= t + tolerance)
    };
    // another stretch of the face starts where this one ends (split at its seam or pole)
    let goes_on = |face: FaceId, end: Point3| {
        ends.iter()
            .filter(|&&(g, p)| g == face && p.distance(end) <= 2.0 * tolerance)
            .count()
            > 1
    };
    // a stretch's end where the ray goes into or out of its face
    for &(f, end) in &ends {
        let at = along_ray(end);
        let entity = query.entity_at(k, b, end, tolerance)?;
        let seam_or_pole = match entity {
            Some(EntityRef::Edge(e)) => edge::face_on_both_sides(b, e, f)?,
            Some(EntityRef::Vertex(v)) => vertex::is_on_pole(k, b.edit()?, v)?,
            _ => false,
        };
        let crossing = if seam_or_pole {
            !goes_on(f, end)
        } else {
            match entity {
                Some(EntityRef::Face(g)) => g == f,
                Some(EntityRef::Edge(_) | EntityRef::Vertex(_)) if every_end => true,
                // a rim grazed: the face beyond the edge lies along the ray there too
                Some(EntityRef::Edge(e)) => edge::faces(b, e, None)?
                    .into_iter()
                    .any(|g| g != f && on_stretch(g, at)),
                _ => false,
            }
        };
        if crossing {
            add_hit(&mut hits, &faces, (f, None), end, at, tolerance);
        }
    }
    for (found_on, point, closed_form, class) in points {
        let distance = hit_distance(along_ray(point))?;
        let mut enters = None;
        let class = match class {
            Some(class) => Some(class),
            None => face_class(k, b, found_on, point, tolerance)?,
        };
        let entity = match class {
            Some((PointClassType::Face, uv)) => {
                enters = goes_in(k, b, found_on, uv, ray)?;
                Some(EntityRef::Face(found_on))
            }
            // a plane's crossing off its face, by more than the tolerance from its boundary:
            // no hit of that face's, and any other face there is crossed by its own
            Some((PointClassType::Unknown, _)) if closed_form => continue,
            _ => query.entity_at(k, b, point, tolerance)?,
        };
        let faces_there = match entity {
            Some(EntityRef::Vertex(v)) => vertex::faces(b, v)?,
            Some(EntityRef::Edge(e)) => edge::faces(b, e, None)?,
            Some(EntityRef::Face(f)) => vec![f],
            _ => Vec::new(),
        };
        for face in faces_there {
            if !on_stretch(face, distance) {
                add_hit(
                    &mut hits,
                    &faces,
                    (face, enters),
                    point,
                    distance,
                    tolerance,
                );
            }
        }
    }
    hits.sort_by(|(r, p), (s, q)| p.distance.total_cmp(&q.distance).then(r.cmp(s)));
    Ok(hits.into_iter().map(|(_, h)| h).collect())
}

/// The class of `point`, found on face `f`, by the face's own classifier (`SmFace::PointClassify`
/// at `tolerance`, on the parameters of the surface point nearest it, which must lie within
/// `tolerance`): [`PointClassType::Face`] inside it, away from its boundary, a point the B-rep's
/// boundary solve ([`BrepQuery::entity_at`]) would place on the face too, at a fraction of its
/// cost (one face's loops, not the whole B-rep's trees); [`PointClassType::Edge`] /
/// [`PointClassType::Vertex`] on its boundary within `tolerance`; [`PointClassType::Unknown`]
/// off it. `None` when the classifier cannot say (no surface point within `tolerance` of
/// `point`, a refusal). With it the parameters of that surface point.
///
/// # Errors
///
/// A cancellation.
fn face_class(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    f: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<Option<(PointClassType, Point2)>> {
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(None);
    };
    let Ok(nearest) = surface_closest_point(k, surface, point) else {
        return Ok(None);
    };
    let Some(&uv) = nearest.uvs.first() else {
        return Ok(None);
    };
    let on_surface = qf1::probe(surface.evaluate_point(k, uv))?;
    if !on_surface.is_some_and(|p| p.distance(point) <= tolerance) {
        return Ok(None);
    }
    let Some(source) = qf1::probe(b.face(f).map(|face| face.tolerance))? else {
        return Ok(None);
    };
    let mut pc = PointClassification::new(tolerance);
    let options = crate::query::face::p2::PointClassifyOptions {
        src_zone_tol_3d: source,
        ..Default::default()
    };
    let classified = qf1::probe(crate::query::face::p2::point_classify_live(
        k,
        b.reborrow(),
        f,
        uv,
        &mut pc,
        options,
        None,
    ))?;
    Ok(classified.map(|()| (pc.point_class(), uv)))
}

/// The class of a point by a face's own classifier, with the point's parameters on the face's
/// surface ([`face_class`]); `None` where that is not told.
type FaceClass = Option<(PointClassType, Point2)>;

/// Where a crossing of a whole torus or cone lies against the face on it ([`round_place`]).
enum RoundPlace {
    /// On the face, away from its ends, with its class there.
    On(FaceClass),
    /// Off the face: none of its hits.
    Off,
    /// At an end of the face or a little beyond it: the solves, which keep to the face, decide.
    NearItsEnd,
}

/// Where `point`, a crossing of the whole torus or cone that face `f` is part of, lies against
/// the face. A round runs into its neighbours without a corner, so a little past its end the
/// torus is still within `tolerance` of the face beside it: taken as a hit, a crossing there
/// would be a second one a hair from that face's own. `tolerance` is the B-rep's and `reach` that
/// of the solves; a point within ten times `reach` of the face's surface, but not on it, counts
/// as near its end.
///
/// # Errors
///
/// A cancellation, and a failure of the B-rep's boundary solve.
fn round_place(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    query: &BrepQuery<'static>,
    f: FaceId,
    point: Point3,
    (tolerance, reach): (f64, f64),
) -> Result<RoundPlace> {
    let class = face_class(k, b, f, point, tolerance)?;
    match class {
        Some((PointClassType::Face, _)) => return Ok(RoundPlace::On(class)),
        Some((PointClassType::Unknown, _)) => return Ok(RoundPlace::Off),
        // the seam of a round that goes all the way round is no end of it
        Some(_) => {
            if let Some(EntityRef::Edge(e)) = query.entity_at(k, b, point, tolerance)? {
                if edge::face_on_both_sides(b, e, f)? {
                    return Ok(RoundPlace::On(class));
                }
            }
            return Ok(RoundPlace::NearItsEnd);
        }
        None => {}
    }
    // the surface a round is held on ends with the round, so a point past its end is off it
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(RoundPlace::NearItsEnd);
    };
    let nearest = qf1::probe(surface_closest_point(k, surface, point))?;
    let Some(&uv) = nearest.as_ref().and_then(|n| n.uvs.first()) else {
        return Ok(RoundPlace::NearItsEnd);
    };
    let on_surface = qf1::probe(surface.evaluate_point(k, uv))?;
    if on_surface.is_some_and(|p| p.distance(point) > 10.0 * reach) {
        Ok(RoundPlace::Off)
    } else {
        Ok(RoundPlace::NearItsEnd)
    }
}

/// Whether `ray` goes into the material (`true`) or out of it where it crosses face `f` at the
/// parameters `uv` ([`FaceHit::enters`]): the ray against the face's normal on its void side.
/// `None` for a face with material on both sides or on neither, a crossing at less than about 3°
/// (`|n·d| < 0.05`), and a normal or a side that is not told.
///
/// # Errors
///
/// A cancellation.
fn goes_in(k: &Kernel, b: &Brep, f: FaceId, uv: Point2, ray: Ray) -> Result<Option<bool>> {
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(None);
    };
    let Some(Some(void)) = qf1::probe(void_side_orientation(b, f))? else {
        return Ok(None);
    };
    let normal = qf1::probe(surface.evaluate_normal(k, uv, Side::Left, Side::Left))?;
    let Some(normal) = normal.and_then(|n| n.unitize().ok()) else {
        return Ok(None);
    };
    let across = normal.dot(ray.direction);
    if across.is_nan() || across.abs() < 0.05 {
        return Ok(None);
    }
    // into the material: against the normal of the void side
    Ok(Some((across < 0.0) == (void == OrientType::Same)))
}

/// What [`plane_crossing`] found.
enum PlaneCrossing {
    /// Not answered in closed form: the solves decide.
    Solve,
    /// The ray's segment passes the plane farther off than the reach: no point.
    Clear,
    /// The segment crosses the surface at these points (a plane once, a cylinder's or a cone's
    /// side at most twice, a torus at most four times), none of them within the reach of the
    /// segment's ends.
    At(Vec<Point3>),
    /// As [`Self::At`], on a sphere. At a pole the face's own classifier may not place a point,
    /// so one it does not know is the B-rep's boundary solve to place, as a solve's is.
    OnSphere(Vec<Point3>),
    /// As [`Self::At`], on the whole of a torus or of a cone that leans, which the face may be a
    /// part of: each point still has to be placed against the face ([`round_place`]).
    OnWhole(Vec<Point3>),
}

/// The crossings `at`, distances along `ray`, of a round side in closed form, as
/// [`plane_crossing`] answers them: `None` is the solves' to decide.
fn round_crossing(
    at: Option<Vec<f64>>,
    ray: Ray,
    far: f64,
    reach: f64,
    found: fn(Vec<Point3>) -> PlaneCrossing,
) -> PlaneCrossing {
    let Some(at) = at else {
        return PlaneCrossing::Solve;
    };
    // a crossing within the reach of either end is the solves' to judge; one past the
    // segment by more is none of the segment's
    if at
        .iter()
        .any(|&t| (t.abs() <= reach) || ((t - far).abs() <= reach))
    {
        return PlaneCrossing::Solve;
    }
    let on: Vec<Point3> = at
        .into_iter()
        .filter(|&t| t > 0.0 && t < far)
        .map(|t| ray.origin + ray.direction * t)
        .collect();
    if on.is_empty() {
        PlaneCrossing::Clear
    } else {
        found(on)
    }
}

/// Where `ray`, over `0..far`, crosses the surface face `f` lies on, without a solve, for a
/// plane, a cylinder, a cone, a sphere, a torus or the round of a circular edge
/// ([`circle_round_crossings`]): [`PlaneCrossing::Clear`] when it does not come within `reach`
/// of it there, [`PlaneCrossing::At`] the crossings ([`PlaneCrossing::OnWhole`] on a torus, a
/// cone that leans, or such a round).
/// [`PlaneCrossing::Solve`] (the solves decide) for a face on any other surface; a ray lying
/// within about 3° of a plane (`|n·d| < 0.05`), of a cylinder's axis or of a cone's side, or
/// passing within `reach` of a round side without crossing it clearly, where the solves find
/// stretches and grazes ([`crate::surface::cone::Cone::line_crossings`]); and a crossing within
/// `reach` of either end of the segment. Whether a crossing is on the face is the face's to say
/// ([`face_class`]).
///
/// # Errors
///
/// A cancellation.
fn plane_crossing(b: &Brep, f: FaceId, ray: Ray, far: f64, reach: f64) -> Result<PlaneCrossing> {
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(PlaneCrossing::Solve);
    };
    let plane = match surface.kind() {
        SurfaceKind::Plane(plane) => plane,
        SurfaceKind::Cone(cone) => {
            let at = cone.line_crossings(ray.origin, ray.direction, reach);
            let found = if cone.is_cylinder() {
                PlaneCrossing::At
            } else {
                PlaneCrossing::OnWhole
            };
            return Ok(round_crossing(at, ray, far, reach, found));
        }
        SurfaceKind::Sphere(sphere) => {
            let at = sphere.line_crossings(ray.origin, ray.direction, reach);
            return Ok(round_crossing(at, ray, far, reach, PlaneCrossing::OnSphere));
        }
        SurfaceKind::Torus(torus) => {
            let at = torus.line_crossings(ray.origin, ray.direction, reach);
            return Ok(round_crossing(at, ray, far, reach, PlaneCrossing::OnWhole));
        }
        // a fillet round a circular edge is the revolved arc it was made as, with its torus
        _ => {
            let at = qf1::probe(circle_round_crossings(
                surface,
                ray.origin,
                ray.direction,
                reach,
            ))?
            .flatten();
            return Ok(round_crossing(at, ray, far, reach, PlaneCrossing::OnWhole));
        }
    };
    let (origin, normal, _) = plane.is_planar();
    let across = normal.dot(ray.direction);
    if across.is_nan() || across.abs() < 0.05 {
        return Ok(PlaneCrossing::Solve);
    }
    let at = normal.dot(origin - ray.origin) / across;
    if !at.is_finite() {
        return Ok(PlaneCrossing::Solve);
    }
    // (the plane farther than `reach` from the whole segment: no point within it)
    if at * across.abs() < -reach || (at - far) * across.abs() > reach {
        return Ok(PlaneCrossing::Clear);
    }
    if at <= reach || at >= far - reach {
        return Ok(PlaneCrossing::Solve);
    }
    Ok(PlaneCrossing::At(vec![ray.origin + ray.direction * at]))
}

/// Whether `ray` passes clear of a box that holds face `f`, grown by
/// [`Extent3d::meets_ray`]'s margin for `reach`, which is ten times `reach` at least. No point
/// of the ray is then within `reach` of the face, so [`face_hits`]' solves of it would find
/// neither a point nor a stretch. The box of a face on a plane is that of its vertices and
/// edges ([`qf1::calculate_bounding_box`]), grown by the face's tolerance as the B-rep's box
/// grows it ([`calculate_bounding_box`]): the face lies between its edges, which may lie off
/// its plane by that much. That of any other face is its surface's certified box over the
/// face's UV domain ([`Surface::certified_bounding_box`]), the domain the solves run over; a
/// blend's is the box of its net's control points over that domain
/// ([`crate::nurbs::b_spline_surface::BSplineSurface::piece_box`], whose hull holds the net
/// there), grown by the net's certified bound from the definition, so it holds the true
/// surface and not just the net.
/// Only ever a saving: a face with no such box, or an empty one, is not ruled out.
///
/// # Errors
///
/// A cancellation.
#[cfg(test)]
fn ray_clear_of_face(k: &Kernel, b: &Brep, f: FaceId, ray: Ray, reach: f64) -> Result<bool> {
    Ok(ray_clear_of_box(face_ray_box(k, b, f)?, ray, reach))
}

/// Whether `ray` passes clear of `face_box` ([`face_ray_box`]) as [`ray_clear_of_face`] asks:
/// never for no box or an empty one.
fn ray_clear_of_box(face_box: Option<Extent3d>, ray: Ray, reach: f64) -> bool {
    face_box.is_some_and(|face_box| {
        !face_box.has_negative_volume() && !face_box.meets_ray(ray.origin, ray.direction, reach)
    })
}

/// The box [`ray_clear_of_face`] tests face `f` by: a function of the face alone, so a caller
/// casting many rays makes it once ([`KeptRays`]). `None` when the face has none.
///
/// # Errors
///
/// A cancellation.
fn face_ray_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<Extent3d>> {
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(None);
    };
    let face_box = if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        let Some(tolerance) = qf1::probe(face::p2::tolerance(b, f))? else {
            return Ok(None);
        };
        qf1::probe(qf1::calculate_bounding_box(k, b, f, false))?.map(|mut face_box| {
            face_box.expand_absolute(tolerance.max(0.0));
            face_box
        })
    } else {
        let Some(domain) = qf1::probe(face::p2::uv_domain(b, f))? else {
            return Ok(None);
        };
        match surface.kind() {
            // the net lies in the hull of its control points over the domain, and the
            // definition (the true surface) within the bound of the net's point at the same
            // parameters, so the control points' box grown by the bound holds the definition
            SurfaceKind::ProceduralBlend(blend) if blend.bound().is_finite() => blend
                .net()
                .piece_box(&domain)
                .filter(Extent3d::is_defined)
                .map(|mut net_box| {
                    net_box.expand_absolute(blend.bound());
                    net_box
                }),
            _ => qf1::probe(surface.certified_bounding_box(k, &domain))?.flatten(),
        }
    };
    Ok(face_box)
}

/// Whether the segment from `a` to `end` passes clear of the cylinder face `f` lies on: farther
/// than `reach` from the whole cylinder ([`crate::surface::cone::Cone::segment_misses_by`]). No
/// point of the segment is then within `reach` of the face, so a solve of it within `reach`
/// would find neither a point nor a stretch (as for [`ray_clear_of_face`]). A ray along the axis of a bore (a hole's, square to the face it is drilled in),
/// which a box does not rule out once the bore is not square to the world's axes and which
/// the solves are slow to settle beside the bore's wall, is answered without them. `false` for
/// a face on any other surface: only ever a saving.
///
/// # Errors
///
/// A cancellation.
fn segment_clear_of_cylinder(
    b: &Brep,
    f: FaceId,
    a: Point3,
    end: Point3,
    reach: f64,
) -> Result<bool> {
    let Some(Some(surface)) = qf1::probe(face::p2::surface(b, f))? else {
        return Ok(false);
    };
    Ok(matches!(surface.kind(), SurfaceKind::Cone(c) if c.segment_misses_by(a, end, reach)))
}

/// The distance of a hit from `along`, a solved point's distance along the ray: at least 0 (a
/// point within the solve's zero behind the origin is at the origin).
///
/// # Errors
///
/// [`QueryFailure::Defect`] for a distance that is not finite.
fn hit_distance(along: f64) -> Result<f64> {
    if !along.is_finite() {
        return Err(SolidError::query(
            OP_FACE_HITS,
            QueryFailure::Defect {
                why: "a point a curve/face solve gave on the ray's finite segment is at no finite distance along the ray",
            },
        ));
    }
    Ok(along.max(0.0))
}

/// Adds the hit of `face` at `point` to [`face_hits`]' `hits`, with the face's place in
/// `faces`, unless `face` has one within twice `tolerance` of it: two solved points of one
/// crossing are each within the tolerance of it.
fn add_hit(
    hits: &mut Vec<(Option<usize>, FaceHit)>,
    faces: &[FaceId],
    (face, enters): (FaceId, Option<bool>),
    point: Point3,
    distance: f64,
    tolerance: f64,
) {
    let again = hits
        .iter()
        .any(|(_, h)| h.face == face && h.point.distance(point) <= 2.0 * tolerance);
    if !again {
        hits.push((
            faces.iter().position(|&g| g == face),
            FaceHit {
                face,
                point,
                distance,
                enters,
            },
        ));
    }
}

/// A curve/face solve's hits, none for its [`IntersectFailure::NoIntersection`].
fn solved(found: Result<CurveHits>) -> Result<Option<CurveHits>> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(e)
            if matches!(
                e.intersect_failure(),
                Some(IntersectFailure::NoIntersection)
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// A B-rep's queries over its cache: the identities and the `SM_OC_BREP` cache, which
/// upstream builds when a query first needs it and keeps on the B-rep
/// (`SmSAGObject::CacheMakeOrValidate`). Keep one per B-rep state and reuse it across
/// queries; edits to the B-rep invalidate it.
pub struct BrepQuery<'a> {
    identity: ProvenBrepIdentity<'a>,
    cache: OnceCell<BrepCache>,
    /// The face surface caches the classification solves made, kept for the next solve
    /// as upstream keeps them on the surfaces (`smsurf_GetSurfaceCache`).
    face_caches: KeptFaceCaches,
    bbox: OnceCell<Extent3d>,
    /// The box [`Self::is_clear_of`] tests by, `None` where a face has no certified one.
    holding_box: OnceCell<Option<Extent3d>>,
    /// The body's cylinders ([`body_cylinders`]), read at the first classification that fires
    /// rays and kept for the next (not upstream).
    cylinders: OnceCell<Vec<(Point3, Vec3, f64)>>,
    /// The body's edges with their curves' boxes ([`edge_boxes`]), read and kept as `cylinders`
    /// is (not upstream).
    edge_boxes: OnceCell<Vec<(crate::topology::EdgeId, Extent3d)>>,
}

impl core::fmt::Debug for BrepQuery<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BrepQuery")
            .field("identity", &self.identity)
            .field("cache", &self.cache)
            .finish_non_exhaustive()
    }
}

impl Default for BrepQuery<'static> {
    /// The queries of a B-rep with the default identities ([`BrepIdentity::default`]).
    fn default() -> Self {
        Self::new(BrepIdentity::default())
    }
}

impl BrepQuery<'static> {
    /// Queries of `b` at [`BrepId`] `0`, resolving records by `b`'s naming scheme and
    /// proven producer geometry-owner identities (`Brep::geometry_owner_keys`).
    #[must_use]
    pub fn of_brep(b: &Brep) -> Self {
        Self::of_brep_with_id(BrepId::from_index(0), b)
    }

    /// Queries of `b` at `brep_id`, resolving records by `b`'s naming scheme and proven
    /// producer geometry-owner identities (`Brep::geometry_owner_keys`).
    #[must_use]
    pub fn of_brep_with_id(brep_id: BrepId, b: &Brep) -> Self {
        Self::from_proven(BrepIdentity::of_brep_with_id(brep_id, b))
    }
}

impl<'a> BrepQuery<'a> {
    /// The queries of the B-rep with `identity`; its cache is built on first use.
    #[must_use]
    pub const fn new(identity: BrepIdentity<'a>) -> Self {
        Self::from_proven(ProvenBrepIdentity::plain(identity))
    }

    /// The queries of the B-rep with `identity` (proven overrides included).
    #[must_use]
    pub const fn from_proven(identity: ProvenBrepIdentity<'a>) -> Self {
        Self {
            identity,
            holding_box: OnceCell::new(),
            cache: OnceCell::new(),
            face_caches: KeptFaceCaches::new(),
            bbox: OnceCell::new(),
            cylinders: OnceCell::new(),
            edge_boxes: OnceCell::new(),
        }
    }

    /// Queries of `b` with `identity` as the base naming, overriding edge/face keys where
    /// `b` records a proven producer geometry-owner key (`Brep::geometry_owner_keys`)
    /// ([`ProvenBrepIdentity::new`]).
    #[must_use]
    pub fn with_proven_owners(identity: BrepIdentity<'a>, b: &Brep) -> Self {
        Self::from_proven(ProvenBrepIdentity::new(identity, b))
    }

    /// The queries over a cache the caller already holds for the B-rep.
    #[must_use]
    pub fn with_cache(identity: BrepIdentity<'a>, cache: BrepCache) -> Self {
        Self {
            identity: ProvenBrepIdentity::plain(identity),
            cache: OnceCell::from(cache),
            holding_box: OnceCell::new(),
            face_caches: KeptFaceCaches::new(),
            bbox: OnceCell::new(),
            cylinders: OnceCell::new(),
            edge_boxes: OnceCell::new(),
        }
    }

    /// The kept face caches of this query.
    #[must_use]
    pub const fn face_caches(&self) -> &KeptFaceCaches {
        &self.face_caches
    }

    /// Cached 3D bounding box of `b` with default options.
    ///
    /// # Errors
    ///
    /// Those of [`calculate_bounding_box`].
    pub fn bounding_box(&self, k: &Kernel, b: &mut Brep) -> Result<Extent3d> {
        if let Some(&bbox) = self.bbox.get() {
            return Ok(bbox);
        }
        let bbox = calculate_bounding_box(k, b, BoundingBoxOptions::default())?;
        Ok(*self.bbox.get_or_init(|| bbox))
    }

    /// (Not upstream) Whether `point` lies further than `tolerance` from a box that holds the whole
    /// of `b`, made once for the query. A point that does is in `b`'s infinite region, whatever a
    /// ray from it would meet. The box is [`Self::bounding_box`] widened by each face's certified
    /// box ([`face_ray_box`]) grown by the face's tolerance: the loose one holds a face linear in one direction by its edges
    /// alone, past which it can bulge (#30729), and an offset face by the normals at the corners of
    /// their range alone. `false` where a face has no certified box.
    ///
    /// # Errors
    ///
    /// A cancellation.
    pub(crate) fn is_clear_of(
        &self,
        k: &Kernel,
        b: &mut Brep,
        point: Point3,
        tolerance: f64,
    ) -> Result<bool> {
        let holding = if let Some(&kept) = self.holding_box.get() {
            kept
        } else {
            let made = self.make_holding_box(k, b)?;
            *self.holding_box.get_or_init(|| made)
        };
        Ok(holding.is_some_and(|x| !x.contains_point(point, tolerance)))
    }

    /// The box of [`Self::is_clear_of`].
    ///
    /// # Errors
    ///
    /// A cancellation.
    fn make_holding_box(&self, k: &Kernel, b: &mut Brep) -> Result<Option<Extent3d>> {
        let Some(mut held) = qf1::probe(self.bounding_box(k, b))? else {
            return Ok(None);
        };
        let Some(faces) = qf1::probe(bp1::faces(b, None))? else {
            return Ok(None);
        };
        for f in faces {
            k.check_cancelled(OP_CLASSIFY)?;
            let certified = face_ray_box(k, b, f)?.filter(|x| !x.has_negative_volume());
            let tolerance = qf1::probe(face::p2::tolerance(b, f))?;
            let (Some(mut face_box), Some(tolerance)) = (certified, tolerance) else {
                return Ok(None);
            };
            face_box.expand_absolute(tolerance.max(0.0));
            held = held.union(&face_box);
        }
        Ok(Some(held))
    }

    /// The base identities (without proven overrides).
    #[must_use]
    pub const fn identity(&self) -> BrepIdentity<'a> {
        self.identity.base()
    }

    /// The effective [`BrepIdentity`], including any proven geometry-owner overrides
    /// recorded on the B-rep when built with [`Self::of_brep`] or
    /// [`Self::with_proven_owners`] (the same as [`BrepIdentity::of_brep`]'s
    /// [`ProvenBrepIdentity::identity`]).
    #[must_use]
    pub fn effective_identity(&self) -> BrepIdentity<'_> {
        self.identity.identity()
    }

    /// The cache of `b`, built keyed by the identities when first asked for.
    ///
    /// # Errors
    ///
    /// Those of [`make_brep_cache`].
    pub fn cache(&self, k: &Kernel, b: &Brep) -> Result<&BrepCache> {
        if let Some(cache) = self.cache.get() {
            return Ok(cache);
        }
        let identity = self.effective_identity();
        let cache = make_brep_cache(k, CacheSource::Brep(b), identity.keys)?;
        Ok(self.cache.get_or_init(|| cache))
    }

    /// Mutable ray solve used by region nesting after stitching. Keeps lazy trim
    /// preparation in the original solve order. A distance limit only clips the ray;
    /// inside it the query still returns the nearest geometric hit.
    pub(crate) fn ray_fire_live(
        &self,
        k: &Kernel,
        b: &mut Brep,
        start: Point3,
        direction: Vec3,
        tolerance: f64,
        limit: Option<f64>,
    ) -> Result<crate::topology::brep::p2::RayFireResult> {
        let identity = self.effective_identity();
        let cache = self.cache(k, b)?;
        let bbox = self.bounding_box(k, b)?;
        crate::topology::brep::p2::ray_fire_with_bbox_and_solver(
            k,
            b,
            bbox,
            start,
            direction,
            tolerance,
            limit,
            |b, point, options| {
                solve_mutable_brep_point_kept(
                    k,
                    b,
                    &identity,
                    cache,
                    &self.face_caches,
                    point,
                    options,
                )
            },
        )
    }

    /// (Not upstream) The first face of `b` that `ray` meets, with the (u, v) of the face's
    /// surface there, the surface's point and the distance along the ray; `None` when the ray
    /// meets no face. The hits are the ray fire's solve ([`bp2::ray_fire`]'s: the B-rep point
    /// solve, [`SolverOperation::Rayfire`], every solution), each a face's surface met by the
    /// ray (`GlobalLineIntersect`) inside the face's trim, at the B-rep's zone tolerance
    /// ([`brep_zone_tol_3d`]) plus the face's own, and no farther behind the origin than the
    /// solve's zero. Each is a hit of the faces at its point as [`face_hits`] finds them:
    /// those of the vertex, edge or face there at the zone tolerance, else those of the
    /// solution's own vertex, edge or face (a ray through a seam, an edge or a corner meets
    /// each face there). The first is the nearest, and of hits at one distance the one on
    /// the first face in `b`'s face order (`GetFaces`), as `face_hits` orders them. Its
    /// (u, v) is the solution's when the solution is on that face, else that of the face's
    /// surface point nearest the ray's point there; a face without one is passed over for
    /// the next hit. Its distance is the solution's, clamped at 0 (a hit within the solve's
    /// zero behind the origin is at the origin), and its point is the surface's at its
    /// (u, v). A sheet is hit from either side. The solve may make missing UV trim curves
    /// on `b`, as a ray fire does.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a hit face without a surface; those of the cache, the
    /// solve and the surface's evaluation.
    pub fn first_face_hit(&self, k: &Kernel, b: &mut Brep, ray: Ray) -> Result<Option<FaceRayHit>> {
        let cache = self.cache(k, b)?;
        self.first_face_hit_in(k, &mut BrepEdit::new(b), cache, &self.face_caches, ray)
    }

    /// (Not upstream) [`Self::first_face_hit`] walking `cache`, a B-rep cache of `b` that its
    /// caller keeps between rays (made as [`Self::cache`] makes it, for `b` as it is now),
    /// with the face surface caches `faces` holds from earlier solves of `b` unchanged since
    /// (kept for the next as this query keeps its own), instead of the ones this query
    /// makes: the same hit, without the trees of every face, and a face's trimmed cache,
    /// made again for each ray.
    ///
    /// # Errors
    ///
    /// As [`Self::first_face_hit`].
    pub fn first_face_hit_in(
        &self,
        k: &Kernel,
        b: &mut BrepEdit<'_>,
        cache: &BrepCache,
        faces: &KeptFaceCaches,
        ray: Ray,
    ) -> Result<Option<FaceRayHit>> {
        let tolerance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
        let identity = self.effective_identity();
        let vectors = [ray.direction];
        let solutions = solve_mutable_brep_point_kept(
            k,
            b.reborrow(),
            &identity,
            cache,
            faces,
            ray.origin,
            TopologySolveOptions {
                operation: SolverOperation::Rayfire,
                requested: SolutionRequested::All,
                tolerance_3d: tolerance,
                best_answer_so_far_sq: BIG_DOUBLE,
                opt_vectors: &vectors,
            },
        )?;
        let order = bp1::faces(b, None)?;
        let rank = |f: FaceId| order.iter().position(|&g| g == f).unwrap_or(usize::MAX);
        let all = solutions.as_slice();
        // nearest first; the solutions at one distance are taken together, and those of a
        // farther distance only when no nearer one gives a hit
        let mut nearest_first: Vec<(f64, usize)> = all
            .iter()
            .enumerate()
            .map(|(index, solution)| (solution.start.solution_value, index))
            .collect();
        nearest_first.sort_by(|p, q| p.0.total_cmp(&q.0));
        for at_one_distance in nearest_first.chunk_by(|p, q| p.0.total_cmp(&q.0).is_eq()) {
            // the faces at each solution's point as `face_hits` finds them: those of the
            // vertex, edge or face there at the zone tolerance (`entity_at`, its errors
            // returned as `face_hits` returns them), else those of the solution's own
            // vertex, edge or face
            let mut met: Vec<(usize, FaceId, f64, usize)> = Vec::new();
            for &(distance, index) in at_one_distance {
                let Some(solution) = all.get(index) else {
                    continue;
                };
                let on_ray = ray.origin + ray.direction * distance;
                let entity = match self.entity_at_in(k, b, cache, faces, on_ray, tolerance)? {
                    Some(entity) => Some(entity),
                    None => solution
                        .objects
                        .first()
                        .copied()
                        .flatten()
                        .and_then(|object| bp2::cache_entity(object).ok()),
                };
                let faces = match entity {
                    Some(EntityRef::Vertex(v)) => vertex::faces(b, v).unwrap_or_default(),
                    Some(EntityRef::Edge(e)) => edge::faces(b, e, None).unwrap_or_default(),
                    Some(EntityRef::Face(f)) => vec![f],
                    _ => Vec::new(),
                };
                for face in faces {
                    met.push((rank(face), face, distance, index));
                }
            }
            // at one distance in `GetFaces` order, as `face_hits` orders its hits
            met.sort_by_key(|hit| hit.0);
            for (_, face, distance, index) in met {
                let Some(solution) = all.get(index) else {
                    continue;
                };
                let surface = face::p2::surface(b, face)?.ok_or_else(|| {
                    SolidError::invalid_input(OP_FIRST_HIT, "a face without a surface")
                })?;
                // the solution's (u, v) when it is a solution on this face; else that of
                // the surface's point nearest the ray's point there, and a face without
                // one is passed over
                let uv = match solution.objects.first().copied().flatten() {
                    Some(CacheObject::Face(f)) if f == face => {
                        Point2::new(solution.start.param(0)?, solution.start.param(1)?)
                    }
                    _ => {
                        let on_ray = ray.origin + ray.direction * distance;
                        let nearest = surface_closest_point(k, surface, on_ray).ok();
                        let Some(&uv) = nearest.as_ref().and_then(|n| n.uvs.first()) else {
                            continue;
                        };
                        uv
                    }
                };
                return Ok(Some(FaceRayHit {
                    face,
                    uv,
                    point: surface.evaluate_point(k, uv)?,
                    distance: distance.max(0.0),
                }));
            }
        }
        Ok(None)
    }

    /// (Not upstream) The lowest dimensional vertex, edge or face of `b` within `tolerance`
    /// of `point` (the boundary solve of [`Self::point_3d_classify`]); none when it is on no
    /// face.
    fn entity_at(
        &self,
        k: &Kernel,
        b: &mut BrepEdit<'_>,
        point: Point3,
        tolerance: f64,
    ) -> Result<Option<EntityRef>> {
        let cache = self.cache(k, b)?;
        self.entity_at_in(k, b, cache, &self.face_caches, point, tolerance)
    }

    /// [`Self::entity_at`] walking `cache` and `faces` ([`Self::first_face_hit_in`]'s).
    fn entity_at_in(
        &self,
        k: &Kernel,
        b: &mut BrepEdit<'_>,
        cache: &BrepCache,
        faces: &KeptFaceCaches,
        point: Point3,
        tolerance: f64,
    ) -> Result<Option<EntityRef>> {
        let identity = self.effective_identity();
        let solutions = solve_mutable_brep_point_kept(
            k,
            b.reborrow(),
            &identity,
            cache,
            faces,
            point,
            TopologySolveOptions {
                operation: SolverOperation::Intersect,
                requested: SolutionRequested::Single,
                tolerance_3d: tolerance,
                best_answer_so_far_sq: 0.0,
                opt_vectors: &[],
            },
        )?;
        let Some(object) = solutions
            .get(0)
            .and_then(|s| s.objects.first().copied().flatten())
        else {
            return Ok(None);
        };
        Ok(Some(bp2::cache_entity(object)?))
    }

    /// `SmBrep::Point3DClassify`: classifies `point` (zone tolerance
    /// `point_zone_tol_3d`) against `b`, the B-rep this query was built for. With
    /// `do_boundary_intersections` the lowest dimensional vertex, edge or face the point
    /// lies on (`BrepPointSolve`, `SM_SO_INTERSECT`, single solution) is the answer when
    /// there is one. Otherwise the region: the only one when there is one, else the
    /// region a ray fire ([`bp2::ray_fire`]) from the point finds along `+x` (then `-x`
    /// when that fails), then `+y`/`-y`, then `+z`/`-z`, then four oblique lines in both
    /// directions. Only a transverse hit in a face's interior, or a ray with no hit,
    /// settles a region, and only where the ray passes no edge within its tolerance before
    /// that hit. A ray with no hit that contradicts an edge or vertex hit before it waits for
    /// one more. A boundary hit can be a near miss snapped onto an edge or vertex, whose
    /// sectors need not contain the original ray. Ambiguous rays are passed over; the first
    /// one's region answers only where none of the fourteen rays settles it. The point's
    /// tolerance is used for the boundary test at the origin; remote ray solves use the
    /// body's zone tolerance, or the point's where that is narrower and the call asks for it
    /// ([`Kernel::ray_width`]). The ray
    /// fires may make missing UV trim curves on `b` (upstream's `const` method makes them
    /// too); a caller holding the B-rep shared classifies on a copy.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when no ray finds a region; those of the boundary solve, the region list
    /// and the classification load; errors of the ray fires that have no upstream
    /// status ([`SolidError::Unported`], a port invariant, a stale id), which are not
    /// treated as a missed ray.
    pub fn point_3d_classify(
        &self,
        k: &Kernel,
        b: &mut Brep,
        point: Point3,
        point_zone_tol_3d: f64,
        do_boundary_intersections: bool,
    ) -> Result<PointClassification<EntityRef>> {
        self.classify(
            k,
            Target::Own(b),
            point,
            point_zone_tol_3d,
            do_boundary_intersections,
        )
    }

    /// [`BrepQuery::point_3d_classify`] on `target`.
    fn classify(
        &self,
        k: &Kernel,
        mut target: Target<'_>,
        point: Point3,
        point_zone_tol_3d: f64,
        do_boundary_intersections: bool,
    ) -> Result<PointClassification<EntityRef>> {
        let identity = self.effective_identity();
        let BrepIdentity {
            brep_id,
            keys,
            owner_of,
        } = identity;

        // init output
        let mut pc = PointClassification::new(point_zone_tol_3d);
        pc.set_class_object(PointClassType::Unknown, None);
        pc.set_src_zone_tol_3d(point_zone_tol_3d);

        // Intersect the point with the boundary elements of the Brep
        if do_boundary_intersections {
            let options = TopologySolveOptions {
                operation: SolverOperation::Intersect,
                requested: SolutionRequested::Single,
                tolerance_3d: point_zone_tol_3d,
                best_answer_so_far_sq: 0.0,
                opt_vectors: &[],
            };
            // XSects point with the Brep verts, edges, and faces returning lowest dim
            // topology intersection found.
            // A face-owned surface cache needs mutable access to its actual face.
            // A shared target without faces cannot reach that lookup and can use
            // the read-only solver without copying the B-rep.
            let solutions = if matches!(&target, Target::Shared { .. })
                && target.shared().faces().ids().next().is_none()
            {
                let b = target.shared();
                let objects = BrepObjects {
                    preparation: None,
                    brep: b,
                    brep_id,
                    cache: Some(self.cache(k, b)?),
                    keys,
                    owner_of,
                };
                TopologySolver::brep_point_solve(
                    k,
                    &objects,
                    Some(CacheObject::Brep),
                    point,
                    options,
                )?
            } else {
                let b = target.mutable()?;
                let cache = self.cache(k, b)?;
                solve_mutable_brep_point_kept(
                    k,
                    b.into(),
                    &identity,
                    cache,
                    &self.face_caches,
                    point,
                    options,
                )?
            };

            // when the point is on a Brep Face
            if let Some(sol) = solutions.get(0) {
                // Just grab the first one -- we asked for Single.
                let object = sol.objects[0].ok_or_else(|| {
                    crate::error::Failure::new(OP_CLASSIFY, QueryFailure::Defect { why: "the B-rep point solve fills the first object slot of each solution it returns" }).with_status(crate::error::SM_ERR_NULL_POINTER).into_error()
                })?;
                pc.load_from_intersection(
                    point_zone_tol_3d,
                    bp2::cache_entity(object)?,
                    &sol.start,
                    0,
                    BIG_DOUBLE,
                )?;
                return Ok(pc);
            }
        } // end bDoBoundaryIntersections check

        // get Brep->Regions
        let regions = bp1::regions(target.shared(), None)?;

        // Check for special case where only one region exists then we
        // do not have to do any ray firing.
        if let [region] = regions.as_slice() {
            pc.set_class_object(PointClassType::Region, Some(EntityRef::Region(*region)));
            pc.set_gap_3d(0.0);
            pc.set_pre_snap_param(BIG_DOUBLE);
            return Ok(pc);
        }

        // Now do a ray fire to determine which region this lies in. Fire extra rays
        // only if the first rays fail: `Some(region)` on success (the region may be
        // none), `None` on failure.
        // (the solve of each ray fire builds the cache when needed; the face caches its
        // solves make are kept for the next, `bp2::ray_fire` on them)
        // the axes in firing order, those that graze a cylinder last
        let cylinders = if let Some(c) = self.cylinders.get() {
            c
        } else {
            let c = body_cylinders(target.shared())?;
            self.cylinders.get_or_init(|| c)
        };
        let zone_tol = brep_zone_tol_3d(k, target.shared(), SmallTopoType::NormalSize);
        let ray_tol = match k.ray_width {
            crate::kernel::RayWidth::OfBody => zone_tol,
            crate::kernel::RayWidth::AsAsked => zone_tol.min(point_zone_tol_3d),
        };
        let rays = classify_rays(cylinders, point, ray_tol);
        let edges = if let Some(edges) = self.edge_boxes.get() {
            edges
        } else {
            let edges = edge_boxes(k, target.shared())?;
            self.edge_boxes.get_or_init(|| edges)
        };
        // the region a ray finds, and how far its hit settles it; `None` where the ray fails
        let fire = |direction: Vec3| -> Result<Option<(Option<RegionId>, RayGrade)>> {
            // a hit's parameter is a length along the unit direction: the edges the ray passes
            // are measured along the same one
            let direction = direction.unitize()?;
            let b = target.mutable()?;
            let faces = RayFaces::default();
            let fired = self.cache(k, b).and_then(|cache| {
                let bbox = self.bounding_box(k, b)?;
                bp2::ray_fire_with_bbox_and_solver(
                    k,
                    b,
                    bbox,
                    point,
                    direction,
                    ray_tol,
                    None,
                    |b, point, options| {
                        ray::solve_with_ray_faces(
                            k,
                            b,
                            &identity,
                            cache,
                            &self.face_caches,
                            point,
                            options,
                            Some(&faces),
                        )
                    },
                )
            });
            let Some(fired) = native_failure(fired)? else {
                return Ok(None);
            };
            let hit = &fired.intersection;
            // the distance to what the ray meets, without end where it meets nothing
            let reach = hit.object().map_or(f64::INFINITY, |_| hit.pre_snap_param());
            let met = match hit.object() {
                Some(EntityRef::Edge(e)) => Some(e),
                _ => None,
            };
            // A ray that passes an edge before its hit is not certain (solidcraft#29727): it can
            // slip between the edge's faces, and miss the body's boundary there.
            // Nor is one whose hit lies in two face interiors of one solid (solidcraft#42329).
            let settles = self.ray_hit_is_certain(k, target.mutable()?, hit, direction, ray_tol)?
                && match (hit.point_class(), hit.object()) {
                    (PointClassType::Face, Some(EntityRef::Face(face))) => {
                        !faces.same_region_contact(target.shared(), point, face, hit.deviation())?
                    }
                    _ => true,
                };
            let grade = if settles {
                if hit.object().is_none() {
                    RayGrade::Missed
                } else {
                    RayGrade::Settled
                }
            } else if matches!(
                hit.object(),
                Some(EntityRef::Edge(_) | EntityRef::Vertex(_))
            ) {
                RayGrade::Boundary
            } else {
                RayGrade::Uncertain
            };
            let grade = if grade != RayGrade::Uncertain
                && passes_an_edge(k, target.shared(), edges, point, direction, reach, met)?
            {
                RayGrade::Uncertain
            } else {
                grade
            };
            Ok(Some((fired.region, grade)))
        };
        let region = region_from_rays(rays, fire)?;

        // load output
        pc.set_class_object(PointClassType::Region, Some(EntityRef::Region(region)));
        pc.set_deviation(0.0); // SM_USE_OLDTOL
        pc.set_pre_snap_param(BIG_DOUBLE);
        Ok(pc)
    }

    /// Whether the hit settles the start's region. Remote boundary hits are not certified
    /// crossings: local tolerances can promote a near miss to an edge or vertex. A face hit
    /// must be in the trim's interior and transverse to the ray, including on a periodic
    /// surface (a seam is still a boundary for this test).
    fn ray_hit_is_certain(
        &self,
        k: &Kernel,
        b: &mut Brep,
        hit: &PointClassification<EntityRef>,
        direction: Vec3,
        zone_tol_3d: f64,
    ) -> Result<bool> {
        match (hit.point_class(), hit.object()) {
            (PointClassType::Unknown, None) => Ok(true), // the ray missed the body
            (PointClassType::Face, Some(EntityRef::Face(f))) => {
                if self.on_face_boundary(k, b, f, hit.uv_param(), zone_tol_3d)? {
                    return Ok(false);
                }
                let Some(surface) = b.face(f)?.surface.as_ref() else {
                    return Ok(false);
                };
                let normal = native_failure(surface.evaluate_normal(
                    k,
                    hit.uv_param(),
                    Side::Left,
                    Side::Left,
                ))?;
                Ok(normal.is_some_and(|n| {
                    n.x.is_finite()
                        && n.y.is_finite()
                        && n.z.is_finite()
                        && n.length_squared() > crate::math::EFF_ZERO_SQ
                        && !n.is_perpendicular_to(direction, crate::math::EFF_ZERO_DEG)
                }))
            }
            _ => Ok(false),
        }
    }

    /// Whether `uv` of face `f` is outside the unambiguous interior, within the tolerances
    /// a ray's hits on the face are taken at. An unavailable classification is ambiguous.
    ///
    /// # Errors
    ///
    /// Cancellation and port errors of the classification.
    fn on_face_boundary(
        &self,
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        uv: Point2,
        zone_tol_3d: f64,
    ) -> Result<bool> {
        let mut pc = PointClassification::new(zone_tol_3d);
        let options = crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: zone_tol_3d,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..Default::default()
        };
        let classified = native_failure(
            self.face_caches
                .point_classify(k, b, f, uv, &mut pc, options),
        )?;
        Ok(classified.is_none() || pc.point_class() != PointClassType::Face)
    }
}

/// The B-rep's ray queries at a shell (`SmShell::RayFire`): the shape solve reads the
/// B-rep's geometry under these identities, without the B-rep's cache (a shape has
/// its own trees), and the hits are its vertices, edges and faces.
impl crate::topology::shell::ShellRayWorld<CacheObject> for BrepQuery<'_> {
    type Objects<'a>
        = BrepObjects<'a>
    where
        Self: 'a;

    fn objects<'a>(&'a self, brep: (BrepId, &'a Brep)) -> Result<BrepObjects<'a>> {
        let (brep_id, brep) = brep;
        let identity = self.effective_identity();
        if brep_id != identity.brep_id {
            return Err(SolidError::invalid_input(
                "query::brep::BrepQuery::objects",
                "ray fire on another B-rep than the query's",
            ));
        }
        Ok(BrepObjects {
            preparation: None,
            brep,
            brep_id,
            cache: None,
            keys: identity.keys,
            owner_of: identity.owner_of,
        })
    }

    fn objects_for_preparation<'a>(
        &'a self,
        brep: (BrepId, &'a Brep),
        preparation: &'a RayPreparation,
    ) -> Result<BrepObjects<'a>> {
        let mut objects = self.objects(brep)?;
        objects.preparation = Some(preparation);
        Ok(objects)
    }

    fn solve_shape_ray(
        &self,
        k: &Kernel,
        brep: &mut Brep,
        brep_id: BrepId,
        shape: &crate::geom::object::Shape,
        point: Point3,
        options: TopologySolveOptions<'_>,
    ) -> Result<crate::geom::solution_array::SolutionArray<CacheObject>> {
        let identity = self.effective_identity();
        if brep_id != identity.brep_id {
            return Err(SolidError::invalid_input(
                "query::brep::BrepQuery::solve_shape_ray",
                "ray fire on another B-rep",
            ));
        }
        ray::solve_mutable_ray(k, brep, &identity, shape, point, options)
    }

    fn class_entity(&self, object: CacheObject) -> Option<EntityRef> {
        bp2::cache_entity(object).ok()
    }
}

/// A B-rep an upstream `const` query may still edit (`PointClassify` attaches missing
/// UV trim curves, and `SetUVTrimCurve` raises the edge tolerances to fit them): the
/// caller's, lent mutably, where the edits persist as upstream; or one the caller holds
/// shared, edited on a private copy made at the first edit, whose edits are lost when
/// the query returns. Built with `From` from `&mut Brep` or `&Brep`.
#[derive(Debug)]
pub enum LazyBrep<'a> {
    /// The caller's B-rep, edited in place.
    Own(&'a mut Brep),
    /// A B-rep the caller holds shared.
    Shared {
        /// The caller's B-rep.
        source: &'a Brep,
        /// Its private copy, made at the first edit.
        copy: Option<Box<Brep>>,
    },
    /// A B-rep read only, with its UV trim curves made: an edit is not made, on it or on
    /// a copy; the query that would make one returns
    /// [`SolidError::PreparationRequired`] instead.
    Prepared(&'a Brep),
    /// The caller's B-rep, lent copy on write: its first edit takes the snapshot that
    /// [`Brep::with_rollback_on_write`] puts back.
    Edit(BrepEdit<'a>),
}

impl<'a> From<&'a mut Brep> for LazyBrep<'a> {
    fn from(b: &'a mut Brep) -> Self {
        Self::Own(b)
    }
}

impl<'a> From<&'a Brep> for LazyBrep<'a> {
    fn from(source: &'a Brep) -> Self {
        Self::Shared { source, copy: None }
    }
}

impl LazyBrep<'_> {
    /// The B-rep as it stands (the copy once made).
    #[must_use]
    pub fn get(&self) -> &Brep {
        match self {
            Self::Own(b) => b,
            Self::Shared { source, copy } => copy.as_deref().unwrap_or(source),
            Self::Prepared(b) => b,
            Self::Edit(b) => b,
        }
    }

    /// The B-rep to edit, copying a shared one first: a copy that stands for it
    /// ([`Brep::clone_standing_for_self`]: the same ids, its geometry's owners kept).
    ///
    /// # Errors
    ///
    /// Those of [`Brep::clone_standing_for_self`], at the first edit of a shared B-rep;
    /// [`SolidError::PreparationRequired`] for a [`LazyBrep::Prepared`] one; those of
    /// [`BrepEdit::edit`] for a [`LazyBrep::Edit`] one.
    pub fn get_mut(&mut self) -> Result<&mut Brep> {
        match self {
            Self::Own(b) => Ok(b),
            Self::Shared { source, copy } => match copy {
                Some(c) => Ok(c),
                slot @ None => Ok(slot.insert(Box::new(source.clone_standing_for_self()?))),
            },
            Self::Prepared(_) => Err(SolidError::PreparationRequired {
                operation: OP_TIGHT_BOX,
            }),
            Self::Edit(b) => b.edit(),
        }
    }
}

/// The B-rep a classification runs on: the caller's, lent mutably, or one it holds
/// shared, copied when a face boundary solve or ray fire needs it mutably.
enum Target<'t> {
    Own(&'t mut Brep),
    Shared {
        source: &'t Brep,
        copy: &'t mut Option<Brep>,
    },
}

impl Target<'_> {
    /// The B-rep as it stands (the copy once made: it may hold new UV trim curves).
    fn shared(&self) -> &Brep {
        match self {
            Self::Own(b) => b,
            Self::Shared { source, copy } => copy.as_ref().unwrap_or(source),
        }
    }

    /// The B-rep to edit, copying a shared one first: the copy stands for the B-rep
    /// ([`Brep::clone_standing_for_self`]), so its geometry keeps naming its edges and
    /// faces and the face boundary solves' and ray fires' caches hold them.
    fn mutable(&mut self) -> Result<&mut Brep> {
        match self {
            Self::Own(b) => Ok(b),
            Self::Shared { source, copy } => match copy {
                Some(b) => Ok(b),
                None => Ok(copy.insert(source.clone_standing_for_self()?)),
            },
        }
    }
}

/// Point classification against a B-rep the caller holds shared: its [`BrepQuery`], and
/// a private copy for face boundary solves and ray fires, which may add missing UV trim
/// curves (upstream's `const` `Point3DClassify` adds them to the B-rep itself). The
/// copy is made when either solve first needs it. Keep one per B-rep state and classify
/// every point through it: the copy and the cache are made once.
#[derive(Debug)]
pub struct BrepClassifier<'a, 'b> {
    source: &'b Brep,
    made: ClassifierState<'a>,
}

/// What a [`BrepClassifier`] made of its B-rep, without the borrow of it
/// ([`BrepClassifier::into_state`]): the private copy and the caches. For a caller that
/// lets go of the B-rep between classifications and takes them up again
/// ([`BrepClassifier::resume`]).
#[derive(Debug)]
pub struct ClassifierState<'a> {
    query: BrepQuery<'a>,
    copy: Option<Brep>,
}

impl<'b> BrepClassifier<'static, 'b> {
    /// The classifier of `brep` at [`BrepId`] `0`, resolving records by `brep`'s naming
    /// scheme and proven producer geometry-owner identities ([`BrepQuery::of_brep`]).
    #[must_use]
    pub fn of_brep(brep: &'b Brep) -> Self {
        Self::of_brep_with_id(BrepId::from_index(0), brep)
    }

    /// The classifier of `brep` at `brep_id`, resolving records by `brep`'s naming
    /// scheme and proven producer geometry-owner identities
    /// ([`BrepQuery::of_brep_with_id`]).
    #[must_use]
    pub fn of_brep_with_id(brep_id: BrepId, brep: &'b Brep) -> Self {
        let query = BrepQuery::of_brep_with_id(brep_id, brep);
        Self::resume(brep, ClassifierState { query, copy: None })
    }
}

impl<'a, 'b> BrepClassifier<'a, 'b> {
    /// The classifier of `brep` with `identity` (nothing is copied or built yet).
    #[must_use]
    pub const fn new(brep: &'b Brep, identity: BrepIdentity<'a>) -> Self {
        Self {
            source: brep,
            made: ClassifierState {
                query: BrepQuery::new(identity),
                copy: None,
            },
        }
    }

    /// The classifier of `brep` that made `state`, going on from where it was. `brep` must be
    /// the B-rep that classifier was of, unchanged since ([`Brep::write_stamps`]), and the
    /// kernel's settings the same.
    #[must_use]
    pub const fn resume(brep: &'b Brep, state: ClassifierState<'a>) -> Self {
        Self {
            source: brep,
            made: state,
        }
    }

    /// What the classifier has made, to [`resume`](Self::resume) it with.
    #[must_use]
    pub fn into_state(self) -> ClassifierState<'a> {
        self.made
    }

    /// The B-rep the classifications run on (the private copy once made; its regions
    /// are the caller's).
    #[must_use]
    pub fn brep(&self) -> &Brep {
        self.made.copy.as_ref().unwrap_or(self.source)
    }

    /// Whether a classification has copied the B-rep.
    #[must_use]
    pub const fn has_copied(&self) -> bool {
        self.made.copy.is_some()
    }

    /// [`BrepQuery::point_3d_classify`] on the B-rep, copied when a face boundary solve
    /// or ray fire first needs it.
    ///
    /// # Errors
    ///
    /// Those of [`BrepQuery::point_3d_classify`].
    pub fn point_3d_classify(
        &mut self,
        k: &Kernel,
        point: Point3,
        point_zone_tol_3d: f64,
        do_boundary_intersections: bool,
    ) -> Result<PointClassification<EntityRef>> {
        let target = Target::Shared {
            source: self.source,
            copy: &mut self.made.copy,
        };
        self.made.query.classify(
            k,
            target,
            point,
            point_zone_tol_3d,
            do_boundary_intersections,
        )
    }
}

// ---- SM_API surface evaluation ------------------------------------------------------

/// The input checks the three evaluation entry points share: a surface, and a
/// parameter inside its natural domain (bounds included; `GetNaturalUVDomain`, which
/// makes a lazy analytic's missing NURB).
fn checked_surface<'s>(
    k: &Kernel,
    surface: Option<&'s Surface>,
    uv: Point2,
    op: &'static str,
) -> Result<&'s Surface> {
    let Some(surface) = surface else {
        return Err(SolidError::invalid_input(op, "no surface"));
    };

    // Negated in-range test so a NaN parameter is rejected too.
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let (lo, hi) = (domain.min(), domain.max());
    if !(uv.x >= lo.x && uv.x <= hi.x && uv.y >= lo.y && uv.y <= hi.y) {
        return Err(SolidError::invalid_input(
            op,
            "parameter outside the natural domain",
        ));
    }
    Ok(surface)
}

/// `SmApiEvaluateSurfacePoint`: the point of `surface` at `uv`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] without a surface or for a parameter outside (or NaN
/// against) the surface's natural domain; those of [`Surface::evaluate_point`].
pub fn evaluate_surface_point(k: &Kernel, surface: Option<&Surface>, uv: Point2) -> Result<Point3> {
    checked_surface(k, surface, uv, OP_EVAL_POINT)?.evaluate_point(k, uv)
}

/// `SmApiEvaluateSurfaceNormal`: the unit normal of `surface` at `uv`, from the upper
/// interval in both directions on a knot (`EvaluateNormal(uv, TRUE, TRUE)`).
///
/// # Errors
///
/// Those of [`evaluate_surface_point`]'s input checks; those of
/// [`Surface::evaluate_normal`].
pub fn evaluate_surface_normal(k: &Kernel, surface: Option<&Surface>, uv: Point2) -> Result<Vec3> {
    checked_surface(k, surface, uv, OP_EVAL_NORMAL)?.evaluate_normal(k, uv, Side::Left, Side::Left)
}

/// `SmApiEvaluateSurfaceDerivatives`: the point and first derivatives `(P, Du, Dv)` of
/// `surface` at `uv`, from the upper interval in both directions on a knot
/// (`Evaluate1stDerivatives(uv, TRUE, TRUE)`).
///
/// # Errors
///
/// Those of [`evaluate_surface_point`]'s input checks; those of
/// [`Surface::evaluate_1st_derivatives`].
pub fn evaluate_surface_derivatives(
    k: &Kernel,
    surface: Option<&Surface>,
    uv: Point2,
) -> Result<(Point3, Vec3, Vec3)> {
    checked_surface(k, surface, uv, OP_EVAL_DERIVS)?.evaluate_1st_derivatives(k, uv, true, true)
}

// ---- polygon decimation attributes ---------------------------------------------------

/// `SmPolyVertexClass`: the class of a polygon vertex during decimation; the
/// discriminant is the upstream value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PolyVertexClass {
    /// `SM_PVC_NOT_COMPUTED`: not yet computed.
    NotComputed = 0,
    /// `SM_PVC_UNKNOWN`: connected to a spine edge, or non-manifold.
    Unknown = 1,
    /// `SM_PVC_SIMPLE`: an interior vertex on no lamina, feature or silhouette edge.
    Simple = 2,
    /// `SM_PVC_BOUNDARY`: on the boundary of the mesh (has lamina edges).
    Boundary = 3,
    /// `SM_PVC_INTERIOR`: an interior point between two feature edges.
    Interior = 4,
    /// `SM_PVC_CORNER`: an interior point between three or more feature edges.
    Corner = 5,
}

impl PolyVertexClass {
    /// Every class, in discriminant order.
    pub const ALL: [Self; 6] = [
        Self::NotComputed,
        Self::Unknown,
        Self::Simple,
        Self::Boundary,
        Self::Interior,
        Self::Corner,
    ];
}

/// The data of an `SmDecimateVertexAttr` (attribute id `SM_AI_VERTEX_DECIMATION_VALUES`).
#[derive(Debug, Clone, PartialEq)]
pub struct DecimateVertexData {
    /// `m_lSortIndex`.
    pub sort_index: u64,
    /// `m_eVertClass`.
    pub vertex_class: PolyVertexClass,
    /// `m_dVertexDistance`: the weighted chord height from the vertex to the baseline
    /// between its feature or boundary edges.
    pub vertex_distance: f64,
    /// `m_dMaxFaceError`: the largest error of the faces around the vertex.
    pub max_face_error: f64,
    /// `m_vAveragePlaneNormal`: the area-weighted normal of the faces around the vertex.
    pub average_plane_normal: Vec3,
}

impl DecimateVertexData {
    /// `SmDecimateVertexAttr::MakeCopy`'s data: everything but the sort index, which
    /// keeps the constructor's `0`.
    #[must_use]
    pub fn make_copy(&self) -> Self {
        Self {
            sort_index: 0,
            ..self.clone()
        }
    }
}

/// The data of an `SmQuadricVertexAttr` (attribute id `SM_AI_QUADRIC_VERTEX_VALUES`): the
/// quadric error form `NewVert . Q . NewVert + 2 b . NewVert + c` of the planes of the
/// original polygons around a vertex.
#[derive(Debug, Clone, PartialEq)]
pub struct QuadricVertexData {
    /// `m_Q`: the rows of the quadratic error matrix.
    pub q: [Vec3; 3],
    /// `m_b`.
    pub b: Vec3,
    /// `m_c`.
    pub c: f64,
}

/// The data of an `SmQuadricEdgeAttr` (attribute id `SM_AI_QUADRIC_EDGE_VALUES`): the
/// vertex an edge contracts to and its error.
#[derive(Debug, Clone, PartialEq)]
pub struct QuadricEdgeData {
    /// `m_vNewPoint`.
    pub new_point: Point3,
    /// `m_dError`.
    pub error: f64,
    /// `m_lSortIndex`; `None` while uninitialised (as the constructor leaves it).
    pub sort_index: Option<u64>,
}

impl QuadricEdgeData {
    /// `SmQuadricEdgeAttr::MakeCopy`'s data: the point and error, sort index `0`.
    #[must_use]
    pub fn make_copy(&self) -> Self {
        Self {
            new_point: self.new_point,
            error: self.error,
            sort_index: Some(0),
        }
    }
}

/// `SmDecimateVertexAttr(lAttributeID, eBehavior)` (upstream default
/// [`Behavior::Copy`]): sort index `0`, class not computed, vertex distance
/// `-SM_BIG_DOUBLE`, no face error, zero average normal.
#[must_use]
pub fn decimate_vertex_attribute(attribute_id: u64, behavior: Behavior) -> Attribute {
    Attribute::with_value(
        attribute_id,
        behavior,
        AttributeValue::DecimateVertex(DecimateVertexData {
            sort_index: 0,
            vertex_class: PolyVertexClass::NotComputed,
            vertex_distance: -BIG_DOUBLE,
            max_face_error: 0.0,
            average_plane_normal: Vec3::new(0.0, 0.0, 0.0),
        }),
    )
}

/// `SmQuadricVertexAttr(lAttributeID, eBehavior)` (upstream default
/// [`Behavior::Copy`]): the zero error form.
#[must_use]
pub fn quadric_vertex_attribute(attribute_id: u64, behavior: Behavior) -> Attribute {
    let zero = Vec3::new(0.0, 0.0, 0.0);
    Attribute::with_value(
        attribute_id,
        behavior,
        AttributeValue::QuadricVertex(QuadricVertexData {
            q: [zero, zero, zero],
            b: zero,
            c: 0.0,
        }),
    )
}

/// `SmQuadricEdgeAttr(lAttributeID, eBehavior)` (upstream default [`Behavior::Copy`]):
/// the origin as new point, no error, no sort index.
#[must_use]
pub fn quadric_edge_attribute(attribute_id: u64, behavior: Behavior) -> Attribute {
    Attribute::with_value(
        attribute_id,
        behavior,
        AttributeValue::QuadricEdge(QuadricEdgeData {
            new_point: Vec3::new(0.0, 0.0, 0.0),
            error: 0.0,
            sort_index: None,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::math::det;
    use crate::surface::plane::p1::Plane;

    fn unit_plane() -> Surface {
        Surface::from(Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ))
    }

    #[test]
    fn rejects_missing_surface_and_out_of_domain_parameters() {
        let k = Kernel::default();
        let s = unit_plane();
        let bad = |r: Result<Point3>| matches!(r, Err(SolidError::InvalidInput { .. }));
        assert!(bad(evaluate_surface_point(&k, None, Point2::new(0.5, 0.5))));
        assert!(bad(evaluate_surface_point(
            &k,
            Some(&s),
            Point2::new(1.5, 0.5)
        )));
        assert!(bad(evaluate_surface_point(
            &k,
            Some(&s),
            Point2::new(f64::NAN, 0.5)
        )));
        // the domain bounds are inside
        assert!(evaluate_surface_point(&k, Some(&s), Point2::new(1.0, 0.0)).is_ok());
    }

    #[test]
    fn bounding_box_lock_and_vertex_only_paths() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let v0 = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        b.add_vertex(Point3::new(1.0, 2.0, 3.0)).unwrap();
        b.vertex_mut(v0).unwrap().tolerance = 0.5;

        let expanded = calculate_bounding_box(&k, &b, BoundingBoxOptions::default()).unwrap();
        assert_eq!(expanded.min().x, -0.5);
        let plain = BoundingBoxOptions {
            expand_by_zone_tol_3d: false,
            ..BoundingBoxOptions::default()
        };
        let bare = calculate_bounding_box(&k, &b, plain).unwrap();
        assert_eq!((bare.min().x, bare.max().z), (0.0, 3.0));
        assert_eq!(calculate_tight_bounding_box(&k, &b).unwrap(), bare);

        lock_bounding_box(&k, &mut b, false).unwrap();
        b.vertex_mut(v0).unwrap().point = Point3::new(-9.0, 0.0, 0.0);
        // the locked box is returned whatever the arguments; the tight box ignores it
        assert_eq!(calculate_bounding_box(&k, &b, plain).unwrap(), expanded);
        assert_eq!(calculate_tight_bounding_box(&k, &b).unwrap().min().x, -9.0);
        // relocking recomputes
        lock_bounding_box(&k, &mut b, true).unwrap();
        assert_eq!(calculate_bounding_box(&k, &b, plain).unwrap().min().x, -9.0);
        unlock_bounding_box(&mut b);
        assert_eq!(b.locked_bounding_box(), None);
        assert_eq!(calculate_bounding_box(&k, &b, plain).unwrap().min().x, -9.0);
    }

    /// The B-rep's loose box reuses the edge pass's curve boxes for its faces: it equals the
    /// box built as before, each face boxed on its own ([`qf1::calculate_bounding_box_in`]),
    /// on primitives whose faces are linear (box, cylinder) or not (sphere), with tolerances
    /// that make each entity's expansion count, expanded or not.
    #[test]
    fn the_loose_box_reusing_edge_boxes_is_the_box_of_each_face_on_its_own() {
        use crate::primitive::api_primitives::{create_box, create_cylinder, create_sphere};
        let mut k = Kernel::default();
        let origin = Point3::new(3.0, -2.0, 1.5);
        let mut breps = vec![
            create_box(&mut k, origin, 2.0, 3.0, 4.0).unwrap(),
            create_cylinder(&mut k, origin, 1.25, 5.0).unwrap(),
            create_sphere(&mut k, origin, 2.5).unwrap(),
        ];
        for b in &mut breps {
            for (i, e) in bp1::edges(b, None).unwrap().into_iter().enumerate() {
                b.edge_mut(e).unwrap().tolerance = 1e-3 * (1.0 + i as f64);
            }
            for (i, f) in bp1::faces(b, None).unwrap().into_iter().enumerate() {
                b.face_mut(f).unwrap().tolerance = 2e-3 * (1.0 + i as f64);
            }
        }
        for b in &breps {
            for expand in [true, false] {
                let opts = BoundingBoxOptions {
                    expand_by_zone_tol_3d: expand,
                    ..BoundingBoxOptions::default()
                };
                let grow = |bx: &mut Extent3d, tol: f64| {
                    if expand {
                        bx.expand_absolute(tol);
                    }
                };
                let mut before = Extent3d::new();
                for v in bp1::vertices(b, None).unwrap() {
                    let mut bx = Extent3d::from_point(vertex::point(b, v).unwrap());
                    grow(&mut bx, vertex::tolerance(b, v).unwrap());
                    before = before.union(&bx);
                }
                for e in bp1::edges(b, None).unwrap() {
                    if b.edge(e).unwrap().curve.is_some() {
                        let mut bx = qe::calculate_bounding_box(&k, b, e, NORMAL_BOX, false)
                            .unwrap()
                            .normal
                            .unwrap_or_default();
                        grow(&mut bx, edge::tolerance(b, e).unwrap());
                        before = before.union(&bx);
                    }
                }
                for f in bp1::faces(b, None).unwrap() {
                    let mut bx =
                        qf1::calculate_bounding_box_in(&k, &mut LazyBrep::from(b), f, false)
                            .unwrap();
                    grow(&mut bx, face::p2::tolerance(b, f).unwrap());
                    before = before.union(&bx);
                }
                assert_eq!(calculate_bounding_box(&k, b, opts).unwrap(), before);
            }
        }
    }

    #[test]
    fn classification_builds_the_cache_only_when_a_solve_needs_it() {
        let k = Kernel::default();
        let mut b = Brep::new_with_infinite_region().unwrap();
        let query = BrepQuery::new(BrepIdentity::arena(BrepId::from_index(0)));
        let p = Point3::new(1.0, 2.0, 3.0);
        // one region: no ray fire, no cache (as upstream)
        let pc = query.point_3d_classify(&k, &mut b, p, 1e-6, false).unwrap();
        assert_eq!(pc.point_class(), PointClassType::Region);
        assert!(query.cache.get().is_none());
        // the boundary solve builds it; an empty B-rep has no boundary to hit
        let pc = query.point_3d_classify(&k, &mut b, p, 1e-6, true).unwrap();
        assert_eq!(pc.point_class(), PointClassType::Region);
        assert!(query.cache.get().is_some());

        let mut classifier = BrepClassifier::new(&b, BrepIdentity::arena(BrepId::from_index(0)));
        let pc = classifier.point_3d_classify(&k, p, 1e-6, true).unwrap();
        assert_eq!(pc.object(), b.infinite_region().map(EntityRef::Region));
    }

    #[test]
    fn classifier_fires_rays_on_a_copy_and_leaves_the_callers_brep_alone() {
        let k = Kernel::default();
        let mut b = Brep::new_with_infinite_region().unwrap();
        b.add_region_record(crate::topology::Region {
            in_brep: true,
            ..Default::default()
        })
        .unwrap();
        let before = format!("{b:?}");

        let mut classifier = BrepClassifier::new(&b, BrepIdentity::default());
        assert!(!classifier.has_copied());
        // two regions: the ray fire needs the B-rep mutable, so it works on a copy
        let _ = classifier.point_3d_classify(&k, Point3::new(1.0, 2.0, 3.0), 1e-6, false);
        assert!(classifier.has_copied());
        let copied: *const Brep = classifier.brep();
        let _ = classifier.point_3d_classify(&k, Point3::new(3.0, 2.0, 1.0), 1e-6, false);
        assert!(core::ptr::eq(classifier.brep(), copied), "copied once");
        assert_eq!(format!("{b:?}"), before);
    }

    /// A unit box from `create_box` without its UV trims (upstream's classification
    /// makes the ones its loop walks reach), and a query under the box's own keys
    /// (`notify_ref`, as `create_box` owns its geometry).
    fn box_without_trims(k: &mut Kernel) -> (Brep, BrepQuery<'static>) {
        fn keys(o: CacheObject) -> ObjectRef {
            use crate::topology::loopuse::notify_ref;
            match o {
                CacheObject::Edge(e) | CacheObject::Curve(e) => notify_ref(EntityRef::Edge(e)),
                CacheObject::Face(f) | CacheObject::Surface(f) => notify_ref(EntityRef::Face(f)),
                CacheObject::Vertex(v) => notify_ref(EntityRef::Vertex(v)),
                _ => notify_ref(EntityRef::Brep(BrepId::from_index(0))),
            }
        }
        fn no_owner(_: ObjectRef) -> Option<ObjectRef> {
            None
        }
        let mut b =
            crate::primitive::api_primitives::create_box(k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let uses: Vec<_> = b.edgeuses().ids().collect();
        for u in uses {
            b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
        }
        let query = BrepQuery::new(BrepIdentity {
            brep_id: BrepId::from_index(0),
            keys: &keys,
            owner_of: &no_owner,
        });
        (b, query)
    }

    fn trim_count(b: &Brep) -> usize {
        b.edgeuses()
            .iter()
            .filter(|(_, u)| u.uv_trim_curve.is_some())
            .count()
    }

    #[test]
    fn ray_fires_make_missing_uv_trims_on_the_callers_brep() {
        let mut k = Kernel::default();
        let (mut b, query) = box_without_trims(&mut k);
        let solid = b
            .regions()
            .ids()
            .find(|&r| Some(r) != b.infinite_region())
            .map(EntityRef::Region);
        let inside = query
            .point_3d_classify(&k, &mut b, Point3::new(0.5, 0.5, 0.5), 1e-6, false)
            .unwrap();
        assert_eq!(inside.object(), solid);
        assert!(trim_count(&b) > 0, "the trims are made on the box itself");
    }

    #[test]
    fn only_a_second_face_of_the_hit_solid_at_the_hit_distance_is_a_contact() {
        use crate::boolean::api_brep::combine_disjoint_breps;
        use crate::primitive::api_primitives::create_box;

        let mut k = Kernel::default();
        let a = create_box(&mut k, Point3::ZERO, 1., 1., 1.).unwrap();
        let b = create_box(&mut k, Point3::new(1., 0., 0.), 1., 1., 1.).unwrap();
        let mut both = combine_disjoint_breps(&mut k, vec![a, b]).unwrap();
        let query = BrepQuery::of_brep(&both);
        let mut face_at = |origin, direction| {
            let ray = Ray::new(origin, direction).unwrap();
            query
                .first_face_hit(&k, &mut both, ray)
                .unwrap()
                .unwrap()
                .face
        };
        let x = Vec3::new(1., 0., 0.);
        let left = face_at(Point3::new(-1., 0.5, 0.5), x);
        let right = face_at(Point3::new(3., 0.5, 0.5), -x);
        let bottom = face_at(Point3::new(0.5, 0.5, -1.), Vec3::new(0., 0., 1.));

        // Feed the two solves in both orders. A duplicate of one face, a
        // second solid across a common void, and a real gap are not ties.
        let contact = |a, b, delta| {
            let hits = RayFaces::default();
            hits.record(a, 1.0 + delta);
            hits.record(b, 1.0);
            hits.same_region_contact(&both, Point3::ZERO, left, 1.0)
                .unwrap()
        };
        assert!(contact(bottom, left, f64::EPSILON));
        assert!(contact(left, bottom, 0.0));
        assert!(!contact(left, left, 0.0));
        assert!(!contact(right, left, 0.0));
        assert!(!contact(bottom, left, 1e-8));
    }

    /// A ray that enters a 100 mm cube 0.001 mm from a vertical edge and leaves 0.001 mm from
    /// the same edge: the entry point is not on the edge (it is 0.001 mm off it, far outside
    /// the edge's tolerance), so the hit is a hit on the face it enters, and the ray start is
    /// outside the cube. (The solve reports the nearest hit only here, so the hit is not moved
    /// onto the edge whatever tolerance the move is held to; that is covered where a ray meets
    /// two faces on an edge, `a_long_thin_elliptic_prism_faces_out_and_cuts_a_block`.)
    #[test]
    fn a_ray_entering_near_an_edge_hits_the_face() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 100.0, 100.0, 100.0)
                .unwrap();
        let query = BrepQuery::of_brep(&b);
        let outside = b.infinite_region();
        let start = Point3::new(-30.0, 30.001, 50.0);
        let direction = Vec3::new(1.0, -1.0, 0.0).unitize().unwrap();
        let hit = query
            .ray_fire_live(&k, &mut b, start, direction, 1e-6, None)
            .unwrap();
        assert_eq!(hit.region, outside, "the ray starts outside the cube");
        assert_eq!(
            hit.intersection.point_class(),
            PointClassType::Face,
            "{:?}",
            hit.intersection
        );
    }

    /// Two disjoint exact boxes: [0, 1] x [-1, 1] x [0, 1], and a unit box with local
    /// axes (0.6, -0.8, 0) and (0.8, 0.6, 0), its leftmost edge at (1.0001, 0, z),
    /// starting at z = 0.5002. From (0.5, 0, 0.75)
    /// the +x ray exits the first at distance 0.5 and enters the second at 0.5001.
    /// The scale-based tie band exceeds 0.0001. With a point tolerance of 0.0005 both
    /// survive, and the old selection prefers the later edge to the earlier face. The
    /// edge's backward sector is void, although the start is inside the first box.
    #[test]
    fn a_nearby_later_edge_does_not_put_an_interior_point_in_the_void() {
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::mirror::transform_matrix;

        // Repeat with wide local edge zones: even the body's ray tolerance then retains
        // the later edge. That ambiguous hit must yield to another ray, rather than to
        // the sector of an edge that the first ray reaches after leaving the material.
        for (wide_edges, short_ends) in [(false, false), (true, false), (false, true)] {
            let mut k = Kernel::default();
            let first = create_box(&mut k, Point3::new(0.0, -1.0, 0.0), 1.0, 2.0, 1.0).unwrap();
            let mut second = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
            transform_matrix(
                &mut k,
                &mut second,
                &[
                    [0.6, -0.8, 0.0, 0.0],
                    [0.8, 0.6, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [1.0001, 0.0, 0.5002, 1.0],
                ],
                false,
            )
            .unwrap();
            let mut b = crate::boolean::api_brep::boolean_union(&mut k, first, second).unwrap();
            if wide_edges {
                let edges: Vec<_> = b.edges().ids().collect();
                for e in edges {
                    edge::set_tolerance(&mut b, e, 5e-4, true, true).unwrap();
                }
            }
            if short_ends {
                // Every edge is a line of length 1 or 2. Remove exactly 4e-4 at each
                // end, leaving the exact face planes and corner positions unchanged.
                // From (0.5, 0, 0.5), +x then passes 2e-4 below the second box's
                // corner, inside its vertex zone but off every shortened edge.
                let edges: Vec<_> = b.edges().ids().collect();
                for e in edges {
                    let record = b.edge(e).unwrap();
                    let ivl = record.interval;
                    let curve = record.curve.as_ref().unwrap();
                    let length = curve
                        .evaluate_point(&k, ivl.min())
                        .unwrap()
                        .distance(curve.evaluate_point(&k, ivl.max()).unwrap());
                    let step = ivl.length() * 4e-4 / length;
                    edge::set_interval(
                        &mut b,
                        e,
                        &Extent1d::from_min_max(ivl.min() + step, ivl.max() - step),
                    )
                    .unwrap();
                }
                let vertices: Vec<_> = b.vertices().ids().collect();
                for v in vertices {
                    vertex::set_tolerance(&mut b, v, 5e-4, true, false).unwrap();
                }
            }
            let mut classifier = BrepClassifier::of_brep(&b);
            for tol in [2e-5, 5e-4] {
                for (p, material) in [
                    (Point3::new(0.5, 0.0, 0.75), true),
                    (Point3::new(0.5, 0.0, 0.5), true),
                    (Point3::new(0.5, 0.01, 0.5), true),
                    (Point3::new(-0.01, 0.0, 0.5), false),
                    (Point3::new(1.1, 0.0, 0.75), true),
                    (Point3::new(1.1, 0.2, 0.75), false),
                ] {
                    let pc = classifier.point_3d_classify(&k, p, tol, true).unwrap();
                    let Some(EntityRef::Region(r)) = pc.object() else {
                        panic!("expected a region at {p:?}: {pc:?}");
                    };
                    assert_eq!(
                        crate::mass::integrator::properties::region_material(classifier.brep(), r)
                            .unwrap(),
                        material,
                        "{p:?}, tolerance {tol}, wide edges {wide_edges}, short ends {short_ends}"
                    );
                }
            }
        }
    }

    /// The rotation's columns are orthonormal (their entries are 1/3 and +/-2/3).
    /// Each axial ray from the centre of [-1, 1]^3 then hits an edge: in local
    /// coordinates two components tie at +/-1. The oblique (1, 2, 3) ray has local
    /// components (11, -2, -1)/3 and reaches a face interior instead.
    #[test]
    fn oblique_rays_settle_a_box_whose_axial_hits_are_all_edges() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-1.0, -1.0, -1.0),
            2.0,
            2.0,
            2.0,
        )
        .unwrap();
        let a = 1.0 / 3.0;
        let c = 2.0 / 3.0;
        crate::topology::brep::mirror::transform_matrix(
            &mut k,
            &mut b,
            &[
                [a, c, c, 0.0],
                [c, a, -c, 0.0],
                [-c, c, -a, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            false,
        )
        .unwrap();
        let query = BrepQuery::of_brep(&b);
        let tol = brep_zone_tol_3d(&k, &b, SmallTopoType::NormalSize);
        for (forward, backward) in CLASSIFY_RAYS {
            for d in [forward, backward] {
                let hit = query.ray_fire_live(&k, &mut b, Point3::ZERO, d, tol, None);
                // A sector solve can itself refuse; it must never turn a boundary hit
                // into a certified crossing just because its votes happen to agree.
                if let Ok(hit) = hit {
                    assert!(!query
                        .ray_hit_is_certain(&k, &mut b, &hit.intersection, d, tol)
                        .unwrap());
                }
            }
        }
        // (1, 2, 3) itself settles the centre: a certain hit, on a face
        let d = CLASSIFY_OBLIQUE_RAYS[0];
        let hit = query
            .ray_fire_live(&k, &mut b, Point3::ZERO, d, tol, None)
            .unwrap()
            .intersection;
        assert_eq!(hit.point_class(), PointClassType::Face);
        assert!(query.ray_hit_is_certain(&k, &mut b, &hit, d, tol).unwrap());
        for p in [Point3::ZERO, Point3::new(0.01, -0.02, 0.03)] {
            let pc = query.point_3d_classify(&k, &mut b, p, tol, true).unwrap();
            let Some(EntityRef::Region(r)) = pc.object() else {
                panic!("expected an interior region: {pc:?}");
            };
            assert!(crate::mass::integrator::properties::region_material(&b, r).unwrap());
        }
    }

    /// The unit cube, with x = 1 split along y = z into two coplanar triangles.
    /// From its centre the +x ray meets both triangles at (1, 0.5, 0.5), one
    /// geometric crossing. Points just to either side of that diagonal stay inside.
    #[test]
    fn a_coplanar_face_split_is_an_ambiguous_ray_and_not_a_double_crossing() {
        use crate::geom::tol::USE_DEFAULT;
        use crate::topology::brep::{p3, p5, p8};
        use crate::topology::loopuse::notify_ref;

        let mut k = Kernel::default();
        let mut b = p3::new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let outside = b.infinite_region();
        let p = Point3::new;
        let polygons = [
            vec![
                p(0.0, 0.0, 0.0),
                p(0.0, 1.0, 0.0),
                p(1.0, 1.0, 0.0),
                p(1.0, 0.0, 0.0),
            ],
            vec![
                p(0.0, 0.0, 1.0),
                p(1.0, 0.0, 1.0),
                p(1.0, 1.0, 1.0),
                p(0.0, 1.0, 1.0),
            ],
            vec![
                p(0.0, 0.0, 0.0),
                p(1.0, 0.0, 0.0),
                p(1.0, 0.0, 1.0),
                p(0.0, 0.0, 1.0),
            ],
            vec![
                p(0.0, 1.0, 0.0),
                p(0.0, 1.0, 1.0),
                p(1.0, 1.0, 1.0),
                p(1.0, 1.0, 0.0),
            ],
            vec![
                p(0.0, 0.0, 0.0),
                p(0.0, 0.0, 1.0),
                p(0.0, 1.0, 1.0),
                p(0.0, 1.0, 0.0),
            ],
            vec![p(1.0, 0.0, 0.0), p(1.0, 1.0, 0.0), p(1.0, 1.0, 1.0)],
            vec![p(1.0, 0.0, 0.0), p(1.0, 1.0, 1.0), p(1.0, 0.0, 1.0)],
        ];
        let mut state = bp2::ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = crate::topology::topology_traverser::Marks::default();
        let this_face = |f| notify_ref(EntityRef::Face(f));
        for polygon in polygons {
            let curves: Vec<Curve> = polygon
                .iter()
                .zip(polygon.iter().cycle().skip(1))
                .map(|(&a, &b)| Curve::from(create_line_segment(a, b).unwrap()))
                .collect();
            p8::create_planar_face_with_3d_curves(
                &mut k,
                &mut b,
                outside,
                &curves,
                1e-5,
                &mut p8::FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &this_face,
                },
            )
            .unwrap();
        }
        let keys = |object| bp2::caller_cache_key(env.key_of, object);
        p5::stitch_and_orient_with_identity(
            &mut k,
            &mut b,
            &p5::StitchAndOrientOptions::default(),
            Some(BrepIdentity {
                keys: &keys,
                ..BrepIdentity::default()
            }),
        )
        .unwrap();
        b.refresh_cached_topology();
        let query = BrepQuery::of_brep(&b);
        let direction = Vec3::new(1.0, 0.0, 0.0);
        let hit = query
            .ray_fire_live(&k, &mut b, p(0.5, 0.5, 0.5), direction, 1e-5, None)
            .unwrap();
        assert!(!query
            .ray_hit_is_certain(&k, &mut b, &hit.intersection, direction, 1e-5)
            .unwrap());
        for (point, material) in [
            (p(0.5, 0.5, 0.5), true),
            (p(0.5, 0.5, 0.49), true),
            (p(0.5, 0.5, 0.51), true),
            (p(1.1, 0.5, 0.5), false),
        ] {
            let pc = query
                .point_3d_classify(&k, &mut b, point, 1e-5, true)
                .unwrap();
            let Some(EntityRef::Region(r)) = pc.object() else {
                panic!("expected a region: {pc:?}");
            };
            assert_eq!(
                crate::mass::integrator::properties::region_material(&b, r).unwrap(),
                material
            );
        }
    }

    /// The wall is thinner than the point's tolerance, but the start is a full unit
    /// away: x = 0 and x = 1e-4 are distinct crossings, not a boundary at the origin.
    /// At the wall's middle the same wide origin tolerance does mean boundary.
    #[test]
    fn a_wide_point_zone_does_not_merge_remote_thin_wall_crossings() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1e-4, 1.0, 1.0)
            .unwrap();
        let mut classifier = BrepClassifier::of_brep(&b);
        for x in [-1.0, 1.0] {
            let pc = classifier
                .point_3d_classify(&k, Point3::new(x, 0.5, 0.5), 5e-4, true)
                .unwrap();
            assert_eq!(pc.object(), b.infinite_region().map(EntityRef::Region));
        }
        let boundary = classifier
            .point_3d_classify(&k, Point3::new(5e-5, 0.5, 0.5), 5e-4, true)
            .unwrap();
        assert_eq!(boundary.point_class(), PointClassType::Face);
        let inside = classifier
            .point_3d_classify(&k, Point3::new(5e-5, 0.5, 0.5), 1e-6, true)
            .unwrap();
        let Some(EntityRef::Region(r)) = inside.object() else {
            panic!("expected an interior region: {inside:?}");
        };
        assert!(
            crate::mass::integrator::properties::region_material(classifier.brep(), r).unwrap()
        );
    }

    /// On the unit cylinder the +x exit from the axis is its periodic seam. The
    /// line (-2, 1, 0.5) + t(1, 0, 0) is tangent at (0, 1, 0.5), in the side's
    /// interior. Neither hit is a transverse face-interior crossing.
    #[test]
    fn a_seam_or_tangent_hit_does_not_settle_a_region() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 1.0, 1.0)
                .unwrap();
        let query = BrepQuery::of_brep(&b);
        let direction = Vec3::new(1.0, 0.0, 0.0);
        for origin in [Point3::new(0.0, 0.0, 0.5), Point3::new(-2.0, 1.0, 0.5)] {
            let face_hit = query
                .first_face_hit(&k, &mut b, Ray::new(origin, direction).unwrap())
                .unwrap()
                .unwrap();
            let mut hit = PointClassification::new(1e-5);
            hit.set_class_object(PointClassType::Face, Some(EntityRef::Face(face_hit.face)));
            hit.set_uv_param(face_hit.uv);
            assert!(!query
                .ray_hit_is_certain(&k, &mut b, &hit, direction, 1e-5)
                .unwrap());
        }
        for (p, material) in [
            (Point3::new(0.0, 0.0, 0.5), true),
            (Point3::new(-2.0, 1.0, 0.5), false),
            (Point3::new(0.0, 0.99, 0.5), true),
            (Point3::new(0.0, 1.01, 0.5), false),
        ] {
            let pc = query.point_3d_classify(&k, &mut b, p, 1e-5, true).unwrap();
            let Some(EntityRef::Region(r)) = pc.object() else {
                panic!("expected a region: {pc:?}");
            };
            assert_eq!(
                crate::mass::integrator::properties::region_material(&b, r).unwrap(),
                material
            );
        }
    }

    /// The production directions with the stopping rule: a certain ray answers over every
    /// uncertain one before it, the first uncertain region answers where no ray is certain, and
    /// rays that find no region at all are an error.
    #[test]
    fn a_certain_ray_answers_over_uncertain_ones() {
        let (first, other) = (RegionId::from_index(1), RegionId::from_index(2));
        let rays = || classify_rays(&[], Point3::ZERO, 1e-5);
        let mut fired = 0;
        let settled = region_from_rays(rays(), |_| {
            fired += 1;
            Ok(Some(if fired == 14 {
                (Some(other), RayGrade::Settled)
            } else {
                (Some(first), RayGrade::Uncertain)
            }))
        });
        assert_eq!((settled.unwrap(), fired), (other, 14));
        fired = 0;
        let unsettled = region_from_rays(rays(), |_| {
            fired += 1;
            let found = if fired == 1 { first } else { other };
            Ok(Some((Some(found), RayGrade::Uncertain)))
        });
        assert_eq!((unsettled.unwrap(), fired), (first, 14));
        // an edge hit that passed no other edge answers over an uncertain one before it
        fired = 0;
        let boundary = region_from_rays(rays(), |_| {
            fired += 1;
            Ok(Some(if fired == 2 {
                (Some(other), RayGrade::Boundary)
            } else {
                (Some(first), RayGrade::Uncertain)
            }))
        });
        assert_eq!((boundary.unwrap(), fired), (other, 14));
        for found in [None, Some((None, RayGrade::Settled))] {
            let none = region_from_rays(rays(), |_| Ok(found));
            assert_eq!(
                none.unwrap_err().query_failure(),
                Some(&QueryFailure::RegionNotFound)
            );
        }
    }

    /// A miss after an edge or vertex hit that found another region waits for one more ray that
    /// settles it, or a second miss; any other miss answers at once.
    #[test]
    fn a_miss_after_an_edge_hit_that_disagrees_waits_for_another_ray() {
        use RayGrade::{Boundary, Missed, Settled, Uncertain};
        type Hits<'a> = &'a [(RegionId, RayGrade)];
        let (outside, inside) = (RegionId::from_index(0), RegionId::from_index(1));
        // the hits in the order of the rays, the last one repeated; the answer and the rays fired
        let cases: [(Hits<'_>, RegionId, usize); 5] = [
            (
                &[(inside, Boundary), (outside, Missed), (inside, Settled)],
                inside,
                3,
            ),
            (&[(inside, Boundary), (outside, Missed)], outside, 3),
            (
                &[(inside, Boundary), (outside, Missed), (outside, Uncertain)],
                inside,
                14,
            ),
            (&[(outside, Boundary), (outside, Missed)], outside, 2),
            (&[(outside, Missed)], outside, 1),
        ];
        for (hits, answer, rays) in cases {
            let mut fired = 0;
            let region = region_from_rays(classify_rays(&[], Point3::ZERO, 1e-5), |_| {
                let (region, grade) = hits[fired.min(hits.len() - 1)];
                fired += 1;
                Ok(Some((Some(region), grade)))
            });
            assert_eq!((region.unwrap(), fired), (answer, rays), "{hits:?}");
        }
    }

    /// Rays at 45 degrees past each edge of a 10 mm cube, from outside: entering through the face
    /// with normal `into` and leaving through the one with normal `out` in the same place, on the
    /// edge and 1e-7 to either side. Moved out along `into`, the ray meets the plane of `out` 1e-7
    /// beyond the edge and that of `into` 1.4e-7 further on: both within the edge's tolerance
    /// (1e-5), the edge 7e-8 off the ray. At a ray tolerance of 1e-12 the hit on `out` can be left
    /// alone, met from inside. Every start is outside.
    #[test]
    fn a_ray_that_meets_one_face_at_its_edge_is_classed_by_the_edge_k360() {
        let mut k = Kernel::default();
        let half = Vec3::new(5.0, 5.0, 5.0);
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, -half, 10.0, 10.0, 10.0).unwrap();
        let query = BrepQuery::of_brep(&b);
        let outside = b.infinite_region();
        let normals = [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z];
        for out in normals {
            for into in normals {
                if out.dot(into) != 0.0 {
                    continue;
                }
                for off in [-1e-7, 0.0, 1e-7] {
                    let direction = (out - into).unitize().unwrap();
                    let start = 5.0 * out + (5.0 + off) * into - 7.0 * direction;
                    let hit = query
                        .ray_fire_live(&k, &mut b, start, direction, EFF_ZERO, None)
                        .unwrap();
                    let seen = &hit.intersection;
                    assert_eq!(hit.region, outside, "{out:?} {into:?} {off}: {seen:?}");
                }
            }
        }
    }

    /// A pick's ray (`ray_fire_kept`) straight down on a 10 mm cube whose edges and vertices have a
    /// tolerance of 0.1, as an imported body can, 0.05 from the edge of its top: it answers the top,
    /// 10 below its start, not the edge, along whose other face it runs.
    #[test]
    fn a_pick_beside_an_edge_of_wide_tolerance_answers_the_face_k360() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        for e in bp1::edges(&b, None).unwrap() {
            b.edge_mut(e).unwrap().tolerance = 0.1;
        }
        for v in bp1::vertices(&b, None).unwrap() {
            b.vertex_mut(v).unwrap().tolerance = 0.1;
        }
        let query = BrepQuery::of_brep(&b);
        let identity = query.effective_identity();
        let cache = query.cache(&k, &b).unwrap();
        let hit = bp2::ray_fire_kept(
            &k,
            &mut b,
            identity.brep_id,
            cache,
            query.face_caches(),
            identity.keys,
            identity.owner_of,
            Point3::new(5.0, 0.05, 20.0),
            -Vec3::Z,
            1e-5,
            None,
        )
        .unwrap();
        let seen = &hit.intersection;
        assert_eq!(seen.point_class(), PointClassType::Face, "{seen:?}");
        assert!((seen.deviation() - 10.0).abs() < 1e-9, "{seen:?}");
        assert_eq!(hit.region, b.infinite_region());
    }

    /// A ray along +x at y = 3, z = 10 crosses the side of the radius-5 cylinder about z at
    /// x = -4 and x = 4 (a 3-4-5 triangle): from x = -20 the first face hit is the side at
    /// (-4, 3, 10), 16 along the ray, its surface at the hit's (u, v) on the ray (within the
    /// B-rep's zone tolerance) and at that point;
    /// from the axis, the far side at 4; from x = 20 facing away, nothing. What is no ray is
    /// refused before any solve.
    #[test]
    fn the_first_face_a_ray_meets_is_the_nearer_of_its_hits() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let query = BrepQuery::of_brep(&b);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let ray = |o: Point3| Ray::new(o, x).unwrap();
        let near = query
            .first_face_hit(&k, &mut b, ray(Point3::new(-20.0, 3.0, 10.0)))
            .unwrap()
            .unwrap();
        assert!(
            near.point.distance(Point3::new(-4.0, 3.0, 10.0)) < 1e-9,
            "{near:?}"
        );
        assert!((near.distance - 16.0).abs() < 1e-9, "{near:?}");
        let surface = face::p2::surface(&b, near.face).unwrap().unwrap();
        let on = surface.evaluate_point(&k, near.uv).unwrap();
        let along = on - Point3::new(-20.0, 3.0, 10.0);
        let off_line = (along - x * along.dot(x)).length();
        let zone = brep_zone_tol_3d(&k, &b, SmallTopoType::NormalSize);
        assert!(off_line <= zone, "{on:?} is {off_line} off the ray");
        assert!(on.distance(Point3::new(-4.0, 3.0, 10.0)) < 1e-9, "{on:?}");
        let far = query
            .first_face_hit(&k, &mut b, ray(Point3::new(0.0, 3.0, 10.0)))
            .unwrap()
            .unwrap();
        assert!(
            far.point.distance(Point3::new(4.0, 3.0, 10.0)) < 1e-9,
            "{far:?}"
        );
        assert_eq!(far.face, near.face);
        assert_eq!(
            query
                .first_face_hit(&k, &mut b, ray(Point3::new(20.0, 3.0, 10.0)))
                .unwrap(),
            None
        );
        let refused = |r: Result<Ray>| matches!(r, Err(SolidError::InvalidInput { .. }));
        assert!(refused(Ray::new(Point3::ZERO, Vec3::ZERO)));
        assert!(refused(Ray::new(Point3::new(f64::NAN, 0.0, 0.0), x)));
        assert!(refused(Ray::new(
            Point3::ZERO,
            Vec3::new(0.0, f64::INFINITY, 0.0)
        )));
    }

    /// Every face a ray meets, nearest first: along +x at y = 3, z = 10 from x = -20 the
    /// radius-5 cylinder about z gives its side twice, at x = -4 (16 along) and x = 4 (24
    /// along), the first where `first_face_hit` lands; from the axis only x = 4; facing away,
    /// none. Up from (0.6, 0.8, -5) through the 10 x 10 x 10 box at (-5, -5, 0) and a sphere
    /// of radius 2 at (0, 0, 20), one B-rep of two lumps: the box's bottom (5) and top (15),
    /// then the sphere, 1 off its axis, at 25 -/+ sqrt(3).
    #[test]
    fn every_face_a_ray_meets_comes_nearest_first() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let along = |k: &Kernel, b: &mut Brep, o: Point3, d: Vec3| {
            face_hits(k, b, Ray::new(o, d).unwrap())
                .unwrap()
                .iter()
                .map(|h| (h.distance, h.point, h.face))
                .collect::<Vec<_>>()
        };
        let hits = along(&k, &mut b, Point3::new(-20.0, 3.0, 10.0), x);
        assert_eq!(hits.len(), 2, "{hits:?}");
        for (hit, (at, distance)) in hits.iter().zip([(-4.0, 16.0), (4.0, 24.0)]) {
            assert!((hit.0 - distance).abs() < 1e-9, "{hits:?}");
            assert!(
                hit.1.distance(Point3::new(at, 3.0, 10.0)) < 1e-9,
                "{hits:?}"
            );
        }
        let first = BrepQuery::of_brep(&b)
            .first_face_hit(
                &k,
                &mut b,
                Ray::new(Point3::new(-20.0, 3.0, 10.0), x).unwrap(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(first.face, hits[0].2);
        assert!(first.point.distance(hits[0].1) < 1e-9, "{first:?} {hits:?}");
        let hits = along(&k, &mut b, Point3::new(0.0, 3.0, 10.0), x);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!((hits[0].0 - 4.0).abs() < 1e-9, "{hits:?}");
        assert!(along(&k, &mut b, Point3::new(20.0, 3.0, 10.0), x).is_empty());
        let block = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let ball = crate::primitive::api_primitives::create_sphere(
            &mut k,
            Point3::new(0.0, 0.0, 20.0),
            2.0,
        )
        .unwrap();
        let mut two = crate::boolean::api_brep::boolean_union(&mut k, block, ball).unwrap();
        // 1 off the sphere's axis (0.6, 0.8), clear of its poles: sqrt(3) each side of z = 20
        let hits = along(
            &k,
            &mut two,
            Point3::new(0.6, 0.8, -5.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        assert_eq!(hits.len(), 4, "{hits:?}");
        let r = 3.0_f64.sqrt();
        for (hit, want) in hits.iter().zip([5.0, 15.0, 25.0 - r, 25.0 + r]) {
            assert!((hit.0 - want).abs() < 1e-9, "{hits:?}");
        }
    }

    /// A box's faces are crossed in closed form ([`plane_crossing`]): rays at slants through
    /// the cube [-5, 5]^3 enter and leave it where the slab method says, to 1e-9 along the
    /// ray, rays that miss it meet nothing, and rays through its edges and corners still meet
    /// each face there once (the boundary solve decides those).
    #[test]
    fn slanted_rays_cross_a_box_where_the_slabs_say() {
        let mut k = Kernel::default();
        let mut cube = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, -5.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let slabs = |o: Point3, d: Vec3| -> Option<(f64, f64)> {
            let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
            for (oc, dc) in [(o.x, d.x), (o.y, d.y), (o.z, d.z)] {
                if dc.abs() < 1e-12 {
                    if oc.abs() > 5.0 {
                        return None;
                    }
                    continue;
                }
                let (a, b) = ((-5.0 - oc) / dc, (5.0 - oc) / dc);
                lo = lo.max(a.min(b));
                hi = hi.min(a.max(b));
            }
            // (a ray touching an edge or corner, entering and leaving at one point, is a hit too:
            // `lo == hi`; only a ray clear of the box misses it)
            (lo <= hi + 1e-9).then_some((lo, hi))
        };
        let mut crossed = 0;
        for i in -8..=8 {
            for j in -8..=8 {
                let (a, c) = (f64::from(i) * 0.9, f64::from(j) * 0.7);
                for (o, d) in [
                    (Point3::new(-30.0, a, c), Vec3::new(1.0, 0.2, 0.1)),
                    (Point3::new(a, -30.0, c), Vec3::new(-0.3, 1.0, 0.25)),
                    (Point3::new(a, c, 30.0), Vec3::new(0.15, -0.2, -1.0)),
                ] {
                    let d = d * (1.0 / d.length());
                    let hits = face_hits(&k, &mut cube, Ray::new(o, d).unwrap()).unwrap();
                    match slabs(o, d) {
                        // (a ray through an edge or corner meets each face there: 2 or 3 at a point)
                        Some((enter, leave)) if leave - enter > 1e-6 => {
                            let first = hits.first().unwrap().distance;
                            let last = hits.last().unwrap().distance;
                            assert!(
                                (first - enter).abs() < 1e-9,
                                "{o:?} {d:?}: {hits:?} {enter}"
                            );
                            assert!((last - leave).abs() < 1e-9, "{o:?} {d:?}: {hits:?} {leave}");
                            crossed += 1;
                        }
                        Some(_) => {}
                        None => assert!(hits.is_empty(), "{o:?} {d:?}: {hits:?}"),
                    }
                }
            }
        }
        assert!(crossed > 200, "{crossed}");
    }

    /// A cylinder's side is crossed in closed form (`Cone::line_crossings`): slanted rays across
    /// the radius-5 cylinder about z (0 <= z <= 20) enter and leave its side where the circle
    /// says, to 1e-9; rays clear of it meet nothing; rays grazing it are left to the solves.
    #[test]
    fn slanted_rays_cross_a_cylinders_side_where_the_circle_says() {
        let mut k = Kernel::default();
        let mut tube =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let mut crossed = 0;
        for i in -70..=70 {
            let y = f64::from(i) * 0.1;
            for (o, d) in [
                (Point3::new(-30.0, y, 10.0), Vec3::new(1.0, 0.1, 0.05)),
                (Point3::new(y, -30.0, 4.0), Vec3::new(-0.2, 1.0, 0.1)),
            ] {
                let d = d * (1.0 / d.length());
                let hits = face_hits(&k, &mut tube, Ray::new(o, d).unwrap()).unwrap();
                // in the xy plane: |o + t d|^2 = 25
                let (a, b, c) = (
                    d.x * d.x + d.y * d.y,
                    2.0 * (o.x * d.x + o.y * d.y),
                    o.x * o.x + o.y * o.y - 25.0,
                );
                let disc = b * b - 4.0 * a * c;
                let nearest = (c + 25.0 - b * b / (4.0 * a)).max(0.0).sqrt();
                if (nearest - 5.0).abs() < 1e-3 {
                    continue;
                }
                if disc < 0.0 {
                    assert!(hits.is_empty(), "{o:?} {d:?}: {hits:?}");
                    continue;
                }
                let (t0, t1) = (
                    (-b - disc.sqrt()) / (2.0 * a),
                    (-b + disc.sqrt()) / (2.0 * a),
                );
                let inside = |t: f64| (0.0..=20.0).contains(&(o.z + t * d.z));
                assert!(
                    inside(t0) && inside(t1),
                    "the rays stay on the side: {o:?} {d:?}"
                );
                assert_eq!(hits.len(), 2, "{o:?} {d:?}: {hits:?}");
                assert!(
                    (hits[0].distance - t0).abs() < 1e-9 && (hits[1].distance - t1).abs() < 1e-9,
                    "{o:?} {d:?}: {hits:?} {t0} {t1}"
                );
                crossed += 1;
            }
        }
        assert!(crossed > 150, "{crossed}");
    }

    /// A sphere is crossed in closed form (`Sphere::line_crossings`): rays through and beside the
    /// radius-5 ball about the origin enter it and leave it where the ball says, to 1e-9, also
    /// through its poles and its seam; and inside a face each hit tells which of the two it is.
    #[test]
    fn rays_enter_and_leave_a_ball_where_the_sphere_says() {
        let mut k = Kernel::default();
        let mut ball =
            crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 5.0).unwrap();
        let mut told = 0;
        for i in -12..=12 {
            let y = f64::from(i) * 0.5;
            for (o, d) in [
                (Point3::new(-30.0, y, 1.0), Vec3::new(1.0, 0.0, 0.0)),
                (Point3::new(-30.0, y, 0.5), Vec3::new(1.0, 0.1, 0.05)),
                (Point3::new(y, 0.0, 30.0), Vec3::new(0.0, 0.0, -1.0)),
                (Point3::new(30.0, 0.0, y), Vec3::new(-1.0, 0.0, 0.0)),
            ] {
                let d = d * (1.0 / d.length());
                let hits = face_hits(&k, &mut ball, Ray::new(o, d).unwrap()).unwrap();
                let at = -o.dot(d);
                let nearest = (o + d * at).length();
                if (nearest - 5.0).abs() < 1e-3 {
                    continue;
                }
                if nearest > 5.0 {
                    assert!(hits.is_empty(), "{o:?} {d:?}: {hits:?}");
                    continue;
                }
                let half = (25.0 - nearest * nearest).sqrt();
                let [first, last] = hits.as_slice() else {
                    panic!("{o:?} {d:?}: {hits:?}");
                };
                for (hit, want, enters) in [(first, at - half, true), (last, at + half, false)] {
                    assert!((hit.distance - want).abs() < 1e-9, "{o:?} {d:?}: {hits:?}");
                    assert!(
                        hit.enters.is_none_or(|e| e == enters),
                        "{o:?} {d:?}: {hits:?}"
                    );
                    told += usize::from(hit.enters.is_some());
                }
            }
        }
        assert!(told > 60, "{told}");
    }

    /// A leaning side is crossed in closed form too: rays through the frustum of radii 6 at z = 0
    /// and 2 at z = 8 go in and out where its circles say, level ones at `±√(R² - y²)` with
    /// `R = 6 - z / 2`, and ones along the axis from the side to the base or the other way.
    #[test]
    fn rays_enter_and_leave_a_leaning_side_where_its_circles_say() {
        let mut k = Kernel::default();
        let mut frustum =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 6.0, 2.0, 8.0)
                .unwrap();
        for i in 1..=15 {
            let z = 0.5 * f64::from(i);
            let r = 6.0 - 0.5 * z;
            let half = (r * r - 1.21).sqrt();
            for (o, d, want) in [
                (
                    Point3::new(-30.0, 1.1, z),
                    Vec3::X,
                    [30.0 - half, 30.0 + half],
                ),
                (
                    Point3::new(1.1, 30.0, z),
                    Vec3::Y * -1.0,
                    [30.0 - half, 30.0 + half],
                ),
                (Point3::new(0.0, r, 20.0), Vec3::Z * -1.0, [20.0 - z, 20.0]),
                (Point3::new(-r, 0.0, -20.0), Vec3::Z, [20.0, 20.0 + z]),
            ] {
                let hits = face_hits(&k, &mut frustum, Ray::new(o, d).unwrap()).unwrap();
                assert_eq!(hits.len(), 2, "{o:?} {d:?}: {hits:?}");
                for (hit, want) in hits.iter().zip(want) {
                    assert!((hit.distance - want).abs() < 1e-9, "{o:?} {d:?}: {hits:?}");
                }
                assert_eq!((hits[0].enters, hits[1].enters), (Some(true), Some(false)));
            }
        }
        // level with the cone's missing tip, where the side carried on is crossed: nothing
        let over = Ray::new(Point3::new(-30.0, 0.0, 9.0), Vec3::X).unwrap();
        assert!(face_hits(&k, &mut frustum, over).unwrap().is_empty());
    }

    /// A torus is crossed without a solve (`Torus::line_crossings`): rays through a ring of radii
    /// 10 and 3 enter and leave it where its section's circle says, across it at `10 ± √(9 - z²)`
    /// on both sides of the axis (its seam among them) and along the axis at `±√(9 - (x - 10)²)`.
    #[test]
    fn rays_enter_and_leave_a_ring_where_its_section_says() {
        let mut k = Kernel::default();
        let mut ring =
            crate::primitive::api_primitives::create_torus(&mut k, Point3::ZERO, 10.0, 3.0)
                .unwrap();
        let mut told = 0;
        for i in -11..=11 {
            let z = f64::from(i) * 0.25;
            let half = (9.0 - z * z).sqrt();
            let across = [20.0 - half, 20.0 + half, 40.0 - half, 40.0 + half];
            let along = [20.0 - half, 20.0 + half];
            for (o, d, want) in [
                (
                    Point3::new(-30.0, 0.0, z),
                    Vec3::new(1.0, 0.0, 0.0),
                    across.as_slice(),
                ),
                (
                    Point3::new(0.0, 30.0, z),
                    Vec3::new(0.0, -1.0, 0.0),
                    across.as_slice(),
                ),
                (
                    Point3::new(10.0 + z, 0.0, 20.0),
                    Vec3::new(0.0, 0.0, -1.0),
                    along.as_slice(),
                ),
                (
                    Point3::new(0.0, -10.0 + z, -20.0),
                    Vec3::new(0.0, 0.0, 1.0),
                    along.as_slice(),
                ),
            ] {
                let ray = Ray::new(o, d).unwrap();
                let face = bp1::faces(&ring, None).unwrap()[0];
                assert!(matches!(
                    plane_crossing(&ring, face, ray, 80.0, 1e-3).unwrap(),
                    PlaneCrossing::OnWhole(at) if at.len() == want.len()
                ));
                let hits = face_hits(&k, &mut ring, ray).unwrap();
                assert_eq!(hits.len(), want.len(), "{o:?} {d:?}: {hits:?}");
                for (n, (hit, want)) in hits.iter().zip(want).enumerate() {
                    assert!((hit.distance - want).abs() < 1e-9, "{o:?} {d:?}: {hits:?}");
                    assert!(
                        hit.enters.is_none_or(|e| e == (n % 2 == 0)),
                        "{o:?} {d:?}: {hits:?}"
                    );
                    told += usize::from(hit.enters.is_some());
                }
            }
        }
        assert!(told > 60, "{told}");
        // beside the ring, over it and through its hole: nothing
        for (o, d) in [
            (Point3::new(-30.0, 13.5, 0.0), Vec3::new(1.0, 0.0, 0.0)),
            (Point3::new(-30.0, 0.0, 3.5), Vec3::new(1.0, 0.0, 0.0)),
            (Point3::new(2.0, 1.0, 30.0), Vec3::new(0.0, 0.0, -1.0)),
        ] {
            let hits = face_hits(&k, &mut ring, Ray::new(o, d).unwrap()).unwrap();
            assert!(hits.is_empty(), "{o:?} {d:?}: {hits:?}");
        }
    }

    /// A hit placed inside its face by the face's own classifier ([`face_class`]) is one the
    /// B-rep's boundary solve places there too: for every hit of 676 rays each over a cylinder
    /// and over a box with a sphere on top (along and across the axes, through edges, seams
    /// and poles), [`BrepQuery::entity_at`] at the hit's point is its face, or an edge or a
    /// vertex of that face.
    #[test]
    fn every_hit_is_where_the_brep_boundary_solve_places_it() {
        let mut k = Kernel::default();
        let cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let block = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let ball = crate::primitive::api_primitives::create_sphere(
            &mut k,
            Point3::new(0.0, 0.0, 20.0),
            2.0,
        )
        .unwrap();
        let two = crate::boolean::api_brep::boolean_union(&mut k, block, ball).unwrap();
        for mut b in [cylinder, two] {
            let tolerance = brep_zone_tol_3d(&k, &b, SmallTopoType::NormalSize);
            let query = BrepQuery::of_brep(&b);
            let mut checked = 0;
            for i in -6..=6 {
                for j in -6..=6 {
                    let (a, c) = (f64::from(i), f64::from(j));
                    for (o, d) in [
                        (Point3::new(-30.0, a, 10.0 + c), Vec3::new(1.0, 0.0, 0.0)),
                        (Point3::new(a, c, -30.0), Vec3::new(0.0, 0.0, 1.0)),
                        (
                            Point3::new(a, -30.0, 20.0 + 0.5 * c),
                            Vec3::new(0.0, 1.0, 0.0),
                        ),
                        (Point3::new(a, c, 10.0), Vec3::new(1.0, 1.0, 0.5)),
                    ] {
                        for hit in face_hits(&k, &mut b, Ray::new(o, d).unwrap()).unwrap() {
                            let faces = match query
                                .entity_at(&k, &mut BrepEdit::new(&mut b), hit.point, tolerance)
                                .unwrap()
                            {
                                Some(EntityRef::Face(f)) => vec![f],
                                Some(EntityRef::Edge(e)) => edge::faces(&b, e, None).unwrap(),
                                Some(EntityRef::Vertex(v)) => vertex::faces(&b, v).unwrap(),
                                other => panic!("{hit:?} from {o:?} along {d:?}: {other:?}"),
                            };
                            assert!(
                                faces.contains(&hit.face),
                                "{hit:?} from {o:?} along {d:?}: {faces:?}"
                            );
                            checked += 1;
                        }
                    }
                }
            }
            assert!(checked > 300, "{checked}");
        }
    }

    /// [`face_hits_kept`] answers every ray as [`face_hits`] does, while the rays make the
    /// B-rep's missing UV trim curves (every one taken off first), and its kept queries are not
    /// read for another B-rep: a scan over a cylinder, then over a box with a sphere on top
    /// (two lumps), with one [`KeptRays`] for both, hit for hit (distance, point, face) as
    /// fresh rays on copies of each; between them a narrower cylinder whose faces have the
    /// cylinder's ids, so only the body's identity tells its queries from the cylinder's. Rays
    /// along and across the axes, through edges, seams and poles and past the bodies.
    #[test]
    fn rays_kept_on_one_brep_hit_as_fresh_rays_do() {
        let mut k = Kernel::default();
        let strip = |b: &mut Brep| {
            let uses: Vec<_> = b.edgeuses().ids().collect();
            for u in uses {
                b.edgeuse_mut(u).unwrap().uv_trim_curve = None;
            }
        };
        let cylinder = |k: &mut Kernel| {
            crate::primitive::api_primitives::create_cylinder(k, Point3::ZERO, 5.0, 20.0).unwrap()
        };
        // the same faces by id as `cylinder`'s, another body
        let narrower = |k: &mut Kernel| {
            crate::primitive::api_primitives::create_cylinder(k, Point3::ZERO, 3.0, 20.0).unwrap()
        };
        let two = |k: &mut Kernel| {
            let block = crate::primitive::api_primitives::create_box(
                k,
                Point3::new(-5.0, -5.0, 0.0),
                10.0,
                10.0,
                10.0,
            )
            .unwrap();
            let ball = crate::primitive::api_primitives::create_sphere(
                k,
                Point3::new(0.0, 0.0, 20.0),
                2.0,
            )
            .unwrap();
            crate::boolean::api_brep::boolean_union(k, block, ball).unwrap()
        };
        let mut rays = Vec::new();
        for i in -6..=6 {
            for j in -6..=6 {
                let (a, c) = (f64::from(i), f64::from(j));
                rays.push((Point3::new(-30.0, a, 10.0 + c), Vec3::new(1.0, 0.0, 0.0)));
                rays.push((Point3::new(a, c, -30.0), Vec3::new(0.0, 0.0, 1.0)));
                rays.push((
                    Point3::new(a, -30.0, 20.0 + 0.5 * c),
                    Vec3::new(0.0, 1.0, 0.0),
                ));
                rays.push((Point3::new(a, c, 10.0), Vec3::new(1.0, 1.0, 0.5)));
            }
        }
        let hits = |h: Vec<FaceHit>| {
            h.into_iter()
                .map(|h| (h.distance, h.point, h.face))
                .collect::<Vec<_>>()
        };
        let mut kept = KeptRays::default();
        for make in [&cylinder as &dyn Fn(&mut Kernel) -> Brep, &narrower, &two] {
            let (mut scanned, mut fresh) = (make(&mut k), make(&mut k));
            strip(&mut scanned);
            strip(&mut fresh);
            for &(o, d) in &rays {
                let ray = Ray::new(o, d).unwrap();
                let want = hits(face_hits(&k, &mut fresh, ray).unwrap());
                let got = hits(face_hits_kept(&k, &mut scanned, ray, &mut kept).unwrap());
                assert_eq!(got, want, "ray from {o:?} along {d:?}");
            }
            assert!(kept.query.is_some());
            assert!(
                scanned
                    .edgeuses()
                    .iter()
                    .any(|(_, u)| u.uv_trim_curve.is_some()),
                "the rays made no UV trim curves: the case does not test them"
            );
        }
    }

    /// The rays of the #21325 review. Along +x at y = 0, z = 10 the radius-5 cylinder about z
    /// is crossed at x = -5 and on its seam at x = 5: two hits, at 15 and 25, and the same
    /// two from x = 20 the other way. Up the axis of the radius-2 sphere at (0, 0, 20) from
    /// the origin: its poles once each, at 18 and 22; along +x at z = 20, (2, 0, 20) on its
    /// seam once. Past the side y = 5 of the cube [-5, 5]^3 by 5e-4, outside the zone
    /// tolerance, nothing, as for `first_face_hit`. From (1, 1, 1) through the corner
    /// (5, 5, 5) the three faces there at that point and one distance, 4 sqrt 3, in the faces'
    /// order; from (1, 1, 0) through the edge x = y = 5 its two faces at (5, 5, 0), 4 sqrt 2.
    #[test]
    fn a_ray_through_a_seam_pole_edge_or_corner_hits_each_face_there_once() {
        let mut k = Kernel::default();
        let along = |k: &Kernel, b: &mut Brep, o: [f64; 3], d: [f64; 3]| {
            let ray = Ray::new(Point3::new(o[0], o[1], o[2]), Vec3::new(d[0], d[1], d[2]));
            face_hits(k, b, ray.unwrap()).unwrap()
        };
        let at = |hits: &[FaceHit], want: &[(f64, [f64; 3])]| {
            assert_eq!(hits.len(), want.len(), "{hits:?}");
            for (hit, (distance, [x, y, z])) in hits.iter().zip(want) {
                assert!((hit.distance - distance).abs() < 1e-9, "{hits:?}");
                assert!(
                    hit.point.distance(Point3::new(*x, *y, *z)) < 1e-9,
                    "{hits:?}"
                );
            }
        };
        let mut tube =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let hits = along(&k, &mut tube, [-20.0, 0.0, 10.0], [1.0, 0.0, 0.0]);
        at(
            &hits,
            &[(15.0, [-5.0, 0.0, 10.0]), (25.0, [5.0, 0.0, 10.0])],
        );
        let hits = along(&k, &mut tube, [20.0, 0.0, 10.0], [-1.0, 0.0, 0.0]);
        at(
            &hits,
            &[(15.0, [5.0, 0.0, 10.0]), (25.0, [-5.0, 0.0, 10.0])],
        );

        let mut ball = crate::primitive::api_primitives::create_sphere(
            &mut k,
            Point3::new(0.0, 0.0, 20.0),
            2.0,
        )
        .unwrap();
        let hits = along(&k, &mut ball, [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        at(&hits, &[(18.0, [0.0, 0.0, 18.0]), (22.0, [0.0, 0.0, 22.0])]);
        let hits = along(&k, &mut ball, [-20.0, 0.0, 20.0], [1.0, 0.0, 0.0]);
        at(
            &hits,
            &[(18.0, [-2.0, 0.0, 20.0]), (22.0, [2.0, 0.0, 20.0])],
        );

        let mut cube = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, -5.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let past = [-20.0, 5.0005, 0.0];
        assert!(along(&k, &mut cube, past, [1.0, 0.0, 0.0]).is_empty());
        let first = |b: &mut Brep, o: [f64; 3], d: [f64; 3]| {
            let ray = Ray::new(Point3::new(o[0], o[1], o[2]), Vec3::new(d[0], d[1], d[2]));
            BrepQuery::of_brep(b)
                .first_face_hit(&k, b, ray.unwrap())
                .unwrap()
        };
        assert_eq!(first(&mut cube, past, [1.0, 0.0, 0.0]), None);
        let order = bp1::faces(&cube, None).unwrap();
        let rank = |f: FaceId| order.iter().position(|&g| g == f).unwrap();
        for (o, d, faces, distance, [x, y, z]) in [
            (
                [1.0, 1.0, 1.0],
                [1.0, 1.0, 1.0],
                3,
                4.0 * 3.0_f64.sqrt(),
                [5.0, 5.0, 5.0],
            ),
            (
                [1.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
                2,
                4.0 * 2.0_f64.sqrt(),
                [5.0, 5.0, 0.0],
            ),
        ] {
            let hits = along(&k, &mut cube, o, d);
            assert_eq!(hits.len(), faces, "{hits:?}");
            assert!((hits[0].distance - distance).abs() < 1e-9, "{hits:?}");
            assert!(
                hits[0].point.distance(Point3::new(x, y, z)) < 1e-9,
                "{hits:?}"
            );
            for pair in hits.windows(2) {
                assert_eq!(pair[0].point, pair[1].point, "{hits:?}");
                assert_eq!(pair[0].distance, pair[1].distance, "{hits:?}");
                assert!(rank(pair[0].face) < rank(pair[1].face), "{hits:?}");
            }
            let one = first(&mut cube, o, d).unwrap();
            assert!(hits.iter().any(|h| h.face == one.face), "{one:?} {hits:?}");
        }
    }

    /// The rays of the #21603 review. Along +x at z = 10, y = 4.9999 the radius-5 cylinder
    /// about z is crossed at a grazing angle at x = -+sqrt(25 - 4.9999^2), about 0.0316: two
    /// hits, the first where `first_face_hit` lands; the same for the radius-2 sphere at
    /// (0, 0, 20) along +x at y = 1.999, z = 20. Through the axis of the radius-4e-4 cylinder
    /// from 20 away, its two crossings 8e-4 apart are two hits, at 19.9996 and 20.0004, the
    /// first where `first_face_hit` lands. At y = 4.99999 the ray is within the tolerance of
    /// the cylinder's side over a stretch: its two ends, 20 -+ sqrt(25 - y^2), are the hits.
    /// Through the hole of the torus of radii 10 and 2 about z, along +x at y = 7.99999, the
    /// outer crossings at 20 -+ sqrt(144 - y^2) and the ends of the stretch past the hole at
    /// 20 -+ sqrt(64 - y^2): four hits of its one face. Along +x in the plane z = 5 of the cube
    /// [-5, 5]^3, the ray lies along that face: only the sides x = -5 and x = 5, at 15 and 25.
    #[test]
    fn a_grazing_or_close_pair_of_crossings_are_hits_and_a_stretch_along_a_face_is_none() {
        let mut k = Kernel::default();
        let ray = |o: [f64; 3]| Ray::new(Point3::new(o[0], o[1], o[2]), Vec3::new(1.0, 0.0, 0.0));
        let both = |k: &Kernel, b: &mut Brep, o: [f64; 3]| {
            let hits = face_hits(k, b, ray(o).unwrap()).unwrap();
            let first = BrepQuery::of_brep(b)
                .first_face_hit(k, b, ray(o).unwrap())
                .unwrap()
                .unwrap();
            (hits, first)
        };
        let mut tube =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let mut ball = crate::primitive::api_primitives::create_sphere(
            &mut k,
            Point3::new(0.0, 0.0, 20.0),
            2.0,
        )
        .unwrap();
        let mut thin = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(1.0, 0.0, 0.0),
            4e-4,
            1.0,
        )
        .unwrap();
        for (b, o, half) in [
            (
                &mut tube,
                [-20.0, 4.9999, 10.0],
                (25.0 - 4.9999_f64 * 4.9999).sqrt(),
            ),
            (
                &mut ball,
                [-20.0, 1.999, 20.0],
                (4.0 - 1.999_f64 * 1.999).sqrt(),
            ),
            (&mut thin, [-19.0, 0.0, 0.5], 4e-4),
        ] {
            let (hits, first) = both(&k, b, o);
            assert_eq!(hits.len(), 2, "{hits:?}");
            assert!((hits[0].distance - (20.0 - half)).abs() < 1e-6, "{hits:?}");
            assert!((hits[1].distance - (20.0 + half)).abs() < 1e-6, "{hits:?}");
            assert!(
                (first.distance - hits[0].distance).abs() < 1e-6,
                "{first:?} {hits:?}"
            );
        }
        let close = |hits: &[FaceHit], want: &[f64]| {
            assert_eq!(hits.len(), want.len(), "{hits:?}");
            for (hit, distance) in hits.iter().zip(want) {
                assert!((hit.distance - distance).abs() < 1e-6, "{hits:?}");
            }
        };
        let (hits, first) = both(&k, &mut tube, [-20.0, 4.99999, 10.0]);
        let half = (25.0 - 4.99999_f64 * 4.99999).sqrt();
        close(&hits, &[20.0 - half, 20.0 + half]);
        assert!(
            (first.distance - hits[0].distance).abs() < 1e-6,
            "{first:?} {hits:?}"
        );
        let mut ring =
            crate::primitive::api_primitives::create_torus(&mut k, Point3::ZERO, 10.0, 2.0)
                .unwrap();
        let (hits, first) = both(&k, &mut ring, [-20.0, 7.99999, 0.0]);
        let outer = (144.0 - 7.99999_f64 * 7.99999).sqrt();
        let inner = (64.0 - 7.99999_f64 * 7.99999).sqrt();
        close(
            &hits,
            &[20.0 - outer, 20.0 - inner, 20.0 + inner, 20.0 + outer],
        );
        assert!(
            (first.distance - hits[0].distance).abs() < 1e-6,
            "{first:?} {hits:?}"
        );

        let mut cube = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, -5.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let hits = face_hits(&k, &mut cube, ray([-20.0, 0.0, 5.0]).unwrap()).unwrap();
        assert_eq!(hits.len(), 2, "{hits:?}");
        assert!((hits[0].distance - 15.0).abs() < 1e-9, "{hits:?}");
        assert!((hits[1].distance - 25.0).abs() < 1e-9, "{hits:?}");
        assert_ne!(hits[0].face, hits[1].face, "{hits:?}");
    }

    /// The rays of the third #21603 review. Along +z at x = 1.99999, y = 0, the ray grazes
    /// the radius-2 sphere's equator in its seam's half-plane: the ends of its stretch, on the
    /// seam, are its crossings 20 -+ sqrt(4 - x^2). Along +x at y = 4.99999, z = 19.999995 it
    /// grazes the rim of the radius-5 cylinder of height 20: the ends of the side's stretch
    /// are its crossings 20 -+ sqrt(25 - y^2). At a slope e of 1e-3 and 1e-4, up the cylinder
    /// from (0, 5 - 30e, -20) along (0, e, 1), it enters the bottom at 20 sqrt(1 + e^2) and
    /// crosses the side at a shallow angle at 30 sqrt(1 + e^2); from (0, 5 + 5e, 5) along
    /// (0, -e, 1) it enters the side at 5 sqrt(1 + e^2) and leaves the top at
    /// 15 sqrt(1 + e^2), its side crossing on a span join of the side's surface (#21621). The
    /// first hit of each where `first_face_hit` lands, and on the shallow rays at the same face.
    #[test]
    fn a_ray_grazing_a_seam_or_a_rim_or_crossing_a_wall_shallowly_meets_it() {
        let mut k = Kernel::default();
        let hits_and_first = |k: &Kernel, b: &mut Brep, o: [f64; 3], d: [f64; 3]| {
            let ray = || Ray::new(Point3::new(o[0], o[1], o[2]), Vec3::new(d[0], d[1], d[2]));
            let hits = face_hits(k, b, ray().unwrap()).unwrap();
            let first = BrepQuery::of_brep(b)
                .first_face_hit(k, b, ray().unwrap())
                .unwrap()
                .unwrap();
            (hits, first)
        };
        let close = |hits: &[FaceHit], want: &[f64]| {
            assert_eq!(hits.len(), want.len(), "{hits:?}");
            for (hit, distance) in hits.iter().zip(want) {
                assert!((hit.distance - distance).abs() < 1e-6, "{hits:?}");
            }
        };
        let mut ball =
            crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 2.0).unwrap();
        let (hits, first) = hits_and_first(&k, &mut ball, [1.99999, 0.0, -20.0], [0.0, 0.0, 1.0]);
        let half = (4.0 - 1.99999_f64 * 1.99999).sqrt();
        close(&hits, &[20.0 - half, 20.0 + half]);
        assert!(
            (first.distance - hits[0].distance).abs() < 1e-6,
            "{first:?} {hits:?}"
        );

        let mut tube =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let (hits, first) =
            hits_and_first(&k, &mut tube, [-20.0, 4.99999, 19.999995], [1.0, 0.0, 0.0]);
        let half = (25.0 - 4.99999_f64 * 4.99999).sqrt();
        close(&hits, &[20.0 - half, 20.0 + half]);
        assert!(
            (first.distance - hits[0].distance).abs() < 1e-6,
            "{first:?} {hits:?}"
        );

        for e in [1e-3, 1e-4] {
            let stretch = (1.0_f64 + e * e).sqrt();
            let (hits, first) =
                hits_and_first(&k, &mut tube, [0.0, 5.0 - 30.0 * e, -20.0], [0.0, e, 1.0]);
            close(&hits, &[20.0 * stretch, 30.0 * stretch]);
            assert!(
                (first.distance - hits[0].distance).abs() < 1e-6 && first.face == hits[0].face,
                "{e} {first:?} {hits:?}"
            );
            let (hits, first) =
                hits_and_first(&k, &mut tube, [0.0, 5.0 + 5.0 * e, 5.0], [0.0, -e, 1.0]);
            close(&hits, &[5.0 * stretch, 15.0 * stretch]);
            assert!(
                (first.distance - hits[0].distance).abs() < 1e-6 && first.face == hits[0].face,
                "{e} {first:?} {hits:?}"
            );
        }
    }

    /// At each latitude and longitude, the ray passes the centre at distance `offset`
    /// and at ray parameter 20. Its squared distance to the centre is therefore
    /// `offset² + (t - 20)²`, including when the ray lies in the seam plane.
    fn check_sphere_silhouette_hits(inset: f64, expected: &[f64]) {
        let mut k = Kernel::default();
        for latitude in [0.0_f64, 45.0] {
            let (sin_lat, cos_lat) = det::sin_cos(latitude.to_radians());
            for longitude in [0.0_f64, 30.0, 90.0, 200.0] {
                let mut ball =
                    crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 2.0)
                        .unwrap();
                let (sin_lon, cos_lon) = det::sin_cos(longitude.to_radians());
                let radial = Vec3::new(cos_lon, sin_lon, 0.0);
                let axis = Vec3::new(0.0, 0.0, 1.0);
                let foot = (cos_lat * radial + sin_lat * axis) * (2.0 - inset);
                let direction = -sin_lat * radial + cos_lat * axis;
                let ray = Ray::new(foot - 20.0 * direction, direction).unwrap();
                let hits = face_hits(&k, &mut ball, ray).unwrap();
                let case = (inset, latitude, longitude);
                assert_eq!(hits.len(), expected.len(), "{case:?}: {hits:?}");
                for (hit, distance) in hits.iter().zip(expected) {
                    assert!((hit.distance - distance).abs() < 1e-9, "{case:?}: {hits:?}");
                }
            }
        }
    }

    #[test]
    fn a_ray_just_inside_a_sphere_silhouette_crosses_twice_on_and_off_the_seam() {
        for inset in [1e-7, 1e-6] {
            let half = (inset * (4.0_f64 - inset)).sqrt();
            check_sphere_silhouette_hits(inset, &[20.0 - half, 20.0 + half]);
        }
    }

    #[test]
    fn a_tangent_ray_touches_a_sphere_once_on_and_off_the_seam() {
        check_sphere_silhouette_hits(0.0, &[20.0]);
    }

    #[test]
    fn a_sphere_ray_keeps_a_graze_or_origin_contact_within_the_zone_tolerance() {
        let mut k = Kernel::default();
        let cases: [(Point3, Vec3, &[f64]); 3] = [
            // The ray points away from the sphere. Its closest point is its real start.
            (Point3::new(2.000_005, 0.0, 0.0), Vec3::X, &[0.0]),
            // The minimum gap is at the equator, inside and outside the zone tolerance.
            (Point3::new(2.000_005, 0.0, -20.0), Vec3::Z, &[20.0]),
            (Point3::new(2.000_02, 0.0, -20.0), Vec3::Z, &[]),
        ];
        for (origin, direction, expected) in cases {
            let mut ball =
                crate::primitive::api_primitives::create_sphere(&mut k, Point3::ZERO, 2.0).unwrap();
            let hits = face_hits(&k, &mut ball, Ray::new(origin, direction).unwrap()).unwrap();
            assert_eq!(hits.len(), expected.len(), "{origin:?}: {hits:?}");
            for (hit, distance) in hits.iter().zip(expected) {
                assert!(
                    (hit.distance - distance).abs() < 1e-9,
                    "{origin:?}: {hits:?}"
                );
            }
        }
    }

    /// #21621 and the #22030 reviews: shallow rays through a cylinder's side. On the
    /// cylinder of radius r and height 4r about z, the ray through p = r(cos t, sin t, 0) +
    /// (0, 0, 2r) on its side along d = c r̂ + s t̂ + ẑ (r̂ and t̂ the radial and tangent
    /// directions at p; c = -e inward, e outward), from p - rd. At p + kd its
    /// squared distance from the axis is r^2 + 2rck + (c^2 + s^2)k^2, so it crosses the side
    /// at k = 0 and at k = -2rc / (c^2 + s^2). A hit is a point of the side within T (the
    /// zone tolerance plus the side's) of the ray, so its k is where that distance is within
    /// T of r: between the roots for r + T and not between those for r - T; both queries
    /// give the side first, at a k in that set's piece around the first crossing past the
    /// origin (k = -r), and `first_face_hit`'s point is the surface's at its (u, v), within
    /// T of the ray. The origin is outside the side for every inward ray, and inside it
    /// for an outward one only where c^2 + s^2 < 2c (the unskewed ones among them).
    /// Unskewed and inward, the ray then leaves through the top at k = 2r, within T. The
    /// rays, each inward and outward unless said: on radius 5, e = 1e-4, 1e-3 and 2e-3,
    /// s = 0, +-0.003, +-0.01, +-0.05, at t = 0 (the seam), 45, 89, 90, 180 and 270 degrees
    /// (90, 180 and 270 the joins of the side surface's spans), the unskewed one at 270
    /// degrees at e = 1e-4 outward only; on radius 500, 5000 and 50000, e = 1e-5,
    /// s = 0.01, at 67.5 degrees, inward only; on radius 50000, e = 1e-3 and 1e-4,
    /// s = +-0.1, at 67.5, 80, 85 and 90; on radius 0.5, e = 1e-4, s = +-0.01, at 89 and
    /// 90. `first_face_hit`'s distance is its point's from the origin, within T. Every ray
    /// that misses is listed.
    #[test]
    fn a_shallow_ray_meets_a_cylinder_side_at_its_seam_and_span_joins() {
        let mut k = Kernel::default();
        // the roots of a k^2 + b k = rhs, least first (b is never 0 here)
        let roots = |a: f64, b: f64, rhs: f64| -> Option<(f64, f64)> {
            let disc = b * b + 4.0 * a * rhs;
            if disc < 0.0 {
                return None;
            }
            let q = -0.5 * (b + b.signum() * disc.sqrt());
            let (k1, k2) = (q / a, -rhs / q);
            Some((k1.min(k2), k1.max(k2)))
        };
        // each ray's directions: `true` is inward (c = -e)
        let (both, inward_only, outward_only): (&[bool], &[bool], &[bool]) =
            (&[true, false], &[true], &[false]);
        let mut cases = Vec::new();
        for e in [1e-4, 1e-3, 2e-3] {
            for degrees in [0.0_f64, 45.0, 89.0, 90.0, 180.0, 270.0] {
                for skew in [0.0, 0.003, -0.003, 0.01, -0.01, 0.05, -0.05] {
                    let unskewed_at_270 = e == 1e-4 && degrees == 270.0 && skew == 0.0;
                    let inwards = if unskewed_at_270 { outward_only } else { both };
                    cases.push((5.0, e, skew, degrees, inwards));
                }
            }
        }
        for r in [500.0, 5000.0, 50000.0] {
            cases.push((r, 1e-5, 0.01, 67.5, inward_only));
        }
        for e in [1e-3, 1e-4] {
            for degrees in [67.5, 80.0, 85.0, 90.0] {
                for skew in [0.1, -0.1] {
                    cases.push((50000.0, e, skew, degrees, both));
                }
            }
        }
        for degrees in [89.0, 90.0] {
            for skew in [0.01, -0.01] {
                cases.push((0.5, 1e-4, skew, degrees, both));
            }
        }
        let mut bodies: Vec<(f64, Brep, FaceId, FaceId, f64)> = Vec::new();
        let mut misses = Vec::new();
        for (r, e, skew, degrees, inwards) in cases {
            if !bodies.iter().any(|body| body.0 == r) {
                let mut tube = crate::primitive::api_primitives::create_cylinder(
                    &mut k,
                    Point3::ZERO,
                    r,
                    4.0 * r,
                )
                .unwrap();
                let middle = Point3::new(0.0, 0.0, 2.0 * r);
                let mut face_along = |d: Vec3| {
                    let ray = Ray::new(middle, d).unwrap();
                    BrepQuery::of_brep(&tube)
                        .first_face_hit(&k, &mut tube, ray)
                        .unwrap()
                        .unwrap()
                        .face
                };
                let side = face_along(Vec3::new(1.0, 1.0, 0.0));
                let top = face_along(Vec3::new(0.0, 0.0, 1.0));
                let within = brep_zone_tol_3d(&k, &tube, SmallTopoType::NormalSize)
                    + face::p2::tolerance(&tube, side).unwrap();
                bodies.push((r, tube, side, top, within));
            }
            let Some((_, tube, side, top, within)) = bodies.iter_mut().find(|body| body.0 == r)
            else {
                continue;
            };
            let (side, top, within) = (*side, *top, *within);
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let radial = Vec3::new(cos, sin, 0.0);
            let tangent = Vec3::new(-sin, cos, 0.0);
            let p = Point3::new(r * cos, r * sin, 2.0 * r);
            for &inward in inwards {
                let c = if inward { -e } else { e };
                let d = radial * c + tangent * skew + Vec3::new(0.0, 0.0, 1.0);
                let length = d.length();
                let ray = Ray::new(p - d * r, d).unwrap();
                let at = (r, e, skew, degrees, inward);
                let (a, b) = (c * c + skew * skew, 2.0 * r * c);
                let first = [0.0, -b / a]
                    .into_iter()
                    .filter(|&k1| k1 > -r)
                    .fold(f64::INFINITY, f64::min);
                let (p1, p2) = roots(a, b, det::powi(r + within, 2) - r * r).unwrap();
                let (lo, hi) = match roots(a, b, det::powi(r - within, 2) - r * r) {
                    Some((q1, _)) if first <= q1 => (p1, q1),
                    Some((_, q2)) if first >= q2 => (q2, p2),
                    Some(_) => (first, first),
                    None => (p1, p2),
                };
                let slack = 1e-9 * (1.0 + r);
                let in_band = |distance: f64| {
                    let k1 = distance / length - r;
                    k1 >= lo - slack && k1 <= hi + slack
                };
                let hits = face_hits(&k, tube, ray).unwrap();
                if !hits
                    .first()
                    .is_some_and(|h| h.face == side && in_band(h.distance))
                {
                    misses.push(format!("face_hits {at:?}: {hits:?}, k in [{lo}, {hi}]"));
                }
                if skew == 0.0 && inward {
                    let top_at = 3.0 * r * length;
                    let leaves = hits.get(1).is_some_and(|h| {
                        h.face == top && (h.distance - top_at).abs() <= within * length
                    });
                    if hits.len() != 2 || !leaves {
                        misses.push(format!("face_hits top {at:?}: {hits:?}"));
                    }
                }
                let found = BrepQuery::of_brep(tube)
                    .first_face_hit(&k, tube, ray)
                    .unwrap();
                let Some(first_hit) = found else {
                    misses.push(format!("first_face_hit {at:?}: none, k in [{lo}, {hi}]"));
                    continue;
                };
                let surface = face::p2::surface(tube, side).unwrap().unwrap();
                let w = first_hit.point - ray.origin;
                let off_ray = (w - ray.direction * w.dot(ray.direction)).length();
                if first_hit.face != side
                    || !in_band(first_hit.distance)
                    || surface.evaluate_point(&k, first_hit.uv).unwrap() != first_hit.point
                    || off_ray > within
                    || (w.length() - first_hit.distance).abs() > within
                {
                    misses.push(format!(
                        "first_face_hit {at:?}: {first_hit:?}, k in [{lo}, {hi}]"
                    ));
                }
            }
        }
        assert!(
            misses.is_empty(),
            "{} misses:\n{}",
            misses.len(),
            misses.join("\n")
        );
    }

    /// Rays through the middle of each edge and each corner of the box [0, 10]^3, from
    /// three directions each, and the #22030 review's rays: through the box's edges and
    /// corners, and from (5 + 5 cos 45, 5 sin 45, 25) and (10, 0, 25) along (-5, 0, -5)
    /// through the top rim of the radius-5 cylinder of height 20, the second on its seam.
    /// `first_face_hit` names the face `face_hits` gives first, at its distance within
    /// twice the zone tolerance, with its point the surface's at its (u, v).
    #[test]
    fn first_face_hit_at_an_edge_or_corner_is_face_hits_first() {
        let mut k = Kernel::default();
        let mut block =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let mut tube =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let half = 0.5_f64.sqrt();
        let mut rays = vec![
            ([20.0, 12.0, 5.0], [-10.0, -2.0, 0.0], false),
            ([20.0, 15.0, 5.0], [-10.0, -5.0, 0.0], false),
            ([15.0, 20.0, 5.0], [-5.0, -10.0, 0.0], false),
            ([20.0, 15.0, 17.0], [-10.0, -5.0, -7.0], false),
            ([20.0, 20.0, 20.0], [-1.0, -1.0, -1.0], false),
            ([-5.0, 5.0, 15.0], [5.0, 0.0, -5.0], false),
            (
                [5.0 + 5.0 * half, 5.0 * half, 25.0],
                [-5.0, 0.0, -5.0],
                true,
            ),
            ([10.0, 0.0, 25.0], [-5.0, 0.0, -5.0], true),
        ];
        let out = |c: f64| {
            if c == 0.0 {
                -1.0
            } else if c == 10.0 {
                1.0
            } else {
                0.0
            }
        };
        for x in [0.0, 5.0, 10.0] {
            for y in [0.0, 5.0, 10.0] {
                for z in [0.0, 5.0, 10.0] {
                    let n = [out(x), out(y), out(z)];
                    if n.iter().filter(|&&c| c != 0.0).count() < 2 {
                        continue;
                    }
                    for w in [[1.0, 1.0, 1.0], [1.0, 0.5, 0.25], [0.25, 1.0, 0.5]] {
                        let o = [
                            x + 10.0 * n[0] * w[0],
                            y + 10.0 * n[1] * w[1],
                            z + 10.0 * n[2] * w[2],
                        ];
                        rays.push((o, [x - o[0], y - o[1], z - o[2]], false));
                    }
                }
            }
        }
        let mut misses = Vec::new();
        for (o, d, on_tube) in rays {
            let b = if on_tube { &mut tube } else { &mut block };
            let within = 2.0 * brep_zone_tol_3d(&k, b, SmallTopoType::NormalSize);
            let ray = Ray::new(Point3::new(o[0], o[1], o[2]), Vec3::new(d[0], d[1], d[2])).unwrap();
            let hits = face_hits(&k, b, ray).unwrap();
            let first = BrepQuery::of_brep(b).first_face_hit(&k, b, ray).unwrap();
            let Some(first) = first else {
                misses.push(format!("{o:?} {d:?}: no first hit, {hits:?}"));
                continue;
            };
            let surface = face::p2::surface(b, first.face).unwrap().unwrap();
            let same = hits.first().is_some_and(|h| {
                h.face == first.face && (h.distance - first.distance).abs() <= within
            });
            if !same || surface.evaluate_point(&k, first.uv).unwrap() != first.point {
                misses.push(format!("{o:?} {d:?}: {first:?}, {hits:?}"));
            }
        }
        assert!(
            misses.is_empty(),
            "{} misses:\n{}",
            misses.len(),
            misses.join("\n")
        );
    }

    /// Shallow chords of a cylinder's side. On the cylinder of radius r and height 4r about
    /// z, the ray through p = r(cos θ, sin θ, 0) + (0, 0, 2r) on its side along
    /// d = c r̂ + s t̂ + ẑ (r̂ and t̂ the radial and tangent directions at p; c = −e inward,
    /// +e outward), from p − r d. At p + k d its squared distance from the axis is
    /// r² + 2rck + (c² + s²)k², so it crosses the side at k = 0 and at k = −2rc / (c² + s²),
    /// and halfway between them it is r c² / (2(c² + s²)) inside the side (2.5e-4 at r = 500,
    /// up to 2.5e-2 at r = 50000, against T = 2e-5: two transversal crossings, no touch).
    /// A hit is a point of the side within T (the zone tolerance plus the side's) of the ray,
    /// so its k is where that distance is within T of r: between the roots for r + T and
    /// not between those for r − T. Both queries give the side first, at a k in that set's
    /// piece around the first crossing past the origin (k = −r), and `first_face_hit`'s point
    /// is the surface's at its (u, v), within T of the ray. The rays: on r = 500, 5000 and
    /// 50000, e = 1e-5, s = ±0.01, θ = 67.5°, 80° and 85°.
    #[test]
    fn a_shallow_chord_of_a_cylinder_side_meets_it_first_at_its_first_crossing() {
        let mut k = Kernel::default();
        // the roots of a k² + b k = rhs, least first (b is never 0 here)
        let roots = |a: f64, b: f64, rhs: f64| -> Option<(f64, f64)> {
            let disc = b * b + 4.0 * a * rhs;
            if disc < 0.0 {
                return None;
            }
            let q = -0.5 * (b + b.signum() * disc.sqrt());
            let (k1, k2) = (q / a, -rhs / q);
            Some((k1.min(k2), k1.max(k2)))
        };
        let mut cases = Vec::new();
        for r in [500.0, 5000.0, 50000.0] {
            for degrees in [67.5_f64, 80.0, 85.0] {
                for skew in [0.01, -0.01] {
                    cases.push((r, 1e-5, skew, degrees));
                }
            }
        }
        let mut bodies: Vec<(f64, Brep, FaceId, f64)> = Vec::new();
        let mut misses = Vec::new();
        for (r, e, skew, degrees) in cases {
            if !bodies.iter().any(|body| body.0 == r) {
                let mut tube = crate::primitive::api_primitives::create_cylinder(
                    &mut k,
                    Point3::ZERO,
                    r,
                    4.0 * r,
                )
                .unwrap();
                let middle = Point3::new(0.0, 0.0, 2.0 * r);
                let mut face_along = |d: Vec3| {
                    let ray = Ray::new(middle, d).unwrap();
                    BrepQuery::of_brep(&tube)
                        .first_face_hit(&k, &mut tube, ray)
                        .unwrap()
                        .unwrap()
                        .face
                };
                let side = face_along(Vec3::new(1.0, 1.0, 0.0));
                let within = brep_zone_tol_3d(&k, &tube, SmallTopoType::NormalSize)
                    + face::p2::tolerance(&tube, side).unwrap();
                bodies.push((r, tube, side, within));
            }
            let (_, tube, side, within) = bodies.iter_mut().find(|body| body.0 == r).unwrap();
            let (side, within) = (*side, *within);
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let radial = Vec3::new(cos, sin, 0.0);
            let tangent = Vec3::new(-sin, cos, 0.0);
            let p = Point3::new(r * cos, r * sin, 2.0 * r);
            for inward in [true, false] {
                let c = if inward { -e } else { e };
                let d = radial * c + tangent * skew + Vec3::new(0.0, 0.0, 1.0);
                let length = d.length();
                let ray = Ray::new(p - d * r, d).unwrap();
                let at = (r, e, skew, degrees, inward);
                let (a, b) = (c * c + skew * skew, 2.0 * r * c);
                let first = [0.0, -b / a]
                    .into_iter()
                    .filter(|&k1| k1 > -r)
                    .fold(f64::INFINITY, f64::min);
                let (p1, p2) = roots(a, b, det::powi(r + within, 2) - r * r).unwrap();
                let (lo, hi) = match roots(a, b, det::powi(r - within, 2) - r * r) {
                    Some((q1, _)) if first <= q1 => (p1, q1),
                    Some((_, q2)) if first >= q2 => (q2, p2),
                    Some(_) => (first, first),
                    None => (p1, p2),
                };
                let slack = 1e-9 * (1.0 + r);
                let in_band = |distance: f64| {
                    let k1 = distance / length - r;
                    k1 >= lo - slack && k1 <= hi + slack
                };
                let hits = face_hits(&k, tube, ray).unwrap();
                if !hits
                    .first()
                    .is_some_and(|h| h.face == side && in_band(h.distance))
                {
                    misses.push(format!("face_hits {at:?}: {hits:?}, k in [{lo}, {hi}]"));
                }
                let found = BrepQuery::of_brep(tube)
                    .first_face_hit(&k, tube, ray)
                    .unwrap();
                let Some(first_hit) = found else {
                    misses.push(format!("first_face_hit {at:?}: none, k in [{lo}, {hi}]"));
                    continue;
                };
                let surface = face::p2::surface(tube, side).unwrap().unwrap();
                let w = first_hit.point - ray.origin;
                let off_ray = (w - ray.direction * w.dot(ray.direction)).length();
                if first_hit.face != side
                    || !in_band(first_hit.distance)
                    || surface.evaluate_point(&k, first_hit.uv).unwrap() != first_hit.point
                    || off_ray > within
                {
                    misses.push(format!(
                        "first_face_hit {at:?}: {first_hit:?}, k in [{lo}, {hi}]"
                    ));
                }
            }
        }
        assert!(
            misses.is_empty(),
            "{} misses:\n{}",
            misses.len(),
            misses.join("\n")
        );
    }

    /// #21621: a corner of the body's box at no finite distance from the ray's origin is
    /// refused, not answered with no hits: an origin at -1e155 on x, whose squared distance
    /// from the 10 x 10 x 10 box at (-5, -5, 0) overflows, and a locked box with a NaN or an
    /// infinite corner. The same box and ray from x = -20 give the two hits at 15 and 25
    /// before the box is locked and after it is unlocked. A solved point at no finite
    /// distance along the ray is a defect; one behind the origin is at it.
    #[test]
    fn a_reach_or_a_hit_distance_that_is_not_finite_is_refused() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let x = Vec3::new(1.0, 0.0, 0.0);
        let refused = |r: Result<Vec<FaceHit>>| matches!(r, Err(SolidError::InvalidInput { .. }));
        let far_off = Ray::new(Point3::new(-1e155, 0.0, 5.0), x).unwrap();
        assert!(refused(face_hits(&k, &mut b, far_off)));
        let ray = Ray::new(Point3::new(-20.0, 0.0, 5.0), x).unwrap();
        let met_at_15_and_25 = |k: &Kernel, b: &mut Brep| {
            let met: Vec<f64> = face_hits(k, b, ray)
                .unwrap()
                .iter()
                .map(|h| h.distance)
                .collect();
            met.len() == 2 && (met[0] - 15.0).abs() < 1e-9 && (met[1] - 25.0).abs() < 1e-9
        };
        assert!(met_at_15_and_25(&k, &mut b));
        for corner in [f64::NAN, f64::INFINITY] {
            b.set_locked_bounding_box(Some(Extent3d::from_points(
                Point3::ZERO,
                Point3::new(corner, 1.0, 1.0),
            )));
            assert!(refused(face_hits(&k, &mut b, ray)), "{corner}");
        }
        unlock_bounding_box(&mut b);
        assert!(met_at_15_and_25(&k, &mut b));

        for along in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let error = hit_distance(along).unwrap_err();
            assert!(
                matches!(error.query_failure(), Some(QueryFailure::Defect { .. })),
                "{along}: {error:?}"
            );
        }
        assert_eq!(hit_distance(-1e-13), Ok(0.0));
        assert_eq!(hit_distance(3.0), Ok(3.0));
    }

    /// #21621: a face whose box the ray passes clear of is not solved. Along +x at z = 5
    /// past the 10 x 10 x 10 box at (-5, -5, 0): through its middle (y = 0) the ray is clear
    /// of the four faces beside it and meets the two it is not clear of; 0.005 outside the
    /// side y = 5 (y = 5.005, within the margin of ten times the solves' 0.001) it is clear
    /// of the far side and of the bottom and top only, and meets nothing; 0.02 outside it is
    /// clear of all six. With a tolerance of 0.5 on each of its faces (their edges keep
    /// theirs), the ray 0.3 outside that side is clear of the far side, the bottom and the
    /// top only: a planar face's box is grown by its tolerance. Along +x at z = 10 past the
    /// radius-5 cylinder about z from 0 to 20: at y = 3 the ray is clear of both caps and
    /// meets the side, twice; at y = 12, past the side's control net, it is clear of all
    /// three.
    #[test]
    fn a_ray_is_clear_of_the_faces_whose_boxes_it_passes() {
        let mut k = Kernel::default();
        // the faces the ray along +x from (-20, y, z) is not clear of, and the face of each hit
        let near_and_met = |k: &Kernel, b: &mut Brep, y: f64, z: f64| {
            let ray = Ray::new(Point3::new(-20.0, y, z), Vec3::new(1.0, 0.0, 0.0)).unwrap();
            let reach = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize).max(CURVE_TOLERANCE);
            assert!((reach - 0.001).abs() < 1e-15, "{reach}");
            let near: Vec<FaceId> = bp1::faces(b, None)
                .unwrap()
                .into_iter()
                .filter(|&f| !ray_clear_of_face(k, b, f, ray, reach).unwrap())
                .collect();
            let met: Vec<FaceId> = face_hits(k, b, ray)
                .unwrap()
                .iter()
                .map(|h| h.face)
                .collect();
            assert!(met.iter().all(|f| near.contains(f)), "{near:?} {met:?}");
            (near.len(), met.len())
        };
        let mut block = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(-5.0, -5.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        assert_eq!(near_and_met(&k, &mut block, 0.0, 5.0), (2, 2));
        assert_eq!(near_and_met(&k, &mut block, 5.005, 5.0), (3, 0));
        assert_eq!(near_and_met(&k, &mut block, 5.02, 5.0), (0, 0));
        let faces = bp1::faces(&block, None).unwrap();
        for &f in &faces {
            face::p3::set_tolerance(&mut block, f, 0.5, true, false).unwrap();
        }
        let ray = Ray::new(Point3::new(-20.0, 5.3, 5.0), Vec3::new(1.0, 0.0, 0.0)).unwrap();
        let near = faces
            .iter()
            .filter(|&&f| !ray_clear_of_face(&k, &block, f, ray, CURVE_TOLERANCE).unwrap())
            .count();
        assert_eq!(near, 3);
        let mut cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        assert_eq!(near_and_met(&k, &mut cylinder, 3.0, 10.0), (1, 2));
        assert_eq!(near_and_met(&k, &mut cylinder, 12.0, 10.0), (0, 0));
    }

    /// A blend held by its definition is passed clear of by its net's box too: the ball of
    /// radius 2 rolled along x over the planes y = 0 and z = 0 (a quarter cylinder about
    /// y = z = 2, its net within 0..2 of y and z). Along +y, the ray at z = 1 meets it once, at
    /// y = 2 - sqrt(3); 0.005 past its edge z = 2 the ray is near it and meets nothing; at
    /// z = 3 it is clear of it.
    #[test]
    fn a_ray_is_clear_of_a_blend_whose_net_it_passes() {
        let (mut k, blend) = crate::surface::extend::test_support::round_blend(1, true);
        assert!(blend.bound() < 1e-6, "{}", blend.bound());
        let (mut b, face) = blend_face(&mut k, blend);
        // whether the ray at `z` is clear of the face, and where it meets it
        let mut at = |z: f64| {
            let ray = Ray::new(Point3::new(5.0, -20.0, z), Vec3::new(0.0, 1.0, 0.0)).unwrap();
            let reach = brep_zone_tol_3d(&k, &b, SmallTopoType::NormalSize).max(CURVE_TOLERANCE);
            let clear = ray_clear_of_face(&k, &b, face, ray, reach).unwrap();
            (clear, face_hits(&k, &mut b, ray).unwrap())
        };
        let (clear, hits) = at(1.0);
        assert!(!clear);
        let [hit] = hits.as_slice() else {
            panic!("{hits:?}")
        };
        assert!((hit.point.y - (2.0 - 3f64.sqrt())).abs() < 1e-6, "{hit:?}");
        assert_eq!(at(2.005), (false, Vec::new()));
        assert_eq!(at(3.0), (true, Vec::new()));
    }

    /// The skip box of a blend holds its definition, the true surface, and not just its net:
    /// the blend above with its net moved 0.5 along x off the definition (a quarter cylinder
    /// about y = z = 2 from x = 0 to 10) and its bound grown by as much. Down -z at y = 1, the
    /// ray at x = 0.1 passes 0.4 clear of the net's box but meets the definition, 0.1 inside its
    /// edge x = 0: it is not ruled out. At x = -3 it is.
    #[test]
    fn a_ray_near_the_edge_of_a_blend_off_its_net_is_not_ruled_out() {
        use crate::geom::axis2_placement::Axis2Placement;
        let (mut k, mut blend) = crate::surface::extend::test_support::round_blend(1, true);
        let shift = Axis2Placement::new(Point3::new(0.5, 0.0, 0.0), Vec3::X, Vec3::Y);
        blend.net.transform(&shift, None).unwrap();
        blend.def.bound += 0.5;
        let (b, face) = blend_face(&mut k, blend);
        let reach = brep_zone_tol_3d(&k, &b, SmallTopoType::NormalSize).max(CURVE_TOLERANCE);
        // whether the ray at `x` is clear of the face
        let clear_at = |x: f64| {
            let ray = Ray::new(Point3::new(x, 1.0, 20.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
            ray_clear_of_face(&k, &b, face, ray, reach).unwrap()
        };
        assert!(!clear_at(0.1));
        assert!(clear_at(-3.0));
    }

    /// A B-rep of one face on `blend` over its net's whole domain.
    fn blend_face(
        k: &mut Kernel,
        blend: crate::surface::procedural_blend::ProceduralBlend,
    ) -> (Brep, FaceId) {
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        let domain = blend.net().natural_uv_domain();
        let unset = crate::geom::tol::USE_DEFAULT;
        let mut b = crate::topology::brep::p3::new_brep(k, unset, unset).unwrap();
        let face = {
            let mut state = bp2::ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f| arena_identity(CacheObject::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(k, &mut b, Some(blend.into()), &domain, &mut fenv).unwrap()
        };
        (b, face)
    }

    /// A segment along the axis of the radius-5 cylinder about z from 0 to 20 is clear of its
    /// side by 0.001 well inside it (at 3 from the axis) and just outside it (5.002), where the
    /// side's box does not rule it out, but not on the side (5) nor within 0.001 of it
    /// (4.9995); one across it at 3 from the axis, both its ends outside, is not clear, and one
    /// across at 6 is. Where it is clear the ray meets nothing on the side.
    #[test]
    fn a_segment_along_a_cylinders_axis_is_clear_of_its_side_off_the_wall() {
        let mut k = Kernel::default();
        let mut cylinder =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap();
        let side = bp1::faces(&cylinder, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    face::p2::surface(&cylinder, f).unwrap().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let clear = |a: Point3, b: Point3| {
            segment_clear_of_cylinder(&cylinder, side, a, b, CURVE_TOLERANCE).unwrap()
        };
        let along = |r: f64| clear(Point3::new(r, 0.0, -10.0), Point3::new(r, 0.0, 30.0));
        assert_eq!(
            [3.0, 4.9995, 5.0, 5.002].map(along),
            [true, false, false, true]
        );
        let across = |y: f64| clear(Point3::new(-20.0, y, 10.0), Point3::new(20.0, y, 10.0));
        assert_eq!([3.0, 6.0].map(across), [false, true]);
        for r in [3.0, 5.002] {
            let ray = Ray::new(Point3::new(r, 0.0, -10.0), Vec3::new(0.0, 0.0, 1.0)).unwrap();
            let hits = face_hits(&k, &mut cylinder, ray).unwrap();
            assert!(hits.iter().all(|h| h.face != side), "{r}: {hits:?}");
        }
    }

    /// A ray's direction is made unit whatever its finite length: (1e200, 0, 0), whose squared
    /// length overflows, is the unit +x; one shorter than `EFF_ZERO`, such as (1e-200, 0, 0) or
    /// (1e-13, 0, 0), is refused, while (2e-12, 0, 0) is a ray along +x.
    #[test]
    fn a_ray_direction_is_unit_at_any_finite_length_and_refused_below_zero() {
        let unit = |d: Vec3| Ray::new(Point3::ZERO, d).map(|r| r.direction());
        let x = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(unit(Vec3::new(1e200, 0.0, 0.0)), Ok(x));
        assert_eq!(unit(Vec3::new(-1e300, 0.0, 0.0)), Ok(-x));
        let huge = unit(Vec3::new(1e308, 1e308, 0.0)).unwrap();
        let half = core::f64::consts::FRAC_1_SQRT_2;
        assert!(
            (huge - Vec3::new(half, half, 0.0)).length() < 1e-15,
            "{huge:?}"
        );
        assert!((unit(Vec3::new(2e-12, 0.0, 0.0)).unwrap() - x).length() < 1e-15);
        let refused = |d: Vec3| matches!(unit(d), Err(SolidError::InvalidInput { .. }));
        assert!(refused(Vec3::new(1e-200, 0.0, 0.0)));
        assert!(refused(Vec3::new(1e-13, 0.0, 0.0)));
    }

    /// A query keeps the face caches its ray solves build (upstream keeps them on the
    /// surfaces): a face's cache is built once however many points it classifies, and
    /// the classifications equal those of a fresh query per point (#2494).
    #[test]
    fn classifications_build_each_face_cache_once() {
        let mut k = Kernel::default();
        let mut cylinder = || {
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 20.0)
                .unwrap()
        };
        let (mut kept_brep, mut fresh_brep) = (cylinder(), cylinder());
        let points = [
            Point3::new(1.0, 1.0, 5.0),
            Point3::new(-2.0, 1.0, 15.0),
            Point3::new(0.5, -3.0, 10.0),
            Point3::new(10.0, 0.0, 10.0),
            Point3::new(0.0, 0.0, 30.0),
        ];
        let faces = kept_brep.faces().ids().count();

        let query = BrepQuery::of_brep(&kept_brep);
        let mut kept = Vec::new();
        for p in points {
            for boundary in [false, true] {
                let pc = query.point_3d_classify(&k, &mut kept_brep, p, 1e-6, boundary);
                kept.push(format!("{pc:?}"));
            }
        }
        let builds = query.face_caches.builds();
        assert!(builds > 0, "the ray fires reach a face cache");
        assert!(builds <= faces, "{builds} builds for {faces} faces");

        let mut fresh = Vec::new();
        let mut fresh_builds = 0;
        for p in points {
            for boundary in [false, true] {
                let query = BrepQuery::of_brep(&fresh_brep);
                let pc = query.point_3d_classify(&k, &mut fresh_brep, p, 1e-6, boundary);
                fresh.push(format!("{pc:?}"));
                fresh_builds += query.face_caches.builds();
            }
        }
        assert_eq!(kept, fresh);
        assert!(
            fresh_builds > builds,
            "{fresh_builds} fresh vs {builds} kept"
        );
        // what the solves may make on the B-rep: tolerances and UV trim curves
        let made = |b: &Brep| {
            let tolerances: Vec<_> = b
                .edges()
                .iter()
                .map(|(_, e)| e.tolerance.to_bits())
                .chain(b.vertices().iter().map(|(_, v)| v.tolerance.to_bits()))
                .collect();
            (tolerances, trim_count(b))
        };
        assert_eq!(made(&kept_brep), made(&fresh_brep));

        // the same points again: every cache is kept
        for p in points {
            let _ = query.point_3d_classify(&k, &mut kept_brep, p, 1e-6, false);
        }
        assert_eq!(query.face_caches.builds(), builds);

        // another kernel state (a tolerance) builds them again
        k.tolerances.approx_tol_3d *= 2.0;
        let _ = query.point_3d_classify(&k, &mut kept_brep, points[0], 1e-6, false);
        assert!(query.face_caches.builds() > builds);
    }

    #[test]
    fn lazy_brep_edits_the_callers_brep_or_a_copy() {
        let mut b = Brep::new();
        let v = b.add_vertex(Point3::new(1.0, 2.0, 3.0)).unwrap();

        let mut shared = LazyBrep::from(&b);
        shared.get_mut().unwrap().vertex_mut(v).unwrap().tolerance = 0.5;
        assert_eq!(shared.get().vertex(v).unwrap().tolerance, 0.5);
        drop(shared);
        assert_ne!(b.vertex(v).unwrap().tolerance, 0.5);

        let mut own = LazyBrep::from(&mut b);
        own.get_mut().unwrap().vertex_mut(v).unwrap().tolerance = 0.5;
        drop(own);
        assert_eq!(b.vertex(v).unwrap().tolerance, 0.5);
    }

    #[test]
    fn a_standing_copy_keeps_the_locked_box() {
        let k = Kernel::default();
        let mut b = Brep::new();
        b.add_vertex(Point3::new(1.0, 2.0, 3.0)).unwrap();
        lock_bounding_box(&k, &mut b, false).unwrap();
        let locked = b.locked_bounding_box();
        assert!(locked.is_some());
        assert_eq!(
            b.clone_standing_for_self().unwrap().locked_bounding_box(),
            locked
        );
    }

    #[test]
    fn decimation_attribute_copies_reset_sort_indices() {
        let mut a = decimate_vertex_attribute(7, Behavior::Reference);
        if let AttributeValue::DecimateVertex(d) = a.value_mut() {
            d.sort_index = 9;
            d.vertex_class = PolyVertexClass::Corner;
            d.max_face_error = 0.5;
        }
        let c = a.make_copy();
        assert_eq!((c.attribute_id(), c.behavior()), (7, Behavior::Reference));
        let AttributeValue::DecimateVertex(d) = c.value() else {
            panic!("class lost");
        };
        assert_eq!(
            (d.sort_index, d.vertex_class, d.max_face_error),
            (0, PolyVertexClass::Corner, 0.5)
        );
        assert_eq!(d.vertex_distance, -BIG_DOUBLE);

        let e = quadric_edge_attribute(8, Behavior::Copy);
        let AttributeValue::QuadricEdge(d) = e.make_copy().value().clone() else {
            panic!("class lost");
        };
        assert_eq!(d.sort_index, Some(0));
        assert_eq!(e.type_code(), crate::geom::attribute::type_code::ATTRIBUTE);
    }

    #[test]
    fn evaluates_a_plane() {
        let k = Kernel::default();
        let s = unit_plane();
        let uv = Point2::new(0.25, 0.75);
        let p = evaluate_surface_point(&k, Some(&s), uv).unwrap();
        assert_eq!((p.x, p.y, p.z), (0.25, 0.75, 0.0));
        let n = evaluate_surface_normal(&k, Some(&s), uv).unwrap();
        assert_eq!((n.x, n.y, n.z), (0.0, 0.0, 1.0));
        let (q, du, dv) = evaluate_surface_derivatives(&k, Some(&s), uv).unwrap();
        assert_eq!((q.x, q.y, q.z), (p.x, p.y, p.z));
        assert_eq!(
            (du.x, du.y, du.z, dv.x, dv.y, dv.z),
            (1.0, 0.0, 0.0, 0.0, 1.0, 0.0)
        );
    }

    #[test]
    fn notify_named_primitive_box_builds_nonempty_trees_and_classifies_interior() {
        let mut k = Kernel::default();
        let box_brep =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        assert_eq!(box_brep.naming(), NamingScheme::Notify);

        let query = BrepQuery::of_brep(&box_brep);
        let cache = query.cache(&k, &box_brep).unwrap();
        assert!(cache.vertex_tree().is_some());
        assert!(cache.curve_tree().is_some());
        assert!(cache.surface_tree().is_some());

        let inf = box_brep.infinite_region().unwrap();
        let mut classifier = BrepClassifier::of_brep(&box_brep);
        let inside = classifier
            .point_3d_classify(&k, Point3::new(0.5, 0.5, 0.5), 1e-5, false)
            .unwrap();
        assert_eq!(inside.point_class(), PointClassType::Region);
        let Some(EntityRef::Region(r_in)) = inside.object() else {
            panic!("expected region classification, got {inside:?}");
        };
        assert_ne!(r_in, inf);
        assert_eq!(classifier.brep().region(r_in).unwrap().is_void(), 0);

        let outside = classifier
            .point_3d_classify(&k, Point3::new(2.0, 2.0, 2.0), 1e-5, false)
            .unwrap();
        assert_eq!(outside.point_class(), PointClassType::Region);
        assert_eq!(outside.object(), Some(EntityRef::Region(inf)));
    }

    #[test]
    fn proven_brep_identity_range_scan_matches_full_scan_including_boundary_ids() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0)
                .unwrap();
        let base = BrepIdentity::of_naming_with_id(BrepId::from_index(0), &b);

        // Helper implementing the reference full scan over `b.geometry_owner_keys()`.
        let full_scan = |b: &Brep| -> std::collections::BTreeMap<EntityRef, ObjectRef> {
            let mut map = std::collections::BTreeMap::new();
            for (&entity, &proven) in b.geometry_owner_keys() {
                let matches_base = match entity {
                    EntityRef::Edge(e) => b
                        .edges()
                        .get(e)
                        .and_then(|edge| edge.curve.as_ref())
                        .and_then(Curve::owner)
                        .is_some_and(|actual| actual == (base.keys)(CacheObject::Edge(e))),
                    EntityRef::Face(f) => b
                        .faces()
                        .get(f)
                        .and_then(|face| face.surface.as_ref())
                        .and_then(Surface::owner)
                        .is_some_and(|actual| actual == (base.keys)(CacheObject::Face(f))),
                    _ => true,
                };
                if !matches_base {
                    map.insert(entity, proven);
                }
            }
            map
        };

        // Case 1: Only non-Face/Edge variants (including numerous Edgeuse entries) differ
        // -> no overrides are recorded.
        let make_ref = |key: u64| ObjectRef {
            type_code: 0,
            key: crate::geom::attribute::ObjectKey(key),
        };
        let non_face_edge_ref = make_ref(0xDEAD_BEEF);
        b.set_geometry_owner_key(
            EntityRef::Brep(BrepId::from_index(0)),
            Some(non_face_edge_ref),
        );
        b.set_geometry_owner_key(
            EntityRef::Shell(crate::topology::ShellId::from_index(0)),
            Some(non_face_edge_ref),
        );
        b.set_geometry_owner_key(
            EntityRef::Loop(crate::topology::LoopId::from_index(0)),
            Some(non_face_edge_ref),
        );
        b.set_geometry_owner_key(
            EntityRef::Vertex(crate::topology::VertexId::from_index(0)),
            Some(non_face_edge_ref),
        );
        for eu in b.edgeuses().ids().collect::<Vec<_>>() {
            b.set_geometry_owner_key(EntityRef::Edgeuse(eu), Some(non_face_edge_ref));
        }
        assert!(full_scan(&b).is_empty());
        let plain = ProvenBrepIdentity::new(base, &b);
        assert!(plain.proven_keys.is_none());

        // Case 2: Override a real face, a real edge (mutating their geometry owners so they
        // differ from `base.keys`), plus boundary indices (`0` and `u32::MAX`) for Face and Edge.
        let f_live = b.faces().ids().next().unwrap();
        let e_live = b.edges().ids().next().unwrap();
        let f_min = FaceId::from_index(0);
        let e_min = crate::topology::EdgeId::from_index(0);
        let f_max = FaceId::from_index(u32::MAX);
        let e_max = crate::topology::EdgeId::from_index(u32::MAX);
        let custom_f0 = make_ref(0x1001);
        let custom_e0 = make_ref(0x2002);
        let custom_fmin = make_ref(0x1005);
        let custom_emin = make_ref(0x2006);
        let custom_fmax = make_ref(0x3003);
        let custom_emax = make_ref(0x4004);
        b.face_mut(f_live)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(Some(custom_f0));
        b.edge_mut(e_live)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .set_owner(Some(custom_e0), None);
        b.set_geometry_owner_key(EntityRef::Face(f_min), Some(custom_fmin));
        b.set_geometry_owner_key(EntityRef::Edge(e_min), Some(custom_emin));
        b.set_geometry_owner_key(EntityRef::Face(f_live), Some(custom_f0));
        b.set_geometry_owner_key(EntityRef::Edge(e_live), Some(custom_e0));
        b.set_geometry_owner_key(EntityRef::Face(f_max), Some(custom_fmax));
        b.set_geometry_owner_key(EntityRef::Edge(e_max), Some(custom_emax));

        let expected = full_scan(&b);
        assert_eq!(expected.get(&EntityRef::Face(f_live)), Some(&custom_f0));
        assert_eq!(expected.get(&EntityRef::Edge(e_live)), Some(&custom_e0));
        assert_eq!(expected.get(&EntityRef::Face(f_max)), Some(&custom_fmax));
        assert_eq!(expected.get(&EntityRef::Edge(e_max)), Some(&custom_emax));

        let proven = ProvenBrepIdentity::new(base, &b);
        let id = proven.identity();
        for f in b.faces().ids().chain([f_min, f_max]) {
            let want = expected
                .get(&EntityRef::Face(f))
                .copied()
                .unwrap_or_else(|| (base.keys)(CacheObject::Face(f)));
            assert_eq!((id.keys)(CacheObject::Face(f)), want);
            assert_eq!(
                (id.keys)(CacheObject::Surface(f)),
                expected
                    .get(&EntityRef::Face(f))
                    .copied()
                    .unwrap_or_else(|| (base.keys)(CacheObject::Surface(f)))
            );
        }
        for e in b.edges().ids().chain([e_min, e_max]) {
            let want = expected
                .get(&EntityRef::Edge(e))
                .copied()
                .unwrap_or_else(|| (base.keys)(CacheObject::Edge(e)));
            assert_eq!((id.keys)(CacheObject::Edge(e)), want);
            assert_eq!(
                (id.keys)(CacheObject::Curve(e)),
                expected
                    .get(&EntityRef::Edge(e))
                    .copied()
                    .unwrap_or_else(|| (base.keys)(CacheObject::Curve(e)))
            );
        }
    }
}
