//! Display tessellation plans: the parameter-space triangulation of every face of a body,
//! with the surfaces to evaluate it on, kept apart from the evaluation itself.
//!
//! The kernel decides *where* the vertices go (in each face's (u, v) parameters, with the
//! shared edge nodes fixed in 3D so neighbouring faces meet exactly) and *how* they are
//! connected. Evaluating the surfaces at those parameters is the bulk of the work and has no
//! branching on topology, so it can run anywhere: [`TessPlan::evaluate`] does it on the CPU,
//! and the GPU evaluator runs the same maths in a compute shader. Both evaluate the
//! [`EvalSurface`] forms defined here, so the two cannot drift apart.
//!
//! References: Piegl & Tiller, *The NURBS Book* (2nd ed.), A2.1 (span), A2.3 (basis
//! functions and derivatives), §4.5 (derivatives of a rational surface). [`uv`] finds the
//! parameters of a point on an evaluator surface.

// SolidCraft's plan evaluator, moved here from its geom crate as it is (RFC 0003, item 1.1), so
// it stays the same text as its history; where it overlaps the rest of `solidcore::eval`, the two
// are unified in a later step. Its slice indexing is checked access;
// the rest of the kernel's lints come with that step.
#![allow(
    missing_docs,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::assigning_clones,
    clippy::doc_markdown,
    clippy::return_self_not_must_use,
    clippy::if_not_else,
    clippy::map_unwrap_or,
    clippy::cast_lossless,
    clippy::must_use_candidate,
    clippy::unreadable_literal,
    clippy::many_single_char_names
)]

use crate::math::det;
use super::vec::VecExt as _;
use crate::math::Vec3;

pub use super::spline::MAX_SPLINE_DEGREE;

pub mod basis;
pub mod partials;
pub mod uv;

mod differential;
mod normal;
pub use differential::{CurveJet, SurfaceJet};

/// Most knots in one evaluable knot vector (bounds the shader's span search). A record spline
/// of `131_072` controls has at most degree 16, so at most `131_089` knots; `262_144` covers that.
pub const MAX_EVAL_KNOTS: usize = 1 << 18;
/// Most control points in one evaluable surface.
pub const MAX_EVAL_POINTS: usize = 1 << 18;
/// Basis slots for the highest evaluable degree.
pub const W: usize = MAX_SPLINE_DEGREE + 1;

/// A rational B-spline curve: homogeneous control points `[x·w, y·w, z·w, w]`. Outside its
/// domain it continues as the polynomial of the end span (a line extends for ever).
#[derive(Clone, Debug, PartialEq)]
pub struct EvalCurve {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub ctrl: Vec<[f64; 4]>,
}

/// A surface in a form both evaluators understand.
#[derive(Clone, Debug, PartialEq)]
pub enum EvalSurface {
    /// `origin + u·du + v·dv`.
    Plane { origin: Vec3, du: Vec3, dv: Vec3 },
    /// A rational tensor B-spline; control point `(i, j)` is `ctrl[j·count[0] + i]`. `closed`:
    /// whether it closes on itself along each direction ([`uv::closed`]), worked out once by
    /// [`EvalSurface::nurbs`] (every evaluation outside the knot interval asks, and the test
    /// walks the whole control net).
    Nurbs {
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        count: [usize; 2],
        ctrl: Vec<[f64; 4]>,
        closed: [bool; 2],
    },
    /// `profile(u)` turned by the angle `v` (right-handed) about the axis through `origin`
    /// along the unit `axis`, then mapped by the affine `transform` (row-major 3×4); with
    /// `swap` the parameters are exchanged first (the surface is evaluated at `(v, u)`).
    Revolved {
        profile: EvalCurve,
        origin: Vec3,
        axis: Vec3,
        transform: [[f64; 4]; 3],
        swap: bool,
    },
}

impl EvalCurve {
    /// Point and first derivative at `t`; `None` if the curve is malformed or its weight
    /// vanishes there.
    pub fn eval(&self, t: f64) -> Option<(Vec3, Vec3)> {
        let p = self.degree;
        let n = self.ctrl.len();
        if p == 0
            || p > MAX_SPLINE_DEGREE
            || n <= p
            || self.knots.len() != n + p + 1
            || !t.is_finite()
        {
            return None;
        }
        self.eval_on(span_of(&self.knots, p, n, t), t)
    }

    /// The first derivative at `t` from either side: on the knot spans that end and start
    /// there where `t` is a knot (the polynomials either side of it), else the derivative twice.
    pub fn sides(&self, t: f64) -> Option<(Vec3, Vec3)> {
        let p = self.degree;
        let n = self.ctrl.len();
        if p == 0
            || p > MAX_SPLINE_DEGREE
            || n <= p
            || self.knots.len() != n + p + 1
            || !t.is_finite()
        {
            return None;
        }
        let right = span_of(&self.knots, p, n, t);
        // The last non-empty span before `t`'s, when `t` is where it starts.
        let left = match self.knots.get(right) {
            Some(&k) if k == t => {
                (p..right).rev().find(|&i| matches!((self.knots.get(i), self.knots.get(i + 1)), (Some(a), Some(b)) if a < b)).unwrap_or(right)
            }
            _ => right,
        };
        Some((self.eval_on(left, t)?.1, self.eval_on(right, t)?.1))
    }

    /// Point and first derivative at `t` of the polynomial on knot span `span`.
    fn eval_on(&self, span: usize, t: f64) -> Option<(Vec3, Vec3)> {
        let p = self.degree;
        let ders = basis_ders(&self.knots, span, p, t)?;
        let (mut a, mut da) = ([0.0; 4], [0.0; 4]);
        for (k, (n0, n1)) in ders[0].iter().zip(&ders[1]).take(p + 1).enumerate() {
            let c = self.ctrl.get(span + k - p)?;
            for ((ad, dad), cd) in a.iter_mut().zip(da.iter_mut()).zip(c.iter()) {
                *ad += n0 * cd;
                *dad += n1 * cd;
            }
        }
        rational(a, da)
    }
}

