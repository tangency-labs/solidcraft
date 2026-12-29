//! The maths of a profile's rational Bézier piece ([`Seg2::Rational`]): a knot span of a
//! weighted control spline of any degree, carried as its control points and weights.
//!
//! Every operation works on the homogeneous control points `(w·x, w·y, w)`: the curve is the
//! polynomial Bézier through them divided by its last coordinate, so de Casteljau's steps,
//! reversal and splitting are exact on them as they are on a polynomial Bézier, and an affine
//! map of the plane maps the control points and keeps the weights.

use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Seg2, Vec2};

use crate::prelude::*;
use crate::profile::binom;

/// The highest derivative order [`derivatives`] gives (the shared limit of the profile maths).
const MAX_ORDER: usize = MAX_BEZIER_DEGREE + 1;

/// A homogeneous control point: `(w·x, w·y, w)`.
pub type Homogeneous = [f64; 3];

/// The degree a piece of degree `n` uses, held to 1…[`MAX_BEZIER_DEGREE`].
fn degree(n: u8) -> usize {
    usize::from(n).clamp(1, MAX_BEZIER_DEGREE)
}

/// The homogeneous control points of the piece of degree `n` over `p` with weights `w`.
pub fn homogeneous(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
) -> Vec<Homogeneous> {
    p.iter()
        .zip(w)
        .take(degree(n) + 1)
        .map(|(q, k)| [q.x * k, q.y * k, *k])
        .collect()
}

/// The piece whose homogeneous control points are `h` (2 to [`MAX_BEZIER_CTRL`] of them, each of
/// positive weight): its degree, plane control points and weights. `None` otherwise.
pub fn from_homogeneous(h: &[Homogeneous]) -> Option<Seg2> {
    let n = u8::try_from(h.len().checked_sub(1)?).ok()?;
    if !(1..=MAX_BEZIER_DEGREE).contains(&usize::from(n)) {
        return None;
    }
    let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
    let mut w = [0.0; MAX_BEZIER_CTRL];
    for ((slot, weight), [x, y, k]) in p.iter_mut().zip(w.iter_mut()).zip(h) {
        if !(*k > 0.0 && k.is_finite()) {
            return None;
        }
        *slot = Vec2::new(x / k, y / k);
        *weight = *k;
    }
    Some(Seg2::Rational { n, p, w })
}

fn lerp(a: Homogeneous, b: Homogeneous, t: f64) -> Homogeneous {
    let u = 1.0 - t;
    [
        a[0] * u + b[0] * t,
        a[1] * u + b[1] * t,
        a[2] * u + b[2] * t,
    ]
}

/// De Casteljau on homogeneous control points at `t`: the homogeneous point and the control
/// points of the parts before and after it (each of the same degree).
pub fn casteljau(h: &[Homogeneous], t: f64) -> (Homogeneous, Vec<Homogeneous>, Vec<Homogeneous>) {
    let mut row = h.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    while let Some(first) = row.first().copied() {
        left.push(first);
        right.extend(row.last().copied());
        if row.len() == 1 {
            break;
        }
        row = row
            .windows(2)
            .map(|x| {
                if let [a, b] = x {
                    lerp(*a, *b, t)
                } else {
                    [0.0; 3]
                }
            })
            .collect();
    }
    right.reverse();
    (left.last().copied().unwrap_or([0.0; 3]), left, right)
}

/// The plane point of homogeneous `q`.
fn project(q: Homogeneous) -> Vec2 {
    Vec2::new(q[0] / q[2], q[1] / q[2])
}

/// The point of the piece at `t` (0…1).
pub fn point_at(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL], t: f64) -> Vec2 {
    project(casteljau(&homogeneous(n, p, w), t).0)
}

/// The piece split at `t`: its parts before and after, each a rational piece of the same degree.
/// `None` where a part's weights are not positive and finite (a `t` outside 0…1 can do that).
pub fn split_at(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
    t: f64,
) -> Option<(Seg2, Seg2)> {
    let (_, left, right) = casteljau(&homogeneous(n, p, w), t);
    Some((from_homogeneous(&left)?, from_homogeneous(&right)?))
}

/// The part of rational piece `s` between its parameters `from` and `to` (0 ≤ `from` < `to` ≤ 1), read
/// off `s` itself: control `i` of `n` is the blossom of the homogeneous controls at `from` taken
/// `n − i` times and `to` taken `i` times. A part of a part would take a parameter divided by what is
/// left of the piece, which rounds to 1 for two cuts within the last 1e-15 or so, where weights far
/// apart can still hold much of the curve. Parts that share a parameter meet to the bit. `None` for
/// a piece that is not rational, or where a part's weights are not positive and finite.
pub fn between(s: &Seg2, from: f64, to: f64) -> Option<Seg2> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    let (h, k) = (homogeneous(n, p, w), degree(n));
    let blossom = |i: usize| {
        (0..k)
            .fold(h.clone(), |row, step| {
                let t = if step < k - i { from } else { to };
                row.iter()
                    .zip(row.iter().skip(1))
                    .map(|(a, b)| lerp(*a, *b, t))
                    .collect()
            })
            .first()
            .copied()
    };
    from_homogeneous(&(0..=k).map(blossom).collect::<Option<Vec<_>>>()?)
}

/// The piece the other way round: the control points and the weights reversed.
pub fn reversed(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL]) -> Seg2 {
    let (mut p, mut w) = (*p, *w);
    let k = degree(n);
    if let Some(r) = p.get_mut(..=k) {
        r.reverse();
    }
    if let Some(r) = w.get_mut(..=k) {
        r.reverse();
    }
    Seg2::Rational { n, p, w }
}

/// The first `order` derivatives of the piece at `t`, from the homogeneous curve `A(t) / k(t)`:
/// the derivatives of `A` and `k` are Bézier curves of their control differences, and the
/// quotient rule in its product form, `A⁽ʲ⁾ = Σᵢ C(j, i) k⁽ⁱ⁾ x⁽ʲ⁻ⁱ⁾`, gives `x⁽ʲ⁾` from the lower
/// ones. `None` for a weight sum at `t` that is not positive or a result that is not finite.
pub fn derivatives(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
    t: f64,
    order: usize,
) -> Option<Vec<Vec2>> {
    if !t.is_finite() || order > MAX_ORDER {
        return None;
    }
    // hd[j] = the j-th derivative of the homogeneous curve at t (zero past the degree), the
    // controls taken about the end nearer t: a move leaves every derivative from the first on
    // as it is, and coordinates far from that end would cancel in the differences where the
    // weights lie far apart (#34064).
    let end = if t < 0.5 { 0 } else { degree(n) };
    let anchor = p.get(end).copied().unwrap_or(Vec2::ZERO);
    let mut c = homogeneous(n, &p.map(|q| q - anchor), w);
    let mut hd = Vec::new();
    for _ in 0..=order {
        if c.is_empty() {
            hd.push([0.0; 3]);
            continue;
        }
        hd.push(casteljau(&c, t).0);
        let m = (c.len() - 1) as f64;
        c = c
            .windows(2)
            .map(|x| {
                if let [a, b] = x {
                    [(b[0] - a[0]) * m, (b[1] - a[1]) * m, (b[2] - a[2]) * m]
                } else {
                    [0.0; 3]
                }
            })
            .collect();
    }
    let den = hd.first()?[2];
    if !(den > 0.0 && den.is_finite()) {
        return None;
    }
    let mut x: Vec<Vec2> = vec![Vec2::new(hd.first()?[0] / den, hd.first()?[1] / den)];
    for j in 1..=order {
        let a = hd.get(j)?;
        let mut v = Vec2::new(a[0], a[1]);
        for (i, xv) in (1..=j).zip(x.iter().rev()) {
            v -= *xv * (hd.get(i)?[2] * binom(j, i));
        }
        x.push(v / den);
    }
    x.remove(0);
    x.iter().all(|q| q.is_finite()).then_some(x)
}

/// How many chords (fractional) keep a polyline of the piece within `tol` of it: a chord over
/// `1/k` of the parameter strays at most an eighth of the second derivative's bound over `k²`,
/// that bound from [`derivative_bounds`].
pub fn chords(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL], tol: f64) -> f64 {
    let k = degree(n);
    let (pts, weights) = (p.get(..=k).unwrap_or(p), w.get(..=k).unwrap_or(w));
    match derivative_bounds(pts, weights) {
        Some([_, d2, ..]) => (d2 / (8.0 * tol)).sqrt(),
        None => f64::INFINITY,
    }
}

/// The most a piece's chords ([`chord_points`]) stray from it, for a piece of size `size`: a
/// hundredth of a millimetre, but at most a thousandth of the size and at least a ten-thousandth.
fn chord_tolerance(size: f64) -> f64 {
    (size * 1e-3).min((size * 1e-4).max(0.01))
}

/// The chords [`even_chord_points`] gives a piece, as many as a sketch curve drawn in chords has a
/// knot span, and the fewest [`chord_points`] gives one that turns at all.
const EVEN_CHORDS: usize = 24;

/// The corners of the chords a rational piece is drafted or offset as, its own ends included, or
/// `None` for any other segment. No chord strays from the piece by more than a hundredth of a
/// millimetre (a thousandth of the piece's size under 10 mm, a ten-thousandth of it over 100 mm):
/// the polyline's own bound ([`chords`]) at ten elevenths of that, and a corner nearer the one
/// before it than the last eleventh is left out, which moves the polyline by no more. Weights far
/// apart crowd corners together, and a wall too short to see builds badly.
///
/// The size is that of the control points' box, which holds the piece. The bound is not met only
/// where it asks for more than the 4096 chords a polyline has.
pub fn chord_points(s: &Seg2) -> Option<Vec<Vec2>> {
    let Seg2::Rational { .. } = s else {
        return None;
    };
    let (low, high) = crate::sketch::seg_hull(s)?;
    let bound = chord_tolerance((high - low).len());
    let (mut tol, near) = (bound * (10.0 / 11.0), bound / 11.0);
    let mut points = crate::sketch::seg_polyline(s, tol);
    // A nearly straight piece meets the bound with a chord or two. Each round halves the steps; a
    // straight one never asks for more, and stays as it is.
    for _ in 0..16 {
        if points.len() > EVEN_CHORDS {
            break;
        }
        tol *= 0.25;
        points = crate::sketch::seg_polyline(s, tol);
    }
    apart(points, near)
}

