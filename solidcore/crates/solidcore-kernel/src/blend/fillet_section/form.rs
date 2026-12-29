//! The G^n section's rational Bezier form (its weights and, for each jet, the jet's
//! coefficient in each weighted control point) and the piecewise cubic Hermite curves of
//! the jets along the rails.
//!
//! Fork: `sm_Bern`, `sm_Binom`, `sm_BernMul`, `sm_BernPow`, `sm_GnSectionFormT`,
//! `sm_GnFormT`, `sm_GnForm`, `sm_GnFormNormalized`, `sm_HermitePoints`, `sm_HermiteKnots`
//! in `source/SMLib/src/SmFilletSection.cpp` (tangency-labs/smlib@11ea2d9; the ring-generic
//! form, `sm_Binom` and the normalized form 7102bc5); see [`super`] for the table.

use super::tay::Ring;
use crate::math::Vec3;

/// `sm_Bern`: a polynomial's Bernstein coefficients, of degree `len() - 1`.
pub type Bern = Vec<f64>;

/// `sm_Binom`: `C(p, i)`, exact for the degrees here (rounded to the nearest integer).
#[must_use]
pub fn binom(p: usize, i: usize) -> f64 {
    let mut c = 1.0_f64;
    for m in 1..=i {
        c = c * (p - i + m) as f64 / m as f64;
    }
    (c + 0.5).floor()
}

/// `sm_BernMul`: the product of two Bernstein polynomials (degree `p + q`) in any ring Z,
/// each term `C(p, i) C(q, j) / C(p + q, i + j) a_i b_j` added into `r[i + j]`. An empty
/// factor gives an empty product.
#[must_use]
pub fn bern_mul<Z: Ring>(a: &[Z], b: &[Z]) -> Vec<Z> {
    let (Some(p), Some(q)) = (a.len().checked_sub(1), b.len().checked_sub(1)) else {
        return Vec::new();
    };
    let mut r = vec![Z::lift(0.0); p + q + 1];
    // (each binomial once: the same doubles as taking them term by term)
    let cp: Vec<f64> = (0..=p).map(|i| binom(p, i)).collect();
    let cq: Vec<f64> = (0..=q).map(|j| binom(q, j)).collect();
    let cpq: Vec<f64> = (0..=p + q).map(|m| binom(p + q, m)).collect();
    for ((i, &ai), &ci) in a.iter().enumerate().zip(&cp) {
        for ((j, &bj), &cj) in b.iter().enumerate().zip(&cq) {
            let Some(&cij) = cpq.get(i + j) else {
                continue;
            };
            let c = Z::lift(ci * cj) / Z::lift(cij);
            if let Some(x) = r.get_mut(i + j) {
                *x = *x + c * ai * bj;
            }
        }
    }
    r
}

/// `sm_BernPow`: `a^n` (the constant 1 for `n = 0`), multiplied up from 1.
#[must_use]
pub fn bern_pow<Z: Ring>(a: &[Z], n: usize) -> Vec<Z> {
    let mut r = vec![Z::lift(1.0)];
    for _ in 0..n {
        r = bern_mul(&r, a);
    }
    r
}

/// Power `k` of a table [`bern_powers`] built (empty past its end).
fn nth<Z>(p: &[Vec<Z>], k: usize) -> &[Z] {
    p.get(k).map_or(&[], Vec::as_slice)
}

/// `a^0 .. a^n`, each as [`bern_pow`] multiplies it up (the same products in the same
/// order, so the same values).
fn bern_powers<Z: Ring>(a: &[Z], n: usize) -> Vec<Vec<Z>> {
    let mut r = vec![vec![Z::lift(1.0)]];
    for _ in 0..n {
        let next = r.last().map_or_else(Vec::new, |p| bern_mul(p, a));
        r.push(next);
    }
    r
}

/// `sm_GnSectionFormT`: the section of order n and thumbweight w over the common
/// denominator, in any ring Z: its weights `W_j` and, for each jet `c_ik`, the coefficient
/// `g_ik_j` of `c_ik` in `W_j P_j` (`j = 0..3n+1`, one more for a [`Crossing::Soft`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GnSectionFormT<Z> {
    /// `W`: the weights, of degree `3n + 1` ([`Crossing::degree`]).
    pub w: Vec<Z>,
    /// `aG[i][k]`: jet k of face i's coefficients.
    pub g: [Vec<Vec<Z>>; 2],
}

