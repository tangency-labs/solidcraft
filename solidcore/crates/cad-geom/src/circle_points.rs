//! Points on one circle in the plane, and lines straight out from a circle's centre: the
//! plain-number steps a drawing's pitch circle (a centre line circle through hole centres, with a
//! radial centre line through each hole) is built from. The circle through three points is the
//! kernel's (`three_point_circle`); these choose the three and check the rest against it, or find
//! the ends of points that lie on one line instead (a centre line through hole centres). A centre
//! mark's arm or a centre line's end, dragged along its own line, is moved here too.

use crate::prelude::*;
use crate::profile::Seg2Geom;
use cad_values::{Seg2, Vec2};
use std::f64::consts::TAU;

/// How far `p` stands off the line through `a` along the unit `along`: positive on its left.
#[must_use]
pub fn off_line(a: Vec2, along: Vec2, p: Vec2) -> f64 {
    along.cross(p - a)
}

/// How far `corner` stands off the line from `p` to `q`: positive on its right. `None` when the two
/// coincide.
#[must_use]
pub fn off_chord(p: Vec2, q: Vec2, corner: Vec2) -> Option<f64> {
    Some(-off_line(p, (q - p).normalized()?, corner))
}

/// The arc counter-clockwise from `p` to `q` round `corner`, which stands on the right of the line
/// between them: it crosses the line through the corner square to that one `reach` from it. `None`
/// when the corner does not stand between the two, or for a `reach` that is no length.
#[must_use]
pub fn arc_round(p: Vec2, q: Vec2, corner: Vec2, reach: f64) -> Option<Seg2> {
    let along = (q - p).normalized()?;
    let (before, after) = ((corner - p).dot(along), (q - corner).dot(along));
    if !(before > 0.0 && after > 0.0 && reach > 0.0 && reach.is_finite()) {
        return None;
    }
    // the chord p-q and the one square to it through the corner cut each other in parts of one
    // product, so that one runs `before * after / reach` past p-q on the other side; the centre
    // stands off p-q as its middle does
    let centre = p.lerp(q, 0.5) - along.perp() * ((reach - before * after / reach) / 2.0);
    let start = (p - centre).angle();
    Some(Seg2::Arc {
        center: centre,
        radius: p.dist(centre),
        start,
        sweep: ((q - centre).angle() - start).rem_euclid(TAU),
    })
}

/// Three of `points` spread as far apart as they go, as indices: the first, the one farthest from
/// it, and the one farthest from the line through those two (of points as far, the last listed).
/// A circle through them is the best placed of the circles through three of the points. `None` when there are no points, when the
/// first two coincide (or aren't finite), or when every point lies within `tol` of one line.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(off <= tol)`: a NaN never passes as within
pub fn spread_three(points: &[Vec2], tol: f64) -> Option<[usize; 3]> {
    let a = *points.first()?;
    let farthest = |key: &dyn Fn(Vec2) -> f64| {
        points
            .iter()
            .enumerate()
            .max_by(|(_, p), (_, q)| key(**p).total_cmp(&key(**q)))
            .map(|(i, _)| i)
    };
    let b = farthest(&|p| p.dist(a))?;
    let along = (*points.get(b)? - a).normalized()?;
    let c = farthest(&|p| off_line(a, along, p).abs())?;
    // A NaN `tol` never says "on one line": the points then fail the circle check instead.
    (!(off_line(a, along, *points.get(c)?).abs() <= tol)).then_some([0, b, c])
}

/// The ends of `points` that lie on one line, as indices: the point farthest from the first, then
/// the point farthest from that one (of points as far, the last listed). On one line the point
/// farthest from any of them is an end, and the point farthest from an end is the other end.
/// `None` when there are no points.
#[must_use]
pub fn line_ends(points: &[Vec2]) -> Option<[usize; 2]> {
    let farthest_from = |from: Vec2| {
        points
            .iter()
            .enumerate()
            .max_by(|(_, p), (_, q)| p.dist(from).total_cmp(&q.dist(from)))
            .map(|(i, _)| i)
    };
    let a = farthest_from(*points.first()?)?;
    let b = farthest_from(*points.get(a)?)?;
    Some([a, b])
}

