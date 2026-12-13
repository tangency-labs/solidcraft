//! Volume, centre of mass and inertia of a closed triangle mesh, on `[x, y, z]`.
//!
//! Moved from solidcore's `faceted_exchange::mesh`, which re-exports it, so the kernel and an
//! application that measures a mesh without a kernel run one implementation. The arithmetic is
//! the kernel's, operation for operation; solidcore's mesh tests still cover it.

use crate::vector::{add, cross, dot, scaled, sub};
use std::collections::HashSet;

/// Volume and centroidal inertia of a uniformly filled triangle mesh at unit density.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeshMassProperties {
    /// Enclosed volume, independent of winding.
    pub volume: f64,
    /// Center of mass in the input coordinates.
    pub centroid: [f64; 3],
    /// Inertia about the center of mass, in the input axes.
    pub inertia: [[f64; 3]; 3],
}

/// Integrate over an indexed mesh whose edges each occur once in both directions.
/// Returns `None` for missing vertices, non-finite results or volume at most 1e-12.
pub fn closed_mesh_mass_properties<P: Copy + Into<[f64; 3]>>(
    points: &[P],
    triangles: &[[u32; 3]],
) -> Option<MeshMassProperties> {
    let point = |i: u32| points.get(i as usize).map(|p| -> [f64; 3] { (*p).into() });
    // Using a corner keeps both the tetrahedra and the parallel-axis correction
    // on the scale of the part, however far it lies from the coordinate origin.
    let origin = point(triangles.first()?[0])?;
    let mut edges = HashSet::new();
    let mut six = 0.0;
    let mut first = [0.0; 3];
    let mut second = [[0.0; 3]; 3];
    for &[i, j, k] in triangles {
        for edge in [(i, j), (j, k), (k, i)] {
            if !edges.insert(edge) {
                return None;
            }
        }
        let [a, b, c] = [point(i)?, point(j)?, point(k)?].map(|p| sub(p, origin));
        let det = dot(a, cross(b, c));
        let sum = add(add(a, b), c);
        six += det;
        first = add(first, scaled(sum, det));
        // Integral of x xᵀ over (0,a,b,c) = det/120 · (Σ p pᵀ + sum sumᵀ).
        let axes = [
            [a[0], b[0], c[0], sum[0]],
            [a[1], b[1], c[1], sum[1]],
            [a[2], b[2], c[2], sum[2]],
        ];
        for (row, v) in second.iter_mut().zip(axes) {
            for (entry, w) in row.iter_mut().zip(axes) {
                *entry += det / 120.0 * v.iter().zip(w).map(|(x, y)| x * y).sum::<f64>();
            }
        }
    }
    let volume = six.abs() / 6.0;
    if !volume.is_finite()
        || volume <= 1e-12
        || edges.iter().any(|&(i, j)| !edges.contains(&(j, i)))
    {
        return None;
    }
    let quarter = 4.0 * six;
    let local_center = first.map(|f| f / quarter);
    let c = local_center;
    for (row, ci) in second.iter_mut().zip(c) {
        for (entry, cj) in row.iter_mut().zip(c) {
            *entry = six.signum() * *entry - volume * ci * cj;
        }
    }
    let [[xx, xy, xz], [_, yy, yz], [_, _, zz]] = second;
    let inertia = [
        [yy + zz, -xy, -xz],
        [-xy, xx + zz, -yz],
        [-xz, -yz, xx + yy],
    ];
    let centroid = add(origin, local_center);
    centroid
        .iter()
        .chain(inertia.iter().flatten())
        .all(|v| v.is_finite())
        .then_some(MeshMassProperties {
            volume,
            centroid,
            inertia,
        })
}

#[cfg(test)]
mod tests {
    use super::closed_mesh_mass_properties;

    /// The unit cube from (1, 2, 3), as twelve outward triangles.
    fn cube() -> ([[f64; 3]; 8], [[u32; 3]; 12]) {
        let points = [0, 1, 2, 3, 4, 5, 6, 7].map(|i| {
            [
                1.0 + f64::from(i & 1),
                2.0 + f64::from((i >> 1) & 1),
                3.0 + f64::from((i >> 2) & 1),
            ]
        });
        let triangles = [
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 6],
            [5, 7, 6],
            [0, 1, 4],
            [1, 5, 4],
            [2, 6, 3],
            [3, 6, 7],
            [0, 4, 2],
            [2, 4, 6],
            [1, 3, 5],
            [3, 7, 5],
        ];
        (points, triangles)
    }

    #[test]
    fn a_unit_cube_has_unit_volume_its_centre_and_a_sixth_on_the_diagonal() {
        let (points, triangles) = cube();
        let m = closed_mesh_mass_properties(&points, &triangles).unwrap();
        assert!((m.volume - 1.0).abs() < 1e-12);
        for (c, want) in m.centroid.iter().zip([1.5, 2.5, 3.5]) {
            assert!((c - want).abs() < 1e-12);
        }
        for (i, row) in m.inertia.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                let want = if i == j { 1.0 / 6.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-12, "inertia[{i}][{j}] = {v}");
            }
        }
    }

    #[test]
    fn an_open_or_repeated_edge_mesh_has_none() {
        let (points, triangles) = cube();
        assert_eq!(closed_mesh_mass_properties(&points, &triangles[1..]), None);
        let doubled = [triangles[0], triangles[0]];
        assert_eq!(closed_mesh_mass_properties(&points, &doubled), None);
        assert_eq!(closed_mesh_mass_properties(&points, &[[0, 1, 99]]), None);
    }
}
