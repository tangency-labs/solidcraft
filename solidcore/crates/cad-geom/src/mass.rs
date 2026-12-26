//! Volume, centre of mass and inertia of a closed triangle mesh, on `[x, y, z]`.
//!
//! Moved from solidcore's `faceted_exchange::mesh`, which re-exports it, so the kernel and an
//! application that measures a mesh without a kernel run one implementation. The arithmetic is
//! the kernel's, operation for operation; solidcore's mesh tests still cover it.

use crate::vec_geom::Vec3Geom as _;
use crate::vector::{add, cross, dot, scaled, sub};
use cad_values::Vec3;
use std::collections::{HashMap, HashSet};

/// Area, area centroid and a shared facet direction for a mesh body measured as one face.
/// The direction uses the legacy angular test on facet normals. Returns `None` if stopped,
/// a triangle names a missing corner, or the area or centroid is not finite.
pub fn faceted_area_properties(
    points: &[Vec3],
    triangles: &[[u32; 3]],
    stopped: impl Fn() -> bool,
) -> Option<(f64, Vec3, Option<Vec3>)> {
    let mut area = 0.0;
    let mut first_moment = Vec3::ZERO;
    let mut normal = Vec3::ZERO;
    let mut one_direction = true;
    for &triangle in triangles {
        if stopped() {
            return None;
        }
        let [Some(a), Some(b), Some(c)] = triangle.map(|i| points.get(i as usize).copied()) else {
            return None;
        };
        let cross = (b - a).cross(c - a);
        let triangle_area = cross.len() * 0.5;
        area += triangle_area;
        first_moment += (a + b + c) * (triangle_area / 3.0);
        if let Some(n) = cross.normalized() {
            if normal == Vec3::ZERO {
                normal = n;
            } else if normal.dot(n) < 1.0 - 1e-6 {
                one_direction = false;
            }
        }
    }
    let centroid = if area > 0.0 {
        first_moment / area
    } else {
        Vec3::ZERO
    };
    (area.is_finite() && centroid.is_finite()).then_some((
        area,
        centroid,
        (one_direction && normal != Vec3::ZERO).then_some(normal),
    ))
}

/// The centre of mass of bodies weighed together, each given as its volume, its density and its
/// own centre of mass. Each weighs its volume times its density over the largest density, so
/// densities far below 1e-300 do not underflow the weights to zero. `None` where they weigh
/// nothing together (no body, no volume), a density is negative or not finite, or the result is
/// not finite.
pub fn weighted_center(bodies: &[(f64, f64, Vec3)]) -> Option<Vec3> {
    let mut top = 0.0f64;
    for &(_, density, _) in bodies {
        // The larger of a number and NaN is the number: found here, it would go unnoticed.
        if !density.is_finite() || density < 0.0 {
            return None;
        }
        top = top.max(density);
    }
    let (mut mass, mut moment) = (0.0, Vec3::ZERO);
    for &(volume, density, center) in bodies {
        let weight = if top > 0.0 {
            volume * (density / top)
        } else {
            volume
        };
        mass += weight;
        moment += center * weight;
    }
    Some(moment / mass).filter(|c| mass.abs() > 1e-300 && c.is_finite())
}

/// `inertia` of `mass` about its centre of mass, taken about a point `d` from that centre
/// instead (parallel-axis theorem): I + m (|d|² E − d dᵀ).
pub fn shifted_inertia(inertia: &[[f64; 3]; 3], mass: f64, d: Vec3) -> [[f64; 3]; 3] {
    let dv = [d.x, d.y, d.z];
    let d2 = d.dot(d);
    let mut out = *inertia;
    for (i, (row, di)) in out.iter_mut().zip(dv).enumerate() {
        for (j, (cell, dj)) in row.iter_mut().zip(dv).enumerate() {
            *cell += mass * (if i == j { d2 } else { 0.0 } - di * dj);
        }
    }
    out
}

