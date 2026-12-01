//! Fast, sound common-case volume-sign check for a closed B-rep shell.
//!
//! Computes the centred divergence-theorem flux of `F(p) = (p - c) / 3` directly on a
//! [`solidcore_record::brep::Brep`] shell without building a kernel `Brep` or Taylor-model
//! interval enclosures, while tracking conservative quadrature, edge/loop-gap, and
//! floating-point error bounds. Returns `Some(true)` only when the shell is proved positive
//! beyond every bound, `Some(false)` only when proved negative beyond every bound, and `None`
//! when inconclusive so callers fall back to the certified interval enclosure.

use std::collections::{BTreeMap, HashSet};

use solidcore::Vec3;
use solidcore::eval as k;
use solidcore_convert as c;
use solidcore_record::brep::{Brep, Curve, Curve2, Face, Loop, Shell, Surface};

const KRONROD_CENTER: (f64, f64) = (0.450_916_538_658_474_142_345_110_087_045_571, 8.0 / 9.0);
const KRONROD_OFF: [(f64, f64, f64); 3] = [
    (0.434_243_749_346_802_558_002_071_502_844_628, 0.401_397_414_775_962_222_905_051_818_618_432, 0.0),
    (0.774_596_669_241_483_377_035_853_079_956_480, 0.268_488_089_868_333_440_728_569_280_666_710, 5.0 / 9.0),
    (0.960_491_268_708_020_283_423_507_092_629_080, 0.104_656_226_026_467_265_193_823_857_192_073, 0.0),
];

const MAX_CURVE_SPANS: usize = 256;
const MAX_V_KNOTS: usize = 64;
const MAX_FAST_SURFACE_EVALS: usize = 1_000_000;
const MAX_U_DEPTH: u32 = 4;
const MAX_V_DEPTH: u32 = 3;
const UV_CLOSURE_REL_LIMIT: f64 = 1e-4;

fn p3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn vec3_finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

fn max_abs_coord(v: Vec3) -> f64 {
    v.x.abs().max(v.y.abs()).max(v.z.abs())
}

fn update_bbox(bmin: &mut [f64; 3], bmax: &mut [f64; 3], p: Vec3) {
    bmin[0] = bmin[0].min(p.x);
    bmin[1] = bmin[1].min(p.y);
    bmin[2] = bmin[2].min(p.z);
    bmax[0] = bmax[0].max(p.x);
    bmax[1] = bmax[1].max(p.y);
    bmax[2] = bmax[2].max(p.z);
}

enum FaceGeom {
    Plane { origin: Vec3, du: Vec3, dv: Vec3, normal: Vec3 },
    Curved { eval: k::SurfaceEval, v_knots: Vec<f64> },
}

impl FaceGeom {
    fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        if !(uv[0].is_finite() && uv[1].is_finite()) {
            return None;
        }
        let p = match self {
            FaceGeom::Plane { origin, du, dv, .. } => *origin + *du * uv[0] + *dv * uv[1],
            FaceGeom::Curved { eval, .. } => eval.point(uv)?,
        };
        vec3_finite(p).then_some(p)
    }
}

struct FacePrep {
    face_index: u32,
    forward: bool,
    geom: FaceGeom,
    uv_min: [f64; 2],
    uv_max: [f64; 2],
}

struct EdgeStats {
    along: usize,
    against: usize,
    mid_point: Option<Vec3>,
    max_gap: f64,
    length: f64,
    has_length: bool,
}

fn unique_ascending_knots(knots: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for &x in knots {
        if x.is_finite() && out.last().is_none_or(|&prev| x > prev) {
            out.push(x);
        }
    }
    out
}

fn surface_v_knots(surface: &Surface) -> Option<Vec<f64>> {
    match surface {
        Surface::Spline { v_knots, points, .. } => {
            if points.is_empty() {
                return None;
            }
            Some(unique_ascending_knots(v_knots))
        }
        Surface::RationalSpline { v_knots, homogeneous, .. } => {
            if homogeneous.is_empty() {
                return None;
            }
            Some(unique_ascending_knots(v_knots))
        }
        Surface::Cylinder { .. } | Surface::Cone { .. } | Surface::Sphere { .. } | Surface::Torus { .. } | Surface::PlacedRevolution { .. } => {
            Some(Vec::new())
        }
        Surface::Plane { .. } | Surface::PlaneThrough { .. } | Surface::BallPatch { .. } | Surface::Blend { .. } | Surface::Sweep { .. } => None,
    }
}

