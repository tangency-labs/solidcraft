//! Points on one circle in the plane, and lines straight out from a circle's centre: the
//! plain-number steps a drawing's pitch circle (a centre line circle through hole centres, with a
//! radial centre line through each hole) is built from. The circle through three points is the
//! kernel's (`three_point_circle`); these choose the three and check the rest against it, or find
//! the ends of points that lie on one line instead (a centre line through hole centres). A centre
//! mark's arm or a centre line's end, dragged along its own line, is moved here too, and a centre
//! mark's cross with a gap is laid out here ([`gapped_cross`]).

use crate::prelude::*;
use cad_values::Vec2;

/// How far `p` stands off the line through `a` along the unit `along`: positive on its left.
#[must_use]
pub fn off_line(a: Vec2, along: Vec2, p: Vec2) -> f64 {
    along.cross(p - a)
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

/// A centre mark's cross with a gap between its small cross and its arms, as a drawing's centre
/// style draws it about a circle of `radius` at `centre`. First the four arms, along +x, +y, -x and
/// -y in that order, each from its inner end, `mark / 2 + gap` out from `centre`, to its outer end,
/// `radius` plus its own `overshoot` out. Then the small cross, `mark` across: from -x to +x, then
/// from -y to +y. `None` when an arm doesn't reach past the gap (a circle too small for it, so the
/// caller keeps the plain cross), or when a value isn't finite, or `mark` or `gap` is negative.
#[must_use]
pub fn gapped_cross(
    centre: Vec2,
    radius: f64,
    overshoot: [f64; 4],
    mark: f64,
    gap: f64,
) -> Option<([[Vec2; 2]; 4], [[Vec2; 2]; 2])> {
    let half = mark / 2.0;
    let inner = half + gap;
    // Written so a NaN fails each test: an arm reaches past the gap only when its end is beyond it.
    let sound = centre.is_finite() && radius.is_finite() && half >= 0.0 && gap >= 0.0;
    if !sound
        || !inner.is_finite()
        || !overshoot
            .iter()
            .all(|o| o.is_finite() && radius + o > inner)
    {
        return None;
    }
    let ways = [
        Vec2::new(1.0, 0.0),
        Vec2::new(0.0, 1.0),
        Vec2::new(-1.0, 0.0),
        Vec2::new(0.0, -1.0),
    ];
    let mut arms = [[centre; 2]; 4];
    for ((arm, way), o) in arms.iter_mut().zip(ways).zip(overshoot) {
        *arm = [centre + way * inner, centre + way * (radius + o)];
    }
    let (across, up) = (Vec2::new(half, 0.0), Vec2::new(0.0, half));
    Some((
        arms,
        [
            [centre - across, centre + across],
            [centre - up, centre + up],
        ],
    ))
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

    /// A cross with a gap about a circle of radius 3 at (10, 20): each arm starts the half mark plus
    /// the gap out (1 + 0.5) and ends its own overshoot past the circle, in +x, +y, -x, -y order,
    /// inner end first; the small cross is 2 across. An arm that ends at the gap or short of it, a
    /// negative mark or gap, and a value that isn't finite give none.
    #[test]
    fn a_gapped_cross_starts_its_arms_past_the_small_cross_and_the_gap() {
        let centre = Vec2::new(10.0, 20.0);
        let (arms, small) = gapped_cross(centre, 3.0, [2.0, 1.0, 4.0, 0.0], 2.0, 0.5).unwrap();
        let want = [
            [(11.5, 20.0), (15.0, 20.0)],
            [(10.0, 21.5), (10.0, 24.0)],
            [(8.5, 20.0), (3.0, 20.0)],
            [(10.0, 18.5), (10.0, 17.0)],
        ];
        for (arm, [inner, outer]) in arms.iter().zip(want) {
            assert!(
                arm[0].dist(Vec2::new(inner.0, inner.1)) < 1e-12
                    && arm[1].dist(Vec2::new(outer.0, outer.1)) < 1e-12,
                "{arm:?}"
            );
        }
        let [across, up] = small;
        assert!(
            across[0].dist(Vec2::new(9.0, 20.0)) < 1e-12
                && across[1].dist(Vec2::new(11.0, 20.0)) < 1e-12
        );
        assert!(
            up[0].dist(Vec2::new(10.0, 19.0)) < 1e-12 && up[1].dist(Vec2::new(10.0, 21.0)) < 1e-12
        );
        // No small cross: the arms start at the gap.
        let (arms, _) = gapped_cross(centre, 3.0, [2.0; 4], 0.0, 1.0).unwrap();
        assert!(arms[0][0].dist(Vec2::new(11.0, 20.0)) < 1e-12, "{arms:?}");

        assert_eq!(
            gapped_cross(centre, 1.0, [0.5, 2.0, 2.0, 2.0], 2.0, 0.5),
            None,
            "+x ends at the gap"
        );
        assert_eq!(
            gapped_cross(centre, 1.0, [0.4, 2.0, 2.0, 2.0], 2.0, 0.5),
            None,
            "+x ends short of it"
        );
        assert!(
            gapped_cross(centre, 1.0, [0.6, 2.0, 2.0, 2.0], 2.0, 0.5).is_some(),
            "just past it"
        );
        assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], -1.0, 0.5), None);
        assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], 2.0, -0.5), None);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(
                gapped_cross(Vec2::new(bad, 0.0), 3.0, [2.0; 4], 2.0, 0.5),
                None
            );
            assert_eq!(gapped_cross(centre, bad, [2.0; 4], 2.0, 0.5), None);
            assert_eq!(
                gapped_cross(centre, 3.0, [2.0, bad, 2.0, 2.0], 2.0, 0.5),
                None
            );
            assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], bad, 0.5), None);
            assert_eq!(gapped_cross(centre, 3.0, [2.0; 4], 2.0, bad), None);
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
