//! Original-face selection using the session's actual topology marks.

use super::{invalid, FilletBody, FilletObject, FilletSession, SessionObjects};
use crate::blend::fillet_executive::p3::{
    FilletExecutive, OriginalSurfaceDeletionAccess, OriginalSurfaceTrimAccess,
};
use crate::blend::fillet_geom::p1::FilletErrorType;
use crate::blend::fillet_geom::p6::{
    TrimOriginalBody, TrimOriginalSurfacesEnv, TrimOriginalSurfacesMarks,
};
use crate::error::blend::BlendFailure;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::context::{MarkLock, MarkType, ALL_MARKS};
use crate::kernel::Kernel;
use crate::topology::{
    brep::{
        p1,
        p3::{seed_records, topology_ref},
    },
    topology_traverser::Entity,
    FaceId,
};

/// `SmFilletGeom::TrimOriginalSurfaces`'s leaking-trim refusal (smlib d657afa).
const OP_TRIM_LEAK: &str = "blend::fillet_geom::trim_original_surfaces";

/// Face selections before the subsequent native deletion and merge operations.
#[derive(Debug, Default)]
pub struct OriginalSurfaceSelection {
    /// Intermediate faces selected for retention, in discovery order.
    pub kept: Vec<FaceId>,
    /// Target faces selected for deletion, in discovery order.
    pub deleted: Vec<FaceId>,
}

/// Body-qualified face lists retained across selection and deletion failures.
#[derive(Debug, Default)]
pub struct OriginalSurfaceDeletion {
    /// Selected intermediate faces; actual handles may be invalidated by later edits.
    pub kept: Vec<FilletObject>,
    /// Target faces first, then unkept intermediate faces in owning traversal order.
    /// Deleted handles remain diagnostic identities and must not be dereferenced.
    pub deleted: Vec<FilletObject>,
}

struct DeleteAccess<'a, 'target>(&'a mut SessionObjects<'target>);
impl OriginalSurfaceDeletionAccess<FilletObject> for DeleteAccess<'_, '_> {
    fn original_managed_faces(&self, body: FilletObject) -> Result<Vec<FilletObject>> {
        if body != FilletObject::IntermediateBrep {
            return Err(invalid(
                "deletion fillet body is not the actual intermediate",
            ));
        }
        let body = self
            .0
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        Ok(p1::faces(body, None)?
            .into_iter()
            .map(|face| FilletObject::IntermediateTopology(EntityRef::Face(face)))
            .collect())
    }
    fn original_delete_faces(
        &mut self,
        k: &mut Kernel,
        intersector: &mut crate::boolean::topology_intersector::p1::TopologyIntersector<
            FilletObject,
        >,
        faces: &[FilletObject],
    ) -> Result<()> {
        crate::geom::context::Context::with_notification_context(k, |k, context| {
            let intermediate = self
                .0
                .intermediate
                .as_mut()
                .ok_or_else(|| invalid("intermediate body is not allocated"))?;
            let mut geometry = super::insertion::geometry::InsertionGeometry::new(
                self.0.target,
                &mut self.0.pseudo,
                intermediate,
            )?
            .with_notifications(
                &mut self.0.insertion_curves,
                super::insertion::geometry::InsertionNotifications {
                    records: &mut self.0.notification_records,
                    attributes: &mut self.0.attributes,
                    context,
                },
            )?;
            intersector.delete_faces(k, &mut geometry, faces, None)
        })?
    }
}

struct TrimMarks<'a> {
    records: &'a mut crate::topology::topology::NotifyRecords,
    fillet_serial: u64,
    target_serial: u64,
}
impl TrimMarks<'_> {
    fn key(&self, body: TrimOriginalBody, entity: Entity) -> crate::geom::attribute::ObjectKey {
        let entity = match entity {
            Entity::Face(id) => EntityRef::Face(id),
            Entity::Edge(id) => EntityRef::Edge(id),
            Entity::Vertex(id) => EntityRef::Vertex(id),
            Entity::Faceuse(id) => EntityRef::Faceuse(id),
            Entity::Vertexuse(id) => EntityRef::Vertexuse(id),
            Entity::Shell(id) => EntityRef::Shell(id),
        };
        topology_ref(
            match body {
                TrimOriginalBody::Fillet => self.fillet_serial,
                TrimOriginalBody::Target => self.target_serial,
            },
            entity,
        )
        .key
    }
}
impl TrimOriginalSurfacesMarks for TrimMarks<'_> {
    fn is_marked(
        &self,
        k: &Kernel,
        body: TrimOriginalBody,
        entity: Entity,
        mark: MarkType,
    ) -> bool {
        self.records
            .get(&self.key(body, entity))
            .is_some_and(|topology| topology.is_marked(&k.context, mark))
    }
    fn mark(&mut self, k: &Kernel, body: TrimOriginalBody, entity: Entity, mark: MarkType) {
        let key = self.key(body, entity);
        self.records.or_default(key).mark(Some(&k.context), mark);
    }
}

