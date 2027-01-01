//! Which points lie close together: groups of points at most a distance apart, directly or through
//! others, as joining the coincident corners of source facets and welding a Form's rims by distance
//! need them. The points go into cubes as wide as the distance, so each point is measured only
//! against the points in its own cube and the 26 around it, never against all the others.
use std::collections::HashMap;

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// Whether two points of one of `pairs` lie apart by more than `over` and by no more than `within`:
/// points that are two, and that joining at the distance `within` would make one. Of a surface's
/// edges, given by their ends, such a pair is an edge that sewing at `within` would lose.
#[must_use]
pub fn joined_within(pairs: impl IntoIterator<Item = [Vec3; 2]>, over: f64, within: f64) -> bool {
    pairs.into_iter().any(|[a, b]| {
        let apart = a.dist(b);
        apart > over && apart <= within
    })
}

/// Whether `a` and `b` are as many points, each point of `a` lies no further than `tol` from some
/// point of `b`, and each point of `b` from some point of `a`: the same corners as two builds
/// place them, in any order. Asked one way only, two points of `a` closer together than `tol`
/// could both take one point of `b` and leave another of `b` without any. Two sets of no points
/// are the same. A point that is not finite lies near nothing.
#[must_use]
pub fn each_within(a: &[Vec3], b: &[Vec3], tol: f64) -> bool {
    let near =
        |from: &[Vec3], to: &[Vec3]| from.iter().all(|p| to.iter().any(|q| p.dist(*q) <= tol));
    a.len() == b.len() && near(a, b) && near(b, a)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    /// The side of a cone of half angle 89°, its edges 2 long, turned by 50° and moved out by 0.1:
    /// the point opens into an arc of radius 0.1 cos 89° = 0.0017452, whose ends lie
    /// 2 · 0.0017452 · sin 25° = 0.0014752 apart. Joining at 0.01 would make them one, at 0.001 not,
    /// nor are they two for a face made to 0.002. Ends in one place are one already.
    #[test]
    fn the_ends_of_a_small_arc_are_joined_within_a_wider_distance() {
        let r = 0.1 * crate::det::cos(89f64.to_radians());
        let end = |t: f64| Vec3::new(crate::det::cos(t), crate::det::sin(t), 0.0);
        let turn = 50f64.to_radians();
        let (a, b) = (end(0.0), end(turn));
        let edges = |r: f64| {
            [
                [a * r, a * 2.0],
                [a * 2.0, b * 2.0],
                [b * 2.0, b * r],
                [b * r, a * r],
            ]
        };
        assert!(joined_within(edges(r), 1e-6, 0.01));
        assert!(!joined_within(edges(r), 1e-6, 0.001));
        assert!(!joined_within(edges(r), 0.002, 0.01));
        assert!(!joined_within(edges(0.0), 1e-6, 0.01));
        // Both limits: just over the first, and the second itself.
        let pair = |d: f64| [[Vec3::ZERO, Vec3::X * d]];
        assert!(!joined_within(pair(0.25), 0.25, 0.5) && joined_within(pair(0.5), 0.25, 0.5));
        assert!(!joined_within([], 0.0, 1.0));
    }

    #[test]
    fn points_are_each_within_a_distance_of_another_set_in_any_order() {
        let corners = [Vec3::ZERO, Vec3::X * 4.0, Vec3::Y * 3.0];
        let turned = [corners[2], corners[0], corners[1]];
        assert!(each_within(&corners, &turned, 0.0));
        // The limit itself is within; anything past it is not.
        let moved = |d: f64| turned.map(|p| p + Vec3::Z * d);
        assert!(each_within(&corners, &moved(1e-3), 1e-3));
        assert!(!each_within(&corners, &moved(2e-3), 1e-3));
        // One point elsewhere, or a point more or less, is another set.
        let other = [corners[0], corners[1], Vec3::Y * 3.5];
        assert!(!each_within(&corners, &other, 1e-3));
        assert!(!each_within(&corners, &corners[..2], 1e-3));
        assert!(!each_within(&corners[..2], &corners, 1e-3));
        assert!(each_within(&[], &[], 1e-3));
        let nan = [Vec3::new(f64::NAN, 0.0, 0.0)];
        assert!(!each_within(&nan, &nan, 1e-3));
    }

    #[test]
    fn a_point_left_without_a_partner_is_another_set_either_way_round() {
        // A strip half a thousandth wide: two of its corners lie within the distance of one
        // corner of the wide strip, whose far corner then has none.
        let narrow = [Vec3::ZERO, Vec3::X * 5e-4, Vec3::Y * 3.0];
        let wide = [Vec3::ZERO, Vec3::X * 5.0, Vec3::Y * 3.0];
        assert!(!each_within(&narrow, &wide, 1e-3));
        assert!(!each_within(&wide, &narrow, 1e-3));
    }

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
}
