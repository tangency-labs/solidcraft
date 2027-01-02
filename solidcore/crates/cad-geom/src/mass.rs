//! Volume, centre of mass and inertia of a closed triangle mesh, on `[x, y, z]`.
//!
//! Moved from solidcore's `faceted_exchange::mesh`, which re-exports it, so the kernel and an
//! application that measures a mesh without a kernel run one implementation. The arithmetic is
//! the kernel's, operation for operation; solidcore's mesh tests still cover it.

use crate::Aabb3;
use crate::hash::BitsMap;
use crate::mesh_sides::for_each_side;
use crate::vec_geom::Vec3Geom as _;
use crate::vector::{add, cross, dot, scaled, sub};
use cad_values::Vec3;
use std::collections::HashSet;
use std::hash::BuildHasherDefault;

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

/// The area centroid of each of a mesh's first `faces` face groups, by the groups' labels:
/// `None` for a group with no area, a missing corner or no finite centroid.
pub fn mesh_face_centres(mesh: &cad_mesh::Mesh, faces: usize) -> Vec<Option<Vec3>> {
    let mut groups = vec![Vec::new(); faces];
    for (triangle, face) in mesh.triangle_indices().iter().zip(&mesh.tri_face) {
        if let Some(group) = groups.get_mut(*face as usize) {
            group.push(*triangle);
        }
    }
    let centre = |group: &Vec<[u32; 3]>| {
        let (area, centre, _) = faceted_area_properties(&mesh.positions, group, || false)?;
        (area > 0.0).then_some(centre)
    };
    groups.iter().map(centre).collect()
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
    known_closed_volume(points, triangles).filter(|_| closes_by_position(points, triangles))
}

/// [`closed_surface_volume`] of a surface the caller knows to be closed, which is not looked at
/// again. Of an open one the result means nothing: it depends on the first triangle.
fn known_closed_volume<P: Copy + Into<[f64; 3]>>(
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
    let mut six = 0.0;
    let mut first = [0.0; 3];
    for [a, b, c] in corners() {
        if !a.iter().chain(&b).chain(&c).all(|v| v.is_finite()) {
            return None;
        }
        let [a, b, c] = [a, b, c].map(|p| sub(p, origin));
        let det = dot(a, cross(b, c));
        six += det;
        first = add(first, scaled(add(add(a, b), c), det));
    }
    let volume = six / 6.0;
    if !volume.is_finite() {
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

/// Whether every side of the triangles is met as often one way round as the other, once their
/// corners are matched by position. A triangle with a missing vertex is left out. The work grows
/// with the triangles, however many points no triangle names.
fn closes_by_position<P: Copy + Into<[f64; 3]>>(points: &[P], triangles: &[[u32; 3]]) -> bool {
    let most = points.len().min(triangles.len().saturating_mul(3));
    let mut numbers =
        BitsMap::<[u64; 3], u32>::with_capacity_and_hasher(most, BuildHasherDefault::default());
    // Each point's position, numbered from 1 as the corners come to it; 0 before that.
    let mut place = vec![0u32; points.len()];
    let mut number = |i: u32| -> Option<u32> {
        let (p, place) = (points.get(i as usize)?, place.get_mut(i as usize)?);
        if *place == 0 {
            let p: [f64; 3] = (*p).into();
            let next = u32::try_from(numbers.len() + 1).ok()?;
            // `+ 0.0` turns -0 into 0, so both are one position.
            *place = *numbers
                .entry(p.map(|v| (v + 0.0).to_bits()))
                .or_insert(next);
        }
        Some(*place)
    };
    let placed: Vec<[u32; 3]> = triangles
        .iter()
        .filter(|t| t.iter().all(|&i| (i as usize) < points.len()))
        .filter_map(|&[a, b, c]| Some([number(a)?, number(b)?, number(c)?]))
        .collect();
    let mut closes = true;
    for_each_side(numbers.len() + 1, &placed, |side| {
        // A side of no length runs both ways at once.
        closes &= side.low == side.high || side.up.count == side.down.count;
    });
    closes
}

/// What the triangles of a surface measure ([`surface_measure`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceMeasure {
    /// The signed volume: negative when a closed surface faces inwards.
    pub volume: f64,
    /// The area of the triangles.
    pub area: f64,
    /// The centre of the volume, or `None` where the volume is too small to place one.
    pub centroid: Option<Vec3>,
}

/// Volume, area and centre of volume of the `triangles` on `points`. `closed`: the caller knows
/// that they close, so it is not worked out from their positions. A triangle with a missing vertex
/// is left out.
///
/// A closed surface's volume and centre come from a point on it, so they don't lose to rounding far
/// from the origin. An open one's volume depends on the point it is measured from, so it keeps the
/// coordinate origin: one that measures inside out from there still does.
pub fn surface_measure(points: &[Vec3], triangles: &[[u32; 3]], closed: bool) -> SurfaceMeasure {
    let (mut six, mut area, mut first) = (0.0, 0.0, Vec3::ZERO);
    for t in triangles {
        let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize).copied()) else {
            continue;
        };
        let det = a.dot(b.cross(c));
        six += det;
        first += (a + b + c) * det;
        area += (b - a).cross(c - a).len() * 0.5;
    }
    let of_closed = if closed {
        known_closed_volume(points, triangles)
    } else {
        closed_surface_volume(points, triangles)
    };
    match of_closed {
        Some((volume, centroid)) => SurfaceMeasure {
            volume,
            area,
            centroid: centroid.map(Vec3::from),
        },
        None => SurfaceMeasure {
            volume: six / 6.0,
            area,
            centroid: (six.abs() > 1e-12).then(|| first / (4.0 * six)),
        },
    }
}

