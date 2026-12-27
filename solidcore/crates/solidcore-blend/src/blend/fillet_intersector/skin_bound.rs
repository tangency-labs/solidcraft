//! A proved bound, over a whole span, of a variable round's skin's distance from the
//! interpolated ball family `R` through the solved sections about the span (#15256): not
//! from the round's true balls, and not a certificate of the round.
//!
//! Upstream: none (not in SMLib or SolidCraft).
//!
//! | Rust                     | Upstream |
//! |--------------------------|----------|
//! | [`BallFamily`]           | (none)   |
//! | [`BallFamily::through`]  | (none)   |
//! | [`span_bound`]           | (none)   |
//!
//! **What is bounded.** `FlushCurve` solves sections of the round exactly (to the solver's
//! convergence): the stations and the section in each span's middle, each a ball `(c, r)`
//! placed at the skin's own parameter where the skin passes the ball's touch circle.
//! [`BallFamily`] is the closed-form family `R` of balls through the solved balls about one
//! span: its two stations, its middle and, past a station where the round goes on smoothly
//! (not a corner of the radius law, not a radius of zero), the neighbouring span's middle.
//! Its centre and radius are their Lagrange interpolants (degree at most four) in the
//! centres' chord length `tau`, scaled to the span, over the nodes' range. The radius of a
//! ball is `|r(tau)|`; where the radius runs through zero, the nodes' radii take the signs
//! that make the law smoothest. The quantity bounded is `phi(x) = min_tau psi(tau; x)`,
//! `psi = |x - c(tau)| - |r(tau)|`, the signed distance from `x` to the union of `R`'s balls
//! (to their envelope where the nearest ball is inside the range), for every point
//! `x = S(u, v)` of the skin over the span `u in [t_a, t_b]` and its whole `v` range.
//! [`span_bound`] returns `B` with `|phi(S(u, v))| <= B` over that whole rectangle: no point
//! is sampled, every bound carries its rounding.
//!
//! **How.** With `F(tau; x) = |x - c|^2 - r^2 = psi (psi + 2 |r|)`:
//! - In the skin's homogeneous form about the middle ball's centre, `x = X / W` with `X`, `W`
//!   Bernstein polynomials on each Bézier piece (`crate::query::distance_bound`'s pieces,
//!   with the error they carry), and a correspondence `tau(s, v)` bilinear on the piece
//!   (through each corner's nearest ball, found by Newton's method; any correspondence
//!   serves: the bounds below hold for every `tau` in the range),
//!   `F W^2 = |X|^2 - 2 W X.c + W^2 (|c|^2 - r^2)` and `F_tau W^2` are polynomials in the
//!   piece's parameters, written in Bernstein form by products of Bernstein polynomials.
//! - The family's second derivative `F_tautau = 2 |c'|^2 - 2 (x - c).c'' - 2 r'^2 - 2 r r''`
//!   is enclosed in `[m, M]` over the whole range and the piece's box of points, on
//!   [`F2_CELLS`] cells: the part in `tau` alone as one Bernstein polynomial, `(x - c).c''`
//!   by intervals, widened for rounding. A piece with `m <= 0` is not proved (infinite).
//! - Lower side: for every `tau` in the range, `F(tau) >= F(u) + F_tau(u) (tau - u) +
//!   m (tau - u)^2 / 2 >= F(u) - F_tau(u)^2 / (2 m)` (`u` the correspondence), so
//!   `min_tau F >= (F W^2 . W^2 - (F_tau W^2)^2 / (2 m)) / W^4`, whose numerator is one
//!   polynomial: the least quotient of its Bernstein coefficients by `W^4`'s (in one
//!   degree, each with its error) bounds `min_tau F` from below on the piece (the rational
//!   convex hull property: the quotient is a mean of the coefficients' quotients with weights
//!   `w_i B_i >= 0`). Where that is negative, as `psi = sqrt(r^2 + F) - |r|` rises with `F`
//!   and, for `F < 0`, with `|r|`, `psi >= sqrt(r_lo^2 + F_min) - r_lo` (or
//!   `-sqrt(-F_min)` where `r_lo^2 + F_min < 0`), `r_lo` the least `|r|` over the `tau`
//!   where `F` can be negative (within `(|F_tau| + sqrt(F_tau^2 + 2 m |F|)) / m` of `u`).
//! - Upper side: with `tau* = u - F_tau(u) / M` inside the range,
//!   `F(tau*) <= F(u) - F_tau(u)^2 / (2 M)` (Taylor with `F_tautau <= M`), the same
//!   numerator with `M`; its largest coefficient bounds `F` at a ball of the family, and
//!   `psi <= sqrt(r_lo^2 + F) - r_lo` there (`psi` falls with `|r|` for `F > 0`); `F(u)`
//!   itself is the other candidate. At the correspondence also `psi <= max(F / (2 |r|), 0)`
//!   (for `F >= 0`, `|x - c| >= |r|`), as a quotient of polynomials where `r` is proved
//!   positive.
//! - Before those products, the same two sides from the ranges of `F` and `F_tau` over the
//!   piece alone (`F >= min F - max F_tau^2 / (2 m)`, `F <= max F`): wider, and enough where
//!   they already hold the piece within the tolerance.
//! - A piece whose bound exceeds the tolerance is halved (de Casteljau, with its error) in the
//!   parameter along which its polynomials' coefficients change most, in `u` where the radius
//!   comes within the bound of zero on it (the skin closes to a point there), the worst piece
//!   first, at most [`MAX_PIECES`] pieces per span. Every piece's bound is a bound, so the
//!   largest over the pieces left is returned, whatever stopped the subdivision: the cap, or a
//!   corner of a piece, a point of the skin, found past the tolerance, after which no cut can
//!   prove the span.
//!
//! **The coefficients' error** (Higham, *Accuracy and Stability of Numerical Algorithms*, 2nd
//! ed., section 3.1, `gamma_n = n u / (1 - n u)`), one absolute bound per polynomial:
//! - the skin's pieces: their own, from `pieces_about` (the form's, the extraction's and the
//!   translation's), and each quartering's;
//! - the family's polynomials written on a piece or a cell: Horner's rule on Bernstein
//!   polynomials, each step a product and a sum as below;
//! - a product of Bernstein polynomials: each coefficient is a sum of at most
//!   `N = (min du + 1)(min dv + 1)` terms, each two coefficients scaled by four exact
//!   binomials, multiplied, and divided by a product of two, so within `gamma_(N + 8)` of the
//!   product of the two largest coefficients (the binomial weights sum to one, Vandermonde);
//!   the inputs' errors `ea`, `eb` add `ea |b| + |a| eb + ea eb`;
//! - a degree elevation is a product with ones; a sum `a + x b`, `gamma_2 (|a| + |x| |b|)`;
//! - the final quotients and roots, `gamma_8` of the bound.
//!
//! **What is not bounded** (ARGUED, said where it is used): that `R` is the true family of the
//! round's balls between its solved sections (it is their interpolant, exact at them), and
//! that the nearest true ball of each skin point lies inside the range. So a span kept on
//! this bound is not marked certified. A peak or kink of the radius law strictly inside a
//! span, narrower than about a quarter of it, is not in `R` (radius corners are found only
//! at stations). Enclosing the true family, by interval Newton on the section equations, is
//! #16446; the round as its certified definition is #15657. The interpolant's
//! coefficients define `R`: their own rounding is no error of the bound.
//!
//! Deviations: not upstream. No recursion: the pieces wait on a work list, at most
//! [`MAX_PIECES`] per span.

use crate::geom::certified::{above, next_down, next_up};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point3, EFF_ZERO};
use crate::nurbs::math::gamma;
use crate::offset::construction::bernstein::{Bernstein2, Binomials};
use crate::query::distance_bound::{pieces_about, BezierPatches, Piece};
use crate::surface::surface::Surface;
use crate::{Result, SolidError};

const OP: &str = "blend::fillet_intersector::skin_bound::span_bound";

/// The cells of the family's range on which its second derivative is enclosed.
const F2_CELLS: usize = 8;

/// The most pieces one span's bound subdivides its skin into.
pub(super) const MAX_PIECES: usize = 256;

/// A solved ball of the round: its centre, its radius and the skin's parameter where the
/// skin passes its touch circle.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ball {
    /// The centre.
    pub(super) c: Point3,
    /// The radius.
    pub(super) r: f64,
    /// The skin's parameter.
    pub(super) at: f64,
}

