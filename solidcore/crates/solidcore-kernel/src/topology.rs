//! Arena-based B-rep topology with typed ids.
//!
//! Upstream: `source/SMLib/inc/SmBrep.h`, `SmRegion.h`, `SmShell.h`, `SmFace.h`,
//! `SmLoop.h`, `SmEdge.h`, `SmVertex.h`, the use records `SmFaceuse.h`, `SmLoopuse.h`,
//! `SmEdgeuse.h`, `SmVertexuse.h`, and `SmTopology.h` / `SmOwningTopology.h`.
//!
//! | Rust                        | Upstream                                              |
//! |-----------------------------|-------------------------------------------------------|
//! | [`Brep`]                    | `SmBrep` (face/edge/vertex lists `m_p*ListHead`, `m_bValidateOnly`; its own members in [`brep::p1`]) |
//! | [`Region`] / [`RegionId`]   | `SmRegion` (minimal: list owner, shell list, void flag) |
//! | [`Shell`] / [`ShellId`]     | `SmShell` (faces, region, type and list head)         |
//! | [`Brep::new_with_infinite_region`] | `SmBrep::SmBrep()` (topology part, CO-PORTED) |
//! | [`Brep::add_attribute`], [`Brep::attach_attribute`], [`Brep::find_attribute`], [`Brep::entity_attributes`], [`Brep::remove_attribute`], [`Brep::clear_attributes`] | `SmAObject::AddAttribute`, `FindAttribute`, `GetAttributes`, `RemoveAttribute`, `ClearAttributes` on the B-rep's topology objects (their `m_pAttributes`, kept in one store per B-rep) |
//! | [`Brep::notify_serial`]     | (none: the B-rep's kernel-issued notification serial; CO-PORTED by `topology.brep_p3`) |
//! | [`Faceuse`] / [`FaceuseId`] | `SmFaceuse` (unit `topology.edgeuse_p1`)              |
//! | [`Face`] / [`FaceId`]       | `SmFace` (unit `topology.face_p2`)                    |
//! | [`Loopuse`] / [`LoopuseId`] | `SmLoopuse` (unit `topology.loopuse`)                 |
//! | [`Loop`] / [`LoopId`]       | `SmLoop`                                              |
//! | [`Edgeuse`] / [`EdgeuseId`] | `SmEdgeuse` (unit `topology.edgeuse_p1`)              |
//! | [`Edge`] / [`EdgeId`]       | `SmEdge`                                              |
//! | [`Vertexuse`] / [`VertexuseId`] | `SmVertexuse` (unit `topology.vertexuse`)         |
//! | [`Vertex`] / [`VertexId`]   | `SmVertex` (unit `topology.vertex`)                   |
//! | [`ObjectHandle`]            | an `SmObject*` a record keeps but never dereferences  |
//! | [`Arena`]                   | upstream's intrusive `SmListNode` linked lists        |
//!
//! Upstream links entities with raw pointers in intrusive lists; the port stores each
//! kind in a flat [`Arena`] owned by the [`Brep`] and links them with typed ids, so
//! iteration order is insertion order (deterministic) and there is no shared
//! ownership. This file is the **skeleton** shared by every unit: the record fields
//! below are the minimum the scaffolding needs. The topology units in
//! the port's unit plan (regions, face/loop/edge/vertex uses, geometry binding,
//! tolerances, attributes) extend these records; keep the id/arena/accessor shape.
//!
//! The use records and the fields marked "CO-PORTED" were added by unit
//! `topology.edgeuse_p1` (the minimum its functions read). An owner's circular
//! `m_pList` / `m_pNext` / `m_pLast` list is a `Vec` of ids in list order from the
//! head (`m_pList`); an object's `m_pNext` / `m_pLast` are its neighbours in that
//! `Vec` (cyclically). The low-level `add_*_record` and `*_mut` accessors are the
//! friend writes of `SmBrepConstructor`: they link records without validation (a
//! B-rep graph is cyclic, so a record may name ids added later).

pub mod api_files;
pub mod api_projection;
pub mod brep;
pub mod brep_cache;
pub mod brep_constructor;
pub mod brep_data;
pub mod brep_data_write;
pub mod database_io;
pub mod edge;
pub mod edgeuse;
pub mod face;
pub mod geometry_write;
mod ids;
pub mod integrity;
pub mod loopuse;
pub mod part_file;
pub mod proto_topology;
pub mod shell;
pub(crate) mod stamped;
#[allow(clippy::module_inception)]
pub mod topology;
pub mod topology_traverser;
pub mod trimming_tools;
pub mod vertex;
pub mod vertexuse;

pub use ids::{
    ArenaId, BrepId, EdgeId, EdgeuseId, FaceId, FaceuseId, LoopId, LoopuseId, RegionId, ShellId,
    VertexId, VertexuseId,
};

use core::marker::PhantomData;
use stamped::{Origin, Stamp, Stamped, WriteLog};
use std::collections::btree_map::Entry;
use std::sync::Arc;

use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{Attribute, AttributeHandle, AttributeStore, ObjectKey};
use crate::geom::context::IdentitySlot;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::solution_array::{ObjectKind, SolutionObject};
use crate::geom::tol::{USE_DEFAULT, ZONE_TOL_3D};
use crate::geom::vector2d::Point2;
use crate::heal::gap::{EdgeEdgeGap, EdgeFaceGap, VertexEdgeGap, VertexFaceGap};
use crate::math::{Point3, BIG_DOUBLE};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::poly::PolyVertexId;
use crate::surface::surface::p2::DropCurveFail;
use crate::surface::surface::Surface;

/// A copy-on-write handle to a big arena of a [`Brep`]: `Clone` is a deep copy (as for
/// a plain `Arena`), [`Shared::share`] is a refcount bump, and the first write through
/// `DerefMut` of a shared handle copies the arena, so every writer behaves as on an
/// unshared one. Used by [`Brep::clone_sharing_surface_caches`] for the arenas a query's
/// snapshot only reads.
#[derive(Debug)]
struct Shared<T>(Arc<T>);

impl<T> Shared<T> {
    fn share(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    fn copy(&self, share: bool) -> Self
    where
        T: Clone,
    {
        if share {
            self.share()
        } else {
            self.clone()
        }
    }
}

impl<T: Default> Default for Shared<T> {
    fn default() -> Self {
        Self(Arc::default())
    }
}

impl<T: Clone> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(Arc::new((*self.0).clone()))
    }
}

impl<T> core::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: Clone> core::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        Arc::make_mut(&mut self.0)
    }
}

/// A dense store of `T` addressed by typed id `I`. Items are appended; an item can
/// be removed (upstream's `delete` of a topology object, unit `topology.brep_p4`),
/// which empties its slot for good: ids are never reused, so the ids of the other
/// items do not change, and iteration skips the empty slots.
#[derive(Debug, Clone, PartialEq)]
pub struct Arena<I, T> {
    items: Vec<Option<T>>,
    live: usize,
    _id: PhantomData<fn() -> I>,
}

impl<I, T> Default for Arena<I, T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            live: 0,
            _id: PhantomData,
        }
    }
}

impl<I: ArenaId, T> Arena<I, T> {
    /// Appends an item and returns its id.
    ///
    /// Fails with [`SolidError::InvalidInput`] if the arena already holds `u32::MAX`
    /// slots or cannot grow (allocation failure).
    pub fn insert(&mut self, item: T) -> Result<I> {
        let index = u32::try_from(self.items.len()).map_err(|_| SolidError::InvalidInput {
            operation: "topology::Arena::insert",
            reason: "arena is full",
        })?;
        self.items
            .try_reserve(1)
            .map_err(|_| SolidError::InvalidInput {
                operation: "topology::Arena::insert",
                reason: "arena cannot grow",
            })?;
        self.items.push(Some(item));
        self.live = self.live.saturating_add(1);
        Ok(I::from_index(index))
    }

    /// Removes the item with id `id` (upstream `delete`) and returns it; `None` if the
    /// id is out of range or already removed. The slot stays empty.
    pub fn remove(&mut self, id: I) -> Option<T> {
        let item = self.items.get_mut(id.index() as usize)?.take()?;
        self.live = self.live.saturating_sub(1);
        Some(item)
    }

    /// The item with id `id`, or `None` if the id is out of range or removed.
    #[must_use]
    pub fn get(&self, id: I) -> Option<&T> {
        self.items.get(id.index() as usize)?.as_ref()
    }

    /// Mutable access to the item with id `id`.
    #[must_use]
    pub fn get_mut(&mut self, id: I) -> Option<&mut T> {
        self.items.get_mut(id.index() as usize)?.as_mut()
    }

    /// Number of items (removed ones not counted).
    #[must_use]
    pub fn len(&self) -> usize {
        self.live
    }

    /// Number of slots, removed items included: the index the next item takes.
    #[must_use]
    pub(crate) fn slot_count(&self) -> usize {
        self.items.len()
    }

    /// True when the arena holds no item.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Iterates `(id, item)` in insertion order, skipping removed items.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (I, &T)> + DoubleEndedIterator + '_ {
        ArenaIter {
            inner: self.items.iter().enumerate(),
            remaining: self.live,
            _id: PhantomData,
        }
    }

    /// Iterates ids in insertion order, skipping removed items.
    pub fn ids(&self) -> impl ExactSizeIterator<Item = I> + DoubleEndedIterator + '_ {
        self.iter().map(|(id, _)| id)
    }
}

/// The iterator behind [`Arena::iter`]: `(id, item)` in insertion order, skipping
/// removed items.
#[derive(Debug, Clone)]
struct ArenaIter<'a, I, T> {
    inner: core::iter::Enumerate<core::slice::Iter<'a, Option<T>>>,
    remaining: usize,
    _id: PhantomData<fn() -> I>,
}

impl<'a, I: ArenaId, T> Iterator for ArenaIter<'a, I, T> {
    type Item = (I, &'a T);

    fn next(&mut self) -> Option<Self::Item> {
        // Arena length never exceeds u32::MAX (checked in `insert`), so the cast is
        // lossless.
        for (i, slot) in self.inner.by_ref() {
            if let Some(t) = slot {
                self.remaining = self.remaining.saturating_sub(1);
                return Some((I::from_index(i as u32), t));
            }
        }
        None
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<I: ArenaId, T> DoubleEndedIterator for ArenaIter<'_, I, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        while let Some((i, slot)) = self.inner.next_back() {
            if let Some(t) = slot {
                self.remaining = self.remaining.saturating_sub(1);
                return Some((I::from_index(i as u32), t));
            }
        }
        None
    }
}

impl<I: ArenaId, T> ExactSizeIterator for ArenaIter<'_, I, T> {}

/// An `SmObject*` a topology record keeps but never dereferences (the surface,
/// curve and B-rep pointers of an `SmDropCurveFail`): the object's kind and the
/// identity it is attributed and notified under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectHandle {
    /// What the object is.
    pub kind: ObjectKind,
    /// Its identity.
    pub key: ObjectKey,
}

impl SolutionObject for ObjectHandle {
    fn kind(&self) -> ObjectKind {
        self.kind
    }
}

/// A vertex (`SmVertex`): a point where edges meet (the methods are in unit
/// `topology.vertex`, [`vertex`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Vertex {
    /// `m_vPoint`: position in model space.
    pub point: Point3,
    /// `m_sZoneTol3d` (`SM_USE_OLDTOL`): the vertex tolerance.
    pub tolerance: f64,
    /// `m_pList` / `m_lListSize`: the vertex's vertex uses in list order from the head
    /// (the primary vertex use, `GetPrimaryVertexuse`, is first).
    pub vertexuses: Vec<VertexuseId>,
    /// `m_pPolyVertex3D`: the temporary back pointer to the 3D poly vertex made from the
    /// vertex during tessellation.
    pub poly_vertex: Option<PolyVertexId>,
}

impl Default for Vertex {
    /// `SmVertex()`: at the origin, tolerance `0`, no vertex uses, no poly vertex.
    fn default() -> Self {
        Self {
            point: Point3::new(0.0, 0.0, 0.0),
            tolerance: 0.0,
            vertexuses: Vec::new(),
            poly_vertex: None,
        }
    }
}

/// An edge (`SmEdge`): a bounded curve between two vertices.
#[derive(Debug, Clone)]
pub struct Edge {
    /// Start and end vertex (equal for a closed edge), as set when the edge was made.
    /// Upstream has no such field: `GetVertices` / `GetStartVertex` read the ends through
    /// the edge and vertex uses ([`edge::vertices`], [`edge::start_end_vertices`]), and
    /// topology edits inside an operation (vertex merges, edge splits) rewire only those
    /// uses. Inside an operation read the ends through the uses; the public operations
    /// refresh this pair before they return ([`Brep::refresh_cached_topology`]).
    pub vertices: [VertexId; 2],
    /// `m_pList` (CO-PORTED): the edge's edge uses in radial list order; the first is
    /// the primary edge use (`GetPrimaryEdgeuse`).
    pub edgeuses: Vec<EdgeuseId>,
    /// `m_vInterval` (CO-PORTED): the used parameter interval of the curve.
    pub interval: Extent1d,
    /// `m_sZoneTol3d` (CO-PORTED, `SM_USE_OLDTOL`): the edge tolerance.
    pub tolerance: f64,
    /// `m_pCurve` (CO-PORTED): the edge's 3D curve.
    pub curve: Option<Curve>,
}

/// One oriented use of an edge in a loop (upstream `SmEdgeuse`, simplified).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopEdge {
    /// The edge used.
    pub edge: EdgeId,
    /// True when the loop traverses the edge from `vertices[0]` to `vertices[1]`.
    pub forward: bool,
}

/// A closed boundary loop of a face (`SmLoop`).
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    /// Face this loop bounds. Port-only: upstream's `GetFace` goes through the loop use
    /// and its face use. Refreshed by [`Brep::refresh_cached_topology`].
    pub face: FaceId,
    /// Edges in traversal order. Port-only builder data (upstream walks the loop use's
    /// edge uses); after a refresh ([`Brep::refresh_cached_topology`]) the primary loop
    /// use's edge-use cycle.
    pub edges: Vec<LoopEdge>,
    /// `m_pLU` (CO-PORTED): the primary loop use (`GetLoopuse`).
    pub loopuse: Option<LoopuseId>,
}

/// A face (`SmFace`): a bounded region of a surface. The methods are in unit
/// `topology.face_p2` ([`face::p2`]).
#[derive(Debug, Clone)]
pub struct Face {
    /// Shell containing this face. Port-only: upstream's `GetShell` reads the primary
    /// face use's owner, and the native shell moves update only that; read it through
    /// the face use inside an operation. Refreshed by [`Brep::refresh_cached_topology`].
    pub shell: ShellId,
    /// Boundary loops; upstream keeps the outer loop first. Port-only: upstream reaches
    /// them through the primary face use's loop uses. Refreshed by
    /// [`Brep::refresh_cached_topology`] in upstream's iteration order, the primary face
    /// use's loop-use list order.
    pub loops: Vec<LoopId>,
    /// `m_pSurface`: the face's surface (`GetSurface`).
    pub surface: Option<Surface>,
    /// `m_pFU`: the primary (upward, [`OrientType::Same`]) face use
    /// (`GetUpwardFaceuse`).
    pub faceuse: Option<FaceuseId>,
    /// `m_vUVDomain`: the domain of the surface the face uses (`GetUVDomain`).
    pub uv_domain: Extent2d,
    /// `m_bRectangularTrim` (an `SmBoolean`: `1` the face has one rectangular outer
    /// loop of four iso trim curves spanning [`Face::uv_domain`], `0` it has not,
    /// [`face::p2::UNSURE`] not yet known).
    pub rectangular_trim: i32,
    /// `m_sZoneTol3d` (`SM_USE_OLDTOL`): the face tolerance (`GetTolerance`).
    pub tolerance: f64,
}

impl Face {
    /// `SmFace()` in `shell`: no loops, surface or face use, the "inside out" UV
    /// domain, rectangular trim [`face::p2::UNSURE`] and tolerance `0`.
    #[must_use]
    pub const fn new(shell: ShellId) -> Self {
        Self {
            shell,
            loops: Vec::new(),
            surface: None,
            faceuse: None,
            uv_domain: Extent2d::new(),
            rectangular_trim: face::p2::UNSURE,
            tolerance: 0.0,
        }
    }
}

/// A shell (`SmShell`): a connected set of faces.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shell {
    /// Faces of the shell, in insertion order. Port-only: upstream reaches them through
    /// the shell's face uses; after a refresh ([`Brep::refresh_cached_topology`]) in
    /// upstream's iteration order, the shell's face-use member order, each face once.
    pub faces: Vec<FaceId>,
    /// `m_pListOwner` (CO-PORTED): the region owning the shell (`GetRegion`).
    pub region: Option<RegionId>,
    /// Native `m_tShellType`, independent of the list head during construction.
    pub shell_type: shell::ShellType,
    /// Native list members in head-first circular traversal order.
    pub members: shell::ShellMembers,
}

/// A region (`SmRegion`, CO-PORTED minimal record).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Region {
    /// `m_pListOwner != NULL`: the region is on the B-rep's region list, so
    /// `GetBrep` reaches the B-rep.
    pub in_brep: bool,
    /// Native region shell list, in traversal order from its head.
    pub shells: Vec<ShellId>,
    /// Native `SmBoolean` `m_bIsVoidFlag` (0 at construction; 2 is `UNSURE`).
    pub is_void: i32,
}

/// One use of a face (`SmFaceuse`): the face seen from one side.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Faceuse {
    /// `m_pListOwner`: the shell owning the face use (`GetShell`).
    pub shell: Option<ShellId>,
    /// `m_pF`: the face used (`GetFace`).
    pub face: Option<FaceId>,
    /// `m_pFUMate`: the face's other face use (`GetMate`).
    pub mate: Option<FaceuseId>,
    /// `m_eOrientation`: [`OrientType::Same`] when the face use normal is the
    /// surface normal.
    pub orientation: OrientType,
    /// `m_pList`: the loop uses, outer loop use first.
    pub loopuses: Vec<LoopuseId>,
    /// Literal sibling links when present, even if the owner has no list head.
    /// `None` uses the owner's canonical face-use vector during construction.
    pub sibling_links: Option<shell::FaceuseSiblingLinks>,
}

/// What a loop use starts from (`m_tLoopuseType` and `m_pEUorVU`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopuseStart {
    /// `SmUnknown_TYPE` (a loop use not yet built).
    #[default]
    Unknown,
    /// `SmEdgeuse_TYPE`: the loop's start edge use.
    Edgeuse(Option<EdgeuseId>),
    /// `SmVertexuse_TYPE`: the single vertex use of a vertex loop.
    Vertexuse(Option<VertexuseId>),
}

