//! The knot span of a parameter on a clamped knot vector, with the rounding allowed at the
//! domain's ends: moved unchanged from solidcore's `eval::pcurve`, which re-exports it.

/// Rounding allowed at the ends of a knot domain, in units of `f64::EPSILON` times its size.
pub const DOMAIN_ROUNDING: f64 = 8.0;

/// The knot span of `u` for degree `p` and `n` control points: the last non-empty span in
/// `[p, n − 1]` that starts at or before `u` (`None` outside the domain, past rounding).
pub fn find_span(knots: &[f64], p: usize, n: usize, u: f64) -> Option<usize> {
    if n <= p || knots.len() != n + p + 1 || !u.is_finite() {
        return None;
    }
    let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
    let slack = DOMAIN_ROUNDING * f64::EPSILON * lo.abs().max(hi.abs()).max(1.0);
    if u < lo - slack || u > hi + slack {
        return None;
    }
    let u = u.max(lo).min(hi);
    let mut k = if u >= hi {
        n - 1
    } else {
        let below = knots.get(p..n)?.partition_point(|&x| x <= u);
        p + below.checked_sub(1)?
    };
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // a NaN knot ends no span, as `<` refuses it
    while k > p && !(knots.get(k)? < knots.get(k + 1)?) {
        k -= 1;
    }
    Some(k)
}

/// Reverse explicit spline metadata by reflecting the knot domain about zero.
/// Negation preserves narrow intervals beside large finite endpoints exactly.
#[must_use]
pub fn reversed_metadata(knots: &[f64], weights: &[f64]) -> (Vec<f64>, Vec<f64>) {
    (
        knots.iter().rev().map(|k| -k).collect(),
        weights.iter().rev().copied().collect(),
    )
}
