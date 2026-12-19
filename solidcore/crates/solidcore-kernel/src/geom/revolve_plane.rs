//! How far to revolve a planar profile so it meets a plane.
//!
//! The sweep angle: a plane
//! through the axis is met within a half turn, and any other plane at the first extremum of
//! signed distance along the orbit. The angle comes from the sketch frame and the plane, not
//! from samples of the profile. Which side the profile is on, and whether a sweep actually
//! reaches the plane, are exact on each segment: a line at its ends, an arc as a sinusoid,
//! and a cubic, conic or Bézier where the derivative of the same scalar is zero.

use crate::geom::vector3d::Vec3;
use crate::math::det;
use crate::math::{PI, TWO_PI};

/// One outer-loop segment in sketch coordinates. `Bezier` `n` is the degree, at most 9, and
/// `p[0..=n]` are its controls (the rest unused).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProfileSeg {
    /// Straight segment from `a` to `b`.
    Line {
        /// Start.
        a: [f64; 2],
        /// End.
        b: [f64; 2],
    },
    /// Circular arc about `center`, radius `radius`, from angle `start` through `sweep`
    /// radians (positive is counter-clockwise).
    Arc {
        /// Centre.
        center: [f64; 2],
        /// Radius.
        radius: f64,
        /// Start angle, radians.
        start: f64,
        /// Signed sweep, radians.
        sweep: f64,
    },
    /// Cubic Bézier.
    Cubic {
        /// First control, the start.
        p0: [f64; 2],
        /// Second control.
        p1: [f64; 2],
        /// Third control.
        p2: [f64; 2],
        /// Fourth control, the end.
        p3: [f64; 2],
    },
    /// Rational quadratic from `a` to `b` with control `apex` of weight `w` (end weights 1).
    Conic {
        /// Start, weight 1.
        a: [f64; 2],
        /// Middle control.
        apex: [f64; 2],
        /// End, weight 1.
        b: [f64; 2],
        /// Weight of `apex`.
        w: f64,
    },
    /// Bézier of degree `n` (at most 9) over `p[0..=n]`.
    Bezier {
        /// Degree.
        n: u8,
        /// Controls; entries past `n` are unused.
        p: [[f64; 2]; 10],
    },
    /// Rational Bézier of degree `n` (at most 9) over `p[0..=n]` with positive weights
    /// `w[0..=n]` (the rest unused).
    Rational {
        /// Degree.
        n: u8,
        /// Controls; entries past `n` are unused.
        p: [[f64; 2]; 10],
        /// Their weights; entries past `n` are unused.
        w: [f64; 10],
    },
}

/// Sketch frame: world point `origin + u axis_x + v axis_y`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Sketch origin.
    pub origin: [f64; 3],
    /// Sketch x.
    pub axis_x: [f64; 3],
    /// Sketch y.
    pub axis_y: [f64; 3],
}

/// Plane the revolve stops on. `normal` is unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StopPlane {
    /// A point on the plane.
    pub origin: [f64; 3],
    /// Unit normal.
    pub normal: [f64; 3],
}

/// A sweep to the extremum of signed distance, and which side of the plane the profile starts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extremum {
    /// Radians, in `(0, 2π)`.
    pub radians: f64,
    /// The profile starts on the positive side of the plane.
    pub start_positive: bool,
}

/// What to build when neither half-turn through the axis lands its end cap on the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fallback {
    /// Sweep to this extremum and trim.
    Extremum(Extremum),
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The orbit never meets the plane.
    OutOfReach,
}

/// How to revolve one outer loop onto `target`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SweepToPlane {
    /// The plane contains the axis. `attempts` are `(radians, end cap faces the positive
    /// normal)`, the shorter crossing of each radial side, in that order. `fallback` is used
    /// when neither end cap lands on the plane.
    ThroughAxis {
        /// The two candidate sweeps.
        attempts: [(f64, bool); 2],
        /// Used when neither attempt's end cap is on the plane.
        fallback: Fallback,
    },
    /// Sweep to this extremum of signed distance.
    Extremum(Extremum),
    /// Every point of the profile is on the axis.
    OnAxis,
    /// The profile already lies in the plane.
    ProfileInPlane,
    /// The plane is nearer the profile than a revolve can build.
    TooClose,
    /// The orbit never meets the plane.
    OutOfReach,
    /// The axis direction is zero or not finite.
    Invalid,
}