impl EvalSurface {
    /// The rational tensor B-spline [`EvalSurface::Nurbs`], with whether it closes on itself.
    pub fn nurbs(
        degree: [usize; 2],
        knots: [Vec<f64>; 2],
        count: [usize; 2],
        ctrl: Vec<[f64; 4]>,
    ) -> EvalSurface {
        let closed = uv::closed(degree, &knots, count, &ctrl);
        EvalSurface::Nurbs {
            degree,
            knots,
            count,
            ctrl,
            closed,
        }
    }

    /// Point and unit normal (`S_u × S_v`, oriented as the surface) at `(u, v)`. A degenerate
    /// point (a cone's apex, a sphere's pole) takes its normal from a step inside; anything
    /// that still fails gives the origin and +Z rather than a NaN.
    pub fn eval(&self, u: f64, v: f64) -> (Vec3, Vec3) {
        let Some((p, du, dv)) = self.derivs(u, v) else {
            return (Vec3::ZERO, Vec3::Z);
        };
        if !normal::collapsed_boundary(self, u, v) {
            if let Some(n) = self.regular_normal(du, dv) {
                return (p, n);
            }
        }
        // Step into the parameter domain around the degenerate point: never past the end of an
        // interval, where the extrapolated surface folds back over the pole and its normal
        // points the other way.
        let h = 1e-6 * (1.0 + u.abs().max(v.abs()));
        let inside = |d: usize, t: f64, s: f64| {
            self.interval(d)
                .is_none_or(|(lo, hi)| (lo..=hi).contains(&(t + s * h)))
        };
        for (su, sv) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            if inside(0, u, su) && inside(1, v, sv) {
                if let Some(n) = self
                    .derivs(u + su * h, v + sv * h)
                    .and_then(|(_, a, b)| self.regular_normal(a, b))
                {
                    return (p, n);
                }
            }
        }
        (p, Vec3::Z)
    }

    /// The unit normal from the first partials `du` and `dv`, oriented as the surface; `None` at
    /// a degenerate point, where they are parallel or one vanishes.
    fn regular_normal(&self, du: Vec3, dv: Vec3) -> Option<Vec3> {
        normal::normal(du, dv).map(|n| self.oriented(n))
    }

    /// Point and unit normal at `(u, v)` where the first partials give one there; `None` at a
    /// degenerate point (a cone's apex, a sphere's pole) or off the surface.
    pub fn regular(&self, u: f64, v: f64) -> Option<(Vec3, Vec3)> {
        if normal::collapsed_boundary(self, u, v) {
            return None;
        }
        let (p, du, dv) = self.derivs(u, v)?;
        Some((p, self.regular_normal(du, dv)?))
    }

    /// The active parameter interval along `d` (0: u, 1: v) of a spline, or of a revolution's
    /// profile; `None` where the parameter is unbounded (a plane, a revolution's angle).
    fn interval(&self, d: usize) -> Option<(f64, f64)> {
        match self {
            EvalSurface::Plane { .. } => None,
            EvalSurface::Nurbs {
                degree,
                knots,
                count,
                ..
            } => Some((
                *knots.get(d)?.get(*degree.get(d)?)?,
                *knots.get(d)?.get(*count.get(d)?)?,
            )),
            EvalSurface::Revolved { profile, swap, .. } => (d == usize::from(*swap))
                .then(|| {
                    Some((
                        *profile.knots.get(profile.degree)?,
                        *profile.knots.get(profile.ctrl.len())?,
                    ))
                })
                .flatten(),
        }
    }

    /// Mirror transforms reverse the cross product of the mapped derivatives.
    fn oriented(&self, n: Vec3) -> Vec3 {
        match self {
            EvalSurface::Revolved { transform: m, .. } if det3(m) < 0.0 => -n,
            _ => n,
        }
    }

    /// `uv` with each parameter along which a spline closes on itself (or a revolution's
    /// profile does) moved by whole periods into the active knot interval (unchanged inside it,
    /// and for any other surface): the parameters both evaluators take for a point of a closed
    /// spline found a period away.
    pub fn wrap(&self, uv: [f64; 2]) -> [f64; 2] {
        if let EvalSurface::Revolved { profile, swap, .. } = self {
            let d = usize::from(*swap);
            let range = self.interval(d);
            let mut out = uv;
            if let (Some(r), Some(x)) = (range, out.get_mut(d)) {
                if !(r.0..=r.1).contains(x) && uv::closed_curve(profile) {
                    *x = uv::wrap_into(*x, r);
                }
            }
            return out;
        }
        let EvalSurface::Nurbs { closed, .. } = self else {
            return uv;
        };
        let mut out = uv;
        for (d, (x, shut)) in out.iter_mut().zip(closed.iter()).enumerate() {
            if let (true, Some(r)) = (*shut, self.interval(d)) {
                if !(r.0..=r.1).contains(&*x) {
                    *x = uv::wrap_into(*x, r);
                }
            }
        }
        out
    }

    /// Point and first partial derivatives (a closed spline's parameters wrapped into its
    /// active interval first, [`EvalSurface::wrap`]).
    pub fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        match self {
            EvalSurface::Plane { origin, du, dv } => Some((*origin + *du * u + *dv * v, *du, *dv)),
            EvalSurface::Nurbs {
                degree,
                knots,
                count,
                ctrl,
                ..
            } => {
                let [u, v] = self.wrap([u, v]);
                nurbs_derivs(*degree, knots, *count, ctrl, [u, v], |c| *c)
            }
            EvalSurface::Revolved {
                profile,
                origin,
                axis,
                transform,
                swap,
            } => {
                let [u, v] = self.wrap([u, v]);
                let (s, a) = if *swap { (v, u) } else { (u, v) };
                let (c, dc) = profile.eval(s)?;
                let (sin, cos) = det::sin_cos(a);
                let rot = |x: Vec3| x * cos + axis.cross(x) * sin + *axis * (axis.dot(x) * (1.0 - cos));
                let r = c - *origin;
                let p = *origin + rot(r);
                let ds = rot(dc);
                // d/dθ of the rotated point: axis × (rotated radius).
                let da = axis.cross(rot(r));
                let (p, ds, da) = (
                    affine(transform, p),
                    linear(transform, ds),
                    linear(transform, da),
                );
                Some(if *swap { (p, da, ds) } else { (p, ds, da) })
            }
        }
    }
}

