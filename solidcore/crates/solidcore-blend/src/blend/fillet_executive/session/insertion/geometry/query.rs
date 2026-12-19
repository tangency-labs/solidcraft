//! Body-qualified handles for an actual owning-face query.

use super::{
    invalid, Brep, BrepId, ClassGeometry, Curve, EntityRef, FaceId, FilletBody, FilletObject,
    InsertionBody, InsertionGeometry, ObjectRef, Point3, Result, Surface, Volume,
};
use crate::intersect::curve_class::{p5::ClassGeometryMut, CurveClassification};
use crate::query::face::p2::{
    curve_on_classify_mut, CurveOnClassifyBrep, CurveOnClassifyObjects, FaceBrep,
};
use crate::topology::{EdgeId, EdgeuseId, LoopId, VertexId, VertexuseId};

struct FaceObjects<'view, 'bodies> {
    geometry: &'view InsertionGeometry<'bodies>,
    role: InsertionBody,
}
impl ClassGeometry<FilletObject> for FaceObjects<'_, '_> {
    fn curve(&self, object: FilletObject) -> Option<&Curve> {
        self.geometry.curve(object)
    }
    fn surface(&self, object: FilletObject) -> Option<&Surface> {
        self.geometry.surface(object)
    }
    fn volume(&self, object: FilletObject) -> Option<&Volume> {
        self.geometry.volume(object)
    }
    fn point(&self, object: FilletObject) -> Option<Point3> {
        self.geometry.point(object)
    }
    fn classification_vertex_point(&self, object: FilletObject) -> Option<Point3> {
        self.geometry.classification_vertex_point(object)
    }
    fn topology_zone_tol_3d(&self, object: FilletObject) -> Option<f64> {
        self.geometry.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(
        &self,
        vertex: FilletObject,
        surface: &Surface,
        face: Option<FilletObject>,
    ) -> Option<f64> {
        self.geometry.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: FilletObject) -> Option<(&Brep, EntityRef)> {
        self.geometry.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<FilletObject> {
        Some(InsertionGeometry::handle(self.role, entity))
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<FilletObject> {
        self.geometry.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(
        &self,
        ti: FilletObject,
        entity: FilletObject,
    ) -> Option<Option<FilletObject>> {
        self.geometry.topology_intersector_mate(ti, entity)
    }
    fn brep_id(&self, brep: &Brep) -> Option<BrepId> {
        self.geometry.brep_id(brep)
    }
    fn owner_entity(&self, owner: ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.geometry.owner_entity(owner)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.geometry.owner_of(owner)
    }
}
impl CurveOnClassifyObjects<FilletObject> for FaceObjects<'_, '_> {
    fn face(&self, id: FaceId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Face(id))
    }
    fn vertex(&self, id: VertexId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertex(id))
    }
    fn edge(&self, id: EdgeId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Edge(id))
    }
    fn vertexuse(&self, id: VertexuseId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertexuse(id))
    }
    fn edgeuse(&self, id: EdgeuseId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Edgeuse(id))
    }
    fn edge_curve(&self, id: EdgeId) -> FilletObject {
        match self.role {
            InsertionBody::Target => FilletObject::Curve(FilletBody::Target, id),
            InsertionBody::Pseudo => FilletObject::Curve(FilletBody::Pseudo, id),
            InsertionBody::Intermediate => FilletObject::IntermediateCurve(id),
        }
    }
    fn trim_curve(&self, id: EdgeuseId) -> FilletObject {
        match self.role {
            InsertionBody::Target => FilletObject::UvCurve(FilletBody::Target, id),
            InsertionBody::Pseudo => FilletObject::UvCurve(FilletBody::Pseudo, id),
            InsertionBody::Intermediate => FilletObject::IntermediateUvCurve(id),
        }
    }
    fn face_surface(&self, id: FaceId) -> Option<FilletObject> {
        self.geometry
            .body(self.role)
            .face(id)
            .ok()?
            .surface
            .as_ref()?;
        Some(FilletObject::FaceSurface(self.role, id))
    }
    fn loop_id(&self, object: FilletObject) -> Option<LoopId> {
        let (role, EntityRef::Loop(id)) = InsertionGeometry::topology(object)? else {
            return None;
        };
        (role == self.role).then_some(id)
    }
}

