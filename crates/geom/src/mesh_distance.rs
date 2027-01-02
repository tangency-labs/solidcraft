//! Distances between two triangle meshes: the nearest pair of points, and every pair of
//! triangles within a distance. A [`TriangleSet`] keeps a mesh's triangles under a bounding
//! volume hierarchy, so a query costs about the pairs of triangles that come near each other
//! rather than the product of the triangle counts.

use crate::prelude::*;
use crate::{Aabb3, Bvh, Mesh};
use cad_geom::simplify::closest_on_triangle;
use cad_values::Vec3;

/// A mesh's triangles with their B-rep faces, indexed for distance queries.
#[derive(Clone, Debug, Default)]
pub struct TriangleSet {
    tris: Vec<[Vec3; 3]>,
    face: Vec<u32>,
    bvh: Bvh,
    bounds: Aabb3,
}

/// The nearest points of two triangle sets, and the triangles they lie on: kernel-api's value, which
/// a kernel's distance shape answers too.
pub use solidcraft_kernel_api::body_values::MeshClosest;

impl TriangleSet {
    /// The set of `mesh`'s triangles (ones with a vertex that is not finite are left out).
    pub fn new(mesh: &Mesh) -> TriangleSet {
        Self::try_from_indexed(&mesh.positions, &mesh.triangles, &mesh.tri_face, None).unwrap_or_default()
    }

    /// Fallibly builds a [`TriangleSet`] from indexed triangle buffers, optionally placing each
    /// vertex through a column-major affine transform `transform` without cloning a moved [`Mesh`].
    pub fn try_from_indexed(
        positions: &[Vec3],
        indices: &[[u32; 3]],
        tri_face: &[u32],
        transform: Option<&[[f64; 4]; 4]>,
    ) -> Result<TriangleSet, std::collections::TryReserveError> {
        let mut tris: Vec<[Vec3; 3]> = Vec::new();
        let mut face: Vec<u32> = Vec::new();
        let mut boxes: Vec<Aabb3> = Vec::new();
        tris.try_reserve_exact(indices.len())?;
        face.try_reserve_exact(indices.len())?;
        boxes.try_reserve_exact(indices.len())?;
        let mut bounds = Aabb3::EMPTY;
        for (k, &[i0, i1, i2]) in indices.iter().enumerate() {
            let (Some(&v0), Some(&v1), Some(&v2)) = (positions.get(i0 as usize), positions.get(i1 as usize), positions.get(i2 as usize)) else {
                continue;
            };
            let p = match transform {
                Some(m) => [apply_point(m, v0), apply_point(m, v1), apply_point(m, v2)],
                None => [v0, v1, v2],
            };
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            let mut b = Aabb3::EMPTY;
            for v in p {
                b.add(v);
            }
            bounds = bounds.union(&b);
            boxes.push(b);
            tris.push(p);
            face.push(tri_face.get(k).copied().unwrap_or(0));
        }
        let bvh = Bvh::try_new(&boxes)?;
        Ok(TriangleSet { bvh, tris, face, bounds })
    }

    /// Rough heap footprint of this triangle set and its BVH in bytes.
    pub fn estimated_bytes(&self) -> usize {
        self.tris
            .capacity()
            .saturating_mul(std::mem::size_of::<[Vec3; 3]>())
            .saturating_add(self.face.capacity().saturating_mul(std::mem::size_of::<u32>()))
            .saturating_add(self.bvh.estimated_bytes())
    }

