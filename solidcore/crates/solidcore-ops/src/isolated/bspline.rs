//! Homogeneous B-spline points and the piece of a spline or Bézier curve on an interval (Boehm
//! knot insertion, de Casteljau), in floating point.

use std::ops::{Add, Mul};

/// A spline that cannot be cut: its counts or interval do not fit.
#[derive(Debug)]
pub struct Invalid;

type R<T> = Result<T, Invalid>;

/// Most knots a spline may have.
const MAX_KNOTS: usize = 1 << 14;
/// Ulps of the domain's magnitude a parameter may lie past a spline's domain end and still be
/// that end: the rounding of an affine step.
const DOMAIN_ROUNDING: f64 = 8.0;

/// A homogeneous control point `(x·w, y·w, z·w, w)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HPoint {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

impl HPoint {
    const ZERO: HPoint = HPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };
}

impl Add for HPoint {
    type Output = HPoint;
    fn add(self, o: HPoint) -> HPoint {
        HPoint {
            x: self.x + o.x,
            y: self.y + o.y,
            z: self.z + o.z,
            w: self.w + o.w,
        }
    }
}

impl Mul<f64> for HPoint {
    type Output = HPoint;
    fn mul(self, k: f64) -> HPoint {
        HPoint {
            x: self.x * k,
            y: self.y * k,
            z: self.z * k,
            w: self.w * k,
        }
    }
}

fn check_knots(knots: &[f64]) -> R<()> {
    if knots.len() > MAX_KNOTS
        || knots.iter().any(|k| !k.is_finite())
        || knots.windows(2).any(|w| matches!(w, [a, b] if b < a))
    {
        return Err(Invalid);
    }
    Ok(())
}

/// The span index `k` with `knots[k] ≤ u < knots[k+1]` among `p ≤ k < n`, the last span closed
/// at the domain end (NURBS Book A2.1).
fn find_span(knots: &[f64], p: usize, n: usize, u: f64) -> Option<usize> {
    if n <= p || knots.len() != n + p + 1 || !u.is_finite() {
        return None;
    }
    let (lo, hi) = (*knots.get(p)?, *knots.get(n)?);
    let slack = DOMAIN_ROUNDING * f64::EPSILON * lo.abs().max(hi.abs()).max(1.0);
    if u < lo - slack || u > hi + slack {
        return None;
    }
    let u = u.clamp(lo, hi);
    let mut k = if u >= hi {
        n - 1
    } else {
        let below = knots.get(p..n)?.partition_point(|&x| x <= u);
        p + below.checked_sub(1)?
    };
    while k > p && !(knots.get(k)? < knots.get(k + 1)?) {
        k -= 1;
    }
    Some(k)
}

/// Insert the knot `u` once into a B-spline of degree `p` (Boehm; NURBS Book A5.1).
fn insert_knot(p: usize, knots: &[f64], ctrl: &[HPoint], u: f64) -> R<(Vec<f64>, Vec<HPoint>)> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 || knots.len() >= MAX_KNOTS {
        return Err(Invalid);
    }
    check_knots(knots)?;
    let k = find_span(knots, p, n, u).ok_or(Invalid)?;
    let kn = |i: usize| knots.get(i).copied().unwrap_or(0.0);
    let pt = |i: usize| ctrl.get(i).copied().unwrap_or(HPoint::ZERO);
    let mut q = Vec::with_capacity(n + 1);
    for i in 0..=n {
        q.push(if i + p <= k {
            pt(i)
        } else if i > k {
            pt(i - 1)
        } else if kn(i + p) > kn(i) {
            let den = kn(i + p) - kn(i);
            let (alpha, beta) = ((u - kn(i)) / den, (kn(i + p) - u) / den);
            pt(i) * alpha + pt(i - 1) * beta
        } else {
            pt(i)
        });
    }
    let mut nk = knots.to_vec();
    nk.insert(k + 1, u);
    Ok((nk, q))
}

/// The piece of a B-spline (degree `p`) on `[a, b]` within its domain, as a clamped B-spline
/// whose domain is exactly `[a, b]`.
pub fn segment(
    p: usize,
    knots: &[f64],
    ctrl: &[HPoint],
    a: f64,
    b: f64,
) -> R<(Vec<f64>, Vec<HPoint>)> {
    let n = ctrl.len();
    if n <= p || knots.len() != n + p + 1 {
        return Err(Invalid);
    }
    let (lo, hi) = (
        knots.get(p).copied().unwrap_or(f64::NAN),
        knots.get(n).copied().unwrap_or(f64::NAN),
    );
    if !(lo <= a && a < b && b <= hi) {
        return Err(Invalid);
    }
    let (mut k, mut c) = (knots.to_vec(), ctrl.to_vec());
    for t in [a, b] {
        for _ in 0..p {
            if k.iter().filter(|&&x| x == t).count() >= p {
                break;
            }
            (k, c) = insert_knot(p, &k, &c, t)?;
        }
    }
    let j0 = k
        .iter()
        .rposition(|&x| x == a)
        .filter(|&j| j >= p)
        .ok_or(Invalid)?;
    let j1 = k
        .iter()
        .position(|&x| x == b)
        .filter(|&j| j > j0)
        .ok_or(Invalid)?;
    let points = c.get(j0 - p..j1).ok_or(Invalid)?.to_vec();
    let inner = k.get(j0 + 1..j1).ok_or(Invalid)?;
    let mut out = Vec::with_capacity(inner.len() + 2 * p + 2);
    out.extend(std::iter::repeat_n(a, p + 1));
    out.extend_from_slice(inner);
    out.extend(std::iter::repeat_n(b, p + 1));
    if out.len() != points.len() + p + 1 {
        return Err(Invalid);
    }
    Ok((out, points))
}

/// The control points of the piece of a Bézier curve over `[a, b] ⊂ [0, 1]` (two de Casteljau
/// subdivisions).
pub fn bezier_segment(ctrl: &[HPoint], a: f64, b: f64) -> R<Vec<HPoint>> {
    if !(a.is_finite() && b.is_finite() && 0.0 <= a && a < b && b <= 1.0) {
        return Err(Invalid);
    }
    let left = subdivide(ctrl, b).0;
    Ok(subdivide(&left, a / b).1)
}

/// Split a Bézier curve at `x` (de Casteljau): control points of `[0, x]` and `[x, 1]`.
fn subdivide(ctrl: &[HPoint], x: f64) -> (Vec<HPoint>, Vec<HPoint>) {
    let mut left = Vec::with_capacity(ctrl.len());
    let mut right = Vec::with_capacity(ctrl.len());
    let mut pts = ctrl.to_vec();
    while let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
        left.push(f);
        right.push(l);
        pts = pts
            .windows(2)
            .map(|w| {
                if let [a, b] = w {
                    *a * (1.0 - x) + *b * x
                } else {
                    HPoint::ZERO
                }
            })
            .collect();
    }
    right.reverse();
    (left, right)
}