/// The inertia tensor about their common centre of mass of bodies weighed together as
/// [`weighted_center`] weighs them, each given as its volume, its density, its own centre of mass
/// and its inertia about that centre at unit density: that centre and the tensor, which is for
/// densities over the largest one. `None` where they have no such centre or a result is not finite.
pub fn weighted_inertia(
    bodies: &[(f64, f64, Vec3, [[f64; 3]; 3])],
) -> Option<(Vec3, [[f64; 3]; 3])> {
    let weighed: Vec<_> = bodies
        .iter()
        .map(|&(volume, density, center, _)| (volume, density, center))
        .collect();
    let center = weighted_center(&weighed)?;
    let top = bodies.iter().map(|b| b.1).fold(0.0f64, f64::max);
    let mut sum = [[0.0f64; 3]; 3];
    for (volume, density, own, inertia) in bodies {
        let share = if top > 0.0 { density / top } else { 1.0 };
        let about = shifted_inertia(
            &inertia.map(|row| row.map(|x| x * share)),
            volume * share,
            *own - center,
        );
        for (row, add) in sum.iter_mut().zip(about) {
            for (cell, x) in row.iter_mut().zip(add) {
                *cell += x;
            }
        }
    }
    sum.iter()
        .flatten()
        .all(|x| x.is_finite())
        .then_some((center, sum))
}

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

/// Signed volume and volume centroid of a surface that is closed once its corners are matched
/// by position (so a mesh welded or not): every edge is met as often the other way round. Such a
/// surface bounds the same volume measured from any point, so it is measured from a corner of
/// one of its triangles, on the scale of the part. The volume is negative when the surface faces
/// inwards. The centroid is `None` where the volume is too small to place one. A triangle with a
/// missing vertex is left out. `None` for an open surface, one with no triangles, or a
/// non-finite result.
pub fn closed_surface_volume<P: Copy + Into<[f64; 3]>>(
    points: &[P],
    triangles: &[[u32; 3]],
) -> Option<(f64, Option<[f64; 3]>)> {
    let corners = || {
        triangles.iter().filter_map(|t| {
            let [a, b, c] = t.map(|i| points.get(i as usize).map(|&p| -> [f64; 3] { p.into() }));
            Some([a?, b?, c?])
        })
    };
    let origin = corners().next()?[0];
    let key = |p: [f64; 3]| p.map(|v| (v + 0.0).to_bits());
    let mut edges: HashMap<([u64; 3], [u64; 3]), i64> = HashMap::new();
    let mut six = 0.0;
    let mut first = [0.0; 3];
    for [a, b, c] in corners() {
        if !a.iter().chain(&b).chain(&c).all(|v| v.is_finite()) {
            return None;
        }
        for (p, q) in [(a, b), (b, c), (c, a)] {
            *edges.entry((key(p), key(q))).or_default() += 1;
            *edges.entry((key(q), key(p))).or_default() -= 1;
        }
        let [a, b, c] = [a, b, c].map(|p| sub(p, origin));
        let det = dot(a, cross(b, c));
        six += det;
        first = add(first, scaled(add(add(a, b), c), det));
    }
    let volume = six / 6.0;
    if !volume.is_finite() || edges.values().any(|&n| n != 0) {
        return None;
    }
    let centroid = if six.abs() > 1e-12 {
        let c = add(origin, first.map(|f| f / (4.0 * six)));
        if !c.iter().all(|v| v.is_finite()) {
            return None;
        }
        Some(c)
    } else {
        None
    };
    Some((volume, centroid))
}

#[cfg(test)]
mod tests {
    use super::{
        closed_mesh_mass_properties, closed_surface_volume, weighted_center, weighted_inertia,
    };
    use crate::vec_geom::Vec3Geom as _;
    use cad_values::Vec3;

