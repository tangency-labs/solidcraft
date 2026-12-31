//! Manifold Boolean orchestration, face classification and region bookkeeping.
//!
//! Upstream: `source/SMLib/src/SmMerge.cpp` (2510–5099),
//! `source/SMLib/inc/SmMerge.h`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`manifold_boolean`] | `SmMerge::ManifoldBoolean` |
//! | [`ManifoldState`] | the intersection and extracted-component members of `SmMerge` |
//! | [`ManifoldIntersector`] | calls through `SmMerge::m_vTI` and shared merge stages |
//!
//! Deviations: operand-local arena ids replace pointers; nullable owned B-reps
//! express deletion. The kernel adapter reuses `MergeState<Relations>` and the
//! ported merge stages; it maintains no duplicate maps. Both operand kernels
//! are explicit; `None` for the second kernel means a shared context. Contexts are temporarily moved
//! together only for the existing paired mark-lock API. No input-driven recursion
//! is introduced; the two retry loops retain upstream's ten-attempt limits.
//! Not upstream (#16935): `MarkCommon` goes on to the next single vertex after a loop
//! closure that deleted no topology and left the vertex with two common edges, instead of
//! starting a new pass, so the ten passes are not a limit of ten gaps.
//! Not upstream (#17118): in a union, difference or intersection, a face found coincident at a
//! common edge with a face of the other body on a surface of another kind, when the
//! pair is not made (the partner already classified, or `FixFoundFaceCoincidence` pairing
//! nothing), is classified once every common edge has been visited, as a copy of that part of
//! its partner (`resolve_tangent_patches`), instead of being left to a ray. Not upstream
//! (#21931): with no copy kept, such a face stays beside a kept partner, and one of the other
//! body that stays is made in its partner's region on the side the operation keeps the other
//! body's faces (`kept_patch_region`).
//! Not upstream (#25632): a spline patch against a plane uses its restricted net
//! certificate in the same tangent-patch classification as a cone against a plane.
//! Not upstream (#23570): with the intersection loop left open, a face with a point on the other
//! side of the other operand's boundary, found where its radial sector decided at a common edge
//! gives it the other class than its flood set's, refuses the boolean at the end of the merge
//! (`sector_conflict`, `witness`, `docs/booleans.md` §8).
//! Not upstream (#21822): in a union, difference or intersection, an edge that lies beside a
//! common edge in its own operand (between the same two vertices, proved within the two edges'
//! tolerances, `edges_beside`) stops the flood as a common edge does, and a radial sector read at
//! a common edge whose mate has such an edge beside it classifies no face: it misses that edge's
//! faces; where none of the mate's faces is copied and the edge beside it has one that is, the
//! common edge is mated with that edge instead, proved within the sum of their tolerances
//! (`remate_edges_beside`), so the copied face joins the faces kept there (`docs/booleans.md`
//! §4.2).
//! Global cache queue limits are absent (the port has no global caches).
//! The temporary origin shift goes through `merge_p1`, before any topology
//! mutation. Its inverse token spans the entire operation,
//! including error/imprint exits, extraction and deletion of either operand.
//! The complete subsequent stages remain here.
//! Component face copies use `brep::p7::copy_faces` with the native merge defaults.
//! Not upstream: `SM_BO_SLICE` gets its own coincident-face rule in steps 7.3e and 7.B
//! for a primary face bounding material (keep the pair on the sheet's `SM_OT_SAME` side
//! only) instead of upstream's difference rule, which keeps a face lying in the sheet in
//! both parts (issue #528, WR-254). After step 8 a Union, Difference or Intersection
//! whose result is a manifold solid with a nested shell runs
//! `SetRegionIsVoidFlagsForNestedSolids`, so every region's outer shell is first (and
//! its void flags follow the nesting): upstream's union that seals a void left the
//! void's shell first and failed `SmBrep::AssertValid` test 12 (the fork's fix,
//! tangency-labs/smlib `abastran/void-shell-check`; WR-265,
//! `WR-265`), while regions that are untouched or come from an internal solid-solid
//! partition on either operand keep step 7's void flags (#33520). Own design
//! (WR-619): a union whose step 6 deletes a face between the infinite region and a solid
//! region, and after which that solid's side (the uses of its faces that stay) no longer lies
//! in a solid region (the solid merged into the outside), is refused with `SM_ERR` (the face
//! in the error) instead of returning that body. Where none of those uses is left, the union
//! is refused when it has no solid region at all.
//! Not upstream (#18235): a face that is a strip of a cylinder wall crossing a parallel wall of
//! the other operand by a hair past the contact tolerance, its distance from that wall proved
//! within the intersection tolerance (`crate::boolean::wall_strips`), takes the class of the
//! material just inside that wall (`strip_region`), at a common edge before the radial sector
//! and among the remaining faces before the edge points (docs/booleans.md §6). So does the band
//! between the two circles two coaxial surfaces of revolution cross in (#29896, #34750).
//! Own design, not upstream: in step 6 a region that a deleted face joins to another, neither
//! with merge data (no face of the other body was copied into them, as when a union fills a
//! void exactly), takes the class a deleted face has on both sides ([`deleted_face_sides`]);
//! upstream leaves it the flag it had, so the filled void stayed void.

use crate::math::det;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use super::p1::{self, MergeOptions};
use crate::boolean::band_pieces::{piece_region, Operand};
use crate::boolean::wall_strips::{
    is_cylinder_wall, outside_sliver, strip_witness, touching_strip,
};
use crate::error::boolean::{BooleanFailure, BooleanStage};
use crate::error::{ignored, Failure, Result, SolidError};
use crate::geom::a_object::BooleanOperation;
use crate::geom::attribute::{
    ids, Attribute, AttributeStore, Behavior, MergeRegionData, ObjectKey,
};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::context::{MarkLock, MarkType};
use crate::geom::extent3d::Extent3d;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::BrepQuery;
use crate::query::face::p1 as qf1;
use crate::topology::brep::p1 as bp;
use crate::topology::brep::p9::OrientSheetNote;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::edgeuse::p3::TemporaryMove;
use crate::topology::face::p2 as face;
use crate::topology::topology_traverser::{self as traverser, Entity, Marks};
use crate::topology::{
    edge, vertex, Brep, BrepEdit, EdgeId, FaceId, FaceuseId, RegionId, VertexId,
};
use crate::EntityRef;

mod arena_pair;
mod kernel_adapter;
mod notification_keys;
pub(crate) use kernel_adapter::MatedRegions;
pub use kernel_adapter::{adopt_namespace_owners, entity_of_notification_key, notification_key};
pub(crate) use kernel_adapter::{
    adopt_namespace_owners_preserving, snapshot_caller_namespace_keys,
};
pub use kernel_adapter::{KernelManifoldIntersector, ManifoldKernelAdapter};
pub use notification_keys::ManifoldNotificationKeys;

const OP: &str = "boolean::merge::p4::manifold_boolean";

/// State written by `ManifoldBoolean`, retained across calls as upstream members.
#[derive(Debug)]
pub struct ManifoldState {
    /// Primary edges directly involved in the intersection, before later copying.
    pub intersection_edges: Vec<EdgeId>,
    /// Primary vertices directly involved in the intersection.
    pub intersection_vertices: Vec<VertexId>,
    /// Primary common vertices, paired in order with `other_vertices`.
    pub vertices: Vec<VertexId>,
    /// Other common vertices.
    pub other_vertices: Vec<VertexId>,
    /// Primary common edges, paired in order with `other_edges`.
    pub edges: Vec<EdgeId>,
    /// Other common edges.
    pub other_edges: Vec<EdgeId>,
    /// Whether every common vertex has a common-edge count other than one.
    pub intersection_loop_closed: bool,
    /// One copied B-rep per connected primary face set for `ExtractSeparate`.
    pub primary_components: Vec<Brep>,
    /// One copied B-rep per connected other face set for `ExtractSeparate`.
    pub other_components: Vec<Brep>,
    /// Traversal marks of the primary operand.
    pub primary_marks: Marks,
    /// Traversal marks of the other operand.
    pub other_marks: Marks,
    /// The caller can refute an empty result using the original operands.
    pub(crate) diagnose_empty: bool,
    /// Evidence saved before deleting the faces of a possibly empty result.
    pub(crate) empty_crossing: Option<BooleanFailure>,
    /// With the intersection loop open, the last sector read off a common edge that the face
    /// set's clear edges overruled ([`clear_edges_disagree`]).
    overruled: Option<SectorConflict>,
    /// What the clear edges said against the sectors read off the common edge being classified.
    against: Against,
}

impl Default for ManifoldState {
    fn default() -> Self {
        Self {
            intersection_edges: Vec::new(),
            intersection_vertices: Vec::new(),
            vertices: Vec::new(),
            other_vertices: Vec::new(),
            edges: Vec::new(),
            other_edges: Vec::new(),
            intersection_loop_closed: true,
            primary_components: Vec::new(),
            other_components: Vec::new(),
            primary_marks: Marks::default(),
            other_marks: Marks::default(),
            diagnose_empty: false,
            empty_crossing: None,
            overruled: None,
            against: Against::default(),
        }
    }
}

/// Not upstream (solidcraft#39583): at one common edge, the classes read by stepping off it that
/// the face sets' clear edges refute ([`clear_edges_disagree`]). Two walls that part by a hair
/// from that edge on are misread together, one operand's as much as the other's, so a proof
/// ([`Refuted::proof`]) for one operand's set holds for a refuted set of the other's.
#[derive(Debug, Default)]
struct Against {
    /// The operands a set of which was proved misread: whether it is the other operand.
    proved: Vec<bool>,
    /// The sets refuted without a proof so far, as they were classified: whether they are the
    /// other operand's, whether they were kept, and their faces.
    unproved: Vec<(bool, bool, Vec<FaceId>)>,
}

impl Against {
    /// Turns over the sets of the operand `in_other` names that were refuted without a proof,
    /// now that the other operand's set has one.
    fn settle(&mut self, in_other: bool, faces: &mut Faces) {
        for (of_other, kept, set) in core::mem::take(&mut self.unproved) {
            if of_other != in_other {
                self.unproved.push((of_other, kept, set));
                continue;
            }
            let (keep, delete) = if in_other {
                (&mut faces.other_keep, &mut faces.other_delete)
            } else {
                (&mut faces.keep, &mut faces.delete)
            };
            let (from, to) = if kept { (keep, delete) } else { (delete, keep) };
            let moved: HashSet<FaceId> = set.iter().copied().collect();
            from.retain(|f| !moved.contains(f));
            to.extend(set);
        }
    }
}

/// The two kernels of a Boolean, or one shared kernel when `other` is `None`.
pub struct BooleanKernels<'a> {
    /// Primary operand context, tolerances and caches.
    pub primary: &'a mut Kernel,
    /// Independently owned other context; `None` means the primary context.
    pub other: Option<&'a mut Kernel>,
}

impl BooleanKernels<'_> {
    fn other(&self) -> &Kernel {
        self.other.as_deref().unwrap_or(self.primary)
    }

    pub(crate) fn mark_action<T>(
        &mut self,
        action: impl FnOnce(&mut [crate::geom::context::Context]) -> Result<T>,
    ) -> Result<T> {
        if let Some(other) = self.other.as_deref_mut() {
            let mut contexts = [
                std::mem::take(&mut self.primary.context),
                std::mem::take(&mut other.context),
            ];
            let result = action(&mut contexts);
            let [first, second] = contexts;
            self.primary.context = first;
            other.context = second;
            result
        } else {
            action(std::slice::from_mut(&mut self.primary.context))
        }
    }

    fn doing_boolean(&mut self, value: bool) {
        self.primary.context.set_doing_boolean(value);
        if let Some(other) = self.other.as_deref_mut() {
            other.context.set_doing_boolean(value);
        }
    }
}

/// Outputs of `SmMerge::MakeFaceuse`; new faces remain ordered.
#[derive(Debug, Default)]
pub struct MadeFaceuse {
    /// Existing primary region receiving the new face.
    pub old_region: Option<RegionId>,
    /// New region, if inserting the face split a region.
    pub new_region: Option<RegionId>,
    /// Newly made primary faces.
    pub faces: Vec<FaceId>,
}

/// Outputs of `SmTopologyIntersector::FixGaps`.
#[derive(Debug, Default)]
pub struct FixedGaps {
    /// Whether the marking loop must restart.
    pub modified_topology: bool,
    /// Deleted primary vertices to remove from saved intersection lists.
    pub deleted_vertices: Vec<VertexId>,
    /// Deleted primary edges to remove from saved intersection lists.
    pub deleted_edges: Vec<EdgeId>,
}

/// Interface for calls into the canonical intersector and other merge units.
/// [`KernelManifoldIntersector`] implements the ported stages using one
/// `p1::MergeState<Relations>`, shared notification records and caller attributes.
/// Defaults replace only calls into genuinely unported dependencies.
pub trait ManifoldIntersector {
    /// `SmBrep::Transform` for the temporary scope's surviving operands. The
    /// adapter supplies notification records and selects the operand's live
    /// kernel from `other`; attributes are the same store used during the body.
    fn transform_brep(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        brep: &mut Brep,
        other: bool,
        attributes: &mut AttributeStore,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
        scale_tolerance: bool,
    ) -> Result<()>;

    /// Not upstream (#22596): [`Self::transform_brep`] for the temporary scope's two moves of
    /// one operand, the move to the origin and the move back, with what the first keeps for the
    /// second in `kept` ([`crate::topology::brep::p5::transform_temporarily`]: the move back
    /// sets what the boolean did not change back as it was, bit for bit, and proves the trims
    /// only where the boolean changed an edge). By default, [`Self::transform_brep`].
    fn shift_brep(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        brep: &mut Brep,
        other: bool,
        attributes: &mut AttributeStore,
        rotate_n_move: &Axis2Placement,
        kept: &mut TemporaryMove,
    ) -> Result<()> {
        let _ = kept;
        self.transform_brep(kernels, brep, other, attributes, rotate_n_move, None, true)
    }

    /// `CopyFaces` for extracted components, with native `use_merge=TRUE`.
    fn copy_component_faces(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        source: &mut Brep,
        other: bool,
        faces: &[FaceId],
        destination: &mut Brep,
        attributes: &mut AttributeStore,
    ) -> Result<()>;

    /// `GetMappedBrepObjects(SmEdge_TYPE)` before later topology copies.
    fn mapped_edges(&self) -> Result<Vec<EdgeId>>;
    /// `GetMappedBrepObjects(SmVertex_TYPE)` before later topology copies.
    fn mapped_vertices(&self) -> Result<Vec<VertexId>>;
    /// `GetCommonEdges`, in primary B-rep list order, paired with other mates.
    fn common_edges(&self, primary: &Brep, other: &Brep) -> Result<(Vec<EdgeId>, Vec<EdgeId>)>;
    /// Not upstream: the 3D tolerance the face pairs were intersected at
    /// (`m_dThisApproxTol3d`), which the joined screw wall backstop
    /// (`boolean::screw_edge_run`) asks the closed-form section at.
    fn approx_tol_3d(&self) -> f64;
    /// `GetCommonVertices`, in primary B-rep list order.
    fn common_vertices(
        &self,
        primary: &Brep,
        other: &Brep,
    ) -> Result<(Vec<VertexId>, Vec<VertexId>)>;
    /// `GetOtherMate` for a primary edge.
    fn edge_mate(&self, edge: EdgeId) -> Option<EdgeId>;
    /// `GetOtherMate` for a primary face.
    fn face_mate(&self, face: FaceId) -> Option<FaceId>;
    /// Primary-operand mate of an other-operand edge, if related.
    fn other_edge_mate(&self, _edge: EdgeId) -> Option<EdgeId> {
        None
    }
    /// Primary-operand mate of an other-operand face, if related.
    fn other_face_mate(&self, _face: FaceId) -> Option<FaceId> {
        None
    }
    /// `Relate` for coincident faces (the `topology_intersector_p1` port).
    fn relate_faces(
        &mut self,
        primary: &mut Brep,
        face: FaceId,
        other: &mut Brep,
        other_face: FaceId,
    ) -> Result<()>;
    /// `FixFoundFaceCoincidence`: adapter target is `merge_p1` with the live edge maps;
    /// a mismatch runs `MergeCoincidentSurfaces` on the operands with these kernels and
    /// the attributes its edits notify.
    fn fix_face_coincidence(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        face: FaceId,
        other_face: FaceId,
    ) -> Result<(Vec<FaceId>, Vec<FaceId>, bool)>;
    /// `ProcessWiresAndShellVertices`: adapter target is `merge_p5` using the same mates.
    /// Build `VertexCopy` with these caller attributes and the adapter's records;
    /// no separate attribute store may be retained by the adapter.
    fn process_wires(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        state: &mut ManifoldState,
        attributes: &mut AttributeStore,
        operation: BooleanOperation,
        primary_mark: MarkType,
        other_mark: MarkType,
        keep: &mut Vec<EdgeId>,
    ) -> Result<()>;
    /// `sm_FindBrepRegionOfOtherFace`: adapter target is `merge_p1` with live edge maps.
    fn find_region_of_other_face(
        &mut self,
        k: &Kernel,
        primary: &mut Brep,
        other: &mut Brep,
        faceuse: FaceuseId,
    ) -> Result<Option<RegionId>>;
    /// [`Self::find_region_of_other_face`] constrained to the operation's kept void/solid side
    /// of `primary` when that side is unique.
    fn find_region_of_other_face_with_void(
        &mut self,
        k: &Kernel,
        primary: &mut Brep,
        other: &mut Brep,
        faceuse: FaceuseId,
        required_void: Option<bool>,
    ) -> Result<Option<RegionId>> {
        let _ = required_void;
        self.find_region_of_other_face(k, primary, other, faceuse)
    }
    /// Not upstream (#42255): whether [`Self::find_region_of_other_face_with_void`] gave a face
    /// another region than [`Self::find_region_of_other_face`] gives it.
    fn placed_by_rule(&self) -> bool {
        false
    }
    /// Record whether the intersection loop closed across common vertices so wrong-void
    /// region recovery does not override an open-loop face before its refusal runs (#23570).
    fn set_intersection_loop_closed(&mut self, _closed: bool) {}
    /// `PropagateOtherSrcRegionAttribs`: adapter target is `merge_p1` with source lookups
    /// and the contexts' notification handlers. Its ordinary status is ignored.
    fn propagate_regions(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &Brep,
        other: &Brep,
        attributes: &mut AttributeStore,
        operation: BooleanOperation,
    ) -> Result<()>;
    /// `BooleanPostProcess(FALSE)`: adapter target is `merge_p1` with intersection lists
    /// and live mates rather than all topology objects.
    fn post_process(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        attributes: &mut AttributeStore,
        state: &ManifoldState,
        check_all_edges: bool,
    ) -> Result<()>;
    /// A globally distinct attribute/notification identity for an arena entity.
    /// `other` distinguishes equal ids in independently owned arenas.
    fn object_key(&self, other: bool, entity: MergeEntity) -> ObjectKey;
    /// Whether a partial-merge subset exists and excludes this other face's
    /// surface. Uses surface identity, not face identity.
    fn excluded_surface(&self, other: &Brep, face: FaceId) -> Result<bool>;

    /// `IntersectInsertRelate()`; all subsequent orchestration remains after it.
    fn intersect_insert_relate(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
    ) -> Result<()>;
    /// Not upstream (#35699): the first edge definition failure the last
    /// [`ManifoldIntersector::intersect_insert_relate`] left out and went on past, taken out
    /// (`TopologyIntersector::take_dropped_definition`).
    fn take_dropped_definition(&mut self) -> Option<SolidError>;
    /// `RemoveRelationship(pFace,pOtherFace)`.
    fn remove_relationship(&mut self, face: FaceId, other_face: FaceId) -> Result<()>;
    /// Not upstream (#21822): relates the pair `to` (an edge of the B-rep, an edge of the
    /// other) in place of the pair `from` (`RemoveRelationship`, then `Relate`, as the stitch
    /// re-mates a glued edge), so a copied face is joined to the edge a kept face has
    /// (`remate_edges_beside`).
    fn remate_edge(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        from: (EdgeId, EdgeId),
        to: (EdgeId, EdgeId),
    ) -> Result<()>;
    /// Reset `m_bTopologyDeleted` before attempting to close a single vertex.
    fn clear_topology_deleted(&mut self);
    /// Current `m_bTopologyDeleted`, including changes during a failed close.
    fn topology_deleted(&self) -> bool;
    /// `CloseIntersectionLoop(pVertex,bMadeNewTopology,sDelVerts,sDelEdges)`. The
    /// callgraph omits this live callee; it is co-ported into
    /// `boolean.topology_intersector_p2`
    /// (`TopologyIntersector::close_intersection_loop`). `made_new_topology` is
    /// written only on success. `deleted` receives the primary vertices and edges its
    /// intersections deleted, also when it fails. Topology it inserts notifies through
    /// `attributes`. The retry/cleanup tail stays at the call site.
    fn close_intersection_loop(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        vertex: VertexId,
        made_new_topology: &mut bool,
        deleted: &mut (Vec<VertexId>, Vec<EdgeId>),
    ) -> Result<()>;
    /// `FixGaps(sSingleVertices,bModifiedTopology,sDelVerts,sDelEdges)`.
    fn fix_gaps(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        single_vertices: &[VertexId],
    ) -> Result<FixedGaps>;
    /// `MakeFaceuse(pFU1,pOldRegion,pNewRegion,pOrigRegion,&NewFs)`
    /// (`boolean::merge::p2::make_faceuse` with the same mates).
    /// Its copy notifications use this same caller store, including when a face
    /// already has a mate. Build `TopologyCopy` with these attributes.
    fn make_faceuse(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        faceuse: FaceuseId,
        original_region: Option<RegionId>,
    ) -> Result<MadeFaceuse>;
    /// [`Self::make_faceuse`] reusing precomputed read-only surface copies and UV trim checks.
    #[allow(clippy::too_many_arguments)]
    fn make_faceuse_precomputed(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        faceuse: FaceuseId,
        original_region: Option<RegionId>,
        _precomputed: Option<&mut crate::boolean::merge::p2::MakeFaceusePrecomputed>,
    ) -> Result<MadeFaceuse> {
        self.make_faceuse(
            kernels,
            primary,
            other,
            attributes,
            faceuse,
            original_region,
        )
    }
    /// `DeleteFaces(sDelFaces,&sKeepAsWires)`; the wire list is non-null even empty.
    fn delete_faces(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        attributes: &mut AttributeStore,
        faces: &[FaceId],
        keep_wires: Option<&[EdgeId]>,
    ) -> Result<()>;
    /// Not upstream (#35697): the planar face pairs whose crossing the intersection declared
    /// to lie inside one coincident pair of their pieces, each as the z axes of the two
    /// planes' frames (`TopologyIntersector::coincident_strip_normals`).
    fn coincident_strip_normals(&self) -> &[[Vec3; 2]];
}

/// Typed entities used for attribute identities; ids stay operand-local.
#[derive(Debug, Clone, Copy)]
pub enum MergeEntity {
    /// A region.
    Region(RegionId),
    /// A face.
    Face(FaceId),
    /// An edge.
    Edge(EdgeId),
    /// A vertex.
    Vertex(VertexId),
}

/// `value`, or a defect naming the link `why` the kernel failed to keep (each call names
/// its own link; no shared phrase).
#[track_caller]
fn linked<T>(value: Option<T>, stage: BooleanStage, why: &'static str) -> Result<T> {
    value.ok_or_else(|| SolidError::boolean_null_defect(OP, stage, why))
}

/// The operand in `slot`, which the caller passes (an empty slot is the caller's).
fn operand(slot: &mut Option<Brep>) -> Result<&mut Brep> {
    slot.as_mut()
        .ok_or_else(|| SolidError::boolean(OP, BooleanFailure::MergeWithoutOperands))
}

fn pairs<A>(a: &[A], b: &[A]) -> Result<()> {
    if a.len() != b.len() {
        return Err(SolidError::invalid_input(
            OP,
            "unpaired common/coincident objects",
        ));
    }
    Ok(())
}

#[derive(Default)]
struct Faces {
    keep: Vec<FaceId>,
    other_keep: Vec<FaceId>,
    delete: Vec<FaceId>,
    other_delete: Vec<FaceId>,
    primary_sets: Vec<Vec<FaceId>>,
    other_sets: Vec<Vec<FaceId>>,
    /// Not upstream (#17118): the tangent patches found at common edges, resolved by
    /// [`resolve_tangent_patches`] once every common edge has been visited.
    tangent_patches: Vec<TangentPatch>,
    /// Not upstream (#21931): each face of the other body that [`resolve_tangent_patches`]
    /// kept, with its partner face in the primary, for [`kept_patch_region`].
    kept_patches: Vec<(FaceId, FaceId)>,
}

/// Not upstream (#17118): a face found coincident at a common edge with a face of the other
/// body on a surface of another analytic kind, which the coincidence repair did not pair with
/// it (or whose partner was classified first). The source face is `of` when `reverse`, `pf`
/// otherwise; `keep` is what [`coincident_keep`] gives the pair.
#[derive(Clone, Copy)]
struct TangentPatch {
    reverse: bool,
    pf: FaceId,
    of: FaceId,
    keep: Option<bool>,
}

// `slice_same` (`Slice` with a primary face bounding material only; WR-254): that
// material lies on the side the sheet's `SM_OT_SAME` faceuse bounds. Upstream gives
// `SM_BO_SLICE` the difference rule, which never deletes a pair against a sheet (void on
// both sides), so a face lying in the slicing sheet is kept in both parts (issue #528,
// WR-254). The fix keeps such a pair on the sheet's same side only, the rule step 7.4d
// uses for radial sectors; other primary faces keep the difference rule.
fn coincident_keep(
    operation: BooleanOperation,
    same_side: bool,
    non_solid: bool,
    slice_same: Option<bool>,
) -> Option<bool> {
    match operation {
        BooleanOperation::Union | BooleanOperation::Intersection => Some(same_side || non_solid),
        BooleanOperation::Difference => Some(!same_side || non_solid),
        BooleanOperation::Slice => Some(slice_same.unwrap_or(!same_side || non_solid)),
        BooleanOperation::ExclusiveOr => Some(false),
        BooleanOperation::Merge | BooleanOperation::PartialMerge => Some(true),
        _ => None,
    }
}

fn region_keep(
    operation: BooleanOperation,
    other: bool,
    is_void: bool,
    slice_same: Option<bool>,
) -> Option<bool> {
    match operation {
        BooleanOperation::Union => Some(is_void),
        BooleanOperation::Difference => Some(if other { !is_void } else { is_void }),
        BooleanOperation::Slice => Some(if other {
            !is_void
        } else {
            slice_same.unwrap_or(is_void)
        }),
        BooleanOperation::Intersection => Some(!is_void),
        BooleanOperation::ExclusiveOr
        | BooleanOperation::Merge
        | BooleanOperation::PartialMerge => Some(true),
        _ => None,
    }
}

/// The `is_void` parity of the primary region in which unmated faces of `faces.other_keep`
/// lie for `operation` (`Union` keeps other faces in void regions; `Difference`,
/// `Intersection` and `Slice` keep them in solid regions; operations keeping both sides
/// return `None`).
fn other_keep_void(operation: BooleanOperation) -> Option<bool> {
    match (
        region_keep(operation, true, true, None),
        region_keep(operation, true, false, None),
    ) {
        (Some(true), Some(false)) => Some(true),
        (Some(false), Some(true)) => Some(false),
        _ => None,
    }
}

/// Not upstream (#17118, #21931): classifies each tangent patch still unclassified once every
/// common edge has been visited. A face on a surface of another kind than the face it coincides
/// with lies on it only over a tangent patch within the tolerance, so within the tolerance it is
/// a copy of that part of its partner. The operation keeps one copy of coincident faces or none
/// ([`coincident_keep`]). With one, the copy is the partner's when the partner is kept, so the
/// patch goes, and the patch's when the partner is deleted. With none (a difference of faces
/// facing the same way, a union or intersection of faces facing opposite ways), a deleted
/// partner takes the patch with it. A kept partner still covers the patch, since the imprint
/// drew no edge round the patch in it, so the space between the two, thinner than the
/// tolerance, lies against a face of the result, and the patch is kept to close it: a wedge
/// less a part whose round grazes the wedge's plane keeps that plane (it lies outside the
/// part), and the round's sliver on it closes the leftover beside it. Which side of the partner
/// the patch lies on is below the tolerance, so it is not read. A patch whose partner is
/// classified by a later patch is visited again, so the order of the list does not matter; a
/// patch whose partner is still unclassified when a pass classifies nothing more is left to the
/// ray, as before.
/// Side membership sets mirroring [`Faces`]'s keep/delete lists during
/// [`resolve_tangent_patches`] so partner classification lookups stay O(log F) while keeping
/// the underlying `Vec`s in bit-for-bit identical order.
struct FaceClassSets {
    keep: BTreeSet<FaceId>,
    delete: BTreeSet<FaceId>,
    other_keep: BTreeSet<FaceId>,
    other_delete: BTreeSet<FaceId>,
}

/// Outcome of inspecting one [`TangentPatch`]: either settled (optionally naming the newly
/// classified `(is_other, face)` so patches waiting on it can wake), or still pending on the
/// given `(reverse, partner_face)` key.
enum PatchStep {
    Settled(Option<(bool, FaceId)>),
    Waiting((bool, FaceId)),
}

fn resolve_tangent_patches(
    kernels: &BooleanKernels<'_>,
    state: &mut ManifoldState,
    faces: &mut Faces,
    marks: (MarkType, MarkType),
) {
    let patches = std::mem::take(&mut faces.tangent_patches);
    if patches.is_empty() {
        return;
    }
    let mut sets = FaceClassSets {
        keep: faces.keep.iter().copied().collect(),
        delete: faces.delete.iter().copied().collect(),
        other_keep: faces.other_keep.iter().copied().collect(),
        other_delete: faces.other_delete.iter().copied().collect(),
    };
    let mut waiting: BTreeMap<(bool, FaceId), Vec<usize>> = BTreeMap::new();
    let mut ready_next_pass: BTreeSet<usize> = BTreeSet::new();

    for (idx, &patch) in patches.iter().enumerate() {
        match resolve_tangent_patch(kernels, state, faces, &mut sets, marks, patch) {
            PatchStep::Settled(Some((classified_other, classified_face))) => {
                // Patches waiting on `classified_face` have `reverse == !classified_other`;
                // every index already recorded in `waiting` precedes `idx`, so it belongs to
                // the next pass (matching a pass-by-pass `retain` sweep).
                if let Some(woken) = waiting.remove(&(!classified_other, classified_face)) {
                    ready_next_pass.extend(woken);
                }
            }
            PatchStep::Settled(None) => {}
            PatchStep::Waiting(key) => {
                waiting.entry(key).or_default().push(idx);
            }
        }
    }

    while !ready_next_pass.is_empty() {
        let mut current_pass = std::mem::take(&mut ready_next_pass);
        while let Some(idx) = current_pass.pop_first() {
            let Some(&patch) = patches.get(idx) else {
                continue;
            };
            if let PatchStep::Settled(Some((classified_other, classified_face))) =
                resolve_tangent_patch(kernels, state, faces, &mut sets, marks, patch)
            {
                if let Some(woken) = waiting.remove(&(!classified_other, classified_face)) {
                    for w in woken {
                        if w > idx {
                            current_pass.insert(w);
                        } else {
                            ready_next_pass.insert(w);
                        }
                    }
                }
            }
        }
    }
}

/// One patch of [`resolve_tangent_patches`]: classifies its source face if its partner is
/// already classified, or returns the partner key it is waiting on.
fn resolve_tangent_patch(
    kernels: &BooleanKernels<'_>,
    state: &mut ManifoldState,
    faces: &mut Faces,
    sets: &mut FaceClassSets,
    marks: (MarkType, MarkType),
    patch: TangentPatch,
) -> PatchStep {
    let TangentPatch {
        reverse,
        pf,
        of,
        keep,
    } = patch;
    let Some(keep_copy) = keep else {
        return PatchStep::Settled(None);
    };
    let (source_marked, partner_kept, partner_deleted) = if reverse {
        (
            state
                .other_marks
                .is_marked(kernels.other(), Entity::Face(of), marks.1),
            sets.keep.contains(&pf),
            sets.delete.contains(&pf),
        )
    } else {
        (
            state
                .primary_marks
                .is_marked(kernels.primary, Entity::Face(pf), marks.0),
            sets.other_keep.contains(&of),
            sets.other_delete.contains(&of),
        )
    };
    if source_marked {
        return PatchStep::Settled(None);
    }
    if !partner_kept && !partner_deleted {
        let partner = if reverse { pf } else { of };
        return PatchStep::Waiting((reverse, partner));
    }
    let keep_source = keep_copy != partner_kept;
    if reverse {
        state
            .other_marks
            .mark(kernels.other(), Entity::Face(of), marks.1);
        if keep_source {
            faces.kept_patches.push((of, pf));
            faces.other_keep.push(of);
            sets.other_keep.insert(of);
        } else {
            faces.other_delete.push(of);
            sets.other_delete.insert(of);
        }
        PatchStep::Settled(Some((true, of)))
    } else {
        state
            .primary_marks
            .mark(kernels.primary, Entity::Face(pf), marks.0);
        if keep_source {
            faces.keep.push(pf);
            sets.keep.insert(pf);
        } else {
            faces.delete.push(pf);
            sets.delete.insert(pf);
        }
        PatchStep::Settled(Some((false, pf)))
    }
}

/// Not upstream (#21931): the region a face `f` of the other body is made in when
/// [`resolve_tangent_patches`] kept it. The patch lies on its partner within the tolerance, so
/// a radial sector at its edges or a point on them can fall on either side of the partner, and
/// made in the region on the wrong side it splits no region with the faces it bounds the result
/// with. Its side is the one where the operation keeps the other body's faces
/// ([`region_keep`]): of the two regions the partner lies between, the one on that side. `None`
/// for a face that is no kept patch, or a partner with that side on both or neither of its
/// faces (no face between a solid and its outside), which is placed as any other face.
fn kept_patch_region(
    primary: &Brep,
    operation: BooleanOperation,
    faces: &Faces,
    f: FaceId,
) -> Result<Option<RegionId>> {
    let Some(&(_, partner)) = faces.kept_patches.iter().find(|&&(of, _)| of == f) else {
        return Ok(None);
    };
    let Some(fu) = face::faceuses(primary, partner)?.0 else {
        return Ok(None);
    };
    let (r1, r2) = region_pair(primary, fu)?;
    let kept = |r: RegionId| -> Result<bool> {
        Ok(region_keep(operation, true, void(primary, r)? != 0, None) == Some(true))
    };
    Ok(match (kept(r1)?, kept(r2)?) {
        (true, false) => Some(r1),
        (false, true) => Some(r2),
        _ => None,
    })
}

