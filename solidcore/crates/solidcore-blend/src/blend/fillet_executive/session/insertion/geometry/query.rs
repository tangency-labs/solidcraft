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
        span_beside_corner(geometry, k, face, cc)?;
        keep_solved_ends(geometry, k, face, cc)?;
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
    let (contact, split, side, exit, reverse) =
        match (first.point_class_object(), last.point_class_object()) {
            (Some(EntityRef::Edgeuse(side)), Some(EntityRef::Edge(exit))) => {
                (first, last, side, exit, false)
            }
            (Some(EntityRef::Edge(exit)), Some(EntityRef::Edgeuse(side))) => {
                (last, first, side, exit, true)
            }
            _ => return Ok(()),
        };
    let (near, across, along, far) = if reverse {
        (b.end, b.mid, a.mid, a.start)
    } else {
        (a.start, a.mid, b.mid, b.end)
    };
    let on_exit = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(exit));
    // Inside the grid's search band even the exit can be
    // unclassified. Neither side may name a different seam.
    let on_face = FilletObject::Topology(FilletBody::Target, EntityRef::Face(face));
    let follows_exit = match along.point_class() {
        Pc::Edge => along.object() == Some(on_exit),
        Pc::Face => along.object() == Some(on_face),
        Pc::Unknown => along.object().is_none(),
        _ => false,
    };
    let unclassified = far.point_class() == Pc::Unknown && far.object().is_none();
    if !follows_exit
        || !(unclassified || (far.point_class() == Pc::Edge && far.object() == Some(on_exit)))
        || !split.is_processed()
        || !split.point_classification().are_parameters_set()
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
    // Revalidate both solved parameters against the live seam
    // curves below. Neither is inferred from the vertex hit.
    let (from, to) = if reverse {
        (&mut span.end, &mut span.start)
    } else {
        (&mut span.start, &mut span.end)
    };
    from.set_class_object(Pc::Edge, Some(on_entry));
    from.set_t_param(contact.original_t_param(), false);
    to.set_class_object(Pc::Edge, Some(on_exit));
    to.set_t_param(split.original_t_param(), false);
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
    if unclassified
        || along.point_class() == Pc::Unknown
        || !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, zone)?
    {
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

/// Below a support transition the round leaves the triangle's corner on
/// the far side of the rail ([`corner_side`]). The face query sums the
/// rail's zone with the corner's, so it can touch the corner where the
/// rail passes closer than both and split the rail there. With both
/// solved contacts outside the corner's own zone, and the whole rail
/// clear of that zone, the rail meets neither the corner nor a seam
/// between its contacts: one span on the face, from contact to contact.
fn span_beside_corner(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FaceId,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<()> {
    use crate::intersect::point_class::PointClassType as Pc;
    use crate::topology::vertex;

    let &[a, b] = cc.intervals() else {
        return Ok(());
    };
    let Some(FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(grid))) = a.end.object()
    else {
        return Ok(());
    };
    if a.end.point_class() != Pc::Vertex
        || b.start.point_class() != Pc::Vertex
        || b.start.object() != a.end.object()
    {
        return Ok(());
    }
    let Some(([start, end], curve)) = rail_on(geometry, face, cc)? else {
        return Ok(());
    };
    let target = &geometry.target;
    let corner = vertex::point(target, grid)?;
    let zone = vertex::tolerance(target, grid)?;
    let on = |entity| FilletObject::Topology(FilletBody::Target, entity);
    let mut span = a;
    span.set_interval(&cc.interval());
    span.end = b.end;
    let mut seams = [None; 2];
    for ((rail_end, at_start), seam) in [(start, true), (end, false)].into_iter().zip(&mut seams) {
        let param = if at_start {
            span.interval.min()
        } else {
            span.interval.max()
        };
        let Some(contact) = SolvedContact::at(geometry, k, curve, rail_end, param)? else {
            return Ok(());
        };
        let (Some(named), Some((at, along))) = (
            contact.on_target(target)?,
            contact.seam_at(target, grid, face)?,
        ) else {
            return Ok(());
        };
        if contact.point.distance(corner) <= zone
            || corner_side(
                geometry,
                k,
                curve,
                grid,
                (at, rail_end),
                (along, param),
                at_start,
            )? != Some(false)
        {
            return Ok(());
        }
        // Here the query names the contact, its seam, the corner or nothing.
        let pc = if at_start {
            &mut span.start
        } else {
            &mut span.end
        };
        let expected = [
            on(named.1),
            on(EntityRef::Vertex(grid)),
            on(EntityRef::Edge(contact.edge)),
            on(EntityRef::Edge(at)),
        ];
        if pc.object().is_some_and(|o| !expected.contains(&o)) {
            return Ok(());
        }
        contact.name(pc, named, param);
        *seam = Some(at);
    }
    let [Some(first), Some(second)] = seams else {
        return Ok(());
    };
    // Between the contacts the query names only their seams or the face.
    let between = [
        on(EntityRef::Face(face)),
        on(EntityRef::Edge(first)),
        on(EntityRef::Edge(second)),
    ];
    if first == second
        || [a.mid, b.mid]
            .iter()
            .any(|mid| mid.object().is_some_and(|o| !between.contains(&o)))
        || !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, zone)?
    {
        return Ok(());
    }
    span.mid
        .set_class_object(Pc::Face, Some(on(EntityRef::Face(face))));
    cc.remove_at(1)?;
    *cc.at_mut(0)? = span;
    Ok(())
}

