//! Operations on source facets in their original units.

use crate::geom::extent3d::Extent3d;
use crate::mesh_reduce::volume::Volume;
use crate::Vec3;
use std::collections::HashMap;

/// Opposite corners of the axis-aligned bounding box, in source coordinates.
pub type Bounds = ([f64; 3], [f64; 3]);

pub(super) fn bounds_of(points: impl IntoIterator<Item = [f64; 3]>) -> Option<Bounds> {
    let mut points = points.into_iter();
    let first = Vec3::from(points.next()?);
    let mut extent = Extent3d::from_points(first, first);
    for point in points {
        extent.add_point(point.into());
    }
    Some((extent.min.to_array(), extent.max.to_array()))
}

fn relative(point: [f64; 3], origin: [f64; 3]) -> [f64; 3] {
    (Vec3::from(point) - Vec3::from(origin)).to_array()
}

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

/// Weld to the first retained corner within `tolerance`, preserving source order.
/// Unlike transitive coincidence for boundary detection, a discarded point cannot
/// draw a more distant corner into the group.
pub fn weld(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<IndexedFacets, Refusal> {
    weld_mapped(positions, triangles, tolerance).map(|(welded, _)| welded)
}

/// [`weld`], with the corner each given point became (by index into the welded corners).
pub(crate) fn weld_mapped(
    positions: &[[f64; 3]],
    triangles: &[[u32; 3]],
    tolerance: f64,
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
    for &p in positions {
        if !p.iter().all(|c| c.is_finite()) {
            return Err(Refusal::Invalid);
        }
        let at = p.map(|x| x / width);
        let [x, y, z] = at.map(|x| x.floor() as i64);
        let [a, b, c] = at.map(|x| if x - x.floor() < 0.5 { -1 } else { 1 });
        let mut found = None;
        for dx in [0, a] {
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
                            found = Some(found.map_or(id, |previous: u32| previous.min(id)));
                            break;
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

    /// Mutable access to the mesh's source corners.
    pub fn positions_mut(&mut self) -> &mut Vec<[f64; 3]> {
        &mut self.positions
    }

    /// Its triangles, by the indices of their corners.
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Mutable access to the mesh's source triangles.
    pub fn triangles_mut(&mut self) -> &mut Vec<[u32; 3]> {
        &mut self.triangles
    }

    /// Mutable access to the mesh's source corners and triangles together.
    pub fn parts_mut(&mut self) -> (&mut Vec<[f64; 3]>, &mut Vec<[u32; 3]>) {
        (&mut self.positions, &mut self.triangles)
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
        let Some([from, _, _]) = self.triangles.iter().find_map(|t| self.corners(*t)) else {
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
        let mut edges: HashMap<(u32, u32), (u32, i32)> = HashMap::new();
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
                let (count, net) = edges.entry(key).or_default();
                *count += 1;
                *net += way;
                if *count > 2 {
                    return false;
                }
            }
        }
        !edges.is_empty() && edges.values().all(|&(count, net)| count == 2 && net == 0)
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weld_prefers_source_order_across_neighbouring_cells() {
        let pts = [[-0.1, 0., 0.], [1.1, 0., 0.], [0.5, 0., 0.], [0., 3., 0.]];
        let (points, triangles) = weld(&pts, &[[2, 1, 3]], 1.).unwrap();
        assert_eq!(points, [pts[0], pts[1], pts[3]]);
        assert_eq!(triangles, [[0, 1, 2]]);
    }

    #[test]
    fn balanced_edges_with_four_uses_are_not_closed() {
        let points = vec![[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        assert!(Mesh::new(points.clone(), faces.to_vec()).is_closed());
        assert!(!Mesh::new(points, faces.repeat(2)).is_closed());
    }

    #[test]
    fn volume_is_measured_from_a_corner_its_triangles_use() {
        // The first point is one no triangle names, far off like a site's origin: measured from
        // there, the volume would be a small difference of huge numbers.
        let points = vec![
            [1e9, 1e9, 1e9],
            [0., 0., 0.],
            [10., 0., 0.],
            [0., 10., 0.],
            [0., 0., 10.],
        ];
        let faces = vec![[1, 3, 2], [1, 2, 4], [1, 4, 3], [2, 3, 4]];
        let mesh = Mesh::new(points, faces);
        assert!(mesh.is_closed());
        assert!(
            (mesh.volume_mm3() - 1000. / 6.).abs() < 1e-9,
            "{}",
            mesh.volume_mm3()
        );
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
