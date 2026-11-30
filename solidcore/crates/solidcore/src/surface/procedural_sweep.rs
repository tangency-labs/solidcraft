//! A swept wall stored as its definition (#2572, not upstream): the profile curve carried
//! by a screw motion about an axis, in closed form, beside its net B, the rational
//! B-spline wall [`crate::sweep::screw`] builds, and the net's certified distance from it,
//! `|B - S| <= bound`. The contract is the procedural blends'
//! ([`crate::surface::procedural_blend`]): a caller whose [`NetScope`] asks for a tolerance
//! at or above the bound reads the net, a tighter one reads S.
//!
//! **The definition.** At the face's `(u, v)` (through its map, which the net's reversals,
//! reparametrisations and swaps move), `w` is the profile's parameter and `t` the net's
//! parameter across the turns, whose knots are the wall's stations `t_0 < .. < t_n`
//! (radians of turn). S is the profile point `P(w)` turned by `theta(t)` about the axis
//! through `o` along the unit `k`, lifted `pitch theta / (2 pi)` along it, and first moved
//! `delta(theta)` along the unit radial direction `e` (the radial law, piecewise linear
//! in theta, held beyond its ends):
//!
//! `S(w, t) = o + R_k(theta) (P(w) - o + e delta(theta)) + k pitch theta / (2 pi)`.
//!
//! On the span `[t_i, t_i+1]`, with `s = 2 (t - t_i) / (t_i+1 - t_i) - 1` and
//! `tau_i = tan(h_i / 2)` (`h_i` the span's half angle), `theta = mid_i + 2 atan(tau_i s)`:
//! the angle the net's rational quadratic arc turns a point to at the same parameter, so S
//! and B are compared point for point. Each span keeps its own half angle: a wall joined
//! from pieces of different span widths ([`crate::sweep::screw`]'s joined walls) has
//! spans of more than one.
//!
//! **The bound.** The net is the profile's NURBS across, and across the turns each control
//! point's path: an exact rational quadratic arc (weights `1, cos h, 1`), its lift and
//! offset the same rational quadratic of their values at the span's ends and middle.
//! The screw motion at a fixed angle is affine in the point, so `B - S` is the same
//! for every profile point: per span, along `k` the lift's error `lambda E_l(x)`
//! (`lambda = |pitch| / (2 pi)`, `x = tau s`), and square to it the offset's
//! `(D / 2) E_o(x)` (`D` the law's change across the span). With `K = 2 (1 + tau^2)
//! atan(tau) / tau`,
//!
//! - `E_l(x) = K x / (1 + x^2) - 2 atan x`, odd, nought at `x = 0, +-tau`, its extreme at
//!   `x*^2 = (K - 2) / (K + 2)`: `max |E_l| = E_l(x*)` ([`lift_error_bound`]);
//! - `E_o(x) = (x (1 - tau^2) / tau - A(x) (1 - x^2), tau + x^2 / tau - 2 x A(x)) / (1 + x^2)`,
//!   `A(x) = atan x / atan tau`, its largest length by interval branch and bound over
//!   `[0, tau]` ([`offset_error_bound`]).
//!
//! Both are enclosed in rounded interval arithmetic ([`Ivl`], `atan` by its alternating
//! series with its remainder), never sampled. The bound is
//! `sqrt((lambda E_l*)^2 + (D / 2 E_o*)^2)` plus a floor ([`ProceduralSweep::floor`]), a
//! forward error bound of computing the net and of evaluating B and S; with spans of more
//! than one half angle, the largest of that over the half angles, each with the largest
//! `|D|` of its spans.
//!
//! **Two motions, one kind (slice 2).** A wall swept along a general path ([`path`],
//! [`PathMotion`]) is the same definition with another motion: the profile carried along the
//! path in the path's rotation-minimizing frame, in closed form, the net
//! across a map from its parameter to the path's, and the bound an enclosure of the net
//! against it (the module's docs state the frame rule and the enclosure).
//!
//! The definition keeps no analytic kind of its own: the face's surface stays a B-spline,
//! so every match on its kind still sees the wall; the definition rides on the surface
//! ([`crate::surface::surface::Surface::procedural_sweep`]) as an exact round's does. A
//! copy or a piece of the net carries it (a piece keeps its parameters); an extension, a
//! mirror, an offset and any other new surface keep none.
//!
//! Deviations: none (no upstream counterpart). No recursion.

// The range tests are NaN-safe negations (`!(x > y)`), as `sweep::screw`'s.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod checked;
mod derivatives;
mod offset;
mod offset_profile;
pub(crate) use offset_profile::affine_source;
mod refined_net;
pub mod screw_offset;

use crate::math::det;
use std::f64::consts::TAU;
use std::sync::OnceLock;

use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::recertify::transform_rounding;
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::Point2;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::math::gamma;
use crate::nurbs::srf_adv::p6::SweepTrace;
use crate::surface::procedural_blend::{BlendRef, NetScope};

pub(crate) mod cylinder_section;
pub mod path;
pub mod record;

pub use path::PathMotion;

const OP_CREATE: &str = "surface::procedural_sweep::ProceduralSweep::create";
const OP_MOTION: &str = "surface::procedural_sweep::ScrewMotion::new";
const OP_LAW: &str = "surface::procedural_sweep::RadialLaw::new";
/// A screw definition's `S`, `S_w`, `S_t` and `S_wt` at one `(w, t)`.
type ScrewPartials = (Vec3, Vec3, Vec3, Vec3);
/// The checked turn and rotation a screw evaluation took.
type TurnedBy = (checked::Turn, checked::Rotation);
const OP_EVAL: &str = "surface::procedural_sweep::ProceduralSweep::evaluate_definition";
const OP_EXACT: &str = "surface::procedural_sweep::SweepRef::evaluate";

/// The widest half angle of a span of a screw sweep's net: its spans turn at most an
/// eighth of a turn ([`crate::sweep::screw`]), so `tau <= tan(pi / 16)`.
pub const MAX_HALF_ANGLE: f64 = TAU / 16.0;

/// The most terms of a series taken ([`alternating`]): for `|x| <= 1/2` the remainder of
/// `atan`'s is then below `2^-129 / 129`.
const SERIES_TERMS: u32 = 64;

/// The relative excess over the largest offset error at which the branch and bound stops.
const SUP_REL: f64 = 1e-3;

/// The most boxes the branch and bound splits.
const SUP_STEPS: usize = 4096;

/// A radial law: the offset `delta(theta)` along the unit `direction`, square to the
/// axis, piecewise linear through `(angles, offsets)` (radians of turn, ascending) and
/// held at its first and last offsets beyond them.
#[derive(Debug, Clone, PartialEq)]
pub struct RadialLaw {
    direction: Vec3,
    angles: Vec<f64>,
    offsets: Vec<f64>,
}

impl RadialLaw {
    /// A law through `angles` and `offsets` along `direction` (made unit).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a direction not finite or of no length, no angles, angles and
    /// offsets of different counts, a number not finite or angles not strictly ascending.
    pub fn new(direction: Vec3, angles: Vec<f64>, offsets: Vec<f64>) -> Result<Self> {
        let n = direction.length();
        if !(n.is_finite() && n > 0.0) {
            return Err(SolidError::invalid_input(
                OP_LAW,
                "a law's direction has a finite, non-zero length",
            ));
        }
        if angles.is_empty() || angles.len() != offsets.len() {
            return Err(SolidError::invalid_input(
                OP_LAW,
                "a law has an offset at each of its angles, at least one",
            ));
        }
        let finite = angles.iter().chain(&offsets).all(|x| x.is_finite());
        let ascending = angles.windows(2).all(|w| matches!(w, [a, b] if a < b));
        if !(finite && ascending) {
            return Err(SolidError::invalid_input(
                OP_LAW,
                "a law's angles ascend strictly and its numbers are finite",
            ));
        }
        Ok(Self {
            direction: direction * (1.0 / n),
            angles,
            offsets,
        })
    }

    /// The unit direction the offset moves the profile along.
    #[must_use]
    pub const fn direction(&self) -> Vec3 {
        self.direction
    }

    /// The angles, radians of turn.
    #[must_use]
    pub fn angles(&self) -> &[f64] {
        &self.angles
    }

    /// The offsets at the angles.
    #[must_use]
    pub fn offsets(&self) -> &[f64] {
        &self.offsets
    }

    /// The offset at angle `a`.
    #[must_use]
    pub fn offset(&self, a: f64) -> f64 {
        let (Some(&a0), Some(&o0)) = (self.angles.first(), self.offsets.first()) else {
            return 0.0;
        };
        if !(a > a0) {
            return o0;
        }
        for (wa, wo) in self.angles.windows(2).zip(self.offsets.windows(2)) {
            if let (&[a_prev, a_i], &[o_prev, o_i]) = (wa, wo) {
                if a <= a_i {
                    return o_prev + (o_i - o_prev) * (a - a_prev) / (a_i - a_prev);
                }
            }
        }
        self.offsets.last().copied().unwrap_or(0.0)
    }

    /// The slope `d delta / d theta` on `[from, to]`, where the law is linear (its angles
    /// bound the walls' pieces): the slope of its segment holding the middle, 0 where it
    /// is held.
    fn slope_over(&self, from: f64, to: f64) -> f64 {
        let mid = 0.5 * (from + to);
        for (wa, wo) in self.angles.windows(2).zip(self.offsets.windows(2)) {
            if let (&[a0, a1], &[o0, o1]) = (wa, wo) {
                if a0 <= mid && mid <= a1 {
                    return (o1 - o0) / (a1 - a0);
                }
            }
        }
        0.0
    }

    /// An upper bound of `|d delta / d theta|` over the segments meeting `(from, to)`.
    fn largest_slope_over(&self, from: f64, to: f64) -> f64 {
        let mut most = 0.0_f64;
        for (wa, wo) in self.angles.windows(2).zip(self.offsets.windows(2)) {
            if let (&[a0, a1], &[o0, o1]) = (wa, wo) {
                if a0 < to && a1 > from {
                    let slope = (Ivl::from(o1) - Ivl::from(o0)) / (Ivl::from(a1) - Ivl::from(a0));
                    most = most.max(slope.mag());
                }
            }
        }
        most
    }