fn build_face_geom(face: &Face) -> Option<FaceGeom> {
    match face.parameters() {
        Surface::Plane { origin, u_axis, v_axis } => {
            let origin = p3(*origin);
            let du = p3(*u_axis);
            let dv = p3(*v_axis);
            let normal = du.cross(dv);
            let n_len = normal.length();
            (vec3_finite(origin) && vec3_finite(normal) && n_len > 0.0).then_some(FaceGeom::Plane { origin, du, dv, normal })
        }
        Surface::PlaneThrough { origin, u_point, v_point } => {
            let origin = p3(*origin);
            let du = p3(*u_point) - origin;
            let dv = p3(*v_point) - origin;
            let normal = du.cross(dv);
            let n_len = normal.length();
            (vec3_finite(origin) && vec3_finite(normal) && n_len > 0.0).then_some(FaceGeom::Plane { origin, du, dv, normal })
        }
        other => {
            let v_knots = surface_v_knots(other)?;
            let k_surf = c::surface(other).ok()?;
            let eval = k::SurfaceEval::new(&k_surf).ok()?;
            Some(FaceGeom::Curved { eval, v_knots })
        }
    }
}

fn curve2_constant_u(c: &Curve2) -> bool {
    match c {
        Curve2::Spline { points, .. } => {
            let Some(&[u0, _]) = points.first() else {
                return false;
            };
            points.iter().all(|p| p[0] == u0)
        }
        Curve2::RationalSpline { homogeneous, .. } => {
            let Some(&[u0w, _, w0]) = homogeneous.first() else {
                return false;
            };
            w0 > 0.0 && homogeneous.iter().all(|h| h[0] == u0w && h[2] == w0)
        }
    }
}

/// If `c` is a clamped degree-1 2-point segment, returns its exact `[start, end]` endpoints.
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

fn curve2_spans(c: &Curve2) -> Option<(Vec<[f64; 2]>, bool, bool)> {
    let [t0, t1] = c.interval()?;
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    let (knots, count, rational) = match c {
        Curve2::Spline { knots, points } => (knots, points.len(), false),
        Curve2::RationalSpline { knots, homogeneous } => (knots, homogeneous.len(), true),
    };
    let degree = knots.len().checked_sub(count.checked_add(1)?)?;
    let linear = !rational && degree == 1;
    let mut spans = Vec::new();
    for (a, b) in knots.iter().copied().zip(knots.iter().copied().skip(1)) {
        if a < b && b > t0 && a < t1 {
            let lo = a.max(t0);
            let hi = b.min(t1);
            if lo < hi {
                spans.push([lo, hi]);
                if spans.len() > MAX_CURVE_SPANS {
                    return None;
                }
            }
        }
    }
    if spans.is_empty() {
        spans.push([t0, t1]);
    }
    Some((spans, linear, curve2_constant_u(c)))
}

fn estimate_edge_length(edge: &solidcore_record::brep::Edge, p0: Vec3, pm: Vec3, p1: Vec3) -> Option<f64> {
    let [t0, t1] = edge.interval;
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return None;
    }
    if matches!(edge.parameters(), Curve::Line { .. }) {
        let len = p0.distance(p1);
        return len.is_finite().then_some(len);
    }
    if let Ok(k_curve) = c::curve(edge.parameters())
        && let Ok(eval) = k::CurveEval::new(&k_curve)
    {
        const SAMPLES: usize = 8;
        if let Some(mut prev) = eval.point(t0) {
            let mut chord = 0.0;
            let mut ok = true;
            for step in 1..=SAMPLES {
                let t = if step == SAMPLES { t1 } else { t0 + (t1 - t0) * (step as f64 / SAMPLES as f64) };
                if let Some(cur) = eval.point(t) {
                    chord += prev.distance(cur);
                    prev = cur;
                } else {
                    ok = false;
                    break;
                }
            }
            if ok {
                let bound = 2.0 * chord;
                if bound.is_finite() {
                    return Some(bound);
                }
            }
        }
    }
    let fallback = 4.0 * (p0.distance(pm) + pm.distance(p1));
    fallback.is_finite().then_some(fallback)
}