/// The corners of a rational piece's chords as a sketch curve drawn in chords has them: 24 even
/// steps of its parameter, however far they stray. What a wall is built from where neither the
/// curve nor its finer chords ([`chord_points`]) build one. `None` for any other segment.
pub fn even_chord_points(s: &Seg2) -> Option<Vec<Vec2>> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    let inner = (1..EVEN_CHORDS).map(|i| point_at(n, p, w, i as f64 / EVEN_CHORDS as f64));
    let last = p.get(degree(n)).copied();
    let points = p.first().copied().into_iter().chain(inner).chain(last);
    apart(points.collect(), 1e-9)
}

/// `points` without those within `near` of the one kept before them, the first and last kept.
fn apart(mut points: Vec<Vec2>, near: f64) -> Option<Vec<Vec2>> {
    let last = points.pop()?;
    let mut out: Vec<Vec2> = Vec::with_capacity(points.len() + 1);
    for q in points {
        if out.last().is_none_or(|p| p.dist(q) > near) {
            out.push(q);
        }
    }
    while out.len() > 1 && out.last().is_some_and(|p| p.dist(last) <= near) {
        out.pop();
    }
    out.push(last);
    Some(out)
}

/// Bounds on the size of the derivatives 1 to 4 of the polynomial Bézier over `p` on `[0, 1]`:
/// the `j`-th derivative is `n!/(n − j)!` times the Bézier of the `j`-th differences, which lies
/// in their hull.
pub fn polynomial_bounds(p: &[Vec2]) -> [f64; 4] {
    let mut out = [0.0; 4];
    let mut diffs: Vec<Vec2> = p.to_vec();
    let mut factor = 1.0;
    for slot in &mut out {
        let degree = diffs.len().saturating_sub(1);
        if degree == 0 {
            break;
        }
        factor *= degree as f64;
        diffs = diffs
            .windows(2)
            .map(|x| if let [a, b] = x { *b - *a } else { Vec2::ZERO })
            .collect();
        *slot = factor * diffs.iter().map(|d| d.len()).fold(0.0, f64::max);
    }
    out
}

/// Bounds on the size of the derivatives 1 to 4 on `[0, 1]` of the rational Bézier over `p`
/// with weights `w`: about `a = p_0`, `(C − a) d = N` with `N = Σ w_i (p_i − a) B_i` and `d =
/// Σ w_i B_i`, so Leibniz's rule gives `C^(k) d = N^(k) − Σ_(j=1..k) C(k, j) d^(j) C^(k−j)`;
/// `|C − a|` is at most the farthest control from `a` (positive weights keep the curve in their
/// hull), the polynomials' derivatives are bounded by [`polynomial_bounds`], and `d` is at least
/// the least weight (a convex combination of them). `None` for a weight that is not positive and
/// finite (NaN too) or lengths that differ.
pub fn derivative_bounds(p: &[Vec2], w: &[f64]) -> Option<[f64; 4]> {
    let a = *p.first()?;
    if p.len() != w.len() || !w.iter().all(|k| *k > 0.0 && k.is_finite()) {
        return None;
    }
    let dmin = w.iter().copied().fold(f64::INFINITY, f64::min);
    let num: Vec<Vec2> = p.iter().zip(w).map(|(q, k)| (*q - a) * *k).collect();
    let den: Vec<Vec2> = w.iter().map(|k| Vec2::new(*k, 0.0)).collect();
    let (nb, db) = (polynomial_bounds(&num), polynomial_bounds(&den));
    let mut c = [
        p.iter().map(|q| (*q - a).len()).fold(0.0, f64::max),
        0.0,
        0.0,
        0.0,
        0.0,
    ];
    for k in 1..=4usize {
        let mut s = nb.get(k - 1).copied().unwrap_or(0.0);
        for j in 1..=k {
            s += binom(k, j)
                * db.get(j - 1).copied().unwrap_or(0.0)
                * c.get(k - j).copied().unwrap_or(0.0);
        }
        if let Some(slot) = c.get_mut(k) {
            *slot = s / dmin;
        }
    }
    let [_, b1, b2, b3, b4] = c;
    [b1, b2, b3, b4]
        .iter()
        .all(|x| x.is_finite())
        .then_some([b1, b2, b3, b4])
}

/// The rational Bézier over `p` with weights `w` raised to `degree` (at least its own), the curve
/// and its parameter unchanged: on the homogeneous points `H_i = (w_i p_i, w_i)`, each raise by
/// one takes `H'_i = i/(m+1) H_(i-1) + (1 - i/(m+1)) H_i` (`m` the degree before), the
/// Bernstein identity `B^m_i = ((m+1-i) B^(m+1)_i + (i+1) B^(m+1)_(i+1)) / (m+1)`; the ends stay
/// as they were. The new weights are convex combinations of the old ones, so they stay positive
/// and within the old least and largest. `None` for lengths that differ, no points, a degree
/// below the piece's, or a weight that is not positive and finite.
pub fn raised(p: &[Vec2], w: &[f64], degree: usize) -> Option<(Vec<Vec2>, Vec<f64>)> {
    if p.is_empty()
        || p.len() != w.len()
        || degree + 1 < p.len()
        || !w.iter().all(|k| k.is_finite() && *k > 0.0)
    {
        return None;
    }
    let mut h: Vec<[f64; 3]> = p
        .iter()
        .zip(w)
        .map(|(q, k)| [q.x * k, q.y * k, *k])
        .collect();
    while h.len() < degree + 1 {
        let m1 = h.len() as f64;
        let mut next = Vec::with_capacity(h.len() + 1);
        for i in 0..=h.len() {
            let a = i as f64 / m1;
            let lo = if i == 0 { None } else { h.get(i - 1) };
            let val = match (lo, h.get(i)) {
                (Some(l), Some(c)) => [
                    a * l[0] + (1.0 - a) * c[0],
                    a * l[1] + (1.0 - a) * c[1],
                    a * l[2] + (1.0 - a) * c[2],
                ],
                (Some(l), None) => *l,
                (None, Some(c)) => *c,
                (None, None) => return None,
            };
            next.push(val);
        }
        h = next;
    }
    let pts = h
        .iter()
        .map(|c| Vec2::new(c[0] / c[2], c[1] / c[2]))
        .collect();
    Some((pts, h.iter().map(|c| c[2]).collect()))
}

/// The numerator `N = A' W - A W'` of the derivative of the scalar quotient `A / W`, `A` and `W`
/// given by their Bernstein coefficients of one degree `p` (`a` and `w`), as Bernstein
/// coefficients of degree `2p - 2`; and the size of the terms each was summed from (for its
/// rounding). Its sign is the quotient's slope's wherever `W > 0`, so its roots are where a
/// coordinate of a rational piece (`a_i = w_i x_i`) turns. From `B_i' = B_i (i / t - (p - i) /
/// (1 - t))`, `B_i' B_j - B_i B_j' = (i - j) B_i B_j / (t (1 - t))`, and `B_i B_j / (t (1 - t)) =
/// C(p, i) C(p, j) / C(2p - 2, i + j - 1) B_(i+j-1)` for `1 <= i + j <= 2p - 1`; pairing `(i, j)`
/// with `(j, i)`, `N_k = Σ_(i > j, i + j = k + 1) (i - j) C(p, i) C(p, j) / C(2p - 2, k) (a_i
/// w_j - a_j w_i)`. Empty for a degree below 1 or lengths that differ. `A` and `W` are first
/// divided by the largest weight: a common factor leaves the quotient as it is but scales `N` by
/// its square, so weights of any common size give coefficients on one scale, the one a root
/// finder's rounding floor (set by the controls) is made for.
pub fn quotient_slope(a: &[f64], w: &[f64]) -> (Vec<f64>, f64) {
    let p = a.len().saturating_sub(1);
    if p == 0 || a.len() != w.len() {
        return (Vec::new(), 0.0);
    }
    let top = w.iter().map(|k| k.abs()).fold(0.0, f64::max);
    let top = if top > 0.0 && top.is_finite() {
        top
    } else {
        1.0
    };
    let a: Vec<f64> = a.iter().map(|x| x / top).collect();
    let w: Vec<f64> = w.iter().map(|k| k / top).collect();
    let m = 2 * p - 2;
    let mut size = 0.0f64;
    let coefficients = (0..=m)
        .map(|k| {
            let (mut sum, mut mag) = (0.0, 0.0);
            for i in 0..=p {
                let Some(j) = (k + 1).checked_sub(i).filter(|&j| j < i) else {
                    continue;
                };
                let (Some(ai), Some(aj), Some(wi), Some(wj)) =
                    (a.get(i), a.get(j), w.get(i), w.get(j))
                else {
                    continue;
                };
                let factor = (i - j) as f64 * binom(p, i) * binom(p, j);
                sum += factor * (ai * wj - aj * wi);
                mag += factor * ((ai * wj).abs() + (aj * wi).abs());
            }
            let c = binom(m, k);
            size = size.max(mag / c);
            sum / c
        })
        .collect();
    (coefficients, size)
}

/// [`quotient_slope`] of the rational piece of degree `n` over `p` with weights `w` read along
/// `way`: `A = Σ w_i ((p_i − p_0)·way) B_i` over `W = Σ w_i B_i` (measured from `p_0`, which
/// moves `A` by a multiple of `W` and leaves the slope as it was), so its roots are where the
/// piece turns back along `way`.
pub fn slope_along(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
    way: Vec2,
) -> (Vec<f64>, f64) {
    let k = degree(n) + 1;
    let first = p.first().copied().unwrap_or(Vec2::ZERO);
    let a: Vec<f64> = p
        .iter()
        .zip(w)
        .take(k)
        .map(|(q, wi)| wi * (*q - first).dot(way))
        .collect();
    quotient_slope(&a, w.get(..k).unwrap_or(w))
}

/// The piece of degree `n` reparametrised so that its end weights are equal and its largest
/// weight is 1: the same curve, its parameter moved by the Möbius map that scales weight `i` by
/// `rⁱ` (`Σ wᵢ rⁱ Bᵢ(u)` is `((1 − u) + r u)ⁿ` times `Σ wᵢ Bᵢ(t)` at `t = r u / ((1 − u) + r u)`,
/// and the numerator the same, so the point is), `r = (w₀ / wₙ)^(1/n)`. Weights far apart crowd a
/// piece's curve into slivers of its parameter at one end; balanced, the crowding sits inside the
/// piece, where halving reaches it (#34064). The piece as it is (weights scaled by their largest)
/// where a balanced weight would not be positive, normal and finite.
pub fn balanced(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL]) -> Seg2 {
    balanced_by(n, p, w).0
}