/// A rail's end the solver located on an edge is a vertex of the target
/// only inside that vertex's own zone, the rule the edge's split applies
/// (`split_at_contact`). The face query sums the rail's zone with the
/// vertex's, so it can end the rail at a vertex up to both zones away,
/// and the merge then grows the vertex over the solved end. Name such an
/// end by its contact: the vertex already made there, or its edge. Every
/// rail at the contact must clear the vertex's own zone, so that each of
/// them can end there apart from the vertex too.
fn keep_solved_ends(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    face: FaceId,
    cc: &mut CurveClassification<FilletObject>,
) -> Result<()> {
    use crate::blend::fillet_geom::p1::FilletEdgeType;
    use crate::intersect::point_class::PointClassType as Pc;
    use crate::topology::{edge, vertex};

    let Some(([start, end], curve)) = rail_on(geometry, face, cc)? else {
        return Ok(());
    };
    let pseudo = &geometry.pseudo;
    let target = &geometry.target;
    let whole = cc.interval();
    let on_face = Some(FilletObject::Topology(
        FilletBody::Target,
        EntityRef::Face(face),
    ));
    for (rail_end, at_start) in [(start, true), (end, false)] {
        let index = if at_start {
            Some(0)
        } else {
            cc.size().checked_sub(1)
        };
        let Some(index) = index else {
            continue;
        };
        let ivl = *cc.at(index)?;
        let outer = if at_start { ivl.start } else { ivl.end };
        let (Pc::Vertex, Some(FilletObject::Topology(FilletBody::Target, EntityRef::Vertex(v)))) =
            (outer.point_class(), outer.object())
        else {
            continue;
        };
        if ivl.mid.object() != on_face {
            continue;
        }
        let param = if at_start { whole.min() } else { whole.max() };
        let Some(contact) = SolvedContact::at(geometry, k, curve, rail_end, param)? else {
            continue;
        };
        let corner = vertex::point(target, v)?;
        let zone = vertex::tolerance(target, v)?;
        if contact.point.distance(corner) <= zone
            || !edge::faces(target, contact.edge, None)?.contains(&face)
        {
            continue;
        }
        let mut apart = true;
        for meeting in vertex::edges(pseudo.brep(), rail_end, None)? {
            if pseudo.fillet_edge(meeting)?.fillet_edge_type() != FilletEdgeType::Rail {
                continue;
            }
            let Some(other) = edge::curve(pseudo.brep(), meeting)? else {
                apart = false;
                break;
            };
            if !super::super::super::tangent_rollover::clears_vertex(k, other, corner, zone)? {
                apart = false;
                break;
            }
        }
        let Some(named) = contact.on_target(target)?.filter(|_| apart) else {
            continue;
        };
        let ivl = cc.at_mut(index)?;
        let pc = if at_start {
            ivl.set_interval_min(param)?;
            &mut ivl.start
        } else {
            ivl.set_interval_max(param)?;
            &mut ivl.end
        };
        contact.name(pc, named, param);
    }
    Ok(())
}

