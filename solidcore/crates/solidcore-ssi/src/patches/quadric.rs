//! Closed forms for pairs of quadrics: where both patches lie on surfaces of a
//! pair solved here, the surfaces' intersection is computed exactly, as a
//! conic, then clipped to the patches' domains. Nothing is traced or
//! subdivided.
//!
//! A plane and a sphere meet in the circle about the foot of the sphere's
//! center, of radius r = √((R − |d|)(R + |d|)) for the center's distance d from
//! the plane. Where R and |d| are close their difference is exact (Sterbenz),
//! so a loop of radius 1e-7 on a unit sphere cut 5e-15 below its pole keeps
//! its radius to rounding, where the field path's g = `f_S`(P), whose minimum is
//! −1e-14 of a field of size 1, reads as rounding there and gives a point
//! (ssi-corpus c7_tiny_loop_sphere_1e-7). d is a compensated dot product, so a
//! tilted plane cuts as exactly.
//!
//! A plane and a B-spline patch whose exact implicit form has degree 2
//! (`algebraic`; fitted here when the patch is of degree 2 at most) meet in the
//! conic of the form restricted to the plane. Where that conic's quadratic part
//! is definite it is an ellipse about its center, and its size comes from the
//! form's value there, one evaluation told from the rounding by the form's own
//! bound: a paraboloid cut 1e-14 above its apex keeps its loop of radius 1e-7
//! (ssi-corpus c7_tiny_loop_parab_1e-7). Other conics are left to the field path.
//!
//! Points of a curve are placed on each patch by inversion (`invert::Side`),
//! and each patch's domain clips it by parameters, never by distance.

use std::f64::consts::{PI, TAU};

use crate::patches::algebraic::{Algebraic, Fitter};
use crate::patches::field::{casteljau, restrict1_into, split1, Bern, Field};
use crate::patches::geom3::{Frame, V3 as Exact3};
use crate::patches::intersect::{Arc, Curve, CurveKind, CurvePoint, Param};
use crate::patches::invert::{certify_surface_pair_slice_4d, exact_hom_eq, two_prod_exact, Side};
use crate::patches::patch::Patch;
use crate::patches::piece::{
    add, add_dn, add_up, cross, curve_at, curve_deriv_bounds_with_err, curve_hom_cartesian_err,
    div_dn, div_up, dot, mul_dn, mul_up, norm, scale, sub, sub_dn, sub_up, HIvl, Piece, H, V3,
};
use crate::patches::surface3::Surf;
use crate::patches::trace2d::certified_1d_roots;
use crate::patches::Error;
use solidcore::math::det;

/// What the closed forms take from the run.
pub(crate) struct Settings {
    /// The gap below which surfaces apart still touch.
    pub contact: f64,
    pub max_step: f64,
    pub max_turn: f64,
}

/// What a pair comes to.
#[derive(Default)]
pub(crate) struct Closed {
    /// Arcs a patch's boundary cut, oriented along nA × nB, to be joined with
    /// the other pairs' arcs.
    pub arcs: Vec<Arc>,
    /// Closed curves wholly inside both patches, finished: a loop smaller than
    /// the link would not survive joining (all its points within the link of
    /// its first, it reads as a curve of no length).
    pub loops: Vec<Curve>,
    /// Points where the surfaces touch.
    pub touches: Vec<CurvePoint>,
}

/// Parameter margin still inside a domain, as the field path counts it.
const INSIDE: f64 = -1e-12;

/// The closed form for patches a and b, with their implicit forms `fa` and
/// `fb`, when their surfaces are a pair solved here; None otherwise. `pa` and
/// `pb` are their Bézier pieces.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pair(
    a: &Patch,
    ia: usize,
    fa: Option<Field>,
    pa: &[Piece],
    hom_a: Option<(&[H], &[HIvl])>,
    b: &Patch,
    ib: usize,
    fb: Option<Field>,
    pb: &[Piece],
    hom_b: Option<(&[H], &[HIvl])>,
    settings: &Settings,
) -> Result<Option<Closed>, Error> {
    let meet = match (&a.analytic, &b.analytic) {
        (Some(Surf::Plane { f }), Some(Surf::Sphere { f: s, r }))
        | (Some(Surf::Sphere { f: s, r }), Some(Surf::Plane { f })) => {
            Some(plane_sphere(f, s.o, *r, settings.contact))
        }
        (Some(Surf::Plane { f }), None) => match quadric_form(b, ib, fb) {
            Some(form) => plane_quadric(f, &form, settings.contact),
            None => return Ok(None),
        },
        (None, Some(Surf::Plane { f })) => match quadric_form(a, ia, fa) {
            Some(form) => plane_quadric(f, &form, settings.contact),
            None => return Ok(None),
        },
        _ => return Ok(None),
    };
    let Some(meet) = meet else {
        return Ok(None);
    };
    let sides = [
        Side::with_hom_pieces(a, ia, pa.to_vec(), hom_a)?,
        Side::with_hom_pieces(b, ib, pb.to_vec(), hom_b)?,
    ];
    let mut closed = Closed::default();
    match meet {
        Meet::Apart => {}
        Meet::Touch(p) => closed.touches.extend(touch(&sides, p)),
        Meet::Ellipse(c) => {
            if !clip(&c, &sides, settings, &mut closed) {
                return Ok(None);
            }
        }
    }
    Ok(Some(closed))
}

/// The patch's implicit form of degree 2: the one it has, or fitted when the
/// patch is of degree 2 at most and curved (a plane's form is of degree 1).
fn quadric_form(patch: &Patch, index: usize, field: Option<Field>) -> Option<Algebraic> {
    match field {
        Some(Field::Algebraic(form)) => (form.degree == 2).then(|| form.clone()),
        Some(Field::Analytic(_) | Field::Local(..)) => None,
        None => {
            if patch.u_degree.max(patch.v_degree) != 2 {
                return None;
            }
            let mut fitter = Fitter::new(patch, index)?;
            (0..2)
                .find_map(|_| if fitter.open() { fitter.next() } else { None })
                .filter(|form| form.degree == 2)
        }
    }
}

/// How two surfaces meet.
enum Meet {
    Apart,
    Touch(V3),
    Ellipse(Ellipse),
}

/// center + r1 cos t e1 + r2 sin t e2, for unit, orthogonal e1 and e2.
struct Ellipse {
    center: V3,
    e1: V3,
    e2: V3,
    r1: f64,
    r2: f64,
}

/// Exact IEEE-754 outward bounds on `2π`: `TAU_DN < 2π < TAU_UP`.
const TAU_DN: f64 = f64::from_bits(0x4019_21fb_5444_2d18);
const TAU_UP: f64 = f64::from_bits(0x4019_21fb_5444_2d19);

/// 106-bit split of `π/2 = PI_HALF_HI + PI_HALF_LO + rem` with `|rem| < 2^-105`.
const PI_HALF_HI: f64 = f64::from_bits(0x3ff9_21fb_5444_2d18);
const PI_HALF_LO: f64 = f64::from_bits(0x3c91_a626_3314_5c07);
const PI_HALF_REM_ERR: f64 = f64::from_bits(0x3960_0000_0000_0000);

/// `2^-969`: smallest normal magnitude where `a.mul_add(b, -a * b)` is guaranteed
/// representable without subnormal underflow (`|h| >= 2^-969 => lowest product bit >= 2^-1074`).
const TWO_PROD_SAFE_MIN: f64 = f64::from_bits(0x0360_0000_0000_0000);