/// Not upstream (#17118, #25632): a bound on how far any point of `f` lies from
/// the plane of `partner_face`, for a cylinder, cone, spline patch or revolution. A spline uses
/// its certified net restricted to its trimmed UV domain; `None` when no bound
/// is known. The cone bound below is proved from its boundary.
///
/// Every point of the cone is `O + h A + R(h) (cos t E1 + sin t E2)` with `R(h) = r + h tan(a)`,
/// and the plane's signed distance `n . (X - P)` there is `C + D h + R(h) S(t)` with `S` a
/// sinusoid. With `R` positive, that is linear in `h` for each `t`, so over a box
/// `[t0, t1] x [h0, h1]` it is extreme at `h0` or `h1` and at `S`'s extremes over `[t0, t1]`,
/// which are at the ends or at `S`'s crest or trough. The box comes from the face's boundary:
/// its vertices, each line edge's ends and every control point of each B-spline edge's Bezier
/// segments (a B-spline with positive weights lies in the convex hull of those). `h` is linear,
/// so the hull's `h` range holds the boundary's. The angles are measured from the points' mean
/// direction about the axis and must all lie within a quarter turn of it, so the hull lies in a
/// half-space bounded by a plane through the axis and its angles lie between the points'. A face
/// with one loop that does not wind round the axis is the region inside that loop, so it lies in
/// the box of its boundary. The box is widened by the face's edge tolerances, since the edges
/// lie only within those of the cone.
fn face_gap_to_plane(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    partner: &Brep,
    partner_face: FaceId,
) -> Result<Option<f64>> {
    use crate::curve::curve::CurveKind;
    use crate::surface::implicit::{AnalyticSupport, Implicit};
    let implicit = |b: &Brep, f: FaceId| -> Result<Option<Implicit>> {
        Ok(b.face(f)?
            .surface
            .as_ref()
            .and_then(AnalyticSupport::of)
            .map(|support| support.implicit()))
    };
    let Some(Implicit::Plane {
        origin: plane_origin,
        normal,
    }) = implicit(partner, partner_face)?
    else {
        return Ok(None);
    };
    if b.face(f)?.surface.as_ref().is_some_and(|surface| {
        matches!(
            surface.kind(),
            crate::surface::surface::SurfaceKind::BSpline(_)
                | crate::surface::surface::SurfaceKind::SurfOfRevolution(_)
        ) && !surface.net_is_fitted()
    }) {
        // A query that cannot be answered gives no bound, not a refusal.
        let Some(Some(domain)) =
            ignored(crate::topology::face::p1::certified_uv_trim_domain(k, b, f))?
        else {
            return Ok(None);
        };
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        let gap = spline_patch_gap_to_plane(k, surface, &domain, plane_origin, normal);
        return Ok(ignored(gap)?.flatten());
    }
    let Some(Implicit::Cone {
        origin,
        axis,
        radius,
        tan_angle,
    }) = implicit(b, f)?
    else {
        return Ok(None);
    };
    if face::loops(b, f, false, None)?.len() != 1 {
        return Ok(None);
    }
    // the boundary's hull points, and the widest edge tolerance
    let mut points = Vec::new();
    let mut widen = 0.0_f64;
    for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
        points.push(vertex::point(b, v)?);
    }
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let edge = b.edge(e)?;
        widen = widen.max(edge.tolerance);
        let Some(curve) = edge.curve.as_ref() else {
            return Ok(None);
        };
        match curve.kind() {
            CurveKind::Line(_) => {
                for t in [0.0, 1.0] {
                    points.push(curve.evaluate_point(k, edge.interval.evaluate(t))?);
                }
            }
            CurveKind::BSpline(spline) => {
                let Some(nurb) = spline.nurb.as_ref() else {
                    return Ok(None);
                };
                for segment in nurb.decompose_bez()? {
                    for c in segment.cpts() {
                        let w = if c.w == crate::nurbs::math::NOW {
                            1.0
                        } else {
                            c.w
                        };
                        if w.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                            return Ok(None);
                        }
                        points.push(Vec3::new(c.x / w, c.y / w, c.z / w));
                    }
                }
            }
            _ => return Ok(None),
        }
    }
    Ok(cone_box_gap(
        (origin, axis, radius, tan_angle),
        (plane_origin, normal),
        &points,
        widen,
    ))
}

/// A spline or revolution face's distance to a plane over its whole UV rectangle.
/// A revolution's rational net is exact, so its restricted positive-weight hull
/// encloses the swept profile, including angular extrema between trim edges. The
/// certified box encloses the restricted net with positive weights and rounding;
/// interval subtraction and projection include rounding in the plane distance too.
/// An oblique plane may give a coarse bound, but never an underestimate.
fn spline_patch_gap_to_plane(
    k: &Kernel,
    surface: &crate::surface::surface::Surface,
    domain: &crate::geom::extent2d::Extent2d,
    origin: Point3,
    normal: Vec3,
) -> Result<Option<f64>> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::surface::surface::SurfaceKind;
    if !matches!(
        surface.kind(),
        SurfaceKind::BSpline(_) | SurfaceKind::SurfOfRevolution(_)
    ) || surface.net_is_fitted()
    {
        return Ok(None);
    }
    let Some(bounds) = surface.certified_bounding_box(k, domain)? else {
        return Ok(None);
    };
    let (lo, hi) = (bounds.min(), bounds.max());
    let distance = (Ivl::new(lo.x, hi.x) - Ivl::from(origin.x)) * Ivl::from(normal.x)
        + (Ivl::new(lo.y, hi.y) - Ivl::from(origin.y)) * Ivl::from(normal.y)
        + (Ivl::new(lo.z, hi.z) - Ivl::from(origin.z)) * Ivl::from(normal.z);
    let gap = distance.lo.abs().max(distance.hi.abs());
    Ok(gap.is_finite().then_some(gap))
}

/// The bound of [`face_gap_to_plane`] for a face whose boundary lies in the convex hull of
/// `points`, within `widen` of the cone `(O, A, r, tan(a))`, against the plane `(P, n)`.
///
/// Rounding, with `g(m)` the bound `m u / (1 - m u)` on `m` roundings (`u` the unit roundoff)
/// and `s` the size of every coordinate, `|O| + |P| + max |X|`:
///
/// - Each point's height `(X - O) . A` and radial vector take at most 8 roundings of terms
///   below `s`, so they are within `g(8) s`. The frame `E1` (the normalised mean) and
///   `E2 = A x E1` are within `g(8)` of an orthonormal frame, which turns each point's angle
///   by at most `g(16) s / rho` with its components' error, `rho` the least radial distance,
///   plus two units in the last place of `atan2`. The box is widened by those margins, so it
///   holds the exact heights and angles.
/// - The distance `C + D h + R(h) S(t)` is computed from `C` (5 roundings), `D` (3), `R(h)` (3),
///   and `S(t)`, whose coefficients carry the frame's `g(16)` and whose sine and cosine are
///   within one unit in the last place each; with the sum's own 3 roundings, each value is
///   within `g(32)` of the sizes of its terms, at most `|O| + |P| + max |h| + max R(h)`.
///   That is added to the bound.
/// - A crest or trough is counted whenever it falls within `1e-9` of the box. Counting one
///   that falls just outside only raises the bound, since `|S|` never exceeds its amplitude.
fn cone_box_gap(
    (origin, axis, radius, tan_angle): (Vec3, Vec3, f64, f64),
    (plane_origin, normal): (Vec3, Vec3),
    points: &[Vec3],
    widen: f64,
) -> Option<f64> {
    use crate::nurbs::math::gamma;
    use std::cmp::Ordering;
    use std::f64::consts::PI;
    // each point's height and radial vector about the axis
    let about = |x: Vec3| {
        let v = x - origin;
        let h = v.dot(axis);
        (h, v - axis * h)
    };
    let mean = points
        .iter()
        .fold(Vec3::new(0.0, 0.0, 0.0), |m, &x| m + about(x).1);
    if points.is_empty() || mean.length() == 0.0 {
        return None;
    }
    let s = origin.length()
        + plane_origin.length()
        + points.iter().map(|x| x.length()).fold(0.0_f64, f64::max);
    let e1 = mean * (1.0 / mean.length());
    let e2 = axis.cross(e1);
    let (mut h0, mut h1, mut t0, mut t1) = (f64::MAX, f64::MIN, 0.0_f64, 0.0_f64);
    let mut rho = f64::MAX;
    for &x in points {
        let (h, v) = about(x);
        let t = det::atan2(v.dot(e2), v.dot(e1));
        if t.abs().partial_cmp(&(0.5 * PI)) != Some(Ordering::Less) {
            return None;
        }
        (h0, h1, t0, t1) = (h0.min(h), h1.max(h), t0.min(t), t1.max(t));
        rho = rho.min(v.length());
    }
    let r_at = |h: f64| radius + tan_angle * h;
    let r_min = r_at(h0).min(r_at(h1));
    if r_min.partial_cmp(&widen) != Some(Ordering::Greater)
        || rho.partial_cmp(&(gamma(16) * s)) != Some(Ordering::Greater)
    {
        return None;
    }
    // a point within `widen` of the cone where its radius is `R` turns by at most this
    let spread = det::asin((widen / (r_min - widen)).min(1.0));
    let margin_h = widen + gamma(8) * s;
    let margin_t = spread + gamma(16) * s / rho + 4.0 * f64::EPSILON;
    let (h0, h1, t0, t1) = (h0 - margin_h, h1 + margin_h, t0 - margin_t, t1 + margin_t);
    let (r0, r1) = (r_at(h0), r_at(h1));
    if !(r0 > 0.0 && r1 > 0.0 && t1 - t0 < PI) {
        return None;
    }
    // the signed distance C + D h + R(h) (alpha cos t + beta sin t)
    let c = normal.dot(origin - plane_origin);
    let d = normal.dot(axis);
    let (alpha, beta) = (normal.dot(e1), normal.dot(e2));
    let sine = |t: f64| alpha * det::cos(t) + beta * det::sin(t);
    let crest = det::atan2(beta, alpha);
    let (mut s_min, mut s_max) = (sine(t0).min(sine(t1)), sine(t0).max(sine(t1)));
    let amplitude = det::hypot(alpha, beta);
    for (peak, value) in [(crest, amplitude), (crest + PI, -amplitude)] {
        // the peak's turn nearest the box
        let at = peak + 2.0 * PI * ((0.5 * (t0 + t1) - peak) / (2.0 * PI)).round();
        if t0 - 1e-9 <= at && at <= t1 + 1e-9 {
            s_min = s_min.min(value);
            s_max = s_max.max(value);
        }
    }
    let mut gap = 0.0_f64;
    for (h, r) in [(h0, r0), (h1, r1)] {
        gap = gap
            .max((c + d * h + r * s_max).abs())
            .max((c + d * h + r * s_min).abs());
    }
    let size = origin.length() + plane_origin.length() + h0.abs().max(h1.abs()) + r0.max(r1);
    Some(gap + gamma(32) * size)
}

