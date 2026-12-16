//! Topology intersector, part 1: the intersector object and its mate maps, the table
//! of pre-existing surface/surface intersections, the shell-vertex and wire/lamina
//! edge intersections, resolving and imprinting the proto topology, the
//! classification fix-ups and the six internal-use intersection methods.
//!
//! Upstream: `source/SMLib/src/SmTopologyIntersector.cpp`,
//! `source/SMLib/inc/SmTopologyIntersector.h`.
//!
//! | Rust                                                   | Upstream                                             |
//! |--------------------------------------------------------|------------------------------------------------------|
//! | [`IntersectionResults`]                                | `SmIntersectionResults`, `SmIntersectionResults()`   |
//! | [`IntersectionTable`]                                  | `SmIntersectionTable`, `SmIntersectionTable()`       |
//! | [`IntersectionTable::destroy`]                         | `~SmIntersectionTable`                               |
//! | [`TopologyIntersector`]                                | `SmTopologyIntersector`                              |
//! | [`TopologyIntersector::destroy`]                       | `~SmTopologyIntersector`                             |
//! | [`TopologyIntersector::clear_existing_ssi`]            | `ClearExistingSSI`                                   |
//! | [`TopologyIntersector::check_if_have_existing_ssi`]    | `CheckIfHaveExistingSSI`                             |
//! | [`TopologyIntersector::context`]                       | `GetContext`                                         |
//! | [`TopologyIntersector::other_mate`]                    | `GetOtherMate`                                       |
//! | [`TopologyIntersector::this_mate`]                     | `GetThisMate`                                        |
//! | [`TopologyIntersector::is_mated_pair`]                 | `IsMatedPair`                                        |
//! | [`TopologyIntersector::brep_mate`]                     | `GetBrepMate`                                        |
//! | [`TopologyIntersector::mapped_brep_objects`]           | `GetMappedBrepObjects`                               |
//! | [`TopologyIntersector::common_edges`]                  | `GetCommonEdges`                                     |
//! | [`TopologyIntersector::common_vertices`]               | `GetCommonVertices`                                  |
//! | `can_imprint` (private)                                | `sm_CanImprint`                                      |
//! | [`find_first_lowest_dimension_sol`]                    | `sm_FindFirstLowestDimensionSol`                     |
//! | [`intersect_shell_vertices`]                           | `sm_IntersectShellVertices`                          |
//! | [`intersect_wire_lamina_edges`]                        | `sm_IntersectWireLaminaEdges`                        |
//! | [`TopologyIntersector::resolve_intersections`]         | `ResolveIntersections`                               |
//! | [`TopologyIntersector::imprint_intersections`]         | `ImprintIntersections`                               |
//! | [`TopologyIntersector::imprint_intersections_reporting_edits`] | `ImprintIntersections`                     |
//! | [`set_edge_class`]                                     | `sm_SetEdgeClass`                                    |
//! | [`TopologyIntersector::relate`]                        | `Relate`                                             |
//! | [`TopologyIntersector::fixup_end_point_class_mates`]   | `FixupEndPointClassMates`                            |
//! | [`TopologyIntersector::fixup_mid_point_class_mates`]   | `FixupMidPointClassMates`                            |
//! | [`TopologyIntersector::clear_relationships`] | mate maps `RemoveAll` (inline call sites) |
//! | [`TopologyIntersector::set_subset`]                    | `SetSubset`                                          |
//! | [`check_interior_edge`]                                | `sm_CheckInteriorEdge`                               |
//! | [`test_and_split_two_edges`]                           | `sm_TestAndSplitTwoEdges`                            |
//! | [`test_and_imprint_face`]                              | `sm_TestAndImprintFace`                              |
//! | [`Reason`]                                             | `sReasonType`                                        |
//! | [`TopologyIntersector::vertex_face_intersect`]         | `VertexFaceIntersect`                                |
//! | [`TopologyIntersector::edge_face_intersect`]           | `EdgeFaceIntersect`                                  |
//! | [`TopologyIntersector::face_face_intersect`]           | `FaceFaceIntersect`                                  |
//! | [`TopologyIntersector::face_face_coincidence`]         | `FaceFaceCoincidence`                                |
//! | [`TopologyIntersector::primary_brep`], [`TopologyIntersector::other_brep`] | `GetPrimaryBrep`, `GetOtherBrep` |
//! | [`TopologyIntersector::this_approx_tol_3d`]            | `GetThisApproxTol3d`                                 |
//! | [`TopologyIntersector::set_primary_brep`], [`TopologyIntersector::set_other_brep`] | `SetPrimaryBrep`, `SetOtherBrep` |
//! | [`TopologyIntersector::set_this_approx_tol_3d`]        | `SetThisApproxTol3d`                                 |
//! | [`TopologyIntersector::new`], [`TopologyIntersector::with_context`] | the two constructors (CO-PORTED from `boolean.topology_intersector_p2`) |
//! | [`TopologyIntersector::subset`]                        | `GetSubset`                                          |
//! | [`TopologyIntersector::this_ang_tol_rad`], [`TopologyIntersector::set_this_ang_tol_rad`] | `GetThisAngTolRad`, `SetThisAngTolRad` |
//! | [`IntersectorBrep`]                                    | what the intersector reads from and writes to its two `SmBrep`s |
//! | [`MateMap`], [`Relations`]                             | `m_pBToO`, `m_pOToB` (face/edge/vertex subset over [`Brep`] ids; shared by `boolean.merge_p1/p4/p5`) |
//! | [`MateMap::other`], [`MateMap::primary`]               | `GetOtherMate`, `GetBrepMate` over [`Brep`] ids       |
//! | `MateMap::forget` (crate)                              | none (solidcore-native: `coincident_edges` moves a pair) |
//! | [`Relations::relate_vertices`]                         | `Relate` of two vertices over [`Brep`] ids            |
//! | [`FaceCacheTarget`], `solve_with_face_caches` (crate) | `smsurf_GetSurfaceCache` of a face's surface inside the solves |
//!
//! Deviations:
//! - **Passed-on statuses (WR-658).** The statuses SMLib drops are returned, as the
//!   fork returns them, except a tolerance update refused as too small, which is a
//!   no-op (`tolerance_updated`).
//! - **Not upstream (WR-306, #1058).** `ImprintIntersections` fits each final vertex of a
//!   proto vertex that absorbed a degenerate proto edge to its edges
//!   (`IntersectorBrep::vertex_update_edge_intervals`) and raises the pair's tolerances to
//!   cover each other (the SMLib fork's fix).
//! - **Intersection trims (issue #489).** `FaceFaceIntersect` supplies a copy of
//!   each classification's current UV curve to `MakeEdgeInFace`. Upstream passes
//!   null here and projects the 3D curve again. The copy keeps the intersection's
//!   parameterisation and remains independent of the classification's cleanup.
//! - **Object handles.** Every `SmObject*` (vertices, edges, faces, curves, surfaces,
//!   the two B-reps and the intersector itself) is a caller-chosen handle `O`
//!   ([`ClassObject`] + [`SolutionObject`] + `Ord`), as in
//!   [`proto_topology`](crate::topology::proto_topology). The B-reps are read and
//!   edited through [`IntersectorBrep`], which the owner of the B-reps implements
//!   (its methods name the ported function each one stands for); geometry is reached
//!   through [`ClassGeometry`].
//! - **Face surface caches.** The topology solves and surface solves of the
//!   intersector read the owner's B-reps shared ([`IntersectorBrep::topology_objects`]).
//!   When a solve asks for the cache of a face-owned surface (`smsurf_GetSurfaceCache`,
//!   which builds the face's trimmed cache and may create its UV trim curves), it stops
//!   with a preparation request; the cache is built on the owner's B-rep
//!   ([`IntersectorBrep::face_cache_target`]) and the solve runs again from its start.
//!   A solve has no other effect, so the last attempt is the solve upstream runs with
//!   the caches made where it asks for them. Not upstream (#26689): a face-cache
//!   request from the local solve of one object pair does not end the attempt; the
//!   traversal goes on to the other pairs and records their requests too
//!   ([`TopologyObjects::defers_preparation`]), and the caches of all of them are built
//!   before the next attempt (a UV trim request still ends it). One attempt per
//!   request made 2n + 1 attempts for n faces that need a state and a tree: in a union
//!   of two 83-face coils the loop closures' 8 coincidence tests took 799 attempts
//!   together, and their 8 edge imprints 799 more. The caches are not built up front:
//!   the solve's fast-drop face test decides which faces need a tree, and the solve
//!   reads the B-reps shared. On a standing face a tree request reads a mapped copy of
//!   the surface's kept tree; without one, the solve's build becomes the kept tree
//!   (T-5008), so later solves read it instead of building it again (#24801).
//! - **Pointer maps.** `m_pBToO` / `m_pOToB` (`SmMapPtrToPtr`, an
//!   `std::unordered_map` keyed by address) are `BTreeMap`s over the handles.
//!   `GetMappedBrepObjects` lists the map's values in upstream's *hash order*
//!   (plan hazard `ptr-hash`); the port lists them in the key order of the handles
//!   `m_pSubset` is a `BTreeSet`.
//! - **Context.** `m_crContext` is the [`Kernel`] passed to each method; `GetContext`
//!   has no counterpart. `m_bEditingEnabled` of a B-rep and the context's
//!   `GetDoingBooleanRef` are set through [`IntersectorBrep::set_editing_enabled`] and
//!   [`Kernel::context`] and restored afterwards (`SmTemporaryChangeValue`).
//! - **Out-params** become return values ([`ExistingSsi`], [`SplitTwoEdges`],
//!   [`ImprintFace`], [`VertexFaceIntersect`], [`EdgeFaceIntersect`],
//!   [`FaceFaceIntersect`], [`FaceFaceCoincidence`], the mate lists). The `NotUsed`
//!   parameters (`bMakingManifoldSolid`, `bIgnoreProblems` of `FaceFaceIntersect`,
//!   `bDoRegionNesting` of `FaceFaceCoincidence`, `cpClassificationCurve`) are kept.
//! - **Deleted curves.** Functions that delete curves upstream (`~SmIntersectionTable`,
//!   `ClearExistingSSI`, the resolution and imprint of proto topology) return the
//!   handles deleted, as `proto_topology` does.
//! - **The proto topology manager** (`m_pProtoTopoMgr`) is created by
//!   `IntersectInsertRelate` (unit `boolean.topology_intersector_p2`); until that is
//!   ported it is set with [`TopologyIntersector::set_proto_topology_manager`].
//! - **B-rep edits** go through the adapter: `SmBrep::DeleteFace` is
//!   [`IntersectorBrep::brep_delete_face`] (the owner of the B-reps calls
//!   `topology::brep::p3::delete_face`), so `face_face_coincidence` takes `&mut Kernel`.
//! - **`SmBrep::GlueEdgesGeneral`** (`topology.brep_p7`) goes through
//!   [`IntersectorBrep::brep_glue_edges_general`], which the B-rep owner implements with
//!   `topology::brep::p7::glue_edges_general` (so `face_face_intersect` takes the
//!   kernel mutably).
//! - **`SmBrep::GlueVertices`** (`topology.brep_p5`) goes through
//!   its supertrait `BrepGlue` (`topology::proto_topology::p3`), which the B-rep owner
//!   implements with `topology::brep::p5` (so `vertex_face_intersect` and the
//!   interval-end imprint take the kernel mutably).
//! - **`SmFace::GetBrep` / `GetVertices` / `GetEdges`** (`topology.face_p4`, with their
//!   default arguments) go through [`IntersectorBrep::face_brep`],
//!   [`IntersectorBrep::face_vertices`] and [`IntersectorBrep::face_edges`], which the B-rep
//!   owner implements with `topology::face::p4`.
//! - **`SmFace::FaceIntersect`** (`topology.face_p3`) goes through
//!   [`IntersectorBrep::face_intersect`] (`face_intersect_breps`, faces of one or both
//!   operands), with the UV curve and point outputs part 2's
//!   `face_face_intersect_curves` asks for ([`FaceIntersectWants`]).
//! - **Callees not ported yet** are private stubs returning [`SolidError::Unported`],
//!   each tagged `UNPORTED(<unit>)`: `SmBrep::MakeVertexLoop` / `MakeVertexSplitEdge`
//!   (`topology.brep_p9`),
//!   `SmFace::Point3DClassify` (`query.face_p1`; `SmFace::CalculateBoundingBox` goes
//!   through [`IntersectorBrep::face_calculate_bounding_box`] since the `query.face_p1`
//!   port). The
//!   code after a stub is ported in full. `SmSurface::GlobalCurveIntersect` /
//!   `CoincidenceCheck` (`surface.surface_p8`), `SmCurveClassification::Homogenize`
//!   (`intersect.curve_class_p6`), `InsertTopologyIntersections`
//!   (`intersect.curve_class_p5`), the `SmCurveClassification` constructor
//!   (`intersect.curve_class_p4`; it defers on `ReSet`, `intersect.curve_class_p2`) and `SmFace::CalculateUVDomainFromUVTrimCurves`
//!   (`topology.face_p1`, through [`IntersectorBrep`]; its `CreateUVTrimCurves` is
//!   `topology.face_p3`'s), `SmFace::FaceIntersect` and `SmFace::SetTolerance`
//!   (`topology.face_p3`, through [`IntersectorBrep`]) are the ported calls.
//! - **`SmBrep::MakeEdgeInFace`** (`topology.brep_p5`) runs its checks on the handles
//!   and its `SmFace::FindVertexSector` (`topology.face_p4`) and
//!   `SmBrep::MakeEdgeInFaceWithVU` (`topology.brep_p9`) on the arena the face's handle
//!   names, through the owner's `MergeIntervalBrep::merge_context_with_curve_identity`; the curves are
//!   copied out of the owner's stores (the edge takes the copy, as upstream it takes
//!   the pointer).
//! - **Undefined behaviour upstream** (a null object dereferenced, a solution without
//!   objects, the maps of an intersector made with the context-only constructor) is
//!   [`SolidError::InvalidInput`].
//! - **Statuses upstream ignores** (`WARN`, `SE_MSG`, the imprint loop's "record the
//!   first problem", the unchecked statuses of the B-rep edits, bounding boxes,
//!   surface queries and classifications) are ignored here too through
//!   `ignore_soft`, except [`SolidError::Unported`] and [`SolidError::InvalidInput`],
//!   which always propagate; the ignored call's outputs then stay at their initial
//!   values (an empty solution list, an initial extent, a null edge or vertex).
//! - **Bound.** `FaceFaceIntersect` extends its working face lists with every face
//!   split off; past [`MAX_FACE_LIST`] faces it fails with `SM_ERR` (upstream is
//!   unbounded).
//! - `sm_IntersectWireLaminaEdges` takes the intersector's approximation tolerance
//!   (`m_pTI->GetThisApproxTol3d()` in `FindOrCreateProtoEdge`) as a parameter.
//! - The `SM_DEBUG_CODE` / `CBI_CACHE` / `SM_VALIDATE_TOPOLOGY` blocks are compiled out
//!   upstream and not ported; `SM_ASSERT` / `SM_ASSERT_TOL` only report.
//! - **Merge-stage mates.** The merge stages (`boolean.merge_p1`, `_p5`) work on
//!   concrete [`Brep`] arenas, not handles `O`, and share their edge and vertex mates
//!   as [`Relations`] (co-ported by `boolean.merge_p1`, PR #163). Its
//!   [`Relations::relate_vertices`] is `Relate`'s vertex branch on those ids;
//!   [`MateMap::record`] stores an already-established pair after the same conflict
//!   checks.
//! - **Mates of `GlueCoincidentBrepVertices`.** `imprint_body` hands
//!   `glue_coincident_brep_vertices` a read-only snapshot of `m_pBToO`; upstream calls
//!   `m_pTI->RemoveRelationship` there (`SmProtoTopology.cpp` 6028/6030/6119/6121) and
//!   then `GetOtherMate` again, so wiring `RemoveRelationship` needs a mutable mate
//!   interface.
//! - **Recursion.** None.

use core::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// Most faces the working lists of [`TopologyIntersector::face_face_intersect`] may
/// hold (the inputs plus the faces split off); a bound of the port.
pub const MAX_FACE_LIST: usize = 1 << 16;

use crate::curve::curve::p2::{Curve, CurveKind};
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::error::boolean::{
    BooleanFailure, BooleanStage, ClassificationStep, PlacedEntity, RelateSide,
};
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::ShapeMember;
use crate::geom::solution_array::{ObjectKind, SolutionArray, SolutionObject, SolutionType};
use crate::geom::tol::{xsect_tol_3d_from_zones, zone_tol3d};
use crate::intersect::curve_class::p1::{src_zone_tol_3d_of, CurveClassification};
use crate::intersect::curve_class::ClassificationInit;
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, ClassObjectKind, PointClassType, PointClassification,
};
use crate::intersect::topology_solver::p1::{CurveRef, TopologyObjects, TopologySolver};
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::Kernel;
use crate::math::{max2, min2, Point2, Point3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::gamma;
use crate::query::face::p2::{kept_face_tree, BrepCacheFace};
use crate::surface::surface::certified_line::LinePasses;
use crate::surface::surface::p1::SurfaceSolveContext;
use crate::surface::surface::p2::surface_cache;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::p5::{DropPoint, DropPointOptions};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::face_context::{
    face_build_tolerances, prepare_face_surface_cache_state, prepare_face_trim_cache, FaceQueries,
    PreparedFaceQueries, PreparedTrimCache,
};
use crate::surface::surface_cache::{SurfaceCache, SurfaceCacheState};
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::topology::brep::p2::is_closed_manifold;
use crate::topology::proto_topology::p2::exactly_placed;
use crate::topology::proto_topology::{ProtoBrep, ProtoTopologyManager, VertexDefId};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};
use crate::EntityRef;

const OP: &str = "boolean::topology_intersector::p1";

/// Not upstream (WR-658, #16956): the result of a tolerance update whose status SMLib
/// drops, with the refusal of a gap and tolerance both below `SM_EFF_ZERO`
/// ([`GeomFailure::ToleranceTooSmall`](crate::error::geom::GeomFailure::ToleranceTooSmall))
/// read as done. `UpdateObjectTolerance` refuses them before touching the object
/// ("If both input gap and tol are zero, there's nothing to do"), and the raise it was
/// asked for (only if larger, to less than `SM_EFF_ZERO`) changes no tolerance by a
/// distance the kernel tells apart from zero, so the vertex, edge or face is as a
/// successful update leaves it. With `check_gaps` the update would also raise the
/// tolerances of the object's neighbours to its measured gaps; that is skipped, as
/// upstream skips it. Every other error is returned, as the fork returns it, and so is
/// this one for a non-finite `gap` (`max2` reads a NaN gap as the tolerance `0`).
fn tolerance_updated(gap: f64, r: Result<()>) -> Result<()> {
    match r {
        Err(e)
            if gap.is_finite()
                && matches!(
                    e.geom_failure(),
                    Some(crate::error::geom::GeomFailure::ToleranceTooSmall { .. })
                ) =>
        {
            Ok(())
        }
        r => r,
    }
}
const OP_CHECK_SSI: &str = "boolean::topology_intersector::p1::check_if_have_existing_ssi";
const OP_RELATE: &str = "boolean::topology_intersector::p1::relate";
const OP_LOWEST: &str = "boolean::topology_intersector::p1::find_first_lowest_dimension_sol";
const OP_SET_EDGE_CLASS: &str = "boolean::topology_intersector::p1::set_edge_class";
const OP_INTERIOR: &str = "boolean::topology_intersector::p1::check_interior_edge";
const OP_SPLIT_TWO: &str = "boolean::topology_intersector::p1::test_and_split_two_edges";
const OP_IMPRINT_FACE: &str = "boolean::topology_intersector::p1::test_and_imprint_face";
const OP_FFC: &str = "boolean::topology_intersector::p1::face_face_coincidence";
const OP_FACE_FACE: &str = "boolean::topology_intersector::p1::face_face_intersect";
const OP_CERTIFIED_GAPS: &str = "boolean::topology_intersector::p1::certified_vertex_gaps";
const OP_ABSORBED_PAIR: &str = "boolean::topology_intersector::p1::absorbed_pair_growths";

/// How many times `imprint_body` imprints the vertex definitions added while vertex
/// definitions were being imprinted (each pass imprints those the previous one added).
/// A split adds at most one definition, at a point where an edge was already split, so
/// a pass adds definitions only where the previous one split an edge.
const LATE_VERTEX_PASSES: usize = 64;

/// A dereference of a null pointer or a deleted object upstream (undefined
/// behaviour).
pub(super) const fn dangling(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// A status upstream ignores, except the errors that cannot be ignored here: unported
/// callees and undefined behaviour upstream.
pub(super) fn ignore_soft<T>(r: Result<T>) -> Result<Option<T>> {
    Ok(split_soft(r)?.ok())
}

/// [`ignore_soft`] that keeps the status it would ignore: the errors that cannot be
/// ignored propagate, any other comes back as the inner `Err`, for a caller that names a
/// cause of its own and chains it.
pub(super) fn split_soft<T>(r: Result<T>) -> Result<core::result::Result<T, SolidError>> {
    match r {
        Ok(v) => Ok(Ok(v)),
        // (not upstream, #23570) a merge the kernel's check would refuse is never soft
        Err(e) if e.is_edge_merge_overreach() => Err(e),
        // (not upstream, #30139) a drop that gave up: merging on without its curve would
        // build a different result
        Err(e) if e.is_drop_work_limit() => Err(e),
        Err(
            e @ (SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }),
        ) => Err(e),
        Err(e) => Ok(Err(e)),
    }
}

/// `SmTArray::FindElement`.
pub(super) fn contains<O: PartialEq>(list: &[O], item: &O) -> bool {
    list.iter().any(|x| x == item)
}

/// `SmTArray::AddUnique`.
pub(super) fn add_unique<O: PartialEq>(list: &mut Vec<O>, item: O) -> bool {
    if contains(list, &item) {
        false
    } else {
        list.push(item);
        true
    }
}

/// `SmTArray::FindCommonElements(crOther, rResult)`: the elements of `other` that
/// are in `this`, in `other`'s order.
pub(super) fn find_common_elements<O: Copy + PartialEq>(this: &[O], other: &[O]) -> Vec<O> {
    other
        .iter()
        .filter(|x| contains(this, x))
        .copied()
        .collect()
}

/// Not upstream (#29959): whether `v` lies on a singular pole of any face incident to it.
fn vertex_is_on_pole<O: Copy>(
    k: &Kernel,
    brep: &impl IntersectorBrep<O>,
    v: O,
    point: Point3,
) -> Result<bool> {
    let Some((b, EntityRef::Vertex(vid))) = brep.topology_entity(v) else {
        return Ok(false);
    };
    Ok(!vertex::poles_at(k, b, vid, point)?.is_empty())
}

/// Not upstream (#29959): target point when gluing `v_keep` and `v_drop`. Takes the
/// midpoint unless exactly one vertex lies on a surface pole, in which case the pole
/// position is preserved so gluing does not pull a pole vertex off its pole along a seam.
fn glued_vertex_point<O: Copy>(
    k: &Kernel,
    brep: &impl IntersectorBrep<O>,
    v_keep: O,
    v_drop: O,
) -> Result<Point3> {
    let p_keep = brep.vertex_point(v_keep)?;
    let p_drop = brep.vertex_point(v_drop)?;
    let keep_pole = vertex_is_on_pole(k, brep, v_keep, p_keep)?;
    let drop_pole = vertex_is_on_pole(k, brep, v_drop, p_drop)?;
    Ok(match (keep_pole, drop_pole) {
        (true, false) => p_keep,
        (false, true) => p_drop,
        _ => 0.5 * (p_keep + p_drop),
    })
}

// ---- what the intersector needs from its B-reps -------------------------------------------

/// What the intersector reads from and writes to its two B-reps (the `SmBrep`,
/// `SmVertex`, `SmEdge` and `SmFace` members it calls), implemented by the owner of
/// the B-reps on top of [`ProtoBrep`] (whose [`ProtoTopology`](crate::topology::proto_topology::p1::proto::ProtoTopology) walks, `vertex_point`,
/// `edge_start_vertex` and `edge_other_vertex`, serve here too). Each method names the
/// upstream function and
/// the ported function that implements it. A method returns `Ok(None)` /
/// `Err(InvalidInput)` where upstream would dereference null.
pub trait IntersectorBrep<O>:
    ProtoBrep<O>
    + crate::topology::proto_topology::p3::BrepGlue<O>
    + crate::intersect::curve_class::p5::ClassGeometryMut<O>
    + crate::intersect::curve_class::p6::MergeIntervalBrep<O>
{
    /// `SmFace::Point3DClassify(rPnt, sSrcZoneTol3d, bDoBoundaryIntersections,
    /// rPointClass, pOptGuessUV)` with the remaining arguments at their defaults
    /// (`bTgtLoopsOnly = FALSE`, `pOptTgtLoops = NULL`, `bUVSpaceOkay = TRUE`; unit
    /// `query.face_p1`: `query::face::p1::point_3d_classify` on the B-rep behind the
    /// handle). Mutable: the classification may build missing UV trim curves.
    ///
    /// # Errors
    ///
    /// Those of `point_3d_classify`; [`SolidError::InvalidInput`] for a handle that is
    /// not a face of a known B-rep.
    #[allow(clippy::too_many_arguments)]
    fn face_point_3d_classify(
        &mut self,
        k: &Kernel,
        face: O,
        point: Point3,
        src_zone_tol_3d: f64,
        do_boundary_intersections: bool,
        pc: &mut PointClassification<O>,
        opt_guess_uv: Option<Point2>,
    ) -> Result<()>;
    /// `SmBrep::MakeVertexLoop` with its default opposite orientation, using the
    /// caller's mutable arenas and notification state (`topology::brep::p9`).
    fn make_vertex_loop(&mut self, brep: O, face: O, point: Point3) -> Result<(O, O)>;
    /// `SmBrep::MakeVertexSplitEdge` through `topology::brep::p9`. Ordinary
    /// refusals return their native status; these callers discard failure outputs.
    fn make_vertex_split_edge(
        &mut self,
        k: &mut Kernel,
        brep: O,
        edge: O,
        parameter: f64,
    ) -> Result<(O, O, O)>;

    /// `SmVertex::GetBrep` (`topology::vertex::brep`): the B-rep handle of a vertex.
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn vertex_brep(&self, vertex: O) -> Result<Option<O>>;
    /// The arena of the B-rep `brep` names (what a `SmBrep*` reaches: its tolerance
    /// and edges, for `SmProtoTopologyManager`'s tolerance fallback).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a handle that names no B-rep.
    fn brep_arena(&self, brep: O) -> Result<&Brep>;
    /// `SmEdge::GetBrep` (`topology::edge::brep`): the B-rep handle of an edge
    /// ([`ProtoTopology::edge_brep`](crate::topology::proto_topology::p1::proto::ProtoTopology::edge_brep) gives its key; the intersector edits the B-rep
    /// through its handle).
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn edge_brep_handle(&self, edge: O) -> Result<Option<O>>;
    /// `SmVertex::SetPoint` (`topology::vertex::set_point`).
    ///
    /// # Errors
    ///
    /// Those of the setter.
    fn set_vertex_point(&mut self, k: &Kernel, vertex: O, point: Point3) -> Result<()>;
    /// `SmVertex::SetTolerance` / `SmEdge::SetTolerance` (`topology::vertex::set_tolerance`,
    /// `topology::edge::set_tolerance`) with their `bUpdateOnlyIfLarger` and
    /// `bCascadeToBndries` arguments.
    ///
    /// # Errors
    ///
    /// Those of the setters.
    fn set_topology_tolerance(
        &mut self,
        k: &Kernel,
        topo: O,
        tolerance: f64,
        update_only_if_larger: bool,
        cascade_to_boundaries: bool,
    ) -> Result<()>;
    /// `SmTol::UpdateObjectTolerance(pTopo, dThisGap, dThisTol, bCheckGaps)`
    /// (`geom::tol::update_object_tolerance`).
    ///
    /// `neighbour_tol` is the other entity of the measured gap: a constructed gap grows
    /// the object only to their sum (validity §8), and a gap past it is refused. A gap
    /// with no other entity passes [`f64::INFINITY`].
    ///
    /// # Errors
    ///
    /// Those of `update_object_tolerance`.
    fn update_object_tolerance(
        &mut self,
        k: &Kernel,
        topo: O,
        this_gap: f64,
        this_tol: f64,
        check_gaps: bool,
        neighbour_tol: f64,
    ) -> Result<()>;
    /// `SmVertex::IsShellVertex` (`topology::vertex::is_shell_vertex`).
    ///
    /// # Errors
    ///
    /// Those of the query.
    fn vertex_is_shell_vertex(&self, vertex: O) -> Result<bool>;
    /// `SmEdge::IsWire` (`topology::edge::is_wire`).
    ///
    /// # Errors
    ///
    /// Those of the query.
    fn edge_is_wire(&self, edge: O) -> Result<bool>;
    /// `SmEdge::IsLamina` (`topology::edge::is_lamina`).
    ///
    /// # Errors
    ///
    /// Those of the query.
    fn edge_is_lamina(&self, edge: O) -> Result<bool>;
    /// `SmEdge::GetVertex` (`topology::edge::vertex`): the primary edge use's vertex.
    ///
    /// # Errors
    ///
    /// Those of the query.
    fn edge_vertex(&self, edge: O) -> Result<Option<O>>;
    /// `SmFace::GetBrep` (`topology::face::p4::brep`): the B-rep handle of a face, `None`
    /// for a face without face use or shell.
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn face_brep(&self, face: O) -> Result<Option<O>>;
    /// `SmFace::GetVertices(rVertices)` with its defaults (no attribute filter, every
    /// loop; `topology::face::p4::vertices`).
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn face_vertices(&self, face: O) -> Result<Vec<O>>;
    /// `SmFace::GetEdges(rEdges)` with its defaults (no attribute filter, every loop;
    /// `topology::face::p4::edges`).
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn face_edges(&self, face: O) -> Result<Vec<O>>;
    /// `SmEdge::GetPrimaryEdgeuse()->GetOrientation()`
    /// (`topology::edgeuse::p1::primary_edgeuse`, `orientation`): `None` without a
    /// primary edge use (upstream dereferences null).
    ///
    /// # Errors
    ///
    /// Those of the queries.
    fn edge_primary_edgeuse_orientation(&self, edge: O) -> Result<Option<OrientType>>;
    /// `SmEdge::CalculateBoundingBox(&box)` (`query::edge::calculate_bounding_box`
    /// asked for the normal box, not tight).
    ///
    /// # Errors
    ///
    /// Those of the computation.
    fn edge_bounding_box(&self, k: &Kernel, edge: O) -> Result<Extent3d>;
    /// `SmFace::CalculateUVDomainFromUVTrimCurves(rDomain)` with upstream's default
    /// arguments (`bLimitDomain = TRUE`, no loop gaps;
    /// `topology::face::p1::calculate_uv_domain_from_uv_trim_curves`): the new domain.
    ///
    /// # Errors
    ///
    /// Those of the computation (`CreateUVTrimCurves`, `topology.face_p3`, defers at
    /// `SmFace::GetUpwardLoopuses`, `topology.face_p4`).
    fn face_uv_domain_from_uv_trim_curves(&mut self, k: &Kernel, face: O) -> Result<Extent2d>;
    /// `SmFace::PointClassify(uv, tol, FALSE, TRUE, pc)` with upstream's other
    /// arguments at their defaults (`query::face::p2::point_classify`).
    ///
    /// # Errors
    ///
    /// Those of `point_classify`.
    fn face_point_classify(
        &mut self,
        k: &Kernel,
        face: O,
        uv: Point2,
        pc: &mut PointClassification<O>,
    ) -> Result<()>;
    /// `pFace1->FaceIntersect(ctx, pFace2, tol, angTolDeg, 3DCurves, pOptThisUVCurves,
    /// pOptOtherUVCurves, pOpt3DPoints, &CC1, &CC2, &CC3D, &CCUV1, &CCUV2,
    /// &bAreCoincident)` (`topology::face::p3::face_intersect_breps`) of two faces of
    /// one or two B-reps, with every curve and classification object given a handle;
    /// the first three optional outputs are given as `wants` says (all `NULL` by
    /// default). `opt_coincidence_flag` is `pbOptCoincidenceFlag`, an input ("known
    /// coincident or not") that makes `FaceIntersect` skip its own `CoincidenceCheck`.
    ///
    /// # Errors
    ///
    /// Those of `face_intersect_breps`; [`SolidError::InvalidInput`] for unknown
    /// handles.
    #[allow(clippy::too_many_arguments)] // upstream's FaceIntersect arguments
    fn face_intersect(
        &mut self,
        k: &Kernel,
        face1: O,
        face2: O,
        approx_tol_3d: f64,
        ang_tol_deg: f64,
        wants: FaceIntersectWants,
        opt_coincidence_flag: Option<bool>,
    ) -> Result<FaceIntersection<O>>;
    /// Sets a B-rep's `m_bEditingEnabled` and returns its previous value
    /// (`SmTemporaryChangeValue<SmBoolean>(pBrep->m_bEditingEnabled, ..)`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown B-rep.
    fn set_editing_enabled(&mut self, brep: O, enabled: bool) -> Result<bool>;
    /// Reads the owning B-rep's actual editing flag (`SmBrep::GetEditingEnabled`).
    fn editing_enabled(&self, brep: O) -> Result<bool>;
    /// Reads `SmBrep::GetTolerance` for face sector classification.
    fn brep_tolerance(&self, brep: O) -> Result<f64>;

    /// The adapter the topology solver reads the B-reps' cache trees and geometry
    /// through (`SmTopologySolver::BrepPointSolve` / `BrepCurveSolve`).
    fn topology_objects(&self) -> &dyn TopologyObjects<O>;
    /// The B-rep of `face` lent mutably for the trimmed cache of the face's surface
    /// (`smsurf_GetSurfaceCache` of `pFace->GetSurface()`, which builds the cache
    /// through `GetFace()`), with the inverse handle mappings of that B-rep's entities.
    ///
    /// # Errors
    ///
    /// Those of the implementer for a handle that names no face of a B-rep or a face
    /// without a surface.
    fn face_cache_target(&mut self, face: O) -> Result<FaceCacheTarget<'_, O>>;
    /// The handle of each entity of the B-rep of `face` (the forward mapping of
    /// [`IntersectorBrep::face_cache_target`]), for the classifications of a face
    /// whose surface cache was prepared.
    ///
    /// # Errors
    ///
    /// As [`IntersectorBrep::face_cache_target`].
    fn face_entity_handles(&self, face: O) -> Result<EntityHandles<O>>;
    /// `SmBrep::DeleteFace(pFace)` with upstream's default arguments (`FALSE, TRUE,
    /// NULL, NULL`) on the B-rep `brep`: the owner of a real B-rep implements it with
    /// `topology::brep::p3::delete_face`.
    ///
    /// # Errors
    ///
    /// Those of the edit; an owner with no B-rep behind its handles returns
    /// [`SolidError::Unported`] under a `harness:` label.
    fn brep_delete_face(&mut self, k: &mut Kernel, brep: O, face: O) -> Result<()>;
    /// `SmBrep::DeleteEdge(pEdge)` with its default (`pOptSurfaceToKeep = NULL`) on
    /// the B-rep `brep`: the owner of a real B-rep implements it with
    /// `topology::brep::p4::delete_edge`.
    ///
    /// # Errors
    ///
    /// Those of the edit; [`SolidError::InvalidInput`] for an edge of another B-rep.
    fn brep_delete_edge(&mut self, k: &mut Kernel, brep: O, edge: O) -> Result<()>;
    /// `SmBrep::DeleteVertex(pVertex)` on the B-rep `brep`: the owner of a real B-rep
    /// implements it with `topology::brep::p4::delete_vertex`.
    ///
    /// # Errors
    ///
    /// Those of the edit; [`SolidError::InvalidInput`] for a vertex of another B-rep.
    fn brep_delete_vertex(&mut self, k: &mut Kernel, brep: O, vertex: O) -> Result<()>;
    /// Batch deletion of `faces`, together with any edges of those faces that become wire
    /// edges (except those in `keep_wires`) and any vertices that become shell vertices,
    /// reconciling affected shells once at the end. Returns `Ok(Some((edges, vertices)))`
    /// with the deleted wire edges and shell vertices when handled in batch, or `Ok(None)`
    /// to use the per-entity `brep_delete_*` path.
    ///
    /// # Errors
    ///
    /// Those of the batch edit.
    fn brep_delete_faces_batch(
        &mut self,
        _k: &mut Kernel,
        _faces: &[O],
        _keep_wires: Option<&[O]>,
    ) -> Result<Option<(Vec<O>, Vec<O>)>> {
        Ok(None)
    }
    /// `SmBrep::GlueEdgesGeneral(pSurvivingEdge, eRelativeOrientation, dEdgeGap,
    /// bDoRegionNesting, pEdgeToDelete, pInsideFaceuses)` on B-rep `brep`
    /// (`topology::brep::p7::glue_edges_general`; `pInsideFaceuses` defaults to `NULL`).
    ///
    /// # Errors
    ///
    /// Those of the glue; [`SolidError::InvalidInput`] for an unknown B-rep or edge.
    fn brep_glue_edges_general(
        &mut self,
        k: &mut Kernel,
        brep: O,
        surviving: Option<O>,
        relative_orientation: OrientType,
        edge_gap: f64,
        do_region_nesting: bool,
        to_delete: Option<O>,
        inside_faceuses: Option<&[O]>,
    ) -> Result<()>;
    /// The edges of `brep` in its list order (`SmBrep::GetEdges(rEdges)`, unit
    /// `topology.brep_p1`: `topology::brep::p1::edges` on the B-rep behind the handle).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown B-rep.
    fn brep_edges(&self, brep: O) -> Result<Vec<O>>;
    /// The vertices of `brep` in its list order (`SmBrep::GetVertices(rVertices)`, unit
    /// `topology.brep_p1`: `topology::brep::p1::vertices`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown B-rep.
    fn brep_vertices(&self, brep: O) -> Result<Vec<O>>;
    /// The bounding box of `face` (`SmFace::CalculateBoundingBox(rBox, bTight)`, unit
    /// `query.face_p1`: `query::face::p1::calculate_bounding_box` on the B-rep behind the
    /// handle). The intersector passes `tight = false`, upstream's default. (Named after
    /// the upstream call in full: `face_bounding_box` is #229's `MergeBrep` method.)
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown face, and those of the port.
    fn face_calculate_bounding_box(&self, k: &Kernel, face: O, tight: bool) -> Result<Extent3d>;
    /// `SmBrep::UpdateVertexEdgeIntervals(pVertex)` on the vertex's B-rep
    /// (`topology::brep::p1::update_vertex_edge_intervals`), for the opt-in WR-306 fit in
    /// `ImprintIntersections`.
    ///
    /// # Errors
    ///
    /// Those of the update; [`SolidError::Unported`] (the default) for an adapter without it.
    fn vertex_update_edge_intervals(&mut self, k: &Kernel, vertex: O) -> Result<()> {
        let _ = (k, vertex);
        Err(SolidError::unported(
            "topology::brep::p1::update_vertex_edge_intervals",
            "topology.brep_p1",
        ))
    }
}

