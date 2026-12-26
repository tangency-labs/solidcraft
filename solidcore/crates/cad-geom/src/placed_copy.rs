//! A display mesh placed again: whether one mesh is another moved by a placement, and the moved
//! coordinates of one that is.
//!
//! Not upstream (SolidCraft's saved display meshes keep a part placed many times once, with each
//! copy's placement). For looking at only: nothing here decides anything about a model.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_mesh::Mesh;
use cad_values::Vec3;

use crate::affine::{self, Matrix};

/// How far a moved vertex may lie from the copy's, as a fraction of the mesh's largest side (of
/// one millimetre for a smaller mesh): far above the rounding of a placement, far below anything
/// a picture shows.
pub const PLACED_COPY_TOLERANCE: f64 = 1e-6;

/// How far a turned shading normal may lie from the copy's, per coordinate: normals have length
/// one, whatever the mesh's size.
pub const PLACED_COPY_NORMAL_TOLERANCE: f64 = 1e-6;

/// Whether `copy` is `of` moved by `placement`: the same triangles over as many vertices, every
/// vertex of `of` under `placement` within [`PLACED_COPY_TOLERANCE`] of the copy's own, per
/// coordinate, and every vertex normal of `of` under the placement's linear part within
/// [`PLACED_COPY_NORMAL_TOLERANCE`] of the copy's, so the copy is shaded as its own mesh is. The
/// vertex tolerance follows the mesh's size, not where it lies. An empty mesh, or one with a
/// coordinate that is not finite, is no copy.
#[must_use]
pub fn mesh_is_placed_copy(of: &Mesh, copy: &Mesh, placement: &Matrix) -> bool {
    if of.positions.is_empty()
        || of.positions.len() != copy.positions.len()
        || of.normals.len() != copy.normals.len()
        || of.triangles != copy.triangles
    {
        return false;
    }
    let (mut low, mut high) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &of.positions {
        for (axis, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            if let (Some(l), Some(h)) = (low.get_mut(axis), high.get_mut(axis)) {
                *l = l.min(v);
                *h = h.max(v);
            }
        }
    }
    let size = low
        .iter()
        .zip(&high)
        .map(|(l, h)| h - l)
        .fold(0.0, f64::max);
    if !size.is_finite() {
        return false;
    }
    let tolerance = PLACED_COPY_TOLERANCE * size.max(1.0);
    let linear = linear_part(placement);
    let follows = |map: &Matrix, from: &[Vec3], to: &[Vec3], tolerance: f64| {
        from.iter().zip(to).all(|(a, b)| {
            let moved = affine::apply_point(map, [a.x, a.y, a.z]);
            moved
                .iter()
                .zip([b.x, b.y, b.z])
                .all(|(m, c)| (m - c).abs() <= tolerance)
        })
    };
    follows(placement, &of.positions, &copy.positions, tolerance)
        && follows(
            &linear,
            &of.normals,
            &copy.normals,
            PLACED_COPY_NORMAL_TOLERANCE,
        )
}

/// `placement` without its translation: what it does to a direction.
fn linear_part(placement: &Matrix) -> Matrix {
    let mut linear = *placement;
    linear[3] = [0.0, 0.0, 0.0, 1.0];
    linear
}

/// `points`, three coordinates a point, each under `placement`. Coordinates past the last whole
/// point are left out.
#[must_use]
pub fn placed_points(placement: &Matrix, points: &[f64]) -> Vec<f64> {
    points
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|p| affine::apply_point(placement, *p))
        .collect()
}

