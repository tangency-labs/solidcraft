//! Structural shell classification for indexed source facets. Vertex IDs are opaque:
//! distinct vertices are not joined just because their positions coincide.

use std::collections::{BTreeMap, HashMap};

/// Classification by the uses and orientations of the component's edges.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Closure {
    /// Two opposite uses of every edge.
    Closed,
    /// Consistently oriented, with one or more boundary edges.
    Open,
    /// A collapsed edge, more than two uses, or two uses in the same direction.
    NonManifold,
}

/// One edge-connected component, retaining the source facet order.
pub struct Component {
    /// Facets, using the original vertex IDs.
    pub triangles: Vec<[u32; 3]>,
    /// Whether this is a closed shell, an open shell, or neither.
    pub closure: Closure,
}

fn edges([a, b, c]: [u32; 3]) -> [(u32, u32); 3] {
    [(a, b), (b, c), (c, a)]
}

/// Partition by common edges (not common vertices), in order of first source facet.
/// Only connectivity is inspected; no geometric validity or lack of self-intersection is implied.
pub fn components(triangles: &[[u32; 3]]) -> Vec<Component> {
    let mut uses: HashMap<_, Vec<_>> = HashMap::new();
    let mut unseen = BTreeMap::new();
    for (i, &triangle) in triangles.iter().enumerate() {
        unseen.insert(i, triangle);
        for (a, b) in edges(triangle) {
            uses.entry((a.min(b), a.max(b)))
                .or_default()
                .push((i, a < b));
        }
    }

    let mut result = Vec::new();
    while let Some(seed) = unseen.pop_first() {
        let mut pending = vec![seed];
        let mut group = Vec::new();
        let mut closure = Closure::Closed;
        while let Some((i, face)) = pending.pop() {
            group.push((i, face));
            for (a, b) in edges(face) {
                let Some(neighbors) = uses.remove(&(a.min(b), a.max(b))) else {
                    continue;
                };
                closure = closure.max(match neighbors.as_slice() {
                    [(_, ab), (_, ba)] if a != b && ab != ba => Closure::Closed,
                    [_] if a != b => Closure::Open,
                    _ => Closure::NonManifold,
                });
                for (other, _) in neighbors {
                    if let Some(triangle) = unseen.remove(&other) {
                        pending.push((other, triangle));
                    }
                }
            }
        }
        group.sort_unstable_by_key(|(i, _)| *i);
        result.push(Component {
            triangles: group.into_iter().map(|(_, t)| t).collect(),
            closure,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_interleaved_shells_and_keeps_vertex_only_contact_separate() {
        let tetra = [[0, 2, 1], [1, 2, 3], [0, 3, 2], [0, 1, 3]];
        let sheet = [0, 5, 6];
        let groups = components(&[tetra[0], sheet, tetra[1], tetra[2], tetra[3]]);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].triangles, tetra);
        assert_eq!(groups[0].closure, Closure::Closed);
        assert_eq!(groups[1].triangles, [sheet]);
        assert_eq!(groups[1].closure, Closure::Open);
    }

    #[test]
    fn same_way_and_collapsed_edges_are_not_shells() {
        for triangles in [&[[2, 4, 7], [2, 4, 9]][..], &[[1, 1, 2]]] {
            assert_eq!(components(triangles)[0].closure, Closure::NonManifold);
        }
    }
}