// ---- unported callees -----------------------------------------------------------------------

/// `SmBrep::MakeEdgeInFace(pFace, pV1, pV2, pCurve, pOptUVCurve, ivl, eOrient, tol,
/// rpNewEdge, rpNewLoop, rpNewFace)`: the new edge, loop and (when the face was
/// split) face, each null when not made. The face and vertices may be null
/// (`MakeEdgeInFace` checks them itself).
pub(super) fn brep_make_edge_in_face<O: Copy, B: IntersectorBrep<O>>(
    k: &Kernel,
    backend: &mut B,
    brep: O,
    face: Option<O>,
    v1: Option<O>,
    v2: Option<O>,
    curve: O,
    uv_curve: Option<O>,
    interval: Extent1d,
    orientation: OrientType,
    tol: f64,
) -> Result<(Option<O>, Option<O>, Option<O>)> {
    let editing = backend.editing_enabled(brep)?;
    let mut out = None;
    crate::topology::brep::p5::make_edge_with_backend(
        &mut HandleFaceEdge { k, backend, brep },
        editing,
        face,
        v1,
        v2,
        curve,
        uv_curve,
        interval,
        orientation,
        tol,
        &mut out,
    )?;
    out.map(|(edge, new_loop, new_face)| (Some(edge), new_loop, new_face))
        .ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP,
                BooleanStage::Split,
                "making the edge succeeded but recorded no edge, though a successful make \
                 always records the edge it made",
            )
        })
}

/// `MakeEdgeInFace`'s face, vertex and curve handles: its `SmFace::FindVertexSector`
/// and `SmBrep::MakeEdgeInFaceWithVU` run on the arena the face's handle names, through
/// the owner's [`MergeIntervalBrep::merge_context_with_curve_identity`](crate::intersect::curve_class::p6::MergeIntervalBrep::merge_context_with_curve_identity)
/// (`topology::brep::p5`'s calls of `topology::face::p4::find_vertex_sector` and
/// `topology::brep::p9::make_edge_in_face_with_vu`).
struct HandleFaceEdge<'a, O, B> {
    k: &'a Kernel,
    backend: &'a mut B,
    brep: O,
}

impl<O: Copy, B: IntersectorBrep<O>> HandleFaceEdge<'_, O, B> {
    /// The B-rep entity behind topology handle `o`.
    fn entity(&self, o: O) -> Result<EntityRef> {
        ClassGeometry::topology_entity(&*self.backend, o)
            .map(|(_, e)| e)
            .ok_or_else(|| {
                SolidError::invalid_input(OP, "topology handle the owner cannot resolve")
            })
    }
    /// A copy of the curve behind handle `o` (`MakeEdgeInFaceWithVU` consumes it).
    fn curve(&self, o: O) -> Result<Curve> {
        ClassGeometry::curve(&*self.backend, o)
            .cloned()
            .ok_or_else(|| SolidError::invalid_input(OP, "curve handle the owner cannot resolve"))
    }
    /// The vertex use behind handle `o`.
    fn vertexuse(&self, o: O) -> Result<crate::topology::VertexuseId> {
        match self.entity(o)? {
            EntityRef::Vertexuse(vu) => Ok(vu),
            _ => Err(SolidError::invalid_input(OP, "not a vertex use handle")),
        }
    }
}
impl<O: Copy, B: IntersectorBrep<O>> crate::topology::brep::p5::FaceEdgeBackend
    for HandleFaceEdge<'_, O, B>
{
    type Face = O;
    type Vertex = O;
    type Curve = O;
    type UvCurve = O;
    type Vertexuse = O;
    type Output = Option<(O, Option<O>, Option<O>)>;
    fn validate_face(&self, _face: O) -> Result<()> {
        // Upstream only checks the face pointer (`NER(pFace)`), never its surface;
        // a handle is never null, and the caller has already rejected a missing face.
        Ok(())
    }
    fn tolerance(&self) -> Result<f64> {
        self.backend.brep_tolerance(self.brep)
    }
    fn sector(
        &mut self,
        face: O,
        vertex: Option<O>,
        curve: &O,
        uv: Option<&O>,
        start: f64,
        end: f64,
        orientation: OrientType,
        tol: f64,
        all: bool,
    ) -> Result<Option<O>> {
        // NER(cpVertex) before anything is resolved
        let vertex = vertex.ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP,
                BooleanStage::Split,
                "the edge is to be split at no vertex, though the intersector splits an edge \
                 only at the vertex it found or made at the interval's end",
            )
        })?;
        let EntityRef::Vertex(vertex) = self.entity(vertex)? else {
            return Err(SolidError::invalid_input(OP, "not a vertex handle"));
        };
        let curve = self.curve(*curve)?;
        let uv = uv.map(|o| self.curve(*o)).transpose()?;
        let k = self.k;
        let ctx = self
            .backend
            .merge_context_with_curve_identity(face)
            .ok_or_else(|| SolidError::invalid_input(OP, "face handle the owner cannot resolve"))?;
        let EntityRef::Face(f) = ctx.target else {
            return Err(SolidError::invalid_input(OP, "not a face handle"));
        };
        let vu = crate::topology::brep::p5::find_vertex_sector(
            k,
            ctx.brep,
            f,
            Some(vertex),
            &curve,
            uv.as_ref(),
            start,
            end,
            orientation,
            tol,
            all,
        )?;
        Ok(vu.map(|vu| (ctx.handle)(EntityRef::Vertexuse(vu))))
    }
    fn insert(
        &mut self,
        face: O,
        first: O,
        last: O,
        curve: O,
        uv: Option<O>,
        interval: Extent1d,
        orientation: OrientType,
        gap: f64,
        output: &mut Self::Output,
    ) -> Result<()> {
        let first = self.vertexuse(first)?;
        let last = self.vertexuse(last)?;
        let curve = self.curve(curve)?;
        let uv = uv.map(|o| self.curve(o)).transpose()?;
        let k = self.k;
        let mut ctx = self
            .backend
            .merge_context_with_curve_identity(face)
            .ok_or_else(|| SolidError::invalid_input(OP, "face handle the owner cannot resolve"))?;
        let EntityRef::Face(f) = ctx.target else {
            return Err(SolidError::invalid_input(OP, "not a face handle"));
        };
        let made = crate::topology::brep::p9::make_edge_in_face_with_vu_with_curve_identity(
            k,
            ctx.brep,
            crate::topology::brep::p9::EdgeInFaceInput {
                face: Some(f),
                vertices: [Some(first), Some(last)],
                curve: Some(curve),
                uv_trim: uv,
                drop_fail: None,
                interval,
                orientation,
                curve_zone_tol_3d: zone_tol3d(k, gap),
            },
            &mut ctx.notifications,
            ctx.curve_identity,
        )?;
        *output = Some((
            (ctx.handle)(EntityRef::Edge(made.edge)),
            made.loop_.map(|l| (ctx.handle)(EntityRef::Loop(l))),
            made.face.map(|f| (ctx.handle)(EntityRef::Face(f))),
        ));
        Ok(())
    }
}

/// `eStat = pFace->CalculateUVDomainFromUVTrimCurves(sTempDomain)` of a caller that takes
/// the domain only on `SM_SUCCESS`: `None` for another status. That includes
/// `SmExtent2d::Intersect`'s real `SM_ERR_INVALID_INPUT` for a trim box disjoint from the
/// surface domain (`SER` there), which the port reports as `InvalidInput` from
/// `Extent2d::intersect`; every other `InvalidInput` is a null dereference upstream and
/// propagates, as in [`ignore_soft`].
fn face_uv_domain_from_uv_trim_curves<O>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    face: O,
) -> Result<Option<Extent2d>> {
    match brep.face_uv_domain_from_uv_trim_curves(k, face) {
        Err(SolidError::InvalidInput {
            operation: "geom::extent2d::Extent2d::intersect",
            ..
        }) => Ok(None),
        r => ignore_soft(r),
    }
}

/// The curves and classifications `SmFace::FaceIntersect` returns.
#[derive(Debug, Clone)]
pub struct FaceIntersection<O> {
    /// `s3DCurves`.
    pub curves_3d: Vec<O>,
    /// `siiCC`.
    pub cc1: Vec<CurveClassification<O>>,
    /// `sjjCC`.
    pub cc2: Vec<CurveClassification<O>>,
    /// `sCC3DCrvs`, `sCCUVCrvs1`, `sCCUVCrvs2`.
    pub cc_curves: [Vec<O>; 3],
    /// `pOptThisUVCurves`: the UV curves of `curves_3d` on the first face (empty unless
    /// asked for in [`FaceIntersectWants`]).
    pub this_uv_curves: Vec<O>,
    /// `pOptOtherUVCurves`: their UV curves on the second face (when asked).
    pub other_uv_curves: Vec<O>,
    /// `pOpt3DPoints`: the single-point intersections (when asked).
    pub points_3d: Vec<Point3>,
}

/// Which of the first three optional outputs of `SmFace::FaceIntersect` are given
/// (`pOptThisUVCurves`, `pOptOtherUVCurves`, `pOpt3DPoints`; `NULL` by default).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FaceIntersectWants {
    /// `pOptThisUVCurves`.
    pub this_uv_curves: bool,
    /// `pOptOtherUVCurves`.
    pub other_uv_curves: bool,
    /// `pOpt3DPoints`.
    pub points_3d: bool,
}

/// Which of the curve-classification out-pointers of `SmFace::FaceIntersect` are given
/// (non-`NULL`); each is `NULL` by default. The arrays given are returned in
/// [`FaceIntersection`].
#[allow(clippy::struct_excessive_bools)] // upstream's optional out-pointers
pub(super) struct FaceIntersectOutputs {
    /// `pOptThisCrvClasses`.
    pub(super) this_crv_classes: bool,
    /// `pOptOtherCrvClasses`.
    pub(super) other_crv_classes: bool,
    /// `pOptCC3DCrvs`.
    pub(super) cc_3d_crvs: bool,
    /// `pOptThisCCUVCrvs`.
    pub(super) this_cc_uv_crvs: bool,
    /// `pOptOtherCCUVCrvs`.
    pub(super) other_cc_uv_crvs: bool,
}

/// `SmFace::FaceIntersect(crContext, pFace2, tol, angTolDeg, r3DCurves,
/// pOptThisUVCurves, pOptOtherUVCurves, pOpt3DPoints, pOptThisCrvClasses,
/// pOptOtherCrvClasses, pOptCC3DCrvs, pOptThisCCUVCrvs, pOptOtherCCUVCrvs,
/// pbOptCoincidenceFlag)` through [`IntersectorBrep::face_intersect`]; the first three
/// optional outputs are `opt_this_uv_curves`, `opt_other_uv_curves` and `opt_3d_points`
/// (appended to), the other five are chosen by `outputs` (the arrays not given come
/// back empty). `opt_coincidence_flag` is `pbOptCoincidenceFlag`, an input ("known
/// coincident or not") that makes `FaceIntersect` skip its own `CoincidenceCheck`.
///
/// # Errors
///
/// Those of [`IntersectorBrep::face_intersect`].
#[allow(clippy::too_many_arguments)] // upstream's FaceIntersect arguments
pub(super) fn face_face_intersect_curves<O>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    face1: O,
    face2: O,
    approx_tol_3d: f64,
    ang_tol_deg: f64,
    opt_this_uv_curves: Option<&mut Vec<O>>,
    opt_other_uv_curves: Option<&mut Vec<O>>,
    opt_3d_points: Option<&mut Vec<Point3>>,
    outputs: &FaceIntersectOutputs,
    opt_coincidence_flag: Option<bool>,
) -> Result<FaceIntersection<O>> {
    let wants = FaceIntersectWants {
        this_uv_curves: opt_this_uv_curves.is_some(),
        other_uv_curves: opt_other_uv_curves.is_some(),
        points_3d: opt_3d_points.is_some(),
    };
    let mut fi = brep.face_intersect(
        k,
        face1,
        face2,
        approx_tol_3d,
        ang_tol_deg,
        wants,
        opt_coincidence_flag,
    )?;
    if let Some(v) = opt_this_uv_curves {
        v.append(&mut fi.this_uv_curves);
    }
    if let Some(v) = opt_other_uv_curves {
        v.append(&mut fi.other_uv_curves);
    }
    if let Some(v) = opt_3d_points {
        v.append(&mut fi.points_3d);
    }
    // the classification arrays and curves of a NULL out-pointer are not returned
    if !outputs.this_crv_classes {
        fi.cc1.clear();
    }
    if !outputs.other_crv_classes {
        fi.cc2.clear();
    }
    let [cc_3d, cc_uv1, cc_uv2] = &mut fi.cc_curves;
    for (given, list) in [
        (outputs.cc_3d_crvs, cc_3d),
        (outputs.this_cc_uv_crvs, cc_uv1),
        (outputs.other_cc_uv_crvs, cc_uv2),
    ] {
        if !given {
            list.clear();
        }
    }
    Ok(fi)
}

/// `pSurf->GlobalCurveIntersect(domain, *pCurve, interval, tol, solutions)` of the
/// surface and curve behind the handles (unit `surface.surface_p8`).
/// The surface reaches its face's cache through the face (`smsurf_GetSurfaceCache`,
/// [`surface_solve_with_face_caches`]).
fn surface_global_curve_intersect<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    geometry: &mut impl IntersectorBrep<O>,
    surface: O,
    domain: &Extent2d,
    curve: O,
    interval: &Extent1d,
    tol: f64,
) -> Result<SolutionArray<O>> {
    let s = geometry
        .surface(surface)
        .ok_or(dangling("surface handle cannot be resolved"))?
        .clone_for_evaluation()?;
    let c = geometry
        .curve(curve)
        .ok_or(dangling("curve handle cannot be resolved"))?
        .clone_for_evaluation()?;
    surface_solve_with_face_caches(k, geometry, |context| {
        s.global_curve_intersect_with_context(
            k,
            [Some(curve), Some(surface)],
            None,
            context,
            domain,
            &c,
            interval,
            tol,
        )
    })
}

/// `pSurf1->CoincidenceCheck(*pSurf2, tol, bAreCoincident, dMaxDist, FALSE, pSCover)`
/// of the surfaces behind the handles (unit `surface.surface_p8`): whether they are
/// coincident and the largest distance seen (`pSCover` is `NotUsed` upstream).
pub(super) fn surface_coincidence_check<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    surface: O,
    other: O,
    tol_3d: f64,
    allow_extensions: bool,
) -> Result<(bool, f64)> {
    let s = geometry
        .surface(surface)
        .ok_or(dangling("surface handle cannot be resolved"))?;
    let o = geometry
        .surface(other)
        .ok_or(dangling("surface handle cannot be resolved"))?;
    let c = s.coincidence_check(k, o, tol_3d, allow_extensions)?;
    Ok((c.are_coincident, c.max_distance))
}

/// `SmCurveClassification(pCurve, interval, NULL, tol)` (`cpUVCurve = NULL`; the remaining
/// arguments default: no interval storage, the curve not owned and current, no surfaces),
/// unit `intersect.curve_class_p4`.
pub(super) fn new_curve_classification<O: ClassObject>(
    k: &Kernel,
    curve: O,
    interval: &Extent1d,
    uv_curve: Option<O>,
    tol: f64,
) -> Result<CurveClassification<O>> {
    CurveClassification::with_curve(
        k,
        &ClassificationInit {
            curve: Some(curve),
            interval: *interval,
            uv_curve,
            src_zone_tol_3d: zone_tol3d(k, tol),
            opt_data_size: 0,
            is_curve_owned: false,
            is_curve_current: true,
            surface1: None,
            surface2: None,
            uv_curve2: None,
            ti: None,
        },
    )
}

/// `SmCurveClassification::InsertTopologyIntersections(solutions, 0)` (unit
/// `intersect.curve_class_p5`).
pub(super) fn cc_insert_topology_intersections<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    cc: &mut CurveClassification<O>,
    solutions: &SolutionArray<O>,
) -> Result<()> {
    cc.insert_topology_intersections(k, geometry, solutions.as_slice(), 0)
}

/// `SmCurveClassification::Homogenize(other)` (unit `intersect.curve_class_p6`).
fn cc_homogenize<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    cc: &mut CurveClassification<O>,
    other: &mut CurveClassification<O>,
) -> Result<()> {
    cc.homogenize(k, geometry, other)
}

// ---- the intersection table ----------------------------------------------------------------

/// The curves of one registered surface/surface intersection
/// (`SmIntersectionResults`): all five arrays exist together (`m_p3DCurves != NULL`)
/// or none does. `SmIntersectionResults()` is [`Default`] (no arrays).
#[derive(Debug, Clone, PartialEq)]
pub struct IntersectionResults<O> {
    /// `m_p3DCurves`, `m_pUVCurves1`, `m_pUVCurves2`, `m_pCurveTypes`, `m_pDeviations`.
    pub curves: Option<IntersectionCurves<O>>,
}

impl<O> Default for IntersectionResults<O> {
    fn default() -> Self {
        Self { curves: None }
    }
}

/// The five parallel arrays of an [`IntersectionResults`].
#[derive(Debug, Clone, PartialEq)]
pub struct IntersectionCurves<O> {
    /// `*m_p3DCurves`: the 3D intersection curves (null entries are an error when
    /// looked up).
    pub curves_3d: Vec<Option<O>>,
    /// `*m_pUVCurves1`: the UV trim curves on the B-rep surface (null allowed).
    pub uv_curves1: Vec<Option<O>>,
    /// `*m_pUVCurves2`: the UV trim curves on the other surface (null allowed).
    pub uv_curves2: Vec<Option<O>>,
    /// `*m_pCurveTypes`.
    pub curve_types: Vec<TsectCurveType>,
    /// `*m_pDeviations`.
    pub deviations: Vec<f64>,
}

impl<O> Default for IntersectionCurves<O> {
    fn default() -> Self {
        Self {
            curves_3d: Vec::new(),
            uv_curves1: Vec::new(),
            uv_curves2: Vec::new(),
            curve_types: Vec::new(),
            deviations: Vec::new(),
        }
    }
}

/// The table of pre-existing surface/surface intersections (`SmIntersectionTable`):
/// parallel lists of a B-rep surface, an other surface (null: "no intersections of
/// the B-rep surface other than the registered ones") and the results.
/// `SmIntersectionTable()` is [`Default`].
#[derive(Debug, Clone, PartialEq)]
pub struct IntersectionTable<O> {
    /// `m_vBrepSurfaces`.
    pub brep_surfaces: Vec<Option<O>>,
    /// `m_vOtherSurfaces`.
    pub other_surfaces: Vec<Option<O>>,
    /// `m_vResults`.
    pub results: Vec<IntersectionResults<O>>,
}

impl<O> Default for IntersectionTable<O> {
    fn default() -> Self {
        Self {
            brep_surfaces: Vec::new(),
            other_surfaces: Vec::new(),
            results: Vec::new(),
        }
    }
}

impl<O: Copy> IntersectionTable<O> {
    /// `~SmIntersectionTable`: deletes every curve of every result that has arrays
    /// (the 3D curve and both UV curves of each entry, when not null). Returns the
    /// curve handles deleted, in that order.
    #[must_use]
    pub fn destroy(mut self) -> Vec<O> {
        let mut deleted = Vec::new();
        for result in &mut self.results {
            if let Some(c) = result.curves.take() {
                for j in 0..c.curves_3d.len() {
                    // upstream indexes the UV arrays with the 3D array's index
                    let c3 = c.curves_3d.get(j).copied().flatten();
                    let u1 = c.uv_curves1.get(j).copied().flatten();
                    let u2 = c.uv_curves2.get(j).copied().flatten();
                    deleted.extend(c3);
                    deleted.extend(u1);
                    deleted.extend(u2);
                }
            }
        }
        deleted
    }
}

/// What [`TopologyIntersector::check_if_have_existing_ssi`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct ExistingSsi<O> {
    /// The status when the function failed after filling the outputs so far (`SER(SM_ERR)`
    /// for a registered 3D curve that is not a B-spline curve; the caller upstream
    /// ignores the status and reads `rbHaveExistingSSI`); `None` on success.
    pub status: Option<SolidError>,
    /// `rbHaveExistingSSI`.
    pub have_existing_ssi: bool,
    /// `r3DCurves`: copies of the registered 3D curves.
    pub curves_3d: Vec<Option<O>>,
    /// `rUVCurves1`: copies of the registered UV curves (the registered handle itself
    /// when it is not a B-spline curve).
    pub uv_curves1: Vec<Option<O>>,
    /// `rUVCurves2`.
    pub uv_curves2: Vec<Option<O>>,
    /// `rCurveTypes`.
    pub curve_types: Vec<TsectCurveType>,
    /// `rDeviations`.
    pub deviations: Vec<f64>,
}

impl<O> Default for ExistingSsi<O> {
    fn default() -> Self {
        Self {
            status: None,
            have_existing_ssi: false,
            curves_3d: Vec::new(),
            uv_curves1: Vec::new(),
            uv_curves2: Vec::new(),
            curve_types: Vec::new(),
            deviations: Vec::new(),
        }
    }
}

// ---- the intersector -------------------------------------------------------------------------

/// The topology intersector (`SmTopologyIntersector`): the two B-reps, the mate maps
/// between their topology, the algorithm controls and the proto topology of the
/// intersections.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // upstream's SmBoolean controls
pub struct TopologyIntersector<O> {
    /// `m_bSkipSSI`: don't intersect surfaces (default `false`).
    pub skip_ssi: bool,
    /// `m_bSkipManifoldEdges`: don't intersect manifold edges (default `true`).
    pub skip_manifold_edges: bool,
    /// `m_bIntersectTangentEdges` (default `true`).
    pub intersect_tangent_edges: bool,
    /// `m_lIntersectLaminaEdges`: 0 none, 1 both, 2 only the B-rep's, 3 only the
    /// other's (default 0).
    pub intersect_lamina_edges: u64,
    /// `m_bIntersectWireEdges` (default `true`).
    pub intersect_wire_edges: bool,
    /// `m_bIntersectShellVertices` (default `true`).
    pub intersect_shell_vertices: bool,
    /// `m_bIgnoreTangency` (default `false`).
    pub ignore_tangency: bool,
    /// `m_bDoGluing` (default `false`, not implemented upstream).
    pub do_gluing: bool,
    /// `m_bDoingFillets` (default `false`).
    pub doing_fillets: bool,
    /// `m_bTopologyDeleted`: some topology was deleted during subsequent operations.
    pub topology_deleted: bool,
    /// `m_pBrep`: the B-rep which receives the merge.
    pub(super) brep: Option<O>,
    /// `m_pOther`: the B-rep to be merged into the result.
    pub(super) other: Option<O>,
    /// `m_pBToO`: B-rep object to its other mate (`None`: the map was never made).
    /// A null other object is a stored `None` value (`Relate(pBrepTopo, NULL)`).
    pub(super) b_to_o: Option<BTreeMap<O, Option<O>>>,
    /// `m_pOToB`: other object (a null one is the `None` key) to its B-rep mate.
    pub(super) o_to_b: Option<BTreeMap<Option<O>, O>>,
    /// `m_bSwappedOrder`.
    swapped_order: bool,
    /// `m_dThisApproxTol3d`.
    pub(super) this_approx_tol_3d: f64,
    /// `m_dThisAngTolRad`.
    pub(super) this_ang_tol_rad: f64,
    /// `m_pIntersectionTable`.
    pub(super) intersection_table: Option<IntersectionTable<O>>,
    /// `m_pSubset`: the geometry objects of the other B-rep to intersect.
    subset: Option<BTreeSet<O>>,
    /// `m_pProtoTopoMgr`.
    pub(super) proto_topo_mgr: Option<ProtoTopologyManager<O>>,
    /// Not upstream: the operand vertices put on the other operand's line edges before
    /// intersecting (`split_edges_at_vertices`), as pairs (B-rep 1's vertex, B-rep 2's).
    pub(super) vertices_on_edges: Vec<(O, O)>,
    /// Not upstream: line edge pairs declared coincident before intersecting
    /// (`coincident_line_edges`), as `(B-rep 1's edge, B-rep 2's edge, threshold)` where
    /// `threshold` is the exact `xsect_tol_3d_from_zones` that mated the pair.
    pub(super) coincident_line_edges: Vec<(O, O, f64)>,
}

/// Not upstream: the tolerances vertex `v` and its edges need to cover the gaps between
/// the vertex and the curve ends and planes incident to it or to `mates` (the other
/// operand's vertex of the same definition, which the merge makes one with `v` at either
/// point), each a distance between computed points (or a point and a plane) plus its
/// rounding: an edge whose curve end lies farther from `v` than its tolerance, with that
/// gap; and `v`, with twice its largest gap, when that passes its tolerance (`AssertValid`
/// checks a vertex's gaps against half of it). A curve end is the end of the edge's
/// interval nearer `v` (the farther for a closed edge): for an edge longer than twice the
/// gap that is the end at its vertex. The vertex's cover comes with its reach
/// ([`merged_reach`]) and its stored tolerance, and each edge's growth with the raise it
/// gives its two vertices (`set_topology_tolerance` cascades an edge's tolerance to them),
/// which the caller judges as a growth of each vertex the raised one becomes one with
/// ([`raise_growths`]), once every growth is known ([`first_reaching`],
/// [`covers_staying_clear`]).
///
/// # Errors
///
/// Those of the topology walks and the curve evaluations.
fn certified_vertex_gaps<O: ClassObject>(
    k: &Kernel,
    brep: &impl IntersectorBrep<O>,
    v: O,
    mates: &[O],
) -> Result<CertifiedGaps<O>> {
    let Some((b, EntityRef::Vertex(vid))) = ClassGeometry::topology_entity(brep, v) else {
        return Ok(CertifiedGaps {
            edges: Vec::new(),
            raised: Vec::new(),
            cover: None,
        });
    };
    let point = b.vertex(vid)?.point;
    let rounded = |p: Point3, q: Point3| p.distance(q) + gamma(8) * (p.length() + q.length());
    let mut out = Vec::new();
    let mut raised = Vec::new();
    let mut gap: f64 = 0.0;
    for o in std::iter::once(v).chain(mates.iter().copied()) {
        let Some((ob, EntityRef::Vertex(ovid))) = ClassGeometry::topology_entity(brep, o) else {
            continue;
        };
        for e in vertex::edges(ob, ovid, None)? {
            let ed = ob.edge(e)?;
            let Some(curve) = ed.curve.as_ref() else {
                continue;
            };
            let (start, end) = (edge::start_vertex(ob, e)?, edge::end_vertex(ob, e)?);
            let ends = [
                curve.evaluate_point(k, ed.interval.min())?,
                curve.evaluate_point(k, ed.interval.max())?,
            ];
            let edge_gap = if start == end {
                max2(rounded(point, ends[0]), rounded(point, ends[1]))
            } else {
                min2(rounded(point, ends[0]), rounded(point, ends[1]))
            };
            if edge_gap > ed.tolerance {
                if let Some(h) = brep.topology_handle_in(ob, EntityRef::Edge(e)) {
                    out.push((h, edge_gap));
                    for x in [start, end].into_iter().flatten() {
                        if let Some(vertex) = brep.topology_handle_in(ob, EntityRef::Vertex(x)) {
                            raised.push((vertex, edge_gap));
                        }
                    }
                }
            }
            gap = max2(gap, edge_gap);
        }
        for f in vertex::faces(ob, ovid)? {
            let Some(SurfaceKind::Plane(plane)) = ob.face(f)?.surface.as_ref().map(Surface::kind)
            else {
                continue;
            };
            let position = plane.position();
            let normal = position.z_axis();
            let length = normal.length();
            let usable = length > 0.0;
            if !usable {
                continue;
            }
            let w = point - position.origin();
            let face_gap = (w.dot(normal) / length).abs()
                + gamma(8) * (point.length() + position.origin().length() + w.length());
            gap = max2(gap, face_gap);
        }
    }
    let cover = merged_reach(brep, v, mates)?.map(|(reach, own_tolerance)| {
        let cover = Growth {
            vertex: v,
            tolerance: zone_tol3d(k, 2.0 * gap),
            reach,
        };
        (cover, own_tolerance)
    });
    Ok(CertifiedGaps {
        edges: out,
        raised,
        cover,
    })
}

/// Not upstream: the reach of vertex `v`, which the merge makes one with `mates` at either
/// point: the far vertex of each edge of `v` or of `mates`, with a lower bound of its
/// distance from `v`'s point (less its rounding) and its stored tolerance; with `v`'s
/// stored tolerance. `None` for an object that is no vertex.
///
/// # Errors
///
/// Those of the topology walks.
fn merged_reach<O: ClassObject>(
    brep: &impl IntersectorBrep<O>,
    v: O,
    mates: &[O],
) -> Result<Option<(Reach<O>, f64)>> {
    let Some((b, EntityRef::Vertex(vid))) = ClassGeometry::topology_entity(brep, v) else {
        return Ok(None);
    };
    let point = b.vertex(vid)?.point;
    let own_tolerance = b.vertex(vid)?.tolerance;
    let mut reach = Vec::new();
    for o in std::iter::once(v).chain(mates.iter().copied()) {
        let Some((ob, EntityRef::Vertex(ovid))) = ClassGeometry::topology_entity(brep, o) else {
            continue;
        };
        for e in vertex::edges(ob, ovid, None)? {
            let (start, end) = (edge::start_vertex(ob, e)?, edge::end_vertex(ob, e)?);
            let far = if start == Some(ovid) { end } else { start };
            if let Some(far) = far.filter(|&f| f != ovid) {
                let f = ob.vertex(far)?;
                // the distance less its rounding: a lower bound
                let apart =
                    point.distance(f.point) - gamma(8) * (point.length() + f.point.length());
                let handle = brep.topology_handle_in(ob, EntityRef::Vertex(far));
                reach.push((handle, apart, f.tolerance));
            }
        }
    }
    Ok(Some((reach, own_tolerance)))
}

/// Not upstream: what [`certify_definitions`] finds for the vertex definitions of an imprint.
struct Certified<O> {
    /// The edges and vertices to grow, each with its tolerance.
    grow: Vec<(O, f64)>,
    /// The growths of the exact definitions' vertices (and the raises their edges give).
    growths: Vec<Growth<O>>,
    /// The covers of the other definitions' vertices, a group per definition.
    covers: Vec<Vec<Growth<O>>>,
    /// The first growth whose ball reaches a far vertex ([`first_reaching`]), if any.
    reaching: Option<(O, f64, Option<f64>)>,
}

/// Not upstream: the certified gaps of every vertex definition's vertices
/// ([`certified_vertex_gaps`]) as growths, covers and edge growths, each `definitions` entry
/// whether it is exactly placed and its vertices in the B-reps; `merged_with` the vertices each
/// becomes one with. A NaN cover of an exact definition refuses.
///
/// # Errors
///
/// [`BooleanFailure::MergedVertexReaches`] for a NaN cover of an exact definition; those of
/// [`certified_vertex_gaps`] and [`merged_reach`].
fn certify_definitions<O: ClassObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrep<O>,
    definitions: &[(bool, Vec<O>)],
    merged_with: &BTreeMap<O, Vec<O>>,
) -> Result<Certified<O>> {
    let mut grow: Vec<(O, f64)> = Vec::new();
    let mut growths: Vec<Growth<O>> = Vec::new();
    let mut covers: Vec<Vec<Growth<O>>> = Vec::new();
    let mut raises: Vec<(O, f64)> = Vec::new();
    for (exact, finals) in definitions {
        let exact = *exact;
        let mut members = Vec::new();
        for &v in finals {
            let mates: Vec<O> = finals.iter().copied().filter(|&m| m != v).collect();
            let gaps = certified_vertex_gaps(k, brep, v, &mates)?;
            if exact {
                grow.extend(gaps.edges);
                raises.extend(gaps.raised);
            }
            members.extend(gaps.cover);
        }
        // `relate` gives the definition's vertices one tolerance, the larger: each
        // ball is judged at that one, about its own point
        let Some(group) = shared_cover(members) else {
            if exact {
                // NaN refuses: an exact definition's gap is all its vertex must cover
                return Err(Failure::new(
                    OP_CERTIFIED_GAPS,
                    BooleanFailure::MergedVertexReaches {
                        needed: f64::NAN,
                        fits_below: None,
                    },
                )
                .into_error());
            }
            continue;
        };
        if exact {
            grow.extend(group.iter().map(|g| (g.vertex, g.tolerance)));
            growths.extend(group);
        } else if !group.is_empty() {
            covers.push(group);
        }
    }
    // a raise is judged like a growth of every vertex the raised one becomes one with
    growths.extend(raise_growths(&raises, merged_with, |m, mates| {
        merged_reach(brep, m, mates)
    })?);
    let reaching = first_reaching(&growths);
    Ok(Certified {
        grow,
        growths,
        covers,
        reaching,
    })
}

/// A vertex [`centre_exact_definitions`] moved: its old point and tolerance.
struct Moved<O> {
    vertex: O,
    point: Point3,
    tolerance: f64,
}

