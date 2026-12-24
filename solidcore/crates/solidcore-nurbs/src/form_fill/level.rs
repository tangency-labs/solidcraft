//! A rational B-spline given one weight at both its ends, its curve and its parameter unchanged:
//! what lets edges of unequal end weights bound one rational patch, whose rows must agree on the
//! weight at each corner they share.
//!
//! The curve's homogeneous form `C(t) = (w(t)·P(t), w(t))` is multiplied by the linear function
//! `f` with `f = 1` at the domain's start and `f = w_start / w_end` at its end. `f` cancels in the
//! projection, `f·w·P / (f·w) = P`, so the point at every parameter is the same one. (A Moebius
//! change of the parameter evens the end weights too, but moves the parameter.)
//!
//! **The product's control points.** `f·C` is a spline of degree `p + 1` with the continuity `C`
//! has at each knot, so each inner knot repeats once more. On a span its blossom is
//! `G(u_1 .. u_{p+1}) = 1/(p+1) · Σ_j f(u_j) · c(u_1 .. u_{p+1} without u_j)`, `c` the blossom of
//! `C` there: symmetric, affine in each argument (`f` is affine) and `f·C` on the diagonal, which
//! is what a blossom is (L. Ramshaw, "Blossoms are polar forms", 1989). Its control point `i` is
//! `G` at the `p + 1` knots after the `i`-th, read on any span its basis function covers.
//!
//! **The weights stay positive.** `p` knots of the raised vector that follow each other but for
//! one left out are `p` successive knots of a refinement of `C`'s own, so each `c(...)` above is
//! a control point knot insertion gives, a convex combination of `C`'s. `f` lies between its two
//! positive end values. So every new weight is at least the least old one times
//! `min(1, w_start / w_end)`.

use super::{Refusal, Result};
use crate::spline_space::Space;
use crate::MAX_SPLINE_DEGREE;

const OP: &str = "geom::form_fill::level";

fn bad(reason: &'static str) -> Refusal {
    Refusal::Invalid {
        operation: OP,
        reason,
    }
}

/// The clamped rational B-spline of `degree` on `knots` with homogeneous control points
/// `(w·x, w·y, w·z, w)`, one degree higher, the same curve at every parameter, with the weight
/// of its first point at both ends (module docs): its knots and control points. Its first point
/// is the given one, its last the given last scaled.
///
/// # Errors
/// Knots or points that are no clamped continuous spline of positive finite weights, a degree
/// already [`MAX_SPLINE_DEGREE`], and end weights so far apart that the result is not finite and
/// positive.
pub fn level_ends(
    degree: usize,
    knots: &[f64],
    points: &[[f64; 4]],
) -> Result<(Vec<f64>, Vec<[f64; 4]>)> {
    if degree >= MAX_SPLINE_DEGREE {
        return Err(bad("the degree cannot be raised"));
    }
    let space = Space::new(degree, knots.to_vec()).map_err(|_| bad("the knots are not clamped"))?;
    if points.len() != space.count() || !points.iter().all(usable) {
        return Err(bad(
            "control points of positive finite weights, one per basis function",
        ));
    }
    let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
        return Err(bad("no control points"));
    };
    let ([.., w0], [x1, y1, z1, w1]) = (first, last);
    let [lo, hi] = space.domain();
    let (width, end) = (hi - lo, w0 / w1);
    if !(width.is_finite() && end.is_finite() && end > 0.0) {
        return Err(bad("end weights or a domain out of range"));
    }
    let f = |t: f64| ((hi - t) + end * (t - lo)) / width;
    let mut raised = Vec::new();
    for run in knots.chunk_by(|a, b| a == b) {
        raised.extend_from_slice(run);
        raised.extend(run.first());
    }
    let count = raised.len().saturating_sub(degree + 2);
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        // The knots its blossom is read at, and the support of its basis function.
        let window = raised
            .get(i + 1..i + degree + 2)
            .ok_or_else(|| bad("incomplete knot support"))?;
        let (Some(&from), Some(&to)) = (raised.get(i), raised.get(i + degree + 2)) else {
            return Err(bad("incomplete knot support"));
        };
        let span = widest_span(knots, from, to).ok_or_else(|| bad("an empty knot support"))?;
        let mut sum = [0.0; 4];
        let mut before: Option<(f64, [f64; 4])> = None;
        for (j, &t) in window.iter().enumerate() {
            // The blossom without a repeat of one knot is the same whichever repeat it is.
            let value = match before {
                Some((u, value)) if u == t => value,
                _ => {
                    let rest = window.iter().enumerate().filter(|(k, _)| *k != j);
                    blossom(degree, knots, points, span, rest.map(|(_, u)| *u))
                        .ok_or_else(|| bad("incomplete control point support"))?
                }
            };
            before = Some((t, value));
            let factor = f(t);
            for (s, v) in sum.iter_mut().zip(value) {
                *s += factor * v;
            }
        }
        out.push(sum.map(|s| s / (degree + 1) as f64));
    }
    // The ends as they are by definition, without the sums' rounding.
    if let Some(p) = out.first_mut() {
        *p = first;
    }
    if let Some(p) = out.last_mut() {
        *p = [x1 * end, y1 * end, z1 * end, w0];
    }
    if !out.iter().all(usable) {
        return Err(bad("weights out of range"));
    }
    Ok((raised, out))
}