    /// The largest offset's size.
    fn largest_offset(&self) -> f64 {
        self.offsets.iter().fold(0.0_f64, |m, o| m.max(o.abs()))
    }
}

/// A screw motion: about the axis through `origin` along the unit `axis`, rising `pitch`
/// per turn (signed), with an optional radial law.
#[derive(Debug, Clone, PartialEq)]
pub struct ScrewMotion {
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    law: Option<RadialLaw>,
}

impl ScrewMotion {
    /// The motion about `axis` (made unit) through `origin`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an origin or pitch not finite, a pitch of 0 or an axis not
    /// finite or of no length.
    pub fn new(origin: Point3, axis: Vec3, pitch: f64, law: Option<RadialLaw>) -> Result<Self> {
        let finite = origin.x.is_finite() && origin.y.is_finite() && origin.z.is_finite();
        let n = axis.length();
        if !(finite && pitch.is_finite() && pitch != 0.0 && n.is_finite() && n > 0.0) {
            return Err(SolidError::invalid_input(
                OP_MOTION,
                "a screw motion has a finite origin, a finite non-zero pitch and an axis",
            ));
        }
        Ok(Self {
            origin,
            axis: axis * (1.0 / n),
            pitch,
            law,
        })
    }

    /// A point of the axis.
    #[must_use]
    pub const fn origin(&self) -> Point3 {
        self.origin
    }

    /// The unit axis.
    #[must_use]
    pub const fn axis(&self) -> Vec3 {
        self.axis
    }

    /// The rise per turn.
    #[must_use]
    pub const fn pitch(&self) -> f64 {
        self.pitch
    }

    /// The radial law, if any.
    #[must_use]
    pub const fn law(&self) -> Option<&RadialLaw> {
        self.law.as_ref()
    }

    /// Rodrigues: `v` turned right-handed about the axis by `a`.
    #[cfg(test)]
    fn turn(&self, v: Vec3, a: f64) -> Vec3 {
        let k = self.axis;
        v * det::cos(a) + k.cross(v) * det::sin(a) + k * (k.dot(v) * (1.0 - det::cos(a)))
    }

    /// The lift at angle `a`.
    fn lift(&self, a: f64) -> f64 {
        self.pitch * a / TAU
    }

    /// The radial move at angle `a` and its rate in `a`.
    fn shift(&self, a: f64, slope: f64) -> (Vec3, Vec3) {
        match &self.law {
            Some(l) => (l.direction * l.offset(a), l.direction * slope),
            None => (Vec3::ZERO, Vec3::ZERO),
        }
    }
}

/// How the face's `(u, v)` give the definition's `(w, t)`: `(p, q)` is `(u, v)`, or
/// `(v, u)` when swapped, and `w = a[0] + b[0] p`, `t = a[1] + b[1] q`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct SweepMap {
    a: [f64; 2],
    b: [f64; 2],
    swapped: bool,
}

impl Default for SweepMap {
    fn default() -> Self {
        Self {
            a: [0.0, 0.0],
            b: [1.0, 1.0],
            swapped: false,
        }
    }
}

/// How a sweep carries its profile: one definition kind, two motions (#2572).
#[derive(Debug, Clone)]
pub enum Motion {
    /// A screw motion about an axis (slice 1, [`crate::sweep::screw`]).
    Screw(ScrewMotion),
    /// The profile along a general path in a frame (slice 2, [`path`]).
    Path(PathMotion),
}

/// A swept wall by its definition (module docs).
#[derive(Clone)]
pub struct ProceduralSweep {
    profile: BSplineCurve,
    offset: Option<offset_profile::OffsetProfile>,
    motion: Motion,
    stations: Vec<f64>,
    /// Each span's half angle (one per span; empty for a path motion).
    halves: Vec<f64>,
    /// `tan(h_i / 2)` of each span's half angle.
    taus: Vec<f64>,
    bound: f64,
    map: SweepMap,
    /// A successful definition-wide runtime proof, never a sampled point result.
    /// Every mutation of S or its parameter map invalidates this independent slot.
    runtime_allowance: OnceLock<f64>,
    /// Values the checked evaluator derives from the definition alone (its exact
    /// screw section, each station span's turn constants, its latest checked turns and
    /// points), cleared with `runtime_allowance`: a hit returns the bits a fresh
    /// derivation would. Copies share it until one is edited, since every edit clears it
    /// first (and replaces it in that copy alone).
    checked_cache: std::sync::Arc<checked::CheckedCache>,
    /// The definition is the wall's label only ([`ProceduralSweep::is_label`]).
    label: bool,
    /// The wall and its rational trims were constructed together on the net.
    net_boundary: bool,
}

/// The stored definition, omitting its cache state and inactive flags.
#[allow(clippy::missing_fields_in_debug)] // querying a sweep does not change its debug output
impl std::fmt::Debug for ProceduralSweep {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("ProceduralSweep");
        d.field("profile", &self.profile)
            .field("motion", &self.motion)
            .field("stations", &self.stations)
            .field("halves", &self.halves)
            .field("taus", &self.taus)
            .field("bound", &self.bound)
            .field("map", &self.map);
        if let Some(offset) = &self.offset {
            d.field("offset", offset);
        }
        if self.label {
            d.field("label", &self.label);
        }
        if self.net_boundary {
            d.field("net_boundary", &self.net_boundary);
        }
        d.finish()
    }
}

/// Not upstream: a screw-swept wall's content digest ([`crate::geom::content`]), so the
/// incremental check meets an unchanged thread or coil wall again (#11615): every field, the
/// profile, the motion, the stations, the spans' half angles and their tangents, the bound, the
/// net's map, whether it is a label and whether its trims were built on the net (the runtime
/// proof and the checked cache are derived, not content). A path motion's spans carry frames
/// with no digest yet, and neither does an offset wall's offset profile, so a wall swept along a
/// path or offset answers `None` and is tested in full, as before.
impl crate::geom::content::Content for ProceduralSweep {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            profile,
            motion,
            stations,
            halves,
            taus,
            bound,
            map,
            label,
            offset,
            runtime_allowance: _,
            checked_cache: _,
            net_boundary,
        } = self;
        let Motion::Screw(screw) = motion else {
            return None;
        };
        // An offset wall's profile offset has no digest yet: it is tested in full, as before.
        if offset.is_some() {
            return None;
        }
        d.tag(0x5C3E);
        profile.content(d)?;
        screw.content(d)?;
        d.f64s(stations);
        d.f64s(halves);
        d.f64s(taus);
        d.f64(*bound);
        map.content(d)?;
        d.bool(*label);
        d.bool(*net_boundary);
        Some(())
    }
}

impl crate::geom::content::Content for ScrewMotion {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            origin,
            axis,
            pitch,
            law,
        } = self;
        origin.content(d)?;
        axis.content(d)?;
        d.f64(*pitch);
        d.bool(law.is_some());
        if let Some(law) = law {
            law.content(d)?;
        }
        Some(())
    }
}

impl crate::geom::content::Content for RadialLaw {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self {
            direction,
            angles,
            offsets,
        } = self;
        direction.content(d)?;
        d.f64s(angles);
        d.f64s(offsets);
        Some(())
    }
}

impl crate::geom::content::Content for SweepMap {
    fn content(&self, d: &mut crate::geom::content::Digest) -> Option<()> {
        let Self { a, b, swapped } = self;
        d.f64s(a);
        d.f64s(b);
        d.bool(*swapped);
        Some(())
    }
}

/// `sum_{n >= 0} (-1)^n c(n) p0 r^n` enclosed, for `0 <= p0`, `0 <= r` and terms that fall
/// in size from the first (an alternating series): its partial sum until a term is below
/// `2^-64` of the sum or after [`SERIES_TERMS`] terms, widened by the first term left out,
/// which bounds the rest. `p0` and `r` are intervals, so the sum holds for every series
/// they hold.
fn alternating(p0: Ivl, r: Ivl, c: impl Fn(u32) -> Ivl) -> Ivl {
    let mut power = p0;
    let mut sum = Ivl::from(0.0);
    let mut n = 0;
    // `term` is always `c(n) * power` for the current `n` and `power`: the term tested
    // against the sum is the one added next, and the one left out is the remainder, each
    // formed once.
    let mut term = c(n) * power;
    while n < SERIES_TERMS {
        sum = if n % 2 == 0 { sum + term } else { sum - term };
        power = power * r;
        n += 1;
        term = c(n) * power;
        if term.mag() <= sum.mig() * det::powi(2.0, -64) {
            break;
        }
    }
    let rest = term.mag();
    sum + Ivl::new(-rest, rest)
}

/// `1 / m` enclosed, kept for the `m` the series' coefficients take ([`RECIPROCALS`]).
fn reciprocal(m: u32) -> Ivl {
    static KEPT: OnceLock<[Ivl; RECIPROCALS]> = OnceLock::new();
    let kept = KEPT.get_or_init(|| {
        std::array::from_fn(|m| reciprocal_formed(u32::try_from(m).unwrap_or(u32::MAX)))
    });
    usize::try_from(m)
        .ok()
        .and_then(|m| kept.get(m))
        .copied()
        .unwrap_or_else(|| reciprocal_formed(m))
}

/// How many [`reciprocal`]s are kept: every `1 / (2n + 1)` and `1 / (2n + 3)` the series
/// take for `n <= SERIES_TERMS`. A pure function of `m`, so a kept one is the one formed.
const RECIPROCALS: usize = 2 * SERIES_TERMS as usize + 4;

/// `1 / m` enclosed, formed.
fn reciprocal_formed(m: u32) -> Ivl {
    Ivl::from(1.0) / Ivl::from(f64::from(m))
}

/// `atan(x)` enclosed for `0 <= x <= 1/2`: `sum (-1)^n x^(2n+1) / (2n+1)` (the whole line
/// outside).
fn atan_point(x: f64) -> Ivl {
    if !(0.0..=0.5).contains(&x) {
        return Ivl::whole();
    }
    let xi = Ivl::from(x);
    alternating(xi, xi * xi, |n| reciprocal(2 * n + 1))
}

