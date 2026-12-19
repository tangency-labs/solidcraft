//! Production insertion context borrowing the executive's actual retained stores.

use super::super::{
    invalid, AttributeHandle, AttributeStore, Brep, EdgeId, EntityRef, ErrorInfo, FaceId,
    FilletBody, FilletBrep, FilletCorner, FilletObject, FilletSession, Kernel, Result, SecondBase,
    SessionObjects, SolidError, SolverObject,
};
use super::geometry::{
    ContactQuery, InsertionBody, InsertionGeometry, InsertionNotifications, SurfaceBinding,
};
use super::{
    begin_face_marker, edge_attribute_users, end_face_marker, has_edge_attribute, FaceMarker,
    TargetTopologyChanges,
};
use crate::blend::fillet_executive::p3::{FilletExecutive, TopologyInsertionAccess};
use crate::blend::fillet_geom::p1::{FilletEdgeType, FilletErrorType};
use crate::blend::fillet_geom::p1::{FilletGeomId, FilletSolverId, FilletSurfaceStorage};
use crate::blend::fillet_geom::p4::{IntersectionFaceRole, IntersectionTopologyContext};
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::blend::fillet_solver::p2::SolverErrorObject;
use crate::boolean::topology_intersector::{p1::TopologyIntersector, p3::CurveOnSurfaces};
use crate::geom::{context::Context, object::ObjectRef};
use crate::topology::{brep::p3::topology_ref, edgeuse, BrepId, VertexId};

/// The fillet surface `SmFilletGeom::GetFilletSurface()` names during insertion: the
/// surface of the fillet B-rep face that took it over, or, when no face took it over,
/// the geometry's own surface. Upstream both are one `SmSurface*`; a surface no face
/// owns is only ever registered (`RegisterExistingSSI`, a pair no face loop queries)
/// and named in a merge error note.
#[derive(Debug, Clone, Copy)]
pub(super) enum InsertionSurface {
    /// The surface in a fillet B-rep face's slot.
    Face(SurfaceBinding),
    /// The surface the geometry still owns (`FilletSurfaceStorage::Owned`).
    Owned(FilletGeomId),
}
impl InsertionSurface {
    /// The object upstream's surface pointer stands for in SSI registrations and
    /// error notes. The geometry's own surface is named as the geometry's fillet
    /// surface, which no face's current surface ever equals.
    fn handle(self) -> FilletObject {
        match self {
            Self::Face(binding) => FilletObject::Surface(binding),
            Self::Owned(g) => FilletObject::SolverError(SolverErrorObject::FilletSurface(g)),
        }
    }
}

/// Captured actual Curve slot and its issued identity in this Session.
/// A replacement or relocation is an explicit capability boundary.
#[derive(Debug)]
pub(super) struct LiveCurveBinding {
    object: FilletObject,
    identity: ObjectRef,
}