/// A polynomial in `tau`, by its monomial coefficients (lowest first).
type Mono = Vec<f64>;

/// The closed-form family of balls through the solved balls about a span (its stations, its
/// middle and the neighbouring spans' middles where the round goes on smoothly past a
/// station): centre (about the middle ball's centre) and radius their Lagrange interpolants
/// in `tau = (t - t_m) / h` (degree at most four), over the nodes' range. The balls' radius
/// is `|r(tau)|` (`F` holds only `r^2`).
#[derive(Debug, Clone)]
pub(super) struct BallFamily {
    origin: Point3,
    /// Each node's skin parameter and family parameter, increasing: the start of the
    /// correspondence (piecewise linear between them).
    knots: Vec<(f64, f64)>,
    c: [Mono; 3],
    r: Mono,
    range: [f64; 2],
}

/// The Hermite interpolant through `(tau_i, y_i)` with slope `y'_i` where given (Newton's
/// divided differences on repeated nodes), in monomial form. It defines the family: its
/// rounding is not an error of anything.
fn hermite(data: &[(f64, f64, Option<f64>)]) -> Mono {
    let mut z = Vec::new();
    let mut y = Vec::new();
    let mut slope_at = Vec::new();
    for &(t, v, d) in data {
        z.push(t);
        y.push(v);
        slope_at.push(None);
        if let Some(d) = d {
            z.push(t);
            y.push(v);
            slope_at.push(Some(d));
        }
    }
    // the divided-difference table, column by column, keeping each column's head
    let mut heads = Vec::new();
    let mut column = y;
    let mut order = 0;
    while let Some(&head) = column.first() {
        heads.push(head);
        order += 1;
        let mut next = Vec::new();
        for (i, w) in column.windows(2).enumerate() {
            let (Some(&zi), Some(&zj)) = (z.get(i), z.get(i + order)) else {
                continue;
            };
            let [a, b] = [
                w.first().copied().unwrap_or(0.0),
                w.get(1).copied().unwrap_or(0.0),
            ];
            next.push(if zj == zi {
                slope_at.get(i + 1).copied().flatten().unwrap_or(0.0)
            } else {
                (b - a) / (zj - zi)
            });
        }
        column = next;
    }
    // Newton form to monomials: p = h0 + (t - z0)(h1 + (t - z1)(h2 + ...))
    let mut mono: Mono = Vec::new();
    for (k, &h) in heads.iter().enumerate().rev() {
        // mono = mono * (t - z_k) + h
        let zk = z.get(k).copied().unwrap_or(0.0);
        let mut next = vec![0.0; mono.len() + 1];
        for (i, &m) in mono.iter().enumerate() {
            if let Some(slot) = next.get_mut(i + 1) {
                *slot += m;
            }
            if let Some(slot) = next.get_mut(i) {
                *slot -= m * zk;
            }
        }
        if let Some(slot) = next.first_mut() {
            *slot += h;
        }
        mono = next;
    }
    mono
}

/// The signs of the nodes' radii (the first positive) whose second divided differences have
/// the least sum of squares: `|r|` folds where the law runs through zero, and the family is
/// fitted to the unfolded law. It only chooses the family, which the bounds do not trust.
fn smooth_signs(nodes: &[Ball]) -> Vec<f64> {
    let n = nodes.len();
    let mut best = (f64::INFINITY, vec![1.0; n]);
    if !(3..=8).contains(&n) {
        return best.1;
    }
    for mask in 0..(1_usize << (n - 1)) {
        let signs: Vec<f64> = (0..n)
            .map(|i| {
                if i > 0 && mask & (1 << (i - 1)) != 0 {
                    -1.0
                } else {
                    1.0
                }
            })
            .collect();
        let mut cost = 0.0;
        for (w, s) in nodes.windows(3).zip(signs.windows(3)) {
            if let ([a, b, c], [sa, sb, sc]) = (w, s) {
                let d1 = (sb * b.r - sa * a.r) / (b.at - a.at);
                let d2 = (sc * c.r - sb * b.r) / (c.at - b.at);
                let dd = (d2 - d1) / (c.at - a.at);
                cost += dd * dd;
            }
        }
        if cost < best.0 {
            best = (cost, signs);
        }
    }
    best.1
}

/// The value at the skin parameter `t` of the piecewise linear map through `(nodes[i].at,
/// values[i])` (extended by its end pieces).
fn interpolate(nodes: &[Ball], values: &[f64], t: f64) -> f64 {
    let pairs: Vec<(f64, f64)> = nodes
        .iter()
        .map(|q| q.at)
        .zip(values.iter().copied())
        .collect();
    linear_through(&pairs, t)
}

/// The piecewise linear map through `pairs` (increasing in their first) at `t`, extended
/// by its end pieces.
fn linear_through(pairs: &[(f64, f64)], t: f64) -> f64 {
    let n = pairs.len();
    let i = pairs
        .iter()
        .position(|&(x, _)| x > t)
        .unwrap_or(n)
        .clamp(1, n.saturating_sub(1).max(1));
    match (pairs.get(i - 1), pairs.get(i)) {
        (Some(&(x0, y0)), Some(&(x1, y1))) if x1 > x0 => y0 + (t - x0) * (y1 - y0) / (x1 - x0),
        (Some(&(_, y0)), _) => y0,
        _ => f64::NAN,
    }
}

/// The value of `p` at `t` (Horner).
fn eval(p: &[f64], t: f64) -> f64 {
    p.iter().rev().fold(0.0, |acc, &a| acc * t + a)
}

/// The derivative of `p`.
fn deriv(p: &[f64]) -> Mono {
    p.iter()
        .enumerate()
        .skip(1)
        .map(|(i, &a)| {
            #[allow(clippy::cast_precision_loss)]
            let k = i as f64;
            k * a
        })
        .collect()
}

/// The least `|x|` for `x` in `[lo, hi]` (NaN for a range that is not one).
fn least_size((lo, hi): (f64, f64)) -> f64 {
    if lo <= 0.0 && hi >= 0.0 {
        0.0
    } else if lo > 0.0 {
        lo
    } else if hi < 0.0 {
        -hi
    } else {
        f64::NAN
    }
}