/// `directions`, three coordinates a direction, each under the linear part of `placement` (its
/// translation left out): a rigid placement keeps their lengths. Coordinates past the last whole
/// direction are left out.
#[must_use]
pub fn placed_directions(placement: &Matrix, directions: &[f64]) -> Vec<f64> {
    placed_points(&linear_part(placement), directions)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter turn about Z, then a move by `by`.
    fn turned_and_moved(by: [f64; 3]) -> Matrix {
        [
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [by[0], by[1], by[2], 1.0],
        ]
    }

    fn triangle(at: [f64; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        for [x, y, z] in [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 20.0, 5.0]] {
            mesh.positions
                .push(Vec3::new(at[0] + x, at[1] + y, at[2] + z));
        }
        mesh.triangles.push([0, 1, 2]);
        mesh
    }

    fn moved(mesh: &Mesh, m: &Matrix) -> Mesh {
        let mut out = mesh.clone();
        for p in &mut out.positions {
            let [x, y, z] = affine::apply_point(m, [p.x, p.y, p.z]);
            *p = Vec3::new(x, y, z);
        }
        out
    }

    #[test]
    fn a_mesh_moved_by_the_placement_is_its_copy_far_from_the_origin_too() {
        for at in [[0.0, 0.0, 0.0], [2.0e6, -3.0e6, 1.0e6]] {
            let of = triangle(at);
            let m = turned_and_moved([40.0, -7.0, 3.0]);
            let copy = moved(&of, &m);
            assert!(mesh_is_placed_copy(&of, &copy, &m), "{at:?}");
            // Another placement, a hair past the tolerance of a 20 mm mesh, is not this copy's.
            let off = turned_and_moved([40.0 + 1e-4, -7.0, 3.0]);
            assert!(!mesh_is_placed_copy(&of, &copy, &off), "{at:?}");
            // Rounding of the copy's own coordinates is within it.
            let near = turned_and_moved([40.0 + 1e-9, -7.0, 3.0]);
            assert!(mesh_is_placed_copy(&of, &copy, &near), "{at:?}");
        }
    }

    #[test]
    fn other_triangles_vertex_counts_and_bad_numbers_are_no_copy() {
        let of = triangle([0.0; 3]);
        let m = affine::IDENTITY;
        let mut turned = of.clone();
        turned.triangles = vec![[0, 2, 1]];
        assert!(!mesh_is_placed_copy(&of, &turned, &m));
        let mut longer = of.clone();
        longer.positions.push(Vec3::new(1.0, 1.0, 1.0));
        assert!(!mesh_is_placed_copy(&of, &longer, &m));
        assert!(!mesh_is_placed_copy(&Mesh::default(), &Mesh::default(), &m));
        let mut bad = m;
        bad[3][0] = f64::NAN;
        assert!(!mesh_is_placed_copy(&of, &of, &bad));
        let mut endless = of.clone();
        endless.positions[0] = Vec3::new(f64::INFINITY, 0.0, 0.0);
        assert!(!mesh_is_placed_copy(&endless, &endless, &m));
    }

    #[test]
    fn a_copy_is_shaded_as_its_own_mesh_is() {
        let mut of = triangle([5.0, 6.0, 7.0]);
        of.normals = vec![
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ];
        let m = turned_and_moved([40.0, -7.0, 3.0]);
        // (x, y, z) turns to (-y, x, z): the normals turn with the mesh and do not move.
        let mut copy = moved(&of, &m);
        copy.normals = vec![
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
        ];
        assert!(mesh_is_placed_copy(&of, &copy, &m));
        // The same vertices and triangles shaded another way are another mesh.
        let mut smooth = copy.clone();
        smooth.normals[1] = Vec3::new(0.0, 0.6, 0.8);
        assert!(!mesh_is_placed_copy(&of, &smooth, &m));
        let mut unturned = copy.clone();
        unturned.normals = of.normals.clone();
        assert!(!mesh_is_placed_copy(&of, &unturned, &m));
        let mut flat = copy.clone();
        flat.normals.clear();
        assert!(!mesh_is_placed_copy(&of, &flat, &m));
    }

    #[test]
    fn points_move_and_directions_only_turn() {
        let m = turned_and_moved([5.0, 6.0, 7.0]);
        assert_eq!(
            placed_points(&m, &[1.0, 0.0, 0.0, 0.0, 2.0, 3.0, 9.0]),
            [5.0, 7.0, 7.0, 3.0, 6.0, 10.0]
        );
        assert_eq!(
            placed_directions(&m, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0]),
            [0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
        );
    }
}
