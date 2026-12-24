//! Planar endpoint incidence through a tolerance grid.
//!
//! The grid is only a candidate index: coincidence uses the inclusive Euclidean
//! distance test, not cell identity or transitive clustering.

use crate::math::Vec2;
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
                        if crate::math::det::hypot(endpoint.x - point.x, endpoint.y - point.y)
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
