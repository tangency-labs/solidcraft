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

use cad_values::{MAX_BEZIER_CTRL, MAX_BEZIER_DEGREE, Seg2, Vec2, Vec3};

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
/// forward along it, so it cannot meet itself, nor can a closed chain's stretch through its end,
/// but for the point it ends and starts at; two other pieces cannot meet where the boxes round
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
        // Where every piece up to one heads, and every piece from one on: a closed chain's other
        // way round from one piece to another.
        let up_to: Vec<Heading> = shapes
            .iter()
            .scan(Heading::Any, |h, s| {
                *h = h.and(s.heading);
                Some(*h)
            })
            .collect();
        let mut from: Vec<Heading> = shapes
            .iter()
            .rev()
            .scan(Heading::Any, |h, s| {
                *h = h.and(s.heading);
                Some(*h)
            })
            .collect();
        from.reverse();
        let mut unsettled = Vec::new();
        for (i, (a, before)) in shapes.iter().zip(&up_to).enumerate() {
            let mut run = a.heading;
            if run.turns() {
                unsettled.push(i);
            }
            for (j, (b, after)) in shapes.iter().zip(&from).enumerate().skip(i + 1) {
                run = run.and(b.heading);
                let apart = || closed && !before.and(*after).turns();
                if run.turns() && a.may_meet(b, near) && !apart() {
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

/// Whether the plane curve made of the pieces `segs`, end to end, crosses or touches itself, by
/// [`chain_meets_itself`]. Where it ends at its own start, to within `join` (how far apart the
/// caller joins two ends into one corner), it is closed and does not count as touching itself
/// there, at whatever angle but straight back. An arc has no Bézier of its own here, so a curve
/// with one answers `true`, as one that cannot be shown to stay clear of itself does.
#[must_use]
pub fn curve_meets_itself(segs: &[Seg2], join: f64) -> bool {
    let (Some(first), Some(last)) = (segs.first(), segs.last()) else {
        return false;
    };
    let start = crate::sketch::seg_start(first);
    let gap = crate::sketch::seg_end(last) - start;
    let closed = (gap.x * gap.x + gap.y * gap.y).sqrt() <= join;
    // Taken from its own start: the answer is the same wherever the curve lies.
    let flat = |p: Vec2, w: f64| {
        let p = p - start;
        HPoint {
            x: p.x * w,
            y: p.y * w,
            z: 0.0,
            w,
        }
    };
    let chain: Vec<Vec<HPoint>> = segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => vec![flat(a, 1.0), flat(b, 1.0)],
            Seg2::Arc { .. } => Vec::new(),
            Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].map(|p| flat(p, 1.0)).to_vec(),
            Seg2::Conic { a, apex, b, w } => vec![flat(a, 1.0), flat(apex, w), flat(b, 1.0)],
            Seg2::Bezier { n, ref p } => {
                let count = usize::from(n) + 1;
                p.iter().take(count).map(|q| flat(*q, 1.0)).collect()
            }
        })
        .collect();
    chain_meets_itself(&chain, closed)
}

/// The directions the legs of a control polygon run in, or of several end to end.
#[derive(Clone, Copy, Debug)]
enum Heading {
    /// No leg has a length.
    Any,
    /// All within the angle from the first of these unit directions counter-clockwise to the
    /// second, which is less than a straight one: every leg goes forward along its middle.
    Within((f64, f64), (f64, f64)),
    /// They do not all go forward along any one direction, or it is too near to tell.
    Turns,
}

impl Heading {
    /// These legs and one in the unit direction `d`.
    fn with(self, d: (f64, f64)) -> Heading {
        /// How much less than a straight angle still tells forward from back (radians).
        const STRAIGHT: f64 = 1e-6;
        let cross = |p: (f64, f64), q: (f64, f64)| p.0 * q.1 - p.1 * q.0;
        let dot = |p: (f64, f64), q: (f64, f64)| p.0 * q.0 + p.1 * q.1;
        let (a, b) = match self {
            Heading::Any => return Heading::Within(d, d),
            Heading::Within(a, b) => (a, b),
            Heading::Turns => return Heading::Turns,
        };
        let (after_a, before_b) = (cross(a, d), cross(d, b));
        let (a, b) = if after_a >= 0.0 && before_b >= 0.0 && dot(a, d).max(dot(b, d)) > 0.0 {
            (a, b)
        } else if after_a < 0.0 && before_b > 0.0 {
            (d, b)
        } else if after_a > 0.0 && before_b < 0.0 {
            (a, d)
        } else {
            return Heading::Turns;
        };
        if dot(a, b) > 0.0 || cross(a, b) > STRAIGHT {
            Heading::Within(a, b)
        } else {
            Heading::Turns
        }
    }

    /// These legs and those of `o`.
    fn and(self, o: Heading) -> Heading {
        match o {
            Heading::Any => self,
            Heading::Within(a, b) => self.with(a).with(b),
            Heading::Turns => Heading::Turns,
        }
    }

    fn turns(self) -> bool {
        matches!(self, Heading::Turns)
    }
}

/// What [`chain_meets_itself`] asks of one piece.
struct PlaneShape {
    /// The low and high corners of the box round its control points.
    low: (f64, f64),
    high: (f64, f64),
    /// Where the legs of its control polygon run.
    heading: Heading,
}

