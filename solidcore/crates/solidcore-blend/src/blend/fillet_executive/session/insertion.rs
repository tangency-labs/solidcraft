//! Actual executive stores lent to intersection insertion. No second intersector,
//! solver table or attribute store is constructed here.

mod corner;
pub mod curves;
pub mod geometry;
mod live;

use super::{
    invalid, Attribute, AttributeHandle, AttributeStore, Behavior, Brep, EdgeId, EntityRef,
    ErrorInfo, FaceId, FilletBody, FilletBrep, FilletCorner, FilletObject, FilletSession, Kernel,
    Result, SolverObject,
};
use crate::blend::fillet_executive::topology_changes::TopologyChangesAccess;
use crate::blend::fillet_geom::p1::{FaceDomains, FaceMembers, SplitHints};
use crate::boolean::topology_intersector::p1::TopologyIntersector;
use crate::geom::attribute::ObjectKey;
use crate::geom::extent3d::Extent3d;
use crate::geom::object::ObjectRef;

/// Disjoint borrows of one actual executive and its retained objects.
pub struct InsertionState<'a> {
    /// Actual inherited intersector.
    pub intersector: &'a mut TopologyIntersector<FilletObject>,
    /// Actual operation-owned curve copies retained across merge failures.
    pub curves: &'a mut curves::InsertionCurves,
    /// Actual standalone-reference edge attribute.
    pub edge_attribute: AttributeHandle,
    /// Actual attribute users and values.
    pub attributes: &'a mut AttributeStore,
    /// Actual topology records used by notification callbacks.
    pub notification_records: &'a mut crate::topology::topology::NotifyRecords,
    /// Actual source pseudo topology.
    pub pseudo: &'a mut FilletBrep,
    /// Actual target receiving insertion.
    pub target: &'a mut Brep,
    /// Actual constructed intermediate body.
    pub intermediate: &'a mut Brep,
    /// Actual concrete solver slots.
    pub solvers: &'a [Option<SolverObject>],
    /// Actual retained corner records.
    pub corners: &'a [FilletCorner],
    /// Executive solver traversal order.
    pub solver_order: &'a [FilletObject],
    /// Executive corner traversal order.
    pub corner_order: &'a [FilletObject],
    /// Actual executive error record.
    pub error: &'a mut ErrorInfo<FilletObject>,
    /// Target's kernel-issued identity domain.
    pub target_serial: u64,
}

impl FilletSession<'_> {
    /// Run an insertion component with the retained intersector and actual edit stores.
    /// The real Context lease is restored after success or failure.
    /// # Errors
    /// Missing actual insertion state or the original component error.
    pub fn with_insertion_geometry<T>(
        &mut self,
        k: &mut Kernel,
        operation: impl FnOnce(
            &mut Kernel,
            &mut TopologyIntersector<FilletObject>,
            &mut geometry::InsertionGeometry<'_>,
        ) -> Result<T>,
    ) -> Result<T> {
        let state = self.insertion_state()?;
        crate::geom::context::Context::with_notification_context(k, |k, context| {
            let mut geometry =
                geometry::InsertionGeometry::new(state.target, state.pseudo, state.intermediate)?
                    .with_notifications(
                    state.curves,
                    geometry::InsertionNotifications {
                        records: state.notification_records,
                        attributes: state.attributes,
                        context,
                    },
                )?;
            operation(k, state.intersector, &mut geometry)
        })?
    }

    /// Lend the actual stores after intermediate construction for insertion.
    /// No topology is changed and no intersector is copied or reinitialized.
    /// # Errors
    /// Missing intermediate body or actual edge-attribute lifecycle state.
    pub fn insertion_state(&mut self) -> Result<InsertionState<'_>> {
        let Some(FilletObject::Attribute(edge_attribute)) = self.executive.edge_attribute else {
            return Err(invalid("insertion edge attribute is not retained"));
        };
        self.objects
            .attributes
            .get(edge_attribute)
            .ok_or_else(|| invalid("insertion edge attribute is not live"))?;
        let intermediate = self
            .objects
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("intermediate body is not allocated"))?;
        Ok(InsertionState {
            intersector: &mut self.executive.intersector,
            curves: &mut self.objects.insertion_curves,
            edge_attribute,
            attributes: &mut self.objects.attributes,
            notification_records: &mut self.objects.notification_records,
            pseudo: &mut self.objects.pseudo,
            target: self.objects.target,
            intermediate,
            solvers: &self.objects.solvers,
            corners: &self.objects.corners,
            solver_order: &self.executive.solvers,
            corner_order: &self.executive.corners,
            error: &mut self.executive.error,
            target_serial: self.objects.target_serial,
        })
    }
}