/// [`balanced`], and the `r` its parameter is moved by: 1 for the piece as it is.
pub fn balanced_by(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL]) -> (Seg2, f64) {
    let k = degree(n);
    let scaled = |w: &[f64; MAX_BEZIER_CTRL]| {
        let top = w.iter().take(k + 1).copied().fold(0.0, f64::max);
        let mut out = *w;
        if top > 0.0 && top.is_finite() {
            for x in out.iter_mut().take(k + 1) {
                *x /= top;
            }
        }
        out
    };
    let (first, last) = (
        w.first().copied().unwrap_or(1.0),
        w.get(k).copied().unwrap_or(1.0),
    );
    let mut b = *w;
    for (i, x) in b.iter_mut().enumerate().take(k + 1) {
        *x *= crate::det::powf(first / last, i as f64 / k as f64);
    }
    let b = scaled(&b);
    if b.iter().take(k + 1).all(|x| x.is_normal() && *x > 0.0) {
        let r = crate::det::powf(first / last, 1.0 / k as f64);
        (Seg2::Rational { n, p: *p, w: b }, r)
    } else {
        let w = scaled(w);
        (Seg2::Rational { n, p: *p, w }, 1.0)
    }
}

/// How a part of a segment runs along the whole: the part's own parameter `u` is the whole's
/// `t(u) = from + (to − from) k u / ((1 − u) + k u)`. Splitting a Bézier piece and scaling its
/// weights by the powers of a factor ([`balanced`], a conic's halves) both keep this form.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Along {
    from: f64,
    to: f64,
    k: f64,
}

impl Along {
    /// The whole itself.
    pub const WHOLE: Along = Along {
        from: 0.0,
        to: 1.0,
        k: 1.0,
    };

    /// The whole's parameter at the part's `u` (0…1).
    pub fn at(&self, u: f64) -> f64 {
        if u >= 1.0 {
            return self.to;
        }
        self.from + (self.to - self.from) * (self.k * u / ((1.0 - u) + self.k * u))
    }

    /// The part's parameter at the whole's `t`, held to the part: [`Along::at`] the other way.
    pub fn of(&self, t: f64) -> f64 {
        let long = self.to - self.from;
        if long <= 0.0 {
            return 0.0;
        }
        let v = ((t - self.from) / long).clamp(0.0, 1.0);
        v / (v + self.k * (1.0 - v))
    }

    /// The part with its weight `i` scaled by `rⁱ`: its old parameter is `r u / ((1 − u) + r u)` at
    /// its new `u`.
    #[must_use]
    pub fn scaled(self, r: f64) -> Along {
        Along {
            k: self.k * r,
            ..self
        }
    }

    /// The part's two parts, split at its `u`. With `g = 1 − u + k u`, the slope of `t` at the
    /// first one's start over its mean is `g`, and at the second one's `k / g`.
    pub fn split(self, u: f64) -> (Along, Along) {
        let (mid, g) = (self.at(u), (1.0 - u) + self.k * u);
        (
            Along {
                from: self.from,
                to: mid,
                k: g,
            },
            Along {
                from: mid,
                to: self.to,
                k: self.k / g,
            },
        )
    }
}

/// The two halves of rational piece `s` (split at the middle of its parameter), each
/// [`balanced`]. `None` for a piece that is not rational or a half whose weights are not
/// positive and finite.
pub fn halves(s: &Seg2) -> Option<(Seg2, Seg2)> {
    let ((a, _), (b, _)) = halves_along(s, Along::WHOLE)?;
    Some((a, b))
}

/// [`halves`] of a piece that runs `along` a longer one, each with how it runs along that.
pub fn halves_along(s: &Seg2, along: Along) -> Option<((Seg2, Along), (Seg2, Along))> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    let balance = |s: Seg2, along: Along| match s {
        Seg2::Rational { n, p, w } => {
            let (piece, r) = balanced_by(n, &p, &w);
            Some((piece, along.scaled(r)))
        }
        _ => None,
    };
    let (a, b) = split_at(n, p, w, 0.5)?;
    let (first, second) = along.split(0.5);
    Some((balance(a, first)?, balance(b, second)?))
}

/// [`halves`] of a rational piece whose largest weight is over 4 times its least, or `None`: with
/// weights nearer each other the piece runs along its curve evenly enough for what reads it by its
/// parameter. Each half's weights lie nearer each other than the piece's, so halving again and
/// again ends.
pub fn uneven_halves(s: &Seg2) -> Option<(Seg2, Seg2)> {
    if uneven(s) { halves(s) } else { None }
}

/// Whether `s` is a rational piece whose largest weight is over 4 times its least.
pub fn uneven(s: &Seg2) -> bool {
    let Seg2::Rational { n, ref w, .. } = *s else {
        return false;
    };
    let (low, top) = w
        .iter()
        .take(degree(n) + 1)
        .fold((f64::INFINITY, 0.0f64), |(low, top), k| {
            (low.min(*k), top.max(*k))
        });
    top > 4.0 * low
}

/// Free-form piece `s` as pieces that end further than `gap` from where they start, in order: a
/// profile's segment ends apart from its start, so a closed spline of one knot span is two (#34064).
/// A rational piece is split where its parameter, [`balanced`], is ½ (`t = r / (1 + r)`,
/// `r = (w₀ / wₙ)^(1/n)`), so end weights far apart do not leave nearly all of it in one part, and
/// any other at its middle. Where the curve passes its own end just there (a figure of eight), both
/// parts are closed again and are split the same way. A part may still pass its own end inside
/// itself: a reader that wants each round apart looks for the passes
/// ([`crate::passes::polyline_through`]). The parts meet in one point and keep `s`'s own ends to the
/// bit; weights are mixes of its weights, so within its least and largest. `s` alone where its ends
/// lie further apart, where all of its controls lie within `gap` of its start, as then no part's
/// ends lie apart either, and for a line or an arc.
pub fn opened(s: &Seg2, gap: f64) -> Vec<Seg2> {
    opened_between(s, gap).into_iter().map(|(p, _)| p).collect()
}

/// [`opened`], each piece with the parameters of `s` it runs between.
pub fn opened_between(s: &Seg2, gap: f64) -> Vec<(Seg2, (f64, f64))> {
    let mut out = Vec::new();
    let mut todo = vec![(*s, (0.0, 1.0))];
    // `C(t) = C(0)` has at most `n` roots, both ends among them, so an exact curve passes its end
    // at most `n - 2` times inside itself. A split that falls on such a pass leaves two closed
    // parts, any other none, so at most a split at each and one in each closed part between. The
    // cap is for a curve that only comes within `gap` of its end, which no root count bounds.
    let mut splits = 2 * MAX_BEZIER_DEGREE;
    while let Some((piece, (from, to))) = todo.pop() {
        match closed_halves(&piece, gap).filter(|_| splits > 0) {
            Some((before, after, t)) => {
                splits -= 1;
                let mid = from + (to - from) * t;
                todo.push((after, (mid, to)));
                todo.push((before, (from, mid)));
            }
            None => out.push((piece, (from, to))),
        }
    }
    out
}

/// The two parts [`opened`] splits `s` into and the parameter it splits it at, or `None` where it
/// stays whole.
fn closed_halves(s: &Seg2, gap: f64) -> Option<(Seg2, Seg2, f64)> {
    let (first, last) = (s.start(), s.end());
    let far = |q: &Vec2| q.dist(first) > gap;
    let away = match s {
        Seg2::Line { .. } | Seg2::Arc { .. } => return None,
        Seg2::Cubic { p1, p2, .. } => far(p1) || far(p2),
        Seg2::Conic { apex, .. } => far(apex),
        Seg2::Bezier { n, p } | Seg2::Rational { n, p, .. } => {
            p.iter().take(degree(*n) + 1).any(far)
        }
    };
    if far(&last) || !away {
        return None;
    }
    let Seg2::Rational { n, ref p, ref w } = *s else {
        let (a, b) = s.split_half();
        return Some((a, b, 0.5));
    };
    let k = degree(n);
    let r = crate::det::powf(w.first()? / w.get(k)?, 1.0 / k as f64);
    let t = r / (1.0 + r);
    let (mut a, mut b) = split_at(n, p, w, t)?;
    if let Seg2::Rational { p, .. } = &mut a {
        *p.first_mut()? = first;
    }
    if let Seg2::Rational { p, .. } = &mut b {
        *p.get_mut(k)? = last;
    }
    Some((a, b, t))
}

/// The length of rational piece `s` from its start to its parameter `t` (held to 0…1): that of
/// its part before `t`, by [`crate::profile::Seg2Geom::length`], which settles wherever the
/// weights crowd the curve in its parameter (#34064). `None` for a piece that is not rational or
/// does not split.
pub fn length_to(s: &Seg2, t: f64) -> Option<f64> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    if t >= 1.0 {
        return Some(s.length());
    }
    Some(split_at(n, p, w, t.max(0.0))?.0.length())
}

/// The point a share `f` (0…1) of the way along rational piece `s` by length, and the unit
/// direction of travel there. The part holding it is halved ([`uneven_halves`]) until its weights
/// lie within a factor of 4 of each other, so nothing is crowded in its parameter; there the
/// parameter whose [`length_to`] is what is left is found by Newton's steps, each kept between the
/// parameters known to lie before and after it. `None` for a piece that is not rational or has no
/// direction there.
pub fn along(s: &Seg2, f: f64) -> Option<(Vec2, Vec2)> {
    let Seg2::Rational { n, ref p, ref w } = *s else {
        return None;
    };
    if f <= 0.0 {
        return Some((s.start(), crate::sketch::seg_start_tangent(s)));
    }
    if f >= 1.0 {
        return Some((s.end(), crate::sketch::seg_end_tangent(s)));
    }
    let mut left = f * s.length();
    let mut piece = balanced(n, p, w);
    for _ in 0..60 {
        let Some((a, b)) = uneven_halves(&piece) else {
            break;
        };
        let before = a.length();
        piece = if left <= before {
            a
        } else {
            left -= before;
            b
        };
    }
    let (mut lo, mut hi, mut t) = (0.0f64, 1.0f64, 0.5f64);
    for _ in 0..60 {
        let gap = length_to(&piece, t)? - left;
        if gap < 0.0 {
            lo = t;
        } else {
            hi = t;
        }
        let step = t - gap / piece.derivative(t).len();
        let next = if step > lo && step < hi {
            step
        } else {
            0.5 * (lo + hi)
        };
        let moved = (next - t).abs();
        t = next;
        if moved <= 1e-15 {
            break;
        }
    }
    Some((piece.point_at(t), piece.derivative(t).normalized()?))
}

