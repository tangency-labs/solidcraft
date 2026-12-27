//! Which points lie close together: groups of points at most a distance apart, directly or through
//! others, as joining the coincident corners of source facets and welding a Form's rims by distance
//! need them. The points go into cubes as wide as the distance, so each point is measured only
//! against the points in its own cube and the 26 around it, never against all the others.
use std::collections::HashMap;

/// The cube `p` lies in, for cubes `width` wide. A coordinate too far out for an `i64` cube number
/// takes the last number on its side.
#[must_use]
pub fn cell(p: [f64; 3], width: f64) -> [i64; 3] {
    p.map(|x| (x / width).floor() as i64)
}

/// The cube and the 26 cubes around it, leaving out those past the ends of `i64`.
pub fn around([x, y, z]: [i64; 3]) -> impl Iterator<Item = [i64; 3]> {
    (-1..=1).flat_map(move |dx| {
        (-1..=1).flat_map(move |dy| {
            (-1..=1).filter_map(move |dz| {
                Some([x.checked_add(dx)?, y.checked_add(dy)?, z.checked_add(dz)?])
            })
        })
    })
}

/// The squared distance of two points, summed x, y, z in that order.
fn distance_squared([px, py, pz]: [f64; 3], [qx, qy, qz]: [f64; 3]) -> f64 {
    (px - qx) * (px - qx) + (py - qy) * (py - qy) + (pz - qz) * (pz - qz)
}

/// How many pairs [`groups_within`] measures for the same points, distance and split, so that a
/// caller can turn down a distance far too large for them. Counted by cubes, without measuring.
pub fn pairs_measured(points: &[[f64; 3]], distance: f64, split: Option<usize>) -> usize {
    let mut cells = HashMap::<_, usize>::new();
    let mut pairs = 0_usize;
    for (i, &p) in points.iter().enumerate() {
        let here = cell(p, distance);
        if split.is_none_or(|n| i >= n) {
            let near = around(here).filter_map(|c| cells.get(&c)).sum();
            pairs = pairs.saturating_add(near);
        }
        if split.is_none_or(|n| i < n) {
            *cells.entry(here).or_default() += 1;
        }
    }
    pairs
}

