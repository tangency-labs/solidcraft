//! Knots a rounding error beside the place they belong on, put exactly there ([`gather_knots`]):
//! what a map of an edge's parameter onto a patch's side leaves behind (`fill_iso`). From
//! solidcore's `knot_cut` (SolidCraft main); scx has no such call.

use crate::bspline::HPoint;
use solidcraft_math::vec_geom::Vec3Geom;
use solidcraft_values::Vec3;

/// Puts every knot of a clamped B-spline within `tol` of a place exactly on it: the domain's ends
/// first, then `places` (increasing; one within `tol` of an end is that end). The end knots
/// themselves never move, so the domain stays.
///
/// For knots that a map of the parameter left a rounding error beside the place they belong on.
/// Moving a knot by at most `tol` moves the curve by at most about `tol` times its speed. Knots
/// that meet on one place can repeat there more often than a continuous spline's may (`degree`
/// times inside, `degree + 1` at an end). The spans between them had shrunk to `tol`, and the
/// extra knots go with the control points those spans had to themselves, the curve's own first
/// and last points always kept. On a curve of bounded speed these points are the one kept beside
/// them, to the same rounding. A curve can also run a real distance within so short a span (a
/// corner drawn in `1e-13` of the parameter), so `one_point` is asked of each point that goes
/// and the one kept for it, and where it says no nothing is gathered ([`one_point_within`] for
/// homogeneous points).
///
/// Returns whether anything changed. Left alone: such a curve, counts that do not match the
/// degree, knots that are not finite, descend or are not clamped, a domain not wider than
/// `4 tol`, and a vector that already repeats a knot more often than that (a spline that may
/// truly jump there).
pub fn gather_knots<T>(
    degree: usize,
    knots: &mut Vec<f64>,
    points: &mut Vec<T>,
    places: &[f64],
    tol: f64,
    one_point: impl Fn(&T, &T) -> bool,
) -> bool {
    let (Some(&lo), Some(&hi)) = (knots.first(), knots.last()) else {
        return false;
    };
    let count = degree
        .checked_add(1)
        .and_then(|d| d.checked_add(points.len()));
    let fits = degree >= 1 && points.len() > degree && count == Some(knots.len());
    let ordered = knots.iter().all(|k| k.is_finite())
        && !knots.windows(2).any(|w| matches!(w, [a, b] if b < a));
    let clamped = knots.iter().take(degree + 1).all(|k| *k == lo)
        && knots.iter().rev().take(degree + 1).all(|k| *k == hi);
    let wide = hi - lo > 4.0 * tol;
    if !(fits && ordered && clamped && wide) || excess_knots(degree, knots).any(|(_, _, n)| n > 0) {
        return false;
    }
    let mut changed = false;
    let mut moved = knots.clone();
    for k in &mut moved {
        let to = if *k - lo <= tol {
            lo
        } else if hi - *k <= tol {
            hi
        } else {
            places
                .iter()
                .copied()
                .find(|b| (b - *k).abs() <= tol && b - lo > tol && hi - b > tol)
                .unwrap_or(*k)
        };
        if to != *k {
            *k = to;
            changed = true;
        }
    }
    if !changed {
        return false;
    }
    // With `n` knots too many in a run that starts at knot `at`: the control point the curve
    // passes through at the run's left is `at - 1`, and the `n` after it have no span left. At
    // the start the curve's own first point is point 0, and at the end its own last one is the
    // one kept instead.
    let mut drop_knots = vec![false; knots.len()];
    let mut drop_points = vec![false; points.len()];
    for (at, end, n) in excess_knots(degree, &moved) {
        let (from, kept) = match end {
            Some(RunEnd::Start) => (1, 0),
            Some(RunEnd::Finish) => (at.saturating_sub(1), points.len() - 1),
            None => (at, at.saturating_sub(1)),
        };
        let Some(kept) = points.get(kept) else {
            return false;
        };
        let mut going = points.iter().skip(from).take(n);
        if !going.all(|p| one_point(p, kept)) {
            return false;
        }
        for flag in drop_knots.iter_mut().skip(at).take(n) {
            *flag = true;
        }
        for flag in drop_points.iter_mut().skip(from).take(n) {
            *flag = true;
        }
    }
    *knots = moved;
    let mut flags = drop_knots.into_iter();
    knots.retain(|_| !flags.next().unwrap_or(false));
    let mut flags = drop_points.into_iter();
    points.retain(|_| !flags.next().unwrap_or(false));
    true
}

