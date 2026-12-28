//! Which part of a run another one lies beside: the turns of an arc other arcs about the same axis share with it (two
//! rolled plates end to end, one of them reaching farther round than the other), and the nearest place along a path.

use core::f64::consts::TAU;

use cad_values::Vec3;

use crate::about_line::{same_line, Swing};
use crate::path::PathSpan;
use crate::vec_geom::Vec3Geom;

/// The turns `[from, to]` of the arc `one`, counted from its start, that one or more of the arcs `others` about the
/// same axis run beside, in order; those that meet within `slack` (mm on `one`) as one, those no longer than it
/// left out. `None` where one of them is no arc, or its axis lies farther than `slack` from `one`'s.
#[must_use]
pub fn turns_beside(one: &PathSpan, others: &[PathSpan], slack: f64) -> Option<Vec<[f64; 2]>> {
    let (start, center, axis, angle) = turning(one)?;
    let radius = (start - center).len();
    if !(radius > slack && slack > 0.0) {
        return None;
    }
    let slack_turn = slack / radius;
    let mut turns: Vec<[f64; 2]> = Vec::new();
    for other in others {
        let (from, at, about, turn) = turning(other)?;
        if !same_line((at, about), (center, axis), slack_turn, slack) {
            return None;
        }
        let begins = Swing::between(axis, start - center, from - at)?
            .angle
            .rem_euclid(TAU);
        let (lo, hi) = if axis.dot(about) > 0.0 {
            (begins, begins + turn)
        } else {
            (begins - turn, begins)
        };
        // (it may run on over the start of `one`)
        for round in [-TAU, 0.0, TAU] {
            let (from, to) = ((lo + round).max(0.0), (hi + round).min(angle));
            if to > from {
                turns.push([from, to]);
            }
        }
    }
    turns.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let mut out: Vec<[f64; 2]> = Vec::new();
    for [from, to] in turns {
        match out.last_mut() {
            Some(last) if from <= last[1] + slack_turn => last[1] = last[1].max(to),
            _ => out.push([from, to]),
        }
    }
    out.retain(|[from, to]| to - from > slack_turn);
    Some(out)
}

/// How far along `path`, lines and arcs one after another, its nearest place to `p` lies (mm from its start). `None`
/// for a path with any other piece in it, and for one with none.
#[must_use]
pub fn nearest_along(path: &[PathSpan], p: Vec3) -> Option<f64> {
    let mut gone = 0.0;
    let mut best: Option<(f64, f64)> = None;
    for span in path {
        let part = if let PathSpan::Line { a, b } = *span {
            ((p - a).dot(b - a) / (b - a).dot(b - a)).clamp(0.0, 1.0)
        } else {
            let (a, center, axis, turn) = turning(span)?;
            // (a place on the axis is as far from all of the arc)
            let on = Swing::between(axis, a - center, p - center)
                .map_or(0.0, |swing| swing.angle.rem_euclid(TAU));
            if on <= turn {
                on / turn
            } else if on - turn < TAU - on {
                1.0
            } else {
                0.0
            }
        };
        let off = (span.along(part)?.0 - p).len();
        let long = span.length()?;
        if best.is_none_or(|(least, _)| off < least) {
            best = Some((off, gone + part * long));
        }
        gone += long;
    }
    best.map(|(_, at)| at)
}

