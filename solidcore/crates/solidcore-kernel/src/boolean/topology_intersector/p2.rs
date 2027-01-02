//! Topology intersector, part 2: registering existing surface/surface intersections,
//! the mate-map edits (squeezing re-mated vertices, removing relationships, deleting
//! faces, closing gaps), the `IntersectInsertRelate` driver with its topology
//! intersection and relationship stages, the classification-pair fix-ups, the
//! edge/edge and edge/face-coincidence internal-use methods and the co-ported
//! intersection-loop closing (`CloseIntersectionLoop` with its `IIREdgeBrep`).
//!
//! Upstream: `source/SMLib/src/SmTopologyIntersector.cpp`,
//! `source/SMLib/inc/SmTopologyIntersector.h`.
//!
//! | Rust                                                  | Upstream                      |
//! |-------------------------------------------------------|-------------------------------|
//! | [`TopologyIntersector::register_existing_ssi`]        | `RegisterExistingSSI`         |
//! | [`TopologyIntersector::check_for_squeeze_vertices`]   | `CheckForSqueezeVertices`     |
//! | [`TopologyIntersector::check_for_squeeze_vertices_into`] | the same, appending to the caller's lists |
//! | [`SqueezeVertices`]                                   | its three out-lists           |
//! | [`TopologyIntersector::delete_faces`]                 | `DeleteFaces`                 |
//! | [`TopologyIntersector::fix_gaps`]                     | `FixGaps`                     |
//! | [`FixGaps`]                                           | its out-params                |
//! | [`TopologyIntersector::remove_relationship`]          | `RemoveRelationship`          |
//! | [`TopologyIntersector::intersect_insert_relate`]      | `IntersectInsertRelate`       |
//! | [`TopologyIntersector::intersect_topology`]           | `IntersectTopology`           |
//! | [`TopologyIntersector::set_relationships`]            | `SetRelationships`            |
//! | [`TopologyIntersector::fixup_class_mates`]            | `FixupClassMates`             |
//! | [`TopologyIntersector::fixup_split_vertex_pair`]      | `FixupSplitVertexPair`        |
//! | [`TopologyIntersector::edge_edge_intersect`]          | `EdgeEdgeIntersect`           |
//! | [`EdgeEdgeIntersect`]                                 | its out-params                |
//! | [`TopologyIntersector::edge_face_coincidence`]        | `EdgeFaceCoincidence`         |
//! | [`EdgeFaceCoincidence`]                               | its out-params                |
//! | [`TopologyIntersector::close_intersection_loop`]      | `CloseIntersectionLoop` (co-ported) |
//! | [`TopologyIntersector::iir_edge_brep`]                | `IIREdgeBrep` (co-ported)     |
//! | [`DeletedTopology`]                                   | `IIREdgeBrep`'s deleted-topology outputs |
//! | [`IntersectorBrepP2`]                                 | the `SmVertex` walks these use |
//! | [`MapMates`]                                          | `GetOtherMate` / `RemoveRelationship` for `SmProtoTopologyManager::GlueCoincidentBrepVertices` |
//!
//! The two constructors are in [`p1`](super::p1) (co-ported there). `CloseIntersectionLoop`
//! (`SmTopologyIntersector.cpp:6108-6368`, called from `SmMerge.cpp:2961`) and its only
//! callee `IIREdgeBrep` (`:2836-2971`) are listed by no unit in `units.json`; they are
//! co-ported here.
//!
//! Deviations:
//! - **Deleted gap edges (issue #432).** As tangency-labs/smlib be3fc10,
//!   `FixGaps` unmates each deleted edge even when only one B-rep deletes an edge.
//!   The pinned reference leaves that edge in the maps and later reads freed memory.
//! - **Handles and B-reps** as in [`p1`](super::p1): objects are handles `O`, the
//!   B-reps are read and edited through [`IntersectorBrep`] plus [`IntersectorBrepP2`]
//!   (`SmVertex::GetEdges` / `GetFaces`, `SmBrep::GetFaces` /
//!   `CombineCoincidentVertices`). `IntersectInsertRelate`
//!   takes the handle the manager stores for the intersector (`pTI`).
//! - **Out-params** become return values ([`SqueezeVertices`], [`FixGaps`],
//!   [`EdgeEdgeIntersect`], [`EdgeFaceCoincidence`], `bool` for
//!   `bChangedClassifications`); on an error status the partly filled out-lists are
//!   not returned, except by `check_for_squeeze_vertices_into`, which appends to the
//!   caller's lists as upstream does (a failure after the first conflict keeps its
//!   appends). The `NotUsed` `bMakingManifoldSolid` of `EdgeEdgeIntersect` is kept.
//! - **Not upstream (WR-527, #1526).** `IntersectTopology` skips a face pair whose face boxes are disjoint by the
//!   intersection tolerance (the fork's tangency-labs/smlib@60b1c6a). It then visits,
//!   for each face of the B-rep, only the faces of the other B-rep a box search
//!   (`SpatialIndex`) finds not disjoint from its box, in ascending order (the fork's
//!   tangency-labs/smlib@84a7998): a superset of the pairs the box test keeps, so the
//!   pairs processed and their order are the same, and a join of two bodies of n faces
//!   no longer walks all n^2 pairs to skip them. With an intersection table registered
//!   every pair is still visited (its lookup copies curves before the box test).
//! - **Work count** (the SolidCraft fork's `SmWorkCounters`, tangency-labs/smlib@2e9e6b2):
//!   each face pair the face loop of `IntersectTopology` visits adds one to
//!   [`WorkCounters::face_pairs`](crate::kernel::WorkCounters::face_pairs). It changes no
//!   result.
//! - **Not upstream (WR-528).** `CloseIntersectionLoop` relates the target edge to the
//!   sole other edge between the mated vertices only when its midpoint drops within the
//!   edges' tolerance (the fork's tangency-labs/smlib@e881cdb).
//! - **Deleted curves.** `IntersectTopology` and `IntersectInsertRelate` return the
//!   curve handles deleted (by `SplitIntersectingProtoEdges`, the resolution, the
//!   imprint and the manager's destructor), as [`p1`](super::p1) does.
//! - **A failed imprint** (SolidCraft fix, tangency-labs/smlib af8db37, UB-242).
//!   Upstream's `IntersectInsertRelate` reports a failure of `ImprintIntersections`
//!   and then overwrites its status with that of `SetRelationships`, so the boolean
//!   goes on with both B-reps half imprinted (upstream: reads of freed vertex uses).
//!   The port deletes the manager and returns the imprint's error, unless every
//!   failing imprint stopped before editing a B-rep (an edge definition without a
//!   final vertex, or whose `MakeEdgeInFace` finds no vertex sector) or the only
//!   other failure is `GlueCoincidentBrepVertices`: the port then goes on as upstream.
//! - **Statuses upstream ignores** (`SmBrep` edits whose status is unchecked,
//!   `RemoveRelationship` in `DeleteFaces` / `FixGaps`, bounding boxes, `DropPoint`,
//!   `SimpleCoincidenceChecker`, `CalculateUVDomainFromUVTrimCurves`, `Relate` in
//!   `SetRelationships`, the shell-vertex and wire-edge intersections of
//!   `IntersectTopology`) are ignored through `ignore_soft`, except
//!   [`SolidError::Unported`] and [`SolidError::InvalidInput`]; the ignored call's
//!   outputs keep their initial values (a failed `DropPoint` is "no drop point", a
//!   failed coincidence check "not coincident").
//! - **Face-pair interval edges** (not upstream, #18927): a failed step of
//!   `FindOrCreateProtoEdge` for an interval of a face pair's intersection refuses with
//!   [`BooleanFailure::IntervalEdgeNotMade`], its error the cause, where upstream leaves
//!   the intersection without that edge (`find_or_create_needed_proto_edge`).
//! - **Curve ownership.** `EdgeFaceCoincidence` resets the curve's owner to the
//!   original edge after `MakeEdgeInFace`; the port has no curve owners (the curve
//!   copy is a new handle), so there is nothing to reset.
//! - **Callees not ported yet** are private stubs returning [`SolidError::Unported`],
//!   each tagged `UNPORTED(<unit>)`:
//!   `SmFace::Point3DClassify` (`query.face_p1`) and the stub of [`p1`](super::p1)
//!   for `SmFace::FaceIntersect` (`topology.face_p3`). `SmFace::GetEdges` /
//!   `GetVertices` / `GetBrep` go through [`IntersectorBrep::face_edges`] and siblings. The code after a stub is ported in
//!   full. `SmBrep::DeleteEdge` / `DeleteVertex` (`topology.brep_p4`) go through
//!   [`IntersectorBrep::brep_delete_edge`] / [`IntersectorBrep::brep_delete_vertex`].
//!   `SmBrep::GlueEdgesGeneral` (`topology.brep_p7`) goes through
//!   [`IntersectorBrep::brep_glue_edges_general`] and `SmBrep::MakeEdgeInFace`
//!   (`topology.brep_p5`) through part 1's `brep_make_edge_in_face`, as in part 1;
//!   `SmBrep::CombineCoincidentVertices` (`topology.brep_p5`) goes through
//!   [`IntersectorBrepP2::brep_combine_coincident_vertices`].
//! - **Undefined behaviour upstream** (a null or deleted object dereferenced, an
//!   index past a list, a vertex mated to a non-vertex used as a vertex) is
//!   [`SolidError::InvalidInput`].
//! - **Bounds.** `EdgeEdgeIntersect` appends every split edge to its working lists;
//!   past [`MAX_EDGE_LIST`] edges it fails with `SM_ERR` (upstream is unbounded).
//!   `FixupClassMates` restarts its loop after each `FixupSplitVertexPair` change;
//!   each change removes an interval, so it restarts at most `size` times.
//! - `SM_USE_OLDTOL` is the reference build's setting: `GetGap3d()` and
//!   `GetDeviation()` are the same stored gap, so the swapped `#ifdef`s of
//!   `FixupSplitVertexPair` read the same value. The `sbRelateFaces` block of
//!   `SetRelationships` is compiled out (`FALSE`); `SM_DEBUG_CODE` / `SM_USE_TBB`
//!   blocks are not built upstream and not ported.
//! - **Not upstream (#16935).** `CloseIntersectionLoop` tries first the unmated edges whose
//!   far vertex ends the intersection loop too (it is mated and only one of its edges is),
//!   then the others, each group in upstream's order. A gap lies between two ends of the
//!   loop; an edge from one end to a vertex the loop already passes through leaves the
//!   other end open and gives that vertex a third common edge. Upstream took the first
//!   edge in the vertex's order: where a 5 mm round's cylinder grazed a 1 mm round and the
//!   corner patch beside it within the tolerance, the gap at the corner was "closed" up the
//!   round's tangent line, and the round's own end stayed open.
//! - **Not upstream (#17200).** `IIREdgeBrep` reports what its `MergeCurveClasses` deleted
//!   also when the merge fails after squeezing (it sets `m_bTopologyDeleted` and fills the
//!   deletion lists before returning the status), and `CloseIntersectionLoop` passes those
//!   deletions on before its error. Upstream's `SER` returned before setting the flag, so
//!   `SmMerge::MarkCommon` kept the squeezed vertex as a loop end and `FixGaps` read it once
//!   deleted (#1036's coincident skins).
//! - **Not upstream (#17118).** `SetRelationships` relates a vertex once per proto vertex. When
//!   a second definition of the proto vertex gives the vertex another image in the other
//!   B-rep, within the tolerance and with no edge between the two images, the second image
//!   is combined into the first (`combine_images_of_one_vertex`). Upstream's `Relate` failed
//!   there and its status was dropped, leaving the second image without a mate.
//! - **Recursion.** None.

use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::boolean::{BooleanFailure, BooleanStage};
use crate::error::{Failure, Result, SolidError};
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::solution_array::{SolutionObject, SolutionType};
use crate::geom::tol::{coincidence_reach_3d, xsect_tol3d, xsect_tol_3d_from_zones};
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::{
    object_zone_tol_3d, ClassGeometry, ClassObject, ClassObjectKind, PointClassType,
    PointClassification,
};
use crate::intersect::topology_solver::p1::{CurveRef, TopologySolver};
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::{Kernel, PoleReading};
use crate::math::{max2, max3, min2, Point3, BIG_DOUBLE, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::math::gamma;
use crate::surface::surface::p2::TsectCurveType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::brep::validation::spatial::SpatialIndex;
use crate::topology::proto_topology::p3::Mates;
use crate::topology::proto_topology::{
    ProtoBrep, ProtoEdge, ProtoEdgeId, ProtoTopologyManager, ProtoVertex, ProtoVertexId,
};
use crate::EntityRef;

use super::coincident_copy_run::drop_runs_along_coincident_copies;
use super::coincident_strip::{
    crossing_inside_coincident_pair, missing_strip_edges, seam_strip_contacts, strip_contacts,
    Matched,
};
use super::curved_strip::drop_strip_crossings;
use super::duplicate_edge_run::{
    drop_duplicate_edge_runs, drop_grazing_edge_spurs, merge_runs_read_on_neighbour_edges,
};
use super::edge_along_face::{drop_runs_beside_shared_edges, merge_runs_beside_edges};
use super::p1::{
    add_unique, brep_make_edge_in_face, can_imprint, cc_insert_topology_intersections, contains,
    eval_curve_point, face_face_intersect_curves, find_common_elements, ignore_soft,
    intersect_shell_vertices, intersect_wire_lamina_edges, new_curve_classification,
    set_edge_class, solve_with_face_caches, split_soft, surface_coincidence_check,
    surface_solve_with_face_caches, FaceIntersectOutputs, IntersectionCurves, IntersectionResults,
    IntersectorBrep, TopologyIntersector,
};
use super::p3::IntersectorBrepP3;
use super::seam_run::read_runs_on_seams;

const OP_REGISTER: &str = "boolean::topology_intersector::p2::register_existing_ssi";
const OP_SQUEEZE: &str = "boolean::topology_intersector::p2::check_for_squeeze_vertices";
const OP_FIX_GAPS: &str = "boolean::topology_intersector::p2::fix_gaps";
const OP_REMOVE: &str = "boolean::topology_intersector::p2::remove_relationship";
const OP_CLASS_MATES: &str = "boolean::topology_intersector::p2::fixup_class_mates";
const OP_SPLIT_PAIR: &str = "boolean::topology_intersector::p2::fixup_split_vertex_pair";
const OP_EDGE_EDGE: &str = "boolean::topology_intersector::p2::edge_edge_intersect";
const OP_EDGE_FACE_COIN: &str = "boolean::topology_intersector::p2::edge_face_coincidence";
const OP_DELETE_FACES: &str = "boolean::topology_intersector::p2::delete_faces";
const OP_INSERT_RELATE: &str = "boolean::topology_intersector::p2::intersect_insert_relate";
const OP_INTERSECT_TOPOLOGY: &str = "boolean::topology_intersector::p2::intersect_topology";
const OP_SET_RELS: &str = "boolean::topology_intersector::p2::set_relationships";
const OP_CLOSE_LOOP: &str = "boolean::topology_intersector::p2::close_intersection_loop";
const OP_IIR_EDGE: &str = "boolean::topology_intersector::p2::iir_edge_brep";
const OP: &str = "boolean::topology_intersector::p2";

/// The error for a handle or state upstream dereferences without checking (part 1's
/// `dangling`, with `op` naming the part 2 function).
const fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: op,
        reason,
    }
}

/// Most edges the working lists of [`TopologyIntersector::edge_edge_intersect`] may
/// hold (the inputs plus every split edge appended again); a bound of the port.
pub const MAX_EDGE_LIST: usize = 1 << 16;

// ---- what part 2 needs from the B-reps beyond part 1 -----------------------------------

/// The `SmVertex` walks of this part, on top of [`IntersectorBrep`]
/// (`SmEdge::GetFaces` is [`ProtoTopology::edge_faces`](crate::topology::proto_topology::p1::ProtoTopology::edge_faces)).
pub trait IntersectorBrepP2<O>: IntersectorBrep<O> {
    /// `SmVertex::GetEdges(rEdges)` (`topology::vertex::edges` with no face filter).
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn vertex_edges(&self, vertex: O) -> Result<Vec<O>>;
    /// `SmVertex::GetFaces(rFaces)` (`topology::vertex::faces`).
    ///
    /// # Errors
    ///
    /// Those of the topology walk.
    fn vertex_faces(&self, vertex: O) -> Result<Vec<O>>;
    /// The faces of `brep` in its list order (`SmBrep::GetFaces(rFaces)` with no
    /// attribute filter, unit `topology.brep_p1`: `topology::brep::p1::faces` on the
    /// B-rep behind the handle). Upstream's `pOptAttributeId` is dropped: both
    /// callers in this file pass the default; add it if a caller needs the filtered
    /// form.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown B-rep.
    fn brep_faces(&self, brep: O) -> Result<Vec<O>>;
    /// `SmBrep::CombineCoincidentVertices(pSurvivingVertex, pVertexToDelete,
    /// rpDeletedEdge)` on B-rep `brep` (unit `topology.brep_p5`:
    /// `topology::brep::p5::combine_with_notifications` on the B-rep behind the
    /// handle): the deleted edge, if any (`rpDeletedEdge`, null on failure as well).
    ///
    /// # Errors
    ///
    /// Those of the combination; [`SolidError::InvalidInput`] for an unknown B-rep or
    /// a vertex of another B-rep.
    fn brep_combine_coincident_vertices(
        &mut self,
        k: &mut Kernel,
        brep: O,
        surviving: O,
        to_delete: O,
    ) -> Result<Option<O>>;
    /// `pEdge->GetPrimaryEdgeuse()->NormalizedEvaluate(t, FALSE, rPoint)`: the 3D point
    /// at normalized parameter `t` of the edge's primary edge use
    /// (`topology::edgeuse::p3::normalized_evaluate`, unit `topology.edgeuse_p3`).
    ///
    /// # Errors
    ///
    /// Those of the evaluation; [`SolidError::InvalidInput`] for an unknown edge or
    /// one without primary edge use.
    fn edge_normalized_evaluate(&mut self, k: &Kernel, edge: O, t: f64) -> Result<Point3>;
}

/// `GetOtherMate` and `RemoveRelationship` over an intersector's mate maps, for
/// [`ProtoTopologyManager::glue_coincident_brep_vertices`] (the manager's `m_pTI`).
/// The maps are moved out of the intersector while the manager runs (the manager is
/// itself a member of the intersector) and moved back afterwards.
#[derive(Debug)]
pub struct MapMates<O> {
    /// `m_pBToO`.
    pub(super) b_to_o: Option<std::collections::BTreeMap<O, Option<O>>>,
    /// `m_pOToB`.
    pub(super) o_to_b: Option<std::collections::BTreeMap<Option<O>, O>>,
}

impl<O: Ord + Copy> MapMates<O> {
    /// `GetOtherMate`.
    fn other(&self, brep_entity: Option<O>) -> Option<O> {
        self.b_to_o.as_ref()?.get(&brep_entity?).copied().flatten()
    }

    /// `RemoveRelationship`: `SM_ERR` unless the two are a mated pair.
    fn remove(&mut self, brep_entity: Option<O>, other_entity: Option<O>) -> Result<()> {
        let (Some(b), Some(o)) = (brep_entity, other_entity) else {
            return Err(SolidError::boolean(
                OP_REMOVE,
                BooleanFailure::NotRelatedPair,
            ));
        };
        if self.other(Some(b)) != Some(o) {
            return Err(SolidError::boolean(
                OP_REMOVE,
                BooleanFailure::NotRelatedPair,
            ));
        }
        if let Some(m) = self.b_to_o.as_mut() {
            m.remove(&b);
        }
        if let Some(m) = self.o_to_b.as_mut() {
            m.remove(&Some(o));
        }
        Ok(())
    }
}

impl<O: Ord + Copy> Mates<O> for MapMates<O> {
    fn other_mate(&self, brep_entity: O) -> Option<O> {
        self.other(Some(brep_entity))
    }

    fn remove_relationship(&mut self, brep_entity: O, other_entity: O) -> Result<()> {
        self.remove(Some(brep_entity), Some(other_entity))
    }
}

// ---- unported callees ----------------------------------------------------------------------

// ---- results ---------------------------------------------------------------------------------

/// What [`TopologyIntersector::check_for_squeeze_vertices`] appends to its out-lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqueezeVertices<O> {
    /// `rDeletedV`.
    pub deleted_vertices: Vec<O>,
    /// `rSurvivingV`.
    pub surviving_vertices: Vec<O>,
    /// `rDeletedE`.
    pub deleted_edges: Vec<O>,
}

/// What [`TopologyIntersector::iir_edge_brep`] returns: what its `MergeCurveClasses`
/// deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeletedTopology<O> {
    /// `bDeletedTopology` (`rbTopologyWasDeleted` of `MergeCurveClasses`).
    pub topology_deleted: bool,
    /// `paDeletedEdges`.
    pub deleted_edges: Vec<O>,
    /// `paDeletedVerts`.
    pub deleted_vertices: Vec<O>,
}

impl<O> DeletedTopology<O> {
    /// Nothing deleted.
    const fn none() -> Self {
        Self {
            topology_deleted: false,
            deleted_edges: Vec::new(),
            deleted_vertices: Vec::new(),
        }
    }
}

/// What [`TopologyIntersector::fix_gaps`] returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixGaps<O> {
    /// `rbModifiedTopology`.
    pub modified_topology: bool,
    /// `rDeletedVertices`.
    pub deleted_vertices: Vec<O>,
    /// `rDeletedEdges` (a null entry when a combination deleted no edge, as upstream).
    pub deleted_edges: Vec<Option<O>>,
}

impl<O> Default for SqueezeVertices<O> {
    fn default() -> Self {
        Self {
            deleted_vertices: Vec::new(),
            surviving_vertices: Vec::new(),
            deleted_edges: Vec::new(),
        }
    }
}

impl<O> Default for FixGaps<O> {
    fn default() -> Self {
        Self {
            modified_topology: false,
            deleted_vertices: Vec::new(),
            deleted_edges: Vec::new(),
        }
    }
}

/// What [`TopologyIntersector::edge_edge_intersect`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeEdgeIntersect<O> {
    /// `rSplitEdges1`.
    pub split_edges1: Vec<O>,
    /// `rNewEdges1` (a null entry where `MakeVertexSplitEdge` returned no edge, as
    /// upstream's list).
    pub new_edges1: Vec<Option<O>>,
    /// `rSplitEdges2`.
    pub split_edges2: Vec<O>,
    /// `rNewEdges2` (null entries as in `new_edges1`).
    pub new_edges2: Vec<Option<O>>,
    /// `rNewVerts`.
    pub new_verts: Vec<O>,
    /// `rdMaxEdgeGap`.
    pub max_edge_gap: f64,
    /// `rdMinUnstitchedEdgeGap`.
    pub min_unstitched_edge_gap: f64,
}

/// What [`TopologyIntersector::edge_face_coincidence`] returns.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeFaceCoincidence<O> {
    /// `rImprintedEdges`.
    pub imprinted_edges: Vec<O>,
    /// `rProcessedFaces`.
    pub processed_faces: Vec<O>,
    /// `rNewFaces`.
    pub new_faces: Vec<O>,
    /// `rSplitFaces` (in step with `new_faces`).
    pub split_faces: Vec<O>,
    /// `dMaxEdgeGap` (never set upstream: 0).
    pub max_edge_gap: f64,
    /// `dThisMinUnstitched` (never set upstream: `SM_BIG_DOUBLE`).
    pub this_min_unstitched: f64,
}

/// The tolerance of a vertex, edge or face handle (`GetTolerance`).
fn tol_of<O: Copy>(brep: &impl IntersectorBrep<O>, topo: O) -> Result<f64> {
    brep.topology_tolerance(topo)
        .ok_or(invalid(OP, "topology handle is unknown"))
}

/// The curve behind a handle (a null dereference upstream for none).
fn curve_of<O: Copy>(geometry: &impl ClassGeometry<O>, curve: Option<O>) -> Result<&Curve> {
    curve
        .and_then(|c| geometry.curve(c))
        .ok_or(invalid(OP, "curve handle cannot be resolved"))
}

/// The prospective position and tolerance of combining `survivor` and `deleted` on one B-rep.
fn coincident_target_of<O: ClassObject>(
    brep: &impl IntersectorBrepP2<O>,
    survivor: O,
    deleted: O,
) -> Result<Option<crate::topology::brep::p5::CoincidentVertexTarget>> {
    match (
        ClassGeometry::topology_entity(brep, survivor),
        ClassGeometry::topology_entity(brep, deleted),
    ) {
        (Some((b1, EntityRef::Vertex(s))), Some((b2, EntityRef::Vertex(d))))
            if core::ptr::eq(b1, b2) =>
        {
            Ok(Some(crate::topology::brep::p5::coincident_vertex_target(
                b1, s, d,
            )?))
        }
        _ => Ok(None),
    }
}

impl<O: ClassObject + SolutionObject + Ord> TopologyIntersector<O> {
    // ---- the intersection table ------------------------------------------------------

    /// Register a known empty surface intersection without a geometry backend.
    /// This is the empty-array branch of [`Self::register_existing_ssi`].
    pub fn register_empty_ssi(&mut self, brep_surface: Option<O>, other_surface: Option<O>) {
        let table = self.intersection_table.get_or_insert_with(Default::default);
        table.brep_surfaces.push(brep_surface);
        table.other_surfaces.push(other_surface);
        table.results.push(IntersectionResults::default());
    }

    /// `RegisterExistingSSI(pBrepSurface, pOtherSurface, cr3DCurves, crUVCurves1,
    /// crUVCurves2, crCurveTypes, crDeviations)`: adds a table entry (making the table
    /// when there is none) with copies of the curves (each 3D curve must be a B-spline
    /// curve; UV curves that are not are kept as given). A null surface turns off
    /// every non-registered intersection of the other one.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a 3D curve that is not a B-spline curve (or null): the surfaces are
    /// already added and the entry's results are not, as upstream (the table's lists
    /// then differ in length); [`SolidError::InvalidInput`] for a UV list shorter than
    /// the 3D list (upstream reads past it) or an unresolvable handle.
    #[allow(clippy::too_many_arguments)]
    pub fn register_existing_ssi(
        &mut self,
        geometry: &mut impl IntersectorBrep<O>,
        brep_surface: Option<O>,
        other_surface: Option<O>,
        curves_3d: &[Option<O>],
        uv_curves1: &[Option<O>],
        uv_curves2: &[Option<O>],
        curve_types: &[TsectCurveType],
        deviations: &[f64],
    ) -> Result<()> {
        if curves_3d.is_empty() {
            self.register_empty_ssi(brep_surface, other_surface);
            return Ok(());
        }
        let table = self.intersection_table.get_or_insert_with(Default::default);
        table.brep_surfaces.push(brep_surface);
        table.other_surfaces.push(other_surface);
        let mut result = IntersectionResults::default();
        if !curves_3d.is_empty() {
            let mut c = IntersectionCurves {
                curves_3d: curves_3d.to_vec(),
                uv_curves1: uv_curves1.to_vec(),
                uv_curves2: uv_curves2.to_vec(),
                curve_types: curve_types.to_vec(),
                deviations: deviations.to_vec(),
            };

            for ii in 0..c.curves_3d.len() {
                let c3 = c.curves_3d.get(ii).copied().flatten();
                let copy = Self::b_spline_copy(geometry, c3)?.ok_or_else(|| {
                    SolidError::boolean(OP_REGISTER, BooleanFailure::IntersectionCurveNotCopyable)
                })?;
                if let Some(slot) = c.curves_3d.get_mut(ii) {
                    *slot = Some(copy);
                }
                for uv in [&mut c.uv_curves1, &mut c.uv_curves2] {
                    let slot = uv.get_mut(ii).ok_or(invalid(
                        OP_REGISTER,
                        "UV curve list shorter than the 3D list",
                    ))?;
                    if let Some(h) = Self::b_spline_copy(geometry, *slot)? {
                        *slot = Some(h);
                    }
                }
            }
            result.curves = Some(c);
        }

        if let Some(table) = self.intersection_table.as_mut() {
            table.results.push(result);
        }
        Ok(())
    }

    // ---- the mate maps -------------------------------------------------------------------

    /// `RemoveRelationship(pBrepEntity, pOtherEntity)`: unmates the two objects.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when they are not a mated pair (also when either is null or the
    /// intersector has no maps).
    pub fn remove_relationship(
        &mut self,
        brep_entity: Option<O>,
        other_entity: Option<O>,
    ) -> Result<()> {
        if !self.is_mated_pair(brep_entity, other_entity) {
            return Err(SolidError::boolean(
                OP_REMOVE,
                BooleanFailure::NotRelatedPair,
            ));
        }
        if let (Some(m), Some(b)) = (self.b_to_o.as_mut(), brep_entity) {
            m.remove(&b);
        }
        if let Some(m) = self.o_to_b.as_mut() {
            m.remove(&other_entity);
        }
        Ok(())
    }