/// Actual users of E which are live intermediate edges, in attribute-user order.
/// Membership is verified against live intermediate edges and issued keys.
/// # Errors
/// Missing actual attribute/body identity.
pub fn edge_attribute_users(
    attributes: &AttributeStore,
    attribute: AttributeHandle,
    intermediate: &Brep,
) -> Result<Vec<EdgeId>> {
    let serial = intermediate
        .notify_serial()
        .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
    let mut edges = Vec::new();
    for user in attributes.users(attribute)? {
        if let Some(EntityRef::Edge(edge)) =
            crate::topology::brep::p3::topology_entity(serial, user)
        {
            if intermediate.edge(edge).is_ok()
                && crate::topology::brep::p3::topology_ref(serial, EntityRef::Edge(edge)).key
                    == user
            {
                edges.push(edge);
            }
        }
    }
    Ok(edges)
}

/// Whether `edge` is a live intermediate edge carrying `attribute`.
/// # Errors
/// Missing actual attribute/body identity.
pub fn has_edge_attribute(
    attributes: &AttributeStore,
    attribute: AttributeHandle,
    intermediate: &Brep,
    edge: EdgeId,
) -> Result<bool> {
    let serial = intermediate
        .notify_serial()
        .ok_or_else(|| invalid("intermediate body has no kernel identity"))?;
    if intermediate.edge(edge).is_err() {
        let _ = attributes.has_attribute(ObjectKey(0), attribute)?;
        return Ok(false);
    }
    let key = crate::topology::brep::p3::topology_ref(serial, EntityRef::Edge(edge)).key;
    attributes.has_attribute(key, attribute)
}

/// One actual face marker, owned by `with_face_marker` until its scope ends.
#[derive(Debug)]
pub struct FaceMarker {
    handle: AttributeHandle,
    face: ObjectRef,
    restore_editing: Option<bool>,
}
impl FaceMarker {
    /// The actual attribute, including users propagated by topology operations.
    #[must_use]
    pub const fn attribute(&self) -> AttributeHandle {
        self.handle
    }
    /// The original actual face in its issued body domain.
    #[must_use]
    pub const fn original_face(&self) -> ObjectRef {
        self.face
    }
    fn finish(self, attributes: &mut AttributeStore, target: &mut Brep) -> Result<()> {
        let cleanup = attributes.destroy(self.handle);
        if let Some(editing) = self.restore_editing {
            target.set_editing_enabled(editing);
        }
        cleanup
    }
}

/// Native stack-marker scope. Rail callers use id777 with editing enabled;
/// side callers use id778 without changing editing. Cleanup runs on every result.
/// # Errors
/// Actual identity/attribute errors or the body's original error.
pub fn with_face_marker<T>(
    attributes: &mut AttributeStore,
    target: &mut Brep,
    face: FaceId,
    id: u64,
    enable_editing: bool,
    body: impl FnOnce(&mut AttributeStore, &mut Brep, &FaceMarker) -> Result<T>,
) -> Result<T> {
    let marker = begin_face_marker(attributes, target, face, id, enable_editing)?;
    let result = body(attributes, target, &marker);
    let cleanup = end_face_marker(attributes, target, marker);
    match result {
        Err(error) => Err(error),
        Ok(value) => cleanup.map(|()| value),
    }
}