/// `sm_GnSectionForm`: the form in doubles.
pub type GnSectionForm = GnSectionFormT<f64>;

/// How a section crosses from the first face's Taylor polynomial to the second's: `f = a / (a + b)`,
/// `b(t) = a(1 - t)`. Either way `1 - f` leaves the first rail, and f the second, at order
/// `n + 1`, so the section meets both faces to order n, and f stays in [0, 1]. Not upstream (whose
/// sections are all [`Crossing::Plain`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Crossing {
    /// `a = (1-t)^(n+1)`.
    #[default]
    Plain,
    /// `a = (1-t)^(n+1) (1 - t + e t)`, e above 1: it leaves the rails e times as fast, and is
    /// the flatter between them for it. e = 1 is the plain one, one degree up.
    Soft(f64),
}

impl Crossing {
    /// The degree in t of the order-n section with this crossing (n at least 2).
    #[must_use]
    pub const fn degree(self, n: usize) -> usize {
        match self {
            Self::Plain => 3 * n + 1,
            Self::Soft(_) => 3 * n + 2,
        }
    }

    /// The leading coefficient of `b = 1 - f` at the first rail, of `t^(n+1)`.
    #[must_use]
    pub const fn leaving(self) -> f64 {
        match self {
            Self::Plain => 1.0,
            Self::Soft(e) => e,
        }
    }

    /// `a` and `b` in the Bernstein basis, of order n.
    #[must_use]
    pub fn sides<Z: Ring>(self, n: usize) -> [Vec<Z>; 2] {
        let zero = Z::lift(0.0);
        let one = Z::lift(1.0);
        let mut a = vec![zero; n + 2];
        let mut b = vec![zero; n + 2];
        if let Some(a0) = a.first_mut() {
            *a0 = one; // (1 - t)^(n+1)
        }
        if let Some(bn) = b.last_mut() {
            *bn = one; // t^(n+1)
        }
        match self {
            Self::Plain => [a, b],
            Self::Soft(e) => {
                let e = Z::lift(e);
                [bern_mul(&a, &[one, e]), bern_mul(&b, &[e, one])]
            }
        }
    }
}

/// `sm_GnFormT`: the form of the order-n section with thumbweight w,
/// `W = ((1-t)^(n+1) + t^(n+1)) (1 - w + w t)^n (1 - w t)^n`,
/// `g_0k = (1-t)^(n+1) (1 - w t)^n (-t)^k (1 - w + w t)^(n-k)`,
/// `g_1k = t^(n+1) (1 - w + w t)^n (t - 1)^k (1 - w t)^(n-k)`; with a `crossing` other than the
/// plain one, its `a` and `b` in place of `(1-t)^(n+1)` and `t^(n+1)`.
#[must_use]
pub fn gn_form_t<Z: Ring>(n: usize, crossing: Crossing, w: Z) -> GnSectionFormT<Z> {
    let zero = Z::lift(0.0);
    let one = Z::lift(1.0);
    let [a, b] = crossing.sides::<Z>(n);
    let one_minus_wt = [one, one - w]; // 1 - w t
    let one_minus_w_p_wt = [one - w, one]; // 1 - w + w t
    let minus_t = [zero, Z::lift(-1.0)]; // -t
    let t_minus_1 = [Z::lift(-1.0), zero]; // t - 1
    let ab: Vec<Z> = a.iter().zip(&b).map(|(&x, &y)| x + y).collect();
    // (each power and product built once: the same values as building them per term)
    let p_wt = bern_powers(&one_minus_wt, n);
    let p_w_p_wt = bern_powers(&one_minus_w_p_wt, n);
    let p_minus_t = bern_powers(&minus_t, n);
    let p_t_minus_1 = bern_powers(&t_minus_1, n);
    let weights = bern_mul(&bern_mul(&ab, nth(&p_w_p_wt, n)), nth(&p_wt, n));
    let a_wt = bern_mul(&a, nth(&p_wt, n));
    let b_w_p_wt = bern_mul(&b, nth(&p_w_p_wt, n));
    let mut g0 = Vec::new();
    let mut g1 = Vec::new();
    for k in 0..=n {
        g0.push(bern_mul(
            &a_wt,
            &bern_mul(nth(&p_minus_t, k), nth(&p_w_p_wt, n - k)),
        ));
        g1.push(bern_mul(
            &b_w_p_wt,
            &bern_mul(nth(&p_t_minus_1, k), nth(&p_wt, n - k)),
        ));
    }
    GnSectionFormT {
        w: weights,
        g: [g0, g1],
    }
}