/// `atan` over `x`, `0 <= x <= 1/2` (it rises).
fn atan_ivl(x: Ivl) -> Ivl {
    Ivl::new(atan_point(x.lo).lo, atan_point(x.hi).hi)
}

/// `max |E_l|` over a span of `tau = tan(h / 2)`, `0 < tau <= 1/2`, enclosed from above
/// (module docs): in radians of turn, how far the net's rational quadratic lift leads or
/// lags the true one. `E_l` is a difference of numbers far larger than it, so both it and
/// `K - 2` are taken as their own series, which do not cancel:
///
/// - `K - 2 = 4 sum_{n >= 1} (-1)^(n-1) tau^(2n) / (4 n^2 - 1)` (from `(1 + tau^2) atan(tau)
///   / tau`);
/// - `E_l(x) = (K - 2) x / (1 + x^2) + 2 sum_{i >= 1} (-1)^i 2i / (2i + 1) x^(2i+1)` (from
///   `2 x / (1 + x^2) - 2 atan x`), its terms falling for `x <= 1/2`.
///
/// Both are alternating with falling terms, so [`alternating`] encloses them; `E_l` is
/// taken over an interval holding `x*`.
fn lift_error_bound(tau: f64) -> f64 {
    if !(tau > 0.0 && tau <= 0.5) {
        return f64::INFINITY;
    }
    let one = Ivl::from(1.0);
    let four = Ivl::from(4.0);
    let t2 = Ivl::from(tau) * Ivl::from(tau);
    let kappa = four * alternating(t2, t2, |n| reciprocal((2 * n + 1) * (2 * n + 3)));
    let x2 = kappa / (four + kappa);
    let x = x2.sqrt();
    let x3 = x * x2;
    let series = alternating(x3, x2, |n| {
        Ivl::from(f64::from(2 * n + 2)) * reciprocal(2 * n + 3)
    });
    let e = kappa * x / (one + x2) - Ivl::from(2.0) * series;
    e.mag()
}

/// `|E_o|^2` over `x` (module docs).
fn offset_error_sq(tau: f64, x: Ivl) -> Ivl {
    let one = Ivl::from(1.0);
    let two = Ivl::from(2.0);
    let t = Ivl::from(tau);
    let a = atan_ivl(x) / atan_point(tau);
    let x2 = x * x;
    let den = one + x2;
    let ex = (x * (one - t * t) / t - a * (one - x2)) / den;
    let ey = (t + x2 / t - two * x * a) / den;
    ex * ex + ey * ey
}

/// The largest `|E_o|` over a span of `tau`, enclosed from above by interval branch and
/// bound over `[0, tau]` (`|E_o|` is even): the box of the largest upper end is split
/// until it is within [`SUP_REL`] of a value the function takes, or after [`SUP_STEPS`]
/// splits; the answer is that box's upper end, which no box exceeds.
fn offset_error_bound(tau: f64) -> f64 {
    let f = |lo: f64, hi: f64| offset_error_sq(tau, Ivl::new(lo, hi));
    let mut boxes: Vec<(f64, f64, f64)> = vec![(f(0.0, tau).hi, 0.0, tau)];
    let mut lower = f(0.0, 0.0).lo.max(f(tau, tau).lo);
    for _ in 0..SUP_STEPS {
        let Some((at, &(up, lo, hi))) = boxes
            .iter()
            .enumerate()
            .max_by(|x, y| x.1 .0.total_cmp(&y.1 .0))
        else {
            break;
        };
        let mid = 0.5 * (lo + hi);
        let open = up > lower + SUP_REL * lower.abs();
        if !(open && lo < mid && mid < hi) {
            return Ivl::new(0.0, up).sqrt().hi;
        }
        boxes.swap_remove(at);
        lower = lower.max(f(mid, mid).lo);
        boxes.push((f(lo, mid).hi, lo, mid));
        boxes.push((f(mid, hi).hi, mid, hi));
    }
    let up = boxes.iter().fold(0.0_f64, |m, b| m.max(b.0));
    Ivl::new(0.0, up).sqrt().hi
}