/// The box of the corners of `triangles`: a point that no triangle names is no part of it.
pub fn corner_bounds(points: &[Vec3], triangles: &[[u32; 3]]) -> Aabb3 {
    let mut bounds = Aabb3::EMPTY;
    for t in triangles {
        if let [Some(a), Some(b), Some(c)] = t.map(|i| points.get(i as usize)) {
            for p in [a, b, c] {
                bounds.add(*p);
            }
        }
    }
    bounds
}

/// The moment of inertia about the line through `origin` along `direction` (any length, either
/// way) of a body of `mass` whose inertia about its centre of mass `centre` is `inertia`: uᵀ·I·u
/// for the unit direction u, and the mass at its distance from the line (parallel axes). The
/// distance is taken from the centre of mass, so a body far from the coordinate origin keeps its
/// digits. `None` for a direction of no length or a non-finite result.
pub fn moment_about_line(
    inertia: &[[f64; 3]; 3],
    mass: f64,
    centre: Vec3,
    origin: Vec3,
    direction: Vec3,
) -> Option<f64> {
    // By its largest component first: `normalized` alone refuses a direction shorter than 1e-9.
    let largest = direction
        .x
        .abs()
        .max(direction.y.abs())
        .max(direction.z.abs());
    let along = (direction / largest).normalized()?;
    let u = [along.x, along.y, along.z];
    let own: f64 = inertia
        .iter()
        .zip(u)
        .map(|(row, ui)| ui * row.iter().zip(u).map(|(x, uj)| x * uj).sum::<f64>())
        .sum();
    let moment = own + mass * (centre - origin).cross(along).len2();
    moment.is_finite().then_some(moment)
}

/// How far from an axis the whole of `mass` would lie to have `moment` about it: √(I / m).
/// `None` without a mass, or for a moment no mass has.
pub fn radius_of_gyration(moment: f64, mass: f64) -> Option<f64> {
    let square = moment / mass;
    (mass > 0.0 && square >= 0.0 && square.is_finite()).then(|| crate::det::sqrt(square))
}

#[cfg(test)]
mod tests {
    use super::{
        closed_mesh_mass_properties, closed_surface_volume, mesh_face_centres, moment_about_line,
        radius_of_gyration,
    };
    use crate::vec_geom::Vec3Geom as _;
    use cad_values::Vec3;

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

