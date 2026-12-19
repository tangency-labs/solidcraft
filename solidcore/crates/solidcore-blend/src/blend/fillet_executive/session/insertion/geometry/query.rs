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
/// takes ([`cuts_off_corner`]). An entry side the face query left
/// Unknown must also be on the trimmed face ([`entry_on_face`]).
fn resolve_rail_span(
    geometry: &mut InsertionGeometry<'_>,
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
    // An Unknown entry side is one the face query left off the face: the
    // vertex's sector voted outside and no point put it back. The rail may
    // run outside the trims there, so sample it for the check below.
    let entry_sample = if across.point_class() == Pc::Unknown {
        let entry_side = if reverse { b.interval } else { a.interval };
        Some(curve.evaluate_point(k, entry_side.mid())?)
    } else {
        None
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
    if let Some(sample) = entry_sample {
        let zone = across.src_zone_tol_3d();
        if !entry_on_face(geometry, k, face, sample, zone, [entry, exit], grid)? {
            return Ok(());
        }
    }
    span.mid.set_class_object(Pc::Face, Some(on_face));
    cc.remove_at(1)?;
    *cc.at_mut(0)? = span;
    Ok(())
}

/// Whether `point`, inside the entry side of a rail the face query left
/// Unknown, lies on the trimmed `face` or on the corner's own boundary
/// (its seams `seams`, the grid vertex `grid`). This is the face's own
/// point query at the face query's zone `zone`. An interval without a
/// boundary crossing is all in or all out, so one interior point decides
/// it, as in the face query. A point off the trims, or on any other edge
/// or vertex, leaves the entry side unproved, and the face query's
/// classification stands.
fn entry_on_face(
    geometry: &mut InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FaceId,
    point: Point3,
    zone: f64,
    seams: [EdgeId; 2],
    grid: VertexId,
) -> Result<bool> {
    use crate::boolean::topology_intersector::p1::IntersectorBrep;
    use crate::intersect::point_class::{PointClassType as Pc, PointClassification};

    let on_face = FilletObject::Topology(FilletBody::Target, EntityRef::Face(face));
    let mut sample = PointClassification::new(zone);
    geometry.face_point_3d_classify(k, on_face, point, zone, false, &mut sample, None)?;
    let entity = sample.object().and_then(InsertionGeometry::topology);
    Ok(match (sample.point_class(), entity) {
        (Pc::Face, Some((InsertionBody::Target, EntityRef::Face(f)))) => f == face,
        (Pc::Edge, Some((InsertionBody::Target, EntityRef::Edge(e)))) => seams.contains(&e),
        (Pc::Vertex, Some((InsertionBody::Target, EntityRef::Vertex(v)))) => v == grid,
        _ => false,
    })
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
    use crate::blend::fillet_executive::session::FilletSession;
    use crate::blend::fillet_geom::p1::{FilletBrep, FilletGeomId};
    use crate::blend::fillet_geom::p4::set_edge_curve;
    use crate::blend::fillet_solver::p1::FilletSolver;
    use crate::geom::extent1d::Extent1d;
    use crate::intersect::point_class::PointClassType as Pc;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;
    use crate::topology::{edge, face::p4 as fp4, vertex};
    use crate::Kernel;

    type Classification = CurveClassification<FilletObject>;

    /// A box with one edge rounded. Its first rail becomes a quadratic from
    /// one seam (the entry) of a corner of its face to the other (the exit),
    /// with its control point at `control` in the corner's frame (the two
    /// ends from the corner). The rollover is solved on the exit and the
    /// Join on the entry, or on the corner's third edge, which is not on the
    /// face, when `join_on_face` is false. The face query's two intervals are
    /// those in the review: the entry side Unknown up to the grid vertex, the
    /// exit side on the face. Returns the classification before and after
    /// [`resolve_rail_span`], and the face, entry and exit handles.
    fn corner_rail(
        control: [f64; 2],
        join_on_face: bool,
    ) -> (Classification, Classification, [FilletObject; 3]) {
        let mut k = Kernel::default();
        let mut target = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            20.0,
            30.0,
        )
        .unwrap();
        crate::topology::brep::p3::notify_serial(&mut k.context, &mut target).unwrap();
        let rounded = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[rounded], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        session.create_fillet_brep(&mut k, None).unwrap();
        session.shrink_fillet_faces(&mut k).unwrap();
        session.set_fillet_brep_edge_map(&mut k).unwrap();
        session
            .with_insertion_geometry(&mut k, |k, _, geometry| {
                let k: &Kernel = k;
                let at = |entity| FilletObject::Topology(FilletBody::Target, entity);
                let rail = geometry.pseudo.geom(FilletGeomId(0))?.rail(0).unwrap();
                let record = geometry.pseudo.fillet_edge(rail)?;
                let face = record.original_face().unwrap();
                let managed = record.fillet_brep_edge().unwrap();
                let own = geometry.intermediate.edge(managed)?.tolerance;
                let target = &*geometry.target;
                let grid = fp4::vertices(target, face, None, false, None)?[0];
                let sides = vertex::edges(target, grid, Some(face))?;
                assert_eq!(sides.len(), 2, "fixture: a corner of two edges");
                let (entry, exit) = (sides[0], sides[1]);
                let third = vertex::edges(target, grid, None)?
                    .into_iter()
                    .find(|e| !sides.contains(e))
                    .unwrap();
                let join = if join_on_face { entry } else { third };
                let side = target.edge(join)?.edgeuses[0];
                // each seam's point a tenth of its length from the corner
                let seam_point = |e: EdgeId| -> Result<(f64, Point3)> {
                    let domain = edge::interval(target, e)?;
                    let (from, _) = edge::start_end_vertices(target, e)?;
                    let t = domain.evaluate(if from == Some(grid) { 0.1 } else { 0.9 });
                    let seam = edge::evaluation_curve(target, e)?.unwrap();
                    Ok((t, seam.evaluate_point(k, t)?))
                };
                let (t_entry, from) = seam_point(entry)?;
                let (t_exit, to) = seam_point(exit)?;
                let corner = vertex::point(target, grid)?;
                let via = corner + (from - corner) * control[0] + (to - corner) * control[1];
                let points = [from, via, to].map(|p| CPoint::new(p.x, p.y, p.z, 1.0));
                let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
                let curve = Curve::from(BSplineCurve::from_data(3, 2, 5, 2, &points, &knots)?);
                let span = curve.natural_interval();
                let pseudo = &mut *geometry.pseudo;
                set_edge_curve(pseudo.brep_mut(), rail, Some(curve))?;
                edge::set_interval(pseudo.brep_mut(), rail, &span)?;
                let (start, end) = edge::start_end_vertices(pseudo.brep(), rail)?;
                let joined = pseudo.fillet_vertex_mut(start.unwrap())?;
                joined.set_point_class(Pc::Edgeuse, Some(EntityRef::Edgeuse(side)));
                joined.set_original_t_param(t_entry);
                pseudo
                    .fillet_vertex_mut(end.unwrap())?
                    .set_point_class(Pc::Edge, Some(EntityRef::Edge(exit)));
                let handle = FilletObject::Curve(FilletBody::Pseudo, rail);
                let mut cc = CurveClassification::with_curve_interval(k, handle, span, own);
                let mut entry_side = *cc.at(0)?;
                let mut exit_side = entry_side;
                entry_side.set_interval(&Extent1d::from_min_max(span.min(), span.mid()));
                exit_side.set_interval(&Extent1d::from_min_max(span.mid(), span.max()));
                entry_side
                    .end
                    .set_class_object(Pc::Vertex, Some(at(EntityRef::Vertex(grid))));
                exit_side.start = entry_side.end;
                exit_side
                    .mid
                    .set_class_object(Pc::Face, Some(at(EntityRef::Face(face))));
                exit_side
                    .end
                    .set_class_object(Pc::Edge, Some(at(EntityRef::Edge(exit))));
                exit_side.end.set_t_param(t_exit, false);
                *cc.at_mut(0)? = entry_side;
                cc.insert_at(k, 1, exit_side)?;
                let before = cc.clone();
                resolve_rail_span(geometry, k, face, &mut cc)?;
                let handles = [
                    at(EntityRef::Face(face)),
                    at(EntityRef::Edge(entry)),
                    at(EntityRef::Edge(exit)),
                ];
                Ok((before, cc, handles))
            })
            .unwrap()
    }

    /// Control: a straight rail across the corner, its entry side Unknown
    /// but on the face. The rail becomes one interval on the face, over
    /// the whole rail, from the entry seam to the exit seam.
    #[test]
    fn an_unknown_entry_side_on_the_face_joins_the_rail_span() {
        let (before, after, [face, entry, exit]) = corner_rail([0.5, 0.5], true);
        assert_eq!(before.size(), 2);
        assert_eq!(after.size(), 1, "{after:?}");
        let span = after.at(0).unwrap();
        assert_eq!(span.interval, before.interval());
        assert_eq!(span.mid.point_class(), Pc::Face);
        assert_eq!(span.mid.object(), Some(face));
        assert_eq!(span.start.object(), Some(entry));
        assert_eq!(span.end.object(), Some(exit));
    }

    /// Failure (review): the rail leaves the entry seam outside the trims
    /// and reaches the exit seam round the corner, clear of its ball. Its
    /// Unknown entry side must not be relabelled on the face: both pieces
    /// stay as the face query left them, for the merge to see.
    #[test]
    fn an_unknown_entry_side_outside_the_face_keeps_both_pieces() {
        let (before, after, _) = corner_rail([-1.0, -1.0], true);
        assert_eq!(after, before);
        assert_eq!(after.size(), 2);
        assert_eq!(after.at(0).unwrap().mid.point_class(), Pc::Unknown);
    }

    /// Control: a Join on the corner's edge of another face is not the
    /// entry seam of this face, whatever the rail's geometry.
    #[test]
    fn a_join_on_another_faces_edge_keeps_both_pieces() {
        let (before, after, _) = corner_rail([0.5, 0.5], false);
        assert_eq!(after, before);
        assert_eq!(after.size(), 2);
    }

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
        let uses = edge::edgeuses(pseudo.brep(), edge, None, None).unwrap();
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