    /// A mate that upstream casts to `SmVertex*`: [`SolidError::InvalidInput`] when
    /// it is not a vertex (upstream calls vertex members on it).
    fn as_vertex(mate: Option<O>) -> Result<Option<O>> {
        match mate {
            Some(m) if m.class_kind() != ClassObjectKind::Vertex => {
                Err(invalid(OP, "vertex mated to a non-vertex"))
            }
            m => Ok(m),
        }
    }

    /// `CheckForSqueezeVertices(pBrepVertex, pOtherVertex, ..)`: when either vertex is
    /// already mated to a different vertex, that relationship is removed and the
    /// differing pair is combined in its B-rep (the other B-rep for the other vertex's
    /// old mate, the B-rep for the B-rep vertex's), unless the existing relationship is
    /// closer. Returns what upstream appends to its out-lists.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when an existing relationship is better (closer by more than
    /// `SM_EFF_ZERO_SQRT`); those of `RemoveRelationship` and
    /// [`IntersectorBrepP2::brep_combine_coincident_vertices`];
    /// [`SolidError::InvalidInput`] for an unknown vertex, a mate that is not a vertex
    /// or a missing B-rep.
    pub fn check_for_squeeze_vertices(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        brep_vertex: O,
        other_vertex: O,
    ) -> Result<SqueezeVertices<O>> {
        let mut out = SqueezeVertices::default();
        self.check_for_squeeze_vertices_into(k, brep, brep_vertex, other_vertex, &mut out)?;
        Ok(out)
    }

    /// [`TopologyIntersector::check_for_squeeze_vertices`] appending to the caller's
    /// lists, as upstream's out-params: what was appended before a failure stays
    /// appended (the second conflict check can fail after the first one appended;
    /// `MergeCurveClasses` passes the same lists on every call and keeps going).
    ///
    /// # Errors
    ///
    /// As [`TopologyIntersector::check_for_squeeze_vertices`].
    pub fn check_for_squeeze_vertices_into(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        brep_vertex: O,
        other_vertex: O,
        out: &mut SqueezeVertices<O>,
    ) -> Result<()> {
        // (the cbi breakpoints read both tolerances; SER(SM_SUCCESS) does nothing)
        tol_of(brep, brep_vertex)?;
        tol_of(brep, other_vertex)?;

        // Get any already-existing vertex relationships.
        let other_v = Self::as_vertex(self.other_mate(Some(brep_vertex)))?;
        // (read now, cast where the second block dereferences it: the first block can
        // fail before)
        let brep_v = self.brep_mate(Some(other_vertex));

        // Check for a pre-existing, conflicting relationship.
        if let Some(other_v) = other_v.filter(|&v| v != other_vertex) {
            tol_of(brep, other_v)?;

            // If the existing relationship is better than this would be, don't do it.
            let p = brep.vertex_point(brep_vertex)?;
            let dist_old = p.distance(brep.vertex_point(other_v)?);
            let dist_new = p.distance(brep.vertex_point(other_vertex)?);
            if dist_new > dist_old + EFF_ZERO_SQRT {
                return Err(SolidError::boolean(
                    OP_SQUEEZE,
                    BooleanFailure::ExistingRelationBetter,
                ));
            }

            self.remove_relationship(Some(brep_vertex), Some(other_v))?;

            // Combine two vertices which are coincident or nearly so
            let other = self.other.ok_or(invalid(OP_SQUEEZE, "no other B-rep"))?;
            let deleted_other_edge =
                brep.brep_combine_coincident_vertices(k, other, other_vertex, other_v)?;
            if let Some(e) = deleted_other_edge {
                out.deleted_edges.push(e);
                if let Some(b) = self.brep_mate(Some(e)) {
                    self.remove_relationship(Some(b), Some(e))?;
                }
            }

            // remember which vertices are deleted and which survive
            out.surviving_vertices.push(other_vertex);
            out.deleted_vertices.push(other_v);
        }

        // Check for a pre-existing, conflicting relationship.
        if let Some(brep_v) = brep_v.filter(|&v| v != brep_vertex) {
            let brep_v =
                Self::as_vertex(Some(brep_v))?.ok_or(invalid(OP_SQUEEZE, "no B-rep mate"))?;
            tol_of(brep, brep_v)?;

            let p = brep.vertex_point(other_vertex)?;
            let dist_old = p.distance(brep.vertex_point(brep_v)?);
            let dist_new = p.distance(brep.vertex_point(brep_vertex)?);
            if dist_new > dist_old + EFF_ZERO_SQRT {
                return Err(SolidError::boolean(
                    OP_SQUEEZE,
                    BooleanFailure::ExistingRelationBetter,
                ));
            }

            self.remove_relationship(Some(brep_v), Some(other_vertex))?;

            let this = self.brep.ok_or(invalid(OP_SQUEEZE, "no B-rep"))?;
            let deleted_brep_edge =
                brep.brep_combine_coincident_vertices(k, this, brep_vertex, brep_v)?;
            if let Some(e) = deleted_brep_edge {
                out.deleted_edges.push(e);
                if let Some(o) = self.other_mate(Some(e)) {
                    self.remove_relationship(Some(e), Some(o))?;
                }
            }

            // remember which vertex survives and which is deleted
            out.surviving_vertices.push(brep_vertex);
            out.deleted_vertices.push(brep_v);
        }

        Ok(())
    }

    /// `DeleteFaces(crFaces, pOptKeepAsWires)`: deletes the faces from their B-rep
    /// (unmating them first), then every edge of theirs that became a wire (unless
    /// it is in `opt_keep_as_wires`) and every vertex that became a shell vertex,
    /// unmating each first. When the infinite region merges it is kept.
    ///
    /// # Errors
    ///
    /// Those of `SmBrep::DeleteFace` / `DeleteEdge` / `DeleteVertex`;
    /// [`SolidError::InvalidInput`] for an unknown handle or an object without B-rep.
    pub fn delete_faces(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        faces: &[O],
        opt_keep_as_wires: Option<&[O]>,
    ) -> Result<()> {
        if faces.is_empty() {
            return Ok(());
        }
        if let Some((deleted_edges, deleted_vertices)) =
            brep.brep_delete_faces_batch(k, faces, opt_keep_as_wires)?
        {
            for &f in faces {
                if let Some(o_face) = self.other_mate(Some(f)) {
                    self.remove_relationship(Some(f), Some(o_face))?;
                }
            }
            for e in deleted_edges {
                if let Some(o_e) = self.other_mate(Some(e)) {
                    self.remove_relationship(Some(e), Some(o_e))?;
                }
            }
            for v in deleted_vertices {
                if let Some(o_v) = self.other_mate(Some(v)) {
                    self.remove_relationship(Some(v), Some(o_v))?;
                }
            }
            return Ok(());
        }

        let mut faces_vertices: Vec<O> = Vec::new();
        let mut seen_vertices: std::collections::BTreeSet<O> = std::collections::BTreeSet::new();
        let mut faces_edges: Vec<O> = Vec::new();
        let mut seen_edges: std::collections::BTreeSet<O> = std::collections::BTreeSet::new();
        let mut face_brep_h: Option<O> = None;

        // iter every face saving all face vertices and edges and calling DeleteFace()
        for &f in faces {
            // Accumulate DeletedFace unique EdgeList for later
            for e in brep.face_edges(f)? {
                if seen_edges.insert(e) {
                    faces_edges.push(e);
                }
            }

            // Accumulate DeletedFace unique VertexList for later
            for v in brep.face_vertices(f)? {
                if seen_vertices.insert(v) {
                    faces_vertices.push(v);
                }
            }

            // remove TargetFace<->OtherFace relationship if it exists (status unchecked
            // upstream; passed on here, WR-658)
            if let Some(o_face) = self.other_mate(Some(f)) {
                self.remove_relationship(Some(f), Some(o_face))?;
            }

            // TargetFace->Brep - to edit
            face_brep_h = brep.face_brep(f)?;
            let b = face_brep_h.ok_or(invalid(OP_DELETE_FACES, "face without B-rep"))?;

            // delete TargetFace from its Brep (FALSE = don't delete dangling edges and
            // vertices, we do that below in accordance with pOptKeepAsWires; the rest
            // are DeleteFace's defaults: IntersectorBrep::brep_delete_face)
            brep.brep_delete_face(k, b, f)?;
        }

        if face_brep_h.is_none() {
            return Ok(());
        }

        let keep_wires: Option<std::collections::BTreeSet<O>> =
            opt_keep_as_wires.map(|keep| keep.iter().copied().collect());

        // iter every edge of every deleted face looking for wire edges to delete
        for &e in &faces_edges {
            if !brep.edge_is_wire(e)? {
                continue;
            }
            // save wires when asked
            if keep_wires.as_ref().is_some_and(|keep| keep.contains(&e)) {
                continue;
            }

            // remove any TargetEdge<->OtherEdge relationships
            if let Some(o_e) = self.other_mate(Some(e)) {
                self.remove_relationship(Some(e), Some(o_e))?;
            }

            // delete the Edge from the Brep
            let b = brep
                .edge_brep_handle(e)?
                .ok_or(invalid(OP_DELETE_FACES, "edge without B-rep"))?;
            brep.brep_delete_edge(k, b, e)?;
        }

        // iter every vertex of every deleted face looking for ShellVertices to delete
        for &v in &faces_vertices {
            if !brep.vertex_is_shell_vertex(v)? {
                continue;
            }
            if let Some(o_v) = self.other_mate(Some(v)) {
                self.remove_relationship(Some(v), Some(o_v))?;
            }
            let b = brep
                .vertex_brep(v)?
                .ok_or(invalid(OP_DELETE_FACES, "vertex without B-rep"))?;
            brep.brep_delete_vertex(k, b, v)?;
        }

        Ok(())
    }

    /// `FixGaps(crSingleVertices, ..)`: for each pair of the (B-rep) vertices closer
    /// than 1.01 times the sum of their tolerances and without a common edge longer
    /// than that, combines them in the B-rep and their mates in the other B-rep and
    /// drops the first vertex's (and the deleted edges') relationships.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` when a candidate vertex has no mate; those of
    /// [`IntersectorBrepP2::brep_combine_coincident_vertices`] and of the edge length;
    /// [`SolidError::InvalidInput`] for an unknown handle, an edge without curve, a mate
    /// that is not a vertex or a missing B-rep.
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // upstream's NaN-safe test
    pub fn fix_gaps(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        single_vertices: &[O],
    ) -> Result<FixGaps<O>> {
        let mut out = FixGaps::default();
        let num_single_verts = single_vertices.len();

        // Look for gaps bigger than the sum of the two vertices' tolerances.
        for ii in 0..num_single_verts {
            let v1 = *single_vertices
                .get(ii)
                .ok_or(invalid(OP_FIX_GAPS, "vertex list"))?;
            for jj in ii + 1..num_single_verts {
                let v2 = *single_vertices
                    .get(jj)
                    .ok_or(invalid(OP_FIX_GAPS, "vertex list"))?;

                // Increase tol just a bit.  Was 10.0.  [B498]
                let tol_factor = 1.01;
                let tol = tol_factor * (tol_of(brep, v1)? + tol_of(brep, v2)?);

                // look for a close enough pairing (a NaN distance or tolerance is none)
                if !(brep.vertex_point(v1)?.distance(brep.vertex_point(v2)?) < tol) {
                    continue;
                }

                // Make sure the vertices do not have a common edge greater than
                // tolerance length
                let edges1 = brep.vertex_edges(v1)?;
                let edges2 = brep.vertex_edges(v2)?;
                let mut found_common_edge = false;
                for &test in &edges1 {
                    if contains(&edges2, &test) {
                        let curve = brep
                            .edge_curve(test)
                            .ok_or(invalid(OP_FIX_GAPS, "edge handle is unknown"))?;
                        let ivl = brep
                            .edge_interval(test)
                            .ok_or(invalid(OP_FIX_GAPS, "edge handle is unknown"))?;
                        let edge_leng = curve_of(brep, curve)?
                            .approximate_length(k, &ivl, 10, false)?
                            .0;
                        if edge_leng > tol {
                            found_common_edge = true;
                        }
                    }
                }

                // when no largerThanTol common edge is found between V1 and V2
                if !found_common_edge {
                    // Have a good candidate for squeezing
                    let related = |v| {
                        self.other_mate(Some(v)).ok_or_else(|| {
                            SolidError::boolean(OP_FIX_GAPS, BooleanFailure::LoopVertexUnrelated)
                        })
                    };
                    let other_v1 = related(v1)?;
                    let other_v2 = related(v2)?;
                    // (the casts to SmVertex* are used by CombineCoincidentVertices)
                    Self::as_vertex(Some(other_v1))?;
                    Self::as_vertex(Some(other_v2))?;

                    // combine coincident vertices
                    let this = self.brep.ok_or(invalid(OP_FIX_GAPS, "no B-rep"))?;
                    let deleted_brep_edge =
                        brep.brep_combine_coincident_vertices(k, this, v2, v1)?;
                    out.deleted_vertices.push(v1);
                    out.deleted_edges.push(deleted_brep_edge);

                    let other = self.other.ok_or(invalid(OP_FIX_GAPS, "no other B-rep"))?;
                    let deleted_other_edge =
                        brep.brep_combine_coincident_vertices(k, other, other_v2, other_v1)?;
                    self.remove_relationship(Some(v1), Some(other_v1))?;
                    self.forget_deleted_edge_relationships(deleted_brep_edge, deleted_other_edge)?;
                    out.modified_topology = true;
                    break; // V1 has gone away
                }
            }
        }

        Ok(out)
    }

    /// Removes deleted edges from both mate maps without unpairing unrelated edges.
    fn forget_deleted_edge_relationships(
        &mut self,
        deleted_brep_edge: Option<O>,
        deleted_other_edge: Option<O>,
    ) -> Result<()> {
        if let (Some(db), Some(dother)) = (deleted_brep_edge, deleted_other_edge) {
            if self.is_mated_pair(Some(db), Some(dother)) {
                self.remove_relationship(Some(db), Some(dother))?;
                return Ok(());
            }
        }
        // SolidCraft change (issue #432): either combination may delete an edge
        // independently. Only remove actual mates, keeping both maps in sync [B460].
        if let Some(db) = deleted_brep_edge {
            if let Some(mate) = self.other_mate(Some(db)) {
                self.remove_relationship(Some(db), Some(mate))?;
            }
        }
        if let Some(dother) = deleted_other_edge {
            if let Some(mate) = self.brep_mate(Some(dother)) {
                self.remove_relationship(Some(mate), Some(dother))?;
            }
        }
        Ok(())
    }

    // ---- closing intersection loops (co-ported) ----------------------------------------

    /// `IIREdgeBrep(pEdge, pBrep, bSwapOrder, bForceFaceIntersections, paDeletedEdges,
    /// paDeletedVerts)`: classifies `edge` to itself and to `target` (the B-rep the
    /// edge's curve is intersected with, its editing disabled meanwhile), then merges
    /// the two classifications into their B-reps (`MergeCurveClasses` with
    /// `bMergeSingularities`, the B-rep classification first unless `swap_order`).
    /// `force_face_intersections` intersects a wire edge with the faces too (every
    /// upstream call passes `TRUE`). Sets `topology_deleted` when the merge deleted
    /// topology. Returns the deleted edges and vertices (`paDeletedEdges` /
    /// `paDeletedVerts`, filled by the merge). Unowned in `units.json`; co-ported here
    /// for [`TopologyIntersector::close_intersection_loop`], its only caller.
    ///
    /// # Errors
    ///
    /// Those of `sm_SetEdgeClass`, `BrepCurveSolve` and `InsertTopologyIntersections`;
    /// Those of `MergeCurveClasses` ([`TopologyIntersector::merge_curve_classes`]);
    /// [`SolidError::InvalidInput`] for an unknown edge or one without curve.
    pub fn iir_edge_brep(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP3<O>,
        edge: O,
        target: O,
        swap_order: bool,
        force_face_intersections: bool,
    ) -> Result<DeletedTopology<O>> {
        let mut out = DeletedTopology::none();
        self.iir_edge_brep_into(
            k,
            brep,
            edge,
            target,
            (swap_order, force_face_intersections),
            &mut out,
        )?;
        Ok(out)
    }

