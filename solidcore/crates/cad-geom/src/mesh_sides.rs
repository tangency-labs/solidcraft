//! A triangle mesh's sides and triangles grouped by the vertices they join, to weld a mesh or to
//! tell whether it is closed. They are grouped by sorting, with no hash map: each record goes to
//! the bucket of its lowest vertex, and only the few in one bucket are compared, so a mesh of a
//! million triangles is walked almost in memory order, whatever its indices are.

use crate::hash::BitsSet;

/// A side used by one or more triangles: the triangles that run it from its lower to its higher
/// vertex, and those that run it the other way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Side {
    /// The lower of the two vertices.
    pub low: u32,
    /// The higher one.
    pub high: u32,
    /// The triangles that run it from `low` to `high`.
    pub up: Uses,
    /// The triangles that run it from `high` to `low`.
    pub down: Uses,
}

/// How many triangles run a side one way, and the corner opposite it in one of them (the only
/// one, when there is one).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    /// How many triangles.
    pub count: u32,
    /// The third corner of one of them.
    pub opposite: u32,
}

impl Side {
    /// The side as the triangles on it run it, with the corner opposite where only one does, when
    /// none runs it the other way.
    #[must_use]
    pub fn open(&self) -> Option<OpenSide> {
        let (from, to, uses) = match (self.up.count, self.down.count) {
            (_, 0) => (self.low, self.high, self.up),
            (0, _) => (self.high, self.low, self.down),
            _ => return None,
        };
        Some(OpenSide {
            from,
            to,
            opposite: (uses.count == 1).then_some(uses.opposite),
        })
    }
}

/// A side that no triangle runs back ([`Side::open`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenSide {
    /// Where the side starts, as its triangles run it.
    pub from: u32,
    /// Where it ends.
    pub to: u32,
    /// The third corner of its triangle, when it has only one.
    pub opposite: Option<u32>,
}

/// Calls `each` with every distinct side of `triangles`, ascending by its vertices. `vertices` is
/// how many the mesh has; an index beyond them is taken as it is.
pub fn for_each_side(vertices: usize, triangles: &[[u32; 3]], mut each: impl FnMut(Side)) {
    let records = || {
        triangles.iter().flat_map(|&[a, b, c]| {
            [(a, b, c), (b, c, a), (c, a, b)].map(|(from, to, opposite)| {
                // The direction in the last place, so the two ways round lie next to each other.
                (from.min(to), from.max(to), from > to, opposite)
            })
        })
    };
    for_each_bucket(
        vertices,
        records,
        |r| r.0,
        |bucket| {
            for run in bucket.chunk_by(|x, y| (x.0, x.1) == (y.0, y.1)) {
                let Some(&(low, high, ..)) = run.first() else {
                    continue;
                };
                let mut side = Side {
                    low,
                    high,
                    up: Uses::default(),
                    down: Uses::default(),
                };
                for &(_, _, down, opposite) in run {
                    let uses = if down { &mut side.down } else { &mut side.up };
                    uses.count = uses.count.saturating_add(1);
                    uses.opposite = opposite;
                }
                each(side);
            }
        },
    );
}

/// How many distinct sides `triangles` have. `closed`: the caller knows that each side has exactly
/// two triangles, so that there are three sides for every two of them.
pub fn count_sides(triangles: &[[u32; 3]], closed: bool) -> usize {
    if closed {
        return triangles.len() / 2 * 3;
    }
    let mut sides = BitsSet::<u64>::default();
    for &[a, b, c] in triangles {
        for (a, b) in [(a, b), (b, c), (c, a)] {
            sides.insert((u64::from(a.min(b)) << 32) | u64::from(a.max(b)));
        }
    }
    sides.len()
}

/// Calls `each` with the indices, ascending, of every two or more of `triangles` on the same three
/// vertices, whichever way round they run.
pub fn for_each_stack(vertices: usize, triangles: &[[u32; 3]], mut each: impl FnMut(&[usize])) {
    let records = || {
        triangles.iter().enumerate().map(|(i, t)| {
            let mut corners = *t;
            corners.sort_unstable();
            (corners, i)
        })
    };
    let mut stack = Vec::new();
    for_each_bucket(
        vertices,
        records,
        |r| r.0[0],
        |bucket| {
            for run in bucket
                .chunk_by(|x, y| x.0 == y.0)
                .filter(|run| run.len() > 1)
            {
                stack.clear();
                stack.extend(run.iter().map(|r| r.1));
                each(&stack);
            }
        },
    );
}