/// One use of a loop (`SmLoopuse`; `Default` is `SmLoopuse()`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Loopuse {
    /// `m_pListOwner` as an `SmFaceuse` (`GetFaceuse`).
    pub faceuse: Option<FaceuseId>,
    /// `m_pL`: the loop used (`GetLoop`).
    pub loop_: Option<LoopId>,
    /// `m_pLUMate`: the loop use on the face's other side (`GetOtherLoopuse`).
    pub mate: Option<LoopuseId>,
    /// `m_tLoopuseType` and `m_pEUorVU`.
    pub start: LoopuseStart,
    /// `m_eOrientation` (unit `topology.loopuse`): [`OrientType::Same`] for an outer
    /// loop use, [`OrientType::Opposite`] for an inner one.
    pub orientation: OrientType,
}

/// What an edge use connects to (`m_tEdgeuseType` and `m_pSorLU`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EdgeuseOwner {
    /// `SmUnknown_TYPE` (the constructor's value).
    #[default]
    Unknown,
    /// `SmLoopuse_TYPE`: an edge in a face, connected through a loop use.
    Loopuse(Option<LoopuseId>),
    /// `SmShell_TYPE`: a wire edge, connected to a region through a shell.
    Shell(Option<ShellId>),
}

/// One use of an edge (`SmEdgeuse`): the edge seen from one face side or one wire
/// end.
#[derive(Debug, Clone)]
pub struct Edgeuse {
    /// `m_pListOwner`: the edge used (`GetEdge`).
    pub edge: Option<EdgeId>,
    /// `m_tEdgeuseType` and `m_pSorLU`.
    pub owner: EdgeuseOwner,
    /// `m_pCCW`: the next edge use counter-clockwise in the loop.
    pub ccw: Option<EdgeuseId>,
    /// `m_pCW`: the next edge use clockwise in the loop.
    pub cw: Option<EdgeuseId>,
    /// `m_pVU`: the vertex use at the edge use's start.
    pub vertexuse: Option<VertexuseId>,
    /// `m_eOrientation`: [`OrientType::Same`] when the edge use runs with its edge's
    /// curve.
    pub orientation: OrientType,
    /// `m_pUVTrimCurve`: the 2D trim curve, kept on the [`OrientType::Same`] member
    /// of a mated pair (the edge use is its owner). Upstream's `SmBSplineCurve*`: a
    /// B-spline curve or one of its derived kinds (`SmLine`, ...).
    pub uv_trim_curve: Option<Curve>,
    /// `m_sMaxEdgeFaceGap3d`: the cached largest edge/face gap.
    pub max_edge_face_gap: EdgeFaceGap,
    /// `m_sEdgeCCWEdgeGap3d`: the cached gap to the counter-clockwise edge use.
    pub edge_ccw_edge_gap: EdgeEdgeGap,
    /// `m_pDropCurveFail`: what the last `CreateUVTrimCurve` recorded.
    pub drop_curve_fail: Option<Box<DropCurveFail<ObjectHandle>>>,
}

impl Default for Edgeuse {
    /// `SmEdgeuse()`: unlinked, unknown type and orientation, gaps reset.
    fn default() -> Self {
        Self {
            edge: None,
            owner: EdgeuseOwner::Unknown,
            ccw: None,
            cw: None,
            vertexuse: None,
            orientation: OrientType::Unknown,
            uv_trim_curve: None,
            max_edge_face_gap: EdgeFaceGap::new(),
            edge_ccw_edge_gap: EdgeEdgeGap::new(),
            drop_curve_fail: None,
        }
    }
}

/// What a vertex use connects to (`m_tVertexuseType` and `m_pSorLUorEU`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VertexuseOwner {
    /// `SmUnknown_TYPE`.
    #[default]
    Unknown,
    /// `SmEdgeuse_TYPE`: the vertex at an edge use's start.
    Edgeuse(Option<EdgeuseId>),
    /// `SmLoopuse_TYPE`: the vertex of a vertex loop.
    Loopuse(Option<LoopuseId>),
    /// `SmShell_TYPE`: a vertex alone in a region.
    Shell(Option<ShellId>),
}

/// One use of a vertex (`SmVertexuse`; the methods are in unit `topology.vertexuse`,
/// [`vertexuse`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vertexuse {
    /// `m_pListOwner`: the vertex used (`GetVertex`).
    pub vertex: Option<VertexId>,
    /// `m_tVertexuseType` and `m_pSorLUorEU`.
    pub owner: VertexuseOwner,
    /// `m_sVertexEdgeGap3d`: the cached vertex/edge gap.
    pub vertex_edge_gap: VertexEdgeGap,
    /// `m_sVertexFaceGap3d`: the cached vertex/face gap.
    pub vertex_face_gap: VertexFaceGap,
    /// `m_sUVPoint` (`GetUVPoint` / `SetUVPoint`; `(SM_BIG_DOUBLE, SM_BIG_DOUBLE)`
    /// until set).
    pub uv_point: Point2,
}

impl Default for Vertexuse {
    /// `SmVertexuse()`: unlinked, unknown type, gaps reset, UV point
    /// `(SM_BIG_DOUBLE, SM_BIG_DOUBLE)`.
    fn default() -> Self {
        Self {
            vertex: None,
            owner: VertexuseOwner::Unknown,
            vertex_edge_gap: VertexEdgeGap::new(),
            vertex_face_gap: VertexFaceGap::new(),
            uv_point: Point2::new(BIG_DOUBLE, BIG_DOUBLE),
        }
    }
}

/// How a B-rep names its topology entities as the owners of its geometry (upstream's
/// owner pointers): the port has no object pointers, so a geometry owner is an
/// [`ObjectRef`](crate::geom::object::ObjectRef) under one of these schemes. A routine
/// that attaches new geometry to topology (`SmEdgeuse::SetUVTrimCurve`'s `SetOwner`)
/// names its owner by the B-rep's scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NamingScheme {
    /// Not recorded: such routines leave the new geometry without owner (the caller
    /// names it with its own identities), except a UV trim curve, which
    /// `SetUVTrimCurve` always owns by its holder: under the edge use's identity of
    /// [`NamingScheme::Arena`] (its notification identity).
    #[default]
    Unknown,
    /// The Euler operators' notification identities
    /// (`topology::loopuse::notify_ref`).
    Notify,
    /// A caller's own identities (a `TopologyEnv` / `NotifyEnv` `key_of`), recorded per
    /// edge, face and edge use where the B-rep was built (`Brep::geometry_owner_keys`):
    /// such routines name the new geometry by the recorded key, and leave it without
    /// owner when none is recorded.
    Caller,
    /// The arena identities the crate's imported B-reps use
    /// ([`brep_cache::arena_identity`]:
    /// the entity's type code and arena index).
    Arena,
}

/// The identity `entity` owns geometry under in a B-rep of naming `naming` that
/// records `recorded` for it: [`Brep::owner_identity`] without the B-rep.
#[must_use]
pub fn owner_identity_of(
    naming: NamingScheme,
    recorded: Option<crate::geom::object::ObjectRef>,
    entity: EntityRef,
) -> crate::geom::object::ObjectRef {
    match (naming, recorded) {
        (NamingScheme::Caller, Some(key)) => key,
        _ => scheme_owner_identity(naming, entity),
    }
}

/// The identity a B-rep of naming `naming` names `entity` by when it records none:
/// the Euler operators' notification identity ([`loopuse::notify_ref`]) under
/// [`NamingScheme::Notify`], else the arena identity of the crate's imported B-reps
/// ([`brep_cache::arena_identity`]) for edges, faces, vertices and the B-rep, and the
/// notification identity for the other entities (edge uses among them).
#[must_use]
pub fn scheme_owner_identity(
    naming: NamingScheme,
    entity: EntityRef,
) -> crate::geom::object::ObjectRef {
    use brep_cache::{arena_identity, CacheObject};
    if naming == NamingScheme::Notify {
        return loopuse::notify_ref(entity);
    }
    match entity {
        EntityRef::Edge(x) => arena_identity(CacheObject::Edge(x)),
        EntityRef::Face(x) => arena_identity(CacheObject::Face(x)),
        EntityRef::Vertex(x) => arena_identity(CacheObject::Vertex(x)),
        EntityRef::Brep(_) => arena_identity(CacheObject::Brep),
        other => loopuse::notify_ref(other),
    }
}

/// A boundary representation (`SmBrep`): arenas of shells, faces, loops, edges and
/// vertices linked by typed ids.
///
/// # Copying
///
/// `Brep` is not `Clone` (#2715): a field-by-field copy would drop every curve's and
/// surface's owner, and a body whose faces own no surface queries, operates on and
/// saves wrongly. Say which copy you mean:
/// - [`brep::p3::brep_copy`] (`SmApiBrepCopy`): an independent body to operate on,
///   edit or save. It owns its geometry under its own naming; its arena ids are new.
///   ([`brep::p3::api_brep_copy`] notifies it through the caller's environment.)
/// - [`Brep::clone_standing_for_self`]: a private copy that stands for this B-rep,
///   with the same ids, key and naming, and geometry that keeps its owners. Use it
///   for a scratch copy a query addresses by this B-rep's ids.
/// - [`Brep::clone_standing_for_self_keeping_definitions`]: the same, for a working copy
///   an operation builds geometry from, which keeps each face surface's definition.
/// - [`Brep::with_rollback`] (inside the crate, `snapshot`/`restore`): an operation's
///   rollback, putting this B-rep back exactly as it was.
#[derive(Debug)]
pub struct Brep {
    shells: Stamped<Arena<ShellId, Shell>>,
    faces: Stamped<Arena<FaceId, Face>>,
    loops: Stamped<Arena<LoopId, Loop>>,
    edges: Stamped<Shared<Arena<EdgeId, Edge>>>,
    vertices: Stamped<Arena<VertexId, Vertex>>,
    regions: Stamped<Arena<RegionId, Region>>,
    infinite_region: Stamped<Option<RegionId>>,
    faceuses: Stamped<Arena<FaceuseId, Faceuse>>,
    loopuses: Stamped<Arena<LoopuseId, Loopuse>>,
    edgeuses: Stamped<Shared<Arena<EdgeuseId, Edgeuse>>>,
    vertexuses: Stamped<Arena<VertexuseId, Vertexuse>>,
    /// `m_bValidateOnly`.
    validate_only: Stamped<bool>,
    /// `m_sThisZoneTol3d` (CO-PORTED by `topology.edgeuse_p2`): the B-rep's tolerance.
    tolerance: Stamped<f64>,
    /// The identity the B-rep is attributed and notified under (`SmBrep*`).
    key: Stamped<ObjectKey>,
    /// `SmOwningTopology::m_pList` of the B-rep (unit `topology.brep_p1`): the head of
    /// its circular region list, `None` for the first region record.
    region_list_head: Stamped<Option<RegionId>>,
    /// The circular region list's link order (unit `topology.brep_p1`), from
    /// [`Brep::region_list_head`] when it was last moved. Regions on the list
    /// (`Region::in_brep`) that are not in it follow in arena order: that is upstream's
    /// `PostInsert` (append at the tail, before the head). Empty while the list is still
    /// in arena order (the head never moved past an append).
    region_order: Stamped<Vec<RegionId>>,
    /// `m_pFaceListHead` (unit `topology.brep_p1`): the face list in its list order
    /// (every face record, once; an importer may reorder it). Upstream appends on
    /// `PostInsert` and unlinks on `Remove`: `remove_*_record` takes the id off this
    /// list and its siblings below, as `add_*_record` appends it.
    face_list: Stamped<Vec<FaceId>>,
    /// `m_pEdgeListHead` (unit `topology.brep_p1`): the edge list in its list order.
    edge_list: Stamped<Vec<EdgeId>>,
    /// `m_pVertexListHead` (unit `topology.brep_p1`): the vertex list in its list order.
    vertex_list: Stamped<Vec<VertexId>>,
    /// `m_bEditingEnabled` (unit `topology.brep_p1`): the B-rep is being edited, so
    /// trimmed-surface caches skip the trimmed face data.
    editing_enabled: Stamped<bool>,
    /// `m_dThisModelSizeEstimate` (unit `topology.brep_p1`).
    model_size_estimate: Stamped<f64>,
    /// `m_dThisLargeSmallSizeRatio` (unit `topology.brep_p1`).
    large_small_size_ratio: Stamped<f64>,
    /// `m_pDeletedSurfaces` (unit `topology.brep_p1`): surfaces removed from the B-rep
    /// that are kept until the operation ends because they may still be referenced.
    deleted_surfaces: Stamped<Vec<Surface>>,
    /// Faces whose surface's owner a running `SmFace::CreateUVTrimCurves` /
    /// `SmEdgeuse::CreateUVTrimCurve` has temporarily cleared (`SmRescueSurfaceOwner`,
    /// `SmTemporaryChangeValue` on `m_pOwner`), one entry per active clearing. While a
    /// face is listed its surface has no face upstream (`GetFace()` is `NULL`), which
    /// the port's surface owners (not set on every imported face surface) cannot
    /// express on their own.
    surface_owner_cleared: Stamped<Vec<FaceId>>,
    /// (not upstream) How the B-rep names its topology as an owner of geometry
    /// ([`NamingScheme`]).
    naming: Stamped<NamingScheme>,
    /// `m_pLockedBoundingBox` (unit `query.brep`): the box
    /// [`crate::query::brep::lock_bounding_box`] saved, which
    /// [`crate::query::brep::calculate_bounding_box`] returns while it is set. A clone
    /// keeps it (clones stand in for the same B-rep); upstream's copy constructor
    /// (`topology.brep_p3`) starts without one.
    locked_bounding_box: Stamped<Option<Extent3d>>,
    /// The B-rep's kernel-issued notification serial (CO-PORTED by `topology.brep_p3`):
    /// its objects' topology keys hold it (`topology::brep::p3::topology_ref`). A
    /// clone is a new B-rep without one.
    notify_identity: Stamped<IdentitySlot>,
    /// (not upstream) Names this B-rep value for the notify records' seeding progress
    /// (`topology::brep::p3`); a clone is another value without one.
    progress_tag: Stamped<topology::ProgressTag>,
    /// (not upstream) The objects removed from this B-rep value, so a notify record store
    /// made exact for it drops only theirs at its next reset (`topology::brep::p3`); a
    /// copy is another value with a log of its own.
    removals: Stamped<topology::RemovalLog>,
    /// Edge/face/edge-use identities supplied when their geometry was bound. These
    /// record producer provenance; they are never inferred from an opaque geometry
    /// owner.
    geometry_owner_keys:
        Stamped<std::collections::BTreeMap<EntityRef, crate::geom::object::ObjectRef>>,
    /// `SmAObject::m_pAttributes` of the B-rep's topology objects: the caller's and the
    /// kernel's attributes on its faces, edges, ... (keyed by the B-rep-local
    /// [`loopuse::notify_ref`] identity of each entity). A clone copies them.
    attributes: Stamped<AttributeStore>,
    /// (not upstream) The tolerances a read's kept-trim cover raised
    /// ([`Brep::trim_cover_raises`]). A clone copies them.
    trim_cover_raises: Stamped<TrimCoverRaises>,
    /// (not upstream) The edges, edge uses and faces written since an edit last left no
    /// geometry owned under its identities ([`Brep::mark_geometry_writes`]). A copy starts
    /// without one.
    geometry_writes: Stamped<GeometryWriteLog>,
    heal_undo: Stamped<Option<Box<HealUndo>>>,
}

/// Original records, once per id, for topology-preserving local repairs and cache-populating
/// reads. Validation and queries can write gap caches, lazy UV trims and surface caches, so
/// begin recording before the first check, including the neighbours it visits. Use the same
/// exact geometry copies as a full snapshot: ordinary clones lose the curve and surface owners.
#[derive(Debug)]
struct HealUndo {
    faces: std::collections::BTreeMap<FaceId, Face>,
    edges: std::collections::BTreeMap<EdgeId, Edge>,
    vertices: std::collections::BTreeMap<VertexId, Vertex>,
    loops: std::collections::BTreeMap<LoopId, Loop>,
    faceuses: std::collections::BTreeMap<FaceuseId, Faceuse>,
    loopuses: std::collections::BTreeMap<LoopuseId, Loopuse>,
    edgeuses: std::collections::BTreeMap<EdgeuseId, Edgeuse>,
    vertexuses: std::collections::BTreeMap<VertexuseId, Vertexuse>,
    shells: std::collections::BTreeMap<ShellId, Shell>,
    regions: std::collections::BTreeMap<RegionId, Region>,
    tolerance: f64,
    validate_only: bool,
    editing_enabled: bool,
    locked_bounding_box: Option<Extent3d>,
    key: ObjectKey,
    /// The naming ([`Brep::use_arena_naming`] relabels the owners the log keeps in
    /// `geometry_owner_keys`; the two go back together).
    naming: NamingScheme,
    /// The notification identity slot: a serial an edit issues the B-rep is dropped with it,
    /// as a snapshot's restore drops it ([`IdentitySlot::duplicate_for_snapshot`]: the log is
    /// only ever put back in place of the B-rep, or dropped).
    notify_identity: IdentitySlot,
    deleted_surfaces_len: usize,
    /// Each arena's slot count and length, in [`Brep::write_stamps`]' order: an arena that has
    /// them still added and removed no record, so the log puts it back whole.
    arena_counts: [(usize, usize); 10],
    surface_owner_cleared: Vec<FaceId>,
    trim_cover_raises: Option<TrimCoverRaises>,
    geometry_owner_keys:
        Option<std::collections::BTreeMap<EntityRef, crate::geom::object::ObjectRef>>,
    attributes: Option<AttributeStore>,
}

impl HealUndo {
    fn begin(b: &Brep) -> Self {
        Self {
            faces: std::collections::BTreeMap::new(),
            edges: std::collections::BTreeMap::new(),
            vertices: std::collections::BTreeMap::new(),
            loops: std::collections::BTreeMap::new(),
            faceuses: std::collections::BTreeMap::new(),
            loopuses: std::collections::BTreeMap::new(),
            edgeuses: std::collections::BTreeMap::new(),
            vertexuses: std::collections::BTreeMap::new(),
            shells: std::collections::BTreeMap::new(),
            regions: std::collections::BTreeMap::new(),
            tolerance: *b.tolerance,
            validate_only: *b.validate_only,
            editing_enabled: *b.editing_enabled,
            locked_bounding_box: *b.locked_bounding_box,
            key: *b.key,
            naming: *b.naming,
            notify_identity: b.notify_identity.duplicate_for_snapshot(),
            deleted_surfaces_len: b.deleted_surfaces.len(),
            arena_counts: Self::arena_counts(b),
            surface_owner_cleared: b.surface_owner_cleared.clone(),
            trim_cover_raises: None,
            geometry_owner_keys: None,
            attributes: None,
        }
    }

