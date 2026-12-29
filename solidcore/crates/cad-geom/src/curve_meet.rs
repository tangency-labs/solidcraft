//! The way a curve crosses what it meets, and one chosen crossing followed as the curves change.
//!
//! A line through a cylinder goes in on one side and out on the other, and it does so wherever the
//! line and the cylinder are moved: the way a crossing goes through tells the two apart, where
//! their places along the line or the distance to where one was would not (one of them may be gone,
//! or the other may now be nearer).

use cad_values::Vec3;
use cad_values::curve_query::{KeptMeet, Meet, Meets};

use crate::vec_geom::Vec3Geom;

/// The sine of the angle between a curve and what it meets below which the two count as touching.
/// A touch is found to within the model's tolerance `e`, which leaves an angle of about
/// `sqrt(2 e / r)` at a radius `r`: 0.0045 for `e` = 1e-5 mm at 1 mm. A crossing this flat that
/// counts as a touch loses nothing: it is still found, and only its way through is left open.
const TOUCH: f64 = 1e-2;

/// Whether a curve running `along` only touches a second curve running along `across`, or, with
/// `on_surface`, a surface with the normal `across` (all of unit length).
#[must_use]
pub fn touches(along: Vec3, across: Vec3, on_surface: bool) -> bool {
    let sine = if on_surface {
        along.dot(across).abs()
    } else {
        along.cross(across).len()
    };
    sine <= TOUCH
}

/// Whether two places are crossed the same way: both out of a surface or both into it, or, for
/// curves, the second curve passing to the same side of the first. A touch goes either way.
fn same_way(a: (Vec3, Vec3), b: (Vec3, Vec3), on_surface: bool) -> bool {
    if touches(a.0, a.1, on_surface) || touches(b.0, b.1, on_surface) {
        return true;
    }
    if on_surface {
        (a.0.dot(a.1) > 0.0) == (b.0.dot(b.1) > 0.0)
    } else {
        a.0.cross(a.1).dot(b.0.cross(b.1)) > 0.0
    }
}

/// The places of `meets` crossed the same way as one with the directions `along` and `across`, by
/// their index.
fn alike(meets: &Meets, along: Vec3, across: Vec3) -> Vec<usize> {
    let same =
        |m: &Meet| m.touch || same_way((m.along, m.across), (along, across), meets.on_surface);
    (0..meets.points.len())
        .filter(|&i| meets.points.get(i).is_some_and(same))
        .collect()
}

/// Place `index` of `meets` as it is saved; `None` past its places. A zero is saved without a
/// sign, which moving the place into another frame and back would lose.
#[must_use]
pub fn keep(meets: &Meets, index: usize) -> Option<KeptMeet> {
    let m = meets.points.get(index)?;
    let alike = alike(meets, m.along, m.across);
    Some(KeptMeet {
        at: m.at + Vec3::ZERO,
        along: m.along + Vec3::ZERO,
        across: m.across + Vec3::ZERO,
        place: alike.iter().position(|&i| i == index)?,
        of: alike.len(),
    })
}

/// The place of `meets` that `kept` is now: the one crossed the same way, and of several the one
/// at its place among them. Along a closed curve, whose start says nothing, and where there are
/// more of them than there were, it is the one nearest where `kept` was. `None` when none is
/// crossed that way, or fewer than there were: the chosen one may be the one that is gone.
#[must_use]
pub fn follow(meets: &Meets, kept: &KeptMeet) -> Option<usize> {
    let alike = alike(meets, kept.along, kept.across);
    if alike.len() < kept.of {
        return None;
    }
    if alike.len() == kept.of && !meets.closed {
        return alike.get(kept.place).copied();
    }
    let far = |i: usize| {
        meets
            .points
            .get(i)
            .map_or(f64::INFINITY, |m| m.at.dist(kept.at))
    };
    alike.into_iter().min_by(|&a, &b| far(a).total_cmp(&far(b)))
}