impl ProceduralSweep {
    /// Builds a screw definition whose arc spans are defined by the station differences.
    pub(crate) fn create_for_station_widths(
        profile: &BSplineCurve,
        motion: ScrewMotion,
        stations: &[f64],
        half: f64,
    ) -> Result<Self> {
        if !(half > 0.0 && half <= MAX_HALF_ANGLE) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "the supplied half angle is outside the certified limit",
            ));
        }
        let mut halves = Vec::new();
        for pair in stations.windows(2) {
            let [a, b] = *pair else {
                continue;
            };
            let span = b - a;
            let half = 0.5 * span;
            // TwoSum's residual distinguishes a width that rounded down to the limit.
            let bv = span - b;
            let av = span - bv;
            let above_limit = half == MAX_HALF_ANGLE && (b - av) + (-a - bv) > 0.0;
            if !(half > 0.0 && half <= MAX_HALF_ANGLE) || above_limit {
                return Err(SolidError::invalid_input(
                    OP_CREATE,
                    "a station span exceeds the certified half-angle limit",
                ));
            }
            halves.push(half);
        }
        Self::create(profile, motion, stations, &halves)
    }

    /// The definition of the wall `sweep::screw` builds from `profile` over `stations`
    /// (the net's knots across the turns, radians, ascending) with spans of half angles
    /// `halves` (one per span, in order), under `motion`; its bound certified
    /// ([`ProceduralSweep::certify`]).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a profile not of dimension 3 or with numbers not finite or
    /// weights not positive, fewer than two stations, stations not finite or not strictly
    /// ascending, not one half angle per span, a half angle out of `(0, MAX_HALF_ANGLE]`,
    /// or a bound not certified finite; those of reading the profile.
    pub(crate) fn create(
        profile: &BSplineCurve,
        motion: ScrewMotion,
        stations: &[f64],
        halves: &[f64],
    ) -> Result<Self> {
        let mut sweep = Self::checked(profile, motion, stations, halves)?;
        sweep.bound = sweep.certify()?;
        Ok(sweep)
    }

    /// [`ProceduralSweep::create`]'s definition with its checks, its bound not yet certified
    /// (nought).
    ///
    /// # Errors
    ///
    /// As [`ProceduralSweep::create`]'s, but for the bound's.
    pub(crate) fn checked(
        profile: &BSplineCurve,
        motion: ScrewMotion,
        stations: &[f64],
        halves: &[f64],
    ) -> Result<Self> {
        let c = profile.canonical()?;
        let finite = c
            .control_points
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        let weights = c.weights.iter().all(|&w| w.is_finite() && w > 0.0);
        if c.dim != 3 || !finite || !weights {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a profile is a 3D curve of finite control points and positive weights",
            ));
        }
        let ascending = stations.len() >= 2
            && stations.iter().all(|t| t.is_finite())
            && stations.windows(2).all(|w| matches!(w, [a, b] if a < b));
        if !ascending {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a wall's stations are at least two finite angles, strictly ascending",
            ));
        }
        if halves.len() + 1 != stations.len() {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a wall has one half angle per span",
            ));
        }
        if !halves.iter().all(|&h| h > 0.0 && h <= MAX_HALF_ANGLE) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a span turns more than nothing and at most an eighth of a turn",
            ));
        }
        // The builder places each knot by interpolating the ends of its piece. The
        // nominal arc width and the difference of two knots may differ by rounding.
        // Reject a larger mismatch before the span certificate uses that arc.
        if !stations.windows(2).zip(halves).all(|(pair, &half)| {
            let [a, b] = *pair else {
                return false;
            };
            let width_error = (Ivl::from(b) - Ivl::from(a) - Ivl::from(2.0 * half)).mag();
            let scale = a.abs().max(b.abs()).max(2.0 * half);
            width_error <= gamma(16) * scale
        }) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a half angle does not match its station span",
            ));
        }
        let mut profile = profile.copy();
        profile.set_out_of_bounds_enabled(false);
        let sweep = Self {
            profile,
            offset: None,
            motion: Motion::Screw(motion),
            stations: stations.to_vec(),
            halves: halves.to_vec(),
            taus: halves.iter().map(|h| det::tan(0.5 * h)).collect(),
            bound: 0.0,
            map: SweepMap::default(),
            runtime_allowance: OnceLock::new(),
            checked_cache: std::sync::Arc::default(),
            label: false,
            net_boundary: false,
        };
        Ok(sweep)
    }

    /// The profile curve.
    #[must_use]
    pub const fn profile(&self) -> &BSplineCurve {
        &self.profile
    }

    /// The motion.
    #[must_use]
    pub const fn motion(&self) -> &Motion {
        &self.motion
    }

    /// The screw motion, for a screw-swept wall.
    #[must_use]
    pub const fn screw(&self) -> Option<&ScrewMotion> {
        match &self.motion {
            Motion::Screw(m) => Some(m),
            Motion::Path(_) => None,
        }
    }

    /// The path motion, for a wall swept along a general path.
    #[must_use]
    pub const fn path(&self) -> Option<&PathMotion> {
        match &self.motion {
            Motion::Path(m) => Some(m),
            Motion::Screw(_) => None,
        }
    }

    /// The net's stations across the turns, radians: the face's turn range is their
    /// first to their last.
    #[must_use]
    pub fn stations(&self) -> &[f64] {
        &self.stations
    }

    /// The spans' largest half angle (nought for a path motion).
    #[must_use]
    pub fn half_angle(&self) -> f64 {
        self.halves.iter().fold(0.0_f64, |m, &h| m.max(h))
    }

    /// Each span's half angle, in order: one per span of [`ProceduralSweep::stations`]
    /// for a screw motion, none for a path motion.
    #[must_use]
    pub fn half_angles(&self) -> &[f64] {
        &self.halves
    }

    /// The net's certified distance from the definition.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.bound
    }

    /// Whether the definition is the wall's label only: the wall a record names by its
    /// definition, read back from it. The kernel works on such a wall's net alone, exactly as
    /// on a plain B-spline (no evaluation reads the definition:
    /// [`crate::surface::surface::Surface::procedural_sweep`] is `None` for it), carries the
    /// definition with the net through copies, pieces, moves and reparametrisations as it does a
    /// live one, and writes it back to the record ([`record`]). Its bound is the record's, never
    /// re-proved, since nothing reads it as one.
    #[must_use]
    pub const fn is_label(&self) -> bool {
        self.label
    }

    /// Makes this definition the wall's label only ([`ProceduralSweep::is_label`]).
    pub(crate) fn make_label(&mut self) {
        self.label = true;
    }

    /// Use the exact spline geometry for a face sewn to rational cylinder paths.
    pub(crate) fn keep_net_boundary(&mut self) {
        self.net_boundary = true;
    }

    pub(crate) const fn has_net_boundary(&self) -> bool {
        self.net_boundary
    }

    /// Whether the net answers an evaluation on `k`: the innermost [`NetScope`] asks for
    /// a tolerance at or above the bound (the blends' rule,
    /// [`crate::surface::procedural_blend::ProceduralBlend::net_answers`]).
    #[must_use]
    pub fn net_answers(&self, k: &Kernel) -> bool {
        NetScope::tolerance(k) >= self.bound
    }

    /// The definition's `(w, t)` at the face's `(u, v)`.
    #[must_use]
    pub fn definition_parameters(&self, uv: Point2) -> Point2 {
        let m = &self.map;
        let (p, q) = if m.swapped {
            (uv.y, uv.x)
        } else {
            (uv.x, uv.y)
        };
        Point2::new(m.a[0] + m.b[0] * p, m.a[1] + m.b[1] * q)
    }

    /// The map's terms: `(w, t) = (a[0] + b[0] p, a[1] + b[1] q)`, `(p, q)` the face's
    /// `(u, v)`, or `(v, u)` when swapped (the blends' `GetDefinitionMap`).
    #[must_use]
    pub const fn definition_map(&self) -> ([f64; 2], [f64; 2], bool) {
        (self.map.a, self.map.b, self.map.swapped)
    }

    /// The angle `theta(t)` the net's arcs turn to at its parameter `t` across the turns
    /// (clamped to the stations), and `d theta / dt`.
    #[must_use]
    pub fn turn_at(&self, t: f64) -> (f64, f64) {
        self.turn_at_side(t, false)
    }

    fn turn_at_side(&self, t: f64, ending_span: bool) -> (f64, f64) {
        if !matches!(self.motion, Motion::Screw(_)) {
            return (t, 1.0);
        }
        let (Some(&first), Some(&last)) = (self.stations.first(), self.stations.last()) else {
            return (t, 1.0);
        };
        let t = crate::math::clamp_between(t, first, last);
        let spans = self.stations.len().saturating_sub(1);
        let i = self
            .stations
            .partition_point(|&x| if ending_span { x < t } else { x <= t })
            .saturating_sub(1)
            .min(spans.saturating_sub(1));
        let (Some(&t0), Some(&t1)) = (self.stations.get(i), self.stations.get(i + 1)) else {
            return (t, 1.0);
        };
        let tau = self.taus.get(i).copied().unwrap_or(0.0);
        let width = t1 - t0;
        let s = 2.0 * (t - t0) / width - 1.0;
        let x = tau * s;
        let theta = 0.5 * (t0 + t1) + 2.0 * det::atan(x);
        let rate = 2.0 * tau / (1.0 + x * x) * (2.0 / width);
        (theta, rate)
    }

    /// The definition's partials at the face's `uv`, `d[i][j] = d^(i+j) S / du^i dv^j`,
    /// `i <= highest_u_deriv`, `j <= highest_v_deriv`, in closed form; `uv` clamped to the
    /// definition's domain.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a screw order above four or a path order above one;
    /// those of evaluating the retained profile or exact offset section.
    pub fn evaluate_definition(
        &self,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
    ) -> Result<Vec<Vec<Vec3>>> {
        self.evaluate_definition_side(uv, highest_u_deriv, highest_v_deriv, false)
    }

    /// [`ProceduralSweep::evaluate_definition`] at a joint of the parameter map: the span
    /// that starts there, or the one that ends there when `left`, as a face that ends at
    /// the joint reads it. Unequal rational screw spans have different one-sided parameter
    /// rates even where the screw surface is smooth.
    ///
    /// # Errors
    ///
    /// Those of [`ProceduralSweep::evaluate_definition`].
    pub fn evaluate_definition_side(
        &self,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
        left: bool,
    ) -> Result<Vec<Vec<Vec3>>> {
        if self.screw().is_some() && (highest_u_deriv > 1 || highest_v_deriv > 1) {
            return self.screw_derivatives(uv, highest_u_deriv, highest_v_deriv, left);
        }
        if highest_u_deriv > 1 || highest_v_deriv > 1 {
            return Err(SolidError::invalid_input(
                OP_EVAL,
                "a sweep's definition gives partials to the first order in each parameter",
            ));
        }
        let wt = self.definition_parameters(uv);
        let first = highest_u_deriv + highest_v_deriv > 0;
        let ((s, s_w, s_t, s_wt), turned) = match &self.motion {
            Motion::Screw(m) => {
                let (partials, turned) = self.screw_partials(m, wt, first, left)?;
                (partials, Some(turned))
            }
            Motion::Path(m) => (self.path_partials(m, wt, first, left)?, None),
        };
        if let Some((turn, rotation)) = turned {
            // the point checked with the turn and rotation the partials took
            self.verify_turned_point(uv, s, &turn, &rotation)?;
        }
        Ok(self.assemble(s, s_w, s_t, s_wt, highest_u_deriv, highest_v_deriv))
    }

    /// The screw definition's `S`, `S_w`, `S_t` and `S_wt` at `(w, t)`, and the checked
    /// turn and rotation they took ([`Self::checked_turn_rotation`]).
    fn screw_partials(
        &self,
        m: &ScrewMotion,
        wt: Point2,
        first: bool,
        left: bool,
    ) -> Result<(ScrewPartials, TurnedBy)> {
        let domain = self.profile.natural_interval();
        let ordered = domain.min() <= domain.max();
        if !ordered {
            return Err(SolidError::invalid_input(
                OP_EVAL,
                "a screw profile needs ordered parameter bounds",
            ));
        }
        let w = crate::math::clamp_between(wt.x, domain.min(), domain.max());
        let (point, tangent) = if let Some(offset) = &self.offset {
            self.offset_point(offset, m, w)?
        } else {
            // At a profile knot, the profile span the face starts with, as the higher-order
            // partials take it (`screw_derivatives_with_flags`).
            let from_left = !(self.map.b[0] < 0.0);
            let p = self
                .profile
                .evaluate(w, usize::from(first), from_left, false)?;
            (
                p.first().copied().unwrap_or(Vec3::ZERO),
                p.get(1).copied().unwrap_or(Vec3::ZERO),
            )
        };
        let (turn, rotation) = self.checked_turn_rotation(wt.y, left)?;
        let (theta, rate) = (turn.theta, turn.rate);
        let (first_t, last_t) = (
            self.stations.first().copied().unwrap_or(0.0),
            self.stations.last().copied().unwrap_or(0.0),
        );
        let slope = m
            .law
            .as_ref()
            .map_or(0.0, |l| l.slope_over(first_t, last_t));
        let (shift, shift_rate) = m.shift(theta, slope);
        let arm = rotation.turn(m.axis, point - m.origin + shift);
        let s = m.origin + arm + m.axis * m.lift(theta);
        // dS/dw, dS/dt and d2S/dw dt
        let s_w = rotation.turn(m.axis, tangent);
        let s_t =
            (m.axis.cross(arm) + rotation.turn(m.axis, shift_rate) + m.axis * (m.pitch / TAU))
                * rate;
        let s_wt = m.axis.cross(s_w) * rate;
        Ok(((s, s_w, s_t, s_wt), (turn, rotation)))
    }

    /// The path definition's `S`, `S_w`, `S_t` and `S_wt` at `(w, v)`, `v` the net's
    /// parameter across the sweep ([`PathMotion::path_parameter`]).
    fn path_partials(
        &self,
        m: &PathMotion,
        wt: Point2,
        first: bool,
        left: bool,
    ) -> Result<(Vec3, Vec3, Vec3, Vec3)> {
        let p = self
            .profile
            .evaluate(wt.x, usize::from(first), false, false)?;
        let point = p.first().copied().unwrap_or(Vec3::ZERO);
        let tangent = p.get(1).copied().unwrap_or(Vec3::ZERO);
        let (t, slope) = m.path_parameter_side(wt.y, left);
        let frame = m.frame_side(t, left)?;
        let s = frame.place(point);
        let s_w = frame.turn(tangent);
        let s_t = frame.rate(point) * slope;
        let s_wt = frame.turn_rate(tangent) * slope;
        Ok((s, s_w, s_t, s_wt))
    }

    /// The partials of the face at its `(u, v)` from those at the definition's `(w, t)`.
    fn assemble(
        &self,
        s: Vec3,
        s_w: Vec3,
        s_t: Vec3,
        s_wt: Vec3,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
    ) -> Vec<Vec<Vec3>> {
        let [b0, b1] = self.map.b;
        let (du, dv) = if self.map.swapped {
            (s_t * b1, s_w * b0)
        } else {
            (s_w * b0, s_t * b1)
        };
        let mixed = s_wt * (b0 * b1);
        let mut d = vec![vec![Vec3::ZERO; highest_v_deriv + 1]; highest_u_deriv + 1];
        for (i, row) in d.iter_mut().enumerate() {
            for (j, slot) in row.iter_mut().enumerate() {
                *slot = match (i, j) {
                    (0, 0) => s,
                    (1, 0) => du,
                    (0, 1) => dv,
                    _ => mixed,
                };
            }
        }
        d
    }

    /// The definition's point at the face's `uv`.
    ///
    /// # Errors
    ///
    /// Those of [`ProceduralSweep::evaluate_definition`].
    pub fn evaluate_definition_point(&self, uv: Point2) -> Result<Point3> {
        let d = self.evaluate_definition(uv, 0, 0)?;
        Ok(d.first()
            .and_then(|r| r.first())
            .copied()
            .unwrap_or(Vec3::ZERO))
    }

    /// The bound certified from the definition (module docs): the lift's and the
    /// offset's errors enclosed, and the floor. A definition made by
    /// [`crate::sweep::screw`] stores it as its bound; a motion adds its rounding to the
    /// stored bound ([`ProceduralSweep::transform`]).
    ///
    /// # Errors
    ///
    /// `InvalidInput` where the enclosure is not finite; those of reading the profile.
    pub fn certify(&self) -> Result<f64> {
        let Motion::Screw(m) = &self.motion else {
            return Ok(self.bound);
        };
        let lam = Ivl::from(m.pitch.abs()) / Ivl::from(TAU);
        // Spans of one half angle share its error bounds: each distinct one is enclosed
        // once, with the largest change across its spans.
        let mut exact = 0.0_f64;
        for (tau, change) in self.changes_per_half() {
            let lift = lam * Ivl::from(lift_error_bound(tau));
            let offset = if change > 0.0 {
                Ivl::from(0.5 * change) * Ivl::from(offset_error_bound(tau))
            } else {
                Ivl::from(0.0)
            };
            exact = exact.max((lift * lift + offset * offset).sqrt().hi);
        }
        let floor = self.floor()?;
        let bound = match &self.offset {
            Some(section) => (Ivl::from(exact) + Ivl::from(section.bound) + Ivl::from(floor)).hi,
            None => round_up(exact + floor),
        };
        if bound.is_finite() && bound > 0.0 {
            Ok(bound)
        } else {
            Err(SolidError::invalid_input(
                OP_CREATE,
                "the net's distance from the definition is not certified finite",
            ))
        }
    }

    /// Each distinct `tau` of the spans, in the order first met, with an upper bound of
    /// the law's change across any one of its spans, `|D|` (nought without a law).
    fn changes_per_half(&self) -> Vec<(f64, f64)> {
        let slope = match (&self.motion, self.stations.first(), self.stations.last()) {
            (Motion::Screw(m), Some(&first), Some(&last)) => m
                .law
                .as_ref()
                .map(|law| law.largest_slope_over(first, last)),
            _ => None,
        };
        let mut widths: Vec<(f64, f64)> = Vec::new();
        for (w, &tau) in self.stations.windows(2).zip(&self.taus) {
            let width = match w {
                [a, b] => (Ivl::from(*b) - Ivl::from(*a)).hi,
                _ => 0.0,
            };
            match widths
                .iter_mut()
                .find(|(t, _)| t.to_bits() == tau.to_bits())
            {
                Some((_, most)) => *most = most.max(width),
                None => widths.push((tau, width)),
            }
        }
        widths
            .into_iter()
            .map(|(tau, width)| {
                let change = slope.map_or(0.0, |s| (Ivl::from(s) * Ivl::from(width)).hi);
                (tau, change)
            })
            .collect()
    }

    /// The floor of the bound: a forward error bound of how the net is computed and B
    /// and S are evaluated, `G gamma_K (A + (R + lambda) Theta + R)`:
    ///
    /// - A bounds the coordinates of the net's points, `|o| + (max |P_l - o| + delta*) /
    ///   cos h + lambda Theta` (a mid-span control point is moved out by `1 / cos h`; `h`
    ///   the spans' largest half angle);
    ///   each coordinate is the sum of a few products of numbers of at most that size;
    /// - `(R + lambda) Theta`: an angle of at most `Theta` (the stations' largest) is
    ///   rounded relative to its size, which turns a point at reach `R` (the profile's
    ///   largest from the axis, plus the law's largest offset) and lifts it by `lambda`
    ///   times that; `R` again for the arcs' weight `cos h` and `tau`, each a rounding;
    /// - `K = 2 (p + 3) + 24` operations: the turn (Rodrigues, ten with its sine and
    ///   cosine, each within an ulp), the mid point's scale and weight (two), the sums
    ///   with the origin and the lift (three), the lift and the stations' angles (six),
    ///   `cos h`, `tan(h / 2)` and `atan` (three), and evaluating the two rational
    ///   factors of degrees p and 2 in homogeneous coordinates (`2 (p + 3)`);
    /// - G, the weights' ratio, the profile's over `cos h`: a homogeneous error becomes a
    ///   Euclidean one divided by the weight.
    ///
    /// # Errors
    ///
    /// Those of reading the profile.
    pub fn floor(&self) -> Result<f64> {
        let c = self.profile.canonical()?;
        let Motion::Screw(m) = &self.motion else {
            return self.path_floor();
        };
        let (w_lo, w_hi) = if c.weights.is_empty() {
            (1.0, 1.0)
        } else {
            c.weights
                .iter()
                .fold((f64::INFINITY, 0.0_f64), |(lo, hi), &w| {
                    (lo.min(w), hi.max(w))
                })
        };
        let cos_h = det::cos(self.half_angle());
        let mut dist = 0.0_f64;
        let mut reach = 0.0_f64;
        for &p in &c.control_points {
            let w = p - m.origin;
            dist = dist.max(w.length());
            reach = reach.max((w - m.axis * w.dot(m.axis)).length());
        }
        let delta = m.law.as_ref().map_or(0.0, RadialLaw::largest_offset);
        let theta = self.stations.iter().fold(0.0_f64, |t, &x| t.max(x.abs()));
        let lam = m.pitch.abs() / TAU;
        let a = m.origin.length() + (dist + delta) / cos_h + lam * theta;
        let r = reach + delta;
        let g = (w_hi / w_lo) / cos_h;
        let floor = g * gamma(2 * (c.degree + 3) + 24) * (a + (r + lam) * theta + r);
        if floor.is_finite() {
            Ok(floor)
        } else {
            Err(SolidError::invalid_input(
                OP_CREATE,
                "the floor of the bound is not finite",
            ))
        }
    }

    /// The net's parameter in `u` (or v) became `w'` with `w = alpha + beta w'` (a
    /// reversal or reparametrisation of the net): the map follows.
    pub(crate) fn reparametrize_map(&mut self, u: bool, alpha: f64, beta: f64) {
        self.invalidate_runtime_allowance();
        // u drives w unless swapped
        let idx = usize::from(u == self.map.swapped);
        if let (Some(a), Some(&b)) = (self.map.a.get_mut(idx), self.map.b.get(idx)) {
            *a += b * alpha;
        }
        if let Some(b) = self.map.b.get_mut(idx) {
            *b *= beta;
        }
    }

    /// The net's u and v swapped: the map follows.
    pub(crate) fn swap_map(&mut self) {
        self.invalidate_runtime_allowance();
        self.map.swapped = !self.map.swapped;
    }

    /// Whether the definition follows a motion of its net: a rigid motion with a scale
    /// that is the same number on every axis (anything else leaves no screw motion, and
    /// the net moves without its definition).
    #[must_use]
    pub fn follows(scale: Option<Vec3>) -> bool {
        scale.is_none_or(|s| s.x == s.y && s.x == s.z && s.x > 0.0 && s.x.is_finite())
    }

    /// Moves the definition with its net by `rotate_n_move` after the scale `scale`
    /// (one that [`ProceduralSweep::follows`]): the profile, the axis, its origin and the
    /// law's direction move, the pitch and the offsets scale. The bound scales and takes
    /// in how far the placement is from a rotation: with `eta` the largest of
    /// `| |x|^2 - 1 |`, `| |y|^2 - 1 |` and `|x . y|`, the motion is a rotation plus at
    /// most `3 eta` in norm, which moves each of the profile, the origin, the axis (made
    /// unit: twice) and the law's direction by that times their lever, the definition's
    /// reach from the origin. [`ProceduralSweep::add_motion_rounding`] adds the net's own.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a scale it does not follow or a motion that leaves no axis; those
    /// of the profile's transform.
    pub(crate) fn transform(
        &mut self,
        rotate_n_move: &Axis2Placement,
        scale: Option<Vec3>,
    ) -> Result<()> {
        if !Self::follows(scale) {
            return Err(SolidError::invalid_input(
                OP_CREATE,
                "a sweep's definition moves rigidly or by a uniform scale",
            ));
        }
        // Clear before the first fallible mutation, including partial transforms.
        self.invalidate_runtime_allowance();
        let factor = scale.map_or(1.0, |s| s.x);
        let (x, y) = (rotate_n_move.x_axis(), rotate_n_move.y_axis());
        let eta = (x.dot(x) - 1.0)
            .abs()
            .max((y.dot(y) - 1.0).abs())
            .max(x.dot(y).abs());
        let reach = self.reach()?;
        let m = match &mut self.motion {
            Motion::Screw(m) => {
                self.profile.transform(rotate_n_move, scale)?;
                if let Some(offset) = &mut self.offset {
                    offset.source.transform(rotate_n_move, scale)?;
                    offset.distance *= factor;
                    offset.bound *= factor;
                }
                m
            }
            Motion::Path(p) => {
                p.transform(rotate_n_move, scale)?;
                self.profile.transform(&Axis2Placement::IDENTITY, scale)?;
                self.bound = round_up(
                    self.bound * factor * (1.0 + 3.0 * eta)
                        + 12.0 * eta * (reach + self.bound) * factor,
                );
                return Ok(());
            }
        };
        let origin = rotate_n_move.transform_point(m.origin * factor);
        let axis = rotate_n_move.transform_vector(m.axis);
        let law = match m.law.take() {
            Some(l) => Some(RadialLaw::new(
                rotate_n_move.transform_vector(l.direction),
                l.angles,
                l.offsets.iter().map(|o| o * factor).collect(),
            )?),
            None => None,
        };
        *m = ScrewMotion::new(origin, axis, m.pitch * factor, law)?;
        self.bound = round_up(
            self.bound * factor * (1.0 + 3.0 * eta) + 12.0 * eta * (reach + self.bound) * factor,
        );
        Ok(())
    }

    /// Adds the rounding of moving the net `net` (already moved) to the bound, as a
    /// moved blend's ([`crate::blend::fillet_section::recertify`]).
    ///
    /// # Errors
    ///
    /// Those of reading the net.
    pub(crate) fn add_motion_rounding(&mut self, net: &BSplineSurface) -> Result<()> {
        self.bound = round_up(self.bound + transform_rounding(net)?);
        Ok(())
    }

    /// How far the definition reaches from the axis's origin: `|P - o| + delta* + lambda
    /// Theta`.
    fn reach(&self) -> Result<f64> {
        let c = self.profile.canonical()?;
        let Motion::Screw(m) = &self.motion else {
            return self.path_reach();
        };
        let dist = c
            .control_points
            .iter()
            .fold(0.0_f64, |d, &p| d.max((p - m.origin).length()));
        let delta = m.law.as_ref().map_or(0.0, RadialLaw::largest_offset);
        let theta = self.stations.iter().fold(0.0_f64, |t, &x| t.max(x.abs()));
        Ok(dist + delta + m.pitch.abs() / TAU * theta)
    }
}