    /// [`TopologyIntersector::iir_edge_brep`] writing its outputs to `out`, also when
    /// `MergeCurveClasses` fails after its squeeze deleted topology: `out` then holds the
    /// deletions and `topology_deleted` is set, so the caller drops the deleted entities
    /// and starts a new pass instead of reading them (#17200; upstream's `SER` returns
    /// before `m_bTopologyDeleted` is set, though its out-params already hold the lists).
    /// The flag pair is (`bSwapOrder`, `bForceFaceIntersections`).
    ///
    /// # Errors
    ///
    /// Those of [`TopologyIntersector::iir_edge_brep`].
    fn iir_edge_brep_into(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP3<O>,
        edge: O,
        target: O,
        (swap_order, force_face_intersections): (bool, bool),
        out: &mut DeletedTopology<O>,
    ) -> Result<()> {
        let curve = brep
            .edge_curve(edge)
            .ok_or(invalid(OP_IIR_EDGE, "edge handle is unknown"))?
            .ok_or(invalid(OP_IIR_EDGE, "edge without curve"))?;
        let interval = brep
            .edge_interval(edge)
            .ok_or(invalid(OP_IIR_EDGE, "edge handle is unknown"))?;
        let tolerance = tol_of(brep, edge)?;

        // construct 1st CurveClassification to map curve to pEdge
        let mut crv_class1 = new_curve_classification(k, curve, &interval, None, tolerance)?;

        // init CurveClassification to classify to pEdge
        // 1st Interval = [m_vStart = SM_PC_VERTEX, m_vMid = SM_PC_EDGE, m_vEnd = SM_PC_VERTEX]
        set_edge_class(k, &*brep, &mut crv_class1, edge)?;

        // select SolverType - handle wires differently unless bForceFaceIntersections == TRUE
        let solver_op = if force_face_intersections || !brep.edge_is_wire(edge)? {
            SolverOperation::Intersect
        } else {
            SolverOperation::IntersectWireframe
        };

        // construct 2nd CurveClassification object to map curve to Brep
        let mut crv_class2 = new_curve_classification(k, curve, &interval, None, tolerance)?;

        // (upstream iterates once: InsertTopologyIntersections no longer reshapes the
        // curve)
        crv_class2.reset(k, &ResetOptions::default())?;

        // temporarily disable EditingEnabled bit; Intersect Edge->Curve with Brep
        let old_edit = brep.set_editing_enabled(target, false)?;
        let solved = solve_with_face_caches(k, brep, |objects| {
            let curve_ref = CurveRef {
                curve: objects.curve(curve)?,
                handle: curve,
            };
            TopologySolver::brep_curve_solve(
                k,
                objects,
                Some(target),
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
        brep.set_editing_enabled(target, old_edit)?;
        let solutions = solved?;

        // add curve/Brep intersections to CrvClass2
        cc_insert_topology_intersections(k, &*brep, &mut crv_class2, &solutions)?;

        // merge curveClassifications into Breps
        let (merge, status) = if swap_order {
            self.merge_curve_classes_attempt(k, brep, &mut crv_class2, &mut crv_class1, true)
        } else {
            self.merge_curve_classes_attempt(k, brep, &mut crv_class1, &mut crv_class2, true)
        };
        out.deleted_edges = merge.deleted_edges.unwrap_or_default();
        out.deleted_vertices = merge.deleted_vertices.unwrap_or_default();
        // Not upstream (#17200): a failed merge whose squeeze already deleted topology
        // reports it too (the merge's flag covers its deletion lists on every exit).
        // Upstream returns the status first, so `SmMerge::MarkCommon` kept the deleted
        // vertex in its single-vertex list and `FixGaps` read it.
        out.topology_deleted = merge.topology_was_deleted;

        // set output values and return
        if out.topology_deleted {
            self.topology_deleted = true;
        }
        status
    }

    /// `CloseIntersectionLoop(pBrepVertex, rbMadeNewTopology, rDeletedVertices,
    /// rDeletedEdges)`: tries to close a gap in
    /// the intersection loop at a B-rep vertex mated to an other-B-rep vertex. For each
    /// unmated edge of the vertex whose far vertex is mated, those whose far vertex ends the
    /// loop too first (not upstream, #16935; see the module's Deviations): when the two mated
    /// vertices of the other B-rep share exactly one edge and the edge's midpoint drops
    /// onto it (within twice the larger mated-vertex distance), the two edges are
    /// related; else, when the edge's curve is coincident with the other B-rep
    /// (`BrepCurveSolve` gives a range of values), it is intersected, inserted and
    /// related there ([`TopologyIntersector::iir_edge_brep`]). Without new topology in
    /// the other B-rep, the same is tried the other way round for the other vertex's
    /// unmated edges. Returns `rbMadeNewTopology`; `deleted_vertices` and
    /// `deleted_edges` are reset once the vertex and its mate are found, then receive
    /// the vertices and edges (of either B-rep) its
    /// [`TopologyIntersector::iir_edge_brep`] deleted by squeezing, also when that call
    /// then fails (#17200: its error comes after the deletions). Unowned in `units.json`
    /// (called from `SmMerge.cpp:2961`); co-ported into this part.
    ///
    /// # Errors
    ///
    /// `SM_ERR_NULL_POINTER` when the vertex is not mated to a vertex; those of
    /// `NormalizedEvaluate`, `DropPoint`, `BrepCurveSolve` and
    /// [`TopologyIntersector::iir_edge_brep`]; [`SolidError::InvalidInput`] for an
    /// unknown handle, an edge without curve or a missing B-rep.
    pub fn close_intersection_loop(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP3<O>,
        brep_vertex: Option<O>,
        deleted_vertices: &mut Vec<O>,
        deleted_edges: &mut Vec<O>,
    ) -> Result<bool> {
        // check input
        let brep_vertex = brep_vertex.ok_or_else(|| {
            SolidError::boolean_null_defect(
                OP_CLOSE_LOOP,
                BooleanStage::CloseLoop,
                "the intersection loop is to be closed at no vertex, though the merge closes \
                 it only at the vertex where the loop's last edge ends",
            )
        })?;

        // find mating vertex in m_pOther brep
        let other_vertex = Self::cast(self.other_mate(Some(brep_vertex)), ClassObjectKind::Vertex)
            .ok_or_else(|| {
                SolidError::boolean(OP_CLOSE_LOOP, BooleanFailure::LoopVertexUnrelated)
            })?;

        // init output
        let mut made_new_topology = false;
        deleted_vertices.clear();
        deleted_edges.clear();

        // get all edges connected to target vertex, those to another end of the loop first
        let brep_edges = self.loop_ends_first(brep, brep_vertex, false)?;

        // for every edge connected to target vertex
        for be in brep_edges {
            // target edge and any mated edge from m_pOther brep
            let oe = Self::cast(self.other_mate(Some(be)), ClassObjectKind::Edge);

            // when there is no mated edge
            if oe.is_some() {
                continue;
            }
            // get target edge's other vertex and see if that vertex is mated
            let b_vertex2 = brep.edge_other_vertex(be, Some(brep_vertex))?;
            let o_vertex2 = Self::cast(self.other_mate(b_vertex2), ClassObjectKind::Vertex);

            // skip closed curves
            if b_vertex2 == Some(brep_vertex) {
                continue;
            }

            // quit if other edge vertex is not mated
            let Some(o_vertex2) = o_vertex2 else {
                continue;
            };
            let b_vertex2 = b_vertex2.ok_or(invalid(OP_CLOSE_LOOP, "edge without vertex"))?;

            // get all edges connected to edge's othervertex mated partner
            let o_common_edges = brep.vertex_common_edges(other_vertex, o_vertex2)?;

            // When only one edge connects to the vertex
            if let [o_edge] = o_common_edges[..] {
                // We might be able to solve the problem right here.

                // distances between mated pairs of vertices
                let dist1 = brep
                    .vertex_point(brep_vertex)?
                    .distance(brep.vertex_point(other_vertex)?);
                let dist2 = brep
                    .vertex_point(b_vertex2)?
                    .distance(brep.vertex_point(o_vertex2)?);
                let max_dist = max2(dist1, dist2);

                // midPoint of this m_pBrep target edge
                let mid_pnt = brep.edge_normalized_evaluate(k, be, 0.5)?;

                // drop midPoint to sole other m_pOther Brep edge connected to mated vertex
                let ivl = brep
                    .edge_interval(o_edge)
                    .ok_or(invalid(OP_CLOSE_LOOP, "edge handle is unknown"))?;
                let curve = brep
                    .edge_curve(o_edge)
                    .ok_or(invalid(OP_CLOSE_LOOP, "edge handle is unknown"))?;
                let dropped = curve_of(&*brep, curve)?.drop_point(
                    k,
                    &ivl,
                    mid_pnt,
                    None,
                    max_dist * 2.0,
                    None,
                    SolverOperation::Minimize,
                )?;

                // Not upstream (WR-528, fork e881cdb): the closest point must lie within
                // the edges' tolerance (the closest-point drop always succeeds): two
                // different edges between the same pair of vertices, such as a circle's
                // long arc and another solid's arc that only shares its ends, were
                // related as one
                let tol = |e| {
                    brep.topology_tolerance(e)
                        .ok_or(invalid(OP_CLOSE_LOOP, "topology handle is unknown"))
                };
                let on_tol = max2(max_dist * 2.0, max2(tol(be)?, tol(o_edge)?));
                let within = dropped.distance <= on_tol;

                // when point dropped to curve within tolerance
                if dropped.success && within {
                    // add the edge pair to the list of mated object
                    // thus filling a potential intersection loop gap
                    // (status unchecked upstream; passed on here, WR-658)
                    self.relate(k, brep, Some(be), Some(o_edge))?;
                    return Ok(true);
                }
            }

            // intersect the m_pOTher Brep with the target edge
            let other = self.other.ok_or(invalid(OP_CLOSE_LOOP, "no other B-rep"))?;
            if Self::edge_coincident_with_brep(k, brep, be, other)? {
                let old_edges = brep.brep_edges(other)?;

                // intersect, insert, and relate target Edge with m_pOther brep
                // the deletions are kept also when it fails (#17200)
                let mut deleted = DeletedTopology::none();
                let status =
                    self.iir_edge_brep_into(k, brep, be, other, (false, true), &mut deleted);
                deleted_vertices.extend(deleted.deleted_vertices);
                deleted_edges.extend(deleted.deleted_edges);
                status?;

                // remember if  new edges were added to m_pOther
                let new_edges = brep.brep_edges(other)?;
                if new_edges.len() > old_edges.len() {
                    made_new_topology = true;
                }
                break;
            }
        }

        // when no topology was added to m_pOther - see if other edges can be added to this
        // m_pBrep
        if !made_new_topology {
            // get all edges connected to other vertex, those to another end of the loop first
            let other_edges = self.loop_ends_first(brep, other_vertex, true)?;

            // for every edge connected to otherVertex
            for oe in other_edges {
                // get target edge and any mated edge within m_pBrep
                let be = Self::cast(self.brep_mate(Some(oe)), ClassObjectKind::Edge);

                // when target edge is not mated to a m_pBrep edge
                if be.is_some() {
                    continue;
                }
                // get targetEdge->OtherVertex
                let o_vertex2 = brep.edge_other_vertex(oe, Some(other_vertex))?;

                // skip closed curves
                if o_vertex2 == Some(other_vertex) {
                    continue;
                }

                // skip cases where OtherVertex is not mated to a m_pBrep Vertex
                if Self::cast(self.brep_mate(o_vertex2), ClassObjectKind::Vertex).is_none() {
                    continue;
                }

                // intersect target edge with m_pBrep
                let this = self.brep.ok_or(invalid(OP_CLOSE_LOOP, "no B-rep"))?;
                if Self::edge_coincident_with_brep(k, brep, oe, this)? {
                    let old_edges = brep.brep_edges(this)?;

                    // intersect, insert, and relate target edge into this  m_pBrep
                    // the deletions are kept also when it fails (#17200)
                    let mut deleted = DeletedTopology::none();
                    let status =
                        self.iir_edge_brep_into(k, brep, oe, this, (true, true), &mut deleted);
                    deleted_vertices.extend(deleted.deleted_vertices);
                    deleted_edges.extend(deleted.deleted_edges);
                    status?;

                    // remember if new topology was added to m_pBrep
                    let new_edges = brep.brep_edges(this)?;
                    if new_edges.len() > old_edges.len() {
                        made_new_topology = true;
                    }
                    break;
                }
            }
        }

        // Not upstream (#43995): no single edge runs from one end of the gap to the other
        // where each B-rep has a vertex between them, but two edges of each may, one on the other
        if !made_new_topology
            && deleted_vertices.is_empty()
            && deleted_edges.is_empty()
            && self.ends_loop(brep, brep_vertex, false)?
            && self.ends_loop(brep, other_vertex, true)?
            && self.relate_across_a_corner(k, brep, brep_vertex, other_vertex)?
        {
            return Ok(true);
        }

        // all done
        Ok(made_new_topology)
    }

    /// Relates the edges of the two pairs that close a gap of the intersection loop, one
    /// pair in each B-rep, and the vertices the pairs go through; whether there were such pairs.
    /// The gap ends at `vertex` and its mate `other_vertex`. The pairs are found only where the
    /// vertices they go through lie within their intersection tolerance of each other, both
    /// pairs end at one mated pair of vertices, and each edge lies along its partner within
    /// the sum of their tolerances (`run_along_gap_bound`).
    ///
    /// Not upstream (#43995): a pocket's corner 0.00001 outside a cone's circle, at the vertex
    /// where the cone's seam ends on it. The circle crosses the pocket's sides just before the
    /// corner, and from one crossing to the other runs through the corner on the pocket and
    /// through the seam's end on the cone.
    ///
    /// # Errors
    ///
    /// Those of the vertex and edge walks and of [`TopologyIntersector::relate`].
    fn relate_across_a_corner(
        &mut self,
        k: &Kernel,
        brep: &mut impl IntersectorBrepP3<O>,
        vertex: O,
        other_vertex: O,
    ) -> Result<bool> {
        for (first, middle, second, end) in self.pairs_to_a_loop_end(brep, vertex, false)? {
            for (o_first, o_middle, o_second, o_end) in
                self.pairs_to_a_loop_end(brep, other_vertex, true)?
            {
                if !self.is_mated_pair(Some(end), Some(o_end)) {
                    continue;
                }
                let tolerance =
                    xsect_tol_3d_from_zones(k, tol_of(brep, middle)?, tol_of(brep, o_middle)?);
                // (less its rounding, as for a proto vertex on two vertices)
                let (p, q) = (brep.vertex_point(middle)?, brep.vertex_point(o_middle)?);
                let apart = p.distance(q) - gamma(8) * (p.length() + q.length());
                // The joined vertex reaches twice as far as the two are apart where neither's
                // zone holds the other. A gap's end within that reach is no vertex of its own.
                let zone = max2(tol_of(brep, middle)?, tol_of(brep, o_middle)?);
                let reach = if apart <= zone { zone } else { 2.0 * apart };
                let mut clear = true;
                for (joined, ends) in [(middle, [vertex, end]), (o_middle, [other_vertex, o_end])] {
                    let at = brep.vertex_point(joined)?;
                    for v in ends {
                        clear &= at.distance(brep.vertex_point(v)?) > reach + tol_of(brep, v)?;
                    }
                }
                // written so that a NaN distance refuses
                if clear
                    && apart <= tolerance
                    && Self::lies_along(k, brep, first, o_first)?
                    && Self::lies_along(k, brep, second, o_second)?
                {
                    self.relate(k, brep, Some(middle), Some(o_middle))?;
                    self.relate(k, brep, Some(first), Some(o_first))?;
                    self.relate(k, brep, Some(second), Some(o_second))?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The pairs of edges without a mate that run from `vertex` (of the other B-rep when
    /// `other_side`) through one vertex without a mate to another end of the intersection loop
    /// ([`Self::ends_loop`]): the first edge, the vertex between, the second edge and that end.
    ///
    /// # Errors
    ///
    /// Those of the vertex and edge walks.
    fn pairs_to_a_loop_end(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        vertex: O,
        other_side: bool,
    ) -> Result<Vec<(O, O, O, O)>> {
        let mated = |x: O| {
            if other_side {
                self.brep_mate(Some(x)).is_some()
            } else {
                self.other_mate(Some(x)).is_some()
            }
        };
        let mut pairs = Vec::new();
        for first in brep.vertex_edges(vertex)? {
            let Some(middle) = brep.edge_other_vertex(first, Some(vertex))? else {
                continue;
            };
            if middle == vertex || mated(first) || mated(middle) {
                continue;
            }
            for second in brep.vertex_edges(middle)? {
                if second == first || mated(second) {
                    continue;
                }
                let Some(end) = brep.edge_other_vertex(second, Some(middle))? else {
                    continue;
                };
                if end != vertex && end != middle && self.ends_loop(brep, end, other_side)? {
                    pairs.push((first, middle, second, end));
                }
            }
        }
        Ok(pairs)
    }

    /// Whether the edges `a` and `b` lie along each other within the sum of their tolerances,
    /// proved over their whole lengths (`run_along_gap_bound`); a pair without a bound does not.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an unknown handle or an edge without a curve; those of
    /// the bound.
    fn lies_along(k: &Kernel, brep: &impl IntersectorBrep<O>, a: O, b: O) -> Result<bool> {
        let unknown = || invalid(OP_CLOSE_LOOP, "edge handle is unknown");
        let curve = |e| curve_of(brep, brep.edge_curve(e).ok_or_else(unknown)?);
        let interval = |e| brep.edge_interval(e).ok_or_else(unknown);
        let tolerance = tol_of(brep, a)? + tol_of(brep, b)?;
        let gap = crate::intersect::curve_class::run_along_gap_bound(
            k,
            curve(a)?,
            &interval(a)?,
            curve(b)?,
            &interval(b)?,
            tolerance,
        )?;
        Ok(gap.is_some_and(|gap| gap <= tolerance))
    }

    /// The edges of `vertex` (of the other B-rep when `other_side`), in the vertex's order,
    /// with those whose far vertex ends the intersection loop ([`Self::ends_loop`]) first.
    /// Not upstream (#16935): see the module's Deviations.
    ///
    /// # Errors
    ///
    /// Those of the vertex and edge walks.
    fn loop_ends_first(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        vertex: O,
        other_side: bool,
    ) -> Result<Vec<O>> {
        let mut to_ends = Vec::new();
        let mut others = Vec::new();
        for e in brep.vertex_edges(vertex)? {
            let far = brep.edge_other_vertex(e, Some(vertex))?;
            let to_end = match far {
                Some(v) if v != vertex => self.ends_loop(brep, v, other_side)?,
                _ => false,
            };
            if to_end {
                to_ends.push(e);
            } else {
                others.push(e);
            }
        }
        to_ends.extend(others);
        Ok(to_ends)
    }

    /// Whether `vertex` (of the other B-rep when `other_side`) ends an intersection loop: it is
    /// mated, and it has one common edge, a closed edge counting twice (the count of
    /// `SmMerge::MarkCommon`'s single vertices).
    ///
    /// # Errors
    ///
    /// Those of the vertex and edge walks.
    fn ends_loop(
        &self,
        brep: &impl IntersectorBrepP2<O>,
        vertex: O,
        other_side: bool,
    ) -> Result<bool> {
        let mate = |x: O| {
            if other_side {
                self.brep_mate(Some(x))
            } else {
                self.other_mate(Some(x))
            }
        };
        if mate(vertex).is_none() {
            return Ok(false);
        }
        let mut count = 0_usize;
        for e in brep.vertex_edges(vertex)? {
            if mate(e).is_some() {
                count += 1;
            }
            if brep.edge_other_vertex(e, Some(vertex))? == Some(vertex) {
                count += 1;
            }
        }
        Ok(count == 1)
    }

    /// `SM_CAST_PTR`: the mate when it is of `kind`, else null.
    fn cast(mate: Option<O>, kind: ClassObjectKind) -> Option<O> {
        mate.filter(|m| m.class_kind() == kind)
    }

    /// `CloseIntersectionLoop`'s coincidence test: `BrepCurveSolve(pBrep, *pEdge->GetCurve(),
    /// pEdge->GetInterval(), SM_SO_INTERSECT, SM_SR_ALL, pEdge->GetTolerance(),
    /// SM_BIG_DOUBLE, NULL, ..)` with `brep`'s editing disabled, and whether a solution is a
    /// range of values.
    fn edge_coincident_with_brep(
        k: &Kernel,
        geometry: &mut impl IntersectorBrepP2<O>,
        edge: O,
        brep: O,
    ) -> Result<bool> {
        let curve = geometry
            .edge_curve(edge)
            .ok_or(invalid(OP_CLOSE_LOOP, "edge handle is unknown"))?
            .ok_or(invalid(OP_CLOSE_LOOP, "edge without curve"))?;
        let interval = geometry
            .edge_interval(edge)
            .ok_or(invalid(OP_CLOSE_LOOP, "edge handle is unknown"))?;
        let tolerance = tol_of(geometry, edge)?;
        let old_edit = geometry.set_editing_enabled(brep, false)?;
        let solved = solve_with_face_caches(k, geometry, |objects| {
            let curve_ref = CurveRef {
                curve: objects.curve(curve)?,
                handle: curve,
            };
            TopologySolver::brep_curve_solve(
                k,
                objects,
                Some(brep),
                curve_ref,
                &interval,
                TopologySolveOptions {
                    operation: SolverOperation::Intersect,
                    requested: SolutionRequested::All,
                    tolerance_3d: tolerance,
                    best_answer_so_far_sq: BIG_DOUBLE,
                    opt_vectors: &[],
                },
            )
        });
        geometry.set_editing_enabled(brep, old_edit)?;

        // check every solution - for a coincident solution
        Ok(solved?
            .as_slice()
            .iter()
            .any(|sol| sol.solution_type == SolutionType::RangeOfValues))
    }

    // ---- intersect, insert, relate ----------------------------------------------------

    /// `IntersectInsertRelate()`: makes the proto topology manager (capture distance
    /// 0.01, at least 2000 times the approximation tolerance), intersects the
    /// topology, resolves and imprints the intersections, sets the relationships and
    /// deletes the manager. `ti` is the handle the manager stores for this
    /// intersector. Returns the curve handles deleted.
    ///
    /// # Errors
    ///
    /// Those of the manager's construction, `IntersectTopology` and
    /// `ResolveIntersections` (the manager then stays installed, as upstream leaks
    /// it); every error of the imprint that may have edited a B-rep, after deleting
    /// the manager (SolidCraft fix af8db37: upstream goes on with the half-imprinted
    /// B-reps, UB-242, which [`Kernel::note_upstream_ub`] records); an imprint failure
    /// that edited nothing, or a failing `GlueCoincidentBrepVertices`, only warns, as
    /// upstream;
    /// [`SolidError::InvalidInput`] without both B-reps. Where the manager's
    /// destructor would read a freed proto edge upstream (UB-175) the port's defined
    /// teardown goes on and [`Kernel::note_upstream_ub`] records `"UB-175"`, also when
    /// `SetRelationships` or an editing imprint failed (upstream still runs that
    /// teardown); not after a failed `IntersectTopology` or `ResolveIntersections`,
    /// where upstream returns without deleting the manager.
    pub fn intersect_insert_relate(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        ti: O,
    ) -> Result<Vec<O>> {
        crate::profile::profile_scope!(k, "boolean::intersect_insert_relate");
        self.dropped_definition = None;
        // Capture Distance (see upstream's [B669] note)
        let mut capture_distance = 0.01;

        // Make sure it's not smaller than our tolerance value.
        let topo_int_tol = self.this_approx_tol_3d();
        if capture_distance < topo_int_tol * 2000.0 {
            capture_distance = topo_int_tol * 2000.0;
        }

        let this = self.brep.ok_or(invalid(OP_INSERT_RELATE, "no B-rep"))?;
        let other = self
            .other
            .ok_or(invalid(OP_INSERT_RELATE, "no other B-rep"))?;

        // Not upstream (#15718): a vertex of one operand within the intersection tolerance
        // of a line edge of the other, off that edge's ends and off its line by more than
        // rounding (a near miss), is one point with its drop on
        // the edge, decided once here (the edge split there) for every curve through it;
        // and two line edges whose ends then lie within their intersection tolerance of
        // each other, end for end, are one coincident interval, where a crossing of the two
        // is no event (`ProtoTopologyManager::set_coincident_edges`). Both precede the
        // capture distance below, which the split vertices bound like every other.
        self.vertices_on_edges = split_edges_at_vertices(k, brep, this, other)?;
        for (v, nv) in split_edges_at_vertices(k, brep, other, this)? {
            self.vertices_on_edges.push((nv, v));
        }
        let coincident_edges = coincident_line_edges(k, brep, this, other)?;
        self.coincident_line_edges.clone_from(&coincident_edges);

        // A proto vertex's ball never reaches two distinct vertices of one operand. Two
        // vertices a distance d apart are never both closer than d / 2 to one point, so the
        // capture distance stays below half the smallest distance between two vertices of
        // either operand; it never drops below the intersection tolerance, within which
        // points are one. Upstream's capture distance is unbounded: with a STEP file's
        // tolerances (0.01 everywhere) it is 10 mm, every vertex of a 30 mm rim was captured
        // into one proto vertex, and the rim minus its own copy failed in the merge.
        let mut nearest = f64::INFINITY;
        for b in [brep.brep_arena(this)?, brep.brep_arena(other)?] {
            nearest = nearest.min(nearest_vertex_pair_distance(b)?);
        }
        if nearest.is_finite() {
            capture_distance = capture_distance.min(max2(0.5 * nearest, topo_int_tol));
        }

        let mut mgr = ProtoTopologyManager::new(
            k,
            (this, brep.brep_arena(this)?),
            (other, brep.brep_arena(other)?),
            ti,
            self.this_approx_tol_3d,
            capture_distance,
            0.0,
        )?;
        mgr.set_coincident_edges(
            coincident_edges
                .into_iter()
                .map(|(e1, e2, _)| (e1, e2))
                .collect(),
        );
        self.proto_topo_mgr = Some(mgr);

        // Intersect Topology; if that didn't work, quit before we mess up the Breps.
        let mut deleted = self.intersect_topology(k, brep)?;

        // Resolve Intersections; if that didn't work, quit before we mess up the Breps.
        deleted.extend(self.resolve_intersections(k, brep)?);

        // Imprint Intersections, now we'll modify the Breps. If that didn't work and a
        // failing imprint edited a Brep, the Breps are partly imprinted and no longer
        // consistent: stop here, so that no caller goes on to relate, classify or
        // measure them (SolidCraft change, tangency-labs/smlib af8db37; upstream only
        // warns and overwrites the status). A failure that edited nothing (an edge
        // definition without a final vertex, or a MakeEdgeInFace that finds no vertex
        // sector before its first edit) leaves the Breps consistent, and upstream goes on;
        // so does a failing GlueCoincidentBrepVertices (UB-242 addendum, glue failure).
        // Not upstream (#35699): the first edge definition left out that way is kept, so a
        // merge that fails later names it as the cause (`take_dropped_definition`).
        let mut dropped = None;
        let outcome = self
            .imprint_intersections_reporting_edits(k, brep)
            .and_then(|o| {
                if o.failure_edited {
                    o.status.map(|()| o.deleted)
                } else {
                    // If that didn't work, inform the public (SE_MSG: the status is
                    // overwritten below).
                    dropped = o.dropped;
                    Ok(o.deleted)
                }
            });
        self.dropped_definition = dropped;
        match outcome {
            Ok(d) => deleted.extend(d),
            Err(e) => {
                // upstream goes on here with the half-imprinted B-reps (UB-242) to
                // `SetRelationships` (which only reads the proto topology) and the same
                // manager teardown, so UB-175 is decided here as below
                if let Some(mut mgr) = self.proto_topo_mgr.take() {
                    if !e.is_cancelled() && teardown_reads_freed(&mgr) {
                        k.note_upstream_ub("UB-175");
                    }
                    let _ = mgr.destroy();
                }
                if !e.is_cancelled() {
                    k.note_upstream_ub("UB-242");
                }
                return Err(e);
            }
        }

        // Set relationship maps.
        let status = self.set_relationships(k, brep);

        // all done - clean up and exit
        let mut reads_freed = false;
        if let Some(mut mgr) = self.proto_topo_mgr.take() {
            reads_freed = teardown_reads_freed(&mgr);
            deleted.extend(mgr.destroy());
        }
        if reads_freed {
            // Upstream reads a freed proto edge here (UB-175), whatever `SetRelationships`
            // returned (the delete precedes the return); the arena teardown above is
            // defined, so the port goes on with its result and records the condition.
            k.note_upstream_ub("UB-175");
        }
        status?;
        Ok(deleted)
    }

    /// `IntersectTopology()`: empties the manager, then intersects the shell
    /// vertices and wire (and, per `intersect_lamina_edges`, lamina) edges of each
    /// B-rep with the other, then every face pair not registered in the intersection
    /// table: coincident surfaces collect their proto edges into a proto face; each
    /// interval pair of the face intersection's classifications becomes a proto edge
    /// and each single-point intersection that classifies to imprintable topology of
    /// both faces a proto vertex. Finally intersecting proto edges are split and
    /// edge-less proto vertices lying on a proto edge are removed. Returns the curve
    /// handles deleted.
    ///
    /// # Errors
    ///
    /// Those of `CoincidenceCheck`, `SmFace::FaceIntersect` (`SER`) and
    /// [`IntersectorBrepP2::brep_faces`]; [`SolidError::Unported`] for
    /// `FaceIntersect` (`topology.face_p3`), `Point3DClassify` (`query.face_p1`) and
    /// the callees of [`intersect_shell_vertices`] / [`intersect_wire_lamina_edges`];
    /// [`SolidError::InvalidInput`] without a manager or B-reps, or for a face without
    /// surface.
    #[allow(clippy::too_many_lines)]
    pub fn intersect_topology(
        &mut self,
        k: &Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
    ) -> Result<Vec<O>> {
        let approx_tol = self.this_approx_tol_3d;
        let lamina = self.intersect_lamina_edges;
        let this = self
            .brep
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no B-rep"))?;
        let other = self
            .other
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no other B-rep"))?;
        let mut deleted: Vec<O> = Vec::new();

        // Init output
        self.proto_topo_mgr
            .as_mut()
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no proto topology manager"))?
            .reset();

        let faces1 = brep.brep_faces(this)?;
        let faces2 = brep.brep_faces(other)?;

        {
            let mgr = self
                .proto_topo_mgr
                .as_mut()
                .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no proto topology manager"))?;

            // Process ShellVertex Intersections (statuses unchecked).
            ignore_soft(intersect_shell_vertices(k, brep, this, other, false, mgr))?;
            ignore_soft(intersect_shell_vertices(k, brep, other, this, true, mgr))?;

            // Now do Wire Edges.
            let do_lamina = lamina == 1 || lamina == 2; // 1: both Breps, 2: m_pBrep
            ignore_soft(intersect_wire_lamina_edges(
                k, brep, this, other, do_lamina, false, approx_tol, mgr,
            ))?;
            let do_lamina = lamina == 1 || lamina == 3; // 3: m_pOther
            ignore_soft(intersect_wire_lamina_edges(
                k, brep, other, this, do_lamina, true, approx_tol, mgr,
            ))?;

            // Not upstream: each operand vertex put on the other's edge and the vertex made
            // there are one proto vertex before any curve is classified.
            for &(v1, v2) in &self.vertices_on_edges {
                let mut pc1 = PointClassification::new(object_zone_tol_3d(k, &*brep, Some(v1))?);
                pc1.set_class_object(PointClassType::Vertex, Some(v1));
                let mut pc2 = PointClassification::new(object_zone_tol_3d(k, &*brep, Some(v2))?);
                pc2.set_class_object(PointClassType::Vertex, Some(v2));
                ignore_soft(mgr.find_or_create_proto_vertex_pcs(k, brep, &mut pc1, &mut pc2))?;
            }
        }

        // Not upstream (WR-527, #1526/#1527): each face's bounding box, for skipping the pairs
        // below that lie apart. A box that cannot be computed, or holds nothing, rules
        // nothing out.
        let face_boxes = |faces: &[O]| -> Result<Vec<Extent3d>> {
            let mut out = Vec::with_capacity(faces.len());
            for &f in faces {
                k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                let b = match brep.face_calculate_bounding_box(k, f, false) {
                    Ok(b) if !b.has_negative_volume() => b,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    _ => {
                        let mut b = Extent3d::new();
                        b.set_unbounded();
                        b
                    }
                };
                out.push(b);
            }
            Ok(out)
        };
        let (mut boxes1, mut boxes2) = (face_boxes(&faces1)?, face_boxes(&faces2)?);
        // Not upstream: those boxes narrowed to what each face holds
        // (`query::face::p1::proved_bounding_box`). The box above of a curved face is its
        // surface's whole control net, so a sliver of a whole turn was paired with every
        // face round its ring, and each such pair cost a surface intersection that found
        // nothing. Only the faces those boxes pair are boxed again, and nothing is made or
        // written on the operands (a UV trim made here, before the intersections that would
        // make it, would change what they make): a face's missing trims are made on a copy
        // standing for its operand, one per operand, made at its first need.
        {
            let (paired1, paired2) = loosely_paired(&boxes1, &boxes2, self.this_approx_tol_3d());
            for (faces, paired, boxes) in [
                (&faces1, paired1, &mut boxes1),
                (&faces2, paired2, &mut boxes2),
            ] {
                // A missing trim needs one mutable scratch copy. Keep that case on
                // the serial path and share only fully prepared faces across workers.
                if !crate::beside::declines(k) {
                    let jobs: Vec<_> = faces
                        .iter()
                        .zip(&paired)
                        .enumerate()
                        .filter_map(|(i, (&f, &paired))| {
                            if !paired {
                                return None;
                            }
                            let (body, EntityRef::Face(face)) = brep.topology_entity(f)? else {
                                return None;
                            };
                            Some((i, body, face))
                        })
                        .collect();
                    if jobs.len() >= 2
                        && jobs.iter().all(|&(_, body, face)| {
                            crate::topology::trimming_tools::face_uv_curves_present(body, face)
                                .unwrap_or(false)
                        })
                    {
                        if let Some(results) = crate::beside::work_beside(k, jobs.len(), |wk, i| {
                            let &(_, body, face) = jobs
                                .get(i)
                                .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "missing face box job"))?;
                            crate::query::face::p1::proved_bounding_box(wk, body, face, &mut None)
                        }) {
                            for ((i, _, _), (proved, counted)) in jobs.into_iter().zip(results) {
                                k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                                k.work_counters.add_counted(&counted);
                                if let (Some(b), Some(proved)) = (boxes.get_mut(i), proved?) {
                                    *b = b.intersect(&proved).unwrap_or(proved);
                                }
                            }
                            continue;
                        }
                    }
                }
                let mut scratch = None;
                for ((&f, paired), b) in faces.iter().zip(paired).zip(boxes.iter_mut()) {
                    k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                    if !paired {
                        continue;
                    }
                    if let Some((arena, EntityRef::Face(face))) = brep.topology_entity(f) {
                        if let Some(proved) = crate::query::face::p1::proved_bounding_box(
                            k,
                            arena,
                            face,
                            &mut scratch,
                        )? {
                            // both hold the face: so does their common part
                            *b = b.intersect(&proved).unwrap_or(proved);
                        }
                    }
                }
            }
        }
        // (the fork's tangency-labs/smlib@84a7998) the other B-rep's faces whose box may
        // lie within the tolerance of a face's box: a superset of the pairs the box test
        // below keeps, in ascending order. The pairs it leaves out reach nothing before
        // that test but lookups without effect (no intersection table is registered).
        let pair_search = self
            .intersection_table()
            .is_none()
            .then(|| SpatialIndex::new(boxes2.iter().copied().map(Some)));

        // Not upstream: face pairs whose boundaries share a pre-mated coincident line edge
        // pair (`coincident_line_edges`), mapped to the exact threshold that mated those edges.
        // Parallel planar faces in this map check surface coincidence at that same threshold so
        // `intersect_topology` agrees with the edge mates even under nonuniform tolerances.
        let coincident_face_pairs: std::collections::BTreeMap<(O, O), f64> =
            if self.coincident_line_edges.is_empty() {
                std::collections::BTreeMap::new()
            } else {
                let mut left_faces: std::collections::BTreeMap<O, Vec<O>> =
                    std::collections::BTreeMap::new();
                let mut right_faces: std::collections::BTreeMap<O, Vec<O>> =
                    std::collections::BTreeMap::new();
                for &(e1, e2, _) in &self.coincident_line_edges {
                    left_faces.entry(e1).or_default();
                    right_faces.entry(e2).or_default();
                }
                for &f1 in &faces1 {
                    for e in brep.face_edges(f1)? {
                        if let Some(list) = left_faces.get_mut(&e) {
                            list.push(f1);
                        }
                    }
                }
                for &f2 in &faces2 {
                    for e in brep.face_edges(f2)? {
                        if let Some(list) = right_faces.get_mut(&e) {
                            list.push(f2);
                        }
                    }
                }
                let mut pairs: std::collections::BTreeMap<(O, O), f64> =
                    std::collections::BTreeMap::new();
                for &(e1, e2, edge_tol) in &self.coincident_line_edges {
                    if let (Some(fs1), Some(fs2)) = (left_faces.get(&e1), right_faces.get(&e2)) {
                        for &f1 in fs1 {
                            for &f2 in fs2 {
                                pairs
                                    .entry((f1, f2))
                                    .and_modify(|t| *t = max2(*t, edge_tol))
                                    .or_insert(edge_tol);
                            }
                        }
                    }
                }
                pairs
            };

        // Finally, the Face-Face intersections: first every pair's curves and points (no
        // proto topology of theirs yet), so that the contacts a rule declares from them are
        // known before the first of their proto vertices is made.
        let mut intersections = Vec::new();
        // the pairs whose crossing lies inside a coincident pair of their faces
        let mut dropped_crossings: Vec<(O, O)> = Vec::new();
        // Not upstream: each face's edge piece boxes and control net span boxes, made the
        // first time a pair asks (`chords_apart`, `spans_apart`).
        let mut edge_pieces: std::collections::BTreeMap<O, Option<EdgePieces>> =
            std::collections::BTreeMap::new();
        let mut span_boxes: std::collections::BTreeMap<O, Option<Vec<Extent3d>>> =
            std::collections::BTreeMap::new();
        for (ii, &f1) in faces1.iter().enumerate() {
            k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
            let pairs: Vec<usize> = match (&pair_search, boxes1.get(ii)) {
                (Some(search), Some(box1)) => search.boxes_in_box(box1, self.this_approx_tol_3d()),
                _ => (0..faces2.len()).collect(),
            };
            for jj in pairs {
                k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                let Some(&f2) = faces2.get(jj) else {
                    continue;
                };
                // (the SolidCraft fork's work count)
                k.work_counters.add_face_pair();
                let s1 = brep
                    .face_surface(f1)
                    .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "face handle is unknown"))?;
                let s2 = brep
                    .face_surface(f2)
                    .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "face handle is unknown"))?;

                // See if this surface/surface xsect has been saved (status unchecked;
                // the copies it makes are not deleted upstream).
                let existing = self.check_if_have_existing_ssi(brep, s1, s2)?;
                if existing.have_existing_ssi {
                    continue;
                }

                // No existing SSI, check coincidence or intersection.
                let tol = self.this_approx_tol_3d();

                // (WR-527) no work - faces farther apart than the intersection
                // tolerance cannot meet
                if let (Some(box1), Some(box2)) = (boxes1.get(ii), boxes2.get(jj)) {
                    if box1.are_disjoint(box2, tol) {
                        continue;
                    }
                }

                // Check for coincident surfaces -- partial coincidence is ok.
                let surf1 = s1.ok_or(invalid(OP_INTERSECT_TOPOLOGY, "face without surface"))?;
                let surf2 = s2.ok_or(invalid(OP_INTERSECT_TOPOLOGY, "face without surface"))?;
                // Not upstream: no work either for a pair whose boxes overlap only away from
                // the plane of a planar face of theirs (`pair_apart_off_planes`).
                if let (Some(box1), Some(box2), Some(t1), Some(t2)) = (
                    boxes1.get(ii),
                    boxes2.get(jj),
                    ProtoBrep::topology_tolerance(&*brep, f1),
                    ProtoBrep::topology_tolerance(&*brep, f2),
                ) {
                    let plane = |s| brep.surface(s).and_then(plane_of);
                    let (plane1, plane2) = (plane(surf1), plane(surf2));
                    let margin = tol + t1 + t2;
                    if pair_apart_off_planes(box1, box2, [plane1, plane2], tol, margin) {
                        continue;
                    }
                    // Not upstream: a curved face meets the other only where a span of its
                    // control net reaches the other's box and plane (`spans_apart`).
                    if plane1.is_none() || plane2.is_none() {
                        for (f, s, plane) in [(f1, surf1, plane1), (f2, surf2, plane2)] {
                            if plane.is_none() && !span_boxes.contains_key(&f) {
                                let domain = ProtoBrep::face_uv_domain(&*brep, f);
                                let spans = brep
                                    .surface(s)
                                    .zip(domain)
                                    .and_then(|(s, d)| net_span_boxes(s, &d))
                                    .map(|mut v| {
                                        let t =
                                            ProtoBrep::topology_tolerance(&*brep, f).unwrap_or(0.0);
                                        for b in &mut v {
                                            b.expand_absolute(t);
                                        }
                                        v
                                    });
                                span_boxes.insert(f, spans);
                            }
                        }
                        let single1 = [*box1];
                        let single2 = [*box2];
                        let p1: Option<&[Extent3d]> = if plane1.is_some() {
                            Some(&single1)
                        } else {
                            span_boxes.get(&f1).and_then(Option::as_deref)
                        };
                        let p2: Option<&[Extent3d]> = if plane2.is_some() {
                            Some(&single2)
                        } else {
                            span_boxes.get(&f2).and_then(Option::as_deref)
                        };
                        if let (Some(p1), Some(p2)) = (p1, p2) {
                            if spans_apart(p1, p2, box1, box2, [plane1, plane2], tol, margin) {
                                continue;
                            }
                        }
                    }
                    // Not upstream: two planar faces on crossing planes meet only where
                    // their edges near the other's plane allow (`chords_apart`).
                    if let (Some(p1), Some(p2)) = (plane1, plane2) {
                        // (parallel planes have no such segments)
                        if p1.1.cross(p2.1).length() > 0.0 {
                            for f in [f1, f2] {
                                if let std::collections::btree_map::Entry::Vacant(slot) =
                                    edge_pieces.entry(f)
                                {
                                    let pieces = edge_piece_boxes(k, &*brep, f);
                                    slot.insert(pieces.map(EdgePieces::new));
                                }
                            }
                            if let (Some(Some(e1)), Some(Some(e2))) =
                                (edge_pieces.get(&f1), edge_pieces.get(&f2))
                            {
                                if chords_apart(e1, e2, p1, p2, tol, margin) {
                                    continue;
                                }
                            }
                        }
                    }
                }
                // Not upstream: two parallel planar faces are one place within the coincidence
                // rule (`coincidence_reach_3d`, the larger of their zone tolerances), whatever
                // the shape of their edges. At `tol` alone, two discs farther apart than `tol`
                // but within the rule were two faces here while their rims were one, and a union
                // left two solids (tangency-labs/solidcraft#39797). Faces that share a pre-mated
                // coincident line edge pair (`coincident_line_edges`) check plane coincidence at
                // the threshold that mated their edges, where that is larger, so they imprint
                // their remaining edges rather than disagreeing with their mated edges. Guarding
                // on parallel normals keeps `Plane::coincidence_check` from widening its angular
                // tolerance on tilted planar faces.
                let coinc_tol = match (
                    brep.surface(surf1).and_then(plane_of),
                    brep.surface(surf2).and_then(plane_of),
                ) {
                    (Some(p1), Some(p2)) if p1.1.cross(p2.1).length() <= crate::math::EFF_ZERO => {
                        let size = [boxes1.get(ii), boxes2.get(jj)]
                            .into_iter()
                            .flatten()
                            .flat_map(|b| [b.min(), b.max()])
                            .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
                            .fold(0.0, max2);
                        let one_place = coincidence_reach_3d(
                            k,
                            object_zone_tol_3d(k, brep, Some(f1))?,
                            object_zone_tol_3d(k, brep, Some(f2))?,
                            size,
                        );
                        let mated = coincident_face_pairs.get(&(f1, f2)).copied();
                        [Some(one_place), mated]
                            .into_iter()
                            .flatten()
                            .filter(|t| t.is_finite())
                            .fold(tol, max2)
                    }
                    _ => tol,
                };
                let (mut are_coincident, _coincident_distance) =
                    surface_coincidence_check(k, brep, surf1, surf2, coinc_tol, false)?;
                // Not upstream (#36787): the check above compares whole surfaces, and two round
                // walls whose axes lean apart by a hair part beyond the tolerance far from
                // where the faces meet. The faces meet only where both their boxes reach: walls
                // that are one within the tolerance there are a coincident pair, and the
                // crossing the surfaces have in that band is no event (docs/booleans.md §5).
                if !are_coincident && !k.caches.leaning_walls_apart.get() {
                    if let (Some(box1), Some(box2), Some(t1), Some(t2), Some(s1), Some(s2)) = (
                        boxes1.get(ii),
                        boxes2.get(jj),
                        ProtoBrep::topology_tolerance(&*brep, f1),
                        ProtoBrep::topology_tolerance(&*brep, f2),
                        brep.surface(surf1),
                        brep.surface(surf2),
                    ) {
                        let reach = xsect_tol_3d_from_zones(k, t1, t2);
                        are_coincident =
                            crate::query::face::p1::walls_are_one(s1, s2, reach, box1, box2);
                    }
                }

                // Not upstream (#15718; replaces WR-614's removal after the fact): two planes
                // whose crossing lies inside a coincident pair of their faces make no curve,
                // no edge definition and no vertex definitions for it
                if !are_coincident && crossing_inside_coincident_pair(k, brep, f1, f2)? {
                    dropped_crossings.push((f1, f2));
                    continue;
                }

                let ang_tol_deg = 20.0;
                k.work_counters.add_face_intersection();
                let mut uv_curves1 = Vec::new();
                let mut uv_curves2 = Vec::new();
                let mut int_pts: Vec<Point3> = Vec::new();
                let mut fi = face_face_intersect_curves(
                    k,
                    brep,
                    f1,
                    f2,
                    tol,
                    ang_tol_deg,
                    Some(&mut uv_curves1),
                    Some(&mut uv_curves2),
                    Some(&mut int_pts),
                    &FaceIntersectOutputs {
                        this_crv_classes: true,
                        other_crv_classes: true,
                        cc_3d_crvs: true,
                        this_cc_uv_crvs: true,
                        other_cc_uv_crvs: true,
                    },
                    Some(are_coincident),
                )?;

                // All of the curves created in FaceIntersect() are copied into new
                // EdgeDefinition objects and deleted here (SmObjsDelete).
                deleted.extend(fi.curves_3d.iter().copied());
                deleted.extend(uv_curves1.iter().copied());
                deleted.extend(uv_curves2.iter().copied());
                for list in &fi.cc_curves {
                    deleted.extend(list.iter().copied());
                }

                // low work - no curve or point XSects to process.
                if fi.curves_3d.is_empty() && int_pts.is_empty() {
                    continue;
                }

                // (SM_ASSERT(sCCs2.GetSize() == lNumCCs) only reports; a shorter second
                // list is read past its end)
                if fi.cc2.len() < fi.cc1.len() {
                    return Err(invalid(
                        OP_INTERSECT_TOPOLOGY,
                        "classification lists differ",
                    ));
                }

                // Make sure that all PointClasses can evaluate their positions.
                for (cc1, cc2) in fi.cc1.iter_mut().zip(fi.cc2.iter_mut()) {
                    cc1.set_point_class_parameters_mut(k, brep, false)?;
                    cc2.set_point_class_parameters_mut(k, brep, false)?;
                }
                intersections.push((f1, f2, are_coincident, fi, int_pts));
            }
        }

        // Not upstream (#18166): a curve over a strip of a face within the tolerance of
        // the other face beside an edge the coincident pairs imprint is no event (module
        // docs of `curved_strip`).
        #[cfg(test)]
        super::curved_strip::probe(k, &*brep, &intersections)?;
        drop_strip_crossings(k, &*brep, &mut intersections, approx_tol)?;

        // Not upstream (#29376): an edge that lies along a face of the other operand within
        // the error of its own construction takes the curves that face cuts beside it
        // (module docs of `edge_along_face`).
        merge_runs_beside_edges(k, brep, &mut intersections)?;

        // Not upstream (tangency-labs/solidcraft#36677): where the operands share an edge, the
        // curve of two faces at it that weaves beside it is that edge (same module docs).
        drop_runs_beside_shared_edges(k, brep, &mut intersections)?;

        // Not upstream (tangency-labs/solidcraft#29265): a run along an edge that the
        // classification splits where it enters a neighbour edge's zone is one run along
        // that edge (module docs of `duplicate_edge_run`).
        merge_runs_read_on_neighbour_edges(k, &*brep, &mut intersections)?;

        // Not upstream (WR-647): a curve's run along part of an edge that another curve of
        // the same pair is from end to end is a second copy of that edge, no event
        // (module docs of `duplicate_edge_run`).
        drop_duplicate_edge_runs(k, &*brep, &mut intersections)?;

        // Not upstream (tangency-labs/solidcore#3655): a curve's run along an edge whose
        // other face is the same analytic surface as the pair's other face, and copied onto
        // it by their coincident pair, is a second copy of that edge (module docs of
        // `coincident_copy_run`).
        drop_runs_along_coincident_copies(k, &*brep, &mut intersections, approx_tol)?;

        // Not upstream (tangency-labs/solidcraft#30355): a grazing stub along a boundary edge E
        // whose UV piece is certified outside E's trim on the face right before E's vertex V,
        // unsupported by E's other faces Z or any other event at its free end, is no edge.
        drop_grazing_edge_spurs(k, brep, &mut intersections)?;

        // Not upstream (tangency-labs/solidcraft#43110): the edges of a strip whose crossing was
        // dropped above, where the curves of the faces beside it stop short of them (module docs
        // of `coincident_strip`).
        deleted.extend(missing_strip_edges(
            k,
            brep,
            &dropped_crossings,
            Matched {
                corners: &self.vertices_on_edges,
                edges: &self.coincident_line_edges,
            },
            &mut intersections,
            approx_tol,
        )?);

        // Not upstream: the contact points the strip rule proves (module docs of
        // `coincident_strip`), declared before any proto vertex of a face pair is made.
        let mut contacts = strip_contacts(k, brep, &intersections, approx_tol)?;
        // (#19680) and those of the strips between a curve and a seam beside it
        let (seam_contacts, seam_runs) = seam_strip_contacts(k, &*brep, &intersections)?;
        contacts.extend(seam_contacts);
        // (tangency-labs/solidcraft#41283) and a curve as near a seam as an edge may be is on it
        // (module docs of `seam_run`)
        read_runs_on_seams(k, &*brep, &mut intersections, &seam_runs)?;
        self.proto_topo_mgr
            .as_mut()
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no proto topology manager"))?
            .set_declared_contacts(contacts);

        let mut found_intervals = false;
        for (f1, f2, are_coincident, mut fi, int_pts) in intersections {
            k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
            let mut coinc_pes = Vec::new();
            let mgr = self
                .proto_topo_mgr
                .as_mut()
                .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no proto topology manager"))?;

            // for each CurveClassification pair returned from intersector
            // (SM_ASSERT(sCCs2.GetSize() == lNumCCs) only reports; a shorter
            // second list is read past its end)
            let num_ccs = fi.cc1.len();
            for kk in 0..num_ccs {
                let (Some(cc1), Some(cc2)) = (fi.cc1.get_mut(kk), fi.cc2.get_mut(kk)) else {
                    return Err(invalid(
                        OP_INTERSECT_TOPOLOGY,
                        "classification lists differ",
                    ));
                };
                let num_ivls = cc1.size();

                found_intervals |= num_ivls > 0;
                for ll in 0..num_ivls {
                    let mut ci1 = *cc1.at(ll)?;
                    let mut ci2 = *cc2.at(ll)?;
                    // (status unchecked upstream). Not upstream (#18927): a failed step of
                    // making the interval's edge (any but the geometric quits, which make
                    // no edge) refuses the Boolean, which would otherwise build a body
                    // lacking that edge or its definition; that holds too where another
                    // face pair made the edge already.
                    let (found, _was_created) = match split_soft(
                        mgr.find_or_create_needed_proto_edge(
                            k, brep, approx_tol, cc1, &mut ci1, cc2, &mut ci2,
                        ),
                    )? {
                        Ok(r) => r,
                        // (a preparation request is retried by its caller, as it is)
                        Err(cause @ SolidError::PreparationRequired { .. }) => return Err(cause),
                        Err(cause) => {
                            return Err(Failure::new(
                                OP_INTERSECT_TOPOLOGY,
                                BooleanFailure::IntervalEdgeNotMade,
                            )
                            .caused_by(cause)
                            .into_error())
                        }
                    };
                    *cc1.at_mut(ll)? = ci1;
                    *cc2.at_mut(ll)? = ci2;

                    // remember pNewPE is part of the trim boundary of this
                    // coincident face pair
                    if let Some(pe) = found {
                        if are_coincident {
                            add_unique(&mut coinc_pes, pe);
                        }
                    }
                }
            }

            // Process single-point intersections.
            let f1_zone_tol = tol_of(brep, f1)?;
            let f2_zone_tol = tol_of(brep, f2)?;
            for &pt in &int_pts {
                let mut pc1 = PointClassification::new(f1_zone_tol);
                let mut pc2 = PointClassification::new(f2_zone_tol);

                // classify the point against both faces; skip what doesn't classify
                let st1 = brep.face_point_3d_classify(k, f1, pt, f1_zone_tol, true, &mut pc1, None);
                let st2 = brep.face_point_3d_classify(k, f2, pt, f2_zone_tol, true, &mut pc2, None);
                if ignore_soft(st1)?.is_none() {
                    continue;
                }
                if ignore_soft(st2)?.is_none() {
                    continue;
                }

                // skip what doesn't classify to imprintable topology in both
                if !can_imprint(pc1.point_class()) {
                    continue;
                }
                if !can_imprint(pc2.point_class()) {
                    continue;
                }

                // (status unchecked upstream; passed on here, WR-658)
                mgr.find_or_create_proto_vertex_pcs(k, brep, &mut pc1, &mut pc2)?;
            }

            // If the Faces are coincident, and there is some overlap - create a
            // ProtoFace. (status unchecked upstream; passed on here, WR-658)
            if are_coincident && !coinc_pes.is_empty() {
                let pf = mgr.create_proto_face(Some(f1), Some(f2), &coinc_pes)?;
                // Relate New ProtoFace to every pNewPF->CoincPE
                for &pe in &coinc_pes {
                    ignore_soft(mgr.relate_coincident_pf(pe, pf))?;
                }
            }
        }

        let mgr = self
            .proto_topo_mgr
            .as_mut()
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "no proto topology manager"))?;

        // Not upstream (#33616): the face pairs met in curves, but every interval of them ended
        // on two vertices, one of each B-rep, farther apart than their tolerance, so none was
        // imprinted. Nothing would be classified and the merge would give an operand back
        // unchanged, which the curves the operands meet in refute: refused by name.
        if found_intervals && mgr.proto_edges().is_empty() && mgr.apart_vertex_crossings > 0 {
            return Err(Failure::new(
                OP_INTERSECT_TOPOLOGY,
                BooleanFailure::IntersectionNotImprinted,
            )
            .into_error());
        }
        // Not upstream: proto vertices that a point's uncertainty region does not tell
        // apart are one (docs/booleans.md, "One point or two")
        mgr.combine_proto_vertices_with_incidence(k, &*brep)?;
        // Not upstream: a proto vertex on a face on both sides of its seam is on the seam
        // (module docs of `seam_straddle`)
        super::seam_straddle::define_proto_vertices_on_seams(k, brep, mgr)?;

        // 1. for every ProtoEdge pair - split ProtoEdges at ProtoEdge/ProtoEdge XSects
        // (the list is re-read after each split: splitting appends proto edges).
        let (split_deleted, pe_boxes) = split_proto_edge_pairs(k, brep, mgr)?;
        deleted.extend(split_deleted);

        // 2. for every ProtoEdge/ProtoVertex pair - remove edge-less proto vertices
        // coincident with a proto edge (count backward: they are removed from the list;
        // `remove_coincident_no_edge_proto_vertex` never edits `proto_edges`, so snapshot
        // the list once outside the loop).
        remove_coincident_proto_vertices(k, &*brep, mgr, &pe_boxes)?;

        Ok(deleted)
    }

