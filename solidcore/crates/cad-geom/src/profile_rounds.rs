//! Whether the lines of a profile have room for the rounds at their corners: a round of radius
//! `r` at a corner that turns by `a` takes `r·tan(a / 2)` off each of the two lines it joins, so a
//! line shorter than what the rounds at its two ends take would have them run through each other.

use std::f64::consts::PI;

use cad_values::Seg2;

use crate::det;
use crate::prelude::*;

/// A line of a profile with less length than the rounds at its ends take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShortLine {
    /// The line, as an index into the profile.
    pub at: usize,
    /// How long it is.
    pub length: f64,
    /// How much the rounds at its ends take together; infinite where the next line runs straight
    /// back along it, which no round joins.
    pub needed: f64,
}

/// The first line of the open `profile`, its pieces end to end, that is shorter than the rounds at
/// its ends need, by more than `tol`. Every corner between two lines that turns by more than
/// `smooth` (radians) is rounded, by the first of `radii` where the profile turns left there and
/// by the second where it turns right. A smooth joint takes nothing off a line, and neither do a
/// free end and a corner beside a curve.
///
/// The nearer a corner is to a half turn, the more its round takes, without bound. `None` where
/// every line has the length.
#[must_use]
pub fn line_short_of_its_rounds(
    profile: &[Seg2],
    radii: [f64; 2],
    smooth: f64,
    tol: f64,
) -> Option<ShortLine> {
    let mut before = 0.0;
    for (at, piece) in profile.iter().enumerate() {
        let after = match profile.get(at + 1) {
            Some(next) => taken(piece, next, radii, smooth),
            None => 0.0,
        };
        let needed = before + after;
        before = after;
        if let Seg2::Line { a, b } = *piece {
            let length = a.dist(b);
            if needed - length > tol {
                return Some(ShortLine { at, length, needed });
            }
        }
    }
    None
}

/// What the round where `a` ends and `b` starts takes off each of them; infinite where `b` runs
/// straight back along `a`.
fn taken(a: &Seg2, b: &Seg2, [left, right]: [f64; 2], smooth: f64) -> f64 {
    if !matches!((a, b), (Seg2::Line { .. }, Seg2::Line { .. })) {
        return 0.0;
    }
    let (from, to) = (a.end_tangent(), b.start_tangent());
    let across = from.cross(to);
    let turn = det::atan2(across.abs(), from.dot(to));
    if turn <= smooth {
        return 0.0;
    }
    if turn >= PI {
        return f64::INFINITY;
    }
    let radius = if across > 0.0 { left } else { right };
    radius * det::tan(turn / 2.0)
}

#[cfg(test)]
mod tests {
    use cad_values::Vec2;

    use super::*;

    fn lines(points: &[[f64; 2]]) -> Vec<Seg2> {
        points
            .windows(2)
            .map(|p| Seg2::Line {
                a: Vec2::new(p[0][0], p[0][1]),
                b: Vec2::new(p[1][0], p[1][1]),
            })
            .collect()
    }

    /// A right angle takes `r·tan 45° = r`: 2 at the left turn at (0, 0) and 3 at the right turn at
    /// (m, 0), 5 of the line between, and 2 and 3 of the lines at the free ends.
    #[test]
    fn a_line_needs_what_the_rounds_at_both_its_ends_take() {
        let short = |first: f64, m: f64, last: f64| {
            let z = lines(&[[0.0, first], [0.0, 0.0], [m, 0.0], [m, -last]]);
            line_short_of_its_rounds(&z, [2.0, 3.0], 1e-6, 1e-5)
                .map(|s| (s.at, s.length, (s.needed * 1e9).round() / 1e9))
        };
        assert_eq!(short(9.0, 5.0, 9.0), None);
        assert_eq!(short(9.0, 5.0 - 5e-6, 9.0), None);
        assert_eq!(short(9.0, 4.5, 9.0), Some((1, 4.5, 5.0)));
        assert_eq!(short(2.0, 9.0, 3.0), None);
        assert_eq!(short(1.5, 9.0, 9.0), Some((0, 1.5, 2.0)));
        assert_eq!(short(9.0, 9.0, 2.5), Some((2, 2.5, 3.0)));
    }

    /// A round of radius 3 at (10, 0) needs 3 of the piece that ends there, 1 long, though the
    /// piece before it runs on into it: each piece is cut back by itself.
    #[test]
    fn a_line_drawn_in_two_needs_the_length_in_the_piece_at_the_round() {
        let split = |at: f64| {
            let l = lines(&[[0.0, 0.0], [at, 0.0], [10.0, 0.0], [10.0, 9.0]]);
            line_short_of_its_rounds(&l, [3.0; 2], 1e-6, 1e-5).map(|s| (s.at, s.length))
        };
        assert_eq!(split(9.0), Some((1, 1.0)));
        assert_eq!(split(7.0), None);
    }

    /// Nothing is taken where one line runs on into the next.
    #[test]
    fn a_smooth_joint_takes_nothing() {
        let straight = lines(&[[0.0, 0.0], [0.1, 0.0], [9.0, 0.0]]);
        assert_eq!(
            line_short_of_its_rounds(&straight, [2.0; 2], 1e-6, 1e-5),
            None
        );
    }

    /// Lines 40 long, the second back along the first but for an angle d: the corner turns by
    /// pi - d, and a round of radius 2 takes 2 / tan(d / 2) of each. Straight back, none fits.
    #[test]
    fn a_corner_that_all_but_turns_back_is_held_to_what_its_round_takes() {
        let back = |d: f64| {
            let end = [-40.0 * det::cos(d), 40.0 * det::sin(d)];
            let l = lines(&[[-40.0, 0.0], [0.0, 0.0], end]);
            line_short_of_its_rounds(&l, [2.0; 2], 1e-6, 1e-5).map(|s| (s.at, s.needed))
        };
        for d in [1e-2, 6e-5, 4.8e-5, 1e-7] {
            let (at, needed) = back(d).unwrap();
            let need = 2.0 / det::tan(d / 2.0);
            assert!(
                at == 0 && (needed / need - 1.0).abs() < 1e-6,
                "{d}: {needed}"
            );
        }
        assert_eq!(back(0.0), Some((0, f64::INFINITY)));
        assert_eq!(back(0.2), None);
    }
}