    /// The box around every triangle.
    pub fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    pub fn len(&self) -> usize {
        self.tris.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Triangle `t`'s corners.
    pub fn triangle(&self, t: u32) -> Option<[Vec3; 3]> {
        self.tris.get(t as usize).copied()
    }

    /// The B-rep face triangle `t` came from.
    pub fn face(&self, t: u32) -> Option<u32> {
        self.face.get(t as usize).copied()
    }

    /// The nearest points of this set and `other`, if they come within `limit` of each other
    /// (`f64::INFINITY`: always). Triangles that cross count as distance 0, at a point where
    /// they meet. Of pairs at the same distance the first one met is kept, so the walk stops at
    /// the first pair at distance 0: no later pair can replace it.
    pub fn closest(&self, other: &TriangleSet, limit: f64) -> Option<MeshClosest> {
        let mut best: Option<MeshClosest> = None;
        let bound_init = if limit.is_nan() { f64::INFINITY } else { limit };
        let bound = std::cell::Cell::new(bound_init);
        let bound_sq = std::cell::Cell::new(if bound_init < 0.0 { -1.0 } else { bound_init * bound_init });
        let met = std::cell::Cell::new(false);
        let mut found = |i: u32, j: u32| {
            if met.get() {
                return;
            }
            let (Some(x), Some(y)) = (self.tris.get(i as usize), other.tris.get(j as usize)) else { return };
            let (d, a, b) = triangle_distance(x, y);
            if d <= bound.get() && best.is_none_or(|m| d < m.distance) {
                best = Some(MeshClosest { distance: d, a, b, tri_a: i, tri_b: j });
                bound.set(d);
                bound_sq.set(d * d);
                met.set(d <= 0.0);
            }
        };
        // Slight ULP slack on squared bound guarantees `box_gap_sq` never prunes a pair whose exact
        // `box_gap` is <= `bound`.
        self.bvh.visit_pairs(
            &other.bvh,
            |x, y| {
                if met.get() {
                    return false;
                }
                let b2 = bound_sq.get();
                if b2 < 0.0 {
                    return false;
                }
                if b2.is_infinite() {
                    return !x.is_empty() && !y.is_empty();
                }
                box_gap_sq(x, y) <= b2 * (1.0 + 1e-12)
            },
            &mut found,
        );
        best
    }

    /// Calls `f` with every pair of triangles, one from this set and one from `other`, that come
    /// within `d` of each other, with their nearest points.
    pub fn within(&self, other: &TriangleSet, d: f64, mut f: impl FnMut(MeshClosest)) {
        if !(d >= 0.0) {
            return;
        }
        let d_sq_tol = if d.is_infinite() { f64::INFINITY } else { (d * d) * (1.0 + 1e-12) };
        self.bvh.visit_pairs(
            &other.bvh,
            |x, y| {
                if d_sq_tol.is_infinite() { !x.is_empty() && !y.is_empty() } else { box_gap_sq(x, y) <= d_sq_tol }
            },
            |i, j| {
                let (Some(x), Some(y)) = (self.tris.get(i as usize), other.tris.get(j as usize)) else { return };
                let (dist, a, b) = triangle_distance(x, y);
                if dist <= d {
                    f(MeshClosest { distance: dist, a, b, tri_a: i, tri_b: j });
                }
            },
        );
    }

    /// The distance from `p` to the nearest of the triangles `tris` (indices into this set).
    pub fn distance_to(&self, p: Vec3, tris: &[u32]) -> f64 {
        tris.iter()
            .filter_map(|&t| self.tris.get(t as usize))
            .map(|[a, b, c]| closest_on_triangle(p, *a, *b, *c).dist(p))
            .fold(f64::INFINITY, f64::min)
    }
}

/// Column-major 4x4 affine point transform.
pub(crate) fn apply_point(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + m[3][0],
        m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + m[3][1],
        m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + m[3][2],
    )
}

/// The squared gap between two boxes (0 when they meet; `f64::INFINITY` if either is empty).
#[inline]
fn box_gap_sq(a: &Aabb3, b: &Aabb3) -> f64 {
    a.gap_sq(b)
}

/// The gap between two boxes (0 when they meet).
pub fn box_gap(a: &Aabb3, b: &Aabb3) -> f64 {
    if a.is_empty() || b.is_empty() {
        return f64::INFINITY;
    }
    let axis = |lo1: f64, hi1: f64, lo2: f64, hi2: f64| (lo2 - hi1).max(lo1 - hi2).max(0.0);
    let d = Vec3::new(axis(a.min.x, a.max.x, b.min.x, b.max.x), axis(a.min.y, a.max.y, b.min.y, b.max.y), axis(a.min.z, a.max.z, b.min.z, b.max.z));
    d.len()
}

/// The nearest points of segments `p0`–`p1` and `q0`–`q1` (Ericson, Real-Time Collision
/// Detection, 5.1.9).
pub fn closest_on_segments(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> (Vec3, Vec3) {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.len2(), d2.len2(), d2.dot(r));
    const TINY: f64 = 1e-300;
    let (s, t) = if a <= TINY && e <= TINY {
        (0.0, 0.0)
    } else if a <= TINY {
        (0.0, (f / e).clamp(0.0, 1.0))
    } else {
        let c = d1.dot(r);
        if e <= TINY {
            ((-c / a).clamp(0.0, 1.0), 0.0)
        } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s = if den > TINY * (a * e).max(1.0) { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 {
                t = 0.0;
                s = (-c / a).clamp(0.0, 1.0);
            } else if t > 1.0 {
                t = 1.0;
                s = ((b - c) / a).clamp(0.0, 1.0);
            }
            (s, t)
        }
    };
    (p0 + d1 * s, q0 + d2 * t)
}

