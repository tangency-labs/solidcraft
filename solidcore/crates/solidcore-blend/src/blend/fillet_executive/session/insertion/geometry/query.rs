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
    // vertex zone is back on every return.
    let earlier = cc.vertex_zone();
    if let Some(zone) = contact_zone(geometry, role, face, cc) {
        cc.set_vertex_zone(Some(zone));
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
    cc.set_vertex_zone(earlier);
    let modified = modified?;
    if role == InsertionBody::Target && cc.doing_fillets() {
        resolve_rail_span(geometry, k, face, cc)?;
    }
    Ok(modified)
}

/// A short rail between two seams can pass through the combined
/// search band of a vertex without touching its ball. In that case
/// the face query can split the rail at the closest point and label
/// one or both intervals coincident with the exit seam. The Join and the rollover
/// already solved a contact on each seam. Use them only when the two
/// live edges on this face still agree with those solutions and the
/// vertex cannot stay
/// beside the rail: the whole rail is proved clear of its zone, or the
/// rail cuts the face's corner at the vertex off on the side the blend
/// takes ([`cuts_off_corner`]).
fn resolve_rail_span(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FaceId,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<()> {
    use crate::blend::fillet_geom::p1::FilletEdgeType;
    use crate::geom::tol::ScaledZero;
    use crate::intersect::point_class::PointClassType as Pc;
    use crate::topology::{edge, edgeuse::p1 as eu, vertex};

    let (Some(FilletObject::Curve(FilletBody::Pseudo, rail)), [a, b]) =
        (cc.curve(), cc.intervals())
    else {
        return Ok(());
    };
    let Some(FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(grid))) = a.end.object()
    else {
        return Ok(());
    };
    if a.end.object() != b.start.object()
        || a.end.point_class() != Pc::Vertex
        || b.start.point_class() != Pc::Vertex
    {
        return Ok(());
    }
    let pseudo = &geometry.pseudo;
    let target = &geometry.target;
    let fe = pseudo.fillet_edge(rail)?;
    if fe.fillet_edge_type() != FilletEdgeType::Rail || fe.original_face() != Some(face) {
        return Ok(());
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(pseudo.brep(), rail)? else {
        return Ok(());
    };
    // A shallow rail can be classified on the exit seam on *both*
    // sides of the vertex. Orient by the solved Join (edge use) and
    // rollover split (edge), independent of the tentative intervals.
    let first = pseudo.fillet_vertex(start)?;
    let last = pseudo.fillet_vertex(end)?;
    let (contact, side, exit, reverse) =
        match (first.point_class_object(), last.point_class_object()) {
            (Some(EntityRef::Edgeuse(side)), Some(EntityRef::Edge(exit))) => {
                (first, side, exit, false)
            }
            (Some(EntityRef::Edge(exit)), Some(EntityRef::Edgeuse(side))) => {
                (last, side, exit, true)
            }
            _ => return Ok(()),
        };
    let (near, across, along, far) = if reverse {
        (b.end, b.mid, a.mid, a.start)
    } else {
        (a.start, a.mid, b.mid, b.end)
    };
    let on_exit = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(exit));
    // Just outside the vertex zone the surviving interval may
    // already be on the face. The exit itself must still be a
    // solved point on the live exit seam.
    let on_face = FilletObject::Topology(FilletBody::Target, EntityRef::Face(face));
    let follows_exit = match along.point_class() {
        Pc::Edge => along.object() == Some(on_exit),
        Pc::Face => along.object() == Some(on_face),
        _ => false,
    };
    if !follows_exit
        || far.point_class() != Pc::Edge
        || far.object() != Some(on_exit)
        || !far.are_parameters_set()
    {
        return Ok(());
    }
    let Some(entry) = eu::edge(target, side)? else {
        return Ok(());
    };
    let on_entry = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(entry));
    if entry == exit || !contact.point_classification().are_parameters_set() {
        return Ok(());
    }
    let agrees = match across.point_class() {
        Pc::Unknown | Pc::Face => near.object().is_none_or(|o| o == on_entry),
        Pc::Edge => across.object() == Some(on_exit) && near.object() == Some(on_exit),
        _ => false,
    };
    if !agrees {
        return Ok(());
    }
    let sides = vertex::edges(target, grid, Some(face))?;
    if sides.len() != 2 || !sides.contains(&entry) || !sides.contains(&exit) {
        return Ok(());
    }
    let Some(curve) = edge::curve(pseudo.brep(), rail)? else {
        return Ok(());
    };
    let zone = vertex::tolerance(target, grid)?;
    let corner = vertex::point(target, grid)?;
    let mut span = *a;
    span.set_interval(&cc.interval());
    span.end = b.end;
    let t = contact.original_t_param();
    let first = if reverse {
        &mut span.end
    } else {
        &mut span.start
    };
    first.set_class_object(Pc::Edge, Some(on_entry));
    first.set_t_param(t, false);
    let ends = if reverse {
        [exit, entry]
    } else {
        [entry, exit]
    };
    for ((edge_id, pc), param) in ends
        .into_iter()
        .zip([&mut span.start, &mut span.end])
        .zip([span.interval.min(), span.interval.max()])
    {
        let domain = edge::interval(target, edge_id)?;
        if !(domain.min() < pc.t_param() && pc.t_param() < domain.max()) {
            return Ok(());
        }
        let Some(seam) = edge::evaluation_curve(target, edge_id)? else {
            return Ok(());
        };
        let on_seam = seam.evaluate_point(k, pc.t_param())?;
        let gap = curve.evaluate_point(k, param)?.distance(on_seam);
        if !gap.is_finite() || gap > on_seam.scaled_zero() {
            return Ok(());
        }
        pc.set_gap_3d(gap);
        pc.set_sss_point(on_seam);
    }
    if !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, zone)? {
        // At a corner removed by this round it is the two *surviving*
        // contacts that have to be distinct. Require disjoint part
        // zones and a positive side witness at each end. A true hit
        // on the grid point cannot provide the separation proof.
        if span.start.sss_point().distance(span.end.sss_point()) <= 2. * target.tolerance()
            || !cuts_off_corner(
                geometry,
                k,
                curve,
                grid,
                &span,
                [(ends[0], start), (ends[1], end)],
            )?
        {
            return Ok(());
        }
        for pc in [&mut span.start, &mut span.end] {
            if pc.sss_point().distance(corner) <= zone {
                pc.set_cut_corner(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Vertex(grid),
                ));
            }
        }
    }
    span.mid.set_class_object(Pc::Face, Some(on_face));
    cc.remove_at(1)?;
    *cc.at_mut(0)? = span;
    Ok(())
}

