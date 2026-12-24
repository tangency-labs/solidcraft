//! The measures that tell two bands of facets round one axis (cylinders or cones) from one sphere
//! or torus through the three circles bounding them: which facets are in which row, how far each row
//! turns, and how far the steps of the mesh round the axis would have it turn.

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

/// The positions in `facets` of the facets of each of two rows round the line through `origin` along
/// the unit `axis`: their corners are on three circles round it within `tol`, and each facet runs
/// from one row's circle to its other. `None` when they are not two such rows. Unlike the sharpest
/// edge between them, this finds the rows of a mesh whose steps round the axis bend more than the
/// rim the rows share.
#[must_use]
pub fn two_rows(
    facets: impl IntoIterator<Item = [[f64; 3]; 3]>,
    origin: [f64; 3],
    axis: [f64; 3],
    tol: f64,
) -> Option<[Vec<usize>; 2]> {
    let mut circles: Vec<(f64, f64)> = Vec::new();
    let mut rows: Vec<((usize, usize), Vec<usize>)> = Vec::new();
    for (i, facet) in facets.into_iter().enumerate() {
        let mut on = [0; 3];
        for (circle, corner) in on.iter_mut().zip(facet) {
            let (h, r) = meridian(corner, origin, axis);
            let known = circles
                .iter()
                .position(|&(a, b)| (a - h).abs() <= tol && (b - r).abs() <= tol);
            *circle = match known {
                Some(k) => k,
                None if circles.len() < 3 => {
                    circles.push((h, r));
                    circles.len() - 1
                }
                None => return None,
            };
        }
        let [a, b, c] = on;
        let between = (a.min(b).min(c), a.max(b).max(c));
        if between.0 == between.1 || on.iter().any(|&k| k != between.0 && k != between.1) {
            return None;
        }
        match rows.iter_mut().find(|(circles, _)| *circles == between) {
            Some((_, row)) => row.push(i),
            None => rows.push((between, vec![i])),
        }
    }
    let [(_, first), (_, second)] = <[_; 2]>::try_from(rows).ok()?;
    Some([first, second])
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

/// The chord of an arc of `radius` that turns twice `half_turn`.
#[must_use]
pub fn chord(half_turn: f64, radius: f64) -> f64 {
    2.0 * radius * det::sin(half_turn)
}

/// How far an arc of `radius` that turns twice `half_turn` stands off the middle of its chord.
#[must_use]
pub fn rise(half_turn: f64, radius: f64) -> f64 {
    // 1 - cos, without the cancellation for a small turn
    let s = det::sin(0.5 * half_turn);
    2.0 * radius * s * s
}

/// Half the turn of an arc of `radius` that stands off its chord as far as an arc of radius `at`
/// turning twice `half_turn` does ([`rise`]): the row a mesher holding one chord height makes along
/// an arc of `radius`, where its step round a circle of radius `at` is twice `half_turn`.
#[must_use]
pub fn turn_rising_alike(half_turn: f64, at: f64, radius: f64) -> f64 {
    let s = det::sin(0.5 * half_turn) * (at / radius).sqrt();
    2.0 * det::asin(s.min(1.0))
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

    /// Two rows of four facets round z between circles of radius 3, 2, and 1 at heights 0, 1, and 3. The
    /// steps round, a quarter turn each, bend far more than the rim between the rows. A facet
    /// across both rows, a fourth circle, or one row alone is no two rows.
    #[test]
    fn two_rows_are_told_by_their_circles() {
        let (origin, axis) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let quarter = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
        let at = |(h, r): (f64, f64), k: usize| [r * quarter[k % 4][0], r * quarter[k % 4][1], h];
        let circles = [(0.0, 3.0), (1.0, 2.0), (3.0, 1.0), (4.0, 3.0)];
        let mut facets = Vec::new();
        for k in 0..4 {
            facets.push([at(circles[0], k), at(circles[0], k + 1), at(circles[1], k)]);
            facets.push([at(circles[1], k), at(circles[1], k + 1), at(circles[2], k)]);
        }
        let rows = |facets: &[[[f64; 3]; 3]]| two_rows(facets.iter().copied(), origin, axis, 1e-9);
        assert_eq!(rows(&facets), Some([vec![0, 2, 4, 6], vec![1, 3, 5, 7]]));
        assert_eq!(rows(&facets[..1]), None);
        for third in [circles[2], circles[3]] {
            let mut more = facets.clone();
            more.push([at(circles[0], 0), at(circles[1], 0), at(third, 0)]);
            assert_eq!(rows(&more), None);
        }
    }

    /// An arc of radius 5 turning 2 asin(3/5) has the chord 6 and stands 5 - 4 off its middle. One of
    /// radius 10 standing 1 off as well has half its turn at acos(9/10), and one of radius 0.4 can
    /// not stand that far off: its turn is taken as whole.
    #[test]
    fn the_chord_and_the_rise_of_an_arc() {
        let half = det::asin(0.6);
        assert!((chord(half, 5.0) - 6.0).abs() < 1e-12);
        assert!((rise(half, 5.0) - 1.0).abs() < 1e-12);
        let alike = turn_rising_alike(half, 5.0, 10.0);
        assert!((alike - det::acos(0.9)).abs() < 1e-12);
        assert!((rise(alike, 10.0) - 1.0).abs() < 1e-12);
        assert!((turn_rising_alike(half, 5.0, 0.4) - std::f64::consts::PI).abs() < 1e-12);
    }
}