    /// `SetRelationships()`: relates the final vertices of every vertex definition and
    /// the final edges of every edge definition of the manager (a definition without
    /// both is skipped with a warning; `Relate`'s status, unchecked upstream, is passed
    /// on here, WR-658). Coincident faces are not related (`sbRelateFaces` is `FALSE`).
    /// Always `SM_SUCCESS` upstream. Not upstream (#16937): an edge pair is not related
    /// where either edge's mate stands beside the other edge in its own operand
    /// ([`TopologyIntersector::mate_stands_beside`]), so a refusal `Relate` passes on is a
    /// conflict between edges at different places only.
    ///
    /// A pair is also left unrelated when its ends are not vertex
    /// mates, no pairing of those ends lies within the intersection tolerance, and
    /// neither edge already has a mate. Ends within that tolerance are one edge and are
    /// related; an edge that already has a mate is still passed to `Relate`.
    ///
    /// Not upstream (#17118): two definitions of one proto vertex that give one vertex
    /// of a B-rep two different vertices of the other make those two one vertex
    /// ([`TopologyIntersector::combine_images_of_one_vertex`]) instead of relating the
    /// shared vertex twice.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] without a manager or for deleted definitions;
    /// any error of `Relate`; those of the vertex combination.
    pub fn set_relationships(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
    ) -> Result<()> {
        let mgr = self
            .proto_topo_mgr
            .as_ref()
            .ok_or(invalid(OP_SET_RELS, "no proto topology manager"))?;

        // (the manager is not changed by Relate: collect the pairs first)
        let mut vertex_pairs: Vec<(Option<ProtoVertexId>, Option<O>, Option<O>)> = Vec::new();
        for vd in mgr.all_vertex_definitions()? {
            let d = mgr
                .vertex_def(vd)
                .ok_or(invalid(OP_SET_RELS, "vertex definition is deleted"))?;
            vertex_pairs.push((d.proto_vertex(), d.final_vertex(1), d.final_vertex(2)));
        }
        let mut edge_pairs: Vec<(Option<O>, Option<O>)> = Vec::new();
        for ed in mgr.all_edge_definitions()? {
            let d = mgr
                .edge_def(ed)
                .ok_or(invalid(OP_SET_RELS, "edge definition is deleted"))?;
            edge_pairs.push((d.final_edge(1), d.final_edge(2)));
        }

        // the proto vertices noted as taking in two points across a face's seam
        let straddling: std::collections::BTreeSet<ProtoVertexId> =
            mgr.seam_straddles().iter().map(|s| s.pv).collect();

        // the vertex pairs related here, indexed by each side's vertex in insertion order
        let mut related_by_v1: std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>> =
            std::collections::BTreeMap::new();
        let mut related_by_v2: std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>> =
            std::collections::BTreeMap::new();
        let mut deleted_edges: std::collections::BTreeSet<O> = std::collections::BTreeSet::new();
        let mut replaced_vertices: std::collections::BTreeMap<O, O> =
            std::collections::BTreeMap::new();
        for (pv, t1, t2) in vertex_pairs {
            let (Some(mut v1), Some(mut v2)) = (t1, t2) else {
                // WARN: Brep Topology not set.
                continue;
            };
            let resolve = |mut v: O, map: &std::collections::BTreeMap<O, O>| -> O {
                for _ in 0..=map.len() {
                    match map.get(&v) {
                        Some(&to) => v = to,
                        None => break,
                    }
                }
                v
            };
            v1 = resolve(v1, &replaced_vertices);
            v2 = resolve(v2, &replaced_vertices);
            if let Some(pv) = pv {
                let on_seam = straddling.contains(&pv);
                if self.combine_images_of_one_vertex(
                    k,
                    brep,
                    pv,
                    v1,
                    v2,
                    &related_by_v1,
                    &related_by_v2,
                    on_seam,
                    &edge_pairs,
                    &mut deleted_edges,
                    &mut replaced_vertices,
                )? {
                    continue;
                }
            }
            let r = self.relate(k, brep, Some(v1), Some(v2));
            if let (Ok(()), Some(pv)) = (&r, pv) {
                related_by_v1.entry(v1).or_default().push((v2, pv));
                related_by_v2.entry(v2).or_default().push((v1, pv));
            }
            r?;
        }
        self.combine_far_end_images(
            k,
            brep,
            &related_by_v1,
            &related_by_v2,
            &edge_pairs,
            &mut deleted_edges,
            &mut replaced_vertices,
        )?;
        for (t1, t2) in edge_pairs {
            let (Some(e1), Some(e2)) = (t1, t2) else {
                // WARN: Brep Topology not set.
                continue;
            };
            if deleted_edges.contains(&e1) || deleted_edges.contains(&e2) {
                continue;
            }
            // Not upstream (#16937): one operand may have two edges at one place, between
            // the same two vertices and along each other (where a body pinches to no
            // thickness: a hole tangent to the body's side meets that side along the
            // hole's seam and the edge between the side's two parts). An edge of the other
            // operand along them is defined against each, but it can stand for only one:
            // the first definition relates it, and the second makes no relation of its own,
            // as upstream, which drops `Relate`'s status here. Any other refusal is passed
            // on.
            if self.mate_stands_beside(k, &*brep, e1, e2)? {
                continue;
            }
            // Leave the pair unrelated only when the ends are not
            // vertex mates, lie farther apart than the intersection tolerance, and neither
            // edge already has a mate. A profile joint off by about 1e-9 mm meets the end
            // face as two points about 4e-5 mm apart; relating those edges makes
            // `make_faceuse` look up a vertex mate that is neither end. Ends within the
            // tolerance are one edge. An edge that already has a mate is still related,
            // so a refusal is passed on.
            if self.ends_apart_and_unmated(k, brep, e1, e2)? {
                continue;
            }
            self.relate(k, brep, t1, t2)?;
        }
        Ok(())
    }

    /// Not upstream (#3514): for each pair of edges defined as one, with one end of each
    /// related to the other's, whether the other ends are two images of one vertex on one
    /// operand, and if so makes them one. Where an edge of one operand lies along a face of
    /// the other and ends on that face's boundary edge, the edge's own end vertex and the
    /// crossing of that boundary edge with the first operand's face are imprinted as two
    /// vertices of the first operand (a revolved shank's rim circle runs through a filleted
    /// head's vertex, and the crossing came out 3e-4 mm along the circle from it), while the
    /// second operand has one vertex for both. One end `b` is then left without a mate while
    /// the other `d` is related to another vertex `w` beside `b`, and `make_faceuse` finds
    /// that the edge's mate does not end at the vertex `d` is related to. The pair `b`, `d`
    /// is handed to [`TopologyIntersector::combine_images_of_one_vertex`] as a further
    /// definition of the proto vertex that related `d` (or `b`), so the same tests decide:
    /// each relation must hold on its own, and an edge between the two images is squeezed
    /// only within the gap. Otherwise nothing changes and the edge pair is left as before.
    ///
    /// # Errors
    ///
    /// Those of [`TopologyIntersector::combine_images_of_one_vertex`] and of the edge-end
    /// walks.
    fn combine_far_end_images(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        related_by_v1: &std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>>,
        related_by_v2: &std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>>,
        edge_pairs: &[(Option<O>, Option<O>)],
        deleted_edges: &mut std::collections::BTreeSet<O>,
        replaced_vertices: &mut std::collections::BTreeMap<O, O>,
    ) -> Result<()> {
        for &(t1, t2) in edge_pairs {
            let (Some(e1), Some(e2)) = (t1, t2) else {
                continue;
            };
            if e1.class_kind() != ClassObjectKind::Edge
                || e2.class_kind() != ClassObjectKind::Edge
                || deleted_edges.contains(&e1)
                || deleted_edges.contains(&e2)
            {
                continue;
            }
            let ends = |e: O| -> Result<Option<(O, O)>> {
                let Some(a) = brep.edge_start_vertex(e)? else {
                    return Ok(None);
                };
                let Some(b) = brep.edge_other_vertex(e, Some(a))? else {
                    return Ok(None);
                };
                Ok((a != b).then_some((a, b)))
            };
            let (Some((a, b)), Some((c, d))) = (ends(e1)?, ends(e2)?) else {
                continue;
            };
            // the far ends `b` (this B-rep) and `d` (the other) of the related near ends
            let far = if self.other_mate(Some(a)) == Some(c) {
                (b, d)
            } else if self.other_mate(Some(a)) == Some(d) {
                (b, c)
            } else if self.other_mate(Some(b)) == Some(c) {
                (a, d)
            } else if self.other_mate(Some(b)) == Some(d) {
                (a, c)
            } else {
                continue;
            };
            let (b, d) = far;
            let mate_b = self.other_mate(Some(b));
            let mate_d = self.brep_mate(Some(d));
            if mate_b == Some(d) {
                continue;
            }
            let pv_of = |x: O, y: O| {
                let entries = related_by_v1.get(&x)?;
                entries.iter().find(|&&(o, _)| o == y).map(|&(_, pv)| pv)
            };
            // the proto vertex that related the one far end with a mate
            let pv = match (mate_b, mate_d) {
                (None, Some(w)) if w != b => pv_of(w, d),
                (Some(z), None) if z != d => pv_of(b, z),
                _ => None,
            };
            let Some(pv) = pv else {
                continue;
            };
            self.combine_images_of_one_vertex(
                k,
                brep,
                pv,
                b,
                d,
                related_by_v1,
                related_by_v2,
                false,
                edge_pairs,
                deleted_edges,
                replaced_vertices,
            )?;
        }
        Ok(())
    }

    /// Whether `e1` and `e2` must stay unrelated.
    ///
    /// True only when all three hold: the ends are not exact vertex mates (in either
    /// order), no pairing of the ends lies within [`xsect_tol_3d_from_zones`] of the two
    /// vertices (the same test as the coincident-edge endpoints), and neither edge
    /// already has a mate. Vertex mates are recorded before edge mates in
    /// [`TopologyIntersector::set_relationships`].
    ///
    /// # Errors
    ///
    /// Those of the edge-end walks and of the vertex points and tolerances.
    fn ends_apart_and_unmated(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrep<O>,
        e1: O,
        e2: O,
    ) -> Result<bool> {
        if self.other_mate(Some(e1)).is_some() || self.brep_mate(Some(e2)).is_some() {
            return Ok(false);
        }
        let Some(a) = brep.edge_start_vertex(e1)? else {
            return Ok(false);
        };
        let Some(b) = brep.edge_other_vertex(e1, Some(a))? else {
            return Ok(false);
        };
        let Some(c) = brep.edge_start_vertex(e2)? else {
            return Ok(false);
        };
        let Some(d) = brep.edge_other_vertex(e2, Some(c))? else {
            return Ok(false);
        };
        let ma = self.other_mate(Some(a));
        let mb = self.other_mate(Some(b));
        if (ma == Some(c) && mb == Some(d)) || (ma == Some(d) && mb == Some(c)) {
            return Ok(false);
        }
        let measured = |v, w| -> Result<(f64, f64)> {
            let tolerance = xsect_tol_3d_from_zones(k, tol_of(brep, v)?, tol_of(brep, w)?);
            let distance = brep.vertex_point(v)?.distance(brep.vertex_point(w)?);
            Ok((distance, tolerance))
        };
        let (ac, bd, ad, bc) = (
            measured(a, c)?,
            measured(b, d)?,
            measured(a, d)?,
            measured(b, c)?,
        );
        // A non-finite distance or tolerance is not a reason to drop the relation.
        let finite = |p: (f64, f64)| p.0.is_finite() && p.1.is_finite();
        if !finite(ac) || !finite(bd) || !finite(ad) || !finite(bc) {
            return Ok(false);
        }
        let within = |p: (f64, f64)| p.0 <= p.1;
        Ok(!((within(ac) && within(bd)) || (within(ad) && within(bc))))
    }

    /// Not upstream (#16937): whether the edge `e1` of the B-rep and the edge `e2` of the
    /// other B-rep are each already related to an edge of their own operand that stands at
    /// the same place ([`TopologyIntersector::edges_coincide`]): `e2`'s mate beside `e1`, or
    /// `e1`'s mate beside `e2`. Vertices and other kinds never are.
    ///
    /// # Errors
    ///
    /// Those of [`TopologyIntersector::edges_coincide`].
    fn mate_stands_beside(
        &self,
        k: &Kernel,
        brep: &impl IntersectorBrep<O>,
        e1: O,
        e2: O,
    ) -> Result<bool> {
        if e1.class_kind() != ClassObjectKind::Edge || e2.class_kind() != ClassObjectKind::Edge {
            return Ok(false);
        }
        if let Some(mate) = self.brep_mate(Some(e2)).filter(|&m| m != e1) {
            return Self::edges_coincide(k, brep, mate, e1);
        }
        if let Some(mate) = self.other_mate(Some(e1)).filter(|&m| m != e2) {
            return Self::edges_coincide(k, brep, mate, e2);
        }
        Ok(false)
    }