pub(super) struct LiveGeometryInsertion<'a> {
    pub(super) k: &'a mut Kernel,
    pub(super) context: &'a mut Context,
    pub(super) ti: &'a mut TopologyIntersector<FilletObject>,
    pub(super) intermediate: &'a mut Brep,
    pub(super) curves: &'a mut super::curves::InsertionCurves,
    pub(super) attributes: &'a mut AttributeStore,
    pub(super) records: &'a mut crate::topology::topology::NotifyRecords,
    pub(super) solvers: &'a [Option<SolverObject>],
    pub(super) corners: &'a [FilletCorner],
    pub(super) solver_order: &'a [FilletObject],
    pub(super) corner_order: &'a [FilletObject],
    pub(super) error: &'a mut ErrorInfo<FilletObject>,
    pub(super) edge_attribute: AttributeHandle,
    pub(super) target_serial: u64,
    /// A surface/surface fillet's second base B-rep, its identity and its own
    /// intersector (lent to the second rails' merges by `with_rail_base`).
    pub(super) second_base: Option<(&'a mut Brep, u64, &'a mut TopologyIntersector<FilletObject>)>,
    /// The body the current merge's base face is recorded as in error notes.
    pub(super) base_label: FilletBody,
}
impl LiveGeometryInsertion<'_> {
    pub(super) fn capture_managed_surface(
        &mut self,
        face: FaceId,
    ) -> Result<Option<SurfaceBinding>> {
        if self.intermediate.face(face)?.surface.is_none() {
            return Ok(None);
        }
        SurfaceBinding::capture_in_body(
            self.context,
            self.intermediate,
            InsertionBody::Intermediate,
            face,
        )
        .map(Some)
    }
    pub(super) fn capture_managed_curve(
        &mut self,
        edge: EdgeId,
    ) -> Result<Option<LiveCurveBinding>> {
        let Some(curve) = self.intermediate.edge_mut(edge)?.curve.as_mut() else {
            return Ok(None);
        };
        let identity = ObjectRef {
            type_code: curve.type_code(),
            key: self.context.geometry_key(curve.notify_identity_slot())?,
        };
        Ok(Some(LiveCurveBinding {
            object: FilletObject::IntermediateCurve(edge),
            identity,
        }))
    }
    pub(super) fn capture_pseudo_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        edge: EdgeId,
    ) -> Result<Option<LiveCurveBinding>> {
        let Some(curve) = pseudo.brep_mut().edge_mut(edge)?.curve.as_mut() else {
            return Ok(None);
        };
        let identity = ObjectRef {
            type_code: curve.type_code(),
            key: self.context.geometry_key(curve.notify_identity_slot())?,
        };
        Ok(Some(LiveCurveBinding {
            object: FilletObject::Curve(FilletBody::Pseudo, edge),
            identity,
        }))
    }
    fn with_geometry<T>(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        call: impl FnOnce(
            &mut Kernel,
            &mut TopologyIntersector<FilletObject>,
            &mut InsertionGeometry<'_>,
        ) -> Result<T>,
    ) -> Result<T> {
        let mut geometry = InsertionGeometry::new(target, pseudo, self.intermediate)?
            .with_notifications(
                self.curves,
                InsertionNotifications {
                    records: self.records,
                    attributes: self.attributes,
                    context: self.context,
                },
            )?;
        call(self.k, self.ti, &mut geometry)
    }
    pub(super) fn marker_scope<T>(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        id: u64,
        editing: bool,
        body: impl FnOnce(&mut Self, &mut Brep, &FaceMarker) -> Result<T>,
    ) -> Result<T> {
        let marker = begin_face_marker(self.attributes, target, face, id, editing)?;
        let result = body(self, target, &marker);
        let cleanup = end_face_marker(self.attributes, target, marker);
        match result {
            Err(error) => Err(error),
            Ok(value) => cleanup.map(|()| value),
        }
    }
    pub(super) fn update_changes(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        marker: &FaceMarker,
        face: FaceId,
    ) -> Result<()> {
        let base_side = if self.base_label == FilletBody::SecondBase {
            Some(1)
        } else {
            self.second_base.as_ref().map(|_| 0)
        };
        let mut access = TargetTopologyChanges::new(
            self.target_serial,
            target,
            pseudo,
            self.attributes,
            self.solvers,
            self.corners,
        )?
        .with_base_side(base_side);
        crate::blend::fillet_executive::topology_changes::update_topology_changes(
            self.k,
            self.solver_order,
            self.corner_order,
            &mut access,
            FilletObject::Attribute(marker.attribute()),
            FilletObject::Topology(FilletBody::Target, EntityRef::Face(face)),
        )
    }
    pub(super) fn register_bound_intersection(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        surface: Option<&SurfaceBinding>,
    ) -> Result<()> {
        if let Some(binding) = surface {
            binding.resolve_in_body(self.intermediate)?;
        }
        self.register_bound_handle(target, face, surface.map(SurfaceBinding::face_surface))
    }
    /// [`Self::register_bound_intersection`] with the other surface already named by
    /// its face-surface handle (that of a destroyed face for a dangling upstream
    /// pointer, which no face loop queries).
    pub(super) fn register_bound_handle(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        other: Option<FilletObject>,
    ) -> Result<()> {
        let actual = if target.face(face)?.surface.is_some() {
            Some(
                SurfaceBinding::capture_in_body(self.context, target, InsertionBody::Target, face)?
                    .face_surface(),
            )
        } else {
            None
        };
        // The table is keyed by the handles IntersectInsertRelate's face loop
        // queries (`CheckIfHaveExistingSSI(pFace->GetSurface(), ..)`): the faces'
        // current surfaces, so a registered pair is found by a later global or
        // piecewise merge.
        self.ti.register_empty_ssi(actual, other);
        Ok(())
    }
    /// The UV curve the merge of fillet edge `edge` into `face` is given: the edge's
    /// own, where it is the face's. A side edge cut by a surface other than the face's
    /// own (an extended copy, a plane through the corner) has its UV curve in that
    /// surface's parameters, which put it off the face (tangency-labs/solidcraft#23831);
    /// the merge then makes the face's own, as it does for a corner's curve. The curve
    /// is the face's within the tolerance of the managed edge it becomes, whatever zone
    /// the merge holds its contacts to.
    fn face_uv_curve(
        &self,
        pseudo: &FilletBrep,
        target: &Brep,
        face: FaceId,
        edge: EdgeId,
        managed: EdgeId,
    ) -> Result<Option<FilletObject>> {
        let primary = edgeuse::p1::primary_edgeuse(pseudo.brep(), edge)?
            .ok_or_else(|| built_defect("SmFilletEdge::GetOriginalUVCurve", PSEUDO_EDGE_USES))?;
        let mate = edgeuse::p1::mate(pseudo.brep(), primary)?
            .ok_or_else(|| built_defect("SmFilletEdge::GetOriginalUVCurve", PSEUDO_EDGE_USES))?;
        let own = self.intermediate.edge(managed)?.tolerance;
        Ok(match pseudo.original_uv_curve(edge)? {
            Some(uv_curve) if uv_on_face(self.k, pseudo, edge, uv_curve, target, face, own)? => {
                Some(FilletObject::UvCurve(FilletBody::Pseudo, mate))
            }
            _ => None,
        })
    }
    /// `grid` is the grid vertex the curve's contact with is held to a finer zone, and
    /// that zone ([`ContactQuery`]). Every other contact, the shortest curve that is not a
    /// point and the classifications the merge compares keep the tolerance of the edge
    /// the curve becomes.
    fn merge_actual_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        face: FaceId,
        grid: Option<(VertexId, f64)>,
        curve: FilletObject,
        uv: Option<FilletObject>,
        managed: EdgeId,
        deleted: &mut Vec<EdgeId>,
    ) -> Result<()> {
        let own = self.intermediate.edge(managed)?.tolerance;
        self.with_geometry(pseudo, target, |k, ti, geometry| {
            geometry.set_contact_query(grid.map(|(vertex, zone)| ContactQuery {
                curve,
                face,
                vertex,
                zone,
            }));
            let input = CurveOnSurfaces {
                surface: geometry
                    .face_surface(FilletObject::Topology(
                        FilletBody::Target,
                        EntityRef::Face(face),
                    ))
                    .ok_or_else(|| invalid("original target Face missing"))?,
                other_surface: None,
                curve_tolerance: own,
                curve,
                uv_curve1: uv,
                uv_curve2: None,
                brep_edge: None,
                other_edge: Some(FilletObject::IntermediateTopology(EntityRef::Edge(managed))),
                ti: Some(FilletObject::Intersector),
                classifications: None,
            };
            let attempt = ti.merge_curve_on_surfaces_linked_attempt(k, geometry, &input);
            // MergeCurveOnSurfaces deletes its temporary curves (`SmObjDelete
            // sCleanBSC`) on every return, before its status reaches this caller.
            for temporary in attempt.output.deleted_curves {
                geometry.destroy_curve_copy(temporary)?;
            }
            if let Some(edges) = attempt.output.deleted_edges {
                for edge in edges {
                    match edge {
                        FilletObject::IntermediateTopology(EntityRef::Edge(edge)) => {
                            deleted.push(edge);
                        }
                        FilletObject::Topology(FilletBody::Target, EntityRef::Edge(_)) => {}
                        _ => return Err(invalid("deleted edge outside actual merge operands")),
                    }
                }
            }
            attempt.status
        })
    }
    pub(super) fn merge_corner_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        face: FaceId,
        curve: Option<&LiveCurveBinding>,
        managed: EdgeId,
    ) -> Result<()> {
        let binding = curve.ok_or_else(|| {
            built_defect(
                "SmTopologyIntersector::MergeCurveOnSurfaces",
                "the managed edge and the rail a corner merges are edges of the bodies the fillet built, each with its curve",
            )
        })?;
        let actual = match binding.object {
            FilletObject::IntermediateCurve(e) => self.intermediate.edge(e)?.curve.as_ref(),
            FilletObject::Curve(FilletBody::Pseudo, e) => pseudo.brep().edge(e)?.curve.as_ref(),
            _ => return Err(invalid("corner curve not in actual retained bodies")),
        }
        .ok_or_else(|| invalid("captured corner Curve removed"))?;
        if actual.notify_key() != Some(binding.identity.key)
            || actual.type_code() != binding.identity.type_code
        {
            return Err(invalid("captured corner Curve replaced"));
        }
        self.merge_actual_curve(
            pseudo,
            target,
            face,
            None,
            binding.object,
            None,
            managed,
            &mut Vec::new(),
        )
    }
}
impl IntersectionTopologyContext for LiveGeometryInsertion<'_> {
    type FaceMarker = FaceMarker;
    type SurfaceBinding = InsertionSurface;
    fn kernel(&self) -> &Kernel {
        self.k
    }
    fn begin_intersection(&mut self, _solver: &FilletSolver) -> Result<()> {
        Ok(())
    }
    fn surface_binding(
        &mut self,
        pseudo: &FilletBrep,
        g: FilletGeomId,
    ) -> Result<Option<InsertionSurface>> {
        let Some(storage) = pseudo.geom(g)?.fillet_surface.as_ref() else {
            return Ok(None);
        };
        let (body, face) = match storage {
            FilletSurfaceStorage::ManagedFace { body, face } => (*body, *face),
            // `GetFilletSurface()` returns the geometry's surface whoever owns it.
            FilletSurfaceStorage::Owned(_) => return Ok(Some(InsertionSurface::Owned(g))),
        };
        let serial = self
            .intermediate
            .notify_serial()
            .ok_or_else(|| invalid("intermediate identity missing"))?;
        if body != topology_ref(serial, EntityRef::Brep(BrepId::from_index(0))) {
            return Err(invalid("fillet Surface belongs to foreign body"));
        }
        Ok(self
            .capture_managed_surface(face)?
            .map(InsertionSurface::Face))
    }
    fn attribute_edges(&self) -> Result<Vec<EdgeId>> {
        edge_attribute_users(self.attributes, self.edge_attribute, self.intermediate)
    }
    fn has_attribute_edge(&self, edge: EdgeId) -> Result<bool> {
        has_edge_attribute(
            self.attributes,
            self.edge_attribute,
            self.intermediate,
            edge,
        )
    }
    fn with_face_scope<T>(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        role: IntersectionFaceRole,
        body: impl FnOnce(&mut Self, &mut Brep, &FaceMarker) -> Result<T>,
    ) -> Result<T> {
        if role == IntersectionFaceRole::Side && self.second_base.is_some() {
            // Only a surface/surface fillet has a second base B-rep, and its side edges
            // are `SmFilletGeom::CreateEndCurve`'s cross sections, made without an
            // original face (`UpdateSplitFace` only replaces a face equal to the split
            // one): upstream's side loop `continue`s on `!pFace` before this point.
            // The edge fillets' cliff and corner side edges that carry one are never
            // in such a session, so a face here is a broken session, not a B-rep the
            // native loop would merge into.
            return Err(invalid(
                "side edge with an original face in a two-B-rep (surface/surface) session",
            ));
        }
        self.marker_scope(
            target,
            face,
            match role {
                IntersectionFaceRole::Rail => 777,
                IntersectionFaceRole::Side => 778,
            },
            role == IntersectionFaceRole::Rail,
            body,
        )
    }
    fn with_rail_base<T>(
        &mut self,
        target: &mut Brep,
        solver: FilletSolverId,
        side: usize,
        body: impl FnOnce(&mut Self, &mut Brep) -> Result<T>,
    ) -> Result<T> {
        // Only a surface/surface solver's second rail lies on the second base B-rep.
        let second_rail = side == 1
            && matches!(
                self.solvers.get(solver.0 as usize),
                Some(Some(SolverObject::SurfaceSurface(_)))
            );
        if !second_rail {
            return body(self, target);
        }
        let Some((second, serial, intersector)) = self.second_base.take() else {
            return body(self, target);
        };
        // The second base B-rep takes the target's place for this rail: its own
        // identity domain and intersector, its topology recorded as the second base's.
        std::mem::swap(self.ti, intersector);
        let target_serial = std::mem::replace(&mut self.target_serial, serial);
        self.base_label = FilletBody::SecondBase;
        let result = body(self, second);
        self.base_label = FilletBody::Target;
        self.target_serial = target_serial;
        std::mem::swap(self.ti, intersector);
        self.second_base = Some((second, serial, intersector));
        result
    }
    fn managed_edge_tolerance(&self, edge: EdgeId) -> Result<f64> {
        Ok(self.intermediate.edge(edge)?.tolerance)
    }
    fn merge_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        face: FaceId,
        grid: Option<(VertexId, f64)>,
        edge: EdgeId,
        managed: EdgeId,
        deleted: &mut Vec<EdgeId>,
    ) -> Result<()> {
        let uv = self.face_uv_curve(pseudo, target, face, edge, managed)?;
        // A rail's isolated contact with a hole must be imprinted, even though it
        // does not cross the rim. MergeInterval splits the rim there; its first
        // span joins the two loops, and its next span cuts off the removed face.
        // The kept boundary visits the shared vertex twice in one loop
        // (docs/validity-and-tolerances.md, section 4), or, where a closed rail
        // touches the other loop at several points, the face parts there into one
        // face per stretch between them. Ignoring the contact instead leaves two
        // touching loops, which fail Face 38. That holds for an open rail and a
        // closed one alike (a round on a closed edge whose contact line touches a
        // hole's edge, #21748). Only a face with more than one loop has another
        // loop to touch; any other face keeps ignoring tangent contacts as before.
        let rail_on_holed_face = pseudo.fillet_edge(edge)?.fillet_edge_type()
            == FilletEdgeType::Rail
            && crate::topology::face::p2::loops(target, face, false, None)?.len() > 1;
        let ignore_tangency = self.ti.ignore_tangency;
        if rail_on_holed_face {
            self.ti.ignore_tangency = false;
        }
        let result = self.merge_actual_curve(
            pseudo,
            target,
            face,
            grid,
            FilletObject::Curve(FilletBody::Pseudo, edge),
            uv,
            managed,
            deleted,
        );
        self.ti.ignore_tangency = ignore_tangency;
        result
    }
    fn update_topology(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        marker: &FaceMarker,
        face: FaceId,
    ) -> Result<()> {
        self.update_changes(pseudo, target, marker, face)
    }
    fn register_intersection(
        &mut self,
        _pseudo: &FilletBrep,
        target: &mut Brep,
        face: FaceId,
        surface: &Option<InsertionSurface>,
    ) -> Result<()> {
        match surface {
            Some(InsertionSurface::Face(binding)) => {
                self.register_bound_intersection(target, face, Some(binding))
            }
            // `RegisterExistingSSI(pBaseFace->GetSurface(), pFilletSurface, ..)` with a
            // surface no face owns: stored, never matched by a face loop's query.
            Some(owned @ InsertionSurface::Owned(_)) => {
                self.register_bound_handle(target, face, Some(owned.handle()))
            }
            None => self.register_bound_intersection(target, face, None),
        }
    }
    fn record_bad_merge(
        &mut self,
        pseudo: &FilletBrep,
        g: FilletGeomId,
        filleted: Option<EdgeId>,
        _target: &Brep,
        face: FaceId,
        rail: EdgeId,
        surface: &Option<InsertionSurface>,
    ) -> Result<()> {
        if let Some(InsertionSurface::Face(binding)) = surface {
            binding.resolve_in_body(self.intermediate)?;
        }
        let base = self.base_label;
        self.error.note_merge_error(FilletErrorType::BadMerge,pseudo.geom(g)?.status(),filleted.map(|e|FilletObject::Topology(base,EntityRef::Edge(e))),
            Some(FilletObject::Topology(base,EntityRef::Face(face))),Some(FilletObject::Topology(FilletBody::Pseudo,EntityRef::Edge(rail))),surface.map(InsertionSurface::handle),
            Some("SmFilletGeom::InsertIntersectionTopology(): Failure to merge fillet rail curve into side face of Target Brep"));
        Ok(())
    }
}

