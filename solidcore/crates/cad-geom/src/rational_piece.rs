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
pub fn homogeneous(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL]) -> Vec<Homogeneous> {
    p.iter().zip(w).take(degree(n) + 1).map(|(q, k)| [q.x * k, q.y * k, *k]).collect()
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
    [a[0] * u + b[0] * t, a[1] * u + b[1] * t, a[2] * u + b[2] * t]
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
        row = row.windows(2).map(|x| if let [a, b] = x { lerp(*a, *b, t) } else { [0.0; 3] }).collect();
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
pub fn split_at(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL], t: f64) -> Option<(Seg2, Seg2)> {
    let (_, left, right) = casteljau(&homogeneous(n, p, w), t);
    Some((from_homogeneous(&left)?, from_homogeneous(&right)?))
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
pub fn derivatives(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL], t: f64, order: usize) -> Option<Vec<Vec2>> {
    if !t.is_finite() || order > MAX_ORDER {
        return None;
    }
    // hd[j] = the j-th derivative of the homogeneous curve at t (zero past the degree).
    let mut c = homogeneous(n, p, w);
    let mut hd = Vec::new();
    for _ in 0..=order {
        if c.is_empty() {
            hd.push([0.0; 3]);
            continue;
        }
        hd.push(casteljau(&c, t).0);
        let m = (c.len() - 1) as f64;
        c = c.windows(2).map(|x| if let [a, b] = x { [(b[0] - a[0]) * m, (b[1] - a[1]) * m, (b[2] - a[2]) * m] } else { [0.0; 3] }).collect();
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
        diffs = diffs.windows(2).map(|x| if let [a, b] = x { *b - *a } else { Vec2::ZERO }).collect();
        *slot = factor * diffs.iter().map(|d| d.len()).fold(0.0, f64::max);
    }
    out
}

/// Bounds on the size of the derivatives 1 to 4 on `[0, 1]` of the rational Bézier over `p`
/// with weights `w`: about `a = p_0`, `(C − a) d = N` with `N = Σ w_i (p_i − a) B_i` and `d =
/// Σ w_i B_i`, so Leibniz's rule gives `C^(k) d = N^(k) − Σ_(j=1..k) C(k, j) d^(j) C^(k−j)`;
/// `|C − a|` is at most the farthest control from `a` (positive weights keep the curve in their
/// hull), the polynomials' derivatives are bounded by [`polynomial_bounds`], and `d` is at least
/// the least weight (a convex combination of them). `None` for a weight that is not positive or
/// lengths that differ.
pub fn derivative_bounds(p: &[Vec2], w: &[f64]) -> Option<[f64; 4]> {
    let a = *p.first()?;
    let dmin = w.iter().copied().fold(f64::INFINITY, f64::min);
    if !(dmin > 0.0 && dmin.is_finite()) || p.len() != w.len() {
        return None;
    }
    let num: Vec<Vec2> = p.iter().zip(w).map(|(q, k)| (*q - a) * *k).collect();
    let den: Vec<Vec2> = w.iter().map(|k| Vec2::new(*k, 0.0)).collect();
    let (nb, db) = (polynomial_bounds(&num), polynomial_bounds(&den));
    let mut c = [p.iter().map(|q| (*q - a).len()).fold(0.0, f64::max), 0.0, 0.0, 0.0, 0.0];
    for k in 1..=4usize {
        let mut s = nb.get(k - 1).copied().unwrap_or(0.0);
        for j in 1..=k {
            s += binom(k, j) * db.get(j - 1).copied().unwrap_or(0.0) * c.get(k - j).copied().unwrap_or(0.0);
        }
        if let Some(slot) = c.get_mut(k) {
            *slot = s / dmin;
        }
    }
    let [_, b1, b2, b3, b4] = c;
    [b1, b2, b3, b4].iter().all(|x| x.is_finite()).then_some([b1, b2, b3, b4])
}

