//! Operations on source facets in their original units.

use super::geometry::{bounds_of, relative, Bounds};
use crate::math::det;
use crate::mesh_reduce::volume::Volume;
use crate::Vec3;
use std::collections::HashMap;

/// Why a source boundary cannot be processed.
#[derive(thiserror::Error, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Invalid coordinates, indices or tolerance.
    #[error("invalid source facet or tolerance")]
    Invalid,
    /// The caller's work limit or the result's index capacity was reached.
    #[error("source facet work or vertex limit exceeded")]
    Limit,
}

/// Source points and triangles over them.
pub type IndexedFacets = (Vec<[f64; 3]>, Vec<[u32; 3]>);

/// The mass properties moved to `cad_geom::mass`; this path keeps them for the kernel's callers.
pub use cad_geom::mass::{closed_mesh_mass_properties, MeshMassProperties};

/// Weld to the first retained corner within `tolerance`, preserving source order.
/// Unlike transitive coincidence for boundary detection, a discarded point cannot
/// draw a more distant corner into the group.
pub fn weld(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<IndexedFacets, Refusal> {
    weld_mapped(positions, triangles, tolerance, &mut || false).map(|(welded, _)| welded)
}

/// [`weld`], with the corner each given point became (by index into the welded corners). `cancel` is
/// asked now and then whether to stop, which is then a [`Refusal::Limit`].
pub(crate) fn weld_mapped(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    tolerance: f64,
    cancel: &mut dyn FnMut() -> bool,
) -> Result<(IndexedFacets, Vec<u32>), Refusal> {
    let width = 2. * tolerance;
    if tolerance <= 0. || !width.is_finite() {
        return Err(Refusal::Invalid);
    }
    let mut cells: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
    let mut kept: Vec<[f64; 3]> = Vec::new();
    let mut remap = Vec::new();
    remap
        .try_reserve_exact(positions.len())
        .map_err(|_| Refusal::Limit)?;
    for (n, &p) in positions.iter().enumerate() {
        if n % 1024 == 1023 && cancel() {
            return Err(Refusal::Limit);
        }
        if !p.iter().all(|c| c.is_finite()) {
            return Err(Refusal::Invalid);
        }
        let at = p.map(|x| x / width);
        let [x, y, z] = at.map(|x| x.floor() as i64);
        let [a, b, c] = at.map(|x| if x - x.floor() < 0.5 { -1 } else { 1 });
        let mut found = None;
        'near: for dx in [0, a] {
            for dy in [0, b] {
                for dz in [0, c] {
                    let (Some(i), Some(j), Some(k)) =
                        (x.checked_add(dx), y.checked_add(dy), z.checked_add(dz))
                    else {
                        continue;
                    };
                    for &id in cells.get(&[i, j, k]).into_iter().flatten() {
                        let q = kept.get(id as usize).ok_or(Refusal::Invalid)?;
                        if Vec3::from(*q).distance_squared(p.into()) <= tolerance * tolerance {
                            found = Some(id);
                            break 'near;
                        }
                    }
                }
            }
        }
        remap.push(if let Some(id) = found {
            id
        } else {
            let id = u32::try_from(kept.len()).map_err(|_| Refusal::Limit)?;
            kept.push(p);
            cells.entry([x, y, z]).or_default().push(id);
            id
        });
    }
    let mut faces = Vec::new();
    faces
        .try_reserve_exact(triangles.len())
        .map_err(|_| Refusal::Limit)?;
    for &tri in triangles {
        let [Some(&a), Some(&b), Some(&c)] = tri.map(|id| remap.get(id as usize)) else {
            return Err(Refusal::Invalid);
        };
        if a != b && b != c && c != a {
            faces.push([a, b, c]);
        }
    }
    Ok(((kept, faces), remap))
}

/// A triangle mesh in source units (millimetres for building models): corners, and triangles
/// that name them by index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub(super) positions: Vec<[f64; 3]>,
    pub(super) triangles: Vec<[u32; 3]>,
}

