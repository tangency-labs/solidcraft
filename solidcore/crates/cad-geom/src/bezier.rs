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

use crate::vec_geom::Vec3Geom as _;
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

/// Points along a rational Bézier curve, its ends included, for chords between them; and a distance
/// the curve leaves them by at most. With positive weights a curve stays in the hull of its control
/// points, so no piece of it is farther from its chord than its farthest control point is. The
/// pieces farther than `tol` are halved until there are none, or `most` chords. `None` without
/// control points, or where one is not finite, its weight is not positive or its distance overflows.
pub fn bezier_chords(ctrl: &[HPoint], tol: f64, most: usize) -> Option<(Vec<Vec3>, f64)> {
    let mut pieces = vec![ChordPiece::of(ctrl.to_vec())?];
    loop {
        let mut room = most.saturating_sub(pieces.len());
        let mut next = Vec::with_capacity(pieces.len());
        let mut halved = false;
        for piece in pieces {
            if piece.off <= tol || room == 0 {
                next.push(piece);
                continue;
            }
            let (a, b) = split(&piece.ctrl, 0.5);
            next.extend([ChordPiece::of(a)?, ChordPiece::of(b)?]);
            room -= 1;
            halved = true;
        }
        pieces = next;
        if !halved {
            break;
        }
    }
    let left = pieces.iter().map(|piece| piece.off).fold(0.0, f64::max);
    let start = pieces.first()?.ends[0];
    let points = std::iter::once(start)
        .chain(pieces.iter().map(|piece| piece.ends[1]))
        .collect();
    Some((points, left))
}

/// A piece of the curve [`bezier_chords`] follows.
struct ChordPiece {
    ctrl: Vec<HPoint>,
    /// The points it runs between.
    ends: [Vec3; 2],
    /// How far its control points are from its chord at most.
    off: f64,
}

