//! The cubic fits a tumbled polyhedron's envelope is drawn with.

use super::super::Refusal;

/// The spans a path is first fitted with.
const FIRST_SPANS: usize = 8;
/// The most spans a path is fitted with.
const MOST_SPANS: usize = 4096;
/// The step of the five-point difference that takes a velocity with no closed form, in `t`.
const STEP: f64 = 1e-4;

/// A cubic B-spline with double inner knots: knots and control points.
pub(super) type Fit<const N: usize> = (Vec<f64>, Vec<[f64; N]>);

/// A function of `t`: its value and velocity there.
pub(super) type Path<'a, const N: usize> = &'a dyn Fn(f64) -> Option<([f64; N], [f64; N])>;

/// The cubic Hermite B-spline through `pos` at `ts` with velocities `vel` (per unit `t`).
pub(super) fn hermite<const N: usize>(
    ts: &[f64],
    pos: &[[f64; N]],
    vel: &[[f64; N]],
) -> Option<Fit<N>> {
    let n = ts.len().checked_sub(1)?;
    if n == 0 || pos.len() != ts.len() || vel.len() != ts.len() {
        return None;
    }
    let mut knots = Vec::new();
    let first = *ts.first()?;
    let last = *ts.last()?;
    knots.extend([first; 4]);
    for t in ts.get(1..n)? {
        knots.extend([*t; 2]);
    }
    knots.extend([last; 4]);
    let lin = |a: &[f64; N], b: &[f64; N], s: f64| -> [f64; N] {
        let mut out = *a;
        for (o, x) in out.iter_mut().zip(b) {
            *o += s * x;
        }
        out
    };
    let mut points = Vec::new();
    points.push(*pos.first()?);
    for i in 0..n {
        let h = ts.get(i + 1)? - ts.get(i)?;
        points.push(lin(pos.get(i)?, vel.get(i)?, h / 3.0));
        points.push(lin(pos.get(i + 1)?, vel.get(i + 1)?, -h / 3.0));
    }
    points.push(*pos.last()?);
    Some((knots, points))
}

/// A cubic B-spline once more, cut to the part between the parameters `a < b` inside its own:
/// the same curve there, `a` and `b` made knots enough times over that it starts and ends on
/// them.
pub(super) fn part<const N: usize>(fit: &Fit<N>, [a, b]: [f64; 2]) -> Option<Fit<N>> {
    let (mut knots, mut points) = fit.clone();
    for t in [a, b] {
        while knots.iter().filter(|k| **k == t).count() < 4 {
            // Boehm's insertion: the control points of the span `t` is in, each a mean of two
            let span = knots.iter().rposition(|k| *k <= t)?;
            let same = knots.iter().filter(|k| **k == t).count();
            let mut out: Vec<[f64; N]> = points.get(..=span.checked_sub(3)?)?.to_vec();
            for i in span - 2..=span.checked_sub(same)? {
                let (lo, hi) = (*knots.get(i)?, *knots.get(i + 3)?);
                let u = (t - lo) / (hi - lo);
                let (p, q) = (points.get(i - 1)?, points.get(i)?);
                let mut mean = *p;
                for (m, q) in mean.iter_mut().zip(q) {
                    *m += u * (q - *m);
                }
                out.push(mean);
            }
            out.extend(points.get(span - same..)?);
            let after = knots.get(span + 1..)?.to_vec();
            knots.truncate(span + 1);
            knots.push(t);
            knots.extend(after);
            points = out;
        }
    }
    let first = knots.iter().position(|k| *k == a)?;
    let last = knots.iter().rposition(|k| *k == b)?;
    // each control point belongs to the four knots from its own on, and the one past them
    Some((
        knots.get(first..=last)?.to_vec(),
        points.get(first..last.checked_sub(3)?)?.to_vec(),
    ))
}

/// The cubic Bézier span of a [`hermite`] fit from `a` to `b` (velocities `da`, `db`, span `h`)
/// at the fraction `u`.
pub(super) fn hermite_at<const N: usize>(
    a: &[f64; N],
    da: &[f64; N],
    b: &[f64; N],
    db: &[f64; N],
    h: f64,
    u: f64,
) -> [f64; N] {
    let w = 1.0 - u;
    let (b0, b1, b2, b3) = (w * w * w, 3.0 * w * w * u, 3.0 * w * u * u, u * u * u);
    let mut out = [0.0; N];
    for ((((o, a), da), b), db) in out.iter_mut().zip(a).zip(da).zip(b).zip(db) {
        let p1 = a + da * h / 3.0;
        let p2 = b - db * h / 3.0;
        *o = b0 * a + b1 * p1 + b2 * p2 + b3 * b;
    }
    out
}

fn dist<const N: usize>(a: &[f64; N], b: &[f64; N]) -> f64 {
    let s: f64 = a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum();
    crate::math::det::sqrt(s)
}