/// Self-contained, mathematically proved, bit-exact directed interval enclosure of
/// `(sin(t), cos(t))` for `|t| <= 64.0` using 106-bit quadrant reduction and alternating
/// degree-17/18 Taylor series with directed remainder bounds (`r^19/19!` and `r^18/18!`).
/// Makes zero assumptions about platform `libm` ULP accuracy.
fn sin_cos_ivl(t: f64) -> Option<((f64, f64), (f64, f64))> {
    if !(t.is_finite() && t.abs() <= 64.0) {
        return None;
    }
    if t == 0.0 {
        return Some(((0.0, 0.0), (1.0, 1.0)));
    }
    let ivl_mul = |a: (f64, f64), b: (f64, f64)| -> (f64, f64) {
        (
            mul_dn(a.0, b.0)
                .min(mul_dn(a.0, b.1))
                .min(mul_dn(a.1, b.0))
                .min(mul_dn(a.1, b.1)),
            mul_up(a.0, b.0)
                .max(mul_up(a.0, b.1))
                .max(mul_up(a.1, b.0))
                .max(mul_up(a.1, b.1)),
        )
    };
    let ivl_div_pos = |a: (f64, f64), d: f64| -> (f64, f64) { (div_dn(a.0, d), div_up(a.1, d)) };
    let ivl_sub =
        |a: (f64, f64), b: (f64, f64)| -> (f64, f64) { (sub_dn(a.0, b.1), sub_up(a.1, b.0)) };

    let k = (t / PI_HALF_HI).round() as i64;
    let kf = k as f64;
    let (p_hi, p_lo) = two_prod_exact(kf, PI_HALF_HI)?;
    let (q_hi, q_lo) = two_prod_exact(kf, PI_HALF_LO)?;
    let err_k = mul_up(kf.abs(), PI_HALF_REM_ERR);
    let (d0, e0) = two_sum(t, -p_hi);
    let r0 = if e0 == 0.0 {
        (d0, d0)
    } else {
        (add_dn(d0, e0), add_up(d0, e0))
    };
    let r1 = if p_lo == 0.0 {
        r0
    } else {
        (sub_dn(r0.0, p_lo), sub_up(r0.1, p_lo))
    };
    let r2_red = if q_hi == 0.0 {
        r1
    } else {
        (sub_dn(r1.0, q_hi), sub_up(r1.1, q_hi))
    };
    let r3_red = if q_lo == 0.0 {
        r2_red
    } else {
        (sub_dn(r2_red.0, q_lo), sub_up(r2_red.1, q_lo))
    };
    let r = if err_k == 0.0 {
        r3_red
    } else {
        (sub_dn(r3_red.0, err_k), add_up(r3_red.1, err_k))
    };
    let r_abs = r.0.abs().max(r.1.abs());
    if !(r_abs.is_finite() && r_abs <= 0.8) {
        return None;
    }
    let r2 = if r.0 >= 0.0 {
        (mul_dn(r.0, r.0), mul_up(r.1, r.1))
    } else if r.1 <= 0.0 {
        (mul_dn(r.1, r.1), mul_up(r.0, r.0))
    } else {
        (0.0, mul_up(r_abs, r_abs))
    };

    let (c_ivl, s_ivl) = if r_abs <= 1e-3 {
        // Strictly alternating Taylor bounds for |r| <= 1e-3:
        // 1 - r^2/2 <= cos(r) <= 1 - r^2/2 + r^4/24, |sin(r) - r| <= |r|^3/6.
        let r2_hi = r2.1;
        let c_lo = if r2_hi == 0.0 {
            1.0
        } else {
            sub_dn(1.0, div_up(r2_hi, 2.0))
        };
        let c_base_hi = if r2.0 == 0.0 {
            1.0
        } else {
            sub_up(1.0, div_dn(r2.0, 2.0))
        };
        let c_hi = add_up(c_base_hi, div_up(mul_up(r2_hi, r2_hi), 24.0)).min(1.0);
        let s_rem = div_up(mul_up(r2_hi, r_abs), 6.0);
        let s_lo = sub_dn(r.0, s_rem).max(-1.0);
        let s_hi = add_up(r.1, s_rem).min(1.0);
        ((c_lo.max(-1.0), c_hi), (s_lo, s_hi))
    } else {
        // cos(r) = Σ_{m=0}^8 (-1)^m r^{2m}/(2m)! + R_18, |R_18| <= r_abs^18 / 18!
        let mut cos_r = (1.0, 1.0);
        for d in [240.0_f64, 182.0, 132.0, 90.0, 56.0, 30.0, 12.0, 2.0] {
            cos_r = ivl_sub((1.0, 1.0), ivl_mul(ivl_div_pos(r2, d), cos_r));
        }
        // sin(r) = r * Σ_{m=0}^8 (-1)^m r^{2m}/(2m+1)! + R_19, |R_19| <= r_abs^19 / 19!
        let mut sin_r = (1.0, 1.0);
        for d in [272.0_f64, 210.0, 156.0, 110.0, 72.0, 42.0, 20.0, 6.0] {
            sin_r = ivl_sub((1.0, 1.0), ivl_mul(ivl_div_pos(r2, d), sin_r));
        }
        sin_r = ivl_mul(r, sin_r);

        let r2_hi = mul_up(r_abs, r_abs);
        let r4_hi = mul_up(r2_hi, r2_hi);
        let r8_hi = mul_up(r4_hi, r4_hi);
        let r16_hi = mul_up(r8_hi, r8_hi);
        let r18_hi = mul_up(r16_hi, r2_hi);
        let r19_hi = mul_up(r18_hi, r_abs);
        // Both 18! and 19! are bit-exact in IEEE-754 `f64` (divisible by 2^16).
        let rem_cos = div_up(r18_hi, 6_402_373_705_728_000.0);
        let rem_sin = div_up(r19_hi, 121_645_100_408_832_000.0);
        (
            (
                sub_dn(cos_r.0, rem_cos).max(-1.0),
                add_up(cos_r.1, rem_cos).min(1.0),
            ),
            (
                sub_dn(sin_r.0, rem_sin).max(-1.0),
                add_up(sin_r.1, rem_sin).min(1.0),
            ),
        )
    };
    let neg = |a: (f64, f64)| (-a.1, -a.0);
    let out = match k.rem_euclid(4) {
        0 => (s_ivl, c_ivl),
        1 => (c_ivl, neg(s_ivl)),
        2 => (neg(s_ivl), neg(c_ivl)),
        _ => (neg(c_ivl), s_ivl),
    };
    (out.0 .0.is_finite() && out.0 .1.is_finite() && out.1 .0.is_finite() && out.1 .1.is_finite())
        .then_some(out)
}

impl Ellipse {
    fn at(&self, t: f64) -> V3 {
        let (s, c) = det::sin_cos(t);
        add(
            self.center,
            add(scale(self.e1, self.r1 * c), scale(self.e2, self.r2 * s)),
        )
    }

    fn tangent(&self, t: f64) -> V3 {
        let (s, c) = if t == 0.0 {
            (0.0, 1.0)
        } else {
            det::sin_cos(t)
        };
        add(scale(self.e1, -self.r1 * s), scale(self.e2, self.r2 * c))
    }

    /// Evaluates `self.at(t)` together with a mathematically proved outward `L∞` upper
    /// bound on its evaluation error using `sin_cos_ivl` in bit-exact directed arithmetic
    /// (zero assumptions on platform `libm`).
    fn at_with_err(&self, t: f64) -> (V3, f64) {
        let p = self.at(t);
        let Some((s_ivl, c_ivl)) = sin_cos_ivl(t) else {
            return (p, f64::INFINITY);
        };
        let scale_ivl = |k: f64, (lo, hi): (f64, f64)| -> (f64, f64) {
            if k == 0.0 {
                (0.0, 0.0)
            } else if k == 1.0 {
                (lo, hi)
            } else if k == -1.0 {
                (-hi, -lo)
            } else if k > 0.0 {
                (mul_dn(k, lo), mul_up(k, hi))
            } else {
                (mul_dn(k, hi), mul_up(k, lo))
            }
        };
        let add_ivl_tight = |a: (f64, f64), b: (f64, f64)| -> (f64, f64) {
            if a == (0.0, 0.0) {
                b
            } else if b == (0.0, 0.0) {
                a
            } else {
                (add_dn(a.0, b.0), add_up(a.1, b.1))
            }
        };
        let r1_c = scale_ivl(self.r1, c_ivl);
        let r2_s = scale_ivl(self.r2, s_ivl);
        let mut err = 0.0_f64;
        for k in 0..3 {
            let Some(&ck) = self.center.get(k) else {
                return (p, f64::INFINITY);
            };
            let Some(&e1k) = self.e1.get(k) else {
                return (p, f64::INFINITY);
            };
            let Some(&e2k) = self.e2.get(k) else {
                return (p, f64::INFINITY);
            };
            let Some(&pk) = p.get(k) else {
                return (p, f64::INFINITY);
            };
            let t1 = scale_ivl(e1k, r1_c);
            let t2 = scale_ivl(e2k, r2_s);
            let sum12 = add_ivl_tight(t1, t2);
            let iv = add_ivl_tight((ck, ck), sum12);
            let hi_d = if iv.1 <= pk { 0.0 } else { sub_up(iv.1, pk) };
            let lo_d = if pk <= iv.0 { 0.0 } else { sub_up(pk, iv.0) };
            err = err.max(hi_d.max(lo_d));
        }
        (p, err)
    }
}

/// A plane and the sphere of radius r about `center`. Apart by less than
/// `contact`, or crossing by less than the rounding of d, they touch.
fn plane_sphere(plane: &Frame, center: Exact3, r: f64, contact: f64) -> Meet {
    let z = plane.z;
    // c − o split exactly into a difference and its error, both dotted with
    // the normal: d to the rounding of its last operation.
    let parts = [
        two_sum(center.x, -plane.o.x),
        two_sum(center.y, -plane.o.y),
        two_sum(center.z, -plane.o.z),
    ];
    let d = dot2(
        &[
            parts[0].0, parts[1].0, parts[2].0, parts[0].1, parts[1].1, parts[2].1,
        ],
        &[z.x, z.y, z.z, z.x, z.y, z.z],
    );
    let gap = r - d.abs();
    let band = 4.0 * f64::EPSILON * r.max(d.abs());
    if gap < -contact.max(band) {
        return Meet::Apart;
    }
    let foot = center - z * d;
    if gap <= band {
        // Halfway between the plane's point and the sphere's.
        let sphere = center - z * (r * d.signum());
        return Meet::Touch(arr((foot + sphere) * 0.5));
    }
    let radius = (gap * (r + d.abs())).sqrt();
    Meet::Ellipse(Ellipse {
        center: arr(foot),
        e1: arr(plane.x),
        e2: arr(plane.y()),
        r1: radius,
        r2: radius,
    })
}

/// A plane and a form of degree 2, when the form restricted to the plane is
/// definite (an ellipse, a point, or nothing); None for other conics.
///
/// On the plane o + s e1 + t e2 the form is [s t] K [s t]^T + 2 k · (s, t) +
/// q0. Its center (s, t) = −K⁻¹ k is a critical point, so an error there moves
/// the value only to second order, and the value is the form's own at that
/// point: its rounding (16 ulps of its terms' size, for ten terms of degree 2
/// at most) and its error on the patch (`Algebraic::residual`) bound it.
fn plane_quadric(plane: &Frame, form: &Algebraic, contact: f64) -> Option<Meet> {
    let q = form.quadric()?;
    let o = arr(plane.o);
    let (e1, e2) = (arr(plane.x), arr(plane.y()));
    let local = |v: V3| scale(v, 1.0 / q.length);
    let (p0, a, b) = (local(sub(o, q.center)), local(e1), local(e2));
    let mv = |v: V3| q.m.map(|row| dot(row, v));
    let (ma, mb) = (mv(a), mv(b));
    let lin = add(mv(p0), q.w);
    let mut k = [[dot(a, ma), dot(a, mb)], [dot(b, ma), dot(b, mb)]];
    let mut l = [dot(a, lin), dot(b, lin)];
    let det = k[0][0] * k[1][1] - k[0][1] * k[1][0];
    let size = k[0][0].abs().max(k[1][1].abs()).max(k[0][1].abs());
    if !(det > 1e-12 * size * size) {
        return None;
    }
    // K positive definite from here on, the form's sign with it.
    let sign = k[0][0].signum();
    for row in &mut k {
        row[0] *= sign;
        row[1] *= sign;
    }
    l = [l[0] * sign, l[1] * sign];
    let s = -(k[1][1] * l[0] - k[0][1] * l[1]) / det;
    let t = -(k[0][0] * l[1] - k[1][0] * l[0]) / det;
    let center = add(o, add(scale(e1, s), scale(e2, t)));
    let (f, grad, terms) = form.value(center);
    let value = sign * f;
    let band = (16.0 * f64::EPSILON + form.residual) * terms;
    if value > band {
        // Apart, unless by less than `contact` (to first order, the gap is
        // the value over the gradient, normal to the plane at the center).
        let g = norm(grad);
        return Some(if g > 0.0 && value / g <= contact {
            Meet::Touch(center)
        } else {
            Meet::Apart
        });
    }
    if value >= -band {
        let foot = form.foot(center);
        return Some(Meet::Touch(scale(add(center, foot), 0.5)));
    }
    // The axes: K's eigenvectors, at √(−value / λ) along each.
    let half = 0.5 * (k[0][0] - k[1][1]);
    let root = (half * half + k[0][1] * k[1][0]).sqrt();
    let mean = 0.5 * (k[0][0] + k[1][1]);
    // The smaller as det / λ1, which mean − root would cancel.
    let l1 = mean + root;
    let l2 = det / l1;
    let angle = 0.5 * det::atan2(2.0 * k[0][1], k[0][0] - k[1][1]);
    let (sn, cs) = det::sin_cos(angle);
    Some(Meet::Ellipse(Ellipse {
        center,
        e1: add(scale(e1, cs), scale(e2, sn)),
        e2: add(scale(e1, -sn), scale(e2, cs)),
        r1: (-value / l1).sqrt(),
        r2: (-value / l2).sqrt(),
    }))
}