/// Puts the `records` in buckets by `vertex` (those beyond `vertices` in one of their own, the last)
/// and calls `each` with every bucket, sorted, by ascending vertex.
fn for_each_bucket<R, I>(
    vertices: usize,
    records: impl Fn() -> I,
    vertex: impl Fn(&R) -> u32,
    mut each: impl FnMut(&[R]),
) where
    R: Copy + Default + Ord,
    I: Iterator<Item = R>,
{
    let bucket = |r: &R| (vertex(r) as usize).min(vertices);
    // `at[b]` counts bucket `b`, then is where its next record goes, and at last where it ends.
    let mut at = vec![0usize; vertices + 1];
    let mut total = 0usize;
    for r in records() {
        if let Some(n) = at.get_mut(bucket(&r)) {
            *n += 1;
            total += 1;
        }
    }
    let mut start = 0;
    for n in &mut at {
        start += std::mem::replace(n, start);
    }
    let mut placed = vec![R::default(); total];
    for r in records() {
        if let Some(n) = at.get_mut(bucket(&r)) {
            if let Some(slot) = placed.get_mut(*n) {
                *slot = r;
            }
            *n += 1;
        }
    }
    let mut start = 0;
    for end in at {
        if let Some(records) = placed.get_mut(start..end) {
            records.sort_unstable();
            each(records);
        }
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Triangles on few vertices, so sides and whole triangles repeat, some of them degenerate and
    /// some naming a vertex the mesh does not have.
    fn meshes() -> Vec<(usize, Vec<[u32; 3]>)> {
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut below = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut out = vec![
            (0, Vec::new()),
            (4, Vec::new()),
            (0, vec![[0, 1, 2], [2, 1, 0]]),
            (3, vec![[0, 1, u32::MAX], [u32::MAX, 1, 0]]),
        ];
        for k in 0..400 {
            let vertices = 1 + below(12);
            let triangles = (0..below(40))
                .map(|_| [0; 3].map(|_: u32| below(vertices + k % 3) as u32))
                .collect();
            out.push((vertices as usize, triangles));
        }
        out
    }

    #[test]
    fn sides_are_counted_each_way_lowest_first() {
        for (vertices, triangles) in meshes() {
            let mut expected: BTreeMap<(u32, u32), [Vec<u32>; 2]> = BTreeMap::new();
            for &[a, b, c] in &triangles {
                for (from, to, opposite) in [(a, b, c), (b, c, a), (c, a, b)] {
                    expected.entry((from.min(to), from.max(to))).or_default()
                        [usize::from(from > to)]
                    .push(opposite);
                }
            }
            let mut found = Vec::new();
            for_each_side(vertices, &triangles, |side| found.push(side));
            assert_eq!(count_sides(&triangles, false), expected.len());
            assert_eq!(
                found.iter().map(|s| (s.low, s.high)).collect::<Vec<_>>(),
                expected.keys().copied().collect::<Vec<_>>()
            );
            for (side, ways) in found.iter().zip(expected.values()) {
                for (uses, opposite) in [side.up, side.down].iter().zip(ways) {
                    assert_eq!(uses.count as usize, opposite.len());
                    assert!(opposite.is_empty() || opposite.contains(&uses.opposite));
                }
                let open = match ways {
                    [up, down] if down.is_empty() => Some((side.low, side.high, up)),
                    [up, down] if up.is_empty() => Some((side.high, side.low, down)),
                    _ => None,
                };
                let open = open.map(|(from, to, on)| OpenSide {
                    from,
                    to,
                    opposite: if let [only] = on[..] {
                        Some(only)
                    } else {
                        None
                    },
                });
                assert_eq!(side.open(), open);
            }
        }
    }

    #[test]
    fn triangles_on_the_same_vertices_come_together_in_order() {
        for (vertices, triangles) in meshes() {
            let mut expected: BTreeMap<[u32; 3], Vec<usize>> = BTreeMap::new();
            for (i, t) in triangles.iter().enumerate() {
                let mut corners = *t;
                corners.sort_unstable();
                expected.entry(corners).or_default().push(i);
            }
            let mut found = Vec::new();
            for_each_stack(vertices, &triangles, |stack| found.push(stack.to_vec()));
            assert_eq!(
                found,
                expected
                    .into_values()
                    .filter(|stack| stack.len() > 1)
                    .collect::<Vec<_>>()
            );
        }
    }
}
