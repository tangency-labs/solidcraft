//! The knot span search and the basis functions on one span (NURBS Book A2.1-A2.2, eq. 2.7),
//! moved from the plan evaluator unchanged (rustfmt skips it there and here).

use super::W;

/// The knot span used at `t`: the last non-empty span starting at or before `t`, clamped to
/// the valid spans `p ≤ k < n` so parameters just outside the domain extend the end spans.
#[inline]
pub fn span_of(knots: &[f64], p: usize, n: usize, t: f64) -> usize {
    let end = n.min(knots.len().saturating_sub(1));
    if p >= end || t.is_nan() {
        return p;
    }
    let Some(slice) = knots.get(p..end) else { return p };
    let below = slice.partition_point(|&x| x <= t);
    if below == 0 {
        return p;
    }
    let mut k = p + below - 1;
    while k > p && !matches!((knots.get(k), knots.get(k + 1)), (Some(&a), Some(&b)) if a < b) {
        k -= 1;
    }
    k
}

/// The non-zero basis functions of degree `p` on span `span` (NURBS Book A2.2): element `j` is
/// `N_{span−p+j}`.
#[inline]
pub fn basis_funs(knots: &[f64], span: usize, p: usize, t: f64, n: &mut [f64; W]) -> Option<()> {
    if p >= W {
        return None;
    }
    let kn = |i: usize| knots.get(i).copied();
    n.fill(0.0);
    n[0] = 1.0;
    for j in 1..=p {
        let mut saved = 0.0;
        for (r, nr) in n.iter_mut().enumerate().take(j) {
            // right[r + 1] and left[j − r] of A2.2.
            let right = kn(span + r + 1)? - t;
            let left = t - kn((span + 1 + r).checked_sub(j)?)?;
            let den = right + left;
            let temp = if den != 0.0 { *nr / den } else { 0.0 };
            *nr = saved + right * temp;
            saved = left * temp;
        }
        *n.get_mut(j)? = saved;
    }
    Some(())
}

/// Non-zero basis functions of degree `p` on span `span` and their first derivatives
/// (NURBS Book eq. 2.7, from the degree p − 1 functions on the same span). `ders[0][j]` is
/// `N_{span−p+j}`, `ders[1][j]` its derivative. One-dimensional tables, as the GPU twin keeps
/// them, so a high degree costs its own work only.
#[inline]
pub fn basis_ders(knots: &[f64], span: usize, p: usize, t: f64) -> Option<[[f64; W]; 2]> {
    let mut ders = [[0.0f64; W]; 2];
    basis_ders_into(knots, span, p, t, &mut ders)?;
    Some(ders)
}

/// [`basis_ders`] into a table the caller keeps: surface evaluation runs this for every point,
/// and moving the tables by value took about a quarter of the time of meshing a curved face.
#[inline]
pub fn basis_ders_into(
    knots: &[f64],
    span: usize,
    p: usize,
    t: f64,
    ders: &mut [[f64; W]; 2],
) -> Option<()> {
    if p == 0 || p >= W {
        return None;
    }
    let kn = |i: usize| knots.get(i).copied();
    let [values, slopes] = ders;
    // The degree p − 1 functions first, kept in the derivative row, then one A2.2 step into
    // `values` for degree p (avoiding recomputing degrees 1..p − 1); the derivative row is then
    // walked from the top down so each slot still holds degree p − 1 when read.
    basis_funs(knots, span, p - 1, t, slopes)?;
    values.fill(0.0);
    let mut saved = 0.0;
    for r in 0..p {
        let right = kn(span + r + 1)? - t;
        let left = t - kn((span + 1 + r).checked_sub(p)?)?;
        let den = right + left;
        let nr = *slopes.get(r)?;
        let temp = if den != 0.0 { nr / den } else { 0.0 };
        *values.get_mut(r)? = saved + right * temp;
        saved = left * temp;
    }
    *values.get_mut(p)? = saved;
    // N'_{i,p} = p·(N_{i,p−1}/(u_{i+p}−u_i) − N_{i+1,p−1}/(u_{i+p+1}−u_{i+1})), i = span − p + r.
    for r in (0..=p).rev() {
        let mut d = 0.0;
        if r >= 1 {
            let den = kn(span + r)? - kn((span + r).checked_sub(p)?)?;
            if den != 0.0 {
                d += *slopes.get(r - 1)? / den;
            }
        }
        if r < p {
            let den = kn(span + r + 1)? - kn((span + r + 1).checked_sub(p)?)?;
            if den != 0.0 {
                d -= *slopes.get(r)? / den;
            }
        }
        *slopes.get_mut(r)? = d * p as f64;
    }
    Some(())
}
