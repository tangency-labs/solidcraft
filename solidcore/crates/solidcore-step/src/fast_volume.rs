//! Fast, certified volume-sign enclosure for a closed B-rep shell.
//!
//! Encloses the centred divergence-theorem volume integral `V = ∮ (p - c) / 3 · n dA` directly
//! on a [`solidcore_record::brep::Brep`] shell in rounded interval arithmetic
//! ([`solidcore::blend::fillet_section::interval::Ivl`]), without building a kernel `Brep` or
//! running the full `ORDER = 8` enclosure:
//! - Planar faces (`Plane` / `PlaneThrough`) enclose exact algebraic cross products (for degree-1
//!   pcurves) or 1D degree-4 interval Taylor models (for curved 2D pcurves) in `Ivl`.
//! - Straight edges between planar faces enclose the exact affine gap strip in `Ivl`.
//! - Curved faces and curved edges enclose the 2D Green's-theorem sweep and ruled gap strips using
//!   a lightweight `FAST_ORDER = 3` interval Taylor model (`LEN = 15`), stopping as soon as
//!   `[lo, hi]` excludes zero.
//!
//! Returns `Some(true)` only when `lo > 0.0`, `Some(false)` only when `hi < 0.0`, and `None` when
//! inconclusive or unsupported so callers fall back to the full certified enclosure.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};

use solidcore::Vec3;
use solidcore::blend::fillet_section::certificate::{NurbsCurve, curve_derivs_over, nurbs_partials_within_span_centred};
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::blend::fillet_section::series::V3;
use solidcore::blend::fillet_section::station::{Nurbs, Partials, span};
use solidcore_record::brep::{Brep, Curve, Curve2, Face, Loop, Shell, Surface};

const FAST_ORDER: usize = 3;
const XORD: usize = FAST_ORDER + 1;
const LEN: usize = (XORD + 1) * (XORD + 2) / 2;

const CURVE_TM_ORD: usize = 4;
const MAX_CURVE_SPANS: usize = 256;
const MAX_V_KNOTS: usize = 64;
const MAX_REFINE_STEPS: usize = 2_048;
const MAX_CELL_DEPTH: u32 = 16;
const UV_CLOSURE_REL_LIMIT: f64 = 1e-4;

const IZ: Ivl = Ivl::new(0.0, 0.0);

fn knot(u: &[f64], i: isize) -> f64 {
    usize::try_from(i).ok().and_then(|idx| u.get(idx).copied()).unwrap_or(f64::NAN)
}

fn v3_ivl_finite(v: V3<Ivl>) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn v3_ivl(p: [f64; 3]) -> V3<Ivl> {
    V3 { x: Ivl::from(p[0]), y: Ivl::from(p[1]), z: Ivl::from(p[2]) }
}

fn v3_sub(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 { x: a.x - b.x, y: a.y - b.y, z: a.z - b.z }
}

fn v3_add(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 { x: a.x + b.x, y: a.y + b.y, z: a.z + b.z }
}

fn v3_scale(a: V3<Ivl>, s: Ivl) -> V3<Ivl> {
    V3 { x: a.x * s, y: a.y * s, z: a.z * s }
}

fn v3_dot(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn v3_cross(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 { x: a.y * b.z - a.z * b.y, y: a.z * b.x - a.x * b.z, z: a.x * b.y - a.y * b.x }
}

fn v3_mag_l1(v: V3<Ivl>) -> f64 {
    (Ivl::from(v.x.mag()) + Ivl::from(v.y.mag()) + Ivl::from(v.z.mag())).hi
}

fn v3_norm_l2(v: V3<Ivl>) -> Ivl {
    (sq(v.x) + sq(v.y) + sq(v.z)).sqrt()
}

fn sq(x: Ivl) -> Ivl {
    if !x.is_finite() {
        return x * x;
    }
    let (lo, hi) = (Ivl::from(x.mig()), Ivl::from(x.mag()));
    Ivl::new((lo * lo).lo, (hi * hi).hi)
}

fn width(x: Ivl) -> f64 {
    (Ivl::from(x.hi) - Ivl::from(x.lo)).hi
}

fn inverse_factorial(n: usize) -> Ivl {
    let mut f = 1.0_f64;
    for i in 2..=n {
        f *= i as f64;
    }
    Ivl::from(1.0) / Ivl::from(f)
}

fn moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    for _ in 0..=i {
        a = a * xh;
        b = b * xl;
    }
    (a - b) / Ivl::from((i + 1) as f64)
}

fn abs_moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    let nl = Ivl::from(0.0) - xl;
    for _ in 0..=i {
        a = a * xh;
        b = b * nl;
    }
    (a + b) / Ivl::from((i + 1) as f64)
}

fn p3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn vec3_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn update_bbox_ivl(bmin: &mut [f64; 3], bmax: &mut [f64; 3], v: V3<Ivl>) {
    bmin[0] = bmin[0].min(v.x.lo);
    bmin[1] = bmin[1].min(v.y.lo);
    bmin[2] = bmin[2].min(v.z.lo);
    bmax[0] = bmax[0].max(v.x.hi);
    bmax[1] = bmax[1].max(v.y.hi);
    bmax[2] = bmax[2].max(v.z.hi);
}

fn update_bbox_pt(bmin: &mut [f64; 3], bmax: &mut [f64; 3], p: [f64; 3]) {
    bmin[0] = bmin[0].min(p[0]);
    bmin[1] = bmin[1].min(p[1]);
    bmin[2] = bmin[2].min(p[2]);
    bmax[0] = bmax[0].max(p[0]);
    bmax[1] = bmax[1].max(p[1]);
    bmax[2] = bmax[2].max(p[2]);
}

// ---- 2-variable truncated series in Ivl (order FAST_ORDER) ------------------------------------

const fn ix(i: usize, j: usize) -> usize {
    let d = i + j;
    d * (d + 1) / 2 + j
}

#[derive(Clone, Copy, Debug)]
struct Bs {
    c: [Ivl; LEN],
}

impl Bs {
    const fn zero() -> Self {
        Self { c: [IZ; LEN] }
    }

    fn constant(a: Ivl) -> Self {
        let mut s = Self::zero();
        s.set(0, 0, a);
        s
    }

    fn at(&self, i: usize, j: usize) -> Ivl {
        if i + j > XORD {
            return IZ;
        }
        self.c.get(ix(i, j)).copied().unwrap_or(IZ)
    }

    fn set(&mut self, i: usize, j: usize, v: Ivl) {
        if i + j > XORD {
            return;
        }
        if let Some(c) = self.c.get_mut(ix(i, j)) {
            *c = v;
        }
    }

    fn add(&self, o: &Self) -> Self {
        let mut r = *self;
        for (a, b) in r.c.iter_mut().zip(&o.c) {
            if !is_zero(*b) {
                *a = *a + *b;
            }
        }
        r
    }

    fn sub(&self, o: &Self) -> Self {
        let mut r = *self;
        for (a, b) in r.c.iter_mut().zip(&o.c) {
            if !is_zero(*b) {
                *a = *a - *b;
            }
        }
        r
    }

    fn scale(&self, s: Ivl) -> Self {
        let mut r = *self;
        for a in &mut r.c {
            if !is_zero(*a) {
                *a = *a * s;
            }
        }
        r
    }

    fn mul(&self, o: &Self, n: usize) -> Self {
        let mut r = Self::zero();
        for d1 in 0..=n {
            for j1 in 0..=d1 {
                let a = self.at(d1 - j1, j1);
                if is_zero(a) {
                    continue;
                }
                for d2 in 0..=(n - d1) {
                    for j2 in 0..=d2 {
                        let b = o.at(d2 - j2, j2);
                        if is_zero(b) {
                            continue;
                        }
                        let (i, j) = (d1 - j1 + d2 - j2, j1 + j2);
                        r.set(i, j, r.at(i, j) + a * b);
                    }
                }
            }
        }
        r
    }

    fn dx(&self, n: usize) -> Self {
        let mut r = Self::zero();
        for d in 1..=n {
            for j in 0..d {
                let i = d - j;
                let a = self.at(i, j);
                if !is_zero(a) {
                    r.set(i - 1, j, a * Ivl::from(i as f64));
                }
            }
        }
        r
    }
}

fn is_zero(a: Ivl) -> bool {
    a.lo == 0.0 && a.hi == 0.0
}

fn curve_series(d: &[V3<Ivl>], c: usize, n: usize) -> (Ivl, Bs) {
    let pick = |v: &V3<Ivl>| if c == 0 { v.x } else { v.y };
    let mut s = Bs::zero();
    for kk in 1..=n {
        if let Some(v) = d.get(kk) {
            s.set(kk, 0, pick(v) * inverse_factorial(kk));
        }
    }
    (d.first().map_or(Ivl::whole(), pick), s)
}