/// Evaluates 7-point Gauss-Kronrod `(G3, K7)` on `[a, b]` (`a < b`).
/// `f(t)` returns `(integrand_value, extra_error_at_t)`.
/// Returns `(k7_integral, |k7 - g3| + integrated_extra_error, integral_of_|f|)`.
fn kronrod7(f: &mut impl FnMut(f64) -> Option<(f64, f64)>, a: f64, b: f64) -> Option<(f64, f64, f64)> {
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let (fc, ec) = f(mid)?;
    let (wk0, wg0) = KRONROD_CENTER;
    let mut k7 = wk0 * fc;
    let mut g3 = wg0 * fc;
    let mut extra = wk0 * ec;
    let mut abs_sum = wk0 * fc.abs();
    for (node, wk, wg) in KRONROD_OFF {
        let dx = half * node;
        let (fm, em) = f(mid - dx)?;
        let (fp, ep) = f(mid + dx)?;
        let sum_f = fm + fp;
        k7 += wk * sum_f;
        g3 += wg * sum_f;
        extra += wk * (em + ep);
        abs_sum += wk * (fm.abs() + fp.abs());
    }
    let k7_val = k7 * half;
    let g3_val = g3 * half;
    let err = (k7_val - g3_val).abs() + extra * half.abs();
    let abs_val = abs_sum * half.abs();
    (k7_val.is_finite() && err.is_finite() && abs_val.is_finite()).then_some((k7_val, err, abs_val))
}

fn integrate_kronrod(f: &mut impl FnMut(f64) -> Option<(f64, f64)>, a: f64, b: f64, max_depth: u32) -> Option<(f64, f64, f64)> {
    let mut stack = vec![(a, b, 0u32)];
    let (mut total, mut total_err, mut total_abs) = (0.0, 0.0, 0.0);
    while let Some((x0, x1, depth)) = stack.pop() {
        let (val, err, abs_val) = kronrod7(f, x0, x1)?;
        let mid = 0.5 * (x0 + x1);
        if depth < max_depth && x0 < mid && mid < x1 && err > 1e-4 * abs_val.max(1e-12) {
            stack.push((mid, x1, depth + 1));
            stack.push((x0, mid, depth + 1));
        } else {
            total += val;
            total_err += err;
            total_abs += abs_val;
        }
    }
    (total.is_finite() && total_err.is_finite() && total_abs.is_finite()).then_some((total, total_err, total_abs))
}

/// Pair version of [`kronrod7`] integrating `(primary_integrand, area_integrand, primary_extra_err)`.
fn kronrod7_pair(f: &mut impl FnMut(f64) -> Option<(f64, f64, f64)>, a: f64, b: f64) -> Option<(f64, f64, f64, f64)> {
    let mid = 0.5 * (a + b);
    let half = 0.5 * (b - a);
    let (fc, ac, ec) = f(mid)?;
    let (wk0, wg0) = KRONROD_CENTER;
    let mut k7 = wk0 * fc;
    let mut g3 = wg0 * fc;
    let mut k7_a = wk0 * ac;
    let mut extra = wk0 * ec;
    let mut abs_sum = wk0 * fc.abs();
    for (node, wk, wg) in KRONROD_OFF {
        let dx = half * node;
        let (fm, am, em) = f(mid - dx)?;
        let (fp, ap, ep) = f(mid + dx)?;
        let sum_f = fm + fp;
        k7 += wk * sum_f;
        g3 += wg * sum_f;
        k7_a += wk * (am + ap);
        extra += wk * (em + ep);
        abs_sum += wk * (fm.abs() + fp.abs());
    }
    let k7_val = k7 * half;
    let g3_val = g3 * half;
    let area_val = k7_a * half;
    let err = (k7_val - g3_val).abs() + extra * half.abs();
    let abs_val = abs_sum * half.abs();
    (k7_val.is_finite() && area_val.is_finite() && err.is_finite() && abs_val.is_finite()).then_some((k7_val, err, abs_val, area_val))
}

fn integrate_kronrod_pair(f: &mut impl FnMut(f64) -> Option<(f64, f64, f64)>, a: f64, b: f64, max_depth: u32) -> Option<(f64, f64, f64, f64)> {
    let mut stack = vec![(a, b, 0u32)];
    let (mut total, mut total_err, mut total_abs, mut total_area) = (0.0, 0.0, 0.0, 0.0);
    while let Some((x0, x1, depth)) = stack.pop() {
        let (val, err, abs_val, area) = kronrod7_pair(f, x0, x1)?;
        let mid = 0.5 * (x0 + x1);
        if depth < max_depth && x0 < mid && mid < x1 && err > 1e-4 * abs_val.max(1e-12) {
            stack.push((mid, x1, depth + 1));
            stack.push((x0, mid, depth + 1));
        } else {
            total += val;
            total_err += err;
            total_abs += abs_val;
            total_area += area;
        }
    }
    (total.is_finite() && total_err.is_finite() && total_abs.is_finite() && total_area.is_finite())
        .then_some((total, total_err, total_abs, total_area))
}

