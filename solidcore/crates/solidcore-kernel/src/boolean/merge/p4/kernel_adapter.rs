//! Concrete arena adapter for the manifold Boolean's shared merge stages.
//!
//! Upstream: `source/SMLib/src/SmMerge.cpp`, `source/SMLib/src/SmTopologyIntersector.cpp`.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`KernelManifoldIntersector`] | `SmMerge::m_vTI` and shared merge-stage access |
//! | [`KernelManifoldIntersector::delete_faces_in`] | `SmTopologyIntersector(ctx, brep, brep, ..).DeleteFaces` over one B-rep |
//!
//! Deviations: the existing typed `Relations` is the sole mate store. Object
//! keys either encode a caller-reserved namespace, operand, class and arena id,
//! or use caller identity callbacks and the caller's actual stores.
//! Cache evaluation preserves the actual operand kernel settings; owner checks
//! use the same identity callbacks as notifications. Retained merge state and
//! caller records return to their owners on errors and unwinding callbacks.
//! Source-list notification handles resolve back into that same attribute store.
//! Surface identity follows the canonical B-rep cache convention: its owner,
//! or its containing face when the owned surface has no explicit owner.
//! No geometry, relationship algorithm or input-dependent recursion is added.

use super::arena_pair::{self, ArenaPair, H};
use super::notification_keys::{ManifoldNotificationKeys, NotificationKeys};
use super::{
    manifold_boolean, BooleanKernels, FixedGaps, MadeFaceuse, ManifoldIntersector, ManifoldState,
    MergeEntity,
};
use crate::boolean::merge::p1::{self, MergeState};
use crate::boolean::merge::p2::{self, MergeContext, MergeOperand, TopologyCopy};
use crate::boolean::merge::p5;
use crate::boolean::topology_intersector::p1::TopologyIntersector;
use crate::boolean::topology_intersector::p1::{set_subset_objects, Relations};
use crate::error::boolean::BooleanFailure;
use crate::error::{Result, SolidError};
use crate::geom::a_object::{BooleanOperation, REGION_TYPE};
use crate::geom::attribute::{ids, AttributeStore, ObjectKey};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::context::{Context, MarkLock, MarkType};
use crate::geom::object::ObjectRef;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::topology::brep::p1 as bp;
use crate::topology::brep_cache::{arena_identity, CacheObject};
use crate::topology::shell::{RegionLookup, RegionRef};
#[cfg(test)]
use crate::topology::topology::Topology;
use crate::topology::{Brep, BrepId, EdgeId, FaceId, FaceuseId, RegionId, VertexId};
use crate::EntityRef;
use std::collections::{BTreeMap, BTreeSet};

const OP: &str = "boolean::merge::p4::kernel_adapter";

fn key(namespace: u32, other: bool, kind: u64, index: u32) -> ObjectKey {
    ObjectKey(
        (u64::from(namespace) << 37) | (u64::from(other) << 36) | (kind << 32) | u64::from(index),
    )
}

// Cache construction takes only &Kernel; preserve the caller's settings and
// seed for that read-only work rather than evaluating under defaults.
fn cache_kernel(k: &Kernel, context: &Context) -> Kernel {
    k.metadata_view(context)
}

fn cache_kernels(k: &Kernel, other: Option<&Kernel>, context: &Context) -> [Kernel; 2] {
    [
        cache_kernel(k, context),
        other.map_or_else(|| cache_kernel(k, context), |k| cache_kernel(k, &k.context)),
    ]
}

// Every topology class has its own slot in the caller-reserved namespace.
/// The notification key of `entity` in the caller-reserved `namespace`: one slot per topology class,
/// `other` choosing the second body's.
pub fn notification_key(namespace: u32, other: bool, entity: EntityRef) -> ObjectRef {
    let (kind, type_code, index) = match entity {
        EntityRef::Region(v) => (1, 16012, v.index()),
        EntityRef::Face(v) => (2, 16002, v.index()),
        EntityRef::Edge(v) => (3, 16016, v.index()),
        EntityRef::Vertex(v) => (4, 16021, v.index()),
        EntityRef::Brep(v) => (0, 16011, v.index()),
        EntityRef::Shell(v) => (7, 16013, v.index()),
        EntityRef::Loop(v) => (8, 16003, v.index()),
        EntityRef::Faceuse(v) => (9, 16022, v.index()),
        EntityRef::Loopuse(v) => (10, 16004, v.index()),
        EntityRef::Edgeuse(v) => (11, 16005, v.index()),
        EntityRef::Vertexuse(v) => (12, 16006, v.index()),
    };
    ObjectRef {
        key: key(namespace, other, kind, index),
        type_code,
    }
}

/// The operand slot (`true` for the other B-rep) and entity that [`notification_key`]
/// names `key` in `namespace`, if any (its inverse on keys).
pub fn entity_of_notification_key(namespace: u32, key: ObjectKey) -> Option<(bool, EntityRef)> {
    if key.0 >> 37 != u64::from(namespace) {
        return None;
    }
    let other = (key.0 >> 36) & 1 == 1;
    let kind = (key.0 >> 32) & 0xf;
    let index = u32::try_from(key.0 & u64::from(u32::MAX)).ok()?;
    let entity = match kind {
        0 => EntityRef::Brep(BrepId::from_index(index)),
        1 => EntityRef::Region(RegionId::from_index(index)),
        2 => EntityRef::Face(FaceId::from_index(index)),
        3 => EntityRef::Edge(EdgeId::from_index(index)),
        4 => EntityRef::Vertex(VertexId::from_index(index)),
        7 => EntityRef::Shell(crate::topology::ShellId::from_index(index)),
        8 => EntityRef::Loop(crate::topology::LoopId::from_index(index)),
        9 => EntityRef::Faceuse(FaceuseId::from_index(index)),
        10 => EntityRef::Loopuse(crate::topology::LoopuseId::from_index(index)),
        11 => EntityRef::Edgeuse(crate::topology::EdgeuseId::from_index(index)),
        12 => EntityRef::Vertexuse(crate::topology::VertexuseId::from_index(index)),
        _ => return None,
    };
    Some((other, entity))
}

/// Snapshot pre-existing `Caller` keys on `b` that happen to match
/// `notification_key(namespace, other, entity)` so [`adopt_namespace_owners_preserving`]
/// does not mistake them for merge-written keys and clear them.
pub(crate) fn snapshot_caller_namespace_keys(
    b: &Brep,
    namespace: u32,
    other: bool,
) -> BTreeSet<EntityRef> {
    if b.naming() != crate::topology::NamingScheme::Caller {
        return BTreeSet::new();
    }
    let mut preserved = BTreeSet::new();
    for (&entity, &key) in b.geometry_owner_keys() {
        let merged = notification_key(namespace, other, entity);
        let matches = match entity {
            EntityRef::Edge(_) => key.key == merged.key && key.type_code == merged.type_code,
            EntityRef::Face(_) | EntityRef::Edgeuse(_) => key == merged,
            _ => false,
        };
        if matches {
            preserved.insert(entity);
        }
    }
    preserved
}

/// Hands the geometry a merge made under the adapter's namespace back to the B-rep's
/// own naming: a face's surface (an edge's curve) owned under that face's (edge's)
/// [`notification_key`] in `namespace` is the record's own geometry (upstream's owner
/// is the record), so any expired merge-namespace entry recorded in `geometry_owner_keys`
/// is cleared first and it takes the record's name in `b`'s recorded scheme
/// ([`Brep::owner_identity`]: notification or arena identity, or a pre-existing caller
/// key) and the face's tolerance is re-recorded on it. An edge use's UV trim curve
/// owned under the edge use's key likewise takes the edge use's name (upstream's owner
/// is the edge use; `SmEdgeuse::AssertValid` test #6). Called when the namespace ends
/// with the merge (its records and attributes go with it); a B-rep of unknown scheme
/// is left as it is.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling record (none in practice).
pub fn adopt_namespace_owners(b: &mut Brep, namespace: u32, other: bool) -> Result<()> {
    adopt_namespace_owners_preserving(b, namespace, other, &BTreeSet::new())
}

pub(crate) fn adopt_namespace_owners_preserving(
    b: &mut Brep,
    namespace: u32,
    other: bool,
    preserved_caller_keys: &BTreeSet<EntityRef>,
) -> Result<()> {
    use crate::topology::NamingScheme;
    let naming = b.naming();
    if naming == NamingScheme::Unknown {
        return Ok(());
    }
    let faces = bp::faces(b, None)?;
    let edges = bp::edges(b, None)?;
    for f in faces {
        let entity = EntityRef::Face(f);
        let merged = notification_key(namespace, other, entity);
        if !preserved_caller_keys.contains(&entity) && b.geometry_owner_key(entity) == Some(merged)
        {
            b.set_geometry_owner_key(entity, None);
        }
        let own = b.owner_identity(entity);
        let adopted = b.face_mut(f)?.surface.as_mut().is_some_and(|surface| {
            let matched = surface.owner() == Some(merged);
            if matched {
                surface.set_owner(Some(own));
            }
            matched
        });
        if adopted {
            b.set_geometry_owner_key(entity, Some(own));
            b.sync_face_surface_tolerance(f)?;
        }
    }
    for e in edges {
        let entity = EntityRef::Edge(e);
        let merged = notification_key(namespace, other, entity);
        if !preserved_caller_keys.contains(&entity)
            && b.geometry_owner_key(entity)
                .is_some_and(|o| o.key == merged.key && o.type_code == merged.type_code)
        {
            b.set_geometry_owner_key(entity, None);
        }
        let own = b.owner_identity(entity);
        let adopted = b.edge_mut(e)?.curve.as_mut().is_some_and(|curve| {
            let matched = curve.owner().map(|o| o.key) == Some(merged.key)
                && curve.owner().map(|o| o.type_code) == Some(merged.type_code);
            if matched {
                curve.set_owner(Some(own), None);
            }
            matched
        });
        if adopted {
            b.set_geometry_owner_key(entity, Some(own));
        }
    }
    // An edge use's UV trim curve is owned by the edge use (`SmEdgeuse` test #6); one
    // the merge set under the namespace takes the edge use's own name
    // ([`Brep::owner_identity`]: its notification identity under the notification and
    // arena schemes, its recorded key or else that identity under a caller's).
    let uses: Vec<_> = b.edgeuses().iter().map(|(id, _)| id).collect();
    for eu in uses {
        let entity = EntityRef::Edgeuse(eu);
        let merged = notification_key(namespace, other, entity);
        if !preserved_caller_keys.contains(&entity) && b.geometry_owner_key(entity) == Some(merged)
        {
            b.set_geometry_owner_key(entity, None);
        }
        let own = b.owner_identity(entity);
        let adopted = b
            .edgeuse_mut(eu)?
            .uv_trim_curve
            .as_mut()
            .is_some_and(|trim| {
                let matched = trim.owner() == Some(merged);
                if matched {
                    trim.set_owner(Some(own), None);
                }
                matched
            });
        if adopted {
            b.set_geometry_owner_key(entity, Some(own));
        }
    }
    Ok(())
}

// The original namespace adapter imports geometry with arena owner labels.
// Temporarily bind those owned objects to the same identities as its notifications
// while a native edit runs. Caller-key stores already use their actual identities.
struct GeometryOwnerScope<'a, 'keys> {
    body: &'a mut Brep,
    keys: NotificationKeys<'keys>,
    other: bool,
    edges: Vec<(EdgeId, ObjectRef)>,
    faces: Vec<(FaceId, ObjectRef)>,
}
impl<'a, 'keys> GeometryOwnerScope<'a, 'keys> {
    fn new(body: &'a mut Brep, keys: NotificationKeys<'keys>, other: bool) -> Result<Self> {
        let naming = body.naming();
        let mut scope = Self {
            body,
            keys,
            other,
            edges: Vec::new(),
            faces: Vec::new(),
        };
        if matches!(keys, NotificationKeys::Namespace(_)) {
            for edge in crate::topology::brep::p1::edges(scope.body, None)? {
                let expected =
                    crate::topology::scheme_owner_identity(naming, EntityRef::Edge(edge));
                if let Some(curve) = scope.body.edge_mut(edge)?.curve.as_mut() {
                    if curve.owner() == Some(expected) {
                        scope.edges.push((edge, expected));
                        curve.set_owner(Some(keys.object(other, EntityRef::Edge(edge))), None);
                    }
                }
            }
            for face in crate::topology::brep::p1::faces(scope.body, None)? {
                let expected =
                    crate::topology::scheme_owner_identity(naming, EntityRef::Face(face));
                let rebound = scope
                    .body
                    .face_mut(face)?
                    .surface
                    .as_mut()
                    .is_some_and(|surface| {
                        let matched = surface.owner() == Some(expected);
                        if matched {
                            surface.set_owner(Some(keys.object(other, EntityRef::Face(face))));
                        }
                        matched
                    });
                if rebound {
                    scope.faces.push((face, expected));
                    scope.body.sync_face_surface_tolerance(face)?;
                }
            }
        }
        Ok(scope)
    }
}
impl Drop for GeometryOwnerScope<'_, '_> {
    fn drop(&mut self) {
        for &(edge, expected) in &self.edges {
            if let Ok(record) = self.body.edge_mut(edge) {
                if let Some(curve) = record.curve.as_mut() {
                    if curve.owner() == Some(self.keys.object(self.other, EntityRef::Edge(edge))) {
                        curve.set_owner(Some(expected), None);
                    }
                }
            }
        }
        for &(face, expected) in &self.faces {
            let restored = self.body.face_mut(face).is_ok_and(|record| {
                record.surface.as_mut().is_some_and(|surface| {
                    let matched = surface.owner()
                        == Some(self.keys.object(self.other, EntityRef::Face(face)));
                    if matched {
                        surface.set_owner(Some(expected));
                    }
                    matched
                })
            });
            if restored {
                let _ = self.body.sync_face_surface_tolerance(face);
            }
        }
    }
}

/// How `TopologyCopy` handles surface attributes on copied faces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceAttributes {
    /// Copy surface attributes by `surface.owner()` (used by caller-store merges for `SURFACEMAP`).
    ByOwner,
    /// Do not copy surface attributes by `surface.owner()` (used by `DependencyMerge::carrying_attributes`,
    /// which seeds a private entity-keyed store where a foreign `surface.owner()` could collide with
    /// a primary entity key).
    Disabled,
}

/// Whether `find_region_of_other_face_with_void` is constrained to the regions a face's mated
/// edges share and the operation's kept void/solid side (radial-sector recovery paths).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MatedRegions {
    /// The plain search.
    Free,
    /// Constrained; `differed` once a face got another region than the plain search gives it
    /// (#42255).
    Constrained { differed: bool },
}

/// The kernel adapter for the ported merge and topology-intersector stages.
/// The canonical merge state owns the single shared face/edge/vertex mate store;
/// notifications use `records` and the attributes supplied to each operation.
/// Missing dependency calls retain the trait's owner-tagged defaults.
#[derive(Debug)]
pub struct ManifoldKernelAdapter<'a> {
    /// Canonical options, tag and relationships, shared with the ported stages.
    pub merge: MergeState<Relations>,
    /// Topology notification state for both operands, under [`Self::object_key`].
    pub records: crate::topology::topology::NotifyRecords,
    /// `m_bTopologyDeleted`; dependency editing stages update this same flag.
    pub topology_deleted: bool,
    /// How a face's region is searched among those its mated edges share.
    pub(crate) mated_regions: MatedRegions,
    /// Set by a difference or intersection: a region that cannot take a copied face, or
    /// that lies on the wrong void/solid side of the operation, is looked for again among
    /// those the face's mated edges share. A union leaves the failure to the radial-sector
    /// recovery of its callers.
    pub(crate) recheck_mated_regions: bool,
    /// How `TopologyCopy` handles surface attributes on copied faces.
    pub(crate) surface_attributes: SurfaceAttributes,
    intersector: TopologyIntersector<H>,
    curves: Vec<crate::curve::curve::Curve>,
    extra_curves: Vec<crate::curve::curve::Curve>,
    keys: NotificationKeys<'a>,
    body_ids: (BrepId, BrepId),
    source_handles: BTreeMap<ObjectRef, (ObjectKey, bool)>,
    subset: Option<BTreeSet<ObjectRef>>,
}

/// Namespace-backed production adapter; its existing owned API is unchanged.
pub type KernelManifoldIntersector = ManifoldKernelAdapter<'static>;

struct NotificationRecordScope<'records, 'keys> {
    adapter: ManifoldKernelAdapter<'keys>,
    caller: &'records mut crate::topology::topology::NotifyRecords,
}

impl Drop for NotificationRecordScope<'_, '_> {
    fn drop(&mut self) {
        std::mem::swap(&mut self.adapter.records, self.caller);
    }
}

impl KernelManifoldIntersector {
    /// Create an adapter with default merge options and no relationships.
    /// The caller reserves `namespace` exclusively among all object keys in the
    /// supplied attribute/notification stores; its complete block is `2^37` keys. Keys
    /// stay below the kernel's reserved range (`geom::context::KERNEL_KEY_BASE`, bit
    /// 63), which `topology::brep::p3`'s edits refuse as caller keys, so the namespace
    /// has 26 bits.
    ///
    /// # Errors
    /// A namespace exceeding 26 bits.
    pub fn new(namespace: u32) -> Result<Self> {
        if namespace > 0x03ff_ffff {
            return Err(SolidError::invalid_input(
                OP,
                "object namespace exceeds 26 bits",
            ));
        }
        Ok(Self::from_keys(NotificationKeys::Namespace(namespace)))
    }

