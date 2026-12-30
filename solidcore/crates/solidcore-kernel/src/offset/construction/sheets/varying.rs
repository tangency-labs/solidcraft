//! The offset of a surface by a distance that changes along it (solidcraft#40206):
//! `O(u, v) = S(u, v) + d(S(u, v)) n(u, v)`, the distance a polynomial of the height of the
//! base's point along one direction ([`Law`]).
//!
//! Upstream: none (not in SMLib).
//!
//! The net is [`offset_net`](super::offset_net)'s, interpolated in the base's parametrisation
//! and refined until every patch is certified. What differs from the offset by one distance is
//! the distance each Greville point is moved by, the certificate ([`AlongForms`], which also
//! holds where the distance passes zero) and the regularity forms ([`regularity_forms`]).
//! A plane, and a cylinder or cone the distance changes along the axis of, need no fit: their
//! offset is an exact net ([`exact_offset_along`]).
//!
//! Regularity: with `d` a function on the surface, `O_u = S_u + d n_u + d_u n` and
//! `O_v = S_v + d n_v + d_v n`. The terms in `d_u` and `d_v` lie along `n`, so they add only
//! tangential parts to `O_u x O_v`, and `(O_u x O_v) . n = det(I - d W) |S_u x S_v|` with the
//! distance at that point. The offset by a changing distance therefore turns over exactly where
//! the offset by the distance *there* does, and its test is the one of a constant wall with the
//! local distance.
//!
//! Deviations: no upstream counterpart. No recursion.

use super::guided::{Guided, GUIDED_ROUNDS};
use super::{
    box_middle, certified_offset, certify_regular_giving_up, error_forms_for_patch, invalid,
    moved_by, offset_net, positive, proved_fold, restrict_patch, rounded_up, surface_point,
    Bernstein2, Binomials, Bounded, CertifiedOffset, Derivatives, ErrorForms, FaceRegion, Judge,
    Nurbs, Patch, PatchProof, Piece, Regularity, RegularityForms, WholeBox, MAX_FEW_STEP_BOXES,
    MAX_ROUNDS,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::math::{gamma, CPoint};
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::surface::implicit::Implicit;

/// The highest degree a [`Law`] has.
pub const LAW_DEGREE: usize = 3;

/// How often a patch's certificate is quartered before the net is refined instead: the
/// certificate's own slack (a square root replaced by its chord) falls with the square of the
/// piece's size, and a quartering of the forms costs far less than another round of the net.
const CERTIFICATE_QUARTERINGS: usize = 3;

/// A distance that changes along a direction: at the point `x` it is
/// `c0 + c1 t + c2 t^2 + c3 t^3` with `t = g . (x - o)`, a height above the point `o` measured
/// in the length `1 / |g|` along `g`. Signed, positive along the surface's normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Law {
    origin: Vec3,
    gradient: Vec3,
    coefficients: [f64; LAW_DEGREE + 1],
}

impl Law {
    /// The law with the height `t = gradient . (x - origin)` and these coefficients.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a number that is not finite.
    pub fn new(origin: Vec3, gradient: Vec3, coefficients: [f64; LAW_DEGREE + 1]) -> Result<Self> {
        let finite = [origin, gradient]
            .iter()
            .all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
        if !finite || !coefficients.iter().all(|c| c.is_finite()) {
            return Err(invalid("a distance law that is not finite"));
        }
        Ok(Self {
            origin,
            gradient,
            coefficients,
        })
    }

    /// The height of `x`.
    #[must_use]
    pub fn height(&self, x: Vec3) -> f64 {
        self.gradient.dot(x - self.origin)
    }

    /// The distance at `x`.
    #[must_use]
    pub fn at(&self, x: Vec3) -> f64 {
        let t = self.height(x);
        self.coefficients
            .iter()
            .rev()
            .fold(0.0, |acc, &c| acc.mul_add(t, c))
    }

    /// The law's degree: the last coefficient that is not zero, 0 for one distance.
    #[must_use]
    pub fn degree(&self) -> usize {
        self.coefficients
            .iter()
            .rposition(|&c| c != 0.0)
            .unwrap_or(0)
    }

    /// The one distance of a law of degree 0.
    #[must_use]
    pub fn constant(&self) -> Option<f64> {
        let [c0, ..] = self.coefficients;
        (self.degree() == 0).then_some(c0)
    }

    /// The law the other way: every distance with the other sign.
    #[must_use]
    pub fn reversed(&self) -> Self {
        Self {
            coefficients: self.coefficients.map(|c| -c),
            ..*self
        }
    }

    /// An upper bound of the distance's size over `s`: the heights lie between the least and
    /// the largest of the control points' (positive weights), and there each power is at most
    /// the largest height's.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a weight that is not positive or a 2D net.
    pub fn reach(&self, s: &Nurb) -> Result<f64> {
        let mut t = 0.0_f64;
        for row in s.rows() {
            for &c in row {
                let (p, w) = super::coordinates(c, s.is_rational())?;
                if !positive(w) {
                    return Err(invalid("a weight that is not positive"));
                }
                t = t.max(self.height(p * (1.0 / w)).abs());
            }
        }
        let size = self
            .coefficients
            .iter()
            .rev()
            .fold(0.0, |acc: f64, c| acc.mul_add(t, c.abs()));
        if size.is_finite() {
            Ok(size)
        } else {
            Err(invalid("a distance that is not finite"))
        }
    }