/// The weights `w` (degree `n = w.len() - 1`, all positive) reparametrised so that both end
/// weights are 1, the curve unchanged: `w_i' = w_i r^i / w_0` with `r = (w_0 / w_n)^(1/n)` (the
/// rational Bézier's Möbius reparametrisation scales `w_i` by `r^i`, and a common factor
/// changes nothing), so `w_0' = 1` and `w_n' = w_n (w_0 / w_n) / w_0 = 1`. `None` for fewer than
/// two weights or one that is not positive and finite.
pub fn end_weights_one(w: &[f64]) -> Option<Vec<f64>> {
    let (&first, &last) = (w.first()?, w.last()?);
    let n = w.len().checked_sub(1).filter(|n| *n > 0)?;
    if !w.iter().all(|k| k.is_finite() && *k > 0.0) {
        return None;
    }
    let r = (first / last).powf(1.0 / n as f64);
    let out: Vec<f64> = w.iter().enumerate().map(|(i, k)| if i == 0 || i == n { 1.0 } else { k * r.powi(i as i32) / first }).collect();
    out.iter().all(|k| k.is_finite() && *k > 0.0).then_some(out)
}

/// The numerator `N = A' W - A W'` of the derivative of the scalar quotient `A / W`, `A` and `W`
/// given by their Bernstein coefficients of one degree `p` (`a` and `w`), as Bernstein
/// coefficients of degree `2p - 2`; and the size of the terms each was summed from (for its
/// rounding). Its sign is the quotient's slope's wherever `W > 0`, so its roots are where a
/// coordinate of a rational piece (`a_i = w_i x_i`) turns. From `B_i' = B_i (i / t - (p - i) /
/// (1 - t))`, `B_i' B_j - B_i B_j' = (i - j) B_i B_j / (t (1 - t))`, and `B_i B_j / (t (1 - t)) =
/// C(p, i) C(p, j) / C(2p - 2, i + j - 1) B_(i+j-1)` for `1 <= i + j <= 2p - 1`; pairing `(i, j)`
/// with `(j, i)`, `N_k = Σ_(i > j, i + j = k + 1) (i - j) C(p, i) C(p, j) / C(2p - 2, k) (a_i
/// w_j - a_j w_i)`. Empty for a degree below 1 or lengths that differ.
pub fn quotient_slope(a: &[f64], w: &[f64]) -> (Vec<f64>, f64) {
    let p = a.len().saturating_sub(1);
    if p == 0 || a.len() != w.len() {
        return (Vec::new(), 0.0);
    }
    let m = 2 * p - 2;
    let mut size = 0.0f64;
    let coefficients = (0..=m)
        .map(|k| {
            let (mut sum, mut mag) = (0.0, 0.0);
            for i in 0..=p {
                let Some(j) = (k + 1).checked_sub(i).filter(|&j| j < i) else { continue };
                let (Some(ai), Some(aj), Some(wi), Some(wj)) = (a.get(i), a.get(j), w.get(i), w.get(j)) else { continue };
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
        let (a, apex, b) = (Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0));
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
        assert!(d.dist(Vec2::new(0.0, 10.0 * std::f64::consts::SQRT_2)) < 1e-12, "{d:?}");
        // The speed's square on the circle: x · x' = 0 everywhere, the first derivatives agree
        // with derivatives(), and the second derivative points inward (x · x'' = −|x'|²).
        for i in 1..8 {
            let t = f64::from(i) / 8.0;
            let ds = s.derivatives(t, 2).unwrap();
            let x = s.point_at(t);
            assert!(x.dot(ds[0]).abs() < 1e-10, "{t}");
            assert!((x.dot(ds[1]) + ds[0].dot(ds[0])).abs() < 1e-9 * ds[0].dot(ds[0]), "{t}");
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
            assert!(s.reversed().point_at(t).dist(s.point_at(1.0 - t)) < 1e-12, "{t}");
        }
        let area = std::f64::consts::FRAC_PI_4 * 100.0;
        // Green's term of the arc: the quarter disc's area (the chords from the origin add none).
        assert!((s.area_term() - area).abs() < 1e-9 * area, "{}", s.area_term());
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
        let Seg2::Rational { n: degree, p, w: k } = quarter() else { panic!("a rational piece") };
        let h = homogeneous(degree, &p, &k);
        let (a, k): (Vec<f64>, Vec<f64>) = h.iter().map(|q| (q[0], q[2])).unzip();
        let (n, size) = quotient_slope(&a, &k);
        assert_eq!(n.len(), 5);
        assert!(size > 0.0 && n.iter().skip(1).take(3).all(|c| *c < 0.0), "{n:?}");
    }

    /// End weights made 1 keep the curve: the raised quarter circle with its weights scaled by
    /// 3 and by 2^i (a Möbius reparametrisation) comes back on its circle of radius 10, its end
    /// weights 1, and its middle weights equal (the curve is symmetric).
    #[test]
    fn end_weights_one_keeps_the_curve() {
        let Seg2::Rational { n, p, w } = quarter() else { panic!("a rational piece") };
        let mut skewed = w;
        for (i, k) in skewed.iter_mut().take(4).enumerate() {
            *k *= 3.0 * 2f64.powi(i as i32);
        }
        let back = end_weights_one(&skewed[..4]).unwrap();
        assert_eq!((back[0], back[3]), (1.0, 1.0));
        assert!((back[1] - w[1]).abs() < 1e-14 && (back[2] - w[2]).abs() < 1e-14, "{back:?}");
        let mut k = [0.0; MAX_BEZIER_CTRL];
        k[..4].copy_from_slice(&back);
        let s = Seg2::Rational { n, p, w: k };
        for i in 0..=16 {
            assert!((s.point_at(f64::from(i) / 16.0).len() - 10.0).abs() < 1e-12);
        }
        assert!(end_weights_one(&[1.0]).is_none() && end_weights_one(&[1.0, 0.0]).is_none());
    }

    /// The pre-review's counterexample to the old chord count: controls (3.196, 3.831),
    /// (5.803, 9.188), (3.999, 8.800), (7.586, 1.523) with weights 1, 1, 20, 1, whose second
    /// derivative reaches past the old estimate. The Leibniz bound holds it at every sample (the
    /// second derivative by central differences, step 1e-4, within 1e-3 of its size), and the
    /// polyline of `chords` pieces stays within `tol` of the curve at each chord's middle.
    #[test]
    fn the_chord_count_holds_a_sharp_weight() {
        let pts = [Vec2::new(3.196, 3.831), Vec2::new(5.803, 9.188), Vec2::new(3.999, 8.800), Vec2::new(7.586, 1.523)];
        let (mut p, mut w) = ([Vec2::ZERO; MAX_BEZIER_CTRL], [0.0; MAX_BEZIER_CTRL]);
        p[..4].copy_from_slice(&pts);
        w[..4].copy_from_slice(&[1.0, 1.0, 20.0, 1.0]);
        let [_, d2, ..] = derivative_bounds(&pts, &w[..4]).unwrap();
        let h = 1e-4;
        for i in 1..1000 {
            let t = f64::from(i) / 1000.0;
            let second = (point_at(3, &p, &w, t + h) - point_at(3, &p, &w, t) * 2.0 + point_at(3, &p, &w, t - h)) / (h * h);
            assert!(second.len() <= d2 * (1.0 + 1e-3), "{t}: {} over {d2}", second.len());
        }
        let tol = 1e-3;
        let k = chords(3, &p, &w, tol).ceil() as usize;
        for i in 0..k {
            let (t0, t1) = (i as f64 / k as f64, (i + 1) as f64 / k as f64);
            let (a, b, m) = (point_at(3, &p, &w, t0), point_at(3, &p, &w, t1), point_at(3, &p, &w, 0.5 * (t0 + t1)));
            assert!((m - (a + b) * 0.5).len() <= tol, "chord {i} of {k}");
        }
    }
}