    fn arena_counts(b: &Brep) -> [(usize, usize); 10] {
        [
            (b.shells.slot_count(), b.shells.len()),
            (b.faces.slot_count(), b.faces.len()),
            (b.loops.slot_count(), b.loops.len()),
            (b.edges.slot_count(), b.edges.len()),
            (b.vertices.slot_count(), b.vertices.len()),
            (b.regions.slot_count(), b.regions.len()),
            (b.faceuses.slot_count(), b.faceuses.len()),
            (b.loopuses.slot_count(), b.loopuses.len()),
            (b.edgeuses.slot_count(), b.edgeuses.len()),
            (b.vertexuses.slot_count(), b.vertexuses.len()),
        ]
    }

    /// Which of `b`'s fields, in [`Brep::write_stamps`]' order, [`HealUndo::restore`] will put
    /// back as they came into the edit, read before it runs: the arenas that added and removed
    /// no record, the scalars, the lists and stores it keeps, its own slot (empty again), and
    /// the geometry write log, which no result reads ([`GeometryWriteLog`]; a log the edit
    /// wrote to no longer proves its writes, so it is not trusted after). The rest (the
    /// list orders, the size state, the progress tag, the removal log) it does not keep.
    fn puts_back(&self, b: &Brep) -> [bool; 34] {
        let a = Self::arena_counts(b);
        let same = |i: usize| a.get(i) == self.arena_counts.get(i);
        [
            same(0),                                               // shells
            same(1),                                               // faces
            same(2),                                               // loops
            same(3),                                               // edges
            same(4),                                               // vertices
            same(5),                                               // regions
            false,                                                 // infinite_region
            same(6),                                               // faceuses
            same(7),                                               // loopuses
            same(8),                                               // edgeuses
            same(9),                                               // vertexuses
            true,                                                  // validate_only
            true,                                                  // tolerance
            true,                                                  // key
            false,                                                 // region_list_head
            false,                                                 // region_order
            false,                                                 // face_list
            false,                                                 // edge_list
            false,                                                 // vertex_list
            true,                                                  // editing_enabled
            false,                                                 // model_size_estimate
            false,                                                 // large_small_size_ratio
            b.deleted_surfaces.len() >= self.deleted_surfaces_len, // deleted_surfaces
            true,                                                  // surface_owner_cleared
            true,                                                  // naming
            true,                                                  // locked_bounding_box
            true,                                                  // notify_identity
            false,                                                 // progress_tag
            false,                                                 // removals
            self.geometry_owner_keys.is_some(),                    // geometry_owner_keys
            self.attributes.is_some(),                             // attributes
            self.trim_cover_raises.is_some(),                      // trim_cover_raises
            true,                                                  // geometry_writes
            true,                                                  // heal_undo
        ]
    }

    fn restore(self, b: &mut Brep) -> Result<()> {
        while b.surface_owner_cleared.len() > self.surface_owner_cleared.len() {
            if let Some(f) = b.surface_owner_cleared.pop() {
                if !self.faces.contains_key(&f) {
                    if let Some(s) = b.faces.get(f).and_then(|face| face.surface.as_ref()) {
                        s.end_owner_cleared(f);
                    }
                }
            }
        }
        *b.surface_owner_cleared = self.surface_owner_cleared;
        for (id, value) in self.shells {
            *b.shell_mut(id)? = value;
        }
        for (id, value) in self.regions {
            *b.region_mut(id)? = value;
        }
        for (id, value) in self.faces {
            *b.face_mut(id)? = value;
        }
        for (id, value) in self.loops {
            *b.loop_mut(id)? = value;
        }
        for (id, value) in self.edges {
            *b.edge_mut(id)? = value;
        }
        for (id, value) in self.vertices {
            *b.vertex_mut(id)? = value;
        }
        for (id, value) in self.faceuses {
            *b.faceuse_mut(id)? = value;
        }
        for (id, value) in self.loopuses {
            *b.loopuse_mut(id)? = value;
        }
        for (id, value) in self.edgeuses {
            *b.edgeuse_mut(id)? = value;
        }
        for (id, value) in self.vertexuses {
            *b.vertexuse_mut(id)? = value;
        }
        *b.tolerance = self.tolerance;
        *b.validate_only = self.validate_only;
        *b.editing_enabled = self.editing_enabled;
        *b.locked_bounding_box = self.locked_bounding_box;
        *b.key = self.key;
        *b.naming = self.naming;
        *b.notify_identity = self.notify_identity;
        if b.deleted_surfaces.len() > self.deleted_surfaces_len {
            b.deleted_surfaces.truncate(self.deleted_surfaces_len);
        }
        if let Some(raises) = self.trim_cover_raises {
            *b.trim_cover_raises = raises;
        }
        if let Some(keys) = self.geometry_owner_keys {
            *b.geometry_owner_keys = keys;
        }
        if let Some(attrs) = self.attributes {
            *b.attributes = attrs;
        }
        Ok(())
    }
}

/// [`Brep::mark_geometry_writes`]' log, if marked. Its `Debug` shows nothing of it: no
/// result reads it, and a B-rep printed whole prints the same with or without one. Boxed, so
/// a `Brep` grows by one pointer, not by the log.
#[derive(Default)]
pub(crate) struct GeometryWriteLog(Option<Box<GeometryWrites>>);

impl core::fmt::Debug for GeometryWriteLog {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("GeometryWriteLog")
    }
}

/// The writes [`Brep::mark_geometry_writes`] logs: those of the edge, edge use and face
/// arenas, each with its id, from the mark taken for the identities of `serial`.
pub(crate) struct GeometryWrites {
    serial: u64,
    edges: WriteLog<EdgeId>,
    edgeuses: WriteLog<EdgeuseId>,
    faces: WriteLog<FaceId>,
}

/// The edges, edge uses and faces written since a mark ([`Brep::geometry_written`]), each
/// ascending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GeometryWritten {
    pub(crate) edges: Vec<EdgeId>,
    pub(crate) edgeuses: Vec<EdgeuseId>,
    pub(crate) faces: Vec<FaceId>,
}

/// (not upstream) The edge and vertex tolerances a read's kept-trim cover
/// (`topology::brep::p2::cover_kept_uv_trim_curves`) raised, each as
/// `(before, after)`: the tolerance the read had made and the one the cover set.
///
/// An edge's fit tolerance (`topology::edgeuse::p3::fit_tolerance`) is taken from its
/// tolerance before the raise while the edge still holds the raised value, so a raise
/// that covers a kept trim's distance does not loosen the geometry fitted along the edge,
/// as a raise that covers an edge/face gap does not.
///
/// A clone and a copy (`topology::brep::p3::copy_brep`) carry the entries their entities
/// still hold. A merge into another B-rep does not. A written file
/// (`topology::brep_data_write::BrepData::from_brep`) stores a raised tolerance that is
/// still held as the tolerance before the raise when the raise followed a B-rep file's end
/// check ([`TrimCoverRaises::end_checked`]): the read of the written file then checks the
/// same trims at the same tolerances, keeps the same ones and raises them again, so it
/// fits as the written B-rep does (#16922). A part file's read runs no end check, so a
/// raise it made is written as the edge's own tolerance: written before the raise, the end
/// check of the written file's read could delete trims the part kept. A native rebuild
/// (`topology::api_files::rebuild_native`), which runs no cover, also keeps the raised
/// tolerance as the edge's own.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrimCoverRaises {
    /// The raised edges: `(before, after)` tolerance.
    pub edges: std::collections::BTreeMap<EdgeId, (f64, f64)>,
    /// The vertices the raised edges' tolerances cascaded to: `(before, after)`.
    pub vertices: std::collections::BTreeMap<VertexId, (f64, f64)>,
    /// The raises followed a B-rep file's end check (`sm_CheckAndFixUVTrimCurves`), which
    /// kept every covered trim at the tolerance before its raise; false for a part
    /// file's read, which runs none.
    pub end_checked: bool,
}

impl TrimCoverRaises {
    /// No edge and no vertex raised.
    pub fn is_empty(&self) -> bool {
        self.edges.is_empty() && self.vertices.is_empty()
    }
}

/// A B-rep as it was ([`Brep::snapshot`]), to put back with [`Brep::restore`] in its
/// place: never edited, queried or notified itself. Crate-private, as the pair is: outside
/// the crate an edit is rolled back by [`Brep::with_rollback`], which can only put it back
/// where it was taken.
#[derive(Debug)]
pub struct Snapshot(Brep);

/// A B-rep lent to a query that reads it and may make lazy edits on it (not upstream): it is
/// read through `Deref`, and written only through [`BrepEdit::edit`], so code that writes
/// without asking does not compile. Lent by [`Brep::with_rollback_on_write`], the first
/// [`BrepEdit::edit`] takes the B-rep's snapshot before handing it out; made from a plain
/// `&mut Brep` ([`BrepEdit::new`]), `edit` hands it out as it is.
#[derive(Debug)]
pub struct BrepEdit<'a> {
    brep: &'a mut Brep,
    /// The rollback's snapshot slot ([`Brep::with_rollback_on_write`]), filled by the first
    /// write; `None` for a B-rep lent with no rollback.
    saved: Option<&'a mut Option<Snapshot>>,
}

impl<'a> BrepEdit<'a> {
    /// `brep`, written in place by [`BrepEdit::edit`] (no snapshot).
    #[must_use]
    pub fn new(brep: &'a mut Brep) -> Self {
        Self { brep, saved: None }
    }

    /// This B-rep for a shorter borrow: its writes still take the one snapshot first.
    #[must_use]
    pub fn reborrow(&mut self) -> BrepEdit<'_> {
        BrepEdit {
            brep: &mut *self.brep,
            saved: self.saved.as_deref_mut(),
        }
    }

    /// The B-rep to write: under [`Brep::with_rollback_on_write`], its snapshot is taken
    /// first, once.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], with nothing changed.
    pub fn edit(&mut self) -> Result<&mut Brep> {
        if let Some(saved) = self.saved.as_deref_mut() {
            if saved.is_none() {
                *saved = Some(self.brep.snapshot()?);
            }
        }
        Ok(&mut *self.brep)
    }

    /// Whether a write was asked for under a rollback (its snapshot taken).
    #[must_use]
    pub fn wrote(&self) -> bool {
        self.saved.as_deref().is_some_and(Option::is_some)
    }
}

impl<'a> From<&'a mut Brep> for BrepEdit<'a> {
    fn from(brep: &'a mut Brep) -> Self {
        Self::new(brep)
    }
}

impl core::ops::Deref for BrepEdit<'_> {
    type Target = Brep;

    fn deref(&self) -> &Brep {
        self.brep
    }
}

impl Brep {
    /// The copy constructor; with `share` the edge and edge use arenas (the bulk of a
    /// clone: their curves) are shared copy-on-write instead of copied, so their curves
    /// keep their owners until a write copies the arena.
    fn copy(&self, share: bool) -> Self {
        // a copy is another value: its fields take an origin of their own
        let origin = Origin::new();
        Self {
            shells: Stamped::new((*self.shells).clone(), &origin),
            faces: Stamped::new((*self.faces).clone(), &origin),
            loops: Stamped::new((*self.loops).clone(), &origin),
            edges: Stamped::new(self.edges.copy(share), &origin),
            vertices: Stamped::new((*self.vertices).clone(), &origin),
            regions: Stamped::new((*self.regions).clone(), &origin),
            infinite_region: Stamped::new(*self.infinite_region, &origin),
            faceuses: Stamped::new((*self.faceuses).clone(), &origin),
            loopuses: Stamped::new((*self.loopuses).clone(), &origin),
            edgeuses: Stamped::new(self.edgeuses.copy(share), &origin),
            vertexuses: Stamped::new((*self.vertexuses).clone(), &origin),
            validate_only: Stamped::new(*self.validate_only, &origin),
            tolerance: Stamped::new(*self.tolerance, &origin),
            key: Stamped::new(*self.key, &origin),
            region_list_head: Stamped::new(*self.region_list_head, &origin),
            region_order: Stamped::new((*self.region_order).clone(), &origin),
            face_list: Stamped::new((*self.face_list).clone(), &origin),
            edge_list: Stamped::new((*self.edge_list).clone(), &origin),
            vertex_list: Stamped::new((*self.vertex_list).clone(), &origin),
            editing_enabled: Stamped::new(*self.editing_enabled, &origin),
            model_size_estimate: Stamped::new(*self.model_size_estimate, &origin),
            large_small_size_ratio: Stamped::new(*self.large_small_size_ratio, &origin),
            deleted_surfaces: Stamped::new((*self.deleted_surfaces).clone(), &origin),
            surface_owner_cleared: Stamped::new((*self.surface_owner_cleared).clone(), &origin),
            naming: Stamped::new(*self.naming, &origin),
            locked_bounding_box: Stamped::new(*self.locked_bounding_box, &origin),
            notify_identity: Stamped::new((*self.notify_identity).clone(), &origin),
            progress_tag: Stamped::new((*self.progress_tag).clone(), &origin),
            removals: Stamped::new((*self.removals).clone(), &origin),
            geometry_owner_keys: Stamped::new((*self.geometry_owner_keys).clone(), &origin),
            attributes: Stamped::new((*self.attributes).clone(), &origin),
            trim_cover_raises: Stamped::new((*self.trim_cover_raises).clone(), &origin),
            geometry_writes: Stamped::new(GeometryWriteLog::default(), &origin),
            heal_undo: Stamped::new(None, &origin),
        }
    }
}

/// The write stamps of every field of a [`Brep`] ([`Brep::write_stamps`]): equal for
/// two readings exactly when no field was mutably accessed or replaced between them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteStamps([Stamp; 34]);

impl Brep {
    /// (not upstream) The stamps of every field (see [`stamped`]). Two readings are
    /// equal only when nothing wrote to the B-rep between them: no `*_mut` accessor, no
    /// record added or removed, no setter, no copy put in its place. A mutable access
    /// that changes nothing still counts.
    pub fn write_stamps(&self) -> WriteStamps {
        // every field, by name: a new field must be stamped to compile
        let Self {
            shells,
            faces,
            loops,
            edges,
            vertices,
            regions,
            infinite_region,
            faceuses,
            loopuses,
            edgeuses,
            vertexuses,
            validate_only,
            tolerance,
            key,
            region_list_head,
            region_order,
            face_list,
            edge_list,
            vertex_list,
            editing_enabled,
            model_size_estimate,
            large_small_size_ratio,
            deleted_surfaces,
            surface_owner_cleared,
            naming,
            locked_bounding_box,
            notify_identity,
            progress_tag,
            removals,
            geometry_owner_keys,
            attributes,
            trim_cover_raises,
            geometry_writes,
            heal_undo,
        } = self;
        WriteStamps([
            shells.stamp(),
            faces.stamp(),
            loops.stamp(),
            edges.stamp(),
            vertices.stamp(),
            regions.stamp(),
            infinite_region.stamp(),
            faceuses.stamp(),
            loopuses.stamp(),
            edgeuses.stamp(),
            vertexuses.stamp(),
            validate_only.stamp(),
            tolerance.stamp(),
            key.stamp(),
            region_list_head.stamp(),
            region_order.stamp(),
            face_list.stamp(),
            edge_list.stamp(),
            vertex_list.stamp(),
            editing_enabled.stamp(),
            model_size_estimate.stamp(),
            large_small_size_ratio.stamp(),
            deleted_surfaces.stamp(),
            surface_owner_cleared.stamp(),
            naming.stamp(),
            locked_bounding_box.stamp(),
            notify_identity.stamp(),
            progress_tag.stamp(),
            removals.stamp(),
            geometry_owner_keys.stamp(),
            attributes.stamp(),
            trim_cover_raises.stamp(),
            geometry_writes.stamp(),
            heal_undo.stamp(),
        ])
    }
}

impl Brep {
    /// (not upstream) Gives each field the stamp `stamps` holds for it, in
    /// [`Brep::write_stamps`]' order, without counting a write: for a rollback that knows which
    /// stamps the fields' values have (see [`stamped`]).
    fn set_write_stamps(&mut self, stamps: [Stamp; 34]) {
        let Self {
            shells,
            faces,
            loops,
            edges,
            vertices,
            regions,
            infinite_region,
            faceuses,
            loopuses,
            edgeuses,
            vertexuses,
            validate_only,
            tolerance,
            key,
            region_list_head,
            region_order,
            face_list,
            edge_list,
            vertex_list,
            editing_enabled,
            model_size_estimate,
            large_small_size_ratio,
            deleted_surfaces,
            surface_owner_cleared,
            naming,
            locked_bounding_box,
            notify_identity,
            progress_tag,
            removals,
            geometry_owner_keys,
            attributes,
            trim_cover_raises,
            geometry_writes,
            heal_undo,
        } = self;
        let [s0, s1, s2, s3, s4, s5, s6, s7, s8, s9, s10, s11, s12, s13, s14, s15, s16, s17, s18, s19, s20, s21, s22, s23, s24, s25, s26, s27, s28, s29, s30, s31, s32, s33] =
            stamps;
        shells.set_stamp(s0);
        faces.set_stamp(s1);
        loops.set_stamp(s2);
        edges.set_stamp(s3);
        vertices.set_stamp(s4);
        regions.set_stamp(s5);
        infinite_region.set_stamp(s6);
        faceuses.set_stamp(s7);
        loopuses.set_stamp(s8);
        edgeuses.set_stamp(s9);
        vertexuses.set_stamp(s10);
        validate_only.set_stamp(s11);
        tolerance.set_stamp(s12);
        key.set_stamp(s13);
        region_list_head.set_stamp(s14);
        region_order.set_stamp(s15);
        face_list.set_stamp(s16);
        edge_list.set_stamp(s17);
        vertex_list.set_stamp(s18);
        editing_enabled.set_stamp(s19);
        model_size_estimate.set_stamp(s20);
        large_small_size_ratio.set_stamp(s21);
        deleted_surfaces.set_stamp(s22);
        surface_owner_cleared.set_stamp(s23);
        naming.set_stamp(s24);
        locked_bounding_box.set_stamp(s25);
        notify_identity.set_stamp(s26);
        progress_tag.set_stamp(s27);
        removals.set_stamp(s28);
        geometry_owner_keys.set_stamp(s29);
        attributes.set_stamp(s30);
        trim_cover_raises.set_stamp(s31);
        geometry_writes.set_stamp(s32);
        heal_undo.set_stamp(s33);
    }
}