impl EvalSurface {
    /// The second partial derivatives `(S_uu, S_uv, S_vv)` at (u, v) of a plane or spline (zero
    /// on a plane); `None` for a revolution (its profile carries first derivatives only) and
    /// where the spline cannot be evaluated.
    pub fn second(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        match self {
            EvalSurface::Plane { .. } => Some((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO)),
            EvalSurface::Nurbs {
                degree,
                knots,
                count,
                ctrl,
                ..
            } => {
                let [u, v] = self.wrap([u, v]);
                nurbs_second(*degree, knots, *count, ctrl, u, v)
            }
            EvalSurface::Revolved { .. } => None,
        }
    }
}

/// The values and first two derivatives of the `p + 1` basis functions of degree `p` alive at
/// `t` ([`basis::basis_derivatives`]), and the span they live on. A `t` past an end of
/// the knot range by no more than rounding (a boundary point carried off by a pcurve's
/// evaluation, which [`nurbs_derivs`] takes as it is) is that end: the basis functions are zero
/// outside their supports, so the derivatives there would not exist.
fn basis_second(knots: &[f64], p: usize, n: usize, t: f64) -> Option<(usize, Vec<[f64; 3]>)> {
    let (first, ders) = basis::basis_derivatives(knots, p, n, onto_knots(knots, p, n, t)?, 2)?;
    Some((
        first + p,
        ders.iter()
            .map(|d| Some([*d.first()?, *d.get(1)?, *d.get(2)?]))
            .collect::<Option<_>>()?,
    ))
}

/// `t`, or the end of the knot range of a spline of degree `p` over `n` points when `t` is past
/// it by no more than rounding ([`basis_second`]).
pub fn onto_knots(knots: &[f64], p: usize, n: usize, t: f64) -> Option<f64> {
    let (&lo, &hi) = (knots.get(p)?, knots.get(n)?);
    let slack = BOUNDARY_ROUNDING * (hi - lo).abs().max(lo.abs()).max(hi.abs()).max(1.0);
    Some(if t < lo && t >= lo - slack {
        lo
    } else if t > hi && t <= hi + slack {
        hi
    } else {
        t
    })
}

/// How far past its knot range, relative to the range's magnitude, a parameter is still the range's
/// end: the room a pcurve's interval has for rounding (`brep::topology::PCURVE_INTERVAL`).
const BOUNDARY_ROUNDING: f64 = 1e-9;

fn nurbs_second(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    count: [usize; 2],
    ctrl: &[[f64; 4]],
    u: f64,
    v: f64,
) -> Option<(Vec3, Vec3, Vec3)> {
    let [pu, pv] = degree;
    let [nu, nv] = count;
    let ok = |p: usize, n: usize, k: &[f64]| {
        (1..=MAX_SPLINE_DEGREE).contains(&p) && n > p && k.len() == n + p + 1
    };
    if !ok(pu, nu, &knots[0]) || !ok(pv, nv, &knots[1]) || nu.checked_mul(nv)? != ctrl.len() {
        return None;
    }
    let ((su, bu), (sv, bv)) = (
        basis_second(&knots[0], pu, nu, u)?,
        basis_second(&knots[1], pv, nv, v)?,
    );
    // Homogeneous sums: [A, A_u, A_v, A_uu, A_uv, A_vv].
    let mut a = [[0.0f64; 4]; 6];
    for (j, bj) in bv.iter().enumerate() {
        for (i, bi) in bu.iter().enumerate() {
            let c = ctrl.get((sv + j - pv) * nu + su + i - pu)?;
            let w = [
                bi[0] * bj[0],
                bi[1] * bj[0],
                bi[0] * bj[1],
                bi[2] * bj[0],
                bi[1] * bj[1],
                bi[0] * bj[2],
            ];
            for (sum, w) in a.iter_mut().zip(w) {
                for (sd, cd) in sum.iter_mut().zip(c.iter()) {
                    *sd += w * cd;
                }
            }
        }
    }
    let w = a[0][3];
    if !(w.abs() > 1e-300) {
        return None;
    }
    let xyz = |h: &[f64; 4]| Vec3::new(h[0], h[1], h[2]);
    // S = A / w, differentiated by the quotient rule.
    let s = xyz(&a[0]) * (1.0 / w);
    let su_ = (xyz(&a[1]) - s * a[1][3]) * (1.0 / w);
    let sv_ = (xyz(&a[2]) - s * a[2][3]) * (1.0 / w);
    let suu = (xyz(&a[3]) - su_ * (2.0 * a[1][3]) - s * a[3][3]) * (1.0 / w);
    let suv = (xyz(&a[4]) - su_ * a[2][3] - sv_ * a[1][3] - s * a[4][3]) * (1.0 / w);
    let svv = (xyz(&a[5]) - sv_ * (2.0 * a[2][3]) - s * a[5][3]) * (1.0 / w);
    (suu.is_finite() && suv.is_finite() && svv.is_finite()).then_some((suu, suv, svv))
}