struct TrimAccess<'a, 'target> {
    objects: &'a mut SessionObjects<'target>,
    locks: &'a [MarkLock],
    fillet_serial: u64,
}
impl OriginalSurfaceTrimAccess<FilletObject, FaceId> for TrimAccess<'_, '_> {
    fn original_trim_geometries(&self, solver: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("trim solver is not an actual solver"));
        };
        Ok(self
            .objects
            .solver(id)?
            .base()
            .fillet_geoms()
            .into_iter()
            .map(FilletObject::Geometry)
            .collect())
    }
    fn original_trim_geometry(
        &mut self,
        k: &mut Kernel,
        geom: FilletObject,
        kept: &mut Vec<FaceId>,
        deleted: &mut Vec<FaceId>,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Geometry(geom) = geom else {
            return Err(invalid("trim geometry is not actual geometry"));
        };
        let id = self
            .objects
            .pseudo
            .geom(geom)?
            .fillet_solver()
            .ok_or_else(|| invalid("trim geometry has no actual solver"))?;
        let solver = self
            .objects
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("trim solver is not live"))?
            .base();
        let fillet = self
            .objects
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let mate =
            |edge| match executive
                .intersector
                .brep_mate(Some(FilletObject::IntermediateTopology(EntityRef::Edge(
                    edge,
                )))) {
                Some(FilletObject::Topology(FilletBody::Target, EntityRef::Edge(edge))) => {
                    Some(edge)
                }
                _ => None,
            };
        let key = |edge| topology_ref(self.fillet_serial, EntityRef::Edge(edge));
        let env = TrimOriginalSurfacesEnv {
            brep_mate: &mate,
            fillet_edge_key: &key,
            target_context: Some(0),
        };
        let mut marks = TrimMarks {
            records: &mut self.objects.notification_records,
            fillet_serial: self.fillet_serial,
            target_serial: self.objects.target_serial,
        };
        let leaked = self.objects.pseudo.trim_original_surfaces_with_solver(
            k,
            geom,
            fillet,
            self.objects.target,
            &mut marks,
            kept,
            deleted,
            self.locks,
            &env,
            id,
            solver,
        )?;
        // SolidCraft change (smlib d657afa): faces that
        // 'leaked' outside the fillet's boundaries are an error. The trim used to be
        // dropped then, and the fillet's faces merged into the body left whole.
        if leaked {
            executive.error.note_error(
                FilletErrorType::BadMerge,
                Some(
                    "Fillet Error: the faces a fillet's rails enclose on the body reach past its rails (the trim leaks)",
                ),
            );
            return Err(SolidError::blend(
                OP_TRIM_LEAK,
                BlendFailure::TrimLoopDoesNotSeparate,
            ));
        }
        Ok(())
    }
}

