//! Queries on the authored triangles of a mesh body's facet group.
//! These are model queries only for mesh bodies, never substitutes for B-rep queries.

use crate::simplify::nearest::closest_on_triangle;
use crate::vec_geom::Vec3Geom as _;
use cad_mesh::Mesh;
use cad_values::Vec3;

/// An authored vertex of the group; malformed triangles are skipped.
pub fn point(mesh: &Mesh, face: usize) -> Option<Vec3> {
    triangles(mesh, face).map(|[a, _, _]| a).next()
}

/// Distance to the group's triangles, or infinity when none are readable.
pub fn distance(mesh: &Mesh, face: usize, at: Vec3) -> f64 {
    triangles(mesh, face)
        .map(|[a, b, c]| closest_on_triangle(at, a, b, c).dist(at))
        .fold(f64::INFINITY, f64::min)
}

fn triangles(mesh: &Mesh, face: usize) -> impl Iterator<Item = [Vec3; 3]> + '_ {
    mesh.triangles
        .iter()
        .zip(&mesh.tri_face)
        .filter(move |(_, group)| **group as usize == face)
        .filter_map(|(triangle, _)| mesh.tri(triangle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mesh_facet_queries_use_only_the_requested_group() {
        let mesh = Mesh {
            positions: vec![
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(0.0, 4.0, 0.0),
                Vec3::new(0.0, 0.0, 3.0),
            ],
            triangles: vec![[99, 1, 2], [0, 1, 2], [3, 1, 2]],
            tri_face: vec![7, 7, 8],
            ..Default::default()
        };
        assert_eq!(point(&mesh, 7), Some(Vec3::ZERO));
        assert_eq!(distance(&mesh, 7, Vec3::new(1.0, 1.0, 3.0)), 3.0);
        assert_eq!(distance(&mesh, 8, Vec3::new(0.0, 0.0, 3.0)), 0.0);
        assert_eq!(point(&mesh, 9), None);
        assert_eq!(distance(&mesh, 9, Vec3::ZERO), f64::INFINITY);
    }
}