fn affine(m: &[[f64; 4]; 3], p: Vec3) -> Vec3 {
    linear(m, p) + Vec3::new(m[0][3], m[1][3], m[2][3])
}

fn linear(m: &[[f64; 4]; 3], v: Vec3) -> Vec3 {
    let row = |r: &[f64; 4]| r[0] * v.x + r[1] * v.y + r[2] * v.z;
    Vec3::new(row(&m[0]), row(&m[1]), row(&m[2]))
}

fn det3(m: &[[f64; 4]; 3]) -> f64 {
    m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
}

/// The point and derivative of a rational function from its homogeneous value and derivative.
fn rational(a: [f64; 4], da: [f64; 4]) -> Option<(Vec3, Vec3)> {
    let w = a[3];
    if !(w.abs() > 1e-300) {
        return None;
    }
    let p = Vec3::new(a[0] / w, a[1] / w, a[2] / w);
    let d = (Vec3::new(da[0], da[1], da[2]) - p * da[3]) * (1.0 / w);
    (p.is_finite() && d.is_finite()).then_some((p, d))
}

/// Evaluate a tensor spline's point and first partials from its homogeneous controls.
pub fn nurbs_derivs<C>(
    degree: [usize; 2],
    knots: &[Vec<f64>; 2],
    count: [usize; 2],
    ctrl: &[C],
    [u, v]: [f64; 2],
    components: impl Fn(&C) -> [f64; 4],
) -> Option<(Vec3, Vec3, Vec3)> {
    let [pu, pv] = degree;
    let [nu, nv] = count;
    let ok = |p: usize, n: usize, k: &[f64]| {
        (1..=MAX_SPLINE_DEGREE).contains(&p) && n > p && k.len() == n + p + 1
    };
    if !ok(pu, nu, &knots[0]) || !ok(pv, nv, &knots[1]) || nu.checked_mul(nv)? != ctrl.len() {
        return None;
    }
    let (su, sv) = (span_of(&knots[0], pu, nu, u), span_of(&knots[1], pv, nv, v));
    let (mut bu, mut bv) = ([[0.0f64; W]; 2], [[0.0f64; W]; 2]);
    basis_ders_into(&knots[0], su, pu, u, &mut bu)?;
    basis_ders_into(&knots[1], sv, pv, v, &mut bv)?;
    let (mut s, mut s_u, mut s_v) = ([0.0; 4], [0.0; 4], [0.0; 4]);
    let (mut max_xyz, mut max_weight) = (0.0_f64, 0.0_f64);
    let u0 = su.checked_sub(pu)?;
    let v0 = sv.checked_sub(pv)?;
    for (b, (&nv0, &nv1)) in bv[0].iter().zip(&bv[1]).take(pv + 1).enumerate() {
        let start = (v0 + b).checked_mul(nu)?.checked_add(u0)?;
        let row = ctrl.get(start..start + pu + 1)?;
        for ((&nu0, &nu1), c) in bu[0].iter().zip(&bu[1]).take(pu + 1).zip(row) {
            let c = components(c);
            max_xyz = max_xyz.max(c[0].abs()).max(c[1].abs()).max(c[2].abs());
            max_weight = max_weight.max(c[3].abs());
            let w00 = nu0 * nv0;
            let w10 = nu1 * nv0;
            let w01 = nu0 * nv1;
            for (((sd, sud), svd), &cd) in s.iter_mut().zip(s_u.iter_mut()).zip(s_v.iter_mut()).zip(c.iter()) {
                *sd += w00 * cd;
                *sud += w10 * cd;
                *svd += w01 * cd;
            }
        }
    }
    if let (Some((point, du)), Some((_, dv))) = (rational(s, s_u), rational(s, s_v)) {
        // Each quotient derivative subtracts p * W' from the weighted control
        // sum. If cancellation can consume half the significand, differentiate
        // control differences instead. This also keeps a constant pole row exact.
        let norm = |v: Vec3| v.x.abs().max(v.y.abs()).max(v.z.abs());
        let sum_abs = |b: &[f64]| b.iter().map(|x| x.abs()).sum::<f64>();
        let scale = (max_xyz + norm(point) * max_weight) / s[3].abs() * f64::EPSILON.sqrt();
        if norm(du) > scale * sum_abs(bu[1].get(..=pu)?) * sum_abs(bv[0].get(..=pv)?)
            && norm(dv) > scale * sum_abs(bv[1].get(..=pv)?) * sum_abs(bu[0].get(..=pu)?)
        {
            return Some((point, du, dv));
        }
    }
    let (bu, bv) = (&bu[0], &bv[0]);
    let (mut bdu, mut bdv) = ([0.0; W], [0.0; W]);
    basis_funs(&knots[0], su, pu - 1, u, &mut bdu)?;
    basis_funs(&knots[1], sv, pv - 1, v, &mut bdv)?;
    let (mut s_u, mut s_v) = ([0.0; 4], [0.0; 4]);
    // Differentiate control points before summing. In particular, a constant
    // pole row has an exactly zero tangent, without cancelling large terms.
    for (b, nv0) in bv.iter().take(pv + 1).enumerate() {
        for (a, nu0) in bdu.iter().take(pu).enumerate() {
            let i = su + a - pu;
            let k = (sv + b - pv) * nu + i;
            let denominator = knots[0].get(i + pu + 1)? - knots[0].get(i + 1)?;
            if denominator > 0.0 {
                let (a, b) = (components(ctrl.get(k)?), components(ctrl.get(k + 1)?));
                let weight = nu0 * nv0 * pu as f64 / denominator;
                for (sum, (a, b)) in s_u.iter_mut().zip(a.into_iter().zip(b)) {
                    *sum += weight * (b - a);
                }
            }
        }
    }
    for (b, nv0) in bdv.iter().take(pv).enumerate() {
        for (a, nu0) in bu.iter().take(pu + 1).enumerate() {
            let j = sv + b - pv;
            let k = j * nu + su + a - pu;
            let denominator = knots[1].get(j + pv + 1)? - knots[1].get(j + 1)?;
            if denominator > 0.0 {
                let (a, b) = (components(ctrl.get(k)?), components(ctrl.get(k + nu)?));
                let weight = nu0 * nv0 * pv as f64 / denominator;
                for (sum, (a, b)) in s_v.iter_mut().zip(a.into_iter().zip(b)) {
                    *sum += weight * (b - a);
                }
            }
        }
    }
    let (p, du) = rational(s, s_u)?;
    let (_, dv) = rational(s, s_v)?;
    Some((p, du, dv))
}

