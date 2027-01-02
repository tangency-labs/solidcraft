//! Queries on the authored triangles of a mesh body's facet group.
//! These are model queries only for mesh bodies, never substitutes for B-rep queries.

use crate::simplify::nearest::closest_on_triangle;
use crate::vec_geom::Vec3Geom as _;
use cad_mesh::Mesh;
use cad_values::Vec3;

/// An undirected side of the stored triangles with one or more than two uses.
#[derive(Clone, Copy, Debug)]
pub struct UnpairedSide {
    /// Indices in the shared vertex array, in increasing order.
    pub vertices: [u32; 2],
    /// Number of triangles using this side, in either direction.
    pub uses: usize,
    /// Midpoint in the frame of the supplied points.
    pub middle: Vec3,
    /// Distance between its endpoints.
    pub length: f64,
}

/// Visit open and crowded sides in vertex order. Count before visiting: a later
/// triangle can pair an apparently open side or give a paired side a third use.
/// The caller may retain a bounded sample while counting the whole result.
///
/// Returns false for a stop or unreadable mesh. Discard any partial report then.
pub fn unpaired_sides(
    points: &[Vec3],
    triangles: &[[u32; 3]],
    stopped: impl Fn() -> bool,
    mut visit: impl FnMut(UnpairedSide),
) -> bool {
    let mut counts = std::collections::BTreeMap::new();
    for &[a, b, c] in triangles {
        if stopped() || a == b || b == c || c == a {
            return false;
        }
        for (i, j) in [(a, b), (b, c), (c, a)] {
            if !points.get(i as usize).is_some_and(|p| p.is_finite()) {
                return false;
            }
            *counts.entry([i.min(j), i.max(j)]).or_insert(0_usize) += 1;
        }
    }
    for (vertices, uses) in counts {
        if stopped() {
            return false;
        }
        if uses == 2 {
            continue;
        }
        let [Some(a), Some(b)] = vertices.map(|i| points.get(i as usize).copied()) else {
            return false;
        };
        let length = a.dist(b);
        if !length.is_finite() {
            return false;
        }
        visit(UnpairedSide {
            vertices,
            uses,
            middle: a.lerp(b, 0.5),
            length,
        });
    }
    !stopped()
}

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
    fn unpaired_sides_count_distinct_indices_in_both_directions() {
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z, Vec3::Y];
        let triangles = [[1, 0, 2], [0, 1, 3], [0, 1, 4]];
        let mut sides = Vec::new();
        assert!(unpaired_sides(
            &points,
            &triangles,
            || false,
            |s| sides.push(s)
        ));
        assert_eq!(sides.len(), 7);
        let first = sides[0];
        assert_eq!((first.vertices, first.uses), ([0, 1], 3));
        assert_eq!(first.middle, Vec3::new(0.5, 0.0, 0.0));
        assert!((first.length - 1.0).abs() < f64::EPSILON);
        assert!(sides[1..].iter().all(|s| s.uses == 1));
        assert!(unpaired_sides(
            &points,
            &triangles[..2],
            || false,
            |s| assert_ne!(s.vertices, [0, 1])
        ));
    }

    #[test]
    fn unpaired_sides_stop_in_either_pass_and_refuse_missing_points() {
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let tri = [[0, 1, 2]];
        let visits = std::cell::Cell::new(0);
        let seen = |_| visits.set(visits.get() + 1);
        assert!(!unpaired_sides(&points, &tri, || true, seen));
        assert!(!unpaired_sides(&points, &[[0, 1, 3]], || false, seen));
        assert_eq!(visits.get(), 0);
        assert!(!unpaired_sides(&points, &tri, || visits.get() > 0, seen));
        assert_eq!(visits.get(), 1);
    }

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
