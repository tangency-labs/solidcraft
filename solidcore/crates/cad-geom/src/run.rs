//! Maths on a straight run between two points, such as a weld joint's: where a piece lies along
//! it, the piece between two fractions of it, the way across it, the points beside its middle, how
//! far an inside corner's run stands off its faces, and runs joined end to end or into closed
//! loops. Points are
//! `[x, y, z]`.

use crate::vector::{add, cross, dot, sub};

/// The unit vector of `v` divided by its length: `None` unless the length is finite and above
/// 1e-9.
fn normalized(v: [f64; 3]) -> Option<[f64; 3]> {
    let l = dot(v, v).sqrt();
    (l > 1e-9 && l.is_finite()).then(|| [v[0] / l, v[1] / l, v[2] / l])
}

/// `v` times `k`, component by component.
fn times(v: [f64; 3], k: f64) -> [f64; 3] {
    [v[0] * k, v[1] * k, v[2] * k]
}

/// The point at fraction `t` from `a` to `b`: `a + (b - a) t`.
fn lerp(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    add(a, times(sub(b, a), t))
}

/// Where `piece`'s ends lie along `run`, as fractions of its length from its start; None when it
/// is the whole run (within `tol`), or the run has no length.
#[must_use]
pub fn fractions(run: [[f64; 3]; 2], piece: [[f64; 3]; 2], tol: f64) -> Option<[f64; 2]> {
    let start = run[0];
    let d = sub(run[1], start);
    let len2 = dot(d, d);
    if !(len2.is_finite() && len2 > 0.0) {
        return None;
    }
    let t = |p: [f64; 3]| (dot(sub(p, start), d) / len2).clamp(0.0, 1.0);
    let (s, e) = (t(piece[0]), t(piece[1]));
    let [s, e] = if s <= e { [s, e] } else { [e, s] };
    let slack = tol / len2.sqrt();
    (s > slack || e < 1.0 - slack)
        .then_some([s, e])
        .filter(|[s, e]| s < e)
}

/// The piece of `run` from fraction `s` to fraction `e` of its length, and the gap at its two ends,
/// read straight along `gap` (the gap at the run's two ends).
#[must_use]
pub fn cut(run: [[f64; 3]; 2], gap: [f64; 2], [s, e]: [f64; 2]) -> ([[f64; 3]; 2], [f64; 2]) {
    let [a, b] = run;
    let at = |t: f64| gap[0] + t * (gap[1] - gap[0]);
    ([lerp(a, b, s), lerp(a, b, e)], [at(s), at(e)])
}

/// The points a pick on a face beside `run` is looked for at, and how far off the run they lie:
/// the run's middle, then, where there is a way [`across`] it (square to it and to `air`), the
/// points that far to either side of the middle. How far is half the size of the gap at the two
/// ends added (`gap`, the gap at the run's ends).
#[must_use]
pub fn beside(run: [[f64; 3]; 2], gap: [f64; 2], air: [f64; 3]) -> (Vec<[f64; 3]>, f64) {
    let [a, b] = run;
    let middle = lerp(a, b, 0.5);
    let off = 0.5 * (gap[0] + gap[1]).abs();
    let mut tries = vec![middle];
    if let Some(side) = across(run, air) {
        tries.extend([add(middle, times(side, off)), sub(middle, times(side, off))]);
    }
    (tries, off)
}

/// How far along the unit `air` an inside corner's run is moved to lie at least `reach` off both
/// its faces, where a part closing the corner would be found. `base` spans the plane of the face
/// the run lies over (two directions in it), `gap` is the run's distance off it at its two ends
/// (negative into it); the run lies on the other face, whose plane `rising` spans where it is flat.
/// A point `d` along `air` is `d` × |`air` · n| farther off a plane of normal n, so off the base
/// `d` = (`reach` + the deepest overlap) / |`air` · n|, off the rising face `reach` / |`air` · n|,
/// and the larger is taken: `air` need not halve the corner (a tapered run's does not). `reach` ×
/// √2 at a square corner touching. None for a corner too narrow to look into, or a plane or `air`
/// that is no direction.
#[must_use]
pub fn corner_standoff(
    air: [f64; 3],
    base: [[f64; 3]; 2],
    rising: Option<[[f64; 3]; 2]>,
    gap: [f64; 2],
    reach: f64,
) -> Option<f64> {
    let off = |[x, y]: [[f64; 3]; 2], by: f64| {
        let normal = normalized(cross(x, y))?;
        let sine = dot(air, normal).abs();
        let d = by / sine;
        (sine > 1e-9 && d.is_finite()).then_some(d)
    };
    let overlap = (-gap[0].min(gap[1])).max(0.0);
    let off_base = off(base, reach + overlap)?;
    match rising {
        Some(plane) => off(plane, reach).map(|d| d.max(off_base)),
        None => Some(off_base),
    }
}