/// A point farther than this from the axis, or from the plane, decides the side.
const WITNESS: f64 = 1e-8;
/// A point this close to the plane, or past it, has reached the plane.
const ON_PLANE: f64 = 1e-9;
/// The revolve builder's smallest angle, and the largest that is still short of a full turn.
const MIN_SWEEP: f64 = 1e-6;
const MAX_SWEEP_GAP: f64 = 1e-9;
/// Below this, a crossing through the axis is the profile's own plane.
const THIN: f64 = 2e-6;
/// Below this, the orbit has no component toward the plane.
const NO_TURN: f64 = 1e-9;
/// The same floor `.normalized` uses for an axis direction.
const MIN_AXIS: f64 = 1e-9;

/// Bernstein root isolation: a piece halved this many times, or this many pieces in all, holds
/// roots within rounding of each other.
const ROOT_HALVINGS: u32 = 60;
const ROOT_PIECES: usize = 1 << 12;
const ROOT_BISECTIONS: u32 = 64;
const ROOT_ROUNDING: f64 = 64.0 * f64::EPSILON;

/// Where `segments` of `sketch` revolved about the axis through `axis_origin` along `axis_dir`
/// (sketch coordinates) first meets `target`.
#[must_use]
pub fn sweep_to_plane(
    sketch: Frame,
    axis_origin: [f64; 2],
    axis_dir: [f64; 2],
    segments: &[ProfileSeg],
    target: StopPlane,
) -> SweepToPlane {
    let Some(world) = World::prepare(sketch, axis_origin, axis_dir, target) else {
        return SweepToPlane::Invalid;
    };
    let radial = world.radial();
    let side = if world.through_axis {
        dominant_sign(segments, radial, WITNESS)
    } else {
        first_outside_sign(segments, radial, WITNESS)
    };
    let Some(side) = side else {
        return SweepToPlane::OnAxis;
    };
    let radial_hat = world.r0 * side;
    if world.through_axis {
        through_axis(&world, radial, radial_hat, side, segments)
    } else {
        // An offset plane the orbit never meets still returns the extremum. The caller trims
        // to the plane and only then tells a miss from a plane past the build limit.
        extremum_result(&world, radial, radial_hat, side, segments)
    }
}

/// Whether the end cap through `cap_origin` with unit normal `cap_normal` lies on the plane
/// through `plane_origin` with unit normal `plane_normal` and faces its `positive` side, within
/// `tol` along the plane normal. Any value that is not finite is not such a cap.
#[must_use]
pub fn sweep_end_cap_faces(
    cap_origin: [f64; 3],
    cap_normal: [f64; 3],
    plane_origin: [f64; 3],
    plane_normal: [f64; 3],
    positive: bool,
    tol: f64,
) -> bool {
    if !finite3(cap_origin)
        || !finite3(cap_normal)
        || !finite3(plane_origin)
        || !finite3(plane_normal)
        || !tol.is_finite()
    {
        return false;
    }
    let cap_n = Vec3::from_array(cap_normal);
    let plane_n = Vec3::from_array(plane_normal);
    let along = cap_n.dot(plane_n);
    let across = cap_n.cross(plane_n).length();
    let height = (Vec3::from_array(cap_origin) - Vec3::from_array(plane_origin)).dot(plane_n);
    along.is_finite()
        && across.is_finite()
        && height.is_finite()
        && (along > 0.0) == positive
        && across <= 1e-12
        && height.abs() <= tol
}

fn finite3(p: [f64; 3]) -> bool {
    p.into_iter().all(f64::is_finite)
}

fn xy(p: [f64; 2]) -> (f64, f64) {
    (
        p.first().copied().unwrap_or(0.0),
        p.get(1).copied().unwrap_or(0.0),
    )
}

/// Scalar `c + su u + sv v` on the sketch.
#[derive(Clone, Copy)]
struct Aff {
    c: f64,
    su: f64,
    sv: f64,
}

impl Aff {
    fn at(self, u: f64, v: f64) -> f64 {
        self.c + self.su * u + self.sv * v
    }

    fn at_pt(self, p: [f64; 2]) -> f64 {
        let (u, v) = xy(p);
        self.at(u, v)
    }

