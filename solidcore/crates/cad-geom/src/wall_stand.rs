//! Where a handle for a thin wall's thickness stands on the curves the wall runs along, and how
//! far the wall can grow inwards before it closes what it goes round.

use crate::profile::{Loop2Geom as _, Seg2Geom as _};
use crate::vec_geom::Vec2Geom as _;
use cad_values::{Loop2, Seg2, Vec2};

/// The longest of `segs`, the first of equally long ones. `None` without one of a finite length
/// above zero.
#[must_use]
pub fn longest(segs: impl IntoIterator<Item = Seg2>) -> Option<Seg2> {
    let mut best: Option<(f64, Seg2)> = None;
    for seg in segs {
        let length = seg.length();
        // Pieces that differ by rounding alone count as equally long.
        let longer = best
            .as_ref()
            .is_none_or(|(most, _)| length > most * (1.0 + 1e-9));
        if length.is_finite() && length > 0.0 && longer {
            best = Some((length, seg));
        }
    }
    best.map(|(_, seg)| seg)
}

/// The point of `seg` that lies `past` (a length, either way) from its middle, as far as a
/// quarter of the segment from either end, with the unit direction to the segment's left there.
/// `None` where the segment has no direction, or a value is not finite.
#[must_use]
pub fn beside_middle(seg: &Seg2, past: f64) -> Option<(Vec2, Vec2)> {
    let length = seg.length();
    if !(length.is_finite() && length > 0.0 && past.is_finite()) {
        return None;
    }
    let t = 0.5 + (past / length).clamp(-0.25, 0.25);
    let at = seg.point_at(t);
    let left = seg.derivative(t).normalized()?.perp();
    [at.x, at.y, left.x, left.y]
        .iter()
        .all(|v| v.is_finite())
        .then_some((at, left))
}

/// How thick a wall can grow inwards from the closed loop `segs` before it fills the loop: the
/// radius of the largest circle inside it, to about a thousandth.
#[must_use]
pub fn room_inside(segs: &[Seg2]) -> f64 {
    Loop2 {
        segs: segs.to_vec(),
    }
    .inradius(1e-3)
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
    fn the_longest_piece_is_the_first_of_equal_ones() {
        let (short, first, second) = (
            line([0.0, 0.0], [1.0, 0.0]),
            line([1.0, 0.0], [1.0, 5.0]),
            line([1.0, 5.0], [6.0, 5.0]),
        );
        assert_eq!(longest([short, first, second]), Some(first));
        assert_eq!(longest([]), None);
        assert_eq!(longest([line([2.0, 2.0], [2.0, 2.0])]), None);
        assert_eq!(
            longest([line([0.0, 0.0], [f64::NAN, 0.0]), short]),
            Some(short)
        );
    }

    #[test]
    fn a_stand_lies_on_the_piece_and_points_to_its_left() {
        // Along +x the left is +y.
        let seg = line([0.0, 0.0], [20.0, 0.0]);
        let (x, y) = (Vec2::new(10.0, 0.0), Vec2::new(0.0, 1.0));
        assert_eq!(beside_middle(&seg, 0.0), Some((x, y)));
        assert_eq!(beside_middle(&seg, 3.0), Some((Vec2::new(13.0, 0.0), y)));
        // No nearer to an end than a quarter of the piece.
        assert_eq!(beside_middle(&seg, -50.0), Some((Vec2::new(5.0, 0.0), y)));
        // A half circle about the origin, counter-clockwise: its left is its centre.
        let arc = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 4.0,
            start: 0.0,
            sweep: std::f64::consts::PI,
        };
        let (at, left) = beside_middle(&arc, 0.0).expect("a stand");
        assert!((at - Vec2::new(0.0, 4.0)).length() < 1e-9);
        assert!((left - Vec2::new(0.0, -1.0)).length() < 1e-9);
    }

    #[test]
    fn no_stand_without_a_direction() {
        assert_eq!(beside_middle(&line([1.0, 1.0], [1.0, 1.0]), 0.0), None);
        assert_eq!(
            beside_middle(&line([0.0, 0.0], [f64::INFINITY, 0.0]), 0.0),
            None
        );
        assert_eq!(beside_middle(&line([0.0, 0.0], [1.0, 0.0]), f64::NAN), None);
    }

    #[test]
    fn a_square_has_half_its_side_of_room() {
        let square = [
            line([0.0, 0.0], [20.0, 0.0]),
            line([20.0, 0.0], [20.0, 20.0]),
            line([20.0, 20.0], [0.0, 20.0]),
            line([0.0, 20.0], [0.0, 0.0]),
        ];
        assert!((room_inside(&square) - 10.0).abs() < 1e-2);
    }
}