/// For each point, the first point of its group: points at most `distance` apart join when `joins`
/// takes them (the lower index first), and so do points that chain through such pairs. These
/// representatives describe connectivity; they do not move the points. `distance` is a positive
/// finite number; a point that is not finite joins nothing. Two points whose distance comes out
/// exactly `distance` after one rounding step can lie two cubes apart and then do not join.
///
/// With `split`, only a point before that index and one from it on can join, and only such pairs
/// are measured. [`pairs_measured`] tells beforehand how many.
pub fn groups_within(
    points: &[[f64; 3]],
    distance: f64,
    split: Option<usize>,
    mut joins: impl FnMut(usize, usize) -> bool,
) -> Vec<usize> {
    fn root(parent: &mut HashMap<usize, usize>, mut at: usize) -> usize {
        while let Some(&next) = parent.get(&at) {
            let grandparent = parent.get(&next).copied().unwrap_or(next);
            parent.insert(at, grandparent);
            at = grandparent;
        }
        at
    }
    let mut cells: HashMap<_, Vec<(usize, [f64; 3])>> = HashMap::new();
    let mut parent = HashMap::new();
    for (i, p) in points.iter().copied().enumerate() {
        let here = cell(p, distance);
        for near in around(here).filter(|_| split.is_none_or(|n| i >= n)) {
            for &(j, q) in cells.get(&near).into_iter().flatten() {
                if distance_squared(p, q) <= distance * distance && joins(j, i) {
                    let a = root(&mut parent, i);
                    let b = root(&mut parent, j);
                    if a != b {
                        parent.insert(a.max(b), a.min(b));
                    }
                }
            }
        }
        if split.is_none_or(|n| i < n) {
            cells.entry(here).or_default().push((i, p));
        }
    }
    (0..points.len()).map(|i| root(&mut parent, i)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neighbouring_cells_at_integer_limits_do_not_wrap() {
        for edge in [i64::MIN, i64::MAX] {
            let cells: Vec<_> = around([edge; 3]).collect();
            assert_eq!(cells.len(), 8);
            assert!(
                cells
                    .iter()
                    .flatten()
                    .all(|&coordinate| coordinate.abs_diff(edge) <= 1)
            );
        }
        assert_eq!(around([0; 3]).count(), 27);
    }

    #[test]
    fn points_at_most_the_distance_apart_group_across_cube_borders_and_below_zero() {
        // 0 and 1 are exactly 0.5 apart, in two cubes of width 0.5 (x = 0.25 in [0, 0.5), x =
        // 0.75 in [0.5, 1)). 2 lies 0.5 below 0 on y, across the zero line. 3 is 0.55 from 1
        // (not within). 4 and 5 are 0.3 apart along the diagonal (0.1, 0.2, 0.2) far out at -100.
        let points = [
            [0.25, 0.0, 0.0],
            [0.75, 0.0, 0.0],
            [0.25, -0.5, 0.0],
            [1.3, 0.0, 0.0],
            [-100.0, -100.0, -100.0],
            [-99.9, -99.8, -99.8],
        ];
        let all = |_, _| true;
        assert_eq!(groups_within(&points, 0.5, None, all), [0, 0, 0, 3, 4, 4]);
        // Just under 0.5, the two pairs exactly 0.5 apart no longer join.
        assert_eq!(groups_within(&points, 0.499, None, all), [0, 1, 2, 3, 4, 4]);
        // 0.6 adds 1 and 3, so 3 joins 0 through 1 although they are 1.05 apart.
        assert_eq!(groups_within(&points, 0.6, None, all), [0, 0, 0, 0, 4, 4]);
    }

    #[test]
    fn only_pairs_the_filter_takes_join_and_chains_still_go_through_others() {
        // Four points 1 apart on a line, within 1.5: neighbours only.
        let points = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 0.0, 0.0],
            [3.0, 0.0, 0.0],
        ];
        let mut asked = Vec::new();
        let roots = groups_within(&points, 1.5, None, |a, b| {
            asked.push([a, b]);
            true
        });
        assert_eq!(roots, [0, 0, 0, 0]);
        // Each close pair is offered once, the lower index first.
        asked.sort_unstable();
        assert_eq!(asked, [[0, 1], [1, 2], [2, 3]]);
        // Without 1 and 2 the line falls in two; 0 and 3 reach each other only through them.
        let cut = |a, b| [a, b] != [1, 2];
        assert_eq!(groups_within(&points, 1.5, None, cut), [0, 0, 2, 2]);
        // Split before 2, only pairs across the split are offered: 1 and 2.
        let mut asked = Vec::new();
        let roots = groups_within(&points, 1.5, Some(2), |a, b| {
            asked.push([a, b]);
            true
        });
        assert_eq!((roots, asked), (vec![0, 1, 1, 3], vec![[1, 2]]));
        // The points lie in cubes 0, 0, 1 and 2 along x. Measured are the pairs in one cube or in
        // neighbouring ones: 01, 02, 12 and 23; across the split 02 and 12.
        assert_eq!(pairs_measured(&points, 1.5, None), 4);
        assert_eq!(pairs_measured(&points, 1.5, Some(2)), 2);
        // Coincident points, with the lowest index as the root, whatever the order.
        let points = [
            [5.0, 5.0, 5.0],
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [5.0, 5.0, 5.0],
        ];
        assert_eq!(
            groups_within(&points, 1e-9, None, |_, _| true),
            [0, 1, 1, 0]
        );
    }

    #[test]
    fn a_point_that_is_not_finite_joins_nothing() {
        let points = [
            [f64::NAN, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [f64::INFINITY, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ];
        assert_eq!(groups_within(&points, 1.0, None, |_, _| true), [0, 1, 2, 1]);
        assert!(groups_within(&[], 1.0, None, |_, _| true).is_empty());
    }
}
