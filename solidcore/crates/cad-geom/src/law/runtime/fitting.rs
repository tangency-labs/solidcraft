//! One open B-spline face from three independent bounded expressions.
//! Dyadic knots allow exact parameter subdivision and midpoint knot insertion.
use super::{Surface, Taylor4};
use crate::{
    interval::Ivl as I,
    law::{Patch, SplineFace, fit::spline},
};

const Z: I = I::new(0., 0.);
const ONE: I = I::new(1., 1.);
type Point = [I; 3];
type Block = [[Point; 4]; 4];
type Domain = [[I; 2]; 2];

/// A checked, open tensor cubic in the original patch orientation.
pub struct Fit {
    /// One clamped net in normalized parameters.
    pub face: SplineFace,
    /// Upper bound on pointwise Euclidean distance, in mm, before B-rep construction.
    pub position_bound: f64,
    /// Number of spans on each axis.
    pub spans: u16,
}

/// What prevented release of a fitted sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FitError {
    /// Requested tolerance must be positive and finite.
    Tolerance,
    /// No supported global projection proved both charts regular and one-to-one.
    Projection,
    /// Could not bound an evaluation or construct finite controls.
    Numeric,
    /// Position bound at the last resolution still exceeds the requested tolerance.
    Accuracy(f64),
}

impl Surface<'_, '_> {
    /// Fit with up to 32 × 32 spans, rechecking the current coefficient values.
    /// This sufficient test can refuse valid folded-over projections, including
    /// closed surfaces. No sampling fallback releases an unverified face.
    pub fn fit(&self, tolerance: f64) -> Result<Fit, FitError> {
        if !tolerance.is_finite() || tolerance <= 0. {
            return Err(FitError::Tolerance);
        }
        let corners = [[-1, -1, 0], [1, -1, 0], [1, 1, 0], [-1, 1, 0]];
        let mut reason = FitError::Numeric;
        for spans in [1u16, 2, 4, 8, 16, 32] {
            let Ok(face) = spline(self, corners, self.domain(), [spans; 2], false) else {
                return Err(FitError::Numeric);
            };
            match check(self, &face, spans, tolerance) {
                Ok(position_bound) => {
                    return Ok(Fit {
                        face,
                        position_bound,
                        spans,
                    });
                }
                Err(e) => reason = e,
            }
        }
        Err(reason)
    }
}

// For an entire segment in parameter space, whichever parameter changes most
// has a coordinate strictly monotone along that segment. Keep the same sign
// and coordinate across every cell, on both the source and the fitted patch.
// This also rules out a zero tangent in any direction.
fn directions(d: Point, cross: Point) -> u8 {
    let mut mask = 0;
    for (i, (a, b)) in d.into_iter().zip(cross).enumerate() {
        if a.is_finite() && b.is_finite() {
            if a.lo > b.mag() {
                mask |= 1 << (2 * i);
            }
            if a.hi < -b.mag() {
                mask |= 2 << (2 * i);
            }
        }
    }
    mask
}

// Insert one knot into each double interior knot of a uniform cubic.
fn extract<T: Copy>(
    i: usize,
    n: usize,
    at: impl Fn(usize) -> Option<T>,
    mid: impl Fn(T, T) -> T,
) -> Option<[T; 4]> {
    let j = 2 * i;
    let [a, b, c, d] = [at(j)?, at(j + 1)?, at(j + 2)?, at(j + 3)?];
    Some([
        if i == 0 { a } else { mid(a, b) },
        b,
        c,
        if i + 1 == n { d } else { mid(c, d) },
    ])
}

fn combine<T, const N: usize>(mut a: [T; N], b: [T; N], f: impl Fn(T, T) -> T) -> [T; N]
where
    T: Copy,
{
    for (x, y) in a.iter_mut().zip(b) {
        *x = f(*x, y);
    }
    a
}