/// Not upstream (#17118): whether every one of `points` (the source face's vertices and three
/// points along each of its edges) classifies to the partner face `f` of `b`, its inside, an
/// edge or a vertex, within `tol`, so that the source face lies within the partner face's
/// trimmed extent, not only on its surface. The classification builds the face's UV trim
/// curves, so it runs on a scratch copy of `b`. A point the classification cannot place
/// counts as outside.
pub(crate) fn points_in_face(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    points: &[Vec3],
    tol: f64,
) -> Result<bool> {
    use crate::intersect::point_class::PointClassification;
    use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
    let mut scratch = b.clone_sharing_surface_caches();
    for &point in points {
        let mut pc = PointClassification::new(tol);
        match point_3d_classify(
            k,
            &mut scratch,
            f,
            point,
            tol,
            false,
            &mut pc,
            Point3dClassifyOptions::default(),
        ) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
        if !matches!(
            pc.point_class(),
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        ) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The points of face `f` that [`points_in_face`] classifies: its vertices and the points a
/// quarter, half and three quarters along each edge.
fn face_boundary_points(k: &Kernel, b: &Brep, f: FaceId) -> Result<Vec<Vec3>> {
    let mut points = Vec::new();
    for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
        points.push(vertex::point(b, v)?);
    }
    for e in crate::topology::face::p4::edges(b, f, None, false, None)? {
        let edge = b.edge(e)?;
        if let Some(curve) = edge.curve.as_ref() {
            for t in [0.25, 0.5, 0.75] {
                points.push(curve.evaluate_point(k, edge.interval.evaluate(t))?);
            }
        }
    }
    Ok(points)
}

/// Not upstream (#33496): whether every boundary point of slit face `sf` in `sb` lies on at
/// least one face of `pb` that is coincident with `sf` and shares the outward orientation of
/// `ppf` (not back-to-back with it). When a back-to-back slit sibling's edges already split the
/// partner face `ppf` into multiple coplanar pieces, `fix_face_coincidence` leaves `sf` unpaired;
/// if `sf` is still completely covered by those same-oriented partner pieces, the coincident
/// classification at `(pf, of)` applies to `sf` directly instead of falling through to a boundary
/// ray cast.
fn covered_by_coincident_partner_faces(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    pf: FaceId,
    other: &Brep,
    of: FaceId,
    reverse: bool,
) -> Result<bool> {
    use crate::boolean::merge::coincident_edges::{
        faces_back_to_back_coincident, same_analytic_faces_coincide,
    };
    use crate::intersect::point_class::PointClassification;
    use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};

    let (sk, sb, sf, pk, pb, ppf) = if reverse {
        (kernels.other(), other, of, &*kernels.primary, primary, pf)
    } else {
        (&*kernels.primary, primary, pf, kernels.other(), other, of)
    };
    let mut cands = Vec::new();
    for &cand in pb.face_list() {
        if same_analytic_faces_coincide(sk, sb, sf, pb, cand)?
            && !faces_back_to_back_coincident(pk, pb, ppf, cand)?
        {
            cands.push(cand);
        }
    }
    if cands.is_empty() {
        return Ok(false);
    }
    let points = face_boundary_points(sk, sb, sf)?;
    if points.is_empty() {
        return Ok(false);
    }
    let sf_tol = face::tolerance(sb, sf)?;
    let mut scratch = pb.clone_sharing_surface_caches();
    for &point in &points {
        let mut covered = false;
        for &cand in &cands {
            let tol = sf_tol.max(face::tolerance(pb, cand)?);
            let mut pc = PointClassification::new(tol);
            match point_3d_classify(
                pk,
                &mut scratch,
                cand,
                point,
                tol,
                false,
                &mut pc,
                Point3dClassifyOptions::default(),
            ) {
                Ok(()) => {}
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => continue,
            }
            if matches!(
                pc.point_class(),
                PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
            ) {
                covered = true;
                break;
            }
        }
        if !covered {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#17118, #25632): whether the source face of a tangent patch (`of` when `reverse`, `pf`
/// otherwise) is a copy of part of its partner face: it lies within the tolerance of the
/// partner's surface everywhere, proved for a cylinder, cone, B-spline patch or revolution against
/// a plane ([`face_gap_to_plane`]), and its boundary lies within the partner face's trimmed
/// extent ([`points_in_face`]). Any other face is left to the ray.
fn within_partner(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    pf: FaceId,
    other: &Brep,
    of: FaceId,
    reverse: bool,
) -> Result<bool> {
    let (sk, sb, sf, pk, pb, ppf) = if reverse {
        (kernels.other(), other, of, &*kernels.primary, primary, pf)
    } else {
        (&*kernels.primary, primary, pf, kernels.other(), other, of)
    };
    let tol = face::tolerance(sb, sf)?.max(face::tolerance(pb, ppf)?);
    if !face_gap_to_plane(sk, sb, sf, pb, ppf)?.is_some_and(|g| g <= tol) {
        return Ok(false);
    }
    let Some(points) = ignored(face_boundary_points(sk, sb, sf))? else {
        return Ok(false);
    };
    Ok(ignored(points_in_face(pk, pb, ppf, &points, tol))? == Some(true))
}

fn region_pair(b: &Brep, fu: FaceuseId) -> Result<(RegionId, RegionId)> {
    Ok((
        linked(
            eu::faceuse_region(b, fu)?,
            BooleanStage::Classify,
            "a face use of a face lies in no region, though the kernel keeps every face \
             use's shell in a region",
        )?,
        linked(
            eu::faceuse_region(
                b,
                linked(
                    eu::faceuse_mate(b, fu)?,
                    BooleanStage::Classify,
                    "a face use has no mate, though the kernel makes every face with a pair \
                     of face uses",
                )?,
            )?,
            BooleanStage::Classify,
            "a face use's mate lies in no region, though the kernel keeps every face use's \
             shell in a region",
        )?,
    ))
}

/// Not upstream (WR-619): a face to be deleted with the infinite region on one side and a
/// solid region on the other, and the face uses, on faces that stay, that bound that solid.
struct SolidLeak {
    face: FaceId,
    region: RegionId,
    bounding: Vec<FaceuseId>,
}

/// Not upstream (WR-619): one [`SolidLeak`] per solid region that a face of `delete` lies
/// between it and the infinite region (the first such face names it). Deleting such a face
/// joins the solid to the outside unless the other body's solid lies just across it.
fn solid_leaks(b: &Brep, delete: &[FaceId]) -> Result<Vec<SolidLeak>> {
    let Some(infinite) = b.infinite_region() else {
        return Ok(Vec::new());
    };
    let mut leaks: Vec<SolidLeak> = Vec::new();
    for &f in delete {
        let Some(fu) = face::faceuses(b, f)?.0 else {
            continue;
        };
        let (r1, r2) = region_pair(b, fu)?;
        let inside = match (r1 == infinite, r2 == infinite) {
            (true, false) => r2,
            (false, true) => r1,
            _ => continue,
        };
        if void(b, inside)? == 0 && !leaks.iter().any(|l| l.region == inside) {
            leaks.push(SolidLeak {
                face: f,
                region: inside,
                bounding: Vec::new(),
            });
        }
    }
    if leaks.is_empty() {
        return Ok(leaks);
    }
    let deleted: BTreeSet<FaceId> = delete.iter().copied().collect();
    for f in bp::faces(b, None)? {
        if deleted.contains(&f) {
            continue;
        }
        let (fu1, fu2) = face::faceuses(b, f)?;
        for fu in [fu1, fu2].into_iter().flatten() {
            let Some(r) = eu::faceuse_region(b, fu)? else {
                continue;
            };
            for leak in leaks.iter_mut().filter(|l| l.region == r) {
                leak.bounding.push(fu);
            }
        }
    }
    Ok(leaks)
}

/// Not upstream (WR-619): whether the solid a [`SolidLeak`]'s face bounded still lies in a
/// solid region. Each face use that bounded it and is left must lie in a region that is
/// neither the infinite one nor a void: the solid's material is in one of the operands, so
/// a use whose side ends outside or in a void shows a wrong union. When no such use is left
/// the solid cannot be located; the test is then the whole-body one, `b` has a solid region
/// ([`has_solid_region`]), so that case refuses exactly what it refused before the per-leak
/// check.
fn leak_stays_solid(b: &Brep, leak: &SolidLeak) -> Result<bool> {
    let infinite = b.infinite_region();
    let mut located = false;
    for &fu in &leak.bounding {
        if b.faceuses().get(fu).is_none() {
            continue;
        }
        let Some(r) = eu::faceuse_region(b, fu)? else {
            continue;
        };
        if Some(r) == infinite || void(b, r)? != 0 {
            return Ok(false);
        }
        located = true;
    }
    if located {
        return Ok(true);
    }
    has_solid_region(b)
}

/// Not upstream (WR-619): whether `b` has a solid region other than the infinite one.
fn has_solid_region(b: &Brep) -> Result<bool> {
    let infinite = b.infinite_region();
    for r in bp::regions(b, None)? {
        if Some(r) != infinite && void(b, r)? == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn void(b: &Brep, r: RegionId) -> Result<i32> {
    Ok(b.region(r)?.is_void())
}

/// Not upstream (#23570): the region's side where it is decided, `None` for an `UNSURE` (or
/// any other undecided) flag, which gives no class and so no evidence for [`sector_conflict`].
/// The classification itself reads the flag as upstream does (`void(..) != 0`); evidence for a
/// refusal must be decided, so the two differ on purpose.
fn decided_void(b: &Brep, r: RegionId) -> Result<Option<bool>> {
    Ok(match void(b, r)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    })
}

fn common_count(
    intersector: &impl ManifoldIntersector,
    b: &Brep,
    v: VertexId,
) -> Result<(usize, bool)> {
    let mut count = 0;
    let mut lamina = false;
    for e in vertex::edges(b, v, None)? {
        lamina |= edge::is_lamina(b, e)?;
        if intersector.edge_mate(e).is_some() {
            count += 1;
        }
        if edge::is_closed(b, e)? {
            count += 1;
        }
    }
    Ok((count, lamina))
}

fn refresh_common(
    intersector: &impl ManifoldIntersector,
    primary: &Brep,
    other: &Brep,
    state: &mut ManifoldState,
) -> Result<()> {
    (state.edges, state.other_edges) = intersector.common_edges(primary, other)?;
    (state.vertices, state.other_vertices) = intersector.common_vertices(primary, other)?;
    pairs(&state.edges, &state.other_edges)?;
    pairs(&state.vertices, &state.other_vertices)
}

fn retain_not_deleted<T: Eq + std::hash::Hash>(items: &mut Vec<T>, deleted: &[T]) {
    if deleted.is_empty() {
        return;
    }
    if deleted.len() > 8 {
        let removed: HashSet<&T> = deleted.iter().collect();
        items.retain(|x| !removed.contains(x));
    } else {
        items.retain(|x| !deleted.contains(x));
    }
}

fn mark_common(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    state: &mut ManifoldState,
    intersector: &mut impl ManifoldIntersector,
    lock: &MarkLock,
    manifold: bool,
    attributes: &mut AttributeStore,
) -> Result<()> {
    let mark = lock.mark_type1();
    let other_mark = lock.mark_type2();
    for _ in 0..10 {
        kernels.mark_action(|contexts| lock.new_mark(contexts))?;
        refresh_common(intersector, primary, other, state)?;
        for (&e, &oe) in state.edges.iter().zip(&state.other_edges) {
            state
                .primary_marks
                .mark(kernels.primary, Entity::Edge(e), mark);
            state
                .other_marks
                .mark(kernels.other(), Entity::Edge(oe), other_mark);
        }
        let mut single = Vec::new();
        let mut done = true;
        for (&v, &ov) in state.vertices.iter().zip(&state.other_vertices) {
            state
                .primary_marks
                .mark(kernels.primary, Entity::Vertex(v), mark);
            state
                .other_marks
                .mark(kernels.other(), Entity::Vertex(ov), other_mark);
            let (count, lamina) = common_count(intersector, primary, v)?;
            if count != 1 || lamina {
                continue;
            }
            let mut made = false;
            intersector.clear_topology_deleted();
            if manifold {
                // This could delete entities in our stored pointers:
                let mut deleted = (Vec::new(), Vec::new());
                let status = ignored(intersector.close_intersection_loop(
                    kernels,
                    primary,
                    other,
                    attributes,
                    v,
                    &mut made,
                    &mut deleted,
                ));
                retain_not_deleted(&mut state.intersection_vertices, &deleted.0);
                retain_not_deleted(&mut state.intersection_edges, &deleted.1);
                if status?.is_none() {
                    made = false;
                }
            }
            // Not upstream (#16935): a closure that deleted nothing and gave `v` a second
            // common edge (so `v` no longer ends the loop) leaves the vertex list valid and
            // closed its gap, so the pass goes on to the loop's other ends. Upstream ended
            // the pass at each closure, so its ten passes closed at most ten gaps: a cut
            // with twenty left the rest open and classified whole faces across them. A
            // closure that made topology but left `v` an end ends the pass as upstream: it
            // closed nothing, and going on would repeat such closures at the other ends
            // too (#1036's coincident skins, whose closures split edges each pass without
            // relating them).
            if made
                && !intersector.topology_deleted()
                && common_count(intersector, primary, v)?.0 != 1
            {
                done = false;
                continue;
            }
            if made || intersector.topology_deleted() {
                done = false;
                break;
            }
            single.push(v);
        }
        if done && single.len() > 1 && manifold {
            let fixed = intersector.fix_gaps(kernels, primary, other, attributes, &single)?;
            retain_not_deleted(&mut state.intersection_vertices, &fixed.deleted_vertices);
            retain_not_deleted(&mut state.intersection_edges, &fixed.deleted_edges);
            if fixed.modified_topology {
                done = false;
            }
        }
        if done {
            break;
        }
    }
    (state.vertices, state.other_vertices) = intersector.common_vertices(primary, other)?;
    pairs(&state.vertices, &state.other_vertices)?;
    state.intersection_loop_closed = true;
    for &v in &state.vertices {
        if common_count(intersector, primary, v)?.0 == 1 {
            state.intersection_loop_closed = false;
            break;
        }
    }
    intersector.set_intersection_loop_closed(state.intersection_loop_closed);
    Ok(())
}

/// Not upstream (#21822): whether `a`'s point at the middle of `ia` lies outside the box of
/// `b`'s hull points over `ib` ([`Curve::piece_hull_points`](crate::curve::curve::p2::Curve::piece_hull_points),
/// each grown by its error bound), which holds `b`'s curve there, grown by twice `tol` and a
/// margin for the point's rounding; then no bound of the two within `tol` exists. `false`
/// where the point or the hull is not certain or not finite, so that the bound decides.
fn far_from_hull(
    k: &Kernel,
    a: &crate::curve::curve::p2::Curve,
    ia: &crate::geom::extent1d::Extent1d,
    b: &crate::curve::curve::p2::Curve,
    ib: &crate::geom::extent1d::Extent1d,
    tol: f64,
) -> bool {
    let (Ok(p), Some(hull)) = (a.evaluate_point(k, ia.mid()), b.piece_hull_points(ib)) else {
        return false;
    };
    if hull
        .iter()
        .any(|(q, err)| !(q.x.is_finite() && q.y.is_finite() && q.z.is_finite() && err.is_finite()))
    {
        return false;
    }
    let coordinates: [fn(&Point3) -> f64; 3] = [|q| q.x, |q| q.y, |q| q.z];
    // written so that a NaN point or tolerance keeps the pair for the bound
    coordinates.iter().any(|coordinate| {
        let c = coordinate(&p);
        let (lo, hi) = hull
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), (q, err)| {
                (lo.min(coordinate(q) - err), hi.max(coordinate(q) + err))
            });
        let margin = 2.0 * tol + 1e-9 * (1.0 + c.abs());
        c < lo - margin || c > hi + margin
    })
}

/// Not upstream (#21822): the edges of `b` other than `e` that run between `e`'s two vertices
/// and lie along it within the sum of the two edges' tolerances, proved over both edges' whole
/// lengths ([`coincidence_bound`](crate::boolean::api_brep::coincidence_bound); a pair with no
/// bound is not beside). The relation step mates the other operand's edge with only one edge of
/// such a pair (`mate_stands_beside` in `topology_intersector`, #16937), so the other stays off
/// the common-edge lists, though it lies on the other operand's boundary as its partner does:
/// where an operand thins to a knife within the tolerance, its bottom and top faces meet the
/// other operand along two such edges.
///
/// Only edges with a face count, and none of `e`'s: a wire edge bounds no region, and a mark on it
/// would have no partner; two edges of one face at one place are the two sides of a sliver of that
/// face, not a knife, whose two edges bound faces of their own (fenced, such a sliver where two
/// rounds are mitred on a sphere made the rounds fail with no room). Before the bound is proved, a
/// candidate is passed over when `e`'s point at the middle of its interval lies clearly outside the
/// box that holds the candidate's curve ([`far_from_hull`]), so that, for one, the two arcs of a
/// split circle cost no bound.
///
/// # Errors
///
/// The B-rep walks'.
fn edges_beside(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Vec<EdgeId>> {
    let mut beside = Vec::new();
    let ends = vertex::edge_vertices(b, e)?;
    let [Some(start), Some(end)] = ends.as_slice() else {
        return Ok(beside);
    };
    let data = b.edge(e)?;
    let Some(curve) = data.curve.as_ref() else {
        return Ok(beside);
    };
    if start == end {
        return Ok(beside);
    }
    let faces = edge::faces(b, e, None)?;
    for candidate in vertex::edges(b, *start, None)? {
        if candidate == e || beside.contains(&candidate) {
            continue;
        }
        let candidate_ends = vertex::edge_vertices(b, candidate)?;
        if !(candidate_ends.contains(&Some(*start)) && candidate_ends.contains(&Some(*end))) {
            continue;
        }
        let candidate_faces = edge::faces(b, candidate, None)?;
        if candidate_faces.is_empty() || candidate_faces.iter().any(|f| faces.contains(f)) {
            continue;
        }
        let other = b.edge(candidate)?;
        let Some(other_curve) = other.curve.as_ref() else {
            continue;
        };
        let tol = data.tolerance + other.tolerance;
        if far_from_hull(k, curve, &data.interval, other_curve, &other.interval, tol) {
            continue;
        }
        // written so that a NaN bound or tolerance refuses
        if crate::boolean::api_brep::coincidence_bound(
            curve,
            &data.interval,
            other_curve,
            &other.interval,
        )
        .is_some_and(|d| d <= tol)
        {
            beside.push(candidate);
        }
    }
    Ok(beside)
}

/// Not upstream (#21822): marks each edge beside a common edge ([`edges_beside`]) in its own
/// operand as the common edges are marked, so that no flood crosses it. The edge lies on the
/// other operand's boundary, so the faces on its two sides can lie on the two sides of it: at a
/// knife-edged insert on a bin's floor, the insert's top faces inside and outside the bin's
/// corner round meet at the edge of the knife's top along the round, while the round's floor
/// arc is mated with the edge of the knife's bottom, and the flood from the insert's bottom face
/// inside the bin's corner went on over the top's edge to the insert's whole top and side.
fn mark_edges_beside_common(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    other: &Brep,
    state: &mut ManifoldState,
    (mark, other_mark): (MarkType, MarkType),
) -> Result<()> {
    for (&e, &oe) in state.edges.iter().zip(&state.other_edges) {
        kernels.primary.check_cancelled(OP)?;
        for beside in edges_beside(&*kernels.primary, primary, e)? {
            state
                .primary_marks
                .mark(&*kernels.primary, Entity::Edge(beside), mark);
        }
        for beside in edges_beside(kernels.other(), other, oe)? {
            state
                .other_marks
                .mark(kernels.other(), Entity::Edge(beside), other_mark);
        }
    }
    Ok(())
}

/// Whether one of the faces at the primary edge `e` is a side of a zero-width slit.
fn borders_slit(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    for f in edge::faces(b, e, None)? {
        if crate::boolean::merge::coincident_edges::face_has_back_to_back_sibling(k, b, f)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not upstream (#21822): joins the faces kept on the two sides of a common edge where one
/// side keeps them on an edge beside it ([`edges_beside`]). Where no face of the other edge of a
/// common pair is copied and an edge beside it has a face that is, the common edge is mated with
/// that edge instead; where the common edge itself keeps no face of the B-rep, the other edge's
/// copied faces are wanted, and an edge beside the common edge keeps a face, the other edge is
/// mated with that edge ([`ManifoldIntersector::remate_edge`]). Only a pair proved within the
/// sum of the two edges' tolerances over both their whole lengths
/// ([`coincidence_bound`](crate::boolean::api_brep::coincidence_bound)) is mated, the bound by
/// which two edges of one operand stand at one place (`edges_coincide`, #16937); the edge of the
/// B-rep that the copied faces then take covers that bound and the other edge's tolerance. Left
/// as it was, the copied face kept an edge of its own beside the common edge, each with one
/// face: a union of a bin with a knife-edged insert kept the bin's corner wall on the floor arc
/// and put the insert's top on an edge 1.66e-5 from it, and the solid leaked out through the
/// slit.
///
/// # Errors
///
/// The B-rep walks'; those of the re-mate.
fn remate_edges_beside(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    intersector: &mut impl ManifoldIntersector,
    attributes: &mut AttributeStore,
    faces: &Faces,
) -> Result<()> {
    let (edges, other_edges) = intersector.common_edges(primary, other)?;
    let mut mated: BTreeSet<EdgeId> = edges.iter().copied().collect();
    let mut other_mated: BTreeSet<EdgeId> = other_edges.iter().copied().collect();
    let copied = |b: &Brep, e: EdgeId| -> Result<bool> {
        Ok(edge::faces(b, e, None)?
            .iter()
            .any(|f| faces.other_keep.contains(f)))
    };
    let face_counts = |b: &Brep, e: EdgeId| -> Result<(usize, usize)> {
        let mut kept_n = 0usize;
        let mut del_n = 0usize;
        for f in edge::faces(b, e, None)? {
            if faces.delete.contains(&f) {
                del_n += 1;
            } else {
                kept_n += 1;
            }
        }
        Ok((kept_n, del_n))
    };
    // the bound of the primary edge `e` and the other edge `oe` when it is within the sum of
    // their tolerances, with `oe`'s tolerance; written so that a NaN bound or tolerance refuses
    let proved = |primary: &Brep, e: EdgeId, other: &Brep, oe: EdgeId| -> Result<Option<f64>> {
        let (a, b) = (primary.edge(e)?, other.edge(oe)?);
        let (Some(ca), Some(cb)) = (a.curve.as_ref(), b.curve.as_ref()) else {
            return Ok(None);
        };
        let tol = a.tolerance + b.tolerance;
        Ok(
            crate::boolean::api_brep::coincidence_bound(ca, &a.interval, cb, &b.interval)
                .filter(|&d| d <= tol)
                .map(|d| d + b.tolerance),
        )
    };
    for (e, oe) in edges.into_iter().zip(other_edges) {
        kernels.primary.check_cancelled(OP)?;
        let (kept_e, del_e) = face_counts(primary, e)?;
        let (from, to, gap) = if !copied(other, oe)? {
            let mut found = None;
            for beside in edges_beside(kernels.other(), other, oe)? {
                if other_mated.contains(&beside) || !copied(other, beside)? {
                    continue;
                }
                if let Some(gap) = proved(primary, e, other, beside)? {
                    found = Some(((e, oe), (e, beside), gap));
                    break;
                }
            }
            let Some(found) = found else { continue };
            found
        } else if kept_e == 0 {
            let mut found = None;
            for beside in edges_beside(&*kernels.primary, primary, e)? {
                let (kept_b, _) = face_counts(primary, beside)?;
                if mated.contains(&beside) || kept_b == 0 {
                    continue;
                }
                if let Some(gap) = proved(primary, beside, other, oe)? {
                    found = Some(((e, oe), (beside, oe), gap));
                    break;
                }
            }
            let Some(found) = found else { continue };
            found
        } else if del_e == 0 && kept_e >= 2 {
            // `e` already has a closed manifold pair of kept faces on one side of a zero-width
            // slit, while `beside` lost a face and needs `oe`'s copied face to close its boundary.
            let mut found = None;
            for beside in edges_beside(&*kernels.primary, primary, e)? {
                let (kept_b, del_b) = face_counts(primary, beside)?;
                if mated.contains(&beside) || kept_b != 1 || del_b == 0 {
                    continue;
                }
                if !borders_slit(&*kernels.primary, primary, e)? {
                    break;
                }
                if let Some(gap) = proved(primary, beside, other, oe)? {
                    found = Some(((e, oe), (beside, oe), gap));
                    break;
                }
            }
            let Some(found) = found else { continue };
            found
        } else {
            continue;
        };
        intersector.remate_edge(kernels, primary, other, attributes, from, to)?;
        mated.remove(&from.0);
        other_mated.remove(&from.1);
        mated.insert(to.0);
        other_mated.insert(to.1);
        // The relation gives each edge the larger of the two tolerances. A copied face lies
        // within the other edge's tolerance of its curve, which lies within the proved bound of
        // the primary edge's, so the primary edge, which the face now takes, covers their sum,
        // rounded up (`docs/validity-and-tolerances.md` §8: a constructed gap sets the tolerance
        // to its proved bound).
        edge::set_tolerance(primary, to.0, gap * (1.0 + 2.0 * f64::EPSILON), true, true)?;
    }
    Ok(())
}

/// Not upstream (#37662): where the source face lies just outside a cylinder wall of the other
/// operand that crosses its own by a hair, and a face of that wall lies on it within the tolerance
/// and has the same edges ([`outside_sliver`], each of the other), classifies the two as the
/// coincident pair they are: at most the primary's is kept ([`coincident_keep`]). The radial sector
/// at either of their long edges, stepped off within the tolerance of both walls, reads either
/// side, and could keep one of the two where the other was deleted. A cut reads the pair right by
/// its sectors, and is left to them. Returns whether it did.
fn classify_outside_slivers(
    kernels: &BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    state: &mut ManifoldState,
    operation: BooleanOperation,
    marks: (MarkType, MarkType),
    (edge_id, other_edge): (EdgeId, EdgeId),
    (source_face, reverse): (FaceId, bool),
    faces: &mut Faces,
) -> Result<bool> {
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Intersection
    ) || !is_cylinder_wall(if reverse { &*other } else { &*primary }, source_face)?
    {
        return Ok(false);
    }
    let candidates = if reverse {
        edge::faces(primary, edge_id, None)?
    } else {
        edge::faces(other, other_edge, None)?
    };
    for partner in candidates {
        let (pf, of) = if reverse {
            (partner, source_face)
        } else {
            (source_face, partner)
        };
        if state
            .primary_marks
            .is_marked(kernels.primary, Entity::Face(pf), marks.0)
            || state
                .other_marks
                .is_marked(kernels.other(), Entity::Face(of), marks.1)
            || !outside_sliver(kernels.primary, primary, pf, other, of)?
            || !outside_sliver(kernels.other(), other, of, primary, pf)?
        {
            continue;
        }
        // each edge of the one is an edge of the other
        let own: BTreeSet<_> = traverser::face_edges(primary, pf)?.into_iter().collect();
        let its: BTreeSet<_> = traverser::face_edges(other, of)?.into_iter().collect();
        let (mut mated, mut other_mated) = (BTreeSet::new(), BTreeSet::new());
        for (&e, &oe) in state.edges.iter().zip(&state.other_edges) {
            if own.contains(&e) && its.contains(&oe) {
                mated.insert(e);
                other_mated.insert(oe);
            }
        }
        if mated != own || other_mated != its {
            continue;
        }
        let Some((a, an)) = material_side(kernels.primary, primary, pf)? else {
            continue;
        };
        let Some((b, bn)) = material_side(kernels.other(), other, of)? else {
            continue;
        };
        let same_side = (a == b) == (an.dot(bn) > 0.0);
        let Some(keep) = coincident_keep(operation, same_side, false, None) else {
            continue;
        };
        state
            .primary_marks
            .mark(kernels.primary, Entity::Face(pf), marks.0);
        state
            .other_marks
            .mark(kernels.other(), Entity::Face(of), marks.1);
        if keep {
            faces.keep.push(pf);
        } else {
            faces.delete.push(pf);
        }
        faces.other_delete.push(of);
        return Ok(true);
    }
    Ok(false)
}

/// Whether the region on the side the first normal of [`interior_face_sides`] tells of holds the
/// material, and that normal, for a face with material on one side of it; `None` for another
/// face, or where a query does not answer.
fn material_side(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Option<(bool, Vec3)>> {
    let Some(point) = ignored(face::calculate_an_internal_point_snapshot(k, b, f))? else {
        return Ok(None);
    };
    let Some(((first, second), normal)) = ignored(interior_face_sides(k, b, f, point))? else {
        return Ok(None);
    };
    let (Some(first), Some(second)) = (decided_void(b, first)?, decided_void(b, second)?) else {
        return Ok(None);
    };
    Ok((first != second).then_some((!first, normal)))
}

// One direction of the common-edge face classification. Coincidence is always
// recorded primary-to-other, including when reached from an other edge use.
fn classify_edge_faces(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    attributes: &mut AttributeStore,
    state: &mut ManifoldState,
    intersector: &mut impl ManifoldIntersector,
    operation: BooleanOperation,
    marks: (MarkType, MarkType),
    edge_id: EdgeId,
    other_edge: EdgeId,
    reverse: bool,
    faces: &mut Faces,
) -> Result<bool> {
    let edgeuses = if reverse {
        edge::edgeuses(other, other_edge, None, None)?
    } else {
        edge::edgeuses(primary, edge_id, None, None)?
    };
    for &edgeuse in edgeuses.iter().step_by(2) {
        let (source, source_marks, source_k, mark) = if reverse {
            (&*other, &state.other_marks, kernels.other(), marks.1)
        } else {
            (&*primary, &state.primary_marks, &*kernels.primary, marks.0)
        };
        if eu::is_shell_edgeuse(source, edgeuse)? {
            continue;
        }
        let source_face = linked(
            eu::face(source, edgeuse)?,
            BooleanStage::Classify,
            "an edge use that is not a shell edge use has no face, though only shell edge \
             uses lie outside a face",
        )?;
        let source_marked = source_marks.is_marked(source_k, Entity::Face(source_face), mark);
        if source_marked
            && (operation != BooleanOperation::Difference || state.intersection_loop_closed)
        {
            continue;
        }
        // Not upstream (#40612): the sector at an edge that stands off the other face's plane can
        // put each of two faces that touch along a strip thinner than the intersection tolerance
        // (`touching_strip`) on the wrong side of the other. It can also be right, where the
        // planes cross, so such a pair is noted, and an operation that fails is done again with
        // the two decided here together, as coincident (`ContactReadings::one_patch`).
        if !source_marked
            && matches!(
                operation,
                BooleanOperation::Union
                    | BooleanOperation::Difference
                    | BooleanOperation::Intersection
            )
        {
            let pair = if reverse {
                let mated = |e| intersector.other_edge_mate(e);
                touching_strip(kernels.other(), other, source_face, primary, edge_id, mated)?
                    .map(|(pf, same)| (pf, source_face, same))
            } else {
                let mated = |e| intersector.edge_mate(e);
                touching_strip(
                    kernels.primary,
                    primary,
                    source_face,
                    other,
                    other_edge,
                    mated,
                )?
                .map(|(of, same)| (source_face, of, same))
            };
            let undecided = |&(pf, of, _): &(FaceId, FaceId, bool)| {
                let (pf, of) = (Entity::Face(pf), Entity::Face(of));
                !state.primary_marks.is_marked(kernels.primary, pf, marks.0)
                    && !state.other_marks.is_marked(kernels.other(), of, marks.1)
            };
            let pair = pair
                .filter(undecided)
                .filter(|_| kernels.primary.contact_readings().takes_one_patch());
            if let Some((pf, of, same_side)) = pair {
                intersector.relate_faces(primary, pf, other, of)?;
                state
                    .primary_marks
                    .mark(kernels.primary, Entity::Face(pf), marks.0);
                state
                    .other_marks
                    .mark(kernels.other(), Entity::Face(of), marks.1);
                match coincident_keep(operation, same_side, false, None) {
                    Some(true) => {
                        faces.keep.push(pf);
                        faces.other_keep.push(of);
                    }
                    Some(false) => {
                        faces.delete.push(pf);
                        faces.other_delete.push(of);
                    }
                    None => {}
                }
                continue;
            }
        }
        // Not upstream (#18235): a strip of a wall crossing a parallel wall of the other
        // operand by a hair past the contact tolerance meets it at this edge at an angle
        // of about the strip's width over the radius, and the radial sector, stepped off the
        // edge within the tolerance of the other wall, reads either side; where the strip's
        // distance from that wall is proved within the tolerance it takes the class of the
        // material just inside the wall (`strip_region`).
        let strip = if reverse {
            strip_region(
                kernels.other(),
                kernels.primary,
                other,
                source_face,
                primary,
                [&state.other_edges, &state.edges],
            )?
        } else {
            strip_region(
                kernels.primary,
                kernels.other(),
                primary,
                source_face,
                other,
                [&state.edges, &state.other_edges],
            )?
        };
        if let Some(r) = strip {
            if source_marked {
                continue;
            }
            let (source, source_marks, source_k, opposite) = if reverse {
                (&*other, &mut state.other_marks, kernels.other(), &*primary)
            } else {
                (
                    &*primary,
                    &mut state.primary_marks,
                    &*kernels.primary,
                    &*other,
                )
            };
            let keep = region_keep(operation, reverse, void(opposite, r)? != 0, None);
            let mut collected = Vec::new();
            traverser::collect_faces(
                source_k,
                source,
                source_marks,
                Some(source_face),
                mark,
                &mut collected,
                None,
                None,
            )?;
            if operation == BooleanOperation::ExtractSeparate {
                if reverse {
                    faces.other_sets.push(collected.clone());
                } else {
                    faces.primary_sets.push(collected.clone());
                }
            }
            match (reverse, keep) {
                (false, Some(true)) => faces.keep.extend(collected),
                (false, Some(false)) => faces.delete.extend(collected),
                (true, Some(true)) => faces.other_keep.extend(collected),
                (true, Some(false)) => faces.other_delete.extend(collected),
                (_, None) => {}
            }
            continue;
        }
        if !source_marked
            && classify_outside_slivers(
                kernels,
                primary,
                other,
                state,
                operation,
                marks,
                (edge_id, other_edge),
                (source_face, reverse),
                faces,
            )?
        {
            continue;
        }
        let sector = if reverse {
            ignored(edge::find_radial_sector_between(
                kernels.primary,
                primary,
                edge_id,
                Some(&mut *other),
                edgeuse,
                None,
                OrientType::Same,
                None,
            ))?
        } else {
            ignored(edge::find_radial_sector_between(
                kernels.other(),
                other,
                other_edge,
                Some(&mut *primary),
                edgeuse,
                None,
                OrientType::Same,
                None,
            ))?
        };
        let Some(sector) = sector else {
            // A missing sector alone does not prove that a union or a closed cut
            // is invalid. Only an open difference needs this early cut refusal.
            if operation != BooleanOperation::Difference || state.intersection_loop_closed {
                continue;
            }
            // No radial sector can classify this contact. Keep the named screw-wall
            // refusal here, after the strip classification, rather than refusing
            // contacts whose non-coincident sectors build a valid cut.
            let (partner_b, partner_edge) = if reverse {
                (&*primary, edge_id)
            } else {
                (&*other, other_edge)
            };
            for partner_use in edge::edgeuses(partner_b, partner_edge, None, None)? {
                if let Some(partner_face) = eu::face(partner_b, partner_use)? {
                    if reverse
                        && p1::faces_coincide(
                            kernels.primary,
                            primary,
                            partner_face,
                            other,
                            source_face,
                        )?
                    {
                        crate::boolean::screw_edge_run::refuse_coincident_screw_wall(
                            kernels.primary,
                            primary,
                            partner_face,
                            other,
                            source_face,
                            intersector.approx_tol_3d(),
                        )?;
                    } else if !reverse
                        && p1::faces_coincide(
                            kernels.primary,
                            primary,
                            source_face,
                            other,
                            partner_face,
                        )?
                    {
                        crate::boolean::screw_edge_run::refuse_coincident_screw_wall(
                            kernels.primary,
                            primary,
                            source_face,
                            other,
                            partner_face,
                            intersector.approx_tol_3d(),
                        )?;
                    }
                }
            }
            continue;
        };
        // A flood mark does not prove that every contact has a radial sector.
        // Check missing sectors above even for faces classified at another edge.
        if source_marked {
            continue;
        }
        if let Some(found) = sector.coincident_faceuse {
            let source_fu = linked(
                eu::faceuse(if reverse { other } else { primary }, edgeuse)?,
                BooleanStage::Classify,
                "an edge use of a face has no face use, though the kernel links every edge use \
                 of a face to its face use",
            )?;
            let (pf, of, pf_regions, of_regions) = if reverse {
                (
                    linked(
                        eu::faceuse_face(primary, found)?,
                        BooleanStage::Classify,
                        "the coincident face use the radial sector found has no face, though \
                         the kernel links every face use to its face",
                    )?,
                    source_face,
                    region_pair(primary, found)?,
                    region_pair(other, source_fu)?,
                )
            } else {
                (
                    source_face,
                    linked(
                        eu::faceuse_face(other, found)?,
                        BooleanStage::Classify,
                        "the coincident face use the radial sector found has no face, though \
                         the kernel links every face use to its face",
                    )?,
                    region_pair(primary, source_fu)?,
                    region_pair(other, found)?,
                )
            };
            // tangent faces only meet at the edge: coincident when their surfaces are (WR-755)
            if !sector.zero_sector && !p1::faces_coincide(kernels.primary, primary, pf, other, of)?
            {
                continue;
            }
            // Not upstream: a screw-swept wall past half a turn read as coincident with a face on
            // an analytic surface is refused (`boolean::screw_edge_run`)
            crate::boolean::screw_edge_run::refuse_coincident_screw_wall(
                kernels.primary,
                primary,
                pf,
                other,
                of,
                intersector.approx_tol_3d(),
            )?;
            let first_equal = void(primary, pf_regions.0)? == void(other, of_regions.0)?;
            let second_equal = void(primary, pf_regions.1)? == void(other, of_regions.1)?;
            let same_side = first_equal && second_equal;
            let non_solid = first_equal && !second_equal;
            // the coincident faceuses point the same way (FindRadialSector): when the
            // primary face bounds material, its faceuse faces it if its region is solid
            let slice_same = if operation == BooleanOperation::Slice {
                let solid = void(primary, pf_regions.0)? == 0;
                if solid == (void(primary, pf_regions.1)? == 0) {
                    None
                } else {
                    let other_fu = if reverse { source_fu } else { found };
                    Some(solid == (eu::faceuse_orientation(other, other_fu)? == OrientType::Same))
                }
            } else {
                None
            };
            // Not upstream (#17118): a face on a surface of another kind than the face it
            // coincides with lies on it only over a tangent patch within the tolerance,
            // whose boundary the imprint need not draw in that face. Such a pair is often
            // not one `FixFoundFaceCoincidence` accepts (it pairs nothing), or the partner
            // was classified at another edge first. The patch is classified once every
            // common edge has been visited (`resolve_tangent_patches`). Left to the ray
            // instead, it was classified from a point within the tolerance of the other
            // boundary, where the answer can go either way: a sliver of a groove's round
            // lying in a wedge thinner than the tolerance was kept by a cut, and the result
            // was not closed.
            let tangent_patch = matches!(
                operation,
                BooleanOperation::Union
                    | BooleanOperation::Difference
                    | BooleanOperation::Intersection
            ) && within_partner(kernels, primary, pf, other, of, reverse)?;
            let keep = coincident_keep(operation, same_side, non_solid, None);
            let partner_marked = if reverse {
                state
                    .primary_marks
                    .is_marked(kernels.primary, Entity::Face(pf), marks.0)
            } else {
                state
                    .other_marks
                    .is_marked(kernels.other(), Entity::Face(of), marks.1)
            };
            if partner_marked {
                if tangent_patch {
                    faces.tangent_patches.push(TangentPatch {
                        reverse,
                        pf,
                        of,
                        keep,
                    });
                    continue;
                }
                let partner_needs_slit_coincidence = matches!(
                    operation,
                    BooleanOperation::Union
                        | BooleanOperation::Difference
                        | BooleanOperation::Intersection
                ) && if reverse {
                    intersector.face_mate(pf) != Some(of)
                        && crate::boolean::merge::coincident_edges::face_has_back_to_back_sibling(
                            kernels.other(),
                            other,
                            of,
                        )?
                } else {
                    intersector.other_face_mate(of) != Some(pf)
                        && crate::boolean::merge::coincident_edges::face_has_back_to_back_sibling(
                            kernels.primary,
                            primary,
                            pf,
                        )?
                };
                if partner_needs_slit_coincidence {
                    let (compatible, other_compatible, modified) = intersector
                        .fix_face_coincidence(kernels, primary, other, attributes, pf, of)?;
                    if modified {
                        return Ok(false);
                    }
                    pairs(&compatible, &other_compatible)?;
                    for (&pf_m, &of_m) in compatible.iter().zip(&other_compatible) {
                        if reverse {
                            if state.other_marks.is_marked(
                                kernels.other(),
                                Entity::Face(of_m),
                                marks.1,
                            ) {
                                continue;
                            }
                            state
                                .other_marks
                                .mark(kernels.other(), Entity::Face(of_m), marks.1);
                            if faces.keep.contains(&pf_m) {
                                faces.other_delete.push(of_m);
                            } else if let Some(keep) =
                                coincident_keep(operation, same_side, non_solid, slice_same)
                            {
                                if keep {
                                    faces.other_keep.push(of_m);
                                } else {
                                    faces.other_delete.push(of_m);
                                }
                            }
                        } else {
                            if state.primary_marks.is_marked(
                                kernels.primary,
                                Entity::Face(pf_m),
                                marks.0,
                            ) {
                                continue;
                            }
                            state
                                .primary_marks
                                .mark(kernels.primary, Entity::Face(pf_m), marks.0);
                            if let Some(keep) =
                                coincident_keep(operation, same_side, non_solid, slice_same)
                            {
                                if keep {
                                    faces.keep.push(pf_m);
                                } else {
                                    faces.delete.push(pf_m);
                                }
                            }
                        }
                    }
                    let still_unmarked = if reverse {
                        !state
                            .other_marks
                            .is_marked(kernels.other(), Entity::Face(of), marks.1)
                    } else {
                        !state
                            .primary_marks
                            .is_marked(kernels.primary, Entity::Face(pf), marks.0)
                    };
                    if still_unmarked
                        && covered_by_coincident_partner_faces(
                            kernels, primary, pf, other, of, reverse,
                        )?
                    {
                        if reverse {
                            state
                                .other_marks
                                .mark(kernels.other(), Entity::Face(of), marks.1);
                            if faces.keep.contains(&pf) {
                                faces.other_delete.push(of);
                            } else if let Some(keep) =
                                coincident_keep(operation, same_side, non_solid, slice_same)
                            {
                                if keep {
                                    faces.other_keep.push(of);
                                } else {
                                    faces.other_delete.push(of);
                                }
                            }
                        } else {
                            state
                                .primary_marks
                                .mark(kernels.primary, Entity::Face(pf), marks.0);
                            if let Some(keep) =
                                coincident_keep(operation, same_side, non_solid, slice_same)
                            {
                                if keep {
                                    faces.keep.push(pf);
                                } else {
                                    faces.delete.push(pf);
                                }
                            }
                        }
                    }
                }
                continue;
            }
            let (compatible, other_compatible, modified) =
                intersector.fix_face_coincidence(kernels, primary, other, attributes, pf, of)?;
            if modified {
                return Ok(false);
            }
            let source_paired = if reverse {
                other_compatible.contains(&of)
            } else {
                compatible.contains(&pf)
            };
            if tangent_patch && !source_paired {
                faces.tangent_patches.push(TangentPatch {
                    reverse,
                    pf,
                    of,
                    keep,
                });
            }
            pairs(&compatible, &other_compatible)?;
            if operation == BooleanOperation::ExtractSeparate {
                faces.primary_sets.push(compatible.clone());
            }
            for (&pf, &of) in compatible.iter().zip(&other_compatible) {
                intersector.relate_faces(primary, pf, other, of)?;
                state
                    .primary_marks
                    .mark(kernels.primary, Entity::Face(pf), marks.0);
                state
                    .other_marks
                    .mark(kernels.other(), Entity::Face(of), marks.1);
                if let Some(keep) = coincident_keep(operation, same_side, non_solid, slice_same) {
                    if keep {
                        faces.keep.push(pf);
                        faces.other_keep.push(of);
                    } else {
                        faces.delete.push(pf);
                        faces.other_delete.push(of);
                    }
                }
            }
        } else if let Some(found) = sector.radial_edgeuse {
            // Not upstream (#21822): the sector holds the faces of the mate only, not those of
            // an edge beside it (`edges_beside`), which lie in the same place: at a knife the
            // sector of its bottom faces put the bin's wall above the knife in the insert's
            // material. The face is classified at another common edge or by a point.
            let (opposite, mated, k) = if reverse {
                (&*primary, edge_id, &*kernels.primary)
            } else {
                (&*other, other_edge, kernels.other())
            };
            if matches!(
                operation,
                BooleanOperation::Union
                    | BooleanOperation::Difference
                    | BooleanOperation::Intersection
            ) && !edges_beside(k, opposite, mated)?.is_empty()
            {
                continue;
            }
            // Not upstream (#20838): a lamina edge of the slicing sheet (an edge of the sheet
            // lying in a face or on an edge of the body) has one sector, the whole turn round
            // the edge from one side of the sheet to the other, so the body's faces on both
            // sides of the edge are found in it and the orientation of its face use tells no
            // side: both got the class of that face use, and neither part of a body cut
            // through was closed. Read which side borders this wall in the body's
            // material sector (`lamina_side_at_edge`), for a flood set that holds the
            // body's faces on one side of the edge only (`on_one_side`).
            let lamina_side = if !reverse
                && operation == BooleanOperation::Slice
                && eu::edge_is_lamina(other, other_edge)?
            {
                edge::lamina_side_at_edge(
                    kernels.other(),
                    other,
                    other_edge,
                    found,
                    primary,
                    edgeuse,
                )?
            } else {
                None
            };
            let mut collected = Vec::new();
            let (source, source_marks, source_k, mark) = if reverse {
                (&*other, &mut state.other_marks, kernels.other(), marks.1)
            } else {
                (
                    &*primary,
                    &mut state.primary_marks,
                    &*kernels.primary,
                    marks.0,
                )
            };
            traverser::collect_faces(
                source_k,
                source,
                source_marks,
                Some(source_face),
                mark,
                &mut collected,
                None,
                None,
            )?;
            if operation == BooleanOperation::ExtractSeparate {
                if reverse {
                    faces.other_sets.push(collected.clone());
                } else {
                    faces.primary_sets.push(collected.clone());
                }
            }
            let opposite = if reverse { &*primary } else { &*other };
            let r = linked(
                eu::shell_region(
                    opposite,
                    linked(
                        eu::shell(opposite, found)?,
                        BooleanStage::Classify,
                        "the radial edge use the sector found has no shell, though the sector \
                         walks only the edge uses of faces, each of which lies in a shell",
                    )?,
                )?,
                BooleanStage::Classify,
                "the shell of the radial edge use the sector found lies in no region, though \
                 the kernel keeps every shell in a region",
            )?;
            let slice_same = if !reverse && operation == BooleanOperation::Slice {
                let same = eu::faceuse_orientation(
                    opposite,
                    linked(
                        eu::faceuse(opposite, found)?,
                        BooleanStage::Classify,
                        "the radial edge use the sector found has no face use, though the \
                         sector walks only the edge uses of faces",
                    )?,
                )? == OrientType::Same;
                // Keep the sector's own reading when no side was resolved or the
                // flood reaches both walls (a touch that parts nothing).
                let faced = match lamina_side {
                    Some(faced) if on_one_side(source, &edgeuses, &collected)? => faced,
                    _ => true,
                };
                Some(same == faced)
            } else {
                None
            };
            if let Some(mut keep) =
                region_keep(operation, reverse, void(opposite, r)? != 0, slice_same)
            {
                // Not upstream (solidcraft#37439): a sector read by stepping off the edge gives
                // way to the set's sectors that its other common edges decide clear
                // (`clear_edges_disagree`).
                if let Some(refuted) = clear_edges_disagree(
                    kernels,
                    primary,
                    other,
                    state,
                    operation,
                    reverse,
                    &collected,
                    edgeuse,
                    (edge_id, other_edge),
                    keep,
                )? {
                    if let Some(clear) = refuted.proof {
                        keep = !keep;
                        state.against.proved.push(reverse);
                        state.against.settle(!reverse, faces);
                        if !state.intersection_loop_closed {
                            state.overruled = Some(clear);
                        }
                    } else if state.against.proved.contains(&!reverse) {
                        keep = !keep;
                    } else {
                        let set = (reverse, keep, collected.clone());
                        state.against.unproved.push(set);
                    }
                }
                match (reverse, keep) {
                    (false, true) => faces.keep.extend(collected),
                    (false, false) => faces.delete.extend(collected),
                    (true, true) => faces.other_keep.extend(collected),
                    (true, false) => faces.other_delete.extend(collected),
                }
            }
        } else {
            return Err(SolidError::boolean(OP, BooleanFailure::NoRadialEdgeUse));
        }
    }
    Ok(true)
}

/// The class ([`region_keep`]) that the radial sector at the common edge `edge_id` and its mate
/// `other_edge` gives the face of `edgeuse` (of the operand `in_other` names), where the faces'
/// binormals decide it at the edge ([`edge::find_radial_sector_at_edge`]: every candidate's
/// faces at least 10 deg apart there). `None` where they do not, or the region has no decided
/// side.
///
/// # Errors
///
/// The B-rep walks'; unported dependencies and cancellations of the sector reading.
fn clear_sector_class(
    kernels: &mut BooleanKernels<'_>,
    mut primary: BrepEdit<'_>,
    mut other: BrepEdit<'_>,
    operation: BooleanOperation,
    in_other: bool,
    edgeuse: crate::topology::EdgeuseId,
    (edge_id, other_edge): (EdgeId, EdgeId),
) -> Result<Option<bool>> {
    let sector = if in_other {
        ignored(edge::find_radial_sector_at_edge(
            kernels.primary,
            primary.reborrow(),
            edge_id,
            Some(other.reborrow()),
            edgeuse,
            OrientType::Same,
        ))?
    } else {
        ignored(edge::find_radial_sector_at_edge(
            kernels.other(),
            other.reborrow(),
            other_edge,
            Some(primary.reborrow()),
            edgeuse,
            OrientType::Same,
        ))?
    };
    let Some(radial) = sector.flatten() else {
        return Ok(None);
    };
    let opposite: &Brep = if in_other { &primary } else { &other };
    sector_keep(opposite, radial, operation, in_other)
}

/// The class ([`region_keep`]) of a face that lies in the sector of `opposite`'s edge use
/// `radial`; `None` where the region there has no decided side.
///
/// # Errors
///
/// The B-rep walks'.
fn sector_keep(
    opposite: &Brep,
    radial: crate::topology::EdgeuseId,
    operation: BooleanOperation,
    in_other: bool,
) -> Result<Option<bool>> {
    let Some(shell) = eu::shell(opposite, radial)? else {
        return Ok(None);
    };
    let Some(region) = eu::shell_region(opposite, shell)? else {
        return Ok(None);
    };
    Ok(decided_void(opposite, region)?
        .and_then(|is_void| region_keep(operation, in_other, is_void, None)))
}

/// Not upstream (solidcraft#37439): `error` of the merge, by the name of its cause. With the
/// intersection loop open and a stepped sector overruled, the two sectors disagreed across the
/// cut; where the faces so classified do not join into a body, that is the open loop, not the
/// step of the merge that met it. A union keeps its error, which its retries read
/// (`union_copies` in solidcore-ops).
fn open_loop_failure(
    error: SolidError,
    state: &ManifoldState,
    operation: BooleanOperation,
) -> SolidError {
    let unnamed = operation != BooleanOperation::Union
        && !error.is_unported_or_cancelled()
        && error.sm_status() == Some(crate::error::SM_ERR)
        && matches!(
            error.boolean_failure(),
            None | Some(BooleanFailure::StageFailed { .. } | BooleanFailure::NoRadialEdgeUse)
        );
    match state.overruled {
        Some(SectorConflict {
            face,
            edge,
            in_other,
        }) if unnamed && !state.intersection_loop_closed => SolidError::boolean(
            OP,
            BooleanFailure::LoopLeftOpenAcrossCut {
                face,
                edge,
                in_other,
                result_empty: false,
                misplaced: None,
            },
        ),
        _ => error,
    }
}

/// Not upstream (solidcraft#37439; docs/booleans.md §4.2, "A sector read off the edge"): whether
/// the class `keep` that the sector at the common edge `at` gave the flooded faces `set` (of the
/// operand `in_other` names, through `edgeuse`) is refuted by the set's other common edges.
///
/// Where a face leaves the edge within 10 deg of a face of the other operand, the sector is read
/// by stepping off the edge until the two part ([`edge::find_radial_sector_between`]). A face
/// that crosses the other close beside the edge is stepped over there: a leg's twisted wall
/// that crosses a box's front face along a curve running 5e-6 above the wall's foot reads as in
/// front of the box over the half of the foot where it leans forward, though all of the set but
/// that sliver is in the box. The set has one class, since no common edge parts it, so any edge
/// that decides it clear decides it better. The class is refuted when the sector at `at` was
/// not clear itself, no clear sector of the set gives `keep`, and one gives the other class. The
/// proof is a point of the face there that lies on that other side ([`witness`]), and its sector
/// is returned with it; a set thinner than the point's step off the edge has none, and is turned
/// over only with the other operand's ([`Against`]). Clear sectors on both sides show a set
/// that the common edges do not part, which [`open_loop_evidence`] judges.
///
/// The set is read only where the sector at `at` is not clear. Union, difference and
/// intersection of regions with a decided side.
///
/// # Errors
///
/// The B-rep walks'; unported dependencies and cancellations of the readings.
#[allow(clippy::too_many_arguments)] // the reading and the set it was made for
fn clear_edges_disagree(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    state: &ManifoldState,
    operation: BooleanOperation,
    in_other: bool,
    set: &[FaceId],
    edgeuse: crate::topology::EdgeuseId,
    at: (EdgeId, EdgeId),
    keep: bool,
) -> Result<Option<Refuted>> {
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
    ) || clear_sector_class(
        kernels,
        (&mut *primary).into(),
        (&mut *other).into(),
        operation,
        in_other,
        edgeuse,
        at,
    )?
    .is_some()
    {
        return Ok(None);
    }
    let set: HashSet<FaceId> = set.iter().copied().collect();
    let mut refuting = Vec::new();
    for pair in state
        .edges
        .iter()
        .copied()
        .zip(state.other_edges.iter().copied())
    {
        if pair == at {
            continue;
        }
        let edgeuses = if in_other {
            edge::edgeuses(other, pair.1, None, None)?
        } else {
            edge::edgeuses(primary, pair.0, None, None)?
        };
        for &edgeuse in edgeuses.iter().step_by(2) {
            let source: &Brep = if in_other { other } else { primary };
            if eu::is_shell_edgeuse(source, edgeuse)? {
                continue;
            }
            let Some(face) = eu::face(source, edgeuse)?.filter(|f| set.contains(f)) else {
                continue;
            };
            match clear_sector_class(
                kernels,
                (&mut *primary).into(),
                (&mut *other).into(),
                operation,
                in_other,
                edgeuse,
                pair,
            )? {
                Some(class) if class == keep => return Ok(None),
                Some(_) => refuting.push((face, edgeuse, pair)),
                None => {}
            }
        }
    }
    if refuting.is_empty() {
        return Ok(None);
    }
    for (face, edgeuse, pair) in refuting {
        if witness(
            kernels, primary, other, in_other, face, edgeuse, pair, operation, keep, 0.0,
        )?
        .is_some()
        {
            return Ok(Some(Refuted {
                proof: Some(SectorConflict {
                    face,
                    edge: if in_other { pair.1 } else { pair.0 },
                    in_other,
                }),
            }));
        }
    }
    Ok(Some(Refuted { proof: None }))
}

/// Not upstream (#20838): whether `faces`, a flood set, holds exactly one of the face
/// occurrences round the edge of `edgeuses` (its edge uses as [`edge::edgeuses`] lists them,
/// two to a face occurrence). The common edges then part the body's faces on the two sides of
/// the edge, and the set lies on the side its face leaves the edge on. A set holding two (the
/// face on either side of an edge drawn inside it, or both faces of an edge the sheet only
/// touches from outside) reaches round to the other side.
fn on_one_side(
    b: &Brep,
    edgeuses: &[crate::topology::EdgeuseId],
    faces: &[FaceId],
) -> Result<bool> {
    let mut found = false;
    for &edgeuse in edgeuses.iter().step_by(2) {
        if eu::is_shell_edgeuse(b, edgeuse)? {
            continue;
        }
        if eu::face(b, edgeuse)?.is_some_and(|f| faces.contains(&f)) {
            if found {
                return Ok(false);
            }
            found = true;
        }
    }
    Ok(found)
}

/// Not upstream (#23570): [`sector_conflict`] run so that it can change neither operand and fail
/// no boolean: a B-rep is snapshotted before the first reading that writes to it, and put back
/// exactly after the readings ([`Brep::with_rollback_on_write`]), whatever they built or adjusted
/// (trim caches, tolerances), and any error of theirs but a cancellation or a spent work budget
/// is no evidence. A reading that would write to a B-rep that cannot be snapshotted gives none.
/// Most merges only read: a Shell of a plate with 196 pockets merges once a pocket, and two
/// copies of the whole body for each were a quarter of its time (#40977).
///
/// # Errors
///
/// A cancellation or a spent work budget ([`SolidError::is_cancelled`]).
fn open_loop_evidence(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    state: &ManifoldState,
    operation: BooleanOperation,
    faces: &Faces,
    clear: f64,
) -> Result<Vec<Misplaced>> {
    let mut proved = Vec::new();
    let mut pairs: Vec<(EdgeId, EdgeId)> = state
        .edges
        .iter()
        .copied()
        .zip(state.other_edges.iter().copied())
        .collect();
    if clear > 0.0 {
        pairs = edges_in_doubt(kernels, primary, other, pairs, operation, faces)?;
    }
    if pairs.is_empty() {
        return Ok(proved);
    }
    let found = leaving_nothing(primary, other, |primary, other| {
        sector_conflict(
            kernels,
            primary,
            other,
            &pairs,
            operation,
            faces,
            clear,
            &mut proved,
        )
    });
    match found {
        Err(e) if e.is_cancelled() => Err(e),
        Ok(()) | Err(_) => Ok(proved),
    }
}

/// `read`'s answer, with both B-reps left as a snapshot of each put back would leave them: with
/// the value they had, and with their surfaces' caches started again. A B-rep is copied only
/// where `read` writes to it ([`Brep::with_rollback_on_write`]).
///
/// The caches start again also where nothing was written. What a merge does next reads them, and
/// a shell can be refused where it finds those from before the check: some slotted blocks were,
/// which build with the caches made anew.
fn leaving_nothing<T>(
    primary: &mut Brep,
    other: &mut Brep,
    read: impl FnOnce(BrepEdit<'_>, BrepEdit<'_>) -> Result<T>,
) -> Result<T> {
    let answer = primary.with_rollback_on_write(
        |primary| other.with_rollback_on_write(|other| read(primary, other), |_| false),
        |_| false,
    );
    primary.start_caches_again();
    other.start_caches_again();
    answer
}

/// How far from the other operand's boundary a point has to lie to show that a piece was put on
/// the wrong side of a cut whose intersection loop is closed. A sliver thinner than this, left on
/// one side or the other, is within what a boolean's tolerances leave open, and is no fault.
pub const LOST_PIECE_DEPTH: f64 = 5e-4;

/// A class the clear edges of a face set refute ([`clear_edges_disagree`]).
struct Refuted {
    /// The sector that gives the other class with a point of the face that proves it.
    proof: Option<SectorConflict>,
}

/// A face classified at one common edge whose radial sector at another common edge gives the
/// other class ([`sector_conflict`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SectorConflict {
    /// The face, of the operand `in_other` names.
    face: FaceId,
    /// The common edge, of that operand, where its sector disagrees with the face's class.
    edge: EdgeId,
    /// Whether the face is the other operand's.
    in_other: bool,
}

/// A [`SectorConflict`] with the point that proves it ([`witness`]).
#[derive(Debug, Clone, Copy)]
struct Misplaced {
    conflict: SectorConflict,
    /// The point, on the conflict's face and clear of the other operand.
    at: Point3,
    /// Whether the result's boundary goes through the point: the class the face should have.
    keep: bool,
    /// How near the boundary the point has to be to lie on it.
    tolerance: f64,
}

/// The first of `proofs` that `result` is wrong at: its boundary goes through a point it should
/// not, or misses one it should. A face's recorded class is not the end of it: walls that lie on
/// each other (the two sides of a zero-width slit, a strip of no width between two edges) are
/// sorted out later in the merge, and there the class can read as a conflict in a result that is
/// right. A reading that fails for any other reason than a cancellation shows nothing, so the
/// result stays. One with no material left is refused as that by its own check
/// (`solid_result_holds`).
///
/// # Errors
///
/// A cancellation or a spent work budget, nothing else.
fn wrong_in_result(
    k: &Kernel,
    result: &mut Brep,
    proofs: &[Misplaced],
) -> Result<Option<Misplaced>> {
    if result.face_list().is_empty() {
        return Ok(proofs.iter().find(|p| p.keep).copied());
    }
    match holds_material(result) {
        Ok(false) => return Ok(None),
        Err(e) if e.is_cancelled() => return Err(e),
        Ok(true) | Err(_) => {}
    }
    let query = BrepQuery::of_brep(result);
    for proof in proofs {
        let located = match p1::classify_point_editing_disabled(
            k,
            &query,
            result,
            proof.at,
            proof.tolerance,
            true,
        ) {
            Ok(located) => located,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => continue,
        };
        let on_boundary = match located.point_class() {
            PointClassType::Region => false,
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex => true,
            _ => continue,
        };
        if on_boundary != proof.keep {
            return Ok(Some(*proof));
        }
    }
    Ok(None)
}

/// Each face's recorded class, kept or deleted; a face in both lists has none.
fn recorded_classes(keep: &[FaceId], delete: &[FaceId]) -> BTreeMap<FaceId, Option<bool>> {
    let mut map = BTreeMap::new();
    for (list, kept) in [(keep, true), (delete, false)] {
        for &f in list {
            map.entry(f)
                .and_modify(|c: &mut Option<bool>| {
                    if *c != Some(kept) {
                        *c = None;
                    }
                })
                .or_insert(Some(kept));
        }
    }
    map
}

/// The common edges `pairs` that [`sector_conflict`] has to read: all but those where every
/// face's sector is known by formula ([`crate::query::edge::faces_leaving_by_formula`]) and gives the class
/// recorded for the face. Reading an edge in full builds trims, and needs a copy of both bodies
/// to put back afterwards; a cut with a thousand flat or round edges has nothing to ask there.
///
/// # Errors
///
/// A cancellation or a spent work budget. An edge that cannot be read is one to read in full.
fn edges_in_doubt(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    other: &Brep,
    pairs: Vec<(EdgeId, EdgeId)>,
    operation: BooleanOperation,
    faces: &Faces,
) -> Result<Vec<(EdgeId, EdgeId)>> {
    let classes = [
        recorded_classes(&faces.keep, &faces.delete),
        recorded_classes(&faces.other_keep, &faces.other_delete),
    ];
    let mut doubt = Vec::new();
    for pair in pairs {
        match agrees_by_formula(kernels, primary, other, pair, operation, &classes) {
            Ok(true) => {}
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(false) | Err(_) => doubt.push(pair),
        }
    }
    Ok(doubt)
}

/// Whether every classified face at the common edge `edge_id` and its mate `other_edge` lies in a
/// sector of the other body that is known by formula at the edge's middle and gives the class
/// recorded for the face (`classes`, of the first body and of the other).
///
/// # Errors
///
/// The B-rep walks' and those of the evaluations.
fn agrees_by_formula(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    other: &Brep,
    (edge_id, other_edge): (EdgeId, EdgeId),
    operation: BooleanOperation,
    classes: &[BTreeMap<FaceId, Option<bool>>; 2],
) -> Result<bool> {
    let (Some((at, first)), Some((other_at, second))) = (
        crate::query::edge::faces_leaving_by_formula(kernels.primary, primary, edge_id)?,
        crate::query::edge::faces_leaving_by_formula(kernels.other(), other, other_edge)?,
    ) else {
        return Ok(false);
    };
    // the two middles have to be one place for the directions to be compared
    let tolerance = primary.edge(edge_id)?.tolerance + other.edge(other_edge)?.tolerance;
    if !at.closer_than(tolerance, other_at) {
        return Ok(false);
    }
    let [primary_classes, other_classes] = classes;
    for (in_other, source, own, map, opposite, opposite_edge, sectors) in [
        (
            false,
            primary,
            &first,
            primary_classes,
            other,
            other_edge,
            &second,
        ),
        (
            true,
            other,
            &second,
            other_classes,
            primary,
            edge_id,
            &first,
        ),
    ] {
        for leaving in own.iter().step_by(2) {
            if eu::is_shell_edgeuse(source, leaving.edgeuse)? {
                continue;
            }
            let Some(face) = eu::face(source, leaving.edgeuse)? else {
                continue;
            };
            let Some(recorded) = map.get(&face).copied().flatten() else {
                continue;
            };
            let Some(radial) = crate::query::edge::radial_sector_by_formula(
                opposite,
                opposite_edge,
                sectors,
                leaving,
            )?
            else {
                return Ok(false);
            };
            if sector_keep(opposite, radial, operation, in_other)?.is_some_and(|k| k != recorded) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Not upstream (#23570; `docs/booleans.md` §8, "an intersection loop stays open across a
/// cut"): with the intersection loop left open, the first face whose class a radial sector at
/// one of its common edges contradicts. `classify_edge_faces` classifies a face at the first
/// common edge it meets and floods the class over every face reachable without crossing a
/// common edge, which is sound only when the common edges cut the boundary through (§4.1); an
/// open loop does not show they do. Here the sector is read again at every common edge use of
/// a classified face and its class compared with the face's: a sector that gives the other
/// class proposes that the flood set straddles the other operand's boundary. Only a sector the
/// faces' binormals decide at the edge proposes it ([`edge::find_radial_sector_at_edge`]: every
/// candidate's faces at least 10° apart there; a reading stepped off the edge near tangency is
/// not proved, §4.2, §8), and the refusal rests on a point ([`witness`]): a point of the face
/// stepped off the edge, clear of every tolerance band, that the other operand puts on the
/// other side. A sector not found, one through coincident faces, one into a region whose side
/// is undecided, or one without a witness is no evidence. Union, difference and intersection.
/// With the loop closed the same is asked of a point `clear` of the other operand by
/// [`LOST_PIECE_DEPTH`], as the loop can close round one piece of a cut and miss another. All such
/// are given then, for [`wrong_in_result`] to ask the result about.
///
/// # Errors
///
/// The B-rep walks'; unported dependencies and cancellations of the sector reading.
fn sector_conflict(
    kernels: &mut BooleanKernels<'_>,
    mut primary: BrepEdit<'_>,
    mut other: BrepEdit<'_>,
    pairs: &[(EdgeId, EdgeId)],
    operation: BooleanOperation,
    faces: &Faces,
    clear: f64,
    proved: &mut Vec<Misplaced>,
) -> Result<()> {
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
    ) {
        return Ok(());
    }
    let (primary_classes, other_classes) = (
        recorded_classes(&faces.keep, &faces.delete),
        recorded_classes(&faces.other_keep, &faces.other_delete),
    );
    let class_of = |in_other: bool, f: FaceId| -> Option<bool> {
        let map = if in_other {
            &other_classes
        } else {
            &primary_classes
        };
        map.get(&f).copied().flatten()
    };
    for &(edge_id, other_edge) in pairs {
        for in_other in [false, true] {
            let edgeuses = if in_other {
                edge::edgeuses(&other, other_edge, None, None)?
            } else {
                edge::edgeuses(&primary, edge_id, None, None)?
            };
            for &edgeuse in edgeuses.iter().step_by(2) {
                let source: &Brep = if in_other { &other } else { &primary };
                if eu::is_shell_edgeuse(source, edgeuse)? {
                    continue;
                }
                let Some(face) = eu::face(source, edgeuse)? else {
                    continue;
                };
                let Some(recorded) = class_of(in_other, face) else {
                    continue;
                };
                let class = clear_sector_class(
                    kernels,
                    primary.reborrow(),
                    other.reborrow(),
                    operation,
                    in_other,
                    edgeuse,
                    (edge_id, other_edge),
                )?;
                if class.is_none_or(|k| k == recorded) {
                    continue;
                }
                // (the point's readings may write anywhere: both B-reps are saved first)
                let Some(at) = witness(
                    kernels,
                    primary.edit()?,
                    other.edit()?,
                    in_other,
                    face,
                    edgeuse,
                    (edge_id, other_edge),
                    operation,
                    recorded,
                    clear,
                )?
                else {
                    continue;
                };
                // Beside a zero-width slit the nearest wall is two walls that face opposite ways,
                // and the region a point is found in can be that of the wrong one (#33496).
                if clear > 0.0
                    && (borders_slit(&*kernels.primary, &primary, edge_id)?
                        || borders_slit(kernels.other(), &other, other_edge)?)
                {
                    continue;
                }
                let tolerance =
                    primary.edge(edge_id)?.tolerance + other.edge(other_edge)?.tolerance;
                proved.push(Misplaced {
                    conflict: SectorConflict {
                        face,
                        edge: if in_other { other_edge } else { edge_id },
                        in_other,
                    },
                    at,
                    keep: !recorded,
                    tolerance,
                });
                // an open loop is refused by the first; of a closed one's, the result may bear
                // some out and refute others
                if clear <= 0.0 {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// Not upstream (#23570): whether a point of `face` (of the operand `in_other` names), stepped
/// off its common edge at `edgeuse` along the face's binormal, witnesses the other class than
/// the face's recorded one (`recorded`, kept): the point lies on the face itself, clear of its
/// boundary's tolerance band (classified to the face, not to an edge or vertex of it); the
/// other operand classifies it strictly inside a region, not on its boundary; and that region
/// gives the other class. The step is `tau / sin(10 deg)`, `tau` the two mated edges' tolerances
/// summed: the at-edge sector the caller read has every face at least 10 deg from the face, so
/// at that distance the face's point is clear of the other operand's faces at the edge, to
/// first order. The other operand's class counts only where the point is `clear` of its boundary
/// too, and the step is as much longer. A sector reading only proposes where to look; the refusal
/// rests on the point (the edge neighbourhood is a wedge only at a radius above the tolerance:
/// Tilove, Requicha and Voelcker). Tried at the sector's edge points in its order; a step or a classification that
/// fails, or is undecided, is no witness. It runs inside [`open_loop_evidence`], which puts both
/// B-reps back as they were.
///
/// # Errors
///
/// The B-rep walks'; unported dependencies and cancellations of the readings.
#[allow(clippy::too_many_arguments)]
fn witness(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    in_other: bool,
    face: FaceId,
    edgeuse: crate::topology::EdgeuseId,
    (edge_id, other_edge): (EdgeId, EdgeId),
    operation: BooleanOperation,
    recorded: bool,
    clear: f64,
) -> Result<Option<Point3>> {
    use crate::geom::tol::zone_tol3d;
    use crate::intersect::point_class::PointClassification;
    use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
    use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
    let (source_k, opposite_k): (&Kernel, &Kernel) = if in_other {
        (kernels.other(), &*kernels.primary)
    } else {
        (&*kernels.primary, kernels.other())
    };
    let (source, opposite, edge) = if in_other {
        (other, primary, other_edge)
    } else {
        (primary, other, edge_id)
    };
    let mated = if in_other { edge_id } else { other_edge };
    let tau = source.edge(edge)?.tolerance + opposite.edge(mated)?.tolerance;
    let step = tau.max(clear) / det::sin(crate::query::edge::SECTOR_CLEAR_ANGLE);
    if !(step.is_finite() && step > 0.0) {
        return Ok(None);
    }
    let interval = source.edge(edge)?.interval;
    let options = StepOffOptions {
        ok_to_make_uv_trim_curve: false,
        ..StepOffOptions::default()
    };
    let query = BrepQuery::of_brep(opposite);
    for ii in 0u32..10 {
        let t = if ii == 0 { 0.5 } else { f64::from(ii) / 11.0 };
        let on_face = (|| -> Result<Option<Point3>> {
            let Some(q) = ignored(evaluate_binormal_step_off(
                source_k,
                source,
                edgeuse,
                interval.evaluate(t),
                step,
                &options,
            ))?
            else {
                return Ok(None);
            };
            let mut pc = PointClassification::new(zone_tol3d(source_k, tau));
            let at = ignored(point_3d_classify_at(
                source_k,
                source,
                face,
                q.point,
                tau,
                true,
                &mut pc,
                Point3dClassifyOptions::default(),
            ))?
            .flatten();
            Ok((at.is_some() && pc.point_class() == PointClassType::Face).then_some(q.point))
        })();
        let Some(q) = on_face? else {
            continue;
        };
        let Some(located) = ignored(p1::classify_point_unedited(
            opposite_k,
            &query,
            opposite,
            q,
            tau.max(clear),
            true,
        ))?
        else {
            continue;
        };
        if located.point_class() != PointClassType::Region {
            continue;
        }
        let Some(EntityRef::Region(region)) = located.object() else {
            continue;
        };
        let Some(is_void) = decided_void(opposite, region)? else {
            continue;
        };
        if region_keep(operation, in_other, is_void, None).is_some_and(|k| k != recorded) {
            return Ok(Some(q));
        }
    }
    Ok(None)
}

/// Not upstream (#18235): where face `f` of `source` is a strip of a wall of `opposite` that
/// it crosses by a hair past the contact tolerance, its distance from that wall proved within
/// the tolerance ([`strip_witness`], docs/booleans.md §6), the region of `opposite` it lies in:
/// the region of the point just inside that wall, read from the wall's face where the proof names
/// it, else classified with the boundary solve. `None`
/// where `f` is no such strip, or the point finds no region. A band between the two circles two
/// coaxial surfaces of revolution cross in is read the same way (#29896, #34750), and so is
/// a piece of one, split by a wall's own seam circle or by the walls' seams ([`piece_region`],
/// #31836); `common` is the common edges of `source` and of `opposite`.
///
/// # Errors
///
/// Those of [`strip_witness`] and [`piece_region`]; a cancellation or an unported step of the
/// classification.
fn strip_region(
    source_k: &Kernel,
    opposite_k: &Kernel,
    source: &Brep,
    f: FaceId,
    opposite: &mut Brep,
    common: [&[EdgeId]; 2],
) -> Result<Option<RegionId>> {
    let Some(witness) = strip_witness(source_k, source, f, opposite)? else {
        let [own, others] = common;
        let source = Operand {
            brep: source,
            common: own,
        };
        let opposite = Operand {
            brep: opposite,
            common: others,
        };
        return piece_region(source_k, source, f, opposite);
    };
    if witness.region.is_some() {
        return Ok(witness.region);
    }
    let query = BrepQuery::of_brep(opposite);
    let located = ignored(p1::classify_point_unedited(
        opposite_k,
        &query,
        opposite,
        witness.point,
        crate::math::EFF_ZERO,
        true,
    ))?;
    Ok(match located {
        Some(c) if c.point_class() == PointClassType::Region => match c.object() {
            Some(EntityRef::Region(r)) => Some(r),
            _ => None,
        },
        _ => None,
    })
}

/// Whether `s` is a plane, a cone or cylinder, a sphere or a torus: a surface whose distance from
/// another such is smooth and of low order ([`on_boundary_pair_deleted`]).
fn analytic_surface(s: &crate::surface::surface::Surface) -> bool {
    use crate::surface::surface::p2::SurfaceKind;
    matches!(
        s.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// Not upstream: whether face `f` of `source` leaves every one of its edges tangent to a face of
/// `opposite`: a point stepped into it from the middle of each edge (a twentieth of the face's
/// extent) lies on a face of `opposite` whose normal is within
/// [`crate::query::edge::SECTOR_CLEAR_ANGLE`] of the face's. That is how the caps of two balls
/// overlapping by a little more than a face tolerance meet the other ball along their rim, and
/// only such a face is placed by its inside ([`p1::face_inside_region`]) in
/// [`classify_remaining`]: a face whose edges lie on the other body's boundary for another reason
/// (an edge of it shared with a coincident face, a face crossing the other's at an angle) is
/// left to the rest of the classification, as before. `false` where any step, classification,
/// drop or evaluation does not answer.
///
/// # Errors
///
/// A cancellation or an unported step of the classifications and evaluations.
fn touches_tangentially(
    source_k: &Kernel,
    opposite_k: &Kernel,
    query: &BrepQuery<'_>,
    source: &Brep,
    f: FaceId,
    opposite: &mut Brep,
) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    use crate::nurbs::knots::Side;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
    let Some(surface) = source.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    let edges = traverser::face_edges(source, f)?;
    let mut extent = Extent3d::new();
    for &e in &edges {
        let record = source.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            return Ok(false);
        };
        for ii in 0..=8u32 {
            extent.add_point(
                curve.evaluate_point(source_k, record.interval.evaluate(f64::from(ii) / 8.0))?,
            );
        }
    }
    let size = if extent.is_defined() {
        (extent.max() - extent.min()).length()
    } else {
        0.0
    };
    if edges.is_empty() || !(size.is_finite() && size > 0.0) {
        return Ok(false);
    }
    let cos_clear = det::cos(crate::query::edge::SECTOR_CLEAR_ANGLE);
    let options = StepOffOptions {
        ok_to_make_uv_trim_curve: false,
        ..StepOffOptions::default()
    };
    let mut scratch = source.clone_sharing_surface_caches();
    for &e in &edges {
        let Some(edgeuse) = edge::edgeuse_of_face(source, e, Some(f))? else {
            return Ok(false);
        };
        let interval = source.edge(e)?.interval;
        let Some(q) = ignored(evaluate_binormal_step_off(
            source_k,
            &mut scratch,
            edgeuse,
            interval.evaluate(0.5),
            0.05 * size,
            &options,
        ))?
        else {
            return Ok(false);
        };
        let Some(located) = ignored(p1::classify_point_editing_disabled(
            opposite_k,
            query,
            opposite,
            q.point,
            crate::math::EFF_ZERO,
            true,
        ))?
        else {
            return Ok(false);
        };
        let (PointClassType::Face, Some(EntityRef::Face(g))) =
            (located.point_class(), located.object())
        else {
            return Ok(false);
        };
        let Some(other_surface) = opposite.face(g)?.surface.as_ref() else {
            return Ok(false);
        };
        let domain = other_surface.natural_uv_domain_with_nurb(opposite_k)?;
        let Some(drop) = ignored(other_surface.drop_point::<NoObject>(
            opposite_k,
            q.point,
            &domain,
            &DropPointOptions {
                operation: SolverOperation::Normalize,
                ..DropPointOptions::default()
            },
        ))?
        else {
            return Ok(false);
        };
        if !drop.success {
            return Ok(false);
        }
        let Some(normal) = ignored(other_surface.evaluate_normal(
            opposite_k,
            drop.result_uv,
            Side::Left,
            Side::Left,
        ))?
        else {
            return Ok(false);
        };
        let Some(own) = ignored(surface.evaluate_normal(source_k, q.uv, Side::Left, Side::Left))?
        else {
            return Ok(false);
        };
        let along = normal.unitize_or_z().dot(own.unitize_or_z());
        if along.is_nan() || along.abs() < cos_clear {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream: whether face `f` of `source`, which [`classify_remaining`] could not place
/// in a region of `opposite` (every edge point it tried lies on `opposite`'s boundary), lies
/// on a face of `opposite` over its whole extent, the two a coincident pair that `operation`
/// deletes ([`coincident_keep`]). Two balls that overlap by less than the intersection
/// tolerance meet in a lens whose two caps lie within the tolerance of each other everywhere:
/// each cap's one edge, the rim, is on the other ball, and so is every point of it. Read as a
/// coincident pair bounding material on opposite sides, the intersection and the union delete
/// both caps, the intersection leaving nothing (a lens thinner than the tolerance) and the
/// union the two balls joined at the rim; left unclassified, both stayed with no material
/// between them and the result was refused (`ResultBoundsNoMaterial`).
///
/// The face is read over its whole extent: at a 5 × 5 grid of its surface parameters across
/// its UV domain, the middle among them, that lie inside its trims, and at points stepped into
/// it from each edge (a twentieth, three twentieths and three tenths of its extent, at a
/// quarter, half and three quarters along). At least one grid point must lie inside the face.
/// Every sample inside must classify to a face of `opposite` whose normal there is within
/// [`crate::query::edge::SECTOR_CLEAR_ANGLE`] of the face's, read with the face uses pointing
/// the same way, and the pair must read as deleted. The reading fails closed: a step off an
/// edge, a classification, a drop onto the other surface or an evaluation that does not give
/// its answer, a sample in a region, on an edge or a vertex, a normal not parallel, or a pair
/// the operation keeps (keeping one of the two needs the coincidence repair) leaves the face
/// unclassified, as before.
///
/// Only analytic surfaces are read so, the face's and every partner's (a plane, a cone or
/// cylinder, a sphere or a torus): the distance from one to the other is then a smooth
/// function of low order over the face, which no fold or ripple between the samples can
/// take past the tolerance unseen, as a free-form surface's can. A free-form face, or a
/// sample on a free-form face of `opposite`, leaves the face unclassified, as before.
///
/// # Errors
///
/// A cancellation or an unported step of the classifications and evaluations.
fn on_boundary_pair_deleted(
    source_k: &Kernel,
    opposite_k: &Kernel,
    query: &BrepQuery<'_>,
    source: &Brep,
    f: FaceId,
    opposite: &mut Brep,
    operation: BooleanOperation,
) -> Result<bool> {
    use crate::geom::global_solver::SolverOperation;
    use crate::intersect::point_class::PointClassification;
    use crate::math::Point2;
    use crate::nurbs::knots::Side;
    use crate::query::face::p1::{point_3d_classify_at, Point3dClassifyOptions};
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;
    use crate::topology::edgeuse::p2::{evaluate_binormal_step_off, StepOffOptions};
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Intersection | BooleanOperation::Difference
    ) {
        return Ok(false);
    }
    // the face use whose normal is the surface's
    let (fu_a, fu_b) = face::faceuses(source, f)?;
    let mut source_fu = None;
    for fu in [fu_a, fu_b].into_iter().flatten() {
        if eu::faceuse_orientation(source, fu)? == OrientType::Same {
            source_fu = Some(fu);
        }
    }
    let Some(source_fu) = source_fu else {
        return Ok(false);
    };
    let Some(surface) = source.face(f)?.surface.as_ref() else {
        return Ok(false);
    };
    if !analytic_surface(surface) {
        return Ok(false);
    }
    let uv_domain = source.face(f)?.uv_domain;
    let edges = traverser::face_edges(source, f)?;
    // the face's extent, from points along its edges
    let mut extent = Extent3d::new();
    for &e in &edges {
        let record = source.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            return Ok(false);
        };
        for ii in 0..=8u32 {
            let p =
                curve.evaluate_point(source_k, record.interval.evaluate(f64::from(ii) / 8.0))?;
            extent.add_point(p);
        }
    }
    let size = if extent.is_defined() {
        (extent.max() - extent.min()).length()
    } else {
        0.0
    };
    if !(size.is_finite() && size > 0.0) {
        return Ok(false);
    }
    let tau = source.face(f)?.tolerance;
    let mut scratch = source.clone_sharing_surface_caches();
    // the samples: surface parameters on the face, inside its trims
    let mut samples: Vec<Point2> = Vec::new();
    let inside = |scratch: &mut Brep, point: Point3| -> Result<Option<bool>> {
        let mut pc = PointClassification::new(tau);
        Ok(ignored(point_3d_classify_at(
            source_k,
            scratch,
            f,
            point,
            tau,
            true,
            &mut pc,
            Point3dClassifyOptions::default(),
        ))?
        .map(|at| at.is_some() && pc.point_class() == PointClassType::Face))
    };
    let mut on_grid = 0usize;
    for iu in 0..5u32 {
        for iv in 0..5u32 {
            let (fu, fv) = ((f64::from(iu) + 0.5) / 5.0, (f64::from(iv) + 0.5) / 5.0);
            let uv = uv_domain.evaluate(fu, fv);
            let Some(point) = ignored(surface.evaluate_point(source_k, uv))? else {
                return Ok(false);
            };
            match inside(&mut scratch, point)? {
                None => return Ok(false),
                Some(false) => {}
                Some(true) => {
                    on_grid += 1;
                    samples.push(uv);
                }
            }
        }
    }
    if on_grid == 0 {
        return Ok(false);
    }
    let options = StepOffOptions {
        ok_to_make_uv_trim_curve: false,
        ..StepOffOptions::default()
    };
    for &e in &edges {
        let Some(edgeuse) = edge::edgeuse_of_face(source, e, Some(f))? else {
            return Ok(false);
        };
        let interval = source.edge(e)?.interval;
        for t in [0.25, 0.5, 0.75] {
            for fraction in [0.05, 0.15, 0.3] {
                let Some(q) = ignored(evaluate_binormal_step_off(
                    source_k,
                    &mut scratch,
                    edgeuse,
                    interval.evaluate(t),
                    fraction * size,
                    &options,
                ))?
                else {
                    return Ok(false);
                };
                match inside(&mut scratch, q.point)? {
                    None => return Ok(false),
                    Some(false) => {}
                    Some(true) => samples.push(q.uv),
                }
            }
        }
    }
    let cos_clear = det::cos(crate::query::edge::SECTOR_CLEAR_ANGLE);
    let pf_regions = region_pair(source, source_fu)?;
    for uv in samples {
        let Some(point) = ignored(surface.evaluate_point(source_k, uv))? else {
            return Ok(false);
        };
        let Some(source_normal) =
            ignored(surface.evaluate_normal(source_k, uv, Side::Left, Side::Left))?
        else {
            return Ok(false);
        };
        let source_normal = source_normal.unitize_or_z();
        let Some(located) = ignored(p1::classify_point_editing_disabled(
            opposite_k,
            query,
            opposite,
            point,
            crate::math::EFF_ZERO,
            true,
        ))?
        else {
            return Ok(false);
        };
        let (PointClassType::Face, Some(EntityRef::Face(g))) =
            (located.point_class(), located.object())
        else {
            return Ok(false);
        };
        let Some(other_surface) = opposite.face(g)?.surface.as_ref() else {
            return Ok(false);
        };
        if !analytic_surface(other_surface) {
            return Ok(false);
        }
        let domain = other_surface.natural_uv_domain_with_nurb(opposite_k)?;
        let Some(drop) = ignored(other_surface.drop_point::<NoObject>(
            opposite_k,
            point,
            &domain,
            &DropPointOptions {
                operation: SolverOperation::Normalize,
                ..DropPointOptions::default()
            },
        ))?
        else {
            return Ok(false);
        };
        if !drop.success {
            return Ok(false);
        }
        let Some(normal) = ignored(other_surface.evaluate_normal(
            opposite_k,
            drop.result_uv,
            Side::Left,
            Side::Left,
        ))?
        else {
            return Ok(false);
        };
        let along = normal.unitize_or_z().dot(source_normal);
        if along.is_nan() || along.abs() < cos_clear {
            return Ok(false);
        }
        // the face use of `g` whose normal points the way the source face use's does
        let (fu_a, fu_b) = face::faceuses(opposite, g)?;
        let wanted = if along > 0.0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        };
        let mut found = None;
        for fu in [fu_a, fu_b].into_iter().flatten() {
            if eu::faceuse_orientation(opposite, fu)? == wanted {
                found = Some(fu);
            }
        }
        let Some(opposite_fu) = found else {
            return Ok(false);
        };
        let of_regions = region_pair(opposite, opposite_fu)?;
        let first_equal = void(source, pf_regions.0)? == void(opposite, of_regions.0)?;
        let second_equal = void(source, pf_regions.1)? == void(opposite, of_regions.1)?;
        let same_side = first_equal && second_equal;
        let non_solid = first_equal && !second_equal;
        if coincident_keep(operation, same_side, non_solid, None) != Some(false) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn classify_remaining(
    kernels: &BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    state: &mut ManifoldState,
    operation: BooleanOperation,
    marks: (MarkType, MarkType),
    faces: &mut Faces,
) -> Result<[Vec<FaceId>; 2]> {
    let mut candidates: [Vec<FaceId>; 2] = Default::default();
    for (pending, reverse) in candidates.iter_mut().zip([false, true]) {
        let (source, opposite, source_marks, source_k, opposite_k, mark, common) = if reverse {
            (
                &*other,
                &mut *primary,
                &mut state.other_marks,
                kernels.other(),
                &*kernels.primary,
                marks.1,
                [&state.other_edges[..], &state.edges[..]],
            )
        } else {
            (
                &*primary,
                &mut *other,
                &mut state.primary_marks,
                &*kernels.primary,
                kernels.other(),
                marks.0,
                [&state.edges[..], &state.other_edges[..]],
            )
        };
        // The pass only reads `opposite`, so one query (and its cache) serves every face;
        // its geometry owners named by `opposite`'s naming scheme and proven owners.
        let query = BrepQuery::of_brep(opposite);
        // Capture eligibility before this pass floods its traversal marks. A marked
        // face without a list entry can be intentional (e.g. an offset merge),
        // whereas an unmarked component is this pass's responsibility.
        for f in bp::faces(source, None)? {
            if !source_marks.is_marked(source_k, Entity::Face(f), mark) {
                pending.push(f);
            }
        }
        // Faces no edge point placed, which the operation keeps on either side.
        let mut unplaced = Vec::new();
        for &f in pending.iter() {
            if source_marks.is_marked(source_k, Entity::Face(f), mark) {
                continue;
            }
            if !reverse
                && matches!(
                    operation,
                    BooleanOperation::ExclusiveOr
                        | BooleanOperation::Merge
                        | BooleanOperation::PartialMerge
                )
            {
                faces.keep.push(f);
                continue;
            }
            let mut collected = Vec::new();
            if !reverse {
                traverser::collect_faces(
                    source_k,
                    source,
                    source_marks,
                    Some(f),
                    mark,
                    &mut collected,
                    None,
                    None,
                )?;
                if operation == BooleanOperation::ExtractSeparate {
                    faces.primary_sets.push(collected);
                    continue;
                }
            }
            let edges = traverser::face_edges(source, f)?;
            // Not upstream (#18235): a strip of a wall that crosses a parallel wall of
            // `opposite` by a hair past the contact tolerance has its edge points on
            // `opposite`'s boundary, which says nothing of its side; where its distance from
            // that wall is proved within the tolerance it takes the class of the material just
            // inside the wall (`strip_region`), before any edge point is tried.
            let mut region = strip_region(source_k, opposite_k, source, f, opposite, common)?;
            for &edge_id in &edges {
                if region.is_some() {
                    break;
                }
                let e = source.edge(edge_id)?;
                let curve = e
                    .curve
                    .as_ref()
                    .ok_or_else(|| SolidError::boolean(OP, BooleanFailure::EdgeWithoutCurve))?;
                let point = curve.evaluate_point(
                    source_k,
                    e.interval
                        .evaluate(if reverse { 0.456789 } else { 0.45678 }),
                )?;
                // Upstream ignores a failed `Point3DClassify` and tries the next edge.
                // Not upstream (#6472): the boundary solve runs first, so a point on a
                // vertex, edge or face of `opposite` classifies to that entity, not to a
                // region, and the next edge is tried: a point on the other B-rep's boundary
                // says nothing about the side the face lies on, and a ray fired from it
                // along an edge of that boundary (lying in its coplanar faces) can miss its
                // start and report the region beyond.
                let located = ignored(p1::classify_point_unedited(
                    opposite_k,
                    &query,
                    opposite,
                    point,
                    crate::math::EFF_ZERO,
                    true,
                ))?;
                let Some(classification) = located else {
                    continue;
                };
                // The other pass checks PC_REGION; the primary pass only casts
                // GetObject(). These are caller decisions, not query behaviour.
                if reverse && classification.point_class() != PointClassType::Region {
                    continue;
                }
                if let Some(EntityRef::Region(r)) = classification.object() {
                    region = Some(r);
                    break;
                }
            }
            // Not upstream: a face whose every edge point lies on `opposite`'s boundary, and
            // which leaves its edges tangent to a face of `opposite` (`touches_tangentially`),
            // takes the region its inside lies in (`p1::face_inside_region`).
            if region.is_none()
                && touches_tangentially(source_k, opposite_k, &query, source, f, opposite)?
            {
                region = p1::face_inside_region(opposite_k, &query, opposite, source, f)?;
            }
            let Some(region) = region else {
                // Not upstream: a face whose every edge point lies on `opposite`'s boundary
                // and whose inside lies on a face of `opposite` within the tolerance, the two
                // a coincident pair the operation deletes (`on_boundary_pair_deleted`).
                if on_boundary_pair_deleted(
                    source_k, opposite_k, &query, source, f, opposite, operation,
                )? {
                    if reverse {
                        traverser::collect_faces(
                            source_k,
                            source,
                            source_marks,
                            Some(f),
                            mark,
                            &mut collected,
                            None,
                            None,
                        )?;
                        faces.other_delete.extend(collected);
                    } else {
                        faces.delete.extend(collected);
                    }
                } else if reverse
                    && [true, false]
                        .into_iter()
                        .all(|side| region_keep(operation, reverse, side, None) == Some(true))
                {
                    unplaced.push(f);
                }
                continue;
            };
            if reverse {
                traverser::collect_faces(
                    source_k,
                    source,
                    source_marks,
                    Some(f),
                    mark,
                    &mut collected,
                    None,
                    None,
                )?;
                if operation == BooleanOperation::ExtractSeparate {
                    faces.other_sets.push(collected.clone());
                }
            }
            if let Some(keep) = region_keep(operation, reverse, void(opposite, region)? != 0, None)
            {
                match (reverse, keep) {
                    (false, true) => faces.keep.extend(collected),
                    (false, false) => faces.delete.extend(collected),
                    (true, true) => faces.other_keep.extend(collected),
                    (true, false) => faces.other_delete.extend(collected),
                }
            }
        }
        // Not upstream (#24729): a merge or an exclusive-or keeps a face of the other body on
        // either side of the primary, but the faces above were left out without an error: a
        // disc whose one circle edge the primary already holds, where the two edges were not
        // related. Such a face is kept where a point inside it lies in a region of the
        // primary, which then doesn't hold that face. Where that point lies on the primary's
        // boundary the primary may hold the face already, and it is left out as before. This
        // runs last, so a set of faces that another of them placed is kept as before.
        for f in unplaced {
            if source_marks.is_marked(source_k, Entity::Face(f), mark) {
                continue;
            }
            let Some(point) = ignored(face::calculate_an_internal_point_snapshot(
                source_k, source, f,
            ))?
            else {
                continue;
            };
            let located = ignored(p1::classify_point_editing_disabled(
                opposite_k,
                &query,
                opposite,
                point,
                crate::math::EFF_ZERO,
                true,
            ))?;
            if located.is_some_and(|at| at.point_class() == PointClassType::Region) {
                source_marks.mark(source_k, Entity::Face(f), mark);
                faces.other_keep.push(f);
            }
        }
    }
    Ok(candidates)
}

/// Complete only components the remaining-face pass attempted: boundary-only
/// edge samples can leave its flood component marked but undecided. Faces marked
/// by earlier construction/classification stages are deliberately excluded.
/// Differences only: a union or an intersection keeps the earlier passes'
/// selection, where an undecided face of the primary stays and one of the other
/// operand is not copied.
///
/// Of two coincident faces a difference keeps one copy at most ([`coincident_keep`]). A pair no
/// common edge mated is not merged into one face, so with both kept the result has that wall
/// twice. The primary's is the copy that stays, decided here or not, as in
/// [`resolve_tangent_patches`]; the other operand's is made only where the primary's is deleted
/// (tangency-labs/solidcraft#38338: a hole's column less a part whose pin touches the hole's wall).
fn decide_live_faces(
    kernels: &BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    operation: BooleanOperation,
    faces: &mut Faces,
    candidates: &[Vec<FaceId>; 2],
) -> Result<()> {
    if operation != BooleanOperation::Difference {
        return Ok(());
    }
    for (pending, reverse) in candidates.iter().zip([false, true]) {
        // `gone`: the partners that are deleted, for a face of the other operand
        let (source, opposite, source_k, opposite_k, keep, delete, gone) = if reverse {
            (
                &mut *other,
                &mut *primary,
                kernels.other(),
                &*kernels.primary,
                &mut faces.other_keep,
                &mut faces.other_delete,
                Some(&faces.delete),
            )
        } else {
            (
                &mut *primary,
                &mut *other,
                &*kernels.primary,
                kernels.other(),
                &mut faces.keep,
                &mut faces.delete,
                None,
            )
        };
        let pending: Vec<_> = pending
            .iter()
            .copied()
            .filter(|f| !keep.contains(f) && !delete.contains(f))
            .collect();
        if pending.is_empty() {
            continue;
        }
        // Editing-disabled queries may still populate lazy caches. The extra
        // classification must leave the opposite operand, including caches,
        // untouched, even when it supplies no decision.
        opposite.with_rollback_untouched(
            |opposite| {
                let query = BrepQuery::of_brep(opposite);
                for &f in &pending {
                    let Some(point) = ignored(face::calculate_an_internal_point_snapshot(
                        source_k, source, f,
                    ))?
                    else {
                        continue;
                    };
                    let Some(located) = ignored(p1::classify_point_editing_disabled(
                        opposite_k,
                        &query,
                        opposite,
                        point,
                        crate::math::EFF_ZERO,
                        true,
                    ))?
                    else {
                        continue;
                    };
                    let decision = match located.object() {
                        Some(EntityRef::Region(r)) => ignored(decided_void(opposite, r))?
                            .flatten()
                            .and_then(|is_void| region_keep(operation, reverse, is_void, None)),
                        Some(EntityRef::Face(partner)) => {
                            if ignored(p1::faces_coincide(source_k, source, f, opposite, partner))?
                                != Some(true)
                            {
                                continue;
                            }
                            if ignored(
                                crate::boolean::merge::coincident_edges::face_has_back_to_back_sibling(
                                    opposite_k, opposite, partner,
                                ),
                            )? == Some(true)
                            {
                                continue;
                            }
                            // Align the two pairs of region sides by their oriented normals,
                            // then use the same coincident-face truth table as radial sectors.
                            let Some((a, an)) =
                                ignored(interior_face_sides(source_k, source, f, point))?
                            else {
                                continue;
                            };
                            let Some((mut b, bn)) =
                                ignored(interior_face_sides(opposite_k, opposite, partner, point))?
                            else {
                                continue;
                            };
                            // `faces_coincide` expects a pair a radial sector found
                            // coincident, and reads any spline pair as one. Faces that
                            // cross at this point are not one.
                            let along = an.unitize_or_z().dot(bn.unitize_or_z());
                            if along.abs() < det::cos(crate::query::edge::SECTOR_CLEAR_ANGLE) {
                                continue;
                            }
                            if along < 0.0 {
                                b = (b.1, b.0);
                            }
                            let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
                                ignored(decided_void(source, a.0))?.flatten(),
                                ignored(decided_void(source, a.1))?.flatten(),
                                ignored(decided_void(opposite, b.0))?.flatten(),
                                ignored(decided_void(opposite, b.1))?.flatten(),
                            ) else {
                                continue;
                            };
                            let first_equal = a0 == b0;
                            let second_equal = a1 == b1;
                            let keep_copy = coincident_keep(
                                operation,
                                first_equal && second_equal,
                                first_equal && !second_equal,
                                None,
                            );
                            match gone {
                                Some(gone) => keep_copy.map(|k| k && gone.contains(&partner)),
                                None => keep_copy,
                            }
                        }
                        _ => None,
                    };
                    // An inconclusive extra query supplies no decision, just as an
                    // inconclusive edge query did. It is not a new reason to refuse.
                    let Some(decision) = decision else {
                        continue;
                    };
                    if decision {
                        keep.push(f);
                    } else {
                        delete.push(f);
                    }
                }
                Ok(())
            },
            |_| false,
        )?;
    }
    Ok(())
}

fn interior_face_sides(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
) -> Result<((RegionId, RegionId), Vec3)> {
    use crate::intersect::point_class::PointClassification;
    use crate::nurbs::knots::Side;
    let refusal = || {
        SolidError::boolean(
            OP,
            BooleanFailure::Defect {
                stage: BooleanStage::Classify,
                why: "a coincident face has no provable interior normal",
            },
        )
    };
    let mut pc = PointClassification::new(crate::math::EFF_ZERO);
    let uv = b
        .with_rollback_on_write(
            |edit| {
                qf1::point_3d_classify_edit(
                    k,
                    edit,
                    f,
                    point,
                    crate::math::EFF_ZERO,
                    true,
                    &mut pc,
                    qf1::Point3dClassifyOptions::default(),
                )
            },
            |_| false,
        )?
        .ok_or_else(refusal)?;
    if pc.point_class() != PointClassType::Face {
        return Err(refusal());
    }
    let surface = face::surface(b, f)?.ok_or_else(refusal)?;
    let mut normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let fu = face::upward_faceuse(b, f)?.ok_or_else(refusal)?;
    if eu::faceuse_orientation(b, fu)? == OrientType::Opposite {
        normal = -normal;
    }
    Ok((region_pair(b, fu)?, normal))
}

fn unique<T: Copy + Ord>(values: &mut Vec<T>) {
    // SmTArray::RemoveDuplicates retains the LAST occurrence of each entry.
    // Reverse/retain/reverse preserves precisely that order without pointer sort.
    let mut seen = BTreeSet::new();
    values.reverse();
    values.retain(|v| seen.insert(*v));
    values.reverse();
}

fn repair_lists(
    primary: &Brep,
    other: &Brep,
    operation: BooleanOperation,
    faces: &mut Faces,
) -> Result<()> {
    for list in [
        &mut faces.keep,
        &mut faces.delete,
        &mut faces.other_keep,
        &mut faces.other_delete,
    ] {
        unique(list);
    }
    let actual = bp::faces(primary, None)?;
    if actual.len() as i128 - faces.keep.len() as i128 - faces.delete.len() as i128 != 0 {
        let actual_set: BTreeSet<FaceId> = actual.iter().copied().collect();
        faces.keep.retain(|f| actual_set.contains(f));
        faces.delete.retain(|f| actual_set.contains(f));
    }
    // a patch whose partner is gone (a last coincidence repair that changed the topology) has
    // no side to be made on
    faces
        .kept_patches
        .retain(|(_, partner)| actual.contains(partner));
    let actual = bp::faces(other, None)?;
    if operation != BooleanOperation::PartialMerge
        && actual.len() as i128 - faces.other_keep.len() as i128 - faces.other_delete.len() as i128
            != 0
    {
        let actual_set: BTreeSet<FaceId> = actual.into_iter().collect();
        faces.other_keep.retain(|f| actual_set.contains(f));
        faces.other_delete.retain(|f| actual_set.contains(f));
    }
    // Confused/duplicate lists only emit SE_MSG upstream; they do not fail.
    Ok(())
}

fn label(attributes: &mut AttributeStore, keys: &[ObjectKey], attribute_id: u64) -> Result<()> {
    if keys.is_empty() {
        return Ok(());
    }
    let attribute = attributes.insert(Attribute::long(attribute_id, 1, Behavior::Reference))?;
    for &key in keys {
        if attributes.find_attribute(key, attribute_id).is_none() {
            attributes.add_attribute(key, attribute)?;
        }
    }
    Ok(())
}

fn label_classification(
    state: &ManifoldState,
    intersector: &impl ManifoldIntersector,
    faces: &Faces,
    attributes: &mut AttributeStore,
) -> Result<()> {
    let mut intersection: Vec<_> = state
        .intersection_edges
        .iter()
        .map(|&e| intersector.object_key(false, MergeEntity::Edge(e)))
        .collect();
    intersection.extend(
        state
            .intersection_vertices
            .iter()
            .map(|&v| intersector.object_key(false, MergeEntity::Vertex(v))),
    );
    label(attributes, &intersection, ids::BOOLEAN_INTERSECT)?;
    for (other, list, id) in [
        (false, &faces.delete, ids::BOOLEAN_DELETE),
        (false, &faces.keep, ids::BOOLEAN_SAVE),
        (true, &faces.other_delete, ids::BOOLEAN_DELETE),
        (true, &faces.other_keep, ids::BOOLEAN_SAVE),
    ] {
        let keys: Vec<_> = list
            .iter()
            .map(|&f| intersector.object_key(other, MergeEntity::Face(f)))
            .collect();
        label(attributes, &keys, id)?;
    }
    Ok(())
}

fn merge_data(attributes: &AttributeStore, key: ObjectKey) -> Option<&MergeRegionData> {
    attributes
        .find_attribute(key, ids::OTHER_REGION_ID)
        .and_then(|h| attributes.get(h))
        .and_then(Attribute::merge_region_data)
}

fn source_type(b: &Brep, r: RegionId, infinite: bool) -> Result<i64> {
    Ok(if infinite {
        2
    } else {
        i64::from(void(b, r)? != 0)
    })
}

fn remember_split(
    primary: &Brep,
    other: &Brep,
    intersector: &impl ManifoldIntersector,
    attributes: &mut AttributeStore,
    original: RegionId,
    new_face: FaceId,
    other_face: FaceId,
) -> Result<()> {
    let (r1, r2) = region_pair(
        primary,
        linked(
            face::upward_faceuse(primary, new_face)?,
            BooleanStage::Merge,
            "the face made from the other face has no upward face use, though the kernel \
             makes every face with its face uses",
        )?,
    )?;
    let (o1, o2) = region_pair(
        other,
        linked(
            face::upward_faceuse(other, other_face)?,
            BooleanStage::Merge,
            "the other face kept by the Boolean has no upward face use, though the kernel \
             keeps every face with its face uses",
        )?,
    )?;
    let key = |r| intersector.object_key(false, MergeEntity::Region(r));
    // Capture both handles before either AddAttribute, even when r1 == r2.
    let handle1 = attributes.find_attribute(key(r1), ids::OTHER_REGION_ID);
    let handle2 = attributes.find_attribute(key(r2), ids::OTHER_REGION_ID);
    let old_handle = if r1 == original { handle1 } else { handle2 };
    let old_infinite = old_handle
        .and_then(|h| attributes.get(h))
        .and_then(Attribute::merge_region_data)
        .is_some_and(MergeRegionData::has_this_infinite_region)
        || Some(original) == primary.infinite_region();
    let this_infinite = merge_data(attributes, key(r1))
        .is_some_and(MergeRegionData::has_this_infinite_region)
        || merge_data(attributes, key(r2)).is_some_and(MergeRegionData::has_this_infinite_region)
        || Some(r1) == primary.infinite_region()
        || Some(r2) == primary.infinite_region();
    let old_type = source_type(primary, original, old_infinite)?;
    for (r, o, handle) in [(r1, o1, handle1), (r2, o2, handle2)] {
        let other_key = intersector.object_key(true, MergeEntity::Region(o));
        let this_type = source_type(primary, r, this_infinite)?;
        let other_type = source_type(other, o, Some(o) == other.infinite_region())?;
        if let Some(handle) = handle {
            let data = linked(
                attributes
                    .get_mut(handle)
                    .and_then(Attribute::merge_region_data_mut),
                BooleanStage::Merge,
                "the region's merge-region attribute is not in the attribute table with its \
                 data, though the handle was just found by that attribute's id",
            )?;
            let first = linked(
                data.this_region(0),
                BooleanStage::Merge,
                "the region's merge-region attribute records no first region, though the \
                 Boolean makes that attribute with its first region",
            )?;
            // (fork e7ebc8d passes this status on: `SER`)
            data.set_regions(0, first, this_type, other_key, other_type)?;
        } else {
            let h = attributes.insert(Attribute::merge_region(
                key(original),
                old_type,
                other_key,
                other_type,
            ))?;
            attributes.add_attribute(key(r), h)?;
        }
    }
    Ok(())
}

enum OtherRegionSplit {
    /// A newly closed disjoint shell of `other` carved a single-shell bounded interior
    /// region inside `old_region`. Any point previously in `old_region` strictly outside
    /// `interior_bbox` lies in `exterior`.
    ExcludedInterior {
        exterior: RegionId,
        interior_bbox: Extent3d,
    },
    /// General split (touching boundary, nested shell, or multi-region split): fall back
    /// to live classification for any cached seed face in `old_region`.
    Opaque,
}

/// Finds the first face (in `other_keep` order) of each connected component of `other_keep`
/// that has no initially mated edges and borders `other`'s infinite region. Preserves
/// `other_keep`'s exact iteration order (never reorders faces).
fn outer_disjoint_seeds(
    other: &Brep,
    other_keep: &[FaceId],
    initial_mated: &BTreeSet<EdgeId>,
) -> Result<Vec<FaceId>> {
    if other_keep.len() <= 1 {
        return Ok(Vec::new());
    }

    let mut face_edge_lists: Vec<Vec<EdgeId>> = Vec::new();
    let _ = face_edge_lists.try_reserve(other_keep.len());
    let mut edge_to_faces: BTreeMap<EdgeId, Vec<usize>> = BTreeMap::new();
    let mut face_has_mated: Vec<bool> = Vec::new();
    let _ = face_has_mated.try_reserve(other_keep.len());
    for (idx, &f) in other_keep.iter().enumerate() {
        let edges = traverser::face_edges(other, f)?;
        let mut mated = false;
        for &e in &edges {
            if initial_mated.contains(&e) {
                mated = true;
            }
            edge_to_faces.entry(e).or_default().push(idx);
        }
        face_has_mated.push(mated);
        face_edge_lists.push(edges);
    }

    let other_inf = other.infinite_region();
    let mut visited = vec![false; other_keep.len()];
    let mut seeds: Vec<FaceId> = Vec::new();

    for start in 0..other_keep.len() {
        if visited.get(start).copied().unwrap_or(true) {
            continue;
        }
        let mut has_mated = false;
        let mut queue = VecDeque::from([start]);
        if let Some(slot) = visited.get_mut(start) {
            *slot = true;
        }
        while let Some(u) = queue.pop_front() {
            if face_has_mated.get(u).copied().unwrap_or(false) {
                has_mated = true;
            }
            if let Some(edges) = face_edge_lists.get(u) {
                for &e in edges {
                    if let Some(neighbors) = edge_to_faces.get(&e) {
                        for &v in neighbors {
                            if !visited.get(v).copied().unwrap_or(true) {
                                if let Some(slot) = visited.get_mut(v) {
                                    *slot = true;
                                }
                                queue.push_back(v);
                            }
                        }
                    }
                }
            }
        }
        if !has_mated {
            if let Some(&seed_face) = other_keep.get(start) {
                let borders_other_inf = face::upward_faceuse(other, seed_face)?
                    .map(|fu| region_pair(other, fu))
                    .transpose()?
                    .is_some_and(|(o1, o2)| (Some(o1) == other_inf) != (Some(o2) == other_inf));
                if borders_other_inf {
                    seeds.push(seed_face);
                }
            }
        }
    }

    Ok(seeds)
}

fn resolve_preclassified_region(
    mut region: RegionId,
    point: Point3,
    region_splits: &BTreeMap<RegionId, Vec<(usize, OtherRegionSplit)>>,
) -> Option<RegionId> {
    let mut epoch = 0usize;
    loop {
        let Some(list) = region_splits.get(&region) else {
            return Some(region);
        };
        let pos = list.partition_point(|&(ev, _)| ev < epoch);
        let Some(&(ev, ref split)) = list.get(pos) else {
            return Some(region);
        };
        match split {
            OtherRegionSplit::Opaque => return None,
            OtherRegionSplit::ExcludedInterior {
                exterior,
                interior_bbox,
            } => {
                if interior_bbox.contains_point(point, 0.0) {
                    return None;
                }
                region = *exterior;
                epoch = ev + 1;
            }
        }
    }
}

fn classify_other_region_split(
    k: &Kernel,
    primary: &Brep,
    other: &Brep,
    old_region: RegionId,
    new_region: RegionId,
    new_face: FaceId,
    other_face: FaceId,
    copied_faces: &BTreeSet<FaceId>,
) -> Result<OtherRegionSplit> {
    let Some(other_inf) = other.infinite_region() else {
        return Ok(OtherRegionSplit::Opaque);
    };
    let (Some(up_new), Some(up_other)) = (
        face::upward_faceuse(primary, new_face)?,
        face::upward_faceuse(other, other_face)?,
    ) else {
        return Ok(OtherRegionSplit::Opaque);
    };
    let (r1, r2) = region_pair(primary, up_new)?;
    let (o1, o2) = region_pair(other, up_other)?;
    let (r_in, r_out) = if o1 != other_inf && o2 == other_inf {
        (r1, r2)
    } else if o2 != other_inf && o1 == other_inf {
        (r2, r1)
    } else {
        return Ok(OtherRegionSplit::Opaque);
    };
    if !((r_in == old_region && r_out == new_region) || (r_in == new_region && r_out == old_region))
    {
        return Ok(OtherRegionSplit::Opaque);
    }
    let shells = &primary.region(r_in)?.shells;
    if shells.len() != 1 {
        return Ok(OtherRegionSplit::Opaque);
    }
    let Some(&shell_in) = shells.first() else {
        return Ok(OtherRegionSplit::Opaque);
    };
    let shell_rec = primary.shell(shell_in)?;
    if !shell_rec.is_faceuse_shell() {
        return Ok(OtherRegionSplit::Opaque);
    }
    let faceuses = shell_rec.get_faceuses()?;
    if faceuses.is_empty() {
        return Ok(OtherRegionSplit::Opaque);
    }
    let mut interior_bbox = Extent3d::new();
    let mut max_tol = primary.tolerance().max(other.tolerance());
    let mut seen_faces = BTreeSet::new();
    for fu in faceuses {
        let Some(face_id) = eu::faceuse_face(primary, fu)? else {
            return Ok(OtherRegionSplit::Opaque);
        };
        if !copied_faces.contains(&face_id) {
            return Ok(OtherRegionSplit::Opaque);
        }
        if !seen_faces.insert(face_id) {
            continue;
        }
        let mut fbox = qf1::calculate_bounding_box(k, primary, face_id, false)?;
        if let Some(surface) = primary.face(face_id)?.surface.as_ref() {
            if let Some(def) = surface.procedural_definition() {
                let bound = def.bound();
                if bound.is_finite() && bound >= 0.0 {
                    fbox.expand_absolute(bound);
                } else {
                    return Ok(OtherRegionSplit::Opaque);
                }
            } else if surface.net_is_fitted() {
                return Ok(OtherRegionSplit::Opaque);
            }
        } else {
            return Ok(OtherRegionSplit::Opaque);
        }
        let ftol = face::tolerance(primary, face_id)?;
        max_tol = max_tol.max(ftol);
        fbox.expand_absolute(ftol);
        interior_bbox = interior_bbox.union(&fbox);
    }
    if !interior_bbox.is_defined()
        || !interior_bbox.is_bounded()
        || interior_bbox.has_negative_volume()
    {
        return Ok(OtherRegionSplit::Opaque);
    }
    interior_bbox.expand_absolute(4.0 * max_tol);
    Ok(OtherRegionSplit::ExcludedInterior {
        exterior: r_out,
        interior_bbox,
    })
}

fn make_other_faces(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    intersector: &mut impl ManifoldIntersector,
    attributes: &mut AttributeStore,
    operation: BooleanOperation,
    faces: &Faces,
) -> Result<()> {
    const BATCH: usize = 32;
    let (_, mated_other_edges) = intersector.common_edges(primary, other)?;
    let initial_mated: BTreeSet<EdgeId> = mated_other_edges.into_iter().collect();
    let seeds = outer_disjoint_seeds(other, &faces.other_keep, &initial_mated)?;

    // Pre-classify every outermost disjoint seed face once against the unmutated `primary`
    // using a single shared `BrepQuery`, avoiding O(S) full `make_brep_cache` rebuilds.
    // Skip when fewer than 2 disjoint seeds exist (a single seed builds `BrepQuery` once anyway).
    let mut preclassified: BTreeMap<FaceId, (RegionId, Point3)> = BTreeMap::new();
    if seeds.len() >= 2 {
        let query = BrepQuery::of_brep(primary);
        for &seed in &seeds {
            if let Some(fu1) = face::faceuses(other, seed)?.0 {
                if let Some(hit) = p1::classify_unmated_other_face_with_query(
                    kernels.primary,
                    primary,
                    other,
                    fu1,
                    &query,
                )? {
                    preclassified.insert(seed, hit);
                }
            }
        }
    }

    let copies_faces = matches!(
        operation,
        BooleanOperation::Union
            | BooleanOperation::Intersection
            | BooleanOperation::Difference
            | BooleanOperation::PartialMerge
            | BooleanOperation::Merge
            | BooleanOperation::ExclusiveOr
            | BooleanOperation::Slice
    );
    let mut precomputed = crate::boolean::merge::p2::MakeFaceusePrecomputed::default();
    let mut copied_faces: BTreeSet<FaceId> = BTreeSet::new();
    let mut region_splits: BTreeMap<RegionId, Vec<(usize, OtherRegionSplit)>> = BTreeMap::new();
    let mut split_epoch = 0usize;
    let mut all_opaque = false;

    // Bound the lookahead even on a large merge. Move each prepared surface
    // directly into its destination as the serial merge advances.
    for (index, &f) in faces.other_keep.iter().enumerate() {
        if copies_faces && index % BATCH == 0 && !crate::beside::declines(kernels.primary) {
            let end = (index + BATCH).min(faces.other_keep.len());
            if let Some(batch) = faces.other_keep.get(index..end) {
                precomputed = crate::boolean::merge::p2::precompute_other_faces(
                    kernels.primary,
                    other,
                    batch,
                )?;
            }
        }
        let (fu1, fu2) = face::faceuses(other, f)?;
        let [fu1, fu2] = [fu1, fu2].map(|fu| {
            linked(
                fu,
                BooleanStage::Merge,
                "an other face kept by the Boolean has not both of its face uses, though the \
                 kernel keeps every face with a pair",
            )
        });
        let (fu1, fu2) = (fu1?, fu2?);
        let original = if let Some(r) = kept_patch_region(primary, operation, faces, f)? {
            Some(r)
        } else if all_opaque {
            intersector.find_region_of_other_face_with_void(
                kernels.primary,
                primary,
                other,
                fu1,
                other_keep_void(operation),
            )?
        } else if let Some(&(r0, pt)) = preclassified.get(&f) {
            if let Some(r) = resolve_preclassified_region(r0, pt, &region_splits) {
                Some(r)
            } else {
                intersector.find_region_of_other_face_with_void(
                    kernels.primary,
                    primary,
                    other,
                    fu1,
                    other_keep_void(operation),
                )?
            }
        } else {
            intersector.find_region_of_other_face_with_void(
                kernels.primary,
                primary,
                other,
                fu1,
                other_keep_void(operation),
            )?
        };
        let original_void = if let Some(r) = original {
            void(primary, r)?
        } else {
            0
        };
        let regions_before = if preclassified.is_empty() || all_opaque {
            0
        } else {
            bp::regions(primary, None)?.len()
        };
        let made = if copies_faces {
            intersector.make_faceuse_precomputed(
                kernels,
                primary,
                other,
                attributes,
                fu1,
                original,
                Some(&mut precomputed),
            )?
        } else {
            MadeFaceuse::default()
        };
        if !preclassified.is_empty() && !all_opaque {
            copied_faces.extend(made.faces.iter().copied());
            let regions_after = bp::regions(primary, None)?.len();
            let expected_after = regions_before + usize::from(made.new_region.is_some());
            if regions_after != expected_after {
                all_opaque = true;
            } else if let (Some(old_r), Some(new_r)) = (made.old_region, made.new_region) {
                let split = if made.faces.len() == 1 {
                    if let Some(&new_face) = made.faces.first() {
                        classify_other_region_split(
                            kernels.primary,
                            primary,
                            other,
                            old_r,
                            new_r,
                            new_face,
                            f,
                            &copied_faces,
                        )?
                    } else {
                        OtherRegionSplit::Opaque
                    }
                } else {
                    OtherRegionSplit::Opaque
                };
                region_splits
                    .entry(old_r)
                    .or_default()
                    .push((split_epoch, split));
                split_epoch += 1;
            }
        }
        if let (Some(new_region), Some(_)) = (made.new_region, original) {
            let old = linked(
                made.old_region,
                BooleanStage::Merge,
                "the face made from the other face split a region but names no old region, \
                 though making the face reports the region it splits",
            )?;
            if void(primary, new_region)? != original_void || void(primary, old)? != original_void {
                let changed = if void(primary, old)? == original_void {
                    new_region
                } else {
                    old
                };
                let [region1, region2] = [fu1, fu2].map(|fu| {
                    linked(
                        eu::faceuse_region(other, fu)?,
                        BooleanStage::Merge,
                        "a face use of an other face kept by the Boolean lies in no region, \
                         though the kernel keeps every face use's shell in a region",
                    )
                });
                let other_void1 = void(other, region1?)?;
                let other_void2 = void(other, region2?)?;
                if other_void1 != other_void2 || (other_void1 == 1 && other_void2 == 1) {
                    primary.region_mut(changed)?.set_is_void(original_void);
                }
            }
        }
        if made.new_region.is_some() {
            if let Some(&new_face) = made.faces.first() {
                remember_split(
                    primary,
                    other,
                    intersector,
                    attributes,
                    linked(
                        made.old_region,
                        BooleanStage::Merge,
                        "the face made from the other face split a region but names no old \
                         region, though making the face reports the region it splits",
                    )?,
                    new_face,
                    f,
                )?;
            }
        }
    }
    Ok(())
}

fn update_infinite(
    primary: &mut Brep,
    intersector: &impl ManifoldIntersector,
    attributes: &AttributeStore,
) -> Result<bool> {
    let infinite = linked(
        primary.infinite_region(),
        BooleanStage::Classify,
        "the primary B-rep has no infinite region, though the kernel keeps one in every \
         B-rep",
    )?;
    if merge_data(
        attributes,
        intersector.object_key(false, MergeEntity::Region(infinite)),
    )
    .is_none()
    {
        return Ok(true);
    }
    let mut count = 0;
    for r in bp::regions(primary, None)? {
        if merge_data(
            attributes,
            intersector.object_key(false, MergeEntity::Region(r)),
        )
        .is_some_and(|data| data.has_this_infinite_region() && data.has_other_infinite_region())
        {
            primary.set_infinite_region(Some(r));
            count += 1;
        }
    }
    Ok(count <= 1)
}

fn result_solid(operation: BooleanOperation, data: &MergeRegionData, was_solid: bool) -> bool {
    match operation {
        BooleanOperation::Union | BooleanOperation::Merge | BooleanOperation::PartialMerge => {
            data.has_any_solid(3)
        }
        BooleanOperation::Difference | BooleanOperation::Slice => {
            data.has_any_solid(1) && !data.has_any_solid(2)
        }
        BooleanOperation::Intersection => data.has_any_solid(1) && data.has_any_solid(2),
        BooleanOperation::ExclusiveOr => data.has_any_solid(1) != data.has_any_solid(2),
        _ => was_solid,
    }
}

/// What a regularized operation makes both sides of a face it deletes (§4.4 of
/// `docs/booleans.md`): solid for a union, void for an intersection or a difference. Each
/// deletes a face exactly where the result is the same on both sides: a union a face inside
/// the other body or a coincident pair bounding material on opposite sides, an intersection
/// a face outside it or such a pair, a difference a face inside it or a pair bounding
/// material on the same side. `None` for the operations whose deletions are not all one class.
fn deleted_face_sides(operation: BooleanOperation) -> Option<bool> {
    match operation {
        BooleanOperation::Union => Some(true),
        BooleanOperation::Intersection | BooleanOperation::Difference => Some(false),
        _ => None,
    }
}

/// The regions of `primary` on either side of a face in `delete` that joins two of them
/// with no merge data on either, the infinite region aside. A region gets merge data when a
/// face of the other body is copied into it ([`remember_split`]); one whose boundary the
/// other body's faces all lie on gets none, as the void a union fills exactly, so the
/// deletion joins it to its neighbour with nothing to give the joined region its flag.
fn joined_without_data(
    primary: &Brep,
    intersector: &impl ManifoldIntersector,
    attributes: &AttributeStore,
    delete: &[FaceId],
) -> Result<Vec<RegionId>> {
    let infinite = primary.infinite_region();
    let recorded = |r: RegionId| {
        merge_data(
            attributes,
            intersector.object_key(false, MergeEntity::Region(r)),
        )
        .is_some()
    };
    let mut joined = Vec::new();
    for &f in delete {
        let Some(fu) = face::faceuses(primary, f)?.0 else {
            continue;
        };
        let (r1, r2) = region_pair(primary, fu)?;
        if r1 == r2 || infinite == Some(r1) || infinite == Some(r2) || recorded(r1) || recorded(r2)
        {
            continue;
        }
        for r in [r1, r2] {
            if !joined.contains(&r) {
                joined.push(r);
            }
        }
    }
    Ok(joined)
}

/// Every region's enclosing shell first, the region's outer shell that
/// `SmBrep::AssertValid` test 12 takes it to be (the fork's fix, tangency-labs/smlib
/// `abastran/void-shell-check`; WR-265); upstream leaves step 6's order. Step 6 merges
/// regions and appends the merged region's shells after
/// the survivor's own, so when a union seals a void the void's shell can come first;
/// step 8 only swaps void flags. [`bp::set_region_is_void_flags_for_nested_solids`]
/// walks the nesting from the infinite region and makes each nested region's outer
/// shell its list head. It also sets every region's void flag from that nesting, which
/// differs from step 7's flags where those disagree with the nesting.
///
/// A result that touches itself along an edge has its shells put in order too (#38620: a union
/// that sealed a cavity in a notched block listed the cavity's shell first, and the record
/// refused the body), but keeps step 7's flags; where its shells cannot be walked it stays as
/// step 6 left it.
fn put_outer_shells_first(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    operation: BooleanOperation,
) -> Result<()> {
    if !matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
    ) {
        return Ok(());
    }
    let regions = bp::regions(primary, None)?;
    if regions.len() <= 2 || regions.first() != primary.infinite_region().as_ref() {
        return Ok(());
    }
    if crate::topology::brep::p2::is_manifold_solid(primary)? {
        bp::set_region_is_void_flags_for_nested_solids(kernels.primary, primary)?;
    } else if crate::query::api_queries::brep_is_closed_touching_solids(primary)? {
        let before: Vec<_> = regions
            .iter()
            .map(|&r| {
                let region = primary.region(r)?;
                Ok((r, region.is_void(), region.shells.clone()))
            })
            .collect::<Result<_>>()?;
        let ordered = ignored(bp::set_region_is_void_flags_for_nested_solids(
            kernels.primary,
            primary,
        ))?
        .is_some();
        for (r, flag, shells) in before {
            let region = primary.region_mut(r)?;
            region.set_is_void(flag);
            if !ordered {
                region.shells = shells;
            }
        }
    }
    Ok(())
}

/// Regions of `b` that share a face with another distinct solid region of `b` (an internal
/// solid-solid partition, #33520): alternating nesting parity is wrong for those regions.
fn adjacent_solid_regions(
    b: &Brep,
    is_other: bool,
    intersector: &impl ManifoldIntersector,
) -> Result<BTreeSet<ObjectKey>> {
    let mut keys = BTreeSet::new();
    for f in bp::faces(b, None)? {
        let Some(fu) = face::faceuses(b, f)?.0 else {
            continue;
        };
        let (r1, r2) = region_pair(b, fu)?;
        if r1 != r2 && void(b, r1)? == 0 && void(b, r2)? == 0 {
            keys.insert(intersector.object_key(is_other, MergeEntity::Region(r1)));
            keys.insert(intersector.object_key(is_other, MergeEntity::Region(r2)));
        }
    }
    Ok(keys)
}

fn find_and_set_infinite(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    shell: Option<crate::topology::ShellId>,
    void_setting: bp::SetRegionVoidType,
    bounding_box: Option<&Extent3d>,
) -> Result<()> {
    // (the query's geometry owners named by `primary`'s naming scheme and proven owners)
    let query = BrepQuery::of_brep(primary);
    crate::topology::brep::p5::find_and_set_infinite_region(
        kernels.primary,
        primary,
        &query,
        shell,
        void_setting,
        bounding_box,
    )
}

/// `m_pOther->IsSheet()` (`topology.brep_p2`), in the other B-rep's context as
/// [`orient_sheet_surfaces`].
fn is_sheet(kernels: &mut BooleanKernels<'_>, other: &Brep) -> Result<bool> {
    let k = kernels.other.as_deref_mut().unwrap_or(kernels.primary);
    crate::topology::brep::p2::is_sheet(k, other)
}

/// `m_pOther->IsOrientedSheet()` (`topology.brep_p2`), in the other B-rep's context.
fn is_oriented_sheet(kernels: &mut BooleanKernels<'_>, other: &Brep) -> Result<bool> {
    let k = kernels.other.as_deref_mut().unwrap_or(kernels.primary);
    crate::topology::brep::p2::is_oriented_sheet(k, other)
}

/// `m_pOther->OrientSheetSurfaces(face, same)` (`topology.brep_p9`), in the other
/// B-rep's context. Its UV swaps notify on records and attributes local to the call,
/// under the type code and arena index of each entity (`loopuse::notify_ref`, as the
/// slit-loop removal below), and without a context: the boolean holds no notification
/// state for the other B-rep, so its attributes and the context's callbacks see none
/// of these edits (upstream's do). Its note is returned as upstream's status `1`
/// ([`OrientSheetNote::stop_on_note`]), which the merge ignores or passes on as it does
/// any other status of the call.
fn orient_sheet_surfaces(
    kernels: &mut BooleanKernels<'_>,
    other: &mut Brep,
    face: FaceId,
    same: bool,
) -> Result<()> {
    let k = kernels.other.as_deref_mut().unwrap_or(kernels.primary);
    let mut records = crate::topology::topology::NotifyRecords::new();
    let mut attributes = AttributeStore::default();
    let mut env = edge::NotifyEnv {
        records: &mut records,
        attributes: &mut attributes,
        context: None,
        key_of: &crate::topology::loopuse::notify_ref,
    };
    OrientSheetNote::stop_on_note(crate::topology::brep::p9::orient_sheet_surfaces(
        k,
        other,
        Some(face),
        same,
        &mut env,
    ))
}

/// `new SmBrep(dSize, dRatio, pOptContextForStack)` for a component: the B-rep and its
/// infinite void region ([`Brep::new_with_infinite_region`], the topology part of
/// `topology.brep_p3`'s constructor). The kernel is held shared here, so the rest of
/// `SmBrep()` (the context's zone tolerance and the given sizes, and the
/// `SM_NO_CONSTRUCTION` notification) is not applied, the same deviation as
/// `blend::fillet_geom::p1::FilletBrep::new`'s and `primitive::api_primitives`'.
fn new_component_brep(
    _kernel: &Kernel,
    _model_size_estimate: f64,
    _large_small_size_ratio: f64,
    _stack_context: Option<&crate::geom::context::Context>,
) -> Result<Brep> {
    Brep::new_with_infinite_region()
}

/// `m_vTI.m_pBrep->DeleteStaleCaches()` (`topology.brep_p2`): the faces' trimmed-surface
/// caches are held by their Rust callers, not by the B-rep, and the merge holds none, so
/// none is stale.
fn delete_stale_caches(primary: &mut Brep) -> Result<()> {
    crate::topology::brep::p2::delete_stale_caches::<()>(primary, &mut BTreeMap::new())
}

/// A non-separating patch in the outside region (the infinite region on both sides) is
/// removable only when its interior lies in open void after omitting the patch. Imprinting
/// has already split faces at boundary crossings, so this class applies to the whole patch.
/// The exact trimmed-surface query checks the remaining boundary too: an on-face, edge or
/// vertex answer is not proof of void on both sides. No offset is needed. Neither proof
/// reads the patch's surface kind: a cone (#2963) and a plane (#35742) are removed alike.
///
/// Each face of a piece whose material has joined the outside passes here too, so the patch goes
/// only when [`sheets_bounding_nothing`] proved it as well.
fn void_sided_sheet(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let sides = face::face_side_regions(b, f)?;
    let Some(infinite) = b.infinite_region() else {
        return Ok(false);
    };
    if sides != [Some(infinite), Some(infinite)] || void(b, infinite)? != 1 {
        return Ok(false);
    }
    let point = face::calculate_an_internal_point(k, b, f)?;
    let (mut without, map) = crate::topology::brep::p3::brep_copy_mapped(k, b)?;
    let Some(EntityRef::Face(copy)) = map.get_at(Some(EntityRef::Face(f)))? else {
        return Ok(false);
    };
    crate::topology::brep::p5::remove_faces(k, &mut without, true, &[copy])?;
    let query = BrepQuery::of_brep(&without);
    let pc = query.point_3d_classify(k, &mut without, point, 0.0, true)?;
    Ok(pc.point_class() == PointClassType::Region
        && pc.object() == without.infinite_region().map(EntityRef::Region))
}

/// Not upstream (tangency-labs/solidcraft#41755): the solids of `b` that hold no material, each as
/// its region and its faces: one face (the front) and faces folded back on it.
/// Every edge of the front with another face is a fold onto a face that lies on the front's
/// surface within a tenth of the smaller face tolerance ([`edge::folds_onto`]), and no edge of
/// them meets another face. The two sides then cover the same part of that surface, so the solid
/// is nowhere thicker than that: a rod's round end cut by a cylinder a billionth of a millimetre
/// thinner stands out of it in such a lens, 3e-4 wide. The clean-up took the two sides for one
/// face.
///
/// # Errors
///
/// Those of the topology walks, of the trial copy and of the fold test.
fn hairline_solids(k: &Kernel, b: &Brep) -> Result<Vec<(RegionId, Vec<FaceId>)>> {
    let mut solids = BTreeMap::new();
    for r in bp::regions(b, None)? {
        if Some(r) != b.infinite_region() && void(b, r)? == 0 {
            solids.insert(r, BTreeSet::new());
        }
    }
    // the faces of each solid; one with a face that has another solid, or itself, on its far
    // side is no lens
    let mut thick = BTreeSet::new();
    for f in bp::faces(b, None)? {
        let Some(fu) = face::faceuses(b, f)?.0 else {
            continue;
        };
        let (r1, r2) = region_pair(b, fu)?;
        match (solids.contains_key(&r1), solids.contains_key(&r2)) {
            (true, true) => thick.extend([r1, r2]),
            (true, false) => {
                solids.entry(r1).or_default().insert(f);
            }
            (false, true) => {
                solids.entry(r2).or_default().insert(f);
            }
            (false, false) => {}
        }
    }
    let mut trial = None;
    let mut found = Vec::new();
    for (region, faces) in solids {
        k.check_cancelled(OP)?;
        if faces.len() < 2 || thick.contains(&region) {
            continue;
        }
        let Some(folds) = front_and_folds(b, &faces)? else {
            continue;
        };
        let mut thin = true;
        for e in folds {
            // Tried on a copy: the test expands the surfaces it compares, and the next edge of
            // the same faces would be answered by the expanded one. A solid that fails is asked
            // no more, so its copy serves the next solid.
            let copy = match trial.as_mut() {
                Some(copy) => copy,
                None => trial.insert(b.clone_for_trial_keeping_definitions()?),
            };
            if ignored(edge::folds_onto(k, copy, e))? != Some(true) {
                thin = false;
                break;
            }
            trial = None;
        }
        if thin {
            found.push((region, faces.into_iter().collect()));
        }
    }
    Ok(found)
}

/// The edges that join one of `faces`, the whole boundary of a solid, to the others, where every
/// other face has such an edge and each edge of the boundary has two faces, both among `faces`,
/// or one on both its sides; `None` where no face is such a front.
fn front_and_folds(b: &Brep, faces: &BTreeSet<FaceId>) -> Result<Option<Vec<EdgeId>>> {
    // the edges of `f` with another face, and those faces; `None` where the boundary goes on
    // past `faces` or meets itself along an edge
    let around = |f: FaceId| -> Result<Option<(Vec<EdgeId>, BTreeSet<FaceId>)>> {
        let (mut edges, mut beside) = (Vec::new(), BTreeSet::new());
        for e in traverser::face_edges(b, f)? {
            match edge::faces(b, e, None)?.as_slice() {
                [_] => {}
                [f0, f1] if faces.contains(f0) && faces.contains(f1) => {
                    edges.push(e);
                    beside.insert(if *f0 == f { *f1 } else { *f0 });
                }
                _ => return Ok(None),
            }
        }
        Ok(Some((edges, beside)))
    };
    // the front is any face of them or one beside it
    let Some(&any) = faces.first() else {
        return Ok(None);
    };
    let Some((_, beside)) = around(any)? else {
        return Ok(None);
    };
    for front in std::iter::once(any).chain(beside) {
        let Some((edges, beside)) = around(front)? else {
            return Ok(None);
        };
        if beside.len() + 1 != faces.len() {
            continue;
        }
        for &f in &beside {
            if around(f)?.is_none() {
                return Ok(None);
            }
        }
        return Ok(Some(edges));
    }
    Ok(None)
}

/// Not upstream (#35742): a face and whether each side of it lies in material (`None` where the
/// region's flag is undecided), the sides in [`face::face_side_regions`]' order.
type SideMaterials = (FaceId, [Option<bool>; 2]);

/// The [`SideMaterials`] of `b`'s faces.
fn side_materials(b: &Brep) -> Result<Vec<SideMaterials>> {
    let material = |r: Option<RegionId>| -> Result<Option<bool>> {
        Ok(match r {
            Some(r) => decided_void(b, r)?.map(|is_void| !is_void),
            None => None,
        })
    };
    let mut out = Vec::new();
    for f in bp::faces(b, None)? {
        let [one, two] = face::face_side_regions(b, f)?;
        out.push((f, [material(one)?, material(two)?]));
    }
    Ok(out)
}

/// Not upstream (#35742): the faces that stay when `delete` goes and whose two sides both join
/// the outside then: the outside grows from the infinite region across the deleted faces.
fn faces_left_in_the_outside(b: &Brep, delete: &[FaceId]) -> Result<Vec<FaceId>> {
    let Some(infinite) = b.infinite_region() else {
        return Ok(Vec::new());
    };
    let deleted: BTreeSet<FaceId> = delete.iter().copied().collect();
    let mut across: BTreeMap<RegionId, Vec<RegionId>> = BTreeMap::new();
    for &f in &deleted {
        if let [Some(one), Some(two)] = face::face_side_regions(b, f)? {
            across.entry(one).or_default().push(two);
            across.entry(two).or_default().push(one);
        }
    }
    let mut outside = BTreeSet::from([infinite]);
    let mut reached = vec![infinite];
    while let Some(r) = reached.pop() {
        for &next in across.get(&r).into_iter().flatten() {
            if outside.insert(next) {
                reached.push(next);
            }
        }
    }
    let mut left = Vec::new();
    for f in bp::faces(b, None)? {
        if deleted.contains(&f) {
            continue;
        }
        if let [Some(one), Some(two)] = face::face_side_regions(b, f)? {
            if outside.contains(&one) && outside.contains(&two) {
                left.push(f);
            }
        }
    }
    Ok(left)
}

/// Whether the regularized `operation`'s result has material at a point, from whether the point
/// lies in the material of the first and of the second operand (`None` undecided).
fn material_of_result(
    operation: BooleanOperation,
    first: Option<bool>,
    second: Option<bool>,
) -> Option<bool> {
    let both = |one: Option<bool>, two: Option<bool>| match (one, two) {
        (Some(false), _) | (_, Some(false)) => Some(false),
        (Some(true), Some(true)) => Some(true),
        _ => None,
    };
    match operation {
        BooleanOperation::Intersection => both(first, second),
        BooleanOperation::Difference => both(first, second.map(|m| !m)),
        BooleanOperation::Union => both(first.map(|m| !m), second.map(|m| !m)).map(|void| !void),
        _ => None,
    }
}

/// Whether `at` lies in the material of `b`, whose regions `material` tells; `None` on or
/// within `b`'s own tolerance of its boundary, and where that isn't decided.
fn material_at(
    k: &Kernel,
    query: &BrepQuery<'_>,
    b: &mut Brep,
    material: &BTreeMap<RegionId, Option<bool>>,
    at: Point3,
) -> Result<Option<bool>> {
    let pc = p1::classify_point_editing_disabled(k, query, b, at, 0.0, true)?;
    Ok(match (pc.point_class(), pc.object()) {
        (PointClassType::Region, Some(EntityRef::Region(r))) => material.get(&r).copied().flatten(),
        _ => None,
    })
}

/// The points `off` from face `f` of `b` on both its sides: beside one point of its inside when
/// `one`, else beside every point [`face::interior_line_samples`] gives.
fn points_beside(k: &Kernel, b: &mut Brep, f: FaceId, off: f64, one: bool) -> Result<Vec<Point3>> {
    k.check_cancelled(OP)?;
    let on_face = if one {
        vec![face::calculate_an_internal_point(k, b, f)?]
    } else {
        face::interior_line_samples(k, b, f, 0.45)?
    };
    let mut out = Vec::new();
    for p in on_face {
        let (_, normal) = interior_face_sides(k, b, f, p)?;
        let step = normal.unitize_or_z() * off;
        out.extend([p + step, p - step]);
    }
    Ok(out)
}

/// Not upstream (#35742): the operands as they stood before the merge deleted its faces, for
/// [`sheets_bounding_nothing`].
struct Stood {
    /// The first operand with the faces the merge had put in.
    first: Brep,
    /// The second operand.
    second: Brep,
    /// The faces the deletion leaves in the outside ([`faces_left_in_the_outside`]).
    left: BTreeSet<FaceId>,
}

/// Copies of the operands when `delete` leaves faces in the outside, `None` when it leaves none,
/// as in nearly every Boolean.
///
/// # Errors
///
/// Those of the topology walks and the copies.
fn stood_before(primary: &Brep, other: &Brep, delete: &[FaceId]) -> Result<Option<Stood>> {
    let left = faces_left_in_the_outside(primary, delete)?;
    if left.is_empty() {
        return Ok(None);
    }
    Ok(Some(Stood {
        first: primary.clone_for_trial_keeping_definitions()?,
        second: other.clone_for_trial_keeping_definitions()?,
        left: left.into_iter().collect(),
    }))
}

/// Not upstream (#35742): whether the operands themselves prove that none of the faces the
/// deletion leaves in the outside bounds material of the result. The operands are read as they
/// `stood`: the second as it is, the first less the faces the merge has put in (those not in
/// `before`, which holds the first operand's faces with the material on their sides).
///
/// A stray sheet and the faces of a piece whose material has leaked into the outside look the
/// same in the result: the outside on both sides, and open void round each face once it alone
/// is left out. The operands tell them apart. Each face is tested at every point
/// [`face::interior_line_samples`] gives, on both sides, and there the result must be void by
/// the operands' own classes and the operation's truth table.
///
/// The points lie twice the intersection tolerance off the face. A face may stand for one of the
/// other operand up to that tolerance away (a coincident pair), and a point nearer to a boundary
/// than the operand's own tolerance has no class; at twice the distance it is past both. An
/// undecided class proves nothing.
///
/// What is lost of a real piece can only be a crumb: every face it has left is tested, those
/// across its width too, whose points inside it find material or no class. So it is taken for
/// sheets only when it is thinner than twice the tolerance along each face's normal at every
/// point tested. One face that isn't proved therefore keeps them all, and the result is refused
/// for them where it is not a closed solid.
///
/// What stays (`stays`, the result's other faces) must show material by the same test, at one
/// point at least. A result thinner than that all over is a sliver the operands' tolerances leave
/// open, and dropping sheets from it would only make it look closed.
///
/// One point of every face is asked before the many: material at one refutes a leaked piece, and
/// shows that of what stays.
///
/// # Errors
///
/// Those of the copies, the topology walks and the removal of the faces; cancellation.
fn sheets_bounding_nothing(
    kernels: &mut BooleanKernels<'_>,
    stood: Stood,
    before: &[SideMaterials],
    stays: &[FaceId],
    operation: BooleanOperation,
) -> Result<bool> {
    use crate::geom::tol::{brep_zone_tol_3d, xsect_tol_3d_from_zones, SmallTopoType};
    let Stood {
        first: mut faced,
        mut second,
        left,
    } = stood;
    let zone = |k: &Kernel, b: &Brep| brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let off = 2.0
        * xsect_tol_3d_from_zones(
            kernels.primary,
            zone(kernels.primary, &faced),
            zone(kernels.other(), &second),
        );
    let own: BTreeSet<FaceId> = before.iter().map(|&(f, _)| f).collect();
    let put_in: Vec<FaceId> = bp::faces(&faced, None)?
        .into_iter()
        .filter(|f| !own.contains(f))
        .collect();
    let mut first = faced.clone_for_trial_keeping_definitions()?;
    crate::topology::brep::p5::remove_faces(kernels.primary, &mut first, true, &put_in)?;
    // the regions the removal joined again are told by the sides of the operand's own faces
    let mut first_material: BTreeMap<RegionId, Option<bool>> = BTreeMap::new();
    for &(f, sides) in before {
        for (r, material) in face::face_side_regions(&first, f)?.into_iter().zip(sides) {
            if let Some(r) = r {
                let known = first_material.entry(r).or_insert(material);
                if *known != material {
                    *known = None;
                }
            }
        }
    }
    let mut second_material = BTreeMap::new();
    for r in bp::regions(&second, None)? {
        second_material.insert(r, decided_void(&second, r)?.map(|is_void| !is_void));
    }
    let first_query = BrepQuery::of_brep(&first);
    let second_query = BrepQuery::of_brep(&second);
    let mut material_beside = |kernels: &BooleanKernels<'_>, at: Point3| -> Result<Option<bool>> {
        kernels.primary.check_cancelled(OP)?;
        let in_first = material_at(
            kernels.primary,
            &first_query,
            &mut first,
            &first_material,
            at,
        )?;
        let in_second = material_at(
            kernels.other(),
            &second_query,
            &mut second,
            &second_material,
            at,
        )?;
        Ok(material_of_result(operation, in_first, in_second))
    };
    // one point can refute, never prove: with no class there, the many below decide
    for &f in &left {
        let beside = ignored(points_beside(kernels.primary, &mut faced, f, off, true))?;
        for at in beside.into_iter().flatten() {
            if ignored(material_beside(kernels, at))?.flatten() == Some(true) {
                return Ok(false);
            }
        }
    }
    for &f in &left {
        let beside = points_beside(kernels.primary, &mut faced, f, off, false)?;
        if beside.is_empty() {
            return Ok(false);
        }
        for at in beside {
            if material_beside(kernels, at)? != Some(false) {
                return Ok(false);
            }
        }
    }
    for one in [true, false] {
        for &f in stays {
            let beside = ignored(points_beside(kernels.primary, &mut faced, f, off, one))?;
            for at in beside.into_iter().flatten() {
                if ignored(material_beside(kernels, at))?.flatten() == Some(true) {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Not upstream (#35742): whether `b` without the faces `sheets` is closed and every solid of it
/// encloses a positive volume, by the certified enclosure of each (a cavity taken off the solid
/// round it). One sum over all would hide a sliver inside out beside a larger solid. A sliver
/// thinner than the tolerance can come out of the merge inside out, two planes that cross within
/// the tolerance taken in the wrong order along part of it: not closed with its sheets, it would
/// look like a solid without.
///
/// # Errors
///
/// Those of the copy; cancellation.
fn encloses_material_without(k: &mut Kernel, b: &Brep, sheets: &[FaceId]) -> Result<bool> {
    use crate::mass::enclosure::{faces_volume_sign, VolumeSign};
    let mut without = b.clone_for_trial_keeping_definitions()?;
    let removed = crate::topology::brep::p5::remove_faces(k, &mut without, true, sheets);
    if ignored(removed)?.is_none() {
        return Ok(false);
    }
    without.set_editing_enabled(false);
    without.refresh_cached_topology();
    // each solid by itself: a sliver inside out beside a larger solid leaves their sum positive
    let infinite = without.infinite_region();
    let mut solids: BTreeMap<RegionId, BTreeSet<FaceId>> = BTreeMap::new();
    for f in bp::faces(&without, None)? {
        let mut material = Vec::new();
        for r in face::face_side_regions(&without, f)?.into_iter().flatten() {
            if Some(r) != infinite && void(&without, r)? == 0 {
                material.push(r);
            }
        }
        // a sheet left over, or a face inside the material, bounds no solid
        let [solid] = material[..] else {
            return Ok(false);
        };
        solids.entry(solid).or_default().insert(f);
    }
    for bounding in solids.values() {
        let bounding: Vec<FaceId> = bounding.iter().copied().collect();
        let sign = ignored(faces_volume_sign(k, &mut without, &bounding))?;
        if !matches!(sign, Some(VolumeSign::Positive(_))) {
            return Ok(false);
        }
    }
    Ok(!solids.is_empty())
}

/// Not upstream: whether at each edge of `b` with more than two faces, where the radial order is
/// the merge's reading of faces that meet there, the faces read in order round the edge
/// (`edges_read_in_radial_order`, which reads the order alone from the geometry: it needs no
/// naming scheme, which a result of B-reps recording none lacks though it is valid). Such edges
/// are few, so the check costs little.
///
/// # Errors
///
/// Those of the topology walks and of the radial walk.
pub(crate) fn crowded_edges_in_radial_order(k: &mut Kernel, b: &mut Brep) -> Result<bool> {
    let mut crowded = Vec::new();
    for e in bp::edges(b, None)? {
        if edge::faces(b, e, None)?.len() > 2 {
            crowded.push(e);
        }
    }
    Ok(crowded.is_empty()
        || crate::topology::brep::validation::edges_read_in_radial_order(k, b, &crowded)?)
}

/// Not upstream (#35697): a region of a Boolean's result that a declared coincident pair closes
/// by itself ([`coincident_pair_lens`]).
struct PairLens {
    /// The region between the pair's faces.
    region: RegionId,
    /// The one region on the other side of every face that bounds it.
    around: RegionId,
    /// The faces that bound it, all on the pair's two planes.
    faces: Vec<FaceId>,
}

/// Not upstream (#35697): the first region of `b` that the faces of one declared coincident pair
/// close by themselves, a separate piece that is no solid (or a gap that is no void). `pairs`
/// are the z axes of the two planes of each pair of faces the intersection took for one
/// coincident pair and made no edge for where they cross
/// ([`ManifoldIntersector::coincident_strip_normals`]).
///
/// The region is told by its boundary alone: every face with the region on one side lies on a
/// plane with one of the pair's two axes, both axes are among them, and the other side of all of
/// them is one region, solid where this one is void and void where it is solid.
///
/// No part, however small, is bounded so. The boundary of a bounded solid whose faces are planar
/// has face normals that span space: with every normal in the span of two directions `a` and
/// `b`, a line along `a x b` through an inside point would never leave the solid. So a region
/// with such a boundary has no wall across `a x b`: the walls it should have there were less
/// than the tolerance high, and the imprint made each one edge. Its thickness is bounded by those
/// edges too, with no tolerance of this rule's own: each lies on both planes within its
/// tolerance, and the distance from one plane is affine over a face on the other, so it is
/// largest on the face's boundary. The two faces are the one coincident pair the intersection
/// declared, which bounds nothing between them.
///
/// A sliver joined to the body round it (a face of the region on a third plane, or on a curved
/// surface, or two regions on the other side) is part of that body and is not returned, nor is a
/// solid lens when `b` has no other solid region: nothing would be left.
///
/// # Errors
///
/// Those of the topology walks.
fn coincident_pair_lens(b: &Brep, pairs: &[[Vec3; 2]]) -> Result<Option<PairLens>> {
    use crate::surface::surface::{Surface, SurfaceKind};
    if pairs.is_empty() {
        return Ok(None);
    }
    // each face with the axis of its plane (none on another surface) and its two sides
    let mut sides = Vec::new();
    for f in bp::faces(b, None)? {
        let axis = match b.face(f)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Plane(plane)) => Some(plane.position().z_axis()),
            _ => None,
        };
        sides.push((f, axis, face::face_side_regions(b, f)?));
    }
    let infinite = b.infinite_region();
    let regions = bp::regions(b, None)?;
    let mut solids = 0_usize;
    for &r in &regions {
        solids += usize::from(Some(r) != infinite && void(b, r)? == 0);
    }
    // the same direction, either way round: the merge reverses a face, not its plane's axis
    let on = |axis: Vec3, z: Vec3| axis == z || axis == -z;
    for &region in &regions {
        let is_void = void(b, region)?;
        if Some(region) == infinite || (is_void == 0 && solids < 2) {
            continue;
        }
        let bounding: Vec<_> = sides
            .iter()
            .filter(|(_, _, s)| s.contains(&Some(region)))
            .collect();
        let closed_by = |[p, q]: &[Vec3; 2]| {
            let on_plane = |n: Vec3| {
                bounding
                    .iter()
                    .any(|(_, axis, _)| axis.is_some_and(|z| on(n, z)))
            };
            on_plane(*p)
                && on_plane(*q)
                && bounding
                    .iter()
                    .all(|(_, axis, _)| axis.is_some_and(|z| on(*p, z) || on(*q, z)))
        };
        if !pairs.iter().any(closed_by) {
            continue;
        }
        let beyond: BTreeSet<Option<RegionId>> = bounding
            .iter()
            .map(|(_, _, s)| match s {
                [Some(one), other] if *one == region => *other,
                [one, _] => *one,
            })
            .collect();
        let (Some(&Some(around)), 1) = (beyond.first(), beyond.len()) else {
            continue;
        };
        if around == region || !matches!((is_void, void(b, around)?), (0, 1) | (1, 0)) {
            continue;
        }
        return Ok(Some(PairLens {
            region,
            around,
            faces: bounding.iter().map(|(f, _, _)| *f).collect(),
        }));
    }
    Ok(None)
}

/// Not upstream (#35697): deletes every piece of the result that a declared coincident pair
/// closes by itself ([`coincident_pair_lens`]), and leaves the region round it as it was. The
/// merge's rule for a coincident pair (`coincident_keep`) leaves at most one face of it; a pair
/// both of whose faces were kept, each classified without the other, is deleted whole where the
/// two close a piece of their own. One left in the body is refused by the result's check
/// (`api_brep::coincident_strips_kept_once`).
///
/// The regions are read from the faces' order round the edges, so where that order is wrong at
/// an edge of more than two faces ([`crowded_edges_in_radial_order`]) they say nothing and no
/// piece is deleted: the result's check refuses the body for it.
///
/// # Errors
///
/// Those of the topology walks and of the deletion; cancellation.
fn drop_coincident_pair_lenses(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    intersector: &mut impl ManifoldIntersector,
    attributes: &mut AttributeStore,
) -> Result<()> {
    // each turn deletes the faces of one region, so the loop ends with the faces
    while let Some(lens) = coincident_pair_lens(primary, intersector.coincident_strip_normals())? {
        kernels.primary.check_cancelled(OP)?;
        if !crowded_edges_in_radial_order(kernels.primary, primary)? {
            break;
        }
        let flag = void(primary, lens.around)?;
        // no edge of the piece stays behind as a wire
        intersector.delete_faces(kernels, primary, attributes, &lens.faces, Some(&[]))?;
        // the deletion joins the two regions and keeps either
        for r in [lens.around, lens.region] {
            if primary.region(r).is_ok() {
                primary.region_mut(r)?.set_is_void(flag);
            }
        }
    }
    Ok(())
}

// true means imprint-only or imprint/classify: preserve normal topology and exit.
fn editing_stages(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    intersector: &mut impl ManifoldIntersector,
    state: &mut ManifoldState,
    attributes: &mut AttributeStore,
    options: MergeOptions,
    manifold: bool,
    operation: BooleanOperation,
    lock: &MarkLock,
    faces: &mut Faces,
    orig_slots: [u32; 2],
) -> Result<bool> {
    // Mixed solid/sheet booleans deliberately retain lower-dimensional faces.
    // Record the operand contract before selection and deletion change topology.
    let solid_operands = crate::topology::brep::p2::is_manifold_solid(primary)?
        && crate::topology::brep::p2::is_manifold_solid(other)?;
    // Not upstream (#38620): a solid that touches itself along an edge is no sheet either, every
    // face of it bounds material, though its merge never runs as a manifold one.
    let touching_operands = !solid_operands
        && crate::query::api_queries::brep_is_closed_touching_solids(primary)?
        && crate::query::api_queries::brep_is_closed_touching_solids(other)?;
    let primary_adjacent_solids = adjacent_solid_regions(primary, false, intersector)?;
    let other_adjacent_solids = adjacent_solid_regions(other, true, intersector)?;
    let marks = (lock.mark_type1(), lock.mark_type2());
    let mut settled = false;
    for _ in 0..10 {
        for &f in faces.keep.iter().chain(&faces.delete) {
            if let Some(of) = intersector.face_mate(f) {
                intersector.remove_relationship(f, of)?;
            }
        }
        faces.keep.clear();
        faces.other_keep.clear();
        faces.delete.clear();
        faces.other_delete.clear();
        faces.tangent_patches.clear();
        state.overruled = None;
        state.against = Against::default();
        mark_common(
            kernels,
            primary,
            other,
            state,
            intersector,
            lock,
            manifold,
            attributes,
        )?;
        if operation == BooleanOperation::Imprint || options.imprinting {
            return Ok(true);
        }
        if operation == BooleanOperation::PartialMerge {
            for f in bp::faces(other, None)? {
                if intersector.excluded_surface(other, f)? {
                    state
                        .other_marks
                        .mark(kernels.other(), Entity::Face(f), marks.1);
                }
            }
        }
        refresh_common(intersector, primary, other, state)?;
        if matches!(
            operation,
            BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
        ) {
            mark_edges_beside_common(kernels, primary, other, state, marks)?;
        }
        let mut done = true;
        // A snapshot is required: coincidence repair can invalidate the current
        // common-edge lists and forces a new outer iteration before continuing.
        let edge_pairs: Vec<_> = state
            .edges
            .iter()
            .copied()
            .zip(state.other_edges.iter().copied())
            .collect();
        for (e, oe) in edge_pairs {
            state.against = Against::default();
            if !classify_edge_faces(
                kernels,
                primary,
                other,
                attributes,
                state,
                intersector,
                operation,
                marks,
                e,
                oe,
                false,
                faces,
            )? || !classify_edge_faces(
                kernels,
                primary,
                other,
                attributes,
                state,
                intersector,
                operation,
                marks,
                e,
                oe,
                true,
                faces,
            )? {
                done = false;
                break;
            }
        }
        if done {
            settled = true;
            break;
        }
    }
    // Not upstream (#23570): a loop left open across a cut is refused (`open_loop_evidence`), at
    // the end, where the merge would otherwise accept its result: the named refusals that come
    // later in the merge (WR-619's leak) keep priority, and a proved witness on a deleted face
    // refutes an empty result here too instead of returning an empty B-rep as success (#28719;
    // `result_empty` lets ops still give `EmptyRefuted` priority where an operand vertex proves
    // material).
    // Passes that never settled leave the common edges unsure, and give no evidence.
    // A closed loop does not show it either (tangency-labs/solidcraft#39067): where two crossings a
    // hair apart are drawn as one, the loop closes round one piece and the other goes with the
    // wrong side. There only a point clear of the other operand by [`LOST_PIECE_DEPTH`] counts.
    let closed = state.intersection_loop_closed;
    let proofs = if settled {
        let clear = if closed { LOST_PIECE_DEPTH } else { 0.0 };
        open_loop_evidence(kernels, primary, other, state, operation, faces, clear)?
    } else {
        Vec::new()
    };
    let open_loop = if closed {
        None
    } else {
        proofs.first().map(|p| p.conflict)
    };
    resolve_tangent_patches(kernels, state, faces, marks);
    let candidates = classify_remaining(kernels, primary, other, state, operation, marks, faces)?;
    if ((solid_operands && manifold) || touching_operands)
        && !options.cookie_cutter
        && !options.imprint_and_classify_faces
    {
        decide_live_faces(kernels, primary, other, operation, faces, &candidates)?;
    }
    if operation != BooleanOperation::ExtractSeparate {
        repair_lists(primary, other, operation, faces)?;
    }
    if operation == BooleanOperation::ImprintClassify || options.imprint_and_classify_faces {
        label_classification(state, intersector, faces, attributes)?;
        return Ok(true);
    }
    // A difference has no union-leak refusal to give priority to. Once a
    // classified face has a proved witness across the open cut, copying the
    // other faces cannot repair it: it can only try to insert inconsistent
    // radial uses before the deferred refusal below is reached.
    if operation == BooleanOperation::Difference {
        if let Some(conflict) = open_loop {
            return Err(SolidError::boolean(
                OP,
                BooleanFailure::LoopLeftOpenAcrossCut {
                    face: conflict.face,
                    edge: conflict.edge,
                    in_other: conflict.in_other,
                    result_empty: faces.keep.is_empty() && faces.other_keep.is_empty(),
                    misplaced: None,
                },
            ));
        }
    }
    let mut keep_wires = Vec::new();
    if !options.cookie_cutter && operation != BooleanOperation::PartialMerge {
        intersector.process_wires(
            kernels,
            primary,
            other,
            state,
            attributes,
            operation,
            marks.0,
            marks.1,
            &mut keep_wires,
        )?;
    }
    // Keep diagnostic evidence for the existing refusal, while the faces are still present.
    // The remaining merge can still refuse for another reason or produce a valid result.
    let crossing = if !proofs.is_empty()
        || (state.diagnose_empty
            && should_probe_before_delete(
                kernels,
                primary,
                other,
                solid_operands,
                options.cookie_cutter,
                operation,
                faces,
            )) {
        match probe_operands_self_intersection(kernels, primary, other, orig_slots) {
            Ok(crossing) => crossing,
            Err(error) if error.is_cancelled() => return Err(error),
            Err(_) => None,
        }
    } else {
        None
    };
    // #35742: of two solids, what the first one's faces bound, before the other's are put in
    let regularized = solid_operands
        && matches!(
            operation,
            BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
        );
    let before = if regularized {
        side_materials(primary)?
    } else {
        Vec::new()
    };
    if !options.cookie_cutter && operation != BooleanOperation::ExtractSeparate {
        if matches!(
            operation,
            BooleanOperation::Union | BooleanOperation::Difference | BooleanOperation::Intersection
        ) {
            remate_edges_beside(kernels, primary, other, intersector, attributes, faces)?;
        }
        make_other_faces(
            kernels,
            primary,
            other,
            intersector,
            attributes,
            operation,
            faces,
        )?;
    }
    let infinite_current = update_infinite(primary, intersector, attributes)?;
    if operation == BooleanOperation::Intersection {
        let (edges, _) = intersector.common_edges(primary, other)?;
        for e in edges {
            if p1::edge_borders_solid(primary, e)?.is_none() && !keep_wires.contains(&e) {
                keep_wires.push(e);
            }
        }
    }
    // Not upstream (WR-619): a union whose face deletion merges a solid into the outside is
    // refused after post-processing, if the solid side of any deleted face between a solid
    // and the outside no longer lies in a solid region. A leak whose solid's remaining face
    // uses all lie in solid regions is kept, as the region count kept it; no known input
    // records such a leak: coincident-wall joins delete no face between a solid and the
    // outside.
    let leaks = if operation == BooleanOperation::Union {
        solid_leaks(primary, &faces.delete)?
    } else {
        Vec::new()
    };
    // a copy that can't be made gives no proof: what it would have proved stays
    let stood = if regularized {
        ignored(stood_before(primary, other, &faces.delete))?.flatten()
    } else {
        None
    };
    let joined = joined_without_data(primary, intersector, attributes, &faces.delete)?;
    intersector.delete_faces(
        kernels,
        primary,
        attributes,
        &faces.delete,
        Some(&keep_wires),
    )?;
    for r in bp::regions(primary, None)? {
        if let Some(data) = merge_data(
            attributes,
            intersector.object_key(false, MergeEntity::Region(r)),
        ) {
            let solid = result_solid(operation, data, void(primary, r)? == 0);
            primary.region_mut(r)?.set_is_void(i32::from(!solid));
        } else if let (true, Some(solid)) = (joined.contains(&r), deleted_face_sides(operation)) {
            primary.region_mut(r)?.set_is_void(i32::from(!solid));
        }
    }
    if !infinite_current
        || void(
            primary,
            linked(
                primary.infinite_region(),
                BooleanStage::Classify,
                "the primary B-rep has no infinite region, though the kernel keeps one in \
                 every B-rep",
            )?,
        )? == 0
    {
        find_and_set_infinite(
            kernels,
            primary,
            None,
            bp::SetRegionVoidType::InfiniteRegionSwap,
            None,
        )?;
    }
    // Not upstream (tangency-labs/solidcraft#33520): the nesting pass below sets void flags
    // by alternating parity from the infinite region, which flips inner solid regions of a
    // multi-region operand (two adjacent solid regions sharing a face) into voids. Preserve
    // step 7's void flags for untouched primary regions (no merge data, joined to none) and
    // for regions coming from an internal solid-solid partition on either operand.
    let preserved: Vec<(RegionId, i32)> = bp::regions(primary, None)?
        .into_iter()
        .filter(|&r| {
            if primary.infinite_region() == Some(r) {
                return false;
            }
            match merge_data(
                attributes,
                intersector.object_key(false, MergeEntity::Region(r)),
            ) {
                None => !joined.contains(&r),
                Some(data) => {
                    (!primary_adjacent_solids.is_empty()
                        && data
                            .this_regions()
                            .iter()
                            .any(|k| primary_adjacent_solids.contains(k)))
                        || (!other_adjacent_solids.is_empty()
                            && data
                                .other_regions()
                                .iter()
                                .any(|k| other_adjacent_solids.contains(k)))
                }
            }
        })
        .map(|r| Ok((r, void(primary, r)?)))
        .collect::<Result<_>>()?;
    put_outer_shells_first(kernels, primary, operation)?;
    for (r, flag) in preserved {
        primary.region_mut(r)?.set_is_void(flag);
    }
    intersector.propagate_regions(kernels, primary, other, attributes, operation)?;
    if regularized {
        // before the sheets below: until it goes, a piece only a coincident pair closes (#35697)
        // passes for the solid region they need beside them
        drop_coincident_pair_lenses(kernels, primary, intersector, attributes)?;
        // these too: beside a solid that holds no material no volume is proved, and every sheet
        // would stay
        for (region, faces) in hairline_solids(kernels.primary, primary)? {
            // both sides are outside once the faces are gone, whichever region stays
            primary.region_mut(region)?.set_is_void(1);
            intersector.delete_faces(kernels, primary, attributes, &faces, Some(&keep_wires))?;
        }
    }
    // #2963, #35742: remove only an extraneous sheet (the outside region on both sides, proved
    // by an exact classification without it) in an otherwise solid result. Region flags alone
    // are provisional during extrusion and cannot prove this. The faces of a piece that leaked
    // into the outside pass for sheets one by one, so none goes unless the operands proved of
    // every face in the outside that it bounds nothing (`sheets_bounding_nothing`).
    // Asked in the order of their cost: a result with no solid region, or with other faces in the
    // outside than those the deletion was seen to leave there, is not looked at further.
    if let Some(stood) = stood {
        let outside = primary.infinite_region();
        let (mut loose, mut stays) = (Vec::new(), Vec::new());
        for f in bp::faces(primary, None)? {
            if face::face_side_regions(primary, f)? == [outside, outside] {
                loose.push(f);
            } else {
                stays.push(f);
            }
        }
        let seen = stood.left.iter().filter(|&&f| primary.face(f).is_ok());
        let as_seen = seen.count() == loose.len() && loose.iter().all(|f| stood.left.contains(f));
        let solid = bp::regions(primary, None)?
            .into_iter()
            .any(|r| primary.region(r).is_ok_and(|r| r.is_void() == 0));
        if solid
            && as_seen
            && !loose.is_empty()
            && !stays.is_empty()
            && ignored(sheets_bounding_nothing(
                kernels, stood, &before, &stays, operation,
            ))? == Some(true)
        {
            let mut sheets = Vec::new();
            for f in loose {
                if ignored(void_sided_sheet(kernels.primary, primary, f))? == Some(true) {
                    sheets.push(f);
                }
            }
            if !sheets.is_empty() && encloses_material_without(kernels.primary, primary, &sheets)? {
                intersector.delete_faces(
                    kernels,
                    primary,
                    attributes,
                    &sheets,
                    Some(&keep_wires),
                )?;
            }
        }
    }
    if options.boolean_post_process
        && matches!(
            operation,
            BooleanOperation::Union
                | BooleanOperation::Intersection
                | BooleanOperation::Difference
                | BooleanOperation::ExclusiveOr
                | BooleanOperation::Slice
        )
    {
        intersector.post_process(kernels, primary, attributes, state, false)?;
    }
    for leak in &leaks {
        if !leak_stays_solid(primary, leak)? {
            return Err(Failure::new(
                OP,
                BooleanFailure::SolidLeaks {
                    face: leak.face,
                    by_rule: intersector.placed_by_rule(),
                },
            )
            .into_error());
        }
    }
    // With the loop closed the finished result is asked.
    let refuted = if closed && !proofs.is_empty() {
        wrong_in_result(kernels.primary, primary, &proofs)?.map(|p| (p.conflict, Some(p.at)))
    } else {
        open_loop.map(|conflict| (conflict, None))
    };
    if let Some((conflict, misplaced)) = refuted {
        if let Some(crossing) = crossing {
            return Err(SolidError::boolean(OP, crossing));
        }
        return Err(SolidError::boolean(
            OP,
            BooleanFailure::LoopLeftOpenAcrossCut {
                face: conflict.face,
                edge: conflict.edge,
                in_other: conflict.in_other,
                result_empty: primary.face_list().is_empty(),
                misplaced,
            },
        ));
    }
    state.empty_crossing = crossing.filter(|_| primary.face_list().is_empty());
    Ok(false)
}

/// Perform the manifold Boolean using the canonical intersector adapter. The
/// optional caller lock is bound to both operand contexts and remains locked on
/// return; an internally created lock is always released. `manifold` is the
/// existing `m_bManifoldBoolean` flag (this upstream function does not set it).
/// Returns whether `rpResult` was assigned the primary B-rep; `ExtractSeparate`
/// leaves it unassigned and writes the component arrays instead. A supplied lock
/// uses the same context-index convention as these kernels (primary 0, other 1
/// or 0 when shared); it may be initially unbound.
///
/// Ordinary early failures preserve upstream's doing-Boolean flags; temporary
/// editing changes and internally owned mark locks are restored on every return.
/// Imprint exits deliberately leave the other operand editing-enabled, as
/// `SmTemporaryChangeValue::Clear` does in the pinned source.
/// Operand slots are authoritative on **all** exits: a late deferred cache call
/// or inverse-transform error can follow deletion of `other`. `Err` does not
/// promise retained ownership or rollback of topology, records or attributes.
pub fn manifold_boolean(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Option<Brep>,
    other: &mut Option<Brep>,
    intersector: &mut impl ManifoldIntersector,
    state: &mut ManifoldState,
    attributes: &mut AttributeStore,
    options: MergeOptions,
    manifold: bool,
    operation: BooleanOperation,
    caller_lock: Option<&mut MarkLock>,
) -> Result<bool> {
    crate::profile::profile_scope!(kernels.primary, "boolean::manifold_boolean");
    manifold_boolean_transformed(
        kernels,
        primary,
        other,
        intersector,
        state,
        attributes,
        options,
        manifold,
        operation,
        caller_lock,
    )
}

/// The body of [`manifold_boolean`].
fn manifold_boolean_transformed(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Option<Brep>,
    other: &mut Option<Brep>,
    intersector: &mut impl ManifoldIntersector,
    state: &mut ManifoldState,
    attributes: &mut AttributeStore,
    options: MergeOptions,
    manifold: bool,
    operation: BooleanOperation,
    caller_lock: Option<&mut MarkLock>,
) -> Result<bool> {
    let a = operand(primary)?;
    let b = operand(other)?;
    state.empty_crossing = None;
    kernels.primary.check_cancelled(OP)?;
    if let Some(other_kernel) = kernels.other.as_deref() {
        other_kernel.check_cancelled(OP)?;
    }
    // (#22596: each operand's two moves, to the origin and back, leave what the boolean did not
    // change bit for bit as it was, and prove the trims only where the boolean changed an edge)
    let mut kept: [TemporaryMove; 2] = Default::default();
    let transform = p1::temporary_brep_transform(kernels.primary, kernels.other(), a, b)?.apply(
        a,
        b,
        |brep, is_other, xfm, scale, scale_tol| {
            shift_operand(
                kernels,
                intersector,
                attributes,
                &mut kept,
                brep,
                is_other,
                xfm,
                scale,
                scale_tol,
            )
        },
    )?;
    // This outer scope matches sTempXfm's lifetime: every Result exit from the
    // complete operation (including imprint, extraction and deletion) first
    // leaves its mark/edit scopes, then restores only surviving operands.
    let shift_scale = transform.shift_scale();
    let inverse_shift = transform.inverse_placement();
    let mut environment = (kernels, intersector, attributes, kept);
    let outcome = transform.run(
        primary,
        other,
        &mut environment,
        |(kernels, intersector, attributes, _), primary, other| {
            let prev_primary = kernels
                .primary
                .caches
                .origin_shift_scale
                .replace(shift_scale);
            let prev_other = kernels
                .other
                .as_deref()
                .map(|k| k.caches.origin_shift_scale.replace(shift_scale));
            // (#40674) and where that frame's origin lies in the model
            let back = inverse_shift.map_or([0.0; 3], |xfm| xfm.origin().to_array());
            let back_primary = kernels.primary.caches.origin_shift_back.replace(back);
            let back_other = kernels
                .other
                .as_deref()
                .map(|k| k.caches.origin_shift_back.replace(back));
            let out = manifold_boolean_translated(
                kernels,
                primary,
                other,
                *intersector,
                state,
                attributes,
                options,
                manifold,
                operation,
                caller_lock,
            );
            kernels.primary.caches.origin_shift_scale.set(prev_primary);
            if let (Some(k), Some(prev)) = (kernels.other.as_deref(), prev_other) {
                k.caches.origin_shift_scale.set(prev);
            }
            kernels.primary.caches.origin_shift_back.set(back_primary);
            if let (Some(k), Some(back)) = (kernels.other.as_deref(), back_other) {
                k.caches.origin_shift_back.set(back);
            }
            out
        },
        |(kernels, intersector, attributes, kept), brep, is_other, xfm, scale, scale_tol| {
            shift_operand(
                kernels,
                *intersector,
                attributes,
                kept,
                brep,
                is_other,
                xfm,
                scale,
                scale_tol,
            )
        },
    );
    if let Some(crossing) = state.empty_crossing.as_mut() {
        untransform_crossing(crossing, inverse_shift.as_ref());
    }
    match outcome {
        Err(err) => Err(untransform_self_intersection_point(
            err,
            inverse_shift.as_ref(),
        )),
        ok => ok,
    }
}

/// Maps the point of a [`BooleanFailure::OperandSelfIntersects`] error, or of a misplaced piece
/// ([`BooleanFailure::LoopLeftOpenAcrossCut`]), from the temporary shifted frame back to model
/// space when `inverse` is present.
fn untransform_self_intersection_point(
    err: SolidError,
    inverse: Option<&Axis2Placement>,
) -> SolidError {
    let Some(
        crossing @ (BooleanFailure::OperandSelfIntersects { .. }
        | BooleanFailure::LoopLeftOpenAcrossCut {
            misplaced: Some(_), ..
        }),
    ) = err.boolean_failure()
    else {
        return err;
    };
    let mut crossing = *crossing;
    untransform_crossing(&mut crossing, inverse);
    SolidError::boolean(err.operation(), crossing)
}

fn untransform_crossing(crossing: &mut BooleanFailure, inverse: Option<&Axis2Placement>) {
    if let (
        BooleanFailure::OperandSelfIntersects { at, .. }
        | BooleanFailure::LoopLeftOpenAcrossCut {
            misplaced: Some(at),
            ..
        },
        Some(inverse),
    ) = (crossing, inverse)
    {
        *at = inverse.transform_point(*at);
    }
}

/// Whether any region of `b` is not void; one the kernel is unsure of counts as material.
fn holds_material(b: &Brep) -> Result<bool> {
    for r in bp::regions(b, None)? {
        if b.region(r)?.is_void() != 1 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Maximum number of vertices tested when checking whether an about-to-be-empty solid
/// difference/intersection would be refused as `EmptyRefuted`.
const MAX_EMPTY_WITNESS_CHECKS: usize = 256;

/// True when `editing_stages` is already guaranteed to fail on main: either `open_loop` was
/// proved, or `delete_faces` will delete every face of `primary` (with no face of `other`
/// kept) for a solid difference/intersection while a vertex of an operand proves material.
#[allow(clippy::too_many_arguments)]
fn should_probe_before_delete(
    kernels: &BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    solid_operands: bool,
    cookie_cutter: bool,
    operation: BooleanOperation,
    faces: &Faces,
) -> bool {
    if !solid_operands
        || cookie_cutter
        || !matches!(
            operation,
            BooleanOperation::Difference | BooleanOperation::Intersection
        )
        || !faces.other_keep.is_empty()
        || faces.delete.len() < primary.face_list().len()
        || primary.face_list().is_empty()
        || kernels
            .primary
            .cancel_token()
            .is_some_and(crate::kernel::CancelToken::counts_polls)
        || kernels
            .other()
            .cancel_token()
            .is_some_and(crate::kernel::CancelToken::counts_polls)
    {
        return false;
    }
    let delete_set: BTreeSet<FaceId> = faces.delete.iter().copied().collect();
    if !primary.face_list().iter().all(|f| delete_set.contains(f)) {
        return false;
    }
    empty_result_refuted_by_vertex(kernels, primary, other, operation).unwrap_or(false)
}

/// Checks whether a vertex of `primary` (or `other` for intersection) lies strictly on the
/// kept side of the other operand, matching `solidcore-ops`'s `EmptyRefuted` condition.
fn empty_result_refuted_by_vertex(
    kernels: &BooleanKernels<'_>,
    primary: &mut Brep,
    other: &mut Brep,
    operation: BooleanOperation,
) -> Result<bool> {
    let want_solid = operation == BooleanOperation::Intersection;
    if vertex_on_side(kernels.primary, primary, kernels.other(), other, want_solid)? {
        return Ok(true);
    }
    if want_solid {
        return vertex_on_side(kernels.other(), other, kernels.primary, primary, true);
    }
    Ok(false)
}

fn vertex_on_side(
    from_k: &Kernel,
    from: &Brep,
    against_k: &Kernel,
    against: &mut Brep,
    want_solid: bool,
) -> Result<bool> {
    let body_tol = crate::geom::tol::brep_zone_tol_3d(
        from_k,
        from,
        crate::geom::tol::SmallTopoType::NormalSize,
    );
    let query = BrepQuery::of_brep(against);
    for &v in from.vertex_list().iter().take(MAX_EMPTY_WITNESS_CHECKS) {
        against_k.check_cancelled(OP)?;
        let Ok(vd) = from.vertex(v) else {
            continue;
        };
        let tol = if vd.tolerance.is_finite() && vd.tolerance > 0.0 {
            crate::geom::tol::zone_tol3d(from_k, vd.tolerance).max(body_tol)
        } else {
            body_tol
        };
        let located = ignored(against_k.with_held_trim_raise_ref(|k| {
            p1::classify_point_editing_disabled(k, &query, against, vd.point, tol, true)
        }))?;
        if let Some(c) = located {
            if c.point_class() == PointClassType::Region {
                if let Some(EntityRef::Region(r)) = c.object() {
                    let is_void = void(against, r)?;
                    let is_solid = is_void == 0;
                    let is_outside = is_void == 1;
                    if (want_solid && is_solid) || (!want_solid && is_outside) {
                        return Ok(true);
                    }
                }
            }
        }
    }
    Ok(false)
}

/// Runs the bounded non-adjacent face self-intersection probe on `primary` then `other` (with
/// `editing_enabled` temporarily cleared so face trim queries succeed). The scratch copies
/// keep any trim edits made by the query away from the work the merge still has to do.
fn probe_operands_self_intersection(
    kernels: &BooleanKernels<'_>,
    primary: &Brep,
    other: &Brep,
    [primary_orig_slots, other_orig_slots]: [u32; 2],
) -> Result<Option<BooleanFailure>> {
    use crate::query::self_intersection::{
        face_boxes, find_non_adjacent_crossing, SelfIntersectionProbeOptions,
        DEFAULT_MAX_PAIR_TESTS,
    };

    const MAX_FOCUS_BOXES: usize = 64;
    let mut primary = primary.clone_for_trial_keeping_definitions()?;
    let mut other = other.clone_for_trial_keeping_definitions()?;
    primary.set_editing_enabled(false);
    other.set_editing_enabled(false);

    let focus_primary = kernels.other().with_diagnostic_query(|query| {
        face_boxes(query, &other, Some(other_orig_slots), MAX_FOCUS_BOXES)
    })?;
    let focus_other = kernels.primary.with_diagnostic_query(|query| {
        face_boxes(query, &primary, Some(primary_orig_slots), MAX_FOCUS_BOXES)
    })?;
    for (kernel, operand, original_slots, focus, in_other) in [
        (
            &*kernels.primary,
            &mut primary,
            primary_orig_slots,
            focus_primary,
            false,
        ),
        (
            kernels.other(),
            &mut other,
            other_orig_slots,
            focus_other,
            true,
        ),
    ] {
        let options = SelfIntersectionProbeOptions::default()
            .with_max_pair_tests(DEFAULT_MAX_PAIR_TESTS)
            .with_max_face_slot(Some(original_slots))
            .with_focus_boxes(focus);
        if let Some(hit) = kernel
            .with_diagnostic_query(|query| find_non_adjacent_crossing(query, operand, &options))?
        {
            let [face_a, face_b] = hit.faces();
            return Ok(Some(BooleanFailure::OperandSelfIntersects {
                face_a,
                face_b,
                in_other,
                at: hit.point(),
            }));
        }
    }
    Ok(None)
}

/// One move of the temporary scope's operand `brep` (`is_other`): the shift, `Transform(sXfm)`
/// with no scale and scaled tolerances, through [`ManifoldIntersector::shift_brep`] with the
/// operand's `kept` trims (#22596); any other through [`ManifoldIntersector::transform_brep`].
fn shift_operand(
    kernels: &mut BooleanKernels<'_>,
    intersector: &mut (impl ManifoldIntersector + ?Sized),
    attributes: &mut AttributeStore,
    kept: &mut [TemporaryMove; 2],
    brep: &mut Brep,
    is_other: bool,
    xfm: &Axis2Placement,
    scale: Option<Vec3>,
    scale_tol: bool,
) -> Result<()> {
    if scale.is_some() || !scale_tol {
        return intersector
            .transform_brep(kernels, brep, is_other, attributes, xfm, scale, scale_tol);
    }
    let [primary_kept, other_kept] = kept;
    let kept = if is_other { other_kept } else { primary_kept };
    intersector.shift_brep(kernels, brep, is_other, attributes, xfm, kept)
}

/// Not upstream (#35699): `error`, the failure of a merge that left out an edge definition
/// it could not imprint (`dropped`, the imprint's error, which upstream drops: the imprint
/// stopped before its first edit, and the Boolean goes on), with that left-out edge kept as
/// the cause at the root of its chain ([`SolidError::root_cause`]):
/// [`BooleanFailure::IntersectionEdgeLeftOut`], caused by `dropped`. So the refusal names
/// the edge the intersection is missing beside what that led to (an open loop, a sector
/// search that found no face use), as blend's `rooted_in` keeps a classification's error
/// (#19803).
///
/// Only the message changes: every error in the chain keeps its operation, reason, status
/// and site, so whatever reads the error itself (its type in solidcore-ops, the retries
/// that read a bare status, `is_status_answer`) decides as before. The chain's predicates
/// read the new causes too, so they are added only where none can change an answer: both
/// unclassed (`dropped` neither a defect nor a refusal, the new cause of class `failed`),
/// neither a port failure, a stop or a certificate past its budget, and `error` itself
/// neither a port failure nor a stop. Otherwise, or where the root is not a
/// [`SolidError::Failed`] with a cause slot, `error` is returned as it is. A merge that
/// builds is never touched: an edge left out of a result that is right stays left out.
fn rooted_in_left_out_edge(mut error: SolidError, dropped: Option<SolidError>) -> SolidError {
    let Some(dropped) = dropped else {
        return error;
    };
    let stops = |e: &SolidError| {
        std::iter::successors(Some(e), |e| e.cause())
            .any(|c| c.is_cancelled() || c.is_not_certified())
    };
    if dropped.is_port_failure()
        || dropped.is_defect()
        || dropped.is_refusal()
        || stops(&dropped)
        || error.is_port_failure()
        || stops(&error)
    {
        return error;
    }
    let cause = Failure::new(OP, BooleanFailure::IntersectionEdgeLeftOut)
        .caused_by(dropped)
        .into_error();
    let mut slot = &mut error;
    while let SolidError::Failed(failure) = slot {
        if let Some(ref mut inner) = failure.cause {
            slot = inner;
        } else {
            failure.cause = Some(cause);
            break;
        }
    }
    error
}

fn manifold_boolean_translated(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Option<Brep>,
    other: &mut Option<Brep>,
    intersector: &mut impl ManifoldIntersector,
    state: &mut ManifoldState,
    attributes: &mut AttributeStore,
    options: MergeOptions,
    manifold: bool,
    operation: BooleanOperation,
    caller_lock: Option<&mut MarkLock>,
) -> Result<bool> {
    let a = linked(
        primary.as_mut(),
        BooleanStage::Merge,
        "the primary operand is gone after the temporary transform, though the transform \
         hands on the operands checked on entry",
    )?;
    let b = linked(
        other.as_mut(),
        BooleanStage::Merge,
        "the other operand is gone after the temporary transform, though the transform \
         hands on the operands checked on entry",
    )?;
    kernels.primary.check_cancelled(OP)?;
    if let Some(other_kernel) = kernels.other.as_deref() {
        other_kernel.check_cancelled(OP)?;
    }
    if operation == BooleanOperation::Slice {
        if !is_sheet(kernels, b)? {
            return Err(SolidError::boolean(OP, BooleanFailure::SliceNeedsSheet));
        }
        if !is_oriented_sheet(kernels, b)? {
            let first = linked(
                bp::faces(b, None)?.first().copied(),
                BooleanStage::Merge,
                "the sheet to slice with has no face, though a sheet is one only when its \
                 edges are manifold or lamina edges, each of which borders a face",
            )?;
            orient_sheet_surfaces(kernels, b, first, true)?;
        }
    }
    kernels.doing_boolean(true);
    let edit_a = a.editing_enabled();
    let edit_b = b.editing_enabled();
    let orig_slots = [
        u32::try_from(a.faces().slot_count()).unwrap_or(u32::MAX),
        u32::try_from(b.faces().slot_count()).unwrap_or(u32::MAX),
    ];
    a.set_editing_enabled(true);
    b.set_editing_enabled(true);
    let mut local_lock = MarkLock::unbound();
    let caller_owned = caller_lock.is_some();
    let lock = caller_lock.unwrap_or(&mut local_lock);
    let second = usize::from(kernels.other.is_some());
    // Intersections precede binding the classification mark lock upstream.
    let intersect = intersector
        .intersect_insert_relate(kernels, a, b, attributes)
        .and_then(|()| {
            state.intersection_edges.extend(intersector.mapped_edges()?);
            state
                .intersection_vertices
                .extend(intersector.mapped_vertices()?);
            Ok(())
        });
    if let Err(error) = intersect {
        a.set_editing_enabled(edit_a);
        b.set_editing_enabled(edit_b);
        return Err(rooted_in_left_out_edge(
            error,
            intersector.take_dropped_definition(),
        ));
    }
    let bind = kernels.mark_action(|contexts| lock.set_context_pair(contexts, 0, second));
    if let Err(error) = bind {
        a.set_editing_enabled(edit_a);
        b.set_editing_enabled(edit_b);
        return Err(error);
    }
    let mut faces = Faces::default();
    let result = editing_stages(
        kernels,
        a,
        b,
        intersector,
        state,
        attributes,
        options,
        manifold,
        operation,
        lock,
        &mut faces,
        orig_slots,
    );
    let left_out = intersector.take_dropped_definition();
    let result = result.map_err(|error| rooted_in_left_out_edge(error, left_out));
    if matches!(result, Ok(true)) {
        // Clear() disables restoring the other's editing flag. Deletion and
        // context resets happen while the primary is still editing-enabled,
        // before the native stack guards leave scope.
        if (operation == BooleanOperation::Imprint || options.imprinting)
            && !options.keep_other_brep
        {
            *other = None;
        }
        kernels.doing_boolean(false);
        let released = if caller_owned {
            Ok(())
        } else {
            kernels.mark_action(|contexts| lock.release(contexts))
        };
        linked(
            primary.as_mut(),
            BooleanStage::Merge,
            "the primary operand is gone after the Boolean, though the Boolean drops only the \
             other operand",
        )?
        .set_editing_enabled(edit_a);
        released?;
        return Ok(true);
    }
    // The local mark lock belongs to the editing scope. It is destroyed
    // before the earlier-declared editing guards; extraction follows both.
    let released = if caller_owned {
        Ok(())
    } else {
        kernels.mark_action(|contexts| lock.release(contexts))
    };
    a.set_editing_enabled(edit_a);
    b.set_editing_enabled(edit_b);
    released?;
    result.map_err(|error| open_loop_failure(error, state, operation))?;
    if operation == BooleanOperation::ExtractSeparate {
        for (source, reverse, sets, components) in [
            (
                linked(
                    primary.as_mut(),
                    BooleanStage::Merge,
                    "the primary operand is gone after the extraction, though the Boolean \
                     drops only the other operand",
                )?,
                false,
                &faces.primary_sets,
                &mut state.primary_components,
            ),
            (
                linked(
                    other.as_mut(),
                    BooleanStage::Merge,
                    "the other operand is gone after the extraction, though the Boolean drops \
                     it only on the path that returned before",
                )?,
                true,
                &faces.other_sets,
                &mut state.other_components,
            ),
        ] {
            for set in sets {
                let mut component = new_component_brep(
                    if reverse {
                        kernels.other()
                    } else {
                        kernels.primary
                    },
                    crate::geom::tol::USE_DEFAULT,
                    crate::geom::tol::USE_DEFAULT,
                    None,
                )?;
                // Native defaults: new_faces=NULL, use_merge=TRUE, merge_object=NULL.
                intersector.copy_component_faces(
                    kernels,
                    source,
                    reverse,
                    set,
                    &mut component,
                    attributes,
                )?;
                components.push(component);
            }
        }
        if !options.keep_other_brep {
            *primary = None;
        }
    }
    // Not upstream (tangency-labs/solidcore#746, WR-360): a volumetric Boolean's result
    // loses the zero-area inner loops a contact curve inside a face left, and the shells
    // joined only through them are split (the fork's `RemoveSlitLoopsWhereSolidsTouch`
    // before `rpResult = m_vTI.m_pBrep`). The destroyed edge uses notify on call-local
    // records under their type code and arena index.
    if matches!(
        operation,
        BooleanOperation::Union | BooleanOperation::Intersection | BooleanOperation::Difference
    ) {
        if let Some(a) = primary.as_mut() {
            let editing = a.editing_enabled();
            a.set_editing_enabled(true);
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut env = edge::NotifyEnv {
                records: &mut records,
                attributes: &mut *attributes,
                context: None,
                key_of: &crate::topology::loopuse::notify_ref,
            };
            let removed = crate::topology::brep::p3::remove_slit_loops_where_solids_touch(
                &mut *kernels.primary,
                a,
                &mut env,
            );
            let removed = removed.and_then(|_| {
                // Not upstream (#16640): the faces of no area between edges that coincide
                // to within tolerance go too.
                crate::topology::brep::p3::collapse_zero_area_two_edge_faces(
                    &mut *kernels.primary,
                    a,
                    &mut env,
                )
            });
            a.set_editing_enabled(editing);
            removed?;
        }
    }
    finish_boolean(
        kernels,
        primary,
        other,
        options,
        operation,
        delete_stale_caches,
    )
}

// SmMerge.cpp:5059–5097 deletes other BEFORE the ignored cache status. An
// Unported cache call (or later inverse-transform failure) can therefore follow
// consumption. Keep that boundary explicit: callers must inspect the operand
// slots on every exit, not infer ownership from Result::is_ok().
fn finish_boolean(
    kernels: &mut BooleanKernels<'_>,
    primary: &mut Option<Brep>,
    other: &mut Option<Brep>,
    options: MergeOptions,
    operation: BooleanOperation,
    delete_caches: impl FnOnce(&mut Brep) -> Result<()>,
) -> Result<bool> {
    if operation != BooleanOperation::PartialMerge && !options.keep_other_brep {
        *other = None;
    }
    if let Some(a) = primary.as_mut() {
        delete_caches(a)?;
    }
    kernels.doing_boolean(false);
    Ok(operation != BooleanOperation::ExtractSeparate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #40977: a check of a merge that reads both B-reps leaves them as it found them, with no
    /// surface cache, whether it wrote to one or not. The merge goes on with caches made anew: with
    /// the ones from before the check a shell that builds was refused.
    #[test]
    fn a_check_leaves_no_cache_and_no_write_behind() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let caches = |b: &Brep| {
            let surfaces = b.faces().iter().filter_map(|(_, f)| f.surface.as_ref());
            surfaces.filter(|s| s.has_trim_cache()).count()
        };
        let value = |b: &Brep| format!("{:?}", b.snapshot().unwrap());
        for writes in [false, true] {
            let mut block = || {
                let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
                for (_, f) in b.faces().iter() {
                    f.surface
                        .as_ref()
                        .unwrap()
                        .attach_trim_cache(|_| ())
                        .unwrap();
                }
                b
            };
            let (mut one, mut two) = (block(), block());
            let before = (value(&one), value(&two));
            assert_eq!((caches(&one), caches(&two)), (6, 6));
            let seen = leaving_nothing(&mut one, &mut two, |one, mut two| {
                if writes {
                    let f = bp::faces(&two, None)?[0];
                    two.edit()?.face_mut(f)?.tolerance = 0.5;
                }
                Ok((caches(&one), two.wrote()))
            });
            assert_eq!(seen.unwrap(), (6, writes));
            assert_eq!((caches(&one), caches(&two)), (0, 0), "writes: {writes}");
            assert!((value(&one), value(&two)) == before, "writes: {writes}");
        }
    }

    #[test]
    fn boolean_live_faces_receive_decisions_on_both_operands() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut outer = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut inner = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 2.0, 2.0, 2.0).unwrap();
        let kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let candidates = [
            bp::faces(&outer, None).unwrap(),
            bp::faces(&inner, None).unwrap(),
        ];
        let mut faces = Faces::default();
        decide_live_faces(
            &kernels,
            &mut outer,
            &mut inner,
            BooleanOperation::Difference,
            &mut faces,
            &candidates,
        )
        .unwrap();
        assert_eq!(faces.keep.len(), outer.face_list().len());
        assert_eq!(faces.other_keep.len(), inner.face_list().len());
        assert!(faces.delete.is_empty());
        assert!(faces.other_delete.is_empty());
        // A second completion pass preserves every existing decision.
        let before = (faces.keep.clone(), faces.other_keep.clone());
        decide_live_faces(
            &kernels,
            &mut outer,
            &mut inner,
            BooleanOperation::Difference,
            &mut faces,
            &candidates,
        )
        .unwrap();
        assert_eq!((faces.keep, faces.other_keep), before);
    }

    /// #38338: two boxes that share a face, both faces undecided. Cut from each other they face
    /// opposite ways, so the difference keeps one copy: the primary's, whether it was decided or
    /// left undecided (it then stays), and the other's only where the primary's is deleted. With
    /// both kept the wall would be there twice. Two that face the same way both go.
    #[test]
    fn a_coincident_pair_left_undecided_keeps_one_copy() {
        use crate::primitive::api_primitives::create_box;
        // the face of `b` in the plane x = 10
        let at_ten = |k: &Kernel, b: &Brep| -> FaceId {
            let faces = bp::faces(b, None).unwrap();
            let on = |f: &FaceId| {
                let points = face_boundary_points(k, b, *f).unwrap();
                points.iter().all(|p| (p.x - 10.0).abs() < 1e-9)
            };
            faces.into_iter().find(on).unwrap()
        };
        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut beside = create_box(&mut k, Point3::new(10.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let mut inside = create_box(&mut k, Point3::new(5.0, 0.0, 0.0), 5.0, 10.0, 10.0).unwrap();
        let (fa, fb, fi) = (at_ten(&k, &a), at_ten(&k, &beside), at_ten(&k, &inside));
        let kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let mut decided = |other: &mut Brep, candidates: [Vec<FaceId>; 2], mut faces: Faces| {
            decide_live_faces(
                &kernels,
                &mut a,
                other,
                BooleanOperation::Difference,
                &mut faces,
                &candidates,
            )
            .unwrap();
            faces
        };

        let both = decided(&mut beside, [vec![fa], vec![fb]], Faces::default());
        assert_eq!(both.keep, vec![fa]);
        assert!(both.delete.is_empty() && both.other_keep.is_empty());
        assert_eq!(both.other_delete, vec![fb]);

        let left = decided(&mut beside, [Vec::new(), vec![fb]], Faces::default());
        assert!(left.keep.is_empty() && left.other_keep.is_empty());
        assert_eq!(left.other_delete, vec![fb]);

        let deleted = Faces {
            delete: vec![fa],
            ..Faces::default()
        };
        let made = decided(&mut beside, [vec![fa], vec![fb]], deleted);
        assert_eq!((made.delete, made.other_keep), (vec![fa], vec![fb]));
        assert!(made.keep.is_empty() && made.other_delete.is_empty());

        let same = decided(&mut inside, [vec![fa], vec![fi]], Faces::default());
        assert!(same.keep.is_empty() && same.other_keep.is_empty());
        assert_eq!((same.delete, same.other_delete), (vec![fa], vec![fi]));
    }

    #[test]
    fn live_face_completion_only_visits_candidates_and_preserves_inconclusive_faces() {
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut outer = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut inner = create_box(&mut k, Point3::new(2.0, 2.0, 2.0), 2.0, 2.0, 2.0).unwrap();
        let selected = outer.face_list()[0];
        let inconclusive = outer.face_list()[1];
        // A face whose interior cannot be computed supplies no additional proof.
        outer.face_mut(inconclusive).unwrap().surface = None;
        let kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let candidates = [vec![selected, inconclusive], Vec::new()];
        let mut faces = Faces::default();
        decide_live_faces(
            &kernels,
            &mut outer,
            &mut inner,
            BooleanOperation::Difference,
            &mut faces,
            &candidates,
        )
        .unwrap();
        assert_eq!(faces.keep, vec![selected]);
        assert!(faces.delete.is_empty());
        assert!(faces.other_keep.is_empty());
        assert!(faces.other_delete.is_empty());
        // Construction merges keep their existing policy, even with candidates.
        let mut construction = Faces::default();
        for operation in [
            BooleanOperation::Union,
            BooleanOperation::Intersection,
            BooleanOperation::Merge,
            BooleanOperation::PartialMerge,
            BooleanOperation::Slice,
            BooleanOperation::ExclusiveOr,
        ] {
            decide_live_faces(
                &kernels,
                &mut outer,
                &mut inner,
                operation,
                &mut construction,
                &candidates,
            )
            .unwrap();
        }
        assert!(construction.keep.is_empty());
        assert!(construction.delete.is_empty());
        assert!(construction.other_keep.is_empty());
        assert!(construction.other_delete.is_empty());
    }

    /// Runs `classify_remaining` on one cap of a cylinder (radius `r`, height `h`, on `frame`)
    /// as the other body, against the same cylinder's wall, with its two caps where
    /// `with_caps`. The bodies' edges are not related to each other. Returns the cap and the
    /// other body's keep and delete lists.
    fn a_cap_against_the_wall_it_closes(
        (frame, r, h): (&Axis2Placement, f64, f64),
        with_caps: bool,
        operation: BooleanOperation,
    ) -> (FaceId, Vec<FaceId>, Vec<FaceId>) {
        use crate::primitive::api_primitives::create_cylinder_on;
        use crate::surface::surface::p2::SurfaceKind;
        let cylinder = |k: &mut Kernel| {
            let b = create_cylinder_on(k, frame, r, h).unwrap();
            let (caps, walls): (Vec<_>, Vec<_>) =
                bp::faces(&b, None).unwrap().into_iter().partition(|&f| {
                    let surface = b.face(f).unwrap().surface.as_ref().unwrap();
                    matches!(surface.kind(), SurfaceKind::Plane(_))
                });
            assert_eq!((caps.len(), walls.len()), (2, 1));
            (b, caps, walls)
        };
        let remove = |k: &mut Kernel, b: &mut Brep, faces: &[FaceId]| {
            b.set_editing_enabled(true);
            crate::topology::brep::p5::remove_faces(k, b, true, faces).unwrap();
        };
        let (mut first, mut second) = (Kernel::default(), Kernel::default());
        let (mut primary, caps, _) = cylinder(&mut first);
        if !with_caps {
            remove(&mut first, &mut primary, &caps);
        }
        let (mut other, caps, walls) = cylinder(&mut second);
        remove(&mut second, &mut other, &[walls[0], caps[1]]);
        let mut kernels = BooleanKernels {
            primary: &mut first,
            other: Some(&mut second),
        };
        let mut lock = kernels
            .mark_action(|contexts| MarkLock::new_pair(contexts, 0, 1))
            .unwrap();
        kernels
            .mark_action(|contexts| lock.new_mark(contexts))
            .unwrap();
        let marks = (lock.mark_type1(), lock.mark_type2());
        let mut faces = Faces::default();
        classify_remaining(
            &kernels,
            &mut primary,
            &mut other,
            &mut ManifoldState::default(),
            operation,
            marks,
            &mut faces,
        )
        .unwrap();
        kernels
            .mark_action(|contexts| lock.release(contexts))
            .unwrap();
        // these operations keep every face of the primary
        assert_eq!(faces.keep, bp::faces(&primary, None).unwrap());
        (caps[0], faces.other_keep, faces.other_delete)
    }

    /// #24729: a merge or an exclusive-or keeps a face of the other body on either side of the
    /// primary. A disc whose one circle edge the primary's wall already holds has no edge point
    /// in a region of the primary, and was on neither list: the result lacked it without an
    /// error. Where the primary holds the disc itself, it still isn't added a second time.
    #[test]
    fn a_disc_whose_one_edge_the_primary_holds_is_kept() {
        let (s, c) = det::sin_cos(0.6131);
        let level = |origin| Axis2Placement::new(origin, Vec3::X, Vec3::Y);
        let tilted = Axis2Placement::new(
            Vec3::new(-7.0, 12.0, 3.0),
            Vec3::new(c, s, 0.0),
            Vec3::new(-s * s, c * s, c),
        );
        let hair = Axis2Placement::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(0.0, det::cos(1e-7), det::sin(1e-7)),
        );
        for (frame, r, h) in [
            (level(Vec3::ZERO), 2.2, 10.0),
            (level(Vec3::new(1e4, -2e4, 3e4)), 2.2, 10.0),
            (level(Vec3::ZERO), 2200.0, 10_000.0),
            (level(Vec3::ZERO), 0.022, 0.1),
            (tilted, 2.2, 10.0),
            (hair, 2.2, 10.0),
        ] {
            for operation in [
                BooleanOperation::Merge,
                BooleanOperation::PartialMerge,
                BooleanOperation::ExclusiveOr,
            ] {
                let part = (&frame, r, h);
                let (cap, keep, delete) = a_cap_against_the_wall_it_closes(part, false, operation);
                assert_eq!(keep, [cap], "{operation:?} r {r} at {frame:?}");
                assert!(delete.is_empty());
                let (_, keep, delete) = a_cap_against_the_wall_it_closes(part, true, operation);
                assert!(keep.is_empty(), "{operation:?} r {r} at {frame:?}");
                assert!(delete.is_empty());
            }
        }
    }

    #[test]
    fn paired_mark_contexts_survive_a_failing_action() {
        {
            let mut first = Kernel::default();
            let mut second = Kernel::default();
            first.context.set_doing_boolean(true);
            let mut kernels = BooleanKernels {
                primary: &mut first,
                other: Some(&mut second),
            };
            let mut lock = kernels
                .mark_action(|contexts| MarkLock::new_pair(contexts, 0, 1))
                .unwrap();
            let marks = (lock.mark_type1(), lock.mark_type2());
            let before = (
                kernels.primary.context.current_mark(marks.0),
                kernels.other().context.current_mark(marks.1),
            );
            let result: Result<()> = kernels.mark_action(|contexts| {
                lock.new_mark(contexts)?;
                Err(SolidError::sm_err("test"))
            });
            assert!(result.is_err());
            assert!(kernels.primary.context.doing_boolean());
            assert!(!kernels.other().context.doing_boolean());
            assert_ne!(kernels.primary.context.current_mark(marks.0), before.0);
            assert_ne!(kernels.other().context.current_mark(marks.1), before.1);
            kernels
                .mark_action(|contexts| lock.release(contexts))
                .unwrap();
            assert!(!kernels.primary.context.is_mark_locked(marks.0));
            assert!(!kernels.other().context.is_mark_locked(marks.1));
        }
    }

    #[test]
    fn completion_reports_actual_consumption_before_late_cache_failure() {
        for operation in [BooleanOperation::Difference, BooleanOperation::PartialMerge] {
            for keep in [false, true] {
                for late in [0, 1, 2] {
                    let mut kernel = Kernel::default();
                    kernel.context.set_doing_boolean(true);
                    let mut kernels = BooleanKernels {
                        primary: &mut kernel,
                        other: None,
                    };
                    let mut primary = Some(Brep::new());
                    let mut other = Some(Brep::new());
                    let options = MergeOptions {
                        keep_other_brep: keep,
                        ..MergeOptions::default()
                    };
                    let mut called = false;
                    let result = finish_boolean(
                        &mut kernels,
                        &mut primary,
                        &mut other,
                        options,
                        operation,
                        |_| {
                            called = true;
                            match late {
                                0 => Ok(()),
                                1 => Err(SolidError::sm_err("test::cache")),
                                _ => Err(SolidError::unported(
                                    "topology::brep::p2::delete_stale_caches",
                                    "topology.brep_p2",
                                )),
                            }
                        },
                    );
                    assert!(called);
                    assert!(primary.is_some());
                    assert_eq!(
                        other.is_none(),
                        !keep && operation != BooleanOperation::PartialMerge
                    );
                    // DeleteStaleCaches' ordinary failure is passed on too (WR-658,
                    // tangency-labs/smlib e7ebc8d), before the boolean flag is cleared
                    assert_eq!(result.is_err(), late != 0);
                    assert_eq!(kernels.primary.context.doing_boolean(), late != 0);
                }
            }
        }
    }

    /// #17118: the bound on how far a cylinder or cone face strays from a plane covers the
    /// whole face, not only its boundary points. `on` gives points of the cone over a box of
    /// angles (radians from the x axis) and heights; `exact` is the largest distance from the
    /// plane over that box.
    #[test]
    fn a_cone_face_bound_covers_the_face_between_its_boundary_points() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let on = |r: f64, tan: f64, ts: &[f64], hs: &[f64]| -> Vec<Vec3> {
            let mut out = Vec::new();
            for &t in ts {
                for &h in hs {
                    let rh = r + tan * h;
                    out.push(Vec3::new(rh * det::cos(t), rh * det::sin(t), h));
                }
            }
            out
        };
        let x = Vec3::new(1.0, 0.0, 0.0);
        // a sliver of a cylinder of radius 5 beside the plane x = 5, tangent along y = 0
        let sliver = on(5.0, 0.0, &[0.0, 1e-3], &[0.0, 10.0]);
        let cylinder = (Vec3::new(0.0, 0.0, 0.0), z, 5.0, 0.0);
        let tangent = (Vec3::new(5.0, 0.0, 0.0), x);
        let exact = 5.0 * (1.0 - det::cos(1e-3_f64));
        let bound = cone_box_gap(cylinder, tangent, &sliver, 0.0).unwrap();
        assert!(bound >= exact && bound < exact + 1e-12, "{bound} {exact}");
        // the plane x = 4.99 cuts into the cylinder: the face's corners lie on it, but the
        // face's middle, at y = 0, lies 0.01 beyond it
        let t = det::acos(4.99_f64 / 5.0);
        let chord = on(5.0, 0.0, &[-t, t], &[0.0, 10.0]);
        let cutting = (Vec3::new(4.99, 0.0, 0.0), x);
        assert!(chord
            .iter()
            .all(|&p| (p - cutting.0).dot(cutting.1).abs() < 1e-12));
        let bound = cone_box_gap(cylinder, cutting, &chord, 0.0).unwrap();
        assert!(bound >= 0.01 - 1e-12, "{bound}");
        // the edges' tolerance widens the box
        let widened = cone_box_gap(cylinder, tangent, &sliver, 1e-5).unwrap();
        assert!(widened > exact, "{widened}");
        // a cone of radius 5 + h / 2 beside its tangent plane along y = 0
        let cone = (Vec3::new(0.0, 0.0, 0.0), z, 5.0, 0.5);
        let normal = Vec3::new(1.0, 0.0, -0.5) * (1.0 / 1.25_f64.sqrt());
        let sliver = on(5.0, 0.5, &[0.0, 1e-3], &[0.0, 4.0]);
        let exact = 7.0 * (1.0 - det::cos(1e-3_f64)) / 1.25_f64.sqrt();
        let bound = cone_box_gap(cone, (Vec3::new(5.0, 0.0, 0.0), normal), &sliver, 0.0).unwrap();
        assert!(bound >= exact && bound < exact + 1e-12, "{bound} {exact}");
        // a boundary that reaches a quarter turn from its mean direction is not bounded
        let wide = on(5.0, 0.0, &[-1.6, 0.0, 1.6], &[0.0, 10.0]);
        assert_eq!(cone_box_gap(cylinder, tangent, &wide, 0.0), None);
    }

    /// The interior of a cubic with both ends on a plane need not lie on it. A
    /// patch's certificate must enclose that bow, and must restrict the net to the
    /// face's UV domain rather than bounding the whole parent surface.
    #[test]
    fn a_spline_patch_plane_bound_covers_the_interior_and_uses_the_face_domain() {
        use crate::geom::extent2d::Extent2d;
        use crate::nurbs::b_spline_curve::KnotType;
        use crate::nurbs::b_spline_surface::p1::{BSplineSurfaceForm, CanonicalSurfaceData};
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::surface::Surface;

        let k = Kernel::default();
        let make = |heights: [f64; 4]| {
            let mut points = Vec::new();
            for x in [0.0, 1.0] {
                for (i, &z) in heights.iter().enumerate() {
                    points.push(Point3::new(x, i as f64 / 3.0, z));
                }
            }
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 1,
                    v_degree: 3,
                    control_points: &points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[2, 2],
                    v_multiplicities: &[4, 4],
                    u_knots: &[0.0, 1.0],
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::PiecewiseBezierKnots,
                    weights: None,
                    uv_domain: None,
                })
                .unwrap(),
            )
        };
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // z(v) = 12e-6 v(1-v), whose maximum is 3e-6, not zero.
        let bow = make([0.0, 4e-6, 4e-6, 0.0]);
        let gap = spline_patch_gap_to_plane(&k, &bow, &full, Vec3::ZERO, Vec3::Z)
            .unwrap()
            .unwrap();
        assert!((3e-6..5e-6).contains(&gap), "{gap}");
        // z(v) = v^3; only the face v in [0, .01] lies within 1.01e-6.
        let cubic = make([0.0, 0.0, 0.0, 1.0]);
        let thin = Extent2d::from_bounds(0.0, 0.0, 1.0, 0.01);
        let gap = spline_patch_gap_to_plane(&k, &cubic, &thin, Vec3::ZERO, Vec3::Z)
            .unwrap()
            .unwrap();
        assert!((1e-6..1.01e-6).contains(&gap), "{gap}");
        let whole = spline_patch_gap_to_plane(&k, &cubic, &full, Vec3::ZERO, Vec3::Z)
            .unwrap()
            .unwrap();
        assert!(whole >= 1.0, "{whole}");
    }

    /// The profile has z(t) = 12e-6 t(1-t). Sweeping it through a full
    /// turn leaves its interior maximum at 3e-6 although both rims have z = 0.
    #[test]
    fn a_revolution_face_gap_covers_the_spline_profile_between_its_rims() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::{
            BSplineCurve, BSplineCurveForm, CanonicalData, KnotType,
        };
        use crate::surface::surf_of_revolution::SurfOfRevolution;
        use crate::surface::surface::{Surface, SurfaceKind};

        let k = Kernel::default();
        let points = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 4e-6),
            Point3::new(3.0, 0.0, 4e-6),
            Point3::new(4.0, 0.0, 0.0),
        ];
        let profile = Curve::from(
            BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 3,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[4, 4],
                knots: &[0.0, 1.0],
                knot_type: KnotType::PiecewiseBezierKnots,
                weights: None,
                trim: None,
            })
            .unwrap(),
        );
        for swap in [false, true] {
            let surface = Surface::from(
                SurfOfRevolution::create_canonical(&k, profile.clone(), Vec3::ZERO, Vec3::Z, swap)
                    .unwrap(),
            );
            assert!(matches!(surface.kind(), SurfaceKind::SurfOfRevolution(_)));
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let gap = spline_patch_gap_to_plane(&k, &surface, &domain, Vec3::ZERO, Vec3::Z)
                .unwrap()
                .unwrap();
            assert!((3e-6..5e-6).contains(&gap), "{gap}");
            // A full revolution reaches x = -4 too, not only the profile at x > 0.
            let radial = spline_patch_gap_to_plane(&k, &surface, &domain, Vec3::ZERO, Vec3::X)
                .unwrap()
                .unwrap();
            assert!(radial >= 4.0, "{radial}");
        }
    }

    /// #17118: a face counts as a copy of part of its partner only when its boundary lies within
    /// the partner face's edges, not only on its plane. The partner here is the top face of a
    /// 10 mm cube; a strip whose points run 2 mm past its edge, still on its plane, is refused.
    #[test]
    fn a_tangent_patch_must_lie_within_its_partner_faces_edges() {
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
        let top = b
            .faces()
            .ids()
            .find(|&f| {
                crate::topology::face::p4::vertices(&b, f, None, false, None)
                    .unwrap()
                    .iter()
                    .all(|&v| (vertex::point(&b, v).unwrap().z - 10.0).abs() < 1e-9)
            })
            .unwrap();
        let tol = face::tolerance(&b, top).unwrap();
        let at = |x: f64, y: f64| Vec3::new(x, y, 10.0);
        // inside, on an edge and at a corner
        let within = [at(5.0, 5.0), at(10.0, 5.0), at(10.0, 10.0), at(1.0, 9.0)];
        assert!(points_in_face(&k, &b, top, &within, tol).unwrap());
        // the same strip running on past the edge at x = 10
        let past = [at(5.0, 5.0), at(10.0, 5.0), at(12.0, 5.0)];
        assert!(!points_in_face(&k, &b, top, &past, tol).unwrap());
    }

    /// #17118: a tangent patch waiting for its partner is revisited once a later patch
    /// classifies that partner. `P1` waits for `Q`; the next patch deletes `Q`, because its
    /// partner `P2` is kept; on the second pass `P1` is kept, as the copy of a deleted face.
    /// A single pass in list order would leave `P1` to the ray.
    #[test]
    fn a_tangent_patch_waiting_for_its_partner_is_resolved_on_a_later_pass() {
        let mut first = Kernel::default();
        let mut second = Kernel::default();
        first.context.set_doing_boolean(true);
        let mut kernels = BooleanKernels {
            primary: &mut first,
            other: Some(&mut second),
        };
        let mut lock = kernels
            .mark_action(|contexts| MarkLock::new_pair(contexts, 0, 1))
            .unwrap();
        kernels
            .mark_action(|contexts| lock.new_mark(contexts))
            .unwrap();
        let marks = (lock.mark_type1(), lock.mark_type2());
        let (p1, p2, q) = (
            FaceId::from_index(1),
            FaceId::from_index(2),
            FaceId::from_index(3),
        );
        let mut state = ManifoldState::default();
        state
            .primary_marks
            .mark(kernels.primary, Entity::Face(p2), marks.0);
        let mut faces = Faces {
            keep: vec![p2],
            tangent_patches: vec![
                TangentPatch {
                    reverse: false,
                    pf: p1,
                    of: q,
                    keep: Some(true),
                },
                TangentPatch {
                    reverse: true,
                    pf: p2,
                    of: q,
                    keep: Some(true),
                },
            ],
            ..Faces::default()
        };
        resolve_tangent_patches(&kernels, &mut state, &mut faces, marks);
        assert!(state
            .primary_marks
            .is_marked(kernels.primary, Entity::Face(p1), marks.0));
        assert!(state
            .other_marks
            .is_marked(kernels.other(), Entity::Face(q), marks.1));
        assert_eq!(faces.keep, [p2, p1]);
        assert_eq!(faces.other_delete, [q]);
        assert!(faces.delete.is_empty() && faces.other_keep.is_empty());
        assert!(faces.tangent_patches.is_empty());
        kernels
            .mark_action(|contexts| lock.release(contexts))
            .unwrap();
    }

    /// #21931: where the operation keeps no copy of coincident faces, a patch whose partner is
    /// kept stays (it bounds the film between them), one whose partner is deleted goes, and a
    /// patch of the other body that stays is recorded with its partner.
    #[test]
    fn a_tangent_patch_with_no_copy_kept_stays_beside_a_kept_partner_only() {
        let mut first = Kernel::default();
        let mut second = Kernel::default();
        first.context.set_doing_boolean(true);
        let mut kernels = BooleanKernels {
            primary: &mut first,
            other: Some(&mut second),
        };
        let mut lock = kernels
            .mark_action(|contexts| MarkLock::new_pair(contexts, 0, 1))
            .unwrap();
        kernels
            .mark_action(|contexts| lock.new_mark(contexts))
            .unwrap();
        let marks = (lock.mark_type1(), lock.mark_type2());
        let (kept, deleted, q1, q2) = (
            FaceId::from_index(1),
            FaceId::from_index(2),
            FaceId::from_index(3),
            FaceId::from_index(4),
        );
        let mut state = ManifoldState::default();
        let patch = |pf, of| TangentPatch {
            reverse: true,
            pf,
            of,
            keep: Some(false),
        };
        let mut faces = Faces {
            keep: vec![kept],
            delete: vec![deleted],
            tangent_patches: vec![patch(kept, q1), patch(deleted, q2)],
            ..Faces::default()
        };
        resolve_tangent_patches(&kernels, &mut state, &mut faces, marks);
        assert_eq!(faces.other_keep, [q1]);
        assert_eq!(faces.other_delete, [q2]);
        assert_eq!(faces.kept_patches, [(q1, kept)]);
        assert!(faces.tangent_patches.is_empty());
        kernels
            .mark_action(|contexts| lock.release(contexts))
            .unwrap();
    }

    /// Reverse-order dependency chain and mixed forward/backward wakes match pass-by-pass
    /// fixed-point order while resolving in O((P + F) log(P + F)) time (#35730).
    #[test]
    fn resolve_tangent_patches_matches_pass_order_on_reverse_chain() {
        let mut first = Kernel::default();
        let mut second = Kernel::default();
        first.context.set_doing_boolean(true);
        let mut kernels = BooleanKernels {
            primary: &mut first,
            other: Some(&mut second),
        };
        let mut lock = kernels
            .mark_action(|contexts| MarkLock::new_pair(contexts, 0, 1))
            .unwrap();
        kernels
            .mark_action(|contexts| lock.new_mark(contexts))
            .unwrap();
        let marks = (lock.mark_type1(), lock.mark_type2());

        // Chain of alternating primary <-> other patches stored in reverse dependency order,
        // plus an unresolvable patch, a `keep: None` patch, and a forward wake in pass 1.
        let n = 500u32;
        let mut patches = Vec::new();
        for i in (0..n).rev() {
            let p_cur = FaceId::from_index(i + 1);
            let p_next = FaceId::from_index(i + 2);
            let q_cur = FaceId::from_index(i + 1);
            // p_cur depends on q_cur (reverse = false), q_cur depends on p_next (reverse = true)
            patches.push(TangentPatch {
                reverse: false,
                pf: p_cur,
                of: q_cur,
                keep: Some(true),
            });
            patches.push(TangentPatch {
                reverse: true,
                pf: p_next,
                of: q_cur,
                keep: Some(true),
            });
        }
        // Extra forward-wake pair: once p_1 resolves, q_extra (placed after it) wakes in the same pass.
        let q_extra = FaceId::from_index(n + 10);
        patches.push(TangentPatch {
            reverse: true,
            pf: FaceId::from_index(1),
            of: q_extra,
            keep: Some(false),
        });
        patches.push(TangentPatch {
            reverse: false,
            pf: FaceId::from_index(n + 20),
            of: FaceId::from_index(n + 20),
            keep: None,
        });
        patches.push(TangentPatch {
            reverse: true,
            pf: FaceId::from_index(n + 30),
            of: FaceId::from_index(n + 31),
            keep: Some(true),
        });

        let seed = FaceId::from_index(n + 1);
        let mut state = ManifoldState::default();
        let mut faces = Faces {
            keep: vec![seed],
            tangent_patches: patches,
            ..Faces::default()
        };
        resolve_tangent_patches(&kernels, &mut state, &mut faces, marks);

        // Seed is kept; each reverse=true patch with keep=true deletes q_i, which causes the
        // reverse=false patch with keep=true to keep p_i in strict descending order n..=1.
        let mut expected_keep = vec![seed];
        for i in (1..=n).rev() {
            expected_keep.push(FaceId::from_index(i));
        }
        let expected_other_delete: Vec<FaceId> = (1..=n).rev().map(FaceId::from_index).collect();
        assert_eq!(faces.keep, expected_keep);
        assert!(faces.delete.is_empty());
        assert_eq!(faces.other_delete, expected_other_delete);
        // p_1 is kept and keep=false -> q_extra is kept with partner p_1.
        assert_eq!(faces.other_keep, vec![q_extra]);
        assert_eq!(faces.kept_patches, vec![(q_extra, FaceId::from_index(1))]);
        assert!(faces.tangent_patches.is_empty());

        kernels
            .mark_action(|contexts| lock.release(contexts))
            .unwrap();
    }

    #[test]
    fn slice_keeps_a_coincident_pair_on_the_sheet_same_side_only() {
        // issue #528: against a sheet (void on both sides) a coincident pair is either
        // non-solid or on opposite sides, which the difference rule always keeps
        for (same_side, non_solid) in [(false, false), (false, true), (true, false)] {
            let difference = Some(!same_side || non_solid);
            assert_eq!(
                coincident_keep(BooleanOperation::Difference, same_side, non_solid, None),
                difference
            );
            // a primary face not bounding material keeps the difference rule
            assert_eq!(
                coincident_keep(BooleanOperation::Slice, same_side, non_solid, None),
                difference
            );
            for slice_same in [Some(false), Some(true)] {
                assert_eq!(
                    coincident_keep(BooleanOperation::Slice, same_side, non_solid, slice_same),
                    slice_same
                );
                for operation in [
                    BooleanOperation::Union,
                    BooleanOperation::Intersection,
                    BooleanOperation::Difference,
                    BooleanOperation::ExclusiveOr,
                    BooleanOperation::Merge,
                    BooleanOperation::PartialMerge,
                    BooleanOperation::ExtractSeparate,
                ] {
                    assert_eq!(
                        coincident_keep(operation, same_side, non_solid, slice_same),
                        coincident_keep(operation, same_side, non_solid, None)
                    );
                }
            }
        }
    }

    #[test]
    fn classification_attributes_share_reference_identity_and_preserve_existing_tags() {
        let mut attributes = AttributeStore::new();
        let a = ObjectKey(11);
        let b = ObjectKey(12);
        let original = attributes
            .insert(Attribute::long(ids::BOOLEAN_SAVE, 7, Behavior::Reference))
            .unwrap();
        attributes.add_attribute(a, original).unwrap();
        label(&mut attributes, &[a, b], ids::BOOLEAN_SAVE).unwrap();
        assert_eq!(
            attributes.find_attribute(a, ids::BOOLEAN_SAVE),
            Some(original)
        );
        let added = attributes.find_attribute(b, ids::BOOLEAN_SAVE).unwrap();
        label(
            &mut attributes,
            &[ObjectKey(13), ObjectKey(14)],
            ids::BOOLEAN_DELETE,
        )
        .unwrap();
        assert_ne!(added, original);
        assert_eq!(
            attributes.find_attribute(ObjectKey(13), ids::BOOLEAN_DELETE),
            attributes.find_attribute(ObjectKey(14), ids::BOOLEAN_DELETE)
        );
    }

    /// The cup and lid of WR-265 (#388): a cube 100 hollowed to an open cup (walls and
    /// floor 10) joined with a lid over its top 10 closes the cavity 80 x 80 x 80. For
    /// either operand order, whether each shell of the one solid region is mated to the
    /// infinite region (the outer shell).
    fn cup_and_lid_outer_shells() -> Vec<Vec<bool>> {
        use crate::boolean::api_brep::boolean;
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        let mut out = Vec::new();
        for lid_first in [false, true] {
            let mut k = Kernel::default();
            let cube = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 100.0, 100.0).unwrap();
            let hollow =
                create_box(&mut k, Point3::new(10.0, 10.0, 10.0), 80.0, 80.0, 100.0).unwrap();
            let lid = create_box(&mut k, Point3::new(0.0, 0.0, 90.0), 100.0, 100.0, 10.0).unwrap();
            let cup = boolean(&mut k, cube, hollow, BooleanOperation::Difference)
                .unwrap()
                .result;
            let (a, b) = if lid_first { (lid, cup) } else { (cup, lid) };
            let r = boolean(&mut k, a, b, BooleanOperation::Union)
                .unwrap()
                .result;
            let infinite = r.infinite_region().unwrap();
            let solids: Vec<RegionId> = bp::regions(&r, None)
                .unwrap()
                .into_iter()
                .filter(|&g| r.region(g).unwrap().is_void() == 0)
                .collect();
            assert_eq!(solids.len(), 1, "lid first: {lid_first}");
            let shells = r.region(solids[0]).unwrap().shells.clone();
            out.push(
                shells
                    .iter()
                    .map(|&shell| {
                        let mated = r.shell(shell).unwrap().mated_shells(&mut k, &r).unwrap();
                        mated
                            .iter()
                            .all(|&m| r.shell(m).unwrap().region == Some(infinite))
                    })
                    .collect(),
            );
        }
        out
    }

    /// WR-619's per-leak check on a cube [0, 1]^3: its region `solid` and every face's use
    /// on each side. A leak names `solid` and the face uses that bounded it.
    fn cube_leak_parts() -> (Kernel, Brep, RegionId, Vec<FaceuseId>, Vec<FaceuseId>) {
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 1.0, 1.0).unwrap();
        let infinite = b.infinite_region().unwrap();
        let solid = bp::regions(&b, None)
            .unwrap()
            .into_iter()
            .find(|&r| r != infinite)
            .unwrap();
        let (mut inside, mut outside) = (Vec::new(), Vec::new());
        for f in bp::faces(&b, None).unwrap() {
            let (fu1, fu2) = face::faceuses(&b, f).unwrap();
            for fu in [fu1.unwrap(), fu2.unwrap()] {
                match eu::faceuse_region(&b, fu).unwrap() {
                    Some(r) if r == solid => inside.push(fu),
                    Some(r) if r == infinite => outside.push(fu),
                    other => panic!("face use {fu:?} in region {other:?}"),
                }
            }
        }
        assert_eq!((inside.len(), outside.len()), (6, 6));
        (k, b, solid, inside, outside)
    }

    /// A leak whose remaining face uses lie in the solid region stays solid; one with a use
    /// in the infinite region, or in a region flagged void, does not.
    #[test]
    fn wr_619_leak_with_a_use_left_follows_that_use() {
        let (_k, mut b, solid, inside, outside) = cube_leak_parts();
        let face = bp::faces(&b, None).unwrap()[0];
        let leak = |bounding: Vec<FaceuseId>| SolidLeak {
            face,
            region: solid,
            bounding,
        };
        assert!(leak_stays_solid(&b, &leak(inside.clone())).unwrap());
        let mut mixed = inside.clone();
        mixed.push(outside[0]);
        assert!(!leak_stays_solid(&b, &leak(mixed)).unwrap());
        assert!(!leak_stays_solid(&b, &leak(outside)).unwrap());
        b.region_mut(solid).unwrap().set_is_void(1);
        assert!(!leak_stays_solid(&b, &leak(inside)).unwrap());
    }

    /// A leak with none of its face uses left falls back to the whole-body test: it stays
    /// solid exactly when the body still has a solid region (the check before per-leak
    /// tracking), so this branch refuses nothing that test did not refuse.
    #[test]
    fn wr_619_leak_with_no_use_left_falls_back_to_a_solid_region() {
        let (_k, mut b, solid, _inside, _outside) = cube_leak_parts();
        let face = bp::faces(&b, None).unwrap()[0];
        let unlocated = SolidLeak {
            face,
            region: solid,
            bounding: Vec::new(),
        };
        assert!(has_solid_region(&b).unwrap());
        assert!(leak_stays_solid(&b, &unlocated).unwrap());
        b.region_mut(solid).unwrap().set_is_void(1);
        assert!(!has_solid_region(&b).unwrap());
        assert!(!leak_stays_solid(&b, &unlocated).unwrap());
    }

    /// WR-265: the outer shell comes first, as `SmBrep::AssertValid` test 12 wants
    /// (SMLib's step 6 left the cavity's shell first).
    #[test]
    fn issue_388_union_sealing_a_void_puts_the_outer_shell_first() {
        assert_eq!(
            cup_and_lid_outer_shells(),
            [vec![true, false], vec![true, false]]
        );
    }

    #[test]
    fn retain_not_deleted_preserves_order_for_small_and_large_deleted_slices() {
        let base: Vec<u32> = (0..30).collect();

        let mut empty_case = base.clone();
        retain_not_deleted(&mut empty_case, &[]);
        assert_eq!(empty_case, base);

        let small_del = [2, 5, 11, 29];
        let mut small_case = base.clone();
        retain_not_deleted(&mut small_case, &small_del);
        let expected_small: Vec<u32> = base
            .iter()
            .copied()
            .filter(|x| !small_del.contains(x))
            .collect();
        assert_eq!(small_case, expected_small);

        let large_del = [0, 3, 4, 7, 9, 12, 15, 18, 21, 24, 27, 29];
        let mut large_case = base.clone();
        retain_not_deleted(&mut large_case, &large_del);
        let expected_large: Vec<u32> = base
            .iter()
            .copied()
            .filter(|x| !large_del.contains(x))
            .collect();
        assert_eq!(large_case, expected_large);
    }

    /// #35699: a merge that fails after leaving out an edge definition keeps the left-out
    /// edge, caused by the imprint's error, at the root of its chain; the error keeps its
    /// operation, reason, status, class and words before it. Nothing left out, or a drop
    /// that is classed, leaves the error as it is.
    #[test]
    fn a_left_out_edge_roots_a_later_failure_and_changes_nothing_else() {
        use crate::error::topology::TopologyFailure;
        let dropped = SolidError::topology(
            "topology::proto_topology::p2::imprint_edge_definition",
            TopologyFailure::NoFinalVertexAtEnd,
        );
        let open = SolidError::boolean(OP, BooleanFailure::EdgeNotSplit);
        let sector = Failure::new(
            "boolean::merge::p2::make_faceuse",
            BooleanFailure::NoRadialEdgeUse,
        )
        .caused_by(SolidError::topology(
            "topology::edge",
            TopologyFailure::NoRadialSectorBetween,
        ))
        .into_error();
        for later in [open, sector] {
            let rooted = rooted_in_left_out_edge(later.clone(), Some(dropped.clone()));
            assert_ne!(rooted, later);
            assert_eq!(rooted.operation(), later.operation());
            assert_eq!(rooted.boolean_failure(), later.boolean_failure());
            assert_eq!(rooted.sm_status(), later.sm_status());
            assert_eq!(rooted.kind(), later.kind());
            assert_eq!(rooted.class(), later.class());
            assert_eq!(rooted.is_status_answer(), later.is_status_answer());
            assert_eq!(rooted.is_port_failure(), later.is_port_failure());
            assert_eq!(rooted.root_cause(), &dropped);
            let left_out = std::iter::successors(Some(&rooted), |e| e.cause())
                .find(|e| e.boolean_failure() == Some(&BooleanFailure::IntersectionEdgeLeftOut));
            assert_eq!(left_out.and_then(SolidError::cause), Some(&dropped));
            let text = rooted.to_string();
            assert!(text.starts_with(&later.to_string()), "{text}");
            assert!(
                text.contains("could not be placed on the faces it lies in"),
                "{text}"
            );
        }
        let later = SolidError::boolean(OP, BooleanFailure::EdgeNotSplit);
        assert_eq!(rooted_in_left_out_edge(later.clone(), None), later);
        let defect = SolidError::boolean_defect(OP, BooleanStage::Merge, "a link is gone");
        assert_eq!(rooted_in_left_out_edge(later.clone(), Some(defect)), later);
    }
}
