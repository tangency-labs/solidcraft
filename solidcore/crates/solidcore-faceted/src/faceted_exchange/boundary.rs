//! Precision-aware connectivity and boundary checks for source facets.

use crate::geom::geom_utility::p1::segment_point_distance;
use crate::Vec3;
use cad_geom::close_points::{around, cell, groups_within};
use std::collections::HashMap;

/// The first corner in each transitive group of points at most `tolerance` apart.
/// These representatives describe connectivity; they do not move the source vertices.
pub fn coincident_vertices(points: &[[f64; 3]], tolerance: f64) -> Vec<usize> {
    groups_within(points, tolerance, None, |_, _| true)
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
            let point = Vec3::from(coords);
            if distinct
                .last()
                .is_none_or(|&q| point.distance(q) >= precision)
            {
                distinct.push(point);
            }
        }
        while distinct.len() > 1
            && distinct
                .first()
                .zip(distinct.last())
                .is_some_and(|(&p, &q)| p.distance(q) < precision)
        {
            distinct.pop();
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
            let here = cell(p.to_array(), width);
            if previous.replace(here) != Some(here) {
                cells.entry(here).or_default().push(edge);
            }
        }
    }
    edges.iter().all(|edge| {
        around(cell(edge.a.to_array(), width)).all(|near| {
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
