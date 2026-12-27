//! Body-qualified handles for an actual owning-face query.

use super::super::handle;
use super::{
    invalid, Brep, BrepId, ClassGeometry, Curve, EntityRef, FaceId, InsertionBody,
    InsertionGeometry, ObjectRef, OperandObject, Point3, Result, Surface, Volume,
};
use crate::intersect::curve_class::{p5::ClassGeometryMut, CurveClassification};
use crate::query::face::p2::{CurveOnClassifyBrep, CurveOnClassifyObjects, FaceBrep};
use crate::topology::{EdgeId, EdgeuseId, LoopId, VertexId, VertexuseId};

struct FaceObjects<'view, 'bodies> {
    geometry: &'view InsertionGeometry<'bodies>,
    role: InsertionBody,
}
impl ClassGeometry<OperandObject> for FaceObjects<'_, '_> {
    fn curve(&self, object: OperandObject) -> Option<&Curve> {
        self.geometry.curve(object)
    }
    fn surface(&self, object: OperandObject) -> Option<&Surface> {
        self.geometry.surface(object)
    }
    fn volume(&self, object: OperandObject) -> Option<&Volume> {
        self.geometry.volume(object)
    }
    fn point(&self, object: OperandObject) -> Option<Point3> {
        self.geometry.point(object)
    }
    fn classification_vertex_point(&self, object: OperandObject) -> Option<Point3> {
        self.geometry.classification_vertex_point(object)
    }
    fn topology_zone_tol_3d(&self, object: OperandObject) -> Option<f64> {
        self.geometry.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(
        &self,
        vertex: OperandObject,
        surface: &Surface,
        face: Option<OperandObject>,
    ) -> Option<f64> {
        self.geometry.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: OperandObject) -> Option<(&Brep, EntityRef)> {
        self.geometry.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<OperandObject> {
        Some(InsertionGeometry::handle(self.role, entity))
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<OperandObject> {
        self.geometry.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(
        &self,
        ti: OperandObject,
        entity: OperandObject,
    ) -> Option<Option<OperandObject>> {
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
impl CurveOnClassifyObjects<OperandObject> for FaceObjects<'_, '_> {
    fn face(&self, id: FaceId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Face(id))
    }
    fn vertex(&self, id: VertexId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertex(id))
    }
    fn edge(&self, id: EdgeId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Edge(id))
    }
    fn vertexuse(&self, id: VertexuseId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertexuse(id))
    }
    fn edgeuse(&self, id: EdgeuseId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Edgeuse(id))
    }
    fn edge_curve(&self, id: EdgeId) -> OperandObject {
        handle::pack_curve(self.role, id)
    }
    fn trim_curve(&self, id: EdgeuseId) -> OperandObject {
        handle::pack_uv_curve(self.role, id)
    }
    fn face_surface(&self, id: FaceId) -> Option<OperandObject> {
        self.geometry
            .body(self.role)
            .face(id)
            .ok()?
            .surface
            .as_ref()?;
        Some(handle::pack_face_surface(self.role, id))
    }
    fn loop_id(&self, object: OperandObject) -> Option<LoopId> {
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
impl ClassGeometry<OperandObject> for FaceObjectsMut<'_, '_> {
    fn curve(&self, object: OperandObject) -> Option<&Curve> {
        self.geometry.curve(object)
    }
    fn surface(&self, object: OperandObject) -> Option<&Surface> {
        self.geometry.surface(object)
    }
    fn volume(&self, object: OperandObject) -> Option<&Volume> {
        self.geometry.volume(object)
    }
    fn point(&self, object: OperandObject) -> Option<Point3> {
        self.geometry.point(object)
    }
    fn classification_vertex_point(&self, object: OperandObject) -> Option<Point3> {
        self.geometry.classification_vertex_point(object)
    }
    fn topology_zone_tol_3d(&self, object: OperandObject) -> Option<f64> {
        self.geometry.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(
        &self,
        vertex: OperandObject,
        surface: &Surface,
        face: Option<OperandObject>,
    ) -> Option<f64> {
        self.geometry.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: OperandObject) -> Option<(&Brep, EntityRef)> {
        self.geometry.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<OperandObject> {
        Some(InsertionGeometry::handle(self.role, entity))
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<OperandObject> {
        self.geometry.topology_handle_in(brep, entity)
    }
    fn topology_intersector_mate(
        &self,
        ti: OperandObject,
        entity: OperandObject,
    ) -> Option<Option<OperandObject>> {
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
impl ClassGeometryMut<OperandObject> for FaceObjectsMut<'_, '_> {
    fn curve_mut(&mut self, _o: OperandObject) -> Option<&mut Curve> {
        None
    }
    fn topology_entity_mut(&mut self, object: OperandObject) -> Option<(&mut Brep, EntityRef)> {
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
impl CurveOnClassifyObjects<OperandObject> for FaceObjectsMut<'_, '_> {
    fn face(&self, id: FaceId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Face(id))
    }
    fn vertex(&self, id: VertexId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertex(id))
    }
    fn edge(&self, id: EdgeId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Edge(id))
    }
    fn vertexuse(&self, id: VertexuseId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Vertexuse(id))
    }
    fn edgeuse(&self, id: EdgeuseId) -> OperandObject {
        InsertionGeometry::handle(self.role, EntityRef::Edgeuse(id))
    }
    fn edge_curve(&self, id: EdgeId) -> OperandObject {
        handle::pack_curve(self.role, id)
    }
    fn trim_curve(&self, id: EdgeuseId) -> OperandObject {
        handle::pack_uv_curve(self.role, id)
    }
    fn face_surface(&self, id: FaceId) -> Option<OperandObject> {
        self.geometry
            .body(self.role)
            .face(id)
            .ok()?
            .surface
            .as_ref()?;
        Some(handle::pack_face_surface(self.role, id))
    }
    fn loop_id(&self, object: OperandObject) -> Option<LoopId> {
        let (role, EntityRef::Loop(id)) = InsertionGeometry::topology(object)? else {
            return None;
        };
        (role == self.role).then_some(id)
    }
}
impl CurveOnClassifyBrep<OperandObject> for FaceObjectsMut<'_, '_> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.geometry.body_mut(self.role)
    }
}

pub(super) fn classify(
    geometry: &mut InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: OperandObject,
    do_point_classify: bool,
    cc: &mut CurveClassification<OperandObject>,
) -> Result<bool> {
    let (role, EntityRef::Face(face)) =
        InsertionGeometry::topology(face).ok_or_else(|| invalid("unknown Face role"))?
    else {
        return Err(invalid("handle is not a Face"));
    };
    geometry.body(role).face(face)?;
    let mut objects = FaceObjectsMut { geometry, role };
    solidcore_kernel::intersect::point_class::curve_on_classify_mut_operand(
        k,
        face,
        &mut objects,
        do_point_classify,
        cc,
        false,
        false,
        true,
    )
}

/// Legacy const query entry; owning native paths call `classify` instead.
pub(super) fn classify_readonly(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: OperandObject,
    do_point_classify: bool,
    cc: &mut CurveClassification<OperandObject>,
) -> Result<bool> {
    let (role, EntityRef::Face(face)) =
        InsertionGeometry::topology(face).ok_or_else(|| invalid("unknown Face role"))?
    else {
        return Err(invalid("handle is not a Face"));
    };
    geometry.body(role).face(face)?;
    let objects = FaceObjects { geometry, role };
    solidcore_kernel::intersect::point_class::curve_on_classify_operand(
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