    fn map(self, k: f64, add: Aff) -> Aff {
        Aff {
            c: self.c * k + add.c,
            su: self.su * k + add.su,
            sv: self.sv * k + add.sv,
        }
    }
}

struct World {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    tangent: Vec3,
    r0: Vec3,
    normal: Vec3,
    target_origin: Vec3,
    ou: f64,
    ov: f64,
    through_axis: bool,
}

impl World {
    fn prepare(
        sketch: Frame,
        axis_origin: [f64; 2],
        axis_dir: [f64; 2],
        target: StopPlane,
    ) -> Option<Self> {
        let (ou, ov) = xy(axis_origin);
        let (du, dv) = xy(axis_dir);
        if !ou.is_finite() || !ov.is_finite() || !du.is_finite() || !dv.is_finite() {
            return None;
        }
        let origin = Vec3::from_array(sketch.origin);
        let x = Vec3::from_array(sketch.axis_x);
        let y = Vec3::from_array(sketch.axis_y);
        let axis_vec = x * du + y * dv;
        let axis_len = axis_vec.length();
        if !(axis_len > MIN_AXIS && axis_len.is_finite()) {
            return None;
        }
        let axis = axis_vec / axis_len;
        let tangent = x.cross(y);
        let r0 = tangent.cross(axis);
        let pivot = origin + x * ou + y * ov;
        let normal = Vec3::from_array(target.normal);
        let target_origin = Vec3::from_array(target.origin);
        if !normal.x.is_finite() || !normal.y.is_finite() || !normal.z.is_finite() {
            return None;
        }
        let roundoff = 4.0 * f64::EPSILON;
        let gap = (pivot - target_origin).length();
        let height = (pivot - target_origin).dot(normal);
        let through_axis =
            normal.dot(axis).abs() <= roundoff && height.abs() <= (roundoff * gap).min(1e-8);
        Some(Self {
            origin,
            x,
            y,
            tangent,
            r0,
            normal,
            target_origin,
            ou,
            ov,
            through_axis,
        })
    }

    /// `(p - pivot) · R0`, with `p` the world point of a sketch point. Linear in `(u, v)`.
    fn radial(&self) -> Aff {
        let su = self.x.dot(self.r0);
        let sv = self.y.dot(self.r0);
        Aff {
            c: -self.ou * su - self.ov * sv,
            su,
            sv,
        }
    }

    /// Signed distance of a sketch point above the target.
    fn height(&self) -> Aff {
        let d = self.origin - self.target_origin;
        Aff {
            c: d.dot(self.normal),
            su: self.x.dot(self.normal),
            sv: self.y.dot(self.normal),
        }
    }
}

fn through_axis(
    world: &World,
    radial: Aff,
    radial_hat: Vec3,
    side: f64,
    segments: &[ProfileSeg],
) -> SweepToPlane {
    let roundoff = 4.0 * f64::EPSILON;
    let a = world.normal.dot(radial_hat);
    let b = world.normal.dot(world.tangent);
    if !a.is_finite() || !b.is_finite() {
        return SweepToPlane::Invalid;
    }
    if a.abs() <= roundoff {
        return SweepToPlane::ProfileInPlane;
    }
    let sign = a.signum();
    let attempt = |end_side: f64| (det::atan2(a.abs(), end_side * b), end_side > 0.0);
    let attempts = [attempt(-sign), attempt(sign)];
    if det::atan2(a.abs(), b.abs()) < THIN {
        return SweepToPlane::ThroughAxis {
            attempts,
            fallback: Fallback::TooClose,
        };
    }
    // Both crossings stay available. A shallow plane is refused only after the caller has
    // tried each end cap, the same order as sweeping to the extremum.
    let fallback = match extremum_result(world, radial, radial_hat, side, segments) {
        SweepToPlane::Extremum(end) => Fallback::Extremum(end),
        SweepToPlane::TooClose => Fallback::TooClose,
        SweepToPlane::ProfileInPlane => Fallback::ProfileInPlane,
        SweepToPlane::OutOfReach
        | SweepToPlane::OnAxis
        | SweepToPlane::Invalid
        | SweepToPlane::ThroughAxis { .. } => Fallback::OutOfReach,
    };
    SweepToPlane::ThroughAxis { attempts, fallback }
}