/// Not upstream: moves the vertices of each exact definition (docs/booleans.md, "What a vertex
/// stands for") to the centre of the smallest ball holding the curve ends at them, the ends a
/// vertex stands for, so that each vertex is as far from the farthest of them as any point can
/// be, and sets each one's tolerance to the least its edges allow (the largest of its edges'
/// tolerances and its body's), for [`certify_definitions`] to grow again from the gaps at the
/// new point. A curve end is the end of an edge's interval nearer the vertex, both for a closed
/// edge, as [`certified_vertex_gaps`] reads it. Only a definition whose vertices lie on plane
/// faces alone is moved, so every gap the vertex has is one the certificate measures again (a
/// gap to a curved face is not); one already at its centre is left. Returns the vertices moved,
/// with what they were, for [`restore_moved`].
///
/// # Errors
///
/// Those of the topology walks, the curve evaluations and the setters.
fn centre_exact_definitions<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    definitions: &[(bool, Vec<O>)],
) -> Result<Vec<Moved<O>>> {
    let mut moved = Vec::new();
    for (exact, finals) in definitions {
        if !*exact || finals.is_empty() {
            continue;
        }
        let mut ends: Vec<Point3> = Vec::new();
        let mut floors: Vec<(O, Point3, f64, f64)> = Vec::new();
        let mut planar = true;
        for &v in finals {
            let Some((b, EntityRef::Vertex(vid))) = ClassGeometry::topology_entity(&*brep, v)
            else {
                planar = false;
                break;
            };
            let record = b.vertex(vid)?;
            let (point, tolerance) = (record.point, record.tolerance);
            let mut floor = b.tolerance();
            for e in vertex::edges(b, vid, None)? {
                let ed = b.edge(e)?;
                floor = max2(floor, ed.tolerance);
                let Some(curve) = ed.curve.as_ref() else {
                    continue;
                };
                let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
                let pair = [
                    curve.evaluate_point(k, ed.interval.min())?,
                    curve.evaluate_point(k, ed.interval.max())?,
                ];
                if start == end {
                    ends.extend(pair);
                } else if pair[0].distance(point) <= pair[1].distance(point) {
                    ends.push(pair[0]);
                } else {
                    ends.push(pair[1]);
                }
            }
            for f in vertex::faces(b, vid)? {
                if !matches!(
                    b.face(f)?.surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Plane(_))
                ) {
                    planar = false;
                }
            }
            floors.push((v, point, tolerance, floor));
        }
        if !planar || ends.is_empty() {
            continue;
        }
        let scale = ends.iter().fold(0.0_f64, |m, p| m.max(p.length()));
        let Some(centre) =
            crate::boolean::merge::p1::enclosing_ball_centre(&ends, EFF_ZERO * (1.0 + scale))
        else {
            continue;
        };
        if !(centre.x.is_finite() && centre.y.is_finite() && centre.z.is_finite()) {
            continue;
        }
        if floors.iter().all(|&(_, point, _, _)| point == centre) {
            continue;
        }
        for (v, point, tolerance, floor) in floors {
            brep.set_vertex_point(k, v, centre)?;
            brep.set_topology_tolerance(k, v, zone_tol3d(k, floor), false, false)?;
            moved.push(Moved {
                vertex: v,
                point,
                tolerance,
            });
        }
    }
    Ok(moved)
}

/// Not upstream: each vertex [`centre_exact_definitions`] moved, as a growth at its new point:
/// its final tolerance (the largest of its stored one and any growth or edge growth
/// `certified` gives it) and its reach from there ([`merged_reach`], with the vertices it
/// becomes one with), for [`first_reaching`] to judge whether or not it grows.
///
/// # Errors
///
/// Those of [`merged_reach`].
fn moved_growths<O: ClassObject + Ord>(
    brep: &impl IntersectorBrep<O>,
    moved: &[Moved<O>],
    merged_with: &BTreeMap<O, Vec<O>>,
    certified: &Certified<O>,
) -> Result<Vec<Growth<O>>> {
    let mut out = Vec::new();
    for m in moved {
        let v = m.vertex;
        let mates: Vec<O> = merged_with
            .get(&v)
            .map(|group| group.iter().copied().filter(|&o| o != v).collect())
            .unwrap_or_default();
        let Some((reach, stored)) = merged_reach(brep, v, &mates)? else {
            continue;
        };
        let mut tolerance = stored;
        for g in certified.growths.iter().filter(|g| g.vertex == v) {
            tolerance = max2(tolerance, g.tolerance);
        }
        for &(_, t) in certified.grow.iter().filter(|(o, _)| *o == v) {
            tolerance = max2(tolerance, t);
        }
        out.push(Growth {
            vertex: v,
            tolerance,
            reach,
        });
    }
    Ok(out)
}

/// Not upstream: puts back what [`centre_exact_definitions`] moved.
///
/// # Errors
///
/// Those of the setters.
fn restore_moved<O: ClassObject>(
    k: &Kernel,
    brep: &mut impl IntersectorBrep<O>,
    moved: &[Moved<O>],
) -> Result<()> {
    for m in moved.iter().rev() {
        brep.set_vertex_point(k, m.vertex, m.point)?;
        brep.set_topology_tolerance(k, m.vertex, m.tolerance, false, false)?;
    }
    Ok(())
}

/// What [`certified_vertex_gaps`] returns.
struct CertifiedGaps<O> {
    /// The edges to grow, each with its tolerance.
    edges: Vec<(O, f64)>,
    /// The raise each of those growths gives the edge's two vertices: each vertex with
    /// the edge's tolerance.
    raised: Vec<(O, f64)>,
    /// The vertex's cover (twice its largest gap) with its reach, and its stored tolerance;
    /// `None` for an object that is no vertex.
    cover: Option<(Growth<O>, f64)>,
}

/// Not upstream (#15718): a vertex tolerance to grow, with the vertices its ball must not
/// reach: for each, its handle (`None` when it has none), a lower bound of its distance
/// and its stored tolerance.
pub(crate) struct Growth<K> {
    /// The vertex.
    pub(crate) vertex: K,
    /// Its grown tolerance.
    pub(crate) tolerance: f64,
    /// `(far vertex, distance lower bound, stored tolerance)` per far vertex.
    pub(crate) reach: Reach<K>,
}

/// A growth's far vertices: `(far vertex, distance lower bound, stored tolerance)` each.
pub(crate) type Reach<K> = Vec<(Option<K>, f64, f64)>;

/// Not upstream (#15718): the first of `growths` whose grown ball would reach one of its far
/// vertices, judged against every growth at once, with the tolerance below which it would
/// fit ([`room_left`]); `None` when all fit. A far vertex that grows too is taken at its
/// grown tolerance (the larger of it and its stored one), so two growths that each fit
/// beside the other's old ball but overlap together are refused, and the growths are
/// applied all or none. A NaN distance passes no test and refuses.
pub(crate) fn first_reaching<K: Copy + PartialEq>(
    growths: &[Growth<K>],
) -> Option<(K, f64, Option<f64>)> {
    for g in growths {
        let reach: Vec<(f64, f64)> = g
            .reach
            .iter()
            .map(|&(far, apart, stored)| {
                let grown = growths
                    .iter()
                    .filter(|h| far == Some(h.vertex))
                    .fold(stored, |t, h| t.max(h.tolerance));
                (apart, grown)
            })
            .collect();
        if !reach
            .iter()
            .all(|&(apart, far_tol)| g.tolerance + far_tol < apart)
        {
            return Some((g.vertex, g.tolerance, room_left(&reach)));
        }
    }
    None
}

/// Not upstream (#15718): the tolerance a vertex's ball may have without reaching any of
/// the vertices in `reach` (each a lower bound of its distance, and its own tolerance):
/// the smallest distance less tolerance, or `None` when that is not positive or any value
/// is NaN (no tolerance fits).
pub(crate) fn room_left(reach: &[(f64, f64)]) -> Option<f64> {
    let mut fits = f64::INFINITY;
    for &(apart, far_tol) in reach {
        let room = apart - far_tol;
        if room.is_nan() {
            return None;
        }
        fits = fits.min(room);
    }
    (fits > 0.0).then_some(fits)
}

/// Not upstream: the vertices of the groups of `covers` whose grown balls all stay clear of
/// every one of their far vertices, each with its grown tolerance (docs/booleans.md, "What
/// a vertex stands for"). A group is the vertices one definition made, which `relate` gives
/// one tolerance, the largest: each carries that one, and the group is taken or left
/// whole, since a vertex left at its stored tolerance would be raised to the others' all
/// the same. A far vertex is taken at the largest tolerance any of `growths` (applied
/// whatever is decided here, with the raises their edges cascade to their vertices) or of
/// `covers` would give it, or its stored one where that is larger: the answer for one
/// group does not depend on which of the others fit, so it is the same in any order. A
/// NaN distance or tolerance passes no test, and that group is left out.
pub(crate) fn covers_staying_clear<K: Copy + PartialEq>(
    growths: &[Growth<K>],
    covers: &[Vec<Growth<K>>],
) -> Vec<(K, f64)> {
    let grown = |far: Option<K>, stored: f64| {
        growths
            .iter()
            .chain(covers.iter().flatten())
            .filter(|h| far == Some(h.vertex))
            .fold(stored, |t, h| t.max(h.tolerance))
    };
    covers
        .iter()
        .filter(|group| {
            group.iter().all(|g| {
                g.reach
                    .iter()
                    .all(|&(far, apart, stored)| g.tolerance + grown(far, stored) < apart)
            })
        })
        .flatten()
        .map(|g| (g.vertex, g.tolerance))
        .collect()
}

/// Not upstream: the vertices of one definition as one vertex (`relate` gives each the
/// larger tolerance): every cover of `members` (each with its stored tolerance) at the
/// largest of them, for the members that tolerance raises. `None` when a cover is NaN:
/// that vertex's gaps are not known, so no tolerance is known to cover them, and the
/// group is refused whole rather than raised to a mate's cover.
fn shared_cover<K>(members: Vec<(Growth<K>, f64)>) -> Option<Vec<Growth<K>>> {
    let mut shared = f64::NEG_INFINITY;
    for (g, _) in &members {
        if g.tolerance.is_nan() {
            return None;
        }
        shared = shared.max(g.tolerance);
    }
    Some(
        members
            .into_iter()
            .filter(|&(_, own)| shared > own)
            .map(|(mut g, _)| {
                g.tolerance = shared;
                g
            })
            .collect(),
    )
}

/// Not upstream: the growths the `raises` give (an exact edge growth cascades its
/// tolerance to its two vertices): the raised vertex and each vertex it becomes one with
/// (`merged_with`, itself among them; `relate` gives them the larger tolerance) take the
/// raise wherever it passes their stored tolerance, each judged against its own reach from
/// its own point (`reach_of(vertex, its mates)`, [`merged_reach`]), as a cover is.
///
/// # Errors
///
/// Those of `reach_of`.
fn raise_growths<O: Copy + Ord>(
    raises: &[(O, f64)],
    merged_with: &BTreeMap<O, Vec<O>>,
    mut reach_of: impl FnMut(O, &[O]) -> Result<Option<(Reach<O>, f64)>>,
) -> Result<Vec<Growth<O>>> {
    let mut out = Vec::new();
    for &(x, tolerance) in raises {
        let group = merged_with.get(&x).map_or_else(|| vec![x], Clone::clone);
        for &m in &group {
            let mates: Vec<O> = group.iter().copied().filter(|&o| o != m).collect();
            let Some((reach, own)) = reach_of(m, &mates)? else {
                continue;
            };
            // a NaN raise is kept, and `first_reaching` refuses it
            if tolerance > own || tolerance.is_nan() {
                out.push(Growth {
                    vertex: m,
                    tolerance,
                    reach,
                });
            }
        }
    }
    Ok(out)
}

/// Not upstream (WR-306): the growths of the raise that makes each vertex of an absorbing
/// vertex definition's pair cover the other (`sides`: each vertex's B-rep, id and raised
/// tolerance), keyed by the side (0 or 1) and the vertex. A side grows only past its stored
/// tolerance (the raise only grows). The two become one vertex, so each growth's reach is
/// the far vertex of every edge of either vertex, with a lower bound of its distance from
/// the growing vertex's point (less its rounding) and its stored tolerance: the caller
/// refuses the raise when [`first_reaching`] finds a ball that reaches one, as the
/// certified gaps' growths are refused.
///
/// # Errors
///
/// Those of the topology walks.
fn absorbed_pair_growths(
    sides: [(&Brep, VertexId, f64); 2],
) -> Result<Vec<Growth<(usize, VertexId)>>> {
    let mut growths = Vec::new();
    for (i, &(b, v, raised)) in sides.iter().enumerate() {
        let own = b.vertex(v)?;
        if raised <= own.tolerance {
            continue;
        }
        let point = own.point;
        let mut reach = Vec::new();
        for (j, &(ob, ov, _)) in sides.iter().enumerate() {
            for e in vertex::edges(ob, ov, None)? {
                let far = edge::other_vertex(ob, e, Some(ov))?;
                if let Some(far) = far.filter(|&f| f != ov) {
                    let f = ob.vertex(far)?;
                    // the distance less its rounding: a lower bound
                    let apart =
                        point.distance(f.point) - gamma(8) * (point.length() + f.point.length());
                    reach.push((Some((j, far)), apart, f.tolerance));
                }
            }
        }
        growths.push(Growth {
            vertex: (i, v),
            tolerance: raised,
            reach,
        });
    }
    Ok(growths)
}

/// What [`test_and_split_two_edges`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitTwoEdges<O> {
    /// `rdDistToEdge` (always set).
    pub dist_to_edge: f64,
    /// `rdMinUnstitched` (always set).
    pub min_unstitched: f64,
    /// `rNewVerts`: the surviving glued vertices.
    pub new_verts: Vec<O>,
    /// `rNewEdges1`: the edges split off the first edge (a null entry where
    /// `MakeVertexSplitEdge` returned no edge, as upstream's list).
    pub new_edges1: Vec<Option<O>>,
    /// `rNewEdges2`: the edges split off the second edge (null entries as in
    /// `new_edges1`).
    pub new_edges2: Vec<Option<O>>,
}

/// Why [`test_and_imprint_face`] did not imprint (`sReasonType`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reason {
    /// `NO_REASON`.
    #[default]
    NoReason,
    /// `FAR_FROM_GEOM`.
    FarFromGeom,
    /// `CLOSE_TO_BOUNDARY`.
    CloseToBoundary,
}

/// What [`test_and_imprint_face`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct ImprintFace<O> {
    /// `reReason`.
    pub reason: Reason,
    /// `rdDistToFace` (always set).
    pub dist_to_face: f64,
    /// `rpNewVertex`.
    pub new_vertex: Option<O>,
}

/// What [`TopologyIntersector::imprint_intersections_reporting_edits`] returns.
#[derive(Debug)]
pub struct ImprintOutcome<O> {
    /// The curve handles deleted.
    pub deleted: Vec<O>,
    /// `eRetStat`: the first failing imprint or glue status.
    pub status: Result<()>,
    /// Whether a failing imprint may have edited a B-rep. False when every failure was
    /// an edge definition that stopped before its first edit (no final vertex, or a
    /// `MakeEdgeInFace` that finds no vertex sector), which leaves the B-reps as they
    /// were, or a failing `GlueCoincidentBrepVertices`, which upstream goes on past.
    pub failure_edited: bool,
}

/// What [`TopologyIntersector::vertex_face_intersect`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct VertexFaceIntersect<O> {
    /// `rProcessedVerts`: the glued vertices set to null in the input list.
    pub processed_verts: Vec<O>,
    /// `rProcessedFaces`.
    pub processed_faces: Vec<O>,
    /// `rdMaxVertexGap`.
    pub max_vertex_gap: f64,
    /// `rdMinUnstitchedVertGap`.
    pub min_unstitched_vert_gap: f64,
}

/// What [`TopologyIntersector::edge_face_intersect`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeFaceIntersect<O> {
    /// `rNewVerts` (a null entry where `MakeVertexSplitEdge` returned no vertex, as
    /// upstream's list).
    pub new_verts: Vec<Option<O>>,
    /// `rSplitEdges`: input edges that were split.
    pub split_edges: Vec<O>,
    /// `rNewEdges` (a null entry, added once, where `MakeVertexSplitEdge` returned no
    /// edge, as upstream's list).
    pub new_edges: Vec<Option<O>>,
    /// `rProcessedFaces`.
    pub processed_faces: Vec<O>,
    /// `rdMaxVertexGap`.
    pub max_vertex_gap: f64,
    /// `rdMinUnstitchedVertGap`.
    pub min_unstitched_vert_gap: f64,
}

/// What [`TopologyIntersector::face_face_intersect`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceFaceIntersect<O> {
    /// `rProcessedFaces`.
    pub processed_faces: Vec<O>,
    /// `rNewFaces`.
    pub new_faces: Vec<O>,
    /// `rNewEdges` (a null entry where `MakeEdgeInFace` failed, as upstream's list).
    pub new_edges: Vec<Option<O>>,
    /// `rdMaxGap` (`NotUsed`: always 0).
    pub max_gap: f64,
    /// `rdMinUnstitched` (`NotUsed`: always `SM_BIG_DOUBLE`).
    pub min_unstitched: f64,
}

/// What [`TopologyIntersector::face_face_coincidence`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceFaceCoincidence<O> {
    /// `rProcessedFaces`: the surviving coincident faces.
    pub processed_faces: Vec<O>,
    /// `rDeletedFaces`.
    pub deleted_faces: Vec<O>,
    /// `rdMaxGap`.
    pub max_gap: f64,
    /// `rdMinUnstitched`.
    pub min_unstitched: f64,
}

impl<O: ClassObject + SolutionObject + Ord> TopologyIntersector<O> {
    /// `SmTopologyIntersector(crContext)` (CO-PORTED from unit
    /// `boolean.topology_intersector_p2`): the defaults, no B-reps, no mate maps.
    #[must_use]
    pub fn with_context() -> Self {
        Self {
            skip_ssi: false,
            skip_manifold_edges: true,
            intersect_tangent_edges: true,
            intersect_lamina_edges: 0,
            intersect_wire_edges: true,
            intersect_shell_vertices: true,
            ignore_tangency: false,
            do_gluing: false,
            doing_fillets: false,
            topology_deleted: false,
            brep: None,
            other: None,
            b_to_o: None,
            o_to_b: None,
            swapped_order: false,
            this_approx_tol_3d: 0.0,
            this_ang_tol_rad: 0.0,
            intersection_table: None,
            subset: None,
            proto_topo_mgr: None,
            vertices_on_edges: Vec::new(),
            coincident_line_edges: Vec::new(),
        }
    }

    /// `SmTopologyIntersector(crContext, pBrep, pOther, dThisApproxTol3d,
    /// dThisAngTolRad)` (CO-PORTED from unit `boolean.topology_intersector_p2`): the
    /// defaults, the two B-reps, the tolerances and empty mate maps.
    #[must_use]
    pub fn new(
        brep: Option<O>,
        other: Option<O>,
        this_approx_tol_3d: f64,
        this_ang_tol_rad: f64,
    ) -> Self {
        Self {
            brep,
            other,
            b_to_o: Some(BTreeMap::new()),
            o_to_b: Some(BTreeMap::new()),
            this_approx_tol_3d,
            this_ang_tol_rad,
            ..Self::with_context()
        }
    }

    /// Populate valid paired mate-map fixtures without exposing maps in production.
    #[cfg(any(test, feature = "test-support"))]
    pub fn seed_mates_for_test(&mut self, pairs: &[(O, O)]) {
        for &(primary, other) in pairs {
            self.b_to_o
                .get_or_insert_with(BTreeMap::new)
                .insert(primary, Some(other));
            self.o_to_b
                .get_or_insert_with(BTreeMap::new)
                .insert(Some(other), primary);
        }
    }

    /// `~SmTopologyIntersector`: deletes the intersection table (and its curves), the
    /// mate maps and the subset. Returns the curve handles deleted. The proto topology
    /// manager is not deleted by upstream's destructor (it is owned by
    /// `IntersectInsertRelate`); it is dropped here with the intersector.
    #[must_use]
    pub fn destroy(mut self) -> Vec<O> {
        let deleted = self
            .intersection_table
            .take()
            .map(IntersectionTable::destroy)
            .unwrap_or_default();
        self.b_to_o = None;
        self.o_to_b = None;
        self.subset = None;
        deleted
    }

    // ---- the intersection table ------------------------------------------------------

    /// `ClearExistingSSI`: deletes the intersection table and its curves. Returns the
    /// curve handles deleted.
    pub fn clear_existing_ssi(&mut self) -> Vec<O> {
        self.intersection_table
            .take()
            .map(IntersectionTable::destroy)
            .unwrap_or_default()
    }

    /// The intersection table (`m_pIntersectionTable`), for the registration of
    /// existing intersections (`RegisterExistingSSI`, unit
    /// `boolean.topology_intersector_p2`).
    #[must_use]
    pub const fn intersection_table(&self) -> Option<&IntersectionTable<O>> {
        self.intersection_table.as_ref()
    }

    /// Installs (or removes) the intersection table.
    pub fn set_intersection_table(&mut self, table: Option<IntersectionTable<O>>) {
        self.intersection_table = table;
    }

    /// `CheckIfHaveExistingSSI`: whether an intersection of `brep_surface` with
    /// `other_surface` was registered, with copies of every registered curve of every
    /// matching entry (the UV curves are copied when they are B-spline curves, else
    /// returned as they are). Each match re-copies the whole accumulated 3D and UV
    /// curve lists, as upstream (earlier copies are then replaced by copies of
    /// themselves). An entry of `brep_surface` with a null other surface also counts
    /// as "have existing SSI".
    ///
    /// # Errors
    ///
    /// (`SM_ERR` for a registered 3D curve that is not a B-spline curve is reported in
    /// [`ExistingSsi::status`] with the outputs filled so far, as upstream leaves them);
    /// [`SolidError::InvalidInput`] when a handle cannot be resolved or a store is
    /// full.
    pub fn check_if_have_existing_ssi(
        &self,
        geometry: &mut impl IntersectorBrep<O>,
        brep_surface: Option<O>,
        other_surface: Option<O>,
    ) -> Result<ExistingSsi<O>> {
        let mut out = ExistingSsi::default();

        let Some(table) = &self.intersection_table else {
            return Ok(out);
        };

        for ii in 0..table.brep_surfaces.len() {
            if brep_surface != table.brep_surfaces.get(ii).copied().flatten() {
                continue;
            }
            if other_surface != table.other_surfaces.get(ii).copied().flatten() {
                continue;
            }
            // Here we have found a match load answers and continue looking
            out.have_existing_ssi = true;
            let results = table
                .results
                .get(ii)
                .ok_or(dangling("intersection table lists differ in length"))?;
            if let Some(c) = &results.curves {
                out.curves_3d.extend_from_slice(&c.curves_3d);
                out.uv_curves1.extend_from_slice(&c.uv_curves1);
                out.uv_curves2.extend_from_slice(&c.uv_curves2);
                out.curve_types.extend_from_slice(&c.curve_types);
                out.deviations.extend_from_slice(&c.deviations);
                for jj in 0..out.curves_3d.len() {
                    let copy =
                        Self::b_spline_copy(geometry, out.curves_3d.get(jj).copied().flatten())?;
                    let Some(h) = copy else {
                        out.status = Some(SolidError::boolean(
                            OP_CHECK_SSI,
                            BooleanFailure::IntersectionCurveNotCopyable,
                        ));
                        return Ok(out);
                    };
                    if let Some(slot) = out.curves_3d.get_mut(jj) {
                        *slot = Some(h);
                    }
                    if let Some(h) =
                        Self::b_spline_copy(geometry, out.uv_curves1.get(jj).copied().flatten())?
                    {
                        if let Some(slot) = out.uv_curves1.get_mut(jj) {
                            *slot = Some(h);
                        }
                    }
                    if let Some(h) =
                        Self::b_spline_copy(geometry, out.uv_curves2.get(jj).copied().flatten())?
                    {
                        if let Some(slot) = out.uv_curves2.get_mut(jj) {
                            *slot = Some(h);
                        }
                    }
                }
            }
        }

        // Now do a quick check to see if we have an opposing NULL which
        // means that we have an intersection but it is nothing.
        for ii in 0..table.brep_surfaces.len() {
            if brep_surface == table.brep_surfaces.get(ii).copied().flatten()
                && table.other_surfaces.get(ii).copied().flatten().is_none()
            {
                out.have_existing_ssi = true;
                return Ok(out);
            }
        }

        Ok(out)
    }

    /// `SM_CAST_PTR(SmBSplineCurve, curve)` followed by `new SmBSplineCurve(*pBSC)`:
    /// the handle of a copy when `curve` is a B-spline curve, `None` otherwise (a null
    /// handle or a curve of another kind).
    pub(super) fn b_spline_copy(
        geometry: &mut impl IntersectorBrep<O>,
        curve: Option<O>,
    ) -> Result<Option<O>> {
        let Some(h) = curve else {
            return Ok(None);
        };
        // `new SmBSplineCurve(*pBSC)`: the copy is the curve's B-spline part (a line
        // or conic is sliced to a plain B-spline curve)
        let copy: Curve = match geometry.curve(h).map(Curve::kind) {
            Some(CurveKind::BSpline(c)) => Curve::from(c.clone()),
            Some(CurveKind::Line(c)) => Curve::from(c.base.clone()),
            Some(CurveKind::Ellipse(c)) => Curve::from(c.base().clone()),
            Some(CurveKind::Hyperbola(c)) => Curve::from(c.base().clone()),
            Some(CurveKind::Parabola(c)) => Curve::from(c.base().clone()),
            Some(_) => return Ok(None),
            None => return Err(dangling("curve handle cannot be resolved")),
        };
        geometry
            .insert_curve(copy)
            .map(Some)
            .ok_or(dangling("curve store is full"))
    }

    // ---- the mate maps -------------------------------------------------------------------

