//! Planar endpoint incidence through a tolerance grid.
//!
//! The grid is only a candidate index: coincidence uses the inclusive Euclidean
//! distance test, not cell identity or transitive clustering.
//!
//! solidcore's (`solidcore::geom::endpoint_incidence`, which re-exports this one), moved here
//! unchanged so an application walks a boundary with the same index and no kernel.

use cad_values::Vec2;
use std::collections::HashMap;

/// An index of labelled edge endpoints for degree-two boundary walks.
///
/// Labels identify edges, so both ends of a closed or very short edge count once.
/// Queries visit cells in coordinate order and endpoints in insertion order;
/// results never depend on hash-table iteration order.
pub struct EndpointIncidence2 {
    tolerance: f64,
    stations: HashMap<(i64, i64), Vec<(usize, Vec2)>>,
}

impl EndpointIncidence2 {
    /// Index the two endpoints of each labelled edge, using `tolerance` as cell
    /// width. Callers supply a positive finite tolerance and finite points.
    /// No endpoint coordinates are rounded for the final distance test.
    pub fn new(edges: impl IntoIterator<Item = (usize, [Vec2; 2])>, tolerance: f64) -> Self {
        let mut index = Self {
            tolerance,
            stations: HashMap::new(),
        };
        for (edge, endpoints) in edges {
            for point in endpoints {
                let cell = index.cell(point);
                index.stations.entry(cell).or_default().push((edge, point));
            }
        }
        index
    }

    fn cell(&self, point: Vec2) -> (i64, i64) {
        (
            (point.x / self.tolerance).floor() as i64,
            (point.y / self.tolerance).floor() as i64,
        )
    }

    /// Return the two distinct incident edge labels, or `None` for any other
    /// degree. A third match stops the query, so a branch is never merged through.
    ///
    /// Coincidence means `hypot(dx, dy) <= tolerance`, preserving its boundary
    /// rounding and behaviour for very small distances. It is not transitive.
    pub fn degree_two(&self, point: Vec2) -> Option<[usize; 2]> {
        let (x, y) = self.cell(point);
        let mut incidence = Vec::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                let key = (x.saturating_add(dx), y.saturating_add(dy));
                if let Some(candidates) = self.stations.get(&key) {
                    for &(edge, endpoint) in candidates {
                        if crate::det::hypot(endpoint.x - point.x, endpoint.y - point.y)
                            <= self.tolerance
                            && !incidence.contains(&edge)
                        {
                            incidence.push(edge);
                            if incidence.len() == 3 {
                                return None;
                            }
                        }
                    }
                }
            }
        }
        match incidence.as_slice() {
            &[one, two] => Some([one, two]),
            _ => None,
        }
    }
}

/// The two of `points` nearest each other, at most `within` apart: their distance and the one
/// first along x.
pub fn nearest_pair_within(points: &[Vec2], within: f64) -> Option<(f64, Vec2)> {
    // Sorted along x, so only points within reach of each other are compared.
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    sorted
        .iter()
        .enumerate()
        .flat_map(|(i, &a)| {
            sorted
                .iter()
                .skip(i + 1)
                .take_while(move |b| b.x - a.x <= within)
                .map(move |&b| (crate::det::hypot(a.x - b.x, a.y - b.y), a))
        })
        .filter(|(d, _)| *d <= within)
        .min_by(|a, b| a.0.total_cmp(&b.0))
}

#[cfg(test)]
mod tests {
    use super::EndpointIncidence2;

    #[test]
    fn endpoint_incidence_preserves_tolerance_and_distinct_edge_degree() {
        use cad_values::Vec2;
        let p = |x, y| Vec2::new(x, y);
        let edge = |id, point| (id, [point, point]);
        // Negative and positive cells meet across zero. Coincidence is inclusive,
        // but not transitive: the third edge is near the second, not the query.
        let index = EndpointIncidence2::new(
            [
                edge(7, p(-0.5, 0.)),
                edge(8, p(0.5, 0.)),
                edge(9, p(1.5, 0.)),
            ],
            1.,
        );
        assert_eq!(index.degree_two(p(-0.5, 0.)), Some([7, 8]));
        assert_eq!(index.degree_two(p(0.5, 0.)), None); // Three distinct edges.
        assert_eq!(index.degree_two(p(10., 0.)), None); // No edges.
        assert_eq!(index.degree_two(p(-1.5, 0.)), None); // One edge, two ends.

        // Sharing a cell does not imply coincidence: its diagonal is longer than
        // the tolerance. Closed edges still count once at the query.
        let index = EndpointIncidence2::new(
            [
                edge(1, p(0., 0.)),
                edge(2, p(0.5, 0.)),
                edge(3, p(0.9, 0.9)),
            ],
            1.,
        );
        assert_eq!(index.degree_two(p(0., 0.)), Some([1, 2]));

        // Keep hypot semantics: squared distance would underflow to zero here.
        let index =
            EndpointIncidence2::new([edge(1, p(0., 0.)), edge(2, p(0.8e-200, 0.8e-200))], 1e-200);
        assert_eq!(index.degree_two(p(0., 0.)), None);
    }

    #[test]
    fn endpoint_incidence_matches_pairwise_distance_queries() {
        use cad_values::Vec2;
        // Distinct labelled edges with nearby endpoints.
        // Check the index against the original scan, including grid boundaries.
        let edges: Vec<_> = (0..1200)
            .map(|i| {
                let a = Vec2::new((i % 40) as f64 * 2. - 40., (i / 40) as f64 * 4. - 60.);
                (i, [a, Vec2::new(a.x + 0.75, a.y + 0.25)])
            })
            .collect();
        let index = EndpointIncidence2::new(edges.iter().copied(), 1.);
        for (_, endpoints) in &edges {
            for point in endpoints {
                for offset in [-1., -0.25, 0., 0.25, 1.] {
                    let point = Vec2::new(point.x + offset, point.y);
                    let expected: Vec<_> = edges
                        .iter()
                        .filter(|(_, ends)| {
                            ends.iter()
                                .any(|p| crate::det::hypot(p.x - point.x, p.y - point.y) <= 1.)
                        })
                        .map(|(id, _)| *id)
                        .collect();
                    let actual = index.degree_two(point).map(|mut ids| {
                        ids.sort_unstable();
                        ids
                    });
                    let expected = match expected.as_slice() {
                        &[a, b] => Some([a, b]),
                        _ => None,
                    };
                    assert_eq!(actual, expected);
                }
            }
        }
    }
}