    /// The notification namespace of an adapter that names the operands' objects itself
    /// ([`Self::new`]); `None` for one using the caller's identities.
    #[must_use]
    pub(crate) const fn namespace(&self) -> Option<u32> {
        match self.keys {
            NotificationKeys::Namespace(n) => Some(n),
            NotificationKeys::Caller(_) => None,
        }
    }

    /// Borrow caller identities and move the actual records through one scoped
    /// operation. Records, including partial edits, are returned on both success
    /// and error, including unwinding caller callbacks; no alternate store is used
    /// during the operation. Attributes and live kernels are supplied to the usual
    /// adapter methods.
    pub fn with_notifications<T>(
        keys: ManifoldNotificationKeys<'_>,
        records: &mut crate::topology::topology::NotifyRecords,
        action: impl FnOnce(&mut ManifoldKernelAdapter<'_>) -> T,
    ) -> T {
        let mut scope = NotificationRecordScope {
            adapter: ManifoldKernelAdapter::from_keys(NotificationKeys::Caller(keys)),
            caller: records,
        };
        std::mem::swap(&mut scope.adapter.records, scope.caller);
        action(&mut scope.adapter)
    }
}

/// Restores the retained algorithm state and caller records even when a callback
/// unwinds. Borrowed key callbacks never escape the operation.
struct RetainedNotificationScope<'state, 'records, 'keys> {
    retained: &'state mut KernelManifoldIntersector,
    caller: &'records mut crate::topology::topology::NotifyRecords,
    adapter: ManifoldKernelAdapter<'keys>,
}
impl Drop for RetainedNotificationScope<'_, '_, '_> {
    fn drop(&mut self) {
        self.adapter.swap_state(self.retained);
        std::mem::swap(&mut self.adapter.records, self.caller);
    }
}
impl KernelManifoldIntersector {
    /// Bind caller identity callbacks and records to this retained merge engine.
    /// Canonical relationships, intersection lists and configuration survive the
    /// operation; key callbacks remain borrowed only for its duration.
    pub fn with_caller_notifications<T>(
        &mut self,
        keys: ManifoldNotificationKeys<'_>,
        body_ids: (BrepId, BrepId),
        records: &mut crate::topology::topology::NotifyRecords,
        action: impl FnOnce(&mut ManifoldKernelAdapter<'_>) -> T,
    ) -> T {
        let mut adapter = ManifoldKernelAdapter::from_keys(NotificationKeys::Caller(keys));
        adapter.swap_state(self);
        adapter.body_ids = body_ids;
        std::mem::swap(&mut adapter.records, records);
        let mut scope = RetainedNotificationScope {
            retained: self,
            caller: records,
            adapter,
        };
        action(&mut scope.adapter)
    }
}

impl<'keys> ManifoldKernelAdapter<'keys> {
    fn swap_state(&mut self, other: &mut ManifoldKernelAdapter<'_>) {
        std::mem::swap(&mut self.merge, &mut other.merge);
        std::mem::swap(&mut self.topology_deleted, &mut other.topology_deleted);
        std::mem::swap(&mut self.mated_regions, &mut other.mated_regions);
        std::mem::swap(
            &mut self.recheck_mated_regions,
            &mut other.recheck_mated_regions,
        );
        std::mem::swap(&mut self.intersector, &mut other.intersector);
        std::mem::swap(&mut self.curves, &mut other.curves);
        std::mem::swap(&mut self.extra_curves, &mut other.extra_curves);
        std::mem::swap(&mut self.source_handles, &mut other.source_handles);
        std::mem::swap(&mut self.subset, &mut other.subset);
        std::mem::swap(&mut self.body_ids, &mut other.body_ids);
    }

    fn from_keys(keys: NotificationKeys<'keys>) -> Self {
        Self {
            merge: MergeState::new(Relations::default()),
            records: crate::topology::topology::NotifyRecords::new(),
            topology_deleted: false,
            mated_regions: MatedRegions::Free,
            recheck_mated_regions: false,
            surface_attributes: SurfaceAttributes::ByOwner,
            keys,
            body_ids: match keys {
                NotificationKeys::Namespace(n) => {
                    (BrepId::from_index(n * 2), BrepId::from_index(n * 2 + 1))
                }
                NotificationKeys::Caller(_) => (BrepId::from_index(0), BrepId::from_index(1)),
            },
            source_handles: BTreeMap::new(),
            subset: None,
            intersector: TopologyIntersector::new(
                Some(arena_pair::brep_h(0)),
                Some(arena_pair::brep_h(1)),
                0.0,
                0.0,
            ),
            curves: Vec::new(),
            extra_curves: Vec::new(),
        }
    }

    /// Configure the intersector tolerances using the canonical merge constructor.
    pub fn configure_operands(
        &mut self,
        kernel: &Kernel,
        primary: &Brep,
        other: &Brep,
        distance: f64,
        angle_radians: f64,
    ) -> Result<()> {
        let configured = MergeState::<TopologyIntersector<MergeOperand>>::with_breps(
            kernel,
            (primary, MergeOperand::Primary),
            Some((other, MergeOperand::Other)),
            distance,
            angle_radians,
            None,
        )?;
        self.set_intersection_tolerances(
            configured.intersector.this_approx_tol_3d(),
            configured.intersector.this_ang_tol_rad(),
        );
        Ok(())
    }

    /// Clear the two canonical mate maps between piecewise stages
    /// (`m_pBToO->RemoveAll(); m_pOToB->RemoveAll()`).
    pub fn clear_relationships(&mut self) -> Result<()> {
        self.merge.intersector.with_intersector(
            &mut self.intersector,
            arena_pair::encode,
            arena_pair::decode,
            TopologyIntersector::clear_relationships,
        )
    }

    /// `m_vTI.m_bIntersectWireEdges`.
    pub fn set_intersect_wire_edges(&mut self, enabled: bool) {
        self.intersector.intersect_wire_edges = enabled;
    }

    /// `m_vTI.m_bIgnoreTangency`.
    pub fn set_ignore_tangency(&mut self, enabled: bool) {
        self.intersector.ignore_tangency = enabled;
    }

    /// `m_vTI.m_bDoingFillets`.
    pub fn set_doing_fillets(&mut self, enabled: bool) {
        self.intersector.doing_fillets = enabled;
    }

    /// The empty-array `RegisterExistingSSI` call used by `PiecewiseMerge`.
    pub fn register_empty_ssi(&mut self, primary: FaceId, other: FaceId) {
        self.intersector.register_empty_ssi(
            Some(arena_pair::surface_handle(false, primary)),
            Some(arena_pair::surface_handle(true, other)),
        );
    }

    /// Clear the piecewise stage's registered surface pairs.
    pub fn clear_existing_ssi(&mut self) {
        let _ = self.intersector.clear_existing_ssi();
    }

    /// Disables copying surface attributes by `surface.owner()` (for `DependencyMerge::carrying_attributes`).
    pub(crate) fn disable_surface_attributes(&mut self) {
        self.surface_attributes = SurfaceAttributes::Disabled;
    }

    fn with_topology_copy<T>(
        &mut self,
        attributes: &mut AttributeStore,
        action: impl FnOnce(&mut Relations, &mut TopologyCopy<'_>) -> Result<T>,
    ) -> Result<T> {
        let keys = self.keys;
        let mut copy = TopologyCopy {
            vertices: p1::VertexCopy {
                records: &mut self.records,
                attributes,
                source_key: &|v| keys.object(true, EntityRef::Vertex(v)),
                destination_key: &|e| keys.object(false, e),
            },
            edge_source_key: &|e| keys.object(true, EntityRef::Edge(e)),
            edge_destination_key: &|e| keys.object(false, EntityRef::Edge(e)),
            face_source_key: &|f| keys.object(true, EntityRef::Face(f)),
            surface_attributes: self.surface_attributes == SurfaceAttributes::ByOwner,
            face_destination_key: &|f| keys.object(false, EntityRef::Face(f)),
        };
        action(&mut self.merge.intersector, &mut copy)
    }

    /// Copy through the retained merge rather than constructing a disposable mate store.
    pub(crate) fn copy_faces(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        faces: &[FaceId],
        attributes: &mut AttributeStore,
    ) -> Result<()> {
        self.with_topology_copy(attributes, |relations, copy| {
            let context = match kernels.other.as_deref_mut() {
                Some(other) => MergeContext::Split(kernels.primary, Some(&mut other.context)),
                None => MergeContext::Shared(kernels.primary),
            };
            crate::topology::brep::p7::copy_faces_with_merge(
                context, other, faces, primary, relations, copy,
            )
            .map(|_| ())
        })
    }

    /// The distance and angular tolerances held by the production intersector.
    pub fn intersection_tolerances(&self) -> (f64, f64) {
        (
            self.intersector.this_approx_tol_3d(),
            self.intersector.this_ang_tol_rad(),
        )
    }

    /// `SmTopologyIntersector(ctx, pBrep, pBrep, SM_EFF_ZERO, SM_EFF_ZERO).DeleteFaces(faces)`
    /// over one kernel B-rep, as the offset executive's lamina clean-up uses it
    /// (`SmOffsetExecutive.cpp:3749-3752`): a fresh intersector whose two operands
    /// are the same B-rep deletes `faces` through this crate's arena access.
    /// Notifications of the deleted topology go to `records` and `attributes` under
    /// `namespace` (26 bits, distinct from any other pair sharing the store).
    ///
    /// # Errors
    ///
    /// Those of [`TopologyIntersector::delete_faces`] and an over-wide namespace (26 bits,
    /// as [`KernelManifoldIntersector::new`]'s); `InvalidInput` when the kernel
    /// context's callbacks are already lent (`Context::with_notification_context`).
    pub fn delete_faces_in(
        kernel: &mut Kernel,
        brep: &mut Brep,
        faces: &[FaceId],
        records: &mut crate::topology::topology::NotifyRecords,
        attributes: &mut AttributeStore,
        namespace: u32,
    ) -> Result<()> {
        if namespace > 0x03ff_ffff {
            return Err(SolidError::invalid_input(
                OP,
                "object namespace exceeds 26 bits",
            ));
        }
        Self::delete_faces_for_keys(
            kernel,
            brep,
            faces,
            records,
            attributes,
            NotificationKeys::Namespace(namespace),
        )
    }

    /// Delete faces using the caller's actual topology identities and stores.
    /// This operation does not construct or split curves or propagate regions.
    pub fn delete_faces_with_keys(
        kernel: &mut Kernel,
        brep: &mut Brep,
        faces: &[FaceId],
        records: &mut crate::topology::topology::NotifyRecords,
        attributes: &mut AttributeStore,
        key_of: &dyn Fn(EntityRef) -> ObjectRef,
    ) -> Result<()> {
        let no_curve = |_, _| {
            Err(SolidError::invalid_input(
                OP,
                "face deletion cannot allocate curves",
            ))
        };
        let no_sources = |_| {
            Err(SolidError::invalid_input(
                OP,
                "face deletion cannot propagate regions",
            ))
        };
        Self::delete_faces_for_keys(
            kernel,
            brep,
            faces,
            records,
            attributes,
            NotificationKeys::Caller(ManifoldNotificationKeys {
                primary: key_of,
                other: key_of,
                primary_curve: &no_curve,
                other_curve: &no_curve,
                source_lists: &no_sources,
                actual_curve_identities: false,
            }),
        )
    }

    fn delete_faces_for_keys(
        kernel: &mut Kernel,
        brep: &mut Brep,
        faces: &[FaceId],
        records: &mut crate::topology::topology::NotifyRecords,
        attributes: &mut AttributeStore,
        keys: NotificationKeys<'_>,
    ) -> Result<()> {
        let mut intersector: TopologyIntersector<H> = TopologyIntersector::new(
            Some(arena_pair::brep_h(0)),
            Some(arena_pair::brep_h(0)),
            crate::math::EFF_ZERO,
            crate::math::EFF_ZERO,
        );
        let handles: Vec<H> = faces
            .iter()
            .map(|&face| arena_pair::encode(EntityRef::Face(face), false))
            .collect();
        let mut curves = Vec::new();
        let mut extra_curves = Vec::new();
        Context::with_notification_context(kernel, |k, context| {
            let mut pair = ArenaPair::new(
                brep,
                None,
                &mut curves,
                &mut extra_curves,
                records,
                attributes,
                cache_kernels(k, None, context),
                context,
                None,
                keys,
            );
            intersector.delete_faces(k, &mut pair, &handles, None)
        })?
    }

    /// Set the same explicit intersection tolerances supplied to `SmMerge`.
    /// Leaving them at zero retains the context-only intersector defaults;
    /// automatic tolerance selection belongs to the merge constructor's owner.
    pub fn set_intersection_tolerances(&mut self, distance: f64, angle_radians: f64) {
        self.intersector.set_this_approx_tol_3d(distance);
        self.intersector.set_this_ang_tol_rad(angle_radians);
    }

    /// Set `m_vTI.m_lIntersectLaminaEdges` (0 none, 1 both, 2 only the B-rep's,
    /// 3 only the other's), as `NonManifoldBoolean` and `PiecewiseMerge` do.
    pub fn set_intersect_lamina_edges(&mut self, mode: u64) {
        self.intersector.intersect_lamina_edges = mode;
    }

    /// `m_vTI.m_lIntersectLaminaEdges`.
    #[must_use]
    pub fn intersect_lamina_edges(&self) -> u64 {
        self.intersector.intersect_lamina_edges
    }

    /// `m_vTI.m_bIntersectWireEdges`.
    #[must_use]
    pub fn intersect_wire_edges(&self) -> bool {
        self.intersector.intersect_wire_edges
    }

    /// The partial-merge surface subset ([`Self::set_surface_subset`]), if any.
    #[must_use]
    pub fn surface_subset(&self) -> Option<&BTreeSet<ObjectRef>> {
        self.subset.as_ref()
    }

    /// Run the orchestration with the options held in the canonical `MergeState`.
    pub fn manifold_boolean(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Option<Brep>,
        other: &mut Option<Brep>,
        state: &mut ManifoldState,
        attributes: &mut AttributeStore,
        manifold: bool,
        operation: BooleanOperation,
        lock: Option<&mut MarkLock>,
    ) -> Result<bool> {
        if let Some(body) = primary.as_ref() {
            crate::topology::brep::p3::seed_records(&mut self.records, body, &|e| {
                self.keys.object(false, e)
            });
        }
        if let Some(body) = other.as_ref() {
            crate::topology::brep::p3::seed_records(&mut self.records, body, &|e| {
                self.keys.object(true, e)
            });
        }
        let options = self.merge.options;
        let assigned = manifold_boolean(
            kernels, primary, other, self, state, attributes, options, manifold, operation, lock,
        )?;
        if assigned
            && options.boolean_post_process
            && !options.imprinting
            && !options.imprint_and_classify_faces
            && matches!(
                operation,
                BooleanOperation::Union
                    | BooleanOperation::Difference
                    | BooleanOperation::Intersection
                    | BooleanOperation::ExclusiveOr
                    | BooleanOperation::Slice
            )
        {
            if let Some(body) = primary.as_mut() {
                // The merge has restored the result to world coordinates. Certify the
                // copied boundaries at the coordinates and tolerances the result keeps.
                crate::heal::bad_gaps::tighten_copied_edge_tolerances(
                    kernels.primary,
                    body,
                    &self.merge.intersector.copied_edges,
                )?;
            }
        }
        Ok(assigned)
    }

    /// The geometry identity used by the canonical B-rep cache, including shared
    /// owner identities. This deliberately does not compare surface values.
    pub fn surface_identity(other: &Brep, face: FaceId) -> Result<ObjectRef> {
        let surface = other
            .face(face)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::boolean(OP, BooleanFailure::FaceWithoutSurface))?;
        Ok(surface
            .owner()
            .unwrap_or_else(|| arena_identity(CacheObject::Face(face))))
    }

    /// Replace the partial-merge surface subset; an empty input clears it, as
    /// `SetSubset`. Obtain handles with [`Self::surface_identity`].
    pub fn set_surface_subset(&mut self, surfaces: &[ObjectRef]) {
        set_subset_objects(&mut self.subset, surfaces);
    }

    /// Resolve a propagation callback's source-list handle to the current merge
    /// attribute's actual list. No list contents or region flags are duplicated.
    pub fn source_regions<'a>(
        &self,
        attributes: &'a AttributeStore,
        handle: ObjectRef,
    ) -> Result<&'a [ObjectKey]> {
        let (owner, other_list) = if let Some(&source) = self.source_handles.get(&handle) {
            source
        } else if let NotificationKeys::Namespace(namespace) = self.keys {
            let kind = (handle.key.0 >> 32) & 15;
            if handle.type_code != 0
                || handle.key.0 >> 37 != u64::from(namespace)
                || (handle.key.0 >> 36) & 1 != 0
                || !(kind == 5 || kind == 6)
            {
                return Err(SolidError::invalid_input(OP, "not a source-list handle"));
            }
            let region = RegionId::from_index(handle.key.0 as u32);
            (
                self.object_key(false, MergeEntity::Region(region)),
                kind == 6,
            )
        } else {
            return Err(SolidError::invalid_input(OP, "not a source-list handle"));
        };
        let data = attributes
            .find_attribute(owner, ids::OTHER_REGION_ID)
            .and_then(|h| attributes.get(h))
            .and_then(|a| a.merge_region_data())
            .ok_or_else(|| {
                SolidError::invalid_input(OP, "source-list attribute no longer exists")
            })?;
        Ok(if other_list {
            &data.other_regions
        } else {
            &data.this_regions
        })
    }
}