impl ProceduralSweep {
    /// The profile's reach: its largest control point from the frame's origin.
    fn profile_reach(&self) -> Result<f64> {
        let c = self.profile.canonical()?;
        Ok(c.control_points
            .iter()
            .fold(0.0_f64, |m, q| m.max(q.length())))
    }

    /// How far a path sweep reaches from the origin: the path's and the profile's.
    fn path_reach(&self) -> Result<f64> {
        let Motion::Path(p) = &self.motion else {
            return Ok(0.0);
        };
        Ok(p.reach()? + self.profile_reach()?)
    }

    /// The floor of a path sweep's bound (included in it), [`path::rounding_floor`] at the
    /// definition's own sizes (the bound's takes the net's control points in as well).
    fn path_floor(&self) -> Result<f64> {
        let Motion::Path(p) = &self.motion else {
            return Ok(0.0);
        };
        Ok(path::rounding_floor(p.reach()?, self.profile_reach()?))
    }

    /// The definition of the wall `sweep_scale` fitted: `profile` carried along `path` in the
    /// path's rotation-minimizing frame (started from the normal `trace` holds), its bound
    /// certified against `net` ([`PathMotion::create`]).
    ///
    /// # Errors
    ///
    /// Those of [`PathMotion::create`]: a net that is not the profile swept along the path.
    /// The definition of a path sweep and the net that is it exactly ([`PathMotion::create_exact`]),
    /// for a path of lines and circular arcs.
    ///
    /// # Errors
    ///
    /// Those of [`PathMotion::create_exact`].
    pub(crate) fn create_path_exact(
        profile: &BSplineCurve,
        path: &BSplineCurve,
        start_normal: Vec3,
    ) -> Result<(Self, BSplineSurface)> {
        let (motion, net, bound) = PathMotion::create_exact(profile, path, start_normal)?;
        let mut profile = profile.copy();
        profile.set_out_of_bounds_enabled(false);
        let stations = motion.nodes().iter().map(|n| n.0).collect();
        let sweep = Self {
            profile,
            offset: None,
            motion: Motion::Path(motion),
            stations,
            halves: Vec::new(),
            taus: Vec::new(),
            bound,
            map: SweepMap {
                swapped: true,
                ..SweepMap::default()
            },
            runtime_allowance: OnceLock::new(),
            checked_cache: std::sync::Arc::default(),
            label: false,
            net_boundary: false,
        };
        Ok((sweep, net))
    }

