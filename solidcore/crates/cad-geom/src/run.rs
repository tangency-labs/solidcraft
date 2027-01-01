//! Maths on a straight run between two points, such as a weld joint's: where a piece lies along
//! it, the piece between two fractions of it, the way across it, the points beside its middle, how
//! far an inside corner's run stands off its faces, and runs joined end to end. Points are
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

/// An inside corner's `run` moved up its rising face to `above` past the plane of the face it lies
/// over, and `inside` into the part that rising face bounds: that part goes on past the face where
/// it holds the moved run. `gap` is the run's distance off the face at its two ends (negative into
/// it), `air` the way into the corner's open space, `base` and `rising` two directions in the plane
/// of each face. None for a run of no length, or a rising face that runs along the other.
#[must_use]
pub fn past_face(
    run: [[f64; 3]; 2],
    gap: [f64; 2],
    air: [f64; 3],
    base: [[f64; 3]; 2],
    rising: [[f64; 3]; 2],
    above: f64,
    inside: f64,
) -> Option<[[f64; 3]; 2]> {
    let n = normalized(cross(base[0], base[1]))?;
    let m = normalized(cross(rising[0], rising[1]))?;
    let up = normalized(cross(sub(run[1], run[0]), m))?;
    // the open space lies up the rising face and out of its part
    let up = times(up, if dot(up, air) < 0.0 { -1.0 } else { 1.0 });
    let into = times(m, if dot(m, air) < 0.0 { inside } else { -inside });
    let rise = dot(up, n).abs();
    if rise <= 1e-9 {
        return None;
    }
    let at = |p: [f64; 3], gap: f64| add(add(p, times(up, (above - gap) / rise)), into);
    Some([at(run[0], gap[0]), at(run[1], gap[1])])
}

/// The distance from `a` to `b`.
fn long(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(b, a);
    dot(d, d).sqrt()
}

/// Whether `run`, an edge `gap` off a face at its two ends, climbs off it by more than half its length (over
/// 30 degrees): no foot, unless nothing flatter starts at its low end.
#[must_use]
pub fn climbs([a, b]: [[f64; 3]; 2], [g, h]: [f64; 2]) -> bool {
    (h - g).abs() > 0.5 * long(a, b)
}

/// How far a point stands off the flat face with the two directions `base` in it, that `run` climbs off by
/// `gap` at its two ends (negative inside). None for a run that keeps its distance.
fn height_off(
    run: [[f64; 3]; 2],
    gap: [f64; 2],
    base: [[f64; 3]; 2],
) -> Option<impl Fn([f64; 3]) -> f64> {
    let n = normalized(cross(base[0], base[1]))?;
    let rise = dot(sub(run[1], run[0]), n);
    let up = if (rise > 0.0) == (gap[1] > gap[0]) {
        1.0
    } else {
        -1.0
    };
    (rise.abs() > 1e-9).then_some(move |p: [f64; 3]| gap[0] + up * dot(sub(p, run[0]), n))
}

/// The two ends of the edge drawn through `points`, where it is straight within `tol`.
fn straight(points: &[[f64; 3]], tol: f64) -> Option<[[f64; 3]; 2]> {
    let (&a, &b) = (points.first()?, points.last()?);
    let d = normalized(sub(b, a))?;
    points
        .iter()
        .all(|&p| {
            let off = cross(sub(p, a), d);
            dot(off, off).sqrt() <= tol
        })
        .then_some([a, b])
}

/// What an edge is that climbs off a face from the end of a foot ([`riser`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Riser {
    /// Its low end, where the foot ends too; past a radius between the two, the foot's end.
    pub low: [f64; 3],
    /// Whether the outline goes on from its high end away from the foot, along the face: the riser of a step
    /// up to a notch's top. Else it is the end of the part: a corner cut off, or the end of a bar lying nearly
    /// flat, whose outline goes on up or back over the foot.
    pub step: bool,
}