/// Where segment `p`–`q` passes through triangle `t` (not when it lies in its plane).
fn segment_through(p: Vec3, q: Vec3, t: &[Vec3; 3]) -> Option<Vec3> {
    let [a, b, c] = *t;
    let n = (b - a).cross(c - a);
    let (dp, dq) = (n.dot(p - a), n.dot(q - a));
    if (dp > 0.0 && dq > 0.0) || (dp < 0.0 && dq < 0.0) || dp == dq {
        return None;
    }
    let x = p + (q - p) * (dp / (dp - dq));
    let inside = [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (*v - *u).cross(x - *u).dot(n) >= 0.0);
    inside.then_some(x)
}

/// The distance between two triangles and their nearest points (0 where they cross).
pub fn triangle_distance(s: &[Vec3; 3], t: &[Vec3; 3]) -> (f64, Vec3, Vec3) {
    let edges = |x: &[Vec3; 3]| [(x[0], x[1]), (x[1], x[2]), (x[2], x[0])];
    let s_edges = edges(s);
    let t_edges = edges(t);
    for (p, q) in s_edges {
        if let Some(x) = segment_through(p, q, t) {
            return (0.0, x, x);
        }
    }
    for (p, q) in t_edges {
        if let Some(x) = segment_through(p, q, s) {
            return (0.0, x, x);
        }
    }
    // Compare squared distances first and only take `sqrt` on candidates strictly below the best
    // squared distance, replacing the kept pair only when the root itself is strictly smaller.
    // This keeps `sqrt` off non-improving pairs while matching `d < best_d` tie-breaking bit-for-bit.
    let mut best_d = f64::INFINITY;
    let mut best_d2 = f64::INFINITY;
    let mut best_a = s[0];
    let mut best_b = t[0];
    let mut consider = |a: Vec3, b: Vec3| -> bool {
        let d2 = (a - b).len2();
        if d2 == 0.0 {
            best_d = 0.0;
            best_d2 = 0.0;
            best_a = a;
            best_b = b;
            return true;
        }
        if d2 < best_d2 {
            let d = d2.sqrt();
            if d < best_d {
                best_d = d;
                best_d2 = d2;
                best_a = a;
                best_b = b;
            }
        }
        false
    };
    for &p in s {
        let q = closest_on_triangle(p, t[0], t[1], t[2]);
        if consider(p, q) {
            return (0.0, best_a, best_b);
        }
    }
    for &q in t {
        let p = closest_on_triangle(q, s[0], s[1], s[2]);
        if consider(p, q) {
            return (0.0, best_a, best_b);
        }
    }
    for (p0, p1) in s_edges {
        for (q0, q1) in t_edges {
            let (a, b) = closest_on_segments(p0, p1, q0, q1);
            if consider(a, b) {
                return (0.0, best_a, best_b);
            }
        }
    }
    (best_d, best_a, best_b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [Vec3; 3] {
        [Vec3::from(a), Vec3::from(b), Vec3::from(c)]
    }

    /// Distances between triangles worked out by hand: face to vertex, edge to edge, crossing.
    #[test]
    fn triangle_distances_by_hand() {
        let floor = tri([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]);
        // A vertex 3 above the floor's inside.
        let (d, a, b) = triangle_distance(&floor, &tri([1.0, 1.0, 3.0], [1.0, 1.0, 9.0], [2.0, 1.0, 9.0]));
        assert!((d - 3.0).abs() < 1e-12 && a.dist(Vec3::new(1.0, 1.0, 0.0)) < 1e-12 && b.dist(Vec3::new(1.0, 1.0, 3.0)) < 1e-12);
        // Two skew edges: the floor's x axis edge and a line along y at x = 5, z = 2, off the floor at y < 0.
        let (d, ..) = triangle_distance(&floor, &tri([5.0, -1.0, 2.0], [5.0, -9.0, 2.0], [5.0, -5.0, 9.0]));
        assert!((d - 5f64.sqrt()).abs() < 1e-12, "{d}");
        // A triangle through the floor.
        let (d, ..) = triangle_distance(&floor, &tri([2.0, 2.0, -1.0], [2.0, 2.0, 1.0], [3.0, 2.0, 1.0]));
        assert_eq!(d, 0.0);
        // Parallel segments overlapping along their length.
        let (p, q) = closest_on_segments(Vec3::ZERO, Vec3::X * 4.0, Vec3::new(2.0, 1.0, 0.0), Vec3::new(6.0, 1.0, 0.0));
        assert!((p.dist(q) - 1.0).abs() < 1e-12);
    }

    fn cube(at: Vec3, size: f64) -> Mesh {
        let mut m = Mesh::default();
        let c = |x: f64, y: f64, z: f64| at + Vec3::new(x, y, z) * size;
        m.positions = vec![c(0., 0., 0.), c(1., 0., 0.), c(1., 1., 0.), c(0., 1., 0.), c(0., 0., 1.), c(1., 0., 1.), c(1., 1., 1.), c(0., 1., 1.)];
        m.triangles =
            vec![[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7]];
        m.tri_face = vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5];
        m
    }

    /// Two cubes apart along a diagonal: the nearest points are their facing corners.
    #[test]
    fn nearest_points_of_two_meshes() {
        let a = TriangleSet::new(&cube(Vec3::ZERO, 10.0));
        let b = TriangleSet::new(&cube(Vec3::new(13.0, 14.0, 0.0), 10.0));
        let c = a.closest(&b, f64::INFINITY);
        assert!(c.is_some_and(|c| (c.distance - 5.0).abs() < 1e-12), "{c:?}");
        assert!(a.closest(&b, 4.0).is_none(), "nothing within 4");
        let mut n = 0;
        a.within(&b, 5.5, |_| n += 1);
        assert!(n > 0);
        let far = TriangleSet::new(&cube(Vec3::new(5.0, 5.0, 5.0), 10.0));
        assert_eq!(a.closest(&far, f64::INFINITY).map(|c| c.distance), Some(0.0), "overlapping cubes cross");
    }

    #[test]
    fn try_from_indexed_with_transform_matches_moved_mesh() {
        let base = cube(Vec3::ZERO, 10.0);
        let translate = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [13.0, 14.0, 0.0, 1.0]];
        let a = TriangleSet::new(&base);
        let b = TriangleSet::try_from_indexed(&base.positions, &base.triangles, &base.tri_face, Some(&translate)).unwrap();
        assert!(b.estimated_bytes() > 0);
        let c = a.closest(&b, f64::INFINITY).unwrap();
        assert!((c.distance - 5.0).abs() < 1e-12, "{c:?}");
    }

    /// An `n` by `n` grid of square cells from `at`, along `u` and `v`, two triangles a cell.
    fn grid(at: Vec3, u: Vec3, v: Vec3, n: u32) -> Mesh {
        let mut m = Mesh::default();
        for i in 0..=n {
            for j in 0..=n {
                m.positions.push(at + u * f64::from(i) + v * f64::from(j));
            }
        }
        let k = |i: u32, j: u32| i * (n + 1) + j;
        for i in 0..n {
            for j in 0..n {
                m.triangles.push([k(i, j), k(i + 1, j), k(i + 1, j + 1)]);
                m.triangles.push([k(i, j), k(i + 1, j + 1), k(i, j + 1)]);
                m.tri_face.push(0);
                m.tri_face.push(0);
            }
        }
        m
    }

    /// The nearest pair within `limit`, met first in the order of the walk over every pair.
    fn first_nearest(a: &TriangleSet, b: &TriangleSet, limit: f64) -> Option<MeshClosest> {
        let mut best: Option<MeshClosest> = None;
        a.within(b, f64::INFINITY, |c| {
            if c.distance <= limit && best.is_none_or(|m| c.distance < m.distance) {
                best = Some(c);
            }
        });
        best
    }

    fn bits(c: Option<MeshClosest>) -> Option<(u64, [u64; 6], u32, u32)> {
        c.map(|c| (c.distance.to_bits(), [c.a.x, c.a.y, c.a.z, c.b.x, c.b.y, c.b.z].map(f64::to_bits), c.tri_a, c.tri_b))
    }

    /// Stopping at the first pair at distance 0 keeps the same answer to the bit as walking every
    /// pair: grids lying on one another, crossing, meeting along an edge and apart. Crossing and
    /// along the edge, the nearest pair is at distance 0 exactly, where the walk stops.
    #[test]
    fn the_nearest_pair_is_the_first_met_at_the_least_distance() {
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let floor = TriangleSet::new(&grid(Vec3::ZERO, x, y, 40));
        let cases = [
            ("on the floor", grid(Vec3::new(0.5, 0.25, 0.0), x, y, 40), false),
            ("through the floor", grid(Vec3::new(0.3, 0.2, -5.0), x + z * 0.25, y, 40), true),
            ("along an edge", grid(Vec3::new(40.0, 0.0, 0.0), y, x + z * 0.5, 40), true),
            ("above the floor", grid(Vec3::new(0.5, 0.25, 0.5), x, y, 40), false),
        ];
        let others: Vec<_> = cases.iter().map(|(_, mesh, _)| TriangleSet::new(mesh)).collect();
        std::thread::scope(|scope| {
            for ((name, _, meets), other) in cases.iter().zip(&others) {
                let floor = &floor;
                scope.spawn(move || {
                    // Walking every pair once gives the first global-minimum pair `best_all`:
                    // for any `limit`, `first_nearest(..., limit)` is bit-for-bit identical to
                    // `best_all.filter(|m| m.distance <= limit)`.
                    let best_all = first_nearest(floor, other, f64::INFINITY);
                    for limit in [f64::INFINITY, 1.0, 0.1, 0.0] {
                        let got = floor.closest(other, limit);
                        let want = best_all.filter(|m| m.distance <= limit);
                        assert_eq!(bits(got), bits(want), "{name}, limit {limit}");
                        if *meets {
                            assert_eq!(got.map(|c| c.distance), Some(0.0), "{name}, limit {limit}");
                        }
                    }
                });
                scope.spawn(move || {
                    assert_eq!(bits(other.closest(floor, 1.0)), bits(first_nearest(other, floor, 1.0)), "{name}, swapped");
                });
            }
        });
    }

    /// Turned parallel triangles whose equally near feature pairs can differ in the last bit of
    /// `len2()` still pick the exact same nearest point pair as comparing `sqrt` distances (#46059).
    #[test]
    fn triangle_distance_matches_sqrt_tie_break_on_turned_parallel_faces() {
        fn triangle_distance_sqrt_ref(s: &[Vec3; 3], t: &[Vec3; 3]) -> (f64, Vec3, Vec3) {
            let edges = |x: &[Vec3; 3]| [(x[0], x[1]), (x[1], x[2]), (x[2], x[0])];
            let s_edges = edges(s);
            let t_edges = edges(t);
            for (p, q) in s_edges {
                if let Some(x) = segment_through(p, q, t) {
                    return (0.0, x, x);
                }
            }
            for (p, q) in t_edges {
                if let Some(x) = segment_through(p, q, s) {
                    return (0.0, x, x);
                }
            }
            let mut best = (f64::INFINITY, s[0], t[0]);
            let mut keep = |a: Vec3, b: Vec3| {
                let d = a.dist(b);
                if d < best.0 {
                    best = (d, a, b);
                }
            };
            for &p in s {
                keep(p, closest_on_triangle(p, t[0], t[1], t[2]));
            }
            for &q in t {
                keep(closest_on_triangle(q, s[0], s[1], s[2]), q);
            }
            for (p0, p1) in s_edges {
                for (q0, q1) in t_edges {
                    let (a, b) = closest_on_segments(p0, p1, q0, q1);
                    keep(a, b);
                }
            }
            best
        }

        let rot = |ax: f64, ay: f64, az: f64, v: Vec3| {
            let (sx, cx) = cad_geom::det::sin_cos(ax);
            let (sy, cy) = cad_geom::det::sin_cos(ay);
            let (sz, cz) = cad_geom::det::sin_cos(az);
            let v = Vec3::new(v.x, v.y * cx - v.z * sx, v.y * sx + v.z * cx);
            let v = Vec3::new(v.x * cy + v.z * sy, v.y, -v.x * sy + v.z * cy);
            Vec3::new(v.x * cz - v.y * sz, v.x * sz + v.y * cz, v.z)
        };
        let base_s = tri([0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [0.0, 40.0, 0.0]);
        let base_t = tri([5.0, 5.0, 3.7], [45.0, 5.0, 3.7], [5.0, 45.0, 3.7]);
        let mut checked = 0usize;
        for ix in 0..8 {
            for iy in 0..8 {
                for iz in 0..8 {
                    let (ax, ay, az) = (f64::from(ix) * 0.37 + 0.13, f64::from(iy) * 0.41 + 0.19, f64::from(iz) * 0.43 + 0.23);
                    let shift = Vec3::new(f64::from(ix) * 1.7 - 5.0, f64::from(iy) * 2.3 - 7.0, f64::from(iz) * 1.1 - 3.0);
                    let s = base_s.map(|p| rot(ax, ay, az, p) + shift);
                    let t = base_t.map(|p| rot(ax, ay, az, p) + shift);
                    let (gd, ga, gb) = triangle_distance(&s, &t);
                    let (wd, wa, wb) = triangle_distance_sqrt_ref(&s, &t);
                    assert_eq!(gd.to_bits(), wd.to_bits(), "case {checked}: dist mismatch");
                    assert_eq!(
                        [ga.x, ga.y, ga.z, gb.x, gb.y, gb.z].map(f64::to_bits),
                        [wa.x, wa.y, wa.z, wb.x, wb.y, wb.z].map(f64::to_bits),
                        "case {checked}: nearest point pair mismatch"
                    );
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 512);
    }
}
