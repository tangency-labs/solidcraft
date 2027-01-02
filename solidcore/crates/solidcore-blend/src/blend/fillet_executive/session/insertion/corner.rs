//! Corner insertion on the same retained intersector and bodies as geometry insertion.

use super::geometry::{InsertionBody, SurfaceBinding};
use super::live::{LiveCurveBinding, LiveGeometryInsertion};
use super::FaceMarker;
use crate::blend::fillet_corner::p1::CornerInsertionContext;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::session::FilletObject;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletCornerId};
use crate::blend::fillet_geom::p4::IntersectionTopologyContext;
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::math::{Point3, Vec3};
use crate::query::api_queries::face_bounding_box;
use crate::query::face::p1::point_on_face;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{edge, face, Brep, EdgeId, FaceId};

const OP: &str = "blend::fillet_executive::session::insertion::corner";

/// Origin and unit normal of planar `face` in `target`, or `None` if non-planar.
fn planar_face(target: &Brep, face_id: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surf) = face::p2::surface(target, face_id)? else {
        return Ok(None);
    };
    let SurfaceKind::Plane(p) = surf.kind() else {
        return Ok(None);
    };
    let (origin, normal, _) = p.is_planar();
    let Ok(unit) = normal.unitize() else {
        return Ok(None);
    };
    Ok(Some((origin, unit)))
}

impl LiveGeometryInsertion<'_> {
    pub(super) fn insert_corner(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        id: FilletCornerId,
    ) -> Result<()> {
        let corners = self.corners;
        let index =
            usize::try_from(id.0).map_err(|_| super::super::invalid("corner index overflow"))?;
        let corner = corners
            .get(index)
            .ok_or_else(|| super::super::invalid("actual insertion corner absent"))?;
        corner.insert_intersection_topology_with_context(pseudo, target, self)?;
        self.insert_corner_coplanar_continuations(pseudo, target, corner)
    }

    /// (tangency-labs/solidcraft#44096) When a corner cap edge spans across one or more coplanar
    /// split faces of its recorded `original_face` (e.g. a foot round rolling across a split floor
    /// onto a slot's near edge), `insert_intersection_topology_with_context` only merges the edge
    /// into `original_face`, leaving the unmated remainder on the coplanar split pieces uncut.
    /// Continue merging any remaining unmated in-plane lamina edges of the cap face into those
    /// coplanar split pieces so the trim loop closes cleanly.
    fn insert_corner_coplanar_continuations(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        corner: &FilletCorner,
    ) -> Result<()> {
        let has_rolled_round = self.solvers.iter().flatten().any(|s| {
            let b = s.base();
            b.chamfer.is_none()
                && (b.rolled_faces.iter().any(Option::is_some)
                    || b.rolled_edges.iter().any(Option::is_some))
        });
        if !has_rolled_round {
            return Ok(());
        }
        let tol = target.tolerance();
        let mut pairs: Vec<(FaceId, FaceId)> = Vec::new();
        for &rail in &corner.edges {
            let record = pseudo.fillet_edge(rail)?;
            let Some(orig_face) = record.original_face() else {
                continue;
            };
            for &mapped in &record.fillet_brep_edges() {
                if self.intermediate.edge(mapped).is_err() {
                    continue;
                }
                let faces = edge::faces(self.intermediate, mapped, None)?;
                if let [managed_face] = faces.as_slice() {
                    let pair = (orig_face, *managed_face);
                    if !pairs.contains(&pair) {
                        pairs.push(pair);
                    }
                }
            }
        }
        for (orig_face, managed_face) in pairs {
            if target.face(orig_face).is_err() || self.intermediate.face(managed_face).is_err() {
                continue;
            }
            let Some((o0, n0)) = planar_face(target, orig_face)? else {
                continue;
            };
            // Walk smooth coplanar neighbor faces on `target`.
            let mut visited = vec![orig_face];
            let mut coplanar: Vec<FaceId> = Vec::new();
            let mut stack = vec![orig_face];
            while let Some(cur) = stack.pop() {
                if coplanar.len() >= 64 {
                    break;
                }
                for e in face::p4::edges(target, cur, None, false, None)? {
                    let Some((tangent, _)) =
                        ignored(test_manifold_tangent_rollover(self.k, target, e, 1e-3))?
                    else {
                        continue;
                    };
                    if !tangent {
                        continue;
                    }
                    let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != cur)
                    else {
                        continue;
                    };
                    if visited.contains(&beyond) {
                        continue;
                    }
                    let Some((o1, n1)) = planar_face(target, beyond)? else {
                        continue;
                    };
                    if n0.cross(n1).length() > 1e-6 || (o1 - o0).dot(n0).abs() > tol {
                        continue;
                    }
                    visited.push(beyond);
                    coplanar.push(beyond);
                    stack.push(beyond);
                }
            }
            if coplanar.is_empty() {
                continue;
            }
            let mut tried: Vec<(EdgeId, FaceId)> = Vec::new();
            for _ in 0..64 {
                let mut next_merge: Option<(EdgeId, FaceId)> = None;
                let cap_edges =
                    face::p4::edges(self.intermediate, managed_face, None, false, None)?;
                'edge_search: for cap_edge in cap_edges {
                    if self
                        .ti
                        .other_mate(Some(FilletObject::IntermediateTopology(EntityRef::Edge(
                            cap_edge,
                        ))))
                        .is_some()
                    {
                        continue;
                    }
                    if edge::faces(self.intermediate, cap_edge, None)?.len() != 1 {
                        continue;
                    }
                    let Some(crv) = edge::curve(self.intermediate, cap_edge)? else {
                        continue;
                    };
                    let ivl = edge::interval(self.intermediate, cap_edge)?;
                    let etol = tol.max(edge::tolerance(self.intermediate, cap_edge)?);
                    let p0 = crv.evaluate_point(self.k, ivl.min())?;
                    let pm = crv.evaluate_point(self.k, ivl.evaluate(0.5))?;
                    let p1 = crv.evaluate_point(self.k, ivl.max())?;
                    if (p0 - o0).dot(n0).abs() > etol
                        || (pm - o0).dot(n0).abs() > etol
                        || (p1 - o0).dot(n0).abs() > etol
                    {
                        continue;
                    }
                    for &piece in &coplanar {
                        if target.face(piece).is_err() || tried.contains(&(cap_edge, piece)) {
                            continue;
                        }
                        let bbox = face_bounding_box(self.k, target, piece, false)?;
                        if bbox.contains_point(pm, etol)
                            && point_on_face(self.k, target, piece, pm, etol)?.is_some()
                        {
                            next_merge = Some((cap_edge, piece));
                            break 'edge_search;
                        }
                    }
                }
                let Some((cap_edge, piece)) = next_merge else {
                    break;
                };
                tried.push((cap_edge, piece));
                let curve = LiveGeometryInsertion::capture_managed_curve(self, cap_edge)?;
                self.with_corner_face_scope(target, piece, |context, target, marker| {
                    context.merge_corner_curve(pseudo, target, piece, curve.as_ref(), cap_edge)?;
                    context.update_corner_topology(pseudo, target, marker, piece)?;
                    let surface = context.capture_managed_surface(managed_face)?;
                    context.register_bound_intersection(target, piece, surface.as_ref())
                })?;
            }
        }
        Ok(())
    }
}