    /// Not upstream (#16937): whether two distinct edges `a` and `b` of one operand stand
    /// at one place: `b` is open, runs between `a`'s two vertices, and lies along `a`
    /// within the sum of the two edges' tolerances, found as an edge a face already has
    /// along a curve (`SmTools::FindCoincidentEdge` over the edges of each of
    /// `a`'s faces, with `b`'s curve over its interval at `b`'s tolerance), and only where
    /// `coincidence_bound` proves the two edges within the sum of their tolerances over
    /// their whole lengths (no bound for the pair: not at one place).
    ///
    /// # Errors
    ///
    /// Those of the topology walks and of the search; [`SolidError::InvalidInput`] for an
    /// unknown handle.
    fn edges_coincide(k: &Kernel, brep: &impl IntersectorBrep<O>, a: O, b: O) -> Result<bool> {
        if a == b || a.class_kind() != ClassObjectKind::Edge {
            return Ok(false);
        }
        let Some(start) = brep.edge_start_vertex(b)? else {
            return Ok(false);
        };
        let Some(end) = brep.edge_other_vertex(b, Some(start))? else {
            return Ok(false);
        };
        if start == end {
            return Ok(false);
        }
        let curve = brep
            .edge_curve(b)
            .ok_or(invalid(OP_SET_RELS, "edge handle is unknown"))?;
        let curve = curve_of(brep, curve)?;
        let interval = brep
            .edge_interval(b)
            .ok_or(invalid(OP_SET_RELS, "edge handle is unknown"))?;
        let curve_a = brep
            .edge_curve(a)
            .ok_or(invalid(OP_SET_RELS, "edge handle is unknown"))?;
        let curve_a = curve_of(brep, curve_a)?;
        let interval_a = brep
            .edge_interval(a)
            .ok_or(invalid(OP_SET_RELS, "edge handle is unknown"))?;
        let (tol_a, tol_b) = (tol_of(brep, a)?, tol_of(brep, b)?);
        // The search finds a candidate; the proof is the derived bound over the whole of both
        // edges (not the search's samples), and a pair with no bound is not accepted.
        // written so that a NaN bound or tolerance refuses
        let proved =
            crate::boolean::api_brep::coincidence_bound(curve_a, &interval_a, curve, &interval)
                .is_some_and(|d| d <= tol_a + tol_b);
        if !proved {
            return Ok(false);
        }
        for face in brep.edge_faces(a)? {
            let found = brep.face_coincident_edge(k, face, start, end, curve, interval, tol_b)?;
            if let Some((edge, _)) = found {
                if edge == a {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Not upstream (#17118): whether the vertex pair `v1`, `v2` of a definition at the
    /// proto vertex `pv` was made one with a pair already `related` at `pv`, and if so
    /// makes it one. A proto vertex stands for one point. When one of its definitions
    /// related `v1` to a vertex `w2` and another now gives `v1` the vertex `v2` of the
    /// same B-rep as `w2`, both are images of the one vertex `v1`: `v2` is combined into
    /// `w2` (`CombineCoincidentVertices`), and the same the other way round. Relating
    /// `v1` twice would break the one-to-one mate maps, and upstream's dropped status
    /// left `v2` without a mate, so the faces at it were classified across the gap.
    ///
    /// This happens where a face of one operand runs within the tolerance of two faces of
    /// the other that are not adjacent there, such as the two faces of a wedge near its
    /// knife edge, so that the operand is thinner than the tolerance there: a vertex
    /// lying on that stretch is on both faces, and each face pair through it imprints its
    /// own vertex. The pair is combined only when each of the two relations would hold on
    /// its own (each vertex within the larger tolerance of it and `v1`, the distance a
    /// relation accepts once `Relate` gives both the larger tolerance). An edge the two
    /// vertices share is squeezed away with any relation it has, and only when `pv` took in
    /// two points across a face's seam (`on_seam`, the seam-straddle notes) and the whole of
    /// the edge lies within the largest of the three tolerances of `v1`'s point: near a
    /// tangent touch, an edge's crossing and a seam's definition of one proto vertex imprint
    /// two vertices that far apart on that edge. Elsewhere (#3514) the edge is squeezed only
    /// when it lies within the gap the proto vertex already took in (the code below says
    /// how). Otherwise nothing changes and `Relate` refuses the pair as before.
    ///
    /// # Errors
    ///
    /// Those of the topology reads, of `CombineCoincidentVertices` and of `Relate`;
    /// [`SolidError::InvalidInput`] without both B-reps.
    #[allow(clippy::too_many_arguments)]
    fn combine_images_of_one_vertex(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        pv: ProtoVertexId,
        v1: O,
        v2: O,
        related_by_v1: &std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>>,
        related_by_v2: &std::collections::BTreeMap<O, Vec<(O, ProtoVertexId)>>,
        on_seam: bool,
        edge_pairs: &[(Option<O>, Option<O>)],
        deleted_edges: &mut std::collections::BTreeSet<O>,
        replaced_vertices: &mut std::collections::BTreeMap<O, O>,
    ) -> Result<bool> {
        let earlier_mate_of_v1 = related_by_v1.get(&v1).and_then(|entries| {
            entries
                .iter()
                .find(|&&(b, p)| p == pv && b != v2)
                .or_else(|| entries.iter().find(|&&(b, _)| b != v2))
                .copied()
        });
        let earlier_mate_of_v2 = related_by_v2.get(&v2).and_then(|entries| {
            entries
                .iter()
                .find(|&&(a, p)| p == pv && a != v1)
                .or_else(|| entries.iter().find(|&&(a, _)| a != v1))
                .copied()
        });
        // (survivor, vertex to delete, their B-rep, the vertex both are images of, its B-rep,
        //  proto vertex of the earlier mate)
        let (survivor, deleted, body, shared, shared_body, earlier_pv) =
            match (earlier_mate_of_v2, earlier_mate_of_v1) {
                (None, Some((w2, epv))) if self.brep_mate(Some(v2)).is_none() => {
                    let this = self.brep.ok_or(invalid(OP_SET_RELS, "no B-rep"))?;
                    let other = self.other.ok_or(invalid(OP_SET_RELS, "no other B-rep"))?;
                    (w2, v2, other, v1, this, epv)
                }
                (Some((w1, epv)), None) if self.other_mate(Some(v1)).is_none() => {
                    let this = self.brep.ok_or(invalid(OP_SET_RELS, "no B-rep"))?;
                    let other = self.other.ok_or(invalid(OP_SET_RELS, "no other B-rep"))?;
                    (w1, v1, this, v2, other, epv)
                }
                _ => return Ok(false),
            };
        let cross_pv = earlier_pv != pv;

        // Each relation must hold on its own (within existing vertex tolerances, or — for
        // definitions of the same proto vertex — within its absorbed ball). When two distinct
        // proto vertices collapsed onto the same final vertex `shared` on one operand, do not
        // enlarge beyond existing vertex tolerances.
        let at = brep.vertex_point(shared)?;
        let shared_tol = tol_of(brep, shared)?;
        let absorbed_reach = if cross_pv {
            0.0
        } else {
            self.proto_topo_mgr
                .as_ref()
                .and_then(|mgr| mgr.proto_vertex(pv))
                .map_or(0.0, |v| v.absorbed_reach(at))
        };
        let absorbed_bound = if absorbed_reach > 0.0 {
            absorbed_reach * (1.0 + gamma(8))
        } else {
            0.0
        };
        if !absorbed_bound.is_finite() {
            return Ok(false);
        }
        let mut grew_for_absorbed = false;
        // the farther of the two images from `shared`: the gap the proto vertex already took
        // in as one point
        let mut gap = 0.0_f64;
        for v in [survivor, deleted] {
            let apart = at.distance(brep.vertex_point(v)?);
            gap = max2(gap, apart);
            let local_tol = max2(shared_tol, tol_of(brep, v)?);
            let tol = max2(local_tol, absorbed_bound);
            // (a NaN distance is no evidence of one point)
            if apart.partial_cmp(&tol) == Some(core::cmp::Ordering::Greater) || apart.is_nan() {
                return Ok(false);
            }
            if apart > local_tol {
                grew_for_absorbed = true;
            }
        }
        if grew_for_absorbed || cross_pv {
            if let Some(mgr) = self.proto_topo_mgr.as_ref() {
                let Some(target) = coincident_target_of(&*brep, survivor, deleted)? else {
                    return Ok(false);
                };
                let final_tol = max2(shared_tol, target.tolerance);
                if !(final_tol.is_finite()
                    && target.point.x.is_finite()
                    && target.point.y.is_finite()
                    && target.point.z.is_finite())
                {
                    return Ok(false);
                }
                let survivor_before = brep.vertex_point(survivor)?;
                let survivor_tol = tol_of(brep, survivor)?;
                let mut skip = mgr
                    .proto_vertex(pv)
                    .map_or(&[][..], |v| v.vertex_definitions())
                    .to_vec();
                if cross_pv {
                    if let Some(ep) = mgr.proto_vertex(earlier_pv) {
                        skip.extend_from_slice(ep.vertex_definitions());
                    }
                }
                if mgr.growth_reaches_another(k, at, shared_tol, at, final_tol, Some(pv), &skip)?
                    || mgr.growth_reaches_another(
                        k,
                        survivor_before,
                        survivor_tol,
                        target.point,
                        final_tol,
                        Some(pv),
                        &skip,
                    )?
                {
                    return Ok(false);
                }
            }
        }

        // A common edge is squeezed away, with any relation it has, only when the whole of the
        // edge (and any paired closed-loop edge on `shared`) lies within reach of `shared` (a
        // bounding box of its curve over its interval). When the proto vertex straddles a seam,
        // has a bounded absorbed ball, or two proto vertices already collapsed onto `shared` on
        // the other operand, the reach is the largest of the tolerances (and the absorbed
        // ball). Otherwise (#3514) it is only the gap the proto vertex already took in as one
        // point: the farther image's distance from `shared`, times √3 (rounded up) for the corner of a box
        // around a curve within that distance (and its rounding). There one operand's edge
        // ends within its vertex tolerance short of the other's boundary edge (a revolved
        // shank's rim 6.5e-5 mm inside a filleted head's edge), and the crossing and the end
        // imprint two vertices with that sliver of an edge between them. A longer edge
        // between the two, or any common edge elsewhere, keeps them two vertices.
        let common = brep.vertex_common_edges(survivor, deleted)?;
        let only_the_gap = !common.is_empty() && !on_seam && absorbed_bound <= 0.0 && !cross_pv;
        let gap_reach = gap * 1.733 * (1.0 + gamma(8));
        // (a NaN or zero gap is no evidence of a sliver)
        if only_the_gap && !(gap_reach.is_finite() && gap_reach > 0.0) {
            return Ok(false);
        }
        let reach = max2(
            max3(shared_tol, tol_of(brep, survivor)?, tol_of(brep, deleted)?),
            absorbed_bound,
        );
        let reach = if only_the_gap {
            min2(reach, gap_reach)
        } else {
            reach
        };
        let is_other_body = body == self.other.ok_or(invalid(OP_SET_RELS, "no other B-rep"))?;
        let mut shared_closed_loops: Vec<(O, O)> = Vec::new();
        for &e in &common {
            if !edge_within(k, &*brep, e, at, reach) {
                return Ok(false);
            }
            let mut add_partner = |partner: O| -> Result<bool> {
                if brep.edge_start_vertex(partner)? == Some(shared)
                    && brep.edge_other_vertex(partner, Some(shared))? == Some(shared)
                {
                    if !edge_within(k, &*brep, partner, at, reach) {
                        return Ok(false);
                    }
                    if !shared_closed_loops.iter().any(|&(_, p)| p == partner) {
                        shared_closed_loops.push((e, partner));
                    }
                }
                Ok(true)
            };
            let existing_mate = if is_other_body {
                self.brep_mate(Some(e))
            } else {
                self.other_mate(Some(e))
            };
            if let Some(m) = existing_mate {
                if !deleted_edges.contains(&m) && !add_partner(m)? {
                    return Ok(false);
                }
            }
            for &(pe1, pe2) in edge_pairs {
                let partner = if is_other_body {
                    pe2.filter(|&x| x == e).and(pe1)
                } else {
                    pe1.filter(|&x| x == e).and(pe2)
                };
                if let Some(m) = partner {
                    if !deleted_edges.contains(&m) && !add_partner(m)? {
                        return Ok(false);
                    }
                }
            }
        }
        let deleted_edge = brep.brep_combine_coincident_vertices(k, body, survivor, deleted)?;
        replaced_vertices.entry(deleted).or_insert(survivor);
        if let Some(e) = deleted_edge {
            deleted_edges.insert(e);
            // (the squeezed edge has no other face of its own to keep: drop its mate)
            if let Some(m) = self.other_mate(Some(e)) {
                self.remove_relationship(Some(e), Some(m))?;
            }
            if let Some(m) = self.brep_mate(Some(e)) {
                self.remove_relationship(Some(m), Some(e))?;
            }
            for &(src_e, partner) in &shared_closed_loops {
                if src_e != e {
                    continue;
                }
                if let Some(m) = self.other_mate(Some(partner)) {
                    self.remove_relationship(Some(partner), Some(m))?;
                }
                if let Some(m) = self.brep_mate(Some(partner)) {
                    self.remove_relationship(Some(m), Some(partner))?;
                }
                brep.brep_delete_edge(k, shared_body, partner)?;
                deleted_edges.insert(partner);
            }
        }

        // the survivor's relation again: both vertices get the larger tolerance
        if is_other_body {
            self.relate(k, brep, Some(shared), Some(survivor))?;
        } else {
            self.relate(k, brep, Some(survivor), Some(shared))?;
        }
        Ok(true)
    }

    // ---- the classification-pair fix-ups ------------------------------------------------

    /// `FixupClassMates(rCurveClassBrep, rCurveClassOther)`: for every interval of a
    /// pair of homogenised classifications of the same curve: a short open interval
    /// that splits a mated vertex pair is removed (`FixupSplitVertexPair`, and the
    /// loop starts over), then the end and mid point classifications are checked
    /// against the mates (`FixupEndPointClassMates`, `FixupMidPointClassMates`).
    /// Nothing is done when the classifications are of different curves.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for classifications of different sizes (not homogenised); those of
    /// `FixupSplitVertexPair` and `IsClosed`; [`SolidError::InvalidInput`] for a
    /// classification without curve.
    pub fn fixup_class_mates(
        &self,
        k: &Kernel,
        geometry: &impl IntersectorBrep<O>,
        cc_brep: &mut CurveClassification<O>,
        cc_other: &mut CurveClassification<O>,
    ) -> Result<()> {
        let curve_h = cc_brep.curve();
        let curve = curve_of(geometry, curve_h)?;
        let curve_dim = curve.dim();

        // no work - classifications are not for the same curve
        if curve_h != cc_other.curve() {
            return Ok(());
        }

        // error condition - curveClassifications not homogenized
        if cc_brep.size() != cc_other.size() {
            return Err(SolidError::boolean_defect(
                OP_CLASS_MATES,
                BooleanStage::MergeClassifications,
                "the two classifications of one curve differ in length, though every caller \
                 homogenizes them first",
            ));
        }

        // for every interval (the index restarts at 0 after a change)
        let mut ii = 0usize;
        while ii < cc_brep.size() {
            let ivl_b = *cc_brep.at(ii)?;
            let ivl_o = *cc_other.at(ii)?;

            // check for short intervals that split matched vertices; skip closed
            // intervals - both ends will often map to mated vertex pairs
            if !curve.is_closed(k, &ivl_b.interval, 0.0)?
                && ((ivl_b.start.point_class() == PointClassType::Vertex
                    && ivl_o.end.point_class() == PointClassType::Vertex
                    && self.is_mated_pair(ivl_b.start.object(), ivl_o.end.object()))
                    || (ivl_b.end.point_class() == PointClassType::Vertex
                        && ivl_o.start.point_class() == PointClassType::Vertex
                        && self.is_mated_pair(ivl_b.end.object(), ivl_o.start.object())))
            {
                let changed = self.fixup_split_vertex_pair(k, geometry, ii, cc_brep, cc_other)?;
                if changed {
                    // Start the iteration over
                    ii = 0;
                    continue;
                }
            }

            let ci_b = cc_brep.at_mut(ii)?;
            let ci_o = cc_other.at_mut(ii)?;

            // check all start points that classify to something
            if ci_b.start.point_class() != PointClassType::Unknown
                && ci_o.start.point_class() != PointClassType::Unknown
            {
                self.fixup_end_point_class_mates(
                    curve_dim,
                    &mut ci_b.start,
                    &mut ci_o.start,
                    curve_h,
                );
            }

            // check all mid points that classify to something
            if ci_b.mid.point_class() != PointClassType::Unknown
                && ci_o.mid.point_class() != PointClassType::Unknown
            {
                self.fixup_mid_point_class_mates(curve_dim, &mut ci_b.mid, &mut ci_o.mid, curve_h);
            }

            // check last end points that classify to something
            let last = cc_brep.size() - 1;
            let ci_b = cc_brep.at_mut(ii)?;
            let ci_o = cc_other.at_mut(ii)?;
            if ii == last
                && ci_b.end.point_class() != PointClassType::Unknown
                && ci_o.end.point_class() != PointClassType::Unknown
            {
                self.fixup_end_point_class_mates(curve_dim, &mut ci_b.end, &mut ci_o.end, curve_h);
            }
            ii += 1;
        }

        Ok(())
    }

    /// `FixupSplitVertexPair(lIntervalIndex, rCurveClassBrep, rCurveClassOther, ..)`:
    /// when the open interval `index` of the two classifications starts at a vertex of
    /// one that is mated to the vertex it ends at in the other, both mated vertices are
    /// dropped onto the curve, the pair's classifications get a common parameter (the
    /// B-rep one when it is five times closer, else the mean) and replace the
    /// neighbours' ends, and the interval is removed from both. Returns whether the
    /// classifications changed.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when neither vertex drops onto the curve; those of `IsClosed`;
    /// [`SolidError::InvalidInput`] for an index past the classifications, a
    /// classification without curve or a vertex object that is not a vertex.
    pub fn fixup_split_vertex_pair(
        &self,
        k: &Kernel,
        geometry: &impl IntersectorBrep<O>,
        index: usize,
        cc_brep: &mut CurveClassification<O>,
        cc_other: &mut CurveClassification<O>,
    ) -> Result<bool> {
        // check state - homogenized classifications (SM_ASSERT only reports)
        let size = cc_brep.size();
        let ivl_b = *cc_brep.at(index)?;
        let ivl_o = *cc_other.at(index)?;
        // (the two source zone tolerances only size classifications that are then
        // overwritten by copies)
        let curve = curve_of(geometry, cc_brep.curve())?;
        let ivl = cc_brep.interval().union(&cc_other.interval());

        // no work - don't fix closed intervals
        if curve.is_closed(k, &ivl_b.interval, 0.0)? {
            return Ok(false);
        }

        // find the pointClassifications with matched vertices
        let (mut pc_b, mut pc_o) = if ivl_b.start.point_class() == PointClassType::Vertex
            && ivl_o.end.point_class() == PointClassType::Vertex
            && self.is_mated_pair(ivl_b.start.object(), ivl_o.end.object())
        {
            // save the startPoint of This and the EndPoint of other
            (ivl_b.start, ivl_o.end)
        } else if ivl_b.end.point_class() == PointClassType::Vertex
            && ivl_o.start.point_class() == PointClassType::Vertex
            && self.is_mated_pair(ivl_b.end.object(), ivl_o.start.object())
        {
            // save the EndPoint of This and the StartPoint of other
            (ivl_b.end, ivl_o.start)
        } else {
            // nothing to clean up
            return Ok(false);
        };

        // drop the mated vertices to the curve to find their best projection points
        let drop = |pc: &PointClassification<O>| -> Result<(bool, f64, f64)> {
            let v = pc.vertex_object().ok_or(invalid(
                OP_SPLIT_PAIR,
                "vertex classification without object",
            ))?;
            if v.class_kind() != ClassObjectKind::Vertex {
                return Err(invalid(
                    OP_SPLIT_PAIR,
                    "vertex classification of a non-vertex",
                ));
            }
            let point = geometry.vertex_point(v)?;
            let guess = pc.t_param();
            let d = curve.drop_point(
                k,
                &ivl,
                point,
                None,
                10.0 * pc.deviation(),
                Some(guess),
                SolverOperation::Minimize,
            )?;
            Ok((d.success, d.parameter, d.distance))
        };
        let (success_b, drop_param_b, dist_to_curve_b) = drop(&pc_b)?;
        let (success_o, drop_param_o, dist_to_curve_o) = drop(&pc_o)?;

        if !success_b && !success_o {
            return Err(SolidError::boolean(
                OP_SPLIT_PAIR,
                BooleanFailure::VertexPairNotDropped {
                    brep_gap: dist_to_curve_b,
                    other_gap: dist_to_curve_o,
                },
            ));
        }

        // pick a common curve parameter for the saved PointClasses: favor the ThisBrep
        // parameter value when its deviation is small
        let param = if success_b && success_o && dist_to_curve_b < dist_to_curve_o / 5.0 {
            drop_param_b
        } else if success_b && success_o {
            (drop_param_b + drop_param_o) / 2.0
        } else if success_b {
            drop_param_b
        } else {
            drop_param_o
        };

        // update saved point data
        pc_b.set_t_param(param, false);
        let dev_b = if success_b {
            dist_to_curve_b
        } else {
            pc_b.deviation()
        };
        pc_b.set_deviation(dev_b);
        pc_o.set_t_param(param, false);
        let dev_o = if success_o {
            dist_to_curve_o
        } else {
            pc_o.deviation()
        };
        pc_o.set_deviation(dev_o);

        // propagate the persistent PtClassification data to the neighbor boundaries
        if index >= 1 {
            cc_brep.at_mut(index - 1)?.end = pc_b;
            cc_other.at_mut(index - 1)?.end = pc_o;
        }
        if size > 1 && index + 2 <= size {
            cc_brep.at_mut(index + 1)?.start = pc_b;
            // (upstream bounds both by the B-rep classification's size: past the end
            // of a shorter other one the write lands in SmTArray's spare slots, which
            // nothing reads after the RemoveAt below)
            if index + 1 < cc_other.size() {
                cc_other.at_mut(index + 1)?.start = pc_o;
            }
        }

        // remove the specified interval
        cc_brep.remove_at(index)?;
        cc_other.remove_at(index)?;

        Ok(true)
    }

    // ---- the internal-use methods -------------------------------------------------------

    /// `EdgeEdgeIntersect(rInputEdges1, rInputEdges2, ..)`: intersects each edge of
    /// `edges1` with each of `edges2` whose box is within tolerance and that shares no
    /// vertex with it (`sm_TestAndSplitTwoEdges` at the largest of the approximation
    /// tolerance and the two edge tolerances); both edges of a split are appended to
    /// the working lists (the split edge and the new ones) and processed too, and the
    /// tolerances of the edges and new vertices are updated. `making_manifold_solid`
    /// is `NotUsed`.
    ///
    /// # Errors
    ///
    /// Unless `ignore_problems`, a failing split (`SER`); `SM_ERR` past
    /// [`MAX_EDGE_LIST`] edges; those of the splits (`SmBrep::MakeVertexSplitEdge`
    /// through [`IntersectorBrep`], `GlueVertices` of `topology::brep::p5`);
    /// [`SolidError::InvalidInput`] for null handles upstream dereferences.
    #[allow(clippy::too_many_lines)]
    pub fn edge_edge_intersect(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrep<O>,
        input_edges1: &[Option<O>],
        input_edges2: &[Option<O>],
        making_manifold_solid: bool,
        ignore_problems: bool,
    ) -> Result<EdgeEdgeIntersect<O>> {
        let _ = making_manifold_solid;
        // Init outputs.
        let mut out = EdgeEdgeIntersect {
            split_edges1: Vec::new(),
            new_edges1: Vec::new(),
            split_edges2: Vec::new(),
            new_edges2: Vec::new(),
            new_verts: Vec::new(),
            max_edge_gap: 0.0,
            min_unstitched_edge_gap: BIG_DOUBLE,
        };

        if input_edges1.is_empty() || input_edges2.is_empty() {
            return Ok(out);
        }

        // Work with copies of the input lists: split pieces are appended to them.
        let mut edges1: Vec<Option<O>> = input_edges1.to_vec();
        let mut edges2: Vec<Option<O>> = input_edges2.to_vec();

        let mut ii = 0usize;
        while ii < edges1.len() {
            k.check_cancelled("boolean::topology_intersector::p2::edge_edge_intersect")?;
            let Some(e1) = edges1.get(ii).copied().flatten() else {
                ii += 1;
                continue;
            };
            // (status unchecked upstream, which keeps an initial box on failure; passed on
            // here, WR-658)
            let e1_box = brep.edge_bounding_box(k, e1)?;

            let mut jj = 0usize;
            while jj < edges2.len() {
                let Some(e2) = edges2.get(jj).copied().flatten() else {
                    jj += 1;
                    continue;
                };
                jj += 1;
                let e2_box: Extent3d = brep.edge_bounding_box(k, e2)?;

                let this_tol = max3(
                    self.this_approx_tol_3d,
                    tol_of(brep, e1)?,
                    tol_of(brep, e2)?,
                );
                if e1_box.are_disjoint(&e2_box, this_tol) {
                    continue;
                }

                // We can also skip edges that share a vertex.
                let v11 = brep.edge_vertex(e1)?;
                let v12 = brep.edge_other_vertex(e1, v11)?;
                let v21 = brep.edge_vertex(e2)?;
                if v21 == v11 || v21 == v12 {
                    continue;
                }
                let v22 = brep.edge_other_vertex(e2, v21)?;
                if v22 == v11 || v22 == v12 {
                    continue;
                }

                // Do the intersection.
                let split = match super::p1::test_and_split_two_edges(k, brep, e1, e2, this_tol) {
                    Ok(s) => s,
                    Err(
                        e @ (SolidError::Unported { .. }
                        | SolidError::Cancelled { .. }
                        | SolidError::OutOfFuel { .. }
                        | SolidError::InvalidInput { .. }
                        | SolidError::PortInvariant { .. }),
                    ) => return Err(e),
                    Err(e) => {
                        if ignore_problems {
                            continue;
                        }
                        return Err(e);
                    }
                };
                let num_new_v = split.new_verts.len();
                if num_new_v < 1 {
                    continue;
                }
                let dist_to_edge = split.dist_to_edge;

                // We did a split.
                out.min_unstitched_edge_gap =
                    min2(out.min_unstitched_edge_gap, split.min_unstitched);
                out.max_edge_gap = max2(out.max_edge_gap, dist_to_edge);

                // Add the vertices, split edge and the new edge to the output lists.
                out.new_verts.extend_from_slice(&split.new_verts);
                out.new_edges1.extend_from_slice(&split.new_edges1);
                out.new_edges2.extend_from_slice(&split.new_edges2);
                add_unique(&mut out.split_edges1, e1);
                add_unique(&mut out.split_edges2, e2);

                // We also have to add new edges to the lists we're working on.
                edges1.push(Some(e1));
                edges1.extend(split.new_edges1.iter().copied());
                edges2.push(Some(e2));
                edges2.extend(split.new_edges2.iter().copied());
                if edges1.len() > MAX_EDGE_LIST || edges2.len() > MAX_EDGE_LIST {
                    return Err(SolidError::boolean(
                        OP_EDGE_EDGE,
                        BooleanFailure::EdgeListLimit {
                            limit: MAX_EDGE_LIST,
                        },
                    ));
                }

                // Update tolerances (statuses unchecked upstream; passed on here, WR-658).
                let tol_e1 = tol_of(brep, e1)?;
                let tol_e2 = tol_of(brep, e2)?;
                brep.update_object_tolerance(k, e1, dist_to_edge, 0.0, false, tol_e2)?;
                brep.update_object_tolerance(k, e2, dist_to_edge, 0.0, false, tol_e1)?;
                let check_gaps = dist_to_edge > self.this_approx_tol_3d / 4.0;
                // the surviving split vertex inherits the first edge's tolerance, so the
                // second curve's tolerance completes the two inputs' sum (validity §8)
                for &v in &split.new_verts {
                    brep.update_object_tolerance(k, v, dist_to_edge, 0.0, check_gaps, tol_e2)?;
                }
                // (UpdateObjectTolerance of a null topology returns SM_SUCCESS)
                for &e in split.new_edges1.iter().flatten() {
                    let t = tol_of(brep, e1)?;
                    brep.update_object_tolerance(k, e, dist_to_edge, t, false, tol_e2)?;
                }
                for &e in split.new_edges2.iter().flatten() {
                    let t = tol_of(brep, e2)?;
                    brep.update_object_tolerance(k, e, dist_to_edge, t, false, tol_e1)?;
                }
            }
            ii += 1;
        }

        Ok(out)
    }

    /// `EdgeFaceCoincidence(rGivenVerts, rExcludedEdges, ..)`: every edge between two
    /// of the given vertices (not excluded) that lies in a face containing both
    /// vertices but not the edge (coincident with the face's surface within the
    /// approximation tolerance, and two of its points classifying onto the face) is
    /// imprinted into the face (`MakeEdgeInFace` with a copy of its curve) and glued
    /// to the new edge.
    ///
    /// # Errors
    ///
    /// Unless `ignore_problems`, a failing glue (`SM_ERR`); those of the topology
    /// walks and `IsClosed`; [`SolidError::Unported`] for `Point3DClassify`
    /// (`query.face_p1`), `MakeEdgeInFace` (`topology.brep_p5`) and
    /// `CalculateUVDomainFromUVTrimCurves`' `CreateUVTrimCurves`
    /// (`topology.face_p3`); [`SolidError::InvalidInput`] for null handles upstream
    /// dereferences; those of [`IntersectorBrep::brep_glue_edges_general`].
    #[allow(clippy::too_many_lines, clippy::too_many_arguments)]
    pub fn edge_face_coincidence(
        &mut self,
        k: &mut Kernel,
        brep: &mut impl IntersectorBrepP2<O>,
        given_verts: &[Option<O>],
        excluded_edges: &[Option<O>],
        ignore_problems: bool,
        do_region_nesting: bool,
    ) -> Result<EdgeFaceCoincidence<O>> {
        // init outputs
        let mut out = EdgeFaceCoincidence {
            imprinted_edges: Vec::new(),
            processed_faces: Vec::new(),
            new_faces: Vec::new(),
            split_faces: Vec::new(),
            max_edge_gap: 0.0,
            this_min_unstitched: BIG_DOUBLE,
        };
        let approx_tol = self.this_approx_tol_3d;

        for &v in given_verts {
            let Some(v) = v else {
                continue;
            };
            let edges_of_vtx = brep.vertex_edges(v)?;
            for e in edges_of_vtx {
                // Can skip edges that have been glued.
                if contains(excluded_edges, &Some(e)) {
                    continue;
                }
                let other_v = brep.edge_other_vertex(e, Some(v))?;
                if !contains(given_verts, &other_v) {
                    continue;
                }
                let other_v =
                    other_v.ok_or(invalid(OP_EDGE_FACE_COIN, "edge without other vertex"))?;

                // Find all faces that contain both vertices.
                let faces1 = brep.vertex_faces(v)?;
                let faces2 = brep.vertex_faces(other_v)?;
                let common_faces = find_common_elements(&faces1, &faces2);
                let edge_faces = brep.edge_faces(e)?;

                for f in common_faces {
                    if contains(&edge_faces, &f) {
                        continue;
                    }

                    // Check for coincidence of pE and pF.
                    let curve_h = brep
                        .edge_curve(e)
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "edge handle is unknown"))?
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "edge without curve"))?;
                    let surf_h = brep
                        .face_surface(f)
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "face handle is unknown"))?
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "face without surface"))?;
                    let edge_dom = brep
                        .edge_interval(e)
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "edge handle is unknown"))?;
                    // (GetUVDomain's value is replaced below; only the handle is checked)
                    brep.face_uv_domain(f)
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "face handle is unknown"))?;
                    let edge_zone_tol = tol_of(brep, e)?;

                    // (status unchecked upstream, where the domain stays GetUVDomain's on
                    // failure; fork e7ebc8d passes it on: `SER`)
                    let face_dom = brep.face_uv_domain_from_uv_trim_curves(k, f)?;

                    // (the surface reaches its face's cache through the face,
                    // `smsurf_GetSurfaceCache`)
                    let surface = brep
                        .surface(surf_h)
                        .ok_or(invalid(
                            OP_EDGE_FACE_COIN,
                            "surface handle cannot be resolved",
                        ))?
                        .clone_for_evaluation()?;
                    let curve = curve_of(brep, Some(curve_h))?.clone_for_evaluation()?;
                    // (status unchecked upstream: not coincident on failure; passed on
                    // here, WR-658)
                    let sol = surface_solve_with_face_caches(k, brep, |context| {
                        surface.simple_coincidence_checker_with_context(
                            k,
                            &face_dom,
                            &curve,
                            &edge_dom,
                            approx_tol,
                            false,
                            [Some(curve_h), Some(surf_h)],
                            None,
                            context,
                        )
                    })?;
                    let Some(sol) = sol else {
                        continue;
                    };
                    if sol.start.solution_value > approx_tol {
                        continue;
                    }

                    // The curve may lie in the surface but not in the Face: test two
                    // points.
                    let mut pt_class = PointClassification::new(edge_zone_tol);
                    let crv_pt = eval_curve_point(k, brep, curve_h, edge_dom.evaluate(0.38))?;
                    // Allow any part of the Face: including Edges and Vertices
                    // (status unchecked upstream; passed on here, WR-658).
                    brep.face_point_3d_classify(
                        k,
                        f,
                        crv_pt,
                        edge_zone_tol,
                        false,
                        &mut pt_class,
                        None,
                    )?;
                    if !matches!(
                        pt_class.point_class(),
                        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
                    ) {
                        continue;
                    }
                    if pt_class.deviation() > approx_tol {
                        continue;
                    }

                    let crv_pt = eval_curve_point(k, brep, curve_h, edge_dom.evaluate(0.71))?;
                    brep.face_point_3d_classify(
                        k,
                        f,
                        crv_pt,
                        approx_tol,
                        false,
                        &mut pt_class,
                        None,
                    )?;
                    if !matches!(
                        pt_class.point_class(),
                        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
                    ) {
                        continue;
                    }
                    if pt_class.deviation() > approx_tol {
                        continue;
                    }

                    // Merge this edge into this face: make it go from pV to pOtherV.
                    let vtx_pt = brep.vertex_point(v)?;
                    let pt = eval_curve_point(k, brep, curve_h, edge_dom.min())?;
                    let dist1 = vtx_pt.distance(pt);
                    let pt = eval_curve_point(k, brep, curve_h, edge_dom.max())?;
                    let dist2 = vtx_pt.distance(pt);
                    let orient = if dist1 < dist2 {
                        OrientType::Same
                    } else {
                        OrientType::Opposite
                    };

                    let edge_tol = tol_of(brep, e)?;
                    let face_b = brep
                        .face_brep(f)?
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "face without B-rep"))?;

                    // We have to make a copy of the curve: what's passed in gets
                    // installed in the new edge.
                    let copy = curve_of(brep, Some(curve_h))?.clone();
                    let curve_copy = brep
                        .insert_curve(copy)
                        .ok_or(invalid(OP_EDGE_FACE_COIN, "curve store is full"))?;
                    // (status unchecked upstream: no new edge, loop or face on failure;
                    // fork e7ebc8d passes it on)
                    let (new_edge, _new_loop, new_face) = brep_make_edge_in_face(
                        k,
                        brep,
                        face_b,
                        Some(f),
                        Some(v),
                        Some(other_v),
                        curve_copy,
                        None,
                        edge_dom,
                        orient,
                        edge_tol,
                    )?;

                    add_unique(&mut out.processed_faces, f);
                    let dev = sol.start.solution_value;
                    if let Some(nf) = new_face {
                        out.new_faces.push(nf);
                        out.processed_faces.push(nf);
                        out.split_faces.push(f);
                        let t = tol_of(brep, f)?;
                        brep.update_object_tolerance(k, nf, dev, t, false, edge_tol)?;
                    }

                    // A new edge would be glued to the edge it was made from.
                    if let Some(ne) = new_edge {
                        let ne_tol = tol_of(brep, ne)?;
                        let face_tol = tol_of(brep, f)?;
                        brep.update_object_tolerance(k, ne, dev, edge_tol, false, face_tol)?;
                        brep.update_object_tolerance(k, f, dev, edge_tol, false, ne_tol)?;

                        // (the curve owner reset of upstream has no counterpart here)
                        // glue pE/pNewE edge pair - keep the original edge, pE
                        let rel_orient = OrientType::Same; // same curve.
                        let dist_to_curve = 0.0; // same curve.
                                                 // (pInsideFaceuses defaults to NULL)
                        match brep.brep_glue_edges_general(
                            k,
                            face_b,
                            Some(e),
                            rel_orient,
                            dist_to_curve,
                            do_region_nesting,
                            Some(ne),
                            None,
                        ) {
                            Ok(()) => out.imprinted_edges.push(e),
                            Err(
                                err @ (SolidError::Unported { .. }
                                | SolidError::Cancelled { .. }
                                | SolidError::OutOfFuel { .. }
                                | SolidError::InvalidInput { .. }
                                | SolidError::PortInvariant { .. }),
                            ) => return Err(err),
                            Err(cause) => {
                                if !ignore_problems {
                                    return Err(coincidence_unresolved(cause));
                                }
                            }
                        }
                    }
                }
            }
        }

        Ok(out)
    }
}

