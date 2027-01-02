//! The tips of an outline put together from lines and curves fitted through points: a corner that
//! two sides leave almost the same way.
//!
//! A curve fitted through points leaves its end by an estimate, a little to one side of the way
//! the curve it stands for leaves. At an open corner that is nothing. At a tip as thin as a
//! needle it can put the curve on the far side of the outline's next side for the first bit: the
//! two cross just past the tip, and the outline goes round that bit the wrong way. A planar
//! boolean with such an outline can give up a whole piece of what it is taken from.

use cad_values::{Seg2, Vec2};

use crate::profile::Seg2Geom as _;
use crate::vec_geom::Vec2Geom as _;

/// How far apart (the sine of the angle) two sides may leave a corner for it to be a tip: wider
/// than a fitted curve's end is off its way, and no corner anyone draws.
const TIP: f64 = 0.1;

/// Uncrosses the tips of the outline `segs`, each piece starting where the one before ends, and
/// the first where the last ends when `closed`.
///
/// Where two pieces leave their corner within [`TIP`] of the same way, but on the wrong sides of
/// each other for where they go, both are made to leave it the same way: a line's, or a curve
/// other than a cubic's, is kept, and between two cubics it is the middle of theirs. Only the
/// control point next to the corner moves, by no more than the crossing was wide: every piece
/// keeps its ends, and leaves its other end as it did.
pub fn uncross_tips(segs: &mut [Seg2], closed: bool) {
    let n = segs.len();
    for k in 0..n {
        let next = (k + 1) % n;
        if next == k || (next == 0 && !closed) {
            continue;
        }
        let (Some(&before), Some(&after)) = (segs.get(k), segs.get(next)) else {
            continue;
        };
        let Some((back, on)) = uncrossed(&before.reversed(), &after) else {
            continue;
        };
        if let Some(s) = segs.get_mut(k) {
            *s = back.reversed();
        }
        if let Some(s) = segs.get_mut(next) {
            *s = on;
        }
    }
}

/// `a` and `b`, which start at one corner, made to leave it the same way; none where they do not
/// cross there ([`uncross_tips`]).
fn uncrossed(a: &Seg2, b: &Seg2) -> Option<(Seg2, Seg2)> {
    let (way_a, way_b) = (
        a.start_tangent().normalized()?,
        b.start_tangent().normalized()?,
    );
    let (to_a, to_b) = (a.end() - a.start(), b.end() - b.start());
    let turn = way_a.cross(way_b);
    if way_a.dot(way_b) <= 0.0 || turn.abs() > TIP || turn * to_a.cross(to_b) >= 0.0 {
        return None;
    }
    let way = match (a, b) {
        (Seg2::Cubic { .. }, Seg2::Cubic { .. }) => (way_a + way_b).normalized()?,
        (Seg2::Cubic { .. }, _) => way_b,
        (_, Seg2::Cubic { .. }) => way_a,
        _ => return None,
    };
    Some((leaving(a, way), leaving(b, way)))
}

/// `s` leaving its start along the unit `way`, as far as it did; anything but a cubic as it is.
fn leaving(s: &Seg2, way: Vec2) -> Seg2 {
    match *s {
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic {
            p0,
            p1: p0 + way * (p1 - p0).dot(way),
            p2,
            p3,
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// From the origin up to (0, 5), and a curve that bends off to the right of it, whose fitted
    /// end leaves a hair to its left (`off` is where its first control point lies).
    fn line_up() -> Seg2 {
        Seg2::Line {
            a: pt(0.0, 0.0),
            b: pt(0.0, 5.0),
        }
    }
    fn bending(off: f64) -> Seg2 {
        Seg2::Cubic {
            p0: pt(0.0, 0.0),
            p1: pt(off, 0.2),
            p2: pt(0.01, 0.35),
            p3: pt(0.03, 0.5),
        }
    }

    /// How far left of the line the curve goes, and where it is halfway.
    fn leftmost(s: &Seg2) -> f64 {
        (0..=1000)
            .map(|k| s.point_at(f64::from(k) / 1000.0).x)
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn a_curve_that_swings_over_the_line_beside_it_leaves_along_the_line() {
        let curve = bending(-0.001);
        assert!(leftmost(&curve) < -1e-5, "it crosses the line as fitted");
        // The corner between the pieces, the other way round, and where the loop closes.
        for (mut segs, closed, at) in [
            (vec![curve.reversed(), line_up()], false, 0),
            (vec![line_up().reversed(), curve], false, 1),
            (vec![line_up(), curve.reversed()], true, 1),
        ] {
            uncross_tips(&mut segs, closed);
            let fixed = segs[at];
            assert!(leftmost(&fixed) >= 0.0, "{at}: {fixed:?}");
            let ends = |s: &Seg2| [s.start(), s.end()];
            let was = if at == 1 && !closed {
                curve
            } else {
                curve.reversed()
            };
            assert_eq!(ends(&fixed), ends(&was));
            assert!(fixed.mid().dist(was.mid()) < 0.001);
            assert!(matches!(segs[1 - at], Seg2::Line { .. }));
        }
    }

    #[test]
    fn two_curves_that_swing_over_each_other_leave_along_their_middle() {
        let mirror = |s: Seg2| s.map_controls(|p| pt(-p.x, p.y));
        let (right, left) = (bending(-0.001), mirror(bending(-0.001)));
        let mut segs = [left.reversed(), right];
        uncross_tips(&mut segs, false);
        assert!(leftmost(&segs[1]) >= 0.0, "{:?}", segs[1]);
        assert!(leftmost(&mirror(segs[0])) >= 0.0, "{:?}", segs[0]);
    }

    #[test]
    fn every_other_corner_is_kept() {
        let far = Seg2::Line {
            a: pt(0.0, 0.0),
            b: pt(5.0, 0.0),
        };
        for (segs, closed) in [
            // A tip whose curve leaves on its own side.
            (vec![line_up().reversed(), bending(0.001)], false),
            // An open corner, and a curve that runs smoothly on from a line.
            (vec![far.reversed(), bending(-0.001)], false),
            (
                vec![
                    Seg2::Line {
                        a: pt(0.0, -5.0),
                        b: pt(0.0, 0.0),
                    },
                    bending(-0.001),
                ],
                false,
            ),
            // An open chain does not close from its last piece to its first.
            (vec![line_up(), bending(-0.001).reversed()], false),
            (vec![bending(-0.001)], true),
        ] {
            let mut got = segs.clone();
            uncross_tips(&mut got, closed);
            assert_eq!(got, segs);
        }
    }
}