/// Integrates a planar face's signed volume, error bound, absolute flux, and area.
#[allow(clippy::too_many_arguments)]
fn integrate_planar_face(
    face: &Face,
    prep: &FacePrep,
    origin: Vec3,
    du: Vec3,
    dv: Vec3,
    normal: Vec3,
    center: Vec3,
    uv_gap_3d_bound: &mut f64,
    r_max: &mut f64,
    max_coord: &mut f64,
) -> Option<(f64, f64, f64, f64)> {
    let uc = 0.5 * (prep.uv_min[0] + prep.uv_max[0]);
    let vc = 0.5 * (prep.uv_min[1] + prep.uv_max[1]);
    let u_half = 0.5 * (prep.uv_max[0] - prep.uv_min[0]);
    let v_half = 0.5 * (prep.uv_max[1] - prep.uv_min[1]);
    let pc = origin + du * uc + dv * vc;
    let n_len = normal.length();
    let face_sign = if prep.forward { 1.0 } else { -1.0 };
    let height_n = (pc - center).dot(normal) / 3.0;
    if !(height_n.is_finite() && n_len.is_finite() && n_len > 0.0) {
        return None;
    }

    let mut area_uv = 0.0;
    let mut abs_area_uv = 0.0;
    let mut quad_err_uv = 0.0;

    for lp in &face.loops {
        let Loop::Edges { edges } = lp else {
            continue;
        };
        if edges.is_empty() {
            continue;
        }
        let mut first_start: Option<[f64; 2]> = None;
        let mut prev_end: Option<[f64; 2]> = None;
        for oe in edges {
            let sign = if oe.forward { 1.0 } else { -1.0 };
            let k_pc = c::curve2(&oe.pcurve);
            let [t0, t1] = oe.pcurve.interval()?;
            let uv_t0 = k::pcurve::eval(&k_pc, t0)?;
            let uv_t1 = k::pcurve::eval(&k_pc, t1)?;
            let (uv_start, uv_end) = if oe.forward { (uv_t0, uv_t1) } else { (uv_t1, uv_t0) };

            if first_start.is_none() {
                first_start = Some(uv_start);
            }
            if let Some(prev) = prev_end
                && prev != uv_start
            {
                let seg = 0.5 * ((prev[0] - uc) * (uv_start[1] - vc) - (prev[1] - vc) * (uv_start[0] - uc));
                area_uv += seg;
                abs_area_uv += seg.abs();
                let p_prev = origin + du * prev[0] + dv * prev[1];
                let p_curr = origin + du * uv_start[0] + dv * uv_start[1];
                let gap = p_prev.distance(p_curr);
                *uv_gap_3d_bound += gap + 0.25 * gap * gap;
            }
            prev_end = Some(uv_end);

            if let Some((a, b)) = curve2_clamped_segment(&oe.pcurve) {
                let seg = 0.5 * sign * ((a[0] - uc) * (b[1] - vc) - (a[1] - vc) * (b[0] - uc));
                area_uv += seg;
                abs_area_uv += seg.abs();
                continue;
            }

            let (spans, linear, _) = curve2_spans(&oe.pcurve)?;
            for [sa, sb] in spans {
                if linear {
                    let pa = k::pcurve::eval(&k_pc, sa)?;
                    let pb = k::pcurve::eval(&k_pc, sb)?;
                    let seg = 0.5 * sign * ((pa[0] - uc) * (pb[1] - vc) - (pa[1] - vc) * (pb[0] - uc));
                    area_uv += seg;
                    abs_area_uv += seg.abs();
                } else {
                    let mut integrand = |t: f64| -> Option<(f64, f64)> {
                        let ([u, v], [dudt, dvdt]) = k::pcurve::eval_d1(&k_pc, t)?;
                        let p = origin + du * u + dv * v;
                        *r_max = r_max.max(p.distance(center));
                        *max_coord = max_coord.max(max_abs_coord(p));
                        let val = 0.5 * sign * ((u - uc) * dvdt - (v - vc) * dudt);
                        val.is_finite().then_some((val, 0.0))
                    };
                    let (val, err, abs_val) = integrate_kronrod(&mut integrand, sa, sb, MAX_U_DEPTH)?;
                    area_uv += val;
                    abs_area_uv += abs_val;
                    quad_err_uv += err;
                }
            }
        }
        if let (Some(prev), Some(first)) = (prev_end, first_start)
            && prev != first
        {
            let seg = 0.5 * ((prev[0] - uc) * (first[1] - vc) - (prev[1] - vc) * (first[0] - uc));
            area_uv += seg;
            abs_area_uv += seg.abs();
            let p_prev = origin + du * prev[0] + dv * prev[1];
            let p_curr = origin + du * first[0] + dv * first[1];
            let gap = p_prev.distance(p_curr);
            *uv_gap_3d_bound += gap + 0.25 * gap * gap;
        }
    }

    let orth_err = (du.dot(normal).abs() * u_half + dv.dot(normal).abs() * v_half) / 3.0 * abs_area_uv;
    let vol = face_sign * height_n * area_uv;
    let err = height_n.abs() * quad_err_uv + orth_err;
    let abs_flux = height_n.abs() * abs_area_uv;
    let area = n_len * area_uv.abs();
    (vol.is_finite() && err.is_finite() && abs_flux.is_finite() && area.is_finite()).then_some((vol, err, abs_flux, area))
}