/// `sm_GnForm`: [`gn_form_t`] in doubles, of a thumbweight given as it is, whose crossing is the
/// plain one.
#[must_use]
pub fn gn_form(n: usize, w: f64) -> GnSectionForm {
    gn_form_t(n, Crossing::Plain, w)
}

/// `sm_GnFormNormalized`: the form over `W_0` (the weight at the first rail, `(1 - w)^n`,
/// as at the second): the same section, its rows a common factor apart, with the weight 1
/// at the first rail whatever w is, so that rows interpolated along s keep that rail the
/// jets' own curve.
#[must_use]
pub fn gn_form_normalized<Z: Ring>(n: usize, crossing: Crossing, w: Z) -> GnSectionFormT<Z> {
    let mut form = gn_form_t(n, crossing, w);
    let Some(&w0) = form.w.first() else {
        return form;
    };
    for j in 0..form.w.len() {
        if let Some(x) = form.w.get_mut(j) {
            *x = *x / w0;
        }
        for gi in &mut form.g {
            for gk in gi.iter_mut() {
                if let Some(x) = gk.get_mut(j) {
                    *x = *x / w0;
                }
            }
        }
    }
    form
}

/// `sm_HermitePoints`: the control points (`3 (N - 1) + 1`) of the piecewise cubic Hermite
/// curve on the stations `s` through the values `v`, with each station's s-derivative as
/// the span ending there takes it (`d_in`) and as the span starting there does (`d`): a
/// station on a face's knot line has one of each (3bc54a4). The fork's four-argument form,
/// one derivative per station, was deleted in 9846aa0; pass the same slice twice for it.
#[must_use]
pub fn hermite_points_sided(s: &[f64], v: &[Vec3], d: &[Vec3], d_in: &[Vec3]) -> Vec<Vec3> {
    let mut cps = Vec::new();
    let rows = s
        .windows(2)
        .zip(v.windows(2))
        .zip(d.iter().zip(d_in.iter().skip(1)));
    for (j, ((sw, vw), (&d0, &d1))) in rows.enumerate() {
        let (&[s0, s1], &[v0, v1]) = (sw, vw) else {
            continue;
        };
        let h = s1 - s0;
        if j == 0 {
            cps.push(v0);
        }
        cps.push(v0 + d0 * (h / 3.0));
        cps.push(v1 - d1 * (h / 3.0));
        cps.push(v1);
    }
    cps
}

/// `sm_HermiteKnots`: the knots of those curves, the stations with the end ones four times
/// and the inner ones three times (piecewise Bezier), as (knots, multiplicities).
#[must_use]
pub fn hermite_knots(s: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let last = s.len().saturating_sub(1);
    let mult = (0..s.len())
        .map(|j| if j == 0 || j == last { 4 } else { 3 })
        .collect();
    (s.to_vec(), mult)
}

/// [`hermite_knots`] with the inner stations `double` marks held twice (#30754): there the
/// curves are C1 ([`c1_at`]), and their row at the station is the one a third knot would
/// insert, so the curves are the same with one row fewer ([`without_double`]).
#[must_use]
pub(crate) fn hermite_knots_held(s: &[f64], double: &[bool]) -> (Vec<f64>, Vec<usize>) {
    let (knots, mut mult) = hermite_knots(s);
    let last = s.len().saturating_sub(1);
    for (j, m) in mult.iter_mut().enumerate() {
        if j > 0 && j < last && double.get(j).copied().unwrap_or(false) {
            *m = 2;
        }
    }
    (knots, mult)
}