/// The start of an arc, its centre, the unit axis it turns about by a positive angle, and that angle, a whole turn
/// at most.
fn turning(span: &PathSpan) -> Option<(Vec3, Vec3, Vec3, f64)> {
    let PathSpan::Arc {
        a,
        center,
        axis,
        angle,
    } = *span
    else {
        return None;
    };
    let axis = axis.normalized()?;
    let axis = if angle < 0.0 { -axis } else { axis };
    angle
        .is_finite()
        .then_some((a, center, axis, angle.abs().min(TAU)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det::DetMath;

    /// An arc of `radius` about the z axis at height `z`, from `from` degrees, `turn` degrees on (back about -z).
    fn arc(radius: f64, z: f64, from: f64, turn: f64) -> PathSpan {
        let start = from.to_radians();
        PathSpan::Arc {
            a: Vec3::new(radius * start.det_cos(), radius * start.det_sin(), z),
            center: Vec3::new(0.0, 0.0, z),
            axis: Vec3::new(0.0, 0.0, if turn < 0.0 { -1.0 } else { 1.0 }),
            angle: turn.abs().to_radians(),
        }
    }

    /// 10 along x, then a quarter turn to the left of radius 10 about (10, 10): 25.708 long. Beside the line; at 45
    /// degrees outside the turn, 10 + 7.854; past both ends; and run the other way.
    #[test]
    fn the_nearest_place_along_a_path_is_told_by_its_length() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let line = PathSpan::Line {
            a: at(0.0, 0.0),
            b: at(10.0, 0.0),
        };
        let turn = PathSpan::Arc {
            a: at(10.0, 0.0),
            center: at(10.0, 10.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: TAU / 4.0,
        };
        let path = [line, turn];
        let back = [turn.reversed(), line.reversed()];
        let long = 10.0 + TAU / 4.0 * 10.0;
        for (p, want) in [
            (at(4.0, 3.0), 4.0),
            (at(20.0, 0.0), 10.0 + TAU / 8.0 * 10.0),
            (at(-5.0, 1.0), 0.0),
            (at(21.0, 14.0), long),
        ] {
            let got = nearest_along(&path, p).unwrap();
            assert!((got - want).abs() < 1e-9, "{p:?}: {got}, not {want}");
            let got = nearest_along(&back, p).unwrap();
            assert!((got - (long - want)).abs() < 1e-9, "back, {p:?}: {got}");
        }
        assert!(nearest_along(&[], at(0.0, 0.0)).is_none());
    }

    #[test]
    fn arcs_run_beside_each_other_over_the_turns_they_share() {
        // from 45 to 135 degrees
        let one = arc(32.0, 0.0, 45.0, 90.0);
        let cases = [
            (
                "the same",
                vec![arc(30.0, 5.0, 45.0, 90.0)],
                vec![[0.0, 90.0]],
            ),
            (
                "one that starts later and runs on",
                vec![arc(32.0, 5.0, 60.0, 100.0)],
                vec![[15.0, 90.0]],
            ),
            (
                "the other way round",
                vec![arc(32.0, 5.0, 160.0, -100.0)],
                vec![[15.0, 90.0]],
            ),
            (
                "over its start",
                vec![arc(32.0, 5.0, 350.0, 80.0)],
                vec![[0.0, 25.0]],
            ),
            (
                "in two halves",
                vec![arc(32.0, 5.0, 100.0, 60.0), arc(32.0, 5.0, 60.0, 40.0)],
                vec![[15.0, 90.0]],
            ),
            (
                "a whole turn from the middle of it",
                vec![arc(32.0, 5.0, 90.0, 360.0)],
                vec![[0.0, 90.0]],
            ),
            (
                "at both its ends",
                vec![arc(32.0, 5.0, 120.0, 300.0)],
                vec![[0.0, 15.0], [75.0, 90.0]],
            ),
            ("none", vec![arc(32.0, 5.0, 180.0, 60.0)], vec![]),
        ];
        for (what, others, want) in cases {
            let got = turns_beside(&one, &others, 0.01).unwrap();
            assert_eq!(got.len(), want.len(), "{what}: {got:?}");
            for (got, want) in got.iter().flatten().zip(want.iter().flatten()) {
                assert!(
                    (got.to_degrees() - want).abs() < 1e-9,
                    "{what}: {got} not {want}"
                );
            }
        }
        let line = PathSpan::Line {
            a: Vec3::ZERO,
            b: Vec3::new(1.0, 0.0, 0.0),
        };
        assert!(turns_beside(&one, &[line], 0.01).is_none(), "a line");
        let PathSpan::Arc {
            a,
            center,
            axis,
            angle,
        } = one
        else {
            unreachable!()
        };
        let aside = Vec3::new(1.0, 0.0, 0.0);
        let off = PathSpan::Arc {
            a: a + aside,
            center: center + aside,
            axis,
            angle,
        };
        assert!(
            turns_beside(&one, &[off], 0.01).is_none(),
            "about another axis"
        );
    }
}
