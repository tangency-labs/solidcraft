//! A [`super::Brep`]'s undo log (not upstream): what an edit of any kind, one that adds,
//! removes or rewires topology among them, wrote to the B-rep, record by record, so that a
//! refused edit is put back without a copy of the whole body
//! ([`super::Brep::with_undo_log`]).
//!
//! An arena has three writes: an insert, a removal and a mutable access of one record
//! ([`super::Arena`]). Ids are never reused, so an insert is undone by cutting the arena
//! back to the slots it had. A removal and a mutable access take the log as an argument and
//! first give it the record as it was, once per record: a write that forgets the log does
//! not compile. So the log's size is that of the edit, whatever the size of the body.
//!
//! The edge and edge use arenas may be shared with a live copy of the B-rep
//! ([`super::Brep::clone_sharing_surface_caches`]), so that a write copies them first. Under a
//! log that copy is exact ([`Shared::writable`]): the log knows the records written only.

use core::marker::PhantomData;
use std::collections::BTreeMap;
use std::sync::Arc;

use super::topology::{ProgressTag, RemovalLog};
use super::{
    Arena, Brep, Edge, EdgeId, Edgeuse, Face, FaceCacheSyncTracker, FaceId, Faceuse,
    GeometryWriteLog, Loop, Loopuse, NamingScheme, Region, RegionId, Shared, Shell, Slot, Snapshot,
    TrimCoverRaises, Vertex, VertexId, Vertexuse,
};
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::context::IdentitySlot;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::ObjectRef;
use crate::surface::surface::Surface;

/// The records of one [`super::Arena`] as they were before an edit first wrote them.
#[derive(Debug)]
pub(crate) struct ArenaLog<T> {
    /// The arena's slot count when the log began: a later slot was made by the edit.
    pub(super) slots: usize,
    /// Its number of live records then.
    pub(super) live: usize,
    /// The exact copy a snapshot keeps of a record ([`super::Brep::snapshot`]).
    copy: fn(&T) -> T,
    /// Each record written since, by its slot, as it was.
    kept: BTreeMap<u32, T>,
}

impl<T> ArenaLog<T> {
    /// An empty log of an arena with `slots` slots, `live` of them filled.
    pub(super) fn new(slots: usize, live: usize, copy: fn(&T) -> T) -> Self {
        Self {
            slots,
            live,
            copy,
            kept: BTreeMap::new(),
        }
    }

    /// Keeps `item`, in slot `index`, as it is before its first write.
    pub(super) fn keep(&mut self, index: u32, item: &T) {
        if (index as usize) < self.slots {
            let copy = self.copy;
            self.kept.entry(index).or_insert_with(|| copy(item));
        }
    }

    /// The number of records kept.
    pub(super) fn len(&self) -> usize {
        self.kept.len()
    }

    /// The records kept, by slot.
    pub(super) fn into_kept(self) -> BTreeMap<u32, T> {
        self.kept
    }
}

impl<I: Clone, T: Clone> Shared<Arena<I, T>> {
    /// The arena to write to, this value's own from here on. A shared one is copied first: by
    /// `Clone` as for any writer, which starts a curve without its owner and identity, or
    /// with `log`, the undo log of an edit under way, by the log's exact copy of each record.
    pub(super) fn writable(&mut self, log: Option<&ArenaLog<T>>) -> &mut Arena<I, T> {
        if let Some(log) = log {
            if Arc::get_mut(&mut self.0).is_none() {
                let shared = &*self.0;
                self.0 = Arc::new(Arena {
                    items: shared
                        .items
                        .iter()
                        .map(|slot| Slot {
                            item: slot.item.as_ref().map(log.copy),
                            written: slot.written,
                        })
                        .collect(),
                    live: shared.live,
                    writes: shared.writes,
                    _id: PhantomData,
                });
            }
        }
        Arc::make_mut(&mut self.0)
    }
}