struct Regions<'a> {
    body_ids: (BrepId, BrepId),
    keys: NotificationKeys<'a>,
    primary: &'a Brep,
    other: &'a Brep,
}

impl RegionLookup for Regions<'_> {
    fn resolve_region(&self, object: ObjectKey) -> Result<RegionRef<'_>> {
        if let NotificationKeys::Caller(keys) = self.keys {
            for (brep, key_of, ordinal) in
                [(self.primary, keys.primary, 0), (self.other, keys.other, 1)]
            {
                for (region_id, _) in brep.regions().iter() {
                    if key_of(EntityRef::Region(region_id)).key == object {
                        return Ok(RegionRef {
                            brep,
                            brep_id: if ordinal == 0 {
                                self.body_ids.0
                            } else {
                                self.body_ids.1
                            },
                            region_id,
                        });
                    }
                }
            }
            return Err(SolidError::invalid_input(
                OP,
                "not an operand region identity",
            ));
        }
        let NotificationKeys::Namespace(namespace) = self.keys else {
            return Err(SolidError::invalid_input(
                OP,
                "not an operand region identity",
            ));
        };
        if object.0 >> 37 != u64::from(namespace) || (object.0 >> 32) & 15 != 1 {
            return Err(SolidError::invalid_input(
                OP,
                "not an operand region identity",
            ));
        }
        let other = (object.0 >> 36) & 1 != 0;
        let brep = if other { self.other } else { self.primary };
        let region_id = RegionId::from_index(object.0 as u32);
        brep.region(region_id)?;
        Ok(RegionRef {
            brep,
            brep_id: BrepId::from_index(namespace * 2 + u32::from(other)),
            region_id,
        })
    }
}

impl ManifoldKernelAdapter<'_> {
    /// [`ManifoldIntersector::transform_brep`], or with `kept` the temporary scope's
    /// [`ManifoldIntersector::shift_brep`]: the operand moved in its live kernel with the
    /// adapter's notification records and the scope's attributes.
    fn transform_operand(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        brep: &mut Brep,
        other: bool,
        attributes: &mut AttributeStore,
        placement: &Axis2Placement,
        scale: Option<Vec3>,
        scale_tolerance: bool,
        kept: Option<&mut crate::topology::edgeuse::p3::TemporaryMove>,
    ) -> Result<()> {
        let keys = self.keys;
        let key_of = |e| keys.object(other, e);
        let k = if other {
            kernels.other.as_deref_mut().unwrap_or(kernels.primary)
        } else {
            &mut *kernels.primary
        };
        let scope = GeometryOwnerScope::new(brep, keys, other)?;
        Context::with_notification_context(k, |k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records: &mut self.records,
                attributes,
                context: Some(context),
                key_of: &key_of,
            };
            match kept {
                Some(kept) => crate::topology::brep::p5::transform_temporarily(
                    k,
                    scope.body,
                    placement,
                    scale,
                    scale_tolerance,
                    Some(&mut env),
                    kept,
                ),
                None => crate::topology::brep::p5::transform_with_notifications(
                    k,
                    scope.body,
                    placement,
                    scale,
                    scale_tolerance,
                    Some(&mut env),
                ),
            }
        })?
    }
}