impl CornerInsertionContext for LiveGeometryInsertion<'_> {
    type CurveBinding = LiveCurveBinding;
    type SurfaceBinding = SurfaceBinding;
    type FaceMarker = FaceMarker;

    fn begin_corner(&mut self) -> Result<()> {
        // The actual executive intersector is already borrowed by this context.
        Ok(())
    }
    fn capture_managed_curve(&mut self, edge: EdgeId) -> Result<Option<LiveCurveBinding>> {
        LiveGeometryInsertion::capture_managed_curve(self, edge)
    }
    fn capture_pseudo_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        edge: EdgeId,
    ) -> Result<Option<LiveCurveBinding>> {
        LiveGeometryInsertion::capture_pseudo_curve(self, pseudo, edge)
    }
    fn attribute_edges(&self) -> Result<Vec<EdgeId>> {
        IntersectionTopologyContext::attribute_edges(self)
    }
    fn has_attribute_edge(&self, edge: EdgeId) -> Result<bool> {
        IntersectionTopologyContext::has_attribute_edge(self, edge)
    }
    fn managed_edge_faces(&self, edge: EdgeId) -> Result<Vec<FaceId>> {
        edge::faces(self.intermediate, edge, None)
    }
    fn with_corner_face_scope<T>(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        body: impl FnOnce(&mut Self, &mut Brep, &FaceMarker) -> Result<T>,
    ) -> Result<T> {
        self.marker_scope(target, face, 780, false, body)
    }
    fn merge_corner_curve(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        face: FaceId,
        curve: &Option<LiveCurveBinding>,
        managed_edge: EdgeId,
    ) -> Result<()> {
        LiveGeometryInsertion::merge_corner_curve(
            self,
            pseudo,
            target,
            face,
            curve.as_ref(),
            managed_edge,
        )
    }
    fn update_corner_topology(
        &mut self,
        pseudo: &mut FilletBrep,
        target: &mut Brep,
        marker: &FaceMarker,
        face: FaceId,
    ) -> Result<()> {
        self.update_changes(pseudo, target, marker, face)
    }
    fn capture_managed_surface(&mut self, face: FaceId) -> Result<Option<SurfaceBinding>> {
        LiveGeometryInsertion::capture_managed_surface(self, face)
    }
    fn register_bound_intersection(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        surface: &Option<SurfaceBinding>,
    ) -> Result<()> {
        LiveGeometryInsertion::register_bound_intersection(self, target, face, surface.as_ref())
    }
    fn register_blending_intersection(
        &mut self,
        target: &mut Brep,
        face: FaceId,
        _surface: &Surface,
        surface_face: Option<FaceId>,
    ) -> Result<()> {
        // The patch surface is owned by the fillet-B-rep face MakeFaceBrep built on it.
        let surface_face = surface_face.ok_or_else(|| {
            SolidError::invalid_input(OP, "corner patch surface without fillet B-rep face")
        })?;
        // The fillet stitch's lamina-sliver removal can delete that face (and with it
        // the surface it owns) before insertion. Upstream `m_vSurfaces[jj]` then
        // dangles and `RegisterExistingSSI` only stores the pointer, so the entry
        // never matches a live face's surface: register it under the destroyed
        // face's handle, which no face loop queries. A deleted face's record has left
        // the arena (`DeleteFace`); a face off the list whose record remains counts as
        // deleted when it no longer holds a surface.
        if !self.intermediate.face_list().contains(&surface_face)
            && self
                .intermediate
                .faces()
                .get(surface_face)
                .is_none_or(|f| f.surface.is_none())
        {
            return self.register_bound_handle(
                target,
                face,
                Some(FilletObject::FaceSurface(
                    InsertionBody::Intermediate,
                    surface_face,
                )),
            );
        }
        let patch = LiveGeometryInsertion::capture_managed_surface(self, surface_face)?
            .ok_or_else(|| SolidError::invalid_input(OP, "corner patch face without surface"))?;
        LiveGeometryInsertion::register_bound_intersection(self, target, face, Some(&patch))
    }
}
