//! A bound on how far a UV curve lifted onto a NURBS net stands from its 3D curve over a
//! whole interval, from the polynomial the distance is.
//!
//! On one knot span of each of the four, the net `S`, the UV curve `(u, v)` (no weights) and
//! the 3D curve `C` are polynomials, `S` and `C` over their weights:
//!
//! ```text
//! S(u(t), v(t)) - C(t) = (Sw C_w - C_xyz S_w) / (S_w C_w),   Sw = S_xyz(u(t), v(t))
//! ```
//!
//! The numerator and the denominator are each one polynomial in `t`, of one degree. Their
//! Bernstein coefficients `N_i` and `W_i` over the interval are worked out, in outward-rounded
//! intervals, by de Boor's recurrence run on polynomials in place of numbers. The Bernstein
//! polynomials `B_i` are nowhere negative, so where every `W_i` is positive
//! `|sum N_i B_i| <= sum |N_i| B_i <= max(|N_i| / W_i) sum W_i B_i`, and that largest ratio
//! bounds the distance at every `t`: nothing is sampled. What `S` and `C` have in common
//! cancels within a coefficient, where an enclosure of each over an interval
//! ([`certified_lift`](super::exact_pieces::certified_lift)'s Taylor form) keeps the width of
//! both. `S` and `C` are first moved to a point near the curve, so the products and sums after
//! that round at the size of the curve. The move itself rounds at the size of the coordinates:
//! the width still grows with the distance from the origin, by a few last places of it, and
//! halving the interval does not make it less.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::{knot, span, Nurbs};
use crate::nurbs::bezier::binomial;

/// A polynomial by its Bernstein coefficients over the interval bounded.
pub(super) type Bernstein = Vec<Ivl>;

/// A point's homogeneous coordinates `(x w, y w, z w, w)`, each a polynomial.
pub(super) type Homogeneous = [Bernstein; 4];

/// The product of two polynomials: `B_i^p B_j^q = C(p,i) C(q,j) / C(p+q,i+j) B_(i+j)^(p+q)`.
/// `None` past the degree the binomials are kept to.
fn product(a: &[Ivl], b: &[Ivl]) -> Option<Bernstein> {
    let (p, q) = (a.len().checked_sub(1)?, b.len().checked_sub(1)?);
    let mut out = vec![Ivl::from(0.0); p + q + 1];
    for (i, &x) in a.iter().enumerate() {
        for (j, &y) in b.iter().enumerate() {
            let share = Ivl::from(binomial(p, i).ok()? * binomial(q, j).ok()?)
                / Ivl::from(binomial(p + q, i + j).ok()?);
            let slot = out.get_mut(i + j)?;
            *slot = *slot + share * (x * y);
        }
    }
    Some(out)
}

/// `a + b` or `a - b` by `with`, of one degree.
fn joined(a: &[Ivl], b: &[Ivl], with: impl Fn(Ivl, Ivl) -> Ivl) -> Option<Bernstein> {
    (a.len() == b.len()).then(|| a.iter().zip(b).map(|(&x, &y)| with(x, y)).collect())
}

/// The B-spline piece on knot span `at` at the parameter `t`, itself a polynomial: de
/// Boor's recurrence on `row`, the piece's `degree + 1` control points.
fn de_boor(
    knots: &[f64],
    degree: usize,
    at: usize,
    mut row: Vec<Homogeneous>,
    t: &[Ivl],
) -> Option<Homogeneous> {
    let first = at.checked_sub(degree)?;
    for level in 1..=degree {
        for j in (level..=degree).rev() {
            let left = Ivl::from(*knots.get(first + j)?);
            let right = Ivl::from(*knots.get(first + j + degree + 1 - level)?);
            let length = right - left;
            if !length.is_positive() {
                return None;
            }
            let up: Bernstein = t.iter().map(|&t| (t - left) / length).collect();
            let down: Bernstein = t.iter().map(|&t| (right - t) / length).collect();
            let (before, after) = (row.get(j - 1)?, row.get(j)?);
            let mut mixed = Homogeneous::default();
            for ((slot, x), y) in mixed.iter_mut().zip(before).zip(after) {
                *slot = joined(&product(&down, x)?, &product(&up, y)?, |x, y| x + y)?;
            }
            *row.get_mut(j)? = mixed;
        }
    }
    row.pop()
}

/// The control point at `index` of homogeneous `(x w, y w, z w, w)` rows, moved by `-about`.
fn control(pw: &[f64], index: usize, about: [f64; 3]) -> Option<Homogeneous> {
    let from = index.checked_mul(4)?;
    let &[x, y, z, w] = pw.get(from..from.checked_add(4)?)? else {
        return None;
    };
    let [ox, oy, oz] = about;
    let moved = |x: f64, o: f64| vec![Ivl::from(x) - Ivl::from(o) * Ivl::from(w)];
    Some([moved(x, ox), moved(y, oy), moved(z, oz), vec![Ivl::from(w)]])
}