/// The polynomial with Bernstein coefficients `c` (of degree `c.len() − 1`) at `t`, by de
/// Casteljau's steps (each a convex mix, so the rounding stays that of the coefficients' size).
pub fn bernstein_at(c: &[f64], t: f64) -> f64 {
    let mut row = c.to_vec();
    while row.len() > 1 {
        row = row
            .windows(2)
            .map(|x| if let [a, b] = x { a + (b - a) * t } else { 0.0 })
            .collect();
    }
    row.first().copied().unwrap_or(0.0)
}

/// The Bernstein coefficients of the polynomial `c` over `[0, ½]` and `[½, 1]` (de Casteljau's
/// split at the middle).
fn bernstein_halves(c: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut row = c.to_vec();
    while let Some(first) = row.first().copied() {
        left.push(first);
        right.extend(row.last().copied());
        if row.len() == 1 {
            break;
        }
        row = row
            .windows(2)
            .map(|x| if let [a, b] = x { 0.5 * (a + b) } else { 0.0 })
            .collect();
    }
    right.reverse();
    (left, right)
}

/// How many times the signs of `c` change, zeros skipped: at least the number of roots of the
/// polynomial in the open interval, and of the same parity (Descartes' rule for the Bernstein
/// form), so 0 means none and 1 exactly one.
fn sign_changes(c: &[f64]) -> usize {
    let mut last = 0.0f64;
    let mut count = 0;
    for x in c.iter().copied().filter(|x| *x != 0.0) {
        if last != 0.0 && (x < 0.0) != (last < 0.0) {
            count += 1;
        }
        last = x;
    }
    count
}

/// The parameters in (0, 1) where the polynomial with Bernstein coefficients `c` changes sign,
/// ascending: each interval is halved (its coefficients split by de Casteljau) until its
/// coefficients change sign once, which holds one root, then halved in its parameter on the sign
/// of [`bernstein_at`] to the last bit; a split that lands on a root keeps it. A cluster still
/// showing more changes 52 halvings down, or a polynomial that is 0 throughout, gives the
/// cluster's middle or nothing.
fn bernstein_roots(c: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    let mut stack = vec![(0.0, 1.0, c.to_vec(), 0u8)];
    while let Some((lo, hi, coefficients, depth)) = stack.pop() {
        match sign_changes(&coefficients) {
            0 => {}
            1 => {
                let below = coefficients
                    .iter()
                    .copied()
                    .find(|x| *x != 0.0)
                    .is_some_and(|x| x < 0.0);
                let (mut a, mut b) = (lo, hi);
                loop {
                    let mid = 0.5 * (a + b);
                    if mid <= a || mid >= b {
                        break;
                    }
                    let f = bernstein_at(c, mid);
                    if f == 0.0 {
                        (a, b) = (mid, mid);
                        break;
                    }
                    if (f < 0.0) == below {
                        a = mid;
                    } else {
                        b = mid;
                    }
                }
                out.push(0.5 * (a + b));
            }
            _ if depth >= 52 => out.push(0.5 * (lo + hi)),
            _ => {
                let mid = 0.5 * (lo + hi);
                let (left, right) = bernstein_halves(&coefficients);
                // A root exactly at the split is an end of both halves, which neither counts.
                if left.last().is_some_and(|x| *x == 0.0) {
                    out.push(mid);
                }
                stack.push((mid, hi, right, depth + 1));
                stack.push((lo, mid, left, depth + 1));
            }
        }
    }
    out.sort_by(f64::total_cmp);
    out
}

/// The smallest box round the rational piece of degree `n` over `p` with weights `w`, from its own
/// points (as [`crate::profile::Seg2Geom::bounds`] gives every kind): its ends, its middle and
/// the points where x or y turns, the roots in (0, 1) of [`slope_along`] `+x` and `+y`
/// ([`bernstein_roots`]), each point read on the curve, so it is exact to round-off. As in
/// [`ray_crossings`], each half is read from its own end: weights far apart can crowd a turn into
/// the last 1e-13 of the parameter, where `t` near 1 keeps only a few digits of `1 − t`. The
/// middle is the end of both halves, which neither half's roots count. The control points' box
/// (which holds a piece of positive weights) for a half whose weights are not positive and finite.
pub fn bounds(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL]) -> crate::Aabb2 {
    let k = degree(n);
    let (mid, left, mut right) = casteljau(&homogeneous(n, p, w), 0.5);
    right.reverse();
    let mut out: crate::Aabb2 = [p.first(), p.get(k)]
        .into_iter()
        .flatten()
        .copied()
        .collect();
    out.add(project(mid));
    for half in [left, right] {
        let Some(Seg2::Rational { n, p: hp, w: hw }) = from_homogeneous(&half) else {
            out = out.union(&p.iter().take(k + 1).copied().collect());
            continue;
        };
        for way in [Vec2::X, Vec2::Y] {
            for t in bernstein_roots(&slope_along(n, &hp, &hw, way).0) {
                out.add(point_at(n, &hp, &hw, t));
            }
        }
    }
    out
}

/// How many times a ray from `q` toward +x crosses the rational piece of degree `n` over `p` with
/// weights `w`, whose end is taken as `end` (the start of the next segment of its loop). As for
/// any segment of a loop, the piece is taken in parts along which y only rises or only falls, each
/// holding its lower end and not its upper one, so a ray through a corner counts once. Everything
/// is read in the Bernstein form, where weights far apart in size do not cancel (#34064), and each
/// half of the piece from its own end ([`half_crossings`]): weights far apart can crowd the curve
/// into the last 1e-13 of the parameter, where `t` near 1 keeps only a few digits of `1 − t` and
/// `1 − t` keeps them all. The count does not depend on which way a part is read.
pub fn ray_crossings(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
    end: Vec2,
    q: Vec2,
) -> usize {
    let (mid, left, mut right) = casteljau(&homogeneous(n, p, w), 0.5);
    right.reverse();
    let (first, middle) = (p.first().copied().unwrap_or(end), project(mid));
    half_crossings(&left, first, middle, q) + half_crossings(&right, end, middle, q)
}

/// [`ray_crossings`] of the piece over homogeneous controls `h`, its start taken as `first` and its
/// end as `last`: its parts end where [`slope_along`] `+y` changes sign ([`bernstein_roots`]); a
/// part crossing the ray's level holds one root of `Σ wᵢ (yᵢ − q.y) Bᵢ`, which has the sign of
/// `y − q.y` (the weight sum is positive), found by halving on [`bernstein_at`]; and x there is
/// [`point_at`]. 0 for controls that make no piece.
fn half_crossings(h: &[Homogeneous], first: Vec2, last: Vec2, q: Vec2) -> usize {
    let Some(Seg2::Rational { n, p, w }) = from_homogeneous(h) else {
        return 0;
    };
    let counts = |y0: f64, y1: f64| (y0 > q.y) != (y1 > q.y);
    let at = |t: f64| match t {
        t if t <= 0.0 => first,
        t if t >= 1.0 => last,
        t => point_at(n, &p, &w, t),
    };
    let level: Vec<f64> = p
        .iter()
        .zip(&w)
        .take(h.len())
        .map(|(c, k)| k * (c.y - q.y))
        .collect();
    let mut stops = vec![0.0];
    stops.extend(bernstein_roots(&slope_along(n, &p, &w, Vec2::Y).0));
    stops.push(1.0);
    stops
        .windows(2)
        .filter(|win| {
            let &[t0, t1] = *win else { return false };
            let (a, b) = (at(t0), at(t1));
            if !counts(a.y, b.y) {
                return false;
            }
            if a.y == q.y {
                return a.x > q.x;
            }
            let above = a.y > q.y;
            let (mut lo, mut hi) = (t0, t1);
            loop {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                if (bernstein_at(&level, mid) > 0.0) == above {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            at(0.5 * (lo + hi)).x > q.x
        })
        .count()
}

/// The Bernstein coefficients of the product of the polynomials with Bernstein coefficients `a`
/// and `b` (degrees `m` and `k`): `Bᵐᵢ Bᵏⱼ = C(m, i) C(k, j) / C(m + k, i + j) Bᵐ⁺ᵏᵢ₊ⱼ`. Empty when
/// either is.
fn bernstein_product(a: &[f64], b: &[f64]) -> Vec<f64> {
    let (Some(m), Some(k)) = (a.len().checked_sub(1), b.len().checked_sub(1)) else {
        return Vec::new();
    };
    let mut out = vec![0.0; m + k + 1];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            if let Some(slot) = out.get_mut(i + j) {
                *slot += binom(m, i) * binom(k, j) / binom(m + k, i + j) * x * y;
            }
        }
    }
    out
}

/// Whether the rational piece of degree `n` over `p` with weights `w` comes within `near` of the
/// segment from `a` to `b`. As for any curve, it is read at its ends; where its distance from
/// either end of the segment turns; and where it crosses the segment's line, or its distance from
/// that line turns, within the segment. Each half of the piece is read from its own end (as in
/// [`ray_crossings`]), and every polynomial in the Bernstein form (#34064): the distance from a
/// point `c` turns where `(C − c) · C′` changes sign, whose sign is that of `M · (M′W − MW′)`
/// with `M = Σ wᵢ (pᵢ − c) Bᵢ` ([`quotient_slope`] of each coordinate, and
/// [`bernstein_product`]); the line is crossed where `Σ wᵢ ((pᵢ − a) · ν) Bᵢ` changes sign (`ν`
/// its normal), and the distance from it turns where [`slope_along`] `ν` does.
pub fn comes_near(
    n: u8,
    p: &[Vec2; MAX_BEZIER_CTRL],
    w: &[f64; MAX_BEZIER_CTRL],
    a: Vec2,
    b: Vec2,
    near: f64,
) -> bool {
    let (_, left, mut right) = casteljau(&homogeneous(n, p, w), 0.5);
    right.reverse();
    [left, right]
        .iter()
        .filter_map(|h| from_homogeneous(h))
        .any(|half| half_near(&half, a, b, near))
}