/// The failure of [`TopologyIntersector::edge_face_coincidence`] where the glue of a new
/// edge to the edge it was made from fails (status `SM_ERR`, upstream
/// `return SE(SM_ERR)`), keeping the glue's error as its cause (#13790).
fn coincidence_unresolved(cause: SolidError) -> SolidError {
    Failure::new(OP_EDGE_FACE_COIN, BooleanFailure::CoincidenceUnresolved)
        .caused_by(cause)
        .into_error()
}

/// Whether `~SmProtoTopologyManager` reads freed memory (UB-175): it deletes the listed
/// proto edges before the listed proto vertices, each `~SmProtoEdge` unlists itself
/// once from its start vertex and once from a different end vertex, and each
/// `~SmProtoVertex` then dereferences every edge it still lists. An edge whose ends
/// coincide is listed twice there (`AddProtoEdge`, DD1) and a combined vertex keeps
/// entries of edges that no longer end at it, so such an entry is a listed edge
/// already freed. Replays the unlisting on copies of the vertex lists.
///
/// Only the edge-phase unlisting is modelled: a proto vertex freed before the
/// manager's destructor would be a different use-after-free and is not flagged (no
/// such path exists in source for these operations).
fn teardown_reads_freed<O: ClassObject>(mgr: &ProtoTopologyManager<O>) -> bool {
    let mut lists: std::collections::BTreeMap<ProtoVertexId, Vec<Option<ProtoEdgeId>>> =
        std::collections::BTreeMap::new();
    for &pv in mgr.proto_vertices() {
        if let std::collections::btree_map::Entry::Vacant(slot) = lists.entry(pv) {
            if let Some(v) = mgr.proto_vertex(pv) {
                slot.insert(v.proto_edges().iter().copied().map(Some).collect());
            }
        }
    }
    let mut unlist = |pv: Option<ProtoVertexId>, pe: ProtoEdgeId| {
        if let Some(l) = pv.and_then(|pv| lists.get_mut(&pv)) {
            if let Some(slot) = l.iter_mut().find(|e| **e == Some(pe)) {
                *slot = None;
            }
        }
    };
    let mut freed: std::collections::BTreeSet<ProtoEdgeId> = std::collections::BTreeSet::new();
    for &pe in mgr.proto_edges() {
        // (a second listing is a second delete of the same edge, skipped as `destroy`)
        if freed.contains(&pe) {
            continue;
        }
        let Some(edge) = mgr.proto_edge(pe) else {
            continue;
        };
        freed.insert(pe);
        let (start, end) = (edge.start_proto_vertex(), edge.end_proto_vertex());
        unlist(start, pe);
        if end != start {
            unlist(end, pe);
        }
    }
    lists
        .values()
        .any(|l| l.iter().flatten().any(|e| freed.contains(e)))
}

/// Not upstream: splits each line edge of `edge_brep` at the drop of every vertex of
/// `vertex_brep` that lies within the intersection tolerance of the edge (the sum of the two
/// zone tolerances, the kernel's identity radius; at most it, to the drop's rounding, where a
/// face of the edge reaches the vertex) off the edge's ends, and returns the pairs
/// (the vertex, the vertex made on the edge). A point's distance to a line, and its drop,
/// are closed forms exact to rounding, so the decision "this vertex is on that edge" is made
/// once, before any intersection curve is classified, and every curve through the vertex
/// reads it from the topology instead of deciding it again at its own end (where one curve
/// saw the vertex on the edge and the next did not, and the intersection left a second edge
/// a tolerance from the first). Only a near miss is split: a vertex on the edge's line to
/// its rounding is its own drop, every curve through it meets the edge at the vertex itself
/// and upstream's vertex/edge classification already decides it once (splitting the
/// operands at every T-junction of piecewise boxes refused their booleans). A vertex within
/// that tolerance of an edge's end is that end's coincident vertex, which the vertex/vertex
/// steps handle; a vertex near two edges
/// takes the first in the B-rep's list. Edges whose boxes lie farther than the tolerance from
/// the vertex are never solved ([`SpatialIndex`]).
///
/// # Errors
///
/// Those of the topology walks, the zone tolerances, the curve evaluations and the split.
fn split_edges_at_vertices<O: ClassObject + SolutionObject + Ord>(
    k: &mut Kernel,
    brep: &mut impl IntersectorBrepP2<O>,
    vertex_brep: O,
    edge_brep: O,
) -> Result<Vec<(O, O)>> {
    // Collect vertex_brep's vertices first so edges far outside their overall box skip
    // SpatialIndex construction (preserving exact vertex error/cancel behavior if none).
    let mut verts: Vec<(O, Point3, f64)> = Vec::new();
    let mut verts_box: Option<Extent3d> = None;
    let mut verts_box_valid = true;
    let mut max_v_zone = 0.0_f64;
    let mut max_v_zone_valid = true;
    let mut max_v_coord = 0.0_f64;
    for v in brep.brep_vertices(vertex_brep)? {
        let point = brep.vertex_point(v)?;
        let v_zone = object_zone_tol_3d(k, &*brep, Some(v))?;
        if point.x.is_finite() && point.y.is_finite() && point.z.is_finite() {
            verts_box = Some(match verts_box {
                Some(mut b) => {
                    b.add_point(point);
                    b
                }
                None => Extent3d::from_point(point),
            });
            max_v_coord = max_v_coord.max(point.max_dimension());
        } else {
            verts_box_valid = false;
        }
        if v_zone.is_finite() && v_zone >= 0.0 {
            max_v_zone = max_v_zone.max(v_zone);
        } else {
            max_v_zone_valid = false;
        }
        verts.push((v, point, v_zone));
    }

    // the other operand's line edges (each with the pieces splits have made of it so far)
    // and their zone tolerances
    let mut pieces: Vec<(Vec<O>, f64)> = Vec::new();
    let mut boxes = Vec::new();
    let mut widest = 0.0_f64;
    let mut all_edge_zones_finite = true;
    let mut any_line_edge = false;
    for e in brep.brep_edges(edge_brep)? {
        let Some((curve, ivl)) = line_edge(&*brep, e) else {
            continue;
        };
        any_line_edge = true;
        let ends = (
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        );
        let zone = object_zone_tol_3d(k, &*brep, Some(e))?;
        let edge_box = Extent3d::from_points(ends.0, ends.1);
        let finite_edge = ends.0.x.is_finite()
            && ends.0.y.is_finite()
            && ends.0.z.is_finite()
            && ends.1.x.is_finite()
            && ends.1.y.is_finite()
            && ends.1.z.is_finite()
            && zone.is_finite()
            && zone >= 0.0;
        if finite_edge {
            widest = widest.max(zone);
            if let Some(vbox) = verts_box.filter(|_| verts_box_valid && max_v_zone_valid) {
                let reach = xsect_tol_3d_from_zones(k, max_v_zone, zone);
                let pad = reach
                    + gamma(32)
                        * (1.0 + max_v_coord + ends.0.max_dimension() + ends.1.max_dimension());
                if pad.is_finite() && pad >= 0.0 && edge_box.are_disjoint(&vbox, pad) {
                    continue;
                }
            }
        } else {
            all_edge_zones_finite = false;
        }
        boxes.push(Some(edge_box));
        pieces.push((vec![e], zone));
    }
    if pieces.is_empty() || verts.is_empty() {
        if any_line_edge && !verts.is_empty() {
            k.check_cancelled(OP_INSERT_RELATE)?;
        }
        return Ok(Vec::new());
    }
    let search = SpatialIndex::new(boxes);
    let mut pairs = Vec::new();
    for (v, point, v_zone) in verts {
        k.check_cancelled(OP_INSERT_RELATE)?;
        let reach = if all_edge_zones_finite {
            xsect_tol_3d_from_zones(k, v_zone, widest)
        } else {
            f64::NAN
        };
        let mut found = None;
        'lines: for ii in search.boxes_in_box(&Extent3d::from_points(point, point), reach) {
            let Some((subs, zone)) = pieces.get(ii) else {
                continue;
            };
            let tol = xsect_tol_3d_from_zones(k, v_zone, *zone);
            for &e in subs {
                let Some((curve, ivl)) = line_edge(&*brep, e) else {
                    continue;
                };
                let ends = (
                    curve.evaluate_point(k, ivl.min())?,
                    curve.evaluate_point(k, ivl.max())?,
                );
                // the rounding of a distance between these points, or of the drop onto the
                // line through them (the drop and the line evaluation, a few roundings of
                // the coordinates)
                let rounding = gamma(16) * (point.length() + ends.0.length() + ends.1.length());
                // on an end: that end's vertex, not a point inside the edge (a split needs
                // both ends certainly farther than the tolerance; a NaN refuses it)
                if !(ends.0.distance(point) - rounding >= tol
                    && ends.1.distance(point) - rounding >= tol)
                {
                    break 'lines;
                }
                let dropped =
                    curve.drop_point(k, &ivl, point, None, tol, None, SolverOperation::Minimize)?;
                // A vertex on the line to its rounding is its own drop: every curve through it
                // meets the edge at the vertex itself, so there is no second point to decide.
                let exact = dropped.distance <= rounding;
                // Within the tolerance to the drop's rounding, as the steps that relate edges take
                // a point on an edge (`close_intersection_loop`, `edges_coincide`: at most their
                // tolerance) and as the end test above gives the ends theirs. Taken strictly, a
                // vertex exactly the tolerance off the edge, whose drop rounds a hair past it,
                // left the edge unsplit while those steps still took the vertex's curves onto it:
                // a pocket 0.00002 short of a block's side, every tolerance 0.00002, left the
                // block's top edge whole under the rim's use on [0.375, 0.625] of it (#27209).
                // Only where a face of the edge reaches the vertex, though: strictly within the
                // tolerance of one of the edge's own faces, as the pocket's rim vertex lies on
                // the block's top. A cone base's vertex exactly the tolerance off a coaxial
                // cylinder lies on neither of the cylinder seam's faces; split there, the base's
                // circle was tied to the cylinder, and the ring between them, the tolerance wide,
                // lost its volume (#33513, `a_ring_a_tolerance_wide_keeps_its_volume`). There the
                // strict test stays, as it does when the caller asks for it because the body with
                // the edge split was refused (`ContactReadings::strict`). And not at a pole: it
                // is no corner but a point inside its face, which the curves beside it pass on
                // either side. A box corner edge exactly the tolerance off a sphere's axis, split
                // there, was tied to the pole, and the cut's loop beside it was left open (#29854).
                // An operation refused so is done again with the split (`passed_beside`).
                let strictly = dropped.distance + rounding < tol;
                let within = strictly
                    || (!k.contact_readings().is_strict()
                        && dropped.distance - rounding <= tol
                        && on_a_face_of(k, &*brep, e, point, tol, rounding)?
                        && !passed_beside(k, &*brep, v)?);
                if dropped.success
                    && !exact
                    && within
                    && ivl.min() < dropped.parameter
                    && dropped.parameter < ivl.max()
                {
                    // The split takes a drop within an end vertex's own tolerance of that
                    // end for the end itself and splits nothing (`make_vertex_split_edge`),
                    // and an end vertex can be wider than the edge (a vertex grown to cover
                    // others it absorbed): such a drop is that end's coincident vertex too.
                    let foot = curve.evaluate_point(k, dropped.parameter)?;
                    let start = brep.edge_start_vertex(e)?;
                    let end = brep.edge_other_vertex(e, start)?;
                    let mut on_end = false;
                    for (at, v) in [(ends.0, start), (ends.1, end)] {
                        let reach = match v {
                            Some(v) => object_zone_tol_3d(k, &*brep, Some(v))?,
                            None => 0.0,
                        };
                        // a NaN takes the drop for the end
                        on_end |= (foot.distance(at) - rounding)
                            .partial_cmp(&reach)
                            .is_none_or(std::cmp::Ordering::is_lt);
                    }
                    if on_end {
                        break 'lines;
                    }
                    found = Some((ii, e, dropped.parameter, strictly));
                    break 'lines;
                }
            }
        }
        if let Some((ii, e, t, strictly)) = found {
            if !strictly {
                k.contact_readings().note_split_at_tolerance();
            }
            let (a, z, nv) = brep.make_vertex_split_edge(k, edge_brep, e, t)?;
            if let Some((subs, _)) = pieces.get_mut(ii) {
                subs.retain(|&x| x != e);
                subs.push(a);
                subs.push(z);
            }
            pairs.push((v, nv));
        }
    }
    Ok(pairs)
}

/// Not upstream (#29854): whether vertex `v`, exactly the tolerance off an edge, is a pole that the
/// edge passes beside, so it does not split it. That counts as a point read off its pole: an
/// operation refused with it is done again with the points beside a pole read as on it
/// ([`PoleReading::ByDerivatives`]), and there the pole splits the edge as any vertex does. The
/// intersection of a ball with a box whose corner is that far off its axis builds only so.
///
/// # Errors
///
/// Those of [`is_pole`].
fn passed_beside<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    v: O,
) -> Result<bool> {
    let poles = k.contact_readings().poles();
    let beside = poles.reading() == PoleReading::ByDistance && is_pole(brep, v)?;
    if beside {
        poles.note_beside();
    }
    Ok(beside)
}

/// Not upstream (#29854): whether vertex `v` is a pole, a point inside its one face: it has edges,
/// and each has that face on both its sides, as a sphere's seam
/// ([`crate::topology::vertex::inside_face`]). Such an edge has four uses, two on each side of the
/// face; the free edge of a sheet has two.
///
/// # Errors
///
/// Those of the topology walks.
fn is_pole<O: ClassObject + SolutionObject + Ord>(
    brep: &impl IntersectorBrepP2<O>,
    v: O,
) -> Result<bool> {
    let edges = brep.vertex_edges(v)?;
    let mut only = None;
    for &e in &edges {
        let uses = brep.edge_use_faces(e)?;
        if uses.len() < 4 {
            return Ok(false);
        }
        for f in uses {
            if f.is_none() || only.is_some_and(|o| Some(o) != f) {
                return Ok(false);
            }
            only = f;
        }
    }
    Ok(!edges.is_empty())
}

/// Not upstream (#33513): whether `point` lies strictly within `tol` of the surface of a face
/// of edge `e`'s uses, the gap counted with `rounding`: a face of the edge reaches it. A drop
/// that fails says no for that face.
///
/// # Errors
///
/// Cancellation.
fn on_a_face_of<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    e: O,
    point: Point3,
    tol: f64,
    rounding: f64,
) -> Result<bool> {
    for f in brep.edge_use_faces(e)?.into_iter().flatten() {
        let Some(Some(h)) = brep.face_surface(f) else {
            continue;
        };
        let Some(surface) = brep.surface(h) else {
            continue;
        };
        let gap = (|| -> Result<_> {
            let surface = surface.clone_for_evaluation()?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let dropped =
                surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
            Ok(dropped.success.then_some(dropped.gap))
        })();
        match gap {
            Ok(Some(gap)) if gap + rounding < tol => return Ok(true),
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(false)
}

/// Not upstream (#15718): the pairs (an edge of `this`, an edge of `other`) of line edges
/// whose ends lie within their intersection tolerance of each other, end for end (the
/// start of one at the start or the end of the other, and the other two ends likewise),
/// each distance with its rounding counted. The vector between points at the same fraction
/// along two segments is an affine function of the fraction, so its length is convex and
/// the end distances bound the distance everywhere:
/// the two are one coincident interval, a certificate, not a sample. An edge whose ends
/// are within twice that tolerance of each other is too short to pair its ends one way
/// only, and is left out. Edges whose boxes lie farther apart than the tolerance are never
/// compared ([`SpatialIndex`]).
///
/// # Errors
///
/// Those of the topology walks, the zone tolerances and the curve evaluations.
fn coincident_line_edges<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    this: O,
    other: O,
) -> Result<Vec<(O, O, f64)>> {
    let segments = |b: O| -> Result<Vec<(O, [Point3; 2], f64)>> {
        let mut out = Vec::new();
        for e in brep.brep_edges(b)? {
            let Some((curve, ivl)) = line_edge(brep, e) else {
                continue;
            };
            let ends = [
                curve.evaluate_point(k, ivl.min())?,
                curve.evaluate_point(k, ivl.max())?,
            ];
            out.push((e, ends, object_zone_tol_3d(k, brep, Some(e))?));
        }
        Ok(out)
    };
    let theirs = segments(other)?;
    if theirs.is_empty() {
        return Ok(Vec::new());
    }
    let widest = theirs.iter().fold(0.0_f64, |w, s| w.max(s.2));
    let search = SpatialIndex::new(
        theirs
            .iter()
            .map(|s| Some(Extent3d::from_points(s.1[0], s.1[1])))
            .collect::<Vec<_>>(),
    );
    let rounded = |p: Point3, q: Point3| p.distance(q) + gamma(8) * (p.length() + q.length());
    let mut pairs = Vec::new();
    for (e, [a0, a1], zone) in segments(this)? {
        k.check_cancelled(OP_INSERT_RELATE)?;
        let reach = xsect_tol_3d_from_zones(k, zone, widest);
        for ii in search.boxes_in_box(&Extent3d::from_points(a0, a1), reach) {
            let Some(&(f, [b0, b1], their_zone)) = theirs.get(ii) else {
                continue;
            };
            let tol = xsect_tol_3d_from_zones(k, zone, their_zone);
            let within = |p: Point3, q: Point3| rounded(p, q) < tol;
            if !(rounded(a0, a1) > 2.0 * tol && rounded(b0, b1) > 2.0 * tol) {
                continue;
            }
            if (within(a0, b0) && within(a1, b1)) || (within(a0, b1) && within(a1, b0)) {
                pairs.push((e, f, tol));
            }
        }
    }
    Ok(pairs)
}

/// The curve and interval of `e` when its curve is a line.
fn line_edge<O: ClassObject>(
    brep: &impl IntersectorBrepP2<O>,
    e: O,
) -> Option<(&Curve, crate::geom::extent1d::Extent1d)> {
    let curve = ProtoBrep::edge_curve(brep, e)
        .flatten()
        .and_then(|c| ClassGeometry::curve(brep, c))?;
    if !matches!(curve.kind(), CurveKind::Line(_)) {
        return None;
    }
    Some((curve, ProtoBrep::edge_interval(brep, e)?))
}

/// Which faces of each side the boxes `boxes1` and `boxes2` pair with a face of the other
/// side (their boxes within `tol`), as the face-pair loop of `intersect_topology` pairs them.
fn loosely_paired(boxes1: &[Extent3d], boxes2: &[Extent3d], tol: f64) -> (Vec<bool>, Vec<bool>) {
    let search = SpatialIndex::new(boxes2.iter().copied().map(Some));
    let mut paired1 = vec![false; boxes1.len()];
    let mut paired2 = vec![false; boxes2.len()];
    for (box1, p1) in boxes1.iter().zip(paired1.iter_mut()) {
        for jj in search.boxes_in_box(box1, tol) {
            if let (Some(box2), Some(p2)) = (boxes2.get(jj), paired2.get_mut(jj)) {
                if !box1.are_disjoint(box2, tol) {
                    *p1 = true;
                    *p2 = true;
                }
            }
        }
    }
    (paired1, paired2)
}

/// The most span boxes [`net_span_boxes`] gives a surface.
const MAX_SPAN_BOXES: usize = 4096;

/// Not upstream: boxes around the knot spans of the control net of `surface` (a B-spline
/// or a surface of extrusion with its NURB): over each span the surface lies in the
/// convex hull of the control points acting there (rows `a - p ..= a`, columns
/// `b - q ..= b` of span `(a, b)`), so in their box. The whole surface's spans, so a face
/// on it lies in their union whatever its trim. `None` for another kind, a missing NURB,
/// a weight that is not positive, a point that is not finite, more than
/// [`MAX_SPAN_BOXES`] spans, or a face domain `face_domain` reaching past the natural
/// domain of the NURB.
fn net_span_boxes(
    surface: &crate::surface::surface::p2::Surface,
    face_domain: &crate::geom::extent2d::Extent2d,
) -> Option<Vec<Extent3d>> {
    use crate::surface::surface::p2::SurfaceKind;
    let nurb = match surface.kind() {
        SurfaceKind::BSpline(b) => b.gw_nurb()?,
        SurfaceKind::SurfOfExtrusion(e) => e.base().gw_nurb()?,
        _ => return None,
    };
    let (n, m, p, q) = (nurb.n(), nurb.m(), nurb.p(), nurb.q());
    let (u, v) = (nurb.u_knots(), nurb.v_knots());
    // the hull holds the surface over its natural domain only: a face reaching past it
    // (an extended surface) gets no boxes
    let natural = crate::geom::extent2d::Extent2d::from_points(
        crate::math::Point2::new(*u.get(p)?, *v.get(q)?),
        crate::math::Point2::new(*u.get(n + 1)?, *v.get(m + 1)?),
    );
    if !face_domain.is_contained_by(&natural, 0.0) {
        return None;
    }
    let spans = |knots: &[f64], last: usize, degree: usize| -> Option<Vec<usize>> {
        let mut out = Vec::new();
        for a in degree..=last {
            if knots.get(a)? < knots.get(a + 1)? {
                out.push(a);
            }
        }
        Some(out)
    };
    let (us, vs) = (spans(u, n, p)?, spans(v, m, q)?);
    if us.is_empty() || vs.is_empty() || us.len().saturating_mul(vs.len()) > MAX_SPAN_BOXES {
        return None;
    }
    let point = |i: usize, j: usize| -> Option<Point3> {
        let c = nurb.cpt(i, j).ok()?;
        let w = if c.w == crate::nurbs::math::NOW {
            1.0
        } else {
            c.w
        };
        if w.is_nan() || w <= 0.0 {
            return None;
        }
        let pt = Point3::new(c.x / w, c.y / w, c.z / w);
        (pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()).then_some(pt)
    };
    let mut out = Vec::new();
    for &a in &us {
        for &b in &vs {
            let mut bx: Option<Extent3d> = None;
            for i in a.checked_sub(p)?..=a {
                for j in b.checked_sub(q)?..=b {
                    let pt = point(i, j)?;
                    match &mut bx {
                        Some(x) => x.add_point(pt),
                        None => bx = Some(Extent3d::from_points(pt, pt)),
                    }
                }
            }
            out.push(bx?);
        }
    }
    Some(out)
}

/// Not upstream: whether two faces, the first within the union of the boxes `parts1` and
/// its box `box1`, the second within `parts2` and `box2`, on surfaces of which `planes`
/// gives each that is a plane, cannot come within `tol` of each other: no part of the
/// one, within `tol` of a part of the other and inside both face boxes, lies within
/// `margin` of each plane ([`pair_apart_off_planes`] part by part).
fn spans_apart(
    parts1: &[Extent3d],
    parts2: &[Extent3d],
    box1: &Extent3d,
    box2: &Extent3d,
    planes: [Option<(Point3, Point3)>; 2],
    tol: f64,
    margin: f64,
) -> bool {
    let near = |parts: &[Extent3d], other: &Extent3d| -> Vec<Extent3d> {
        parts
            .iter()
            .filter(|b| !b.are_disjoint(other, tol))
            .copied()
            .collect()
    };
    let (near1, near2) = (near(parts1, box2), near(parts2, box1));
    for a in &near1 {
        for b in &near2 {
            if !pair_apart_off_planes(a, b, planes, tol, margin) {
                return false;
            }
        }
    }
    true
}

/// How many pieces [`edge_piece_boxes`] cuts each edge's interval into.
const EDGE_PIECES: usize = 16;

/// Minimum proto-edge count before building a [`SpatialIndex`] in Step 1 (PE×PE) and
/// Step 2 (PV×PE) so tiny cuts (e.g. single-cylinder sequential cuts) pay zero index cost.
const PE_SPATIAL_THRESHOLD: usize = 16;

/// Rebuild the Step 1 PE [`SpatialIndex`] once this many split children / box-grown PEs
/// have accumulated outside the current index.
const PE_SPATIAL_REBUILD_EXTRA: usize = 64;

type PeBoxCache = std::collections::BTreeMap<ProtoEdgeId, (u64, u64, Option<Extent3d>)>;

fn box_contains_box(outer: &Extent3d, inner: &Extent3d) -> bool {
    (0..3).all(|axis| {
        let (omin, omax) = (outer.min_at(axis), outer.max_at(axis));
        let (imin, imax) = (inner.min_at(axis), inner.max_at(axis));
        omin.is_finite()
            && omax.is_finite()
            && imin.is_finite()
            && imax.is_finite()
            && omin <= imin
            && imax <= omax
    })
}

fn pe_first_curve<O: ClassObject>(mgr: &ProtoTopologyManager<O>, pe: ProtoEdgeId) -> Option<O> {
    let e = mgr.proto_edge(pe)?;
    let &first = e.edge_definitions().first()?;
    mgr.edge_def(first)?.xsect_curve_3d()
}

fn pe_state<O: ClassObject>(
    mgr: &ProtoTopologyManager<O>,
    pe: ProtoEdgeId,
) -> Option<(Option<ProtoVertexId>, Option<ProtoVertexId>, u64, u64)> {
    let e = mgr.proto_edge(pe)?;
    let iv = e.xsect_interval();
    Some((
        e.start_proto_vertex(),
        e.end_proto_vertex(),
        iv.min().to_bits(),
        iv.max().to_bits(),
    ))
}

fn cached_pe_box<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl ProtoBrep<O>,
    mgr: &ProtoTopologyManager<O>,
    pe_boxes: &mut PeBoxCache,
    pe: ProtoEdgeId,
) -> Result<Option<Extent3d>> {
    let Some(edge) = mgr.proto_edge(pe) else {
        return Ok(None);
    };
    let dom = edge.xsect_interval();
    let (min_b, max_b) = (dom.min().to_bits(), dom.max().to_bits());
    if let Some(&(c_min, c_max, bbox)) = pe_boxes.get(&pe) {
        if c_min == min_b && c_max == max_b {
            return Ok(bbox);
        }
    }
    let bbox = mgr.proto_edge_bounding_box(k, brep, pe)?;
    pe_boxes.insert(pe, (min_b, max_b, bbox));
    Ok(bbox)
}