    /// The distance on `patch` as a polynomial over its weight: `d = delta / w^m`, `m` the
    /// law's degree (1 at least). Built in the patch's own frame, so the rounding follows the
    /// patch's size; the height of the frame's origin is one number, its rounding counted.
    fn on(&self, patch: &Patch, b: &Binomials) -> Result<OnPatch> {
        let c = box_middle(patch)?;
        let ([x, y, z], w) = moved_by(patch, c)?;
        let one = Bounded::exact(Bernstein2::constant(1.0));
        let weight = w.as_ref().unwrap_or(&one);
        let (g, o) = (self.gradient, self.origin);
        let base = self.height(c);
        let base_err = rounded_up(
            gamma(8)
                * (g.x.abs() * (c.x.abs() + o.x.abs())
                    + g.y.abs() * (c.y.abs() + o.y.abs())
                    + g.z.abs() * (c.z.abs() + o.z.abs())),
        );
        let mut height = x
            .scale(g.x)
            .add_scaled(&y, g.y, b)?
            .add_scaled(&z, g.z, b)?
            .add_scaled(weight, base, b)?;
        height.err = rounded_up(height.err + base_err * weight.f.max_abs_coefficient());
        let m = self.degree().max(1);
        let mut coefficients = self.coefficients.iter().take(m + 1).rev();
        let mut delta = one.scale(coefficients.next().copied().unwrap_or(0.0));
        let mut power = one.clone();
        for &c in coefficients {
            if let Some(w) = &w {
                power = power.mul(w, b)?;
            }
            delta = delta.mul(&height, b)?.add_scaled(&power, c, b)?;
        }
        Ok(OnPatch { delta, w, m })
    }
}

/// [`Law::on`]: `d = delta / w^m` on a patch of weight `w` (`None`: 1).
pub(super) struct OnPatch {
    pub(super) delta: Bounded,
    pub(super) w: Option<Bounded>,
    pub(super) m: usize,
}

/// `w^n`, `None` where it is 1.
fn power(w: Option<&Bounded>, n: usize, b: &Binomials) -> Result<Option<Bounded>> {
    let Some(w) = w else {
        return Ok(None);
    };
    let mut out: Option<Bounded> = None;
    for _ in 0..n {
        out = Some(match out {
            Some(p) => p.mul(w, b)?,
            None => w.clone(),
        });
    }
    Ok(out)
}

/// `f * g`, `f` where `g` is `None` (1).
fn times(f: &Bounded, g: Option<&Bounded>, b: &Binomials) -> Result<Bounded> {
    match g {
        Some(g) => f.mul(g, b),
        None => Ok(f.clone()),
    }
}

/// How far the offset's construction moves each point of the base.
#[derive(Debug, Clone, Copy)]
pub(super) enum Distance<'a> {
    /// By one distance.
    Constant(f64),
    /// By a law's, at most the second number in size over the base.
    Along(&'a Law, f64),
    /// By the distance along a curved guide.
    Guided(&'a Guided<'a>),
}

impl Distance<'_> {
    /// The most refinement rounds of its net.
    pub(super) fn rounds(&self) -> usize {
        match self {
            Distance::Constant(_) | Distance::Along(..) => MAX_ROUNDS,
            Distance::Guided(_) => GUIDED_ROUNDS,
        }
    }

    /// The distance at the base's point `x`.
    pub(super) fn at(&self, x: Vec3) -> f64 {
        match self {
            Distance::Constant(d) => *d,
            Distance::Along(law, _) => law.at(x),
            Distance::Guided(guided) => guided.at(x),
        }
    }

    /// The one distance, or a bound of the changing one's size: what the tests that ask how far
    /// a turn of the normal moves the offset need.
    pub(super) fn reach(&self) -> f64 {
        match self {
            Distance::Constant(d) | Distance::Along(_, d) => *d,
            Distance::Guided(guided) => guided.reach(),
        }
    }

    /// [`super::patch_proof`] for this distance.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn patch_proof(
        &self,
        spatch: &Patch,
        sub: [f64; 4],
        gpatch: &Patch,
        tol: f64,
        b: &Binomials,
        mid: (f64, f64),
    ) -> Result<PatchProof> {
        match self {
            Distance::Constant(d) => super::patch_proof(spatch, sub, gpatch, *d, tol, b, mid),
            Distance::Along(law, _) => {
                let on = law.on(&restrict_patch(spatch, sub), b)?;
                AlongForms::new(spatch, sub, gpatch, on, b)?.proof(tol, b, mid)
            }
            Distance::Guided(guided) => {
                if guided.is_off(sub) {
                    // no point of the face: whatever the net is there, the face is not
                    return Ok(PatchProof {
                        bound: 0.0,
                        splits: [None, None],
                        whole: 0.0,
                        quarters: None,
                    });
                }
                let on = guided.on(&restrict_patch(spatch, sub), b)?;
                AlongForms::new(spatch, sub, gpatch, on, b)?.proof(tol, b, mid)
            }
        }
    }

    /// Whether the offset of `net` is proved to fold at `(u, v)`, by the distance there.
    pub(super) fn folds_at(&self, net: &Nurbs, u: f64, v: f64) -> bool {
        match self {
            Distance::Constant(d) => proved_fold(net, *d, u, v),
            Distance::Along(..) | Distance::Guided(_) => surface_point(net, u, v)
                .is_some_and(|[x, y, z]| proved_fold(net, self.at(Vec3::new(x, y, z)), u, v)),
        }
    }

    /// The regularity forms of `patch` for this distance.
    pub(super) fn regularity_forms(&self, patch: &Patch, b: &Binomials) -> Result<RegularityForms> {
        match self {
            Distance::Constant(d) => RegularityForms::new(patch, *d, b),
            Distance::Along(law, _) => {
                regularity_forms(&RegularityForms::new(patch, 1.0, b)?, law.on(patch, b)?, b)
            }
            Distance::Guided(guided) => regularity_forms(
                &RegularityForms::new(patch, 1.0, b)?,
                guided.on(patch, b)?,
                b,
            ),
        }
    }
}