/// What an edit of one B-rep wrote ([`super::Brep::with_undo_log`]): the records of its
/// arenas as they were ([`ArenaLog`]), the owner keys it changed, and every other field as
/// it was when the log began (ids and scalars, none of them geometry).
#[derive(Debug)]
pub(super) struct BrepLog {
    pub(super) shells: ArenaLog<Shell>,
    pub(super) faces: ArenaLog<Face>,
    pub(super) loops: ArenaLog<Loop>,
    pub(super) edges: ArenaLog<Edge>,
    pub(super) vertices: ArenaLog<Vertex>,
    pub(super) regions: ArenaLog<Region>,
    pub(super) faceuses: ArenaLog<Faceuse>,
    pub(super) loopuses: ArenaLog<Loopuse>,
    pub(super) edgeuses: ArenaLog<Edgeuse>,
    pub(super) vertexuses: ArenaLog<Vertexuse>,
    /// Each owner key written since, as it was.
    owner_keys: BTreeMap<EntityRef, Option<ObjectRef>>,
    /// The raises as they were before the edit's first write to them.
    pub(super) trim_cover_raises: Option<TrimCoverRaises>,
    infinite_region: Option<RegionId>,
    validate_only: bool,
    tolerance: f64,
    key: ObjectKey,
    region_list_head: Option<RegionId>,
    region_order: Vec<RegionId>,
    face_list: Vec<FaceId>,
    edge_list: Vec<EdgeId>,
    vertex_list: Vec<VertexId>,
    editing_enabled: bool,
    model_size_estimate: f64,
    large_small_size_ratio: f64,
    /// How many deleted surfaces there were (surfaces only join the list).
    deleted_surfaces: usize,
    naming: NamingScheme,
    locked_bounding_box: Option<Extent3d>,
    notify_identity: IdentitySlot,
    progress_tag: ProgressTag,
    attributes: AttributeStore,
}

/// The owner keys recorded where a B-rep's geometry was bound, by entity
/// ([`Brep::geometry_owner_keys`]): read as the map, written only through [`OwnerKeys::set`],
/// which takes the undo log. Shared with a reader that holds it across writes to the B-rep
/// ([`Brep::shared_geometry_owner_keys`]); a write then copies it first.
#[derive(Debug, Clone, Default)]
pub(super) struct OwnerKeys(Arc<BTreeMap<EntityRef, ObjectRef>>);

impl OwnerKeys {
    /// The map itself, shared.
    pub(super) fn share(&self) -> Arc<BTreeMap<EntityRef, ObjectRef>> {
        Arc::clone(&self.0)
    }

    /// Records `owner` for `entity`, or drops its record; `log`, the undo log of an edit
    /// under way, keeps the record as it is first.
    pub(super) fn set(
        &mut self,
        entity: EntityRef,
        owner: Option<ObjectRef>,
        log: Option<&mut BrepLog>,
    ) {
        let keys = Arc::make_mut(&mut self.0);
        let before = match owner {
            Some(owner) => keys.insert(entity, owner),
            None => keys.remove(&entity),
        };
        if let Some(log) = log {
            log.owner_keys.entry(entity).or_insert(before);
        }
    }
}

impl core::ops::Deref for OwnerKeys {
    type Target = BTreeMap<EntityRef, ObjectRef>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// A B-rep as it was before an edit ([`Brep::undo_point`]), to put back or drop with
/// [`Brep::settle`]: the copy an edit inside another one's undo log takes, or `None` for the
/// log itself, which the B-rep holds.
#[derive(Debug)]
#[must_use]
pub(crate) struct UndoPoint(Option<Snapshot>);

/// The part of a running log that `part` picks, to pass to a write of that arena.
pub(super) fn log<'a, T>(
    undo: &'a mut Option<Box<BrepLog>>,
    part: impl FnOnce(&'a mut BrepLog) -> &'a mut ArenaLog<T>,
) -> Option<&'a mut ArenaLog<T>> {
    undo.as_deref_mut().map(part)
}

