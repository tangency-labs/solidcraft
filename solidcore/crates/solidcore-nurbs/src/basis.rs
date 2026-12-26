//! B-spline basis functions (Piegl & Tiller, *The NURBS Book*, eq. 2.5 and 2.9, with the 0/0 = 0
//! convention), shared by the plan evaluator and SolidCraft's splines.

use super::{MAX_SPLINE_DEGREE, W};

/// Which one-sided limit a basis evaluation takes at a knot. Basis functions live on half-open
/// spans `[uᵢ, uᵢ₊₁)` ([`Side::Right`]); at the right end of a domain the left limit on
/// `(uᵢ, uᵢ₊₁]` ([`Side::Left`]) keeps the closing span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Right,
    Left,
}

/// One B-spline basis function of degree `p = knots.len() − 2` given by its local knot vector
/// `[ξ₀ … ξₚ₊₁]`, and its derivatives up to order `n`: element `k` is the `k`-th derivative at
/// `u`. Cox–de Boor recursion (NURBS Book eq. 2.5) with the 0/0 = 0 convention, derivatives by
/// eq. 2.9 applied repeatedly (`dᵏNᵢ,ₚ = p·(dᵏ⁻¹Nᵢ,ₚ₋₁/(uᵢ₊ₚ−uᵢ) − dᵏ⁻¹Nᵢ₊₁,ₚ₋₁/(uᵢ₊ₚ₊₁−uᵢ₊₁))`).
/// A knot vector shorter than two knots gives zeros.
pub fn local_basis(knots: &[f64], u: f64, side: Side, n: usize) -> Vec<f64> {
    let mut out = vec![0.0; n + 1];
    let ders = local_basis_array(knots, u, side, n);
    for (o, d) in out.iter_mut().zip(ders) {
        *o = d;
    }
    out
}

/// The `degree + 1` basis functions of a B-spline with `knots` and `count` control points alive
/// at `t`, with their derivatives up to `order`: the index of the first of them and, for each,
/// its value and derivatives (element `k` the `k`-th) ([`basis_derivatives_array`]).
pub fn basis_derivatives(knots: &[f64], degree: usize, count: usize, t: f64, order: usize) -> Option<(usize, Vec<Vec<f64>>)> {
    let functions = |rows: &[[f64; W]]| (0..=degree).map(|j| (0..=order).map(|k| rows.get(k).and_then(|r| r.get(j)).copied().unwrap_or(0.0)).collect()).collect();
    if order < SHORT_ORDERS {
        let (first, ders) = basis_derivatives_array::<SHORT_ORDERS>(knots, degree, count, t, order)?;
        Some((first, functions(&ders)))
    } else {
        let (first, ders) = basis_derivatives_array::<W>(knots, degree, count, t, order.min(MAX_SPLINE_DEGREE))?;
        Some((first, functions(&ders)))
    }
}

/// Derivative orders [`basis_derivatives`] keeps a short table for (the evaluators read at most
/// the fourth).
const SHORT_ORDERS: usize = 5;

/// [`basis_derivatives`] as a table, for an `order` below `K` (no allocation): the index of the
/// first of the `degree + 1` basis functions alive at `t`, and `ders[k][j]` the `k`-th derivative
/// of the `j`-th of them (zero past the degree). On the span used at `t` (the last non-empty span
/// starting at or before it, the domain's last span at its end, from the left), by NURBS Book
/// A2.3 ([`crate::basis_ders_upto`]). Outside the domain (and past the largest degree) each
/// function comes from its own local knots ([`local_basis_array`]), as it always has. `None` for
/// a malformed spline, a `t` that is not finite or an order of `K` or more.
pub fn basis_derivatives_array<const K: usize>(knots: &[f64], degree: usize, count: usize, t: f64, order: usize) -> Option<(usize, [[f64; W]; K])> {
    if degree == 0 || count <= degree || knots.len() != count + degree + 1 || !t.is_finite() || order >= K {
        return None;
    }
    let span = super::span_of(knots, degree, count, t);
    let first = span.checked_sub(degree)?;
    let mut ders = [[0.0; W]; K];
    let (lo, hi) = (*knots.get(degree)?, *knots.get(count)?);
    if degree > MAX_SPLINE_DEGREE || t < lo || t > hi {
        let side = if t >= hi { Side::Left } else { Side::Right };
        for (j, i) in (first..=span).enumerate() {
            let local = local_basis_array(knots.get(i..=i + degree + 1)?, t, side, order);
            for (row, d) in ders.iter_mut().zip(local) {
                if let Some(slot) = row.get_mut(j) {
                    *slot = d;
                }
            }
        }
        return Some((first, ders));
    }
    // Tables sized to the degree, as `local_basis_array`'s.
    if degree < 4 {
        super::basis_ders_upto::<4, K>(knots, span, degree, t, order, &mut ders)?;
    } else if degree < 8 {
        super::basis_ders_upto::<8, K>(knots, span, degree, t, order, &mut ders)?;
    } else {
        super::basis_ders_upto::<W, K>(knots, span, degree, t, order, &mut ders)?;
    }
    Some((first, ders))
}