    /// `GetContext`: the kernel is passed to each method; this returns `k` for callers
    /// written against upstream's shape.
    #[must_use]
    pub fn context<'k>(&self, k: &'k Kernel) -> &'k Kernel {
        k
    }

    /// `GetOtherMate`: the other B-rep entity mated to `brep_entity`, `None` without a
    /// relationship (or without maps).
    #[must_use]
    pub fn other_mate(&self, brep_entity: Option<O>) -> Option<O> {
        let map = self.b_to_o.as_ref()?;
        map.get(&brep_entity?).copied().flatten()
    }

    /// `GetThisMate`: the B-rep entity mated to `other_entity`, `None` without a
    /// relationship (or without maps).
    #[must_use]
    pub fn this_mate(&self, other_entity: Option<O>) -> Option<O> {
        let map = self.o_to_b.as_ref()?;
        map.get(&other_entity).copied()
    }

    /// `IsMatedPair`: whether the two objects are mated (`false` when either is null).
    #[must_use]
    pub fn is_mated_pair(&self, brep_entity: Option<O>, other_entity: Option<O>) -> bool {
        let (Some(b), Some(o)) = (brep_entity, other_entity) else {
            return false;
        };
        // SM_ASSERT(pBrepEntity == GetThisMate(pOtherEntity)) only reports
        Some(o) == self.other_mate(Some(b))
    }

    /// `GetBrepMate`: the B-rep entity mated to `other_entity`, `None` without a
    /// relationship (or without maps).
    #[must_use]
    pub fn brep_mate(&self, other_entity: Option<O>) -> Option<O> {
        if self.b_to_o.is_some() {
            // when Brep to OtherBrep Map exists - OtherBrep to Brep map also exists
            self.this_mate(other_entity)
        } else {
            None
        }
    }

    /// `GetMappedBrepObjects(eDesiredType, rList)`: every mated B-rep object of
    /// `kind` (the values of `m_pOToB`). Upstream lists them in the map's hash order;
    /// the port lists them in the key order of the other handles they are mated to.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an intersector without maps (upstream
    /// dereferences null).
    pub fn mapped_brep_objects(&self, kind: ClassObjectKind) -> Result<Vec<O>> {
        let map = self.o_to_b.as_ref().ok_or(dangling("no mate maps"))?;
        Ok(map
            .values()
            .filter(|v| v.class_kind() == kind)
            .copied()
            .collect())
    }

    /// `GetCommonEdges(rEdges, rOtherEdges)`: every B-rep edge with an other mate and
    /// that mate, in the B-rep's edge order.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a B-rep; those of
    /// [`IntersectorBrep::brep_edges`].
    pub fn common_edges(&self, geometry: &impl IntersectorBrep<O>) -> Result<(Vec<O>, Vec<O>)> {
        let brep = self.brep.ok_or(dangling("no B-rep"))?;
        let edges = geometry.brep_edges(brep)?;
        Ok(common_mates(edges, |edge| self.other_mate(Some(edge))))
    }

    /// `GetCommonVertices(rVertices, rOtherVertices)`: every B-rep vertex with an other
    /// mate and that mate, in the B-rep's vertex order.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a B-rep; those of
    /// [`IntersectorBrep::brep_vertices`].
    pub fn common_vertices(&self, geometry: &impl IntersectorBrep<O>) -> Result<(Vec<O>, Vec<O>)> {
        let brep = self.brep.ok_or(dangling("no B-rep"))?;
        let vertices = geometry.brep_vertices(brep)?;
        Ok(common_mates(vertices, |vertex| {
            self.other_mate(Some(vertex))
        }))
    }

    /// `Relate(pBrepTopo, pOtherTopo)`: mates the two objects. Vertices and edges
    /// first get the larger of the two tolerances (`SetTolerance` with
    /// `bUpdateOnlyIfLarger`, upstream's default).
    ///
    /// # Errors
    ///
    /// `SM_ERR` when either object already has a different mate;
    /// `SM_ERR_NULL_POINTER` when a vertex (edge) is related to a non-vertex
    /// (non-edge); [`SolidError::InvalidInput`] for a null B-rep object or an
    /// intersector without maps (upstream dereferences null); those of the tolerance
    /// setters. A null other object of another kind is stored (`GetBrepMate(NULL)`
    /// then finds the B-rep object, as upstream).
    pub fn relate(
        &mut self,
        k: &Kernel,
        brep: &mut impl IntersectorBrep<O>,
        brep_topo: Option<O>,
        other_topo: Option<O>,
    ) -> Result<()> {
        // check for conflicting existing mate relationships
        let oth = self.other_mate(brep_topo);
        let brp = self.brep_mate(other_topo);

        // #16098: the refusal places the entity, its mate and the one asked for by their points
        if oth.is_some() && oth != other_topo {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Brep,
                Self::place(brep, brep_topo),
                Self::place(brep, oth),
                Self::place(brep, other_topo),
            ));
        }
        if brp.is_some() && brp != brep_topo {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Other,
                Self::place(brep, other_topo),
                Self::place(brep, brp),
                Self::place(brep, brep_topo),
            ));
        }

        let brep_topo = brep_topo.ok_or(dangling("null B-rep object"))?;

        // when objects are vertices - set object tolerances to max(object1 tol, object2 tol)
        if brep_topo.class_kind() == ClassObjectKind::Vertex {
            let v2 = other_topo
                .filter(|o| o.class_kind() == ClassObjectKind::Vertex)
                .ok_or_else(|| {
                    SolidError::boolean_null_defect(
                        OP_RELATE,
                        BooleanStage::Relate,
                        "a vertex is to be related to no vertex of the other B-rep, though \
                         every caller relates two entities of one kind",
                    )
                })?;
            Self::max_tolerances(k, brep, brep_topo, v2)?;
        }

        // when objects are edges - set object tolerances to max(object1 tol, object2 tol)
        if brep_topo.class_kind() == ClassObjectKind::Edge {
            let e2 = other_topo
                .filter(|o| o.class_kind() == ClassObjectKind::Edge)
                .ok_or_else(|| {
                    SolidError::boolean_null_defect(
                        OP_RELATE,
                        BooleanStage::Relate,
                        "an edge is to be related to no edge of the other B-rep, though every \
                         caller relates two entities of one kind",
                    )
                })?;
            Self::max_tolerances(k, brep, brep_topo, e2)?;
        }

        // add the pair to the Ptr to Ptr map (a null other object is stored as such)
        let b_to_o = self.b_to_o.as_mut().ok_or(dangling("no mate maps"))?;
        b_to_o.insert(brep_topo, other_topo);
        let o_to_b = self.o_to_b.as_mut().ok_or(dangling("no mate maps"))?;
        o_to_b.insert(other_topo, brep_topo);
        Ok(())
    }

    /// Where `object` is, for a refused [`Self::relate`]: a vertex's point, an edge's end
    /// points. It only reads; a kind without points or a walk that fails leaves it unplaced.
    fn place(brep: &impl IntersectorBrep<O>, object: Option<O>) -> PlacedEntity {
        let Some(o) = object else {
            return PlacedEntity::Unplaced;
        };
        let point = |v: Option<O>| v.and_then(|v| brep.vertex_point(v).ok());
        match o.class_kind() {
            ClassObjectKind::Vertex => {
                point(Some(o)).map_or(PlacedEntity::Unplaced, PlacedEntity::Vertex)
            }
            ClassObjectKind::Edge => {
                let start = brep.edge_start_vertex(o).ok().flatten();
                let end = start.and_then(|s| brep.edge_other_vertex(o, Some(s)).ok().flatten());
                match (point(start), point(end)) {
                    (Some(a), Some(b)) => PlacedEntity::Edge(a, b),
                    _ => PlacedEntity::Unplaced,
                }
            }
            _ => PlacedEntity::Unplaced,
        }
    }

    /// The two `SetTolerance` lines of `Relate`: each object gets the other's
    /// tolerance when that is larger.
    ///
    /// Validity §8: the two related entities stand for the same exact entity, and each
    /// tolerance certifies its own deviation from it, so their larger is a bound for both.
    /// Copying it is sound; a measured gap past the sum of the two would refute one of the
    /// certificates, but no gap is measured here.
    fn max_tolerances(k: &Kernel, brep: &mut impl IntersectorBrep<O>, t1: O, t2: O) -> Result<()> {
        let tol1 = brep
            .topology_tolerance(t1)
            .ok_or(dangling("topology handle is unknown"))?;
        let tol2 = brep
            .topology_tolerance(t2)
            .ok_or(dangling("topology handle is unknown"))?;
        if tol1 < tol2 {
            ignore_soft(brep.set_topology_tolerance(k, t1, tol2, true, true))?;
        }
        let tol1 = brep
            .topology_tolerance(t1)
            .ok_or(dangling("topology handle is unknown"))?;
        if tol2 < tol1 {
            ignore_soft(brep.set_topology_tolerance(k, t2, tol1, true, true))?;
        }
        Ok(())
    }

    /// `FixupEndPointClassMates(lPointDim, rPCBrep, rPCOther, cpClassificationCurve)`:
    /// checks two end point classifications that both classify to vertices against the
    /// mate maps. The violation only warns upstream (nothing is changed); the point
    /// dimension and curve are debugging aids. Always `SM_SUCCESS`.
    pub fn fixup_end_point_class_mates(
        &self,
        point_dim: u64,
        pc_brep: &mut PointClassification<O>,
        pc_other: &mut PointClassification<O>,
        classification_curve: Option<O>,
    ) {
        let _ = (point_dim, classification_curve);
        // Point classification types
        let brep_class = pc_brep.point_class();
        let other_class = pc_other.point_class();

        if brep_class != PointClassType::Vertex || other_class != PointClassType::Vertex {
            return;
        }

        // At this point, both classify to vertices.

        // get the ThisBrep Object and its OtherBrep mate
        let brep_object = pc_brep.object();
        let brep_mate = brep_object.and_then(|o| self.other_mate(Some(o)));

        // get the OtherBrep Object and its ThisBrep mate
        let other_object = pc_other.object();
        let other_mate = other_object.and_then(|o| self.brep_mate(Some(o)));

        // when either point classifies to a mated vertex
        // When both Points don't map to one another's mates: an error condition
        // reported with SM_DBG_WARN upstream; nothing is changed (release build).
        let _ = (brep_mate, other_mate);
    }

    /// `FixupMidPointClassMates(lPointDim, rPCBrep, rPCOther, cpClassificationCurve)`:
    /// checks two mid point classifications that classify to mated edges or vertices
    /// against the mate maps; when both classify to edges whose mates are not each
    /// other, both are reset to `SM_PC_UNKNOWN`. The point dimension and curve are
    /// debugging aids. Always `SM_SUCCESS`.
    pub fn fixup_mid_point_class_mates(
        &self,
        point_dim: u64,
        pc_brep: &mut PointClassification<O>,
        pc_other: &mut PointClassification<O>,
        classification_curve: Option<O>,
    ) {
        let _ = (point_dim, classification_curve);
        // Point classification types
        let brep_class = pc_brep.point_class();
        let other_class = pc_other.point_class();

        // get the ThisBrep Object and its OtherBrep mate
        let brep_object = pc_brep.object();
        let brep_mate = brep_object.and_then(|o| self.other_mate(Some(o)));

        // get the OtherBrep Object and its ThisBrep mate
        let other_object = pc_other.object();
        let other_mate = other_object.and_then(|o| self.brep_mate(Some(o)));

        let is_edge_or_vertex =
            |c: PointClassType| c == PointClassType::Vertex || c == PointClassType::Edge;

        // when either point classifies to a mated vertex or edge
        if (is_edge_or_vertex(brep_class) && brep_mate.is_some())
            || (is_edge_or_vertex(other_class) && other_mate.is_some())
        {
            // When both Points don't map to one another's mates.
            // Note, not a problem when the topologies are different,
            // e.g., one classifies to an Edge and the other to a Face. [B279]
            if (other_mate != brep_object || brep_mate != other_object) && brep_class == other_class
            {
                // This is an error condition (SM_DBG_WARN upstream).
                // When both points classify to edges, reset point classifications back to unknown.
                if brep_class == PointClassType::Edge && other_class == PointClassType::Edge {
                    pc_brep.set_class_object(PointClassType::Unknown, None);
                    pc_other.set_class_object(PointClassType::Unknown, None);
                }
            }
        }
    }

    /// `SetSubset(crSubsetGeometry)`: the subset of the other B-rep's geometry objects
    /// to intersect (a surface per face, a curve per edge, a vertex per vertex),
    /// replacing any previous subset; an empty list clears it. Always `SM_SUCCESS`.
    pub fn set_subset(&mut self, subset_geometry: &[O]) {
        set_subset_objects(&mut self.subset, subset_geometry);
    }

    /// Clears both canonical mate maps (`m_pBToO->RemoveAll`,
    /// `m_pOToB->RemoveAll`) without replacing the intersector or its controls.
    /// The operand constructor must have created both maps first.
    pub fn clear_relationships(&mut self) -> Result<()> {
        self.b_to_o
            .as_mut()
            .ok_or(dangling("no mate maps"))?
            .clear();
        self.o_to_b
            .as_mut()
            .ok_or(dangling("no mate maps"))?
            .clear();
        Ok(())
    }

    /// `GetSubset`: the subset, if one was set.
    #[must_use]
    pub const fn subset(&self) -> Option<&BTreeSet<O>> {
        self.subset.as_ref()
    }

    // ---- simple member access --------------------------------------------------------

    /// `GetPrimaryBrep` (`m_pBrep`).
    #[must_use]
    pub const fn primary_brep(&self) -> Option<O> {
        self.brep
    }

    /// `GetOtherBrep` (`m_pOther`).
    #[must_use]
    pub const fn other_brep(&self) -> Option<O> {
        self.other
    }

    /// `GetThisApproxTol3d` (`SM_ASSERT_TOL` only reports).
    #[must_use]
    pub const fn this_approx_tol_3d(&self) -> f64 {
        self.this_approx_tol_3d
    }

    /// `GetThisAngTolRad` (`SM_ASSERT_TOL` only reports).
    #[must_use]
    pub const fn this_ang_tol_rad(&self) -> f64 {
        self.this_ang_tol_rad
    }

    /// `SetPrimaryBrep`.
    pub fn set_primary_brep(&mut self, brep: Option<O>) {
        self.brep = brep;
    }

    /// `SetOtherBrep`.
    pub fn set_other_brep(&mut self, other: Option<O>) {
        self.other = other;
    }

    /// `SetThisApproxTol3d`.
    pub fn set_this_approx_tol_3d(&mut self, this_approx_tol_3d: f64) {
        self.this_approx_tol_3d = this_approx_tol_3d;
    }

    /// `SetThisAngTolRad`.
    pub fn set_this_ang_tol_rad(&mut self, this_ang_tol_rad: f64) {
        self.this_ang_tol_rad = this_ang_tol_rad;
    }

    /// `m_bSwappedOrder`.
    #[must_use]
    pub const fn swapped_order(&self) -> bool {
        self.swapped_order
    }

    /// The proto topology manager (`m_pProtoTopoMgr`), if one is installed.
    #[must_use]
    pub const fn proto_topology_manager(&self) -> Option<&ProtoTopologyManager<O>> {
        self.proto_topo_mgr.as_ref()
    }

    /// Mutable access to the proto topology manager.
    pub fn proto_topology_manager_mut(&mut self) -> Option<&mut ProtoTopologyManager<O>> {
        self.proto_topo_mgr.as_mut()
    }

    /// Installs (or removes) the proto topology manager (made by
    /// `IntersectInsertRelate`, unit `boolean.topology_intersector_p2`).
    pub fn set_proto_topology_manager(&mut self, mgr: Option<ProtoTopologyManager<O>>) {
        self.proto_topo_mgr = mgr;
    }

    // ---- resolving and imprinting the proto topology ----------------------------------

    /// `ResolveIntersections`: resolves every proto vertex, then every proto edge, then
    /// the overlapping proto edges of the manager. Problems in each resolution only
    /// warn upstream. Returns the curve handles deleted. Always `SM_SUCCESS`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a manager (upstream dereferences null);
    /// [`SolidError::Unported`] / [`SolidError::InvalidInput`] from the resolutions.
    pub fn resolve_intersections(
        &mut self,
        k: &Kernel,
        brep: &mut impl IntersectorBrep<O>,
    ) -> Result<Vec<O>> {
        let approx_tol = self.this_approx_tol_3d;
        let mgr = self
            .proto_topo_mgr
            .as_mut()
            .ok_or(dangling("no proto topology manager"))?;
        let mut deleted = Vec::new();

        // Resolve every ProtoVertex
        let pvs = mgr.proto_vertices().to_vec();
        for pv in pvs {
            k.check_cancelled("boolean::topology_intersector::p1::resolve_intersections")?;
            // resolve ProtoVertex; a problem only warns
            ignore_soft(mgr.resolve_proto_vertex(k, brep, pv))?;
        }

        // Resolve every ProtoEdge
        let pes = mgr.proto_edges().to_vec();
        for pe in pes {
            k.check_cancelled("boolean::topology_intersector::p1::resolve_intersections")?;
            if let Some(d) = ignore_soft(mgr.resolve_proto_edge(k, brep, pe))? {
                deleted.extend(d);
            }
        }
        // Not upstream (WR-214): a proto edge from a proto vertex back to itself that can
        // be neither split nor dropped refuses the Boolean, though a proto edge's error
        // only warns here.
        if let Some(refusal) = mgr.take_self_loop_refusal() {
            return Err(refusal);
        }

        // Resolve OverlappingPEs (SE_MSG: the status only warns). Not upstream (#18927): a
        // group that failed part way through its replacement refuses the Boolean.
        let resolved = mgr.resolve_overlapping_proto_edges(k, brep, approx_tol);
        if let Some(refusal) = mgr.take_self_loop_refusal() {
            return Err(refusal);
        }
        if let Some(d) = ignore_soft(resolved)? {
            deleted.extend(d);
        }

        // Not upstream (tangency-labs/solidcraft#30859): where both operands are closed and
        // manifold, their intersection is closed loops, and a piece of a face pair's curve on
        // an edge and in a face that ends where nothing else does is no part of one. Other
        // bodies' curves may end on an open boundary, so there the pieces stay.
        let closed = match (self.brep, self.other) {
            (Some(a), Some(b)) => {
                is_closed_manifold(brep.brep_arena(a)?)? && is_closed_manifold(brep.brep_arena(b)?)?
            }
            _ => false,
        };
        if closed {
            deleted.extend(mgr.drop_loose_edge_in_face_pieces(k)?);
        }

        // all done
        Ok(deleted)
    }

    /// `ImprintIntersections`: imprints every vertex definition of every proto vertex,
    /// then every edge definition of every proto edge (an edge definition that fails to
    /// imprint is removed from its proto edge and deleted), then glues the coincident
    /// B-rep vertices; both B-reps are editable and the context is "doing a Boolean"
    /// meanwhile. Returns the first failing status (`eRetStat`) as the error, after
    /// everything ran, or the curve handles deleted.
    ///
    /// # Errors
    ///
    /// The first failing imprint or glue status; [`SolidError::InvalidInput`] without
    /// a manager or B-reps (upstream dereferences null); [`SolidError::Unported`] /
    /// [`SolidError::InvalidInput`] from the imprints.
    pub fn imprint_intersections(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
    ) -> Result<Vec<O>> {
        let outcome = self.imprint_intersections_reporting_edits(k, brep)?;
        outcome.status.map(|()| outcome.deleted)
    }

    /// [`TopologyIntersector::imprint_intersections`], answering its status
    /// (`eRetStat`) beside the curve handles deleted and whether any failing imprint
    /// may have edited a B-rep ([`ImprintOutcome`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a manager or B-reps;
    /// [`SolidError::Unported`] / [`SolidError::InvalidInput`] from the imprints.
    pub fn imprint_intersections_reporting_edits(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
    ) -> Result<ImprintOutcome<O>> {
        // Don't SER on each imprint: if one fails, keep pushing on.
        let mut ret: Result<()> = Ok(());
        let mut deleted = Vec::new();
        let mut failure_edited = false;

        let this_brep = self.brep.ok_or(dangling("no B-rep"))?;
        let other_brep = self.other.ok_or(dangling("no other B-rep"))?;
        let old_edit1 = brep.set_editing_enabled(this_brep, true)?;
        let old_edit2 = brep.set_editing_enabled(other_brep, true)?;
        let old_doing_boolean = k.context.doing_boolean();
        k.context.set_doing_boolean(true);

        let result = self.imprint_body(k, brep, &mut ret, &mut deleted, &mut failure_edited);

        // SmTemporaryChangeValue destructors
        k.context.set_doing_boolean(old_doing_boolean);
        brep.set_editing_enabled(other_brep, old_edit2)?;
        brep.set_editing_enabled(this_brep, old_edit1)?;

        result?;
        Ok(ImprintOutcome {
            deleted,
            status: ret,
            failure_edited,
        })
    }

    /// The body of [`TopologyIntersector::imprint_intersections`] between the temporary
    /// changes.
    fn imprint_body(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        ret: &mut Result<()>,
        deleted: &mut Vec<O>,
        failure_edited: &mut bool,
    ) -> Result<()> {
        let mgr = self
            .proto_topo_mgr
            .as_mut()
            .ok_or(dangling("no proto topology manager"))?;

        // record the first problem; propagate what cannot be ignored
        let record = |r: Result<()>, ret: &mut Result<()>| -> Result<bool> {
            match r {
                Ok(()) => Ok(true),
                Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => Err(e),
                Err(e) => {
                    if ret.is_ok() {
                        *ret = Err(e);
                    }
                    Ok(false)
                }
            }
        };

        // (#21801) every vertex definition imprinted so far
        let mut imprinted: BTreeSet<VertexDefId> = BTreeSet::new();
        let pvs = mgr.proto_vertices().to_vec();
        for pv in pvs {
            k.check_cancelled("boolean::topology_intersector::p1::imprint_intersections")?;
            // Q: if a PV has more than one VD, do we connect them with a new Edge?
            // A: No: if they're meant to be connected, then there will be a ProtoEdge
            //    indicating that.
            let vds = mgr
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?
                .vertex_definitions()
                .to_vec();
            for vd in vds {
                // (a vertex definition's first step is a B-rep merge)
                imprinted.insert(vd);
                if !record(mgr.imprint_vertex_definition(k, brep, vd), ret)? {
                    *failure_edited = true;
                }
            }
        }

        // Not upstream (#21801): an imprinted vertex that splits an edge splits the edge
        // definitions running across it as well (WR-533, `ProtoTopologyManager::update_edges`),
        // and each split adds a vertex definition at the split point, on whatever each B-rep
        // has there. When that definition joins a proto vertex whose definitions were already
        // imprinted (the vertex being imprinted, or one earlier in the list), or a proto vertex
        // made after the list above was read, it is never imprinted: it has no vertex in either
        // B-rep, so neither part of the split definition finds a final vertex at the split
        // point (`SM_ERR_NULL_POINTER` in `Imprint`) and the curve is missing from the face it
        // lies in. Every definition left over is imprinted in the same way, in list order,
        // until a pass adds none; past `LATE_VERTEX_PASSES` passes the remainder stays as
        // before. It joined its proto vertex after the definitions there were combined, so when
        // one of them is the same point and already imprinted, it is combined with that one
        // and takes its vertices: imprinted as well, it would put a second vertex beside that
        // one's (#20408's collars; `ProtoTopologyManager::combine_with_imprinted`).
        for _ in 0..LATE_VERTEX_PASSES {
            let late: Vec<VertexDefId> = mgr
                .all_vertex_definitions()?
                .into_iter()
                .filter(|vd| !imprinted.contains(vd))
                .collect();
            if late.is_empty() {
                break;
            }
            for vd in late {
                k.check_cancelled("boolean::topology_intersector::p1::imprint_intersections")?;
                if !imprinted.insert(vd) {
                    continue;
                }
                let imprint = match mgr.combine_with_imprinted(k, brep, vd) {
                    Ok(true) => Ok(()),
                    Ok(false) => mgr.imprint_vertex_definition(k, brep, vd),
                    Err(e) => Err(e),
                };
                if !record(imprint, ret)? {
                    *failure_edited = true;
                }
            }
        }

        let pes = mgr.proto_edges().to_vec();
        for pe in pes {
            let mut jj = 0usize;
            while let Some(&ed) = mgr
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?
                .edge_definitions()
                .get(jj)
            {
                k.check_cancelled("boolean::topology_intersector::p1::imprint_intersections")?;
                let (result, edited) = mgr.imprint_edge_definition_reporting_edits(k, brep, ed);
                if record(result, ret)? {
                    jj += 1;
                } else {
                    *failure_edited |= edited;
                    // Delete its curves, which would have been consumed if Imprint() had worked.
                    mgr.proto_edge_mut(pe)
                        .ok_or(dangling("proto edge is deleted"))?
                        .remove_edge_definition(ed)?;
                    deleted.extend(mgr.delete_edge_definition(ed));
                    // jj--: the next definition took this slot
                }
            }
        }

        // Not upstream (WR-306, the SMLib fork's fix): a proto vertex that absorbed a degenerate
        // proto edge (`resolve_proto_edge`) is one vertex for a curve that ran a little way
        // through it, so the edges ending there end on that curve, not on the vertex's
        // point. Fit each such vertex to its edges, as CombineCoincidentVertices does when
        // it squeezes a short edge away. Its two vertices, one in each B-rep, will be
        // related as one, so each tolerance also covers the other's.
        let pvs = mgr.proto_vertices().to_vec();
        for pv in pvs {
            let proto_vertex = mgr
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?;
            if !proto_vertex.absorbed_proto_edge() {
                continue;
            }
            let vds = proto_vertex.vertex_definitions().to_vec();
            for vd in vds {
                let def = mgr
                    .vertex_def(vd)
                    .ok_or(dangling("vertex definition is deleted"))?;
                let vtx = [def.final_vertex(1), def.final_vertex(2)];
                for v in vtx.into_iter().flatten() {
                    if brep.vertex_brep(v)?.is_none() {
                        continue;
                    }
                    // Record the first problem.
                    record(brep.vertex_update_edge_intervals(k, v), ret)?;
                }
                let [Some(v0), Some(v1)] = vtx else {
                    continue;
                };
                let p0 = ClassGeometry::classification_vertex_point(&*brep, v0)
                    .ok_or(dangling("vertex has no point"))?;
                let p1 = ClassGeometry::classification_vertex_point(&*brep, v1)
                    .ok_or(dangling("vertex has no point"))?;
                let apart = p0.distance(p1);
                let tol0 = ProtoBrep::topology_tolerance(&*brep, v0)
                    .ok_or(dangling("vertex has no tolerance"))?;
                let tol1 = ProtoBrep::topology_tolerance(&*brep, v1)
                    .ok_or(dangling("vertex has no tolerance"))?;
                let (raised0, raised1) = (tol1 + 2.0 * apart, tol0 + 2.0 * apart);
                // A raise that is not finite covers nothing: refused, with no size that fits.
                for raised in [raised0, raised1] {
                    if !raised.is_finite() {
                        return Err(Failure::new(
                            OP_ABSORBED_PAIR,
                            BooleanFailure::MergedVertexReaches {
                                needed: raised,
                                fits_below: None,
                            },
                        )
                        .into_error());
                    }
                }
                // A raise whose ball would reach the far vertex of an edge of either
                // vertex (they become one) is refused before either is applied, as the
                // certified gaps' growths below are.
                let entity = |v: O| match ClassGeometry::topology_entity(&*brep, v) {
                    Some((b, EntityRef::Vertex(id))) => Ok((b, id)),
                    _ => Err(dangling("vertex has no B-rep entity")),
                };
                let ((b0, id0), (b1, id1)) = (entity(v0)?, entity(v1)?);
                let growths = absorbed_pair_growths([(b0, id0, raised0), (b1, id1, raised1)])?;
                if let Some((_, needed, fits_below)) = first_reaching(&growths) {
                    return Err(Failure::new(
                        OP_ABSORBED_PAIR,
                        BooleanFailure::MergedVertexReaches { needed, fits_below },
                    )
                    .into_error());
                }
                // Will set it only if larger.
                brep.set_topology_tolerance(k, v0, raised0, true, true)?;
                brep.set_topology_tolerance(k, v1, raised1, true, true)?;
            }
        }

        // WR-619 (not upstream): a vertex whose collapsed speck definition was skipped at imprint
        // stands in for that speck's span, so grow its tolerance to twice the gained gap
        // (`AssertValid` tests 0-3 check half the vertex tolerance), covering any shift the
        // WR-306 edge-interval fit above made.
        let gain = crate::geom::tol::gap_gain(k);
        let skipped = mgr.skipped_speck_vertices().to_vec();
        for (v, imprint_gap, p0, p1) in skipped {
            if brep.vertex_brep(v)?.is_none() {
                continue;
            }
            let cur_gap = ClassGeometry::classification_vertex_point(&*brep, v)
                .map_or(0.0, |vp| max2(vp.distance(p0), vp.distance(p1)));
            let gap = max2(imprint_gap, cur_gap);
            let min_tol = zone_tol3d(k, 2.0 * gain * gap);
            brep.set_topology_tolerance(k, v, min_tol, true, true)?;
        }

        // At this point, there might be coincident Vertices and Edges in the Breps.
        // The rest of ManifoldBoolean() expects coincident Vertices to be glued
        // (although not coincident Edges).  So do that.  [Offset demo 2]
        // (m_pTI's GetOtherMate / RemoveRelationship: the maps are moved out while the
        // intersector's own manager runs)
        let mut mates = super::p2::MapMates {
            b_to_o: self.b_to_o.take(),
            o_to_b: self.o_to_b.take(),
        };
        let glued = mgr.glue_coincident_brep_vertices(k, brep, &mut mates);
        self.b_to_o = mates.b_to_o;
        self.o_to_b = mates.o_to_b;
        match glued {
            Ok(d) => deleted.extend(d),
            Err(e) => {
                // A failing glue does not count as an edit that stops the boolean:
                // upstream goes on, and at the failing glues the fixtures reach the
                // port's B-reps are in the same state as upstream's (UB-242 addendum
                // 2026-10-31, glue failure).
                record(Err(e), ret)?;
            }
        }

        // Not upstream: each vertex a vertex definition made stands for every point its
        // proto vertex took for one (docs/booleans.md, "What a vertex stands for"), so it
        // covers the gaps the construction left between it and the curve ends and planes
        // incident to it or to the other operand's vertex of the definition (the merge
        // makes the two one, at either point; WR-306's fit covers its mate the same way).
        // Each gap is a distance between two computed points, or from a point to a plane,
        // exact to rounding (`docs/validity-and-tolerances.md` §8, a construction's
        // bound). The vertex's tolerance grows to twice its largest gap (`AssertValid`
        // checks half of it), and only while its ball stays clear of the far vertex of
        // each of its edges, at that vertex's grown tolerance when it grows too.
        //
        // An exactly placed definition (both source objects a vertex, a line edge or a
        // plane face) took one point for exactly placed points within their summed
        // tolerances (`EXACT_TOL_FACTOR`), so the gap is all there is to cover: its edges
        // grow to their own curve ends' gaps too, and a ball that would reach a far vertex
        // is refused before any growth is applied. Any other definition's vertex is given
        // its cover where the ball stays clear, and keeps its tolerance where it does not:
        // the points its proto vertex holds may lie as far apart as their uncertainty
        // regions reach (two crossings of one grazing edge), and an edge that ends at
        // another of them is not at this vertex for a tolerance to say so.
        let mut definitions: Vec<(bool, Vec<O>)> = Vec::new();
        let pvs = mgr.proto_vertices().to_vec();
        for pv in pvs {
            let Some(proto_vertex) = mgr.proto_vertex(pv) else {
                continue;
            };
            for &vd in proto_vertex.vertex_definitions() {
                let Some(def) = mgr.vertex_def(vd) else {
                    continue;
                };
                let exact = exactly_placed(&*brep, def.src_topo(1))
                    && exactly_placed(&*brep, def.src_topo(2));
                let mut finals = Vec::new();
                for v in [def.final_vertex(1), def.final_vertex(2)]
                    .into_iter()
                    .flatten()
                {
                    if brep.vertex_brep(v)?.is_some() {
                        finals.push(v);
                    }
                }
                definitions.push((exact, finals));
            }
        }
        // the vertices each vertex becomes one with, itself among them
        let mut merged_with: BTreeMap<O, Vec<O>> = BTreeMap::new();
        for (_, finals) in &definitions {
            for &v in finals {
                let group = merged_with.entry(v).or_insert_with(|| vec![v]);
                for &m in finals {
                    if !group.contains(&m) {
                        group.push(m);
                    }
                }
            }
        }
        let mut certified = certify_definitions(k, &*brep, &definitions, &merged_with)?;
        // Not upstream: a merged vertex sits at one of the points it stands for, so its ball
        // covers the whole gap to the farthest curve end and can reach a neighbour that a
        // vertex at the middle of those ends would clear. Before refusing, the vertices of
        // each exact definition are moved to that middle and certified again there
        // (`centre_exact_definitions`); if that does not clear every ball, they go back.
        if certified.reaching.is_some() {
            let moved = centre_exact_definitions(k, brep, &definitions)?;
            if !moved.is_empty() {
                let again = certify_definitions(k, &*brep, &definitions, &merged_with);
                match again {
                    Ok(mut again) if again.reaching.is_none() => {
                        // every moved vertex is judged at its new point, with its final
                        // tolerance, whether or not it grows: a ball that stays its size but
                        // moved can reach a far vertex it cleared before
                        let checked = moved_growths(&*brep, &moved, &merged_with, &again)?;
                        again.growths.extend(checked);
                        again.reaching = first_reaching(&again.growths);
                        if again.reaching.is_none() {
                            certified = again;
                        } else {
                            restore_moved(k, brep, &moved)?;
                        }
                    }
                    again => {
                        restore_moved(k, brep, &moved)?;
                        again?;
                    }
                }
            }
        }
        let Certified {
            grow: certified_grow,
            growths,
            covers,
            reaching,
        } = certified;
        if let Some((_, needed, fits_below)) = reaching {
            return Err(Failure::new(
                OP_CERTIFIED_GAPS,
                BooleanFailure::MergedVertexReaches { needed, fits_below },
            )
            .into_error());
        }
        let mut grow = certified_grow;
        grow.extend(covers_staying_clear(&growths, &covers));
        for (o, tolerance) in grow {
            brep.set_topology_tolerance(k, o, tolerance, true, true)?;
        }

        Ok(())
    }

    // ---- the six internal-use methods -----------------------------------------------------

    /// `VertexFaceIntersect(rVerts, rFaces, ..)`: for each vertex of `verts`, imprints
    /// it into each face of `faces` it lies on (a new vertex loop in the face, glued
    /// to the vertex, whose position becomes the midpoint); such vertices are set to
    /// null in `verts` and listed as processed. `making_manifold_solid` is `NotUsed`.
    ///
    /// # Errors
    ///
    /// Unless `ignore_problems`, a failing imprint or a vertex without B-rep (`SER`);
    /// [`SolidError::Unported`] for the imprints (`SmBrep::MakeVertexLoop`,
    /// `GlueVertices`); [`SolidError::InvalidInput`] for null handles upstream
    /// dereferences.
    pub fn vertex_face_intersect(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        verts: &mut [Option<O>],
        faces: &[Option<O>],
        making_manifold_solid: bool,
        ignore_problems: bool,
    ) -> Result<VertexFaceIntersect<O>> {
        let _ = making_manifold_solid;
        // Init outputs.
        let mut out = VertexFaceIntersect {
            processed_verts: Vec::new(),
            processed_faces: Vec::new(),
            max_vertex_gap: 0.0,
            min_unstitched_vert_gap: BIG_DOUBLE,
        };

        // Locals.
        let num_verts = verts.len();
        if num_verts < 1 {
            return Ok(out);
        }
        let num_faces = faces.len();
        if num_faces < 1 {
            return Ok(out);
        }

        // For each vertex in the list, look for close faces.
        for ii in 0..num_verts {
            let Some(v) = verts.get(ii).copied().flatten() else {
                continue;
            };

            let pv_point = brep.vertex_point(v)?;

            // Find all faces close to this vertex (the bounding box is computed and
            // unused upstream).
            let v_tol = brep
                .topology_tolerance(v)
                .ok_or(dangling("vertex handle is unknown"))?;
            let mut v_bbox = Extent3d::from_points(pv_point, pv_point);
            v_bbox.expand_absolute(v_tol);
            for &face in faces {
                let Some(face) = face else {
                    continue;
                };

                // (the vertex tolerance is re-read: UpdateObjectTolerance below may have
                // raised it for an earlier face)
                let v_tol_now = brep
                    .topology_tolerance(v)
                    .ok_or(dangling("vertex handle is unknown"))?;
                let this_tol = max2(v_tol_now, self.this_approx_tol_3d);

                let imprint = match test_and_imprint_face(k, brep, face, pv_point, this_tol) {
                    Ok(r) => r,
                    Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => {
                        return Err(e)
                    }
                    Err(e) => {
                        if ignore_problems {
                            continue;
                        }
                        return Err(e);
                    }
                };
                let dist_to_face = imprint.dist_to_face;

                // when imprint created a new vertex
                if let Some(new_vertex) = imprint.new_vertex {
                    // Glue the new vertex to pV, and switch lists.
                    // (a vertex without B-rep: skipped with bIgnoreProblems, dereferenced
                    // otherwise)
                    let Some(v_brep) = brep.vertex_brep(v)? else {
                        if ignore_problems {
                            continue;
                        }
                        return Err(dangling("vertex without B-rep"));
                    };

                    // First set the position of the surviving vertex to be
                    // the midpoint of the two ... this should help to keep tolerances
                    // from growing excessively. Not upstream (#29959): keep a pole
                    // vertex on its surface pole so it does not expose a missing seam
                    // stub (`SmFace::Test #31`).
                    let target = glued_vertex_point(k, brep, v, new_vertex)?;
                    brep.set_vertex_point(k, v, target)?;

                    brep.glue_vertices(k, v_brep, v, new_vertex, None)?;
                    add_unique(&mut out.processed_verts, v);
                    if let Some(slot) = verts.get_mut(ii) {
                        *slot = None;
                    }

                    add_unique(&mut out.processed_faces, face);

                    // Set max distance.
                    out.max_vertex_gap = max2(out.max_vertex_gap, dist_to_face);

                    let face_tol = brep
                        .topology_tolerance(face)
                        .ok_or(dangling("face handle is unknown"))?;
                    // read before the vertex grows, so the face's bound is the pair's sum
                    let vertex_tol = brep
                        .topology_tolerance(v)
                        .ok_or(dangling("vertex handle is unknown"))?;
                    tolerance_updated(
                        dist_to_face,
                        brep.update_object_tolerance(k, v, dist_to_face, 0.0, false, face_tol),
                    )?;
                    tolerance_updated(
                        dist_to_face,
                        brep.update_object_tolerance(k, face, dist_to_face, 0.0, false, vertex_tol),
                    )?;
                } else {
                    // Set min distance, if it didn't split due to being
                    // too far away (as opposed to being at a vertex).
                    if imprint.reason == Reason::FarFromGeom {
                        out.min_unstitched_vert_gap =
                            min2(out.min_unstitched_vert_gap, dist_to_face);
                    }
                }
            } // end for all close faces to pV
        } // end loop on unprocessed vertices

        Ok(out)
    }

    /// `EdgeFaceIntersect(rEdges, rFaces, ..)`: intersects each edge of `edges` with
    /// each face of `faces` it is not connected to (bounding boxes permitting); every
    /// single-point intersection interior to both is collected first, then imprinted:
    /// a vertex loop in the face and a split of the edge (or its existing vertex when
    /// the parameter is at an end), glued together at their midpoint.
    /// `making_manifold_solid` is `NotUsed`.
    ///
    /// # Errors
    ///
    /// Unless `ignore_problems`, a failing vertex loop or edge split (`SER`); those of
    /// the geometry queries; [`SolidError::Unported`] from the adapter's face bounding box
    /// and the stubs after it (`gen0011` defers at `SmBrep::CalculateBoundingBox`,
    /// `query.brep`; six cases at `SmFace::GetUpwardLoopuses`, `topology.face_p4`),
    /// `SmFace::CalculateUVDomainFromUVTrimCurves`'s
    /// `CreateUVTrimCurves`, `SmSurface::GlobalCurveIntersect` and the B-rep edits;
    /// [`SolidError::InvalidInput`] for null handles upstream dereferences.
    #[allow(clippy::too_many_lines)]
    pub fn edge_face_intersect(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        edges: &[Option<O>],
        faces: &[Option<O>],
        making_manifold_solid: bool,
        ignore_problems: bool,
    ) -> Result<EdgeFaceIntersect<O>> {
        let _ = making_manifold_solid;
        // Init outputs.
        let mut out = EdgeFaceIntersect {
            new_verts: Vec::new(),
            split_edges: Vec::new(),
            new_edges: Vec::new(),
            processed_faces: Vec::new(),
            max_vertex_gap: 0.0,
            min_unstitched_vert_gap: BIG_DOUBLE,
        };

        // Locals.
        if edges.is_empty() {
            return Ok(out);
        }
        if faces.is_empty() {
            return Ok(out);
        }
        let mut reason = Reason::NoReason;

        // A complication: if more than one intersection, then after the
        // first split, the next intersection could be in either of the
        // split edges.  So we have to look at all of them.
        let mut edges_split_from_this: Vec<O> = Vec::new();

        // Collect all intersections first, then process them afterwards, in these
        // arrays, which will all be kept in sync:
        let mut s_edges: Vec<O> = Vec::new();
        let mut s_faces: Vec<O> = Vec::new();
        let mut s_edge_params: Vec<f64> = Vec::new();
        let mut s_face_params: Vec<Point2> = Vec::new();

        // For each edge in the list, look for nearby faces.
        for &edge in edges {
            // SmTol::GetZoneTol3d(pEdge) is read before the null check upstream
            let Some(edge) = edge else {
                continue;
            };
            let edge_zone_tol_3d = brep
                .topology_tolerance(edge)
                .ok_or(dangling("edge handle is unknown"))?;
            let edge_curve = brep
                .edge_curve(edge)
                .ok_or(dangling("edge handle is unknown"))?;
            let edge_domain = brep
                .edge_interval(edge)
                .ok_or(dangling("edge handle is unknown"))?;

            // We will skip faces and edges that are already connected.
            let this_edges_faces = brep.edge_faces(edge)?;

            // Find all input faces close to this edge.
            let mut e_bbox = brep.edge_bounding_box(k, edge)?;
            e_bbox.expand_absolute(edge_zone_tol_3d);
            // (upstream declares sFBBox with sEBBox, so a failed CalculateBoundingBox keeps
            // the previous face's box; fork e7ebc8d passes the failure on: `SER`)
            for &face in faces {
                let Some(face) = face else {
                    continue;
                };
                let face_zone_tol_3d = brep
                    .topology_tolerance(face)
                    .ok_or(dangling("face handle is unknown"))?;

                // If face and edge are already connected, skip it.
                if contains(&this_edges_faces, &face) {
                    continue;
                }

                // BBox check.
                let f_bbox = brep.face_calculate_bounding_box(k, face, false)?;
                if e_bbox.are_disjoint(&f_bbox, face_zone_tol_3d) {
                    continue;
                }

                let this_tol = max2(edge_zone_tol_3d, self.this_approx_tol_3d);

                let surf = brep
                    .face_surface(face)
                    .ok_or(dangling("face handle is unknown"))?
                    .ok_or(dangling("face without surface"))?;
                let mut face_domain = brep
                    .face_uv_domain(face)
                    .ok_or(dangling("face handle is unknown"))?;

                // If possible, reduce the surface domain.
                // This can save a lot of work; e.g., two halves of a cylinder.
                if let Some(d) = face_uv_domain_from_uv_trim_curves(k, brep, face)? {
                    face_domain = d;
                }

                // (the edge's curve is dereferenced here, after the connected-face and box
                // filters)
                let curve = edge_curve.ok_or(dangling("edge without curve"))?;
                let solutions = surface_global_curve_intersect(
                    k,
                    brep,
                    surf,
                    &face_domain,
                    curve,
                    &edge_domain,
                    this_tol,
                )?;

                let num_sols = solutions.len();

                // If the edge is coincident with the face, it will return several solutions.
                // That is not what we're looking for.
                if num_sols > 3 {
                    continue;
                }

                for sol in solutions.as_slice() {
                    // Don't deal with range solutions.
                    if sol.solution_type != SolutionType::SingleValue {
                        continue;
                    }

                    // Check interior to both Edge and Face.
                    let t = sol.start.param(0)?;

                    // Check interior of Edge (the status is not checked upstream; bInterior
                    // is FALSE on trouble)
                    let mut interior =
                        ignore_soft(check_interior_edge(k, brep, edge, t, this_tol))?
                            .unwrap_or(false);

                    if !interior {
                        reason = Reason::CloseToBoundary;
                    }

                    // Check the face (if this intersection is interior to the edge).
                    // Note, it will presumably not be close to a vertex or an edge of the face.
                    let uv = Point2::new(sol.start.param(1)?, sol.start.param(2)?);

                    if interior {
                        // this tol is unlikely to be correct - check it
                        let mut point_class = PointClassification::new(face_zone_tol_3d);
                        brep.face_point_classify(k, face, uv, &mut point_class)?;

                        match point_class.point_class() {
                            PointClassType::Unknown => {
                                interior = false;
                                reason = Reason::FarFromGeom;
                            }
                            PointClassType::Edge | PointClassType::Vertex => {
                                interior = false;
                                reason = Reason::CloseToBoundary;
                            }
                            PointClassType::Face => {}
                            _ => {
                                // SM_ASSERT(FALSE)
                                interior = false;
                                reason = Reason::CloseToBoundary;
                            }
                        }
                    }

                    if interior {
                        // Intersection is interior to both edge and face.
                        // Save the intersection info.
                        s_edges.push(edge);
                        s_faces.push(face);
                        s_edge_params.push(t);
                        s_face_params.push(uv);
                    }
                } // end for all intersection solutions
            } // end for all nearby faces to pEdge
        } // end loop on input edges

        // Now process each intersection found.
        let num_ints = s_edges.len();

        for ii in 0..num_ints {
            let mut edge = *s_edges
                .get(ii)
                .ok_or(dangling("intersection lists differ"))?;
            let face = *s_faces
                .get(ii)
                .ok_or(dangling("intersection lists differ"))?;
            let param = *s_edge_params
                .get(ii)
                .ok_or(dangling("intersection lists differ"))?;
            let uv = *s_face_params
                .get(ii)
                .ok_or(dangling("intersection lists differ"))?;

            let curve = brep
                .edge_curve(edge)
                .ok_or(dangling("edge handle is unknown"))?
                .ok_or(dangling("edge without curve"))?;
            let surf = brep
                .face_surface(face)
                .ok_or(dangling("face handle is unknown"))?
                .ok_or(dangling("face without surface"))?;
            let f_brep = brep
                .face_brep(face)?
                .ok_or(dangling("face without B-rep"))?;

            // Find the point -- make sure they're the same. Can err if pEdge was edited by prior loop iteration
            let mut edge_pt = eval_curve_point(k, brep, curve, param)?;
            // (the status is ignored upstream: UNDEF on failure)
            let face_pt = brep
                .surface(surf)
                .ok_or(dangling("surface handle cannot be resolved"))?
                .evaluate_point(k, uv)?;

            let face_tol = brep
                .topology_tolerance(face)
                .ok_or(dangling("face handle is unknown"))?;
            let edge_tol = brep
                .topology_tolerance(edge)
                .ok_or(dangling("edge handle is unknown"))?;
            let mut this_tol = max2(face_tol, self.this_approx_tol_3d);
            this_tol = max2(edge_tol, this_tol);
            let mut this_deviation = edge_pt.distance(face_pt);

            if this_deviation > this_tol {
                // Try to find the edge that had the intersection in rNewEdges
                for &this_edge in &out.new_edges {
                    let this_edge = this_edge.ok_or(dangling("null edge in rNewEdges"))?;
                    let c = brep
                        .edge_curve(this_edge)
                        .ok_or(dangling("edge handle is unknown"))?
                        .ok_or(dangling("edge without curve"))?;
                    edge_pt = eval_curve_point(k, brep, c, param)?;

                    let new_deviation = edge_pt.distance(face_pt);

                    if new_deviation < this_deviation {
                        this_deviation = new_deviation;
                        edge = this_edge;
                    }
                }
            }

            // Now do all the topology:
            // 1: create a new vtx in the Face
            // 2: chk each edge for param being interior
            // 3: if interior, split edge, add new edge to list -- get new vertex
            //    else get vertex
            // 4: glue verts.

            edges_split_from_this.clear();
            edges_split_from_this.push(edge);

            // Create a new Vertex in the Face.
            let new_face_vtx = match brep
                .make_vertex_loop(f_brep, face, face_pt)
                .map(|(l, v)| (l, Some(v)))
            {
                Ok((_loop, v)) => v,
                Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => {
                    return Err(e)
                }
                Err(e) => {
                    // SM_ASSERT(FALSE)
                    if ignore_problems {
                        continue;
                    }
                    return Err(e);
                }
            };

            add_unique(&mut out.processed_faces, face);

            let check_gaps = this_deviation > this_tol / 4.0;
            // (UpdateObjectTolerance of a null topology returns SM_SUCCESS)
            // the vertex made in the face inherits the face's tolerance; the edge is the
            // other input of the measured gap, so together they bound its growth (§8)
            let edge_tol = brep
                .topology_tolerance(edge)
                .ok_or(dangling("edge handle is unknown"))?;
            if let Some(fv) = new_face_vtx {
                tolerance_updated(
                    this_deviation,
                    brep.update_object_tolerance(k, fv, this_deviation, 0.0, check_gaps, edge_tol),
                )?;
            }
            tolerance_updated(
                this_deviation,
                brep.update_object_tolerance(k, face, this_deviation, 0.0, false, edge_tol),
            )?;

            // Check interior of Edge -- all edges in sEdgesSplitFromThis.
            let mut interior = false;
            let mut this_split_edge = edge;
            for &split_edge in &edges_split_from_this {
                this_split_edge = split_edge;
                interior = ignore_soft(check_interior_edge(
                    k,
                    brep,
                    this_split_edge,
                    param,
                    this_tol,
                ))?
                .unwrap_or(false);
                if interior {
                    break;
                }
            }

            let new_edge_vtx: Option<O> = if interior {
                // Intersection is interior to pThisSplitEdge.
                // Split the edge with a new vertex.
                let e_brep = brep
                    .edge_brep_handle(this_split_edge)?
                    .ok_or(dangling("edge without B-rep"))?;
                let (e1, e2, v) = match brep
                    .make_vertex_split_edge(k, e_brep, this_split_edge, param)
                    .map(|(e1, e2, v)| (Some(e1), Some(e2), Some(v)))
                {
                    Ok(r) => r,
                    Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => {
                        return Err(e)
                    }
                    Err(e) => {
                        // SM_ASSERT(FALSE)
                        if ignore_problems {
                            continue;
                        }
                        return Err(e);
                    }
                };
                out.new_verts.push(v); // We'll keep this vertex.

                let new_edge = if Some(this_split_edge) == e1 { e2 } else { e1 };

                // Add to the output lists.
                add_unique(&mut out.split_edges, edge); // pEdge: only input edges on this list.
                add_unique(&mut out.new_edges, new_edge);

                // Also add it to our working edge list.
                // (a null pNewEdge is never read from it: the list is only read in the
                // else branch below and is reset for the next intersection)
                if let Some(new_edge) = new_edge {
                    edges_split_from_this.push(new_edge);
                }

                // (pThisSplitEdge->GetTolerance() is read for each call: pE1 is usually the
                // split edge itself, which the first call may have raised; a null topology
                // makes UpdateObjectTolerance return SM_SUCCESS)
                let split_tol = brep
                    .topology_tolerance(this_split_edge)
                    .ok_or(dangling("edge handle is unknown"))?;
                let face_tol = brep
                    .topology_tolerance(face)
                    .ok_or(dangling("face handle is unknown"))?;
                if let Some(e1) = e1 {
                    tolerance_updated(
                        this_deviation,
                        brep.update_object_tolerance(
                            k,
                            e1,
                            this_deviation,
                            split_tol,
                            false,
                            face_tol,
                        ),
                    )?;
                }
                let split_tol = brep
                    .topology_tolerance(this_split_edge)
                    .ok_or(dangling("edge handle is unknown"))?;
                if let Some(e2) = e2 {
                    tolerance_updated(
                        this_deviation,
                        brep.update_object_tolerance(
                            k,
                            e2,
                            this_deviation,
                            split_tol,
                            false,
                            face_tol,
                        ),
                    )?;
                }
                if let Some(v) = v {
                    // the split vertex inherits the split edge's tolerance
                    // (`make_vertex_split_edge`); the face is the other input (§8)
                    tolerance_updated(
                        this_deviation,
                        brep.update_object_tolerance(
                            k,
                            v,
                            this_deviation,
                            0.0,
                            check_gaps,
                            face_tol,
                        ),
                    )?;
                }
                v
            } else {
                // Hit an existing vertex.  (Probably coincident Faces.)
                // Glue that vertex to the Face Vertex we just created.
                // Find that vertex: search params of boundaries of Edges in sEdgesSplitFromThis list.
                let mut found: Option<O> = None;

                // (pNewFaceVtx is dereferenced in the first pass of the loop, which always
                // runs: the list holds pEdge)
                let new_face_pt =
                    brep.vertex_point(new_face_vtx.ok_or(dangling("null pNewFaceVtx"))?)?;
                let num_split = edges_split_from_this.len();
                for (jj, &this_e) in edges_split_from_this.iter().enumerate() {
                    let vtx = brep
                        .edge_start_vertex(this_e)?
                        .ok_or(dangling("edge without start vertex"))?;
                    let vtx_pt = brep.vertex_point(vtx)?;
                    if vtx_pt.closer_than(this_tol, new_face_pt) {
                        found = Some(vtx);
                        break;
                    }

                    // Check top of domain for last piece.
                    if jj + 1 == num_split {
                        let vtx = brep
                            .edge_other_vertex(this_e, Some(vtx))?
                            .ok_or(dangling("edge without end vertex"))?;
                        let vtx_pt = brep.vertex_point(vtx)?;
                        if vtx_pt.closer_than(this_tol, new_face_pt) {
                            found = Some(vtx);
                            break;
                        }
                    }
                } // end for each edge split from pEdge
                found
            }; // end if-else edge param was interior

            // State: we have pNewFaceVtx and pNewEdgeVtx.
            // Glue them together (if indeed they both exist).
            if let (Some(ev), Some(fv)) = (new_edge_vtx, new_face_vtx) {
                // First set the position of the surviving vertex to be
                // the midpoint of the two ... this should help to keep tolerances
                // from growing excessively. Not upstream (#29959): keep a pole
                // vertex on its surface pole.
                let target = glued_vertex_point(k, brep, ev, fv)?;
                brep.set_vertex_point(k, ev, target)?;

                brep.glue_vertices(k, f_brep, ev, fv, None)?;

                // Set max distance.
                out.max_vertex_gap = max2(out.max_vertex_gap, this_deviation);

                let face_tol = brep
                    .topology_tolerance(face)
                    .ok_or(dangling("face handle is unknown"))?;
                // the vertex stands for the point on the edge and the face for the same
                // exact intersection; its own tolerance (at least its edge's, invariant 5)
                // and the face's are the gap's two certificates (§8)
                tolerance_updated(
                    this_deviation,
                    brep.update_object_tolerance(k, ev, this_deviation, 0.0, check_gaps, face_tol),
                )?;
            } else {
                // Set min distance, if it didn't split due to being
                // too far away (as opposed to being at a vertex).
                if reason == Reason::FarFromGeom {
                    out.min_unstitched_vert_gap = min2(out.min_unstitched_vert_gap, this_deviation);
                }
            }
        } // end for all intersection found

        Ok(out)
    }

    /// `FaceFaceIntersect(rInputVerts, rFaceList1, rFaceList2, ..)`: intersects each
    /// face of `face_list1` with each face of `face_list2` that shares two of
    /// `input_verts` with it or when either face is closed (coincident faces, found
    /// through common edges, are skipped), and imprints each intersection interval
    /// that classifies to both faces as a new edge in each face (the faces are split as
    /// needed and the two edges glued). The working copies of `face_list1` and
    /// `face_list2` grow with the faces split off (the inputs are declared in/out
    /// upstream but never written); past [`MAX_FACE_LIST`] faces the function fails
    /// (`SM_ERR`; a bound of the port). `ignore_problems` is `NotUsed`.
    ///
    /// # Errors
    ///
    /// [`SolidError::Unported`] for `SmFace::GetVertices` / `GetEdges`
    /// (`topology.face_p4`), `SmSurface::CoincidenceCheck`, `SmFace::FaceIntersect`,
    /// `Point3DClassify` and the B-rep edits; [`SolidError::InvalidInput`] for null
    /// handles upstream dereferences; those of the surface queries.
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    pub fn face_face_intersect(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        input_verts: &[O],
        face_list1: &[O],
        face_list2: &[O],
        ignore_problems: bool,
        do_region_nesting: bool,
    ) -> Result<FaceFaceIntersect<O>> {
        let _ = ignore_problems;
        // Init outputs
        let mut out = FaceFaceIntersect {
            processed_faces: Vec::new(),
            new_faces: Vec::new(),
            new_edges: Vec::new(),
            max_gap: 0.0,
            min_unstitched: BIG_DOUBLE,
        };

        // Locals (sFaces1 / sFaces2 are copies of the input lists; the inputs are
        // declared in/out but never written upstream)
        let mut faces1: Vec<O> = face_list1.to_vec();
        let mut faces2: Vec<O> = face_list2.to_vec();
        let this_brep = self.brep.ok_or(dangling("no B-rep"))?;

        // Compare each face in rFaceList1 with each face in rFaceList2
        // Filtering out those that don't share multiple vertices
        let mut ii = 0usize;
        while ii < faces1.len() {
            // Loop locals
            let face1 = *faces1.get(ii).ok_or(dangling("face list changed"))?;
            let surf1 = brep
                .face_surface(face1)
                .ok_or(dangling("face handle is unknown"))?
                .ok_or(dangling("face without surface"))?;
            let uv1 = brep
                .face_uv_domain(face1)
                .ok_or(dangling("face handle is unknown"))?;
            let v1s = brep.face_vertices(face1)?;
            let intersect_f1 = Self::surface_is_closed(k, brep, surf1, &uv1)?;

            let mut jj = 0usize;
            while jj < faces2.len() {
                // Loop locals
                let face2 = *faces2.get(jj).ok_or(dangling("face list changed"))?;
                let surf2 = brep
                    .face_surface(face2)
                    .ok_or(dangling("face handle is unknown"))?
                    .ok_or(dangling("face without surface"))?;
                let uv2 = brep
                    .face_uv_domain(face2)
                    .ok_or(dangling("face handle is unknown"))?;
                let v2s = brep.face_vertices(face2)?;
                let intersect_f2 = Self::surface_is_closed(k, brep, surf2, &uv2)?;

                // Do these 2 faces share 2 or more common vertices?
                let common_vs = find_common_elements(&v1s, &v2s);
                let common_vs = find_common_elements(&common_vs, input_verts);
                let share_input_vs = common_vs.len() > 1;

                // Only intersect faces that share 2 rInputVerts or have only 1 vertex
                if !intersect_f1 && !intersect_f2 && !share_input_vs {
                    jj += 1;
                    continue;
                }

                // We do not handle coincident edges here
                let face1_edges = brep.face_edges(face1)?;
                let face2_edges = brep.face_edges(face2)?;
                let common_edges = find_common_elements(&face1_edges, &face2_edges);

                // In the SmMerge::MergeAddedTopology routine, by now all coincident edges should have common edges
                let mut are_coincident = false;
                if !common_edges.is_empty() {
                    // (upstream passes the angle tolerance as the 3D tolerance and ignores the
                    // status, leaving bAreCoincident FALSE; passed on here, WR-658)
                    let (coincident, _max_dist) = surface_coincidence_check(
                        k,
                        brep,
                        surf1,
                        surf2,
                        self.this_ang_tol_rad,
                        false,
                    )?;
                    are_coincident = coincident;
                    if are_coincident {
                        jj += 1;
                        continue;
                    }
                }

                // If we arrive here, we are ready to intersect the faces
                let ang_tol_deg = 180.0 / PI * self.this_ang_tol_rad;
                // (upstream ignores the status: on failure the output arrays stay empty;
                // passed on here, WR-658)
                let mut fi = brep.face_intersect(
                    k,
                    face1,
                    face2,
                    self.this_approx_tol_3d,
                    ang_tol_deg,
                    FaceIntersectWants::default(),
                    Some(are_coincident),
                )?;
                let _ = (&fi.curves_3d, &fi.cc_curves); // deleted by SmObjsDelete

                // In this loop we imprint each intersection as an edge (upstream indexes
                // sjjCC by the size of siiCC: a shorter sjjCC is read out of bounds)
                if fi.cc2.len() < fi.cc1.len() {
                    return Err(dangling(
                        "second classification list shorter than the first",
                    ));
                }
                let num_cc = fi.cc1.len();
                for kk in 0..num_cc {
                    {
                        let cc1 = fi
                            .cc1
                            .get_mut(kk)
                            .ok_or(dangling("classification lists differ"))?;
                        cc1.set_point_class_parameters_mut(k, brep, true)?;
                        let cc2 = fi
                            .cc2
                            .get_mut(kk)
                            .ok_or(dangling("classification lists differ"))?;
                        cc2.set_point_class_parameters_mut(k, brep, true)?;
                    }

                    // For each interval in the classification
                    let num_ivls = fi.cc1.get(kk).map_or(0, CurveClassification::size);
                    for ll in 0..num_ivls {
                        let (ci1, ci2) = {
                            let cc1 = fi
                                .cc1
                                .get(kk)
                                .ok_or(dangling("classification lists differ"))?;
                            let cc2 = fi
                                .cc2
                                .get(kk)
                                .ok_or(dangling("classification lists differ"))?;
                            (*cc1.at(ll)?, *cc2.at(ll)?)
                        };
                        let mut ci1 = ci1;
                        let mut ci2 = ci2;

                        // Have to imprint edges on faces
                        if ci1.mid.point_class() != PointClassType::Face
                            || ci2.mid.point_class() != PointClassType::Face
                        {
                            continue;
                        }

                        // the start of the interval
                        if ci1.start.point_class() == PointClassType::Face
                            && ci2.start.point_class() == PointClassType::Face
                        {
                            self.imprint_interval_end(
                                k,
                                brep,
                                this_brep,
                                &mut ci1.start,
                                &mut ci2.start,
                                &ci1.mid,
                                &ci2.mid,
                            )?;
                        } else if ci1.start.point_class() != PointClassType::Vertex
                            || ci2.start.point_class() != PointClassType::Vertex
                        {
                            // SE_MSG(SM_ERR, "Missing vertices should have been imprinted already")
                            Self::store_interval(&mut fi, kk, ll, &ci1, &ci2)?;
                            continue;
                        }

                        // the end of the interval
                        if ci1.end.point_class() == PointClassType::Face
                            && ci2.end.point_class() == PointClassType::Face
                        {
                            self.imprint_interval_end(
                                k,
                                brep,
                                this_brep,
                                &mut ci1.end,
                                &mut ci2.end,
                                &ci1.mid,
                                &ci2.mid,
                            )?;
                        } else if ci1.end.point_class() != PointClassType::Vertex
                            || ci2.end.point_class() != PointClassType::Vertex
                        {
                            // SE_MSG(SM_ERR, "Missing vertices should have been imprinted already")
                            Self::store_interval(&mut fi, kk, ll, &ci1, &ci2)?;
                            continue;
                        }

                        // (upstream classifies the array elements in place: write the
                        // imprinted ends back before the split updates re-classify them)
                        Self::store_interval(&mut fi, kk, ll, &ci1, &ci2)?;

                        // Make an edge in the first face
                        let new_edge1 = {
                            let cc1 = fi
                                .cc1
                                .get(kk)
                                .ok_or(dangling("classification lists differ"))?;
                            let (new_edge, new_face) =
                                self.make_edge_for_interval(k, brep, this_brep, cc1, &ci1)?;

                            // If the face was split, update classifications and add new face to intersection list
                            if let Some(new_face) = new_face {
                                Self::update_classifications_after_split(
                                    k,
                                    brep,
                                    &mut fi.cc1,
                                    kk,
                                    new_face,
                                    self.this_approx_tol_3d,
                                )?;

                                // Record new face for output and to include in future intersections
                                faces1.push(new_face); // some redundancy, will intersect all sFaces2, but only needs from jj+1
                                if faces1.len() + faces2.len() > MAX_FACE_LIST {
                                    return Err(SolidError::boolean(
                                        OP_FACE_FACE,
                                        BooleanFailure::FaceListLimit {
                                            limit: MAX_FACE_LIST,
                                        },
                                    ));
                                }
                                out.new_faces.push(new_face);
                            }
                            new_edge
                        };

                        // Make an edge in the second face
                        let new_edge2 = {
                            let cc2 = fi
                                .cc2
                                .get(kk)
                                .ok_or(dangling("classification lists differ"))?;
                            let (new_edge, new_face) =
                                self.make_edge_for_interval(k, brep, this_brep, cc2, &ci2)?;

                            // If the face was split, update classifications and add new face to intersection list
                            if let Some(new_face) = new_face {
                                Self::update_classifications_after_split(
                                    k,
                                    brep,
                                    &mut fi.cc2,
                                    kk,
                                    new_face,
                                    self.this_approx_tol_3d,
                                )?;

                                // Record new face for output and to intersect both the old and the new face
                                out.new_faces.push(new_face);
                                if faces1.len() + faces2.len() + 1 > MAX_FACE_LIST {
                                    return Err(SolidError::boolean(
                                        OP_FACE_FACE,
                                        BooleanFailure::FaceListLimit {
                                            limit: MAX_FACE_LIST,
                                        },
                                    ));
                                }

                                // Intersect both the old and the new face
                                faces2.insert((jj + 1).min(faces2.len()), new_face);
                                jj += 1;
                            }
                            new_edge
                        };

                        // Keep track of which faces have new edges
                        add_unique(&mut out.processed_faces, face1);
                        add_unique(&mut out.processed_faces, face2);

                        // We want only one edge shared between the faces (upstream ignores
                        // the status, passed on here, WR-658; GlueEdgesGeneral returns
                        // SM_SUCCESS at once for a null edge, which MakeEdgeInFace leaves
                        // when it makes none)
                        if let (Some(e1), Some(e2)) = (new_edge1, new_edge2) {
                            // m_pBrep->GlueEdgesGeneral(pNewEdge1, SM_OT_SAME, 0.0,
                            // bDoRegionNesting, pNewEdge2) (pInsideFaceuses NULL)
                            brep.brep_glue_edges_general(
                                k,
                                this_brep,
                                Some(e1),
                                OrientType::Same,
                                0.0,
                                do_region_nesting,
                                Some(e2),
                                None,
                            )?;
                        }
                        out.new_edges.push(new_edge1);
                    } // end for each SmCurveInterval
                } // end for each SmCurveClassification
                jj += 1;
            } // end for each face in sFaces2
            ii += 1;
        } // end for each face in sFaces1

        Ok(out)
    }

    /// Writes the edited copies of an interval pair back into the classifications.
    fn store_interval(
        fi: &mut FaceIntersection<O>,
        kk: usize,
        ll: usize,
        ci1: &crate::intersect::curve_class::p1::CurveInterval<O>,
        ci2: &crate::intersect::curve_class::p1::CurveInterval<O>,
    ) -> Result<()> {
        let cc1 = fi
            .cc1
            .get_mut(kk)
            .ok_or(dangling("classification lists differ"))?;
        *cc1.at_mut(ll)? = *ci1;
        let cc2 = fi
            .cc2
            .get_mut(kk)
            .ok_or(dangling("classification lists differ"))?;
        *cc2.at_mut(ll)? = *ci2;
        Ok(())
    }

    /// `pSurf->IsClosed(sUV, SM_SP_U) || pSurf->IsClosed(sUV, SM_SP_V)`.
    fn surface_is_closed(
        k: &Kernel,
        brep: &impl IntersectorBrep<O>,
        surf: O,
        uv: &Extent2d,
    ) -> Result<bool> {
        let s = brep
            .surface(surf)
            .ok_or(dangling("surface handle cannot be resolved"))?;
        let closed_u = s.is_closed(k, uv, SurfParamType::U, None, false)?.0;
        if closed_u {
            return Ok(true);
        }
        Ok(s.is_closed(k, uv, SurfParamType::V, None, false)?.0)
    }

    /// The imprint of an interval end that classifies to both faces (the `m_vStart`
    /// and `m_vEnd` blocks of `FaceFaceIntersect`): the classifications are refreshed
    /// (against the mid faces when they come out unknown), and when the point is still
    /// on the first face a vertex loop is made in each face and the two vertices glued.
    #[allow(clippy::too_many_arguments)]
    fn imprint_interval_end(
        &self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        this_brep: O,
        pc1: &mut PointClassification<O>,
        pc2: &mut PointClassification<O>,
        mid1: &PointClassification<O>,
        mid2: &PointClassification<O>,
    ) -> Result<()> {
        let tol = self.this_approx_tol_3d;
        // Locals
        let mut f1 = pc1
            .face_object()
            .ok_or(dangling("classification without face"))?;
        let mut f2 = pc2
            .face_object()
            .ok_or(dangling("classification without face"))?;
        // (upstream ignores FindObjPoint3d's status, leaving the point UNDEF on failure;
        // passed on here, WR-658)
        let mut pt = pc1.find_obj_point_3d(k, brep)?;

        // This classification may be outdated. Check and update. Will either be face or vertex
        let mut uv1 = pc1.uv_param();
        let mut uv2 = pc2.uv_param();
        // (every status below is ignored upstream and passed on here, WR-658)
        brep.face_point_3d_classify(k, f1, pt, tol, false, pc1, Some(uv1))?;
        brep.face_point_3d_classify(k, f2, pt, tol, false, pc2, Some(uv2))?;

        // The CC may be unknow when a new face was created prior. m_vMid was updated, so check that face
        if pc1.point_class() == PointClassType::Unknown {
            f1 = mid1
                .face_object()
                .ok_or(dangling("classification without face"))?;
            brep.face_point_3d_classify(k, f1, pt, tol, false, pc1, Some(uv1))?;
        }
        if pc2.point_class() == PointClassType::Unknown {
            f2 = mid2
                .face_object()
                .ok_or(dangling("classification without face"))?;
            brep.face_point_3d_classify(k, f2, pt, tol, false, pc2, Some(uv2))?;
        }

        // We have intersecting 3dcurves. Imprint the point as a vertex on each face.
        // Glue the vertices, then keep going
        if pc1.point_class() == PointClassType::Face {
            let v1 = brep.make_vertex_loop(this_brep, f1, pt)?.1;

            pt = pc2.find_obj_point_3d(k, brep)?;
            let v2 = brep.make_vertex_loop(this_brep, f2, pt)?.1;

            brep.glue_vertices(k, this_brep, v1, v2, None)?;

            // Update classifications
            uv1 = pc1.uv_param();
            uv2 = pc2.uv_param();
            brep.face_point_3d_classify(k, f1, pt, tol, false, pc1, Some(uv1))?;
            brep.face_point_3d_classify(k, f2, pt, tol, false, pc2, Some(uv2))?;
        }
        Ok(())
    }

    /// The "Make an edge in the first/second face" block of `FaceFaceIntersect`: a copy
    /// of the classification's curve and its current UV curve become a new edge
    /// between the interval's vertices in the mid face. Returns the new edge and
    /// the face split off, if any.
    fn make_edge_for_interval(
        &self,
        k: &Kernel,
        brep: &mut impl IntersectorBrep<O>,
        this_brep: O,
        cc: &CurveClassification<O>,
        ci: &crate::intersect::curve_class::p1::CurveInterval<O>,
    ) -> Result<(Option<O>, Option<O>)> {
        let v1 = ci.start.vertex_object();
        let v2 = ci.end.vertex_object();
        let (copy, uv_copy) = copy_intersection_edge_curves(k, brep, cc)?;
        let copy_c = brep
            .insert_curve(copy)
            .ok_or(dangling("curve store is full"))?;
        let uv_copy_c = uv_copy
            .map(|curve| {
                brep.insert_curve(curve)
                    .ok_or(dangling("curve store is full"))
            })
            .transpose()?;
        let ivl = ci.interval;

        let old_face = ci.mid.face_object();

        // (the face and vertices are passed as they are, null or not: MakeEdgeInFace
        // checks them itself. Upstream ignores the status: a failed MakeEdgeInFace leaves
        // the edge and face null and leaks the curve copy; passed on here, WR-658)
        let (new_edge, _new_loop, new_face) = brep_make_edge_in_face(
            k,
            brep,
            this_brep,
            old_face,
            v1,
            v2,
            copy_c,
            uv_copy_c,
            ivl,
            OrientType::Same,
            self.this_approx_tol_3d,
        )?;
        Ok((new_edge, new_face))
    }

    /// The "Classification update" loops of `FaceFaceIntersect`: after a face split,
    /// every mid classification of the classifications from `from` on is refreshed
    /// against its face, and against the new face when it no longer classifies to a
    /// face.
    fn update_classifications_after_split(
        k: &Kernel,
        brep: &mut impl IntersectorBrep<O>,
        ccs: &mut [CurveClassification<O>],
        from: usize,
        new_face: O,
        approx_tol_3d: f64,
    ) -> Result<()> {
        for cc in ccs.iter_mut().skip(from) {
            let this_curve = cc.curve();
            for nn in 0..cc.size() {
                let ci = cc.at_mut(nn)?;
                let this_face = ci.mid.face_object();
                let this_curve = this_curve.ok_or(dangling("classification without curve"))?;
                let pt = eval_curve_point(k, brep, this_curve, ci.interval.mid())?;

                if let Some(this_face) = this_face {
                    let uv = ci.mid.uv_param();
                    brep.face_point_3d_classify(
                        k,
                        this_face,
                        pt,
                        approx_tol_3d,
                        false,
                        &mut ci.mid,
                        Some(uv),
                    )?;
                }
                if ci.mid.point_class() != PointClassType::Face && this_face.is_some() {
                    let uv = ci.mid.uv_param();
                    brep.face_point_3d_classify(
                        k,
                        new_face,
                        pt,
                        approx_tol_3d,
                        false,
                        &mut ci.mid,
                        Some(uv),
                    )?;
                }
            }
        }
        Ok(())
    }

    /// `FaceFaceCoincidence(rInputEdges, rFacesToDelete, ..)`: for each input edge,
    /// every pair of its faces that share the same set of edges is checked for
    /// coincidence (the same surface, or the centre of the first face's trimmed domain
    /// dropping onto the second within the approximation tolerance); of a coincident
    /// pair the face in `faces_to_delete` (else the first) is deleted and the survivor
    /// listed. `do_region_nesting` is `NotUsed`.
    ///
    /// # Errors
    ///
    /// Unless `ignore_problems`, `SM_ERR` for a face to delete without B-rep;
    /// [`SolidError::Unported`] for `SmFace::GetEdges` / `GetBrep`
    /// (`topology.face_p4`), `SmFace::CalculateUVDomainFromUVTrimCurves`'s
    /// `CreateUVTrimCurves`; those of
    /// [`IntersectorBrep::brep_delete_face`]; [`SolidError::InvalidInput`] for null handles upstream
    /// dereferences; those of the surface evaluations.
    #[allow(clippy::too_many_lines)]
    pub fn face_face_coincidence(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        input_edges: &[Option<O>],
        faces_to_delete: &[O],
        ignore_problems: bool,
        do_region_nesting: bool,
    ) -> Result<FaceFaceCoincidence<O>> {
        let _ = do_region_nesting;
        // Init outputs
        let mut out = FaceFaceCoincidence {
            processed_faces: Vec::new(),
            deleted_faces: Vec::new(),
            max_gap: 0.0,
            min_unstitched: BIG_DOUBLE,
        };

        // Locals
        let mut gap = 0.0;

        for &edge in input_edges {
            let Some(edge) = edge else {
                continue;
            };
            let mut faces_of_edge: Vec<Option<O>> =
                brep.edge_faces(edge)?.into_iter().map(Some).collect();
            let num_faces = faces_of_edge.len();
            let mut jj = 0usize;
            while jj + 1 < num_faces {
                let Some(face1) = faces_of_edge.get(jj).copied().flatten() else {
                    jj += 1;
                    continue;
                };

                let edges1 = brep.face_edges(face1)?;
                let num_edges1 = edges1.len();
                let mut kk = jj + 1;
                let mut break_outer = false;
                while kk < num_faces {
                    let Some(face2) = faces_of_edge.get(kk).copied().flatten() else {
                        kk += 1;
                        continue;
                    };

                    let edges2 = brep.face_edges(face2)?;
                    let num_edges2 = edges2.len();

                    // See whether they're the same sets of edges.
                    if num_edges1 != num_edges2 {
                        kk += 1;
                        continue;
                    }

                    let common_edges = find_common_elements(&edges1, &edges2);
                    if common_edges.len() != num_edges1 {
                        kk += 1;
                        continue;
                    }

                    // Have two faces sharing the same set of edges.
                    // Check for coincidence.
                    let mut coin_faces = false;
                    let surf1 = brep
                        .face_surface(face1)
                        .ok_or(dangling("face handle is unknown"))?;
                    let surf2 = brep
                        .face_surface(face2)
                        .ok_or(dangling("face handle is unknown"))?;
                    if surf1 == surf2 {
                        coin_faces = true;
                        out.max_gap = 0.0;
                    } else {
                        // Check an interior point.
                        let mut domain1 = brep
                            .face_uv_domain(face1)
                            .ok_or(dangling("face handle is unknown"))?;
                        let mut domain2 = brep
                            .face_uv_domain(face2)
                            .ok_or(dangling("face handle is unknown"))?;

                        // Note, that's not good enough, Face domains may not be at all tight, so:
                        if let Some(d) = face_uv_domain_from_uv_trim_curves(k, brep, face1)? {
                            domain1 = d;
                        }
                        if let Some(d) = face_uv_domain_from_uv_trim_curves(k, brep, face2)? {
                            domain2 = d;
                        }

                        let guess_uv1 = domain1.evaluate(0.5, 0.5);
                        let guess_uv2 = domain2.evaluate(0.5, 0.5);

                        let s1 = surf1.ok_or(dangling("face without surface"))?;
                        let s2 = surf2.ok_or(dangling("face without surface"))?;
                        // (the statuses are ignored upstream, where a failed drop has
                        // bOk == FALSE and dGap == SM_BIG_DOUBLE; fork e7ebc8d passes them on)
                        let pt_3d1 = brep
                            .surface(s1)
                            .ok_or(dangling("surface handle cannot be resolved"))?
                            .evaluate_point(k, guess_uv1)?;
                        let dropped: DropPoint<O> = brep
                            .surface(s2)
                            .ok_or(dangling("surface handle cannot be resolved"))?
                            .drop_point(
                                k,
                                pt_3d1,
                                &domain2,
                                &DropPointOptions {
                                    guess_uv: Some(guess_uv2),
                                    ..DropPointOptions::default()
                                },
                            )?;
                        let ok = dropped.success;
                        gap = dropped.gap;
                        if ok && gap <= self.this_approx_tol_3d {
                            coin_faces = true;

                            out.max_gap = max2(out.max_gap, gap);
                        } else {
                            out.min_unstitched = min2(out.min_unstitched, gap);
                        }
                    }

                    if coin_faces {
                        // Delete one face, and add pointers to lists.
                        let mut del_face = face1;
                        let mut sav_face = face2;
                        if contains(faces_to_delete, &face2) {
                            del_face = face2;
                            sav_face = face1;
                        }

                        let Some(f_brep) = brep.face_brep(del_face)? else {
                            if ignore_problems {
                                kk += 1;
                                continue;
                            }
                            return Err(SolidError::boolean_defect(
                                OP_FFC,
                                BooleanStage::Coincidence,
                                "the coincident face to delete belongs to no B-rep, though it \
                                 came from the face lists of the B-reps being intersected",
                            ));
                        };
                        let old_tol = brep
                            .topology_tolerance(del_face)
                            .ok_or(dangling("face handle is unknown"))?;
                        // Read both pre-update tolerances: the bound is their sum. The
                        // survivor inherits the deleted face's tolerance as its floor
                        // (`this_tol`), so the neighbour is the smaller of the two, which
                        // makes the update's `max(current, this_tol) + neighbour` exactly
                        // `sav_tol + old_tol` instead of counting the larger one twice.
                        let sav_tol = brep
                            .topology_tolerance(sav_face)
                            .ok_or(dangling("face handle is unknown"))?;
                        brep.brep_delete_face(k, f_brep, del_face)?;

                        // Add to the output lists.
                        // In the case of three or more faces all coincident (or
                        // certain error conditions), pDelFace could be contained in
                        // rProcessedFaces.  In that case, set that entry to pSavFace.
                        if let Some(pos) = out.processed_faces.iter().position(|f| *f == del_face) {
                            if let Some(slot) = out.processed_faces.get_mut(pos) {
                                *slot = sav_face;
                            }
                        }

                        out.processed_faces.push(sav_face);
                        out.deleted_faces.push(del_face);

                        brep.update_object_tolerance(
                            k,
                            sav_face,
                            gap,
                            old_tol,
                            false,
                            f64::min(sav_tol, old_tol),
                        )?;

                        if del_face == face1 {
                            if let Some(slot) = faces_of_edge.get_mut(jj) {
                                *slot = None;
                            }
                            // In this case, we're done with FacesOfEdge[jj].
                            break_outer = true;
                            break;
                        }
                        if let Some(slot) = faces_of_edge.get_mut(kk) {
                            *slot = None;
                        }
                    }
                    kk += 1;
                } // end of inner loop on faces of edge (kk)
                let _ = break_outer;
                jj += 1;
            } // end of outer loop on faces of edge (jj)
        } // end loop on all edges (ii)

        Ok(out)
    }
}

