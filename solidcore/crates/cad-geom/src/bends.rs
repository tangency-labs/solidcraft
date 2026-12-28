//! The flats and the bends of a line read in points, such as the line round the foot of a rounded
//! box section: where along it each starts and ends. Points are `[x, y, z]`.

use crate::det;
use crate::vector::{cross, dot, length, length_and_unit, sub};

/// A flat or a bend of a line ([`flats_and_bends`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// Where it starts and where it ends along the line. The one that runs over a closed line's
    /// start starts before it, under 0.
    pub span: [f64; 2],
    /// Whether it is a bend.
    pub bend: bool,
}

/// The turn at a point (radians) up to which it is the points' own rounding: an arc read in 256
/// steps turns that little a step only where all of it turns under a sixth of a degree.
const STRAIGHT: f64 = 1e-5;

/// Two bends' turns a length are alike from this share on: a flat beside a bend turns there at most
/// two thirds as much, unless it is shorter than a quarter of the bend's step.
const ALIKE: f64 = 0.8;

/// The line from one point to the next.
struct Step {
    span: [f64; 2],
    way: [f64; 3],
    long: f64,
}

/// How the line turns from one step into the next: about `axis` (not a unit), by
/// `per` radians a length, `cosine` that of the whole turn.
struct Turn {
    axis: [f64; 3],
    cosine: f64,
    per: f64,
}