/// The exact copy of a face (its surface as a snapshot keeps it).
fn face_as_it_is(face: &Face) -> Face {
    let Face {
        shell,
        loops,
        surface,
        faceuse,
        uv_domain,
        rectangular_trim,
        tolerance,
    } = face;
    Face {
        shell: *shell,
        loops: loops.clone(),
        surface: surface.as_ref().map(Surface::snapshot_copy_checked),
        faceuse: *faceuse,
        uv_domain: *uv_domain,
        rectangular_trim: *rectangular_trim,
        tolerance: *tolerance,
    }
}

/// The exact copy of an edge (its curve as a snapshot keeps it).
fn edge_as_it_is(edge: &Edge) -> Edge {
    let Edge {
        vertices,
        edgeuses,
        interval,
        tolerance,
        curve,
    } = edge;
    Edge {
        vertices: *vertices,
        edgeuses: edgeuses.clone(),
        interval: *interval,
        tolerance: *tolerance,
        curve: curve.as_ref().map(Curve::snapshot_copy_checked),
    }
}

/// The exact copy of an edge use (its UV trim curve as a snapshot keeps it).
fn edgeuse_as_it_is(edgeuse: &Edgeuse) -> Edgeuse {
    let Edgeuse {
        edge,
        owner,
        ccw,
        cw,
        vertexuse,
        orientation,
        uv_trim_curve,
        max_edge_face_gap,
        edge_ccw_edge_gap,
        drop_curve_fail,
    } = edgeuse;
    Edgeuse {
        edge: *edge,
        owner: *owner,
        ccw: *ccw,
        cw: *cw,
        vertexuse: *vertexuse,
        orientation: *orientation,
        uv_trim_curve: uv_trim_curve.as_ref().map(Curve::snapshot_copy_checked),
        max_edge_face_gap: *max_edge_face_gap,
        edge_ccw_edge_gap: *edge_ccw_edge_gap,
        drop_curve_fail: drop_curve_fail.clone(),
    }
}

impl BrepLog {
    /// The number of records kept, over every arena.
    pub(super) fn records(&self) -> usize {
        [
            self.shells.len(),
            self.faces.len(),
            self.loops.len(),
            self.edges.len(),
            self.vertices.len(),
            self.regions.len(),
            self.faceuses.len(),
            self.loopuses.len(),
            self.edgeuses.len(),
            self.vertexuses.len(),
        ]
        .iter()
        .sum()
    }
}

impl Brep {
    /// Starts an undo log of what is written to this B-rep from now on, for an edit that
    /// may be refused: [`Brep::end_undo_log`] ends it, and puts the B-rep back or keeps the
    /// edit. Every kind of edit may run in between, one that adds, removes or rewires
    /// topology too.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], with nothing changed.
    fn begin_undo_log(&mut self) -> Result<()> {
        // (every root is checked here, so that a record's copy at its first write cannot fail)
        self.check_rollback()?;
        let log = BrepLog {
            shells: self.shells.log(Clone::clone),
            faces: self.faces.log(face_as_it_is),
            loops: self.loops.log(Clone::clone),
            edges: self.edges.log(edge_as_it_is),
            vertices: self.vertices.log(Clone::clone),
            regions: self.regions.log(Clone::clone),
            faceuses: self.faceuses.log(Clone::clone),
            loopuses: self.loopuses.log(Clone::clone),
            edgeuses: self.edgeuses.log(edgeuse_as_it_is),
            vertexuses: self.vertexuses.log(Clone::clone),
            owner_keys: BTreeMap::new(),
            trim_cover_raises: None,
            infinite_region: *self.infinite_region,
            validate_only: *self.validate_only,
            tolerance: *self.tolerance,
            key: *self.key,
            region_list_head: *self.region_list_head,
            region_order: self.region_order.clone(),
            face_list: self.face_list.clone(),
            edge_list: self.edge_list.clone(),
            vertex_list: self.vertex_list.clone(),
            editing_enabled: *self.editing_enabled,
            model_size_estimate: *self.model_size_estimate,
            large_small_size_ratio: *self.large_small_size_ratio,
            deleted_surfaces: self.deleted_surfaces.len(),
            naming: *self.naming,
            locked_bounding_box: *self.locked_bounding_box,
            notify_identity: self.notify_identity.duplicate_for_snapshot(),
            progress_tag: self.progress_tag.duplicate_for_snapshot(),
            attributes: (*self.attributes).clone(),
        };
        self.undo = Some(Box::new(log));
        Ok(())
    }