// ---- the file-static helpers ------------------------------------------------------------------

/// `sm_CanImprint`: whether a point classification type can be imprinted (region,
/// face, edge or vertex).
#[must_use]
pub fn can_imprint(t: PointClassType) -> bool {
    matches!(
        t,
        PointClassType::Region
            | PointClassType::Face
            | PointClassType::Edge
            | PointClassType::Vertex
    )
}

/// `sm_FindFirstLowestDimensionSol`: the index of the first solution whose first
/// object is of the lowest dimension present (a vertex, else an edge, else a face);
/// `solutions.len()` when there is no usable solution (none, or none of those kinds
/// among several).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a solution without a first object (upstream
/// dereferences null).
pub fn find_first_lowest_dimension_sol<O: SolutionObject>(
    solutions: &SolutionArray<O>,
) -> Result<usize> {
    let mut which_sol = 0usize; // Index of solution to use.

    let num_sols = solutions.len();
    if num_sols < 1 {
        return Ok(num_sols); // Indicates no usable results.
    }

    if num_sols > 1 {
        which_sol = num_sols; // Would indicate nothing found.

        // Choose the lowest-dimension result: Vertex, then Edge, then Face.
        let mut which_v = num_sols;
        let mut which_e = num_sols;
        let mut which_f = num_sols;

        // Use the first one found (of each type).
        for (ii, sol) in solutions.as_slice().iter().enumerate() {
            let kind = sol
                .objects
                .first()
                .copied()
                .flatten()
                .ok_or(SolidError::InvalidInput {
                    operation: OP_LOWEST,
                    reason: "solution without objects",
                })?
                .kind();

            if kind == ObjectKind::Vertex {
                which_v = ii;
                break; // Done: use first.
            } else if kind == ObjectKind::Edge {
                if which_e == num_sols {
                    which_e = ii;
                }
            } else if kind == ObjectKind::Face && which_f == num_sols {
                which_f = ii;
            }
        } // end iter every solution

        // lWhichSol defaults to lNumSols if there are none of these,
        // that should not happen (SM_ASSERT; SE(SM_ERR) only reports).
        if which_v < num_sols {
            which_sol = which_v;
        } else if which_e < num_sols {
            which_sol = which_e;
        } else if which_f < num_sols {
            which_sol = which_f;
        }
    } // end more than 1 solution check

    Ok(which_sol)
}