impl ChordPiece {
    fn of(ctrl: Vec<HPoint>) -> Option<ChordPiece> {
        let usable = |p: &HPoint| p.is_finite() && p.w > 0.0;
        if !ctrl.iter().all(usable) {
            return None;
        }
        let points: Vec<Vec3> = ctrl.iter().map(|p| p.project()).collect::<Option<_>>()?;
        let ends = [*points.first()?, *points.last()?];
        let off = points.iter().try_fold(0.0, |most: f64, p| {
            let off = p.dist_to_segment(ends[0], ends[1]);
            off.is_finite().then(|| most.max(off))
        })?;
        Some(ChordPiece { ctrl, ends, off })
    }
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

/// How far the cubic Bézier `[p0, p1, p2, p3]` strays from its chord at most: a bound, exact when
/// both inner points lie equally far off on one side of a chord they are beside. The distance to a
/// segment is convex and is 0 at both ends, so at `x` it is at most `3x(1 - x)² + 3x²(1 - x)`,
/// itself at most 3/4, of the inner points' larger distance.
///
/// The bound holds the rounding of that distance. Any point of the chord is at least as far as the
/// nearest one, so only the way from the chosen point counts, not where on the chord it is: a
/// difference, a product and a sum on coordinates of at most `m` and `2m`, 9 roundings of `m` over
/// the three axes, and a relative part of 6 roundings in the last difference, the length and the
/// product here. Both are taken with room to spare.
#[must_use]
pub fn cubic_off_chord([p0, p1, p2, p3]: [Vec3; 4]) -> f64 {
    use crate::interval::gamma;
    use crate::vec_geom::Vec3Geom as _;
    let off = |p: Vec3| p.dist_to_segment(p0, p3);
    let m = [p0, p1, p2, p3]
        .iter()
        .flat_map(|p| [p.x, p.y, p.z])
        .fold(0.0, |m: f64, x| m.max(x.abs()));
    0.75 * (off(p1).max(off(p2)) * (1.0 + gamma(8)) + gamma(16) * m)
}

/// Rounds of halving [`chain_meets_itself`] tries before it answers that the chain may meet
/// itself.
const MEET_ROUNDS: usize = 16;

/// The most pieces [`chain_meets_itself`] halves a chain into.
const MEET_PIECES: usize = 2048;

/// Whether the curve made of the rational Bézier pieces `chain`, end to end, in the x-y plane,
/// crosses or touches itself (`closed`: the last piece also runs into the first). `false` says it
/// does neither; `true` also where that cannot be shown: a cusp, a weight that is not positive,
/// stretches nearer than a millionth of the curve's size, or too many pieces.
///
/// A stretch whose control polygon legs all lie within a right angle of one direction only goes
/// forward along it, so it cannot meet itself; two other pieces cannot meet where the boxes round
/// their control points are apart. Pieces neither settles are halved and asked again.
pub fn chain_meets_itself(chain: &[Vec<HPoint>], closed: bool) -> bool {
    let usable = |p: &HPoint| p.is_finite() && p.w > 0.0;
    if !chain.iter().all(|c| !c.is_empty() && c.iter().all(usable)) {
        return true;
    }
    let extent = chain.iter().flatten().fold(0.0, |m: f64, p| {
        m.max((p.x / p.w).abs()).max((p.y / p.w).abs())
    });
    let near = 1e-6 * (1.0 + extent);
    let mut pieces = chain.to_vec();
    for _ in 0..MEET_ROUNDS {
        if pieces.len() > MEET_PIECES {
            return true;
        }
        let shapes: Vec<PlaneShape> = pieces.iter().map(|c| PlaneShape::of(c)).collect();
        let mut open = vec![false; shapes.len()];
        // The directions every piece up to one goes forward along, and every piece from one on:
        // a closed chain's other way round from one piece to another.
        let up_to: Vec<u8> = shapes
            .iter()
            .scan(u8::MAX, |m, s| {
                *m &= s.forward;
                Some(*m)
            })
            .collect();
        let mut from: Vec<u8> = shapes
            .iter()
            .rev()
            .scan(u8::MAX, |m, s| {
                *m &= s.forward;
                Some(*m)
            })
            .collect();
        from.reverse();
        let mut unsettled = Vec::new();
        for (i, (a, before)) in shapes.iter().zip(&up_to).enumerate() {
            let mut run = a.forward;
            if run == 0 {
                unsettled.push(i);
            }
            for (j, (b, after)) in shapes.iter().zip(&from).enumerate().skip(i + 1) {
                run &= b.forward;
                if run == 0 && !(closed && before & after != 0) && a.may_meet(b, near) {
                    unsettled.extend([i, j]);
                }
            }
        }
        if unsettled.is_empty() {
            return false;
        }
        for i in unsettled {
            if let Some(o) = open.get_mut(i) {
                *o = true;
            }
        }
        pieces = pieces
            .into_iter()
            .zip(open)
            .flat_map(|(c, halve)| {
                if halve {
                    let (a, b) = split(&c, 0.5);
                    vec![a, b]
                } else {
                    vec![c]
                }
            })
            .collect();
    }
    true
}

/// What [`chain_meets_itself`] asks of one piece.
struct PlaneShape {
    /// The low and high corners of the box round its control points.
    low: (f64, f64),
    high: (f64, f64),
    /// A bit for each of eight directions that every leg of its control polygon goes forward
    /// along.
    forward: u8,
}

impl PlaneShape {
    fn of(ctrl: &[HPoint]) -> PlaneShape {
        const WAYS: [(f64, f64); 8] = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
        ];
        let points: Vec<(f64, f64)> = ctrl.iter().map(|p| (p.x / p.w, p.y / p.w)).collect();
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &points {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let mut forward = u8::MAX;
        for (a, b) in points.iter().zip(points.iter().skip(1)) {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            for (bit, way) in WAYS.iter().enumerate() {
                if dx * way.0 + dy * way.1 <= 0.0 {
                    forward &= !(1 << bit);
                }
            }
        }
        PlaneShape { low, high, forward }
    }

