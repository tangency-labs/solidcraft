//! Display-only reduction for small raster previews of indexed surfaces.
use crate::vec_geom::Vec3Geom as _;
use cad_mesh::Mesh;
use cad_values::Vec3;
use std::collections::{HashMap, HashSet};

/// Borrowed display vertices and their triangle indices.
#[derive(Clone, Copy)]
pub struct Facets<'a> {
    points: &'a [Vec3],
    triangles: &'a [[u32; 3]],
}

impl<'a> Facets<'a> {
    /// Borrow an indexed surface without copying the original arrays.
    pub fn new(points: &'a [Vec3], triangles: &'a [[u32; 3]]) -> Self {
        Self { points, triangles }
    }

    /// Borrow the visible facets of a display mesh.
    pub fn from_mesh(mesh: &'a Mesh) -> Self {
        Self::new(&mesh.positions, &mesh.triangles)
    }

    /// Larger of the two input lengths, for budgeting preview work.
    pub fn input_size(&self) -> usize {
        self.points.len().max(self.triangles.len())
    }
}

/// Unlike error-measured display levels, a small raster needs a hard triangle cap.
/// Collapse vertices onto a progressively coarser grid. Visit every face at each
/// resolution: sampling faces punches holes even in large, flat sides of a solid.
pub fn reduced(source: Facets<'_>, origin: Vec3, diagonal: f64, budget: usize) -> Option<Mesh> {
    let Facets { points, triangles } = source;
    if budget == 0 {
        return None;
    }
    let mut divisions = 128;
    // Keep narrow axes distinct even when a whole strip fits inside one long-axis cell.
    let mut extent = Vec3::ZERO;
    if triangles.len() > budget {
        for p in points.iter().filter(|p| p.is_finite()) {
            let d = *p - origin;
            extent.x = extent.x.max(d.x);
            extent.y = extent.y.max(d.y);
            extent.z = extent.z.max(d.z);
        }
    }
    let dense = triangles.len() > budget;
    'grid: loop {
        let mut mesh = Mesh::default();
        let mut faces = HashSet::new();
        let step = diagonal / f64::from(divisions);
        if dense && (!step.is_finite() || step <= 0.0) {
            return None;
        }
        let key = |v: Vec3| {
            let d = v - origin;
            let cell = |x: f64, span: f64| {
                if span > 0.0 {
                    (x / step.min(span / 2.0)).round() as i32
                } else {
                    0
                }
            };
            [
                cell(d.x, extent.x),
                cell(d.y, extent.y),
                cell(d.z, extent.z),
            ]
        };
        // Keep each cluster on the original surface. Snapping to the centre of the
        // grid cell makes a smooth curved scan look like a staircase.
        let mut centers = HashMap::new();
        if dense {
            for &v in points.iter().filter(|v| v.is_finite()) {
                let (sum, count) = centers.entry(key(v)).or_insert((Vec3::ZERO, 0u32));
                *sum += v;
                *count = count.checked_add(1)?;
                if centers.len() > budget.saturating_mul(4) && divisions > 1 {
                    divisions >>= 1;
                    continue 'grid;
                }
            }
        }
        for tri in triangles {
            let [Some(a), Some(b), Some(c)] = tri.map(|i| points.get(i as usize).copied()) else {
                continue;
            };
            let mut p = [a, b, c];
            if !p.iter().all(|v| v.is_finite()) {
                continue;
            }
            if dense {
                let keys = p.map(key);
                let mut sorted = keys;
                sorted.sort_unstable();
                if sorted[0] == sorted[1] || sorted[1] == sorted[2] || !faces.insert(sorted) {
                    continue;
                }
                for (vertex, k) in p.iter_mut().zip(keys) {
                    let (sum, count) = centers.get(&k)?;
                    *vertex = *sum * f64::from(*count).recip();
                }
            }
            let [a, b, c] = p;
            let Some(normal) = (b - a).cross(c - a).normalized() else {
                continue;
            };
            let first = u32::try_from(mesh.positions.len()).ok()?;
            first.checked_add(2)?;
            mesh.positions.extend([a, b, c]);
            mesh.normals.extend([normal; 3]);
            mesh.triangles.push([first, first + 1, first + 2]);
            mesh.tri_face.push(0);
            if mesh.triangles.len() > budget {
                break;
            }
        }
        if mesh.triangles.len() <= budget {
            return Some(mesh);
        }
        if divisions <= 1 {
            return None;
        }
        divisions >>= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_narrow_strip_keeps_both_sides() {
        let points: Vec<_> = (0..=1024)
            .map(f64::from)
            .flat_map(|x| [Vec3::new(x, 0., 0.), Vec3::new(x, 3., 0.)])
            .collect();
        let triangles: Vec<_> = (0..1024u32)
            .flat_map(|i| {
                let j = i * 2;
                [[j, j + 2, j + 1], [j + 1, j + 2, j + 3]]
            })
            .collect();
        let mesh = reduced(Facets::new(&points, &triangles), Vec3::ZERO, 1024.01, 256).unwrap();
        assert!((1..=256).contains(&mesh.triangle_count()));
        assert!(mesh.positions.iter().any(|p| p.y == 3.0));
        assert!(mesh.positions.iter().any(|p| p.y == 0.0));
    }

    #[test]
    fn a_dense_sheet_keeps_its_surface_coverage() {
        const SIDE: u32 = 96;
        let points: Vec<_> = (0..=SIDE)
            .flat_map(|y| (0..=SIDE).map(move |x| Vec3::new(x.into(), y.into(), 0.0)))
            .collect();
        let mut triangles = Vec::new();
        for y in 0..SIDE {
            for x in 0..SIDE {
                let a = y * (SIDE + 1) + x;
                let b = a + SIDE + 1;
                triangles.extend([[a, a + 1, b], [a + 1, b + 1, b]]);
            }
        }
        let diagonal = f64::from(SIDE) * 2.0_f64.sqrt();
        let budget = 2_000;
        let mesh = reduced(
            Facets::new(&points, &triangles),
            Vec3::ZERO,
            diagonal,
            budget,
        )
        .unwrap();
        assert!(mesh.triangles.len() <= budget);
        let area: f64 = mesh
            .triangles
            .iter()
            .map(|tri| {
                let [a, b, c] = tri.map(|i| mesh.positions[i as usize]);
                0.5 * (b - a).cross(c - a).z
            })
            .sum();
        assert!(area > f64::from(SIDE * SIDE) * 0.92, "surface area {area}");
    }

    #[test]
    fn dense_repeated_facets_are_welded_and_invalid_indices_are_skipped() {
        let points = [Vec3::ZERO, Vec3::X, Vec3::Y];
        let diagonal = 2.0_f64.sqrt();
        let triangles: Vec<_> = [[0, 1, 2], [2, 1, 0], [0, 2, 99]]
            .into_iter()
            .cycle()
            .take(96_001)
            .collect();
        let mesh = reduced(Facets::new(&points, &triangles), Vec3::ZERO, diagonal, 1).unwrap();
        assert_eq!(mesh.triangles.len(), 1);
        assert_eq!(mesh.positions.len(), 3);
        assert!(mesh.positions.iter().all(|p| p.is_finite()));
    }
}