/// An inside corner's `run` moved `by` along the unit `air` into the corner's open space
/// ([`corner_standoff`]); with `back`, a run so moved put back on the corner.
#[must_use]
pub fn off_corner(run: [[f64; 3]; 2], air: [f64; 3], by: f64, back: bool) -> [[f64; 3]; 2] {
    let by = times(air, if back { -by } else { by });
    run.map(|p| add(p, by))
}

/// The unit direction across `run`, square to it and to `air`; None when the run has no
/// length or runs along `air`.
#[must_use]
pub fn across(run: [[f64; 3]; 2], air: [f64; 3]) -> Option<[f64; 3]> {
    normalized(cross(sub(run[1], run[0]), air))
}

/// `runs` (each its two ends) joined end to end where one ends within `tol` of where another
/// starts or ends: each chain as `(run, reversed)` in order along it, `reversed` when the run is
/// walked from its second end to its first. Every run is in exactly one chain, the chains in the
/// order of their first run's index; a run that meets none is a chain of its own. A chain that
/// closes on itself (a tube's end all round) starts at its lowest run. Where three runs meet at
/// one point, the first found goes on.
#[must_use]
pub fn joined(runs: &[[[f64; 3]; 2]], tol: f64) -> Vec<Vec<(usize, bool)>> {
    let near = |a: [f64; 3], b: [f64; 3]| {
        let d = sub(a, b);
        dot(d, d) <= tol * tol
    };
    // A run's first and last point as walked.
    let ends = |(i, reversed): (usize, bool)| {
        runs.get(i)
            .map(|&[a, b]| if reversed { [b, a] } else { [a, b] })
    };
    let mut left: Vec<usize> = (0..runs.len()).collect();
    let mut out = Vec::new();
    while let Some(&first) = left.first() {
        left.retain(|&i| i != first);
        let mut chain = std::collections::VecDeque::from([(first, false)]);
        // On from the chain's end: a run starting there, or one ending there walked backwards.
        while let Some([_, at]) = chain.back().and_then(|&p| ends(p)) {
            let next = left.iter().find_map(|&i| {
                let [a, b] = *runs.get(i)?;
                if near(a, at) {
                    Some((i, false))
                } else {
                    near(b, at).then_some((i, true))
                }
            });
            let Some(next) = next else { break };
            left.retain(|&i| i != next.0);
            chain.push_back(next);
        }
        // Back from its start: a run ending there, or one starting there walked backwards.
        while let Some([at, _]) = chain.front().and_then(|&p| ends(p)) {
            let before = left.iter().find_map(|&i| {
                let [a, b] = *runs.get(i)?;
                if near(b, at) {
                    Some((i, false))
                } else {
                    near(a, at).then_some((i, true))
                }
            });
            let Some(before) = before else { break };
            left.retain(|&i| i != before.0);
            chain.push_front(before);
        }
        out.push(chain.into_iter().collect());
    }
    out
}

