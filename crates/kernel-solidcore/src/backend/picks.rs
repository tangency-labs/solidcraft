//! solidcore's face and edge picks ([`FacePicks`]): the calls of this crate's topology,
//! surface-kind, curvature-comb and split-face modules, unchanged.

use solidcore_record::Vec3;
use solidcraft_kernel_api::picks::{CylinderFace, EdgeBeside, EdgeCircle, FacePicks, PieceSides};

use super::Solidcore;
use crate::Result;
use crate::body::Body;

impl FacePicks for Solidcore {
    fn face_edge_indices(&self, body: &Body, face: usize) -> Vec<usize> {
        crate::surface_kind::face_edge_indices(body, face)
    }

    fn edge_circle(&self, body: &Body, edge: usize) -> Option<EdgeCircle> {
        crate::surface_kind::edge_circle(body, edge)
    }

    fn cylinder_between_rims(&self, body: &Body, face: usize) -> Option<CylinderFace> {
        crate::topo::cylinder_between_rims(body, face)
    }

    fn flat_hole_support(&self, body: &Body, face: usize, near: Vec3) -> Option<solidcraft_kernel_api::picks::FlatHoleSupport> {
        use solidcore_ops::hole_support::{HoleSide, RimArc, flat_support, joined_rim, whole_rim};
        let array = |p: Vec3| [p.x, p.y, p.z];
        let value = |[x, y, z]: [f64; 3]| Vec3::new(x, y, z);
        let topology = body.topology();
        let tolerance = body.tolerance().max(1e-6);
        // A rim cut where the seams of its two faces end is one rim, read once for a face, at the
        // first of its edges that bounds the face: a wall in two halves has a piece of it on each.
        let in_pieces = |edge: usize, edges: &[usize]| {
            let pieces = crate::topo::whole_edge(body, edge);
            if pieces.len() < 2 || pieces.iter().find(|piece| edges.contains(piece)) != Some(&edge) {
                return None;
            }
            let arc = |&piece: &usize| {
                let c = crate::surface_kind::edge_circle(body, piece)?;
                Some(RimArc { start: array(c.start), center: array(c.center), radius: c.radius, angle: c.angle })
            };
            joined_rim(edge, &pieces.iter().map(arc).collect::<Option<Vec<_>>>()?, tolerance)
        };
        let support = flat_support(
            face,
            array(near),
            tolerance,
            |f| {
                let edges = crate::surface_kind::face_edge_indices(body, f);
                edges
                    .iter()
                    .filter_map(|&edge| {
                        let c = crate::surface_kind::edge_circle(body, edge)?;
                        // Read only whole circular rims: one closed edge, or the pieces of one.
                        whole_rim(edge, [array(c.start), array(c.end)], array(c.center), c.radius, tolerance).or_else(|| in_pieces(edge, &edges))
                    })
                    .collect()
            },
            |edge, f| topology.edge_uses(edge)?.map(|u| u.face as usize).find(|&g| g != f),
            |f| {
                if let Some((cone, _)) = crate::topo::cone_face(body, f).filter(|(c, _)| c.internal) {
                    return Some(HoleSide::WideningCone(array(*cone.axis)));
                }
                match crate::surface_kind::face_surface(body, f)? {
                    solidcraft_kernel_api::face_surface::FaceSurface::Plane { normal, .. } => Some(HoleSide::Plane(array(*normal))),
                    _ => None,
                }
            },
        )?;
        Some(solidcraft_kernel_api::picks::FlatHoleSupport {
            face: support.face,
            point: value(support.point),
            centre: value(support.center),
            outward: value(support.outward),
            radius: support.radius,
            widened: support.widened,
        })
    }

    fn cylinder_face_at(&self, body: &Body, p: Vec3) -> Option<CylinderFace> {
        crate::topo::cylinder_face_at(body, p)
    }

    fn cylinder_face(&self, body: &Body, face: usize) -> Option<CylinderFace> {
        crate::topo::cylinder_face(body, face)
    }

    fn exact_cylinder_face(&self, body: &Body, face: usize) -> Option<CylinderFace> {
        crate::topo::exact_cylinder_face(body, face)
    }

    fn cone_face(&self, body: &Body, face: usize) -> Option<(CylinderFace, f64)> {
        crate::topo::cone_face(body, face)
    }

    fn end_opening(&self, body: &Body, centre: Vec3, axis: Vec3, radius: f64, bore: bool) -> Option<solidcraft_kernel_api::EndOpening> {
        crate::topo::end_opening(body, centre, axis, radius, bore)
    }

    fn cylinder_end_at(&self, body: &Body, p: Vec3) -> Option<CylinderFace> {
        crate::topo::cylinder_end_at(body, p)
    }

    fn material_in_ring(&self, body: &Body, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool> {
        crate::topo::material_in_ring(body, c, r_in, r_out, along)
    }

    fn comb_edge_near(&self, body: &Body, at: Vec3) -> Result<Option<(f64, usize)>> {
        crate::curvature_comb::comb_edge_near(body, at)
    }

    fn edge_closest_point(&self, body: &Body, edge: usize, at: Vec3) -> Result<Option<Vec3>> {
        crate::curvature_comb::edge_closest_point(body, edge, at)
    }

    fn edge_distance(&self, body: &Body, edge: usize, at: Vec3) -> Result<Option<f64>> {
        crate::curvature_comb::edge_distance(body, edge, at)
    }

    fn edge_beside(&self, body: &Body, edge: usize, at: Vec3) -> Result<Option<EdgeBeside>> {
        crate::curvature_comb::edge_beside(body, edge, at)
    }

    fn edge_middle(&self, body: &Body, edge: usize) -> Result<Option<Vec3>> {
        crate::curvature_comb::edge_middle(body, edge)
    }

    fn edge_middle_offset(&self, body: &Body, edge: usize, other: &Body) -> Result<Option<f64>> {
        crate::curvature_comb::edge_middle_offset(body, edge, other)
    }

    fn split_piece_sides(&self, split: &Body, faces: &[usize], tool: &crate::SplitTool<'_>) -> Result<PieceSides> {
        crate::splitface::split_piece_sides(split, faces, tool)
    }
}