    fn may_meet(&self, o: &PlaneShape, near: f64) -> bool {
        self.low.0 <= o.high.0 + near
            && o.low.0 <= self.high.0 + near
            && self.low.1 <= o.high.1 + near
            && o.low.1 <= self.high.1 + near
    }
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

/// A span with its length known to a bound ([`SpaceBezier::measured`]), for finding the point at a
/// length along it.
#[derive(Clone, Debug)]
pub struct MeasuredBezier {
    stretches: Vec<Stretch>,
    length: f64,
}

/// A stretch of a span short enough to be measured by one rule.
#[derive(Clone, Debug)]
struct Stretch {
    /// Its control points, from its own start.
    ctrl: Vec<HPoint>,
    /// The span's parameters it runs between.
    range: (f64, f64),
    /// The length before it, and its own.
    before: f64,
    length: f64,
    /// Whether it is as good as straight, so its chord is its length.
    straight: bool,
}

/// The most stretches a span is measured in.
const MOST_STRETCHES: usize = 4096;

impl MeasuredBezier {
    /// The span's length.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.length
    }

    /// The parameter at which the span is `along` long, from its start (its ends for a length past
    /// them).
    #[must_use]
    pub fn parameter_at(&self, along: f64) -> Option<f64> {
        if along.is_nan() {
            return None;
        }
        let k = self
            .stretches
            .partition_point(|s| s.before + s.length < along)
            .min(self.stretches.len().checked_sub(1)?);
        let s = self.stretches.get(k)?;
        let want = along - s.before;
        let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
        let speed = if s.straight {
            None
        } else {
            Some(EvenSpeed::of(&s.ctrl)?)
        };
        // Halved until neighbouring numbers are met.
        for _ in 0..64 {
            let x = 0.5 * (lo + hi);
            if x <= lo || x >= hi {
                break;
            }
            let run = match &speed {
                Some(v) => v.length_to(x),
                None => len(bezier_point(&s.ctrl, x).project()?),
            };
            if run < want {
                lo = x;
            } else {
                hi = x;
            }
        }
        let x = if want >= s.length {
            1.0
        } else {
            0.5 * (lo + hi)
        };
        Some(s.range.0 + (s.range.1 - s.range.0) * x)
    }
}

/// The chord and the control polygon of a Bézier curve with positive weights, which its length lies
/// between.
fn chord_and_polygon(ctrl: &[HPoint]) -> Option<(f64, f64)> {
    let points: Vec<Vec3> = ctrl.iter().map(|q| q.project()).collect::<Option<_>>()?;
    let chord = len(*points.last()? - *points.first()?);
    let polygon: f64 = points
        .windows(2)
        .map(|w| if let [a, b] = w { len(*b - *a) } else { 0.0 })
        .sum();
    polygon.is_finite().then_some((chord, polygon))
}

/// Cuts the curve over `ctrl`, the part of a span over the parameters `range`, into stretches each
/// measured to a bound: one whose control polygon is no more than `floor` longer than its chord, or
/// whose speed is even enough for one rule ([`EvenSpeed`]); any other is halved.
fn measure_stretches(
    ctrl: &[HPoint],
    range: (f64, f64),
    floor: f64,
    depth: u8,
    out: &mut Vec<Stretch>,
) -> Option<()> {
    if out.len() >= MOST_STRETCHES {
        return None;
    }
    // From its own start, so that a short stretch keeps its digits far from the origin.
    let start = ctrl.first()?.project()?;
    let ctrl: Vec<HPoint> = ctrl
        .iter()
        .map(|q| *q - HPoint::weighted(start, q.w) + HPoint::weighted(Vec3::ZERO, q.w))
        .collect();
    let (chord, polygon) = chord_and_polygon(&ctrl)?;
    let straight = polygon - chord <= floor;
    let length = if straight {
        Some(0.5 * (chord + polygon))
    } else {
        EvenSpeed::of(&ctrl).map(|v| v.length_to(1.0).clamp(chord, polygon))
    };
    if let Some(length) = length {
        out.push(Stretch {
            ctrl,
            range,
            before: out.last().map_or(0.0, |s| s.before + s.length),
            length,
            straight,
        });
        return Some(());
    }
    let next = depth.checked_sub(1)?;
    let middle = 0.5 * (range.0 + range.1);
    let (left, right) = split(&ctrl, 0.5);
    measure_stretches(&left, (range.0, middle), floor, next, out)?;
    measure_stretches(&right, (middle, range.1), floor, next, out)
}

/// The speed of a rational Bézier curve whose length one rule reads to a bound: |N(u)| / W(u)² with
/// N = X′W − XW′ and W polynomials in u = 2t − 1, X(u)/W(u) the curve.
///
/// On the disk |u| ≤ 8 neither N nor W strays from its value at the middle by more than a third of
/// it. N·N then strays by at most 2/3 + 1/9 of |N(0)|², so the speed is analytic there and at most
/// 4/3 |N(0)| / (2/3 W(0))² = 3 |N(0)| / W(0)². An 8 point Gauss rule is exact to degree 15, and
/// what Taylor's series has beyond that is at most 8⁻¹⁶ · 8/7 of the bound anywhere on the stretch:
/// over the integral and the rule's sum some 10⁻¹³ of the length.
struct EvenSpeed {
    /// N's coefficients in u, and W's.
    velocity: Vec<Vec3>,
    weight: Vec<f64>,
}

impl EvenSpeed {
    /// `None` where the speed strays further than the rule's bound allows.
    fn of(ctrl: &[HPoint]) -> Option<EvenSpeed> {
        // The homogeneous curve's coefficients in u: its k-th differences at the middle.
        let n = ctrl.len().checked_sub(1)?;
        let mut differences = ctrl.to_vec();
        let mut scale = 1.0;
        let mut c = Vec::with_capacity(n + 1);
        for k in 0..=n {
            c.push(bezier_point(&differences, 0.5) * scale);
            scale *= (n - k) as f64 / (2.0 * (k + 1) as f64);
            differences = differences
                .windows(2)
                .map(|w| {
                    if let [a, b] = w {
                        *b - *a
                    } else {
                        HPoint::ZERO
                    }
                })
                .collect();
        }
        let mut velocity = vec![Vec3::ZERO; (2 * n).max(1)];
        for (i, x) in c.iter().enumerate() {
            for (j, y) in c.iter().enumerate() {
                // x′ of the first with the weight of the second, less the other way round.
                if let Some(slot) = (i + j).checked_sub(1).and_then(|k| velocity.get_mut(k)) {
                    *slot += x.xyz() * (y.w * (i as f64 - j as f64));
                }
            }
        }
        let weight: Vec<f64> = c.iter().map(|q| q.w).collect();
        let strays = |sizes: &mut dyn Iterator<Item = f64>| {
            let middle = sizes.next().unwrap_or(0.0);
            let mut reach = 1.0;
            let rest = sizes.fold(0.0, |sum, size| {
                reach *= 8.0;
                sum + size * reach
            });
            !(middle > 0.0 && rest <= middle / 3.0)
        };
        if strays(&mut velocity.iter().map(|v| len(*v)))
            || strays(&mut weight.iter().map(|w| w.abs()))
        {
            return None;
        }
        Some(EvenSpeed { velocity, weight })
    }

