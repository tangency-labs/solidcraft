//! Distance bounds of a NURBS curve from a B-spline net by Bernstein coefficients: the
//! convex-hull half of [`super::curve_on_surfaces`].
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`on_flat`]   | none     |
//! | [`along`]     | none     |
//!
//! The bound of the module above encloses `C''` and the net's second partials apart, each
//! over a whole segment. Where they cancel it does not see it, or only to the width of the
//! boxes: a circle on a flat face bends away from its chord in the face, and one on a
//! cylinder's net is on it at every parameter, but both took thousands of segments (the more
//! the larger the part), or ran out of them. Both bounds here read the difference itself.
//!
//! **A flat net** ([`on_flat`]). A net of degree 1 by 1 with one span and unit weights is
//! `S(s, t) = P00 + s E1 + t E2 + s t W` for `s`, `t` in `[0, 1]`, `E1 = P10 - P00`,
//! `E2 = P01 - P00`, `W = P11 - P10 - P01 + P00`. So a point is at most `|W|` farther from
//! the face than from the parallelogram `P00 + s E1 + t E2`. The parallelogram is convex, so
//! the distance from it is a convex function, and over a piece of the curve it is at most
//! the largest at the piece's Bézier control points (their hull holds the piece, its weights
//! being positive). A control point's distance is at most that from any point of the
//! parallelogram: the one at the clamped solution of the Gram system is taken. A piece whose
//! control points lie too far out, past the face's border, is halved.
//!
//! **Along a line of the net's parameters** ([`along`]). Let `w(t)` run straight from `wa` to
//! `wb` over the segment, inside one polynomial piece of the net, and `C = X / c`, `S(w) = Y / s`
//! in homogeneous form. Then `C - S(w) = (X s - Y c) / (c s)`, whose numerator and
//! denominators are polynomials in `t`. A Bernstein polynomial lies between its coefficients,
//! so on the segment `|C - S(w)| <= max |(X s - Y c)_m| / (min c_i min s_k)`. `Y` and `s` along
//! the line are the diagonal of the net's piece cut to the box of `wa` and `wb`: with `b_ij` its
//! Bézier net, their coefficients are `sum_(i + j = k) binom(p, i) binom(q, j) b_ij /
//! binom(p + q, k)`.
//!
//! Every coefficient is computed in rounded interval arithmetic, by de Boor's levels (the
//! blossom), about a point near the segment. Both bounds hold for the net as stored, as the
//! module's.
//!
//! Deviations: none (no upstream counterpart). Offsets of nets are not taken here. No
//! recursion: an explicit stack, at most [`super::MAX_DEPTH`] halvings of each knot span.

use super::{add, charge, norm_up, scale, sub, IV3, MAX_DEPTH, OP};
use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;

/// A homogeneous point, enclosed: `(x w, y w, z w)` and `w`.
#[derive(Clone, Copy)]
struct H {
    x: IV3,
    w: Ivl,
}

/// The homogeneous control point stored at `at`, moved by `-o` (`(P - o) w`).
fn control(pw: &[f64], at: usize, o: [f64; 3]) -> Option<H> {
    let &[x, y, z, w] = pw.get(at..at.checked_add(4)?)? else {
        return None;
    };
    let moved = |c: f64, o: f64| Ivl::from(c) - Ivl::from(o) * Ivl::from(w);
    let [ox, oy, oz] = o;
    (w > 0.0 && x.is_finite() && y.is_finite() && z.is_finite()).then(|| H {
        x: V3 {
            x: moved(x, ox),
            y: moved(y, oy),
            z: moved(z, oz),
        },
        w: Ivl::from(w),
    })
}

/// The index `k` of the knot span `[u_k, u_(k+1)]`, of some length and inside the domain
/// `[u_p, u_n]`, that holds `[lo, hi]`.
fn span_holding(u: &[f64], p: usize, n: usize, lo: f64, hi: f64) -> Option<usize> {
    (p..n).find(|&k| {
        matches!((u.get(k), u.get(k + 1)), (Some(&a), Some(&b)) if a < b && a <= lo && hi <= b)
    })
}