fn compose_partial(p: &Partials<Ivl>, (da, db): (usize, usize), du: &Bs, dv: &Bs, n: usize) -> [Bs; 3] {
    let mut dv_pow = vec![Bs::constant(Ivl::from(1.0))];
    for b in 1..=n {
        let next = dv_pow.get(b - 1).map_or(Bs::zero(), |q| q.mul(dv, n));
        dv_pow.push(next);
    }
    let mut x = [Bs::zero(); 3];
    let mut du_pow = Bs::constant(Ivl::from(1.0));
    for a in 0..=n {
        let mut inner = [Bs::zero(); 3];
        for (b, q) in dv_pow.iter().enumerate().take(n - a + 1) {
            let f = inverse_factorial(a) * inverse_factorial(b);
            let pab = p.at(a + da, b + db);
            for (acc, c) in inner.iter_mut().zip([pab.x, pab.y, pab.z]) {
                if !is_zero(c) {
                    *acc = acc.add(&q.scale(c * f));
                }
            }
        }
        for (xc, ic) in x.iter_mut().zip(&inner) {
            *xc = xc.add(&du_pow.mul(ic, n));
        }
        du_pow = du_pow.mul(du, n);
    }
    x
}

// ---- Record -> NURBS conversion & certified trim hulls -----------------------------------------

fn knots_non_decreasing(knots: &[f64]) -> bool {
    knots.iter().all(|k| k.is_finite()) && knots.iter().zip(knots.iter().skip(1)).all(|(&a, &b)| a <= b)
}

fn nurbs_from_surface(surface: &Surface) -> Option<Nurbs> {
    match surface {
        Surface::Spline { u_knots, v_knots, points } => {
            let nu = points.len();
            let nv = points.first()?.len();
            if nu < 2 || nv < 2 || !points.iter().all(|row| row.len() == nv) {
                return None;
            }
            let p = u_knots.len().checked_sub(nu.checked_add(1)?)?;
            let q = v_knots.len().checked_sub(nv.checked_add(1)?)?;
            if p < 1 || q < 1 || !knots_non_decreasing(u_knots) || !knots_non_decreasing(v_knots) {
                return None;
            }
            let mut pw = Vec::new();
            for row in points {
                for pt in row {
                    if !pt.iter().all(|x| x.is_finite()) {
                        return None;
                    }
                    pw.extend_from_slice(&[pt[0], pt[1], pt[2], 1.0]);
                }
            }
            Some(Nurbs { p, q, nu, nv, u: u_knots.clone(), v: v_knots.clone(), pw })
        }
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            let nu = homogeneous.len();
            let nv = homogeneous.first()?.len();
            if nu < 2 || nv < 2 || !homogeneous.iter().all(|row| row.len() == nv) {
                return None;
            }
            let p = u_knots.len().checked_sub(nu.checked_add(1)?)?;
            let q = v_knots.len().checked_sub(nv.checked_add(1)?)?;
            if p < 1 || q < 1 || !knots_non_decreasing(u_knots) || !knots_non_decreasing(v_knots) {
                return None;
            }
            let mut pw = Vec::new();
            for row in homogeneous {
                for h in row {
                    if !h.iter().all(|x| x.is_finite()) || !(h[3] > 0.0) {
                        return None;
                    }
                    pw.extend_from_slice(h);
                }
            }
            Some(Nurbs { p, q, nu, nv, u: u_knots.clone(), v: v_knots.clone(), pw })
        }
        _ => None,
    }
}

fn nurbs_curve_from_curve2(c: &Curve2) -> Option<(NurbsCurve, Ivl, Ivl)> {
    let mut u_hull = Ivl::new(f64::INFINITY, f64::NEG_INFINITY);
    let mut v_hull = u_hull;
    let nc = match c {
        Curve2::Spline { knots, points } => {
            let n = points.len();
            let p = knots.len().checked_sub(n.checked_add(1)?)?;
            if p < 1 || !knots_non_decreasing(knots) {
                return None;
            }
            let mut pw = Vec::new();
            for pt in points {
                if !(pt[0].is_finite() && pt[1].is_finite()) {
                    return None;
                }
                u_hull = u_hull.hull(Ivl::from(pt[0]));
                v_hull = v_hull.hull(Ivl::from(pt[1]));
                pw.extend_from_slice(&[pt[0], pt[1], 0.0, 1.0]);
            }
            NurbsCurve { p, n, u: knots.clone(), pw }
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            let n = homogeneous.len();
            let p = knots.len().checked_sub(n.checked_add(1)?)?;
            if p < 1 || !knots_non_decreasing(knots) {
                return None;
            }
            let mut pw = Vec::new();
            for h in homogeneous {
                if !h.iter().all(|x| x.is_finite()) || !(h[2] > 0.0) {
                    return None;
                }
                let w = Ivl::from(h[2]);
                u_hull = u_hull.hull(Ivl::from(h[0]) / w);
                v_hull = v_hull.hull(Ivl::from(h[1]) / w);
                pw.extend_from_slice(&[h[0], h[1], 0.0, h[2]]);
            }
            NurbsCurve { p, n, u: knots.clone(), pw }
        }
    };
    let t0 = knot(&nc.u, nc.p as isize);
    let t1 = knot(&nc.u, nc.n as isize);
    if !(t0.is_finite() && t1.is_finite() && t0 < t1 && u_hull.is_finite() && v_hull.is_finite()) {
        return None;
    }
    Some((nc, u_hull, v_hull))
}

fn curve2_clamped_segment(c: &Curve2) -> Option<([f64; 2], [f64; 2])> {
    let Curve2::Spline { knots, points } = c else {
        return None;
    };
    if knots.len() != 4 || points.len() != 2 {
        return None;
    }
    let (&k0, &k1, &k2, &k3) = (knots.first()?, knots.get(1)?, knots.get(2)?, knots.get(3)?);
    if k0 == k1 && k1 < k2 && k2 == k3 {
        let (&a, &b) = (points.first()?, points.get(1)?);
        Some((a, b))
    } else {
        None
    }
}