    /// A 6 by 2 rectangle of two triangles, a triangle with its centre at a third of its corners'
    /// sum, a group with no area and one with no triangle; a label past the faces asked is left out.
    #[test]
    fn each_face_group_of_a_mesh_has_its_own_centre() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 5.0);
        let mesh = cad_mesh::Mesh {
            positions: vec![at(0.0, 0.0), at(6.0, 0.0), at(6.0, 2.0), at(0.0, 2.0)],
            triangles: vec![[0, 1, 2], [0, 2, 3], [0, 1, 3], [0, 0, 1], [1, 2, 3]],
            tri_face: vec![0, 0, 1, 2, 9],
            ..Default::default()
        };
        let centres = mesh_face_centres(&mesh, 4);
        assert_eq!(centres.len(), 4);
        assert!(centres[0].unwrap().dist(at(3.0, 1.0)) < 1e-12);
        assert!(centres[1].unwrap().dist(at(2.0, 2.0 / 3.0)) < 1e-12);
        assert_eq!(centres[2..], [None, None]);
    }

    #[test]
    fn an_open_or_repeated_edge_mesh_has_none() {
        let (points, triangles) = cube();
        assert_eq!(closed_mesh_mass_properties(&points, &triangles[1..]), None);
        let doubled = [triangles[0], triangles[0]];
        assert_eq!(closed_mesh_mass_properties(&points, &doubled), None);
        assert_eq!(closed_mesh_mass_properties(&points, &[[0, 1, 99]]), None);
    }

    /// A surface is closed exactly when each of its sides, named by the positions of its ends, is
    /// met as often one way round as the other: on random triangles over few points, some at the
    /// same position, some of no length, and some naming a point that is not there.
    #[test]
    fn a_surface_is_closed_by_its_sides_matched_by_position() {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let (mut closed, mut open) = (0, 0);
        for k in 0..2000 {
            let points: Vec<[f64; 3]> = (0..4 + below(5))
                .map(|_| [0; 3].map(|_| [0.0, -0.0, 1.0][below(3) as usize]))
                .collect();
            let n = points.len() as u64 + u64::from(k % 7 == 0);
            let mut triangles: Vec<[u32; 3]> = Vec::new();
            for _ in 0..below(4) {
                // A tetrahedron's faces close whatever its corners are; one triangle rarely does.
                let c = [0; 4].map(|_| below(n) as u32);
                triangles.extend(
                    [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]].map(|t| t.map(|i: usize| c[i])),
                );
            }
            if below(3) == 0 {
                triangles.push([0; 3].map(|_| below(n) as u32));
            }
            let mut net: std::collections::BTreeMap<[[u64; 3]; 2], i64> =
                std::collections::BTreeMap::new();
            for t in &triangles {
                let Some(t) = t
                    .iter()
                    .map(|&i| {
                        points
                            .get(i as usize)
                            .map(|p| p.map(|v| (v + 0.0).to_bits()))
                    })
                    .collect::<Option<Vec<_>>>()
                else {
                    continue;
                };
                for (p, q) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    *net.entry([p, q]).or_default() += 1;
                    *net.entry([q, p]).or_default() -= 1;
                }
            }
            let closes = net.values().all(|&n| n == 0);
            assert_eq!(
                super::closes_by_position(&points, &triangles),
                closes,
                "{points:?} {triangles:?}"
            );
            if closes {
                closed += 1;
            } else {
                open += 1;
            }
        }
        assert!(closed > 100 && open > 100, "{closed} closed, {open} open");
    }

    /// Points that no triangle names are not looked at: a few triangles among a million points are
    /// closed or open as they are on their own.
    #[test]
    fn points_no_triangle_names_are_not_read() {
        /// A point that counts how often it is read.
        #[derive(Clone, Copy)]
        struct Read<'a>([f64; 3], &'a std::cell::Cell<usize>);
        impl From<Read<'_>> for [f64; 3] {
            fn from(p: Read<'_>) -> [f64; 3] {
                p.1.set(p.1.get() + 1);
                p.0
            }
        }
        let (corners, triangles) = cube();
        let reads = std::cell::Cell::new(0);
        let mut points: Vec<_> = corners.iter().map(|&p| Read(p, &reads)).collect();
        points.resize(1_000_000, Read([7.0; 3], &reads));
        for (triangles, closed) in [(&triangles[..], true), (&triangles[1..], false)] {
            reads.set(0);
            assert_eq!(super::closes_by_position(&points, triangles), closed);
            assert_eq!(reads.get(), 8, "each corner once");
        }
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

    /// A block a × b × c of mass m with a corner at the coordinate origin: its inertia about its
    /// centre has m (b² + c²) / 12 … on the diagonal.
    fn block(size: [f64; 3], mass: f64) -> ([[f64; 3]; 3], Vec3) {
        let [a, b, c] = size;
        let k = mass / 12.0;
        let inertia = [
            [k * (b * b + c * c), 0.0, 0.0],
            [0.0, k * (a * a + c * c), 0.0],
            [0.0, 0.0, k * (a * a + b * b)],
        ];
        (inertia, Vec3::new(a / 2.0, b / 2.0, c / 2.0))
    }

    /// A 40 × 20 × 10 mm block of 10.32 g. About its bottom edge along X the moment is
    /// m (20² + 10²) / 3 = 1720, its radius of gyration √(500 / 3). About the diagonal of its
    /// bottom face, u = (2, 1, 0) / √5: 4/5 · 430 + 1/5 · 1462 through the centre, and the mass
    /// at 5 mm from the line, 894.4. Either way along the line, whatever the direction's length.
    #[test]
    fn a_blocks_moments_about_its_edge_and_its_faces_diagonal() {
        let m = 10.32;
        let (inertia, centre) = block([40.0, 20.0, 10.0], m);
        let about = |origin, direction| moment_about_line(&inertia, m, centre, origin, direction);
        let edge = about(Vec3::ZERO, Vec3::X).unwrap();
        assert!((edge - 1720.0).abs() < 1e-9, "{edge}");
        let radius = radius_of_gyration(edge, m).unwrap();
        assert!((radius * radius - 500.0 / 3.0).abs() < 1e-9, "{radius}");
        for direction in [
            Vec3::new(40.0, 20.0, 0.0),
            Vec3::new(-2.0, -1.0, 0.0),
            Vec3::new(4e-10, 2e-10, 0.0),
            Vec3::new(4e200, 2e200, 0.0),
        ] {
            let diagonal = about(Vec3::ZERO, direction).unwrap();
            assert!((diagonal - 894.4).abs() < 1e-9, "{diagonal}");
        }
        // Any point of the line gives the line's moment.
        let along = about(Vec3::new(20.0, 10.0, 0.0), Vec3::new(2.0, 1.0, 0.0)).unwrap();
        assert!((along - 894.4).abs() < 1e-9, "{along}");
    }

    /// A million millimetres out, the block's moment about its own edge keeps its digits.
    #[test]
    fn a_far_blocks_moment_about_its_own_edge_keeps_its_digits() {
        let m = 10.32;
        let (inertia, centre) = block([40.0, 20.0, 10.0], m);
        let out = Vec3::new(1e6, -2e6, 3e6);
        let edge = moment_about_line(&inertia, m, centre + out, out, Vec3::X).unwrap();
        assert!((edge - 1720.0).abs() < 1e-6, "{edge}");
    }

    #[test]
    fn a_line_of_no_direction_or_a_body_of_no_mass_has_no_moment_or_radius() {
        let (inertia, centre) = block([1.0, 1.0, 1.0], 1.0);
        let about = |direction| moment_about_line(&inertia, 1.0, centre, Vec3::ZERO, direction);
        assert_eq!(about(Vec3::ZERO), None);
        assert_eq!(about(Vec3::new(f64::NAN, 0.0, 1.0)), None);
        assert_eq!(about(Vec3::new(f64::INFINITY, 0.0, 1.0)), None);
        assert_eq!(
            moment_about_line(&inertia, f64::INFINITY, centre, Vec3::ZERO, Vec3::X),
            None
        );
        assert_eq!(radius_of_gyration(1.0, 0.0), None);
        assert_eq!(radius_of_gyration(-1.0, 1.0), None);
        assert_eq!(radius_of_gyration(f64::NAN, 1.0), None);
    }
}