impl Default for Brep {
    fn default() -> Self {
        let origin = Origin::new();
        Self {
            shells: Stamped::new(Arena::default(), &origin),
            faces: Stamped::new(Arena::default(), &origin),
            loops: Stamped::new(Arena::default(), &origin),
            edges: Stamped::new(Shared::default(), &origin),
            vertices: Stamped::new(Arena::default(), &origin),
            regions: Stamped::new(Arena::default(), &origin),
            infinite_region: Stamped::new(None, &origin),
            faceuses: Stamped::new(Arena::default(), &origin),
            loopuses: Stamped::new(Arena::default(), &origin),
            edgeuses: Stamped::new(Shared::default(), &origin),
            vertexuses: Stamped::new(Arena::default(), &origin),
            validate_only: Stamped::new(false, &origin),
            tolerance: Stamped::new(ZONE_TOL_3D, &origin),
            key: Stamped::new(ObjectKey(0), &origin),
            region_list_head: Stamped::new(None, &origin),
            region_order: Stamped::new(Vec::new(), &origin),
            face_list: Stamped::new(Vec::new(), &origin),
            edge_list: Stamped::new(Vec::new(), &origin),
            vertex_list: Stamped::new(Vec::new(), &origin),
            editing_enabled: Stamped::new(false, &origin),
            model_size_estimate: Stamped::new(USE_DEFAULT, &origin),
            large_small_size_ratio: Stamped::new(USE_DEFAULT, &origin),
            deleted_surfaces: Stamped::new(Vec::new(), &origin),
            surface_owner_cleared: Stamped::new(Vec::new(), &origin),
            naming: Stamped::new(NamingScheme::Unknown, &origin),
            locked_bounding_box: Stamped::new(None, &origin),
            notify_identity: Stamped::new(IdentitySlot::default(), &origin),
            progress_tag: Stamped::new(topology::ProgressTag::default(), &origin),
            removals: Stamped::new(topology::RemovalLog::default(), &origin),
            geometry_owner_keys: Stamped::new(std::collections::BTreeMap::new(), &origin),
            attributes: Stamped::new(AttributeStore::default(), &origin),
            trim_cover_raises: Stamped::new(TrimCoverRaises::default(), &origin),
            geometry_writes: Stamped::new(GeometryWriteLog::default(), &origin),
            heal_undo: Stamped::new(None, &origin),
        }
    }
}

fn not_found<I: ArenaId>(operation: &'static str, id: I) -> SolidError {
    SolidError::NotFound {
        operation,
        entity: id.entity(),
    }
}

impl Brep {
    /// An empty B-rep.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `SmBrep()` (CO-PORTED by `topology.brep_p10` from unit `topology.brep_p3`, the
    /// topology part only): an empty B-rep whose region list holds the infinite region,
    /// a void region (`SetIsVoid(TRUE)`); editing disabled, tolerance
    /// [`ZONE_TOL_3D`].
    ///
    /// # Errors
    ///
    /// None in practice (the region arena is empty).
    pub fn new_with_infinite_region() -> Result<Self> {
        let mut b = Self::default();
        // Create infinite region and put into brep's region list
        let r = b.regions.insert(Region {
            in_brep: true,
            shells: Vec::new(),
            is_void: 1,
        })?;
        *b.infinite_region = Some(r);
        // PreInsert: the infinite region heads the region list
        *b.region_list_head = Some(r);
        Ok(b)
    }

    /// `m_pInfiniteRegion` (`GetInfiniteRegion`).
    #[must_use]
    pub const fn infinite_region(&self) -> Option<RegionId> {
        *self.infinite_region.inner()
    }

    /// Friend write of the B-rep's infinite-region identity. Like other record
    /// writes, this permits references to records added later.
    pub fn set_infinite_region_record(&mut self, region: Option<RegionId>) {
        *self.infinite_region = region;
    }

    /// How this B-rep names its topology as the owner of geometry ([`NamingScheme`]).
    #[must_use]
    pub const fn naming(&self) -> NamingScheme {
        *self.naming.inner()
    }

    /// Records how this B-rep names its topology as the owner of geometry: set where a
    /// B-rep is built or its geometry owners are relabelled.
    pub fn set_naming(&mut self, naming: NamingScheme) {
        *self.naming = naming;
    }

    /// Relabels geometry owned by this B-rep's own topology records under
    /// [`NamingScheme::Arena`] ([`brep_cache::arena_identity`]), preserving shared or
    /// unowned geometry and syncing face surface tolerances. An edge use's own UV trim
    /// curve takes the edge use's notification identity, the arena scheme's name for an
    /// edge use (`edgeuse::p1::owner_ref`, `check_brep`).
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling face, edge or edge use id (none in
    /// practice).
    pub fn use_arena_naming(&mut self) -> Result<()> {
        let edges: Vec<EdgeId> = self.edges.ids().collect();
        for edge in edges {
            let entity = EntityRef::Edge(edge);
            let arena = brep_cache::arena_identity(brep_cache::CacheObject::Edge(edge));
            let notify = loopuse::notify_ref(entity);
            let proven = self.geometry_owner_key(entity);
            let rebound = self.edge_mut(edge)?.curve.as_mut().is_some_and(|curve| {
                let matched = curve.owner().is_some_and(|o| {
                    o == arena
                        || (o.key, o.type_code) == (notify.key, notify.type_code)
                        || Some(o) == proven
                });
                if matched {
                    curve.set_owner(Some(arena), None);
                }
                matched
            });
            if rebound {
                self.set_geometry_owner_key(entity, Some(arena));
            }
        }
        let uses: Vec<EdgeuseId> = self.edgeuses.ids().collect();
        for eu in uses {
            let entity = EntityRef::Edgeuse(eu);
            let notify = loopuse::notify_ref(entity);
            let proven = self.geometry_owner_key(entity);
            let rebound = self
                .edgeuse_mut(eu)?
                .uv_trim_curve
                .as_mut()
                .is_some_and(|curve| {
                    let matched = curve
                        .owner()
                        .is_some_and(|o| o == notify || Some(o) == proven);
                    if matched {
                        curve.set_owner(Some(notify), None);
                    }
                    matched
                });
            if rebound {
                self.set_geometry_owner_key(entity, Some(notify));
            }
        }
        let faces: Vec<FaceId> = self.faces.ids().collect();
        for face in faces {
            let entity = EntityRef::Face(face);
            let arena = brep_cache::arena_identity(brep_cache::CacheObject::Face(face));
            let notify = loopuse::notify_ref(entity);
            let proven = self.geometry_owner_key(entity);
            let rebound = self
                .face_mut(face)?
                .surface
                .as_mut()
                .is_some_and(|surface| {
                    let matched = surface
                        .owner()
                        .is_some_and(|o| o == arena || o == notify || Some(o) == proven);
                    if matched {
                        surface.set_owner(Some(arena));
                    }
                    matched
                });
            if rebound {
                self.set_geometry_owner_key(entity, Some(arena));
                self.sync_face_surface_tolerance(face)?;
            }
        }
        *self.naming = NamingScheme::Arena;
        Ok(())
    }

    /// The identity `entity` owns geometry under (upstream: the entity itself,
    /// `pGeom->GetOwner() == this`): under [`NamingScheme::Caller`] the key recorded
    /// for it where it was built or its geometry bound, else, and under every other
    /// scheme, the scheme's own identity (the notification identity under
    /// [`NamingScheme::Notify`], otherwise the arena identity of an edge, face or
    /// vertex and the notification identity of any other entity). Geometry binders name new
    /// geometry by it and [`check_brep`](crate::topology::brep::validation::check_brep)
    /// checks owners against it, so the two always agree (upstream's identity exists
    /// from the moment the entity does).
    ///
    /// It is a geometry-owner identity, unique only as a whole
    /// [`ObjectRef`](crate::geom::object::ObjectRef) (type code and key): outside
    /// [`NamingScheme::Notify`] a face, an edge and a vertex of one index share their key.
    /// Never use it as an attribute or notification key (a `key_of` or `source_key`),
    /// whose stores key by the key alone; use [`loopuse::notify_ref`].
    #[must_use]
    pub fn owner_identity(&self, entity: EntityRef) -> crate::geom::object::ObjectRef {
        owner_identity_of(*self.naming, self.geometry_owner_key(entity), entity)
    }

    /// Producer-supplied owner identity recorded when geometry was bound to `entity`.
    #[must_use]
    pub fn geometry_owner_key(&self, entity: EntityRef) -> Option<crate::geom::object::ObjectRef> {
        self.geometry_owner_keys.get(&entity).copied()
    }

    /// All producer-supplied geometry owner identities recorded on this B-rep.
    #[must_use]
    pub const fn geometry_owner_keys(
        &self,
    ) -> &std::collections::BTreeMap<EntityRef, crate::geom::object::ObjectRef> {
        self.geometry_owner_keys.inner()
    }

    /// Updates or clears the producer-supplied geometry owner identity of `entity`.
    pub fn set_geometry_owner_key(
        &mut self,
        entity: EntityRef,
        owner: Option<crate::geom::object::ObjectRef>,
    ) {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.geometry_owner_keys.is_none() {
                log.geometry_owner_keys = Some(self.geometry_owner_keys.clone());
            }
        }
        match owner {
            Some(owner) => {
                self.geometry_owner_keys.insert(entity, owner);
            }
            None => {
                self.geometry_owner_keys.remove(&entity);
            }
        }
    }

    /// `m_bEditingEnabled`.
    #[must_use]
    pub const fn editing_enabled(&self) -> bool {
        *self.editing_enabled.inner()
    }

    /// Sets `m_bEditingEnabled`.
    pub fn set_editing_enabled(&mut self, enabled: bool) {
        *self.editing_enabled = enabled;
    }

    /// Whether the owner of face `f`'s surface is temporarily cleared (see
    /// [`Brep::begin_surface_owner_cleared`]): upstream's `GetFace()` of that surface
    /// is then `NULL`.
    #[must_use]
    pub fn is_surface_owner_cleared(&self, f: FaceId) -> bool {
        self.surface_owner_cleared.contains(&f)
    }

    /// Records that the owner of face `f`'s surface is temporarily cleared (the start
    /// of an `SmTemporaryChangeValue<SmObject*>(pSurface->m_pOwner, NULL)` scope);
    /// [`Brep::end_surface_owner_cleared`] ends it.
    pub fn begin_surface_owner_cleared(&mut self, f: FaceId) {
        self.surface_owner_cleared.push(f);
        // the surface object (and its copies) learns it too
        if let Some(s) = self.faces.get(f).and_then(|face| face.surface.as_ref()) {
            s.begin_owner_cleared(f);
        }
    }

    /// A private copy of this B-rep that stands for the B-rep itself (a query's scratch
    /// copy where upstream works on the B-rep): its face surfaces share the cache slots
    /// of this B-rep's ([`Surface::share_cache_slot_of`]), so that the surface caches the
    /// query makes or reuses on the copy are the B-rep's surfaces' own, as upstream's
    /// are. They also keep their owners (and the face tolerance cached on them), so
    /// that `GetFace()` of the copy's surfaces finds the face as upstream's in-place
    /// queries do (`SmTol::GetZoneTol3d(pSurface)` reads the face tolerance); the geometry's
    /// copy constructor would start every surface without cache or owner.
    #[must_use]
    pub fn clone_sharing_surface_caches(&self) -> Self {
        let mut copy = self.copy(true);
        for (id, face) in self.faces.iter() {
            if let (Some(original), Ok(face_copy)) = (face.surface.as_ref(), copy.face_mut(id)) {
                if let Some(surface) = face_copy.surface.as_mut() {
                    Self::stand_surface_for(surface, original);
                }
            }
        }
        copy
    }

    /// Makes `copy`, a copy ([`Clone`]) of the face surface `original`, stand for it as the
    /// face surfaces of [`Brep::clone_sharing_surface_caches`] do: it shares `original`'s
    /// cache slot and keeps its owner. What a query makes on the copy from `&self` (a NURB
    /// a cone makes on first use) stays on the copy.
    pub(crate) fn stand_surface_for(copy: &mut Surface, original: &Surface) {
        copy.share_cache_slot_of(original);
        face::p2::RescueSurfaceOwner::new(original).restore(copy);
    }

    /// A private copy of this B-rep that stands for the B-rep itself where upstream
    /// queries the B-rep in place (a `const` query that still makes missing UV trim
    /// curves on it): its edge curves, face surfaces and UV trim curves are exact copies
    /// that keep their owners (and the surfaces share their cache slots), so the copy's
    /// geometry still names its own edges and faces (the geometry's copy constructor
    /// resets every owner, and a B-rep cache made from such a copy holds no curve or
    /// surface).
    ///
    /// The face surfaces' definitions are dropped, as an evaluation copy
    /// ([`Surface::clone_for_evaluation`]) has none; a copy an operation builds geometry
    /// from asks for [`Brep::clone_standing_for_self_keeping_definitions`] instead.
    ///
    /// # Errors
    ///
    /// Those of the geometry copies (a geometry nesting deeper than
    /// `MAX_GEOMETRY_NESTING`).
    pub fn clone_standing_for_self(&self) -> Result<Self> {
        self.standing_copy(false)
    }

    /// [`Brep::clone_standing_for_self`] with every face surface's definition kept
    /// ([`Surface::procedural_blend`]): a working copy an operation offsets or shells, so that
    /// a round is offset by its definition, the round of the moved radius on the offset
    /// supports, not by its net, and the result keeps the definition.
    ///
    /// (not upstream: a round of an exact class keeps its definition beside its net, #2485,
    /// which an evaluation copy drops; upstream's copy keeps the round's class.)
    ///
    /// # Errors
    ///
    /// Those of the geometry copies (a geometry nesting deeper than
    /// `MAX_GEOMETRY_NESTING`).
    pub fn clone_standing_for_self_keeping_definitions(&self) -> Result<Self> {
        self.standing_copy(true)
    }

    /// [`Brep::clone_standing_for_self`], keeping the face surfaces' definitions when
    /// `keep_definitions` says so.
    fn standing_copy(&self, keep_definitions: bool) -> Result<Self> {
        let mut copy = self.copy(false);
        for (id, edge) in self.edges.iter() {
            if let Some(curve) = edge.curve.as_ref() {
                copy.edge_mut(id)?.curve = Some(curve.clone_for_evaluation()?);
            }
        }
        for (id, face) in self.faces.iter() {
            if let Some(surface) = face.surface.as_ref() {
                let made = if keep_definitions {
                    surface.clone_for_evaluation_keeping_definition()?
                } else {
                    surface.clone_for_evaluation()?
                };
                copy.face_mut(id)?.surface = Some(made);
            }
        }
        for (id, edgeuse) in self.edgeuses.iter() {
            if let Some(curve) = edgeuse.uv_trim_curve.as_ref() {
                copy.edgeuse_mut(id)?.uv_trim_curve = Some(curve.clone_for_evaluation()?);
            }
        }
        Ok(copy)
    }

    /// A [`Brep::clone_standing_for_self`] to be edited as a trial of an operation on this
    /// B-rep (not upstream): the same ids and geometry owners, but each face surface's
    /// top-level cache slot is its own ([`Surface::detach_for_edit`]), holding a copy of
    /// what this B-rep's holds ([`Surface::copy_cache_slot_of`]: its trimmed surface
    /// cache, copied when the trial or this B-rep first uses the face's slot,
    /// [`Surface::defer_cache_copy_of`]), so that the trial starts from this B-rep's cache state and
    /// no cache built on the edited copy reaches this B-rep's face surfaces. Nested
    /// surfaces (an offset's or a STEP surface's base) and the surfaces of edge curves
    /// still share their slots.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::clone_standing_for_self`] and of the cache copies (a trimmed
    /// surface cache in use).
    pub fn clone_for_trial(&self) -> Result<Self> {
        self.trial_copy(false)
    }

    /// [`Brep::clone_for_trial`] with every face surface's definition kept, as
    /// [`Brep::clone_standing_for_self_keeping_definitions`] keeps it: a copy a query that
    /// edits its B-reps runs on in place of this B-rep, so that it reads the same faces this
    /// B-rep has, a round by its definition.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::clone_for_trial`].
    pub fn clone_for_trial_keeping_definitions(&self) -> Result<Self> {
        self.trial_copy(true)
    }

    /// [`Brep::clone_for_trial`], keeping the face surfaces' definitions when
    /// `keep_definitions` says so.
    fn trial_copy(&self, keep_definitions: bool) -> Result<Self> {
        let mut copy = self.standing_copy(keep_definitions)?;
        let ids: Vec<FaceId> = copy.faces.ids().collect();
        for &id in &ids {
            if let Some(surface) = copy.face_mut(id)?.surface.as_mut() {
                surface.detach_for_edit();
            }
        }
        for id in ids {
            if let (Some(surface), Some(original)) = (
                copy.face(id)?.surface.as_ref(),
                self.face(id)?.surface.as_ref(),
            ) {
                surface.defer_cache_copy_of(original)?;
            }
        }
        Ok(copy)
    }