/// Step 1 of [`TopologyIntersector::intersect_topology`]: splits every intersecting pair
/// of proto edges in exact `(ii, jj)` listing order. Below [`PE_SPATIAL_THRESHOLD`] runs
/// the direct loop with zero index allocation; above it accelerates disjoint pairs via
/// [`SpatialIndex`] while preserving exact monotonic rank order, incident-PE fold checks,
/// shared curve handles (`O: Ord`), and split-child / box-growth refreshes.
fn split_proto_edge_pairs<O: ClassObject + SolutionObject + Ord, B: ProtoBrep<O>>(
    k: &Kernel,
    brep: &mut B,
    mgr: &mut ProtoTopologyManager<O>,
) -> Result<(Vec<O>, PeBoxCache)> {
    let mut deleted = Vec::new();
    let mut pe_boxes = PeBoxCache::new();

    if mgr.proto_edges().len() <= PE_SPATIAL_THRESHOLD {
        let mut ii = 0usize;
        while ii < mgr.proto_edges().len() {
            k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
            let pe1 = *mgr
                .proto_edges()
                .get(ii)
                .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "proto edge list"))?;
            let mut jj = ii + 1;
            while jj < mgr.proto_edges().len() {
                if mgr.proto_edge(pe1).is_none() {
                    break;
                }
                let pe2 = *mgr
                    .proto_edges()
                    .get(jj)
                    .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "proto edge list"))?;
                let b1 = cached_pe_box(k, &*brep, mgr, &mut pe_boxes, pe1)?;
                let b2 = cached_pe_box(k, &*brep, mgr, &mut pe_boxes, pe2)?;
                // (status unchecked upstream; passed on here, WR-658)
                let d = mgr.split_intersecting_proto_edges_with_boxes(k, brep, pe1, pe2, b1, b2)?;
                deleted.extend(d);
                if mgr.proto_edge(pe1).is_none() {
                    break;
                }
                if mgr.proto_edge(pe2).is_some() {
                    jj += 1;
                }
            }
            if mgr.proto_edge(pe1).is_some() {
                ii += 1;
            }
        }
        return Ok((deleted, pe_boxes));
    }

    // Assign a strictly increasing creation/listing rank to every PE so candidate sets
    // sort back into exact `mgr.proto_edges()` order even after splits and deletions.
    k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
    let mut pe_rank: std::collections::BTreeMap<ProtoEdgeId, usize> =
        std::collections::BTreeMap::new();
    let mut rank_to_pe: Vec<ProtoEdgeId> = Vec::new();
    let mut same_curve_pes: std::collections::BTreeMap<O, Vec<ProtoEdgeId>> =
        std::collections::BTreeMap::new();
    for &pe in mgr.proto_edges() {
        k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
        let r = rank_to_pe.len();
        pe_rank.insert(pe, r);
        rank_to_pe.push(pe);
        if let Some(crv) = pe_first_curve(mgr, pe) {
            same_curve_pes.entry(crv).or_default().push(pe);
        }
    }

    let mut indexed_pes: Vec<ProtoEdgeId> = Vec::new();
    let mut pe_indexed_box: std::collections::BTreeMap<ProtoEdgeId, Option<Extent3d>> =
        std::collections::BTreeMap::new();
    let mut extra_candidates: Vec<ProtoEdgeId> = Vec::new();
    let mut spatial = SpatialIndex::new(core::iter::empty());

    let rebuild_spatial =
        |mgr: &ProtoTopologyManager<O>,
         brep: &B,
         pe_boxes: &mut PeBoxCache,
         indexed_pes: &mut Vec<ProtoEdgeId>,
         pe_indexed_box: &mut std::collections::BTreeMap<ProtoEdgeId, Option<Extent3d>>,
         extra_candidates: &mut Vec<ProtoEdgeId>,
         spatial: &mut SpatialIndex|
         -> Result<()> {
            k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
            indexed_pes.clear();
            indexed_pes.extend_from_slice(mgr.proto_edges());
            pe_indexed_box.clear();
            let mut boxes: Vec<Option<Extent3d>> = Vec::new();
            for &pe in indexed_pes.iter() {
                k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                let bbox = match cached_pe_box(k, brep, mgr, pe_boxes, pe) {
                    Ok(b) => b,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => None,
                };
                pe_indexed_box.insert(pe, bbox);
                boxes.push(bbox);
            }
            *spatial = SpatialIndex::new(boxes);
            extra_candidates.clear();
            Ok(())
        };

    rebuild_spatial(
        mgr,
        &*brep,
        &mut pe_boxes,
        &mut indexed_pes,
        &mut pe_indexed_box,
        &mut extra_candidates,
        &mut spatial,
    )?;

    let collect_candidates = |mgr: &ProtoTopologyManager<O>,
                              brep: &B,
                              pe_boxes: &mut PeBoxCache,
                              pe_rank: &std::collections::BTreeMap<ProtoEdgeId, usize>,
                              same_curve_pes: &std::collections::BTreeMap<O, Vec<ProtoEdgeId>>,
                              indexed_pes: &[ProtoEdgeId],
                              extra_candidates: &[ProtoEdgeId],
                              spatial: &SpatialIndex,
                              pe1: ProtoEdgeId,
                              after_rank: usize|
     -> Result<Vec<usize>> {
        let tol = mgr.raw_tolerance();
        let box_tol = (tol.is_finite() && tol >= 0.0).then_some(2.0 * tol + crate::math::EFF_ZERO);
        let b1 = match cached_pe_box(k, brep, mgr, pe_boxes, pe1) {
            Ok(b) => b,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => None,
        };
        let (Some(b1), Some(bt)) = (b1, box_tol) else {
            let mut all = Vec::new();
            for &pe in mgr.proto_edges() {
                if let Some(&r) = pe_rank.get(&pe) {
                    if r > after_rank && mgr.proto_edge(pe).is_some() {
                        all.push(r);
                    }
                }
            }
            return Ok(all);
        };
        let mut ranks: Vec<usize> = Vec::new();
        let mut push_pe = |pe: ProtoEdgeId| {
            if let Some(&r) = pe_rank.get(&pe) {
                if r > after_rank && mgr.proto_edge(pe).is_some() {
                    ranks.push(r);
                }
            }
        };
        for ord in spatial.boxes_in_box(&b1, bt) {
            if let Some(&pe) = indexed_pes.get(ord) {
                push_pe(pe);
            }
        }
        for &pe in extra_candidates {
            push_pe(pe);
        }
        // Always include PEs sharing a start/end proto vertex with `pe1` so
        // `leave_a_proto_vertex_together` never misses a wide-tolerance PV fold.
        if let Some(e1) = mgr.proto_edge(pe1) {
            for pv in [e1.start_proto_vertex(), e1.end_proto_vertex()]
                .into_iter()
                .flatten()
            {
                if let Some(v) = mgr.proto_vertex(pv) {
                    for &pe in v.proto_edges() {
                        push_pe(pe);
                    }
                }
            }
        }
        // Always include PEs sharing `pe1`'s primary curve handle (`core::ptr::eq(c1, c2)`).
        if let Some(crv1) = pe_first_curve(mgr, pe1) {
            if let Some(bucket) = same_curve_pes.get(&crv1) {
                if bucket.len() > 1 {
                    for &pe in bucket {
                        push_pe(pe);
                    }
                }
            }
        }
        ranks.sort_unstable();
        ranks.dedup();
        Ok(ranks)
    };

    let mut ii = 0usize;
    while ii < mgr.proto_edges().len() {
        k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
        if extra_candidates.len() >= PE_SPATIAL_REBUILD_EXTRA {
            rebuild_spatial(
                mgr,
                &*brep,
                &mut pe_boxes,
                &mut indexed_pes,
                &mut pe_indexed_box,
                &mut extra_candidates,
                &mut spatial,
            )?;
        }
        let pe1 = *mgr
            .proto_edges()
            .get(ii)
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "proto edge list"))?;
        let r1 = *pe_rank
            .get(&pe1)
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "proto edge rank"))?;
        let mut cands = collect_candidates(
            mgr,
            &*brep,
            &mut pe_boxes,
            &pe_rank,
            &same_curve_pes,
            &indexed_pes,
            &extra_candidates,
            &spatial,
            pe1,
            r1,
        )?;
        let mut ci = 0usize;
        let mut last_done_rank = r1;
        while let Some(&r2) = cands.get(ci) {
            ci += 1;
            if r2 <= last_done_rank {
                continue;
            }
            if mgr.proto_edge(pe1).is_none() {
                break;
            }
            let Some(&pe2) = rank_to_pe.get(r2) else {
                continue;
            };
            if mgr.proto_edge(pe2).is_none() {
                continue;
            }
            let state1_before = pe_state(mgr, pe1);
            let state2_before = pe_state(mgr, pe2);
            let pvs_len_before = mgr.proto_vertices().len();
            let b1 = cached_pe_box(k, &*brep, mgr, &mut pe_boxes, pe1)?;
            let b2 = cached_pe_box(k, &*brep, mgr, &mut pe_boxes, pe2)?;
            // (status unchecked upstream; passed on here, WR-658)
            let d = mgr.split_intersecting_proto_edges_with_boxes(k, brep, pe1, pe2, b1, b2)?;
            deleted.extend(d);
            last_done_rank = r2;

            // Register any new split children appended to the tail of `mgr.proto_edges()`.
            let mut new_tail: Vec<ProtoEdgeId> = Vec::new();
            for &pe in mgr.proto_edges().iter().rev() {
                if pe_rank.contains_key(&pe) {
                    break;
                }
                new_tail.push(pe);
            }
            new_tail.reverse();
            let added_any = !new_tail.is_empty();
            for new_pe in new_tail {
                let r = rank_to_pe.len();
                pe_rank.insert(new_pe, r);
                rank_to_pe.push(new_pe);
                if let Some(crv) = pe_first_curve(mgr, new_pe) {
                    same_curve_pes.entry(crv).or_default().push(new_pe);
                }
                extra_candidates.push(new_pe);
            }

            // If `pe2` survived and its box grew past what `spatial` indexed, force-check it.
            if pe_state(mgr, pe2) != state2_before && mgr.proto_edge(pe2).is_some() {
                if let Some(&Some(old_b)) = pe_indexed_box.get(&pe2) {
                    let new_b = match cached_pe_box(k, &*brep, mgr, &mut pe_boxes, pe2) {
                        Ok(b) => b,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => None,
                    };
                    if !new_b.is_some_and(|nb| box_contains_box(&old_b, &nb)) {
                        extra_candidates.push(pe2);
                        pe_indexed_box.insert(pe2, None);
                    }
                }
            }

            if mgr.proto_edge(pe1).is_none() {
                break;
            }
            if added_any
                || pe_state(mgr, pe1) != state1_before
                || mgr.proto_vertices().len() != pvs_len_before
            {
                cands = collect_candidates(
                    mgr,
                    &*brep,
                    &mut pe_boxes,
                    &pe_rank,
                    &same_curve_pes,
                    &indexed_pes,
                    &extra_candidates,
                    &spatial,
                    pe1,
                    last_done_rank,
                )?;
                ci = 0;
            }
        }
        if mgr.proto_edge(pe1).is_some() {
            ii += 1;
        }
    }
    Ok((deleted, pe_boxes))
}

fn padded_pe_box_for_point_solve(
    k: &Kernel,
    edge: &ProtoEdge,
    bbox: Option<Extent3d>,
) -> Option<Extent3d> {
    let mut b = bbox?;
    let edge_zone_tol = edge.tolerance(k);
    let xsect_tol = xsect_tol3d(k, edge_zone_tol + edge_zone_tol);
    if !(xsect_tol.is_finite() && xsect_tol >= 0.0) {
        return None;
    }
    let mut max_coord = 0.0_f64;
    for axis in 0..3 {
        let lo = b.min_at(axis);
        let hi = b.max_at(axis);
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return None;
        }
        max_coord = max_coord.max(lo.abs()).max(hi.abs());
    }
    let dim = b.max_dimension();
    if !dim.is_finite() {
        return None;
    }
    let pad = xsect_tol + 1e-6 * (1.0 + dim + max_coord + xsect_tol);
    if !(pad.is_finite() && pad >= 0.0) {
        return None;
    }
    b.expand_absolute(pad);
    let still_finite = (0..3).all(|axis| {
        b.min_at(axis).is_finite() && b.max_at(axis).is_finite() && b.min_at(axis) <= b.max_at(axis)
    });
    still_finite.then_some(b)
}

/// Step 2 of [`TopologyIntersector::intersect_topology`]: removes edge-less proto vertices
/// coincident with a proto edge. Hoists the `!proto_edges().is_empty()` skip out of the PE
/// loop when cancellation has not fired, and lazily builds a conservatively padded
/// [`SpatialIndex`] over `pes` on the first edge-less PV when `pes.len() > PE_SPATIAL_THRESHOLD`.
fn remove_coincident_proto_vertices<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl ProtoBrep<O>,
    mgr: &mut ProtoTopologyManager<O>,
    pe_boxes: &PeBoxCache,
) -> Result<()> {
    let pes = mgr.proto_edges().to_vec();
    if pes.is_empty() {
        return Ok(());
    }
    let mut step2_index: Option<SpatialIndex> = None;
    let mut ii = mgr.proto_vertices().len();
    while ii > 0 {
        k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
        let pv = *mgr
            .proto_vertices()
            .get(ii - 1)
            .ok_or(invalid(OP_INTERSECT_TOPOLOGY, "proto vertex list"))?;
        if mgr
            .proto_vertex(pv)
            .is_some_and(|p| !p.proto_edges().is_empty())
        {
            ii -= 1;
            continue;
        }
        let edgeless_pos = if pes.len() > PE_SPATIAL_THRESHOLD {
            mgr.proto_vertex(pv)
                .filter(|p| p.proto_edges().is_empty())
                .map(ProtoVertex::position)
        } else {
            None
        };
        if let Some(pos) = edgeless_pos {
            let index = if let Some(idx) = step2_index.as_ref() {
                idx
            } else {
                let mut boxes: Vec<Option<Extent3d>> = Vec::new();
                for &pe in &pes {
                    k.check_cancelled(OP_INTERSECT_TOPOLOGY)?;
                    let padded = match mgr.proto_edge(pe) {
                        Some(edge) => {
                            let dom = edge.xsect_interval();
                            let (min_b, max_b) = (dom.min().to_bits(), dom.max().to_bits());
                            let bbox = match pe_boxes.get(&pe) {
                                Some(&(c_min, c_max, b)) if c_min == min_b && c_max == max_b => b,
                                _ => match mgr.proto_edge_bounding_box(k, brep, pe) {
                                    Ok(b) => b,
                                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                    Err(_) => None,
                                },
                            };
                            padded_pe_box_for_point_solve(k, edge, bbox)
                        }
                        None => None,
                    };
                    boxes.push(padded);
                }
                step2_index.insert(SpatialIndex::new(boxes))
            };
            for ord in index.near_point(pos, 0.0) {
                let Some(&pe) = pes.get(ord) else {
                    continue;
                };
                // a failure is FALSE (the SmBoolean function's error return)
                let removed =
                    ignore_soft(mgr.remove_coincident_no_edge_proto_vertex(k, brep, pe, pv))?
                        .unwrap_or(false);
                if removed {
                    break;
                }
            }
        } else {
            for &pe in &pes {
                // a failure is FALSE (the SmBoolean function's error return)
                let removed =
                    ignore_soft(mgr.remove_coincident_no_edge_proto_vertex(k, brep, pe, pv))?
                        .unwrap_or(false);
                if removed {
                    break;
                }
            }
        }
        ii -= 1;
    }
    Ok(())
}

/// Not upstream: whether the whole of `edge` lies within `reach` of `at`, by a bounding
/// box of its curve over its interval (false when there is no box; a NaN is not within).
fn edge_within<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    edge: O,
    at: Point3,
    reach: f64,
) -> bool {
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let Some(curve) = ProtoBrep::edge_curve(brep, edge)
        .flatten()
        .and_then(|c| ClassGeometry::curve(brep, c))
    else {
        return false;
    };
    let Some(interval) = ProtoBrep::edge_interval(brep, edge) else {
        return false;
    };
    curve
        .calculate_bounding_box(k, &interval, request, true)
        .ok()
        .and_then(|b| b.normal)
        .is_some_and(|b| b.max_distance_to_point(at) <= reach)
}

