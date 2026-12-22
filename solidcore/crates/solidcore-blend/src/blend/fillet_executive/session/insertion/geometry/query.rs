//! Body-qualified handles for an actual owning-face query.

use super::{
    invalid, Brep, BrepId, ClassGeometry, Curve, EntityRef, FaceId, FilletBody, FilletObject,
    InsertionBody, InsertionGeometry, ObjectRef, Point3, RailGrid, Result, Surface, Volume,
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
    fn grid_rail(&self) -> Option<FilletObject> {
        self.geometry.grid_rail()
    }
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
    fn grid_rail(&self) -> Option<FilletObject> {
        self.geometry.grid_rail()
    }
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
    fn filleting_grid_vertex(&self) -> Option<FilletObject> {
        self.geometry.filleting_grid_vertex()
    }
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
    )?;
    if role == InsertionBody::Target
        && cc.doing_fillets()
        && geometry
            .grid_rail()
            .is_some_and(|rail| Some(rail) == cc.curve())
    {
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
/// already solved a contact on each seam. That is the grid's contract: the
/// vertex must be the grid the rail's round met ([`RailGrid`]). The guards
/// below do not say on which side of an ordinary corner the rail runs (a
/// rail clear of a reflex corner can lie off the face), so any other corner
/// keeps the face query's split. Use the contacts only when the two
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

    let Some(RailGrid {
        curve: key,
        vertex: grid,
    }) = geometry.rail_grid
    else {
        return Ok(());
    };
    let FilletObject::Curve(FilletBody::Pseudo, rail) = key else {
        return Ok(());
    };
    if cc.curve() != Some(key) {
        return Ok(());
    }
    let (a, b) = match cc.intervals() {
        [a, b]
            if a.end.object()
                == Some(FilletObject::Topology(
                    FilletBody::Target,
                    EntityRef::Vertex(grid),
                ))
                && a.end.object() == b.start.object()
                && a.end.point_class() == Pc::Vertex
                && b.start.point_class() == Pc::Vertex =>
        {
            (a, b)
        }
        [a] if a.mid.point_class() == Pc::Edge => (a, a),
        _ => return Ok(()),
    };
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
        Pc::Edge => {
            across.object() == Some(on_exit)
                && (near.object() == Some(on_exit)
                    || (cc.size() == 1
                        && near.object()
                            == Some(FilletObject::Topology(
                                FilletBody::Target,
                                EntityRef::Vertex(grid),
                            ))))
        }
        _ => false,
    };
    if !agrees {
        return Ok(());
    }
    // A previous merge may have consumed this vertex. Only the
    // repair through that vertex needs it. The solved rail contacts
    // still identify their own edges.
    if target.vertices().get(grid).is_none() {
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
    if cc.size() == 1
        || unclassified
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
    if let Some(sample) = entry_sample {
        let zone = across.src_zone_tol_3d();
        if !entry_on_face(geometry, k, face, sample, zone, [entry, exit], grid)? {
            return Ok(());
        }
    }
    span.mid.set_class_object(Pc::Face, Some(on_face));
    if cc.size() == 2 {
        cc.remove_at(1)?;
    }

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
    let mut at_grid = None;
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
        if corner_side(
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
        if contact.point.distance(corner) <= zone {
            if at_grid.is_some()
                || geometry
                    .rail_grid
                    .is_none_or(|g| g.vertex != grid || Some(g.curve) != cc.curve())
            {
                return Ok(());
            }
            at_grid = Some(at_start);
            contact.name(pc, (Pc::Vertex, EntityRef::Vertex(grid)), param);
            pc.set_gap_3d(contact.point.distance(corner));
        } else {
            contact.name(pc, named, param);
        }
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
        || (at_grid.is_none()
            && !super::super::super::tangent_rollover::clears_vertex(k, curve, corner, zone)?)
    {
        return Ok(());
    }
    if let Some(at_start) = at_grid {
        let edge = if at_start { second } else { first };
        if !lies_on_seam(k, target, curve, &span.interval, edge)? {
            return Ok(());
        }
        span.mid
            .set_class_object(Pc::Edge, Some(on(EntityRef::Edge(edge))));
    } else {
        // A negative side test places the corner relative to the rail,
        // not the rail within the trims. Preserve any Unknown interval
        // that resolve_rail_span could not establish on this face.
        if [a.mid, b.mid]
            .iter()
            .any(|mid| mid.point_class() == Pc::Unknown || mid.object().is_none())
        {
            return Ok(());
        }
        span.mid
            .set_class_object(Pc::Face, Some(on(EntityRef::Face(face))));
    }
    cc.remove_at(1)?;
    *cc.at_mut(0)? = span;
    Ok(())
}

/// A short rail can finish in the corner zone while tracing a seam.
/// Test the entire span against that edge without using a vertex ball.
fn lies_on_seam(
    k: &crate::Kernel,
    target: &Brep,
    curve: &Curve,
    interval: &crate::geom::extent1d::Extent1d,
    side: EdgeId,
) -> Result<bool> {
    use crate::topology::edge;
    let Some(seam) = edge::evaluation_curve(target, side)? else {
        return Ok(false);
    };
    curve.proved_near(
        k,
        interval,
        &seam,
        &edge::interval(target, side)?,
        target.tolerance(),
        &[],
    )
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
                if geometry
                    .rail_grid
                    .is_some_and(|g| g.vertex == v && Some(g.curve) == cc.curve())
                {
                    if let Some((side, along)) = contact.seam_at(target, v, face)? {
                        if corner_side(
                            geometry,
                            k,
                            curve,
                            v,
                            (side, rail_end),
                            (along, param),
                            at_start,
                        )? == Some(false)
                            && lies_on_seam(k, target, other, &other.natural_interval(), side)?
                        {
                            continue;
                        }
                    }
                }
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
        } else if class == Pc::Vertex {
            // The merge must use the named vertex, not the tentative
            // edge contact returned by the face query.
            pc.clear_sss_point();
        }
        pc.set_pre_snap_param(param);
        pc.set_gap_3d(self.gap);
    }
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
    use super::*;
    use crate::blend::fillet_executive::session::FilletSession;
    use crate::blend::fillet_geom::p1::FilletGeomId;
    use crate::blend::fillet_geom::p4::set_edge_curve;
    use crate::geom::extent1d::Extent1d;
    use crate::intersect::curve_class::p1::CurveInterval;
    use crate::intersect::point_class::PointClassType as Pc;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;
    use crate::topology::{edge, face::p4 as fp4, vertex};
    use crate::Kernel;

    type Intervals = Vec<CurveInterval<FilletObject>>;
    type Classification = CurveClassification<FilletObject>;

    #[test]
    fn naming_a_grid_vertex_discards_the_tentative_edge_point() {
        use crate::intersect::point_class::PointClassification;
        let mut pc = PointClassification::new(1e-6);
        let edge = EdgeId::from_index(1);
        let contact = SolvedContact {
            edge,
            t: 0.25,
            point: Point3::new(1., 0., 0.),
            gap: 0.,
        };
        pc.set_class_object(
            Pc::Edge,
            Some(FilletObject::Topology(
                FilletBody::Target,
                EntityRef::Edge(edge),
            )),
        );
        pc.set_sss_point(Point3::new(2., 0., 0.));
        contact.name(
            &mut pc,
            (Pc::Vertex, EntityRef::Vertex(VertexId::from_index(0))),
            0.5,
        );
        assert_eq!(pc.point_class(), Pc::Vertex);
        assert!(!pc.sss_point_flag());
        contact.name(&mut pc, (Pc::Edge, EntityRef::Edge(edge)), 0.5);
        assert!(pc.sss_point_flag());
        assert_eq!(pc.sss_point(), contact.point);
    }

    /// A box's round, its first rail made a chord across a corner of its face from a
    /// Join on one of the corner's edges to a rollover split on the other, a tenth of
    /// each edge from the corner and clear of it, classified as the face query splits
    /// a short rail at the corner. The merge names `record(rail, corner, other corner)`
    /// as the grid of the rail's round. The intervals before and after the repair, the
    /// corner's two edges and the chord's ends on them.
    fn repaired(
        record: impl FnOnce(EdgeId, VertexId, VertexId) -> Option<RailGrid>,
    ) -> (Intervals, Intervals, [EdgeId; 2], [Point3; 2]) {
        repaired_with(record, true, false)
    }

    /// [`repaired`], the rollover split carrying the exit seam's parameter at the chord's
    /// end where `solved_exit`, else only its class (no solved contact on the seam).
    fn repaired_with(
        record: impl FnOnce(EdgeId, VertexId, VertexId) -> Option<RailGrid>,
        solved_exit: bool,
        deleted_grid: bool,
    ) -> (Intervals, Intervals, [EdgeId; 2], [Point3; 2]) {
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
        let round = target.edges().ids().next().unwrap();
        let mut session = FilletSession::new(&mut k, &mut target).unwrap();
        session
            .prepare_constant_radius_edges(&mut k, &[round], 0.5, 1, 1, 1.0)
            .unwrap();
        session.create_corners(&k, None).unwrap();
        session.create_fillet_brep(&mut k, None).unwrap();
        session.shrink_fillet_faces(&mut k).unwrap();
        session.set_fillet_brep_edge_map(&mut k).unwrap();
        session
            .with_insertion_geometry(&mut k, |kernel, _, geometry| {
                let k: &Kernel = kernel;
                let rail = geometry.pseudo.geom(FilletGeomId(0))?.rail(0).unwrap();
                let face = geometry.pseudo.fillet_edge(rail)?.original_face().unwrap();
                let target = &*geometry.target;
                let corners = crate::topology::face::p4::vertices(target, face, None, false, None)?;
                let (grid, other) = (corners[0], corners[1]);
                let sides = vertex::edges(target, grid, Some(face))?;
                let &[entry, exit] = sides.as_slice() else {
                    panic!("fixture: a corner of two edges: {sides:?}");
                };
                // a tenth of `e` from the corner: its parameter and its point
                let near = |e: EdgeId| -> Result<(f64, Point3)> {
                    let ivl = edge::interval(target, e)?;
                    let (start, _) = edge::start_end_vertices(target, e)?;
                    let t = ivl.evaluate(if start == Some(grid) { 0.1 } else { 0.9 });
                    let seam = edge::evaluation_curve(target, e)?.unwrap();
                    Ok((t, seam.evaluate_point(k, t)?))
                };
                let ((t0, p), (t1, q)) = (near(entry)?, near(exit)?);
                let side = edge::edgeuse_of_face(target, entry, Some(face))?.unwrap();
                let chord = Curve::from(BSplineCurve::create_line_segment(3, p, q)?);
                let span = chord.natural_interval();
                let pseudo = &mut *geometry.pseudo;
                set_edge_curve(pseudo.brep_mut(), rail, Some(chord))?;
                edge::set_interval(pseudo.brep_mut(), rail, &span)?;
                let (Some(start), Some(end)) = edge::start_end_vertices(pseudo.brep(), rail)?
                else {
                    panic!("fixture: a rail with two ends");
                };
                let join = pseudo.fillet_vertex_mut(start)?;
                join.set_point_class(Pc::Edgeuse, Some(EntityRef::Edgeuse(side)));
                join.set_original_t_param(t0);
                // the rollover split as the solver records it (`set_up_rail_point`): class,
                // then the exit seam's parameter at `q` (setting the class unsets it)
                let rollover = pseudo.fillet_vertex_mut(end)?;
                rollover.set_point_class(Pc::Edge, Some(EntityRef::Edge(exit)));
                if solved_exit {
                    rollover.set_original_t_param(t1);
                }
                // the face query's split at the corner: Join to corner, corner to exit seam
                let curve = FilletObject::Curve(FilletBody::Pseudo, rail);
                let at = |e| FilletObject::Topology(FilletBody::Target, e);
                let mut cc = CurveClassification::with_curve_interval(k, curve, span, 1e-6);
                let split = span.evaluate(0.5);
                let first = Extent1d::from_min_max(span.min(), split);
                let second = Extent1d::from_min_max(split, span.max());
                let mut a = CurveInterval::with_interval(k, &first, Some(&cc));
                a.start
                    .set_class_object(Pc::Edge, Some(at(EntityRef::Edge(entry))));
                a.start.set_t_param(t0, false);
                a.mid
                    .set_class_object(Pc::Face, Some(at(EntityRef::Face(face))));
                a.end
                    .set_class_object(Pc::Vertex, Some(at(EntityRef::Vertex(grid))));
                let mut b = CurveInterval::with_interval(k, &second, Some(&cc));
                b.start = a.end;
                b.mid = a.mid;
                b.end
                    .set_class_object(Pc::Edge, Some(at(EntityRef::Edge(exit))));
                b.end.set_t_param(t1, false);
                geometry.set_rail_grid(record(rail, grid, other));
                if deleted_grid {
                    use crate::boolean::topology_intersector::p2::IntersectorBrepP2;
                    // The entire span was classified on the exit seam.
                    let interval = cc.at_mut(0)?;
                    interval.start = b.end;
                    interval.mid = b.end;
                    interval.end = b.end;
                    geometry.target.set_editing_enabled(true);
                    let point = geometry.target.vertex(grid)?.point;
                    let mut survivor = grid;
                    for _ in 0..2 {
                        let next = geometry
                            .with_edit(InsertionBody::Target, |body, _| body.add_vertex(point))?;
                        geometry.brep_combine_coincident_vertices(
                            kernel,
                            FilletObject::Body(FilletBody::Target),
                            at(EntityRef::Vertex(next)),
                            at(EntityRef::Vertex(survivor)),
                        )?;
                        assert!(geometry.target.vertices().get(survivor).is_none());
                        survivor = next;
                    }
                    assert_eq!(geometry.grid_rail(), Some(curve));
                    // A later rail still names the original grid. Its
                    // contact sits inside the survivor's vertex zone.
                    geometry.set_rail_grid(Some(RailGrid {
                        curve,
                        vertex: grid,
                    }));
                    let zone = vertex::tolerance(geometry.target, survivor)?;
                    let before = geometry.target.vertex(survivor)?.point;
                    let contact = before + Point3::new(zone * 0.5, 0., 0.);
                    assert_ne!(contact, before);
                    geometry.pseudo.brep_mut().vertex_mut(start)?.point = contact;
                    let classified = |v| {
                        let mut cc =
                            CurveClassification::with_curve_interval(&*kernel, curve, span, 1e-6);
                        cc.set_fillet_data(Some(curve), true);
                        cc.at_mut(0)
                            .unwrap()
                            .start
                            .set_class_object(Pc::Vertex, Some(v));
                        cc
                    };
                    let rail_class = classified(FilletObject::Topology(
                        FilletBody::Pseudo,
                        EntityRef::Vertex(start),
                    ));
                    // An unrelated vertex at the very same point can
                    // still move to a solved contact within its zone.
                    let unrelated = geometry
                        .with_edit(InsertionBody::Target, |body, _| body.add_vertex(before))?;
                    for (to, expected) in [(survivor, before), (unrelated, contact)] {
                        crate::intersect::curve_class::p7::set_do_filleting_geometry_mut(
                            kernel,
                            geometry,
                            0,
                            &classified(at(EntityRef::Vertex(to))),
                            Some(&rail_class),
                            1,
                        )?;
                        assert_eq!(geometry.target.vertex(to)?.point, expected);
                    }
                } else {
                    *cc.at_mut(0)? = a;
                    cc.insert_at(k, 1, b)?;
                }
                let before = cc.intervals().to_vec();
                resolve_rail_span(geometry, kernel, face, &mut cc)?;
                Ok((before, cc.intervals().to_vec(), [entry, exit], [p, q]))
            })
            .unwrap()
    }

    #[test]
    fn a_single_exit_interval_keeps_its_rail_when_the_grid_vertex_is_consumed() {
        let (before, after, _, _) = repaired_with(
            |rail, grid, _| {
                Some(RailGrid {
                    curve: FilletObject::Curve(FilletBody::Pseudo, rail),
                    vertex: grid,
                })
            },
            true,
            true,
        );
        assert_eq!(before.len(), 1);
        assert_eq!(before, after);
    }

    /// Control: the merge names the corner as the grid of the rail's round
    /// (`FilletSolver::grid_end`). The Join's and the rollover's contacts give
    /// one span on the face from the entry seam to the exit seam. The merge reads
    /// its ends on the seams.
    #[test]
    fn a_rail_split_at_its_rounds_grid_is_one_span_between_the_seams() {
        let (before, after, [entry, exit], [p, q]) = repaired(|rail, grid, _| {
            Some(RailGrid {
                curve: FilletObject::Curve(FilletBody::Pseudo, rail),
                vertex: grid,
            })
        });
        assert_eq!(before.len(), 2, "fixture: split at the corner");
        let [span] = after.as_slice() else {
            panic!("{after:?}");
        };
        let at = |e| Some(FilletObject::Topology(FilletBody::Target, e));
        assert_eq!(span.start.point_class(), Pc::Edge);
        assert_eq!(span.start.object(), at(EntityRef::Edge(entry)));
        assert_eq!(span.end.point_class(), Pc::Edge);
        assert_eq!(span.end.object(), at(EntityRef::Edge(exit)));
        assert_eq!(span.mid.point_class(), Pc::Face);
        assert_eq!(
            (span.interval.min(), span.interval.max()),
            (before[0].interval.min(), before[1].interval.max())
        );
        assert_eq!((span.start.sss_point(), span.end.sss_point()), (p, q));
    }

    /// Failure: the same split at an ordinary corner, one that is not the grid of the
    /// rail's round, keeps the face query's intervals for the merge: no grid named
    /// (a round at no grid), another corner of the face named, or the corner named
    /// for another curve.
    #[test]
    fn a_rail_split_at_an_ordinary_corner_keeps_the_face_querys_intervals() {
        let named = [
            repaired(|_, _, _| None),
            repaired(|rail, _, other| {
                Some(RailGrid {
                    curve: FilletObject::Curve(FilletBody::Pseudo, rail),
                    vertex: other,
                })
            }),
            repaired(|rail, grid, _| {
                Some(RailGrid {
                    curve: FilletObject::IntermediateCurve(rail),
                    vertex: grid,
                })
            }),
        ];
        for (i, (before, after, _, _)) in named.iter().enumerate() {
            assert_eq!(before.len(), 2, "fixture {i}: split at the corner");
            assert_eq!(after, before, "{i}");
        }
    }

    /// Failure: at the grid of the rail's round, a rollover split that names the exit seam
    /// by its class alone, with no solved parameter on it, gives no contact to end the span
    /// at. The face query's split at the grid stays for the merge. Control: the same
    /// fixture with the parameter stored is one span.
    #[test]
    fn a_rollover_split_without_its_solved_parameter_keeps_the_face_querys_intervals() {
        let at_grid = |rail: EdgeId, grid: VertexId, _: VertexId| {
            Some(RailGrid {
                curve: FilletObject::Curve(FilletBody::Pseudo, rail),
                vertex: grid,
            })
        };
        let (_, solved, _, _) = repaired_with(at_grid, true, false);
        assert_eq!(solved.len(), 1, "control: {solved:?}");
        let (before, after, [_, exit], _) = repaired_with(at_grid, false, false);
        assert_eq!(before.len(), 2, "fixture: split at the corner");
        assert_eq!(after, before);
        // the merge still meets the grid vertex inside the rail, the exit seam beyond it
        let on_exit = FilletObject::Topology(FilletBody::Target, EntityRef::Edge(exit));
        assert_eq!(after[0].end.point_class(), Pc::Vertex);
        assert_eq!(after[1].end.object(), Some(on_exit));
    }

    /// A box with one edge rounded. Its first rail becomes a quadratic from
    /// one seam (the entry) of a corner of its face to the other (the exit),
    /// with its control point at `control` in the corner's frame (the two
    /// ends from the corner). The rollover is solved on the exit and the
    /// Join on the entry, or on the corner's third edge, which is not on the
    /// face, when `join_on_face` is false. The face query's two intervals are
    /// those in the review: the entry side Unknown up to the grid vertex, the
    /// exit side on the face. The merge names the corner as the grid of the
    /// rail's round ([`RailGrid`]). Returns the classification before and after
    /// [`resolve_rail_span`] and [`span_beside_corner`], and the face, entry and exit handles.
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
                // Both processed mates lie beyond their seam contacts.
                // This lets the second classification pass consider the
                // same intervals after the first pass declines.
                for (v, p) in [(start.unwrap(), from), (end.unwrap(), to)] {
                    use crate::blend::fillet_geom::p1::{FilStatus, FilletVertex};
                    let mate = pseudo.brep_mut().add_vertex(p + (p - corner))?;
                    let mut record = FilletVertex::new(k, None);
                    record.set_status(FilStatus::Processed);
                    pseudo.insert_fillet_vertex(mate, record);
                    let endpoint = pseudo.fillet_vertex_mut(v)?;
                    endpoint.set_mate(0, Some(mate));
                    endpoint.set_mate(1, None);
                }
                let joined = pseudo.fillet_vertex_mut(start.unwrap())?;
                joined.set_point_class(Pc::Edgeuse, Some(EntityRef::Edgeuse(side)));
                joined.set_original_t_param(t_entry);
                // the rollover split as the solver records it (`set_up_rail_point`): class,
                // then the exit seam's parameter at `to` (setting the class unsets it)
                let rollover = pseudo.fillet_vertex_mut(end.unwrap())?;
                rollover.set_point_class(Pc::Edge, Some(EntityRef::Edge(exit)));
                rollover.set_original_t_param(t_exit);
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
                geometry.set_rail_grid(Some(RailGrid {
                    curve: handle,
                    vertex: grid,
                }));
                resolve_rail_span(geometry, k, face, &mut cc)?;
                span_beside_corner(geometry, k, face, &mut cc)?;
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
}
