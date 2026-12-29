//! Curves joined end to end where they run on tangentially, read from their ends alone: each end's
//! point and the curve's tangent there, as `[x, y, z]`.

use crate::disjoint::{join_least, root};
use crate::vector::{add, dot, max_dimension, scaled, sub};

/// A point and a unit direction there.
pub type PointDir = ([f64; 3], [f64; 3]);

/// One curve's two ends, each its point and the curve's unit tangent there in the curve's own
/// direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveEnds {
    /// The start and the tangent there.
    pub start: PointDir,
    /// The end and the tangent there.
    pub end: PointDir,
}

/// The chain branches at a point, so it has no one way round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Branches;

impl std::fmt::Display for Branches {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the tangent chain branches at a point")
    }
}

impl std::error::Error for Branches {}

fn times(v: [f64; 3], k: f64) -> [f64; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// The order the chain of `curves` through curve `i` is walked: from the far end of the chain
/// behind `i`, through `i` the way it runs, to the far end ahead, each curve with whether it runs
/// against its own direction. Two curves continue each other where an end of one lies within
/// `tolerance(point)` of an end of the other and the walk's direction there and the next curve's
/// tangent have a dot product of at least `cos`. A closed chain starts where `i` starts. `None`
/// when no curve continues `i` (or `i` is no curve); [`Branches`] when the chain branches.
pub fn tangent_chain_order(
    curves: &[CurveEnds],
    i: usize,
    cos: f64,
    tolerance: impl Fn([f64; 3]) -> f64,
) -> Result<Option<Vec<(usize, bool)>>, Branches> {
    tangent_chain_order_with(curves, i, cos, tolerance, AtBranch::Refuse)
}

/// What to do when two or more curves continue a walk tangentially.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtBranch {
    /// A path measured by length needs a unique continuation.
    Refuse,
    /// A selection keeps the unambiguous stretch on either side of the pick.
    Stop,
}

/// As [`tangent_chain_order`], choosing how to handle a branch at either end.
pub fn tangent_chain_order_with(
    curves: &[CurveEnds],
    i: usize,
    cos: f64,
    tolerance: impl Fn([f64; 3]) -> f64,
    branch: AtBranch,
) -> Result<Option<Vec<(usize, bool)>>, Branches> {
    let Some(picked) = curves.get(i) else {
        return Ok(None);
    };
    let mut taken = vec![false; curves.len()];
    let mut take = |k: usize| {
        taken
            .get_mut(k)
            .is_some_and(|t| !std::mem::replace(t, true))
    };
    take(i);
    // Walk on from a point, travelling in a direction, through the curves not yet taken: each
    // entered at the end that meets the point, running on the way the walk goes. Each step takes
    // a curve, so a walk ends.
    let mut walk = |mut at: [f64; 3], mut dir: [f64; 3]| -> Result<Vec<(usize, bool)>, Branches> {
        let mut out: Vec<(usize, bool)> = Vec::new();
        loop {
            let near = |p: [f64; 3]| {
                let d = sub(p, at);
                dot(d, d).sqrt() <= tolerance(at)
            };
            let incoming = out.last().map_or(i, |&(k, _)| k);
            let next: Vec<(usize, bool, PointDir)> = curves
                .iter()
                .enumerate()
                .filter_map(|(k, c)| {
                    if near(c.start.0) && dot(c.start.1, dir) >= cos {
                        Some((k, false, c.end))
                    } else if near(c.end.0) && dot(times(c.end.1, -1.0), dir) >= cos {
                        Some((k, true, (c.start.0, times(c.start.1, -1.0))))
                    } else {
                        None
                    }
                })
                .filter(|&(k, ..)| match branch {
                    // A measured path can only continue along a curve new to this walk.
                    AtBranch::Refuse => k != i && !out.iter().any(|&(o, _)| o == k),
                    // Selection counts a return to the seed as a way on, so a tail is a fork.
                    AtBranch::Stop => k != incoming,
                })
                .collect();
            match next.as_slice() {
                [(k, reversed, on)] if take(*k) => {
                    out.push((*k, *reversed));
                    (at, dir) = *on;
                }
                // Nothing on, or back to a curve already taken (a closed chain's end).
                [] | [_] => return Ok(out),
                _ if branch == AtBranch::Stop => return Ok(out),
                _ => return Err(Branches),
            }
        }
    };
    // A closed chain's walk ahead takes it all and comes back to where `i` starts, so the walk
    // behind meets only taken curves there; a tail leaving there too is a second way on.
    let ahead = walk(picked.end.0, picked.end.1)?;
    let behind = walk(picked.start.0, times(picked.start.1, -1.0))?;
    if ahead.is_empty() && behind.is_empty() {
        return Ok(None);
    }
    let mut order: Vec<(usize, bool)> = behind.into_iter().rev().map(|(k, r)| (k, !r)).collect();
    order.push((i, false));
    order.extend(ahead);
    Ok(Some(order))
}