    /// Ends the log [`Brep::begin_undo_log`] started: with `keep` the edit stands, else the
    /// B-rep is put back as [`Brep::restore`] of a snapshot taken then puts it back, its
    /// surfaces' caches starting again. The number of records the log kept.
    fn end_undo_log(&mut self, keep: bool) -> usize {
        let Some(log) = self.undo.take() else {
            return 0;
        };
        let records = log.records();
        if !keep {
            self.undo_writes(*log);
        }
        records
    }

    /// Puts back what `log` says was written. An arena or list the edit left alone is not
    /// written either, so its stamp stands.
    fn undo_writes(&mut self, log: BrepLog) {
        // a surface owner the edit left cleared (an error on the way) is the edit's; the
        // surface notes it in its cache slot, which starts again below
        if !self.surface_owner_cleared.is_empty() {
            self.surface_owner_cleared.clear();
        }
        macro_rules! arenas {
            ($($arena:ident),*) => {$(
                if self.$arena.wrote_since(&log.$arena) {
                    self.$arena.undo(log.$arena);
                }
            )*};
        }
        arenas!(shells, faces, loops, vertices, regions, faceuses, loopuses, vertexuses);
        // (a copy made since the last write may share these)
        if self.edges.wrote_since(&log.edges) {
            self.edges.writable(Some(&log.edges)).undo(log.edges);
        }
        if self.edgeuses.wrote_since(&log.edgeuses) {
            self.edgeuses
                .writable(Some(&log.edgeuses))
                .undo(log.edgeuses);
        }
        macro_rules! fields {
            ($($field:ident),*) => {$(
                if *self.$field != log.$field {
                    *self.$field = log.$field;
                }
            )*};
        }
        fields!(
            infinite_region,
            validate_only,
            key,
            region_list_head,
            region_order,
            face_list,
            edge_list,
            vertex_list,
            editing_enabled,
            naming,
            attributes
        );
        // (floats by assignment: a NaN equals nothing, not even itself)
        *self.tolerance = log.tolerance;
        *self.model_size_estimate = log.model_size_estimate;
        *self.large_small_size_ratio = log.large_small_size_ratio;
        *self.locked_bounding_box = log.locked_bounding_box;
        for (entity, owner) in log.owner_keys {
            self.geometry_owner_keys.set(entity, owner, None);
        }
        if let Some(raises) = log.trim_cover_raises {
            *self.trim_cover_raises = raises;
        }
        self.deleted_surfaces.truncate(log.deleted_surfaces);
        *self.notify_identity = log.notify_identity;
        *self.progress_tag = log.progress_tag;
        self.start_caches_again();
    }

    /// Leaves this B-rep as a snapshot of it put back would ([`Brep::snapshot`]), without the
    /// copy: the same value, whose logs and whose surfaces' caches start again.
    pub(crate) fn start_caches_again(&mut self) {
        *self.removals = RemovalLog::default();
        *self.geometry_writes = GeometryWriteLog::default();
        *self.synced_face_caches = FaceCacheSyncTracker::default();
        self.faces.for_each_mut(|face| {
            if let Some(surface) = face.surface.as_mut() {
                surface.start_cache_again();
            }
        });
        for surface in self.deleted_surfaces.iter_mut() {
            surface.start_cache_again();
        }
    }