    /// This B-rep as it is now, to put back with [`Brep::restore`] if an operation on it
    /// is refused (not upstream: an operation's rollback). Put back, the B-rep is the
    /// value it was, field for field:
    /// - its topology, in the same arenas and lists, ids and order;
    /// - its tolerance, editing and size state, deleted surfaces;
    /// - its naming ([`Brep::naming`]), its key ([`Brep::key`]), its locked bounding box,
    ///   the owner keys recorded when its geometry was bound;
    /// - every attribute in its store, whatever its behaviour (temporary ones too), with
    ///   the same handles and lists, so the provenance an application keeps there;
    /// - its notification serial and progress tag, and the notification identity of each
    ///   top-level curve and surface (a face's surface, an edge's curve, an edge use's UV
    ///   trim curve, a deleted surface): the snapshot holds them for the B-rep while it is
    ///   not live, and is only ever put back in its place or dropped. A nested curve's or surface's identity (an offset
    ///   surface's base, notified by `swap_uv_with_notifications`) is not kept: put back,
    ///   it is issued a fresh key at its next notification;
    /// - its geometry exactly (the curves' and surfaces' kinds, owners, the face
    ///   tolerances cached on them, exact rounds and made NURBs).
    ///
    /// Only caches start again: the surfaces' cache slots are empty, a cache an operation
    /// builds on the edited faces not being the snapshot's.
    ///
    /// The snapshot shares no arena with this B-rep, so the operation that follows edits
    /// this B-rep's own objects exactly as it would without it. (Sharing the edge arenas
    /// copy-on-write, as [`Brep::clone_sharing_surface_caches`] does, would make the
    /// operation's first edge edit copy them for this B-rep with the copy constructor,
    /// which resets every curve's owner: a result the check then fails with Test #61,
    /// Bad Edge, `ValidateGeometry`.)
    ///
    /// # Errors
    ///
    /// `Unsupported` while a face's surface owner is cleared (inside a running
    /// `CreateUVTrimCurves`, a state no snapshot puts back); those of the geometry copies
    /// (geometry nested deeper than `MAX_GEOMETRY_NESTING`). Nothing is changed.
    pub fn snapshot(&self) -> Result<Snapshot> {
        if !self.surface_owner_cleared.is_empty() {
            return Err(SolidError::Unsupported {
                operation: "topology::Brep::snapshot",
                reason: "a snapshot of a B-rep whose surface owner is cleared",
            });
        }
        // copy(false) already clones the arenas and their nested geometry. Validate
        // every root before that first recursive copy, not only before replacing it
        // with its exact snapshot copy below.
        for (_, face) in self.faces.iter() {
            if let Some(surface) = face.surface.as_ref() {
                surface.check_evaluation_copy_depth(0)?;
            }
        }
        for (_, edge) in self.edges.iter() {
            if let Some(curve) = edge.curve.as_ref() {
                Surface::check_curve_evaluation_copy_depth(curve, 0)?;
            }
        }
        for (_, edgeuse) in self.edgeuses.iter() {
            if let Some(curve) = edgeuse.uv_trim_curve.as_ref() {
                Surface::check_curve_evaluation_copy_depth(curve, 0)?;
            }
        }
        for surface in self.deleted_surfaces.iter() {
            surface.check_evaluation_copy_depth(0)?;
        }
        let mut saved = self.copy(false);
        for (id, face) in self.faces.iter() {
            if let Some(surface) = face.surface.as_ref() {
                saved.face_mut(id)?.surface = Some(surface.snapshot_copy()?);
            }
        }
        for (id, edge) in self.edges.iter() {
            if let Some(curve) = edge.curve.as_ref() {
                saved.edge_mut(id)?.curve = Some(curve.snapshot_copy()?);
            }
        }
        for (id, edgeuse) in self.edgeuses.iter() {
            if let Some(curve) = edgeuse.uv_trim_curve.as_ref() {
                saved.edgeuse_mut(id)?.uv_trim_curve = Some(curve.snapshot_copy()?);
            }
        }
        *saved.deleted_surfaces = self
            .deleted_surfaces
            .iter()
            .map(Surface::snapshot_copy)
            .collect::<Result<_>>()?;
        *saved.notify_identity = self.notify_identity.duplicate_for_snapshot();
        *saved.progress_tag = self.progress_tag.duplicate_for_snapshot();
        Ok(Snapshot(saved))
    }

    /// Only for local tolerance and UV-trim edits and their checks. These can write
    /// existing face, edge, vertex, edge-use and vertex-use records through the mutable
    /// accessors. Edits that can create, delete or rewire topology use a full snapshot.
    pub(crate) fn with_heal_rollback(
        &mut self,
        edit: impl FnOnce(&mut Brep) -> Result<bool>,
    ) -> Result<bool> {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        if self.heal_undo.is_some() || !self.surface_owner_cleared.is_empty() {
            return Err(SolidError::Unsupported {
                operation: "topology::Brep::with_heal_rollback",
                reason:
                    "a local repair requires a body outside another repair or trim construction",
            });
        }
        *self.heal_undo = Some(Box::new(HealUndo::begin(self)));
        let result = catch_unwind(AssertUnwindSafe(|| edit(self)));
        let undo = self.heal_undo.take();
        if !matches!(result, Ok(Ok(true))) {
            if let Some(undo) = undo {
                undo.restore(self)?;
            }
        }
        match result {
            Ok(answer) => answer,
            Err(panic) => resume_unwind(panic),
        }
    }

    /// Runs a topology-preserving `edit` on this B-rep with a local per-record undo log instead
    /// of cloning the whole B-rep, keeping what it did only when `keep` says so of its result.
    ///
    /// Only for edits and cache-populating reads that mutate existing records without creating or
    /// deleting topology records. Falls back to [`Brep::with_rollback`] when another local
    /// rollback is already active or a face's surface owner is temporarily cleared. Inside
    /// another local rollback the enclosing undo log goes on through the fallback: it records
    /// this edit's first writes too, and the snapshot's restore keeps it ([`Brep::restore`]), so
    /// a refused enclosing edit is still put back whole.
    ///
    /// The stamps ([`Brep::write_stamps`]) of an edit put back are those it came in with, so a
    /// read that wrote only what it put back (a check's caches, trims and tolerances) leaves
    /// the B-rep as a read leaves it; a field the log does not keep, written by the edit, moves
    /// on. While the edit runs the fields count their writes on an origin of their own, so no
    /// reading taken then can equal one taken before or after it. A kept edit's fields move on
    /// by the writes it made.
    ///
    /// # Errors
    ///
    /// Those of `edit`, or of [`Brep::with_rollback`] when falling back.
    pub fn with_local_rollback<T>(
        &mut self,
        edit: impl FnOnce(&mut Brep) -> Result<T>,
        keep: impl FnOnce(&Result<T>) -> bool,
    ) -> Result<T> {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        if self.heal_undo.is_some() || !self.surface_owner_cleared.is_empty() {
            return self.with_rollback(edit, keep);
        }
        let entry = self.write_stamps();
        *self.heal_undo = Some(Box::new(HealUndo::begin(self)));
        let scratch = Origin::new();
        self.set_write_stamps(core::array::from_fn(|_| Stamp::first(&scratch)));
        let result = catch_unwind(AssertUnwindSafe(|| edit(self)));
        let undo = self.heal_undo.take();
        let during = self.write_stamps();
        let kept = matches!(&result, Ok(answer) if keep(answer));
        let mut puts_back = None;
        if !kept {
            if let Some(undo) = undo {
                puts_back = Some(undo.puts_back(self));
                let restored = undo.restore(self);
                if result.is_ok() {
                    restored?;
                } else if restored.is_err() {
                    puts_back = None;
                }
            }
        }
        self.settle_write_stamps(&entry, &scratch, &during, puts_back);
        match result {
            Ok(answer) => answer,
            Err(panic) => resume_unwind(panic),
        }
    }

    /// The stamps [`Brep::with_local_rollback`] leaves: field by field, the one it came in with
    /// (`entry`) where the edit wrote nothing to it (`during`, counted on `scratch`) or the undo
    /// log put it back (`puts_back`), else that one moved on by the edit's writes. Fields that
    /// no longer count on `scratch` (put in place by something else) keep what they have.
    fn settle_write_stamps(
        &mut self,
        entry: &WriteStamps,
        scratch: &Origin,
        during: &WriteStamps,
        puts_back: Option<[bool; 34]>,
    ) {
        if during.0.iter().any(|s| s.origin() != scratch) {
            return;
        }
        let puts_back = puts_back.unwrap_or([false; 34]);
        let settled = core::array::from_fn(|i| match (entry.0.get(i), during.0.get(i)) {
            (Some(came), Some(now)) => {
                if puts_back.get(i).copied().unwrap_or(false) || now.writes() == 0 {
                    came.clone()
                } else {
                    came.after(now.writes())
                }
            }
            // every index is below 34: both arrays have one stamp per field
            _ => Stamp::first(scratch),
        });
        self.set_write_stamps(settled);
    }

    /// Puts back `saved`, a [`Brep::snapshot`] of the B-rep in this place taken earlier:
    /// the B-rep is again the value it was when `saved` was taken (not upstream: an
    /// operation's rollback). What the operation made in between is dropped.
    ///
    /// Inside a local rollback ([`Brep::with_local_rollback`]) its undo log stays: a snapshot
    /// holds none, and the log, which also recorded the writes since the snapshot, is what puts
    /// the B-rep back as it came into the local rollback when that refuses. Every field then
    /// counts one write more than before the restore, so the stamps go on from where they were.
    pub fn restore(&mut self, saved: Snapshot) {
        let undo = self.heal_undo.take();
        if undo.is_none() {
            *self = saved.0;
            return;
        }
        let before = self.write_stamps();
        *self = saved.0;
        *self.heal_undo = undo;
        let WriteStamps(stamps) = before;
        self.set_write_stamps(stamps.map(|s| s.after(1)));
    }

    /// Runs `edit` on this B-rep and keeps what it did only when `keep` says so of its
    /// result: otherwise, and when `edit` panics, the B-rep is put back exactly as it came
    /// in ([`Brep::snapshot`]: what is kept, and that only caches start again), and the
    /// panic then goes on (not upstream: an operation's rollback). The snapshot is taken
    /// and put back in this one place, so no other B-rep can receive its identities.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], before `edit` runs and with nothing changed; `edit`'s.
    pub fn with_rollback<T>(
        &mut self,
        edit: impl FnOnce(&mut Brep) -> Result<T>,
        keep: impl FnOnce(&Result<T>) -> bool,
    ) -> Result<T> {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        let saved = self.snapshot()?;
        match catch_unwind(AssertUnwindSafe(|| edit(&mut *self))) {
            Ok(r) => {
                if !keep(&r) {
                    self.restore(saved);
                }
                r
            }
            Err(p) => {
                self.restore(saved);
                resume_unwind(p)
            }
        }
    }

