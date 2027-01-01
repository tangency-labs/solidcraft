//! The shape of a mesh in a few numbers that a move or a turn of it keeps and a change of its shape
//! does not: whether a list of triangle numbers still means the triangles it was made for.

use cad_values::Vec3;

use crate::retained_triangle::area_and_signed_volume6;
use crate::triangle_groups::corners;
use crate::vec_geom::Vec3Geom as _;

/// How many of a [`shape`]'s numbers are sums of distances, each with weights of its own.
const SUMS: usize = 4;

/// The numbers of a mesh's shape: the mean of the distances compared (mm), the weighted sums of them
/// (mm) and six times the volume enclosed (mm³).
pub type Shape = [f64; SUMS + 2];

/// How far two shapes may be apart, over their mean distance: some hundred times what rounding
/// leaves of a move, also far from the origin.
const SAME: f64 = 1e-8;

/// The shape of a mesh, wherever it stands. It is made of the distances between corners: along each
/// side of each triangle, and from each corner to one of another triangle far off in the list, so
/// that a fold that keeps every side counts too. Every distance has a weight by its place in the
/// list, so that one growing as another shrinks does not cancel out. The volume tells a mesh from its
/// mirror image. Triangles of corners the mesh does not have are left out.
///
/// Only shapes of meshes with the same triangle list compare ([`same_shape`]).
#[must_use]
pub fn shape(positions: &[Vec3], triangles: &[[u32; 3]]) -> Shape {
    let count = u64::try_from(triangles.len()).unwrap_or(u64::MAX).max(1);
    let (mut total, mut volume6) = (0.0, 0.0);
    let mut sums = [0.0; SUMS];
    let mut origin = None;
    let mut place = 0_u64;
    for t in (0_u32..).take(triangles.len()) {
        let Some(own) = corners(positions, triangles, t) else {
            continue;
        };
        let from = *origin.get_or_insert(own[0]);
        volume6 += area_and_signed_volume6(own, from).1;
        let other = u32::try_from(mixed(u64::from(t)) % count).unwrap_or(0);
        let far = corners(positions, triangles, other).unwrap_or(own);
        let [a, b, c] = own;
        for (p, q) in [
            (a, b),
            (b, c),
            (c, a),
            (a, far[1]),
            (b, far[2]),
            (c, far[0]),
        ] {
            let distance = p.dist(q);
            total += distance;
            for sum in &mut sums {
                *sum += distance * weight(place);
                place += 1;
            }
        }
    }
    let distances = (place / SUMS as u64).max(1) as f64;
    let over = distances.sqrt();
    let [a, b, c, d] = sums.map(|s| s / over);
    [total / distances, a, b, c, d, volume6]
}

/// Whether two meshes of one triangle list have one shape, each by its [`shape`].
#[must_use]
pub fn same_shape(a: &Shape, b: &Shape) -> bool {
    let size = a[0].max(b[0]);
    let cubed = size * size * size;
    a.iter().zip(b).enumerate().all(|(k, (a, b))| {
        let scale = if k > SUMS { cubed } else { size };
        // (written so that a NaN is no shape)
        (a - b).abs() <= SAME * scale
    })
}