struct FaceObjectsMut<'view, 'bodies> {
    geometry: &'view mut InsertionGeometry<'bodies>,
    role: InsertionBody,
}
impl ClassGeometry<FilletObject> for FaceObjectsMut<'_, '_> {
    fn curve(&self, object: FilletObject) -> Option<&Curve> {
        self.geometry.curve(object)
    }
    fn surface(&self, object: FilletObject) -> Option<&Surface> {
        self.geometry.surface(object)
    }
    fn volume(&self, object: FilletObject) -> Option<&Volume> {
        self.geometry.volume(object)
    }
    fn point(&self, object: FilletObject) -> Option<Point3> {
        self.geometry.point(object)
    }
    fn classification_vertex_point(&self, object: FilletObject) -> Option<Point3> {
        self.geometry.classification_vertex_point(object)
    }
    fn topology_zone_tol_3d(&self, object: FilletObject) -> Option<f64> {
        self.geometry.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(
        &self,
        vertex: FilletObject,
        surface: &Surface,
        face: Option<FilletObject>,
    ) -> Option<f64> {
        self.geometry.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: FilletObject) -> Option<(&Brep, EntityRef)> {
        self.geometry.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<FilletObject> {
        Some(InsertionGeometry::handle(self.role, entity))
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<FilletObject> {
        self.geometry.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(
        &self,
        ti: FilletObject,
        entity: FilletObject,
    ) -> Option<Option<FilletObject>> {
        self.geometry.topology_intersector_mate(ti, entity)
    }
    fn brep_id(&self, brep: &Brep) -> Option<BrepId> {
        self.geometry.brep_id(brep)
    }
    fn owner_entity(&self, owner: ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.geometry.owner_entity(owner)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.geometry.owner_of(owner)
    }
}
impl ClassGeometryMut<FilletObject> for FaceObjectsMut<'_, '_> {
    fn curve_mut(&mut self, _o: FilletObject) -> Option<&mut Curve> {
        None
    }
    fn topology_entity_mut(&mut self, object: FilletObject) -> Option<(&mut Brep, EntityRef)> {
        let (role, entity) = InsertionGeometry::topology(object)?;
        if role != self.role {
            return None;
        }
        Some((self.geometry.body_mut(role), entity))
    }
}
impl FaceBrep for FaceObjectsMut<'_, '_> {
    fn brep(&self) -> &Brep {
        self.geometry.body(self.role)
    }
}
impl CurveOnClassifyObjects<FilletObject> for FaceObjectsMut<'_, '_> {
    fn face(&self, id: FaceId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Face(id))
    }
    fn vertex(&self, id: VertexId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertex(id))
    }
    fn edge(&self, id: EdgeId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Edge(id))
    }
    fn vertexuse(&self, id: VertexuseId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertexuse(id))
    }
    fn edgeuse(&self, id: EdgeuseId) -> FilletObject {
        InsertionGeometry::handle(self.role, EntityRef::Edgeuse(id))
    }
    fn edge_curve(&self, id: EdgeId) -> FilletObject {
        match self.role {
            InsertionBody::Target => FilletObject::Curve(FilletBody::Target, id),
            InsertionBody::Pseudo => FilletObject::Curve(FilletBody::Pseudo, id),
            InsertionBody::Intermediate => FilletObject::IntermediateCurve(id),
        }
    }
    fn trim_curve(&self, id: EdgeuseId) -> FilletObject {
        match self.role {
            InsertionBody::Target => FilletObject::UvCurve(FilletBody::Target, id),
            InsertionBody::Pseudo => FilletObject::UvCurve(FilletBody::Pseudo, id),
            InsertionBody::Intermediate => FilletObject::IntermediateUvCurve(id),
        }
    }
    fn face_surface(&self, id: FaceId) -> Option<FilletObject> {
        self.geometry
            .body(self.role)
            .face(id)
            .ok()?
            .surface
            .as_ref()?;
        Some(FilletObject::FaceSurface(self.role, id))
    }
    fn loop_id(&self, object: FilletObject) -> Option<LoopId> {
        let (role, EntityRef::Loop(id)) = InsertionGeometry::topology(object)? else {
            return None;
        };
        (role == self.role).then_some(id)
    }
}
impl CurveOnClassifyBrep<FilletObject> for FaceObjectsMut<'_, '_> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.geometry.body_mut(self.role)
    }
}