/// The polynomials that bound how far a net's patch `G` is from the offset of a patch of the
/// base `S = p / w` by a law.
///
/// With `D = G - S`, the unit normal `n = N / |N|` and `d` the law's distance, the error
/// `D - d n` splits into its tangential part, `tau = |D - (D . n) n|`, and its normal part
/// `nu = D . n - d`, so it is `sqrt(tau^2 + nu^2)`. The first is [`ErrorForms`]'s
/// `t / (x2 w^2)`. For the second, `D = D' / w` and `d = delta / w^m` give
/// `nu = (w^(m-1) D' . N - delta |N|) / (w^m |N|)`; `|N| = sqrt(x2)` is no polynomial, so it is
/// replaced by the middle of the band between its chord over the piece's range `[a^2, c^2]` of
/// `x2` and the parallel tangent, which is within `(c - a)^2 / (8 (a + c))` of it. No step
/// divides by the distance, so a distance that passes zero is certified as any other.
#[derive(Clone)]
struct AlongForms {
    /// The tangential form `T` ([`ErrorForms`]).
    t: Bounded,
    /// `|N|^2`.
    x2: Bounded,
    /// `D' . N`.
    side: Bounded,
    /// The distance and the base's weight.
    delta: Bounded,
    w: Option<Bounded>,
    m: usize,
}

impl AlongForms {
    fn new(
        spatch: &Patch,
        sub: [f64; 4],
        gpatch: &Patch,
        on: OnPatch,
        b: &Binomials,
    ) -> Result<Self> {
        if gpatch.w.is_some() {
            return Err(invalid("a weighted net of a changing offset"));
        }
        // built for a distance of 1: the forms read here hold no distance, only its sign
        let ErrorForms { t, x2, side, .. } = error_forms_for_patch(spatch, sub, gpatch, 1.0, b)?;
        let OnPatch { delta, w, m } = on;
        Ok(Self {
            t,
            x2,
            side,
            delta,
            w,
            m,
        })
    }

    fn halves(&self, along_u: bool) -> [Self; 2] {
        let (t0, t1) = self.t.halves(along_u);
        let (x0, x1) = self.x2.halves(along_u);
        let (s0, s1) = self.side.halves(along_u);
        let (d0, d1) = self.delta.halves(along_u);
        let (w0, w1) = match self.w.as_ref().map(|w| w.halves(along_u)) {
            Some((w0, w1)) => (Some(w0), Some(w1)),
            None => (None, None),
        };
        let piece = |t, x2, side, delta, w| Self {
            t,
            x2,
            side,
            delta,
            w,
            m: self.m,
        };
        [piece(t0, x0, s0, d0, w0), piece(t1, x1, s1, d1, w1)]
    }

    /// The certified bound of the error on this piece, infinite where a denominator is not
    /// proved positive or a number is not finite.
    fn bound(&self, b: &Binomials) -> Result<f64> {
        let finite = [&self.t, &self.x2, &self.side, &self.delta]
            .into_iter()
            .chain(self.w.as_ref())
            .all(Bounded::is_finite);
        if !finite {
            return Ok(f64::INFINITY);
        }
        // a positive number lowered past the rounding of the step that gave it
        let low = |x: f64| x * (1.0 - gamma(4)) - f64::MIN_POSITIVE;
        let lowest = |f: &Bounded| low(f.f.min_coefficient() - f.err);
        let largest = |f: &Bounded| rounded_up(f.f.max_abs_coefficient() + f.err);
        let w_low = self.w.as_ref().map_or(1.0, lowest);
        let x2_low = lowest(&self.x2);
        if !positive(w_low) || !positive(x2_low) {
            return Ok(f64::INFINITY);
        }
        let a = low(x2_low.sqrt());
        let c = rounded_up(rounded_up(self.x2.f.max_coefficient() + self.x2.err).sqrt());
        if !positive(a) || !c.is_finite() {
            return Ok(f64::INFINITY);
        }
        // sqrt(x) lies between its chord over [a^2, c^2] and the tangent parallel to it
        let slope = 1.0 / (a + c);
        let half_band = (c - a) * (c - a) * slope * 0.125;
        let line = self.x2.scale(slope).add_scaled(
            &Bounded::exact(Bernstein2::constant(1.0)),
            (a * c).mul_add(slope, half_band),
            b,
        )?;
        // (with the rounding of the line's two numbers)
        let off = rounded_up(half_band + gamma(16) * c);
        let along = times(
            &self.side,
            power(self.w.as_ref(), self.m.saturating_sub(1), b)?.as_ref(),
            b,
        )?;
        let across = along.sub(&self.delta.mul(&line, b)?, b)?;
        if !across.is_finite() {
            return Ok(f64::INFINITY);
        }
        let mut under = a;
        for _ in 0..self.m {
            under = low(under * w_low);
        }
        let x2w2 = low(low(x2_low * w_low) * w_low);
        if !(positive(under) && under.is_finite() && positive(x2w2) && x2w2.is_finite()) {
            return Ok(f64::INFINITY);
        }
        let nu = rounded_up(
            rounded_up(largest(&across) + rounded_up(largest(&self.delta) * off)) / under,
        );
        let tau2 = rounded_up(rounded_up(self.t.f.max_coefficient() + self.t.err).max(0.0) / x2w2);
        let bound = rounded_up(rounded_up(nu.mul_add(nu, tau2)).sqrt());
        Ok(if bound.is_finite() {
            bound
        } else {
            f64::INFINITY
        })
    }