/// The range of `a b` for `a`, `b` in their ranges.
fn product_range((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    let p = [a0 * b0, a0 * b1, a1 * b0, a1 * b1];
    (
        p.iter().copied().fold(f64::INFINITY, f64::min),
        p.iter().copied().fold(f64::NEG_INFINITY, f64::max),
    )
}

/// A Bernstein polynomial and a bound on each coefficient's error.
#[derive(Debug, Clone)]
struct Poly {
    p: Bernstein2,
    e: f64,
}

impl Poly {
    fn largest(&self) -> f64 {
        self.p.max_abs_coefficient()
    }

    fn lo(&self) -> f64 {
        self.p.min_coefficient() - self.e
    }

    fn hi(&self) -> f64 {
        self.p.max_coefficient() + self.e
    }

    fn mul(&self, o: &Self, bi: &Binomials) -> Result<Self> {
        let ((au, av), (bu, bv)) = (self.p.degrees(), o.p.degrees());
        let terms = (au.min(bu) + 1) * (av.min(bv) + 1);
        let (ma, mb) = (self.largest(), o.largest());
        let e = gamma(terms + 8) * ma * mb + self.e * mb + ma * o.e + self.e * o.e;
        Ok(Self {
            p: self.p.mul(&o.p, bi)?,
            e,
        })
    }

    fn elevate(&self, du: usize, dv: usize, bi: &Binomials) -> Result<Self> {
        let (su, sv) = self.p.degrees();
        if (su, sv) == (du, dv) {
            return Ok(self.clone());
        }
        let terms = (su.min(du.saturating_sub(su)) + 1) * (sv.min(dv.saturating_sub(sv)) + 1);
        Ok(Self {
            p: self.p.elevate(du, dv, bi)?,
            e: self.e + gamma(terms + 8) * self.largest(),
        })
    }

    /// `self + x o`.
    fn add_scaled(&self, o: &Self, x: f64, bi: &Binomials) -> Result<Self> {
        let ((au, av), (bu, bv)) = (self.p.degrees(), o.p.degrees());
        let (du, dv) = (au.max(bu), av.max(bv));
        let a = self.elevate(du, dv, bi)?;
        let b = o.elevate(du, dv, bi)?;
        let e = a.e + x.abs() * b.e + gamma(2) * (a.largest() + x.abs() * b.largest());
        Ok(Self {
            p: a.p.add_scaled(&b.p, x, bi)?,
            e,
        })
    }
}

/// The polynomial `p` of the correspondence `tau` (a polynomial on the piece), by Horner's
/// rule on Bernstein polynomials, with its error.
fn mono_of(p: &[f64], tau: &Poly, bi: &Binomials) -> Result<Poly> {
    let constant = |x: f64| Poly {
        p: Bernstein2::constant(x),
        e: 0.0,
    };
    let mut acc = constant(0.0);
    for &a in p.iter().rev() {
        acc = constant(a).add_scaled(&acc.mul(tau, bi)?, 1.0, bi)?;
    }
    Ok(acc)
}

/// The range of `p` over `[lo, hi]`: the hull of its Bernstein coefficients there, with
/// their error (`None` where not finite).
fn mono_range(p: &[f64], lo: f64, hi: f64, bi: &Binomials) -> Result<Option<(f64, f64)>> {
    let tau = Poly {
        p: Bernstein2::new(1, 0, vec![lo, hi])?,
        e: 0.0,
    };
    let q = mono_of(p, &tau, bi)?;
    let (a, b) = (q.lo(), q.hi());
    Ok((a.is_finite() && b.is_finite()).then_some((a, b)))
}

/// The range of the quotient `n / d` of two polynomials over the square, `d` positive: with
/// both written in one degree, `n / d = sum n_i B_i / sum d_i B_i` is a mean of the
/// coefficients' quotients `n_i / d_i` weighted by `d_i B_i >= 0` (the rational convex hull
/// property), each taken with its coefficients' errors and rounded outward; `None` where a
/// coefficient of `d` is not proved positive.
fn quotient_range(n: &Poly, d: &Poly, bi: &Binomials) -> Result<Option<(f64, f64)>> {
    let ((nu, nv), (du, dv)) = (n.p.degrees(), d.p.degrees());
    let (u, v) = (nu.max(du), nv.max(dv));
    let (n, d) = (n.elevate(u, v, bi)?, d.elevate(u, v, bi)?);
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for (&a, &b) in n.p.coefficients().iter().zip(d.p.coefficients()) {
        let (b_lo, b_hi) = (b - d.e, b + d.e);
        if !(b_lo > 0.0 && b_hi.is_finite()) {
            return Ok(None);
        }
        let (a_lo, a_hi) = (a - n.e, a + n.e);
        // (`min`/`max` drop a NaN: a coefficient that is not finite proves nothing)
        if !(a_lo.is_finite() && a_hi.is_finite()) {
            return Ok(None);
        }
        let q_lo = if a_lo >= 0.0 {
            a_lo / b_hi
        } else {
            a_lo / b_lo
        };
        let q_hi = if a_hi >= 0.0 {
            a_hi / b_lo
        } else {
            a_hi / b_hi
        };
        lo = lo.min(q_lo - gamma(1) * q_lo.abs());
        hi = hi.max(q_hi + gamma(1) * q_hi.abs());
    }
    Ok((lo.is_finite() && hi.is_finite()).then_some((lo, hi)))
}

/// Encloses the radius about the stored centre curve at the same longitudinal
/// parameter over the skin's full natural domain. This checks the NURBS fit
/// against the traced spine, including the portions used for trimming.
pub(crate) fn round_within_radius(
    k: &Kernel,
    skin: &crate::nurbs::b_spline_surface::BSplineSurface,
    centre: &crate::nurbs::b_spline_curve::BSplineCurve,
    radius: f64,
    tolerance: f64,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::srf_basic::Surface as Net;
    if !(tolerance > 0.0 && radius > tolerance && radius.is_finite()) {
        return Ok(false);
    }
    let Some(curve) = centre.gw_nurb() else {
        return Ok(false);
    };
    let extent = skin.natural_uv_domain();
    let span = centre.natural_interval();
    if extent.min().x < span.min() || extent.max().x > span.max() {
        return Ok(false);
    }
    // A tensor net constant in v represents the centre in its original u
    // parameters, without fitting or reparameterising it.
    let net = Net::new(
        curve.cpts().iter().map(|&p| vec![p, p]).collect(),
        curve.degree(),
        1,
        curve.knots().to_vec(),
        vec![
            extent.min().y,
            extent.min().y,
            extent.max().y,
            extent.max().y,
        ],
    )?;
    let origin = centre.evaluate_point(span.min())?;
    let (skin, _) = pieces_about(k, &Surface::from(skin.copy()), None, origin)?;
    let (mut spine, _) = pieces_about(
        k,
        &Surface::from(BSplineSurface::from_nurb(net, false)),
        None,
        origin,
    )?;
    spine.sort_by(|a, b| a.uv[1].total_cmp(&b.uv[1]));
    let lower = next_up(radius - tolerance);
    let upper = next_down(radius + tolerance);
    let limit_lo = next_up(lower * lower);
    let limit_hi = next_down(upper * upper);
    let bi = Binomials::new();
    let mut pairs = 0;
    for patch in &skin {
        k.check_cancelled(OP)?;
        let [start, end, _, _] = patch.uv;
        let mut covered = start;
        for axis in spine
            .iter()
            .skip(spine.partition_point(|p| p.uv[1] <= start))
        {
            if axis.uv[0] >= end {
                break;
            }
            let lo = start.max(axis.uv[0]);
            let hi = end.min(axis.uv[1]);
            pairs += 1;
            if lo > covered || hi <= lo || pairs > crate::query::distance_bound::MAX_PATCHES {
                return Ok(false);
            }
            let [x, y, z, w] = over_radius_span(patch, lo, hi);
            let [a, b, c, d] = over_radius_span(axis, lo, hi);
            let weight = w.mul(&d, &bi)?;
            let square = |p: &Poly, q: &Poly| -> Result<Poly> {
                let delta = p.mul(&d, &bi)?.add_scaled(&w.mul(q, &bi)?, -1.0, &bi)?;
                delta.mul(&delta, &bi)
            };
            let distance = square(&x, &a)?
                .add_scaled(&square(&y, &b)?, 1.0, &bi)?
                .add_scaled(&square(&z, &c)?, 1.0, &bi)?;
            if !quotient_range(&distance, &weight.mul(&weight, &bi)?, &bi)?
                .is_some_and(|(min, max)| min >= limit_lo && max <= limit_hi)
            {
                return Ok(false);
            }
            covered = hi;
        }
        if covered != end {
            return Ok(false);
        }
    }
    Ok(!skin.is_empty())
}

/// Restriction to the common knot span. The two ratios used by de Casteljau
/// carry the rounding of a difference and division. Two splits of a degree-p
/// row, including the relative coordinate of the second split, are covered by
/// gamma(24(p+1)) of the original coefficient magnitude.
fn over_radius_span(piece: &Piece, lo: f64, hi: f64) -> [Poly; 4] {
    let [start, end, _, _] = piece.uv;
    let u = |t: f64| ((t - start) / (end - start)).clamp(0.0, 1.0);
    let (a, b) = (u(lo), u(hi));
    piece.h.each_ref().map(|p| {
        if (lo, hi) == (start, end) {
            return Poly {
                p: p.clone(),
                e: piece.err,
            };
        }
        // Use the larger range for the first split. The next relative
        // parameter then divides by at least 1/2, even next to a knot.
        let restricted = if b >= 0.5 {
            p.split_u(b).0.split_u(a / b).1
        } else {
            p.split_u(a).1.split_u((b - a) / (1.0 - a)).0
        };
        Poly {
            p: restricted,
            e: piece.err + gamma(24 * (p.degrees().0 + 1)) * (p.max_abs_coefficient() + piece.err),
        }
    })
}

impl BallFamily {
    /// The family through `nodes` (distinct skin parameters, increasing), about the span
    /// `span` whose middle ball is at `t_m`, over the nodes' range; `None` for fewer than
    /// three nodes, nodes not finite or not increasing, or a span the range does not hold.
    pub(super) fn through(nodes: &[Ball], t_m: f64, span: [f64; 2]) -> Option<Self> {
        let [a, b] = span;
        let h = b - a;
        let finite = nodes.iter().all(|q| {
            q.c.x.is_finite()
                && q.c.y.is_finite()
                && q.c.z.is_finite()
                && q.r.is_finite()
                && q.at.is_finite()
        });
        let increasing = nodes.windows(2).all(|w| match w {
            [p, q] => p.at < q.at,
            _ => true,
        });
        let middle = nodes.iter().find(|q| q.at == t_m)?;
        let (first, last) = (nodes.first()?, nodes.last()?);
        if !(nodes.len() >= 3
            && finite
            && increasing
            && h > 0.0
            && h.is_finite()
            && first.at <= a
            && b <= last.at)
        {
            return None;
        }
        let o = middle.c;
        // the family's parameter: the centres' chord length, so that the centre moves at
        // about one speed and F is convex in it (the skin's parameter runs unevenly along
        // the centres); the skin's parameter where the centres do not move apart
        let mut sigma = Vec::with_capacity(nodes.len());
        let mut run = 0.0;
        for (i, q) in nodes.iter().enumerate() {
            if let Some(p) = i.checked_sub(1).and_then(|p| nodes.get(p)) {
                run += (q.c - p.c).length();
            }
            sigma.push(run);
        }
        let at_of = |t: f64| {
            nodes
                .iter()
                .zip(&sigma)
                .find(|(q, _)| q.at == t)
                .map(|(_, s)| *s)
        };
        let (sa, sb, sm) = (
            interpolate(nodes, &sigma, a),
            interpolate(nodes, &sigma, b),
            at_of(t_m)?,
        );
        let chord = sb - sa;
        let by_chord = chord > EFF_ZERO * (1.0 + run)
            && sigma.windows(2).all(|w| match w {
                [p, q] => p < q,
                _ => true,
            });
        let tau_of: Vec<f64> = if by_chord {
            sigma.iter().map(|s| (s - sm) / chord).collect()
        } else {
            nodes.iter().map(|q| (q.at - t_m) / h).collect()
        };
        let fit = |pick: &dyn Fn(&Ball) -> f64| {
            let data: Vec<(f64, f64, Option<f64>)> = nodes
                .iter()
                .zip(&tau_of)
                .map(|(q, t)| (*t, pick(q), None))
                .collect();
            hermite(&data)
        };
        let c = [
            fit(&|q| q.c.x - o.x),
            fit(&|q| q.c.y - o.y),
            fit(&|q| q.c.z - o.z),
        ];
        // (the balls' radius is |r|: where it runs through zero between the nodes, the
        // signs that make the radii's divided differences smoothest give the smooth law)
        let signs = smooth_signs(nodes);
        let signed: Vec<(f64, f64, Option<f64>)> = nodes
            .iter()
            .zip(&signs)
            .zip(&tau_of)
            .map(|((q, s), t)| (*t, s * q.r, None))
            .collect();
        let r = hermite(&signed);
        let coefficients_finite = c.iter().chain([&r]).flatten().all(|g| g.is_finite());
        let (Some(&lo), Some(&hi)) = (tau_of.first(), tau_of.last()) else {
            return None;
        };
        // (every `clamp(lo, hi)` below relies on this: neither NaN nor crossed)
        if !above(hi, lo) {
            return None;
        }
        coefficients_finite.then_some(Self {
            origin: o,
            knots: nodes
                .iter()
                .map(|q| q.at)
                .zip(tau_of.iter().copied())
                .collect(),
            c,
            r,
            range: [lo, hi],
        })
    }

    /// What the family alone gives to `F_tautau` ([`second_derivative`]) on each of the
    /// [`F2_CELLS`] cells of its range, made once for all the pieces bounded against it; `None`
    /// where a range is not finite.
    fn rate_cells(&self, bi: &Binomials) -> Result<Option<Vec<RateCell>>> {
        let [lo, hi] = self.range;
        let mut made = Vec::with_capacity(F2_CELLS);
        #[allow(clippy::cast_precision_loss)]
        let cells = F2_CELLS as f64;
        for i in 0..F2_CELLS {
            #[allow(clippy::cast_precision_loss)]
            let (a, b) = (
                lo + (hi - lo) * (i as f64 / cells),
                // (the last cell ends at `hi` itself, not a rounding short of it)
                if i + 1 == F2_CELLS {
                    hi
                } else {
                    lo + (hi - lo) * ((i + 1) as f64 / cells)
                },
            );
            let tau = Poly {
                p: Bernstein2::new(1, 0, vec![a, b])?,
                e: 0.0,
            };
            let dr = deriv(&self.r);
            let r = mono_of(&self.r, &tau, bi)?;
            let rs = mono_of(&dr, &tau, bi)?;
            let rss = mono_of(&deriv(&dr), &tau, bi)?;
            let mut g = rs.mul(&rs, bi)?.add_scaled(&r.mul(&rss, bi)?, 1.0, bi)?;
            g = Poly {
                p: g.p.scale(-2.0),
                e: 2.0 * g.e,
            };
            let mut axes = [((0.0, 0.0), (0.0, 0.0)); 3];
            for (c, slot) in self.c.iter().zip(axes.iter_mut()) {
                let d = deriv(c);
                let cs = mono_of(&d, &tau, bi)?;
                g = g.add_scaled(&cs.mul(&cs, bi)?, 2.0, bi)?;
                let (Some(centre), Some(curve)) =
                    (mono_range(c, a, b, bi)?, mono_range(&deriv(&d), a, b, bi)?)
                else {
                    return Ok(None);
                };
                *slot = (centre, curve);
            }
            made.push(RateCell {
                g: (g.lo(), g.hi()),
                largest: g.largest(),
                axes,
            });
        }
        Ok(Some(made))
    }

    /// The signed distance `|x - c(tau)| - |r(tau)|` of the point `x` (about the origin) from
    /// the ball at `tau`.
    fn off_ball(&self, x: [f64; 3], tau: f64) -> f64 {
        let square: f64 = self
            .c
            .iter()
            .zip(x)
            .map(|(c, x)| det::powi(x - eval(c, tau), 2))
            .sum();
        square.sqrt() - eval(&self.r, tau).abs()
    }

    /// The lower side of `phi` where `F >= g_lo` over the range, `F` negative only for `tau`
    /// in `span`: `psi = sqrt(r^2 + F) - |r|` rises with `F` and, for `F < 0`, with `|r|`.
    fn below(&self, g_lo: f64, [a, b]: [f64; 2], bi: &Binomials) -> Result<f64> {
        if g_lo >= 0.0 {
            return Ok(0.0);
        }
        let r_lo = mono_range(&self.r, a, b, bi)?.map_or(f64::NAN, least_size);
        let d = r_lo * r_lo + g_lo;
        Ok(if d >= 0.0 {
            g_lo / (d.sqrt() + r_lo)
        } else {
            -(-g_lo).sqrt()
        })
    }

    /// The upper side of `phi` where `F <= f_up` at a ball of the family with `tau` in `span`:
    /// `psi` rises with `F` and, for `F > 0`, falls with `|r|`.
    fn over(&self, f_up: f64, [a, b]: [f64; 2], bi: &Binomials) -> Result<f64> {
        if f_up <= 0.0 {
            return Ok(0.0);
        }
        let r_lo = mono_range(&self.r, a, b, bi)?.map_or(f64::NAN, least_size);
        Ok(f_up / ((r_lo * r_lo + f_up).sqrt() + r_lo))
    }

    /// Whether the family's radius comes within `bound` of zero over the piece (by the start
    /// of its correspondence): it only steers how the piece is cut.
    fn radius_vanishes_on(&self, piece: &Piece, bound: f64, bi: &Binomials) -> Result<bool> {
        let [lo, hi] = self.range;
        let [u0, u1, _, _] = piece.uv;
        let (a, b) = (
            self.start_at(u0).clamp(lo, hi),
            self.start_at(u1).clamp(lo, hi),
        );
        Ok(mono_range(&self.r, a.min(b), a.max(b), bi)?
            .is_some_and(|range| !above(least_size(range), bound)))
    }

    /// The family parameter the correspondence starts from at the skin parameter `u`.
    fn start_at(&self, u: f64) -> f64 {
        linear_through(&self.knots, u)
    }

    /// The family's parameter nearest the point `p` (about the origin) by `F`: Newton's
    /// method on `F_tau = 0` from `start`, kept inside the range; `start` where it does not
    /// settle. It only chooses the correspondence, which the bounds do not trust.
    fn nearest(&self, p: [f64; 3], start: f64) -> f64 {
        let [lo, hi] = self.range;
        let dc: Vec<Mono> = self.c.iter().map(|g| deriv(g)).collect();
        let ddc: Vec<Mono> = dc.iter().map(|g| deriv(g)).collect();
        let (dr, ddr) = (deriv(&self.r), deriv(&deriv(&self.r)));
        let mut t = start;
        for _ in 0..12 {
            let (mut f1, mut f2) = (0.0, 0.0);
            for (((g, d), dd), x) in self.c.iter().zip(&dc).zip(&ddc).zip(p) {
                let off = x - eval(g, t);
                let slope = eval(d, t);
                f1 -= 2.0 * off * slope;
                f2 += 2.0 * (slope * slope - off * eval(dd, t));
            }
            let (r, rs, rss) = (eval(&self.r, t), eval(&dr, t), eval(&ddr, t));
            f1 -= 2.0 * r * rs;
            f2 -= 2.0 * (rs * rs + r * rss);
            let next = (t - f1 / f2).clamp(lo, hi);
            if !next.is_finite() || !above(f2, 0.0) {
                return start;
            }
            t = next;
        }
        t
    }

    /// The bound of `|phi|` over one piece of the skin (module docs); infinite where it is
    /// not proved (a second derivative not proved positive, weights not proved positive, a
    /// radius not proved positive where it is used, or a value that is not finite).
    ///
    /// Beside it, what steers the subdivision: how far a corner of the piece, a point of the
    /// skin, certainly lies from the balls (infinite where no piece holding it can be proved),
    /// and which way the piece is best halved.
    #[allow(clippy::too_many_lines)]
    fn piece_bound(
        &self,
        piece: &Piece,
        cells: Option<&[RateCell]>,
        tol: f64,
        bi: &Binomials,
    ) -> Result<PieceBound> {
        let [lo, hi] = self.range;
        let [x, y, z, w] = &piece.h;
        // the correspondence: bilinear in the piece's parameters through each corner's
        // nearest ball of the family (found by Newton's method, which only steers: any
        // correspondence inside the range serves, the bounds hold for every tau in it)
        let [u0, u1, _, _] = piece.uv;
        let corner_u = [u0, u0, u1, u1];
        let mut corners = [0.0; 4];
        let mut points = [[0.0; 3]; 4];
        let (du, dv) = w.degrees();
        let at = |p: &Bernstein2, i: usize, j: usize| {
            p.coefficients()
                .get(i * (dv + 1) + j)
                .copied()
                .unwrap_or(f64::NAN)
        };
        for (((slot, point), (i, j)), u) in corners
            .iter_mut()
            .zip(points.iter_mut())
            .zip([(0, 0), (0, dv), (du, 0), (du, dv)])
            .zip(corner_u)
        {
            let wc = at(w, i, j);
            let p = [at(x, i, j) / wc, at(y, i, j) / wc, at(z, i, j) / wc];
            *point = p;
            *slot = self.nearest(p, self.start_at(u).clamp(lo, hi));
        }
        let [t00, t01, t10, t11] = corners;
        let tau = Poly {
            p: Bernstein2::new(1, 1, vec![t00, t01, t10, t11])?,
            e: 0.0,
        };
        let (tau0, tau1) = (
            corners.iter().copied().fold(f64::INFINITY, f64::min),
            corners.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        );
        let homog = |p: &Bernstein2| Poly {
            p: p.clone(),
            e: piece.err,
        };
        let (xs, w) = ([homog(x), homog(y), homog(z)], homog(w));
        // (not proved, nothing said of its corners: cut as it is long)
        let mut out = PieceBound {
            bound: f64::INFINITY,
            seen: 0.0,
            along_u: None,
        };
        if !(w.lo() > 0.0 && w.hi().is_finite()) {
            return Ok(out);
        }

        // F W^2 and F_tau W^2 along the piece
        let [cx, cy, cz] = &self.c;
        let (dcx, dcy, dcz) = (deriv(cx), deriv(cy), deriv(cz));
        let cs = [
            mono_of(cx, &tau, bi)?,
            mono_of(cy, &tau, bi)?,
            mono_of(cz, &tau, bi)?,
        ];
        let ds = [
            mono_of(&dcx, &tau, bi)?,
            mono_of(&dcy, &tau, bi)?,
            mono_of(&dcz, &tau, bi)?,
        ];
        let rr = mono_of(&self.r, &tau, bi)?;
        let dr = mono_of(&deriv(&self.r), &tau, bi)?;
        // (scaling by -1 and -2 is exact)
        let r2 = rr.mul(&rr, bi)?;
        let mut q = Poly {
            p: r2.p.scale(-1.0),
            e: r2.e,
        };
        let rdr = rr.mul(&dr, bi)?;
        let mut dq = Poly {
            p: rdr.p.scale(-2.0),
            e: 2.0 * rdr.e,
        };
        let mut a = Poly {
            p: Bernstein2::constant(0.0),
            e: 0.0,
        };
        let mut wx_c = a.clone();
        let mut wx_d = a.clone();
        for ((xk, ck), dk) in xs.iter().zip(&cs).zip(&ds) {
            a = a.add_scaled(&xk.mul(xk, bi)?, 1.0, bi)?;
            q = q.add_scaled(&ck.mul(ck, bi)?, 1.0, bi)?;
            dq = dq.add_scaled(&ck.mul(dk, bi)?, 2.0, bi)?;
            let b = w.mul(xk, bi)?;
            wx_c = wx_c.add_scaled(&b.mul(ck, bi)?, 1.0, bi)?;
            wx_d = wx_d.add_scaled(&b.mul(dk, bi)?, 1.0, bi)?;
        }
        let c2 = w.mul(&w, bi)?;
        let fw = a
            .add_scaled(&wx_c, -2.0, bi)?
            .add_scaled(&c2.mul(&q, bi)?, 1.0, bi)?;
        let ftw = c2.mul(&dq, bi)?.add_scaled(&wx_d, -2.0, bi)?;

        // F and |F_tau| at the correspondence
        let (Some((f_lo, f_hi)), Some((ft_lo, ft_hi))) = (
            quotient_range(&fw, &c2, bi)?,
            quotient_range(&ftw, &c2, bi)?,
        ) else {
            return Ok(out);
        };
        let ft_abs = ft_lo.abs().max(ft_hi.abs());
        let f_abs = f_lo.abs().max(f_hi.abs());

        // F_tautau over the range and the piece's box of points: `G = 2 |c'|^2 - 2 r'^2 -
        // 2 r r''` (of tau alone) as one Bernstein polynomial and `2 (x - c).c''` as an
        // interval, on each of `F2_CELLS` cells of the range
        let (box_lo, box_hi) = piece.widened_box()?;
        let (m, big_m) = second_derivative(cells, box_lo, box_hi);
        if !(m > 0.0 && big_m.is_finite()) {
            // (a piece that holds a corner whose own second derivative is not positive is never
            // proved, however small)
            if points
                .iter()
                .any(|p| second_derivative(cells, *p, *p).0 <= 0.0)
            {
                out.seen = f64::INFINITY;
            }
            return Ok(out);
        }

        // (rounded so that the kappa it stands for is at most m, at least M)
        let x_lo = (1.0 / (2.0 * m)) * (1.0 + gamma(3));
        let x_hi = (1.0 / (2.0 * big_m)) * (1.0 - gamma(3));
        // (where F can be negative: within reach of the correspondence)
        let reach = (ft_abs + (ft_abs * ft_abs + 2.0 * m * f_abs).sqrt()) / m * (1.0 + gamma(8));
        let reached = [(tau0 - reach).max(lo), (tau1 + reach).min(hi)];

        // the same two sides from the ranges of F and F_tau alone: the products below, of the
        // highest degrees, are made only where these do not hold the piece within the tolerance
        let dip = ft_abs * ft_abs * x_lo;
        let g_lo = f_lo - dip - gamma(4) * (f_lo.abs() + dip);
        out.bound = combine(
            self.below(g_lo, reached, bi)?,
            self.over(f_hi, [tau0, tau1], bi)?,
        );
        if out.bound <= tol {
            return Ok(out);
        }

        // (F is convex in tau at a corner, so its nearest ball there is the nearest of all)
        for (p, tau) in points.iter().zip(corners) {
            let off = self.off_ball(*p, tau).abs();
            if off.is_finite() {
                out.seen = out.seen.max(off);
            }
        }
        // (the bound's excess is the bend of F's coefficients and the change of F_tau's: the
        // way of the larger is halved)
        let ([fu, fv], [gu, gv]) = (net_change(&fw.p, 2), net_change(&ftw.p, 1));
        let weight = 2.0 * ft_abs * x_lo;
        out.along_u = Some(fu + weight * gu >= fv + weight * gv);

        // (F W^2) W^2 - (F_tau W^2)^2 x, for x = 1 / (2 kappa)
        let w4 = c2.mul(&c2, bi)?;
        let p1 = fw.mul(&c2, bi)?;
        let p2 = ftw.mul(&ftw, bi)?;
        let n_lo = p1.add_scaled(&p2, -x_lo, bi)?;
        let n_hi = p1.add_scaled(&p2, -x_hi, bi)?;

        // the lower side: min over the range of F, then of psi
        let Some((g_lo, _)) = quotient_range(&n_lo, &w4, bi)? else {
            return Ok(out);
        };
        let phi_lo = self.below(g_lo, reached, bi)?;

        // the upper side: F at the correspondence, or at the Taylor step where it fits
        let step = ft_abs / big_m * (1.0 + gamma(4));
        let fits = tau0 - step >= lo && tau1 + step <= hi;
        let (f_up, r_span) = if fits {
            let Some((_, g_hi)) = quotient_range(&n_hi, &w4, bi)? else {
                return Ok(out);
            };
            (f_hi.min(g_hi), [tau0 - step, tau1 + step])
        } else {
            (f_hi, [tau0, tau1])
        };
        let phi_hi = if f_up <= 0.0 {
            0.0
        } else {
            let by_root = self.over(f_up, r_span, bi)?;
            // and at the correspondence, psi = F / (rho + r) <= F / (2 r) where F >= 0 (so
            // rho >= r), psi < 0 elsewhere: max(F / (2 r), 0) bounds it, as a quotient of
            // polynomials where r is proved positive (where the radius runs to zero)
            let den = rr.mul(&c2, bi)?;
            let den = Poly {
                p: den.p.scale(2.0),
                e: 2.0 * den.e,
            };
            // (each candidate is a bound by itself; one that is NaN proves nothing, and
            // `min` must not let it stand in for the other)
            let by_root = not_proved(by_root);
            match quotient_range(&fw, &den, bi)? {
                Some((_, q)) => by_root.min(not_proved(q.max(0.0))),
                None => by_root,
            }
        };

        // (each is a bound by itself)
        out.bound = out.bound.min(combine(phi_lo, phi_hi));
        Ok(out)
    }
}

/// [`BallFamily::rate_cells`]: on one cell of the family's range, the range and the largest
/// coefficient of `2 |c'|^2 - 2 r'^2 - 2 r r''` and, for each axis, the ranges of `c` and `c''`.
struct RateCell {
    g: (f64, f64),
    largest: f64,
    axes: [((f64, f64), (f64, f64)); 3],
}

/// [`BallFamily::piece_bound`]'s answer.
struct PieceBound {
    /// The bound of `|phi|` over the piece.
    bound: f64,
    /// The largest `|phi|` at a corner of the piece.
    seen: f64,
    /// Whether halving the piece in `u` brings the bound down more than in `v`, where the
    /// bound got so far as to tell.
    along_u: Option<bool>,
}

/// The range `[m, M]` of `F_tautau = 2 |c'|^2 - 2 (x - c).c'' - 2 r'^2 - 2 r r''` over the
/// family's range and the box of points `[box_lo, box_hi]` (about the origin): on each of its
/// `cells` the part of `tau` alone, a Bernstein polynomial with its error, and `(x - c).c''` by
/// intervals, widened for their rounding. `(-inf, inf)` where a range is not finite.
fn second_derivative(cells: Option<&[RateCell]>, box_lo: [f64; 3], box_hi: [f64; 3]) -> (f64, f64) {
    let unknown = (f64::NEG_INFINITY, f64::INFINITY);
    let Some(cells) = cells else {
        return unknown;
    };
    let (mut m, mut big_m) = (f64::INFINITY, f64::NEG_INFINITY);
    for cell in cells {
        let (mut dot_lo, mut dot_hi, mut mag) = (0.0_f64, 0.0_f64, 0.0_f64);
        for ((((cl, ch), curve), xl), xh) in cell.axes.into_iter().zip(box_lo).zip(box_hi) {
            let off = product_range((xl - ch, xh - cl), curve);
            dot_lo += off.0;
            dot_hi += off.1;
            mag += off.0.abs().max(off.1.abs());
        }
        let slack = gamma(8) * 2.0 * (mag + cell.largest);
        let (low, high) = (
            cell.g.0 - 2.0 * dot_hi - slack,
            cell.g.1 - 2.0 * dot_lo + slack,
        );
        // (`min` and `max` would drop a NaN)
        if low.is_nan() || high.is_nan() {
            return unknown;
        }
        m = m.min(low);
        big_m = big_m.max(high);
    }
    (m, big_m)
}

/// How much `p`'s coefficients change along each parameter: the largest difference of the
/// order `order` (1 or 2) of neighbours, times the degree. It only steers.
fn net_change(p: &Bernstein2, order: usize) -> [f64; 2] {
    let (du, dv) = p.degrees();
    let c = p.coefficients();
    let along = |stride: usize, i: usize| {
        let at = |k: usize| c.get(i + k * stride).copied().unwrap_or(0.0);
        if order == 1 {
            (at(1) - at(0)).abs()
        } else {
            (at(2) - 2.0 * at(1) + at(0)).abs()
        }
    };
    let (mut u, mut v) = (0.0_f64, 0.0_f64);
    for i in 0..=du {
        for j in 0..=dv {
            let k = i * (dv + 1) + j;
            if i + order <= du {
                u = u.max(along(dv + 1, k));
            }
            if j + order <= dv {
                v = v.max(along(1, k));
            }
        }
    }
    #[allow(clippy::cast_precision_loss)]
    let degrees = (du as f64, dv as f64);
    [u * degrees.0, v * degrees.1]
}

/// `x`, or infinity for a NaN (a bound that is not proved).
fn not_proved(x: f64) -> f64 {
    if x.is_nan() {
        f64::INFINITY
    } else {
        x
    }
}

/// The bound of `|phi|` from its lower side `phi_lo` and upper side `phi_hi`, widened for
/// the final quotients and roots: infinite where either side is NaN or infinite (`f64::max`
/// would drop a NaN side and bound the piece by the other alone).
fn combine(phi_lo: f64, phi_hi: f64) -> f64 {
    let bound = not_proved(-phi_lo).max(not_proved(phi_hi)).max(0.0) * (1.0 + gamma(8));
    if bound.is_finite() {
        bound
    } else {
        f64::INFINITY
    }
}

/// The proved bound of `|phi|` (module docs) over the skin, decomposed once into its Bézier
/// patches `skin` ([`BezierPatches::of`], which the caller takes for an unsupported skin as
/// one with no proved bound), on the rectangle `u` x `v` of its parameters, against the
/// family `family`: every piece is bounded, and a piece over `tol` is cut while fewer
/// than [`MAX_PIECES`] are made; the largest bound over the pieces left. Infinite where a
/// piece is not proved, or the skin has no Bézier pieces with positive weights.
///
/// # Errors
///
/// A cancellation; those of the pieces' construction other than their being unsupported.
#[allow(clippy::too_many_arguments)]
pub(super) fn span_bound(
    k: &Kernel,
    skin: &BezierPatches,
    family: &BallFamily,
    u: [f64; 2],
    v: [f64; 2],
    tol: f64,
    bi: &Binomials,
    proved: &mut SpanProofs,
) -> Result<f64> {
    let [u0, u1] = u;
    let [v0, v1] = v;
    let rect = Extent2d::from_bounds(u0, v0, u1, v1);
    let (mut work, slack) = match skin.pieces_about(Some(&rect), family.origin) {
        Ok(found) => found,
        Err(SolidError::Unsupported { .. }) => return Ok(f64::INFINITY),
        Err(e) => return Err(e),
    };
    if work.is_empty() {
        return Ok(f64::INFINITY);
    }
    let key = proof_key(family, &work, slack, tol);
    if let Some(&bound) = proved.get(&key) {
        return Ok(bound);
    }
    let cells = match family.rate_cells(bi) {
        Ok(cells) => cells,
        Err(SolidError::Unsupported { .. }) => None,
        Err(e) => return Err(e),
    };
    let mut made = work.len();
    // the largest bound of the pieces within the tolerance, the pieces over it, and the farthest
    // a point of the skin was seen from the balls
    let (mut worst, mut seen) = (0.0_f64, 0.0_f64);
    let mut over: Vec<(PieceBound, Piece)> = Vec::new();
    loop {
        while let Some(piece) = work.pop() {
            k.check_cancelled(OP)?;
            let found = match family.piece_bound(&piece, cells.as_deref(), tol, bi) {
                Ok(found) => found,
                Err(SolidError::Unsupported { .. }) => PieceBound {
                    bound: f64::INFINITY,
                    seen: 0.0,
                    along_u: None,
                },
                Err(e) => return Err(e),
            };
            seen = seen.max(found.seen);
            if found.bound <= tol {
                worst = worst.max(found.bound);
            } else {
                over.push((found, piece));
            }
        }
        // the piece with the largest bound is cut next, so the bound of the span falls at each
        // cut (every bound here is a number or infinite, `combine`)
        let Some(at) = (0..over.len()).max_by(|&a, &b| {
            let bound = |i: usize| over.get(i).map_or(0.0, |(found, _)| found.bound);
            bound(a).total_cmp(&bound(b))
        }) else {
            break;
        };
        let (found, piece) = over.swap_remove(at);
        // no cut brings the span within the tolerance once a point of its skin is past it: then
        // only until its bound says about how far
        if made + 4 > MAX_PIECES || (seen > tol && found.bound <= SEEN_ENOUGH * seen) {
            worst = worst.max(found.bound);
            break;
        }
        // (where the radius runs to zero on the piece the skin closes to a point along its
        // v, and only its length in u brings the bound down: halved in u; else the way that
        // bounds it best, or quartered where nothing tells)
        let along_u = if family.radius_vanishes_on(&piece, found.bound, bi)? {
            Some(true)
        } else {
            found.along_u
        };
        if let Some(along_u) = along_u {
            made += 2;
            work.extend(halves(&piece, along_u));
        } else {
            made += 4;
            work.extend(piece.quarters()?);
        }
    }
    proved.insert(key, worst + slack);
    Ok(worst + slack)
}

/// A span whose skin was seen past the tolerance is cut until its bound is within this factor of
/// the farthest point seen: it is split either way, and the bound only tells how far off it is.
const SEEN_ENOUGH: f64 = 1.5;

/// The bounds [`span_bound`] proved on one curve's skins, kept across the skin check's rounds
/// (each round builds the skin again from its stations, and a span whose stations, skin and
/// balls did not change is the same proof): by [`proof_key`].
pub(super) type SpanProofs = std::collections::HashMap<Vec<u64>, f64>;

/// Everything [`span_bound`]'s bound is a function of, by its bits: the family (its origin,
/// its correspondence's knots, its centre's and radius's coefficients and its range), the
/// pieces in their order (their coefficients, their error and their rectangle), the slack
/// and the tolerance. Two spans with one key have one bound, to the bit.
fn proof_key(family: &BallFamily, pieces: &[Piece], slack: f64, tol: f64) -> Vec<u64> {
    let mut key = Vec::new();
    let mut put = |x: f64| key.push(x.to_bits());
    let o = family.origin;
    [o.x, o.y, o.z, slack, tol].into_iter().for_each(&mut put);
    for (t, tau) in &family.knots {
        put(*t);
        put(*tau);
    }
    for poly in family.c.iter().chain([&family.r]) {
        // (each polynomial's length, so the coefficients of one cannot pass for another's)
        #[allow(clippy::cast_precision_loss)]
        put(poly.len() as f64);
        poly.iter().copied().for_each(&mut put);
    }
    family.range.into_iter().for_each(&mut put);
    for piece in pieces {
        put(piece.err);
        piece.uv.into_iter().for_each(&mut put);
        for h in &piece.h {
            let (du, dv) = h.degrees();
            #[allow(clippy::cast_precision_loss)]
            [du as f64, dv as f64].into_iter().for_each(&mut put);
            h.coefficients().iter().copied().for_each(&mut put);
        }
    }
    key
}

/// The two halves of a piece in its first parameter, or else its second (de Casteljau at one
/// half), each with the error of one split level, as [`Piece::quarters`] charges it.
fn halves(piece: &Piece, along_u: bool) -> [Piece; 2] {
    let largest = piece
        .h
        .iter()
        .map(Bernstein2::max_abs_coefficient)
        .fold(0.0_f64, f64::max);
    let [x, y, z, w] = &piece.h;
    let (du, dv) = w.degrees();
    let err = piece.err + gamma(2 * (du + dv) + 4) * (largest + piece.err);
    let split = |p: &Bernstein2| {
        if along_u {
            p.split_u(0.5)
        } else {
            p.split_v(0.5)
        }
    };
    let ((xl, xr), (yl, yr), (zl, zr), (wl, wr)) = (split(x), split(y), split(z), split(w));
    let [u0, u1, v0, v1] = piece.uv;
    let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
    let [first, second] = if along_u {
        [[u0, um, v0, v1], [um, u1, v0, v1]]
    } else {
        [[u0, u1, v0, vm], [u0, u1, vm, v1]]
    };
    let half = |h: [Bernstein2; 4], uv: [f64; 4]| Piece {
        h,
        err,
        lower: 0.0,
        depth: piece.depth + 1,
        uv,
    };
    [
        half([xl, yl, zl, wl], first),
        half([xr, yr, zr, wr], second),
    ]
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };

    /// A quarter of the tube about the x axis from `x = 0` to `x = 1`, over `u` in [0, 1]
    /// along x and `v` in [0, 1] from `(x, 0, rho)` to `(x, rho, 0)`, whose distance from the
    /// axis is `rho(u) = r0 + bump u (u - 1/2) (u - 1)`, in exact rational form: on balls of
    /// radius `r0` along the axis at `u = 0`, `1/2` and `1`, off them in between, most
    /// (`bump / (12 sqrt 3)`) at `u = 1/2 -+ 1/(2 sqrt 3)`.
    pub(in crate::blend) fn bulged_tube(r0: f64, bump: f64) -> Surface {
        // u (u - 1/2) (u - 1) in cubic Bernstein form: 0, 1/6, -1/6, 0
        let rho = [r0, r0 + bump / 6.0, r0 - bump / 6.0, r0];
        let xs = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let mut points = Vec::new();
        let mut weights = Vec::new();
        for (x, r) in xs.into_iter().zip(rho) {
            for (p, w) in [
                (Point3::new(x, 0.0, r), 1.0),
                (Point3::new(x, r, r), core::f64::consts::FRAC_1_SQRT_2),
                (Point3::new(x, r, 0.0), 1.0),
            ] {
                points.push(p);
                weights.push(w);
            }
        }
        Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 3,
                v_degree: 2,
                control_points: &points,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[4, 4],
                v_multiplicities: &[3, 3],
                u_knots: &[0.0, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: Some(&weights),
                uv_domain: None,
            })
            .unwrap(),
        )
    }

    #[test]
    fn radius_fit_checks_between_sections_and_at_spine_knots() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::surface::SurfaceKind;
        let spine = Curve::new(
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(0.8, 0.0, 0.0, NOW),
                CPoint::new(0.9999999999, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, 0.0, NOW),
            ],
            1,
            vec![0.0, 0.0, 0.8, 0.9999999999, 1.0, 1.0],
        )
        .unwrap();
        let spine = BSplineCurve::from_gw_nurb(3, &spine);
        let k = Kernel::default();
        // A cubic bulge vanishes at both ends and at the midpoint.
        let exact = bulged_tube(0.5, 0.0);
        let wrong = bulged_tube(0.5, 0.004);
        for (surface, inside) in [(exact, true), (wrong, false)] {
            let SurfaceKind::BSpline(surface) = surface.kind() else {
                panic!("the tube has a B-spline net");
            };
            assert_eq!(
                round_within_radius(&k, surface, &spine, 0.5, 4e-5).unwrap(),
                inside
            );
        }
    }

    fn ball(x: f64, r: f64) -> Ball {
        Ball {
            c: Point3::new(x, 0.0, 0.0),
            r,
            at: x,
        }
    }

    /// The family through balls of radius `r(x)` at `xs`, about the span `[0, 1]`.
    fn family(xs: &[f64], r: impl Fn(f64) -> f64) -> BallFamily {
        let nodes: Vec<Ball> = xs.iter().map(|&x| ball(x, r(x))).collect();
        BallFamily::through(&nodes, 0.5, [0.0, 1.0]).unwrap()
    }

    fn bound_of(skin: &Surface, family: &BallFamily, tol: f64) -> f64 {
        let k = &Kernel::default();
        span_bound(
            k,
            &BezierPatches::of(k, skin).unwrap(),
            family,
            [0.0, 1.0],
            [0.0, 1.0],
            tol,
            &Binomials::new(),
            &mut SpanProofs::new(),
        )
        .unwrap()
    }

    /// A proof kept from an earlier round is the bound the span proves afresh, to the bit,
    /// and is taken only for the same skin, family and tolerance: another tube, other balls or
    /// another tolerance are proved again (and keep their own bounds).
    #[test]
    fn a_kept_proof_is_the_fresh_bound_of_the_same_span() {
        fn bound(skin: &Surface, family: &BallFamily, tol: f64, proved: &mut SpanProofs) -> f64 {
            let k = &Kernel::default();
            span_bound(
                k,
                &BezierPatches::of(k, skin).unwrap(),
                family,
                [0.0, 1.0],
                [0.0, 1.0],
                tol,
                &Binomials::new(),
                proved,
            )
            .unwrap()
        }
        let r0 = 2.0;
        let mut proved = SpanProofs::new();
        let cases = [
            (
                bulged_tube(r0 + 1e-3, 0.0),
                family(&[0.0, 0.5, 1.0], |_| r0),
                4e-5,
            ),
            (
                bulged_tube(r0 + 2e-3, 0.0),
                family(&[0.0, 0.5, 1.0], |_| r0),
                4e-5,
            ),
            (
                bulged_tube(r0 + 1e-3, 0.0),
                family(&[0.0, 0.5, 1.0], |x| r0 + 1e-3 * x),
                4e-5,
            ),
            (
                bulged_tube(r0 + 1e-3, 0.0),
                family(&[0.0, 0.5, 1.0], |_| r0),
                1e-2,
            ),
        ];
        let first: Vec<f64> = cases
            .iter()
            .map(|(s, f, t)| bound(s, f, *t, &mut proved))
            .collect();
        assert_eq!(proved.len(), cases.len());
        let again: Vec<f64> = cases
            .iter()
            .map(|(s, f, t)| bound(s, f, *t, &mut proved))
            .collect();
        assert_eq!(proved.len(), cases.len());
        for ((s, f, t), (a, b)) in cases.iter().zip(first.iter().zip(&again)) {
            assert_eq!(a.to_bits(), b.to_bits());
            assert_eq!(a.to_bits(), bound_of(s, f, *t).to_bits());
        }
    }

    /// A tube of radius `r0 + delta` about balls of radius `r0` is `delta` outside their
    /// envelope everywhere (closed form); one of `r0 - delta`, `delta` inside. The bound
    /// holds and is tight.
    #[test]
    fn the_bound_of_a_tube_off_its_balls_is_its_offset() {
        let r0 = 2.0;
        let family = family(&[0.0, 0.5, 1.0], |_| r0);
        for delta in [3e-5, -3e-5, 1e-3, -1e-3] {
            let skin = bulged_tube(r0 + delta, 0.0);
            let b = bound_of(&skin, &family, 4e-5);
            assert!(b >= delta.abs(), "{delta}: {b}");
            assert!(b <= delta.abs() * (1.0 + 1e-6) + 1e-12, "{delta}: {b}");
        }
        // on its balls: only rounding
        let b = bound_of(&bulged_tube(r0, 0.0), &family, 4e-5);
        assert!(b < 1e-12, "{b}");
    }

    /// A tube bulged between the three balls it passes through: the bound holds over the
    /// whole span against the closed form `|rho(u) - r0|` (largest `bump / (12 sqrt 3)`),
    /// and is tight enough to tell a bulge under the tolerance from one over it.
    #[test]
    fn the_bound_of_a_bulge_between_the_balls_covers_its_peak() {
        let r0 = 2.0;
        let family = family(&[-0.25, 0.0, 0.5, 1.0, 1.25], |_| r0);
        let peak = |bump: f64| bump.abs() / (12.0 * 3.0_f64.sqrt());
        for bump in [1e-4, -1e-4, 2e-3, 0.1] {
            let b = bound_of(&bulged_tube(r0, bump), &family, 4e-5);
            assert!(b >= peak(bump), "{bump}: {b} < {}", peak(bump));
            // (pieces are cut only while over the tolerance)
            assert!(
                b <= (1.5 * peak(bump)).max(4e-5),
                "{bump}: {b} vs {}",
                peak(bump)
            );
        }
    }

    /// Close to the tolerance the bound still tells the two sides apart: a bulge a tenth under it
    /// is proved, one a quarter over it is not, and its bound tells about how far off it is.
    #[test]
    fn a_bulge_beside_the_tolerance_is_proved_only_under_it() {
        let (r0, tol) = (2.0, 4e-5);
        let family = family(&[-0.25, 0.0, 0.5, 1.0, 1.25], |_| r0);
        let bump = |peak: f64| peak * 12.0 * 3.0_f64.sqrt();
        for side in [1.0, -1.0] {
            let under = bound_of(&bulged_tube(r0, side * bump(0.9 * tol)), &family, tol);
            assert!((0.9 * tol..=tol).contains(&under), "{side}: {under}");
            let over = bound_of(&bulged_tube(r0, side * bump(1.25 * tol)), &family, tol);
            assert!(
                over >= 1.25 * tol && over <= SEEN_ENOUGH * 1.25 * tol,
                "{side}: {over}"
            );
        }
    }

    /// Balls whose radius outruns their centres (`|r'| >= |c'|`) have no envelope: the
    /// family's second derivative is not positive, and nothing is proved.
    #[test]
    fn nesting_balls_prove_nothing() {
        let family = family(&[0.0, 0.5, 1.0], |x| 1.0 + 2.0 * x);
        assert_eq!(
            bound_of(&bulged_tube(2.0, 0.0), &family, 4e-5),
            f64::INFINITY
        );
    }

    /// A side that is NaN proves nothing: the piece's bound is infinite, not the other
    /// side's alone (`f64::max` drops a NaN).
    #[test]
    fn a_side_that_is_nan_leaves_the_piece_unproved() {
        assert_eq!(combine(-1e-6, f64::NAN), f64::INFINITY);
        assert_eq!(combine(f64::NAN, 1e-6), f64::INFINITY);
        assert_eq!(combine(f64::NEG_INFINITY, 0.0), f64::INFINITY);
        let b = combine(-1e-6, 2e-6);
        assert!((2e-6..=2e-6 * (1.0 + 1e-12)).contains(&b), "{b}");
    }

    /// A coefficient that is not finite proves nothing: no range (`min`/`max` would drop a
    /// NaN quotient and range the others alone).
    #[test]
    fn a_quotient_with_a_coefficient_that_is_not_finite_has_no_range() {
        let bi = &Binomials::new();
        let poly = |c: Vec<f64>| Poly {
            p: Bernstein2::new(1, 0, c).unwrap(),
            e: 0.0,
        };
        let ones = poly(vec![1.0, 1.0]);
        assert!(quotient_range(&poly(vec![1.0, 2.0]), &ones, bi)
            .unwrap()
            .is_some());
        for bad in [f64::NAN, f64::INFINITY] {
            assert!(quotient_range(&poly(vec![1.0, bad]), &ones, bi)
                .unwrap()
                .is_none());
        }
    }

    #[test]
    fn a_family_needs_three_finite_balls_in_increasing_parameter_over_its_span() {
        let through = |nodes: &[Ball]| BallFamily::through(nodes, 0.5, [0.0, 1.0]);
        assert!(through(&[ball(0.0, 1.0), ball(0.5, 1.0), ball(1.0, 1.0)]).is_some());
        assert!(through(&[ball(0.0, 1.0), ball(1.0, 1.0), ball(0.5, 1.0)]).is_none());
        assert!(through(&[ball(0.0, 1.0), ball(0.5, f64::NAN), ball(1.0, 1.0)]).is_none());
        assert!(through(&[ball(0.0, 1.0), ball(0.5, 1.0)]).is_none());
        assert!(through(&[ball(0.0, 1.0), ball(0.5, 1.0), ball(0.9, 1.0)]).is_none());
    }
}