/// The curve `nc` moved by `-about`, over `[a, b]` within one of its knot spans. `None` for
/// an interval across a knot or past the knots.
pub(super) fn curve_over(nc: &NurbsCurve, a: f64, b: f64, about: [f64; 3]) -> Option<Homogeneous> {
    let at = piece_of(&nc.u, nc.p, nc.n, Ivl::new(a, b), false)?;
    let first = at.checked_sub(nc.p)?;
    let row = (first..=at)
        .map(|i| control(&nc.pw, i, about))
        .collect::<Option<Vec<_>>>()?;
    de_boor(&nc.u, nc.p, at, row, &[Ivl::from(a), Ivl::from(b)])
}

/// The knot span `x` lies in, whole. `None` where it reaches past one; past the first and
/// the last knot the end spans hold when they `run_on`.
fn piece_of(knots: &[f64], p: usize, n: usize, x: Ivl, run_on: bool) -> Option<usize> {
    let at = span(knots, p, n, 0.5 * (x.lo + x.hi));
    let (from, to) = (knot(knots, at as isize), knot(knots, at as isize + 1));
    let after = from <= x.lo || run_on && from <= knot(knots, p as isize);
    let before = x.hi <= to || run_on && to >= knot(knots, n as isize);
    (after && before).then_some(at)
}