    /// A point to come back to if the edit that follows is refused ([`Brep::settle`]): an
    /// undo log, or inside another one a copy of the B-rep.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], with nothing changed.
    pub(crate) fn undo_point(&mut self) -> Result<UndoPoint> {
        if self.undo.is_some() {
            return Ok(UndoPoint(Some(self.snapshot()?)));
        }
        self.begin_undo_log()?;
        Ok(UndoPoint(None))
    }

    /// Ends the edit `point` was taken for: with `keep` it stands, else the B-rep is put
    /// back exactly as it was at `point`, as [`Brep::with_rollback`] puts it back, only
    /// caches starting again. The number of records copied to be able to.
    pub(crate) fn settle(&mut self, point: UndoPoint, keep: bool) -> usize {
        let UndoPoint(Some(saved)) = point else {
            return self.end_undo_log(keep);
        };
        let records = saved.record_count();
        if !keep {
            self.restore(saved);
        }
        records
    }

    /// Runs `edit` on this B-rep and keeps what it did only when `keep` says so of its
    /// result: otherwise, and when `edit` panics, the B-rep is put back exactly as it came
    /// in, as [`Brep::with_rollback`] puts it back. Not a copy of the whole B-rep but an
    /// undo log of the records `edit` writes makes that possible, so the time and memory
    /// are those of the edit, apart from the lists of ids. Any edit may run in it, one that
    /// adds, removes or rewires topology too. Also gives the number of records copied.
    ///
    /// # Errors
    ///
    /// Those of [`Brep::snapshot`], before `edit` runs and with nothing changed; `edit`'s.
    pub(crate) fn with_undo_log<T>(
        &mut self,
        edit: impl FnOnce(&mut Brep) -> Result<T>,
        keep: impl FnOnce(&Result<T>) -> bool,
    ) -> (Result<T>, usize) {
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        let point = match self.undo_point() {
            Ok(point) => point,
            Err(e) => return (Err(e), 0),
        };
        match catch_unwind(AssertUnwindSafe(|| edit(&mut *self))) {
            Ok(r) => {
                let keep = keep(&r);
                (r, self.settle(point, keep))
            }
            Err(p) => {
                self.settle(point, false);
                resume_unwind(p)
            }
        }
    }

    /// The number of live records of this B-rep, what a [`Brep::snapshot`] copies.
    pub(crate) fn record_count(&self) -> usize {
        [
            self.shells.len(),
            self.faces.len(),
            self.loops.len(),
            self.edges.len(),
            self.vertices.len(),
            self.regions.len(),
            self.faceuses.len(),
            self.loopuses.len(),
            self.edgeuses.len(),
            self.vertexuses.len(),
        ]
        .iter()
        .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::attribute::{Attribute, Behavior};
    use crate::math::Vec3;
    use crate::primitive::api_primitives::create_box;
    use crate::Kernel;

    /// Every field of `b` but its caches, as text.
    fn text(b: &Brep) -> String {
        format!("{:?}", b.snapshot().unwrap())
    }

    fn block() -> Brep {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Vec3::ZERO, 1.0, 2.0, 3.0).unwrap();
        b.set_naming(NamingScheme::Caller);
        let (e, v) = (b.edge_list()[0], b.vertex_list()[0]);
        b.set_trim_cover_raises(TrimCoverRaises {
            edges: [(e, (1e-6, 1e-4))].into(),
            vertices: [(v, (1e-6, 1e-4))].into(),
            end_checked: true,
        });
        b
    }