/// The flats and bends, in order, of the line through `points`, each with how far along the line it
/// is; `closed`: its last point is its first. A curve's points are read as steps that turn alike, a
/// straight run may be one step or many. The line turns a corner where the turn's cosine is under
/// `corner`, which ends a flat or a bend, as does a bend going the other way; two flats run on as
/// one up to the turn whose cosine is `runs_on`. A line without an end or a corner (a circle) is
/// one stretch.
///
/// shortcut: a free curve that goes over from one bend into the other has a hair of flat between
/// them; read its curvature from the curve when a part has one.
#[must_use]
pub fn flats_and_bends(
    points: &[(f64, [f64; 3])],
    closed: bool,
    corner: f64,
    runs_on: f64,
) -> Vec<Stretch> {
    let step = |pair: &[(f64, [f64; 3])]| {
        let [(from, p), (to, q)] = pair else {
            return None;
        };
        let (long, way) = length_and_unit(sub(*q, *p))?;
        Some(Step {
            span: [*from, *to],
            way,
            long,
        })
    };
    let steps: Vec<Step> = points.windows(2).filter_map(step).collect();
    let count = steps.len();
    // the step before step `k`, over a closed line's start
    let before = |k: usize| {
        k.checked_sub(1)
            .or_else(|| count.checked_sub(1).filter(|_| closed && count > 1))
    };
    // the turn at each step's start; none at an open line's
    let turn = |k: usize| {
        let (a, b) = (steps.get(before(k)?)?, steps.get(k)?);
        let axis = cross(a.way, b.way);
        let cosine = dot(a.way, b.way);
        let angle = det::atan2(length(axis), cosine);
        let per = if angle <= STRAIGHT {
            0.0
        } else {
            2.0 * angle / (a.long + b.long)
        };
        Some(Turn { axis, cosine, per })
    };
    let turns: Vec<Option<Turn>> = (0..count).map(turn).collect();
    let around = |k: usize| if closed && k >= count { k - count } else { k };
    // how much the line turns a length at step `k`'s start, where it turns no corner there
    let per = |k: Option<usize>| {
        let turn = turns.get(around(k?))?.as_ref()?;
        (turn.cosine >= corner && turn.per > 0.0).then_some(turn)
    };
    // the axis step `k` bends about: at one of its ends the line turns as it does one step on
    let bend = |k: usize| -> Option<[f64; 3]> {
        let own = steps.get(k)?;
        let ends = [
            (Some(k), before(k), before(k)),
            (Some(k + 1), Some(k + 2), Some(around(k + 1))),
        ];
        ends.into_iter()
            .filter_map(|(end, on, beside)| {
                let (end, on, beside) = (per(end)?, per(on)?, steps.get(beside?)?);
                (own.long <= 2.0 * beside.long && end.per >= ALIKE * on.per).then_some(end)
            })
            .max_by(|a, b| a.per.total_cmp(&b.per))
            .map(|end| end.axis)
    };
    let bends: Vec<Option<[f64; 3]>> = (0..count).map(bend).collect();
    // whether a stretch starts at step `k`
    let starts = |k: &usize| {
        let Some(Some(turn)) = turns.get(*k) else {
            return true;
        };
        let kind = |k: Option<usize>| k.and_then(|k| bends.get(k).copied().flatten());
        turn.cosine < corner
            || match (kind(before(*k)), kind(Some(*k))) {
                (Some(a), Some(b)) => dot(a, b) < 0.0,
                (None, None) => turn.cosine < runs_on,
                _ => true,
            }
    };
    let starts: Vec<usize> = (0..count).filter(starts).collect();

    let end = steps.last().map_or(0.0, |s| s.span[1]);
    let place = |k: usize| steps.get(k).map_or(end, |s| s.span[0]);
    let is_bend = |k: usize| bends.get(k).is_some_and(Option::is_some);
    let (Some(&first), Some(&last)) = (starts.first(), starts.last()) else {
        let whole = Stretch {
            span: [0.0, end],
            bend: bends.iter().any(Option::is_some),
        };
        return if count == 0 { Vec::new() } else { vec![whole] };
    };
    let mut out = Vec::new();
    // over a closed line's start
    if first > 0 {
        out.push(Stretch {
            span: [place(last) - end, place(first)],
            bend: is_bend(last),
        });
    }
    let ends = starts.iter().skip(1).map(|&k| place(k));
    let ends = ends.chain((first == 0).then_some(end));
    out.extend(starts.iter().zip(ends).map(|(&k, to)| Stretch {
        span: [place(k), to],
        bend: is_bend(k),
    }));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // the cosines of 10 and 5 degrees
    const CORNER: f64 = 0.984_807_753;
    const RUNS_ON: f64 = 0.996_194_698;

    /// A flat walk in points: each piece `(how long, how far it turns in all, in how many steps)`,
    /// after a sharp turn of `corner`.
    fn walk(pieces: &[(f64, f64, u32)], corner: f64) -> Vec<(f64, [f64; 3])> {
        let (mut at, mut way, mut run) = ([0.0, 0.0, 0.0], 0.0_f64, 0.0);
        let mut points = vec![(run, at)];
        for &(long, turn, steps) in pieces {
            let n = f64::from(steps);
            let half = 0.5 * turn / n;
            // the chord of an arc's step, half its turn off the way at its start
            let chord = long / n
                * if turn == 0.0 {
                    1.0
                } else {
                    det::sin(half) / half
                };
            for _ in 0..steps {
                way += half;
                at = [
                    at[0] + chord * det::cos(way),
                    at[1] + chord * det::sin(way),
                    0.0,
                ];
                way += half;
                run += long / n;
                points.push((run, at));
            }
            way += corner;
        }
        points
    }

    fn is(got: &[Stretch], want: &[(f64, f64, bool)]) {
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (g, &(from, to, bend)) in got.iter().zip(want) {
            let near = (g.span[0] - from).abs() < 1e-9 && (g.span[1] - to).abs() < 1e-9;
            assert!(near && g.bend == bend, "{g:?}, not {from} to {to}");
        }
    }

    /// Round a box section of 20 mm flats and 12 mm bends, from the middle of a flat: 10, then
    /// 12 and 20 in turn, 128 round. The first runs from 10 before the start; read in one step or
    /// in many the flats are the same.
    #[test]
    fn a_rounded_box_has_four_flats_and_four_bends() {
        let quarter = std::f64::consts::FRAC_PI_2;
        for flat in [1, 9] {
            let (side, bend) = ((20.0, 0.0, flat), (12.0, quarter, 32));
            let half = (10.0, 0.0, flat);
            let points = walk(&[half, bend, side, bend, side, bend, side, bend, half], 0.0);
            let want = [
                (-10.0, 10.0, false),
                (10.0, 22.0, true),
                (22.0, 42.0, false),
                (42.0, 54.0, true),
                (54.0, 74.0, false),
                (74.0, 86.0, true),
                (86.0, 106.0, false),
                (106.0, 118.0, true),
            ];
            is(&flats_and_bends(&points, true, CORNER, RUNS_ON), &want);
        }
    }

    /// A square's sides run from corner to corner, a side in two edges being one; a circle is one
    /// bend, wherever it is started; an open L has its two legs.
    #[test]
    fn corners_part_flats_and_a_circle_is_one() {
        let quarter = std::f64::consts::FRAC_PI_2;
        let side = (30.0, 0.0, 1);
        let square = walk(&[side, side, side, side], quarter);
        let sides = [
            (0.0, 30.0, false),
            (30.0, 60.0, false),
            (60.0, 90.0, false),
            (90.0, 120.0, false),
        ];
        is(&flats_and_bends(&square, true, CORNER, RUNS_ON), &sides);
        let open = walk(&[side, side], quarter);
        is(&flats_and_bends(&open, false, CORNER, RUNS_ON), &sides[..2]);
        let edges = walk(&[(10.0, 0.0, 1), (20.0, 0.0, 1)], 0.0);
        is(
            &flats_and_bends(&edges, false, CORNER, RUNS_ON),
            &sides[..1],
        );
        let circle = walk(&[(50.0, 4.0 * quarter, 256)], 0.0);
        let round = flats_and_bends(&circle, true, CORNER, RUNS_ON);
        is(&round, &[(0.0, 50.0, true)]);
        assert!(flats_and_bends(&[], true, CORNER, RUNS_ON).is_empty());
    }

    /// A joggle: two bends that run into each other the other way round are two; two that go on the
    /// same way, one tighter, are one.
    #[test]
    fn bends_part_where_they_turn_the_other_way() {
        let joggle = walk(&[(8.0, 0.8, 32), (8.0, -0.8, 32), (40.0, 0.0, 1)], 0.0);
        let want = [(0.0, 8.0, true), (8.0, 16.0, true), (16.0, 56.0, false)];
        is(&flats_and_bends(&joggle, false, CORNER, RUNS_ON), &want);
        let spiral = walk(&[(8.0, 0.8, 32), (30.0, 0.8, 32)], 0.0);
        let one = flats_and_bends(&spiral, false, CORNER, RUNS_ON);
        is(&one, &[(0.0, 38.0, true)]);
    }
}