impl FilletSession<'_> {
    /// Select original faces using actual common-mate marks and retained solvers.
    /// This component ends its mark scope before returning; it does not delete faces
    /// or complete native trimming and merging.
    ///
    /// # Errors
    /// Missing actual body/context authority or the first selection failure.
    /// Both bodies must have identities issued by this same kernel context;
    /// a distinct target context needs the native second-lock capability.
    /// Previously written topology marks remain; locks and editing are restored.
    pub fn select_original_fillet_surfaces(
        &mut self,
        k: &mut Kernel,
        selection: &mut OriginalSurfaceSelection,
    ) -> Result<()> {
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let result = self.with_original_trim_marks(k, |session, k, locks, serial| {
            session.executive.select_original_surfaces(
                k,
                &mut TrimAccess {
                    objects: &mut session.objects,
                    locks,
                    fillet_serial: serial,
                },
                &mut selection.kept,
                &mut selection.deleted,
            )
        });
        self.objects.target.set_editing_enabled(editing);
        result
    }

    /// Select and delete original faces under the same actual mark lock.
    /// The output is replaced by this attempt's body-qualified partial lists.
    /// Stops before native attribute tagging and merging.
    ///
    /// # Errors
    /// Original selection/deletion errors, retaining completed list and store mutations.
    /// Locks and target editing are restored on every returned result.
    pub fn trim_and_delete_original_fillet_faces(
        &mut self,
        k: &mut Kernel,
        output: &mut OriginalSurfaceDeletion,
    ) -> Result<()> {
        *output = OriginalSurfaceDeletion::default();
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let result = self.with_original_trim_marks(k, |session, k, locks, serial| {
            session.select_and_delete_with_marks(k, locks, serial, output)
        });
        self.objects.target.set_editing_enabled(editing);
        result
    }

    pub(super) fn select_and_delete_with_marks(
        &mut self,
        k: &mut Kernel,
        locks: &[MarkLock],
        serial: u64,
        output: &mut OriginalSurfaceDeletion,
    ) -> Result<()> {
        self.mark_multi_face_trim_edges(k, locks, serial)?;
        let mut selection = OriginalSurfaceSelection::default();
        let selected = self.executive.select_original_surfaces(
            k,
            &mut TrimAccess {
                objects: &mut self.objects,
                locks,
                fillet_serial: serial,
            },
            &mut selection.kept,
            &mut selection.deleted,
        );
        let selected_deleted = selection.deleted.clone();
        let selected_kept = selection.kept.clone();
        output.kept = selection
            .kept
            .into_iter()
            .map(|face| FilletObject::IntermediateTopology(EntityRef::Face(face)))
            .collect();
        output.deleted = selection
            .deleted
            .into_iter()
            .map(|face| FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)))
            .collect();
        selected?;
        if self.deleted_faces_detach_boss(k, &selected_kept, &selected_deleted)? {
            self.executive.error.code = FilletErrorType::NoRoom as i32;
            self.executive.error.comment =
                "Fillet Error: the blend cuts underneath a protruding feature on a trimmed face \
                 and would detach it from the part"
                    .into();
            self.executive.error.no_room = Some(crate::error::blend::NoRoomReason::CutsThePart);
            self.executive.error.no_room_without_site = true;
            return Err(SolidError::blend(
                OP_TRIM_LEAK,
                BlendFailure::NoRoom(crate::error::blend::NoRoomReason::CutsThePart),
            ));
        }
        // An End whose sides do not lie on the same extended face builds a free cap
        // bounded by its end rib and side edges. Its own trimmed face is part of the
        // blend even when the strip and the cap still have separate uses of the rib.
        // In that case walking from the strip's rails cannot reach the cap before
        // the final stitch. Faces on extended supports still need the usual trim.
        let fillet = self
            .objects
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        for corner in &self.objects.corners {
            if corner.extended_surface_patch
                || !corner
                    .blend
                    .is_some_and(crate::blend::blend_corner::BlendCorner::is_end)
            {
                continue;
            }
            for &face in &corner.surface_faces {
                let patch = FilletObject::IntermediateTopology(EntityRef::Face(face));
                if fillet.face(face).is_ok() && !output.kept.contains(&patch) {
                    output.kept.push(patch);
                }
            }
        }
        self.executive.delete_original_surface_faces(
            k,
            &mut DeleteAccess(&mut self.objects),
            FilletObject::IntermediateBrep,
            &output.kept,
            &mut output.deleted,
        )
    }

    /// Checks whether deleting `deleted` from `self.objects.target` would silently discard a
    /// protruding feature (such as a boss standing on a trimmed end cap, #33638) that the
    /// blend cuts underneath rather than intersecting.
    fn deleted_faces_detach_boss(
        &mut self,
        k: &mut Kernel,
        kept: &[FaceId],
        deleted: &[FaceId],
    ) -> Result<bool> {
        use crate::blend::fillet_solver::p5::is_concave_edge;
        use crate::geom::extent3d::Extent3d;
        use crate::topology::edgeuse::p1 as eu1;
        use crate::topology::{edge, face, loopuse, EdgeId};
        use std::collections::BTreeSet;

        if deleted.is_empty() {
            return Ok(false);
        }

        let mut blended_edges: Vec<EdgeId> = Vec::new();
        let mut support_faces: BTreeSet<FaceId> = BTreeSet::new();
        for &solver in &self.executive.solvers {
            let FilletObject::Solver(id) = solver else {
                continue;
            };
            let base = self.objects.solver(id)?.base();
            if let Some(eu) = base.edgeuse(0)? {
                if let Some(e) = eu1::edge(self.objects.target, eu)? {
                    if !blended_edges.contains(&e) {
                        blended_edges.push(e);
                    }
                }
            }
            for &g in &base.fillet_geoms {
                let geom = self.objects.pseudo.geom(g)?;
                for ii in 0..2 {
                    let Some(rail) = geom.rail(ii) else {
                        continue;
                    };
                    let rec = self.objects.pseudo.fillet_edge(rail)?;
                    if let Some(f) = rec.original_face() {
                        support_faces.insert(f);
                    }
                    for &sf in rec.split_faces() {
                        support_faces.insert(sf);
                    }
                }
            }
        }

        let deleted_set: BTreeSet<FaceId> = deleted.iter().copied().collect();
        // Edges separating the deleted region from the surviving body (or open lamina edges).
        let mut boundary_edges: BTreeSet<EdgeId> = BTreeSet::new();
        for &f in deleted {
            for e in face::p4::edges(self.objects.target, f, None, false, None)? {
                let adj = edge::faces(self.objects.target, e, None)?;
                if adj.len() < 2 || adj.iter().any(|nb| !deleted_set.contains(nb)) {
                    boundary_edges.insert(e);
                }
            }
        }

        let body_tol = self.objects.target.tolerance();
        let sheet_tol = self
            .objects
            .intermediate
            .as_ref()
            .map_or(body_tol, crate::topology::Brep::tolerance);
        let reach_tol = 10.0 * body_tol.max(sheet_tol);

        // 1. Check untouched inner loops on deleted faces: a boss standing on a trimmed-away
        //    corner (even on a slanted or curved face, or with a filleted base) attaches via
        //    an inner loop wholly inside `deleted` whose rim is concave or whose attached faces
        //    protrude strictly on the outward-normal side of the planar face.
        for &f in deleted {
            k.check_cancelled(OP_TRIM_LEAK)?;
            let loops = face::p2::loops(self.objects.target, f, false, None)?;
            for l in loops {
                if loopuse::is_outer_loop(self.objects.target, l)? {
                    continue;
                }
                let rim: Vec<EdgeId> = loopuse::loop_edges(self.objects.target, l)?
                    .into_iter()
                    .flatten()
                    .collect();
                if rim.is_empty()
                    || rim
                        .iter()
                        .any(|e| boundary_edges.contains(e) || blended_edges.contains(e))
                {
                    continue;
                }
                for &e in &rim {
                    if is_concave_edge(k, self.objects.target, e)? {
                        return Ok(true);
                    }
                }
                // Also catch bosses with smooth/filleted bases on a planar face `f`:
                // their attached faces inside `deleted` protrude past `f` along `f`'s
                // outward normal, unlike a blind pocket sunk into the removed corner.
                if let Some((origin, outward_n)) =
                    planar_face_outward_normal(k, self.objects.target, f)?
                {
                    let mut front = Vec::new();
                    let mut visited = BTreeSet::new();
                    visited.insert(f);
                    for &e in &rim {
                        for nb in edge::faces(self.objects.target, e, None)? {
                            if deleted_set.contains(&nb) && visited.insert(nb) {
                                front.push(nb);
                            }
                        }
                    }
                    let mut protrusion_tol = body_tol;
                    if let Ok(fd) = self.objects.target.face(f) {
                        protrusion_tol = protrusion_tol.max(fd.tolerance);
                    }
                    while let Some(cur) = front.pop() {
                        k.check_cancelled(OP_TRIM_LEAK)?;
                        for v in face::p4::vertices(self.objects.target, cur, None, false, None)? {
                            let vert = self.objects.target.vertex(v)?;
                            let vtol = protrusion_tol.max(vert.tolerance);
                            if (vert.point - origin).dot(outward_n) > 2.0 * vtol {
                                return Ok(true);
                            }
                        }
                        for ce in face::p4::edges(self.objects.target, cur, None, false, None)? {
                            if rim.contains(&ce) || boundary_edges.contains(&ce) {
                                continue;
                            }
                            for nb in edge::faces(self.objects.target, ce, None)? {
                                if deleted_set.contains(&nb) && visited.insert(nb) {
                                    front.push(nb);
                                }
                            }
                        }
                    }
                }
            }
        }

        // 2. Check non-cut deleted faces (such as a boss flush with a side wall, attached via
        //    an outer loop rather than an inner loop) whose exact edge bounding box extends
        //    past the union of the kept blend sheet and blended edges (same invariant as
        //    `trim_at_creases::takes_off_past_the_sheet`).
        let mut reach = Extent3d::new();
        for &e in &blended_edges {
            if let Some(c) = edge::curve(self.objects.target, e)? {
                let ivl = edge::interval(self.objects.target, e)?;
                reach = reach.union(&c.calculate_tight_bounding_box(k, &ivl)?);
            }
        }
        if let Some(sheet) = self.objects.intermediate.as_ref() {
            for &kf in kept {
                if sheet.face(kf).is_err() {
                    continue;
                }
                for e in face::p4::edges(sheet, kf, None, false, None)? {
                    if let Some(c) = edge::curve(sheet, e)? {
                        let ivl = edge::interval(sheet, e)?;
                        reach = reach.union(&c.calculate_tight_bounding_box(k, &ivl)?);
                    }
                }
            }
        }
        if reach.is_defined() {
            for &f in deleted {
                if support_faces.contains(&f) {
                    continue;
                }
                let f_edges = face::p4::edges(self.objects.target, f, None, false, None)?;
                if f_edges
                    .iter()
                    .any(|e| boundary_edges.contains(e) || blended_edges.contains(e))
                {
                    continue;
                }
                for &e in &f_edges {
                    if let Some(c) = edge::curve(self.objects.target, e)? {
                        let ivl = edge::interval(self.objects.target, e)?;
                        let ebox = c.calculate_tight_bounding_box(k, &ivl)?;
                        if ebox.is_defined()
                            && (!reach.contains_point(ebox.min(), reach_tol)
                                || !reach.contains_point(ebox.max(), reach_tol))
                        {
                            return Ok(true);
                        }
                    }
                }
            }
        }

        Ok(false)
    }

    /// `DoSurfaceFilleting`'s trimming (`SmFilletExecutive.cpp` 3875-3960): under the
    /// same common-mate marks, each geometry's `TrimOriginalSurfaces`, then
    /// `GetTopologyIntersector().DeleteFaces(sDelFaces)` of the selected original faces
    /// only (unlike `DoFilleting`, unkept fillet faces are not added).
    ///
    /// # Errors
    /// The first selection or deletion error; locks are released on every result.
    pub(super) fn trim_original_surfaces_for_surface_filleting(
        &mut self,
        k: &mut Kernel,
    ) -> Result<()> {
        self.with_original_trim_marks(k, |session, k, locks, serial| {
            let mut kept = Vec::new();
            let mut deleted = Vec::new();
            session.executive.select_original_surfaces(
                k,
                &mut TrimAccess {
                    objects: &mut session.objects,
                    locks,
                    fillet_serial: serial,
                },
                &mut kept,
                &mut deleted,
            )?;
            let deleted: Vec<_> = deleted
                .into_iter()
                .map(|face| FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)))
                .collect();
            DeleteAccess(&mut session.objects).original_delete_faces(
                k,
                &mut session.executive.intersector,
                &deleted,
            )
        })
    }

    // The lock scope can also enclose later native trim continuation without
    // advancing marks or copying the authoritative record map between components.
    pub(super) fn with_original_trim_marks<T>(
        &mut self,
        k: &mut Kernel,
        body: impl FnOnce(&mut Self, &mut Kernel, &[MarkLock], u64) -> Result<T>,
    ) -> Result<T> {
        let fillet = self
            .objects
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let serial = k
            .context
            .issued_brep_serial(fillet.notify_identity_slot())
            .ok_or_else(|| invalid("intermediate body belongs to another context"))?;
        let target_serial = k
            .context
            .issued_brep_serial(self.objects.target.notify_identity_slot())
            .ok_or_else(|| invalid("target body belongs to another context"))?;
        if target_serial != self.objects.target_serial || serial == target_serial {
            return Err(invalid("trim body identity is not authoritative"));
        }
        seed_records(&mut self.objects.notification_records, fillet, &|entity| {
            topology_ref(serial, entity)
        });
        seed_records(
            &mut self.objects.notification_records,
            self.objects.target,
            &|entity| topology_ref(target_serial, entity),
        );
        let mut lock = MarkLock::new(std::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
        let result = (|| {
            self.mark_common_trim_topology(k, serial, lock.mark_type())?;
            body(self, k, std::slice::from_ref(&lock), serial)
        })();
        let released = lock.release(std::slice::from_mut(&mut k.context));
        match result {
            Err(error) => Err(error),
            Ok(value) => released.map(|()| value),
        }
    }

    /// SolidCraft change (smlib d657afa, `DoFilletingSteps`): an edge of the body with more than two faces
    /// (where two lumps of the body touch along a line, as a bore's wall touching the
    /// bottom face) bounds the material a blend takes off on one side of it, so it is
    /// marked with the common edges before the trims: the faces beyond it are not the
    /// blend's. Unmarked, `TrimOriginalSurfaces` collected across it into the whole
    /// body (tangency-labs/solidcore#453).
    fn mark_multi_face_trim_edges(
        &mut self,
        k: &Kernel,
        locks: &[MarkLock],
        serial: u64,
    ) -> Result<()> {
        let mark = locks
            .first()
            .ok_or_else(|| invalid("no mark lock for the trim"))?
            .mark_type();
        let mut marks = TrimMarks {
            records: &mut self.objects.notification_records,
            fillet_serial: serial,
            target_serial: self.objects.target_serial,
        };
        for edge in p1::edges(self.objects.target, None)? {
            if crate::topology::edge::faces(self.objects.target, edge, None)?.len() > 2 {
                marks.mark(k, TrimOriginalBody::Target, Entity::Edge(edge), mark);
            }
        }
        Ok(())
    }

    fn mark_common_trim_topology(&mut self, k: &Kernel, serial: u64, mark: MarkType) -> Result<()> {
        let fillet = self
            .objects
            .intermediate
            .as_ref()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        let mut marks = TrimMarks {
            records: &mut self.objects.notification_records,
            fillet_serial: serial,
            target_serial: self.objects.target_serial,
        };
        for vertex in p1::vertices(self.objects.target, None)? {
            if let Some(mate) = self
                .executive
                .intersector
                .other_mate(Some(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Vertex(vertex),
                )))
            {
                let FilletObject::IntermediateTopology(EntityRef::Vertex(other)) = mate else {
                    return Err(invalid(
                        "common vertex mate is not actual intermediate topology",
                    ));
                };
                fillet.vertex(other)?;
                marks.mark(k, TrimOriginalBody::Fillet, Entity::Vertex(other), mark);
                marks.mark(k, TrimOriginalBody::Target, Entity::Vertex(vertex), mark);
            }
        }
        for edge in p1::edges(self.objects.target, None)? {
            if let Some(mate) = self
                .executive
                .intersector
                .other_mate(Some(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Edge(edge),
                )))
            {
                let FilletObject::IntermediateTopology(EntityRef::Edge(other)) = mate else {
                    return Err(invalid(
                        "common edge mate is not actual intermediate topology",
                    ));
                };
                fillet.edge(other)?;
                marks.mark(k, TrimOriginalBody::Target, Entity::Edge(edge), mark);
                marks.mark(k, TrimOriginalBody::Fillet, Entity::Edge(other), mark);
            }
        }
        Ok(())
    }
}

