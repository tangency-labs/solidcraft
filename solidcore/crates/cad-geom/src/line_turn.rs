//! How two straight runs that follow one another meet: where they cross, or the arc that rounds
//! their corner. On plain numbers.

use crate::det;
use crate::vector::{add, cross, dot, length, length_squared, scaled, sub, unit};

type P3 = [f64; 3];

/// The sine squared of the angle between two runs under which they are one line, or lie side by side.
const PARALLEL: f64 = 1e-12;

/// What joins two runs, from [`line_turn`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineTurn {
    /// The point both lines run through: at both ends, or before them where the runs overshoot.
    Meet(P3),
    /// The arc from the first run's end to the second's start, along both: round the unit `axis`
    /// through `center` by `angle`.
    Arc {
        /// A point on the axis, in the plane of the arc.
        center: P3,
        /// The unit axis it turns about (right-hand rule).
        axis: P3,
        /// Its radius.
        radius: f64,
        /// How far it turns, in radians: more than 0, less than half a turn.
        angle: f64,
    },
}

/// What joins the run that ends at `end` along the unit `way` to the one that starts at `start`
/// along the unit `on`, to within `tol`. `None` where they are parallel or lie in no one plane, or
/// where they stop short of each other with no one arc along both.
#[must_use]
pub fn line_turn([end, way]: [P3; 2], [start, on]: [P3; 2], tol: f64) -> Option<LineTurn> {
    let (turn, cos) = (cross(way, on), dot(way, on));
    let square = length_squared(turn);
    if square <= PARALLEL {
        return None;
    }
    // how far the crossing lies past the first run's end, and before the second's start
    let between = sub(start, end);
    let past = (dot(between, way) - cos * dot(between, on)) / square;
    let before = (dot(between, on) - cos * dot(between, way)) / square;
    let crossing = add(scaled(way, past), scaled(on, before));
    if length(sub(between, crossing)) > tol {
        return None;
    }
    if past <= tol && before <= tol {
        return Some(LineTurn::Meet(add(end, scaled(way, past))));
    }
    if (past - before).abs() > tol {
        return None;
    }
    let (axis, sin) = (unit(turn)?, length(turn));
    // (the tangent's length is radius · tan(angle / 2))
    let radius = past * (1.0 + cos) / sin;
    Some(LineTurn::Arc {
        center: add(end, scaled(cross(axis, way), radius)),
        axis,
        radius,
        angle: det::atan2(sin, cos),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: P3 = [1.0, 0.0, 0.0];
    const Y: P3 = [0.0, 1.0, 0.0];

    fn near(a: P3, b: P3) -> bool {
        length(sub(a, b)) < 1e-12
    }

    /// Two runs that overshoot their corner (6, 0) by 4 and by 3, and two that end at it.
    #[test]
    fn runs_that_cross_meet_where_they_cross() {
        let corner = [6.0, 0.0, 0.0];
        for (p, q) in [([10.0, 0.0, 0.0], [6.0, -3.0, 0.0]), (corner, corner)] {
            let got = line_turn([p, X], [q, Y], 1e-6);
            assert!(
                matches!(got, Some(LineTurn::Meet(at)) if near(at, corner)),
                "{got:?}"
            );
        }
    }

    /// A corner at (6, 0) rounded with radius 4: from (2, 0) to (6, 4) about (2, 4), a quarter turn.
    /// A turn of 60 degrees at the origin, both ends 1 from it: radius 1 / tan 30 = 1.7320508.
    #[test]
    fn runs_that_stop_as_far_short_are_rounded() {
        let got = line_turn([[2.0, 0.0, 0.0], X], [[6.0, 4.0, 0.0], Y], 1e-6);
        let Some(LineTurn::Arc {
            center,
            axis,
            radius,
            angle,
        }) = got
        else {
            panic!("{got:?}")
        };
        assert!(near(center, [2.0, 4.0, 0.0]) && near(axis, [0.0, 0.0, 1.0]));
        assert!((radius - 4.0).abs() < 1e-12);
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);

        let u = [0.5, 0.866_025_403_784_438_6, 0.0];
        let got = line_turn([[-1.0, 0.0, 0.0], X], [u, u], 1e-6);
        assert!(
            matches!(got, Some(LineTurn::Arc { radius, angle, .. })
                if (radius - 1.732_050_807_568_877).abs() < 1e-12
                    && (angle - std::f64::consts::FRAC_PI_3).abs() < 1e-12),
            "{got:?}"
        );
    }

    /// Parallel runs, runs in two planes, and runs that stop 4 and 3 short of their corner.
    #[test]
    fn runs_with_no_one_corner_have_none() {
        let p = [2.0, 0.0, 0.0];
        for (q, u) in [
            ([6.0, 4.0, 0.0], X),
            ([6.0, 4.0, 1.0], Y),
            ([6.0, 3.0, 0.0], Y),
        ] {
            assert_eq!(line_turn([p, X], [q, u], 1e-6), None);
        }
    }
}