pub(crate) fn begin_face_marker(
    attributes: &mut AttributeStore,
    target: &mut Brep,
    face: FaceId,
    id: u64,
    enable_editing: bool,
) -> Result<FaceMarker> {
    target.face(face)?;
    let serial = target
        .notify_serial()
        .ok_or_else(|| invalid("target body has no kernel identity"))?;
    let actual = crate::topology::brep::p3::topology_ref(serial, EntityRef::Face(face));
    let restore_editing = enable_editing.then(|| target.editing_enabled());
    if enable_editing {
        target.set_editing_enabled(true);
    }
    let result = (|| {
        let handle = attributes.insert(Attribute::new(id, Behavior::StandaloneReference))?;
        if let Err(error) = attributes.add_attribute(actual.key, handle) {
            let _ = attributes.destroy(handle);
            return Err(error);
        }
        Ok(FaceMarker {
            handle,
            face: actual,
            restore_editing,
        })
    })();
    if result.is_err() {
        if let Some(editing) = restore_editing {
            target.set_editing_enabled(editing);
        }
    }
    result
}

pub(crate) fn end_face_marker(
    attributes: &mut AttributeStore,
    target: &mut Brep,
    marker: FaceMarker,
) -> Result<()> {
    marker.finish(attributes, target)
}

/// Actual stores used by the shared split-face reconciliation loop.
pub struct TargetTopologyChanges<'a> {
    target_serial: u64,
    target: &'a mut Brep,
    pseudo: &'a mut FilletBrep,
    attributes: &'a AttributeStore,
    solvers: &'a [Option<SolverObject>],
    corners: &'a [FilletCorner],
    base_side: Option<usize>,
    /// Each split-off face handed to [`Self::change_geometry`] or [`Self::change_corner`]
    /// with a proved box holding it, computed once for all its geometries and corners
    /// (#2811). A split can make several faces, and each geometry asks for all of them in
    /// turn, so one face's alone would be worked out anew, or never, for each geometry.
    split_boxes: Vec<(FaceId, Option<Extent3d>)>,
    /// By split-off face, the number of geometries/corners that actually referenced the
    /// original face; building a proved box (which may clone the B-rep to check missing
    /// trims) only pays off when several entities reference the split face.
    split_matches: Vec<(FaceId, usize)>,
    /// [`crate::query::face::p1::proved_face_box`]'s copy of the target, where the trims
    /// a face's classification can make are made (one per B-rep, as that function asks).
    split_box_scratch: Option<Brep>,
    /// The split's faces' UV domains, worked out once for all its classifications (#6478).
    domains: FaceDomains,
    /// The split face and what lay on it at its first change: a split only takes from it, so
    /// a geometry or corner with none of that has nothing to update. A plate's walls are
    /// split one by one, each with the rails of one round on it, and every geometry of the
    /// fillet was updated for each.
    members: Option<(FaceId, FaceMembers)>,
}
/// The split's kept face domains for its classifications. `None` when the kernel runs every
/// result-invariant shortcut in full (`memoize_curve_caches` off), so each one is worked out
/// per point as before #6478, to check that keeping them changes nothing.
fn kept_domains<'d>(k: &Kernel, domains: &'d FaceDomains) -> Option<&'d FaceDomains> {
    k.memoize_curve_caches.then_some(domains)
}

