//! Which points lie close together: groups of points at most a distance apart, directly or through
//! others, as joining the coincident corners of source facets and welding a Form's rims by distance
//! need them. The points go into cubes as wide as the distance, so each point is measured only
//! against the points in its own cube and the 26 around it, never against all the others.
use std::collections::HashMap;
use std::convert::Infallible;

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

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
    joins: impl FnMut(usize, usize) -> bool,
) -> Vec<usize> {
    let Ok(groups) = groups_within_or_stop(points, distance, joins, || Ok::<_, Infallible>(()));
    groups
}

/// [`groups_within`], ended by the first error `go_on` returns, which is handed back. `go_on` is
/// asked once before each point, not for each pair: one call beside the 27 cubes looked up for the
/// point, and between two askings one point is measured against each earlier one at most once,
/// even where all lie at one place and the whole scan is quadratic.
pub fn groups_within_or_stop<E>(
    points: &[[f64; 3]],
    distance: f64,
    mut joins: impl FnMut(usize, usize) -> bool,
    mut go_on: impl FnMut() -> Result<(), E>,
) -> Result<Vec<usize>, E> {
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
        go_on()?;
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
    Ok((0..points.len()).map(|i| root(&mut parent, i)).collect())
}

/// The least distance between two of `points`; infinite for fewer than two.
#[must_use]
pub fn nearest_two(mut points: Vec<Vec3>) -> f64 {
    points.sort_by(|p, q| p.x.total_cmp(&q.x));
    let mut least = f64::INFINITY;
    for (k, p) in points.iter().enumerate() {
        // Those after it, until they are too far along x alone.
        for q in points.iter().skip(k + 1) {
            if q.x - p.x >= least {
                break;
            }
            least = least.min(p.dist(*q));
        }
    }
    least
}

/// How far the curve `point` gives gets from its start, at `parts` even steps of its parameters from
/// `a` to `z`, the end left out: for a closed curve, how far round it goes. `None` where the curve has
/// no point.
pub fn reach(
    mut point: impl FnMut(f64) -> Option<Vec3>,
    [a, z]: [f64; 2],
    parts: u32,
) -> Option<f64> {
    let start = point(a)?;
    (1..parts).try_fold(0.0, |far, k| {
        let there = point(a + (z - a) * f64::from(k) / f64::from(parts))?;
        Some(f64::max(far, there.dist(start)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A circle of radius 2 gets its diameter from its start half way round, run from any angle; one
    /// that has no point somewhere has no reach.
    #[test]
    fn a_closed_curve_reaches_its_diameter_from_its_start() {
        use crate::det::DetMath as _;
        use std::f64::consts::TAU;
        let circle = |t: f64| Vec3::new(2.0 * t.det_cos(), 2.0 * t.det_sin(), 5.0);
        for from in [0.0, 1.0] {
            let far = reach(|t| Some(circle(t)), [from, from + TAU], 8);
            assert!(
                far.is_some_and(|far| (far - 4.0).abs() < 1e-12),
                "{from}: {far:?}"
            );
        }
        assert_eq!(reach(|t| (t < 3.0).then(|| circle(t)), [0.0, TAU], 8), None);
    }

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

    /// Forty points at one place and one far off, so that the k-th point (from 0) at that place has
    /// k earlier ones to meet. Stopped the `stop`th time it is asked, the scan has gone through
    /// the `stop - 1` points before: 0 + 1 + ... + (stop - 2) pairs, and it neither asks again nor
    /// offers another pair. Never stopped, it asks once for each of the 41 points, offers all
    /// 40 * 39 / 2 pairs and finds the groups of [`groups_within`].
    #[test]
    fn a_stopped_scan_ends_at_the_first_no_and_one_that_goes_on_finds_the_same_groups() {
        let mut points = vec![[1.0, 2.0, 3.0]; 40];
        points.push([9.0, 2.0, 3.0]);
        let scan = |stop: usize| {
            let (mut asked, mut pairs) = (0, 0);
            let groups = groups_within_or_stop(
                &points,
                0.5,
                |_, _| {
                    pairs += 1;
                    true
                },
                || {
                    asked += 1;
                    if asked == stop {
                        Err("stopped")
                    } else {
                        Ok(())
                    }
                },
            );
            (groups, asked, pairs)
        };
        for stop in 1..=points.len() {
            let pairs = (stop - 1) * stop.saturating_sub(2) / 2;
            assert_eq!(scan(stop), (Err("stopped"), stop, pairs));
        }
        let mut want = vec![0; 40];
        want.push(40);
        assert_eq!(groups_within(&points, 0.5, |_, _| true), want);
        assert_eq!(scan(0), (Ok(want), 41, 780));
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