pub(super) fn classify(
    geometry: &mut InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FilletObject,
    do_point_classify: bool,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<bool> {
    let (role, EntityRef::Face(face)) =
        InsertionGeometry::topology(face).ok_or_else(|| invalid("unknown Face role"))?
    else {
        return Err(invalid("handle is not a Face"));
    };
    geometry.body(role).face(face)?;
    // A merge may hold this curve's contact with this face's grid vertex to a zone finer
    // than the curve's own ([`super::ContactQuery`]): that vertex's contact alone, for this
    // query and the merge's fix-up of it ([`fixup`]) alone. The classification's earlier
    // vertex zone is back on every return (a zone the setter refuses is never set).
    let earlier = cc.vertex_zone();
    if let Some(zone) = contact_zone(geometry, role, face, cc) {
        cc.set_vertex_zone(Some(zone))?;
    }
    let mut objects = FaceObjectsMut { geometry, role };
    let modified = curve_on_classify_mut(
        k,
        face,
        &mut objects,
        do_point_classify,
        cc,
        false,
        false,
        true,
    );
    cc.set_vertex_zone(earlier)?;
    modified
}

/// The merge's fix-up of a classification [`classify`] made
/// (`IntersectorBrepP3::fixup_curve_classification`): an edge end moves onto the grid
/// vertex of the merge's contact query only within the query's zone, as the face query
/// met that vertex; every other end keeps the curve's own zone. The classification's
/// earlier vertex zone is back on every return.
pub(super) fn fixup(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<()> {
    let earlier = cc.vertex_zone();
    if let Some((role, EntityRef::Face(face))) = cc.face().and_then(InsertionGeometry::topology) {
        if let Some(zone) = contact_zone(geometry, role, face, cc) {
            cc.set_vertex_zone(Some(zone))?;
        }
    }
    let fixed = cc.fixup_classification(k, geometry);
    cc.set_vertex_zone(earlier)?;
    fixed
}

/// The vertex zone the merge's contact query ([`super::ContactQuery`]) gives `cc` on
/// `face` of `role`: the grid vertex and the query's zone when the query is for that
/// target face and `cc`'s curve, else none.
fn contact_zone(
    geometry: &InsertionGeometry<'_>,
    role: InsertionBody,
    face: FaceId,
    cc: &CurveClassification<FilletObject>,
) -> Option<(FilletObject, f64)> {
    let query = geometry.contact_query.filter(|query| {
        role == InsertionBody::Target && query.face == face && cc.curve() == Some(query.curve)
    })?;
    let grid = InsertionGeometry::handle(role, EntityRef::Vertex(query.vertex));
    Some((grid, query.zone))
}

/// Legacy const query entry; owning native paths call `classify` instead.
pub(super) fn classify_readonly(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FilletObject,
    do_point_classify: bool,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<bool> {
    let (role, EntityRef::Face(face)) =
        InsertionGeometry::topology(face).ok_or_else(|| invalid("unknown Face role"))?
    else {
        return Err(invalid("handle is not a Face"));
    };
    geometry.body(role).face(face)?;
    let objects = FaceObjects { geometry, role };
    crate::query::face::p2::curve_on_classify(
        k,
        geometry.body(role),
        face,
        &objects,
        do_point_classify,
        cc,
        false,
        false,
        true,
    )
}

#[cfg(test)]
mod tests {
    use super::super::ContactQuery;
    use super::*;
    use crate::blend::fillet_geom::p1::FilletBrep;
    use crate::blend::fillet_solver::p1::FilletSolver;
    use crate::Kernel;

    fn box_at(k: &mut Kernel, x: f64) -> Brep {
        let mut b = crate::primitive::api_primitives::create_box(
            k,
            Point3::new(x, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        crate::topology::brep::p3::notify_serial(&mut k.context, &mut b).unwrap();
        b
    }

    /// A merge's contact query names its grid vertex for the classification of the 3D
    /// curve it merges, on the target face it merges it into, and for nothing else: not
    /// for that curve's UV curve (a 2D source, which the edge-end snap does not lift for a
    /// named vertex), another face, a face of another body, or once the query is cleared.
    #[test]
    fn a_contact_query_names_its_vertex_only_for_its_3d_curve_on_its_target_face() {
        let mut k = Kernel::default();
        let mut target = box_at(&mut k, 0.0);
        let mut intermediate = box_at(&mut k, 100.0);
        let mut pseudo = FilletBrep::new();
        *pseudo.brep_mut() = box_at(&mut k, 200.0);
        let (face, other) = (target.face_list()[0], target.face_list()[1]);
        let vertex =
            crate::topology::face::p4::vertices(&target, face, None, false, None).unwrap()[0];
        let edge = pseudo.brep().edges().ids().next().unwrap();
        let uses = crate::topology::edge::edgeuses(pseudo.brep(), edge, None, None).unwrap();
        let curve = FilletObject::Curve(FilletBody::Pseudo, edge);
        let uv = FilletObject::UvCurve(FilletBody::Pseudo, uses[0]);
        let zone = FilletSolver::grid_contact_tol(1e-3);
        let mut geometry =
            InsertionGeometry::new(&mut target, &mut pseudo, &mut intermediate).unwrap();
        let target_role = InsertionBody::Target;
        assert_eq!(named(&k, &geometry, curve, target_role, face), None);
        geometry.set_contact_query(Some(ContactQuery {
            curve,
            face,
            vertex,
            zone,
        }));
        // the probe: the merged curve on its face is held to the zone at the grid vertex
        let grid = FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(vertex));
        assert_eq!(
            named(&k, &geometry, curve, target_role, face),
            Some((grid, zone))
        );
        // controls: its UV curve, another face, and that face of the other bodies
        assert_eq!(named(&k, &geometry, uv, target_role, face), None);
        assert_eq!(named(&k, &geometry, curve, target_role, other), None);
        for role in [InsertionBody::Pseudo, InsertionBody::Intermediate] {
            assert_eq!(named(&k, &geometry, curve, role, face), None);
        }
        geometry.set_contact_query(None);
        assert_eq!(named(&k, &geometry, curve, target_role, face), None);
    }

    /// The vertex zone [`classify`] and [`fixup`] give a classification of `of` on `on` of
    /// `role` under the geometry's contact query ([`contact_zone`]).
    fn named(
        k: &Kernel,
        geometry: &InsertionGeometry<'_>,
        of: FilletObject,
        role: InsertionBody,
        on: FaceId,
    ) -> Option<(FilletObject, f64)> {
        let mut cc = CurveClassification::new(k);
        cc.set_curve(Some(of), false);
        contact_zone(geometry, role, on, &cc)
    }
}