impl<'a> TargetTopologyChanges<'a> {
    /// In a surface/surface fillet with a second base B-rep, the rail side whose base
    /// B-rep is this target (`target` is the second base B-rep for side 1). The other
    /// side's rails lie on faces of the other B-rep, which a split of this target's
    /// face never reaches (upstream compares face pointers; typed face ids of the two
    /// arenas may coincide).
    #[must_use]
    pub fn with_base_side(mut self, side: Option<usize>) -> Self {
        self.base_side = side;
        self
    }
    /// The rails of a surface/surface geometry's other side (see
    /// [`Self::with_base_side`]).
    fn foreign_rails(
        &self,
        geometry: crate::blend::fillet_geom::p1::FilletGeomId,
    ) -> Result<Vec<EdgeId>> {
        let Some(side) = self.base_side else {
            return Ok(Vec::new());
        };
        let geom = self.pseudo.geom(geometry)?;
        let surface_solver = geom.fillet_solver().is_some_and(|id| {
            matches!(
                self.solvers.get(id.0 as usize),
                Some(Some(SolverObject::SurfaceSurface(_)))
            )
        });
        if !surface_solver {
            return Ok(Vec::new());
        }
        let other = 1 - side.min(1);
        let mut rails: Vec<EdgeId> = geom.rail(other).into_iter().collect();
        rails.extend_from_slice(if other == 0 {
            &geom.other_rails1
        } else {
            &geom.other_rails2
        });
        Ok(rails)
    }
    /// Borrow the actual records; no geometry or solver state is copied.
    /// # Errors
    /// The supplied identity domain does not belong to the actual target.
    pub fn new(
        target_serial: u64,
        target: &'a mut Brep,
        pseudo: &'a mut FilletBrep,
        attributes: &'a AttributeStore,
        solvers: &'a [Option<SolverObject>],
        corners: &'a [FilletCorner],
    ) -> Result<Self> {
        if target.notify_serial() != Some(target_serial) {
            return Err(invalid("split-face target identity domain does not match"));
        }
        Ok(Self {
            target_serial,
            target,
            pseudo,
            attributes,
            solvers,
            corners,
            base_side: None,
            split_boxes: Vec::new(),
            split_matches: Vec::new(),
            split_box_scratch: None,
            domains: FaceDomains::default(),
            members: None,
        })
    }
    /// What lies on the split face `old` ([`Self::members`]).
    fn members_on(&mut self, old: FaceId) -> &FaceMembers {
        let found = match self.members.take() {
            Some(found) if found.0 == old => found,
            _ => (old, self.pseudo.members_on(old)),
        };
        &self.members.insert(found).1
    }
    /// Whether a split of `old` can move an edge of `geometry`: one of its rails or side
    /// edges lies there. Also where it lacks a rail, which its update refuses.
    fn geometry_may_move(
        &mut self,
        geometry: crate::blend::fillet_geom::p1::FilletGeomId,
        old: FaceId,
    ) -> Result<bool> {
        self.members_on(old);
        let Some((_, members)) = &self.members else {
            return Ok(true);
        };
        let geom = self.pseudo.geom(geometry)?;
        let (Some(first), Some(second)) = (geom.rail(0), geom.rail(1)) else {
            return Ok(true);
        };
        if members.has_edge(first)
            || members.has_edge(second)
            || geom.other_rails1.iter().any(|&e| members.has_edge(e))
            || geom.other_rails2.iter().any(|&e| members.has_edge(e))
        {
            return Ok(true);
        }
        for &side in &geom.side_eus {
            let edge = self.pseudo.brep().edgeuse(side)?.edge;
            if edge.is_some_and(|e| members.has_edge(e)) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// A proved box holding every point of `face` within its face, edge and vertex
    /// tolerances, and the tolerances a classification's later trims can raise, computed
    /// once per split face: a rail whose curve lies apart from it cannot lie on that face,
    /// so it needs no classification (#2811). `None` when no box is proved (then the rail
    /// is classified as upstream); a saving only.
    fn new_face_box(&mut self, k: &Kernel, face: FaceId) -> Result<Option<Extent3d>> {
        if let Some(&(_, box_)) = self.split_boxes.iter().find(|(f, _)| *f == face) {
            return Ok(box_);
        }
        crate::profile::profile_scope!(k, "blend::session::split_face_box");
        let box_ = match crate::query::face::p1::proved_face_box(
            k,
            &*self.target,
            face,
            &mut self.split_box_scratch,
        ) {
            Ok(box_) => box_,
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Err(_) => None,
        };
        self.split_boxes.push((face, box_));
        Ok(box_)
    }
    /// Records one geometry/corner referencing `old` for split face `new`, and returns
    /// [`Self::new_face_box`] only once enough entities reference this split face to
    /// amortise constructing a proved box (e.g. a shared top/bottom face rather than a
    /// side face touched by a single rail and its two end corners).
    fn new_face_box_for_match(&mut self, k: &Kernel, new: FaceId) -> Result<Option<Extent3d>> {
        const PROVED_BOX_MATCH_THRESHOLD: usize = 4;
        let seen = self.split_matches.iter().position(|(f, _)| *f == new);
        let count = if let Some((_, n)) = seen.and_then(|at| self.split_matches.get_mut(at)) {
            *n += 1;
            *n
        } else {
            self.split_matches.push((new, 1));
            1
        };
        if count < PROVED_BOX_MATCH_THRESHOLD {
            return Ok(None);
        }
        self.new_face_box(k, new)
    }
    fn target_face(&self, face: FilletObject) -> Result<FaceId> {
        let FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)) = face else {
            return Err(invalid("split-face update needs actual target faces"));
        };
        self.target.face(face)?;
        Ok(face)
    }
    fn geometry_references_face(
        &self,
        geometry: crate::blend::fillet_geom::p1::FilletGeomId,
        face: FaceId,
        foreign: &[EdgeId],
    ) -> Result<bool> {
        let geom = self.pseudo.geom(geometry)?;
        for rail in [geom.rail(0), geom.rail(1)]
            .into_iter()
            .flatten()
            .chain(geom.other_rails1.iter().copied())
            .chain(geom.other_rails2.iter().copied())
        {
            if !foreign.contains(&rail)
                && self
                    .pseudo
                    .fillet_edge(rail)
                    .is_ok_and(|fe| fe.original_face() == Some(face))
            {
                return Ok(true);
            }
        }
        for &feu in &geom.side_eus {
            if let Ok(Some(edge)) = self.pseudo.brep().edgeuse(feu).map(|eu| eu.edge) {
                if self
                    .pseudo
                    .fillet_edge(edge)
                    .is_ok_and(|fe| fe.original_face() == Some(face))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    fn corner_references_face(&self, corner: &FilletCorner, face: FaceId) -> bool {
        let target = Some(EntityRef::Face(face));
        corner.vertices.iter().any(|&v| {
            self.pseudo.fillet_vertex(v).is_ok_and(|fv| {
                fv.point_class.face_object() == target || fv.point_class.face() == target
            })
        }) || corner.edges.iter().any(|&e| {
            self.pseudo
                .fillet_edge(e)
                .is_ok_and(|fe| fe.original_face() == Some(face))
        })
    }
}
impl TopologyChangesAccess<FilletObject> for TargetTopologyChanges<'_> {
    type User = ObjectKey;
    fn change_users(&self, attribute: FilletObject) -> Result<Vec<ObjectKey>> {
        let FilletObject::Attribute(attribute) = attribute else {
            return Err(invalid("split-face marker is not an actual attribute"));
        };
        self.attributes.users(attribute)
    }
    fn change_face(&self, user: ObjectKey) -> Result<Option<FilletObject>> {
        if let Some(entity) = crate::topology::brep::p3::topology_entity(self.target_serial, user) {
            if let EntityRef::Face(face) = entity {
                if self.target.face(face).is_ok()
                    && crate::topology::brep::p3::topology_ref(
                        self.target_serial,
                        EntityRef::Face(face),
                    )
                    .key == user
                {
                    return Ok(Some(FilletObject::Topology(
                        FilletBody::Target,
                        EntityRef::Face(face),
                    )));
                }
            }
            return Ok(None);
        }
        // A face of another B-rep cannot carry the marker; any other object (a
        // geometry or a non-topology user) is not a face.
        if let Some(serial) = self.pseudo.brep().notify_serial() {
            if let Some(EntityRef::Face(_)) =
                crate::topology::brep::p3::topology_entity(serial, user)
            {
                return Err(invalid("split-face marker user is a pseudo-B-rep face"));
            }
        }
        Ok(None)
    }
    fn change_geometries(&self, solver: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("split-face solver is not retained"));
        };
        let solver = self
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("split-face solver is not live"))?;
        Ok(solver
            .base()
            .fillet_geoms
            .iter()
            .copied()
            .map(FilletObject::Geometry)
            .collect())
    }
    fn change_geometry(
        &mut self,
        k: &Kernel,
        geometry: FilletObject,
        old: FilletObject,
        new: FilletObject,
    ) -> Result<()> {
        let FilletObject::Geometry(geometry) = geometry else {
            return Err(invalid("split-face geometry is not retained"));
        };
        let old = self.target_face(old)?;
        let new = self.target_face(new)?;
        if !self.geometry_may_move(geometry, old)? {
            return Ok(());
        }
        // The other base B-rep's rails are not on the split face: withhold their
        // original faces from the update.
        let foreign = self.foreign_rails(geometry)?;
        let new_face_box = if self.geometry_references_face(geometry, old, &foreign)? {
            self.new_face_box_for_match(k, new)?
        } else {
            None
        };
        let mut withheld = Vec::new();
        for rail in foreign {
            let edge = self.pseudo.fillet_edge_mut(rail)?;
            withheld.push((rail, edge.original_face()));
            edge.set_original_face(None);
        }
        crate::profile::profile_scope!(k, "blend::session::split_rails");
        let result = self.pseudo.update_geom_split_face_apart_from(
            k,
            geometry,
            Some(old),
            Some(new),
            self.target,
            self.corners,
            SplitHints {
                new_face_box: new_face_box.as_ref(),
                domains: kept_domains(k, &self.domains),
            },
        );
        for (rail, face) in withheld {
            self.pseudo.fillet_edge_mut(rail)?.set_original_face(face);
        }
        result
    }
    fn change_corner(
        &mut self,
        k: &Kernel,
        corner: FilletObject,
        old: FilletObject,
        new: FilletObject,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("split-face corner is not retained"));
        };
        let old = self.target_face(old)?;
        let new = self.target_face(new)?;
        let corner = self
            .corners
            .get(id.0 as usize)
            .ok_or_else(|| invalid("split-face corner is not live"))?;
        let members = self.members_on(old);
        if !corner.vertices.iter().any(|&v| members.has_vertex(v))
            && !corner.edges.iter().any(|&e| members.has_edge(e))
        {
            return Ok(());
        }
        let new_face_box = if self.corner_references_face(corner, old) {
            self.new_face_box_for_match(k, new)?
        } else {
            None
        };
        crate::profile::profile_scope!(k, "blend::session::split_corners");
        corner.update_split_face_with_breps_apart_from(
            k,
            self.pseudo,
            self.target,
            old,
            new,
            self.corners,
            SplitHints {
                new_face_box: new_face_box.as_ref(),
                domains: kept_domains(k, &self.domains),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::tol::USE_DEFAULT;
    use crate::math::Vec3;
    use crate::topology::brep::p3::{new_brep, topology_ref};
    use crate::SolidError;

    #[test]
    fn real_marker_copy_and_editing_are_scoped_on_all_results() {
        for enable_editing in [false, true] {
            for status in 0..3 {
                let mut k = Kernel::default();
                let mut target = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
                let shell = target.add_shell().unwrap();
                let first = target.add_face(shell).unwrap();
                let split = target.add_face(shell).unwrap();
                let serial = target.notify_serial().unwrap();
                target.set_editing_enabled(false);
                let mut attributes = AttributeStore::new();
                let unrelated = attributes
                    .insert(Attribute::new(55, Behavior::StandaloneReference))
                    .unwrap();
                attributes
                    .add_attribute(topology_ref(serial, EntityRef::Face(first)).key, unrelated)
                    .unwrap();
                let mut retained = None;
                let result = with_face_marker(
                    &mut attributes,
                    &mut target,
                    first,
                    if enable_editing { 777 } else { 778 },
                    enable_editing,
                    |attributes, target, marker| {
                        assert_eq!(target.editing_enabled(), enable_editing);
                        retained = Some(marker.attribute());
                        let copied = topology_ref(serial, EntityRef::Face(split));
                        attributes.copy(
                            marker.attribute(),
                            marker.original_face().key,
                            copied.key,
                        )?;
                        assert_eq!(
                            attributes.users(marker.attribute())?,
                            vec![marker.original_face().key, copied.key]
                        );
                        target.face_mut(first)?.tolerance = 0.125;
                        match status {
                            0 => Ok(()),
                            1 => Err(SolidError::sm_err("actual scope body")),
                            _ => Err(SolidError::unported(
                                "actual scope dependency",
                                "boolean.topology_intersector_p3",
                            )),
                        }
                    },
                );
                assert_eq!(result.is_ok(), status == 0);
                assert!(!target.editing_enabled());
                assert_eq!(target.face(first).unwrap().tolerance, 0.125);
                assert!(attributes.get(retained.unwrap()).is_none());
                assert_eq!(
                    attributes.attributes(topology_ref(serial, EntityRef::Face(first)).key),
                    vec![unrelated]
                );
                assert!(attributes
                    .attributes(topology_ref(serial, EntityRef::Face(split)).key)
                    .is_empty());
            }
        }
    }

    #[test]
    fn marker_users_that_are_not_base_faces_are_skipped() {
        let mut k = Kernel::default();
        let mut target = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let shell = target.add_shell().unwrap();
        let face = target.add_face(shell).unwrap();
        let vertex = target.add_vertex(Vec3::new(0., 0., 0.)).unwrap();
        let serial = target.notify_serial().unwrap();
        let mut pseudo = FilletBrep::new();
        *pseudo.brep_mut() = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let pseudo_shell = pseudo.brep_mut().add_shell().unwrap();
        let pseudo_face = pseudo.brep_mut().add_face(pseudo_shell).unwrap();
        let pseudo_serial = pseudo.brep().notify_serial().unwrap();
        let attributes = AttributeStore::new();
        let access =
            TargetTopologyChanges::new(serial, &mut target, &mut pseudo, &attributes, &[], &[])
                .unwrap();
        let key = |serial, entity| topology_ref(serial, entity).key;
        assert_eq!(
            access
                .change_face(key(serial, EntityRef::Face(face)))
                .unwrap(),
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Face(face)
            ))
        );
        // `SM_CAST_PTR(SmFace, ..)` is NULL for other topology of the base B-rep, and
        // a destroyed face is no user upstream.
        for user in [
            key(serial, EntityRef::Vertex(vertex)),
            key(serial, EntityRef::Shell(shell)),
            key(serial, EntityRef::Face(FaceId::from_index(99))),
            ObjectKey(7),
        ] {
            assert_eq!(access.change_face(user).unwrap(), None);
        }
        // A face of another B-rep cannot carry the base face's marker.
        let error = access
            .change_face(key(pseudo_serial, EntityRef::Face(pseudo_face)))
            .unwrap_err();
        assert!(!error.is_unported());
    }

    #[test]
    fn actual_intersector_and_edge_users_keep_body_identity() {
        let mut k = Kernel::default();
        let mut target = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let a = target.add_vertex(Vec3::new(0., 0., 0.)).unwrap();
        let b = target.add_vertex(Vec3::new(1., 0., 0.)).unwrap();
        let target_edge = target.add_edge(a, b).unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        let mut intermediate = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let a = intermediate.add_vertex(Vec3::new(0., 1., 0.)).unwrap();
        let b = intermediate.add_vertex(Vec3::new(1., 1., 0.)).unwrap();
        let edge = intermediate.add_edge(a, b).unwrap();
        let other = intermediate.add_edge(b, a).unwrap();
        assert_eq!(target_edge, edge);
        session.objects.intermediate = Some(intermediate);
        {
            let state = session.insertion_state().unwrap();
            state.intersector.topology_deleted = true;
            let target_key = topology_ref(state.target_serial, EntityRef::Edge(target_edge)).key;
            let actual = topology_ref(
                state.intermediate.notify_serial().unwrap(),
                EntityRef::Edge(edge),
            )
            .key;
            assert_ne!(target_key, actual);
            state
                .attributes
                .add_attribute(target_key, state.edge_attribute)
                .unwrap();
            state
                .attributes
                .add_attribute(actual, state.edge_attribute)
                .unwrap();
            assert_eq!(
                edge_attribute_users(state.attributes, state.edge_attribute, state.intermediate)
                    .unwrap(),
                vec![edge]
            );
            assert!(has_edge_attribute(
                state.attributes,
                state.edge_attribute,
                state.intermediate,
                edge,
            )
            .unwrap());
            assert!(!has_edge_attribute(
                state.attributes,
                state.edge_attribute,
                state.intermediate,
                other,
            )
            .unwrap());
        }
        assert!(session.executive.intersector.topology_deleted);
        let result: Result<()> = session.with_insertion_geometry(&mut k, |_, ti, _| {
            ti.ignore_tangency = true;
            Err(SolidError::sm_err("actual component failure"))
        });
        assert!(result.is_err());
        assert!(session.executive.intersector.ignore_tangency);
        // Returning the real lease leaves the original Context usable.
        let mut slot = crate::geom::context::IdentitySlot::new();
        assert!(k.context.geometry_key(&mut slot).is_ok());
    }
}