/// `run`, an edge `gap` off a flat face at its two ends, as the riser it is in the `outline` of its own face
/// (each edge's points in order): it [`climbs`], and an edge that does not starts at its low end, a radius in the
/// corner between them passed over at either end. `base` is two directions in the face it climbs off. None for an
/// edge that is a foot itself, such as one of a bar cut square and leaning 45 degrees.
#[must_use]
pub fn riser(
    run: [[f64; 3]; 2],
    gap: [f64; 2],
    base: [[f64; 3]; 2],
    outline: &[Vec<[f64; 3]>],
    tol: f64,
) -> Option<Riser> {
    if !climbs(run, gap) {
        return None;
    }
    let height = height_off(run, gap, base)?;
    let [run_low, high] = if gap[0] <= gap[1] {
        run
    } else {
        [run[1], run[0]]
    };
    // the flatter edge going on from one end of the run, past the curved ones between them: where it starts, and the
    // way it goes there
    let flat_from = |from: [f64; 3], other: [f64; 3]| {
        let (mut at, mut passed) = (from, Vec::<usize>::new());
        loop {
            let (k, to, flat) = outline.iter().enumerate().find_map(|(k, points)| {
                let (&a, &b) = (points.first()?, points.last()?);
                let to = if long(a, at) <= tol {
                    b
                } else if long(b, at) <= tol {
                    a
                } else {
                    return None;
                };
                (long(to, other) > tol && !passed.contains(&k))
                    .then(|| (k, to, straight(points, tol).is_some()))
            })?;
            if flat {
                return (!climbs([at, to], [height(at), height(to)])).then(|| (at, sub(to, at)));
            }
            passed.push(k);
            at = to;
        }
    };
    let (low, foot) = flat_from(run_low, high)?;
    let step = flat_from(high, run_low).is_some_and(|(_, next)| dot(next, foot) < 0.0);
    Some(Riser { low, step })
}

/// Which of `feet` (each a run and its gap) starts or ends at `low` and does not climb.
#[must_use]
pub fn foot_at(feet: &[([[f64; 3]; 2], [f64; 2])], low: [f64; 3], tol: f64) -> Option<usize> {
    feet.iter()
        .position(|&(foot, off)| !climbs(foot, off) && foot.iter().any(|&p| long(p, low) <= tol))
}

/// A run's two ends, its gap at each, and the crossing at the riser's end ([`foot_out_of_face`]).
type FootOutOfFace = ([[f64; 3]; 2], [f64; 2], [f64; 3]);

/// The foot `foot` (its `off` at its two ends) of a part standing in a flat face, as far as the part really comes
/// out of that face beside `run`, the [`riser`] at the foot's end (`gap`, `base` and `outline` as there): the foot
/// carried on under a corner cut off, or cut back to where a bar lying nearly flat leaves the face. Moved square to
/// itself onto the face, its ends then lie where the outline crosses it. With the run and its gap: the crossing at
/// the riser's end. None where the riser starts at the face or over it, or a curved edge crosses it.
#[must_use]
pub fn foot_out_of_face(
    (foot, off): ([[f64; 3]; 2], [f64; 2]),
    (run, gap): ([[f64; 3]; 2], [f64; 2]),
    base: [[f64; 3]; 2],
    outline: &[Vec<[f64; 3]>],
    tol: f64,
) -> Option<FootOutOfFace> {
    if gap[0].min(gap[1]) >= -tol {
        return None;
    }
    let height = height_off(run, gap, base)?;
    let low = if gap[0] <= gap[1] { run[0] } else { run[1] };
    let turned = long(foot[1], low) < long(foot[0], low);
    let ([start, end], [from, to]) = if turned {
        ([foot[1], foot[0]], [off[1], off[0]])
    } else {
        (foot, off)
    };
    let len = long(start, end);
    let way = normalized(sub(end, start))?;
    // where the outline crosses the face, and how far along the foot that is
    let mut crossed: Vec<(f64, [f64; 3])> = Vec::new();
    for points in outline {
        let ends = straight(points, tol);
        for (&a, &b) in points.iter().zip(points.iter().skip(1)) {
            let (p, q) = (height(a), height(b));
            if (p < 0.0) != (q < 0.0) {
                ends?;
                let c = lerp(a, b, p / (p - q));
                crossed.push((dot(sub(c, start), way), c));
            }
        }
    }
    crossed.sort_by(|a, b| a.0.total_cmp(&b.0));
    if !crossed.len().is_multiple_of(2) {
        return None;
    }
    let shared = |s: f64, e: f64| e.min(len) - s.max(0.0);
    let (s, e, at) = crossed
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[(s, at), (e, _)]| (*s, *e, *at))
        .max_by(|a, b| shared(a.0, a.1).total_cmp(&shared(b.0, b.1)))
        .filter(|&(s, e, _)| shared(s, e) > tol)?;
    let e = e.min(len);
    let on = |t: f64| (add(start, times(way, t)), from + (to - from) * t / len);
    let ((p, g), (q, h)) = (on(s), on(e));
    Some(if turned {
        ([q, p], [h, g], at)
    } else {
        ([p, q], [g, h], at)
    })
}