    /// The length from the start to `x` (0…1) of the way through the parameter.
    fn length_to(&self, x: f64) -> f64 {
        // u runs from -1 to 2x - 1: `x` to either side of x - 1.
        let speed = |u: f64| {
            let v = self
                .velocity
                .iter()
                .rev()
                .fold(Vec3::ZERO, |sum, c| sum * u + *c);
            let w = self.weight.iter().rev().fold(0.0, |sum, c| sum * u + c);
            len(v) / (w * w)
        };
        GAUSS_8
            .iter()
            .map(|(at, w)| w * x * speed(x - 1.0 + x * at))
            .sum()
    }
}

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
        let x = self.parameter_along(f)?;
        Some((self.point(x)?, normalized(self.derivative(x)?)?))
    }

    /// The parameter `f` (0…1) of the way along the span by length.
    pub fn parameter_along(&self, f: f64) -> Option<f64> {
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
        Some(0.5 * (lo + hi))
    }

    /// The span measured to within about 10⁻¹² of its length, however unevenly its parameter runs
    /// along it; `None` where that takes more work than a drawn curve needs. [`Self::length`] reads
    /// the speed at fixed parameters, which misses a run crowded between two of them.
    pub fn measured(&self) -> Option<MeasuredBezier> {
        let ctrl = self.ctrl().to_vec();
        let floor = 1e-14 * chord_and_polygon(&ctrl)?.1;
        let mut stretches = Vec::new();
        measure_stretches(&ctrl, (0.0, 1.0), floor, 64, &mut stretches)?;
        let length = stretches.last().map(|s| s.before + s.length)?;
        length
            .is_finite()
            .then_some(MeasuredBezier { stretches, length })
    }

    /// Number of uniform chord steps along the span that keep every chord within `tol` of it.
    pub fn polyline_steps(&self, tol: f64) -> usize {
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
        ((bend / (8.0 * tol.max(1e-9))).sqrt().ceil() as usize).clamp(1, 512)
    }

    /// Points along the span, without its start, every chord within `tol` of it (by the bound
    /// on the homogeneous second differences, as for a polynomial span of weight one; a rational
    /// span's homogeneous bound over its smallest weight).
    pub fn polyline(&self, tol: f64) -> Vec<Vec3> {
        let k = self.polyline_steps(tol);
        (1..=k)
            .filter_map(|i| self.point(i as f64 / k as f64))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A symmetric arch with its inner points 4 off its chord rises to 3 at its middle, which is
    /// the bound but for its rounding, 16 units of 2^-53 of the 10 its coordinates reach; no cubic
    /// goes past the bound, an S and one that overshoots its end among them. Nor does one far from
    /// the origin whose inner points round onto the chord: at a quarter it is 6.27e-12 off, worked
    /// out in fractions.
    #[test]
    fn a_cubic_stays_within_its_bound_off_its_chord() {
        use crate::vec_geom::Vec3Geom as _;
        let v = Vec3::new;
        let arch = [
            v(0.0, 0.0, 0.0),
            v(3.0, 0.0, 4.0),
            v(7.0, 0.0, 4.0),
            v(10.0, 0.0, 0.0),
        ];
        assert!((3.0..3.0 + 1e-13).contains(&cubic_off_chord(arch)));
        let snake = [
            v(0.0, 0.0, 0.0),
            v(3.0, 5.0, 0.0),
            v(7.0, -5.0, 1.0),
            v(10.0, 0.0, 0.0),
        ];
        let over = [
            v(0.0, 0.0, 0.0),
            v(3.0, 0.0, 1.0),
            v(16.0, 0.0, 2.0),
            v(10.0, 0.0, 0.0),
        ];
        let farthest = |c: [Vec3; 4]| {
            let ctrl = c.map(|p| HPoint::weighted(p, 1.0));
            (0..=1000)
                .filter_map(|i| bezier_point(&ctrl, f64::from(i) / 1000.0).project())
                .fold(0.0, |m: f64, p| m.max(p.dist_to_segment(c[0], c[3])))
        };
        assert!((farthest(arch) - 3.0).abs() < 1e-12);
        for c in [snake, over] {
            assert!(
                farthest(c) > 0.0 && farthest(c) <= cubic_off_chord(c),
                "{c:?}"
            );
        }
        let straight = [
            v(1_000_000.0, 1_000_000.0, 0.0),
            v(1_000_003.0, 1_000_000.9, 0.0),
            v(1_000_007.0, 1_000_002.1, 0.0),
            v(1_000_010.0, 1_000_003.0, 0.0),
        ];
        assert!((6.27e-12..1e-8).contains(&cubic_off_chord(straight)));
    }

    /// The cubic x = 5 (s³ − 3s), y = 5 s² for s in −3…3 crosses itself at (0, 15), at
    /// s = ±√3, so does it halved at s = 0, where the crossing is between the halves. A wave
    /// that only goes forward does not, nor do a closed diamond's four sides, which do where two
    /// opposite corners are swapped.
    #[test]
    fn a_chain_that_crosses_itself_is_told_from_one_that_does_not() {
        let at = |x: f64, y: f64| HPoint {
            x,
            y,
            z: 0.0,
            w: 1.0,
        };
        let looped = vec![
            at(-90.0, 45.0),
            at(150.0, -15.0),
            at(-150.0, -15.0),
            at(90.0, 45.0),
        ];
        let (first, second) = split(&looped, 0.5);
        assert!(chain_meets_itself(&[looped], false));
        assert!(chain_meets_itself(&[first, second], false));
        let wave = vec![at(0.0, 0.0), at(10.0, 30.0), at(20.0, -30.0), at(30.0, 0.0)];
        assert!(!chain_meets_itself(&[wave], false));
        let corners = [at(1.0, 0.0), at(0.0, 1.0), at(-1.0, 0.0), at(0.0, -1.0)];
        let sides = |order: [usize; 5]| -> Vec<Vec<HPoint>> {
            let p: Vec<HPoint> = order
                .iter()
                .filter_map(|&i| corners.get(i).copied())
                .collect();
            p.windows(2).map(<[HPoint]>::to_vec).collect()
        };
        assert!(!chain_meets_itself(&sides([0, 1, 2, 3, 0]), true));
        assert!(chain_meets_itself(&sides([0, 2, 1, 3, 0]), true));
    }

    /// A quarter circle of radius 5 as a rational quadratic: its chords' points lie on it, and none
    /// of its arcs rises above its chord by more than the distance given.
    #[test]
    fn chords_follow_a_rational_curve_within_the_tolerance() {
        let h = |x: f64, y: f64, w: f64| HPoint::weighted(Vec3::new(x, y, 0.0), w);
        let arc = [
            h(5.0, 0.0, 1.0),
            h(5.0, 5.0, std::f64::consts::FRAC_1_SQRT_2),
            h(0.0, 5.0, 1.0),
        ];
        let (points, left) = bezier_chords(&arc, 1e-3, 1024).unwrap();
        assert!(left <= 1e-3, "{left}");
        assert!(points.iter().all(|p| (len(*p) - 5.0).abs() < 1e-12));
        assert_eq!(points.first(), Some(&Vec3::new(5.0, 0.0, 0.0)));
        let rise = |points: &[Vec3]| {
            let rises = points.windows(2).map(|w| 5.0 - len((w[0] + w[1]) * 0.5));
            rises.fold(0.0, f64::max)
        };
        let off = rise(&points);
        assert!(off > 1e-5 && off <= left, "{off} off, {left} given");

        // No more chords than `most`, and what is left is still said.
        let (points, left) = bezier_chords(&arc, 0.0, 4).unwrap();
        assert_eq!(points.len(), 5);
        let off = rise(&points);
        assert!(off > 1e-3 && off <= left, "{off} off, {left} given");
        assert!(bezier_chords(&[], 1e-3, 1024).is_none());
        assert!(bezier_chords(&[h(f64::NAN, 0.0, 1.0); 3], 1e-3, 1024).is_none());
        assert!(bezier_chords(&[h(0.0, 0.0, 1.0), h(1.0, 0.0, -1.0)], 1e-3, 1024).is_none());
        let far = [h(0.0, 0.0, 1.0), h(1e200, 1e200, 1.0), h(1e200, 0.0, 1.0)];
        assert!(bezier_chords(&far, 1e-3, 1024).is_none());
    }

    /// Weights that grow by one factor from each control point to the next only change how a curve is
    /// run through, not where it runs. This one is the plain cubic over the same points, which rises
    /// to (0.5, 0.75) in its middle, but nearly all of its parameter lies near its end, on y = 0.
    /// Chords within 0.01 of it reach within 0.01 of that height, and no point of the plain cubic is
    /// farther from them than the distance given.
    #[test]
    fn chords_cover_a_curve_its_parameter_hurries_over() {
        let at = [(0.0, 0.0), (0.0, 1.0), (1.0, 1.0), (1.0, 0.0)];
        let cubic = |weights: [f64; 4]| -> Vec<HPoint> {
            let points = at.iter().zip(weights);
            points
                .map(|((x, y), w)| HPoint::weighted(Vec3::new(*x, *y, 0.0), w))
                .collect()
        };
        let (points, left) = bezier_chords(&cubic([1e-12, 1e-8, 1e-4, 1.0]), 0.01, 1024).unwrap();
        assert!(left <= 0.01, "{left}");
        let top = points.iter().map(|p| p.y).fold(0.0, f64::max);
        assert!((0.74..0.75 + 1e-12).contains(&top), "{top}");
        for i in 0..=1000 {
            let p = bezier_point(&cubic([1.0; 4]), f64::from(i) / 1000.0).xyz();
            let chords = points.windows(2).map(|w| p.dist_to_segment(w[0], w[1]));
            let off = chords.fold(f64::INFINITY, f64::min);
            assert!(off <= left + 1e-9, "{off} at {i}, {left} given");
        }
    }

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