    /// Writes to every arena, list and field an edit may reach: records removed, changed and
    /// added, a changed one removed after, geometry taken off and its owners renamed.
    fn rewrite(b: &mut Brep) -> Result<()> {
        let (f0, f1) = (b.face_list()[0], b.face_list()[1]);
        let (e0, e1) = (b.edge_list()[0], b.edge_list()[1]);
        let (v0, v1) = (b.vertex_list()[0], b.vertex_list()[1]);
        let eu = b.edge(e0)?.edgeuses[0];
        let vu = b.vertex(v0)?.vertexuses[0];
        let fu = b.face(f0)?.faceuse.unwrap();
        let lu = b.faceuse(fu)?.loopuses[0];
        let (l0, l1) = (b.face(f0)?.loops[0], b.face(f1)?.loops[0]);
        let shell = b.face(f0)?.shell;
        b.edge_mut(e0)?.tolerance = 0.25;
        b.edge_mut(e1)?.curve = None;
        b.edgeuse_mut(eu)?.uv_trim_curve = None;
        b.vertex_mut(v1)?.point = Vec3::new(7.0, 7.0, 7.0);
        b.loop_mut(l1)?.edges.clear();
        b.shell_mut(shell)?.faces.reverse();
        b.set_geometry_owner_key(EntityRef::Face(f1), None);
        let surface = b.face_mut(f1)?.surface.take().unwrap();
        b.add_deleted_surface(surface);
        b.remove_edge_record(e0)?;
        b.remove_vertex_record(v0)?;
        b.remove_edgeuse_record(eu)?;
        b.remove_vertexuse_record(vu)?;
        b.remove_loopuse_record(lu)?;
        b.remove_loop_record(l0)?;
        b.remove_faceuse_record(fu)?;
        b.remove_face_record(f0)?;
        let w = b.add_vertex(Vec3::X)?;
        let made = b.add_edge(v1, w)?;
        b.edge_mut(made)?.tolerance = 0.5;
        b.remove_vertex_record(w)?;
        let shell = b.add_shell()?;
        let face = b.add_face(shell)?;
        b.set_geometry_owner_key(
            EntityRef::Face(face),
            Some(crate::topology::loopuse::notify_ref(EntityRef::Face(face))),
        );
        b.add_attribute(
            EntityRef::Face(f1),
            Attribute::long(10_041, 1, Behavior::Copy),
        )?;
        b.add_region_record(Region::default())?;
        b.region_mut(RegionId::from_index(0))?.is_void = 2;
        b.set_tolerance(0.125);
        b.set_editing_enabled(true);
        b.set_locked_bounding_box(Some(Extent3d::new()));
        b.set_key(ObjectKey(78));
        b.use_arena_naming()
    }