fn arr(v: Exact3) -> V3 {
    [v.x, v.y, v.z]
}

/// a + b and its rounding error (Knuth's two-sum).
fn two_sum(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
}

/// Σ `x_i` `y_i` as if in twice the precision, rounded once (Ogita, Rump and
/// Oishi's Dot2, with fused products), plus a rigorous upper bound on the
/// rounding error (`0.0` ONLY when every product is above the `2^-969` FMA
/// underflow-free threshold and every FMA/TwoSum residual is exact zero).
fn dot2_with_err(x: &[f64], y: &[f64]) -> (f64, f64) {
    let (mut p, mut s) = (0.0_f64, 0.0_f64);
    let mut abs_sum = 0.0_f64;
    let mut underflow_err = 0.0_f64;
    let mut exact = true;
    for (&a, &b) in x.iter().zip(y) {
        let h = a * b;
        let r = a.mul_add(b, -h);
        let (q, e) = two_sum(p, h);
        let prod_underflow_risk = a != 0.0 && b != 0.0 && h.abs() < TWO_PROD_SAFE_MIN;
        if prod_underflow_risk {
            exact = false;
            underflow_err = add_up(underflow_err, TWO_PROD_SAFE_MIN);
        }
        if r != 0.0 || e != 0.0 || !h.is_finite() || !q.is_finite() {
            exact = false;
        }
        p = q;
        s += e + r;
        abs_sum = add_up(abs_sum, h.abs());
    }
    let val = p + s;
    let err = if exact && s == 0.0 && val.is_finite() {
        0.0
    } else {
        let term_round = add_up(
            mul_up(2.0 * f64::EPSILON, val.abs()),
            mul_up(
                mul_up(8.0 * (x.len() as f64), f64::EPSILON * f64::EPSILON),
                abs_sum,
            ),
        );
        add_up(term_round, underflow_err).max(f64::MIN_POSITIVE)
    };
    (val, err)
}

/// Σ `x_i` `y_i` as if in twice the precision, rounded once (Ogita, Rump and
/// Oishi's Dot2, with fused products).
fn dot2(x: &[f64], y: &[f64]) -> f64 {
    dot2_with_err(x, y).0
}

/// Exact three-valued open-interval domain classification for `quadric::clip`:
/// never turns an uncertain or negative margin into `Inside`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarginClass {
    Inside,
    Outside,
    Unresolved,
}

/// Classifies an open-gap angle `t` on ellipse `c` against both patch domains:
/// - `Outside` if either side proves `m < -err` via `Side::conditional_margin_err_with_tol`
///   or proves strict 3D separation via `Side::point_strictly_outside`.
/// - `Inside` ONLY if BOTH sides prove `m > err` (or are closed) AND the true 4×4
///   Brouwer/Krawczyk intersection proof `certify_surface_pair_slice_4d` proves there
///   rigorously exists an exact real 3D hit `P_0(u0*, v0*) == P_1(u1*, v1*)` on the
///   normal slice `T · (P_0 - c(t)) == 0`, strictly inside both concrete Bézier domains
///   and within the ellipse's branch neighborhood (never relying on separate ball proximity).
/// - `Unresolved` otherwise.
fn classify_open(sides: &[Side; 2], c: &Ellipse, t: f64, gap_chord: Option<f64>) -> MarginClass {
    let (p, p_err) = c.at_with_err(t);
    if !(p.iter().all(|x| x.is_finite()) && p_err.is_finite() && p_err >= 0.0) {
        return MarginClass::Unresolved;
    }
    let tang_raw = c.tangent(t);
    let tang_len = norm(tang_raw);
    if !(tang_len > f64::MIN_POSITIVE && tang_len.is_finite()) {
        return MarginClass::Unresolved;
    }
    let tangent = scale(tang_raw, 1.0 / tang_len);
    let mut all_inside = true;
    let mut placed_uv = [(0.0_f64, 0.0_f64); 2];
    let mut tols = [0.0_f64; 2];
    for ((side, uv_slot), tol_slot) in sides.iter().zip(&mut placed_uv).zip(&mut tols) {
        let is_exact_plane = matches!(side.analytic, Some(Surf::Plane { .. }));
        let tol = if is_exact_plane {
            p_err
        } else {
            add_up(p_err, mul_up(64.0 * f64::EPSILON, side.size))
        };
        *tol_slot = tol;
        let can_cert_outside = side.analytic.is_some();
        let Some(q) = side.place(p, None) else {
            if can_cert_outside && side.point_strictly_outside(p, tol, None) {
                return MarginClass::Outside;
            }
            return MarginClass::Unresolved;
        };
        *uv_slot = q;
        let Some(m) = side.open_margin(q) else {
            continue;
        };
        let err_opt = side.conditional_margin_err_with_tol(p, q, tol);
        if let Some(err) = err_opt {
            if m < -err {
                return MarginClass::Outside;
            }
            if !(m > err) {
                all_inside = false;
            }
        } else if can_cert_outside
            && (m < 0.0 || norm(sub(side.at(q.0, q.1).0, p)) > tol)
            && side.point_strictly_outside(p, tol, None)
        {
            return MarginClass::Outside;
        } else if side.on_collapsed_edge(q) {
            all_inside = false;
        } else {
            return MarginClass::Unresolved;
        }
    }
    if !all_inside {
        return MarginClass::Unresolved;
    }
    let r_min = c.r1.min(c.r2);
    let max_size = sides[0].size.max(sides[1].size).max(1.0);
    let geom_cap = match gap_chord {
        Some(gc) => mul_dn(0.25, r_min).min(mul_dn(0.25, gc)),
        None => mul_dn(0.25, r_min),
    };
    let branch_tol = if sides.iter().all(|s| s.analytic.is_some()) {
        add_up(tols[0].max(tols[1]), mul_up(256.0 * f64::EPSILON, max_size)).min(geom_cap)
    } else {
        // Fitted algebraic quadrics (e.g. a paraboloid `z = x^2 + y^2` cut `1e-14`
        // above its apex) carry `~1e-15` implicit-form residual that shifts the
        // fitted ellipse radius by `~residual / slope` while the certified 4×4 exact
        // hit `P_0 == P_1` still lies strictly inside both patch domains and well
        // within `0.25 * min(r_min, gap_chord)` of `c(t)`.
        geom_cap
    };
    if certify_surface_pair_slice_4d(sides, placed_uv[0], placed_uv[1], p, tangent, branch_tol) {
        MarginClass::Inside
    } else {
        MarginClass::Unresolved
    }
}

/// Places `p` on both patches under the exact open-domain policy (`open_margin >= 0.0`,
/// matching `classify_open`'s `0.0` boundary threshold; parameters past a proved collapsed
/// pole edge that name the pole are clamped onto it, while ordinary boundary edges are
/// never proximity-snapped). Closed periodic seams impose no open boundary restriction.
fn place_open_inside(
    sides: &[Side; 2],
    p: V3,
    hints: [Option<(f64, f64)>; 2],
) -> Option<[(f64, f64); 2]> {
    let mut uv = [(0.0, 0.0); 2];
    for ((side, hint), slot) in sides.iter().zip(hints).zip(&mut uv) {
        let mut q = side.place(p, hint)?;
        if let Some(m) = side.open_margin(q) {
            if m < 0.0 {
                let c = side.clamped(p, q)?;
                if side.open_margin(c).is_some_and(|mc| mc < 0.0) {
                    return None;
                }
                q = c;
            }
        }
        *slot = q;
    }
    Some(uv)
}

/// p's parameters on both patches, and the smaller of their margins inside the
/// domains. Used only for isolated single-point contacts (`touch`).
fn place(
    sides: &[Side; 2],
    p: V3,
    hints: [Option<(f64, f64)>; 2],
) -> Option<([(f64, f64); 2], f64)> {
    let mut uv = [(0.0, 0.0); 2];
    let mut margin = f64::INFINITY;
    for ((side, hint), slot) in sides.iter().zip(hints).zip(&mut uv) {
        let mut q = side.place(p, hint)?;
        let mut m = side.margin(q, 0.0);
        if m < 0.0 {
            if let Some(c) = side.clamped(p, q) {
                (q, m) = (c, 0.0);
            }
        }
        *slot = q;
        margin = margin.min(m);
    }
    Some((uv, margin))
}

fn point(sides: &[Side; 2], p: V3, uv: [(f64, f64); 2]) -> CurvePoint {
    let param = |side: &Side, (u, v): (f64, f64)| Param {
        patch: side.index,
        u,
        v,
    };
    let [side_a, side_b] = sides;
    let [uv_a, uv_b] = uv;
    CurvePoint {
        p,
        a: param(side_a, uv_a),
        b: param(side_b, uv_b),
    }
}

fn hints(q: &CurvePoint) -> [Option<(f64, f64)>; 2] {
    [Some((q.a.u, q.a.v)), Some((q.b.u, q.b.v))]
}