/// A bound on `|S(u(t), v(t)) - C(t)|` over the interval `u`, `v` and `curve` are given on
/// (module docs): `S` the net, `(u, v)` the UV curve, whose values lie in the box
/// `[in_u, in_v]`, and `curve` the 3D curve moved by `-about`. `run_on` when the net's end spans are the
/// surface past its domain too. `None` where the UV curve leaves one span of the net, a
/// weight is not proved positive, or the degrees are past the binomials kept.
pub(super) fn residual_bound(
    net: &Nurbs,
    [u, v]: [&[Ivl]; 2],
    [in_u, in_v]: [Ivl; 2],
    curve: &Homogeneous,
    about: [f64; 3],
    run_on: bool,
) -> Option<f64> {
    let ku = piece_of(&net.u, net.p, net.nu, in_u, run_on)?;
    let kv = piece_of(&net.v, net.q, net.nv, in_v, run_on)?;
    let (iu, iv) = (ku.checked_sub(net.p)?, kv.checked_sub(net.q)?);
    let rows = (iu..=ku)
        .map(|i| {
            let row = (iv..=kv)
                .map(|j| control(&net.pw, i * net.nv + j, about))
                .collect::<Option<Vec<_>>>()?;
            de_boor(&net.v, net.q, kv, row, v)
        })
        .collect::<Option<Vec<_>>>()?;
    let [sx, sy, sz, sw] = de_boor(&net.u, net.p, ku, rows, u)?;
    let [cx, cy, cz, cw] = curve;

    let apart = |s: &[Ivl], c: &[Ivl]| joined(&product(s, cw)?, &product(c, &sw)?, |s, c| s - c);
    let (x, y, z) = (apart(&sx, cx)?, apart(&sy, cy)?, apart(&sz, cz)?);
    let weights = product(&sw, cw)?;
    // `S` and `C` are each over a weight of their own: both are proved positive, not only the
    // product
    if !sw.iter().chain(cw).chain(&weights).all(|w| w.is_positive()) {
        return None;
    }
    let mut most = 0.0_f64;
    for (((x, y), z), &w) in x.iter().zip(&y).zip(&z).zip(&weights) {
        let [x, y, z] = [x, y, z].map(|c| Ivl::from(c.mag()));
        let far = ((x * x + y * y + z * z).sqrt() / w).hi;
        if !far.is_finite() {
            return None;
        }
        most = most.max(far);
    }
    Some(most)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A quarter of a cylinder of radius `r` about the Z line through `at`, from z = 0 up to
    /// `height`, its height in two spans.
    fn quarter_cylinder(at: [f64; 3], r: f64, height: f64) -> Nurbs {
        let mut pw = Vec::new();
        for (x, y, w) in arc(at, r) {
            for z in [0.0, 0.5, 1.0].map(|part| at[2] + part * height) {
                pw.extend([x * w, y * w, z * w, w]);
            }
        }
        Nurbs {
            p: 2,
            q: 1,
            nu: 3,
            nv: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            pw,
        }
    }

    /// The control points and weights of a quarter circle.
    fn arc(at: [f64; 3], r: f64) -> [(f64, f64, f64); 3] {
        let [x, y, _] = at;
        let half = 0.5_f64.sqrt();
        [(x + r, y, 1.0), (x + r, y + r, half), (x, y + r, 1.0)]
    }

    /// The cylinder's own arc at `height` over its foot.
    fn arc_curve(at: [f64; 3], r: f64, height: f64) -> NurbsCurve {
        let z = at[2] + height;
        let pw = arc(at, r).map(|(x, y, w)| [x * w, y * w, z * w, w]);
        NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: pw.concat(),
        }
    }

    fn bound(net: &Nurbs, u: [f64; 2], v: [f64; 2], curve: &NurbsCurve) -> Option<f64> {
        let about = [0, 1, 2].map(|i| curve.pw[i]);
        let on = curve_over(curve, 0.0, 1.0, about).unwrap();
        let hull = |x: [f64; 2]| Ivl::new(x[0].min(x[1]), x[0].max(x[1]));
        let (du, dv) = (u.map(Ivl::from), v.map(Ivl::from));
        residual_bound(net, [&du, &dv], [hull(u), hull(v)], &on, about, false)
    }

    /// A line of the net's own parameters lies on the cylinder's arc at the same parameter, and
    /// `apart` below it when the arc is moved up by that: the bound over the whole arc, in one
    /// piece, is `apart` to rounding, near the origin and 7e6 mm out. The
    /// rounding allowed is 256 last places of the largest coordinate: each of the two terms of
    /// a coordinate's difference passes up to three levels of de Boor and a product, about 16
    /// operations each and each rounded outward by a last place (64), for two terms (128) and
    /// the length of three coordinates (222).
    #[test]
    fn a_lines_distance_from_its_arc_is_bounded_to_rounding_however_far_out() {
        for far in [0.0, 1.0, 2e5, 7e6] {
            let at = [far, -2.0 * far, 0.5 * far];
            let net = quarter_cylinder(at, 5.0, 8.0);
            let rounding = 256.0 * f64::EPSILON * (2.0 * far + 13.0);
            for apart in [0.0, 1e-5, 0.3] {
                let curve = arc_curve(at, 5.0, 2.0 + apart);
                let bound = bound(&net, [0.0, 1.0], [0.25, 0.25], &curve).unwrap();
                assert!(
                    apart - rounding <= bound && bound <= apart + rounding,
                    "{far:e} out, {apart:e} apart: bounded by {bound:e}"
                );
            }
        }
    }

    /// Moving a control point to the new origin rounds, and the rounding is kept: with
    /// `e = 2^-52`, `1 - (1 + e)(1 + e)` is `-2e - e^2`, which no double is and which in plain
    /// doubles comes out as `-2e`, too large. The enclosure reaches below that.
    #[test]
    fn moving_the_origin_keeps_its_rounding() {
        let e = f64::EPSILON;
        let moved = control(&[1.0, 1.0, 1.0, 1.0 + e], 0, [1.0 + e; 3]).unwrap();
        for x in moved.iter().take(3).flatten() {
            assert!(x.lo < -2.0 * e && -2.0 * e <= x.hi, "{x:?}");
        }
    }

    /// The same line run at another pace is on the arc but not at the arc's parameter: the
    /// bound is no less than the gap at any parameter. The net's arc at `u` is the point
    /// `((1-u)^2 + sqrt(2) u (1-u), u^2 + sqrt(2) u (1-u)) r / w(u)`.
    #[test]
    fn a_line_at_another_pace_is_bounded_by_no_less_than_its_gap() {
        let r = 5.0;
        let on_arc = |u: f64| {
            let (a, b, c) = ((1.0 - u) * (1.0 - u), 2.0_f64.sqrt() * u * (1.0 - u), u * u);
            [a + b, b + c].map(|x| r * x / (a + b + c))
        };
        let (from, to) = (0.02, 0.97);
        let gap = (0..=1000)
            .map(|i| {
                let t = f64::from(i) / 1000.0;
                let ([x, y], [cx, cy]) = (on_arc(from + t * (to - from)), on_arc(t));
                crate::math::det::hypot(x - cx, y - cy)
            })
            .fold(0.0, f64::max);
        let net = quarter_cylinder([0.0; 3], r, 8.0);
        let curve = arc_curve([0.0; 3], r, 2.0);
        let bound = bound(&net, [from, to], [0.25, 0.25], &curve).unwrap();
        assert!(gap > 0.1 && bound >= gap, "{bound} for a gap of {gap}");
    }

    /// No bound where the distance is not one polynomial over positive weights: a line across
    /// a knot of the net, one past its end where the end span does not run on, a curve's
    /// interval across its knot, and a net with a weight that is not positive.
    #[test]
    fn no_bound_is_given_across_a_knot_past_an_end_or_without_positive_weights() {
        let curve = arc_curve([0.0; 3], 5.0, 2.0);
        let mut net = quarter_cylinder([0.0; 3], 5.0, 8.0);
        assert!(bound(&net, [0.0, 1.0], [0.0, 0.5], &curve).is_some());
        assert_eq!(bound(&net, [0.0, 1.0], [0.4, 0.6], &curve), None);
        assert_eq!(bound(&net, [0.0, 1.0], [0.9, 1.1], &curve), None);
        assert_eq!(bound(&net, [-0.1, 1.0], [0.0, 0.5], &curve), None);
        for w in net.pw.iter_mut().skip(3).step_by(4) {
            *w = -*w;
        }
        assert_eq!(bound(&net, [0.0, 1.0], [0.0, 0.5], &curve), None);
        let two_spans = NurbsCurve {
            p: 1,
            n: 3,
            u: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            pw: vec![0.0; 12],
        };
        assert!(curve_over(&two_spans, 0.0, 1.0, [0.0; 3]).is_none());
    }
}
