//! Which points lie close together: groups of points at most a distance apart, directly or through
//! others, as joining the coincident corners of source facets and welding a Form's rims by distance
//! need them. The points go into cubes as wide as the distance, so each point is measured only
//! against the points in its own cube and the 26 around it, never against all the others.
//!
//! [`joined_within`] does it for points that each have a tolerance of their own, as a body's
//! vertices have, among the points the caller says may be one.
use std::collections::HashMap;

use crate::interval::{Ivl, norm3_upper};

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

/// For each point, the first point of its group: points at most `distance` apart join when `joins`
/// takes them (the lower index first), and so do points that chain through such pairs. These
/// representatives describe connectivity; they do not move the points. `distance` is a positive
/// finite number; a point that is not finite joins nothing. Two points whose distance comes out
/// exactly `distance` after one rounding step can lie two cubes apart and then do not join.
pub fn groups_within(
    points: &[[f64; 3]],
    distance: f64,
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
        for near in around(here) {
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
        cells.entry(here).or_default().push((i, p));
    }
    (0..points.len()).map(|i| root(&mut parent, i)).collect()
}

/// A point known to within a distance, such as a vertex and its tolerance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Within {
    /// Where the point is.
    pub at: [f64; 3],
    /// How far from there it may be.
    pub tolerance: f64,
}

/// The root of `at` in `up`, where each entry is its parent and a root its own. Every other entry
/// on the way is moved up to its parent's parent, so each look-up halves the way for the next. An
/// entry's root stays the one it was.
fn root(up: &mut [usize], mut at: usize) -> usize {
    while let Some(&next) = up.get(at).filter(|&&next| next != at) {
        let above = up.get(next).copied().unwrap_or(next);
        if let Some(slot) = up.get_mut(at) {
            *slot = above;
        }
        at = above;
    }
    at
}

/// How far from `from` the point `to` may be, its tolerance included: an upper bound, every
/// step rounded up, and exact for a point at `from`.
fn reach(from: [f64; 3], to: &Within) -> f64 {
    let [x, y, z] = to.at;
    let along = |a: f64, b: f64| Ivl::from(a).sub_ulp(Ivl::from(b)).mag();
    let apart = norm3_upper([along(x, from[0]), along(y, from[1]), along(z, from[2])]);
    Ivl::from(apart).add_ulp(Ivl::from(to.tolerance)).hi
}

