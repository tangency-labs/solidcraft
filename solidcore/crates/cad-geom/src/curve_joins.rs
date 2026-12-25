//! Where curves meet end to end, and how one passes over into the other there: the turn between
//! their directions and the jump of the curvature vector, read from the curves' ends alone.

use crate::vector::{angle_between, length, scaled, sub};

/// An end of a curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveEnd {
    /// Where it is.
    pub at: [f64; 3],
    /// The unit direction in which the curve would run on past it.
    pub onward: [f64; 3],
    /// The curvature vector there: towards the centre of curvature, its length the curvature.
    pub curvature: [f64; 3],
}

impl CurveEnd {
    /// The end at `at`, from the curve's unit `tangent` along its parameter and its curvature
    /// vector there. `rising`: the parameter grows towards this end.
    #[must_use]
    pub fn new(at: [f64; 3], tangent: [f64; 3], curvature: [f64; 3], rising: bool) -> Self {
        Self {
            at,
            onward: if rising {
                tangent
            } else {
                scaled(tangent, -1.0)
            },
            curvature,
        }
    }
}

/// Where an end of one curve meets an end of another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// The first curve's end.
    pub at: [f64; 3],
    /// How far the second curve turns from the first running on, in degrees from 0 to 180; 0 is
    /// tangent.
    pub turn_deg: f64,
    /// The length of the difference between their curvature vectors there.
    pub curvature_jump: f64,
}

fn apart(a: &CurveEnd, b: &CurveEnd) -> f64 {
    length(sub(a.at, b.at))
}

/// The two `ends` of a curve when it is open, none when it closes: when they lie within
/// `tolerance` of each other and the curve runs further than that from its start between them.
/// `along` are points of the curve that tell; a curve as short as the tolerance stays open.
#[must_use]
pub fn open_ends(
    ends: Vec<CurveEnd>,
    along: impl IntoIterator<Item = [f64; 3]>,
    tolerance: f64,
) -> Vec<CurveEnd> {
    let closes = match ends.as_slice() {
        [start, end] => {
            apart(start, end) <= tolerance
                && along
                    .into_iter()
                    .any(|p| length(sub(p, start.at)) > tolerance)
        }
        _ => false,
    };
    if closes { Vec::new() } else { ends }
}

/// Where two different curves with the ends `a` and `b` meet, within `tolerance`. An end meets
/// only the end of the other curve that is nearest to it, and that has none nearer: a curve
/// shorter than the tolerance has both its ends within it.
#[must_use]
pub fn joins(a: &[CurveEnd], b: &[CurveEnd], tolerance: f64) -> Vec<Join> {
    let pairs = a.iter().flat_map(|x| b.iter().map(move |y| (x, y)));
    pairs
        .filter(|(x, y)| {
            let gap = apart(x, y);
            gap <= tolerance
                && !a.iter().any(|other| apart(other, y) < gap)
                && !b.iter().any(|other| apart(x, other) < gap)
        })
        .filter_map(|(x, y)| {
            Some(Join {
                at: x.at,
                turn_deg: angle_between(x.onward, scaled(y.onward, -1.0), 0.0)?.to_degrees(),
                curvature_jump: length(sub(x.curvature, y.curvature)),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: [f64; 3] = [1.0, 0.0, 0.0];
    const Y: [f64; 3] = [0.0, 1.0, 0.0];

    /// The ends of a line from `from` along the unit `direction` for `length`.
    fn line(from: [f64; 3], direction: [f64; 3], length: f64) -> Vec<CurveEnd> {
        let to = [0, 1, 2].map(|i| from[i] + direction[i] * length);
        vec![
            CurveEnd::new(from, direction, [0.0; 3], false),
            CurveEnd::new(to, direction, [0.0; 3], true),
        ]
    }

    /// Two curves over one another's ends: a line along x to (5, 0, 0), then the arc of radius 2
    /// about (5, 2, 0) that starts there along x and bends by 1/2 towards y. Drawn the other way
    /// round, the arc meets the line the same.
    #[test]
    fn a_tangent_arc_turns_nothing_and_jumps_by_its_curvature() {
        let bend = [0.0, 0.5, 0.0];
        let joint = |rising: bool| {
            let tangent = if rising { [-1.0, 0.0, 0.0] } else { X };
            CurveEnd::new([5.0, 0.0, 0.0], tangent, bend, rising)
        };
        for rising in [false, true] {
            let arc = [
                joint(rising),
                CurveEnd::new([7.0, 2.0, 0.0], Y, [-0.5, 0.0, 0.0], true),
            ];
            let met = joins(&line([0.0; 3], X, 5.0), &arc, 1e-3);
            let [join] = met.as_slice() else {
                panic!("{met:?}")
            };
            assert_eq!(
                (join.at, join.turn_deg, join.curvature_jump),
                ([5.0, 0.0, 0.0], 0.0, 0.5)
            );
        }
        // Bent the other way, two arcs of radius 2 differ by a full 1/mm.
        let other = [CurveEnd::new([5.0, 0.0, 0.0], X, [0.0, -0.5, 0.0], true)];
        assert_eq!(joins(&other, &[joint(false)], 1e-3)[0].curvature_jump, 1.0);
    }

    /// Two different curves between the same two points meet at both, whichever way either runs.
    #[test]
    fn curves_that_share_both_ends_meet_twice() {
        let there = line([0.0; 3], X, 5.0);
        let back = line([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 5.0);
        for other in [&there, &back] {
            let met = joins(&there, other, 1e-3);
            assert_eq!(met.len(), 2, "{met:?}");
            assert!(met.iter().all(|j| (j.turn_deg - 180.0).abs() < 1e-9));
        }
    }

    /// A line of 0.0005 mm is open, and square to one it starts on it meets that one once.
    #[test]
    fn a_curve_shorter_than_the_tolerance_is_open_and_meets_with_one_end() {
        let short = open_ends(line([5.0, 0.0, 0.0], Y, 5e-4), [[5.0, 2.5e-4, 0.0]], 1e-3);
        assert_eq!(short.len(), 2);
        let met = joins(&line([0.0; 3], X, 5.0), &short, 1e-3);
        assert_eq!(met.len(), 1, "{met:?}");
        assert!((met[0].turn_deg - 90.0).abs() < 1e-9 && met[0].at == [5.0, 0.0, 0.0]);
    }

    /// A circle through the origin comes back to it from 10 mm away.
    #[test]
    fn a_closed_curve_has_no_ends() {
        let end = |rising| CurveEnd::new([0.0; 3], Y, [0.2, 0.0, 0.0], rising);
        let ends = vec![end(false), end(true)];
        assert!(open_ends(ends, [[10.0, 0.0, 0.0]], 1e-3).is_empty());
    }
}