/// The rail `cc` classifies, where `face` is its own original face:
/// its start and end vertices and its curve.
fn rail_on<'g>(
    geometry: &'g InsertionGeometry<'_>,
    face: FaceId,
    cc: &CurveClassification<FilletObject>,
) -> Result<Option<([VertexId; 2], &'g Curve)>> {
    use crate::blend::fillet_geom::p1::FilletEdgeType;
    use crate::topology::edge;

    let Some(FilletObject::Curve(FilletBody::Pseudo, rail)) = cc.curve() else {
        return Ok(None);
    };
    let pseudo = &geometry.pseudo;
    let fe = pseudo.fillet_edge(rail)?;
    if fe.fillet_edge_type() != FilletEdgeType::Rail || fe.original_face() != Some(face) {
        return Ok(None);
    }
    let (Some(start), Some(end)) = edge::start_end_vertices(pseudo.brep(), rail)? else {
        return Ok(None);
    };
    Ok(edge::curve(pseudo.brep(), rail)?.map(|curve| ([start, end], curve)))
}

/// A contact the solver located on an edge of the target: a Join on
/// its side edge, or a rollover's crossing of a seam.
struct SolvedContact {
    edge: EdgeId,
    t: f64,
    point: Point3,
    /// From the rail's end.
    gap: f64,
}

impl SolvedContact {
    /// The contact of the rail vertex `end`, at the rail's parameter
    /// `param`. `None` unless the live edge still carries it at the
    /// rail's end, to rounding.
    fn at(
        geometry: &InsertionGeometry<'_>,
        k: &crate::Kernel,
        curve: &Curve,
        end: VertexId,
        param: f64,
    ) -> Result<Option<Self>> {
        use crate::geom::tol::ScaledZero;
        use crate::topology::{edge, edgeuse::p1 as eu};

        let target = &geometry.target;
        let record = geometry.pseudo.fillet_vertex(end)?;
        if !record.point_classification().are_parameters_set() {
            return Ok(None);
        }
        let on = match record.point_class_object() {
            Some(EntityRef::Edgeuse(side)) => eu::edge(target, side)?,
            Some(EntityRef::Edge(e)) => Some(e),
            _ => None,
        };
        let Some(on) = on else {
            return Ok(None);
        };
        let Some(seam) = edge::evaluation_curve(target, on)? else {
            return Ok(None);
        };
        let t = record.original_t_param();
        let point = seam.evaluate_point(k, t)?;
        let gap = curve.evaluate_point(k, param)?.distance(point);
        Ok(
            (gap.is_finite() && gap <= point.scaled_zero()).then_some(Self {
                edge: on,
                t,
                point,
                gap,
            }),
        )
    }

    /// How the live target names the contact: the vertex already made
    /// there, else its edge with the contact inside the edge's interval.
    fn on_target(
        &self,
        target: &Brep,
    ) -> Result<Option<(crate::intersect::point_class::PointClassType, EntityRef)>> {
        use crate::geom::tol::ScaledZero;
        use crate::intersect::point_class::PointClassType as Pc;
        use crate::topology::{edge, vertex};

        let (first, last) = edge::start_end_vertices(target, self.edge)?;
        for v in [first, last].into_iter().flatten() {
            if vertex::point(target, v)?.distance(self.point) <= self.point.scaled_zero() {
                return Ok(Some((Pc::Vertex, EntityRef::Vertex(v))));
            }
        }
        let domain = edge::interval(target, self.edge)?;
        Ok((domain.min() < self.t && self.t < domain.max())
            .then_some((Pc::Edge, EntityRef::Edge(self.edge))))
    }