    pub(crate) fn create_path(
        profile: &BSplineCurve,
        path: &BSplineCurve,
        trace: &SweepTrace,
        net: &BSplineSurface,
    ) -> Result<Self> {
        let (motion, bound, swapped) = PathMotion::create(profile, path, trace, net)?;
        let mut profile = profile.copy();
        profile.set_out_of_bounds_enabled(false);
        let stations = motion.nodes().iter().map(|n| n.0).collect();
        Ok(Self {
            profile,
            offset: None,
            motion: Motion::Path(motion),
            stations,
            halves: Vec::new(),
            taus: Vec::new(),
            bound,
            map: SweepMap {
                swapped,
                ..SweepMap::default()
            },
            runtime_allowance: OnceLock::new(),
            checked_cache: std::sync::Arc::default(),
            label: false,
            net_boundary: false,
        })
    }
}

/// A swept face by its definition: the definition and the net it rides on.
#[derive(Debug, Clone, Copy)]
pub struct SweepRef<'a> {
    pub(crate) sweep: &'a ProceduralSweep,
    pub(crate) net: &'a BSplineSurface,
}

impl<'a> SweepRef<'a> {
    /// Whether a path definition read at `uv` takes the segment that ends at a joint: the face's
    /// own side at an end of its parameter across the sweep is inward, and the map takes the
    /// face's parameter to the definition's with the sign of its slope `b`, so the face's far end
    /// is the definition's earlier side when `b > 0` and its later side when `b < 0`, and the
    /// face's near end the reverse.
    fn joint_side_is_left(&self, uv: Point2) -> bool {
        let dom = self.net.natural_uv_domain();
        let (x, iv) = if self.sweep.map.swapped {
            (uv.x, dom.u_interval())
        } else {
            (uv.y, dom.v_interval())
        };
        let tol = 1e-12 * (1.0 + iv.max().abs().max(iv.min().abs()));
        let far = x >= iv.max() - tol && x > iv.min();
        let near = x <= iv.min() + tol && x < iv.max();
        let rising = self.sweep.map.b[1] > 0.0;
        (far && rising) || (near && !rising)
    }

    /// The definition.
    #[must_use]
    pub const fn definition(&self) -> &'a ProceduralSweep {
        self.sweep
    }

    /// The net.
    #[must_use]
    pub const fn net(&self) -> &'a BSplineSurface {
        self.net
    }

    /// The net's certified distance from the definition.
    #[must_use]
    pub const fn bound(&self) -> f64 {
        self.sweep.bound
    }

    /// The point at `uv`: the net's where it answers the [`NetScope`] on `k`
    /// ([`ProceduralSweep::net_answers`]), the definition's elsewhere.
    ///
    /// # Errors
    ///
    /// Those of the net's and the definition's evaluations.
    pub fn evaluate_point(&self, k: &Kernel, uv: Point2) -> Result<Point3> {
        if self.sweep.net_answers(k) {
            return self.net.evaluate_point(uv);
        }
        // every exact point is checked against its certificate: a solve that asks for
        // many stops at the next one once cancelled
        k.check_cancelled(OP_EXACT)?;
        self.sweep.evaluate_definition_point(uv)
    }

    /// The partials at `uv`, the net's or the definition's as
    /// [`SweepRef::evaluate_point`] chooses. Exact screw partials support order
    /// four in each parameter; exact path partials support order one.
    ///
    /// # Errors
    ///
    /// Those of the net's and the definition's evaluations.
    pub fn evaluate(
        &self,
        k: &Kernel,
        uv: Point2,
        highest_u_deriv: usize,
        highest_v_deriv: usize,
    ) -> Result<Vec<Vec<Vec3>>> {
        if self.sweep.net_answers(k) {
            return self.net.evaluate(
                uv,
                highest_u_deriv,
                highest_v_deriv,
                EvaluateFlags::default(),
            );
        }
        k.check_cancelled(OP_EXACT)?;
        self.sweep.evaluate_definition_side(
            uv,
            highest_u_deriv,
            highest_v_deriv,
            self.joint_side_is_left(uv),
        )
    }
}