/// The closed loops `runs` (each its two ends) make end to end, where `meet` says two ends are one
/// point: each loop as `(run, reversed)` in order round it, from its lowest run the way that one
/// runs, the loops in the order of those runs. At every joint of a loop two ends meet and no
/// third, so a loop with a run branching off it is none: which way round it goes is not told. A
/// run that closes on itself is neither a loop here nor a branch of one.
#[must_use]
pub fn loops(
    runs: &[[[f64; 3]; 2]],
    meet: impl Fn([f64; 3], [f64; 3]) -> bool,
) -> Vec<Vec<(usize, bool)>> {
    // The ends of the open runs, two by two: the run, whether this is its second end, the point.
    // The other end of the run of end `k` is `k ^ 1`.
    let ends: Vec<(usize, bool, [f64; 3])> = runs
        .iter()
        .enumerate()
        .filter(|(_, [a, b])| !meet(*a, *b))
        .flat_map(|(i, &[a, b])| [(i, false, a), (i, true, b)])
        .collect();
    // The one other end that meets each end: none where none does, or several.
    let only: Vec<Option<usize>> = ends
        .iter()
        .enumerate()
        .map(|(k, &(_, _, p))| {
            let mut met = ends
                .iter()
                .enumerate()
                .filter(|&(m, &(_, _, q))| m != k && meet(p, q))
                .map(|(m, _)| m);
            let one = met.next();
            one.filter(|_| met.next().is_none())
        })
        .collect();
    let partner = |k: usize| only.get(k).copied().flatten();
    let mut taken = vec![false; runs.len()];
    let mut out = Vec::new();
    for first in (0..ends.len()).step_by(2) {
        if ends.get(first).and_then(|e| taken.get(e.0)) != Some(&false) {
            continue;
        }
        let mut chain = Vec::new();
        // The end the walk enters each run at. Partners are mutual, so it comes back to where it
        // started before it meets any other end twice.
        let mut at = first;
        let closed = loop {
            let Some(&(i, second, _)) = ends.get(at) else {
                break false;
            };
            chain.push((i, second));
            let out_at = at ^ 1;
            match partner(out_at).filter(|&n| partner(n) == Some(out_at)) {
                Some(next) if next == first => break true,
                Some(next) => at = next,
                None => break false,
            }
        };
        if closed {
            for (i, _) in &chain {
                if let Some(t) = taken.get_mut(*i) {
                    *t = true;
                }
            }
            out.push(chain);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;

    #[test]
    fn runs_meeting_end_to_end_join_in_order_whichever_way_each_points() {
        // An L from (10,10) down to (10,0) and on to (0,0), its second leg given from (0,0), and a
        // run apart.
        let runs = [
            [[10.0, 10.0, 0.0], [10.0, 0.0, 0.0]],
            [[50.0, 0.0, 0.0], [60.0, 0.0, 0.0]],
            [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
        ];
        assert_eq!(
            joined(&runs, 1e-6),
            vec![vec![(0, false), (2, true)], vec![(1, false)]]
        );
    }

    #[test]
    fn a_closed_loop_is_one_chain_and_runs_just_apart_stay_apart() {
        let square = [
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
            [[1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            [[0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
        ];
        assert_eq!(
            joined(&square, 1e-6),
            vec![vec![(0, false), (1, false), (2, false), (3, false)]]
        );
        let apart = [
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            [[1.001, 0.0, 0.0], [2.0, 0.0, 0.0]],
        ];
        assert_eq!(joined(&apart, 1e-6).len(), 2);
        assert!(joined(&[], 1e-6).is_empty());
    }

    #[test]
    fn loops_are_the_runs_that_close_with_two_ends_at_every_joint() {
        let p = |x: f64, y: f64| [x, y, 0.0];
        let meet = |a: [f64; 3], b: [f64; 3]| a == b;
        // A square, its third side given backwards and its sides out of order, between a line apart
        // and a triangle's two open sides.
        let runs = [
            [p(9.0, 9.0), p(8.0, 9.0)],
            [p(0.0, 0.0), p(1.0, 0.0)],
            [p(0.0, 1.0), p(1.0, 1.0)],
            [p(5.0, 0.0), p(6.0, 0.0)],
            [p(1.0, 0.0), p(1.0, 1.0)],
            [p(6.0, 0.0), p(5.0, 1.0)],
            [p(0.0, 1.0), p(0.0, 0.0)],
        ];
        let square = vec![(1, false), (4, false), (2, true), (6, false)];
        assert_eq!(loops(&runs, meet), vec![square.clone()]);
        // The triangle closed too, by a side that runs the other way.
        let mut both = runs.to_vec();
        both.push([p(5.0, 0.0), p(5.0, 1.0)]);
        let triangle = vec![(3, false), (5, false), (7, true)];
        assert_eq!(loops(&both, meet), vec![square.clone(), triangle]);
        // A run that closes on itself at a corner is no branch; one that leaves the corner is.
        let mut touched = runs.to_vec();
        touched.push([p(1.0, 1.0), p(1.0, 1.0)]);
        assert_eq!(loops(&touched, meet), vec![square]);
        touched.push([p(1.0, 1.0), p(2.0, 2.0)]);
        assert!(loops(&touched, meet).is_empty());
        // Two runs between the same two points close; one there and nothing back does not.
        let there = [p(0.0, 0.0), p(1.0, 0.0)];
        assert_eq!(
            loops(&[there, there], meet),
            vec![vec![(0, false), (1, true)]]
        );
        assert!(loops(&[there], meet).is_empty() && loops(&[], meet).is_empty());
    }

    fn close(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-9, "{got} against {want}");
    }

    /// The face the run lies over is z = 0; the corner opens at α between it and a face rising
    /// from the run, `air` halving α: the standoff puts the moved run `reach` (plus any overlap)
    /// off the face, and as far off the rising one.
    #[test]
    fn the_standoff_follows_the_corner_s_angle_and_its_overlap() {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let base = [x, y];
        for degrees in [90.0_f64, 60.0, 120.0] {
            let half = (degrees / 2.0).to_radians();
            let air = [0.0, -det::cos(half), det::sin(half)];
            // the rising face: along the run, and up from it at α to the base
            let rising = Some([x, [0.0, -det::cos(2.0 * half), det::sin(2.0 * half)]]);
            for gap in [0.0, 0.5, -4.0] {
                let d = corner_standoff(air, base, rising, [gap, gap], 5.0).unwrap();
                // off the rising face: the rise along air; off the face: the run's gap and the rise
                let rise = d * det::sin(half);
                close(rise, 5.0 + (-gap).max(0.0));
                assert!(gap + rise >= 5.0 - 1e-9, "{degrees}° gap {gap}: {d}");
            }
        }
        close(
            corner_standoff(
                [0.0, -0.5_f64.sqrt(), 0.5_f64.sqrt()],
                base,
                Some([x, [0.0, 0.0, 1.0]]),
                [0.0, 0.0],
                5.0,
            )
            .unwrap(),
            5.0 * std::f64::consts::SQRT_2,
        );
        close(
            corner_standoff(
                [0.0, -(3.0_f64.sqrt()) / 2.0, 0.5],
                base,
                None,
                [-4.0, -4.0],
                5.0,
            )
            .unwrap(),
            18.0,
        );
        assert_eq!(
            corner_standoff([0.0, -1.0, 0.0], base, None, [0.0, 0.0], 5.0),
            None,
            "no angle to look into"
        );
        let run = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        assert_eq!(
            off_corner(
                off_corner(run, [0.0, 0.0, 1.0], 3.0, false),
                [0.0, 0.0, 1.0],
                3.0,
                true
            ),
            run
        );
    }

    /// A tapered run: `air` does not halve the corner. With |`air` · n| 0.795768 off the base and
    /// 0.766811 off the rising face, `reach` 1 and gaps 0 and 0.1, the base alone asks 1.256648,
    /// which leaves the rising face only 0.963611 away; the standoff is the rising face's 1 /
    /// 0.766811, so the moved run lies at least `reach` off both.
    #[test]
    fn a_tapered_run_s_standoff_clears_both_faces() {
        let (q, t) = (0.795768_f64, 0.766811_f64);
        let p = (1.0 - q * q).sqrt();
        let air = [0.0, -p, q];
        // the rising face's normal: t along air, the rest along x; the plane through u and v
        let w = (1.0 - t * t).sqrt();
        let (u, v) = ([0.0, q, p], [t, w * p, -w * q]);
        let base = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let gap = [0.0, 0.1];
        close(corner_standoff(air, base, None, gap, 1.0).unwrap(), 1.0 / q);
        let d = corner_standoff(air, base, Some([u, v]), gap, 1.0).unwrap();
        close(d, 1.0 / t);
        assert!(
            d * q + gap[0].min(gap[1]) >= 1.0 - 1e-9 && d * t >= 1.0 - 1e-9,
            "{d}"
        );
    }
}
