//! solidcore's face and edge picks ([`FacePicks`]): the calls of this crate's topology and
//! surface-kind modules, unchanged.

use solidcore_record::Vec3;
use solidcraft_geom::Mesh;
use solidcraft_kernel_api::picks::{CylinderFace, EdgeCircle, FacePicks};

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

    fn cylinder_face_at(&self, body: &Body, p: Vec3) -> Option<CylinderFace> {
        crate::topo::cylinder_face_at(body, p)
    }

    fn cylinder_face(&self, body: &Body, mesh: &Mesh, face: usize) -> Option<CylinderFace> {
        crate::topo::cylinder_face(body, mesh, face)
    }

    fn cone_face(&self, body: &Body, face: usize) -> Option<(CylinderFace, f64)> {
        crate::topo::cone_face(body, face)
    }

    fn cylinder_end_at(&self, body: &Body, p: Vec3) -> Option<CylinderFace> {
        crate::topo::cylinder_end_at(body, p)
    }

    fn material_in_ring(&self, body: &Body, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool> {
        crate::topo::material_in_ring(body, c, r_in, r_out, along)
    }
}