/// For each point, the first point of its group and the tolerance that covers the group from
/// there: at least the first point's own, and every member's distance from it plus the member's,
/// rounded up, so that no member reaches past it.
///
/// Each of `sets` lists points (by index) with the side each is of, a point at most once a side.
/// Two points of one set and of different sides are one where their distance is at most their two
/// tolerances together, and so are points that chain through such pairs, over all the sets.
/// `ends` lists pairs that stay two points, such as an edge's vertices: a group that would hold
/// both of a pair is not joined at all. A pair of one point with itself says nothing. An index past
/// the points, and a point that is not finite, joins nothing.
#[must_use]
pub fn joined_within(
    points: &[Within],
    sets: &[Vec<(usize, usize)>],
    ends: &[[usize; 2]],
) -> Vec<(usize, f64)> {
    let mut up: Vec<usize> = (0..points.len()).collect();
    for set in sets {
        let mut listed: Vec<(Within, usize, usize)> = set
            .iter()
            .filter_map(|&(i, side)| Some((*points.get(i)?, i, side)))
            .filter(|(p, ..)| p.at.iter().all(|x| x.is_finite()))
            .collect();
        // In order along x, each point with the ones after it that its reach can hold.
        listed.sort_by(|(p, i, _), (q, j, _)| p.at[0].total_cmp(&q.at[0]).then(i.cmp(j)));
        let widest = listed.iter().map(|(p, ..)| p.tolerance).fold(0.0, f64::max);
        for (k, (p, i, side)) in listed.iter().enumerate() {
            let near = |q: &Within| q.at[0] - p.at[0] <= p.tolerance + widest;
            for (q, j, other) in listed.iter().skip(k + 1).take_while(|(q, ..)| near(q)) {
                let apart = distance_squared(p.at, q.at).sqrt();
                if side != other && i != j && apart <= p.tolerance + q.tolerance {
                    let (a, b) = (root(&mut up, *i), root(&mut up, *j));
                    if let Some(slot) = up.get_mut(a.max(b)) {
                        *slot = a.min(b);
                    }
                }
            }
        }
    }
    let first: Vec<usize> = (0..up.len()).map(|i| root(&mut up, i)).collect();
    let mut whole = vec![true; first.len()];
    for [a, b] in ends {
        if let (Some(one), Some(two)) = (first.get(*a), first.get(*b))
            && a != b
            && one == two
            && let Some(slot) = whole.get_mut(*one)
        {
            *slot = false;
        }
    }
    let mut made: Vec<(usize, f64)> = points.iter().map(|p| p.tolerance).enumerate().collect();
    for (i, (p, first)) in points.iter().zip(&first).enumerate() {
        if i == *first || whole.get(*first) != Some(&true) {
            continue;
        }
        if let (Some(kept), Some((_, covers))) = (points.get(*first), made.get_mut(*first)) {
            *covers = covers.max(reach(kept.at, p));
        }
        if let Some((to, _)) = made.get_mut(i) {
            *to = *first;
        }
    }
    made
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
        assert_eq!(groups_within(&points, 0.5, all), [0, 0, 0, 3, 4, 4]);
        // Just under 0.5, the two pairs exactly 0.5 apart no longer join.
        assert_eq!(groups_within(&points, 0.499, all), [0, 1, 2, 3, 4, 4]);
        // 0.6 adds 1 and 3, so 3 joins 0 through 1 although they are 1.05 apart.
        assert_eq!(groups_within(&points, 0.6, all), [0, 0, 0, 0, 4, 4]);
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
        let roots = groups_within(&points, 1.5, |a, b| {
            asked.push([a, b]);
            true
        });
        assert_eq!(roots, [0, 0, 0, 0]);
        // Each close pair is offered once, the lower index first.
        asked.sort_unstable();
        assert_eq!(asked, [[0, 1], [1, 2], [2, 3]]);
        // Without 1 and 2 the line falls in two; 0 and 3 reach each other only through them.
        let cut = |a, b| [a, b] != [1, 2];
        assert_eq!(groups_within(&points, 1.5, cut), [0, 0, 2, 2]);
        // Coincident points, with the lowest index as the root, whatever the order.
        let points = [
            [5.0, 5.0, 5.0],
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [5.0, 5.0, 5.0],
        ];
        assert_eq!(groups_within(&points, 1e-9, |_, _| true), [0, 1, 1, 0]);
    }

    #[test]
    fn a_point_that_is_not_finite_joins_nothing() {
        let points = [
            [f64::NAN, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [f64::INFINITY, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ];
        assert_eq!(groups_within(&points, 1.0, |_, _| true), [0, 1, 2, 1]);
        assert!(groups_within(&[], 1.0, |_, _| true).is_empty());
    }

    /// The points on the x axis at `x` with the tolerances beside them.
    fn on_x(points: &[(f64, f64)]) -> Vec<Within> {
        let within = |&(x, tolerance): &(f64, f64)| Within {
            at: [x, 0.0, 0.0],
            tolerance,
        };
        points.iter().map(within).collect()
    }

    /// The first point of a group reaches `want`, and past it only by the rounding.
    fn covered((to, tolerance): (usize, f64), want: f64) {
        assert_eq!(to, 0);
        assert!(
            tolerance >= want && tolerance <= want * (1.0 + 1e-14),
            "{tolerance} for {want}"
        );
    }

    #[test]
    fn points_join_within_their_two_tolerances_and_the_first_covers_the_others() {
        // 1 lies 0.5 from 0, whose tolerance and its own make exactly 0.5: one point, and 0 must
        // reach 0.5 + 0.125. 2 lies 0.75 from 1, which with 0.125 and 0.5 is too far.
        let points = on_x(&[(0.0, 0.375), (0.5, 0.125), (1.25, 0.5)]);
        let all = vec![(0, 0), (1, 1), (2, 2)];
        let made = joined_within(&points, std::slice::from_ref(&all), &[]);
        assert_eq!((made[1], made[2]), ((0, 0.125), (2, 0.5)));
        covered(made[0], 0.625);
        // With 0.625 it reaches 1, and 0 through it: 1.25 + 0.625 from 0.
        let points = on_x(&[(0.0, 0.375), (0.5, 0.125), (1.25, 0.625)]);
        let made = joined_within(&points, std::slice::from_ref(&all), &[]);
        assert_eq!((made[1], made[2]), ((0, 0.125), (0, 0.625)));
        covered(made[0], 1.875);
        // The first keeps a tolerance that covers the others already.
        let points = on_x(&[(0.0, 2.0), (0.5, 0.125)]);
        let made = joined_within(&points, &[vec![(0, 0), (1, 1)]], &[]);
        assert_eq!(made, [(0, 2.0), (0, 0.125)]);
        // Off the axis: 3, 4 and 12 make 13, which 6 and 7 reach and 6 and 6.5 do not.
        let far = |tolerance| Within {
            at: [3.0, 4.0, 12.0],
            tolerance,
        };
        for (tolerance, to) in [(7.0, 0), (6.5, 1)] {
            let points = [on_x(&[(0.0, 6.0)])[0], far(tolerance)];
            assert_eq!(
                joined_within(&points, &[vec![(0, 0), (1, 1)]], &[])[1].0,
                to
            );
        }
    }

    #[test]
    fn only_points_of_one_set_and_different_sides_join() {
        let points = on_x(&[(0.0, 0.1), (0.0, 0.1), (0.0, 0.1), (0.0, 0.1)]);
        let to = |sets: &[Vec<(usize, usize)>]| -> Vec<usize> {
            let made = joined_within(&points, sets, &[]);
            made.into_iter().map(|(to, _)| to).collect()
        };
        assert_eq!(to(&[]), [0, 1, 2, 3]);
        // 0 and 1 are of one side: they join only through 2, of the other.
        assert_eq!(to(&[vec![(0, 0), (1, 0)]]), [0, 1, 2, 3]);
        assert_eq!(to(&[vec![(0, 0), (1, 0), (2, 1)]]), [0, 0, 0, 3]);
        // Two sets with no point in common stay two groups, and with one in common are one.
        assert_eq!(
            to(&[vec![(0, 0), (1, 1)], vec![(2, 0), (3, 1)]]),
            [0, 0, 2, 2]
        );
        assert_eq!(
            to(&[vec![(3, 0), (1, 1)], vec![(1, 0), (0, 1)]]),
            [0, 0, 2, 0]
        );
        // A point of both sides is one already, and an index past the points says nothing.
        assert_eq!(to(&[vec![(1, 0), (1, 1), (9, 2)]]), [0, 1, 2, 3]);
    }

    #[test]
    fn the_two_ends_of_an_edge_stay_two_points() {
        // An edge from 0 to 1, shorter than their tolerances, and 2 and 3 on another side: all
        // four would be one, so none joins. 4 and 5 lie elsewhere and still do.
        let points = on_x(&[
            (0.0, 0.1),
            (0.1, 0.1),
            (0.0, 0.1),
            (0.1, 0.1),
            (5.0, 0.1),
            (5.0, 0.1),
        ]);
        let set = vec![(0, 0), (1, 0), (2, 1), (3, 1), (4, 0), (5, 1)];
        let to = |ends: &[[usize; 2]]| -> Vec<(usize, f64)> {
            joined_within(&points, std::slice::from_ref(&set), ends)
        };
        assert_eq!(
            to(&[[0, 1], [4, 4], [0, 9]])
                .iter()
                .map(|(to, _)| *to)
                .collect::<Vec<_>>(),
            [0, 1, 2, 3, 4, 4]
        );
        assert!(to(&[[0, 1]]).iter().all(|(_, tolerance)| *tolerance == 0.1));
        // Without the edge they are one point.
        assert_eq!(
            to(&[]).iter().map(|(to, _)| *to).collect::<Vec<_>>(),
            [0, 0, 0, 0, 4, 4]
        );
    }

    #[test]
    fn a_point_that_is_not_finite_is_no_other_point() {
        let points = on_x(&[
            (0.0, 0.1),
            (f64::NAN, 0.1),
            (f64::INFINITY, 0.1),
            (0.0, 0.1),
        ]);
        let made = joined_within(&points, &[vec![(0, 0), (1, 1), (2, 2), (3, 3)]], &[]);
        let to: Vec<usize> = made.into_iter().map(|(to, _)| to).collect();
        assert_eq!(to, [0, 1, 2, 0]);
        assert!(joined_within(&[], &[vec![(0, 0)]], &[[0, 1]]).is_empty());
    }

    #[test]
    fn the_tolerance_that_covers_a_group_is_rounded_up() {
        // sqrt(3) + 1 = 2.732050807568877293..., and the nearest double is 1.0e-16 below it: a
        // point as far away as its tolerance allows would lie outside the first point's.
        let corner = |x: f64| Within {
            at: [x; 3],
            tolerance: 1.0,
        };
        let sets = [vec![(0, 0), (1, 1)]];
        let made = joined_within(&[corner(0.0), corner(1.0)], &sets, &[]);
        let nearest = 3.0_f64.sqrt() + 1.0;
        assert!(made[0].1 > nearest, "{:?}", made[0]);
        covered(made[0], nearest);
        // Points at one place add nothing to round: the larger tolerance as it is.
        let made = joined_within(&on_x(&[(0.3, 0.1), (0.3, 0.7)]), &sets, &[]);
        assert_eq!(made, [(0, 0.7), (0, 0.7)]);
    }

    #[test]
    fn looking_up_a_root_shortens_the_way_to_it() {
        // Each entry on the one before: 8 steps from the last to 0. Every other entry on the way
        // is moved to its parent's parent, which halves the steps each time.
        let mut up: Vec<usize> = (0..9_usize).map(|i| i.saturating_sub(1)).collect();
        assert_eq!(root(&mut up, 8), 0);
        assert_eq!(up, [0, 0, 0, 2, 2, 4, 4, 6, 6]);
        assert_eq!(root(&mut up, 8), 0);
        assert_eq!(up, [0, 0, 0, 2, 0, 4, 4, 6, 4]);
        // The first of the points is still the one a chain of them goes by, listed from its end.
        let chain: Vec<(f64, f64)> = (0..100_u32).rev().map(|x| (f64::from(x), 0.5)).collect();
        let sides = (0..100).map(|i| (i, i % 2)).collect();
        let made = joined_within(&on_x(&chain), &[sides], &[]);
        assert!(made.iter().all(|(to, _)| *to == 0));
        covered(made[0], 99.5);
    }
}