/// The knot span used at `t`: the last non-empty span starting at or before `t`, clamped to
/// the valid spans `p ≤ k < n` so parameters just outside the domain extend the end spans.
pub fn span_of(knots: &[f64], p: usize, n: usize, t: f64) -> usize {
    let end = n.min(knots.len().saturating_sub(1));
    if p >= end || t.is_nan() {
        return p;
    }
    let Some(slice) = knots.get(p..end) else { return p };
    let below = slice.partition_point(|&x| x <= t);
    if below == 0 {
        return p;
    }
    let mut k = p + below - 1;
    while k > p && !matches!((knots.get(k), knots.get(k + 1)), (Some(&a), Some(&b)) if a < b) {
        k -= 1;
    }
    k
}

/// The non-zero basis functions of degree `p` on span `span` (NURBS Book A2.2): element `j` is
/// `N_{span−p+j}`.
fn basis_funs(knots: &[f64], span: usize, p: usize, t: f64, n: &mut [f64; W]) -> Option<()> {
    if p >= W {
        return None;
    }
    let kn = |i: usize| knots.get(i).copied();
    n.fill(0.0);
    n[0] = 1.0;
    for j in 1..=p {
        let mut saved = 0.0;
        for (r, nr) in n.iter_mut().enumerate().take(j) {
            // right[r + 1] and left[j − r] of A2.2.
            let right = kn(span + r + 1)? - t;
            let left = t - kn((span + 1 + r).checked_sub(j)?)?;
            let den = right + left;
            let temp = if den != 0.0 { *nr / den } else { 0.0 };
            *nr = saved + right * temp;
            saved = left * temp;
        }
        *n.get_mut(j)? = saved;
    }
    Some(())
}

/// Non-zero basis functions of degree `p` on span `span` and their first derivatives
/// (NURBS Book eq. 2.7, from the degree p − 1 functions on the same span). `ders[0][j]` is
/// `N_{span−p+j}`, `ders[1][j]` its derivative. One-dimensional tables, as the GPU twin keeps
/// them, so a high degree costs its own work only.
pub fn basis_ders(knots: &[f64], span: usize, p: usize, t: f64) -> Option<[[f64; W]; 2]> {
    let mut ders = [[0.0f64; W]; 2];
    basis_ders_into(knots, span, p, t, &mut ders)?;
    Some(ders)
}