/// [`comes_near`] for one rational piece read in its own parameter.
fn half_near(s: &Seg2, a: Vec2, b: Vec2, near: f64) -> bool {
    let Seg2::Rational {
        n,
        p: ref all_p,
        w: ref all_w,
    } = *s
    else {
        return false;
    };
    let k = degree(n) + 1;
    let (p, w) = (
        all_p.get(..k).unwrap_or(all_p),
        all_w.get(..k).unwrap_or(all_w),
    );
    let at = |t: f64| match t {
        t if t <= 0.0 => p.first().copied().unwrap_or(a),
        t if t >= 1.0 => p.last().copied().unwrap_or(a),
        t => crate::profile::Seg2Geom::point_at(s, t),
    };
    let d = b - a;
    let to_segment = |q: Vec2| {
        let t = if d.dot(d) > 0.0 {
            ((q - a).dot(d) / d.dot(d)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        q.dist(a + d * t)
    };
    if [0.0, 1.0].iter().any(|t| to_segment(at(*t)) <= near) {
        return true;
    }
    for c in [a, b] {
        let mx: Vec<f64> = p.iter().zip(w).map(|(q, k)| k * (q.x - c.x)).collect();
        let my: Vec<f64> = p.iter().zip(w).map(|(q, k)| k * (q.y - c.y)).collect();
        let (sx, sy) = (quotient_slope(&mx, w).0, quotient_slope(&my, w).0);
        let turns: Vec<f64> = bernstein_product(&mx, &sx)
            .iter()
            .zip(bernstein_product(&my, &sy))
            .map(|(x, y)| x + y)
            .collect();
        if bernstein_roots(&turns)
            .into_iter()
            .any(|t| at(t).dist(c) <= near)
        {
            return true;
        }
    }
    let length = d.len();
    if !(length > 0.0 && length.is_finite()) {
        return false;
    }
    let (u, normal) = (d * (1.0 / length), Vec2::new(-d.y, d.x) * (1.0 / length));
    let h: Vec<f64> = p
        .iter()
        .zip(w)
        .map(|(q, k)| k * (*q - a).dot(normal))
        .collect();
    let turns = slope_along(n, all_p, all_w, normal).0;
    bernstein_roots(&h)
        .into_iter()
        .chain(bernstein_roots(&turns))
        .any(|t| {
            let q = at(t);
            (0.0..=length).contains(&(q - a).dot(u)) && (q - a).dot(normal).abs() <= near
        })
}

/// The signed curvature (left turns positive) of the rational piece `s` at its start, from its
/// exact first and second derivatives there: `d1 × d2 / |d1|³`. 0 for a piece whose derivatives
/// are not finite or that is not rational.
pub fn start_curvature(s: &Seg2) -> f64 {
    if !matches!(s, Seg2::Rational { .. }) {
        return 0.0;
    }
    match crate::profile::Seg2Geom::derivatives(s, 0.0, 2).as_deref() {
        Some([d1, d2]) => d1.cross(*d2) / (d1.len() * d1.len() * d1.len()).max(1e-300),
        _ => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    /// The quarter circle of radius 10 from (10, 0) to (0, 10), the conic of apex (10, 10) and
    /// middle weight w = 1/√2, raised to degree 3 in homogeneous points (Q0, Q1, Q2) →
    /// (Q0, (Q0 + 2 Q1) / 3, (2 Q1 + Q2) / 3, Q2): control points (10, 0),
    /// ((10, 0) + 2w (10, 10)) / (1 + 2w), (2w (10, 10) + (0, 10)) / (1 + 2w), (0, 10), weights
    /// 1, (1 + 2w) / 3, (1 + 2w) / 3, 1.
    fn quarter() -> Seg2 {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (a, apex, b) = (
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
        );
        let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
        let mut k = [0.0; MAX_BEZIER_CTRL];
        let inner = (1.0 + 2.0 * w) / 3.0;
        for (i, (q, wt)) in [
            (a, 1.0),
            ((a + apex * (2.0 * w)) / (1.0 + 2.0 * w), inner),
            ((apex * (2.0 * w) + b) / (1.0 + 2.0 * w), inner),
            (b, 1.0),
        ]
        .into_iter()
        .enumerate()
        {
            p[i] = q;
            k[i] = wt;
        }
        Seg2::Rational { n: 3, p, w: k }
    }

    /// Every point of the raised quarter lies on the circle of radius 10 to rounding, its middle
    /// at 45° ((5√2, 5√2): the weights are symmetric), and its start velocity is the conic's,
    /// 2w (apex − a) = (0, 10√2) (for a rational Bézier, n (w1 / w0) (P1 − P0)).
    #[test]
    fn a_raised_quarter_circle_stays_on_its_circle() {
        let s = quarter();
        for i in 0..=64 {
            let q = s.point_at(f64::from(i) / 64.0);
            assert!((q.len() - 10.0).abs() < 1e-13 * 10.0, "{i}: {}", q.len());
        }
        let half = 5.0 * std::f64::consts::SQRT_2;
        assert!(s.point_at(0.5).dist(Vec2::new(half, half)) < 1e-13 * 10.0);
        let d = s.derivative(0.0);
        assert!(
            d.dist(Vec2::new(0.0, 10.0 * std::f64::consts::SQRT_2)) < 1e-12,
            "{d:?}"
        );
        // The speed's square on the circle: x · x' = 0 everywhere, the first derivatives agree
        // with derivatives(), and the second derivative points inward (x · x'' = −|x'|²).
        for i in 1..8 {
            let t = f64::from(i) / 8.0;
            let ds = s.derivatives(t, 2).unwrap();
            let x = s.point_at(t);
            assert!(x.dot(ds[0]).abs() < 1e-10, "{t}");
            assert!(
                (x.dot(ds[1]) + ds[0].dot(ds[0])).abs() < 1e-9 * ds[0].dot(ds[0]),
                "{t}"
            );
            assert!(ds[0].dist(s.derivative(t)) < 1e-12 * ds[0].len(), "{t}");
        }
    }

    /// Split at 0.3, the parts meet at the point at 0.3, keep the circle, and run the whole
    /// piece; reversed, the piece runs from (0, 10) back through the same points.
    #[test]
    fn split_and_reversed_rational_pieces_keep_their_curve() {
        let s = quarter();
        let (l, r) = s.split_at(0.3);
        let at = s.point_at(0.3);
        assert!(l.end().dist(at) < 1e-12 && r.start().dist(at) < 1e-12);
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            assert!(l.point_at(t).dist(s.point_at(0.3 * t)) < 1e-12, "{t}");
            assert!(r.point_at(t).dist(s.point_at(0.3 + 0.7 * t)) < 1e-12, "{t}");
            assert!(
                s.reversed().point_at(t).dist(s.point_at(1.0 - t)) < 1e-12,
                "{t}"
            );
        }
        let area = std::f64::consts::FRAC_PI_4 * 100.0;
        // Green's term of the arc: the quarter disc's area (the chords from the origin add none).
        assert!(
            (s.area_term() - area).abs() < 1e-9 * area,
            "{}",
            s.area_term()
        );
    }

    /// The part between 0.2 and 0.7 runs along the piece there evenly in its parameter; the parts
    /// before and after it are those of a split, to the bit, and all three meet to the bit. A line
    /// has no such part.
    #[test]
    fn a_part_between_two_parameters_is_the_pieces_own() {
        let s = quarter();
        let part = |from: f64, to: f64| between(&s, from, to).unwrap();
        let (before, middle, after) = (part(0.0, 0.2), part(0.2, 0.7), part(0.7, 1.0));
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let q = s.point_at(0.2 + 0.5 * t);
            assert!(middle.point_at(t).dist(q) < 1e-12, "{t}");
        }
        assert_eq!((before, after), (s.split_at(0.2).0, s.split_at(0.7).1));
        assert_eq!(
            (before.end(), middle.end()),
            (middle.start(), after.start())
        );
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::new(1.0, 0.0),
        };
        assert_eq!(between(&line, 0.2, 0.7), None);
    }

    /// A conic's slope numerator against its closed form: for `A = (a0, w a1, a2)` and `W = (1,
    /// w, 1)` of degree 2, `N_0 = 2 w (a1 - a0)`, `N_1 = a2 - a0`, `N_2 = 2 w (a2 - a1)`; and the
    /// quarter circle's x (raised to degree 3) turns nowhere inside (0, 1): its slope is 0 at the
    /// start (the first leg is upright) and negative after, every inner coefficient negative.
    #[test]
    fn quotient_slope_has_the_conics_closed_form() {
        let w = 0.5;
        let (n, _) = quotient_slope(&[1.0, w * 4.0, 2.0], &[1.0, w, 1.0]);
        let want = [2.0 * w * (4.0 - 1.0), 2.0 - 1.0, 2.0 * w * (2.0 - 4.0)];
        assert_eq!(n.len(), 3);
        for (got, want) in n.iter().zip(want) {
            assert!((got - want).abs() < 1e-12, "{got} vs {want}");
        }
        let Seg2::Rational { n: degree, p, w: k } = quarter() else {
            panic!("a rational piece")
        };
        let h = homogeneous(degree, &p, &k);
        let (a, k): (Vec<f64>, Vec<f64>) = h.iter().map(|q| (q[0], q[2])).unzip();
        let (n, size) = quotient_slope(&a, &k);
        assert_eq!(n.len(), 5);
        assert!(
            size > 0.0 && n.iter().skip(1).take(3).all(|c| *c < 0.0),
            "{n:?}"
        );
    }

    /// A common factor of the weights (1e-8 here) leaves the slope numerator as it is: the
    /// coefficients are those of the weights over their largest.
    #[test]
    fn quotient_slope_is_the_same_for_scaled_weights() {
        let x = [0.0, 10.0, 10.0, 0.0];
        let w = [1.0, 2.0, 2.0, 1.0];
        let slope = |s: f64| {
            let ws: Vec<f64> = w.iter().map(|k| k * s).collect();
            let a: Vec<f64> = x.iter().zip(&ws).map(|(x, k)| x * k).collect();
            quotient_slope(&a, &ws)
        };
        let (one, size) = slope(1.0);
        let (tiny, tiny_size) = slope(1e-8);
        assert!(
            size > 1.0 && (tiny_size - size).abs() <= 1e-12 * size,
            "{size} {tiny_size}"
        );
        for (p, q) in one.iter().zip(&tiny) {
            assert!((p - q).abs() <= 1e-12 * size, "{one:?} {tiny:?}");
        }
    }

    /// The quarter circle of radius 10 as a conic (apex (10, 10), weight 1/√2) raised to degree
    /// 5 is still on the circle, at the same parameter as the conic's points, with the same ends
    /// and positive weights; a degree below the piece's is refused.
    #[test]
    fn a_raised_conic_keeps_its_circle_and_parameter() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (p, k) = (
            [
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 10.0),
            ],
            [1.0, w, 1.0],
        );
        let (q, kq) = raised(&p, &k, 5).unwrap();
        assert_eq!(
            (q.len(), q[0], q[5], kq[0], kq[5]),
            (6, p[0], p[2], 1.0, 1.0)
        );
        let (mut pp, mut ww) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        pp[..6].copy_from_slice(&q);
        ww[..6].copy_from_slice(&kq);
        let conic = Seg2::Conic {
            a: p[0],
            apex: p[1],
            b: p[2],
            w,
        };
        for i in 0..=16 {
            let t = f64::from(i) / 16.0;
            let at = point_at(5, &pp, &ww, t);
            assert!(
                (at.len() - 10.0).abs() < 1e-12 && at.dist(conic.point_at(t)) < 1e-12,
                "{t}"
            );
        }
        assert!(kq.iter().all(|x| *x >= w && *x <= 1.0));
        assert!(raised(&p, &k, 1).is_none() && raised(&p, &[1.0, 0.0, 1.0], 4).is_none());
    }

    /// The pre-review's counterexample to the old chord count: controls (3.196, 3.831),
    /// (5.803, 9.188), (3.999, 8.800), (7.586, 1.523) with weights 1, 1, 20, 1, whose second
    /// derivative reaches past the old estimate. The Leibniz bound holds it at every sample (the
    /// second derivative by central differences, step 1e-4, within 1e-3 of its size), and the
    /// polyline of `chords` pieces stays within `tol` of the curve at each chord's middle.
    #[test]
    fn the_chord_count_holds_a_sharp_weight() {
        let pts = [
            Vec2::new(3.196, 3.831),
            Vec2::new(5.803, 9.188),
            Vec2::new(3.999, 8.800),
            Vec2::new(7.586, 1.523),
        ];
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[..4].copy_from_slice(&pts);
        w[..4].copy_from_slice(&[1.0, 1.0, 20.0, 1.0]);
        let [_, d2, ..] = derivative_bounds(&pts, &w[..4]).unwrap();
        let h = 1e-4;
        for i in 1..1000 {
            let t = f64::from(i) / 1000.0;
            let second = (point_at(3, &p, &w, t + h) - point_at(3, &p, &w, t) * 2.0
                + point_at(3, &p, &w, t - h))
                / (h * h);
            assert!(
                second.len() <= d2 * (1.0 + 1e-3),
                "{t}: {} over {d2}",
                second.len()
            );
        }
        let tol = 1e-3;
        let k = chords(3, &p, &w, tol).ceil() as usize;
        for i in 0..k {
            let (t0, t1) = (i as f64 / k as f64, (i + 1) as f64 / k as f64);
            let (a, b, m) = (
                point_at(3, &p, &w, t0),
                point_at(3, &p, &w, t1),
                point_at(3, &p, &w, 0.5 * (t0 + t1)),
            );
            assert!((m - (a + b) * 0.5).len() <= tol, "chord {i} of {k}");
        }
    }
    /// A balanced piece is the same curve: with `r = (w₀ / wₙ)^(1/n)` its point at `u` is the
    /// original's at `t = r u / ((1 − u) + r u)` (degree 4, weights 1e6, 1, 1e-3, 1, 1e-6, so
    /// `r` = 1e3), its end weights are equal and its largest is 1. Its halves meet at the
    /// original's middle and each keeps the curve too.
    #[test]
    fn a_balanced_piece_and_its_halves_keep_the_curve() {
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[..5].copy_from_slice(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 9.0),
            Vec2::new(10.0, -3.0),
            Vec2::new(15.0, 6.0),
            Vec2::new(20.0, 1.0),
        ]);
        w[..5].copy_from_slice(&[1e6, 1.0, 1e-3, 1.0, 1e-6]);
        let Seg2::Rational { w: b, .. } = balanced(4, &p, &w) else {
            panic!("not rational");
        };
        assert!((b[0] - b[4]).abs() <= 1e-15 * b[0], "{b:?}");
        assert!(b[..5].iter().copied().fold(0.0, f64::max) == 1.0, "{b:?}");
        let r = 1e3;
        for i in 1..100 {
            let u = f64::from(i) / 100.0;
            let t = r * u / ((1.0 - u) + r * u);
            let (got, want) = (point_at(4, &p, &b, u), point_at(4, &p, &w, t));
            assert!(got.dist(want) < 1e-9, "{u}: {got:?} {want:?}");
        }
        let s = Seg2::Rational { n: 4, p, w };
        let (left, right) = halves(&s).unwrap();
        assert!(left.end().dist(right.start()) < 1e-12);
        assert!(left.end().dist(point_at(4, &p, &w, 0.5)) < 1e-12);
        let Some((Seg2::Rational { w: lw, .. }, Seg2::Rational { w: rw, .. })) =
            split_at(4, &p, &w, 0.5)
        else {
            panic!("no split");
        };
        // Each half before balancing runs over t/2 or ½ + t/2; balanced, over the Möbius map of it.
        for (half, unbalanced, from) in [(left, lw, 0.0), (right, rw, 0.5)] {
            let r = crate::det::powf(unbalanced[0] / unbalanced[4], 0.25);
            for i in 0..=20 {
                let u = f64::from(i) / 20.0;
                let t = from + 0.5 * (r * u / ((1.0 - u) + r * u));
                let (got, want) = (half.point_at(u), point_at(4, &p, &w, t));
                assert!(got.dist(want) < 1e-9, "{u}: {got:?} {want:?}");
            }
        }
    }

    /// Controls (0, 0), (10, 0), (20, 0), (30, 30) with weights 1, r, r², r³ (r = 0.002) are the
    /// cubic (30u, 30u³) at `u = r t / (1 − t + r t)` (see `profile`'s `crowded`), its length from
    /// the start to u `30 ∫₀ᵘ √(1 + 9v⁴) dv` (Simpson's rule on 20 000 steps). The length to t and the
    /// point a share of the way along are that curve's: the point at share f is (30u, 30u³) with
    /// the length to u that share of the whole, going along (1, 3u²).
    #[test]
    fn a_crowded_piece_is_measured_along_its_curve() {
        let s = crate::profile::tests::crowded();
        let to = |u: f64| {
            let g = |v: f64| 30.0 * (1.0 + 9.0 * v * v * v * v).sqrt();
            let h = u / 20_000.0;
            (0..20_000)
                .map(|i| {
                    let a = f64::from(i) * h;
                    h / 6.0 * (g(a) + 4.0 * g(a + 0.5 * h) + g(a + h))
                })
                .sum::<f64>()
        };
        let r = 0.002;
        for u in [0.1, 0.5, 0.9] {
            let t = u / (r * (1.0 - u) + u);
            let got = length_to(&s, t).unwrap();
            assert!((got - to(u)).abs() < 1e-8, "{u}: {got} {}", to(u));
        }
        let whole = to(1.0);
        for f in [0.0, 0.25, 0.5, 0.8, 1.0] {
            let (at, way) = along(&s, f).unwrap();
            let u = at.x / 30.0;
            assert!((at.y - 30.0 * u * u * u).abs() < 1e-8, "{f}: {at:?}");
            assert!((to(u) - f * whole).abs() < 1e-7, "{f}: {at:?}");
            let want = Vec2::new(1.0, 3.0 * u * u).normalized().unwrap();
            assert!(way.dist(want) < 1e-7, "{f}: {way:?} {want:?}");
        }
        assert!(
            length_to(
                &Seg2::Line {
                    a: Vec2::ZERO,
                    b: Vec2::X
                },
                0.5
            )
            .is_none()
        );
    }

    /// A drop from (0, 0) back to it, controls (0, 0), (20, 20), (−20, 20), (0, 0), is two pieces
    /// that meet in one point, start and end on the drop's own ends to the bit and run over
    /// `[0, t]` and `[t, 1]` of it, `t = r / (1 + r)` with `r = (w₀ / w₃)^(1/3)`: ½ for weights 1, 2,
    /// 2, 1, and 1000/1001 for 1, 2e-3, 2e-6, 1e-9, the same curve crowded into the end of its
    /// parameter, whose parts meet at the same (0, 120/7). A piece whose ends lie apart stays whole.
    #[test]
    fn a_piece_that_ends_where_it_starts_is_two() {
        let drop = |weights: [f64; 4], end: Vec2| {
            let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
            p[1] = Vec2::new(20.0, 20.0);
            p[2] = Vec2::new(-20.0, 20.0);
            p[3] = end;
            w[..4].copy_from_slice(&weights);
            Seg2::Rational { n: 3, p, w }
        };
        for (weights, t) in [
            ([1.0, 2.0, 2.0, 1.0], 0.5),
            ([1.0, 2e-3, 2e-6, 1e-9], 1000.0 / 1001.0),
        ] {
            let s = drop(weights, Vec2::ZERO);
            let [a, b] = opened(&s, 1e-6)[..] else {
                panic!("two pieces of {s:?}")
            };
            assert_eq!((a.start(), b.end()), (s.start(), s.end()));
            assert_eq!(a.end(), b.start());
            let [(_, (from, mid)), (_, (on, to))] = opened_between(&s, 1e-6)[..] else {
                panic!("two pieces of {s:?}")
            };
            assert_eq!((from, mid, to), (0.0, on, 1.0));
            assert!((mid - t).abs() < 1e-12, "{mid} against {t}");
            assert!(a.end().dist(Vec2::new(0.0, 120.0 / 7.0)) < 1e-9, "{a:?}");
            for i in 0..=8 {
                let u = f64::from(i) / 8.0;
                assert!(a.point_at(u).dist(s.point_at(t * u)) < 1e-9, "{u}");
                assert!(
                    b.point_at(u).dist(s.point_at(t + (1.0 - t) * u)) < 1e-9,
                    "{u}"
                );
            }
        }
        let apart = drop([1.0, 2.0, 2.0, 1.0], Vec2::new(1e-3, 0.0));
        assert_eq!(opened(&apart, 1e-6), [apart]);
        // Nothing of the drop lies 1000 from its start.
        let near = drop([1.0, 2.0, 2.0, 1.0], Vec2::ZERO);
        assert_eq!(opened(&near, 1e3), [near]);
    }

    /// A figure of eight in one span: the quintic over (0, 0), (10, 10), (10, −10), (−10, 10),
    /// (−10, −10), (0, 0) with weights 1, 2, 1, 1, 2, 1 turns into itself about the origin (control
    /// `5 − i` is control `i` negated), so it passes the origin at t = ½ too. It is four pieces, two
    /// a round, that end apart from where they start and run along it in order. The first round's
    /// end weights are 1 and (1 + 10 + 10 + 10 + 10 + 1) / 32 = 21/16, so it is split at
    /// `u = r / (1 + r)` of itself, `r = (16/21)^(1/5)`: at t = u/2, and the second round at 1 − u/2.
    /// The plain quintic of those controls is split at the quarters, first at x = (4050 + 2700 −
    /// 900 − 150) / 1024 = 5700/1024, y = (4050 − 2700 + 900 − 150) / 1024 = 2100/1024.
    #[test]
    fn a_span_that_passes_its_own_end_is_two_pieces_a_round() {
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[1] = Vec2::new(10.0, 10.0);
        p[2] = Vec2::new(10.0, -10.0);
        p[3] = Vec2::new(-10.0, 10.0);
        p[4] = Vec2::new(-10.0, -10.0);
        w[..6].copy_from_slice(&[1.0, 2.0, 1.0, 1.0, 2.0, 1.0]);
        let r = crate::det::powf(16.0 / 21.0, 0.2);
        for (s, cut) in [
            (Seg2::Rational { n: 5, p, w }, 0.5 * r / (1.0 + r)),
            (Seg2::Bezier { n: 5, p }, 0.25),
        ] {
            assert!(s.point_at(0.5).len() < 1e-14, "{:?}", s.point_at(0.5));
            let pieces = opened(&s, 1e-6);
            assert_eq!(pieces.len(), 4, "{pieces:?}");
            assert_eq!((pieces[0].start(), pieces[3].end()), (s.start(), s.end()));
            let cuts = [0.0, cut, 0.5, 1.0 - cut, 1.0];
            for (piece, ends) in pieces.iter().zip(cuts.windows(2)) {
                assert!(piece.start().dist(piece.end()) > 1.0, "{piece:?}");
                for i in 0..=8 {
                    let t = ends[0] + (ends[1] - ends[0]) * f64::from(i) / 8.0;
                    let at = piece.point_at(f64::from(i) / 8.0);
                    assert!(at.dist(s.point_at(t)) < 1e-12, "{t}");
                }
            }
            for next in pieces.windows(2) {
                assert!(next[0].end().dist(next[1].start()) < 1e-14, "{next:?}");
            }
        }
        let first = opened(&Seg2::Bezier { n: 5, p }, 1e-6)[0].end();
        assert!(first.dist(Vec2::new(5700.0 / 1024.0, 2100.0 / 1024.0)) < 1e-12);
    }

    /// The crossings of a ray from `q` toward +x with the piece, by dense sampling: 200 000
    /// steps of the parameter (and 20 000 more in each of its first and last hundredths, where
    /// weights far apart crowd the curve), each step whose ends lie either side of the ray's
    /// level (lower end held, upper not) halved to the last bit on [`point_at`] and counted when
    /// x there is past `q.x`.
    fn sampled_crossings(
        n: u8,
        p: &[Vec2; MAX_BEZIER_CTRL],
        w: &[f64; MAX_BEZIER_CTRL],
        samples: &[(f64, Vec2)],
        q: Vec2,
    ) -> usize {
        samples
            .windows(2)
            .filter(|x| {
                let ((mut lo, a), (mut hi, b)) = (x[0], x[1]);
                if (a.y > q.y) == (b.y > q.y) {
                    return false;
                }
                let above = a.y > q.y;
                for _ in 0..60 {
                    let mid = 0.5 * (lo + hi);
                    if (point_at(n, p, w, mid).y > q.y) == above {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                point_at(n, p, w, 0.5 * (lo + hi)).x > q.x
            })
            .count()
    }

    /// Ray crossings read in the Bernstein form match dense sampling: the review's degree-9 piece
    /// (controls (i, i² mod 7), weights 1e6 then 1e-6), whose power basis put a crossing on the
    /// ray from (8.9, 3.7) where there is none, and a degree-5 piece with weights 1 to 1e9 that
    /// winds up and down, and [`dipped`]; each read from a grid of ray origins at levels no control
    /// sits on.
    #[test]
    fn ray_crossings_match_dense_sampling() {
        let mut nine = ([Vec2::ZERO; MAX_BEZIER_CTRL], [1e-6; MAX_BEZIER_CTRL]);
        for (i, q) in nine.0.iter_mut().enumerate() {
            *q = Vec2::new(i as f64, ((i * i) % 7) as f64);
        }
        nine.1[0] = 1e6;
        assert_eq!(
            ray_crossings(9, &nine.0, &nine.1, nine.0[9], Vec2::new(8.9, 3.7)),
            0
        );
        let mut five = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        five.0[..6].copy_from_slice(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(3.0, 8.0),
            Vec2::new(6.0, -6.0),
            Vec2::new(9.0, 9.0),
            Vec2::new(12.0, -4.0),
            Vec2::new(15.0, 3.0),
        ]);
        five.1[..6].copy_from_slice(&[1.0, 1e3, 1.0, 1e9, 1e-3, 1.0]);
        let dip = dipped();
        for (n, (p, w)) in [(9u8, nine), (5, five), (4, dip)] {
            let end = p[usize::from(n)];
            let mut ts: Vec<f64> = (0..=200_000).map(|i| f64::from(i) / 200_000.0).collect();
            ts.extend((1..20_000).map(|i| f64::from(i) / 2e6));
            ts.extend((1..20_000).map(|i| 1.0 - f64::from(i) / 2e6));
            ts.sort_by(f64::total_cmp);
            let samples: Vec<(f64, Vec2)> =
                ts.iter().map(|t| (*t, point_at(n, &p, &w, *t))).collect();
            for py in [-2.3, 0.25, 0.7, 1.9, 2.45, 3.7, 3.85, 5.3] {
                for px in [-1.0, 2.0, 2.1, 5.5, 8.0, 8.5, 8.9, 9.05, 11.3, 14.7] {
                    let q = Vec2::new(px, py);
                    assert_eq!(
                        ray_crossings(n, &p, &w, end, q),
                        sampled_crossings(n, &p, &w, &samples, q),
                        "degree {n} from {q:?}"
                    );
                }
            }
        }
    }

    /// The review's degree-4 piece: x controls 0…4, y controls 0, 1, −2, 1, 0, and weights
    /// 1, 2, 1, 2, 1. It is symmetric about x = 2, where (t = ½, Bernstein values 1, 4, 6, 4, 1
    /// over 16) y is (8 − 12 + 8) / (1 + 8 + 6 + 8 + 1) = 1/6, and y turns there: an exact root of
    /// its slope at the middle of the parameter, where a split of its coefficients lands.
    fn dipped() -> ([Vec2; MAX_BEZIER_CTRL], [f64; MAX_BEZIER_CTRL]) {
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        for (i, (y, k)) in [(0.0, 1.0), (1.0, 2.0), (-2.0, 1.0), (1.0, 2.0), (0.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            p[i] = Vec2::new(i as f64, y);
            w[i] = k;
        }
        (p, w)
    }

    /// [`dipped`] rises past ¼, dips to 1/6 at x = 2 and rises past ¼ again before falling to 0:
    /// a ray from (2, ¼) crosses it twice to its right (x > 2), mirrors of the two crossings to its
    /// left; a ray from (2, 0.1), below the dip, crosses only its falling end (at x > 2). Both are
    /// even and odd as the closed loop needs; the turn at the split must be a stop for either.
    #[test]
    fn a_turn_where_the_coefficients_split_is_a_stop() {
        let (p, w) = dipped();
        assert!((point_at(4, &p, &w, 0.5) - Vec2::new(2.0, 1.0 / 6.0)).len() < 1e-15);
        assert_eq!(ray_crossings(4, &p, &w, p[4], Vec2::new(2.0, 0.25)), 2);
        assert_eq!(ray_crossings(4, &p, &w, p[4], Vec2::new(2.0, 0.1)), 1);
    }

    /// The review's crowded end: controls (0, 0), (1, 0), (2, 0), (3, 1), weights 1, 1, 1, 1e-12.
    /// y rises all along; at the level ½ the last control holds half the weight sum and the others,
    /// with x at most 2, the rest, so x there is at most (2 + 3) / 2 = 2.5, and at least 2.49 (the
    /// others' weight sits almost all on (2, 0) so close to the end). A ray from x = 2.50001 misses
    /// it and one from 2.49 crosses it, though the crossing is 3e-13 from the end of the parameter.
    #[test]
    fn a_crossing_crowded_at_the_end_is_read_from_that_end() {
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[..4].copy_from_slice(&[
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            Vec2::new(2.0, 0.0),
            Vec2::new(3.0, 1.0),
        ]);
        w[..4].copy_from_slice(&[1.0, 1.0, 1.0, 1e-12]);
        assert_eq!(ray_crossings(3, &p, &w, p[3], Vec2::new(2.50001, 0.5)), 0);
        assert_eq!(ray_crossings(3, &p, &w, p[3], Vec2::new(2.49, 0.5)), 1);
    }

    /// Whether a piece comes within `near` of a segment, read in the Bernstein form, matches the
    /// least distance of 240 000 points of it (denser at its ends) from the segment, wherever that
    /// distance is clear of `near` by more than the points' spacing could hide (the largest gap
    /// between neighbours): the review's degree-9 piece, its piece through (8.909991, 3.737196) at
    /// t = 0.99 (a vertical segment there, 1 either side), and [`dipped`], each against segments
    /// across, along and beside them.
    #[test]
    fn comes_near_matches_dense_sampling() {
        let mut nine = ([Vec2::ZERO; MAX_BEZIER_CTRL], [1e-6; MAX_BEZIER_CTRL]);
        for (i, q) in nine.0.iter_mut().enumerate() {
            *q = Vec2::new(i as f64, ((i * i) % 7) as f64);
        }
        nine.1[0] = 1e6;
        let on = point_at(9, &nine.0, &nine.1, 0.99);
        assert!((on - Vec2::new(8.909991, 3.737196)).len() < 1e-6, "{on:?}");
        assert!(comes_near(
            9,
            &nine.0,
            &nine.1,
            on - Vec2::new(0.0, 1.0),
            on + Vec2::new(0.0, 1.0),
            1e-6
        ));
        let segments = [
            (Vec2::new(8.0, -1.0), Vec2::new(8.0, 6.0)),
            (Vec2::new(0.5, 0.3), Vec2::new(3.0, 0.3)),
            (Vec2::new(9.2, 0.0), Vec2::new(9.2, 6.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(2.0, 1.2)),
            (Vec2::new(-1.0, 2.0), Vec2::new(10.0, 2.0)),
        ];
        for (n, (p, w)) in [(9u8, nine), (4, dipped())] {
            let mut ts: Vec<f64> = (0..=200_000).map(|i| f64::from(i) / 200_000.0).collect();
            ts.extend((1..20_000).map(|i| f64::from(i) / 2e6));
            ts.extend((1..20_000).map(|i| 1.0 - f64::from(i) / 2e6));
            let pts: Vec<Vec2> = ts.iter().map(|t| point_at(n, &p, &w, *t)).collect();
            let mut sorted = ts.clone();
            sorted.sort_by(f64::total_cmp);
            let gap = sorted
                .windows(2)
                .map(|x| point_at(n, &p, &w, x[0]).dist(point_at(n, &p, &w, x[1])))
                .fold(0.0, f64::max);
            for (a, b) in segments {
                let d = b - a;
                let least = pts
                    .iter()
                    .map(|q| {
                        let t = ((*q - a).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                        q.dist(a + d * t)
                    })
                    .fold(f64::INFINITY, f64::min);
                for near in [1e-3, 0.05, 0.3, 1.0] {
                    if least <= near {
                        assert!(comes_near(n, &p, &w, a, b, near), "{n} {a:?} {b:?} {near}");
                    } else if least > near + gap {
                        assert!(!comes_near(n, &p, &w, a, b, near), "{n} {a:?} {b:?} {near}");
                    }
                }
            }
        }
    }

    /// #34064 (review): the cubic over (x, 0), (x + 1, 0), (x, 1), (x + 2, 0) with weights 10⁶,
    /// 10⁻⁶, 10⁻⁶, 1 leaves its start at `3 (w₁ / w₀) (p₁ − p₀) = (3·10⁻¹², 0)` for every x: a
    /// move leaves the derivative as it is. Taken about the origin, its homogeneous differences
    /// at x = 10⁶ cancelled to (0, 0). The cubic over (x − 10⁶, 0), (x − 10⁶, 1), (x − 1, 0),
    /// (x, 0) with weights 1, 10⁻⁶, 10⁻⁶, 10⁶ reaches its end at `3 (w₂ / w₃) (p₃ − p₂) =
    /// (3·10⁻¹², 0)` for every x: taken about its first control, 10⁶ from its end, that
    /// cancelled too (the review's case is x = 0).
    #[test]
    fn the_derivative_is_the_same_wherever_the_piece_lies() {
        for x in [0.0, -1e6, 1e3, 1e6] {
            let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
            p[..4].copy_from_slice(&[
                Vec2::new(x - 1e6, 0.0),
                Vec2::new(x - 1e6, 1.0),
                Vec2::new(x - 1.0, 0.0),
                Vec2::new(x, 0.0),
            ]);
            w[..4].copy_from_slice(&[1.0, 1e-6, 1e-6, 1e6]);
            let d = derivatives(3, &p, &w, 1.0, 1).unwrap();
            assert!(
                (d[0].x - 3e-12).abs() <= 1e-9 * 3e-12 && d[0].y.abs() <= 1e-9 * 3e-12,
                "end at {x}: {d:?}"
            );
        }
        for x in [0.0, 1e3, 1e6] {
            let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
            p[..4].copy_from_slice(&[
                Vec2::new(x, 0.0),
                Vec2::new(x + 1.0, 0.0),
                Vec2::new(x, 1.0),
                Vec2::new(x + 2.0, 0.0),
            ]);
            w[..4].copy_from_slice(&[1e6, 1e-6, 1e-6, 1.0]);
            let d = derivatives(3, &p, &w, 0.0, 1).unwrap();
            assert!(
                (d[0].x - 3e-12).abs() <= 1e-9 * 3e-12 && d[0].y.abs() <= 1e-9 * 3e-12,
                "{x}: {d:?}"
            );
        }
    }

    /// #34064 (review): a NaN weight gives no bounds (a minimum or maximum would pass over it).
    #[test]
    fn derivative_bounds_refuse_a_nan_weight() {
        assert!(derivative_bounds(&[Vec2::ZERO, Vec2::X], &[1.0, f64::NAN]).is_none());
        assert!(derivative_bounds(&[Vec2::ZERO, Vec2::X], &[1.0, 0.0]).is_none());
        assert!(derivative_bounds(&[Vec2::ZERO, Vec2::X], &[1.0, 2.0]).is_some());
    }

    /// A rational piece's box is where it turns, as a conic's is (#34336): the unit circle's third
    /// from (1/2, -√3/2) by (2, 0) to (1/2, √3/2), the conic of middle weight 1/2, raised to degree
    /// 4 ([`raised`]: the curve and its parameter unchanged), turns in x at (1, 0), so its box is
    /// [1/2, 1] × [-√3/2, √3/2]. Its weights scaled by `rⁱ` give the same curve ([`balanced`]'s
    /// Möbius map); with r = 1e-6 they span 1e24 and the turn moves to u = 1 / (1 + r), 1e-6 from
    /// the end, where the right half read from its own end keeps its digits. Turned a quarter (x,
    /// y → -y, x), y turns instead, at (0, 1): the box [-√3/2, √3/2] × [1/2, 1]. Every bound to
    /// round-off of coordinates of size 1, the same through [`Seg2Geom::bounds`].
    #[test]
    fn a_rational_pieces_bounds_are_where_it_turns() {
        let h = crate::det::sqrt(3.0) / 2.0;
        let (pts, wts) = raised(
            &[Vec2::new(0.5, -h), Vec2::new(2.0, 0.0), Vec2::new(0.5, h)],
            &[1.0, 0.5, 1.0],
            4,
        )
        .unwrap();
        let piece = |turn: bool, r: f64| {
            let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
            let mut scale = 1.0;
            for (i, (q, k)) in pts.iter().zip(&wts).enumerate() {
                p[i] = if turn { Vec2::new(-q.y, q.x) } else { *q };
                w[i] = k * scale;
                scale *= r;
            }
            (p, w)
        };
        for (turn, want) in [(false, [0.5, -h, 1.0, h]), (true, [-h, 0.5, h, 1.0])] {
            for r in [1.0, 1e-6] {
                let (p, w) = piece(turn, r);
                for b in [bounds(4, &p, &w), Seg2::Rational { n: 4, p, w }.bounds()] {
                    let got = [b.min.x, b.min.y, b.max.x, b.max.y];
                    assert!(
                        got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12),
                        "{turn} {r}: {got:?} {want:?}"
                    );
                }
            }
        }
    }

    /// #34064 (review): a rational piece's chords keep to their bound. The curve through the
    /// control points (0, 0), (0, 10), (10, 10), (10, 0) is 10√2 across, so the bound is 0.01, and
    /// every point of it (4001 even in its parameter, each looked for on all chords) lies within
    /// that of a chord. Its ends are the first and last corner exactly, no two corners are nearer
    /// than a hundredth of the bound, and a nearly straight piece still has 24 chords, as has the
    /// even kind. Other segments have none.
    #[test]
    fn a_rational_pieces_chords_keep_to_their_bound() {
        let piece = |q: [[f64; 2]; 4], k: [f64; 4]| {
            let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
            for (i, (at, weight)) in q.into_iter().zip(k).enumerate() {
                p[i] = Vec2::new(at[0], at[1]);
                w[i] = weight;
            }
            Seg2::Rational { n: 3, p, w }
        };
        let round = [[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]];
        let flat = [[0.0, 0.0], [3.0, 1e-3], [7.0, 1e-3], [10.0, 0.0]];
        for (q, k) in [
            (round, [1.0, 2.0, 2.0, 1.0]),
            (round, [1.0, 1.0, 8.0, 1.0]),
            (round, [1.0, 20.0, 20.0, 1.0]),
            (round, [1e-3, 1e3, 1e3, 1e-3]),
            (flat, [1.0, 2.0, 2.0, 1.0]),
        ] {
            let s = piece(q, k);
            let c = chord_points(&s).unwrap();
            assert!(c.len() > 24, "{k:?}: {}", c.len());
            assert_eq!((c[0], c[c.len() - 1]), (s.start(), s.end()));
            assert!(c.windows(2).all(|e| e[0].dist(e[1]) > 1e-4), "{k:?}");
            let off = |p: Vec2| {
                c.windows(2)
                    .map(|e| {
                        let d = e[1] - e[0];
                        let t = ((p - e[0]).dot(d) / d.dot(d)).clamp(0.0, 1.0);
                        p.dist(e[0] + d * t)
                    })
                    .fold(f64::INFINITY, f64::min)
            };
            let Seg2::Rational { n, p, w } = s else {
                panic!()
            };
            let most = (0..=4000)
                .map(|i| off(point_at(n, &p, &w, f64::from(i) / 4000.0)))
                .fold(0.0, f64::max);
            assert!(most <= 0.01, "{k:?}: {most}");
            let even = even_chord_points(&s).unwrap();
            assert_eq!(even.len(), 25);
            assert!(even[12].dist(point_at(n, &p, &w, 0.5)) < 1e-12);
        }
        let line = Seg2::Line {
            a: Vec2::ZERO,
            b: Vec2::X,
        };
        assert!(chord_points(&line).is_none() && even_chord_points(&line).is_none());
    }
}