/// The Bézier control points on `[a, b]` of the span `k` of a spline of degree `p` over the
/// knots `u`, from its `p + 1` control points there (`d[i]` is control point `k - p + i`):
/// the `i`-th is the blossom at `p - i` times `a` and `i` times `b`.
fn cut(u: &[f64], k: usize, d: &[H], a: f64, b: f64) -> Option<Vec<H>> {
    let p = d.len().checked_sub(1)?;
    (0..=p)
        .map(|i| {
            let mut e = d.to_vec();
            for r in 1..=p {
                let x = Ivl::from(if r <= p - i { a } else { b });
                for j in (r..=p).rev() {
                    let lo = Ivl::from(*u.get((k + j).checked_sub(p)?)?);
                    let hi = Ivl::from(*u.get(k + 1 + j - r)?);
                    let len = hi - lo;
                    let (f, g) = ((hi - x) / len, (x - lo) / len);
                    let (c0, c1) = (*e.get(j - 1)?, *e.get(j)?);
                    *e.get_mut(j)? = H {
                        x: add(scale(c0.x, f), scale(c1.x, g)),
                        w: c0.w * f + c1.w * g,
                    };
                }
            }
            e.last().copied()
        })
        .collect()
}

/// `binom(n, k)`, exact for the degrees of a spline.
fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * ((n - i) as f64) / ((i + 1) as f64))
}

/// The curve's piece on `[a, b]` about `o`, as its Bézier control points; `None` where
/// `[a, b]` is not inside one knot span.
fn curve_piece(cn: &NurbsCurve, a: f64, b: f64, o: [f64; 3]) -> Option<Vec<H>> {
    let k = span_holding(&cn.u, cn.p, cn.n, a, b)?;
    let d: Option<Vec<H>> = (k - cn.p..=k).map(|i| control(&cn.pw, 4 * i, o)).collect();
    cut(&cn.u, k, &d?, a, b)
}

/// An upper bound of `|C(t) - S(w(t))|` for every `t` in `[a, b]`, `w` straight from `wa` to
/// `wb` (module docs); `None` where the curve's piece or the net's is not one polynomial, or
/// a weight is not proved positive.
pub(super) fn along(
    cn: &NurbsCurve,
    net: &Nurbs,
    a: f64,
    b: f64,
    wa: Point2,
    wb: Point2,
) -> Option<f64> {
    let (p, q) = (net.p, net.q);
    let ku = span_holding(&net.u, p, net.nu, wa.x.min(wb.x), wa.x.max(wb.x))?;
    let kv = span_holding(&net.v, q, net.nv, wa.y.min(wb.y), wa.y.max(wb.y))?;
    // a control point of the curve there: near the segment, on the scale of the pieces
    let kc = span_holding(&cn.u, cn.p, cn.n, a, b)?;
    let &[x, y, z, w] = cn.pw.get(4 * kc..4 * kc + 4)? else {
        return None;
    };
    let o = [x / w, y / w, z / w];
    let c = curve_piece(cn, a, b, o)?;
    // the net's piece cut to the box: along v in each row, then along u
    let rows: Option<Vec<Vec<H>>> = (ku - p..=ku)
        .map(|i| {
            let row: Option<Vec<H>> = (kv - q..=kv)
                .map(|j| control(&net.pw, 4 * (i * net.nv + j), o))
                .collect();
            cut(&net.v, kv, &row?, wa.y, wb.y)
        })
        .collect();
    let rows = rows?;
    let zero = H {
        x: scale(c.first()?.x, Ivl::from(0.0)),
        w: Ivl::from(0.0),
    };
    let mut s = vec![zero; p + q + 1];
    for j in 0..=q {
        let col: Option<Vec<H>> = rows.iter().map(|r| r.get(j).copied()).collect();
        for (i, h) in cut(&net.u, ku, &col?, wa.x, wb.x)?.iter().enumerate() {
            let part =
                Ivl::from(binomial(p, i) * binomial(q, j)) / Ivl::from(binomial(p + q, i + j));
            let slot = s.get_mut(i + j)?;
            *slot = H {
                x: add(slot.x, scale(h.x, part)),
                w: slot.w + h.w * part,
            };
        }
    }
    let least = |hs: &[H]| hs.iter().fold(f64::INFINITY, |m, h| m.min(h.w.lo));
    let below = round_down(least(&c) * least(&s));
    if !(least(&c) > 0.0 && least(&s) > 0.0 && below > 0.0) {
        return None;
    }
    let (m, n) = (cn.p, p + q);
    let mut most: f64 = 0.0;
    for r in 0..=m + n {
        let mut sum = zero.x;
        for (i, hc) in c.iter().enumerate().take(r + 1) {
            let Some(hs) = s.get(r - i) else { continue };
            let part =
                Ivl::from(binomial(m, i) * binomial(n, r - i)) / Ivl::from(binomial(m + n, r));
            let off = sub(scale(hc.x, hs.w), scale(hs.x, hc.w));
            sum = add(sum, scale(off, part));
        }
        let size = norm_up(sum);
        if !size.is_finite() {
            return None;
        }
        most = most.max(size);
    }
    let gap = round_up(most / below);
    gap.is_finite().then_some(gap)
}