    /// Two 20 mm cubes 80 mm apart: midway at one density, (10·1 + 90·2)/3 = 63.333 with the far
    /// one twice as dense, and the same for densities near the smallest number there is. Nothing
    /// to weigh has no centre, rather than the origin.
    #[test]
    fn the_centre_of_two_cubes_follows_their_densities() {
        let at = |near: f64, far: f64| {
            weighted_center(&[
                (8000.0, near, Vec3::new(10.0, 10.0, 10.0)),
                (8000.0, far, Vec3::new(90.0, 10.0, 10.0)),
            ])
            .unwrap()
        };
        assert!((at(7.85, 7.85) - Vec3::new(50.0, 10.0, 10.0)).len() < 1e-12);
        assert!((at(2.7, 5.4) - Vec3::new(190.0 / 3.0, 10.0, 10.0)).len() < 1e-12);
        assert!((at(1e-307, 2e-307) - Vec3::new(190.0 / 3.0, 10.0, 10.0)).len() < 1e-9);
        assert_eq!(weighted_center(&[]), None);
        assert_eq!(weighted_center(&[(0.0, 7.85, Vec3::X)]), None);
        assert_eq!(
            weighted_center(&[(f64::MAX, 7.85, Vec3::new(90.0, 0.0, 0.0))]),
            None
        );
    }