    /// The edge of `face` at the corner `grid` that carries the contact,
    /// with the contact's parameter on it. A split at the contact since
    /// the solve can leave the solver's edge on the piece away from it.
    fn seam_at(
        &self,
        target: &Brep,
        grid: VertexId,
        face: FaceId,
    ) -> Result<Option<(EdgeId, f64)>> {
        use crate::topology::{edge, vertex};

        let sides = vertex::edges(target, grid, Some(face))?;
        if sides.contains(&self.edge) {
            return Ok(Some((self.edge, self.t)));
        }
        let Some((_, EntityRef::Vertex(made))) = self.on_target(target)? else {
            return Ok(None);
        };
        for side in sides {
            let domain = edge::interval(target, side)?;
            match edge::start_end_vertices(target, side)? {
                (Some(from), Some(to)) if from == grid && to == made => {
                    return Ok(Some((side, domain.max())));
                }
                (Some(from), Some(to)) if to == grid && from == made => {
                    return Ok(Some((side, domain.min())));
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// Name the rail's end `pc`, at the rail's parameter `param`, by the
    /// contact as `on_target` found it.
    fn name(
        &self,
        pc: &mut crate::intersect::point_class::PointClassification<FilletObject>,
        (class, entity): (crate::intersect::point_class::PointClassType, EntityRef),
        param: f64,
    ) {
        use crate::intersect::point_class::PointClassType as Pc;

        pc.set_class_object(
            class,
            Some(FilletObject::Topology(FilletBody::Target, entity)),
        );
        if class == Pc::Edge {
            pc.set_t_param(self.t, false);
            pc.set_sss_point(self.point);
        }
        pc.set_pre_snap_param(param);
        pc.set_gap_3d(self.gap);
    }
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
    let corner = crate::topology::vertex::point(geometry.target, grid)?;
    // The piece cut off holds the vertex only if the rail misses it.
    if !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, 0.0)? {
        return Ok(false);
    }
    let rail_ends = [
        ((span.start.t_param(), span.interval.min()), true),
        ((span.end.t_param(), span.interval.max()), false),
    ];
    for (end, (params, at_start)) in ends.into_iter().zip(rail_ends) {
        if corner_side(geometry, k, curve, grid, end, params, at_start)? != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Which side of the rail the corner at `grid` lies at one end, against
/// the round: the seam runs from the contact toward the corner on one
/// side, and the section toward each solved mate on the other rail on
/// the side the round takes. `Some(true)` where those sides agree,
/// `Some(false)` where they differ, `None` without a witness.
fn corner_side(
    geometry: &InsertionGeometry<'_>,
    k: &crate::Kernel,
    curve: &Curve,
    grid: VertexId,
    (seam_edge, rail_vertex): (EdgeId, VertexId),
    (seam_param, param): (f64, f64),
    at_start: bool,
) -> Result<Option<bool>> {
    use super::super::super::tangent_rollover::derivatives_ahead;
    use crate::geom::tol::ScaledZero;
    use crate::nurbs::math::gamma;
    use crate::topology::{edge, vertex};

    let pseudo = &geometry.pseudo;
    let target = &geometry.target;
    let Some(seam) = edge::evaluation_curve(target, seam_edge)? else {
        return Ok(None);
    };
    let toward = match edge::start_end_vertices(target, seam_edge)? {
        (Some(from), Some(to)) if from == grid && to != grid => -1.0,
        (Some(from), Some(to)) if to == grid && from != grid => 1.0,
        _ => return Ok(None),
    };
    // The rail's start runs into the rail, its end back into it. Where a
    // contact is a knot its curve is not smooth across, the seam is read
    // on its piece toward the corner and the rail on its piece inside
    // the span (`derivatives_ahead`).
    let into = if at_start { 1.0 } else { -1.0 };
    let at_seam = derivatives_ahead(k, &seam, seam_param, 1, toward)?;
    let at_rail = derivatives_ahead(k, curve, param, 1, into)?;
    let (Some(&contact), Some(&along_seam), Some(&along_rail)) =
        (at_seam.first(), at_seam.get(1), at_rail.get(1))
    else {
        return Ok(None);
    };
    let to_corner = along_seam * toward;
    let into_rail = along_rail * into;
    let record = pseudo.fillet_vertex(rail_vertex)?;
    let mut side = None;
    for mate in [record.mate(0), record.mate(1)].into_iter().flatten() {
        if !pseudo.fillet_vertex(mate)?.is_processed() {
            return Ok(None);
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
        let error = gamma(64) * into_rail.length_squared() * to_corner.length() * to_mate.length();
        if !product.is_finite() || !error.is_finite() || product.abs() <= error {
            return Ok(None);
        }
        if side.is_some_and(|with| with != (product > 0.)) {
            return Ok(None);
        }
        side = Some(product > 0.);
    }
    Ok(side)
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