    /// [`Brep::with_rollback`] for a query whose only writes are its lazy edits (UV trim
    /// curves, gap caches, an edge tolerance raised by a classification, the trimmed cache's
    /// tolerance growth), copy on write (not upstream): `edit` reads the B-rep through
    /// [`BrepEdit`], whose only mutable access, [`BrepEdit::edit`], takes the snapshot the
    /// first time it is called, before anything is written. A refused or panicking `edit` puts
    /// back that snapshot, so the B-rep is again exactly the one that came in, as
    /// [`Brep::with_rollback`] leaves it; one that wrote nothing has nothing to put back and
    /// took no snapshot.
    ///
    /// # Errors
    ///
    /// `edit`'s, among them those of [`Brep::snapshot`] at its first write, with nothing
    /// changed.
    pub fn with_rollback_on_write<T>(
        &mut self,
        edit: impl FnOnce(BrepEdit<'_>) -> Result<T>,
        keep: impl FnOnce(&Result<T>) -> bool,
    ) -> Result<T> {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        let mut saved = None;
        let run = catch_unwind(AssertUnwindSafe(|| {
            edit(BrepEdit {
                brep: &mut *self,
                saved: Some(&mut saved),
            })
        }));
        match run {
            Ok(r) => {
                if !keep(&r) {
                    if let Some(saved) = saved {
                        self.restore(saved);
                    }
                }
                r
            }
            Err(p) => {
                if let Some(saved) = saved {
                    self.restore(saved);
                }
                resume_unwind(p)
            }
        }
    }

    /// [`Brep::with_rollback`] that leaves the B-rep itself untouched until `keep` takes
    /// the result: `edit` runs on its exact copy ([`Brep::snapshot`], the surfaces' caches
    /// starting empty), and a refused or panicking edit puts back the B-rep that came in,
    /// with the caches it had (none built by `edit`). A kept edit leaves the copy, its
    /// caches built by `edit` alone. Not upstream: an operation that queries the B-rep
    /// before it edits it (and so builds caches on it, which later readers observe through
    /// the cache slots) leaves nothing of itself on a refusal.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], before `edit` runs and with nothing changed; `edit`'s.
    pub fn with_rollback_untouched<T>(
        &mut self,
        edit: impl FnOnce(&mut Brep) -> Result<T>,
        keep: impl FnOnce(&Result<T>) -> bool,
    ) -> Result<T> {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        if self.heal_undo.is_some() {
            // inside a local rollback the edit is made in place, where its undo log sees it: a
            // copy kept in the B-rep's place would leave the log behind with the B-rep set aside
            return self.with_rollback(edit, keep);
        }
        let mut saved = self.snapshot()?;
        // the copy is edited; the B-rep itself is kept aside as it came in
        std::mem::swap(self, &mut saved.0);
        match catch_unwind(AssertUnwindSafe(|| edit(&mut *self))) {
            Ok(r) => {
                if !keep(&r) {
                    self.restore(saved);
                }
                r
            }
            Err(p) => {
                self.restore(saved);
                resume_unwind(p)
            }
        }
    }

    /// Ends the innermost [`Brep::begin_surface_owner_cleared`] scope of face `f`.
    pub fn end_surface_owner_cleared(&mut self, f: FaceId) {
        if let Some(i) = self.surface_owner_cleared.iter().rposition(|&g| g == f) {
            self.surface_owner_cleared.remove(i);
        }
        if let Some(s) = self.faces.get(f).and_then(|face| face.surface.as_ref()) {
            s.end_owner_cleared(f);
        }
    }

    /// `m_pLockedBoundingBox` (unit `query.brep`): the locked bounding box, if any.
    #[must_use]
    pub const fn locked_bounding_box(&self) -> Option<Extent3d> {
        *self.locked_bounding_box.inner()
    }

    /// Sets (`Some`) or clears (`None`) `m_pLockedBoundingBox`; see
    /// [`crate::query::brep::lock_bounding_box`] and
    /// [`crate::query::brep::unlock_bounding_box`].
    pub fn set_locked_bounding_box(&mut self, bbox: Option<Extent3d>) {
        *self.locked_bounding_box = bbox;
    }

    /// All shells.
    #[must_use]
    pub fn shells(&self) -> &Arena<ShellId, Shell> {
        &self.shells
    }

    /// All faces.
    #[must_use]
    pub fn faces(&self) -> &Arena<FaceId, Face> {
        &self.faces
    }

    /// All loops.
    #[must_use]
    pub fn loops(&self) -> &Arena<LoopId, Loop> {
        &self.loops
    }

    /// All edges.
    #[must_use]
    pub fn edges(&self) -> &Arena<EdgeId, Edge> {
        &self.edges
    }

    /// All vertices.
    #[must_use]
    pub fn vertices(&self) -> &Arena<VertexId, Vertex> {
        &self.vertices
    }

    /// The shell `id`.
    pub fn shell(&self, id: ShellId) -> Result<&Shell> {
        self.shells
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::shell", id))
    }

    /// The face `id`.
    pub fn face(&self, id: FaceId) -> Result<&Face> {
        self.faces
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::face", id))
    }

    /// The loop `id`.
    pub fn loop_(&self, id: LoopId) -> Result<&Loop> {
        self.loops
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::loop_", id))
    }

    /// The edge `id`.
    pub fn edge(&self, id: EdgeId) -> Result<&Edge> {
        self.edges
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::edge", id))
    }

    /// The vertex `id`.
    pub fn vertex(&self, id: VertexId) -> Result<&Vertex> {
        self.vertices
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::vertex", id))
    }

    /// All regions.
    #[must_use]
    pub fn regions(&self) -> &Arena<RegionId, Region> {
        &self.regions
    }

    /// All face uses.
    #[must_use]
    pub fn faceuses(&self) -> &Arena<FaceuseId, Faceuse> {
        &self.faceuses
    }

    /// All loop uses.
    #[must_use]
    pub fn loopuses(&self) -> &Arena<LoopuseId, Loopuse> {
        &self.loopuses
    }

    /// All edge uses.
    #[must_use]
    pub fn edgeuses(&self) -> &Arena<EdgeuseId, Edgeuse> {
        &self.edgeuses
    }

    /// All vertex uses.
    #[must_use]
    pub fn vertexuses(&self) -> &Arena<VertexuseId, Vertexuse> {
        &self.vertexuses
    }

    /// The region `id`.
    pub fn region(&self, id: RegionId) -> Result<&Region> {
        self.regions
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::region", id))
    }

    /// The face use `id`.
    pub fn faceuse(&self, id: FaceuseId) -> Result<&Faceuse> {
        self.faceuses
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::faceuse", id))
    }

    /// The loop use `id`.
    pub fn loopuse(&self, id: LoopuseId) -> Result<&Loopuse> {
        self.loopuses
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::loopuse", id))
    }

    /// The edge use `id`.
    pub fn edgeuse(&self, id: EdgeuseId) -> Result<&Edgeuse> {
        self.edgeuses
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::edgeuse", id))
    }

    /// The vertex use `id`.
    pub fn vertexuse(&self, id: VertexuseId) -> Result<&Vertexuse> {
        self.vertexuses
            .get(id)
            .ok_or_else(|| not_found("topology::Brep::vertexuse", id))
    }

    /// Mutable access to the shell `id`.
    pub fn shell_mut(&mut self, id: ShellId) -> Result<&mut Shell> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.shells.entry(id) {
                let record = self
                    .shells
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::shell_mut", id))?;
                slot.insert(record.clone());
            }
        }
        self.shells
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::shell_mut", id))
    }

    /// Mutable access to the face `id`.
    pub fn face_mut(&mut self, id: FaceId) -> Result<&mut Face> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.faces.entry(id) {
                let record = self
                    .faces
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::face_mut", id))?;
                let surface = record
                    .surface
                    .as_ref()
                    .map(Surface::snapshot_copy)
                    .transpose()?;
                slot.insert(Face {
                    surface,
                    ..record.clone()
                });
            }
        }
        self.note_face_write(id);
        self.faces
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::face_mut", id))
    }

    /// Mutable access to the loop `id`.
    pub fn loop_mut(&mut self, id: LoopId) -> Result<&mut Loop> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.loops.entry(id) {
                let record = self
                    .loops
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::loop_mut", id))?;
                slot.insert(record.clone());
            }
        }
        self.loops
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::loop_mut", id))
    }

    /// Mutable access to the edge `id`.
    pub fn edge_mut(&mut self, id: EdgeId) -> Result<&mut Edge> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.edges.entry(id) {
                let record = self
                    .edges
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::edge_mut", id))?;
                let curve = record
                    .curve
                    .as_ref()
                    .map(Curve::snapshot_copy)
                    .transpose()?;
                slot.insert(Edge {
                    curve,
                    ..record.clone()
                });
            }
        }
        self.note_edge_write(id);
        self.edges
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::edge_mut", id))
    }

    /// Mutable access to the vertex `id`.
    pub fn vertex_mut(&mut self, id: VertexId) -> Result<&mut Vertex> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.vertices.entry(id) {
                let record = self
                    .vertices
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::vertex_mut", id))?;
                slot.insert(record.clone());
            }
        }
        self.vertices
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::vertex_mut", id))
    }

    /// Mutable access to the region `id`.
    pub fn region_mut(&mut self, id: RegionId) -> Result<&mut Region> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.regions.entry(id) {
                let record = self
                    .regions
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::region_mut", id))?;
                slot.insert(record.clone());
            }
        }
        self.regions
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::region_mut", id))
    }

    /// Mutable access to the face use `id`.
    pub fn faceuse_mut(&mut self, id: FaceuseId) -> Result<&mut Faceuse> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.faceuses.entry(id) {
                let record = self
                    .faceuses
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::faceuse_mut", id))?;
                slot.insert(record.clone());
            }
        }
        self.faceuses
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::faceuse_mut", id))
    }

    /// Mutable access to the loop use `id`.
    pub fn loopuse_mut(&mut self, id: LoopuseId) -> Result<&mut Loopuse> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.loopuses.entry(id) {
                let record = self
                    .loopuses
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::loopuse_mut", id))?;
                slot.insert(*record);
            }
        }
        self.loopuses
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::loopuse_mut", id))
    }

    /// Mutable access to the edge use `id`.
    pub fn edgeuse_mut(&mut self, id: EdgeuseId) -> Result<&mut Edgeuse> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.edgeuses.entry(id) {
                let record = self
                    .edgeuses
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::edgeuse_mut", id))?;
                let uv_trim_curve = record
                    .uv_trim_curve
                    .as_ref()
                    .map(Curve::snapshot_copy)
                    .transpose()?;
                slot.insert(Edgeuse {
                    uv_trim_curve,
                    ..record.clone()
                });
            }
        }
        self.note_edgeuse_write(id);
        self.edgeuses
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::edgeuse_mut", id))
    }

    /// Mutable access to the vertex use `id`.
    pub fn vertexuse_mut(&mut self, id: VertexuseId) -> Result<&mut Vertexuse> {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if let Entry::Vacant(slot) = log.vertexuses.entry(id) {
                let record = self
                    .vertexuses
                    .get(id)
                    .ok_or_else(|| not_found("topology::Brep::vertexuse_mut", id))?;
                slot.insert(*record);
            }
        }
        self.vertexuses
            .get_mut(id)
            .ok_or_else(|| not_found("topology::Brep::vertexuse_mut", id))
    }

    /// `m_bValidateOnly`: while set, tolerances must not change.
    #[must_use]
    pub const fn validate_only(&self) -> bool {
        *self.validate_only.inner()
    }

    /// Sets `m_bValidateOnly`.
    pub fn set_validate_only(&mut self, validate_only: bool) {
        *self.validate_only = validate_only;
    }

    /// `SmBrep::GetTolerance` (`SM_USE_OLDTOL`, CO-PORTED by `topology.edgeuse_p2`):
    /// `m_sThisZoneTol3d`, [`ZONE_TOL_3D`] for a new B-rep (`SmTol::GetZoneTol3d` of
    /// the default context, as `SmBrep()`).
    #[must_use]
    pub const fn tolerance(&self) -> f64 {
        *self.tolerance.inner()
    }

    /// Sets `m_sThisZoneTol3d` (the raw member write; `SmBrep::SetTolerance`, which
    /// also updates the entities, is unit `topology.brep_*`).
    pub fn set_tolerance(&mut self, tolerance: f64) {
        *self.tolerance = tolerance;
    }

    /// (not upstream) The identity of this B-rep value: the same for as long as it lives,
    /// whatever is written to it, and no other live value's ([`stamped`]). A copy, or another
    /// B-rep put in its place, is another value.
    pub(crate) fn value_identity(&self) -> Origin {
        self.key.origin().clone()
    }

    /// The identity the B-rep is attributed and notified under (an `SmBrep*`).
    #[must_use]
    pub const fn key(&self) -> ObjectKey {
        *self.key.inner()
    }

    /// Sets the identity the B-rep is attributed and notified under.
    pub fn set_key(&mut self, key: ObjectKey) {
        *self.key = key;
    }

    /// Whether `e` names a live topology object of this B-rep that can carry
    /// attributes (every kind but the B-rep itself).
    #[must_use]
    pub fn is_live_entity(&self, e: EntityRef) -> bool {
        match e {
            EntityRef::Brep(_) => false,
            EntityRef::Shell(x) => self.shells.get(x).is_some(),
            EntityRef::Face(x) => self.faces.get(x).is_some(),
            EntityRef::Loop(x) => self.loops.get(x).is_some(),
            EntityRef::Edge(x) => self.edges.get(x).is_some(),
            EntityRef::Vertex(x) => self.vertices.get(x).is_some(),
            EntityRef::Region(x) => self.regions.get(x).is_some(),
            EntityRef::Faceuse(x) => self.faceuses.get(x).is_some(),
            EntityRef::Loopuse(x) => self.loopuses.get(x).is_some(),
            EntityRef::Edgeuse(x) => self.edgeuses.get(x).is_some(),
            EntityRef::Vertexuse(x) => self.vertexuses.get(x).is_some(),
        }
    }

    /// The faces, edges and vertices on the B-rep's lists (an edit can unlink one and
    /// leave its record in the arena: upstream's `delete` of it), for
    /// [`Brep::still_has`].
    pub(crate) fn listed_entities(&self) -> std::collections::BTreeSet<EntityRef> {
        self.face_list()
            .iter()
            .map(|&f| EntityRef::Face(f))
            .chain(self.edge_list().iter().map(|&e| EntityRef::Edge(e)))
            .chain(self.vertex_list().iter().map(|&v| EntityRef::Vertex(v)))
            .collect()
    }

    /// Whether `e` is an object the B-rep still has, as an operation that renamed its
    /// objects hands their attributes back ([`Brep::is_live_entity`], and for a face,
    /// edge or vertex on its list, `listed` from [`Brep::listed_entities`]): an object
    /// upstream deleted has cleared its attributes.
    pub(crate) fn still_has(
        &self,
        listed: &std::collections::BTreeSet<EntityRef>,
        e: EntityRef,
    ) -> bool {
        self.is_live_entity(e)
            && match e {
                EntityRef::Face(_) | EntityRef::Edge(_) | EntityRef::Vertex(_) => {
                    listed.contains(&e)
                }
                _ => true,
            }
    }

    fn attributed_key(&self, e: EntityRef, operation: &'static str) -> Result<ObjectKey> {
        if self.is_live_entity(e) {
            Ok(loopuse::notify_ref(e).key)
        } else {
            Err(SolidError::NotFound {
                operation,
                entity: e,
            })
        }
    }

    /// `SmAObject::AddAttribute(new attribute)`: gives `e` a new attribute and returns
    /// its handle. As upstream, a second attribute with the same id is added too
    /// ([`Brep::find_attribute`] finds the first). Operations carry it to the objects
    /// they make from `e` as its [`Behavior`](crate::geom::attribute::Behavior) says
    /// (SMLib's default handlers: split, copy and merge pass it on to an object that
    /// has no attribute of that id; temporary attributes are not passed on).
    /// Application attribute ids should be above 10000, as upstream asks.
    ///
    /// # Errors
    /// [`SolidError::NotFound`] when `e` is not a live object of this B-rep (or is the
    /// B-rep itself).
    pub fn add_attribute(&mut self, e: EntityRef, attribute: Attribute) -> Result<AttributeHandle> {
        let key = self.attributed_key(e, "topology::Brep::add_attribute")?;
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        let h = self.attributes.insert(attribute)?;
        self.attributes.add_attribute(key, h)?;
        Ok(h)
    }

    /// `SmAObject::AddAttribute(existing attribute)`: puts an attribute this B-rep
    /// already holds on `e` as well (a reference attribute shared by several objects).
    /// Adding the attribute `e` already finds first under its id does nothing.
    ///
    /// # Errors
    /// [`SolidError::NotFound`] for a dead entity; [`SolidError::InvalidInput`] for a
    /// handle that is not live in this B-rep.
    pub fn attach_attribute(&mut self, e: EntityRef, h: AttributeHandle) -> Result<()> {
        let key = self.attributed_key(e, "topology::Brep::attach_attribute")?;
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        self.attributes.add_attribute(key, h)
    }

    /// `SmAObject::FindAttribute(lAttributeID)`: the first attribute of `e` with that
    /// id (`None` for a dead entity).
    #[must_use]
    pub fn find_attribute(&self, e: EntityRef, attribute_id: u64) -> Option<&Attribute> {
        let key = self
            .attributed_key(e, "topology::Brep::find_attribute")
            .ok()?;
        self.attributes
            .find_attribute(key, attribute_id)
            .and_then(|h| self.attributes.get(h))
    }

    /// `SmAObject::GetAttributes`: every attribute of `e` with its handle, in the order
    /// they were added (empty for a dead entity).
    #[must_use]
    pub fn entity_attributes(&self, e: EntityRef) -> Vec<(AttributeHandle, &Attribute)> {
        let Ok(key) = self.attributed_key(e, "topology::Brep::entity_attributes") else {
            return Vec::new();
        };
        self.attributes
            .attributes(key)
            .into_iter()
            .filter_map(|h| self.attributes.get(h).map(|a| (h, a)))
            .collect()
    }

    /// `SmAObject::RemoveAttribute(pAttribute)`: takes the attribute off `e`; it is
    /// deleted when that was its last user, unless it is standalone. Returns whether it
    /// was deleted (an attribute `e` does not carry is left alone).
    ///
    /// # Errors
    /// [`SolidError::NotFound`] for a dead entity.
    pub fn remove_attribute(&mut self, e: EntityRef, h: AttributeHandle) -> Result<bool> {
        let key = self.attributed_key(e, "topology::Brep::remove_attribute")?;
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        self.attributes.remove_attribute(key, h, false)
    }

    /// `SmAObject::ClearAttributes`: takes every attribute off `e`, deleting each
    /// dependent one it was the last user of.
    ///
    /// # Errors
    /// [`SolidError::NotFound`] for a dead entity.
    pub fn clear_attributes(&mut self, e: EntityRef) -> Result<()> {
        let key = self.attributed_key(e, "topology::Brep::clear_attributes")?;
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        self.attributes.clear_attributes(key)
    }

    /// The attribute `h` of this B-rep, if live (also a standalone attribute that no
    /// object carries any more).
    #[must_use]
    pub fn attribute(&self, h: AttributeHandle) -> Option<&Attribute> {
        self.attributes.get(h)
    }

    /// Every live entity carrying at least one attribute, in identity order.
    #[must_use]
    pub fn attributed_entities(&self) -> Vec<EntityRef> {
        self.attributes
            .attributed_objects()
            .into_iter()
            .filter_map(loopuse::entity_of_notify_key)
            .filter(|&e| self.is_live_entity(e))
            .collect()
    }

    /// The B-rep's attribute store, read-only (keyed by each entity's B-rep-local
    /// notification identity).
    #[must_use]
    pub fn attribute_store(&self) -> &AttributeStore {
        &self.attributes
    }

    /// Takes the attribute store out, leaving an empty one (for an operation that
    /// renames the objects while it runs).
    pub fn take_attributes(&mut self) -> AttributeStore {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        core::mem::take(&mut self.attributes)
    }

    /// (not upstream) The tolerances the read's kept-trim cover raised
    /// ([`TrimCoverRaises`]); empty for a B-rep no read covered.
    pub fn trim_cover_raises(&self) -> &TrimCoverRaises {
        &self.trim_cover_raises
    }

    /// Sets [`Brep::trim_cover_raises`], retaining only entries for entities currently live
    /// in this B-rep.
    pub fn set_trim_cover_raises(&mut self, mut raises: TrimCoverRaises) {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.trim_cover_raises.is_none() {
                log.trim_cover_raises = Some(self.trim_cover_raises.clone());
            }
        }
        raises.edges.retain(|&e, _| self.edges.get(e).is_some());
        raises
            .vertices
            .retain(|&v, _| self.vertices.get(v).is_some());
        *self.trim_cover_raises = raises;
    }

    /// Replaces the attribute store (keyed by [`loopuse::notify_ref`]).
    pub fn set_attributes(&mut self, attributes: AttributeStore) {
        if let Some(log) = self.heal_undo.as_deref_mut() {
            if log.attributes.is_none() {
                log.attributes = Some(self.attributes.clone());
            }
        }
        *self.attributes = attributes;
    }

    /// The serial a context issued this B-rep for its notifications, once one has
    /// (the kernel issues it; there is no setter).
    #[must_use]
    pub fn notify_serial(&self) -> Option<u64> {
        self.notify_identity.value()
    }

    /// The slot of the B-rep's notification serial, for the context that issues it.
    pub fn notify_identity_slot(&mut self) -> &mut IdentitySlot {
        &mut self.notify_identity
    }

    /// The slot of the B-rep's notification serial, read-only.
    pub const fn notify_identity(&self) -> &IdentitySlot {
        self.notify_identity.inner()
    }

    /// The tag naming this B-rep value for the notify records' seeding progress.
    pub(crate) fn progress_tag(&mut self) -> Arc<()> {
        self.progress_tag.get()
    }

    /// The tag naming this B-rep value for its removal log ([`topology::RemovalLog`]).
    pub(crate) fn removal_tag(&mut self) -> Arc<()> {
        self.removals.tag()
    }

    /// The objects removed from this B-rep value so far, in removal order.
    pub(crate) fn removed_entities(&self) -> &[EntityRef] {
        self.removals.removed()
    }

    /// Starts logging the edges, edge uses and faces written from now on, for an edit that
    /// has just left no geometry of this value owned under its identities of serial
    /// `serial` (`topology::brep::p3::kernel_named_edit`).
    pub(crate) fn mark_geometry_writes(&mut self, serial: u64) {
        let writes = GeometryWrites {
            serial,
            edges: WriteLog::new(self.edges.stamp()),
            edgeuses: WriteLog::new(self.edgeuses.stamp()),
            faces: WriteLog::new(self.faces.stamp()),
        };
        *self.geometry_writes = GeometryWriteLog(Some(Box::new(writes)));
    }

    /// The edges, edge uses and faces written since [`Brep::mark_geometry_writes`] for
    /// `serial`, or `None`: no such mark on this value, or a write the log did not see
    /// (the arenas' stamps moved by more than the writes it noted).
    pub(crate) fn geometry_written(&self, serial: u64) -> Option<GeometryWritten> {
        let log = self
            .geometry_writes
            .0
            .as_ref()
            .filter(|w| w.serial == serial)?;
        Some(GeometryWritten {
            edges: log.edges.written(&self.edges.stamp())?,
            edgeuses: log.edgeuses.written(&self.edgeuses.stamp())?,
            faces: log.faces.written(&self.faces.stamp())?,
        })
    }

    /// Logs one mutable access of the edge arena, which reaches edge `id` at most.
    fn note_edge_write(&mut self, id: EdgeId) {
        let slots = self.edges.slot_count();
        if let Some(log) = self.geometry_writes.0.as_mut() {
            log.edges.note(id, slots);
        }
    }

    /// Logs one mutable access of the edge use arena, which reaches edge use `id` at most.
    fn note_edgeuse_write(&mut self, id: EdgeuseId) {
        let slots = self.edgeuses.slot_count();
        if let Some(log) = self.geometry_writes.0.as_mut() {
            log.edgeuses.note(id, slots);
        }
    }

    /// Logs one mutable access of the face arena, which reaches face `id` at most.
    fn note_face_write(&mut self, id: FaceId) {
        let slots = self.faces.slot_count();
        if let Some(log) = self.geometry_writes.0.as_mut() {
            log.faces.note(id, slots);
        }
    }

    /// Appends a region record as is (no validation).
    pub fn add_region_record(&mut self, region: Region) -> Result<RegionId> {
        self.regions.insert(region)
    }

    /// Appends a shell record as is (no validation).
    pub fn add_shell_record(&mut self, shell: Shell) -> Result<ShellId> {
        self.shells.insert(shell)
    }

    /// Appends a face record as is (no validation; the shell's face list is not
    /// touched); the face joins the end of the B-rep's face list, and its surface
    /// records the face's tolerance ([`Brep::sync_face_surface_tolerance`]).
    pub fn add_face_record(&mut self, face: Face) -> Result<FaceId> {
        let id = self.faces.insert(face)?;
        self.note_face_write(id);
        self.face_list.push(id);
        self.sync_face_surface_tolerance(id)?;
        Ok(id)
    }

    /// Records the face's tolerance on its surface
    /// ([`Surface::set_owner_zone_tol_3d`](crate::surface::surface::Surface::set_owner_zone_tol_3d)),
    /// so the surface's `GetFace()->GetTolerance()` reads it: the B-rep invariant that a
    /// face record's surface carries that record's `tolerance`. A surface reaching no
    /// face records nothing. Called wherever a face's surface or tolerance changes.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling id.
    pub fn sync_face_surface_tolerance(&mut self, f: FaceId) -> Result<()> {
        let face = self.face_mut(f)?;
        let tol = face.tolerance;
        if let Some(surface) = face.surface.as_mut() {
            surface.set_owner_zone_tol_3d(Some(tol));
        }
        Ok(())
    }

    /// Appends a loop record as is (no validation; the face's loop list is not
    /// touched).
    pub fn add_loop_record(&mut self, loop_: Loop) -> Result<LoopId> {
        self.loops.insert(loop_)
    }

    /// Appends an edge record as is (no validation); the edge joins the end of the
    /// B-rep's edge list.
    pub fn add_edge_record(&mut self, edge: Edge) -> Result<EdgeId> {
        let id = self.edges.insert(edge)?;
        self.note_edge_write(id);
        self.edge_list.push(id);
        Ok(id)
    }

    /// Appends a vertex record as is; the vertex joins the end of the B-rep's vertex
    /// list.
    pub fn add_vertex_record(&mut self, vertex: Vertex) -> Result<VertexId> {
        let id = self.vertices.insert(vertex)?;
        self.vertex_list.push(id);
        Ok(id)
    }

    /// Allocates a vertex retained by another topology object, outside the B-rep's
    /// owning vertex list.
    pub fn add_unlinked_vertex_record(&mut self, vertex: Vertex) -> Result<VertexId> {
        self.vertices.insert(vertex)
    }

    /// Appends a face use record as is (no validation).
    pub fn add_faceuse_record(&mut self, faceuse: Faceuse) -> Result<FaceuseId> {
        self.faceuses.insert(faceuse)
    }

    /// Appends a loop use record as is (no validation).
    pub fn add_loopuse_record(&mut self, loopuse: Loopuse) -> Result<LoopuseId> {
        self.loopuses.insert(loopuse)
    }

    /// Appends an edge use record as is (no validation).
    pub fn add_edgeuse_record(&mut self, edgeuse: Edgeuse) -> Result<EdgeuseId> {
        let id = self.edgeuses.insert(edgeuse)?;
        self.note_edgeuse_write(id);
        Ok(id)
    }

    /// Appends a vertex use record as is (no validation).
    pub fn add_vertexuse_record(&mut self, vertexuse: Vertexuse) -> Result<VertexuseId> {
        self.vertexuses.insert(vertexuse)
    }

    /// Deletes a shell record (upstream `delete`; no unlinking: the caller has
    /// removed it from its lists first, as the friend code does upstream).
    pub fn remove_shell_record(&mut self, id: ShellId) -> Result<Shell> {
        self.shells
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_shell_record", id))
            .inspect(|_| self.removals.push(EntityRef::Shell(id)))
    }

    /// Deletes a region record (upstream `delete`; no unlinking: the caller resets the
    /// region list head and the infinite region when they named it).
    pub fn remove_region_record(&mut self, id: RegionId) -> Result<Region> {
        let region = self
            .regions
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_region_record", id))
            .inspect(|_| self.removals.push(EntityRef::Region(id)))?;
        self.region_order.retain(|&x| x != id);
        Ok(region)
    }

    /// Deletes a face record (upstream `m_pFaceListHead->Remove` and `delete`): the
    /// face leaves the B-rep's face list; no other unlinking.
    pub fn remove_face_record(&mut self, id: FaceId) -> Result<Face> {
        let face = self.remove_face_record_unlisted(id)?;
        self.face_list.retain(|&x| x != id);
        Ok(face)
    }

    /// Removes a face record and its geometry-owner entry without scanning `face_list`.
    /// Callers must compact `face_list` afterwards via [`Self::retain_face_list`].
    pub(crate) fn remove_face_record_unlisted(&mut self, id: FaceId) -> Result<Face> {
        self.note_face_write(id);
        let face = self
            .faces
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_face_record", id))
            .inspect(|_| self.removals.push(EntityRef::Face(id)))?;
        self.geometry_owner_keys.remove(&EntityRef::Face(id));
        Ok(face)
    }

    /// Drops every id in `removed` from the B-rep's face list in one linear pass.
    pub(crate) fn retain_face_list(&mut self, removed: &std::collections::BTreeSet<FaceId>) {
        if !removed.is_empty() {
            self.face_list.retain(|x| !removed.contains(x));
        }
    }

    /// Deletes a loop record (upstream `delete`; no unlinking).
    pub fn remove_loop_record(&mut self, id: LoopId) -> Result<Loop> {
        self.loops
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_loop_record", id))
            .inspect(|_| self.removals.push(EntityRef::Loop(id)))
    }

    /// Deletes an edge record (upstream `m_pEdgeListHead->Remove` and `delete`): the
    /// edge leaves the B-rep's edge list; no other unlinking.
    pub fn remove_edge_record(&mut self, id: EdgeId) -> Result<Edge> {
        let edge = self.remove_edge_record_unlisted(id)?;
        self.edge_list.retain(|&x| x != id);
        Ok(edge)
    }

    /// Removes an edge record and its geometry-owner entry without scanning `edge_list`.
    /// Callers must compact `edge_list` afterwards via [`Self::retain_edge_list`].
    pub(crate) fn remove_edge_record_unlisted(&mut self, id: EdgeId) -> Result<Edge> {
        self.note_edge_write(id);
        let edge = self
            .edges
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_edge_record", id))
            .inspect(|_| self.removals.push(EntityRef::Edge(id)))?;
        self.geometry_owner_keys.remove(&EntityRef::Edge(id));
        if self.trim_cover_raises.edges.contains_key(&id) {
            self.trim_cover_raises.edges.remove(&id);
        }
        Ok(edge)
    }

    /// Drops every id in `removed` from the B-rep's edge list in one linear pass.
    pub(crate) fn retain_edge_list(&mut self, removed: &std::collections::BTreeSet<EdgeId>) {
        if !removed.is_empty() {
            self.edge_list.retain(|x| !removed.contains(x));
        }
    }

    /// Deletes a vertex record (upstream `m_pVertexListHead->Remove` and `delete`):
    /// the vertex leaves the B-rep's vertex list; no other unlinking.
    pub fn remove_vertex_record(&mut self, id: VertexId) -> Result<Vertex> {
        let vertex = self.remove_vertex_record_unlisted(id)?;
        self.vertex_list.retain(|&x| x != id);
        Ok(vertex)
    }

    /// Removes a vertex record without scanning `vertex_list`.
    /// Callers must compact `vertex_list` afterwards via [`Self::retain_vertex_list`].
    pub(crate) fn remove_vertex_record_unlisted(&mut self, id: VertexId) -> Result<Vertex> {
        let vertex = self
            .vertices
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_vertex_record", id))
            .inspect(|_| self.removals.push(EntityRef::Vertex(id)))?;
        if self.trim_cover_raises.vertices.contains_key(&id) {
            self.trim_cover_raises.vertices.remove(&id);
        }
        Ok(vertex)
    }

    /// Drops every id in `removed` from the B-rep's vertex list in one linear pass.
    pub(crate) fn retain_vertex_list(&mut self, removed: &std::collections::BTreeSet<VertexId>) {
        if !removed.is_empty() {
            self.vertex_list.retain(|x| !removed.contains(x));
        }
    }

    /// Deletes a face use record (upstream `delete`; no unlinking).
    pub fn remove_faceuse_record(&mut self, id: FaceuseId) -> Result<Faceuse> {
        self.faceuses
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_faceuse_record", id))
            .inspect(|_| self.removals.push(EntityRef::Faceuse(id)))
    }

    /// Deletes a loop use record (upstream `delete`; no unlinking).
    pub fn remove_loopuse_record(&mut self, id: LoopuseId) -> Result<Loopuse> {
        self.loopuses
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_loopuse_record", id))
            .inspect(|_| self.removals.push(EntityRef::Loopuse(id)))
    }

    /// Deletes an edge use record (upstream `delete`; no unlinking).
    pub fn remove_edgeuse_record(&mut self, id: EdgeuseId) -> Result<Edgeuse> {
        self.note_edgeuse_write(id);
        let record = self
            .edgeuses
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_edgeuse_record", id))
            .inspect(|_| self.removals.push(EntityRef::Edgeuse(id)))?;
        self.geometry_owner_keys.remove(&EntityRef::Edgeuse(id));
        Ok(record)
    }

    /// Deletes a vertex use record (upstream `delete`; no unlinking).
    pub fn remove_vertexuse_record(&mut self, id: VertexuseId) -> Result<Vertexuse> {
        self.vertexuses
            .remove(id)
            .ok_or_else(|| not_found("topology::Brep::remove_vertexuse_record", id))
            .inspect(|_| self.removals.push(EntityRef::Vertexuse(id)))
    }

    /// Adds an empty shell.
    pub fn add_shell(&mut self) -> Result<ShellId> {
        self.shells.insert(Shell::default())
    }

    /// Adds a vertex at `point`.
    pub fn add_vertex(&mut self, point: Point3) -> Result<VertexId> {
        self.add_vertex_record(Vertex {
            point,
            tolerance: ZONE_TOL_3D,
            ..Vertex::default()
        })
    }

    /// Rewrites the port's cached topology fields from the links upstream reads them
    /// through (not an upstream port: upstream stores none of them). [`Edge::vertices`]
    /// from the edge uses ([`edge::start_end_vertices`], `GetStartVertex` /
    /// `GetEndVertex`); [`Face::shell`] from the primary face use (`GetShell`);
    /// [`Face::loops`] from the primary face use's loop uses; [`Loop::face`] through the
    /// primary loop use and its face use (`GetFace`); [`Loop::edges`] from the primary
    /// loop use's edge-use cycle; [`Shell::faces`] from the shell's face uses. The public
    /// operations call it before they return, so the fields are true for their callers;
    /// topology edits inside an operation maintain only the use links. Only these
    /// fields change, and never a result: a field whose links are missing or cannot be
    /// read keeps its value.
    pub fn refresh_cached_topology(&mut self) {
        use crate::topology::integrity as derive;
        let ids: Vec<EdgeId> = self.edges.ids().collect();
        for e in ids {
            let Some(cur) = self.edges.get(e) else {
                continue;
            };
            if cur.edgeuses.is_empty() {
                continue;
            }
            let prev = cur.vertices;
            if let Ok((Some(start), Some(end))) = edge::start_end_vertices(self, e) {
                if prev != [start, end] {
                    if let Ok(r) = self.edge_mut(e) {
                        r.vertices = [start, end];
                    }
                }
            }
        }
        let ids: Vec<FaceId> = self.faces.ids().collect();
        for f in ids {
            let shell = derive::derived_face_shell(self, f);
            let loops = derive::derived_face_loops(self, f);
            let needs_write = self.faces.get(f).is_some_and(|r| {
                shell.is_some_and(|s| r.shell != s) || loops.as_ref().is_some_and(|l| r.loops != *l)
            });
            if needs_write {
                if let Ok(r) = self.face_mut(f) {
                    if let Some(shell) = shell {
                        r.shell = shell;
                    }
                    if let Some(loops) = loops {
                        r.loops = loops;
                    }
                }
            }
        }
        let ids: Vec<LoopId> = self.loops.ids().collect();
        for l in ids {
            let face = derive::derived_loop_face(self, l);
            let edges = derive::derived_loop_edges(self, l);
            let needs_write = self.loops.get(l).is_some_and(|r| {
                face.is_some_and(|f| r.face != f) || edges.as_ref().is_some_and(|e| r.edges != *e)
            });
            if needs_write {
                if let Ok(r) = self.loop_mut(l) {
                    if let Some(face) = face {
                        r.face = face;
                    }
                    if let Some(edges) = edges {
                        r.edges = edges;
                    }
                }
            }
        }
        let ids: Vec<ShellId> = self.shells.ids().collect();
        for s in ids {
            if let Some(faces) = derive::derived_shell_faces(self, s) {
                if self.shells.get(s).is_some_and(|r| r.faces != faces) {
                    if let Ok(r) = self.shell_mut(s) {
                        r.faces = faces;
                    }
                }
            }
        }
    }

    /// Adds an edge from `start` to `end`; both vertices must exist.
    pub fn add_edge(&mut self, start: VertexId, end: VertexId) -> Result<EdgeId> {
        const OP: &str = "topology::Brep::add_edge";
        for v in [start, end] {
            if self.vertices.get(v).is_none() {
                return Err(not_found(OP, v));
            }
        }
        self.add_edge_record(Edge {
            vertices: [start, end],
            edgeuses: Vec::new(),
            interval: Extent1d::new(),
            tolerance: ZONE_TOL_3D,
            curve: None,
        })
    }

    /// Adds a face to `shell` with no loops yet.
    pub fn add_face(&mut self, shell: ShellId) -> Result<FaceId> {
        const OP: &str = "topology::Brep::add_face";
        if self.shells.get(shell).is_none() {
            return Err(not_found(OP, shell));
        }
        let face = self.add_face_record(Face::new(shell))?;
        self.shells
            .get_mut(shell)
            .ok_or_else(|| not_found(OP, shell))?
            .faces
            .push(face);
        Ok(face)
    }

    /// Adds a loop to `face` from edges in traversal order. Every edge must exist and
    /// consecutive uses must share a vertex, closing back to the first. An edge's ends
    /// are read through its edge and vertex uses (`GetVertices`) when those name both
    /// ends, and from its creation-time [`Edge::vertices`] otherwise (a builder edge from
    /// [`Brep::add_edge`], before its uses are linked), so a loop built mid-operation
    /// never reads a stale pair.
    pub fn add_loop(&mut self, face: FaceId, edges: Vec<LoopEdge>) -> Result<LoopId> {
        const OP: &str = "topology::Brep::add_loop";
        if self.faces.get(face).is_none() {
            return Err(not_found(OP, face));
        }
        let mut ends = Vec::with_capacity(edges.len());
        for use_ in &edges {
            let e = self
                .edges
                .get(use_.edge)
                .ok_or_else(|| not_found(OP, use_.edge))?;
            // through the uses once they name both ends; a builder edge (no edge uses,
            // or edge uses whose vertex uses are not linked yet) has only its pair
            let [a, b] = match edge::start_end_vertices(self, use_.edge) {
                Ok((Some(a), Some(b))) => [a, b],
                _ => e.vertices,
            };
            ends.push(if use_.forward { (a, b) } else { (b, a) });
        }
        let closes = ends
            .iter()
            .zip(ends.iter().cycle().skip(1))
            .all(|(cur, next)| cur.1 == next.0);
        if ends.is_empty() || !closes {
            return Err(SolidError::InvalidInput {
                operation: OP,
                reason: "loop edges do not close",
            });
        }
        let id = self.loops.insert(Loop {
            face,
            edges,
            loopuse: None,
        })?;
        self.faces
            .get_mut(face)
            .ok_or_else(|| not_found(OP, face))?
            .loops
            .push(id);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Vec3;

    /// The write stamps hold through reads and move on every write: an accessor's
    /// mutable borrow (even one that changes nothing), a setter, a new record, a rollback
    /// put back in place; a copy never shares the body's stamps.
    #[test]
    fn write_stamps_move_on_every_write_and_only_then() {
        let mut k = crate::kernel::Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let start = b.write_stamps();
        let e = b.edge_list()[0];
        let f = b.face_list()[0];
        assert!(b.edge(e).unwrap().curve.is_some());
        assert!(b.face(f).unwrap().surface.is_some());
        assert_eq!(b.edges().iter().count(), 12);
        assert_eq!(b.write_stamps(), start, "a read moved the stamps");

        let writes: [&dyn Fn(&mut Brep); 4] = [
            &|b| {
                let _ = b.edge_mut(e).unwrap();
            },
            &|b| b.set_tolerance(b.tolerance()),
            &|b| {
                b.add_vertex(Point3::new(5.0, 5.0, 5.0)).unwrap();
            },
            &|b| {
                let saved = b.snapshot().unwrap();
                b.restore(saved);
            },
        ];
        for (i, write) in writes.iter().enumerate() {
            let before = b.write_stamps();
            write(&mut b);
            assert_ne!(b.write_stamps(), before, "write {i} kept the stamps");
        }
        let copy = b.clone_standing_for_self().unwrap();
        assert_ne!(copy.write_stamps(), b.write_stamps());
    }

    #[test]
    fn surface_owner_cleared_scopes_nest() {
        let mut b = Brep::new();
        let (f, g) = (FaceId::from_index(0), FaceId::from_index(1));
        assert!(!b.is_surface_owner_cleared(f));
        b.begin_surface_owner_cleared(f);
        b.begin_surface_owner_cleared(f);
        b.end_surface_owner_cleared(f);
        assert!(b.is_surface_owner_cleared(f));
        assert!(!b.is_surface_owner_cleared(g));
        b.end_surface_owner_cleared(f);
        assert!(!b.is_surface_owner_cleared(f));
        // an unmatched end is a no-op
        b.end_surface_owner_cleared(g);
        assert!(!b.is_surface_owner_cleared(g));
    }

    #[test]
    fn copy_standing_for_the_brep_keeps_geometry_owners() {
        use crate::curve::line::Line;
        use crate::geom::object::ObjectRef;
        use crate::surface::plane::Plane;
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let (v0, v1) = (
            b.add_vertex(Vec3::ZERO).unwrap(),
            b.add_vertex(Vec3::X).unwrap(),
        );
        let e = b.add_edge(v0, v1).unwrap();
        let f = b.add_face(s).unwrap();
        let edge_owner = ObjectRef {
            type_code: edge::TYPE,
            key: ObjectKey(u64::from(e.index())),
        };
        let face_owner = ObjectRef {
            type_code: face::p2::TYPE,
            key: ObjectKey(u64::from(f.index())),
        };
        let mut curve =
            Curve::from(Line::create_line_segment(3, Vec3::ZERO, Vec3::X, None).unwrap());
        let _ = curve.set_owner(Some(edge_owner), None);
        b.edge_mut(e).unwrap().curve = Some(curve);
        let mut surface = Surface::from(Plane::new(
            Vec3::ZERO,
            Vec3::X,
            Vec3::Y,
            crate::math::Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
        ));
        surface.set_owner(Some(face_owner));
        b.face_mut(f).unwrap().surface = Some(surface);

        // the arena copy (the geometry's copy constructor) resets the owners
        let plain = b.copy(false);
        assert_eq!(plain.edge(e).unwrap().curve.as_ref().unwrap().owner(), None);
        assert_eq!(
            plain.face(f).unwrap().surface.as_ref().unwrap().owner(),
            None
        );
        // the copy standing for the B-rep keeps them
        let copy = b.clone_standing_for_self().unwrap();
        assert_eq!(
            copy.edge(e).unwrap().curve.as_ref().unwrap().owner(),
            Some(edge_owner)
        );
        assert_eq!(
            copy.face(f).unwrap().surface.as_ref().unwrap().owner(),
            Some(face_owner)
        );
    }

    #[test]
    fn build_single_triangle_face() {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let v: Vec<VertexId> = [Vec3::ZERO, Vec3::X, Vec3::Y]
            .into_iter()
            .map(|p| b.add_vertex(p).unwrap())
            .collect();
        let e0 = b.add_edge(v[0], v[1]).unwrap();
        let e1 = b.add_edge(v[1], v[2]).unwrap();
        let e2 = b.add_edge(v[0], v[2]).unwrap();
        let f = b.add_face(s).unwrap();
        let uses = vec![
            LoopEdge {
                edge: e0,
                forward: true,
            },
            LoopEdge {
                edge: e1,
                forward: true,
            },
            LoopEdge {
                edge: e2,
                forward: false,
            },
        ];
        let l = b.add_loop(f, uses).unwrap();

        assert_eq!(b.vertices().len(), 3);
        assert_eq!(b.edges().ids().collect::<Vec<_>>(), vec![e0, e1, e2]);
        assert_eq!(b.face(f).unwrap().loops, vec![l]);
        assert_eq!(b.shell(s).unwrap().faces, vec![f]);
        assert_eq!(b.loop_(l).unwrap().face, f);
        assert_eq!(b.vertex(v[1]).unwrap().point, Vec3::X);
        assert_eq!(b.edge(e2).unwrap().vertices, [v[0], v[2]]);
        let (first_id, first) = b.vertices().iter().next().unwrap();
        assert_eq!((first_id, first.point), (v[0], Vec3::ZERO));
    }

    #[test]
    fn errors_name_operation_and_entity() {
        let mut b = Brep::new();
        let missing = VertexId::from_index(3);
        let err = b.add_edge(missing, missing).unwrap_err();
        assert_eq!(err.operation(), "topology::Brep::add_edge");
        assert_eq!(err.entity(), Some(EntityRef::Vertex(missing)));
        assert!(b.face(FaceId::from_index(0)).is_err());

        let s = b.add_shell().unwrap();
        let f = b.add_face(s).unwrap();
        let v0 = b.add_vertex(Vec3::ZERO).unwrap();
        let v1 = b.add_vertex(Vec3::X).unwrap();
        let e = b.add_edge(v0, v1).unwrap();
        let open = vec![LoopEdge {
            edge: e,
            forward: true,
        }];
        assert!(matches!(
            b.add_loop(f, open),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(b.add_loop(f, Vec::new()).is_err());
        assert!(b.loops().is_empty());
    }

    /// [`Brep::with_rollback_on_write`]: a run that only reads takes no snapshot and leaves
    /// the B-rep; a refused or panicking run that wrote is put back to the B-rep that came in
    /// (the snapshot taken at its first write, before it); a kept one keeps its writes.
    #[test]
    fn a_rollback_on_write_snapshots_at_the_first_write_only() {
        let start = || {
            let mut b = Brep::new();
            b.add_vertex(Vec3::ZERO).unwrap();
            b
        };
        let value = |b: &Brep| format!("{:?}", b.snapshot().unwrap());
        let before = value(&start());
        let mut b = start();
        let read = b.with_rollback_on_write(|e| Ok((e.vertices().len(), e.wrote())), |_| false);
        assert_eq!(read.unwrap(), (1, false));
        assert_eq!(value(&b), before);
        for keep in [false, true] {
            let mut b = start();
            let wrote = b.with_rollback_on_write(
                |mut e| {
                    let n = e.vertices().len();
                    e.edit()?.add_vertex(Vec3::X)?;
                    let mut inner = e.reborrow();
                    inner.edit()?.add_vertex(Vec3::Y)?;
                    Ok((n, inner.wrote()))
                },
                |_| keep,
            );
            assert_eq!(wrote.unwrap(), (1, true));
            assert_eq!(b.vertices().len(), if keep { 3 } else { 1 });
            if !keep {
                assert_eq!(value(&b), before);
            }
        }
        let mut b = start();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = b.with_rollback_on_write(
                |mut e| -> Result<()> {
                    e.edit()?.add_vertex(Vec3::X)?;
                    panic!("mid edit")
                },
                |_| true,
            );
        }));
        assert!(panicked.is_err());
        assert_eq!(value(&b), before);
        // a plain lend writes in place, with no snapshot
        let mut b = start();
        let mut e = BrepEdit::new(&mut b);
        e.edit().unwrap().add_vertex(Vec3::X).unwrap();
        assert!(!e.wrote());
        assert_eq!(b.vertices().len(), 2);
    }

    #[test]
    fn local_heal_undo_records_only_first_writes_and_restores_rejected_edits() {
        let mut k = crate::kernel::Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        let e = b.edge_list()[0];
        let f = b.face_list()[0];
        let v = b.vertex_list()[0];
        let eu = b.edge(e).unwrap().edgeuses[0];
        let vu = b.vertex(v).unwrap().vertexuses[0];
        let value = |b: &Brep| format!("{:?}", b.snapshot().unwrap());
        let before = value(&b);
        let change = |b: &mut Brep| -> Result<()> {
            b.edge_mut(e)?.tolerance = 0.125;
            b.edge_mut(e)?.curve = None;
            b.vertex_mut(v)?.tolerance = 0.25;
            b.vertexuse_mut(vu)?.uv_point.x = 9.0;
            b.edgeuse_mut(eu)?.uv_trim_curve = None;
            b.face_mut(f)?.surface = None;
            let undo = b.heal_undo.as_ref().unwrap();
            assert_eq!(undo.edges.len(), 1);
            assert_eq!(undo.vertices.len(), 1);
            assert_eq!(undo.vertexuses.len(), 1);
            assert_eq!(undo.edgeuses.len(), 1);
            assert_eq!(undo.faces.len(), 1);
            Ok(())
        };
        assert!(!b
            .with_heal_rollback(|b| {
                change(b)?;
                Ok(false)
            })
            .unwrap());
        assert_eq!(value(&b), before);
        assert!(b
            .with_heal_rollback(|b| {
                change(b)?;
                Err(SolidError::invalid_input("heal", "refused"))
            })
            .is_err());
        assert_eq!(value(&b), before);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = b.with_heal_rollback(|b| {
                change(b)?;
                panic!("interrupted local repair")
            });
        }));
        assert!(panicked.is_err());
        assert_eq!(value(&b), before);
        assert!(b
            .with_heal_rollback(|b| {
                b.edge_mut(e)?.tolerance = 0.125;
                Ok(true)
            })
            .unwrap());
        assert_eq!(b.edge(e).unwrap().tolerance, 0.125);
        assert!(b.heal_undo.is_none());
    }

    #[test]
    fn snapshot_checks_face_and_deleted_definition_roots_before_edit() {
        use crate::surface::plane::Plane;
        use crate::surface::procedural_blend::corner::{CornerDefinition, EndDefinition};
        use crate::surface::surface::p2::MAX_GEOMETRY_NESTING;

        // Internal guard fixtures, not a claim that public constructors admit an
        // over-limit body. Each definition owns just one more surface.
        fn nested_definition(depth: usize) -> Surface {
            let mut surface = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
            for _ in 0..depth {
                let mut outer = Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::Z));
                outer.set_corner_definition(CornerDefinition::End(EndDefinition {
                    support: Box::new(surface),
                    boundary: Vec::new(),
                }));
                surface = outer;
            }
            surface
        }

        for depth in [MAX_GEOMETRY_NESTING, MAX_GEOMETRY_NESTING + 1] {
            for deleted in [false, true] {
                let mut brep = Brep::new();
                brep.set_key(ObjectKey(77));
                let surface = nested_definition(depth);
                if deleted {
                    brep.deleted_surfaces.push(surface);
                } else {
                    let shell = brep.add_shell().unwrap();
                    let face = brep.add_face(shell).unwrap();
                    brep.face_mut(face).unwrap().surface = Some(surface);
                }
                let mut edited = false;
                let result = brep.with_rollback(
                    |_| {
                        edited = true;
                        Ok(())
                    },
                    |_| true,
                );
                if depth == MAX_GEOMETRY_NESTING {
                    result.unwrap();
                    assert!(edited);
                } else {
                    assert!(matches!(result, Err(SolidError::InvalidInput { .. })));
                    assert!(!edited);
                }
                assert_eq!(brep.key(), ObjectKey(77));
                let surface = if deleted {
                    brep.deleted_surfaces.first().unwrap()
                } else {
                    brep.faces
                        .iter()
                        .next()
                        .unwrap()
                        .1
                        .surface
                        .as_ref()
                        .unwrap()
                };
                assert!(surface.procedural_definition().is_some());
            }
        }
    }

    /// A snapshot put back gives the B-rep as it was, every part an operation may change:
    /// the naming, the key, the locked box, the attributes (a temporary one too) and their
    /// lists, the notification identities of the B-rep and of its geometry, the owners
    /// and the geometry. Each part is changed by the edit first.
    #[test]
    fn a_snapshot_put_back_is_the_brep_as_it_was() {
        use crate::geom::attribute::{Attribute, Behavior};
        use crate::kernel::{Kernel, KernelOptions};
        let mut k = Kernel::new(&KernelOptions::default());
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0)
            .unwrap();
        b.set_naming(NamingScheme::Caller);
        b.set_key(ObjectKey(77));
        crate::query::brep::lock_bounding_box(&k, &mut b, false).unwrap();
        let f0 = b.face_list()[0];
        b.add_attribute(
            EntityRef::Face(f0),
            Attribute::long(10_041, 1, Behavior::Copy),
        )
        .unwrap();
        b.add_attribute(
            EntityRef::Face(f0),
            Attribute::long(10_077, 2, Behavior::Temp),
        )
        .unwrap();
        let surface_key = k
            .context
            .geometry_key(
                b.face_mut(f0)
                    .unwrap()
                    .surface
                    .as_mut()
                    .unwrap()
                    .notify_identity_slot(),
            )
            .unwrap();
        let e0 = b.edge_list()[0];
        let curve_key = k
            .context
            .geometry_key(
                b.edge_mut(e0)
                    .unwrap()
                    .curve
                    .as_mut()
                    .unwrap()
                    .notify_identity_slot(),
            )
            .unwrap();
        let progress = b.progress_tag.get();
        let surface_owner = b.face(f0).unwrap().surface.as_ref().unwrap().owner();
        assert!(surface_owner.is_some());
        let summary = |b: &Brep| {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                b.naming(),
                b.key(),
                b.locked_bounding_box(),
                b.attributes,
                b.faces,
                b.edges
                    .iter()
                    .map(|(_, e)| format!("{e:?}"))
                    .collect::<Vec<_>>(),
                b.vertices,
                b.geometry_owner_keys,
            )
        };
        let before = summary(&b);
        let saved = b.snapshot().unwrap();
        // the edit: every part changed
        b.set_naming(NamingScheme::Notify);
        b.set_key(ObjectKey(78));
        b.set_locked_bounding_box(None);
        let temp = b.entity_attributes(EntityRef::Face(f0)).last().unwrap().0;
        assert!(b.remove_attribute(EntityRef::Face(f0), temp).unwrap());
        b.face_mut(f0).unwrap().surface = None;
        b.edge_mut(e0).unwrap().curve = None;
        let v0 = b.vertex_list()[0];
        b.vertex_mut(v0).unwrap().tolerance = 0.5;
        assert_ne!(summary(&b), before);
        b.restore(saved);
        assert_eq!(summary(&b), before);
        let surface = b.face(f0).unwrap().surface.as_ref().unwrap();
        assert_eq!(surface.notify_key(), Some(surface_key));
        assert_eq!(surface.owner(), surface_owner);
        let curve = b.edge(e0).unwrap().curve.as_ref().unwrap();
        assert_eq!(curve.notify_key(), Some(curve_key));
        assert!(Arc::ptr_eq(&b.progress_tag.get(), &progress));
        // the context still names them by the same keys
        let again = k
            .context
            .geometry_key(
                b.face_mut(f0)
                    .unwrap()
                    .surface
                    .as_mut()
                    .unwrap()
                    .notify_identity_slot(),
            )
            .unwrap();
        assert_eq!(again, surface_key);
    }

    #[test]
    fn with_local_rollback_matches_with_rollback() {
        let mut k = crate::kernel::Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0)
                .unwrap();
        let f0 = b.face_list()[0];
        let e0 = b.edge_list()[0];
        let v0 = b.vertex_list()[0];
        let eu0 = b.edge(e0).unwrap().edgeuses[0];
        let lu0 = b
            .faceuse(b.face(f0).unwrap().faceuse.unwrap())
            .unwrap()
            .loopuses[0];
        b.set_locked_bounding_box(Some(Extent3d::from_bounds(0.0, 0.0, 0.0, 2.0, 3.0, 4.0)));
        let summary = |b: &Brep| {
            format!(
                "{:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?} {:?}",
                b.tolerance(),
                b.validate_only(),
                b.editing_enabled(),
                b.locked_bounding_box(),
                b.key(),
                b.faces,
                b.edges
                    .iter()
                    .map(|(_, e)| format!("{e:?}"))
                    .collect::<Vec<_>>(),
                b.vertices,
                b.loopuses,
                b.deleted_surfaces.len(),
            )
        };
        let before = summary(&b);
        let surface_owner = b.face(f0).unwrap().surface.as_ref().unwrap().owner();

        // Refused edit restores every mutated record and scalar field.
        let r: Result<bool> = b.with_local_rollback(
            |b| {
                b.set_tolerance(0.25);
                b.set_validate_only(true);
                b.set_editing_enabled(true);
                b.set_locked_bounding_box(None);
                b.set_key(ObjectKey(999));
                let old_surf = b.face_mut(f0)?.surface.take();
                if let Some(s) = old_surf {
                    b.deleted_surfaces.push(s);
                }
                b.edge_mut(e0)?.tolerance = 0.5;
                b.vertex_mut(v0)?.tolerance = 0.75;
                b.edgeuse_mut(eu0)?.uv_trim_curve = None;
                b.loopuse_mut(lu0)?.orientation = OrientType::Opposite;
                Ok(false)
            },
            |res| matches!(res, Ok(true)),
        );
        assert!(!r.unwrap());
        assert_eq!(summary(&b), before);
        assert_eq!(
            b.face(f0).unwrap().surface.as_ref().unwrap().owner(),
            surface_owner
        );

        // Panicking edit also restores everything cleanly before resuming unwind.
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _: Result<()> = b.with_local_rollback(
                |b| {
                    b.edge_mut(e0)?.tolerance = 1.25;
                    b.set_tolerance(0.5);
                    panic!("simulated failure");
                },
                Result::is_ok,
            );
        }));
        assert!(caught.is_err());
        assert_eq!(summary(&b), before);
    }

    /// A local rollback inside another one keeps the enclosing undo log, whether the inner edit
    /// is refused, kept, or unwinds: the refused outer edit then puts back the tolerance and the
    /// vertex as they came in, also where both edits wrote them.
    #[test]
    fn a_refused_nested_local_rollback_keeps_the_outer_undo_log() {
        let mut k = crate::kernel::Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0)
                .unwrap();
        let v0 = b.vertex_list()[0];
        let v1 = b.vertex_list()[1];
        let e0 = b.edge_list()[0];
        let summary = |b: &Brep| {
            format!(
                "{:?} {:?} {:?}",
                b.tolerance(),
                b.vertices,
                b.edges
                    .iter()
                    .map(|(_, e)| format!("{e:?}"))
                    .collect::<Vec<_>>(),
            )
        };
        let before = summary(&b);
        let tolerance = b.tolerance();
        for inner in ["refused", "kept", "unwound"] {
            let r: Result<()> = b.with_local_rollback(
                |b| {
                    b.set_tolerance(0.25);
                    b.vertex_mut(v0)?.point.x += 1.0;
                    let nested = |b: &mut Brep| -> Result<()> {
                        b.set_tolerance(0.5);
                        b.vertex_mut(v0)?.point.y += 1.0;
                        b.vertex_mut(v1)?.point.z += 1.0;
                        b.edge_mut(e0)?.tolerance = 0.125;
                        assert!(inner != "unwound", "nested edit interrupted");
                        Ok(())
                    };
                    let kept = inner == "kept";
                    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        b.with_local_rollback(nested, |_| kept)
                    }));
                    assert_eq!(caught.is_err(), inner == "unwound");
                    assert!(b.heal_undo.is_some(), "{inner}: the outer log was dropped");
                    let inner_tol = if kept { 0.5 } else { 0.25 };
                    assert_eq!(b.tolerance(), inner_tol, "{inner}");
                    Err(SolidError::invalid_input("heal", "refused"))
                },
                Result::is_ok,
            );
            assert!(r.is_err());
            assert_eq!(b.tolerance(), tolerance, "{inner}");
            assert_eq!(summary(&b), before, "{inner}");
            assert!(b.heal_undo.is_none());
        }
    }

    /// A refused local rollback puts back the naming an edit set ([`Brep::use_arena_naming`]) with
    /// the owner keys it rebound, so each entity's owner identity is again the one it came in
    /// with; a kept edit keeps the new naming.
    #[test]
    fn a_refused_local_rollback_puts_back_the_naming() {
        let mut k = crate::kernel::Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0)
                .unwrap();
        b.set_naming(NamingScheme::Caller);
        let entities: Vec<EntityRef> = b
            .edge_list()
            .iter()
            .map(|&e| EntityRef::Edge(e))
            .chain(b.face_list().iter().map(|&f| EntityRef::Face(f)))
            .collect();
        let owners =
            |b: &Brep| -> Vec<_> { entities.iter().map(|&e| b.owner_identity(e)).collect() };
        let before = owners(&b);
        let r: Result<()> = b.with_local_rollback(
            |b| {
                b.use_arena_naming()?;
                assert_eq!(b.naming(), NamingScheme::Arena);
                Err(SolidError::invalid_input("heal", "refused"))
            },
            Result::is_ok,
        );
        assert!(r.is_err());
        assert_eq!(b.naming(), NamingScheme::Caller);
        assert_eq!(owners(&b), before);
        b.with_local_rollback(Brep::use_arena_naming, Result::is_ok)
            .unwrap();
        assert_eq!(b.naming(), NamingScheme::Arena);
    }

    /// A refused local rollback puts back the B-rep's notification identity slot: a serial the
    /// edit issued an unnamed B-rep is dropped (as a full snapshot drops it), and one issued by
    /// another domain in place of the B-rep's own gives way to it again. A kept edit keeps the
    /// serial it issued.
    #[test]
    fn a_refused_local_rollback_puts_back_the_notification_identity() {
        use crate::geom::context::Context;
        use crate::topology::brep::p3::notify_serial;
        let mut k = crate::kernel::Kernel::default();
        let mut b = Brep::new();
        assert_eq!(b.notify_serial(), None);
        let issued = b
            .with_local_rollback(|b| notify_serial(&mut k.context, b), |_| false)
            .unwrap();
        assert!(issued > 0);
        assert_eq!(b.notify_serial(), None, "a refused edit kept its serial");
        let kept = b
            .with_local_rollback(|b| notify_serial(&mut k.context, b), Result::is_ok)
            .unwrap();
        assert_eq!(b.notify_serial(), Some(kept));
        let mut other = Context::default();
        let foreign = b
            .with_local_rollback(|b| notify_serial(&mut other, b), |_| false)
            .unwrap();
        assert_eq!(foreign, 1);
        assert_eq!(b.notify_serial(), Some(kept));
        assert_eq!(
            k.context.issued_brep_serial(b.notify_identity()),
            Some(kept)
        );
        assert_eq!(other.issued_brep_serial(b.notify_identity()), None);
    }
}