/// The Hermite control points `cps` (`3 (N - 1) + 1` rows of `width`, as
/// [`hermite_points_sided`] lays them out) without the row of each inner station `double`
/// marks: the control points of the same curves on [`hermite_knots_held`].
#[must_use]
pub(crate) fn without_double<T: Copy>(cps: &[T], width: usize, double: &[bool]) -> Vec<T> {
    // (the last station's row is the last row; a row of no width holds no point)
    let row_of = |k: usize| k.checked_div(width).unwrap_or(0);
    let last = row_of(cps.len()).saturating_sub(1) / 3;
    cps.iter()
        .enumerate()
        .filter(|&(k, _)| {
            let i = row_of(k);
            let j = i / 3;
            i % 3 != 0 || j == 0 || j >= last || !double.get(j).copied().unwrap_or(false)
        })
        .map(|(_, &p)| p)
        .collect()
}

/// Whether piecewise cubic Hermite rows are C1 at the inner station `j` of `s` to their
/// rounding (#30754): `row(i)` is control point `i` along s of one row, as coordinates.
/// The points either side of the station were each made as `v -+ d h / 3`
/// ([`hermite_points_sided`]); with one derivative `d` on both sides they lie on a line
/// with the station's `v`, in the ratio of the spans `h1 : h2`, and `v` is
/// `(h2 P- + h1 P+) / (h1 + h2)`. Rounded, each side is off by a few ulps of its size
/// (`v` and `d h / 3` each rounded, then their sum) and the ratio by a few more: within
/// 8 epsilon of `|v| + |P-| + |P+|`, coordinate by coordinate. A station where the two
/// derivatives differ (a face's knot line under a foot, a corner of the leader) is off by
/// `h1 h2 / (3 (h1 + h2))` times the difference, past that unless the difference is itself
/// rounding. Whatever a rail drops, its gap measures: the net's bound plus the edge's proved
/// distance from the net's row ([`crate::surface::procedural_blend::ProceduralBlend::rail_distance`]).
#[must_use]
pub(crate) fn c1_at(s: &[f64], j: usize, row: &dyn Fn(usize) -> Option<[f64; 4]>) -> bool {
    let (Some(&s0), Some(&s1), Some(&s2)) = (
        j.checked_sub(1).and_then(|i| s.get(i)),
        s.get(j),
        s.get(j + 1),
    ) else {
        return false;
    };
    let (h1, h2) = (s1 - s0, s2 - s1);
    if !(h1 > 0.0 && h2 > 0.0) {
        return false;
    }
    let (Some(a), Some(v), Some(b)) = (row(3 * j - 1), row(3 * j), row(3 * j + 1)) else {
        return false;
    };
    a.iter().zip(&v).zip(&b).all(|((&a, &v), &b)| {
        let x = (h2 * a + h1 * b) / (h1 + h2);
        (x - v).abs() <= 8.0 * f64::EPSILON * (v.abs() + a.abs() + b.abs())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;

    /// A Bernstein polynomial's value at t (de Casteljau).
    fn eval(b: &[f64], t: f64) -> f64 {
        let mut c = b.to_vec();
        for r in 1..c.len() {
            for i in 0..c.len() - r {
                c[i] = (1.0 - t) * c[i] + t * c[i + 1];
            }
        }
        c[0]
    }

    #[test]
    fn product_and_power_are_the_polynomials() {
        // (1 - t + 2 t) (3 (1-t)^2 + 2 (1-t) t + 5 t^2)
        let a = [1.0, 2.0];
        let b = [3.0, 1.0, 5.0];
        let ab = bern_mul(&a, &b);
        assert_eq!(ab.len(), 4);
        for t in [0.0, 0.25, 0.6, 1.0] {
            assert!((eval(&ab, t) - eval(&a, t) * eval(&b, t)).abs() < 1e-14);
        }
        let p = bern_pow(&a, 3);
        for t in [0.0, 0.3, 1.0] {
            assert!((eval(&p, t) - det::powi(eval(&a, t), 3)).abs() < 1e-13);
        }
        assert_eq!(bern_pow(&a, 0), vec![1.0]);
        assert!(bern_mul(&[], &a).is_empty());
    }

    /// The form is the section: `sum_k g_ik(t) / W(t)` is `f (-p1)^k` for face 0 and
    /// `(1 - f) (p2 - 1)^k` for face 1, as the module's definition of S has it, for either
    /// crossing; one of e = 1 is the plain one.
    #[test]
    fn form_is_the_section_of_its_definition() {
        let crossings = [1.0, 1.0, 2.5, 7.5].map(Crossing::Soft);
        for (at, n) in (2..=4_usize).flat_map(|n| (0..4).map(move |at| (at, n))) {
            let crossing = if at == 0 {
                Crossing::Plain
            } else {
                crossings[at]
            };
            let e = crossing.leaving();
            for w in [-0.9, -0.5252124, 0.0, 0.0342934, 0.5] {
                let form = gn_form_t(n, crossing, w);
                assert_eq!(form.w.len(), crossing.degree(n) + 1);
                assert_eq!(form.w.len(), 3 * n + if at == 0 { 2 } else { 3 });
                // the weights are positive (thumbweights below 1)
                assert!(form.w.iter().all(|&x| x > 0.0));
                for t in [0.1_f64, 0.4, 0.5, 0.9] {
                    let a = det::powi(1.0 - t, n as i32 + 1) * (1.0 - t + e * t);
                    let b = det::powi(t, n as i32 + 1) * (t + e * (1.0 - t));
                    let f = a / (a + b);
                    let p1 = t / (1.0 - w + w * t);
                    let p2 = t * (1.0 - w) / (1.0 - w * t);
                    let ww = eval(&form.w, t);
                    for k in 0..=n {
                        let g0 = eval(&form.g[0][k], t) / ww;
                        let g1 = eval(&form.g[1][k], t) / ww;
                        // T1(1 - p1) has (u - 1)^k = (-p1)^k; T2(p2) has (p2 - 1)^k
                        assert!(
                            (g0 - f * det::powi(-p1, k as i32)).abs() < 1e-13,
                            "{n} {w} {t} {k}"
                        );
                        assert!(
                            (g1 - (1.0 - f) * det::powi(p2 - 1.0, k as i32)).abs() < 1e-13,
                            "{n} {w} {t} {k}"
                        );
                    }
                }
            }
        }
    }

    /// The form as the fork builds it: every power multiplied up and every binomial taken
    /// again at each term.
    fn gn_form_term_by_term<Z: Ring>(n: usize, w: Z) -> GnSectionFormT<Z> {
        fn mul<Z: Ring>(a: &[Z], b: &[Z]) -> Vec<Z> {
            let (p, q) = (a.len() - 1, b.len() - 1);
            let mut r = vec![Z::lift(0.0); p + q + 1];
            for (i, &ai) in a.iter().enumerate() {
                for (j, &bj) in b.iter().enumerate() {
                    let c = Z::lift(binom(p, i) * binom(q, j)) / Z::lift(binom(p + q, i + j));
                    r[i + j] = r[i + j] + c * ai * bj;
                }
            }
            r
        }
        fn pow<Z: Ring>(a: &[Z], n: usize) -> Vec<Z> {
            let mut r = vec![Z::lift(1.0)];
            for _ in 0..n {
                r = mul(&r, a);
            }
            r
        }
        let (zero, one) = (Z::lift(0.0), Z::lift(1.0));
        let mut a = vec![zero; n + 2];
        let mut b = vec![zero; n + 2];
        a[0] = one;
        b[n + 1] = one;
        let wt = [one, one - w];
        let w_p_wt = [one - w, one];
        let minus_t = [zero, Z::lift(-1.0)];
        let t_minus_1 = [Z::lift(-1.0), zero];
        let ab: Vec<Z> = a.iter().zip(&b).map(|(&x, &y)| x + y).collect();
        let weights = mul(&mul(&ab, &pow(&w_p_wt, n)), &pow(&wt, n));
        let mut g = [Vec::new(), Vec::new()];
        for k in 0..=n {
            g[0].push(mul(
                &mul(&a, &pow(&wt, n)),
                &mul(&pow(&minus_t, k), &pow(&w_p_wt, n - k)),
            ));
            g[1].push(mul(
                &mul(&b, &pow(&w_p_wt, n)),
                &mul(&pow(&t_minus_1, k), &pow(&wt, n - k)),
            ));
        }
        GnSectionFormT { w: weights, g }
    }

    /// Building each power and binomial once gives the fork's term-by-term form to the
    /// bit (Debug prints a double's every bit but a NaN's payload, and a zero's sign), in
    /// doubles, intervals and the series the evaluation takes it in.
    #[test]
    fn form_built_once_per_power_is_the_term_by_term_form_bit_for_bit() {
        use super::super::interval::Ivl;
        use super::super::tay::Tay;
        for n in 2..=5_usize {
            for w in [-0.9, -0.5252123889, -1.0e-300, 0.0, 0.0342934, 0.5, 0.999] {
                assert_eq!(
                    format!("{:?}", gn_form_t(n, Crossing::Plain, w)),
                    format!("{:?}", gn_form_term_by_term(n, w)),
                    "{n} {w}"
                );
                let wi = Ivl::new(w - 1.0e-3, w + 1.0e-3);
                assert_eq!(
                    format!("{:?}", gn_form_t(n, Crossing::Plain, wi)),
                    format!("{:?}", gn_form_term_by_term(n, wi)),
                    "{n} {w}"
                );
                let mut ws = Tay::of_terms(w, 0.37);
                ws.set(2, -1.25);
                ws.set(3, 1.0e-7);
                ws.set(4, -0.0);
                assert_eq!(
                    format!("{:?}", gn_form_t(n, Crossing::Plain, ws)),
                    format!("{:?}", gn_form_term_by_term(n, ws)),
                    "{n} {w}"
                );
            }
        }
    }

    #[test]
    fn hermite_points_sided_interpolate_values_and_derivatives() {
        let s = [0.0, 1.0, 3.0];
        let v = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
        ];
        let d = [
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(1.5, 0.0, 0.0),
        ];
        let cps = hermite_points_sided(&s, &v, &d, &d);
        assert_eq!(cps.len(), 3 * (s.len() - 1) + 1);
        assert_eq!(cps[0], v[0]);
        assert_eq!(cps[1], Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(cps[2], Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(cps[3], v[1]);
        assert_eq!(cps[4], Vec3::new(1.0, 3.0, 0.0));
        assert_eq!(cps[5], Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(cps[6], v[2]);
        // A different incoming derivative at the middle station moves only the control
        // point before it; the outgoing one still sets the point after it.
        let mut d_in = d;
        d_in[1] = Vec3::new(6.0, 0.0, 0.0);
        let kinked = hermite_points_sided(&s, &v, &d, &d_in);
        assert_eq!(kinked[2], Vec3::new(-1.0, 1.0, 0.0));
        assert_eq!(kinked[4], cps[4]);
        assert_eq!(
            [kinked[0], kinked[1], kinked[3], kinked[5], kinked[6]],
            [cps[0], cps[1], cps[3], cps[5], cps[6]]
        );
        let (knots, mult) = hermite_knots(&s);
        assert_eq!(knots, s.to_vec());
        assert_eq!(mult, vec![4, 3, 4]);
    }

    /// One derivative at a station: its row is where a third knot would insert it, so the
    /// curve holds the knot twice without that row; two derivatives: three times (#30754).
    #[test]
    fn a_station_with_one_derivative_holds_its_knot_twice() {
        let s = [0.0, 1.0, 3.0];
        let v = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
        ];
        let d = [
            Vec3::new(1.0, 2.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
        ];
        let row = |c: &[Vec3]| {
            let c = c.to_vec();
            move |i: usize| c.get(i).map(|p| [p.x, p.y, p.z, 1.0])
        };
        let smooth = hermite_points_sided(&s, &v, &d, &d);
        assert!(c1_at(&s, 1, &row(&smooth)));
        let mut d_in = d;
        d_in[1] = Vec3::new(3.0, 1e-9, 0.0);
        let kinked = hermite_points_sided(&s, &v, &d, &d_in);
        assert!(!c1_at(&s, 1, &row(&kinked)));
        // ends are never held twice
        assert!(!c1_at(&s, 0, &row(&smooth)) && !c1_at(&s, 2, &row(&smooth)));

        let double = [false, true, false];
        let (knots, mult) = hermite_knots_held(&s, &double);
        assert_eq!((knots, mult), (s.to_vec(), vec![4, 2, 4]));
        let held = without_double(&smooth, 1, &double);
        assert_eq!(held.len(), smooth.len() - 1);
        assert_eq!(&held[..3], &smooth[..3]);
        assert_eq!(&held[3..], &smooth[4..]);
        // the dropped row is the one a knot inserted at s = 1 (alpha = 1 / 3) puts back
        let back = held[2] * (2.0 / 3.0) + held[3] * (1.0 / 3.0);
        assert!((back - smooth[3]).length() < 1e-15);
    }
}
