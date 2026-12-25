//! The measures that tell two bands of facets round one axis (cylinders or cones) from one sphere
//! or torus through the three circles bounding them.

use crate::analytic::Analytic;
use crate::det;
use crate::vector::dot;

/// The furthest the middle of a side of `facets` is from `on`.
#[must_use]
pub fn middle_off(facets: impl IntoIterator<Item = [[f64; 3]; 3]>, on: &Analytic) -> f64 {
    facets
        .into_iter()
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .map(|(p, q)| {
            let middle = [
                (p[0] + q[0]) * 0.5,
                (p[1] + q[1]) * 0.5,
                (p[2] + q[2]) * 0.5,
            ];
            on.signed_distance(middle).abs()
        })
        .fold(0.0, f64::max)
}

/// The two circles round the line through `origin` along the unit `axis` that every one of `points`
/// is on within `tol`, each as its height along the axis and its radius. `None` when they are on
/// more, or on one.
#[must_use]
pub fn two_circles(
    points: impl IntoIterator<Item = [f64; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<[(f64, f64); 2]> {
    let mut found: Vec<(f64, f64)> = Vec::new();
    for p in points {
        let (h, r) = meridian(p, origin, axis);
        if !found
            .iter()
            .any(|&(a, b)| (a - h).abs() <= tol && (b - r).abs() <= tol)
        {
            if found.len() == 2 {
                return None;
            }
            found.push((h, r));
        }
    }
    found.try_into().ok()
}

/// Whether a facet of `past`, on the far side of one of a band's two `circles` ([`two_circles`]),
/// leads on to a circle as far from that one as the band's other circle is, and not straight ahead:
/// the two rows then turn by equal angles about one centre, as the rows of a round do. A row ending
/// on the axis counts, a flat facet does not.
#[must_use]
pub fn turns_on_alike(
    circles: [(f64, f64); 2],
    past: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> bool {
    let [p, q] = circles;
    past.into_iter().any(|facet| {
        let corners = facet.map(|v| meridian(v, origin, axis));
        [(p, q), (q, p)].into_iter().any(|(shared, other)| {
            let mut off = corners
                .into_iter()
                .filter(|c| (c.0 - shared.0).abs() > tol || (c.1 - shared.1).abs() > tol);
            let (Some(next), None) = (off.next(), off.next()) else {
                return false;
            };
            let chord = |to: (f64, f64)| {
                let (up, out) = (to.0 - shared.0, to.1 - shared.1);
                (up * up + out * out).sqrt()
            };
            // where the next circle would be if the band ran straight on
            let ahead = (2.0 * shared.0 - other.0, 2.0 * shared.1 - other.1);
            // each end of a chord is held to its circle within `tol`, so equal ones differ by twice
            // that at most
            (next.0 - shared.0).abs() > tol
                && (chord(next) - chord(other)).abs() <= 2.0 * tol
                && ((next.0 - ahead.0).abs() > 2.0 * tol || (next.1 - ahead.1).abs() > 2.0 * tol)
        })
    })
}

/// Half the widest angle that a side of `facets` turns round the line through `origin` along the
/// unit `axis`, of the sides on a circle round it (both ends at one height and radius within `tol`):
/// half the coarsest step round the axis. `None` when no side is on such a circle.
#[must_use]
pub fn half_step(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<f64> {
    facets
        .into_iter()
        .flat_map(|[a, b, c]| [(a, b), (b, c), (c, a)])
        .filter_map(|(p, q)| {
            let ((h0, r0), (h1, r1)) = (meridian(p, origin, axis), meridian(q, origin, axis));
            if (h1 - h0).abs() > tol || (r1 - r0).abs() > tol || r0.min(r1) <= tol {
                return None;
            }
            let chord = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
            Some(det::asin((dot(chord, chord).sqrt() / (r0 + r1)).min(1.0)))
        })
        .reduce(f64::max)
}

/// The circles of two rows of facets that share one, each a height and a radius ([`two_circles`]):
/// the first row's other circle, the shared one (the nearest two), and the second row's other one.
#[must_use]
pub fn in_a_row(first: [(f64, f64); 2], second: [(f64, f64); 2]) -> [(f64, f64); 3] {
    let apart = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs().max((a.1 - b.1).abs());
    let [a, b] = first;
    let [c, d] = second;
    [[a, b, d], [b, a, d], [a, b, c], [b, a, c]]
        .into_iter()
        .zip([c, c, d, d])
        .min_by(|(x, near_x), (y, near_y)| apart(x[1], *near_x).total_cmp(&apart(y[1], *near_y)))
        .map_or([a, b, d], |(circles, _)| circles)
}

/// How far the middle one of three `circles` round one axis, each a height and a radius, is from the
/// ball centred on that axis that the outer two are on. Any three circles are on some torus, but
/// only those of a ball are on one ball. `None` when no one ball has the outer two.
#[must_use]
pub fn off_ball([p, m, q]: [(f64, f64); 3]) -> Option<f64> {
    let up = q.0 - p.0;
    // the centre's height above the first circle, as far from both outer ones
    let centre = (up * up + q.1 * q.1 - p.1 * p.1) / (2.0 * up);
    let from_centre = |c: (f64, f64)| {
        let h = c.0 - p.0 - centre;
        (h * h + c.1 * c.1).sqrt()
    };
    // the two distances' difference from that of their squares: from the far centre of outer circles
    // level but for rounding, the distances themselves round to one number
    let h = m.0 - p.0;
    let squares = h * (h - 2.0 * centre) + (m.1 - p.1) * (m.1 + p.1);
    let off = squares.abs() / (from_centre(m) + from_centre(p));
    off.is_finite().then_some(off)
}

/// How far the middle one of three `circles` round one axis, each a height and a radius, is from the
/// round that goes on smoothly at the first from a face of unit `normal` there ([`rim_normal`]) and
/// ends at the last. Three circles alone are on some torus, but only a rounded edge's are on the one
/// its neighbour runs into. `None` when that round is a straight line.
#[must_use]
pub fn off_smooth_round([p, m, q]: [(f64, f64); 3], normal: (f64, f64)) -> Option<f64> {
    let (up, out) = (q.0 - p.0, q.1 - p.1);
    // the centre is on the normal, as far from the last circle as from the first
    let to_centre = (up * up + out * out) / (2.0 * (normal.0 * up + normal.1 * out));
    let (h, r) = (m.0 - p.0, m.1 - p.1);
    let (from_h, from_r) = (h - normal.0 * to_centre, r - normal.1 * to_centre);
    // from the squares, as in off_ball: the centre is as far off when the last circle is straight ahead
    let squares = h * h + r * r - 2.0 * to_centre * (normal.0 * h + normal.1 * r);
    let off = squares.abs() / ((from_h * from_h + from_r * from_r).sqrt() + to_centre.abs());
    off.is_finite().then_some(off)
}

/// The unit normal, along the unit `axis` and away from it, that `normal_at` gives where a side of
/// `facet` is on `circle` (a height and a radius round the line through `origin`) within `tol`.
/// `None` when no side is on it, or the normal there points round the axis.
#[must_use]
pub fn rim_normal(
    facet: [[f64; 3]; 3],
    circle: (f64, f64),
    normal_at: impl Fn([f64; 3]) -> [f64; 3],
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<(f64, f64)> {
    let mut on = facet.into_iter().filter(|&p| {
        let (h, r) = meridian(p, origin, axis);
        (h - circle.0).abs() <= tol && (r - circle.1).abs() <= tol
    });
    let (Some(p), Some(_)) = (on.next(), on.next()) else {
        return None;
    };
    let normal = normal_at(p);
    let (h, r) = meridian(p, origin, axis);
    let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let along = dot(normal, axis);
    let away = (dot(normal, v) - along * h) / r;
    let length = (along * along + away * away).sqrt();
    // a face round the same axis has all of its normal in this half-plane
    (length > 0.5).then(|| (along / length, away / length))
}

/// The height of `p` along the unit `axis` from `origin`, and its distance from that line.
fn meridian(p: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> (f64, f64) {
    let v = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
    let h = dot(v, axis);
    let out = [v[0] - axis[0] * h, v[1] - axis[1] * h, v[2] - axis[2] * h];
    (h, dot(out, out).sqrt())
}

/// Half the angle an arc of `radius` turns between two circles round one axis, each a height and a
/// radius ([`two_circles`]): from the chord between them in the meridian half-plane.
#[must_use]
pub fn half_turn([(h0, r0), (h1, r1)]: [(f64, f64); 2], radius: f64) -> f64 {
    let (up, out) = (h1 - h0, r1 - r0);
    let chord = (up * up + out * out).sqrt();
    det::asin((chord / (2.0 * radius)).min(1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a cylinder of radius 5 about z, the chord from (3, 4) to (-3, 4) has its middle at
    /// (0, 4), 1 inside; so has the slant side to (3, 4, 2), and the upright side is on it.
    #[test]
    fn the_middle_of_a_side_is_measured() {
        let on = Analytic::Cylinder {
            axis: [0.0, 0.0, 1.0],
            point: [0.0; 3],
            radius: 5.0,
        };
        let facet = [[3.0, 4.0, 0.0], [-3.0, 4.0, 0.0], [3.0, 4.0, 2.0]];
        assert!((middle_off([facet], &on) - 1.0).abs() < 1e-12);
    }

    /// Heights and radii on the circle of radius 5 about (0, 0): (0, 5), (3, 4) and (4.8, 1.4) are
    /// equal chords of √10, and (-1.4, 4.8), (3, 4) and the pole (5, 0) of √20. A flat face to the
    /// axis, a straight run on, and a chord of 4 after one of √10 are no such row.
    #[test]
    fn a_round_turns_on_alike_past_its_band() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        // a facet across the rim at height `h`, radius `r`, to a third corner
        let past = |h: f64, r: f64, third: [f64; 3]| [[[r, 0.0, h], [0.0, r, h], third]];
        let goes_on = |circles, facets| turns_on_alike(circles, facets, origin, axis, 1e-9);
        let band = [(0.0, 5.0), (3.0, 4.0)];
        assert!(goes_on(band, past(3.0, 4.0, [1.4, 0.0, 4.8])));
        assert!(goes_on([band[1], band[0]], past(3.0, 4.0, [1.4, 0.0, 4.8])));
        assert!(goes_on(
            [(-1.4, 4.8), (3.0, 4.0)],
            past(3.0, 4.0, [0.0, 0.0, 5.0])
        ));
        assert!(!goes_on(band, past(3.0, 4.0, [4.0, 0.0, 7.0])));
        let cylinder = [(0.0, 4.0), (4.0, 4.0)];
        assert!(!goes_on(cylinder, past(4.0, 4.0, [0.0, 0.0, 4.0])));
        assert!(!goes_on(cylinder, past(4.0, 4.0, [4.0, 0.0, 8.0])));
    }

    /// From (0, 0, 1) along z: heights 0 and 4, radii 2 and 5. The chord is 5, which on an arc of
    /// radius 5 turns 2 asin(1/2), and on one of radius 1 is taken as the half circle.
    #[test]
    fn two_circles_and_the_turn_between_them() {
        let (origin, axis) = ([0.0, 0.0, 1.0], [0.0, 0.0, 1.0]);
        let low = [[2.0, 0.0, 1.0], [0.0, 2.0, 1.0]];
        let high = [[5.0, 0.0, 5.0], [0.0, -5.0, 5.0]];
        let both = low.into_iter().chain(high);
        let circles = two_circles(both.clone(), origin, axis, 1e-9).unwrap();
        assert_eq!(circles, [(0.0, 2.0), (4.0, 5.0)]);
        assert!(two_circles(low, origin, axis, 1e-9).is_none());
        let third = both.chain([[1.0, 0.0, 9.0]]);
        assert!(two_circles(third, origin, axis, 1e-9).is_none());
        let sixth = std::f64::consts::FRAC_PI_6;
        assert!((half_turn(circles, 5.0) - sixth).abs() < 1e-12);
        assert!((half_turn(circles, 1.0) - 3.0 * sixth).abs() < 1e-12);
    }

    /// On the ball of radius 5 about (0, 0), as heights and radii: (0, 5), (3, 4) and the pole (5, 0). Its
    /// outer two leave the ball centred on the axis no choice, and (3, 3) is 5 - √18 inside it.
    #[test]
    fn only_the_circles_of_a_ball_are_on_one_ball() {
        let ball = [(0.0, 5.0), (3.0, 4.0), (5.0, 0.0)];
        assert_eq!(in_a_row([ball[0], ball[1]], [ball[2], ball[1]]), ball);
        assert_eq!(in_a_row([ball[1], ball[0]], [ball[1], ball[2]]), ball);
        assert!(off_ball(ball).unwrap() < 1e-12);
        let cones = [ball[0], (3.0, 3.0), ball[2]];
        assert!((off_ball(cones).unwrap() - (5.0 - 18.0_f64.sqrt())).abs() < 1e-12);
        assert!(off_ball([(1.0, 5.0), (3.0, 4.0), (1.0, 2.0)]).is_none());
    }

    /// The round of radius 5 about height 0 and radius 10 leaves a flat face at (5, 10), passes (4, 13) and
    /// meets a cylinder at (0, 15). One leaving a flat face at (0, 15) for (5, 10) is about (5, 15), √5 from
    /// (4, 13); one leaving a cone at (5, 10) straight towards (0, 15) is no round.
    #[test]
    fn only_a_rounded_edge_goes_on_smoothly() {
        let round = [(5.0, 10.0), (4.0, 13.0), (0.0, 15.0)];
        let back = [round[2], round[1], round[0]];
        assert!(off_smooth_round(round, (1.0, 0.0)).unwrap() < 1e-12);
        assert!(off_smooth_round(back, (0.0, 1.0)).unwrap() < 1e-12);
        assert!(
            (off_smooth_round(back, (1.0, 0.0)).unwrap() - (5.0 - 5.0_f64.sqrt())).abs() < 1e-12
        );
        let half = std::f64::consts::FRAC_1_SQRT_2;
        assert!(off_smooth_round(round, (half, half)).is_none());
    }

    /// A ring raised 2 on a flat face, back on it at radius 25 but for rounding: the ball and the smooth round
    /// through its outer circles are both that flat face, and the middle circle is 2 off it.
    #[test]
    fn a_ring_that_ends_level_is_on_no_round() {
        for level in [1e-15, -1e-15, 1e-9] {
            let ring = [(0.0, 10.0), (2.0, 20.0), (level, 25.0)];
            assert!((off_ball(ring).unwrap() - 2.0).abs() < 1e-6, "{level}");
            assert!(
                (off_smooth_round(ring, (1.0, 0.0)).unwrap() - 2.0).abs() < 1e-6,
                "{level}"
            );
        }
    }

    /// The side from (3, 4, 2) to (4, 3, 2) is on the circle of height 2 and radius 5 round z, the third
    /// corner is not: a flat face's normal there is along the axis, a cylinder's straight away from it.
    #[test]
    fn the_normal_at_a_rim_is_along_or_away_from_the_axis() {
        let facet = [[0.0, 0.0, 2.0], [3.0, 4.0, 2.0], [4.0, 3.0, 2.0]];
        let at = |circle, normal_at: fn([f64; 3]) -> [f64; 3]| {
            rim_normal(facet, circle, normal_at, [0.0; 3], [0.0, 0.0, 1.0], 1e-9)
        };
        assert_eq!(at((2.0, 5.0), |_| [0.0, 0.0, 1.0]), Some((1.0, 0.0)));
        let (along, away) = at((2.0, 5.0), |p| [p[0] / 5.0, p[1] / 5.0, 0.0]).unwrap();
        assert!(along.abs() < 1e-12 && (away - 1.0).abs() < 1e-12);
        assert!(at((2.0, 0.0), |_| [0.0, 0.0, 1.0]).is_none());
        // round the axis, as a face cutting the band off sideways has it
        assert!(at((2.0, 5.0), |p| [-p[1] / 5.0, p[0] / 5.0, 0.0]).is_none());
    }

    /// Round z, the side from (5, 0, 0) to (0, 5, 0) turns a quarter, so half of it is π/4; the other
    /// two sides climb to (3, 0, 2) and are on no circle round z.
    #[test]
    fn the_step_round_the_axis_is_of_the_sides_on_a_circle() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let facet = [[5.0, 0.0, 0.0], [0.0, 5.0, 0.0], [3.0, 0.0, 2.0]];
        let step = half_step([facet], origin, axis, 1e-9).unwrap();
        assert!((step - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        let slant = [[5.0, 0.0, 0.0], [0.0, 4.0, 1.0], [3.0, 0.0, 2.0]];
        assert!(half_step([slant], origin, axis, 1e-9).is_none());
    }
}
