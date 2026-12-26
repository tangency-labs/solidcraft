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

/// The non-zero basis functions of degree `p` on span `span` and their derivatives up to
/// `order` (NURBS Book A2.3): `ders[k][j]` is the `k`-th derivative of `N_{span−p+j}`, derivatives
/// above `p` zero. One pass over the span's triangle of basis functions (O(p²), and O(order·p²)
/// for the derivatives), on tables of `T` (above the degree) the caller sizes to it so a low
/// degree clears no more than it uses. Every quotient's denominator is the width of a run of
/// knots that holds the span, so positive on a non-empty span. `None` for a degree of `T` or
/// more, an order of `K` or more, or knots that do not reach the span's.
#[inline]
pub fn basis_ders_upto<const T: usize, const K: usize>(
    knots: &[f64],
    span: usize,
    p: usize,
    t: f64,
    order: usize,
    ders: &mut [[f64; W]; K],
) -> Option<()> {
    if p >= T || p >= W || order >= K {
        return None;
    }
    let kn = |i: usize| knots.get(i).copied();
    let mut ndu = [[0.0f64; T]; T];
    let (mut left, mut right) = ([0.0f64; T], [0.0f64; T]);
    *ndu.get_mut(0)?.get_mut(0)? = 1.0;
    for j in 1..=p {
        *left.get_mut(j)? = t - kn((span + 1).checked_sub(j)?)?;
        *right.get_mut(j)? = kn(span + j)? - t;
        let mut saved = 0.0;
        for r in 0..j {
            // The lower triangle holds the knot differences, the upper the basis functions.
            let (rt, lf) = (*right.get(r + 1)?, *left.get(j - r)?);
            let den = rt + lf;
            *ndu.get_mut(j)?.get_mut(r)? = den;
            let temp = *ndu.get(r)?.get(j - 1)? / den;
            *ndu.get_mut(r)?.get_mut(j)? = saved + rt * temp;
            saved = lf * temp;
        }
        *ndu.get_mut(j)?.get_mut(j)? = saved;
    }
    for row in ders.iter_mut() {
        row.fill(0.0);
    }
    for j in 0..=p {
        *ders.get_mut(0)?.get_mut(j)? = *ndu.get(j)?.get(p)?;
    }
    let n = order.min(p);
    // a[s][j]: the coefficients of the k-th derivative's sum, the rows alternating.
    let mut a = [[0.0f64; T]; 2];
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        *a.get_mut(0)?.get_mut(0)? = 1.0;
        for k in 1..=n {
            let mut d = 0.0;
            let pk = p - k;
            if r >= k {
                let rk = r - k;
                let v = *a.get(s1)?.first()? / *ndu.get(pk + 1)?.get(rk)?;
                *a.get_mut(s2)?.get_mut(0)? = v;
                d = v * *ndu.get(rk)?.get(pk)?;
            }
            // j from max(1, k − r) to min(k − 1, p − r).
            let j1 = if r + 1 >= k { 1 } else { k - r };
            let j2 = if r <= pk + 1 { k - 1 } else { p - r };
            for j in j1..=j2 {
                let rkj = (r + j).checked_sub(k)?;
                let v = (*a.get(s1)?.get(j)? - *a.get(s1)?.get(j - 1)?) / *ndu.get(pk + 1)?.get(rkj)?;
                *a.get_mut(s2)?.get_mut(j)? = v;
                d += v * *ndu.get(rkj)?.get(pk)?;
            }
            if r <= pk {
                let v = -*a.get(s1)?.get(k - 1)? / *ndu.get(pk + 1)?.get(r)?;
                *a.get_mut(s2)?.get_mut(k)? = v;
                d += v * *ndu.get(r)?.get(pk)?;
            }
            *ders.get_mut(k)?.get_mut(r)? = d;
            std::mem::swap(&mut s1, &mut s2);
        }
    }
    // Times p!/(p − k)!.
    let mut f = p as f64;
    for k in 1..=n {
        for d in ders.get_mut(k)?.iter_mut().take(p + 1) {
            *d *= f;
        }
        f *= (p - k) as f64;
    }
    Some(())
}