/// How many stretches the curves with ends `ends` make, curves whose ends meet within `reach`
/// one stretch (a ring of arcs, or an edge split by a vertex, is one), and the sum of `lengths`,
/// their lengths: a run of curves in more than one stretch stops at a gap and restarts past it.
pub fn stretches(ends: &[[[f64; 3]; 2]], lengths: &[f64], reach: f64) -> (usize, f64) {
    let near = |p: [f64; 3], q: [f64; 3]| {
        let d = sub(p, q);
        dot(d, d) <= reach * reach
    };
    // each curve's stretch: the lowest curve it is joined to, end to end
    let mut up: Vec<usize> = (0..ends.len()).collect();
    for (i, a) in ends.iter().enumerate() {
        for (j, b) in ends.iter().enumerate().skip(i + 1) {
            if a.iter().any(|&p| b.iter().any(|&q| near(p, q))) {
                join_least(&mut up, i, j);
            }
        }
    }
    let count = (0..ends.len()).filter(|&i| root(&mut up, i) == i).count();
    (count, lengths.iter().sum())
}

/// Where to look into the gap between a run of curves ending at `ends` and one starting again at
/// `past`: the middle of the gap between their nearest ends (each axis apart at most), a quarter
/// of the gap's length off it against `normal`, and no more than `most`. A wall's side over a
/// notch is read there: its face stops at the joint line in the gap where the joint runs on past
/// the notch. `most` keeps the probe near the line, where a face that runs on across it is still
/// met however narrow it is. `None` where either run has no end.
pub fn gap_probe(
    ends: &[[f64; 3]],
    past: &[[f64; 3]],
    normal: [f64; 3],
    most: f64,
) -> Option<[f64; 3]> {
    let apart = |a: [f64; 3], b: [f64; 3]| max_dimension(sub(a, b));
    let (a, b) = ends
        .iter()
        .flat_map(|&a| past.iter().map(move |&b| (a, b)))
        .min_by(|x, y| apart(x.0, x.1).total_cmp(&apart(y.0, y.1)))?;
    let middle = scaled(add(a, b), 0.5);
    Some(sub(middle, scaled(normal, (apart(a, b) / 4.0).min(most))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 25 along a path of 100 is a quarter of it, along one of 200 an eighth.
    #[test]
    fn a_distance_along_a_path_is_a_fraction_of_its_length() {
        assert_eq!(fraction_at(100.0, 25.0), Some(0.25));
        assert_eq!(fraction_at(200.0, 25.0), Some(0.125));
        assert_eq!(fraction_at(100.0, 0.0), Some(0.0));
        assert_eq!(fraction_at(100.0, 100.0 + 1e-8), Some(1.0));
        assert_eq!(fraction_at(100.0, -1e-8), Some(0.0));
        for (length, distance) in [
            (100.0, 100.1),
            (100.0, -0.1),
            (0.0, 0.0),
            (f64::NAN, 1.0),
            (f64::INFINITY, 1.0),
            (100.0, f64::NAN),
            (100.0, f64::INFINITY),
        ] {
            assert_eq!(
                fraction_at(length, distance),
                None,
                "{distance} of {length}"
            );
        }
    }

    /// A place 3 along a piece of 10 leaves the 7 after it to measure, and one past an end is
    /// that end, with the whole piece on its other side.
    #[test]
    fn a_place_leaves_its_longer_side_to_measure() {
        assert_eq!(longer_side([0.0, 10.0], 3.0), ([3.0, 10.0], false));
        assert_eq!(longer_side([0.0, 10.0], 7.0), ([0.0, 7.0], true));
        assert_eq!(longer_side([0.0, 10.0], 11.0), ([0.0, 10.0], true));
        assert_eq!(longer_side([0.0, 10.0], -1.0), ([0.0, 10.0], false));
    }

    /// Pieces of 10 and 20, the second walked from its end. A place with 15 of the second's own
    /// length before it has 5 behind the walk, so it is 15 along the chain of 30; the same place
    /// told by the 5 after it is the same. Where both pieces are as near, the first is taken.
    #[test]
    fn the_nearest_place_of_a_chain_counts_the_pieces_before_it() {
        let piece = |length, reversed, near: Option<(f64, f64, bool)>| Piece {
            length,
            reversed,
            near: near.map(|(distance, side, before)| NearOnPiece {
                distance,
                side,
                before,
            }),
        };
        let first = piece(10.0, false, Some((2.0, 6.0, true)));
        for near in [(1.0, 15.0, true), (1.0, 5.0, false)] {
            let chain = [first, piece(20.0, true, Some(near))];
            assert_eq!(nearest_along(&chain, 1e-6), Some((30.0, 15.0, 1.0)));
        }
        let even = [first, piece(20.0, true, Some((2.0, 15.0, true)))];
        assert_eq!(nearest_along(&even, 1e-6), Some((30.0, 6.0, 2.0)));
        let ahead = [
            piece(10.0, false, None),
            piece(20.0, false, Some((0.0, 15.0, false))),
        ];
        assert_eq!(nearest_along(&ahead, 1e-6), Some((30.0, 15.0, 0.0)));
        assert_eq!(nearest_along(&[piece(10.0, false, None)], 1e-6), None);
    }

    /// Two lines meeting end to end are one stretch, a third apart is another, and a ring of
    /// three arcs' ends (each meeting the next) is one; the lengths add up whatever the count.
    #[test]
    fn a_gap_is_probed_a_quarter_of_its_length_off_its_middle() {
        // the joint ends at x = 10, the run-on starts at x = 18: the gap's middle x = 14, 2 below
        let ends = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let past = [[18.0, 0.0, 0.0], [40.0, 0.0, 0.0]];
        assert_eq!(
            gap_probe(&ends, &past, [0.0, 0.0, 1.0], 5.0),
            Some([14.0, 0.0, -2.0])
        );
        // no more than `most` off the line
        assert_eq!(
            gap_probe(&ends, &past, [0.0, 0.0, 1.0], 0.5),
            Some([14.0, 0.0, -0.5])
        );
        assert_eq!(gap_probe(&[], &past, [0.0, 0.0, 1.0], 5.0), None);
    }

    #[test]
    fn curves_meeting_end_to_end_are_one_stretch() {
        let ends = [
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]],
            [[30.0, 0.0, 0.0], [40.0, 0.0, 0.0]],
        ];
        assert_eq!(stretches(&ends, &[10.0, 10.0, 10.0], 1e-6), (2, 30.0));
        let ring = [
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
            [[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
        ];
        assert_eq!(stretches(&ring, &[1.0, 1.0, 2.0], 1e-6).0, 1);
        assert_eq!(stretches(&[], &[], 1e-6), (0, 0.0));
    }

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];

    fn line(a: [f64; 3], b: [f64; 3]) -> CurveEnds {
        let d = sub(b, a);
        let l = dot(d, d).sqrt();
        let t = times(d, 1.0 / l);
        CurveEnds {
            start: (a, t),
            end: (b, t),
        }
    }

    fn tol(_: [f64; 3]) -> f64 {
        1e-6
    }

    #[test]
    fn a_straight_run_is_walked_from_behind_to_ahead_whichever_way_each_curve_points() {
        let curves = [
            line([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
            line([3.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
            line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ];
        assert_eq!(
            tangent_chain_order(&curves, 0, 0.99, tol),
            Ok(Some(vec![(2, false), (0, false), (1, true)]))
        );
    }

    #[test]
    fn a_corner_stops_the_chain_and_a_fork_is_refused() {
        let corner = [line([0.0, 0.0, 0.0], X), line(X, [1.0, 1.0, 0.0])];
        assert_eq!(tangent_chain_order(&corner, 0, 0.99, tol), Ok(None));
        let fork = [
            line([0.0, 0.0, 0.0], X),
            line(X, [2.0, 0.0, 0.0]),
            line(X, [2.0, 1e-9, 0.0]),
        ];
        assert_eq!(tangent_chain_order(&fork, 0, 0.99, tol), Err(Branches));
        assert_eq!(tangent_chain_order(&fork, 7, 0.99, tol), Ok(None));
    }

    #[test]
    fn stopping_at_a_fork_keeps_the_run_on_both_sides_of_the_pick() {
        let curves = [
            line([-1.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
            line([0.0, 0.0, 0.0], X),
            line(X, [2.0, 0.0, 0.0]),
            line([2.0, 0.0, 0.0], [3.0, 0.0, 0.0]),
            line([2.0, 0.0, 0.0], [3.0, 0.01, 0.0]),
        ];
        assert_eq!(tangent_chain_order(&curves, 1, 0.99, tol), Err(Branches));
        assert_eq!(
            tangent_chain_order_with(&curves, 1, 0.99, tol, AtBranch::Stop),
            Ok(Some(vec![(0, false), (1, false), (2, false)]))
        );
    }

    #[test]
    fn a_tangent_tail_at_the_start_of_a_loop_is_a_fork() {
        let left = [-1.0, 0.0, 0.0];
        let down = [0.0, -1.0, 0.0];
        let curves = [
            CurveEnds {
                start: (left, down),
                end: (X, Y),
            },
            CurveEnds {
                start: (X, Y),
                end: (left, down),
            },
            line(X, [1.0, 1.0, 0.0]),
        ];
        // From 0 both 1 and the tail are unused. From 1 the walk returns
        // to its start via 0, leaving only the tail for a measured path.
        assert_eq!(tangent_chain_order(&curves, 0, 0.99, tol), Err(Branches));
        assert_eq!(
            tangent_chain_order(&curves, 1, 0.99, tol),
            Ok(Some(vec![(1, false), (0, false), (2, false)]))
        );
        for i in 0..2 {
            let order = tangent_chain_order_with(&curves, i, 0.99, tol, AtBranch::Stop)
                .unwrap()
                .unwrap();
            assert_eq!(order, [(1, false), (0, false)]);
        }
    }

    #[test]
    fn a_closed_chain_starts_where_the_picked_curve_starts() {
        // a square's sides, each turning 90°: with a cos of -1 any turn continues
        let sq = [
            line([0.0; 3], X),
            line(X, [1.0, 1.0, 0.0]),
            line([1.0, 1.0, 0.0], Y),
            line(Y, [0.0; 3]),
        ];
        assert_eq!(
            tangent_chain_order(&sq, 1, -1.0, tol),
            Ok(Some(vec![(1, false), (2, false), (3, false), (0, false)]))
        );
    }
}

/// Joints meeting end to end as one path ([`chain`], #24180 W10).
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    /// Each joint's index in the call's lists, in the path's order, and whether the path runs
    /// against the joint's own direction (from its end to its start).
    pub order: Vec<(usize, bool)>,
    /// The path's length, its joints' together.
    pub length: f64,
    /// The path's start and end; the same point where it closes.
    pub ends: [[f64; 3]; 2],
}

/// The path joints with ends `ends` (each its start first) and lengths `lengths` make, each
/// meeting the next end to end within `reach`, through the first joint in its own direction.
/// `None` where they make no one path (a gap, a branch) or a length is not finite and positive.
#[must_use]
pub fn chain(ends: &[[[f64; 3]; 2]], lengths: &[f64], reach: f64) -> Option<Chain> {
    if ends.is_empty()
        || ends.len() != lengths.len()
        || !lengths.iter().all(|l| l.is_finite() && *l > 0.0)
    {
        return None;
    }
    let near = |p: [f64; 3], q: [f64; 3]| {
        let [dx, dy, dz] = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
        dx * dx + dy * dy + dz * dz <= reach * reach
    };
    // a joint's end where the path leaves it (`out`), else where it enters it
    let tip = |(j, back): (usize, bool), out: bool| {
        ends.get(j).map(|&[s, e]| if back == out { s } else { e })
    };
    let mut order = vec![(0, false)];
    loop {
        let used: Vec<usize> = order.iter().map(|o| o.0).collect();
        // on from the path's end, then back from its start (a closed path has come round)
        let end = tip(*order.last()?, true)?;
        let start = tip(*order.first()?, false)?;
        let free = |p: [f64; 3]| {
            ends.iter()
                .enumerate()
                .filter(|(j, _)| !used.contains(j))
                .find_map(|(j, &[s, e])| (near(s, p) || near(e, p)).then_some((j, [s, e])))
        };
        if let Some((j, [s, _])) = free(end) {
            order.push((j, !near(s, end)));
        } else if let Some((j, [_, e])) = free(start) {
            order.insert(0, (j, !near(e, start)));
        } else {
            break;
        }
    }
    let ends = [tip(*order.first()?, false)?, tip(*order.last()?, true)?];
    (order.len() == lengths.len()).then(|| Chain {
        length: lengths.iter().sum(),
        ends,
        order,
    })
}

/// The shortest piece of a joint [`chain_stretches`] keeps (mm): a length ending at a corner
/// reaches the next joint by no more than rounding.
const LEAST_PIECE: f64 = 1e-3;

/// Each joint's share of `spans`, fractions of `chain`'s path from its start, in order: as
/// fractions of the joint from its own start, in order, one list per joint in the call's order
/// (empty where no span reaches it); `lengths` as [`chain`]'s.
#[must_use]
pub fn chain_stretches(
    chain: &Chain,
    lengths: &[f64],
    spans: &[[f64; 2]],
) -> Vec<Option<Vec<[f64; 2]>>> {
    let mut out = vec![Some(Vec::new()); lengths.len()];
    let mut from = 0.0;
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else { continue };
        let mut mine: Vec<[f64; 2]> = spans
            .iter()
            .filter_map(|&[a, b]| {
                let a = (a * chain.length - from).max(0.0);
                let b = (b * chain.length - from).min(l);
                let own = if back {
                    [1.0 - b / l, 1.0 - a / l]
                } else {
                    [a / l, b / l]
                };
                (b - a > LEAST_PIECE).then_some(own)
            })
            .collect();
        if back {
            mine.reverse();
        }
        if let Some(slot) = out.get_mut(i) {
            *slot = Some(mine);
        }
        from += l;
    }
    out
}

/// Joint `i`'s points from where `chain`'s path enters it (`paths`: each joint's points from its
/// own start) with each point's share of the way along them (0 to 1).
fn chain_piece(paths: &[Vec<[f64; 3]>], i: usize, back: bool) -> Vec<([f64; 3], f64)> {
    let mut points = paths.get(i).cloned().unwrap_or_default();
    if back {
        points.reverse();
    }
    let mut run = vec![0.0];
    for (p, q) in points.iter().zip(points.iter().skip(1)) {
        let last = run.last().copied().unwrap_or(0.0);
        run.push(last + distance(*p, *q));
    }
    let total = run.last().copied().unwrap_or(0.0);
    points
        .into_iter()
        .zip(run)
        .map(|(p, r)| (p, if total > 0.0 { r / total } else { 0.0 }))
        .collect()
}

fn distance(p: [f64; 3], q: [f64; 3]) -> f64 {
    let [dx, dy, dz] = [p[0] - q[0], p[1] - q[1], p[2] - q[2]];
    crate::det::sqrt(dx * dx + dy * dy + dz * dz)
}

fn lerp(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// The point `at` (a fraction of `chain`'s path from its start) on the path, `paths` each
/// joint's points from its own start (its two ends at least) and `lengths` as [`chain`]'s: on the
/// line through the points of the joint it falls on, each joint's share of the path its exact
/// length.
#[must_use]
pub fn chain_point(chain: &Chain, paths: &[Vec<[f64; 3]>], lengths: &[f64], at: f64) -> [f64; 3] {
    let mut left = at * chain.length;
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else { continue };
        if left <= l {
            let t = (left / l).clamp(0.0, 1.0);
            let piece = chain_piece(paths, i, back);
            for (&(a, ta), &(b, tb)) in piece.iter().zip(piece.iter().skip(1)) {
                if t <= tb && tb > ta {
                    return lerp(a, b, ((t - ta) / (tb - ta)).clamp(0.0, 1.0));
                }
            }
            return piece.last().map_or(chain.ends[1], |&(p, _)| p);
        }
        left -= l;
    }
    chain.ends[1]
}

/// Where on `chain`'s path the point nearest `p` lies, as a fraction of the path from its start
/// (`paths` and `lengths` as [`chain_point`]'s): a saved point a closed path's lengths start
/// from (#24180 W10; a closed path has no end to start from).
#[must_use]
pub fn chain_place(chain: &Chain, paths: &[Vec<[f64; 3]>], lengths: &[f64], p: [f64; 3]) -> f64 {
    let (mut best, mut place, mut from) = (f64::INFINITY, 0.0, 0.0);
    for &(i, back) in &chain.order {
        let Some(&l) = lengths.get(i) else { continue };
        let piece = chain_piece(paths, i, back);
        for (&(a, ta), &(b, tb)) in piece.iter().zip(piece.iter().skip(1)) {
            let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
            let dd = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            let s = if dd > 0.0 {
                (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1] + (p[2] - a[2]) * d[2]) / dd)
                    .clamp(0.0, 1.0)
            } else {
                0.0
            };
            let gap = distance(lerp(a, b, s), p);
            if gap < best {
                (best, place) = (gap, from + (ta + (tb - ta) * s) * l);
            }
        }
        from += l;
    }
    if chain.length > 0.0 {
        (place / chain.length).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// `steps + 1` parameters from `a` to `b` in equal steps, `a` and `b` among them.
pub fn even_steps(a: f64, b: f64, steps: usize) -> impl Iterator<Item = f64> {
    (0..=steps).map(move |i| a + (b - a) * i as f64 / steps as f64)
}

/// The fraction of the way along a path of `length` that lies `distance` from its start: 0 at the
/// start, 1 at the end. A distance past either end by no more than rounding (`1e-9` of the length,
/// and of a length below 1) is that end. `None` past either end, for a path with no length and for
/// a number that is not finite.
pub fn fraction_at(length: f64, distance: f64) -> Option<f64> {
    let slack = 1e-9 * length.max(1.0);
    let on = length > 0.0 && length.is_finite() && distance >= -slack && distance <= length + slack;
    on.then(|| (distance / length).clamp(0.0, 1.0))
}

/// The longer of the two parts `at` cuts the parameters `range` into, and whether it is the one
/// before `at`. An `at` past an end is that end, so the part is never empty unless `range` is.
pub fn longer_side(range: [f64; 2], at: f64) -> ([f64; 2], bool) {
    let [lo, hi] = range;
    let at = at.max(lo).min(hi);
    if at - lo < hi - at {
        ([at, hi], false)
    } else {
        ([lo, at], true)
    }
}

/// One curve of a chain walked end to end, for [`nearest_along`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// How long the piece is.
    pub length: f64,
    /// Whether the chain walks it from its end.
    pub reversed: bool,
    /// Its place nearest the point asked about, where it has one.
    pub near: Option<NearOnPiece>,
}

/// The place of a curve nearest a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NearOnPiece {
    /// How far the point is from it.
    pub distance: f64,
    /// The length of the curve on one side of it ([`longer_side`]).
    pub side: f64,
    /// Whether that is the side from the curve's own start.
    pub before: bool,
}

/// The length of the chain `pieces` make in their order, how far along it its place nearest the
/// point asked about is, and how far the point is from that place. Of two places as near to within
/// `tolerance` the first is taken. `None` where no piece has a place.
pub fn nearest_along(pieces: &[Piece], tolerance: f64) -> Option<(f64, f64, f64)> {
    let mut length = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for piece in pieces {
        if let Some(near) = piece.near {
            // The side the walk has behind it is the one from the curve's start, or the other
            // where the curve is walked from its end.
            let behind = if near.before == piece.reversed {
                piece.length - near.side
            } else {
                near.side
            };
            if best.is_none_or(|(_, distance)| near.distance < distance - tolerance) {
                best = Some((length + behind, near.distance));
            }
        }
        length += piece.length;
    }
    best.map(|(along, distance)| (length, along, distance))
}