    /// A density that is no density gives no centre, alone or beside a good one. Without any
    /// density at all the volumes weigh.
    #[test]
    fn the_centre_needs_densities_that_are_finite_and_not_negative() {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let wrong = (8000.0, bad, Vec3::X);
            let good = (8000.0, 7.85, Vec3::Y);
            assert_eq!(weighted_center(&[wrong]), None, "{bad}");
            assert_eq!(weighted_center(&[wrong, good]), None, "{bad}");
            assert_eq!(weighted_center(&[good, wrong]), None, "{bad}");
        }
        let none = weighted_center(&[(1.0, 0.0, Vec3::ZERO), (3.0, 0.0, Vec3::X)]).unwrap();
        assert!((none - Vec3::X * 0.75).len() < 1e-12, "{none:?}");
    }

    /// A 40 × 20 × 10 mm block weighed as two 20 mm halves has the block's own tensor,
    /// V/12 (b² + c²) on the diagonal, whatever the density they share. With the far half twice
    /// as dense the tensor about X is 1.5 of a half's double (both on the X axis), and about Y the
    /// halves' own plus their share at 40/3 and 20/3 mm from the common centre.
    #[test]
    fn the_inertia_of_two_halves_is_that_of_the_whole() {
        let own = |a: f64, b: f64, c: f64| {
            let v = a * b * c / 12.0;
            [
                [v * (b * b + c * c), 0.0, 0.0],
                [0.0, v * (a * a + c * c), 0.0],
                [0.0, 0.0, v * (a * a + b * b)],
            ]
        };
        let half = own(20.0, 20.0, 10.0);
        let at = |x: f64| Vec3::new(x, 0.0, 0.0);
        for density in [7.85, 1e-307] {
            let (center, sum) = weighted_inertia(&[
                (4000.0, density, at(10.0), half),
                (4000.0, density, at(30.0), half),
            ])
            .unwrap();
            assert!((center - at(20.0)).len() < 1e-12);
            let whole = own(40.0, 20.0, 10.0);
            for (row, want) in sum.iter().zip(whole) {
                for (x, w) in row.iter().zip(want) {
                    assert!((x - w).abs() < 1e-6, "{sum:?} {whole:?}");
                }
            }
        }
        let (center, sum) =
            weighted_inertia(&[(4000.0, 2.0, at(10.0), half), (4000.0, 4.0, at(30.0), half)])
                .unwrap();
        assert!((center - at(70.0 / 3.0)).len() < 1e-12);
        assert!((sum[0][0] - 1.5 * half[0][0]).abs() < 1e-6, "{sum:?}");
        let far =
            2000.0 * crate::det::powi(40.0 / 3.0, 2) + 4000.0 * crate::det::powi(20.0 / 3.0, 2);
        assert!((sum[1][1] - 1.5 * half[1][1] - far).abs() < 1e-6, "{sum:?}");
        assert_eq!(weighted_inertia(&[]), None);
        // Nor is there one with a density that is none, beside a good one either.
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
            let (wrong, good) = ((4000.0, bad, at(10.0), half), (4000.0, 2.0, at(30.0), half));
            for bodies in [&[wrong][..], &[wrong, good], &[good, wrong]] {
                assert_eq!(weighted_inertia(bodies), None, "{bad}");
            }
        }
        assert_eq!(
            weighted_inertia(&[(1.0, 1.0, Vec3::ZERO, [[f64::NAN; 3]; 3])]),
            None
        );
    }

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

    /// The unit cube a million millimetres out, each triangle with corners of its own: closed by
    /// position, so volume 1 and the cube's centre. Turned inside out, volume -1.
    #[test]
    fn a_far_unwelded_cube_has_its_signed_volume_and_centre() {
        let (points, triangles) = cube();
        let points: Vec<[f64; 3]> = triangles
            .iter()
            .flatten()
            .map(|&i| points[i as usize].map(|v| v + 1e6))
            .collect();
        let corners: Vec<[u32; 3]> = (0..12).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();
        let (volume, centroid) = closed_surface_volume(&points, &corners).unwrap();
        assert!((volume - 1.0).abs() < 1e-9, "{volume}");
        for (c, want) in centroid.unwrap().iter().zip([1.5, 2.5, 3.5]) {
            assert!((c - 1e6 - want).abs() < 1e-6, "{c}");
        }
        let inward: Vec<[u32; 3]> = corners.iter().map(|&[a, b, c]| [a, c, b]).collect();
        let (volume, _) = closed_surface_volume(&points, &inward).unwrap();
        assert!((volume + 1.0).abs() < 1e-9, "{volume}");
        assert_eq!(closed_surface_volume(&points, &corners[1..]), None);
        assert_eq!(closed_surface_volume(&points, &[]), None);
    }

    #[test]
    fn an_open_or_repeated_edge_mesh_has_none() {
        let (points, triangles) = cube();
        assert_eq!(closed_mesh_mass_properties(&points, &triangles[1..]), None);
        let doubled = [triangles[0], triangles[0]];
        assert_eq!(closed_mesh_mass_properties(&points, &doubled), None);
        assert_eq!(closed_mesh_mass_properties(&points, &[[0, 1, 99]]), None);
    }

    /// Unwelded vertices that differ only by `-0.0` vs `+0.0` still represent the same shared
    /// corner on a closed surface; non-finite coordinates or an overflowing centroid are refused.
    #[test]
    fn closed_surface_volume_normalizes_signed_zero_and_checks_centroid_finiteness() {
        // Unit cube anchored at the origin so several faces lie on x = 0, y = 0, z = 0.
        let (base_points, triangles) = cube();
        let mut points: Vec<[f64; 3]> = triangles
            .iter()
            .flatten()
            .map(|&i| {
                let p = base_points[i as usize];
                [p[0] - 1.0, p[1] - 2.0, p[2] - 3.0]
            })
            .collect();
        let corners: Vec<[u32; 3]> = (0..12).map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect();

        // Flip every 0.0 coordinate in the first triangle to -0.0 so adjacent triangles disagree
        // on the sign bit of zero.
        for coord in points[0..3].iter_mut().flatten() {
            if *coord == 0.0 {
                *coord = -0.0;
            }
        }
        let (volume, centroid) = closed_surface_volume(&points, &corners).unwrap();
        assert!((volume - 1.0).abs() < 1e-12, "{volume}");
        for (c, want) in centroid.unwrap().iter().zip([0.5, 0.5, 0.5]) {
            assert!((c - want).abs() < 1e-12, "{c}");
        }

        // Large cube whose volume (~1e300) is finite, while `first` overflows to non-finite so
        // the computed centroid is non-finite and must be refused.
        let huge_points: Vec<[f64; 3]> = base_points
            .iter()
            .map(|p| {
                [
                    (p[0] - 1.0) * 1e100,
                    (p[1] - 2.0) * 1e100,
                    (p[2] - 3.0) * 1e100,
                ]
            })
            .collect();
        assert_eq!(closed_surface_volume(&huge_points, &triangles), None);

        // Non-finite vertex coordinate must be refused even when edges balance.
        let mut nan_points = base_points;
        nan_points[0][0] = f64::NAN;
        assert_eq!(closed_surface_volume(&nan_points, &triangles), None);
    }
}