/// Evaluates `G(u, v) = ∫_{v_base}^v (1/3)(S(u, s) - c)·(S_u × S_v) ds` and `A(u, v) = ∫_{v_base}^v |S_u × S_v| ds`,
/// returning `(G, G_err, A)`.
#[allow(clippy::too_many_arguments)]
fn eval_v_integral(
    eval: &k::SurfaceEval,
    v_knots: &[f64],
    v_base: f64,
    u: f64,
    v: f64,
    center: Vec3,
    r_max: &mut f64,
    max_coord: &mut f64,
    eval_count: &mut usize,
) -> Option<(f64, f64, f64)> {
    if (v - v_base).abs() == 0.0 {
        return Some((0.0, 0.0, 0.0));
    }
    let (a_end, b_end, dir_v) = if v >= v_base { (v_base, v, 1.0) } else { (v, v_base, -1.0) };

    let mut cuts = vec![a_end];
    for &k_v in v_knots {
        if k_v > a_end && k_v < b_end {
            cuts.push(k_v);
        }
    }
    cuts.push(b_end);

    let (mut g_total, mut g_err_total, mut area_total) = (0.0, 0.0, 0.0);
    for (va, vb) in cuts.iter().copied().zip(cuts.iter().copied().skip(1)) {
        if !(va < vb) {
            continue;
        }
        let mut stack = vec![(va, vb, 0u32)];
        while let Some((s0, s1, depth)) = stack.pop() {
            if *eval_count + 7 > MAX_FAST_SURFACE_EVALS {
                return None;
            }
            let mid = 0.5 * (s0 + s1);
            let half = 0.5 * (s1 - s0);
            let mut sample = |s: f64| -> Option<(f64, f64)> {
                *eval_count += 1;
                let (p, su, sv) = eval.derivs(u, s)?;
                let n = su.cross(sv);
                let g = (p - center).dot(n) / 3.0;
                let n_len = n.length();
                if !(vec3_finite(p) && g.is_finite() && n_len.is_finite()) {
                    return None;
                }
                *r_max = r_max.max(p.distance(center));
                *max_coord = max_coord.max(max_abs_coord(p));
                Some((g, n_len))
            };
            let (gc, ac) = sample(mid)?;
            let (wk0, wg0) = KRONROD_CENTER;
            let mut k7_g = wk0 * gc;
            let mut g3_g = wg0 * gc;
            let mut k7_a = wk0 * ac;
            let mut abs_g = wk0 * gc.abs();
            for (node, wk, wg) in KRONROD_OFF {
                let dx = half * node;
                let (gm, am) = sample(mid - dx)?;
                let (gp, ap) = sample(mid + dx)?;
                k7_g += wk * (gm + gp);
                g3_g += wg * (gm + gp);
                k7_a += wk * (am + ap);
                abs_g += wk * (gm.abs() + gp.abs());
            }
            let val_g = k7_g * half;
            let err_g = (val_g - g3_g * half).abs();
            let abs_val_g = abs_g * half;
            let val_a = k7_a * half;
            if depth < MAX_V_DEPTH && s0 < mid && mid < s1 && err_g > 1e-4 * abs_val_g.max(1e-12) {
                stack.push((mid, s1, depth + 1));
                stack.push((s0, mid, depth + 1));
            } else {
                g_total += dir_v * val_g;
                g_err_total += err_g;
                area_total += dir_v * val_a;
            }
        }
    }
    (g_total.is_finite() && g_err_total.is_finite() && area_total.is_finite()).then_some((g_total, g_err_total, area_total))
}

/// Integrates a curved face's signed volume, error bound, absolute flux, and area.
#[allow(clippy::too_many_arguments)]
struct GapEval<'a> {
    eval: &'a k::SurfaceEval,
    v_knots: &'a [f64],
    v_base: f64,
    face_sign: f64,
    center: Vec3,
}