/// The touch point, when it is on both patches.
fn touch(sides: &[Side; 2], p: V3) -> Option<CurvePoint> {
    let (uv, margin) = place(sides, p, [None, None])?;
    (margin >= INSIDE).then(|| point(sides, p, uv))
}

fn wrap_angle(t: f64) -> f64 {
    let w = t.rem_euclid(TAU);
    if !w.is_finite() || w >= TAU {
        0.0
    } else {
        w
    }
}

/// Certified circular uncertainty bracket `[lo, hi]` (mod `TAU`) for a boundary
/// event on an ellipse, tagged with its originating boundary carrier ID so
/// overlapping brackets from the same carrier (or ambiguous multi-carrier clusters)
/// are never collapsed into a single point event.
#[derive(Clone, Copy, Debug)]
struct AngleEvent {
    lo: f64,
    hi: f64,
    carrier: usize,
    exact: bool,
}

impl AngleEvent {
    fn around(angle: f64, rad: f64, carrier: usize, exact: bool) -> Option<Self> {
        if !(angle.is_finite() && rad.is_finite() && (0.0..0.25 * PI).contains(&rad)) {
            return None;
        }
        let lo = wrap_angle(angle - rad);
        let width = (2.0 * rad) * (1.0 + 4.0 * f64::EPSILON);
        Some(AngleEvent {
            lo,
            hi: lo + width,
            carrier,
            exact,
        })
    }

    fn contains_angle(&self, angle: f64, pad: f64) -> bool {
        let a = wrap_angle(angle);
        (a >= self.lo - pad && a <= self.hi + pad)
            || (a + TAU >= self.lo - pad && a + TAU <= self.hi + pad)
    }
}

/// All angles `t` in `[0, TAU)` where the ellipse meets the plane `(origin, normal)`,
/// scaling `(A, B, C)` first and solving `A cos t + B sin t = C` with compensated
/// arithmetic, rigorous discriminant sign bounds, and outward angle uncertainty
/// brackets. Returns `None` (`Unresolved`) when the discriminant enclosure straddles
/// zero with nonzero rounding error or angle error cannot be certified.
fn ellipse_plane_events(
    c: &Ellipse,
    origin: V3,
    normal: V3,
    carrier: usize,
    events: &mut Vec<AngleEvent>,
) -> Option<()> {
    let (de1, ee1) = dot2_with_err(&normal, &c.e1);
    let (de2, ee2) = dot2_with_err(&normal, &c.e2);
    let a = c.r1 * de1;
    let b = c.r2 * de2;
    let err_a = c.r1 * ee1
        + if de1 == 0.0 {
            0.0
        } else {
            f64::EPSILON * a.abs()
        };
    let err_b = c.r2 * ee2
        + if de2 == 0.0 {
            0.0
        } else {
            f64::EPSILON * b.abs()
        };
    let parts = [
        two_sum(c.center[0], -origin[0]),
        two_sum(c.center[1], -origin[1]),
        two_sum(c.center[2], -origin[2]),
    ];
    let (d_center, err_rhs) = dot2_with_err(
        &[
            parts[0].0, parts[1].0, parts[2].0, parts[0].1, parts[1].1, parts[2].1,
        ],
        &[
            normal[0], normal[1], normal[2], normal[0], normal[1], normal[2],
        ],
    );
    let rhs = -d_center;
    let scale = a.abs().max(b.abs()).max(rhs.abs());
    if !(scale > 0.0) {
        // Ellipse lies identically in the carrier plane (`0 cos t + 0 sin t = 0`):
        // return `None` so `clip` falls back to the plane's finite edge segments.
        return None;
    }
    let inv = 1.0 / scale;
    let (sa, sb, sc) = (a * inv, b * inv, rhs * inv);
    let (esa, esb, esc) = (
        err_a * inv
            + if sa == 0.0 {
                0.0
            } else {
                f64::EPSILON * sa.abs()
            },
        err_b * inv
            + if sb == 0.0 {
                0.0
            } else {
                f64::EPSILON * sb.abs()
            },
        err_rhs * inv
            + if sc == 0.0 {
                0.0
            } else {
                f64::EPSILON * sc.abs()
            },
    );
    let r = det::hypot(sa, sb);
    let err_r = esa + esb + f64::EPSILON * r;
    if r <= err_r {
        // Plane parallel to the ellipse's plane: constant nonzero or identically zero.
        if sc.abs() <= esc {
            return None;
        }
        return Some(());
    }
    let phi = det::atan2(sb, sa);
    let (disc, err_dot) = dot2_with_err(&[sa, sb, -sc], &[sa, sb, sc]);
    // Outward error bound on `sa^2 + sb^2 - sc^2` from operand errors + Dot2 rounding.
    let err_disc = err_dot
        + (2.0 * sa.abs() + esa) * esa
        + (2.0 * sb.abs() + esb) * esb
        + (2.0 * sc.abs() + esc) * esc;
    if disc < -err_disc {
        return Some(());
    }
    if disc > err_disc {
        let s = disc.sqrt();
        let r_lo = (r - err_r).max(0.0);
        let s_lo = (disc - err_disc).max(0.0).sqrt();
        if !(r_lo > 0.0 && s_lo > 0.0) {
            return None;
        }
        let err_phi = (esa + esb) / r_lo + 4.0 * f64::EPSILON;
        let err_s = err_disc / (2.0 * s_lo) + 4.0 * f64::EPSILON * s;
        let err_delta = (sc.abs() * err_s + s * esc) / (r_lo * r_lo) + 4.0 * f64::EPSILON;
        let err_angle = (err_phi + err_delta + 8.0 * f64::EPSILON) * (1.0 + 4.0 * f64::EPSILON);
        if sc >= 0.0 {
            let delta = det::atan2(s, sc);
            events.push(AngleEvent::around(phi - delta, err_angle, carrier, false)?);
            events.push(AngleEvent::around(phi + delta, err_angle, carrier, false)?);
        } else {
            let eps = det::atan2(s, -sc);
            let center = phi + PI;
            events.push(AngleEvent::around(center - eps, err_angle, carrier, false)?);
            events.push(AngleEvent::around(center + eps, err_angle, carrier, false)?);
        }
        return Some(());
    }
    if disc == 0.0 && err_disc == 0.0 {
        // Exact algebraic tangency: unique double root at `phi` or `phi + PI`.
        let ang = if sc >= 0.0 { phi } else { phi + PI };
        events.push(AngleEvent::around(ang, 4.0 * f64::EPSILON, carrier, true)?);
        return Some(());
    }
    // Discriminant enclosure straddles zero with nonzero rounding error: unresolved.
    None
}

fn single_sign_change(b: &[f64]) -> bool {
    let changes = b
        .windows(2)
        .filter(|w| matches!(w, [x, y] if (*x > 0.0) != (*y > 0.0)))
        .count();
    let pos = |x: Option<&f64>| x.is_some_and(|&v| v > 0.0);
    changes == 1 && pos(b.first()) != pos(b.last())
}