    #[test]
    fn a_refused_edit_of_any_kind_leaves_the_brep_as_it_came_in() {
        let mut b = block();
        let before = text(&b);
        let ids = b.vertices().slot_count();
        let mut kept = block();
        rewrite(&mut kept).unwrap();
        let after = text(&kept);
        assert_ne!(after, before);
        for _ in 0..2 {
            let (r, records) = b.with_undo_log(
                |b| {
                    rewrite(b)?;
                    assert_eq!(text(b), after);
                    Ok(())
                },
                |_| false,
            );
            r.unwrap();
            assert!(records > 0);
            assert_eq!(text(&b), before);
            // the ids of the records an edit made are free again
            assert_eq!(b.vertices().slot_count(), ids);
        }
        // a kept edit is the edit
        let (r, _) = b.with_undo_log(rewrite, Result::is_ok);
        r.unwrap();
        assert_eq!(text(&b), after);
        // an edit that panics is refused
        let mut b = block();
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = b.with_undo_log(
                |b| -> Result<()> {
                    rewrite(b)?;
                    panic!("mid edit")
                },
                |_| true,
            );
        }));
        assert!(panicked.is_err());
        assert_eq!(text(&b), before);
    }

    /// A live copy that shares the curves' arenas, whenever it was made, has the next write to
    /// one copy it. The curves the refused edit did not write keep their owners too.
    #[test]
    fn a_refused_edit_beside_a_sharing_copy_leaves_every_curves_owner() {
        let owners = |b: &Brep| {
            let edges = b.edges().iter().map(|(_, e)| e.curve.as_ref());
            let trims = b.edgeuses().iter().map(|(_, u)| u.uv_trim_curve.as_ref());
            edges
                .chain(trims)
                .map(|curve| curve.and_then(Curve::owner))
                .collect::<Vec<_>>()
        };
        let mut b = block();
        for e in b.edge_list().to_vec() {
            let owner = crate::topology::loopuse::notify_ref(EntityRef::Edge(e));
            let curve = b.edge_mut(e).unwrap().curve.as_mut().unwrap();
            let _ = curve.set_owner(Some(owner), None);
        }
        let before = owners(&b);
        assert!(before.iter().flatten().count() >= b.edge_list().len());
        for made in ["before the edit", "in the edit", "after its writes"] {
            let mut sharing = (made == "before the edit").then(|| b.clone_sharing_surface_caches());
            let (r, _) = b.with_undo_log(
                |b| {
                    if made == "in the edit" {
                        sharing = Some(b.clone_sharing_surface_caches());
                    }
                    let e = b.edge_list()[0];
                    let eu = b.edge(e)?.edgeuses[0];
                    b.edge_mut(e)?.tolerance = 0.25;
                    b.edgeuse_mut(eu)?.uv_trim_curve = None;
                    if made == "after its writes" {
                        sharing = Some(b.clone_sharing_surface_caches());
                    }
                    Ok(())
                },
                |_| false,
            );
            r.unwrap();
            assert_eq!(owners(&b), before, "a copy made {made}");
            assert!(sharing.is_some());
        }
    }

    /// An edit inside another one's log takes a copy, and the log goes on through it, kept
    /// or put back, so the outer refusal still finds every record as it was.
    #[test]
    fn a_log_goes_on_through_the_rollbacks_inside_it() {
        let mut b = block();
        let before = text(&b);
        let (r, _) = b.with_undo_log(
            |b| {
                let v = b.vertex_list()[2];
                b.vertex_mut(v)?.tolerance = 0.5;
                let here = text(b);
                b.with_undo_log(rewrite, |_| false).0?;
                assert_eq!(text(b), here);
                b.with_rollback(rewrite, |_| false)?;
                assert_eq!(text(b), here);
                b.with_rollback_untouched(rewrite, |_| false)?;
                assert_eq!(text(b), here);
                b.with_rollback_untouched(rewrite, |_| true)?;
                assert_ne!(text(b), here);
                Ok(())
            },
            |_| false,
        );
        r.unwrap();
        assert_eq!(text(&b), before);
    }

    /// The log copies the records written, once each, whatever the number of the others.
    #[test]
    fn a_log_keeps_the_records_written_and_no_other() {
        let mut b = block();
        let (e, v) = (b.edge_list()[0], b.vertex_list()[0]);
        let (r, records) = b.with_undo_log(
            |b| {
                for i in 0..5 {
                    b.edge_mut(e)?.tolerance = f64::from(i);
                    b.vertex_mut(v)?.tolerance = f64::from(i);
                }
                b.add_vertex(Vec3::X)
            },
            |_| false,
        );
        r.unwrap();
        assert_eq!(records, 2);
        assert!(b.record_count() > 50);
    }

    /// Putting a record back is a write to it: what was read of it inside the edit is not
    /// taken for what it holds afterwards. A record the edit did not write keeps its number,
    /// also where the log copies a shared arena before the first write.
    #[test]
    fn a_record_put_back_counts_as_written() {
        let mut b = block();
        let (e, other) = (b.edge_list()[0], b.edge_list()[1]);
        let before = b.edges().write_count();
        let sharing = b.clone_sharing_surface_caches();
        let mut inside = 0;
        let (r, _) = b.with_undo_log(
            |b| {
                b.edge_mut(e)?.tolerance = 0.25;
                inside = b.edges().write_count();
                assert!(b.edges().unwritten_since(e, inside));
                assert!(b.edges().unwritten_since(other, before));
                Ok(())
            },
            |_| false,
        );
        r.unwrap();
        assert!(!b.edges().unwritten_since(e, inside));
        assert!(b.edges().unwritten_since(other, before));
        assert!(sharing.edges().unwritten_since(e, before));
    }
}