// ---- face caches of the topology solves (smsurf_GetSurfaceCache through GetFace) --------

/// The handle of each entity of one B-rep (see [`IntersectorBrep::face_entity_handles`]).
pub type EntityHandles<O> = Box<dyn Fn(EntityRef) -> Result<O>>;

/// A face lent mutably for its surface's trimmed cache
/// ([`IntersectorBrep::face_cache_target`]).
pub struct FaceCacheTarget<'a, O> {
    /// The B-rep holding the face.
    pub brep: &'a mut Brep,
    /// The face.
    pub face: FaceId,
    /// The handle of the face's surface.
    pub surface: O,
    /// The handle of each entity of `brep`.
    pub handles: EntityHandles<O>,
    /// The entity each handle of `brep` names (the inverse of `handles`).
    pub entities: Box<dyn Fn(O) -> Result<EntityRef>>,
}

/// The cache a solve's `GetTree` of a face reads ([`FaceCacheTarget::prepare_tree`]).
#[derive(Debug)]
enum SolveTree<O> {
    /// A copy, in the solve's handles, of the tree the face's surface keeps (#24801).
    Kept(SurfaceCache<O>),
    /// The solve's own build ([`prepare_face_trim_cache`]).
    Built(PreparedTrimCache<O>),
}

impl<O: Copy + PartialEq> SolveTree<O> {
    const fn base(&self) -> &SurfaceCache<O> {
        match self {
            Self::Kept(cache) => cache,
            Self::Built(prepared) => prepared.cache.base(),
        }
    }
}

impl<O: Copy + PartialEq> FaceCacheTarget<'_, O> {
    /// The face's tree for a solve's `GetTree`. On a standing face (editing off, the
    /// surface's owner set) the solve reads a copy of the tree the face's surface keeps;
    /// when it has none yet, the solve's own build becomes that kept tree
    /// ([`adopt_prepared_tree`]), so each face state's tree is built once across solves,
    /// as upstream's `GetTree` builds it once on the surface's cache. Other faces get
    /// the solve's own build, which [`solve_with_face_caches_keeping_trees`] may keep
    /// after the solve.
    fn prepare_tree(mut self, k: &Kernel) -> Result<SolveTree<O>> {
        // An edit can expose intermediate topology, or temporarily clear the
        // surface's owner. Those solves prepare their own cache as before.
        let standing =
            !self.brep.editing_enabled() && !self.brep.is_surface_owner_cleared(self.face);
        if standing {
            if let Some(cache) = self.kept_tree(k)? {
                return Ok(SolveTree::Kept(cache));
            }
        }
        let prepared = prepare_face_trim_cache(
            k,
            self.brep,
            self.face,
            self.surface,
            &*self.handles,
            &*self.entities,
        )?;
        if standing {
            ignore_soft(self.keep(k, &prepared))?;
        }
        Ok(SolveTree::Built(prepared))
    }

    fn kept_tree(&mut self, k: &Kernel) -> Result<Option<SurfaceCache<O>>> {
        kept_face_tree(k, self.brep, self.face, self.surface, |entity| {
            let handle = (self.handles)(entity)?;
            if (self.entities)(handle)? != entity {
                return Err(SolidError::invalid_input(
                    OP_FACE_CACHES,
                    "handle and entity mappings are not inverse",
                ));
            }
            Ok(handle)
        })
    }

    /// Makes `prepared` the tree the face's surface keeps, when that cache is new.
    fn keep(&mut self, k: &Kernel, prepared: &PreparedTrimCache<O>) -> Result<()> {
        let mut lease = crate::query::face::p2::face_surface_cache(k, self.brep, self.face)?;
        if lease.trimmed {
            if let Some(cache) = adopt_prepared_tree(
                k,
                self.brep,
                self.face,
                self.surface,
                &*self.entities,
                &lease.cache,
                prepared,
            ) {
                lease.cache = cache;
            }
        }
        lease.release();
        Ok(())
    }
}

impl<O> core::fmt::Debug for FaceCacheTarget<'_, O> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaceCacheTarget")
            .field("face", &self.face)
            .finish_non_exhaustive()
    }
}

const OP_FACE_CACHES: &str = "boolean::topology_intersector::p1::solve_with_face_caches";

/// The face surface caches a topology solve has asked for, by face handle: each
/// built once on the face's B-rep by [`solve_with_face_caches`] (or the failure of
/// that build), and the faces the attempt asked for that have none yet (with whether
/// it asked for the tree, a solve's `GetTree`, or only the cache's state bits).
struct FaceCaches<O> {
    pending: RefCell<Vec<(O, bool)>>,
    /// The caches for a `GetTree`: kept trees' copies or whole trimmed caches built
    /// (the solve reads their base).
    built: BTreeMap<O, Result<SolveTree<O>>>,
    /// The caches as `smsurf_GetSurfaceCache` hands them to `GlobalPointSolve`'s
    /// fast-drop face test before any `GetTree` ([`prepare_face_surface_cache_state`]).
    states: BTreeMap<O, Result<SurfaceCache<O>>>,
    /// The faces whose cache the attempt has asked for with its tree so far: from then
    /// on upstream's cache, kept with the surface, has its tree.
    tree_requested: RefCell<BTreeSet<O>>,
    /// UV trim curves the face classifications of the solve asked for
    /// (`SmEdgeuse::GetOrCreateUVTrimCurve`), made on the B-rep between attempts.
    trims: crate::query::brep::RayPreparation,
    /// The faces the classifications of the attempt resolved to B-rep entities, from
    /// which the face owning a trim request's edge use is found.
    classified_faces: RefCell<Vec<O>>,
    /// (not upstream) The searches of the certified line pass the solve has made, kept
    /// over its attempts: an attempt after a cache is built or a trim made runs the solve
    /// again from its start, and its line solves repeat the searches of the attempts before
    /// it on the same inputs ([`LinePasses`]).
    line_passes: RefCell<LinePasses>,
}

/// The intersector's topology objects with the face caches of [`FaceCaches`]: the
/// owner's objects, whose surface solves get each face's cache through the face.
struct FaceCacheObjects<'a, O, G: ?Sized> {
    geometry: &'a G,
    caches: &'a FaceCaches<O>,
}

impl<O: ClassObject + SolutionObject + Ord, G: IntersectorBrep<O> + ?Sized>
    FaceCacheObjects<'_, O, G>
{
    fn inner(&self) -> &dyn TopologyObjects<O> {
        self.geometry.topology_objects()
    }
}

/// The surface solve context of [`FaceCacheObjects`].
struct FaceCacheContext<'b, 'a, O, G: ?Sized>(&'b FaceCacheObjects<'a, O, G>);

impl<O, G: ?Sized> core::fmt::Debug for FaceCacheContext<'_, '_, O, G> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaceCacheContext").finish_non_exhaustive()
    }
}

impl<O: ClassObject + SolutionObject + Ord, G: IntersectorBrep<O> + ?Sized> SurfaceSolveContext<O>
    for FaceCacheContext<'_, '_, O, G>
{
    fn build_surface_cache(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCache<O>> {
        // a surface outside the B-reps, or one no face owns: its own cache, as a solve
        // without context builds it
        let Some(handle) = handle else {
            return surface_cache(k, surface, None);
        };
        if surface.face()?.is_none() {
            return surface_cache(k, surface, Some(handle));
        }
        let face = self.0.inner().surface_face(handle)?.ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP_FACE_CACHES,
                BooleanStage::Intersect,
                "the handle of a surface that has a face names no face, though the \
                     handle was made for that surface's face",
            )
        })?;
        self.built_cache(face)?.map_handles(Ok)
    }

    fn surface_cache_without_get_tree(
        &mut self,
        k: &Kernel,
        surface: &Surface,
        handle: Option<O>,
    ) -> Result<SurfaceCacheState<O>> {
        let Some(handle) = handle else {
            return self.build_surface_cache(k, surface, None)?.state();
        };
        if surface.face()?.is_none() {
            return self.build_surface_cache(k, surface, Some(handle))?.state();
        }
        let face = self.0.inner().surface_face(handle)?.ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP_FACE_CACHES,
                BooleanStage::Intersect,
                "the handle of a surface that has a face names no face, though the \
                     handle was made for that surface's face",
            )
        })?;
        // after the attempt's first GetTree of the face's cache, upstream's cache has
        // its tree
        if self.0.caches.tree_requested.borrow().contains(&face) {
            return self.built_cache(face)?.mapped_state(|o| o);
        }
        match self.0.caches.states.get(&face) {
            Some(Ok(cache)) => cache.mapped_state(|o| o),
            Some(Err(e)) => Err(e.clone()),
            None => {
                self.0.caches.pending.borrow_mut().push((face, false));
                Err(SolidError::PreparationRequired {
                    operation: OP_FACE_CACHES,
                })
            }
        }
    }

    fn face_queries(&self) -> Option<&dyn FaceQueries<O>> {
        Some(self)
    }

    fn line_passes(&self) -> Option<&RefCell<LinePasses>> {
        Some(&self.0.caches.line_passes)
    }
}

impl<O: ClassObject + SolutionObject + Ord, G: IntersectorBrep<O> + ?Sized>
    FaceCacheContext<'_, '_, O, G>
{
    /// The built cache of `face` a solve's `GetTree` gets (recording that the
    /// attempt's tree of it was requested), or the request to build it.
    fn built_cache(&self, face: O) -> Result<&SurfaceCache<O>> {
        match self.0.caches.built.get(&face) {
            Some(Ok(tree)) => {
                self.0.caches.tree_requested.borrow_mut().insert(face);
                Ok(tree.base())
            }
            Some(Err(e)) => Err(e.clone()),
            None => {
                // (not upstream, #26689) the attempt goes on past this request, so its
                // later reads of the face's state ask for the tree too, as they would
                // after a `GetTree` that built it
                self.0.caches.tree_requested.borrow_mut().insert(face);
                self.0.caches.pending.borrow_mut().push((face, true));
                Err(SolidError::PreparationRequired {
                    operation: OP_FACE_CACHES,
                })
            }
        }
    }

    /// `f` on the read-only queries of `face` (its B-rep holds the UV trim curves its
    /// cache build created).
    fn with_queries<R>(
        &self,
        face: O,
        f: impl FnOnce(&PreparedFaceQueries<'_, O>) -> Result<R>,
    ) -> Result<R> {
        let Some((b, id)) = self.0.inner().face_entity(face) else {
            // DISPATCH GAP: the owner's objects cannot resolve the face handle to its
            // `Brep` and `FaceId`
            return Err(SolidError::unported(
                "query::face::p2::point_classify",
                "query.face_p2",
            ));
        };
        let handles = self.0.geometry.face_entity_handles(face)?;
        f(&PreparedFaceQueries::new(b, id, &*handles)?)
    }

    /// `pFace->PointClassify(uv, tol, TRUE, FALSE, ..)` of `GlobalPointSolve`'s
    /// fast-drop face test, as [`PreparedFaceQueries`] classifies it, except that a UV
    /// trim curve the classification needs and the face lacks is requested
    /// (`SmEdgeuse::GetOrCreateUVTrimCurve`, which upstream's classification makes on
    /// the face): the solve stops, [`solve_with_face_caches`] makes the trim on the
    /// face's B-rep and runs the solve again. (The face's cache made during a Boolean
    /// operation has no tree, so its build has not made the trims.)
    fn classify_fast_drop_requesting_trims(
        &self,
        k: &Kernel,
        face: O,
        uv: Point2,
        src_tol: f64,
    ) -> Result<(i32, Option<O>)> {
        // (through the attempt's objects: the face is recorded for the trim request)
        let Some((b, id)) = self.0.face_entity(face) else {
            // DISPATCH GAP: the owner's objects cannot resolve the face handle to its
            // `Brep` and `FaceId`
            return Err(SolidError::unported(
                "query::face::p2::point_classify",
                "query.face_p2",
            ));
        };
        let handles = self.0.geometry.face_entity_handles(face)?;
        let mut pc = PointClassification::new(src_tol);
        crate::query::face::p2::point_classify_requested(
            k,
            b,
            id,
            uv,
            &mut pc,
            crate::query::face::p2::PointClassifyOptions {
                src_zone_tol_3d: src_tol,
                do_boundary_intersections: true,
                use_uv_classification: false,
                ..Default::default()
            },
            &self.0.caches.trims,
        )?;
        Ok((
            pc.point_class().code(),
            pc.object().map(&*handles).transpose()?,
        ))
    }
}

impl<O: ClassObject + SolutionObject + Ord, G: IntersectorBrep<O> + ?Sized> FaceQueries<O>
    for FaceCacheContext<'_, '_, O, G>
{
    fn face_zone_tol_3d(&self, face: O) -> Result<f64> {
        self.with_queries(face, |q| q.face_zone_tol_3d(face))
    }

    fn face_has_loopuses(&self, face: O) -> Result<bool> {
        self.with_queries(face, |q| q.face_has_loopuses(face))
    }

    fn face_point_classify(
        &self,
        k: &Kernel,
        face: O,
        uv: Point2,
        src_tol: f64,
    ) -> Result<(i32, Option<O>)> {
        self.with_queries(face, |q| q.face_point_classify(k, face, uv, src_tol))
    }

    fn face_point_classify_fast_drop(
        &self,
        k: &Kernel,
        face: O,
        uv: Point2,
        src_tol: f64,
    ) -> Result<(i32, Option<O>)> {
        self.classify_fast_drop_requesting_trims(k, face, uv, src_tol)
    }

    fn curve_edge_tolerance(&self, curve: O) -> Option<Result<f64>> {
        // `SmEdge::GetTolerance` of the curve's edge (`SmCurve::GetEdge`)
        let inner = self.0.inner();
        Some(
            inner
                .curve_edge(curve)
                .and_then(|edge| {
                    edge.ok_or_else(|| {
                        SolidError::boolean_null_defect(
                            OP_FACE_CACHES,
                            BooleanStage::Intersect,
                            "a curve whose edge tolerance the classification asks for has no \
                             edge, though it asks only for the curves of the edges it met",
                        )
                    })
                })
                .and_then(|edge| inner.edge_tolerance(edge)),
        )
    }
}

impl<O: ClassObject + SolutionObject + Ord, G: IntersectorBrep<O> + ?Sized> TopologyObjects<O>
    for FaceCacheObjects<'_, O, G>
{
    fn surface_solve_context(&self) -> Option<Box<dyn SurfaceSolveContext<O> + '_>>
    where
        O: Copy + PartialEq,
    {
        self.inner()
            .surface_solve_context()
            .or_else(|| Some(Box::new(FaceCacheContext(self))))
    }
    fn classify_face_point(
        &self,
        k: &Kernel,
        face: O,
        uv: Point2,
        tolerance: f64,
        boundaries: bool,
        use_uv: bool,
    ) -> Option<Result<i32>> {
        self.inner()
            .classify_face_point(k, face, uv, tolerance, boundaries, use_uv)
    }
    fn classifies_on_face(
        &self,
        k: &Kernel,
        face: O,
        point: Point3,
        tolerance: f64,
    ) -> Option<Result<bool>> {
        self.inner().classifies_on_face(k, face, point, tolerance)
    }
    fn brep_cache(&self, brep: O) -> Result<&crate::topology::brep_cache::BrepCache<O>> {
        self.inner().brep_cache(brep)
    }
    fn brep_trees(
        &self,
        brep: O,
    ) -> Result<crate::intersect::topology_solver::p2::TopologyTrees<'_, O>> {
        self.inner().brep_trees(brep)
    }
    fn shape_member_object(&self, member: ShapeMember) -> Result<O> {
        self.inner().shape_member_object(member)
    }
    fn shape_geometry_object(&self, member: ShapeMember) -> Result<O> {
        self.inner().shape_geometry_object(member)
    }
    fn curve(&self, object: O) -> Result<&Curve> {
        self.inner().curve(object)
    }
    fn analytic_curve_handle(&self, curve: O) -> Option<O> {
        self.inner().analytic_curve_handle(curve)
    }
    fn vertex_point(&self, vertex: O) -> Result<Point3> {
        self.inner().vertex_point(vertex)
    }
    fn vertex_tolerance(&self, vertex: O) -> Result<f64> {
        self.inner().vertex_tolerance(vertex)
    }
    fn curve_edge(&self, curve: O) -> Result<Option<O>> {
        self.inner().curve_edge(curve)
    }
    fn edge_curve(&self, edge: O) -> Result<Option<O>> {
        self.inner().edge_curve(edge)
    }
    fn edge_interval(&self, edge: O) -> Result<Extent1d> {
        self.inner().edge_interval(edge)
    }
    fn edge_tolerance(&self, edge: O) -> Result<f64> {
        self.inner().edge_tolerance(edge)
    }
    fn surface_face(&self, surface: O) -> Result<Option<O>> {
        self.inner().surface_face(surface)
    }
    fn face_surface(&self, face: O) -> Result<O> {
        self.inner().face_surface(face)
    }
    fn surface(&self, surface: O) -> Result<&Surface> {
        self.inner().surface(surface)
    }
    fn face_uv_domain(&self, face: O) -> Result<Extent2d> {
        self.inner().face_uv_domain(face)
    }
    fn face_tolerance(&self, face: O) -> Result<f64> {
        self.inner().face_tolerance(face)
    }
    fn face_entity(&self, face: O) -> Option<(&Brep, FaceId)> {
        let entity = self.inner().face_entity(face);
        if entity.is_some() {
            let mut faces = self.caches.classified_faces.borrow_mut();
            if !faces.contains(&face) {
                faces.push(face);
            }
        }
        entity
    }
    fn uv_trim_preparation(&self) -> Option<&crate::query::brep::RayPreparation> {
        self.inner()
            .uv_trim_preparation()
            .or(Some(&self.caches.trims))
    }
    fn defers_preparation(&self, error: &SolidError) -> bool {
        matches!(error, SolidError::PreparationRequired { operation } if *operation == OP_FACE_CACHES)
            && !self.caches.pending.borrow().is_empty()
    }
    fn surface_owner(&self, surface: O) -> Result<Option<O>> {
        self.inner().surface_owner(surface)
    }
    fn shape_member(&self, object: O) -> ShapeMember {
        self.inner().shape_member(object)
    }
    fn object_zone_tol_3d(&self, k: &Kernel, object: O) -> Result<f64> {
        self.inner().object_zone_tol_3d(k, object)
    }
}

/// Runs the topology solve `solve` on the owner's objects, giving the surface solves
/// of face-owned surfaces their face's cache (`smsurf_GetSurfaceCache`, which builds
/// a face surface's trimmed cache through `GetFace()` and may create the face's UV
/// trim curves). The solve reads the B-reps shared, so a cache it asks for is built
/// on the owner's B-rep between attempts and the solve runs again from its start; a
/// solve has no other effect, so the last attempt is the solve with every cache it
/// asks for. An attempt goes on past the face-cache requests of the local solves of the
/// topology solver ([`TopologyObjects::defers_preparation`]), so the caches of all the
/// faces it reached are built before the next one (not upstream, #26689; the module's
/// Deviations). Each face's cache is built once per call (the failure of a build is
/// what the solve's later requests for it return, as upstream's solve sees the failing
/// `smsurf_GetSurfaceCache` there).
///
/// # Errors
///
/// Those of `solve` (a cancellation or an exhausted budget at once, even from an attempt
/// that asked for caches); [`SolidError::InvalidInput`] when every request of an attempt
/// names a face whose cache it was given.
pub(crate) fn solve_with_face_caches<O, G, R>(
    k: &Kernel,
    geometry: &mut G,
    mut solve: impl FnMut(&dyn TopologyObjects<O>) -> Result<R>,
) -> Result<R>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    with_face_caches(k, geometry, None, |objects| solve(objects))
}

/// [`solve_with_face_caches`] that afterwards also builds, for every face whose cache
/// the solve built with `GetTree`, the trimmed cache the face's surface keeps
/// ([`keep_face_cache_tree`]). Upstream's `GetTree` builds that kept cache
/// (`SM_OC_TRIMSRF`), so a later `SmFace::PointClassify` of the surface takes its
/// trimmed-cache fast path; the solve itself reads its own copies, as before.
///
/// # Errors
///
/// As [`solve_with_face_caches`]; [`SolidError::Unported`] and
/// [`SolidError::InvalidInput`] of the kept builds (other failures of a kept build
/// leave that cache as it was).
pub(crate) fn solve_with_face_caches_keeping_trees<O, G, R>(
    k: &Kernel,
    geometry: &mut G,
    mut solve: impl FnMut(&dyn TopologyObjects<O>) -> Result<R>,
) -> Result<R>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    let mut built = Vec::new();
    let result = with_face_caches(k, geometry, Some(&mut built), |objects| solve(objects));
    for (face, prepared) in built {
        ignore_soft(keep_face_cache_tree(k, geometry, face, prepared))?;
    }
    result
}

/// `GetTree` of the trimmed cache the surface of `face` keeps
/// (`smsurf_GetSurfaceCache(pFace->GetSurface())->GetTree()`): the cache is made
/// when the surface has none, and its tree is built with the face when it has none or
/// lacks the face's boundary.
///
/// Not upstream (T-5008): a new kept cache is not built again when the solve built the
/// same face's trimmed cache (`prepared`, the build [`prepare_face_trim_cache`] made on the
/// face as it is now): that build becomes the kept cache, its handles mapped to the face's
/// topology and its surface the kept surface (owner and cache slot), so each face state's
/// tree is built once, as upstream's `GetTree` builds it once on the surface's cache.
fn keep_face_cache_tree<O, G>(
    k: &Kernel,
    geometry: &mut G,
    face: O,
    prepared: Option<PreparedTrimCache<O>>,
) -> Result<()>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    let target = geometry.face_cache_target(face)?;
    let mut lease = crate::query::face::p2::face_surface_cache(k, target.brep, target.face)?;
    let built = if lease.trimmed {
        let adopted = prepared.and_then(|prepared| {
            adopt_prepared_tree(
                k,
                target.brep,
                target.face,
                target.surface,
                &*target.entities,
                &lease.cache,
                &prepared,
            )
        });
        match adopted {
            Some(cache) => {
                lease.cache = cache;
                Ok(())
            }
            None => crate::query::face::p2::face_cache_tree(
                k,
                target.brep,
                target.face,
                &mut lease.cache,
            ),
        }
    } else {
        Ok(())
    };
    lease.release();
    built
}

/// The solve's build `prepared` of face `f`'s trimmed cache as the cache `f`'s surface
/// keeps, when `fresh` (the kept cache the lookup just made) has nothing built yet and
/// `prepared` has its tree: `prepared` with its handles mapped to `f`'s topology
/// (`surface` names the face's surface, which the kept cache names by the face), its
/// surface taking the owner and cache slot of `fresh`'s and its face binding `fresh`'s.
/// `None` when the kept cache must be built: it was reused, its UV domain is not the one
/// `prepared` had before its tree build (a UV trim made after that build moved it), the
/// surface's owner is cleared (the kept cache is then built without the face), a
/// tolerance the build read changed since (a vertex tolerance a later solve raised
/// widens the vertex extents and the domain), or a handle of `prepared` does not map.
fn adopt_prepared_tree<O: Copy + PartialEq>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: O,
    entities: &dyn Fn(O) -> Result<EntityRef>,
    fresh: &TrimSrfCache<EntityRef>,
    prepared: &PreparedTrimCache<O>,
) -> Option<TrimSrfCache<EntityRef>> {
    if !fresh.is_unbuilt()
        || prepared.uv_domain_before_tree != fresh.base().uv_domain()
        || prepared.cache.base().tree().is_none()
        || b.is_surface_owner_cleared(f)
        || !prepared.cache.base().trimmed_dispatch
        || prepared.build_tolerances.is_none()
    {
        return None;
    }
    let tolerances = face_build_tolerances(k, &BrepCacheFace { b, f }).ok()?;
    if prepared.build_tolerances.as_ref() != Some(&tolerances) {
        return None;
    }
    let mut cache = prepared
        .cache
        .map_handles(|o| {
            if o == surface {
                Ok(EntityRef::Face(f))
            } else {
                entities(o)
            }
        })
        .ok()?;
    let kept = fresh.base().surface();
    cache.base_mut().surface_mut().adopt_owner_of(kept);
    cache.base_mut().surface_mut().share_cache_slot_of(kept);
    // (the face binding is made with the cache, before its tree: the kept one's)
    cache.base_mut().take_trimmed_face_of(fresh.base());
    Some(cache)
}

/// [`solve_with_face_caches`] for a surface solve outside the topology solver: `solve`
/// gets the face-cache context its surface passes to the solve (the surface reaches
/// its face's cache, `smsurf_GetSurfaceCache`).
///
/// # Errors
///
/// As [`solve_with_face_caches`].
pub(crate) fn surface_solve_with_face_caches<O, G, R>(
    k: &Kernel,
    geometry: &mut G,
    mut solve: impl FnMut(&mut dyn SurfaceSolveContext<O>) -> Result<R>,
) -> Result<R>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    with_face_caches(k, geometry, None, |objects| {
        solve(&mut FaceCacheContext(objects))
    })
}

/// The face owning the edge use of a UV trim request: among the faces the attempt's
/// classifications resolved on the requesting B-rep, the one whose loop use holds the
/// edge use (`SmEdgeuse::GetLoopuse`, `GetFaceuse`, `GetFace`).
fn trim_request_face<O, G>(
    geometry: &G,
    caches: &FaceCaches<O>,
    request: crate::query::brep::PreparationRequest,
) -> Result<O>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    let crate::query::brep::PreparationRequest::UvTrim(eu) = request else {
        return Err(SolidError::invalid_input(
            OP_FACE_CACHES,
            "unexpected preparation request",
        ));
    };
    let faces = caches.classified_faces.borrow();
    let candidates: Vec<(O, &Brep, FaceId)> = faces
        .iter()
        .filter_map(|&face| {
            let (b, f) = geometry.topology_objects().face_entity(face)?;
            Some((face, b, f))
        })
        .collect();
    trim_owner_face(&candidates, |b| caches.trims.trim_requested_on(b), eu).ok_or_else(|| {
        SolidError::boolean_null_defect(
            OP_FACE_CACHES,
            BooleanStage::Intersect,
            "no classified face holds the edge use whose UV trim the classification asked \
                 for, though it asks only for the trims of the faces it classified against",
        )
    })
}

/// The candidate face whose B-rep `requested_on` accepts and whose loop uses hold `eu`
/// (`SmEdgeuse::GetLoopuse`, `SmLoopuse::GetFaceuse`, `GetFace`).
fn trim_owner_face<O: Copy>(
    candidates: &[(O, &Brep, FaceId)],
    requested_on: impl Fn(&Brep) -> bool,
    eu: crate::topology::EdgeuseId,
) -> Option<O> {
    for &(face, b, f) in candidates {
        if !requested_on(b) {
            continue;
        }
        let owner = match crate::topology::edgeuse::p1::loopuse(b, eu) {
            Ok(Some(lu)) => crate::topology::loopuse::faceuse(b, lu).and_then(|fu| {
                fu.map_or(Ok(None), |fu| {
                    crate::topology::edgeuse::p1::faceuse_face(b, fu)
                })
            }),
            Ok(None) | Err(_) => Ok(None),
        };
        if owner.ok().flatten() == Some(f) {
            return Some(face);
        }
    }
    None
}

/// The faces whose caches a solve built with `GetTree`, in build order, each with that
/// build when it succeeded.
type BuiltWithTree<O> = Vec<(O, Option<PreparedTrimCache<O>>)>;

/// The attempts of [`solve_with_face_caches`] and [`surface_solve_with_face_caches`].
///
/// `built_with_tree` gets each face whose cache was built with `GetTree`, in build order,
/// with that build when it succeeded.
fn with_face_caches<O, G, R>(
    k: &Kernel,
    geometry: &mut G,
    built_with_tree: Option<&mut BuiltWithTree<O>>,
    solve: impl FnMut(&FaceCacheObjects<'_, O, G>) -> Result<R>,
) -> Result<R>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    let mut order = Vec::new();
    let mut caches = new_face_caches();
    let result = face_cache_attempts(
        k,
        geometry,
        &mut caches,
        built_with_tree.is_some().then_some(&mut order),
        solve,
    );
    if let Some(list) = built_with_tree {
        for face in order {
            // (a kept tree's copy is the kept tree already)
            let built = match caches.built.remove(&face) {
                Some(Ok(SolveTree::Built(prepared))) => Some(prepared),
                _ => None,
            };
            list.push((face, built));
        }
    }
    result
}

fn new_face_caches<O>() -> FaceCaches<O> {
    FaceCaches {
        pending: RefCell::new(Vec::new()),
        built: BTreeMap::new(),
        states: BTreeMap::new(),
        tree_requested: RefCell::new(BTreeSet::new()),
        trims: crate::query::brep::RayPreparation::default(),
        classified_faces: RefCell::new(Vec::new()),
        line_passes: RefCell::new(LinePasses::default()),
    }
}

fn face_cache_attempts<O, G, R>(
    k: &Kernel,
    geometry: &mut G,
    caches: &mut FaceCaches<O>,
    mut built_with_tree: Option<&mut Vec<O>>,
    mut solve: impl FnMut(&FaceCacheObjects<'_, O, G>) -> Result<R>,
) -> Result<R>
where
    O: ClassObject + SolutionObject + Ord,
    G: IntersectorBrep<O> + ?Sized,
{
    loop {
        caches.classified_faces.borrow_mut().clear();
        caches.tree_requested.borrow_mut().clear();
        let result = solve(&FaceCacheObjects {
            geometry: &*geometry,
            caches: &*caches,
        });
        // (not upstream, #26689) an attempt that went on past its cache requests may
        // have stopped later; a stop is never retried
        if let Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }) = result {
            return result;
        }
        // (a request is answered even when the solve did not stop at it: upstream's
        // solve has the cache there)
        // a UV trim the classification needed is made on the face's B-rep, and the solve
        // runs again from its start (upstream creates it lazily inside the walk)
        if let (Err(SolidError::PreparationRequired { .. }), Some(request)) =
            (&result, caches.trims.take_request())
        {
            let face = trim_request_face(geometry, caches, request)?;
            let target = geometry.face_cache_target(face)?;
            caches.trims.prepare(k, target.brep, request)?;
            continue;
        }
        let pending = core::mem::take(&mut *caches.pending.borrow_mut());
        if pending.is_empty() {
            return result;
        }
        let mut progress = false;
        for (face, get_tree) in pending {
            let made = if get_tree {
                caches.built.contains_key(&face)
            } else {
                caches.states.contains_key(&face)
            };
            if made {
                continue;
            }
            k.check_real_cancelled(OP_FACE_CACHES)?;
            progress = true;
            if get_tree {
                if let Some(list) = built_with_tree.as_deref_mut() {
                    list.push(face);
                }
                let cache = geometry
                    .face_cache_target(face)
                    .and_then(|t| t.prepare_tree(k));
                caches.built.insert(face, cache);
            } else {
                let cache = geometry.face_cache_target(face).and_then(|t| {
                    prepare_face_surface_cache_state(
                        k,
                        t.brep,
                        t.face,
                        t.surface,
                        &*t.handles,
                        &*t.entities,
                    )
                });
                caches.states.insert(face, cache);
            }
        }
        if !progress {
            return Err(SolidError::invalid_input(
                OP_FACE_CACHES,
                "face cache preparation made no progress",
            ));
        }
    }
}

/// `sm_IntersectShellVertices(pBrep1, pBrep2, bSwapOrder, pProtoTopoMgr)`: for every
/// shell vertex of `brep1`, the lowest-dimensional topology of `brep2` it intersects
/// (vertex, else edge, else face) becomes a proto vertex of the manager, from the
/// vertex's classification and the intersection's (in the manager's B-rep order, or
/// swapped). Always `SM_SUCCESS`.
///
/// # Errors
///
/// [`SolidError::Unported`] for the callees of the solver and manager; `SER` of a failing point solve or
/// classification load; [`SolidError::InvalidInput`] for null handles upstream
/// dereferences.
pub fn intersect_shell_vertices<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    geometry: &mut impl IntersectorBrep<O>,
    brep1: O,
    brep2: O,
    swap_order: bool,
    mgr: &mut ProtoTopologyManager<O>,
) -> Result<()> {
    let vertex_list = geometry.brep_vertices(brep1)?;

    for vertex in vertex_list {
        // Only shell vertices:
        if !geometry.vertex_is_shell_vertex(vertex)? {
            continue;
        }

        // Tol: BrepPointSolve() adds this to the Topology's tolerance.
        let vtx_zone_tol = geometry
            .topology_tolerance(vertex)
            .ok_or(dangling("vertex handle is unknown"))?;
        let point = geometry.vertex_point(vertex)?;

        // intersect pVertex with Brep (temporarily disable EditingEnabled)
        let old_edit = geometry.set_editing_enabled(brep2, false)?;
        let solved = solve_with_face_caches(k, geometry, |objects| {
            TopologySolver::brep_point_solve(
                k,
                objects,
                Some(brep2),
                point,
                TopologySolveOptions {
                    operation: SolverOperation::Intersect,
                    requested: SolutionRequested::All,
                    tolerance_3d: vtx_zone_tol,
                    best_answer_so_far_sq: 0.0,
                    opt_vectors: &[],
                },
            )
        });
        geometry.set_editing_enabled(brep2, old_edit)?;
        let solutions = solved?;

        // no work - no intersections
        let num_sols = solutions.len();
        if num_sols < 1 {
            continue;
        }

        // Find the lowest-dimensional result: Vertex first, then Edge, then Face.
        let which_sol = find_first_lowest_dimension_sol(&solutions)?;

        if which_sol >= num_sols {
            continue; // No usable sols.
        }

        // Create a PointClassification for each Brep, and a ProtoVertex from those.
        // The PointClass objects get copied into the new PV.
        let mut pc1: PointClassification<O> = PointClassification::new(vtx_zone_tol);
        pc1.set_class_object(PointClassType::Vertex, Some(vertex));

        let sol = solutions.get(which_sol).ok_or(dangling("solution index"))?;
        let mut pc2: PointClassification<O> = PointClassification::new(vtx_zone_tol);
        let object = sol
            .objects
            .first()
            .copied()
            .flatten()
            .ok_or(dangling("solution without objects"))?;
        pc2.load_from_intersection(vtx_zone_tol, object, &sol.start, 0, BIG_DOUBLE)?;

        // upstream does not check FindOrCreateProtoVertex's status; passed on here, WR-658
        if swap_order {
            mgr.find_or_create_proto_vertex_pcs(k, geometry, &mut pc2, &mut pc1)?;
        } else {
            mgr.find_or_create_proto_vertex_pcs(k, geometry, &mut pc1, &mut pc2)?;
        }
    } // end for each m_Brep Vertex

    Ok(())
}