fn bern1_min_abs_deriv(b: &[f64]) -> f64 {
    let deg = b.len().saturating_sub(1);
    if deg == 0 {
        return 0.0;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for w in b.windows(2) {
        if let [x, y] = w {
            let d = (deg as f64) * (*y - *x);
            lo = lo.min(d);
            hi = hi.max(d);
        }
    }
    let b_max = b.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let err = 8.0 * (deg as f64) * f64::EPSILON * b_max + f64::MIN_POSITIVE;
    if lo > err {
        (lo - err).max(0.0)
    } else if hi < -err {
        (-hi - err).max(0.0)
    } else {
        0.0
    }
}

/// Evaluates whether 1D Bernstein polynomial `other` (with outward error `other_err`)
/// can vanish anywhere inside `[a, b] ⊆ [0, 1]` by restricting its Bernstein control
/// net to `[a, b]` and enclosing the restricted coefficients.
fn poly1_may_vanish_on(other: &[f64], other_err: f64, a: f64, b: f64) -> bool {
    let mut sub = other.to_vec();
    let mut work = Vec::with_capacity(other.len());
    restrict1_into(&mut sub, a, b, &mut work);
    let max_abs = sub.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
    let err = other_err + 64.0 * f64::EPSILON * max_abs + f64::MIN_POSITIVE;
    !(sub.iter().all(|&x| x > err) || sub.iter().all(|&x| x < -err))
}

fn bisect_bern1(b: &[f64]) -> f64 {
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    let f0 = casteljau(b, 0.0);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if (casteljau(b, mid) > 0.0) == (f0 > 0.0) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// All angles `t` in `[0, TAU)` where a rational Bézier boundary curve meets
/// the ellipse, solved as certified common 1D Bernstein roots of the plane
/// pullback `h(τ) = n_ell · (X(τ) - o W(τ)) = 0` and the conic pullback
/// `g_ell(τ) = u(τ)² + v(τ)² - w(τ)² = 0`.
///
/// Uses exact `two_prod_exact` + `two_sum` recentering and 6-term `dot2_with_err`
/// so large translations (`cx = 2^40 + 2^-12`, `W = 1.5`) never lose low-order
/// product bits, carries all recentering/division errors into `h_err` and `g_err`,
/// never treats rounded zero as an algebraic identity witness (`h_err == 0` /
/// `g_err == 0` required), and emits outward angle uncertainty brackets.
fn ellipse_edge_events(
    c: &Ellipse,
    edge: &[H],
    edge_c_err: Option<&[[f64; 4]]>,
    edge_hom_err: [f64; 4],
    carrier: usize,
    events: &mut Vec<AngleEvent>,
) -> Option<()> {
    if edge.len() < 2 {
        return Some(());
    }
    if !(c.r1 > 0.0
        && c.r2 > 0.0
        && c.r1.is_finite()
        && c.r2.is_finite()
        && edge_hom_err.iter().all(|e| e.is_finite() && *e >= 0.0))
    {
        return None;
    }
    let edge_err_3d = curve_hom_cartesian_err(edge, edge_hom_err)?;
    let deg = edge.len() - 1;
    let n_ell = cross(c.e1, c.e2);
    let n_err_vec = 4.0 * f64::EPSILON;
    let mut h_poly = Vec::with_capacity(edge.len());
    let mut h_err = 0.0_f64;
    let mut err_u = 0.0_f64;
    let mut err_v = 0.0_f64;
    let mut err_w = 0.0_f64;
    let (mut uc, mut vc, mut wc) = (
        Vec::with_capacity(edge.len()),
        Vec::with_capacity(edge.len()),
        Vec::with_capacity(edge.len()),
    );
    let mut pos_scale = c.r1.max(c.r2);
    for (idx, pt) in edge.iter().enumerate() {
        if !(pt.iter().all(|x| x.is_finite()) && pt[3] > 0.0) {
            return None;
        }
        let eh = edge_c_err
            .and_then(|v| v.get(idx).copied())
            .unwrap_or(edge_hom_err);
        if !eh.iter().all(|e| e.is_finite() && *e >= 0.0) {
            return None;
        }
        err_w = err_w.max(eh[3]);
        // Exact compensated recentering `d_k = pt[k] - c.center[k] * pt[3] = d_hi[k] + d_lo[k] ± d_rem[k]`,
        // widened outward by per-pole homogeneous preprocessing error `eh`.
        let mut d_hi = [0.0_f64; 3];
        let mut d_lo = [0.0_f64; 3];
        let mut d_rem = [0.0_f64; 3];
        for (((((&ck, &pk), &ek), hi_slot), lo_slot), rem_slot) in c
            .center
            .iter()
            .zip(pt.iter().take(3))
            .zip(eh.iter().take(3))
            .zip(&mut d_hi)
            .zip(&mut d_lo)
            .zip(&mut d_rem)
        {
            let (p_hi, p_lo) = two_prod_exact(ck, pt[3])?;
            let (s_hi, s_lo) = two_sum(pk, -p_hi);
            let (rem_hi, rem_lo) = two_sum(s_lo, -p_lo);
            let (dh, dl) = two_sum(s_hi, rem_hi);
            if !(dh.is_finite() && dl.is_finite() && rem_lo.is_finite()) {
                return None;
            }
            let hom_rem = add_up(ek, mul_up(ck.abs(), eh[3]));
            *hi_slot = dh;
            *lo_slot = dl;
            *rem_slot = add_up(rem_lo.abs(), hom_rem);
            pos_scale = pos_scale.max((pk / pt[3]).abs()).max(ck.abs());
        }
        let d6 = [d_hi[0], d_hi[1], d_hi[2], d_lo[0], d_lo[1], d_lo[2]];
        let d_mag = d_hi[0].abs() + d_hi[1].abs() + d_hi[2].abs();

        let (h_val, h_dot_err) = dot2_with_err(
            &d6,
            &[n_ell[0], n_ell[1], n_ell[2], n_ell[0], n_ell[1], n_ell[2]],
        );
        let h_rem = n_ell[0].abs() * d_rem[0]
            + n_ell[1].abs() * d_rem[1]
            + n_ell[2].abs() * d_rem[2]
            + n_err_vec * d_mag;
        h_poly.push(h_val);
        h_err = h_err.max((h_dot_err + h_rem) * (1.0 + 4.0 * f64::EPSILON));

        let (du_val, du_dot_err) =
            dot2_with_err(&d6, &[c.e1[0], c.e1[1], c.e1[2], c.e1[0], c.e1[1], c.e1[2]]);
        let du_rem = c.e1[0].abs() * d_rem[0] + c.e1[1].abs() * d_rem[1] + c.e1[2].abs() * d_rem[2];
        let u_val = du_val / c.r1;
        let eu_i = (du_dot_err + du_rem) / c.r1
            + if c.r1 == 1.0 || u_val == 0.0 {
                0.0
            } else {
                2.0 * f64::EPSILON * u_val.abs()
            };
        err_u = err_u.max(eu_i * (1.0 + 4.0 * f64::EPSILON));
        uc.push(u_val);

        let (dv_val, dv_dot_err) =
            dot2_with_err(&d6, &[c.e2[0], c.e2[1], c.e2[2], c.e2[0], c.e2[1], c.e2[2]]);
        let dv_rem = c.e2[0].abs() * d_rem[0] + c.e2[1].abs() * d_rem[1] + c.e2[2].abs() * d_rem[2];
        let v_val = dv_val / c.r2;
        let ev_i = (dv_dot_err + dv_rem) / c.r2
            + if c.r2 == 1.0 || v_val == 0.0 {
                0.0
            } else {
                2.0 * f64::EPSILON * v_val.abs()
            };
        err_v = err_v.max(ev_i * (1.0 + 4.0 * f64::EPSILON));
        vc.push(v_val);

        wc.push(pt[3]);
    }

    let u_b = Bern {
        du: deg,
        dv: 0,
        c: uc,
    };
    let v_b = Bern {
        du: deg,
        dv: 0,
        c: vc,
    };
    let w_b = Bern {
        du: deg,
        dv: 0,
        c: wc,
    };
    let g_ell = Bern::sum(&[
        (1.0, &u_b.mul(&u_b)),
        (1.0, &v_b.mul(&v_b)),
        (-1.0, &w_b.mul(&w_b)),
    ]);
    let u_max = u_b.max_abs();
    let v_max = v_b.max_abs();
    let w_max = w_b.max_abs();
    let g_scale = (u_max * u_max).max(v_max * v_max).max(w_max * w_max);
    // Outward error bound on `g_ell`: operand errors propagated through squaring + Bernstein mul rounding.
    let g_prop_err = add_up(
        add_up(
            mul_up(add_up(mul_up(2.0, u_max), err_u), err_u),
            mul_up(add_up(mul_up(2.0, v_max), err_v), err_v),
        ),
        mul_up(add_up(mul_up(2.0, w_max), err_w), err_w),
    );
    let g_err = mul_up(
        add_up(g_prop_err, mul_up(64.0 * f64::EPSILON, g_scale)),
        1.0 + 4.0 * f64::EPSILON,
    );
    if !(h_err.is_finite() && g_err.is_finite()) {
        return None;
    }

    let e_deriv_bnd = curve_deriv_bounds_with_err(edge, edge_c_err, edge_hom_err)?;
    let max_e_deriv = e_deriv_bnd
        .iter()
        .map(|&(lo, hi)| lo.abs().max(hi.abs()))
        .fold(0.0_f64, add_up);
    let r_min = c.r1.min(c.r2);

    let mut local_events: Vec<AngleEvent> = Vec::new();
    let mut push_angle_bracket = |tau: f64, err_tau: f64| -> Option<()> {
        let p = curve_at(edge, tau).0;
        let parts = [
            two_sum(p[0], -c.center[0]),
            two_sum(p[1], -c.center[1]),
            two_sum(p[2], -c.center[2]),
        ];
        let d6 = [
            parts[0].0, parts[1].0, parts[2].0, parts[0].1, parts[1].1, parts[2].1,
        ];
        let (du, _) = dot2_with_err(&d6, &[c.e1[0], c.e1[1], c.e1[2], c.e1[0], c.e1[1], c.e1[2]]);
        let (dv, _) = dot2_with_err(&d6, &[c.e2[0], c.e2[1], c.e2[2], c.e2[0], c.e2[1], c.e2[2]]);
        let (u, v) = (du / c.r1, dv / c.r2);
        if !(u.is_finite() && v.is_finite() && (u != 0.0 || v != 0.0)) {
            return None;
        }
        let rad_3d = add_up(
            add_up(
                mul_up(err_tau, max_e_deriv),
                mul_up(64.0 * f64::EPSILON, pos_scale),
            ),
            edge_err_3d,
        );
        let err_ang = mul_up(
            add_up(div_up(rad_3d, r_min), 8.0 * f64::EPSILON),
            1.0 + 4.0 * f64::EPSILON,
        );
        let ev = AngleEvent::around(det::atan2(v, u), err_ang, carrier, false)?;
        local_events.push(ev);
        Some(())
    };

    // Exact collapsed point edge (e.g. collapsed pole/apex fallback edge): check
    // directly whether the single point can lie on the ellipse.
    if edge_hom_err == [0.0; 4]
        && edge
            .first()
            .is_some_and(|&h0| edge.iter().all(|&h| exact_hom_eq(h, h0)))
    {
        let h_out = h_poly.first().is_some_and(|&v| v.abs() > h_err);
        let g_out = g_ell.c.first().is_some_and(|&v| v.abs() > g_err);
        if h_out || g_out {
            return Some(());
        }
        push_angle_bracket(0.5, 0.0)?;
        events.extend(local_events);
        return Some(());
    }

    // Never treat rounded zero as an algebraic identity witness: require zero outward error.
    let h_zero = h_poly.iter().all(|&x| x == 0.0) && h_err == 0.0;
    let g_zero = g_ell.c.iter().all(|&x| x == 0.0) && g_err == 0.0;
    if h_zero && g_zero {
        return None;
    }
    if h_zero {
        let taus = certified_1d_roots(&g_ell.c, g_err)?;
        for (tau, err_tau) in taus {
            push_angle_bracket(tau, err_tau)?;
        }
    } else if g_zero {
        let taus = certified_1d_roots(&h_poly, h_err)?;
        for (tau, err_tau) in taus {
            push_angle_bracket(tau, err_tau)?;
        }
    } else {
        let mut stack = vec![(h_poly.clone(), g_ell.c.clone(), 0.0_f64, 1.0_f64, 0usize)];
        let mut budget = 4096usize;
        while let Some((hb, gb, t0, t1, depth)) = stack.pop() {
            let h_clear = hb.iter().all(|&x| x > h_err) || hb.iter().all(|&x| x < -h_err);
            let g_clear = gb.iter().all(|&x| x > g_err) || gb.iter().all(|&x| x < -g_err);
            if h_clear || g_clear {
                continue;
            }
            if single_sign_change(&hb) {
                let min_dh = bern1_min_abs_deriv(&hb);
                if min_dh > 0.0 {
                    let loc = bisect_bern1(&hb);
                    let r_loc = (h_err / min_dh) * (1.0 + 4.0 * f64::EPSILON) + 8.0 * f64::EPSILON;
                    let (a, b) = ((loc - r_loc).max(0.0), (loc + r_loc).min(1.0));
                    if !poly1_may_vanish_on(&gb, g_err, a, b) {
                        continue;
                    }
                    let err_tau = r_loc * (t1 - t0) + 4.0 * f64::EPSILON;
                    if err_tau <= 1e-9 {
                        push_angle_bracket(t0 + loc * (t1 - t0), err_tau)?;
                        continue;
                    }
                }
            }
            if single_sign_change(&gb) {
                let min_dg = bern1_min_abs_deriv(&gb);
                if min_dg > 0.0 {
                    let loc = bisect_bern1(&gb);
                    let r_loc = (g_err / min_dg) * (1.0 + 4.0 * f64::EPSILON) + 8.0 * f64::EPSILON;
                    let (a, b) = ((loc - r_loc).max(0.0), (loc + r_loc).min(1.0));
                    if !poly1_may_vanish_on(&hb, h_err, a, b) {
                        continue;
                    }
                    let err_tau = r_loc * (t1 - t0) + 4.0 * f64::EPSILON;
                    if err_tau <= 1e-9 {
                        push_angle_bracket(t0 + loc * (t1 - t0), err_tau)?;
                        continue;
                    }
                }
            }
            // Endpoint roots touching `t0 == 0.0` or `t1 == 1.0` where one polynomial is
            // strictly monotone across `[t0, t1]` and leaves `±err` at the opposite end.
            let mut endpoint_resolved = false;
            for (poly, err_p, other, err_o) in [(&hb, h_err, &gb, g_err), (&gb, g_err, &hb, h_err)]
            {
                let min_dp = bern1_min_abs_deriv(poly);
                if !(min_dp > 0.0) {
                    continue;
                }
                let (Some(&p0), Some(&p1)) = (poly.first(), poly.last()) else {
                    continue;
                };
                if t0 == 0.0 && p0.abs() <= err_p && p1.abs() > err_p {
                    let r_loc = ((p0.abs() + err_p) / min_dp) * (1.0 + 4.0 * f64::EPSILON)
                        + 8.0 * f64::EPSILON;
                    if !poly1_may_vanish_on(other, err_o, 0.0, r_loc.min(1.0)) {
                        endpoint_resolved = true;
                        break;
                    }
                    let err_tau = r_loc * (t1 - t0) + 4.0 * f64::EPSILON;
                    if err_tau <= 1e-9 {
                        push_angle_bracket(0.0, err_tau)?;
                        endpoint_resolved = true;
                        break;
                    }
                }
                if t1 == 1.0 && p1.abs() <= err_p && p0.abs() > err_p {
                    let r_loc = ((p1.abs() + err_p) / min_dp) * (1.0 + 4.0 * f64::EPSILON)
                        + 8.0 * f64::EPSILON;
                    if !poly1_may_vanish_on(other, err_o, (1.0 - r_loc).max(0.0), 1.0) {
                        endpoint_resolved = true;
                        break;
                    }
                    let err_tau = r_loc * (t1 - t0) + 4.0 * f64::EPSILON;
                    if err_tau <= 1e-9 {
                        push_angle_bracket(1.0, err_tau)?;
                        endpoint_resolved = true;
                        break;
                    }
                }
            }
            if endpoint_resolved {
                continue;
            }
            if depth >= 48 || (t1 - t0) <= 1e-13 || budget == 0 {
                return None;
            }
            budget -= 1;
            let tm = 0.5 * (t0 + t1);
            let (hl, hr) = split1(&hb);
            let (gl, gr) = split1(&gb);
            stack.push((hr, gr, tm, t1, depth + 1));
            stack.push((hl, gl, t0, tm, depth + 1));
        }
    }

    // Check endpoints only when not already covered by an existing bracket from this carrier.
    for tau in [0.0, 1.0] {
        if casteljau(&h_poly, tau).abs() <= h_err && casteljau(&g_ell.c, tau).abs() <= g_err {
            let p = curve_at(edge, tau).0;
            let d = sub(p, c.center);
            let (u, v) = (dot(d, c.e1) / c.r1, dot(d, c.e2) / c.r2);
            if u.is_finite() && v.is_finite() && (u != 0.0 || v != 0.0) {
                let ang = det::atan2(v, u);
                let covered = local_events.iter().any(|ev| ev.contains_angle(ang, 1e-12));
                if !covered {
                    return None;
                }
            }
        }
    }
    events.extend(local_events);
    Some(())
}

#[derive(Clone, Copy, Debug)]
struct AngleCluster {
    lo: f64,
    hi: f64,
    count: usize,
    same_carrier: bool,
    all_exact: bool,
}

/// Clusters circular angle uncertainty brackets into disjoint intervals `[lo, hi]`,
/// returning `None` (`Unresolved`) if all intervals overlap into the full circle or
/// any cluster merges two events from the same carrier (inseparable root pair).
fn cluster_angle_events(mut events: Vec<AngleEvent>) -> Option<Vec<AngleCluster>> {
    if events.is_empty() {
        return Some(Vec::new());
    }
    events.sort_by(|a, b| a.lo.total_cmp(&b.lo));
    let mut clusters: Vec<(AngleCluster, Vec<usize>)> = Vec::new();
    for ev in events {
        if let Some((last, carriers)) = clusters.last_mut() {
            if ev.lo <= last.hi + 4.0 * f64::EPSILON {
                last.hi = last.hi.max(ev.hi);
                last.count += 1;
                if carriers.contains(&ev.carrier) {
                    last.same_carrier = true;
                } else {
                    carriers.push(ev.carrier);
                }
                last.all_exact = last.all_exact && ev.exact;
                continue;
            }
        }
        clusters.push((
            AngleCluster {
                lo: ev.lo,
                hi: ev.hi,
                count: 1,
                same_carrier: false,
                all_exact: ev.exact,
            },
            vec![ev.carrier],
        ));
    }
    // Check circular wrap-around overlap between the last cluster and the first cluster.
    while clusters.len() > 1 {
        let wraps = match (clusters.first(), clusters.last()) {
            (Some((first, _)), Some((last, _))) => last.hi + 4.0 * f64::EPSILON >= first.lo + TAU,
            _ => false,
        };
        if !wraps {
            break;
        }
        let Some((last_c, last_ids)) = clusters.pop() else {
            break;
        };
        if let Some((first_c, first_ids)) = clusters.first_mut() {
            let shifted_lo = last_c.lo - TAU;
            let shifted_hi = (last_c.hi - TAU).max(first_c.hi);
            first_c.lo = shifted_lo.min(first_c.lo);
            first_c.hi = shifted_hi;
            first_c.count += last_c.count;
            if last_c.same_carrier || last_ids.iter().any(|id| first_ids.contains(id)) {
                first_c.same_carrier = true;
            }
            for id in last_ids {
                if !first_ids.contains(&id) {
                    first_ids.push(id);
                }
            }
            first_c.all_exact = first_c.all_exact && last_c.all_exact;
        }
    }
    let out: Vec<AngleCluster> = clusters.into_iter().map(|(c, _)| c).collect();
    // Reject full-circle overlap or any cluster whose span is huge or has same-carrier overlap.
    for c in &out {
        if c.same_carrier || (c.count >= 3 && !c.all_exact) || !(c.hi - c.lo < 0.25 * PI) {
            return None;
        }
    }
    if out.len() == 1 {
        if let Some(c) = out.first() {
            if c.hi + 4.0 * f64::EPSILON >= c.lo + TAU {
                return None;
            }
        }
    }
    Some(out)
}

/// The ellipse's arcs inside both patches: partitioned at every certified
/// boundary crossing or tangency uncertainty bracket of both patches,
/// classified on strictly open sub-intervals outside all brackets under one
/// unified exact open-domain policy (`open_margin >= 0.0` with certified Krawczyk
/// inverse boxes). Returns `false` (`Unresolved`) when any boundary event is
/// unresolved, brackets overlap ambiguously, or any loop/arc sample fails
/// placement — never silently skipping samples to emit a closed loop.
fn clip(c: &Ellipse, sides: &[Side; 2], settings: &Settings, out: &mut Closed) -> bool {
    let (long, short) = (c.r1.max(c.r2), c.r1.min(c.r2));
    let full_n = (TAU * (long / short) / settings.max_turn)
        .max(TAU * long / settings.max_step)
        .clamp(16.0, 4096.0)
        .ceil() as usize;

    let mut events = Vec::new();
    let mut carrier_id = 0usize;
    for side in sides {
        let carriers = side.boundary_carriers();
        for plane in &carriers.planes {
            let cid = carrier_id;
            carrier_id += 1;
            let mut plane_events = Vec::new();
            if ellipse_plane_events(c, plane.origin, plane.normal, cid, &mut plane_events).is_some()
            {
                events.extend(plane_events);
            } else if !plane.fallback_edges.is_empty() {
                // Ellipse lies in (or cannot be resolved against) the carrier plane:
                // fall back to the exact finite rational Bézier edges in that plane.
                for edge in &plane.fallback_edges {
                    let cid_e = carrier_id;
                    carrier_id += 1;
                    if ellipse_edge_events(
                        c,
                        &edge.curve,
                        edge.c_err.as_deref(),
                        edge.hom_err,
                        cid_e,
                        &mut events,
                    )
                    .is_none()
                    {
                        return false;
                    }
                }
            } else {
                return false;
            }
        }
        for edge in &carriers.edges {
            let cid = carrier_id;
            carrier_id += 1;
            if ellipse_edge_events(
                c,
                &edge.curve,
                edge.c_err.as_deref(),
                edge.hom_err,
                cid,
                &mut events,
            )
            .is_none()
            {
                return false;
            }
        }
    }
    let Some(clusters) = cluster_angle_events(events) else {
        return false;
    };

    let emit_full_loop = |out: &mut Closed| -> bool {
        let mut hint = [None, None];
        let mut points: Vec<CurvePoint> = Vec::with_capacity(full_n);
        for k in 0..full_n {
            let p = c.at(TAU * k as f64 / full_n as f64);
            let placed = place_open_inside(sides, p, hint)
                .or_else(|| place_open_inside(sides, p, [None, None]));
            let Some(uv) = placed else {
                return false;
            };
            hint = [Some(uv[0]), Some(uv[1])];
            points.push(point(sides, p, uv));
        }
        if points.len() <= 1 {
            return false;
        }
        orient(sides, &mut points);
        out.loops.push(Curve {
            closed: true,
            kind: CurveKind::Crossing,
            points,
        });
        true
    };

    if clusters.is_empty() {
        for t_probe in [0.37_f64, 1.23, 2.51, 0.0] {
            match classify_open(sides, c, t_probe, None) {
                MarginClass::Inside => return emit_full_loop(out),
                MarginClass::Outside => return true,
                MarginClass::Unresolved => {}
            }
        }
        return false;
    }

    let m = clusters.len();
    let mut intervals: Vec<(AngleCluster, AngleCluster, bool)> = Vec::with_capacity(m);
    for k in 0..m {
        let Some(&c0) = clusters.get(k) else {
            return false;
        };
        let c1 = if k + 1 < m {
            let Some(&next) = clusters.get(k + 1) else {
                return false;
            };
            next
        } else {
            let Some(&first) = clusters.first() else {
                return false;
            };
            // Exact directed 2π wrap (`TAU_DN < 2π < TAU_UP`): `wrapped_lo` is a
            // strict lower bound on `first.lo + 2π_exact` so any probe strictly inside
            // `(c0.hi, wrapped_lo)` is strictly inside the true open gap.
            AngleCluster {
                lo: add_dn(first.lo, TAU_DN),
                hi: add_up(first.hi, TAU_UP),
                ..first
            }
        };
        if !(c1.lo > c0.hi) {
            return false;
        }
        let mut class = MarginClass::Unresolved;
        for alpha in [0.5_f64, 0.45, 0.55, 0.37, 0.63] {
            let mid = c0.hi + alpha * (c1.lo - c0.hi);
            // Refuse unless the computed floating-point probe lies STRICTLY inside
            // `(c0.hi, c1.lo)` (never samples a bracket endpoint for adjacent floats!).
            if !(mid > c0.hi && mid < c1.lo) {
                continue;
            }
            let p_mid = c.at(mid);
            let gap_chord = norm(sub(p_mid, c.at(c0.hi))).min(norm(sub(p_mid, c.at(c1.lo))));
            class = classify_open(sides, c, mid, Some(gap_chord));
            if class != MarginClass::Unresolved {
                break;
            }
        }
        let is_in = match class {
            MarginClass::Inside => true,
            MarginClass::Outside => false,
            MarginClass::Unresolved => return false,
        };
        intervals.push((c0, c1, is_in));
    }

    // Validate multi-carrier overlap clusters: a 2-carrier overlap between two
    // gaps of the SAME classification (`In`/`In` or `Out`/`Out`) could conceal a
    // micro-gap or micro-arc inside the bracket and MUST be refused (`false`).
    // Only opposite classifications (`In`/`Out`) with <= 2 distinct single-root
    // carriers certify odd transition count <= 2, hence exactly 1 transition.
    for k in 0..m {
        let Some(&cl) = clusters.get(k) else {
            return false;
        };
        if cl.count >= 2 && !cl.all_exact {
            let prev_in = intervals.get((k + m - 1) % m).map(|x| x.2);
            let next_in = intervals.get(k).map(|x| x.2);
            if prev_in == next_in {
                return false;
            }
        }
    }

    if intervals.iter().all(|&(_, _, is_in)| is_in) {
        return emit_full_loop(out);
    }
    let Some(first_out) = intervals.iter().position(|&(_, _, is_in)| !is_in) else {
        return true;
    };

    // Merge consecutive inside intervals cyclically starting after an outside interval.
    // Keep outer bracket endpoints `(start_lo, start_hi, end_lo, end_hi)` so interior
    // samples stay strictly inside `(start_hi, end_lo)` while endpoints bisect cleanly
    // across the event brackets to `open_margin >= 0.0`.
    let mut runs: Vec<(f64, f64, f64, f64)> = Vec::new();
    let mut current: Option<(f64, f64, f64, f64)> = None;
    for offset in 1..=m {
        let Some(&(c0, c1, is_in)) = intervals.get((first_out + offset) % m) else {
            continue;
        };
        if is_in {
            current = match current {
                Some((s_lo, s_hi, _, prev_e_hi)) => {
                    let shift = prev_e_hi - c0.hi;
                    Some((s_lo, s_hi, c1.lo + shift, c1.hi + shift))
                }
                None => Some((c0.lo, c0.hi, c1.lo, c1.hi)),
            };
        } else if let Some(run) = current.take() {
            runs.push(run);
        }
    }
    if let Some(run) = current.take() {
        runs.push(run);
    }

    for (start_lo, start_hi, end_lo, end_hi) in runs {
        let inner_span = end_lo - start_hi;
        if !(inner_span > 0.0) {
            return false;
        }
        let steps = (inner_span * (long / short) / settings.max_turn)
            .max(inner_span * long / settings.max_step)
            .clamp(2.0, 4096.0)
            .ceil() as usize;
        let mut hint = [None, None];
        let mut mid_pts: Vec<(f64, CurvePoint)> = Vec::with_capacity(steps);
        for i in 1..steps {
            let ti = start_hi + inner_span * (i as f64 / steps as f64);
            let p = c.at(ti);
            let Some(uv) = place_open_inside(sides, p, hint)
                .or_else(|| place_open_inside(sides, p, [None, None]))
            else {
                return false;
            };
            hint = [Some(uv[0]), Some(uv[1])];
            mid_pts.push((ti, point(sides, p, uv)));
        }
        if mid_pts.is_empty() {
            let tm = 0.5 * (start_hi + end_lo);
            let p = c.at(tm);
            let Some(uv) = place_open_inside(sides, p, [None, None]) else {
                return false;
            };
            mid_pts.push((tm, point(sides, p, uv)));
        }
        let Some(&(first_t, first_q)) = mid_pts.first() else {
            return false;
        };
        let Some(&(last_t, last_q)) = mid_pts.last() else {
            return false;
        };
        let start_mid = 0.5 * (start_lo + start_hi);
        let start_p = c.at(start_mid);
        let start_pt = place_open_inside(sides, start_p, [None, None])
            .map(|uv| point(sides, start_p, uv))
            .or_else(|| boundary(c, sides, first_t, start_lo, hints(&first_q)));
        let end_mid = 0.5 * (end_lo + end_hi);
        let end_p = c.at(end_mid);
        let end_pt = place_open_inside(sides, end_p, hints(&last_q))
            .or_else(|| place_open_inside(sides, end_p, [None, None]))
            .map(|uv| point(sides, end_p, uv))
            .or_else(|| boundary(c, sides, last_t, end_hi, hints(&last_q)));

        let mut done: Vec<CurvePoint> = Vec::with_capacity(mid_pts.len() + 2);
        if let Some(q) = start_pt {
            done.push(q);
        }
        done.extend(mid_pts.into_iter().map(|(_, q)| q));
        if let Some(q) = end_pt {
            done.push(q);
        }
        if done.len() <= 1 {
            return false;
        }
        orient(sides, &mut done);
        out.arcs.push(Arc {
            kind: CurveKind::Crossing,
            points: done,
        });
    }
    true
}

/// The point where the ellipse leaves the domains between parameter `inside`
/// and parameter `outside`, on the inside (`open_margin >= 0.0`).
fn boundary(
    c: &Ellipse,
    sides: &[Side; 2],
    mut inside: f64,
    mut outside: f64,
    hint: [Option<(f64, f64)>; 2],
) -> Option<CurvePoint> {
    let probe = |t: f64| {
        let p = c.at(t);
        place_open_inside(sides, p, hint).or_else(|| place_open_inside(sides, p, [None, None]))
    };
    for _ in 0..60 {
        let mid = 0.5 * (inside + outside);
        if probe(mid).is_some() {
            inside = mid;
        } else {
            outside = mid;
        }
    }
    let p = c.at(inside);
    let uv = probe(inside)?;
    Some(point(sides, p, uv))
}

/// Points reversed where they run against nA × nB, summed along them.
fn orient(sides: &[Side; 2], points: &mut [CurvePoint]) {
    let [side_a, side_b] = sides;
    let along: f64 = points
        .windows(2)
        .map(|w| match w {
            [x, y] => {
                let (na, nb) = (side_a.at(x.a.u, x.a.v).1, side_b.at(x.b.u, x.b.v).1);
                dot(cross(na, nb), sub(y.p, x.p))
            }
            _ => 0.0,
        })
        .sum();
    if along < 0.0 {
        points.reverse();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::geom3::{Frame, V3 as Exact3};

    /// Doot Round 7a #4: unit circle clipped against `x >= 1 - 2^-50` must NOT
    /// swallow the two real roots (`disc = 2^-49 - 2^-100`) into a single
    /// tangency angle `t = 0`; it must emit both roots enclosing the `8.43e-8 rad` arc.
    #[test]
    fn doot_r7_discriminant_band_unit_circle_keeps_micro_arc() {
        let c = Ellipse {
            center: [0.0, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        let x_cut = 1.0 - det::powi(2.0, -50);
        let mut events = Vec::new();
        assert!(
            ellipse_plane_events(&c, [x_cut, 0.0, 0.0], [1.0, 0.0, 0.0], 0, &mut events).is_some()
        );
        let expected = det::acos(x_cut);
        assert!(
            events.iter().any(|ev| ev.contains_angle(expected, 1e-12)),
            "missing +delta ({expected}) in {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|ev| ev.contains_angle(TAU - expected, 1e-12)),
            "missing -delta ({}) in {events:?}",
            TAU - expected
        );

        // Full `quadric::clip` against a plane `[x_cut, 2] x [-2, 2]` and unit sphere.
        let plane = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [x_cut, -2.0, 0.0],
                [x_cut, 2.0, 0.0],
                [2.0, -2.0, 0.0],
                [2.0, 2.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        let sphere = crate::patches::shapes::sphere(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            [0.0, 360.0],
            [-90.0, 90.0],
        );
        let sides = [
            Side::with_pieces(&plane, 0, plane.bezier_pieces(0).unwrap()).unwrap(),
            Side::with_pieces(&sphere, 0, sphere.bezier_pieces(0).unwrap()).unwrap(),
        ];
        // Also verify Doot Round 7a #3: an outside query (-1e-11) on `plane` stays strictly outside.
        let out_uv = sides[0]
            .place([x_cut - 1e-11, 0.0, 0.0], None)
            .expect("invert near plane edge");
        assert!(
            sides[0].margin(out_uv, 0.0) < 0.0,
            "outside query (-1e-11) turned inside: {out_uv:?}"
        );

        let mut closed = Closed::default();
        let settings = Settings {
            contact: 1e-11,
            max_step: 0.02,
            max_turn: 0.06,
        };
        assert!(clip(&c, &sides, &settings, &mut closed));
        assert_eq!(
            closed.arcs.len(),
            1,
            "unit circle with x >= 1 - 2^-50 must preserve 1 micro-arc, got {}",
            closed.arcs.len()
        );
        let pts = &closed.arcs[0].points;
        let span_y = (pts.last().unwrap().p[1] - pts.first().unwrap().p[1]).abs();
        assert!(
            (span_y - 2.0 * expected).abs() < 1e-9,
            "micro-arc y-span {span_y} != expected {}",
            2.0 * expected
        );
    }

    /// Doot Round 7c #4: unit circle clipped against plane rectangle `x ∈ [-2, 1 - 2^-40]`,
    /// `y ∈ [-2, 2]`: the outside arc around angle 0 has width ~2.70e-6 rad and worst
    /// normalized margin `-3.03e-13`. Exact open-interval classification MUST prove it
    /// outside and clip it to 1 open arc (NEVER returning a closed loop).
    #[test]
    fn doot_r7c_unit_circle_sub_eps_outside_arc_not_closed_loop() {
        let c = Ellipse {
            center: [0.0, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        let x_max = 1.0 - det::powi(2.0, -40);
        let plane = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [-2.0, -2.0, 0.0],
                [-2.0, 2.0, 0.0],
                [x_max, -2.0, 0.0],
                [x_max, 2.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        let sphere = crate::patches::shapes::sphere(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            [0.0, 360.0],
            [-90.0, 90.0],
        );
        let sides = [
            Side::with_pieces(&plane, 0, plane.bezier_pieces(0).unwrap()).unwrap(),
            Side::with_pieces(&sphere, 0, sphere.bezier_pieces(0).unwrap()).unwrap(),
        ];
        let mut closed = Closed::default();
        let settings = Settings {
            contact: 1e-11,
            max_step: 0.02,
            max_turn: 0.06,
        };
        assert!(clip(&c, &sides, &settings, &mut closed));
        assert!(
            closed.loops.is_empty(),
            "outside arc at margin -3.03e-13 must NEVER return a closed loop"
        );
        assert_eq!(
            closed.arcs.len(),
            1,
            "expected 1 clipped open arc, got {}",
            closed.arcs.len()
        );
    }

    /// Doot Round 7d #2: translated unit circle with `cx = 2^40 + 2^-12`, rational edge
    /// with `W = 1.5`, `X = fl(cx * W) + 1.5`, `Y = 0` has exact numerator `W + 2^-13`
    /// (strictly outside the circle with true `g = u² - w² ≈ +3.66e-4`, NOT `0`).
    /// `ellipse_edge_events` MUST recover the low bits of `cx * W` via `two_prod_exact`
    /// and find NO spurious zero on a segment staying strictly outside the circle.
    #[test]
    fn doot_r7d_translated_rational_conic_no_false_zero() {
        let cx = 1099511627776.0_f64 + det::powi(2.0, -12); // 2^40 + 2^-12
        let c = Ellipse {
            center: [cx, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        let w = 1.5_f64;
        // Naive `X - fl(cx * W)` gives `1.5 = W` (`g == 0` falsely!), whereas exact
        // `X - cx * W = 1.5 + 2^-13 = W + 2^-13` (strictly outside circle, `g ≈ +3.66e-4`).
        let x0 = (cx * w) + 1.5;
        let x1 = (cx * w) + 1.5 + 1e-4;
        let edge: Vec<H> = vec![[x0, 0.0, 0.0, w], [x1, 0.0, 0.0, w]];
        let mut events = Vec::new();
        assert!(
            ellipse_edge_events(&c, &edge, None, [0.0; 4], 0, &mut events).is_some(),
            "strictly exterior translated rational edge should be cleanly proved root-free"
        );
        assert!(
            events.is_empty(),
            "translated rational edge strictly outside circle must produce 0 roots, got {events:?}"
        );
    }

    /// Doot Round 7d #3: two-event clip where the two boundary crossings have
    /// overlapping uncertainty brackets MUST either resolve both events as an open
    /// arc OR explicitly refuse (`clip == false`), NEVER returning a closed loop.
    #[test]
    fn doot_r7d_overlapping_brackets_refuses_never_closed_loop() {
        // Direct cluster check: two overlapping brackets from the same carrier MUST refuse.
        let same_carrier_overlap = vec![
            AngleEvent::around(0.5, 1e-6, 0, false).unwrap(),
            AngleEvent::around(0.5 + 5e-7, 1e-6, 0, false).unwrap(),
        ];
        assert!(
            cluster_angle_events(same_carrier_overlap).is_none(),
            "same-carrier overlapping brackets must be refused as unresolved"
        );

        // End-to-end clip: unit circle clipped against a plane whose edge `x = 1 - 2^-52`
        // cuts a tiny 1-ulp outside arc (`delta ≈ 2.11e-8 rad`) where discriminant uncertainty
        // overlaps or leaves the arc unresolved: `clip` must either emit 1 open arc or
        // refuse (`false`), NEVER emitting a closed loop!
        let c = Ellipse {
            center: [0.0, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        let x_max = 1.0 - f64::EPSILON; // 1 - 2^-52
        let plane = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [-2.0, -2.0, 0.0],
                [-2.0, 2.0, 0.0],
                [x_max, -2.0, 0.0],
                [x_max, 2.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        let sphere = crate::patches::shapes::sphere(
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            1.0,
            [0.0, 360.0],
            [-90.0, 90.0],
        );
        let sides = [
            Side::with_pieces(&plane, 0, plane.bezier_pieces(0).unwrap()).unwrap(),
            Side::with_pieces(&sphere, 0, sphere.bezier_pieces(0).unwrap()).unwrap(),
        ];
        let mut closed = Closed::default();
        let settings = Settings {
            contact: 1e-11,
            max_step: 0.02,
            max_turn: 0.06,
        };
        let ok = clip(&c, &sides, &settings, &mut closed);
        assert!(
            closed.loops.is_empty(),
            "overlapping/near-tangent outside arc must NEVER emit a closed loop (ok={ok})"
        );
        if ok {
            assert_eq!(closed.arcs.len(), 1);
        }
    }

    /// Doot Round 7g #1 (quadric): `classify_open` MUST prove true 4×4 surface-surface
    /// incidence `P_0 == P_1` on the normal slice, never accepting separate ball proximity
    /// when `sides[0]` and `sides[1]` do not intersect at `c(t)`.
    #[test]
    fn doot_r7g_quadric_disjoint_surfaces_never_certify_inside() {
        let c = Ellipse {
            center: [0.0, 0.0, 0.0],
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 1.0, 0.0],
            r1: 1.0,
            r2: 1.0,
        };
        // Two parallel planes `z = 0` and `z = 2^-50` (disjoint, yet both lie within
        // `64 * eps` of `c(t)`!). `classify_open` MUST NEVER return `Inside`.
        let p0 = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [-2.0, -2.0, 0.0],
                [-2.0, 2.0, 0.0],
                [2.0, -2.0, 0.0],
                [2.0, 2.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        let z_off = det::powi(2.0, -50);
        let p1 = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [-2.0, -2.0, z_off],
                [-2.0, 2.0, z_off],
                [2.0, -2.0, z_off],
                [2.0, 2.0, z_off],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let sides = [
            Side::with_pieces(&p0, 0, p0.bezier_pieces(0).unwrap()).unwrap(),
            Side::with_pieces(&p1, 1, p1.bezier_pieces(1).unwrap()).unwrap(),
        ];
        assert!(
            classify_open(&sides, &c, 0.37, None) != MarginClass::Inside,
            "disjoint surfaces MUST NEVER certify Inside via separate ball proximity"
        );
    }

    /// Doot Round 7g numerical checks:
    /// 1. `dot2_with_err` on `2^-600 * 2^-600` MUST report nonzero error (never exact zero).
    /// 2. Adjacent-float gap `(1.0, next_up_1ulp(1.0))` has NO strictly interior probe.
    /// 3. Self-contained directed `sin_cos_ivl` tightly encloses `det::sin_cos` across quadrants.
    #[test]
    fn doot_r7g_dot2_underflow_trig_ivl_and_adjacent_float_gap() {
        let tiny = det::powi(2.0, -600);
        let (val, err) = dot2_with_err(&[tiny], &[tiny]);
        assert_eq!(val, 0.0);
        assert!(
            err > 0.0,
            "dot2_with_err on underflowing 2^-600 * 2^-600 must report err > 0, got {err}"
        );

        let a = 1.0_f64;
        let b = crate::patches::piece::next_up_1ulp(a);
        assert!(b > a);
        for alpha in [0.5_f64, 0.45, 0.55, 0.37, 0.63] {
            let mid = a + alpha * (b - a);
            assert!(
                !(mid > a && mid < b),
                "adjacent floats must have no strictly interior probe"
            );
        }

        for t in [0.0_f64, 0.37, 1.0, PI / 2.0, PI, 4.5, TAU, TAU + 0.25] {
            let (si, ci) = sin_cos_ivl(t).expect("sin_cos_ivl must succeed");
            let (s, c) = det::sin_cos(t);
            assert!(
                si.0 <= s && s <= si.1 && ci.0 <= c && c <= ci.1,
                "sin_cos_ivl({t}) failed to enclose ({s}, {c}): {si:?}, {ci:?}"
            );
            assert!(
                (si.1 - si.0) <= 1e-14 && (ci.1 - ci.0) <= 1e-14,
                "sin_cos_ivl({t}) unexpectedly wide: {si:?}, {ci:?}"
            );
        }
    }
}