fn integrate_uv_gap(
    ctx: &GapEval<'_>,
    r_max: &mut f64,
    max_coord: &mut f64,
    eval_count: &mut usize,
    a: [f64; 2],
    b: [f64; 2],
) -> Option<(f64, f64, f64, f64)> {
    let du = b[0] - a[0];
    let dv = b[1] - a[1];
    if du == 0.0 {
        return Some((0.0, 0.0, 0.0, 0.0));
    }
    let mut f = |s: f64| -> Option<(f64, f64, f64)> {
        let u = a[0] + s * du;
        let v = a[1] + s * dv;
        let (g_int, g_err, a_int) = eval_v_integral(ctx.eval, ctx.v_knots, ctx.v_base, u, v, ctx.center, r_max, max_coord, eval_count)?;
        Some((-ctx.face_sign * g_int * du, -a_int * du, du.abs() * g_err))
    };
    kronrod7_pair(&mut f, 0.0, 1.0)
}

fn integrate_curved_face(
    face: &Face,
    prep: &FacePrep,
    eval: &k::SurfaceEval,
    v_knots: &[f64],
    center: Vec3,
    uv_gap_3d_bound: &mut f64,
    r_max: &mut f64,
    max_coord: &mut f64,
    eval_count: &mut usize,
) -> Option<(f64, f64, f64, f64)> {
    let v_base = prep.uv_min[1];
    let face_sign = if prep.forward { 1.0 } else { -1.0 };
    let gap_ctx = GapEval { eval, v_knots, v_base, face_sign, center };

    let mut vol_sum = 0.0;
    let mut err_sum = 0.0;
    let mut abs_sum = 0.0;
    let mut area_signed = 0.0;

    for lp in &face.loops {
        let Loop::Edges { edges } = lp else {
            continue;
        };
        if edges.is_empty() {
            continue;
        }
        let mut first_start: Option<[f64; 2]> = None;
        let mut prev_end: Option<[f64; 2]> = None;
        for oe in edges {
            let edge_sign = if oe.forward { 1.0 } else { -1.0 };
            let sign = face_sign * edge_sign;
            let k_pc = c::curve2(&oe.pcurve);
            let [t0, t1] = oe.pcurve.interval()?;
            let uv_t0 = k::pcurve::eval(&k_pc, t0)?;
            let uv_t1 = k::pcurve::eval(&k_pc, t1)?;
            let (uv_start, uv_end) = if oe.forward { (uv_t0, uv_t1) } else { (uv_t1, uv_t0) };

            if first_start.is_none() {
                first_start = Some(uv_start);
            }
            if let Some(prev) = prev_end
                && prev != uv_start
            {
                let p_prev = eval.point(prev)?;
                let p_curr = eval.point(uv_start)?;
                let gap = p_prev.distance(p_curr);
                *uv_gap_3d_bound += gap + 0.25 * gap * gap;
                let (val, err, abs_val, area) = integrate_uv_gap(&gap_ctx, r_max, max_coord, eval_count, prev, uv_start)?;
                vol_sum += val;
                err_sum += err;
                abs_sum += abs_val;
                area_signed += area;
            }
            prev_end = Some(uv_end);

            let (spans, _, const_u) = curve2_spans(&oe.pcurve)?;
            if const_u {
                continue;
            }
            for [sa, sb] in spans {
                let mut integrand = |t: f64| -> Option<(f64, f64, f64)> {
                    let ([u, v], [dudt, _]) = k::pcurve::eval_d1(&k_pc, t)?;
                    if !dudt.is_finite() {
                        return None;
                    }
                    if dudt == 0.0 {
                        return Some((0.0, 0.0, 0.0));
                    }
                    let (g_int, g_err, a_int) = eval_v_integral(eval, v_knots, v_base, u, v, center, r_max, max_coord, eval_count)?;
                    let val = -sign * g_int * dudt;
                    let area = -edge_sign * a_int * dudt;
                    let extra = dudt.abs() * g_err;
                    (val.is_finite() && area.is_finite() && extra.is_finite()).then_some((val, area, extra))
                };
                let (val, err, abs_val, area) = integrate_kronrod_pair(&mut integrand, sa, sb, MAX_U_DEPTH)?;
                vol_sum += val;
                err_sum += err;
                abs_sum += abs_val;
                area_signed += area;
            }
        }
        if let (Some(prev), Some(first)) = (prev_end, first_start)
            && prev != first
        {
            let p_prev = eval.point(prev)?;
            let p_curr = eval.point(first)?;
            let gap = p_prev.distance(p_curr);
            *uv_gap_3d_bound += gap + 0.25 * gap * gap;
            let (val, err, abs_val, area) = integrate_uv_gap(&gap_ctx, r_max, max_coord, eval_count, prev, first)?;
            vol_sum += val;
            err_sum += err;
            abs_sum += abs_val;
            area_signed += area;
        }
    }
    let face_area = area_signed.abs();
    (vol_sum.is_finite() && err_sum.is_finite() && abs_sum.is_finite() && face_area.is_finite()).then_some((vol_sum, err_sum, abs_sum, face_area))
}