/// `sm_IntersectWireLaminaEdges(pBrep1, pBrep2, bDoLamina, bSwapOrder,
/// pProtoTopoMgr)`: for every wire (and, with `do_lamina`, lamina) edge of `brep1`,
/// its curve is intersected with `brep2`; the edge's own classification (vertex, edge,
/// vertex) is homogenised with the one holding the intersections, and each interval
/// pair becomes a proto edge of the manager (in the manager's B-rep order, or
/// swapped). Always `SM_SUCCESS`, except a failing `Homogenize` (`SM_ERR`).
///
/// # Errors
///
/// `SM_ERR` when a `Homogenize` fails; [`SolidError::Unported`] for the deferrals of
/// the `SmCurveClassification` constructor, `InsertTopologyIntersections`
/// (`intersect.curve_class_p5`), `Homogenize` (`intersect.curve_class_p6`) and the
/// callees of the solver and manager; [`SolidError::InvalidInput`] for null handles
/// upstream dereferences.
pub fn intersect_wire_lamina_edges<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    geometry: &mut impl IntersectorBrep<O>,
    brep1: O,
    brep2: O,
    do_lamina: bool,
    swap_order: bool,
    ti_approx_tol_3d: f64,
    mgr: &mut ProtoTopologyManager<O>,
) -> Result<()> {
    let edge_list = geometry.brep_edges(brep1)?;

    for edge in edge_list {
        let mut process_this = geometry.edge_is_wire(edge)?;
        process_this |= do_lamina && geometry.edge_is_lamina(edge)?;
        if !process_this {
            continue;
        }

        // select SolverType - handle wires differently unless bForceFaceIntersections == TRUE
        // (always TRUE here)
        let solver_op = SolverOperation::Intersect;

        let curve = geometry
            .edge_curve(edge)
            .ok_or(dangling("edge handle is unknown"))?
            .ok_or(dangling("edge without curve"))?;
        let interval = geometry
            .edge_interval(edge)
            .ok_or(dangling("edge handle is unknown"))?;
        let tolerance = geometry
            .topology_tolerance(edge)
            .ok_or(dangling("edge handle is unknown"))?;

        // temporarily disable EditingEnabled bit; Intersect Edge->Curve with Brep
        let old_edit = geometry.set_editing_enabled(brep2, false)?;
        // (upstream's GetTree inside this BrepCurveSolve builds each face surface's kept
        // trimmed cache, with brep2's editing still off)
        let solved = solve_with_face_caches_keeping_trees(k, geometry, |objects| {
            let curve_ref = CurveRef {
                curve: objects.curve(curve)?,
                handle: curve,
            };
            TopologySolver::brep_curve_solve(
                k,
                objects,
                Some(brep2),
                curve_ref,
                &interval,
                TopologySolveOptions {
                    operation: solver_op,
                    requested: SolutionRequested::All,
                    tolerance_3d: tolerance,
                    best_answer_so_far_sq: BIG_DOUBLE,
                    opt_vectors: &[],
                },
            )
        });
        geometry.set_editing_enabled(brep2, old_edit)?;

        let Some(solutions) = ignore_soft(solved)? else {
            continue; // No intersections for this edge.
        };
        if solutions.is_empty() {
            continue; // No ints for this Edge.
        }

        // Construct first CurveClassification for all of pEdge.
        let mut crv_class1 = new_curve_classification(k, curve, &interval, None, tolerance)?;

        let vertex = geometry.edge_start_vertex(edge)?;
        {
            let ci = crv_class1.at_mut(0)?;
            ci.start.set_class_object(PointClassType::Vertex, vertex);
            ci.mid.set_class_object(PointClassType::Edge, Some(edge));
        }
        // (GetOtherVertex of a null vertex is null, with SE(SM_ERR))
        let vertex = geometry.edge_other_vertex(edge, vertex)?;
        crv_class1
            .at_mut(0)?
            .end
            .set_class_object(PointClassType::Vertex, vertex);

        // Construct second CurveClassification for pBrep2 intersections.
        let mut crv_class2 = new_curve_classification(k, curve, &interval, None, tolerance)?;

        // Add curve/Brep intersections to CrvClass2.
        if ignore_soft(cc_insert_topology_intersections(
            k,
            geometry,
            &mut crv_class2,
            &solutions,
        ))?
        .is_none()
        {
            continue;
        }

        // Syncronize the two curve classifications.
        if let Err(cause) =
            split_soft(cc_homogenize(k, geometry, &mut crv_class1, &mut crv_class2))?
        {
            return Err(Failure::new(
                OP,
                BooleanFailure::ClassificationStepFailed {
                    step: ClassificationStep::Homogenize,
                },
            )
            .caused_by(cause)
            .into_error());
        }

        // Create ProtoEdges from each segment.
        for jj in 0..crv_class2.size() {
            let mut ci1 = *crv_class1.at(jj)?;
            let mut ci2 = *crv_class2.at(jj)?;
            let approx_tol = ti_approx_tol_3d; // m_pTI->GetThisApproxTol3d() in FindOrCreateProtoEdge
            if swap_order {
                mgr.find_or_create_proto_edge(
                    k,
                    geometry,
                    approx_tol,
                    &crv_class2,
                    &mut ci2,
                    &crv_class1,
                    &mut ci1,
                )?;
            } else {
                mgr.find_or_create_proto_edge(
                    k,
                    geometry,
                    approx_tol,
                    &crv_class1,
                    &mut ci1,
                    &crv_class2,
                    &mut ci2,
                )?;
            }
            *crv_class1.at_mut(jj)? = ci1;
            *crv_class2.at_mut(jj)? = ci2;
        }
    } // end for each pBrep1 edge

    Ok(())
}

/// `EvaluatePoint` of the curve behind `curve` at `t`. Upstream does not check the
/// status (`SM_UNDEF` on failure); the fork passes it on (e7ebc8d: `SER`).
pub(super) fn eval_curve_point<O: ClassObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    curve: O,
    t: f64,
) -> Result<Point3> {
    let c = geometry
        .curve(curve)
        .ok_or(dangling("curve handle cannot be resolved"))?;
    c.evaluate_point(k, t)
}

/// `sm_SetEdgeClass(rCurveClass, pEdge)`: sets the first interval of a classification
/// of the edge's curve to the edge and its end vertices (swapped when the primary edge
/// use is opposite), then replaces an end that lies farther from its vertex than the
/// vertex tolerance plus the classification's source zone tolerance (a trimmed
/// classification interval) by the drop of the interval end onto the edge.
///
/// # Errors
///
/// `SER` of a failing point evaluation or drop; [`SolidError::InvalidInput`] for an
/// edge without vertices, primary edge use or curve, or a classification without
/// curve or intervals (upstream dereferences null).
pub fn set_edge_class<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    curve_class: &mut CurveClassification<O>,
    edge: O,
) -> Result<()> {
    // edge locals
    let mut v1 = geometry
        .edge_vertex(edge)?
        .ok_or(dangling("edge without vertex"))?;
    let mut v2 = geometry
        .edge_other_vertex(edge, Some(v1))?
        .ok_or(dangling("edge without other vertex"))?;
    let prim_eu_orientation = geometry
        .edge_primary_edgeuse_orientation(edge)?
        .ok_or(dangling("edge without primary edge use"))?;

    if prim_eu_orientation == OrientType::Opposite {
        core::mem::swap(&mut v1, &mut v2);
    }

    // CurveClassification locals
    let class_interval = curve_class.interval();
    let class_curve = curve_class
        .curve()
        .ok_or(dangling("classification without curve"))?;
    let src_zone_tol_3d = src_zone_tol_3d_of(k, Some(&*curve_class));

    // set 1st CurveClassification interval to classify to edge and its end vertices
    {
        let ci = curve_class.at_mut(0)?;
        ci.start.set_class_object(PointClassType::Vertex, Some(v1));
        ci.start.set_pre_snap_param(class_interval.min());
        ci.start.set_deviation(0.0);

        ci.mid.set_class_object(PointClassType::Edge, Some(edge));
        ci.mid.set_pre_snap_param(BIG_DOUBLE);
        ci.mid.set_deviation(0.0);

        ci.end.set_class_object(PointClassType::Vertex, Some(v2));
        ci.end.set_pre_snap_param(class_interval.max());
        ci.end.set_deviation(0.0);
    }

    // get curve endPoints
    let c = geometry
        .curve(class_curve)
        .ok_or(dangling("curve handle cannot be resolved"))?;
    let start = c.evaluate_point(k, class_interval.min())?;
    let end = c.evaluate_point(k, class_interval.max())?;

    // Note that the curve on the curve class may be trimmed - take
    // care of that here by replacing the vertex by edge classifications
    // for the ends of the interval.

    // define a tolerance
    let v1_tol = geometry
        .topology_tolerance(v1)
        .ok_or(dangling("vertex handle is unknown"))?;
    let start_tol = v1_tol + src_zone_tol_3d;
    let edge_curve_h = geometry
        .edge_curve(edge)
        .ok_or(dangling("edge handle is unknown"))?
        .ok_or(dangling("edge without curve"))?;
    let edge_curve = geometry
        .curve(edge_curve_h)
        .ok_or(dangling("curve handle cannot be resolved"))?;
    let edge_interval = geometry
        .edge_interval(edge)
        .ok_or(dangling("edge handle is unknown"))?;

    // when curveInterval start is trimmed
    let v1_point = geometry.vertex_point(v1)?;
    if start.distance(v1_point) > start_tol {
        // change CurveClassification m_vStart from Vertex to Point on Edge classification
        let dropped = edge_curve.drop_point(
            k,
            &edge_interval,
            start,
            None,
            start_tol,
            None,
            SolverOperation::Minimize,
        )?;
        let ci = curve_class.at_mut(0)?;
        ci.start.set_class_object(PointClassType::Edge, Some(edge));
        ci.start.set_pre_snap_param(dropped.parameter);
        ci.start.set_deviation(dropped.distance);
        ci.start.set_t_param(dropped.parameter, false);
    } // end is curveInterval start trimmed check

    // when curveInterval end is trimmed
    let v2_tol = geometry
        .topology_tolerance(v2)
        .ok_or(dangling("vertex handle is unknown"))?;
    let end_tol = v2_tol + src_zone_tol_3d;
    let v2_point = geometry.vertex_point(v2)?;
    if end.distance(v2_point) > end_tol {
        // change CurveClassification m_vEnd from Vertex to Point on Edge classification
        let dropped = edge_curve.drop_point(
            k,
            &edge_interval,
            end,
            None,
            end_tol,
            None,
            SolverOperation::Minimize,
        )?;
        let ci = curve_class.at_mut(0)?;
        ci.end.set_class_object(PointClassType::Edge, Some(edge));
        ci.end.set_pre_snap_param(dropped.parameter);
        ci.end.set_deviation(dropped.distance);
        ci.end.set_t_param(dropped.parameter, false);
    } // end is curveInterval end trimmed check

    let _ = OP_SET_EDGE_CLASS;
    Ok(())
}

/// `sm_CheckInteriorEdge(pEdge, dT, dTol, bInterior)`: whether the parameter `t` is in
/// the interior of the edge, to tolerance: inside its interval (excluding the ends by
/// `SM_EFF_ZERO`), then, when the tangent is long enough, inside by `20 * tol` in
/// parameter space; otherwise farther than `tol` from both vertices in 3D.
///
/// # Errors
///
/// `SER` of a failing evaluation (upstream then reports not interior through the
/// out-param; here the error); [`SolidError::InvalidInput`] for an edge without
/// curve or vertices (upstream dereferences null).
pub fn check_interior_edge<O: ClassObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    edge: O,
    t: f64,
    tol: f64,
) -> Result<bool> {
    // Check common simple case first.
    // Note, negative tol excludes the ends.
    let edge_domain = geometry
        .edge_interval(edge)
        .ok_or(dangling("edge handle is unknown"))?;
    if !edge_domain.contains_value(t, -EFF_ZERO) {
        return Ok(false);
    }

    let curve_h = geometry
        .edge_curve(edge)
        .ok_or(dangling("edge handle is unknown"))?
        .ok_or(dangling("edge without curve"))?;
    let curve = geometry
        .curve(curve_h)
        .ok_or(dangling("curve handle cannot be resolved"))?;
    let crv_pt = curve.evaluate(k, t, 1, false, true)?;
    let param_len = crv_pt.get(1).map_or(0.0, |d| d.length());
    if param_len > 0.1 {
        let mut param_tol = tol / param_len;

        // Because the param length can vary, use this test
        // only as a rough guide: if it's anywhere close,
        // go on to the 3d test.  So use a bigger tolerance.
        param_tol *= 20.0;
        if edge_domain.contains_value(t, -param_tol) {
            return Ok(true);
        }
    }
    // Work in 3d.
    // This is also more reliable in case of vertex/edge tolerance.
    let position = crv_pt.first().copied().ok_or(SolidError::InvalidInput {
        operation: OP_INTERIOR,
        reason: "evaluation without position",
    })?;

    let v = geometry
        .edge_vertex(edge)?
        .ok_or(dangling("edge without vertex"))?;
    let v_point = geometry.vertex_point(v)?;
    let dist = position.distance(v_point);
    if dist <= tol {
        return Ok(false);
    }

    let v = geometry
        .edge_other_vertex(edge, Some(v))?
        .ok_or(dangling("edge without other vertex"))?;
    let v_point = geometry.vertex_point(v)?;
    let dist = position.distance(v_point);
    if dist <= tol {
        return Ok(false);
    }

    Ok(true)
}

/// `sm_TestAndSplitTwoEdges(pEdge1, pEdge2, dTol, ..)`: intersects the two edges'
/// curves (at ten times the tolerance, skipping the global coincidence check); each
/// single-point intersection within the tolerance that is interior to both edges
/// splits both with a new vertex, and the two new vertices are glued at their
/// midpoint. Solutions farther than the tolerance lower the minimum unstitched gap.
/// Bounding boxes are not checked; the caller should do that first.
///
/// # Errors
///
/// `SER` of a failing curve intersection; `SM_ERR_NULL_POINTER` for an edge without
/// curve, without B-rep, or a split without new vertex; [`SolidError::Unported`] for
/// `SmBrep::MakeVertexSplitEdge` / `GlueVertices`; [`SolidError::InvalidInput`] for
/// null handles upstream dereferences.
#[allow(clippy::too_many_lines)]
pub fn test_and_split_two_edges<O: ClassObject + SolutionObject + Ord>(
    k: &mut Kernel,
    geometry: &mut impl IntersectorBrep<O>,
    edge1: O,
    edge2: O,
    tol: f64,
) -> Result<SplitTwoEdges<O>> {
    // Init outputs
    let mut out = SplitTwoEdges {
        dist_to_edge: 0.0,
        min_unstitched: BIG_DOUBLE,
        new_verts: Vec::new(),
        new_edges1: Vec::new(),
        new_edges2: Vec::new(),
    };

    let curve1 = geometry
        .edge_curve(edge1)
        .ok_or(dangling("edge handle is unknown"))?
        .ok_or_else(|| SolidError::boolean(OP_SPLIT_TWO, BooleanFailure::EdgeWithoutCurve))?;
    let curve2 = geometry
        .edge_curve(edge2)
        .ok_or(dangling("edge handle is unknown"))?
        .ok_or_else(|| SolidError::boolean(OP_SPLIT_TWO, BooleanFailure::EdgeWithoutCurve))?;

    let skip_global_coincidence_check = true; //cbi ?

    let e1_domain = geometry
        .edge_interval(edge1)
        .ok_or(dangling("edge handle is unknown"))?;
    let e2_domain = geometry
        .edge_interval(edge2)
        .ok_or(dangling("edge handle is unknown"))?;

    // Use a larger tol, to catch close ones for rdMinUnstitched.
    let solutions: SolutionArray<O> = {
        let c1 = geometry
            .curve(curve1)
            .ok_or(dangling("curve handle cannot be resolved"))?;
        let c2 = geometry
            .curve(curve2)
            .ok_or(dangling("curve handle cannot be resolved"))?;
        c1.global_curve_intersect(
            k,
            &e1_domain,
            c2,
            &e2_domain,
            10.0 * tol,
            &CurveIntersectOptions {
                skip_global_coincidence_check,
                handles: [Some(curve1), Some(curve2)],
                analytic_handles: [None, None],
            },
        )?
    };

    let num_sols = solutions.len();
    if num_sols < 1 {
        return Ok(out);
    }

    for sol in solutions.as_slice() {
        // We should be able to skip range solutions.
        if sol.solution_type != SolutionType::SingleValue {
            continue;
        }

        if sol.start.solution_value > tol {
            out.min_unstitched = min2(out.min_unstitched, sol.start.solution_value);
            continue;
        }

        // Check for internal to both edges.
        let t1 = sol.start.param(0)?;
        let interior =
            ignore_soft(check_interior_edge(k, geometry, edge1, t1, tol))?.unwrap_or(false);
        if !interior {
            continue;
        }

        let t2 = sol.start.param(1)?;
        let interior =
            ignore_soft(check_interior_edge(k, geometry, edge2, t2, tol))?.unwrap_or(false);
        if !interior {
            continue;
        }

        // The intersection is interior to both Edges.
        // Split them both, and then glue the vertices.
        let brep = geometry.edge_brep_handle(edge1)?.ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP_SPLIT_TWO,
                BooleanStage::Split,
                "the edge to split belongs to no B-rep, though it came from the edge lists of \
                 the B-reps being intersected",
            )
        })?;

        let (e1, e2, new_v1) = match geometry
            .make_vertex_split_edge(k, brep, edge1, t1)
            .map(|(e1, e2, v)| (Some(e1), Some(e2), v))
        {
            Ok(r) => r,
            Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => {
                return Err(e)
            }
            Err(_) => {
                // SM_ASSERT(FALSE): Maybe because of tolerance.  Check that.
                let pt1 = eval_curve_point(k, geometry, curve1, t1)?;
                let pt2 = eval_curve_point(k, geometry, curve2, t2)?;
                if pt1.closer_than(out.min_unstitched, pt2) {
                    out.min_unstitched = pt1.distance(pt2);
                }
                continue;
            }
        };
        let new_edge = if e2 == Some(edge1) { e1 } else { e2 };
        out.new_edges1.push(new_edge);

        let brep = geometry
            .edge_brep_handle(edge2)?
            .ok_or(dangling("edge without B-rep"))?; // Presumably the same... (dereferenced upstream)
        let (e1, e2, new_v2) = match geometry
            .make_vertex_split_edge(k, brep, edge2, t2)
            .map(|(e1, e2, v)| (Some(e1), Some(e2), v))
        {
            Ok(r) => r,
            Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => {
                return Err(e)
            }
            Err(_) => continue, // SM_ASSERT(FALSE)
        };
        // pNewV2 will be deleted, so don't add to output list.
        let new_edge = if e2 == Some(edge2) { e1 } else { e2 };
        out.new_edges2.push(new_edge);

        let p1 = geometry.vertex_point(new_v1)?;
        let p2 = geometry.vertex_point(new_v2)?;
        out.dist_to_edge = p1.distance(p2);

        // And glue the vertices.

        // First set the position of the surviving vertex to be
        // the midpoint of the two ... this should help to keep tolerances
        // from growing excessively.
        let mid = 0.5 * (p1 + p2);
        geometry.set_vertex_point(k, new_v1, mid)?;

        geometry.glue_vertices(k, brep, new_v1, new_v2, None)?;

        out.new_verts.push(new_v1); // This one will survive.
    }

    Ok(out)
}

/// `sm_TestAndImprintFace(pFace, crPoint, sSrcZoneTol3d, ..)`: drops the point onto
/// the face's surface over the face's UV domain; when it lands within the
/// intersection tolerance of the source and face zone tolerances and classifies to the
/// interior of the face, a new vertex loop is made there in the face. Otherwise the
/// reason (far from the geometry, or close to the boundary) is reported.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a face without surface or a vertex loop without vertex;
/// `SER` of a failing drop; [`SolidError::Unported`] for `SmFace::GetBrep`
/// (`topology.face_p4`) and `SmBrep::MakeVertexLoop` (`topology.brep_p9`);
/// [`SolidError::InvalidInput`] for null handles upstream dereferences.
pub fn test_and_imprint_face<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    geometry: &mut impl IntersectorBrep<O>,
    face: O,
    point: Point3,
    src_zone_tol_3d: f64,
) -> Result<ImprintFace<O>> {
    // Init outputs
    let mut out = ImprintFace {
        reason: Reason::NoReason,
        dist_to_face: BIG_DOUBLE,
        new_vertex: None,
    };

    let surface = geometry
        .face_surface(face)
        .ok_or(dangling("face handle is unknown"))?
        .ok_or_else(|| SolidError::boolean(OP_IMPRINT_FACE, BooleanFailure::FaceWithoutSurface))?;
    let uv_domain = geometry
        .face_uv_domain(face)
        .ok_or(dangling("face handle is unknown"))?;
    let dropped: DropPoint<O> = geometry
        .surface(surface)
        .ok_or(dangling("surface handle cannot be resolved"))?
        .drop_point(k, point, &uv_domain, &DropPointOptions::default())?;
    out.dist_to_face = dropped.gap;

    // Check far from surface.
    let face_zone_tol_3d = geometry
        .topology_tolerance(face)
        .ok_or(dangling("face handle is unknown"))?;
    let xsect_tol_3d = xsect_tol_3d_from_zones(k, src_zone_tol_3d, face_zone_tol_3d);
    if !dropped.success || out.dist_to_face > xsect_tol_3d {
        out.reason = Reason::FarFromGeom;
        return Ok(out);
    }

    // Check interior.
    // Note, it will presumably not be close to a vertex or an edge of the face.
    let mut point_class: PointClassification<O> = PointClassification::new(src_zone_tol_3d);

    // the status is not checked upstream
    geometry.face_point_classify(k, face, dropped.result_uv, &mut point_class)?;

    match point_class.point_class() {
        PointClassType::Unknown => {
            out.reason = Reason::FarFromGeom;
            return Ok(out);
        }
        PointClassType::Edge | PointClassType::Vertex => {
            out.reason = Reason::CloseToBoundary;
            return Ok(out);
        }
        PointClassType::Face => {}
        _ => {
            // SM_ASSERT(FALSE)
            out.reason = Reason::CloseToBoundary; // most probable reason; don't really care too much.
            return Ok(out);
        }
    }

    // Point is on the surface, within the face.
    let f_brep = geometry
        .face_brep(face)?
        .ok_or(dangling("face without B-rep"))?;
    match geometry.make_vertex_loop(f_brep, face, point) {
        Ok((_new_loop, new_v)) => {
            out.new_vertex = Some(new_v);
        }
        Err(e @ (SolidError::Unported { .. } | SolidError::InvalidInput { .. })) => return Err(e),
        Err(_) => {
            out.reason = Reason::CloseToBoundary; // most probable reason; don't really care too much.
            return Ok(out);
        }
    }

    Ok(out)
}

/// Copies the paired geometry before insertion consumes it. Keep the original
/// parameterisation: the edge's interval selects the same piece of both curves.
/// A missing or stale UV curve leaves projection to `MakeEdgeInFace`.
fn copy_intersection_edge_curves<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    cc: &CurveClassification<O>,
) -> Result<(Curve, Option<Curve>)> {
    let curve_3d = cc.curve().ok_or(dangling("classification without curve"))?;
    let copy = geometry
        .curve(curve_3d)
        .ok_or(dangling("curve handle cannot be resolved"))?
        .copy(k)?;
    let uv_copy = cc
        .uv_curve1()
        .map(|uv| {
            geometry
                .curve(uv)
                .ok_or(dangling("UV curve handle cannot be resolved"))?
                .copy(k)
        })
        .transpose()?;
    Ok((copy, uv_copy))
}

// ---- mate storage of the merge stages (co-ported by boolean.merge_p1, PR #163) -----------

// The same SetSubset operation for generic handles and the concrete merge adapter.
pub(crate) fn set_subset_objects<O: Copy + Ord>(
    subset: &mut Option<BTreeSet<O>>,
    subset_geometry: &[O],
) {
    // clear out any old Subset SmMapPtrToPtr object
    *subset = None;

    // size the new array
    if !subset_geometry.is_empty() {
        *subset = Some(BTreeSet::new());
    }

    // for every Object in the subset make a subset entry
    if let Some(set) = subset {
        for &obj in subset_geometry {
            set.insert(obj);
        }
    }
}

fn common_mates<I: Copy>(
    order: impl IntoIterator<Item = I>,
    mate: impl Fn(I) -> Option<I>,
) -> (Vec<I>, Vec<I>) {
    let mut out = (Vec::new(), Vec::new());
    for id in order {
        if let Some(other) = mate(id) {
            out.0.push(id);
            out.1.push(other);
        }
    }
    out
}

/// The same mate relationship viewed in both operand directions: the `m_pBToO` /
/// `m_pOToB` pair over one kind of operand-local [`Brep`] arena id, as the merge
/// stages hold it.
#[derive(Debug, Clone)]
pub struct MateMap<I> {
    to_other: BTreeMap<I, I>,
    to_primary: BTreeMap<I, I>,
}

impl<I> Default for MateMap<I> {
    fn default() -> Self {
        Self {
            to_other: BTreeMap::new(),
            to_primary: BTreeMap::new(),
        }
    }
}

impl<I: Ord + Copy> MateMap<I> {
    /// `GetOtherMate`: the mate of a primary operand id.
    pub fn other(&self, primary: I) -> Option<I> {
        self.to_other.get(&primary).copied()
    }

    /// `GetBrepMate`: the mate of an other operand id.
    pub fn primary(&self, other: I) -> Option<I> {
        self.to_primary.get(&other).copied()
    }

    /// Primary-to-other projection, borrowed by the shared merge helpers.
    #[must_use]
    pub fn primary_to_other(&self) -> &BTreeMap<I, I> {
        &self.to_other
    }

    /// Other-to-primary projection, borrowed by the shared merge helpers.
    #[must_use]
    pub fn other_to_primary(&self) -> &BTreeMap<I, I> {
        &self.to_primary
    }

    /// `GetMappedBrepObjects` for this typed class, in other-handle order.
    #[must_use]
    pub fn mapped_primary(&self) -> Vec<I> {
        self.to_primary.values().copied().collect()
    }

    /// `GetCommonEdges` / `GetCommonVertices`, preserving the supplied B-rep list order.
    #[must_use]
    pub fn common(&self, order: impl IntoIterator<Item = I>) -> (Vec<I>, Vec<I>) {
        common_mates(order, |id| self.other(id))
    }

    /// Record an established pair. Conflicting pairs fail before either map changes.
    /// New geometry is related with [`Relations::relate_vertices`] (`Relate`, with its
    /// tolerance updates) instead.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when either id already has a different mate.
    pub fn record(&mut self, primary: I, other: I) -> Result<()> {
        // (a typed id carries no B-rep to place it by)
        let side = if self.other(primary).is_some_and(|v| v != other) {
            Some(RelateSide::Brep)
        } else if self.primary(other).is_some_and(|v| v != primary) {
            Some(RelateSide::Other)
        } else {
            None
        };
        if let Some(side) = side {
            return Err(SolidError::boolean_relate_conflict(
                "boolean::topology_intersector::p1::record",
                side,
                PlacedEntity::Unplaced,
                PlacedEntity::Unplaced,
                PlacedEntity::Unplaced,
            ));
        }
        self.to_other.insert(primary, other);
        self.to_primary.insert(other, primary);
        Ok(())
    }

    /// Drops the pair of a primary operand id, both directions; its former mate, if any.
    pub(crate) fn forget(&mut self, primary: I) -> Option<I> {
        let other = self.to_other.remove(&primary)?;
        self.to_primary.remove(&other);
        Some(other)
    }
}

/// A vertex of an arena B-rep placed by its point, for a relate refusal.
fn place_vertex(b: &Brep, v: VertexId) -> PlacedEntity {
    b.vertex(v)
        .map_or(PlacedEntity::Unplaced, |v| PlacedEntity::Vertex(v.point))
}

/// An edge of an arena B-rep placed by its vertices' points, for a relate refusal.
fn place_edge(b: &Brep, e: EdgeId) -> PlacedEntity {
    let start = edge::vertex(b, e).ok().flatten();
    let end = start.and_then(|s| edge::other_vertex(b, e, Some(s)).ok().flatten());
    let point = |v: Option<VertexId>| v.and_then(|v| b.vertex(v).ok()).map(|v| v.point);
    match (point(start), point(end)) {
        (Some(a), Some(z)) => PlacedEntity::Edge(a, z),
        _ => PlacedEntity::Unplaced,
    }
}

/// Face, edge and vertex mates shared by the merge stages; every id is operand-local.
/// Curves and surfaces are owned by their edge and face in the arena model, so they
/// have no mates of their own (see `boolean.merge_p2`).
#[derive(Debug, Default, Clone)]
pub struct Relations {
    /// Face mates in both directions; face Relate has no tolerance update.
    pub faces: MateMap<FaceId>,
    /// Edge mates in both directions.
    pub edges: MateMap<EdgeId>,
    /// Vertex mates in both directions.
    pub vertices: MateMap<VertexId>,
    /// Not upstream (WR-361): the primary edges `MergeEdge` made as copies of an
    /// other-operand edge with no mate (that operand's own edges), as against edges the
    /// intersection related. Only an edge here takes the other face's UV trim over
    /// (`boolean.merge_p2`'s `MakeFaceuse`).
    pub copied_edges: BTreeSet<EdgeId>,
}

