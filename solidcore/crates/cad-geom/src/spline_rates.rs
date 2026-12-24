//! The rates of a cubic spline through points, each with its place along the curve, kept from
//! running a span back over itself (SolidCraft #37189). A spline with no break in its curvature
//! overshoots where the points' pace changes, and an outline that runs a hair past a corner and
//! back is no simple loop.
//!
//! | Function | What it gives |
//! |---|---|
//! | [`first_rate`] | how fast, and which way, a curve through points sets out from the first |
//! | [`one_way`] | the rates changed where a span would run back against its chord |

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom;

/// How fast, and which way, a curve through `points` (each with its place, rising or falling) goes
/// at the first of them, per unit of place: through the five points there, as near as the cubic
/// spline between them is. Where the points' pace changes among them that can point away from the
/// second; then through three, and then straight to the second.
pub fn first_rate(points: impl IntoIterator<Item = (f64, Vec2)>) -> Vec2 {
    let near: Vec<(f64, Vec2)> = points.into_iter().take(5).collect();
    let through = |n: usize| polynomial_rate(near.get(..n).unwrap_or(&near));
    let straight = through(2);
    let mut read = [5, 3].into_iter().map(through);
    read.find(|rate| rate.dot(straight) > 0.0)
        .unwrap_or(straight)
}

/// How fast, and which way, the polynomial through `points` (each with its place) goes at the first:
/// Newton's divided differences, each by how far the first is from the points already in it.
fn polynomial_rate(points: &[(f64, Vec2)]) -> Vec2 {
    let (places, mut apart): (Vec<f64>, Vec<Vec2>) = points.iter().copied().unzip();
    let (mut way, mut by) = (Vec2::ZERO, 1.0);
    for k in 1..places.len() {
        let ends = places.iter().zip(places.iter().skip(k));
        apart = apart
            .iter()
            .zip(apart.iter().skip(1))
            .zip(ends)
            .map(|((p, q), (a, b))| (*q - *p) * (1.0 / (b - a)))
            .collect();
        if let (Some(d), Some(first), Some(last)) = (apart.first(), places.first(), places.get(k)) {
            way += *d * by;
            by *= first - last;
        }
    }
    way
}

/// Changes `rates` (at `points`, `spans` apart) where the cubic between two of the points would
/// run back against its chord. A rate that points back along either chord it joins, where the two
/// chords run on, becomes that of the parabola through its point and the two beside it. Then each
/// is slowed to at most three times the chord's own rate along it, with which a cubic that sets
/// out and arrives along its chord runs one way (Fritsch and Carlson 1980). The curve stays
/// smooth, and where no span runs back nothing changes.
pub fn one_way(points: &[Vec2], spans: &[f64], rates: &mut [Vec2]) {
    for ((p, h), m) in points
        .windows(3)
        .zip(spans.windows(2))
        .zip(rates.iter_mut().skip(1))
    {
        let ([p0, p1, p2], [h0, h1]) = (p, h) else {
            continue;
        };
        let (before, after) = (*p1 - *p0, *p2 - *p1);
        if before.dot(after) > 0.0 && (m.dot(before) < 0.0 || m.dot(after) < 0.0) {
            *m = (before * (h1 / h0) + after * (h0 / h1)) * (1.0 / (h0 + h1));
        }
    }
    // A span slowed once stays one way however its neighbours slow it, so each is slowed at most
    // once.
    for _ in 0..spans.len() {
        let mut slowed = false;
        for (i, (pair, h)) in points.windows(2).zip(spans).enumerate() {
            let ([p, q], Some([m0, m1])) =
                (pair, rates.get_mut(i..).and_then(<[Vec2]>::first_chunk_mut))
            else {
                continue;
            };
            let chord = *q - *p;
            // The cubic's first and last arms along the chord, in chords.
            let arm = |m: Vec2| m.dot(chord) * h / (3.0 * chord.dot(chord));
            let (a, b) = (arm(*m0), arm(*m1));
            if a < 0.0 || b < 0.0 || a + b <= 1.0 + (a * b).sqrt() {
                continue;
            }
            for (m, arm) in [(m0, a), (m1, b)] {
                if arm > 1.0 {
                    *m = *m * (1.0 / arm);
                    slowed = true;
                }
            }
        }
        if !slowed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(at: &[(f64, f64)]) -> Vec<(f64, Vec2)> {
        at.iter().map(|(s, x)| (*s, Vec2::new(*x, 0.0))).collect()
    }

    /// Through a parabola's points, x = s + s^2, the rate at each end is the parabola's own (1 at
    /// s 0, 7 at s 3), whichever way the places run.
    #[test]
    fn the_first_rate_is_the_polynomials_own() {
        let points = line(&[(0.0, 0.0), (1.0, 2.0), (2.0, 6.0), (3.0, 12.0)]);
        assert!((first_rate(points.iter().copied()).x - 1.0).abs() < 1e-12);
        assert!((first_rate(points.iter().rev().copied()).x - 7.0).abs() < 1e-12);
    }

    /// Four points a unit apart in place and in x, and a fifth 1.5 on in place. 0.9 on in x, five
    /// points still read it running on. 0.2 on, they read it running back, and so do three, whose
    /// rate there is 0.2/1.5 less 1.5 (1 - 0.2/1.5)/2.5, or -0.387: it goes straight, at 0.2/1.5.
    #[test]
    fn a_first_rate_never_points_away_from_the_second_point() {
        let to = |x: f64| {
            line(&[
                (0.0, 0.0),
                (1.0, 1.0),
                (2.0, 2.0),
                (3.0, 3.0),
                (4.5, 3.0 + x),
            ])
        };
        assert!(first_rate(to(0.9).into_iter().rev()).x > 0.0);
        assert!((first_rate(to(0.2).into_iter().rev()).x - 0.2 / 1.5).abs() < 1e-12);
    }

    /// Rates of 1 along a unit chord stay as they are, and so do arms of 1.2 and 0.5 chords, which
    /// run one way (1.7 is under 1 + sqrt(0.6)); arms of 2 and 1 chords do not, and become 1 and 1.
    #[test]
    fn only_a_span_that_runs_back_is_slowed() {
        let points = [Vec2::ZERO, Vec2::new(1.0, 0.0)];
        for (a, b, to) in [
            (1.0, 1.0, [1.0, 1.0]),
            (3.6, 1.5, [3.6, 1.5]),
            (6.0, 3.0, [3.0, 3.0]),
        ] {
            let mut rates = [Vec2::new(a, 0.0), Vec2::new(b, 0.0)];
            one_way(&points, &[1.0], &mut rates);
            assert!(
                (rates[0].x - to[0]).abs() < 1e-12 && (rates[1].x - to[1]).abs() < 1e-12,
                "{a} {b}: {rates:?}"
            );
        }
    }

    /// A rate that points back along chords of 1 and 3 that run on becomes the parabola's, whose
    /// rate at the middle of three points at places 0, 1 and 2 is half of 1 + 3.
    #[test]
    fn a_rate_that_points_back_between_chords_that_run_on_is_the_parabolas() {
        let points = [0.0, 1.0, 4.0].map(|x| Vec2::new(x, 0.0));
        let mut rates = [1.0, -0.5, 3.0].map(|x| Vec2::new(x, 0.0));
        one_way(&points, &[1.0, 1.0], &mut rates);
        assert!((rates[1].x - 2.0).abs() < 1e-12, "{rates:?}");
    }
}