/// A finite homogeneous point of positive weight.
fn usable(p: &[f64; 4]) -> bool {
    let [.., w] = *p;
    p.iter().all(|c| c.is_finite()) && w > f64::MIN_POSITIVE
}

/// The widest span of `knots` within `[from, to]`, by its first knot's index. Any span there has
/// the same blossom value; the widest keeps the arguments nearest it, and the rounding least.
fn widest_span(knots: &[f64], from: f64, to: f64) -> Option<usize> {
    let start = knots.partition_point(|k| *k < from);
    let mut best: Option<(f64, usize)> = None;
    for (j, pair) in knots.windows(2).enumerate().skip(start) {
        let [a, b] = pair else { continue };
        if *b > to {
            break;
        }
        if b > a && best.is_none_or(|(w, _)| b - a > w) {
            best = Some((b - a, j));
        }
    }
    best.map(|(_, j)| j)
}

/// The blossom of the spline's polynomial on span `span` at the `p` arguments `at`: de Boor's
/// algorithm with another argument each round. Every divisor holds the span, so none is zero.
fn blossom(
    p: usize,
    knots: &[f64],
    points: &[[f64; 4]],
    span: usize,
    at: impl Iterator<Item = f64>,
) -> Option<[f64; 4]> {
    let first = span.checked_sub(p)?;
    let mut d = points.get(first..=span)?.to_vec();
    for (r, t) in (1..=p).zip(at) {
        for i in (r..=p).rev() {
            let (lo, hi) = (*knots.get(first + i)?, *knots.get(span + 1 + i - r)?);
            let (a, b) = ((t - lo) / (hi - lo), (hi - t) / (hi - lo));
            let left = *d.get(i - 1)?;
            for (x, y) in d.get_mut(i)?.iter_mut().zip(left) {
                *x = *x * a + y * b;
            }
        }
    }
    d.get(p).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The curve's point and weight at `t`.
    fn at(degree: usize, knots: &[f64], points: &[[f64; 4]], t: f64) -> ([f64; 3], f64) {
        let space = Space::new(degree, knots.to_vec()).unwrap();
        let [x, y, z, w] = space.eval(points, t, 0).unwrap();
        ([x / w, y / w, z / w], w)
    }

    fn weighted(points: &[([f64; 3], f64)]) -> Vec<[f64; 4]> {
        points
            .iter()
            .map(|&([x, y, z], w)| [x * w, y * w, z * w, w])
            .collect()
    }

    /// A line of weights 1 and 4 from 0 to 6 on [0, 1]: `C = (24t, 1 + 3t)`, `f = 1 - 3t/4`.
    /// By hand `f·C = (24t - 18t², 1 + 9t/4 - 9t²/4)`, whose Bézier points are the values
    /// `c0`, `c0 + c1/2` and `c0 + c1 + c2`: x·w = 0, 12, 6 and w = 1, 17/8, 1.
    #[test]
    fn a_line_of_unequal_weights_by_hand() {
        let points = weighted(&[([0.0; 3], 1.0), ([6.0, 0.0, 0.0], 4.0)]);
        let (knots, out) = level_ends(1, &[0.0, 0.0, 1.0, 1.0], &points).unwrap();
        assert_eq!(knots, [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        for (got, want) in out.iter().zip([[0.0, 1.0], [12.0, 2.125], [6.0, 1.0]]) {
            assert!(
                (got[0] - want[0]).abs() <= 1e-14 && (got[3] - want[1]).abs() <= 1e-15,
                "{out:?}"
            );
        }
    }

    /// Splines of degree 1 to 6 on uneven spans, with simple and repeated inner knots and weights
    /// from 1/3 to 5: the raised one has the same point at the same parameter all along, its
    /// weight is `f` times the old one (so it is positive between), both its ends have the first
    /// weight, and each inner knot repeats once more.
    #[test]
    fn the_curve_and_its_parameter_stay_and_the_end_weights_agree() {
        for degree in 1..=6usize {
            let inner = [(0.13, 1), (0.4, degree), (0.401, 1), (0.6, degree.min(2))];
            let mut knots = vec![0.1; degree + 1];
            for (x, m) in inner {
                knots.extend(std::iter::repeat_n(x, m));
            }
            knots.extend(std::iter::repeat_n(0.7, degree + 1));
            let n = knots.len() - degree - 1;
            let points: Vec<([f64; 3], f64)> = (0..n)
                .map(|i| {
                    let s = i as f64;
                    let w = [2.0, 0.5, 1.0 / 3.0, 1.7][i % 4];
                    ([s, (s * s) % 7.0, 3.0 - s * 0.3], w)
                })
                .collect();
            let mut points = weighted(&points);
            let last = points.last_mut().unwrap();
            *last = last.map(|c| c * 5.0 / last[3]);
            let (raised, out) = level_ends(degree, &knots, &points).unwrap();
            assert_eq!(raised.len(), out.len() + degree + 2);
            for (x, m) in inner {
                assert_eq!(
                    raised.iter().filter(|k| **k == x).count(),
                    m + 1,
                    "degree {degree}"
                );
            }
            assert_eq!(out[0], points[0]);
            assert_eq!(out[out.len() - 1][3], points[0][3]);
            let least = points.iter().map(|p| p[3]).fold(f64::MAX, f64::min);
            assert!(
                out.iter()
                    .all(|p| p[3] >= least * (2.0 / 5.0) * (1.0 - 1e-9)),
                "{out:?}"
            );
            for i in 0..=200 {
                let t = 0.1 + 0.6 * f64::from(i) / 200.0;
                let t = t.min(0.7);
                let ((p, w), (q, v)) = (
                    at(degree, &knots, &points, t),
                    at(degree + 1, &raised, &out, t),
                );
                let off = p
                    .iter()
                    .zip(q)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f64::max);
                assert!(off <= 1e-10, "degree {degree} at {t}: {p:?} {q:?}");
                let f = ((0.7 - t) + 2.0 / 5.0 * (t - 0.1)) / 0.6;
                assert!(
                    (v - f * w).abs() <= 1e-11,
                    "degree {degree} at {t}: weight {v} for {}",
                    f * w
                );
            }
        }
    }

    #[test]
    fn hostile_curves_are_refused() {
        let knots = [0.0, 0.0, 1.0, 1.0];
        let ok = weighted(&[([0.0; 3], 1.0), ([1.0, 0.0, 0.0], 2.0)]);
        assert!(level_ends(1, &knots, &ok).is_ok());
        assert!(level_ends(0, &knots, &ok).is_err());
        assert!(level_ends(1, &knots, &ok[..1]).is_err());
        assert!(level_ends(1, &[0.0, 0.0, 1.0], &ok).is_err());
        assert!(level_ends(1, &[0.0, 0.0, f64::NAN, 1.0], &ok).is_err());
        for w in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(
                level_ends(1, &knots, &[ok[0], [1.0, 0.0, 0.0, w]]).is_err(),
                "{w}"
            );
        }
        // The ratio of the ends is past what a float holds.
        assert!(level_ends(
            1,
            &knots,
            &[[0.0, 0.0, 0.0, 1e300], [0.0, 0.0, 0.0, 1e-300]]
        )
        .is_err());
        // Degree 16 is the most a spline may have.
        let p = MAX_SPLINE_DEGREE;
        let mut knots = vec![0.0; p + 1];
        knots.extend(vec![1.0; p + 1]);
        let points: Vec<[f64; 4]> = (0..=p).map(|i| [0.0, 0.0, 0.0, 1.0 + i as f64]).collect();
        assert!(level_ends(p, &knots, &points).is_err());
    }
}
