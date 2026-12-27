//! The edges of a mesh that keep Reduce Mesh from working on it, for its refusal.

use solidcraft_kernel::failure::location::{self, Placed, Site};
use solidcraft_values::Vec3;

/// The edges of a mesh that don't join two triangles facing the same way. An open edge, on the rim
/// of a hole, is none of them: Reduce Mesh keeps it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BadEdges {
    /// Edges of more than two triangles.
    pub crowded: usize,
    /// Edges of two triangles that face opposite ways.
    pub flipped: usize,
    /// The ends of the first one, in the mesh's own coordinates.
    pub first: [Vec3; 2],
}

/// The bad edges of a mesh whose triangles share their corners' indices; `None` when it has none.
/// A triangle that names a corner twice, or that repeats another one, doesn't count, as Reduce Mesh
/// leaves both out.
pub fn bad_edges(positions: &[Vec3], triangles: &[[u32; 3]]) -> Option<BadEdges> {
    // Each triangle from its lowest corner, so that a repeated one is equal to the first.
    let mut unique: Vec<[u32; 3]> = triangles
        .iter()
        .filter(|[a, b, c]| a != b && b != c && c != a)
        .map(|&[a, b, c]| {
            if a < b && a < c {
                [a, b, c]
            } else if b < c {
                [b, c, a]
            } else {
                [c, a, b]
            }
        })
        .collect();
    unique.sort_unstable();
    unique.dedup();
    // (lower corner, higher corner, runs from the lower one)
    let mut sides: Vec<(u32, u32, bool)> =
        unique.iter().flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)]).map(|(from, to)| (from.min(to), from.max(to), from < to)).collect();
    sides.sort_unstable();
    let (mut crowded, mut flipped, mut first) = (0usize, 0usize, None);
    for edge in sides.chunk_by(|a, b| (a.0, a.1) == (b.0, b.1)) {
        match edge {
            [_] => continue,
            [a, b] if a.2 != b.2 => continue,
            [_, _] => flipped += 1,
            _ => crowded += 1,
        }
        if let (None, Some((low, high, _))) = (first, edge.first()) {
            first = positions.get(*low as usize).zip(positions.get(*high as usize)).map(|(a, b)| [*a, *b]);
        }
    }
    first.map(|first| BadEdges { crowded, flipped, first })
}

impl BadEdges {
    /// How many there are of each kind and where the first one runs, in words, with its place.
    #[must_use]
    pub fn said(&self) -> (String, Placed) {
        let mut parts = Vec::new();
        match self.crowded {
            0 => {}
            1 => parts.push("1 edge belongs to more than two triangles".to_string()),
            n => parts.push(format!("{n} edges belong to more than two triangles")),
        }
        match self.flipped {
            0 => {}
            1 => parts.push("1 edge joins two triangles that face opposite ways".to_string()),
            n => parts.push(format!("{n} edges join two triangles that face opposite ways")),
        }
        let [a, b] = self.first;
        let place = if self.crowded + self.flipped == 1 { "it runs" } else { "the first runs" };
        location::place(
            format!("{}; {place} from ({}, {}, {}) to ({}, {}, {}) mm", parts.join(" and "), a.x, a.y, a.z, b.x, b.y, b.z),
            Site::point(a),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(n: usize) -> Vec<Vec3> {
        (0..n).map(|i| Vec3::new(i as f64, 0.0, 0.0)).collect()
    }

    #[test]
    fn open_rims_repeated_and_collapsed_triangles_are_no_bad_edges() {
        let sheet = [[0, 1, 2], [2, 1, 3], [1, 2, 0], [3, 3, 1]];
        assert_eq!(bad_edges(&points(4), &sheet), None);
        assert_eq!(bad_edges(&[], &[]), None);
        assert_eq!(bad_edges(&points(1), &[[7, 8, 9], [7, 8, 10]]), None, "corners that aren't there");
    }

    #[test]
    fn both_kinds_are_counted_with_the_first_place() {
        // Three triangles on edge 0-1, and two on edge 5-6 that run along it the same way.
        let bad = bad_edges(&points(9), &[[5, 6, 7], [5, 6, 8], [0, 1, 2], [1, 0, 3], [0, 1, 4]]).expect("bad edges");
        assert_eq!((bad.crowded, bad.flipped), (1, 1));
        let (said, place) = bad.said();
        assert_eq!(place.at.point, Some([0.0, 0.0, 0.0]));
        assert_eq!(
            said,
            "1 edge belongs to more than two triangles and 1 edge joins two triangles that face opposite ways; the first runs from (0, 0, 0) to (1, 0, 0) mm"
        );
    }
}
