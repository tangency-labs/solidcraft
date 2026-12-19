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

/// How many chords (fractional) keep a polyline of the piece within `tol` of it: the polynomial
/// bound on the homogeneous control points' second differences, divided by the smallest weight
/// (the curve is the homogeneous curve divided by a weight sum at least the smallest weight), and
/// raised by the ratio of the largest weight to the smallest for the quotient's own bend.
pub fn chords(n: u8, p: &[Vec2; MAX_BEZIER_CTRL], w: &[f64; MAX_BEZIER_CTRL], tol: f64) -> f64 {
    let k = degree(n);
    let used = w.get(..=k).unwrap_or(w);
    let (lo, hi) = used.iter().fold((f64::INFINITY, 0.0f64), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
    let pts = p.get(..=k).unwrap_or(p);
    let second = pts
        .windows(3)
        .map(|x| if let [a, b, c] = x { (*a - *b * 2.0 + *c).len() } else { 0.0 })
        .fold(0.0, f64::max);
    let reach = pts.iter().map(|q| (*q - pts.first().copied().unwrap_or(Vec2::ZERO)).len()).fold(0.0, f64::max);
    let d2 = (second + reach) * (k * k) as f64 * (hi / lo).powi(2);
    (d2 / (8.0 * tol)).sqrt()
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
}