/// [`local_basis`] into a fixed array (no allocation): element `k` is the `k`-th derivative,
/// for `k ≤ min(n, MAX_SPLINE_DEGREE)`, the rest zero.
pub fn local_basis_array(knots: &[f64], u: f64, side: Side, n: usize) -> [f64; MAX_SPLINE_DEGREE + 1] {
    const W: usize = MAX_SPLINE_DEGREE + 1;
    let out = [0.0; W];
    let Some(p) = knots.len().checked_sub(2) else { return out };
    if p > MAX_SPLINE_DEGREE || !u.is_finite() {
        return out;
    }
    // The table sized to the degree (every index is at most it), so a low-degree basis does
    // not clear a 17 x 17 table per call: the same arithmetic in the same order, the same bits.
    if p < 4 {
        local_basis_table::<4>(knots, u, side, p, n)
    } else if p < 8 {
        local_basis_table::<8>(knots, u, side, p, n)
    } else {
        local_basis_table::<W>(knots, u, side, p, n)
    }
}

/// [`local_basis_array`] on a `T x T` table, for degree `p < T`.
fn local_basis_table<const T: usize>(knots: &[f64], u: f64, side: Side, p: usize, n: usize) -> [f64; MAX_SPLINE_DEGREE + 1] {
    let mut out = [0.0; MAX_SPLINE_DEGREE + 1];
    if p >= T {
        return out;
    }
    let kn = |i: usize| knots.get(i).copied().unwrap_or(0.0);
    let ratio = |num: f64, den: f64| if den > 0.0 { num / den } else { 0.0 };
    // table[k][j]: k-th derivative of N_{j,q} for the current degree q (j = 0..=p−q), updated
    // in place: k descending (level k reads level k−1 of the previous degree), j ascending
    // (N_{j,q} reads N_{j+1,q−1}, not yet overwritten). Derivatives above p are zero.
    let levels = n.min(p);
    let mut table = [[0.0f64; T]; T];
    for (j, slot) in table[0].iter_mut().enumerate().take(p + 1) {
        let (a, b) = (kn(j), kn(j + 1));
        let inside = match side {
            Side::Right => a <= u && u < b,
            Side::Left => a < u && u <= b,
        };
        *slot = if inside { 1.0 } else { 0.0 };
    }
    for q in 1..=p {
        for k in (0..=levels).rev() {
            for j in 0..=p - q {
                let (d1, d2) = (kn(j + q) - kn(j), kn(j + q + 1) - kn(j + 1));
                let at = |k: usize, j: usize| table.get(k).and_then(|r| r.get(j)).copied().unwrap_or(0.0);
                let v = if k == 0 {
                    ratio(u - kn(j), d1) * at(0, j) + ratio(kn(j + q + 1) - u, d2) * at(0, j + 1)
                } else {
                    q as f64 * (ratio(at(k - 1, j), d1) - ratio(at(k - 1, j + 1), d2))
                };
                if let Some(slot) = table.get_mut(k).and_then(|r| r.get_mut(j)) {
                    *slot = v;
                }
            }
        }
    }
    for (k, o) in out.iter_mut().enumerate().take(levels + 1) {
        *o = table.get(k).map_or(0.0, |r| r[0]);
    }
    out
}