/// Returns `(origin, outward_normal)` for a planar face `f` bounding a solid region
/// (`outward_normal` pointing into the void/air region), or `Ok(None)` if `f` is non-planar
/// or has no distinct void/material orientation.
fn planar_face_outward_normal(
    k: &Kernel,
    target: &crate::topology::Brep,
    f: FaceId,
) -> Result<Option<(crate::math::Point3, crate::math::Vec3)>> {
    use crate::blend::fillet_cliff_overflow::plane_of;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::{face, shell};

    let Some(surf) = face::p2::surface(target, f)? else {
        return Ok(None);
    };
    let Some(frame) = plane_of(k, surf)? else {
        return Ok(None);
    };
    let Some(up_fu) = target.face(f)?.faceuse else {
        return Ok(None);
    };
    let fu = target.faceuse(up_fu)?;
    let Some(sh) = fu.shell else {
        return Ok(None);
    };
    let Some(reg) = shell::shell_region(target, sh)? else {
        return Ok(None);
    };
    let up_is_void = target.region(reg)?.is_void() != 0;
    let same_dir = fu.orientation == OrientType::Same;
    let outward = if same_dir == up_is_void {
        frame.z
    } else {
        -frame.z
    };
    Ok(Some((frame.origin, outward)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;

    #[test]
    fn planar_face_outward_normal_points_out_of_all_six_box_faces() {
        let mut k = Kernel::default();
        let target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            10.,
            20.,
            30.,
        )
        .unwrap();
        let center = Point3::new(5., 10., 15.);
        let faces = p1::faces(&target, None).unwrap();
        assert_eq!(faces.len(), 6);
        for f in faces {
            let (origin, outward) = planar_face_outward_normal(&k, &target, f)
                .unwrap()
                .expect("box face is planar");
            assert!(
                (origin - center).dot(outward) > 1.0,
                "face {f:?} outward normal {outward:?} should point away from box center"
            );
        }
    }

    #[test]
    fn chamfer_under_boss_is_refused_with_cuts_the_part() {
        let mut k = Kernel::default();
        let block = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            20.0,
            20.0,
            10.0,
        )
        .unwrap();
        let boss = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.5, 0.5, 10.0),
            1.0,
            1.0,
            5.0,
        )
        .unwrap();
        let mut b = crate::boolean::api_brep::boolean_union(&mut k, block, boss).unwrap();
        let mut target_edge = None;
        for e in p1::edges(&b, None).unwrap() {
            let c = crate::topology::edge::curve(&b, e).unwrap().unwrap();
            let ivl = crate::topology::edge::interval(&b, e).unwrap();
            let mid = c.evaluate_point(&k, ivl.evaluate(0.5)).unwrap();
            if mid.distance(Point3::new(0.0, 0.0, 5.0)) < 1e-3 {
                target_edge = Some(e);
            }
        }
        let e = target_edge.unwrap();
        let err =
            crate::blend::fillet_executive::api::fillet_edges(&mut k, &mut b, &[e], 5.0, 0, 0, 0.5)
                .expect_err("chamfer undercutting boss must be refused");
        assert_eq!(err.kind(), crate::error::ErrorKind::CutsThePart);
        assert_eq!(p1::num_faces(&b), 11, "refused chamfer keeps original body");
    }

    #[test]
    fn actual_box_selection_uses_retained_mates_and_releases_marks() {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            10.,
            20.,
            30.,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        session
            .with_filleting_context(&mut k, |session, k| {
                session.create_fillet_brep(k, None)?;
                session.shrink_fillet_faces(k)?;
                session.insert_fillet_intersection_topology(k)?;
                let editing = session.target().editing_enabled();
                let mut selected = OriginalSurfaceSelection::default();
                session.select_original_fillet_surfaces(k, &mut selected)?;
                assert_eq!(session.target().editing_enabled(), editing);
                let fillet_faces = p1::faces(session.intermediate_brep().unwrap(), None)?;
                let target_faces = p1::faces(session.target(), None)?;
                let kept_labels: Vec<_> = selected
                    .kept
                    .iter()
                    .map(|face| {
                        fillet_faces
                            .iter()
                            .position(|candidate| candidate == face)
                            .unwrap()
                    })
                    .collect();
                let deleted_labels: Vec<_> = selected
                    .deleted
                    .iter()
                    .map(|face| {
                        target_faces
                            .iter()
                            .position(|candidate| candidate == face)
                            .unwrap()
                    })
                    .collect();
                // Native same-input owning traversal, not raw arena indices.
                assert_eq!(kept_labels, [0]);
                assert_eq!(deleted_labels, [3, 4, 7, 5]);
                for face in &selected.kept {
                    session.intermediate_brep().unwrap().face(*face)?;
                }
                for face in &selected.deleted {
                    session.target().face(*face)?;
                }
                for mark in [MarkType::Mark, MarkType::Mark2, MarkType::Mark3] {
                    assert!(!k.context.is_mark_locked(mark));
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn scoped_error_retains_body_qualified_marks_and_unlocks() {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        let mut fillet = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(2., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        crate::topology::brep::p3::notify_serial(&mut k.context, &mut fillet).unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session.objects.intermediate = Some(fillet);
        let target_face = session.objects.target.faces().ids().next().unwrap();
        let existing_key =
            topology_ref(session.objects.target_serial, EntityRef::Face(target_face)).key;
        let existing = session
            .objects
            .notification_records
            .or_default(existing_key);
        existing.set_user_index1(73);
        existing.mark(Some(&k.context), MarkType::Mark2);
        let prior_mark = existing.get_mark(MarkType::Mark2);
        let mut captured = None;
        let result: Result<()> =
            session.with_original_trim_marks(&mut k, |session, k, locks, serial| {
                let mark = locks[0].mark_type();
                assert!(k.context.is_mark_locked(mark));
                let face = session.objects.target.faces().ids().next().unwrap();
                session.objects.intermediate.as_ref().unwrap().face(face)?;
                let mut marks = TrimMarks {
                    records: &mut session.objects.notification_records,
                    fillet_serial: serial,
                    target_serial: session.objects.target_serial,
                };
                marks.mark(k, TrimOriginalBody::Fillet, Entity::Face(face), mark);
                assert!(!marks.is_marked(k, TrimOriginalBody::Target, Entity::Face(face), mark));
                captured = Some((
                    marks.key(TrimOriginalBody::Fillet, Entity::Face(face)),
                    mark,
                ));
                Err(invalid("defined continuation failure"))
            });
        assert!(result.is_err());
        let (key, mark) = captured.unwrap();
        assert!(!k.context.is_mark_locked(mark));
        assert!(session.objects.notification_records[&key].is_marked(&k.context, mark));
        let retained = &session.objects.notification_records[&existing_key];
        assert_eq!(retained.user_index1(), 73);
        assert_eq!(retained.get_mark(MarkType::Mark2), prior_mark);
    }
    #[test]
    fn foreign_context_rejects_before_lock_or_mark_mutation() {
        let mut k = Kernel::default();
        let mut foreign = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        let mut fillet = crate::primitive::api_primitives::create_box(
            &mut foreign,
            Point3::new(2., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        crate::topology::brep::p3::notify_serial(&mut foreign.context, &mut fillet).unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session.objects.intermediate = Some(fillet);
        let count = session.objects.notification_records.len();
        let editing = session.target().editing_enabled();
        let mut selected = OriginalSurfaceSelection::default();
        assert!(session
            .select_original_fillet_surfaces(&mut k, &mut selected)
            .is_err());
        assert_eq!(session.objects.notification_records.len(), count);
        assert_eq!(session.target().editing_enabled(), editing);
        assert!(selected.kept.is_empty() && selected.deleted.is_empty());
        for mark in [MarkType::Mark, MarkType::Mark2, MarkType::Mark3] {
            assert!(!k.context.is_mark_locked(mark));
        }
    }
    #[test]
    fn qualified_deletion_list_keeps_equal_face_ids_and_error_prefix() {
        use crate::topology::Brep;
        struct RefuseDeletion<'a> {
            managed: &'a Brep,
            mark: MarkType,
        }
        impl OriginalSurfaceDeletionAccess<FilletObject> for RefuseDeletion<'_> {
            fn original_managed_faces(&self, body: FilletObject) -> Result<Vec<FilletObject>> {
                assert_eq!(body, FilletObject::IntermediateBrep);
                Ok(p1::faces(self.managed, None)?
                    .into_iter()
                    .map(|face| FilletObject::IntermediateTopology(EntityRef::Face(face)))
                    .collect())
            }
            fn original_delete_faces(
                &mut self,
                k: &mut Kernel,
                _: &mut crate::boolean::topology_intersector::p1::TopologyIntersector<FilletObject>,
                _: &[FilletObject],
            ) -> Result<()> {
                assert!(k.context.is_mark_locked(self.mark));
                Err(invalid("defined deletion callback refusal"))
            }
        }
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        let mut managed = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(2., 0., 0.),
            1.,
            1.,
            1.,
        )
        .unwrap();
        crate::topology::brep::p3::notify_serial(&mut k.context, &mut managed).unwrap();
        let target_face = p1::faces(&target, None).unwrap()[0];
        let managed_faces = p1::faces(&managed, None).unwrap();
        assert_eq!(target_face, managed_faces[0]);
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session.objects.intermediate = Some(managed);
        let kept: Vec<_> = managed_faces
            .iter()
            .skip(1)
            .map(|face| FilletObject::IntermediateTopology(EntityRef::Face(*face)))
            .collect();
        let original = FilletObject::Topology(FilletBody::Target, EntityRef::Face(target_face));
        let other = FilletObject::IntermediateTopology(EntityRef::Face(managed_faces[0]));
        let mut deleted = vec![original];
        let mut mark = None;
        let result = session.with_original_trim_marks(&mut k, |session, k, locks, _| {
            let actual_mark = locks[0].mark_type();
            mark = Some(actual_mark);
            session.executive.delete_original_surface_faces(
                k,
                &mut RefuseDeletion {
                    managed: session.objects.intermediate.as_ref().unwrap(),
                    mark: actual_mark,
                },
                FilletObject::IntermediateBrep,
                &kept,
                &mut deleted,
            )
        });
        assert!(result.is_err());
        assert_eq!(deleted, [original, other]);
        assert!(!k.context.is_mark_locked(mark.unwrap()));
        assert_eq!(p1::faces(session.target(), None).unwrap().len(), 6);
        assert_eq!(
            p1::faces(session.intermediate_brep().unwrap(), None)
                .unwrap()
                .len(),
            6
        );
    }
    #[test]
    fn actual_box_deletion_retains_issued_callbacks_and_releases_mark_scope() {
        use crate::geom::{
            context::NotifyCallback,
            object::{NotifyOperation, ObjectRef},
        };
        use std::sync::{Arc, Mutex};
        #[derive(Debug)]
        struct Capture(Arc<Mutex<Vec<ObjectRef>>>);
        impl NotifyCallback for Capture {
            fn execute(
                &mut self,
                _: NotifyOperation,
                caller: ObjectRef,
                one: Option<ObjectRef>,
                two: Option<ObjectRef>,
                three: Option<ObjectRef>,
            ) -> Result<()> {
                let mut calls = self.0.lock().unwrap();
                calls.push(caller);
                calls.extend([one, two, three].into_iter().flatten());
                Ok(())
            }
        }
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0., 0., 0.),
            10.,
            20.,
            30.,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let key = target.key();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut output = OriginalSurfaceDeletion::default();
        let expected =
            session.target_identity(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
        session
            .with_filleting_context(&mut k, |session, k| {
                session.create_fillet_brep(k, None)?;
                session.shrink_fillet_faces(k)?;
                session.insert_fillet_intersection_topology(k)?;
                let faces_before = p1::faces(session.target(), None)?;
                let editing = session.target().editing_enabled();
                let outer_epoch = k.context.current_mark(MarkType::Mark);
                let nested_epoch = k.context.current_mark(MarkType::Mark2);
                k.context
                    .set_user_notify_callback(Some(Box::new(Capture(Arc::clone(&calls)))));
                let result = session.trim_and_delete_original_fillet_faces(k, &mut output);
                assert_eq!(session.target().editing_enabled(), editing);
                result?;
                assert_eq!(output.kept.len(), 1);
                assert_eq!(output.deleted.len(), 4);
                for object in &output.deleted {
                    let FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)) = object
                    else {
                        panic!("unexpected deletion role");
                    };
                    assert!(faces_before.contains(face));
                    // The existing safe arena retains unlinked records; native
                    // body membership is the owning face list, not arena lookup.
                    assert!(!p1::faces(session.target(), None)?.contains(face));
                }
                assert_eq!(p1::vertices(session.target(), None)?.len(), 10);
                assert_eq!(p1::edges(session.target(), None)?.len(), 15);
                assert_eq!(p1::faces(session.target(), None)?.len(), 6);
                assert_eq!(k.context.current_mark(MarkType::Mark) - outer_epoch, 2);
                assert_eq!(k.context.current_mark(MarkType::Mark2) - nested_epoch, 28);
                assert!(!session.executive.intersector.topology_deleted);
                assert_eq!(
                    p1::faces(session.intermediate_brep().unwrap(), None)?.len(),
                    1
                );
                assert_eq!(session.target().key(), key);
                for mark in [MarkType::Mark, MarkType::Mark2, MarkType::Mark3] {
                    assert!(!k.context.is_mark_locked(mark));
                }
                Ok(())
            })
            .unwrap();
        let calls = calls.lock().unwrap();
        let bodies: Vec<_> = calls
            .iter()
            .filter(|object| object.type_code == expected.type_code)
            .collect();
        assert!(!bodies.is_empty());
        assert!(bodies.iter().all(|object| **object == expected));
        assert!(!k.context.doing_boolean());
    }
}
