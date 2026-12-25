//! Scalar Bernstein polynomial root isolation on a bounded interval.
//!
//! Moved unchanged from the kernel's `query::tangent_edge` so geometry and B-rep callers share
//! one implementation. Subdivision is bounded by the caller's depth and work budgets.

/// The value at `s` of the polynomial with Bernstein coefficients `c` on `[0, 1]` (de
/// Casteljau); `None` for no coefficients.
fn bernstein_value(c: &[f64], s: f64) -> Option<f64> {
    let mut b = c.to_vec();
    while b.len() > 1 {
        b = b
            .windows(2)
            .map(|w| {
                if let [x, y] = w {
                    x * (1.0 - s) + y * s
                } else {
                    0.0
                }
            })
            .collect();
    }
    b.first().copied()
}

/// The Bernstein coefficients of the polynomial `c` on `[0, 1/2]` and `[1/2, 1]`.
fn bernstein_halves(c: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut b = c.to_vec();
    while let (Some(&f), Some(&l)) = (b.first(), b.last()) {
        left.push(f);
        right.push(l);
        b = b
            .windows(2)
            .map(|w| if let [x, y] = w { 0.5 * (x + y) } else { 0.0 })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// The roots in `[lo, hi]` of the polynomial with Bernstein coefficients `c` there, as places
/// in `[0, 1]`, each once and in rising order: none where the coefficients keep one sign,
/// exactly one where they change sign once (found by bisection to rounding), otherwise those of
/// each half. A root on an end of the range, or on a point a piece is split at, is that point
/// itself, given once (it used to come back from each piece that ends there, #33570). Out of
/// depth or work, the piece's two ends stand for the roots it holds, and the result is `false`:
/// the roots were not all isolated (a root of even multiplicity, or roots closer than the depth
/// resolves).
pub fn bernstein_roots(
    c: &[f64],
    lo: f64,
    hi: f64,
    depth: u32,
    work: &mut usize,
    out: &mut Vec<f64>,
) -> bool {
    let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
        return true;
    };
    if first == 0.0 {
        out.push(lo);
    }
    let isolated = bernstein_roots_between(c, lo, hi, depth, work, out);
    if last == 0.0 {
        out.push(hi);
    }
    isolated
}

/// [`bernstein_roots`] without the two ends of the range: the roots strictly between `lo` and
/// `hi`. A root on the point the piece is split at is the end of both halves, so it is given
/// here, between theirs.
fn bernstein_roots_between(
    c: &[f64],
    lo: f64,
    hi: f64,
    depth: u32,
    work: &mut usize,
    out: &mut Vec<f64>,
) -> bool {
    let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
        return true;
    };
    let signs: Vec<bool> = c.iter().filter(|x| **x != 0.0).map(|x| *x > 0.0).collect();
    let changes = signs
        .windows(2)
        .filter(|w| matches!(w, [x, y] if x != y))
        .count();
    if changes == 0 {
        return true;
    }
    if changes == 1 && first != 0.0 && last != 0.0 {
        let (mut a, mut b) = (0.0, 1.0);
        for _ in 0..64 {
            let m = 0.5 * (a + b);
            if !(m > a && m < b) {
                break;
            }
            let Some(value) = bernstein_value(c, m) else {
                break;
            };
            if (value > 0.0) == (first > 0.0) {
                a = m;
            } else {
                b = m;
            }
        }
        out.push(lo + (hi - lo) * 0.5 * (a + b));
        return true;
    }
    if depth == 0 || *work == 0 {
        out.extend([lo, hi]);
        return false;
    }
    *work -= 1;
    let mid = 0.5 * (lo + hi);
    let (l, r) = bernstein_halves(c);
    let left = bernstein_roots_between(&l, lo, mid, depth - 1, work, out);
    if l.last().is_some_and(|x| *x == 0.0) {
        out.push(mid);
    }
    let right = bernstein_roots_between(&r, mid, hi, depth - 1, work, out);
    left && right
}