fn curve_spans(cn: &NurbsCurve) -> Option<Vec<(usize, f64, f64)>> {
    let mut out = Vec::new();
    for k in cn.p..cn.n {
        let (a, b) = (knot(&cn.u, k as isize), knot(&cn.u, k as isize + 1));
        if a < b {
            out.push((k, a, b));
            if out.len() > MAX_CURVE_SPANS {
                return None;
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

fn piece_hull(cn: &NurbsCurve, sp: usize) -> (Ivl, Ivl) {
    let mut u = Ivl::new(f64::INFINITY, f64::NEG_INFINITY);
    let mut v = u;
    for i in (sp + 1).saturating_sub(cn.p + 1)..=sp {
        let at = |c: usize| cn.pw.get(4 * i + c).copied().unwrap_or(f64::NAN);
        let w = at(3);
        let point = |x: f64| if w == 1.0 { Ivl::from(x) } else { Ivl::from(x) / Ivl::from(w) };
        u = u.hull(point(at(0)));
        v = v.hull(point(at(1)));
    }
    (u, v)
}

fn constant_u(cn: &NurbsCurve, sp: usize) -> bool {
    let point = |i: usize| {
        let at = |c: usize| cn.pw.get(4 * i + c).map(|x| x.to_bits());
        (at(0), at(3))
    };
    let first = point((sp + 1).saturating_sub(cn.p + 1));
    first.0.is_some() && first.1.is_some() && ((sp + 1).saturating_sub(cn.p + 1)..=sp).all(|i| point(i) == first)
}

fn constant_v_at(cn: &NurbsCurve, sp: usize, level: f64) -> bool {
    let start = (sp + 1).saturating_sub(cn.p + 1);
    (start..=sp).all(|i| cn.pw.get(4 * i + 1).is_some_and(|&v| v == level) && cn.pw.get(4 * i + 3).is_some_and(|&w| w == 1.0))
}

fn curve_is_unit_weight_line(nc: &NurbsCurve) -> bool {
    nc.p == 1 && (0..nc.n).all(|i| nc.pw.get(4 * i + 3) == Some(&1.0))
}

fn sorted_unique_knots(knots: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for &x in knots {
        if out.last() != Some(&x) {
            out.push(x);
        }
    }
    out
}

fn span_range(knots: &[f64], p: usize, n: usize, k: usize) -> (f64, f64) {
    let lo = if k <= p { f64::NEG_INFINITY } else { knot(knots, k as isize) };
    let hi = if k + 1 >= n { f64::INFINITY } else { knot(knots, k as isize + 1) };
    (lo, hi)
}

fn piece_of(cn: &Nurbs, u: Ivl, v: Ivl) -> Option<(usize, usize)> {
    let ku = span(&cn.u, cn.p, cn.nu, u.mid());
    let kv = span(&cn.v, cn.q, cn.nv, v.mid());
    let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
    let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
    let inside = u.lo >= ua && u.hi <= ub && v.lo >= va && v.hi <= vb;
    inside.then_some((ku, kv))
}

fn piece_partials(cn: &Nurbs, (ku, kv): (usize, usize), u: Ivl, v: Ivl, lk: usize) -> Option<Partials<Ivl>> {
    nurbs_partials_within_span_centred(cn, ku, kv, u.lo, u.hi, v.lo, v.hi, lk).ok()
}

fn partials_hull(mut h: Partials<Ivl>, p: &Partials<Ivl>, lk: usize) -> Partials<Ivl> {
    for a in 0..=lk {
        for b in 0..=(lk - a) {
            let ha = h.at(a, b);
            let pa = p.at(a, b);
            h.set(a, b, V3 { x: ha.x.hull(pa.x), y: ha.y.hull(pa.y), z: ha.z.hull(pa.z) });
        }
    }
    h
}

fn partials_over(cn: &Nurbs, u: Ivl, v: Ivl, lk: usize) -> Option<Partials<Ivl>> {
    if !(u.is_finite() && v.is_finite()) {
        return None;
    }
    let (ku0, ku1) = (span(&cn.u, cn.p, cn.nu, u.lo), span(&cn.u, cn.p, cn.nu, u.hi));
    let (kv0, kv1) = (span(&cn.v, cn.q, cn.nv, v.lo), span(&cn.v, cn.q, cn.nv, v.hi));
    let mut out: Option<Partials<Ivl>> = None;
    for ku in ku0..=ku1 {
        let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
        let (a0, a1) = (u.lo.max(ua), u.hi.min(ub));
        if !(a0 <= a1) || (ku > cn.p && ku + 1 < cn.nu && !(ua < ub)) {
            continue;
        }
        for kv in kv0..=kv1 {
            let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
            let (b0, b1) = (v.lo.max(va), v.hi.min(vb));
            if !(b0 <= b1) || (kv > cn.q && kv + 1 < cn.nv && !(va < vb)) {
                continue;
            }
            let p = piece_partials(cn, (ku, kv), Ivl::new(a0, a1), Ivl::new(b0, b1), lk)?;
            out = Some(match out {
                None => p,
                Some(h) => partials_hull(h, &p, lk),
            });
        }
    }
    out
}

// ---- Certified 1D planar curve enclosure ------------------------------------------------------

/// Certified 1D interval Taylor enclosure of `0.5 * sign * ∫_ta^tb ((u - uc) v' - (v - vc) u') dt`
/// and an upper bound on `∫_ta^tb |((u - uc) v' - (v - vc) u')| dt` over span `sp` of `nc`.
fn enclose_planar_curve2_span(nc: &NurbsCurve, sp: usize, ta: f64, tb: f64, uc: f64, vc: f64, sign: f64) -> Option<(Ivl, Ivl)> {
    let mut stack = vec![(ta, tb, 0u32)];
    let mut total = IZ;
    let mut total_abs = IZ;
    while let Some((a, b, depth)) = stack.pop() {
        let tc = 0.5 * (a + b);
        let xl = Ivl::from(a) - Ivl::from(tc);
        let xh = Ivl::from(b) - Ivl::from(tc);
        let dm = curve_derivs_over(nc, Ivl::from(tc), CURVE_TM_ORD, Some(sp)).ok()?;
        let dr = curve_derivs_over(nc, Ivl::new(a, b), CURVE_TM_ORD + 1, Some(sp)).ok()?;

        let build_1d = |d: &[V3<Ivl>], deg: usize| -> ([Ivl; CURVE_TM_ORD + 2], [Ivl; CURVE_TM_ORD + 2]) {
            let mut u = [IZ; CURVE_TM_ORD + 2];
            let mut v = [IZ; CURVE_TM_ORD + 2];
            for k in 0..=deg {
                if let (Some(dk), Some(uk), Some(vk)) = (d.get(k), u.get_mut(k), v.get_mut(k)) {
                    let f = inverse_factorial(k);
                    *uk = dk.x * f;
                    *vk = dk.y * f;
                }
            }
            if let (Some(u0), Some(v0)) = (u.first_mut(), v.first_mut()) {
                *u0 = *u0 - Ivl::from(uc);
                *v0 = *v0 - Ivl::from(vc);
            }
            (u, v)
        };
        let eval_poly_integrand = |u: &[Ivl; CURVE_TM_ORD + 2], v: &[Ivl; CURVE_TM_ORD + 2], deg: usize| -> [Ivl; CURVE_TM_ORD + 1] {
            let mut out = [IZ; CURVE_TM_ORD + 1];
            for i in 0..=deg {
                for j in 0..=(deg - i) {
                    let ui = u.get(i).copied().unwrap_or(IZ);
                    let vi = v.get(i).copied().unwrap_or(IZ);
                    let u_d = u.get(j + 1).copied().unwrap_or(IZ) * Ivl::from((j + 1) as f64);
                    let v_d = v.get(j + 1).copied().unwrap_or(IZ) * Ivl::from((j + 1) as f64);
                    if let Some(slot) = out.get_mut(i + j) {
                        *slot = *slot + (ui * v_d - vi * u_d);
                    }
                }
            }
            out
        };

        let (um, vm) = build_1d(&dm, CURVE_TM_ORD);
        let (ur, vr) = build_1d(&dr, CURVE_TM_ORD + 1);
        let fm = eval_poly_integrand(&um, &vm, CURVE_TM_ORD - 1);
        let fr = eval_poly_integrand(&ur, &vr, CURVE_TM_ORD);

        let mut cell = IZ;
        for k in 0..CURVE_TM_ORD {
            let ck = fm.get(k).copied().unwrap_or(IZ);
            if !is_zero(ck) {
                cell = cell + ck * moment(xl, xh, k);
            }
        }
        let r_coeff = fr.get(CURVE_TM_ORD).copied().unwrap_or(IZ);
        // `CURVE_TM_ORD` is 4 (even), so `x^4 >= 0` everywhere on `[xl, xh]`.
        let rem = r_coeff * abs_moment(xl, xh, CURVE_TM_ORD);
        cell = (cell + rem) * Ivl::from(0.5 * sign);

        let f0 = fr.first().copied().unwrap_or(IZ);
        let abs_cell = Ivl::from(0.5 * f0.mag()) * (xh - xl);
        if !cell.is_finite() || !abs_cell.is_finite() {
            return None;
        }
        let mid = 0.5 * (a + b);
        if depth < 4 && a < mid && mid < b && width(cell) > 1e-3 * cell.mag().max(1e-9) {
            stack.push((mid, b, depth + 1));
            stack.push((a, mid, depth + 1));
        } else {
            total = total + cell;
            total_abs = total_abs + abs_cell;
        }
    }
    Some((total, total_abs))
}

// ---- Face & Shell certified enclosure ----------------------------------------------------------

#[derive(Clone)]
struct PlaneFace {
    origin: V3<Ivl>,
    du: V3<Ivl>,
    dv: V3<Ivl>,
    normal: V3<Ivl>,
}

impl PlaneFace {
    fn point_at(&self, u: Ivl, v: Ivl) -> V3<Ivl> {
        v3_add(self.origin, v3_add(v3_scale(self.du, u), v3_scale(self.dv, v)))
    }
}

#[derive(Clone)]
enum FaceRepr {
    Plane(PlaneFace),
    Curved(Nurbs),
}

struct Curve2Prep {
    nc: NurbsCurve,
    forward: bool,
    clamped_seg: Option<([f64; 2], [f64; 2])>,
    start_uv: [Ivl; 2],
    end_uv: [Ivl; 2],
}

struct FacePrep {
    forward: bool,
    repr: FaceRepr,
    u_hull: Ivl,
    v_hull: Ivl,
    loops: Vec<Vec<Curve2Prep>>,
}

struct EdgeUsePrep {
    face_idx: usize,
    forward_along_edge: bool,
    nc: NurbsCurve,
    clamped_seg: Option<([f64; 2], [f64; 2])>,
}

fn build_face_repr(face: &Face) -> Option<FaceRepr> {
    match face.parameters() {
        Surface::Plane { origin, u_axis, v_axis } => {
            let origin = v3_ivl(*origin);
            let du = v3_ivl(*u_axis);
            let dv = v3_ivl(*v_axis);
            let normal = v3_cross(du, dv);
            let len2 = v3_dot(normal, normal);
            (v3_ivl_finite(origin) && v3_ivl_finite(normal) && len2.lo > 0.0).then_some(FaceRepr::Plane(PlaneFace { origin, du, dv, normal }))
        }
        Surface::PlaneThrough { origin, u_point, v_point } => {
            let origin = v3_ivl(*origin);
            let du = v3_sub(v3_ivl(*u_point), origin);
            let dv = v3_sub(v3_ivl(*v_point), origin);
            let normal = v3_cross(du, dv);
            let len2 = v3_dot(normal, normal);
            (v3_ivl_finite(origin) && v3_ivl_finite(normal) && len2.lo > 0.0).then_some(FaceRepr::Plane(PlaneFace { origin, du, dv, normal }))
        }
        other => Some(FaceRepr::Curved(nurbs_from_surface(other)?)),
    }
}

fn eval_curve2_end(nc: &NurbsCurve, t: f64) -> Option<[Ivl; 2]> {
    let d = curve_derivs_over(nc, Ivl::from(t), 0, None).ok()?;
    let p = d.first().copied()?;
    (p.x.is_finite() && p.y.is_finite()).then_some([p.x, p.y])
}

fn close_planar_uv_gap(
    pf: &PlaneFace,
    prev: [Ivl; 2],
    curr: [Ivl; 2],
    uc: f64,
    vc: f64,
    height_n: Ivl,
    center: V3<Ivl>,
    area_uv: &mut Ivl,
    abs_area_uv: &mut Ivl,
    fixed: &mut Ivl,
    open_length: &mut Ivl,
    zcap: &mut [f64; 3],
) -> Option<()> {
    if prev == curr {
        return Some(());
    }
    let a = [Ivl::from(prev[0].mid()), Ivl::from(prev[1].mid())];
    let z = [Ivl::from(curr[0].mid()), Ivl::from(curr[1].mid())];
    let seg = Ivl::from(0.5) * ((a[0] - Ivl::from(uc)) * (z[1] - Ivl::from(vc)) - (a[1] - Ivl::from(vc)) * (z[0] - Ivl::from(uc)));
    *area_uv = *area_uv + seg;
    *abs_area_uv = *abs_area_uv + Ivl::from(seg.mag());

    let snap_err = (Ivl::from((prev[0] - a[0]).mag()) * Ivl::from((prev[1] - Ivl::from(vc)).mag())
        + Ivl::from((curr[0] - z[0]).mag()) * Ivl::from((curr[1] - Ivl::from(vc)).mag()))
        * Ivl::from(height_n.mag());
    if !snap_err.is_finite() {
        return None;
    }
    *fixed = *fixed + Ivl::new(-snap_err.hi, snap_err.hi);

    let p_prev = pf.point_at(prev[0], prev[1]);
    let p_a = pf.point_at(a[0], a[1]);
    let p_z = pf.point_at(z[0], z[1]);
    let p_curr = pf.point_at(curr[0], curr[1]);
    let len = v3_mag_l1(v3_sub(p_prev, p_a)) + v3_mag_l1(v3_sub(p_z, p_a)) + v3_mag_l1(v3_sub(p_curr, p_z));
    *open_length = *open_length + Ivl::from(len);
    for q in [p_prev, p_curr] {
        let c = v3_sub(q, center);
        zcap[0] = zcap[0].max(c.x.mag());
        zcap[1] = zcap[1].max(c.y.mag());
        zcap[2] = zcap[2].max(c.z.mag());
    }
    Some(())
}

/// Certified `Ivl` enclosure for a planar face plus any tiny UV loop-closure cones.
fn enclose_planar_face(prep: &FacePrep, pf: &PlaneFace, center: V3<Ivl>, fixed: &mut Ivl, open_length: &mut Ivl, zcap: &mut [f64; 3]) -> Option<Ivl> {
    let uc = prep.u_hull.mid();
    let vc = prep.v_hull.mid();
    let pc = pf.point_at(Ivl::from(uc), Ivl::from(vc));
    let face_sign = if prep.forward { 1.0 } else { -1.0 };
    let height_n = v3_dot(v3_sub(pc, center), pf.normal) / Ivl::from(3.0);
    if !height_n.is_finite() {
        return None;
    }

    let mut area_uv = IZ;
    let mut abs_area_uv = IZ;

    for lp in &prep.loops {
        let mut prev_end: Option<[Ivl; 2]> = None;
        let mut first_start: Option<[Ivl; 2]> = None;
        for c2 in lp {
            if first_start.is_none() {
                first_start = Some(c2.start_uv);
            }
            if let Some(prev) = prev_end {
                close_planar_uv_gap(pf, prev, c2.start_uv, uc, vc, height_n, center, &mut area_uv, &mut abs_area_uv, fixed, open_length, zcap)?;
            }
            prev_end = Some(c2.end_uv);

            let sign = if c2.forward { 1.0 } else { -1.0 };
            if let Some((a, b)) = c2.clamped_seg {
                let seg = Ivl::from(0.5 * sign)
                    * ((Ivl::from(a[0]) - Ivl::from(uc)) * (Ivl::from(b[1]) - Ivl::from(vc))
                        - (Ivl::from(a[1]) - Ivl::from(vc)) * (Ivl::from(b[0]) - Ivl::from(uc)));
                area_uv = area_uv + seg;
                abs_area_uv = abs_area_uv + Ivl::from(seg.mag());
            } else {
                let spans = curve_spans(&c2.nc)?;
                let is_linear = curve_is_unit_weight_line(&c2.nc);
                for (sp, sa, sb) in spans {
                    if is_linear {
                        let pa = eval_curve2_end(&c2.nc, sa)?;
                        let pb = eval_curve2_end(&c2.nc, sb)?;
                        let seg = Ivl::from(0.5 * sign)
                            * ((pa[0] - Ivl::from(uc)) * (pb[1] - Ivl::from(vc)) - (pa[1] - Ivl::from(vc)) * (pb[0] - Ivl::from(uc)));
                        area_uv = area_uv + seg;
                        abs_area_uv = abs_area_uv + Ivl::from(seg.mag());
                    } else {
                        let (seg, abs_seg) = enclose_planar_curve2_span(&c2.nc, sp, sa, sb, uc, vc, sign)?;
                        area_uv = area_uv + seg;
                        abs_area_uv = abs_area_uv + abs_seg;
                    }
                }
            }
        }
        if let (Some(prev), Some(first)) = (prev_end, first_start) {
            close_planar_uv_gap(pf, prev, first, uc, vc, height_n, center, &mut area_uv, &mut abs_area_uv, fixed, open_length, zcap)?;
        }
    }

    let u_dev = (prep.u_hull - Ivl::from(uc)).mag();
    let v_dev = (prep.v_hull - Ivl::from(vc)).mag();
    let orth = (Ivl::from(v3_dot(pf.du, pf.normal).mag()) * Ivl::from(u_dev) + Ivl::from(v3_dot(pf.dv, pf.normal).mag()) * Ivl::from(v_dev))
        / Ivl::from(3.0)
        * Ivl::from(abs_area_uv.hi);
    if !orth.is_finite() {
        return None;
    }
    *fixed = *fixed + Ivl::new(-orth.hi, orth.hi);
    let vol = Ivl::from(face_sign) * height_n * area_uv;
    vol.is_finite().then_some(vol)
}

/// Certified rounding-gap term for a curved face's endpoint enclosure `end`.
fn curved_rounding_gap(
    cn: &Nurbs,
    end: V3<Ivl>,
    v_base: f64,
    center: V3<Ivl>,
    fixed: &mut Ivl,
    open_length: &mut Ivl,
    zcap: &mut [f64; 3],
) -> Option<()> {
    let (du, dv) = (width(end.x), width(end.y));
    if du == 0.0 && dv == 0.0 {
        return Some(());
    }
    let p = partials_over(cn, end.x, end.y, 1)?;
    let (s, su, sv) = (p.at(0, 0), p.at(1, 0), p.at(0, 1));
    let c = v3_sub(s, center);
    zcap[0] = zcap[0].max(c.x.mag());
    zcap[1] = zcap[1].max(c.y.mag());
    zcap[2] = zcap[2].max(c.z.mag());
    *open_length = *open_length + Ivl::from(v3_mag_l1(su)) * Ivl::from(du) + Ivl::from(v3_mag_l1(sv)) * Ivl::from(dv);

    let a = v_base.min(end.y.lo).min(end.y.hi);
    let b = v_base.max(end.y.lo).max(end.y.hi);
    let mut sum = Ivl::from(0.0);
    let mut stack = vec![(a, b, 0u32)];
    while let Some((s0, s1, depth)) = stack.pop() {
        if let Some(pv) = partials_over(cn, end.x, Ivl::new(s0, s1), 1) {
            let (sv_p, sv_u, sv_v) = (pv.at(0, 0), pv.at(1, 0), pv.at(0, 1));
            let g = v3_dot(v3_sub(sv_p, center), v3_cross(sv_u, sv_v)) / Ivl::from(3.0);
            sum = sum + Ivl::from(g.mag()) * (Ivl::from(s1) - Ivl::from(s0));
            continue;
        }
        let m = 0.5 * (s0 + s1);
        if depth >= 12 || !(s0 < m && m < s1) {
            return None;
        }
        stack.push((m, s1, depth + 1));
        stack.push((s0, m, depth + 1));
    }
    let green = Ivl::from(du) * Ivl::from(sum.hi);
    if !green.is_finite() {
        return None;
    }
    *fixed = *fixed + Ivl::new(-green.hi, green.hi);
    Some(())
}

// ---- Curved-face cells (FAST_ORDER = 3) & certified strips ------------------------------------

struct CurvedFaceData {
    cn: Nurbs,
    levels: Vec<f64>,
    sign: f64,
}

struct Piece {
    face: usize,
    cn: NurbsCurve,
    span: usize,
    dir: f64,
}

enum StripSide {
    Plane(PlaneFace, NurbsCurve),
    Curved(usize, NurbsCurve),
}

struct StripGeo {
    sides: [StripSide; 2],
}

#[derive(Clone, Copy)]
enum CellKind {
    Sweep { piece: usize, j: usize, whole: bool },
    Strip { strip: usize, spans: [usize; 2] },
}

#[derive(Clone, Copy)]
struct Cell {
    kind: CellKind,
    t: (f64, f64),
    s: (f64, f64),
    depth: u32,
    enc: Ivl,
    split_t: bool,
    settled: bool,
}

struct FastWork {
    center: V3<Ivl>,
    faces: Vec<CurvedFaceData>,
    pieces: Vec<Piece>,
    strips: Vec<StripGeo>,
    items: Vec<Cell>,
    alive: Vec<bool>,
    heap: BinaryHeap<(u64, Reverse<usize>)>,
    fixed: Ivl,
    max_cells: usize,
}

impl FastWork {
    fn add_curved_piece(&mut self, c_idx: usize, cn: NurbsCurve, dir: f64) -> Option<()> {
        let levels = self.faces.get(c_idx)?.levels.clone();
        for (sp, a, z) in curve_spans(&cn)? {
            if constant_u(&cn, sp) {
                continue;
            }
            let mid = curve_derivs_over(&cn, Ivl::from(0.5 * (a + z)), 0, Some(sp)).ok()?;
            let vc = mid.first()?.y.mid();
            let j_top = levels.iter().rposition(|&l| l <= vc).unwrap_or(0);
            let piece_idx = self.pieces.len();
            self.pieces.push(Piece { face: c_idx, cn: cn.clone(), span: sp, dir });
            for j in 0..=j_top {
                let whole = j < j_top;
                if !whole && levels.get(j).is_some_and(|&l| constant_v_at(&cn, sp, l)) {
                    continue;
                }
                self.push(Cell {
                    kind: CellKind::Sweep { piece: piece_idx, j, whole },
                    t: (a, z),
                    s: (0.0, 1.0),
                    depth: 0,
                    enc: IZ,
                    split_t: true,
                    settled: false,
                })?;
            }
        }
        Some(())
    }

    fn push(&mut self, mut it: Cell) -> Option<()> {
        if self.items.len() >= self.max_cells {
            return None;
        }
        let (enc, split_t) = match it.kind {
            CellKind::Sweep { piece, j, whole } => self.sweep_cell(piece, j, whole, it.t, it.s)?,
            CellKind::Strip { strip, spans } => {
                let (enc, settled) = self.strip_cell(strip, spans, it.t)?;
                it.settled = settled;
                (enc, true)
            }
        };
        if !enc.is_finite() {
            return None;
        }
        it.enc = enc;
        it.split_t = split_t;
        let idx = self.items.len();
        let w = width(enc);
        self.items.push(it);
        self.alive.push(true);
        if !it.settled && w > 0.0 {
            self.heap.push((w.to_bits(), Reverse(idx)));
        }
        Some(())
    }

    fn sweep_cell(&self, piece: usize, j: usize, whole: bool, t: (f64, f64), s: (f64, f64)) -> Option<(Ivl, bool)> {
        let p = self.pieces.get(piece)?;
        let fg = self.faces.get(p.face)?;
        let sign = Ivl::from(fg.sign * p.dir);
        let a = fg.levels.get(j).copied()?;
        let next = fg.levels.get(j + 1).copied();
        let (tc, sc) = (0.5 * (t.0 + t.1), 0.5 * (s.0 + s.1));
        let (xl, xh) = (Ivl::from(t.0) - Ivl::from(tc), Ivl::from(t.1) - Ivl::from(tc));
        let (yl, yh) = (Ivl::from(s.0) - Ivl::from(sc), Ivl::from(s.1) - Ivl::from(sc));
        let (hull_u, hull_v) = piece_hull(&p.cn, p.span);

        let series = |tt: Ivl, sg: Ivl, n: usize| -> Option<(Bs, Bs, Ivl, Ivl)> {
            let d = curve_derivs_over(&p.cn, tt, n, Some(p.span)).ok()?;
            let (u0, du) = curve_series(&d, 0, n);
            let (v0, vs) = curve_series(&d, 1, n);
            let (b0, bs) = match (whole, next) {
                (true, Some(top)) => (Ivl::from(top) - Ivl::from(a), Bs::zero()),
                (true, None) => return None,
                (false, _) => (v0 - Ivl::from(a), vs),
            };
            let mut dv = bs.scale(sg);
            dv.set(0, 1, b0);
            for kk in 1..n {
                dv.set(kk, 1, bs.at(kk, 0));
            }
            let u = Ivl::new(u0.lo.max(hull_u.lo), u0.hi.min(hull_u.hi));
            let vb = Ivl::from(a) + sg * b0;
            let true_v = match (whole, next) {
                (true, Some(top)) => Ivl::new(a, top),
                _ => Ivl::new(a.min(hull_v.lo), a.max(hull_v.hi)),
            };
            let v = Ivl::new(vb.lo.max(true_v.lo), vb.hi.min(true_v.hi));
            Some((du, dv, u, v))
        };

        let integrand = |pt: &Partials<Ivl>, du: &Bs, dv: &Bs, n: usize| -> Bs {
            let [xx, xy, xz] = compose_partial(pt, (0, 0), du, dv, n);
            let [sux, suy, suz] = compose_partial(pt, (1, 0), du, dv, n);
            let [svx, svy, svz] = compose_partial(pt, (0, 1), du, dv, n);
            let nx = suy.mul(&svz, n).sub(&suz.mul(&svy, n));
            let ny = suz.mul(&svx, n).sub(&sux.mul(&svz, n));
            let nz = sux.mul(&svy, n).sub(&suy.mul(&svx, n));
            let cx = xx.sub(&Bs::constant(self.center.x));
            let cy = xy.sub(&Bs::constant(self.center.y));
            let cz = xz.sub(&Bs::constant(self.center.z));
            let flux = cx.mul(&nx, n).add(&cy.mul(&ny, n)).add(&cz.mul(&nz, n)).scale(Ivl::from(1.0) / Ivl::from(3.0));
            let mut b = Bs::zero();
            for kk in 0..=n {
                b.set(kk, 0, dv.at(kk, 1));
            }
            flux.mul(&du.dx(n + 1), n).mul(&b, n).scale(Ivl::from(-1.0))
        };

        let tcell = Ivl::new(t.0, t.1);
        let scell = Ivl::new(s.0, s.1);
        let (du_c, dv_c, u_c, v_c) = series(tcell, scell, FAST_ORDER + 1)?;
        let Some((ku, kv)) = piece_of(&fg.cn, u_c, v_c) else {
            let (du1, dv1, u1, v1) = series(tcell, scell, 1)?;
            let pr = partials_over(&fg.cn, u1, v1, 1)?;
            let x = compose_partial(&pr, (0, 0), &du1, &dv1, 1);
            let f = integrand(&pr, &du1, &dv1, 0).at(0, 0);
            let area = (xh - xl) * (yh - yl);
            let [xx, xy, xz] = &x;
            let wt = (xh - xl).mag() * (Ivl::from(xx.at(1, 0).mag()) + Ivl::from(xy.at(1, 0).mag()) + Ivl::from(xz.at(1, 0).mag())).hi;
            let ws = (yh - yl).mag() * (Ivl::from(xx.at(0, 1).mag()) + Ivl::from(xy.at(0, 1).mag()) + Ivl::from(xz.at(0, 1).mag())).hi;
            let crosses_u = piece_of(&fg.cn, u1, Ivl::from(v1.mid())).is_none();
            return Some((sign * f * area, crosses_u || wt >= ws));
        };

        let (du_m, dv_m, u_m, v_m) = series(Ivl::from(tc), Ivl::from(sc), FAST_ORDER)?;
        let pr = piece_partials(&fg.cn, (ku, kv), u_c, v_c, FAST_ORDER + 1)?;
        let pm = piece_partials(&fg.cn, (ku, kv), u_m, v_m, FAST_ORDER)?;
        let fr = integrand(&pr, &du_c, &dv_c, FAST_ORDER);
        let fm = integrand(&pm, &du_m, &dv_m, FAST_ORDER - 1);

        let mx: Vec<Ivl> = (0..=FAST_ORDER).map(|i| moment(xl, xh, i)).collect();
        let my: Vec<Ivl> = (0..=FAST_ORDER).map(|i| moment(yl, yh, i)).collect();
        let ax: Vec<Ivl> = (0..=FAST_ORDER).map(|i| abs_moment(xl, xh, i)).collect();
        let ay: Vec<Ivl> = (0..=FAST_ORDER).map(|i| abs_moment(yl, yh, i)).collect();

        let mut sum = IZ;
        for d in 0..FAST_ORDER {
            for jj in 0..=d {
                let c = fm.at(d - jj, jj);
                if !is_zero(c) {
                    let m = mx.get(d - jj).copied()? * my.get(jj).copied()?;
                    sum = sum + c * m;
                }
            }
        }
        let (mut wt, mut ws) = (0.0_f64, 0.0_f64);
        for jj in 0..=FAST_ORDER {
            let i = FAST_ORDER - jj;
            let c = fr.at(i, jj);
            if is_zero(c) {
                continue;
            }
            let m = ax.get(i).copied()? * ay.get(jj).copied()?;
            let r = if i.is_multiple_of(2) && jj.is_multiple_of(2) { c * m } else { Ivl::new(-c.mag(), c.mag()) * m };
            if i > jj {
                wt += r.hi - r.lo;
            } else if jj > i {
                ws += r.hi - r.lo;
            }
            sum = sum + r;
        }
        Some((sign * sum, wt >= ws))
    }

    fn strip_side_series(&self, side: &StripSide, sp: usize, tt: Ivl, n: usize) -> Option<[Bs; 3]> {
        match side {
            StripSide::Plane(pf, nc) => {
                let d = curve_derivs_over(nc, tt, n, Some(sp)).ok()?;
                let mut out = [Bs::zero(); 3];
                for kk in 0..=n {
                    let dk = d.get(kk)?;
                    let inv = inverse_factorial(kk);
                    let pt = if kk == 0 { pf.point_at(dk.x, dk.y) } else { v3_add(v3_scale(pf.du, dk.x), v3_scale(pf.dv, dk.y)) };
                    let [ox, oy, oz] = &mut out;
                    ox.set(kk, 0, pt.x * inv);
                    oy.set(kk, 0, pt.y * inv);
                    oz.set(kk, 0, pt.z * inv);
                }
                Some(out)
            }
            StripSide::Curved(face_idx, nc) => {
                let fg = self.faces.get(*face_idx)?;
                let (hu, hv) = piece_hull(nc, sp);
                let d = curve_derivs_over(nc, tt, n, Some(sp)).ok()?;
                let (u0, du) = curve_series(&d, 0, n);
                let (v0, dv) = curve_series(&d, 1, n);
                let u = Ivl::new(u0.lo.max(hu.lo), u0.hi.min(hu.hi));
                let v = Ivl::new(v0.lo.max(hv.lo), v0.hi.min(hv.hi));
                let p = match piece_of(&fg.cn, u, v) {
                    Some(kk) => piece_partials(&fg.cn, kk, u, v, n)?,
                    None => partials_over(&fg.cn, u, v, n)?,
                };
                Some(compose_partial(&p, (0, 0), &du, &dv, n))
            }
        }
    }

    fn strip_cell(&self, strip: usize, spans: [usize; 2], t: (f64, f64)) -> Option<(Ivl, bool)> {
        let sg = self.strips.get(strip)?;
        let tc = 0.5 * (t.0 + t.1);
        let (xl, xh) = (Ivl::from(t.0) - Ivl::from(tc), Ivl::from(t.1) - Ivl::from(tc));
        let o1 = self.strip_side_series(&sg.sides[0], spans[0], Ivl::new(t.0, t.1), 1)?;
        let o2 = self.strip_side_series(&sg.sides[1], spans[1], Ivl::new(t.0, t.1), 1)?;
        let m1 = self.strip_side_series(&sg.sides[0], spans[0], Ivl::from(tc), 0)?;
        let m2 = self.strip_side_series(&sg.sides[1], spans[1], Ivl::from(tc), 0)?;

        let comp = |s: &[Bs; 3], i: usize| V3 { x: s[0].at(i, 0), y: s[1].at(i, 0), z: s[2].at(i, 0) };
        let p1 = comp(&o1, 0);
        let p2 = comp(&o2, 0);
        let dp1 = comp(&o1, 1);
        let dp2 = comp(&o2, 1);
        let d_slope = v3_sub(dp2, dp1);
        let speed = (Ivl::from(v3_mag_l1(dp1)) + Ivl::from(v3_mag_l1(d_slope))).hi;
        let zmax = (v3_norm_l2(v3_sub(p1, self.center)) / Ivl::from(3.0)).mag().max((v3_norm_l2(v3_sub(p2, self.center)) / Ivl::from(3.0)).mag());

        let dm = v3_sub(comp(&m2, 0), comp(&m1, 0));
        let d_range = v3_sub(p2, p1);
        let slope = v3_mag_l1(d_slope);
        let gap_range = Ivl::from(v3_mag_l1(d_range)) * (xh - xl);
        let gap_mean = Ivl::from(v3_mag_l1(dm)) * (xh - xl) + Ivl::from(slope) * abs_moment(xl, xh, 1);
        let gap = if gap_mean.hi < gap_range.hi { gap_mean } else { gap_range };

        let w = (Ivl::from(zmax) * Ivl::from(speed) * gap).hi;
        if !w.is_finite() {
            return None;
        }
        let least_sum = |d: V3<Ivl>| (Ivl::from(d.x.mig()) + Ivl::from(d.y.mig()) + Ivl::from(d.z.mig())).lo;
        let half = xl.mag().max(xh.mag());
        let least = (Ivl::from(least_sum(dm)) - Ivl::from(slope) * Ivl::from(half)).lo.max(0.0);
        let kept = (Ivl::from(least) * (xh - xl)).lo;
        let settled = kept + kept >= gap.hi;
        Some((Ivl::new(-w, w), settled))
    }

    fn total(&self) -> Ivl {
        let mut sum = self.fixed;
        for (it, &alive) in self.items.iter().zip(&self.alive) {
            if alive {
                sum = sum + it.enc;
            }
        }
        sum
    }

    fn solve_sign(&mut self) -> Option<bool> {
        let mut best = self.total();
        if best.lo > 0.0 {
            return Some(true);
        }
        if best.hi < 0.0 {
            return Some(false);
        }

        let mut steps = 0usize;
        while steps < MAX_REFINE_STEPS {
            let Some((_, Reverse(i))) = self.heap.pop() else {
                break;
            };
            let Some(it) = self.items.get(i).copied() else {
                continue;
            };
            if !self.alive.get(i).copied().unwrap_or(false) || it.settled || it.depth >= MAX_CELL_DEPTH {
                continue;
            }
            if let Some(slot) = self.alive.get_mut(i) {
                *slot = false;
            }
            let (a, b) = if it.split_t {
                let m = 0.5 * (it.t.0 + it.t.1);
                if !(it.t.0 < m && m < it.t.1) {
                    if let Some(slot) = self.alive.get_mut(i) {
                        *slot = true;
                    }
                    continue;
                }
                (Cell { t: (it.t.0, m), depth: it.depth + 1, ..it }, Cell { t: (m, it.t.1), depth: it.depth + 1, ..it })
            } else {
                let m = 0.5 * (it.s.0 + it.s.1);
                if !(it.s.0 < m && m < it.s.1) {
                    if let Some(slot) = self.alive.get_mut(i) {
                        *slot = true;
                    }
                    continue;
                }
                (Cell { s: (it.s.0, m), depth: it.depth + 1, ..it }, Cell { s: (m, it.s.1), depth: it.depth + 1, ..it })
            };
            self.push(a)?;
            self.push(b)?;
            steps += 1;
            if steps.is_multiple_of(16) || self.heap.is_empty() {
                let cur = self.total();
                let lo = best.lo.max(cur.lo);
                let hi = best.hi.min(cur.hi);
                if !(lo <= hi) {
                    return None;
                }
                best = Ivl::new(lo, hi);
                if best.lo > 0.0 {
                    return Some(true);
                }
                if best.hi < 0.0 {
                    return Some(false);
                }
            }
        }
        let cur = self.total();
        let lo = best.lo.max(cur.lo);
        let hi = best.hi.min(cur.hi);
        if lo <= hi && lo > 0.0 {
            Some(true)
        } else if lo <= hi && hi < 0.0 {
            Some(false)
        } else {
            None
        }
    }
}

fn plane_or_curved_side(face: &FacePrep, nc: NurbsCurve, curved_idx: Option<usize>) -> Option<StripSide> {
    match (&face.repr, curved_idx) {
        (FaceRepr::Plane(pf), _) => Some(StripSide::Plane(pf.clone(), nc)),
        (FaceRepr::Curved(_), Some(idx)) => Some(StripSide::Curved(idx, nc)),
        _ => None,
    }
}

fn curve_point_ivl(nc: &NurbsCurve, t: f64) -> Option<V3<Ivl>> {
    let d = curve_derivs_over(nc, Ivl::from(t), 0, None).ok()?;
    d.first().copied()
}

fn surface_point_ivl(repr: &FaceRepr, uv: [Ivl; 2]) -> Option<V3<Ivl>> {
    match repr {
        FaceRepr::Plane(pf) => Some(pf.point_at(uv[0], uv[1])),
        FaceRepr::Curved(cn) => Some(partials_over(cn, uv[0], uv[1], 0)?.at(0, 0)),
    }
}

fn strip_side_length(repr: &FaceRepr, nc: &NurbsCurve, t0: f64, t1: f64) -> Option<Ivl> {
    let d = curve_derivs_over(nc, Ivl::new(t0, t1), 1, None).ok()?;
    let p = d.first().copied()?;
    let dp = d.get(1).copied()?;
    let (su, sv) = match repr {
        FaceRepr::Plane(pf) => (pf.du, pf.dv),
        FaceRepr::Curved(cn) => {
            let pt = partials_over(cn, p.x, p.y, 1)?;
            (pt.at(1, 0), pt.at(0, 1))
        }
    };
    let speed = Ivl::from(v3_mag_l1(su)) * Ivl::from(dp.x.mag()) + Ivl::from(v3_mag_l1(sv)) * Ivl::from(dp.y.mag());
    let len = speed * (Ivl::from(t1) - Ivl::from(t0));
    len.is_finite().then_some(len)
}

/// Fast, certified volume-sign enclosure for closed shell `shell` of `record`, bounded to at most
/// `max_cells` total enclosure cells (seeding and refinement combined).
///
/// Returns `Some(true)` only when a certified interval enclosure proves the volume positive,
/// `Some(false)` only when it proves the volume negative, and `None` when inconclusive,
/// unsupported, or over `max_cells` so callers fall back to the full certified enclosure.
pub(crate) fn fast_shell_volume_positive(record: &Brep, shell: usize, max_cells: usize) -> Option<bool> {
    let Shell::Faces { faces: shell_faces, wires } = record.shells.get(shell)? else {
        return None;
    };
    if shell_faces.is_empty() || !wires.is_empty() {
        return None;
    }
    if !(record.tolerance.is_finite() && record.tolerance >= 0.0) {
        return None;
    }

    let mut seen_faces: HashSet<u32> = HashSet::new();
    let mut edge_uses: BTreeMap<u32, Vec<EdgeUsePrep>> = BTreeMap::new();
    let mut preps: Vec<FacePrep> = Vec::new();
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];

    for (face_pos, of) in shell_faces.iter().enumerate() {
        if !seen_faces.insert(of.face) {
            return None;
        }
        let face = record.faces.get(of.face as usize)?;
        let repr = build_face_repr(face)?;
        let mut face_u_hull = Ivl::new(f64::INFINITY, f64::NEG_INFINITY);
        let mut face_v_hull = face_u_hull;
        let mut loops_prep: Vec<Vec<Curve2Prep>> = Vec::new();
        let mut loop_pairs: Vec<([Ivl; 2], [Ivl; 2])> = Vec::new();

        for lp in &face.loops {
            match lp {
                Loop::Vertex { vertex } => {
                    let v = record.vertices.get(*vertex as usize)?;
                    if !(v.tolerance.is_finite() && v.tolerance >= 0.0) || !vec3_finite(p3(v.point)) {
                        return None;
                    }
                    update_bbox_pt(&mut bmin, &mut bmax, v.point);
                }
                Loop::Edges { edges } => {
                    if edges.is_empty() {
                        return None;
                    }
                    let mut loop_c2s = Vec::new();
                    let mut first_start: Option<[Ivl; 2]> = None;
                    let mut prev_end: Option<[Ivl; 2]> = None;

                    for oe in edges {
                        let edge = record.edges.get(oe.edge as usize)?;
                        if !(edge.tolerance.is_finite() && edge.tolerance >= 0.0) {
                            return None;
                        }
                        let v0 = record.vertices.get(edge.vertices[0] as usize)?;
                        let v1 = record.vertices.get(edge.vertices[1] as usize)?;
                        if !(v0.tolerance.is_finite()
                            && v0.tolerance >= 0.0
                            && v1.tolerance.is_finite()
                            && v1.tolerance >= 0.0
                            && vec3_finite(p3(v0.point))
                            && vec3_finite(p3(v1.point)))
                        {
                            return None;
                        }
                        update_bbox_pt(&mut bmin, &mut bmax, v0.point);
                        update_bbox_pt(&mut bmin, &mut bmax, v1.point);

                        let (nc, u_hull, v_hull) = nurbs_curve_from_curve2(&oe.pcurve)?;
                        face_u_hull = face_u_hull.hull(u_hull);
                        face_v_hull = face_v_hull.hull(v_hull);
                        let t0 = knot(&nc.u, nc.p as isize);
                        let t1 = knot(&nc.u, nc.n as isize);
                        let uv_t0 = eval_curve2_end(&nc, t0)?;
                        let uv_t1 = eval_curve2_end(&nc, t1)?;
                        let (start_uv, end_uv) = if oe.forward { (uv_t0, uv_t1) } else { (uv_t1, uv_t0) };
                        if first_start.is_none() {
                            first_start = Some(start_uv);
                        }
                        if let Some(prev) = prev_end {
                            loop_pairs.push((prev, start_uv));
                        }
                        prev_end = Some(end_uv);

                        let clamped_seg = curve2_clamped_segment(&oe.pcurve);
                        edge_uses.entry(oe.edge).or_default().push(EdgeUsePrep {
                            face_idx: face_pos,
                            forward_along_edge: oe.forward == of.forward,
                            nc: nc.clone(),
                            clamped_seg,
                        });
                        loop_c2s.push(Curve2Prep { nc, forward: oe.forward, clamped_seg, start_uv, end_uv });
                    }
                    if let (Some(prev), Some(first)) = (prev_end, first_start) {
                        loop_pairs.push((prev, first));
                    }
                    loops_prep.push(loop_c2s);
                }
            }
        }

        if !(face_u_hull.is_finite() && face_v_hull.is_finite()) {
            return None;
        }
        let uv_diag = solidcore::math::det::hypot(face_u_hull.hi - face_u_hull.lo, face_v_hull.hi - face_v_hull.lo).max(1.0);
        for (a, b) in loop_pairs {
            if (b[0] - a[0]).mag() > UV_CLOSURE_REL_LIMIT * uv_diag || (b[1] - a[1]).mag() > UV_CLOSURE_REL_LIMIT * uv_diag {
                return None;
            }
        }
        if let FaceRepr::Curved(cn) = &repr {
            // Check interior surface v-knots against the certified control-point v-hull.
            let v_knot_count = sorted_unique_knots(&cn.v).into_iter().filter(|&kv| kv > face_v_hull.lo && kv < face_v_hull.hi).count();
            if v_knot_count > MAX_V_KNOTS {
                return None;
            }
            for i in 0..cn.nu {
                for j in 0..cn.nv {
                    let idx = 4 * (i * cn.nv + j);
                    let w = cn.pw.get(idx + 3).copied()?;
                    if !(w > 0.0) {
                        return None;
                    }
                    let px = Ivl::from(cn.pw.get(idx).copied()?) / Ivl::from(w);
                    let py = Ivl::from(cn.pw.get(idx + 1).copied()?) / Ivl::from(w);
                    let pz = Ivl::from(cn.pw.get(idx + 2).copied()?) / Ivl::from(w);
                    let v = V3 { x: px, y: py, z: pz };
                    if !v3_ivl_finite(v) {
                        return None;
                    }
                    update_bbox_ivl(&mut bmin, &mut bmax, v);
                }
            }
        }
        preps.push(FacePrep { forward: of.forward, repr, u_hull: face_u_hull, v_hull: face_v_hull, loops: loops_prep });
    }

    if edge_uses.is_empty() {
        return None;
    }
    for uses in edge_uses.values() {
        let forward_n = uses.iter().filter(|u| u.forward_along_edge).count();
        let backward_n = uses.len().saturating_sub(forward_n);
        if forward_n == 0 || forward_n != backward_n {
            return None;
        }
    }
    if !(bmin.iter().all(|x| x.is_finite()) && bmax.iter().all(|x| x.is_finite())) {
        return None;
    }

    let center_arr = [0.5 * (bmin[0] + bmax[0]), 0.5 * (bmin[1] + bmax[1]), 0.5 * (bmin[2] + bmax[2])];
    if !center_arr.iter().all(|x| x.is_finite()) {
        return None;
    }
    let center = v3_ivl(center_arr);

    let mut fixed = IZ;
    let mut open_length = Ivl::from(0.0);
    let mut zcap = [0.0_f64; 3];
    let mut curved_map: Vec<Option<usize>> = (0..preps.len()).map(|_| None).collect();
    let mut curved_faces: Vec<CurvedFaceData> = Vec::new();

    for (idx, prep) in preps.iter().enumerate() {
        match &prep.repr {
            FaceRepr::Plane(pf) => {
                let v = enclose_planar_face(prep, pf, center, &mut fixed, &mut open_length, &mut zcap)?;
                fixed = fixed + v;
            }
            FaceRepr::Curved(cn) => {
                let mut levels = vec![prep.v_hull.lo];
                for x in sorted_unique_knots(&cn.v) {
                    if x > prep.v_hull.lo && x < prep.v_hull.hi && levels.last().is_some_and(|&l| x > l) {
                        levels.push(x);
                    }
                }
                let sign = if prep.forward { 1.0 } else { -1.0 };
                let c_idx = curved_faces.len();
                if let Some(slot) = curved_map.get_mut(idx) {
                    *slot = Some(c_idx);
                }
                curved_faces.push(CurvedFaceData { cn: cn.clone(), levels, sign });
            }
        }
    }

    let mut work = FastWork {
        center,
        faces: curved_faces,
        pieces: Vec::new(),
        strips: Vec::new(),
        items: Vec::new(),
        alive: Vec::new(),
        heap: BinaryHeap::new(),
        fixed,
        max_cells,
    };

    for (idx, prep) in preps.iter().enumerate() {
        let Some(c_idx) = curved_map.get(idx).copied().flatten() else {
            continue;
        };
        let FaceRepr::Curved(cn_surf) = &prep.repr else {
            continue;
        };
        let v_base = prep.v_hull.lo;
        for lp in &prep.loops {
            let mut prev_end: Option<V3<Ivl>> = None;
            let mut first_start: Option<V3<Ivl>> = None;
            for c2 in lp {
                let t0 = knot(&c2.nc.u, c2.nc.p as isize);
                let t1 = knot(&c2.nc.u, c2.nc.n as isize);
                let (pa, pz) = if c2.forward {
                    (curve_point_ivl(&c2.nc, t0)?, curve_point_ivl(&c2.nc, t1)?)
                } else {
                    (curve_point_ivl(&c2.nc, t1)?, curve_point_ivl(&c2.nc, t0)?)
                };
                if first_start.is_none() {
                    first_start = Some(pa);
                }
                if let Some(prev) = prev_end {
                    for end in [prev, pa] {
                        curved_rounding_gap(cn_surf, end, v_base, center, &mut work.fixed, &mut open_length, &mut zcap)?;
                    }
                    let (a, z) = ([prev.x.mid(), prev.y.mid()], [pa.x.mid(), pa.y.mid()]);
                    if a != z {
                        let seg = NurbsCurve { p: 1, n: 2, u: vec![0.0, 0.0, 1.0, 1.0], pw: vec![a[0], a[1], 0.0, 1.0, z[0], z[1], 0.0, 1.0] };
                        open_length = open_length + strip_side_length(&prep.repr, &seg, 0.0, 1.0)?;
                        work.add_curved_piece(c_idx, seg, 1.0)?;
                    }
                }
                prev_end = Some(pz);
                let dir = if c2.forward { 1.0 } else { -1.0 };
                work.add_curved_piece(c_idx, c2.nc.clone(), dir)?;
            }
            if let (Some(prev), Some(first)) = (prev_end, first_start) {
                for end in [prev, first] {
                    curved_rounding_gap(cn_surf, end, v_base, center, &mut work.fixed, &mut open_length, &mut zcap)?;
                }
                let (a, z) = ([prev.x.mid(), prev.y.mid()], [first.x.mid(), first.y.mid()]);
                if a != z {
                    let seg = NurbsCurve { p: 1, n: 2, u: vec![0.0, 0.0, 1.0, 1.0], pw: vec![a[0], a[1], 0.0, 1.0, z[0], z[1], 0.0, 1.0] };
                    open_length = open_length + strip_side_length(&prep.repr, &seg, 0.0, 1.0)?;
                    work.add_curved_piece(c_idx, seg, 1.0)?;
                }
            }
        }
    }

    for (&edge_id, uses) in &edge_uses {
        let edge = record.edges.get(edge_id as usize)?;
        let (fwd, bwd): (Vec<&EdgeUsePrep>, Vec<&EdgeUsePrep>) = uses.iter().partition(|u| u.forward_along_edge);
        if fwd.len() != bwd.len() || fwd.is_empty() {
            return None;
        }
        for (a, b) in fwd.into_iter().zip(bwd) {
            let prep_a = preps.get(a.face_idx)?;
            let prep_b = preps.get(b.face_idx)?;
            let range = |nc: &NurbsCurve| (knot(&nc.u, nc.p as isize), knot(&nc.u, nc.n as isize));
            let (ra, rb) = (range(&a.nc), range(&b.nc));

            if let (FaceRepr::Plane(pa), FaceRepr::Plane(pb), Some((a0, a1)), Some((b0, b1))) =
                (&prep_a.repr, &prep_b.repr, a.clamped_seg, b.clamped_seg)
                && ra == rb
                && matches!(edge.parameters(), Curve::Line { .. })
            {
                let p1_0 = pa.point_at(Ivl::from(a0[0]), Ivl::from(a0[1]));
                let p1_1 = pa.point_at(Ivl::from(a1[0]), Ivl::from(a1[1]));
                let p2_0 = pb.point_at(Ivl::from(b0[0]), Ivl::from(b0[1]));
                let p2_1 = pb.point_at(Ivl::from(b1[0]), Ivl::from(b1[1]));
                let d0 = v3_mag_l1(v3_sub(p2_0, p1_0));
                let d1 = v3_mag_l1(v3_sub(p2_1, p1_1));
                let max_d = d0.max(d1);
                let speed = (Ivl::from(v3_mag_l1(v3_sub(p1_1, p1_0))) + Ivl::from(d0) + Ivl::from(d1)).hi;
                let zmax =
                    [p1_0, p1_1, p2_0, p2_1].into_iter().map(|p| (v3_norm_l2(v3_sub(p, center)) / Ivl::from(3.0)).mag()).fold(0.0_f64, f64::max);
                let w = (Ivl::from(zmax) * Ivl::from(speed) * Ivl::from(max_d)).hi;
                if !w.is_finite() {
                    return None;
                }
                work.fixed = work.fixed + Ivl::new(-w, w);
                continue;
            }

            let (t0, t1) = (ra.0.max(rb.0), ra.1.min(rb.1));
            if !(t0 < t1) {
                return None;
            }
            for (side_prep, nc, (lo, hi)) in [(prep_a, &a.nc, ra), (prep_b, &b.nc, rb)] {
                for (x0, x1) in [(lo, t0), (t1, hi)] {
                    if x0 < x1 {
                        open_length = open_length + strip_side_length(&side_prep.repr, nc, x0, x1)?;
                    }
                }
            }
            for t in [t0, t1] {
                let ua = eval_curve2_end(&a.nc, t)?;
                let ub = eval_curve2_end(&b.nc, t)?;
                let pa = surface_point_ivl(&prep_a.repr, ua)?;
                let pb = surface_point_ivl(&prep_b.repr, ub)?;
                open_length = open_length + Ivl::from(v3_mag_l1(v3_sub(pb, pa)));
                for q in [pa, pb] {
                    let c = v3_sub(q, center);
                    zcap[0] = zcap[0].max(c.x.mag());
                    zcap[1] = zcap[1].max(c.y.mag());
                    zcap[2] = zcap[2].max(c.z.mag());
                }
            }

            let mut cuts = vec![t0, t1];
            for nc in [&a.nc, &b.nc] {
                for &x in &nc.u {
                    if x > t0 && x < t1 {
                        cuts.push(x);
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
            if cuts.len() > MAX_CURVE_SPANS {
                return None;
            }

            let strip_idx = work.strips.len();
            let s0 = plane_or_curved_side(prep_a, a.nc.clone(), curved_map.get(a.face_idx).copied().flatten())?;
            let s1 = plane_or_curved_side(prep_b, b.nc.clone(), curved_map.get(b.face_idx).copied().flatten())?;
            work.strips.push(StripGeo { sides: [s0, s1] });

            for (x0, x1) in cuts.iter().copied().zip(cuts.iter().copied().skip(1)) {
                if !(x0 < x1) {
                    continue;
                }
                let tm = 0.5 * (x0 + x1);
                let sp0 = span(&a.nc.u, a.nc.p, a.nc.n, tm);
                let sp1 = span(&b.nc.u, b.nc.p, b.nc.n, tm);
                work.push(Cell {
                    kind: CellKind::Strip { strip: strip_idx, spans: [sp0, sp1] },
                    t: (x0, x1),
                    s: (0.0, 1.0),
                    depth: 0,
                    enc: IZ,
                    split_t: true,
                    settled: false,
                })?;
            }
        }
    }

    let l = open_length.hi;
    let reach = V3 {
        x: Ivl::new(-(Ivl::from(zcap[0]) + Ivl::from(l)).hi, (Ivl::from(zcap[0]) + Ivl::from(l)).hi),
        y: Ivl::new(-(Ivl::from(zcap[1]) + Ivl::from(l)).hi, (Ivl::from(zcap[1]) + Ivl::from(l)).hi),
        z: Ivl::new(-(Ivl::from(zcap[2]) + Ivl::from(l)).hi, (Ivl::from(zcap[2]) + Ivl::from(l)).hi),
    };
    let phi = (v3_norm_l2(reach) / Ivl::from(3.0)).mag();
    let cap = Ivl::from(phi) * Ivl::from(l) * Ivl::from(l) / Ivl::from(4.0);
    if !cap.is_finite() {
        return None;
    }
    work.fixed = work.fixed + Ivl::new(-cap.hi, cap.hi);
    work.solve_sign()
}