/// The extremum of signed distance. A plane the orbit never meets is still this angle: the
/// caller trims, and reports a miss only when the trimmed body has no cap on the plane.
fn extremum_result(
    world: &World,
    radial: Aff,
    radial_hat: Vec3,
    side: f64,
    segments: &[ProfileSeg],
) -> SweepToPlane {
    let height = world.height();
    let Some(h_sign) = first_outside_sign(segments, height, WITNESS) else {
        return SweepToPlane::ProfileInPlane;
    };
    let start_positive = h_sign > 0.0;
    let sigma = if start_positive { 1.0 } else { -1.0 };
    let a = -sigma * world.normal.dot(radial_hat);
    let b = -sigma * world.normal.dot(world.tangent);
    let turn = det::hypot(a, b);
    if turn.partial_cmp(&NO_TURN) != Some(core::cmp::Ordering::Greater) {
        return SweepToPlane::OutOfReach;
    }
    let sweep = det::atan2(b, a).rem_euclid(TWO_PI);
    if !(MIN_SWEEP..TWO_PI - MAX_SWEEP_GAP).contains(&sweep) {
        let gain = turn - a;
        let reach = height.map(
            -sigma,
            radial.map(
                side * gain,
                Aff {
                    c: 0.0,
                    su: 0.0,
                    sv: 0.0,
                },
            ),
        );
        let reached = scalar_max(segments, reach) >= -ON_PLANE;
        return if reached {
            SweepToPlane::TooClose
        } else {
            SweepToPlane::OutOfReach
        };
    }
    SweepToPlane::Extremum(Extremum {
        radians: sweep,
        start_positive,
    })
}

fn dominant_sign(segments: &[ProfileSeg], aff: Aff, tol: f64) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for seg in segments {
        for t in critical_times(seg, aff) {
            let s = eval_scalar(seg, aff, t);
            let abs = s.abs();
            if abs.partial_cmp(&tol) != Some(core::cmp::Ordering::Greater) {
                continue;
            }
            let replace = best.is_none_or(|(have, _)| abs >= have);
            if replace {
                best = Some((abs, s.signum()));
            }
        }
    }
    best.map(|(_, sign)| sign)
}

fn first_outside_sign(segments: &[ProfileSeg], aff: Aff, tol: f64) -> Option<f64> {
    for seg in segments {
        if let Some(sign) = first_on_segment(seg, aff, tol) {
            return Some(sign);
        }
    }
    None
}

fn first_on_segment(seg: &ProfileSeg, aff: Aff, tol: f64) -> Option<f64> {
    let mut prev: Option<f64> = None;
    for t in critical_times(seg, aff) {
        let s = eval_scalar(seg, aff, t);
        if !s.is_finite() {
            if s.is_infinite() {
                return Some(s.signum());
            }
            continue;
        }
        match prev {
            None if s.abs() > tol => return Some(s.signum()),
            Some(p) if p.abs() <= tol && s.abs() > tol => return Some(s.signum()),
            _ => prev = Some(s),
        }
    }
    None
}

fn scalar_max(segments: &[ProfileSeg], aff: Aff) -> f64 {
    let mut hi = f64::NEG_INFINITY;
    for seg in segments {
        for t in critical_times(seg, aff) {
            hi = hi.max(eval_scalar(seg, aff, t));
        }
    }
    hi
}

fn eval_scalar(seg: &ProfileSeg, aff: Aff, t: f64) -> f64 {
    match *seg {
        ProfileSeg::Line { a, b } => {
            let (au, av) = xy(a);
            let (bu, bv) = xy(b);
            aff.at(au + (bu - au) * t, av + (bv - av) * t)
        }
        ProfileSeg::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let (s, c) = det::sin_cos(start + sweep * t);
            let (cu, cv) = xy(center);
            aff.at(cu + radius * c, cv + radius * s)
        }
        ProfileSeg::Cubic { p0, p1, p2, p3 } => de_casteljau(
            &[aff.at_pt(p0), aff.at_pt(p1), aff.at_pt(p2), aff.at_pt(p3)],
            t,
        ),
        ProfileSeg::Conic { a, apex, b, w } => {
            eval_conic(aff.at_pt(a), aff.at_pt(apex), aff.at_pt(b), w, t)
        }
        ProfileSeg::Bezier { n, p } => {
            let mut c = [0.0; 10];
            let degree = bezier_degree(n);
            for i in 0..=degree {
                if let (Some(slot), Some(pt)) = (c.get_mut(i), p.get(i)) {
                    *slot = aff.at_pt(*pt);
                }
            }
            de_casteljau(c.get(..=degree).unwrap_or(c.as_slice()), t)
        }
        ProfileSeg::Rational { n, p, w } => {
            let (a, k) = rational_controls(aff, n, &p, &w);
            let d = de_casteljau(&k, t);
            if d > 0.0 && d.is_finite() {
                de_casteljau(&a, t) / d
            } else {
                f64::NAN
            }
        }
    }
}

