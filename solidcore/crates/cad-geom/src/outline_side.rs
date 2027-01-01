//! Which side an outline in the plane lies to: a polygon's corners put counter-clockwise, the way out
//! of a corner across the line between two points on its sides, and which ends of an upright outline
//! stand back from its front.

use cad_values::{Seg2, Vec2};

use crate::prelude::*;
use crate::ring::Ring;

/// The corners of a polygon, in the order that runs counter-clockwise: as given, or from the last to
/// the first.
#[must_use]
pub fn counter_clockwise(corners: Vec<Vec2>) -> Vec<Vec2> {
    let ring = Ring::new(corners);
    let clockwise = ring.signed_area() < 0.0;
    let mut corners = ring.into_vec();
    if clockwise {
        corners.reverse();
    }
    corners
}

/// The way square to the line through `p` and `q` that leads off from `corner`, as long as `p` is from
/// `q`: out of the corner across the line between a point on each of its sides. The caller makes it
/// unit; it has no length where `p` is `q`.
#[must_use]
pub fn away_from(p: Vec2, q: Vec2, corner: Vec2) -> Vec2 {
    let square = (q - p).perp();
    if square.dot(p - corner) < 0.0 {
        -square
    } else {
        square
    }
}

/// How an upright outline stands to its front: [`front`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Front {
    /// Whether the outline's start stands back from the front.
    pub starts_back: bool,
    /// Whether its end does.
    pub ends_back: bool,
    /// How high (along `y`) the pieces are, together, that have both ends on the front.
    pub on_front: f64,
    /// How high all its pieces are together.
    pub height: f64,
}

/// How the pieces of `outline`, end to end up or down `y`, stand to its front: the farthest any of
/// their ends lies along `x` times `way` (1 or -1). An end stands back from it that lies more than
/// `tol` behind. A curved piece is read by its two ends. `None` for no piece.
#[must_use]
pub fn front(outline: &[Seg2], way: f64, tol: f64) -> Option<Front> {
    let (first, last) = (outline.first()?, outline.last()?);
    let front = outline
        .iter()
        .flat_map(|s| [s.start(), s.end()])
        .map(|p| p.x * way)
        .fold(f64::NEG_INFINITY, f64::max);
    let back = |p: Vec2| front - p.x * way > tol;
    let high = |s: &Seg2| (s.start().y - s.end().y).abs();
    Some(Front {
        starts_back: back(first.start()),
        ends_back: back(last.end()),
        on_front: outline
            .iter()
            .filter(|s| !back(s.start()) && !back(s.end()))
            .map(high)
            .sum(),
        height: outline.iter().map(high).sum(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_s_corners_come_counter_clockwise() {
        // 3 wide and 2 high, far off the origin; up first, so clockwise: from the last to the first
        let at = |x: f64, y: f64| Vec2::new(1e6 + x, y - 1e6);
        let [a, b, c, d] = [at(0.0, 0.0), at(0.0, 2.0), at(3.0, 2.0), at(3.0, 0.0)];
        assert_eq!(counter_clockwise(vec![a, b, c, d]), [d, c, b, a]);
        assert_eq!(counter_clockwise(vec![d, c, b, a]), [d, c, b, a]);
        assert!(counter_clockwise(Vec::new()).is_empty());
    }

    #[test]
    fn the_way_out_of_a_corner_leads_across_its_line() {
        // from (8, 0) to (0, 6): 10 long, and square to (-8, 6) are (6, 8) and (-6, -8)
        let (p, q) = (Vec2::new(8.0, 0.0), Vec2::new(0.0, 6.0));
        let out = Vec2::new(6.0, 8.0);
        assert_eq!(away_from(p, q, Vec2::ZERO), out);
        assert_eq!(away_from(q, p, Vec2::ZERO), out);
        // the corner across the line
        assert_eq!(away_from(p, q, Vec2::new(8.0, 6.0)), -out);
    }

    #[test]
    fn an_outline_s_ends_stand_back_from_its_front() {
        // from (0, 10) slanting to (5, 5), then 5 straight down: the front to the right is x = 5
        let [a, b, c] = [(0.0, 10.0), (5.0, 5.0), (5.0, 0.0)].map(|(x, y)| Vec2::new(x, y));
        let wall = [Seg2::Line { a, b }, Seg2::Line { a: b, b: c }];
        let right = front(&wall, 1.0, 0.01).unwrap();
        assert!(right.starts_back && !right.ends_back);
        assert_eq!([right.on_front, right.height], [5.0, 10.0]);
        // to the left the front is x = 0, where only the start is: no piece has both ends there
        let left = front(&wall, -1.0, 0.01).unwrap();
        assert!(!left.starts_back && left.ends_back);
        assert_eq!([left.on_front, left.height], [0.0, 10.0]);
        // 5 back is no more than 5: all of it is on the front
        let near = front(&wall, 1.0, 5.0).unwrap();
        assert!(!near.starts_back);
        assert_eq!(near.on_front, 10.0);
        assert_eq!(front(&[], 1.0, 0.01), None);
    }

    #[test]
    fn a_curved_piece_stands_by_its_two_ends() {
        // a quarter circle of radius 5 round (0, 0), from (5, 0) up to (0, 5)
        let arc = Seg2::Arc {
            center: Vec2::ZERO,
            radius: 5.0,
            start: 0.0,
            sweep: std::f64::consts::FRAC_PI_2,
        };
        let round = front(&[arc], 1.0, 0.01).unwrap();
        assert!(!round.starts_back && round.ends_back);
        assert!((round.height - 5.0).abs() < 1e-12);
        assert_eq!(round.on_front, 0.0);
    }
}
