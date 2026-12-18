//! Curves joined end to end where they run on tangentially, read from their ends alone: each end's
//! point and the curve's tangent there, as `[x, y, z]`.

use crate::vector::{add, dot, max_dimension, scaled, sub};

/// A pair of curve ends that lie within the tolerance: how far apart, where each ranks, and which ends.
type Candidate = (f64, (usize, usize), (usize, usize), usize, usize);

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
                .filter(|&(k, ..)| k != i && !out.iter().any(|&(o, _)| o == k))
                .collect();
            match next.as_slice() {
                [(k, reversed, on)] if take(*k) => {
                    out.push((*k, *reversed));
                    (at, dir) = *on;
                }
                // Nothing on, or back to a curve the other walk took (a closed chain's end).
                [] | [_] => return Ok(out),
                // Two ways on.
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

/// Why [`pair_chain_walk`] found no open chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairRefusal {
    /// Nothing to walk, or every end joins another: the curves close into a loop.
    Loop,
    /// The curves do not join end to end into one chain (a gap, or a fork).
    NotJoined,
}

/// The order, and the way each curve is run, along the one open chain the curves with ends `ends`
/// (each curve's start and end) make, found by how the ends pair up, so no order the curves were
/// listed in changes the result. Each end pairs with at most one end of another curve, nearest
/// first (closer than `tol`; equal distances by `rank`, the curves' places in the sketch, then
/// the end), so a curve so short that both its ends lie within `tol` of its neighbour still has
/// the one end that is free. The walk starts at the free end of the curve with the least `rank`
/// (its start if both are free). Each entry is the curve's index and whether it is entered by
/// its end.
pub fn pair_chain_walk(
    ends: &[([f64; 2], [f64; 2])],
    rank: &[usize],
    tol: f64,
) -> Result<Vec<(usize, bool)>, PairRefusal> {
    let n = ends.len();
    if n == 0 {
        return Err(PairRefusal::Loop);
    }
    // 2k is curve k's start and 2k + 1 its end.
    let points: Vec<[f64; 2]> = ends.iter().flat_map(|e| [e.0, e.1]).collect();
    let place = |e: usize| (rank.get(e / 2).copied().unwrap_or(usize::MAX), e % 2);
    let dist = |a: usize, b: usize| match (points.get(a), points.get(b)) {
        (Some(p), Some(q)) => crate::det::hypot(p[0] - q[0], p[1] - q[1]),
        _ => f64::INFINITY,
    };
    let cell = 2.0 * tol;
    let limit = 1e11 * tol;
    let gridded = cell > 0.0
        && cell.is_finite()
        && limit.is_finite()
        && points
            .iter()
            .all(|p| p[0].abs() < limit && p[1].abs() < limit);
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut add = |i: usize, j: usize| {
        let d = dist(i, j);
        if i / 2 != j / 2 && d < tol {
            let (lo, hi) = if place(i) <= place(j) { (i, j) } else { (j, i) };
            candidates.push((d, place(lo), place(hi), lo, hi));
        }
    };
    if gridded {
        let key = |p: [f64; 2]| ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> =
            std::collections::HashMap::with_capacity(points.len());
        for (i, p) in points.iter().enumerate() {
            grid.entry(key(*p)).or_default().push(i);
        }
        for (i, p) in points.iter().enumerate() {
            let (cx, cy) = key(*p);
            for dx in -1..=1 {
                for dy in -1..=1 {
                    for &j in grid.get(&(cx + dx, cy + dy)).into_iter().flatten() {
                        if j > i {
                            add(i, j);
                        }
                    }
                }
            }
        }
    } else {
        for i in 0..points.len() {
            for j in (i + 1)..points.len() {
                add(i, j);
            }
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut partner: Vec<Option<usize>> = vec![None; points.len()];
    for (_, _, _, i, j) in candidates {
        if partner.get(i).copied().flatten().is_none()
            && partner.get(j).copied().flatten().is_none()
        {
            if let Some(slot) = partner.get_mut(i) {
                *slot = Some(j);
            }
            if let Some(slot) = partner.get_mut(j) {
                *slot = Some(i);
            }
        }
    }
    let start = (0..points.len())
        .filter(|&e| partner.get(e).copied().flatten().is_none())
        .min_by_key(|&e| place(e))
        .ok_or(PairRefusal::Loop)?;
    let mut order = Vec::with_capacity(n);
    let mut seen = vec![false; n];
    let mut at = start; // the end the walk enters a curve by
    loop {
        let k = at / 2;
        if seen.get(k).copied().unwrap_or(true) {
            return Err(PairRefusal::NotJoined);
        }
        if let Some(flag) = seen.get_mut(k) {
            *flag = true;
        }
        order.push((k, at % 2 == 1));
        match partner.get(at ^ 1).copied().flatten() {
            Some(next) => at = next,
            None => break,
        }
    }
    if order.len() != n {
        return Err(PairRefusal::NotJoined);
    }
    Ok(order)
}

/// How many stretches the curves with ends `ends` make, curves whose ends meet within `reach`
/// one stretch (a ring of arcs, or an edge split by a vertex, is one), and the sum of `lengths`,
/// their lengths: a run of curves in more than one stretch stops at a gap and restarts past it.
pub fn stretches(ends: &[[[f64; 3]; 2]], lengths: &[f64], reach: f64) -> (usize, f64) {
    fn root(up: &[usize], mut i: usize) -> usize {
        while let Some(&next) = up.get(i) {
            if next == i {
                break;
            }
            i = next;
        }
        i
    }
    let near = |p: [f64; 3], q: [f64; 3]| {
        let d = sub(p, q);
        dot(d, d) <= reach * reach
    };
    // each curve's stretch: the lowest curve it is joined to, end to end
    let mut up: Vec<usize> = (0..ends.len()).collect();
    for (i, a) in ends.iter().enumerate() {
        for (j, b) in ends.iter().enumerate().skip(i + 1) {
            if a.iter().any(|&p| b.iter().any(|&q| near(p, q))) {
                let (ri, rj) = (root(&up, i), root(&up, j));
                if let Some(slot) = up.get_mut(ri.max(rj)) {
                    *slot = ri.min(rj);
                }
            }
        }
    }
    let count = (0..ends.len()).filter(|&i| root(&up, i) == i).count();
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

    #[test]
    fn pairing_walks_the_same_chain_whatever_order_the_curves_are_listed_in() {
        // A (-10,0)-(0,0); B (4e-6,0)-(11e-6,0); C (4e-6,4e-6)-(20,4e-6): B's start is 4e-6 from both
        let curves = [
            ([-10.0, 0.0], [0.0, 0.0]),
            ([4e-6, 0.0], [11e-6, 0.0]),
            ([4e-6, 4e-6], [20.0, 4e-6]),
        ];
        let walk = |picked: [usize; 3]| {
            let ends: Vec<_> = picked.iter().map(|&k| curves[k]).collect();
            let rank: Vec<usize> = picked.to_vec();
            pair_chain_walk(&ends, &rank, 1e-5).map(|w| {
                w.iter()
                    .map(|&(k, back)| (picked[k], back))
                    .collect::<Vec<_>>()
            })
        };
        let want = Ok(vec![(0, false), (1, false), (2, false)]);
        for picked in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            assert_eq!(walk(picked), want, "picked {picked:?}");
        }
    }

    #[test]
    fn pairing_runs_a_chain_by_the_free_end_of_the_curve_drawn_first() {
        // a leg drawn toward the chain and one drawn away from it, 5e-6 from each other: the chain runs
        // from the first-drawn leg's free end, so both are run against their drawing
        let curves = [
            ([10.0, 0.0], [0.0, 0.0]),
            ([10.000005, 20.0], [10.000005, 0.0]),
        ];
        for picked in [[0, 1], [1, 0]] {
            let ends: Vec<_> = picked.iter().map(|&k| curves[k]).collect();
            let rank: Vec<usize> = picked.to_vec();
            let walk = pair_chain_walk(&ends, &rank, 1e-5).map(|w| {
                w.iter()
                    .map(|&(k, back)| (picked[k], back))
                    .collect::<Vec<_>>()
            });
            assert_eq!(walk, Ok(vec![(0, true), (1, true)]), "picked {picked:?}");
        }
    }

    #[test]
    fn pairing_refuses_a_loop_and_a_gap() {
        let ring = [([0.0, 0.0], [1.0, 0.0]), ([1.0, 0.0], [0.0, 0.0])];
        assert_eq!(
            pair_chain_walk(&ring, &[0, 1], 1e-5),
            Err(PairRefusal::Loop)
        );
        let gap = [([0.0, 0.0], [1.0, 0.0]), ([2.0, 0.0], [3.0, 0.0])];
        assert_eq!(
            pair_chain_walk(&gap, &[0, 1], 1e-5),
            Err(PairRefusal::NotJoined)
        );
        assert_eq!(pair_chain_walk(&[], &[], 1e-5), Err(PairRefusal::Loop));
        // far out of the grid's range: still walked
        let far = [
            ([1e30, 0.0], [1e30 + 1e25, 0.0]),
            ([1e30 + 1e25, 0.0], [2e30, 0.0]),
        ];
        assert_eq!(
            pair_chain_walk(&far, &[0, 1], 1e-5),
            Ok(vec![(0, false), (1, false)])
        );
    }
}