/// A rational piece's scalar `s = A / W` in homogeneous Bernstein form: `A_i = w_i s_i` and
/// `W_i = w_i`, `i` in `0..=n` (`n` at most 9).
fn rational_controls(aff: Aff, n: u8, p: &[[f64; 2]; 10], w: &[f64; 10]) -> (Vec<f64>, Vec<f64>) {
    p.iter()
        .zip(w)
        .take(bezier_degree(n) + 1)
        .map(|(q, k)| (aff.at_pt(*q) * k, *k))
        .unzip()
}

/// `C(n, k)` for `n` at most 16: exact, each step an integer below `2^53`.
fn binomial(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    (0..k.min(n - k)).fold(1.0, |v, i| v * (n - i) as f64 / (i + 1) as f64)
}

/// The numerator `N = A' W - A W'` of the derivative of `A / W` (degree `p`, both in Bernstein
/// form), in Bernstein form of degree `2p - 2`. From `B_i' = B_i (i / t - (p - i) / (1 - t))`,
/// `B_i' B_j - B_i B_j' = (i - j) B_i B_j / (t (1 - t))`, and `B_i B_j / (t (1 - t)) = C(p, i)
/// C(p, j) / C(2p - 2, i + j - 1) B_(i+j-1)^(2p-2)` for `1 <= i + j <= 2p - 1`; pairing `(i, j)`
/// with `(j, i)`, `N_k = Σ_(i > j, i + j = k + 1) (i - j) C(p, i) C(p, j) / C(2p - 2, k) (A_i
/// W_j - A_j W_i)`. Its sign is the sign of the derivative wherever `W > 0`.
fn rational_derivative_numerator(a: &[f64], w: &[f64]) -> Vec<f64> {
    let p = a.len().min(w.len()).saturating_sub(1);
    if p == 0 {
        return Vec::new();
    }
    let m = 2 * p - 2;
    (0..=m)
        .map(|k| {
            let sum: f64 = (0..=p)
                .filter_map(|i| {
                    let j = (k + 1).checked_sub(i).filter(|&j| j < i)?;
                    let (ai, aj, wi, wj) = (a.get(i)?, a.get(j)?, w.get(i)?, w.get(j)?);
                    Some((i - j) as f64 * binomial(p, i) * binomial(p, j) * (ai * wj - aj * wi))
                })
                .sum();
            sum / binomial(m, k)
        })
        .collect()
}

fn eval_conic(sa: f64, sapex: f64, sb: f64, w: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    let d = u * u + 2.0 * w * u * t + t * t;
    let n = sa * u * u + 2.0 * w * sapex * u * t + sb * t * t;
    if !d.is_finite() || !n.is_finite() || d.abs() <= 1e-18 * (1.0 + n.abs()) {
        return f64::NAN;
    }
    n / d
}