/// Not upstream: boxes around the edges of `face`, each edge's interval cut into
/// [`EDGE_PIECES`] equal pieces, each piece's curve box grown by the edge's tolerance.
/// `None` when an edge has no curve, interval, tolerance or box, or the face has none.
fn edge_piece_boxes<O: ClassObject + SolutionObject + Ord>(
    k: &Kernel,
    brep: &impl IntersectorBrepP2<O>,
    face: O,
) -> Option<Vec<Extent3d>> {
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut out = Vec::new();
    for e in brep.face_edges(face).ok()? {
        let curve = ProtoBrep::edge_curve(brep, e)
            .flatten()
            .and_then(|c| ClassGeometry::curve(brep, c))?;
        let interval = ProtoBrep::edge_interval(brep, e)?;
        let tolerance = ProtoBrep::topology_tolerance(brep, e)?;
        let (lo, hi) = (interval.min(), interval.max());
        if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
            return None;
        }
        if let CurveKind::Line(line) = curve.kind() {
            let start = line.evaluate_point(lo);
            let end = line.evaluate_point(hi);
            let (_, dir) = line.is_line();
            let const_axes = usize::from(dir.x == 0.0 && start.x == end.x)
                + usize::from(dir.y == 0.0 && start.y == end.y)
                + usize::from(dir.z == 0.0 && start.z == end.z);
            let finite_ends = start.x.is_finite()
                && start.y.is_finite()
                && start.z.is_finite()
                && end.x.is_finite()
                && end.y.is_finite()
                && end.z.is_finite()
                && tolerance.is_finite()
                && tolerance >= 0.0;
            if const_axes >= 2 && finite_ends {
                // An axis-aligned segment expanded by `tolerance` is identical as a set to
                // the union of its 16 equal sub-segment boxes, so a single box clips to any
                // slab with the exact same hull while cutting work by 16x.
                let mut b = Extent3d::from_point(start);
                b.add_point(end);
                b.expand_absolute(tolerance);
                out.push(b);
                continue;
            }
            let at = |j: usize| lo + (hi - lo) * j as f64 / EDGE_PIECES as f64;
            let mut prev = line.evaluate_point(at(0));
            for i in 0..EDGE_PIECES {
                let next = line.evaluate_point(at(i + 1));
                let mut b = Extent3d::from_point(prev);
                b.add_point(next);
                b.expand_absolute(tolerance);
                out.push(b);
                prev = next;
            }
            continue;
        }
        for i in 0..EDGE_PIECES {
            let at = |j: usize| lo + (hi - lo) * j as f64 / EDGE_PIECES as f64;
            let piece = crate::geom::extent1d::Extent1d::from_min_max(at(i), at(i + 1));
            let mut b = curve
                .calculate_bounding_box(k, &piece, request, true)
                .ok()?
                .normal?;
            b.expand_absolute(tolerance);
            out.push(b);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The boxes of [`edge_piece_boxes`] with a search over them, so that [`chords_apart`] clips
/// those near the other face's plane alone. A face with a detailed outline is asked with
/// every face of the other body near it, and each asked all of the outline's pieces.
struct EdgePieces {
    boxes: Vec<Extent3d>,
    search: SpatialIndex,
}

impl EdgePieces {
    fn new(boxes: Vec<Extent3d>) -> Self {
        let search = SpatialIndex::new(boxes.iter().copied().map(Some));
        Self { boxes, search }
    }

    /// The box around the parts of the pieces within `margin` of the plane `(origin, normal)`.
    fn part_near(&self, plane: (Point3, Point3), margin: f64) -> Option<Extent3d> {
        self.search
            .near_plane(plane.0, plane.1, margin)
            .into_iter()
            .filter_map(|i| clip_to_slab(self.boxes.get(i)?, plane, margin))
            .reduce(|a, b| a.union(&b))
    }
}

/// Not upstream: whether two planar faces with the edge piece boxes `edges1` and `edges2`
/// ([`edge_piece_boxes`]) on the crossing planes `plane1` and `plane2` cannot come within
/// `tol` of each other. A point of the first face within `margin` of the second plane lies
/// on a segment of the face parallel to the planes' line, at that distance all along,
/// whose ends lie on the face's edges: so it lies in the box of the edge pieces' parts
/// within `margin` of the second plane, and the same holds the other way round. Where
/// one of those parts is empty, or the two boxes lie farther than `tol` apart, the faces
/// do not meet.
fn chords_apart(
    edges1: &EdgePieces,
    edges2: &EdgePieces,
    plane1: (Point3, Point3),
    plane2: (Point3, Point3),
    tol: f64,
    margin: f64,
) -> bool {
    let (Some(near1), Some(near2)) = (
        edges1.part_near(plane2, margin),
        edges2.part_near(plane1, margin),
    ) else {
        return true;
    };
    near1.are_disjoint(&near2, tol)
}

/// The point and unit normal of `surface` when it is a plane with a finite normal.
fn plane_of(surface: &crate::surface::surface::p2::Surface) -> Option<(Point3, Point3)> {
    let crate::surface::surface::p2::SurfaceKind::Plane(plane) = surface.kind() else {
        return None;
    };
    let (origin, normal, _) = plane.is_planar();
    let (_, n) = normal.length_and_unit()?;
    let finite = |v: Point3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    (finite(origin) && finite(n)).then_some((origin, n))
}

/// The box around the part of `b` within `margin` of the plane through `origin` with unit
/// normal `n`: the corners of `b` inside that slab and the points where the edges of `b`
/// cross its two sides. `None` when no part of `b` is in the slab.
fn clip_to_slab(b: &Extent3d, (origin, n): (Point3, Point3), margin: f64) -> Option<Extent3d> {
    let corner = |c: usize| {
        let at = |axis: usize| {
            if c >> axis & 1 == 0 {
                b.min_at(axis)
            } else {
                b.max_at(axis)
            }
        };
        Point3::new(at(0), at(1), at(2))
    };
    let corners: [(Point3, f64); 8] = core::array::from_fn(|c| {
        let p = corner(c);
        (p, (p - origin).dot(n))
    });
    let mut all_above = true;
    let mut all_below = true;
    let mut all_inside = true;
    for &(p, d) in &corners {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && d.is_finite()) {
            return Some(*b);
        }
        all_above &= d > margin;
        all_below &= d < -margin;
        all_inside &= d.abs() <= margin;
    }
    if margin >= 0.0 {
        if all_above || all_below {
            return None;
        }
        if all_inside
            && b.min_at(0) <= b.max_at(0)
            && b.min_at(1) <= b.max_at(1)
            && b.min_at(2) <= b.max_at(2)
        {
            return Some(*b);
        }
    }
    let mut out: Option<Extent3d> = None;
    let mut add = |p: Point3| match &mut out {
        Some(o) => o.add_point(p),
        None => out = Some(Extent3d::from_points(p, p)),
    };
    for &(p, d) in &corners {
        if d.abs() <= margin {
            add(p);
        }
    }
    for (i, &(pi, di)) in corners.iter().enumerate() {
        for axis in 0..3 {
            if i >> axis & 1 == 1 {
                continue;
            }
            let Some(&(pj, dj)) = corners.get(i | 1 << axis) else {
                continue;
            };
            for side in [margin, -margin] {
                if (di - side) * (dj - side) < 0.0 {
                    add(pi + (pj - pi) * ((side - di) / (dj - di)));
                }
            }
        }
    }
    out
}

/// Not upstream: whether two faces in the boxes `box1` and `box2`, on surfaces of which
/// `planes` gives each one that is a plane, cannot come within `tol` of each other. A
/// point where they meet lies in `box1`, within `tol` of `box2`, and within `margin` (the
/// intersection tolerance and both faces' tolerances) of each such plane: when no part of
/// the boxes' overlap lies within `margin` of each plane in turn, there is no such point,
/// and the intersection would find nothing.
///
/// Before it each pair whose boxes met was intersected: the faces of long flat strips
/// across a large body have boxes that meet most of its faces. In a union of 2,036 faces
/// with 108, 47,113 pairs were intersected and 3,580 of them met.
fn pair_apart_off_planes(
    box1: &Extent3d,
    box2: &Extent3d,
    planes: [Option<(Point3, Point3)>; 2],
    tol: f64,
    margin: f64,
) -> bool {
    let mut grown = *box1;
    grown.expand_absolute(tol);
    // boxes farther apart than `tol` hold nothing that meets
    let Ok(mut overlap) = grown.intersect(box2) else {
        return true;
    };
    for plane in planes.into_iter().flatten() {
        match clip_to_slab(&overlap, plane, margin) {
            Some(part) => overlap = part,
            None => return true,
        }
    }
    false
}

/// The smallest distance between two distinct vertices of `b` (by their points);
/// infinite with fewer than two vertices. The points are swept along x, so a pair is
/// compared only while its x gap is below the best distance found so far.
///
/// # Errors
///
/// Those of the vertex list and the vertex records.
fn nearest_vertex_pair_distance(b: &crate::topology::Brep) -> Result<f64> {
    let mut points = Vec::new();
    for v in crate::topology::brep::p1::vertices(b, None)? {
        points.push(crate::topology::vertex::point(b, v)?);
    }
    points.sort_by(|p, q| p.x.total_cmp(&q.x));
    let mut nearest = f64::INFINITY;
    for (i, p) in points.iter().enumerate() {
        for q in points.iter().skip(i + 1) {
            if q.x - p.x >= nearest {
                break;
            }
            nearest = nearest.min(p.distance(*q));
        }
    }
    Ok(nearest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::solution_array::ObjectKind;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
    struct Edge(u8);

    impl ClassObject for Edge {
        fn class_kind(&self) -> ClassObjectKind {
            ClassObjectKind::Edge
        }
    }

    impl SolutionObject for Edge {
        fn kind(&self) -> ObjectKind {
            ObjectKind::Edge
        }
    }

    #[test]
    fn squeezed_edges_leave_both_mate_maps_even_when_only_one_side_deletes() {
        let pairs = [(Edge(0), Edge(1)), (Edge(2), Edge(3)), (Edge(4), Edge(5))];
        for (deleted_primary, deleted_other, remaining) in [
            (Some(Edge(0)), None, vec![pairs[1], pairs[2]]),
            (None, Some(Edge(1)), vec![pairs[1], pairs[2]]),
            (Some(Edge(0)), Some(Edge(1)), vec![pairs[1], pairs[2]]),
            (Some(Edge(0)), Some(Edge(3)), vec![pairs[2]]),
            (None, None, pairs.to_vec()),
            (Some(Edge(6)), Some(Edge(7)), pairs.to_vec()),
        ] {
            let mut ti = TopologyIntersector::new(None, None, 1e-5, 0.1);
            ti.seed_mates_for_test(&pairs);
            ti.forget_deleted_edge_relationships(deleted_primary, deleted_other)
                .unwrap();
            assert_eq!(
                ti.mapped_brep_objects(ClassObjectKind::Edge).unwrap(),
                remaining.iter().map(|&(a, _)| a).collect::<Vec<_>>(),
                "deleted {deleted_primary:?} / {deleted_other:?}"
            );
            for (primary, other) in pairs {
                let kept = remaining.contains(&(primary, other));
                assert_eq!(ti.other_mate(Some(primary)), kept.then_some(other));
                assert_eq!(ti.brep_mate(Some(other)), kept.then_some(primary));
            }
            // Repeating cleanup is harmless; a deleted edge has no remaining mate.
            ti.forget_deleted_edge_relationships(deleted_primary, deleted_other)
                .unwrap();
        }
    }

    /// The glue failure of an edge-face coincidence is reported as its named cause (same
    /// operation and status), keeping the glue's error as its cause, whose class it takes
    /// (#13790, #19856).
    #[test]
    fn an_unresolved_edge_face_coincidence_keeps_the_glue_error() {
        let reason = crate::error::Reason::Boolean(BooleanFailure::CoincidenceUnresolved);
        for cause in [
            SolidError::sm_err("glue"),
            SolidError::blend("glue", crate::error::blend::BlendFailure::StageFailed),
            SolidError::PreparationRequired { operation: "glue" },
        ] {
            let e = coincidence_unresolved(cause.clone());
            assert_eq!(e.operation(), OP_EDGE_FACE_COIN, "{e:?}");
            assert_eq!(e.failure().map(|f| &f.reason), Some(&reason), "{e:?}");
            assert_eq!(e.sm_status(), Some(crate::error::SM_ERR), "{e:?}");
            assert_eq!(e.kind(), crate::error::ErrorKind::Failed, "{e:?}");
            assert_eq!(e.cause(), Some(&cause), "{e:?}");
            let source = std::error::Error::source(e.failure().unwrap()).map(ToString::to_string);
            assert_eq!(source, Some(cause.to_string()));
            assert_eq!(
                e.to_string(),
                format!("{OP_EDGE_FACE_COIN}: {reason}; caused by {cause}")
            );
            assert_eq!(e.is_defect(), cause.is_defect(), "{e:?}");
            assert_eq!(e.is_refusal(), cause.is_refusal(), "{e:?}");
            assert_eq!(e.is_port_failure(), cause.is_port_failure(), "{e:?}");
        }
        // a bare status under it leaves it unclassed, as it was; a stage failure under it
        // reads as a defect, a solidcore-side failure as no status answer
        let bare = coincidence_unresolved(SolidError::sm_err("glue"));
        assert!(!bare.is_defect() && !bare.is_refusal() && bare.is_status_answer());
        let stage = coincidence_unresolved(SolidError::blend(
            "glue",
            crate::error::blend::BlendFailure::StageFailed,
        ));
        assert!(stage.is_defect() && stage.is_status_answer());
        let port = coincidence_unresolved(SolidError::PreparationRequired { operation: "glue" });
        assert!(port.is_port_failure() && !port.is_status_answer());
    }

    /// Reference heap-based `clip_to_slab` matching the pre-optimization implementation for
    /// bit-exact parity testing of the stack + fast-exit path across inside, outside,
    /// straddling, degenerate, negative-margin, and non-finite cases.
    fn clip_to_slab_reference(
        b: &Extent3d,
        (origin, n): (Point3, Point3),
        margin: f64,
    ) -> Option<Extent3d> {
        let corner = |c: usize| {
            let at = |axis: usize| {
                if c >> axis & 1 == 0 {
                    b.min_at(axis)
                } else {
                    b.max_at(axis)
                }
            };
            Point3::new(at(0), at(1), at(2))
        };
        let corners: Vec<(Point3, f64)> = (0..8)
            .map(|c| (corner(c), (corner(c) - origin).dot(n)))
            .collect();
        if corners
            .iter()
            .any(|(p, d)| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && d.is_finite()))
        {
            return Some(*b);
        }
        let mut out: Option<Extent3d> = None;
        let mut add = |p: Point3| match &mut out {
            Some(o) => o.add_point(p),
            None => out = Some(Extent3d::from_points(p, p)),
        };
        for &(p, d) in &corners {
            if d.abs() <= margin {
                add(p);
            }
        }
        for (i, &(pi, di)) in corners.iter().enumerate() {
            for axis in 0..3 {
                if i >> axis & 1 == 1 {
                    continue;
                }
                let Some(&(pj, dj)) = corners.get(i | 1 << axis) else {
                    continue;
                };
                for side in [margin, -margin] {
                    if (di - side) * (dj - side) < 0.0 {
                        add(pi + (pj - pi) * ((side - di) / (dj - di)));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn clip_to_slab_stack_fast_path_matches_reference_bit_for_bit() {
        let boxes = [
            Extent3d::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 2.0, 3.0)),
            Extent3d::from_points(Point3::new(5.0, 5.0, 5.0), Point3::new(6.0, 7.0, 8.0)),
            Extent3d::from_points(Point3::new(-10.0, -2.0, -3.0), Point3::new(-4.0, 1.0, 2.0)),
            Extent3d::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)),
            Extent3d::from_points(
                Point3::new(-1e-6, -1e-6, -1e-6),
                Point3::new(1e-6, 1e-6, 1e-6),
            ),
            Extent3d::from_points(Point3::new(f64::NAN, 0.0, 0.0), Point3::new(1.0, 1.0, 1.0)),
            Extent3d::from_points(
                Point3::new(f64::NEG_INFINITY, 0.0, 0.0),
                Point3::new(1.0, 1.0, 1.0),
            ),
        ];
        let planes = [
            (Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 1.0)),
            (
                Point3::new(0.5, 1.0, 1.5),
                Point3::new(1.0, 1.0, 1.0)
                    .unitize()
                    .unwrap_or(Point3::new(1.0, 0.0, 0.0)),
            ),
            (Point3::new(0.0, 0.0, 10.0), Point3::new(0.0, 0.0, 1.0)),
            (Point3::new(0.0, 0.0, -10.0), Point3::new(0.0, 0.0, 1.0)),
        ];
        let margins = [0.0, 1e-5, 0.5, 20.0, -1.0, f64::NAN, f64::INFINITY];
        for b in &boxes {
            for &plane in &planes {
                for &margin in &margins {
                    let got = clip_to_slab(b, plane, margin);
                    let expected = clip_to_slab_reference(b, plane, margin);
                    assert_eq!(
                        got.is_some(),
                        expected.is_some(),
                        "{b:?} {plane:?} {margin}"
                    );
                    if let (Some(g), Some(e)) = (got, expected) {
                        for axis in 0..3 {
                            assert_eq!(
                                g.min_at(axis).to_bits(),
                                e.min_at(axis).to_bits(),
                                "min axis {axis}: {b:?} {plane:?} {margin}"
                            );
                            assert_eq!(
                                g.max_at(axis).to_bits(),
                                e.max_at(axis).to_bits(),
                                "max axis {axis}: {b:?} {plane:?} {margin}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct TestHandle(usize, ClassObjectKind);

    impl TestHandle {
        const fn kind_rank(self) -> u8 {
            match self.1 {
                ClassObjectKind::Point => 0,
                ClassObjectKind::Curve => 1,
                ClassObjectKind::Surface => 2,
                ClassObjectKind::Volume => 3,
                ClassObjectKind::Vertex => 4,
                ClassObjectKind::Edge => 5,
                ClassObjectKind::Face => 6,
                ClassObjectKind::Loop => 7,
                ClassObjectKind::Region => 8,
                ClassObjectKind::Vertexuse => 9,
                ClassObjectKind::Edgeuse => 10,
                ClassObjectKind::Faceuse => 11,
                ClassObjectKind::Loopuse => 12,
                ClassObjectKind::Other => 13,
            }
        }
    }

    impl Ord for TestHandle {
        fn cmp(&self, other: &Self) -> std::cmp::Ordering {
            (self.0, self.kind_rank()).cmp(&(other.0, other.kind_rank()))
        }
    }

    impl PartialOrd for TestHandle {
        fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
            Some(self.cmp(other))
        }
    }

    impl ClassObject for TestHandle {
        fn class_kind(&self) -> ClassObjectKind {
            self.1
        }
    }

    impl SolutionObject for TestHandle {
        fn kind(&self) -> ObjectKind {
            match self.1 {
                ClassObjectKind::Curve => ObjectKind::Curve,
                ClassObjectKind::Edge => ObjectKind::Edge,
                ClassObjectKind::Face => ObjectKind::Face,
                _ => ObjectKind::Vertex,
            }
        }
    }

    #[derive(Clone, Default)]
    struct MiniProtoBrep {
        curves: Vec<Curve>,
        points: Vec<Point3>,
    }

    impl ClassGeometry<TestHandle> for MiniProtoBrep {
        fn curve(&self, o: TestHandle) -> Option<&Curve> {
            (o.1 == ClassObjectKind::Curve)
                .then(|| self.curves.get(o.0))
                .flatten()
        }
        fn surface(&self, _o: TestHandle) -> Option<&crate::surface::surface::Surface> {
            None
        }
        fn volume(&self, _o: TestHandle) -> Option<&crate::surface::volume::Volume> {
            None
        }
        fn point(&self, o: TestHandle) -> Option<Point3> {
            (o.1 == ClassObjectKind::Point)
                .then(|| self.points.get(o.0))
                .flatten()
                .copied()
        }
        fn classification_vertex_point(&self, vertex: TestHandle) -> Option<Point3> {
            (vertex.1 == ClassObjectKind::Vertex)
                .then(|| self.points.get(vertex.0))
                .flatten()
                .copied()
        }
    }

    impl crate::topology::proto_topology::ProtoGeometry<TestHandle> for MiniProtoBrep {
        fn curve_mut(&mut self, o: TestHandle) -> Option<&mut Curve> {
            (o.1 == ClassObjectKind::Curve)
                .then(|| self.curves.get_mut(o.0))
                .flatten()
        }
    }

    impl crate::topology::proto_topology::p1::ProtoTopology<TestHandle> for MiniProtoBrep {
        fn vertex_use_faces(&self, _v: TestHandle) -> Result<Vec<Option<TestHandle>>> {
            Ok(Vec::new())
        }
        fn edge_use_faces(&self, _e: TestHandle) -> Result<Vec<Option<TestHandle>>> {
            Ok(Vec::new())
        }
        fn edge_start_vertex(&self, _e: TestHandle) -> Result<Option<TestHandle>> {
            Ok(None)
        }
        fn edge_other_vertex(
            &self,
            _e: TestHandle,
            _v: Option<TestHandle>,
        ) -> Result<Option<TestHandle>> {
            Ok(None)
        }
        fn vertex_point(&self, v: TestHandle) -> Result<Point3> {
            self.points
                .get(v.0)
                .copied()
                .ok_or_else(|| SolidError::invalid_input("test", "no point"))
        }
        fn edge_brep(&self, _e: TestHandle) -> Result<Option<crate::geom::attribute::ObjectKey>> {
            Ok(None)
        }
        fn edge_faces(&self, _e: TestHandle) -> Result<Vec<TestHandle>> {
            Ok(Vec::new())
        }
    }

    impl ProtoBrep<TestHandle> for MiniProtoBrep {
        fn edge_interval(&self, _e: TestHandle) -> Option<crate::geom::extent1d::Extent1d> {
            None
        }
        fn edge_curve(&self, _e: TestHandle) -> Option<Option<TestHandle>> {
            None
        }
        fn topology_tolerance(&self, _t: TestHandle) -> Option<f64> {
            Some(1e-6)
        }
        fn face_uv_domain(&self, _f: TestHandle) -> Option<crate::geom::extent2d::Extent2d> {
            None
        }
        fn face_trim_uv_domain(
            &mut self,
            _k: &Kernel,
            _f: TestHandle,
        ) -> Result<crate::geom::extent2d::Extent2d> {
            Err(SolidError::invalid_input("test", "no face"))
        }
        fn face_point_classify_uv(
            &mut self,
            _k: &Kernel,
            _f: TestHandle,
            _uv: crate::math::Point2,
            _tol: f64,
        ) -> Result<PointClassType> {
            Err(SolidError::invalid_input("test", "no face"))
        }
        fn set_face_uv_domain(
            &mut self,
            _f: TestHandle,
            _d: crate::geom::extent2d::Extent2d,
        ) -> Option<()> {
            None
        }
        fn face_surface(&self, _f: TestHandle) -> Option<Option<TestHandle>> {
            None
        }
        fn edge_edgeuse_of_face(
            &self,
            _e: TestHandle,
            _f: TestHandle,
        ) -> Result<Option<TestHandle>> {
            Ok(None)
        }
        fn edge_is_connected_to_face(&self, _e: TestHandle, _f: TestHandle) -> Result<bool> {
            Ok(false)
        }
        fn insert_curve(&mut self, curve: Curve) -> Option<TestHandle> {
            self.curves.push(curve);
            Some(TestHandle(self.curves.len() - 1, ClassObjectKind::Curve))
        }
        fn vertex_common_edges(&self, _v1: TestHandle, _v2: TestHandle) -> Result<Vec<TestHandle>> {
            Ok(Vec::new())
        }
        fn brep_squeeze_edge(
            &mut self,
            _k: &mut Kernel,
            _b: TestHandle,
            _e: TestHandle,
            _s: TestHandle,
        ) -> Result<()> {
            Err(SolidError::invalid_input("test", "unimplemented"))
        }
        fn face_curve_on_classify(
            &self,
            _k: &Kernel,
            _f: TestHandle,
            _do_pt: bool,
            _cc: &mut CurveClassification<TestHandle>,
        ) -> Result<bool> {
            Ok(false)
        }
        fn brep_point_3d_classify(
            &mut self,
            _k: &Kernel,
            _b: TestHandle,
            point: Point3,
            tolerance: f64,
            _boundary: bool,
        ) -> Result<PointClassification<TestHandle>> {
            let idx = self.points.len();
            self.points.push(point);
            let v = TestHandle(idx, ClassObjectKind::Vertex);
            let mut pc = PointClassification::new(tolerance);
            pc.set_class_object(PointClassType::Vertex, Some(v));
            Ok(pc)
        }
        fn brep_make_edge_in_face(
            &mut self,
            _k: &Kernel,
            _b: TestHandle,
            _f: TestHandle,
            _s: TestHandle,
            _e: TestHandle,
            _c: Curve,
            _uv: Option<Curve>,
            _ivl: crate::geom::extent1d::Extent1d,
            _o: OrientType,
            _tol: f64,
        ) -> Result<(Option<TestHandle>, Option<TestHandle>, Option<TestHandle>)> {
            Err(SolidError::invalid_input("test", "unimplemented"))
        }
        fn edgeuse_evaluate_binormal(
            &mut self,
            _k: &Kernel,
            _eu: TestHandle,
            _t: f64,
        ) -> Result<crate::math::Vec3> {
            Err(SolidError::invalid_input("test", "unimplemented"))
        }
    }

    fn add_line_proto_edge(
        k: &Kernel,
        brep: &mut MiniProtoBrep,
        mgr: &mut ProtoTopologyManager<TestHandle>,
        p0: Point3,
        p1: Point3,
        start_pv: Option<ProtoVertexId>,
        end_pv: Option<ProtoVertexId>,
        face_idx: usize,
    ) -> ProtoEdgeId {
        let line = crate::curve::line::Line::create_line_segment(3, p0, p1, None).unwrap();
        let curve = Curve::from(line);
        let ivl = curve.natural_interval();
        let ch = brep.insert_curve(curve).unwrap();
        let sv = if let Some(v) = start_pv {
            v
        } else {
            let v = mgr.new_proto_vertex(p0, 1e-5).unwrap();
            mgr.add_proto_vertex(v);
            v
        };
        let ev = if let Some(v) = end_pv {
            v
        } else {
            let v = mgr.new_proto_vertex(p1, 1e-5).unwrap();
            mgr.add_proto_vertex(v);
            v
        };
        let pe = mgr.new_proto_edge(k, Some(sv), Some(ev), ivl).unwrap();
        let ed = mgr
            .insert_edge_definition(crate::topology::proto_topology::EdgeDefinition::new(
                Some(ch),
                ivl,
                TestHandle(face_idx, ClassObjectKind::Face),
                TestHandle(face_idx + 1000, ClassObjectKind::Face),
                1e-5,
                None,
                None,
                Some(pe),
            ))
            .unwrap();
        mgr.add_edge_definition(k, brep, pe, ed).unwrap();
        mgr.add_proto_edge(pe);
        mgr.proto_vertex_mut(sv).unwrap().add_proto_edge(pe);
        mgr.proto_vertex_mut(ev).unwrap().add_proto_edge(pe);
        pe
    }

    #[test]
    fn split_proto_edge_pairs_spatial_matches_naive_including_shared_pv_fold_and_splits() {
        let k = Kernel::default();
        let dummy = TestHandle(0, ClassObjectKind::Other);
        let empty = crate::topology::Brep::new();
        let mut mgr_spatial = ProtoTopologyManager::new(
            &k,
            (dummy, &empty),
            (dummy, &empty),
            dummy,
            1e-5,
            1e-3,
            -1.0,
        )
        .unwrap();
        let mut brep_spatial = MiniProtoBrep::default();

        // 20 spaced horizontal lines (exceeding PE_SPATIAL_THRESHOLD = 16).
        for i in 0..20usize {
            let y = i as f64 * 10.0;
            add_line_proto_edge(
                &k,
                &mut brep_spatial,
                &mut mgr_spatial,
                Point3::new(0.0, y, 0.0),
                Point3::new(10.0, y, 0.0),
                None,
                None,
                i,
            );
        }
        // Two crossing vertical lines intersecting y = 0, 10, 20, 30 -> multiple splits & children.
        add_line_proto_edge(
            &k,
            &mut brep_spatial,
            &mut mgr_spatial,
            Point3::new(3.0, -1.0, 0.0),
            Point3::new(3.0, 35.0, 0.0),
            None,
            None,
            100,
        );
        add_line_proto_edge(
            &k,
            &mut brep_spatial,
            &mut mgr_spatial,
            Point3::new(7.0, -1.0, 0.0),
            Point3::new(7.0, 35.0, 0.0),
            None,
            None,
            101,
        );
        // Shared-PV folded copy: two lines leaving `shared_pv` along +X (one a copy of half the other).
        let shared_pv = mgr_spatial
            .new_proto_vertex(Point3::new(300.0, 0.0, 0.0), 1e-5)
            .unwrap();
        mgr_spatial.add_proto_vertex(shared_pv);
        add_line_proto_edge(
            &k,
            &mut brep_spatial,
            &mut mgr_spatial,
            Point3::new(300.0, 0.0, 0.0),
            Point3::new(310.0, 0.0, 0.0),
            Some(shared_pv),
            None,
            200,
        );
        add_line_proto_edge(
            &k,
            &mut brep_spatial,
            &mut mgr_spatial,
            Point3::new(300.0, 0.0, 0.0),
            Point3::new(305.0, 0.0, 0.0),
            Some(shared_pv),
            None,
            201,
        );
        assert!(mgr_spatial.proto_edges().len() > PE_SPATIAL_THRESHOLD);

        let mut mgr_naive = mgr_spatial.clone();
        let mut brep_naive = brep_spatial.clone();

        k.work_counters.reset();
        let (del_spatial, _) =
            split_proto_edge_pairs(&k, &mut brep_spatial, &mut mgr_spatial).unwrap();
        let xsects_spatial = k.work_counters.proto_edge_intersections();

        // Naive O(N^2) reference loop.
        k.work_counters.reset();
        let mut del_naive = Vec::new();
        let mut ii = 0usize;
        while ii < mgr_naive.proto_edges().len() {
            let pe1 = mgr_naive.proto_edges()[ii];
            let mut jj = ii + 1;
            while jj < mgr_naive.proto_edges().len() {
                if mgr_naive.proto_edge(pe1).is_none() {
                    break;
                }
                let pe2 = mgr_naive.proto_edges()[jj];
                let d = mgr_naive
                    .split_intersecting_proto_edges(&k, &mut brep_naive, pe1, pe2)
                    .unwrap();
                del_naive.extend(d);
                if mgr_naive.proto_edge(pe1).is_none() {
                    break;
                }
                if mgr_naive.proto_edge(pe2).is_some() {
                    jj += 1;
                }
            }
            if mgr_naive.proto_edge(pe1).is_some() {
                ii += 1;
            }
        }
        let xsects_naive = k.work_counters.proto_edge_intersections();

        assert_eq!(xsects_spatial, xsects_naive);
        assert_eq!(del_spatial.len(), del_naive.len());
        assert_eq!(
            mgr_spatial.proto_edges().len(),
            mgr_naive.proto_edges().len()
        );
        assert_eq!(
            mgr_spatial.proto_vertices().len(),
            mgr_naive.proto_vertices().len()
        );
        let summary = |m: &ProtoTopologyManager<TestHandle>| -> Vec<_> {
            m.proto_edges()
                .iter()
                .map(|&pe| {
                    let e = m.proto_edge(pe).unwrap();
                    let iv = e.xsect_interval();
                    (
                        pe,
                        e.start_proto_vertex(),
                        e.end_proto_vertex(),
                        iv.min().to_bits(),
                        iv.max().to_bits(),
                    )
                })
                .collect()
        };
        assert_eq!(summary(&mgr_spatial), summary(&mgr_naive));
    }

    #[test]
    fn remove_coincident_proto_vertices_hoists_edged_and_prunes_edgeless() {
        let k = Kernel::default();
        let dummy = TestHandle(0, ClassObjectKind::Other);
        let empty = crate::topology::Brep::new();
        let mut mgr_fast = ProtoTopologyManager::new(
            &k,
            (dummy, &empty),
            (dummy, &empty),
            dummy,
            1e-5,
            1e-3,
            -1.0,
        )
        .unwrap();
        let mut brep = MiniProtoBrep::default();

        // 24 spaced PEs (exceeding PE_SPATIAL_THRESHOLD = 16) with 48 edged end PVs.
        for i in 0..24usize {
            let y = i as f64 * 10.0;
            add_line_proto_edge(
                &k,
                &mut brep,
                &mut mgr_fast,
                Point3::new(0.0, y, 0.0),
                Point3::new(10.0, y, 0.0),
                None,
                None,
                i,
            );
        }
        // Two edge-less PVs lying on PE 3 (y=30) and PE 19 (y=190): must be removed.
        let on_pe3 = mgr_fast
            .new_proto_vertex(Point3::new(5.0, 30.0, 0.0), 1e-5)
            .unwrap();
        let on_pe19 = mgr_fast
            .new_proto_vertex(Point3::new(2.5, 190.0, 0.0), 1e-5)
            .unwrap();
        // Two distant finite edge-less PVs: must stay with 0 point solves.
        let far_a = mgr_fast
            .new_proto_vertex(Point3::new(500.0, 500.0, 0.0), 1e-5)
            .unwrap();
        let far_b = mgr_fast
            .new_proto_vertex(Point3::new(-200.0, 50.0, 0.0), 1e-5)
            .unwrap();
        for pv in [on_pe3, on_pe19, far_a, far_b] {
            mgr_fast.add_proto_vertex(pv);
        }
        let mut mgr_naive = mgr_fast.clone();

        k.work_counters.reset();
        remove_coincident_proto_vertices(&k, &brep, &mut mgr_fast, &PeBoxCache::new()).unwrap();
        let fast_solves = k.work_counters.proto_vertex_point_solves();

        // Naive O(V * E) reference.
        let pes = mgr_naive.proto_edges().to_vec();
        let mut ii = mgr_naive.proto_vertices().len();
        while ii > 0 {
            let pv = mgr_naive.proto_vertices()[ii - 1];
            for &pe in &pes {
                let removed = ignore_soft(
                    mgr_naive.remove_coincident_no_edge_proto_vertex(&k, &brep, pe, pv),
                )
                .unwrap()
                .unwrap_or(false);
                if removed {
                    break;
                }
            }
            ii -= 1;
        }

        assert_eq!(mgr_fast.proto_vertices(), mgr_naive.proto_vertices());
        assert!(!mgr_fast.proto_vertices().contains(&on_pe3));
        assert!(!mgr_fast.proto_vertices().contains(&on_pe19));
        assert!(mgr_fast.proto_vertices().contains(&far_a));
        assert!(mgr_fast.proto_vertices().contains(&far_b));
        // Only the 2 coincident edge-less PVs hit a candidate PE box (0 solves for all 48 edged
        // PVs and 0 solves for both distant edge-less PVs).
        assert_eq!(fast_solves, 2);

        // Non-finite edge-less PV falls back to the full PE list and matches naive behavior
        // identically without panicking.
        let nan_pv_fast = mgr_fast
            .new_proto_vertex(Point3::new(f64::NAN, 0.0, 0.0), 1e-5)
            .unwrap();
        mgr_fast.add_proto_vertex(nan_pv_fast);
        let mut mgr_nan_naive = mgr_fast.clone();
        remove_coincident_proto_vertices(&k, &brep, &mut mgr_fast, &PeBoxCache::new()).unwrap();
        let pes_nan = mgr_nan_naive.proto_edges().to_vec();
        let mut jj = mgr_nan_naive.proto_vertices().len();
        while jj > 0 {
            let pv = mgr_nan_naive.proto_vertices()[jj - 1];
            for &pe in &pes_nan {
                let removed = ignore_soft(
                    mgr_nan_naive.remove_coincident_no_edge_proto_vertex(&k, &brep, pe, pv),
                )
                .unwrap()
                .unwrap_or(false);
                if removed {
                    break;
                }
            }
            jj -= 1;
        }
        assert_eq!(mgr_fast.proto_vertices(), mgr_nan_naive.proto_vertices());

        // Cancelled kernel must propagate `Cancelled` immediately (not discard the stop and
        // fall back to scanning or removing vertices).
        let mut k_cancel = Kernel::default();
        let cancel = crate::kernel::CancelToken::new();
        cancel.cancel();
        k_cancel.set_cancel_token(cancel);
        assert!(matches!(
            remove_coincident_proto_vertices(&k_cancel, &brep, &mut mgr_fast, &PeBoxCache::new()),
            Err(SolidError::Cancelled { .. })
        ));
    }
}