/// The unit direction across `run`, square to it and to `air`; None when the run has no
/// length or runs along `air`.
#[must_use]
pub fn across(run: [[f64; 3]; 2], air: [f64; 3]) -> Option<[f64; 3]> {
    normalized(cross(sub(run[1], run[0]), air))
}

/// Whether the run `other` lies beside `run` inside its overlap: along more than `tol` of it, and
/// no farther across it (square to `run` and to `air`) than the parts reach into each other there
/// (`gap`, the run's gap at its two ends, negative where they overlap). False for a run whose
/// parts do not overlap at both its ends.
#[must_use]
pub fn in_overlap(
    run: [[f64; 3]; 2],
    gap: [f64; 2],
    air: [f64; 3],
    other: [[f64; 3]; 2],
    tol: f64,
) -> bool {
    let way = sub(run[1], run[0]);
    let (Some(along), Some(side)) = (normalized(way), across(run, air)) else {
        return false;
    };
    let depth = (-gap[0]).min(-gap[1]);
    let [s, e] = other.map(|p| dot(sub(p, run[0]), along));
    let shared = s.max(e).min(dot(way, along)) - s.min(e).max(0.0);
    depth > tol
        && shared > tol
        && other
            .iter()
            .all(|&p| dot(sub(p, run[0]), side).abs() <= depth + tol)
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

    fn close(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-9, "{got} against {want}");
    }

    /// Two sheets 2 thick at y 58 to 60 and 60 to 62: the run along the far edge y 58 overlaps 4,
    /// and the joint at y 60 lies in it, also where only a piece of it does. A run past its end,
    /// one 5 off, one square to it, and one beside a run that only touches do not.
    #[test]
    fn a_run_between_two_far_edges_lies_in_their_overlap() {
        let run = |x: [f64; 2], y: f64| [[x[0], y, 12.0], [x[1], y, 12.0]];
        let far = run([0.0, 100.0], 58.0);
        let inside = |gap: f64, other| in_overlap(far, [gap; 2], [0.0, 0.0, 1.0], other, 1e-6);
        assert!(inside(-4.0, run([0.0, 100.0], 60.0)));
        assert!(inside(-4.0, run([90.0, 30.0], 60.0)));
        assert!(!inside(-4.0, run([100.0, 200.0], 60.0)));
        assert!(!inside(-4.0, run([0.0, 100.0], 63.0)));
        assert!(!inside(-4.0, [[0.0, 58.0, 12.0], [0.0, 60.0, 12.0]]));
        assert!(!inside(0.0, run([0.0, 100.0], 58.0)));
        // a tab 3 thick pressed 0.3 into its slot: its other side is a joint of its own
        assert!(!inside(-0.3, run([0.0, 100.0], 61.0)));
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

    /// A plate's foot edge 2 deep in the face z = 0, its side the plane y = 0, the open space at
    /// y < 0: 0.2 past the face and 0.1 into the plate is (x, 0.1, 0.2). Leaning 60° to the face,
    /// its side goes 2.2 / tan 60° along while it rises 2.2.
    #[test]
    fn a_sunk_run_moved_past_its_face_lies_in_the_rising_part() {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let base = [x, y];
        let run = [[0.0, 0.0, -2.0], [10.0, 0.0, -2.0]];
        let moved =
            |air, side, inside| past_face(run, [-2.0; 2], air, base, [x, side], 0.2, inside);
        let half = 0.5_f64.sqrt();
        let square = [0.0, -half, half];
        let [p, q] = moved(square, [0.0, 0.0, 1.0], 0.1).unwrap();
        for (got, along) in [(p, 0.0), (q, 10.0)] {
            close(got[0], along);
            close(got[1], 0.1);
            close(got[2], 0.2);
        }
        let (c, s) = (0.5, 0.75_f64.sqrt());
        for q in moved([0.0, -c, s], [0.0, c, s], 0.0).unwrap() {
            close(q[1], 2.2 * c / s);
            close(q[2], 0.2);
        }
        let along = moved(square, y, 0.1);
        assert_eq!(along, None, "a rising face along the other never leaves it");
    }

    /// The edges of the closed outline through `points`, each its two ends.
    fn edges(points: &[[f64; 3]]) -> Vec<Vec<[f64; 3]>> {
        let next = points.iter().cycle().skip(1);
        points.iter().zip(next).map(|(&a, &b)| vec![a, b]).collect()
    }

    /// Two directions in the face z = 0.
    const FLOOR: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];

    /// A step 0.5 high at x 80 between a foot 1.4 off and the notch's top 1.9 off, in a web that leans along
    /// itself: the riser is one, whichever way it is read, and a step; a foot as steep with none below it is not.
    #[test]
    fn a_riser_climbs_from_a_foot() {
        let riser_at = [[80.0, 0.0, 1.4], [79.99, 0.0, 1.9]];
        let web = edges(&[
            riser_at[0],
            [120.0, 0.0, 2.1],
            [120.0, 0.0, 50.0],
            [40.0, 0.0, 50.0],
            [40.0, 0.0, 1.2],
            riser_at[1],
        ]);
        let step = Some(Riser {
            low: riser_at[0],
            step: true,
        });
        assert_eq!(riser(riser_at, [1.4, 1.9], FLOOR, &web, 1e-6), step);
        let back = [riser_at[1], riser_at[0]];
        assert_eq!(riser(back, [1.9, 1.4], FLOOR, &web, 1e-6), step);
        let foot = [riser_at[0], [120.0, 0.0, 2.1]];
        assert_eq!(riser(foot, [1.4, 2.1], FLOOR, &web, 1e-6), None);
        let feet = [(riser_at, [1.4, 1.9]), (foot, [1.4, 2.1])];
        assert_eq!(foot_at(&feet, riser_at[0], 1e-6), Some(1));
        assert_eq!(foot_at(&feet, riser_at[1], 1e-6), None);
        // cut square and leaning 45 degrees: 7.1 up along 10, its long edge as steep at the same corner
        let bar = edges(&[
            [0.0, 0.0, -7.1],
            [7.1, 0.0, 0.0],
            [-42.9, 0.0, 50.0],
            [-50.0, 0.0, 42.9],
        ]);
        let square = [[0.0, 0.0, -7.1], [7.1, 0.0, 0.0]];
        assert_eq!(riser(square, [-7.1, 0.0], FLOOR, &bar, 1e-6), None);
    }

    /// The step 0.5 high at x 80, with a radius of 0.1 in both its corners, a quarter circle each: between them the riser
    /// runs from 1.5 to 1.8 off the face, and the foot ends at x 80.1. The way between a quarter's ends is 0.0293 off it.
    #[test]
    fn a_riser_is_one_with_a_radius_in_its_corners() {
        let at = |x: f64, z: f64| [x, 0.0, z];
        let foot = [at(80.1, 1.4), at(120.0, 1.4)];
        let riser_at = [at(80.0, 1.5), at(80.0, 1.8)];
        let web = [
            foot.to_vec(),
            vec![foot[1], at(120.0, 50.0)],
            vec![at(120.0, 50.0), at(40.0, 50.0)],
            vec![at(40.0, 50.0), at(40.0, 1.9)],
            vec![at(40.0, 1.9), at(79.9, 1.9)],
            vec![at(79.9, 1.9), at(79.9707, 1.8707), riser_at[1]],
            vec![riser_at[1], riser_at[0]],
            vec![riser_at[0], at(80.0293, 1.4293), foot[0]],
        ];
        let step = Some(Riser {
            low: foot[0],
            step: true,
        });
        assert_eq!(riser(riser_at, [1.5, 1.8], FLOOR, &web, 1e-6), step);
        let back = [riser_at[1], riser_at[0]];
        assert_eq!(riser(back, [1.8, 1.5], FLOOR, &web, 1e-6), step);
        assert_eq!(foot_at(&[(foot, [1.4; 2])], foot[0], 1e-6), Some(0));
        // the foot itself is none, nor the end of the web, up from the foot's other end
        assert_eq!(riser(foot, [1.4; 2], FLOOR, &web, 1e-6), None);
        let end = riser([foot[1], at(120.0, 50.0)], [1.4, 50.0], FLOOR, &web, 1e-6);
        assert!(end.is_some_and(|end| !end.step && end.low == foot[1]));
    }

    /// A web from x 0 to 120, its corner cut off 5 x 5, sunk 6: the cut lies whole under the face (z -6 to -1), the
    /// web leaves the face from x 0 on. Sunk 3, the cut crosses the face at x 2.
    #[test]
    fn a_foot_goes_on_under_a_corner_cut_off_below_the_face() {
        for (deep, from) in [(6.0, 0.0), (3.0, 2.0)] {
            let cut = [[5.0, 0.0, -deep], [0.0, 0.0, 5.0 - deep]];
            let end = [120.0, 0.0, -deep];
            let web = edges(&[cut[0], end, [120.0, 0.0, 50.0], [0.0, 0.0, 50.0], cut[1]]);
            let gap = [-deep, 5.0 - deep];
            let found = riser(cut, gap, FLOOR, &web, 1e-6).unwrap();
            assert_eq!((found.low, found.step), (cut[0], false));
            let foot = ([end, cut[0]], [-deep; 2]);
            let (run, off, at) = foot_out_of_face(foot, (cut, gap), FLOOR, &web, 1e-6).unwrap();
            for (got, want) in [
                (run[0], end),
                (run[1], [from, 0.0, -deep]),
                (at, [from, 0.0, 0.0]),
            ] {
                (0..3).for_each(|k| close(got[k], want[k]));
            }
            for g in off {
                close(g, -deep);
            }
        }
        // touching, the part over the face has no foot to give
        let cut = [[5.0, 0.0, 0.0], [0.0, 0.0, 5.0]];
        let web = edges(&[
            cut[0],
            [120.0, 0.0, 0.0],
            [120.0, 0.0, 50.0],
            [0.0, 0.0, 50.0],
            cut[1],
        ]);
        let foot = ([cut[0], [120.0, 0.0, 0.0]], [0.0; 2]);
        assert_eq!(
            foot_out_of_face(foot, (cut, [0.0, 5.0]), FLOOR, &web, 1e-6),
            None
        );
    }

    /// A bar 10 thick and 40 long, cut square, lying 20 degrees off the face with its heel 12 under it. Its end
    /// tops at 10 cos 20 - 12 = -2.603, so its upper side leaves the face 2.603 / sin 20 = 7.611 along the bar and
    /// its underside 12 / sin 20 = 35.086 along: 27.475 = 10 / tan 20 between them.
    #[test]
    fn a_bar_lying_nearly_flat_leaves_the_face_between_its_two_sides() {
        let (s, c) = (det::sin(20f64.to_radians()), det::cos(20f64.to_radians()));
        let at = |along: f64, up: f64| [along * c - up * s, 0.0, along * s + up * c - 12.0];
        let bar = edges(&[at(0.0, 0.0), at(40.0, 0.0), at(40.0, 10.0), at(0.0, 10.0)]);
        let end = [at(0.0, 0.0), at(0.0, 10.0)];
        let gap = [-12.0, 10.0 * c - 12.0];
        let found = riser(end, gap, FLOOR, &bar, 1e-6).unwrap();
        assert!(!found.step);
        let foot = ([at(0.0, 0.0), at(40.0, 0.0)], [-12.0, 40.0 * s - 12.0]);
        let (run, off, _) = foot_out_of_face(foot, (end, gap), FLOOR, &bar, 1e-6).unwrap();
        close(long(run[0], run[1]), 10.0 * c / s);
        // (its upper side leaves the face 10 cos 20 = 9.397 over the line of the underside)
        close(off[0], -10.0 * c);
        close(off[1], 0.0);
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