    /// The largest error at nine points of the piece: below the bound, and near it where the
    /// bound is tight. Decides only whether quartering the certificate can help.
    fn sampled(&self) -> f64 {
        let mut worst = 0.0_f64;
        for i in 0..3 {
            for j in 0..3 {
                let (s, t) = (0.5 * f64::from(i), 0.5 * f64::from(j));
                let w = self.w.as_ref().map_or(1.0, |w| w.f.eval(s, t));
                let x2 = self.x2.f.eval(s, t);
                let x = x2.sqrt();
                let powers = |n: usize| (0..n).fold(1.0, |p, _| p * w);
                let nu =
                    self.side.f.eval(s, t) / (w * x) - self.delta.f.eval(s, t) / powers(self.m);
                let tau2 = self.t.f.eval(s, t).max(0.0) / (x2 * w * w);
                worst = worst.max(nu.mul_add(nu, tau2).sqrt());
            }
        }
        worst
    }

    /// The bound over this piece's parts, quartered where a part is above `tol` and at most
    /// [`CERTIFICATE_QUARTERINGS`] times. Above `tol` it says only that the patch is not
    /// certified.
    fn refined_bound(&self, whole: f64, tol: f64, b: &Binomials) -> Result<f64> {
        let mut worst = 0.0_f64;
        let mut parts = vec![(self.clone(), whole, 0)];
        while let Some((forms, bound, depth)) = parts.pop() {
            if bound <= tol {
                worst = worst.max(bound);
                continue;
            }
            if depth == CERTIFICATE_QUARTERINGS {
                return Ok(bound);
            }
            for half in forms.halves(true) {
                for quarter in half.halves(false) {
                    let bound = quarter.bound(b)?;
                    parts.push((quarter, bound, depth + 1));
                }
            }
        }
        Ok(worst)
    }

    /// [`super::patch_proof`] of a changing distance: the patch's bound, and the split a patch
    /// above `tol` asks for.
    fn proof(&self, tol: f64, b: &Binomials, mid: (f64, f64)) -> Result<PatchProof> {
        let whole = self.bound(b)?;
        let mut bound = whole;
        let mut splits = [None, None];
        if bound > tol {
            if self.sampled() <= tol {
                bound = self.refined_bound(whole, tol, b)?;
            }
            if bound > tol {
                let mut worst = [0.0_f64; 2];
                for (slot, along_u) in worst.iter_mut().zip([true, false]) {
                    for half in self.halves(along_u) {
                        *slot = slot.max(half.bound(b)?);
                    }
                }
                let [by_u, by_v] = worst;
                if !by_u.is_finite() && !by_v.is_finite() {
                    splits = [Some(mid.0), Some(mid.1)];
                } else if by_u <= by_v {
                    splits = [Some(mid.0), None];
                } else {
                    splits = [None, Some(mid.1)];
                }
            }
        }
        Ok(PatchProof {
            bound,
            splits,
            whole,
            quarters: None,
        })
    }
}

/// The regularity forms of `patch` for the distance of `law` there.
///
/// [`RegularityForms`] at a distance of 1 are `q0 = L x2^2 + k`, `q1 = h`, `x2` and the trace's
/// pole factor `L` (1 where there is none): for a distance `d` the test is `Q = L x2^2 - d X h +
/// d^2 k > 0` and `2 L X^3 - d h > 0`, `X = sqrt(x2)`. With `d = delta / w^m` both are cleared
/// of the weight by `w^(2m) > 0`: `q0 = w^(2m) L x2^2 + delta^2 k`, `q1 = w^m delta h` and
/// `w^(2m) L` in the trace, a form of the same kind, which the same certificate reads.
pub(super) fn regularity_forms(
    one: &RegularityForms,
    on: OnPatch,
    b: &Binomials,
) -> Result<RegularityForms> {
    let OnPatch { delta, w, m } = on;
    let x4 = times(&one.x2.mul(&one.x2, b)?, one.trace.as_ref(), b)?;
    let bend = one.q0.sub(&x4, b)?;
    let wm = power(w.as_ref(), m, b)?;
    let w2m = match &wm {
        Some(p) => Some(p.mul(p, b)?),
        None => None,
    };
    let q0 = times(&x4, w2m.as_ref(), b)?.add(&delta.mul(&delta, b)?.mul(&bend, b)?, b)?;
    let q1 = times(&delta.mul(&one.q1, b)?, wm.as_ref(), b)?;
    let trace = match (&one.trace, w2m) {
        (Some(l), Some(w)) => Some(l.mul(&w, b)?),
        (Some(l), None) => Some(l.clone()),
        (None, w) => w,
    };
    Ok(RegularityForms {
        q0,
        q1,
        x2: one.x2.clone(),
        pole_factored: one.pole_factored,
        trace,
    })
}