/// The first of `points` farther than `tol` off the circle of `radius` about `centre`, and how far
/// off it is. A point, centre, radius or `tol` that isn't finite counts as off, so nothing hostile
/// passes as on the circle.
#[must_use]
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!(off <= tol)`: a NaN never passes as on
pub fn first_off_circle(
    points: &[Vec2],
    centre: Vec2,
    radius: f64,
    tol: f64,
) -> Option<(usize, f64)> {
    points
        .iter()
        .map(|p| (p.dist(centre) - radius).abs())
        .enumerate()
        .find(|(_, off)| !(*off <= tol))
}

/// The line through `at` straight out from `centre`, reaching `half` either side of `at`, and the
/// angle `at` stands at about `centre` (radians from +x, as `atan2` gives it). `None` when `at` is
/// on the centre, or a value isn't finite.
#[must_use]
pub fn radial_through(centre: Vec2, at: Vec2, half: f64) -> Option<([Vec2; 2], f64)> {
    let out = at - centre;
    let len = out.len();
    if !(at.is_finite() && half.is_finite() && len.is_finite() && len > 0.0) {
        return None;
    }
    // The unit direction first, as the drawing code this came from did, so its strokes are unchanged.
    let unit = out * (1.0 / len);
    let reach = unit * half;
    Some(([at - reach, at + reach], unit.angle()))
}

/// How far a pointer that went `by` takes the end of the straight stroke from `from` out through
/// `end`, along the stroke's own way: a move across the stroke takes it nowhere, one back towards
/// `from` is negative. With [`moved_along`], a centre mark's arm or a centre line's end dragged on
/// a drawing sheet. `None` when the stroke has no length or a value isn't finite.
#[must_use]
pub fn along(from: Vec2, end: Vec2, by: Vec2) -> Option<f64> {
    let way = (end - from).normalized()?;
    by.is_finite().then(|| by.dot(way))
}

/// The end of the straight stroke from `from` out through `end`, moved `by` along the stroke's own
/// way (back towards `from` when negative). `None` when the stroke has no length or a value isn't
/// finite.
#[must_use]
pub fn moved_along(from: Vec2, end: Vec2, by: f64) -> Option<Vec2> {
    let way = (end - from).normalized()?;
    by.is_finite().then(|| end + way * by)
}

/// A sheet's straight end carried on to a circle about the origin: [`end_on_circle`].
#[derive(Clone, Debug, PartialEq)]
pub struct EndOnCircle {
    /// The end and a piece of the sheet behind it, counter-clockwise: the end from the circle to
    /// its far point, the arcs through both of those about the origin, and a straight side between
    /// the arcs' ends.
    pub outline: Vec<Seg2>,
    /// Where the end's line meets the circle.
    pub root: Vec2,
    /// A point of the circle in front of the end.
    pub ahead: Vec2,
}

/// The end of a sheet lapped on a circle of `radius` about the origin, from its `far` point through
/// its `near` one on to the circle, and the sheet behind it. The end looks along `front`; `reach`:
/// how far along the circle the piece goes back, and the point in front of the end lies. `None` for
/// an end with no length, or one whose line misses the circle beyond `near`.
#[must_use]
pub fn end_on_circle(
    [near, far]: [Vec2; 2],
    front: Vec2,
    radius: f64,
    reach: [f64; 2],
) -> Option<EndOnCircle> {
    let way = (near - far).normalized()?;
    let along = near.dot(way);
    let square = along * along + radius * radius - near.dot(near);
    if !(square >= 0.0 && radius > 0.0) {
        return None;
    }
    let half = square.sqrt();
    let by = [-along - half, half - along]
        .into_iter()
        .find(|t| *t >= 0.0)?;
    let root = near + way * by;
    let out = far.len();
    // (back: against the way the end looks)
    let turn = if root.cross(front) > 0.0 { -1.0 } else { 1.0 };
    let [back, ahead] = reach.map(|d| turn * d / radius);
    let on = |r: f64, angle: f64| Vec2::from_angle(angle) * r;
    let arc = |radius: f64, start: f64, sweep: f64| Seg2::Arc {
        center: Vec2::ZERO,
        radius,
        start,
        sweep,
    };
    let outline = vec![
        Seg2::Line { a: root, b: far },
        arc(out, far.angle(), back),
        Seg2::Line {
            a: on(out, far.angle() + back),
            b: on(radius, root.angle() + back),
        },
        arc(radius, root.angle() + back, -back),
    ];
    let outline = if (out > radius) == (back > 0.0) {
        outline
    } else {
        outline.iter().rev().map(Seg2Geom::reversed).collect()
    };
    Some(EndOnCircle {
        outline,
        root,
        ahead: on(radius, root.angle() - ahead),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 1e-6;

    fn on_circle(centre: Vec2, radius: f64, degrees: &[f64]) -> Vec<Vec2> {
        degrees
            .iter()
            .map(|d| centre + Vec2::from_angle(d.to_radians()) * radius)
            .collect()
    }

    /// The left of a line is positive, its right negative, and a point on it is nothing.
    #[test]
    fn off_line_is_signed_by_side() {
        let (a, along) = (Vec2::new(1.0, 1.0), Vec2::new(1.0, 0.0));
        assert_eq!(off_line(a, along, Vec2::new(5.0, 3.0)), 2.0);
        assert_eq!(off_line(a, along, Vec2::new(-5.0, -2.0)), -3.0);
        assert_eq!(off_line(a, along, Vec2::new(9.0, 1.0)), 0.0);
    }

    /// Toes 4 out from a square corner, the arc 4 from the line between them (the corner stands
    /// 4/√2 from it, half that line is as long): radius (4² + 8) / (2·4) = 3, the centre 1 from the
    /// line towards the corner, the farthest point 1/√2 + 3/√2 the same way from its middle (2, 2).
    #[test]
    fn an_arc_round_a_corner_runs_through_both_toes_and_its_depth() {
        let (p, q, corner) = (Vec2::new(0.0, 4.0), Vec2::new(4.0, 0.0), Vec2::ZERO);
        assert!((off_chord(p, q, corner).unwrap() - 8.0_f64.sqrt()).abs() < TOL);
        let arc = arc_round(p, q, corner, 4.0).unwrap();
        assert!(arc.start().dist(p) < TOL && arc.end().dist(q) < TOL);
        let deepest = 2.0 - 8.0_f64.sqrt();
        assert!(arc.mid().dist(Vec2::new(deepest, deepest)) < TOL);
        assert!(arc_round(p, q, Vec2::new(9.0, -9.0), 4.0).is_none());
    }

    /// A square of four: the first, the opposite one, then the one farthest from the line between
    /// them (of two as far, the last listed, as `max_by` keeps).
    #[test]
    fn the_three_spread_farthest_are_chosen() {
        let mut square = on_circle(Vec2::ZERO, 25.0, &[0.0, 90.0, 180.0, 270.0]);
        assert_eq!(spread_three(&square, TOL), Some([0, 2, 3]));
        square[1] += Vec2::new(0.0, 0.1);
        assert_eq!(
            spread_three(&square, TOL),
            Some([0, 2, 1]),
            "the one moved farther out"
        );
        let fan = on_circle(Vec2::new(40.0, -12.5), 25.0, &[0.0, 5.0, 10.0]);
        assert_eq!(spread_three(&fan, TOL), Some([0, 2, 1]));
    }

    /// A sheet from r 100.1 to 101.6 ending at angle 0 and looking up, on a circle of 100: its root
    /// is (100, 0), and the piece behind it goes back below the x axis. A sheet inside a circle of
    /// 100.1 alike, and an upright end from (3, 6) to (3, 5), which meets the circle of 5 at (3, 4).
    #[test]
    fn a_sheet_s_end_is_carried_on_to_a_circle() {
        let up = Vec2::new(0.0, 1.0);
        let at = |x: f64| Vec2::new(x, 0.0);
        for (near, far, radius) in [(100.1, 101.6, 100.0), (100.0, 98.5, 100.1)] {
            let made = end_on_circle([at(near), at(far)], up, radius, [10.0, 1.0]).unwrap();
            assert!(made.root.dist(at(radius)) < TOL, "{:?}", made.root);
            assert!((made.ahead.len() - radius).abs() < TOL && (made.ahead.y - 1.0).abs() < 1e-3);
            let corners: Vec<Vec2> = made.outline.iter().map(Seg2Geom::start).collect();
            for (k, seg) in made.outline.iter().enumerate() {
                assert!(
                    seg.end().dist(corners[(k + 1) % 4]) < TOL,
                    "{:?}",
                    made.outline
                );
            }
            let turned: f64 = (0..4).map(|k| corners[k].cross(corners[(k + 1) % 4])).sum();
            assert!(turned > 0.0, "counter-clockwise");
            assert!(corners.iter().all(|p| p.y < TOL) && corners.iter().any(|p| p.y < -9.0));
        }
        let upright = [Vec2::new(3.0, 5.0), Vec2::new(3.0, 6.0)];
        let made = end_on_circle(upright, Vec2::new(1.0, 0.0), 5.0, [1.0, 1.0]).unwrap();
        assert!(made.root.dist(Vec2::new(3.0, 4.0)) < TOL && made.ahead.x > 3.0);
        let beside = [Vec2::new(6.0, 5.0), Vec2::new(6.0, 6.0)];
        assert!(end_on_circle(beside, up, 5.0, [1.0, 1.0]).is_none());
    }

    /// Points on one line, or all on one point, or none, have no three to make a circle.
    #[test]
    fn points_on_one_line_or_one_point_have_no_three() {
        let line = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, TOL / 2.0),
            Vec2::new(30.0, 0.0),
        ];
        assert_eq!(spread_three(&line, TOL), None);
        assert_eq!(spread_three(&[Vec2::new(3.0, 4.0); 3], TOL), None);
        assert_eq!(spread_three(&[], TOL), None);
        let bent = [
            Vec2::new(0.0, 0.0),
            Vec2::new(10.0, 0.0),
            Vec2::new(20.0, 2.0 * TOL),
            Vec2::new(30.0, 0.0),
        ];
        assert_eq!(
            spread_three(&bent, TOL),
            Some([0, 3, 2]),
            "just past the tolerance"
        );
    }

    /// The ends of points on one line are found whatever order they come in, a middle point
    /// first included; one point is both ends, and no points have none.
    #[test]
    fn the_ends_of_points_on_one_line_are_found() {
        let line = [
            Vec2::new(20.0, 10.0),
            Vec2::new(40.0, 20.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(30.0, 15.0),
        ];
        assert_eq!(
            line_ends(&line),
            Some([2, 1]),
            "a middle point listed first"
        );
        assert_eq!(line_ends(&line[1..]), Some([1, 0]));
        assert_eq!(line_ends(&[Vec2::new(3.0, 4.0)]), Some([0, 0]));
        assert_eq!(line_ends(&[]), None);
    }

    /// Each point is checked; the first one off is named with how far off it is, and the boundary
    /// (exactly `tol` off) is on.
    #[test]
    fn the_first_point_off_the_circle_is_named() {
        let mut points = on_circle(Vec2::ZERO, 25.0, &[0.0, 90.0, 180.0, 270.0]);
        assert_eq!(first_off_circle(&points, Vec2::ZERO, 25.0, TOL), None);
        points[3] = Vec2::new(0.0, -25.5);
        points[2] = Vec2::new(-25.25, 0.0);
        assert_eq!(
            first_off_circle(&points, Vec2::ZERO, 25.0, TOL),
            Some((2, 0.25))
        );
        assert_eq!(
            first_off_circle(&[Vec2::new(26.0, 0.0)], Vec2::ZERO, 25.0, 1.0),
            None,
            "exactly tol off is on"
        );
    }

    /// Nothing hostile passes: a point, centre, radius or tolerance that isn't finite is off, and a
    /// point that isn't finite has no three.
    #[test]
    fn hostile_values_are_never_on_a_circle() {
        let points = on_circle(Vec2::ZERO, 25.0, &[0.0, 120.0, 240.0]);
        for bad in [f64::NAN, f64::INFINITY, -f64::INFINITY] {
            for i in 0..points.len() {
                let mut moved = points.clone();
                moved[i] = Vec2::new(bad, moved[i].y);
                assert!(
                    first_off_circle(&moved, Vec2::ZERO, 25.0, TOL).is_some(),
                    "{bad} at {i}"
                );
            }
            assert!(
                first_off_circle(&points, Vec2::new(bad, 0.0), 25.0, TOL).is_some(),
                "centre {bad}"
            );
            assert!(
                first_off_circle(&points, Vec2::ZERO, bad, TOL).is_some(),
                "radius {bad}"
            );
            let mut first = points.clone();
            first[1] = Vec2::new(bad, 0.0);
            assert_eq!(
                spread_three(&[points[0], first[1], points[2]], TOL),
                None,
                "far point {bad}"
            );
        }
        assert!(
            first_off_circle(&points, Vec2::ZERO, 25.0, f64::NAN).is_some(),
            "a NaN tolerance accepts nothing"
        );
        assert!(
            spread_three(&points, f64::NAN).is_some(),
            "a NaN tolerance never calls points a line"
        );
    }

    /// The radial line runs through the point along the radius, `half` each way, and its angle is
    /// the point's about the centre; a point on the centre, or not finite, has none.
    #[test]
    fn a_radial_line_runs_straight_out_through_its_point() {
        let centre = Vec2::new(10.0, 5.0);
        let ([a, b], angle) = radial_through(centre, Vec2::new(10.0, 25.0), 3.0).unwrap();
        assert!(
            a.dist(Vec2::new(10.0, 22.0)) < 1e-12 && b.dist(Vec2::new(10.0, 28.0)) < 1e-12,
            "{a:?} {b:?}"
        );
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        let ([a, b], angle) = radial_through(centre, Vec2::new(7.0, 1.0), 2.5).unwrap();
        assert!(
            a.dist(Vec2::new(8.5, 3.0)) < 1e-12 && b.dist(Vec2::new(5.5, -1.0)) < 1e-12,
            "{a:?} {b:?}"
        );
        assert!((angle - crate::det::atan2(-4.0, -3.0)).abs() < 1e-12);
        assert_eq!(radial_through(centre, centre, 1.0), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(radial_through(centre, Vec2::new(bad, 0.0), 1.0), None);
            assert_eq!(radial_through(Vec2::new(bad, 0.0), Vec2::ZERO, 1.0), None);
            assert_eq!(radial_through(centre, Vec2::ZERO, bad), None);
        }
    }

    /// A dragged end follows the pointer only along its own stroke: across it, nowhere; back
    /// towards the far end, negative. It moves along the stroke by what it is given. A stroke
    /// with no length, or a value that isn't finite, gives neither.
    #[test]
    fn an_end_moves_only_along_its_own_stroke() {
        // A stroke 5 long, its way (0.6, 0.8).
        let (from, end) = (Vec2::new(1.0, 1.0), Vec2::new(4.0, 5.0));
        assert!((along(from, end, Vec2::new(3.0, 4.0)).unwrap() - 5.0).abs() < 1e-12);
        assert!(
            along(from, end, Vec2::new(4.0, -3.0)).unwrap().abs() < 1e-12,
            "across"
        );
        assert!(
            (along(from, end, Vec2::new(-0.6, -0.8)).unwrap() + 1.0).abs() < 1e-12,
            "back"
        );
        let moved = moved_along(from, end, 10.0).unwrap();
        assert!(moved.dist(Vec2::new(10.0, 13.0)) < 1e-12, "{moved:?}");
        let back = moved_along(from, end, -5.0).unwrap();
        assert!(back.dist(from) < 1e-12, "{back:?}");
        assert_eq!(along(from, from, Vec2::new(1.0, 0.0)), None);
        assert_eq!(moved_along(from, from, 1.0), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(along(from, end, Vec2::new(bad, 0.0)), None);
            assert_eq!(along(Vec2::new(bad, 0.0), end, Vec2::ZERO), None);
            assert_eq!(moved_along(from, end, bad), None);
            assert_eq!(moved_along(from, Vec2::new(0.0, bad), 1.0), None);
        }
    }
}