impl Relations {
    /// `Relate(pBrepTopo, pOtherTopo)` for two edges ([`TopologyIntersector::relate`]'s
    /// edge branch on arena ids; CO-PORTED by `boolean.merge_p2`): the conflict checks,
    /// then (`SM_USE_OLDTOL`) each edge gets the other's tolerance when that is larger
    /// (`SmEdge::SetTolerance` with its defaults `TRUE, TRUE`), then the pair is stored.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when either edge already has a different mate (nothing changes);
    /// [`SolidError::NotFound`] for a dangling id; those of `SetTolerance`.
    pub fn relate_edges(
        &mut self,
        brep: &mut Brep,
        brep_edge: EdgeId,
        other: &mut Brep,
        other_edge: EdgeId,
    ) -> Result<()> {
        // check for conflicting existing mate relationships (#16098: the refusal places
        // the entity, its mate and the one asked for by their points)
        if let Some(mate) = self.edges.other(brep_edge).filter(|&e| e != other_edge) {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Brep,
                place_edge(brep, brep_edge),
                place_edge(other, mate),
                place_edge(other, other_edge),
            ));
        }
        if let Some(mate) = self.edges.primary(other_edge).filter(|&e| e != brep_edge) {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Other,
                place_edge(other, other_edge),
                place_edge(brep, mate),
                place_edge(brep, brep_edge),
            ));
        }

        // when objects are edges - set object tolerances to max(object1 tol, object2 tol)
        let tol1 = brep.edge(brep_edge)?.tolerance;
        let tol2 = other.edge(other_edge)?.tolerance;
        if tol1 < tol2 {
            edge::set_tolerance(brep, brep_edge, tol2, true, true)?;
        }
        let tol1 = brep.edge(brep_edge)?.tolerance;
        if tol2 < tol1 {
            edge::set_tolerance(other, other_edge, tol1, true, true)?;
        }

        // add the pair to the Ptr to Ptr map
        self.edges.record(brep_edge, other_edge)
    }

    /// `Relate(pBrepTopo, pOtherTopo)` for two faces (CO-PORTED by
    /// `boolean.merge_p2`): the conflict checks, then the pair is stored. Faces have no
    /// tolerance branch upstream.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when either face already has a different mate (nothing changes);
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn relate_faces(
        &mut self,
        brep: &Brep,
        brep_face: FaceId,
        other: &Brep,
        other_face: FaceId,
    ) -> Result<()> {
        brep.face(brep_face)?;
        other.face(other_face)?;
        self.faces.record(brep_face, other_face)
    }

    /// Move the typed mate store through a generic intersector operation, then
    /// restore it even when that operation fails. Geometry and proto state stay
    /// in the same intersector; no second live relationship store is retained.
    pub(crate) fn with_intersector<O, T>(
        &mut self,
        intersector: &mut TopologyIntersector<O>,
        encode: impl Fn(EntityRef, bool) -> O,
        decode: impl Fn(O) -> EntityRef,
        action: impl FnOnce(&mut TopologyIntersector<O>) -> Result<T>,
    ) -> Result<T>
    where
        O: ClassObject + SolutionObject + Ord,
    {
        let mut forward = BTreeMap::new();
        let mut reverse = BTreeMap::new();
        macro_rules! transfer {
            ($field:ident, $variant:ident) => {
                for (b, o) in std::mem::take(&mut self.$field.to_other) {
                    let b = encode(EntityRef::$variant(b), false);
                    let o = encode(EntityRef::$variant(o), true);
                    forward.insert(b, Some(o));
                }
                for (o, b) in std::mem::take(&mut self.$field.to_primary) {
                    let b = encode(EntityRef::$variant(b), false);
                    let o = encode(EntityRef::$variant(o), true);
                    reverse.insert(Some(o), b);
                }
            };
        }
        transfer!(faces, Face);
        transfer!(edges, Edge);
        transfer!(vertices, Vertex);
        intersector.b_to_o = Some(forward);
        intersector.o_to_b = Some(reverse);
        let result = action(intersector);
        // Preserve both actual projections, including changes made before an
        // error. All handles admitted here represent the same typed entities.
        let mut restore_error = None;
        if let Some(forward) = intersector.b_to_o.take() {
            for (b, o) in forward {
                if let Some(o) = o {
                    match (decode(b), decode(o)) {
                        (EntityRef::Face(b), EntityRef::Face(o)) => {
                            self.faces.to_other.insert(b, o);
                        }
                        (EntityRef::Edge(b), EntityRef::Edge(o)) => {
                            self.edges.to_other.insert(b, o);
                        }
                        (EntityRef::Vertex(b), EntityRef::Vertex(o)) => {
                            self.vertices.to_other.insert(b, o);
                        }
                        _ => {
                            restore_error = Some(SolidError::invalid_input(
                                OP_RELATE,
                                "mixed typed mate handles",
                            ));
                        }
                    }
                }
            }
        }
        if let Some(reverse) = intersector.o_to_b.take() {
            for (o, b) in reverse {
                if let Some(o) = o {
                    match (decode(o), decode(b)) {
                        (EntityRef::Face(o), EntityRef::Face(b)) => {
                            self.faces.to_primary.insert(o, b);
                        }
                        (EntityRef::Edge(o), EntityRef::Edge(b)) => {
                            self.edges.to_primary.insert(o, b);
                        }
                        (EntityRef::Vertex(o), EntityRef::Vertex(b)) => {
                            self.vertices.to_primary.insert(o, b);
                        }
                        _ => {
                            restore_error = Some(SolidError::invalid_input(
                                OP_RELATE,
                                "mixed typed mate handles",
                            ));
                        }
                    }
                }
            }
        }
        restore_error.map_or(result, Err)
    }

    /// `Relate(pBrepTopo, pOtherTopo)` for two vertices of the concrete [`Brep`]
    /// operands of the merge stages: [`TopologyIntersector::relate`]'s vertex branch
    /// on arena ids. The conflict checks come first; then (`SM_USE_OLDTOL`) each vertex
    /// gets the other's tolerance when that is larger (`SetTolerance` with its
    /// defaults `bUpdateOnlyIfLarger = TRUE`, `bCascadeToBndries = TRUE`); then the
    /// pair is stored in both directions.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when either vertex already has a different mate (nothing changes);
    /// [`SolidError::NotFound`] for a dangling id (upstream's `NER` of a null vertex).
    pub fn relate_vertices(
        &mut self,
        brep: &mut Brep,
        brep_vertex: VertexId,
        other: &mut Brep,
        other_vertex: VertexId,
    ) -> Result<()> {
        // check for conflicting existing mate relationships
        let oth = self.vertices.other(brep_vertex);
        let brp = self.vertices.primary(other_vertex);
        // (#16098: the refusal places the entity, its mate and the one asked for)
        if let Some(mate) = oth.filter(|&v| v != other_vertex) {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Brep,
                place_vertex(brep, brep_vertex),
                place_vertex(other, mate),
                place_vertex(other, other_vertex),
            ));
        }
        if let Some(mate) = brp.filter(|&v| v != brep_vertex) {
            return Err(SolidError::boolean_relate_conflict(
                OP_RELATE,
                RelateSide::Other,
                place_vertex(other, other_vertex),
                place_vertex(brep, mate),
                place_vertex(brep, brep_vertex),
            ));
        }

        // when objects are vertices - set object tolerances to max(object1 tol, object2 tol)
        let tol1 = vertex::tolerance(brep, brep_vertex)?;
        let tol2 = vertex::tolerance(other, other_vertex)?;
        if tol1 < tol2 {
            vertex::set_tolerance(brep, brep_vertex, tol2, true, true)?;
        }
        let tol1 = vertex::tolerance(brep, brep_vertex)?;
        if tol2 < tol1 {
            vertex::set_tolerance(other, other_vertex, tol1, true, true)?;
        }

        // add the pair to the Ptr to Ptr map
        self.vertices.record(brep_vertex, other_vertex)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn face_tree_is_reused_until_the_face_changes() {
        use crate::query::face::p2::{face_cache_tree, face_surface_cache};
        use crate::topology::edgeuse::p1::{self as eu, UvTrimCurveArg};

        let mut k = Kernel::default();
        let mut brep =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 3.0, 10.0)
                .unwrap();
        k.context.set_doing_boolean(true);
        let face = brep
            .faces()
            .ids()
            .find(|&face| {
                let surface = brep.face(face).unwrap().surface.as_ref().unwrap();
                !matches!(surface.kind(), SurfaceKind::Plane(_))
            })
            .unwrap();
        let solve_surface = (1, EntityRef::Face(face));
        let prepare = |brep: &mut Brep| {
            FaceCacheTarget {
                brep,
                face,
                surface: solve_surface,
                handles: Box::new(|entity| Ok((0, entity))),
                entities: Box::new(|(_, entity)| Ok(entity)),
            }
            .prepare_tree(&k)
            .unwrap()
        };
        let mut kept = face_surface_cache(&k, &mut brep, face).unwrap();
        face_cache_tree(&k, &mut brep, face, &mut kept.cache).unwrap();
        assert!(kept.cache.base().have_t_surface_cache);
        let initial = kept.cache.base().process_boundary_curves;
        // A state bit distinguishes the kept tree's copy from a fresh build.
        kept.cache.base_mut().process_boundary_curves = !initial;
        kept.release();

        let reused = prepare(&mut brep);
        assert!(matches!(reused, SolveTree::Kept(_)));
        let reused = reused.base();
        assert_eq!(reused.surface_handle(), Some(solve_surface));
        assert_eq!(reused.face().unwrap(), Some((0, EntityRef::Face(face))));
        assert_eq!(reused.process_boundary_curves, !initial);
        let tree = reused.tree().unwrap();
        let mut node_surfaces = tree.nodes().iter().filter_map(|node| match node.data {
            crate::geom::tree::NodeData::Surface(aux) => aux.surface,
            _ => None,
        });
        assert_eq!(node_surfaces.next(), Some(solve_surface));
        assert!(node_surfaces.all(|surface| surface == solve_surface));

        brep.set_editing_enabled(true);
        assert!(!prepare(&mut brep).base().have_t_surface_cache);
        brep.set_editing_enabled(false);

        let edgeuse = brep
            .edgeuses()
            .ids()
            .find(|&edgeuse| eu::face(&brep, edgeuse).unwrap() == Some(face))
            .unwrap();
        let trim = eu::uv_trim_curve(&brep, edgeuse)
            .unwrap()
            .0
            .unwrap()
            .clone_for_evaluation()
            .unwrap();
        eu::set_uv_trim_curve(
            &mut brep,
            edgeuse,
            UvTrimCurveArg::New(Box::new(trim)),
            0.0,
            true,
            None,
        )
        .unwrap();
        let rebuilt = prepare(&mut brep);
        assert!(matches!(rebuilt, SolveTree::Built(_)));
        let rebuilt = rebuilt.base();
        assert!(rebuilt.have_t_surface_cache && !rebuilt.face_was_modified);
        assert_eq!(rebuilt.process_boundary_curves, initial);
        // The solve's build became the kept tree, which the next solve reads.
        let kept = face_surface_cache(&k, &mut brep, face).unwrap();
        assert!(kept.cache.base().have_t_surface_cache);
        kept.release();
        assert!(matches!(prepare(&mut brep), SolveTree::Kept(_)));
    }

    #[test]
    fn trim_owner_is_found_through_the_edge_use_not_the_last_face() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let other = b.clone_standing_for_self().unwrap();
        let faces: Vec<FaceId> = b.faces().ids().collect();
        let (first, last) = (faces[0], faces[faces.len() - 1]);
        // an edge use of `first`'s loop
        let eu = b
            .edgeuses()
            .ids()
            .find(|&e| {
                crate::topology::edgeuse::p1::loopuse(&b, e)
                    .ok()
                    .flatten()
                    .and_then(|lu| crate::topology::loopuse::faceuse(&b, lu).ok().flatten())
                    .and_then(|fu| {
                        crate::topology::edgeuse::p1::faceuse_face(&b, fu)
                            .ok()
                            .flatten()
                    })
                    == Some(first)
            })
            .unwrap();
        // both faces resolved before the request, the owner first; the same face index
        // of an identical copy is resolved too and must be refused by identity
        let candidates = [(1u8, &b, first), (2, &b, last), (3, &other, first)];
        let on_b = |x: &Brep| core::ptr::eq(x, core::ptr::from_ref(&b));
        assert_eq!(trim_owner_face(&candidates, on_b, eu), Some(1));
        let reversed = [(3u8, &other, first), (2, &b, last), (1, &b, first)];
        assert_eq!(trim_owner_face(&reversed, on_b, eu), Some(1));
        assert_eq!(
            trim_owner_face(
                &candidates,
                |x| core::ptr::eq(x, core::ptr::from_ref(&other)),
                eu
            ),
            Some(3)
        );
        assert_eq!(trim_owner_face(&candidates[1..2], on_b, eu), None);
    }
    use super::*;

    /// #15718: two merged vertices 3 apart that each grow to 1.6 fit beside each other's
    /// old tolerance (1.6 + 1e-6 < 3) but not beside each other's grown one (3.2 > 3):
    /// judged together, the first is refused with 3 - 1.6 = 1.4 as the tolerance that
    /// fits. Alone, either fits.
    #[test]
    fn growths_are_judged_against_each_other_s_grown_tolerance() {
        let g = |vertex: u8, far: u8| Growth {
            vertex,
            tolerance: 1.6,
            reach: vec![(Some(far), 3.0, 1e-6), (None, 5.0, 1e-6)],
        };
        let both = [g(1, 2), g(2, 1)];
        let Some((v, needed, fits)) = first_reaching(&both) else {
            panic!("the overlapping growths are refused");
        };
        assert_eq!((v, needed), (1, 1.6));
        assert!((fits.unwrap() - 1.4).abs() < 1e-12, "{fits:?}");
        assert!(first_reaching(&both[..1]).is_none());
        assert!(first_reaching(&both[1..]).is_none());
        let nan = [Growth {
            vertex: 1u8,
            tolerance: 1.0,
            reach: vec![(None, f64::NAN, 0.0)],
        }];
        assert_eq!(first_reaching(&nan), Some((1, 1.0, None)));
    }

    /// A vertex of a definition that is not exactly placed takes its cover only while its
    /// ball stays clear of its far vertices, each at its grown tolerance: of two vertices 3
    /// apart, the one that needs 0.5 fits beside the other's stored 1e-6 but is judged
    /// against the 2.6 the other asks for (0.5 + 2.6 > 3), and that one against its 0.5
    /// (2.6 + 0.5 > 3): neither is covered, whichever comes first. Beside a certified
    /// growth of the far vertex to 1 the 0.5 fits (1.5 < 3), and a cover alone fits. A
    /// NaN distance fits nothing.
    #[test]
    fn a_cover_is_taken_only_while_its_ball_stays_clear() {
        let g = |vertex: u8, far: u8, tolerance: f64| Growth {
            vertex,
            tolerance,
            reach: vec![(Some(far), 3.0, 1e-6), (None, 5.0, 1e-6)],
        };
        assert_eq!(
            covers_staying_clear::<u8>(&[], &[vec![g(1, 2, 0.5)], vec![g(2, 1, 2.6)]]),
            vec![]
        );
        assert_eq!(
            covers_staying_clear::<u8>(&[], &[vec![g(2, 1, 2.6)], vec![g(1, 2, 0.5)]]),
            vec![]
        );
        assert_eq!(
            covers_staying_clear(&[g(2, 1, 1.0)], &[vec![g(1, 2, 0.5)]]),
            vec![(1, 0.5)]
        );
        assert_eq!(
            covers_staying_clear(&[], &[vec![g(2, 1, 2.6)]]),
            vec![(2, 2.6)]
        );
        let nan = [vec![Growth {
            vertex: 1u8,
            tolerance: 1.0,
            reach: vec![(None, f64::NAN, 0.0)],
        }]];
        assert_eq!(covers_staying_clear(&[], &nan), vec![]);
    }

    /// #19045 review: a far vertex is taken at the raise an edge growth cascades to it: the 1.6 beside a far vertex 3 away with a stored 0.2 fits, but
    /// not once an edge of that vertex grows to 1.5 (1.6 + 1.5 > 3). And the two vertices
    /// of one definition are judged at the tolerance `relate` gives both, the larger: of
    /// covers of 1.6 and 0.8, the 0.8 one with its far vertex 2 away (stored 0.05), both
    /// are taken at 1.6 (1.65 < 2); with that far vertex 1.2 away the 0.8 alone would fit
    /// (0.85 < 1.2) but the shared 1.6 does not (1.65 > 1.2), and neither is taken. A NaN
    /// cover refuses its group: its finite mate's cover is not given to it.
    #[test]
    fn a_cover_is_judged_at_its_cascaded_far_vertices_and_its_shared_tolerance() {
        let g = |vertex: u8, far: u8, apart: f64, stored: f64, tolerance: f64| Growth {
            vertex,
            tolerance,
            reach: vec![(Some(far), apart, stored)],
        };
        assert_eq!(
            covers_staying_clear(&[], &[vec![g(1, 2, 3.0, 0.2, 1.6)]]),
            vec![(1, 1.6)]
        );
        let raise = Growth {
            vertex: 2u8,
            tolerance: 1.5,
            reach: Vec::new(),
        };
        assert_eq!(
            covers_staying_clear(&[raise], &[vec![g(1, 2, 3.0, 0.2, 1.6)]]),
            vec![]
        );
        let members = |apart: f64| {
            vec![
                (g(1, 3, 5.0, 0.05, 1.6), 0.01),
                (g(2, 4, apart, 0.05, 0.8), 0.01),
            ]
        };
        let fits = shared_cover(members(2.0)).unwrap();
        assert_eq!(
            fits.iter()
                .map(|g| (g.vertex, g.tolerance))
                .collect::<Vec<_>>(),
            vec![(1, 1.6), (2, 1.6)]
        );
        assert_eq!(covers_staying_clear(&[], &[fits]), vec![(1, 1.6), (2, 1.6)]);
        assert_eq!(
            covers_staying_clear(&[], &[shared_cover(members(1.2)).unwrap()]),
            vec![]
        );
        // a member whose stored tolerance is past the shared one is not raised
        assert_eq!(
            shared_cover(vec![(g(1, 2, 3.0, 0.0, 0.5), 0.7)]).map(|v| v.len()),
            Some(0)
        );
        // a NaN cover refuses its group, alone or beside a finite mate
        assert!(shared_cover(vec![(g(1, 2, 3.0, 0.0, f64::NAN), 0.0)]).is_none());
        assert!(shared_cover(vec![
            (g(1, 3, 5.0, 0.05, 1.6), 0.01),
            (g(2, 4, 5.0, 0.05, f64::NAN), 0.01),
        ])
        .is_none());
    }

    /// #19114 review: the raise an exact edge growth cascades to its far end B is judged
    /// like a growth of B and of every vertex B becomes one with, each against its own far
    /// vertices from its own point. B raised to 0.6 beside C 0.7 away (stored 0.2) is
    /// refused (0.8 > 0.7), and fits with C 1.0 away; B's mate B2, raised with it, is
    /// refused beside its own far vertex D 0.62 away (stored 0.05: 0.65 > 0.62) although B
    /// fits. A raise at or below a vertex's stored tolerance gives it no growth.
    #[test]
    fn a_cascaded_raise_is_judged_at_every_vertex_it_becomes_one_with() {
        const B: u8 = 2;
        const B2: u8 = 3;
        const C: u8 = 4;
        const D: u8 = 5;
        let reaches = |bc: f64, b2d: f64| {
            move |m: u8, _: &[u8]| -> Result<Option<(Reach<u8>, f64)>> {
                Ok(match m {
                    B => Some((vec![(Some(C), bc, 0.2)], 0.1)),
                    B2 => Some((vec![(Some(D), b2d, 0.05)], 0.1)),
                    _ => None,
                })
            }
        };
        let alone = BTreeMap::new();
        let raised = |bc: f64| raise_growths(&[(B, 0.6)], &alone, reaches(bc, 5.0)).unwrap();
        let refused = raised(0.7);
        assert_eq!(refused.len(), 1);
        assert_eq!(
            first_reaching(&refused).map(|(at, needed, _)| (at, needed)),
            Some((B, 0.6))
        );
        assert!(first_reaching(&raised(1.0)).is_none());

        let merged = BTreeMap::from([(B, vec![B, B2]), (B2, vec![B2, B])]);
        let both = raise_growths(&[(B, 0.6)], &merged, reaches(1.0, 0.62)).unwrap();
        assert_eq!(
            both.iter()
                .map(|g| (g.vertex, g.tolerance))
                .collect::<Vec<_>>(),
            vec![(B, 0.6), (B2, 0.6)]
        );
        assert_eq!(
            first_reaching(&both).map(|(at, needed, _)| (at, needed)),
            Some((B2, 0.6))
        );
        let clear = raise_growths(&[(B, 0.6)], &merged, reaches(1.0, 1.0)).unwrap();
        assert!(first_reaching(&clear).is_none());
        assert!(raise_growths(&[(B, 0.1)], &merged, reaches(0.7, 0.62))
            .unwrap()
            .is_empty());
    }

    /// WR-306 (#17888 review): the raise that makes each vertex of an absorbing pair cover
    /// the other is judged like the certified gaps' growths. The pair is the origin corner of
    /// a unit box (B-rep 1) and of a 0.5 box (B-rep 2); they become one vertex, so a raise of
    /// either is refused once its ball reaches the far end of an edge of either box: 0.4
    /// fits, 0.6 reaches the 0.5 box's corners (a tolerance below about 0.5 fits), whichever
    /// side grows, and a NaN raise is refused. A side at or below its stored tolerance does
    /// not grow.
    #[test]
    fn an_absorbed_pair_raise_may_not_reach_a_far_vertex_of_either() {
        let mut k = Kernel::default();
        let a = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 0.5, 0.5, 0.5)
            .unwrap();
        let at_origin = |x: &Brep| {
            crate::topology::brep::p1::vertices(x, None)
                .unwrap()
                .into_iter()
                .find(|&v| x.vertex(v).unwrap().point == Point3::ZERO)
                .unwrap()
        };
        let (va, vb) = (at_origin(&a), at_origin(&b));
        let growths =
            |ra: f64, rb: f64| absorbed_pair_growths([(&a, va, ra), (&b, vb, rb)]).unwrap();

        let fits = growths(0.4, 0.0);
        assert_eq!(fits.len(), 1, "only the raised side grows");
        assert_eq!(fits[0].reach.len(), 6, "three edges of each box");
        assert!(first_reaching(&fits).is_none());

        for (ra, rb, side, v) in [(0.6, 0.0, 0, va), (0.0, 0.6, 1, vb)] {
            let Some((at, needed, Some(below))) = first_reaching(&growths(ra, rb)) else {
                panic!("a 0.6 ball reaches the 0.5 box's corners");
            };
            assert_eq!((at, needed), ((side, v), 0.6));
            assert!(below > 0.49 && below < 0.5, "{below}");
        }
        assert!(growths(0.0, 0.0).is_empty());
        let nan = growths(f64::NAN, 0.0);
        assert_eq!(first_reaching(&nan).map(|(at, _, _)| at), Some((0, va)));
    }
    use crate::geom::extent1d::Extent1d;
    use crate::geom::solution_array::{Solution, SolutionArray};
    use crate::math::Vec3;

    /// A handle: a kind and an index.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    struct H(u8, u32);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            match self.0 {
                0 => ClassObjectKind::Vertex,
                1 => ClassObjectKind::Edge,
                2 => ClassObjectKind::Face,
                _ => ClassObjectKind::Other,
            }
        }
    }

    impl SolutionObject for H {
        fn kind(&self) -> ObjectKind {
            match self.0 {
                0 => ObjectKind::Vertex,
                1 => ObjectKind::Edge,
                2 => ObjectKind::Face,
                _ => ObjectKind::Other,
            }
        }
    }

    const V0: H = H(0, 0);
    const V1: H = H(0, 1);
    const E0: H = H(1, 0);
    const E1: H = H(1, 1);
    const F0: H = H(2, 0);
    const F1: H = H(2, 1);

    struct Curves(Vec<Curve>);

    impl ClassGeometry<H> for Curves {
        fn curve(&self, o: H) -> Option<&Curve> {
            self.0.get(o.1 as usize)
        }
        fn surface(&self, _o: H) -> Option<&Surface> {
            None
        }
        fn volume(&self, _o: H) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, _o: H) -> Option<Point3> {
            None
        }
    }

    #[test]
    fn intersection_edge_copies_each_faces_uv_with_its_parameterisation() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};

        let k = Kernel::default();
        let domain = Extent1d::from_min_max(-3.0, 7.0);
        let mut curves = Vec::new();
        // One curved 3D intersection and two different surface parameterisations.
        for (dim, y, z) in [(3, 2.0, 4.0), (2, 0.25, NOZ), (2, -2.0, NOZ)] {
            curves.push(Curve::from(
                BSplineCurve::from_data(
                    dim,
                    2,
                    5,
                    2,
                    &[
                        CPoint::new(0.0, y, z, NOW),
                        CPoint::new(0.5, y + 0.5, z, NOW),
                        CPoint::new(1.0, y, z, NOW),
                    ],
                    &[-3.0, -3.0, -3.0, 7.0, 7.0, 7.0],
                )
                .unwrap(),
            ));
        }
        let geometry = Curves(curves);
        // Two subintervals can consume independent copies of the same trace.
        for (face_uv, interval) in [
            (H(4, 1), Extent1d::from_min_max(-2.0, 1.0)),
            (H(4, 2), Extent1d::from_min_max(1.0, 6.0)),
        ] {
            let cc = new_curve_classification(&k, H(4, 0), &domain, Some(face_uv), 1e-6).unwrap();
            let (mut xyz, uv) = copy_intersection_edge_curves(&k, &geometry, &cc).unwrap();
            let mut uv = uv.unwrap();
            assert_eq!(xyz.natural_interval(), domain);
            assert_eq!(uv.natural_interval(), domain);
            for t in [interval.min(), interval.mid(), interval.max()] {
                assert_eq!(
                    xyz.evaluate_point(&k, t).unwrap(),
                    geometry.0[0].evaluate_point(&k, t).unwrap()
                );
                assert_eq!(
                    uv.evaluate_point(&k, t).unwrap(),
                    geometry
                        .curve(face_uv)
                        .unwrap()
                        .evaluate_point(&k, t)
                        .unwrap()
                );
            }
            let mut ivl = interval;
            xyz.trim(
                &k,
                &mut ivl,
                crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
            )
            .unwrap();
            uv.trim(
                &k,
                &mut ivl,
                crate::nurbs::b_spline_curve_n_lib::TrimMode::Notify,
            )
            .unwrap();
            assert_eq!(geometry.0[0].natural_interval(), domain);
            assert_eq!(geometry.curve(face_uv).unwrap().natural_interval(), domain);
        }
    }

    #[test]
    fn intersection_edge_projects_only_when_current_uv_is_unavailable() {
        let k = Kernel::default();
        let curve = Curve::from(crate::curve::line::Line::from_points(
            Vec3::ZERO,
            Vec3::new(1.0, 1.0, 0.0),
            3,
        ));
        let domain = curve.natural_interval();
        let geometry = Curves(vec![curve]);
        let mut cc = new_curve_classification(&k, H(4, 0), &domain, None, 1e-6).unwrap();
        assert!(copy_intersection_edge_curves(&k, &geometry, &cc)
            .unwrap()
            .1
            .is_none());
        cc.set_uv_curve1(Some(H(4, 99)));
        assert!(matches!(
            copy_intersection_edge_curves(&k, &geometry, &cc),
            Err(SolidError::InvalidInput { .. })
        ));
        cc.set_uv_curve1(Some(H(4, 0)));
        cc.set_intersect_data(None, None, None, false, None);
        assert_eq!(cc.any_uv_curve1(), Some(H(4, 0)));
        assert_eq!(cc.uv_curve1(), None);
        assert!(copy_intersection_edge_curves(&k, &geometry, &cc)
            .unwrap()
            .1
            .is_none());
    }

    #[test]
    fn intersection_uv_copy_preserves_analytic_kind() {
        let k = Kernel::default();
        let xyz = Curve::from(crate::curve::line::Line::from_points(
            Vec3::ZERO,
            Vec3::new(1.0, 1.0, 0.0),
            3,
        ));
        let uv = Curve::from(crate::curve::line::Line::from_points(
            Vec3::new(2.0, 3.0, 0.0),
            Vec3::new(4.0, 5.0, 0.0),
            2,
        ));
        let domain = xyz.natural_interval();
        let geometry = Curves(vec![xyz, uv]);
        let cc = new_curve_classification(&k, H(4, 0), &domain, Some(H(4, 1)), 1e-6).unwrap();
        let (_, copy) = copy_intersection_edge_curves(&k, &geometry, &cc).unwrap();
        let copy = copy.unwrap();
        assert!(matches!(copy.kind(), CurveKind::Line(_)));
        for t in [domain.min(), domain.mid(), domain.max()] {
            assert_eq!(
                copy.evaluate_point(&k, t).unwrap(),
                geometry.0[1].evaluate_point(&k, t).unwrap()
            );
        }
    }

    #[test]
    fn mates_follow_the_maps() {
        let mut ti: TopologyIntersector<H> =
            TopologyIntersector::new(Some(H(9, 0)), Some(H(9, 1)), 1e-5, 0.1);
        assert!(ti.other_mate(Some(F0)).is_none());
        assert!(!ti.is_mated_pair(Some(F0), Some(F1)));
        // faces have no tolerance handling: no B-rep access needed
        let b_to_o = ti.b_to_o.as_mut().unwrap();
        b_to_o.insert(F0, Some(F1));
        ti.o_to_b.as_mut().unwrap().insert(Some(F1), F0);
        assert_eq!(ti.other_mate(Some(F0)), Some(F1));
        assert_eq!(ti.this_mate(Some(F1)), Some(F0));
        assert_eq!(ti.brep_mate(Some(F1)), Some(F0));
        assert!(ti.is_mated_pair(Some(F0), Some(F1)));
        assert!(!ti.is_mated_pair(None, Some(F1)));
        assert_eq!(
            ti.mapped_brep_objects(ClassObjectKind::Face).unwrap(),
            vec![F0]
        );
        assert!(ti
            .mapped_brep_objects(ClassObjectKind::Edge)
            .unwrap()
            .is_empty());
        ti.set_subset(&[F0]);
        ti.clear_relationships().unwrap();
        assert_eq!(ti.other_mate(Some(F0)), None);
        assert_eq!(ti.this_mate(Some(F1)), None);
        assert_eq!(ti.primary_brep(), Some(H(9, 0)));
        assert!(ti.subset().unwrap().contains(&F0));
    }

    #[test]
    fn context_only_intersector_has_no_maps() {
        let ti: TopologyIntersector<H> = TopologyIntersector::with_context();
        assert!(ti.other_mate(Some(F0)).is_none());
        assert!(ti.brep_mate(Some(F0)).is_none());
        assert!(matches!(
            ti.mapped_brep_objects(ClassObjectKind::Face),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(ti.skip_manifold_edges && ti.intersect_wire_edges && !ti.skip_ssi);
    }

    #[test]
    fn subset_is_a_set() {
        let mut ti: TopologyIntersector<H> = TopologyIntersector::with_context();
        assert!(ti.subset().is_none());
        ti.set_subset(&[E1, E0, E1]);
        let s = ti.subset().unwrap();
        assert_eq!(s.iter().copied().collect::<Vec<_>>(), vec![E0, E1]);
        ti.set_subset(&[]);
        assert!(ti.subset().is_none());
    }

    #[test]
    fn mid_point_fixup_resets_mismatched_edges() {
        let mut ti: TopologyIntersector<H> = TopologyIntersector::new(None, None, 1e-5, 0.1);
        ti.b_to_o.as_mut().unwrap().insert(E0, Some(E1));
        ti.o_to_b.as_mut().unwrap().insert(Some(E1), E0);
        let mut pc_b = PointClassification::new(1e-5);
        pc_b.set_class_object(PointClassType::Edge, Some(E0));
        let mut pc_o = PointClassification::new(1e-5);
        pc_o.set_class_object(PointClassType::Edge, Some(H(1, 7)));
        ti.fixup_mid_point_class_mates(3, &mut pc_b, &mut pc_o, None);
        assert_eq!(pc_b.point_class(), PointClassType::Unknown);
        assert_eq!(pc_o.point_class(), PointClassType::Unknown);

        // matching mates are left alone
        let mut pc_b = PointClassification::new(1e-5);
        pc_b.set_class_object(PointClassType::Edge, Some(E0));
        let mut pc_o = PointClassification::new(1e-5);
        pc_o.set_class_object(PointClassType::Edge, Some(E1));
        ti.fixup_mid_point_class_mates(3, &mut pc_b, &mut pc_o, None);
        assert_eq!(pc_b.point_class(), PointClassType::Edge);

        // vertices never reset
        let mut pc_b = PointClassification::new(1e-5);
        pc_b.set_class_object(PointClassType::Vertex, Some(V0));
        ti.b_to_o.as_mut().unwrap().insert(V0, Some(V1));
        let mut pc_o = PointClassification::new(1e-5);
        pc_o.set_class_object(PointClassType::Vertex, Some(H(0, 5)));
        ti.fixup_mid_point_class_mates(3, &mut pc_b, &mut pc_o, None);
        assert_eq!(pc_b.point_class(), PointClassType::Vertex);
        ti.fixup_end_point_class_mates(3, &mut pc_b, &mut pc_o, None);
        assert_eq!(pc_b.point_class(), PointClassType::Vertex);
    }

    #[test]
    fn lowest_dimension_solution() {
        let mut sols: SolutionArray<H> = SolutionArray::with_capacity(4);
        let mut s = Solution::default();
        s.objects[0] = Some(F0);
        sols.add(&s);
        s.objects[0] = Some(E0);
        sols.add(&s);
        s.objects[0] = Some(V0);
        sols.add(&s);
        s.objects[0] = Some(E1);
        sols.add(&s);
        assert_eq!(find_first_lowest_dimension_sol(&sols).unwrap(), 2);
        sols.remove_at(2, 1);
        assert_eq!(find_first_lowest_dimension_sol(&sols).unwrap(), 1);
        sols.remove_at(1, 2);
        // a single solution is used whatever it is
        assert_eq!(find_first_lowest_dimension_sol(&sols).unwrap(), 0);
        let empty: SolutionArray<H> = SolutionArray::with_capacity(0);
        assert_eq!(find_first_lowest_dimension_sol(&empty).unwrap(), 0);
        let _ = Extent1d::new();
        assert!(can_imprint(PointClassType::Region) && !can_imprint(PointClassType::Curve));
    }

    #[test]
    fn table_destroy_lists_curves() {
        let mut table: IntersectionTable<H> = IntersectionTable::default();
        table.brep_surfaces.push(Some(H(3, 0)));
        table.other_surfaces.push(None);
        table.results.push(IntersectionResults::default());
        table.brep_surfaces.push(Some(H(3, 0)));
        table.other_surfaces.push(Some(H(3, 1)));
        table.results.push(IntersectionResults {
            curves: Some(IntersectionCurves {
                curves_3d: vec![Some(H(4, 0)), Some(H(4, 1))],
                uv_curves1: vec![None, Some(H(4, 2))],
                uv_curves2: vec![Some(H(4, 3)), None],
                curve_types: vec![TsectCurveType::Crossing; 2],
                deviations: vec![0.0; 2],
            }),
        });
        let mut ti: TopologyIntersector<H> = TopologyIntersector::with_context();
        ti.set_intersection_table(Some(table));
        let deleted = ti.clear_existing_ssi();
        assert_eq!(deleted, vec![H(4, 0), H(4, 3), H(4, 1), H(4, 2)]);
        assert!(ti.intersection_table().is_none());
        assert!(ti.clear_existing_ssi().is_empty());
    }

    #[test]
    fn conflicts_leave_both_directions_unchanged() {
        let mut m = MateMap::default();
        m.record(1, 8).unwrap();
        m.record(1, 8).unwrap();
        assert!(m.record(1, 9).is_err());
        assert!(m.record(2, 8).is_err());
        assert_eq!(m.other(1), Some(8));
        assert_eq!(m.primary(8), Some(1));
        assert_eq!(m.other(2), None);
        assert_eq!(m.primary(9), None);
    }

    #[test]
    fn a_tolerance_update_below_zero_is_a_no_op_and_other_errors_stay() {
        use super::*;
        use crate::geom::tol::{update_object_tolerance, TopologyToUpdate};
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let v = b.vertices().ids().next().unwrap();
        let e = b.edges().ids().next().unwrap();
        let f = b.faces().ids().next().unwrap();
        let before = (
            vertex::tolerance(&b, v).unwrap(),
            edge::tolerance(&b, e).unwrap(),
            crate::topology::face::p2::tolerance(&b, f).unwrap(),
        );
        // the gaps the four moved rows record (1e-15 and below) and exact zero, with and
        // without the gap pass
        for (gap, check_gaps) in [
            (0.0, false),
            (1.0e-15, true),
            (4.9e-15, false),
            (9.9e-13, true),
        ] {
            for topo in [
                TopologyToUpdate::Vertex(v),
                TopologyToUpdate::Edge(e),
                TopologyToUpdate::Face(f),
            ] {
                let r = update_object_tolerance(&k, &mut b, Some(topo), gap, 0.0, check_gaps);
                assert!(r.is_err(), "{gap} is refused as too small");
                assert_eq!(tolerance_updated(gap, r), Ok(()));
            }
        }
        let after = (
            vertex::tolerance(&b, v).unwrap(),
            edge::tolerance(&b, e).unwrap(),
            crate::topology::face::p2::tolerance(&b, f).unwrap(),
        );
        assert_eq!(after, before);
        assert_eq!(
            (
                b.faces().ids().count(),
                b.edges().ids().count(),
                b.vertices().ids().count()
            ),
            (6, 12, 8)
        );
        // the boundary: 1.001 * gap at SM_EFF_ZERO is a real update
        let r = update_object_tolerance(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            1.0e-12,
            0.0,
            false,
        );
        assert!(r.is_ok(), "{r:?}");
        assert!(vertex::tolerance(&b, v).unwrap() >= 1.001e-12);
        // a NaN gap reads as the tolerance 0 and is refused; that refusal stays
        let r = update_object_tolerance(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            f64::NAN,
            0.0,
            false,
        );
        assert!(tolerance_updated(f64::NAN, r).is_err());
        let other = SolidError::invalid_input("test", "another failure");
        assert_eq!(tolerance_updated(0.0, Err(other.clone())), Err(other));
    }

    #[test]
    fn a_constructed_tolerance_grows_only_to_the_bound_its_inputs_certify() {
        use crate::error::geom::GeomFailure;
        use crate::geom::tol::{update_object_tolerance_within, TopologyToUpdate};
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let v = b.vertices().ids().next().unwrap();
        let tol = vertex::tolerance(&b, v).unwrap();

        // At the bound, gap == current + neighbour: the vertex grows to the bound exactly.
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            2.0 * tol,
            0.0,
            false,
            tol,
        );
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(vertex::tolerance(&b, v).unwrap(), 2.0 * tol);

        // Within the bound, the 1.001 gap margin is capped at the bound.
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            3.0 * tol - tol * 1.0e-3,
            0.0,
            false,
            tol,
        );
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(vertex::tolerance(&b, v).unwrap(), 3.0 * tol);

        // Past the bound, the update is refused by name and the vertex does not move.
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            4.5 * tol,
            0.0,
            false,
            tol,
        );
        let e = r.unwrap_err();
        assert!(
            matches!(
                e.geom_failure(),
                Some(GeomFailure::ToleranceGrowthPastBound { .. })
            ),
            "{e:?}"
        );
        assert_eq!(vertex::tolerance(&b, v).unwrap(), 3.0 * tol);

        // A NaN gap has no certificate and is refused too.
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            f64::NAN,
            1.0,
            false,
            1.0,
        );
        assert!(matches!(
            r.unwrap_err().geom_failure(),
            Some(GeomFailure::ToleranceGrowthPastBound { .. })
        ));

        // The coincident-face deletion passes the deleted face's tolerance as the
        // survivor's inherited floor (`this_tol`) and the smaller of the two pre-update
        // tolerances as the neighbour, so the bound is `sav_tol + old_tol`: a gap past
        // that sum is refused, and one at it is accepted with the survivor capped at it.
        let f = b.faces().ids().next().unwrap();
        let sav_tol = crate::topology::face::p2::tolerance(&b, f).unwrap();
        let del_tol = 4.0 * sav_tol;
        let neighbour = f64::min(sav_tol, del_tol);
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Face(f)),
            6.0 * sav_tol,
            del_tol,
            false,
            neighbour,
        );
        assert!(matches!(
            r.unwrap_err().geom_failure(),
            Some(GeomFailure::ToleranceGrowthPastBound { .. })
        ));
        assert_eq!(
            crate::topology::face::p2::tolerance(&b, f).unwrap(),
            sav_tol
        );
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Face(f)),
            5.0 * sav_tol,
            del_tol,
            false,
            neighbour,
        );
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(
            crate::topology::face::p2::tolerance(&b, f).unwrap(),
            5.0 * sav_tol
        );

        // Imported data (an infinite bound) keeps the unbounded growth.
        let r = update_object_tolerance_within(
            &k,
            &mut b,
            Some(TopologyToUpdate::Vertex(v)),
            1.0e-3,
            0.0,
            false,
            f64::INFINITY,
        );
        assert!(r.is_ok(), "{r:?}");
        assert!(vertex::tolerance(&b, v).unwrap() >= 1.001e-3);
    }
}