impl Mesh {
    /// The mesh of these corners and triangles, taken as they are.
    pub fn new(positions: Vec<[f64; 3]>, triangles: Vec<[u32; 3]>) -> Self {
        Self {
            positions,
            triangles,
        }
    }

    /// Its corners.
    pub fn positions(&self) -> &[[f64; 3]] {
        &self.positions
    }

    /// Its triangles, by the indices of their corners.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Its corners and triangles, given up.
    pub fn into_parts(self) -> IndexedFacets {
        (self.positions, self.triangles)
    }

    /// Whether it has no triangles.
    pub fn is_empty(&self) -> bool {
        self.triangles.is_empty()
    }

    fn corners(&self, t: [u32; 3]) -> Option<[[f64; 3]; 3]> {
        let [a, b, c] = t.map(|i| self.positions.get(i as usize).copied());
        Some([a?, b?, c?])
    }

    /// The volume the mesh encloses: meaningful for a closed mesh whose faces look outwards
    /// (negative when they look inwards).
    ///
    /// It is measured from one of the mesh's own corners, not from the origin of coordinates:
    /// for a closed mesh that is all the same, but a building stands hundreds of metres from its
    /// site's origin, and out there a volume is a small difference of huge numbers, and any
    /// hair's-breadth gap in the surface is taken for cubic metres.
    pub fn volume_mm3(&self) -> f64 {
        let Some(&from) = self.positions.first() else {
            return 0.0;
        };
        let mut volume = Volume::new(from.into());
        for corners in self.triangles.iter().filter_map(|t| self.corners(*t)) {
            volume.add(corners.map(Vec3::from));
        }
        volume.value()
    }

    /// The area of all its triangles.
    pub fn area_mm2(&self) -> f64 {
        self.triangles
            .iter()
            .filter_map(|t| self.corners(*t))
            .map(|[a, b, c]| {
                let a = Vec3::from(a);
                (Vec3::from(b) - a).cross(Vec3::from(c) - a).length() / 2.0
            })
            .sum()
    }

    /// The lowest and the highest corner of the box around its corners.
    pub fn bounds(&self) -> Option<Bounds> {
        bounds_of(self.positions.iter().copied())
    }