fn block(face: &SplineFace, i: usize, j: usize, n: usize) -> Option<Block> {
    let mid = |a: Point, b: Point| combine(a, b, |x, y| (x + y) * I::from(0.5));
    extract(
        i,
        n,
        |k| {
            let row = face.points.get(k)?;
            extract(j, n, |l| row.get(l).map(|p| p.map(I::from)), mid)
        },
        |a, b| combine(a, b, mid),
    )
}

fn check(
    chart: &impl Patch,
    face: &SplineFace,
    spans: u16,
    tolerance: f64,
) -> Result<f64, FitError> {
    let mut masks = [63u8; 2];
    let mut worst = 0.0_f64;
    for i in 0..spans {
        for j in 0..spans {
            let net = block(face, i.into(), j.into(), spans.into()).ok_or(FitError::Numeric)?;
            let [ud, vd] = chart.domain();
            let dom = [(ud, i), (vd, j)].map(|(range, index)| {
                let [a, b] = range.map(I::from);
                [index, index + 1].map(|s| a + (b - a) * I::from(f64::from(s) / f64::from(spans)))
            });
            let [u, v] = [0, 1].map(|axis| {
                let [x, y] = [(dom[0], 0), (dom[1], 1)].map(|([a, b], k)| {
                    Taylor4([a.hull(b), if axis == k { b - a } else { Z }, Z, Z, Z])
                });
                chart.formula(x, y).map_err(|_| FitError::Numeric)
            });
            let (u, v) = (u?, v?);
            let (du, dv) = (u.map(|p| p.0[1]), v.map(|p| p.0[1]));
            let (su, sv) = (
                derivative(&net),
                derivative(&[
                    net.map(|r| r[0]),
                    net.map(|r| r[1]),
                    net.map(|r| r[2]),
                    net.map(|r| r[3]),
                ]),
            );
            masks[0] &= directions(du, dv) & directions(su, sv);
            masks[1] &= directions(dv, du) & directions(sv, su);
            if masks.contains(&0) {
                return Err(FitError::Projection);
            }
            let bound = distance(chart, dom, &net, u, v)?;
            if bound > tolerance {
                return Err(FitError::Accuracy(bound));
            }
            worst = worst.max(bound);
        }
    }
    Ok(worst)
}

// The spline's normalized partial is in the convex hull of these differences.
fn derivative(net: &Block) -> Point {
    let mut range = combine(net[1][0], net[0][0], |x, y| x - y);
    for (a, b) in net.iter().zip(net.iter().skip(1)) {
        for (p, q) in a.iter().zip(b) {
            range = combine(range, combine(*q, *p, |x, y| x - y), I::hull);
        }
    }
    range.map(|x| I::from(3.) * x)
}

fn curve([a, b, c, d]: [Point; 4], t: I) -> Point {
    let s = ONE - t;
    let left = combine(a, b, |x, y| s * x + I::from(3.) * t * y);
    let right = combine(c, d, |x, y| I::from(3.) * s * x + t * y);
    combine(left, right, |x, y| s * s * x + t * t * y)
}

// Interpolate the residual at 0, 1/4, 3/4, 1 in each direction. The
// one-dimensional Lebesgue constant is <= 2 and the absolute nodal
// product <= 1/64. Bound the interpolant by four times the nodal maximum.
// Apply (1-Lu) + Lu(1-Lv) to the residual. The cubic's fourth partials
// vanish within a cell. Taylor coefficients already include 1/4!.
fn distance(
    chart: &impl Patch,
    [[a, b], [c, d]]: Domain,
    net: &Block,
    u: [Taylor4; 3],
    v: [Taylor4; 3],
) -> Result<f64, FitError> {
    let mut residual = [Z; 3];
    let nodes = [0., 0.25, 0.75, 1.].map(I::from);
    for s in nodes {
        for t in nodes {
            let p = chart
                .formula(a + (b - a) * s, c + (d - c) * t)
                .map_err(|_| FitError::Numeric)?;
            let q = curve(net.map(|row| curve(row, t)), s);
            for (range, (a, b)) in residual.iter_mut().zip(p.into_iter().zip(q)) {
                let r = a - b;
                if !r.is_finite() {
                    return Err(FitError::Numeric);
                }
                *range = range.hull(r);
            }
        }
    }
    let mut sq = Z;
    for (error, (a, b)) in residual.into_iter().zip(u.into_iter().zip(v)) {
        let m = I::from(a.0[4].mag());
        let n = I::from(b.0[4].mag());
        let r = I::from(4.) * I::from(error.mag()) + (m + I::from(2.) * n) * I::from(1. / 64.);
        sq = sq + r.square();
    }
    let upper = sq.sqrt_ulp().hi;
    upper.is_finite().then_some(upper).ok_or(FitError::Numeric)
}

