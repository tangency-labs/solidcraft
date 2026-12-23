//! Rational Bézier curves in space on plain numbers: the homogeneous control point ([`HPoint`]),
//! de Casteljau evaluation and splitting ([`bezier_point`], [`split`]), and the span a sweep path
//! follows ([`SpaceBezier`]: its point, derivative, length by Gauss–Legendre, the point a share
//! of the way along it by length, and its polyline within a tolerance).
//!
//! One implementation for every kernel and application: the kernel interface's path span holds a
//! [`SpaceBezier`], and the code moved here unchanged, operation for operation, so its results are
//! bit-identical (pinned in the tests below).
//!
//! Reference: Piegl & Tiller, *The NURBS Book* (2nd ed.), §1.4 (de Casteljau).

use std::ops::{Add, AddAssign, Mul, Sub};

use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Vec3};

/// A homogeneous control point `(x·w, y·w, z·w, w)`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HPoint {
    /// x·w.
    pub x: f64,
    /// y·w.
    pub y: f64,
    /// z·w.
    pub z: f64,
    /// The weight.
    pub w: f64,
}

impl HPoint {
    /// All zero, weight included (no point).
    pub const ZERO: HPoint = HPoint {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    };

    /// The point `p` with weight `w`.
    pub fn weighted(p: Vec3, w: f64) -> HPoint {
        HPoint {
            x: p.x * w,
            y: p.y * w,
            z: p.z * w,
            w,
        }
    }
    /// The Cartesian point, if the weight is usable.
    pub fn project(self) -> Option<Vec3> {
        let p = Vec3::new(self.x / self.w, self.y / self.w, self.z / self.w);
        (self.w.abs() > f64::MIN_POSITIVE && p.is_finite()).then_some(p)
    }
    /// The weighted coordinates `(x·w, y·w, z·w)`.
    pub fn xyz(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
    /// Whether every coordinate and the weight are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }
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
impl Sub for HPoint {
    type Output = HPoint;
    fn sub(self, o: HPoint) -> HPoint {
        HPoint {
            x: self.x - o.x,
            y: self.y - o.y,
            z: self.z - o.z,
            w: self.w - o.w,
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
impl AddAssign for HPoint {
    fn add_assign(&mut self, o: HPoint) {
        *self = *self + o;
    }
}

/// A Bézier curve's point at `x ∈ [0, 1]` (de Casteljau, NURBS Book §1.4).
pub fn bezier_point(ctrl: &[HPoint], x: f64) -> HPoint {
    split(ctrl, x).0.last().copied().unwrap_or(HPoint::ZERO)
}

/// Split a Bézier curve at `x` (de Casteljau): control points of `[0, x]` and `[x, 1]`.
pub fn split(ctrl: &[HPoint], x: f64) -> (Vec<HPoint>, Vec<HPoint>) {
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

use crate::sketch::{len3 as len, unit3 as normalized};

/// A rational Bézier span in space (a sweep path's free-form segment): degree
/// 1…[`MAX_BEZIER_DEGREE`], homogeneous control points `(x·w, y·w, z·w, w)` with positive weights,
/// on 0…1. A drawn 3D spline's spans are cubics of weight one; an edge's NURBS curve and an
/// ellipse are spans of their degree, exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpaceBezier {
    n: u8,
    p: [HPoint; MAX_BEZIER_CTRL],
}

/// Pieces a span's length is integrated over (8-point Gauss–Legendre on each).
const LENGTH_PIECES: usize = 16;

/// Nodes and weights of the 8-point Gauss–Legendre rule on [-1, 1].
const GAUSS_8: [(f64, f64); 8] = [
    (-0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
    (-0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (-0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_47),
    (0.960_289_856_497_536_2, 0.101_228_536_290_376_26),
];

impl SpaceBezier {
    /// The span over `ctrl` (2…[`MAX_BEZIER_CTRL`] finite homogeneous points, positive weights).
    pub fn new(ctrl: &[HPoint]) -> Option<SpaceBezier> {
        let n = u8::try_from(ctrl.len().checked_sub(1)?).ok()?;
        if !(1..=MAX_BEZIER_DEGREE as u8).contains(&n)
            || ctrl
                .iter()
                .any(|q| !q.is_finite() || q.w.is_nan() || q.w <= 0.0)
        {
            return None;
        }
        let mut p = [HPoint::ZERO; MAX_BEZIER_CTRL];
        p.get_mut(..ctrl.len())?.copy_from_slice(ctrl);
        Some(SpaceBezier { n, p })
    }

    /// The cubic over `p` (weights one).
    pub fn cubic(p: [Vec3; 4]) -> Option<SpaceBezier> {
        SpaceBezier::new(&p.map(|q| HPoint::weighted(q, 1.0)))
    }

    /// Its degree (1…[`MAX_BEZIER_DEGREE`]).
    pub fn degree(&self) -> usize {
        usize::from(self.n)
    }

    /// The homogeneous control points.
    pub fn ctrl(&self) -> &[HPoint] {
        self.p.get(..=self.degree()).unwrap_or(&[])
    }

    /// The point at `x` (0…1).
    pub fn point(&self, x: f64) -> Option<Vec3> {
        bezier_point(self.ctrl(), x).project()
    }

    /// Its first control point (the origin if that has no point).
    pub fn start(&self) -> Vec3 {
        self.ctrl()
            .first()
            .and_then(|q| q.project())
            .unwrap_or_default()
    }

    /// Its last control point (the origin if that has no point).
    pub fn end(&self) -> Vec3 {
        self.ctrl()
            .last()
            .and_then(|q| q.project())
            .unwrap_or_default()
    }

    /// Its vector area ½∫ (r − `about`) × r′, by 8-point Gauss–Legendre on each of
    /// [`LENGTH_PIECES`] pieces: exact to rounding for a polynomial span of degree up to 8 (the
    /// integrand's degree is at most twice the span's less one), and for a span in a plane
    /// square to that plane however it is weighted, since every sample is. The vector areas of a
    /// closed chain of spans, about one point, add up to the area it encloses along its normal.
    pub fn vector_area(&self, about: Vec3) -> Option<Vec3> {
        let mut sum = Vec3::new(0.0, 0.0, 0.0);
        for i in 0..LENGTH_PIECES {
            let (a, b) = (
                i as f64 / LENGTH_PIECES as f64,
                (i + 1) as f64 / LENGTH_PIECES as f64,
            );
            let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
            for (x, w) in GAUSS_8 {
                let t = mid + half * x;
                let (p, d) = (self.point(t)?, self.derivative(t)?);
                let r = Vec3::new(p.x - about.x, p.y - about.y, p.z - about.z);
                let k = 0.5 * w * half;
                sum = Vec3::new(
                    sum.x + k * (r.y * d.z - r.z * d.y),
                    sum.y + k * (r.z * d.x - r.x * d.z),
                    sum.z + k * (r.x * d.y - r.y * d.x),
                );
            }
        }
        Some(sum)
    }

    /// The derivative at `x`: the quotient rule on the homogeneous curve and its hodograph.
    pub fn derivative(&self, x: f64) -> Option<Vec3> {
        let c = self.ctrl();
        let n = self.degree() as f64;
        let hodograph: Vec<HPoint> = c
            .windows(2)
            .map(|w| {
                if let [a, b] = w {
                    (*b - *a) * n
                } else {
                    HPoint::ZERO
                }
            })
            .collect();
        let (h, d) = (bezier_point(c, x), bezier_point(&hodograph, x));
        (h.w.abs() > f64::MIN_POSITIVE)
            .then(|| (d.xyz() * h.w - h.xyz() * d.w) * (1.0 / (h.w * h.w)))
            .filter(|v| v.is_finite())
    }

    /// The span the other way round.
    #[must_use]
    pub fn reversed(&self) -> SpaceBezier {
        let mut r = *self;
        if let Some(c) = r.p.get_mut(..=self.degree()) {
            c.reverse();
        }
        r
    }

    /// The span carried on past its ends by `before` mm at its start and `after` mm at its end,
    /// along its own curve: the same rational polynomial over a wider parameter range (the length
    /// added is that to first order). `None` where either end would take more than the span's
    /// own parameter range again (but for rounding), or the longer span has no positive weights.
    pub fn extended(&self, before: f64, after: f64) -> Option<SpaceBezier> {
        let range = |mm: f64, at: f64| {
            if mm <= 0.0 {
                return Some(0.0);
            }
            let t = mm / len(self.derivative(at)?);
            (t <= 1.0 + 1e-9).then_some(t)
        };
        let (a, b) = (range(before, 0.0)?, range(after, 1.0)?);
        let mut ctrl = self.ctrl().to_vec();
        if b > 0.0 {
            ctrl = split(&ctrl, 1.0 + b).0;
        }
        if a > 0.0 {
            ctrl = split(&ctrl, -a / (1.0 + b)).1;
        }
        SpaceBezier::new(&ctrl)
    }

    /// The span carried by the affine map `f` of points (weights kept: an affine image of a
    /// rational Bézier is the Bézier of the images of its control points).
    pub fn mapped(&self, f: impl Fn(Vec3) -> Vec3) -> Option<SpaceBezier> {
        let ctrl: Vec<HPoint> = self
            .ctrl()
            .iter()
            .map(|q| q.project().map(|p| HPoint::weighted(f(p), q.w)))
            .collect::<Option<_>>()?;
        SpaceBezier::new(&ctrl)
    }

    /// The control points as `(x, y, z, weight)`: Cartesian points with their weights.
    pub fn weighted_points(&self) -> Option<Vec<[f64; 4]>> {
        self.ctrl()
            .iter()
            .map(|q| q.project().map(|p| [p.x, p.y, p.z, q.w]))
            .collect()
    }

    fn speed(&self, x: f64) -> Option<f64> {
        self.derivative(x).map(len)
    }

    /// The length from `a` to `b` (8-point Gauss–Legendre).
    fn length_between(&self, a: f64, b: f64) -> Option<f64> {
        let (mid, half) = (0.5 * (a + b), 0.5 * (b - a));
        GAUSS_8.iter().try_fold(0.0, |sum, (x, w)| {
            Some(sum + w * half * self.speed(mid + half * x)?)
        })
    }

    /// The length before each of the [`LENGTH_PIECES`] pieces, and the whole length last.
    fn lengths(&self) -> Option<Vec<f64>> {
        let mut out = vec![0.0];
        for i in 0..LENGTH_PIECES {
            let (a, b) = (
                i as f64 / LENGTH_PIECES as f64,
                (i + 1) as f64 / LENGTH_PIECES as f64,
            );
            out.push(out.last().copied().unwrap_or(0.0) + self.length_between(a, b)?);
        }
        out.last().is_some_and(|t| t.is_finite()).then_some(out)
    }

    /// Its length (`None` for a span that does not evaluate).
    pub fn length(&self) -> Option<f64> {
        self.lengths()?.last().copied()
    }

    /// The point `f` (0…1) of the way along the span by length, and the unit direction there.
    pub fn along(&self, f: f64) -> Option<(Vec3, Vec3)> {
        let table = self.lengths()?;
        let want = table.last()? * f.clamp(0.0, 1.0);
        let k = table
            .partition_point(|l| *l <= want)
            .saturating_sub(1)
            .min(LENGTH_PIECES - 1);
        let (a, before) = (k as f64 / LENGTH_PIECES as f64, *table.get(k)?);
        let (mut lo, mut hi) = (a, (k + 1) as f64 / LENGTH_PIECES as f64);
        for _ in 0..60 {
            let x = 0.5 * (lo + hi);
            if before + self.length_between(a, x)? < want {
                lo = x;
            } else {
                hi = x;
            }
        }
        let x = 0.5 * (lo + hi);
        Some((self.point(x)?, normalized(self.derivative(x)?)?))
    }

    /// Points along the span, without its start, every chord within `tol` of it (by the bound
    /// on the homogeneous second differences, as for a polynomial span of weight one; a rational
    /// span's homogeneous bound over its smallest weight).
    pub fn polyline(&self, tol: f64) -> Vec<Vec3> {
        let c = self.ctrl();
        let n = self.degree() as f64;
        let wmin = c
            .iter()
            .map(|q| q.w)
            .fold(f64::INFINITY, f64::min)
            .max(1e-12);
        let bend = c
            .windows(3)
            .map(|w| {
                if let [a, b, c] = w {
                    len((*a - *b * 2.0 + *c).xyz())
                } else {
                    0.0
                }
            })
            .fold(0.0, f64::max)
            * n
            * (n - 1.0).max(1.0)
            / wmin;
        let k = ((bend / (8.0 * tol.max(1e-9))).sqrt().ceil() as usize).clamp(1, 512);
        (1..=k)
            .filter_map(|i| self.point(i as f64 / k as f64))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spans() -> Vec<SpaceBezier> {
        let h = |x: f64, y: f64, z: f64, w: f64| HPoint::weighted(Vec3::new(x, y, z), w);
        vec![
            SpaceBezier::cubic([
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 2.0, 0.5),
                Vec3::new(3.0, -1.0, 1.5),
                Vec3::new(4.0, 0.25, -2.0),
            ])
            .unwrap(),
            SpaceBezier::new(&[
                h(5.0, 0.0, 0.0, 1.0),
                h(5.0, 5.0, 1.0, std::f64::consts::FRAC_1_SQRT_2),
                h(0.0, 5.0, 2.0, 1.0),
            ])
            .unwrap(),
            SpaceBezier::new(&[
                h(0.0, 0.0, 0.0, 1.0),
                h(1.0, 3.0, 0.0, 2.5),
                h(2.0, -1.0, 4.0, 0.4),
                h(3.5, 2.0, 1.0, 1.3),
                h(5.0, 0.5, -1.0, 0.9),
                h(7.0, 1.0, 0.0, 1.0),
            ])
            .unwrap(),
        ]
    }

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    /// The results the adapter's `SpaceBezier` gave before it moved here, to the bit: a cubic,
    /// a rational quarter-turn quadratic and a rational quintic (point, derivative, length, the
    /// point and direction 0.4 of the way along, the polyline within 0.01, the reversed and the
    /// mapped span's length).
    #[test]
    fn results_are_the_adapters_to_the_bit() {
        struct Pin {
            point: [u64; 3],
            derivative: [u64; 3],
            length: u64,
            along: ([u64; 3], [u64; 3]),
            polyline: (usize, [u64; 3]),
            reversed: u64,
            mapped: u64,
        }
        let pins = [
            Pin {
                point: [0x3ff1db22d0e56041, 0x3fe6645a1cac0830, 0x3fdccccccccccccb],
                derivative: [0x40110a3d70a3d70a, 0xbff670a3d70a3d72, 0xc00dfffffffffffd],
                length: 0x4017b81435d924ad,
                along: (
                    [0x3fff1ca0b21c709c, 0x3fdb9dc9a3e22891, 0x3fe044646dca6369],
                    [0x3fecf372ebaeefa3, 0xbfda21d7a54711ce, 0xbfbf1b14897b3d13],
                ),
                polyline: (
                    22,
                    [0x4047000000000000, 0x401bf745d1745d18, 0xbff0ba2e8ba2e8ba],
                ),
                reversed: 0x4017b81435d924ac,
                mapped: 0x40209baf609e473e,
            },
            Pin {
                point: [0x4011f2903643232a, 0x4001a69415f77ee9, 0x3fe1678fbac0fa10],
                derivative: [0xc01cf120febef083, 0x400c7698c463fa2b, 0x400144f88d2d2bd7],
                length: 0x402036b51be673d0,
                along: (
                    [0x40102b1b108af6eb, 0x40078b56c821e95c, 0x3fe8f74d526ffc6c],
                    [0xbfe224013ec41747, 0x3fe8ea479d5b8bcf, 0x3fd138e9f1a6413c],
                ),
                polyline: (
                    11,
                    [0x4040260bfc78a2a1, 0x4042a60bfc78a2a0, 0x4028000000000000],
                ),
                reversed: 0x402036b51be673d0,
                mapped: 0x4021a449ff4a8caf,
            },
            Pin {
                point: [0x3ff5c55f1f8575f5, 0x4000e1431f456cc7, 0x3fdd7247ea4fb6b8],
                derivative: [0x40206baa5c00c69a, 0xc000ff89da00061f, 0xc008dde69c46c2b6],
                length: 0x402193487af59ec3,
                along: (
                    [0x4000244b301cef52, 0x3fff13318dfca0cf, 0x3fe4b222b65df636],
                    [0x3fee41d5cd869fac, 0xbfd289ecda161905, 0x3fc30220becd32d3],
                ),
                polyline: (
                    101,
                    [0x4073257a94e9b557, 0x40632a1d05e37a7b, 0x403b56b9feae3faf],
                ),
                reversed: 0x402193487af59ec2,
                mapped: 0x4022fddef16ef2f4,
            },
        ];
        let spans = spans();
        assert_eq!(spans.len(), pins.len());
        for (s, pin) in spans.iter().zip(pins) {
            let (ap, ad) = s.along(0.4).unwrap();
            let pl = s.polyline(0.01);
            let sum = pl.iter().fold(Vec3::new(0.0, 0.0, 0.0), |a, p| a + *p);
            let m = s.mapped(|p| Vec3::new(p.y + 1.0, -p.x, p.z * 2.0)).unwrap();
            assert_eq!(bits(s.point(0.3).unwrap()), pin.point);
            assert_eq!(bits(s.derivative(0.7).unwrap()), pin.derivative);
            assert_eq!(s.length().unwrap().to_bits(), pin.length);
            assert_eq!((bits(ap), bits(ad)), pin.along);
            assert_eq!((pl.len(), bits(sum)), pin.polyline);
            assert_eq!(s.reversed().length().unwrap().to_bits(), pin.reversed);
            assert_eq!(m.length().unwrap().to_bits(), pin.mapped);
        }
    }
}