/// Whether putting one control point `(w' P', w')` of the rational curve on `points` in the place
/// of another `(w P, w)` moves the curve by at most `most`, at every parameter.
///
/// With `N` the point's basis function and `W'` the new denominator, the curve `C` moves by
/// `N (w' (P' - P) + (w' - w) (P - C)) / W'`. The weights are positive, so `N w' <= W'` and
/// `W'` is at least the least weight; `C` and `P` lie in the hull of the control points, no
/// farther apart than the control polygon is long. So the move is at most
/// `|P' - P| + |w' - w| / w_min * length`. A weight that is not positive, or a point that is not
/// finite, is no point's equal.
pub fn one_point_within(points: &[HPoint], most: f64) -> impl Fn(&HPoint, &HPoint) -> bool + use<> {
    let least = points.iter().map(|p| p.w).fold(f64::INFINITY, f64::min);
    let places: Vec<Vec3> = points.iter().filter_map(|p| p.project()).collect();
    let whole = least > 0.0 && places.len() == points.len();
    let length: f64 = places
        .windows(2)
        .map(|w| if let [a, b] = w { a.dist(*b) } else { 0.0 })
        .sum();
    move |a, b| {
        let (Some(p), Some(q)) = (a.project(), b.project()) else {
            return false;
        };
        whole && p.dist(q) + (a.w - b.w).abs() / least * length <= most
    }
}

/// Which end of the knot vector a run of equal knots is.
#[derive(Clone, Copy)]
enum RunEnd {
    Start,
    Finish,
}

/// Each run of equal knots: where it starts, whether it is an end of the vector, and how many
/// knots it has beyond a clamped continuous spline's (`degree` inside, `degree + 1` at an end).
fn excess_knots(
    degree: usize,
    knots: &[f64],
) -> impl Iterator<Item = (usize, Option<RunEnd>, usize)> + '_ {
    let mut at = 0;
    knots.chunk_by(|a, b| a == b).map(move |run| {
        let start = at;
        at += run.len();
        let end = if start == 0 {
            Some(RunEnd::Start)
        } else if at == knots.len() {
            Some(RunEnd::Finish)
        } else {
            None
        };
        let most = degree + usize::from(end.is_some());
        (start, end, run.len().saturating_sub(most))
    })
}

#[cfg(test)]
mod tests {
    use super::{gather_knots, one_point_within};
    use crate::bspline::HPoint;
    use solidcraft_values::Vec3;