/// A line over an interval of its parameter (0 at the first of `ends`, 1 at the second) turned
/// round where it runs more than a right angle away from `before`: the same part of the same line,
/// for an edge or an axis whose own direction says nothing.
#[must_use]
pub fn run_along(ends: [Vec3; 2], interval: [f64; 2], before: Vec3) -> ([Vec3; 2], [f64; 2]) {
    let ([start, end], [from, to]) = (ends, interval);
    if (end - start).dot(before) < 0.0 {
        ([end, start], [1.0 - to, 1.0 - from])
    } else {
        (ends, interval)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    /// The places where the line along +x at height `y` meets a circle or cylinder of radius `r`
    /// about `(cx, 0)`, by hand: `cx ± sqrt(r² - y²)`, the normal pointing away from the centre.
    fn through(cx: f64, r: f64, y: f64) -> Meets {
        let half = r * r - y * y;
        let xs = if half < 0.0 {
            vec![]
        } else if half == 0.0 {
            vec![0.0]
        } else {
            vec![-half.sqrt(), half.sqrt()]
        };
        let points = xs
            .into_iter()
            .map(|x| {
                let across = Vec3::new(x / r, y / r, 0.0);
                Meet {
                    at: Vec3::new(cx + x, y, 0.0),
                    along: Vec3::X,
                    across,
                    touch: touches(Vec3::X, across, true),
                }
            })
            .collect();
        Meets {
            points,
            on_surface: true,
            ..Meets::default()
        }
    }

    #[test]
    fn the_way_out_stays_the_way_out() {
        let mut six = through(0.0, 10.0, 6.0);
        six.points[1].across.z = -0.0;
        let kept = keep(&six, 1).unwrap();
        assert_eq!((kept.at.x, kept.place, kept.of), (8.0, 0, 1));
        let signs = [kept.at, kept.along, kept.across].map(|v| [v.x, v.y, v.z].map(f64::to_bits));
        assert!(
            !signs.as_flattened().contains(&(-0.0_f64).to_bits()),
            "{kept:?}"
        );
        let x = |m: &Meets| follow(m, &kept).map(|i| m.points[i].at.x);
        assert_eq!(x(&through(0.0, 10.0, 8.0)), Some(6.0));
        assert_eq!(x(&through(0.0, 10.0, 10.0)), Some(0.0), "a touch is both");
        assert_eq!(x(&through(0.0, 10.0, 11.0)), None);
        // moved by 20, the way in (12) is nearer to where the way out was (8)
        assert_eq!(x(&through(20.0, 10.0, 6.0)), Some(28.0));
        // the line ends inside: only the way in is left, which was not chosen
        let mut short = through(0.0, 10.0, 6.0);
        short.points.pop();
        assert_eq!(x(&short), None);
    }

    #[test]
    fn of_several_ways_out_the_place_counts() {
        // through two rings of one surface: in, out, in, out
        let two = |gap: f64| {
            let mut m = through(0.0, 10.0, 6.0);
            m.points.extend(through(gap, 10.0, 6.0).points);
            m
        };
        let kept = keep(&two(40.0), 3).unwrap();
        assert_eq!((kept.place, kept.of), (1, 2));
        let now = two(100.0);
        assert_eq!(follow(&now, &kept), Some(3));
        // one of the two is gone: it may be the chosen one
        assert_eq!(follow(&through(40.0, 10.0, 6.0), &kept), None);
        // a closed curve starts anywhere, so the nearest one is taken
        let mut turned = two(40.0);
        turned.points.rotate_left(2);
        turned.closed = true;
        assert_eq!(follow(&turned, &kept), Some(1));
    }

    #[test]
    fn curves_cross_to_one_side_or_the_other() {
        // +x across a circle that runs anticlockwise: its tangent at angle a is (-sin a, cos a)
        let at = |x: f64, y: f64| {
            let across = Vec3::new(-y / 10.0, x / 10.0, 0.0);
            Meet {
                at: Vec3::new(x, y, 0.0),
                along: Vec3::X,
                across,
                touch: touches(Vec3::X, across, false),
            }
        };
        let meets = |points: Vec<Meet>| Meets {
            points,
            ..Meets::default()
        };
        let kept = keep(&meets(vec![at(-8.0, 6.0), at(8.0, 6.0)]), 1).unwrap();
        assert_eq!(
            follow(&meets(vec![at(-6.0, 8.0), at(6.0, 8.0)]), &kept),
            Some(1)
        );
        assert_eq!(follow(&meets(vec![at(0.0, 10.0)]), &kept), Some(0));
        assert_eq!(follow(&meets(vec![at(-6.0, 8.0)]), &kept), None);
    }

    #[test]
    fn a_line_is_turned_to_run_the_way_it_did() {
        let ends = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        assert_eq!(run_along(ends, [0.0, 0.25], Vec3::X), (ends, [0.0, 0.25]));
        // x from 0 to 2.5 along +x is, along -x from 10, the parameter from 0.75 to 1
        let turned = run_along(ends, [0.0, 0.25], -Vec3::X);
        assert_eq!(turned, ([ends[1], ends[0]], [0.75, 1.0]));
        let whole = [f64::NEG_INFINITY, f64::INFINITY];
        assert_eq!(run_along(ends, whole, -Vec3::X).1, whole);
    }
}
