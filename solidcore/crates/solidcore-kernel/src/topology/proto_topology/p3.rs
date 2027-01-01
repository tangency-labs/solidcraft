//! Proto topology, part 3: finding or creating proto vertices and edges from point
//! and curve classifications, splitting proto edges and their definitions, gluing
//! coincident B-rep vertices, and replacing overlapping proto-edge groups.
//!
//! Upstream: `source/SMLib/src/SmProtoTopology.cpp`, `source/SMLib/inc/SmProtoTopology.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`ProtoTopologyManager::find_or_create_proto_vertex_pcs`] | `SmProtoTopologyManager::FindOrCreateProtoVertex(PC, PC, ..)` |
//! | [`ProtoTopologyManager::find_or_create_proto_edge`] | `SmProtoTopologyManager::FindOrCreateProtoEdge` |
//! | [`ProtoTopologyManager::find_or_create_needed_proto_edge`] | `SmProtoTopologyManager::FindOrCreateProtoEdge`, a failed step passed on (#18927) |
//! | [`ProtoTopologyManager::edge_definition_split`] | `SmEdgeDefinition::Split` |
//! | [`ProtoTopologyManager::proto_edge_split`] | `SmProtoEdge::Split` |
//! | [`ProtoTopologyManager::split_intersecting_proto_edges`] | `SmProtoTopologyManager::SplitIntersectingProtoEdges` |
//! | [`ProtoTopologyManager::glue_coincident_brep_vertices`] | `SmProtoTopologyManager::GlueCoincidentBrepVertices` |
//! | [`ProtoTopologyManager::resolve_overlapping_proto_edges`] | `SmProtoTopologyManager::ResolveOverlappingProtoEdges` |
//!
//! Deviations:
//! - **Consistent corner gluing**: the usual gluing runs first. After a complete Boolean
//!   refusal, a later reading can keep corners apart only with distinct parallel wall
//!   supports. Alongside boundaries on a common face require their far corners to be
//!   joined too; dependencies are resolved together. Nearby crossings alone prove no
//!   wall and cannot authorize separation (tangency-labs/solidcraft#39970).
//! - **Vertices placed by their best certified edge crossing** (not upstream, WR-410,
//!   tangency-labs/solidcore#1059, the default since its flag was retired;
//!   the SolidCraft fork's `FindOrCreateProtoEdge` change): after each end's proto vertex,
//!   [`ProtoTopologyManager::add_crossing`] with the angle at which the face pair's curve
//!   crosses the edge its end lies on (`crossing_sine`) and that curve. A later crossing
//!   with a smaller misplacement bound (gap over sine) moves the vertex only where a
//!   certified bound proves the edge stretch it moves along stays within tolerance of the
//!   other object and of the first crossing's curve; otherwise the first placement stays.
//! - **One proto vertex per crossing of an edge with a face** (not upstream, #17595). A face
//!   pair's curve ends where its own face's surface meets the other face, so the two faces at
//!   an edge with a loose tolerance give two points on that edge where it crosses a face of
//!   the other B-rep, up to tolerance / sin φ apart along it (φ the angle between the edge
//!   and the face, whatever the angle at which the curves meet the edge). The proto vertex's
//!   ball cannot take both in: the capture distance stays below half the smallest distance
//!   between two vertices of either operand, so that no ball reaches two distinct vertices
//!   (`intersect_insert_relate`), and the two points lie farther apart than vertices the
//!   body keeps distinct (0.057 on an edge of tolerance 4.0e-3 crossed at 1.3° to 1.8°; the
//!   intersection loop stayed open between them). So `FindOrCreateProtoVertex`'s lookup
//!   ([`ProtoTopologyManager::find_proto_vertex_holding`]) holds a point in a proto vertex by
//!   its ball (here: the rule of "One point or two", `docs/booleans.md`) or by its crossing: a
//!   definition on the same edge and face, with the edge between that definition's parameter and
//!   the point's proved inside the band that puts a point of the face on the edge
//!   ([`edge_piece_in_face_band`]). The band is the zone of what was classified with the edge's
//!   zone, or with the gap at which either point was taken to be on the edge where that is wider,
//!   up to the most a local tolerance may be (`LOCAL_TOLERANCE_RATIO`). Within the band the edge
//!   lies in the face, and where on that piece it passes through is not determined. An edge tangent
//!   to the face at either point (`COINCIDENT_TANGENT_SINE`, the coincidence check's angle) runs in
//!   the face there: those two points are the ends of a stretch the edge and the face share and
//!   stay two, unless they are as near as those of a crossing at that angle and the edge leaves the
//!   band on opposite sides of the face just past them.
//! - **An edge lying in a face, off it by more than the system zone tolerance** (not
//!   upstream, #17527). Two face pairs at an edge of one B-rep that lies within its tolerance
//!   of a face of the other (a revolved tool's rim in a hole's wall, its axis 1.2e-5 off the
//!   hole's) each give their own curve along the edge, and the proto edges of the two overlap.
//!   `ResolveOverlappingProtoEdges` replaces such a group with the edge's curve classified
//!   against the face. Upstream classifies it within the manager's tolerance (half the zone
//!   tolerance), where the edge lies in the face nowhere: the group was deleted and nothing
//!   replaced it, and the loop stayed open. Here the curve is classified within the edge's own
//!   tolerance where that is the larger, as the face pairs classified it, and the group takes in
//!   every other proto edge all of whose definitions come from the same edge and face
//!   ([`ProtoTopologyManager::absorb_pieces_of_edge_in_face`]): the replacement holds every
//!   piece of the edge in the face, so a piece left out was imprinted twice and related to one
//!   edge of the other B-rep twice ("another entity is already related to the other one").
//! - **Removed proto edges** (SolidCraft fix, tangency-labs/smlib 93efd6d, UB-239).
//!   Upstream's `SplitIntersectingProtoEdges` deletes the combined-away proto edge while
//!   other proto edges (overlap lists) still name it (`CombineProtoEdge` hands its
//!   proto faces to the survivor), and later passes read it after the free. Here every
//!   reference to it is dropped before the delete ([`ProtoTopologyManager::forget_proto_edge`],
//!   part 1), here and in `ResolveOverlappingProtoEdges`. The fork does that inside
//!   `RemoveProtoEdge`; the port does it at these library deletes, so unlisting or
//!   deleting a proto edge on its own (the difftest's script ops) stays upstream's.
//!   Without it, the stale id names a deleted slot and the later passes fail with
//!   `InvalidInput`.
//! - **UB-241 in `GlueCoincidentBrepVertices`** (SolidCraft fix, tangency-labs/smlib
//!   da8d05e): use-after-free in `GlueCoincidentBrepVertices` on the `GlueVertices`
//!   path; the port stops before that call. The delete branch is defined and runs as
//!   upstream.
//! - **B-rep access.** Topology objects are the caller's handles `O`, as in
//!   [`p1`](super::p1). What these functions read from vertices and edges, and the
//!   store new curves go to, is [`ProtoBrep`] (of `topology.proto_topology_p2`, which
//!   gained `vertex_common_edges` and `face_curve_on_classify` (`SmFace::CurveOnClassify(TRUE, cc)`, implemented by the
//!   B-rep owner with `query::face::p2::curve_on_classify`) for these functions; `vertex_point`, `edge_faces` and `edge_other_vertex` are
//!   those of its supertrait [`ProtoTopology`](super::p1::proto::ProtoTopology)), which the owner of the B-reps implements. `SmTol::GetZoneTol3d` of a vertex is
//!   [`ProtoBrep::topology_tolerance`]; `SmTol::GetXSectTol3d(v1, v2)` is the
//!   sum of the two.
//! - **B-rep edits**: `SmBrep::SqueezeEdge` of `GetWhichBrep(which)` is
//!   [`ProtoBrep::brep_squeeze_edge`] (the owner of the B-reps calls
//!   `topology::brep::p3::squeeze_edge`), so
//!   [`ProtoTopologyManager::glue_coincident_brep_vertices`] takes `&mut Kernel` and
//!   the B-reps mutably.
//! - **Callees of other units** go through traits the B-reps' owner implements:
//!   `SmBrep::DeleteEdge` (`topology.brep_p4`) through [`BrepGlue::delete_edge`],
//!   `SmBrep::Point3DClassify` goes through [`ProtoBrep::brep_point_3d_classify`],
//!   which the B-reps' owner implements. `SmBrep::GlueVertices`
//!   goes through [`BrepGlue`], which the B-reps' owner implements with
//!   `topology::brep::p5` (so [`ProtoTopologyManager::glue_coincident_brep_vertices`]
//!   takes the kernel and the B-reps mutably).
//!   The intersector's `GetOtherMate` /
//!   `RemoveRelationship` are reached through [`Mates`] (ported in
//!   `boolean.topology_intersector_p1` / `_p2`; [`NoMates`] for no intersector maps). The
//!   `SmCurveClassification` constructor is part 4's ([`CurveClassification::with_curve`]). `ExtractGeometry` calls part 5 and
//!   currently reaches part 6's `Homogenize` dependency. The code
//!   after a stub is ported in full. The callees of `topology.proto_topology_p2` are
//!   its methods on [`ProtoTopologyManager`].
//! - **Deleted curves.** Functions that delete curves (through `Destruct` or the
//!   destructors) return the handles deleted, as in [`p1`](super::p1).
//! - **Undefined behaviour upstream** (dereferencing a null or deleted object, indexing
//!   an empty face array) is [`SolidError::InvalidInput`].
//! - **Out-params** become return values: the created flags and new objects of the
//!   find-or-create and split functions.
//! - `FindOrCreateProtoEdge` reads the topology intersector's `GetThisApproxTol3d`,
//!   passed as a value (`ti_approx_tol_3d`).
//! - A failing `eRet` of `GlueCoincidentBrepVertices` is returned as the error (the
//!   curves deleted before it are not reported).
//! - When `CreateProtoEdge` fails at `NER(pBrep1Topo)`, upstream returns the already
//!   allocated `rpNewPE` through the out-parameter; the port returns its error there,
//!   which `FindOrCreateProtoEdge` turns into no edge, or passes on for a needed edge.
//! - **Needed edges** (not upstream, #18927): `FindOrCreateProtoEdge` drops the statuses of
//!   its end proto vertices and of `CreateProtoEdge`, leaving the interval without its edge.
//!   [`ProtoTopologyManager::find_or_create_needed_proto_edge`], used where the result needs
//!   the edge (an overlap group's replacement, the Boolean's face-pair intervals), passes
//!   that failure on; geometric quits still make no edge.
//! - The `SM_DEBUG_CODE` blocks are not ported.
//! - **Circles in contact** (not upstream): `FindOrCreateProtoVertex(PC, PC)` with no curve
//!   takes a point classified onto an edge of each B-rep, where the two edges are circles in
//!   one plane that touch by the contact rule (`circle_coplanar_circle_intersect_in_contact`
//!   at `contact_tol_3d`), for their touching point (`touch_of_edges`): the surface
//!   intersection met their lens at its two crossings, which became vertices beside the
//!   touch (docs/booleans.md §6). Not upstream either (#15049): a circle edge and a line edge
//!   in its plane, the line a hair inside it (`line_touch`), or the two meeting at one point
//!   that lies beside the classified point within the band where both edges lie within the
//!   tolerance of each other (`meeting_beside`), give that one point.
//! - **Vertex identity** (not upstream): `FindOrCreateProtoVertex(PC, PC)` makes no proto
//!   vertex for two classifications onto vertices farther apart than the intersection
//!   tolerance of the two (a distance upstream's `sm_FindPositionFromPCs` only reports and
//!   then covers by the new proto vertex's tolerance).
//! - **Recursion.** None.
//! - **Upper split child's interval** (WR-101): upstream's `SmProtoEdge::Split` sets
//!   the upper child's interval from this edge's interval after clamping it, so the upper
//!   child gets `[dT, dT]` instead of `[dT, old_max]`. The port's upper child keeps
//!   `[dT, old_max]`; the lower child is `[old_min, dT]`.
//! - **HANG-51.** `ResolveOverlappingProtoEdges` does not advance its index after it
//!   replaces an overlapping proto edge group, and a replacement can form a new group
//!   at the same index forever (`Solids/extrusion_old.smb`, rounded solid outset 2.5:
//!   a two-edge group re-formed thousands of times; the C++ hangs too). The port fails
//!   with `InvalidInput` once it has replaced more than [`MAX_OVERLAP_GROUPS_BASE`] +
//!   [`OVERLAP_GROUPS_PER_PROTO_EDGE`] x (proto edges at entry) groups in one call.
//!   The topology intersector's caller propagates it (it ignores only soft statuses).
//!   Across the difftest cases of the boolean, merge, topology intersector, proto
//!   topology, offset and fillet intersector units, four calls replace a group, one
//!   each.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::curve::p2::Curve;
use crate::curve::curve::p6::is_measurable_box;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::CurveKind;
use crate::error::boolean::BooleanFailure;
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Failure, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{ObjectKind, SolutionObject, SolutionType};
use crate::geom::tol::{
    coincidence_reach_3d, coincidence_tol_3d, contact_tol_3d, xsect_tol_3d_from_zones, zone_tol3d,
};
use crate::intersect::curve_class::p3::curve_runs_along_strictly;
use crate::intersect::curve_class::p5::ExtractOptions;
use crate::intersect::curve_class::{ClassificationInit, CurveClassification, CurveInterval};
use crate::intersect::point_class::{
    periodic_trim_witness, ClassGeometry, ClassObject, ClassObjectKind, PointClassType,
    PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{max2, min2, Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::knots::Side;
use crate::query::face::p2 as face_p2;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::p6::COINCIDENT_TANGENT_SINE;
use crate::surface::surface::SurfaceKind;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge as topo_edge, vertex as topo_vertex, VertexId};

use super::p1::proto::{are_connected, can_imprint, find_position_from_pcs, topo_dimension};
use super::p1::DeclaredContact;
use super::p1::{
    EdgeDefId, ProtoEdgeId, ProtoFaceId, ProtoTopologyManager, ProtoVertexId, VertexDefId,
};
use super::p2::ProtoBrep;

const OP: &str = "topology::proto_topology::p3";
/// Pieces a B-spline curve is halved into at most to prove that a stretch of it only cuts off a
/// corner ([`crosses_edges_clear`]): the stretch is a few tolerances long, so few settle it.
const CORNER_STRETCH_PIECES: usize = 64;
const OP_RESOLVE_OVERLAPPING: &str =
    "topology::proto_topology::p3::resolve_overlapping_proto_edges";
/// Overlapping proto edge groups one
/// [`ProtoTopologyManager::resolve_overlapping_proto_edges`] may replace beyond
/// [`OVERLAP_GROUPS_PER_PROTO_EDGE`] per proto edge it starts with (not upstream; see
/// the module deviations, HANG-51).
pub const MAX_OVERLAP_GROUPS_BASE: usize = 64;

/// Overlapping proto edge groups one
/// [`ProtoTopologyManager::resolve_overlapping_proto_edges`] may replace per proto edge
/// it starts with, on top of [`MAX_OVERLAP_GROUPS_BASE`] (each group holds at least two
/// proto edges, so a call that does not cycle replaces groups in proportion to its
/// proto edges).
pub const OVERLAP_GROUPS_PER_PROTO_EDGE: usize = 4;
const OP_ED_SPLIT: &str = "topology::proto_topology::p3::edge_definition_split";
const OP_SPLIT_INT: &str = "topology::proto_topology::p3::split_intersecting_proto_edges";

/// The handle the curve intersections name (only the solution values are used).
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurveHandle(Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }

    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// A dereference of a null pointer or a deleted object upstream (undefined behaviour).
const fn dangling(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// The outcome of a status upstream ignores: the value, `None` for a failure other than
/// the errors that cannot be ignored here (unported callees, undefined behaviour).
fn ignore_soft<T>(r: Result<T>) -> Result<Option<T>> {
    Ok(split_soft(r)?.ok())
}

/// [`ignore_soft`] that keeps the status it would ignore: the errors that cannot be
/// ignored propagate, any other comes back as the inner `Err`.
fn split_soft<T>(r: Result<T>) -> Result<core::result::Result<T, SolidError>> {
    match r {
        Ok(v) => Ok(Ok(v)),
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

/// `SM_CAST_PTR(<kind>, obj)` for a topology kind.
fn as_kind<O: ClassObject>(o: Option<O>, kind: ClassObjectKind) -> Option<O> {
    o.filter(|o| o.class_kind() == kind)
}

/// `SM_CAST_PTR(SmTopology, obj)`.
fn as_topology<O: ClassObject>(o: Option<O>) -> Option<O> {
    o.filter(|o| {
        matches!(
            o.class_kind(),
            ClassObjectKind::Vertex
                | ClassObjectKind::Edge
                | ClassObjectKind::Face
                | ClassObjectKind::Loop
                | ClassObjectKind::Region
                | ClassObjectKind::Vertexuse
                | ClassObjectKind::Edgeuse
                | ClassObjectKind::Faceuse
                | ClassObjectKind::Loopuse
        )
    })
}

/// The curve behind `o` (a `NULL` dereference upstream for none).
fn curve_of<O: Copy>(geometry: &impl ClassGeometry<O>, o: Option<O>) -> Result<&Curve> {
    o.and_then(|o| geometry.curve(o))
        .ok_or(dangling("curve handle is null or unknown"))
}

/// A provably enclosing axis-aligned bounding box of `curve` over `dom`, or `None` when
/// the curve kind has no certified box or the box is undefined/non-finite (not upstream).
fn curve_conservative_box(k: &Kernel, curve: &Curve, dom: &Extent1d) -> Result<Option<Extent3d>> {
    let Some(Some(b)) = ignore_soft(curve.certified_bounding_box(k, dom))? else {
        return Ok(None);
    };
    let finite = |p: Point3| p.x.is_finite() && p.y.is_finite() && p.z.is_finite();
    if b.is_defined() && !b.has_negative_volume() && finite(b.min()) && finite(b.max()) {
        Ok(Some(b))
    } else {
        Ok(None)
    }
}

/// `FindOrCreateProtoEdge`'s quits once both end proto vertices are made: the interval's
/// middle does not classify to imprintable topology in both B-reps, or classifies to a
/// vertex in either (the source faces meet at a single vertex), or the interval is
/// degenerate within `tol` ([B488]). Not upstream (#29866): or the whole interval lies on a
/// pole of either face ([`CurveClassification::lies_on_pole`]), so the faces meet at that
/// one vertex too. Such an interval makes no proto edge. Not upstream
/// (tangency-labs/solidcore#3700): one that crosses a face from one edge to another makes its proto
/// edge however short it is ([`CurveInterval::crosses_a_face`]).
fn interval_makes_no_edge<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    tol: f64,
    [classification1, classification2]: [&CurveClassification<O>; 2],
    ci1: &CurveInterval<O>,
    ci2: &CurveInterval<O>,
) -> Result<bool> {
    if !can_imprint(ci1.mid.point_class()) || !can_imprint(ci2.mid.point_class()) {
        return Ok(true);
    }
    if ci1.mid.point_class() == PointClassType::Vertex
        || ci2.mid.point_class() == PointClassType::Vertex
    {
        return Ok(true);
    }
    let crosses = ci1.crosses_a_face() || ci2.crosses_a_face();
    let curve = curve_of(geometry, classification1.curve())?;
    Ok(
        !crosses && curve.is_degenerate(k, tol, Some(&ci1.interval))?
            || classification1.lies_on_pole(k, geometry, ci1)?
            || classification2.lies_on_pole(k, geometry, ci2)?,
    )
}

// ---- callees not ported yet ----------------------------------------------------------

/// `SmCurveClassification(pCurve, interval, NULL, tol)` (the remaining arguments default:
/// no interval storage, the curve not owned and current, no surfaces).
fn new_curve_classification<O: ClassObject>(
    k: &Kernel,
    curve: O,
    interval: Extent1d,
    tol: f64,
) -> Result<CurveClassification<O>> {
    CurveClassification::with_curve(
        k,
        &ClassificationInit {
            curve: Some(curve),
            interval,
            uv_curve: None,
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

/// The B-rep edit [`ProtoTopologyManager::glue_coincident_brep_vertices`] (and the
/// topology intersector) make on the B-reps behind the handles, implemented by their
/// owner with the mutable arenas (`topology::brep::p5`).
pub trait BrepGlue<O> {
    /// `SmBrep::GlueVertices(pV1, pV2, pOptWireEdgesInBrep)` of `brep`;
    /// `opt_wire_edges_in_brep` is `pOptWireEdgesInBrep` (`NULL` by default: every
    /// shell edge is checked).
    ///
    /// # Errors
    ///
    /// Those of `topology::brep::p5::glue_vertices`; [`SolidError::InvalidInput`] for
    /// handles that name no vertex (or edge) of `brep`.
    fn glue_vertices(
        &mut self,
        k: &mut Kernel,
        brep: O,
        v1: O,
        v2: O,
        opt_wire_edges_in_brep: Option<&[O]>,
    ) -> Result<()>;
    /// `SmBrep::DeleteEdge(pEdge)` of `brep` (`pOptSurfaceToKeep = NULL`;
    /// `topology::brep::p4::delete_edge`).
    ///
    /// # Errors
    ///
    /// Those of `topology::brep::p4::delete_edge`; [`SolidError::InvalidInput`] for a
    /// handle that names no edge of `brep`.
    fn delete_edge(&mut self, k: &mut Kernel, brep: O, edge: O) -> Result<()>;

    /// Not upstream (tangency-labs/solidcraft#37090): remove a degenerate closed pinch
    /// edge from its loops without merging adjacent faces or deleting its vertex
    /// (`topology::brep::p3::collapse_closed_edge`).
    ///
    /// # Errors
    ///
    /// Those of `topology::brep::p3::collapse_closed_edge`.
    fn collapse_closed_edge(&mut self, k: &mut Kernel, brep: O, edge: O) -> Result<()>;
}

/// What the manager's topology intersector (`m_pTI`) provides to
/// [`ProtoTopologyManager::glue_coincident_brep_vertices`]: `GetOtherMate` and
/// `RemoveRelationship` (implemented by
/// `boolean::topology_intersector::p2::MapMates` over the intersector's maps).
pub trait Mates<O> {
    /// `SmTopologyIntersector::GetOtherMate(pBrepEntity)`.
    fn other_mate(&self, brep_entity: O) -> Option<O>;
    /// `SmTopologyIntersector::RemoveRelationship(pBrepEntity, pOtherEntity)`.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the two are not a mated pair.
    fn remove_relationship(&mut self, brep_entity: O, other_entity: O) -> Result<()>;
}

/// An intersector without relationships: no object has a mate.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoMates;

impl<O> Mates<O> for NoMates {
    fn other_mate(&self, _brep_entity: O) -> Option<O> {
        None
    }

    fn remove_relationship(&mut self, _brep_entity: O, _other_entity: O) -> Result<()> {
        Err(SolidError::topology(
            "topology::proto_topology::p3::remove_relationship",
            TopologyFailure::NotAMatedPair,
        ))
    }
}

// ---- the manager's members ------------------------------------------------------------

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// `SmProtoTopologyManager::FindOrCreateProtoVertex(rPC1, rPC2, rpNewPV,
    /// pbWasCreated)`: the proto vertex for a point two classifications agree on
    /// (found within the tolerance, else created) and whether it was created. `None`
    /// when either classification cannot be imprinted, and (not upstream) when both
    /// classify onto vertices farther apart than the two vertices' intersection
    /// tolerance.
    ///
    /// # Errors
    ///
    /// Those of `FindProtoVertex`, `CreateProtoVertex` and the vertices' points and
    /// zone tolerances; [`SolidError::Unported`]
    /// for the callees listed in the module header.
    pub fn find_or_create_proto_vertex_pcs(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pc1: &mut PointClassification<O>,
        pc2: &mut PointClassification<O>,
    ) -> Result<(Option<ProtoVertexId>, bool)> {
        self.find_or_create_proto_vertex_crossing(k, geometry, pc1, pc2, None, [false; 2])
    }

    /// [`ProtoTopologyManager::find_or_create_proto_vertex_pcs`] for an end of a curve
    /// interval: `crossing` is the interval's curve and its parameter at that end. Not
    /// upstream: where the point lies on an edge, its uncertainty region reaches along the
    /// edge as far as the curve's crossing of the edge is known ([`crossing_region`]), and
    /// a proto vertex is found where the regions are not proved apart. With no `crossing`,
    /// two classifications onto edges are the crossing of those two edges; any other point
    /// is known to its tolerance alone. Not upstream (tangency-labs/solidcore#3339): `along`
    /// says, for `pc1` and `pc2`, whether the interval runs along the seam its end lies on
    /// ([`runs_along_seam`]): the curve does not cross that seam there, so it fixes no reach
    /// along it.
    ///
    /// # Errors
    ///
    /// As [`ProtoTopologyManager::find_or_create_proto_vertex_pcs`].
    pub fn find_or_create_proto_vertex_crossing(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pc1: &mut PointClassification<O>,
        pc2: &mut PointClassification<O>,
        crossing: Option<(O, f64)>,
        along: [bool; 2],
    ) -> Result<(Option<ProtoVertexId>, bool)> {
        let along = along.map(|along| if along { Along::Edge } else { Along::No });
        self.find_or_create_proto_vertex_crossing_in(
            k, geometry, pc1, pc2, crossing, None, None, along,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn find_or_create_proto_vertex_crossing_in(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pc1: &mut PointClassification<O>,
        pc2: &mut PointClassification<O>,
        crossing: Option<(O, f64)>,
        crossing_domain: Option<Extent1d>,
        stretch: Option<Extent1d>,
        along: [Along; 2],
    ) -> Result<(Option<ProtoVertexId>, bool)> {
        // Skip PtXSects that don't classify to Region, Face, Edge, or Vertex in both Breps
        if !can_imprint(pc1.point_class()) {
            return Ok((None, false));
        }
        if !can_imprint(pc2.point_class()) {
            return Ok((None, false));
        }

        // Not upstream (#15718): a point on one edge of a coincident line edge pair in each
        // B-rep is where two coincident pieces cross within their tolerance, no event: the
        // crossing of the two edges, or the end of a curve that runs along them, is known
        // along the pair no better than the tolerance over the sine of a small angle. The
        // end of a face pair's curve that crosses both edges at an enclosed clear angle
        // (`crosses_edges_clear`) is an event: a twisted face above one edge of the pair
        // passes through the plane of the other edge's face along that curve, and without
        // the vertex the curve makes no edge, the face is not split and takes one class on
        // both sides of it. This covers the curve as the surface intersection gave it, with
        // its end on the pair. With the two faces a little apart within the tolerance their
        // curve can turn and run along the pair without an end on it, and this rule does
        // not see it.
        if pc1.point_class() == PointClassType::Edge && pc2.point_class() == PointClassType::Edge {
            if let (Some(e1), Some(e2)) = (pc1.object(), pc2.object()) {
                if self.are_coincident_edges(e1, e2)
                    && !crosses_edges_clear(k, geometry, crossing, stretch, pc1, pc2)?
                {
                    return Ok((None, false));
                }
            }
        }

        // Not upstream: with no curve, two classifications onto edges are the crossing of
        // those two edges, and two coplanar circles a hair less than tangent cross nowhere
        // but touch at one point (docs/booleans.md §6, "Circles a hair less than tangent"):
        // a point the surface intersection found where their lens meets the other face, one
        // of the two crossings `2√(2δ r1 r2 / (r1 ± r2))` apart, is that touching point.
        // Not upstream (solidcraft#22787): the same holds where the curve is the edge one of
        // the two points lies on (a wire or lamina edge's own curve against the other B-rep,
        // `intersect_wire_lamina_edges`): the point is that edge's crossing of the other,
        // and two edges that overlap past touching by the contact rule touch there. The
        // touch a surface intersection placed beside a corner (`meeting_beside`) is no
        // reading of such a crossing: the edge's own curve fixed it.
        match crossing {
            None => touch_of_edges(k, geometry, pc1, pc2, true)?,
            Some((curve, _))
                if on_edge_curve(geometry, pc1, curve) || on_edge_curve(geometry, pc2, curve) =>
            {
                touch_of_edges(k, geometry, pc1, pc2, false)?;
            }
            Some(_) => {}
        }

        // sm_FindPositionFromPCs (status ignored upstream, the position staying SM_UNDEF
        // on failure; passed on as the fork does, bcc6f01)
        let found_position = find_position_from_pcs(k, geometry, pc1, pc2)?;
        // Not upstream: a proto vertex stands for one point, so it never relates two
        // vertices farther apart than their intersection tolerance (the bound upstream
        // only reports). Each classification lies within its own band of the curve's end,
        // so a crossing midway between two corners 2.8e-5 apart classifies onto both with
        // a band of 2e-5; relating them would merge two vertices that are not one. The
        // pair is not a common point: no proto vertex, as for a pair that cannot be
        // imprinted, and each body keeps its own vertex. Only vertices: their points are
        // fixed, so their distance is measured here whatever parameters the
        // classifications carry (`sm_FindPositionFromPCs`' deviation is 0 when one had
        // none at the start; it keeps upstream's meaning for the tolerances it feeds).
        // An edge's or a face's point is that of its parameters, which need not be
        // settled yet (overlapping edges are re-parametrised later by
        // `ResolveOverlappingProtoEdges`: a pair 18 mm apart there is one point), so
        // their distance proves no separation.
        if pc1.point_class() == PointClassType::Vertex
            && pc2.point_class() == PointClassType::Vertex
        {
            let tol = xsect_tol_3d_from_zones(
                k,
                pc1.obj_zone_tol_3d(k, geometry)?,
                pc2.obj_zone_tol_3d(k, geometry)?,
            );
            // (a vertex's point needs no parameters: copies marked as set read it even
            // when a caller unset them)
            let vertex_point = |pc: &PointClassification<O>| {
                let mut v = *pc;
                v.set_class_object(PointClassType::Vertex, pc.object());
                v.find_obj_point_3d(k, geometry)
            };
            let apart = vertex_point(pc1)?.distance(vertex_point(pc2)?);
            if apart.is_nan() || apart > tol {
                self.apart_vertex_crossings += 1;
                return Ok((None, false));
            }
        }
        let position = found_position.position;

        // The listed proto vertex that holds the point, the closest of them: not upstream,
        // one the point is not proved apart from (within the combined tolerance of the two
        // points, or their uncertainty regions: `find_proto_vertex_within`), where upstream
        // takes any whose ball (the capture distance) contains it; or (not upstream, #17595;
        // see the module's Deviations) one that stands for the same crossing of an edge with a
        // face.
        let deviation = found_position.deviation;
        let point_tol = self.proto_vertex_tolerance_of_pcs(k, geometry, deviation, pc1, pc2)?;
        let point_tol = zone_tol3d(k, point_tol);
        let limit = crate::query::face::p2::proto_vertex_capture_distance(self);
        let region = crossing_region(
            k,
            geometry,
            crossing,
            crossing_domain,
            along,
            pc1,
            pc2,
            position,
            point_tol,
            limit,
        )?;
        self.ensure_pv_spatial_synced();
        let within =
            self.find_proto_vertex_within_if(k, position, point_tol, Some(&region), |id| {
                self.proto_vertex_incidence_conflicts(k, geometry, id, [pc1, pc2])
                    .map(|conflict| !conflict)
            })?;
        let found = self.find_proto_vertex_holding(k, geometry, position, pc1, pc2, within)?;
        // Not upstream: a point classified on a vertex is that vertex's point, whatever the
        // position found for the pair (the average of the two objects' points), so the proto
        // vertex also holds the ball of each vertex's own point: a later point on the vertex
        // (within the coincidence rule of it) is at the proto vertex, as the vertex says, though
        // it may lie farther from the average (docs/booleans.md, "One point or two").
        let mut held = Vec::new();
        for pc in [&*pc1, &*pc2] {
            if pc.point_class() == PointClassType::Vertex {
                let mut v = *pc;
                v.set_class_object(PointClassType::Vertex, pc.object());
                if let Some(at) = ignore_soft(v.find_obj_point_3d(k, geometry))? {
                    held.push(DeclaredContact::of_point(at, point_tol));
                }
            }
        }

        // when nearby PV exists
        if let Some(pv) = found {
            self.note_region(pv, region);
            for r in held {
                self.note_region(pv, r);
            }
            // AddVertexDefinition(rPC1, rPC2, pNewVD): status ignored upstream
            // (passed on as the fork does, bcc6f01)
            self.add_vertex_definition_from_pcs(k, geometry, pv, pc1, pc2)?;
            return Ok((Some(pv), false));
        }

        // a new ProtoVertex has to be created
        let created = self.create_proto_vertex(k, geometry, pc1, pc2)?;
        if let Some(pv) = created {
            self.note_region(pv, region);
            for r in held {
                self.note_region(pv, r);
            }
        }
        Ok((created, created.is_some()))
    }

    /// `SmProtoTopologyManager::FindOrCreateProtoEdge(rCI1, rCI2, rpNewPE,
    /// pbWasCreated)`: the proto edge of a face pair's curve interval (found or
    /// created) and whether it was created. `classification1` is the classification
    /// `ci1` belongs to (its curve is the one the proto edge is made of), `classification2`
    /// that of `ci2`. The status of
    /// the non-degenerate path is always `SM_SUCCESS`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a missing curve; those of `IsDegenerate` and
    /// `FindOrCreateProtoVertex`; [`SolidError::Unported`] for the callees listed in
    /// the module header.
    pub fn find_or_create_proto_edge(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ti_approx_tol_3d: f64,
        classification1: &CurveClassification<O>,
        ci1: &mut CurveInterval<O>,
        classification2: &CurveClassification<O>,
        ci2: &mut CurveInterval<O>,
    ) -> Result<(Option<ProtoEdgeId>, bool)> {
        self.find_or_create_proto_edge_in(
            k,
            geometry,
            ti_approx_tol_3d,
            classification1,
            ci1,
            classification2,
            ci2,
            false,
        )
    }

    /// Not upstream (#18927): [`Self::find_or_create_proto_edge`] for an interval whose
    /// edge the result needs. A failed step that leaves the interval without the edge it
    /// would otherwise have (an end proto vertex whose making failed, or a failed
    /// `CreateProtoEdge`, e.g. a uv curve whose trim refuses the interval) is returned as
    /// its error, where upstream drops the status and the interval with it: the
    /// intersection then lacks one of its curves, and a body built from it a real edge.
    /// An interval that makes no edge for a geometric reason (an end or its middle that
    /// classifies to no imprintable topology, a middle on a vertex, a degenerate interval)
    /// still gives `(None, false)`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::find_or_create_proto_edge`], and the failed step's.
    pub fn find_or_create_needed_proto_edge(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ti_approx_tol_3d: f64,
        classification1: &CurveClassification<O>,
        ci1: &mut CurveInterval<O>,
        classification2: &CurveClassification<O>,
        ci2: &mut CurveInterval<O>,
    ) -> Result<(Option<ProtoEdgeId>, bool)> {
        self.find_or_create_proto_edge_in(
            k,
            geometry,
            ti_approx_tol_3d,
            classification1,
            ci1,
            classification2,
            ci2,
            true,
        )
    }

    /// [`Self::find_or_create_proto_edge`], passing a failed step on when `needed`
    /// ([`Self::find_or_create_needed_proto_edge`]).
    fn find_or_create_proto_edge_in(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ti_approx_tol_3d: f64,
        classification1: &CurveClassification<O>,
        ci1: &mut CurveInterval<O>,
        classification2: &CurveClassification<O>,
        ci2: &mut CurveInterval<O>,
        needed: bool,
    ) -> Result<(Option<ProtoEdgeId>, bool)> {
        let cc_curve = classification1.curve();
        let mut this_ivl = ci1.interval;
        let tol = ti_approx_tol_3d;
        let classifications = [classification1, classification2];

        // DD3: Check for overlapping PEs (the status is ignored upstream; passed on as the
        // fork does, bcc6f01).
        self.sync_edge_def_index(&*geometry)?;
        let overlapping: Vec<Option<ProtoEdgeId>> =
            self.check_overlapping_proto_edges(k, geometry, classification1, ci1, ci2)?;

        // when CrvInterval is degenerate - find or create a ProtoVertex for Interval
        if curve_of(geometry, cc_curve)?.is_degenerate(k, tol, None)? {
            let start =
                can_imprint(ci1.start.point_class()) && can_imprint(ci2.start.point_class());
            let mid = can_imprint(ci1.mid.point_class()) && can_imprint(ci2.mid.point_class());
            let end = can_imprint(ci1.end.point_class()) && can_imprint(ci2.end.point_class());
            if start {
                self.find_or_create_proto_vertex_pcs(k, geometry, &mut ci1.start, &mut ci2.start)?;
            } else if mid {
                self.find_or_create_proto_vertex_pcs(k, geometry, &mut ci1.mid, &mut ci2.mid)?;
            } else if end {
                self.find_or_create_proto_vertex_pcs(k, geometry, &mut ci1.end, &mut ci2.end)?;
            }
            return Ok((None, false));
        }

        // NonDegen CrvIntervals: find or create PVs for the ends (statuses ignored, kept
        // for an interval whose edge is `needed`)
        let mut start_pv = None;
        let mut end_pv = None;
        let mut start_failed: Option<SolidError> = None;
        let mut end_failed: Option<SolidError> = None;
        if can_imprint(ci1.start.point_class()) && can_imprint(ci2.start.point_class()) {
            let prev_apart = self.apart_vertex_crossings;
            // (the curve the interval lies on, and its parameter at this end)
            let mut crossing = classification1.curve().map(|c| (c, ci1.interval.min()));
            let crossing_domain = crossing_curve_domain(
                geometry,
                classification1.curve(),
                ci1.interval.min(),
                classification1,
                classification2,
                &ci1.start,
                &ci2.start,
            )?;
            let along = [
                runs_along_edge_at_crossing(geometry, &ci1.start, &ci1.mid, &ci2.start, &ci2.mid)?,
                runs_along_edge_at_crossing(geometry, &ci2.start, &ci2.mid, &ci1.start, &ci1.mid)?,
            ];
            match split_soft(self.find_or_create_proto_vertex_crossing_in(
                k,
                geometry,
                &mut ci1.start,
                &mut ci2.start,
                crossing,
                crossing_domain,
                Some(ci1.interval),
                along,
            ))? {
                Ok(r) => start_pv = r.0,
                Err(e) => start_failed = Some(e),
            }
            // Not upstream (tangency-labs/solidcraft#37090): when two independently snapped
            // vertices lie farther apart than their tolerance, check whether the curve actually
            // crosses two incident non-seam boundary edges at one point between them.
            if start_pv.is_none()
                && self.apart_vertex_crossings > prev_apart
                && can_imprint(ci1.mid.point_class())
                && can_imprint(ci2.mid.point_class())
                && ci1.mid.point_class() != PointClassType::Vertex
                && ci2.mid.point_class() != PointClassType::Vertex
            {
                if let Some(t_m) = unsnap_apart_vertex_crossing(
                    k,
                    &*geometry,
                    cc_curve,
                    &this_ivl,
                    classification1.face(),
                    classification2.face(),
                    &mut ci1.start,
                    &mut ci2.start,
                    false,
                )? {
                    ci1.interval = Extent1d::from_min_max(t_m, ci1.interval.max());
                    ci2.interval = Extent1d::from_min_max(t_m, ci2.interval.max());
                    this_ivl = ci1.interval;
                    crossing = classification1.curve().map(|c| (c, t_m));
                    let retry_domain = crossing_curve_domain(
                        geometry,
                        classification1.curve(),
                        t_m,
                        classification1,
                        classification2,
                        &ci1.start,
                        &ci2.start,
                    )?;
                    let retry_along = [
                        runs_along_edge_at_crossing(
                            geometry, &ci1.start, &ci1.mid, &ci2.start, &ci2.mid,
                        )?,
                        runs_along_edge_at_crossing(
                            geometry, &ci2.start, &ci2.mid, &ci1.start, &ci1.mid,
                        )?,
                    ];
                    match split_soft(self.find_or_create_proto_vertex_crossing_in(
                        k,
                        geometry,
                        &mut ci1.start,
                        &mut ci2.start,
                        crossing,
                        retry_domain,
                        Some(ci1.interval),
                        retry_along,
                    ))? {
                        Ok(r) => {
                            start_pv = r.0;
                            if start_pv.is_some() {
                                self.apart_vertex_crossings =
                                    self.apart_vertex_crossings.saturating_sub(1);
                            }
                        }
                        Err(e) => start_failed = Some(e),
                    }
                }
            }
            // not upstream (WR-410, #1059): a later crossing with a smaller gap over sine
            // moves the vertex only where certified (`add_crossing`)
            if let Some(pv) = start_pv {
                let sine = crossing_sine(
                    k,
                    &*geometry,
                    classification1,
                    ci1,
                    classification2,
                    ci2,
                    false,
                )?;
                self.add_crossing(k, &*geometry, pv, &ci1.start, &ci2.start, sine, crossing)?;
            }
        }
        if can_imprint(ci1.end.point_class()) && can_imprint(ci2.end.point_class()) {
            let prev_apart = self.apart_vertex_crossings;
            // (the curve the interval lies on, and its parameter at this end)
            let mut crossing = classification1.curve().map(|c| (c, ci1.interval.max()));
            let crossing_domain = crossing_curve_domain(
                geometry,
                classification1.curve(),
                ci1.interval.max(),
                classification1,
                classification2,
                &ci1.end,
                &ci2.end,
            )?;
            let along = [
                runs_along_edge_at_crossing(geometry, &ci1.end, &ci1.mid, &ci2.end, &ci2.mid)?,
                runs_along_edge_at_crossing(geometry, &ci2.end, &ci2.mid, &ci1.end, &ci1.mid)?,
            ];
            match split_soft(self.find_or_create_proto_vertex_crossing_in(
                k,
                geometry,
                &mut ci1.end,
                &mut ci2.end,
                crossing,
                crossing_domain,
                Some(ci1.interval),
                along,
            ))? {
                Ok(r) => end_pv = r.0,
                Err(e) => end_failed = Some(e),
            }
            if end_pv.is_none()
                && self.apart_vertex_crossings > prev_apart
                && can_imprint(ci1.mid.point_class())
                && can_imprint(ci2.mid.point_class())
                && ci1.mid.point_class() != PointClassType::Vertex
                && ci2.mid.point_class() != PointClassType::Vertex
            {
                if let Some(t_m) = unsnap_apart_vertex_crossing(
                    k,
                    &*geometry,
                    cc_curve,
                    &this_ivl,
                    classification1.face(),
                    classification2.face(),
                    &mut ci1.end,
                    &mut ci2.end,
                    true,
                )? {
                    ci1.interval = Extent1d::from_min_max(ci1.interval.min(), t_m);
                    ci2.interval = Extent1d::from_min_max(ci2.interval.min(), t_m);
                    this_ivl = ci1.interval;
                    crossing = classification1.curve().map(|c| (c, t_m));
                    let retry_domain = crossing_curve_domain(
                        geometry,
                        classification1.curve(),
                        t_m,
                        classification1,
                        classification2,
                        &ci1.end,
                        &ci2.end,
                    )?;
                    let retry_along = [
                        runs_along_edge_at_crossing(
                            geometry, &ci1.end, &ci1.mid, &ci2.end, &ci2.mid,
                        )?,
                        runs_along_edge_at_crossing(
                            geometry, &ci2.end, &ci2.mid, &ci1.end, &ci1.mid,
                        )?,
                    ];
                    match split_soft(self.find_or_create_proto_vertex_crossing_in(
                        k,
                        geometry,
                        &mut ci1.end,
                        &mut ci2.end,
                        crossing,
                        retry_domain,
                        Some(ci1.interval),
                        retry_along,
                    ))? {
                        Ok(r) => {
                            end_pv = r.0;
                            if end_pv.is_some() {
                                self.apart_vertex_crossings =
                                    self.apart_vertex_crossings.saturating_sub(1);
                            }
                        }
                        Err(e) => end_failed = Some(e),
                    }
                }
            }
            // not upstream (WR-410, #1059): a later crossing with a smaller gap over sine
            // moves the vertex only where certified (`add_crossing`)
            if let Some(pv) = end_pv {
                let sine = crossing_sine(
                    k,
                    &*geometry,
                    classification1,
                    ci1,
                    classification2,
                    ci2,
                    true,
                )?;
                self.add_crossing(k, &*geometry, pv, &ci1.end, &ci2.end, sine, crossing)?;
            }
        }

        // Can't create a ProtoEdge without both PVs.
        let (Some(start_pv), Some(end_pv)) = (start_pv, end_pv) else {
            // Not upstream (#18927): where each end has its proto vertex or failed to make
            // it, and the interval makes no edge by the checks below only for lack of it,
            // a `needed` edge is refused with that failure.
            let start_held = start_pv.is_some() || start_failed.is_some();
            let end_held = end_pv.is_some() || end_failed.is_some();
            if let Some(cause) = start_failed.or(end_failed) {
                if needed
                    && start_held
                    && end_held
                    && !interval_makes_no_edge(k, &*geometry, tol, classifications, ci1, ci2)?
                {
                    return Err(cause);
                }
            }
            return Ok((None, false));
        };

        // quit - IntervalMid does not classify to topology in both SrcBreps; quit - SrcFaces
        // intersect at a single Vertex; quit - degenerate interval. [B488]
        if interval_makes_no_edge(k, &*geometry, tol, classifications, ci1, ci2)? {
            return Ok((None, false));
        }

        // See whether a ProtoEdge already exists in this location.
        let (found, is_identical) = self.find_proto_edge(
            k,
            &*geometry,
            Some(start_pv),
            Some(end_pv),
            &ci1.mid,
            &ci2.mid,
            cc_curve,
            &this_ivl,
        )?;
        let mut was_created = false;
        let mut new_pe = found;
        if new_pe.is_none() {
            // create new Protoedge and EdgeDefinition
            // Upstream returns SM_SUCCESS with the out-parameter whatever it was, and the
            // interval is left without its edge. Not upstream (#18927): a `needed` edge
            // passes the failure on.
            let made = self.create_proto_edge(
                k,
                &mut *geometry,
                Some(start_pv),
                Some(end_pv),
                classification1,
                ci1,
                classification2,
                ci2,
            );
            let created = if needed {
                Some(made?)
            } else {
                ignore_soft(made)?
            };
            if let Some(pe) = created {
                was_created = true;
                let mut ids = Vec::new();
                for o in &overlapping {
                    ids.push(o.ok_or(dangling("overlapping proto edge is null"))?);
                }
                self.pe_meta_mut(pe)
                    .ok_or(dangling("proto edge is deleted"))?
                    .append_overlapping_pes(&ids);
                for o in ids {
                    self.pe_meta_mut(o)
                        .ok_or(dangling("proto edge is deleted"))?
                        .add_overlapping_pe(pe);
                }
            }
            new_pe = created;
        } else if !is_identical {
            // Create new EdgeDef and add it to NewPE's EdgeDef list
            if let Some(pe) = new_pe {
                // (status ignored upstream, passed on as the fork does)
                self.add_edge_definition_from_intervals(
                    k,
                    &mut *geometry,
                    pe,
                    classification1,
                    ci1,
                    classification2,
                    ci2,
                )?;
            }
        }
        Ok((new_pe, was_created))
    }

    /// `SmEdgeDefinition::Split(dParamPE, pMidPV, pTopPE, rpNewVD, rpNewED)`: splits
    /// the definition at `param_pe` after its proto edge was split. Returns the new
    /// vertex definition (added to `mid_pv`) and the new upper definition (added to
    /// `top_pe`); `(None, None)` when the parameter is not interior. This definition
    /// becomes the lower part.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object or a missing curve;
    /// `SM_ERR_NULL_POINTER` for the `NER` checks; those of the end positions and of
    /// `SmCurve::Copy`; [`SolidError::Unported`] for the callees listed in the module
    /// header.
    pub fn edge_definition_split(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ed: EdgeDefId,
        param_pe: f64,
        mid_pv: Option<ProtoVertexId>,
        top_pe: Option<ProtoEdgeId>,
    ) -> Result<(Option<VertexDefId>, Option<EdgeDefId>)> {
        let Some(crv_pt) = self.edge_definition_split_point(k, &*geometry, ed, param_pe)? else {
            return Ok((None, None));
        };
        let tol = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .raw_tolerance();

        // Ok, go ahead and split. Need to classify point.
        let brep1 = self.which_brep(1);
        let brep2 = self.which_brep(2);
        // (statuses ignored upstream, a failed classification keeping its cleared state;
        // passed on as the fork does, bcc6f01)
        let tol_3d = zone_tol3d(k, tol);
        let mut pc1 = geometry.brep_point_3d_classify(k, brep1, crv_pt, tol_3d, true)?;
        let mut pc2 = geometry.brep_point_3d_classify(k, brep2, crv_pt, tol_3d, true)?;
        // Not upstream (#34101): the whole B-rep's lowest dimensional object at the point
        // may belong to another shell touching the definition's own face or edge there
        // (two solids of a union touching along a line). A vertex definition on it is not
        // connected to the definition's source, so no imprint finds its vertex there
        // (`NoFinalVertexAtEnd`) and both halves of the split curve were dropped
        // unreported. The point is classified on the source itself instead.
        let orig_pc1_class = pc1.point_class();
        let orig_pc2_class = pc2.point_class();
        for (which, pc) in [(1, &mut pc1), (2, &mut pc2)] {
            let src = self
                .edge_def(ed)
                .ok_or(dangling("edge definition is deleted"))?
                .src_topo(which);
            let other = self
                .edge_def(ed)
                .ok_or(dangling("edge definition is deleted"))?
                .src_topo(3 - which);
            let other_class = if which == 1 {
                orig_pc2_class
            } else {
                orig_pc1_class
            };
            if let Some(src) = src {
                let on_boundary = matches!(
                    pc.point_class(),
                    PointClassType::Vertex | PointClassType::Edge | PointClassType::Face
                );
                if on_boundary && pc.object() != Some(src) {
                    if let Some(on_src) = geometry.source_point_3d_classify(
                        k,
                        src,
                        pc.object(),
                        other,
                        other_class,
                        crv_pt,
                        tol_3d,
                    )? {
                        if !are_connected(&*geometry, Some(src), pc.object())? {
                            *pc = on_src;
                        }
                    }
                }
            }
        }

        let mid_pv = mid_pv.ok_or(dangling("mid proto vertex is null"))?;
        // The definition's failure (upstream reads it only as a null result) is passed
        // on as the fork does (bcc6f01).
        let (new_vd, created) =
            self.add_vertex_definition_from_pcs(k, &*geometry, mid_pv, &mut pc1, &mut pc2)?;

        // For cleanup object: don't do it if it was 'found' (vs. created).
        let clean_vd = created.then_some(new_vd);

        let new_ed = match self.copy_edge_definition(ed) {
            Ok(x) => x,
            Err(e) => {
                if let Some(vd) = clean_vd {
                    self.delete_vertex_definition(vd);
                }
                return Err(e);
            }
        };
        // The split's new EdgeDefinition starts unowned (tangency-labs/solidcore#518).
        self.ed_meta_mut(new_ed)
            .ok_or(dangling("edge definition is deleted"))?
            .set_proto_edge(None);

        // Get the parameterizations set correctly before calling AddEdgeDefinition().
        let mut this_ivl = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_interval();
        this_ivl.set_max(param_pe)?;
        self.set_ed_interval(ed, this_ivl)?;
        let mut new_ivl = self
            .edge_def(new_ed)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_interval();
        new_ivl.set_min(param_pe)?;
        self.set_ed_interval(new_ed, new_ivl)?;

        let top = top_pe.ok_or(dangling("top proto edge is null"))?;

        // The new definition (a copy holding `ed`'s curves) gets copies of its own, and both
        // are trimmed to their intervals, before `AddEdgeDefinition`: it reparameterizes the
        // definition onto the upper proto edge where their intervals or directions differ.
        // Upstream copies and trims after that call, so the shared curve was moved too, the
        // lower definition's trim missed it, and the whole curve, not the upper part, was
        // mapped onto the upper proto edge.
        self.copy_ed_curves(k, geometry, ed, new_ed)?;
        for which in [0, 1, 2] {
            for d in [ed, new_ed] {
                let curve = self.ed_curve(d, which)?;
                if curve.is_some() {
                    self.trim_ed_curve(k, geometry, d, curve)?;
                }
            }
        }
        self.add_edge_definition(k, &mut *geometry, top, new_ed)?;
        Ok((Some(new_vd), Some(new_ed)))
    }

    /// Where [`ProtoTopologyManager::edge_definition_split`] splits `ed` at `param_pe`:
    /// the definition's point there, or `None` when the parameter is not interior to the
    /// definition or the point is within ten times its tolerance (`cbiFudge`) of either of
    /// its ends, measured to the definition's own ends rather than to the vertex
    /// definitions.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted definition, a missing proto edge or
    /// curve; those of the end positions.
    fn edge_definition_split_point(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        ed: EdgeDefId,
        param_pe: f64,
    ) -> Result<Option<Vec3>> {
        /// `cbiFudge`.
        const CBI_FUDGE: f64 = 10.0;

        let d = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?;

        // Check that parameter is interior to this EdgeDef.
        if !d.xsect_interval().contains_value(param_pe, -EFF_ZERO) {
            return Ok(None);
        }
        let tol = d.raw_tolerance();

        // Takes reversal into account; status ignored.
        let crv_pt = d
            .evaluate(k, geometry, param_pe, true, false)?
            .0
            .unwrap_or(Vec3::UNDEF);

        // Use distance to end of this EdgeDef, not distance to our VertexDefs.
        let pe = d
            .proto_edge()
            .and_then(|pe| self.proto_edge(pe))
            .ok_or(dangling("edge definition has no proto edge"))?;
        for end_pv in [pe.start_proto_vertex(), pe.end_proto_vertex()] {
            let pt = self.edge_def_end_position_at(k, geometry, ed, end_pv)?;
            if crv_pt.distance(pt) < tol * CBI_FUDGE {
                return Ok(None);
            }
        }
        Ok(Some(crv_pt))
    }

    /// Sets an edge definition's interval.
    fn set_ed_interval(&mut self, ed: EdgeDefId, ivl: Extent1d) -> Result<()> {
        self.ed_meta_mut(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .set_xsect_interval(ivl);
        Ok(())
    }

    /// Sets an edge definition's 3D curve.
    fn set_ed_curve_3d(&mut self, ed: EdgeDefId, curve: Option<O>) -> Result<()> {
        self.ed_meta_mut(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .set_xsect_curve_3d(curve);
        Ok(())
    }

    /// An edge definition's 3D curve (`which` 0) or UV curve `which` (1, 2).
    fn ed_curve(&self, ed: EdgeDefId, which: i32) -> Result<Option<O>> {
        let d = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?;
        Ok(if which == 0 {
            d.xsect_curve_3d()
        } else {
            d.xsect_uv_curve(which)
        })
    }

    /// Gives `new_ed`, a copy of `ed` that holds the same curves, copies of `ed`'s 3D curve
    /// and of each UV curve it has, so that editing one definition's curves leaves the
    /// other's as they are.
    fn copy_ed_curves(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ed: EdgeDefId,
        new_ed: EdgeDefId,
    ) -> Result<()> {
        let d = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?;
        let c3 = d.xsect_curve_3d();
        let uvs = [d.xsect_uv_curve(1), d.xsect_uv_curve(2)];
        let copy = curve_of(&*geometry, c3)?.copy(k)?;
        let full = || SolidError::topology(OP_ED_SPLIT, TopologyFailure::CurveStoreFull);
        let handle = geometry.insert_curve(copy).ok_or_else(full)?;
        self.set_ed_curve_3d(new_ed, Some(handle))?;
        for (which, uv) in [1, 2].into_iter().zip(uvs) {
            if uv.is_some() {
                let copy = curve_of(&*geometry, uv)?.copy(k)?;
                let handle = geometry.insert_curve(copy).ok_or_else(full)?;
                self.ed_meta_mut(new_ed)
                    .ok_or(dangling("edge definition is deleted"))?
                    .set_xsect_curve_uv(which, Some(handle));
            }
        }
        Ok(())
    }

    /// `curve->Trim(pED->m_pXSectInterval)`: the status is ignored and the interval
    /// may be snapped (it is passed by reference upstream).
    fn trim_ed_curve(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ed: EdgeDefId,
        curve: Option<O>,
    ) -> Result<()> {
        let mut ivl = self
            .edge_def(ed)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_interval();
        let crv = curve
            .and_then(|c| geometry.curve_mut(c))
            .ok_or(dangling("curve handle is null or unknown"))?;
        crv.trim(k, &mut ivl, TrimMode::Notify)?;
        self.set_ed_interval(ed, ivl)
    }

    /// Where [`Self::proto_edge_split`] splits `pe` at `dt`: the point, or `None` when it
    /// does no work there (`dt` is not interior, is within the proto edge's tolerance of
    /// an end, or (not upstream) no edge definition of `pe` splits there).
    fn proto_edge_split_point(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
        dt: f64,
    ) -> Result<Option<Vec3>> {
        let e = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?;

        // no work - dT is not interior to this ProtoEdge.
        if !e.xsect_interval().contains_value(dt, -EFF_ZERO) {
            return Ok(None);
        }
        let tol = e.raw_tolerance();

        let crv_pt = self
            .proto_edge_evaluate(k, geometry, pe, dt, true, false)?
            .0
            .unwrap_or(Vec3::UNDEF);
        let start_pt = self.proto_edge_end_position(k, geometry, pe, true)?;
        let end_pt = self.proto_edge_end_position(k, geometry, pe, false)?;

        // no work - Split Pt is within tol of ProtoEdge end point
        if crv_pt.distance(start_pt) < tol {
            return Ok(None);
        }
        if crv_pt.distance(end_pt) < tol {
            return Ok(None);
        }

        // Not upstream: no work either when none of our EdgeDefs splits at dT. A definition
        // refuses a point within ten times its tolerance of its ends, while the test above
        // allows one; a point between the two used to split this ProtoEdge but none of its
        // definitions, leaving an upper child without definitions that the boolean's
        // pairwise split then stops on ("a proto edge has no edge definitions"). Two
        // near-tangent arcs, such as a sketch's tangent corner arcs a few round-offs
        // apart, give such points.
        let eds: Vec<EdgeDefId> = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .edge_definitions()
            .to_vec();
        let mut any_splits = false;
        for &ed in &eds {
            if self
                .edge_definition_split_point(k, geometry, ed, dt)?
                .is_some()
            {
                any_splits = true;
                break;
            }
        }
        if !any_splits {
            return Ok(None);
        }
        Ok(Some(crv_pt))
    }

    /// `SmProtoEdge::Split(dT, rpNewPV, rpNewPE)`: splits the proto edge at `dt` into
    /// a lower part (this proto edge) and a new upper part, with a proto vertex at the
    /// split point, splitting every edge definition as well. Returns the new vertex
    /// and edge; `(None, None)` when `dt` is not interior, and (not upstream) when no
    /// edge definition splits there, so a split never leaves a proto edge without
    /// definitions.
    ///
    /// The upper child keeps this edge's old interval maximum (`[dt, old_max]`) and the
    /// lower child is `[old_min, dt]` (WR-101; upstream's upper child is `[dt, dt]`,
    /// because it reads this edge's maximum after clamping it to `dt`).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object; `SM_ERR_NULL_POINTER` when no
    /// vertex is found or created; those of the end positions;
    /// [`SolidError::Unported`] for the callees listed in the module header.
    pub fn proto_edge_split(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        pe: ProtoEdgeId,
        dt: f64,
    ) -> Result<(Option<ProtoVertexId>, Option<ProtoEdgeId>)> {
        let Some(crv_pt) = self.proto_edge_split_point(k, &*geometry, pe, dt)? else {
            return Ok((None, None));
        };

        // Split ourself first, then all of our EdgeDefs. The status is ignored.
        let (new_pv, created) = self.find_or_create_proto_vertex(k, crv_pt)?;

        // create new upper Split child ProtoEdge
        let new_pe = match self.copy_proto_edge(pe) {
            Ok(x) => x,
            Err(e) => {
                // the cleanup object deletes a created vertex
                if created {
                    self.delete_proto_vertex_object(new_pv);
                }
                return Err(e);
            }
        };

        // set Split child ProtoEdge intervals
        let mut lower = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .xsect_interval();
        // WR-101: the upper child keeps the old maximum (`[dT, old_max]`); upstream reads
        // this maximum after clamping it, giving the upper child `[dT, dT]`.
        let old_max = lower.max();
        lower.set_min_max(lower.min(), dt)?;
        self.pe_meta_mut(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .set_xsect_interval(lower);
        let mut upper = self
            .proto_edge(new_pe)
            .ok_or(dangling("proto edge is deleted"))?
            .xsect_interval();
        upper.set_min_max(dt, old_max)?;
        self.pe_meta_mut(new_pe)
            .ok_or(dangling("proto edge is deleted"))?
            .set_xsect_interval(upper);

        // add split child ProtoEdges to pNewPV connected ProtoEdge list
        {
            let v = self
                .pv_meta_mut(new_pv)
                .ok_or(dangling("proto vertex is deleted"))?;
            v.add_proto_edge(pe);
            v.add_proto_edge(new_pe);
        }

        // set split child ProtoEdge End ProtoVertices
        let old_end = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .end_proto_vertex();
        self.pe_set_end_pv(new_pe, old_end)?;
        self.pe_set_start_pv(new_pe, Some(new_pv))?;
        self.pe_set_end_pv(pe, Some(new_pv))?;

        // edit upper split child -> EndProtoVertex -> ProtoEdge list
        let end = old_end.ok_or(dangling("proto edge has no end proto vertex"))?;
        {
            let v = self
                .pv_meta_mut(end)
                .ok_or(dangling("proto vertex is deleted"))?;
            v.add_proto_edge(new_pe);
            v.remove_proto_edge(pe)?;
        }

        // Add the new ProtoEdge to the ProtoTopoMgr ProtoTopo list
        self.add_proto_edge(new_pe);

        // Now split all of the original ProtoEdge->EdgeDefs.
        let eds: Vec<EdgeDefId> = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .edge_definitions()
            .to_vec();

        // clear new UpperSplitChild->EdgeDefinitions
        self.pe_clear_edge_defs(new_pe)?;

        for ed in eds {
            self.edge_definition_split(k, geometry, ed, dt, Some(new_pv), Some(new_pe))?;
        }

        // relate newPE to this_PE->CoincPFs
        let pfs: Vec<ProtoFaceId> = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .coinc_proto_faces()
            .to_vec();
        for pf in pfs {
            self.relate_coincident_pf(new_pe, pf)?;
        }

        Ok((Some(new_pv), Some(new_pe)))
    }

    /// `SmProtoTopologyManager::SplitIntersectingProtoEdges(pPE1, pPE2)`: splits two
    /// proto edges (and their definitions) at their intersections. Returns the curves
    /// deleted.
    ///
    /// # Errors
    ///
    /// [`TopologyFailure::IntersectingProtoEdgeEmpty`] (`SM_ERR`) when a proto edge has no
    /// definition; [`TopologyFailure::OverlapBelowSplitResolution`] for an overlap shorter
    /// than a split; [`SolidError::InvalidInput`] for a
    /// deleted object or missing curve; [`SolidError::Unported`] for the callees
    /// listed in the module header.
    /// Conservative axis-aligned bounding box of `pe`'s primary curve over its current
    /// intersection interval, for AABB pre-culling of proto-edge intersections (not upstream).
    /// Returns `None` when `pe` has no definitions, uses a compound curve kind, or yields an
    /// undefined/non-finite box.
    pub(crate) fn proto_edge_bounding_box(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
    ) -> Result<Option<Extent3d>> {
        let Some(e) = self.proto_edge(pe) else {
            return Ok(None);
        };
        let Some(&first) = e.edge_definitions().first() else {
            return Ok(None);
        };
        let Some(ed) = self.edge_def(first) else {
            return Ok(None);
        };
        let crv = curve_of(geometry, ed.xsect_curve_3d())?;
        let dom = e.xsect_interval();
        curve_conservative_box(k, crv, &dom)
    }

    /// `SmProtoTopologyManager::SplitIntersectingProtoEdges`: intersects the curves of
    /// `pe1` and `pe2` (skipping edges that already share a proto vertex or are known to
    /// overlap), splits each edge at every interior point intersection, combines the
    /// split proto vertices, and removes the pair from their overlap lists when they had
    /// a non-end intersection. Returns the curve handles deleted.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when a proto edge has no definition; [`SolidError::InvalidInput`] for a
    /// deleted object or missing curve; [`SolidError::Unported`] for the callees
    /// listed in the module header.
    pub fn split_intersecting_proto_edges(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        pe1: ProtoEdgeId,
        pe2: ProtoEdgeId,
    ) -> Result<Vec<O>> {
        self.split_intersecting_proto_edges_with_boxes(k, geometry, pe1, pe2, None, None)
    }

    /// [`Self::split_intersecting_proto_edges`] with optional pre-computed conservative
    /// bounding boxes for `pe1` and `pe2` so callers scanning all pairs compute each
    /// proto edge's box once (not upstream).
    pub(crate) fn split_intersecting_proto_edges_with_boxes(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        pe1: ProtoEdgeId,
        pe2: ProtoEdgeId,
        box1: Option<Extent3d>,
        box2: Option<Extent3d>,
    ) -> Result<Vec<O>> {
        let mut deleted: Vec<O> = Vec::new();
        // fork bcc6f01 (`SplitIntersectingProtoEdges`): the splits, combines and
        // removals pass on their statuses.
        let e1 = self
            .proto_edge(pe1)
            .ok_or(dangling("proto edge is deleted"))?;
        let e2 = self
            .proto_edge(pe2)
            .ok_or(dangling("proto edge is deleted"))?;

        // no work - ProtoEdges already meet at a ProtoVertex. Not upstream (#22813): unless
        // they leave it on the same side, one folding back along the other, where they may
        // overlap from that proto vertex on; only such an overlap is then looked for (not
        // for an edge of coincident faces, whose overlaps the proto faces resolve).
        let (s1, n1) = (e1.start_proto_vertex(), e1.end_proto_vertex());
        let (s2, n2) = (e2.start_proto_vertex(), e2.end_proto_vertex());
        let mut shared_buf = [(false, false); 4];
        let mut shared_len = 0usize;
        for (a, b) in [(true, true), (true, false), (false, true), (false, false)] {
            if (if a { s1 } else { n1 }) == (if b { s2 } else { n2 }) {
                if let Some(slot) = shared_buf.get_mut(shared_len) {
                    *slot = (a, b);
                    shared_len += 1;
                }
            }
        }
        let shared = shared_buf.get(..shared_len).unwrap_or_default();
        let fold = if shared.is_empty() {
            None
        } else {
            // a proto edge on the boundary of coincident faces overlaps the other faces'
            // edges by design, which the overlap resolution of the proto faces handles
            // (as upstream, ends missing on both count as met: no work)
            let coincident =
                !e1.coinc_proto_faces().is_empty() || !e2.coinc_proto_faces().is_empty();
            let unended = [s1, n1, s2, n2].iter().any(Option::is_none);
            if coincident || unended {
                return Ok(deleted);
            }
            // Not upstream (tangency-labs/solidcraft#40935): the two may meet at another point
            // too, where one ends inside the other
            let overlap = e1.overlapping_pes().contains(&pe2);
            if !overlap && self.split_where_the_other_ends(k, geometry, pe1, pe2, [box1, box2])? {
                return self
                    .split_intersecting_proto_edges_with_boxes(k, geometry, pe1, pe2, None, None);
            }
            let Some(at) = self.leave_a_proto_vertex_together(k, &*geometry, pe1, pe2, shared)?
            else {
                return Ok(deleted);
            };
            Some(at)
        };
        let folds = fold.is_some();

        let e1 = self
            .proto_edge(pe1)
            .ok_or(dangling("proto edge is deleted"))?;
        let e2 = self
            .proto_edge(pe2)
            .ok_or(dangling("proto edge is deleted"))?;

        // no work - ProtoEdge does not have any EdgeDefinitions
        let (Some(&first1), Some(&first2)) =
            (e1.edge_definitions().first(), e2.edge_definitions().first())
        else {
            // (proto edges that meet at a proto vertex were no work before they were looked
            // at for an overlap, and still are)
            if folds {
                return Ok(deleted);
            }
            return Err(SolidError::topology(
                OP_SPLIT_INT,
                TopologyFailure::IntersectingProtoEdgeEmpty,
            )); // [Reg_091215_simon_closed]
        };

        // no work - Skip the pair if they're known to overlap. Handled during Resolve
        if e1.overlapping_pes().contains(&pe2) {
            return Ok(deleted);
        }

        // the curves of the first EdgeDefs
        let crv1 = self
            .edge_def(first1)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_curve_3d();
        let crv2 = self
            .edge_def(first2)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_curve_3d();
        let dom1 = e1.xsect_interval();
        let dom2 = e2.xsect_interval();
        let tol = self.raw_tolerance();

        // XSect ProtoEdge curves
        let c1 = curve_of(&*geometry, crv1)?;
        let c2 = curve_of(&*geometry, crv2)?;
        // (not upstream, #14329) Two lines go to `IntersectWithLine`, whose first test
        // returns no solution when the segments' boxes are apart: answer that here, before
        // the intersection's setup. A boolean asks it for every pair of proto edges, so
        // with long outlines nearly every pair ends here. For curved proto edges, reject
        // pairs whose certified bounding boxes are disjoint by `2 * tol + EFF_ZERO`.
        let box_tol = (tol.is_finite() && tol >= 0.0).then_some(2.0 * tol + EFF_ZERO);
        if !core::ptr::eq(c1, c2) {
            if let Some(bt) = box_tol {
                if let (Some(b1), Some(b2)) = (box1, box2) {
                    if b1.are_disjoint(&b2, bt) {
                        return Ok(deleted);
                    }
                }
            }
        }
        if let (CurveKind::Line(l1), CurveKind::Line(l2)) = (c1.kind(), c2.kind()) {
            if l1.segments_apart(&dom1, l2, &dom2, tol) {
                return Ok(deleted);
            }
        } else if !core::ptr::eq(c1, c2) && (box1.is_none() || box2.is_none()) {
            if let Some(bt) = box_tol {
                let b1 = match box1 {
                    Some(b) => Some(b),
                    None => curve_conservative_box(k, c1, &dom1)?,
                };
                let b2 = match box2 {
                    Some(b) => Some(b),
                    None => curve_conservative_box(k, c2, &dom2)?,
                };
                if let (Some(b1), Some(b2)) = (b1, b2) {
                    if b1.are_disjoint(&b2, bt) {
                        return Ok(deleted);
                    }
                }
            }
        }
        k.work_counters.add_proto_edge_intersection();
        let sols = match c1.global_curve_intersect::<CurveHandle>(
            k,
            &dom1,
            c2,
            &dom2,
            tol,
            &CurveIntersectOptions::default(),
        ) {
            Ok(s) => s,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(deleted),
        };
        if sols.is_empty() {
            return Ok(deleted);
        }

        // Not upstream: the solutions are those of the two curves over the intervals the
        // proto edges had when this call began, and each split below keeps the piece before
        // the split under the edge's id and hands the rest to a new proto edge. A solution
        // past an earlier split lies on that new edge: `pieces1` and `pieces2` are the pieces
        // each edge has been split into so far, and each solution goes to the piece that
        // holds it ([`Self::piece_holding`]). Taken against the shortened edge, a point past
        // it was left unsplit, and an overlap past it neither split nor combined ("two proto
        // edges overlap along less than their definitions can split"); the caller's later
        // pairs do not recover them where the new edge meets the other at a proto vertex
        // (which only looks for a fold there).
        let mut pieces1: Vec<ProtoEdgeId> = vec![pe1];
        let mut pieces2: Vec<ProtoEdgeId> = vec![pe2];

        // Not upstream (tangency-labs/solidcraft#40935): the solutions that are an end of one
        // edge touching the other, read before any split
        let mut touches = Vec::new();
        for sol in sols.as_slice() {
            let start = [sol.start.param(0)?, sol.start.param(1)?];
            let touch = if folds {
                None
            } else if sol.solution_type == SolutionType::SingleValue {
                self.touch_at_an_end(k, &*geometry, [pe1, pe2], start)?
            } else {
                let end = [sol.end.param(0)?, sol.end.param(1)?];
                self.touching_stretch_at_an_end(k, &*geometry, [pe1, pe2], [start, end])?
            };
            touches.push(touch);
        }
        let mut joined = Vec::new();

        // Found an intersection. If it's interior to either ProtoEdge, split it.
        for (sol, touch) in sols.as_slice().iter().zip(touches) {
            if let Some((first_whole, pv, t)) = touch {
                // (a second solution on the same touch is the same point)
                if joined.contains(&pv) {
                    continue;
                }
                let pieces = if first_whole {
                    &mut pieces1
                } else {
                    &mut pieces2
                };
                if let Some(p) = self.piece_holding(pieces, t, t, -EFF_ZERO) {
                    let (split_pv, split_off) = self.proto_edge_split(k, geometry, p, t)?;
                    if split_pv.is_some() {
                        pieces.extend(split_off);
                        self.combine_and_delete_pvs(Some(pv), split_pv)?;
                        joined.push(pv);
                        continue;
                    }
                }
            }
            // Point intersection branch (proto edges that meet at a proto vertex are split
            // at none: they are only looked at for an overlap)
            if sol.solution_type == SolutionType::SingleValue && !folds {
                let t1 = sol.start.param(0)?;
                let t2 = sol.start.param(1)?;

                if let Some(p1) = self.piece_holding(&pieces1, t1, t1, -EFF_ZERO) {
                    let (_, split_off) = self.proto_edge_split(k, geometry, p1, t1)?;
                    pieces1.extend(split_off);
                }
                if let Some(p2) = self.piece_holding(&pieces2, t2, t2, -EFF_ZERO) {
                    let (_, split_off) = self.proto_edge_split(k, geometry, p2, t2)?;
                    pieces2.extend(split_off);
                }
            } else if sol.solution_type == SolutionType::RangeOfValues {
                // Check whether the two PEs run in the same direction or opposite.
                let same_dir = sol.start.param(1)? < sol.end.param(1)?;

                // Not upstream: an overlap whose two ends both fall where one end of either
                // proto edge refuses to split (shorter than ten times the definitions'
                // tolerance there) has no piece of that edge to combine. Combining the
                // whole edge would map the other edge's definition onto it; refuse before
                // anything is split or combined.
                let (t11, t12) = (sol.start.param(0)?, sol.end.param(0)?);
                let (t21, t22) = (sol.start.param(1)?, sol.end.param(1)?);

                // Not upstream: the pieces of the two edges that hold the overlap, after the
                // splits made so far (see `pieces1`). With no split made, the edges as before.
                // An overlap no one piece holds (across a split point, or past the edge) is
                // taken against the edge as on main, which refuses one across a split
                // (`OverlapBelowSplitResolution`) rather than leave two coincident pieces
                // uncombined.
                let pe1 = self
                    .piece_holding(&pieces1, t11, t12, EFF_ZERO)
                    .unwrap_or(pe1);
                let pe2 = self
                    .piece_holding(&pieces2, t21, t22, EFF_ZERO)
                    .unwrap_or(pe2);

                let collapses = self.overlap_collapses_to_an_end(k, &*geometry, pe1, t11, t12)?
                    || self.overlap_collapses_to_an_end(k, &*geometry, pe2, t21, t22)?;
                // Not upstream (#22813): two proto edges that meet at a proto vertex are
                // within the tolerance of each other next to it; an overlap no longer
                // than that is where they meet, not one to combine.
                if folds && collapses {
                    continue;
                }
                // Not upstream (#22813): of two proto edges that meet at a proto vertex, one
                // folding back along the other is a copy of a piece of it when the overlap
                // takes all of it, and is combined into that piece; a partial overlap from
                // the proto vertex they share is left as upstream leaves it.
                if let Some(at) = fold {
                    let whole2 = self.overlap_is_whole_edge(k, &*geometry, pe2, t21, t22)?;
                    if whole2 || self.overlap_is_whole_edge(k, &*geometry, pe1, t11, t12)? {
                        let (copy, other, other_at_start, ta, tb) = if whole2 {
                            (pe2, pe1, at.0, t11, t12)
                        } else {
                            (pe1, pe2, at.1, t21, t22)
                        };
                        if let Some(gone) = self.combine_folded_copy(
                            k,
                            geometry,
                            copy,
                            other,
                            other_at_start,
                            [ta, tb],
                            copy == pe1,
                        )? {
                            deleted.extend(gone);
                            // (the copy is gone: the other solutions name it)
                            return Ok(deleted);
                        }
                    }
                    continue;
                }
                // Not upstream (#30355): when one disjoint proto edge is a self-loop whose
                // entire curve is certified inside its single proto vertex's tolerance ball
                // (`speck_on_vertex`) and the other is not, their range overlap is
                // geometrically a single-point contact at that vertex. Split the longer edge
                // once at the overlap midpoint, combine that vertex with the speck's proto
                // vertex (widened to cover the speck), and remove the redundant self-loop
                // speck so it neither fails with `OverlapBelowSplitResolution` nor combines
                // a full edge into a collapsed loop.
                let speck_info =
                    |pe: ProtoEdgeId| -> Result<Option<(ProtoVertexId, f64, Point3, Point3)>> {
                        let e = self
                            .proto_edge(pe)
                            .ok_or(dangling("proto edge is deleted"))?;
                        let (Some(s), Some(t)) = (e.start_proto_vertex(), e.end_proto_vertex())
                        else {
                            return Ok(None);
                        };
                        if s != t {
                            return Ok(None);
                        }
                        let Some(&first_ed) = e.edge_definitions().first() else {
                            return Ok(None);
                        };
                        let Some(pv) = self.proto_vertex(s) else {
                            return Ok(None);
                        };
                        let ivl = e.xsect_interval();
                        let speck_tol = pv.tolerance(k) + e.tolerance(k);
                        let crv_handle = self
                            .edge_def(first_ed)
                            .ok_or(dangling("edge definition is deleted"))?
                            .xsect_curve_3d();
                        let crv = curve_of(&*geometry, crv_handle)?;
                        Ok(
                            super::p2::speck_on_vertex(k, crv, ivl, pv.position(), speck_tol)?
                                .map(|(gap, p0, p1)| (s, gap, p0, p1)),
                        )
                    };
                match (speck_info(pe1)?, speck_info(pe2)?) {
                    (Some((spv, gap, p0, p1)), None) => {
                        let t_mid = 0.5 * (t21 + t22);
                        let (npv, _npe) = self.proto_edge_split(k, geometry, pe2, t_mid)?;
                        let lpv = self.which_pv_to_combine(k, &*geometry, pe2, t_mid, npv)?;
                        self.combine_and_delete_pvs(Some(spv), lpv)?;
                        if let Some(pv_mut) = self.pv_meta_mut(spv) {
                            pv_mut.absorb(&[p0, p1], true);
                            pv_mut.set_raw_tolerance(max2(pv_mut.raw_tolerance(), gap));
                            pv_mut.set_position(pv_mut.position());
                        }
                        self.pv_spatial_update(spv);
                        self.remove_proto_edge(pe1)?;
                        self.forget_proto_edge(pe1);
                        deleted.extend(self.delete_proto_edge_object(pe1));
                        return Ok(deleted);
                    }
                    (None, Some((spv, gap, p0, p1))) => {
                        let t_mid = 0.5 * (t11 + t12);
                        let (npv, _npe) = self.proto_edge_split(k, geometry, pe1, t_mid)?;
                        let lpv = self.which_pv_to_combine(k, &*geometry, pe1, t_mid, npv)?;
                        self.combine_and_delete_pvs(Some(spv), lpv)?;
                        if let Some(pv_mut) = self.pv_meta_mut(spv) {
                            pv_mut.absorb(&[p0, p1], true);
                            pv_mut.set_raw_tolerance(max2(pv_mut.raw_tolerance(), gap));
                            pv_mut.set_position(pv_mut.position());
                        }
                        self.pv_spatial_update(spv);
                        self.remove_proto_edge(pe2)?;
                        self.forget_proto_edge(pe2);
                        deleted.extend(self.delete_proto_edge_object(pe2));
                        return Ok(deleted);
                    }
                    _ => {}
                }
                if collapses {
                    return Err(SolidError::topology(
                        OP_SPLIT_INT,
                        TopologyFailure::OverlapBelowSplitResolution,
                    ));
                }

                // T1:
                let (npv11, npe11) = self.proto_edge_split(k, geometry, pe1, t11)?;
                let (npv21, npe21) = self.proto_edge_split(k, geometry, pe2, t21)?;

                // Combine PVs:
                let pv1 = self.which_pv_to_combine(k, &*geometry, pe1, t11, npv11)?;
                let pv2 = self.which_pv_to_combine(k, &*geometry, pe2, t21, npv21)?;
                self.combine_and_delete_pvs(pv1, pv2)?;

                // T2: first decide which pieces to split.
                let pe1_to_split = npe11.unwrap_or(pe1);
                let pe2_to_split = if same_dir { npe21.unwrap_or(pe2) } else { pe2 };

                let (npv12, npe12) = self.proto_edge_split(k, geometry, pe1_to_split, t12)?;
                let (npv22, npe22) = self.proto_edge_split(k, geometry, pe2_to_split, t22)?;
                pieces1.extend(npe11.into_iter().chain(npe12));
                pieces2.extend(npe21.into_iter().chain(npe22));

                // Combine PVs:
                let pv1 = self.which_pv_to_combine(k, &*geometry, pe1_to_split, t12, npv12)?;
                let pv2 = self.which_pv_to_combine(k, &*geometry, pe2_to_split, t22, npv22)?;
                self.combine_and_delete_pvs(pv1, pv2)?;

                // Combine ProtoEdges
                let pe1_to_combine = npe11.unwrap_or(pe1);
                let pe2_to_combine = if same_dir {
                    npe21.unwrap_or(pe2)
                } else {
                    npe22.unwrap_or(pe2)
                };
                self.combine_proto_edge(k, &mut *geometry, pe1_to_combine, pe2_to_combine)?;

                self.remove_proto_edge(pe2_to_combine)?;
                self.forget_proto_edge(pe2_to_combine);
                deleted.extend(self.delete_proto_edge_object(pe2_to_combine));
            }
        }
        Ok(deleted)
    }

    /// Not upstream (tangency-labs/solidcraft#40935): splits the first of proto edges `pe1` and
    /// `pe2`, which meet at a proto vertex, that the other ends inside of, at that end, and
    /// makes the split point and the end one proto vertex. Answers whether one was split; the
    /// two then share that proto vertex as well.
    ///
    /// Two proto edges that share a proto vertex are not intersected, so a second point they
    /// share was found by nothing. A narrow hole through a flat floor that touches a bore along
    /// a line meets the bore in one closed curve and each half of the floor in an arc; the three
    /// touch at both points where the hole's wall crosses the line. The closed curve starts at
    /// one of them. Left whole across the other, it was imprinted past the vertex there, the
    /// arcs had no vertex on the faces it parted, and both were left out.
    ///
    /// An end is inside the other edge when its proto vertex lies within the tolerance of the
    /// curve, off the curve's ends by what a split needs (`proto_edge_split_point`). A proto
    /// vertex that is the end of both is no such end.
    ///
    /// An edge that runs along the other all the way to that end ([`Self::leaves_the_other`]) is
    /// no such edge: the two bound a strip no wider than what their points are known to, and a
    /// split would leave it as a face of its own.
    ///
    /// # Errors
    ///
    /// Those of the closest point (unported or cancelled only: a curve without one is not
    /// split), the split and the combine.
    fn split_where_the_other_ends(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        pe1: ProtoEdgeId,
        pe2: ProtoEdgeId,
        boxes: [Option<Extent3d>; 2],
    ) -> Result<bool> {
        let [box1, box2] = boxes;
        for (whole, bbox, ending) in [(pe1, box1, pe2), (pe2, box2, pe1)] {
            let ends = self.ends_inside(k, &*geometry, whole, ending, bbox)?;
            if ends.is_empty() || !self.leaves_the_other(k, &*geometry, whole, ending)? {
                continue;
            }
            for (pv, t) in ends {
                let (split_pv, _) = self.proto_edge_split(k, geometry, whole, t)?;
                if split_pv.is_some() {
                    self.combine_and_delete_pvs(Some(pv), split_pv)?;
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Not upstream (tangency-labs/solidcraft#40935): whether proto edge `ending` goes more than
    /// four times the tolerance away from the curve of `whole` between its ends: the gap that
    /// [`Self::touch_at_an_end`] tells two curves that touch from two that cross by.
    ///
    /// The faces of a prism turned about an axis that leans a little sweep walls that lie along
    /// the prism's own: an edge 0.08 long ran 5.2e-6 beside another, at a tolerance of 5e-6.
    ///
    /// # Errors
    ///
    /// Those of the closest point (unported or cancelled only: a point without one shows no
    /// gap).
    fn leaves_the_other(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        whole: ProtoEdgeId,
        ending: ProtoEdgeId,
    ) -> Result<bool> {
        let tol = self.raw_tolerance();
        let (w, e) = (
            self.proto_edge(whole)
                .ok_or(dangling("proto edge is deleted"))?,
            self.proto_edge(ending)
                .ok_or(dangling("proto edge is deleted"))?,
        );
        let (interval, along) = (w.xsect_interval(), e.xsect_interval());
        let Some(&first) = w.edge_definitions().first() else {
            return Ok(false);
        };
        let crv = self
            .edge_def(first)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_curve_3d();
        for part in [0.5, 0.25, 0.75] {
            let t = along.min() + part * (along.max() - along.min());
            let at = match self.proto_edge_evaluate(k, geometry, ending, t, true, false) {
                Ok((Some(at), _)) => at,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                _ => continue,
            };
            match curve_of(geometry, crv)?.drop_point(
                k,
                &interval,
                at,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            ) {
                Ok(d) if d.distance > 4.0 * tol => return Ok(true),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                _ => {}
            }
        }
        Ok(false)
    }

    /// Not upstream (tangency-labs/solidcraft#40935): the proto vertices at the ends of proto
    /// edge `ending` that lie within the tolerance of the curve of `whole` (conservative box
    /// `bbox`) and are not at its ends, each with the parameter of `whole` closest to it.
    ///
    /// # Errors
    ///
    /// Those of the closest point (unported or cancelled only: a curve without one has no
    /// such end).
    fn ends_inside(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        whole: ProtoEdgeId,
        ending: ProtoEdgeId,
        bbox: Option<Extent3d>,
    ) -> Result<Vec<(ProtoVertexId, f64)>> {
        let tol = self.raw_tolerance();
        let mut found = Vec::new();
        let (w, e) = (
            self.proto_edge(whole)
                .ok_or(dangling("proto edge is deleted"))?,
            self.proto_edge(ending)
                .ok_or(dangling("proto edge is deleted"))?,
        );
        let ends = [w.start_proto_vertex(), w.end_proto_vertex()];
        let interval = w.xsect_interval();
        let Some(&first) = w.edge_definitions().first() else {
            return Ok(found);
        };
        let crv = self
            .edge_def(first)
            .ok_or(dangling("edge definition is deleted"))?
            .xsect_curve_3d();
        for pv in [e.start_proto_vertex(), e.end_proto_vertex()] {
            let Some(id) = pv.filter(|_| !ends.contains(&pv)) else {
                continue;
            };
            let at = self
                .proto_vertex(id)
                .ok_or(dangling("proto vertex is deleted"))?
                .position();
            if bbox.is_some_and(|b| !b.contains_point(at, 2.0 * tol + EFF_ZERO)) {
                continue;
            }
            match curve_of(geometry, crv)?.drop_point(
                k,
                &interval,
                at,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            ) {
                Ok(d) if d.distance <= tol => found.push((id, d.parameter)),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                _ => {}
            }
        }
        Ok(found)
    }

    /// Not upstream (tangency-labs/solidcraft#40935): where proto edges `pe1` and `pe2` touch at
    /// `t1` and `t2` because one of them ends inside the other: whether the first is the one it
    /// ends in, the proto vertex of that end, and the parameter there.
    ///
    /// Two curves that touch run within the tolerance of each other on both sides of the touch,
    /// and the solver answers one point of that stretch, off the touch by up to the root of the
    /// tolerance. Split there, the edge that ends at the touch left a sliver between the two,
    /// lying on the other edge. The point belongs to an end when the end lies within the
    /// tolerance of the other curve and the tangents at the point, over the distance to the end,
    /// part by no more than a touch within the tolerance does. Closer to the end than a split
    /// needs, the point is left as it is.
    ///
    /// # Errors
    ///
    /// Those of [`Self::ends_inside`]; a tangent that cannot be evaluated shows no touch.
    fn touch_at_an_end(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        [pe1, pe2]: [ProtoEdgeId; 2],
        [t1, t2]: [f64; 2],
    ) -> Result<Option<(bool, ProtoVertexId, f64)>> {
        let at = |pe: ProtoEdgeId, t: f64| match self
            .proto_edge_evaluate(k, geometry, pe, t, true, true)
        {
            Ok((Some(p), Some(d))) => Ok(Some((p, d))),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            _ => Ok(None),
        };
        let (Some((p, d1)), Some((_, d2))) = (at(pe1, t1)?, at(pe2, t2)?) else {
            return Ok(None);
        };
        let tol = self.raw_tolerance();
        // |d1 × d2|² · distance² against (4 · tolerance)² · |d1|² · |d2|²: a touch parts as the
        // square of the distance, so its tangents part by twice the gap there, and the solver
        // takes a gap of up to the tolerance on either curve
        let parting = d1.cross(d2).length_squared();
        let limit = 16.0 * tol * tol * d1.length_squared() * d2.length_squared();
        for (whole, ending) in [(pe1, pe2), (pe2, pe1)] {
            let e = self
                .proto_edge(ending)
                .ok_or(dangling("proto edge is deleted"))?;
            let mut near = false;
            for pv in [e.start_proto_vertex(), e.end_proto_vertex()] {
                let Some(end) = pv.and_then(|pv| self.proto_vertex(pv)) else {
                    continue;
                };
                let end = end.position();
                near |= p.distance(end) > tol && parting * p.distance_squared(end) <= limit;
            }
            if !near {
                continue;
            }
            for (pv, t) in self.ends_inside(k, geometry, whole, ending, None)? {
                let end = self
                    .proto_vertex(pv)
                    .ok_or(dangling("proto vertex is deleted"))?
                    .position();
                if p.distance(end) > tol && parting * p.distance_squared(end) <= limit {
                    return Ok(Some((whole == pe1, pv, t)));
                }
            }
        }
        Ok(None)
    }

    /// Not upstream (tangency-labs/solidcraft#40935): as [`Self::touch_at_an_end`], for a stretch
    /// from one pair of parameters to another (`range`) that the solver answers as an overlap.
    ///
    /// The stretch next to a touch is one end of an edge and, at its other end, a point inside
    /// both edges where they part. With `gap` the distance between them there, the tangents of a
    /// touch part by `2 · gap` over the stretch. Two edges that run together over most of the
    /// stretch first and part only then do so by more than `4 · gap`, and one that ends inside
    /// the other stops at an end of an edge: both are overlaps.
    ///
    /// # Errors
    ///
    /// Those of [`Self::ends_inside`]; a point or tangent that cannot be evaluated shows no
    /// touch.
    fn touching_stretch_at_an_end(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        [pe1, pe2]: [ProtoEdgeId; 2],
        range: [[f64; 2]; 2],
    ) -> Result<Option<(bool, ProtoVertexId, f64)>> {
        let tol = self.raw_tolerance();
        let at = |pe: ProtoEdgeId, t: f64| match self
            .proto_edge_evaluate(k, geometry, pe, t, true, true)
        {
            Ok((Some(p), Some(d))) => Ok(Some((p, d))),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            _ => Ok(None),
        };
        let mut ends = Vec::new();
        for pe in [pe1, pe2] {
            let e = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?;
            for pv in [e.start_proto_vertex(), e.end_proto_vertex()] {
                if let Some(v) = pv.and_then(|pv| self.proto_vertex(pv)) {
                    ends.push(v.position());
                }
            }
        }
        let [a, b] = range;
        for (near, far) in [(a, b), (b, a)] {
            let ([n1, _], [f1, f2]) = (near, far);
            let (Some((n, _)), Some((p, d1)), Some((q, d2))) =
                (at(pe1, n1)?, at(pe1, f1)?, at(pe2, f2)?)
            else {
                return Ok(None);
            };
            if ends.iter().any(|&end| p.distance(end) <= tol) {
                continue;
            }
            // |d1 × d2|² · length² against (4 · gap)² · |d1|² · |d2|²
            let parting = d1.cross(d2).length_squared() * p.distance_squared(n);
            let limit = 16.0 * p.distance_squared(q) * d1.length_squared() * d2.length_squared();
            let touches = parting <= limit;
            if !touches {
                continue;
            }
            for (whole, ending) in [(pe1, pe2), (pe2, pe1)] {
                for (pv, t) in self.ends_inside(k, geometry, whole, ending, None)? {
                    let end = self
                        .proto_vertex(pv)
                        .ok_or(dangling("proto vertex is deleted"))?
                        .position();
                    if n.distance(end) <= tol {
                        return Ok(Some((whole == pe1, pv, t)));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Not upstream (#22813): whether proto edges `pe1` and `pe2`, which meet at the
    /// proto vertices `shared` names (for each, whether it is the start of `pe1` and
    /// whether it is the start of `pe2`), leave one of them on the same side: their
    /// tangents there, each pointing away from the proto vertex into its edge, make an
    /// acute angle. Two edges that continue each other, or meet at a corner, leave a
    /// proto vertex they share at an obtuse angle and cannot overlap next to it; one that
    /// folds back along the other leaves it together with it, and the two may run within
    /// the tolerance of each other from there on, an overlap that
    /// [`Self::split_intersecting_proto_edges`] combines. A tangent that cannot be
    /// evaluated shows no fold.
    fn leave_a_proto_vertex_together(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe1: ProtoEdgeId,
        pe2: ProtoEdgeId,
        shared: &[(bool, bool)],
    ) -> Result<Option<(bool, bool)>> {
        let leaving = |pe: ProtoEdgeId, at_start: bool| -> Result<Option<Vec3>> {
            let iv = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?
                .xsect_interval();
            let t = if at_start { iv.min() } else { iv.max() };
            let tangent = match self.proto_edge_evaluate(k, geometry, pe, t, false, true) {
                Ok((_, Some(d))) => d,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                _ => return Ok(None),
            };
            Ok(Some(if at_start { tangent } else { -tangent }))
        };
        for &(at1, at2) in shared {
            if let (Some(d1), Some(d2)) = (leaving(pe1, at1)?, leaving(pe2, at2)?) {
                if d1.dot(d2) > 0.0 {
                    return Ok(Some((at1, at2)));
                }
            }
        }
        Ok(None)
    }

    /// Not upstream (#22813): combines proto edge `copy`, all of which lies within the
    /// tolerance of `other` from the proto vertex they share (at the start of `other` when
    /// `other_at_start`, else at its end), into that piece of `other`. `other` is split
    /// where the overlap ends (`range`, its parameters there, one of them at the shared
    /// proto vertex), that proto vertex is combined into the far end of `copy`, and the
    /// two, which then run between the same proto vertices, are combined
    /// ([`Self::combine_proto_edge`]): into `copy` when `keep_copy`, else into the piece,
    /// and the other one is removed (as [`Self::split_intersecting_proto_edges`] keeps the
    /// first proto edge of its pair, which its caller goes on with). Returns the curves
    /// deleted.
    ///
    /// # Errors
    ///
    /// Those of the split, the combines and the removal.
    fn combine_folded_copy(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        copy: ProtoEdgeId,
        other: ProtoEdgeId,
        other_at_start: bool,
        range: [f64; 2],
        keep_copy: bool,
    ) -> Result<Option<Vec<O>>> {
        let (shared, copy_start, copy_end) = {
            let o = self
                .proto_edge(other)
                .ok_or(dangling("proto edge is deleted"))?;
            let c = self
                .proto_edge(copy)
                .ok_or(dangling("proto edge is deleted"))?;
            let shared = if other_at_start {
                o.start_proto_vertex()
            } else {
                o.end_proto_vertex()
            };
            (shared, c.start_proto_vertex(), c.end_proto_vertex())
        };
        let far = if copy_start == shared {
            copy_end
        } else {
            copy_start
        };
        // where the overlap ends on `other`: the end of the range farther from the shared
        // proto vertex along it
        let iv = self
            .proto_edge(other)
            .ok_or(dangling("proto edge is deleted"))?
            .xsect_interval();
        let at_shared = if other_at_start { iv.min() } else { iv.max() };
        let [ta, tb] = range;
        let t = if (ta - at_shared).abs() >= (tb - at_shared).abs() {
            ta
        } else {
            tb
        };
        if !self.folded_copy_combines(k, &*geometry, [copy, other], shared, far, t)? {
            return Ok(None);
        }
        let (split_pv, upper) = self.proto_edge_split(k, geometry, other, t)?;
        let piece = if other_at_start {
            other
        } else {
            upper.unwrap_or(other)
        };
        let end_pv = self.which_pv_to_combine(k, &*geometry, piece, t, split_pv)?;
        self.combine_and_delete_pvs(far, end_pv)?;
        let (kept, gone) = if keep_copy {
            (copy, piece)
        } else {
            (piece, copy)
        };
        self.combine_proto_edge(k, &mut *geometry, kept, gone)?;
        self.remove_proto_edge(gone)?;
        self.forget_proto_edge(gone);
        Ok(Some(self.delete_proto_edge_object(gone)))
    }

    /// Not upstream (#22813): whether [`Self::combine_folded_copy`] can combine `copy`
    /// into the piece of `other` up to `t`, read before anything is changed (no
    /// classification either), so that a pair it cannot combine stays the no work it is
    /// upstream: both proto edges are listed by the manager and by the proto vertices at
    /// their ends, and hold definitions; `copy` runs from the shared proto vertex to
    /// another, `far`; every vertex definition of the shared proto vertex, of `far` and of
    /// the ends of `other` has the parameters of one of its classifications set (the
    /// split's new definition is placed from its classifications as they are,
    /// [`find_position_from_pcs`]); and where `other` is not split at `t`, an end of it
    /// other than the shared proto vertex holds the point there, which is then combined
    /// into `far`.
    ///
    /// # Errors
    ///
    /// Those that are [`SolidError::is_unported_or_cancelled`]; any other failure
    /// answers `false`.
    fn folded_copy_combines(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        [copy, other]: [ProtoEdgeId; 2],
        shared: Option<ProtoVertexId>,
        far: Option<ProtoVertexId>,
        t: f64,
    ) -> Result<bool> {
        let soft = |r: Result<bool>| match r {
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(false),
            ok => ok,
        };
        if shared.is_none() || far.is_none() || far == shared {
            return Ok(false);
        }
        for pe in [copy, other] {
            if !self.proto_edges().contains(&pe) {
                return Ok(false);
            }
            let Some(e) = self.proto_edge(pe) else {
                return Ok(false);
            };
            for pv in [e.start_proto_vertex(), e.end_proto_vertex()] {
                let listed = pv
                    .and_then(|pv| self.proto_vertex(pv))
                    .is_some_and(|v| v.proto_edges().contains(&pe));
                if !listed {
                    return Ok(false);
                }
            }
        }
        // the proto vertices the combine reads or places by their definitions: the split's
        // new vertex definition is placed from classifications as theirs are, which a
        // definition with neither classification's parameters set cannot be
        let ends = self
            .proto_edge(other)
            .map(|e| [e.start_proto_vertex(), e.end_proto_vertex()])
            .unwrap_or_default();
        for pv in [shared, far].into_iter().chain(ends) {
            let Some(v) = pv.and_then(|pv| self.proto_vertex(pv)) else {
                return Ok(false);
            };
            let placed = v.vertex_definitions().iter().all(|&vd| {
                self.vertex_def(vd).is_some_and(|d| {
                    d.brep_point_classif(1).are_parameters_set()
                        || d.brep_point_classif(2).are_parameters_set()
                })
            });
            if v.vertex_definitions().is_empty() || !placed {
                return Ok(false);
            }
        }
        for pe in [copy, other] {
            if self
                .proto_edge(pe)
                .is_none_or(|e| e.edge_definitions().is_empty())
            {
                return Ok(false);
            }
        }
        if soft(
            self.proto_edge_split_point(k, geometry, other, t)
                .map(|p| p.is_some()),
        )? {
            Ok(true)
        } else {
            // no split: the end of `other` that holds the point, which is combined into
            // `far`, is not the shared proto vertex
            let end = match self.which_pv_to_combine(k, geometry, other, t, None) {
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => None,
                Ok(pv) => pv,
            };
            Ok(end.is_some() && end != shared)
        }
    }

    /// Not upstream (#22813): whether an overlap from `ta` to `tb` along `pe` takes all of
    /// it: neither end is a point [`Self::proto_edge_split`] splits at, and they lie nearer
    /// different ends of the proto edge's interval.
    fn overlap_is_whole_edge(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
        ta: f64,
        tb: f64,
    ) -> Result<bool> {
        let iv = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .xsect_interval();
        let nearer_start = |t: f64| (t - iv.min()).abs() <= (iv.max() - t).abs();
        if nearer_start(ta) == nearer_start(tb) {
            return Ok(false);
        }
        Ok(self.proto_edge_split_point(k, geometry, pe, ta)?.is_none()
            && self.proto_edge_split_point(k, geometry, pe, tb)?.is_none())
    }

    /// Not upstream: of `pieces` (a proto edge and the pieces split off it so far in
    /// [`Self::split_intersecting_proto_edges`], all in its curve's parameters), the first
    /// not deleted whose interval holds `ta` and `tb`, each within `tol` of it (a negative
    /// `tol` asks for a value inside it by that much).
    fn piece_holding(
        &self,
        pieces: &[ProtoEdgeId],
        ta: f64,
        tb: f64,
        tol: f64,
    ) -> Option<ProtoEdgeId> {
        pieces.iter().copied().find(|&p| {
            self.proto_edge(p).is_some_and(|e| {
                let iv = e.xsect_interval();
                iv.contains_value(ta, tol) && iv.contains_value(tb, tol)
            })
        })
    }

    /// Whether an overlap from `ta` to `tb` along `pe` has both its ends at one end of
    /// `pe`: neither is a point [`Self::proto_edge_split`] splits at, and both lie nearer
    /// the same end of the proto edge's interval.
    fn overlap_collapses_to_an_end(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
        ta: f64,
        tb: f64,
    ) -> Result<bool> {
        let iv = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?
            .xsect_interval();
        let nearer_start = |t: f64| (t - iv.min()).abs() <= (iv.max() - t).abs();
        if nearer_start(ta) != nearer_start(tb) {
            return Ok(false);
        }
        Ok(self.proto_edge_split_point(k, geometry, pe, ta)?.is_none()
            && self.proto_edge_split_point(k, geometry, pe, tb)?.is_none())
    }

    /// The combine-and-delete step of `SplitIntersectingProtoEdges`: when both proto
    /// vertices exist and differ, combines the second into the first and deletes it.
    fn combine_and_delete_pvs(
        &mut self,
        pv1: Option<ProtoVertexId>,
        pv2: Option<ProtoVertexId>,
    ) -> Result<()> {
        if let (Some(a), Some(b)) = (pv1, pv2) {
            if a != b {
                self.combine_proto_vertex(a, b)?;
                self.pv_meta_mut(b)
                    .ok_or(dangling("proto vertex is deleted"))?
                    .clear_vertex_definitions();
                self.remove_proto_vertex(b)?;
                self.delete_proto_vertex_object(b);
            }
        }
        Ok(())
    }

    /// Not upstream: of the final vertices of the definitions `vds` in B-reps 1 and 2, those the
    /// B-rep had before the imprint (the definition's classification found the vertex). The
    /// imprint made every other one (a vertex loop, or the split of an edge). Read before any is
    /// glued: a definition takes over the vertex that stays, and its own classification does not
    /// say where that one came from.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted definition.
    fn own_final_vertices(&self, vds: &[Option<VertexDefId>]) -> Result<[Vec<O>; 2]> {
        let mut own = [Vec::new(), Vec::new()];
        for &vd in vds.iter().flatten() {
            let def = self
                .vertex_def(vd)
                .ok_or(dangling("vertex definition is deleted"))?;
            for (which, own) in [1, 2].into_iter().zip(&mut own) {
                if def.brep_point_classif(which).point_class() == PointClassType::Vertex {
                    own.extend(def.final_vertex(which));
                }
            }
        }
        Ok(own)
    }

    /// Read the proposed corner identifications before either operand is edited. A short
    /// chain may collapse to a corner, but two boundaries leaving it alongside each other
    /// on a common face must end at another identified corner. Otherwise the identification
    /// makes a partial coincidence, rather than removing a redundant split.
    ///
    /// Record those dependencies first, then remove inconsistent corners to a fixed point.
    /// This is the greatest subset satisfying all dependencies, independent of vertex,
    /// definition and operand visitation order. Cycles with no inconsistent end survive.
    /// A later reading may separate that subset only where distinct plane supports prove
    /// the walls apart; unresolved curved continuations leave the original refusal intact.
    fn inconsistent_glue_corners(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
    ) -> Result<Vec<ProtoVertexId>> {
        let mut dependencies = Vec::new();
        let mut unproved = Vec::new();
        for which in [1, 2] {
            // Only a corner of two or more vertices can depend on another, or be one that
            // is depended on. The rest are left out, so a B-rep without any costs one pass.
            let mut corners: Vec<(ProtoVertexId, Vec<Vec<VertexId>>)> = Vec::new();
            let mut corners_at: BTreeMap<VertexId, Vec<usize>> = BTreeMap::new();
            for &pv in self.proto_vertices() {
                let definitions = self
                    .proto_vertex(pv)
                    .ok_or(dangling("proto vertex is deleted"))?
                    .vertex_definitions();
                if definitions.len() < 2 {
                    continue;
                }
                let mut snaps = Vec::new();
                let mut owner = None;
                let mut groups: Vec<Vec<VertexId>> = Vec::new();
                for &vd in definitions {
                    let v = self
                        .vertex_def(vd)
                        .ok_or(dangling("vertex definition is deleted"))?
                        .final_vertex(which);
                    let snap = match v.and_then(|v| geometry.topology_entity(v)) {
                        Some((b, EntityRef::Vertex(id))) => {
                            owner = Some(b);
                            Some((id, b.vertex(id)?.point))
                        }
                        _ => None,
                    };
                    snaps.push(snap);
                }
                if let Some(b) = owner {
                    // Any definition may be listed first. Check each possible root with
                    // the same chain rule the edit uses, without moving a native vertex.
                    for root in 0..snaps.len() {
                        let ordered: Vec<_> = snaps
                            .iter()
                            .skip(root)
                            .chain(snaps.iter().take(root))
                            .copied()
                            .collect();
                        let (_, depths) = glue_chain(&ordered, |a, c| {
                            Ok(b.vertex(a)?.tolerance + b.vertex(c)?.tolerance)
                        })?;
                        let mut vertices = Vec::new();
                        for (snap, depth) in ordered.into_iter().zip(depths) {
                            if depth == usize::MAX {
                                continue;
                            }
                            if let Some((v, _)) = snap.filter(|(v, _)| !vertices.contains(v)) {
                                vertices.push(v);
                            }
                        }
                        vertices.sort_unstable();
                        if !groups.contains(&vertices) {
                            groups.push(vertices);
                        }
                    }
                }
                if groups.iter().any(|vertices| vertices.len() > 1) {
                    if let Some(first) = groups.first() {
                        for &v in first {
                            corners_at.entry(v).or_default().push(corners.len());
                        }
                    }
                    corners.push((pv, groups));
                }
            }
            if corners.is_empty() {
                continue;
            }
            // The same points on the other operand. An edge cut into this one lies on two
            // pieces of one face here; the wall that cut it is a face there.
            let mut mates: BTreeMap<VertexId, Vec<O>> = BTreeMap::new();
            for &pv in self.proto_vertices() {
                for &vd in self
                    .proto_vertex(pv)
                    .ok_or(dangling("proto vertex is deleted"))?
                    .vertex_definitions()
                {
                    let def = self
                        .vertex_def(vd)
                        .ok_or(dangling("vertex definition is deleted"))?;
                    if let (Some(own), Some(mate)) =
                        (def.final_vertex(which), def.final_vertex(3 - which))
                    {
                        if let Some((_, EntityRef::Vertex(id))) = geometry.topology_entity(own) {
                            mates.entry(id).or_default().push(mate);
                        }
                    }
                }
            }
            for (pv, vertices) in corners
                .iter()
                .flat_map(|(pv, groups)| groups.iter().map(|vertices| (*pv, vertices)))
            {
                // The handles of this operand resolve into the same B-rep. Resolve it
                // through a definition, rather than keeping references across any edits.
                let Some(b) = self
                    .proto_vertex(pv)
                    .into_iter()
                    .flat_map(super::p1::proto::ProtoVertex::vertex_definitions)
                    .filter_map(|&vd| self.vertex_def(vd)?.final_vertex(which))
                    .find_map(|v| geometry.topology_entity(v).map(|(b, _)| b))
                else {
                    continue;
                };
                for (i, &a) in vertices.iter().enumerate() {
                    for &c in vertices.iter().skip(i + 1) {
                        let reach = 2.0 * (b.vertex(a)?.tolerance + b.vertex(c)?.tolerance);
                        if b.vertex(a)?.point.distance(b.vertex(c)?.point) > reach {
                            continue;
                        }
                        for ea in crate::topology::vertex::edges(b, a, None)? {
                            let Some(va) = crate::topology::edge::other_vertex(b, ea, Some(a))?
                            else {
                                continue;
                            };
                            // An edge inside this corner's chain is squeezed, not a
                            // continuation of the corner into the rest of a face.
                            if vertices.contains(&va) {
                                continue;
                            }
                            let faces = crate::topology::edge::faces(b, ea, None)?;
                            for ec in crate::topology::vertex::edges(b, c, None)? {
                                let Some(vc) = crate::topology::edge::other_vertex(b, ec, Some(c))?
                                else {
                                    continue;
                                };
                                if va == vc || vertices.contains(&vc) {
                                    continue;
                                }
                                let other_faces = crate::topology::edge::faces(b, ec, None)?;
                                if !faces.iter().any(|f| other_faces.contains(f))
                                    || !boundaries_run_together(k, b, (ea, a), (ec, c), reach)?
                                {
                                    continue;
                                }
                                // Near continuations alone can be the two crossings of
                                // one curved wall. Keeping those apart can split connected
                                // material without changing its volume. Require distinct
                                // parallel supports for the walls leaving the common face.
                                let mut wall = false;
                                for &fa in faces.iter().filter(|f| !other_faces.contains(f)) {
                                    for &fc in other_faces.iter().filter(|f| !faces.contains(f)) {
                                        wall |= crate::topology::edge::separate_plane_supports(
                                            b, fa, fc,
                                        )?;
                                    }
                                }
                                if !wall {
                                    wall = separate_mate_walls(geometry, &mates, (a, va), (c, vc))?;
                                }
                                if !wall && !unproved.contains(&pv) {
                                    unproved.push(pv);
                                }
                                // Both ends must be in every group of a corner, so in its
                                // first one, which is the one it is found by.
                                let next: Vec<ProtoVertexId> = corners_at
                                    .get(&va)
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|&at| corners.get(at))
                                    .filter(|(_, groups)| {
                                        groups.iter().all(|vs| vs.contains(&va) && vs.contains(&vc))
                                    })
                                    .map(|&(candidate, _)| candidate)
                                    .collect();
                                dependencies.push((pv, next));
                            }
                        }
                    }
                }
            }
        }
        let separate = separate_glue_corners(&dependencies);
        // The dependency closure is one construction. Do not apply just its proved
        // portion: its other corners may depend on one of the unproved separations.
        if separate.iter().any(|pv| unproved.contains(pv)) {
            return Ok(Vec::new());
        }
        Ok(separate)
    }

    /// `SmProtoTopologyManager::GlueCoincidentBrepVertices()`: glues the final
    /// vertices of the vertex definitions of each proto vertex, squeezing or deleting
    /// the short edges between them, and drops the definitions that referred to what
    /// was deleted. Returns the curves deleted. `mates` is the intersector (`m_pTI`):
    /// its `GetOtherMate` and `RemoveRelationship` drop the relationships of deleted
    /// topology ([`Mates`]).
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted or unknown object; the failing status
    /// (`eRet`) of an edge deletion; [`SolidError::Unported`] for the callees listed
    /// in the module header.
    pub fn glue_coincident_brep_vertices(
        &mut self,
        k: &mut Kernel,
        brep: &mut (impl ProtoBrep<O> + BrepGlue<O>),
        mates: &mut dyn Mates<O>,
    ) -> Result<Vec<O>> {
        // statuses SMLib drops, passed on as the fork does (bcc6f01)
        let mut deleted_curves: Vec<O> = Vec::new();
        let pvs: Vec<ProtoVertexId> = self.proto_vertices().to_vec();
        // Main's gluing always gets the first try. In particular, separate definitions of
        // two nearby crossings can be the one corner that keeps the result connected.
        // Do not even query continuations in that try: the query spends fuel and fills caches.
        let separate = if k.contact_readings().glue_corners().separates() {
            self.inconsistent_glue_corners(k, &*brep)?
        } else {
            Vec::new()
        };

        // We need to check whether these are in any other ProtoVertices, ProtoEdges, or
        // ProtoFaces:
        let mut deleted_edges1: Vec<O> = Vec::new();
        let mut deleted_edges2: Vec<O> = Vec::new();
        let mut ret: Result<()> = Ok(());

        // Not upstream (tangency-labs/solidcraft#37090): snapshot edges that are ALREADY
        // closed self-loops at any proto-vertex endpoint BEFORE any vertex gluing runs, so the
        // post-glue sweep never touches pre-existing small closed features of the input B-reps
        // (cone tips, pins, holes, small rims), while still collapsing edges closed by gluing
        // (even across multiple proto vertices) and self-loops newly created by
        // `brep_make_edge_in_face`.
        let mut preexisting_closed1: Vec<O> = Vec::new();
        let mut preexisting_closed2: Vec<O> = Vec::new();
        for &pv in &pvs {
            let vds_slice = self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?
                .vertex_definitions();
            for &vd in vds_slice {
                for which in [1_i32, 2_i32] {
                    if let Some(v) = self
                        .vertex_def(vd)
                        .ok_or(dangling("vertex definition is deleted"))?
                        .final_vertex(which)
                    {
                        let list = if which == 1 {
                            &mut preexisting_closed1
                        } else {
                            &mut preexisting_closed2
                        };
                        for e in brep.vertex_common_edges(v, v)? {
                            if !list.contains(&e) {
                                list.push(e);
                            }
                        }
                    }
                }
            }
        }
        let mut any_merged_ever1 = false;
        let mut any_merged_ever2 = false;

        for &pv in &pvs {
            let mut vds: Vec<Option<VertexDefId>> = self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?
                .vertex_definitions()
                .iter()
                .map(|&v| Some(v))
                .collect();
            let num_vds = vds.len();
            if num_vds < 2 {
                continue;
            }
            k.contact_readings().glue_corners().note_group();
            // Only after the whole first Boolean was refused, keep this inconsistent
            // corner's definitions and both operands intact. Squeezing only one side
            // would still identify the separate walls later.
            if separate.contains(&pv) {
                k.contact_readings().glue_corners().note_separate();
                continue;
            }

            let [own1, own2] = self.own_final_vertices(&vds)?;

            // Glue the first VD to all others.
            let vd1 = vds
                .first()
                .copied()
                .flatten()
                .ok_or(dangling("vertex definition is null"))?;

            // Keep track deleted Vertices and corresponding VD
            let mut deleted_v1: Vec<Option<O>> = vec![None; num_vds];
            let mut deleted_v2: Vec<Option<O>> = vec![None; num_vds];

            // Not upstream (#18274, #38184): per B-rep and definition, read before any vertex of
            // this proto vertex is glued: the final vertex, where it is, and whether it is that
            // B-rep's own at the end of a seam edge. B-rep 1 is glued through before B-rep 2, so
            // by then what the rule for the vertex that stays asks of the other B-rep is gone.
            let mut before: [Vec<Option<(O, Point3, bool)>>; 2] = [Vec::new(), Vec::new()];
            for ((which, own), side) in [1, 2].into_iter().zip([&own1, &own2]).zip(&mut before) {
                for slot in &vds {
                    let vertex = slot
                        .and_then(|vd| self.vertex_def(vd))
                        .and_then(|def| def.final_vertex(which));
                    side.push(match vertex {
                        Some(v) => {
                            let on_seam = own.contains(&v) && ends_seam(&*brep, v)?;
                            Some((v, brep.vertex_point(v)?, on_seam))
                        }
                        None => None,
                    });
                }
            }

            // Not upstream (tangency-labs/solidcraft#37090): compute the connected component
            // of `vd1` under the pre-glue `dist <= xs` relation in each B-rep (capped at
            // `2 * xs` from `vd1`), and visit `vd1`'s closer hops first. Moving `vd1` during
            // an earlier glue otherwise leaves a third vertex of the same proto vertex (within
            // `xs` of the intermediate vertex before the move) unglued beside it.
            let mut chain_span: [Vec<Option<f64>>; 2] = [vec![None; num_vds], vec![None; num_vds]];
            let mut hop_depth: [Vec<usize>; 2] =
                [vec![usize::MAX; num_vds], vec![usize::MAX; num_vds]];
            for (side_idx, which) in [1_i32, 2_i32].into_iter().enumerate() {
                let mut snaps: Vec<Option<(O, Point3)>> = Vec::new();
                for slot in &vds {
                    let entry = match slot
                        .and_then(|vd| self.vertex_def(vd).and_then(|d| d.final_vertex(which)))
                    {
                        Some(v) => Some((v, brep.vertex_point(v)?)),
                        None => None,
                    };
                    snaps.push(entry);
                }
                let (spans, depths) = glue_chain(&snaps, |a, b| xsect_tol(brep, a, b))?;
                if let Some(row) = chain_span.get_mut(side_idx) {
                    *row = spans;
                }
                if let Some(row) = hop_depth.get_mut(side_idx) {
                    *row = depths;
                }
            }
            let final_of = |s: &Self, vd: VertexDefId, which: i32| -> Result<Option<O>> {
                Ok(s.vertex_def(vd)
                    .ok_or(dangling("vertex definition is deleted"))?
                    .final_vertex(which))
            };
            let in_deleted = |list: &[Option<O>], v: O| list.contains(&Some(v));
            let mut was_deleted: [Vec<bool>; 2] = [vec![false; num_vds], vec![false; num_vds]];

            // Process Brep 1 then Brep 2, each in its own BFS hop order so intermediate
            // vertices along a `<= xs` chain are squeezed before farther ones.
            for (side_idx, which) in [1_i32, 2_i32].into_iter().enumerate() {
                let mut side_order: Vec<usize> = (1..num_vds).collect();
                side_order.sort_by_key(|&j| {
                    let depth = hop_depth
                        .get(side_idx)
                        .and_then(|row| row.get(j))
                        .copied()
                        .unwrap_or(usize::MAX);
                    (depth, j)
                });
                for jj in side_order {
                    let vd2 = vds
                        .get(jj)
                        .copied()
                        .flatten()
                        .ok_or(dangling("vertex definition is null"))?;
                    let Some(v1) = final_of(self, vd1, which)? else {
                        continue;
                    };
                    let (deleted_v, deleted_e) = if which == 1 {
                        (&mut deleted_v1, &mut deleted_edges1)
                    } else {
                        (&mut deleted_v2, &mut deleted_edges2)
                    };
                    if in_deleted(deleted_v, v1) {
                        continue;
                    }
                    let Some(v2) = final_of(self, vd2, which)? else {
                        continue;
                    };
                    if in_deleted(deleted_v, v2) {
                        self.vd_meta_mut(vd2)
                            .ok_or(dangling("vertex definition is deleted"))?
                            .set_final_vertex(which, None);
                        if let Some(flag) = was_deleted
                            .get_mut(side_idx)
                            .and_then(|row| row.get_mut(jj))
                        {
                            *flag = true;
                        }
                        continue;
                    }
                    let dist = vertex_distance(brep, v1, v2)?;
                    let xs = xsect_tol(brep, v1, v2)?;
                    let p1 = brep.vertex_point(v1)?;
                    let p2 = brep.vertex_point(v2)?;
                    let dist_slack = EFF_ZERO * (1.0 + p1.length().max(p2.length()));
                    let chained_span = chain_span
                        .get(side_idx)
                        .and_then(|row| row.get(jj))
                        .copied()
                        .flatten();
                    if chained_span.is_none() && dist > xs + dist_slack {
                        continue;
                    }
                    let edges = brep.vertex_common_edges(v1, v2)?;
                    // Not upstream (#18274): the vertex that stays is
                    // the first definition's, unless only the other is the operand's own
                    // vertex at the end of a seam edge (a definition found it there,
                    // `own_final_vertices`): a seam's vertex keeps its place on the seam
                    // (`resolve_vertex_definition`), and the edges of the one squeezed or
                    // glued away come to it.
                    // Not upstream (#38184): the same for the vertex that stands for a seam's
                    // vertex of the other B-rep. The two become one vertex of the result, so
                    // of two vertices the imprint made here (each at its definition's
                    // position) the one placed on that seam stays. The first one made stayed
                    // before: the end of a closed rim's own curve, beside the seam by up to
                    // the rim's tolerance, took the place of the rim's vertex on the seam.
                    // Both definitions can have that seam's vertex: the end of the rim's
                    // curve is on the rim's edge, within the tolerance of its vertex, so the
                    // imprint split nothing there and took the vertex. Then the nearer of the
                    // two vertices to it stays.
                    let [before1, before2] = &before;
                    let (own_vertices, here, there) = if which == 1 {
                        (&own1, before1, before2)
                    } else {
                        (&own2, before2, before1)
                    };
                    let was = |v: O| here.iter().flatten().find(|b| b.0 == v).copied();
                    let on_own_seam = |v: O| was(v).is_some_and(|(_, _, on_seam)| on_seam);
                    // the seam's vertex of the other B-rep that a definition with `v` has
                    let stands_for = |v: O| {
                        here.iter().zip(there).find_map(|(h, t)| match (h, t) {
                            (Some(h), Some(t)) if h.0 == v && t.2 => Some(*t),
                            _ => None,
                        })
                    };
                    let keep_second = if on_own_seam(v1) || on_own_seam(v2) {
                        !on_own_seam(v1)
                    } else if own_vertices.contains(&v1) || own_vertices.contains(&v2) {
                        false
                    } else {
                        match (stands_for(v1), stands_for(v2)) {
                            (None, Some(_)) => true,
                            (Some((seam, at, _)), Some((other_seam, _, _))) => {
                                let off = |v: O| was(v).map(|(_, p, _)| p.distance(at));
                                seam == other_seam
                                    && matches!((off(v1), off(v2)), (Some(a), Some(b)) if b < a)
                            }
                            _ => false,
                        }
                    };
                    let (keep, gone) = if keep_second { (v2, v1) } else { (v1, v2) };
                    let mut merge_away =
                        |s: &mut Self, deleted_v: &mut [Option<O>]| -> Result<()> {
                            if which == 1 {
                                any_merged_ever1 = true;
                            } else {
                                any_merged_ever2 = true;
                            }
                            set_slot(deleted_v, jj, gone);
                            if keep_second {
                                s.vd_meta_mut(vd1)
                                    .ok_or(dangling("vertex definition is deleted"))?
                                    .set_final_vertex(which, Some(keep));
                            }
                            s.vd_meta_mut(vd2)
                                .ok_or(dangling("vertex definition is deleted"))?
                                .set_final_vertex(which, None);
                            Ok(())
                        };
                    if edges.is_empty() {
                        if v1 != v2 {
                            brep.glue_vertices(k, self.which_brep(which), keep, gone, None)?;
                            merge_away(self, deleted_v)?;
                            if let Some(flag) = was_deleted
                                .get_mut(side_idx)
                                .and_then(|row| row.get_mut(jj))
                            {
                                *flag = true;
                            }
                        }
                    } else {
                        for &edge in &edges {
                            // UB-241 (SolidCraft fix, tangency-labs/smlib da8d05e): stop
                            // before the GlueVertices path; the delete branch runs as
                            // upstream.
                            let merged = deleted_v.get(jj).copied().flatten() == Some(gone);
                            let curve_handle =
                                brep.edge_curve(edge).ok_or(dangling("edge is unknown"))?;
                            let ivl = brep
                                .edge_interval(edge)
                                .ok_or(dangling("edge is unknown"))?;
                            let curve = curve_of(brep, curve_handle)?;
                            let len = curve.approximate_length(k, &ivl, 5, false)?.0;
                            let c0 = curve.evaluate_point(k, ivl.min())?;
                            let c1 = curve.evaluate_point(k, ivl.max())?;
                            let end_slack = min2(
                                p1.distance(c0) + p2.distance(c1),
                                p1.distance(c1) + p2.distance(c0),
                            )
                            .min(xs);
                            let squeeze_limit =
                                (max2(xs, chained_span.unwrap_or(0.0)) + end_slack) * 1.05;
                            if len < squeeze_limit {
                                if merged && brep.edge_other_vertex(edge, Some(keep))? != Some(keep)
                                {
                                    break;
                                }
                                // If any to-be-deleted topology is mated, remove the
                                // relationship when done.
                                let edge_mate = mates
                                    .other_mate(edge)
                                    .filter(|m| m.class_kind() == ClassObjectKind::Edge);
                                let vertex_mate = mates
                                    .other_mate(gone)
                                    .filter(|m| m.class_kind() == ClassObjectKind::Vertex);
                                let other_vtx = brep.edge_other_vertex(edge, Some(keep))?;
                                let squeezed_vertex = other_vtx != Some(keep);
                                let closed_pinch = if squeezed_vertex {
                                    false
                                } else {
                                    is_closed_pinch_edge(&*brep, edge)?
                                };
                                if !squeezed_vertex && !closed_pinch {
                                    // Never delete a closed edge that separates two distinct
                                    // multi-edge faces: `delete_edge` would merge one face's
                                    // boundary onto the other face's surface.
                                    if separates_multi_edge_faces(&*brep, edge)? {
                                        continue;
                                    }
                                }
                                let stat = if squeezed_vertex {
                                    // deletes `gone`
                                    let r = brep.brep_squeeze_edge(
                                        k,
                                        self.which_brep(which),
                                        edge,
                                        keep,
                                    );
                                    merge_away(self, deleted_v)?;
                                    r
                                } else if closed_pinch {
                                    brep.collapse_closed_edge(k, self.which_brep(which), edge)
                                } else {
                                    // Can't call SqueezeEdge() on a closed loop edge; deleting it
                                    // removes no vertex unless an earlier edge already squeezed one.
                                    brep.delete_edge(k, self.which_brep(which), edge)
                                };
                                deleted_e.push(edge);
                                match stat {
                                    Ok(()) => {
                                        if squeezed_vertex {
                                            if let Some(flag) = was_deleted
                                                .get_mut(side_idx)
                                                .and_then(|row| row.get_mut(jj))
                                            {
                                                *flag = true;
                                            }
                                            if let Some(m) = vertex_mate {
                                                mates.remove_relationship(gone, m)?;
                                            }
                                        }
                                        if let Some(m) = edge_mate {
                                            mates.remove_relationship(edge, m)?;
                                        }
                                        let found =
                                            self.find_edge_definition_from_edge(Some(edge), which)?;
                                        if let Some(ed) = found {
                                            let d = self
                                                .ed_meta_mut(ed)
                                                .ok_or(dangling("edge definition is deleted"))?;
                                            if which == 1 {
                                                // the curve may have been deleted [B673]
                                                if curve_handle == d.xsect_curve_3d() {
                                                    d.set_xsect_curve_3d(None);
                                                }
                                            } else {
                                                // IntCurve3d is a Brep1 object [B673]
                                                d.set_xsect_curve_3d(None);
                                            }
                                            d.set_xsect_curve_uv(1, None);
                                            d.set_xsect_curve_uv(2, None);
                                            // Don't remove the PE if empty.
                                            self.remove_edge_definition(ed, false)?;
                                            deleted_curves.extend(
                                                self.ed_meta_mut(ed)
                                                    .ok_or(dangling("edge definition is deleted"))?
                                                    .destruct(),
                                            );
                                            deleted_curves.extend(self.delete_edge_definition(ed));
                                        }
                                    }
                                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                    Err(e) => ret = Err(e),
                                }
                            } else {
                                // UB-241: stop before GlueVertices
                                if merged {
                                    break;
                                }
                                // coincident Vertices connected by a long Edge: Glue.
                                if v1 != v2 {
                                    brep.glue_vertices(
                                        k,
                                        self.which_brep(which),
                                        keep,
                                        gone,
                                        None,
                                    )?;
                                    merge_away(self, deleted_v)?;
                                    if let Some(flag) = was_deleted
                                        .get_mut(side_idx)
                                        .and_then(|row| row.get_mut(jj))
                                    {
                                        *flag = true;
                                    }
                                }
                            }
                        }
                    }
                }
                // Not upstream (tangency-labs/solidcraft#37090): after merging this proto
                // vertex's vertices on side `which` onto the survivor `keep`, remove any
                // short closed 1-edge loop remaining at `keep` that was either closed by this
                // vertex merge (`any_merged && !preexisting_closed`) or newly imprinted as a
                // self-loop by `brep_make_edge_in_face` (`is_imprinted_edge`). Pre-existing
                // small real closed features of the input B-rep (cone tips, pins, holes,
                // small rims) satisfy neither predicate and are left untouched.
                if let Some(keep) = final_of(self, vd1, which)? {
                    let deleted_v = if which == 1 { &deleted_v1 } else { &deleted_v2 };
                    if !in_deleted(deleted_v, keep) {
                        let deleted_e = if which == 1 {
                            &mut deleted_edges1
                        } else {
                            &mut deleted_edges2
                        };
                        let keep_pt = brep.vertex_point(keep)?;
                        let keep_tol = brep.topology_tolerance(keep).unwrap_or(0.0);
                        let max_span = chain_span
                            .get(side_idx)
                            .into_iter()
                            .flat_map(|row| row.iter())
                            .flatten()
                            .copied()
                            .fold(0.0_f64, max2);
                        let loop_edges = brep.vertex_common_edges(keep, keep)?;
                        for edge in loop_edges {
                            if deleted_e.contains(&edge)
                                || brep.edge_other_vertex(edge, Some(keep))? != Some(keep)
                            {
                                continue;
                            }
                            let (merged_on_side, preexisting_on_side) = if which == 1 {
                                (any_merged_ever1, &preexisting_closed1)
                            } else {
                                (any_merged_ever2, &preexisting_closed2)
                            };
                            let closed_by_glue =
                                merged_on_side && !preexisting_on_side.contains(&edge);
                            let newly_imprinted = self.is_imprinted_edge(which, edge);
                            if !(closed_by_glue || newly_imprinted) {
                                continue;
                            }
                            let closed_pinch = is_closed_pinch_edge(&*brep, edge)?;
                            if !closed_pinch && separates_multi_edge_faces(&*brep, edge)? {
                                continue;
                            }
                            let Some(curve_handle) = brep.edge_curve(edge) else {
                                continue;
                            };
                            let Some(ivl) = brep.edge_interval(edge) else {
                                continue;
                            };
                            let curve = curve_of(brep, curve_handle)?;
                            let Some(curve_box) = (match curve.certified_bounding_box(k, &ivl) {
                                Ok(b) => b,
                                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                Err(_) => None,
                            }) else {
                                continue;
                            };
                            let reach = (max2(2.0 * keep_tol, max_span) + keep_tol) * 1.05;
                            let enclosed = curve_box.corners().into_iter().all(|c| {
                                c.distance(keep_pt)
                                    + crate::nurbs::math::gamma(8) * (c.length() + keep_pt.length())
                                    <= reach
                            });
                            if !enclosed {
                                continue;
                            }
                            let edge_mate = mates
                                .other_mate(edge)
                                .filter(|m| m.class_kind() == ClassObjectKind::Edge);
                            let stat = if closed_pinch {
                                brep.collapse_closed_edge(k, self.which_brep(which), edge)
                            } else {
                                brep.delete_edge(k, self.which_brep(which), edge)
                            };
                            deleted_e.push(edge);
                            match stat {
                                Ok(()) => {
                                    if let Some(m) = edge_mate {
                                        mates.remove_relationship(edge, m)?;
                                    }
                                    if let Some(ed) =
                                        self.find_edge_definition_from_edge(Some(edge), which)?
                                    {
                                        let d = self
                                            .ed_meta_mut(ed)
                                            .ok_or(dangling("edge definition is deleted"))?;
                                        if which == 1 {
                                            if curve_handle == d.xsect_curve_3d() {
                                                d.set_xsect_curve_3d(None);
                                            }
                                        } else {
                                            d.set_xsect_curve_3d(None);
                                        }
                                        d.set_xsect_curve_uv(1, None);
                                        d.set_xsect_curve_uv(2, None);
                                        self.remove_edge_definition(ed, false)?;
                                        deleted_curves.extend(
                                            self.ed_meta_mut(ed)
                                                .ok_or(dangling("edge definition is deleted"))?
                                                .destruct(),
                                        );
                                        deleted_curves.extend(self.delete_edge_definition(ed));
                                    }
                                }
                                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                Err(e) => ret = Err(e),
                            }
                        }
                    }
                }
            }
            for jj in 1..num_vds {
                let d0 = was_deleted
                    .first()
                    .and_then(|row| row.get(jj))
                    .copied()
                    .unwrap_or(false);
                let d1 = was_deleted
                    .get(1)
                    .and_then(|row| row.get(jj))
                    .copied()
                    .unwrap_or(false);
                if d0 || d1 {
                    if let Some(vd2) = vds.get(jj).copied().flatten() {
                        self.pv_remove_vertex_def(pv, vd2)?;
                        if let Some(slot) = vds.get_mut(jj) {
                            *slot = None;
                        }
                        self.delete_vertex_definition(vd2);
                    }
                }
            }

            // Check for stale Brep topology: we might have deleted some Final SmVerts
            // that are pointed to by other PVs.
            let del1: Vec<O> = deleted_v1.iter().flatten().copied().collect();
            let del2: Vec<O> = deleted_v2.iter().flatten().copied().collect();
            if !del1.is_empty() || !del2.is_empty() {
                for &this_pv in &pvs {
                    let defs: Vec<VertexDefId> = self
                        .proto_vertex(this_pv)
                        .ok_or(dangling("proto vertex is deleted"))?
                        .vertex_definitions()
                        .to_vec();
                    let mut keep = Vec::with_capacity(defs.len());
                    for vd in defs {
                        let d = self
                            .vertex_def(vd)
                            .ok_or(dangling("vertex definition is deleted"))?;
                        let hit = d.final_vertex(1).is_some_and(|v| del1.contains(&v))
                            || d.final_vertex(2).is_some_and(|v| del2.contains(&v));
                        if hit {
                            self.delete_vertex_definition(vd);
                        } else {
                            keep.push(vd);
                        }
                    }
                    self.pv_set_vertex_defs(this_pv, keep)?;
                }
            }

            // Also have to check deleted SmEdges.
            if !deleted_edges1.is_empty() || !deleted_edges2.is_empty() {
                let pes: Vec<ProtoEdgeId> = self.proto_edges().to_vec();
                for &this_pe in &pes {
                    let mut mm = 0;
                    loop {
                        let list = self
                            .proto_edge(this_pe)
                            .ok_or(dangling("proto edge is deleted"))?
                            .edge_definitions();
                        let Some(&ed) = list.get(mm) else { break };
                        let d = self
                            .edge_def(ed)
                            .ok_or(dangling("edge definition is deleted"))?;
                        let hit = d.final_edge(1).is_some_and(|e| deleted_edges1.contains(&e))
                            || d.final_edge(2).is_some_and(|e| deleted_edges2.contains(&e));
                        if hit {
                            self.pe_remove_edge_def(this_pe, ed)?;
                            // No Destruct(): this EdgeDefinition was imprinted, so its
                            // curves belong to the Breps' Edges (the deleted Edge took
                            // its own along). The destructor deletes only the curves no
                            // Brep took.
                            deleted_curves.extend(self.delete_edge_definition(ed));
                        }
                        // (the index advances past the element that moved down)
                        mm += 1;
                    }
                }

                // ... and ProtoFaces have EdgeDefinitions too. Not upstream: each coincident
                // proto edge is taken once, however many proto faces list it, and every
                // definition on a deleted edge goes. Upstream takes an edge once per proto
                // face that lists it and, as above, steps past the definition that moves
                // down after a removal, so how many of such definitions went hung on how the
                // proto faces had been split (`update_faces` no longer splits them).
                let mut coinc: Vec<ProtoEdgeId> = Vec::new();
                let mut seen = BTreeSet::new();
                for &this_pf in self.proto_faces() {
                    let listed = self
                        .proto_face(this_pf)
                        .ok_or(dangling("proto face is deleted"))?
                        .coinc_proto_edges();
                    coinc.extend(listed.iter().copied().filter(|&pe| seen.insert(pe)));
                }
                for this_pe in coinc {
                    let mut nn = 0;
                    loop {
                        let list = self
                            .proto_edge(this_pe)
                            .ok_or(dangling("proto edge is deleted"))?
                            .edge_definitions();
                        let Some(&ed) = list.get(nn) else { break };
                        let d = self
                            .edge_def(ed)
                            .ok_or(dangling("edge definition is deleted"))?;
                        let hit = d.final_edge(1).is_some_and(|e| deleted_edges1.contains(&e))
                            || d.final_edge(2).is_some_and(|e| deleted_edges2.contains(&e));
                        if hit {
                            self.remove_edge_definition(ed, false)?;
                            // the next definition moved down into this slot
                            let still = self
                                .proto_edge(this_pe)
                                .ok_or(dangling("proto edge is deleted"))?
                                .edge_definitions()
                                .get(nn)
                                == Some(&ed);
                            if !still {
                                continue;
                            }
                        }
                        nn += 1;
                    }
                }
            }
        }

        ret.map(|()| deleted_curves)
    }

    /// `SmProtoTopologyManager::ResolveOverlappingProtoEdges()`: replaces each group of
    /// overlapping proto edges with the non-overlapping proto edges of the coincident
    /// curve classified against the source faces. Returns the curves deleted.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted or null object or an edge without
    /// faces or curve; [`SolidError::Unported`] for the callees listed in the module
    /// header.
    pub fn resolve_overlapping_proto_edges(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ti_approx_tol_3d: f64,
    ) -> Result<Vec<O>> {
        // statuses SMLib drops, passed on as the fork does (bcc6f01)
        let mut deleted_curves: Vec<O> = Vec::new();
        let tol = self.raw_tolerance();

        // For each PE (at least one of the SrcTopos should be an edge.)
        let mut ii = 0usize;
        // groups replaced so far and the most allowed (not upstream: HANG-51, see the
        // module deviations)
        let mut groups_resolved = 0usize;
        let max_groups = OVERLAP_GROUPS_PER_PROTO_EDGE
            .saturating_mul(self.proto_edges().len())
            .saturating_add(MAX_OVERLAP_GROUPS_BASE);
        // repeat the index when the list was changed by removing a group
        while let Some(&pe) = self.proto_edges().get(ii) {
            let mut group = self.overlapping_pe_group(pe)?;
            let found_group = !group.is_empty();

            // skip PEs not in a Overlapping PE Group
            if !found_group {
                ii += 1;
                continue;
            }
            groups_resolved += 1;
            if groups_resolved > max_groups {
                return Err(SolidError::invalid_input(
                    OP_RESOLVE_OVERLAPPING,
                    "overlapping proto edge groups keep re-forming (HANG-51)",
                ));
            }

            // lowest topology search locals
            let mut topo1: Option<O> = None;
            let mut topo2: Option<O> = None;
            let mut dim1: u64 = 3;
            let mut dim2: u64 = 3;

            // For every Overlap PE: save lowest order SrcTopology
            for &overlap in &group {
                let eds = self
                    .proto_edge(overlap)
                    .ok_or(dangling("proto edge is deleted"))?
                    .edge_definitions();
                // Empty ProtoEdges are not a problem. Arbitrary: use the 1st EdgeDef.
                let Some(&first) = eds.first() else { continue };
                let d = self
                    .edge_def(first)
                    .ok_or(dangling("edge definition is deleted"))?;
                let t1 = as_topology(d.src_topo(1));
                let t2 = as_topology(d.src_topo(2));
                let this_dim1 = dimension(t1)?;
                let this_dim2 = dimension(t2)?;
                if this_dim1 == 0 {
                } else if this_dim1 < dim1 {
                    dim1 = this_dim1;
                    topo1 = t1;
                }
                if this_dim2 == 0 {
                } else if this_dim2 < dim2 {
                    dim2 = this_dim2;
                    topo2 = t2;
                }
            }

            // Not upstream (#17527): a group on an edge of one B-rep and a face of the other
            // is replaced by the edge's curve classified against that face, every piece of the
            // edge that lies in the face. Every other proto edge all of whose definitions lie on
            // that edge and in that face is one of those pieces again, and goes with the group.
            self.absorb_pieces_of_edge_in_face(&mut group, topo1, topo2)?;

            // Not upstream (#18927): a step that fails once the group is being taken out
            // refuses the operation. Upstream drops that status (and the caller only warns),
            // which leaves the group's proto edges deleted with no replacement, or with
            // replacements classified on part of the curve only: the Boolean then builds
            // a body with gaps or partly coincident edges.
            if let Err(cause) = self.replace_overlap_group(
                k,
                &mut *geometry,
                ti_approx_tol_3d,
                tol,
                &group,
                (topo1, topo2),
                &mut deleted_curves,
            ) {
                return Err(self.refuse_unreplaced_group(cause));
            }
        }

        Ok(deleted_curves)
    }

    /// Not upstream (#18927): the error that refuses the operation when replacing an
    /// overlapping proto edge group failed part way. A port-side error (unported,
    /// cancelled, preparation required) is returned as it is; any other becomes the cause
    /// of a [`BooleanFailure::OverlapGroupNotReplaced`], which is also kept for the
    /// Boolean ([`ProtoTopologyManager::take_self_loop_refusal`]): it must not go on from
    /// the half-replaced intersection.
    fn refuse_unreplaced_group(&mut self, cause: SolidError) -> SolidError {
        if cause.is_unported_or_cancelled()
            || matches!(cause, SolidError::PreparationRequired { .. })
        {
            return cause;
        }
        let refusal = Failure::new(
            OP_RESOLVE_OVERLAPPING,
            BooleanFailure::OverlapGroupNotReplaced,
        )
        .caused_by(cause)
        .into_error();
        self.note_self_loop_refusal(refusal.clone());
        refusal
    }

    /// The part of `SmProtoTopologyManager::ResolveOverlappingProtoEdges()` that takes the proto
    /// edges of `group` out: out of the proto faces' coincident lists, their edge definitions
    /// and the proto edges deleted, and the proto vertices left without proto edges with them.
    /// The curves deleted are added to `deleted_curves`. Returns every proto face that listed
    /// a proto edge of the group as coincident.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object.
    fn take_out_proto_edges(
        &mut self,
        group: &[ProtoEdgeId],
        deleted_curves: &mut Vec<O>,
    ) -> Result<Vec<ProtoFaceId>> {
        // PFs keep a list of coincident PEs. Check every ProtoFace: the group can be
        // coincident with more than one, and its PEs are deleted below.
        // every ProtoFace that listed a PE of the group
        let mut replace_pfs: Vec<ProtoFaceId> = Vec::new();
        let pfs: Vec<ProtoFaceId> = self.proto_faces().to_vec();
        for &pf in &pfs {
            let face = self
                .proto_face_mut(pf)
                .ok_or(dangling("proto face is deleted"))?;
            let list = face.coinc_proto_edges_mut();
            let size = list.len();
            list.retain(|p| !group.contains(p));
            if list.len() != size {
                replace_pfs.push(pf);
            }
        }

        // Delete all OverlappingPE->EdgeDef and any PV that has no remaining PEs
        let mut overlap_pvs: Vec<ProtoVertexId> = Vec::new();
        for &overlap in group {
            let (start, end, eds) = {
                let e = self
                    .proto_edge(overlap)
                    .ok_or(dangling("proto edge is deleted"))?;
                (
                    e.start_proto_vertex(),
                    e.end_proto_vertex(),
                    e.edge_definitions().to_vec(),
                )
            };
            let start = start.ok_or(dangling("proto edge has no start proto vertex"))?;
            let end = end.ok_or(dangling("proto edge has no end proto vertex"))?;
            if !overlap_pvs.contains(&start) {
                overlap_pvs.push(start);
            }
            if !overlap_pvs.contains(&end) {
                overlap_pvs.push(end);
            }

            // Remove and delete all EdgeDefs from this OverlappingPE
            for ed in eds {
                self.remove_edge_definition(ed, false)?;
                deleted_curves.extend(
                    self.ed_meta_mut(ed)
                        .ok_or(dangling("edge definition is deleted"))?
                        .destruct(),
                );
                deleted_curves.extend(self.delete_edge_definition(ed));
            }

            // remove PE from End and Start ProtoVertex->PE list
            self.pv_meta_mut(start)
                .ok_or(dangling("proto vertex is deleted"))?
                .remove_proto_edge(overlap)?;
            self.pv_meta_mut(end)
                .ok_or(dangling("proto vertex is deleted"))?
                .remove_proto_edge(overlap)?;

            // remove the OverlappingPEs from this PE; clear the end vertices
            {
                let e = self
                    .pe_meta_mut(overlap)
                    .ok_or(dangling("proto edge is deleted"))?;
                e.clear_overlapping_pes();
                e.set_start_proto_vertex(None);
                e.set_end_proto_vertex(None);
            }

            // remove OverlapPE from ProtoTopoMgr, then delete it
            self.remove_proto_edge(overlap)?;
            self.forget_proto_edge(overlap);
            deleted_curves.extend(self.delete_proto_edge_object(overlap));
        }

        // for every accumulated end ProtoVertex with no other PEs, delete it after
        // removing and deleting all its VertexDefs
        for &opv in &overlap_pvs {
            let v = self
                .proto_vertex(opv)
                .ok_or(dangling("proto vertex is deleted"))?;
            if v.num_proto_edges() == 0 {
                let vds: Vec<VertexDefId> = v.vertex_definitions().to_vec();
                for vd in vds {
                    // TRUE = delete ProtoVertexOwner when its count goes to zero
                    self.remove_vertex_definition(vd, true)?;
                    self.delete_vertex_definition(vd);
                }
            }
        }
        Ok(replace_pfs)
    }

    /// The part of `SmProtoTopologyManager::ResolveOverlappingProtoEdges()` that replaces
    /// one overlapping proto edge `group` whose lowest source topologies are `topos`: takes
    /// the group out of the proto faces' coincident lists, deletes its proto edges, their
    /// edge definitions and the proto vertices left without proto edges, classifies the
    /// coincident curve against the source faces and makes the proto edges of the
    /// classification. The curves deleted are added to `deleted_curves`.
    ///
    /// # Errors
    ///
    /// The first failing step's error; the caller refuses on it (#18927).
    fn replace_overlap_group(
        &mut self,
        k: &Kernel,
        geometry: &mut impl ProtoBrep<O>,
        ti_approx_tol_3d: f64,
        tol: f64,
        group: &[ProtoEdgeId],
        (topo1, topo2): (Option<O>, Option<O>),
        deleted_curves: &mut Vec<O>,
    ) -> Result<()> {
        let replace_pfs = self.take_out_proto_edges(group, deleted_curves)?;
        let replace_coin_pe = !replace_pfs.is_empty();

        // classify the Edge->Curve against the SrcFaces
        let e1 = as_kind(topo1, ClassObjectKind::Edge);
        let e2 = as_kind(topo2, ClassObjectKind::Edge);
        let mut f1 = as_kind(topo1, ClassObjectKind::Face);
        let mut f2 = as_kind(topo2, ClassObjectKind::Face);

        let mut cc1s: Vec<CurveClassification<O>> = Vec::new();
        let mut cc2s: Vec<CurveClassification<O>> = Vec::new();

        if let (Some(edge1), Some(edge2)) = (e1, e2) {
            // SrcTopo Edge-Edge branch
            let faces1 = geometry.edge_faces(edge1)?;
            let faces2 = geometry.edge_faces(edge2)?;
            let h1 = geometry
                .edge_curve(edge1)
                .ok_or(dangling("edge is unknown"))?;
            let h2 = geometry
                .edge_curve(edge2)
                .ok_or(dangling("edge is unknown"))?;
            let ivl1 = geometry
                .edge_interval(edge1)
                .ok_or(dangling("edge is unknown"))?;
            let ivl2 = geometry
                .edge_interval(edge2)
                .ok_or(dangling("edge is unknown"))?;

            let edge_tol1 = geometry
                .topology_tolerance(edge1)
                .ok_or(dangling("edge is unknown"))?;
            let edge_tol2 = geometry
                .topology_tolerance(edge2)
                .ok_or(dangling("edge is unknown"))?;
            // Both classifications carry the first edge's curve and its source zone.
            let curve_tol = max2(tol, edge_tol1);

            // arbitrary - pick XSectFace as first Edge Face
            f1 = Some(*faces1.first().ok_or(dangling("edge has no faces"))?);
            f2 = Some(*faces2.first().ok_or(dangling("edge has no faces"))?);

            // Find the coincident intervals of the two edge curves.
            let sols = {
                let c1 = curve_of(&*geometry, h1)?;
                let c2 = curve_of(&*geometry, h2)?;
                // Prior merges can raise edge zones. Bound this new shared-interval
                // search by each owning B-rep's zone, as in find_edge_proved_along.
                let manager_zone = self.tolerance(k);
                let [search_zone1, search_zone2] =
                    [(edge1, edge_tol1), (edge2, edge_tol2)].map(|(edge, edge_zone)| {
                        let body_zone = geometry
                            .topology_entity(edge)
                            .map_or(manager_zone, |(brep, _)| brep.tolerance());
                        // Unknown zones stay unknown through the cap and floor.
                        if edge_zone.is_nan() || body_zone.is_nan() || manager_zone.is_nan() {
                            f64::NAN
                        } else {
                            edge_zone.min(body_zone).max(manager_zone)
                        }
                    });
                // Include rounding at the trimmed curves' scale.
                // A missing normal box contributes zero extra rounding.
                let req = BoundingBoxRequest {
                    normal: true,
                    ..BoundingBoxRequest::default()
                };
                let mut size = 0.0;
                for (curve, interval) in [(c1, &ivl1), (c2, &ivl2)] {
                    let boxes = curve.calculate_bounding_box(k, interval, req, true)?;
                    if let Some(bounds) = boxes.normal {
                        if bounds.is_defined()
                            && bounds.is_bounded()
                            && !bounds.has_negative_volume()
                            && is_measurable_box(&bounds)
                        {
                            size = max2(size, bounds.max_dimension());
                        }
                    }
                }
                let coincidence_tol = coincidence_reach_3d(k, search_zone1, search_zone2, size);
                c1.global_coincidence_checker::<CurveHandle>(
                    k,
                    &ivl1,
                    c2,
                    &ivl2,
                    coincidence_tol,
                    true,
                    [None, None],
                )?
                .solutions
            };

            for sol in &sols {
                if sol.solution_type == SolutionType::RangeOfValues {
                    // PEs expect the same curve classified against each face
                    let ivl = Extent1d::from_min_max(sol.start.param(0)?, sol.end.param(0)?);
                    let c1h = h1.ok_or(dangling("edge has no curve"))?;
                    let mut cc1 = new_curve_classification(k, c1h, ivl, curve_tol)?;
                    let mut cc2 = new_curve_classification(k, c1h, ivl, curve_tol)?;

                    // Classify the coincident curves against their faces
                    let face1 = f1.ok_or(dangling("face is null"))?;
                    let face2 = f2.ok_or(dangling("face is null"))?;
                    geometry.face_curve_on_classify_mut(k, face1, true, &mut cc1)?;
                    geometry.face_curve_on_classify_mut(k, face2, true, &mut cc2)?;

                    // a curve for every common interval classified in both
                    let _ =
                        cc1.extract_geometry(k, &*geometry, &mut cc2, ExtractOptions::default())?;

                    // Make sure that a parameter is set in each PointClass object.
                    geometry.set_point_class_parameters_mut(k, &mut cc1, false)?;
                    geometry.set_point_class_parameters_mut(k, &mut cc2, false)?;

                    cc1s.push(cc1);
                    cc2s.push(cc2);
                }
            }
        } else if (e1.is_some() && f2.is_some()) || (f1.is_some() && e2.is_some()) {
            // SrcTopo Edge-Face branch: use the Edge->Curve
            let edge = e1.or(e2).ok_or(dangling("edge is null"))?;
            let handle = geometry
                .edge_curve(edge)
                .ok_or(dangling("edge is unknown"))?
                .ok_or(dangling("edge has no curve"))?;
            let ivl = geometry
                .edge_interval(edge)
                .ok_or(dangling("edge is unknown"))?;
            // Not upstream (#17527): the edge's curve is classified within the edge's
            // own tolerance where that is the larger (see the module's Deviations).
            let edge_tol = geometry
                .topology_tolerance(edge)
                .ok_or(dangling("edge is unknown"))?;
            let curve_tol = max2(tol, edge_tol);
            let mut cc1 = new_curve_classification(k, handle, ivl, curve_tol)?;
            let mut cc2 = new_curve_classification(k, handle, ivl, curve_tol)?;

            // Pick a SrcFace object for the SrcEdge object
            let faces = geometry.edge_faces(edge)?;
            let first = *faces.first().ok_or(dangling("edge has no faces"))?;
            if e1.is_some() {
                f1 = Some(first);
            } else {
                f2 = Some(first);
            }

            // Classify Edge->Curve against both SrcFaces
            geometry.face_curve_on_classify_mut(
                k,
                f1.ok_or(dangling("face is null"))?,
                true,
                &mut cc1,
            )?;
            geometry.face_curve_on_classify_mut(
                k,
                f2.ok_or(dangling("face is null"))?,
                true,
                &mut cc2,
            )?;

            let _ = cc1.extract_geometry(k, &*geometry, &mut cc2, ExtractOptions::default())?;
            geometry.set_point_class_parameters_mut(k, &mut cc1, false)?;
            geometry.set_point_class_parameters_mut(k, &mut cc2, false)?;
            cc1s.push(cc1);
            cc2s.push(cc2);
        }

        // For each curve classification, create the new PEs
        for (cc1, cc2) in cc1s.iter_mut().zip(cc2s.iter_mut()) {
            for kk in 0..cc1.size() {
                let mut ci1 = *cc1.at(kk)?;
                let mut ci2 = *cc2.at(kk)?;
                // the status is ignored upstream; passed on as the fork does (bcc6f01).
                // Not upstream (#18927): the group's proto edges are deleted, so an
                // interval the replacement leaves without its edge refuses the group
                // (`refuse_unreplaced_group`).
                let result = self.find_or_create_needed_proto_edge(
                    k,
                    &mut *geometry,
                    ti_approx_tol_3d,
                    cc1,
                    &mut ci1,
                    cc2,
                    &mut ci2,
                )?;
                *cc1.at_mut(kk)? = ci1;
                *cc2.at_mut(kk)? = ci2;

                // when any OverlappingPE was a CoinPE in a PF - add all New or Found
                // PEs back into each of those PF->CoincPE lists
                if let (Some(new_pe), _) = result {
                    if replace_coin_pe {
                        for &pf in &replace_pfs {
                            let list = self
                                .proto_face_mut(pf)
                                .ok_or(dangling("proto face is deleted"))?
                                .coinc_proto_edges_mut();
                            if !list.contains(&new_pe) {
                                list.push(new_pe);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// Not upstream (#17527): adds to an overlapping proto edge `group` whose lowest source
    /// topology is an edge in one B-rep and a face in the other (`topo1`, `topo2`, either
    /// way round) every other listed proto edge that has definitions and all of whose
    /// definitions come from that edge and that face. Each such definition was classified
    /// on the edge and in the face; [`Self::resolve_overlapping_proto_edges`] replaces the
    /// group with every piece of the edge that lies in the face, so a piece left out would
    /// stand beside its own replacement, and the two would be related to one edge of the
    /// other B-rep. Overlap is found by the ends of one piece dropped on the other within the
    /// zone tolerance, so where the edge lies further than that from the face's own curve
    /// (an edge within its tolerance of the face, off it by more than the system zone
    /// tolerance) a piece can share the edge and the face with the group without being
    /// found overlapping it. Groups of any other kind are left as they are.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted proto edge or edge definition.
    fn absorb_pieces_of_edge_in_face(
        &self,
        group: &mut Vec<ProtoEdgeId>,
        topo1: Option<O>,
        topo2: Option<O>,
    ) -> Result<()> {
        let (Some(t1), Some(t2)) = (topo1, topo2) else {
            return Ok(());
        };
        let kinds = (t1.class_kind(), t2.class_kind());
        if kinds != (ClassObjectKind::Edge, ClassObjectKind::Face)
            && kinds != (ClassObjectKind::Face, ClassObjectKind::Edge)
        {
            return Ok(());
        }
        for &pe in self.proto_edges() {
            if group.contains(&pe) {
                continue;
            }
            let eds = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?
                .edge_definitions();
            if eds.is_empty() {
                continue;
            }
            let mut all = true;
            for &ed in eds {
                let d = self
                    .edge_def(ed)
                    .ok_or(dangling("edge definition is deleted"))?;
                if as_topology(d.src_topo(1)) != topo1 || as_topology(d.src_topo(2)) != topo2 {
                    all = false;
                    break;
                }
            }
            if all {
                group.push(pe);
            }
        }
        Ok(())
    }

    /// Not upstream (tangency-labs/solidcraft#30859): deletes every spur of the intersection
    /// loop that lies on an edge of one B-rep and in a face of the other (each of its
    /// definitions comes from one such edge and face). A spur ends at a
    /// proto vertex no other proto edge reaches, and starts at one the loop runs through
    /// without it: an even number of other proto edges, at least two. A face pair's curve that
    /// runs within the edge's tolerance of an edge of its face is classified on that edge
    /// there, and where its gap to the edge grows past the tolerance it leaves the edge
    /// outward: off the face, it ends. The edge's other face meets the face in a curve of its
    /// own, which reaches the edge only where it crosses or touches it, not where the first
    /// curve's gap reached the tolerance. So the piece's end there joins nothing, and imprinted
    /// it left the loop open (a tube's hole rim up to 0.0095 under an M4 thread's flank, at its
    /// tolerance of 0.01: the flank's curve in the hole's wall ran on the rim from -13° to -54°
    /// about the hole and stopped there, while the flank's curve in the tube's outside meets
    /// the rim at -15° and -82° only, and goes on through -15°). A piece with both ends loose
    /// (two bodies touching along a line), or one that continues a chain (one other proto edge
    /// at its other end), may be what the merge closes the loop with, and stays; so does a piece
    /// coincident with a proto face, an edge a coincident face pair copies whole onto the
    /// other body's face of the same surface (a bore recut coaxially at its own radius), and a
    /// piece whose loose end is on a vertex of its edge or on the boundary of its face: there
    /// the edge or the face ends, so the piece is the whole of a line the bodies touch along,
    /// not a curve that left the edge, which ends inside both (a channel wall's seam on the
    /// line where a column standing in the channel is tangent to the wall, up to the column's
    /// top circle, which touches the seam in that one point). One pass
    /// finds them all: deleting a spur leaves its loose proto vertex without proto edges and an
    /// odd number of others at its other one, so it makes no new spur, and a spur found before
    /// is checked again before it goes. The caller runs it only where both B-reps are closed
    /// and manifold: other bodies' curves may end on an open boundary, where such a piece is
    /// the loop's own end (the shell an offset rounds an inset with keeps its pieces). Returns
    /// the curves deleted.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object; [`SolidError::Cancelled`].
    pub(crate) fn drop_loose_edge_in_face_pieces(&mut self, k: &Kernel) -> Result<Vec<O>> {
        let mut spurs = Vec::new();
        for &pe in self.proto_edges() {
            k.check_cancelled("topology::proto_topology::p3::drop_loose_edge_in_face_pieces")?;
            if self.is_loose_edge_in_face_piece(pe)? {
                spurs.push(pe);
            }
        }
        let mut deleted_curves = Vec::new();
        for pe in spurs {
            k.check_cancelled("topology::proto_topology::p3::drop_loose_edge_in_face_pieces")?;
            if self.proto_edge(pe).is_some() && self.is_loose_edge_in_face_piece(pe)? {
                self.take_out_proto_edges(&[pe], &mut deleted_curves)?;
            }
        }
        Ok(deleted_curves)
    }

    /// Whether `pe` lies on an edge of one B-rep and in a face of the other, by every one of
    /// its definitions, and is a spur of the loop: one of its two (distinct) proto vertices has
    /// no other proto edge, the other an even number of others, at least two; it coincides with
    /// no proto face, and its loose end lies inside its edge and inside its face
    /// ([`Self::drop_loose_edge_in_face_pieces`]).
    fn is_loose_edge_in_face_piece(&self, pe: ProtoEdgeId) -> Result<bool> {
        let e = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?;
        let (Some(start), Some(end)) = (e.start_proto_vertex(), e.end_proto_vertex()) else {
            return Ok(false);
        };
        if start == end {
            return Ok(false);
        }
        let eds = e.edge_definitions();
        let Some(&first) = eds.first() else {
            return Ok(false);
        };
        let d = self
            .edge_def(first)
            .ok_or(dangling("edge definition is deleted"))?;
        let topos = (as_topology(d.src_topo(1)), as_topology(d.src_topo(2)));
        let edge_in_face = |(t1, t2): (Option<O>, Option<O>)| {
            (as_kind(t1, ClassObjectKind::Edge).is_some()
                && as_kind(t2, ClassObjectKind::Face).is_some())
                || (as_kind(t1, ClassObjectKind::Face).is_some()
                    && as_kind(t2, ClassObjectKind::Edge).is_some())
        };
        if !edge_in_face(topos) {
            return Ok(false);
        }
        for &ed in eds {
            let d = self
                .edge_def(ed)
                .ok_or(dangling("edge definition is deleted"))?;
            if (as_topology(d.src_topo(1)), as_topology(d.src_topo(2))) != topos {
                return Ok(false);
            }
        }
        let count = |pv: ProtoVertexId| -> Result<usize> {
            Ok(self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?
                .num_proto_edges())
        };
        let (at_start, at_end) = (count(start)?, count(end)?);
        // one end reaches no other proto edge; the other is on a loop without this one: an even
        // number of others, at least two, run through it
        let on_loop = |n: usize| n >= 3 && (n - 1) % 2 == 0;
        let loose = if at_start == 1 && on_loop(at_end) {
            start
        } else if at_end == 1 && on_loop(at_start) {
            end
        } else {
            return Ok(false);
        };
        // a piece that coincides with a proto face is a copy of an edge onto a face of the same
        // surface, which coincident face pairs place whole: it is no curve's spur
        if !e.coinc_proto_faces().is_empty() {
            return Ok(false);
        }
        // a curve that left the edge's tolerance ends inside the edge and inside the face; a
        // loose end on the edge's vertex or on the face's boundary is where the edge or the face
        // ends, so the piece is a whole line of contact there
        let (edge_side, face_side) = if as_kind(topos.0, ClassObjectKind::Edge).is_some() {
            (1, 2)
        } else {
            (2, 1)
        };
        let vds = self
            .proto_vertex(loose)
            .ok_or(dangling("proto vertex is deleted"))?
            .vertex_definitions();
        let mut inside = !vds.is_empty();
        for &vd in vds {
            let v = self
                .vertex_def(vd)
                .ok_or(dangling("vertex definition is deleted"))?;
            inside = inside
                && v.src_topo_type(edge_side) == PointClassType::Edge
                && v.src_topo_type(face_side) == PointClassType::Face;
        }
        Ok(inside)
    }

    /// Not upstream (tangency-labs/solidcore#3700): deletes every crossing of two flat faces that
    /// says once more what edges of one of them say already, and ends loose beside them
    /// ([`Self::is_crossing_beside_own_edges`]). Returns the curves deleted.
    ///
    /// A flat face can have edges that lie on the other face's plane within the tolerance and turn
    /// by a hair from one to the next: a mesh converted facet for facet makes one face of facets
    /// that are flat to 1e-7, and its foot keeps their corners. The two planes cross in one
    /// straight line. It follows the first of those edges, and at the corner it goes on straight,
    /// into the face, and ends on the edge beyond, a hair from where the turned edge ends. The
    /// strip of the face between them is nowhere farther from the other plane than the edges are,
    /// so within the tolerance the line and the edges are one crossing. The edges are imprinted
    /// whole; the line, imprinted too, ends where nothing else does, and the merge finds no sector
    /// for the second use of its edge (a tower on a slab, the foot turning by 0.06° at a corner:
    /// the line ended 0.0037 beside the next corner, 2.6e-8 from the plane, at a tolerance of
    /// 5e-7).
    ///
    /// Where no corner of the one face is proved farther from the other plane than twice the
    /// tolerance, as far as a radial sector steps to read a side, the face may lie in that plane all
    /// over. The line then parts it where it goes from one side of the plane to the other, and
    /// without the line the whole face gets one class (a tower on a slab whose corner is 1.5e-5 up,
    /// cut at half that height: the half under the plane was refused). So the line stays there, and
    /// that there was one is noted: a boolean that fails is done again without it
    /// ([`crate::kernel::ContactReadings::without_lines_beside`]), as some of them build only so.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object; [`SolidError::Cancelled`]; those of the
    /// topology walks and the evaluations.
    pub(crate) fn drop_crossings_beside_own_edges(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
    ) -> Result<Vec<O>> {
        let mut beside = Vec::new();
        for &pe in self.proto_edges() {
            k.check_cancelled("topology::proto_topology::p3::drop_crossings_beside_own_edges")?;
            match self.crossing_beside_own_edges(k, geometry, pe)? {
                Some(OwnFace::Leaves) => beside.push(pe),
                Some(OwnFace::MayLieIn) => {
                    if k.contact_readings().drops_lines_beside() {
                        beside.push(pe);
                    } else {
                        k.contact_readings().note_line_beside();
                    }
                }
                None => {}
            }
        }
        let mut deleted_curves = Vec::new();
        if !beside.is_empty() {
            self.take_out_proto_edges(&beside, &mut deleted_curves)?;
        }
        Ok(deleted_curves)
    }

    /// How the one face lies to the other plane, if `pe` is a crossing of two flat faces beside edges
    /// of the one ([`Self::drop_crossings_beside_own_edges`]), and `None` if it is not. It is one
    /// where every definition of it is in the same face of each B-rep; an end of it is loose; proto edges on edges of the one face and in the other
    /// lead from its one end to its other ([`Self::own_edge_corners`] for a loose end); all are
    /// lines, and every end of theirs and of `pe` is proved within the coincidence tolerance of
    /// the other face's plane ([`FlatFace::within`]).
    ///
    /// The line, those edges and the piece of the edge the loose end is on close a polygon in the
    /// one face's plane. It lies in the hull of its corners, and the distance to the other plane
    /// is affine, so all of the polygon lies within the tolerance too: what the two faces have
    /// there, a hole of either included, is one place, and the line parts nothing that the edges
    /// do not. A loose end is no end of the intersection either: it is inside the other face and
    /// inside an edge with another face beyond it, and no other crossing reaches it.
    fn crossing_beside_own_edges(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
    ) -> Result<Option<OwnFace>> {
        let e = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?;
        let (Some(start), Some(end)) = (e.start_proto_vertex(), e.end_proto_vertex()) else {
            return Ok(None);
        };
        let loose = |pv: ProtoVertexId| -> Result<bool> {
            let v = self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?;
            Ok(v.num_proto_edges() == 1)
        };
        if start == end || !(loose(start)? || loose(end)?) {
            return Ok(None);
        }
        let mut faces = None;
        for &ed in e.edge_definitions() {
            let d = self
                .edge_def(ed)
                .ok_or(dangling("edge definition is deleted"))?;
            let of = as_kind(d.src_topo(1), ClassObjectKind::Face)
                .zip(as_kind(d.src_topo(2), ClassObjectKind::Face));
            if of.is_none() || faces.is_some() && faces != of {
                return Ok(None);
            }
            faces = of;
        }
        let Some((first, second)) = faces else {
            return Ok(None);
        };
        let (Some(first_plane), Some(second_plane)) =
            (flat_face(geometry, first), flat_face(geometry, second))
        else {
            return Ok(None);
        };
        let reach = coincidence_tol_3d(k, first_plane.tolerance, second_plane.tolerance);
        for (which, own, other, plane) in [
            (1, first, second, second_plane),
            (2, second, first, first_plane),
        ] {
            // whether a definition is a line with both ends in the band about the other plane
            let in_band = |ed: EdgeDefId| -> Result<bool> {
                let d = self
                    .edge_def(ed)
                    .ok_or(dangling("edge definition is deleted"))?;
                let CurveKind::Line(line) = curve_of(geometry, d.xsect_curve_3d())?.kind() else {
                    return Ok(false);
                };
                let from = line.line_point().length();
                Ok(
                    plane.within(d.end_position(k, geometry, true)?, from, reach)
                        && plane.within(d.end_position(k, geometry, false)?, from, reach),
                )
            };
            if !self.all_definitions(pe, in_band)? {
                continue;
            }
            // the edge a loose end is on, before the edges of the face are gone through
            let mut on = [None, None];
            let mut beside = true;
            for (edge, pv) in on.iter_mut().zip([start, end]) {
                if loose(pv)? {
                    *edge = self.loose_end_edge(geometry, pv, (which, own, other))?;
                    beside = beside && edge.is_some();
                }
            }
            if !beside {
                continue;
            }
            let along =
                self.along_own_edges(k, geometry, (which, own, other), (&plane, reach), in_band)?;
            let corners = |pv: ProtoVertexId, edge: Option<O>| match edge {
                Some(edge) => {
                    self.own_edge_corners(k, geometry, (pv, edge), which, (&plane, reach), &along)
                }
                None => Ok(vec![pv]),
            };
            let [on_start, on_end] = on;
            let to = corners(end, on_end)?;
            for from in corners(start, on_start)? {
                if leads_to_another(k, &along, from, &to)? {
                    let leaves = has_corner_past(k, geometry, own, &plane, 2.0 * reach)?;
                    return Ok(Some(if leaves {
                        OwnFace::Leaves
                    } else {
                        OwnFace::MayLieIn
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Whether every definition of `pe` is `held`; `false` for a proto edge with none.
    fn all_definitions(
        &self,
        pe: ProtoEdgeId,
        held: impl Fn(EdgeDefId) -> Result<bool>,
    ) -> Result<bool> {
        let e = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?;
        for &ed in e.edge_definitions() {
            if !held(ed)? {
                return Ok(false);
            }
        }
        Ok(!e.edge_definitions().is_empty())
    }

    /// The proto edges that have a definition on an edge of the face `own` of B-rep `which` and in
    /// the face `other` of the other B-rep, or on an edge of it, where that edge of `own` is a line
    /// and the stretch of it the definition covers is within `reach` of `plane`, and all whose
    /// definitions are `in_band`: for each proto vertex at an end of one, the far ends of those
    /// there. The stretch is read on the edge itself, which can stand off the definition's curve by
    /// its own tolerance.
    fn along_own_edges(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        (which, own, other): (i32, O, O),
        (plane, reach): (&FlatFace, f64),
        in_band: impl Fn(EdgeDefId) -> Result<bool>,
    ) -> Result<BTreeMap<ProtoVertexId, Vec<ProtoVertexId>>> {
        let mut along: BTreeMap<ProtoVertexId, Vec<ProtoVertexId>> = BTreeMap::new();
        for &pe in self.proto_edges() {
            k.check_cancelled("topology::proto_topology::p3::along_own_edges")?;
            let e = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?;
            let mut on_own = false;
            for &ed in e.edge_definitions() {
                let d = self
                    .edge_def(ed)
                    .ok_or(dangling("edge definition is deleted"))?;
                let Some(edge) = as_kind(d.src_topo(which), ClassObjectKind::Edge) else {
                    continue;
                };
                let in_other = is_in_face(geometry, as_topology(d.src_topo(3 - which)), other)?;
                if on_own || !in_other || !geometry.edge_faces(edge)?.contains(&own) {
                    continue;
                }
                let ends = [
                    d.end_position(k, geometry, true)?,
                    d.end_position(k, geometry, false)?,
                ];
                on_own = edge_stretch_within(k, geometry, edge, ends, (plane, reach))?;
            }
            if let (true, Some(start), Some(end)) =
                (on_own, e.start_proto_vertex(), e.end_proto_vertex())
            {
                if self.all_definitions(pe, &in_band)? {
                    along.entry(start).or_default().push(end);
                    along.entry(end).or_default().push(start);
                }
            }
        }
        Ok(along)
    }

    /// The edge a loose end `pv` of a crossing is on: every definition of `pv` is on one edge of
    /// the face `own` of B-rep `which` and in the face `other`. `None` where one is anywhere else,
    /// or the edge has no other face beyond it: a crossing can end on an open boundary.
    fn loose_end_edge(
        &self,
        geometry: &impl ProtoBrep<O>,
        pv: ProtoVertexId,
        (which, own, other): (i32, O, O),
    ) -> Result<Option<O>> {
        let v = self
            .proto_vertex(pv)
            .ok_or(dangling("proto vertex is deleted"))?;
        let mut on = None;
        for &vd in v.vertex_definitions() {
            let d = self
                .vertex_def(vd)
                .ok_or(dangling("vertex definition is deleted"))?;
            let edge = as_kind(d.src_topo(which), ClassObjectKind::Edge);
            if edge.is_none()
                || as_topology(d.src_topo(3 - which)) != Some(other)
                || on.is_some() && on != edge
            {
                return Ok(None);
            }
            on = edge;
        }
        let Some(edge) = on else {
            return Ok(None);
        };
        let faces = geometry.edge_faces(edge)?;
        let beyond = faces.contains(&own) && faces.iter().any(|&f| f != own);
        Ok(beyond.then_some(edge))
    }

    /// The proto vertices of `along` at the corners the loose end `pv` of a crossing, on the edge
    /// `edge` of B-rep `which`, stands beside: a corner is an end of `edge`, and `edge` is a line
    /// that from `pv` to that corner is within `reach` of `plane`.
    fn own_edge_corners(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        (pv, edge): (ProtoVertexId, O),
        which: i32,
        band: (&FlatFace, f64),
        along: &BTreeMap<ProtoVertexId, Vec<ProtoVertexId>>,
    ) -> Result<Vec<ProtoVertexId>> {
        let at = self
            .proto_vertex(pv)
            .ok_or(dangling("proto vertex is deleted"))?
            .position();
        let start = geometry.edge_start_vertex(edge)?;
        let ends = [start, geometry.edge_other_vertex(edge, start)?];
        let mut corners = Vec::new();
        for &corner in along.keys() {
            k.check_cancelled("topology::proto_topology::p3::own_edge_corners")?;
            let c = self
                .proto_vertex(corner)
                .ok_or(dangling("proto vertex is deleted"))?;
            for &vd in c.vertex_definitions() {
                let d = self
                    .vertex_def(vd)
                    .ok_or(dangling("vertex definition is deleted"))?;
                let vertex = as_kind(d.src_topo(which), ClassObjectKind::Vertex);
                if vertex.is_some() && ends.contains(&vertex) {
                    if edge_stretch_within(k, geometry, edge, [at, c.position()], band)? {
                        corners.push(corner);
                    }
                    break;
                }
            }
        }
        Ok(corners)
    }

    /// Not upstream (tangency-labs/solidcraft#41733): deletes every proto edge that says once
    /// more, as a curve of the faces beside them, what two edges that coincide say already
    /// ([`Self::is_beside_coincident_edges`]). Returns the curves deleted. Where the kernel's
    /// readings keep such curves they stay, and that there were some is noted
    /// ([`crate::kernel::ContactReadings::without_lines_beside`]): most booleans build with them,
    /// and only one that fails is done again without.
    ///
    /// Two edges that follow each other to within their tolerances are one edge over the whole
    /// stretch they share. The crossing of the one's face with the face beside the other runs
    /// there too, but no closer to an edge than its face does. Where the gaps come near the
    /// tolerance (a tool swept along a pocket's curved rim ran up to 7.6e-6 beside it, and its
    /// wall met the pocket's floor up to 2.5e-5 beside the rim) that crossing leaves the
    /// tolerance of one edge, or of both, for a stretch in the middle, and is then a curve in a
    /// face. Imprinted, it splits both edges at its ends and is related to one part of the edge
    /// that the whole one is related to. Such a curve ends on the two edges and meets no other,
    /// or only others like it: one that another curve reaches is part of the intersection.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object; [`SolidError::Cancelled`]; those of
    /// the closest point that are unported.
    pub(crate) fn drop_curves_beside_coincident_edges(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
    ) -> Result<Vec<O>> {
        let mut coincident: Vec<EdgeDefId> = Vec::new();
        for &pe in self.proto_edges() {
            let e = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?;
            for &ed in e.edge_definitions() {
                let d = self
                    .edge_def(ed)
                    .ok_or(dangling("edge definition is deleted"))?;
                if edge_pair(d.src_topo(1), d.src_topo(2)).is_some() {
                    coincident.push(ed);
                }
            }
        }
        let mut beside = Vec::new();
        if !coincident.is_empty() {
            for &pe in self.proto_edges() {
                k.check_cancelled(
                    "topology::proto_topology::p3::drop_curves_beside_coincident_edges",
                )?;
                if self.is_beside_coincident_edges(k, geometry, pe, &coincident)? {
                    beside.push(pe);
                }
            }
        }
        let beside = self.reached_by_no_other(k, beside)?;
        let mut deleted_curves = Vec::new();
        if beside.is_empty() {
            return Ok(deleted_curves);
        }
        if k.contact_readings().drops_lines_beside() {
            self.take_out_proto_edges(&beside, &mut deleted_curves)?;
        } else {
            k.contact_readings().note_line_beside();
        }
        Ok(deleted_curves)
    }

    /// Those of `candidates`, in their order, that no other proto edge reaches: at both ends of
    /// each only others of the result meet it. One that meets a proto edge which stays is part
    /// of the intersection and stays too, and so on along a chain.
    ///
    /// Each proto vertex where one stays is gone through once, so the work grows with the proto
    /// edges at the candidates' ends and not with the length of a chain.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for a deleted object; [`SolidError::Cancelled`].
    fn reached_by_no_other(
        &self,
        k: &Kernel,
        mut candidates: Vec<ProtoEdgeId>,
    ) -> Result<Vec<ProtoEdgeId>> {
        const OP_REACHED: &str = "topology::proto_topology::p3::reached_by_no_other";
        let ends = |pe: ProtoEdgeId| -> Result<[ProtoVertexId; 2]> {
            let e = self
                .proto_edge(pe)
                .ok_or(dangling("proto edge is deleted"))?;
            let end = |pv: Option<ProtoVertexId>| pv.ok_or(dangling("proto edge has no end"));
            Ok([end(e.start_proto_vertex())?, end(e.end_proto_vertex())?])
        };
        let edges_at = |pv: ProtoVertexId| -> Result<&[ProtoEdgeId]> {
            Ok(self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?
                .proto_edges())
        };
        let mut left: BTreeSet<ProtoEdgeId> = candidates.iter().copied().collect();
        // the proto vertices where a proto edge stays, each taken up once
        let mut stays_at: BTreeSet<ProtoVertexId> = BTreeSet::new();
        let mut seen: BTreeSet<ProtoVertexId> = BTreeSet::new();
        let mut pending = Vec::new();
        for &pe in &candidates {
            k.check_cancelled(OP_REACHED)?;
            for pv in ends(pe)? {
                if seen.insert(pv)
                    && edges_at(pv)?.iter().any(|other| !left.contains(other))
                    && stays_at.insert(pv)
                {
                    pending.push(pv);
                }
            }
        }
        while let Some(pv) = pending.pop() {
            k.check_cancelled(OP_REACHED)?;
            for pe in edges_at(pv)? {
                if left.remove(pe) {
                    pending.extend(ends(*pe)?.into_iter().filter(|&pv| stays_at.insert(pv)));
                }
            }
        }
        candidates.retain(|pe| left.contains(pe));
        Ok(candidates)
    }

    /// Whether `pe` runs beside two coincident edges, one of each B-rep: every definition of it
    /// is in a face of one B-rep at least; every point its ends stand for is on one of the two
    /// edges and on the other or in a face, one of them on both; and the curve of every
    /// definition of it is proved within the two edges' tolerances, taken twice (the curve is
    /// within the tolerance of the one, and that one of the other), over its whole length, of
    /// the curve one of the definitions `coincident` says the two edges share, between its ends
    /// ([`runs_beside`], [`Self::drop_curves_beside_coincident_edges`]).
    fn is_beside_coincident_edges(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pe: ProtoEdgeId,
        coincident: &[EdgeDefId],
    ) -> Result<bool> {
        let e = self
            .proto_edge(pe)
            .ok_or(dangling("proto edge is deleted"))?;
        let (Some(start), Some(end)) = (e.start_proto_vertex(), e.end_proto_vertex()) else {
            return Ok(false);
        };
        if e.edge_definitions().is_empty() {
            return Ok(false);
        }
        for &ed in e.edge_definitions() {
            let d = self
                .edge_def(ed)
                .ok_or(dangling("edge definition is deleted"))?;
            if [1, 2]
                .into_iter()
                .all(|w| as_kind(d.src_topo(w), ClassObjectKind::Face).is_none())
            {
                return Ok(false);
            }
        }
        // the points the ends stand for
        let mut places: Vec<(Option<O>, Option<O>)> = Vec::new();
        for pv in [start, end] {
            let v = self
                .proto_vertex(pv)
                .ok_or(dangling("proto vertex is deleted"))?;
            for &vd in v.vertex_definitions() {
                let d = self
                    .vertex_def(vd)
                    .ok_or(dangling("vertex definition is deleted"))?;
                places.push((d.src_topo(1), d.src_topo(2)));
            }
        }
        let Some((edge1, edge2)) = places.iter().find_map(|&(a, b)| edge_pair(a, b)) else {
            return Ok(false);
        };
        let on_or_in = |at: Option<O>, edge: O| {
            as_topology(at) == Some(edge) || as_kind(at, ClassObjectKind::Face).is_some()
        };
        if !places.iter().all(|&(a, b)| {
            on_or_in(a, edge1)
                && on_or_in(b, edge2)
                && (as_topology(a) == Some(edge1) || as_topology(b) == Some(edge2))
        }) {
            return Ok(false);
        }
        let near = self.raw_tolerance();
        for &shared in coincident {
            let d = self
                .edge_def(shared)
                .ok_or(dangling("edge definition is deleted"))?;
            if edge_pair(d.src_topo(1), d.src_topo(2)) != Some((edge1, edge2)) {
                continue;
            }
            let reach = 2.0 * xsect_tol(geometry, edge1, edge2)?;
            let curve = curve_of(geometry, d.xsect_curve_3d())?;
            let over = d.xsect_interval();
            let mut beside = true;
            for &ed in e.edge_definitions() {
                let own = self
                    .edge_def(ed)
                    .ok_or(dangling("edge definition is deleted"))?;
                beside = beside
                    && runs_beside(
                        k,
                        (
                            curve_of(geometry, own.xsect_curve_3d())?,
                            &own.xsect_interval(),
                        ),
                        (curve, &over),
                        reach,
                        near,
                    )?;
            }
            if beside {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// How a flat face with a crossing beside its own edges lies to the plane it crosses
/// ([`ProtoTopologyManager::drop_crossings_beside_own_edges`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnFace {
    /// A corner of it is proved farther from the plane than twice the tolerance.
    Leaves,
    /// None is.
    MayLieIn,
}

/// Whether a corner of `face` is proved farther from `plane` than `reach`. The corner is within its
/// vertex's tolerance of the point stored for it, so that tolerance counts against the point.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a handle that names no face; [`SolidError::Cancelled`]; those of
/// the topology walk.
fn has_corner_past<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    face: O,
    plane: &FlatFace,
    reach: f64,
) -> Result<bool> {
    let Some((b, EntityRef::Face(id))) = geometry.topology_entity(face) else {
        return Err(dangling("no face"));
    };
    for e in face_edges(b, id)? {
        k.check_cancelled("topology::proto_topology::p3::has_corner_past")?;
        for v in topo_edge::vertices(b, e, None)?.into_iter().flatten() {
            if plane.past(
                topo_vertex::point(b, v)?,
                topo_vertex::tolerance(b, v)?,
                reach,
            ) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `at` is the face `face` or an edge of it.
fn is_in_face<O: ClassObject>(
    geometry: &impl ProtoBrep<O>,
    at: Option<O>,
    face: O,
) -> Result<bool> {
    Ok(at == Some(face)
        || match as_kind(at, ClassObjectKind::Edge) {
            Some(rim) => geometry.edge_faces(rim)?.contains(&face),
            None => false,
        })
}

/// Whether pieces lead from `from` to one of `to` that is not `from`; `along` gives the far ends of
/// the pieces at each proto vertex.
///
/// # Errors
///
/// [`SolidError::Cancelled`].
fn leads_to_another(
    k: &Kernel,
    along: &BTreeMap<ProtoVertexId, Vec<ProtoVertexId>>,
    from: ProtoVertexId,
    to: &[ProtoVertexId],
) -> Result<bool> {
    let mut reached = BTreeSet::from([from]);
    let mut pending = vec![from];
    while let Some(at) = pending.pop() {
        k.check_cancelled("topology::proto_topology::p3::leads_to_another")?;
        if at != from && to.contains(&at) {
            return Ok(true);
        }
        let far = along.get(&at).into_iter().flatten();
        pending.extend(far.copied().filter(|&far| reached.insert(far)));
    }
    Ok(false)
}

/// Whether the stretch of the edge `edge` between its points nearest to `points` is proved within
/// `reach` of `plane`: `false` for an edge that is no line.
///
/// # Errors
///
/// Those of the curve's evaluation.
fn edge_stretch_within<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    edge: O,
    points: [Point3; 2],
    (plane, reach): (&FlatFace, f64),
) -> Result<bool> {
    let (Some(curve), Some(interval)) = (
        geometry
            .edge_curve(edge)
            .flatten()
            .and_then(|c| geometry.curve(c)),
        geometry.edge_interval(edge),
    ) else {
        return Ok(false);
    };
    let CurveKind::Line(line) = curve.kind() else {
        return Ok(false);
    };
    let start = curve.evaluate_point(k, interval.min())?;
    let along = curve.evaluate_point(k, interval.max())? - start;
    let square = along.dot(along);
    if !(square.is_finite() && square > 0.0) {
        return Ok(false);
    }
    let from = line.line_point().length() + start.length() + along.length();
    // (a NaN share stays one, and is within nothing)
    Ok(points.into_iter().all(|p| {
        let share = (p - start).dot(along) / square;
        plane.within(start + along * share.clamp(0.0, 1.0), from, reach)
    }))
}

/// The plane of a face whose surface is one, with the face's zone tolerance.
struct FlatFace {
    origin: Point3,
    unit_normal: Vec3,
    tolerance: f64,
}

/// `face` as a [`FlatFace`]; `None` for a face on any other surface, one that is flat only within
/// a tolerance included, and for a handle that names no face.
fn flat_face<O: ClassObject>(geometry: &impl ProtoBrep<O>, face: O) -> Option<FlatFace> {
    let (b, EntityRef::Face(id)) = geometry.topology_entity(face)? else {
        return None;
    };
    let SurfaceKind::Plane(plane) = b.face(id).ok()?.surface.as_ref()?.kind() else {
        return None;
    };
    let position = plane.position();
    let (normal, tolerance) = (position.z_axis(), geometry.topology_tolerance(face)?);
    let length = normal.length();
    (length.is_finite() && length > 0.0).then(|| FlatFace {
        origin: position.origin(),
        unit_normal: normal * (1.0 / length),
        tolerance,
    })
}

impl FlatFace {
    /// Whether the point evaluated as `p` is proved within `reach` of the plane. `p` was reached
    /// in steps from points no farther than `from` from the origin, along a line or by a share of
    /// an edge's chord: it is off by at most `γ_16` of them and of the steps, which are no longer
    /// than `|p|` and `from` together. The difference rounds by `γ_1` and the dot product by `γ_3`
    /// of its length per component, and the normal is unit within `γ_8`: all are added to the
    /// distance. A value that is not finite is not within.
    fn within(&self, p: Point3, from: f64, reach: f64) -> bool {
        use crate::nurbs::math::gamma;
        let w = p - self.origin;
        let rounding = gamma(16) * (p.length() + 2.0 * from + self.origin.length() + w.length());
        w.dot(self.unit_normal).abs() * (1.0 + gamma(8)) + 2.0 * rounding <= reach
    }

    /// Whether every point within `tolerance` of the stored point `p` is proved farther than `reach`
    /// from the plane: the same rounding as in [`Self::within`], and the tolerance, taken from the
    /// distance. A value that is not finite is not past it.
    fn past(&self, p: Point3, tolerance: f64, reach: f64) -> bool {
        use crate::nurbs::math::gamma;
        let w = p - self.origin;
        let rounding = gamma(16) * (p.length() + self.origin.length() + w.length() + tolerance);
        let least = w.dot(self.unit_normal).abs() * (1.0 - gamma(8)) - tolerance - 2.0 * rounding;
        least.is_finite() && least > reach
    }
}

/// The two edges `a` and `b` name, one of each B-rep; `None` unless both are edges.
fn edge_pair<O: ClassObject>(a: Option<O>, b: Option<O>) -> Option<(O, O)> {
    as_kind(a, ClassObjectKind::Edge).zip(as_kind(b, ClassObjectKind::Edge))
}

/// Whether the whole of `curve` over its interval is proved within `reach` of a stretch of
/// `other` over its interval, the one between the points closest to the curve's two ends:
/// [`curve_runs_along_strictly`], a bound from control points with their rounding, never samples.
/// A curve too far away, or one the bound cannot settle, is not beside. A point within `near` of
/// an end of `other` is that end.
///
/// # Errors
///
/// Those of the evaluations; those of the closest point that are unported or cancelled.
fn runs_beside(
    k: &Kernel,
    (curve, interval): (&Curve, &Extent1d),
    (other, over): (&Curve, &Extent1d),
    reach: f64,
    near: f64,
) -> Result<bool> {
    let mut stretch = [0.0; 2];
    for (at, end) in stretch.iter_mut().zip([interval.min(), interval.max()]) {
        let p = curve.evaluate_point(k, end)?;
        match closest_on(k, other, over, p, near)? {
            Some((t, gap)) if gap <= reach && over.contains_value(t, -EFF_ZERO) => *at = t,
            _ => return Ok(false),
        }
    }
    let [a, b] = stretch;
    if a == b {
        return Ok(false);
    }
    let stretch = Extent1d::from_min_max(min2(a, b), max2(a, b));
    match curve_runs_along_strictly(k, curve, interval, other, &stretch, reach) {
        Err(e) if !e.is_unported_or_cancelled() => Ok(false),
        settled => settled,
    }
}

/// The parameter of the point of `curve` over `over` closest to `p`, and its distance; `None`
/// where the search finds none. A point within `tol` of an end of `over` is that end.
///
/// # Errors
///
/// Those of the search that are unported or cancelled.
fn closest_on(
    k: &Kernel,
    curve: &Curve,
    over: &Extent1d,
    p: Point3,
    tol: f64,
) -> Result<Option<(f64, f64)>> {
    match curve.drop_point(k, over, p, None, tol, None, SolverOperation::Minimize) {
        Ok(at) => Ok(Some((at.parameter, at.distance))),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// The dimension `sm_TopoDimension` returns, as the `ULONG` upstream stores it
/// (`-1` wraps to a huge value).
fn dimension<O: ClassObject>(topo: Option<O>) -> Result<u64> {
    let t = topo.ok_or(dangling("source topology is null"))?;
    let d = topo_dimension(t);
    Ok(u64::try_from(d).unwrap_or(u64::MAX))
}

/// `pV1->GetPoint().DistanceBetween(pV2->GetPoint())`.
fn vertex_distance<O: Copy>(brep: &impl ProtoBrep<O>, v1: O, v2: O) -> Result<f64> {
    let p1 = brep.vertex_point(v1)?;
    let p2 = brep.vertex_point(v2)?;
    Ok(p1.distance(p2))
}

/// Not upstream: whether the vertex handle `v` names a vertex that ends a seam edge
/// ([`crate::topology::vertex::ends_seam_edge`]); `false` for a handle the adapter cannot
/// resolve.
///
/// # Errors
///
/// Those of [`crate::topology::vertex::ends_seam_edge`].
fn ends_seam<O: Copy>(brep: &impl ClassGeometry<O>, v: O) -> Result<bool> {
    match brep.topology_entity(v) {
        Some((b, EntityRef::Vertex(id))) => crate::topology::vertex::ends_seam_edge(b, id),
        _ => Ok(false),
    }
}

/// `SmTol::GetXSectTol3d(pV1, pV2)`: the sum of the two zone tolerances.
fn xsect_tol<O: Copy>(brep: &impl ProtoBrep<O>, v1: O, v2: O) -> Result<f64> {
    let t1 = brep
        .topology_tolerance(v1)
        .ok_or(dangling("vertex is unknown"))?;
    let t2 = brep
        .topology_tolerance(v2)
        .ok_or(dangling("vertex is unknown"))?;
    Ok(t1 + t2)
}

/// Whether two boundaries, each given by its two ends, lie on faces of the other operand
/// whose exact plane supports have no common point. A face counts for a boundary only if it
/// has both of its ends. `mates` are the ends' vertices on that operand.
fn separate_mate_walls<O: Copy>(
    geometry: &impl ProtoBrep<O>,
    mates: &BTreeMap<VertexId, Vec<O>>,
    (a, far_a): (VertexId, VertexId),
    (c, far_c): (VertexId, VertexId),
) -> Result<bool> {
    let faces_at = |v: VertexId| -> Result<Vec<crate::topology::FaceId>> {
        let mut faces = Vec::new();
        for &mate in mates.get(&v).into_iter().flatten() {
            if let Some((b, EntityRef::Vertex(id))) = geometry.topology_entity(mate) {
                faces.extend(crate::topology::vertex::faces(b, id)?);
            }
        }
        Ok(faces)
    };
    let along = |near: VertexId, far: VertexId| -> Result<Vec<crate::topology::FaceId>> {
        let far = faces_at(far)?;
        let mut faces = faces_at(near)?;
        faces.retain(|f| far.contains(f));
        Ok(faces)
    };
    let Some(b) = mates
        .get(&a)
        .into_iter()
        .flatten()
        .find_map(|&mate| geometry.topology_entity(mate).map(|(b, _)| b))
    else {
        return Ok(false);
    };
    let others = along(c, far_c)?;
    for fa in along(a, far_a)? {
        for &fc in &others {
            if crate::topology::edge::separate_plane_supports(b, fa, fc)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Greatest set of consistent corners. Each row requires at least one of its far-corner
/// alternatives to survive; a corner must satisfy every row naming it. An empty list
/// is an unjoinable far end. Evaluate each round from the previous round's immutable set.
fn separate_glue_corners(
    dependencies: &[(ProtoVertexId, Vec<ProtoVertexId>)],
) -> Vec<ProtoVertexId> {
    let mut separate = Vec::new();
    loop {
        let mut added = Vec::new();
        for (pv, next) in dependencies {
            if next.iter().all(|next| separate.contains(next))
                && !separate.contains(pv)
                && !added.contains(pv)
            {
                added.push(*pv);
            }
        }
        if added.is_empty() {
            return separate;
        }
        separate.extend(added);
    }
}

/// The pre-glue connected component of the first definition, in hop order. Preserve
/// the existing pair tolerance, rounding allowance and twice-xs cap for all callers.
fn glue_chain<O: Copy>(
    snaps: &[Option<(O, Point3)>],
    xs: impl Fn(O, O) -> Result<f64>,
) -> Result<(Vec<Option<f64>>, Vec<usize>)> {
    let mut spans = vec![None; snaps.len()];
    let mut depths = vec![usize::MAX; snaps.len()];
    if let Some((v0, p0)) = snaps.first().copied().flatten() {
        if let Some(slot) = depths.first_mut() {
            *slot = 0;
        }
        let mut queue = std::collections::VecDeque::new();
        queue.push_back(0_usize);
        while let Some(cur) = queue.pop_front() {
            let Some((vc, pc)) = snaps.get(cur).copied().flatten() else {
                continue;
            };
            let next_depth = depths
                .get(cur)
                .copied()
                .unwrap_or(usize::MAX)
                .saturating_add(1);
            for (cand, snap) in snaps.iter().enumerate() {
                if depths.get(cand).copied().unwrap_or(usize::MAX) != usize::MAX {
                    continue;
                }
                let Some((vn, pn)) = *snap else {
                    continue;
                };
                let round_slack = EFF_ZERO * (1.0 + pc.length().max(pn.length()));
                if pc.distance(pn) <= xs(vc, vn)? + round_slack {
                    let span = p0.distance(pn);
                    let root_slack = EFF_ZERO * (1.0 + p0.length().max(pn.length()));
                    if span <= 2.0 * xs(v0, vn)? + root_slack {
                        if let Some(slot) = depths.get_mut(cand) {
                            *slot = next_depth;
                        }
                        if let Some(slot) = spans.get_mut(cand) {
                            *slot = Some(span);
                        }
                        queue.push_back(cand);
                    }
                }
            }
        }
    }
    Ok((spans, depths))
}

/// Whether either boundary, leaving its corner, runs along a prefix of the other beyond
/// the corner's capture region. Drops only choose the prefix: `curve_runs_along` certifies
/// the entire stretch from the curves' enclosures. The reach is the existing chain's
/// `2 * xs`, not a new coincidence tolerance or a tolerance assigned to any entity.
fn boundaries_run_together(
    k: &Kernel,
    b: &crate::topology::Brep,
    a: (crate::topology::EdgeId, VertexId),
    c: (crate::topology::EdgeId, VertexId),
    reach: f64,
) -> Result<bool> {
    let attempt = || -> Result<bool> {
        for ((ea, va), (ec, vc)) in [(a, c), (c, a)] {
            let (ra, rc) = (b.edge(ea)?, b.edge(ec)?);
            let (Some(ca), Some(cc)) = (&ra.curve, &rc.curve) else {
                continue;
            };
            let ta = if crate::topology::edge::start_vertex(b, ea)? == Some(va) {
                ra.interval.max()
            } else {
                ra.interval.min()
            };
            let sc = if crate::topology::edge::start_vertex(b, ec)? == Some(vc) {
                rc.interval.min()
            } else {
                rc.interval.max()
            };
            let far = ca.evaluate_point(k, ta)?;
            if far.distance(b.vertex(va)?.point) <= reach {
                continue;
            }
            let drop = cc.drop_point(
                k,
                &rc.interval,
                far,
                None,
                reach,
                None,
                SolverOperation::Minimize,
            )?;
            if !drop.success || drop.parameter == sc {
                continue;
            }
            let prefix = Extent1d::from_min_max(sc.min(drop.parameter), sc.max(drop.parameter));
            if crate::intersect::curve_class::p3::curve_runs_along(
                k,
                ca,
                &ra.interval,
                cc,
                &prefix,
                reach,
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    };
    match attempt() {
        Err(e) if e.is_cancelled() => Err(e),
        // An unavailable enclosure is no evidence of a partial coincidence.
        Err(_) => Ok(false),
        result => result,
    }
}

/// Not upstream (tangency-labs/solidcraft#37090): whether `edge` is a closed non-wire edge
/// whose edge uses all sit strictly between two OTHER edges in their loops (a pinch edge
/// inside multi-edge loops, removable by `collapse_closed_edge` without merging faces).
fn is_closed_pinch_edge<O: Copy>(brep: &impl ClassGeometry<O>, edge: O) -> Result<bool> {
    let Some((b, EntityRef::Edge(eid))) = brep.topology_entity(edge) else {
        return Ok(false);
    };
    if crate::topology::vertexuse::edge_is_wire(b, eid)? {
        return Ok(false);
    }
    let v1 = crate::topology::edge::vertex(b, eid)?;
    let v2 = crate::topology::edge::other_vertex(b, eid, v1)?;
    if v1.is_none() || v1 != v2 {
        return Ok(false);
    }
    let eus = crate::topology::edge::edgeuses(b, eid, None, None)?;
    if eus.is_empty() {
        return Ok(false);
    }
    for eu in eus {
        let cw = crate::topology::edgeuse::p1::cw_edgeuse(b, eu)?;
        let ccw = crate::topology::edgeuse::p1::ccw_edgeuse(b, eu)?;
        let (Some(cw), Some(ccw)) = (cw, ccw) else {
            return Ok(false);
        };
        if crate::topology::edgeuse::p1::edge(b, cw)? == Some(eid)
            || crate::topology::edgeuse::p1::edge(b, ccw)? == Some(eid)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (tangency-labs/solidcraft#37090): whether `edge` separates two distinct
/// faces that each have more than one edge.
fn separates_multi_edge_faces<O: Copy>(brep: &impl ClassGeometry<O>, edge: O) -> Result<bool> {
    let Some((b, EntityRef::Edge(eid))) = brep.topology_entity(edge) else {
        return Ok(false);
    };
    let fs = crate::topology::edge::faces(b, eid, None)?;
    match fs.as_slice() {
        [f0, f1] if f0 != f1 => Ok(crate::topology::face::p4::edges(b, *f0, None, false, None)?
            .len()
            > 1
            && crate::topology::face::p4::edges(b, *f1, None, false, None)?.len() > 1),
        _ => Ok(false),
    }
}

/// `sDeletedVertices[jj] = vertex`.
fn set_slot<O: Copy>(list: &mut [Option<O>], index: usize, vertex: O) {
    if let Some(slot) = list.get_mut(index) {
        *slot = Some(vertex);
    }
}

/// Most times [`edge_piece_in_face_band`] halves a part of an edge piece to prove it inside a
/// face's band (parts down to 1/1024 of the piece); a bound of the port.
const MAX_CROSSING_HALVINGS: u32 = 10;

/// The most a local tolerance may be, in zone tolerances of its body: the ratio the pointer
/// check holds an edge's and a face's tolerance to (`topology/brep/validation/pointers.rs`;
/// `docs/validity-and-tolerances.md` §5.1).
const LOCAL_TOLERANCE_RATIO: f64 = 1000.0;

impl<O: ClassObject> ProtoTopologyManager<O> {
    /// `FindProtoVertex(rPosition)` for the point `pc1`, `pc2` classify: the closest listed
    /// proto vertex that holds it. `within` is the closest one the point is not proved apart
    /// from (not upstream: [`ProtoTopologyManager::find_proto_vertex_within`], where upstream's
    /// `SmProtoVertex::ContainsPoint` takes any whose ball, the capture distance, contains
    /// it); a proto vertex also holds, not upstream (#17595; see the module's Deviations), the
    /// point of the crossing of an edge with a face it already stands for
    /// ([`Self::is_same_edge_face_crossing`]).
    ///
    /// # Errors
    ///
    /// Those of [`Self::is_same_edge_face_crossing`]; [`SolidError::InvalidInput`] for a
    /// deleted listed proto vertex.
    fn find_proto_vertex_holding(
        &mut self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        position: Point3,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
        within: Option<ProtoVertexId>,
    ) -> Result<Option<ProtoVertexId>> {
        let mut held = within;
        let mut min_dist = match within {
            Some(id) => {
                let pv = self
                    .proto_vertex(id)
                    .ok_or(dangling("proto vertex is deleted"))?;
                face_p2::proto_vertex_distance_to(pv, position)
            }
            None => BIG_DOUBLE,
        };
        // Hoist `is_same_edge_face_crossing`'s query-only guard so non-(Edge, Face)
        // crossings and unset-parameter queries skip scanning `self.proto_vertices()`.
        let (on_edge, on_face, edge_side) = match (pc1.point_class(), pc2.point_class()) {
            (PointClassType::Edge, PointClassType::Face) => (pc1, pc2, 1),
            (PointClassType::Face, PointClassType::Edge) => (pc2, pc1, 2),
            _ => return Ok(held),
        };
        let (Some(edge), Some(_face)) = (on_edge.object(), on_face.object()) else {
            return Ok(held);
        };
        if !on_edge.are_parameters_set() || !on_face.are_parameters_set() {
            return Ok(held);
        }
        let cands = self.proto_vertices_matching_vds(
            geometry,
            edge_side,
            edge,
            pc1.object(),
            pc2.object(),
        )?;
        let ids: &[ProtoVertexId] = cands.as_deref().unwrap_or_else(|| self.proto_vertices());
        for &id in ids {
            if Some(id) == within
                || !self.is_same_edge_face_crossing(k, geometry, id, pc1, pc2)?
                || self.proto_vertex_incidence_conflicts(k, geometry, id, [pc1, pc2])?
            {
                continue;
            }
            let pv = self
                .proto_vertex(id)
                .ok_or(dangling("proto vertex is deleted"))?;
            let dist = face_p2::proto_vertex_distance_to(pv, position);
            if dist < min_dist {
                held = Some(id);
                min_dist = dist;
            }
        }
        Ok(held)
    }

    /// A shared event must keep each fixed native vertex on every opposite defining face.
    /// Check both definition orders so reach regions cannot erase a proved separation.
    pub(crate) fn proto_vertex_incidence_conflicts(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        id: ProtoVertexId,
        incoming: [&PointClassification<O>; 2],
    ) -> Result<bool> {
        let pv = self
            .proto_vertex(id)
            .ok_or(dangling("proto vertex is deleted"))?;
        for &def in pv.vertex_definitions() {
            let def = self
                .vertex_def(def)
                .ok_or(dangling("vertex definition is deleted"))?;
            let stored = [def.brep_point_classif(1), def.brep_point_classif(2)];
            for (fixed, faces) in [(incoming, stored), (stored, incoming)] {
                let [first, second] = fixed;
                let [opposite_first, opposite_second] = faces;
                for (fixed, opposite) in [(first, opposite_second), (second, opposite_first)] {
                    let Some(vertex) = fixed.vertex_object() else {
                        continue;
                    };
                    let Some(marker) = periodic_trim_witness(k, geometry, vertex)? else {
                        continue;
                    };
                    let Some(vertex_zone) = geometry.topology_tolerance(vertex) else {
                        continue;
                    };
                    let Some(vertex_face_zone) = fixed
                        .face()
                        .and_then(|face| geometry.topology_tolerance(face))
                    else {
                        continue;
                    };
                    let Some(face) = opposite.face().or_else(|| opposite.face_object()) else {
                        continue;
                    };
                    let Some(surface) = geometry
                        .face_surface(face)
                        .flatten()
                        .and_then(|s| geometry.surface(s))
                    else {
                        continue;
                    };
                    let Some(face_zone) = geometry.topology_tolerance(face) else {
                        continue;
                    };
                    let Some(object_zone) = opposite
                        .object()
                        .and_then(|o| geometry.topology_tolerance(o))
                    else {
                        continue;
                    };
                    if ![face_zone, object_zone, vertex_zone, vertex_face_zone]
                        .iter()
                        .all(|zone| zone.is_finite() && *zone >= 0.0)
                        // Raised stitched zones retain their covering-gap policy.
                        || object_zone > face_zone
                        || vertex_zone > vertex_face_zone
                    {
                        continue;
                    }
                    if AnalyticSupport::of(surface).is_some_and(|support| {
                        marker.outside_surface(k, &support, face_zone.max(object_zone))
                    }) {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Not upstream (#17595; see the module's Deviations). Whether the proto vertex `pv`
    /// stands for the crossing `pc1`, `pc2` are a point of: one of them lies on an edge and
    /// the other on a face, `pv` has a definition on the same edge and face, and the edge
    /// between that definition's parameter and this point's stays inside the band that puts a
    /// point of the face on the edge ([`edge_piece_in_face_band`]; the band is derived in the
    /// body). `false` for any other pair of classes or unset parameters.
    ///
    /// # Errors
    ///
    /// Those of [`edge_piece_in_face_band`]; [`SolidError::InvalidInput`] for a deleted
    /// listed object.
    pub(super) fn is_same_edge_face_crossing(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        pv: ProtoVertexId,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
    ) -> Result<bool> {
        let (on_edge, on_face, edge_side) = match (pc1.point_class(), pc2.point_class()) {
            (PointClassType::Edge, PointClassType::Face) => (pc1, pc2, 1),
            (PointClassType::Face, PointClassType::Edge) => (pc2, pc1, 2),
            _ => return Ok(false),
        };
        let (Some(edge), Some(face)) = (on_edge.object(), on_face.object()) else {
            return Ok(false);
        };
        if !on_edge.are_parameters_set() || !on_face.are_parameters_set() {
            return Ok(false);
        }
        let Some(vd) = self.find_matching_vertex_definition(pv, pc1.object(), pc2.object())? else {
            return Ok(false);
        };
        let there = self
            .vertex_def(vd)
            .ok_or(dangling("vertex definition is deleted"))?;
        let piece = [there.brep_t_param(edge_side), on_edge.t_param()];
        // The band that puts a point of the face on the edge: the zone of what was classified
        // with the edge's zone, or with the gap at which either point was taken to be on the
        // edge where that is wider (a point the face's trims put there). A gap counts as the
        // edge's width only up to the most a local tolerance may be, `LOCAL_TOLERANCE_RATIO`
        // times the zone of what was classified.
        let zone = on_edge.src_zone_tol_3d();
        let width = max2(
            on_edge.obj_zone_tol_3d(k, geometry)?,
            min2(
                max2(there.gap(), on_edge.deviation()),
                LOCAL_TOLERANCE_RATIO * zone,
            ),
        );
        let band = xsect_tol_3d_from_zones(k, zone, width);
        edge_piece_in_face_band(k, geometry, edge, piece, face, on_face.uv_param(), band)
    }

    /// Not upstream (#37299). How far apart an edge's two crossings of a face it grazes are,
    /// where the vertex definition `vd` is one point of the graze and `pc1`, `pc2` another, and
    /// one of the two is a crossing. Along a graze the sine between the edge and the face changes
    /// in proportion to the distance, through 0 halfway between the two crossings. So of two
    /// points `dist` apart on the edge, the one with the larger sine is the crossing, that
    /// halfway point lies `dist * larger / (larger + smaller)` from it, and the crossings are
    /// twice that apart: `dist` where the other point is the other crossing (equal sines),
    /// `2 * dist` where it is the halfway point (sine 0, of either sign by rounding). Both points
    /// are the edge's own at the parameters the sines are taken at. `None` where the points are
    /// not on one edge and one face, the sines do not have opposite signs, or one cannot be
    /// computed.
    ///
    /// # Errors
    ///
    /// `Unported` and `Cancelled` from the evaluations; [`SolidError::InvalidInput`] for a
    /// deleted definition.
    pub(super) fn grazing_crossings_apart(
        &self,
        k: &Kernel,
        geometry: &impl ProtoBrep<O>,
        vd: VertexDefId,
        pc1: &PointClassification<O>,
        pc2: &PointClassification<O>,
    ) -> Result<Option<f64>> {
        let (on_edge, on_face, edge_side, face_side) = match (pc1.point_class(), pc2.point_class())
        {
            (PointClassType::Edge, PointClassType::Face) => (pc1, pc2, 1, 2),
            (PointClassType::Face, PointClassType::Edge) => (pc2, pc1, 2, 1),
            _ => return Ok(None),
        };
        let there = self
            .vertex_def(vd)
            .ok_or(dangling("vertex definition is deleted"))?;
        let set = [
            on_edge,
            on_face,
            there.brep_point_classif(edge_side),
            there.brep_point_classif(face_side),
        ];
        if !set.iter().all(|pc| pc.are_parameters_set()) {
            return Ok(None);
        }
        let curve = on_edge
            .object()
            .and_then(|e| geometry.edge_curve(e))
            .flatten()
            .and_then(|c| geometry.curve(c));
        let surface = on_face
            .object()
            .and_then(|f| geometry.face_surface(f))
            .flatten()
            .and_then(|s| geometry.surface(s));
        let (Some(curve), Some(surface)) = (curve, surface) else {
            return Ok(None);
        };
        let at = |t: f64, uv: Point2| -> Result<Option<(Point3, f64)>> {
            let found = curve.evaluate(k, t, 1, true, true).and_then(|d| {
                let normal = surface.evaluate_normal(k, uv, Side::Right, Side::Right)?;
                let sine = d.get(1).map(|t| t.dot(normal) / t.length());
                Ok(sine.filter(|s| s.is_finite()))
            });
            let sine = match found {
                Ok(Some(sine)) => sine,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Ok(None) | Err(_) => return Ok(None),
            };
            match curve.evaluate_point(k, t) {
                Ok(point) => Ok(Some((point, sine))),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(None),
            }
        };
        let here = at(on_edge.t_param(), on_face.uv_param())?;
        let old = at(
            there.brep_t_param(edge_side),
            there.brep_uv_param(face_side),
        )?;
        let (Some((here_at, here)), Some((old_at, old))) = (here, old) else {
            return Ok(None);
        };
        let dist = here_at.distance(old_at);
        if here * old >= 0.0 {
            return Ok(None);
        }
        let (here, old) = (here.abs(), old.abs());
        Ok(Some(2.0 * dist * (here.max(old) / (here + old))))
    }
}

/// Not upstream (#17595). Whether every point of `edge` between the parameters `piece` is
/// proved to lie within `band` of `face`'s surface over the face's domain. With `band` the
/// intersection tolerance that puts a point of the face on the edge, the edge lies in the face
/// there, and where between the two parameters it passes through the face is not determined. A
/// point of a part of the piece is no farther from the surface than either end of the
/// part plus the arc to that end, so the whole part is within half the sum of its two
/// ends' distances and its length ([`Curve::length_bound`], an upper bound). An end's
/// distance is that to the surface point a local solve finds from `uv_guess` (any surface
/// point bounds the distance from above). A part not proved is halved, at most
/// [`MAX_CROSSING_HALVINGS`] times, and a point found outside the band ends the proof; a
/// piece not proved is not in the band. The edge must also cross the face at both ends of the
/// piece: the sine of its tangent against the face's normal there at least
/// [`COINCIDENT_TANGENT_SINE`]. Tangent to the face at an end (the coincidence check's
/// angle), the edge runs in the face there, and the two points are the ends of a stretch the
/// two share, not one crossing. A smaller sine crosses where the edge is seen to pass through.
/// Twice the band over the sine is as far as a straight edge goes from one side of the band to
/// the other. The piece is no longer than that at the least sine above. That far past either end,
/// at the sine there is, the edge is out of the band, on one side of the face before the piece
/// and on the other after it. An edge that touches the face comes back out on the same side.
///
/// # Errors
///
/// Those of the evaluations and the local solves; `Unported` and `Cancelled` from the
/// length bound.
fn edge_piece_in_face_band<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    edge: O,
    piece: [f64; 2],
    face: O,
    uv_guess: Point2,
    band: f64,
) -> Result<bool> {
    let curve = geometry
        .edge_curve(edge)
        .flatten()
        .and_then(|c| geometry.curve(c));
    let surface = geometry
        .face_surface(face)
        .flatten()
        .and_then(|s| geometry.surface(s));
    let (Some(curve), Some(surface), Some(domain)) =
        (curve, surface, geometry.face_uv_domain(face))
    else {
        return Ok(false);
    };

    // the distance from the edge's point at `t` to a surface point near it, and that
    // point's parameters; `None` when the solve finds none
    let distance = |t: f64, guess: Point2| -> Result<Option<(f64, Point2)>> {
        let point = curve.evaluate_point(k, t)?;
        let solved =
            surface.local_point_solve::<O>(k, &domain, SolverOperation::Minimize, point, guess)?;
        if !solved.found {
            return Ok(None);
        }
        let on = Point2::new(
            solved.solution.start.param(0)?,
            solved.solution.start.param(1)?,
        );
        Ok(Some((point.distance(surface.evaluate_point(k, on)?), on)))
    };

    let [a, b] = if piece[0] <= piece[1] {
        piece
    } else {
        [piece[1], piece[0]]
    };
    let (Some(at_a), Some(at_b)) = (distance(a, uv_guess)?, distance(b, uv_guess)?) else {
        return Ok(false);
    };

    // A length the bound does not enclose (a curve kind without one, a width under its
    // rounding) proves nothing.
    let length = |a: f64, b: f64| -> Result<f64> {
        match curve.length_bound(k, &Extent1d::from_min_max(a, b), band) {
            Ok(bracket) => Ok(bracket.upper),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(f64::INFINITY),
        }
    };
    let tangent = |t: f64| -> Result<Vec3> {
        let derivatives = curve.evaluate(k, t, 1, true, true)?;
        Ok(derivatives.get(1).copied().unwrap_or_default())
    };
    let sine = |t: f64, on: Point2| -> Result<f64> {
        let tangent = tangent(t)?;
        let normal = surface.evaluate_normal(k, on, Side::Right, Side::Right)?;
        let sine = tangent.dot(normal) / tangent.length();
        // (a NaN sine, from a vanishing tangent, is no crossing)
        Ok(if sine.is_finite() { sine } else { 0.0 })
    };
    // The side of the surface the edge is on `past` beyond `t`, as the sign of its distance
    // along the normal; `None` past the edge's end and inside the band.
    let side = |t: f64, on: Point2, past: f64| -> Result<Option<f64>> {
        let t = t + past / tangent(t)?.length();
        let on_edge = |i: Extent1d| i.min() <= t && t <= i.max();
        if !geometry.edge_interval(edge).is_some_and(on_edge) {
            return Ok(None);
        }
        let Some((_, on)) = distance(t, on)? else {
            return Ok(None);
        };
        let normal = surface.evaluate_normal(k, on, Side::Right, Side::Right)?;
        let off = (curve.evaluate_point(k, t)? - surface.evaluate_point(k, on)?).dot(normal);
        Ok((off.abs() > band).then_some(off.signum()))
    };

    // An edge tangent to the face at either end (within the coincidence check's angle) runs
    // in the face there: the two points are the ends of a stretch the edge and the face
    // share, not one crossing, unless the edge is seen to pass through the face, the same
    // way at both ends.
    let (sine_a, sine_b) = (sine(a, at_a.1)?, sine(b, at_b.1)?);
    let least = min2(sine_a.abs(), sine_b.abs());
    if least < COINCIDENT_TANGENT_SINE {
        let way = sine_a.signum();
        if sine_b.signum() != way || length(a, b)? > 2.0 * band / COINCIDENT_TANGENT_SINE {
            return Ok(false);
        }
        let clear = 2.0 * band / least;
        if side(a, at_a.1, -clear)? != Some(-way) || side(b, at_b.1, clear)? != Some(way) {
            return Ok(false);
        }
    }
    let mut parts = vec![(a, at_a, b, at_b, 0_u32)];
    while let Some((a, at_a, b, at_b, halvings)) = parts.pop() {
        if 0.5 * (at_a.0 + at_b.0 + length(a, b)?) <= band {
            continue;
        }
        if halvings == MAX_CROSSING_HALVINGS {
            return Ok(false);
        }
        let mid = 0.5 * (a + b);
        let Some(at_mid) = distance(mid, at_a.1)?.filter(|at| at.0 <= band) else {
            return Ok(false);
        };
        parts.push((a, at_a, mid, at_mid, halvings + 1));
        parts.push((mid, at_mid, b, at_b, halvings + 1));
    }
    Ok(true)
}

/// Not upstream (WR-410; the SolidCraft fork's `sm_EdgeCrossingSine`): the sine of the
/// angle at which a curve interval's curve (`curve`, over `interval`) crosses the edge its
/// end classification `pc` lies on, at the interval's end (`at_end`) or start; `-1` when
/// that end is not on an edge with a curve, its parameters are unset, an evaluation
/// fails or a tangent vanishes.
///
/// # Errors
///
/// [`SolidError::Unported`] from the evaluations.
fn edge_crossing_sine<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    curve: Option<O>,
    interval: Extent1d,
    pc: &PointClassification<O>,
    at_end: bool,
) -> Result<f64> {
    let edge_curve = pc
        .edge_object()
        .and_then(|e| geometry.edge_curve(e))
        .flatten()
        .and_then(|c| geometry.curve(c));
    let curve = curve.and_then(|c| geometry.curve(c));
    let (Some(edge_curve), Some(curve)) = (edge_curve, curve) else {
        return Ok(-1.0);
    };
    if !pc.are_parameters_set() {
        return Ok(-1.0);
    }
    let mut t = pc.pre_snap_param();
    if t == BIG_DOUBLE || t == crate::math::UNDEF_DOUBLE {
        t = if at_end {
            interval.max()
        } else {
            interval.min()
        };
    }
    let tangent = |r: Result<Vec<Vec3>>| -> Result<Option<Vec3>> {
        match r {
            Ok(d) => Ok(d.get(1).copied()),
            Err(e) if e.is_unported_or_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let (Some(c), Some(e)) = (
        tangent(curve.evaluate(k, t, 1, !at_end, false))?,
        tangent(edge_curve.evaluate(k, pc.t_param(), 1, true, false))?,
    ) else {
        return Ok(-1.0);
    };
    let len = c.length() * e.length();
    if len.is_nan() || len <= 0.0 {
        return Ok(-1.0);
    }
    Ok(c.cross(e).length() / len)
}

/// Not upstream: the unit tangent of the edge `pc` classifies onto, at its point there;
/// `None` when it is on no edge with a curve, its parameters are unset, the evaluation
/// fails or the tangent vanishes.
fn edge_direction<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    pc: &PointClassification<O>,
) -> Result<Option<Vec3>> {
    if pc.point_class() != PointClassType::Edge || !pc.are_parameters_set() {
        return Ok(None);
    }
    let Some(curve) = pc
        .edge_object()
        .and_then(|e| geometry.edge_curve(e))
        .flatten()
        .and_then(|c| geometry.curve(c))
    else {
        return Ok(None);
    };
    let d = match curve.evaluate(k, pc.t_param(), 1, true, false) {
        Ok(d) => d.get(1).copied(),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    Ok(d.and_then(|t| {
        let len = t.length();
        (len.is_finite() && len > 0.0).then(|| t / len)
    }))
}

/// When an intersection curve crosses one face's boundary edge (`Edge` on that side, `Face`
/// on the other) and continues past `t` only because that face's padded UV domain extends
/// outside its trim loop (`PointClassType::Unknown` on exactly one side of `t`), return the
/// sub-domain of the curve lying on the face's inside side of `t`. This keeps
/// [`Curve::crossing_reach_within`] invariant to arbitrary UV domain padding outside the
/// face's trim loop.
fn crossing_curve_domain<O: ClassObject>(
    geometry: &impl ProtoBrep<O>,
    curve: Option<O>,
    t: f64,
    cc1: &CurveClassification<O>,
    cc2: &CurveClassification<O>,
    pc1: &PointClassification<O>,
    pc2: &PointClassification<O>,
) -> Result<Option<Extent1d>> {
    let edge_cc = match (pc1.point_class(), pc2.point_class()) {
        (PointClassType::Edge, PointClassType::Face) => cc1,
        (PointClassType::Face, PointClassType::Edge) => cc2,
        _ => return Ok(None),
    };
    let Some(crv) = curve.and_then(|c| geometry.curve(c)) else {
        return Ok(None);
    };
    let dom = crv.natural_interval();
    if !(dom.min() < t && t < dom.max()) {
        return Ok(None);
    }
    let mut left_mid: Option<PointClassType> = None;
    let mut right_mid: Option<PointClassType> = None;
    for idx in 0..edge_cc.size() {
        let iv = edge_cc.at(idx)?;
        if (iv.interval.max() - t).abs() == 0.0 {
            left_mid = Some(iv.mid.point_class());
        }
        if (iv.interval.min() - t).abs() == 0.0 {
            right_mid = Some(iv.mid.point_class());
        }
    }
    match (left_mid, right_mid) {
        (Some(PointClassType::Unknown), Some(right)) if right != PointClassType::Unknown => {
            Ok(Some(Extent1d::from_min_max(t, dom.max())))
        }
        (Some(left), Some(PointClassType::Unknown)) if left != PointClassType::Unknown => {
            Ok(Some(Extent1d::from_min_max(dom.min(), t)))
        }
        _ => Ok(None),
    }
}

/// Not upstream: the uncertainty region of a point at `position`, known to `tolerance`,
/// that the classifications `pc1`, `pc2` name (docs/booleans.md, "One point or two").
/// Where the point lies on an edge and a curve fixes it there (`crossing`: the curve of
/// the interval it ends, with its parameter there; or, for two classifications onto
/// edges, the other edge), the crossing is known along that edge only to the tolerance
/// over the sine of the angle between the two, the angle enclosed over the whole reach
/// ([`Curve::crossing_reach`]): the region is that reach either way along the edge's
/// tangent, widened by the tolerance and by how far the edge strays from its tangent
/// within the reach, enclosed ([`Curve::stray_from_line`]). Where no reach is proved (the
/// curves may run along each other within it, or have no hull) or it is longer, the region
/// reaches `limit`, the capture distance: as far as proto vertices are looked for at all;
/// where the edge's stray is not enclosed either, it is the ball of `limit`. A point with
/// no curve that lies on an edge of one B-rep and in a face of the other (a face pair's
/// single point, a degenerate interval) is where that edge crosses the face's surface,
/// known along the edge only to the tolerance over the sine of that angle, which nothing
/// here encloses: its reach is `limit` (an edge 1e-9 into a plane crosses it at 2.8e-5 rad,
/// so its two crossings 1.4e-4 apart are one point with the end of the line the two touch
/// along). Of several crossings the one known worst counts. Not upstream
/// (tangency-labs/solidcore#3339): an edge `along` marks (the interval runs along that seam,
/// [`runs_along_seam`]) is not crossed there and gives no crossing. Not upstream
/// (tangency-labs/solidcraft#32231): nor does an edge whose own curve the crossing one is (a
/// lamina's edge run against the other B-rep), where that curve crosses an edge of the other
/// B-rep there: the two edges fix the point. Their curves are the edges' own, with no
/// intersection curve's error between them, and the chords from the crossing may prove a reach
/// where the tangents do not ([`Curve::crossing_reach_by_chords`]). An intersection curve has
/// the tangents' bound alone: a boss 1.5e-5 past the edge of a half torus's flat face
/// (tangency-labs/solidcraft#18274) crosses that edge twice, and is joined at one point. Where
/// the curve crosses only a face, the edge's own curve proves no reach and leaves `limit`, as
/// for a point with no curve. Not upstream (tangency-labs/solidcraft#38217): an edge the interval
/// lies along outside the other B-rep's face ([`Along::Outside`]) gives no crossing where the
/// other edge's crossing there is proved to a reach short of `limit`. Any other point has the
/// ball of its tolerance.
#[allow(clippy::too_many_arguments)] // the point, what fixes it and how well
fn crossing_region<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    crossing: Option<(O, f64)>,
    crossing_domain: Option<Extent1d>,
    along: [Along; 2],
    pc1: &PointClassification<O>,
    pc2: &PointClassification<O>,
    position: Vec3,
    tolerance: f64,
    limit: f64,
) -> Result<DeclaredContact> {
    let edge_of = |pc: &PointClassification<O>| {
        (pc.point_class() == PointClassType::Edge && pc.are_parameters_set())
            .then(|| pc.edge_object())
            .flatten()
            .and_then(|e| geometry.edge_curve(e))
            .flatten()
            .and_then(|c| geometry.curve(c))
            .map(|c| (c, pc.t_param()))
    };
    let (edge1, edge2) = (edge_of(pc1), edge_of(pc2));
    // (the crossing curve and its parameter, `None` for a face's surface; the edge and its
    // parameter, the edge's classification)
    let mut crossings = Vec::new();
    // (whether the crossing curve is one B-rep's edge and crosses the other's)
    let mut between_edges = false;
    if let Some((curve, t)) = crossing.and_then(|(c, t)| geometry.curve(c).map(|c| (c, t))) {
        let own = |pc| crossing.is_some_and(|(c, _)| on_edge_curve(geometry, pc, c));
        // (the other B-rep's edge, where the curve crosses one)
        let crossed = [(edge1, pc1), (edge2, pc2)]
            .into_iter()
            .zip(along)
            .any(|((edge, pc), along)| edge.is_some() && along != Along::Edge && !own(pc));
        for ((edge, pc), along) in [(edge1, pc1), (edge2, pc2)].into_iter().zip(along) {
            // (not upstream, tangency-labs/solidcore#3339: an interval running along a seam
            // ends where it leaves it, not where it crosses it)
            if along == Along::Edge {
                continue;
            }
            // (not upstream, tangency-labs/solidcraft#32231: a curve does not cross itself)
            if crossed && own(pc) {
                between_edges = true;
                continue;
            }
            if let Some((e, s)) = edge {
                let outside = along == Along::Outside;
                crossings.push((Some((curve, t, crossing_domain)), e, s, pc, outside));
            }
        }
    } else {
        let on_face = |pc: &PointClassification<O>| pc.point_class() == PointClassType::Face;
        match (edge1, edge2) {
            (Some((a, t)), Some((e, s))) => crossings.push((Some((a, t, None)), e, s, pc2, false)),
            (Some((e, s)), None) if on_face(pc2) => crossings.push((None, e, s, pc1, false)),
            (None, Some((e, s))) if on_face(pc1) => crossings.push((None, e, s, pc2, false)),
            _ => {}
        }
    }
    // (the edge's direction, the reach along it, the edge and its parameter, whether the
    // interval lies along it outside the other face)
    let mut reaches = Vec::new();
    for (curve, edge, s, pc, outside) in crossings {
        let Some(along) = edge_direction(k, geometry, pc)? else {
            continue;
        };
        let reach = match curve {
            Some((curve, t, within)) => {
                let mut reach = match within {
                    Some(dom) => curve.crossing_reach_within(
                        k,
                        t,
                        edge,
                        s,
                        position,
                        tolerance,
                        Some(dom),
                    )?,
                    None => curve.crossing_reach(k, t, edge, s, position, tolerance)?,
                };
                if reach.is_none() && between_edges {
                    reach = curve.crossing_reach_by_chords(k, t, edge, s, position, tolerance)?;
                }
                reach.map_or(limit, |reach| reach.min(limit))
            }
            None => limit,
        };
        reaches.push((along, reach, edge, s, outside));
    }
    // (not upstream, tangency-labs/solidcraft#38217: the other edge fixes the end of a run
    // outside its face, where its crossing is proved)
    let fixed = reaches
        .iter()
        .any(|&(_, reach, _, _, outside)| !outside && reach < limit);
    let mut worst: Option<(Vec3, f64, &Curve, f64)> = None;
    for (along, reach, edge, s, outside) in reaches {
        if outside && fixed {
            continue;
        }
        if worst.is_none_or(|(_, old, _, _)| reach > old) {
            worst = Some((along, reach, edge, s));
        }
    }
    let Some((along, reach, edge, s)) = worst else {
        return Ok(DeclaredContact::of_point(position, tolerance));
    };
    let stray = edge.stray_from_line(k, s, along, position, reach)?;
    Ok(DeclaredContact::of_crossing(
        position,
        tolerance,
        along,
        stray.map(|stray| (reach, stray)),
        limit,
    ))
}

/// Not upstream: how an interval that ends on an edge lies to it there ([`runs_along_seam`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Along {
    /// Not known to lie along it: the interval's curve crosses the edge.
    No,
    /// Along it, and it does not cross it there.
    Edge,
    /// Along it outside the other B-rep's face, as far as an edge of that face: the crossing of
    /// the two edges, where that is proved ([`crossing_region`]).
    Outside,
}

/// Not upstream (tangency-labs/solidcore#3339): how an interval whose end classifies as
/// `end` and middle as `mid` runs along a seam that end lies on ([`Along::Edge`]), inside the
/// other B-rep's face (`other_mid`): both on the same edge, one with the same face on every
/// use. A seam bounds no material (docs/booleans.md, "Seams and poles"), so the face pair that classified the run is the only one that meets it there,
/// and where the run leaves the seam is where its curve does, known to its own tolerance:
/// an intersection curve running within the tolerance of the seam does not cross it at
/// that end, and its angle to the seam fixes no reach along it ([`crossing_region`]).
///
/// Not upstream (#24628): the same holds for any edge the run lies along up to a vertex of
/// the other B-rep (`other_end`): the vertex fixes where the run ends, and the curve, lying
/// along the edge, crosses it nowhere. Counted as a crossing, the run's curve and the edge are
/// one line, no reach is proved and the end's region spans the capture distance along the
/// edge: a ring joined on the rim of a disc of its radius, overlapping it by 0.01, made the
/// two ends of the 0.01 of seam the bodies share one proto vertex, and refused the join.
///
/// Not upstream (tangency-labs/solidcraft#38217): the piece of the run outside the other
/// B-rep's face (`other_mid` unclassified) that ends on an edge of that face is
/// [`Along::Outside`]. It lies along the same edge as the piece inside, and both end at one
/// point, the crossing of the two edges. A face pair on one plane classifies a copy of the
/// edge's curve, so the copy is not known for the edge's own ([`on_edge_curve`]). Counted as a
/// crossing of the edge, it gave the point the capture distance along it, though the piece
/// inside had the true reach: the corner of a slot's wall 3.6e-4 along that edge was made one
/// with it. It is a class of its own, since a sheet's edge run by its own curve against the
/// other B-rep has no middle classified either: [`crossing_region`] must still see that the
/// curve is the edge's own there, and prove the crossing by the chords where the tangents
/// prove none (tangency-labs/solidcraft#32231).
///
/// # Errors
///
/// Those of the edge's use walk.
fn runs_along_seam<O: ClassObject>(
    geometry: &impl ProtoBrep<O>,
    end: &PointClassification<O>,
    mid: &PointClassification<O>,
    other_end: &PointClassification<O>,
    other_mid: &PointClassification<O>,
) -> Result<Along> {
    let Some(e) = end.edge_object() else {
        return Ok(Along::No);
    };
    if mid.edge_object() != Some(e) {
        return Ok(Along::No);
    }
    if other_end.point_class() == PointClassType::Vertex {
        return Ok(Along::Edge);
    }
    let along = match (other_mid.point_class(), other_end.point_class()) {
        (PointClassType::Face, _) => Along::Edge,
        (PointClassType::Unknown, PointClassType::Edge) => Along::Outside,
        _ => return Ok(Along::No),
    };
    let faces = geometry.edge_use_faces(e)?;
    let one_face = faces.split_first().is_some_and(|(first, rest)| {
        first.is_some() && !rest.is_empty() && rest.iter().all(|f| f == first)
    });
    Ok(if one_face { along } else { Along::No })
}

/// Not upstream (tangency-labs/solidcraft#37090): extends [`runs_along_seam`] to a two-face
/// edge when the interval runs along it (`mid == end == edge`) up to a crossing edge of the
/// other B-rep (`other_end == Edge`, `other_mid != Edge`). Returning [`Along::Outside`] lets
/// [`crossing_region`] drop this edge's parallel self-crossing only when the other edge proves
/// a finite crossing reach short of `limit`.
fn runs_along_edge_at_crossing<O: ClassObject>(
    geometry: &impl ProtoBrep<O>,
    end: &PointClassification<O>,
    mid: &PointClassification<O>,
    other_end: &PointClassification<O>,
    other_mid: &PointClassification<O>,
) -> Result<Along> {
    let seam = runs_along_seam(geometry, end, mid, other_end, other_mid)?;
    if seam != Along::No {
        return Ok(seam);
    }
    let Some(e) = end.edge_object() else {
        return Ok(Along::No);
    };
    if mid.edge_object() != Some(e) {
        return Ok(Along::No);
    }
    if other_end.point_class() == PointClassType::Edge
        && other_mid.point_class() != PointClassType::Edge
    {
        return Ok(Along::Outside);
    }
    Ok(Along::No)
}

/// Not upstream (tangency-labs/solidcraft#37090): when both ends of an intersection interval
/// snapped independently onto vertices `V1`, `V2` of the two faces that lie farther apart than
/// `xsect_tol(V1, V2)`, checks whether the intersection curve actually crosses a non-seam
/// boundary edge of `F1` incident to `V1` and a non-seam boundary edge of `F2` incident to `V2`
/// at one common point between them (within each vertex's snap band). If so, updates `pc1` and
/// `pc2` to those edge crossings and returns the crossing parameter on the source curve.
#[allow(clippy::too_many_arguments)]
fn unsnap_apart_vertex_crossing<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    cc_curve: Option<O>,
    ivl: &Extent1d,
    face1: Option<O>,
    face2: Option<O>,
    pc1: &mut PointClassification<O>,
    pc2: &mut PointClassification<O>,
    at_end: bool,
) -> Result<Option<f64>> {
    struct EdgeHit<O> {
        edge: O,
        t_curve: f64,
        s_edge: f64,
        curve_point: Point3,
        edge_point: Point3,
        gap: f64,
        edge_tol: f64,
    }

    if pc1.point_class() != PointClassType::Vertex || pc2.point_class() != PointClassType::Vertex {
        return Ok(None);
    }
    let (Some(src_curve_h), Some(f1_h), Some(f2_h), Some(v1_h), Some(v2_h)) =
        (cc_curve, face1, face2, pc1.object(), pc2.object())
    else {
        return Ok(None);
    };
    let Some(src_curve) = geometry.curve(src_curve_h) else {
        return Ok(None);
    };
    let (
        Some((b1, EntityRef::Vertex(vid1))),
        Some((b1f, EntityRef::Face(fid1))),
        Some((b2, EntityRef::Vertex(vid2))),
        Some((b2f, EntityRef::Face(fid2))),
    ) = (
        geometry.topology_entity(v1_h),
        geometry.topology_entity(f1_h),
        geometry.topology_entity(v2_h),
        geometry.topology_entity(f2_h),
    )
    else {
        return Ok(None);
    };
    if !core::ptr::eq(b1, b1f) || !core::ptr::eq(b2, b2f) {
        return Ok(None);
    }
    let v1 = b1.vertex(vid1)?;
    let v2 = b2.vertex(vid2)?;
    let apart = v1.point.distance(v2.point);
    if !apart.is_finite() || apart <= EFF_ZERO {
        return Ok(None);
    }

    let collect_hits = |b: &crate::topology::Brep,
                        vid: VertexId,
                        fid: crate::topology::FaceId,
                        v_pt: Point3,
                        v_tol: f64,
                        src_zone: f64|
     -> Result<Vec<EdgeHit<O>>> {
        let mut hits = Vec::new();
        let snap_tol = xsect_tol_3d_from_zones(k, src_zone, v_tol);
        for eid in crate::topology::vertex::edges(b, vid, None)? {
            if crate::topology::vertex::is_seam_edge(b, eid)? {
                continue;
            }
            if !crate::topology::edge::faces(b, eid, None)?.contains(&fid) {
                continue;
            }
            let Some(edge_h) = geometry.topology_handle_in(b, EntityRef::Edge(eid)) else {
                continue;
            };
            let ed = b.edge(eid)?;
            let Some(ec) = ed.curve.as_ref() else {
                continue;
            };
            let hit_tol = xsect_tol_3d_from_zones(k, src_zone, ed.tolerance);
            let sols = match src_curve.global_curve_intersect::<CurveHandle>(
                k,
                ivl,
                ec,
                &ed.interval,
                hit_tol,
                &CurveIntersectOptions::default(),
            ) {
                Ok(s) => s,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };
            for sol in sols.as_slice() {
                if sol.solution_type != SolutionType::SingleValue {
                    continue;
                }
                let t_c = sol.start.param(0)?;
                let s_e = sol.start.param(1)?;
                let p_c = src_curve.evaluate_point(k, t_c)?;
                let p_e = ec.evaluate_point(k, s_e)?;
                let gap = p_c.distance(p_e);
                let dist_v = p_c.distance(v_pt);
                if gap <= hit_tol && dist_v <= snap_tol && dist_v < apart {
                    hits.push(EdgeHit {
                        edge: edge_h,
                        t_curve: t_c,
                        s_edge: s_e,
                        curve_point: p_c,
                        edge_point: p_e,
                        gap,
                        edge_tol: ed.tolerance,
                    });
                }
            }
        }
        Ok(hits)
    };

    let hits1 = collect_hits(
        b1,
        vid1,
        fid1,
        v1.point,
        v1.tolerance,
        pc1.src_zone_tol_3d(),
    )?;
    if hits1.is_empty() {
        return Ok(None);
    }
    let hits2 = collect_hits(
        b2,
        vid2,
        fid2,
        v2.point,
        v2.tolerance,
        pc2.src_zone_tol_3d(),
    )?;
    if hits2.is_empty() {
        return Ok(None);
    }

    let end_t = if at_end { ivl.max() } else { ivl.min() };
    let end_pt = src_curve.evaluate_point(k, end_t)?;
    let mut best: Option<(f64, &EdgeHit<O>, &EdgeHit<O>, f64)> = None;
    for h1 in &hits1 {
        for h2 in &hits2 {
            let curve_dist = h1.curve_point.distance(h2.curve_point);
            let edge_dist = h1.edge_point.distance(h2.edge_point);
            let pair_dist = max2(curve_dist, edge_dist);
            let pair_tol = xsect_tol_3d_from_zones(k, h1.edge_tol, h2.edge_tol);
            if pair_dist > pair_tol {
                continue;
            }
            let t_m = 0.5 * (h1.t_curve + h2.t_curve);
            // Only trim strictly inward from the apart-vertex endpoint: if `t_m` stays at
            // `end_t`, the curve did not overshoot the boundary and reclassifying the same
            // endpoint from `(Vertex, Vertex)` to `(Edge, Edge)` would bypass `#33616`.
            if !(t_m > ivl.min() + EFF_ZERO && t_m < ivl.max() - EFF_ZERO) {
                continue;
            }
            let p_m = src_curve.evaluate_point(k, t_m)?;
            if p_m.distance(end_pt) <= EFF_ZERO * (1.0 + end_pt.length()) {
                continue;
            }
            if best.is_none_or(|(d, _, _, _)| pair_dist < d) {
                best = Some((pair_dist, h1, h2, t_m));
            }
        }
    }
    let Some((_, h1, h2, t_m)) = best else {
        return Ok(None);
    };

    pc1.set_class_object(PointClassType::Edge, Some(h1.edge));
    pc1.set_t_param(h1.s_edge, false);
    pc1.set_gap_3d(h1.gap);
    pc2.set_class_object(PointClassType::Edge, Some(h2.edge));
    pc2.set_t_param(h2.s_edge, false);
    pc2.set_gap_3d(h2.gap);
    Ok(Some(t_m))
}

/// Not upstream (WR-410; the SolidCraft fork's `sm_CrossingSine`): the sine of the angle
/// at which a face pair's intersection curve crosses an edge at one end (`at_end`, else
/// the start) of the curve interval pair `ci1`, `ci2`: the smaller of the two when both
/// ends lie on edges, `-1` when neither does.
///
/// # Errors
///
/// Those of [`edge_crossing_sine`].
fn crossing_sine<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    classification1: &CurveClassification<O>,
    ci1: &CurveInterval<O>,
    classification2: &CurveClassification<O>,
    ci2: &CurveInterval<O>,
    at_end: bool,
) -> Result<f64> {
    let pick = |ci: &CurveInterval<O>| if at_end { ci.end } else { ci.start };
    let sine1 = edge_crossing_sine(
        k,
        geometry,
        classification1.curve(),
        ci1.interval,
        &pick(ci1),
        at_end,
    )?;
    let sine2 = edge_crossing_sine(
        k,
        geometry,
        classification2.curve(),
        ci2.interval,
        &pick(ci2),
        at_end,
    )?;
    if sine1 < 0.0 {
        return Ok(sine2);
    }
    if sine2 < 0.0 {
        return Ok(sine1);
    }
    Ok(sine1.min(sine2))
}

/// Not upstream: whether the curve of `crossing` (an interval's curve and its parameter at
/// the end `pc1` and `pc2` classify) crosses the two edges those lie on at a clear angle,
/// enclosed: for each edge [`Curve::crossing_reach`] proves a stretch about the curve's point
/// on which every tangent of the curve makes at least an angle `theta` with every tangent of
/// the edge, and the reach it returns, the two edges' intersection tolerance over
/// `sin theta`, is no more than that tolerance over the sine of
/// [`SECTOR_CLEAR_ANGLE`](crate::query::edge::SECTOR_CLEAR_ANGLE). A curve that leaves the
/// edges at a clear angle and bends to run along them inside that stretch has no such
/// enclosure. `false` with no curve, for the own curve of either edge, where a
/// classification has no edge curve or parameter, and where no reach is proved.
///
/// `false` too where the curve only cuts off a corner (#38274): the whole `stretch` of it
/// between its two ends is proved no longer than that greatest reach, and an end of either edge
/// lies within the reach of `at`. Neither end of the stretch is then placed apart from the
/// corner, and the two faces meet at that one point: a sliver whose corner lies in the other
/// face's plane reads as crossed 4e-5 beside the corner, and a vertex there cuts a triangle of
/// that size off the sliver, whose edges no longer order the faces round them. A longer
/// stretch that starts beside a corner is a crossing.
///
/// The length does not settle every such corner: some curves of 2e-5 need their vertex, and some
/// of 2e-4 build only without. So an operation that is refused may read these ends the other way
/// ([`crate::kernel::CornerEnds`]).
///
/// The curve is taken as the surface intersection gave it. Where the two faces touch at
/// that point (a twisted face through the plane of the other face), a face moved within its
/// tolerance meets the other in another curve, which need not end on the edges at all: the
/// angle says how well this curve's end is placed along the edges, not that every curve of
/// the two faces within their tolerances ends there.
///
/// # Errors
///
/// Those of the zone tolerances; an unported or cancelled evaluation.
fn crosses_edges_clear<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ProtoBrep<O>,
    crossing: Option<(O, f64)>,
    stretch: Option<Extent1d>,
    pc1: &PointClassification<O>,
    pc2: &PointClassification<O>,
) -> Result<bool> {
    let Some((curve_object, t)) = crossing else {
        return Ok(false);
    };
    if on_edge_curve(geometry, pc1, curve_object) || on_edge_curve(geometry, pc2, curve_object) {
        return Ok(false);
    }
    let Some(curve) = geometry.curve(curve_object) else {
        return Ok(false);
    };
    let at = match curve.evaluate(k, t, 0, true, false) {
        Ok(d) => d.first().copied(),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(at) = at else {
        return Ok(false);
    };
    let tolerance = xsect_tol_3d_from_zones(
        k,
        pc1.obj_zone_tol_3d(k, geometry)?,
        pc2.obj_zone_tol_3d(k, geometry)?,
    );
    let limit = tolerance / crate::math::det::sin(crate::query::edge::SECTOR_CLEAR_ANGLE);
    let mut edges = Vec::with_capacity(2);
    for pc in [pc1, pc2] {
        if !pc.are_parameters_set() {
            return Ok(false);
        }
        let Some(edge) = pc
            .edge_object()
            .and_then(|e| geometry.edge_curve(e))
            .flatten()
            .and_then(|c| geometry.curve(c))
        else {
            return Ok(false);
        };
        let reach = curve.crossing_reach(k, t, edge, pc.t_param(), at, tolerance)?;
        // (a NaN is not clear)
        if !reach.is_some_and(|reach| reach <= limit) {
            return Ok(false);
        }
        let Some(interval) = pc.edge_object().and_then(|e| geometry.edge_interval(e)) else {
            return Ok(false);
        };
        edges.push((edge, interval));
    }
    let crossing = !only_cuts_a_corner(k, curve, at, stretch, &edges, limit)?;
    Ok(k.contact_readings().is_crossing(crossing))
}

/// Not upstream (#38274): whether `curve` only cuts off a corner between the ends of its
/// `stretch`, one of them `at`: an end of one of `edges` lies within `limit` of `at`, and the
/// whole stretch is proved no longer than `limit`.
///
/// # Errors
///
/// An unported or cancelled evaluation.
fn only_cuts_a_corner(
    k: &Kernel,
    curve: &Curve,
    at: Point3,
    stretch: Option<Extent1d>,
    edges: &[(&Curve, Extent1d)],
    limit: f64,
) -> Result<bool> {
    let Some(stretch) = stretch else {
        return Ok(false);
    };
    let mut beside_corner = false;
    for (edge, interval) in edges {
        for end in [interval.min(), interval.max()] {
            let corner = match edge.evaluate_point(k, end) {
                Ok(corner) => corner,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            };
            beside_corner |= corner.distance(at) <= limit;
        }
    }
    if beside_corner {
        match curve.proved_length_at_most(k, &stretch, limit, CORNER_STRETCH_PIECES) {
            Ok(Some(true)) => return Ok(true),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(_) | Err(_) => {}
        }
    }
    Ok(false)
}

/// Not upstream (solidcraft#22787): whether `pc` lies on an edge whose curve is `curve`.
fn on_edge_curve<O: ClassObject>(
    geometry: &impl ProtoBrep<O>,
    pc: &PointClassification<O>,
    curve: O,
) -> bool {
    pc.point_class() == PointClassType::Edge
        && pc
            .edge_object()
            .and_then(|e| geometry.edge_curve(e))
            .flatten()
            == Some(curve)
}

/// Not upstream: moves `pc1` and `pc2`, a point classified onto an edge of each B-rep, to
/// where those two edges touch when they are circles in one plane that the contact rule
/// takes for touching (`Ellipse::touch_of_circles` at `contact_tol_3d`, as the edge/curve
/// intersections of the boolean read them), or (#15049) a circle and a
/// line in its plane a hair inside it ([`line_touch`]) or meeting it at one point near which
/// the surface intersection put its touch ([`meeting_beside`], only with `beside`: a point
/// with no curve through it), and the touching point lies on both edges within their
/// intersection tolerance. Any other pair is left as it is.
///
/// # Errors
///
/// Those of the circles' intersection; an unported or cancelled drop of the touching point.
fn touch_of_edges<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    pc1: &mut PointClassification<O>,
    pc2: &mut PointClassification<O>,
    beside: bool,
) -> Result<()> {
    if pc1.point_class() != PointClassType::Edge || pc2.point_class() != PointClassType::Edge {
        return Ok(());
    }
    // an edge's curve and interval
    let edge_curve = |pc: &PointClassification<O>| -> Result<Option<(&Curve, Extent1d)>> {
        let Some((b, EntityRef::Edge(e))) = pc.object().and_then(|o| geometry.topology_entity(o))
        else {
            return Ok(None);
        };
        let rec = b.edge(e)?;
        Ok(rec.curve.as_ref().map(|c| (c, rec.interval)))
    };
    let (Some((curve1, ivl1)), Some((curve2, ivl2))) = (edge_curve(pc1)?, edge_curve(pc2)?) else {
        return Ok(());
    };
    let tol = xsect_tol_3d_from_zones(
        k,
        pc1.obj_zone_tol_3d(k, geometry)?,
        pc2.obj_zone_tol_3d(k, geometry)?,
    );
    let touch = match (curve1.kind(), curve2.kind()) {
        (CurveKind::Ellipse(a), CurveKind::Ellipse(b)) if a.is_circle() && b.is_circle() => {
            let Some(touch) = a.touch_of_circles(b, tol, contact_tol_3d(k))? else {
                return Ok(());
            };
            touch
        }
        // Not upstream (#15049): a circle and a line in its plane, the line a hair inside
        // the circle, touch at one point (`Ellipse::intersect_with_line` at the contact
        // tolerance, the point moved to an end of either on the stretch between upstream's
        // two crossings), as the edge/curve intersections of the boolean read them.
        (CurveKind::Ellipse(c), CurveKind::Line(l)) if c.is_circle() => {
            match line_touch(k, (curve1, c, &ivl1), (l, &ivl2), tol)? {
                Some(p) => p,
                None if !beside => return Ok(()),
                None => match meeting_beside(
                    k,
                    geometry,
                    pc1,
                    (curve1, c, &ivl1),
                    (curve2, l, &ivl2),
                    tol,
                )? {
                    Some(p) => p,
                    None => return Ok(()),
                },
            }
        }
        (CurveKind::Line(l), CurveKind::Ellipse(c)) if c.is_circle() => {
            match line_touch(k, (curve2, c, &ivl2), (l, &ivl1), tol)? {
                Some(p) => p,
                None if !beside => return Ok(()),
                None => match meeting_beside(
                    k,
                    geometry,
                    pc1,
                    (curve2, c, &ivl2),
                    (curve1, l, &ivl1),
                    tol,
                )? {
                    Some(p) => p,
                    None => return Ok(()),
                },
            }
        }
        _ => return Ok(()),
    };
    // the touching point on both edges' arcs: dropped onto each edge's interval within
    // their tolerance (a drop that fails leaves the point where it was)
    let (mut q1, mut q2) = (*pc1, *pc2);
    for q in [&mut q1, &mut q2] {
        match q.compute_point_parameters(k, geometry, touch) {
            Ok(()) if q.deviation() <= tol => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(()) | Err(_) => return Ok(()),
        }
    }
    *pc1 = q1;
    *pc2 = q2;
    Ok(())
}

/// Not upstream (#15049): where the arc of `circle` over `circle_ivl` and the line `line`
/// over `line_ivl` touch by the contact rule: their one meeting at [`contact_tol_3d`]
/// (`Ellipse::intersect_with_line`, which takes a line a hair inside the circle for a touch
/// and moves it to an end of the arc or the line on the stretch between the two crossings),
/// where at zero contact they do not meet at that point (the contact rule made it). `None`
/// for a plain crossing, a line out of the circle's plane, or anything but one meeting.
///
/// # Errors
///
/// Those of the intersections and the evaluation.
fn line_touch(
    k: &Kernel,
    (circle_curve, circle, circle_ivl): (&Curve, &crate::curve::ellipse::Ellipse, &Extent1d),
    (line, line_ivl): (&crate::curve::line::Line, &Extent1d),
    tol: f64,
) -> Result<Option<Point3>> {
    let in_contact = circle.intersect_with_line::<()>(
        k,
        circle_ivl,
        line,
        line_ivl,
        tol,
        contact_tol_3d(k),
        None,
        None,
    )?;
    let [touch] = in_contact.solutions[..] else {
        return Ok(None);
    };
    if touch.solution_type != SolutionType::SingleValue {
        return Ok(None);
    }
    // the contact rule made it: at zero contact the two cross elsewhere, twice or not at all
    let point = circle_curve.evaluate_point(k, touch.start.param(0)?)?;
    let plain =
        circle.intersect_with_line::<()>(k, circle_ivl, line, line_ivl, tol, 0.0, None, None)?;
    if let [crossing] = plain.solutions[..] {
        if circle_curve
            .evaluate_point(k, crossing.start.param(0)?)?
            .distance(point)
            <= tol
        {
            return Ok(None);
        }
    }
    Ok(Some(point))
}

/// Not upstream (#15049): where a point `pc` classified onto a circle edge and onto a line
/// edge in its plane stands for their one meeting. The surface intersection of two faces
/// tangent at a corner finds their touch wherever the rounding of the faces puts it inside
/// the band in which the two edges at that corner lie within the tolerance of each other
/// (√(2rτ) long for the circle's radius r: a cusp's arc running tangentially into its line,
/// swept onto the line's face, touched it 1.5e-4 from the corner, and the line edge was split
/// there while the arc was not). Where the two edges meet at one point by the contact rule
/// ([`Ellipse::intersect_with_line`](crate::curve::ellipse::Ellipse::intersect_with_line) at
/// [`contact_tol_3d`], as [`line_touch`] reads it), that meeting lies farther than `tol` from
/// the point, but within a thousand times it, and the point and the meeting both lie within `tol` of both edges and the whole straight
/// stretch between them lies within `tol` of both (the edges within the tolerance of each
/// other all along it, as the cap rule reads a band, docs/booleans.md §6), the point is that
/// meeting. The stretch is enclosed, not sampled: the distance to a line is convex, so its two
/// ends bound it; for the circle [`stretch_within_circle`] bounds the out-of-plane and the
/// radial deviation over the stretch in outward-rounded intervals. `None` otherwise, or when a point cannot be read or dropped.
///
/// # Errors
///
/// Those of the intersection; an unported or cancelled evaluation or drop.
fn meeting_beside<O: ClassObject>(
    k: &Kernel,
    geometry: &impl ClassGeometry<O>,
    pc: &PointClassification<O>,
    (circle_curve, circle, circle_ivl): (&Curve, &crate::curve::ellipse::Ellipse, &Extent1d),
    (line_curve, line, line_ivl): (&Curve, &crate::curve::line::Line, &Extent1d),
    tol: f64,
) -> Result<Option<Point3>> {
    let at = match pc.find_obj_point_3d(k, geometry) {
        Ok(p) => p,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let meetings = circle.intersect_with_line::<()>(
        k,
        circle_ivl,
        line,
        line_ivl,
        tol,
        contact_tol_3d(k),
        None,
        None,
    )?;
    let [meeting] = meetings.solutions[..] else {
        return Ok(None);
    };
    if meeting.solution_type != SolutionType::SingleValue {
        return Ok(None);
    }
    let meeting = circle_curve.evaluate_point(k, meeting.start.param(0)?)?;
    let apart = meeting.distance(at);
    // (a NaN distance refuses: every comparison below is false for it)
    let within = apart > tol && apart <= 1000.0 * tol;
    if !within {
        return Ok(None);
    }
    for point in [at, meeting] {
        for (curve, interval) in [(circle_curve, circle_ivl), (line_curve, line_ivl)] {
            let near = match curve.drop_point(
                k,
                interval,
                point,
                None,
                0.0,
                None,
                SolverOperation::Minimize,
            ) {
                Ok(near) => near,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            let on = near.success && near.distance <= tol;
            if !on {
                return Ok(None);
            }
        }
    }
    if !stretch_within_circle(circle, meeting, at, tol) {
        return Ok(None);
    }
    Ok(Some(meeting))
}

/// Not upstream (#15049): whether every point of the straight stretch from `from` to `to`
/// lies within `tol` of the full circle `circle`, by enclosure: the out-of-plane distance is
/// linear along the stretch and the in-plane distance from the centre convex, so over the
/// stretch the out-of-plane distance is at most that at an end, the radius exceeds the
/// radius of the circle at most as at an end, and falls short of it at most by the least
/// in-plane distance from the centre to the stretch's line (taken only where the foot of
/// the perpendicular may lie on the stretch). The distance to the circle is then at most
/// the hypotenuse of the two worst deviations. All in outward-rounded intervals; `false` for
/// anything not finite or a stretch with no in-plane extent.
fn stretch_within_circle(
    circle: &crate::curve::ellipse::Ellipse,
    from: Point3,
    to: Point3,
    tol: f64,
) -> bool {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::geom::interval_vector::{dot, norm, square, unit};
    let xyz = |p: Point3| [Ivl::from(p.x), Ivl::from(p.y), Ivl::from(p.z)];
    let sub = |[ax, ay, az]: [Ivl; 3], [bx, by, bz]: [Ivl; 3]| [ax - bx, ay - by, az - bz];
    let position = circle.position();
    let Some(axis) = unit(xyz(position.z_axis())) else {
        return false;
    };
    let centre = xyz(position.origin());
    let radius = Ivl::from(circle.x_radius());
    // an end's out-of-plane height, in-plane vector from the centre and its length
    let end = |p: Point3| {
        let w = sub(xyz(p), centre);
        let height = dot(w, axis);
        let flat = sub(w, axis.map(|v| v * height));
        (height, flat, norm(flat))
    };
    let (height_from, flat_from, rho_from) = end(from);
    let (height_to, flat_to, rho_to) = end(to);
    let run = sub(flat_to, flat_from);
    let run_sq = dot(run, run);
    if !run_sq.is_finite() || run_sq.lo <= 0.0 {
        return false;
    }
    let along = dot(flat_from, run);
    let foot = (Ivl::from(0.0) - along) / run_sq;
    let mut least = rho_from.lo.min(rho_to.lo);
    if foot.hi > 0.0 && foot.lo < 1.0 {
        let nearest = (dot(flat_from, flat_from) - along * along / run_sq).sqrt();
        least = least.min(nearest.lo);
    }
    let over = (rho_from - radius).hi.max((rho_to - radius).hi).max(0.0);
    let under = (radius - Ivl::from(least)).hi.max(0.0);
    let rise = Ivl::from(height_from.mag().max(height_to.mag()));
    let dev = Ivl::from(over.max(under));
    let worst = square(rise) + square(dev);
    let limit = Ivl::from(tol) * Ivl::from(tol);
    worst.is_finite() && limit.is_finite() && worst.hi <= limit.lo
}

#[cfg(test)]
mod tests {
    use super::super::p1::proto::{EdgeDefinition, ProtoGeometry, ProtoTopology, VertexDefinition};
    use super::*;
    use crate::curve::line::Line;
    use crate::error::SM_ERR;
    use crate::geom::extent2d::Extent2d;
    use crate::intersect::point_class::PointClassType;
    use crate::math::{det, Point2, Point3};
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::surface::cone::Cone;
    use crate::surface::surface::Surface;
    use crate::surface::volume::Volume;
    use crate::topology::{Brep, VertexId};

    /// An intersector without relationships has no mated pair to unlink.
    #[test]
    fn no_mates_has_no_relationship_to_remove() {
        let e = Mates::<H>::remove_relationship(&mut NoMates, vtx(0), vtx(1)).unwrap_err();
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NotAMatedPair));
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed, "{e}");
    }

    /// The band about a plane holds a point proved in it, rounding counted: near its edge from
    /// inside, and not at it or past it, nor where the coordinates' own rounding is wider than the
    /// band, nor for a value that is not finite.
    #[test]
    fn a_point_is_in_a_flat_faces_band_only_where_that_is_proved() {
        let face = |origin: Point3| FlatFace {
            origin,
            unit_normal: Vec3::new(0.0, 0.0, 1.0),
            tolerance: 5e-7,
        };
        let near = face(Point3::new(1.0, 2.0, 3.0));
        for side in [1.0, -1.0] {
            let at = |h: f64| Point3::new(4.0, -5.0, 3.0 + side * h);
            assert!(near.within(at(0.0), 10.0, 5e-7));
            assert!(near.within(at(4.999e-7), 10.0, 5e-7));
            assert!(!near.within(at(5e-7), 10.0, 5e-7));
            assert!(!near.within(at(5.001e-7), 10.0, 5e-7));
        }
        // 1e9 from the origin a coordinate is rounded by 1e-7, and so is one computed from there
        let far = face(Point3::new(1e9, 0.0, 0.0));
        assert!(!far.within(Point3::new(1e9, 0.0, 0.0), 0.0, 5e-7));
        let origin = Point3::new(1.0, 2.0, 3.0);
        assert!(near.within(origin, 0.0, 5e-7));
        assert!(!near.within(origin, 1e9, 5e-7));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!near.within(Point3::new(bad, 0.0, 3.0), 0.0, 5e-7));
            assert!(!near.within(Point3::new(0.0, 0.0, bad), 0.0, 5e-7));
        }
        assert!(!near.within(origin, f64::INFINITY, 5e-7));
        assert!(!near.within(origin, 0.0, f64::NAN));
    }

    /// A point is past a flat face's band only where that is proved: not at its edge, nor where the
    /// coordinates' own rounding is wider than the distance past it, nor for a value that is not
    /// finite. Between the two readings a point is neither within the band nor past it.
    #[test]
    fn a_point_is_past_a_flat_faces_band_only_where_that_is_proved() {
        let face = |origin: Point3| FlatFace {
            origin,
            unit_normal: Vec3::new(0.0, 0.0, 1.0),
            tolerance: 5e-7,
        };
        let near = face(Point3::new(1.0, 2.0, 3.0));
        for side in [1.0, -1.0] {
            let at = |h: f64| Point3::new(4.0, -5.0, 3.0 + side * h);
            assert!(near.past(at(2.001e-5), 0.0, 2e-5));
            assert!(!near.past(at(2e-5), 0.0, 2e-5));
            assert!(!near.past(at(1.999e-5), 0.0, 2e-5));
            assert!(!near.past(at(0.0), 0.0, 2e-5));
        }
        // a corner 1.5 tolerances off the plane, stored three off it: its vertex's tolerance of four
        // reaches back to the corner and past the plane
        let (corner, tolerance) = (Point3::new(4.0, -5.0, 3.0 + 3e-5), 4e-5);
        assert!(near.past(corner, 0.0, 2e-5));
        assert!(!near.past(corner, tolerance, 2e-5));
        assert!(near.past(corner, 0.9e-5, 2e-5));
        assert!(!near.past(corner, 1.1e-5, 2e-5));
        assert!(!near.past(corner, f64::NAN, 2e-5));
        // 1e9 from the origin a coordinate is rounded by 1e-7
        let far = face(Point3::new(1e9, 0.0, 0.0));
        let at = Point3::new(1e9, 0.0, 2.001e-5);
        assert!(!far.past(at, 0.0, 2e-5) && !far.within(at, 0.0, 2e-5));
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!near.past(Point3::new(bad, 0.0, 3.0), 0.0, 2e-5));
            assert!(!near.past(Point3::new(0.0, 0.0, bad), 0.0, 2e-5));
        }
        assert!(!near.past(Point3::new(1.0, 2.0, 4.0), 0.0, f64::NAN));
    }

    /// Pieces lead on over any number of corners, to a corner that is not where they start, and a
    /// search stops when it is asked to.
    #[test]
    fn pieces_lead_to_another_corner_or_not() {
        let k = Kernel::default();
        let pv = ProtoVertexId::from_index;
        let mut along: BTreeMap<ProtoVertexId, Vec<ProtoVertexId>> = BTreeMap::new();
        // a chain 0-1-2-3, a ring 3-4-5, and a piece 7-8 apart
        for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 4), (4, 5), (5, 3), (7, 8)] {
            along.entry(pv(a)).or_default().push(pv(b));
            along.entry(pv(b)).or_default().push(pv(a));
        }
        let leads = |from, to: &[u32]| {
            let to: Vec<_> = to.iter().copied().map(pv).collect();
            leads_to_another(&k, &along, pv(from), &to).unwrap()
        };
        assert!(leads(0, &[5]));
        assert!(leads(5, &[0]));
        // the second of two corners is the one it leads to
        assert!(leads(0, &[8, 3]));
        assert!(!leads(0, &[7]));
        assert!(!leads(0, &[0]));
        assert!(!leads(0, &[]));
        assert!(!leads(9, &[0]));
        let mut stopped = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        stopped.set_cancel_token(token);
        let end = leads_to_another(&stopped, &along, pv(0), &[pv(5)]);
        assert!(end.unwrap_err().is_cancelled());
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct H(usize, ClassObjectKind);

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            self.1
        }
    }

    const fn vtx(i: usize) -> H {
        H(i, ClassObjectKind::Vertex)
    }

    const fn edg(i: usize) -> H {
        H(i, ClassObjectKind::Edge)
    }

    /// Vertices 0 and 1 of B-rep 1 coincide and are joined by the long edges 0 and 1
    /// (both on curve 0); vertices 2 and 3 of B-rep 2 are far apart. Records every
    /// `GlueVertices` call and refuses one of a vertex already glued away; records
    /// every `SqueezeEdge` and `DeleteEdge` (after a squeeze, `edge_other_vertex` answers
    /// vertex 0).
    struct Pool {
        curves: Vec<Curve>,
        glued: Vec<(H, H)>,
        squeezed: Vec<H>,
        deleted: Vec<H>,
        /// Optional override `(v, edges)` for `vertex_common_edges` and `other_vtx`
        /// returned by `edge_other_vertex` (for closed-loop edge tests).
        closed_loop: Option<(H, Vec<H>)>,
        /// The points `brep_point_3d_classify` was asked about: vertex `1000 + i` is at
        /// `points[i]`.
        points: Vec<Point3>,
        /// A B-rep, its vertex at the end of a seam edge, and the handles that stand for it.
        seam: Option<(Brep, VertexId, Vec<H>)>,
        /// The face of each use of any edge.
        use_faces: Vec<Option<H>>,
        /// The surface every face is on.
        surface: Option<Surface>,
    }

    impl Pool {
        fn new() -> Self {
            Self::with_length(10.0)
        }

        /// As [`Pool::new`] with edges `length` long.
        fn with_length(length: f64) -> Self {
            let line = Line::create_line_segment(
                3,
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(length, 0.0, 0.0),
                None,
            )
            .unwrap();
            Self {
                curves: vec![Curve::from(line)],
                glued: Vec::new(),
                squeezed: Vec::new(),
                deleted: Vec::new(),
                closed_loop: None,
                points: Vec::new(),
                seam: None,
                use_faces: Vec::new(),
                surface: None,
            }
        }
    }

    impl ClassGeometry<H> for Pool {
        fn topology_entity(&self, o: H) -> Option<(&Brep, EntityRef)> {
            let (b, v, handles) = self.seam.as_ref()?;
            handles.contains(&o).then_some((b, EntityRef::Vertex(*v)))
        }
        fn curve(&self, o: H) -> Option<&Curve> {
            (o.1 == ClassObjectKind::Curve)
                .then(|| self.curves.get(o.0))
                .flatten()
        }
        fn surface(&self, _o: H) -> Option<&Surface> {
            self.surface.as_ref()
        }
        fn volume(&self, _o: H) -> Option<&Volume> {
            None
        }
        fn point(&self, _o: H) -> Option<Point3> {
            None
        }
        /// Vertices 4.. lie on the x axis: 4 at x = 20, then 1.5e-5 and 2.8e-5 past it.
        fn classification_vertex_point(&self, vertex: H) -> Option<Point3> {
            // the vertices `brep_point_3d_classify` made, at the points it was asked about
            if let Some(&p) = vertex.0.checked_sub(1000).and_then(|i| self.points.get(i)) {
                return Some(p);
            }
            let dx = match vertex.0 {
                4 => 0.0,
                5 => 1.5e-5,
                6 => 2.8e-5,
                _ => return None,
            };
            Some(Point3::new(20.0 + dx, 0.0, 0.0))
        }
        fn topology_zone_tol_3d(&self, object: H) -> Option<f64> {
            (object.1 == ClassObjectKind::Vertex && object.0 >= 4).then_some(1e-5)
        }
    }

    impl ProtoGeometry<H> for Pool {
        fn curve_mut(&mut self, o: H) -> Option<&mut Curve> {
            (o.1 == ClassObjectKind::Curve)
                .then(|| self.curves.get_mut(o.0))
                .flatten()
        }
    }

    impl ProtoTopology<H> for Pool {
        fn vertex_use_faces(&self, _vertex: H) -> Result<Vec<Option<H>>> {
            Ok(Vec::new())
        }
        fn edge_use_faces(&self, _edge: H) -> Result<Vec<Option<H>>> {
            Ok(self.use_faces.clone())
        }
        fn edge_start_vertex(&self, _edge: H) -> Result<Option<H>> {
            Ok(Some(vtx(0)))
        }
        fn edge_other_vertex(&self, _edge: H, vertex: Option<H>) -> Result<Option<H>> {
            if self.closed_loop.is_some() {
                return Ok(vertex);
            }
            Ok(Some(if self.squeezed.is_empty() {
                vtx(1)
            } else {
                vtx(0)
            }))
        }
        fn vertex_point(&self, vertex: H) -> Result<Point3> {
            if let Some(&p) = vertex.0.checked_sub(1000).and_then(|i| self.points.get(i)) {
                return Ok(p);
            }
            Ok(match vertex.0 {
                2 => Point3::new(0.0, 5.0, 0.0),
                3 => Point3::new(0.0, -5.0, 0.0),
                _ => Point3::new(0.0, 0.0, 0.0),
            })
        }
        fn edge_brep(&self, _edge: H) -> Result<Option<crate::geom::attribute::ObjectKey>> {
            Ok(None)
        }
        fn edge_faces(&self, _edge: H) -> Result<Vec<H>> {
            Ok(Vec::new())
        }
    }

    impl ProtoBrep<H> for Pool {
        fn edge_interval(&self, _edge: H) -> Option<Extent1d> {
            Some(self.curves.first()?.natural_interval())
        }
        /// Edge `10 + i` is on curve `i`, every other one on curve 0.
        fn edge_curve(&self, edge: H) -> Option<Option<H>> {
            let i = edge.0.saturating_sub(10);
            Some(Some(H(i, ClassObjectKind::Curve)))
        }
        fn topology_tolerance(&self, _topo: H) -> Option<f64> {
            Some(1e-5)
        }
        fn face_uv_domain(&self, _face: H) -> Option<Extent2d> {
            self.surface
                .as_ref()
                .map(Surface::natural_uv_domain_if_built)
        }
        fn set_face_uv_domain(&mut self, _face: H, _domain: Extent2d) -> Option<()> {
            None
        }
        fn face_surface(&self, _face: H) -> Option<Option<H>> {
            self.surface
                .as_ref()
                .map(|_| Some(H(0, ClassObjectKind::Surface)))
        }
        fn edge_edgeuse_of_face(&self, _edge: H, _face: H) -> Result<Option<H>> {
            Ok(None)
        }
        fn edge_is_connected_to_face(&self, _edge: H, _face: H) -> Result<bool> {
            Ok(false)
        }
        fn insert_curve(&mut self, curve: Curve) -> Option<H> {
            self.curves.push(curve);
            Some(H(self.curves.len() - 1, ClassObjectKind::Curve))
        }
        fn vertex_common_edges(&self, v1: H, v2: H) -> Result<Vec<H>> {
            if let Some((v, ref edges)) = self.closed_loop {
                if (v1, v2) == (v, v) {
                    return Ok(edges.clone());
                }
            }
            Ok(if (v1, v2) == (vtx(0), vtx(1)) {
                vec![edg(0), edg(1)]
            } else {
                Vec::new()
            })
        }
        fn face_curve_on_classify(
            &self,
            _k: &Kernel,
            _face: H,
            _do_point_classify: bool,
            _cc: &mut CurveClassification<H>,
        ) -> Result<bool> {
            Ok(false)
        }
        fn face_trim_uv_domain(&mut self, _k: &Kernel, _face: H) -> Result<Extent2d> {
            Err(SolidError::invalid_input("test", "unused"))
        }
        fn face_point_classify_uv(
            &mut self,
            _k: &Kernel,
            _face: H,
            _uv: Point2,
            _source_tolerance: f64,
        ) -> Result<PointClassType> {
            Err(SolidError::invalid_input("test", "unused"))
        }
        fn brep_squeeze_edge(
            &mut self,
            _k: &mut Kernel,
            _brep: H,
            edge: H,
            _survivor: H,
        ) -> Result<()> {
            self.squeezed.push(edge);
            Ok(())
        }
        fn brep_point_3d_classify(
            &mut self,
            _k: &Kernel,
            _brep: H,
            point: Point3,
            tolerance: f64,
            _boundary_intersections: bool,
        ) -> Result<PointClassification<H>> {
            // a vertex of its own at each point classified (where a split puts one)
            self.points.push(point);
            let mut pc = PointClassification::new(tolerance);
            pc.set_class_object(PointClassType::Vertex, Some(vtx(999 + self.points.len())));
            Ok(pc)
        }
        fn brep_make_edge_in_face(
            &mut self,
            _k: &Kernel,
            _brep: H,
            _face: H,
            _start: H,
            _end: H,
            _curve: Curve,
            _uv_curve: Option<Curve>,
            _interval: Extent1d,
            _orientation: OrientType,
            _tolerance: f64,
        ) -> Result<(Option<H>, Option<H>, Option<H>)> {
            Err(SolidError::invalid_input("test", "unused"))
        }
        fn edgeuse_evaluate_binormal(&mut self, _k: &Kernel, _eu: H, _param: f64) -> Result<Vec3> {
            Err(SolidError::invalid_input("test", "unused"))
        }
    }

    impl BrepGlue<H> for Pool {
        fn delete_edge(&mut self, _k: &mut Kernel, _brep: H, edge: H) -> Result<()> {
            self.deleted.push(edge);
            Ok(())
        }
        fn collapse_closed_edge(&mut self, _k: &mut Kernel, _brep: H, edge: H) -> Result<()> {
            self.deleted.push(edge);
            Ok(())
        }
        fn glue_vertices(
            &mut self,
            _k: &mut Kernel,
            _brep: H,
            v1: H,
            v2: H,
            _opt_wire_edges_in_brep: Option<&[H]>,
        ) -> Result<()> {
            let again = self.glued.iter().any(|&(_, gone)| gone == v2);
            self.glued.push((v1, v2));
            if again {
                return Err(SolidError::invalid_input(
                    "test",
                    "vertex already glued away",
                ));
            }
            Ok(())
        }
    }

    /// Two edges cross at 30 degrees (tangency-labs/solidcraft#32231), known along either to
    /// `1e-5 / sin 30 = 2e-5`: whichever edge's own curve ends an interval there, the region
    /// reaches that far, as where no curve does. The own curve counted as crossing its edge
    /// gave the capture distance. It still does where the curve is in a face of the other
    /// B-rep, or both edges are on it: nothing there says at what angle the edge is crossed.
    #[test]
    fn an_edge_s_own_curve_does_not_cross_it_where_it_crosses_another_edge() {
        let k = Kernel::default();
        let mut pool = Pool::new();
        let p = Point3::new(5.0, 0.0, 0.0);
        let (sin, cos) = det::sin_cos(30.0_f64.to_radians());
        let d = Vec3::new(cos, sin, 0.0);
        pool.curves
            .push(Curve::from(Line::from_points(p - d, p + d, 3)));
        let on_edge = |i: usize| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(PointClassType::Edge, Some(edg(10 + i)));
            pc.set_t_param(0.5, false);
            pc
        };
        let mut on_face = PointClassification::new(1e-5);
        on_face.set_class_object(PointClassType::Face, Some(H(60, ClassObjectKind::Face)));
        let limit = 1e-2;
        let half = |own: Option<usize>, pc1: &PointClassification<H>, pc2: &_| {
            let crossing = own.map(|i| (H(i, ClassObjectKind::Curve), 0.5));
            let region = crossing_region(
                &k,
                &pool,
                crossing,
                None,
                [Along::No; 2],
                pc1,
                pc2,
                p,
                1e-5,
                limit,
            )
            .unwrap();
            0.5 * (region.b - region.a).length()
        };
        for own in [None, Some(0), Some(1)] {
            let found = half(own, &on_edge(0), &on_edge(1));
            assert!((2e-5..2.001e-5).contains(&found), "{own:?}: {found}");
        }
        for found in [
            half(Some(0), &on_edge(0), &on_face),
            half(Some(1), &on_face, &on_edge(1)),
            half(None, &on_edge(0), &on_face),
            half(Some(0), &on_edge(0), &on_edge(0)),
        ] {
            assert!((found - limit).abs() < 1e-12, "{found}");
        }
    }

    /// A sheet's edge run along up to an edge of the other B-rep's face
    /// (tangency-labs/solidcraft#38217): the piece inside that face does not cross the edge it
    /// lies along, and the piece outside it is told apart. A piece outside that ends on no
    /// edge, one whose middle is on another edge, and one along an edge between two faces are
    /// not known to run along it.
    #[test]
    fn a_run_along_a_sheet_s_edge_is_told_apart_inside_and_outside_the_other_face() {
        let pc = |class: PointClassType, o: Option<H>| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(class, o);
            pc
        };
        let (sheet, next) = (H(60, ClassObjectKind::Face), H(61, ClassObjectKind::Face));
        let (own, other) = (
            pc(PointClassType::Edge, Some(edg(10))),
            pc(PointClassType::Edge, Some(edg(11))),
        );
        let inside = pc(PointClassType::Face, Some(next));
        let outside = pc(PointClassType::Unknown, None);
        let mut pool = Pool::new();
        pool.use_faces = vec![Some(sheet); 2];
        for (mid, other_end, other_mid, along) in [
            (&own, &other, &inside, Along::Edge),
            (&own, &other, &outside, Along::Outside),
            (&own, &inside, &outside, Along::No),
            (&own, &other, &other, Along::No),
            (&other, &other, &outside, Along::No),
        ] {
            assert_eq!(
                runs_along_seam(&pool, &own, mid, other_end, other_mid).unwrap(),
                along,
                "{mid:?} {other_end:?} {other_mid:?}"
            );
        }
        pool.use_faces = vec![Some(sheet), Some(next)];
        assert_eq!(
            runs_along_seam(&pool, &own, &own, &other, &outside).unwrap(),
            Along::No
        );
    }

    /// The end of a run along a line outside the other sheet, whose edge is a circle of radius
    /// `r` = 0.08 that the line cuts a cap of depth `d` off (tangency-labs/solidcraft#38217). The
    /// two cross at the angle `acos(1 - d / r)`, twice, `2 h` apart, `h = sqrt(2 r d - d^2)`.
    ///
    /// At `d = r` they cross squarely, known to the tolerance 1e-5: a copy of the line, whose
    /// piece outside counted as crossing the line itself, gave the capture distance.
    ///
    /// At `d` = 1.8e-5 the tangents prove no reach: the circle turns parallel to the line before
    /// it is twice the tolerance off it. The line's own curve is told from its copy: by the chords
    /// the crossing is known short of `h`, so the two crossings are two points, as where the run
    /// is not known to lie along the line (tangency-labs/solidcraft#32231). The copy has the
    /// tangents alone and keeps the capture distance, along the line.
    #[test]
    fn a_run_outside_the_other_sheet_ends_where_its_edge_crosses_the_other_edge() {
        let k = Kernel::default();
        let (r, tol, limit) = (0.08_f64, 1e-5_f64, 5e-3_f64);
        // half the region's length and its direction, for the run on curve `run`
        let region = |d: f64, run: usize, along: Along| {
            let h = (2.0 * r * d - d * d).sqrt();
            let line = || {
                Curve::from(Line::from_points(
                    Point3::new(-0.17, r - d, 0.0),
                    Point3::new(0.17, r - d, 0.0),
                    3,
                ))
            };
            let circle = crate::curve::ellipse::Ellipse::new(
                &k,
                Point3::new(0.0, 0.0, 0.0),
                // (its seam off both crossings)
                Vec3::new(0.6, 0.8, 0.0),
                Vec3::new(-0.8, 0.6, 0.0),
                Extent1d::from_min_max(0.0, 360.0),
                r,
                r,
                &crate::curve::ellipse::EllipseOptions::default(),
            )
            .unwrap();
            let mut pool = Pool::new();
            // (edge 10 on the line, edge 11 on the circle, and the line's copy)
            pool.curves = vec![line(), Curve::from(circle), line()];
            let p = Point3::new(-h, r - d, 0.0);
            let on = |i: usize| {
                let ivl = pool.curves[i].natural_interval();
                let t = pool.curves[i]
                    .drop_point(&k, &ivl, p, None, 1e-9, None, SolverOperation::Minimize)
                    .unwrap()
                    .parameter;
                let mut pc = PointClassification::new(tol);
                pc.set_class_object(PointClassType::Edge, Some(edg(10 + i)));
                pc.set_t_param(t, false);
                pc
            };
            let (pc1, pc2) = (on(0), on(1));
            let crossing = Some((H(run, ClassObjectKind::Curve), pc1.t_param()));
            let along = [along, Along::No];
            let c = crossing_region(&k, &pool, crossing, None, along, &pc1, &pc2, p, tol, limit)
                .unwrap();
            let half = (c.b - c.a) * 0.5;
            (half.length(), half / half.length())
        };
        let (own, copy) = (0, 2);
        for run in [own, copy] {
            let (reach, _) = region(r, run, Along::Outside);
            assert!((tol..1.1 * tol).contains(&reach), "{run}: {reach}");
        }
        let d = 1.8e-5;
        let h = (2.0 * r * d - d * d).sqrt();
        let (reach, dir) = region(d, own, Along::Outside);
        assert!((tol..h - tol).contains(&reach), "{reach} against {h}");
        assert_eq!((reach, dir), region(d, own, Along::No));
        let (reach, dir) = region(d, copy, Along::Outside);
        assert!((reach - limit).abs() < 1e-12, "{reach}");
        assert!(dir.cross(Vec3::X).length() < 1e-12, "{dir:?}");
    }

    /// A line runs `depth` inside a cylinder along its side, and ends `end` past the place it
    /// leaves it. Two points 4e-5 apart there are one crossing at a radius of 10 and a depth of
    /// 7.5e-4, though it leaves at 0.7°: it is in the cylinder before them and out of it after
    /// them. They stay two where the line only touches (5e-6 deep, within the band of 2e-5) and
    /// where it ends before it is out of the band. So do the two crossings of one line, and at a
    /// sine of 2e-3 two points 5e-3 apart, the ends of a stretch the two share.
    #[test]
    fn a_shallow_crossing_is_one_place_and_a_touch_is_not() {
        let k = Kernel::default();
        let one_place = |radius: f64, depth: f64, end: f64, apart: Option<f64>| {
            let x = radius - depth;
            let leaves = (radius * radius - x * x).sqrt();
            let (from, to) = (-5.0, leaves + end);
            let line =
                Line::create_line_segment(3, Vec3::new(x, from, 5.0), Vec3::new(x, to, 5.0), None);
            let mut cylinder = Cone::new_cylinder_bounded(
                Vec3::ZERO,
                Vec3::new(0.0, -1.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                radius,
                0.0,
                180.0,
                10.0,
                false,
                false,
                false,
            );
            cylinder.make_nurb(&k).unwrap();
            let cylinder = Surface::from(cylinder);
            let mut pool = Pool::new();
            pool.curves = vec![Curve::from(line.unwrap())];
            let interval = pool.curves[0].natural_interval();
            let at = |y: f64| interval.evaluate((y - from) / (to - from));
            let piece = [at(leaves - apart.unwrap_or(2.0 * leaves)), at(leaves)];
            let guess = cylinder.natural_uv_domain_if_built().evaluate(0.5, 0.5);
            pool.surface = Some(cylinder);
            let face = H(0, ClassObjectKind::Face);
            edge_piece_in_face_band(&k, &pool, edg(0), piece, face, guess, 2e-5).unwrap()
        };
        let near = Some(4e-5);
        assert!(one_place(10.0, 7.5e-4, 1.0, near));
        assert!(!one_place(10.0, 5e-6, 1.0, near), "a touch");
        assert!(!one_place(10.0, 7.5e-4, 1e-3, near), "still in the band");
        assert!(!one_place(10.0, 7.5e-4, 1.0, None), "the two crossings");
        assert!(one_place(1000.0, 2e-3, 1.0, near));
        assert!(!one_place(1000.0, 2e-3, 1.0, Some(5e-3)), "a stretch");
    }

    /// A curve `z = x (x - 0.1) (x - 2) / 20` touches the plane `z = 0` between its first two
    /// crossings, at slopes of 0.01 and -0.0095, and passes through it at the third. The first
    /// two stay two points, though past them the curve is out of the band on opposite sides.
    #[test]
    fn a_touch_before_a_crossing_further_on_is_not_one_place() {
        use crate::math::Vec2;
        use crate::nurbs::b_spline_curve::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        use crate::surface::plane::Plane;
        let k = Kernel::default();
        let (from, to) = (-3.0, 4.0);
        // The control heights of a cubic are its polar form at the ends' mixes.
        let polar = |a: f64, b: f64, c: f64| {
            0.05 * (a * b * c - 2.1 * (a * b + b * c + c * a) / 3.0 + 0.2 * (a + b + c) / 3.0)
        };
        let points: Vec<Point3> = [
            (from, polar(from, from, from)),
            ((2.0 * from + to) / 3.0, polar(from, from, to)),
            ((from + 2.0 * to) / 3.0, polar(from, to, to)),
            (to, polar(to, to, to)),
        ]
        .map(|(x, z)| Point3::new(x, 0.0, z))
        .to_vec();
        let cubic = BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: &points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[4, 4],
            knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        });
        let mut pool = Pool::new();
        pool.curves = vec![Curve::from(cubic.unwrap())];
        let mut plane = Plane::new(
            Vec3::ZERO,
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        );
        plane.make_nurb().unwrap();
        pool.surface = Some(Surface::from(plane));
        let at = |x: f64| (x - from) / (to - from);
        let on = |x: f64| pool.curves[0].evaluate_point(&k, at(x)).unwrap();
        assert!([0.0, 0.1, 2.0].iter().all(|&x| on(x).z.abs() < 1e-12));
        let one_place = |x: [f64; 2]| {
            let face = H(0, ClassObjectKind::Face);
            let guess = Point2::new(0.0, 0.0);
            edge_piece_in_face_band(&k, &pool, edg(0), x.map(at), face, guess, 1e-2).unwrap()
        };
        assert!(!one_place([0.0, 0.1]), "a touch");
        assert!(one_place([1.99, 2.01]), "the crossing past it");
    }

    fn region_pc(o: H) -> PointClassification<H> {
        let mut pc = PointClassification::new(1e-5);
        pc.set_class_object(PointClassType::Region, Some(o));
        pc
    }

    /// A redundant split chain still joins all three points: the third is beyond xs
    /// from the first, but inside xs of the second and inside the twice-xs root cap.
    #[test]
    fn glue_chain_keeps_the_intermediate_hop_before_the_far_split() {
        let snaps = [0.0, 1.4e-5, 2.7e-5].map(|x| Some(((), Point3::new(x, 0.0, 0.0))));
        let (spans, depths) = glue_chain(&snaps, |(), ()| Ok(2e-5)).unwrap();
        assert_eq!(depths, vec![0, 1, 2]);
        assert_eq!(spans, vec![None, Some(1.4e-5), Some(2.7e-5)]);
    }

    /// A top depends on its floor, and another corner on that top. An unjoinable
    /// floor separates all three, even if the rows are visited in the opposite order.
    /// Mutually supported ends of a whole thin strip remain joinable; an alternative
    /// far-corner identification must not depend on which definition was listed first.
    #[test]
    fn glue_corner_dependencies_propagate_without_visitation_order() {
        let k = Kernel::default();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let a = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let c = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 4.0), 1e-5)
            .unwrap();
        let d = m
            .new_proto_vertex(Point3::new(0.0, 8.0, 0.0), 1e-5)
            .unwrap();
        for rows in [
            vec![(a, vec![c]), (c, vec![]), (d, vec![a])],
            vec![(d, vec![a]), (c, vec![]), (a, vec![c])],
        ] {
            let separate = separate_glue_corners(&rows);
            assert_eq!(separate.len(), 3);
            assert!([a, c, d].iter().all(|v| separate.contains(v)));
        }
        assert!(separate_glue_corners(&[(a, vec![c]), (c, vec![a])]).is_empty());
        for alternatives in [vec![c, d], vec![d, c]] {
            assert_eq!(
                separate_glue_corners(&[(a, alternatives), (c, vec![])]),
                vec![c]
            );
        }
    }

    #[test]
    fn glue_stops_once_the_second_vertex_is_glued_away() {
        // da8d05e (#371): two coincident vertices joined by two long common edges;
        // gluing for the first edge deletes the second vertex, which the second
        // edge's step glued again (upstream: a use-after-free)
        let mut k = Kernel::default();
        let mut pool = Pool::new();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let p = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(p, 1e-5).unwrap();
        m.add_proto_vertex(pv);
        let r = H(50, ClassObjectKind::Region);
        for (v1, v2) in [(vtx(0), vtx(2)), (vtx(1), vtx(3))] {
            let mut vd =
                VertexDefinition::new(&k, &pool, &region_pc(r), &region_pc(r), p, 1e-5, 1e-6, None)
                    .unwrap();
            vd.set_final_vertex(1, Some(v1));
            vd.set_final_vertex(2, Some(v2));
            let id = m.insert_vertex_definition(vd).unwrap();
            m.add_vertex_definition(pv, id).unwrap();
        }

        m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut NoMates)
            .unwrap();
        assert_eq!(pool.glued, vec![(vtx(0), vtx(1))]);
        // the second definition, whose B-rep 1 vertex is gone, is deleted
        assert_eq!(m.proto_vertex(pv).unwrap().vertex_definitions().len(), 1);
    }

    /// Three definitions of one proto vertex: the imprint made both vertices of A; B found B-rep
    /// 2's own vertex at the end of a seam, and C found B-rep 1's. A takes B's two vertices over
    /// first. Then C's vertex stays in B-rep 1, and in B-rep 2 the seam's vertex that A has from
    /// B, not the one the imprint made for C.
    #[test]
    fn glue_keeps_a_seam_vertex_taken_over_from_another_definition() {
        let mut k = Kernel::default();
        let cylinder = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            2.0,
        )
        .unwrap();
        let on_seam = cylinder
            .vertices()
            .ids()
            .find(|&v| crate::topology::vertex::ends_seam_edge(&cylinder, v).unwrap())
            .unwrap();
        let [a1, a2, b1, b2, c1, c2] = [10, 11, 12, 13, 14, 15].map(vtx);
        let mut pool = Pool::new();
        pool.seam = Some((cylinder, on_seam, vec![b2, c1]));
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let p = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(p, 1e-5).unwrap();
        m.add_proto_vertex(pv);
        let r = region_pc(H(50, ClassObjectKind::Region));
        for (v1, v2, found) in [(a1, a2, None), (b1, b2, Some(2)), (c1, c2, Some(1))] {
            let mut vd = VertexDefinition::new(&k, &pool, &r, &r, p, 1e-5, 1e-6, None).unwrap();
            vd.set_final_vertex(1, Some(v1));
            vd.set_final_vertex(2, Some(v2));
            if let Some(which) = found {
                let own = vd.final_vertex(which);
                vd.set_src_topo(which, PointClassType::Vertex, own).unwrap();
            }
            let id = m.insert_vertex_definition(vd).unwrap();
            m.add_vertex_definition(pv, id).unwrap();
        }

        m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut NoMates)
            .unwrap();
        // (the vertex that stays, the one glued away), B-rep 1 through before B-rep 2
        assert_eq!(pool.glued, [(b1, a1), (c1, b1), (b2, a2), (b2, c2)]);
        let left = m.proto_vertex(pv).unwrap().vertex_definitions().to_vec();
        assert_eq!(left.len(), 1);
        let def = m.vertex_def(left[0]).unwrap();
        assert_eq!(
            (def.final_vertex(1), def.final_vertex(2)),
            (Some(c1), Some(b2))
        );
    }

    /// Two definitions that both have B-rep 2's own vertex at the end of a seam: B found it, and
    /// A, 4e-7 beside it, was on the edge that ends there, so the imprint took it instead of
    /// splitting the edge. Of the two vertices the imprint made in B-rep 1, B's is at the seam's
    /// vertex (distance 0) and A's 4e-7 from it: B's stays, whichever definition is first.
    #[test]
    fn glue_keeps_the_nearer_vertex_to_a_seam_vertex_both_definitions_have() {
        for a_first in [true, false] {
            let mut k = Kernel::default();
            let cylinder = crate::primitive::api_primitives::create_cylinder(
                &mut k,
                Point3::new(0.0, 0.0, 0.0),
                1.0,
                2.0,
            )
            .unwrap();
            let on_seam = cylinder
                .vertices()
                .ids()
                .find(|&v| crate::topology::vertex::ends_seam_edge(&cylinder, v).unwrap())
                .unwrap();
            // the pool's vertex 1000 + i is at `points[i]`
            let [a1, b1, seam] = [1000, 1001, 1002].map(vtx);
            let on = Point3::new(0.0, 0.0, 0.0);
            let beside = Point3::new(4e-7, 0.0, 0.0);
            let mut pool = Pool::new();
            pool.points = vec![beside, on, on];
            pool.seam = Some((cylinder, on_seam, vec![seam]));
            let b = H(100, ClassObjectKind::Other);
            let e = Brep::new();
            let mut m =
                ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
            let pv = m.new_proto_vertex(on, 1e-5).unwrap();
            m.add_proto_vertex(pv);
            let r = region_pc(H(50, ClassObjectKind::Region));
            let mut defs = [
                (a1, beside, PointClassType::Edge, edg(7)),
                (b1, on, PointClassType::Vertex, seam),
            ];
            if !a_first {
                defs.reverse();
            }
            for (v1, p, class, object) in defs {
                let mut vd = VertexDefinition::new(&k, &pool, &r, &r, p, 1e-5, 1e-6, None).unwrap();
                vd.set_final_vertex(1, Some(v1));
                vd.set_final_vertex(2, Some(seam));
                vd.set_src_topo(2, class, Some(object)).unwrap();
                let id = m.insert_vertex_definition(vd).unwrap();
                m.add_vertex_definition(pv, id).unwrap();
            }

            m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut NoMates)
                .unwrap();
            // (the vertex that stays, the one glued away)
            assert_eq!(pool.glued, [(b1, a1)], "A first: {a_first}");
            let left = m.proto_vertex(pv).unwrap().vertex_definitions().to_vec();
            assert_eq!(left.len(), 1);
            let def = m.vertex_def(left[0]).unwrap();
            assert_eq!(
                (def.final_vertex(1), def.final_vertex(2)),
                (Some(b1), Some(seam))
            );
        }
    }

    #[test]
    fn glue_deletes_a_second_short_common_edge_after_the_squeeze() {
        // the delete branch runs as upstream after a squeeze;
        // boolean.api_brep crossing_creases_union_d1e-05
        let mut k = Kernel::default();
        let mut pool = Pool::with_length(1e-6);
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let p = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(p, 1e-5).unwrap();
        m.add_proto_vertex(pv);
        let r = H(50, ClassObjectKind::Region);
        for (v1, v2) in [(vtx(0), vtx(2)), (vtx(1), vtx(3))] {
            let mut vd =
                VertexDefinition::new(&k, &pool, &region_pc(r), &region_pc(r), p, 1e-5, 1e-6, None)
                    .unwrap();
            vd.set_final_vertex(1, Some(v1));
            vd.set_final_vertex(2, Some(v2));
            let id = m.insert_vertex_definition(vd).unwrap();
            m.add_vertex_definition(pv, id).unwrap();
        }

        m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut NoMates)
            .unwrap();
        assert_eq!(pool.squeezed, vec![edg(0)]);
        assert_eq!(pool.deleted, vec![edg(1)]);
        assert!(pool.glued.is_empty());
        assert_eq!(m.proto_vertex(pv).unwrap().vertex_definitions().len(), 1);
    }

    #[test]
    fn glue_closed_loop_edge_on_one_brep_keeps_second_vd_and_vertex_mate() {
        struct VertexMate(Option<(H, H)>);
        impl Mates<H> for VertexMate {
            fn other_mate(&self, brep_entity: H) -> Option<H> {
                let (a, b) = self.0?;
                if brep_entity == a {
                    Some(b)
                } else if brep_entity == b {
                    Some(a)
                } else {
                    None
                }
            }
            fn remove_relationship(&mut self, brep_entity: H, other_entity: H) -> Result<()> {
                if self.other_mate(brep_entity) == Some(other_entity) {
                    self.0 = None;
                    Ok(())
                } else {
                    Err(SolidError::topology(
                        "test::remove_relationship",
                        TopologyFailure::NotAMatedPair,
                    ))
                }
            }
        }

        let mut k = Kernel::default();
        let mut pool = Pool::with_length(1e-6);
        pool.closed_loop = Some((vtx(0), vec![edg(0)]));
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let p = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(p, 1e-5).unwrap();
        m.add_proto_vertex(pv);
        let r = H(50, ClassObjectKind::Region);
        for (v1, v2) in [(vtx(0), vtx(2)), (vtx(0), vtx(3))] {
            let mut vd =
                VertexDefinition::new(&k, &pool, &region_pc(r), &region_pc(r), p, 1e-5, 1e-6, None)
                    .unwrap();
            vd.set_final_vertex(1, Some(v1));
            vd.set_final_vertex(2, Some(v2));
            let id = m.insert_vertex_definition(vd).unwrap();
            m.add_vertex_definition(pv, id).unwrap();
        }
        let mut mates = VertexMate(Some((vtx(0), vtx(2))));
        m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut mates)
            .unwrap();
        assert_eq!(pool.deleted, vec![edg(0)]);
        assert!(pool.squeezed.is_empty());
        assert!(pool.glued.is_empty());
        assert_eq!(
            m.proto_vertex(pv).unwrap().vertex_definitions().len(),
            2,
            "vd2 must survive while B-rep 2 vertices remain distinct"
        );
        assert_eq!(
            mates.0,
            Some((vtx(0), vtx(2))),
            "mate of surviving vertex vtx(0) must remain intact"
        );
    }

    #[test]
    fn glue_post_sweep_preserves_preexisting_closed_edge_and_collapses_imprinted_self_loop() {
        let mut k = Kernel::default();
        let mut pool = Pool::with_length(1e-6);
        pool.closed_loop = Some((vtx(7), vec![edg(2), edg(3)]));
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let p = Point3::new(0.0, 0.0, 0.0);
        let pv = m.new_proto_vertex(p, 1e-5).unwrap();
        m.add_proto_vertex(pv);
        let r = H(50, ClassObjectKind::Region);
        for (v1, v2) in [(vtx(7), vtx(2)), (vtx(8), vtx(3))] {
            let mut vd =
                VertexDefinition::new(&k, &pool, &region_pc(r), &region_pc(r), p, 1e-5, 1e-6, None)
                    .unwrap();
            vd.set_final_vertex(1, Some(v1));
            vd.set_final_vertex(2, Some(v2));
            let id = m.insert_vertex_definition(vd).unwrap();
            m.add_vertex_definition(pv, id).unwrap();
        }
        // Only edg(3) was newly imprinted during this boolean; edg(2) is a pre-existing
        // small closed edge at vtx(7) and must survive vertex gluing.
        m.note_imprinted_edge(1, edg(3));

        m.glue_coincident_brep_vertices(&mut k, &mut pool, &mut NoMates)
            .unwrap();
        assert_eq!(pool.glued, vec![(vtx(7), vtx(8))]);
        assert_eq!(
            pool.deleted,
            vec![edg(3)],
            "pre-existing closed edge edg(2) must be preserved while newly imprinted self-loop edg(3) is collapsed"
        );
    }

    /// A vertex definition first placed by a grazing crossing is placed again by a later
    /// one whose misplacement bound along the edge (gap over sine) is smaller (here the
    /// same gap at a steeper angle), and not by one whose bound is larger (WR-410, #1059).
    /// Its points lie on a curve, not an edge, so no moved edge stretch needs a certificate.
    #[test]
    fn issue_1059_a_steeper_crossing_places_the_vertex_definition() {
        let k = Kernel::default();
        let pool = Pool::new();
        let curve = H(0, ClassObjectKind::Curve);
        let on_curve = |t: f64| {
            let mut pc = PointClassification::new(1e-6);
            pc.set_class_object(PointClassType::Curve, Some(curve));
            pc.set_t_param(t, false);
            pc
        };
        // two points 1e-8 apart, within the curve's zone tolerance
        let (pc1, pc2) = (on_curve(0.5), on_curve(0.5 + 1e-9));
        let mut vd = VertexDefinition::new(
            &k,
            &pool,
            &pc1,
            &pc2,
            Vec3::new(5.0, 0.0, 0.0),
            1e-6,
            0.0,
            None,
        )
        .unwrap();
        // the first crossing to arrive places it, here at a grazing angle
        assert!(!vd
            .place_by_crossing(&k, &pool, &pc1, &pc2, 0.02, None)
            .unwrap());
        // a steeper crossing fixes it more closely
        assert!(vd
            .place_by_crossing(&k, &pool, &pc1, &pc2, 0.9, None)
            .unwrap());
        // a more grazing one than that does not
        assert!(!vd
            .place_by_crossing(&k, &pool, &pc1, &pc2, 0.5, None)
            .unwrap());
    }

    /// A proto vertex relates two vertices within their intersection tolerance (two zones
    /// of 1e-5: 2e-5), and none farther apart: vertices 1.5e-5 apart make one, vertices
    /// 2.8e-5 apart (the corners of two pie slices whose arc centre misses the apex by
    /// 4.85e-5, each within 1.41e-5 of the cylinders' crossing) make none, where upstream
    /// made one of tolerance 2.8e-5 that merged the two corners.
    #[test]
    fn a_proto_vertex_never_relates_vertices_farther_apart_than_their_tolerance() {
        let k = Kernel::default();
        let pool = Pool::new();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let on = |v: usize| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(PointClassType::Vertex, Some(vtx(v)));
            pc
        };
        let (pv, created) = m
            .find_or_create_proto_vertex_pcs(&k, &pool, &mut on(4), &mut on(6))
            .unwrap();
        assert_eq!((pv, created), (None, false));
        assert!(m.proto_vertices().is_empty());
        let (pv, created) = m
            .find_or_create_proto_vertex_pcs(&k, &pool, &mut on(4), &mut on(5))
            .unwrap();
        assert!(pv.is_some() && created);
    }

    /// The vertices' distance is measured even when a classification starts without
    /// parameters, where `sm_FindPositionFromPCs` reports a deviation of 0: vertices
    /// 2.8e-5 apart (past the 2e-5 band) still make no proto vertex, either way round.
    #[test]
    fn vertices_without_parameters_are_measured_before_they_are_related() {
        let k = Kernel::default();
        let pool = Pool::new();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let on = |v: usize, set: bool| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(PointClassType::Vertex, Some(vtx(v)));
            if !set {
                pc.unset_parameters();
            }
            pc
        };
        let (mut unset, mut set) = (on(6, false), on(4, true));
        let found = find_position_from_pcs(&k, &pool, &mut unset, &mut set).unwrap();
        assert_eq!(found.deviation, 0.0);
        // with neither set there is no point to place the position at: the caller's input
        let e =
            find_position_from_pcs(&k, &pool, &mut on(6, false), &mut on(4, false)).unwrap_err();
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::ClassificationParametersUnset)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        for (a, c) in [(false, true), (true, false)] {
            let (pv, created) = m
                .find_or_create_proto_vertex_pcs(&k, &pool, &mut on(4, a), &mut on(6, c))
                .unwrap();
            assert_eq!((pv, created), (None, false), "{a} {c}");
        }
        assert!(m.proto_vertices().is_empty());
        let (pv, created) = m
            .find_or_create_proto_vertex_pcs(&k, &pool, &mut on(4, false), &mut on(5, true))
            .unwrap();
        assert!(pv.is_some() && created);
    }

    /// A proto edge is not split at a point its definition refuses to split at: one
    /// 5e-5 from its end, farther than the proto edge's tolerance (1e-5) but within ten
    /// times the definition's. The split once went ahead without the definition, leaving
    /// an upper child with no definitions, on which the boolean stopped ("a proto edge
    /// has no edge definitions"); a join onto a wall whose sketch had two corner arcs
    /// tangent up to round-off met it.
    #[test]
    fn a_split_its_definition_refuses_leaves_the_proto_edge_whole() {
        let k = Kernel::default();
        let mut pool = Pool::new();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let ivl = pool.curves[0].natural_interval();
        let start = m
            .new_proto_vertex(Point3::new(0.0, 0.0, 0.0), 1e-5)
            .unwrap();
        let end = m
            .new_proto_vertex(Point3::new(10.0, 0.0, 0.0), 1e-5)
            .unwrap();
        m.add_proto_vertex(start);
        m.add_proto_vertex(end);
        let pe = m.new_proto_edge(&k, Some(start), Some(end), ivl).unwrap();
        m.add_proto_edge(pe);
        for pv in [start, end] {
            m.proto_vertex_mut(pv).unwrap().add_proto_edge(pe);
        }
        let curve = H(0, ClassObjectKind::Curve);
        let ed = EdgeDefinition::new(Some(curve), ivl, edg(0), edg(1), 1e-5, None, None, None);
        let ed = m.insert_edge_definition(ed).unwrap();
        m.add_edge_definition(&k, &mut pool, pe, ed).unwrap();

        // 5e-5 short of the end of the 10-long line
        let dt = ivl.min() + (ivl.max() - ivl.min()) * (1.0 - 5e-6);
        let split = m.proto_edge_split(&k, &mut pool, pe, dt).unwrap();
        assert_eq!(split, (None, None));
        assert_eq!(m.proto_edges(), [pe]);
        assert_eq!(m.proto_edge(pe).unwrap().edge_definitions(), [ed]);
        assert_eq!(m.proto_edge(pe).unwrap().xsect_interval(), ivl);
    }

    /// Two coincident lines overlapping along 5e-5 (`x = 0..10` and `x = 9.99995..20`)
    /// overlap within one end of each, where their definitions refuse to split. There is
    /// no piece of either to combine: combining the whole edges would put the second's
    /// definition on the first's vertices. The pairwise split refuses before changing
    /// anything, and each proto edge keeps its definition on its own vertices.
    #[test]
    fn an_overlap_within_the_no_split_zone_of_an_end_is_refused_unchanged() {
        let k = Kernel::default();
        let mut pool = Pool::new();
        let b0 = 9.99995;
        pool.curves.push(Curve::from(
            Line::create_line_segment(3, Vec3::new(b0, 0.0, 0.0), Vec3::new(20.0, 0.0, 0.0), None)
                .unwrap(),
        ));
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let mut m = ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
        let mut edge = |m: &mut ProtoTopologyManager<H>, ci: usize, from: f64, to: f64| {
            let ivl = pool.curves[ci].natural_interval();
            let s = m
                .new_proto_vertex(Point3::new(from, 0.0, 0.0), 1e-5)
                .unwrap();
            let t = m.new_proto_vertex(Point3::new(to, 0.0, 0.0), 1e-5).unwrap();
            m.add_proto_vertex(s);
            m.add_proto_vertex(t);
            let pe = m.new_proto_edge(&k, Some(s), Some(t), ivl).unwrap();
            m.add_proto_edge(pe);
            for pv in [s, t] {
                m.proto_vertex_mut(pv).unwrap().add_proto_edge(pe);
            }
            let curve = H(ci, ClassObjectKind::Curve);
            let ed = EdgeDefinition::new(
                Some(curve),
                ivl,
                edg(2 * ci),
                edg(2 * ci + 1),
                1e-5,
                None,
                None,
                None,
            );
            let ed = m.insert_edge_definition(ed).unwrap();
            m.add_edge_definition(&k, &mut pool, pe, ed).unwrap();
            (pe, ed, ivl)
        };
        let (pe1, ed1, ivl1) = edge(&mut m, 0, 0.0, 10.0);
        let (pe2, ed2, ivl2) = edge(&mut m, 1, b0, 20.0);

        let e = m
            .split_intersecting_proto_edges(&k, &mut pool, pe1, pe2)
            .unwrap_err();
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::OverlapBelowSplitResolution)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(m.proto_edges(), [pe1, pe2]);
        for (pe, ed, ivl, from, to) in [(pe1, ed1, ivl1, 0.0, 10.0), (pe2, ed2, ivl2, b0, 20.0)] {
            let p = m.proto_edge(pe).unwrap();
            assert_eq!(p.edge_definitions(), [ed]);
            assert_eq!(p.xsect_interval(), ivl);
            let at = |v: Option<ProtoVertexId>| m.proto_vertex(v.unwrap()).unwrap().position();
            assert_eq!(at(p.start_proto_vertex()), Point3::new(from, 0.0, 0.0));
            assert_eq!(at(p.end_proto_vertex()), Point3::new(to, 0.0, 0.0));
        }
        // a proto edge that an earlier split left without definitions stops the pair's split
        m.proto_edge_mut(pe2).unwrap().clear_edge_definitions();
        let e = m
            .split_intersecting_proto_edges(&k, &mut pool, pe1, pe2)
            .unwrap_err();
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::IntersectingProtoEdgeEmpty)
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::Failed, "{e}");
    }

    /// A polyline that crosses a line at `x = 2`, then runs along it from `x = 5` to `x = 7`
    /// and leaves it. The crossing is the first solution: it splits the line, which keeps
    /// `0..2` and hands `2..10` to a new proto edge, and the polyline likewise. The overlap
    /// is the next solution, past both splits. It is split out of and combined with the
    /// pieces that hold it: one proto edge from `x = 5` to `x = 7` carrying both definitions.
    /// Taken against the shortened edges, the overlap lay past their ends and the pair was
    /// refused ("two proto edges overlap along less than their definitions can split"), and
    /// a point past a split was left unsplit.
    #[test]
    fn solutions_past_a_split_go_to_the_piece_that_holds_them() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let mut pool = Pool::new();
        let corners = [
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(7.0, 0.0, 0.0),
            Vec3::new(8.0, 1.0, 0.0),
        ];
        let mut legs: Vec<BSplineCurve> = corners
            .windows(2)
            .map(|w| BSplineCurve::create_line_segment(3, w[0], w[1]).unwrap())
            .collect();
        pool.curves.push(Curve::from(
            BSplineCurve::create_by_joining(&mut legs, None).unwrap(),
        ));
        let (b1, b2) = (
            H(100, ClassObjectKind::Other),
            H(101, ClassObjectKind::Other),
        );
        let (e1, e2) = (Brep::new(), Brep::new());
        let mut m =
            ProtoTopologyManager::new(&k, (b1, &e1), (b2, &e2), b1, 1e-5, 1e-3, -1.0).unwrap();
        let mut edge = |m: &mut ProtoTopologyManager<H>, ci: usize, from: Vec3, to: Vec3| {
            let ivl = pool.curves[ci].natural_interval();
            let s = m.new_proto_vertex(from, 1e-5).unwrap();
            let t = m.new_proto_vertex(to, 1e-5).unwrap();
            m.add_proto_vertex(s);
            m.add_proto_vertex(t);
            let pe = m.new_proto_edge(&k, Some(s), Some(t), ivl).unwrap();
            m.add_proto_edge(pe);
            for pv in [s, t] {
                m.proto_vertex_mut(pv).unwrap().add_proto_edge(pe);
            }
            let curve = H(ci, ClassObjectKind::Curve);
            let ed = EdgeDefinition::new(
                Some(curve),
                ivl,
                edg(2 * ci),
                edg(2 * ci + 1),
                1e-5,
                None,
                None,
                None,
            );
            let ed = m.insert_edge_definition(ed).unwrap();
            m.add_edge_definition(&k, &mut pool, pe, ed).unwrap();
            pe
        };
        let line = edge(
            &mut m,
            0,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
        );
        let poly = edge(&mut m, 1, corners[0], corners[4]);

        m.split_intersecting_proto_edges(&k, &mut pool, line, poly)
            .unwrap();

        let ends = |m: &ProtoTopologyManager<H>, pe: ProtoEdgeId| {
            let p = m.proto_edge(pe).unwrap();
            let at = |v: Option<ProtoVertexId>| m.proto_vertex(v.unwrap()).unwrap().position();
            (at(p.start_proto_vertex()), at(p.end_proto_vertex()))
        };
        let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-6;
        // the line is cut at the crossing and at both ends of the overlap
        let mut cuts: Vec<f64> = m
            .proto_edges()
            .iter()
            .flat_map(|&pe| {
                let (s, t) = ends(&m, pe);
                [s, t]
            })
            .filter(|p| p.y.abs() < 1e-9)
            .map(|p| p.x)
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(cuts.len(), 5, "{cuts:?}");
        for (x, want) in cuts.iter().zip([0.0, 2.0, 5.0, 7.0, 10.0]) {
            assert!((x - want).abs() < 1e-6, "{cuts:?}");
        }
        // one proto edge stands for the overlap, carrying both curves' definitions
        let overlap: Vec<ProtoEdgeId> = m
            .proto_edges()
            .iter()
            .copied()
            .filter(|&pe| {
                let (s, t) = ends(&m, pe);
                (near(s, corners[2]) && near(t, corners[3]))
                    || (near(s, corners[3]) && near(t, corners[2]))
            })
            .collect();
        assert_eq!(overlap.len(), 1, "{:?}", m.proto_edges());
        assert_eq!(
            m.proto_edge(overlap[0]).unwrap().edge_definitions().len(),
            2
        );
    }

    /// A polyline that crosses a line twice, at `x = 2` and at `x = 4` (a zigzag from
    /// (1, -1) up through (3, 1) and down to (5, -1)). The first crossing splits both edges,
    /// each keeping the piece before it and handing the rest to a new proto edge; the second
    /// lies past that split, on the new pieces. It is split there too: the line is cut at
    /// 0, 2, 4 and 10, each crossing is an end of two pieces of the line and two of the
    /// polyline, and there are six pieces. Taken against the shortened edges, the second crossing lay past their
    /// ends and was left unsplit, so neither edge had an end at `x = 4`.
    #[test]
    fn a_second_crossing_past_a_split_splits_both_edges() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let mut pool = Pool::new();
        let corners = [
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(3.0, 1.0, 0.0),
            Vec3::new(5.0, -1.0, 0.0),
        ];
        let mut legs: Vec<BSplineCurve> = corners
            .windows(2)
            .map(|w| BSplineCurve::create_line_segment(3, w[0], w[1]).unwrap())
            .collect();
        pool.curves.push(Curve::from(
            BSplineCurve::create_by_joining(&mut legs, None).unwrap(),
        ));
        let (b1, b2) = (
            H(100, ClassObjectKind::Other),
            H(101, ClassObjectKind::Other),
        );
        let (e1, e2) = (Brep::new(), Brep::new());
        let mut m =
            ProtoTopologyManager::new(&k, (b1, &e1), (b2, &e2), b1, 1e-5, 1e-3, -1.0).unwrap();
        let mut edge = |m: &mut ProtoTopologyManager<H>, ci: usize, from: Vec3, to: Vec3| {
            let ivl = pool.curves[ci].natural_interval();
            let s = m.new_proto_vertex(from, 1e-5).unwrap();
            let t = m.new_proto_vertex(to, 1e-5).unwrap();
            m.add_proto_vertex(s);
            m.add_proto_vertex(t);
            let pe = m.new_proto_edge(&k, Some(s), Some(t), ivl).unwrap();
            m.add_proto_edge(pe);
            for pv in [s, t] {
                m.proto_vertex_mut(pv).unwrap().add_proto_edge(pe);
            }
            let curve = H(ci, ClassObjectKind::Curve);
            let ed = EdgeDefinition::new(
                Some(curve),
                ivl,
                edg(2 * ci),
                edg(2 * ci + 1),
                1e-5,
                None,
                None,
                None,
            );
            let ed = m.insert_edge_definition(ed).unwrap();
            m.add_edge_definition(&k, &mut pool, pe, ed).unwrap();
            pe
        };
        let line = edge(
            &mut m,
            0,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
        );
        let poly = edge(&mut m, 1, corners[0], corners[2]);

        m.split_intersecting_proto_edges(&k, &mut pool, line, poly)
            .unwrap();

        let ends = |m: &ProtoTopologyManager<H>, pe: ProtoEdgeId| {
            let p = m.proto_edge(pe).unwrap();
            let at = |v: Option<ProtoVertexId>| m.proto_vertex(v.unwrap()).unwrap().position();
            (at(p.start_proto_vertex()), at(p.end_proto_vertex()))
        };
        // the pieces whose two ends lie on the x axis: the line's, and the polyline's middle
        let mut cuts: Vec<f64> = m
            .proto_edges()
            .iter()
            .map(|&pe| ends(&m, pe))
            .filter(|(s, t)| s.y.abs() < 1e-9 && t.y.abs() < 1e-9)
            .flat_map(|(s, t)| [s.x, t.x])
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(cuts.len(), 4, "{cuts:?}");
        for (x, want) in cuts.iter().zip([0.0, 2.0, 4.0, 10.0]) {
            assert!((x - want).abs() < 1e-6, "{cuts:?}");
        }
        // each crossing is an end of four pieces, two of the line and two of the polyline
        // (the polyline's middle piece runs from one crossing to the other)
        for x in [2.0, 4.0] {
            let at = Vec3::new(x, 0.0, 0.0);
            let ends_there: usize = m
                .proto_edges()
                .iter()
                .map(|&pe| {
                    let (s, t) = ends(&m, pe);
                    usize::from(s.distance(at) < 1e-6) + usize::from(t.distance(at) < 1e-6)
                })
                .sum();
            assert_eq!(ends_there, 4, "x = {x}: {:?}", m.proto_edges());
        }
        assert_eq!(m.proto_edges().len(), 6, "{:?}", m.proto_edges());
    }

    /// A curve is beside another only when all of it is: one whose gap is within the reach at
    /// both ends and in the middle, and 1.44 times it at a quarter, is not, and one of the same
    /// shape that stays within the reach is, whichever way it runs and over a part of the other.
    #[test]
    fn a_curve_that_leaves_the_reach_between_its_ends_and_middle_is_not_beside() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let k = Kernel::default();
        let reach = 4e-5;
        let quartic = |ys: [f64; 5], reversed: bool| {
            let mut points: Vec<CPoint> = (0..5)
                .map(|i| CPoint::new(1.0 + 2.0 * i as f64, ys[i] * reach, 0.0, 1.0))
                .collect();
            if reversed {
                points.reverse();
            }
            let knots = [[0.0; 5], [1.0; 5]].concat();
            let nurb = NurbCurve::new(points, 4, knots).unwrap();
            Curve::from(BSplineCurve::from_nurb(nurb, 3, false))
        };
        let pool = Pool::new();
        let line = &pool.curves[0];
        let over = line.natural_interval();
        let beside = |curve: &Curve| {
            let interval = curve.natural_interval();
            runs_beside(&k, (curve, &interval), (line, &over), reach, 1e-5).unwrap()
        };
        for reversed in [false, true] {
            // the gap over the reach is 0.5 + t (1 - t) (1 + 64 (t - 0.5)^2)
            let leaves = quartic([0.5, 4.75, -4.5, 4.75, 0.5], reversed);
            for (t, gap) in [(0.0, 0.5), (0.25, 1.4375), (0.5, 0.75), (1.0, 0.5)] {
                let y = leaves.evaluate_point(&k, t).unwrap().y / reach;
                assert!((y - gap).abs() < 1e-9, "t = {t}: {y}");
            }
            assert!(!beside(&leaves));
            // half as far away: at most 0.72 of the reach
            assert!(beside(&quartic(
                [0.25, 2.375, -2.25, 2.375, 0.25],
                reversed
            )));
        }
    }

    /// The bound is the reach itself, for two circles in one plane too, which
    /// `curve_runs_along` lets pass it by the coordinates' resolution: a boss's arc whose two ends
    /// lie within the reach of a round edge, and whose middle passes it by less than that, is not
    /// beside the edge; the arc drawn in by a millionth of a millimetre is.
    #[test]
    fn an_arc_past_the_reach_by_a_rounding_between_its_ends_is_not_beside() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        use crate::intersect::curve_class::p3::curve_runs_along;
        let k = Kernel::default();
        let all = Extent1d::from_raw(0.0, 360.0);
        let circle = |centre: Vec3, x: Vec3, y: Vec3, radius: f64| {
            let options = EllipseOptions::default();
            Curve::from(Ellipse::new_circle(&k, centre, x, y, all, radius, &options).unwrap())
        };
        let (c, s) = (0.8178681931579774, 0.5754056122601738);
        let boss = |cx: f64| {
            let (x, y) = (Vec3::new(c, s, 0.0), Vec3::new(-s, c, 0.0));
            circle(Vec3::new(cx, 0.0, 0.0), x, y, 0.07000000000000013)
        };
        let (x, y) = (Vec3::new(-1.0, 0.0, 0.0), Vec3::new(0.0, -1.0, 0.0));
        let edge = circle(Vec3::new(0.0, 0.0, 0.0), x, y, 2.4);
        let reach = 2.0e-5;
        let past = boss(2.33002);
        // the arc's middle is the boss's point farthest from the edge's centre
        let beyond = Vec3::new(3.0, 0.0, 0.0);
        let (middle, _) = closest_on(&k, &past, &all, beyond, reach).unwrap().unwrap();
        let arc = Extent1d::from_raw(middle - 0.0016, middle + 0.0016);
        let end = |t: f64| {
            let p = past.evaluate_point(&k, t).unwrap();
            let (at, gap) = closest_on(&k, &edge, &all, p, reach).unwrap().unwrap();
            assert!(gap <= reach, "{gap:e}");
            at
        };
        let (a, b) = (end(arc.min()), end(arc.max()));
        let stretch = Extent1d::from_min_max(min2(a, b), max2(a, b));
        assert!(curve_runs_along(&k, &past, &arc, &edge, &stretch, reach).unwrap());
        let beside =
            |curve: &Curve| runs_beside(&k, (curve, &arc), (&edge, &all), reach, reach).unwrap();
        assert!(!beside(&past));
        assert!(beside(&boss(2.33002 - 1.0e-6)));
    }

    /// Proto edges in a chain or a ring are the ones no other reaches; a chain that another
    /// proto edge meets anywhere stays whole, and one beside it, which it does not touch, is
    /// still told. The chains are long enough for work that grew with the square of the length
    /// to show.
    #[test]
    fn a_chain_that_another_proto_edge_reaches_stays_whole() {
        const LONG: usize = 2_000;
        let k = Kernel::default();
        let (b1, b2) = (
            H(100, ClassObjectKind::Other),
            H(101, ClassObjectKind::Other),
        );
        let (e1, e2) = (Brep::new(), Brep::new());
        let mut m =
            ProtoTopologyManager::new(&k, (b1, &e1), (b2, &e2), b1, 1e-5, 1e-3, -1.0).unwrap();
        let mut place = 0.0;
        let mut vertex = |m: &mut ProtoTopologyManager<H>| {
            place += 1.0;
            let pv = m
                .new_proto_vertex(Vec3::new(place, 0.0, 0.0), 1e-5)
                .unwrap();
            m.add_proto_vertex(pv);
            pv
        };
        let edge = |m: &mut ProtoTopologyManager<H>, s: ProtoVertexId, t: ProtoVertexId| {
            let ivl = Extent1d::from_min_max(0.0, 1.0);
            let pe = m.new_proto_edge(&k, Some(s), Some(t), ivl).unwrap();
            m.add_proto_edge(pe);
            for pv in [s, t] {
                m.proto_vertex_mut(pv).unwrap().add_proto_edge(pe);
            }
            pe
        };
        let mut chain = |m: &mut ProtoTopologyManager<H>| {
            let at: Vec<ProtoVertexId> = (0..=LONG).map(|_| vertex(m)).collect();
            let along: Vec<ProtoEdgeId> = at.windows(2).map(|w| edge(m, w[0], w[1])).collect();
            (at, along)
        };
        let (_, alone) = chain(&mut m);
        let (at, mut ring) = chain(&mut m);
        ring.push(edge(&mut m, at[LONG], at[0]));
        let (at, reached_at_the_end) = chain(&mut m);
        edge(&mut m, at[LONG], at[LONG - 1]);
        let (at, reached_inside) = chain(&mut m);
        let (far, _) = chain(&mut m);
        edge(&mut m, at[LONG / 2], far[0]);

        let candidates = [&alone, &reached_at_the_end, &ring, &reached_inside];
        let candidates: Vec<ProtoEdgeId> = candidates.into_iter().flatten().copied().collect();
        let told = m.reached_by_no_other(&k, candidates).unwrap();
        assert!(told == [alone, ring].concat(), "{} told", told.len());
    }

    /// An interval whose end proto vertices exist but whose `CreateProtoEdge` fails (its
    /// uv curve, over `5..6`, refuses the interval's trim) makes no edge. The helper drops
    /// the failure as upstream does, `(None, false)`; where the result needs the edge (an
    /// overlap group's replacement, a Boolean's interval) it is passed on, so the caller
    /// refuses rather than build a body without the interval (#18927).
    #[test]
    fn a_needed_edge_passes_on_the_failure_that_left_it_unmade() {
        use crate::error::nurbs::{BSplineFailure, NurbsFailure};
        use crate::nurbs::b_spline_curve::BSplineCurve;
        let k = Kernel::default();
        let mut pool = Pool::new();
        let mut uv = Curve::from(BSplineCurve::create_line_segment(3, Vec3::X, Vec3::Y).unwrap());
        assert!(uv
            .reparam_bspline_to(&Extent1d::from_min_max(5.0, 6.0))
            .unwrap());
        pool.curves.push(uv);
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let curve = H(0, ClassObjectKind::Curve);
        let ivl = pool.curves[0].natural_interval();
        let at = |class: PointClassType, o: H| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(class, Some(o));
            pc
        };
        let classification = |uv: Option<H>| {
            let mut cc = CurveClassification::with_curve_interval(&k, curve, ivl, 1e-5);
            cc.set_uv_curve1(uv);
            cc
        };
        let interval = |v: usize, ed: usize| CurveInterval {
            interval: ivl,
            start: at(PointClassType::Vertex, vtx(v)),
            mid: at(PointClassType::Edge, edg(ed)),
            end: at(PointClassType::Vertex, vtx(v)),
        };
        let cc1 = classification(Some(H(1, ClassObjectKind::Curve)));
        let cc2 = classification(None);
        for needed in [false, true] {
            let mut m =
                ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
            let (mut ci1, mut ci2) = (interval(4, 0), interval(5, 1));
            let r = if needed {
                m.find_or_create_needed_proto_edge(
                    &k, &mut pool, 1e-6, &cc1, &mut ci1, &cc2, &mut ci2,
                )
            } else {
                m.find_or_create_proto_edge(&k, &mut pool, 1e-6, &cc1, &mut ci1, &cc2, &mut ci2)
            };
            assert_eq!(m.proto_vertices().len(), 1, "{needed}");
            assert!(m.proto_edges().is_empty(), "{needed}");
            if needed {
                let e = r.unwrap_err();
                assert!(
                    matches!(
                        e.nurbs_failure(),
                        Some(NurbsFailure::BSpline(
                            BSplineFailure::ParameterOutside { .. }
                        ))
                    ),
                    "{e}"
                );
            } else {
                assert_eq!(r.unwrap(), (None, false));
            }
        }
    }

    /// An interval whose start proto vertex fails (neither classification of the start
    /// has parameters, so no position can be found) while its end makes one: the helper
    /// makes no edge, `(None, false)`; a needed edge passes the start's failure on. With
    /// its middle on a vertex the interval makes no edge for a geometric reason whatever
    /// its ends did, and gives `(None, false)` either way (#18927).
    #[test]
    fn a_needed_edge_passes_on_a_failed_end_unless_it_would_make_no_edge() {
        let k = Kernel::default();
        let mut pool = Pool::new();
        let b = H(100, ClassObjectKind::Other);
        let e = Brep::new();
        let curve = H(0, ClassObjectKind::Curve);
        let ivl = pool.curves[0].natural_interval();
        let at = |class: PointClassType, o: H, set: bool| {
            let mut pc = PointClassification::new(1e-5);
            pc.set_class_object(class, Some(o));
            if !set {
                pc.unset_parameters();
            }
            pc
        };
        let cc = CurveClassification::with_curve_interval(&k, curve, ivl, 1e-5);
        let interval = |v: usize, class: PointClassType, mid: H| CurveInterval {
            interval: ivl,
            start: at(PointClassType::Vertex, vtx(v), false),
            mid: at(class, mid, true),
            end: at(PointClassType::Vertex, vtx(v), true),
        };
        for (mid_on_vertex, needed) in [(false, false), (false, true), (true, false), (true, true)]
        {
            let mut m =
                ProtoTopologyManager::new(&k, (b, &e), (b, &e), b, 1e-5, 1e-3, -1.0).unwrap();
            let (class, mid): (_, fn(usize) -> H) = if mid_on_vertex {
                (PointClassType::Vertex, vtx)
            } else {
                (PointClassType::Edge, edg)
            };
            let (mut ci1, mut ci2) = (interval(4, class, mid(0)), interval(5, class, mid(1)));
            let r = if needed {
                m.find_or_create_needed_proto_edge(
                    &k, &mut pool, 1e-6, &cc, &mut ci1, &cc, &mut ci2,
                )
            } else {
                m.find_or_create_proto_edge(&k, &mut pool, 1e-6, &cc, &mut ci1, &cc, &mut ci2)
            };
            let case = format!("mid on vertex {mid_on_vertex}, needed {needed}");
            // the end's proto vertex is made, the start's is not
            assert_eq!(m.proto_vertices().len(), 1, "{case}");
            assert!(m.proto_edges().is_empty(), "{case}");
            if needed && !mid_on_vertex {
                let e = r.unwrap_err();
                assert_eq!(
                    e.topology_failure(),
                    Some(&TopologyFailure::ClassificationParametersUnset),
                    "{case}: {e}"
                );
            } else {
                assert_eq!(r.unwrap(), (None, false), "{case}");
            }
        }
    }

    /// The stretch between a meeting and a point is enclosed, not sampled: two ends within the
    /// tolerance of the circle with the middle of the chord between them farther out of it
    /// (the end a hair inside the circle, the chord's middle `1.1 tol` inside it) is refused,
    /// and a short chord of the circle, its sagitta far below the tolerance, is taken.
    #[test]
    fn a_stretch_leaving_the_tolerance_of_the_circle_between_its_ends_is_refused() {
        let k = Kernel::default();
        let circle = crate::curve::ellipse::Ellipse::new(
            &k,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Extent1d::from_min_max(0.0, 6.0),
            1.0,
            1.0,
            &crate::curve::ellipse::EllipseOptions::default(),
        )
        .expect("circle");
        let tol = 2e-5;
        let y = 1.0 - 1.1 * tol;
        let b = (1.0_f64 - y * y).sqrt();
        let (meeting, at) = (Point3::new(-b, y, 0.0), Point3::new(0.35 * b, y, 0.0));
        assert!(!stretch_within_circle(&circle, meeting, at, tol));
        // a chord of 1e-3 on the circle: its sagitta is 1.25e-7
        let (from, to) = (
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.999_999_5, 1e-3, 0.0),
        );
        assert!(stretch_within_circle(&circle, from, to, tol));
        // the same chord lifted out of the circle's plane by more than the tolerance
        let lifted = Point3::new(to.x, to.y, 2.0 * tol);
        assert!(!stretch_within_circle(&circle, from, lifted, tol));
        // not finite, or no stretch at all
        assert!(!stretch_within_circle(
            &circle,
            from,
            Point3::new(f64::NAN, 0.0, 0.0),
            tol
        ));
        assert!(!stretch_within_circle(&circle, from, from, tol));
    }
}