    /// The curve at `t`, by the basis recurrence on the span that holds `t`.
    fn at(degree: usize, knots: &[f64], points: &[f64], t: f64) -> f64 {
        let span = (degree..points.len()).rev().find(|&i| knots[i] <= t && knots[i] < knots[i + 1]).unwrap();
        let mut d: Vec<f64> = (0..=degree).map(|j| points[span - degree + j]).collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let (lo, hi) = (knots[span - degree + j], knots[span + 1 + j - r]);
                let a = (t - lo) / (hi - lo);
                d[j] = (1.0 - a) * d[j - 1] + a * d[j];
            }
        }
        d[degree]
    }

    /// Knots a rounding error beside a place go onto it, the ends never move, and where more
    /// meet than a continuous spline has room for, the ones too many go with their points: the
    /// curve is the same to the distance moved times its speed.
    #[test]
    fn knots_beside_a_place_are_gathered_on_it_and_the_ends_stay() {
        let e = 3e-13;
        // (degree, knots, what they become)
        let cases: [(usize, Vec<f64>, Vec<f64>); 6] = [
            // One knot just under the place, and one just over it.
            (
                2,
                vec![0., 0., 0., 0.5 - e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 1., 1., 1.],
            ),
            (
                2,
                vec![0., 0., 0., 0.5 + e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 1., 1., 1.],
            ),
            // Two that meet there, within the degree and past it.
            (
                2,
                vec![0., 0., 0., 0.5 - e, 0.5 + e, 1., 1., 1.],
                vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.],
            ),
            (
                1,
                vec![0., 0., 0.5 - e, 0.5 + e, 1., 1.],
                vec![0., 0., 0.5, 1., 1.],
            ),
            // Beside the start and the end.
            (
                2,
                vec![0., 0., 0., e, 0.3, 1., 1., 1.],
                vec![0., 0., 0., 0.3, 1., 1., 1.],
            ),
            (
                1,
                vec![0., 0., 0.3, 1. - 2. * e, 1. - e, 1., 1.],
                vec![0., 0., 0.3, 1., 1.],
            ),
        ];
        for (degree, knots, want) in cases {
            // Points of a curve whose control polygon's steps shrink with the spans, as a
            // curve of bounded speed has them: the samples of 3t + 1 at the Greville abscissae,
            // which are the line 3t + 1 itself.
            let points: Vec<f64> = (0..knots.len() - degree - 1)
                .map(|i| 1.0 + 3.0 * knots[i + 1..=i + degree].iter().sum::<f64>() / degree as f64)
                .collect();
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(
                gather_knots(degree, &mut k, &mut p, &[0.5], 1e-12, |a, b| (a - b).abs()
                    <= 1e-10),
                "{knots:?}"
            );
            assert_eq!(k, want);
            assert_eq!(k.len(), p.len() + degree + 1);
            assert_eq!((p.first(), p.last()), (points.first(), points.last()));
            for s in 0..=64 {
                let t = f64::from(s) / 64.0;
                assert!(
                    (at(degree, &k, &p, t) - (1.0 + 3.0 * t)).abs() <= 1e-11,
                    "{knots:?} at {t}"
                );
            }
        }
    }

    /// A place beside an end is that end, which stays; and what is not a clamped continuous
    /// spline, or has nothing beside a place, is left as it is.
    #[test]
    fn gathering_leaves_the_ends_and_what_it_cannot_take() {
        let one_point = |a: &i32, b: &i32| a == b;
        let knots = vec![0., 0., 0., 0.25, 1., 1., 1.];
        let points = vec![1, 2, 3, 4];
        for places in [&[1e-13, 1.0 - 1e-13][..], &[], &[0.5]] {
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(!gather_knots(2, &mut k, &mut p, places, 1e-12, one_point));
            assert_eq!((&k, &p), (&knots, &points));
        }
        for bad in [
            vec![0., 0., 0., 0.25, 1., 1.],
            vec![0., 0., 0.1, 0.25, 1., 1., 1.],
            vec![0., 0., 0., f64::NAN, 1., 1., 1.],
            vec![0., 0., 0., 1e-13, 2e-13, 2e-13, 2e-13],
        ] {
            let (mut k, mut p) = (bad.clone(), points.clone());
            assert!(
                !gather_knots(2, &mut k, &mut p, &[0.25 + 1e-13], 1e-12, one_point),
                "{bad:?}"
            );
            assert_eq!(p, points);
        }
        // A spline that jumps at 0.5 keeps its jump.
        let (mut k, mut p) = (
            vec![0., 0., 0.5, 0.5, 0.5 + 1e-13, 1., 1.],
            vec![0, 1, 2, 3, 4],
        );
        assert!(!gather_knots(1, &mut k, &mut p, &[0.5], 1e-12, one_point));
        assert_eq!(p.len(), 5);
    }

    /// A line that goes up to 1 within 1e-13 of the parameter and down again over the rest: at
    /// the start, at the end and inside, the corner is no rounding and stays, knots and points
    /// as they were. The same knots on a line of even speed lose the extra point.
    #[test]
    fn a_corner_within_a_rounding_error_of_a_place_is_kept() {
        let e = 1e-13;
        let cases = [
            (vec![0., 0., e, 1., 1.], vec![0., 1., 0.]),
            (vec![0., 0., 1. - e, 1., 1.], vec![0., 1., 0.]),
            (vec![0., 0., 0.5, 0.5 + e, 1., 1.], vec![0., 0., 1., 0.]),
        ];
        for (knots, points) in cases {
            let one_point = |a: &f64, b: &f64| (a - b).abs() <= 1e-10;
            let (mut k, mut p) = (knots.clone(), points.clone());
            assert!(!gather_knots(1, &mut k, &mut p, &[0.5], 1e-12, one_point));
            assert_eq!((&k, &p), (&knots, &points));
            // Degree 1: point i is at the knot i + 1.
            let mut even: Vec<f64> = knots[1..knots.len() - 1].to_vec();
            assert!(gather_knots(1, &mut k, &mut even, &[0.5], 1e-12, one_point));
            assert_eq!((k.len(), even.len()), (knots.len() - 1, points.len() - 1));
        }
    }

    /// The bound is a length, however long the curve is elsewhere, and counts the weight: 1e-9 of
    /// it on a polygon 200 long moves the curve by up to 2e-7.
    #[test]
    fn one_point_is_judged_by_how_far_the_curve_moves() {
        let h = |x: f64, w: f64| HPoint::weighted(Vec3::new(x, 0.0, 0.0), w);
        // A corner 1 high beside a segment 1e12 long.
        let long = [h(0.0, 1.0), h(1.0, 1.0), h(0.0, 1.0), h(1e12, 1.0)];
        assert!(!one_point_within(&long, 1e-7)(&long[1], &long[0]));
        assert!(one_point_within(&long, 1e-7)(&long[2], &long[0]));
        let points = [h(0.0, 1.0), h(0.0, 1.0 + 1e-9), h(200.0, 1.0)];
        assert!(!one_point_within(&points, 1e-7)(&points[1], &points[0]));
        assert!(one_point_within(&points, 3e-7)(&points[1], &points[0]));
        // No bound without positive weights.
        let bad = [h(0.0, 1.0), h(0.0, 1.0), h(1.0, -1.0)];
        assert!(!one_point_within(&bad, 1e-7)(&bad[1], &bad[0]));
    }
}