/// A number spread over all of `u64` by `k` (splitmix64's last step).
fn mixed(k: u64) -> u64 {
    let k = k.wrapping_add(1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let k = (k ^ (k >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let k = (k ^ (k >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    k ^ (k >> 31)
}

/// The weight of the `k`th distance, from −1 to 1.
fn weight(k: u64) -> f64 {
    (mixed(k) >> 11) as f64 / (1_u64 << 52) as f64 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// A box from the origin, closed, its triangles facing outward.
    fn cuboid(x: f64, y: f64, z: f64) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let corner = |k: u32| {
            let at = |bit: u32, size: f64| if k & bit == 0 { 0.0 } else { size };
            Vec3::new(at(1, x), at(2, y), at(4, z))
        };
        let triangles = vec![
            [0, 2, 3],
            [0, 3, 1],
            [4, 5, 7],
            [4, 7, 6],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
        ];
        ((0..8).map(corner).collect(), triangles)
    }

    fn same(a: &[Vec3], b: &[Vec3], triangles: &[[u32; 3]]) -> bool {
        same_shape(&shape(a, triangles), &shape(b, triangles))
    }

    /// Turned about a skew axis and moved far off, a mesh keeps its shape.
    #[test]
    fn a_move_and_a_turn_keep_the_shape() {
        for (x, y, z) in [(1.0, 1.0, 1.0), (40.0, 24.0, 0.4), (2000.0, 1.0, 3.0)] {
            let (positions, triangles) = cuboid(x, y, z);
            let axis = Vec3::new(1.0, 2.0, -3.0).normalized().unwrap();
            for (angle, far) in [(0.0, 1e6), (0.7, 1e6), (3.1, -12.5)] {
                let (sin, cos) = f64::det_sin_cos(angle);
                let moved: Vec<Vec3> = positions
                    .iter()
                    .map(|&p| {
                        let along = axis * axis.dot(p);
                        let turned = along + (p - along) * cos + axis.cross(p) * sin;
                        turned + Vec3::new(far, 3.0 * far, -far)
                    })
                    .collect();
                assert!(same(&positions, &moved, &triangles), "{x} {angle} {far}");
            }
        }
    }

    /// Another box of the same area, a scaled one, the mirror image, one corner moved a little and a
    /// box thicker by a thousandth are other shapes.
    #[test]
    fn a_change_of_shape_is_told_at_the_same_area() {
        let (unit, triangles) = cuboid(1.0, 1.0, 1.0);
        let area = |p: &[Vec3]| -> f64 {
            let corners = (0..12).map(|t| corners(p, &triangles, t).unwrap());
            corners
                .map(|t| area_and_signed_volume6(t, Vec3::ZERO).0 / 2.0)
                .sum()
        };
        let (long, _) = cuboid(0.5, 0.5, 2.75);
        assert_eq!((area(&unit), area(&long)), (6.0, 6.0));
        let scaled: Vec<Vec3> = unit.iter().map(|&p| p * 1.000_001).collect();
        let mirrored: Vec<Vec3> = unit.iter().map(|p| Vec3::new(-p.x, p.y, p.z)).collect();
        let mut dented = unit.clone();
        dented[7] += Vec3::new(1e-6, 0.0, 0.0);
        for (k, other) in [long, scaled, mirrored, dented].iter().enumerate() {
            assert!(!same(&unit, other, &triangles), "case {k}");
        }
        let (plate, _) = cuboid(1000.0, 1000.0, 1.0);
        let (thicker, _) = cuboid(1000.0, 1000.0, 1.001);
        assert!(!same(&plate, &thicker, &triangles));
    }

    /// A lid folded inward instead of outward keeps every side and the area.
    #[test]
    fn a_fold_that_keeps_every_side_is_another_shape() {
        let p = Vec3::new;
        let roof = |z: f64| {
            vec![
                p(0.0, 0.0, 0.0),
                p(4.0, 0.0, 0.0),
                p(4.0, 4.0, 0.0),
                p(0.0, 4.0, 0.0),
                p(2.0, 2.0, z),
                p(2.0, 2.0, -9.0),
            ]
        };
        let triangles = vec![
            [0, 1, 4],
            [1, 2, 4],
            [2, 3, 4],
            [3, 0, 4],
            [1, 0, 5],
            [2, 1, 5],
            [3, 2, 5],
            [0, 3, 5],
        ];
        assert!(!same(&roof(1.0), &roof(-1.0), &triangles));
    }

    #[test]
    fn a_mesh_of_nothing_or_of_no_numbers_is_no_trouble() {
        assert!(same(&[], &[], &[]));
        assert!(same(&[Vec3::ZERO], &[Vec3::ZERO], &[[0, 7, u32::MAX]]));
        let nan = [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::X, Vec3::Y];
        assert!(!same(&nan, &nan, &[[0, 1, 2]]));
    }
}