impl PlaneShape {
    fn of(ctrl: &[HPoint]) -> PlaneShape {
        let points: Vec<(f64, f64)> = ctrl.iter().map(|p| (p.x / p.w, p.y / p.w)).collect();
        let mut low = (f64::INFINITY, f64::INFINITY);
        let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &(x, y) in &points {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
        }
        let mut heading = Heading::Any;
        for (a, b) in points.iter().zip(points.iter().skip(1)) {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            if dx == 0.0 && dy == 0.0 {
                continue;
            }
            let length = (dx * dx + dy * dy).sqrt();
            heading = if length > 0.0 && length.is_finite() {
                heading.with((dx / length, dy / length))
            } else {
                Heading::Turns
            };
        }
        PlaneShape { low, high, heading }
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

    /// How far apart (mm) the tests join two ends into one corner.
    const JOIN: f64 = 1e-4;

    /// The looped cubic of the test above and a figure eight of two cubics cross themselves. A
    /// drop, one cubic that ends at its own start with a corner of 53° there, only closes, and so
    /// does an ellipse.
    #[test]
    fn a_curve_that_ends_at_its_own_start_does_not_meet_itself_there() {
        let cubic = |p: [(f64, f64); 4]| {
            let [p0, p1, p2, p3] = p.map(|(x, y)| Vec2::new(x, y));
            Seg2::Cubic { p0, p1, p2, p3 }
        };
        let looped = [cubic([
            (-90.0, 45.0),
            (150.0, -15.0),
            (-150.0, -15.0),
            (90.0, 45.0),
        ])];
        assert!(curve_meets_itself(&looped, JOIN));
        let eight = [
            cubic([(-10.0, 0.0), (-10.0, 20.0), (10.0, -20.0), (10.0, 0.0)]),
            cubic([(10.0, 0.0), (10.0, 20.0), (-10.0, -20.0), (-10.0, 0.0)]),
        ];
        assert!(curve_meets_itself(&eight, JOIN));
        let drop = [cubic([(0.0, 0.0), (20.0, 40.0), (-20.0, 40.0), (0.0, 0.0)])];
        assert!(!curve_meets_itself(&drop, JOIN));
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = |a: Vec2, b: Vec2| Seg2::Conic {
            a,
            apex: a + b,
            b,
            w,
        };
        let (x, y) = (Vec2::new(7.0, 0.0), Vec2::new(0.0, 3.0));
        let ellipse = [
            quarter(x, y),
            quarter(y, -x),
            quarter(-x, -y),
            quarter(-y, x),
        ];
        assert!(!curve_meets_itself(&ellipse, JOIN));
    }

    /// Closed outlines of straight pieces, asked from each of their corners in turn. The first two
    /// cross themselves next to a corner, 0.75 mm and 0.5 mm from it on a side of 100 mm and
    /// 1000 mm. The others only close: a wedge of 2.6° at (0, 0), and an outline with one of 1°.
    #[test]
    fn a_closed_curve_answers_the_same_from_whichever_corner_it_starts() {
        let near_a_corner = [
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 10.0),
            (0.75, 10.0),
            (0.75, -1.0),
            (-1.0, -1.0),
            (-1.0, 0.5),
        ];
        let nearer = [
            (0.0, 0.0),
            (1000.0, 0.0),
            (1000.0, 1000.0),
            (0.5, 1000.0),
            (0.5, -100.0),
            (-100.0, -100.0),
            (-100.0, 0.0),
        ];
        let wedge = [(0.0, 0.0), (100.0, 35.0), (100.0, 30.0)];
        let spike = [
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 50.0),
            (300.0, 51.75),
            (100.0, 53.5),
            (0.0, 60.0),
        ];
        let outlines: [(&[(f64, f64)], bool); 4] = [
            (&near_a_corner, true),
            (&nearer, true),
            (&wedge, false),
            (&spike, false),
        ];
        for (corners, crosses) in outlines {
            for start in 0..corners.len() {
                let ring: Vec<Vec2> = corners
                    .iter()
                    .cycle()
                    .skip(start)
                    .take(corners.len() + 1)
                    .map(|&(x, y)| Vec2::new(x, y))
                    .collect();
                let sides: Vec<Seg2> = ring
                    .iter()
                    .zip(ring.iter().skip(1))
                    .map(|(&a, &b)| Seg2::Line { a, b })
                    .collect();
                let met = curve_meets_itself(&sides, JOIN);
                assert_eq!(met, crosses, "{corners:?} from {start}");
            }
        }
    }

    /// An open curve whose last side ends 0.05 mm across its first, 0.11 mm from its start, and the
    /// wedge of the test above, which closes: at the origin, and with the origin 1 km and 10 km off.
    #[test]
    fn a_curve_crosses_itself_or_not_wherever_it_lies() {
        let open = [
            (0.0, 0.0),
            (100.0, 0.0),
            (100.0, 10.0),
            (-10.0, 10.0),
            (-10.0, -10.0),
            (0.1, 0.05),
        ];
        let wedge = [(0.0, 0.0), (100.0, 35.0), (100.0, 30.0), (0.0, 0.0)];
        let curves: [(&[(f64, f64)], bool); 2] = [(&open, true), (&wedge, false)];
        for (corners, crosses) in curves {
            for off in [0.0, 1e6, -1e7] {
                let at = |&(x, y): &(f64, f64)| Vec2::new(x + off, y - off);
                let sides: Vec<Seg2> = corners
                    .iter()
                    .zip(corners.iter().skip(1))
                    .map(|(a, b)| Seg2::Line { a: at(a), b: at(b) })
                    .collect();
                let met = curve_meets_itself(&sides, JOIN);
                assert_eq!(met, crosses, "{corners:?} {off} mm off");
            }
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