/// Fast, sound volume-sign check for closed shell `shell` of `record`.
///
/// Returns `Some(true)` when the shell's enclosed volume is proved positive beyond conservative
/// quadrature, tolerance-gap, and floating-point bounds; `Some(false)` when proved negative;
/// and `None` when inconclusive (so the caller falls back to certified interval enclosure).
pub(crate) fn fast_shell_volume_positive(record: &Brep, shell: usize) -> Option<bool> {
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
    let mut edge_stats: BTreeMap<u32, EdgeStats> = BTreeMap::new();
    let mut preps: Vec<FacePrep> = Vec::new();
    let mut bmin = [f64::INFINITY; 3];
    let mut bmax = [f64::NEG_INFINITY; 3];

    for of in shell_faces {
        if !seen_faces.insert(of.face) {
            return None;
        }
        let face = record.faces.get(of.face as usize)?;
        let mut geom = build_face_geom(face)?;
        let mut uv_min = [f64::INFINITY; 2];
        let mut uv_max = [f64::NEG_INFINITY; 2];
        let mut loop_pairs: Vec<([f64; 2], [f64; 2])> = Vec::new();

        for lp in &face.loops {
            match lp {
                Loop::Vertex { vertex } => {
                    let v = record.vertices.get(*vertex as usize)?;
                    if !(v.tolerance.is_finite() && v.tolerance >= 0.0) {
                        return None;
                    }
                    let pv = p3(v.point);
                    if !vec3_finite(pv) {
                        return None;
                    }
                    update_bbox(&mut bmin, &mut bmax, pv);
                }
                Loop::Edges { edges } => {
                    if edges.is_empty() {
                        return None;
                    }
                    let mut first_start: Option<[f64; 2]> = None;
                    let mut prev_end: Option<[f64; 2]> = None;
                    for oe in edges {
                        let edge = record.edges.get(oe.edge as usize)?;
                        if !(edge.tolerance.is_finite() && edge.tolerance >= 0.0) {
                            return None;
                        }
                        let v0 = record.vertices.get(edge.vertices[0] as usize)?;
                        let v1 = record.vertices.get(edge.vertices[1] as usize)?;
                        if !(v0.tolerance.is_finite() && v0.tolerance >= 0.0 && v1.tolerance.is_finite() && v1.tolerance >= 0.0) {
                            return None;
                        }
                        let (pv0, pv1) = (p3(v0.point), p3(v1.point));
                        if !(vec3_finite(pv0) && vec3_finite(pv1)) {
                            return None;
                        }
                        update_bbox(&mut bmin, &mut bmax, pv0);
                        update_bbox(&mut bmin, &mut bmax, pv1);

                        let k_pc = c::curve2(&oe.pcurve);
                        let [t0, t1] = oe.pcurve.interval()?;
                        if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
                            return None;
                        }
                        let uv_t0 = k::pcurve::eval(&k_pc, t0)?;
                        let uv_t1 = k::pcurve::eval(&k_pc, t1)?;
                        let uv_tm = k::pcurve::eval(&k_pc, 0.5 * (t0 + t1))?;
                        for uv in [uv_t0, uv_t1, uv_tm] {
                            if !(uv[0].is_finite() && uv[1].is_finite()) {
                                return None;
                            }
                            uv_min[0] = uv_min[0].min(uv[0]);
                            uv_min[1] = uv_min[1].min(uv[1]);
                            uv_max[0] = uv_max[0].max(uv[0]);
                            uv_max[1] = uv_max[1].max(uv[1]);
                        }
                        let (uv_start, uv_end) = if oe.forward { (uv_t0, uv_t1) } else { (uv_t1, uv_t0) };
                        if first_start.is_none() {
                            first_start = Some(uv_start);
                        }
                        if let Some(prev) = prev_end {
                            loop_pairs.push((prev, uv_start));
                        }
                        prev_end = Some(uv_end);

                        let pt0 = geom.point(uv_t0)?;
                        let ptm = geom.point(uv_tm)?;
                        let pt1 = geom.point(uv_t1)?;
                        update_bbox(&mut bmin, &mut bmax, pt0);
                        update_bbox(&mut bmin, &mut bmax, ptm);
                        update_bbox(&mut bmin, &mut bmax, pt1);

                        let dv0 = pt0.distance(pv0);
                        let dv1 = pt1.distance(pv1);
                        let local_gap = record.tolerance.max(edge.tolerance).max(v0.tolerance).max(v1.tolerance).max(dv0).max(dv1);

                        let stats = edge_stats.entry(oe.edge).or_insert(EdgeStats {
                            along: 0,
                            against: 0,
                            mid_point: None,
                            max_gap: local_gap,
                            length: 0.0,
                            has_length: false,
                        });
                        if oe.forward == of.forward {
                            stats.along += 1;
                        } else {
                            stats.against += 1;
                        }
                        stats.max_gap = stats.max_gap.max(local_gap);
                        match stats.mid_point {
                            Some(prev_mid) => {
                                stats.max_gap = stats.max_gap.max(prev_mid.distance(ptm));
                            }
                            None => stats.mid_point = Some(ptm),
                        }
                        if !stats.has_length {
                            stats.length = estimate_edge_length(edge, pt0, ptm, pt1)?;
                            stats.has_length = true;
                        }
                    }
                    if let (Some(prev), Some(first)) = (prev_end, first_start) {
                        loop_pairs.push((prev, first));
                    }
                }
            }
        }

        if !(uv_min[0].is_finite() && uv_min[1].is_finite() && uv_max[0].is_finite() && uv_max[1].is_finite()) {
            return None;
        }
        let du_span = uv_max[0] - uv_min[0];
        let dv_span = uv_max[1] - uv_min[1];
        let uv_diag = (du_span * du_span + dv_span * dv_span).sqrt().max(1.0);
        for (a, b) in loop_pairs {
            let (du, dv) = (b[0] - a[0], b[1] - a[1]);
            if (du * du + dv * dv).sqrt() > UV_CLOSURE_REL_LIMIT * uv_diag {
                return None;
            }
        }

        if let FaceGeom::Curved { v_knots, .. } = &mut geom {
            v_knots.retain(|&kv| kv > uv_min[1] && kv < uv_max[1]);
            if v_knots.len() > MAX_V_KNOTS {
                return None;
            }
        }

        preps.push(FacePrep { face_index: of.face, forward: of.forward, geom, uv_min, uv_max });
    }

    if edge_stats.is_empty() || !edge_stats.values().all(|e| e.along > 0 && e.along == e.against) {
        return None;
    }
    if !(bmin.iter().all(|x| x.is_finite()) && bmax.iter().all(|x| x.is_finite())) {
        return None;
    }

    let center = Vec3::new(0.5 * (bmin[0] + bmax[0]), 0.5 * (bmin[1] + bmax[1]), 0.5 * (bmin[2] + bmax[2]));
    let mut max_coord = bmin.iter().chain(bmax.iter()).fold(0.0_f64, |m, x| m.max(x.abs()));
    let mut r_max = p3(bmax).distance(center).max(p3(bmin).distance(center));
    let mut gap_area_bound = 0.0;
    for e in edge_stats.values() {
        gap_area_bound += e.length * e.max_gap;
    }
    if !(vec3_finite(center) && max_coord.is_finite() && r_max.is_finite() && gap_area_bound.is_finite()) {
        return None;
    }

    let mut vol_est = 0.0;
    let mut quad_err = 0.0;
    let mut vol_abs = 0.0;
    let mut area_est = 0.0;
    let mut uv_gap_3d_bound = 0.0;
    let mut eval_count = 0usize;

    for prep in &preps {
        let face = record.faces.get(prep.face_index as usize)?;
        let (vol, err, abs_flux, area) = match &prep.geom {
            FaceGeom::Plane { origin, du, dv, normal } => {
                integrate_planar_face(face, prep, *origin, *du, *dv, *normal, center, &mut uv_gap_3d_bound, &mut r_max, &mut max_coord)?
            }
            FaceGeom::Curved { eval, v_knots } => {
                integrate_curved_face(face, prep, eval, v_knots, center, &mut uv_gap_3d_bound, &mut r_max, &mut max_coord, &mut eval_count)?
            }
        };
        vol_est += vol;
        quad_err += err;
        vol_abs += abs_flux;
        area_est += area;
    }

    let margin = 16.0 * quad_err + 4.0 * r_max * (gap_area_bound + uv_gap_3d_bound) + 1e-10 * (vol_abs + (max_coord + r_max) * area_est);
    if vol_est.is_finite() && margin.is_finite() && vol_est.abs() > margin && vol_est.abs() > 0.0 { Some(vol_est > 0.0) } else { None }
}
