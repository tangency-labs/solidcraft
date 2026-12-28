//! Which way an arc leaves the end of the curve it is drawn on from: straight on, or square to it
//! on either side. A drawing tool takes it from the way the pointer leaves that end.

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom;

/// How far to the side a way off the end may go, for each unit ahead, and still mean the tangent
/// start: the tangent of the largest angle that does. 1 is 45 degrees; 60 would be `3f64.sqrt()`.
const SIDE_PER_AHEAD: f64 = 1.0;

/// How an arc starts at the end of a curve, against the direction the curve arrives there in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArcStart {
    /// Straight on: tangent to the curve.
    #[default]
    Tangent,
    /// Square to the curve, a quarter turn to its left (counter-clockwise).
    Left,
    /// Square to the curve, a quarter turn to its right (clockwise).
    Right,
}

impl ArcStart {
    /// The start meant by leaving along `toward` from the end of a curve that arrives there along
    /// `along` (any lengths): the tangent up to and including the angle of [`SIDE_PER_AHEAD`],
    /// else the square one on that side. Backwards is no start of its own, since an arc leaving
    /// that way folds back onto the curve in a cusp: it takes the square start on its side, the
    /// left one straight back. None when either has no direction.
    pub fn toward(along: Vec2, toward: Vec2) -> Option<ArcStart> {
        let (ahead, left) = (along.dot(toward), along.cross(toward));
        if !(ahead.is_finite() && left.is_finite()) || (ahead == 0.0 && left == 0.0) {
            return None;
        }
        Some(if left.abs() <= ahead * SIDE_PER_AHEAD {
            ArcStart::Tangent
        } else if left >= 0.0 {
            ArcStart::Left
        } else {
            ArcStart::Right
        })
    }

    /// The direction the arc leaves in, for a curve that arrives along `along`.
    pub fn direction(self, along: Vec2) -> Vec2 {
        match self {
            ArcStart::Tangent => along,
            ArcStart::Left => along.perp(),
            ArcStart::Right => -along.perp(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Round a curve arriving along +X (length 2, which changes nothing): within 45 degrees of
    /// +X is the tangent start, the rest goes to the side it is on, backwards too.
    #[test]
    fn the_nearest_start_goes_by_the_quarter_the_pointer_left_in() {
        let along = Vec2::new(2.0, 0.0);
        for (x, y, start) in [
            (5.0, 0.0, ArcStart::Tangent),
            (5.0, 4.0, ArcStart::Tangent),
            (5.0, 5.0, ArcStart::Tangent),
            (5.0, -5.0, ArcStart::Tangent),
            (4.0, 5.0, ArcStart::Left),
            (0.0, 5.0, ArcStart::Left),
            (-9.0, 1.0, ArcStart::Left),
            (-9.0, 0.0, ArcStart::Left),
            (4.0, -5.0, ArcStart::Right),
            (0.0, -5.0, ArcStart::Right),
            (-9.0, -1.0, ArcStart::Right),
        ] {
            assert_eq!(
                ArcStart::toward(along, Vec2::new(x, y)),
                Some(start),
                "({x}, {y})"
            );
        }
        assert_eq!(ArcStart::toward(along, Vec2::new(0.0, 0.0)), None);
        assert_eq!(ArcStart::toward(Vec2::new(0.0, 0.0), along), None);
        assert_eq!(ArcStart::toward(along, Vec2::new(f64::NAN, 1.0)), None);
    }

    /// Arriving along +Y, left is -X and right is +X.
    #[test]
    fn the_square_starts_turn_a_quarter_from_the_curve() {
        let along = Vec2::new(0.0, 1.0);
        let is = |start: ArcStart, x: f64, y: f64| {
            (start.direction(along) - Vec2::new(x, y)).len() < 1e-12
        };
        assert!(is(ArcStart::Tangent, 0.0, 1.0));
        assert!(is(ArcStart::Left, -1.0, 0.0));
        assert!(is(ArcStart::Right, 1.0, 0.0));
    }
}