impl ManifoldIntersector for ManifoldKernelAdapter<'_> {
    fn transform_brep(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        brep: &mut Brep,
        other: bool,
        attributes: &mut AttributeStore,
        placement: &Axis2Placement,
        scale: Option<Vec3>,
        scale_tolerance: bool,
    ) -> Result<()> {
        self.transform_operand(
            kernels,
            brep,
            other,
            attributes,
            placement,
            scale,
            scale_tolerance,
            None,
        )
    }

    fn shift_brep(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        brep: &mut Brep,
        other: bool,
        attributes: &mut AttributeStore,
        placement: &Axis2Placement,
        kept: &mut crate::topology::edgeuse::p3::TemporaryMove,
    ) -> Result<()> {
        self.transform_operand(
            kernels,
            brep,
            other,
            attributes,
            placement,
            None,
            true,
            Some(kept),
        )
    }

    fn intersect_insert_relate(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
    ) -> Result<()> {
        let mut subset = Vec::new();
        if let Some(selected) = &self.subset {
            for f in bp::faces(other, None)? {
                if selected.contains(&Self::surface_identity(other, f)?) {
                    subset.push(arena_pair::surface_handle(true, f));
                }
            }
            if subset.is_empty() {
                subset.push(arena_pair::unmatched_surface());
            }
        }
        self.intersector.set_subset(&subset);
        self.intersector.topology_deleted = self.topology_deleted;
        Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                Some(other),
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                kernels.other.as_deref_mut().map(|k| &mut k.context),
                self.keys,
            );
            let result = self.merge.intersector.with_intersector(
                &mut self.intersector,
                arena_pair::encode,
                arena_pair::decode,
                |ti| ti.intersect_insert_relate(k, &mut pair, arena_pair::TI_HANDLE),
            );
            self.topology_deleted = self.intersector.topology_deleted;
            // Deleted curve handles no longer appear in manager/table state. Storage
            // remains stable so surviving handles keep their identities.
            result.map(|_| ())
        })?
    }

    fn take_dropped_definition(&mut self) -> Option<SolidError> {
        self.intersector.take_dropped_definition()
    }

    fn remove_relationship(&mut self, face: FaceId, other_face: FaceId) -> Result<()> {
        self.merge.intersector.with_intersector(
            &mut self.intersector,
            arena_pair::encode,
            arena_pair::decode,
            |ti| {
                ti.remove_relationship(
                    Some(arena_pair::encode(EntityRef::Face(face), false)),
                    Some(arena_pair::encode(EntityRef::Face(other_face), true)),
                )
            },
        )
    }

    fn remate_edge(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        from: (EdgeId, EdgeId),
        to: (EdgeId, EdgeId),
    ) -> Result<()> {
        let pair_of = |(e, oe): (EdgeId, EdgeId)| {
            (
                arena_pair::encode(EntityRef::Edge(e), false),
                arena_pair::encode(EntityRef::Edge(oe), true),
            )
        };
        let (from, to) = (pair_of(from), pair_of(to));
        Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                Some(other),
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                kernels.other.as_deref_mut().map(|k| &mut k.context),
                self.keys,
            );
            self.merge.intersector.with_intersector(
                &mut self.intersector,
                arena_pair::encode,
                arena_pair::decode,
                |ti| {
                    ti.remove_relationship(Some(from.0), Some(from.1))?;
                    ti.relate(k, &mut pair, Some(to.0), Some(to.1))
                },
            )
        })?
    }

    fn close_intersection_loop(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        vertex: VertexId,
        made_new_topology: &mut bool,
        deleted: &mut (Vec<VertexId>, Vec<EdgeId>),
    ) -> Result<()> {
        let vertex = arena_pair::encode(EntityRef::Vertex(vertex), false);
        // IIREdgeBrep's MergeCurveClasses sets m_bTopologyDeleted on this same flag.
        self.intersector.topology_deleted = self.topology_deleted;
        let (mut gone_vertices, mut gone_edges) = (Vec::new(), Vec::new());
        let result = Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                Some(other),
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                kernels.other.as_deref_mut().map(|k| &mut k.context),
                self.keys,
            );
            let result = self.merge.intersector.with_intersector(
                &mut self.intersector,
                arena_pair::encode,
                arena_pair::decode,
                |ti| {
                    ti.close_intersection_loop(
                        k,
                        &mut pair,
                        Some(vertex),
                        &mut gone_vertices,
                        &mut gone_edges,
                    )
                },
            );
            self.topology_deleted = self.intersector.topology_deleted;
            *made_new_topology = result?;
            Ok(())
        });
        // SmTArray::RemoveElements compares pointers: the other B-rep's entities match
        // nothing in the primary's lists, so only primary ones are reported.
        deleted.0.extend(
            gone_vertices
                .into_iter()
                .filter_map(|h| arena_pair::deleted_vertex(h).ok()),
        );
        deleted.1.extend(
            gone_edges
                .into_iter()
                .filter_map(|h| arena_pair::deleted_edge(h).ok()),
        );
        result?
    }

    fn fix_gaps(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        single_vertices: &[VertexId],
    ) -> Result<FixedGaps> {
        let vertices: Vec<_> = single_vertices
            .iter()
            .map(|&v| arena_pair::encode(EntityRef::Vertex(v), false))
            .collect();
        Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                Some(other),
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                kernels.other.as_deref_mut().map(|k| &mut k.context),
                self.keys,
            );
            self.merge
                .intersector
                .with_intersector(
                    &mut self.intersector,
                    arena_pair::encode,
                    arena_pair::decode,
                    |ti| ti.fix_gaps(k, &mut pair, &vertices),
                )
                .and_then(|out| {
                    Ok(FixedGaps {
                        modified_topology: out.modified_topology,
                        deleted_vertices: out
                            .deleted_vertices
                            .into_iter()
                            .map(arena_pair::deleted_vertex)
                            .collect::<Result<_>>()?,
                        deleted_edges: out
                            .deleted_edges
                            .into_iter()
                            .flatten()
                            .map(arena_pair::deleted_edge)
                            .collect::<Result<_>>()?,
                    })
                })
        })?
    }

    fn delete_faces(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        attributes: &mut AttributeStore,
        faces: &[FaceId],
        keep_wires: Option<&[EdgeId]>,
    ) -> Result<()> {
        let faces: Vec<_> = faces
            .iter()
            .map(|&f| arena_pair::encode(EntityRef::Face(f), false))
            .collect();
        let keep = keep_wires.map(|edges| {
            edges
                .iter()
                .map(|&e| arena_pair::encode(EntityRef::Edge(e), false))
                .collect::<Vec<_>>()
        });
        Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                None,
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                None,
                self.keys,
            );
            self.merge.intersector.with_intersector(
                &mut self.intersector,
                arena_pair::encode,
                arena_pair::decode,
                |ti| ti.delete_faces(k, &mut pair, &faces, keep.as_deref()),
            )
        })?
    }

    fn copy_component_faces(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        source: &mut Brep,
        other: bool,
        faces: &[FaceId],
        destination: &mut Brep,
        attributes: &mut AttributeStore,
    ) -> Result<()> {
        let keys = self.keys;
        let k = if other {
            kernels.other.as_deref_mut().unwrap_or(kernels.primary)
        } else {
            &mut *kernels.primary
        };
        Context::with_notification_context(k, |k, context| {
            // A newly extracted component is a distinct native B-rep, including
            // when all its arena indices coincide with the source's indices.
            let serial = crate::topology::brep::p3::notify_serial(context, destination)?;
            let destination_key = |entity| crate::topology::brep::p3::topology_ref(serial, entity);
            let source_key = |entity| keys.object(other, entity);
            destination.set_key(destination_key(EntityRef::Brep(BrepId::from_index(0))).key);
            crate::topology::brep::p3::seed_records(&mut self.records, source, &source_key);
            crate::topology::brep::p3::seed_records(
                &mut self.records,
                destination,
                &destination_key,
            );
            let mut copy = TopologyCopy {
                vertices: p1::VertexCopy {
                    records: &mut self.records,
                    attributes,
                    source_key: &|v| source_key(EntityRef::Vertex(v)),
                    destination_key: &destination_key,
                },
                edge_source_key: &|e| source_key(EntityRef::Edge(e)),
                edge_destination_key: &|e| destination_key(EntityRef::Edge(e)),
                face_source_key: &|f| source_key(EntityRef::Face(f)),
                surface_attributes: self.surface_attributes == SurfaceAttributes::ByOwner,
                face_destination_key: &|f| destination_key(EntityRef::Face(f)),
            };
            crate::topology::brep::p7::copy_faces_with_merge(
                MergeContext::Lent(k, context),
                source,
                faces,
                destination,
                &mut Relations::default(),
                &mut copy,
            )
            .map(|_| ())
        })?
    }

    fn mapped_edges(&self) -> Result<Vec<EdgeId>> {
        Ok(self.merge.intersector.edges.mapped_primary())
    }

    fn mapped_vertices(&self) -> Result<Vec<VertexId>> {
        Ok(self.merge.intersector.vertices.mapped_primary())
    }

    fn approx_tol_3d(&self) -> f64 {
        self.intersector.this_approx_tol_3d()
    }

    fn common_edges(&self, primary: &Brep, _other: &Brep) -> Result<(Vec<EdgeId>, Vec<EdgeId>)> {
        Ok(self
            .merge
            .intersector
            .edges
            .common(bp::edges(primary, None)?))
    }

    fn common_vertices(
        &self,
        primary: &Brep,
        _other: &Brep,
    ) -> Result<(Vec<VertexId>, Vec<VertexId>)> {
        Ok(self
            .merge
            .intersector
            .vertices
            .common(bp::vertices(primary, None)?))
    }

    fn edge_mate(&self, edge: EdgeId) -> Option<EdgeId> {
        self.merge.intersector.edges.other(edge)
    }

    fn face_mate(&self, face: FaceId) -> Option<FaceId> {
        self.merge.intersector.faces.other(face)
    }

    fn other_face_mate(&self, face: FaceId) -> Option<FaceId> {
        self.merge.intersector.faces.primary(face)
    }

    fn relate_faces(
        &mut self,
        _primary: &mut Brep,
        face: FaceId,
        _other: &mut Brep,
        other_face: FaceId,
    ) -> Result<()> {
        // The face branch of Relate only records the pair; tolerance updates are
        // restricted to vertices/edges. MateMap::record performs the same checks.
        self.merge.intersector.faces.record(face, other_face)
    }

    fn fix_face_coincidence(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        face: FaceId,
        other_face: FaceId,
    ) -> Result<(Vec<FaceId>, Vec<FaceId>, bool)> {
        let check = |relations: &Relations, primary: &Brep, other: &Brep| {
            p1::check_face_coincidence(
                primary,
                other,
                face,
                other_face,
                relations.edges.primary_to_other(),
                relations.edges.other_to_primary(),
            )
        };
        let mut status = check(&self.merge.intersector, primary, other)?;
        // Not upstream (coincident_edges): edges of the two faces that join the same related vertices
        // within a certified tolerance of each other are one edge; related first, the imprint
        // below does not copy each onto the other face as a second edge between the two
        // vertices (coincident_edges).
        if matches!(status, p1::FaceCoincidenceCheck::NeedsMerge { .. }) {
            // (the mates of the two faces' edges: a relation can move only off one of them)
            let edges = &self.merge.intersector.edges;
            let mates: Vec<_> = crate::topology::topology_traverser::face_edges(primary, face)?
                .into_iter()
                .map(|pe| (pe, edges.other(pe)))
                .collect();
            let other_mates: Vec<_> =
                crate::topology::topology_traverser::face_edges(other, other_face)?
                    .into_iter()
                    .map(|oe| (oe, edges.primary(oe)))
                    .collect();
            if crate::boolean::merge::coincident_edges::relate_coincident_edges_with_kernel(
                kernels.primary,
                primary,
                other,
                face,
                other_face,
                &mut self.merge.intersector,
            )? > 0
            {
                // A relation moved off a common edge (#24090) leaves the classification's
                // list of common edges stale: it starts again, as after a topology change.
                let edges = &self.merge.intersector.edges;
                let moved = mates
                    .iter()
                    .any(|&(pe, mate)| mate.is_some_and(|m| edges.other(pe) != Some(m)))
                    || other_mates
                        .iter()
                        .any(|&(oe, mate)| mate.is_some_and(|m| edges.primary(oe) != Some(m)));
                if moved {
                    return Ok((vec![face], vec![other_face], true));
                }
                status = check(&self.merge.intersector, primary, other)?;
            }
        }
        let p1::FaceCoincidenceCheck::NeedsMerge { edge_counts } = status else {
            return Ok((vec![face], vec![other_face], false));
        };
        // `m_vTI.MergeCoincidentSurfaces(pBrepFace->GetSurface(), pOtherFace->GetSurface(),
        // rBrepFaces, rOtherFaces)` (a failing status is returned as is)
        let (surface, other_surface) = (
            arena_pair::surface_handle(false, face),
            arena_pair::surface_handle(true, other_face),
        );
        self.intersector.topology_deleted = self.topology_deleted;
        let merged = Context::with_notification_context(kernels.primary, |k, context| {
            let mut pair = ArenaPair::new(
                primary,
                Some(other),
                &mut self.curves,
                &mut self.extra_curves,
                &mut self.records,
                attributes,
                cache_kernels(k, kernels.other.as_deref(), context),
                context,
                kernels.other.as_deref_mut().map(|k| &mut k.context),
                self.keys,
            );
            let result = self.merge.intersector.with_intersector(
                &mut self.intersector,
                arena_pair::encode,
                arena_pair::decode,
                |ti| {
                    ti.merge_coincident_surfaces(
                        k,
                        &mut pair,
                        surface,
                        other_surface,
                        Some(arena_pair::TI_HANDLE),
                    )
                },
            );
            self.topology_deleted = self.intersector.topology_deleted;
            // a curve identity the caller's keys refused during an edit (no rollback)
            match pair.take_identity_failure() {
                Some(refused) => Err(refused),
                None => result,
            }
        })??;
        // (the temporary curves stay in the adapter's stores: handles are stable)
        let faces = merged
            .faces
            .into_iter()
            .map(|h| arena_pair::merged_face(h, false))
            .collect::<Result<Vec<_>>>()?;
        let other_faces = merged
            .other_faces
            .into_iter()
            .map(|h| arena_pair::merged_face(h, true))
            .collect::<Result<Vec<_>>>()?;
        let changed = p1::finish_face_coincidence(primary, other, edge_counts)?;
        Ok((faces, other_faces, changed))
    }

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
    ) -> Result<()> {
        let keys = self.keys;
        let source_key = |id| keys.object(true, EntityRef::Vertex(id));
        let destination_key = |entity| keys.object(false, entity);
        let edge_source = |edge| keys.object(true, EntityRef::Edge(edge));
        let edge_destination = |edge| keys.object(false, EntityRef::Edge(edge));
        let face_source = |face| keys.object(true, EntityRef::Face(face));
        let face_destination = |face| keys.object(false, EntityRef::Face(face));
        let mut copy = TopologyCopy {
            vertices: p1::VertexCopy {
                records: &mut self.records,
                attributes,
                source_key: &source_key,
                destination_key: &destination_key,
            },
            edge_source_key: &edge_source,
            edge_destination_key: &edge_destination,
            face_source_key: &face_source,
            surface_attributes: self.surface_attributes == SurfaceAttributes::ByOwner,
            face_destination_key: &face_destination,
        };
        p5::process_wires_and_shell_vertices_with_kernels(
            kernels.primary,
            kernels.other.as_deref_mut(),
            primary,
            other,
            &mut state.primary_marks,
            &mut state.other_marks,
            &mut self.merge.intersector,
            &mut copy,
            operation,
            primary_mark,
            other_mark,
            keep,
        )
    }

    fn make_faceuse(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        faceuse: FaceuseId,
        original_region: Option<RegionId>,
    ) -> Result<MadeFaceuse> {
        self.make_faceuse_precomputed(
            kernels,
            primary,
            other,
            attributes,
            faceuse,
            original_region,
            None,
        )
    }

    fn make_faceuse_precomputed(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        other: &mut Brep,
        attributes: &mut AttributeStore,
        faceuse: FaceuseId,
        original_region: Option<RegionId>,
        precomputed: Option<&mut p2::MakeFaceusePrecomputed>,
    ) -> Result<MadeFaceuse> {
        let keys = self.keys;
        let vertex_source = |id| keys.object(true, EntityRef::Vertex(id));
        let destination = |entity| keys.object(false, entity);
        let edge_source = |edge| keys.object(true, EntityRef::Edge(edge));
        let edge_destination = |edge| keys.object(false, EntityRef::Edge(edge));
        let face_source = |face| keys.object(true, EntityRef::Face(face));
        let face_destination = |face| keys.object(false, EntityRef::Face(face));
        let mut copy = TopologyCopy {
            vertices: p1::VertexCopy {
                records: &mut self.records,
                attributes,
                source_key: &vertex_source,
                destination_key: &destination,
            },
            edge_source_key: &edge_source,
            edge_destination_key: &edge_destination,
            face_source_key: &face_source,
            surface_attributes: self.surface_attributes == SurfaceAttributes::ByOwner,
            face_destination_key: &face_destination,
        };
        // New topology is made with the primary context; copies notify through the
        // other operand's (or the shared) context.
        let ctx = match kernels.other.as_deref_mut() {
            Some(o) => MergeContext::Split(kernels.primary, Some(&mut o.context)),
            None => MergeContext::Shared(kernels.primary),
        };
        let mut faces = Vec::new();
        let made = p2::make_faceuse_with_precomputed(
            ctx,
            primary,
            other,
            faceuse,
            original_region,
            &mut self.merge.intersector,
            &mut copy,
            Some(&mut faces),
            precomputed,
        )?;
        Ok(MadeFaceuse {
            old_region: made.old_region,
            new_region: made.new_region,
            faces,
        })
    }

    fn find_region_of_other_face(
        &mut self,
        k: &Kernel,
        primary: &mut Brep,
        other: &mut Brep,
        faceuse: FaceuseId,
    ) -> Result<Option<RegionId>> {
        p1::find_brep_region_of_other_face(
            k,
            primary,
            other,
            faceuse,
            self.merge.intersector.edges.other_to_primary(),
        )
    }

    fn find_region_of_other_face_with_void(
        &mut self,
        k: &Kernel,
        primary: &mut Brep,
        other: &mut Brep,
        faceuse: FaceuseId,
        required_void: Option<bool>,
    ) -> Result<Option<RegionId>> {
        let MatedRegions::Constrained { differed } = self.mated_regions else {
            let found = self.find_region_of_other_face(k, primary, other, faceuse)?;
            // A region none of the face's mated edges share was read wrong at one edge, and
            // the merge cannot get past it (SolidCraft#19326). When a face is placed on the
            // wrong void/solid side of the operation, recheck with clear-angle mated edges
            // and point classification before moving it, so genuine void-space partition faces
            // stay in void (#30925, #30927).
            let Some(region) = found else {
                return Ok(None);
            };
            if !self.recheck_mated_regions {
                return Ok(found);
            }
            if p1::region_cannot_take_face(
                primary,
                other,
                faceuse,
                &self.merge.intersector,
                region,
            )? {
                let shared = p1::find_brep_region_of_other_face_with_void(
                    k,
                    primary,
                    other,
                    faceuse,
                    self.merge.intersector.edges.other_to_primary(),
                    required_void,
                )?;
                return Ok(shared.or(found));
            }
            if self.merge.intersection_loop_closed != Some(false) {
                if let Some(want) = required_void {
                    if let Some(confirmed) = p1::recheck_wrong_void_region(
                        k,
                        primary,
                        other,
                        faceuse,
                        &self.merge.intersector,
                        region,
                        want,
                    )? {
                        return Ok(Some(confirmed));
                    }
                }
            }
            return Ok(found);
        };
        let found = p1::find_brep_region_of_other_face_with_void(
            k,
            primary,
            other,
            faceuse,
            self.merge.intersector.edges.other_to_primary(),
            required_void,
        )?;
        // Only the first difference is asked: from there on the two unions are not the same.
        if !differed {
            let plain = k
                .contact_readings()
                .only_asking(|| self.find_region_of_other_face(k, primary, other, faceuse));
            let differed = match plain {
                Ok(plain) => plain != found,
                Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                    return Err(e)
                }
                Err(_) => true,
            };
            self.mated_regions = MatedRegions::Constrained { differed };
        }
        Ok(found)
    }
    fn placed_by_rule(&self) -> bool {
        self.mated_regions == MatedRegions::Constrained { differed: true }
    }
    fn set_intersection_loop_closed(&mut self, closed: bool) {
        self.merge.intersection_loop_closed = Some(closed);
    }

    fn propagate_regions(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &Brep,
        other: &Brep,
        attributes: &mut AttributeStore,
        operation: BooleanOperation,
    ) -> Result<()> {
        let mut regions = Vec::new();
        for id in bp::regions(primary, None)? {
            let source_lists = match self.keys {
                NotificationKeys::Namespace(namespace) => [5, 6].map(|kind| ObjectRef {
                    key: key(namespace, false, kind, id.index()),
                    type_code: 0,
                }),
                NotificationKeys::Caller(keys) => (keys.source_lists)(id)?,
            };
            let owner = self.object_key(false, MergeEntity::Region(id));
            for (handle, other_list) in source_lists.into_iter().zip([false, true]) {
                if handle.type_code != 0 || self.records.contains_key(&handle.key) {
                    return Err(SolidError::invalid_input(
                        OP,
                        "source-list handle aliases an object",
                    ));
                }
                if self
                    .source_handles
                    .get(&handle)
                    .is_some_and(|value| *value != (owner, other_list))
                {
                    return Err(SolidError::invalid_input(
                        OP,
                        "source-list handles are not distinct",
                    ));
                }
                self.source_handles.insert(handle, (owner, other_list));
            }
            regions.push(p1::RegionPropagation {
                region: ObjectRef {
                    key: self.object_key(false, MergeEntity::Region(id)),
                    type_code: REGION_TYPE,
                },
                is_void: primary.region(id)?.is_void() == 1,
                source_lists,
            });
        }
        let lookup = Regions {
            body_ids: self.body_ids,
            keys: self.keys,
            primary,
            other,
        };
        p1::propagate_other_src_region_attribs(
            &regions,
            attributes,
            Some(&mut kernels.primary.context),
            operation,
            Some(&lookup),
        )
    }

    fn post_process(
        &mut self,
        kernels: &mut BooleanKernels<'_>,
        primary: &mut Brep,
        attributes: &mut AttributeStore,
        state: &ManifoldState,
        check_all_edges: bool,
    ) -> Result<()> {
        // Move, rather than clone, the canonical relationships through the existing
        // cleanup API, restoring them on both success and failure.
        let cleanup = p1::CleanupRelations {
            edges: state.intersection_edges.clone(),
            vertices: state.intersection_vertices.clone(),
            mates: std::mem::take(&mut self.merge.intersector),
            ..p1::CleanupRelations::default()
        };
        // The cleanup's deletions notify on the merge's records, attributes and names, as
        // every other edit of the merge (upstream: the objects' own attributes).
        let keys = self.keys;
        let key_of = move |e: EntityRef| keys.object(false, e);
        let records = &mut self.records;
        let result = Context::with_notification_context(kernels.primary, |k, context| {
            let mut env = crate::topology::edge::NotifyEnv {
                records,
                attributes,
                context: Some(context),
                key_of: &key_of,
            };
            p1::boolean_post_process_with_notifications(
                k,
                primary,
                &cleanup,
                check_all_edges,
                Some(&mut env),
            )?;
            p1::place_vertices_on_face_corners(k, primary, &cleanup.vertices, &mut env)
        })
        .and_then(|r| r);
        self.merge.intersector = cleanup.mates;
        result
    }

    fn object_key(&self, other: bool, entity: MergeEntity) -> ObjectKey {
        let entity = match entity {
            MergeEntity::Region(id) => EntityRef::Region(id),
            MergeEntity::Face(id) => EntityRef::Face(id),
            MergeEntity::Edge(id) => EntityRef::Edge(id),
            MergeEntity::Vertex(id) => EntityRef::Vertex(id),
        };
        self.keys.object(other, entity).key
    }

    fn excluded_surface(&self, other: &Brep, face: FaceId) -> Result<bool> {
        match &self.subset {
            Some(subset) => Ok(!subset.contains(&Self::surface_identity(other, face)?)),
            None => Ok(false),
        }
    }

    fn clear_topology_deleted(&mut self) {
        self.topology_deleted = false;
        self.intersector.topology_deleted = false;
    }

    fn topology_deleted(&self) -> bool {
        self.topology_deleted
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::attribute::{Attribute, Behavior};
    use crate::geom::context::NotifyCallback;
    use crate::geom::object::NotifyOperation;
    use crate::math::Vec3;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::topology_traverser::Entity;
    use crate::topology::{
        Edge, Edgeuse, EdgeuseId, EdgeuseOwner, Faceuse, Loopuse, LoopuseStart, Region, Vertexuse,
        VertexuseId, VertexuseOwner,
    };
    use std::sync::{Arc, Mutex};

    fn face(b: &mut Brep) -> FaceId {
        let shell = b.add_shell().unwrap();
        b.add_face(shell).unwrap()
    }

    #[test]
    fn close_intersection_loop_runs_the_co_ported_intersector() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut k = Kernel::default();
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let mut a = Brep::new();
        let v = a
            .add_vertex_record(crate::topology::Vertex::default())
            .unwrap();
        let mut b = Brep::new();
        let mut made = true;
        let mut deleted = (Vec::new(), Vec::new());
        // An unmated vertex is p2's NER early return; the flag is left alone and
        // nothing is deleted.
        let error = adapter
            .close_intersection_loop(
                &mut kernels,
                &mut a,
                &mut b,
                &mut AttributeStore::new(),
                v,
                &mut made,
                &mut deleted,
            )
            .unwrap_err();
        assert_eq!(error.sm_status(), Some(crate::error::SM_ERR_NULL_POINTER));
        assert_eq!(error.kind(), crate::error::ErrorKind::Failed);
        assert!(made);
        assert!(deleted.0.is_empty() && deleted.1.is_empty());
        assert!(!adapter.topology_deleted());
    }

    /// The attempts `solve_with_face_caches` makes for the edge/B-rep solve of `edge`
    /// against its own B-rep, and the solve's count of answers; `after` runs after the
    /// solve of each attempt, with its number (#26689).
    fn edge_brep_solve_attempts(
        k: &mut Kernel,
        brep: &mut Brep,
        edge: EdgeId,
        mut after: impl FnMut(&Kernel, usize) -> Result<()>,
    ) -> (usize, Result<usize>) {
        use crate::boolean::topology_intersector::p1::{solve_with_face_caches, IntersectorBrep};
        use crate::geom::global_solver::{SolutionRequested, SolverOperation};
        use crate::intersect::topology_solver::p1::{CurveRef, TopologySolver};
        use crate::intersect::topology_solver::p2::TopologySolveOptions;
        use crate::math::BIG_DOUBLE;

        Context::with_notification_context(k, |k, context| {
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let mut records = crate::topology::topology::NotifyRecords::new();
            let mut attrs = AttributeStore::new();
            let settings = cache_kernels(k, None, context);
            let mut pair = ArenaPair::new(
                &mut *brep,
                None,
                &mut curves,
                &mut extra,
                &mut records,
                &mut attrs,
                settings,
                context,
                None,
                NotificationKeys::Namespace(4),
            );
            let target = arena_pair::brep_h(0);
            let edge = arena_pair::encode(EntityRef::Edge(edge), false);
            let old_edit = pair.set_editing_enabled(target, false)?;
            let mut attempts = 0_usize;
            let solved = solve_with_face_caches(k, &mut pair, |objects| {
                attempts += 1;
                let curve = objects.edge_curve(edge)?.unwrap();
                let interval = objects.edge_interval(edge)?;
                let solved = TopologySolver::brep_curve_solve(
                    k,
                    objects,
                    Some(target),
                    CurveRef {
                        curve: objects.curve(curve)?,
                        handle: curve,
                    },
                    &interval,
                    TopologySolveOptions {
                        operation: SolverOperation::Intersect,
                        requested: SolutionRequested::All,
                        tolerance_3d: objects.edge_tolerance(edge)?,
                        best_answer_so_far_sq: BIG_DOUBLE,
                        opt_vectors: &[],
                    },
                );
                after(k, attempts)?;
                solved
            });
            pair.set_editing_enabled(target, old_edit)?;
            Ok((attempts, solved.map(|s| s.as_slice().len())))
        })
        .and_then(|out| out)
        .unwrap()
    }

    // #26689: an edge/B-rep solve asks for the cache of each face its curve's box meets,
    // first its state (the fast-drop face test), then its tree. One attempt per request
    // made 2n + 1 attempts for n faces; now one attempt asks for the states of all of
    // them, the next for their trees, and the third has them, however many faces.
    #[test]
    fn an_edge_brep_solve_asks_for_its_face_caches_together() {
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let mut brep = create_cylinder(&mut k, Vec3::ZERO, 3.0, 10.0).unwrap();
        k.context.set_doing_boolean(true);
        let mut most = 0_usize;
        let edges: Vec<EdgeId> = brep.edges().ids().collect();
        for edge in edges {
            let (attempts, solved) =
                edge_brep_solve_attempts(&mut k, &mut brep, edge, |_, _| Ok(()));
            // the edge lies on its own B-rep: the solve finds it
            assert!(solved.unwrap() > 0, "edge {edge:?}");
            assert!(attempts <= 3, "edge {edge:?}: {attempts} attempts");
            most = most.max(attempts);
        }
        // two states, two trees: three attempts (not five) on a cylinder's rim
        assert_eq!(most, 3);
    }

    // #26689: an attempt goes on past its cache requests, so it can also be cancelled; the
    // cancel ends the solve at once, not after the caches and another attempt
    #[test]
    fn an_edge_brep_solve_stops_at_a_cancel_after_its_cache_requests() {
        use crate::kernel::CancelToken;
        use crate::primitive::api_primitives::create_cylinder;

        let mut k = Kernel::default();
        let mut brep = create_cylinder(&mut k, Vec3::ZERO, 3.0, 10.0).unwrap();
        k.context.set_doing_boolean(true);
        let edges: Vec<EdgeId> = brep.edges().ids().collect();
        for edge in edges {
            let token = CancelToken::new();
            k.set_cancel_token(token.clone());
            let (attempts, solved) = edge_brep_solve_attempts(&mut k, &mut brep, edge, |k, _| {
                token.cancel();
                k.check_cancelled("an_edge_brep_solve_stops_at_a_cancel")
            });
            assert_eq!(attempts, 1, "edge {edge:?}");
            assert!(
                matches!(solved, Err(SolidError::Cancelled { .. })),
                "edge {edge:?}: {solved:?}"
            );
        }
    }

    #[test]
    fn canonical_relationships_drive_lists_and_face_helpers() {
        let mut adapter = KernelManifoldIntersector::new(7).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let v0 = a.add_vertex(Vec3::X).unwrap();
        let v1 = a.add_vertex(Vec3::Y).unwrap();
        let e0 = a.add_edge(v0, v1).unwrap();
        let e1 = a.add_edge(v1, v0).unwrap();
        adapter
            .merge
            .intersector
            .vertices
            .record(v1, VertexId::from_index(0))
            .unwrap();
        adapter
            .merge
            .intersector
            .vertices
            .record(v0, VertexId::from_index(1))
            .unwrap();
        adapter
            .merge
            .intersector
            .edges
            .record(e1, EdgeId::from_index(0))
            .unwrap();
        adapter
            .merge
            .intersector
            .edges
            .record(e0, EdgeId::from_index(1))
            .unwrap();
        assert_eq!(adapter.mapped_edges().unwrap(), [e1, e0]);
        assert_eq!(adapter.mapped_vertices().unwrap(), [v1, v0]);
        assert_eq!(
            adapter.common_edges(&a, &b).unwrap(),
            (
                vec![e0, e1],
                vec![EdgeId::from_index(1), EdgeId::from_index(0)]
            )
        );
        assert_eq!(adapter.common_vertices(&a, &b).unwrap().0, [v0, v1]);
        assert_eq!(adapter.edge_mate(e0), Some(EdgeId::from_index(1)));
        let f = face(&mut a);
        let of = face(&mut b);
        adapter.relate_faces(&mut a, f, &mut b, of).unwrap();
        assert_eq!(adapter.face_mate(f), Some(of));
        assert!(adapter
            .relate_faces(&mut a, f, &mut b, FaceId::from_index(8))
            .is_err());
        assert_eq!(adapter.face_mate(f), Some(of));
        assert_eq!(
            adapter
                .fix_face_coincidence(
                    &mut BooleanKernels {
                        primary: &mut Kernel::default(),
                        other: None
                    },
                    &mut a,
                    &mut b,
                    &mut AttributeStore::new(),
                    f,
                    of
                )
                .unwrap(),
            (vec![f], vec![of], false)
        );
        let r = a
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        assert_eq!(
            adapter
                .find_region_of_other_face(
                    &Kernel::default(),
                    &mut a,
                    &mut b,
                    FaceuseId::from_index(u32::MAX)
                )
                .unwrap(),
            Some(r)
        );
    }

    // Use both ends of an edge as a closed boundary, so the face helper really
    // visits a non-empty loop. The degenerate face needs no surface evaluation.
    fn face_on_wire(b: &mut Brep, edge: EdgeId) -> (FaceId, FaceuseId) {
        let f = face(b);
        let fu = b
            .add_faceuse_record(Faceuse {
                face: Some(f),
                shell: Some(b.face(f).unwrap().shell),
                ..Faceuse::default()
            })
            .unwrap();
        b.face_mut(f).unwrap().faceuse = Some(fu);
        let lu = b
            .add_loopuse_record(Loopuse {
                faceuse: Some(fu),
                ..Loopuse::default()
            })
            .unwrap();
        b.faceuse_mut(fu).unwrap().loopuses.push(lu);
        let uses = b.edge(edge).unwrap().edgeuses.clone();
        for (&eu, &next) in uses.iter().zip(uses.iter().cycle().skip(1)) {
            let data = b.edgeuse_mut(eu).unwrap();
            data.owner = EdgeuseOwner::Loopuse(Some(lu));
            data.ccw = Some(next);
            data.cw = Some(next);
        }
        b.loopuse_mut(lu).unwrap().start = LoopuseStart::Edgeuse(uses.first().copied());
        (f, fu)
    }

    #[test]
    fn coincidence_uses_each_operand_edge_map_direction() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let edge = wire(&mut a);
        wire(&mut b); // Offset the other arena's boundary id: 0 -> 1.
        let other_edge = wire(&mut b);
        assert_ne!(edge, other_edge);
        adapter
            .merge
            .intersector
            .edges
            .record(edge, other_edge)
            .unwrap();
        let (f, _) = face_on_wire(&mut a, edge);
        let (of, _) = face_on_wire(&mut b, other_edge);
        assert_eq!(
            adapter
                .fix_face_coincidence(
                    &mut BooleanKernels {
                        primary: &mut Kernel::default(),
                        other: None
                    },
                    &mut a,
                    &mut b,
                    &mut AttributeStore::new(),
                    f,
                    of
                )
                .unwrap(),
            (vec![f], vec![of], false)
        );
    }

    /// Faces whose edges are not mated reach `MergeCoincidentSurfaces` itself (it was
    /// an `UNPORTED(boolean.topology_intersector_p3)` stub): these faces have no
    /// surfaces, which that merge refuses as upstream's unchecked dereference.
    #[test]
    fn unmated_faces_reach_the_coincident_surface_merge() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let edge = wire(&mut a);
        let other_edge = wire(&mut b);
        let (f, _) = face_on_wire(&mut a, edge);
        let (of, _) = face_on_wire(&mut b, other_edge);
        let err = adapter
            .fix_face_coincidence(
                &mut BooleanKernels {
                    primary: &mut Kernel::default(),
                    other: None,
                },
                &mut a,
                &mut b,
                &mut AttributeStore::new(),
                f,
                of,
            )
            .unwrap_err();
        assert!(!err.is_unported(), "{err:?}");
        assert!(matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
    }

    /// A diagonal strip lies on z = 2x(1-x). Leaving out an edge whose projection was
    /// refused would let the merge continue with only part of the boundary.
    #[test]
    fn coincidence_propagates_a_refused_projection() {
        use crate::error::intersect::IntersectFailure::{
            self, EmptyDomain, MoveNotProved, NotFinite, NotSetUp, UvPolygonNotInDomain,
        };
        use crate::intersect::surface_drop_lib::p2::REFUSE_AFTER_PIECE;
        use crate::nurbs::{b_spline_surface::BSplineSurface, math::CPoint};
        use crate::surface::surface::Surface;
        use crate::topology::brep::sheet::sheet_on;
        let project =
            |cause: Option<IntersectFailure>, offset: f64, other: bool, overhang: bool| {
                let mut k = Kernel::default();
                let patch = |net: &[Vec<CPoint>]| {
                    Surface::from(
                        BSplineSurface::from_data(
                            2,
                            1,
                            2,
                            1,
                            5,
                            3,
                            net,
                            &[0., 0., 0., 1., 1., 1.],
                            &[0., 0., 1., 1.],
                        )
                        .unwrap(),
                    )
                };
                let row = |x, z| vec![CPoint::new(x, 0., z, 1.), CPoint::new(x, 1., z, 1.)];
                let arch = patch(&[row(0., 0.), row(0.5, 1.), row(1., 0.)]);
                let row = |x, z| {
                    let y = if overhang { 4. * x - 0.75 } else { x };
                    vec![
                        CPoint::new(x, y, z + offset, 1.),
                        CPoint::new(x, y + 0.125, z + offset, 1.),
                    ]
                };
                let strip = patch(&[row(0.25, 0.375), row(0.5, 0.625), row(0.75, 0.375)]);
                let (strip, arch) = if other { (arch, strip) } else { (strip, arch) };
                let (mut a, f) = sheet_on(&mut k, strip, 1e-6).unwrap();
                let (mut b, of) = sheet_on(&mut k, arch, 1e-6).unwrap();
                a.set_editing_enabled(true);
                b.set_editing_enabled(true);
                k.context.set_doing_boolean(true);
                let mut adapter = KernelManifoldIntersector::new(0).unwrap();
                REFUSE_AFTER_PIECE.set(cause.map(|e| (0, e)));
                let r = adapter.fix_face_coincidence(
                    &mut BooleanKernels {
                        primary: &mut k,
                        other: None,
                    },
                    &mut a,
                    &mut b,
                    &mut AttributeStore::new(),
                    f,
                    of,
                );
                assert!(REFUSE_AFTER_PIECE.take().is_none(), "no flush: {r:?}");
                r
            };
        for other in [false, true] {
            let clear = project(None, 0.001, other, false).unwrap();
            assert_eq!(clear, (vec![], vec![], false));
            for reason in [NotFinite, EmptyDomain] {
                // On an overhang the midpoint lies beyond the arch, but the
                // start still contributes a boundary. Check both operand orders.
                for overhang in [false, true] {
                    let error = project(Some(reason), 0., other, overhang).unwrap_err();
                    assert_eq!(error.intersect_failure(), Some(&reason), "{error:?}");
                }
                assert_eq!(project(Some(reason), 0.001, other, false).unwrap(), clear);
            }
        }
        // An ordinary miss is free to fall back to the base tracer, and so is a trace that
        // could not be proved inside the domain, as before that proof was asked for.
        for reason in [NotSetUp, UvPolygonNotInDomain, MoveNotProved { budget: 0. }] {
            assert_eq!(
                project(Some(reason), 0., false, false).unwrap(),
                project(None, 0., false, false).unwrap()
            );
        }
    }

    #[test]
    fn region_lookup_uses_other_to_primary_edge_mates() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let r = a
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        a.add_region_record(Region {
            in_brep: true,
            ..Region::default()
        })
        .unwrap();
        let edge = wire(&mut a);
        let eu = *a.edge(edge).unwrap().edgeuses.first().unwrap();
        let shell = crate::topology::edgeuse::p1::shell(&a, eu)
            .unwrap()
            .unwrap();
        a.shell_mut(shell).unwrap().region = Some(r);
        wire(&mut b); // Disjoint lookup keys between the two map directions.
        let other_edge = wire(&mut b);
        let (_, other_fu) = face_on_wire(&mut b, other_edge);
        adapter
            .merge
            .intersector
            .edges
            .record(edge, other_edge)
            .unwrap();
        assert_eq!(
            adapter
                .find_region_of_other_face(&Kernel::default(), &mut a, &mut b, other_fu)
                .unwrap(),
            Some(r)
        );
    }

    #[test]
    fn cleanup_restores_the_same_mates_on_both_result_exits() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let v = VertexId::from_index(u32::MAX);
        adapter.merge.intersector.vertices.record(v, v).unwrap();
        adapter
            .merge
            .intersector
            .faces
            .record(FaceId::from_index(0), FaceId::from_index(2))
            .unwrap();
        let mut primary = Brep::new();
        let mut k = Kernel::default();
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let mut state = ManifoldState::default();
        adapter
            .post_process(
                &mut kernels,
                &mut primary,
                &mut AttributeStore::default(),
                &state,
                false,
            )
            .unwrap();
        state.intersection_vertices.push(v);
        assert!(adapter
            .post_process(
                &mut kernels,
                &mut primary,
                &mut AttributeStore::default(),
                &state,
                false,
            )
            .is_err());
        assert_eq!(adapter.merge.intersector.vertices.other(v), Some(v));
        assert_eq!(
            adapter.face_mate(FaceId::from_index(0)),
            Some(FaceId::from_index(2))
        );
    }

    type Notice = (NotifyOperation, ObjectRef, [Option<ObjectRef>; 3]);
    #[derive(Debug)]
    struct Notices(Arc<Mutex<Vec<Notice>>>);
    impl NotifyCallback for Notices {
        fn execute(
            &mut self,
            op: NotifyOperation,
            caller: ObjectRef,
            d1: Option<ObjectRef>,
            d2: Option<ObjectRef>,
            d3: Option<ObjectRef>,
        ) -> Result<()> {
            self.0.lock().unwrap().push((op, caller, [d1, d2, d3]));
            Ok(())
        }
    }

    #[test]
    fn region_propagation_uses_live_regions_attributes_and_primary_callback() {
        let mut adapter = KernelManifoldIntersector::new(10).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let r = a
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        let o = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        a.region_mut(r).unwrap().set_is_void(0);
        b.region_mut(o).unwrap().set_is_void(0);
        let rk = adapter.object_key(false, MergeEntity::Region(r));
        let ok = adapter.object_key(true, MergeEntity::Region(o));
        let lookup = Regions {
            body_ids: (BrepId::from_index(20), BrepId::from_index(21)),
            keys: NotificationKeys::Namespace(10),
            primary: &a,
            other: &b,
        };
        assert_ne!(
            lookup.resolve_region(rk).unwrap().brep_id,
            lookup.resolve_region(ok).unwrap().brep_id
        );
        assert!(lookup.resolve_region(ObjectKey(0)).is_err());
        let mut attrs = AttributeStore::new();
        let h = attrs.insert(Attribute::merge_region(rk, 0, ok, 0)).unwrap();
        attrs.add_attribute(rk, h).unwrap();
        let color_id = 81;
        let color = attrs
            .insert(Attribute::color(color_id, Vec3::Y, Behavior::Copy))
            .unwrap();
        attrs.add_attribute(ok, color).unwrap();
        for (kind, expected) in [(5, rk), (6, ok)] {
            assert_eq!(
                adapter
                    .source_regions(
                        &attrs,
                        ObjectRef {
                            key: key(10, false, kind, r.index()),
                            type_code: 0
                        }
                    )
                    .unwrap(),
                [expected]
            );
        }
        let mut k = Kernel::default();
        let mut other_k = Kernel::default();
        let primary_notices = Arc::new(Mutex::new(Vec::new()));
        let other_notices = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(Notices(primary_notices.clone()))));
        other_k
            .context
            .set_user_notify_callback(Some(Box::new(Notices(other_notices.clone()))));
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: Some(&mut other_k),
        };
        adapter
            .propagate_regions(&mut kernels, &a, &b, &mut attrs, BooleanOperation::Merge)
            .unwrap();
        assert!(attrs.find_attribute(rk, ids::OTHER_REGION_ID).is_none());
        assert!(attrs.find_attribute(rk, color_id).is_some());
        assert!(attrs.find_attribute(ok, color_id).is_some());
        let notices = primary_notices.lock().unwrap();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].0, NotifyOperation::RegPropagation);
        assert_eq!(notices[0].1.key, rk);
        assert_eq!(notices[0].2[0].unwrap().key, key(10, false, 5, r.index()));
        assert_eq!(notices[0].2[1].unwrap().key, key(10, false, 6, r.index()));
        assert_eq!(notices[0].2[2].unwrap().key, rk);
        assert!(other_notices.lock().unwrap().is_empty());
        drop(notices);
        // Upstream compares IsVoid() to TRUE, rather than treating every nonzero
        // state as void. Unknown must still propagate and issue its notification.
        a.region_mut(r).unwrap().set_is_void(-1);
        let merge = attrs.insert(Attribute::merge_region(rk, 0, ok, 0)).unwrap();
        attrs.add_attribute(rk, merge).unwrap();
        adapter
            .propagate_regions(&mut kernels, &a, &b, &mut attrs, BooleanOperation::Merge)
            .unwrap();
        assert!(attrs.find_attribute(rk, color_id).is_some());
        assert_eq!(primary_notices.lock().unwrap().len(), 2);
    }

    #[test]
    fn newly_partial_intersector_stages_restore_the_live_mates_on_error() {
        let mut adapter = KernelManifoldIntersector::new(3).unwrap();
        adapter.set_intersection_tolerances(1e-9, 0.3);
        let mut a = Brep::default();
        let mut b = Brep::default();
        let f = face(&mut a);
        let of = face(&mut b);
        let v = a.add_vertex(Vec3::ZERO).unwrap();
        let ov = b.add_vertex(Vec3::X).unwrap();
        adapter.relate_faces(&mut a, f, &mut b, of).unwrap();
        adapter.merge.intersector.vertices.record(v, ov).unwrap();
        assert!(adapter
            .remove_relationship(f, FaceId::from_index(of.index() + 1))
            .is_err());
        assert_eq!(adapter.face_mate(f), Some(of));
        adapter.remove_relationship(f, of).unwrap();
        assert_eq!(adapter.face_mate(f), None);
        assert_eq!(adapter.merge.intersector.faces.primary(of), None);
        assert_eq!(adapter.merge.intersector.vertices.primary(ov), Some(v));
        let mut k = Kernel::default();
        let mut attrs = AttributeStore::default();
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        let out = adapter
            .fix_gaps(&mut kernels, &mut a, &mut b, &mut attrs, &[v])
            .unwrap();
        assert!(!out.modified_topology);
        adapter
            .delete_faces(&mut kernels, &mut a, &mut attrs, &[], Some(&[]))
            .unwrap();
        // (SmBrep::GetFaces is wired since #274, so the walk now reaches the test's
        // surface-less faces, which upstream dereferences)
        let err = adapter
            .intersect_insert_relate(&mut kernels, &mut a, &mut b, &mut attrs)
            .unwrap_err();
        assert!(
            matches!(
                err,
                SolidError::InvalidInput {
                    operation: "boolean::topology_intersector::p2::intersect_topology",
                    ..
                }
            ),
            "{err:?}"
        );
        assert!(adapter.intersector.proto_topology_manager().is_some());
        assert_eq!(adapter.merge.intersector.vertices.other(v), Some(ov));
        assert_eq!(adapter.merge.intersector.vertices.primary(ov), Some(v));
        assert_eq!(adapter.mapped_vertices().unwrap(), [v]);
    }

    #[test]
    fn notification_scope_preserves_marks_and_both_operand_callbacks_on_error() {
        use crate::boolean::topology_intersector::p1::IntersectorBrep;
        let mut k = Kernel::default();
        let mut other_k = Kernel::default();
        k.context.set_doing_boolean(true);
        let mut lock = MarkLock::new(
            std::slice::from_mut(&mut k.context),
            0,
            crate::geom::context::ALL_MARKS,
        )
        .unwrap();
        let mark = lock.mark_type();
        let primary_events = Arc::new(Mutex::new(Vec::new()));
        let other_events = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(Notices(primary_events.clone()))));
        other_k
            .context
            .set_user_notify_callback(Some(Box::new(Notices(other_events.clone()))));
        let mut a = Brep::default();
        let mut b = Brep::default();
        let v = a.add_vertex(Vec3::ZERO).unwrap();
        let ov = b.add_vertex(Vec3::X).unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        records.insert(
            notification_key(4, false, EntityRef::Vertex(v)).key,
            Topology::new(),
        );
        records.insert(
            notification_key(4, true, EntityRef::Vertex(ov)).key,
            Topology::new(),
        );
        let mut attrs = AttributeStore::default();
        let mut curves = Vec::new();
        let mut extra = Vec::new();
        let current_mark = k.context.current_mark(mark);
        let error: Result<()> = Context::with_notification_context(&mut k, |k, context| {
            assert!(k.context.is_mark_locked(mark));
            assert_eq!(k.context.current_mark(mark), current_mark);
            assert!(context.doing_boolean());
            let settings = cache_kernels(k, Some(&other_k), context);
            let mut pair = ArenaPair::new(
                &mut a,
                Some(&mut b),
                &mut curves,
                &mut extra,
                &mut records,
                &mut attrs,
                settings,
                context,
                Some(&mut other_k.context),
                NotificationKeys::Namespace(4),
            );
            pair.set_vertex_point(k, arena_pair::encode(EntityRef::Vertex(v), false), Vec3::Y)?;
            pair.set_vertex_point(k, arena_pair::encode(EntityRef::Vertex(ov), true), Vec3::Z)?;
            Err(SolidError::sm_err(OP))
        })
        .unwrap();
        assert!(error.is_err());
        assert!(k.context.user_notify_callback().is_some());
        assert!(other_k.context.user_notify_callback().is_some());
        assert!(k.context.is_mark_locked(mark));
        assert_eq!(a.vertex(v).unwrap().point, Vec3::Y);
        assert_eq!(b.vertex(ov).unwrap().point, Vec3::Z);
        assert_eq!(primary_events.lock().unwrap().len(), 1);
        assert_eq!(other_events.lock().unwrap().len(), 1);
        assert_eq!(
            primary_events.lock().unwrap()[0].1.key,
            notification_key(4, false, EntityRef::Vertex(v)).key
        );
        assert_eq!(
            other_events.lock().unwrap()[0].1.key,
            notification_key(4, true, EntityRef::Vertex(ov)).key
        );
        lock.release(std::slice::from_mut(&mut k.context)).unwrap();
    }

    #[test]
    fn caller_records_keys_curves_and_both_live_callbacks_survive_success_and_error() {
        use crate::boolean::topology_intersector::p1::IntersectorBrep;
        let identity = |other, entity| {
            let object = notification_key(23, other, entity);
            ObjectRef {
                key: ObjectKey(u64::MAX - object.key.0),
                ..object
            }
        };
        let primary_key = |entity| identity(false, entity);
        let other_key = |entity| identity(true, entity);
        let primary_curve = |edge: EdgeId, type_code| ObjectRef {
            key: ObjectKey(800_000 + u64::from(edge.index())),
            type_code,
        };
        let other_curve = |edge: EdgeId, type_code| ObjectRef {
            key: ObjectKey(900_000 + u64::from(edge.index())),
            type_code,
        };
        let source_lists = |region: RegionId| {
            [0, 1].map(|list| ObjectRef {
                key: ObjectKey(1_000_000 + u64::from(region.index()) * 2 + list),
                type_code: 0,
            })
        };
        let keys = ManifoldNotificationKeys {
            primary: &primary_key,
            other: &other_key,
            primary_curve: &|edge, kind| Ok(primary_curve(edge, kind)),
            other_curve: &|edge, kind| Ok(other_curve(edge, kind)),
            source_lists: &|region| Ok(source_lists(region)),
            actual_curve_identities: false,
        };
        for fail in [false, true] {
            let mut a = Brep::new();
            let mut b = Brep::new();
            let av = a.add_vertex(Vec3::ZERO).unwrap();
            let bv = b.add_vertex(Vec3::X).unwrap();
            let ak = primary_key(EntityRef::Vertex(av)).key;
            let bk = other_key(EntityRef::Vertex(bv)).key;
            let mut records = crate::topology::topology::NotifyRecords::from(BTreeMap::from([
                (ak, Topology::new()),
                (bk, Topology::new()),
            ]));
            let mut attributes = AttributeStore::new();
            let attr = attributes
                .insert(Attribute::long(78, 99, Behavior::Reference))
                .unwrap();
            attributes.add_attribute(ak, attr).unwrap();
            let mut k = Kernel::default();
            let mut other_k = Kernel::default();
            let notices = Arc::new(Mutex::new(Vec::new()));
            let other_notices = Arc::new(Mutex::new(Vec::new()));
            k.context
                .set_user_notify_callback(Some(Box::new(Notices(notices.clone()))));
            other_k
                .context
                .set_user_notify_callback(Some(Box::new(Notices(other_notices.clone()))));
            let mut lock = MarkLock::new(std::slice::from_mut(&mut k.context), 0, 1).unwrap();
            let mark = lock.mark_type();
            records.get_mut(&ak).unwrap().mark(Some(&k.context), mark);
            let before = k.context.current_mark(mark);
            let result: Result<()> =
                KernelManifoldIntersector::with_notifications(keys, &mut records, |adapter| {
                    assert!(adapter
                        .records
                        .get(&ak)
                        .unwrap()
                        .is_marked(&k.context, mark));
                    assert_eq!(adapter.object_key(false, MergeEntity::Vertex(av)), ak);
                    assert_eq!(adapter.object_key(true, MergeEntity::Vertex(bv)), bk);
                    let edge = EdgeId::from_index(0);
                    assert_eq!(
                        adapter.keys.curve(false, edge, 314).unwrap(),
                        primary_curve(edge, 314)
                    );
                    assert_eq!(
                        adapter.keys.curve(true, edge, 315).unwrap(),
                        other_curve(edge, 315)
                    );
                    Context::with_notification_context(&mut k, |k, context| {
                        let settings = cache_kernels(k, Some(&other_k), context);
                        let mut pair = ArenaPair::new(
                            &mut a,
                            Some(&mut b),
                            &mut adapter.curves,
                            &mut adapter.extra_curves,
                            &mut adapter.records,
                            &mut attributes,
                            settings,
                            context,
                            Some(&mut other_k.context),
                            adapter.keys,
                        );
                        let cache =
                            crate::intersect::topology_solver::p1::TopologyObjects::brep_cache(
                                &pair,
                                arena_pair::brep_h(0),
                            );
                        let mut cache = cache.unwrap().clone();
                        assert!(cache.vertex_tree_mut().is_some());
                        pair.set_vertex_point(
                            k,
                            arena_pair::encode(EntityRef::Vertex(av), false),
                            Vec3::Y,
                        )?;
                        pair.set_vertex_point(
                            k,
                            arena_pair::encode(EntityRef::Vertex(bv), true),
                            Vec3::Z,
                        )?;
                        if fail {
                            Err(SolidError::sm_err("test::after-notifications"))
                        } else {
                            Ok(())
                        }
                    })
                    .and_then(|r| r)
                });
            assert_eq!(result.is_err(), fail);
            assert_eq!(a.vertex(av).unwrap().point, Vec3::Y);
            assert_eq!(b.vertex(bv).unwrap().point, Vec3::Z);
            assert!(records.contains_key(&ak));
            assert!(records.contains_key(&bk));
            assert_eq!(attributes.find_attribute(ak, 78), Some(attr));
            assert_eq!(notices.lock().unwrap()[0].1.key, ak);
            assert_eq!(other_notices.lock().unwrap()[0].1.key, bk);
            assert!(k.context.is_mark_locked(mark));
            assert_eq!(k.context.current_mark(mark), before);
            lock.release(std::slice::from_mut(&mut k.context)).unwrap();
        }
    }

    #[test]
    fn caller_records_return_with_partial_edits_when_the_action_unwinds() {
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let primary = |entity| notification_key(23, false, entity);
        let other = |entity| notification_key(23, true, entity);
        let curve = |edge: EdgeId, type_code| ObjectRef {
            key: ObjectKey(800_000 + u64::from(edge.index())),
            type_code,
        };
        let source_lists = |region: RegionId| {
            [0, 1].map(|list| ObjectRef {
                key: ObjectKey(1_000_000 + u64::from(region.index()) * 2 + list),
                type_code: 0,
            })
        };
        let keys = ManifoldNotificationKeys {
            primary: &primary,
            other: &other,
            primary_curve: &|edge, kind| Ok(curve(edge, kind)),
            other_curve: &|edge, kind| Ok(curve(edge, kind)),
            source_lists: &|region| Ok(source_lists(region)),
            actual_curve_identities: false,
        };
        let old = primary(EntityRef::Vertex(VertexId::from_index(0))).key;
        let added = primary(EntityRef::Vertex(VertexId::from_index(1))).key;
        let mut records = crate::topology::topology::NotifyRecords::from(BTreeMap::from([(
            old,
            Topology::new(),
        )]));
        let kernel = Kernel::default();
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            KernelManifoldIntersector::with_notifications(keys, &mut records, |adapter| {
                adapter
                    .records
                    .get_mut(&old)
                    .unwrap()
                    .mark(Some(&kernel.context), MarkType::Mark);
                adapter.records.insert(added, Topology::new());
                panic!("injected caller action panic");
            });
        }));
        assert!(outcome.is_err());
        assert_eq!(records.len(), 2);
        assert!(records
            .get(&old)
            .unwrap()
            .is_marked(&kernel.context, MarkType::Mark));
        assert!(records.contains_key(&added));
    }

    #[test]
    fn transform_delegates_identity_and_reports_the_actual_boundary() {
        let mut adapter = KernelManifoldIntersector::new(5).unwrap();
        let mut k = Kernel::default();
        let mut b = Brep::default();
        let mut attrs = AttributeStore::default();
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: None,
        };
        adapter
            .transform_brep(
                &mut kernels,
                &mut b,
                false,
                &mut attrs,
                &Axis2Placement::default(),
                None,
                true,
            )
            .unwrap();
        let mut placement = Axis2Placement::default();
        placement.translate(Vec3::X);
        adapter
            .transform_brep(
                &mut kernels,
                &mut b,
                false,
                &mut attrs,
                &placement,
                None,
                true,
            )
            .unwrap();
        let id = 17;
        let entities = [
            EntityRef::Region(RegionId::from_index(id)),
            EntityRef::Face(FaceId::from_index(id)),
            EntityRef::Edge(EdgeId::from_index(id)),
            EntityRef::Vertex(VertexId::from_index(id)),
            EntityRef::Edgeuse(EdgeuseId::from_index(id)),
            EntityRef::Vertexuse(VertexuseId::from_index(id)),
        ];
        let keys: BTreeSet<_> = entities
            .into_iter()
            .flat_map(|e| {
                [
                    notification_key(5, false, e).key,
                    notification_key(5, true, e).key,
                ]
            })
            .collect();
        assert_eq!(keys.len(), 12);
    }

    fn wire(b: &mut Brep) -> EdgeId {
        let shell = b.add_shell().unwrap();
        let v = b.add_vertex(Vec3::ZERO).unwrap();
        let w = b.add_vertex(Vec3::X).unwrap();
        let e = b.add_edge_record(Edge::new([v, w])).unwrap();
        for (vertex, orientation) in [(v, OrientType::Same), (w, OrientType::Opposite)] {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    owner: EdgeuseOwner::Shell(Some(shell)),
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(vertex),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            b.vertex_mut(vertex).unwrap().vertexuses.push(vu);
        }
        let data = b.edge_mut(e).unwrap();
        data.curve = Some(crate::curve::line::Line::from_points(Vec3::ZERO, Vec3::X, 3).into());
        data.interval = crate::geom::extent1d::Extent1d::from_raw(0.0, 1.0);
        e
    }

    #[test]
    fn boolean_solve_reads_the_kept_tree_and_discards_an_interrupted_build() {
        use crate::boolean::topology_intersector::p1::solve_with_face_caches;
        use crate::kernel::CancelToken;
        use crate::query::face::p2::face_surface_cache;

        let mut k = Kernel::default();
        let mut brep =
            crate::primitive::api_primitives::create_cylinder(&mut k, Vec3::ZERO, 3.0, 10.0)
                .unwrap();
        k.context.set_doing_boolean(true);
        let face = brep
            .faces()
            .ids()
            .find(|&face| {
                !matches!(
                    brep.face(face).unwrap().surface.as_ref().unwrap().kind(),
                    crate::surface::surface::p2::SurfaceKind::Plane(_)
                )
            })
            .unwrap();
        let face_handle = arena_pair::encode(EntityRef::Face(face), false);
        let solve = |k: &mut Kernel, brep: &mut Brep| {
            Context::with_notification_context(k, |k, context| {
                let mut curves = Vec::new();
                let mut extra = Vec::new();
                let mut records = crate::topology::topology::NotifyRecords::new();
                let mut attrs = AttributeStore::new();
                let settings = cache_kernels(k, None, context);
                let mut pair = ArenaPair::new(
                    brep,
                    None,
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    context,
                    None,
                    NotificationKeys::Namespace(4),
                );
                solve_with_face_caches(k, &mut pair, |objects| {
                    let handle = objects.face_surface(face_handle)?;
                    let surface = objects.surface(handle)?;
                    objects
                        .surface_solve_context()
                        .unwrap()
                        .build_surface_cache(k, surface, Some(handle))
                })
            })
            .unwrap()
        };

        assert!(solve(&mut k, &mut brep).unwrap().have_t_surface_cache);
        let mut kept = face_surface_cache(&k, &mut brep, face).unwrap();
        assert!(kept.cache.base().have_t_surface_cache);
        kept.cache.base_mut().process_boundary_curves = true;
        kept.release();
        assert!(solve(&mut k, &mut brep).unwrap().process_boundary_curves);

        let has_cache = |b: &Brep| {
            b.face(face)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .has_trim_cache()
        };
        brep.face(face)
            .unwrap()
            .surface
            .as_ref()
            .unwrap()
            .delete_trim_cache();
        let unbuilt = face_surface_cache(&k, &mut brep, face).unwrap();
        assert!(unbuilt.cache.base().tree().is_none());
        unbuilt.release();
        assert!(has_cache(&brep));
        k.set_cancel_token(CancelToken::after_polls(1));
        assert!(matches!(
            solve(&mut k, &mut brep),
            Err(SolidError::Cancelled { .. })
        ));
        k.clear_cancel_token();
        // The interrupted build published nothing: the kept cache is still without tree.
        assert!(has_cache(&brep));
        let unbuilt = face_surface_cache(&k, &mut brep, face).unwrap();
        assert!(unbuilt.cache.base().tree().is_none());
        unbuilt.release();
        assert!(solve(&mut k, &mut brep).unwrap().have_t_surface_cache);
        // The next solve's build became the kept tree.
        let kept = face_surface_cache(&k, &mut brep, face).unwrap();
        assert!(kept.cache.base().have_t_surface_cache);
        kept.release();
    }

    #[test]
    fn wire_stage_uses_other_context_marks_and_resets_output() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut a = Brep::new();
        let mut b = Brep::new();
        let ae = wire(&mut a);
        let be = wire(&mut b);
        adapter.merge.intersector.edges.record(ae, be).unwrap();
        let mut k = Kernel::default();
        let mut other_k = Kernel::default();
        let lock = MarkLock::new(std::slice::from_mut(&mut other_k.context), 0, 1).unwrap();
        let mark = lock.mark_type();
        assert_ne!(
            k.context.current_mark(mark),
            other_k.context.current_mark(mark)
        );
        let mut state = ManifoldState::default();
        state.other_marks.mark(&other_k, Entity::Edge(be), mark);
        for v in b.vertices().ids() {
            state.other_marks.mark(&other_k, Entity::Vertex(v), mark);
        }
        let mut kernels = BooleanKernels {
            primary: &mut k,
            other: Some(&mut other_k),
        };
        let mut keep = vec![EdgeId::from_index(123)];
        adapter
            .process_wires(
                &mut kernels,
                &mut a,
                &mut b,
                &mut state,
                &mut AttributeStore::new(),
                BooleanOperation::Merge,
                mark,
                mark,
                &mut keep,
            )
            .unwrap();
        assert_eq!(keep, [ae]);
    }

    #[test]
    fn surface_subset_uses_shared_owner_identity_and_can_be_cleared() {
        let mut adapter = KernelManifoldIntersector::new(0).unwrap();
        let mut b = Brep::new();
        let f0 = face(&mut b);
        let f1 = face(&mut b);
        let f2 = face(&mut b);
        let mut surface: crate::surface::surface::Surface =
            crate::surface::plane::p1::Plane::from_normal(Vec3::ZERO, Vec3::Z).into();
        *surface.owner_mut() = Some(arena_identity(CacheObject::Face(f0)));
        b.face_mut(f0).unwrap().surface = Some(surface.clone());
        b.face_mut(f1).unwrap().surface = Some(surface);
        b.face_mut(f2).unwrap().surface =
            Some(crate::surface::plane::p1::Plane::from_normal(Vec3::ZERO, Vec3::Z).into());
        adapter.set_surface_subset(&[KernelManifoldIntersector::surface_identity(&b, f0).unwrap()]);
        assert!(!adapter.excluded_surface(&b, f0).unwrap());
        assert!(!adapter.excluded_surface(&b, f1).unwrap());
        assert!(adapter.excluded_surface(&b, f2).unwrap());
        adapter.set_surface_subset(&[]);
        assert!(!adapter.excluded_surface(&b, f2).unwrap());
        adapter.topology_deleted = true;
        assert!(adapter.topology_deleted());
        adapter.clear_topology_deleted();
        assert!(!adapter.topology_deleted());
    }

    #[test]
    fn tolerances_match_the_canonical_merge_constructor() {
        use crate::math::EFF_ZERO;
        let mut a = Brep::new();
        let mut b = Brep::new();
        wire(&mut a);
        wire(&mut b);
        a.set_tolerance(EFF_ZERO * 0.8);
        b.set_tolerance(EFF_ZERO * 0.4);

        let mut adapter = KernelManifoldIntersector::new(9).unwrap();
        adapter.merge.options = p1::MergeOptions::new(true, true, false, true, true);
        adapter.merge.tag_id = 42;
        adapter.merge.manifold_boolean = Some(false);
        adapter.merge.intersection_loop_closed = Some(false);
        let options = adapter.merge.options;
        let kernel = Kernel::default();
        for requested in [0.0, -0.0, -1.0, EFF_ZERO * 0.5, EFF_ZERO, 0.123] {
            for angle in [0.0, 0.345] {
                let expected = MergeState::<TopologyIntersector<MergeOperand>>::with_breps(
                    &kernel,
                    (&a, MergeOperand::Primary),
                    Some((&b, MergeOperand::Other)),
                    requested,
                    angle,
                    None,
                )
                .unwrap();
                adapter
                    .configure_operands(&kernel, &a, &b, requested, angle)
                    .unwrap();
                assert_eq!(adapter.merge.options, options);
                assert_eq!(adapter.merge.tag_id, 42);
                assert_eq!(adapter.merge.manifold_boolean, Some(false));
                assert_eq!(adapter.merge.intersection_loop_closed, Some(false));
                assert_eq!(
                    adapter.intersection_tolerances(),
                    (
                        expected.intersector.this_approx_tol_3d(),
                        expected.intersector.this_ang_tol_rad()
                    )
                );
            }
        }
    }

    #[test]
    fn notification_key_blocks_never_alias_across_operands_or_classes() {
        let a = KernelManifoldIntersector::new(0).unwrap();
        let b = KernelManifoldIntersector::new(0x03ff_ffff).unwrap();
        assert!(KernelManifoldIntersector::new(0x0400_0000).is_err());
        // the largest namespace's keys stay below the kernel's reserved range
        assert!(!crate::geom::context::is_reserved_key(b.object_key(
            true,
            MergeEntity::Vertex(VertexId::from_index(u32::MAX))
        )));
        let mut keys = BTreeSet::new();
        for adapter in [&a, &b] {
            for other in [false, true] {
                for i in [0, u32::MAX] {
                    for entity in [
                        MergeEntity::Vertex(VertexId::from_index(i)),
                        MergeEntity::Edge(EdgeId::from_index(i)),
                        MergeEntity::Face(FaceId::from_index(i)),
                        MergeEntity::Region(RegionId::from_index(i)),
                    ] {
                        assert!(keys.insert(adapter.object_key(other, entity)));
                    }
                }
            }
        }
    }

    /// #28719: `IIREdgeBrep` builds both classifications from an existing edge's curve and then
    /// merges them into the two B-reps. When merging splits that edge with `MakeVertexSplitEdge`,
    /// the edge's live B-spline curve is trimmed in place to one half (lower for `Same`, upper for
    /// `Opposite`). Snapshotting the curve in `IIREdgeBrep` keeps both halves evaluable so neither
    /// `merge_point_class` nor `merge_edge_interval` clamps the discarded half to the split vertex.
    #[test]
    fn iir_edge_brep_splits_bspline_edge_without_truncating_classification_curve() {
        use crate::curve::curve::p2::{Curve as SmCurve, CurveKind};
        use crate::geom::extent1d::Extent1d;
        use crate::math::Point3;
        use crate::nurbs::b_spline_curve::p1::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p1 as bp1;
        use crate::topology::topology::NotifyRecords;
        use crate::topology::{edge as ed, vertex as vx};

        for flip_primary in [false, true] {
            let mut k = Kernel::default();
            let mut other_k = Kernel::default();
            let mut a = create_box(&mut k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
            a.set_editing_enabled(true);

            // Pick an edge of `a` running along X on its top/front corner, replace its curve with
            // a cubic B-spline on [0, 1] (whose `trim` drops knots outside the kept half), and
            // choose the primary edgeuse orientation so `MakeVertexSplitEdge` trims the live curve
            // to the *other* half from the one `b` overlaps.
            let target_edge = bp1::edges(&a, None)
                .unwrap()
                .into_iter()
                .find(|&e| {
                    let (Some(v0), Some(v1)) = (
                        ed::start_vertex(&a, e).unwrap(),
                        ed::end_vertex(&a, e).unwrap(),
                    ) else {
                        return false;
                    };
                    let p0 = vx::point(&a, v0).unwrap();
                    let p1 = vx::point(&a, v1).unwrap();
                    (p1.x - p0.x).abs() > 1.5 && p0.y.abs() < 1e-6 && p0.z > 1.5
                })
                .expect("box X edge");

            if flip_primary {
                a.edge_mut(target_edge).unwrap().edgeuses.swap(0, 1);
            }
            let primary_eu = ed::primary_edgeuse(&a, target_edge).unwrap().unwrap();
            let primary_same = a.edgeuse(primary_eu).unwrap().orientation == OrientType::Same;

            // Endpoints ordered along the curve parameter (start -> end).
            let v_start = ed::start_vertex(&a, target_edge).unwrap().unwrap();
            let v_end = ed::end_vertex(&a, target_edge).unwrap().unwrap();
            let p0 = vx::point(&a, v_start).unwrap();
            let p1 = vx::point(&a, v_end).unwrap();
            let pts: Vec<CPoint> = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]
                .into_iter()
                .map(|t| {
                    let p = p0 + (p1 - p0) * t;
                    CPoint::new(p.x, p.y, p.z, NOW)
                })
                .collect();
            let nurb = crate::nurbs::crv_basic::Curve::new(
                pts,
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            let bspline = SmCurve::new(CurveKind::BSpline(BSplineCurve::from_nurb(nurb, 3, false)));
            {
                let edge_rec = a.edge_mut(target_edge).unwrap();
                edge_rec.curve = Some(bspline);
                edge_rec.interval = Extent1d::from_min_max(0.0, 1.0);
                let eus = edge_rec.edgeuses.clone();
                for eu in eus {
                    a.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
            }

            // Place box `b` so it overlaps the half that `MakeVertexSplitEdge` discards from the
            // live curve: [0.5, 1.0] when primary_same (live trimmed to [0.0, 0.5]), or [0.0, 0.5]
            // when !primary_same (live trimmed to [0.5, 1.0]).
            let half_mid = if primary_same {
                p0 + (p1 - p0) * 0.75
            } else {
                p0 + (p1 - p0) * 0.25
            };
            let b_origin = Point3::new(half_mid.x - 0.5, p0.y - 1.0, p0.z);
            let mut b = create_box(&mut other_k, b_origin, 1.0, 1.0, 1.0).unwrap();
            b.set_editing_enabled(true);

            let edge_count_before = bp1::edges(&a, None).unwrap().len();
            let mut records = NotifyRecords::default();
            let mut attrs = AttributeStore::default();
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let brep_h = arena_pair::brep_h(0);
            let other_h = arena_pair::brep_h(1);
            let edge_h = arena_pair::encode(EntityRef::Edge(target_edge), false);
            let mut ti = TopologyIntersector::new(Some(brep_h), Some(other_h), 1e-5, 0.1);

            let res: Result<()> = Context::with_notification_context(&mut k, |k, context| {
                let settings = cache_kernels(k, Some(&other_k), context);
                let mut pair = ArenaPair::new(
                    &mut a,
                    Some(&mut b),
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    context,
                    Some(&mut other_k.context),
                    NotificationKeys::Namespace(7),
                );
                ti.iir_edge_brep(k, &mut pair, edge_h, other_h, false, true)?;
                Ok(())
            })
            .unwrap();
            assert!(
                res.is_ok(),
                "primary_same={primary_same}: iir_edge_brep failed: {res:?}"
            );
            let edges_after = bp1::edges(&a, None).unwrap();
            assert_eq!(
                edges_after.len(),
                edge_count_before + 1,
                "primary_same={primary_same}: expected target edge to split into two halves"
            );
            for e in edges_after {
                let tol = a.edge(e).unwrap().tolerance;
                assert!(
                    tol < 1e-4,
                    "primary_same={primary_same}: split edge {e:?} tolerance exploded to {tol}"
                );
            }
        }
    }

    #[test]
    fn set_relationships_combines_vertex_images_inside_absorbed_reach_and_refuses_outside_or_foreign(
    ) {
        use crate::boolean::topology_intersector::p1::IntersectorBrep;
        use crate::intersect::point_class::{PointClassType, PointClassification};
        use crate::math::Point3;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::brep::p1 as bp1;
        use crate::topology::proto_topology::p1::proto::ProtoTopology;
        use crate::topology::proto_topology::p1::{
            ProtoTopologyManager, VertexDefId, VertexDefinition,
        };
        use crate::topology::topology::NotifyRecords;
        use crate::topology::{edge as ed, vertex as vx};

        let setup_boxes_and_split = |a_origin: Point3, split_dist: f64| {
            let mut k = Kernel::default();
            let mut other_k = Kernel::default();
            let mut a = create_box(&mut k, a_origin, 2.0, 2.0, 2.0).unwrap();
            a.set_editing_enabled(true);
            let mut b = create_box(&mut other_k, Point3::ZERO, 2.0, 2.0, 2.0).unwrap();
            b.set_editing_enabled(true);

            let v_shared_id = bp1::vertices(&a, None)
                .unwrap()
                .into_iter()
                .find(|&v| vx::point(&a, v).unwrap().distance(a_origin) < 1e-9)
                .expect("a origin vertex");
            let (w1_id, split_edge_id) = bp1::edges(&b, None)
                .unwrap()
                .into_iter()
                .find_map(|e| {
                    let v0 = ed::start_vertex(&b, e).unwrap()?;
                    let v1 = ed::end_vertex(&b, e).unwrap()?;
                    let p0 = vx::point(&b, v0).unwrap();
                    let p1 = vx::point(&b, v1).unwrap();
                    if p0.distance(Point3::ZERO) < 1e-9 && (p1.x - 2.0).abs() < 1e-9 {
                        Some((v0, e))
                    } else {
                        None
                    }
                })
                .expect("b origin +X edge");

            let brep_h = arena_pair::brep_h(0);
            let other_h = arena_pair::brep_h(1);
            let v_shared_h = arena_pair::encode(EntityRef::Vertex(v_shared_id), false);
            let w1_h = arena_pair::encode(EntityRef::Vertex(w1_id), true);
            let edge_h = arena_pair::encode(EntityRef::Edge(split_edge_id), true);

            let w2_h = {
                let curve = ed::curve(&b, split_edge_id).unwrap().unwrap();
                let t0 = b.edge(split_edge_id).unwrap().interval.min();
                let mut records = NotifyRecords::default();
                let mut attrs = AttributeStore::default();
                let mut curves = Vec::new();
                let mut extra = Vec::new();
                let p_at_0 = curve.evaluate_point(&other_k, t0).unwrap();
                let t1 = b.edge(split_edge_id).unwrap().interval.max();
                let p_at_1 = curve.evaluate_point(&other_k, t1).unwrap();
                let param = if p_at_0.distance(Point3::ZERO) < 1e-9 {
                    t0 + split_dist * ((t1 - t0) / p_at_0.distance(p_at_1))
                } else {
                    t1 - split_dist * ((t1 - t0) / p_at_0.distance(p_at_1))
                };
                let (_e_out1, _e_out2, new_v) =
                    Context::with_notification_context(&mut k, |k, ctx| {
                        let settings = cache_kernels(k, Some(&other_k), ctx);
                        let mut pair = ArenaPair::new(
                            &mut a,
                            Some(&mut b),
                            &mut curves,
                            &mut extra,
                            &mut records,
                            &mut attrs,
                            settings,
                            ctx,
                            Some(&mut other_k.context),
                            NotificationKeys::Namespace(8),
                        );
                        pair.make_vertex_split_edge(k, other_h, edge_h, param)
                    })
                    .unwrap()
                    .unwrap();
                new_v
            };
            (k, other_k, a, b, brep_h, other_h, v_shared_h, w1_h, w2_h)
        };

        let populate_mgr = |k: &Kernel,
                            pair: &ArenaPair<'_>,
                            mgr: &mut ProtoTopologyManager<H>,
                            v1: H,
                            w1: H,
                            w2: H,
                            absorbed_pts: &[Point3],
                            foreign_pt: Option<(Point3, H, H)>| {
            let p0 = pair.vertex_point(v1).unwrap();
            let region = arena_pair::brep_h(0);
            let make_pc = || {
                let mut pc = PointClassification::new(1e-5);
                pc.set_class_object(PointClassType::Region, Some(region));
                pc
            };
            let pv = mgr.new_proto_vertex(p0, 1e-5).unwrap();
            mgr.add_proto_vertex(pv);
            if !absorbed_pts.is_empty() {
                mgr.proto_vertex_mut(pv).unwrap().absorb(absorbed_pts, true);
            }
            for (b_v, o_v) in [(v1, w1), (v1, w2)] {
                let mut vd = VertexDefinition::new(
                    k,
                    pair,
                    &make_pc(),
                    &make_pc(),
                    p0,
                    1e-5,
                    1e-6,
                    Some(pv),
                )
                .unwrap();
                vd.set_final_vertex(1, Some(b_v));
                vd.set_final_vertex(2, Some(o_v));
                let id: VertexDefId = mgr.insert_vertex_definition(vd).unwrap();
                mgr.add_vertex_definition(pv, id).unwrap();
            }
            if let Some((f_pt, fb, fo)) = foreign_pt {
                let pv2 = mgr.new_proto_vertex(f_pt, 1e-5).unwrap();
                mgr.add_proto_vertex(pv2);
                let mut vd = VertexDefinition::new(
                    k,
                    pair,
                    &make_pc(),
                    &make_pc(),
                    f_pt,
                    1e-5,
                    1e-6,
                    Some(pv2),
                )
                .unwrap();
                vd.set_final_vertex(1, Some(fb));
                vd.set_final_vertex(2, Some(fo));
                let id = mgr.insert_vertex_definition(vd).unwrap();
                mgr.add_vertex_definition(pv2, id).unwrap();
            }
        };

        // 1. Inside `absorbed_reach` (6.89e-5 > 1e-5 vertex tolerance) with no foreign vertex in the
        // grown ball: combines `w2` into `w1` and relates `v_shared` to `w1`.
        {
            let (mut k, mut other_k, mut a, mut b, brep_h, other_h, v_shared, w1, w2) =
                setup_boxes_and_split(Point3::ZERO, 6.89e-5);
            let b_v_before = bp1::vertices(&b, None).unwrap().len();
            let b_e_before = bp1::edges(&b, None).unwrap().len();
            let mut mgr =
                ProtoTopologyManager::new(&k, (brep_h, &a), (other_h, &b), brep_h, 1e-5, 0.1, -1.0)
                    .unwrap();
            let mut records = NotifyRecords::default();
            let mut attrs = AttributeStore::default();
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let mut ti = TopologyIntersector::new(Some(brep_h), Some(other_h), 1e-5, 0.1);
            let res: Result<()> = Context::with_notification_context(&mut k, |k, ctx| {
                let settings = cache_kernels(k, Some(&other_k), ctx);
                let mut pair = ArenaPair::new(
                    &mut a,
                    Some(&mut b),
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    ctx,
                    Some(&mut other_k.context),
                    NotificationKeys::Namespace(9),
                );
                let w2_pt = pair.vertex_point(w2)?;
                populate_mgr(&*k, &pair, &mut mgr, v_shared, w1, w2, &[w2_pt], None);
                ti.set_proto_topology_manager(Some(mgr));
                ti.set_relationships(k, &mut pair)
            })
            .unwrap();
            assert!(res.is_ok(), "combine inside absorbed_reach failed: {res:?}");
            assert_eq!(ti.other_mate(Some(v_shared)), Some(w1));
            assert_eq!(bp1::vertices(&b, None).unwrap().len(), b_v_before - 1);
            assert_eq!(bp1::edges(&b, None).unwrap().len(), b_e_before - 1);
        }

        // 2a. Without absorbed points covering 6.89e-5: refuses to combine outside vertex tolerance.
        {
            let (mut k, mut other_k, mut a, mut b, brep_h, other_h, v_shared, w1, w2) =
                setup_boxes_and_split(Point3::ZERO, 6.89e-5);
            let mut mgr =
                ProtoTopologyManager::new(&k, (brep_h, &a), (other_h, &b), brep_h, 1e-5, 0.1, -1.0)
                    .unwrap();
            let mut records = NotifyRecords::default();
            let mut attrs = AttributeStore::default();
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let mut ti = TopologyIntersector::new(Some(brep_h), Some(other_h), 1e-5, 0.1);
            let res: Result<()> = Context::with_notification_context(&mut k, |k, ctx| {
                let settings = cache_kernels(k, Some(&other_k), ctx);
                let mut pair = ArenaPair::new(
                    &mut a,
                    Some(&mut b),
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    ctx,
                    Some(&mut other_k.context),
                    NotificationKeys::Namespace(10),
                );
                populate_mgr(&*k, &pair, &mut mgr, v_shared, w1, w2, &[], None);
                ti.set_proto_topology_manager(Some(mgr));
                ti.set_relationships(k, &mut pair)
            })
            .unwrap();
            assert!(
                res.is_err(),
                "expected refusal when outside vertex tolerance without absorbed point"
            );
        }

        // 2b. With absorbed point covering 6.89e-5, a foreign vertex definition inside the
        // post-combination ball `2 * 6.89e-5 = 1.378e-4` (at 5e-5 inside 6.89e-5, or at 1.0e-4 in
        // the outer interval) blocks combining before any B-rep edit occurs.
        for foreign_y in [5.0e-5, 1.0e-4] {
            let (mut k, mut other_k, mut a, mut b, brep_h, other_h, v_shared, w1, w2) =
                setup_boxes_and_split(Point3::ZERO, 6.89e-5);
            let mut mgr =
                ProtoTopologyManager::new(&k, (brep_h, &a), (other_h, &b), brep_h, 1e-5, 0.1, -1.0)
                    .unwrap();
            let mut records = NotifyRecords::default();
            let mut attrs = AttributeStore::default();
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let mut ti = TopologyIntersector::new(Some(brep_h), Some(other_h), 1e-5, 0.1);
            let res: Result<()> = Context::with_notification_context(&mut k, |k, ctx| {
                let settings = cache_kernels(k, Some(&other_k), ctx);
                let mut pair = ArenaPair::new(
                    &mut a,
                    Some(&mut b),
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    ctx,
                    Some(&mut other_k.context),
                    NotificationKeys::Namespace(11),
                );
                let w2_pt = pair.vertex_point(w2)?;
                let foreign_pt = Point3::new(0.0, foreign_y, 0.0);
                populate_mgr(
                    &*k,
                    &pair,
                    &mut mgr,
                    v_shared,
                    w1,
                    w2,
                    &[w2_pt],
                    Some((foreign_pt, v_shared, w1)),
                );
                ti.set_proto_topology_manager(Some(mgr));
                ti.set_relationships(k, &mut pair)
            })
            .unwrap();
            assert!(
                res.is_err(),
                "expected refusal when foreign vertex at y={foreign_y:e} sits inside post-combination ball"
            );
        }

        // 2c. When `survivor` (`w2`, 2 edges) moves to `deleted` (`w1`, 3 edges) at `(0, 0, 0)`,
        // its moved ball reaches `(-1e-4, 0, 0)` even though `shared` at `(6.89e-5, 0, 0)` is
        // `1.689e-4 > 1.378e-4` away: `growth_reaches_another` refuses before combining.
        {
            let (mut k, mut other_k, mut a, mut b, brep_h, other_h, v_shared, w1, w2) =
                setup_boxes_and_split(Point3::new(6.89e-5, 0.0, 0.0), 6.89e-5);
            let mut mgr =
                ProtoTopologyManager::new(&k, (brep_h, &a), (other_h, &b), brep_h, 1e-5, 0.1, -1.0)
                    .unwrap();
            let mut records = NotifyRecords::default();
            let mut attrs = AttributeStore::default();
            let mut curves = Vec::new();
            let mut extra = Vec::new();
            let mut ti = TopologyIntersector::new(Some(brep_h), Some(other_h), 1e-5, 0.1);
            let res: Result<()> = Context::with_notification_context(&mut k, |k, ctx| {
                let settings = cache_kernels(k, Some(&other_k), ctx);
                let mut pair = ArenaPair::new(
                    &mut a,
                    Some(&mut b),
                    &mut curves,
                    &mut extra,
                    &mut records,
                    &mut attrs,
                    settings,
                    ctx,
                    Some(&mut other_k.context),
                    NotificationKeys::Namespace(12),
                );
                let w1_pt = pair.vertex_point(w1)?;
                let foreign_pt = Point3::new(-1.0e-4, 0.0, 0.0);
                populate_mgr(
                    &*k,
                    &pair,
                    &mut mgr,
                    v_shared,
                    w2,
                    w1,
                    &[w1_pt],
                    Some((foreign_pt, v_shared, w2)),
                );
                ti.set_proto_topology_manager(Some(mgr));
                ti.set_relationships(k, &mut pair)
            })
            .unwrap();
            assert!(
                res.is_err(),
                "expected refusal when moved survivor ball reaches foreign vertex at -1e-4"
            );
        }
    }

    #[test]
    fn adopt_namespace_owners_clears_merge_keys_on_caller_body_and_keeps_caller_keys() {
        use crate::curve::line::Line;
        use crate::geom::extent1d::Extent1d;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::NamingScheme;
        use crate::Point3;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        b.set_naming(NamingScheme::Caller);

        let faces = bp::faces(&b, None).unwrap();
        let kept_face = faces[0];
        let new_face = faces[1];
        let caller_key = ObjectRef {
            key: ObjectKey(0xDEAD_BEEF),
            type_code: 16002,
        };
        let merged_face = notification_key(0, false, EntityRef::Face(new_face));
        b.set_geometry_owner_key(EntityRef::Face(kept_face), Some(caller_key));
        b.face_mut(kept_face)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(Some(caller_key));
        b.set_geometry_owner_key(EntityRef::Face(new_face), Some(merged_face));
        b.face_mut(new_face)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(Some(merged_face));

        let edges = bp::edges(&b, None).unwrap();
        let new_edge = edges[0];
        let merged_edge = notification_key(0, false, EntityRef::Edge(new_edge));
        b.set_geometry_owner_key(EntityRef::Edge(new_edge), Some(merged_edge));
        b.edge_mut(new_edge)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .set_owner(Some(merged_edge), None);

        let eu = b.edgeuses().iter().next().unwrap().0;
        let merged_eu = notification_key(0, false, EntityRef::Edgeuse(eu));
        let mut trim = crate::curve::curve::Curve::from(
            Line::create_line_segment(2, Vec3::ZERO, Vec3::X, None).unwrap(),
        );
        trim.set_owner(Some(merged_eu), None);
        b.set_geometry_owner_key(EntityRef::Edgeuse(eu), Some(merged_eu));
        b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(trim);
        let _ = Extent1d::from_min_max(0.0, 1.0);

        adopt_namespace_owners(&mut b, 0, false).unwrap();

        assert_eq!(
            b.geometry_owner_key(EntityRef::Face(kept_face)),
            Some(caller_key)
        );
        assert_eq!(
            b.face(kept_face).unwrap().surface.as_ref().unwrap().owner(),
            Some(caller_key)
        );
        let expected_face = Some(crate::topology::scheme_owner_identity(
            NamingScheme::Caller,
            EntityRef::Face(new_face),
        ));
        assert_eq!(
            b.geometry_owner_key(EntityRef::Face(new_face)),
            expected_face
        );
        assert_eq!(
            b.face(new_face).unwrap().surface.as_ref().unwrap().owner(),
            expected_face
        );
        let expected_edge = Some(crate::topology::scheme_owner_identity(
            NamingScheme::Caller,
            EntityRef::Edge(new_edge),
        ));
        assert_eq!(
            b.geometry_owner_key(EntityRef::Edge(new_edge)),
            expected_edge
        );
        assert_eq!(
            b.edge(new_edge).unwrap().curve.as_ref().unwrap().owner(),
            expected_edge
        );
        let expected_eu = Some(crate::topology::scheme_owner_identity(
            NamingScheme::Caller,
            EntityRef::Edgeuse(eu),
        ));
        assert_eq!(b.geometry_owner_key(EntityRef::Edgeuse(eu)), expected_eu);
        assert_eq!(
            b.edgeuse(eu)
                .unwrap()
                .uv_trim_curve
                .as_ref()
                .unwrap()
                .owner(),
            expected_eu
        );
    }

    #[test]
    fn boolean_union_keeps_caller_second_operand_face_attrs_when_surface_owner_collides() {
        use std::collections::BTreeMap;

        use crate::boolean::api_brep::boolean_union;
        use crate::eval::vec::VecExt;
        use crate::geom::attribute::{Attribute, AttributeValue, Behavior};
        use crate::primitive::api_primitives::create_box;
        use crate::topology::NamingScheme;
        use crate::{Point2, Point3};

        fn plane_key(
            k: &Kernel,
            surface: &crate::surface::surface::Surface,
        ) -> (i64, i64, i64, i64) {
            let p0 = surface.evaluate_point(k, Point2::ZERO).unwrap();
            let pu = surface.evaluate_point(k, Point2::new(1.0, 0.0)).unwrap();
            let pv = surface.evaluate_point(k, Point2::new(0.0, 1.0)).unwrap();
            let raw = (pu - p0).cross(pv - p0).normalized().unwrap();
            let sign = if raw.x.abs() > 1e-6 {
                if raw.x < 0.0 {
                    -1.0
                } else {
                    1.0
                }
            } else if raw.y.abs() > 1e-6 {
                if raw.y < 0.0 {
                    -1.0
                } else {
                    1.0
                }
            } else if raw.z < 0.0 {
                -1.0
            } else {
                1.0
            };
            let n = raw * sign;
            let d = p0.dot(n);
            (
                (n.x * 1e4).round() as i64,
                (n.y * 1e4).round() as i64,
                (n.z * 1e4).round() as i64,
                (d * 1e4).round() as i64,
            )
        }

        const ATTR_ID: u64 = ids::USER_1 + 99;
        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut b = create_box(&mut k, Point3::new(10.0, 2.0, 2.0), 5.0, 5.0, 5.0).unwrap();
        a.set_naming(NamingScheme::Caller);
        b.set_naming(NamingScheme::Caller);

        let mut expected = BTreeMap::new();
        for (i, f) in a.face_list().to_vec().into_iter().enumerate() {
            let pk = plane_key(&k, a.face(f).unwrap().surface.as_ref().unwrap());
            let val = 100 + i as i64;
            assert!(expected.insert(pk, val).is_none());
            a.add_attribute(
                EntityRef::Face(f),
                Attribute::with_value(ATTR_ID, Behavior::Copy, AttributeValue::Long(val)),
            )
            .unwrap();
        }
        // Give `b`'s faces colliding namespace-0 primary owner keys on their surfaces, as an
        // earlier union on a `Caller` body used to leave behind.
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let colliding = notification_key(0, false, EntityRef::Face(f));
            b.set_geometry_owner_key(EntityRef::Face(f), Some(colliding));
            b.face_mut(f)
                .unwrap()
                .surface
                .as_mut()
                .unwrap()
                .set_owner(Some(colliding));
            let pk = plane_key(&k, b.face(f).unwrap().surface.as_ref().unwrap());
            let val = 200 + i as i64;
            // Skip the coincident x=10 face shared with `a`.
            expected.entry(pk).or_insert(val);
            b.add_attribute(
                EntityRef::Face(f),
                Attribute::with_value(ATTR_ID, Behavior::Copy, AttributeValue::Long(val)),
            )
            .unwrap();
        }
        assert_eq!(expected.len(), 11);

        let res = boolean_union(&mut k, a, b).unwrap();
        assert_eq!(res.face_list().len(), 11);
        let mut got = BTreeMap::new();
        for &f in res.face_list() {
            let pk = plane_key(&k, res.face(f).unwrap().surface.as_ref().unwrap());
            let val = res
                .find_attribute(EntityRef::Face(f), ATTR_ID)
                .and_then(|a| match a.value() {
                    AttributeValue::Long(v) => Some(*v),
                    _ => None,
                })
                .expect("every surviving face must keep its attribute");
            assert!(got.insert(pk, val).is_none());
        }
        assert_eq!(got, expected);
    }

    #[test]
    fn boolean_union_preserves_preexisting_caller_key_matching_namespace_zero() {
        use crate::boolean::api_brep::boolean_union;
        use crate::curve::line::Line;
        use crate::primitive::api_primitives::create_box;
        use crate::topology::NamingScheme;
        use crate::{Point3, Vec3};

        let mut k = Kernel::default();
        let mut a = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut b = create_box(&mut k, Point3::new(10.0, 2.0, 2.0), 5.0, 5.0, 5.0).unwrap();
        a.set_naming(NamingScheme::Caller);
        b.set_naming(NamingScheme::Caller);

        // Pick a face of `a` not on x=10 (x=0), one of its edges, and one of that edge's edgeuses,
        // and assign each a legitimate pre-existing Caller key equal to notification_key(0, false, e).
        let surviving_face = a
            .face_list()
            .iter()
            .copied()
            .find(|&f| {
                a.face(f)
                    .unwrap()
                    .surface
                    .as_ref()
                    .unwrap()
                    .evaluate_point(&k, crate::Point2::ZERO)
                    .unwrap()
                    .x
                    < 0.1
            })
            .unwrap();
        let surviving_edge =
            crate::topology::topology_traverser::face_edges(&a, surviving_face).unwrap()[0];
        let surviving_eu = a.edge(surviving_edge).unwrap().edgeuses[0];

        let face_key = notification_key(0, false, EntityRef::Face(surviving_face));
        let edge_key = notification_key(0, false, EntityRef::Edge(surviving_edge));
        let eu_key = notification_key(0, false, EntityRef::Edgeuse(surviving_eu));

        a.set_geometry_owner_key(EntityRef::Face(surviving_face), Some(face_key));
        a.face_mut(surviving_face)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .set_owner(Some(face_key));

        a.set_geometry_owner_key(EntityRef::Edge(surviving_edge), Some(edge_key));
        a.edge_mut(surviving_edge)
            .unwrap()
            .curve
            .as_mut()
            .unwrap()
            .set_owner(Some(edge_key), None);

        let mut trim = crate::curve::curve::Curve::from(
            Line::create_line_segment(2, Vec3::ZERO, Vec3::X, None).unwrap(),
        );
        trim.set_owner(Some(eu_key), None);
        a.set_geometry_owner_key(EntityRef::Edgeuse(surviving_eu), Some(eu_key));
        a.edgeuse_mut(surviving_eu).unwrap().uv_trim_curve = Some(trim);

        let res = boolean_union(&mut k, a, b).unwrap();

        assert_eq!(
            res.geometry_owner_key(EntityRef::Face(surviving_face)),
            Some(face_key)
        );
        assert_eq!(
            res.face(surviving_face)
                .unwrap()
                .surface
                .as_ref()
                .unwrap()
                .owner(),
            Some(face_key)
        );
        assert_eq!(
            res.geometry_owner_key(EntityRef::Edge(surviving_edge)),
            Some(edge_key)
        );
        assert_eq!(
            res.edge(surviving_edge)
                .unwrap()
                .curve
                .as_ref()
                .unwrap()
                .owner(),
            Some(edge_key)
        );
        assert_eq!(
            res.geometry_owner_key(EntityRef::Edgeuse(surviving_eu)),
            Some(eu_key)
        );
        assert_eq!(
            res.edgeuse(surviving_eu)
                .unwrap()
                .uv_trim_curve
                .as_ref()
                .unwrap()
                .owner(),
            Some(eu_key)
        );

        // Newly added faces from `b` must not retain expired namespace-0 primary keys, and
        // their geometry_owner_key must stay in sync with their surface owner.
        for &f in res.face_list() {
            if f != surviving_face {
                let merged = notification_key(0, false, EntityRef::Face(f));
                let owner = res.face(f).unwrap().surface.as_ref().unwrap().owner();
                assert_ne!(res.geometry_owner_key(EntityRef::Face(f)), Some(merged));
                assert_ne!(owner, Some(merged));
                assert_eq!(res.geometry_owner_key(EntityRef::Face(f)), owner);
            }
        }
        // Newly added edges must not retain expired namespace-0 primary keys, and their
        // geometry_owner_key must stay in sync with their curve owner.
        for &e in res.edge_list() {
            if e != surviving_edge {
                if let Some(owner) = res
                    .edge(e)
                    .unwrap()
                    .curve
                    .as_ref()
                    .and_then(crate::curve::curve::p2::Curve::owner)
                {
                    let merged = notification_key(0, false, EntityRef::Edge(e));
                    assert_ne!((owner.key, owner.type_code), (merged.key, merged.type_code));
                    assert_eq!(res.geometry_owner_key(EntityRef::Edge(e)), Some(owner));
                }
            }
        }
    }
}