struct LiveInsertionAccess<'a, 'target> {
    objects: &'a mut SessionObjects<'target>,
    context: &'a mut Context,
}
impl LiveInsertionAccess<'_, '_> {
    fn with_context<T>(
        &mut self,
        k: &mut Kernel,
        executive: &mut FilletExecutive<FilletObject>,
        body: impl FnOnce(&mut LiveGeometryInsertion<'_>, &mut FilletBrep, &mut Brep) -> Result<T>,
    ) -> Result<T> {
        let Some(FilletObject::Attribute(edge_attribute)) = executive.edge_attribute else {
            return Err(invalid("actual edge attribute missing"));
        };
        self.objects
            .attributes
            .get(edge_attribute)
            .ok_or_else(|| invalid("actual edge attribute not live"))?;
        let intermediate = self
            .objects
            .intermediate
            .as_mut()
            .ok_or_else(|| invalid("actual intermediate body missing"))?;
        let mut context = LiveGeometryInsertion {
            k,
            context: self.context,
            ti: &mut executive.intersector,
            intermediate,
            curves: &mut self.objects.insertion_curves,
            attributes: &mut self.objects.attributes,
            records: &mut self.objects.notification_records,
            solvers: &self.objects.solvers,
            corners: &self.objects.corners,
            solver_order: &executive.solvers,
            corner_order: &executive.corners,
            error: &mut executive.error,
            edge_attribute,
            target_serial: self.objects.target_serial,
            second_base: match self.objects.second_base.as_mut() {
                Some(SecondBase {
                    body,
                    serial,
                    intersector: Some(intersector),
                }) => Some((&mut **body, *serial, intersector)),
                _ => None,
            },
            base_label: FilletBody::Target,
        };
        body(&mut context, &mut self.objects.pseudo, self.objects.target)
    }
}
impl TopologyInsertionAccess<FilletObject> for LiveInsertionAccess<'_, '_> {
    fn insertion_solver_geoms(&self, solver: FilletObject) -> Result<Vec<FilletObject>> {
        let FilletObject::Solver(id) = solver else {
            return Err(invalid("insertion solver is not retained"));
        };
        let solver = self
            .objects
            .solvers
            .get(id.0 as usize)
            .and_then(Option::as_ref)
            .ok_or_else(|| invalid("actual insertion solver absent"))?;
        Ok(solver
            .base()
            .fillet_geoms
            .iter()
            .copied()
            .map(FilletObject::Geometry)
            .collect())
    }
    fn insertion_geom_topology(
        &mut self,
        k: &mut Kernel,
        geom: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Geometry(g) = geom else {
            return Err(invalid("insertion geometry is not retained"));
        };
        self.with_context(k, executive, |context, pseudo, target| {
            let id = pseudo
                .geom(g)?
                .fillet_solver()
                .ok_or_else(|| invalid("actual geometry solver missing"))?;
            let solvers = context.solvers;
            let solver = solvers
                .get(id.0 as usize)
                .and_then(Option::as_ref)
                .ok_or_else(|| invalid("actual geometry solver absent"))?;
            pseudo.insert_intersection_topology_with_context(g, solver.base(), target, context)
        })
    }
    fn insertion_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
        executive: &mut FilletExecutive<FilletObject>,
    ) -> Result<()> {
        let FilletObject::Corner(id) = corner else {
            return Err(invalid("insertion corner is not retained"));
        };
        self.with_context(k, executive, |context, pseudo, target| {
            context.insert_corner(pseudo, target, id)
        })
    }
}
impl FilletSession<'_> {
    /// Run component stages under the real native filleting flags. The Boolean
    /// flag is restored on every result; native retains the TI filleting flag.
    /// # Errors
    /// The component's original error, with its mutations retained.
    pub fn with_filleting_context<T>(
        &mut self,
        k: &mut Kernel,
        body: impl FnOnce(&mut Self, &mut Kernel) -> Result<T>,
    ) -> Result<T> {
        let prior = k.context.doing_boolean();
        k.context.set_doing_boolean(true);
        self.executive.intersector.doing_fillets = true;
        let result = body(self, k);
        k.context.set_doing_boolean(prior);
        result
    }
    /// One retained corner's `InsertIntersectionTopology` on the executive's
    /// intersector and the actual bodies, without the fillet B-rep edge map
    /// (`DoPiecewiseMerge` inserts each corner this way before relating its surfaces).
    /// # Errors
    /// Original corner insertion errors or a genuine missing live capability.
    pub(in crate::blend::fillet_executive::session) fn insert_corner_topology(
        &mut self,
        k: &mut Kernel,
        corner: FilletObject,
    ) -> Result<()> {
        Context::with_notification_context(k, |k, context| {
            LiveInsertionAccess {
                objects: &mut self.objects,
                context,
            }
            .insertion_corner_topology(k, corner, &mut self.executive)
        })?
    }
    /// One retained geometry's `InsertIntersectionTopology` on the executive's
    /// intersector and the actual bodies, without the fillet B-rep edge map
    /// (`DoSurfaceFilleting` inserts each geometry with a fillet surface this way).
    /// # Errors
    /// Original geometry insertion errors or a genuine missing live capability.
    pub(in crate::blend::fillet_executive::session) fn insert_geometry_topology(
        &mut self,
        k: &mut Kernel,
        geom: FilletObject,
    ) -> Result<()> {
        Context::with_notification_context(k, |k, context| {
            LiveInsertionAccess {
                objects: &mut self.objects,
                context,
            }
            .insertion_geom_topology(k, geom, &mut self.executive)
        })?
    }
    /// Insert all retained geometry and corner topology through the shared native
    /// order. Target editing is restored on every result.
    /// # Errors
    /// Original mapping/insertion errors or a genuine missing live capability.
    pub fn insert_fillet_intersection_topology(&mut self, k: &mut Kernel) -> Result<()> {
        crate::profile::profile_scope!(k, "blend::session::insert_intersection_topology");
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let result = (|| {
            self.executive
                .intersector
                .set_primary_brep(Some(FilletObject::Body(FilletBody::Target)));
            self.executive
                .intersector
                .set_other_brep(Some(FilletObject::IntermediateBrep));
            self.set_fillet_brep_edge_map(k)?;
            Context::with_notification_context(k, |k, context| {
                self.executive.insert_intersection_topology(
                    k,
                    &mut LiveInsertionAccess {
                        objects: &mut self.objects,
                        context,
                    },
                )
            })?
        })();
        self.objects.target.set_editing_enabled(editing);
        result
    }
}