/// [`basis_ders`] into a table the caller keeps: surface evaluation runs this for every point,
/// and moving the tables by value took about a quarter of the time of meshing a curved face.
fn basis_ders_into(
    knots: &[f64],
    span: usize,
    p: usize,
    t: f64,
    ders: &mut [[f64; W]; 2],
) -> Option<()> {
    if p == 0 || p >= W {
        return None;
    }
    let kn = |i: usize| knots.get(i).copied();
    let [values, slopes] = ders;
    // The degree p − 1 functions first, kept in the derivative row, then one A2.2 step into
    // `values` for degree p (avoiding recomputing degrees 1..p − 1); the derivative row is then
    // walked from the top down so each slot still holds degree p − 1 when read.
    basis_funs(knots, span, p - 1, t, slopes)?;
    values.fill(0.0);
    let mut saved = 0.0;
    for r in 0..p {
        let right = kn(span + r + 1)? - t;
        let left = t - kn((span + 1 + r).checked_sub(p)?)?;
        let den = right + left;
        let nr = *slopes.get(r)?;
        let temp = if den != 0.0 { nr / den } else { 0.0 };
        *values.get_mut(r)? = saved + right * temp;
        saved = left * temp;
    }
    *values.get_mut(p)? = saved;
    // N'_{i,p} = p·(N_{i,p−1}/(u_{i+p}−u_i) − N_{i+1,p−1}/(u_{i+p+1}−u_{i+1})), i = span − p + r.
    for r in (0..=p).rev() {
        let mut d = 0.0;
        if r >= 1 {
            let den = kn(span + r)? - kn((span + r).checked_sub(p)?)?;
            if den != 0.0 {
                d += *slopes.get(r - 1)? / den;
            }
        }
        if r < p {
            let den = kn(span + r + 1)? - kn((span + r + 1).checked_sub(p)?)?;
            if den != 0.0 {
                d -= *slopes.get(r)? / den;
            }
        }
        *slopes.get_mut(r)? = d * p as f64;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use crate::math::det;
use super::*;

    fn close(a: Vec3, b: Vec3, tol: f64) -> bool {
        a.dist(b) <= tol
    }

    fn line(a: Vec3, b: Vec3) -> EvalCurve {
        EvalCurve {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            ctrl: vec![[a.x, a.y, a.z, 1.0], [b.x, b.y, b.z, 1.0]],
        }
    }

    const IDENTITY: [[f64; 4]; 3] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];

    #[test]
    fn analytic_surface_jets_recover_polynomial_mixed_derivatives() {
        let mut ctrl = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                let (x, y) = (i as f64 / 2.0, j as f64 / 2.0);
                let z =
                    if i == 2 { 0.4 } else { 0.0 } - if j == 2 { 0.2 } else { 0.0 } + 0.1 * x * y;
                ctrl.push([x, y, z, 1.0]);
            }
        }
        let s = EvalSurface::Nurbs {
            degree: [2, 2],
            knots: [vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 0., 1., 1., 1.]],
            count: [3, 3],
            ctrl,
            closed: [false, false],
        };
        for (u, v) in [(0., 0.), (0.23, 0.71), (1., 1.)] {
            let jet = s.jet(u, v).unwrap();
            assert!(close(
                jet.point,
                Vec3::new(u, v, 0.4 * u * u - 0.2 * v * v + 0.1 * u * v),
                1e-12
            ));
            assert!(close(jet.du, Vec3::new(1., 0., 0.8 * u + 0.1 * v), 1e-12));
            assert!(close(jet.dv, Vec3::new(0., 1., -0.4 * v + 0.1 * u), 1e-12));
            assert!(close(jet.duu, Vec3::Z * 0.8, 1e-12));
            assert!(close(jet.duv, Vec3::Z * 0.1, 1e-12));
            assert!(close(jet.dvv, Vec3::Z * (-0.4), 1e-12));
            let (p, du, dv) = s.derivs(u, v).unwrap();
            assert!(
                close(jet.point, p, 1e-12) && close(jet.du, du, 1e-12) && close(jet.dv, dv, 1e-12)
            );
        }
        assert!(s.jet(f64::NAN, 0.0).is_none());
        let mut invalid = s.clone();
        if let EvalSurface::Nurbs { count, .. } = &mut invalid {
            *count = [usize::MAX, 2];
        }
        assert!(invalid.jet(0.0, 0.0).is_none());
    }
    #[test]
    fn rational_and_revolved_jets_measure_the_full_cylinder_curvature_tensor() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let s = EvalSurface::Nurbs {
            degree: [2, 1],
            knots: [vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 1., 1.]],
            count: [3, 2],
            ctrl: vec![
                [3., 0., 0., 1.],
                [3. * w, 3. * w, 0., w],
                [0., 3., 0., 1.],
                [3., 0., 5., 1.],
                [3. * w, 3. * w, 5. * w, w],
                [0., 3., 5., 1.],
            ],
            closed: [false, false],
        };
        for u in [0.0, 0.13, 0.56, 1.0] {
            let jet = s.jet(u, 0.37).unwrap();
            let around = jet.du.normalized().unwrap();
            assert!((jet.curvature(around, around).unwrap() + 1.0 / 3.0).abs() < 1e-12);
            assert!(jet.curvature(Vec3::Z, Vec3::Z).unwrap().abs() < 1e-12);
            assert!(jet.curvature(around, Vec3::Z).unwrap().abs() < 1e-12);
        }
        for swap in [false, true] {
            let s = EvalSurface::Revolved {
                profile: line(Vec3::new(3., 0., 0.), Vec3::new(3., 0., 5.)),
                origin: Vec3::ZERO,
                axis: Vec3::Z,
                transform: IDENTITY,
                swap,
            };
            let (u, v) = if swap { (0.8, 0.4) } else { (0.4, 0.8) };
            let jet = s.jet(u, v).unwrap();
            let around = Vec3::new(-det::sin(0.8_f64), det::cos(0.8_f64), 0.);
            assert!((jet.curvature(around, around).unwrap().abs() - 1.0 / 3.0).abs() < 1e-12);
            assert!(jet.curvature(around, Vec3::Z).unwrap().abs() < 1e-12);
            let (p, du, dv) = s.derivs(u, v).unwrap();
            assert!(
                close(jet.point, p, 1e-12) && close(jet.du, du, 1e-12) && close(jet.dv, dv, 1e-12)
            );
        }
        let curve = line(Vec3::new(1., 2., 3.), Vec3::new(3., 5., 7.));
        for t in [-0.2, 0., 0.5, 1., 1.3] {
            let jet = curve.jet(t).unwrap();
            assert!(close(
                jet.point,
                Vec3::new(1., 2., 3.) + Vec3::new(2., 3., 4.) * t,
                1e-12
            ));
            assert!(close(jet.second, Vec3::ZERO, 1e-12));
        }
    }

    #[test]
    fn a_translated_regular_boundary_keeps_its_normal() {
        let base = det::powi(2.0_f64, 47);
        let surface = EvalSurface::nurbs(
            [1, 1],
            [vec![0.0, 0.0, 1e-6, 1e-6], vec![0.0, 0.0, 1e-6, 1e-6]],
            [2, 2],
            vec![
                [base, base, base, 1.0],
                [base, base + 1.0, base, 1.0],
                [base, base, base + 1.0, 1.0],
                [base, base + 1.0, base + 1.0, 1.0],
            ],
        );
        assert!(surface.eval(0.0, 0.0).1.dist(Vec3::X) < 1e-12);
    }

    #[test]
    fn rational_second_order_poles_keep_their_normal_at_every_scale_and_orientation() {
        for degree in [2, 6, MAX_SPLINE_DEGREE] {
            for scale in [1e-7, 1.0, 1e7] {
                for rational in [false, true] {
                    for reverse in [false, true] {
                        for swap in [false, true] {
                            let degrees = if swap { [1, degree] } else { [degree, 1] };
                            let counts = degrees.map(|d| d + 1);
                            let knots = degrees.map(|d| {
                                std::iter::repeat_n(0.0, d + 1)
                                    .chain(std::iter::repeat_n(1.0, d + 1))
                                    .collect()
                            });
                            let mut controls = Vec::new();
                            for j in 0..counts[1] {
                                for i in 0..counts[0] {
                                    let (r, t) = if swap { (j, i) } else { (i, j) };
                                    let r = if reverse { degree - r } else { r };
                                    let x = r as f64 / degree as f64;
                                    let z = (r * r.saturating_sub(1)) as f64
                                        / (degree * (degree - 1)) as f64
                                        * t as f64;
                                    let w = if rational {
                                        1.0 + 0.1 * (r % 3) as f64
                                    } else {
                                        1.0
                                    };
                                    controls.push([
                                        scale * (7.0 + x) * w,
                                        scale * 2.0 * w,
                                        scale * (5.0 + z) * w,
                                        w,
                                    ]);
                                }
                            }
                            // The entire rational surface is in y=2*scale; its
                            // positive-r side has outward normal -Y. At r=0 the
                            // cross product vanishes quadratically, not linearly.
                            let surface = EvalSurface::nurbs(degrees, knots, counts, controls);
                            let expected = Vec3::Y * if reverse != swap { 1.0 } else { -1.0 };
                            for t in [0.0, 0.37, 1.0] {
                                let pole = if reverse { 1.0 } else { 0.0 };
                                let uv = if swap { [t, pole] } else { [pole, t] };
                                let (_, normal) = surface.eval(uv[0], uv[1]);
                                assert!(
                                    normal.dist(expected) < 1e-8,
                                    "degree={degree} scale={scale} rational={rational} reverse={reverse} swap={swap} uv={uv:?}: {normal:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn plane_point_and_normal() {
        let s = EvalSurface::Plane {
            origin: Vec3::new(1.0, 2.0, 3.0),
            du: Vec3::X,
            dv: Vec3::Y,
        };
        let (p, n) = s.eval(2.0, 3.0);
        assert!(close(p, Vec3::new(3.0, 5.0, 3.0), 1e-12));
        assert!(close(n, Vec3::Z, 1e-12));
    }

    #[test]
    fn revolved_line_is_a_cylinder() {
        // A vertical line at radius 2 turned about Z.
        let s = EvalSurface::Revolved {
            profile: line(Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 5.0)),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: IDENTITY,
            swap: false,
        };
        for &(u, v) in &[(0.0, 0.0), (0.5, 1.0), (1.0, 4.0), (0.25, 6.0)] {
            let (p, n) = s.eval(u, v);
            assert!(close(p, Vec3::new(2.0 * det::cos(v), 2.0 * det::sin(v), 5.0 * u), 1e-12), "{p:?}");
            // S_u = +Z, S_v = tangential: the normal points inward (−radial) for this profile.
            assert!(close(n, Vec3::new(-det::cos(v), -det::sin(v), 0.0), 1e-12), "{n:?}");
        }
    }

    #[test]
    fn swapped_parameters_reverse_the_normal() {
        let mk = |swap| EvalSurface::Revolved {
            profile: line(Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 5.0)),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: IDENTITY,
            swap,
        };
        let (p0, n0) = mk(false).eval(0.3, 1.1);
        let (p1, n1) = mk(true).eval(1.1, 0.3);
        assert!(close(p0, p1, 1e-12));
        assert!(close(n0, -n1, 1e-12));
    }

    #[test]
    fn mirror_transform_keeps_the_normal_outward() {
        let mirror = [
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ];
        let s = EvalSurface::Revolved {
            profile: line(Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 5.0)),
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: mirror,
            swap: false,
        };
        let (p, n) = s.eval(0.5, 0.0);
        assert!(close(p, Vec3::new(-2.0, 0.0, 2.5), 1e-12));
        // The unmirrored normal at θ = 0 is −X; mirrored it is +X, still pointing to the axis.
        assert!(close(n, Vec3::X, 1e-12), "{n:?}");
    }

    #[test]
    fn rational_quarter_circle_profile_is_exact() {
        // A quarter circle of radius 3 in the XZ plane, turned about Z: a sphere zone.
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let profile = EvalCurve {
            degree: 2,
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            ctrl: vec![
                [3.0, 0.0, 0.0, 1.0],
                [3.0 * w, 0.0, 3.0 * w, w],
                [0.0, 0.0, 3.0, 1.0],
            ],
        };
        let s = EvalSurface::Revolved {
            profile,
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            transform: IDENTITY,
            swap: false,
        };
        for i in 0..=10 {
            for j in 0..=6 {
                let (u, v) = (i as f64 / 10.0, j as f64);
                let (p, n) = s.eval(u, v);
                assert!((p.len() - 3.0).abs() < 1e-12, "{p:?}");
                // S_u × S_v points into this sphere. At the pole (u = 1) the normal comes from
                // a step inside: within ~1e-6 rad, and the same way (a step past the pole would
                // turn it over).
                assert!(
                    n.cross(p).len() < 3e-5 && n.dot(p) < 0.0,
                    "normal {n:?} not inward at {p:?}"
                );
            }
        }
    }

    #[test]
    fn bilinear_nurbs_patch_and_derivatives() {
        // Degree (1, 1) over [0, 2] × [0, 1] with corners lifted: a hyperbolic paraboloid.
        let ctrl = vec![
            [0.0, 0.0, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [2.0, 1.0, 1.0, 1.0],
        ];
        let s = EvalSurface::nurbs(
            [1, 1],
            [vec![0.0, 0.0, 2.0, 2.0], vec![0.0, 0.0, 1.0, 1.0]],
            [2, 2],
            ctrl,
        );
        let Some((p, du, dv)) = s.derivs(1.0, 0.5) else {
            panic!("evaluates")
        };
        assert!(close(p, Vec3::new(1.0, 0.5, 0.25), 1e-12), "{p:?}");
        assert!(close(du, Vec3::new(1.0, 0.0, 0.25), 1e-12), "{du:?}");
        assert!(close(dv, Vec3::new(0.0, 1.0, 0.5), 1e-12), "{dv:?}");
    }

    #[test]
    fn hostile_surfaces_do_not_panic() {
        let bad = [
            EvalSurface::nurbs([9, 1], [vec![0.0; 3], vec![0.0; 3]], [1, 1], vec![]),
            EvalSurface::nurbs(
                [1, 1],
                [vec![0.0, 0.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]],
                [2, 2],
                vec![[0.0; 4]; 4],
            ),
            EvalSurface::Revolved {
                profile: EvalCurve {
                    degree: 0,
                    knots: vec![],
                    ctrl: vec![],
                },
                origin: Vec3::ZERO,
                axis: Vec3::Z,
                transform: IDENTITY,
                swap: false,
            },
        ];
        for s in &bad {
            for &(u, v) in &[(0.5, 0.5), (f64::NAN, 0.0), (1e300, -1e300)] {
                let (p, n) = s.eval(u, v);
                assert!(p.is_finite() && n.is_finite());
            }
        }
    }

    #[test]
    fn span_of_and_nurbs_derivs_match_on_dense_knot_vectors() {
        let linear_span = |knots: &[f64], p: usize, n: usize, t: f64| {
            let mut k = p;
            for i in p..n {
                let (Some(&a), Some(&b)) = (knots.get(i), knots.get(i + 1)) else { continue };
                if a < b {
                    if a <= t {
                        k = i;
                    } else {
                        break;
                    }
                }
            }
            k
        };
        let clamped = |p: usize, n: usize| {
            let mut k = vec![0.0; p + 1];
            let inner = n - p - 1;
            k.extend((1..=inner).map(|i| i as f64 / (inner + 1) as f64));
            k.extend(vec![1.0; p + 1]);
            k
        };
        let (nu, nv) = (361, 12);
        let ku = clamped(3, nu);
        let kv = clamped(3, nv);
        for &t in &[-1.0, 0.0, 1e-6, 0.123, 0.5, 0.75, 1.0 - 1e-9, 1.0, 2.0, f64::NAN, f64::NEG_INFINITY, f64::INFINITY] {
            assert_eq!(span_of(&ku, 3, nu, t), linear_span(&ku, 3, nu, t), "t = {t}");
        }
        for &knots in &[
            &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0][..],
            &[0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0][..],
            &[0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0][..],
        ] {
            for &t in &[-1.0, 0.0, 0.5, 1.0, 1.5, 2.0, 3.0] {
                assert_eq!(span_of(knots, 2, 5, t), linear_span(knots, 2, 5, t), "{knots:?} at {t}");
            }
        }
        let mut ctrl = Vec::with_capacity(nu * nv);
        for j in 0..nv {
            let s = j as f64 / (nv - 1) as f64;
            for i in 0..nu {
                let t = std::f64::consts::TAU * (i as f64 / (nu - 1) as f64);
                let r = 10.0 + 0.4 * det::sin(24.0 * t + 0.6 * s) + 0.3 * det::sin(3.0 * t + 0.2 * s);
                ctrl.push([r * det::cos(t), r * det::sin(t), 30.0 * s, 1.0]);
            }
        }
        let surf = EvalSurface::nurbs([3, 3], [ku, kv], [nu, nv], ctrl);
        for i in 0..10 {
            let u = (i as f64 + 0.37) / 10.0;
            for j in 0..4 {
                let v = (j as f64 + 0.29) / 4.0;
                let (p, du, dv) = surf.derivs(u, v).unwrap();
                let d = surf.partials(u, v).unwrap();
                assert!(close(p, d[0][0], 1e-12), "p at ({u}, {v})");
                assert!(close(du, d[1][0], 1e-11), "du at ({u}, {v})");
                assert!(close(dv, d[0][1], 1e-11), "dv at ({u}, {v})");
            }
        }
    }

    #[test]
    fn nurbs_derivs_extreme_homogeneous_controls_stay_finite() {
        // Degree (2, 2) flat unit square scaled homogeneously by M = 1e308:
        // at (u, v) = (0.05, 0.5), N'_0(u) = -1.9 so `nu1 * M` overflows f64::MAX (~1.797e308),
        // whereas per-term `(nu1 * nv0) * M` stays finite because max(nv0) = 0.5.
        let m = 1e308;
        let knots = [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]];
        let mut ctrl = Vec::with_capacity(9);
        for j in 0..3u8 {
            let y = 0.5 * f64::from(j);
            for i in 0..3u8 {
                let x = 0.5 * f64::from(i);
                ctrl.push([x * m, y * m, 0.0, m]);
            }
        }
        let surf = EvalSurface::nurbs([2, 2], knots, [3, 3], ctrl);
        let (p, du, dv) = surf.derivs(0.05, 0.5).expect("extreme homogeneous controls stay finite");
        assert!(p.is_finite() && du.is_finite() && dv.is_finite(), "p={p:?} du={du:?} dv={dv:?}");
        assert!(close(p, Vec3::new(0.05, 0.5, 0.0), 1e-12), "{p:?}");
        assert!(close(du, Vec3::new(1.0, 0.0, 0.0), 1e-12), "{du:?}");
        assert!(close(dv, Vec3::new(0.0, 1.0, 0.0), 1e-12), "{dv:?}");
    }
}