/// The radius of curvature towards the side `side` at the point `[u, v]` of `region`'s pieces,
/// infinite where the surface bends away or no piece holds the point.
pub(super) fn wall_at(region: &[(Piece, bool)], side: f64, [u, v]: [f64; 2]) -> f64 {
    region
        .iter()
        .map(|(piece, _)| piece)
        .find(|piece| {
            let [u0, u1, v0, v1] = piece.range;
            u0 <= u && u <= u1 && v0 <= v && v <= v1
        })
        .map_or(f64::INFINITY, |piece| {
            let (s, t) = super::local(piece.range, u, v);
            Derivatives::of(piece).wall(side, s, t)
        })
}

/// The offset of `s` by the distance of `law` along its normal (`S_u x S_v`, as the NURB's),
/// certified to within `tol` at every parameter, over `s`'s whole domain and in its
/// parametrisation: `G(u, v) = S(u, v) + d(S(u, v)) n(u, v)`. A law of one distance is
/// [`certified_offset`]'s net; of the distance 0 the surface itself.
///
/// # Errors
///
/// Those of [`certified_offset`].
pub fn certified_offset_along(
    k: &Kernel,
    s: &Nurb,
    law: &Law,
    tol: f64,
) -> Result<CertifiedOffset> {
    match law.constant() {
        Some(0.0) => {
            return Ok(CertifiedOffset {
                surface: s.clone(),
                bound: 0.0,
                record_bound: None,
                circle_joints: false,
            })
        }
        Some(d) => return certified_offset(k, s, d, tol),
        None => {}
    }
    let reach = law.reach(s)?;
    offset_net(k, s, Distance::Along(law, reach), tol, Judge::Proved, false)?
        .ok_or_else(|| invalid("an unbudgeted net"))
}

/// Whether the offset of `s` by the distance of `law` is regular over the part of the parameter
/// box `uv_box` that `face` covers (the whole box where it is `None`): [`super::certify_regular_on`]
/// with the distance of each point. A fold's `largest` is the radius of curvature at the point
/// named, the largest distance that works *there*.
///
/// # Errors
///
/// Those of [`super::certify_regular`].
pub fn certify_regular_along(
    k: &Kernel,
    s: &Nurb,
    law: &Law,
    uv_box: Option<[f64; 4]>,
    face: Option<&dyn FaceRegion>,
) -> Result<Regularity> {
    let face = face.unwrap_or(&WholeBox);
    let distance = match law.constant() {
        Some(0.0) => return Ok(Regularity::Regular),
        Some(d) => Distance::Constant(d),
        None => Distance::Along(law, law.reach(s)?),
    };
    certify_regular_giving_up(
        k,
        s,
        distance,
        uv_box,
        face,
        None,
        &mut 0,
        MAX_FEW_STEP_BOXES,
    )
}