/// Parameters in `[0, 1]` where an affine scalar on `seg` can be extreme, in order, including
/// both ends. Between them the scalar is monotone (a pole is split into the two sides).
fn critical_times(seg: &ProfileSeg, aff: Aff) -> Vec<f64> {
    let mut ts = vec![0.0, 1.0];
    match *seg {
        ProfileSeg::Line { .. } => {}
        ProfileSeg::Arc {
            radius,
            start,
            sweep,
            ..
        } => arc_extrema(aff, radius, start, sweep, &mut ts),
        ProfileSeg::Cubic { p0, p1, p2, p3 } => {
            let b = [aff.at_pt(p0), aff.at_pt(p1), aff.at_pt(p2), aff.at_pt(p3)];
            push_roots(&derivative_controls(&b), &mut ts);
        }
        ProfileSeg::Conic { a, apex, b, w } => {
            conic_extrema(aff.at_pt(a), aff.at_pt(apex), aff.at_pt(b), w, &mut ts);
        }
        ProfileSeg::Bezier { n, p } => {
            let degree = bezier_degree(n);
            let mut b = [0.0; 10];
            for i in 0..=degree {
                if let (Some(slot), Some(pt)) = (b.get_mut(i), p.get(i)) {
                    *slot = aff.at_pt(*pt);
                }
            }
            push_roots(
                &derivative_controls(b.get(..=degree).unwrap_or(b.as_slice())),
                &mut ts,
            );
        }
        // positive weights: no pole, the extremes are the derivative numerator's roots
        ProfileSeg::Rational { n, p, w } => {
            let (a, k) = rational_controls(aff, n, &p, &w);
            push_roots(&rational_derivative_numerator(&a, &k), &mut ts);
        }
    }
    ts.retain(|t| t.is_finite() && (0.0..=1.0).contains(t));
    ts.sort_by(f64::total_cmp);
    ts.dedup();
    if ts.is_empty() {
        ts.extend([0.0, 1.0]);
    }
    ts
}

fn bezier_degree(n: u8) -> usize {
    usize::from(n).min(9)
}

fn arc_extrema(aff: Aff, radius: f64, start: f64, sweep: f64, ts: &mut Vec<f64>) {
    // s(θ) = C + A cos θ + B sin θ, θ = start + sweep t. Extrema at atan2(B, A) + kπ.
    let a = radius * aff.su;
    let b = radius * aff.sv;
    if !a.is_finite() || !b.is_finite() || !start.is_finite() || !sweep.is_finite() || sweep == 0.0
    {
        return;
    }
    let alpha = det::atan2(b, a);
    let end = start + sweep;
    let (lo, hi) = if start <= end {
        (start, end)
    } else {
        (end, start)
    };
    if !lo.is_finite() || !hi.is_finite() {
        return;
    }
    // A full turn already holds both the peak and the trough; listing every later copy adds nothing.
    let span = (hi - lo).min(TWO_PI + PI);
    let mut k = ((lo - alpha) / PI).floor();
    if !k.is_finite() {
        return;
    }
    for _ in 0..8 {
        let theta = alpha + k * PI;
        if theta > lo + span + 1e-9 {
            break;
        }
        if theta >= lo - 1e-9 && theta <= hi + 1e-9 {
            let t = (theta - start) / sweep;
            if t.is_finite() {
                ts.push(t.clamp(0.0, 1.0));
            }
        }
        k += 1.0;
    }
}

fn conic_extrema(sa: f64, sapex: f64, sb: f64, w: f64, ts: &mut Vec<f64>) {
    // s = N/D on [0, 1]. N' D - N D' is cubic; a zero of D is a pole, extreme on each side.
    let d0 = 1.0;
    let d1 = 2.0 * (w - 1.0);
    let d2 = 2.0 * (1.0 - w);
    let n0 = sa;
    let n1 = -2.0 * sa + 2.0 * w * sapex;
    let n2 = sa - 2.0 * w * sapex + sb;
    let np0 = n1;
    let np1 = 2.0 * n2;
    let dp0 = d1;
    let dp1 = 2.0 * d2;
    let w0 = np0 * d0 - n0 * dp0;
    let w1 = np0 * d1 + np1 * d0 - (n0 * dp1 + n1 * dp0);
    let w2 = np0 * d2 + np1 * d1 - (n1 * dp1 + n2 * dp0);
    let w3 = np1 * d2 - n2 * dp1;
    // Power basis to Bernstein of degree 3.
    let bern = [
        w0,
        w0 + w1 / 3.0,
        w0 + (2.0 / 3.0) * w1 + w2 / 3.0,
        w0 + w1 + w2 + w3,
    ];
    push_roots(&bern, ts);
    let denom = [d0, d0 + d1 / 2.0, d0 + d1 + d2];
    for t in bernstein_roots(&denom) {
        if t > 0.0 && t < 1.0 {
            ts.push((t - 1e-8).max(0.0));
            ts.push((t + 1e-8).min(1.0));
        }
    }
}

fn derivative_controls(b: &[f64]) -> Vec<f64> {
    let n = b.len().saturating_sub(1);
    if n == 0 {
        return Vec::new();
    }
    let scale = n as f64;
    b.windows(2)
        .map(|w| scale * (w.get(1).copied().unwrap_or(0.0) - w.first().copied().unwrap_or(0.0)))
        .collect()
}