    /// The centre of mass of a closed mesh (of its corners, for one that encloses nothing).
    /// Like [`Mesh::volume_mm3`] it is measured from one of the mesh's own corners.
    pub fn middle(&self) -> [f64; 3] {
        let Some(&from) = self.positions.first() else {
            return [0.0; 3];
        };
        let (mut volume, mut moment) = (0.0, [0.0; 3]);
        for t in &self.triangles {
            let Some([a, b, c]) = self.corners(*t).map(|c| c.map(|p| relative(p, from))) else {
                continue;
            };
            let part = (a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0;
            volume += part;
            for (sum, ((a, b), c)) in moment.iter_mut().zip(a.into_iter().zip(b).zip(c)) {
                *sum += part * (a + b + c) / 4.0;
            }
        }
        if volume.abs() < 1e-9 {
            let count = self.positions.len() as f64;
            return self.positions.iter().fold([0.0; 3], |sum, p| {
                [
                    sum[0] + p[0] / count,
                    sum[1] + p[1] / count,
                    sum[2] + p[2] / count,
                ]
            });
        }
        [
            from[0] + moment[0] / volume,
            from[1] + moment[1] / volume,
            from[2] + moment[2] / volume,
        ]
    }

    /// Whether the mesh bounds a solid: every edge of a triangle is met by exactly one edge of
    /// another, running the other way. Points that coincide (to a micrometre) count as one.
    pub fn is_closed(&self) -> bool {
        let mut ids: HashMap<[i64; 3], u32> = HashMap::new();
        let mut id_of = |p: [f64; 3]| {
            let next = ids.len() as u32;
            *ids.entry(p.map(|c| (c * 1000.0).round() as i64))
                .or_insert(next)
        };
        let mut edges: HashMap<(u32, u32), i32> = HashMap::new();
        for t in &self.triangles {
            let Some([a, b, c]) = self.corners(*t) else {
                return false;
            };
            let [a, b, c] = [id_of(a), id_of(b), id_of(c)];
            for (from, to) in [(a, b), (b, c), (c, a)] {
                if from == to {
                    continue;
                }
                // One way counts up, the other down: a closed mesh nets zero on every edge,
                // each way used once.
                let (key, way) = if from < to {
                    ((from, to), 1)
                } else {
                    ((to, from), -1)
                };
                *edges.entry(key).or_insert(0) += way;
            }
        }
        !edges.is_empty() && edges.values().all(|net| *net == 0)
    }

    /// Add a face's points and triangles (indices over those points).
    pub fn push_face(&mut self, points: &[[f64; 3]], triangles: &[[u32; 3]]) {
        let base = self.positions.len() as u32;
        self.positions.extend_from_slice(points);
        self.triangles
            .extend(triangles.iter().map(|t| t.map(|i| i + base)));
    }

    /// Add another mesh's corners and triangles, its corners kept apart from these.
    pub fn append(&mut self, other: &Mesh) {
        self.push_face(&other.positions, &other.triangles);
    }

    /// Move every corner where `place` puts it.
    pub fn map_positions(&mut self, mut place: impl FnMut([f64; 3]) -> [f64; 3]) {
        for p in &mut self.positions {
            *p = place(*p);
        }
    }

    /// Turn every triangle round, so the mesh looks the other way.
    pub fn turn_inside_out(&mut self) {
        for t in &mut self.triangles {
            let [a, b, c] = *t;
            *t = [a, c, b];
        }
    }

    /// The mesh turned the right way when it encloses less than nothing.
    #[must_use]
    pub fn outwards(mut self) -> Self {
        if self.volume_mm3() < 0.0 {
            self.turn_inside_out();
        }
        self
    }

    /// Merge points that coincide (to a micrometre), so faces that meet share their corners and
    /// a closed shape reads as closed (see [`weld`]).
    pub fn weld(&mut self) -> Result<(), Refusal> {
        (self.positions, self.triangles) = weld(&self.positions, &self.triangles, 1e-3)?;
        Ok(())
    }

    /// A round bar of `radius` along `path`, closed at both ends: how a reinforcing bar or a
    /// pipe swept along its centre line is meshed. The round is a polygon of `sides` corners on
    /// the circle.
    pub fn tube(path: &[[f64; 3]], radius: f64, sides: u32) -> Self {
        let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let add = |a: [f64; 3], b: [f64; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let unit = |v: [f64; 3]| {
            let len = dot(v, v).sqrt();
            (len > 1e-9).then(|| v.map(|c| c / len))
        };
        // Points that repeat give no direction.
        let mut points: Vec<[f64; 3]> = Vec::new();
        for p in path {
            if points
                .last()
                .is_none_or(|last| unit(sub(*p, *last)).is_some())
            {
                points.push(*p);
            }
        }
        let mut mesh = Self::default();
        let (Some(&head), Some(&tail)) = (points.first(), points.last()) else {
            return mesh;
        };
        if points.len() < 2 || sides < 3 || radius <= 0.0 {
            return mesh;
        }
        // The round's corners are carried from point to point as offsets from the centre line,
        // square to the leg they are on. At a bend they slide along the leg onto the plane that
        // halves the bend (a mitre), so both legs keep their radius up to the corner.
        let along = |i: usize| {
            match (points.get(i), points.get(i + 1)) {
                (Some(&from), Some(&to)) => unit(sub(to, from)),
                _ => None,
            }
            .unwrap_or([0.0, 0.0, 1.0])
        };
        let first = along(0);
        let seed = if first[2].abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let normal =
            unit(sub(seed, first.map(|c| c * dot(seed, first)))).unwrap_or([1.0, 0.0, 0.0]);
        let side = Vec3::from(first).cross(normal.into()).to_array();
        let mut offsets: Vec<[f64; 3]> = (0..sides)
            .map(|k| {
                let angle = std::f64::consts::TAU * f64::from(k) / f64::from(sides);
                let (c, s) = (radius * det::cos(angle), radius * det::sin(angle));
                [
                    c * normal[0] + s * side[0],
                    c * normal[1] + s * side[1],
                    c * normal[2] + s * side[2],
                ]
            })
            .collect();
        let count = points.len();
        for (i, &centre) in points.iter().enumerate() {
            if i > 0 && i + 1 < count {
                let (before, after) = (along(i - 1), along(i));
                let halving = unit(add(before, after)).unwrap_or(before);
                let lean = dot(before, halving);
                for offset in &mut offsets {
                    // A bend sharper than a hairpin's gets no mitre: its point would reach far
                    // out.
                    let slide = if lean > 0.3 {
                        dot(*offset, halving) / lean
                    } else {
                        0.0
                    };
                    let corner = sub(*offset, before.map(|c| c * slide));
                    mesh.positions.push(add(centre, corner));
                    *offset = sub(corner, after.map(|c| c * dot(corner, after)));
                }
            } else {
                mesh.positions
                    .extend(offsets.iter().map(|&offset| add(centre, offset)));
            }
        }
        let ring = |i: usize, k: u32| (i as u32) * sides + k % sides.max(1);
        for i in 0..count - 1 {
            for k in 0..sides {
                let (a, b, c, d) = (
                    ring(i, k),
                    ring(i, k + 1),
                    ring(i + 1, k + 1),
                    ring(i + 1, k),
                );
                mesh.triangles.push([a, b, c]);
                mesh.triangles.push([a, c, d]);
            }
        }
        let last = count - 1;
        let start = mesh.positions.len() as u32;
        let end = start + 1;
        mesh.positions.push(head);
        mesh.positions.push(tail);
        for k in 0..sides {
            mesh.triangles.push([start, ring(0, k + 1), ring(0, k)]);
            mesh.triangles.push([end, ring(last, k), ring(last, k + 1)]);
        }
        mesh
    }

    /// A sampled annular tube, using the same transported rings as [`Mesh::tube`].
    pub fn hollow_tube(
        path: &[[f64; 3]],
        radius: f64,
        inner_radius: f64,
        sides: u32,
    ) -> Option<Self> {
        if !radius.is_finite()
            || !inner_radius.is_finite()
            || inner_radius <= 0.0
            || inner_radius >= radius
        {
            return None;
        }
        let mut outer = Self::tube(path, radius, sides);
        let inner = Self::tube(path, inner_radius, sides);
        let cap_triangles = 2 * sides as usize;
        let walls = outer.triangles.len().checked_sub(cap_triangles)?;
        let points = outer.positions.len().checked_sub(2)?;
        if points < 2 * sides as usize || inner.positions.len() != outer.positions.len() {
            return None;
        }
        outer.triangles.truncate(walls);
        outer.positions.truncate(points);
        let offset = u32::try_from(points).ok()?;
        outer
            .positions
            .extend_from_slice(inner.positions.get(..points)?);
        outer.triangles.extend(
            inner
                .triangles
                .get(..walls)?
                .iter()
                .map(|&[a, b, c]| [a + offset, c + offset, b + offset]),
        );
        let last = offset.checked_sub(sides)?;
        for k in 0..sides {
            let next = (k + 1) % sides.max(1);
            outer.triangles.extend([
                [k, offset + next, next],
                [k, offset + k, offset + next],
                [last + k, last + next, offset + last + next],
                [last + k, offset + last + next, offset + last + k],
            ]);
        }
        Some(outer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The kernel's mass properties before they moved to `cad_geom::mass`, verbatim.
    mod oracle {
        use crate::Vec3;

        /// Integrate over an indexed mesh whose edges each occur once in both directions.
        /// Returns `None` for missing vertices, non-finite results or volume at most 1e-12.
        pub fn closed_mesh_mass_properties<P: Copy + Into<[f64; 3]>>(
            points: &[P],
            triangles: &[[u32; 3]],
        ) -> Option<super::MeshMassProperties> {
            let point = |i: u32| points.get(i as usize).map(|p| Vec3::from((*p).into()));
            // Using a corner keeps both the tetrahedra and the parallel-axis correction
            // on the scale of the part, however far it lies from the coordinate origin.
            let origin = point(triangles.first()?[0])?;
            let mut edges = std::collections::HashSet::new();
            let mut six = 0.0;
            let mut first = Vec3::ZERO;
            let mut second = [[0.0; 3]; 3];
            for &[i, j, k] in triangles {
                for edge in [(i, j), (j, k), (k, i)] {
                    if !edges.insert(edge) {
                        return None;
                    }
                }
                let [a, b, c] = [point(i)?, point(j)?, point(k)?].map(|p| p - origin);
                let det = a.dot(b.cross(c));
                let sum = a + b + c;
                six += det;
                first += sum * det;
                // Integral of x xᵀ over (0,a,b,c) = det/120 · (Σ p pᵀ + sum sumᵀ).
                let axes = [
                    [a.x, b.x, c.x, sum.x],
                    [a.y, b.y, c.y, sum.y],
                    [a.z, b.z, c.z, sum.z],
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
            let local_center = first / (4.0 * six);
            let c = local_center.to_array();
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
            let centroid = (origin + local_center).to_array();
            centroid
                .iter()
                .chain(inertia.iter().flatten())
                .all(|v| v.is_finite())
                .then_some(super::MeshMassProperties {
                    volume,
                    centroid,
                    inertia,
                })
        }
    }

    #[test]
    fn closed_mesh_mass_properties_match_the_kernel_code_they_came_from_bit_for_bit() {
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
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
        let bits = |m: Option<MeshMassProperties>| {
            m.map(|m| {
                let mut out = vec![m.volume.to_bits()];
                out.extend(m.centroid.map(f64::to_bits));
                out.extend(m.inertia.iter().flatten().map(|v| v.to_bits()));
                out
            })
        };
        let special = [0.0, -0.0, f64::NAN, f64::INFINITY, 1e-300, 1e300];
        let mut solved = 0;
        for case in 0..20_000 {
            let scale = [1e-6, 1e-3, 1.0, 1e3, 1e6, 1e9][case % 6];
            let offset = [next(), next(), next()].map(|v| v * scale * 1e3);
            let jitter = next().abs() * 0.4;
            let mut points: Vec<[f64; 3]> = (0..8)
                .map(|i| {
                    [i & 1, (i >> 1) & 1, (i >> 2) & 1]
                        .map(f64::from)
                        .map(|c| c + next() * jitter)
                        .iter()
                        .zip(offset)
                        .map(|(c, o)| c * scale + o)
                        .collect::<Vec<_>>()
                        .try_into()
                        .unwrap()
                })
                .collect();
            if case % 40 == 0 {
                points[case / 40 % 8][case % 3] = special[case / 40 % special.len()];
            }
            let mesh: &[[u32; 3]] = match case % 25 {
                0 => &triangles[1..],
                1 => &[],
                _ => &triangles,
            };
            let ours = closed_mesh_mass_properties(&points, mesh);
            solved += usize::from(ours.is_some());
            assert_eq!(
                bits(ours),
                bits(oracle::closed_mesh_mass_properties(&points, mesh)),
                "case {case}"
            );
        }
        assert!(solved > 15_000, "{solved}");
    }

    #[test]
    fn a_discarded_vertex_does_not_extend_the_weld_radius() {
        let pts = [[0., 0., 0.], [0.8, 0., 0.], [1.6, 0., 0.], [0., 3., 0.]];
        let (points, faces) = weld(&pts, &[[1, 2, 3], [0, 1, 3]], 1.).unwrap();
        assert_eq!(points, [pts[0], pts[2], pts[3]]);
        assert_eq!(faces, [[0, 1, 2]]);
        assert_eq!(weld(&pts, &[[0, 1, 4]], 1.), Err(Refusal::Invalid));
    }

    #[test]
    fn a_tube_is_closed_and_follows_its_path_round_a_bend() {
        // Straight: the polygon's area times the length, whichever way it runs.
        let area = |sides: u32, radius: f64| {
            0.5 * f64::from(sides)
                * radius
                * radius
                * det::sin(std::f64::consts::TAU / f64::from(sides))
        };
        for end in [
            [0.0_f64, 0.0, 1000.0],
            [1000.0, 0.0, 0.0],
            [300.0, -400.0, 1200.0],
        ] {
            let length = Vec3::from(end).length();
            let straight = Mesh::tube(&[[0.0; 3], end], 4.0, 8);
            assert!(straight.is_closed());
            assert!(
                (straight.volume_mm3() - area(8, 4.0) * length).abs() < 1e-6,
                "closed and outward towards {end:?}"
            );
        }
        // Bent at a right angle: both legs keep their radius, and the bar reaches both ends.
        let bent = Mesh::tube(&[[0.0; 3], [0.0, 0.0, 500.0], [300.0, 0.0, 500.0]], 4.0, 8);
        let (low, high) = bent.bounds().unwrap();
        assert!(low[2].abs() < 1e-9 && (high[0] - 300.0).abs() < 1e-9);
        assert!(
            (high[1] - low[1] - 8.0).abs() < 1.0,
            "a bar 8 mm across: {}",
            high[1] - low[1]
        );
        // Mitred, the legs lose nothing at the corner.
        assert!(
            (bent.volume_mm3() - area(8, 4.0) * 800.0).abs() < 1e-6,
            "{}",
            bent.volume_mm3()
        );
        // Hollow, the bore is taken out and the ends become rings.
        let hollow = Mesh::hollow_tube(&[[0.0; 3], [0.0, 0.0, 1000.0]], 4.0, 3.0, 8).unwrap();
        assert!(hollow.is_closed());
        assert!((hollow.volume_mm3() - (area(8, 4.0) - area(8, 3.0)) * 1000.0).abs() < 1e-6);
        assert_eq!(
            Mesh::hollow_tube(&[[0.0; 3], [0.0, 0.0, 1.0]], 4.0, 4.0, 8),
            None
        );
    }

    #[test]
    fn a_long_thin_tetrahedron_keeps_its_moment_about_its_long_axis() {
        let length = 1e9;
        let base = Vec3::new(100_000.0, -200_000.0, 50_000.0);
        let points = [
            base,
            base + Vec3::new(length, 0.0, 0.0),
            base + Vec3::new(0.0, 4.0, 0.0),
            base + Vec3::new(0.0, 0.0, 6.0),
        ]
        .map(Vec3::to_array);
        let triangles = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let m = closed_mesh_mass_properties(&points, &triangles).unwrap();
        // Ixx = mass · (Var(y) + Var(z)) for a uniform right tetrahedron.
        let expected = (length * 4.0 * 6.0 / 6.0) * 3.0 * (16.0 + 36.0) / 80.0;
        assert!((m.inertia[0][0] - expected).abs() < expected * 1e-12);
    }

    #[test]
    fn measures_skip_triangles_that_name_missing_corners() {
        let mut mesh = Mesh::new(
            vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
            vec![[0, 1, 2], [0, 1, 9]],
        );
        assert!((mesh.area_mm2() - 0.5).abs() < 1e-12);
        assert!(!mesh.is_closed());
        mesh.turn_inside_out();
        assert_eq!(mesh.triangles(), [[0, 2, 1], [0, 9, 1]]);
    }
}