/// The exact offset of `s` by the distance of `law`, in `s`'s parametrisation, where `s` lies on
/// the plane, cylinder or cone `on` and the offset is rational in the same degrees:
/// - a plane, by a distance that changes evenly: `x + d(x) n` is affine in `x`, so the control
///   points move by it and the result is the tilted plane;
/// - a cylinder or cone whose distance changes evenly along its axis: the point at the height
///   `z` and radius `r` moves by `d` along the normal, whose axial and radial parts are one pair
///   of numbers on the whole surface, to the height `z + d n_z` and radius `r + d n_r`, both
///   linear in `z`, so a net of circles joined by straight lines keeps its form and the result is
///   a cone (or a cylinder).
///
/// `None` for any other surface or law. `outward` is the side the net's normal `S_u x S_v` is
/// on: 1 away from the axis (along the plane's normal), -1 towards it.
///
/// # Errors
///
/// `InvalidInput` for a weight that is not positive or a 2D net.
pub fn exact_offset_along(
    s: &Nurb,
    on: &Implicit,
    outward: f64,
    law: &Law,
) -> Result<Option<Nurb>> {
    if law.degree() > 1 || !(outward.abs() == 1.0) {
        return Ok(None);
    }
    let rational = s.is_rational();
    let mut out = s.clone();
    let mut put = |i: usize, j: usize, p: Vec3, w: f64| -> Result<()> {
        let slot = out.cpt_mut(i, j)?;
        *slot = if rational {
            CPoint::new(p.x * w, p.y * w, p.z * w, w)
        } else {
            CPoint::new(p.x, p.y, p.z, slot.w)
        };
        Ok(())
    };
    let point = |i: usize, j: usize| -> Result<(Vec3, f64)> {
        let (p, w) = super::coordinates(s.cpt(i, j)?, rational)?;
        if !positive(w) {
            return Err(invalid("a weight that is not positive"));
        }
        Ok((p * (1.0 / w), w))
    };
    match *on {
        Implicit::Plane { normal, .. } => {
            for i in 0..=s.n() {
                for j in 0..=s.m() {
                    let (p, w) = point(i, j)?;
                    put(i, j, p + normal * (outward * law.at(p)), w)?;
                }
            }
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } => {
            let along = law.gradient.dot(axis);
            let aside = law.gradient - axis * along;
            if aside.length() > gamma(32) * law.gradient.length() {
                return Ok(None);
            }
            // the net's direction along the axis: of degree 1, each control row a circle at one
            // height, the weights the same on every row
            let Some(rows_along_v) = rows_of_circles(s, origin, axis)? else {
                return Ok(None);
            };
            let cos = 1.0 / det::hypot(tan_angle, 1.0);
            let (radial, axial) = (outward * cos, -outward * cos * tan_angle);
            let (rows, across) = if rows_along_v {
                (s.m(), s.n())
            } else {
                (s.n(), s.m())
            };
            let index = |row: usize, i: usize| if rows_along_v { (i, row) } else { (row, i) };
            // the directions from the axis, read off the row farthest from it
            let mut widest = (0usize, 0.0_f64);
            let mut heights = Vec::with_capacity(rows + 1);
            for row in 0..=rows {
                let (i, j) = index(row, 0);
                let z = (point(i, j)?.0 - origin).dot(axis);
                let r = tan_angle.mul_add(z, radius);
                if r.abs() > widest.1.abs() {
                    widest = (row, r);
                }
                heights.push((z, r));
            }
            if !positive(widest.1.abs()) {
                return Ok(None);
            }
            for i in 0..=across {
                let (a, c) = index(widest.0, i);
                let x = point(a, c)?.0 - origin;
                let spoke = (x - axis * x.dot(axis)) * (1.0 / widest.1);
                for (row, &(z, r)) in heights.iter().enumerate() {
                    let d = law.at(origin + axis * z);
                    let (a, c) = index(row, i);
                    let (_, w) = point(a, c)?;
                    let moved = origin + axis * d.mul_add(axial, z) + spoke * d.mul_add(radial, r);
                    put(a, c, moved, w)?;
                }
            }
        }
        Implicit::Sphere { .. } | Implicit::Torus { .. } => return Ok(None),
    }
    Ok(Some(out))
}