/// The binomial coefficient `(n k)` (zero for `k > n`).
pub fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    (0..k).fold(1.0, |c, m| c * (n - m) as f64 / (m + 1) as f64)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A small deterministic generator (no dependency): xorshift64*.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> f64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// NURBS Book A2.3 (`basis_derivatives_array`) against each function from its own local knots
    /// (`local_basis_array`, Cox–de Boor and eq. 2.9, what `basis_derivatives` read before): the
    /// same polynomials by two recurrences, so they agree to rounding. Each step of either
    /// recurrence is a convex combination or a difference quotient over one run of knots, adding
    /// a few units in the last place relative to the size of that order's derivatives; over p
    /// degrees and k derivative steps that is a few times p·ε of the largest k-th derivative
    /// there. The bound below is 1e-12 of it (p ≤ 16: p·ε ≈ 3.6e-15, so 250 times that) and the
    /// test asserts the values sum to 1 and each derivative row to 0 as closely (the worst seen is
    /// 1.6e-14). 1000 random clamped
    /// knot vectors with repeated knots, degrees 1 to 16, orders 0 to 4, interior points, knots
    /// and both ends.
    #[test]
    fn a_span_s_derivatives_agree_with_each_function_s_own() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        let mut worst = 0.0f64;
        for case in 0..1000 {
            let p = 1 + case % MAX_SPLINE_DEGREE;
            let inner = (rng.next() * 6.0) as usize;
            let mut k: Vec<f64> = vec![0.0; p + 1];
            let mut x = 0.0;
            for _ in 0..inner {
                if rng.next() < 0.7 || k.len() == p + 1 {
                    x += 0.05 + rng.next() * 3.0;
                }
                k.push(x);
            }
            x += 0.05 + rng.next() * 3.0;
            k.extend(vec![x; p + 1]);
            let n = k.len() - p - 1;
            // Interior knots may repeat up to p times here (a run of p + 1 cuts the spline).
            let mut ts = vec![0.0, x, rng.next() * x];
            ts.extend(k.iter().copied());
            for t in ts {
                for order in 0..=4usize {
                    let Some((first, ders)) = basis_derivatives_array::<5>(&k, p, n, t, order) else { continue };
                    let span = first + p;
                    let side = if t >= k[n] { Side::Left } else { Side::Right };
                    let each: Vec<_> = (first..=span).map(|i| local_basis_array(&k[i..=i + p + 1], t, side, order)).collect();
                    for kk in 0..=order {
                        let old: Vec<f64> = each.iter().map(|d| d[kk]).collect();
                        let size = old.iter().fold(1.0f64, |m, v| m.max(v.abs()));
                        let mut sum = 0.0;
                        for (j, o) in old.iter().enumerate() {
                            let e = (ders[kk][j] - o).abs() / size;
                            worst = worst.max(e);
                            assert!(e <= 1e-12, "p {p} order {order} k {kk} t {t} j {j}: {} vs {o}", ders[kk][j]);
                            sum += ders[kk][j];
                        }
                        let want = if kk == 0 { 1.0 } else { 0.0 };
                        assert!((sum - want).abs() / size <= 1e-12, "p {p} k {kk} t {t}: sum {sum}");
                    }
                }
            }
        }
        eprintln!("worst relative difference {worst:e}");
    }

    /// Outside the domain each function still comes from its own knots, as before: an
    /// unclamped spline's partial basis there is kept, bit for bit.
    #[test]
    fn outside_the_domain_each_function_keeps_its_own_knots() {
        let k = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let (p, n) = (2, 4);
        for t in [0.5, 1.5, 5.5] {
            let (first, ders) = basis_derivatives_array::<3>(&k, p, n, t, 2).unwrap();
            let side = if t >= k[n] { Side::Left } else { Side::Right };
            for j in 0..=p {
                let old = local_basis_array(&k[first + j..=first + j + p + 1], t, side, 2);
                for kk in 0..=2 {
                    assert_eq!(ders[kk][j].to_bits(), old[kk].to_bits(), "t {t} j {j} k {kk}");
                }
            }
        }
    }

    /// Every coefficient up to `n = 54` is the exact integer (Pascal's rule in `u64`), and it is
    /// zero for `k > n`.
    #[test]
    fn binomial_is_pascals_triangle_and_zero_past_its_row() {
        let mut row = vec![1_u64];
        for n in 0..=54 {
            for (k, &want) in row.iter().enumerate() {
                assert_eq!(binomial(n, k).to_bits(), (want as f64).to_bits(), "C({n}, {k})");
            }
            assert_eq!(binomial(n, n + 1), 0.0);
            assert_eq!(binomial(n, n + 7), 0.0);
            let mut next = vec![1; n + 2];
            for k in 1..=n {
                next[k] = row[k - 1] + row[k];
            }
            row = next;
        }
    }
}
