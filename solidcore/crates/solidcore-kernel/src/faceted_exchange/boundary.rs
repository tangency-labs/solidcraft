//! Precision-aware connectivity and boundary checks for source facets.

use crate::geom::geom_utility::p1::segment_point_distance;
use crate::Vec3;
use std::collections::HashMap;

fn cell(p: Vec3, width: f64) -> [i64; 3] {
    p.to_array().map(|x| (x / width).floor() as i64)
}

fn around([x, y, z]: [i64; 3]) -> impl Iterator<Item = [i64; 3]> {
    (-1..=1).flat_map(move |dx| {
        (-1..=1).flat_map(move |dy| {
            (-1..=1).filter_map(move |dz| {
                Some([x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?])
            })
        })
    })
}

/// The first corner in each transitive group of points at most `tolerance` apart.
/// These representatives describe connectivity; they do not move the source vertices.
pub fn coincident_vertices(points: &[[f64; 3]], tolerance: f64) -> Vec<usize> {
    fn root(parent: &mut HashMap<usize, usize>, mut at: usize) -> usize {
        while let Some(&next) = parent.get(&at) {
            let grandparent = parent.get(&next).copied().unwrap_or(next);
            parent.insert(at, grandparent);
            at = grandparent;
        }
        at
    }
    let mut cells: HashMap<_, Vec<(usize, Vec3)>> = HashMap::new();
    let mut parent = HashMap::new();
    for (i, p) in points.iter().copied().map(Vec3::from).enumerate() {
        let here = cell(p, tolerance);
        for near in around(here) {
            for &(j, q) in cells.get(&near).into_iter().flatten() {
                if p.distance_squared(q) <= tolerance * tolerance {
                    let a = root(&mut parent, i);
                    let b = root(&mut parent, j);
                    if a != b {
                        parent.insert(a.max(b), a.min(b));
                    }
                }
            }
        }
        cells.entry(here).or_default().push((i, p));
    }
    (0..points.len()).map(|i| root(&mut parent, i)).collect()
}

#[derive(Clone, Copy)]
struct Edge {
    ring: usize,
    start: usize,
    end: usize,
    a: Vec3,
    b: Vec3,
}

/// Can each boundary corner be distinguished from every edge not incident on it, at
/// `precision`? A collapsed or invalid boundary is not resolvable. A caller can retain
/// the source facets rather than exporting a polygon whose rings would appear to touch.
pub fn resolvable_rings<'a>(
    points: &[[f64; 3]],
    rings: impl IntoIterator<Item = &'a [u32]>,
    precision: f64,
) -> bool {
    if !precision.is_finite() || precision <= 0. {
        return false;
    }
    let mut edges = Vec::new();
    for (ring, ids) in rings.into_iter().enumerate() {
        let mut distinct: Vec<Vec3> = Vec::new();
        for &id in ids {
            let Some(&coords) = points.get(id as usize) else {
                return false;
            };
            if !coords.iter().all(|c| c.is_finite()) {
                return false;
            }
            distinct.push(Vec3::from(coords));
        }
        if distinct.len() < 3 {
            return false;
        }
        let corners = distinct.iter().copied().enumerate();
        edges.extend(
            corners
                .clone()
                .zip(corners.cycle().skip(1))
                .map(|((start, a), (end, b))| Edge {
                    ring,
                    start,
                    end,
                    a,
                    b,
                }),
        );
    }
    if edges.is_empty() {
        return false;
    }
    let length: f64 = edges.iter().map(|e| e.a.distance(e.b)).sum();
    let width = (2. * length / edges.len() as f64).max(2. * precision);
    if !width.is_finite() {
        return false;
    }
    let mut cells: HashMap<_, Vec<Edge>> = HashMap::new();
    for &edge in &edges {
        // The longest edge is at most the sum, so at most the number of edges in steps.
        let steps = ((2. * edge.a.distance(edge.b) / width).ceil() as usize)
            .max(1)
            .min(edges.len());
        let mut previous = None;
        for i in 0..=steps {
            let p = edge.a + (edge.b - edge.a) * (i as f64 / steps as f64);
            let here = cell(p, width);
            if previous.replace(here) != Some(here) {
                cells.entry(here).or_default().push(edge);
            }
        }
    }
    edges.iter().all(|edge| {
        around(cell(edge.a, width)).all(|near| {
            cells.get(&near).into_iter().flatten().all(|other| {
                (other.ring == edge.ring && (other.start == edge.start || other.end == edge.start))
                    || segment_point_distance(other.a, other.b, edge.a).0 >= precision
            })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_exported_corner_must_be_resolvable() {
        let points = [
            [0., 0., 0.],
            [0.05, 0., 0.],
            [10., 0., 0.],
            [10., 10., 0.],
            [0., 10., 0.],
        ];
        let ring = [0, 1, 2, 3, 4];
        assert!(!resolvable_rings(&points, [ring.as_slice()], 0.1));
        assert!(resolvable_rings(&points, [ring.as_slice()], 0.01));
    }

    #[test]
    fn neighbouring_cells_at_integer_limits_do_not_wrap() {
        for edge in [i64::MIN, i64::MAX] {
            let cells: Vec<_> = around([edge; 3]).collect();
            assert_eq!(cells.len(), 8);
            assert!(cells
                .iter()
                .flatten()
                .all(|&coordinate| coordinate.abs_diff(edge) <= 1));
        }
    }

    #[test]
    fn touching_edges_and_transitive_corners_are_not_independent() {
        let points = [
            [0., 0., 0.],
            [4., 0., 0.],
            [0., 4., 0.],
            [0.5, 0.0005, 0.],
            [1., 0.5, 0.],
            [0.5, 1., 0.],
        ];
        let rings = [[0, 1, 2], [3, 4, 5]];
        assert!(!resolvable_rings(
            &points,
            rings.iter().map(<[_; 3]>::as_slice),
            0.001
        ));
        assert!(resolvable_rings(
            &points,
            rings.iter().map(<[_; 3]>::as_slice),
            0.0001
        ));
        assert!(!resolvable_rings(&points, [&[0, 4, 7][..]], 0.001));
        assert_eq!(
            coincident_vertices(
                &[[0., 0., 0.], [1.5, 0., 0.], [0.8, 0., 0.], [3., 0., 0.]],
                1.
            ),
            [0, 0, 0, 3]
        );
    }
}