/// Check which side of the rail the round takes. At both contacts
/// the seam runs toward the grid corner on one side of the rail.
/// The section toward each solved mate on the other rail must run
/// to the same side. Check the entire rail misses the point itself.
fn cuts_off_corner(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    curve: &Curve,
    grid: VertexId,
    span: &crate::intersect::curve_class::p1::CurveInterval<FilletObject>,
    ends: [(EdgeId, VertexId); 2],
) -> Result<bool> {
    use super::super::super::tangent_rollover::derivatives_ahead;
    use crate::geom::tol::ScaledZero;
    use crate::nurbs::math::gamma;
    use crate::topology::{edge, vertex};

    let pseudo = &geometry.pseudo;
    let target = &geometry.target;
    let corner = vertex::point(target, grid)?;
    // The piece cut off holds the vertex only if the rail misses it.
    if !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, 0.0)? {
        return Ok(false);
    }
    // At a knot, take the rail derivative inside the span and the seam
    // derivative toward the corner.
    let rail_ends = [
        (span.start.t_param(), span.interval.min(), 1.0),
        (span.end.t_param(), span.interval.max(), -1.0),
    ];
    for ((seam_edge, rail_vertex), (seam_param, param, into)) in ends.into_iter().zip(rail_ends) {
        let Some(seam) = edge::evaluation_curve(target, seam_edge)? else {
            return Ok(false);
        };
        let toward = match edge::start_end_vertices(target, seam_edge)? {
            (Some(from), Some(to)) if from == grid && to != grid => -1.0,
            (Some(from), Some(to)) if to == grid && from != grid => 1.0,
            _ => return Ok(false),
        };
        let at_seam = derivatives_ahead(k, &seam, seam_param, 1, toward)?;
        let at_rail = derivatives_ahead(k, curve, param, 1, into)?;
        let (Some(&contact), Some(&along_seam), Some(&along_rail)) =
            (at_seam.first(), at_seam.get(1), at_rail.get(1))
        else {
            return Ok(false);
        };
        let to_corner = along_seam * toward;
        let into_rail = along_rail * into;
        let record = pseudo.fillet_vertex(rail_vertex)?;
        let mut sided = false;
        for mate in [record.mate(0), record.mate(1)].into_iter().flatten() {
            if !pseudo.fillet_vertex(mate)?.is_processed() {
                return Ok(false);
            }
            let to_mate = vertex::point(pseudo.brep(), mate)? - contact;
            // A mate at the contact itself (another round's rail at the
            // same Join) says nothing about the side.
            if to_mate.length() <= contact.scaled_zero() {
                continue;
            }
            // The components of the two directions across the rail on
            // the face: positive when both point to one side. Rounded
            // as in `departs_line`.
            let product = into_rail.cross(to_corner).dot(into_rail.cross(to_mate));
            let error =
                gamma(64) * into_rail.length_squared() * to_corner.length() * to_mate.length();
            if !product.is_finite() || !error.is_finite() || product <= error {
                return Ok(false);
            }
            sided = true;
        }
        if !sided {
            return Ok(false);
        }
    }
    Ok(true)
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
            cc.set_vertex_zone(Some(zone));
        }
    }
    let fixed = cc.fixup_classification(k, geometry);
    cc.set_vertex_zone(earlier);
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