/// A net's face as a parallelogram and how far the net leaves it (module docs).
struct Flat {
    o: [f64; 3],
    /// `P10 - P00` and `P01 - P00`, enclosed.
    e: [IV3; 2],
    /// An upper bound of `|P11 - P10 - P01 + P00|`.
    twist: f64,
}

impl Flat {
    fn of(net: &Nurbs) -> Option<Self> {
        if !(net.p == 1 && net.q == 1 && net.nu == 2 && net.nv == 2) {
            return None;
        }
        let &[x, y, z, _] = net.pw.get(..4)? else {
            return None;
        };
        let o = [x, y, z];
        if net.pw.chunks_exact(4).any(|c| c.last() != Some(&1.0)) {
            return None;
        }
        // (u-major: P00, P01, P10, P11)
        let at = |i: usize| control(&net.pw, 4 * i, o).map(|h| h.x);
        let (p01, p10, p11) = (at(1)?, at(2)?, at(3)?);
        let twist = norm_up(sub(p11, add(p10, p01)));
        twist.is_finite().then_some(Self {
            o,
            e: [p10, p01],
            twist,
        })
    }

    /// An upper bound of the distance of `h` (about `o`) from the parallelogram.
    fn distance(&self, h: &H) -> Option<f64> {
        if h.w.lo.is_nan() || h.w.lo <= 0.0 {
            return None;
        }
        let x = V3 {
            x: h.x.x / h.w,
            y: h.x.y / h.w,
            z: h.x.z / h.w,
        };
        let dot =
            |a: IV3, b: IV3| a.x.mid() * b.x.mid() + a.y.mid() * b.y.mid() + a.z.mid() * b.z.mid();
        // any `s`, `t` in [0, 1] give a bound: these are the foot's, clamped
        let [e1, e2] = self.e;
        let (aa, ab, bb) = (dot(e1, e1), dot(e1, e2), dot(e2, e2));
        let (xa, xb) = (dot(x, e1), dot(x, e2));
        let det = aa * bb - ab * ab;
        let s = ((xa * bb - xb * ab) / det).max(0.0).min(1.0);
        let t = ((xb * aa - xa * ab) / det).max(0.0).min(1.0);
        let foot = add(scale(e1, Ivl::from(s)), scale(e2, Ivl::from(t)));
        let d = norm_up(sub(x, foot));
        d.is_finite().then_some(d)
    }
}

/// Whether the curve over `interval` is proved within `tol` of the flat net `net` (module
/// docs), within the segment `budget`. `false` where it is not proved, or `net` is not flat.
///
/// # Errors
///
/// [`SolidError::Cancelled`](crate::error::SolidError::Cancelled) when the kernel's cancel
/// token fires (polled once per piece).
pub(super) fn on_flat(
    k: &Kernel,
    cn: &NurbsCurve,
    net: &Nurbs,
    interval: Extent1d,
    tol: f64,
    budget: &mut usize,
) -> Result<bool> {
    let Some(flat) = Flat::of(net) else {
        return Ok(false);
    };
    let inner = round_down(tol - flat.twist);
    if inner.is_nan() || inner <= 0.0 {
        return Ok(false);
    }
    let mut stack: Vec<(f64, f64, u32)> = super::knot_spans(cn, interval)
        .windows(2)
        .filter_map(|w| <&[f64; 2]>::try_from(w).ok())
        .map(|&[a, b]| (a, b, 0))
        .collect();
    while let Some((a, b, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        if !charge(budget) {
            return Ok(false);
        }
        let Some(piece) = curve_piece(cn, a, b, flat.o) else {
            return Ok(false);
        };
        let far = |h: &H| flat.distance(h).is_none_or(|d| d > inner);
        // the piece's ends are points of the curve: one too far is not cured by halving
        if piece.first().is_none_or(far) || piece.last().is_none_or(far) {
            return Ok(false);
        }
        if !piece.iter().any(far) {
            continue;
        }
        let m = 0.5 * (a + b);
        if depth >= MAX_DEPTH || !(a < m && m < b) {
            return Ok(false);
        }
        stack.push((m, b, depth + 1));
        stack.push((a, m, depth + 1));
    }
    Ok(true)
}
