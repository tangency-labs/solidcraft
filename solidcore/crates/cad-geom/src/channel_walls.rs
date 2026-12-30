//! The two walls of an open channel, seen end on: how deep each goes, how far apart they stand, whether they
//! come together on the way down, and where a wall is cut at a level. Each wall is a chain of lines and
//! arcs from the mouth down to its foot; `y` points up out of the channel, the left wall is at the lower
//! `x`.

use cad_values::{Seg2, Vec2, Vec3};

use crate::prelude::*;

/// The level (`y`) `wall` starts at and the one its foot lies at. `None` for a wall with no piece.
#[must_use]
pub fn levels(wall: &[Seg2]) -> Option<[f64; 2]> {
    Some([wall.first()?.start().y, wall.last()?.end().y])
}

/// How far the foot of `wall` lies below its start. `None` for a wall with no piece.
#[must_use]
pub fn depth(wall: &[Seg2]) -> Option<f64> {
    let [top, foot] = levels(wall)?;
    Some(top - foot)
}

/// How far the right wall stands past the left one along `x`, at the mouth and at the feet: negative
/// where they lie over each other. `None` for a wall with no piece.
#[must_use]
pub fn widths([left, right]: [&[Seg2]; 2]) -> Option<[f64; 2]> {
    Some([
        right.first()?.start().x - left.first()?.start().x,
        right.last()?.end().x - left.last()?.end().x,
    ])
}

/// Whether the walls come together by more than `tol` in a piece and in none part again by more than
/// that, from the mouth down: a V does, two upright walls or an X do not.
#[must_use]
pub fn narrows([left, right]: [&[Seg2]; 2], tol: f64) -> bool {
    let steps = |wall: &[Seg2], way: f64| -> Vec<f64> {
        wall.iter()
            .map(|s| way * (s.end().x - s.start().x))
            .collect()
    };
    let steps = [steps(left, 1.0), steps(right, -1.0)].concat();
    steps.iter().all(|step| *step >= -tol) && steps.iter().any(|step| *step > tol)
}

/// The point below the middle between `left` and `right`, two points at one level, by `share` of how
/// far apart they are.
#[must_use]
pub fn below_middle(left: Vec2, right: Vec2, share: f64) -> Vec2 {
    Vec2::new(
        (left.x + right.x) / 2.0,
        left.y - share * (right.x - left.x),
    )
}

/// The point at `level` of the line from `a` to `b`: the end nearer to that level where it does not
/// reach it, `a` where it runs level.
#[must_use]
pub fn at_level(a: Vec2, b: Vec2, level: f64) -> Vec2 {
    let level = level.max(a.y.min(b.y)).min(a.y.max(b.y));
    let k = (level - a.y) / (b.y - a.y);
    if k.is_finite() {
        Vec2::new(a.x + (b.x - a.x) * k, level)
    } else {
        a
    }
}

/// The first line of `wall` that runs down past both levels, `top` and `low`, within `tol`: its place
/// in the wall, and the part of it between them ([`at_level`]).
#[must_use]
pub fn spanning(wall: &[Seg2], [top, low]: [f64; 2], tol: f64) -> Option<(usize, Seg2)> {
    wall.iter().enumerate().find_map(|(i, s)| match *s {
        Seg2::Line { a, b } if a.y >= top - tol && b.y <= low + tol && a.y - b.y > tol => {
            let part = Seg2::Line {
                a: at_level(a, b, top),
                b: at_level(a, b, low),
            };
            Some((i, part))
        }
        _ => None,
    })
}