/// A face by its definition, whatever made it: a blend ([`BlendRef`]) or a sweep
/// ([`SweepRef`]) ([`crate::surface::surface::Surface::procedural_definition`]).
#[derive(Debug, Clone, Copy)]
pub enum DefinitionRef<'a> {
    /// A blend's.
    Blend(BlendRef<'a>),
    /// A sweep's.
    Sweep(SweepRef<'a>),
    /// A certified offset sheet's.
    Offset(&'a crate::surface::offset_definition::OffsetDefinition),
}

impl<'a> DefinitionRef<'a> {
    /// The net's certified distance from the definition.
    #[must_use]
    pub fn bound(&self) -> f64 {
        match self {
            Self::Blend(b) => b.bound(),
            Self::Sweep(s) => s.bound(),
            Self::Offset(o) => o.bound(),
        }
    }

    /// The sweep, for a sweep's face.
    #[must_use]
    pub const fn sweep(&self) -> Option<SweepRef<'a>> {
        match *self {
            Self::Sweep(s) => Some(s),
            Self::Blend(_) | Self::Offset(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_screw_label_that_proves_its_net_becomes_live() {
        use crate::surface::surface::Surface;
        use crate::sweep::screw::screw_net_with_half_angles;

        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let profile =
            BSplineCurve::create_line_segment(3, Point3::X, Point3::new(2.0, 0.0, 1.0)).unwrap();
        let stations = [0.0, 0.2];
        let halves = [0.1];
        let mut label =
            ProceduralSweep::create(&profile, motion.clone(), &stations, &halves).unwrap();
        label.make_label();
        let net = screw_net_with_half_angles(&profile, &motion, &stations, &halves).unwrap();
        let mut wall = Surface::from(net);
        wall.set_sweep_definition(label.clone());
        assert!(wall.procedural_sweep().is_none());
        assert!(record::reactivate_screw_label(&mut wall).unwrap());
        assert!(wall.procedural_sweep().is_some());
        assert!(!record::reactivate_screw_label(&mut wall).unwrap());

        let wrong_profile =
            BSplineCurve::create_line_segment(3, Point3::X * 10.0, Point3::new(11.0, 0.0, 1.0))
                .unwrap();
        let wrong_net =
            screw_net_with_half_angles(&wrong_profile, &motion, &stations, &halves).unwrap();
        let mut wrong_wall = Surface::from(wrong_net);
        // An arbitrarily loose bound on the label cannot authorize changing the wall.
        label.bound = 1e6;
        wrong_wall.set_sweep_definition(label);
        assert!(record::reactivate_screw_label(&mut wrong_wall).is_err());
        assert!(wrong_wall.procedural_sweep().is_none());
        assert!(wrong_wall
            .kept_sweep()
            .is_some_and(ProceduralSweep::is_label));
    }

    /// The certificate reads the profile, motion, stations and half angle, not the map:
    /// after the map is reparametrized and swapped, `certify()` is the bound `create`
    /// stored, bit for bit, so reopening a record takes that bound rather than certifying
    /// twice ([`ProceduralSweep::from_record`]).
    #[test]
    fn the_certificate_does_not_read_the_map() {
        let profile = BSplineCurve::create_line_segment(
            3,
            Vec3::new(8.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let stations = [0.0, 0.3, 0.7, 1.2, 1.25];
        let mut definition =
            ProceduralSweep::create_for_station_widths(&profile, motion, &stations, 0.3).unwrap();
        let stored = definition.bound.to_bits();
        assert_eq!(definition.certify().unwrap().to_bits(), stored);
        definition.reparametrize_map(true, 1e8, -2.0);
        definition.reparametrize_map(false, -3.0, 0.5);
        definition.swap_map();
        assert_eq!(definition.certify().unwrap().to_bits(), stored);
    }

    /// The alternating series forms each term once; its sums are, bit for bit, those of the
    /// loop that formed the next term twice (to test it, then to add it), for atan and for
    /// the lift's error bound over the spans' range of `tau`.
    #[test]
    fn the_alternating_series_forms_each_term_once() {
        fn twice(p0: Ivl, r: Ivl, c: impl Fn(u32) -> Ivl) -> Ivl {
            let mut power = p0;
            let mut sum = Ivl::from(0.0);
            let mut n = 0;
            while n < SERIES_TERMS {
                let term = c(n) * power;
                sum = if n % 2 == 0 { sum + term } else { sum - term };
                power = power * r;
                n += 1;
                if (c(n) * power).mag() <= sum.mig() * det::powi(2.0, -64) {
                    break;
                }
            }
            let rest = (c(n) * power).mag();
            sum + Ivl::new(-rest, rest)
        }
        let same =
            |a: Ivl, b: Ivl| a.lo.to_bits() == b.lo.to_bits() && a.hi.to_bits() == b.hi.to_bits();
        for x in [0.0, 1e-300, 1e-9, 0.01, 0.123_456_789, 0.25, 0.4, 0.5] {
            let xi = Ivl::from(x);
            let c = |n: u32| reciprocal(2 * n + 1);
            assert!(same(atan_point(x), twice(xi, xi * xi, c)), "atan {x}");
        }
        for tau in [1e-6, 0.01, 0.1, 0.2, 0.5] {
            let t2 = Ivl::from(tau) * Ivl::from(tau);
            let c = |n: u32| reciprocal((2 * n + 1) * (2 * n + 3));
            assert!(
                same(alternating(t2, t2, c), twice(t2, t2, c)),
                "kappa {tau}"
            );
        }
    }

    /// The kept reciprocals are the ones formed, bit for bit, and past the table they are
    /// formed.
    #[test]
    fn kept_reciprocals_are_the_formed_ones() {
        for m in 0..(RECIPROCALS as u32 + 8) {
            let (kept, formed) = (reciprocal(m), reciprocal_formed(m));
            assert_eq!(
                [kept.lo, kept.hi].map(f64::to_bits),
                [formed.lo, formed.hi].map(f64::to_bits),
                "1 / {m}"
            );
        }
        assert_eq!(reciprocal(1_000_003), reciprocal_formed(1_000_003));
    }

    /// At a corner of the profile inside a face, the first-order partials and the higher-order
    /// ones take the same profile span, so they give the same tangent.
    #[test]
    fn first_and_higher_order_partials_agree_at_a_profile_corner() {
        let corner = BSplineCurve::create_canonical(&crate::nurbs::b_spline_curve::CanonicalData {
            dim: 3,
            degree: 1,
            control_points: &[
                Point3::new(2.0, 0.0, 0.0),
                Point3::new(3.0, 0.0, 0.5),
                Point3::new(2.0, 0.0, 1.0),
            ],
            form: crate::nurbs::b_spline_curve::BSplineCurveForm::Unspecified,
            knot_multiplicities: &[2, 1, 2],
            knots: &[0.0, 0.5, 1.0],
            knot_type: crate::nurbs::b_spline_curve::KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap();
        let motion = ScrewMotion::new(Point3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let stations = [0.0, 0.3, 0.6];
        let definition =
            ProceduralSweep::create_for_station_widths(&corner, motion, &stations, 0.15).unwrap();
        // The face's (u, v) at the profile corner w = 0.5, inverting the parameter map
        // (`definition_parameters`: w = a + b p).
        let at = |w: f64, t: f64| {
            let m = &definition.map;
            let (p, q) = ((w - m.a[0]) / m.b[0], (t - m.a[1]) / m.b[1]);
            if m.swapped {
                Point2::new(q, p)
            } else {
                Point2::new(p, q)
            }
        };
        assert_eq!(definition.definition_parameters(at(0.5, 0.2)).x, 0.5);
        let uv = at(0.5, 0.2);
        let first = definition.evaluate_definition(uv, 1, 1).unwrap();
        let higher = definition.evaluate_definition(uv, 2, 2).unwrap();
        assert_eq!(first[1][0], higher[1][0]);
        assert_eq!(first[0][1], higher[0][1]);
    }

    /// The series enclosure holds the library's atan, and is tight.
    #[test]
    fn atan_is_enclosed() {
        for x in [0.0, 1e-9, 0.05, 0.0985, 0.19891, 0.5] {
            let e = atan_point(x);
            let y = det::atan(x);
            assert!(e.lo <= y && y <= e.hi, "{x}: {e:?} misses {y}");
            assert!(e.hi - e.lo <= 1e-13 * y + 1e-290, "{x}: {e:?} is loose");
        }
        assert_eq!(atan_point(0.6), Ivl::whole());
        assert_eq!(atan_point(-0.1), Ivl::whole());
    }

    /// The lift's error enclosed at its extreme: no sampled value exceeds it, and the
    /// densest samples come within a part in a million of it (it is no looser).
    #[test]
    fn the_lift_error_bound_is_its_maximum() {
        for half in [MAX_HALF_ANGLE, 0.1, 1e-3] {
            let tau = det::tan(0.5 * half);
            let k = 2.0 * (1.0 + tau * tau) * det::atan(tau) / tau;
            let e = |x: f64| k * x / (1.0 + x * x) - 2.0 * det::atan(x);
            let bound = lift_error_bound(tau);
            let mut most = 0.0_f64;
            for i in 0..=20_000 {
                let x = tau * f64::from(i) / 20_000.0;
                most = most.max(e(x).abs());
            }
            assert!(most <= bound, "{half}: sampled {most} past {bound}");
            assert!(
                most >= bound * (1.0 - 1e-6),
                "{half}: {bound} loose, {most}"
            );
        }
    }

    /// The offset's error enclosed: past every sampled value, within its stopping margin.
    #[test]
    fn the_offset_error_bound_holds_and_is_tight() {
        for half in [MAX_HALF_ANGLE, 0.05] {
            let tau = det::tan(0.5 * half);
            let bound = offset_error_bound(tau);
            let mut most = 0.0_f64;
            for i in 0..=20_000 {
                let x = Ivl::from(tau * f64::from(i) / 20_000.0);
                most = most.max(offset_error_sq(tau, x).mid().sqrt());
            }
            assert!(most <= bound, "{half}: sampled {most} past {bound}");
            assert!(
                most >= bound * (1.0 - 2.0 * SUP_REL),
                "{half}: {bound} loose, {most}"
            );
        }
    }

    #[test]
    fn the_actual_station_half_angle_obeys_the_certified_limit() {
        let line =
            BSplineCurve::create_line_segment(3, Point3::X, Point3::new(2.0, 0.0, 1.0)).unwrap();
        let motion = ScrewMotion::new(Point3::ZERO, Vec3::Z, 2.5, None).unwrap();
        let at_limit = [0.0, 2.0 * MAX_HALF_ANGLE];
        let definition =
            ProceduralSweep::create_for_station_widths(&line, motion.clone(), &at_limit, 0.01)
                .unwrap();
        assert_eq!(definition.half_angle(), MAX_HALF_ANGLE);
        assert!(definition.bound().is_finite());

        // The supplied half angle is only a lower estimate for joined spans. The
        // actual stations must satisfy the same contract as the screw-net builder.
        for stations in [
            vec![0.0, 2.0 * MAX_HALF_ANGLE + 1e-6],
            vec![0.0, MAX_HALF_ANGLE, std::f64::consts::PI],
            vec![-det::powi(2.0, -55), 2.0 * MAX_HALF_ANGLE],
        ] {
            assert!(
                ProceduralSweep::create_for_station_widths(
                    &line,
                    motion.clone(),
                    &stations,
                    MAX_HALF_ANGLE
                )
                .is_err(),
                "an oversized station span was admitted: {stations:?}"
            );
        }
    }

    #[test]
    fn hostile_definitions_are_refused() {
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(5.0, 0.0, 1.0),
        )
        .unwrap();
        let z = Vec3::new(0.0, 0.0, 1.0);
        let motion = ScrewMotion::new(Point3::ZERO, z, 1.5, None).unwrap();
        let ok = ProceduralSweep::create(&line, motion.clone(), &[0.0, 0.5, 1.0], &[0.25, 0.25]);
        assert!(ok.is_ok_and(|s| s.bound() > 0.0));
        for (stations, halves) in [
            (vec![0.0], vec![]),
            (vec![0.0, 0.0], vec![0.25]),
            (vec![1.0, 0.0], vec![0.25]),
            (vec![0.0, f64::NAN], vec![0.25]),
            (vec![0.0, 1.0], vec![0.0]),
            (vec![0.0, 1.0], vec![1.0]),
            (vec![0.0, 1.0], vec![f64::NAN]),
            (vec![0.0, 1.0], vec![]),
            (vec![0.0, 1.0], vec![0.25, 0.25]),
            (vec![0.0, 0.5, 1.0], vec![0.25, 0.0]),
        ] {
            assert!(ProceduralSweep::create(&line, motion.clone(), &stations, &halves).is_err());
        }
        assert!(ScrewMotion::new(Point3::ZERO, Vec3::ZERO, 1.0, None).is_err());
        assert!(ScrewMotion::new(Point3::ZERO, z, 0.0, None).is_err());
        assert!(ScrewMotion::new(Point3::ZERO, z, f64::INFINITY, None).is_err());
        assert!(RadialLaw::new(Vec3::X, vec![], vec![]).is_err());
        assert!(RadialLaw::new(Vec3::X, vec![1.0, 0.0], vec![0.0, 0.0]).is_err());
        assert!(RadialLaw::new(Vec3::X, vec![0.0], vec![f64::NAN]).is_err());
        assert!(RadialLaw::new(Vec3::ZERO, vec![0.0], vec![0.0]).is_err());
    }

    fn split_screw_end_jets(order: usize) {
        use crate::nurbs::b_spline_surface::SurfParamType;
        use crate::nurbs::knots::Side;
        use crate::surface::surface::Surface;

        let k = Kernel::default();
        let profile = BSplineCurve::create_line_segment(
            3,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, TAU, None).unwrap();
        let stations = [0.0, 0.2, 0.8];
        let definition =
            ProceduralSweep::create_for_station_widths(&profile, motion.clone(), &stations, 0.3)
                .unwrap();
        let net = crate::sweep::screw::screw_net(&profile, &motion, &stations).unwrap();
        let (before, after) = net.split_at(0.2, SurfParamType::V).unwrap();
        let _exact = NetScope::exact(&k);

        // The rational circle parameter has endpoint rate 2*sin(width/2)/width.
        // Unequal spans meet on the same screw but have different one-sided jets.
        let rates = [0.2_f64, 0.6].map(|width| 2.0 * det::sin(width * 0.5) / width);
        assert!((rates[0] - rates[1]).abs() > 0.01);
        for (ending, width, rate) in [(true, 0.2_f64, rates[0]), (false, 0.6, rates[1])] {
            let side = if ending { Side::Right } else { Side::Left };
            let flags = EvaluateFlags {
                v_side: side,
                ..EvaluateFlags::default()
            };
            let uv = Point2::new(0.37, 0.2);
            let control = definition
                .screw_derivatives_with_flags(uv, 2, 2, flags)
                .unwrap();
            let arm = motion.turn(Vec3::new(1.37, 0.0, 0.37), 0.2);
            let velocity = Vec3::Z.cross(arm) + Vec3::Z;
            let tau = det::tan(width * 0.25);
            let x = if ending { tau } else { -tau };
            let alpha = 2.0 * tau / width;
            let second = -4.0 * alpha * alpha * x / det::powi(1.0 + x * x, 2);
            let expected = [
                velocity * rate,
                Vec3::Z.cross(Vec3::Z.cross(arm)) * (rate * rate) + velocity * second,
            ];
            for (j, value) in expected.iter().enumerate() {
                let rounding = gamma(128) * (1.0 + value.length());
                assert!((control[0][j + 1] - *value).length() <= rounding);
            }
        }

        for (ending, piece) in [(true, before), (false, after)] {
            for edit in 0..4 {
                let mut surface = Surface::from(piece.copy());
                surface.set_sweep_definition(definition.clone());
                match edit {
                    1 => surface.reverse(&k, SurfParamType::V).unwrap(),
                    2 => surface.swap_uv(&k).unwrap(),
                    3 => {
                        surface.reverse(&k, SurfParamType::V).unwrap();
                        surface.swap_uv(&k).unwrap();
                    }
                    _ => {}
                }
                let sweep = surface.procedural_sweep().unwrap();
                let definition = sweep.definition();
                let uv = definition.face_parameters(Point2::new(0.37, 0.2)).unwrap();
                assert_eq!(sweep.joint_side_is_left(uv), ending);
                let (_, scale, swapped) = definition.definition_map();
                // Side::Right is the ending face span; a negative map reverses it.
                let side = if ending == (scale[1] < 0.0) {
                    Side::Left
                } else {
                    Side::Right
                };
                let flags = if swapped {
                    EvaluateFlags {
                        u_side: side,
                        ..EvaluateFlags::default()
                    }
                } else {
                    EvaluateFlags {
                        v_side: side,
                        ..EvaluateFlags::default()
                    }
                };
                let expected = definition
                    .screw_derivatives_with_flags(uv, order, order, flags)
                    .unwrap();
                let control = surface.evaluate(&k, uv, order, order, flags).unwrap();
                let actual = sweep.evaluate(&k, uv, order, order).unwrap();
                for (i, row) in expected.iter().enumerate() {
                    for (j, value) in row.iter().enumerate() {
                        let rounding = gamma(128) * (1.0 + value.length());
                        assert!(
                            (control[i][j] - *value).length() <= rounding,
                            "explicit flags: ending={ending}, edit={edit}, derivative=({i},{j})"
                        );
                        assert!(
                            (actual[i][j] - *value).length() <= rounding,
                            "face side: ending={ending}, edit={edit}, derivative=({i},{j})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_split_screw_face_uses_its_own_first_derivatives_at_an_unequal_span_joint() {
        split_screw_end_jets(1);
    }

    #[test]
    fn a_split_screw_face_uses_its_own_second_derivatives_at_an_unequal_span_joint() {
        split_screw_end_jets(2);
    }

    #[test]
    fn checked_runtime_points_cover_sources_maps_axes_and_joints() {
        use super::offset_profile::OffsetProfile;
        let profile = BSplineCurve::create_line_segment(
            3,
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(5.0, 0.0, 1.0),
        )
        .unwrap();
        for axis in [Vec3::Z, Vec3::new(1.0, 0.3, 0.9)] {
            let motion = ScrewMotion::new(Vec3::ZERO, axis, 1.5, None).unwrap();
            for offset in [false, true] {
                let mut definition = ProceduralSweep::create_for_station_widths(
                    &profile,
                    motion.clone(),
                    &[0.0, 0.2, 0.7],
                    0.25,
                )
                .unwrap();
                if offset {
                    definition.offset = Some(OffsetProfile {
                        source: profile.clone(),
                        distance: 0.05,
                        bound: 0.0,
                    });
                }
                for map in [
                    SweepMap::default(),
                    SweepMap {
                        a: [1e8, -1e8],
                        b: [-2.0, 0.5],
                        swapped: true,
                    },
                ] {
                    definition.invalidate_runtime_allowance();
                    definition.map = map;
                    let allowance = definition.runtime_evaluation_allowance().unwrap();
                    assert!(allowance.is_finite() && allowance > 0.0);
                    for wt in [
                        Point2::new(0.0, 0.0),
                        Point2::new(0.37, 0.2),
                        Point2::new(1.0, 0.7),
                    ] {
                        let uv = definition.face_parameters(wt).unwrap();
                        for order in [0, 1, 4] {
                            let point =
                                definition.evaluate_definition(uv, order, order).unwrap()[0][0];
                            definition.verify_runtime_point(uv, point).unwrap();
                            assert!(definition
                                .verify_runtime_point(uv, point + Vec3::X * (1.0 + allowance))
                                .is_err());
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn checked_runtime_refuses_unproved_argument_reduction() {
        let profile =
            BSplineCurve::create_line_segment(3, Vec3::X, Vec3::new(2.0, 0.0, 1.0)).unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        let definition =
            ProceduralSweep::create_for_station_widths(&profile, motion, &[3e15, 3e15 + 0.5], 0.25)
                .unwrap();
        for order in [0, 1, 4] {
            assert!(definition
                .evaluate_definition(Point2::new(0.37, 3e15), order, order)
                .is_err());
        }
    }

    /// Spans of different half angles: each turns by its own (the angle at a span's end
    /// is its station), and the bound is the larger half angle's, which a definition of
    /// that half angle alone has.
    #[test]
    fn each_span_keeps_its_own_half_angle() {
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(4.0, 0.0, 0.0),
            Point3::new(5.0, 0.0, 1.0),
        )
        .unwrap();
        let z = Vec3::new(0.0, 0.0, 1.0);
        let law = RadialLaw::new(Vec3::X, vec![0.0, 2.0], vec![0.0, 0.5]).unwrap();
        let motion = ScrewMotion::new(Point3::ZERO, z, 1.5, Some(law)).unwrap();
        // a span of 0.2 then two of 0.1: half angles 0.1 and 0.05
        let stations = [0.0, 0.2, 0.3, 0.4];
        let mixed =
            ProceduralSweep::create(&line, motion.clone(), &stations, &[0.1, 0.05, 0.05]).unwrap();
        assert_eq!(mixed.half_angles(), &[0.1, 0.05, 0.05]);
        assert_eq!(mixed.half_angle(), 0.1);
        for (t, want) in [(0.0, 0.0), (0.2, 0.2), (0.3, 0.3), (0.4, 0.4)] {
            assert!((mixed.turn_at(t).0 - want).abs() < 1e-15, "{t}");
        }
        // mid-span, the arc turns as a span of its own half angle does
        for (t0, t1, half) in [(0.0_f64, 0.2_f64, 0.1_f64), (0.2, 0.3, 0.05)] {
            let t = t0 + 0.3 * (t1 - t0);
            let s = 2.0 * (t - t0) / (t1 - t0) - 1.0;
            let want = 0.5 * (t0 + t1) + 2.0 * det::atan(det::tan(0.5 * half) * s);
            assert!((mixed.turn_at(t).0 - want).abs() < 1e-15, "{t}");
        }
        let wide = ProceduralSweep::create(&line, motion.clone(), &[0.0, 0.2], &[0.1]).unwrap();
        let narrow =
            ProceduralSweep::create(&line, motion, &[0.2, 0.3, 0.4], &[0.05, 0.05]).unwrap();
        assert!(narrow.bound() < wide.bound());
        // the floor grows with the stations' largest angle: the wide span alone has the
        // same error terms over smaller angles
        assert!(mixed.bound() >= wide.bound());
        assert!(mixed.bound() <= wide.bound() * (1.0 + 1e-6));
    }
}