/// Fits of several functions of `t` over `[t0, t1]` on one set of even spans: each a value and
/// its velocity at `t`, and the tolerance it must fit within. The fits and the largest distance
/// measured.
pub(super) fn fit_together<const N: usize>(
    range: [f64; 2],
    funcs: &[(Path<'_, N>, f64)],
) -> Result<(Vec<Fit<N>>, f64), Refusal> {
    let [t0, t1] = range;
    let mut n = FIRST_SPANS;
    while n <= MOST_SPANS {
        #[allow(clippy::cast_precision_loss)] // counts far below 2^52
        let ts: Vec<f64> = (0..=n)
            .map(|k| {
                if k == n {
                    t1
                } else {
                    t0 + (t1 - t0) * k as f64 / n as f64
                }
            })
            .collect();
        let mut fits = Vec::new();
        let mut worst = 0.0f64;
        let mut ok = true;
        for (f, tol) in funcs {
            let samples: Vec<([f64; N], [f64; N])> = ts
                .iter()
                .map(|&t| f(t))
                .collect::<Option<_>>()
                .ok_or(Refusal::Motion)?;
            let pos: Vec<[f64; N]> = samples.iter().map(|s| s.0).collect();
            let vel: Vec<[f64; N]> = samples.iter().map(|s| s.1).collect();
            for (((tw, pw), vw), _) in ts
                .windows(2)
                .zip(pos.windows(2))
                .zip(vel.windows(2))
                .zip(0..n)
            {
                let ([a, b], [pa, pb], [va, vb]) = (tw, pw, vw) else {
                    return Err(Refusal::Fit);
                };
                let h = b - a;
                for u in [0.25, 0.5, 0.75] {
                    let exact = f(a + h * u).ok_or(Refusal::Motion)?.0;
                    let fitted = hermite_at(pa, va, pb, vb, h, u);
                    let e = dist(&exact, &fitted);
                    if !e.is_finite() {
                        return Err(Refusal::Motion);
                    }
                    if e > *tol {
                        ok = false;
                    }
                    worst = worst.max(e);
                }
            }
            fits.push(hermite(&ts, &pos, &vel).ok_or(Refusal::Motion)?);
        }
        if ok {
            return Ok((fits, worst));
        }
        n = n.saturating_mul(2);
    }
    Err(Refusal::Fit)
}

/// The velocity of `f` at `t` by a five-point difference, central inside `[0, 1]` and one-sided
/// at its ends (a frame along a curve stops at them).
pub(super) fn velocity<const N: usize>(
    f: &dyn Fn(f64) -> Option<[f64; N]>,
    t: f64,
) -> Option<[f64; N]> {
    let h = STEP;
    // the stencil's offsets (in steps) and weights, central or one-sided
    let (s, offsets, weights) = if t - 2.0 * h >= 0.0 && t + 2.0 * h <= 1.0 {
        (
            1.0,
            [-2.0, -1.0, 1.0, 2.0, 0.0],
            [1.0, -8.0, 8.0, -1.0, 0.0],
        )
    } else if t - 2.0 * h < 0.0 {
        (
            1.0,
            [0.0, 1.0, 2.0, 3.0, 4.0],
            [-25.0, 48.0, -36.0, 16.0, -3.0],
        )
    } else {
        (
            -1.0,
            [0.0, 1.0, 2.0, 3.0, 4.0],
            [-25.0, 48.0, -36.0, 16.0, -3.0],
        )
    };
    let mut out = [0.0; N];
    for (o, w) in offsets.iter().zip(weights) {
        if w == 0.0 {
            continue;
        }
        let p = f(t + s * h * o)?;
        for (x, y) in out.iter_mut().zip(p) {
            *x += w * y;
        }
    }
    for x in &mut out {
        *x *= s / (12.0 * h);
    }
    out.iter().all(|x| x.is_finite()).then_some(out)
}

/// The point of the spline `(knots, points)` (degree from their counts) at `t`.
pub(super) fn spline_point<const N: usize>(
    knots: &[f64],
    points: &[[f64; N]],
    t: f64,
) -> Option<[f64; N]> {
    let p = knots.len().checked_sub(points.len() + 1)?;
    let n = points.len();
    let mut k = p;
    while k + 1 < n && *knots.get(k + 1)? <= t {
        k += 1;
    }
    let mut d: Vec<[f64; N]> = (0..=p)
        .map(|j| points.get(j + k - p).copied())
        .collect::<Option<_>>()?;
    for r in 1..=p {
        for j in (r..=p).rev() {
            let i = j + k - p;
            let (ki, kj) = (*knots.get(i)?, *knots.get(i + p + 1 - r)?);
            let den = kj - ki;
            let a = if den == 0.0 { 0.0 } else { (t - ki) / den };
            let (lo, hi) = (*d.get(j - 1)?, *d.get(j)?);
            let mut m = lo;
            for (x, y) in m.iter_mut().zip(hi) {
                *x = *x * (1.0 - a) + y * a;
            }
            *d.get_mut(j)? = m;
        }
    }
    d.get(p).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_of_a_fit_is_the_same_curve() {
        let ts = [0.0, 0.3, 0.7, 1.0];
        let pos = [[0.0, 1.0], [2.0, -1.0], [1.0, 0.5], [3.0, 0.0]];
        let vel = [[1.0, 0.0], [0.0, 2.0], [-1.0, 1.0], [0.5, 0.5]];
        let whole = hermite(&ts, &pos, &vel).unwrap();
        for range in [[0.0, 0.2], [0.1, 0.9], [0.3, 0.7], [0.35, 0.4], [0.5, 1.0]] {
            let (knots, points) = part(&whole, range).unwrap();
            assert_eq!(knots.len(), points.len() + 4);
            assert_eq!([knots[3], knots[points.len()]], range);
            for k in 0..=20 {
                let t = range[0] + (range[1] - range[0]) * f64::from(k) / 20.0;
                let a = spline_point(&whole.0, &whole.1, t).unwrap();
                let b = spline_point(&knots, &points, t).unwrap();
                assert!(
                    (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-14,
                    "{range:?} {t}"
                );
            }
        }
    }
}