fn push_roots(bernstein: &[f64], ts: &mut Vec<f64>) {
    if bernstein.is_empty() {
        return;
    }
    for t in bernstein_roots(bernstein) {
        if t > 0.0 && t < 1.0 {
            ts.push(t);
        }
    }
}

fn de_casteljau(c: &[f64], t: f64) -> f64 {
    let mut a = [0.0; 10];
    let n = c.len().min(10);
    for (i, v) in c.iter().take(n).enumerate() {
        if let Some(slot) = a.get_mut(i) {
            *slot = *v;
        }
    }
    for len in (1..n).rev() {
        for i in 0..len {
            let left = a.get(i).copied().unwrap_or(0.0);
            let right = a.get(i + 1).copied().unwrap_or(0.0);
            if let Some(slot) = a.get_mut(i) {
                *slot = left * (1.0 - t) + right * t;
            }
        }
    }
    a.first().copied().unwrap_or(0.0)
}

/// Real roots in `[0, 1]` of a Bernstein polynomial, isolated by Descartes' rule on its
/// coefficients and bisected to rounding.
fn bernstein_roots(b: &[f64]) -> Vec<f64> {
    if b.is_empty() || !b.iter().all(|x| x.is_finite()) {
        return Vec::new();
    }
    let size = b.iter().fold(0.0_f64, |m, x| m.max(x.abs())).max(1.0);
    let zero = ROOT_ROUNDING * size;
    let mut out = Vec::new();
    let mut todo = vec![(b.to_vec(), 0.0_f64, 1.0_f64, 0_u32)];
    let mut halved = 0_usize;
    while let Some((c, lo, hi, depth)) = todo.pop() {
        let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
            continue;
        };
        if !c.iter().all(|x| x.is_finite()) {
            continue;
        }
        if c.iter().all(|x| x.abs() <= zero) {
            out.extend([lo, hi]);
            continue;
        }
        if first == 0.0 {
            out.push(lo);
        }
        if last == 0.0 {
            out.push(hi);
        }
        let signs: Vec<bool> = c.iter().filter(|x| **x != 0.0).map(|x| *x > 0.0).collect();
        let changes = signs.windows(2).filter(|w| w.first() != w.get(1)).count();
        if changes == 0 {
            continue;
        }
        if changes == 1 && first != 0.0 && last != 0.0 {
            out.push(lo + (hi - lo) * bisect(&c));
            continue;
        }
        halved += 1;
        if depth >= ROOT_HALVINGS || halved > ROOT_PIECES {
            out.push(0.5 * (lo + hi));
            continue;
        }
        let mid = 0.5 * (lo + hi);
        let (left, right) = split_half(&c);
        todo.push((right, mid, hi, depth + 1));
        todo.push((left, lo, mid, depth + 1));
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

fn split_half(c: &[f64]) -> (Vec<f64>, Vec<f64>) {
    let mut q = c.to_vec();
    let (mut before, mut after) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (q.first(), q.last()) {
        before.push(first);
        after.push(last);
        if q.len() < 2 {
            break;
        }
        let next: Vec<f64> = q
            .windows(2)
            .map(|w| 0.5 * (w.first().copied().unwrap_or(0.0) + w.get(1).copied().unwrap_or(0.0)))
            .collect();
        q = next;
    }
    after.reverse();
    (before, after)
}

fn bisect(c: &[f64]) -> f64 {
    let rising = c.first().is_some_and(|x| *x < 0.0);
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..ROOT_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if !(lo < mid && mid < hi) {
            break;
        }
        let left = split_at(c, mid);
        let Some(&f) = left.last() else { break };
        if f == 0.0 {
            return mid;
        }
        if (f < 0.0) == rising {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

fn split_at(c: &[f64], t: f64) -> Vec<f64> {
    let mut q = c.to_vec();
    let mut before = Vec::new();
    while let Some(&first) = q.first() {
        before.push(first);
        if q.len() < 2 {
            break;
        }
        let next: Vec<f64> = q
            .windows(2)
            .map(|w| {
                let p = w.first().copied().unwrap_or(0.0);
                let r = w.get(1).copied().unwrap_or(0.0);
                p + (r - p) * t
            })
            .collect();
        q = next;
    }
    before
}