/// Whether the net `s` on a cylinder or cone about `axis` is circles joined by straight lines:
/// `Some(true)` where its rows of one height run across v (degree 1 in v), `Some(false)` across
/// u, `None` where neither direction is so. Heights and weights agree to rounding.
fn rows_of_circles(s: &Nurb, origin: Vec3, axis: Vec3) -> Result<Option<bool>> {
    let (p, q) = s.degrees();
    let rational = s.is_rational();
    let level = |along_v: bool| -> Result<bool> {
        let (rows, across) = if along_v {
            (s.m(), s.n())
        } else {
            (s.n(), s.m())
        };
        for i in 0..=across {
            let at = |row: usize, i: usize| {
                let c = if along_v {
                    s.cpt(i, row)
                } else {
                    s.cpt(row, i)
                };
                c.and_then(|c| super::coordinates(c, rational))
            };
            let (_, first_weight) = at(0, i)?;
            for row in 0..=rows {
                let ((p, w), (p0, w0)) = (at(row, i)?, at(row, 0)?);
                if !positive(w) || !positive(w0) {
                    return Ok(false);
                }
                let (x, x0) = (p * (1.0 / w) - origin, p0 * (1.0 / w0) - origin);
                let near = gamma(64) * (x.length() + x0.length() + 2.0 * origin.length());
                if (x - x0).dot(axis).abs() > near
                    || (w - first_weight).abs() > gamma(64) * first_weight
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    };
    if q == 1 && level(true)? {
        return Ok(Some(true));
    }
    if p == 1 && level(false)? {
        return Ok(Some(false));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{parabola, quarter_cylinder};
    use super::super::{certify_regular, witness_net};
    use super::*;
    use crate::nurbs::math::NOW;

    /// The graph `z = x^2 / 40 - x y / 60 + y^2 / 90` over `[0, 20] x [0, 30]`, as one
    /// biquadratic Bezier patch: `x = 20 u`, `y = 30 v`, the control heights the polynomial's
    /// blossom (`x^2` has the coefficients 0, 0, 400, `y^2` 0, 0, 900).
    fn graph() -> Nurb {
        let net = [(0.0, 0.0), (10.0, 0.0), (20.0, 400.0)]
            .iter()
            .map(|&(x, xx)| {
                [(0.0, 0.0), (15.0, 0.0), (30.0, 900.0)]
                    .iter()
                    .map(|&(y, yy)| CPoint::new(x, y, xx / 40.0 - x * y / 60.0 + yy / 90.0, NOW))
                    .collect()
            })
            .collect();
        let k = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        Nurb::new(net, 2, 2, k.clone(), k).unwrap()
    }

    /// The graph's point and unit normal (`S_u x S_v` is along `(-f_x, -f_y, 1)`).
    fn graph_at(u: f64, v: f64) -> (Vec3, Vec3) {
        let (x, y) = (20.0 * u, 30.0 * v);
        let z = x * x / 40.0 - x * y / 60.0 + y * y / 90.0;
        let n = Vec3::new(-(x / 20.0 - y / 60.0), -(-x / 60.0 + y / 45.0), 1.0);
        (Vec3::new(x, y, z), n * (1.0 / n.length()))
    }

    /// The parabola's point and normal: `y = 5 - x^2 / 20`, extruded 20 along z, the normal
    /// `S_u x S_v` towards its inside.
    fn parabola_at(u: f64, v: f64) -> (Vec3, Vec3) {
        let x = 20.0 * u - 10.0;
        let n = Vec3::new(-x, -10.0, 0.0);
        (
            Vec3::new(x, 5.0 - x * x / 20.0, 20.0 * v),
            n * (1.0 / n.length()),
        )
    }

    fn point(net: &Nurbs, u: f64, v: f64) -> Vec3 {
        let [x, y, z] = surface_point(net, u, v).unwrap();
        Vec3::new(x, y, z)
    }

    /// The net made for `law` at 21 by 21 parameters: along the normal it is the distance
    /// `wanted` gives there from the base, and beside the normal nothing, within `tol`.
    fn follows(
        s: &Nurb,
        at: impl Fn(f64, f64) -> (Vec3, Vec3),
        law: &Law,
        wanted: impl Fn(Vec3) -> f64,
        tol: f64,
    ) {
        let made = certified_offset_along(&Kernel::default(), s, law, tol).unwrap();
        assert!(made.bound <= tol, "{} over {tol}", made.bound);
        let net = witness_net(&made.surface).unwrap();
        for i in 0..=20 {
            for j in 0..=20 {
                let (u, v) = (f64::from(i) / 20.0, f64::from(j) / 20.0);
                let (p, n) = at(u, v);
                let gap = point(&net, u, v) - p;
                let along = gap.dot(n);
                assert!(
                    (along - wanted(p)).abs() <= tol,
                    "({u}, {v}): {along} for {}",
                    wanted(p)
                );
                assert!((gap - n * along).length() <= tol, "({u}, {v})");
            }
        }
    }

    /// Two, three and no whole millimetres on a parabolic and a doubly curved face: at 441
    /// points of each the distance along the exact normal is the law's.
    #[test]
    fn the_distance_follows_the_law_on_spline_faces() {
        let up = Vec3::new(0.0, 0.0, 1.0 / 20.0);
        let even = Law::new(Vec3::ZERO, up, [2.0, 3.0, 0.0, 0.0]).unwrap();
        for two_spans in [false, true] {
            follows(
                &parabola(two_spans),
                parabola_at,
                &even,
                |p| 2.0 + 0.15 * p.z,
                1e-3,
            );
        }
        // from -2 through nothing to 3 over 40 mm along x
        let through = Law::new(
            Vec3::ZERO,
            Vec3::new(1.0 / 20.0, 0.0, 0.0),
            [-2.0, 5.0, 0.0, 0.0],
        );
        follows(
            &graph(),
            graph_at,
            &through.unwrap(),
            |p| -2.0 + 0.25 * p.x,
            1e-3,
        );
        // a cubic along a slanting direction: t = (y + z) / 40, d = 1 + 6 t^2 - 4 t^3
        let g = Vec3::new(0.0, 1.0 / 40.0, 1.0 / 40.0);
        let smooth = Law::new(Vec3::ZERO, g, [1.0, 0.0, 6.0, -4.0]).unwrap();
        let wanted = |p: Vec3| {
            let t = (p.y + p.z) / 40.0;
            1.0 + 6.0 * t * t - 4.0 * t * t * t
        };
        follows(&graph(), graph_at, &smooth, wanted, 1e-2);
    }

    /// A rational base: the quarter cylinder of radius 10, 20 high, by a distance that changes
    /// round it (along x), at every point `10 + d` from the axis.
    #[test]
    fn a_distance_round_a_cylinder_is_certified_on_its_weights() {
        let s = quarter_cylinder();
        let g = Vec3::new(0.1, 0.0, 0.0);
        let law = Law::new(Vec3::ZERO, g, [1.0, 2.0, 0.0, 0.0]).unwrap();
        let made = certified_offset_along(&Kernel::default(), &s, &law, 1e-3).unwrap();
        assert!(made.bound <= 1e-3);
        let (net, base) = (
            witness_net(&made.surface).unwrap(),
            witness_net(&s).unwrap(),
        );
        for i in 0..=20 {
            let u = f64::from(i) / 20.0;
            let (p, q) = (point(&base, u, 0.3), point(&net, u, 0.3));
            assert!(
                (det::hypot(q.x, q.y) - (11.0 + 0.2 * p.x)).abs() <= 1e-3,
                "{u}"
            );
            assert!((q.z - p.z).abs() <= 1e-3, "{u}");
        }
    }

    /// A cylinder of radius 10 moved in by 2 at the bottom to 15 at the top turns over where
    /// the distance passes 10, at the height 20 * 8 / 13; by 2 to 9 it does not. The point
    /// named lies above that height and its radius is the cylinder's.
    #[test]
    fn a_fold_is_named_where_the_distance_passes_the_radius() {
        let k = Kernel::default();
        let s = quarter_cylinder();
        let (_, n) = {
            let net = witness_net(&s).unwrap();
            let p = nurbs_normal(&net, 0.4, 0.5);
            (point(&net, 0.4, 0.5), p)
        };
        // the side towards the axis
        let p = point(&witness_net(&s).unwrap(), 0.4, 0.5);
        let inward = if n.dot(Vec3::new(p.x, p.y, 0.0)) > 0.0 {
            -1.0
        } else {
            1.0
        };
        let up = Vec3::new(0.0, 0.0, 1.0 / 20.0);
        let law = |a: f64, b: f64| {
            Law::new(Vec3::ZERO, up, [inward * a, inward * (b - a), 0.0, 0.0]).unwrap()
        };
        let regular = certify_regular_along(&k, &s, &law(2.0, 9.0), None, None).unwrap();
        assert_eq!(regular, Regularity::Regular);
        let folds = certify_regular_along(&k, &s, &law(2.0, 15.0), None, None).unwrap();
        let Regularity::Folds {
            largest,
            at: Some([x, y, z]),
        } = folds
        else {
            panic!("{folds:?}");
        };
        assert!((largest - 10.0).abs() < 1e-9, "{largest}");
        assert!((det::hypot(x, y) - 10.0).abs() < 1e-9);
        assert!(z > 20.0 * 8.0 / 13.0, "{z}");
    }

    fn nurbs_normal(net: &Nurbs, u: f64, v: f64) -> Vec3 {
        let h = 1e-6;
        let p = point(net, u, v);
        (point(net, u + h, v) - p).cross(point(net, u, v + h) - p)
    }

    /// The parabola's radius is `10 (1 + x^2 / 100)^(3/2)`, 10 at its middle and over
    /// `10 + 0.15 x^2`. The distance `5 + 0.15 x^2` stays under it everywhere though its
    /// largest value, 20, folds as one distance; `11 - 0.1 x^2` is over it only where
    /// `0.25 x^2 < 1`, within 2 of the middle.
    #[test]
    fn the_fold_test_takes_the_distance_at_each_point() {
        let k = Kernel::default();
        let s = parabola(true);
        let across = Vec3::new(0.1, 0.0, 0.0);
        let law = |c0: f64, c2: f64| Law::new(Vec3::ZERO, across, [c0, 0.0, c2, 0.0]).unwrap();
        let grows = certify_regular_along(&k, &s, &law(5.0, 15.0), None, None).unwrap();
        assert_eq!(grows, Regularity::Regular);
        let one = certify_regular(&k, &s, 20.0, None).unwrap();
        assert!(matches!(one, Regularity::Folds { .. }), "{one:?}");
        let falls = certify_regular_along(&k, &s, &law(11.0, -10.0), None, None).unwrap();
        let Regularity::Folds {
            largest,
            at: Some([x, ..]),
        } = falls
        else {
            panic!("{falls:?}");
        };
        assert!(x.abs() < 2.0, "{x}");
        let radius = 10.0 * det::powf(1.0 + x * x / 100.0, 1.5);
        assert!((largest - radius).abs() < 1e-9, "{largest} {radius}");
        // the other side has no bend: any distance is regular there
        let out = certify_regular_along(&k, &s, &law(11.0, -10.0).reversed(), None, None).unwrap();
        assert_eq!(out, Regularity::Regular);
    }

    /// The exact cases: a plane by 2 to 4 over 40 mm is the plane tilted by 1 in 20, and the
    /// cylinder of radius 10 by 2 to 5 over its height the cone of radius 12 to 15. A cone moved
    /// back by the same law read on it is not asked: a law across the axis is no exact case.
    #[test]
    fn a_plane_stays_a_plane_and_a_cylinder_becomes_a_cone() {
        let line = vec![0.0, 0.0, 1.0, 1.0];
        let net = [0.0, 40.0]
            .iter()
            .map(|&x| {
                [0.0, 20.0]
                    .iter()
                    .map(|&y| CPoint::new(x, y, 0.0, NOW))
                    .collect()
            })
            .collect();
        let flat = Nurb::new(net, 1, 1, line.clone(), line).unwrap();
        let on = Implicit::Plane {
            origin: Vec3::ZERO,
            normal: Vec3::new(0.0, 0.0, 1.0),
        };
        let x = Vec3::new(1.0 / 40.0, 0.0, 0.0);
        let law = Law::new(Vec3::ZERO, x, [2.0, 2.0, 0.0, 0.0]).unwrap();
        let tilted = exact_offset_along(&flat, &on, 1.0, &law).unwrap().unwrap();
        for (i, z) in [(0, 2.0), (1, 4.0)] {
            for j in 0..2 {
                assert!((tilted.cpt(i, j).unwrap().z - z).abs() < 1e-14);
            }
        }
        let s = quarter_cylinder();
        let on = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: 10.0,
            tan_angle: 0.0,
        };
        let up = Vec3::new(0.0, 0.0, 1.0 / 20.0);
        let law = Law::new(Vec3::ZERO, up, [2.0, 3.0, 0.0, 0.0]).unwrap();
        let cone = exact_offset_along(&s, &on, 1.0, &law).unwrap().unwrap();
        let net = witness_net(&cone).unwrap();
        for i in 0..=10 {
            for j in 0..=10 {
                let p = point(&net, f64::from(i) / 10.0, f64::from(j) / 10.0);
                assert!(
                    (det::hypot(p.x, p.y) - (12.0 + 0.15 * p.z)).abs() < 1e-12,
                    "{p:?}"
                );
            }
        }
        let across = Law::new(Vec3::ZERO, x, [2.0, 3.0, 0.0, 0.0]).unwrap();
        assert!(exact_offset_along(&s, &on, 1.0, &across).unwrap().is_none());
    }
}