/// Why a pseudo body edge has its primary edge use and its mate: the fillet builds the pseudo
/// body's edges between two faces, each with both edge uses.
const PSEUDO_EDGE_USES: &str =
    "the fillet builds each edge of its pseudo body between two faces, with both edge uses";

/// A reviewed defect: something of the bodies the fillet built (the pseudo and intermediate
/// bodies) is missing, `why` saying why it is there. Status `SM_ERR_NULL_POINTER`, the
/// fork's `NER`, as the phrase cause it replaces had.
fn built_defect(op: &'static str, why: &'static str) -> SolidError {
    crate::error::Failure::new(op, crate::error::blend::BlendFailure::Defect { why })
        .with_status(crate::error::SM_ERR_NULL_POINTER)
        .into_error()
}

/// Whether `uv`, the UV curve fillet edge `edge` of `pseudo` carries for face `face` of
/// `target`, is that face's: at five points along it the face's surface puts it within
/// `tol` (the tolerance of the managed edge the curve becomes) of the edge's 3D curve.
/// `false` for an edge without a curve or a face without a surface.
///
/// # Errors
/// Those of the curve and surface evaluations.
fn uv_on_face(
    k: &Kernel,
    pseudo: &FilletBrep,
    edge: EdgeId,
    uv: &crate::curve::curve::Curve,
    target: &Brep,
    face: FaceId,
    tol: f64,
) -> Result<bool> {
    let (Some(curve), Some(surface)) = (
        pseudo.brep().edge(edge)?.curve.as_ref(),
        target.face(face)?.surface.as_ref(),
    ) else {
        return Ok(false);
    };
    let span = crate::topology::edge::interval(pseudo.brep(), edge)?;
    let uv_span = uv.natural_interval();
    // the distance from `p` to the curve: the nearest of 64 samples, refined between its
    // neighbours by a ternary search on the distance
    let distance = |p: crate::math::Point3| -> Result<f64> {
        let at = |t: f64| curve.evaluate_point(k, t).map(|q| q.distance(p));
        let (lo, hi) = (span.min(), span.max());
        let step = (hi - lo) / 64.0;
        let mut best = (lo, at(lo)?);
        for i in 1..=64 {
            let t = lo + step * f64::from(i);
            let d = at(t)?;
            if d < best.1 {
                best = (t, d);
            }
        }
        let (mut a, mut b) = ((best.0 - step).max(lo), (best.0 + step).min(hi));
        for _ in 0..60 {
            let (m1, m2) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
            if at(m1)? < at(m2)? {
                b = m2;
            } else {
                a = m1;
            }
        }
        Ok(best.1.min(at(0.5 * (a + b))?))
    };
    for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let q = uv.evaluate_point(k, uv_span.min() + s * (uv_span.max() - uv_span.min()))?;
        let p = surface.evaluate_point(k, crate::math::Point2::new(q.x, q.y))?;
        if distance(p)? > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    #[test]
    fn filleting_context_restores_boolean_on_component_error() {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        let result: Result<()> = session.with_filleting_context(&mut k, |session, k| {
            assert!(k.context.doing_boolean());
            assert!(session.executive.intersector.doing_fillets);
            Err(SolidError::sm_err("actual component control"))
        });
        assert!(result.is_err());
        assert!(!k.context.doing_boolean());
        assert!(session.executive.intersector.doing_fillets);
    }
    #[test]
    fn actual_edit_loan_preserves_boolean_metadata_callbacks_and_failure_prefix() {
        use crate::geom::context::{with_mark_lock, MarkType, NotifyCallback, ALL_MARKS};
        use crate::geom::object::NotifyOperation;
        use std::sync::{Arc, Mutex};
        #[derive(Debug)]
        struct Capture(Arc<Mutex<Vec<(NotifyOperation, ObjectRef)>>>);
        impl NotifyCallback for Capture {
            fn execute(
                &mut self,
                op: NotifyOperation,
                caller: ObjectRef,
                _one: Option<ObjectRef>,
                _two: Option<ObjectRef>,
                _three: Option<ObjectRef>,
            ) -> Result<()> {
                self.0.lock().unwrap().push((op, caller));
                Ok(())
            }
        }
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let vertex = target.vertices().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        session.create_fillet_brep(&mut k, None).unwrap();
        k.context.set_this_model_size_estimate(1234.5);
        k.context.set_this_large_small_size_ratio(37.0);
        with_mark_lock(&mut k, ALL_MARKS, |_k, _mark| {}).unwrap();
        let mark = k.context.current_mark(MarkType::Mark);
        let zone = k.context.this_zone_tol_3d();
        let events = Arc::new(Mutex::new(Vec::new()));
        k.context
            .set_user_notify_callback(Some(Box::new(Capture(events.clone()))));
        let caller = session.target_identity(EntityRef::Vertex(vertex));
        let changed = Point3::new(17.0, 18.0, 19.0);
        let result: Result<()> = session.with_filleting_context(&mut k, |session, k| {
            session.with_insertion_geometry(k, |_k, _ti, geometry| {
                geometry.with_edit(InsertionBody::Target, |body, env| {
                    let context = env.context.as_deref().unwrap();
                    assert!(context.doing_boolean());
                    assert_eq!(context.stored_model_size_estimate(), 1234.5);
                    assert_eq!(context.stored_large_small_size_ratio(), 37.0);
                    assert_eq!(context.this_zone_tol_3d(), zone);
                    assert_eq!(context.current_mark(MarkType::Mark), mark);
                    let key_of = env.key_of;
                    crate::topology::vertex::set_point(
                        body,
                        vertex,
                        changed,
                        env.records,
                        env.attributes,
                        env.context.as_deref_mut(),
                        caller,
                        &|vu| key_of(EntityRef::Vertexuse(vu)),
                    )?;
                    Err(SolidError::sm_err("ordinary failure after actual edit"))
                })
            })
        });
        assert!(result.is_err());
        assert_eq!(session.target().vertex(vertex).unwrap().point, changed);
        assert!(!k.context.doing_boolean());
        assert_eq!(k.context.stored_model_size_estimate(), 1234.5);
        assert_eq!(k.context.stored_large_small_size_ratio(), 37.0);
        assert_eq!(k.context.current_mark(MarkType::Mark), mark);
        assert!(events
            .lock()
            .unwrap()
            .iter()
            .any(|&(op, object)| op == NotifyOperation::ChangeGeometry && object == caller));
        assert!(k.context.user_notify_callback().is_some());
        let mut later = crate::curve::curve::Curve::from(crate::curve::line::Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            3,
        ));
        assert!(k.context.geometry_key(later.notify_identity_slot()).is_ok());
    }

    #[test]
    fn actual_box_insertion_runs_the_shared_geometry_and_corner_stage() {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        let result = session.with_filleting_context(&mut k, |session, k| {
            session.create_fillet_brep(k, None)?;
            session.shrink_fillet_faces(k)?;
            let editing = session.target().editing_enabled();
            let result = session.insert_fillet_intersection_topology(k);
            assert_eq!(session.target().editing_enabled(), editing);
            result
        });
        assert!(result.is_ok(), "{result:?}");
        assert!(!k.context.doing_boolean());
        assert!(session.executive.intersector.doing_fillets);
        assert_eq!(
            crate::topology::brep::p1::vertices(session.target(), None)
                .unwrap()
                .len(),
            12
        );
        assert_eq!(
            crate::topology::brep::p1::edges(session.target(), None)
                .unwrap()
                .len(),
            20
        );
        assert_eq!(
            crate::topology::brep::p1::faces(session.target(), None)
                .unwrap()
                .len(),
            10
        );
        let owned_edges = crate::topology::brep::p1::edges(session.target(), None).unwrap();
        for edge in owned_edges.iter().skip(18) {
            assert!(
                session
                    .target()
                    .edge(*edge)
                    .unwrap()
                    .edgeuses
                    .iter()
                    .all(|&eu| session
                        .target()
                        .edgeuse(eu)
                        .unwrap()
                        .uv_trim_curve
                        .is_none()),
                "native endrib edge has no owned UV trims: {edge:?}"
            );
        }
    }
    #[test]
    fn geometry_owned_fillet_surface_is_registered_under_its_own_handle() {
        // `GetFilletSurface()` names the geometry's surface whoever owns it; one no
        // face took over is registered with each base face and never matched.
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        let result = session.with_filleting_context(&mut k, |session, k| {
            session.create_fillet_brep(k, None)?;
            session.shrink_fillet_faces(k)?;
            let g = FilletGeomId(0);
            let Some(FilletSurfaceStorage::ManagedFace { face, .. }) =
                session.objects.pseudo.geom(g)?.fillet_surface
            else {
                panic!("the fillet face took over the surface");
            };
            let intermediate = session.objects.intermediate.as_ref().unwrap();
            let copy = intermediate.face(face)?.surface.clone().unwrap();
            session.objects.pseudo.geom_mut(g)?.fillet_surface =
                Some(FilletSurfaceStorage::Owned(Box::new(copy)));
            session.insert_fillet_intersection_topology(k)?;
            Ok(g)
        });
        let g = result.unwrap();
        let owned = FilletObject::SolverError(SolverErrorObject::FilletSurface(g));
        let table = session.executive.intersector.intersection_table().unwrap();
        assert!(table.other_surfaces.contains(&Some(owned)));
    }
    #[test]
    fn shrink_resolves_the_fillet_surface_owner_face_in_the_fillet_brep() {
        use crate::blend::fillet_executive::p3::FaceShrinkAccess;
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        let edge = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[edge], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        session
            .with_filleting_context(&mut k, |session, k| session.create_fillet_brep(k, None))
            .unwrap();
        let g = FilletGeomId(0);
        let Some(FilletSurfaceStorage::ManagedFace { face, .. }) =
            session.objects.pseudo.geom(g).unwrap().fillet_surface
        else {
            panic!("the fillet face took over the surface");
        };
        let geom = FilletObject::Geometry(g);
        let own = Some(FilletObject::IntermediateTopology(EntityRef::Face(face)));
        assert_eq!(session.objects.shrink_geometry_face(geom).unwrap(), own);
        // A surface the geometry holds whose owner is a fillet B-rep face (not the
        // geometry's managed one) resolves to that face, as `GetFace()` does.
        let intermediate = session.objects.intermediate.as_ref().unwrap();
        let mut copy = intermediate.face(face).unwrap().surface.clone().unwrap();
        let owner = session
            .objects
            .intermediate_identity(EntityRef::Face(face))
            .unwrap();
        copy.set_owner(Some(owner));
        session.objects.pseudo.geom_mut(g).unwrap().fillet_surface =
            Some(FilletSurfaceStorage::Owned(Box::new(copy)));
        assert_eq!(session.objects.shrink_geometry_face(geom).unwrap(), own);
    }

    /// A box with one edge rounded, taken to the point where its rails are merged:
    /// `body` runs on the live insertion context with the round's first rail, the face
    /// it is merged into and the managed edge it becomes.
    fn with_first_rail<T>(
        body: impl FnOnce(
            &mut LiveGeometryInsertion<'_>,
            &mut FilletBrep,
            &mut Brep,
            (EdgeId, FaceId, EdgeId),
        ) -> Result<T>,
    ) -> T {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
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
                let intersector = &mut session.executive.intersector;
                intersector.set_primary_brep(Some(FilletObject::Body(FilletBody::Target)));
                intersector.set_other_brep(Some(FilletObject::IntermediateBrep));
                session.set_fillet_brep_edge_map(k)?;
                session.objects.target.set_editing_enabled(true);
                Context::with_notification_context(k, |k, context| {
                    LiveInsertionAccess {
                        objects: &mut session.objects,
                        context,
                    }
                    .with_context(
                        k,
                        &mut session.executive,
                        |live, pseudo, target| {
                            let rail = pseudo.geom(FilletGeomId(0))?.rail(0).unwrap();
                            let record = pseudo.fillet_edge(rail)?;
                            let face = record.original_face().unwrap();
                            let managed = record.fillet_brep_edge().unwrap();
                            body(live, pseudo, target, (rail, face, managed))
                        },
                    )
                })?
            })
            .unwrap()
    }

    /// A vertex of `face` of `body`, for the grid contact a merge is given.
    fn face_vertex(body: &Brep, face: FaceId) -> VertexId {
        crate::topology::face::p4::vertices(body, face, None, false, None).unwrap()[0]
    }

    fn counts(body: &Brep) -> [usize; 3] {
        use crate::topology::brep::p1;
        [
            p1::vertices(body, None).unwrap().len(),
            p1::edges(body, None).unwrap().len(),
            p1::faces(body, None).unwrap().len(),
        ]
    }

    /// Project the original straight rail onto its box face and offset it in the
    /// plane by `gap`. The analytic round supplies no UV trim of its own.
    fn rail_uv_line(
        k: &Kernel,
        pseudo: &FilletBrep,
        rail: EdgeId,
        target: &Brep,
        face: FaceId,
        gap: f64,
    ) -> Result<crate::curve::curve::Curve> {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::surface::SurfaceKind;
        let surface = target.face(face)?.surface.as_ref().unwrap();
        let SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("a box's faces are planes");
        };
        let curve = pseudo.brep().edge(rail)?.curve.as_ref().unwrap();
        let span = curve.natural_interval();
        let from = curve.evaluate_point(k, span.min())?;
        let to = curve.evaluate_point(k, span.max())?;
        // across the rail in the face, `gap` long
        let across = plane.position().z_axis().cross(to - from);
        let shift = across * (gap / across.length());
        let end = |p: Point3| {
            let uv = plane.project_point_to_uv_domain(p + shift);
            Point3::new(uv.x, uv.y, 0.0)
        };
        Ok(Curve::from(BSplineCurve::create_line_segment(
            2,
            end(from),
            end(to),
        )?))
    }

    /// A rail's UV curve that its face puts half the managed edge's tolerance off the
    /// rail is the face's, and the merge is given it as it stands, whatever zone the
    /// rail's contacts are held to: the grid's contact zone, a quarter of that tolerance,
    /// would drop it. The rail's own UV curve is the face's too, and one the face puts
    /// twice the tolerance off is not: the merge is given none, and makes the face's own.
    #[test]
    fn a_rails_uv_curve_is_held_to_the_managed_tolerance_not_the_contact_zone() {
        use crate::curve::curve::Curve;
        use crate::intersect::point_class::ClassGeometry;
        with_first_rail(|live, pseudo, target, (rail, face, managed)| {
            let own = live.managed_edge_tolerance(managed)?;
            assert!(own > 0.0);
            let zone = FilletSolver::grid_contact_tol(own);
            let primary = edgeuse::p1::primary_edgeuse(pseudo.brep(), rail)?.unwrap();
            let mate = edgeuse::p1::mate(pseudo.brep(), primary)?.unwrap();
            let handle = FilletObject::UvCurve(FilletBody::Pseudo, mate);
            // The analytic fixture has not trimmed the rail yet. Install the
            // whole curve as its trim before measuring distances on the edge.
            let span = pseudo
                .brep()
                .edge(rail)?
                .curve
                .as_ref()
                .unwrap()
                .natural_interval();
            assert!(span.is_defined() && span.is_bounded() && span.length() > 0.0);
            crate::topology::edge::set_interval(pseudo.brep_mut(), rail, &span)?;
            let [on, half, twice] = {
                let k: &Kernel = live.k;
                let on = rail_uv_line(k, pseudo, rail, target, face, 0.0)?;
                let half = rail_uv_line(k, pseudo, rail, target, face, 0.5 * own)?;
                let twice = rail_uv_line(k, pseudo, rail, target, face, 2.0 * own)?;
                let within = |uv: &Curve, tol: f64| -> Result<bool> {
                    uv_on_face(k, pseudo, rail, uv, target, face, tol)
                };
                // the fixture: the face puts the three curves on the rail, half the
                // tolerance off it and twice the tolerance off it
                assert!(within(&on, 0.01 * own)?);
                assert!(within(&half, 0.505 * own)? && !within(&half, 0.495 * own)?);
                assert!(within(&twice, 2.02 * own)? && !within(&twice, 1.98 * own)?);
                // the managed tolerance keeps what the contact zone would drop
                assert!(within(&on, zone)?);
                assert!(within(&half, own)?);
                assert!(!within(&half, zone)?);
                assert!(!within(&twice, own)?);
                [on, half, twice]
            };
            pseudo.brep_mut().edgeuse_mut(mate)?.uv_trim_curve = Some(on);
            assert_eq!(
                live.face_uv_curve(pseudo, target, face, rail, managed)?,
                Some(handle)
            );
            pseudo.brep_mut().edgeuse_mut(mate)?.uv_trim_curve = Some(half);
            assert_eq!(
                live.face_uv_curve(pseudo, target, face, rail, managed)?,
                Some(handle)
            );
            // downstream: the geometry a merge runs on resolves that handle to the curve
            // installed, still half the tolerance off the rail
            let given = live
                .with_geometry(pseudo, target, |_, _, geometry| {
                    Ok(ClassGeometry::curve(&*geometry, handle).cloned())
                })?
                .expect("the merge's geometry resolves the UV curve it is given");
            assert!(uv_on_face(
                live.k,
                pseudo,
                rail,
                &given,
                target,
                face,
                0.505 * own
            )?);
            assert!(!uv_on_face(
                live.k,
                pseudo,
                rail,
                &given,
                target,
                face,
                0.495 * own
            )?);
            pseudo.brep_mut().edgeuse_mut(mate)?.uv_trim_curve = Some(twice);
            assert_eq!(
                live.face_uv_curve(pseudo, target, face, rail, managed)?,
                None
            );
            // refused for this merge, not taken off the rail
            assert!(pseudo.original_uv_curve(rail)?.is_some());
            Ok(())
        });
    }

    /// The shortest curve a merge takes for a curve is the managed edge's tolerance,
    /// whatever zone its contacts are held to: a rail half that long is refused as a
    /// point and the target is left as it was, where the grid's contact zone (a quarter
    /// of the tolerance) would merge it as a curve. The whole rail merges under the same
    /// contact zone.
    #[test]
    fn a_rail_shorter_than_the_managed_tolerance_is_a_point_under_a_refined_contact_zone() {
        use crate::curve::curve::Curve;
        use crate::error::boolean::BooleanFailure;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        with_first_rail(|live, pseudo, target, (rail, face, managed)| {
            let own = live.managed_edge_tolerance(managed)?;
            let short = {
                let curve = pseudo.brep().edge(rail)?.curve.as_ref().unwrap();
                let span = curve.natural_interval();
                let from = curve.evaluate_point(live.k, span.mid())?;
                let end = curve.evaluate_point(live.k, span.max())?;
                let to = from + (end - from) * (0.5 * own / from.distance(end));
                assert!((from.distance(to) - 0.5 * own).abs() < 0.005 * own);
                Curve::from(BSplineCurve::create_line_segment(3, from, to)?)
            };
            let span = short.natural_interval();
            crate::blend::fillet_geom::p4::set_edge_curve(pseudo.brep_mut(), rail, Some(short))?;
            crate::topology::edge::set_interval(pseudo.brep_mut(), rail, &span)?;
            let grid = Some((
                face_vertex(target, face),
                FilletSolver::grid_contact_tol(own),
            ));
            let before = counts(target);
            let mut deleted = Vec::new();
            let refused = live
                .merge_curve(pseudo, target, face, grid, rail, managed, &mut deleted)
                .unwrap_err();
            assert!(
                matches!(
                    refused.boolean_failure(),
                    Some(BooleanFailure::DegenerateCurveOnEdges)
                ),
                "{refused:?}"
            );
            assert!(deleted.is_empty());
            assert_eq!(counts(target), before);
            Ok(())
        });
        with_first_rail(|live, pseudo, target, (rail, face, managed)| {
            let zone = FilletSolver::grid_contact_tol(live.managed_edge_tolerance(managed)?);
            let grid = Some((face_vertex(target, face), zone));
            let before = counts(target);
            live.merge_curve(pseudo, target, face, grid, rail, managed, &mut Vec::new())?;
            let after = counts(target);
            assert!(
                after
                    .iter()
                    .zip(before)
                    .all(|(after, before)| *after > before),
                "{before:?} -> {after:?}"
            );
            Ok(())
        });
    }

    /// A merge can delete the grid vertex a round recorded: the squeeze of
    /// `MergeCurveClasses` combines it, through the live intersector, into a coincident
    /// vertex. The round's insertion then merges its rails and builds the same target as
    /// with its grid live, where it stopped at the deleted vertex with `NotFound`.
    #[test]
    fn a_rounds_insertion_runs_on_after_a_merge_deleted_its_grid_vertex() {
        use crate::boolean::topology_intersector::p2::IntersectorBrepP2;
        let insert = |delete: bool| {
            with_first_rail(|live, pseudo, target, (_, face, _)| {
                let g = FilletGeomId(0);
                let id = pseudo.geom(g)?.fillet_solver().unwrap();
                let mut solver = live.solvers[id.0 as usize].as_ref().unwrap().base().clone();
                // a vertex of the rail's face off the filleted edge, as a grid is
                let ends = [solver.vertex(target, 0)?, solver.vertex(target, 1)?];
                let grid = crate::topology::face::p4::vertices(target, face, None, false, None)?
                    .into_iter()
                    .find(|&v| !ends.contains(&Some(v)))
                    .unwrap();
                solver.grid_end = Some(grid);
                if delete {
                    let at = target.vertex(grid)?.point;
                    let on_target =
                        |v| FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v));
                    live.with_geometry(pseudo, target, |k, _, geometry| {
                        let survivor = geometry
                            .with_edit(InsertionBody::Target, |body, _| body.add_vertex(at))?;
                        geometry.brep_combine_coincident_vertices(
                            k,
                            FilletObject::Body(FilletBody::Target),
                            on_target(survivor),
                            on_target(grid),
                        )
                    })?;
                    assert!(target.vertices().get(grid).is_none());
                }
                let before = counts(target);
                pseudo.insert_intersection_topology_with_context(g, &solver, target, live)?;
                Ok((before, counts(target)))
            })
        };
        // control: the grid live
        let (live_before, live_after) = insert(false);
        assert_ne!(live_after, live_before);
        // failure: the grid deleted before the round's first rail
        let (deleted_before, deleted_after) = insert(true);
        assert_eq!(deleted_before, live_before);
        assert_eq!(deleted_after, live_after);
    }

    /// Through the imprint, a rail held to the grid's contact zone leaves the grid vertex
    /// it passes as it was. A chord crosses one edge of a corner of the rail's face, 5° off
    /// square and leaning away from the corner's other edge, passes the corner past the
    /// query's reach of it and within the curve's, and runs on across the face. Merged
    /// under the query naming the corner, the crossing is a vertex of its own, the hit at
    /// the other edge's end (the corner) is dropped and leaves that edge whole, and the
    /// corner keeps its point and tolerance. Merged with no query, the corner takes the
    /// chord's contact and is moved or grown.
    #[test]
    fn a_grid_query_keeps_the_grid_vertex_through_the_imprint_of_a_passing_rail() {
        use crate::curve::curve::Curve;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        for query in [true, false] {
            with_first_rail(|live, pseudo, target, (rail, face, managed)| {
                let own = live.managed_edge_tolerance(managed)?;
                let held = FilletSolver::grid_contact_tol(own);
                let grid = face_vertex(target, face);
                let sides = crate::topology::vertex::edges(target, grid, Some(face))?;
                assert_eq!(sides.len(), 2, "fixture: a corner of two edges");
                let before = (target.vertex(grid)?.point, target.vertex(grid)?.tolerance);
                let corner = before.0;
                let mut edges_zone = 0.0_f64;
                // each side's far vertex, the unit direction it leaves the corner along and
                // its length
                let mut far = Vec::new();
                for &side in &sides {
                    edges_zone = edges_zone.max(target.edge(side)?.tolerance);
                    let (start, end) = crate::topology::edge::start_end_vertices(target, side)?;
                    let v = if start == Some(grid) { end } else { start }.unwrap();
                    let along = target.vertex(v)?.point - corner;
                    far.push((v, along * (1.0 / along.length()), along.length()));
                }
                let (passed_end, away, length) = (far[1].0, [far[0].1, far[1].1], far[1].2);
                assert!(
                    away[0].dot(away[1]).abs() < 1e-9,
                    "fixture: a square corner"
                );
                let query_reach = held + before.1.max(edges_zone);
                let curve_reach = own + before.1.min(edges_zone);
                assert!(
                    held < own && query_reach < curve_reach,
                    "fixture: the query's reach of the corner is short of the curve's: \
                     {own} {edges_zone}"
                );
                let nearest = 0.5 * (query_reach + curve_reach);
                let (sin, cos) = crate::math::det::sin_cos(85.0_f64.to_radians());
                let cross = corner + away[0] * (nearest / sin);
                let lean = away[0] * cos + away[1] * sin;
                // from outside the face past the corner, across the face and out past the
                // edge opposite the crossed one
                let chord = Curve::from(BSplineCurve::create_line_segment(
                    3,
                    cross - lean,
                    cross + lean * (length / sin + 1.0),
                )?);
                let span = chord.natural_interval();
                crate::blend::fillet_geom::p4::set_edge_curve(
                    pseudo.brep_mut(),
                    rail,
                    Some(chord),
                )?;
                crate::topology::edge::set_interval(pseudo.brep_mut(), rail, &span)?;
                let named = query.then_some((grid, held));
                let mut deleted = Vec::new();
                live.merge_curve(pseudo, target, face, named, rail, managed, &mut deleted)?;
                let after = (target.vertex(grid)?.point, target.vertex(grid)?.tolerance);
                if !query {
                    // control: the corner takes the chord's contact
                    assert_ne!(after, before);
                    return Ok(());
                }
                // the probe: the corner as it was, the passed edge whole from it, and the
                // crossing a vertex of its own
                assert_eq!(after, before);
                let (start, end) = crate::topology::edge::start_end_vertices(target, sides[1])?;
                let ends = [start, end];
                assert!(
                    ends.contains(&Some(grid)) && ends.contains(&Some(passed_end)),
                    "the passed edge was split: {ends:?}"
                );
                let mut at_crossing = 0;
                for v in crate::topology::brep::p1::vertices(target, None)? {
                    if v != grid && target.vertex(v)?.point.distance(cross) < own {
                        at_crossing += 1;
                    }
                }
                assert_eq!(at_crossing, 1, "the crossing is a vertex of its own");
                Ok(())
            });
        }
    }
}