/// How far back from a sharp corner a channel round it still runs into the next one, for each unit it is
/// deep: the tangent of half the turn from the unit way `into` the corner to the unit way `out` of it. 0
/// where it runs straight on, without end where it turns back.
#[must_use]
pub fn corner_inset(into: Vec3, out: Vec3) -> f64 {
    let c = into.dot(out).clamp(-1.0, 1.0);
    ((1.0 - c) / (1.0 + c)).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::FRAC_PI_2;

    const TOL: f64 = 1e-9;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: a.into(),
            b: b.into(),
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < TOL
    }

    /// The left wall goes from (-7, 0) down a slope and 2 on to (-1, -10): 10 deep. The right one goes 6
    /// straight down from (7, 0), then a quarter circle of 6 about (1, -6) in to (1, -12): 12 deep. They
    /// stand 7 + 7 = 14 apart at the mouth and 1 + 1 = 2 at the feet.
    #[test]
    fn walls_are_measured_from_the_mouth_to_the_foot() {
        let left = [
            line([-7.0, 0.0], [-1.0, -8.0]),
            line([-1.0, -8.0], [-1.0, -10.0]),
        ];
        let round = Seg2::Arc {
            center: Vec2::new(1.0, -6.0),
            radius: 6.0,
            start: 0.0,
            sweep: -FRAC_PI_2,
        };
        let right = [line([7.0, 0.0], [7.0, -6.0]), round];
        assert_eq!(levels(&left), Some([0.0, -10.0]));
        assert!(close(depth(&left).unwrap(), 10.0) && close(depth(&right).unwrap(), 12.0));
        let [mouth, feet] = widths([&left, &right]).unwrap();
        assert!(close(mouth, 14.0) && close(feet, 2.0));
        assert!(levels(&[]).is_none() && depth(&[]).is_none() && widths([&left, &[]]).is_none());
    }

    /// A slope 6 in towards an upright wall comes together. Two upright walls never do, and a slope that
    /// goes 6 in and 6 out again parts again.
    #[test]
    fn only_walls_that_never_part_again_come_together() {
        let slope = line([-7.0, 0.0], [-1.0, -8.0]);
        let upright = [line([3.0, 0.0], [3.0, -8.0])];
        assert!(narrows([&[slope], &upright], TOL));
        let other = line([-7.0, 0.0], [-7.0, -8.0]);
        assert!(!narrows([&[other], &upright], TOL));
        let back = line([-1.0, -8.0], [-7.0, -16.0]);
        assert!(!narrows([&[slope, back], &upright], TOL));
    }

    /// (-3, 5) and (5, 5) are 8 apart about x = 1: a quarter of 8 below is y = 5 - 2 = 3.
    #[test]
    fn a_point_lies_below_the_middle_by_a_share_of_the_line() {
        let at = below_middle(Vec2::new(-3.0, 5.0), Vec2::new(5.0, 5.0), 0.25);
        assert_eq!(at, Vec2::new(1.0, 3.0));
    }

    /// From (10, 4) to (4, -8) a line goes 12 down and 6 back: at y = -2, half way, x = 7. Past an end it
    /// gives that end, and a level line its start.
    #[test]
    fn a_line_is_cut_at_a_level() {
        let (a, b) = (Vec2::new(10.0, 4.0), Vec2::new(4.0, -8.0));
        assert_eq!(at_level(a, b, -2.0), Vec2::new(7.0, -2.0));
        assert_eq!(at_level(b, a, -2.0), Vec2::new(7.0, -2.0));
        assert_eq!((at_level(a, b, 9.0), at_level(a, b, -9.0)), (a, b));
        assert_eq!(at_level(a, Vec2::new(0.0, 4.0), 4.0), a);
    }

    /// The same line, second in its wall, is the one that spans y = 4 to -2, from (10, 4) to (7, -2). No
    /// line of the wall reaches from y = 5 to -2.
    #[test]
    fn the_line_that_spans_two_levels_is_found_and_cut() {
        let above = line([12.0, 6.0], [10.0, 4.0]);
        let wall = [above, line([10.0, 4.0], [4.0, -8.0])];
        let part = line([10.0, 4.0], [7.0, -2.0]);
        assert_eq!(spanning(&wall, [4.0, -2.0], TOL), Some((1, part)));
        assert!(spanning(&wall, [5.0, -2.0], TOL).is_none());
    }

    /// The tangent of half a turn: 1 for a square corner, 1/√3 for a turn of 60 degrees, 0 straight on.
    #[test]
    fn a_channel_runs_on_past_a_corner_by_half_the_turn() {
        let turned = Vec3::new(0.5, 0.75_f64.sqrt(), 0.0);
        assert!(close(corner_inset(Vec3::X, Vec3::Y), 1.0));
        assert!(close(corner_inset(Vec3::X, turned), 1.0 / 3.0_f64.sqrt()));
        assert!(close(corner_inset(Vec3::X, Vec3::X), 0.0));
        assert!(corner_inset(Vec3::X, -Vec3::X).is_infinite());
    }
}