impl super::Law<'_, 1, 3> {
    /// Check the entire t domain and all permitted coefficient values before
    /// fitting a differentiable spline, including the two endpoints.
    pub fn validate_curve(&self) -> Result<(), super::ValidationError> {
        self.validate_for(true)
    }

    /// Uniform parameter stations, including both exact domain limits.
    /// The sketch interpolator needs one more point than cubic pieces.
    pub fn curve_points(&self, count: usize) -> Result<Vec<[f64; 3]>, super::Error> {
        if !(2..=500).contains(&count) {
            return Err(super::Error::Dimension);
        }
        let [[a, b]] = self.domain;
        let mut points = vec![self.point([a])?];
        for i in 1..count - 1 {
            let s = i as f64 / (count - 1) as f64;
            points.push(self.point([a + (b - a) * s])?);
        }
        points.push(self.point([b])?);
        Ok(points)
    }

    /// Bound distance to the actual cubic Bezier pieces returned by the
    /// sketch interpolator. Piece i corresponds to the ith equal part of
    /// the t interval, even when the spline uses nonuniform knots.
    /// This bounds both directions, including endpoint snapping on loops.
    /// No tangent, closure or self-intersection claim follows from it.
    pub fn curve_bound(&self, pieces: &[[[f64; 3]; 4]]) -> Result<f64, FitError> {
        if !(1..500).contains(&pieces.len()) {
            return Err(FitError::Numeric);
        }
        let [[lo, hi]] = self.domain.map(|range| range.map(I::from));
        let step = (hi - lo) / I::from(pieces.len() as f64);
        let mut worst = 0.0_f64;
        for (index, piece) in pieces.iter().enumerate() {
            if piece.iter().flatten().any(|x| !x.is_finite()) {
                return Err(FitError::Numeric);
            }
            let a = lo + I::from(index as f64) * step;
            let t = Taylor4([a.hull(a + step), step, Z, Z, Z]);
            let derivatives = self
                .evaluate(
                    [t],
                    |i| self.parameters.get(i).map(|p| Taylor4::from(p.value)),
                    true,
                )
                .map_err(|_| FitError::Numeric)?;
            let net = piece.map(|p| p.map(I::from));
            let mut residual = [Z; 3];
            // Same interpolation remainder as distance(), in one variable.
            // The fitted cubic contributes no fourth derivative.
            for s in [0., 0.25, 0.75, 1.].map(I::from) {
                let p = self
                    .evaluate(
                        [a + s * step],
                        |i| self.parameters.get(i).map(|p| I::from(p.value)),
                        true,
                    )
                    .map_err(|_| FitError::Numeric)?;
                for (r, (x, y)) in residual.iter_mut().zip(p.into_iter().zip(curve(net, s))) {
                    let e = x - y;
                    if !e.is_finite() {
                        return Err(FitError::Numeric);
                    }
                    *r = r.hull(e);
                }
            }
            let mut sq = Z;
            for (r, d) in residual.into_iter().zip(derivatives) {
                let err =
                    I::from(2.) * I::from(r.mag()) + I::from(d.0[4].mag()) * I::from(1. / 64.);
                sq = sq + err.square();
            }
            let bound = sq.sqrt_ulp().hi;
            if !bound.is_finite() {
                return Err(FitError::Numeric);
            }
            worst = worst.max(bound);
        }
        Ok(worst)
    }
}
