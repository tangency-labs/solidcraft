//! Whether rigid parts stand where they are, under their own weight: the footing a centre of mass
//! has on the points below it ([`footing`]), and which of several parts resting on each other stay
//! where they are ([`standing`]).
//!
//! Weight pulls along −z. A contact only pushes, square to the face it is on, and it never pulls.
//! What friction, a clamp or a fastener would hold is not worked out here: a part that rests on
//! its contacts alone is told from one that would need friction and from one nothing could keep.

mod balance;
mod equilibrium;
mod patch;

use cad_values::Vec2;

use crate::polyline::point_segment_distance;
use crate::vec_geom::Vec2Geom as _;

pub use equilibrium::{Effort, Held, Load, Push, Standing, standing};
pub use patch::Patch;

/// How far off the line between two points (mm) a centre of mass still counts as on it.
const ON_LINE: f64 = 1e-9;

/// The footing of a centre of mass over the points something stands on ([`footing`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Footing {
    /// The points' convex hull seen from above, counter-clockwise, its corners only; the two ends
    /// for points on a line.
    pub polygon: Vec<[f64; 2]>,
    /// The shortest distance from the centre to the hull's outline, negative outside it. 0 with
    /// fewer than two points.
    pub margin: f64,
    /// Whether the centre is over the hull or on its outline.
    pub inside: bool,
    /// The nearest edge, from the hull's corner of that index to the next; none with fewer than
    /// two points.
    pub nearest: Option<usize>,
}

/// The footing `centre` has on `points`, all seen from above.
#[must_use]
pub fn footing(points: &[[f64; 2]], centre: [f64; 2]) -> Footing {
    let polygon = hull(points);
    let c = Vec2::from(centre);
    let edges = || {
        let next = polygon.iter().cycle().skip(1);
        polygon
            .iter()
            .zip(next)
            .map(|(a, b)| (Vec2::from(*a), Vec2::from(*b)))
    };
    let (mut nearest, mut gap) = (None, f64::INFINITY);
    if polygon.len() > 1 {
        for (i, (a, b)) in edges().enumerate() {
            let d = point_segment_distance(c, a, b);
            if d < gap {
                (nearest, gap) = (Some(i), d);
            }
        }
    }
    let (margin, inside) = match polygon.len() {
        0 | 1 => (0.0, false),
        // Two points hold a centre only on the line between them, at no margin.
        2 if gap <= ON_LINE => (0.0, true),
        2 => (-gap, false),
        _ if edges().all(|(a, b)| turn(a, b, c) >= 0.0) => (gap, true),
        _ => (-gap, false),
    };
    Footing {
        polygon,
        margin,
        inside,
        nearest,
    }
}

/// The convex hull of `points`, counter-clockwise from the lowest x, then y: its corners only.
/// Points on a line give the line's two ends.
#[must_use]
pub fn hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    // Adding 0 makes −0 a 0: ordered apart, points on the line x = 0 would be out of order in y.
    let mut sorted: Vec<[f64; 2]> = points.iter().map(|p| p.map(|x| x + 0.0)).collect();
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    sorted.dedup();
    if sorted.len() < 3 {
        return sorted;
    }
    let mut out = chain(sorted.iter());
    let mut back = chain(sorted.iter().rev());
    out.pop();
    back.pop();
    out.extend(back);
    out
}

/// Positive when `c` is on the left of the line from `a` through `b`, 0 on it.
fn turn(a: Vec2, b: Vec2, c: Vec2) -> f64 {
    (b - a).cross(c - a)
}

/// The chain `points` make turning left all the way, points on a straight stretch left out.
fn chain<'a>(points: impl Iterator<Item = &'a [f64; 2]>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for p in points {
        while let [.., a, b] = out.as_slice()
            && turn(Vec2::from(*a), Vec2::from(*b), Vec2::from(*p)) <= 0.0
        {
            out.pop();
        }
        out.push(*p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_margin_is_the_distance_to_the_nearest_edge_negative_outside() {
        // Four contacts at x = −25 and 20, y = ±10: the centre is 10 from the long edges.
        let held = footing(
            &[[-25.0, -10.0], [-25.0, 10.0], [20.0, -10.0], [20.0, 10.0]],
            [0.0, 0.0],
        );
        assert!((held.margin - 10.0).abs() < 1e-12 && held.inside);
        // The right pair moved to x = −5: the centre is 5 past them.
        let over = footing(
            &[[-25.0, -10.0], [-25.0, 10.0], [-5.0, -10.0], [-5.0, 10.0]],
            [0.0, 0.0],
        );
        assert!((over.margin + 5.0).abs() < 1e-12 && !over.inside);
        let tipping = over.nearest.map(|i| (over.polygon[i], over.polygon[i + 1]));
        assert_eq!(tipping, Some(([-5.0, -10.0], [-5.0, 10.0])));
    }

    #[test]
    fn fewer_than_three_corners_hold_only_on_the_line_between_them() {
        assert_eq!(footing(&[], [0.0, 0.0]).nearest, None);
        assert!(!footing(&[[0.0, 0.0]], [0.0, 0.0]).inside);
        let line = [[-1.0, 0.0], [0.5, 0.0], [1.0, 0.0]];
        let on = footing(&line, [0.0, 0.0]);
        assert_eq!((on.margin, on.inside, on.polygon.len()), (0.0, true, 2));
        assert!((footing(&line, [0.0, 2.0]).margin + 2.0).abs() < 1e-12);
    }

    #[test]
    fn a_hull_keeps_corners_only() {
        let square = [
            [0.0, 0.0],
            [1.0, 0.0],
            [2.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0],
            [1.0, 1.0],
            [0.0, 0.0],
        ];
        assert_eq!(
            hull(&square),
            vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]
        );
    }

    /// Three points on the line x = 0, the farthest at −0, and one beside it: a triangle with the
    /// corner at the origin.
    #[test]
    fn a_hull_takes_minus_zero_for_zero() {
        let points = [[-0.0, 5.0], [0.0, 0.0], [0.0, 3.0], [3.0, 0.0]];
        assert_eq!(hull(&points), vec![[0.0, 0.0], [3.0, 0.0], [0.0, 5.0]]);
        let held = footing(&points, [0.5, 0.5]);
        assert!(held.inside && (held.margin - 0.5).abs() < 1e-12);
        assert_eq!(hull(&points.map(|[x, y]| [y, x])).len(), 3);
    }
}
