//! A sheet's drawn arc between two lines as a bend: where the lines meet, the virtual sharp, and
//! why an arc cannot be one.

use cad_values::{Seg2, Vec2};

use crate::det::DetMath;
use crate::vec_geom::Vec2Geom;

/// Slack, in model units, for a sharp that lies at the end of a line.
const ENDS: f64 = 1e-9;

/// Why an arc stays a roll.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RollWhy {
    /// It is not between two lines.
    NotBetweenLines,
    /// It does not run on into the line on one side (or both): the caller refuses it.
    NotTangent,
    /// It turns no more than `smooth` radians: the sheet runs on across it.
    NearStraight,
    /// It turns half a turn or more: its lines never meet ahead.
    HalfTurn,
    /// The lines are parallel, or meet behind one of the arc's ends.
    NoSharp,
}

/// What an arc between two lines is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ArcBend {
    /// A bend at `sharp`, where the two lines, run on, meet.
    Bend {
        /// Where the two lines, run on, meet.
        sharp: Vec2,
    },
    /// A roll, for the reason given.
    Roll(RollWhy),
}

fn unit(a: Vec2, b: Vec2) -> Option<Vec2> {
    (b - a).normalized()
}

/// The angle between two unit directions, in `[0, π]`.
fn between(a: Vec2, b: Vec2) -> f64 {
    a.cross(b).abs().det_atan2(a.dot(b))
}

/// Whether `arc`, between the lines `before` and `after` of a chain, is a bend (`Bend`, at the
/// sharp the lines meet at) or a roll: the arc must run on into both lines to within `smooth`
/// radians, turn more than `smooth` and less than half a turn, and the lines must meet ahead of
/// `before`'s end and behind `after`'s start (a sharp behind a leg would reverse it).
pub fn arc_bend(before: &Seg2, arc: &Seg2, after: &Seg2, smooth: f64) -> ArcBend {
    let (
        Seg2::Line { a: a0, b: b0 },
        Seg2::Arc {
            radius,
            start,
            sweep,
            center: _,
        },
        Seg2::Line { a: a1, b: b1 },
    ) = (*before, *arc, *after)
    else {
        return ArcBend::Roll(RollWhy::NotBetweenLines);
    };
    let (Some(d0), Some(d1)) = (unit(a0, b0), unit(a1, b1)) else {
        return ArcBend::Roll(RollWhy::NotBetweenLines);
    };
    if !(radius.is_finite() && radius > 0.0 && sweep.is_finite() && start.is_finite()) {
        return ArcBend::Roll(RollWhy::NotBetweenLines);
    }
    let way = if sweep < 0.0 { -1.0 } else { 1.0 };
    let tangent_at = |angle: f64| {
        let (sin, cos) = angle.det_sin_cos();
        Vec2::new(-sin * way, cos * way)
    };
    let tangent = between(d0, tangent_at(start)) <= smooth
        && between(tangent_at(start + sweep), d1) <= smooth;
    if !tangent {
        return ArcBend::Roll(RollWhy::NotTangent);
    }
    // The lines' own turn counts too: tangent within `smooth` at each end can leave them nearly in line.
    if sweep.abs() <= smooth || between(d0, d1) <= smooth {
        return ArcBend::Roll(RollWhy::NearStraight);
    }
    if sweep.abs() >= std::f64::consts::PI {
        return ArcBend::Roll(RollWhy::HalfTurn);
    }
    let den = d0.cross(d1);
    if den.is_nan() || den.abs() <= 1e-9 {
        return ArcBend::Roll(RollWhy::NoSharp);
    }
    let ahead = (a1 - a0).cross(d1) / den;
    let sharp = a0 + d0 * ahead;
    let beyond_before = (sharp - b0).dot(d0) >= -ENDS;
    let behind_after = (a1 - sharp).dot(d1) >= -ENDS;
    if sharp.x.is_finite() && sharp.y.is_finite() && beyond_before && behind_after {
        ArcBend::Bend { sharp }
    } else {
        ArcBend::Roll(RollWhy::NoSharp)
    }
}

/// Whether the line from `a` to `b`, with its ends moved to `na` and `nb`, still runs the same
/// way: moving the ends of a line between two bends can reverse it.
pub fn line_keeps_its_way(a: Vec2, b: Vec2, na: Vec2, nb: Vec2) -> bool {
    (b - a).dot(nb - na) > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        }
    }

    #[test]
    fn a_quarter_turn_between_two_lines_is_a_bend_at_their_sharp() {
        let arc = Seg2::Arc {
            center: Vec2::new(30.0, 8.0),
            radius: 8.0,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let got = arc_bend(
            &line([0.0, 0.0], [30.0, 0.0]),
            &arc,
            &line([38.0, 8.0], [38.0, 28.0]),
            1e-6,
        );
        assert!(
            matches!(got, ArcBend::Bend { sharp } if (sharp.x - 38.0).abs() < 1e-9 && sharp.y.abs() < 1e-9),
            "{got:?}"
        );
    }

    #[test]
    fn a_sharp_behind_a_leg_leaves_the_arc_a_roll() {
        // A near-half turn whose lines meet far behind: the 9e-7 rad mismatch passes `smooth`.
        let pi = std::f64::consts::PI;
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 8.0),
            radius: 8.0,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: pi - 5e-7,
        };
        let d = pi + 4e-7;
        let got = arc_bend(
            &line([-30.0, 0.0], [0.0, 0.0]),
            &arc,
            &line([0.0, 16.0], [20.0 * d.det_cos(), 16.0 + 20.0 * d.det_sin()]),
            1e-6,
        );
        assert_eq!(got, ArcBend::Roll(RollWhy::NoSharp));
    }

    #[test]
    fn lines_that_turn_no_more_than_smooth_are_a_roll_whatever_the_arc_sweeps() {
        // R10000 through 1.6e-6 rad, each end 5e-7 rad off its line: the lines turn 6e-7 rad.
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 10000.0),
            radius: 10000.0,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: 1.6e-6,
        };
        let d = 1.1e-6_f64;
        let first = 5e-7_f64;
        // The second line starts where the arc ends.
        let end = (
            10000.0 * 1.6e-6_f64.det_sin(),
            10000.0 - 10000.0 * 1.6e-6_f64.det_cos(),
        );
        let got = arc_bend(
            &line(
                [-30.0 * first.det_cos(), -30.0 * first.det_sin()],
                [0.0, 0.0],
            ),
            &arc,
            &line(
                [end.0, end.1],
                [end.0 + 20.0 * d.det_cos(), end.1 + 20.0 * d.det_sin()],
            ),
            1e-6,
        );
        assert_eq!(got, ArcBend::Roll(RollWhy::NearStraight));
    }

    #[test]
    fn an_arc_that_turns_no_more_than_smooth_is_a_roll_for_that_reason() {
        let arc = Seg2::Arc {
            center: Vec2::new(30.0, 1000.0),
            radius: 1000.0,
            start: -std::f64::consts::FRAC_PI_2,
            sweep: 5e-7,
        };
        let got = arc_bend(
            &line([0.0, 0.0], [30.0, 0.0]),
            &arc,
            &line([30.0, 0.0], [60.0, 0.0]),
            1e-6,
        );
        assert_eq!(got, ArcBend::Roll(RollWhy::NearStraight));
    }
}
